//! Work package: Storage and sync. Implements `MemoryHub` of 10.7.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::doc::encode::encode_change;
use crate::doc::{Change, OP_FORMAT};
use crate::ids::{ChangeId, DocId};
use crate::sync::{
    BlobHash, Head, Pulled, PushResult, Transport, TransportError, MAX_BLOB_BYTES, MAX_CHANGE_BYTES, MAX_PULL_BYTES,
    MAX_PULL_CHANGES, MAX_PUSH_BYTES, MAX_PUSH_CHANGES,
};

/// "An in-process implementation of the whole server contract, blobs and page caps included, with fault injection: lost
/// requests, lost responses after commit, duplicates, delays, reordering, throttling and partitions" (10.7).
///
/// Several clients share one hub through [`MemoryHub::link`], one at a time. The hub is itself the transport of a client
/// without a name.
#[derive(Default)]
pub struct MemoryHub {
    docs: BTreeMap<DocId, HubDocument>,
    /// what is to go wrong with the next requests of each user, in order
    faults: BTreeMap<String, VecDeque<Fault>>,
    partitioned: BTreeSet<String>,
    delayed: Vec<Delayed>,
    /// Counts requests. It stands in for the server's clock: `Pulled::server_ms`.
    clock: u64,
}

#[derive(Default)]
struct HubDocument {
    title: String,
    /// each change with the length of its encoding
    log: Vec<(Pulled, usize)>,
    seqs: BTreeMap<ChangeId, u64>,
    blobs: BTreeMap<BlobHash, (String, Vec<u8>)>,
}

/// One thing that goes wrong with one request. Section 10.7.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The request never arrives.
    LostRequest,
    /// The request is carried out and its answer is lost.
    LostResponse,
    /// The request arrives twice.
    Duplicate,
    /// The client gives up on the request, and it arrives after this many others, whoever sent them: a delay, and a
    /// reordering. Only a push has an effect when it is late.
    Delay(u64),
    /// `TransportError::Throttled`
    Throttle { retry_after_ms: u64 },
}

struct Delayed {
    due: u64,
    doc: DocId,
    user: String,
    changes: Vec<Change>,
}

impl MemoryHub {
    /// A hub with no documents and no faults. Section 10.7.
    pub fn new() -> MemoryHub {
        MemoryHub::default()
    }

    /// The hub as one user's transport: the user is stamped on every change it sequences, and the faults are the user's own.
    pub fn link(&mut self, user: &str) -> HubLink<'_> {
        HubLink { hub: self, user: user.into() }
    }

    /// Makes a coming request of a user go wrong: the first one that no earlier fault is waiting for.
    pub fn inject(&mut self, user: &str, fault: Fault) {
        self.faults.entry(user.into()).or_default().push_back(fault);
    }

    /// Cuts a user off, or lets them back in. Every request of theirs is `Offline` meanwhile.
    pub fn partition(&mut self, user: &str, cut: bool) {
        if cut {
            self.partitioned.insert(user.into());
        } else {
            self.partitioned.remove(user);
        }
    }

    /// Ends all trouble: no fault is left waiting, nobody is cut off, and what was delayed arrives now.
    pub fn heal(&mut self) {
        self.faults.clear();
        self.partitioned.clear();
        self.deliver(u64::MAX);
    }

    /// The changes of a document in their order. None: there is no such document.
    pub fn log(&self, doc: DocId) -> Option<Vec<Pulled>> {
        Some(self.docs.get(&doc)?.log.iter().map(|(pulled, _)| pulled.clone()).collect())
    }

    /// The title a document was created with.
    pub fn title(&self, doc: DocId) -> Option<&str> {
        self.docs.get(&doc).map(|doc| doc.title.as_str())
    }

    /// Loses every change after `seq`, as a server restored from an old backup has.
    pub fn lose_history(&mut self, doc: DocId, seq: u64) {
        if let Some(doc) = self.docs.get_mut(&doc) {
            doc.log.retain(|(pulled, _)| pulled.seq <= seq);
            doc.seqs.retain(|_, at| *at <= seq);
        }
    }

    /// Carries out one request of a user, with whatever is to go wrong. `late` is what a delayed request leaves behind.
    fn request<T>(
        &mut self,
        user: &str,
        late: Option<(DocId, &[Change])>,
        run: impl Fn(&mut MemoryHub) -> Result<T, TransportError>,
    ) -> Result<T, TransportError> {
        self.clock = self.clock.saturating_add(1);
        self.deliver(self.clock);
        if self.partitioned.contains(user) {
            return Err(TransportError::Offline);
        }
        match self.faults.get_mut(user).and_then(VecDeque::pop_front) {
            None => run(self),
            Some(Fault::LostRequest) => Err(TransportError::Offline),
            Some(Fault::LostResponse) => {
                let _lost = run(self);
                Err(TransportError::Offline)
            }
            Some(Fault::Duplicate) => {
                let _first = run(self);
                run(self)
            }
            Some(Fault::Delay(requests)) => {
                if let Some((doc, changes)) = late {
                    let due = self.clock.saturating_add(requests);
                    self.delayed.push(Delayed { due, doc, user: user.into(), changes: changes.to_vec() });
                }
                Err(TransportError::Offline)
            }
            Some(Fault::Throttle { retry_after_ms }) => Err(TransportError::Throttled { retry_after_ms }),
        }
    }

    /// The delayed pushes that are due arrive, in the order of their times.
    fn deliver(&mut self, now: u64) {
        let (mut due, waiting): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.delayed).into_iter().partition(|delayed| delayed.due <= now);
        self.delayed = waiting;
        due.sort_by_key(|delayed| delayed.due);
        for push in due {
            // Nobody waits for the answer any more.
            let _late = self.sequence(push.doc, &push.user, &push.changes);
        }
    }

    fn document(&mut self, doc: DocId) -> Result<&mut HubDocument, TransportError> {
        self.docs.get_mut(&doc).ok_or(TransportError::NoSuchDocument)
    }

    /// `sync:push` of 10.6.
    fn sequence(&mut self, doc: DocId, user: &str, changes: &[Change]) -> Result<Vec<PushResult>, TransportError> {
        let now = self.clock;
        let doc = self.document(doc)?;
        let mut results = Vec::new();
        let mut total = 0;
        for change in changes.iter().take(MAX_PUSH_CHANGES) {
            let bytes = encode_change(change).len();
            total += bytes;
            // The first change is answered whatever its size, or its sender would never learn that it is refused.
            if total > MAX_PUSH_BYTES && !results.is_empty() {
                break;
            }
            let head = doc.head();
            results.push(if let Some(seq) = doc.seqs.get(&change.id) {
                PushResult::Sequenced(*seq)
            } else if bytes > MAX_CHANGE_BYTES {
                PushResult::Refused(format!("the change is too large: {bytes} bytes of at most {MAX_CHANGE_BYTES}"))
            } else if change.base_seq > head {
                PushResult::Refused(format!("the change was made at {}, and the server is at {head}", change.base_seq))
            } else {
                let seq = head + 1;
                let user = (!user.is_empty()).then(|| user.to_string());
                doc.seqs.insert(change.id, seq);
                doc.log.push((Pulled { seq, change: change.clone(), user, server_ms: Some(now) }, bytes));
                PushResult::Sequenced(seq)
            });
        }
        Ok(results)
    }
}

impl HubDocument {
    fn head(&self) -> u64 {
        self.log.last().map_or(0, |(pulled, _)| pulled.seq)
    }

    /// `sync:pull` of 10.6.
    fn page(&self, after: u64, max_count: u32, max_bytes: u32) -> Vec<Pulled> {
        let count = max_count.clamp(1, MAX_PULL_CHANGES) as usize;
        let most = max_bytes.min(MAX_PULL_BYTES) as usize;
        let start = usize::try_from(after).unwrap_or(usize::MAX);
        let mut total = 0;
        let mut page = Vec::new();
        for (pulled, bytes) in self.log.iter().skip(start).take(count) {
            total += bytes;
            if total > most && !page.is_empty() {
                break;
            }
            page.push(pulled.clone());
        }
        page
    }
}

/// One user's connection to a [`MemoryHub`].
pub struct HubLink<'a> {
    hub: &'a mut MemoryHub,
    user: String,
}

impl Transport for HubLink<'_> {
    fn create(&mut self, doc: DocId, title: &str) -> Result<Head, TransportError> {
        self.hub.request(&self.user, None, |hub| {
            let made = || HubDocument { title: title.into(), ..HubDocument::default() };
            Ok(Head { seq: hub.docs.entry(doc).or_insert_with(made).head(), format: OP_FORMAT })
        })
    }

    fn head(&mut self, doc: DocId) -> Result<Head, TransportError> {
        self.hub.request(&self.user, None, |hub| Ok(Head { seq: hub.document(doc)?.head(), format: OP_FORMAT }))
    }

    fn push(&mut self, doc: DocId, changes: &[Change]) -> Result<Vec<PushResult>, TransportError> {
        self.hub.request(&self.user, Some((doc, changes)), |hub| hub.sequence(doc, &self.user, changes))
    }

    fn pull(&mut self, doc: DocId, after: u64, max_count: u32, max_bytes: u32) -> Result<Vec<Pulled>, TransportError> {
        self.hub.request(&self.user, None, |hub| Ok(hub.document(doc)?.page(after, max_count, max_bytes)))
    }

    fn has_blobs(&mut self, doc: DocId, hashes: &[BlobHash]) -> Result<Vec<bool>, TransportError> {
        self.hub.request(&self.user, None, |hub| {
            let doc = hub.document(doc)?;
            Ok(hashes.iter().map(|hash| doc.blobs.contains_key(hash)).collect())
        })
    }

    fn get_blob(&mut self, doc: DocId, hash: BlobHash) -> Result<Vec<u8>, TransportError> {
        self.hub.request(&self.user, None, |hub| {
            hub.document(doc)?.blobs.get(&hash).map(|(_, bytes)| bytes.clone()).ok_or(TransportError::NoSuchBlob)
        })
    }

    fn put_blob(&mut self, doc: DocId, hash: BlobHash, mime: &str, bytes: &[u8]) -> Result<(), TransportError> {
        self.hub.request(&self.user, None, |hub| {
            let doc = hub.document(doc)?;
            if bytes.len() > MAX_BLOB_BYTES || BlobHash::of(bytes) != hash {
                return Err(TransportError::BadBlob);
            }
            doc.blobs.entry(hash).or_insert_with(|| (mime.into(), bytes.to_vec()));
            Ok(())
        })
    }
}

impl Transport for MemoryHub {
    fn create(&mut self, doc: DocId, title: &str) -> Result<Head, TransportError> {
        self.link("").create(doc, title)
    }

    fn head(&mut self, doc: DocId) -> Result<Head, TransportError> {
        self.link("").head(doc)
    }

    fn push(&mut self, doc: DocId, changes: &[Change]) -> Result<Vec<PushResult>, TransportError> {
        self.link("").push(doc, changes)
    }

    fn pull(&mut self, doc: DocId, after: u64, max_count: u32, max_bytes: u32) -> Result<Vec<Pulled>, TransportError> {
        self.link("").pull(doc, after, max_count, max_bytes)
    }

    fn has_blobs(&mut self, doc: DocId, hashes: &[BlobHash]) -> Result<Vec<bool>, TransportError> {
        self.link("").has_blobs(doc, hashes)
    }

    fn get_blob(&mut self, doc: DocId, hash: BlobHash) -> Result<Vec<u8>, TransportError> {
        self.link("").get_blob(doc, hash)
    }

    fn put_blob(&mut self, doc: DocId, hash: BlobHash, mime: &str, bytes: &[u8]) -> Result<(), TransportError> {
        self.link("").put_blob(doc, hash, mime, bytes)
    }
}
