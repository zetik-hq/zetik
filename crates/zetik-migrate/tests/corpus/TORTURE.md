# Torture cases: production kit

The 25 torture cases are the hardest streams of the corpus: what a printer driver or an
authoring tool sends, not what a manual shows. This page says where each case comes from,
which label to build, how to capture the bytes, and how to file the case. The case format
and the pass rules are in [README.md](README.md).

## Where the cases come from

The license terms decide the source; see "License terms" in the README.

| Source | Cases | Origin in the record |
| --- | --- | --- |
| CUPS Zebra ZPL driver (`rastertolabel`), fed by LibreOffice Draw | 8 ZPL | `authoring-tool` |
| Written by hand in place of TSC driver output | 5 TSPL | `hand-written` |
| Written by hand in place of BarTender and NiceLabel output | 7 ZPL, 5 TSPL | `hand-written` |

BarTender, NiceLabel, the Seagull-made drivers and the Loftware-made drivers are not used:
their terms forbid this use. Do not run them to produce a case, and do not copy a stream
they produced. Never record a stream written by hand as `authoring-tool`.

## Driver cases

The driver cases are captured on Linux. No print queue is needed: the two steps a queue
would run are run by hand, so the bytes land in a file.

### What you need

- LibreOffice, CUPS with its sample drivers, cups-filters and Ghostscript.
- The description of the printer model. For ZPL:

  ```bash
  /usr/lib/cups/daemon/cups-driverd cat drv:///sample.drv/zebra.ppd > zebra.ppd
  ```

CUPS ships no TSPL driver, and no license text was found for TSC's own Linux driver. The
five TSPL cases planned as driver output are therefore written by hand; see
"Hand-written cases".

The stream does not declare its resolution, so the `Resolution` option of the capture is
the only source of the `dpi` field.

### Capture one case

1. Draw the label of the row on a page of the label size, with no margin, as an SVG or a
   Draw document. Type the data of the row exactly. Barcodes are drawn as bars: the driver
   has no barcode command.
2. Let LibreOffice Draw render it to PDF, as it does when it prints:

   ```bash
   soffice --headless --convert-to pdf <name>.svg
   ```

3. Run the driver. Width and height are in points, 72 to the inch:

   ```bash
   cupsfilter -p zebra.ppd -m application/vnd.cups-raster \
     -o PageSize=Custom.<width>x<height> -o Resolution=<dpi>dpi <name>.pdf > <name>.ras
   PPD=$PWD/zebra.ppd /usr/lib/cups/filter/rastertolabel 1 user <name> 1 \
     "PageSize=Custom.<width>x<height> Resolution=<dpi>dpi" <name>.ras > <name>.prn
   ```

4. Copy `<name>.prn` into `cases/` as it is. Do not open it in an editor that rewrites
   line ends or the encoding.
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
       "version": "<full version and build, from soffice --version>",
       "driver": "<CUPS version, filter, model and PPD version; cups-filters and Ghostscript versions>",
       "note": "<how the job reached the driver>. All data invented."
     }
   }
   ```

6. Run the corpus and read the line of the case in the summary:

   ```bash
   cargo test -p zetik-migrate --test golden_corpus -- --ignored --nocapture
   ```

   A failing torture case is expected at this stage and does not fail the run. Set
   `"locked": true` only for a case that passes.

`.gitattributes` marks `cases/*.prn` as binary and turns off line-end conversion for
`cases/*.zpl` and `cases/*.tspl`, so Git keeps the bytes of every stream on every platform.

### The 8 driver cases

Label sizes are width by height. The CUPS driver sends every label as one compressed
image (`~DG`, then `^XG`), so a case stresses the image path and the commands around it,
whatever the label shows.

| Name | dpi | Label | Content | Stresses |
| --- | --- | --- | --- | --- |
| `torture-zpl-001-cups-shipping` | 203 | 4 x 6 in | Sender "Halvard Freight, 12 Quarry Lane, Eastmere"; recipient "Brindle & Oak Foods, 4 Tannery Row, Westfold"; order `SO-104217`; Code 128 `HF104217A`; three rules, one frame | Driver preamble (`^PO`, `^MN`), a full-page compressed image |
| `torture-zpl-002-cups-shelf-tag` | 300 | 2 x 1 in | Product "Oat biscuits 250 g"; price `3.49`; EAN-13 `2012345000018` | 300 dpi, small label |
| `torture-zpl-003-cups-rotated-bin` | 203 | 4 x 2 in | Bin `A-14-03` rotated 90 degrees; Code 39 `A1403`, upright and rotated | Rotated content inside the image |
| `torture-zpl-004-cups-truetype-title` | 203 | 4 x 3 in | Title "FRAGILE - HANDLE WITH CARE" in a serif font; body "Glassware, 6 units" in a monospaced font; Code 128 `GW000612` | Three font families as dots |
| `torture-zpl-005-cups-logo` | 300 | 3 x 2 in | A black circle 200 dots wide; text "Kestrel Pharma (fictitious)" | Curved edges, long repeated rows |
| `torture-zpl-006-cups-accents` | 203 | 4 x 2 in | "Crème brûlée, pâte feuilletée, Käse, 12 °C, 4,50 €" | Accented text that reaches the printer as an image |
| `torture-zpl-007-cups-table` | 203 | 4 x 4 in | Packing list as a grid of 4 columns by 6 rows; items `PL-001` to `PL-005` with quantities | Many thin lines in the image |
| `torture-zpl-008-cups-micro-600dpi` | 600 | 1 x 0.5 in | Part `R-0402-10K`; Code 128 `R040210K`; one frame one dot thick | 600 dpi, one-dot strokes |

A case the driver cannot produce as written keeps its name and its purpose: change the
row in the same pull request and say what changed.

## Hand-written cases

These 17 cases stand in for tool output: 12 for design-tool output and 5 for the TSC
driver. The 12 stand in for design tools in general, not for BarTender or NiceLabel one by
one. Write each stream from the Zebra and TSC programming manuals, with the commands and
the structure a design tool relies on: a setup preamble, fields placed by their baseline,
text blocks, escapes, stored objects. Do not look at a stream BarTender or NiceLabel produced while writing one.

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

The five cases that stand in for TSC driver output give their own reason in the note: no
license text was found for the driver, so it was not used.

| Name | dpi | Label | Content | Stresses |
| --- | --- | --- | --- | --- |
| `torture-zpl-009-hw-sscc-pallet` | 203 | 4 x 6 in | GS1-128 with SSCC `(00)002012345000000018`; text "PALLET 1 OF 4", gross weight `412.5 kg`, lot `L-7741`; sender line "Halvard Freight, 12 Quarry Lane, Eastmere" | GS1-128 function characters, subset C digits, `^FT` placement |
| `torture-zpl-010-hw-food-allergens` | 300 | 3 x 4 in | "Seeded rye loaf 800 g"; ingredients paragraph of 40 words with "WHEAT, RYE, SESAME" in capitals; best before `2027-03-14`; lot `B-2291` | Text block with wrapping (`^FB`) |
| `torture-zpl-011-hw-gs1-datamatrix` | 300 | 2 x 2 in | GS1 Data Matrix `(01)02012345000018(17)270314(10)KP7741`; the same values as text | Data Matrix (`^BX`), FNC1, `^FH` escapes |
| `torture-zpl-012-hw-serialized` | 203 | 3 x 1 in | Serial `SN000501` as a printer-side counter, increment 1; Code 128 of the same serial | `^SN` and `^SF` inside a tool-style format |
| `torture-zpl-013-hw-stored-logo` | 203 | 4 x 3 in | A black circle 200 dots wide, downloaded once and recalled twice; text "Halvard Freight" and "12 Quarry Lane, Eastmere" | `~DG` and `^XG` |
| `torture-zpl-014-hw-reverse-table` | 203 | 4 x 4 in | Grid of 4 columns by 6 rows; header row reversed; items `PL-001` to `PL-005` | `^FR` over boxes and text, `^LR` |
| `torture-zpl-015-hw-jewelry-600dpi` | 600 | 2 x 0.5 in | SKU `JW-55021`; price `149.00`; Code 128 `JW55021` with a module of 2 dots | 600 dpi, narrow barcode module, setup preamble (`^MM`, `^PR`, `^MD`) |
| `torture-tspl-001-hw-shipping` | 203 | 100 x 150 mm | Same content as `torture-zpl-001`, plus "ROUTE E-07" | Full setup preamble, every `SET` line, scalable font at five sizes |
| `torture-tspl-002-hw-carton` | 203 | 100 x 100 mm | "CARTON 3 OF 12"; item `BX-2291`; quantity `24`; Code 128 `BX2291024`; frame of 8 dots | Thick frame, `128M` with a manual start code |
| `torture-tspl-003-hw-price` | 203 | 60 x 40 mm | Price `12.90`; product "Walnut oil 500 ml"; EAN-13 `2112345000015` | Small label, `COUNTRY`, check digit left to the printer |
| `torture-tspl-004-hw-accents` | 203 | 100 x 50 mm | Same text as `torture-zpl-006` | Windows-1252 bytes under `CODEPAGE 1252` |
| `torture-tspl-005-hw-cable-600dpi` | 600 | 40 x 12 mm | Cable `CB-0091-A`; Code 128 `CB0091A`; one hairline rule | 600 dpi, very short label, one-dot rule |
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

One pull request may carry all the cases. Its body gives the driver, its version and the
printer model, the LibreOffice version, and how many torture cases pass.
