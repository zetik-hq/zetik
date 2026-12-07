//! Minimal ISO ICC v2.4 sRGB profile builder for `PDF/A-2b` `OutputIntent`.

// Rust guideline compliant 2026-10-09

/// ICC v2.4 header length in bytes (ICC.1:2001-04 Section 6.1).
const ICC_HEADER_LEN: usize = 128;

/// Standard D50 illuminant XYZ tristimulus values in `s15Fixed16Number` format.
///
/// Exact ICC PCS white point: `X = 0.9642`, `Y = 1.0000`, `Z = 0.8249`.
const D50_WHITE_XYZ: [u32; 3] = [0x0000_F6D6, 0x0001_0000, 0x0000_D32D];

/// D50-adapted sRGB red primary XYZ tristimulus values in `s15Fixed16Number` format.
const SRGB_RED_XYZ: [u32; 3] = [0x0000_6FA2, 0x0000_38F5, 0x0000_0390];

/// D50-adapted sRGB green primary XYZ tristimulus values in `s15Fixed16Number` format.
const SRGB_GREEN_XYZ: [u32; 3] = [0x0000_6299, 0x0000_B785, 0x0000_18DA];

/// D50-adapted sRGB blue primary XYZ tristimulus values in `s15Fixed16Number` format.
const SRGB_BLUE_XYZ: [u32; 3] = [0x0000_24A0, 0x0000_0F84, 0x0000_B6CF];

/// Approximate sRGB transfer gamma (`2.2`) encoded as `u8Fixed8Number` (`2 * 256 + 51 = 0x0233`).
const SRGB_GAMMA_U8FIXED8: u16 = 0x0233;

/// Builds a deterministic, ICC.1:2001-04 (v2.4) conformant sRGB ICC profile.
///
/// Contains the required display-profile tags (`desc`, `cprt`, `wtpt`, `rXYZ`,
/// `gXYZ`, `bXYZ`, `rTRC`, `gTRC`, `bTRC`) with 4-byte-aligned tag payloads.
pub(crate) fn build_srgb_icc_profile() -> Vec<u8> {
    let desc_payload = build_desc_tag(b"sRGB IEC61966-2.1\0");
    let cprt_payload = build_text_tag(b"Public Domain\0");
    let wtpt_payload = build_xyz_tag(D50_WHITE_XYZ);
    let rxyz_payload = build_xyz_tag(SRGB_RED_XYZ);
    let gxyz_payload = build_xyz_tag(SRGB_GREEN_XYZ);
    let bxyz_payload = build_xyz_tag(SRGB_BLUE_XYZ);
    let trc_payload = build_gamma_curve_tag(SRGB_GAMMA_U8FIXED8);

    // 9 required tags; rTRC/gTRC/bTRC share the identical curve payload.
    let tag_count: u32 = 9;
    let tag_table_len = 4 + (tag_count as usize) * 12;
    let mut cursor = ICC_HEADER_LEN + tag_table_len;

    let (desc_off, desc_len) = alloc_tag(&mut cursor, desc_payload.len());
    let (cprt_off, cprt_len) = alloc_tag(&mut cursor, cprt_payload.len());
    let (wtpt_off, wtpt_len) = alloc_tag(&mut cursor, wtpt_payload.len());
    let (rxyz_off, rxyz_len) = alloc_tag(&mut cursor, rxyz_payload.len());
    let (gxyz_off, gxyz_len) = alloc_tag(&mut cursor, gxyz_payload.len());
    let (bxyz_off, bxyz_len) = alloc_tag(&mut cursor, bxyz_payload.len());
    let (trc_off, trc_len) = alloc_tag(&mut cursor, trc_payload.len());

    let total_size = u32::try_from(cursor).unwrap_or(u32::MAX);
    let mut buf = Vec::with_capacity(cursor);

    // 128-byte ICC v2.4 header.
    let mut header = [0u8; ICC_HEADER_LEN];
    header[0..4].copy_from_slice(&total_size.to_be_bytes());
    // Profile version 2.4.0.
    header[8..12].copy_from_slice(&[0x02, 0x40, 0x00, 0x00]);
    // Display device class ("mntr"), RGB color space, XYZ PCS.
    header[12..16].copy_from_slice(b"mntr");
    header[16..20].copy_from_slice(b"RGB ");
    header[20..24].copy_from_slice(b"XYZ ");
    // Deterministic creation timestamp: 2026-01-01 00:00:00 UTC.
    header[24..26].copy_from_slice(&2026u16.to_be_bytes());
    header[26..28].copy_from_slice(&1u16.to_be_bytes());
    header[28..30].copy_from_slice(&1u16.to_be_bytes());
    // Profile file signature "acsp".
    header[36..40].copy_from_slice(b"acsp");
    // PCS illuminant (D50).
    header[68..72].copy_from_slice(&D50_WHITE_XYZ[0].to_be_bytes());
    header[72..76].copy_from_slice(&D50_WHITE_XYZ[1].to_be_bytes());
    header[76..80].copy_from_slice(&D50_WHITE_XYZ[2].to_be_bytes());
    // Creator signature.
    header[80..84].copy_from_slice(b"ZTK ");

    buf.extend_from_slice(&header);

    // Tag table.
    buf.extend_from_slice(&tag_count.to_be_bytes());
    let entries: [(&[u8; 4], u32, u32); 9] = [
        (b"desc", desc_off, desc_len),
        (b"cprt", cprt_off, cprt_len),
        (b"wtpt", wtpt_off, wtpt_len),
        (b"rXYZ", rxyz_off, rxyz_len),
        (b"gXYZ", gxyz_off, gxyz_len),
        (b"bXYZ", bxyz_off, bxyz_len),
        (b"rTRC", trc_off, trc_len),
        (b"gTRC", trc_off, trc_len),
        (b"bTRC", trc_off, trc_len),
    ];
    for (sig, off, len) in entries {
        buf.extend_from_slice(sig);
        buf.extend_from_slice(&off.to_be_bytes());
        buf.extend_from_slice(&len.to_be_bytes());
    }

    // Tag payloads with 4-byte padding.
    for payload in [
        &desc_payload,
        &cprt_payload,
        &wtpt_payload,
        &rxyz_payload,
        &gxyz_payload,
        &bxyz_payload,
        &trc_payload,
    ] {
        buf.extend_from_slice(payload);
        while buf.len() % 4 != 0 {
            buf.push(0);
        }
    }

    buf
}

fn alloc_tag(cursor: &mut usize, payload_len: usize) -> (u32, u32) {
    let offset = u32::try_from(*cursor).unwrap_or(u32::MAX);
    let len = u32::try_from(payload_len).unwrap_or(u32::MAX);
    let padded = (payload_len + 3) & !3;
    *cursor += padded;
    (offset, len)
}

fn build_desc_tag(ascii_nul: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + ascii_nul.len() + 78);
    out.extend_from_slice(b"desc");
    out.extend_from_slice(&0u32.to_be_bytes());
    let count = u32::try_from(ascii_nul.len()).unwrap_or(0);
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(ascii_nul);
    // Unicode language code (4), unicode count (4), ScriptCode code (2), count (1), 67-byte Mac string.
    out.extend_from_slice(&[0u8; 78]);
    out
}

fn build_text_tag(ascii_nul: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + ascii_nul.len());
    out.extend_from_slice(b"text");
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(ascii_nul);
    out
}

fn build_xyz_tag(xyz: [u32; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20);
    out.extend_from_slice(b"XYZ ");
    out.extend_from_slice(&0u32.to_be_bytes());
    for component in xyz {
        out.extend_from_slice(&component.to_be_bytes());
    }
    out
}

fn build_gamma_curve_tag(gamma_u8fixed8: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(14);
    out.extend_from_slice(b"curv");
    out.extend_from_slice(&0u32.to_be_bytes());
    out.extend_from_slice(&1u32.to_be_bytes());
    out.extend_from_slice(&gamma_u8fixed8.to_be_bytes());
    out
}
