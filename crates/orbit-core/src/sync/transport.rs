//! Work package: Storage and sync. Implements the transport trait and its messages (10.6), and states the contract of the
//! server behind it.
//!
//! # The server
//!
//! The server is an **opaque sequencer**. It gives each change of a document the next number of one dense sequence and hands
//! the changes back in that order. It never interprets ops and keeps no materialised records, so there is exactly one
//! implementation of `apply`, in Rust. [`MemoryHub`](crate::sync::MemoryHub) is this contract in memory.
//!
//! # On Convex
//!
//! The mapping of 10.6, for the later crate `orbit-convex`. Its `ConvexTransport` wraps the `convex` Rust client, which is
//! asynchronous, and so drives a [`Replica`](crate::sync::Replica) through `next_request` and `handle`.
//!
//! ```text
//! tables
//!   documents { docId, title, head, format }                                        index by_doc
//!   changes   { docId, seq, changeId, replica, userId, prev, baseSeq, baseHash, format, applyRev, label, ops, bytes }
//!                                                   indexes by_doc_seq [docId, seq], by_doc_change [docId, changeId]
//!   blobs     { docId, hash, storageId, size, mime }                                index by_doc_hash [docId, hash]
//!   members   { docId, userId, role }                                               index by_doc_user   (extension point)
//!
//! functions
//!   mutation sync:create(docId, title, format)   no-op if the document exists
//!   mutation sync:push(docId, changes)        for each change: reuse the seq of a known changeId; refuse one whose baseSeq
//!                                             is beyond head; else head += 1 and insert, stamped with the caller's userId;
//!                                             patch documents.head; return one result per change
//!   query    sync:head(docId)                 { head, format }; clients subscribe and pull when it moves
//!   query    sync:pull(docId, after, maxCount, maxBytes)   by_doc_seq after `after`, .paginate({ numItems, maximumRowsRead,
//!                                             maximumBytesRead }) from the clamped caps; each change with its userId and
//!                                             _creationTime; the next call starts after the last seq returned
//!   query    blobs:has(docId, hashes)         one flag per hash
//!   mutation blobs:uploadUrl(docId)           ctx.storage.generateUploadUrl()
//!   mutation blobs:record(docId, hash, storageId, size, mime)   reads _storage for storageId and compares sha256 and size with
//!                                             the claim; on a mismatch, or if the hash is already recorded, deletes the
//!                                             uploaded file (ctx.storage.delete); records the row only when new and true
//!   query    blobs:url(docId, hash)           ctx.storage.getUrl(storageId); the client checks the hash of what it downloads
//! ```
//!
//! | Here | There |
//! |---|---|
//! | [`Transport::create`] | `sync:create`, then `sync:head` for the answer |
//! | [`Transport::head`] | `sync:head`; the subscription hands each new value to `Replica::handle` as `Response::Head` |
//! | [`Transport::push`] | `sync:push` |
//! | [`Transport::pull`] | `sync:pull`; `userId` becomes [`Pulled::user`] and `_creationTime` [`Pulled::server_ms`] |
//! | [`Transport::has_blobs`] | `blobs:has` |
//! | [`Transport::get_blob`] | `blobs:url`, then an HTTP GET |
//! | [`Transport::put_blob`] | `blobs:uploadUrl`, an HTTP POST of the bytes, then `blobs:record` |
//!
//! - **The total order.** Concurrent pushes contend on the `documents` row; Convex retries one of them.
//! - **A push** touches one `documents` row and one index lookup per change.
//! - **A pull** is one paginated read of `by_doc_seq` with all three bounds, so the page cap is enforced by the database and
//!   not by code that would first have to read the rows: `numItems` and `maximumRowsRead` hold the count
//!   ([`MAX_PULL_CHANGES`]) far below the 8,192 elements of an array and the 32,000 documents a transaction may scan, and
//!   `maximumBytesRead` holds the bytes ([`MAX_PULL_BYTES`]).
//! - **`ops` is one string**, not an array: what `doc::encode::encode_ops` writes. `bytes` is the length of
//!   `doc::encode::encode_change`. A client reads `ops` back with `decode_log_ops`; for a format it does not know it passes
//!   the change on with its `format` and `Op::Undecodable`, and the replica stops there.
//! - **Blobs.** A file is posted to the upload URL, which expires after an hour; the POST times out after two minutes. The cap
//!   of 20 MiB ([`MAX_BLOB_BYTES`]) keeps an upload inside that on a slow connection.
//! - **Authentication and sharing** are extension points: every function begins with a membership check against `members`
//!   using the caller's identity, and `userId` on a change is the server's, never the client's claim. A caller who fails it
//!   gets [`TransportError::Unauthorized`].

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::doc::Change;
use crate::ids::DocId;

/// "A field value is at most 64 KiB (`E-FIELD-TOO-LARGE`)." Section 10.6, limits.
pub const MAX_FIELD_BYTES: usize = 64 << 10;
/// "A change is at most 2,000 ops and 256 KiB encoded."
pub const MAX_CHANGE_OPS: usize = 2_000;
pub const MAX_CHANGE_BYTES: usize = 256 << 10;
/// "A push is at most 16 changes and 2 MiB."
pub const MAX_PUSH_CHANGES: usize = 16;
pub const MAX_PUSH_BYTES: usize = 2 << 20;
/// "A pull page is at most 2,000 changes or 2 MiB, whichever comes first, and always at least one change."
pub const MAX_PULL_CHANGES: u32 = 2_000;
pub const MAX_PULL_BYTES: u32 = 2 << 20;
/// "A blob is at most 20 MiB (`E-ASSET-TOO-LARGE`)."
pub const MAX_BLOB_BYTES: usize = 20 << 20;

pub trait Transport {
    /// idempotent
    fn create(&mut self, doc: DocId, title: &str) -> Result<Head, TransportError>;
    fn head(&mut self, doc: DocId) -> Result<Head, TransportError>;
    /// One result per change, in order. Idempotent by change id: a change the server has is answered with the number it
    /// has. A server may answer for the first changes of a push only; the others are then as if never sent.
    fn push(&mut self, doc: DocId, changes: &[Change]) -> Result<Vec<PushResult>, TransportError>;
    /// The changes after `after`, in order and without a gap; at least one when there is one.
    fn pull(&mut self, doc: DocId, after: u64, max_count: u32, max_bytes: u32) -> Result<Vec<Pulled>, TransportError>;
    fn has_blobs(&mut self, doc: DocId, hashes: &[BlobHash]) -> Result<Vec<bool>, TransportError>;
    fn get_blob(&mut self, doc: DocId, hash: BlobHash) -> Result<Vec<u8>, TransportError>;
    fn put_blob(&mut self, doc: DocId, hash: BlobHash, mime: &str, bytes: &[u8]) -> Result<(), TransportError>;
}

/// The SHA-256 of a blob's bytes, by which it is addressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BlobHash(pub [u8; 32]);

impl BlobHash {
    /// The address of these bytes.
    pub fn of(bytes: &[u8]) -> BlobHash {
        BlobHash(Sha256::digest(bytes).into())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Head {
    pub seq: u64,
    pub format: u16,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pulled {
    pub seq: u64,
    pub change: Change,
    // the server's record; not part of the change
    pub user: Option<String>,
    pub server_ms: Option<u64>,
}

/// one per change, in order
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PushResult {
    Sequenced(u64),
    /// for good: sending it again would be answered the same
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransportError {
    Offline,
    Throttled {
        retry_after_ms: u64,
    },
    Unauthorized,
    NoSuchDocument,
    NoSuchBlob,
    /// the bytes of a blob do not have the hash they are said to have, or are more than a blob may be
    BadBlob,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Create {
        title: String,
    },
    Head,
    Push(Vec<Change>),
    Pull {
        after: u64,
        max_count: u32,
        max_bytes: u32,
    },
    HasBlobs(Vec<BlobHash>),
    GetBlob(BlobHash),
    PutBlob(BlobHash),
    /// answered from the store, not the transport, with `Pulled`: the replica's own confirmed log,
    /// for a re-fold
    LocalLog {
        after: u64,
        max_count: u32,
    },
}

impl Request {
    /// Asks a blocking transport. None for the two requests that take the store as well: `LocalLog`, and `PutBlob`,
    /// whose bytes are there.
    pub fn send(&self, transport: &mut dyn Transport, doc: DocId) -> Option<Response> {
        let answer = match self {
            Request::Create { title } => transport.create(doc, title).map(Response::Head),
            Request::Head => transport.head(doc).map(Response::Head),
            Request::Push(changes) => transport.push(doc, changes).map(Response::Pushed),
            Request::Pull { after, max_count, max_bytes } => {
                transport.pull(doc, *after, *max_count, *max_bytes).map(Response::Pulled)
            }
            Request::HasBlobs(hashes) => transport.has_blobs(doc, hashes).map(Response::Blobs),
            Request::GetBlob(hash) => transport.get_blob(doc, *hash).map(|bytes| Response::Blob(*hash, bytes)),
            Request::PutBlob(_) | Request::LocalLog { .. } => return None,
        };
        Some(answer.unwrap_or_else(Response::Failed))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    Head(Head),
    Pushed(Vec<PushResult>),
    Pulled(Vec<Pulled>),
    Blobs(Vec<bool>),
    Blob(BlobHash, Vec<u8>),
    Stored(BlobHash),
    Failed(TransportError),
}
