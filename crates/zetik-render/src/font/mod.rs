//! Embedded Latin-extended font families and deterministic integer glyph rasterization.

// Rust guideline compliant 2026-10-09

mod rasterizer;

use serde::{Deserialize, Serialize};
use skrifa::FontRef;
use skrifa::MetadataProvider;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::DrawSettings;
use skrifa::raw::TableProvider;

use crate::error::RenderError;
use crate::profile::ThermalHeadProfile;

#[doc(inline)]
pub use rasterizer::RasterizedGlyph;

use rasterizer::{IntegerOutlinePen, em_sub_from_um, font_units_to_dots_round};

static INTER_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
static INTER_BOLD: &[u8] = include_bytes!("../../assets/fonts/Inter-Bold.ttf");
static JETBRAINS_MONO_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf");
static JETBRAINS_MONO_BOLD: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Bold.ttf");
static LIBERATION_SANS_NARROW_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/LiberationSansNarrow-Regular.ttf");
static LIBERATION_SANS_NARROW_BOLD: &[u8] =
    include_bytes!("../../assets/fonts/LiberationSansNarrow-Bold.ttf");
static OCRB_REGULAR: &[u8] = include_bytes!("../../assets/fonts/OCRB-Regular.otf");

/// Font weight used for embedded typography and EU INCO allergen emphasis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FontWeight {
    /// Standard regular font weight.
    #[default]
    Regular,
    /// Bold font weight (uses dedicated bold face or deterministic stroke dilation for OCR-B).
    Bold,
}

/// One of the four offline embedded font families shipped inside `zetik-render`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddedFontFamily {
    /// Inter sans-serif family (SIL OFL-1.1, Latin-extended subset).
    Inter,
    /// `JetBrains` Mono fixed-width family (SIL OFL-1.1, Latin-extended subset).
    JetBrainsMono,
    /// Liberation Sans Narrow condensed sans-serif family (GPL-2 + Font Exception).
    LiberationSansNarrow,
    /// ISO 1073-2 OCR-B machine-readable family (Public Domain / Permissive).
    OcrB,
}

impl EmbeddedFontFamily {
    /// Returns all four embedded font families in canonical order.
    #[must_use]
    pub const fn all() -> [Self; 4] {
        [
            Self::Inter,
            Self::JetBrainsMono,
            Self::LiberationSansNarrow,
            Self::OcrB,
        ]
    }

    /// Resolves a logical font family name from `LabelDocument` to an [`EmbeddedFontFamily`].
    ///
    /// Matching is ASCII case-insensitive and ignores spaces, hyphens, and underscores.
    #[must_use]
    pub fn resolve(name: &str) -> Option<Self> {
        let normalized: String = name
            .chars()
            .filter(|c| !c.is_ascii_whitespace() && *c != '-' && *c != '_')
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match normalized.as_str() {
            "inter" | "sans" | "sansserif" => Some(Self::Inter),
            "jetbrainsmono" | "mono" | "monospace" => Some(Self::JetBrainsMono),
            "liberationsansnarrow" | "narrow" | "condensed" => Some(Self::LiberationSansNarrow),
            "ocrb" | "ocrb10" => Some(Self::OcrB),
            _ => None,
        }
    }

    /// Returns the canonical human-readable family name.
    #[must_use]
    pub const fn canonical_name(self) -> &'static str {
        match self {
            Self::Inter => "Inter",
            Self::JetBrainsMono => "JetBrains Mono",
            Self::LiberationSansNarrow => "Liberation Sans Narrow",
            Self::OcrB => "OCR-B",
        }
    }

    /// Returns the embedded static TTF/OTF byte slice for this family and `weight`.
    ///
    /// For [`EmbeddedFontFamily::OcrB`], both weights return the ISO 1073-2 Regular face,
    /// while [`FontWeight::Bold`] applies deterministic integer horizontal bold dilation.
    #[must_use]
    pub const fn font_bytes(self, weight: FontWeight) -> &'static [u8] {
        match (self, weight) {
            (Self::Inter, FontWeight::Regular) => INTER_REGULAR,
            (Self::Inter, FontWeight::Bold) => INTER_BOLD,
            (Self::JetBrainsMono, FontWeight::Regular) => JETBRAINS_MONO_REGULAR,
            (Self::JetBrainsMono, FontWeight::Bold) => JETBRAINS_MONO_BOLD,
            (Self::LiberationSansNarrow, FontWeight::Regular) => LIBERATION_SANS_NARROW_REGULAR,
            (Self::LiberationSansNarrow, FontWeight::Bold) => LIBERATION_SANS_NARROW_BOLD,
            (Self::OcrB, FontWeight::Regular | FontWeight::Bold) => OCRB_REGULAR,
        }
    }

    /// Returns whether this family requires synthetic integer bold dilation for [`FontWeight::Bold`].
    #[must_use]
    pub(crate) const fn uses_synthetic_bold(self, weight: FontWeight) -> bool {
        matches!((self, weight), (Self::OcrB, FontWeight::Bold))
    }
}

/// Integer vertical metrics in thermal dots for a font face at a specific size and DPI profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ScaledLineMetrics {
    /// Distance from top of line box to baseline in thermal dots (positive).
    pub(crate) ascender: i64,
    /// Distance from baseline to bottom of descenders in thermal dots (positive).
    pub(crate) descender: i64,
    /// Total line advance height in thermal dots (positive).
    pub(crate) line_height: i64,
    /// Underline offset below the baseline in thermal dots (positive).
    pub(crate) underline_offset: i64,
    /// Underline stroke thickness in thermal dots (`>= 1`).
    pub(crate) underline_thickness: i64,
}

/// Parsed embedded font face handle with integer font-unit metrics.
pub(crate) struct LoadedFace {
    font: FontRef<'static>,
    units_per_em: i64,
    ascender: i64,
    descender: i64,
    line_gap: i64,
    underline_position: i64,
    underline_thickness: i64,
    synthetic_bold: bool,
}

impl LoadedFace {
    /// Parses the embedded static font bytes for `family` and `weight`.
    pub(crate) fn load(
        family: EmbeddedFontFamily,
        weight: FontWeight,
    ) -> Result<Self, RenderError> {
        let bytes = family.font_bytes(weight);
        let font = FontRef::new(bytes).map_err(|err| RenderError::InvalidGeometry {
            layer_id: "font".to_owned(),
            reason: format!(
                "failed to parse embedded font {}: {err}",
                family.canonical_name()
            ),
        })?;

        let units_per_em = font
            .head()
            .map_or(1_000, |h| i64::from(h.units_per_em()))
            .max(1);
        let (ascender, descender, line_gap) = font.hhea().map_or(
            (units_per_em * 8 / 10, -(units_per_em * 2 / 10), 0),
            |hhea| {
                (
                    i64::from(hhea.ascender().to_i16()),
                    i64::from(hhea.descender().to_i16()),
                    i64::from(hhea.line_gap().to_i16()),
                )
            },
        );
        let (underline_position, underline_thickness) =
            font.post()
                .map_or((-(units_per_em / 10), (units_per_em / 16).max(1)), |post| {
                    (
                        i64::from(post.underline_position().to_i16()),
                        i64::from(post.underline_thickness().to_i16()).max(1),
                    )
                });

        Ok(Self {
            font,
            units_per_em,
            ascender,
            descender,
            line_gap,
            underline_position,
            underline_thickness,
            synthetic_bold: family.uses_synthetic_bold(weight),
        })
    }

    /// Computes scaled integer line metrics at `font_size_um` for `profile`.
    #[must_use]
    pub(crate) fn line_metrics(
        &self,
        font_size_um: i64,
        profile: ThermalHeadProfile,
    ) -> ScaledLineMetrics {
        let pitch = profile.dot_pitch_nm();
        let asc =
            font_units_to_dots_round(self.ascender, font_size_um, self.units_per_em, pitch).max(1);
        let desc =
            font_units_to_dots_round(-self.descender, font_size_um, self.units_per_em, pitch)
                .max(0);
        let gap =
            font_units_to_dots_round(self.line_gap, font_size_um, self.units_per_em, pitch).max(0);
        let em_dots =
            font_units_to_dots_round(self.units_per_em, font_size_um, self.units_per_em, pitch)
                .max(1);
        let line_height_dots = asc
            .saturating_add(desc)
            .saturating_add(gap)
            .max(em_dots.saturating_add(1));

        let underline_offset_dots = font_units_to_dots_round(
            -self.underline_position,
            font_size_um,
            self.units_per_em,
            pitch,
        )
        .max(1);
        let underline_thickness_dots = font_units_to_dots_round(
            self.underline_thickness,
            font_size_um,
            self.units_per_em,
            pitch,
        )
        .max(1);

        ScaledLineMetrics {
            ascender: asc,
            descender: desc,
            line_height: line_height_dots,
            underline_offset: underline_offset_dots,
            underline_thickness: underline_thickness_dots,
        }
    }

    /// Returns the horizontal advance width of `ch` in integer thermal dots.
    #[must_use]
    pub(crate) fn char_advance_dots(
        &self,
        ch: char,
        font_size_um: i64,
        profile: ThermalHeadProfile,
    ) -> i64 {
        let gid = self.font.charmap().map(ch).unwrap_or_default();
        let adv_units = self
            .font
            .hmtx()
            .ok()
            .and_then(|hmtx| hmtx.advance(gid))
            .map_or(self.units_per_em / 2, i64::from);
        let base = font_units_to_dots_round(
            adv_units,
            font_size_um,
            self.units_per_em,
            profile.dot_pitch_nm(),
        );
        let extra = self.synthetic_bold_dots(font_size_um, profile);
        base.saturating_add(extra).max(1)
    }

    /// Rasterizes a single Unicode character into a 1-bit monochrome [`RasterizedGlyph`].
    pub(crate) fn rasterize_char(
        &self,
        ch: char,
        font_size_um: i64,
        profile: ThermalHeadProfile,
    ) -> Result<RasterizedGlyph, RenderError> {
        let gid = self.font.charmap().map(ch).unwrap_or_default();
        let adv_units = self
            .font
            .hmtx()
            .ok()
            .and_then(|hmtx| hmtx.advance(gid))
            .map_or(self.units_per_em / 2, i64::from);
        let advance_dots = font_units_to_dots_round(
            adv_units,
            font_size_um,
            self.units_per_em,
            profile.dot_pitch_nm(),
        )
        .max(1);

        let extra_bold = self.synthetic_bold_dots(font_size_um, profile);
        let outlines = self.font.outline_glyphs();
        let Some(outline) = outlines.get(gid) else {
            return Ok(RasterizedGlyph {
                advance_dots: advance_dots.saturating_add(extra_bold),
                bearing_x_dots: 0,
                offset_y_dots: 0,
                bitmap: None,
            });
        };

        let em_sub = em_sub_from_um(font_size_um, profile.dot_pitch_nm());
        let mut pen = IntegerOutlinePen::new(em_sub, self.units_per_em);
        let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
        outline
            .draw(settings, &mut pen)
            .map_err(|err| RenderError::InvalidGeometry {
                layer_id: "font".to_owned(),
                reason: format!("failed to trace glyph outline for '{ch}': {err}"),
            })?;

        pen.rasterize(advance_dots, extra_bold)
    }

    #[must_use]
    fn synthetic_bold_dots(&self, font_size_um: i64, profile: ThermalHeadProfile) -> i64 {
        if !self.synthetic_bold {
            return 0;
        }
        let em_dots = font_units_to_dots_round(
            self.units_per_em,
            font_size_um,
            self.units_per_em,
            profile.dot_pitch_nm(),
        );
        // Scale horizontal bold dilation roughly 1/14 of em height (minimum 1 dot).
        (em_dots / 14).max(1)
    }
}

/// Rasterizes a single character from an embedded font at `font_size_um` for `profile`.
///
/// Uses pure `i64` fixed-point scanline math with zero floating-point arithmetic.
///
/// # Errors
/// Returns [`RenderError::InvalidGeometry`] if `font_size_um` is not positive or outline
/// extraction fails, or [`RenderError::ArithmeticOverflow`] on coordinate overflow.
pub fn rasterize_glyph(
    family: EmbeddedFontFamily,
    weight: FontWeight,
    ch: char,
    font_size_um: i64,
    profile: ThermalHeadProfile,
) -> Result<RasterizedGlyph, RenderError> {
    if font_size_um <= 0 {
        return Err(RenderError::InvalidGeometry {
            layer_id: "font".to_owned(),
            reason: format!("font_size_um ({font_size_um}) must be positive"),
        });
    }
    let face = LoadedFace::load(family, weight)?;
    face.rasterize_char(ch, font_size_um, profile)
}
