//! Systematic LT Fountain Code, Base45 framing, and offline QR SVG tests (ADR-0007).

// Rust guideline compliant 2026-12-11

use zetik_license::{
    DEFAULT_FOUNTAIN_K, FountainDecoder, FountainEncoder, FountainError, FountainPreset,
    FountainProgress, HIGH_LEGIBILITY_FOUNTAIN_K, HardwareFingerprint, HostSignals,
    LicenseVerifier, MAX_FOUNTAIN_FRAME_CHARS, MAX_FOUNTAIN_PAYLOAD_BYTES, MAX_FOUNTAIN_SLICES,
    NodeSeed, ZLIC_MAGIC, base45_decode, base45_encode, hardware_fingerprint_qr_svg, qr_svg,
};

use crate::support::{ISSUER_KEY_ID, license_key, signed_enterprise_zlic};

/// A deterministic ~5 KB stand-in for a signed `.zlic` (real tokens are ~5 KB).
fn zlic_like(len: usize) -> Vec<u8> {
    let mut bytes = ZLIC_MAGIC.to_vec();
    let mut state: u32 = 0x1234_5678;
    while bytes.len() < len {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        bytes.push(state.to_be_bytes()[1]);
    }
    bytes
}

/// Feeds frames in order until the decoder completes; returns the payload and frames used.
fn decode_all(frames: impl IntoIterator<Item = String>) -> (Vec<u8>, usize) {
    let mut decoder = FountainDecoder::new();
    for (used, frame) in frames.into_iter().enumerate() {
        match decoder.push_frame(&frame).expect("valid frame") {
            FountainProgress::Complete(payload) => return (payload, used + 1),
            FountainProgress::Pending { .. } => {}
        }
    }
    panic!("decoder never completed");
}

fn frames(encoder: &FountainEncoder, seqs: impl IntoIterator<Item = u32>) -> Vec<String> {
    seqs.into_iter()
        .map(|seq| encoder.frame(seq).expect("frame"))
        .collect()
}

#[test]
fn base45_matches_rfc_9285_examples() {
    assert_eq!(base45_encode(b"AB"), "BB8");
    assert_eq!(base45_encode(b"Hello!!"), "%69 VD92EX0");
    assert_eq!(base45_encode(b"base-45"), "UJCLQE7W581");
    assert_eq!(base45_decode("QED8WEX0").expect("decode"), b"ietf!");
}

#[test]
fn base45_rejects_invalid_text() {
    assert_eq!(base45_decode("GGW"), Err(FountainError::InvalidBase45));
    assert_eq!(base45_decode("A"), Err(FountainError::InvalidBase45));
    assert_eq!(base45_decode("ab8"), Err(FountainError::InvalidBase45));
}

#[test]
fn frame_has_the_specified_uppercase_alphanumeric_grammar() {
    let payload = b"123456789".to_vec();
    let encoder = FountainEncoder::new(&payload, 3).expect("encoder");
    // CRC-32/ISO-HDLC check value of "123456789".
    assert_eq!(encoder.session_crc32(), 0xCBF4_3926);
    let frame = encoder.frame(2).expect("frame");
    assert!(frame.starts_with("ZTKF1:CBF43926:2/3:9:"), "{frame}");
    let alphabet = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";
    assert!(frame.chars().all(|c| alphabet.contains(c)), "{frame}");
}

#[test]
fn systematic_frames_carry_raw_slices() {
    let payload = zlic_like(5_000);
    let encoder = FountainEncoder::new(&payload, 3).expect("encoder");
    let first = encoder.frame(1).expect("frame");
    let b45 = first.splitn(5, ':').nth(4).expect("payload field");
    let slice = base45_decode(b45).expect("base45");
    assert_eq!(slice.len(), encoder.slice_len());
    assert_eq!(slice, payload[..encoder.slice_len()]);
}

#[test]
fn repair_frames_are_deterministic() {
    let payload = zlic_like(5_000);
    let a = FountainEncoder::new(&payload, 3).expect("encoder");
    let b = FountainEncoder::new(&payload, 3).expect("encoder");
    assert_eq!(frames(&a, 4..40), frames(&b, 4..40));
}

#[test]
fn default_k3_loop_completes_in_exactly_k_frames() {
    assert_eq!(DEFAULT_FOUNTAIN_K, 3);
    let payload = zlic_like(5_000);
    let encoder = FountainEncoder::with_preset(&payload, FountainPreset::Default).expect("enc");
    assert_eq!(encoder.k(), 3);
    let (decoded, used) = decode_all(frames(&encoder, 1..=3));
    assert_eq!(decoded, payload);
    assert_eq!(used, 3);
}

#[test]
fn high_legibility_presets_k8_to_k10_round_trip() {
    assert_eq!(HIGH_LEGIBILITY_FOUNTAIN_K, 8);
    let payload = zlic_like(5_000);
    let preset =
        FountainEncoder::with_preset(&payload, FountainPreset::HighLegibility).expect("encoder");
    assert_eq!(preset.k(), 8);
    for k in 8..=10 {
        let encoder = FountainEncoder::new(&payload, k).expect("encoder");
        let (decoded, used) = decode_all(frames(&encoder, 1..=u32::try_from(k).expect("k")));
        assert_eq!(decoded, payload, "k = {k}");
        assert_eq!(used, k);
    }
}

#[test]
fn recovers_dropped_systematic_frames_through_xor_peeling() {
    let payload = zlic_like(5_000);
    for k in [2_usize, 3, 8, 9, 10] {
        let encoder = FountainEncoder::new(&payload, k).expect("encoder");
        let k32 = u32::try_from(k).expect("k");
        // Drop every odd systematic frame, then stream repair frames.
        let kept = (1..=k32).filter(|seq| seq % 2 == 0);
        let repair = (k32 + 1)..(k32 + 400);
        let (decoded, _) = decode_all(frames(&encoder, kept.chain(repair)));
        assert_eq!(decoded, payload, "k = {k}");
    }
}

#[test]
fn single_slice_sessions_decode_from_any_frame() {
    let payload = zlic_like(1_200);
    let encoder = FountainEncoder::new(&payload, 1).expect("encoder");
    for seq in [1_u32, 2, 7] {
        let (decoded, used) = decode_all(frames(&encoder, [seq]));
        assert_eq!(decoded, payload);
        assert_eq!(used, 1);
    }
}

#[test]
fn optically_transferred_zlic_verifies_against_the_issuing_key() {
    let zlic = signed_enterprise_zlic();
    let encoder = FountainEncoder::with_preset(&zlic, FountainPreset::Default).expect("enc");
    let (decoded, _) = decode_all(frames(&encoder, [5_u32, 2].into_iter().chain(3..400)));
    let verifier =
        LicenseVerifier::with_direct_license_key(ISSUER_KEY_ID, license_key().verifying_key())
            .expect("verifier");
    let license = verifier.verify(&decoded).expect("decoded .zlic verifies");
    assert_eq!(license.payload().license_id, "lic-0001");
}

#[test]
fn recovers_from_repair_frames_only() {
    let payload = zlic_like(5_000);
    let encoder = FountainEncoder::new(&payload, 3).expect("encoder");
    let (decoded, used) = decode_all(frames(&encoder, 4..400));
    assert_eq!(decoded, payload);
    assert!(used < 30, "used {used} repair frames");
}

#[test]
fn tolerates_duplicates_and_scrambled_order() {
    let payload = zlic_like(5_000);
    let encoder = FountainEncoder::new(&payload, 10).expect("encoder");
    let order = [14_u32, 3, 3, 9, 1, 14, 22, 7, 2, 10, 5, 9, 8, 4, 6, 1];
    let (decoded, _) = decode_all(frames(&encoder, order.into_iter().chain(11..400)));
    assert_eq!(decoded, payload);
}

#[test]
fn decoder_starts_a_new_session_after_completion() {
    let first = zlic_like(5_000);
    let second = zlic_like(4_000);
    let mut decoder = FountainDecoder::new();
    for payload in [&first, &second] {
        let encoder = FountainEncoder::new(payload, 3).expect("encoder");
        let mut out = None;
        for frame in frames(&encoder, 1..=3) {
            if let FountainProgress::Complete(bytes) = decoder.push_frame(&frame).expect("frame") {
                out = Some(bytes);
            }
        }
        assert_eq!(out.as_ref(), Some(payload));
    }
}

#[test]
fn pending_progress_reports_recovered_slices() {
    let payload = zlic_like(5_000);
    let encoder = FountainEncoder::new(&payload, 3).expect("encoder");
    let mut decoder = FountainDecoder::new();
    let progress = decoder
        .push_frame(&encoder.frame(2).expect("frame"))
        .expect("push");
    assert_eq!(progress, FountainProgress::Pending { recovered: 1, k: 3 });
    let session = decoder.session().expect("session");
    assert_eq!(session.session_crc32, encoder.session_crc32());
    assert_eq!(session.k, 3);
    assert_eq!(session.total_len, 5_000);
    decoder.reset();
    assert!(decoder.session().is_none());
}

#[test]
fn rejects_frames_from_another_session() {
    let a = FountainEncoder::new(&zlic_like(5_000), 3).expect("encoder");
    let b = FountainEncoder::new(&zlic_like(4_900), 3).expect("encoder");
    let mut decoder = FountainDecoder::new();
    decoder
        .push_frame(&a.frame(1).expect("frame"))
        .expect("push");
    assert_eq!(
        decoder.push_frame(&b.frame(2).expect("frame")),
        Err(FountainError::SessionMismatch)
    );
    // The rejected frame did not disturb the running session.
    let mut last = None;
    for frame in frames(&a, 2..=3) {
        last = Some(decoder.push_frame(&frame).expect("push"));
    }
    assert!(matches!(last, Some(FountainProgress::Complete(_))));
}

#[test]
fn rejects_malformed_frames() {
    let encoder = FountainEncoder::new(&zlic_like(5_000), 3).expect("encoder");
    let good = encoder.frame(1).expect("frame");
    let b45 = good.splitn(5, ':').nth(4).expect("payload");
    let cases = [
        String::new(),
        "ZTKF1".to_owned(),
        good.replacen("ZTKF1", "ZTKF2", 1),
        good.replacen(":1/3:", ":0/3:", 1),
        good.replacen(":1/3:", ":1/0:", 1),
        good.replacen(":1/3:", ":+1/3:", 1),
        good.replacen(&format!("{:08X}", encoder.session_crc32()), "cbf4392g", 1),
        good.replacen(":5000:", ":0:", 1),
        format!(
            "ZTKF1:{:08X}:1/3:5000:{}",
            encoder.session_crc32(),
            &b45[3..]
        ),
        format!(
            "ZTKF1:{:08X}:1/3:5000:{}a",
            encoder.session_crc32(),
            &b45[1..]
        ),
    ];
    for frame in cases {
        let mut decoder = FountainDecoder::new();
        let result = decoder.push_frame(&frame);
        assert!(
            matches!(
                result,
                Err(FountainError::MalformedFrame(_)
                    | FountainError::InvalidBase45
                    | FountainError::SliceCountOutOfRange { .. })
            ),
            "{frame:.40}: {result:?}"
        );
        assert!(decoder.session().is_none());
    }
}

#[test]
fn enforces_frame_payload_and_slice_caps_before_allocation() {
    let mut decoder = FountainDecoder::new();
    let huge = "A".repeat(MAX_FOUNTAIN_FRAME_CHARS + 1);
    assert_eq!(
        decoder.push_frame(&huge),
        Err(FountainError::FrameTooLarge {
            len: MAX_FOUNTAIN_FRAME_CHARS + 1,
            max: MAX_FOUNTAIN_FRAME_CHARS,
        })
    );
    let too_many = format!("ZTKF1:00000000:1/{}:9999:00", MAX_FOUNTAIN_SLICES + 1);
    assert_eq!(
        decoder.push_frame(&too_many),
        Err(FountainError::SliceCountOutOfRange {
            k: MAX_FOUNTAIN_SLICES + 1,
            max: MAX_FOUNTAIN_SLICES,
        })
    );
    let oversized = format!("ZTKF1:00000000:1/3:{}:00", MAX_FOUNTAIN_PAYLOAD_BYTES + 1);
    assert_eq!(
        decoder.push_frame(&oversized),
        Err(FountainError::PayloadTooLarge {
            len: MAX_FOUNTAIN_PAYLOAD_BYTES + 1,
            max: MAX_FOUNTAIN_PAYLOAD_BYTES,
        })
    );
}

#[test]
fn encoder_rejects_empty_oversized_and_unframeable_inputs() {
    assert_eq!(
        FountainEncoder::new(&[], 3).err(),
        Some(FountainError::EmptyPayload)
    );
    let big = vec![0_u8; MAX_FOUNTAIN_PAYLOAD_BYTES + 1];
    assert!(matches!(
        FountainEncoder::new(&big, 3),
        Err(FountainError::PayloadTooLarge { .. })
    ));
    assert!(matches!(
        FountainEncoder::new(b"x", 0),
        Err(FountainError::SliceCountOutOfRange { .. })
    ));
    // A 5 KB token in one slice cannot fit one QR code.
    assert!(matches!(
        FountainEncoder::new(&zlic_like(5_000), 1),
        Err(FountainError::FrameTooLarge { .. })
    ));
    assert!(
        FountainEncoder::new(b"x", 3)
            .expect("enc")
            .frame(0)
            .is_err()
    );
}

#[test]
fn integrity_failure_is_reported_and_resets_the_session() {
    // A forged repair frame with the right header but wrong bytes corrupts the slice;
    // the SHA-512 check must catch it before any `.zlic` is emitted.
    let payload = zlic_like(5_000);
    let encoder = FountainEncoder::new(&payload, 3).expect("encoder");
    let good = encoder.frame(1).expect("frame");
    let header_end = good.match_indices(':').nth(3).expect("4th colon").0 + 1;
    let mut slice = base45_decode(&good[header_end..]).expect("b45");
    slice[100] ^= 0x01;
    let forged = format!("{}{}", &good[..header_end], base45_encode(&slice));
    let mut decoder = FountainDecoder::new();
    decoder.push_frame(&forged).expect("push");
    decoder
        .push_frame(&encoder.frame(2).expect("frame"))
        .expect("push");
    assert_eq!(
        decoder.push_frame(&encoder.frame(3).expect("frame")),
        Err(FountainError::IntegrityMismatch)
    );
    assert!(decoder.session().is_none());
}

#[test]
fn renders_hardware_fingerprint_qr_svg_offline() {
    let signals = HostSignals::new(Some("machine-a"), Some("uuid-a"));
    let fingerprint = HardwareFingerprint::derive(&NodeSeed::from_bytes([7; 32]), &signals);
    let svg = hardware_fingerprint_qr_svg(&fingerprint).expect("svg");
    // 19 alphanumeric characters fit QR Version 1 (21 modules) plus a 4-module quiet zone.
    assert!(svg.starts_with("<svg"), "{svg:.60}");
    assert!(svg.contains(r#"viewBox="0 0 29 29""#), "{svg:.200}");
    assert!(svg.ends_with("</svg>"));
    assert!(!svg.contains("http://") || svg.contains(r#"xmlns="http://www.w3.org/2000/svg""#));
}

/// Side length in modules of the QR code drawn by an SVG from [`qr_svg`].
fn qr_modules(svg: &str) -> usize {
    let start = svg.find("viewBox=\"0 0 ").expect("viewBox") + "viewBox=\"0 0 ".len();
    let dim: usize = svg[start..]
        .split(' ')
        .next()
        .expect("dim")
        .parse()
        .expect("number");
    dim - 8
}

const fn qr_version(modules: usize) -> usize {
    (modules - 17) / 4
}

#[test]
fn renders_animated_fountain_frame_sequences_within_spec_qr_versions() {
    // A real signed Enterprise `.zlic` (Ed25519 + ML-DSA-87).
    let payload = signed_enterprise_zlic();
    let default = FountainEncoder::with_preset(&payload, FountainPreset::Default).expect("enc");
    let loop_svgs = default.qr_svg_loop(3).expect("svgs");
    assert_eq!(loop_svgs.len(), 3);
    for svg in &loop_svgs {
        let version = qr_version(qr_modules(svg));
        // ADR-0007 targets V30-L; the 64-byte SHA-512 trailer moves this 4,953-byte
        // fixture one version up. Tokens up to ~4.9 KB stay at V30-L.
        assert!(
            version <= 31,
            "default loop needs V{version} for {} B",
            payload.len()
        );
    }
    let legible =
        FountainEncoder::with_preset(&payload, FountainPreset::HighLegibility).expect("enc");
    let small =
        FountainEncoder::with_preset(&payload[..4_900], FountainPreset::Default).expect("enc");
    for svg in small.qr_svg_loop(3).expect("svgs") {
        assert!(
            qr_version(qr_modules(&svg)) <= 30,
            "4.9 KB loop exceeds V30"
        );
    }
    for svg in legible.qr_svg_loop(10).expect("svgs") {
        let version = qr_version(qr_modules(&svg));
        assert!(version <= 19, "high-legibility needs V{version}");
    }
    assert!(qr_svg(&"A".repeat(MAX_FOUNTAIN_FRAME_CHARS * 2)).is_err());
}
