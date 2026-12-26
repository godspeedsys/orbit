# Conformance vectors for documents

A second implementation of `apply` (section 10.2 of `docs/ARCHITECTURE.md`) is right when it gives every answer in these
files. Rust runs them from the files alone in `crates/orbit-core/tests/doc_vectors.rs` and, for the notices,
`sync_conflicts.rs`. They are written by the tests that hold the cases, with `ORBIT_BLESS=1 cargo test -p orbit-core
--tests`. An answer that changes for an op format that has been released is a bug and not a new baseline.

| File | Cases |
|---|---|
| `apply.json` | every row of the table of 10.2, the further cases of 10.7 case 8, and the precedence between rows |
| `conflicts.json` | every row of the conflict table of 10.6, in both server orders |
| `undo.json` | set, set, undo, undo, redo, redo with a foreign write at every position, for each kind of slot |
| `notices.json` | who is told of each row of the conflict table of 10.6, in both server orders, and the vectors of 10.7 case 9 for the writer and the toucher of a slot |
| `random.json` | logs of random changes, among them malformed ones, stale ones, undos and changes made on another log |
| `encoding.json` | texts that are and are not a change |

**A log vector** (every file but `encoding.json`) starts from an empty document with the id `d0c`. `steps` are the changes of
its log in order, each with what folding it gives: `adjusted` (pairs of op index and adjustment), `inverse` (the ops that undo it)
and `log_hash` (`h_s`). `document` is the canonical encoding of the state after the last one, with its `state_digest` and
`state_hash`.

**`notices.json`** adds `told`: for each file, `mine`, the ids of the changes made in it, and `notices`, everything that it
should hold after pulling the log. Their order does not matter.

**An encoding vector** has `bytes`, the text of a change, and `reads`, whether it is one. If it is, `canonical` is what it is
written back as. That differs from `bytes` only when its ops do not decode: they are then kept as a string. A string that
does decode as ops is not accepted there: ops have one spelling, and as text of their own that string would be read as them.

## The encoding

One JSON value in UTF-8 without whitespace between tokens. Object keys are sorted by their UTF-8 bytes. In strings only `"`,
`\` and the characters below U+0020 are escaped, those as `\b \t \n \f \r` or `\u00xx` in lowercase. All numbers are
integers; `base_seq` can need 64 bits. Ids are 32 lowercase hexadecimal digits, hashes 64. No member is left out: an absent
value is `null`. A decoder accepts nothing else.

- `h_0` is the SHA-256 of the document id's 32 digits.
- `h_s` is the SHA-256 of these, one after the other: the 32 bytes of `h_(s-1)`, the change, the array of its adjustments,
  and the 32 bytes of the state digest after it.
- The state digest is the sum, modulo 2^256, of the SHA-256 of every record's encoding, read as big-endian integers. A
  record's `after` is the sibling it stands directly behind.

## What the table of 10.2 leaves open

- An op that does nothing records one adjustment, the first that applies of: `Exists`, `BadParent` for an `Insert`;
  `NoSuchRecord`, `GuardFailed`, `BadName`, `BadParent`, `Cycle` for any other.
- An op that takes effect records its remarks in the order `BadName` (the name, then each dropped key in key order),
  `UnderDeleted`, `AnchorMissing`, `OnTombstone`, `Replaced`, `Renamed` (in document order).
- An adjustment of a whole change carries the op index 0.
- `Replaced` names the writer of the slot or, when an undo has set that back to nil, the change that last touched it.
- `SetField`, `SetName` and `SetNote` on a record that only an ancestor's flag hides record `UnderDeleted`.
- A forced name is free when no live record of the scope has it, including incoming records not looked at yet.
- The inverse of a change is the inverses of its ops, last op first. A `Move` that forced renames is undone in three steps:
  unname the renamed records, move back, give them their old names.
