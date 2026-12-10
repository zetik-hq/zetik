# Golden corpus

The golden corpus measures how faithfully Zetik reproduces labels written for other
printers. Each case is a legacy stream. The runner imports it in strict mode, renders the
imported document with Zetik, and compares the result with the reference raster of the
stream.

The complete corpus has 100 cases: 25 torture cases and 75 ordinary cases. An
ordinary case is written by hand. A torture case is real printer driver output, or a
stream written by hand in its place where a tool could not be used; see "License terms".
No case contains customer data. Every name, address, lot and serial number in this
directory is invented.

## Run it

```bash
cargo test -p zetik-migrate --test golden_corpus -- --ignored --nocapture
```

`scripts/verify.sh` runs the same command as its `corpus` step, and the `golden-corpus` CI
job runs it on every pull request. The run needs no secret and no network service.

The run prints a summary: passing cases, passing torture cases, and the rate of passing
layers, overall and per element kind. When the environment variable
`GOLDEN_CORPUS_SUMMARY` names a file, the summary is also appended to that file. The CI
job points it at the job summary.

## Case format

A case is two files with the same name in `cases/`:

| File | Content |
| --- | --- |
| `<name>.zpl`, `<name>.tspl` or `<name>.prn` | The legacy stream, byte for byte |
| `<name>.json` | The record of the case |

The extension gives the language: `.zpl` is ZPL II and `.tspl` is TSPL. A `.prn` file is
driver output in either language; its record says which one. A stream whose extension
contradicts its record fails.

The record of a torture case:

```json
{
  "language": "zpl",
  "dpi": 203,
  "torture": true,
  "locked": false,
  "provenance": {
    "origin": "authoring-tool",
    "tool": "Example Label Designer",
    "version": "1.2.3",
    "driver": "Example printer driver 4.5 for a 203 dpi printer",
    "note": "Printed to file from the template pallet-label."
  }
}
```

| Field | Values | Meaning |
| --- | --- | --- |
| `language` | `zpl`, `tspl` | Language of the stream |
| `dpi` | `203`, `300`, `600` | Resolution the stream was produced for. The stream does not declare it |
| `torture` | `true`, `false` | `true` for a torture case; [TORTURE.md](TORTURE.md) lists them |
| `locked` | `true`, `false` | `true` once the case has passed. From then on a failure fails the run |
| `provenance.origin` | `hand-written`, `authoring-tool` | Where the bytes come from |
| `provenance.tool` | text | Authoring tool. Required for `authoring-tool` |
| `provenance.version` | text | Version of the tool. Required for `authoring-tool` |
| `provenance.driver` | text | Printer driver and its version. Required for `authoring-tool` |
| `provenance.note` | text | Free remark. Required for a hand-written torture case, to say why |

All fields except the optional provenance fields are required. An unknown field is an
error, so a misspelled `locked` cannot switch the lock off. A stream without a record and
a record without a stream are errors too.

## When a case passes

A case passes when it imports in strict mode (no command outside the support matrix) and
its equivalence verdict is equivalent.

A command the engine skips (for example a Code 128 in mode N whose data holds a run of
digits) leaves the verdict incomplete, so the case fails, and the reason names the command.

An element outside native coverage (for example a barcode whose module is below the
minimum width, or a box that runs past the label edge) is imported as a raster fallback:
an image layer with the same dots. The verdict judges it with the dot rule, so the case
can still pass.

A torture case has one more rule: raster fallback may cover only what the stream already
carried as an image (`^GF`, `~DG`, `BITMAP`). It fails when the import report lists a
text, a barcode or a shape among its `raster_fallbacks`, even with an equivalent verdict,
and the reason names the command and its line.

## When the run fails

- A locked case fails.
- Fewer than 23 of the 25 torture cases pass. `TORTURE_THRESHOLD_ENFORCED` in the harness
  switches this rule; it has been `true` since the support matrix reached 23 of 25.
- The corpus cannot be loaded: missing or invalid record, missing stream.

A failing case that is not locked does not fail the run. It is listed in the summary with
its reason, and the per-layer rate shows how close it is.

## Add a case

1. Put the stream in `cases/` under a new name. Use the prefix `hw-` for a hand-written
   case and `torture-` for a torture case, then the language, a number and a short slug:
   `hw-zpl-046-dock-door`, `torture-tspl-002-hw-carton`.
2. Write `<name>.json` next to it with `"locked": false`.
3. Run the corpus. If the case uses a command outside the support matrix, add the command
   to the engine first: the command scope is driven by the corpus.
4. When the case passes, set `"locked": true` in the same pull request. The summary lists
   the cases that pass but are not locked yet.

Never unlock a case to make the run pass. Unlocking is a reviewed decision with the reason
in the pull request.

For a torture case, also:

- Read the license terms of the tool before committing its output. If they forbid
  publishing it, write the stream by hand instead, set `"origin": "hand-written"`, and
  give the reason in `note`.
- Use a fictitious label. Do not start from a customer template.
- Commit the bytes as the tool wrote them. Do not reformat the stream.

## License terms

The terms of each tool were read on 2026-12-09, on the publisher's site, before any output
was committed. This is the maintainers' reading, not legal advice. Read the terms again
when a tool or a driver changes version: the license an installer shows is the one that
binds.

| Tool | Terms read | What they say | Conclusion |
| --- | --- | --- | --- |
| BarTender | [End User License Agreement by Seagull Software, LLC](https://www.bartendersoftware.com/legal/consolidated-eula), undated | No clause on the output itself. 3.2(g) forbids using the software to develop a product that competes with a Seagull product. 3.2(e) forbids publishing performance information or benchmarks about it. 2.6.8 limits a trial to evaluation before purchase and excludes competitive analysis | Not used. Cases written by hand |
| Seagull-made Zebra and TSC drivers | The same agreement: its definition of the software includes drivers. The separate driver agreement could not be found | 3.2(g) and 3.2(e) apply | Not used |
| NiceLabel Designer | [NiceLabel End User License Agreement](https://www.loftware.com/about-us/legal/end-user-license-agreement), revised February 2023 | 2(b)(i) forbids using a single-user license to generate printer language files for a print system that is not NiceLabel. 2(a)(x) forbids using the software for competitive analysis or to develop a competing product | Not used. Cases written by hand |
| Loftware-made TSC driver | No license shown before the download | Unknown | Not used |
| CUPS Zebra ZPL driver (`rastertolabel`) | Apache License 2.0, as shipped with CUPS 2.4 | No condition on the output | Used for the 8 ZPL driver cases |
| Zebra ZDesigner driver | [End User License Agreement (Unrestricted Software)](https://www.zebra.com/us/en/support-downloads/eula/unrestricted-eula.html), undated. That this agreement covers the driver is inferred from where Zebra publishes the driver documentation | No clause on the output, on benchmarks or on competing products. 1(A) limits software provided with Zebra hardware to internal business purposes in support of that hardware | Not used: it needs Windows, and the CUPS driver has clearer terms |
| TSC's own driver | No license text found on tscprinters.com, for the Windows or the Linux driver | Unknown | Not used. Its 5 cases are written by hand |

Zetik imports labels designed with these tools, so it is a competing product in the sense
of the BarTender and NiceLabel clauses. Their cases are therefore written by hand from
the printer language manuals, without looking at a stream the tools produced, and their
records say so. The corpus summary names no authoring tool.

The cases, their sources and the capture procedure are in [TORTURE.md](TORTURE.md).

## The 75 hand-written cases

The hand-written cases cover the support matrix one feature at a time, then in
combination. They are written by the maintainers from the printer language manuals, with
invented data, and their provenance is `hand-written`. 45 are ZPL II and 30 are TSPL.

| Group | Content | ZPL | TSPL |
| --- | --- | --- | --- |
| Shapes | Frames, rules, filled blocks, thick and thin strokes | 6 | 4 |
| Text | Font sizes, default font, long lines, text near the label edge, field blocks, hexadecimal escapes, TSPL bitmap fonts | 9 | 6 |
| Barcodes | Code 128 at several module widths and heights, with digits, letters and mixed data; GS1 Data Matrix, EAN-13, QR Code | 9 | 6 |
| Reverse areas | Reverse boxes over filled areas and over text | 4 | 2 |
| Layout | Label home or reference point, label sizes, 300 and 600 dpi | 5 | 4 |
| Complete labels | Shipping, shelf, bin, pallet, food, pharmacy, returns, asset and work order labels that mix every group | 8 | 6 |
| Embedded images | Logos carried by the stream (`^GF`, `~DG`, `BITMAP`, `PUTBMP`), kept as raster layers | 4 | 2 |
| Total | | 45 | 30 |

All 75 cases are committed and locked.

| Group | Cases |
| --- | --- |
| Shapes | `hw-zpl-001-frame`, `hw-zpl-002-rules`, `hw-zpl-003-filled-blocks`, `hw-zpl-014-stroke-widths`, `hw-zpl-015-nested-frames`, `hw-zpl-016-grid`, `hw-tspl-001-frame-and-rules`, `hw-tspl-002-filled-blocks`, `hw-tspl-007-stroke-widths`, `hw-tspl-008-grid` |
| Text | `hw-zpl-004-text-sizes`, `hw-zpl-005-default-font`, `hw-zpl-017-long-line`, `hw-zpl-018-text-near-edge`, `hw-zpl-019-baseline-fields`, `hw-zpl-020-field-block`, `hw-zpl-021-hex-escapes`, `hw-zpl-022-headline-sizes`, `hw-zpl-023-small-print`, `hw-tspl-003-text-sizes`, `hw-tspl-009-long-line`, `hw-tspl-010-text-near-edge`, `hw-tspl-011-bitmap-fonts`, `hw-tspl-012-scaled-bitmap-font`, `hw-tspl-013-small-print` |
| Barcodes | `hw-zpl-006-code128`, `hw-zpl-007-code128-modules`, `hw-zpl-013-code128-digits`, `hw-zpl-024-code128-heights`, `hw-zpl-025-code128-letters`, `hw-zpl-026-code128-mixed`, `hw-zpl-027-code128-baseline`, `hw-zpl-028-gs1-datamatrix`, `hw-zpl-029-code128-wide-module`, `hw-tspl-004-code128`, `hw-tspl-014-code128-modules`, `hw-tspl-015-code128-heights`, `hw-tspl-016-code128-readable`, `hw-tspl-017-ean13`, `hw-tspl-018-qr-and-datamatrix` |
| Reverse areas | `hw-zpl-008-reverse-banner`, `hw-zpl-030-reverse-text`, `hw-zpl-031-label-reverse`, `hw-zpl-032-reverse-checker`, `hw-tspl-005-reverse-banner`, `hw-tspl-019-reverse-text` |
| Layout | `hw-zpl-009-label-home`, `hw-zpl-011-shelf-tag-300dpi`, `hw-zpl-033-small-label`, `hw-zpl-034-tag-600dpi`, `hw-zpl-035-label-home-300dpi`, `hw-tspl-020-reference-point`, `hw-tspl-021-small-label`, `hw-tspl-022-bay-300dpi`, `hw-tspl-023-tag-600dpi` |
| Complete labels | `hw-zpl-010-shipping`, `hw-zpl-012-warehouse-bin`, `hw-zpl-036-pallet`, `hw-zpl-037-food`, `hw-zpl-038-pharmacy`, `hw-zpl-039-returns`, `hw-zpl-040-asset-tag`, `hw-zpl-041-work-order`, `hw-tspl-006-carton`, `hw-tspl-024-shipping`, `hw-tspl-025-shelf-tag`, `hw-tspl-026-pallet`, `hw-tspl-027-food`, `hw-tspl-028-pharmacy` |
| Embedded images | `hw-zpl-042-graphic-field`, `hw-zpl-043-two-graphic-fields`, `hw-zpl-044-stored-graphic`, `hw-zpl-045-logo-header`, `hw-tspl-029-bitmap`, `hw-tspl-030-stored-bmp` |

The cases stay inside the support matrix. Three limits of the matrix shape them:

- A ZPL `^BX` symbol carries GS1 data that starts with FNC1, with an explicit escape
  character. The GTINs are invented, in a restricted-circulation range.
- A ZPL `^BC` symbol has no interpretation line. TSPL covers the human-readable line.
- A ZPL `^A0` font has equal height and width.

A new hand-written case takes the next free number of its language. Each case is added locked, by the steps of "Add a case". The 25 torture cases are tracked
separately in [TORTURE.md](TORTURE.md): 8 are printer driver output, captured on Linux
through CUPS, and 17 are written by hand.

## Tolerance calibration

The comparator starts from the tolerances of the equivalence specification: 1 dot for
shapes, reverse areas and graphics, 2 dots for each edge of a text bounding box. Barcodes
have no tolerance: symbology, data, module width and position must be identical.

The calibration run judges the whole corpus with other pairs around these values:

```sh
cargo test -p zetik-migrate --test golden_corpus -- --ignored --nocapture tolerance_calibration
```

Result on the 100 cases (509 judged layers), support matrix 1.16.0:

| Shapes | Text | Passing cases | Passing layers |
| --- | --- | --- | --- |
| 0 | 0 | 41 / 100 | 269 / 509 |
| 1 | 0 | 41 / 100 | 269 / 509 |
| 0 | 2 | 98 / 100 | 509 / 509 |
| 1 | 1 | 98 / 100 | 509 / 509 |
| 1 | 2 | 98 / 100 | 509 / 509 |
| 2 | 2 | 98 / 100 | 509 / 509 |
| 2 | 3 | 98 / 100 | 509 / 509 |
| 3 | 4 | 98 / 100 | 509 / 509 |

What the figures say:

- Shapes already match dot for dot. The 1 dot tolerance is unused margin on this corpus.
- Text needs 1 dot. With 0, 240 text layers fail: the legacy interpreter and the Zetik
  renderer round a text box to different dots. With 1, all of them pass, so the 2 dot
  tolerance keeps one dot of margin.
- No tolerance changes the two cases that fail. `torture-zpl-015-hw-jewelry-600dpi` and
  `torture-tspl-005-hw-cable-600dpi` carry a Code 128 at 600 dpi with a module under the
  0.190 mm floor of the IR. Their barcode becomes a raster fallback, which a torture case
  refuses at any tolerance.
- A looser pair than (1, 2) lets nothing more through, so there is no reason to raise it.

The tolerances stay at 1 and 2. The run compares the legacy interpreter of the engine
with the Zetik renderer. It does not measure a printed label: the distance between the
interpreter and a real printer is checked on hardware, outside this corpus.

Run the calibration again when the text shaping, a renderer rounding rule or the
tolerances change, and update the table. Changing a tolerance invalidates every
certificate issued with the previous value.
