//! The nine CLP Annex V hazard pictograms as vector geometry.
//!
//! Each pictogram is a spot-red diamond border with a black symbol. Symbol geometry is
//! drawn on a `0..=1000` design grid spanning the diamond bounding box and scaled to
//! micrometers with integer arithmetic only.

// Rust guideline compliant 2026-12-10

use serde::{Deserialize, Serialize};
use zetik_ir::{InkChannel, Layer, PointUm, PolygonLayer};

/// One of the nine CLP / GHS hazard pictograms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum GhsPictogram {
    /// Exploding bomb.
    #[serde(rename = "GHS01")]
    Ghs01,
    /// Flame.
    #[serde(rename = "GHS02")]
    Ghs02,
    /// Flame over circle.
    #[serde(rename = "GHS03")]
    Ghs03,
    /// Gas cylinder.
    #[serde(rename = "GHS04")]
    Ghs04,
    /// Corrosion.
    #[serde(rename = "GHS05")]
    Ghs05,
    /// Skull and crossbones.
    #[serde(rename = "GHS06")]
    Ghs06,
    /// Exclamation mark.
    #[serde(rename = "GHS07")]
    Ghs07,
    /// Health hazard.
    #[serde(rename = "GHS08")]
    Ghs08,
    /// Environment.
    #[serde(rename = "GHS09")]
    Ghs09,
}

/// One filled or outlined polygon of a symbol on the `0..=1000` design grid.
struct Shape {
    points: &'static [(i64, i64)],
    filled: bool,
}

const fn fill(points: &'static [(i64, i64)]) -> Shape {
    Shape {
        points,
        filled: true,
    }
}

const fn outline(points: &'static [(i64, i64)]) -> Shape {
    Shape {
        points,
        filled: false,
    }
}

/// Design-grid extent of the diamond bounding box.
const GRID: i64 = 1_000;
/// Diamond border thickness, in thousandths of the diamond bounding box.
const BORDER_PER_MILLE: i64 = 60;
/// Symbol outline thickness, in thousandths of the diamond bounding box.
const OUTLINE_PER_MILLE: i64 = 35;

const GHS01: &[Shape] = &[
    fill(&[
        (550, 580),
        (518, 658),
        (440, 690),
        (362, 658),
        (330, 580),
        (362, 502),
        (440, 470),
        (518, 502),
    ]),
    fill(&[(560, 420), (600, 330), (610, 440)]),
    fill(&[(640, 520), (710, 480), (660, 560)]),
    fill(&[(480, 400), (470, 290), (520, 390)]),
    fill(&[(600, 620), (690, 620), (620, 650)]),
];

const GHS02: &[Shape] = &[
    fill(&[
        (500, 230),
        (560, 330),
        (620, 420),
        (640, 520),
        (610, 610),
        (560, 660),
        (440, 660),
        (390, 610),
        (360, 520),
        (380, 430),
        (430, 480),
        (440, 380),
        (470, 300),
    ]),
    fill(&[(350, 690), (650, 690), (650, 725), (350, 725)]),
];

const GHS03: &[Shape] = &[
    fill(&[
        (500, 250),
        (550, 330),
        (590, 410),
        (580, 480),
        (540, 470),
        (500, 440),
        (460, 470),
        (420, 480),
        (410, 410),
        (450, 330),
    ]),
    outline(&[
        (610, 600),
        (578, 678),
        (500, 710),
        (422, 678),
        (390, 600),
        (422, 522),
        (500, 490),
        (578, 522),
    ]),
    fill(&[(360, 735), (640, 735), (640, 760), (360, 760)]),
];

const GHS04: &[Shape] = &[
    fill(&[(320, 560), (590, 380), (650, 470), (380, 650)]),
    fill(&[(600, 395), (650, 362), (690, 422), (640, 455)]),
];

const GHS05: &[Shape] = &[
    fill(&[(320, 310), (370, 270), (450, 390), (405, 420)]),
    fill(&[(400, 460), (420, 500), (380, 500)]),
    fill(&[(300, 560), (470, 560), (470, 620), (300, 620)]),
    fill(&[(680, 310), (630, 270), (550, 390), (595, 420)]),
    fill(&[(600, 460), (620, 500), (580, 500)]),
    fill(&[(530, 560), (700, 560), (700, 620), (530, 620)]),
    fill(&[(330, 680), (670, 680), (670, 705), (330, 705)]),
];

const GHS06: &[Shape] = &[
    outline(&[
        (500, 250),
        (580, 270),
        (620, 330),
        (620, 410),
        (590, 450),
        (580, 500),
        (420, 500),
        (410, 450),
        (380, 410),
        (380, 330),
        (420, 270),
    ]),
    fill(&[(455, 345), (480, 370), (455, 395), (430, 370)]),
    fill(&[(545, 345), (570, 370), (545, 395), (520, 370)]),
    fill(&[(350, 560), (370, 530), (650, 690), (630, 720)]),
    fill(&[(650, 560), (630, 530), (350, 690), (370, 720)]),
];

const GHS07: &[Shape] = &[
    fill(&[(470, 250), (530, 250), (520, 600), (480, 600)]),
    fill(&[
        (540, 690),
        (528, 718),
        (500, 730),
        (472, 718),
        (460, 690),
        (472, 662),
        (500, 650),
        (528, 662),
    ]),
];

const GHS08: &[Shape] = &[
    fill(&[
        (560, 270),
        (542, 312),
        (500, 330),
        (458, 312),
        (440, 270),
        (458, 228),
        (500, 210),
        (542, 228),
    ]),
    outline(&[
        (420, 350),
        (580, 350),
        (640, 420),
        (660, 720),
        (340, 720),
        (360, 420),
    ]),
    fill(&[
        (590, 520),
        (537, 535),
        (564, 584),
        (515, 557),
        (500, 610),
        (485, 557),
        (436, 584),
        (463, 535),
        (410, 520),
        (463, 505),
        (436, 456),
        (485, 483),
        (500, 430),
        (515, 483),
        (564, 456),
        (537, 505),
    ]),
];

const GHS09: &[Shape] = &[
    fill(&[(360, 330), (380, 330), (385, 600), (355, 600)]),
    fill(&[(365, 430), (305, 370), (315, 360), (375, 420)]),
    fill(&[(375, 470), (440, 400), (450, 410), (380, 480)]),
    fill(&[
        (480, 620),
        (560, 580),
        (640, 600),
        (680, 630),
        (640, 660),
        (560, 680),
        (480, 640),
    ]),
    fill(&[(480, 630), (430, 590), (430, 670)]),
    fill(&[(320, 700), (680, 700), (680, 715), (320, 715)]),
];

impl GhsPictogram {
    /// All nine pictograms in ascending code order.
    pub const ALL: [Self; 9] = [
        Self::Ghs01,
        Self::Ghs02,
        Self::Ghs03,
        Self::Ghs04,
        Self::Ghs05,
        Self::Ghs06,
        Self::Ghs07,
        Self::Ghs08,
        Self::Ghs09,
    ];

    /// Returns the official code, such as `"GHS07"`.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Ghs01 => "GHS01",
            Self::Ghs02 => "GHS02",
            Self::Ghs03 => "GHS03",
            Self::Ghs04 => "GHS04",
            Self::Ghs05 => "GHS05",
            Self::Ghs06 => "GHS06",
            Self::Ghs07 => "GHS07",
            Self::Ghs08 => "GHS08",
            Self::Ghs09 => "GHS09",
        }
    }

    const fn shapes(self) -> &'static [Shape] {
        match self {
            Self::Ghs01 => GHS01,
            Self::Ghs02 => GHS02,
            Self::Ghs03 => GHS03,
            Self::Ghs04 => GHS04,
            Self::Ghs05 => GHS05,
            Self::Ghs06 => GHS06,
            Self::Ghs07 => GHS07,
            Self::Ghs08 => GHS08,
            Self::Ghs09 => GHS09,
        }
    }

    /// Layer identifier prefix of this pictogram, such as `"ghs_ghs07"`.
    fn layer_prefix(self) -> String {
        format!(
            "{}{}",
            super::GHS_LAYER_PREFIX,
            self.code().to_ascii_lowercase()
        )
    }

    /// Builds the spot-red border and black symbol layers of this pictogram.
    ///
    /// The pictogram fills the square box at `(x_um, y_um)` with side `size_um`.
    /// The border is inset by half its stroke so its outer edge touches the box.
    #[must_use]
    pub fn layers(self, x_um: i64, y_um: i64, size_um: i64) -> Vec<Layer> {
        let prefix = self.layer_prefix();
        let border = (size_um.saturating_mul(BORDER_PER_MILLE) / GRID).max(1);
        let inset = border / 2;
        let inner = size_um.saturating_sub(inset.saturating_mul(2));
        let mut layers = vec![Layer::Polygon(PolygonLayer::diamond(
            format!("{prefix}_border"),
            x_um.saturating_add(inset),
            y_um.saturating_add(inset),
            inner,
            inner,
            border,
            InkChannel::SpotRed,
        ))];
        let outline_um = (size_um.saturating_mul(OUTLINE_PER_MILLE) / GRID).max(1);
        let scale = |g: i64| g.saturating_mul(size_um).saturating_add(GRID / 2) / GRID;
        for (index, shape) in self.shapes().iter().enumerate() {
            layers.push(Layer::Polygon(PolygonLayer {
                layer_id: format!("{prefix}_symbol_{index}"),
                points: shape
                    .points
                    .iter()
                    .map(|&(gx, gy)| PointUm {
                        x_um: x_um.saturating_add(scale(gx)),
                        y_um: y_um.saturating_add(scale(gy)),
                    })
                    .collect(),
                stroke_um: if shape.filled { 0 } else { outline_um },
                filled: shape.filled,
                ink_channel: InkChannel::Black,
            }));
        }
        layers
    }
}

impl std::fmt::Display for GhsPictogram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code())
    }
}
