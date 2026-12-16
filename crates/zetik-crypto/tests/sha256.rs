//! FIPS 180-4 test vectors for plain `SHA-256`.

// Rust guideline compliant 2026-12-09

use zetik_crypto::{SHA256_LEN, Sha256Hasher, compute_sha256};

const fn assert_send_sync<T: Send + Sync>() {}

const _: () = assert_send_sync::<Sha256Hasher>();

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut hex = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[test]
fn fips_180_4_vector_abc() {
    let digest = compute_sha256(b"abc");
    assert_eq!(digest.len(), SHA256_LEN);
    assert_eq!(
        to_hex(&digest),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn fips_180_4_vector_empty_message() {
    assert_eq!(
        to_hex(&compute_sha256(b"")),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}

#[test]
fn fips_180_4_vector_two_block_message() {
    assert_eq!(
        to_hex(&compute_sha256(
            b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
        )),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

#[test]
fn streaming_hasher_matches_the_one_shot_digest_across_chunk_splits() {
    let message = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    for split in [0, 1, 55, 56] {
        let mut hasher = Sha256Hasher::new();
        hasher.update(&message[..split]);
        hasher.update(&message[split..]);
        assert_eq!(
            to_hex(&hasher.finalize()),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
            "split at {split}"
        );
    }
}

#[test]
fn streaming_hasher_is_an_io_writer() {
    use std::io::Write as _;

    let mut hasher = Sha256Hasher::default();
    hasher.write_all(b"abc").expect("in-memory write");
    hasher.flush().expect("flush");
    assert_eq!(hasher.finalize(), compute_sha256(b"abc"));
}
