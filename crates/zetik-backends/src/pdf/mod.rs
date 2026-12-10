//! Pure-Rust vector `PDF/A-2b` (ISO 19005-2) backend via `pdf-writer`.

// Rust guideline compliant 2026-10-09

mod draw;
mod glyphs;
mod icc;
mod xmp;

use std::collections::BTreeSet;

use miniz_oxide::deflate::compress_to_vec_zlib;
use pdf_writer::types::OutputIntentSubtype;
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, TextStr};
use zetik_crypto::compute_content_hash;
use zetik_ir::InkChannel;
use zetik_render::{NM_PER_INCH, NM_PER_UM, QuantizedLabel, rasterize_planes};

use crate::config::{PrintJobConfig, SheetLayout};
use crate::error::BackendError;
use crate::pdf::draw::PendingImageMask;
use crate::pdf::icc::build_srgb_icc_profile;
use crate::pdf::xmp::build_pdfa2b_xmp;

/// Standard PDF binary header comment bytes (all `>= 0x80`) mandated by ISO 19005-2.
const PDF_BINARY_MARKER: [u8; 4] = [0xE2, 0xE3, 0xCF, 0xD3];

/// Exact number of PDF typographic points per international inch (`72 pt = 25.4 mm`).
const PDF_POINTS_PER_INCH: f64 = 72.0;

/// Default Flate compression level balancing speed and compact PDF stream size.
const FLATE_COMPRESSION_LEVEL: u8 = 6;

/// Compiled single-label PDF stream paired with its physical dimensions and embedded images.
struct CompiledLabelStream {
    width_pt: f32,
    height_pt: f32,
    compressed_content: Vec<u8>,
    image_refs: Vec<(String, Ref)>,
}

/// Compiles quantized labels into a deterministic `PDF/A-2b` (ISO 19005-2) byte stream.
pub(crate) fn compile_pdf_a2b(
    labels: &[QuantizedLabel],
    config: &PrintJobConfig,
) -> Result<Vec<u8>, BackendError> {
    let mut pdf = Pdf::new();
    pdf.set_version(1, 7);
    pdf.set_binary_marker(&PDF_BINARY_MARKER);

    let mut alloc = Ref::new(1);
    let catalog_id = alloc.bump();
    let pages_id = alloc.bump();
    let metadata_id = alloc.bump();
    let icc_id = alloc.bump();

    // Embed Flate-compressed sRGB ICC profile for OutputIntent.
    let icc_raw = build_srgb_icc_profile();
    let icc_compressed = compress_to_vec_zlib(&icc_raw, FLATE_COMPRESSION_LEVEL);
    let mut icc_stream = pdf.icc_profile(icc_id, &icc_compressed);
    icc_stream.n(3).alternate().device_rgb();
    icc_stream.filter(Filter::FlateDecode);
    icc_stream.finish();

    let page_ids = if let Some(layout) = config.sheet_layout {
        emit_sheet_layout_pages(&mut pdf, &mut alloc, pages_id, labels, config, layout)?
    } else {
        emit_single_label_pages(&mut pdf, &mut alloc, pages_id, labels, config)?
    };

    // Pages tree.
    let page_count = i32::try_from(page_ids.len()).map_err(|_| BackendError::Encoding {
        backend: "pdf_a2b",
        reason: "page count overflows PDF i32 limit".to_owned(),
    })?;
    pdf.pages(pages_id).kids(page_ids).count(page_count);

    // Deterministic document digest for trailer /ID and XMP DocumentID/InstanceID.
    let doc_digest = compute_job_digest(labels, config);
    let title = format!("Zetik Label {}", labels[0].document_id);
    let xmp_bytes = build_pdfa2b_xmp(&doc_digest, &title);

    // ISO 19005-2 requires the XMP Metadata stream to be unfiltered.
    pdf.stream(metadata_id, &xmp_bytes)
        .pair(Name(b"Type"), Name(b"Metadata"))
        .pair(Name(b"Subtype"), Name(b"XML"));

    // Document catalog with PDF/A-2b OutputIntent and XMP Metadata.
    let mut catalog = pdf.catalog(catalog_id);
    catalog.pages(pages_id);
    catalog.metadata(metadata_id);
    let mut intents = catalog.output_intents();
    intents
        .push()
        .subtype(OutputIntentSubtype::PDFA)
        .output_condition_identifier(TextStr("sRGB IEC61966-2.1"))
        .info(TextStr("sRGB IEC61966-2.1"))
        .dest_output_profile(icc_id);
    intents.finish();
    catalog.finish();

    let file_id_bytes = doc_digest[0..16].to_vec();
    pdf.set_file_id((file_id_bytes.clone(), file_id_bytes));

    Ok(pdf.finish())
}

fn emit_single_label_pages(
    pdf: &mut Pdf,
    alloc: &mut Ref,
    pages_tree_ref: Ref,
    labels: &[QuantizedLabel],
    config: &PrintJobConfig,
) -> Result<Vec<Ref>, BackendError> {
    let apply_offset = config.offset_x_um != 0 || config.offset_y_um != 0;
    let shift_horiz_pt = um_to_pt(config.offset_x_um);
    let shift_vert_pt = -um_to_pt(config.offset_y_um);

    let mut page_ids = Vec::with_capacity(labels.len().saturating_mul(config.copies as usize));
    for label in labels {
        let compiled = compile_label_stream(
            pdf,
            alloc,
            label,
            config.force_full_raster,
            if apply_offset {
                Some((shift_horiz_pt, shift_vert_pt))
            } else {
                None
            },
        )?;

        let content_id = alloc.bump();
        pdf.stream(content_id, &compiled.compressed_content)
            .filter(Filter::FlateDecode);

        for _ in 0..config.copies {
            let page_id = alloc.bump();
            let mut page = pdf.page(page_id);
            page.parent(pages_tree_ref);
            page.media_box(Rect::new(0.0, 0.0, compiled.width_pt, compiled.height_pt));
            page.contents(content_id);
            let mut resources = page.resources();
            if !compiled.image_refs.is_empty() {
                let mut xobjects = resources.x_objects();
                for (name, img_ref) in &compiled.image_refs {
                    xobjects.pair(Name(name.as_bytes()), *img_ref);
                }
                xobjects.finish();
            }
            resources.finish();
            page.finish();

            page_ids.push(page_id);
        }
    }
    Ok(page_ids)
}

fn emit_sheet_layout_pages(
    pdf: &mut Pdf,
    alloc: &mut Ref,
    pages_tree_ref: Ref,
    labels: &[QuantizedLabel],
    config: &PrintJobConfig,
    layout: SheetLayout,
) -> Result<Vec<Ref>, BackendError> {
    let page_width_pt = um_to_pt(layout.page_width_um);
    let page_height_pt = um_to_pt(layout.page_height_um);

    let cols = usize::try_from(layout.columns).map_err(|_| BackendError::Encoding {
        backend: "pdf_a2b",
        reason: "sheet columns overflows usize".to_owned(),
    })?;
    let rows = usize::try_from(layout.rows).map_err(|_| BackendError::Encoding {
        backend: "pdf_a2b",
        reason: "sheet rows overflows usize".to_owned(),
    })?;
    let slots_per_sheet = cols
        .checked_mul(rows)
        .ok_or_else(|| BackendError::Encoding {
            backend: "pdf_a2b",
            reason: "sheet slots per page overflows usize".to_owned(),
        })?;

    // Emit each unique QuantizedLabel once as a reusable Form XObject.
    let mut form_entries: Vec<(String, Ref, f32)> = Vec::with_capacity(labels.len());
    for (idx, label) in labels.iter().enumerate() {
        let compiled = compile_label_stream(pdf, alloc, label, config.force_full_raster, None)?;
        let form_ref = alloc.bump();
        let mut form = pdf.form_xobject(form_ref, &compiled.compressed_content);
        form.bbox(Rect::new(0.0, 0.0, compiled.width_pt, compiled.height_pt));
        form.filter(Filter::FlateDecode);
        let mut resources = form.resources();
        if !compiled.image_refs.is_empty() {
            let mut xobjects = resources.x_objects();
            for (name, img_ref) in &compiled.image_refs {
                xobjects.pair(Name(name.as_bytes()), *img_ref);
            }
            xobjects.finish();
        }
        resources.finish();
        form.finish();

        form_entries.push((format!("Lbl{idx}"), form_ref, compiled.height_pt));
    }

    // Expand copies across the label sequence.
    let copies = usize::try_from(config.copies).map_err(|_| BackendError::Encoding {
        backend: "pdf_a2b",
        reason: "copies overflows usize".to_owned(),
    })?;
    let total_slots = labels
        .len()
        .checked_mul(copies)
        .ok_or_else(|| BackendError::Encoding {
            backend: "pdf_a2b",
            reason: "total sheet slot count overflows usize".to_owned(),
        })?;
    let mut slot_labels = Vec::with_capacity(total_slots);
    for label_idx in 0..labels.len() {
        for _ in 0..copies {
            slot_labels.push(label_idx);
        }
    }

    let mut page_ids = Vec::with_capacity(total_slots.div_ceil(slots_per_sheet));
    for sheet_chunk in slot_labels.chunks(slots_per_sheet) {
        let mut content = Content::new();
        let mut used_forms = BTreeSet::new();

        for (slot_idx, &label_idx) in sheet_chunk.iter().enumerate() {
            let col = i64::try_from(slot_idx % cols).unwrap_or(0);
            let row = i64::try_from(slot_idx / cols).unwrap_or(0);
            let slot_left_um = layout
                .margin_left_um
                .saturating_add(col.saturating_mul(layout.pitch_x_um))
                .saturating_add(config.offset_x_um);
            let slot_top_um = layout
                .margin_top_um
                .saturating_add(row.saturating_mul(layout.pitch_y_um))
                .saturating_add(config.offset_y_um);

            let (ref form_name, _, label_height_pt) = form_entries[label_idx];
            let slot_x_pt = um_to_pt(slot_left_um);
            let slot_bottom_pt = page_height_pt - um_to_pt(slot_top_um) - label_height_pt;

            content.save_state();
            content.transform([1.0, 0.0, 0.0, 1.0, slot_x_pt, slot_bottom_pt]);
            content.x_object(Name(form_name.as_bytes()));
            content.restore_state();
            used_forms.insert(label_idx);
        }

        let raw_content = content.finish();
        let compressed = compress_to_vec_zlib(&raw_content, FLATE_COMPRESSION_LEVEL);
        let content_id = alloc.bump();
        pdf.stream(content_id, &compressed)
            .filter(Filter::FlateDecode);

        let page_id = alloc.bump();
        let mut page = pdf.page(page_id);
        page.parent(pages_tree_ref);
        page.media_box(Rect::new(0.0, 0.0, page_width_pt, page_height_pt));
        page.contents(content_id);
        let mut resources = page.resources();
        if !used_forms.is_empty() {
            let mut xobjects = resources.x_objects();
            for label_idx in used_forms {
                let (ref form_name, form_ref, _) = form_entries[label_idx];
                xobjects.pair(Name(form_name.as_bytes()), form_ref);
            }
            xobjects.finish();
        }
        resources.finish();
        page.finish();

        page_ids.push(page_id);
    }

    Ok(page_ids)
}

fn compile_label_stream(
    pdf: &mut Pdf,
    alloc: &mut Ref,
    label: &QuantizedLabel,
    force_full_raster: bool,
    translation_pt: Option<(f32, f32)>,
) -> Result<CompiledLabelStream, BackendError> {
    let width_pt = dots_to_pt(i64::from(label.width_dots), label.profile.dot_pitch_nm());
    let height_pt = dots_to_pt(i64::from(label.height_dots), label.profile.dot_pitch_nm());

    let mut content = Content::new();
    let mut pending_images = Vec::new();

    if let Some((tx, ty)) = translation_pt {
        content.save_state();
        content.transform([1.0, 0.0, 0.0, 1.0, tx, ty]);
    }

    if force_full_raster {
        let planes = rasterize_planes(label)?;
        let full_rect = (0.0, 0.0, width_pt, height_pt);
        pending_images.push(PendingImageMask {
            name: "Im0".to_owned(),
            bitmap: planes.black,
        });
        draw::place_image_mask(&mut content, "Im0", full_rect, InkChannel::Black);
        if let Some(red) = planes.spot_red {
            pending_images.push(PendingImageMask {
                name: "Im1".to_owned(),
                bitmap: red,
            });
            draw::place_image_mask(&mut content, "Im1", full_rect, InkChannel::SpotRed);
        }
    } else {
        draw::draw_vector_layers(&mut content, label, &mut pending_images);
    }

    if translation_pt.is_some() {
        content.restore_state();
    }

    let raw_content = content.finish();
    let compressed_content = compress_to_vec_zlib(&raw_content, FLATE_COMPRESSION_LEVEL);
    let image_refs = emit_image_masks(pdf, alloc, &pending_images)?;

    Ok(CompiledLabelStream {
        width_pt,
        height_pt,
        compressed_content,
        image_refs,
    })
}

/// Converts integer thermal dots to PDF typographic points (`1 pt = 25,400 / 72 um`).
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "PDF coordinates are f32 points; conversion uses f64 intermediates for full accuracy"
)]
pub(crate) fn dots_to_pt(dots: i64, dot_pitch_nm: i64) -> f32 {
    let nm = (dots as f64) * (dot_pitch_nm as f64);
    (nm * PDF_POINTS_PER_INCH / (NM_PER_INCH as f64)) as f32
}

/// Converts integer micrometers to PDF typographic points (`1 pt = 25,400 / 72 um`).
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "PDF coordinates are f32 points; conversion uses f64 intermediates for full accuracy"
)]
pub(crate) fn um_to_pt(um: i64) -> f32 {
    let nm = (um as f64) * (NM_PER_UM as f64);
    (nm * PDF_POINTS_PER_INCH / (NM_PER_INCH as f64)) as f32
}

fn emit_image_masks(
    pdf: &mut Pdf,
    alloc: &mut Ref,
    images: &[PendingImageMask],
) -> Result<Vec<(String, Ref)>, BackendError> {
    let mut refs = Vec::with_capacity(images.len());
    for img in images {
        let width = i32::try_from(img.bitmap.width_dots()).map_err(|_| BackendError::Encoding {
            backend: "pdf_a2b",
            reason: "image width overflows PDF i32 limit".to_owned(),
        })?;
        let height =
            i32::try_from(img.bitmap.height_dots()).map_err(|_| BackendError::Encoding {
                backend: "pdf_a2b",
                reason: "image height overflows PDF i32 limit".to_owned(),
            })?;
        let compressed = compress_to_vec_zlib(img.bitmap.as_bytes(), FLATE_COMPRESSION_LEVEL);
        let img_ref = alloc.bump();
        let mut xobj = pdf.image_xobject(img_ref, &compressed);
        xobj.width(width)
            .height(height)
            .bits_per_component(1)
            .image_mask(true)
            .decode([1.0, 0.0])
            .filter(Filter::FlateDecode);
        xobj.finish();
        refs.push((img.name.clone(), img_ref));
    }
    Ok(refs)
}

/// Computes a deterministic 32-byte digest prefix from `zetik-crypto`'s SHA-512
/// content hash over the quantized batch and job configuration.
fn compute_job_digest(labels: &[QuantizedLabel], config: &PrintJobConfig) -> [u8; 32] {
    let mut payload = Vec::new();
    payload.extend_from_slice(b"zetik-pdf-a2b-v1\0");
    payload.extend_from_slice(&config.copies.to_le_bytes());
    payload.extend_from_slice(&config.offset_x_um.to_le_bytes());
    payload.extend_from_slice(&config.offset_y_um.to_le_bytes());
    payload.push(u8::from(config.force_full_raster));
    if let Some(layout) = &config.sheet_layout {
        payload.push(1u8);
        payload.extend_from_slice(&layout.page_width_um.to_le_bytes());
        payload.extend_from_slice(&layout.page_height_um.to_le_bytes());
        payload.extend_from_slice(&layout.columns.to_le_bytes());
        payload.extend_from_slice(&layout.rows.to_le_bytes());
        payload.extend_from_slice(&layout.margin_left_um.to_le_bytes());
        payload.extend_from_slice(&layout.margin_top_um.to_le_bytes());
        payload.extend_from_slice(&layout.pitch_x_um.to_le_bytes());
        payload.extend_from_slice(&layout.pitch_y_um.to_le_bytes());
    } else {
        payload.push(0u8);
    }
    for label in labels {
        payload.extend_from_slice(label.document_id.as_bytes());
        payload.extend_from_slice(&label.page_index.to_le_bytes());
        payload.extend_from_slice(&label.total_pages.to_le_bytes());
        payload.extend_from_slice(&label.width_dots.to_le_bytes());
        payload.extend_from_slice(&label.height_dots.to_le_bytes());
        payload.extend_from_slice(&label.profile.dot_pitch_nm().to_le_bytes());
        payload.extend_from_slice(&label.layers.len().to_le_bytes());
        for layer in &label.layers {
            payload.extend_from_slice(layer.layer_id().as_bytes());
            payload.push(0u8);
        }
    }
    let digest = compute_content_hash(&payload);
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest.as_bytes()[..32]);
    out
}
