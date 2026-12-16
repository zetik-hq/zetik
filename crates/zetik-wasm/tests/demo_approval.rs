//! Native integration tests for ephemeral 21 CFR Part 11 `Ed25519 + ML-DSA-65` demo approvals.

// Rust guideline compliant 2026-10-09

use std::error::Error;
use std::fmt::Write as _;

use zetik_crypto::compute_content_hash;
use zetik_wasm::{
    DemoApprovalRequest, DemoApprovalSeal, DemoApprovalVerification, DemoApprovalVerifyRequest,
    DemoSignatureMeaning, sign_demo_approval_inner, verify_demo_approval_inner,
};

const SAMPLE_REVISION_SHA512: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
const SAMPLE_SEED_HEX: &str = "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f40";

fn flip_one_bit_in_hex(
    hex: &str,
    byte_index: usize,
    bit_mask: u8,
) -> Result<String, Box<dyn Error>> {
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for i in (0..hex.len()).step_by(2) {
        bytes.push(u8::from_str_radix(&hex[i..i + 2], 16)?);
    }
    bytes[byte_index] ^= bit_mask;
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    Ok(out)
}

fn sign_sample(
    seed_hex: Option<&str>,
    meaning: DemoSignatureMeaning,
) -> Result<DemoApprovalSeal, Box<dyn Error>> {
    let request = DemoApprovalRequest {
        revision_sha512: SAMPLE_REVISION_SHA512.to_owned(),
        reviewer_id: "qa.lead@pharma.example".to_owned(),
        signature_meaning: meaning,
        regulatory_reason: "Verified GS1 DataMatrix UDI and allergen contrast at 300 DPI"
            .to_owned(),
        signed_at_iso: "2026-04-14T12:00:00Z".to_owned(),
        seed_hex: seed_hex.map(str::to_owned),
    };
    let req_json = serde_json::to_string(&request)?;
    let seal_json = sign_demo_approval_inner(&req_json)?;
    Ok(serde_json::from_str(&seal_json)?)
}

fn verify_seal(
    public_key_hex: &str,
    canonical_payload: &str,
    signature_hex: &str,
) -> Result<DemoApprovalVerification, Box<dyn Error>> {
    let verify_req = DemoApprovalVerifyRequest {
        public_key_hex: public_key_hex.to_owned(),
        canonical_payload: canonical_payload.to_owned(),
        signature_hex: signature_hex.to_owned(),
    };
    let req_json = serde_json::to_string(&verify_req)?;
    let out_json = verify_demo_approval_inner(&req_json)?;
    Ok(serde_json::from_str(&out_json)?)
}

#[test]
fn positive_round_trip_for_fresh_ephemeral_and_seeded_keys() -> Result<(), Box<dyn Error>> {
    let fresh_a = sign_sample(None, DemoSignatureMeaning::ApprovedForProduction)?;
    let fresh_b = sign_sample(None, DemoSignatureMeaning::ApprovedForProduction)?;
    assert_ne!(
        fresh_a.public_key_hex, fresh_b.public_key_hex,
        "fresh ephemeral keys must differ"
    );

    assert_eq!(fresh_a.suite, "Ed25519+ML-DSA-65");
    assert_eq!(fresh_a.domain, "zetik.v1.sig.template-approval");
    assert!(fresh_a.ephemeral_demo);
    assert!(fresh_a.payload.ephemeral_demo);
    assert_eq!(fresh_a.ed25519_sig_bytes, 64);
    assert_eq!(fresh_a.ml_dsa_65_sig_bytes, 3309);
    assert_eq!(fresh_a.composite_sig_bytes, 3374);
    assert_eq!(fresh_a.signature_hex.len(), 3374 * 2);
    assert_eq!(fresh_a.signed_message_digest.len(), 128);
    assert_eq!(
        fresh_a.signed_message_digest,
        compute_content_hash(fresh_a.canonical_payload.as_bytes()).to_string()
    );
    assert!(fresh_a.verification_status);

    let verdict = verify_seal(
        &fresh_a.public_key_hex,
        &fresh_a.canonical_payload,
        &fresh_a.signature_hex,
    )?;
    assert!(verdict.valid);
    assert!(verdict.ephemeral_demo);
    assert_eq!(verdict.suite.as_deref(), Some("Ed25519+ML-DSA-65"));
    assert_eq!(verdict.domain, "zetik.v1.sig.template-approval");
    assert!(verdict.reason.is_none());

    // Deterministic seeded signing produces identical keys and signatures.
    let seeded_1 = sign_sample(Some(SAMPLE_SEED_HEX), DemoSignatureMeaning::RejectedQa)?;
    let seeded_2 = sign_sample(Some(SAMPLE_SEED_HEX), DemoSignatureMeaning::RejectedQa)?;
    assert_eq!(seeded_1, seeded_2);
    assert!(
        verify_seal(
            &seeded_1.public_key_hex,
            &seeded_1.canonical_payload,
            &seeded_1.signature_hex,
        )?
        .valid
    );

    let retired = sign_sample(Some(SAMPLE_SEED_HEX), DemoSignatureMeaning::RetiredObsolete)?;
    assert!(
        verify_seal(
            &retired.public_key_hex,
            &retired.canonical_payload,
            &retired.signature_hex,
        )?
        .valid
    );
    Ok(())
}

#[test]
fn rejects_one_bit_tamper_on_classical_ed25519_component() -> Result<(), Box<dyn Error>> {
    let seal = sign_sample(
        Some(SAMPLE_SEED_HEX),
        DemoSignatureMeaning::ApprovedForProduction,
    )?;
    // Composite signature wire layout: [suite_id: 1B] || [ed25519_sig: 64B] || [ml_dsa_65_sig: 3309B]
    let tampered_sig = flip_one_bit_in_hex(&seal.signature_hex, 1, 0x01)?;

    let verdict = verify_seal(&seal.public_key_hex, &seal.canonical_payload, &tampered_sig)?;
    assert!(
        !verdict.valid,
        "1-bit tamper in Ed25519 component must fail verification"
    );
    assert!(verdict.reason.is_some());
    Ok(())
}

#[test]
fn rejects_one_bit_tamper_on_post_quantum_ml_dsa_65_component() -> Result<(), Box<dyn Error>> {
    let seal = sign_sample(
        Some(SAMPLE_SEED_HEX),
        DemoSignatureMeaning::ApprovedForProduction,
    )?;
    // Byte 65 is the first byte of the ML-DSA-65 signature component (1 + 64).
    let tampered_sig = flip_one_bit_in_hex(&seal.signature_hex, 65, 0x01)?;

    let verdict = verify_seal(&seal.public_key_hex, &seal.canonical_payload, &tampered_sig)?;
    assert!(
        !verdict.valid,
        "1-bit tamper in ML-DSA-65 component must fail verification"
    );
    assert!(verdict.reason.is_some());
    Ok(())
}

#[test]
fn rejects_tamper_on_signed_revision_hash_and_ephemeral_flag() -> Result<(), Box<dyn Error>> {
    let seal = sign_sample(
        Some(SAMPLE_SEED_HEX),
        DemoSignatureMeaning::ApprovedForProduction,
    )?;

    // Flip the first hex digit of revision_sha512 ('a' -> 'b', 1-bit change in nibble 0x0a ^ 0x01 = 0x0b).
    let tampered_hash = format!("b{}", &SAMPLE_REVISION_SHA512[1..]);
    let tampered_payload =
        seal.canonical_payload
            .replacen(SAMPLE_REVISION_SHA512, &tampered_hash, 1);
    assert_ne!(tampered_payload, seal.canonical_payload);

    let verdict = verify_seal(&seal.public_key_hex, &tampered_payload, &seal.signature_hex)?;
    assert!(
        !verdict.valid,
        "1-bit tamper in signed revision SHA-512 hash must fail verification"
    );

    // Flipping ephemeral_demo from true to false must also fail verification.
    let non_demo_payload =
        seal.canonical_payload
            .replacen("\"ephemeral_demo\":true", "\"ephemeral_demo\":false", 1);
    let non_demo_verdict =
        verify_seal(&seal.public_key_hex, &non_demo_payload, &seal.signature_hex)?;
    assert!(!non_demo_verdict.valid);
    assert!(!non_demo_verdict.ephemeral_demo);
    Ok(())
}

#[test]
fn request_debug_redacts_optional_seed() {
    let request = DemoApprovalRequest {
        revision_sha512: SAMPLE_REVISION_SHA512.to_owned(),
        reviewer_id: "qa.lead@pharma.example".to_owned(),
        signature_meaning: DemoSignatureMeaning::ApprovedForProduction,
        regulatory_reason: "Audit check".to_owned(),
        signed_at_iso: "2026-04-14T12:00:00Z".to_owned(),
        seed_hex: Some(SAMPLE_SEED_HEX.to_owned()),
    };
    let debug_output = format!("{request:?}");
    assert!(
        !debug_output.contains(SAMPLE_SEED_HEX),
        "seed_hex must never appear in Debug output"
    );
    assert!(debug_output.contains("[REDACTED]"));
}
