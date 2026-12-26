//! Work package: foundation (day-0 track "Documents", 15.2). One step of the confirmed log: the check of `base_hash`,
//! `apply`, and the log hash (10.2).

use crate::doc::encode::{log_hash, log_hash_start, StateDigest};
use crate::doc::{Adjustment, Change, Document, Tracked};

/// The shape of `Document::apply_tracked`. A replica holds the one it runs, so that a test can give it a faulty one
/// (10.7, case 11).
pub type ApplyFn = fn(&mut Document, &Change, &mut StateDigest) -> Tracked;

/// Folds the next change of the log into the confirmed document. `hashes` holds the log hash at every sequence number up
/// to now, `h_0` first, and gains the new one; `digest` is the state digest of `doc` and is kept so.
///
/// "A change whose `base_hash` is not the folding replica's own hash at that sequence number, or whose `base_seq` is not
/// below its own sequence number, is folded as a no-op with the adjustment `BaseMismatch`." Section 10.2.
pub fn fold(doc: &mut Document, digest: &mut StateDigest, hashes: &mut Vec<[u8; 32]>, change: &Change) -> Tracked {
    fold_with(Document::apply_tracked, doc, digest, hashes, change)
}

/// [`fold`] with a given `apply`.
pub fn fold_with(
    apply: ApplyFn,
    doc: &mut Document,
    digest: &mut StateDigest,
    hashes: &mut Vec<[u8; 32]>,
    change: &Change,
) -> Tracked {
    if hashes.is_empty() {
        hashes.push(log_hash_start(doc.id));
    }
    let base = usize::try_from(change.base_seq).ok().and_then(|seq| hashes.get(seq));
    let tracked = if base == Some(&change.base_hash) {
        apply(doc, change, digest)
    } else {
        Tracked { applied: doc.pass_over(Adjustment::BaseMismatch), ..Tracked::default() }
    };
    if let Some(previous) = hashes.last() {
        hashes.push(log_hash(previous, change, &tracked.applied.adjusted, &digest.bytes()));
    }
    tracked
}
