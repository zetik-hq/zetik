//! Legacy TSPL: parser and command resolution.
//!
//! TSPL is line oriented: one command word per line, followed by comma-separated
//! parameters, with text in double quotes. The parser never fails and keeps commands
//! outside the support matrix so they can be reported. Resolution turns the supported
//! commands into the same resolved elements as ZPL, so the legacy interpreter and the
//! decompiler are shared by both languages.
//!
//! Geometry follows what the Zetik TSPL backend emits: `BAR` and `REVERSE` take a top-left
//! corner with a width and a height, and `BOX` takes two inclusive corners with a border
//! drawn inside them.

// Rust guideline compliant 2026-10-09

use std::borrow::Cow;
use std::collections::BTreeMap;

use zetik_gs1::compute_mod10_check_digit;
use zetik_ir::{Barcode1dSymbology, Barcode2dSymbology, Orientation};
use zetik_render::{
    Bitmap1Bit, DotRect, ThermalHeadProfile, encode_code128_b, encode_code128_raw,
    encode_datamatrix_raw, encode_ean13, encode_qr_raw,
};

use crate::bmp::decode_bmp;
use crate::field::{
    Binding, Element, ElementKind, MAX_DOTS, MAX_MODULE_DOTS, MAX_RASTER_AREA_DOTS, Resolved,
    Shape, SkipReason, SkippedCommand, hri_line, in_range, module_count, rect_kind, shape_text,
    turn_glyphs,
};
use crate::language::LegacyLanguage;
use crate::parser::{LegacyCommand, LegacyStream, SupportLevel, matrix_level};

/// Command whose parameters end with raw bitmap bytes.
const BITMAP: &str = "BITMAP";
/// TSPL command that stores a file, raw bytes included, in printer memory.
const DOWNLOAD: &str = "DOWNLOAD";
const PUTBMP: &str = "PUTBMP";
const CODEPAGE: &str = "CODEPAGE";
/// Largest file a `DOWNLOAD` may store: a 1-bit BMP of the whole raster budget fits.
const MAX_STORED_FILE_BYTES: usize = 8 * 1024 * 1024;
/// Start B code of a `"128M"` barcode: the data picks the Code 128 subsets itself.
const CODE128M_START_B: &str = "!104";

/// Returns the 13 digits of an `"EAN13"` barcode whose content is `data`.
///
/// The printer computes the check digit of a 12-digit content. A 13-digit content
/// carries its own, which the encoder verifies.
///
/// # Errors
///
/// Returns the skip detail when `data` is not 12 or 13 ASCII digits.
fn ean13_digits(data: &str) -> Result<Cow<'_, str>, &'static str> {
    const SHAPE: &str = "an \"EAN13\" barcode takes 12 or 13 digits";
    match data.len() {
        12 => {
            let check = compute_mod10_check_digit(data).map_err(|_| SHAPE)?;
            Ok(Cow::Owned(format!("{data}{check}")))
        }
        13 if data.bytes().all(|b| b.is_ascii_digit()) => Ok(Cow::Borrowed(data)),
        _ => Err(SHAPE),
    }
}
/// Commas before the raw bytes of a `BITMAP` command (`x,y,width,height,mode,`).
const BITMAP_HEADER_COMMAS: usize = 5;
/// Digits the raw bytes of a `BITMAP` command are kept as in its parameters.
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";
/// `BITMAP` mode that replaces the dots under the image.
const BITMAP_MODE_OVERWRITE: i64 = 0;
/// `BITMAP` mode that adds the black dots of the image to the label.
const BITMAP_MODE_OR: i64 = 1;
/// `BITMAP` mode that inverts the label under the black dots of the image.
const BITMAP_MODE_XOR: i64 = 2;
/// Nanometers per millionth of a millimeter, the unit `SIZE` lengths are parsed in.
const NM_PER_MICRO_MM: i128 = 1;
/// Tenths of a nanometer per millionth of an inch (one inch is 25.4 mm).
const TENTH_NM_PER_MICRO_INCH: i128 = 254;
/// Decimal digits kept after the decimal point of a `SIZE` length.
const LENGTH_FRACTION_DIGITS: usize = 6;
/// Largest count of integer digits accepted in a `SIZE` length.
const LENGTH_INTEGER_DIGITS: usize = 6;
/// Typographic points per inch, the unit of the scalable font `"0"` size.
const POINTS_PER_INCH: i64 = 72;

/// Returns the support level of an upper-case TSPL command word such as `BAR`.
///
/// The native set covers label size and framing (`SIZE`, `REFERENCE`, `DIRECTION`, `CLS`,
/// `PRINT`), filled bars and outlined boxes (`BAR`, `BOX`), reverse areas (`REVERSE`),
/// scalable text (`TEXT`), Code 128 (`BARCODE`) and embedded images (`BITMAP`). Media and
/// printer settings (`GAP`, `BLINE`, `OFFSET`, `SPEED`, `DENSITY`, `SET`, `COUNTRY`) are
/// ignored: the importer and the reference interpreter both leave them out. `CODEPAGE`
/// decides how [`parse_tspl`] reads the bytes outside ASCII of the commands after it. Every
/// other word is unsupported. The level comes from
/// [`support_matrix`](crate::support_matrix).
#[must_use]
pub fn tspl_support_level(name: &str) -> SupportLevel {
    matrix_level(LegacyLanguage::Tspl, name)
}

/// Character set of the bytes outside ASCII, as the last `CODEPAGE` command selected it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodePage {
    Utf8,
    Windows1252,
    /// A code page the import has no table for.
    Other,
}

/// Characters of the Windows-1252 bytes 0x80 to 0x9F; U+FFFD where the byte has none.
const WINDOWS_1252_HIGH: [char; 32] = [
    '\u{20ac}', '\u{fffd}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{2c6}', '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{fffd}', '\u{17d}', '\u{fffd}',
    '\u{fffd}', '\u{2018}', '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{2dc}', '\u{2122}', '\u{161}', '\u{203a}', '\u{153}', '\u{fffd}', '\u{17e}', '\u{178}',
];

impl CodePage {
    /// Reads the parameter of a `CODEPAGE` command.
    fn named(params: &str) -> Self {
        match params.trim().to_ascii_uppercase().as_str() {
            "UTF-8" => Self::Utf8,
            "1252" => Self::Windows1252,
            _ => Self::Other,
        }
    }

    fn decode(self, bytes: &[u8]) -> String {
        let character = |byte: u8| match (self, byte) {
            (_, 0..0x80) | (Self::Windows1252, 0xA0..) => char::from(byte),
            (Self::Windows1252, _) => WINDOWS_1252_HIGH[usize::from(byte - 0x80)],
            _ => char::REPLACEMENT_CHARACTER,
        };
        match self {
            Self::Utf8 => String::from_utf8_lossy(bytes).into_owned(),
            Self::Windows1252 | Self::Other => bytes.iter().copied().map(character).collect(),
        }
    }
}

/// Parses legacy TSPL bytes into positioned commands.
///
/// Each non-blank line is one command: the leading word is its upper-case name and the
/// rest of the line its parameters, trimmed. Parameters are read as UTF-8 until a
/// `CODEPAGE` command selects Windows-1252 (`1252`) or UTF-8 again; under any other code
/// page a byte outside ASCII is not guessed. A byte without a character becomes U+FFFD.
/// The raw bytes of a `BITMAP` command are read using the size its header
/// declares, so they are never read as commands; its parameters hold them as upper-case
/// hexadecimal digits after the header. The raw bytes of a `DOWNLOAD` command are kept the
/// same way, using the size its header declares.
///
/// # Examples
///
/// ```
/// use zetik_migrate::parse_tspl;
///
/// let stream = parse_tspl(b"CLS\r\nBAR 5,4,10,6\r\nPRINT 1\r\n");
/// assert_eq!(stream.commands[1].name, "BAR");
/// assert_eq!(stream.commands[1].params, "5,4,10,6");
/// assert_eq!(stream.commands[1].offset, 5);
/// assert_eq!(stream.commands[1].line, 2);
/// ```
#[must_use]
pub fn parse_tspl(bytes: &[u8]) -> LegacyStream {
    let mut commands = Vec::new();
    let mut line = 1_u32;
    let mut idx = 0_usize;
    let mut code_page = CodePage::Utf8;

    while idx < bytes.len() {
        match bytes[idx] {
            b'\n' => {
                line = line.saturating_add(1);
                idx += 1;
                continue;
            }
            b' ' | b'\t' | b'\r' => {
                idx += 1;
                continue;
            }
            _ => {}
        }
        let start = idx;
        let name_end = name_end(bytes, start);
        let name = String::from_utf8_lossy(&bytes[start..name_end]).to_ascii_uppercase();
        let (params_end, data_end, next) = match name.as_str() {
            BITMAP => bitmap_extent(bytes, name_end),
            DOWNLOAD => download_extent(bytes, name_end),
            _ => {
                let end = line_end(bytes, name_end);
                (end, end, end)
            }
        };
        let mut params = code_page
            .decode(&bytes[name_end..params_end])
            .trim()
            .to_owned();
        if name == CODEPAGE {
            code_page = CodePage::named(&params);
        }
        if (name == BITMAP || name == DOWNLOAD) && params_end < data_end {
            // Parameters are text: the raw bytes follow the header as hexadecimal digits.
            params.push(',');
            for byte in &bytes[params_end + 1..data_end] {
                params.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
                params.push(char::from(HEX_DIGITS[usize::from(byte & 0x0F)]));
            }
        }
        let support = tspl_support_level(&name);
        commands.push(LegacyCommand {
            offset: start,
            line,
            name,
            params,
            support,
        });
        // Raw bitmap bytes can hold line feeds; they still count as source lines.
        for byte in &bytes[start..next] {
            if *byte == b'\n' {
                line = line.saturating_add(1);
            }
        }
        idx = next;
    }

    LegacyStream {
        language: LegacyLanguage::Tspl,
        commands,
    }
}

/// Returns the exclusive end of the command word that starts at `start`.
///
/// A line that does not begin with a letter or a digit is not a TSPL command; its first
/// blank-delimited token becomes the name so the report can show it.
fn name_end(bytes: &[u8], start: usize) -> usize {
    let word = bytes[start..]
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric())
        .count();
    if word > 0 {
        return start + word;
    }
    let token = bytes[start..]
        .iter()
        .take_while(|b| !b.is_ascii_whitespace())
        .count();
    start + token
}

/// Returns the offset of the line feed that ends the line holding `from`, or the stream end.
fn line_end(bytes: &[u8], from: usize) -> usize {
    bytes[from..]
        .iter()
        .position(|b| *b == b'\n')
        .map_or(bytes.len(), |rel| from + rel)
}

/// Returns `(end of the textual header, end of the raw data, start of the next line)` of a
/// `BITMAP` command.
///
/// The header is `x,y,width,height,mode,` with `width` in bytes and `height` in rows; the
/// raw data that follows is `width * height` bytes long, or shorter when the stream ends
/// first. A malformed header is treated as an ordinary one-line command without data.
fn bitmap_extent(bytes: &[u8], from: usize) -> (usize, usize, usize) {
    let end = line_end(bytes, from);
    let mut commas = bytes[from..end]
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b',')
        .map(|(rel, _)| from + rel);
    let Some(header_end) = commas.nth(BITMAP_HEADER_COMMAS - 1) else {
        return (end, end, end);
    };
    let header = String::from_utf8_lossy(&bytes[from..header_end]);
    let mut fields = header.split(',').map(|field| field.trim().parse::<usize>());
    let (Some(Ok(width)), Some(Ok(height))) = (fields.nth(2), fields.next()) else {
        return (end, end, end);
    };
    let data_end = width
        .checked_mul(height)
        .and_then(|len| len.checked_add(header_end + 1))
        .map_or(bytes.len(), |data_end| data_end.min(bytes.len()));
    (header_end, data_end, line_end(bytes, data_end))
}

/// Returns `(end of the textual header, end of the raw data, start of the next line)` of a
/// `DOWNLOAD` command.
///
/// The header is `[memory,]"name",size,` with `size` in bytes; the raw data that follows
/// is `size` bytes long, or shorter when the stream ends first. A header without a size
/// (a program file sent as text lines) is treated as an ordinary one-line command.
fn download_extent(bytes: &[u8], from: usize) -> (usize, usize, usize) {
    let end = line_end(bytes, from);
    let one_line = (end, end, end);
    // The size follows the comma after the closing quote of the file name.
    let mut quotes = bytes[from..end]
        .iter()
        .enumerate()
        .filter(|(_, b)| **b == b'"')
        .map(|(rel, _)| from + rel);
    let Some(name_close) = quotes.nth(1) else {
        return one_line;
    };
    let after_name = &bytes[name_close + 1..end];
    let Some(size_start) = after_name
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t'))
        .filter(|rel| after_name[*rel] == b',')
        .map(|rel| name_close + 1 + rel + 1)
    else {
        return one_line;
    };
    let Some(header_end) = bytes[size_start..end]
        .iter()
        .position(|b| *b == b',')
        .map(|rel| size_start + rel)
    else {
        return one_line;
    };
    let Ok(size) = String::from_utf8_lossy(&bytes[size_start..header_end])
        .trim()
        .parse::<usize>()
    else {
        return one_line;
    };
    let data_end = size
        .checked_add(header_end + 1)
        .map_or(bytes.len(), |data_end| data_end.min(bytes.len()));
    (header_end, data_end, line_end(bytes, data_end))
}

/// One parameter of a TSPL command.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Arg {
    /// Unquoted parameter, trimmed.
    Bare(String),
    /// Double-quoted parameter without its quotes, escapes resolved.
    Quoted(String),
}

impl Arg {
    fn int(&self) -> Option<i64> {
        match self {
            Self::Bare(text) => text.parse().ok(),
            Self::Quoted(_) => None,
        }
    }

    fn quoted(&self) -> Option<&str> {
        match self {
            Self::Quoted(text) => Some(text),
            Self::Bare(_) => None,
        }
    }

    fn bare(&self) -> Option<&str> {
        match self {
            Self::Bare(text) => Some(text),
            Self::Quoted(_) => None,
        }
    }
}

/// Splits a `TEXT` or `BARCODE` command into its structure and its field data.
///
/// The field data is the last parameter when it is quoted. The structure is every other
/// parameter in a normalized spelling, so blanks around commas do not split a group.
/// Returns `None` for any other command and for malformed parameters.
pub(crate) fn split_field_data(cmd: &LegacyCommand) -> Option<(String, String)> {
    if !matches!(cmd.name.as_str(), "TEXT" | "BARCODE") {
        return None;
    }
    let mut args = split_args(&cmd.params)?;
    let Some(Arg::Quoted(data)) = args.pop() else {
        return None;
    };
    let structure: Vec<String> = args
        .iter()
        .map(|arg| match arg {
            Arg::Bare(text) => text.clone(),
            Arg::Quoted(text) => format!("{text:?}"),
        })
        .collect();
    Some((structure.join(","), data))
}

/// Splits command parameters on commas, keeping quoted strings whole.
///
/// Inside quotes, `\["]` stands for a double quote. Returns `None` when a quote is not
/// closed or is followed by anything but a comma.
fn split_args(params: &str) -> Option<Vec<Arg>> {
    const ESCAPED_QUOTE: &str = "\\[\"]";
    let mut args = Vec::new();
    let mut rest = params.trim_start();
    if rest.is_empty() {
        return Some(args);
    }
    loop {
        if let Some(mut quoted) = rest.strip_prefix('"') {
            let mut text = String::new();
            loop {
                if let Some(after) = quoted.strip_prefix(ESCAPED_QUOTE) {
                    text.push('"');
                    quoted = after;
                } else if let Some(after) = quoted.strip_prefix('"') {
                    quoted = after;
                    break;
                } else {
                    let ch = quoted.chars().next()?;
                    text.push(ch);
                    quoted = &quoted[ch.len_utf8()..];
                }
            }
            args.push(Arg::Quoted(text));
            rest = quoted.trim_start();
            if rest.is_empty() {
                return Some(args);
            }
            rest = rest.strip_prefix(',')?.trim_start();
        } else {
            let (bare, after) = match rest.split_once(',') {
                Some((bare, after)) => (bare, Some(after)),
                None => (rest, None),
            };
            args.push(Arg::Bare(bare.trim().to_owned()));
            match after {
                Some(after) => rest = after.trim_start(),
                None => return Some(args),
            }
        }
    }
}

/// Reads every parameter as an integer; `None` when one is quoted or malformed.
fn ints(args: &[Arg]) -> Option<Vec<i64>> {
    args.iter().map(Arg::int).collect()
}

/// Parses an unsigned decimal such as `101.6` into millionths of its unit.
fn decimal_micro(text: &str) -> Option<i128> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let all_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && fraction.is_empty())
        || whole.len() > LENGTH_INTEGER_DIGITS
        || fraction.len() > LENGTH_FRACTION_DIGITS
        || !all_digits(whole)
        || !all_digits(fraction)
    {
        return None;
    }
    let padded = format!("{whole}{fraction:0<LENGTH_FRACTION_DIGITS$}");
    padded.parse().ok()
}

/// Converts a `SIZE` length to dots: `mm` and `dot` suffixes, inches without a suffix.
///
/// Physical lengths are rounded to the nearest dot at the dot pitch of `profile`.
fn length_dots(text: &str, profile: ThermalHeadProfile) -> Option<i64> {
    let lower = text.trim().to_ascii_lowercase();
    let pitch = i128::from(profile.dot_pitch_nm());
    let round_div = |num: i128, den: i128| (2 * num + den).div_euclid(2 * den);
    let dots = if let Some(value) = lower.strip_suffix("mm") {
        round_div(decimal_micro(value.trim_end())? * NM_PER_MICRO_MM, pitch)
    } else if let Some(value) = lower.strip_suffix("dot") {
        let micro = decimal_micro(value.trim_end())?;
        let per_unit = 10_i128.pow(u32::try_from(LENGTH_FRACTION_DIGITS).ok()?);
        if micro % per_unit != 0 {
            return None;
        }
        micro / per_unit
    } else {
        round_div(decimal_micro(&lower)? * TENTH_NM_PER_MICRO_INCH, 10 * pitch)
    };
    i64::try_from(dots).ok().filter(|dots| *dots > 0)
}

/// Cell heights in dots of the fixed bitmap fonts, by font name (TSPL manual, `TEXT`).
const BITMAP_FONT_CELL_DOTS: [(&str, i64); 5] =
    [("1", 12), ("2", 20), ("3", 24), ("4", 32), ("5", 48)];
/// Largest multiplier `TEXT` accepts for a bitmap font.
const MAX_FONT_MULTIPLIER: i64 = 10;

/// Converts a font size in typographic points to the nearest dot count.
fn points_to_dots(points: i64, profile: ThermalHeadProfile) -> i64 {
    let dpi = i64::from(profile.dpi());
    (2 * points * dpi + POINTS_PER_INCH).div_euclid(2 * POINTS_PER_INCH)
}

struct Resolver<'a> {
    /// Data commands whose field is variable by observation, by byte offset.
    observed: &'a BTreeMap<usize, u32>,
    profile: ThermalHeadProfile,
    width_dots: Option<i64>,
    height_dots: Option<i64>,
    reference: (i64, i64),
    /// Glyph dots this label may still hold.
    raster_budget_dots: i64,
    /// Files the stream stored in the printer, by upper-case name.
    files: BTreeMap<String, Vec<u8>>,
    elements: Vec<Element>,
    skipped: Vec<SkippedCommand>,
}

/// Resolves a parsed TSPL stream into drawable elements and skipped commands.
///
/// Only the first label (up to the first `PRINT`) is resolved; later commands are
/// reported as [`SkipReason::OutsideFormat`]. `CLS` clears the image buffer, so elements
/// drawn before it are not part of the label.
///
/// A `TEXT` or `BARCODE` command listed in `observed` (byte offset to field rank) becomes
/// a variable field.
pub(crate) fn resolve_tspl(
    stream: &LegacyStream,
    profile: ThermalHeadProfile,
    observed: &BTreeMap<usize, u32>,
) -> Resolved {
    let mut resolver = Resolver {
        observed,
        profile,
        width_dots: None,
        height_dots: None,
        reference: (0, 0),
        raster_budget_dots: MAX_RASTER_AREA_DOTS,
        files: BTreeMap::new(),
        elements: Vec::new(),
        skipped: Vec::new(),
    };
    let mut ended = false;
    for cmd in &stream.commands {
        match cmd.support {
            SupportLevel::Ignored => {}
            _ if ended => resolver.skip(
                cmd,
                SkipReason::OutsideFormat,
                "after the first printed label",
            ),
            SupportLevel::Unsupported => resolver.skip(
                cmd,
                SkipReason::UnknownCommand,
                "outside the support matrix",
            ),
            SupportLevel::Native => {
                if cmd.name == "PRINT" {
                    ended = true;
                } else {
                    resolver.apply(cmd);
                }
            }
        }
    }
    Resolved {
        width_dots: resolver.width_dots,
        height_dots: resolver.height_dots,
        elements: resolver.elements,
        skipped: resolver.skipped,
    }
}

impl Resolver<'_> {
    fn skip(&mut self, cmd: &LegacyCommand, reason: SkipReason, detail: &str) {
        self.skipped.push(SkippedCommand::new(cmd, reason, detail));
    }

    /// Binding of a data command the structure grouping found to change across streams.
    fn observed_binding(&self, cmd: &LegacyCommand) -> Option<Binding> {
        self.observed
            .get(&cmd.offset)
            .map(|rank| Binding::Observed(*rank))
    }

    fn reject(&mut self, cmd: &LegacyCommand, detail: &str) {
        self.skip(cmd, SkipReason::UnsupportedParameters, detail);
    }

    fn apply(&mut self, cmd: &LegacyCommand) {
        let Some(args) = split_args(&cmd.params) else {
            self.reject(cmd, "malformed quoted parameter");
            return;
        };
        let outcome = match cmd.name.as_str() {
            "SIZE" => self.apply_size(&args),
            "REFERENCE" => self.apply_reference(&args),
            "DIRECTION" => apply_direction(&args),
            "CLS" => {
                self.elements.clear();
                Ok(())
            }
            "BAR" => self.apply_filled(cmd, &args, false),
            "REVERSE" => self.apply_filled(cmd, &args, true),
            "BOX" => self.apply_box(cmd, &args),
            "TEXT" => self.apply_text(cmd, &args),
            "BARCODE" => self.apply_barcode(cmd, &args),
            BITMAP => self.apply_bitmap(cmd, &args),
            DOWNLOAD => self.apply_download(&args),
            PUTBMP => self.apply_putbmp(cmd, &args),
            "QRCODE" => self.apply_qrcode(cmd, &args),
            "DMATRIX" => self.apply_dmatrix(cmd, &args),
            _ => Ok(()),
        };
        if let Err(detail) = outcome {
            self.reject(cmd, detail);
        }
    }

    fn apply_size(&mut self, args: &[Arg]) -> Result<(), &'static str> {
        const INVALID: &str = "invalid label size";
        let length = |arg: &Arg| match arg {
            Arg::Bare(text) => length_dots(text, self.profile).ok_or(INVALID),
            Arg::Quoted(_) => Err(INVALID),
        };
        match args {
            [width] => self.width_dots = Some(length(width)?),
            [width, height] => {
                let (width, height) = (length(width)?, length(height)?);
                self.width_dots = Some(width);
                self.height_dots = Some(height);
            }
            _ => return Err(INVALID),
        }
        Ok(())
    }

    fn apply_reference(&mut self, args: &[Arg]) -> Result<(), &'static str> {
        match ints(args).as_deref() {
            Some(&[x, y]) if in_range(x, y) => {
                self.reference = (x, y);
                Ok(())
            }
            _ => Err("invalid reference point"),
        }
    }

    /// Moves a command position by the reference point and checks it stays in range.
    fn origin(&self, x: i64, y: i64) -> Result<(i64, i64), &'static str> {
        let moved = x
            .checked_add(self.reference.0)
            .zip(y.checked_add(self.reference.1));
        moved
            .filter(|(x, y)| in_range(*x, *y))
            .ok_or("position out of range")
    }

    fn push_rect(
        &mut self,
        cmd: &LegacyCommand,
        rect: DotRect,
        thickness: i64,
        reverse: bool,
    ) -> Result<(), &'static str> {
        if !(1..=MAX_DOTS).contains(&rect.width) || !(1..=MAX_DOTS).contains(&rect.height) {
            return Err("dimensions out of range");
        }
        if thickness < 1 {
            return Err("line thickness out of range");
        }
        self.elements.push(Element {
            kind: rect_kind(rect.width, rect.height, thickness, reverse),
            reverse,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Rect { rect, thickness },
            binding: None,
        });
        Ok(())
    }

    /// `BAR x,y,width,height` and `REVERSE x,y,width,height`.
    fn apply_filled(
        &mut self,
        cmd: &LegacyCommand,
        args: &[Arg],
        reverse: bool,
    ) -> Result<(), &'static str> {
        let Some(&[x, y, width, height]) = ints(args).as_deref() else {
            return Err("expected x,y,width,height");
        };
        let (x, y) = self.origin(x, y)?;
        let thickness = width.min(height);
        self.push_rect(cmd, DotRect::new(x, y, width, height), thickness, reverse)
    }

    /// `BOX x,y,x_end,y_end,thickness[,radius]` with both corners inside the box.
    fn apply_box(&mut self, cmd: &LegacyCommand, args: &[Arg]) -> Result<(), &'static str> {
        let (x, y, x_end, y_end, thickness) = match ints(args).as_deref() {
            Some(&[x, y, x_end, y_end, thickness] | &[x, y, x_end, y_end, thickness, 0]) => {
                (x, y, x_end, y_end, thickness)
            }
            Some(&[_, _, _, _, _, _]) => return Err("rounded corners are not supported"),
            _ => return Err("expected x,y,x_end,y_end,thickness"),
        };
        let (left, top) = self.origin(x, y)?;
        let (right, bottom) = self.origin(x_end, y_end)?;
        let rect = DotRect::new(left, top, right - left + 1, bottom - top + 1);
        self.push_rect(cmd, rect, thickness, false)
    }

    /// `TEXT x,y,"font",rotation,x_size,y_size,[alignment,]"content"`.
    fn apply_text(&mut self, cmd: &LegacyCommand, args: &[Arg]) -> Result<(), &'static str> {
        const SHAPE: &str = "expected x,y,\"font\",rotation,x,y,\"content\"";
        let (head, alignment, content) = match args {
            [head @ .., content] if head.len() == 6 => (head, None, content),
            [head @ .., alignment, content] if head.len() == 6 => (head, Some(alignment), content),
            _ => return Err(SHAPE),
        };
        let (Some(x), Some(y), Some(font), Some(rotation), Some(x_size), Some(y_size)) = (
            head[0].int(),
            head[1].int(),
            head[2].quoted(),
            head[3].int(),
            head[4].int(),
            head[5].int(),
        ) else {
            return Err(SHAPE);
        };
        let text = content.quoted().ok_or(SHAPE)?;
        // Alignment 0 (default) and 1 (left) both anchor the text at its left edge.
        if alignment.is_some_and(|arg| !matches!(arg.int(), Some(0 | 1))) {
            return Err("only left-aligned text is supported");
        }
        if x_size != y_size {
            return Err("a font stretched in one direction is not supported");
        }
        let rotation = match rotation {
            0 => Orientation::Deg0,
            90 => Orientation::Deg90,
            180 => Orientation::Deg180,
            270 => Orientation::Deg270,
            _ => return Err("invalid text rotation"),
        };
        // Font "0" is scalable and sized in points. Fonts "1" to "5" are fixed bitmap
        // faces sized in dots: the substitute face is drawn at their cell height.
        let height = match font {
            "0" => points_to_dots(y_size, self.profile),
            _ => match BITMAP_FONT_CELL_DOTS.iter().find(|(name, _)| *name == font) {
                Some((_, cell)) if (1..=MAX_FONT_MULTIPLIER).contains(&y_size) => cell * y_size,
                Some(_) => return Err("font multiplier out of range"),
                None => return Err("only fonts \"0\" to \"5\" are supported"),
            },
        };
        if y_size < 1 || !(1..=MAX_DOTS).contains(&height) {
            return Err("font size out of range");
        }
        let (x, y) = self.origin(x, y)?;
        if text.is_empty() {
            return Ok(());
        }
        let (glyphs, advance_dots) =
            shape_text(text, height, self.profile, &mut self.raster_budget_dots)?;
        let glyphs = turn_glyphs(glyphs, rotation);
        self.elements.push(Element {
            kind: ElementKind::Text,
            reverse: false,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Text {
                rotation,
                x,
                y,
                height_dots: height,
                advance_dots,
                text: text.to_owned(),
                glyphs,
            },
            binding: self.observed_binding(cmd),
        });
        Ok(())
    }

    /// `BARCODE x,y,"type",height,readable,rotation,narrow,wide,[alignment,]"content"`.
    fn apply_barcode(&mut self, cmd: &LegacyCommand, args: &[Arg]) -> Result<(), &'static str> {
        const SHAPE: &str =
            "expected x,y,\"type\",height,readable,rotation,narrow,wide,\"content\"";
        let (head, alignment, content) = match args {
            [head @ .., content] if head.len() == 8 => (head, None, content),
            [head @ .., alignment, content] if head.len() == 8 => (head, Some(alignment), content),
            _ => return Err(SHAPE),
        };
        let symbology = head[2].quoted().ok_or(SHAPE)?;
        let numbers: Option<Vec<i64>> = head
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx != 2)
            .map(|(_, arg)| arg.int())
            .collect();
        let Some(&[x, y, height, readable, rotation, narrow, _wide]) = numbers.as_deref() else {
            return Err(SHAPE);
        };
        let data = content.quoted().ok_or(SHAPE)?;
        if alignment.is_some_and(|arg| !matches!(arg.int(), Some(0 | 1))) {
            return Err("only left-aligned barcodes are supported");
        }
        // Type "128" packs subsets A, B and C automatically, like the Zetik encoder. Type
        // "128M" takes them from `!` codes in the data: only a lone Start B is read.
        // "EAN13" takes 12 digits and computes the check digit, or 13 digits with it.
        let (symbology, data) = match symbology {
            "128" => (Barcode1dSymbology::Code128Raw, Cow::Borrowed(data)),
            "128M" => match data.strip_prefix(CODE128M_START_B) {
                Some(rest) if !rest.contains('!') => {
                    (Barcode1dSymbology::Code128B, Cow::Borrowed(rest))
                }
                _ => return Err("only a \"128M\" symbol held in subset B (`!104`) is supported"),
            },
            "EAN13" => (Barcode1dSymbology::Ean13, ean13_digits(data)?),
            _ => return Err("only Code 128 (\"128\", \"128M\") and \"EAN13\" are supported"),
        };
        let data = data.as_ref();
        // Readable 1, 2 and 3 align the line left, center and right; Zetik centers it.
        if !(0..=3).contains(&readable) {
            return Err("unknown human-readable line setting");
        }
        if rotation != 0 {
            return Err("rotated barcodes are not supported");
        }
        if !(1..=MAX_MODULE_DOTS).contains(&narrow) || !(1..=MAX_DOTS).contains(&height) {
            return Err("barcode dimensions out of range");
        }
        let (x, y) = self.origin(x, y)?;
        if data.is_empty() || !data.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
            return Err("barcode data must be printable ASCII");
        }
        let symbol = match symbology {
            Barcode1dSymbology::Code128B => encode_code128_b("legacy", data),
            Barcode1dSymbology::Ean13 => encode_ean13("legacy", data),
            _ => encode_code128_raw("legacy", data),
        }
        .map_err(|_| "barcode data cannot be encoded")?;
        let bars = (module_count(&symbol.modules) * narrow, height);
        let hri = if readable == 0 {
            None
        } else {
            let budget = &mut self.raster_budget_dots;
            Some(hri_line(data, narrow, bars, self.profile, budget)?)
        };
        self.elements.push(Element {
            kind: ElementKind::Barcode,
            reverse: false,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Barcode {
                hri,
                x,
                y,
                module_dots: narrow,
                height_dots: height,
                symbology,
                data: data.to_owned(),
                gs1: Vec::new(),
                modules: symbol.modules,
            },
            binding: self.observed_binding(cmd),
        });
        Ok(())
    }

    /// `QRCODE x,y,ecc,cell,mode,rotation,model,mask,"content"`, as a raw QR Code.
    ///
    /// The Zetik encoder draws QR Code model 2 at error correction M and picks the data
    /// mode and the mask itself, so the command must ask for level M, automatic mode and
    /// model M2. The mask setting is not read: it changes which modules are dark, never
    /// the size of the symbol or the data a scanner reads.
    fn apply_qrcode(&mut self, cmd: &LegacyCommand, args: &[Arg]) -> Result<(), &'static str> {
        const SHAPE: &str = "expected x,y,ecc,cell,mode,rotation,model,mask,\"content\"";
        let [
            x,
            y,
            ecc,
            cell,
            mode,
            rotation,
            model,
            _mask @ ..,
            Arg::Quoted(data),
        ] = args
        else {
            return Err(SHAPE);
        };
        if args.len() > 9 {
            return Err(SHAPE);
        }
        let (Some(x), Some(y), Some(cell), Some(rotation)) =
            (x.int(), y.int(), cell.int(), rotation.int())
        else {
            return Err(SHAPE);
        };
        if ecc.bare() != Some("M") {
            return Err("only error correction level M is supported");
        }
        if mode.bare() != Some("A") {
            return Err("only automatic encoding mode (A) is supported");
        }
        // Without a model the printer draws QR Code model 1, which no encoder here draws.
        if model.bare() != Some("M2") {
            return Err("only QR Code model 2 (M2) is supported");
        }
        if rotation != 0 {
            return Err("rotated barcodes are not supported");
        }
        if !(1..=MAX_MODULE_DOTS).contains(&cell) {
            return Err("barcode dimensions out of range");
        }
        let (x, y) = self.origin(x, y)?;
        // Outside ASCII the printer stores code page bytes and the Zetik encoder UTF-8.
        if data.is_empty() || !data.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
            return Err("barcode data must be printable ASCII");
        }
        let symbol = encode_qr_raw("legacy", data).map_err(|_| "barcode data cannot be encoded")?;
        self.elements.push(Element {
            kind: ElementKind::Matrix,
            reverse: false,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Matrix {
                x,
                y,
                module_dots: cell,
                cols: i64::from(symbol.cols),
                symbology: Barcode2dSymbology::QrRaw,
                data: data.clone(),
                gs1: Vec::new(),
                modules: symbol.modules,
            },
            binding: None,
        });
        Ok(())
    }

    /// `DMATRIX x,y,width,height,x<module>[,r0],"content"`, as a raw Data Matrix.
    ///
    /// The Zetik encoder draws the smallest square ECC 200 symbol, as the printer does
    /// when the command fixes neither rows nor columns. The command must give the module
    /// size: without it the printer fits the symbol to the expected area. That area is
    /// not read otherwise, since the symbol starts at its top left corner.
    fn apply_dmatrix(&mut self, cmd: &LegacyCommand, args: &[Arg]) -> Result<(), &'static str> {
        const SHAPE: &str = "expected x,y,width,height,x<module>,\"content\"";
        let [x, y, width, height, options @ .., Arg::Quoted(data)] = args else {
            return Err(SHAPE);
        };
        let (Some(x), Some(y), Some(_), Some(_)) = (x.int(), y.int(), width.int(), height.int())
        else {
            return Err(SHAPE);
        };
        let mut module = None;
        for option in options {
            match option.bare() {
                Some("r0") => {}
                Some(size) if size.starts_with('x') && module.is_none() => {
                    module = Some(size[1..].parse::<i64>().map_err(|_| SHAPE)?);
                }
                Some(turn) if turn.starts_with('r') => {
                    return Err("rotated barcodes are not supported");
                }
                _ => return Err("only the module size (x) option is supported"),
            }
        }
        let Some(module) = module else {
            return Err("a symbol sized by its expected area is not supported");
        };
        if !(1..=MAX_MODULE_DOTS).contains(&module) {
            return Err("barcode dimensions out of range");
        }
        let (x, y) = self.origin(x, y)?;
        // `~` opens a control sequence (FNC1, a character by its code) inside the data.
        if data.is_empty() || !data.bytes().all(|b| (0x20..=0x7D).contains(&b)) {
            return Err("barcode data must be printable ASCII without `~`");
        }
        let symbol =
            encode_datamatrix_raw("legacy", data).map_err(|_| "barcode data cannot be encoded")?;
        self.elements.push(Element {
            kind: ElementKind::Matrix,
            reverse: false,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Matrix {
                x,
                y,
                module_dots: module,
                cols: i64::from(symbol.cols),
                symbology: Barcode2dSymbology::DataMatrixRaw,
                data: data.clone(),
                gs1: Vec::new(),
                modules: symbol.modules,
            },
            binding: None,
        });
        Ok(())
    }

    /// `BITMAP x,y,width_bytes,height,mode,data`, with the data as hexadecimal digits.
    ///
    /// A clear bit is a black dot. Mode 1 adds the black dots to the label and mode 2
    /// inverts the label under them. Mode 0 also whitens the dots under the image, which
    /// equals mode 1 as long as nothing was drawn there.
    fn apply_bitmap(&mut self, cmd: &LegacyCommand, args: &[Arg]) -> Result<(), &'static str> {
        const SHAPE: &str = "expected x,y,width,height,mode,data";
        let [head @ .., Arg::Bare(data)] = args else {
            return Err(SHAPE);
        };
        let Some(&[x, y, width_bytes, height, mode]) = ints(head).as_deref() else {
            return Err(SHAPE);
        };
        let width = width_bytes
            .checked_mul(8)
            .ok_or("dimensions out of range")?;
        if !(1..=MAX_DOTS).contains(&width) || !(1..=MAX_DOTS).contains(&height) {
            return Err("dimensions out of range");
        }
        let (x, y) = self.origin(x, y)?;
        let stride = usize::try_from(width_bytes).map_err(|_| "dimensions out of range")?;
        let rows = usize::try_from(height).map_err(|_| "dimensions out of range")?;
        if stride.checked_mul(rows).and_then(|len| len.checked_mul(2)) != Some(data.len()) {
            return Err("the bitmap data does not have the declared size");
        }
        let (reverse, opaque) = match mode {
            BITMAP_MODE_OVERWRITE => (false, true),
            BITMAP_MODE_OR => (false, false),
            BITMAP_MODE_XOR => (true, false),
            _ => return Err("unknown bitmap mode"),
        };
        let bitmap = decode_bitmap(data, width, stride).ok_or(SHAPE)?;
        self.elements.push(Element {
            kind: ElementKind::Graphic,
            reverse,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Graphic {
                x,
                y,
                bitmap,
                command: BITMAP.to_owned(),
                opaque,
            },
            binding: None,
        });
        Ok(())
    }

    /// Stores the file of a `DOWNLOAD [memory,]"name",size,data` command.
    fn apply_download(&mut self, args: &[Arg]) -> Result<(), &'static str> {
        let ([Arg::Quoted(name), size, Arg::Bare(data)]
        | [Arg::Bare(_), Arg::Quoted(name), size, Arg::Bare(data)]) = args
        else {
            return Err("only a file sent with its size is supported");
        };
        if data.len() > 2 * MAX_STORED_FILE_BYTES {
            return Err("the file is larger than a stored image can be");
        }
        let file = decode_hex(data).ok_or("malformed file data")?;
        if size.int().and_then(|size| usize::try_from(size).ok()) != Some(file.len()) {
            return Err("the file data does not have the declared size");
        }
        self.files.insert(name.to_ascii_uppercase(), file);
        Ok(())
    }

    /// Draws the stored BMP file a `PUTBMP x,y,"name"` command places.
    fn apply_putbmp(&mut self, cmd: &LegacyCommand, args: &[Arg]) -> Result<(), &'static str> {
        let [x, y, Arg::Quoted(name)] = args else {
            return Err("expected x,y,\"file name\"");
        };
        let (x, y) = x.int().zip(y.int()).ok_or("invalid position")?;
        let (x, y) = self.origin(x, y)?;
        let file = self
            .files
            .get(&name.to_ascii_uppercase())
            .ok_or("the file was not stored by this stream")?;
        let bitmap = decode_bmp(file, &mut self.raster_budget_dots)?;
        self.elements.push(Element {
            kind: ElementKind::Graphic,
            reverse: false,
            offset: cmd.offset,
            line: cmd.line,
            shape: Shape::Graphic {
                x,
                y,
                bitmap,
                command: PUTBMP.to_owned(),
                opaque: false,
            },
            binding: None,
        });
        Ok(())
    }
}

/// Reads back the bytes the parser wrote as hexadecimal digits.
fn decode_hex(digits: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = digits.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|&[high, low]| {
            let high = char::from(high).to_digit(16)?;
            let low = char::from(low).to_digit(16)?;
            u8::try_from(high << 4 | low).ok()
        })
        .collect()
}

/// Builds the image of a `BITMAP` command from its hexadecimal data.
///
/// Rows are `stride` bytes long, most significant bit first; a clear bit is a black dot.
fn decode_bitmap(data: &str, width_dots: i64, stride: usize) -> Option<Bitmap1Bit> {
    let rows = data.len() / (2 * stride);
    let mut bitmap =
        Bitmap1Bit::new(u32::try_from(width_dots).ok()?, u32::try_from(rows).ok()?).ok()?;
    let digits = data.as_bytes();
    for (index, &[high, low]) in digits.as_chunks::<2>().0.iter().enumerate() {
        let high = char::from(high).to_digit(16)?;
        let low = char::from(low).to_digit(16)?;
        let byte = high << 4 | low;
        let row = i64::try_from(index / stride).ok()?;
        let left = i64::try_from(index % stride).ok()? * 8;
        for bit in 0..8_i64 {
            if byte & (0x80 >> bit) == 0 {
                bitmap.set_dot(left + bit, row, true);
            }
        }
    }
    Some(bitmap)
}

/// `DIRECTION n[,m]`: the feed direction does not change the label image, mirroring does.
fn apply_direction(args: &[Arg]) -> Result<(), &'static str> {
    match ints(args).as_deref() {
        Some(&[0 | 1] | &[0 | 1, 0]) => Ok(()),
        Some(&[0 | 1, 1]) => Err("mirrored printing is not supported"),
        _ => Err("invalid print direction"),
    }
}
