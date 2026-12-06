//! Integration tests for chained `SHA-512` audit ledger links (`print_ledger`).

#![expect(
    clippy::expect_used,
    reason = "integration tests assert fallible results with expect"
)]

// Rust guideline compliant 2026-10-09

use zetik_crypto::{
    AuditChainEntry, AuditHash, CryptoError, compute_audit_entry_hash, verify_audit_chain,
};

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = {
    assert_send_sync::<AuditHash>();
    assert_send_sync::<AuditChainEntry<'static>>();
};

#[test]
fn matches_independent_sha512_reference_vector() {
    let hash = compute_audit_entry_hash(1, &AuditHash::GENESIS, b"LABEL_PRINTED:job-001");
    assert_eq!(
        hash.to_string(),
        "eeae964002be1d097dda3bcd072b81774accb16b2103a09c93b1d03dfaa2bd5d5\
         1e4ea3db59081859bd18b1ab24908ad6b26e5b1f520f5647b6f88d838df9f8b"
    );
}

#[test]
fn verifies_valid_multi_entry_chain_and_rejects_tampering() {
    let p1 = b"LABEL_PRINTED:job-1";
    let h1 = compute_audit_entry_hash(1, &AuditHash::GENESIS, p1);
    let p2 = b"FAILOVER_TRIGGERED:printer-02";
    let h2 = compute_audit_entry_hash(2, &h1, p2);
    let p3 = b"LABEL_PRINTED:job-2";
    let h3 = compute_audit_entry_hash(3, &h2, p3);

    let chain = [
        AuditChainEntry {
            seq_no: 1,
            prev_hash: AuditHash::GENESIS,
            payload: p1,
            entry_hash: h1,
        },
        AuditChainEntry {
            seq_no: 2,
            prev_hash: h1,
            payload: p2,
            entry_hash: h2,
        },
        AuditChainEntry {
            seq_no: 3,
            prev_hash: h2,
            payload: p3,
            entry_hash: h3,
        },
    ];

    verify_audit_chain(&AuditHash::GENESIS, 1, &chain).expect("valid audit chain must verify");

    // 1-bit flip in payload at entry 2
    let mut bad_payload = chain;
    bad_payload[1].payload = b"FAILOVER_TRIGGERED:printer-03";
    assert_eq!(
        verify_audit_chain(&AuditHash::GENESIS, 1, &bad_payload),
        Err(CryptoError::AuditChainBroken { seq_no: 2 })
    );

    // Non-monotonic / skipped seq_no
    let mut bad_seq = chain;
    bad_seq[2].seq_no = 4;
    assert_eq!(
        verify_audit_chain(&AuditHash::GENESIS, 1, &bad_seq),
        Err(CryptoError::AuditChainBroken { seq_no: 4 })
    );

    // Broken prev_hash link
    let mut bad_prev = chain;
    bad_prev[2].prev_hash = AuditHash::GENESIS;
    assert_eq!(
        verify_audit_chain(&AuditHash::GENESIS, 1, &bad_prev),
        Err(CryptoError::AuditChainBroken { seq_no: 3 })
    );

    // 1-bit flip in entry_hash
    let mut bad_hash_bytes = *h3.as_bytes();
    bad_hash_bytes[63] ^= 0x01;
    let mut bad_hash = chain;
    bad_hash[2].entry_hash = AuditHash::from_bytes(bad_hash_bytes);
    assert_eq!(
        verify_audit_chain(&AuditHash::GENESIS, 1, &bad_hash),
        Err(CryptoError::AuditChainBroken { seq_no: 3 })
    );
}
