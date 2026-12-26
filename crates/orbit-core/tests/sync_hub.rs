//! `MemoryHub` as the server contract of 10.6, its caps, its blobs and its faults (10.7).

mod doc_support;

use doc_support::*;
use orbit_core::doc::encode::encode_change;
use orbit_core::doc::*;
use orbit_core::ids::*;
use orbit_core::sync::*;

fn change(id: u128, base_seq: u64, ops: Vec<Op>) -> Change {
    Change { base_seq, ..Log::new().change(ChangeId(id), 0, ops) }
}

fn small(id: u128) -> Change {
    change(id, 0, vec![del(1)])
}

/// A change of about this many bytes.
fn large(id: u128, bytes: usize) -> Change {
    change(id, 0, vec![set(1, "w", &"x".repeat(bytes))])
}

fn hub() -> MemoryHub {
    let mut hub = MemoryHub::new();
    hub.create(DOC, "House").unwrap();
    hub
}

fn ids(hub: &MemoryHub) -> Vec<u128> {
    hub.log(DOC).unwrap().iter().map(|pulled| pulled.change.id.0).collect()
}

fn seqs(page: &[Pulled]) -> Vec<u64> {
    page.iter().map(|pulled| pulled.seq).collect()
}

#[test]
fn create_is_idempotent() {
    let mut hub = hub();
    hub.push(DOC, &[small(1)]).unwrap();
    assert_eq!(hub.create(DOC, "Another title"), Ok(Head { seq: 1, format: OP_FORMAT }));
    assert_eq!((hub.title(DOC), hub.log(DOC).unwrap().len()), (Some("House"), 1));
}

#[test]
fn a_document_that_was_not_created() {
    let mut hub = MemoryHub::new();
    let none = TransportError::NoSuchDocument;
    assert_eq!(hub.head(DOC), Err(none.clone()));
    assert_eq!(hub.push(DOC, &[small(1)]), Err(none.clone()));
    assert_eq!(hub.pull(DOC, 0, 1, 1), Err(none.clone()));
    assert_eq!(hub.has_blobs(DOC, &[]), Err(none.clone()));
    assert_eq!(hub.get_blob(DOC, BlobHash::of(b"")), Err(none.clone()));
    assert_eq!(hub.put_blob(DOC, BlobHash::of(b""), "", b""), Err(none));
    assert!(hub.log(DOC).is_none() && hub.title(DOC).is_none());
}

#[test]
fn push_assigns_a_dense_order_and_reuses_the_number_of_a_known_change() {
    let mut hub = hub();
    assert_eq!(hub.push(DOC, &[small(1), small(2)]).unwrap(), [PushResult::Sequenced(1), PushResult::Sequenced(2)]);
    let again = hub.push(DOC, &[small(2), small(3), small(1), small(3)]).unwrap();
    assert_eq!(again, [2, 3, 1, 3].map(PushResult::Sequenced));
    assert_eq!(ids(&hub), [1, 2, 3]);
    assert_eq!(hub.head(DOC).unwrap().seq, 3);
}

#[test]
fn push_refuses_a_base_beyond_the_head_and_goes_on() {
    let mut hub = hub();
    let results = hub.push(DOC, &[small(1), change(2, 2, vec![]), change(3, 1, vec![])]).unwrap();
    assert!(
        matches!(&results[..], [PushResult::Sequenced(1), PushResult::Refused(_), PushResult::Sequenced(2)]),
        "{results:?}"
    );
    assert_eq!(ids(&hub), [1, 3]);
}

#[test]
fn push_refuses_a_change_that_is_too_large() {
    let mut hub = hub();
    let frame = encode_change(&large(1, 0)).len();
    let fits = large(1, MAX_CHANGE_BYTES - frame);
    assert_eq!(encode_change(&fits).len(), MAX_CHANGE_BYTES);
    let results = hub.push(DOC, &[fits, large(2, MAX_CHANGE_BYTES - frame + 1)]).unwrap();
    assert!(matches!(&results[..], [PushResult::Sequenced(1), PushResult::Refused(_)]), "{results:?}");
}

#[test]
fn push_takes_16_changes_and_2_mib() {
    let mut hub = hub();
    let many: Vec<Change> = (1..=20).map(small).collect();
    assert_eq!(hub.push(DOC, &many).unwrap().len(), MAX_PUSH_CHANGES);
    let heavy: Vec<Change> = (101..=110).map(|id| large(id, 255 << 10)).collect();
    assert_eq!(hub.push(DOC, &heavy).unwrap().len(), 8);
}

/// The first change is answered however large it is: silence would leave its sender with nothing to do but push it again.
#[test]
fn push_answers_a_change_that_is_larger_than_a_push() {
    let mut hub = hub();
    let results = hub.push(DOC, &[large(1, MAX_PUSH_BYTES), small(2)]).unwrap();
    assert!(matches!(&results[..], [PushResult::Refused(_)]), "{results:?}");
    let results = hub.push(DOC, &[small(2), large(1, MAX_PUSH_BYTES), small(3)]).unwrap();
    assert_eq!(results, [PushResult::Sequenced(1)], "behind another one it waits for its turn");
}

#[test]
fn pull_pages_by_count_and_by_bytes_with_at_least_one_change() {
    let mut hub = hub();
    for id in 1..=5 {
        hub.push(DOC, &[large(id, 1000)]).unwrap();
    }
    let one = encode_change(&large(1, 1000)).len() as u32;
    assert_eq!(seqs(&hub.pull(DOC, 0, 2, u32::MAX).unwrap()), [1, 2]);
    assert_eq!(seqs(&hub.pull(DOC, 2, 9, u32::MAX).unwrap()), [3, 4, 5]);
    assert_eq!(seqs(&hub.pull(DOC, 0, 9, 3 * one).unwrap()), [1, 2, 3]);
    assert_eq!(seqs(&hub.pull(DOC, 0, 9, 3 * one - 1).unwrap()), [1, 2]);
    assert_eq!(seqs(&hub.pull(DOC, 1, 9, 0).unwrap()), [2]);
    assert_eq!(seqs(&hub.pull(DOC, 1, 0, 0).unwrap()), [2]);
    assert!(hub.pull(DOC, 5, 9, u32::MAX).unwrap().is_empty());
    assert!(hub.pull(DOC, u64::MAX, 9, u32::MAX).unwrap().is_empty());
}

#[test]
fn pull_clamps_what_the_client_asks_for() {
    let mut hub = hub();
    let changes: Vec<Change> = (1..=2100).map(small).collect();
    for batch in changes.chunks(16) {
        hub.push(DOC, batch).unwrap();
    }
    assert_eq!(hub.pull(DOC, 0, u32::MAX, u32::MAX).unwrap().len(), 2000);
    let mut heavy = self::hub();
    for id in 1..=10 {
        heavy.push(DOC, &[large(id, 255 << 10)]).unwrap();
    }
    assert_eq!(heavy.pull(DOC, 0, u32::MAX, u32::MAX).unwrap().len(), 8);
}

#[test]
fn a_pulled_change_carries_the_servers_author_and_time() {
    let mut hub = hub();
    hub.link("ann").push(DOC, &[small(1)]).unwrap();
    hub.link("bob").push(DOC, &[small(2)]).unwrap();
    hub.push(DOC, &[small(3)]).unwrap();
    let page = hub.pull(DOC, 0, 9, u32::MAX).unwrap();
    let users: Vec<Option<&str>> = page.iter().map(|pulled| pulled.user.as_deref()).collect();
    assert_eq!(users, [Some("ann"), Some("bob"), None]);
    assert!(page.windows(2).all(|two| two[0].server_ms < two[1].server_ms));
}

#[test]
fn blobs_are_addressed_by_content() {
    let mut hub = hub();
    let (hash, other) = (BlobHash::of(b"pixels"), BlobHash::of(b"others"));
    assert_eq!(hub.get_blob(DOC, hash), Err(TransportError::NoSuchBlob));
    assert_eq!(hub.put_blob(DOC, other, "image/png", b"pixels"), Err(TransportError::BadBlob));
    assert_eq!(hub.put_blob(DOC, hash, "image/png", b"pixels"), Ok(()));
    assert_eq!(hub.put_blob(DOC, hash, "image/png", b"pixels"), Ok(()));
    assert_eq!(hub.has_blobs(DOC, &[hash, other]), Ok(vec![true, false]));
    assert_eq!(hub.get_blob(DOC, hash), Ok(b"pixels".to_vec()));
    let most = vec![0; MAX_BLOB_BYTES];
    assert_eq!(hub.put_blob(DOC, BlobHash::of(&most), "", &most), Ok(()));
    let more = vec![0; MAX_BLOB_BYTES + 1];
    assert_eq!(hub.put_blob(DOC, BlobHash::of(&more), "", &more), Err(TransportError::BadBlob));
}

#[test]
fn faults() {
    let offline = Err(TransportError::Offline);
    // Lost on the way there, and on the way back.
    let mut hub = hub();
    hub.inject("ann", Fault::LostRequest);
    hub.inject("ann", Fault::LostResponse);
    hub.inject("ann", Fault::Duplicate);
    hub.inject("ann", Fault::Throttle { retry_after_ms: 7 });
    assert_eq!(hub.link("ann").push(DOC, &[small(1)]), offline);
    assert!(ids(&hub).is_empty());
    assert_eq!(hub.link("bob").head(DOC).unwrap().seq, 0, "ann's trouble is not bob's");
    assert_eq!(hub.link("ann").push(DOC, &[small(1)]), offline);
    assert_eq!(ids(&hub), [1]);
    assert_eq!(hub.link("ann").push(DOC, &[small(2)]), Ok(vec![PushResult::Sequenced(2)]));
    assert_eq!(ids(&hub), [1, 2]);
    assert_eq!(hub.link("ann").head(DOC), Err(TransportError::Throttled { retry_after_ms: 7 }));
    assert_eq!(hub.link("ann").head(DOC).unwrap().seq, 2);

    // A delayed push arrives after later ones.
    hub.inject("ann", Fault::Delay(2));
    assert_eq!(hub.link("ann").push(DOC, &[small(3)]), offline);
    hub.link("bob").push(DOC, &[small(4)]).unwrap();
    assert_eq!(ids(&hub), [1, 2, 4]);
    hub.link("bob").push(DOC, &[small(5)]).unwrap();
    assert_eq!(ids(&hub), [1, 2, 4, 3, 5]);
    assert_eq!(hub.log(DOC).unwrap()[3].user.as_deref(), Some("ann"));

    hub.partition("ann", true);
    assert_eq!(hub.link("ann").push(DOC, &[small(6)]).map(|_| ()), Err(TransportError::Offline));
    hub.link("bob").head(DOC).unwrap();
    hub.partition("ann", false);
    hub.link("ann").head(DOC).unwrap();

    hub.inject("ann", Fault::Delay(1000));
    hub.link("ann").push(DOC, &[small(7)]).unwrap_err();
    hub.inject("ann", Fault::LostRequest);
    hub.partition("bob", true);
    hub.heal();
    assert_eq!(ids(&hub), [1, 2, 4, 3, 5, 7]);
    hub.link("ann").head(DOC).unwrap();
    hub.link("bob").head(DOC).unwrap();
}
