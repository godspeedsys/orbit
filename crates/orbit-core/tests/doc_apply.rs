//! Every row of the case table of `Document::apply` (10.2), the further vectors that 10.7 case 8 lists, and the choices
//! the table leaves open. Each case is also a conformance vector in `tests/vectors/apply.json`.

mod doc_support;

use doc_support::*;
use orbit_core::doc::Adjustment::*;
use orbit_core::doc::*;
use orbit_core::expr::KindRef;
use orbit_core::ids::*;

struct Case {
    name: &'static str,
    row: &'static str,
    /// the changes c(1), c(2), … before the one that is tested
    setup: Vec<Vec<Op>>,
    ops: Vec<Op>,
    adjusted: Vec<(usize, Adjustment)>,
    after: &'static str,
}

fn renamed(id: u128, name: &str) -> Adjustment {
    Renamed(r(id), name.into())
}

/// `g[x] a b`: a group with a wall in it, and two walls.
fn base() -> Vec<Op> {
    vec![group(1, None, None, "g"), insert(2, None, Some(1), "a"), insert(3, None, Some(2), "b"), insert(4, Some(1), None, "x")]
}

fn kinds() -> Vec<Op> {
    let kind = |id, kind| insert_kind(id, None, Some(id - 1), kind, "");
    vec![
        kind(1, RecordKind::Let),
        kind(2, RecordKind::Param),
        kind(3, RecordKind::Require),
        kind(4, RecordKind::Defaults(KindRef::Builtin("wall".into()))),
        kind(5, RecordKind::Define),
        kind(6, RecordKind::If),
        kind(7, RecordKind::For),
        kind(8, RecordKind::Group),
        insert_kind(9, Some(6), None, RecordKind::Else, ""),
        insert_kind(10, Some(5), None, RecordKind::Section("symbol".into()), ""),
    ]
}
const KINDS: &str = "#1 #2 #3 #4 #5[#10] #6[#9] #7 #8";

fn exists() -> Vec<Case> {
    let row = "Insert of an id that exists, live or deleted";
    vec![
        Case { name: "insert_exists_live", row, setup: vec![base()], ops: vec![insert(2, Some(1), None, "z")], adjusted: vec![(0, Exists)], after: "g[x] a b" },
        Case { name: "insert_exists_deleted", row, setup: vec![base(), vec![del(2)]], ops: vec![insert(2, None, None, "z")], adjusted: vec![(0, Exists)], after: "g[x] -a b" },
        // The id is looked at before the parent.
        Case { name: "insert_exists_under_missing_parent", row, setup: vec![base()], ops: vec![insert(2, Some(99), None, "z")], adjusted: vec![(0, Exists)], after: "g[x] a b" },
    ]
}

fn bad_parent() -> Vec<Case> {
    let row = "Insert or Move under a parent that never existed; under a Let, Param, Require or Defaults; of an Else under anything but an If; of a Section under anything but a Define";
    let section = || RecordKind::Section("void".into());
    let refused = |name, op| Case { name, row, setup: vec![kinds()], ops: vec![op], adjusted: vec![(0, BadParent)], after: KINDS };
    vec![
        refused("insert_under_missing", insert(20, Some(99), None, "")),
        refused("insert_under_itself", insert(20, Some(20), None, "")),
        refused("insert_under_let", insert(20, Some(1), None, "")),
        refused("insert_under_param", insert(20, Some(2), None, "")),
        refused("insert_under_require", insert(20, Some(3), None, "")),
        refused("insert_under_defaults", insert(20, Some(4), None, "")),
        refused("insert_else_at_root", insert_kind(20, None, None, RecordKind::Else, "")),
        refused("insert_else_under_for", insert_kind(20, Some(7), None, RecordKind::Else, "")),
        refused("insert_section_at_root", insert_kind(20, None, None, section(), "")),
        refused("insert_section_under_group", insert_kind(20, Some(8), None, section(), "")),
        refused("move_under_missing", mv(8, Some(99), None)),
        refused("move_under_let", mv(8, Some(1), None)),
        refused("move_under_param", mv(8, Some(2), None)),
        refused("move_under_require", mv(8, Some(3), None)),
        refused("move_under_defaults", mv(8, Some(4), None)),
        refused("move_else_to_root", mv(9, None, None)),
        refused("move_else_under_for", mv(9, Some(7), None)),
        refused("move_section_to_root", mv(10, None, None)),
        refused("move_section_under_group", mv(10, Some(8), None)),
        // A `Let` under itself is a bad parent before it is a cycle.
        refused("move_let_under_itself", mv(1, Some(1), None)),
        Case {
            name: "insert_else_and_section_where_they_belong",
            row,
            setup: vec![kinds()],
            ops: vec![insert_kind(20, Some(6), Some(9), RecordKind::Else, ""), insert_kind(21, Some(5), None, section(), "")],
            adjusted: vec![],
            after: "#1 #2 #3 #4 #5[#21 #10] #6[#9 #20] #7 #8",
        },
    ]
}

fn under_deleted() -> Vec<Case> {
    let row = "Insert or Move under a deleted parent; Restore under a deleted ancestor";
    let setup = || vec![base(), vec![del(1)]];
    vec![
        Case { name: "insert_under_deleted", row, setup: setup(), ops: vec![insert(5, Some(1), Some(4), "y")], adjusted: vec![(0, UnderDeleted)], after: "-g[x y] a b" },
        // Hidden records occupy no names, so the second `x` is not renamed.
        Case { name: "insert_under_deleted_takes_no_name", row, setup: setup(), ops: vec![insert(5, Some(1), Some(4), "x")], adjusted: vec![(0, UnderDeleted)], after: "-g[x x] a b" },
        Case { name: "insert_under_child_of_deleted", row, setup: setup(), ops: vec![insert(5, Some(4), None, "y")], adjusted: vec![(0, UnderDeleted)], after: "-g[x[y]] a b" },
        Case { name: "move_under_deleted", row, setup: setup(), ops: vec![mv(2, Some(1), None)], adjusted: vec![(0, UnderDeleted), (0, Replaced(c(1)))], after: "-g[a x] b" },
        Case { name: "restore_under_deleted", row, setup: vec![base(), vec![del(4)], vec![del(1)]], ops: vec![restore(4)], adjusted: vec![(0, UnderDeleted), (0, Replaced(c(2)))], after: "-g[x] a b" },
        // The table names only the three ops; a write to a record that an ancestor hides is as invisible, and says so.
        Case {
            name: "write_under_deleted",
            row,
            setup: setup(),
            ops: vec![set(4, "w", "1m"), name(4, "y"), note(4, "n")],
            adjusted: vec![(0, UnderDeleted), (1, UnderDeleted), (1, Replaced(c(1))), (2, UnderDeleted), (2, Replaced(c(1)))],
            after: "-g[y{w=1m}\"n\"] a b",
        },
    ]
}

fn anchors() -> Vec<Case> {
    let missing = "Insert or Move whose after is not a child of that parent";
    let itself = "Move whose after is the record itself";
    let same = "two Inserts behind the same sibling";
    vec![
        Case { name: "insert_anchor_never_existed", row: missing, setup: vec![base()], ops: vec![insert(5, None, Some(99), "c")], adjusted: vec![(0, AnchorMissing)], after: "g[x] a b c" },
        Case { name: "insert_anchor_elsewhere", row: missing, setup: vec![base()], ops: vec![insert(5, None, Some(4), "c")], adjusted: vec![(0, AnchorMissing)], after: "g[x] a b c" },
        Case { name: "insert_anchor_itself", row: missing, setup: vec![base()], ops: vec![insert(5, None, Some(5), "c")], adjusted: vec![(0, AnchorMissing)], after: "g[x] a b c" },
        Case { name: "insert_anchor_in_empty_parent", row: missing, setup: vec![base()], ops: vec![insert(5, Some(2), Some(3), "c")], adjusted: vec![(0, AnchorMissing)], after: "g[x] a[c] b" },
        Case { name: "insert_anchor_deleted", row: missing, setup: vec![base(), vec![del(2)]], ops: vec![insert(5, None, Some(2), "c")], adjusted: vec![], after: "g[x] -a c b" },
        Case { name: "move_anchor_missing", row: missing, setup: vec![base()], ops: vec![mv(2, None, Some(4))], adjusted: vec![(0, AnchorMissing), (0, Replaced(c(1)))], after: "g[x] b a" },
        Case { name: "move_anchor_itself", row: itself, setup: vec![base()], ops: vec![mv(3, None, Some(3))], adjusted: vec![(0, Replaced(c(1)))], after: "b g[x] a" },
        Case { name: "move_anchor_itself_new_parent", row: itself, setup: vec![base()], ops: vec![mv(3, Some(1), Some(3))], adjusted: vec![(0, Replaced(c(1)))], after: "g[b x] a" },
        Case { name: "move_to_where_it_is", row: itself, setup: vec![base()], ops: vec![mv(3, None, Some(2))], adjusted: vec![(0, Replaced(c(1)))], after: "g[x] a b" },
        Case { name: "inserts_behind_one_sibling", row: same, setup: vec![base(), vec![insert(5, None, Some(2), "p")]], ops: vec![insert(6, None, Some(2), "q")], adjusted: vec![], after: "g[x] a q p b" },
        Case {
            name: "insert_runs_stay_together",
            row: same,
            setup: vec![base(), vec![insert(5, None, Some(2), "p1"), insert(6, None, Some(5), "p2")]],
            ops: vec![insert(7, None, Some(2), "q1"), insert(8, None, Some(7), "q2")],
            adjusted: vec![],
            after: "g[x] a q1 q2 p1 p2 b",
        },
        Case { name: "inserts_first", row: same, setup: vec![base(), vec![insert(5, None, None, "p")]], ops: vec![insert(6, None, None, "q")], adjusted: vec![], after: "q p g[x] a b" },
    ]
}

fn on_tombstone() -> Vec<Case> {
    let row = "SetField, SetName, SetNote, Move on a deleted record";
    let setup = || vec![base(), vec![del(2)]];
    vec![
        Case { name: "set_field_on_tombstone", row, setup: setup(), ops: vec![set(2, "w", "1m")], adjusted: vec![(0, OnTombstone)], after: "g[x] -a{w=1m} b" },
        Case { name: "set_name_on_tombstone", row, setup: setup(), ops: vec![name(2, "c")], adjusted: vec![(0, OnTombstone), (0, Replaced(c(1)))], after: "g[x] -c b" },
        // A tombstone holds no name, so it can be given one that is taken.
        Case { name: "set_taken_name_on_tombstone", row, setup: setup(), ops: vec![name(2, "b")], adjusted: vec![(0, OnTombstone), (0, Replaced(c(1)))], after: "g[x] -b b" },
        Case { name: "set_note_on_tombstone", row, setup: setup(), ops: vec![note(2, "n")], adjusted: vec![(0, OnTombstone), (0, Replaced(c(1)))], after: "g[x] -a\"n\" b" },
        Case { name: "move_on_tombstone", row, setup: setup(), ops: vec![mv(2, Some(1), None)], adjusted: vec![(0, OnTombstone), (0, Replaced(c(1)))], after: "g[-a x] b" },
        Case {
            name: "restore_brings_back_the_edited_record",
            row,
            setup: vec![base(), vec![del(2)], vec![set(2, "w", "1m"), name(2, "c"), mv(2, Some(1), None)]],
            ops: vec![restore(2)],
            adjusted: vec![(0, Replaced(c(2)))],
            after: "g[c{w=1m} x] b",
        },
        // Every remark at once, in their fixed order.
        Case {
            name: "move_with_every_remark",
            row,
            setup: vec![base(), vec![del(1), del(2)]],
            ops: vec![mv(2, Some(1), Some(3))],
            adjusted: vec![(0, UnderDeleted), (0, AnchorMissing), (0, OnTombstone), (0, Replaced(c(1)))],
            after: "-g[x -a] b",
        },
    ]
}

fn no_such_record() -> Vec<Case> {
    let row = "any op on an id that never existed";
    let none = |name, op| Case { name, row, setup: vec![base()], ops: vec![op], adjusted: vec![(0, NoSuchRecord)], after: "g[x] a b" };
    vec![
        none("set_field_no_record", set(99, "w", "1m")),
        // The record is looked for before the key, the name, the parent and the guard.
        none("set_bad_field_no_record", set(99, "9", "1m")),
        none("set_name_no_record", name(99, "z")),
        none("set_note_no_record", note(99, "z")),
        none("move_no_record", mv(99, Some(98), None)),
        none("delete_no_record", del(99)),
        none("restore_no_record", restore(99)),
        none("guarded_no_record", guard(c(9), del(99), c(8))),
    ]
}

fn cycle() -> Vec<Case> {
    let row = "Move that would make a record its own ancestor";
    let setup = || vec![vec![group(1, None, None, "g"), group(2, Some(1), None, "h"), group(3, Some(2), None, "i")]];
    vec![
        Case { name: "move_under_itself", row, setup: setup(), ops: vec![mv(1, Some(1), None)], adjusted: vec![(0, Cycle)], after: "g[h[i]]" },
        Case { name: "move_under_child", row, setup: setup(), ops: vec![mv(1, Some(2), None)], adjusted: vec![(0, Cycle)], after: "g[h[i]]" },
        Case { name: "move_under_grandchild", row, setup: setup(), ops: vec![mv(1, Some(3), None)], adjusted: vec![(0, Cycle)], after: "g[h[i]]" },
        Case { name: "move_up_is_no_cycle", row, setup: setup(), ops: vec![mv(3, Some(1), None)], adjusted: vec![(0, Replaced(c(1)))], after: "g[i h]" },
    ]
}

const LONG: &str = "a23456789_123456789_123456789_123456789_123456789_123456789_1234"; // 64 characters

fn forced_renames() -> Vec<Case> {
    let row = "Insert, SetName, Move or Restore after which two live records of one scope would share a name";
    let control = |id, parent, after, kind| insert_kind(id, parent, after, kind, "");
    let r#let = |id, parent, name| insert_kind(id, parent, None, RecordKind::Let, name);
    vec![
        Case { name: "insert_taken_name", row, setup: vec![base()], ops: vec![insert(5, None, Some(3), "a")], adjusted: vec![(0, renamed(5, "a_2"))], after: "g[x] a b a_2" },
        Case { name: "insert_taken_twice", row, setup: vec![base()], ops: vec![insert(5, None, Some(3), "a"), insert(6, None, Some(5), "a")], adjusted: vec![(0, renamed(5, "a_2")), (1, renamed(6, "a_3"))], after: "g[x] a b a_2 a_3" },
        Case { name: "insert_takes_the_first_free_suffix", row, setup: vec![base(), vec![insert(5, None, None, "a_3"), insert(6, None, None, "a_2"), del(6)]], ops: vec![insert(7, None, Some(3), "a"), insert(8, None, Some(7), "a")], adjusted: vec![(0, renamed(7, "a_2")), (1, renamed(8, "a_4"))], after: "-a_2 a_3 g[x] a b a_2 a_4" },
        Case { name: "insert_suffix_on_suffix", row, setup: vec![vec![insert(1, None, None, "a_2")]], ops: vec![insert(2, None, None, "a_2")], adjusted: vec![(0, renamed(2, "a_2_2"))], after: "a_2_2 a_2" },
        Case { name: "insert_name_of_another_scope", row, setup: vec![base()], ops: vec![insert(5, Some(1), None, "a")], adjusted: vec![], after: "g[a x] a b" },
        Case { name: "insert_name_of_a_tombstone", row, setup: vec![base(), vec![del(2)]], ops: vec![insert(5, None, None, "a")], adjusted: vec![], after: "a g[x] -a b" },
        Case { name: "set_name_taken", row, setup: vec![base()], ops: vec![name(3, "a")], adjusted: vec![(0, Replaced(c(1))), (0, renamed(3, "a_2"))], after: "g[x] a a_2" },
        Case { name: "set_name_to_its_own", row, setup: vec![base()], ops: vec![name(3, "b")], adjusted: vec![(0, Replaced(c(1)))], after: "g[x] a b" },
        Case { name: "move_into_scope_with_name", row, setup: vec![base(), vec![name(4, "a")]], ops: vec![mv(4, None, None)], adjusted: vec![(0, Replaced(c(1))), (0, renamed(4, "a_2"))], after: "a_2 g a b" },
        Case { name: "move_within_scope_keeps_names", row, setup: vec![base()], ops: vec![mv(3, None, None)], adjusted: vec![(0, Replaced(c(1)))], after: "b g[x] a" },
        Case { name: "restore_onto_taken_name", row, setup: vec![base(), vec![del(2)], vec![insert(5, None, None, "a")]], ops: vec![restore(2)], adjusted: vec![(0, Replaced(c(2))), (0, renamed(2, "a_2"))], after: "a g[x] a_2 b" },
        // Control records are transparent: what is in them enters the scope with them, in document order.
        Case {
            name: "move_loop_with_named_blocks",
            row,
            setup: vec![vec![insert(1, None, None, "a"), insert(2, None, None, "b"), group(3, None, None, "g"), control(4, Some(3), None, RecordKind::For), insert(5, Some(4), None, "b"), control(6, Some(4), None, RecordKind::If), insert(7, Some(6), None, "a")]],
            ops: vec![mv(4, None, None)],
            adjusted: vec![(0, Replaced(c(1))), (0, renamed(7, "a_2")), (0, renamed(5, "b_2"))],
            after: "#4[#6[a_2] b_2] g b a",
        },
        // A name that an incoming record brings with it is not free, so one rename never causes another.
        Case {
            name: "move_loop_that_holds_the_suffix",
            row,
            setup: vec![vec![insert(1, None, None, "a"), group(3, None, None, "g"), control(4, Some(3), None, RecordKind::For), insert(5, Some(4), None, "a_2"), insert(6, Some(4), None, "a")]],
            ops: vec![mv(4, None, None)],
            adjusted: vec![(0, Replaced(c(1))), (0, renamed(6, "a_3"))],
            after: "#4[a_3 a_2] g a",
        },
        // A block is transparent too: only `Group`, `Define` and `Section` open a scope.
        Case { name: "blocks_open_no_scope", row, setup: vec![base()], ops: vec![insert(5, Some(2), None, "b")], adjusted: vec![(0, renamed(5, "b_2"))], after: "g[x] a[b_2] b" },
        Case { name: "definitions_and_sections_open_scopes", row, setup: vec![vec![insert_kind(1, None, None, RecordKind::Define, "d"), insert(2, Some(1), None, "a"), insert_kind(3, Some(1), None, RecordKind::Section("symbol".into()), "")]], ops: vec![insert(4, Some(3), None, "a"), insert(5, None, None, "a")], adjusted: vec![], after: "a d[#3[a] a]" },
        // A loop is a scope for the values directly in it, and for those alone.
        Case { name: "lets_of_a_loop_have_their_own_scope", row, setup: vec![vec![r#let(1, None, "n"), control(2, None, None, RecordKind::For), r#let(3, Some(2), "n")]], ops: vec![r#let(4, Some(2), "n"), insert(5, Some(2), None, "n")], adjusted: vec![(0, renamed(4, "n_2")), (1, renamed(5, "n_2"))], after: "#2[n_2 n_2 n] n" },
        Case { name: "move_let_out_of_a_loop", row, setup: vec![vec![r#let(1, None, "n"), control(2, None, None, RecordKind::For), r#let(3, Some(2), "n")]], ops: vec![mv(3, None, None)], adjusted: vec![(0, Replaced(c(1))), (0, renamed(3, "n_2"))], after: "n_2 #2 n" },
        // The scopes inside a subtree that was hidden may hold two of a name by now.
        Case {
            name: "restore_subtree_with_inner_collisions",
            row,
            setup: vec![base(), vec![del(1)], vec![insert(5, Some(1), Some(4), "x"), name(2, "g"), insert(6, Some(1), Some(5), "g")]],
            ops: vec![restore(1)],
            adjusted: vec![(0, Replaced(c(2))), (0, renamed(1, "g_2")), (0, renamed(5, "x_2"))],
            after: "g_2[x x_2 g] g b",
        },
        Case {
            name: "restore_leaves_inner_tombstones_alone",
            row,
            setup: vec![base(), vec![insert(5, Some(1), None, "y")], vec![del(5), del(1)], vec![name(5, "x")]],
            ops: vec![restore(1)],
            adjusted: vec![(0, Replaced(c(3)))],
            after: "g[-x x] a b",
        },
        Case {
            name: "move_out_from_under_a_tombstone",
            row,
            setup: vec![base(), vec![name(4, "a")], vec![del(1)]],
            ops: vec![mv(4, None, None)],
            adjusted: vec![(0, Replaced(c(1))), (0, renamed(4, "a_2"))],
            after: "a_2 -g a b",
        },
        Case {
            name: "move_out_from_under_a_tombstone_checks_inner_scopes",
            row,
            setup: vec![vec![group(1, None, None, "g"), group(2, Some(1), None, "h"), insert(3, Some(2), None, "x")], vec![del(1)], vec![insert(4, Some(2), None, "x")]],
            ops: vec![mv(2, None, None)],
            adjusted: vec![(0, Replaced(c(1))), (0, renamed(3, "x_2"))],
            after: "h[x x_2] -g",
        },
        Case { name: "insert_suffix_at_64_characters", row, setup: vec![vec![insert(1, None, None, LONG)]], ops: vec![insert(2, None, None, LONG)], adjusted: vec![(0, renamed(2, "a23456789_123456789_123456789_123456789_123456789_123456789_12_2"))], after: "a23456789_123456789_123456789_123456789_123456789_123456789_12_2 a23456789_123456789_123456789_123456789_123456789_123456789_1234" },
    ]
}

fn bad_names() -> Vec<Case> {
    let row = "a name that fails the lexical rule";
    let keys = "a field key that is neither an identifier nor a record id as spelled in 9.1, or is longer than 64 bytes";
    let set_bad = |label, bad| Case { name: label, row, setup: vec![base()], ops: vec![name(2, bad)], adjusted: vec![(0, BadName)], after: "g[x] a b" };
    let bad_key = |name, key| Case { name, row: keys, setup: vec![base()], ops: vec![set(2, key, "1m")], adjusted: vec![(0, BadName)], after: "g[x] a b" };
    vec![
        Case { name: "insert_bad_name", row, setup: vec![base()], ops: vec![insert(5, None, None, "two words")], adjusted: vec![(0, BadName)], after: "#5 g[x] a b" },
        set_bad("set_name_empty", ""),
        set_bad("set_name_digit_first", "2a"),
        set_bad("set_name_hyphen", "a-b"),
        set_bad("set_name_not_ascii", "caf\u{e9}"),
        set_bad("set_name_65_characters", "a23456789_123456789_123456789_123456789_123456789_123456789_12345"),
        Case { name: "set_name_reserved_word", row, setup: vec![base()], ops: vec![name(2, "for")], adjusted: vec![(0, Replaced(c(1)))], after: "g[x] for b" },
        Case { name: "set_name_none", row, setup: vec![base()], ops: vec![unname(2)], adjusted: vec![(0, Replaced(c(1)))], after: "g[x] #2 b" },
        bad_key("field_key_empty", ""),
        bad_key("field_key_digit_first", "1w"),
        bad_key("field_key_65_bytes", "a23456789_123456789_123456789_123456789_123456789_123456789_12345"),
        bad_key("record_id_without_at", "00000000000000000000000001"),
        bad_key("record_id_25_digits", "@0000000000000000000000001"),
        bad_key("record_id_27_digits", "@000000000000000000000000001"),
        bad_key("record_id_upper_case", "@0000000000000000000000000A"),
        bad_key("record_id_letter_i", "@0000000000000000000000000i"),
        bad_key("record_id_letter_l", "@0000000000000000000000000l"),
        bad_key("record_id_letter_o", "@0000000000000000000000000o"),
        bad_key("record_id_letter_u", "@0000000000000000000000000u"),
        bad_key("record_id_first_digit_8", "@80000000000000000000000000"),
        bad_key("record_id_hexadecimal", "@00000000000000000000000000000001"),
        Case { name: "field_key_record_id", row: keys, setup: vec![base()], ops: vec![set(2, "@7zzzzzzzzzzzzzzzzzzzzzzzzz", "right")], adjusted: vec![], after: "g[x] a{@7zzzzzzzzzzzzzzzzzzzzzzzzz=right} b" },
        Case { name: "insert_with_one_bad_field_key", row: keys, setup: vec![base()], ops: vec![with_fields(insert(5, None, None, "c"), &[("h", "2m"), ("no good", "1"), ("w", "1m")])], adjusted: vec![(0, BadName)], after: "c{h=2m,w=1m} g[x] a b" },
        Case { name: "insert_with_bad_name_and_two_bad_keys", row: keys, setup: vec![base()], ops: vec![with_fields(insert(5, Some(2), Some(9), "9"), &[("", "2m"), ("no good", "1"), ("w", "1m")])], adjusted: vec![(0, BadName), (0, BadName), (0, BadName), (0, AnchorMissing)], after: "g[x] a[#5{w=1m}] b" },
        // Field text is opaque: what does not parse is stored as it is.
        Case { name: "field_text_is_opaque", row: keys, setup: vec![base()], ops: vec![set(2, "w", "((\u{1}\"\\ \u{1f3e0}")], adjusted: vec![], after: "g[x] a{w=((\u{1}\"\\ \u{1f3e0}} b" },
    ]
}

fn replaced() -> Vec<Case> {
    let row = "SetField, SetName, SetNote, Move, Delete, Restore over a slot last written by a different change";
    vec![
        Case { name: "set_field_replaces", row, setup: vec![base(), vec![set(2, "w", "1m")]], ops: vec![set(2, "w", "2m")], adjusted: vec![(0, Replaced(c(2)))], after: "g[x] a{w=2m} b" },
        Case { name: "set_field_first_write", row, setup: vec![base(), vec![set(2, "w", "1m")]], ops: vec![set(2, "h", "2m")], adjusted: vec![], after: "g[x] a{h=2m,w=1m} b" },
        Case { name: "set_field_over_the_insert", row, setup: vec![vec![with_fields(insert(1, None, None, "a"), &[("w", "1m")])]], ops: vec![reset(1, "w")], adjusted: vec![(0, Replaced(c(1)))], after: "a" },
        Case { name: "set_field_twice_in_one_change", row, setup: vec![base()], ops: vec![set(2, "w", "1m"), set(2, "w", "2m")], adjusted: vec![], after: "g[x] a{w=2m} b" },
        Case { name: "set_name_replaces", row, setup: vec![base(), vec![name(2, "c")]], ops: vec![name(2, "d")], adjusted: vec![(0, Replaced(c(2)))], after: "g[x] d b" },
        Case { name: "set_note_replaces", row, setup: vec![base(), vec![note(2, "p")]], ops: vec![note(2, "q")], adjusted: vec![(0, Replaced(c(2)))], after: "g[x] a\"q\" b" },
        Case { name: "move_replaces", row, setup: vec![base(), vec![mv(2, None, None)]], ops: vec![mv(2, Some(1), None)], adjusted: vec![(0, Replaced(c(2)))], after: "g[a x] b" },
        Case { name: "delete_replaces", row, setup: vec![base(), vec![del(2)], vec![restore(2)]], ops: vec![del(2)], adjusted: vec![(0, Replaced(c(3)))], after: "g[x] -a b" },
        Case { name: "restore_replaces", row, setup: vec![base(), vec![del(2)]], ops: vec![restore(2)], adjusted: vec![(0, Replaced(c(2)))], after: "g[x] a b" },
        // An undo handed the slot back to "never written": the change that last touched it is the one replaced.
        Case {
            name: "set_field_over_an_undone_write",
            row,
            setup: vec![base(), vec![set(2, "w", "1m")], vec![guard(c(2), reset(2, "w"), ChangeId::NIL)]],
            ops: vec![set(2, "w", "2m")],
            adjusted: vec![(0, Replaced(c(3)))],
            after: "g[x] a{w=2m} b",
        },
    ]
}

fn guards() -> Vec<Case> {
    let row = "Guarded whose writer check fails";
    let setup = || vec![base(), vec![set(2, "w", "1m")]];
    let failed = |name, op| Case { name, row, setup: setup(), ops: vec![op], adjusted: vec![(0, GuardFailed)], after: "g[x] a{w=1m} b" };
    vec![
        failed("guarded_set_field_fails", guard(c(1), set(2, "w", "2m"), c(1))),
        failed("guarded_set_name_fails", guard(c(2), name(2, "z"), c(1))),
        failed("guarded_set_note_fails", guard(c(2), note(2, "z"), c(1))),
        failed("guarded_move_fails", guard(c(2), mv(2, None, None), c(1))),
        failed("guarded_delete_fails", guard(c(2), del(2), c(1))),
        failed("guarded_restore_fails", guard(c(2), restore(2), c(1))),
        failed("guarded_expects_never_written", guard(ChangeId::NIL, set(2, "w", "2m"), c(1))),
        // The guard is looked at before the parent, the cycle and the key.
        failed("guard_before_bad_parent", guard(c(2), mv(2, Some(99), None), c(1))),
        failed("guard_before_cycle", guard(c(2), mv(1, Some(1), None), c(1))),
        failed("guard_before_bad_key", guard(c(2), set(2, "9", "2m"), c(1))),
        Case { name: "guarded_cycle", row, setup: setup(), ops: vec![guard(c(1), mv(1, Some(1), None), c(1))], adjusted: vec![(0, Cycle)], after: "g[x] a{w=1m} b" },
        Case { name: "guarded_applies", row, setup: setup(), ops: vec![guard(c(2), set(2, "w", "2m"), c(1))], adjusted: vec![(0, Replaced(c(2)))], after: "g[x] a{w=2m} b" },
        Case { name: "guarded_applies_to_never_written", row, setup: setup(), ops: vec![guard(ChangeId::NIL, set(2, "h", "2m"), c(2))], adjusted: vec![], after: "g[x] a{h=2m,w=1m} b" },
        Case { name: "guarded_name_taken", row, setup: setup(), ops: vec![guard(c(1), name(2, "b"), c(2))], adjusted: vec![(0, Replaced(c(1))), (0, renamed(2, "b_2"))], after: "g[x] b_2{w=1m} b" },
    ]
}

fn flags_already_set() -> Vec<Case> {
    let row = "Delete of a deleted record, Restore of a live one";
    vec![
        Case { name: "delete_deleted", row, setup: vec![base(), vec![del(2)]], ops: vec![del(2)], adjusted: vec![(0, Replaced(c(2)))], after: "g[x] -a b" },
        Case { name: "delete_deleted_same_change", row, setup: vec![base()], ops: vec![del(2), del(2)], adjusted: vec![(0, Replaced(c(1)))], after: "g[x] -a b" },
        Case { name: "restore_live", row, setup: vec![base(), vec![del(2)], vec![restore(2)]], ops: vec![restore(2)], adjusted: vec![(0, Replaced(c(3)))], after: "g[x] a b" },
        Case { name: "delete_under_deleted", row, setup: vec![base(), vec![del(1)]], ops: vec![del(4)], adjusted: vec![(0, Replaced(c(1)))], after: "-g[-x] a b" },
    ]
}

fn undecodable() -> Vec<Case> {
    let row = "a change whose ops cannot be decoded in its stated format, or that holds a Guarded over an Insert or over another Guarded";
    // The good op beside the bad one has no effect either.
    let whole = |name, op| Case { name, row, setup: vec![base()], ops: vec![del(2), op], adjusted: vec![(0, Undecodable)], after: "g[x] a b" };
    vec![
        whole("guarded_insert", guard(c(1), insert(5, None, None, "c"), c(1))),
        whole("guarded_guarded", guard(c(1), guard(c(1), del(3), c(1)), c(1))),
        whole("insert_of_a_malformed_kind", insert_kind(5, None, None, RecordKind::Section("two words".into()), "")),
        whole("insert_of_a_kind_that_reads_as_another", insert_kind(5, None, None, RecordKind::Block(KindRef::Builtin(r(1).spelled().into())), "")),
        Case { name: "ops_that_are_text", row, setup: vec![base()], ops: vec![Op::Undecodable("[{\"Explode\":{}}]".into())], adjusted: vec![(0, Undecodable)], after: "g[x] a b" },
        Case { name: "no_ops", row, setup: vec![base()], ops: vec![], adjusted: vec![], after: "g[x] a b" },
    ]
}

fn cases() -> Vec<Case> {
    [
        exists(),
        bad_parent(),
        under_deleted(),
        anchors(),
        on_tombstone(),
        no_such_record(),
        cycle(),
        forced_renames(),
        bad_names(),
        replaced(),
        guards(),
        flags_already_set(),
        undecodable(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn run(case: &Case) -> Log {
    let mut log = Log::of(case.setup.clone());
    log.commit(case.ops.clone());
    log
}

#[test]
fn apply_table_every_row() {
    for case in cases() {
        let log = run(&case);
        assert_eq!(log.last().adjusted, case.adjusted, "{}", case.name);
        assert_eq!(outline(&log.doc), case.after, "{}", case.name);
    }
}

/// An op that did nothing is not undone, and every other case is undone and redone exactly.
#[test]
fn apply_table_every_row_undoes_and_redoes() {
    for case in cases() {
        let before = Log::of(case.setup.clone()).doc;
        let mut log = run(&case);
        let after = log.doc.clone();
        let undo = log.last().inverse.clone();
        let redo = log.commit(undo.clone()).inverse.clone();
        assert_eq!(undone_to(&log.doc, &before), untouched(&before), "undo of {}", case.name);
        assert_eq!(undo::not_undone(&undo, log.last()), [], "{}", case.name);
        let again = log.commit(redo).inverse.clone();
        assert_eq!(untouched(&log.doc), untouched(&after), "redo of {}", case.name);
        assert_eq!(again, undo, "the undo of the redo is the undo: {}", case.name);
    }
}

#[test]
fn apply_table_no_op_changes_nothing_but_seq() {
    for case in cases() {
        let no_op = |(_, how): &(usize, Adjustment)| how.is_no_op() || *how == BadName;
        if case.ops.len() == 1 && case.adjusted.len() == 1 && case.adjusted.iter().all(no_op) && !case.name.starts_with("insert_") {
            let mut expected = Log::of(case.setup.clone()).doc;
            expected.seq += 1;
            let log = run(&case);
            assert_eq!(log.doc, expected, "{}", case.name);
            assert_eq!(log.last().inverse, [], "{}", case.name);
        }
    }
}

#[test]
fn apply_table_vectors() {
    let mut vectors: Vec<_> = cases().iter().map(|case| vector(case.name, case.row, &run(case))).collect();
    let row = "a change whose base_hash is not the log's at base_seq, or whose base_seq is not below its own sequence number";
    vectors.extend(base_mismatches().iter().map(|(name, log)| vector(name, row, log)));
    check_vectors("apply.json", vectors);
}

fn base_mismatches() -> Vec<(&'static str, Log)> {
    let make = |alter: fn(&mut Change)| {
        let mut log = Log::of(vec![base(), vec![del(3)]]);
        let mut change = log.change(c(3), 2, vec![del(2)]);
        alter(&mut change);
        log.fold(change);
        log
    };
    vec![
        ("base_hash_of_another_log", make(|change| change.base_hash[31] ^= 1)),
        ("base_hash_of_another_seq", make(|change| change.base_seq = 1)),
        ("base_seq_is_its_own", make(|change| change.base_seq = 3)),
        ("base_seq_beyond_everything", make(|change| change.base_seq = u64::MAX)),
    ]
}

#[test]
fn base_mismatch_folds_as_a_no_op() {
    for (name, log) in base_mismatches() {
        assert_eq!(log.last(), &Applied { inverse: vec![], adjusted: vec![(0, BaseMismatch)] }, "{name}");
        assert_eq!(outline(&log.doc), "g[x] a -b", "{name}");
        assert_eq!((log.doc.seq, log.hashes.len()), (3, 4), "it has a place in the log: {name}");
    }
    // The hash there need not be the latest one.
    let mut log = Log::of(vec![base(), vec![del(3)]]);
    log.fold(log.change(c(3), 0, vec![del(2)]));
    assert_eq!(outline(&log.doc), "g[x] -a -b");
}

#[test]
fn unknown_format_is_undecodable_to_apply() {
    let log = Log::of(vec![base()]);
    for format in [0, OP_FORMAT + 1] {
        let mut doc = log.doc.clone();
        let applied = doc.apply(&Change { format, ..log.change(c(2), 1, vec![del(2)]) });
        assert_eq!(applied.adjusted, [(0, Undecodable)]);
        assert_eq!(outline(&doc), "g[x] a b");
    }
}

#[test]
fn insert_writes_every_slot() {
    let log = Log::of(vec![vec![with_fields(insert(1, None, None, "a"), &[("w", "1m")])]]);
    let record = &log.doc.records[&r(1)];
    let slot = Slot { by: c(1), touched: c(1) };
    for name in [SlotName::Name, SlotName::Place, SlotName::Live, SlotName::Note, SlotName::Field("w".into())] {
        assert_eq!(record.slot(&name), slot, "{name:?}");
    }
    assert_eq!(record.slot(&SlotName::Field("h".into())), Slot::default());
}

#[test]
fn guarded_write_records_the_stamp_and_the_real_toucher() {
    let log = Log::of(vec![base(), vec![set(2, "w", "1m")], vec![guard(c(2), set(2, "w", "2m"), c(9))]]);
    assert_eq!(log.doc.records[&r(2)].fields["w"].slot, Slot { by: c(9), touched: c(3) });
    let [write] = &log.folded[2].overwritten[..] else { panic!("one slot was overwritten") };
    assert_eq!((write.op, write.record, &write.slot), (0, r(2), &SlotName::Field("w".into())));
    assert_eq!(write.before, Slot { by: c(2), touched: c(2) });
}

/// The rename is a write of the current change even when the op that caused it stamps another.
#[test]
fn a_forced_rename_is_written_by_the_current_change() {
    let log = Log::of(vec![base(), vec![guard(c(1), name(2, "b"), c(7))]]);
    assert_eq!(log.doc.records[&r(2)].by.name, Slot { by: c(2), touched: c(2) });
    assert_eq!(log.last().inverse, [guard(c(2), name(2, "a"), c(1))]);
}

#[test]
fn delete_sets_the_flag_of_one_record_only() {
    let log = Log::of(vec![base(), vec![del(1)]]);
    assert!(!log.doc.records[&r(4)].deleted);
    assert!(!log.doc.is_live(r(4)) && !log.doc.is_live(r(1)) && log.doc.is_live(r(2)));
}

/// Deep nesting must not take the stack: nothing in `apply` recurses.
#[test]
fn a_hundred_thousand_levels() {
    const DEPTH: u128 = 100_000;
    let mut doc = Document::new(DOC);
    doc.apply(&Log::new().change(c(1), 0, vec![group(1, None, None, "")]));
    let model = doc.records[&r(1)].clone();
    for n in 2..=DEPTH {
        doc.records.insert(r(n), Record { id: r(n), parent: Some(r(n - 1)), ..model.clone() });
        doc.order.insert(Some(r(n - 1)), vec![r(n)]);
    }
    let ops = vec![name(DEPTH, "deep"), del(1), restore(1), mv(1, Some(DEPTH), None), mv(DEPTH / 2, None, None)];
    let applied = doc.apply(&Change { base_seq: 1, ..Log::new().change(c(2), 0, ops) });
    assert!(applied.adjusted.contains(&(3, Cycle)));
    assert_eq!(doc.children(None), [r(DEPTH / 2), r(1)]);
}

#[test]
fn check_finds_each_breach() {
    let good = Log::of(vec![base()]).doc;
    assert_eq!(good.check(), Ok(()));
    type Breach = fn(&mut Document);
    let breaches: [(&str, Breach); 11] = [
        ("an empty list", |doc| drop(doc.order.insert(Some(r(3)), vec![]))),
        ("a child that does not exist", |doc| doc.order.get_mut(&None).unwrap().push(r(99))),
        ("a child listed twice", |doc| doc.order.get_mut(&None).unwrap().push(r(2))),
        ("a child listed under another", |doc| drop(doc.order.insert(Some(r(3)), vec![r(2)]))),
        ("a record in no list", |doc| drop(doc.order.get_mut(&None).unwrap().pop())),
        ("a parent that does not exist", |doc| {
            doc.records.get_mut(&r(4)).unwrap().parent = Some(r(99));
            let list = doc.order.remove(&Some(r(1))).unwrap();
            doc.order.insert(Some(r(99)), list);
        }),
        ("a parent that takes no children", |doc| doc.records.get_mut(&r(1)).unwrap().kind = RecordKind::Let),
        ("a cycle", |doc| {
            doc.records.get_mut(&r(1)).unwrap().parent = Some(r(4));
            doc.order.get_mut(&None).unwrap().retain(|id| *id != r(1));
            doc.order.insert(Some(r(4)), vec![r(1)]);
        }),
        ("a malformed name", |doc| doc.records.get_mut(&r(2)).unwrap().name = Some("2a".into())),
        ("a malformed key", |doc| {
            let field = Field { value: None, slot: Slot::default() };
            doc.records.get_mut(&r(2)).unwrap().fields.insert("no good".into(), field);
        }),
        ("a name held twice", |doc| doc.records.get_mut(&r(2)).unwrap().name = Some("b".into())),
    ];
    for (what, breach) in breaches {
        let mut doc = good.clone();
        breach(&mut doc);
        assert!(doc.check().is_err(), "{what}");
        // Whatever the state, `apply` returns.
        doc.apply(&Log::new().change(c(9), 0, vec![mv(1, None, None), restore(4), name(4, "b"), del(2), restore(2)]));
    }
}

#[test]
fn record_kind_text_round_trips() {
    let id = RecordId(0x018f_3c2e_0000_7000_8000_0000_0000_0001);
    let table = [
        (RecordKind::Block(KindRef::Builtin("wall".into())), "block:wall"),
        (RecordKind::Block(KindRef::Defined(id)), "block:@01hwy2w000e008000000000001"),
        (RecordKind::Group, "group"),
        (RecordKind::Let, "let"),
        (RecordKind::Param, "param"),
        (RecordKind::Define, "define"),
        (RecordKind::For, "for"),
        (RecordKind::If, "if"),
        (RecordKind::Else, "else"),
        (RecordKind::Require, "require"),
        (RecordKind::Defaults(KindRef::Builtin("wall".into())), "defaults:wall"),
        (RecordKind::Defaults(KindRef::Defined(RecordId(1))), "defaults:@00000000000000000000000001"),
        (RecordKind::Section("symbol".into()), "section:symbol"),
    ];
    for (kind, text) in table {
        assert_eq!(kind.to_text(), text);
        assert_eq!(RecordKind::from_text(text), Some(kind));
    }
    // A built-in kind whose word is spelled like a record id is not the kind that record defines.
    for of in [RecordKind::Block, RecordKind::Defaults] {
        let (word, record) = (of(KindRef::Builtin(r(1).spelled().into())), of(KindRef::Defined(r(1))));
        assert_ne!(word.to_text(), record.to_text());
        assert_eq!((RecordKind::from_text(&word.to_text()), RecordKind::from_text(&record.to_text())), (None, Some(record)));
    }
    for text in ["", "block", "block:", "block:@1", "block:two words", "Block:wall", "group:", "section:", "section:a:b", "wall"] {
        assert_eq!(RecordKind::from_text(text), None, "{text:?}");
    }
}

#[test]
fn record_id_spelling_round_trips() {
    let table = [
        (0, "@00000000000000000000000000"),
        (1, "@00000000000000000000000001"),
        (31, "@0000000000000000000000000z"),
        (32, "@00000000000000000000000010"),
        (1 << 127, "@40000000000000000000000000"),
        (u128::MAX, "@7zzzzzzzzzzzzzzzzzzzzzzzzz"),
    ];
    for (id, text) in table {
        assert_eq!(RecordId(id).spelled(), text);
        assert_eq!(RecordId::parse_spelled(text), Some(RecordId(id)));
    }
}
