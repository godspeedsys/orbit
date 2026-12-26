-- A file as file format 2 has it, for the program of any later format to open. Frozen: a change of the schema is a new
-- format and a migration, never an edit of this text. The hashes are not this program's: a script of its own worked them
-- out from the text of 10.2.

PRAGMA application_id = 0x4F524232;      -- 'ORB2'
PRAGMA user_version   = 2;               -- file format version
PRAGMA journal_mode   = DELETE;          -- one self-contained file whenever no process has it open

CREATE TABLE orb_meta (                  -- one row
  doc_id     BLOB NOT NULL,              -- 16 bytes
  format     INTEGER NOT NULL,           -- the op format of this document's log (1)
  sequencer  TEXT NOT NULL CHECK (sequencer IN ('local', 'remote')),
  created_by TEXT NOT NULL
);

-- SOURCE: the confirmed state, exactly the fold of log_changes in seq order.
CREATE TABLE doc_records (
  id       BLOB PRIMARY KEY,             -- 16 bytes
  parent   BLOB REFERENCES doc_records(id),
  pos      INTEGER NOT NULL,             -- index among siblings; a local materialisation of Document.order
  kind     TEXT NOT NULL,                -- 'block:wall', 'block:@<id>' (a defined kind), 'group', 'let', 'param', 'define',
                                         -- 'for', 'if', 'else', 'require', 'defaults:wall', 'section:symbol'
  name     TEXT,
  note     TEXT,
  deleted  INTEGER NOT NULL DEFAULT 0,
  name_by  BLOB NOT NULL, place_by BLOB NOT NULL, live_by BLOB NOT NULL, note_by BLOB NOT NULL,  -- writers (10.2)
  name_at  BLOB NOT NULL, place_at BLOB NOT NULL, live_at BLOB NOT NULL, note_at BLOB NOT NULL   -- last touched by
) WITHOUT ROWID;
CREATE INDEX doc_records_tree ON doc_records(parent, pos);

CREATE TABLE doc_fields (
  record  BLOB NOT NULL REFERENCES doc_records(id),
  name    TEXT NOT NULL,
  expr    TEXT,                          -- ExprSrc: canonical text with @id references; NULL: reset to default
  by      BLOB NOT NULL,                 -- writer
  touched BLOB NOT NULL,                 -- last touched by
  PRIMARY KEY (record, name)
) WITHOUT ROWID;

CREATE TABLE doc_blobs (                 -- binary assets, addressed by content; never in the log (10.6)
  hash BLOB PRIMARY KEY,                 -- SHA-256 of the bytes
  size INTEGER NOT NULL, mime TEXT NOT NULL,
  bytes BLOB                             -- NULL: referenced but not fetched yet
) WITHOUT ROWID;

-- LOG: confirmed changes, immutable, the unit of sync.
CREATE TABLE log_changes (
  seq       INTEGER PRIMARY KEY,         -- dense from 1; assigned by the sequencer
  change_id BLOB NOT NULL UNIQUE,
  replica   BLOB NOT NULL,
  prev      BLOB NOT NULL,
  base_seq  INTEGER NOT NULL,
  base_hash BLOB NOT NULL,
  format    INTEGER NOT NULL,
  apply_rev INTEGER NOT NULL,
  label     TEXT NOT NULL,
  ops       BLOB NOT NULL,               -- canonical JSON
  hash      BLOB NOT NULL,               -- the log hash h_seq (10.2)
  user_id   TEXT,                        -- the server's record of who pushed it and when; outside the hash,
  server_ms INTEGER                      -- absent for a locally sequenced change
);

-- LOCAL: this replica only.
CREATE TABLE local_replica ( replica_id BLOB NOT NULL, remote TEXT, pulled INTEGER NOT NULL DEFAULT 0,
                             folded_rev INTEGER NOT NULL );   -- remote: a URL, never a credential. folded_rev: the apply
                                                              -- revision that produced doc_*; another program re-folds on open
CREATE TABLE local_pending (             -- made here, not yet confirmed, in order
  n INTEGER PRIMARY KEY AUTOINCREMENT, change_id BLOB NOT NULL UNIQUE, prev BLOB NOT NULL,
  base_seq INTEGER NOT NULL, base_hash BLOB NOT NULL, format INTEGER NOT NULL, apply_rev INTEGER NOT NULL,
  label TEXT NOT NULL, ops BLOB NOT NULL, sent INTEGER NOT NULL DEFAULT 0,
  waits_for BLOB                         -- an undo held until this change is confirmed (10.3)
);
CREATE TABLE local_mine ( change_id BLOB PRIMARY KEY );   -- every change made in this file: what "my own" means (10.6)
CREATE TABLE local_refused (             -- made here and not taken, kept for the author, in the order of the rowid
  change_id BLOB PRIMARY KEY, prev BLOB NOT NULL, base_seq INTEGER NOT NULL, base_hash BLOB NOT NULL,   -- 10.5+
  format INTEGER NOT NULL, apply_rev INTEGER NOT NULL,                                                  -- 10.5+
  label TEXT NOT NULL, ops BLOB NOT NULL, reason TEXT NOT NULL
);
CREATE TABLE local_undo (
  n INTEGER PRIMARY KEY AUTOINCREMENT, change_id BLOB NOT NULL, inverse BLOB NOT NULL,
  confirmed INTEGER NOT NULL,            -- 0: the inverse is still the provisional one
  state TEXT NOT NULL CHECK (state IN ('done', 'undone')),
  joined INTEGER NOT NULL DEFAULT 0      -- 10.5+: 1: one step with the row before it
);
CREATE TABLE local_notices ( n INTEGER PRIMARY KEY AUTOINCREMENT, notice BLOB NOT NULL, seen INTEGER NOT NULL DEFAULT 0 );
CREATE TABLE local_texts ( path TEXT PRIMARY KEY, text BLOB NOT NULL, idmap BLOB NOT NULL, seq INTEGER NOT NULL );   -- 10.4
CREATE TABLE local_migrations ( version INTEGER PRIMARY KEY, applied_at TEXT NOT NULL );

INSERT INTO orb_meta VALUES (x'0190aaaa0000700080000000000000d0', 1, 'local', 'orbit 0.1.0');
INSERT INTO local_replica VALUES (x'0190aaaa000070008000000000000aaa', NULL, 3, 1);
INSERT INTO local_migrations VALUES (2, '2026-12-25T12:00:00Z');
INSERT INTO doc_records VALUES (x'0190aaaa000070008000000000000003', NULL, 0, 'let', NULL, NULL, 0,
  x'0190aaaa0000700080000000000c0002', x'0190aaaa0000700080000000000c0002', x'0190aaaa0000700080000000000c0002', x'0190aaaa0000700080000000000c0002',
  x'0190aaaa0000700080000000000c0002', x'0190aaaa0000700080000000000c0002', x'0190aaaa0000700080000000000c0002', x'0190aaaa0000700080000000000c0002');
INSERT INTO doc_records VALUES (x'0190aaaa000070008000000000000001', NULL, 1, 'group', 'g', NULL, 1,
  x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0003', x'0190aaaa0000700080000000000c0001',
  x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0003', x'0190aaaa0000700080000000000c0001');
INSERT INTO doc_records VALUES (x'0190aaaa000070008000000000000002', x'0190aaaa000070008000000000000001', 0, 'block:wall', 'a', 'the "south" wall', 0,
  x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0001',
  x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0001', x'0190aaaa0000700080000000000c0001');
INSERT INTO doc_fields VALUES (x'0190aaaa000070008000000000000002', 'height', NULL, x'0190aaaa0000700080000000000c0003', x'0190aaaa0000700080000000000c0003');
INSERT INTO doc_fields VALUES (x'0190aaaa000070008000000000000002', 'width', '4m', x'0190aaaa0000700080000000000c0002', x'0190aaaa0000700080000000000c0002');
INSERT INTO log_changes VALUES (1, x'0190aaaa0000700080000000000c0001', x'0190aaaa000070008000000000000aaa', x'00000000000000000000000000000000', 0, x'ee858137080a86dfba53dada7d2e3b162ba7900062975511af0083c2502b77d1', 1, 1, 'start',
  CAST('[{"Insert":{"after":null,"fields":{},"id":"0190aaaa000070008000000000000001","kind":"group","name":"g","note":null,"parent":null}},{"Insert":{"after":null,"fields":{"height":"8''","width":"3.6m"},"id":"0190aaaa000070008000000000000002","kind":"block:wall","name":"a","note":"the \"south\" wall","parent":"0190aaaa000070008000000000000001"}}]' AS BLOB),
  x'cd2255914ce17bb1d0b01e9fb98ab1c234169f83f8264703981ae0166fe7942d', NULL, NULL);
INSERT INTO log_changes VALUES (2, x'0190aaaa0000700080000000000c0002', x'0190aaaa000070008000000000000aaa', x'0190aaaa0000700080000000000c0001', 1, x'cd2255914ce17bb1d0b01e9fb98ab1c234169f83f8264703981ae0166fe7942d', 1, 1, 'widen',
  CAST('[{"SetField":{"field":"width","id":"0190aaaa000070008000000000000002","value":"4m"}},{"Insert":{"after":null,"fields":{},"id":"0190aaaa000070008000000000000003","kind":"let","name":null,"note":null,"parent":null}}]' AS BLOB),
  x'f0a4d67f92945b6f1ef67650bceb9ffb7d8959969ef6ff5e39f4adbdb0c45962', NULL, NULL);
INSERT INTO log_changes VALUES (3, x'0190aaaa0000700080000000000c0003', x'0190aaaa000070008000000000000aaa', x'0190aaaa0000700080000000000c0002', 2, x'f0a4d67f92945b6f1ef67650bceb9ffb7d8959969ef6ff5e39f4adbdb0c45962', 1, 1, 'clear',
  CAST('[{"Delete":{"id":"0190aaaa000070008000000000000001"}},{"SetField":{"field":"height","id":"0190aaaa000070008000000000000002","value":null}}]' AS BLOB),
  x'ca73bb86be5e51e50b51d114abcccb914be0cdcf9c81c3a6ee1b87857c21cdfe', NULL, NULL);
INSERT INTO local_mine VALUES (x'0190aaaa0000700080000000000c0001');
INSERT INTO local_mine VALUES (x'0190aaaa0000700080000000000c0002');
INSERT INTO local_mine VALUES (x'0190aaaa0000700080000000000c0003');
INSERT INTO local_undo VALUES (1, x'0190aaaa0000700080000000000c0001', CAST('[{"Guarded":{"expect":"0190aaaa0000700080000000000c0001","op":{"Delete":{"id":"0190aaaa000070008000000000000002"}},"stamp":"00000000000000000000000000000000"}},{"Guarded":{"expect":"0190aaaa0000700080000000000c0001","op":{"Delete":{"id":"0190aaaa000070008000000000000001"}},"stamp":"00000000000000000000000000000000"}}]' AS BLOB), 1, 'done', 0);
INSERT INTO local_undo VALUES (2, x'0190aaaa0000700080000000000c0002', CAST('[{"Guarded":{"expect":"0190aaaa0000700080000000000c0002","op":{"Delete":{"id":"0190aaaa000070008000000000000003"}},"stamp":"00000000000000000000000000000000"}},{"Guarded":{"expect":"0190aaaa0000700080000000000c0002","op":{"SetField":{"field":"width","id":"0190aaaa000070008000000000000002","value":"3.6m"}},"stamp":"0190aaaa0000700080000000000c0001"}}]' AS BLOB), 1, 'done', 0);
INSERT INTO local_undo VALUES (3, x'0190aaaa0000700080000000000c0003', CAST('[{"Guarded":{"expect":"0190aaaa0000700080000000000c0003","op":{"SetField":{"field":"height","id":"0190aaaa000070008000000000000002","value":"8''"}},"stamp":"0190aaaa0000700080000000000c0001"}},{"Guarded":{"expect":"0190aaaa0000700080000000000c0003","op":{"Restore":{"id":"0190aaaa000070008000000000000001"}},"stamp":"0190aaaa0000700080000000000c0001"}}]' AS BLOB), 1, 'done', 0);
INSERT INTO local_texts VALUES ('house.oil', CAST('group g {}' AS BLOB), x'0190aaaa0000700080000000000000010190aaaa000070008000000000000002', 1);
INSERT INTO doc_blobs VALUES (x'297e619db5ee855a68d5c326ef45d2e5dcceb9b448b647fd3d87cac8109e9b11', 5, 'text/plain', CAST('paint' AS BLOB));
INSERT INTO local_notices VALUES (1, CAST('{"ReadOnly":{"why":"old"}}' AS BLOB), 1);
INSERT INTO local_notices VALUES (2, CAST('{"ReadOnly":{"why":"new"}}' AS BLOB), 0);
INSERT INTO local_refused VALUES (x'0190aaaa0000700080000000000c0004', x'0190aaaa0000700080000000000c0003', 3, x'ca73bb86be5e51e50b51d114abcccb914be0cdcf9c81c3a6ee1b87857c21cdfe', 1, 1, 'too much', CAST('[{"Delete":{"id":"0190aaaa000070008000000000000002"}}]' AS BLOB), 'E-FIELD-TOO-LARGE');
INSERT INTO local_mine VALUES (x'0190aaaa0000700080000000000c0004');
