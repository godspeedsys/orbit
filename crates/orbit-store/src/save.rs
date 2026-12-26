//! Work package: Storage and sync. Implements `Store::commit` (10.5, "What is written together").

use std::collections::{BTreeMap, BTreeSet};

use orbit_core::doc::encode::encode_ops;
use orbit_core::doc::{Change, Document};
use orbit_core::ids::{ChangeId, RecordId};
use orbit_core::lang::TextBase;
use orbit_core::sync::{PendingChange, RefusedChange, Replica, ReplicaDelta, ReplicaState, UndoEntry};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};

use crate::load::Stored;
use crate::row::{id_or_null, signed};
use crate::{blobs, log, notices, texts, Blob, Store, StoreError};

impl Store {
    /// "Writes, in one transaction, everything one step of a `Replica` changed", with the text base row and the blob rows
    /// that belong to it, "so a crash can never leave an imported change without the base that explains it, or the
    /// reverse". Section 10.5; 15.2 item 8.
    ///
    /// The transaction is `BEGIN IMMEDIATE`. When any other process has written to the file since `replica()` or the last
    /// `commit` of this `Store`, it writes nothing and returns `StoreError::Moved`.
    ///
    /// `delta` is what `take_dirty` of this `replica` has just returned. A delta that is not written is lost to the replica,
    /// which will not name its records again, so after an error every further commit is refused until `replica()` has loaded
    /// the state anew.
    pub fn commit(
        &mut self,
        replica: &Replica,
        delta: &ReplicaDelta,
        text: Option<&TextBase>,
        blobs: &[Blob],
    ) -> Result<(), StoreError> {
        self.check_writable()?;
        let Some(stored) = self.stored.take() else {
            return Err(StoreError::Refused("the replica has to be loaded from the file first".into()));
        };
        let state = replica.state();
        if (state.doc, state.id) != (self.doc, stored.replica) {
            return Err(StoreError::Refused("the replica is not the one of this file".into()));
        }
        let tx = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if log::data_version(&tx)? != stored.data_version {
            return Err(StoreError::Moved);
        }
        let stored = write(&tx, stored, state, delta)?;
        if let Some(base) = text {
            texts::write(&tx, base)?;
        }
        blobs::write(&tx, blobs)?;
        if stored.assets {
            blobs::keep_named(&tx, &replica.assets())?;
        }
        tx.commit()?;
        self.stored.set(Some(stored));
        Ok(())
    }
}

/// Writes the step. The answer is what the file holds then.
///
/// A row is written only if it changes, so a step that changed nothing leaves the file alone and wakes no viewer.
fn write(db: &Connection, stored: Stored, state: &ReplicaState, delta: &ReplicaDelta) -> Result<Stored, StoreError> {
    // A record may be written before its parent.
    db.execute_batch("PRAGMA defer_foreign_keys = ON")?;
    let mut head = stored.head;
    if delta.refolded {
        db.execute_batch("DELETE FROM doc_fields; DELETE FROM doc_records; DELETE FROM log_changes;")?;
        head = 0;
    }
    let follows = delta.confirmed.iter().zip(head + 1..).all(|((pulled, _), seq)| pulled.seq == seq);
    if !follows || head + delta.confirmed.len() as u64 != state.head {
        return Err(StoreError::Refused("the replica has taken steps that this file was not told of".into()));
    }
    let mut assets = log::append(db, &delta.confirmed)? || stored.assets;
    if delta.refolded {
        write_records(db, &state.confirmed, state.confirmed.records.keys().copied().collect())?;
    } else {
        write_records(db, &state.confirmed, delta.records.iter().copied().collect())?;
    }

    let queued: BTreeSet<ChangeId> = delta.pending.iter().map(|pending| pending.change.id).collect();
    let pending = write_rows(
        stored.pending,
        &delta.pending,
        |old| queued.contains(&old.change.id),
        |old, new| old.change.id == new.change.id,
        |write| write_pending(db, write, &mut assets),
    )?;
    let undo = write_rows(stored.undo, &delta.undo, |_| true, |_, _| true, |write| write_undo(db, write))?;

    let mut mine = db.prepare_cached("INSERT INTO local_mine (change_id) VALUES (?1) ON CONFLICT DO NOTHING")?;
    for id in &delta.mine {
        mine.execute([id.0.to_be_bytes()])?;
    }
    notices::write(db, delta.acknowledged, &delta.notices)?;
    write_refused(db, &delta.refused)?;

    if state.remote != stored.remote {
        db.execute("UPDATE orb_meta SET sequencer = ?1", [if state.remote { "remote" } else { "local" }])?;
        texts::forget_seqs(db)?;
    }
    if (state.head, state.folded_rev) != (stored.head, stored.folded_rev) {
        let sql = "UPDATE local_replica SET pulled = ?1, folded_rev = ?2";
        db.execute(sql, params![signed(state.head), state.folded_rev])?;
    }
    Ok(Stored {
        data_version: stored.data_version,
        replica: stored.replica,
        remote: state.remote,
        folded_rev: state.folded_rev,
        head: state.head,
        pending,
        undo,
        assets,
    })
}

/// Writes the records `ids` as they are in `doc`, and the places of the siblings that have shifted with them.
///
/// `ids` holds every record that is new, that changed or that stands behind another sibling than before. So the first place
/// of a body that has another record in it than before has one of them, and all in front of it stand where they did.
fn write_records(db: &Connection, doc: &Document, ids: BTreeSet<RecordId>) -> Result<(), StoreError> {
    let parents: BTreeSet<Option<RecordId>> =
        ids.iter().filter_map(|id| doc.records.get(id)).map(|record| record.parent).collect();
    let mut places = BTreeMap::new();
    for parent in parents {
        let siblings = doc.children(parent).iter().zip(0i64..);
        places.extend(siblings.filter(|(id, _)| ids.contains(id)).map(|(id, pos)| (*id, pos)));
    }

    let mut select = db.prepare_cached("SELECT parent, pos FROM doc_records WHERE id = ?1")?;
    let mut upsert = db.prepare_cached(
        "INSERT INTO doc_records (id, parent, pos, kind, name, note, deleted,
                                  name_by, place_by, live_by, note_by, name_at, place_at, live_at, note_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT (id) DO UPDATE SET parent = ?2, pos = ?3, kind = ?4, name = ?5, note = ?6, deleted = ?7,
           name_by = ?8, place_by = ?9, live_by = ?10, note_by = ?11,
           name_at = ?12, place_at = ?13, live_at = ?14, note_at = ?15",
    )?;
    let mut clear = db.prepare_cached("DELETE FROM doc_fields WHERE record = ?1")?;
    let mut insert =
        db.prepare_cached("INSERT INTO doc_fields (record, name, expr, by, touched) VALUES (?1, ?2, ?3, ?4, ?5)")?;
    // The first place that changed under each parent.
    let mut shifted: BTreeMap<Option<RecordId>, i64> = BTreeMap::new();
    for id in &ids {
        let (Some(record), Some(pos)) = (doc.records.get(id), places.get(id)) else {
            return Err(StoreError::Refused(format!("the replica has no {id:?}")));
        };
        let key = id.0.to_be_bytes();
        let place = |row: &Row<'_>| Ok((id_or_null(row, 0)?.map(RecordId), row.get(1)?));
        if select.query_row([key], place).optional()? != Some((record.parent, *pos)) {
            shifted.entry(record.parent).and_modify(|first| *first = *pos.min(first)).or_insert(*pos);
        }
        let by = &record.by;
        upsert.execute(params![
            key,
            record.parent.map(|parent| parent.0.to_be_bytes()),
            pos,
            record.kind.to_text(),
            record.name.as_deref(),
            record.note,
            record.deleted,
            by.name.by.0.to_be_bytes(),
            by.place.by.0.to_be_bytes(),
            by.live.by.0.to_be_bytes(),
            by.note.by.0.to_be_bytes(),
            by.name.touched.0.to_be_bytes(),
            by.place.touched.0.to_be_bytes(),
            by.live.touched.0.to_be_bytes(),
            by.note.touched.0.to_be_bytes(),
        ])?;
        clear.execute([key])?;
        for (name, field) in &record.fields {
            let value = field.value.as_ref().map(|value| &*value.0);
            let (by, touched) = (field.slot.by.0.to_be_bytes(), field.slot.touched.0.to_be_bytes());
            insert.execute(params![key, &**name, value, by, touched])?;
        }
    }

    let mut place = db.prepare_cached("UPDATE doc_records SET pos = ?2 WHERE id = ?1 AND pos <> ?2")?;
    for (parent, first) in shifted {
        let siblings = doc.children(parent).iter().zip(0i64..);
        for (id, pos) in siblings.filter(|(id, pos)| *pos >= first && !ids.contains(id)) {
            place.execute(params![id.0.to_be_bytes(), pos])?;
        }
    }
    Ok(())
}

/// What is done to one row of a table that holds a list, the first of it with the least key.
enum Write<'a, T> {
    Insert(&'a T),
    Update(i64, &'a T),
    Delete(i64),
}

/// Makes the rows of such a table those of `new`, writing only what differs: after an attach the queue is as long as the log.
/// `stays`: the row is still in the list; `same`: it is this one of it. `write` returns the key of a row it inserts.
fn write_rows<T: Clone + PartialEq>(
    stored: Vec<(i64, T)>,
    new: &[T],
    stays: impl Fn(&T) -> bool,
    same: impl Fn(&T, &T) -> bool,
    mut write: impl FnMut(Write<'_, T>) -> Result<i64, StoreError>,
) -> Result<Vec<(i64, T)>, StoreError> {
    let mut rows: Vec<(i64, T)> = Vec::with_capacity(new.len());
    let mut in_order = true;
    for (n, old) in stored {
        match new.get(rows.len()) {
            Some(now) if in_order && stays(&old) && same(&old, now) => {
                if old != *now {
                    write(Write::Update(n, now))?;
                }
                rows.push((n, now.clone()));
            }
            _ => {
                // One that stays, but behind a new one, is written again behind it with all that follow.
                in_order &= !stays(&old);
                write(Write::Delete(n))?;
            }
        }
    }
    for now in new.iter().skip(rows.len()) {
        rows.push((write(Write::Insert(now))?, now.clone()));
    }
    Ok(rows)
}

fn write_pending(db: &Connection, write: Write<'_, PendingChange>, assets: &mut bool) -> Result<i64, StoreError> {
    let (n, PendingChange { change, sent, waits_for }) = match write {
        Write::Delete(n) => {
            db.prepare_cached("DELETE FROM local_pending WHERE n = ?1")?.execute([n])?;
            return Ok(n);
        }
        Write::Update(n, pending) => (Some(n), pending),
        Write::Insert(pending) => (None, pending),
    };
    let sql = match n {
        Some(_) => {
            "UPDATE local_pending SET change_id = ?2, prev = ?3, base_seq = ?4, base_hash = ?5, format = ?6, apply_rev = ?7,
                                      label = ?8, ops = ?9, sent = ?10, waits_for = ?11 WHERE n = ?1"
        }
        None => {
            "INSERT INTO local_pending (n, change_id, prev, base_seq, base_hash, format, apply_rev, label, ops, sent, waits_for)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)"
        }
    };
    let Change { id, prev, base_seq, base_hash, format, apply_rev, label, ops, .. } = change;
    let ops = encode_ops(ops);
    *assets |= log::names_asset(&ops);
    let (id, prev) = (id.0.to_be_bytes(), prev.0.to_be_bytes());
    let waits_for = waits_for.map(|target| target.0.to_be_bytes());
    db.prepare_cached(sql)?.execute(params![
        n,
        id,
        prev,
        signed(*base_seq),
        base_hash,
        format,
        apply_rev,
        label,
        ops,
        sent,
        waits_for
    ])?;
    Ok(n.unwrap_or_else(|| db.last_insert_rowid()))
}

fn write_undo(db: &Connection, write: Write<'_, UndoEntry>) -> Result<i64, StoreError> {
    let (n, entry) = match write {
        Write::Delete(n) => {
            db.prepare_cached("DELETE FROM local_undo WHERE n = ?1")?.execute([n])?;
            return Ok(n);
        }
        Write::Update(n, entry) => (Some(n), entry),
        Write::Insert(entry) => (None, entry),
    };
    let sql = match n {
        Some(_) => {
            "UPDATE local_undo SET change_id = ?2, inverse = ?3, confirmed = ?4, state = ?5, joined = ?6 WHERE n = ?1"
        }
        None => {
            "INSERT INTO local_undo (n, change_id, inverse, confirmed, state, joined) VALUES (?1, ?2, ?3, ?4, ?5, ?6)"
        }
    };
    let UndoEntry { change, inverse, confirmed, undone, joined } = entry;
    let state = if *undone { "undone" } else { "done" };
    let change = change.0.to_be_bytes();
    db.prepare_cached(sql)?.execute(params![n, change, encode_ops(inverse), confirmed, state, joined])?;
    Ok(n.unwrap_or_else(|| db.last_insert_rowid()))
}

fn write_refused(db: &Connection, refused: &[RefusedChange]) -> Result<(), StoreError> {
    let mut insert = db.prepare_cached(
        "INSERT INTO local_refused (change_id, prev, base_seq, base_hash, format, apply_rev, label, ops, reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
    )?;
    for RefusedChange { change, reason } in refused {
        insert.execute(params![
            change.id.0.to_be_bytes(),
            change.prev.0.to_be_bytes(),
            signed(change.base_seq),
            change.base_hash,
            change.format,
            change.apply_rev,
            change.label,
            encode_ops(&change.ops),
            reason,
        ])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kills::{new_path, set, wall, DOC};
    use crate::RandomIds;

    /// A step that names one record of a long body writes that record and what belongs to it, and no other. A trigger of this
    /// connection's own counts.
    #[test]
    fn only_what_changed_is_written() {
        let path = new_path("little");
        let mut store = Store::create(&path, DOC).unwrap();
        let mut replica = Replica::from_parts(store.replica().unwrap(), Box::new(RandomIds));
        replica.edit("draw", (1..=200).map(|id| wall(id, "1m")).collect());
        let delta = replica.take_dirty();
        store.commit(&replica, &delta, None, &[]).unwrap();

        store.db.execute_batch("CREATE TEMP TABLE seen (what)").unwrap();
        for table in ["doc_records", "doc_fields", "doc_blobs", "log_changes", "local_undo", "local_pending"] {
            for what in ["INSERT", "UPDATE", "DELETE"] {
                let spy = format!(
                    "CREATE TEMP TRIGGER {table}_{what} AFTER {what} ON main.{table}
                     BEGIN INSERT INTO seen VALUES ('{what} {table}'); END"
                );
                store.db.execute_batch(&spy).unwrap();
            }
        }
        replica.edit("edit", vec![set(100, "2m")]);
        let delta = replica.take_dirty();
        store.commit(&replica, &delta, None, &[]).unwrap();
        let mut seen = store.db.prepare("SELECT what FROM seen ORDER BY what").unwrap();
        let seen: Vec<String> = seen.query_map([], |row| row.get(0)).unwrap().map(Result::unwrap).collect();
        // The field is taken out and put in again with its record.
        let expected =
            ["DELETE doc_fields", "INSERT doc_fields", "INSERT local_undo", "INSERT log_changes", "UPDATE doc_records"];
        assert_eq!(seen, expected);
        std::fs::remove_file(&path).unwrap();
    }

    /// The rows of a list after each of these changes to it, and how many were written.
    #[test]
    fn a_list_is_rewritten_no_further_than_it_differs() {
        // An item is a letter, which says what it is, and a digit, which is its content.
        let list = |text: &str| -> Vec<String> { text.split_whitespace().map(String::from).collect() };
        for (what, old, new, writes) in [
            ("nothing", "a0 b0 c0", "a0 b0 c0", ""),
            ("one more", "a0 b0", "a0 b0 c0", "+c0"),
            ("the first ones are gone", "a0 b0 c0", "c0", "-1 -2"),
            ("the last is gone", "a0 b0 c0", "a0 b0", "-3"),
            ("one between is gone", "a0 b0 c0", "a0 c0", "-2"),
            ("the first are marked", "a0 b0 c0", "a1 b1 c0", "=a1 =b1"),
            ("gone, marked and new", "a0 b0 c0", "b1 c0 d0", "-1 =b1 +d0"),
            ("one new between", "a0 b0 c0", "a0 x0 b0 c0", "-2 -3 +x0 +b0 +c0"),
            ("one new in place of another", "a0 b0 c0", "a0 x0 c0", "-2 -3 +x0 +c0"),
            ("all are gone", "a0 b0", "", "-1 -2"),
            ("all are new", "", "a0 b0", "+a0 +b0"),
            ("another order", "a0 b0 c0", "c0 a0", "-1 -2 -3 +c0 +a0"),
        ] {
            let new = list(new);
            let stored: Vec<(i64, String)> = (1..).zip(list(old)).collect();
            let mut table: BTreeMap<i64, String> = stored.iter().cloned().collect();
            let mut next = stored.len() as i64;
            let mut log = Vec::new();
            let rows = write_rows(
                stored,
                &new,
                |old| new.iter().any(|new| new[..1] == old[..1]),
                |old, new| old[..1] == new[..1],
                |write| {
                    let (n, item) = match write {
                        Write::Delete(n) => {
                            log.push(format!("-{n}"));
                            table.remove(&n);
                            return Ok(n);
                        }
                        Write::Update(n, item) => {
                            log.push(format!("={item}"));
                            (n, item)
                        }
                        Write::Insert(item) => {
                            log.push(format!("+{item}"));
                            next += 1;
                            (next, item)
                        }
                    };
                    table.insert(n, item.clone());
                    Ok(n)
                },
            )
            .unwrap();
            assert_eq!(log.join(" "), writes, "{what}");
            assert_eq!(table.values().cloned().collect::<Vec<_>>(), new, "{what}: the rows in the order of their keys");
            assert_eq!(rows, table.into_iter().collect::<Vec<_>>(), "{what}: what is remembered");
        }
    }
}
