//! Thermal label fixtures rendered by `zetik-render` for the decoder tests.

// Rust guideline compliant 2026-10-09

use std::collections::BTreeMap;
use std::str::FromStr;

use zetik_expr::EvalContext;
use zetik_ir::{
    Barcode1dLayer, Barcode1dSymbology, Barcode2dLayer, Barcode2dSymbology, Canvas, DocumentId,
    Gs1Element, IrVersion, LabelDocument, Layer, MediaType, Orientation,
};
use zetik_render::{Bitmap1Bit, EmptyAssetResolver, ThermalHeadProfile, prepare_label, rasterize};

/// Position and size of a layer in micrometers: `(x, y, width, height)`.
pub type FrameUm = (i64, i64, i64, i64);

/// Element string of the GS1 fixtures, where `FNC1` ends the variable-length AI `10`.
pub const GS1_PAYLOAD: &str = "010950600013435210LOT42\u{1d}21SER7";

/// Digital Link URI of the QR fixture.
pub const DIGITAL_LINK: &str = "https://id.gs1.org/01/09506000134352/10/LOT42/21/SER7";

/// Payload of the EAN-13 fixture.
pub const EAN13_PAYLOAD: &str = "5901234123457";

/// Payload of the ITF-14 fixture.
pub const ITF14_PAYLOAD: &str = "10012345678902";

/// Payload of the raw Code 128, Data Matrix and QR Code fixtures.
pub const RAW_PAYLOAD: &str = "ZETIK-128-99";

fn gs1_elements() -> Vec<Gs1Element> {
    [("01", "gtin14"), ("10", "lot"), ("21", "serial")]
        .into_iter()
        .map(|(ai, expr)| Gs1Element {
            ai: ai.to_owned(),
            expr: expr.to_owned(),
        })
        .collect()
}

/// Builds a linear barcode layer carrying the fixture value of its symbology.
pub fn linear(symbology: Barcode1dSymbology, frame: FrameUm) -> Layer {
    let (target_module_um, data_expr, elements) = match symbology {
        Barcode1dSymbology::Gs1128 => (250, None, gs1_elements()),
        Barcode1dSymbology::Itf14 => (500, Some("itf"), Vec::new()),
        Barcode1dSymbology::Ean13 => (264, Some("ean"), Vec::new()),
        _ => (250, Some("raw"), Vec::new()),
    };
    Layer::Barcode1d(Barcode1dLayer {
        layer_id: format!("linear_{}_{}", frame.0, frame.1),
        x_um: frame.0,
        y_um: frame.1,
        width_um: frame.2,
        height_um: frame.3,
        symbology,
        target_module_um,
        quiet_zone_modules: 12,
        show_human_readable: true,
        data_expr: data_expr.map(str::to_owned),
        gs1_elements: elements,
        rotation: Orientation::Deg0,
    })
}

/// Builds a matrix barcode layer carrying the fixture value of its symbology.
pub fn matrix(symbology: Barcode2dSymbology, frame: FrameUm) -> Layer {
    let (domain, data_expr, elements) = match symbology {
        Barcode2dSymbology::Gs1DigitalLinkQr => (Some("https://id.gs1.org"), None, gs1_elements()),
        Barcode2dSymbology::Gs1DataMatrix => (None, None, gs1_elements()),
        _ => (None, Some("raw"), Vec::new()),
    };
    Layer::Barcode2d(Barcode2dLayer {
        layer_id: format!("matrix_{}_{}", frame.0, frame.1),
        x_um: frame.0,
        y_um: frame.1,
        width_um: frame.2,
        height_um: frame.3,
        symbology,
        target_module_um: 375,
        quiet_zone_modules: 4,
        digital_link_domain: domain.map(str::to_owned),
        data_expr: data_expr.map(str::to_owned),
        gs1_elements: elements,
        rotation: Orientation::Deg0,
    })
}

/// Renders a label of the given size at 203 dpi, as a thermal head prints it.
pub fn render(width_um: i64, height_um: i64, layers: Vec<Layer>) -> Bitmap1Bit {
    let document = LabelDocument {
        ir_version: IrVersion::V1_0,
        id: DocumentId::from_str("0194f1a2-7b3c-7def-8012-3456789abc02").expect("valid UUIDv7"),
        canvas: Canvas {
            width_um,
            height_um,
            corner_radius_um: 0,
            gap_um: 3_000,
            media_type: MediaType::DirectThermal,
            orientation: Orientation::Deg0,
        },
        variables: BTreeMap::new(),
        computed: BTreeMap::new(),
        fragments: Vec::new(),
        rfid: None,
        translations: BTreeMap::new(),
        layers,
    };
    let data = EvalContext::new()
        .with_var("gtin14", "09506000134352")
        .with_var("lot", "LOT42")
        .with_var("serial", "SER7")
        .with_var("ean", EAN13_PAYLOAD)
        .with_var("itf", ITF14_PAYLOAD)
        .with_var("raw", RAW_PAYLOAD);
    let pages = prepare_label(
        &document,
        &data,
        ThermalHeadProfile::Dpi203,
        &EmptyAssetResolver,
    )
    .expect("the fixture label fits its canvas");
    rasterize(&pages[0]).expect("the fixture label rasterizes")
}

/// Converts a bitmap into luma8 pixels with the given ink and media levels.
pub fn luma(bitmap: &Bitmap1Bit, ink: u8, media: u8) -> Vec<u8> {
    let width = i64::from(bitmap.width_dots());
    let height = i64::from(bitmap.height_dots());
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| if bitmap.get_dot(x, y) { ink } else { media })
        .collect()
}
