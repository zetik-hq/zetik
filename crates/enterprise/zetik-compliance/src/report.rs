//! Deterministic ISO 19005-2 (`PDF/A-2b`) compliance report composer and PQC seal.

// Rust guideline compliant 2026-12-10

use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::types::OutputIntentSubtype;
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, TextStr};
use zetik_backends::pdfa::{self, PageBoxUm, TextStyle};
use zetik_backends::{A4_HEIGHT_UM, A4_WIDTH_UM};
use zetik_crypto::{
    CompositeSignature, CompositeSigningKey, CompositeVerifyingKey, Domain, compute_content_hash,
};
use zetik_ir::TextAlign;
use zetik_render::{EmbeddedFontFamily, FontWeight};

use crate::error::ComplianceError;
use crate::manifest::ensure_ml_dsa_suite;

/// Page margin on every side, in micrometers.
const MARGIN_UM: i64 = 20_000;
/// Width available to body text, in micrometers.
const TEXT_WIDTH_UM: i64 = A4_WIDTH_UM - 2 * MARGIN_UM;
/// Lowest edge a body row may reach, in micrometers from the page top.
const CONTENT_BOTTOM_UM: i64 = A4_HEIGHT_UM - MARGIN_UM;

const TITLE_ROW_UM: i64 = 10_000;
const TITLE_GAP_UM: i64 = 2_000;
const HEADING_ROW_UM: i64 = 7_000;
const BODY_ROW_UM: i64 = 5_000;
const FOOTER_TOP_UM: i64 = CONTENT_BOTTOM_UM + 1_000;
const FOOTER_ROW_UM: i64 = 4_000;
const BANNER_ROW_UM: i64 = 8_000;
const TOP_BANNER_TOP_UM: i64 = 6_000;
const BOTTOM_BANNER_TOP_UM: i64 = A4_HEIGHT_UM - 14_000;
/// Banner band gray level in permille (`0.85` white).
const BANNER_GRAY_PERMILLE: u16 = 850;

const FAMILY: EmbeddedFontFamily = EmbeddedFontFamily::Inter;
const TITLE_STYLE: TextStyle = style(FontWeight::Bold, 6_000);
const HEADING_STYLE: TextStyle = style(FontWeight::Bold, 4_500);
const BODY_STYLE: TextStyle = style(FontWeight::Regular, 3_500);
const FOOTER_STYLE: TextStyle = style(FontWeight::Regular, 3_000);
const BANNER_STYLE: TextStyle = style(FontWeight::Bold, 4_000);

/// Most pages one report may span; longer reports are rejected.
pub const MAX_REPORT_PAGES: usize = 500;

/// Flate level shared with the label `PDF/A-2b` backend.
const FLATE_LEVEL: u8 = 6;

const fn style(weight: FontWeight, font_size_um: i64) -> TextStyle {
    TextStyle {
        family: FAMILY,
        weight,
        font_size_um,
    }
}

/// Titled group of report lines.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ReportSection {
    /// Section heading, printed in bold.
    pub heading: String,
    /// Body lines; each wraps at word boundaries to the A4 text width.
    pub lines: Vec<String>,
}

/// Archival compliance report rendered as A4 `PDF/A-2b`.
///
/// Every page carries a `Page n / N` footer. A `banner` prints a gray band with its
/// text at the top and bottom of every page, for example to mark a report as not
/// valid for production.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ComplianceReport {
    /// Document title, printed on page 1 and written to the XMP `dc:title`.
    pub title: String,
    /// Optional non-production watermark banner text.
    pub banner: Option<String>,
    /// Ordered report sections.
    pub sections: Vec<ReportSection>,
}

impl ComplianceReport {
    /// Renders the report into deterministic ISO 19005-2 `PDF/A-2b` bytes.
    ///
    /// The file carries the binary header marker, a Flate-compressed sRGB ICC
    /// `OutputIntent`, an unfiltered XMP packet, and text drawn as filled vector glyph
    /// outlines: it references no font at all, so no Type 1 font either.
    ///
    /// # Errors
    /// Returns [`ComplianceError::InvalidReport`] when the title, a heading, or the
    /// banner is blank, any text holds a control character such as a line break or a
    /// character the embedded Inter font has no glyph for, or the body would span more
    /// than [`MAX_REPORT_PAGES`] pages.
    pub fn to_pdf_a2b(&self) -> Result<Vec<u8>, ComplianceError> {
        self.validate()?;
        let pages = self.layout()?;
        Ok(self.write_pdf(&pages))
    }

    /// Renders the report and seals the bytes under [`Domain::ComplianceReport`].
    ///
    /// # Errors
    /// Returns [`ComplianceError::UnsupportedSuite`] unless `key` is an
    /// `Ed25519 + ML-DSA-65` or `Ed25519 + ML-DSA-87` key, the errors of
    /// [`Self::to_pdf_a2b`], or [`ComplianceError::Crypto`] when signing fails.
    pub fn seal(
        &self,
        key: &CompositeSigningKey,
    ) -> Result<SealedComplianceReport, ComplianceError> {
        ensure_ml_dsa_suite(key.suite())?;
        let pdf = self.to_pdf_a2b()?;
        let signature = key.sign(Domain::ComplianceReport, &pdf)?;
        Ok(SealedComplianceReport { pdf, signature })
    }

    fn validate(&self) -> Result<(), ComplianceError> {
        require_text("title", &self.title, TITLE_STYLE)?;
        if let Some(banner) = &self.banner {
            require_text("banner", banner, BANNER_STYLE)?;
        }
        for section in &self.sections {
            require_text("section heading", &section.heading, HEADING_STYLE)?;
            for line in &section.lines {
                reject_undrawable("section line", line, BODY_STYLE)?;
            }
        }
        Ok(())
    }

    fn layout(&self) -> Result<Vec<Vec<PlacedRow>>, ComplianceError> {
        let mut pages = PageFlow::new();
        pages.place(Row::new(&self.title, TITLE_STYLE, TITLE_ROW_UM), 0)?;
        pages.advance(TITLE_GAP_UM);
        for section in &self.sections {
            pages.place(
                Row::new(&section.heading, HEADING_STYLE, HEADING_ROW_UM),
                BODY_ROW_UM,
            )?;
            for line in &section.lines {
                for wrapped in wrap(line, BODY_STYLE, TEXT_WIDTH_UM) {
                    pages.place(Row::new(&wrapped, BODY_STYLE, BODY_ROW_UM), 0)?;
                }
            }
        }
        Ok(pages.pages)
    }

    fn write_pdf(&self, pages: &[Vec<PlacedRow>]) -> Vec<u8> {
        let mut pdf = Pdf::new();
        pdf.set_version(1, 7);
        pdf.set_binary_marker(&pdfa::PDF_BINARY_MARKER);

        let mut alloc = Ref::new(1);
        let catalog_id = alloc.bump();
        let pages_id = alloc.bump();
        let metadata_id = alloc.bump();
        let icc_id = alloc.bump();

        let icc = compress_to_vec_zlib(&pdfa::srgb_icc_profile(), FLATE_LEVEL);
        let mut icc_stream = pdf.icc_profile(icc_id, &icc);
        icc_stream.n(3).alternate().device_rgb();
        icc_stream.filter(Filter::FlateDecode);
        icc_stream.finish();

        let page_width_pt = pdfa::um_to_points(A4_WIDTH_UM);
        let page_height_pt = pdfa::um_to_points(A4_HEIGHT_UM);
        let total = pages.len();
        let mut page_ids = Vec::with_capacity(total);
        for (index, rows) in pages.iter().enumerate() {
            let footer = format!("Page {} / {total}", index.saturating_add(1));
            let content = self.page_content(rows, &footer);
            let content_id = alloc.bump();
            pdf.stream(content_id, &compress_to_vec_zlib(&content, FLATE_LEVEL))
                .filter(Filter::FlateDecode);

            let leaf_id = alloc.bump();
            let mut page = pdf.page(leaf_id);
            page.parent(pages_id);
            page.media_box(Rect::new(0.0, 0.0, page_width_pt, page_height_pt));
            page.contents(content_id);
            page.resources().finish();
            page.finish();
            page_ids.push(leaf_id);
        }
        let count = i32::try_from(total).unwrap_or(i32::MAX);
        pdf.pages(pages_id).kids(page_ids).count(count);

        let digest = self.digest();
        let xmp = pdfa::pdfa2b_xmp(&digest, &self.title);
        // ISO 19005-2 requires an unfiltered XMP metadata stream.
        pdf.stream(metadata_id, &xmp)
            .pair(Name(b"Type"), Name(b"Metadata"))
            .pair(Name(b"Subtype"), Name(b"XML"));

        let mut catalog = pdf.catalog(catalog_id);
        catalog.pages(pages_id);
        catalog.metadata(metadata_id);
        let mut intents = catalog.output_intents();
        intents
            .push()
            .subtype(OutputIntentSubtype::PDFA)
            .output_condition_identifier(TextStr(pdfa::SRGB_OUTPUT_CONDITION))
            .info(TextStr(pdfa::SRGB_OUTPUT_CONDITION))
            .dest_output_profile(icc_id);
        intents.finish();
        catalog.finish();

        let file_id = digest[..16].to_vec();
        pdf.set_file_id((file_id.clone(), file_id));
        pdf.finish()
    }

    fn page_content(&self, rows: &[PlacedRow], footer: &str) -> Vec<u8> {
        let mut content = Content::new();
        if let Some(banner) = &self.banner {
            for top_um in [TOP_BANNER_TOP_UM, BOTTOM_BANNER_TOP_UM] {
                let band = PageBoxUm {
                    x_um: 0,
                    top_um,
                    width_um: A4_WIDTH_UM,
                    height_um: BANNER_ROW_UM,
                };
                pdfa::fill_rect(&mut content, A4_HEIGHT_UM, band, BANNER_GRAY_PERMILLE);
                pdfa::draw_text_line(
                    &mut content,
                    A4_HEIGHT_UM,
                    band,
                    banner,
                    BANNER_STYLE,
                    TextAlign::Center,
                );
            }
        }
        for placed in rows {
            let bounds = PageBoxUm {
                x_um: MARGIN_UM,
                top_um: placed.top_um,
                width_um: TEXT_WIDTH_UM,
                height_um: placed.row.height_um,
            };
            pdfa::draw_text_line(
                &mut content,
                A4_HEIGHT_UM,
                bounds,
                &placed.row.text,
                placed.row.style,
                TextAlign::Left,
            );
        }
        let footer_box = PageBoxUm {
            x_um: MARGIN_UM,
            top_um: FOOTER_TOP_UM,
            width_um: TEXT_WIDTH_UM,
            height_um: FOOTER_ROW_UM,
        };
        pdfa::draw_text_line(
            &mut content,
            A4_HEIGHT_UM,
            footer_box,
            footer,
            FOOTER_STYLE,
            TextAlign::Center,
        );
        content.finish().to_vec()
    }

    /// Hashes the report content into the 32-byte XMP / trailer `/ID` seed.
    fn digest(&self) -> [u8; 32] {
        let mut payload = b"zetik-compliance-report-v1\0".to_vec();
        push_str(&mut payload, &self.title);
        match &self.banner {
            Some(banner) => {
                payload.push(1);
                push_str(&mut payload, banner);
            }
            None => payload.push(0),
        }
        payload.extend_from_slice(&(self.sections.len() as u64).to_le_bytes());
        for section in &self.sections {
            push_str(&mut payload, &section.heading);
            payload.extend_from_slice(&(section.lines.len() as u64).to_le_bytes());
            for line in &section.lines {
                push_str(&mut payload, line);
            }
        }
        let hash = compute_content_hash(&payload);
        let mut out = [0u8; 32];
        out.copy_from_slice(&hash.as_bytes()[..32]);
        out
    }
}

/// `PDF/A-2b` report bytes paired with their composite PQC seal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedComplianceReport {
    pdf: Vec<u8>,
    signature: CompositeSignature,
}

impl SealedComplianceReport {
    /// Pairs stored report bytes with their stored signature, for verification.
    #[must_use]
    pub const fn from_parts(pdf: Vec<u8>, signature: CompositeSignature) -> Self {
        Self { pdf, signature }
    }

    /// Borrows the exact `PDF/A-2b` bytes covered by the signature.
    #[must_use]
    pub fn pdf_bytes(&self) -> &[u8] {
        &self.pdf
    }

    /// Borrows the composite signature.
    #[must_use]
    pub const fn signature(&self) -> &CompositeSignature {
        &self.signature
    }

    /// Verifies the seal under [`Domain::ComplianceReport`].
    ///
    /// # Errors
    /// Returns [`ComplianceError::UnsupportedSuite`] for a non `ML-DSA` key, or
    /// [`ComplianceError::Crypto`] when either signature half fails.
    pub fn verify(&self, key: &CompositeVerifyingKey) -> Result<(), ComplianceError> {
        ensure_ml_dsa_suite(key.suite())?;
        key.verify(Domain::ComplianceReport, &self.pdf, &self.signature)?;
        Ok(())
    }
}

struct Row {
    text: String,
    style: TextStyle,
    height_um: i64,
}

impl Row {
    fn new(text: &str, style: TextStyle, height_um: i64) -> Self {
        Self {
            text: text.to_owned(),
            style,
            height_um,
        }
    }
}

struct PlacedRow {
    top_um: i64,
    row: Row,
}

/// Stacks rows top to bottom and opens a new page when the next row does not fit.
struct PageFlow {
    pages: Vec<Vec<PlacedRow>>,
    cursor_um: i64,
}

impl PageFlow {
    fn new() -> Self {
        Self {
            pages: vec![Vec::new()],
            cursor_um: MARGIN_UM,
        }
    }

    /// Places `row`, keeping `keep_with_next_um` free below it on the same page.
    ///
    /// Fails as soon as the row would open page [`MAX_REPORT_PAGES`] + 1, so an
    /// oversized body costs no more layout work than the cap.
    fn place(&mut self, row: Row, keep_with_next_um: i64) -> Result<(), ComplianceError> {
        let needed = row.height_um.saturating_add(keep_with_next_um);
        let page_has_rows = self.pages.last().is_some_and(|page| !page.is_empty());
        if page_has_rows && self.cursor_um.saturating_add(needed) > CONTENT_BOTTOM_UM {
            if self.pages.len() >= MAX_REPORT_PAGES {
                return Err(ComplianceError::InvalidReport(format!(
                    "report body exceeds {MAX_REPORT_PAGES} pages"
                )));
            }
            self.pages.push(Vec::new());
            self.cursor_um = MARGIN_UM;
        }
        let top_um = self.cursor_um;
        self.cursor_um = top_um.saturating_add(row.height_um);
        if let Some(page) = self.pages.last_mut() {
            page.push(PlacedRow { top_um, row });
        }
        Ok(())
    }

    fn advance(&mut self, gap_um: i64) {
        self.cursor_um = self.cursor_um.saturating_add(gap_um);
    }
}

/// Greedy word wrap; a word wider than the line is split between characters.
fn wrap(line: &str, style: TextStyle, width_um: i64) -> Vec<String> {
    let fits = |text: &str| pdfa::text_width_um(text, style) <= width_um;
    let mut rows = Vec::new();
    let mut current = String::new();
    for word in line.split(' ') {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        if fits(&candidate) {
            current = candidate;
            continue;
        }
        if !current.is_empty() {
            rows.push(std::mem::take(&mut current));
        }
        for ch in word.chars() {
            current.push(ch);
            if !fits(&current) && current.chars().count() > 1 {
                current.pop();
                rows.push(std::mem::take(&mut current));
                current.push(ch);
            }
        }
    }
    rows.push(current);
    rows
}

fn push_str(payload: &mut Vec<u8>, value: &str) {
    payload.extend_from_slice(&(value.len() as u64).to_le_bytes());
    payload.extend_from_slice(value.as_bytes());
}

fn require_text(field: &str, value: &str, style: TextStyle) -> Result<(), ComplianceError> {
    if value.trim().is_empty() {
        return Err(ComplianceError::InvalidReport(format!("{field} is blank")));
    }
    reject_undrawable(field, value, style)
}

/// Rejects control characters and characters the embedded font cannot draw.
fn reject_undrawable(field: &str, value: &str, style: TextStyle) -> Result<(), ComplianceError> {
    if value.chars().any(char::is_control) {
        return Err(ComplianceError::InvalidReport(format!(
            "{field} contains a control character"
        )));
    }
    if let Some(ch) = pdfa::first_unmapped_char(value, style) {
        return Err(ComplianceError::InvalidReport(format!(
            "{field} contains U+{:04X}, which the embedded Inter font cannot draw",
            u32::from(ch)
        )));
    }
    Ok(())
}
