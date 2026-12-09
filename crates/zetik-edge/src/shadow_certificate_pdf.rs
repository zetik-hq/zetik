//! PDF rendering of an optical equivalence certificate.
//!
//! The layout is fixed: a first page with the header fields and the totals, one page
//! per label structure with its sample rasters and layer table, then the `SHA-256`
//! annex. Text uses the standard PDF fonts, so nothing is embedded and the output
//! depends only on the certificate model and the sample rasters.
//!
//! Text streams are left uncompressed: the document stays searchable with plain tools.
//! Characters outside Latin-1 are printed as `?`.

// Rust guideline compliant 2026-10-09

use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};
use zetik_migrate::{Certificate, CertificateStructure, Equivalence, LayerResult};
use zetik_render::Bitmap1Bit;

/// A4 page width in points.
const PAGE_WIDTH: f32 = 595.0;
/// A4 page height in points.
const PAGE_HEIGHT: f32 = 842.0;
/// Margin on every side of a page, in points.
const MARGIN: f32 = 40.0;
/// Lowest baseline of body text; the footer sits below it.
const BOTTOM: f32 = 56.0;

const REGULAR: Name<'static> = Name(b"F1");
const BOLD: Name<'static> = Name(b"F2");
const MONO: Name<'static> = Name(b"F3");

/// Characters of body text that fit on one line.
const BODY_COLUMNS: usize = 96;
/// Characters of monospaced table text that fit on one line.
const TABLE_COLUMNS: usize = 120;

/// Largest width of one sample image, in points.
const IMAGE_BOX_WIDTH: f32 = 163.0;
/// Largest height of one sample image, in points.
const IMAGE_BOX_HEIGHT: f32 = 250.0;
/// Horizontal gap between two sample images, in points.
const IMAGE_GAP: f32 = 13.0;

/// Zlib level of the image streams.
const FLATE_LEVEL: u8 = 6;

/// Palette of the difference overlay: white, dark gray, red, blue.
pub(crate) const OVERLAY_PALETTE: [u8; 12] = [
    0xFF, 0xFF, 0xFF, 0x40, 0x40, 0x40, 0xD0, 0x20, 0x20, 0x20, 0x40, 0xD0,
];

/// Legend of the difference overlay.
const OVERLAY_LEGEND: &str = "Difference overlay: dark gray = both rasters, red = reference raster only, blue = Zetik raster only.";

/// Sample rasters of one label structure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SampleRasters {
    /// Index of the label structure in the certificate.
    pub(crate) structure: u32,
    /// Reference raster drawn by the legacy interpreter.
    pub(crate) reference: Option<Bitmap1Bit>,
    /// Raster of the imported document drawn by the Zetik engine.
    pub(crate) zetik: Option<Bitmap1Bit>,
    /// Why a raster is missing, in plain words.
    pub(crate) note: Option<String>,
}

/// Difference overlay of two rasters, two bits per dot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Overlay {
    /// Width in dots.
    pub(crate) width: u32,
    /// Height in dots.
    pub(crate) height: u32,
    /// Palette indexes into [`OVERLAY_PALETTE`], MSB first, rows byte-aligned.
    pub(crate) data: Vec<u8>,
}

/// Overlays two rasters on a canvas that holds both.
///
/// Index 0 is blank media, 1 a dot both rasters heat, 2 a dot only the reference
/// heats, and 3 a dot only the Zetik raster heats.
pub(crate) fn difference_overlay(reference: &Bitmap1Bit, zetik: &Bitmap1Bit) -> Overlay {
    let width = reference.width_dots().max(zetik.width_dots());
    let height = reference.height_dots().max(zetik.height_dots());
    let stride = usize::try_from(width.div_ceil(4)).unwrap_or(0);
    let rows = usize::try_from(height).unwrap_or(0);
    let mut data = vec![0_u8; stride.saturating_mul(rows)];
    for (row, y) in data.chunks_exact_mut(stride.max(1)).zip(0_i64..) {
        for (x, column) in (0..i64::from(width)).zip(0_usize..) {
            let index: u8 = match (reference.get_dot(x, y), zetik.get_dot(x, y)) {
                (false, false) => continue,
                (true, true) => 1,
                (true, false) => 2,
                (false, true) => 3,
            };
            if let Some(byte) = row.get_mut(column / 4) {
                *byte |= index << (6 - 2 * (column % 4));
            }
        }
    }
    Overlay {
        width,
        height,
        data,
    }
}

/// Samples of one image `XObject`, before compression.
enum ImageSamples<'a> {
    /// One bit per dot, 1 = black.
    Mono(&'a Bitmap1Bit),
    /// Two bits per dot, indexed into [`OVERLAY_PALETTE`].
    Indexed(Overlay),
}

impl ImageSamples<'_> {
    /// Width and height in dots.
    fn size(&self) -> (u32, u32) {
        match self {
            Self::Mono(bitmap) => (bitmap.width_dots(), bitmap.height_dots()),
            Self::Indexed(overlay) => (overlay.width, overlay.height),
        }
    }
}

struct PendingImage<'a> {
    id: Ref,
    samples: ImageSamples<'a>,
}

struct Page {
    content: Content,
    images: Vec<(String, Ref)>,
}

/// Flowing page layout: text runs down the page and continues on a new one.
struct Layout {
    pages: Vec<Page>,
    y: f32,
}

impl Layout {
    fn new() -> Self {
        let mut layout = Self {
            pages: Vec::new(),
            y: 0.0,
        };
        layout.new_page();
        layout
    }

    fn new_page(&mut self) {
        self.pages.push(Page {
            content: Content::new(),
            images: Vec::new(),
        });
        self.y = PAGE_HEIGHT - MARGIN;
    }

    fn gap(&mut self, height: f32) {
        self.y -= height;
    }

    /// Writes one line of text and moves down by its leading.
    fn line(&mut self, font: Name<'_>, size: f32, text: &str) {
        let leading = size * 1.35;
        if self.y - leading < BOTTOM {
            self.new_page();
        }
        self.y -= leading;
        let y = self.y;
        if let Some(page) = self.pages.last_mut() {
            show_text(&mut page.content, font, size, MARGIN, y, text);
        }
    }

    /// Writes text wrapped at `columns` characters.
    fn paragraph(&mut self, font: Name<'_>, size: f32, columns: usize, text: &str) {
        for line in wrap(text, columns) {
            self.line(font, size, &line);
        }
    }

    fn field(&mut self, label: &str, value: &str) {
        self.paragraph(REGULAR, 10.0, BODY_COLUMNS, &format!("{label}: {value}"));
    }
}

fn show_text(content: &mut Content, font: Name<'_>, size: f32, x: f32, y: f32, text: &str) {
    content
        .begin_text()
        .set_font(font, size)
        .next_line(x, y)
        .show(Str(&latin1(text)))
        .end_text();
}

/// Encodes text for the standard fonts; other characters become `?`.
fn latin1(text: &str) -> Vec<u8> {
    text.chars()
        .map(|c| match u32::from(c) {
            code @ (0x20..=0x7E | 0xA0..=0xFF) => u8::try_from(code).unwrap_or(b'?'),
            _ => b'?',
        })
        .collect()
}

/// Splits text into lines of at most `columns` characters, at spaces when possible.
fn wrap(text: &str, columns: usize) -> Vec<String> {
    let columns = columns.max(1);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut width = 0_usize;
    for word in text.split_whitespace() {
        let mut rest: Vec<char> = word.chars().collect();
        loop {
            let separator = usize::from(width > 0);
            if width + separator + rest.len() <= columns {
                if separator == 1 {
                    current.push(' ');
                }
                current.extend(rest.iter());
                width += separator + rest.len();
                break;
            }
            if width > 0 {
                lines.push(std::mem::take(&mut current));
                width = 0;
                continue;
            }
            // A single word longer than the line: cut it.
            let tail = rest.split_off(columns);
            lines.push(rest.iter().collect());
            rest = tail;
        }
    }
    if !current.is_empty() || lines.is_empty() {
        lines.push(current);
    }
    lines
}

/// Verdict in the words of the certificate.
pub(crate) const fn outcome_words(outcome: Equivalence) -> &'static str {
    match outcome {
        Equivalence::Equivalent => "equivalent",
        Equivalence::NotEquivalent => "not equivalent",
        Equivalence::Incomplete => "incomplete",
    }
}

/// Serialized name of a model enum, such as `text_box`.
fn wire_name<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn points(dots: u32) -> f32 {
    f32::from(u16::try_from(dots).unwrap_or(u16::MAX))
}

/// Renders a certificate and its sample rasters to PDF.
///
/// A structure without an entry in `samples` gets its page without images.
pub(crate) fn render_certificate_pdf(
    certificate: &Certificate,
    samples: &[SampleRasters],
) -> Vec<u8> {
    let mut alloc = Ref::new(1);
    let catalog_id = alloc.bump();
    let page_tree_id = alloc.bump();
    let info_id = alloc.bump();
    let fonts = [
        (REGULAR, Name(b"Helvetica"), alloc.bump()),
        (BOLD, Name(b"Helvetica-Bold"), alloc.bump()),
        (MONO, Name(b"Courier"), alloc.bump()),
    ];

    let mut layout = Layout::new();
    let mut images: Vec<PendingImage<'_>> = Vec::new();
    summary_page(&mut layout, certificate);
    for structure in &certificate.structures {
        let rasters = samples.iter().find(|s| s.structure == structure.index);
        structure_page(
            &mut layout,
            certificate,
            structure,
            rasters,
            &mut alloc,
            &mut images,
        );
    }
    annex_pages(&mut layout, certificate);

    let mut pdf = Pdf::new();
    pdf.catalog(catalog_id).pages(page_tree_id);
    pdf.document_info(info_id)
        .title(TextStr("Optical equivalence certificate"))
        .producer(TextStr("Zetik"));
    for (_, base_font, id) in &fonts {
        pdf.type1_font(*id)
            .base_font(*base_font)
            .encoding_predefined(Name(b"WinAnsiEncoding"));
    }

    let page_count = layout.pages.len();
    let page_ids: Vec<Ref> = layout.pages.iter().map(|_| alloc.bump()).collect();
    pdf.pages(page_tree_id)
        .kids(page_ids.iter().copied())
        .count(i32::try_from(page_count).unwrap_or(i32::MAX));
    for ((mut page, page_id), number) in layout.pages.into_iter().zip(page_ids).zip(1_usize..) {
        let footer = format!(
            "Optical equivalence certificate - campaign {} - page {number} of {page_count}",
            certificate.scope.campaign_id
        );
        show_text(&mut page.content, REGULAR, 7.0, MARGIN, 30.0, &footer);
        let content_id = alloc.bump();
        pdf.stream(content_id, &page.content.finish());

        let mut writer = pdf.page(page_id);
        writer
            .parent(page_tree_id)
            .media_box(Rect::new(0.0, 0.0, PAGE_WIDTH, PAGE_HEIGHT))
            .contents(content_id);
        let mut resources = writer.resources();
        let mut font_dict = resources.fonts();
        for (name, _, id) in &fonts {
            font_dict.pair(*name, *id);
        }
        font_dict.finish();
        if !page.images.is_empty() {
            let mut x_objects = resources.x_objects();
            for (name, id) in &page.images {
                x_objects.pair(Name(name.as_bytes()), *id);
            }
        }
    }

    for image in &images {
        write_image(&mut pdf, image);
    }
    pdf.finish()
}

fn write_image(pdf: &mut Pdf, image: &PendingImage<'_>) {
    match &image.samples {
        ImageSamples::Mono(bitmap) => {
            let data = compress_to_vec_zlib(bitmap.as_bytes(), FLATE_LEVEL);
            let mut object = pdf.image_xobject(image.id, &data);
            object.filter(Filter::FlateDecode);
            object
                .width(i32::try_from(bitmap.width_dots()).unwrap_or(i32::MAX))
                .height(i32::try_from(bitmap.height_dots()).unwrap_or(i32::MAX))
                .bits_per_component(1)
                // A set bit is a heated dot: map 1 to black.
                .decode([1.0, 0.0]);
            object.color_space().device_gray();
        }
        ImageSamples::Indexed(overlay) => {
            let data = compress_to_vec_zlib(&overlay.data, FLATE_LEVEL);
            let mut object = pdf.image_xobject(image.id, &data);
            object.filter(Filter::FlateDecode);
            object
                .width(i32::try_from(overlay.width).unwrap_or(i32::MAX))
                .height(i32::try_from(overlay.height).unwrap_or(i32::MAX))
                .bits_per_component(2);
            object
                .color_space()
                .indexed(Name(b"DeviceRGB"), 3, &OVERLAY_PALETTE);
        }
    }
}

fn summary_page(layout: &mut Layout, certificate: &Certificate) {
    let scope = &certificate.scope;
    let totals = &certificate.totals;
    layout.line(BOLD, 18.0, "Optical equivalence certificate");
    layout.gap(6.0);
    if certificate.is_certified() {
        layout.line(
            BOLD,
            13.0,
            "CERTIFIED: every capture of this campaign is equivalent.",
        );
    } else {
        layout.line(
            BOLD,
            13.0,
            "Equivalence is not established for every capture of this campaign.",
        );
    }
    layout.gap(4.0);
    layout.paragraph(REGULAR, 9.0, 106, &certificate.attestation);

    layout.gap(10.0);
    layout.line(BOLD, 12.0, "Campaign");
    layout.field("Campaign", &scope.campaign_name);
    layout.field("Campaign identifier", &scope.campaign_id);
    layout.field("Site", &scope.site);
    layout.field("Opened", &scope.opened_at);
    layout.field("Closed", &scope.closed_at);
    layout.field("Issued", &scope.issued_at);

    layout.gap(10.0);
    layout.line(BOLD, 12.0, "Comparison");
    layout.field("Engine version", &certificate.engine_version);
    layout.field(
        "Support matrix version",
        &certificate.support_matrix_version,
    );
    let densities: Vec<String> = certificate.dpi.iter().map(u32::to_string).collect();
    layout.field(
        "Print density",
        &if densities.is_empty() {
            "none".to_owned()
        } else {
            format!("{} dpi", densities.join(", "))
        },
    );
    layout.field(
        "Tolerances in dots",
        &format!(
            "shapes {}, text bounding boxes {}",
            certificate.tolerances.shape_dots, certificate.tolerances.text_dots
        ),
    );
    layout.field("Text rule", &certificate.text_rule);

    layout.gap(10.0);
    layout.line(BOLD, 12.0, "Totals");
    layout.field("Captures", &totals.captures.to_string());
    layout.field("Label structures", &totals.label_structures.to_string());
    layout.field("Equivalent", &totals.equivalent.to_string());
    layout.field("Not equivalent", &totals.not_equivalent.to_string());
    layout.field("Incomplete", &totals.incomplete.to_string());

    layout.gap(10.0);
    layout.line(BOLD, 12.0, "Shadow sinks");
    if scope.sinks.is_empty() {
        layout.line(REGULAR, 10.0, "No shadow sink was declared.");
    }
    for sink in &scope.sinks {
        layout.paragraph(
            REGULAR,
            10.0,
            BODY_COLUMNS,
            &format!(
                "{} - TCP port {} - {} dpi - {}",
                sink.name, sink.tcp_port, sink.dpi, sink.language
            ),
        );
    }
}

fn structure_page<'a>(
    layout: &mut Layout,
    certificate: &Certificate,
    structure: &CertificateStructure,
    rasters: Option<&'a SampleRasters>,
    alloc: &mut Ref,
    images: &mut Vec<PendingImage<'a>>,
) {
    layout.new_page();
    layout.line(
        BOLD,
        14.0,
        &format!(
            "Label structure {} of {}",
            structure.index, certificate.totals.label_structures
        ),
    );
    layout.gap(4.0);
    layout.field("Language", &structure.language.to_string());
    layout.field("Print density", &format!("{} dpi", structure.dpi));
    layout.field(
        "Captures covered",
        &format!(
            "{} - equivalent {}, not equivalent {}, incomplete {}",
            structure.captures,
            structure.equivalent,
            structure.not_equivalent,
            structure.incomplete
        ),
    );
    layout.field("Sample capture SHA-256", &structure.sample_sha256);
    layout.field(
        "Sample capture verdict",
        outcome_words(structure.sample_outcome),
    );
    layout.gap(8.0);

    sample_images(layout, structure, rasters, alloc, images);
    if let Some(note) = rasters.and_then(|r| r.note.as_deref()) {
        layout.paragraph(REGULAR, 9.0, 106, &format!("Sample rasters: {note}"));
    } else if rasters.is_none() {
        layout.line(REGULAR, 9.0, "Sample rasters: not available.");
    }

    layout.gap(8.0);
    layout.line(BOLD, 11.0, "Layer table of the sample capture");
    if structure.sample_layers.is_empty() {
        layout.line(REGULAR, 9.0, "No layer was compared.");
        return;
    }
    layout.line(
        MONO,
        7.0,
        &format!(
            "{:>4}  {:<13} {:<13} {:>5}  {:<6}  detail",
            "#", "kind", "rule", "line", "result"
        ),
    );
    for (layer, number) in structure.sample_layers.iter().zip(1_u32..) {
        layer_row(layout, number, layer);
    }
}

fn layer_row(layout: &mut Layout, number: u32, layer: &LayerResult) {
    let head = format!(
        "{number:>4}  {:<13} {:<13} {:>5}  {:<6}  ",
        wire_name(&layer.kind),
        wire_name(&layer.rule),
        layer.line,
        if layer.passed { "pass" } else { "fail" },
    );
    let indent = head.chars().count();
    let detail = wrap(&layer.detail, TABLE_COLUMNS.saturating_sub(indent));
    for (index, part) in detail.iter().enumerate() {
        if index == 0 {
            layout.line(MONO, 7.0, &format!("{head}{part}"));
        } else {
            layout.line(MONO, 7.0, &format!("{:indent$}{part}", ""));
        }
    }
}

/// Places the reference raster, the Zetik raster and their overlay side by side.
fn sample_images<'a>(
    layout: &mut Layout,
    structure: &CertificateStructure,
    rasters: Option<&'a SampleRasters>,
    alloc: &mut Ref,
    images: &mut Vec<PendingImage<'a>>,
) {
    let Some(rasters) = rasters else {
        return;
    };
    let overlay = match (&rasters.reference, &rasters.zetik) {
        (Some(reference), Some(zetik)) => Some(difference_overlay(reference, zetik)),
        _ => None,
    };
    let columns: [(&str, Option<ImageSamples<'a>>); 3] = [
        (
            "Reference raster",
            rasters.reference.as_ref().map(ImageSamples::Mono),
        ),
        (
            "Zetik raster",
            rasters.zetik.as_ref().map(ImageSamples::Mono),
        ),
        ("Difference overlay", overlay.map(ImageSamples::Indexed)),
    ];
    if columns.iter().all(|(_, image)| image.is_none()) {
        return;
    }

    layout.gap(12.0);
    let caption_y = layout.y;
    let top = caption_y - 6.0;
    let mut lowest = top;
    let mut x = MARGIN;
    for (slot, (caption, image)) in columns.into_iter().enumerate() {
        let Some(page) = layout.pages.last_mut() else {
            return;
        };
        show_text(&mut page.content, BOLD, 9.0, x, caption_y, caption);
        if let Some(samples) = image {
            let (width, height) = samples.size();
            let (w, h) = (points(width).max(1.0), points(height).max(1.0));
            let scale = (IMAGE_BOX_WIDTH / w).min(IMAGE_BOX_HEIGHT / h);
            let (drawn_w, drawn_h) = (w * scale, h * scale);
            let name = format!("S{}I{slot}", structure.index);
            let id = alloc.bump();
            page.content
                .save_state()
                .transform([drawn_w, 0.0, 0.0, drawn_h, x, top - drawn_h])
                .x_object(Name(name.as_bytes()))
                .restore_state();
            page.content
                .save_state()
                .set_line_width(0.3)
                .rect(x, top - drawn_h, drawn_w, drawn_h)
                .stroke()
                .restore_state();
            page.images.push((name, id));
            images.push(PendingImage { id, samples });
            lowest = lowest.min(top - drawn_h);
        } else {
            show_text(
                &mut page.content,
                REGULAR,
                8.0,
                x,
                top - 12.0,
                "not available",
            );
            lowest = lowest.min(top - 16.0);
        }
        x += IMAGE_BOX_WIDTH + IMAGE_GAP;
    }
    layout.y = lowest - 4.0;
    layout.line(REGULAR, 8.0, OVERLAY_LEGEND);
}

#[cfg(test)]
mod tests {
    use zetik_migrate::{
        CertificateCapture, CertificateScope, Tolerances, build_certificate, parse_zpl,
    };

    use super::*;

    fn certificate(outcomes: &[Equivalence]) -> Certificate {
        let scope = CertificateScope {
            campaign_id: "shc-1".to_owned(),
            campaign_name: "Line 4 homologation".to_owned(),
            site: "site-lyon".to_owned(),
            opened_at: "2026-12-01T00:00:00.000Z".to_owned(),
            closed_at: "2026-12-09T00:00:00.000Z".to_owned(),
            issued_at: "2026-12-09T00:00:01.000Z".to_owned(),
            sinks: Vec::new(),
        };
        let captures = outcomes
            .iter()
            .zip('a'..)
            .map(|(&outcome, hash)| CertificateCapture {
                sha256: hash.to_string().repeat(64),
                captured_at: "2026-12-02T00:00:00.000Z".to_owned(),
                dpi: 203,
                outcome,
                stream: parse_zpl(b"^XA^FO20,20^GB100,4,4^FS^XZ"),
            })
            .collect();
        build_certificate(scope, Tolerances::default(), captures)
    }

    fn says_certified(pdf: &[u8]) -> bool {
        String::from_utf8_lossy(pdf)
            .to_lowercase()
            .contains("certified")
    }

    #[test]
    fn pdf_says_certified_when_every_capture_is_equivalent() {
        let pdf = render_certificate_pdf(
            &certificate(&[Equivalence::Equivalent, Equivalence::Equivalent]),
            &[],
        );
        assert!(says_certified(&pdf));
    }

    #[test]
    fn one_not_equivalent_capture_removes_certified_from_the_pdf() {
        let pdf = render_certificate_pdf(
            &certificate(&[Equivalence::Equivalent, Equivalence::NotEquivalent]),
            &[],
        );
        assert!(!says_certified(&pdf));
        let text = String::from_utf8_lossy(&pdf);
        assert!(text.contains("Not equivalent: 1"));
        assert!(
            text.contains(&"b".repeat(64)),
            "the annex lists the capture"
        );
    }

    #[test]
    fn annex_continues_on_new_pages_and_lists_every_capture() {
        let outcomes = vec![Equivalence::Equivalent; 200];
        let mut model = certificate(&outcomes);
        // 200 distinct digests: the helper only has 26 letters.
        for (entry, number) in model.annex.iter_mut().zip(0_u32..) {
            entry.sha256 = format!("{number:064x}");
        }
        let pdf = render_certificate_pdf(&model, &[]);
        let text = String::from_utf8_lossy(&pdf);
        for number in [0_u32, 99, 199] {
            assert!(text.contains(&format!("{number:064x}")), "capture {number}");
        }
        // Summary, one structure, and an annex of 200 lines that needs three pages.
        assert!(text.contains("page 5 of 5"), "annex did not paginate");
    }

    #[test]
    #[expect(clippy::expect_used, reason = "a 4 by 1 raster is always valid")]
    fn overlay_colors_the_dots_only_one_raster_heats() {
        let mut reference = Bitmap1Bit::new(4, 1).expect("raster");
        let mut zetik = Bitmap1Bit::new(4, 1).expect("raster");
        reference.set_dot(1, 0, true);
        reference.set_dot(2, 0, true);
        zetik.set_dot(1, 0, true);
        zetik.set_dot(3, 0, true);

        let overlay = difference_overlay(&reference, &zetik);

        // Blank, both, reference only, Zetik only: 00 01 10 11.
        assert_eq!((overlay.width, overlay.height), (4, 1));
        assert_eq!(overlay.data, [0b0001_1011]);
    }
}

fn annex_pages(layout: &mut Layout, certificate: &Certificate) {
    layout.new_page();
    layout.line(BOLD, 14.0, "Annex: SHA-256 of every capture");
    layout.gap(4.0);
    layout.line(
        REGULAR,
        9.0,
        &format!(
            "{} capture(s), in recording order.",
            certificate.totals.captures
        ),
    );
    layout.gap(4.0);
    for (entry, number) in certificate.annex.iter().zip(1_u64..) {
        layout.line(
            MONO,
            6.5,
            &format!(
                "{number:>6}  {}  {}  {:<14}  structure {}",
                entry.sha256,
                entry.captured_at,
                outcome_words(entry.outcome),
                entry.structure
            ),
        );
    }
}
