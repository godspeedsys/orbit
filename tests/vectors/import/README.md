# Conformance vectors for the merging text import

A second implementation of 10.4 of `docs/ARCHITECTURE.md` (a server, or another client) is right when it gives every answer
in these files. Rust runs them from the files alone in `crates/orbit-core/tests/lang_import.rs` and, the last two, in
`lang_rebase.rs`, which also write them: `ORBIT_BLESS=1 cargo test -p orbit-core --test lang_import --test lang_rebase`.

| File | Cases |
|---|---|
| `edits.json` | an edited text that is up to date: each kind of edit, and the fixed vectors of 10.7 case 5 |
| `merges.json` | an edited text that is stale: others have changed the document since, with the fixed vector of 10.7 case 4 |
| `rebase.json` | `--base`: the text of a file that has no row, against a document that others have changed since |
| `refusals.json` | an import that is refused |

Ids are 32 hexadecimal digits. Changes, ops and values have the encoding of `../README.md`. Each vector of the first two
files has

- `changes`: the log. The document is what they make of an empty one with the id `d0c`, by `apply`.
- `base`: the base row of the file: its `text`, the `ids` of the statements of that text in source order, a statement before
  those in it, and `seq`, the number of changes in the log when it was exported.
- `text`: the edited text. `first_id`: new records get this id and the ones after it, in the order of the text.
- `ops`: the ops of the change that the import makes, in their order.
- `both_changed`: the record, the field or `null`, and the change that wrote what the author of the text had not seen. `null`
  stands for the name, the note or the place of the record, or for the record itself. `left_alone`: the same without the
  change, for what the document has changed and the text has not.
- `new_base`: the row that is stored with `text`.

A vector of `rebase.json` has `changes`, the `text` given with `--base`, and either the `ids` of its row, whose `seq` is 0,
or in `refused` the code of the refusal. One of `refusals.json` has `changes`, `base` and `text`, and in `refused` the code
of each diagnostic with its line in `text`; line 0 is the file.

The texts use only the kinds `wall` and `box` and the fields of any block, so that the answers do not depend on a version of
the catalogue.
