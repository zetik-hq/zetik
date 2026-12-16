//! Integration tests for canonical `SHA-512` content hashing.

// Rust guideline compliant 2026-10-09

use std::collections::{BTreeSet, HashSet};

use zetik_crypto::{CONTENT_HASH_LEN, ContentHash, ContentHasher, compute_content_hash};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<ContentHash>();
    assert_send_sync::<ContentHasher>();
};

#[test]
fn matches_nist_fips_180_4_empty_input_vector() {
    let hash = compute_content_hash(b"");
    assert_eq!(
        hash.to_string(),
        "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
         47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
    );
}

#[test]
fn matches_nist_fips_180_4_single_block_vector() {
    let hash = compute_content_hash(b"abc");
    assert_eq!(
        hash.to_string(),
        "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
         2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
    );
}

#[test]
fn matches_nist_fips_180_4_multi_block_vector() {
    let input = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmno\
                  ijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
    let hash = compute_content_hash(input);
    assert_eq!(
        hash.to_string(),
        "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018\
         501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909"
    );
}

#[test]
fn detects_single_bit_flip_in_input() {
    let original = b"{\"schema_version\":\"1.0\",\"width_um\":100000}";
    let mut flipped = *original;
    flipped[original.len() - 1] ^= 0x01;

    let original_hash = compute_content_hash(original);
    let flipped_hash = compute_content_hash(flipped);

    assert_ne!(original_hash, flipped_hash);
    assert_ne!(original_hash.as_bytes(), flipped_hash.as_bytes());
    assert_ne!(original_hash.to_string(), flipped_hash.to_string());
}

#[test]
fn supports_raw_bytes_round_trip_display_ordering_and_hashing() {
    assert_eq!(CONTENT_HASH_LEN, 64);

    let mut low_bytes = [0_u8; CONTENT_HASH_LEN];
    low_bytes[63] = 0x01;
    let mut high_bytes = [0_u8; CONTENT_HASH_LEN];
    high_bytes[0] = 0x0a;

    let low = ContentHash::from_bytes(low_bytes);
    let high = ContentHash::from_bytes(high_bytes);

    assert_eq!(low.as_bytes(), &low_bytes);
    assert_eq!(low.as_ref(), low_bytes.as_slice());
    assert_eq!(low.into_bytes(), low_bytes);

    let low_hex = low.to_string();
    assert_eq!(low_hex.len(), 128);
    assert!(low_hex.starts_with("00000000"));
    assert!(low_hex.ends_with("01"));
    assert!(
        low_hex
            .chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    );

    assert!(low < high);
    let ordered: Vec<ContentHash> = BTreeSet::from([high, low, low]).into_iter().collect();
    assert_eq!(ordered, vec![low, high]);

    let hashed = HashSet::from([low, high, low]);
    assert_eq!(hashed.len(), 2);
    assert!(hashed.contains(&low));
    assert!(hashed.contains(&high));

    // Accepts &[u8], Vec<u8>, and &str uniformly via impl AsRef<[u8]>.
    let owned = Vec::from(*b"abc");
    let from_str = compute_content_hash("abc");
    let from_vec = compute_content_hash(owned);
    let from_slice = compute_content_hash(&b"abc"[..]);
    assert_eq!(from_str, from_vec);
    assert_eq!(from_vec, from_slice);
}

#[test]
fn incremental_hasher_matches_the_one_shot_digest_across_chunk_splits() {
    let input = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmno\
                  ijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
    for chunk in [1_usize, 7, 64, 111, 112, 4096] {
        let mut hasher = ContentHasher::new();
        for part in input.chunks(chunk) {
            hasher.update(part);
        }
        assert_eq!(
            hasher.finalize().to_string(),
            "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018\
             501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909",
            "chunk size {chunk}"
        );
    }
    assert_eq!(
        ContentHasher::default().finalize(),
        compute_content_hash(b"")
    );
}
