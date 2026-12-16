# Embedded Font Licenses

The font assets in this directory are embedded statically in `zetik-render` to guarantee
deterministic, offline, bit-identical thermal rasterization across `x86_64`, `ARM64`, and
`wasm32-unknown-unknown`.

## 1. Inter (`Inter-Regular.ttf`, `Inter-Bold.ttf`)
- **Upstream**: Rasmus Andersson (`rsms/inter` v4.1), Latin-extended subset (`U+0020-007E`,
  `U+00A0-024F`, `U+2013-2014`, `U+2018-201F`, `U+2022`, `U+2026`, `U+20AC`, `U+2122`).
- **License**: SIL Open Font License 1.1 (`OFL-1.1`).

## 2. JetBrains Mono (`JetBrainsMono-Regular.ttf`, `JetBrainsMono-Bold.ttf`)
- **Upstream**: JetBrains s.r.o. (`JetBrains/JetBrainsMono`), Latin-extended subset.
- **License**: SIL Open Font License 1.1 (`OFL-1.1`).

## 3. Liberation Sans Narrow (`LiberationSansNarrow-Regular.ttf`, `LiberationSansNarrow-Bold.ttf`)
- **Upstream**: Red Hat, Inc. (`liberationfonts/liberation-sans-narrow` v1.07.5, unaltered).
- **License**: GNU General Public License v2.0 with the Red Hat Liberation Font Exception.

## 4. OCR-B (`OCRB-Regular.otf`)
- **Upstream**: Tsukurimashou Project / Matthew Skala & Norbert Schwarz (`fonts-ocr-b` 0.3,
  unaltered `OCRB.otf` implementing ISO 1073-2:1976 OCR-B).
- **License**: Public Domain / Permissive ("You may freely use, modify and/or distribute this
  file, without limitation.").
