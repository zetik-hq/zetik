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
- Fewer than 23 of the 25 torture cases pass, once the threshold is enforced. It is not
  enforced yet: `TORTURE_THRESHOLD_ENFORCED` in the harness is `false` until the support
  matrix reaches 23 of 25, and the summary reports the shortfall without failing the run.
- The corpus cannot be loaded: missing or invalid record, missing stream.

A failing case that is not locked does not fail the run. It is listed in the summary with
its reason, and the per-layer rate shows how close it is.

## Add a case

1. Put the stream in `cases/` under a new name. Use the prefix `hw-` for a hand-written
   case and `torture-` for a torture case, then the language, a number and a short slug:
   `hw-zpl-014-pallet`, `torture-tspl-002-hw-carton`.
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
| Text | Font sizes, default font, long lines, text near the label edge | 9 | 6 |
| Barcodes | Code 128 at several module widths and heights, with digits, letters and mixed data | 9 | 6 |
| Reverse areas | Reverse boxes over filled areas and over text | 4 | 2 |
| Layout | Label home or reference point, label sizes, 300 and 600 dpi | 5 | 4 |
| Complete labels | Shipping, shelf, bin, pallet, food and pharmacy labels that mix every group | 8 | 6 |
| Embedded images | Logos carried by the stream (`^GF`, `~DG`, `BITMAP`, `PUTBMP`), kept as raster layers | 4 | 2 |
| Total | | 45 | 30 |

First batch, committed with the runner: 12 ZPL cases (`hw-zpl-001` to `hw-zpl-012`) and
6 TSPL cases (`hw-tspl-001` to `hw-tspl-006`), all locked.

| Group | Cases |
| --- | --- |
| Shapes | `hw-zpl-001-frame`, `hw-zpl-002-rules`, `hw-zpl-003-filled-blocks`, `hw-tspl-001-frame-and-rules`, `hw-tspl-002-filled-blocks` |
| Text | `hw-zpl-004-text-sizes`, `hw-zpl-005-default-font`, `hw-tspl-003-text-sizes` |
| Barcodes | `hw-zpl-006-code128`, `hw-zpl-007-code128-modules`, `hw-tspl-004-code128` |
| Reverse areas | `hw-zpl-008-reverse-banner`, `hw-tspl-005-reverse-banner` |
| Layout | `hw-zpl-009-label-home`, `hw-zpl-011-shelf-tag-300dpi` |
| Complete labels | `hw-zpl-010-shipping`, `hw-zpl-012-warehouse-bin`, `hw-tspl-006-carton` |

One more case is committed unlocked because it does not pass yet:
`hw-zpl-013-code128-digits` (Barcodes). The engine skips a Code 128 in mode N whose data
holds a run of digits, because the Zetik encoder would compact the run with subset C. Lock
the case when the engine imports it.

Plan for the remaining 56 cases:

1. The other 32 ZPL cases, group by group in the order of the table. A group that needs a
   command outside the support matrix (other barcode symbologies, `^GF`, `~DG`) waits for
   that command to enter the matrix.
2. The other 24 TSPL cases in the same order, starting with the groups the TSPL support
   matrix already covers.
3. The embedded-image group last, in both languages, because it depends on raster
   fallback for images.

Each case is added locked, by the steps of "Add a case". The 25 torture cases are tracked
separately in [TORTURE.md](TORTURE.md): 8 are printer driver output, captured on Linux
through CUPS, and 17 are written by hand.
