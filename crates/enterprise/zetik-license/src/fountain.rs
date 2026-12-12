//! Optical `.zlic` activation: systematic LT Fountain Code with Base45 QR framing (ADR-0007).
//!
//! The encoder splits `payload || SHA-512(payload)` into `k` equal slices (the last one
//! zero-padded). Frames `seq = 1..=k` carry the raw slices; frames `seq > k` carry the XOR
//! of slices chosen by `xoshiro256**` seeded with `session_crc32 || seq`. Each frame is one
//! uppercase alphanumeric QR string:
//!
//! `ZTKF1:<session_crc32 as 8 uppercase hex>:<seq>/<k>:<total_len>:<base45 slice>`
//!
//! `session_crc32` is the CRC-32/ISO-HDLC of the payload and `total_len` its byte length.
//! The decoder peels XOR equations until every slice is known, then emits the payload only
//! if both its `SHA-512` digest and its CRC-32 match.

// Rust guideline compliant 2026-12-11

use std::fmt::Write as _;

use qrcodegen::{QrCode, QrCodeEcc};
use zetik_crypto::{CONTENT_HASH_LEN, compute_content_hash};

use crate::fingerprint::HardwareFingerprint;
use crate::zlic::MAX_ZLIC_BYTES;

/// Prefix (format tag and version) of every Fountain Code Frame.
pub const FOUNTAIN_FRAME_PREFIX: &str = "ZTKF1";

/// Largest accepted frame, in characters: the alphanumeric capacity of QR Version 40-L.
pub const MAX_FOUNTAIN_FRAME_CHARS: usize = 4_296;

/// Largest payload a session can carry, in bytes (the `.zlic` cap).
pub const MAX_FOUNTAIN_PAYLOAD_BYTES: usize = MAX_ZLIC_BYTES;

/// Largest accepted slice count `k` per session.
pub const MAX_FOUNTAIN_SLICES: usize = 64;

/// Largest number of unresolved repair frames a session keeps; extra ones are dropped.
pub const MAX_PENDING_REPAIR_FRAMES: usize = 256;

/// Slice count of the default 3-QR, 1-second loop.
///
/// A `.zlic` up to ~4.9 KB fits QR Version 30-L at this `k`.
pub const DEFAULT_FOUNTAIN_K: usize = 3;

/// Slice count of the High-Legibility preset (QR Version 17-19 for a ~5 KB `.zlic`).
pub const HIGH_LEGIBILITY_FOUNTAIN_K: usize = 8;

const BASE45_ALPHABET: &[u8; 45] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

/// Errors returned by the Fountain Code encoder, decoder, and QR helpers.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FountainError {
    /// The frame exceeds [`MAX_FOUNTAIN_FRAME_CHARS`]; nothing was parsed.
    #[error("fountain frame too large: {len} characters exceeds the {max}-character cap")]
    FrameTooLarge {
        /// Length of the frame, in characters.
        len: usize,
        /// The applicable cap.
        max: usize,
    },
    /// The payload exceeds [`MAX_FOUNTAIN_PAYLOAD_BYTES`].
    #[error("fountain payload too large: {len} bytes exceeds the {max}-byte cap")]
    PayloadTooLarge {
        /// Declared or actual payload length, in bytes.
        len: usize,
        /// The applicable cap.
        max: usize,
    },
    /// `k` is zero or exceeds [`MAX_FOUNTAIN_SLICES`].
    #[error("fountain slice count {k} is outside 1..={max}")]
    SliceCountOutOfRange {
        /// The rejected slice count.
        k: usize,
        /// The applicable cap.
        max: usize,
    },
    /// The payload to encode is empty.
    #[error("fountain payload is empty")]
    EmptyPayload,
    /// The frame does not follow the `ZTKF1` grammar.
    #[error("malformed fountain frame: {0}")]
    MalformedFrame(&'static str),
    /// The text is not valid RFC 9285 Base45.
    #[error("invalid Base45 text")]
    InvalidBase45,
    /// The frame belongs to another session than the one in progress.
    #[error("fountain frame belongs to another session")]
    SessionMismatch,
    /// The reassembled payload failed its `SHA-512` or CRC-32 check; the session was reset.
    #[error("reassembled payload failed its integrity check")]
    IntegrityMismatch,
    /// The text does not fit any QR code version.
    #[error("text exceeds QR code capacity")]
    QrCapacityExceeded,
}

/// Slice-count presets for optical activation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FountainPreset {
    /// [`DEFAULT_FOUNTAIN_K`] slices: 3-QR, 1-second loop for crisp displays.
    Default,
    /// [`HIGH_LEGIBILITY_FOUNTAIN_K`] slices: smaller QR codes for shop-floor scanners.
    HighLegibility,
}

impl FountainPreset {
    /// Slice count `k` of this preset.
    #[must_use]
    pub const fn k(self) -> usize {
        match self {
            Self::Default => DEFAULT_FOUNTAIN_K,
            Self::HighLegibility => HIGH_LEGIBILITY_FOUNTAIN_K,
        }
    }
}

/// Session parameters shared by every frame of one transfer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FountainSession {
    /// CRC-32/ISO-HDLC of the payload.
    pub session_crc32: u32,
    /// Number of source slices.
    pub k: usize,
    /// Payload length, in bytes.
    pub total_len: usize,
}

impl FountainSession {
    fn new(session_crc32: u32, k: usize, total_len: usize) -> Result<Self, FountainError> {
        if k == 0 || k > MAX_FOUNTAIN_SLICES {
            return Err(FountainError::SliceCountOutOfRange {
                k,
                max: MAX_FOUNTAIN_SLICES,
            });
        }
        if total_len > MAX_FOUNTAIN_PAYLOAD_BYTES {
            return Err(FountainError::PayloadTooLarge {
                len: total_len,
                max: MAX_FOUNTAIN_PAYLOAD_BYTES,
            });
        }
        Ok(Self {
            session_crc32,
            k,
            total_len,
        })
    }

    /// Slice length, in bytes: `ceil((total_len + 64) / k)`.
    #[must_use]
    pub const fn slice_len(&self) -> usize {
        (self.total_len + CONTENT_HASH_LEN).div_ceil(self.k)
    }

    fn header(&self, seq: u32) -> String {
        format!(
            "{FOUNTAIN_FRAME_PREFIX}:{:08X}:{seq}/{}:{}:",
            self.session_crc32, self.k, self.total_len
        )
    }

    /// Source slice indices combined by XOR into frame `seq` (1-based).
    fn indices(&self, seq: u32) -> Vec<usize> {
        let k = self.k;
        let seq_index = usize::try_from(seq).unwrap_or(usize::MAX);
        if (1..=k).contains(&seq_index) {
            return vec![seq_index - 1];
        }
        let mut rng = Xoshiro256::seeded((u64::from(self.session_crc32) << 32) | u64::from(seq));
        let degree = soliton_degree(&mut rng, k);
        let mut pool: Vec<usize> = (0..k).collect();
        for i in 0..degree {
            let j = i + rng.below(k - i);
            pool.swap(i, j);
        }
        pool.truncate(degree);
        pool
    }
}

/// Encodes one payload into an endless stream of Fountain Code Frames.
#[derive(Debug, Clone)]
pub struct FountainEncoder {
    session: FountainSession,
    slices: Vec<Vec<u8>>,
}

impl FountainEncoder {
    /// Splits `payload` into `k` slices.
    ///
    /// # Errors
    ///
    /// [`FountainError::EmptyPayload`], [`FountainError::PayloadTooLarge`],
    /// [`FountainError::SliceCountOutOfRange`], or [`FountainError::FrameTooLarge`] when
    /// one frame would exceed [`MAX_FOUNTAIN_FRAME_CHARS`] (raise `k`).
    pub fn new(payload: &[u8], k: usize) -> Result<Self, FountainError> {
        if payload.is_empty() {
            return Err(FountainError::EmptyPayload);
        }
        let session = FountainSession::new(crc32(payload), k, payload.len())?;
        let longest = session.header(u32::MAX).len() + base45_len(session.slice_len());
        if longest > MAX_FOUNTAIN_FRAME_CHARS {
            return Err(FountainError::FrameTooLarge {
                len: longest,
                max: MAX_FOUNTAIN_FRAME_CHARS,
            });
        }
        let mut block = payload.to_vec();
        block.extend_from_slice(compute_content_hash(payload).as_bytes());
        block.resize(session.slice_len() * k, 0);
        let slices = block
            .chunks(session.slice_len())
            .map(<[u8]>::to_vec)
            .collect();
        Ok(Self { session, slices })
    }

    /// Splits `payload` with the slice count of `preset`.
    ///
    /// # Errors
    ///
    /// Same as [`FountainEncoder::new`].
    pub fn with_preset(payload: &[u8], preset: FountainPreset) -> Result<Self, FountainError> {
        Self::new(payload, preset.k())
    }

    /// Slice count `k`.
    #[must_use]
    pub const fn k(&self) -> usize {
        self.session.k
    }

    /// CRC-32/ISO-HDLC of the payload, the session identifier.
    #[must_use]
    pub const fn session_crc32(&self) -> u32 {
        self.session.session_crc32
    }

    /// Slice length, in bytes.
    #[must_use]
    pub const fn slice_len(&self) -> usize {
        self.session.slice_len()
    }

    /// Renders frame `seq` (1-based; `seq <= k` is systematic, `seq > k` is repair).
    ///
    /// # Errors
    ///
    /// [`FountainError::MalformedFrame`] when `seq` is zero.
    pub fn frame(&self, seq: u32) -> Result<String, FountainError> {
        if seq == 0 {
            return Err(FountainError::MalformedFrame("seq must be at least 1"));
        }
        let mut data = vec![0_u8; self.slice_len()];
        for index in self.session.indices(seq) {
            if let Some(slice) = self.slices.get(index) {
                xor_into(&mut data, slice);
            }
        }
        Ok(self.session.header(seq) + &base45_encode(&data))
    }

    /// Renders frames `1..=frame_count` as QR SVG documents, the animated loop to display.
    ///
    /// # Errors
    ///
    /// [`FountainError::QrCapacityExceeded`] if a frame does not fit a QR code.
    pub fn qr_svg_loop(&self, frame_count: u32) -> Result<Vec<String>, FountainError> {
        (1..=frame_count)
            .map(|seq| qr_svg(&self.frame(seq)?))
            .collect()
    }
}

/// Progress reported after each accepted frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FountainProgress {
    /// More frames are needed.
    Pending {
        /// Source slices recovered so far.
        recovered: usize,
        /// Total source slices.
        k: usize,
    },
    /// The payload is complete and passed its `SHA-512` check; the decoder is idle again.
    Complete(Vec<u8>),
}

#[derive(Debug, Clone)]
struct Equation {
    seq: u32,
    indices: Vec<usize>,
    data: Vec<u8>,
}

#[derive(Debug, Clone)]
struct DecodeState {
    session: FountainSession,
    slices: Vec<Option<Vec<u8>>>,
    recovered: usize,
    pending: Vec<Equation>,
}

impl DecodeState {
    /// Folds known slices into `eq`; solves it when one unknown remains.
    /// Returns `true` when the equation is used up (solved or redundant).
    fn reduce(&mut self, eq: &mut Equation) -> bool {
        let slices = &self.slices;
        eq.indices.retain(|&index| match slices.get(index) {
            Some(Some(known)) => {
                xor_into(&mut eq.data, known);
                false
            }
            _ => true,
        });
        match eq.indices.as_slice() {
            [] => true,
            [index] => {
                if let Some(slot @ None) = self.slices.get_mut(*index) {
                    *slot = Some(std::mem::take(&mut eq.data));
                    self.recovered += 1;
                }
                true
            }
            _ => false,
        }
    }

    fn peel(&mut self) {
        let mut progressed = true;
        while progressed {
            progressed = false;
            let mut pending = std::mem::take(&mut self.pending);
            pending.retain_mut(|eq| {
                let used = self.reduce(eq);
                progressed |= used;
                !used
            });
            self.pending = pending;
        }
    }

    fn assemble(&self) -> Result<Vec<u8>, FountainError> {
        let mut block: Vec<u8> = self.slices.iter().flatten().flatten().copied().collect();
        let total = self.session.total_len;
        block.truncate(total + CONTENT_HASH_LEN);
        let (payload, digest) = block.split_at(total.min(block.len()));
        if digest != compute_content_hash(payload).as_bytes()
            || crc32(payload) != self.session.session_crc32
        {
            return Err(FountainError::IntegrityMismatch);
        }
        block.truncate(total);
        Ok(block)
    }
}

/// Reassembles a payload from Fountain Code Frames in any order, with drops and duplicates.
///
/// One decoder runs one session at a time: the first valid frame fixes the session, and
/// frames of another session are refused until it completes or [`FountainDecoder::reset`].
#[derive(Debug, Clone, Default)]
pub struct FountainDecoder {
    state: Option<DecodeState>,
}

impl FountainDecoder {
    /// Creates an idle decoder.
    #[must_use]
    pub const fn new() -> Self {
        Self { state: None }
    }

    /// Parameters of the session in progress, if any.
    #[must_use]
    pub fn session(&self) -> Option<FountainSession> {
        self.state.as_ref().map(|state| state.session)
    }

    /// Drops the session in progress.
    pub fn reset(&mut self) {
        self.state = None;
    }

    /// Accepts one scanned frame.
    ///
    /// Caps are checked before any allocation. A rejected frame leaves the session in
    /// progress untouched, except an integrity failure, which resets it.
    ///
    /// # Errors
    ///
    /// [`FountainError::FrameTooLarge`], [`FountainError::MalformedFrame`],
    /// [`FountainError::SliceCountOutOfRange`], [`FountainError::PayloadTooLarge`],
    /// [`FountainError::InvalidBase45`], [`FountainError::SessionMismatch`], or
    /// [`FountainError::IntegrityMismatch`].
    pub fn push_frame(&mut self, frame: &str) -> Result<FountainProgress, FountainError> {
        let (session, seq, data) = parse_frame(frame)?;
        if self
            .state
            .as_ref()
            .is_some_and(|state| state.session != session)
        {
            return Err(FountainError::SessionMismatch);
        }
        let state = self.state.get_or_insert_with(|| DecodeState {
            session,
            slices: vec![None; session.k],
            recovered: 0,
            pending: Vec::new(),
        });
        let mut eq = Equation {
            seq,
            indices: session.indices(seq),
            data,
        };
        if state.reduce(&mut eq) {
            state.peel();
        } else if state.pending.len() < MAX_PENDING_REPAIR_FRAMES
            && !state.pending.iter().any(|pending| pending.seq == seq)
        {
            state.pending.push(eq);
        }
        if state.recovered < session.k {
            return Ok(FountainProgress::Pending {
                recovered: state.recovered,
                k: session.k,
            });
        }
        let result = state.assemble();
        self.state = None;
        result.map(FountainProgress::Complete)
    }
}

fn parse_frame(frame: &str) -> Result<(FountainSession, u32, Vec<u8>), FountainError> {
    if frame.len() > MAX_FOUNTAIN_FRAME_CHARS {
        return Err(FountainError::FrameTooLarge {
            len: frame.len(),
            max: MAX_FOUNTAIN_FRAME_CHARS,
        });
    }
    let mut fields = frame.splitn(5, ':');
    let mut field = || {
        fields
            .next()
            .ok_or(FountainError::MalformedFrame("missing field"))
    };
    if field()? != FOUNTAIN_FRAME_PREFIX {
        return Err(FountainError::MalformedFrame("unknown prefix"));
    }
    let crc_text = field()?;
    if crc_text.len() != 8
        || !crc_text
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
    {
        return Err(FountainError::MalformedFrame(
            "session id must be 8 uppercase hex digits",
        ));
    }
    let session_crc32 = u32::from_str_radix(crc_text, 16)
        .map_err(|_| FountainError::MalformedFrame("session id must be 8 uppercase hex digits"))?;
    let (seq_text, k_text) = field()?
        .split_once('/')
        .ok_or(FountainError::MalformedFrame("missing seq/k"))?;
    let seq: u32 = parse_decimal(seq_text)?;
    let k: usize = parse_decimal(k_text)?;
    let total_len: usize = parse_decimal(field()?)?;
    let b45 = field()?;
    if seq == 0 {
        return Err(FountainError::MalformedFrame("seq must be at least 1"));
    }
    let session = FountainSession::new(session_crc32, k, total_len)?;
    if total_len == 0 {
        return Err(FountainError::MalformedFrame(
            "total length must be at least 1",
        ));
    }
    if b45.len() != base45_len(session.slice_len()) {
        return Err(FountainError::MalformedFrame(
            "slice length does not match the header",
        ));
    }
    Ok((session, seq, base45_decode(b45)?))
}

fn parse_decimal<T: std::str::FromStr>(text: &str) -> Result<T, FountainError> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return Err(FountainError::MalformedFrame("expected a decimal number"));
    }
    text.parse()
        .map_err(|_| FountainError::MalformedFrame("number out of range"))
}

/// Length of the Base45 encoding of `byte_len` bytes.
const fn base45_len(byte_len: usize) -> usize {
    byte_len / 2 * 3 + byte_len % 2 * 2
}

/// Encodes bytes as RFC 9285 Base45.
#[must_use]
pub fn base45_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(base45_len(data.len()));
    for chunk in data.chunks(2) {
        let (mut value, digits) = match *chunk {
            [hi, lo] => (usize::from(hi) << 8 | usize::from(lo), 3),
            [single] => (usize::from(single), 2),
            _ => (0, 0),
        };
        for _ in 0..digits {
            out.extend(BASE45_ALPHABET.get(value % 45).map(|&b| char::from(b)));
            value /= 45;
        }
    }
    out
}

/// Decodes RFC 9285 Base45 text.
///
/// # Errors
///
/// [`FountainError::InvalidBase45`] on a character outside the alphabet, a dangling
/// single character, or a group whose value overflows its byte width.
pub fn base45_decode(text: &str) -> Result<Vec<u8>, FountainError> {
    let bytes = text.as_bytes();
    if bytes.len() % 3 == 1 {
        return Err(FountainError::InvalidBase45);
    }
    let mut out = Vec::with_capacity(bytes.len() / 3 * 2 + 1);
    for chunk in bytes.chunks(3) {
        let mut value = 0_usize;
        for &c in chunk.iter().rev() {
            let digit = BASE45_ALPHABET
                .iter()
                .position(|&a| a == c)
                .ok_or(FountainError::InvalidBase45)?;
            value = value * 45 + digit;
        }
        if chunk.len() == 3 {
            let pair = u16::try_from(value).map_err(|_| FountainError::InvalidBase45)?;
            out.extend_from_slice(&pair.to_be_bytes());
        } else {
            out.push(u8::try_from(value).map_err(|_| FountainError::InvalidBase45)?);
        }
    }
    Ok(out)
}

/// Renders `text` as an offline QR code SVG.
///
/// Uses error correction L (boosted when room allows), a 4-module quiet zone, and one
/// `viewBox` unit per module.
///
/// # Errors
///
/// [`FountainError::QrCapacityExceeded`] if `text` fits no QR version.
pub fn qr_svg(text: &str) -> Result<String, FountainError> {
    let qr =
        QrCode::encode_text(text, QrCodeEcc::Low).map_err(|_| FountainError::QrCapacityExceeded)?;
    let border = 4;
    let dim = qr.size() + border * 2;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {dim} {dim}" shape-rendering="crispEdges"><rect width="{dim}" height="{dim}" fill="#FFFFFF"/><path fill="#000000" d=""##
    );
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if qr.get_module(x, y) {
                // Writing to a String cannot fail.
                let _ = write!(svg, "M{},{}h1v1h-1z", x + border, y + border);
            }
        }
    }
    svg.push_str(r#""/></svg>"#);
    Ok(svg)
}

/// Renders a Hardware Fingerprint as an offline QR code SVG.
///
/// # Errors
///
/// [`FountainError::QrCapacityExceeded`] (not reachable for valid fingerprints).
pub fn hardware_fingerprint_qr_svg(
    fingerprint: &HardwareFingerprint,
) -> Result<String, FountainError> {
    qr_svg(fingerprint.as_str())
}

fn xor_into(target: &mut [u8], source: &[u8]) {
    for (t, s) in target.iter_mut().zip(source) {
        *t ^= s;
    }
}

/// CRC-32/ISO-HDLC (the zlib/PNG CRC), bitwise.
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0_u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// Samples an ideal soliton degree in `1..=k` with exact integer arithmetic, so encoder
/// and decoder agree on every platform: `P(1) = 1/k`, `P(d) = 1/(d(d-1))`.
fn soliton_degree(rng: &mut Xoshiro256, k: usize) -> usize {
    let u = u128::from(rng.next_u64() >> 32);
    let scale = 1_u128 << 32;
    let kk = k as u128;
    // CDF(d) = 1 + 1/k - 1/d; pick the smallest d with u / scale < CDF(d).
    (1..=k)
        .find(|&d| {
            let dd = d as u128;
            u * kk * dd < scale * (kk * dd + dd - kk)
        })
        .unwrap_or(k)
}

/// `xoshiro256**` (Blackman and Vigna), seeded through `splitmix64`.
struct Xoshiro256([u64; 4]);

impl Xoshiro256 {
    fn seeded(mut seed: u64) -> Self {
        let mut splitmix = || {
            seed = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        Self([splitmix(), splitmix(), splitmix(), splitmix()])
    }

    fn next_u64(&mut self) -> u64 {
        let s = &mut self.0;
        let result = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        result
    }

    /// Uniform-ish index in `0..n` (`n <= MAX_FOUNTAIN_SLICES`, so modulo bias is negligible).
    fn below(&mut self, n: usize) -> usize {
        let n64 = u64::try_from(n).unwrap_or(u64::MAX);
        usize::try_from(self.next_u64() % n64).unwrap_or(0)
    }
}
