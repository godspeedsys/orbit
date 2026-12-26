//! Work package: Storage and sync. Implements loading a replica from a file (10.5, 10.6).

use std::collections::BTreeMap;

use orbit_core::doc::encode::{decode_log_ops, log_hash_start, StateDigest};
use orbit_core::doc::{fold, Document, Field, Record, RecordKind, Writers, APPLY_REV, OP_FORMAT};
use orbit_core::expr::ExprSrc;
use orbit_core::ids::{ChangeId, DocId, RecordId, ReplicaId, Sym};
use orbit_core::sync::{PendingChange, Pulled, RefusedChange, ReplicaState, UndoEntry};
use rusqlite::Connection;

use crate::row::{change, id, id_or_null, one_row, rows, slot, unsigned};
use crate::{blobs, log, notices, Store, StoreError};

/// What `commit` compares a step of the replica with. Nobody else has written while `data_version` stands.
pub(crate) struct Stored {
    pub data_version: i64,
    pub replica: ReplicaId,
    pub remote: bool,
    pub folded_rev: u16,
    pub head: u64,
    /// each with its key `n`
    pub pending: Vec<(i64, PendingChange)>,
    pub undo: Vec<(i64, UndoEntry)>,
    /// whether anything in the file has ever named an asset: only then is there a row of `doc_blobs` to see to
    pub assets: bool,
}

impl Store {
    /// Loads everything a `Replica` is rebuilt from: what `Replica::from_parts` takes. Sections 10.5 and 10.6; 15.2
    /// item 8.
    ///
    /// Of a document in a newer op format it is "the newest state it can decode": the log up to the first change in that
    /// format, without what was pending, could be undone or was to be told.
    ///
    /// A newer program may have migrated the file since it was opened. Then `Store::read_only` says so from now on.
    pub fn replica(&self) -> Result<ReplicaState, StoreError> {
        self.stored.set(None);
        // One transaction, so that all tables are read as of one moment.
        let tx = self.db.unchecked_transaction()?;
        self.examine()?;
        let loaded = read_state(&tx, self.doc);
        tx.finish()?;
        match (loaded, self.read_only.get()) {
            (Ok((state, stored)), _) => {
                self.stored.set(stored);
                Ok(state)
            }
            // A newer file may hold anything. What this program makes of that is no evidence of damage.
            (Err(StoreError::Sqlite(_)), Some(why)) => Err(StoreError::ReadOnly(why.clone())),
            (Err(StoreError::Corrupt(what)), Some(why)) => Err(StoreError::ReadOnly(format!("{why} ({what})"))),
            (Err(e), _) => Err(e),
        }
    }

    /// Whether `doc_*` is "exactly the fold of log_changes in seq order" (10.5), and every log hash the one the fold gives.
    /// `replica` does not look, as it takes as long as making every change of the document again: this is for whoever
    /// doubts a file.
    ///
    /// What another revision of `apply` has folded is not compared. `Replica::from_parts` folds it again anyway.
    pub fn verify(&self) -> Result<(), StoreError> {
        let tx = self.db.unchecked_transaction()?;
        let state = read_state(&tx, self.doc)?.0;
        tx.finish()?;
        if state.folded_rev != APPLY_REV {
            return Ok(());
        }
        let (mut doc, mut digest, mut hashes) = (Document::new(self.doc), StateDigest::default(), Vec::new());
        for (Pulled { seq, change, .. }, stored) in state.log.iter().zip(state.hashes.iter().skip(1)) {
            fold(&mut doc, &mut digest, &mut hashes, change);
            if hashes.last() != Some(stored) {
                return Err(StoreError::Corrupt(format!("the log hash of change {seq} is not that of its fold")));
            }
        }
        if doc != state.confirmed {
            return Err(StoreError::Corrupt("the document is not the fold of its log".into()));
        }
        Ok(())
    }
}

fn read_state(db: &Connection, doc: DocId) -> Result<(ReplicaState, Option<Stored>), StoreError> {
    let data_version = log::data_version(db)?;
    let (format, sequencer) = one_row(db, "SELECT format, sequencer FROM orb_meta", |row| {
        Ok((row.get::<_, u16>(0)?, row.get::<_, String>(1)?))
    })?;
    let (replica, pulled, folded_rev) =
        one_row(db, "SELECT replica_id, pulled, folded_rev FROM local_replica", |row| {
            Ok((ReplicaId(id(row, 0)?), unsigned(row.get(1)?), row.get(2)?))
        })?;

    let mut state = ReplicaState::new(doc, replica);
    state.remote = sequencer == "remote";
    state.mine = rows(db, "SELECT change_id FROM local_mine", |row| Ok(ChangeId(id(row, 0)?)))?.into_iter().collect();
    if format > OP_FORMAT {
        read_older_part(db, &mut state)?;
        return Ok((state, None));
    }

    state.folded_rev = folded_rev;
    for (pulled, hash) in rows(db, &format!("SELECT {} FROM log_changes ORDER BY seq", log::COLUMNS), log::read)? {
        state.log.push(pulled);
        state.hashes.push(hash);
    }
    state.head = state.log.len() as u64;
    if pulled != state.head || !state.log.iter().zip(1..).all(|(pulled, seq)| pulled.seq == seq) {
        return Err(StoreError::Corrupt(format!("the log does not hold the changes 1 to {pulled}")));
    }
    state.confirmed = read_document(db, doc)?;
    state.confirmed.seq = state.head;
    state.notices = notices::read(db)?;
    state.refused = read_refused(db, replica)?;
    let (pending, undo) = (read_pending(db, replica)?, read_undo(db)?);
    state.pending = pending.iter().map(|(_, pending)| pending.clone()).collect();
    state.undo = undo.iter().map(|(_, entry)| entry.clone()).collect();
    let assets = blobs::any(db)?;
    let stored =
        Stored { data_version, replica, remote: state.remote, folded_rev, head: state.head, pending, undo, assets };
    Ok((state, Some(stored)))
}

/// The log of a document in a newer op format, up to the first change that is in it, and its fold.
fn read_older_part(db: &Connection, state: &mut ReplicaState) -> Result<(), StoreError> {
    let newer = format!("SELECT coalesce(min(seq), {}) FROM log_changes WHERE format > {OP_FORMAT}", i64::MAX);
    let newer: i64 = one_row(db, &newer, |row| Ok(row.get(0)?))?;
    let sql = format!("SELECT {} FROM log_changes WHERE seq < {newer} ORDER BY seq", log::COLUMNS);
    state.log = rows(db, &sql, |row| Ok(log::read(row)?.0))?;
    state.hashes = vec![log_hash_start(state.doc)];
    let mut digest = StateDigest::default();
    for Pulled { change, .. } in &state.log {
        fold(&mut state.confirmed, &mut digest, &mut state.hashes, change);
    }
    state.head = state.confirmed.seq;
    state.folded_rev = APPLY_REV;
    Ok(())
}

/// `doc_records` and `doc_fields`, checked: a file may come from anybody.
fn read_document(db: &Connection, id_of_doc: DocId) -> Result<Document, StoreError> {
    let mut doc = Document::new(id_of_doc);
    let sql =
        "SELECT id, parent, pos, kind, name, note, deleted, name_by, name_at, place_by, place_at, live_by, live_at,
                      note_by, note_at FROM doc_records ORDER BY parent, pos, id";
    let records = rows(db, sql, |row| {
        let kind: String = row.get(3)?;
        let Some(kind) = RecordKind::from_text(&kind) else {
            return Err(StoreError::Corrupt(format!("{kind:?} is not a record kind")));
        };
        let record = Record {
            id: RecordId(id(row, 0)?),
            parent: id_or_null(row, 1)?.map(RecordId),
            kind,
            name: row.get::<_, Option<String>>(4)?.map(Sym::from),
            fields: BTreeMap::new(),
            note: row.get(5)?,
            deleted: row.get(6)?,
            by: Writers {
                name: slot(row, 7, 8)?,
                place: slot(row, 9, 10)?,
                live: slot(row, 11, 12)?,
                note: slot(row, 13, 14)?,
            },
        };
        Ok((record, row.get::<_, i64>(2)?))
    })?;
    for (record, pos) in records {
        let siblings = doc.order.entry(record.parent).or_default();
        if pos != siblings.len() as i64 {
            return Err(StoreError::Corrupt(format!("{:?} is not where its siblings leave room for it", record.id)));
        }
        siblings.push(record.id);
        doc.records.insert(record.id, record);
    }

    let fields = rows(db, "SELECT record, name, expr, by, touched FROM doc_fields", |row| {
        let value = row.get::<_, Option<String>>(2)?.map(|text| ExprSrc(text.into()));
        Ok((RecordId(id(row, 0)?), Sym::from(row.get::<_, String>(1)?), Field { value, slot: slot(row, 3, 4)? }))
    })?;
    for (record, name, field) in fields {
        let Some(record) = doc.records.get_mut(&record) else {
            return Err(StoreError::Corrupt(format!("the field {name} belongs to {record:?}, which does not exist")));
        };
        record.fields.insert(name, field);
    }
    doc.check().map_err(StoreError::Corrupt)?;
    Ok(doc)
}

fn read_pending(db: &Connection, replica: ReplicaId) -> Result<Vec<(i64, PendingChange)>, StoreError> {
    let sql = "SELECT n, sent, waits_for, change_id, prev, base_seq, base_hash, format, apply_rev, label, ops
               FROM local_pending ORDER BY n";
    rows(db, sql, |row| {
        let waits_for = id_or_null(row, 2)?.map(ChangeId);
        Ok((row.get(0)?, PendingChange { change: change(row, 3, replica)?, sent: row.get(1)?, waits_for }))
    })
}

fn read_refused(db: &Connection, replica: ReplicaId) -> Result<Vec<RefusedChange>, StoreError> {
    let sql = "SELECT reason, change_id, prev, base_seq, base_hash, format, apply_rev, label, ops
               FROM local_refused ORDER BY rowid";
    rows(db, sql, |row| Ok(RefusedChange { change: change(row, 1, replica)?, reason: row.get(0)? }))
}

fn read_undo(db: &Connection) -> Result<Vec<(i64, UndoEntry)>, StoreError> {
    rows(db, "SELECT n, change_id, inverse, confirmed, state, joined FROM local_undo ORDER BY n", |row| {
        let entry = UndoEntry {
            change: ChangeId(id(row, 1)?),
            // What takes a change dropped unsent to its other side is the change itself, whatever its ops are.
            inverse: decode_log_ops(OP_FORMAT, &row.get::<_, Vec<u8>>(2)?)?,
            confirmed: row.get(3)?,
            undone: row.get::<_, String>(4)? == "undone",
            joined: row.get(5)?,
        };
        Ok((row.get(0)?, entry))
    })
}
