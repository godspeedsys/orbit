//! Work package: Language. Rebuilds the base row of a text file that has none, for `--base` (10.4, step 2).
//!
//! What the records of an old text are is known from three things: names, what the statements say with their names
//! resolved, and their order where several say the same. A statement that mentions another can be compared only once that
//! one is known, so the search goes round until nothing more follows. It looks among the deleted records too: a statement
//! whose record is gone must not be taken for one that somebody made since, or the next import would edit or delete what
//! its author has never seen. Where two records are as good, the statement is refused by name.

use std::collections::{BTreeMap, BTreeSet};

use crate::diag::Diag;
use crate::doc::{Document, Record, RecordKind};
use crate::expr::KindRef;
use crate::ids::{RecordId, Sym};
use crate::kinds::{Catalog, CATALOG_VERSION};
use crate::lang::bare::{read_as, relabel, relabel_kind};
use crate::lang::expr::parse::parse_expr;
use crate::lang::expr::text::expr_text;
use crate::lang::import::{as_text, definition, ids_in, moved, new_mistakes, refused, TextBase};
use crate::lang::matching::{texts, Matching, Node, Tree};
use crate::lang::printer::made_up_name;

/// Rebuilds the base of a file that has no row, from the base text given with `--base`: "its id map is rebuilt by matching
/// that text against a fresh export of the current document by resolved content, and a node that matches more than one
/// record is refused by name". Section 10.4, step 2.
///
/// A statement whose record has been deleted since is found among the deleted ones. When the text was exported is not
/// known; unless it is what an export gives now, its `seq` is 0, so that no notice is missed.
pub fn rebase(doc: &Document, base_text: &str, path: &str) -> Result<TextBase, Vec<Diag>> {
    rebase_with(doc, base_text, path, &Catalog::builtin(CATALOG_VERSION))
}

/// [`rebase`] with the kinds of a catalogue.
pub fn rebase_with(
    doc: &Document,
    base_text: &str,
    path: &str,
    catalog: &Catalog,
) -> Result<TextBase, Vec<Diag>> {
    let (now, current) = as_text(doc, path, catalog);
    if now.text == base_text {
        return Ok(now);
    }
    let read = read_as(base_text, catalog, &[]);
    let mistakes = new_mistakes(&current, &now.text, &read, base_text);
    if !mistakes.is_empty() {
        return Err(mistakes);
    }
    let (a, b) = (Tree::of(&current), Tree::of(&read));
    let found = match Matching::same(&a, &b) {
        // It can also be that very text, spelled in another way.
        same if same.is_whole() => (0..b.nodes.len()).map(|n| a.id_of(Some(n))).collect(),
        _ => Search::new(doc, &a, &b).run()?,
    };
    let mut idmap = vec![RecordId::NIL; read.ids.len()];
    for (node, id) in b.nodes.iter().zip(&found) {
        if let (Some(id), Some(slot)) = (id, idmap.get_mut(node.place)) {
            *slot = *id;
        }
    }
    // Is it the document as it is now, only spelled in another way?
    let again = Tree::of(&read_as(base_text, catalog, &idmap));
    let equal = |n: &Node| {
        a.get(n.id).is_some_and(|m| {
            m.name == n.name && m.fields == n.fields && m.note == n.note && m.kind == n.kind
        })
    };
    let whole = a.nodes.len() == again.nodes.len()
        && again.nodes.iter().all(equal)
        && moved(&a, &again, &|_| false).is_empty();
    Ok(TextBase {
        path: path.into(),
        text: base_text.into(),
        idmap,
        seq: if whole { doc.seq } else { 0 },
    })
}

/// How much is taken for a sign, from what is certain to what is only likely.
#[derive(Clone, Copy, PartialEq)]
enum Round {
    /// Names, and statements that say the same.
    Equal,
    /// The same, where the mentions of what is not found on either side count as equal: two statements that mention each
    /// other are found together or not at all.
    Blind,
    /// What is left over on both sides.
    Rest,
}

/// Why a node has no record.
#[derive(Clone, Copy, PartialEq)]
enum Why {
    None,
    Several,
    /// It mentions what is not found yet.
    Later,
}

/// The id that stands for every record that is not found.
type Blind = BTreeMap<RecordId, RecordId>;

/// A record that could be the one of a node.
struct Known<'a> {
    record: &'a Record,
    live: bool,
    /// It says what the node does.
    equal: bool,
}

/// The search for the record of each node of an old text.
struct Search<'a> {
    doc: &'a Document,
    /// the document as it is now
    a: &'a Tree,
    /// the old text
    b: &'a Tree,
    same: Matching<'a>,
    /// The nodes whose records are deleted, and these records.
    dead: BTreeMap<usize, RecordId>,
    buried: BTreeSet<RecordId>,
    /// By the nodes of `b`: the others that it mentions.
    mentions: Vec<Vec<usize>>,
    /// The nodes that were found while something they mention was not.
    unsure: Vec<usize>,
    /// The ids on either side that are not found, in the round that needs them.
    blind: (Blind, Blind),
}

/// Two values that say the same, though one may be spelled in another way.
fn same_value(x: &str, y: &str) -> bool {
    let canonical = |text: &str| match parse_expr(text) {
        (e, problems) if problems.is_empty() => Some(expr_text(&e)),
        _ => None,
    };
    let dense = |text: &'_ str| text.split_whitespace().collect::<String>();
    x == y || dense(x) == dense(y) && canonical(x).is_some_and(|x| Some(x) == canonical(y))
}

impl<'a> Search<'a> {
    fn new(doc: &'a Document, a: &'a Tree, b: &'a Tree) -> Search<'a> {
        let mentions = b.nodes.iter().enumerate().map(|(n, node)| {
            let fields = node
                .fields
                .iter()
                .flat_map(|(k, v)| ids_in(k).chain(ids_in(v)));
            let all = fields.chain(definition(&node.kind));
            let all = all.filter_map(|id| b.at.get(&id).copied());
            all.filter(|m| *m != n).collect()
        });
        Search {
            doc,
            a,
            b,
            same: Matching::sure(a, b),
            dead: BTreeMap::new(),
            buried: BTreeSet::new(),
            mentions: mentions.collect(),
            unsure: Vec::new(),
            blind: (Blind::new(), Blind::new()),
        }
    }

    fn found(&self, n: usize) -> Option<RecordId> {
        let live = self.same.from.get(n).copied().flatten();
        self.a.id_of(live).or_else(|| self.dead.get(&n).copied())
    }

    /// A record that is the one of some node.
    fn used(&self, id: RecordId) -> bool {
        let live = self.a.at.get(&id).and_then(|i| self.same.to.get(*i));
        live.is_some_and(Option::is_some) || self.buried.contains(&id)
    }

    fn run(mut self) -> Result<Vec<Option<RecordId>>, Vec<Diag>> {
        while [Round::Equal, Round::Blind, Round::Rest]
            .into_iter()
            .any(|r| self.pass(r))
        {}
        self.blindfold();
        let mut out: Vec<Option<RecordId>> =
            (0..self.b.nodes.len()).map(|n| self.found(n)).collect();
        let mut wrong = self.lost();
        if wrong.is_empty() {
            let unsure = self.unsure.iter().copied();
            wrong = unsure
                .filter(|n| !self.holds_true(*n))
                .map(|n| (n, Why::None))
                .collect();
            wrong.extend(self.doubtful().map(|n| (n, Why::Several)));
            wrong.extend(self.twins(&mut out).into_iter().map(|n| (n, Why::Several)));
        }
        if wrong.is_empty() {
            return Ok(out);
        }
        Err(wrong
            .into_iter()
            .map(|(n, why)| self.refuse(n, why))
            .collect())
    }

    /// What is not found on either side now, for the rounds in which it counts as equal.
    fn blindfold(&mut self) {
        let lost = (0..self.b.nodes.len()).filter(|n| self.found(*n).is_none());
        let ids = lost.filter_map(|n| self.b.nodes.get(n));
        let there = self.doc.records.keys().filter(|id| !self.used(**id));
        self.blind = (
            ids.map(|n| (n.id, RecordId::NIL)).collect(),
            there.map(|id| (*id, RecordId::NIL)).collect(),
        );
    }

    /// Looks once for all nodes that are not found, in the order of the text. True when one was found.
    fn pass(&mut self, round: Round) -> bool {
        let lost = (0..self.b.nodes.len()).filter(|n| self.found(*n).is_none());
        let lost: Vec<usize> = lost.collect();
        if lost.is_empty() {
            return false;
        }
        if round != Round::Equal {
            self.blindfold();
        }
        let mut more = false;
        match round {
            Round::Equal => {
                for n in lost {
                    // The node round it can have brought it along.
                    if self.found(n).is_some() {
                        continue;
                    }
                    if let Ok(id) = self.look_for(n, round) {
                        self.take(n, id);
                        more = true;
                    }
                }
            }
            Round::Blind => {
                let mut all = lost.iter();
                let first = all.find_map(|n| Some((*n, self.look_for(*n, round).ok()?)));
                if let Some((n, id)) = first {
                    self.note_blind(n, id, round);
                    self.take(n, id);
                    more = true;
                }
            }
            Round::Rest => {
                for (n, id) in self.rest(&lost) {
                    if self.found(n).is_none() && !self.used(id) {
                        self.note_blind(n, id, round);
                        self.take(n, id);
                        more = true;
                    }
                }
            }
        }
        if more {
            self.same.certain();
        }
        more
    }

    /// The records of what is left, as far as they do not depend on each other: first where all that is mentioned is known,
    /// and a record that two nodes would take only when there is no other to be had.
    fn rest(&self, lost: &[usize]) -> Vec<(usize, RecordId)> {
        for waits in [false, true] {
            let mut chosen: BTreeMap<RecordId, Vec<usize>> = BTreeMap::new();
            for n in lost.iter().filter(|n| self.waits(**n) == waits) {
                if let Ok(id) = self.look_for(*n, Round::Rest) {
                    chosen.entry(id).or_default().push(*n);
                }
            }
            let clear = chosen.values().any(|v| v.len() == 1);
            let fit = chosen.into_iter().filter(|(_, v)| !clear || v.len() == 1);
            let fit = fit.filter_map(|(id, v)| Some((*v.first()?, id)));
            let mut fit: Vec<(usize, RecordId)> = fit.collect();
            fit.sort();
            if !clear || waits {
                fit.truncate(1);
            }
            if !fit.is_empty() {
                return fit;
            }
        }
        Vec::new()
    }

    /// Remembers a node that says what a record does as far as can be seen, to look at it again when all is known.
    fn note_blind(&mut self, n: usize, id: RecordId, round: Round) {
        let pair = self.b.nodes.get(n).zip(self.doc.records.get(&id));
        if self.waits(n) && pair.is_some_and(|(node, r)| self.says(node, r, round)) {
            self.unsure.push(n);
        }
    }

    fn take(&mut self, n: usize, id: RecordId) {
        match self.a.at.get(&id) {
            Some(i) => {
                self.same.link(*i, n);
            }
            None => {
                self.dead.insert(n, id);
                self.buried.insert(id);
                self.same.stands_for(n, id);
            }
        }
        // What stands in it is known by name now.
        if self.b.nodes.get(n).is_some_and(|n| !n.children.is_empty()) {
            self.same.certain();
        }
    }

    /// It mentions something that is not found.
    fn waits(&self, n: usize) -> bool {
        let all = self.mentions.get(n).into_iter().flatten();
        all.into_iter().any(|m| self.found(*m).is_none())
    }

    /// The record that the parent of a node is, or None when that is not found.
    fn above(&self, n: usize) -> Option<Option<RecordId>> {
        match self.b.nodes.get(n)?.parent {
            None => Some(None),
            Some(p) => self.found(p).map(Some),
        }
    }

    /// The fields of a record as its text has them.
    fn fields_of(&self, r: &Record) -> BTreeMap<Sym, String> {
        let shown = self.a.get(r.id).map(|n| n.fields.clone());
        shown.unwrap_or_else(|| texts(r))
    }

    /// The fields of a node in the ids of the document, and those of a record beside them.
    fn sides(
        &self,
        node: &Node,
        r: &Record,
        round: Round,
    ) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
        let own = node.fields.iter();
        let own = own.map(|(k, v)| (relabel(k, self.same.ids()), relabel(v, self.same.ids())));
        let there = self.fields_of(r).into_iter();
        let there = there.map(|(k, v)| (k.to_string(), v));
        if round == Round::Equal {
            return (own.collect(), there.collect());
        }
        let blind = |ids: &Blind, (k, v): (String, String)| (relabel(&k, ids), relabel(&v, ids));
        (
            own.map(|f| blind(&self.blind.0, f)).collect(),
            there.map(|f| blind(&self.blind.1, f)).collect(),
        )
    }

    fn says(&self, node: &Node, r: &Record, round: Round) -> bool {
        let (own, there) = self.sides(node, r, round);
        own.len() == there.len()
            && own
                .iter()
                .zip(&there)
                .all(|((k, v), (l, w))| k == l && same_value(v, w))
    }

    /// How many fields of a node a record has as they are there.
    fn shared(&self, node: &Node, r: &Record) -> usize {
        let (own, there) = self.sides(node, r, Round::Rest);
        let equal = |(k, v): &(&String, &String)| there.get(*k).is_some_and(|w| same_value(v, w));
        own.iter().filter(equal).count()
    }

    /// A node and a record are of one kind. Of a definition that is not found any will do.
    fn same_kind(&self, node: &Node, r: &Record) -> bool {
        let unknown = definition(&node.kind).is_some_and(|id| {
            let there = self.b.at.get(&id);
            there.is_some_and(|m| self.found(*m).is_none())
        });
        relabel_kind(&node.kind, self.same.ids()) == r.kind
            || unknown
                && definition(&r.kind).is_some_and(|id| !self.used(id))
                && std::mem::discriminant(&node.kind) == std::mem::discriminant(&r.kind)
    }

    /// The text can show this name for a record.
    fn has_name(&self, node: &Node, r: &Record) -> bool {
        match (&node.name, &r.name) {
            (Some(name), None) => made_up_name(self.doc, r, name),
            (name, own) => name == own,
        }
    }

    fn candidates(
        &self,
        node: &Node,
        among: impl Iterator<Item = &'a Record>,
        round: Round,
    ) -> Vec<Known<'a>> {
        let free = among.filter(|r| !self.used(r.id) && self.same_kind(node, r));
        free.map(|record| Known {
            record,
            live: self.doc.is_live(record.id),
            equal: self.says(node, record, round),
        })
        .collect()
    }

    /// The other nodes of its kind among these that are not found, itself among them, and how many of them say the same.
    fn rivals(&self, node: &Node, among: impl Iterator<Item = usize>) -> (usize, usize) {
        let all = among.filter(|m| self.found(*m).is_none());
        let all = all.filter_map(|m| self.b.nodes.get(m));
        let all = all.filter(|o| o.kind == node.kind && o.name.is_some() == node.name.is_some());
        let alike: Vec<bool> = all.map(|o| o.fields == node.fields).collect();
        (alike.len(), alike.iter().filter(|a| **a).count())
    }

    /// Looks for the record of a node, in the record its parent is.
    fn look_for(&self, n: usize, round: Round) -> Result<RecordId, Why> {
        let node = self.b.nodes.get(n).ok_or(Why::None)?;
        // Of what cannot be found the outermost node says it.
        let above = self.above(n).ok_or(Why::Later)?;
        // One that is written with an id has said it itself.
        let given = node.given.and_then(|id| self.doc.records.get(&id));
        if let Some(r) = given.filter(|r| !self.used(r.id) && self.same_kind(node, r)) {
            return Ok(r.id);
        }
        if round == Round::Equal && self.waits(n) {
            return Err(Why::Later);
        }
        let children = self.doc.children(above).iter();
        let children = children.filter_map(|id| self.doc.records.get(id));
        let all = self.candidates(node, children, round);
        let rivals = self.rivals(node, self.b.below(node.parent).iter().copied());
        let near = match node.name.is_some() {
            true => self.named(node, &all, rivals, round),
            false => self.unnamed(node, &all, rivals, round),
        };
        match near {
            Err(Why::None) if round == Round::Rest => self.elsewhere(node),
            near => near,
        }
    }

    /// A node with a name is not here under that name. It is a deleted record that had it, or a live one that has got
    /// another.
    fn named(
        &self,
        node: &Node,
        all: &[Known],
        (rivals, alike): (usize, usize),
        round: Round,
    ) -> Result<RecordId, Why> {
        let much = !node.fields.is_empty();
        let own: Vec<&Known> = all
            .iter()
            .filter(|k| !k.live && self.has_name(node, k.record))
            .collect();
        let equal: Vec<&Known> = own.iter().copied().filter(|k| k.equal).collect();
        let renamed: Vec<&Known> = all
            .iter()
            .filter(|k| k.live && k.equal && (much || own.is_empty()))
            .collect();
        match (equal.as_slice(), own.as_slice(), renamed.as_slice()) {
            ([one], _, _) | ([], [one], []) => return Ok(one.record.id),
            ([], [], [one]) if alike == 1 => return Ok(one.record.id),
            ([], [], []) if round == Round::Rest => {}
            ([], [], []) => return Err(Why::None),
            _ => return Err(Why::Several),
        }
        // A group that has another name holds what it held.
        let live: Vec<&Known> = all.iter().filter(|k| k.live).collect();
        match live.as_slice() {
            [one] if rivals == 1 && self.shares(node, one.record.id) => Ok(one.record.id),
            // Or it has another name and another value besides, and is the only one that is left.
            [_] | [] if rivals == 1 => match self.nearest(node, all) {
                Some((id, shared)) if shared > 0 && 2 * shared >= node.fields.len() => Ok(id),
                _ => Err(Why::None),
            },
            _ => Err(Why::None),
        }
    }

    /// The record that has the most fields of a node, and how many, unless two have as many. One that stands in another
    /// place now can be that other one.
    fn nearest(&self, node: &Node, all: &[Known]) -> Option<(RecordId, usize)> {
        let shared = |k: &Known| (k.record.id, self.shared(node, k.record));
        let all: Vec<(RecordId, usize)> = all.iter().map(shared).collect();
        let most = all.iter().map(|(_, s)| *s).max()?;
        let here = |id: RecordId| all.iter().any(|(known, _)| *known == id);
        let mut others = self.doc.records.values().filter(|r| {
            !here(r.id)
                && !self.used(r.id)
                && self.same_kind(node, r)
                && self.shared(node, r) >= most.max(1)
        });
        let mut best = all.iter().copied().filter(|(_, s)| *s == most);
        best.next()
            .filter(|_| best.next().is_none() && others.next().is_none())
    }

    fn unnamed(
        &self,
        node: &Node,
        all: &[Known],
        (rivals, alike): (usize, usize),
        round: Round,
    ) -> Result<RecordId, Why> {
        let equal: Vec<&Known> = all.iter().filter(|k| k.equal).collect();
        let live = equal.iter().filter(|k| k.live).count();
        // As many here as there: their order says which is which.
        let first = equal.iter().find(|k| live != alike || k.live);
        if let Some(first) = first {
            let fit = live == alike || equal.len() == alike;
            return if fit {
                Ok(first.record.id)
            } else {
                Err(Why::Several)
            };
        }
        if round != Round::Rest || all.is_empty() {
            return Err(Why::None);
        }
        // It was edited since, and perhaps deleted then. A live record that somebody made after that has less of it than
        // the deleted one.
        let (id, shared) = self.nearest(node, all).ok_or(Why::Several)?;
        let live = all.iter().filter(|k| k.live).count();
        if rivals == 1 && live <= 1 {
            return Ok(id);
        }
        // Where there are more than the text has, one was made since, perhaps from a copy of what was edited then.
        if live > rivals {
            return Err(Why::Several);
        }
        // Of several that were edited each has to be the nearest of the other, by at least half of what it says.
        let r = self.doc.records.get(&id).ok_or(Why::None)?;
        let mut others = self.b.below(node.parent).iter();
        let nearer = others.any(|m| {
            let other = self.b.nodes.get(*m).filter(|o| o.id != node.id);
            let free = other.filter(|o| self.found(*m).is_none() && self.same_kind(o, r));
            free.is_some_and(|o| self.shared(o, r) >= shared)
        });
        let fit = shared > 0 && 2 * shared >= node.fields.len() && !nearer;
        fit.then_some(id).ok_or(Why::Several)
    }

    /// Looks in the whole document for a record that was moved, and renamed or deleted besides.
    fn elsewhere(&self, node: &Node) -> Result<RecordId, Why> {
        let all = self.candidates(node, self.doc.records.values(), Round::Rest);
        let own = |k: &&Known| !k.live && node.name.is_some() && self.has_name(node, k.record);
        let equal: Vec<&Known> = all.iter().filter(|k| k.equal).collect();
        let named: Vec<&Known> = all.iter().filter(own).collect();
        let (_, alike) = self.rivals(node, 0..self.b.nodes.len());
        match (equal.as_slice(), named.as_slice()) {
            ([], [one]) => Ok(one.record.id),
            ([], []) => Err(Why::None),
            // A statement that says nothing is like many.
            (_, []) if node.fields.is_empty() => Err(Why::None),
            ([one], _) if alike == 1 => Ok(one.record.id),
            _ => Err(Why::Several),
        }
    }

    /// A record under another name holds something that the node holds.
    fn shares(&self, node: &Node, id: RecordId) -> bool {
        let Some(there) = self.a.get(id) else {
            return false;
        };
        let names = |tree: &Tree, of: &Node| {
            let inside = of.children.iter().filter_map(|c| tree.nodes.get(*c));
            inside
                .filter_map(|c| c.name.clone())
                .collect::<BTreeSet<Sym>>()
        };
        !names(self.b, node).is_disjoint(&names(self.a, there))
    }

    // ---- What was found, looked at once more ----

    /// The nodes without a record whose parents have one, and why. One that cannot be compared because of another is left
    /// to that one.
    fn lost(&self) -> Vec<(usize, Why)> {
        let all = (0..self.b.nodes.len()).filter(|n| self.found(*n).is_none());
        let all: Vec<usize> = all.filter(|n| self.above(*n).is_some()).collect();
        let own: Vec<usize> = all.iter().copied().filter(|n| !self.waits(*n)).collect();
        let told = if own.is_empty() { all } else { own };
        let why = |n: usize| self.look_for(n, Round::Rest).err().unwrap_or(Why::Several);
        told.into_iter().map(|n| (n, why(n))).collect()
    }

    fn record_of(&self, n: usize) -> Option<(&'a Node, &'a Record)> {
        Some((self.b.nodes.get(n)?, self.doc.records.get(&self.found(n)?)?))
    }

    /// The record of a node says what the node says.
    fn holds_true(&self, n: usize) -> bool {
        self.record_of(n)
            .is_some_and(|(node, r)| self.says(node, r, Round::Equal))
    }

    /// The nodes that were found by their names, or as the only section of their kind, in a record that says
    /// something else, while another record says just what they do, or at least more of it: a deleted one of that name, or
    /// a live one that nothing else in the text is. Either the record was edited, or another one has its name now.
    fn doubtful(&self) -> impl Iterator<Item = usize> + '_ {
        let mut nodes: BTreeMap<RecordId, usize> = BTreeMap::new();
        nodes.extend((0..self.b.nodes.len()).filter_map(|n| Some((self.found(n)?, n))));
        (0..self.b.nodes.len()).filter(move |n| {
            let Some((node, own)) = self.record_of(*n) else {
                return false;
            };
            let single = matches!(node.kind, RecordKind::Section(_) | RecordKind::Defaults(_));
            let known = node.name.is_some() || single;
            if !known || self.holds_true(*n) {
                return false;
            }
            // What says the same is one wherever it stands. What says more of it is one beside a record that is in its
            // place, and anywhere for one that was found in another place.
            let above = self.above(*n).flatten();
            let near = own.parent == above;
            let all = self.doc.records.values();
            let mut others = all.filter(|r| r.id != own.id);
            let most = self.shared(node, own);
            let gone = !self.doc.is_live(own.id);
            if !near && most == 0 && !node.fields.is_empty() {
                // Only the name is the same, and names are given to others.
                return true;
            }
            others.any(|r| {
                let live = self.doc.is_live(r.id);
                if !self.same_kind(node, r) {
                    return false;
                }
                let named = self.has_name(node, r);
                let other = nodes.get(&r.id);
                if self.says(node, r, Round::Equal) {
                    // Of two that have changed names each says what the other does.
                    let known = other.is_some_and(|m| self.holds_true(*m));
                    return !known && (!live && named || !node.fields.is_empty());
                }
                // A record in its place that has its name is a better one than another that says as much, unless that one
                // had the name too and is deleted.
                let least = match near && (live || !named) {
                    true => most + 1,
                    false => most.max(1),
                };
                let fit = !near || named || most == 0 || r.parent == above && (live || gone);
                let shared = self.shared(node, r);
                let less = |m: &usize| {
                    let other = self.b.nodes.get(*m);
                    other.is_some_and(|o| self.shared(o, r) < shared)
                };
                let fit = fit || shared == node.fields.len();
                fit && shared >= least && other.is_none_or(less)
            })
        })
    }

    /// Unnamed statements that say the same. When there are as many records, their order says which is which; that counts
    /// the deleted ones when there are fewer without them. Otherwise it cannot be told, and these nodes come back.
    fn twins(&self, out: &mut [Option<RecordId>]) -> Vec<usize> {
        type Same = (Option<RecordId>, String, Vec<(String, String)>);
        let ids = self.same.ids();
        let mut groups: BTreeMap<Same, Vec<usize>> = BTreeMap::new();
        for (n, node) in self.b.nodes.iter().enumerate() {
            let plain = node.name.is_none() && !node.nameless() && node.children.is_empty();
            let Some(above) = self.above(n).filter(|_| plain && !node.fields.is_empty()) else {
                continue;
            };
            let fields = node.fields.iter();
            let fields = fields.map(|(k, v)| (relabel(k, ids), relabel(v, ids)));
            let kind = relabel_kind(&node.kind, ids).to_text();
            let key = (above, kind, fields.collect());
            groups.entry(key).or_default().push(n);
        }
        let mut wrong = Vec::new();
        for ((above, ..), nodes) in groups {
            let Some(node) = nodes.first().and_then(|n| self.b.nodes.get(*n)) else {
                continue;
            };
            let own: BTreeSet<RecordId> = nodes.iter().filter_map(|n| self.found(*n)).collect();
            let children = self.doc.children(above).iter();
            let equal: Vec<&Record> = children
                .filter_map(|id| self.doc.records.get(id))
                .filter(|r| own.contains(&r.id) || !self.used(r.id))
                .filter(|r| self.same_kind(node, r) && self.says(node, r, Round::Equal))
                .collect();
            let there: Vec<&Record> = equal
                .iter()
                .copied()
                .filter(|r| self.doc.is_live(r.id))
                .collect();
            let unnamed = there.iter().filter(|r| r.name.is_none()).count();
            let fit = match nodes.len() {
                // One that says something else now.
                1 if there.is_empty() => continue,
                k if there.len() == k && unnamed == k => continue,
                k if there.len() == k => Some(there),
                k if there.len() < k && equal.len() == k => Some(equal),
                _ => None,
            };
            match fit {
                Some(records) => {
                    for (n, r) in nodes.iter().zip(records) {
                        if let Some(slot) = out.get_mut(*n) {
                            *slot = Some(r.id);
                        }
                    }
                }
                None => wrong.extend(nodes),
            }
        }
        wrong
    }

    fn refuse(&self, n: usize, why: Why) -> Diag {
        let Some(node) = self.b.nodes.get(n) else {
            return refused("the base text fits no record".into(), 0);
        };
        let kind = match &node.kind {
            RecordKind::Block(KindRef::Builtin(k)) => k.to_string(),
            RecordKind::Block(_) => "block".into(),
            RecordKind::Defaults(_) => "defaults".into(),
            RecordKind::Section(w) => w.to_string(),
            k => k.to_text(),
        };
        let name = node.name.as_ref().map(|n| format!(" {n}"));
        let what = format!("{kind}{}", name.unwrap_or_default());
        let why = match why {
            Why::Several => "matches more than one record",
            _ => "is no record of this document",
        };
        let message = format!("`{what}` in the base text {why}: give the text as it was exported, or import with `--replace`");
        refused(message, node.place + 1)
    }
}
