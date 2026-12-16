---
status: accepted
---

# Split Commercial Portal Backend and B2B Customer/Partner Portals into EPIC 4.4

EPIC 4.3 delivers the 100% static **Product-Led Web Portal** (`apps/web-portal`): 6 bilingual EN/FR prerendered routes (`/`, `/checker`, `/playground`, `/tco`, `/pricing`, `/downloads` and `/fr/*`), the 4-scenario **Zetik Playground** running entirely client-side on `zetik-wasm`, the interactive 36-month TCO/ROI simulator with client-side PDF generation, transparent pricing, and the Air-Gap Download Center. The authenticated **Commercial Portal Backend** (`zetik-portal` on Axum and PostgreSQL 17), the B2B Customer & License Portal (EU VIES VAT lookup, 60-day PDF quotes, PO upload, SEPA B2B Direct Debit / dedicated-IBAN wire / card checkout, Factur-X EN 16931 PDF/A-3 invoicing, live `.zlic` + animated 3-QR Fountain Code generator, Mode A online monthly renewal API/client, `.zdiag`/`.zfix` air-gap support dropbox, customer document vault), and the Self-Service Integrator Partner Portal (instant NFR Enterprise license issuance, 30-day Shadow Mode Partner Trial Claim Tokens, 15%/20% recurring commission tracking, buy-resell billing) move to EPIC 4.4. This extends ADR-0002 and ADR-0014: orthogonal engineering tracks with different deployment models and test environments ship in separate EPICs.

## Considered Options

- **Ship the static Product-Led Web Portal and the Axum/PostgreSQL Commercial Portal Backend together in EPIC 4.3.** Rejected because it couples a zero-backend, air-gap-verifiable static frontend to payment processors, VIES VAT APIs, Factur-X invoicing, and PostgreSQL state, inflating blast radius and delaying the public product-led launch.
- **Keep a thin stub backend in EPIC 4.3 for pricing and license previews.** Rejected because `apps/web-portal` must remain 100% static with zero runtime network dependencies, and stubbed commercial flows violate repository standards.
- **Ship the 100% static Product-Led Web Portal in EPIC 4.3 and split the Commercial Portal Backend, B2B Customer & License Portal, and Integrator Partner Portal into EPIC 4.4** (chosen).

## Consequences

- EPIC 4.3 stays 100% static, air-gap verified by `scripts/check-airgap-bundles.sh` and Playwright `installAirGapGuard`, and fully testable inside `scripts/verify.sh` without external payment or VAT services.
- `zetik-wasm` remains strictly `AGPL-3.0-only` Community code depending only on existing Community workspace crates (`zetik-migrate`, `zetik-crypto`) with zero Enterprise dependencies.
- `PROGRESS.md` will mark EPIC 4.3 complete and list EPIC 4.4 (Commercial Portal Backend, B2B Customer & License Portal, and Integrator Partner Portal) as the immediate next EPIC in Milestone 4 when EPIC 4.3 closes.
