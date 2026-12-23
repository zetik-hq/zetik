//! Row scanner for linear barcodes.
//!
//! The decoder library stops at the first linear symbol of an image. This module scans
//! the rows itself, so that a label with several linear barcodes reports all of them.

// Rust guideline compliant 2026-10-09

use rxing::common::{BitArray, HybridBinarizer};
use rxing::oned::{MultiFormatOneDReader, OneDReader};
use rxing::{BarcodeFormat, BinaryBitmap, DecodeHints};

use crate::image::LumaImage;
use crate::symbol::{DecodedSymbol, SymbolBounds, clamp_to_axis, symbology_and_payload};

/// Number of rows that a scan samples in a tall image.
const SAMPLED_ROWS: u32 = 512;

/// Number of rows that must agree on a symbol before it is reported.
///
/// Some linear formats have a weak checksum, so one row can misread print noise.
const MIN_AGREEING_ROWS: u32 = 2;

/// Upper bound on the symbols read from one row.
const MAX_SYMBOLS_PER_ROW: usize = 16;

/// Symbol read from one row, with its first and last column.
struct RowHit {
    symbol: DecodedSymbol,
    left: u32,
    right: u32,
}

/// Symbol seen on consecutive rows of a scan.
struct Track {
    symbol: DecodedSymbol,
    left: u32,
    right: u32,
    top: u32,
    bottom: u32,
    rows: u32,
}

impl Track {
    /// Tells whether a hit on row `y` continues this track.
    fn accepts(&self, hit: &RowHit, y: u32, step: u32) -> bool {
        // A scratch can hide a few rows of a barcode, so allow a gap that grows with its size.
        let max_gap = 2 * step + (self.right - self.left) / 8;
        self.symbol == hit.symbol
            && hit.left <= self.right
            && hit.right >= self.left
            && y - self.bottom <= max_gap
    }
}

/// Reads the linear barcodes of an image in the four orthogonal directions.
pub(crate) fn scan(image: &LumaImage) -> Vec<DecodedSymbol> {
    let mut symbols = scan_rows(image);
    let turned = scan_rows(&image.rotated_counter_clockwise());
    symbols.extend(turned.into_iter().map(|symbol| DecodedSymbol {
        bounds: symbol.bounds.map(|bounds| SymbolBounds {
            x: image.width() - (bounds.y + bounds.height),
            y: bounds.x,
            width: bounds.height,
            height: bounds.width,
        }),
        ..symbol
    }));
    symbols
}

/// Reads the linear barcodes whose bars are vertical in the image.
fn scan_rows(image: &LumaImage) -> Vec<DecodedSymbol> {
    let Some(source) = image.source() else {
        return Vec::new();
    };
    let (width, height) = (image.width(), image.height());
    let hints = DecodeHints {
        TryHarder: Some(true),
        // Without this hint the Code 128 reader drops every FNC1.
        AssumeGs1: Some(true),
        PossibleFormats: Some(
            [
                BarcodeFormat::CODE_128,
                BarcodeFormat::EAN_13,
                BarcodeFormat::EAN_8,
                BarcodeFormat::UPC_A,
                BarcodeFormat::UPC_E,
                BarcodeFormat::ITF,
            ]
            .into_iter()
            .collect(),
        ),
        ..DecodeHints::default()
    };
    let mut reader = MultiFormatOneDReader::new(&hints);
    let bitmap = BinaryBitmap::new(HybridBinarizer::new(source));
    let step = (height / SAMPLED_ROWS).max(1);
    let mut tracks: Vec<Track> = Vec::new();

    for y in (0..height).step_by(step as usize) {
        // A row without contrast has no black level: it holds no barcode.
        let Ok(row) = bitmap.get_black_row(y as usize) else {
            continue;
        };
        let mut row = row.into_owned();
        let mut found = read_row(&mut reader, &hints, &mut row, width);
        // An upside-down barcode reads from right to left.
        row.reverse();
        found.extend(
            read_row(&mut reader, &hints, &mut row, width)
                .into_iter()
                .map(|hit| RowHit {
                    symbol: hit.symbol,
                    left: width - 1 - hit.right,
                    right: width - 1 - hit.left,
                }),
        );
        for hit in found {
            let track = tracks.iter_mut().find(|track| track.accepts(&hit, y, step));
            if let Some(track) = track {
                track.left = track.left.min(hit.left);
                track.right = track.right.max(hit.right);
                track.bottom = y;
                track.rows += 1;
            } else {
                tracks.push(Track {
                    symbol: hit.symbol,
                    left: hit.left,
                    right: hit.right,
                    top: y,
                    bottom: y,
                    rows: 1,
                });
            }
        }
    }

    tracks
        .into_iter()
        .filter(|track| track.rows >= MIN_AGREEING_ROWS)
        .map(|track| DecodedSymbol {
            bounds: Some(SymbolBounds {
                x: track.left,
                y: track.top,
                width: track.right - track.left + 1,
                height: track.bottom - track.top + 1,
            }),
            ..track.symbol
        })
        .collect()
}

/// Reads every symbol of one row, and erases it.
fn read_row(
    reader: &mut MultiFormatOneDReader,
    hints: &DecodeHints,
    row: &mut BitArray,
    width: u32,
) -> Vec<RowHit> {
    let mut found = Vec::new();
    while found.len() < MAX_SYMBOLS_PER_ROW {
        let Ok(result) = reader.decode_row(0, row, hints) else {
            break;
        };
        let [first, second] = result.getPoints() else {
            break;
        };
        let left = clamp_to_axis(first.x.min(second.x), width);
        let right = clamp_to_axis(first.x.max(second.x), width);
        for x in left..=right {
            row.unset(x as usize);
        }
        if let Some((symbology, payload)) = symbology_and_payload(&result) {
            let symbol = DecodedSymbol {
                symbology,
                payload,
                bounds: None,
            };
            found.push(RowHit {
                symbol,
                left,
                right,
            });
        }
    }
    found
}
