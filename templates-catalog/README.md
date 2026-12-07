# Pre-Certified Industrial Templates Catalog

Contains the 25 pre-certified industrial Zetik IR v1.0 (`LabelDocument`) templates organized across four industrial family directories and indexed by [`manifest.json`](./manifest.json).

## Directory Structure

- `logistics/` (7 templates) — GS1 A5 Pallet (SSCC-18), Homogeneous Case/Carton (GS1-128 & ITF-14), Cross-Docking Heterogeneous Pallet with automatic sequential pagination, Carrier Parcel (4x6 in), Retail EAN-13 + Sunrise 2027 QR, and Warehouse Bin Location.
- `agrifood/` (6 templates) — Variable Weight-Price Fresh Deli (60x80 mm) and Seafood (80x100 mm) with EU INCO 1169/2011 14-allergen auto-bolding, EU oval health mark, DLC expressions, and GS1 DataMatrix; EU Wine & Spirits QR e-label back label (Reg. 2021/2117) and 6-bottle export carton; Frozen Cold-Chain; and Fresh Produce Crate.
- `manufacturing/` (6 templates) — GALIA/ODETTE & VDA 4994 landscape automotive master (210x148 mm), EU Battery Digital Product Passport 2027 rating plate and EV module passport (GS1 Digital Link QR + `KMAC256` AI `91` auth tag slot), 600 dpi PCB micro-DataMatrix (30x15 mm), Industrial Asset Rating Plate, and Cable/Reel Traceability.
- `chemicals-healthcare/` (6 templates) — Bicolor red/black GHS/CLP labels (`die_cut_bicolor_ghs`) for 200 L drums (A5), 20 L jerrycans (A6), and 1 L lab bottles (A7); EU MDR / FDA Medical Device UDI box and sterile pouch labels (ISO 15223-1); and Pharma EU FMD / DSCSA serialized unit packs.

## Catalog Manifest (`manifest.json`)

`manifest.json` (`schema_version: "1.0"`) provides a strictly typed index consumed by Zetik Studio and Rust CI:

- `families[]`: `{ id, title: { en, fr }, description: { en, fr } }`
- `templates[]`: `{ id, family, path, title: { en, fr }, description: { en, fr }, width_mm, height_mm, target_dpi, regulatory_profile, audit_regulatory_profile, validation_profile, reference_date, holiday_country, tags, sample_data }`

Every referenced `.zetik.json` file is a pure `LabelDocument` v1.0 payload (integer micrometers `i64`, typed ERP variables, no UI-only wrapper fields).

## Continuous Grade A Certification in CI

All 25 templates are continuously certified by the Rust integration test suite in [`crates/zetik-wasm/tests/templates_catalog.rs`](../crates/zetik-wasm/tests/templates_catalog.rs):

```bash
cargo test -p zetik-wasm --test templates_catalog
```

For each template with its default `sample_data`, CI asserts:
1. Valid `LabelDocument` v1.0 JSON matching the manifest's `width_mm`/`height_mm` dimensions.
2. `IsoOpticalGrade::A` with zero IR errors, zero IR warnings, zero render diagnostics, valid Quiet Zones, and zero Dot-Snapping promotions via `audit_gs1_and_dpi_inner`.
3. Non-empty, error-free compilation across `zpl2`, `tspl2`, and `pdf_a2b` via `compile_to_printer_lang_inner`.
