# Legacy import support matrix

Version 1.0.0. Generated from the `zetik-migrate` parser table; do not edit by hand.

- `native`: the command is interpreted. Its element becomes native layers when the document model can express it exactly; otherwise that one element becomes a raster layer covering only its own area (a raster fallback), listed in the import report.
- `ignored`: the command does not change the printed dots of the supported subset and is dropped without a report entry.
- Any command not listed is unsupported: it is skipped, listed in the import report, and the label is flagged incomplete.

Variable fields (`^FN`, `^SN`, `^SF`) never fall back to raster. No other field becomes a variable in a single import.

| Language | Command | Level | Coverage |
| --- | --- | --- | --- |
| ZPL | `^XA` | native | Start of the label format. |
| ZPL | `^XZ` | native | End of the label format. Only the first format of a stream is imported. |
| ZPL | `^PW` | native | Print width in dots. |
| ZPL | `^LL` | native | Label length in dots. |
| ZPL | `^LH` | native | Label home offset. |
| ZPL | `^FO` | native | Field origin. |
| ZPL | `^FD` | native | Field data. |
| ZPL | `^FS` | native | Field separator. |
| ZPL | `^FR` | native | Reverse field. Native over blank media and over boxes; otherwise a raster fallback. |
| ZPL | `^A` | native | Upright scalable font 0 with equal height and width, drawn with a substitute face. |
| ZPL | `^CF` | native | Default font: scalable font 0 with equal height and width. |
| ZPL | `^GB` | native | Black box or line with square corners. |
| ZPL | `^BY` | native | Barcode module width and height defaults. |
| ZPL | `^BC` | native | Upright Code 128 without interpretation line, subset modes N and A. |
| ZPL | `^GF` | native | Embedded graphic in ASCII hexadecimal (format A), imported as a graphic layer. |
| ZPL | `~DG` | native | Graphic download in ASCII hexadecimal, kept for a later ^XG of the same stream. |
| ZPL | `^XG` | native | Recall of a graphic downloaded in the same stream, without magnification. |
| ZPL | `^FN` | native | Field number: the field becomes a string variable; ^FD in the field is its sample. |
| ZPL | `^SN` | native | Serialization data: the field becomes a counter reference. |
| ZPL | `^SF` | native | Serialization of the ^FD data: the field becomes a counter reference. |
| ZPL | `^FX` | ignored | Comment. |
| ZPL | `^PQ` | ignored | Print quantity: one label is imported. |
| ZPL | `^CI` | ignored | Character set selection: field data is read as UTF-8. |
