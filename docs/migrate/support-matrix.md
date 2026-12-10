# Legacy import support matrix

Version 1.16.0. Generated from the `zetik-migrate` parser table; do not edit by hand.

- `native`: the command is interpreted. Its element becomes native layers when the document model can express it exactly; otherwise that one element becomes a raster layer covering only its own area (a raster fallback), listed in the import report.
- `ignored`: the command is dropped without a report entry. The importer and the reference interpreter both leave it out, so it cannot change a verdict. On a real printer it can still change the print: see the coverage column.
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
| ZPL | `^FT` | native | Field typeset: the position names the baseline of a text and the bottom edge of a box, a barcode or a graphic. |
| ZPL | `^FD` | native | Field data. |
| ZPL | `^FS` | native | Field separator. |
| ZPL | `^FB` | native | Field block: words wrap at the block width, `\&` breaks the line, each line becomes a text. Left, center or right alignment, no hanging indent, single spaces. |
| ZPL | `^FH` | native | Hexadecimal escapes in field data, decoded as UTF-8 bytes. |
| ZPL | `^FR` | native | Reverse field. Native over blank media and over boxes, also as reverse text, and as a box over a text that touches nothing else; otherwise a raster fallback. |
| ZPL | `^A` | native | Upright scalable font 0 with equal height and width, drawn with a substitute face. |
| ZPL | `^CF` | native | Default font: scalable font 0 with equal height and width. |
| ZPL | `^GB` | native | Black box or line with square corners. |
| ZPL | `^BY` | native | Barcode module width and height defaults. |
| ZPL | `^BC` | native | Upright Code 128 without interpretation line, subset modes N and A. Mode N keeps subset B over runs of digits. Data that opens with Start C and FNC1 (`>;>8`) becomes a GS1-128 barcode. |
| ZPL | `^BX` | native | Upright square ECC 200 Data Matrix with an explicit escape character. Data that opens with FNC1 becomes a GS1 Data Matrix barcode. |
| ZPL | `^GF` | native | Embedded graphic in ASCII hexadecimal (format A), imported as a graphic layer. |
| ZPL | `~DG` | native | Graphic download in ASCII hexadecimal, kept for a later ^XG of the same stream. |
| ZPL | `^XG` | native | Recall of a graphic downloaded in the same stream, without magnification. |
| ZPL | `^FN` | native | Field number: the field becomes a string variable; ^FD in the field is its sample. |
| ZPL | `^SN` | native | Serialization data: the field becomes a counter reference. |
| ZPL | `^SF` | native | Serialization of the ^FD data: the field becomes a counter reference. |
| ZPL | `^FX` | ignored | Comment. |
| ZPL | `^PQ` | ignored | Print quantity: one label is imported. |
| ZPL | `^CI` | ignored | Character set selection: field data is always read as UTF-8. A printer set to another character set prints bytes outside ASCII differently, and the verdict does not show it. |
| ZPL | `^PO` | native | Print orientation. `I` turns the whole label half a turn; text and barcodes on such a label are not imported. |
| ZPL | `^LR` | native | Label reverse print: every later field is reversed, as with `^FR`. |
| ZPL | `^ID` | native | Deletes a graphic stored by `~DG`. |
| ZPL | `^PM` | native | Mirror image. Only `N` (off) is supported. |
| ZPL | `^JM` | native | Dots per millimeter. Only `A` (the resolution of the print head) is supported. |
| ZPL | `^LS` | native | Label shift. Only a shift of 0 is supported. |
| ZPL | `^MM` | ignored | Print mode after the label. |
| ZPL | `^MN` | ignored | Media tracking. |
| ZPL | `^MT` | ignored | Media type. |
| ZPL | `^MD` | ignored | Print darkness. |
| ZPL | `^PR` | ignored | Print speed. |
| ZPL | `^JU` | ignored | Configuration update. |
| TSPL | `SIZE` | native | Label width and length, in inches, millimeters or dots. |
| TSPL | `REFERENCE` | native | Reference point offset. |
| TSPL | `DIRECTION` | native | Print direction 0 or 1 without mirroring; the label is imported upright. |
| TSPL | `CLS` | native | Clears the image buffer. |
| TSPL | `PRINT` | native | End of the label. Only the first label of a stream is imported. |
| TSPL | `BAR` | native | Black bar. |
| TSPL | `BOX` | native | Box outline with square corners. |
| TSPL | `REVERSE` | native | Reversed area. Native over blank media, over boxes and over a text that touches nothing else, which becomes reverse text; otherwise a raster fallback. |
| TSPL | `TEXT` | native | Scalable font "0" and bitmap fonts "1" to "5" with equal multipliers, at 0, 90, 180 or 270 degrees. Every font is drawn with a substitute face, bitmap fonts at their cell height. |
| TSPL | `BARCODE` | native | Upright Code 128 with automatic subsets (`128`), or held in subset B by a lone `!104` (`128M`), and upright EAN-13 (`EAN13`) of 12 digits, whose check digit is computed, or 13. The human-readable line is written centered in a 2.5 mm band under the bars, whatever its alignment. |
| TSPL | `BITMAP` | native | Embedded image, imported as a graphic layer. Modes 0 (OVERWRITE), 1 (OR) and 2 (XOR). In mode 0 the boxes below lose the area of the image. |
| TSPL | `DOWNLOAD` | native | Stores a file sent with its size. Only BMP files placed by PUTBMP are used. |
| TSPL | `PUTBMP` | native | Draws the black dots of a stored uncompressed 1-bit BMP file, as a graphic layer. The optional color depth and contrast are not supported. |
| TSPL | `QRCODE` | native | QR Code model 2 (M2) at error correction M in automatic mode, upright, with printable ASCII data, as a raw QR Code layer. The Zetik encoder picks the mask. |
| TSPL | `DMATRIX` | native | Upright square Data Matrix ECC 200 with a given module size (`x`) and printable ASCII data without `~` sequences, as a raw Data Matrix layer. |
| TSPL | `GAP` | ignored | Gap between labels. |
| TSPL | `BLINE` | ignored | Black mark between labels. |
| TSPL | `OFFSET` | ignored | Feed after each label. |
| TSPL | `SPEED` | ignored | Print speed. |
| TSPL | `DENSITY` | ignored | Print darkness. |
| TSPL | `SET` | ignored | Printer settings. |
| TSPL | `CODEPAGE` | native | Character set of the commands after it: UTF-8 or 1252 (Windows-1252). Under any other code page, text with a byte outside ASCII is not imported. |
| TSPL | `COUNTRY` | ignored | Keyboard country code. |
| TSPL | `SHIFT` | ignored | Vertical print position adjustment. |
