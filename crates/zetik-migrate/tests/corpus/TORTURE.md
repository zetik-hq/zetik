# Torture cases: production kit

The 25 torture cases are the hardest streams of the corpus: what a printer driver or an
authoring tool sends, not what a manual shows. This page says where each case comes from,
which label to build, how to capture the bytes, and how to file the case. The case format
and the pass rules are in [README.md](README.md).

## Where the cases come from

The license terms decide the source; see "License terms" in the README.

| Source | Cases | Origin in the record |
| --- | --- | --- |
| Zebra ZDesigner driver, printed to a file from LibreOffice Draw | 8 ZPL | `authoring-tool` |
| TSC's own Windows driver, printed to a file from LibreOffice Draw | 5 TSPL | `authoring-tool`, if the license shown by the installer allows it |
| Written by hand in place of BarTender and NiceLabel output | 7 ZPL, 5 TSPL | `hand-written` |

BarTender, NiceLabel, the Seagull-made drivers and the Loftware-made drivers are not used:
their terms forbid this use. Do not run them to produce a case, and do not copy a stream
they produced. Never record a stream written by hand as `authoring-tool`.

## Driver cases

### What you need

- A Windows machine with LibreOffice. LibreOffice puts no condition on what it prints.
- The ZDesigner driver from zebra.com and the TSC driver from tscprinters.com. Read the
  license each installer shows and keep a copy of the text. If the TSC license forbids
  publishing the output or using the driver for a competing product, stop: the five TSPL
  driver cases are then written by hand, and the README records why.
- Each driver installed three times on the port `FILE:`, so a print job asks for a file
  name instead of reaching a printer:

  | Queue | Driver model | dpi |
  | --- | --- | --- |
  | `zetik-zpl-203` | A 203 dpi ZPL II model | 203 |
  | `zetik-zpl-300` | A 300 dpi ZPL II model | 300 |
  | `zetik-zpl-600` | A 600 dpi ZPL II model | 600 |
  | `zetik-tspl-203` | A 203 dpi TSPL model | 203 |
  | `zetik-tspl-300` | A 300 dpi TSPL model | 300 |
  | `zetik-tspl-600` | A 600 dpi TSPL model | 600 |

  The stream does not declare its resolution, so the queue is the only source of the
  `dpi` field. Write down the exact driver model and version of each queue.

### Capture one case

1. In LibreOffice Draw, set the page to the label size of the row and the margins to
   zero. Build the label from its row. Type the data of the row exactly.
2. `PF` in a row means printer fonts: choose the fonts the driver adds to the font list
   for text, and its barcode fonts for barcodes. The driver then sends text and barcode
   commands. `TT` means the named element uses a TrueType font, which the driver sends as
   an image. A row that asks for `TT` or a picture does so on purpose.
3. Print one label to the queue of the row and save the file as `<name>.prn` with the
   name of the row.
4. Do not open the file in an editor that rewrites line ends or the encoding. Copy it into
   `cases/` as it is.
5. Write `<name>.json` next to it:

   ```json
   {
     "language": "zpl",
     "dpi": 203,
     "torture": true,
     "locked": false,
     "provenance": {
       "origin": "authoring-tool",
       "tool": "LibreOffice Draw",
       "version": "<full version and build, from the About box>",
       "driver": "<driver name, version and printer model, from the queue properties>",
       "note": "Printed to file from an empty page. <PF or TT, as in the row>"
     }
   }
   ```

6. Run the corpus and read the line of the case in the summary:

   ```bash
   cargo test -p zetik-migrate --test golden_corpus -- --ignored --nocapture
   ```

   A failing torture case is expected at this stage and does not fail the run. Set
   `"locked": true` only for a case that passes.

`.gitattributes` marks `cases/*.prn` as binary, so Git keeps the bytes of the driver on
every platform. Check with `git diff --stat` that the size in the commit is the size of
the captured file.

### The 13 driver cases

Label sizes are width by height.

| Name | dpi | Label | Content | Stresses |
| --- | --- | --- | --- | --- |
| `torture-zpl-001-zdesigner-shipping` | 203 | 4 x 6 in | Sender "Halvard Freight, 12 Quarry Lane, Eastmere"; recipient "Brindle & Oak Foods, 4 Tannery Row, Westfold"; order `SO-104217`; Code 128 `HF104217A`; three rules, one frame. PF | Driver preamble, field placement, barcode with interpretation line |
| `torture-zpl-002-zdesigner-shelf-tag` | 300 | 2 x 1 in | Product "Oat biscuits 250 g"; price `3.49`; EAN-13 `2012345000018`. PF | EAN-13, large and small text on a small label |
| `torture-zpl-003-zdesigner-rotated-bin` | 203 | 4 x 2 in | Bin `A-14-03` rotated 90 degrees; Code 39 `A1403`. PF | Rotated text and barcode |
| `torture-zpl-004-zdesigner-truetype-title` | 203 | 4 x 3 in | Title "FRAGILE - HANDLE WITH CARE" in a TrueType font; body "Glassware, 6 units" in a printer font; Code 128 `GW000612`. TT title only | Text sent as an image next to native text |
| `torture-zpl-005-zdesigner-logo` | 300 | 3 x 2 in | A 1-bit square picture of a black circle, 200 dots wide; text "Kestrel Pharma (fictitious)". PF | Embedded picture as the driver encodes it |
| `torture-zpl-006-zdesigner-accents` | 203 | 4 x 2 in | "Crème brûlée, pâte feuilletée, Käse, 12 °C, 4,50 €". PF | Character set selection and bytes outside ASCII |
| `torture-zpl-007-zdesigner-table` | 203 | 4 x 4 in | Packing list as a grid of 4 columns by 6 rows; items `PL-001` to `PL-005` with quantities. PF | Many lines and rectangles from a drawing program |
| `torture-zpl-008-zdesigner-micro-600dpi` | 600 | 1 x 0.5 in | Part `R-0402-10K`; Code 128 `R040210K`; one hairline frame. PF | 600 dpi geometry, one-dot strokes |
| `torture-tspl-001-tsc-shipping` | 203 | 100 x 150 mm | Same content as `torture-zpl-001`. PF | Driver preamble, `SET` lines, `TEXT` fonts |
| `torture-tspl-002-tsc-carton` | 203 | 100 x 100 mm | "CARTON 3 OF 12"; item `BX-2291`; quantity `24`; Code 128 `BX2291024`; frame of 8 dots. PF | Barcode with human-readable line, thick frame |
| `torture-tspl-003-tsc-truetype-price` | 203 | 60 x 40 mm | Price `12.90` in a TrueType font; product "Walnut oil 500 ml" in a printer font; EAN-13 `2112345000015`. TT price only | Text sent as `BITMAP` next to native text |
| `torture-tspl-004-tsc-accents` | 203 | 100 x 50 mm | Same text as `torture-zpl-006`. PF | `CODEPAGE` and bytes outside ASCII |
| `torture-tspl-005-tsc-cable-600dpi` | 600 | 40 x 12 mm | Cable `CB-0091-A`; Code 128 `CB0091A`; one hairline rule. PF | 600 dpi, very short label |

A case the driver cannot produce as written (no barcode font for the symbology, no 600 dpi
model) keeps its name and its purpose: change the row in the same pull request and say
what changed.

## Hand-written cases

These 12 cases stand in for BarTender and NiceLabel output. Write each stream from the
Zebra and TSC programming manuals, with the commands and the structure a design tool
relies on: a setup preamble, fields placed by their baseline, text blocks, escapes, stored
objects. Do not look at a stream BarTender or NiceLabel produced while writing one.

Name the file `<name>.zpl` or `<name>.tspl`. The record says why the case is hand-written:

```json
{
  "language": "zpl",
  "dpi": 203,
  "torture": true,
  "locked": false,
  "provenance": {
    "origin": "hand-written",
    "note": "Stands in for design-tool output: the BarTender EULA (3.2(g)) and the NiceLabel EULA (2(a)(x), 2(b)(i)) forbid producing this case with the tools. Written from the ZPL II manual."
  }
}
```

| Name | dpi | Label | Content | Stresses |
| --- | --- | --- | --- | --- |
| `torture-zpl-009-hw-sscc-pallet` | 203 | 4 x 6 in | GS1-128 with SSCC `(00)002012345000000018`; text "PALLET 1 OF 4", gross weight `412.5 kg`, lot `L-7741` | GS1-128 function characters, subset C digits, `^FT` placement |
| `torture-zpl-010-hw-food-allergens` | 300 | 3 x 4 in | "Seeded rye loaf 800 g"; ingredients paragraph of 40 words with "WHEAT, RYE, SESAME" in capitals; best before `2027-03-14`; lot `B-2291` | Text block with wrapping (`^FB`) |
| `torture-zpl-011-hw-gs1-datamatrix` | 300 | 2 x 2 in | GS1 Data Matrix `(01)02012345000018(17)270314(10)KP7741`; the same values as text | Data Matrix (`^BX`), FNC1, `^FH` escapes |
| `torture-zpl-012-hw-serialized` | 203 | 3 x 1 in | Serial `SN000501` as a printer-side counter, increment 1; Code 128 of the same serial | `^SN` and `^SF` inside a tool-style format |
| `torture-zpl-013-hw-stored-logo` | 203 | 4 x 3 in | A black circle 200 dots wide, downloaded once and recalled twice; text "Halvard Freight" | `~DG` and `^XG` |
| `torture-zpl-014-hw-reverse-table` | 203 | 4 x 4 in | Grid of 4 columns by 6 rows; header row reversed; items `PL-001` to `PL-005` | `^FR` over boxes and text, `^LR` |
| `torture-zpl-015-hw-jewelry-600dpi` | 600 | 2 x 0.5 in | SKU `JW-55021`; price `149.00`; Code 128 `JW55021` with a module of 2 dots | 600 dpi, narrow barcode module, setup preamble (`^MM`, `^PR`, `^MD`) |
| `torture-tspl-006-hw-carton-reverse` | 203 | 100 x 100 mm | "CARTON 1 OF 1"; Code 128 `NL000101`; reversed banner "THIS SIDE UP" | `REVERSE` over text |
| `torture-tspl-007-hw-qr-asset` | 300 | 50 x 30 mm | Asset `AT-000318`; QR code `https://example.com/a/AT-000318` | `QRCODE`, small label at 300 dpi |
| `torture-tspl-008-hw-pharmacy` | 300 | 70 x 35 mm | "Kestrel Pharma (fictitious) - Saline 0.9 % 10 ml"; lot `KP7741`; expiry `2027-03`; Data Matrix `KP7741-2703` | `DMATRIX`, dense small text |
| `torture-tspl-009-hw-rotated-rack` | 203 | 100 x 50 mm | Rack `R-07` rotated 270 degrees; Code 128 `RACK07`; two boxes that share an edge | Rotation, `DIRECTION 1`, adjoining boxes |
| `torture-tspl-010-hw-logo-carton` | 203 | 100 x 100 mm | A black circle 200 dots wide; "CARTON 2 OF 2"; Code 128 `NL000202` | `BITMAP` in mode 0 over drawn content, `PUTBMP` |

## Data rules

Every value above is invented. Keep it that way:

- Companies, people and streets do not exist. Web addresses use `example.com`.
- GS1 numbers use the restricted prefixes `020` to `029`, `040` to `049` and `200` to `299`,
  which are never assigned to a company. Check digits are valid, so a tool accepts them.
  SSCC values start with extension digit `0` and one of these prefixes.
- Lot, serial and order numbers are the ones of the row. Do not paste a number from a
  real shipment, product or patient.
- Start from an empty page, never from a customer template.

## Hand over

One pull request may carry all the cases. Its body lists, for each queue, the driver name,
version and printer model, the LibreOffice version, and how many torture cases pass.
