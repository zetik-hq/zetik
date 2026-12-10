//! Legacy ZPL parser: printer bytes in, positioned commands out.
//!
//! The parser never fails. It splits a byte stream on the ZPL command prefixes (`^` for
//! format commands, `~` for control commands), records where each command starts, and tags
//! each one with its [`SupportLevel`] from the support matrix. Commands outside the matrix
//! are kept in the stream so later stages can report them instead of dropping them.

// Rust guideline compliant 2026-10-09

use serde::{Deserialize, Serialize};

use crate::language::LegacyLanguage;

/// Format command prefix byte.
const CARET: u8 = b'^';
/// Control command prefix byte.
const TILDE: u8 = b'~';

/// How the import pipeline treats one legacy command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportLevel {
    /// The command is interpreted and can become native IR.
    Native,
    /// The command has no effect on the printed dots and is dropped without a report entry.
    Ignored,
    /// The command is outside the support matrix; it is skipped and reported.
    Unsupported,
}

/// One legacy command with its position in the source bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyCommand {
    /// Byte offset of the command prefix (`^` or `~`) in the source.
    pub offset: usize,
    /// One-based source line of the command prefix.
    pub line: u32,
    /// Upper-case command name including its prefix, such as `^FO` or `~HS`.
    pub name: String,
    /// Raw parameter text up to the next command, without line breaks.
    pub params: String,
    /// Support level of the command name in the support matrix.
    pub support: SupportLevel,
}

/// Ordered commands parsed from one legacy byte stream.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LegacyStream {
    /// Language the commands were parsed as.
    #[serde(default)]
    pub language: LegacyLanguage,
    /// Commands in source order.
    pub commands: Vec<LegacyCommand>,
}

impl LegacyStream {
    /// Iterates over the commands that fall outside the support matrix.
    pub fn unsupported(&self) -> impl Iterator<Item = &LegacyCommand> {
        self.commands
            .iter()
            .filter(|c| c.support == SupportLevel::Unsupported)
    }
}

/// Version of the published support matrix.
///
/// Bump it whenever [`support_matrix`] changes: patch for a wording change, minor for a
/// command that gains support, major for a command that loses it. The committed document
/// `docs/migrate/support-matrix.md` carries the same version and is checked against
/// [`support_matrix_markdown`] by the test suite.
pub const SUPPORT_MATRIX_VERSION: &str = "1.16.0";

/// One row of the support matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SupportEntry {
    /// Legacy language of the command: `ZPL` or `TSPL`.
    pub language: &'static str,
    /// Upper-case command name including its prefix, such as `^GB`.
    pub command: &'static str,
    /// How the import pipeline treats the command.
    pub level: SupportLevel,
    /// What is covered, and the limits inside the command.
    pub summary: &'static str,
}

/// [`SupportEntry::language`] of the ZPL II rows.
const ZPL_LABEL: &str = "ZPL";
/// [`SupportEntry::language`] of the TSPL rows.
const TSPL_LABEL: &str = "TSPL";

const fn zpl(command: &'static str, level: SupportLevel, summary: &'static str) -> SupportEntry {
    SupportEntry {
        language: ZPL_LABEL,
        command,
        level,
        summary,
    }
}

const fn tspl(command: &'static str, level: SupportLevel, summary: &'static str) -> SupportEntry {
    SupportEntry {
        language: TSPL_LABEL,
        command,
        level,
        summary,
    }
}

/// The support matrix: the single table the parser tags commands from.
const SUPPORT_MATRIX: &[SupportEntry] = &[
    zpl("^XA", SupportLevel::Native, "Start of the label format."),
    zpl(
        "^XZ",
        SupportLevel::Native,
        "End of the label format. Only the first format of a stream is imported.",
    ),
    zpl("^PW", SupportLevel::Native, "Print width in dots."),
    zpl("^LL", SupportLevel::Native, "Label length in dots."),
    zpl("^LH", SupportLevel::Native, "Label home offset."),
    zpl("^FO", SupportLevel::Native, "Field origin."),
    zpl(
        "^FT",
        SupportLevel::Native,
        "Field typeset: the position names the baseline of a text and the bottom edge of a \
         box, a barcode or a graphic.",
    ),
    zpl("^FD", SupportLevel::Native, "Field data."),
    zpl("^FS", SupportLevel::Native, "Field separator."),
    zpl(
        "^FB",
        SupportLevel::Native,
        "Field block: words wrap at the block width, `\\&` breaks the line, each line becomes \
         a text. Left, center or right alignment, no hanging indent, single spaces.",
    ),
    zpl(
        "^FH",
        SupportLevel::Native,
        "Hexadecimal escapes in field data, decoded as UTF-8 bytes.",
    ),
    zpl(
        "^FR",
        SupportLevel::Native,
        "Reverse field. Native over blank media and over boxes, also as reverse text, and as a \
         box over a text that touches nothing else; otherwise a raster fallback.",
    ),
    zpl(
        "^A",
        SupportLevel::Native,
        "Upright scalable font 0 with equal height and width, drawn with a substitute face.",
    ),
    zpl(
        "^CF",
        SupportLevel::Native,
        "Default font: scalable font 0 with equal height and width.",
    ),
    zpl(
        "^GB",
        SupportLevel::Native,
        "Black box or line with square corners.",
    ),
    zpl(
        "^BY",
        SupportLevel::Native,
        "Barcode module width and height defaults.",
    ),
    zpl(
        "^BC",
        SupportLevel::Native,
        "Upright Code 128 without interpretation line, subset modes N and A. Mode N \
         keeps subset B over runs of digits. Data that opens with Start C and FNC1 (`>;>8`) \
         becomes a GS1-128 barcode.",
    ),
    zpl(
        "^BX",
        SupportLevel::Native,
        "Upright square ECC 200 Data Matrix with an explicit escape character. Data that opens \
         with FNC1 becomes a GS1 Data Matrix barcode.",
    ),
    zpl(
        "^GF",
        SupportLevel::Native,
        "Embedded graphic in ASCII hexadecimal (format A), imported as a graphic layer.",
    ),
    zpl(
        "~DG",
        SupportLevel::Native,
        "Graphic download in ASCII hexadecimal, kept for a later ^XG of the same stream.",
    ),
    zpl(
        "^XG",
        SupportLevel::Native,
        "Recall of a graphic downloaded in the same stream, without magnification.",
    ),
    zpl(
        "^FN",
        SupportLevel::Native,
        "Field number: the field becomes a string variable; ^FD in the field is its sample.",
    ),
    zpl(
        "^SN",
        SupportLevel::Native,
        "Serialization data: the field becomes a counter reference.",
    ),
    zpl(
        "^SF",
        SupportLevel::Native,
        "Serialization of the ^FD data: the field becomes a counter reference.",
    ),
    zpl("^FX", SupportLevel::Ignored, "Comment."),
    zpl(
        "^PQ",
        SupportLevel::Ignored,
        "Print quantity: one label is imported.",
    ),
    zpl(
        "^CI",
        SupportLevel::Ignored,
        "Character set selection: field data is always read as UTF-8. A printer set to \
         another character set prints bytes outside ASCII differently, and the verdict \
         does not show it.",
    ),
    zpl(
        "^PO",
        SupportLevel::Native,
        "Print orientation. `I` turns the whole label half a turn; text and barcodes on \
         such a label are not imported.",
    ),
    zpl(
        "^LR",
        SupportLevel::Native,
        "Label reverse print: every later field is reversed, as with `^FR`.",
    ),
    zpl(
        "^ID",
        SupportLevel::Native,
        "Deletes a graphic stored by `~DG`.",
    ),
    zpl(
        "^PM",
        SupportLevel::Native,
        "Mirror image. Only `N` (off) is supported.",
    ),
    zpl(
        "^JM",
        SupportLevel::Native,
        "Dots per millimeter. Only `A` (the resolution of the print head) is supported.",
    ),
    zpl(
        "^LS",
        SupportLevel::Native,
        "Label shift. Only a shift of 0 is supported.",
    ),
    zpl("^MM", SupportLevel::Ignored, "Print mode after the label."),
    zpl("^MN", SupportLevel::Ignored, "Media tracking."),
    zpl("^MT", SupportLevel::Ignored, "Media type."),
    zpl("^MD", SupportLevel::Ignored, "Print darkness."),
    zpl("^PR", SupportLevel::Ignored, "Print speed."),
    zpl("^JU", SupportLevel::Ignored, "Configuration update."),
    tspl(
        "SIZE",
        SupportLevel::Native,
        "Label width and length, in inches, millimeters or dots.",
    ),
    tspl("REFERENCE", SupportLevel::Native, "Reference point offset."),
    tspl(
        "DIRECTION",
        SupportLevel::Native,
        "Print direction 0 or 1 without mirroring; the label is imported upright.",
    ),
    tspl("CLS", SupportLevel::Native, "Clears the image buffer."),
    tspl(
        "PRINT",
        SupportLevel::Native,
        "End of the label. Only the first label of a stream is imported.",
    ),
    tspl("BAR", SupportLevel::Native, "Black bar."),
    tspl(
        "BOX",
        SupportLevel::Native,
        "Box outline with square corners.",
    ),
    tspl(
        "REVERSE",
        SupportLevel::Native,
        "Reversed area. Native over blank media, over boxes and over a text that touches \
         nothing else, which becomes reverse text; otherwise a raster fallback.",
    ),
    tspl(
        "TEXT",
        SupportLevel::Native,
        "Scalable font \"0\" and bitmap fonts \"1\" to \"5\" with equal multipliers, at 0, 90, \
         180 or 270 degrees. Every font is drawn with a substitute face, bitmap fonts at \
         their cell height.",
    ),
    tspl(
        "BARCODE",
        SupportLevel::Native,
        "Upright Code 128 with automatic subsets (`128`), or held in subset B by a lone \
         `!104` (`128M`), and upright EAN-13 (`EAN13`) of 12 digits, whose check digit is \
         computed, or 13. The human-readable line is written \
         centered in a 2.5 mm band under the bars, whatever its alignment.",
    ),
    tspl(
        "BITMAP",
        SupportLevel::Native,
        "Embedded image, imported as a graphic layer. Modes 0 (OVERWRITE), 1 (OR) and 2 \
         (XOR). In mode 0 the boxes below lose the area of the image.",
    ),
    tspl(
        "DOWNLOAD",
        SupportLevel::Native,
        "Stores a file sent with its size. Only BMP files placed by PUTBMP are used.",
    ),
    tspl(
        "PUTBMP",
        SupportLevel::Native,
        "Draws the black dots of a stored uncompressed 1-bit BMP file, as a graphic layer. \
         The optional color depth and contrast are not supported.",
    ),
    tspl(
        "QRCODE",
        SupportLevel::Native,
        "QR Code model 2 (M2) at error correction M in automatic mode, upright, with \
         printable ASCII data, as a raw QR Code layer. The Zetik encoder picks the mask.",
    ),
    tspl(
        "DMATRIX",
        SupportLevel::Native,
        "Upright square Data Matrix ECC 200 with a given module size (`x`) and printable \
         ASCII data without `~` sequences, as a raw Data Matrix layer.",
    ),
    tspl("GAP", SupportLevel::Ignored, "Gap between labels."),
    tspl("BLINE", SupportLevel::Ignored, "Black mark between labels."),
    tspl("OFFSET", SupportLevel::Ignored, "Feed after each label."),
    tspl("SPEED", SupportLevel::Ignored, "Print speed."),
    tspl("DENSITY", SupportLevel::Ignored, "Print darkness."),
    tspl("SET", SupportLevel::Ignored, "Printer settings."),
    tspl(
        "CODEPAGE",
        SupportLevel::Native,
        "Character set of the commands after it: UTF-8 or 1252 (Windows-1252). Under any \
         other code page, text with a byte outside ASCII is not imported.",
    ),
    tspl("COUNTRY", SupportLevel::Ignored, "Keyboard country code."),
    tspl(
        "SHIFT",
        SupportLevel::Ignored,
        "Vertical print position adjustment.",
    ),
];

/// Returns the support matrix: every command the import pipeline knows.
///
/// A command absent from the matrix is [`SupportLevel::Unsupported`].
#[must_use]
pub const fn support_matrix() -> &'static [SupportEntry] {
    SUPPORT_MATRIX
}

/// Renders the support matrix as the Markdown document published with the product.
///
/// The output is deterministic, so the committed document can be compared byte for byte.
#[must_use]
pub fn support_matrix_markdown() -> String {
    let mut out = format!(
        "# Legacy import support matrix\n\n\
         Version {SUPPORT_MATRIX_VERSION}. Generated from the `zetik-migrate` parser table; \
         do not edit by hand.\n\n\
         - `native`: the command is interpreted. Its element becomes native layers when the \
         document model can express it exactly; otherwise that one element becomes a raster \
         layer covering only its own area (a raster fallback), listed in the import report.\n\
         - `ignored`: the command is dropped without a report entry. The importer and the \
         reference interpreter both leave it out, so it cannot change a verdict. On a real \
         printer it can still change the print: see the coverage column.\n\
         - Any command not listed is unsupported: it is skipped, listed in the import \
         report, and the label is flagged incomplete.\n\n\
         Variable fields (`^FN`, `^SN`, `^SF`) never fall back to raster. No other field \
         becomes a variable in a single import.\n\n\
         | Language | Command | Level | Coverage |\n\
         | --- | --- | --- | --- |\n"
    );
    for entry in SUPPORT_MATRIX {
        let level = match entry.level {
            SupportLevel::Native => "native",
            SupportLevel::Ignored => "ignored",
            SupportLevel::Unsupported => "unsupported",
        };
        let row = [
            "| ",
            entry.language,
            " | `",
            entry.command,
            "` | ",
            level,
            " | ",
            entry.summary,
            " |\n",
        ];
        out.extend(row);
    }
    out
}

/// Returns the support level of an upper-case ZPL command name such as `^GB`.
///
/// The level comes from the ZPL rows of [`support_matrix`]; a name absent from them is
/// unsupported. TSPL command words are looked up with
/// [`tspl_support_level`](crate::tspl_support_level).
#[must_use]
pub fn support_level(name: &str) -> SupportLevel {
    matrix_level(LegacyLanguage::Zpl, name)
}

/// Returns the level the matrix gives the command `name` of `language`.
///
/// Rows of other languages are not considered, so a name two languages share keeps one
/// level per language.
pub(crate) fn matrix_level(language: LegacyLanguage, name: &str) -> SupportLevel {
    let label = match language {
        LegacyLanguage::Zpl => ZPL_LABEL,
        LegacyLanguage::Tspl => TSPL_LABEL,
    };
    SUPPORT_MATRIX
        .iter()
        .find(|entry| entry.language == label && entry.command == name)
        .map_or(SupportLevel::Unsupported, |entry| entry.level)
}

/// Parses legacy ZPL bytes into positioned commands.
///
/// Bytes before the first command prefix are not part of any command and are dropped.
/// Parameter bytes that are not valid UTF-8 are replaced with U+FFFD. Line breaks are
/// removed from parameters; surrounding blanks are trimmed except in field data (`^FD`),
/// where they print.
///
/// # Examples
///
/// ```
/// use zetik_migrate::parse_zpl;
///
/// let stream = parse_zpl(b"^XA^FO10,20^GB100,4,4^FS^XZ");
/// assert_eq!(stream.commands[1].name, "^FO");
/// assert_eq!(stream.commands[1].params, "10,20");
/// assert_eq!(stream.commands[1].offset, 3);
/// ```
#[must_use]
pub fn parse_zpl(bytes: &[u8]) -> LegacyStream {
    let mut commands = Vec::new();
    let mut line = 1_u32;
    let mut scanned = 0_usize;
    let mut idx = 0_usize;

    while idx < bytes.len() {
        if !is_prefix(bytes[idx]) {
            idx += 1;
            continue;
        }
        line = line.saturating_add(count_line_feeds(&bytes[scanned..idx]));
        scanned = idx;

        let name_end = name_end(bytes, idx);
        let params_end = bytes[name_end..]
            .iter()
            .position(|b| is_prefix(*b))
            .map_or(bytes.len(), |rel| name_end + rel);

        let name = String::from_utf8_lossy(&bytes[idx..name_end]).to_ascii_uppercase();
        let raw = String::from_utf8_lossy(&bytes[name_end..params_end]);
        let unbroken: String = raw.chars().filter(|c| !matches!(c, '\r' | '\n')).collect();
        let params = if name == "^FD" {
            unbroken
        } else {
            unbroken.trim().to_owned()
        };
        let support = support_level(&name);
        commands.push(LegacyCommand {
            offset: idx,
            line,
            name,
            params,
            support,
        });
        idx = params_end;
    }

    LegacyStream {
        language: LegacyLanguage::Zpl,
        commands,
    }
}

const fn is_prefix(byte: u8) -> bool {
    byte == CARET || byte == TILDE
}

/// Returns the exclusive end of the command name that starts at `start`.
///
/// Names are the prefix plus two characters, except the font command `^A`, whose second
/// character is a font designator and belongs to the parameters (`^A@` is a distinct name).
fn name_end(bytes: &[u8], start: usize) -> usize {
    let mut end = start + 1;
    while end < bytes.len() && end < start + 3 && !is_prefix(bytes[end]) {
        end += 1;
    }
    let is_font = bytes[start] == CARET
        && bytes
            .get(start + 1)
            .is_some_and(|b| b.eq_ignore_ascii_case(&b'A'))
        && bytes.get(start + 2).is_none_or(|b| *b != b'@');
    if is_font { start + 2 } else { end }
}

fn count_line_feeds(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0, |count: u32, byte| {
        count.saturating_add(u32::from(*byte == b'\n'))
    })
}
