//! Work package: Language. The third step of the import of 10.4: which statement of an edited text is which statement of
//! the text it was made from.
//!
//! What is certain is matched first, again and again until nothing more follows from it: names, statements that say the
//! same, and the loops and arms round what is matched. Only then do leftovers pair up by their place, renames before the
//! rest, so that a rename is known before the statements that mention it are compared.

use std::cmp::Reverse;
use std::collections::BTreeMap;

use crate::doc::RecordKind;
use crate::ids::{RecordId, Sym};
use crate::lang::bare::{kind_word, relabel, relabel_kind, Reading};

/// A statement of a text that is a record.
pub(crate) struct Node {
    pub id: RecordId,
    /// Its place among all nodes of the text, those that do not parse included.
    pub place: usize,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub kind: RecordKind,
    pub name: Option<Sym>,
    /// The id that stands in the place of the name.
    pub given: Option<RecordId>,
    /// The fields in the stored form, and with the names as they are written.
    pub fields: BTreeMap<Sym, String>,
    pub written: BTreeMap<Sym, String>,
    pub note: Option<String>,
}

/// The records of a text in source order.
pub(crate) struct Tree {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    pub at: BTreeMap<RecordId, usize>,
}

/// The fields of a record that are set.
pub(crate) fn texts(r: &crate::doc::Record) -> BTreeMap<Sym, String> {
    let set =
        |(k, f): (&Sym, &crate::doc::Field)| Some((k.clone(), f.value.as_ref()?.0.to_string()));
    r.fields.iter().filter_map(set).collect()
}

impl Node {
    /// It is written with an id in the place of the name.
    pub fn nameless(&self) -> bool {
        self.given.is_some()
    }
}

impl Tree {
    pub fn of(r: &Reading) -> Tree {
        let mut out = Tree {
            nodes: Vec::with_capacity(r.ids.len()),
            roots: Vec::new(),
            at: BTreeMap::new(),
        };
        for (place, id) in r.ids.iter().enumerate() {
            let Some(record) = r.doc.records.get(id) else {
                continue;
            };
            let n = out.nodes.len();
            let parent = record.parent.and_then(|p| out.at.get(&p)).copied();
            match parent.and_then(|p| out.nodes.get_mut(p)) {
                Some(p) => p.children.push(n),
                None => out.roots.push(n),
            }
            out.nodes.push(Node {
                id: *id,
                place,
                parent,
                children: Vec::new(),
                kind: record.kind.clone(),
                name: record.name.clone(),
                given: r.nameless.get(id).copied(),
                fields: texts(record),
                written: r.written.records.get(id).map(texts).unwrap_or_default(),
                note: record.note.clone(),
            });
            out.at.insert(*id, n);
        }
        out
    }

    pub fn get(&self, id: RecordId) -> Option<&Node> {
        self.nodes.get(*self.at.get(&id)?)
    }

    /// The statements in the body of a node, or of the file.
    pub fn below(&self, of: Option<usize>) -> &[usize] {
        match of {
            None => &self.roots,
            Some(n) => self.nodes.get(n).map_or(&[], |n| &n.children),
        }
    }

    pub fn id_of(&self, n: Option<usize>) -> Option<RecordId> {
        n.and_then(|n| self.nodes.get(n)).map(|n| n.id)
    }

    pub fn parent_of(&self, id: RecordId) -> Option<Option<RecordId>> {
        self.get(id).map(|n| self.id_of(n.parent))
    }

    /// The sibling before a node.
    pub fn before(&self, n: usize) -> Option<RecordId> {
        let parent = self.nodes.get(n)?.parent;
        let siblings = self.below(parent);
        // They stand in source order.
        let i = siblings.partition_point(|s| *s < n);
        self.id_of(siblings.get(i.checked_sub(1)?).copied())
    }

    /// The scope the name of a node lives in, as `Document::scope_of` has it.
    pub fn scope_of(&self, n: usize) -> Option<RecordId> {
        let node = self.nodes.get(n)?;
        let mut above = node.parent.and_then(|p| self.nodes.get(p));
        if let Some(p) = above.filter(|p| node.kind == RecordKind::Let && p.kind.is_control()) {
            return Some(p.id);
        }
        while let Some(p) = above {
            if p.kind.opens_scope() {
                return Some(p.id);
            }
            above = p.parent.and_then(|p| self.nodes.get(p));
        }
        None
    }

    /// The statements of a body scope: "control records are transparent".
    fn members(&self, scope: Option<usize>) -> Vec<usize> {
        let mut out = Vec::new();
        let mut open: Vec<usize> = self.below(scope).iter().rev().copied().collect();
        while let Some(n) = open.pop() {
            out.push(n);
            if let Some(node) = self.nodes.get(n).filter(|n| !n.kind.opens_scope()) {
                open.extend(node.children.iter().rev());
            }
        }
        out
    }
}

/// The largest weight set at or behind each place: a tree of partial maxima over the places counted from the end.
struct Best(Vec<u64>);

impl Best {
    fn new(places: usize) -> Best {
        Best(vec![0; places + 1])
    }

    /// The largest weight set at a place above `at`.
    fn above(&self, at: usize) -> u64 {
        let mut i = self.0.len().saturating_sub(at + 2);
        let mut best = 0;
        while i > 0 {
            best = best.max(self.0.get(i).copied().unwrap_or(0));
            i &= i - 1;
        }
        best
    }

    fn set(&mut self, at: usize, weight: u64) {
        let mut i = self.0.len().saturating_sub(at + 1);
        while i > 0 && i < self.0.len() {
            if let Some(w) = self.0.get_mut(i) {
                *w = (*w).max(weight);
            }
            i += i & i.wrapping_neg();
        }
    }
}

/// Which elements of a sequence stay where they are when it is brought into the order of `places`: the heaviest rising
/// subsequence, and of several the one that takes the earliest elements.
pub(crate) fn in_order(places: &[(usize, u64)]) -> Vec<bool> {
    let size = places.iter().map(|(p, _)| p + 1).max().unwrap_or(0);
    let mut best = Best::new(size);
    let mut sums = vec![0; places.len()];
    for ((at, weight), sum) in places.iter().zip(&mut sums).rev() {
        *sum = weight + best.above(*at);
        best.set(*at, *sum);
    }
    let mut rest = sums.iter().copied().max().unwrap_or(0);
    let mut last = None;
    let take = |((at, weight), sum): (&(usize, u64), &u64)| {
        let kept = rest > 0 && *sum == rest && last.is_none_or(|l| *at > l);
        if kept {
            rest -= weight;
            last = Some(*at);
        }
        kept
    };
    places.iter().zip(&sums).map(take).collect()
}

/// More pairs of equal elements than this, as those of a thousand equal statements with each other, are not looked at one by
/// one.
const MANY: usize = 1 << 20;

/// The longest common subsequence of two sequences, as pairs of places. None is equal to nothing. Of several it is the one
/// that takes the earliest elements of the first sequence, and then of the second.
///
/// When an element is there too often it is a long one and not always the longest.
fn common(a: &[Option<u32>], b: &[Option<u32>]) -> Vec<(usize, usize)> {
    let mut counts: BTreeMap<u32, (usize, usize)> = BTreeMap::new();
    a.iter()
        .flatten()
        .for_each(|k| counts.entry(*k).or_default().0 += 1);
    b.iter()
        .flatten()
        .for_each(|k| counts.entry(*k).or_default().1 += 1);
    if counts.values().all(|(n, m)| n.saturating_mul(*m) <= MANY) {
        return longest(a, b);
    }
    let equal = |(x, y): &(&Option<u32>, &Option<u32>)| x.is_some() && x == y;
    let front = a.iter().zip(b).take_while(equal).count();
    let (a, b) = (a.get(front..).unwrap_or(&[]), b.get(front..).unwrap_or(&[]));
    let back = a.iter().rev().zip(b.iter().rev()).take_while(equal).count();
    let (m, n) = (a.len() - back, b.len() - back);
    let inner = longest(a.get(..m).unwrap_or(&[]), b.get(..n).unwrap_or(&[]));
    let inner = inner.into_iter().map(|(i, j)| (i + front, j + front));
    let first = (0..front).map(|i| (i, i)).chain(inner);
    first
        .chain((0..back).map(|i| (front + m + i, front + n + i)))
        .collect()
}

fn longest(a: &[Option<u32>], b: &[Option<u32>]) -> Vec<(usize, usize)> {
    let mut there: BTreeMap<u32, (usize, Vec<usize>)> = BTreeMap::new();
    for (j, key) in b.iter().enumerate() {
        if let Some(key) = key {
            there.entry(*key).or_default().1.push(j);
        }
    }
    for key in a.iter().flatten() {
        if let Some((count, _)) = there.get_mut(key) {
            *count += 1;
        }
    }
    // Of an element that is there very often the n-th is taken for the n-th.
    let mut seen: BTreeMap<u32, usize> = BTreeMap::new();
    let rows: Vec<Vec<usize>> = a
        .iter()
        .map(|key| {
            let Some((key, (count, places))) = key.and_then(|k| Some((k, there.get(&k)?))) else {
                return Vec::new();
            };
            if count.saturating_mul(places.len()) <= MANY {
                return places.clone();
            }
            let n = seen.entry(key).or_default();
            *n += 1;
            places.get(*n - 1).copied().into_iter().collect()
        })
        .collect();
    let mut best = Best::new(b.len());
    let mut lengths: Vec<Vec<u64>> = Vec::with_capacity(rows.len());
    for row in rows.iter().rev() {
        let own: Vec<u64> = row.iter().map(|j| 1 + best.above(*j)).collect();
        row.iter().zip(&own).for_each(|(j, n)| best.set(*j, *n));
        lengths.push(own);
    }
    lengths.reverse();
    let mut rest = lengths.iter().flatten().copied().max().unwrap_or(0);
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, (row, lengths)) in rows.iter().zip(&lengths).enumerate() {
        let last = out.last().map(|(_, j)| *j);
        let mut fits = row.iter().zip(lengths);
        let next = fits.find(|(j, n)| **n == rest && last.is_none_or(|l| **j > l));
        if let Some((j, _)) = next.filter(|_| rest > 0) {
            out.push((i, *j));
            rest -= 1;
        }
    }
    out
}

/// Equal texts as equal numbers.
#[derive(Default)]
struct Numbers(BTreeMap<String, u32>);

impl Numbers {
    fn of(&mut self, text: String) -> u32 {
        let next = u32::try_from(self.0.len()).unwrap_or(u32::MAX);
        *self.0.entry(text).or_insert(next)
    }
}

/// What a node says, as numbers that are equal for equal things.
#[derive(Clone, Copy)]
struct Says {
    /// its kind
    kind: u32,
    /// its kind and fields: the content key of 10.1
    own: u32,
    /// and its name, and all that stands in it
    all: u32,
    /// It says something beside its kind.
    much: bool,
}

/// The nodes of the text `a` and those of `b`, an edit of it, that are the same.
pub(crate) struct Matching<'t> {
    a: &'t Tree,
    b: &'t Tree,
    /// by the nodes of `a`
    pub to: Vec<Option<usize>>,
    /// by the nodes of `b`
    pub from: Vec<Option<usize>>,
    /// The ids of the nodes of `b` that are matched, and those they stand for.
    ids: BTreeMap<RecordId, RecordId>,
    says_a: Vec<Says>,
    says_b: Vec<Says>,
}

/// What stands in the same gap of two bodies.
type Gap = (Vec<usize>, Vec<usize>);

impl<'t> Matching<'t> {
    fn none(a: &'t Tree, b: &'t Tree) -> Matching<'t> {
        Matching {
            a,
            b,
            to: vec![None; a.nodes.len()],
            from: vec![None; b.nodes.len()],
            ids: BTreeMap::new(),
            says_a: Vec::new(),
            says_b: Vec::new(),
        }
    }

    /// Two trees of one text.
    pub fn same(a: &'t Tree, b: &'t Tree) -> Matching<'t> {
        let mut m = Matching::none(a, b);
        for n in 0..a.nodes.len().min(b.nodes.len()) {
            m.link(n, n);
        }
        m
    }

    /// All nodes are matched, and each says what the other does.
    pub fn is_whole(&self) -> bool {
        let none = BTreeMap::new();
        let text = |n: &Node, ids: &BTreeMap<RecordId, RecordId>| {
            let fields = n.fields.iter();
            let fields = fields.map(|(k, v)| (relabel(k, ids), relabel(v, ids)));
            (
                relabel_kind(&n.kind, ids),
                fields.collect::<BTreeMap<_, _>>(),
            )
        };
        let mut nodes = self.a.nodes.iter().zip(&self.b.nodes);
        self.a.nodes.len() == self.b.nodes.len()
            && nodes.all(|(x, y)| {
                (x.parent, &x.name, &x.note) == (y.parent, &y.name, &y.note)
                    && text(x, &none) == text(y, &self.ids)
            })
    }

    /// Step 3 of 10.4.
    pub fn new(a: &'t Tree, b: &'t Tree) -> Matching<'t> {
        let mut m = Matching::none(a, b);
        m.certain();
        while m.gaps(true) || m.gaps(false) {
            m.certain();
        }
        m
    }

    /// Only what needs no guess.
    pub fn sure(a: &'t Tree, b: &'t Tree) -> Matching<'t> {
        let mut m = Matching::none(a, b);
        m.certain();
        m
    }

    pub fn link(&mut self, a: usize, b: usize) -> bool {
        let (Some(x), Some(y)) = (self.a.nodes.get(a), self.b.nodes.get(b)) else {
            return false;
        };
        let (Some(to), Some(from)) = (self.to.get_mut(a), self.from.get_mut(b)) else {
            return false;
        };
        if to.is_some() || from.is_some() {
            return false;
        }
        (*to, *from) = (Some(b), Some(a));
        self.ids.insert(y.id, x.id);
        // The arm of an `if` goes with it.
        let arm = |t: &Tree, n: &Node| {
            let is_else = |c: &&usize| t.nodes.get(**c).is_some_and(|c| c.kind == RecordKind::Else);
            n.children.iter().find(is_else).copied()
        };
        if x.kind == RecordKind::If {
            if let (Some(a), Some(b)) = (arm(self.a, x), arm(self.b, y)) {
                self.link(a, b);
            }
        }
        true
    }

    /// The ids of the nodes of `b` that are known, and those they stand for.
    pub fn ids(&self) -> &BTreeMap<RecordId, RecordId> {
        &self.ids
    }

    /// A node of `b` stands for a record that is no node of `a`. What mentions it is compared with that.
    pub fn stands_for(&mut self, b: usize, id: RecordId) {
        if let Some(node) = self.b.nodes.get(b) {
            self.ids.insert(node.id, id);
        }
    }

    /// Everything that follows from what is matched already.
    pub fn certain(&mut self) {
        loop {
            self.look();
            let mut more = self.by_id();
            more |= self.names();
            more |= self.names_elsewhere();
            more |= self.siblings();
            more |= self.holders();
            more |= self.moved_away();
            more |= self.bodies();
            if !more {
                return;
            }
        }
    }

    /// Works out what the nodes say, in the ids of `a` as far as they are known.
    fn look(&mut self) {
        let mut numbers = Numbers::default();
        let none = BTreeMap::new();
        let mut says = |tree: &Tree, ids: &BTreeMap<RecordId, RecordId>| {
            let mut out: Vec<Says> = Vec::with_capacity(tree.nodes.len());
            // A node stands before those in it, so from behind they are known.
            let mut inside: BTreeMap<usize, u32> = BTreeMap::new();
            for (n, node) in tree.nodes.iter().enumerate().rev() {
                let word = kind_word(&relabel_kind(&node.kind, ids));
                let mut own = word.clone();
                for (key, text) in &node.fields {
                    let (key, text) = (relabel(key, ids), relabel(text, ids));
                    own.push_str(&format!("\u{0}{key}\u{1}{text}"));
                }
                let mut all = format!("{}\u{2}{own}", node.name.as_deref().unwrap_or(""));
                for c in &node.children {
                    let c = inside.get(c).copied().unwrap_or(u32::MAX);
                    all.push_str(&format!("\u{3}{c}"));
                }
                let all = numbers.of(all);
                inside.insert(n, all);
                out.push(Says {
                    kind: numbers.of(word),
                    own: numbers.of(own),
                    all,
                    much: !node.fields.is_empty() || !node.children.is_empty(),
                });
            }
            out.reverse();
            out
        };
        self.says_a = says(self.a, &none);
        self.says_b = says(self.b, &self.ids);
    }

    fn free_a(&self, n: usize) -> bool {
        self.to.get(n) == Some(&None)
    }

    fn free_b(&self, n: usize) -> bool {
        self.from.get(n) == Some(&None)
    }

    fn same_kind(&self, a: usize, b: usize) -> bool {
        let kinds = self.says_a.get(a).zip(self.says_b.get(b));
        kinds.is_some_and(|(x, y)| x.kind == y.kind)
    }

    /// A statement that is written with the id of a record is that record.
    fn by_id(&mut self) -> bool {
        let mut found = Vec::new();
        let given = self.a.nodes.iter().enumerate();
        let given: BTreeMap<RecordId, usize> = given
            .filter_map(|(i, n)| Some((n.given?, i)))
            .rev()
            .collect();
        for (j, node) in self.b.nodes.iter().enumerate() {
            // It may be written with an id in the first text that is not that of its record.
            let at = |id: &RecordId| given.get(id).or_else(|| self.a.at.get(id));
            let i = node.given.as_ref().and_then(at);
            found.extend(i.filter(|i| self.same_kind(**i, j)).map(|i| (*i, j)));
        }
        self.link_all(found)
    }

    fn link_all(&mut self, found: Vec<(usize, usize)>) -> bool {
        found
            .into_iter()
            .fold(false, |more, (i, j)| self.link(i, j) || more)
    }

    /// The pairs of bodies that belong together: that of the file, and those of matched nodes that `fit`.
    fn pairs(&self, fit: impl Fn(&Node) -> bool) -> Vec<(Option<usize>, Option<usize>)> {
        let mut out = vec![(None, None)];
        for (i, j) in self.to.iter().enumerate() {
            if j.is_some() && self.a.nodes.get(i).is_some_and(&fit) {
                out.push((Some(i), *j));
            }
        }
        out
    }

    /// "Named nodes match by name and kind, wherever in the scope they now stand." The helper `let`s of several loops may
    /// have one name; each belongs to its loop.
    fn names(&mut self) -> bool {
        let mut more = false;
        for (i, j) in self.pairs(|n| n.kind.opens_scope()) {
            let (x, y) = (self.a.members(i), self.b.members(j));
            more |= self.by_name(&x, &y, true);
        }
        for (i, j) in self.pairs(|n| !n.children.is_empty()) {
            let (a, b) = (self.a, self.b);
            more |= self.by_name(a.below(i), b.below(j), false);
        }
        more
    }

    fn by_name(&mut self, x: &[usize], y: &[usize], scope: bool) -> bool {
        let mut found: BTreeMap<(u32, Sym), Gap> = BTreeMap::new();
        for i in x.iter().filter(|i| self.free_a(**i)) {
            let node = self.a.nodes.get(*i).zip(self.says_a.get(*i));
            if let Some((name, says)) = node.and_then(|(n, s)| Some((n.name.clone()?, s))) {
                found.entry((says.kind, name)).or_default().0.push(*i);
            }
        }
        for j in y.iter().filter(|j| self.free_b(**j)) {
            let node = self.b.nodes.get(*j).zip(self.says_b.get(*j));
            if let Some((name, says)) = node.and_then(|(n, s)| Some((n.name.clone()?, s))) {
                found.entry((says.kind, name)).or_default().1.push(*j);
            }
        }
        let mut more = false;
        for (x, y) in found.into_values() {
            let first = x.first().and_then(|i| self.a.nodes.get(*i));
            let several = x.len() > 1 || y.len() > 1;
            if several && scope && first.is_some_and(|n| n.kind == RecordKind::Let) {
                continue;
            }
            more |= self.in_turn(x, y);
        }
        more
    }

    /// Pairs nodes of one kind: first those that say the same, then the rest, in order.
    fn in_turn(&mut self, x: Vec<usize>, mut y: Vec<usize>) -> bool {
        let mut found = Vec::new();
        let mut rest = Vec::new();
        for i in x {
            let own = self.says_a.get(i).filter(|s| s.much).map(|s| s.own);
            let same = |j: &usize| own.is_some() && self.says_b.get(*j).map(|s| s.own) == own;
            match y.iter().position(same) {
                Some(at) => found.push((i, y.remove(at))),
                None => rest.push(i),
            }
        }
        found.extend(rest.into_iter().zip(y));
        self.link_all(found)
    }

    /// The only node of its name and kind that is left on either side has moved to another scope.
    fn names_elsewhere(&mut self) -> bool {
        let key = |n: &Node, s: &Says| Some((s.kind, n.name.clone()?));
        self.only(key)
    }

    /// The only unnamed statement that says just this has moved to another body.
    fn moved_away(&mut self) -> bool {
        let key = |n: &Node, s: &Says| {
            let plain = n.name.is_none() && !n.nameless() && n.kind != RecordKind::Else;
            (plain && s.much).then_some(s.all)
        };
        self.only(key)
    }

    /// Pairs the nodes whose key no other free node on its side has.
    fn only<K: Ord>(&mut self, key: impl Fn(&Node, &Says) -> Option<K>) -> bool {
        let mut found: BTreeMap<K, Gap> = BTreeMap::new();
        for (i, (n, s)) in self.a.nodes.iter().zip(&self.says_a).enumerate() {
            if let Some(k) = key(n, s).filter(|_| self.free_a(i)) {
                found.entry(k).or_default().0.push(i);
            }
        }
        for (j, (n, s)) in self.b.nodes.iter().zip(&self.says_b).enumerate() {
            if let Some(k) = key(n, s).filter(|_| self.free_b(j)) {
                found.entry(k).or_default().1.push(j);
            }
        }
        let one = |(x, y): Gap| match (x.as_slice(), y.as_slice()) {
            ([i], [j]) => Some((*i, *j)),
            _ => None,
        };
        let found = found.into_values().filter_map(one).collect();
        self.link_all(found)
    }

    /// Aligns two bodies. A matched node is equal to its partner, a free one to a free one of the same `key`.
    fn align(
        &self,
        x: &[usize],
        y: &[usize],
        key: impl Fn(&Node, &Says) -> Option<u32>,
    ) -> Vec<(usize, usize)> {
        // The numbers of what nodes say are small; those of partners are counted from above.
        let partner = |i: usize| Some(u32::MAX - u32::try_from(i).unwrap_or(0));
        let left: Vec<Option<u32>> = x
            .iter()
            .map(|i| match self.to.get(*i)? {
                Some(_) => partner(*i),
                None => key(self.a.nodes.get(*i)?, self.says_a.get(*i)?),
            })
            .collect();
        let right: Vec<Option<u32>> = y
            .iter()
            .map(|j| match self.from.get(*j)? {
                Some(i) => partner(*i),
                None => key(self.b.nodes.get(*j)?, self.says_b.get(*j)?),
            })
            .collect();
        common(&left, &right)
    }

    /// "Unnamed siblings are aligned as sequences (longest common subsequence over the content key)", and what then is left
    /// over of equal ones has changed its place. The sections of a definition and its `defaults` are known by their kind.
    fn siblings(&mut self) -> bool {
        let mut more = false;
        let plain = |n: &Node| n.name.is_none() && !n.nameless() && n.kind != RecordKind::Else;
        for (i, j) in self.pairs(|n| !n.children.is_empty()) {
            let (x, y) = (self.a.below(i), self.b.below(j));
            let say = |n: &Node, s: &Says| (plain(n) && s.much).then_some(s.all);
            let found = self.align(x, y, say).into_iter();
            let found = found.filter_map(|(p, q)| Some((*x.get(p)?, *y.get(q)?)));
            more |= self.link_all(found.collect());

            let mut rest: BTreeMap<(u32, bool), Gap> = BTreeMap::new();
            let single =
                |n: &Node| matches!(n.kind, RecordKind::Section(_) | RecordKind::Defaults(_));
            for i in x.iter().filter(|i| self.free_a(**i)) {
                if let (Some(n), Some(s)) = (self.a.nodes.get(*i), self.says_a.get(*i)) {
                    if plain(n) && s.much {
                        rest.entry((s.all, false)).or_default().0.push(*i);
                    }
                    if plain(n) && single(n) {
                        rest.entry((s.kind, true)).or_default().0.push(*i);
                    }
                }
            }
            for j in y.iter().filter(|j| self.free_b(**j)) {
                if let (Some(n), Some(s)) = (self.b.nodes.get(*j), self.says_b.get(*j)) {
                    if plain(n) && s.much {
                        rest.entry((s.all, false)).or_default().1.push(*j);
                    }
                    if plain(n) && single(n) {
                        rest.entry((s.kind, true)).or_default().1.push(*j);
                    }
                }
            }
            for ((_, by_kind), (x, y)) in rest {
                if !by_kind || (x.len() == 1 && y.len() == 1) {
                    more |= self.link_all(x.into_iter().zip(y).collect());
                }
            }
        }
        more
    }

    /// A loop, an arm or an unnamed group is the one that held most of what it holds.
    fn holders(&mut self) -> bool {
        let mut votes: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for (i, j) in self.to.iter().enumerate() {
            let parents = self.a.nodes.get(i).zip(j.and_then(|j| self.b.nodes.get(j)));
            let Some((x, y)) = parents.and_then(|(x, y)| Some((x.parent?, y.parent?))) else {
                continue;
            };
            let unnamed = |t: &Tree, n: usize| {
                let node = t.nodes.get(n);
                node.is_some_and(|n| {
                    n.name.is_none() && !n.nameless() && n.kind != RecordKind::Else
                })
            };
            let fit = self.free_a(x) && self.free_b(y) && self.same_kind(x, y);
            if fit && unnamed(self.a, x) && unnamed(self.b, y) {
                *votes.entry((x, y)).or_default() += 1;
            }
        }
        let mut order: Vec<_> = votes.into_iter().collect();
        order.sort_by_key(|(pair, count)| (Reverse(*count), *pair));
        self.link_all(order.into_iter().map(|(pair, _)| pair).collect())
    }

    /// Loops and arms that say the same and hold something else.
    fn bodies(&mut self) -> bool {
        let mut more = false;
        for (i, j) in self.pairs(|n| !n.children.is_empty()) {
            let (x, y) = (self.a.below(i), self.b.below(j));
            let say = |n: &Node, s: &Says| {
                let holds = matches!(n.kind, RecordKind::For | RecordKind::If | RecordKind::Group);
                (holds && n.name.is_none() && !n.nameless() && !n.fields.is_empty())
                    .then_some(s.own)
            };
            let found = self.align(x, y, say).into_iter();
            let found = found.filter_map(|(p, q)| Some((*x.get(p)?, *y.get(q)?)));
            more |= self.link_all(found.collect());
        }
        more
    }

    /// "Leftovers of the same kind in the same gap pair up in order, named or not." In the first round only those that
    /// both have a name, or that both hold others.
    fn gaps(&mut self, first: bool) -> bool {
        let mut more = false;
        for (i, j) in self.pairs(|n| !n.children.is_empty()) {
            let (x, y) = (self.a.below(i), self.b.below(j));
            let fixed = self.align(x, y, |_, _| None);
            let ends = fixed.iter().copied().chain([(x.len(), y.len())]);
            let (mut p, mut q) = (0, 0);
            let mut gaps: Vec<Gap> = Vec::new();
            for (r, s) in ends {
                let part = |list: &[usize], from: usize, to: usize| {
                    list.get(from..to).unwrap_or(&[]).to_vec()
                };
                gaps.push((part(x, p, r), part(y, q, s)));
                (p, q) = (r + 1, s + 1);
            }
            for (x, y) in gaps {
                let mut kinds: BTreeMap<(u32, u8), Gap> = BTreeMap::new();
                let sort = |n: &Node| match first {
                    true if n.name.is_some() || n.nameless() => Some(1),
                    true if n.kind.is_control() || n.kind == RecordKind::Group => Some(2),
                    true => None,
                    false => Some(0),
                };
                for i in x.into_iter().filter(|i| self.free_a(*i)) {
                    let node = self.a.nodes.get(i).filter(|n| n.kind != RecordKind::Else);
                    if let (Some(sort), Some(s)) = (node.and_then(sort), self.says_a.get(i)) {
                        kinds.entry((s.kind, sort)).or_default().0.push(i);
                    }
                }
                for j in y.into_iter().filter(|j| self.free_b(*j)) {
                    // What is written with an id of its own is no other record.
                    let node = self
                        .b
                        .nodes
                        .get(j)
                        .filter(|n| n.kind != RecordKind::Else && !n.nameless());
                    if let (Some(sort), Some(s)) = (node.and_then(sort), self.says_b.get(j)) {
                        kinds.entry((s.kind, sort)).or_default().1.push(j);
                    }
                }
                for (x, y) in kinds.into_values() {
                    more |= self.in_turn(x, y);
                }
            }
        }
        more
    }
}
