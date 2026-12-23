//! Working copy of the submitted image.

// Rust guideline compliant 2026-10-09

use rxing::Luma8Source;

use crate::symbol::SymbolBounds;

/// Smallest gap between the darkest and lightest levels that can hold a barcode.
///
/// Below it, a stretch would turn the noise of a blank image into bars.
const MIN_CONTRAST: u8 = 24;

/// Grayscale image that the readers share.
pub(crate) struct LumaImage {
    pixels: Vec<u8>,
    width: u32,
    height: u32,
}

impl LumaImage {
    pub(crate) fn new(pixels: Vec<u8>, width: u32, height: u32) -> Self {
        Self {
            pixels,
            width,
            height,
        }
    }

    /// Converts RGBA pixels to the gray levels that they show on white media.
    pub(crate) fn from_rgba(pixels: &[u8], width: u32, height: u32) -> Self {
        let (pixels, _) = pixels.as_chunks::<4>();
        Self::new(pixels.iter().copied().map(luma).collect(), width, height)
    }

    pub(crate) const fn width(&self) -> u32 {
        self.width
    }

    pub(crate) const fn height(&self) -> u32 {
        self.height
    }

    /// Lends the pixels to the decoder library, or `None` if the image is malformed.
    pub(crate) fn source(&self) -> Option<Luma8Source<'_>> {
        Luma8Source::new_with_slice(&self.pixels, self.width, self.height).ok()
    }

    /// Spreads the gray levels over the full range.
    ///
    /// The binarizer compares a solid block with half of its own level, so it reads gray
    /// ink on gray media as blank. It works when the ink is close to black.
    pub(crate) fn stretch_contrast(&mut self) {
        let darkest = self.pixels.iter().copied().min().unwrap_or(0);
        let lightest = self.pixels.iter().copied().max().unwrap_or(0);
        let range = lightest - darkest;
        if range < MIN_CONTRAST {
            return;
        }
        for pixel in &mut self.pixels {
            let level = u16::from(*pixel - darkest) * u16::from(u8::MAX) / u16::from(range);
            *pixel = u8::try_from(level).unwrap_or(u8::MAX);
        }
    }

    /// Returns a copy turned by 90 degrees counterclockwise.
    ///
    /// The pixel `(x, y)` of the copy is the pixel `(width - 1 - y, x)` of this image.
    pub(crate) fn rotated_counter_clockwise(&self) -> Self {
        let stride = self.width as usize;
        let pixels = (0..stride)
            .rev()
            .flat_map(|x| self.pixels.iter().skip(x).step_by(stride).copied())
            .collect();
        Self::new(pixels, self.height, self.width)
    }

    /// Hides a symbol that was read, so that the next scan finds another one.
    ///
    /// The fill is the lightest level inside the box. Plain white would draw a hard edge
    /// around the box in a low-contrast image, and the binarizer would see bars there.
    pub(crate) fn erase(&mut self, bounds: SymbolBounds) {
        let columns = bounds.x as usize..(bounds.x + bounds.width) as usize;
        let rows = bounds.y as usize..(bounds.y + bounds.height) as usize;
        let stride = self.width as usize;
        let fill = rows
            .clone()
            .flat_map(|y| &self.pixels[y * stride..][columns.clone()])
            .copied()
            .max()
            .unwrap_or(u8::MAX);
        for y in rows {
            self.pixels[y * stride..][columns.clone()].fill(fill);
        }
    }
}

/// Returns the BT.601 luma of a pixel laid over white.
fn luma([red, green, blue, alpha]: [u8; 4]) -> u8 {
    const WHITE: u32 = 255;
    let opaque = (299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue)) / 1_000;
    let alpha = u32::from(alpha);
    let level = (opaque * alpha + WHITE * (WHITE - alpha)) / WHITE;
    u8::try_from(level).unwrap_or(u8::MAX)
}
