//! Runs the JSON conformance vectors of `tests/vectors` from the files alone, as a second implementation would: decode
//! each change, fold it, and compare every answer. The files are described in `tests/vectors/README`.

mod doc_support;

use doc_support::{vector_path, DOC};
use orbit_core::doc::encode::*;
use orbit_core::doc::*;
use serde_json::Value;

fn read(file: &str) -> Vec<Value> {
    serde_json::from_str(&std::fs::read_to_string(vector_path(file)).unwrap()).unwrap()
}

/// The canonical bytes of a value of a vector, whose maps are sorted already.
fn bytes(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}

#[test]
fn logs() {
    let files =
        [("apply.json", 146), ("conflicts.json", 44), ("undo.json", 34), ("notices.json", 50), ("random.json", 30)];
    for (file, count) in files {
        let vectors = read(file);
        assert_eq!(vectors.len(), count, "{file}");
        for vector in vectors {
            let name = format!("{file}: {}", vector["name"]);
            let mut doc = Document::new(DOC);
            let mut digest = StateDigest::default();
            let mut hashes = Vec::new();
            for step in vector["steps"].as_array().unwrap() {
                let change = decode_change(&bytes(&step["change"])).unwrap();
                let applied = fold(&mut doc, &mut digest, &mut hashes, &change).applied;
                assert_eq!(text(encode_adjusted(&applied.adjusted)), text(bytes(&step["adjusted"])), "{name}");
                assert_eq!(text(encode_ops(&applied.inverse)), text(bytes(&step["inverse"])), "{name}");
                assert_eq!(hex(hashes.last().unwrap()), step["log_hash"], "{name}");
            }
            assert_eq!(text(encode_document(&doc)), text(bytes(&vector["document"])), "{name}");
            assert_eq!(hex(&state_digest(&doc)), vector["state_digest"], "{name}");
            assert_eq!(hex(&state_hash(&doc)), vector["state_hash"], "{name}");
        }
    }
}

#[test]
fn encodings() {
    for vector in read("encoding.json") {
        let read = decode_change(vector["bytes"].as_str().unwrap().as_bytes());
        assert_eq!(read.is_ok(), vector["reads"], "{}", vector["name"]);
        if let Ok(change) = read {
            assert_eq!(text(encode_change(&change)), vector["canonical"], "{}", vector["name"]);
        }
    }
}
