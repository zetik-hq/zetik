//! ZPL II `^GFA` ASCII hex graphic compression (`,`, `!`, `:`, and RLE counts) and decoding.

// Rust guideline compliant 2026-10-09

use zetik_render::Bitmap1Bit;

use crate::error::BackendError;

/// Uppercase hexadecimal lookup table for 4-bit nibbles.
const HEX_NIBBLES: [u8; 16] = *b"0123456789ABCDEF";

/// Minimum nibble run length that benefits from ZPL II repeat-count encoding.
///
/// A run of 2 identical nibbles (`FF`) is 2 bytes raw and 2 bytes with repeat count (`HF`),
/// whereas runs of 3 or more (`FFF` -> `IF`) strictly save bytes.
const MIN_RLE_RUN: usize = 3;

/// Maximum nibble repeat count encoded by a single ZPL II lowercase `'z'` token (`20 * 20`).
const MAX_SINGLE_REPEAT_TOKEN: usize = 400;

/// Step size represented by ZPL II lowercase repeat tokens `'g'` through `'z'`.
const LARGE_REPEAT_STEP: usize = 20;

/// Compresses a 1-bit monochrome bitmap into ZPL II `^GFA` ASCII hex payload data.
///
/// Emits ZPL II compression tokens `,` (fill remainder of row with zeros), `!` (fill
/// remainder of row with ones), `:` (repeat previous row verbatim), and standard
/// run-length repeat prefixes (`G`..`Y` for 1..19 and `g`..`z` for 20..400).
#[must_use]
pub fn encode_zpl_gfa(bitmap: &Bitmap1Bit) -> String {
    let stride = bitmap.row_stride_bytes();
    let bytes = bitmap.as_bytes();
    if stride == 0 || bytes.is_empty() {
        return String::new();
    }

    let mut out = String::with_capacity(bytes.len());
    let mut row_nibbles = Vec::with_capacity(stride.saturating_mul(2));
    let mut prev_row: Option<&[u8]> = None;

    for row in bytes.chunks_exact(stride) {
        if prev_row == Some(row) {
            out.push(':');
            continue;
        }
        prev_row = Some(row);

        row_nibbles.clear();
        for &byte in row {
            row_nibbles.push(HEX_NIBBLES[usize::from(byte >> 4)]);
            row_nibbles.push(HEX_NIBBLES[usize::from(byte & 0x0F)]);
        }

        encode_row_nibbles(&row_nibbles, &mut out);
    }

    out
}

fn encode_row_nibbles(nibbles: &[u8], out: &mut String) {
    let trailing_zeros = nibbles.iter().rev().take_while(|&&b| b == b'0').count();
    let trailing_ones = nibbles.iter().rev().take_while(|&&b| b == b'F').count();

    if trailing_zeros == nibbles.len() {
        out.push(',');
        return;
    }
    if trailing_ones == nibbles.len() {
        out.push('!');
        return;
    }

    if trailing_zeros > 0 {
        let prefix = &nibbles[..nibbles.len() - trailing_zeros];
        encode_rle_nibbles(prefix, out);
        out.push(',');
    } else if trailing_ones > 0 {
        let prefix = &nibbles[..nibbles.len() - trailing_ones];
        encode_rle_nibbles(prefix, out);
        out.push('!');
    } else {
        encode_rle_nibbles(nibbles, out);
    }
}

fn encode_rle_nibbles(nibbles: &[u8], out: &mut String) {
    let mut idx = 0;
    while idx < nibbles.len() {
        let ch = nibbles[idx];
        let mut run_len = 1;
        while idx + run_len < nibbles.len() && nibbles[idx + run_len] == ch {
            run_len += 1;
        }

        if run_len < MIN_RLE_RUN {
            for _ in 0..run_len {
                out.push(char::from(ch));
            }
        } else {
            push_repeat_count(run_len, out);
            out.push(char::from(ch));
        }

        idx += run_len;
    }
}

fn push_repeat_count(mut count: usize, out: &mut String) {
    while count >= MAX_SINGLE_REPEAT_TOKEN {
        out.push('z');
        count -= MAX_SINGLE_REPEAT_TOKEN;
    }
    if count >= LARGE_REPEAT_STEP {
        let twenties = count / LARGE_REPEAT_STEP;
        if let Ok(offset) = u8::try_from(twenties - 1) {
            out.push(char::from(b'g' + offset));
        }
        count %= LARGE_REPEAT_STEP;
    }
    if count > 0
        && let Ok(offset) = u8::try_from(count - 1)
    {
        out.push(char::from(b'G' + offset));
    }
}

/// Decodes ZPL II `^GFA` compressed ASCII hex data back into packed 1-bit bitmap bytes.
///
/// Supports `,`, `!`, `:`, run-length repeat prefixes (`G`..`Y` and `g`..`z`), and raw
/// hexadecimal nibbles (`0`..`9`, `A`..`F`). Returns the exact unpacked byte buffer of
/// length `bytes_per_row * row_count`.
///
/// # Errors
/// Returns [`BackendError::InvalidGraphicData`] if the stream contains unrecognized tokens,
/// uses `:` on the first row, overflows a row boundary, or ends before `row_count` rows
/// are decoded.
pub fn decode_zpl_gfa(
    encoded: &str,
    bytes_per_row: usize,
    row_count: usize,
) -> Result<Vec<u8>, BackendError> {
    let mut decoder = GfaDecoder::new(bytes_per_row, row_count)?;
    for byte in encoded.bytes() {
        decoder.push_byte(byte)?;
    }
    decoder.finish()
}

struct GfaDecoder {
    bytes_per_row: usize,
    nibbles_per_row: usize,
    row_count: usize,
    out: Vec<u8>,
    row_nibbles: Vec<u8>,
    pending_repeat: usize,
    completed_rows: usize,
}

impl GfaDecoder {
    fn new(bytes_per_row: usize, row_count: usize) -> Result<Self, BackendError> {
        if bytes_per_row == 0 || row_count == 0 {
            return Err(BackendError::InvalidGraphicData {
                reason: "bytes_per_row and row_count must both be greater than zero".to_owned(),
            });
        }
        let nibbles_per_row =
            bytes_per_row
                .checked_mul(2)
                .ok_or_else(|| BackendError::InvalidGraphicData {
                    reason: "nibbles_per_row overflows usize".to_owned(),
                })?;
        let total_bytes = bytes_per_row.checked_mul(row_count).ok_or_else(|| {
            BackendError::InvalidGraphicData {
                reason: "total graphic byte count overflows usize".to_owned(),
            }
        })?;

        Ok(Self {
            bytes_per_row,
            nibbles_per_row,
            row_count,
            out: Vec::with_capacity(total_bytes),
            row_nibbles: Vec::with_capacity(nibbles_per_row),
            pending_repeat: 0,
            completed_rows: 0,
        })
    }

    fn push_byte(&mut self, byte: u8) -> Result<(), BackendError> {
        if byte.is_ascii_whitespace() {
            return Ok(());
        }
        if self.completed_rows >= self.row_count {
            return Err(BackendError::InvalidGraphicData {
                reason: format!(
                    "unexpected trailing graphic data after {} rows",
                    self.row_count
                ),
            });
        }

        match byte {
            b'g'..=b'z' => {
                let inc = (usize::from(byte - b'g') + 1) * LARGE_REPEAT_STEP;
                self.add_repeat(inc)
            }
            b'G'..=b'Y' => self.add_repeat(usize::from(byte - b'G') + 1),
            b',' | b'!' => self.fill_row(if byte == b',' { 0x0u8 } else { 0xFu8 }),
            b':' => self.repeat_previous_row(),
            _ => self.push_hex_nibble(byte),
        }
    }

    fn add_repeat(&mut self, inc: usize) -> Result<(), BackendError> {
        self.pending_repeat = self.pending_repeat.checked_add(inc).ok_or_else(|| {
            BackendError::InvalidGraphicData {
                reason: "repeat count overflow".to_owned(),
            }
        })?;
        Ok(())
    }

    fn fill_row(&mut self, fill: u8) -> Result<(), BackendError> {
        if self.pending_repeat != 0 {
            return Err(BackendError::InvalidGraphicData {
                reason: "repeat prefix cannot precede ',' or '!'".to_owned(),
            });
        }
        self.row_nibbles.resize(self.nibbles_per_row, fill);
        flush_row_nibbles(&mut self.row_nibbles, &mut self.out);
        self.completed_rows += 1;
        Ok(())
    }

    fn repeat_previous_row(&mut self) -> Result<(), BackendError> {
        if self.pending_repeat != 0 || !self.row_nibbles.is_empty() {
            return Err(BackendError::InvalidGraphicData {
                reason: "':' row-repeat token must appear at the start of a row".to_owned(),
            });
        }
        if self.completed_rows == 0 {
            return Err(BackendError::InvalidGraphicData {
                reason: "':' row-repeat token cannot appear on the first row".to_owned(),
            });
        }
        let prev_start = (self.completed_rows - 1) * self.bytes_per_row;
        let prev_end = prev_start + self.bytes_per_row;
        self.out.extend_from_within(prev_start..prev_end);
        self.completed_rows += 1;
        Ok(())
    }

    fn push_hex_nibble(&mut self, byte: u8) -> Result<(), BackendError> {
        let nibble = hex_value(byte).ok_or_else(|| BackendError::InvalidGraphicData {
            reason: format!("unrecognized ZPL ^GFA token byte 0x{byte:02X}"),
        })?;
        let count = if self.pending_repeat == 0 {
            1
        } else {
            self.pending_repeat
        };
        self.pending_repeat = 0;

        if self.row_nibbles.len().saturating_add(count) > self.nibbles_per_row {
            return Err(BackendError::InvalidGraphicData {
                reason: format!(
                    "row {} overflows {} nibbles",
                    self.completed_rows, self.nibbles_per_row
                ),
            });
        }
        self.row_nibbles
            .resize(self.row_nibbles.len() + count, nibble);
        if self.row_nibbles.len() == self.nibbles_per_row {
            flush_row_nibbles(&mut self.row_nibbles, &mut self.out);
            self.completed_rows += 1;
        }
        Ok(())
    }

    fn finish(self) -> Result<Vec<u8>, BackendError> {
        if self.pending_repeat != 0
            || !self.row_nibbles.is_empty()
            || self.completed_rows != self.row_count
        {
            return Err(BackendError::InvalidGraphicData {
                reason: format!(
                    "incomplete ^GFA stream: decoded {} of {} rows (trailing nibbles: {}, pending repeat: {})",
                    self.completed_rows,
                    self.row_count,
                    self.row_nibbles.len(),
                    self.pending_repeat
                ),
            });
        }
        Ok(self.out)
    }
}

fn flush_row_nibbles(row_nibbles: &mut Vec<u8>, out: &mut Vec<u8>) {
    for pair in row_nibbles.as_chunks::<2>().0 {
        out.push((pair[0] << 4) | pair[1]);
    }
    row_nibbles.clear();
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}
