//! RGBA thermal preview rendering and overlay serialization for `zetik-wasm`.

// Rust guideline compliant 2026-10-09

use wasm_bindgen::prelude::wasm_bindgen;
use zetik_ir::LabelDocument;
use zetik_render::{
    BuiltinAssetResolver, DEFAULT_INK_RGBA, DEFAULT_MEDIA_RGBA, prepare_label, rasterize_planes,
};

use crate::error::WasmError;
use crate::options::{
    PreviewOptions, parse_eval_context, parse_options_json, parse_thermal_profile,
};

/// Rendered RGBA thermal preview frame and dot-space overlays for browser `ImageData`.
#[wasm_bindgen]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewFrame {
    width_dots: u32,
    height_dots: u32,
    page_count: u32,
    rgba: Vec<u8>,
    overlays_json: String,
}

#[wasm_bindgen]
impl PreviewFrame {
    /// Returns the rendered frame width in integer thermal dots.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn width_dots(&self) -> u32 {
        self.width_dots
    }

    /// Returns the rendered frame height in integer thermal dots.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn height_dots(&self) -> u32 {
        self.height_dots
    }

    /// Returns the total number of paginated pages produced for this label.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn page_count(&self) -> u32 {
        self.page_count
    }

    /// Returns a cloned RGBA8888 pixel buffer (`Uint8Array` in JavaScript).
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn rgba(&self) -> Vec<u8> {
        self.rgba.clone()
    }

    /// Returns the serialized JSON array of dot-space overlay bounding boxes.
    #[wasm_bindgen(getter)]
    #[must_use]
    pub fn overlays_json(&self) -> String {
        self.overlays_json.clone()
    }
}

impl PreviewFrame {
    /// Returns a zero-copy slice of the RGBA8888 pixel buffer for native callers.
    #[must_use]
    pub fn rgba_bytes(&self) -> &[u8] {
        &self.rgba
    }

    /// Returns a zero-copy string slice of the serialized dot-space overlays JSON.
    #[must_use]
    pub fn overlays_json_str(&self) -> &str {
        &self.overlays_json
    }
}

/// Renders a single paginated thermal label page into an RGBA8888 [`PreviewFrame`].
///
/// Evaluates expressions, performs nanometer Dot-Snapping at the requested DPI (`203`,
/// `300`, or `600`), rasterizes the selected `page_index`, and returns raw RGBA pixels
/// alongside dot-space Quiet Zone and layer overlay boxes.
///
/// # Errors
/// Returns [`WasmError`] if any JSON input is invalid, `page_index` is out of range,
/// thermal quantification or rasterization fails, or overlay serialization fails.
pub fn render_preview_rgba_inner(
    doc_json: &str,
    data_json: &str,
    options_json: &str,
) -> Result<PreviewFrame, WasmError> {
    let doc = LabelDocument::from_json(doc_json).map_err(|err| WasmError::InvalidDocumentJson {
        reason: err.to_string(),
    })?;
    let opts: PreviewOptions = parse_options_json(options_json)?;
    let profile = parse_thermal_profile(opts.dpi)?;
    let ctx = parse_eval_context(
        data_json,
        opts.reference_date.as_deref(),
        opts.holiday_country.as_deref(),
    )?;

    let resolver = BuiltinAssetResolver::new(profile);
    let pages = prepare_label(&doc, &ctx, profile, &resolver)?;
    let page_count = u32::try_from(pages.len()).unwrap_or(u32::MAX);

    let page_idx = usize::try_from(opts.page_index).map_err(|_| WasmError::InvalidPageIndex {
        requested: opts.page_index,
        page_count,
    })?;
    let page = pages.get(page_idx).ok_or(WasmError::InvalidPageIndex {
        requested: opts.page_index,
        page_count,
    })?;

    // Spot-red dots show as `#D62828` over the black plane.
    let planes = rasterize_planes(page)?;
    let ink = opts.ink_rgba.unwrap_or(DEFAULT_INK_RGBA);
    let media = opts.media_rgba.unwrap_or(DEFAULT_MEDIA_RGBA);
    let rgba = planes.to_rgba_with_colors(ink, media);
    let bitmap = planes.black;

    let overlays_json =
        serde_json::to_string(&page.overlays).map_err(|err| WasmError::Serialization {
            reason: err.to_string(),
        })?;

    Ok(PreviewFrame {
        width_dots: bitmap.width_dots(),
        height_dots: bitmap.height_dots(),
        page_count,
        rgba,
        overlays_json,
    })
}
