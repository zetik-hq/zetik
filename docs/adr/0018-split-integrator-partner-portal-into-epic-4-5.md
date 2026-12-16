---
status: accepted
---

# Split Self-Service Integrator Partner Portal into EPIC 4.5

ADR-0017 split the authenticated **Commercial Portal Backend** (`crates/enterprise/zetik-portal` on Axum and PostgreSQL 19), the B2B Customer & License Portal, and the Self-Service Integrator Partner Portal out of EPIC 4.3 into EPIC 4.4. To deliver the core B2B commercial onboarding, Factur-X invoicing, Mode A/B PQC license authority, air-gap `.zdiag`/`.zfix` dropbox, and Customer Document Vault without delaying release on partner-channel accounting, this ADR splits the **Self-Service Integrator Partner Portal** (partner SIRET/VAT signup, instant NFR Enterprise `.zlic` issuance, 30-day Shadow Mode Partner Trial Claim Tokens, 15%/20% recurring commission ledger, and buy-resell billing) into **EPIC 4.5**.

Both EPIC 4.4 and EPIC 4.5 share the same commercial Rust crate (`crates/enterprise/zetik-portal`), embedded bilingual SPA (`apps/portal-ui`), and PostgreSQL 19 database. EPIC 4.4 embeds partner-ready schema columns (`organizations.org_type`, `organizations.partner_id`, `subscriptions.partner_id`), reserves the `PartnerAdmin` RBAC role, and preserves `.zlic` module extensibility so EPIC 4.5 lands with zero breaking schema or protocol migrations.

## Considered Options

- **Deliver the B2B Customer & License Portal and the Self-Service Integrator Partner Portal together in EPIC 4.4.** Rejected because partner commission ledgers, buy-resell invoicing flows, NFR license rules, and Shadow Mode trial claim tokens are an independent business track that would double the review surface and delay core B2B commercial onboarding and Mode A license renewal.
- **Create a separate crate and database for the Partner Portal in EPIC 4.5.** Rejected because partners manage customer organizations, subscriptions, and `.zlic` licenses in the same relational model; splitting databases would duplicate authentication, billing, and license issuance state.
- **Deliver the Commercial Portal Backend and B2B Customer & License Portal in EPIC 4.4 and split the Self-Service Integrator Partner Portal into EPIC 4.5 on the same crate, UI app, and PostgreSQL 19 database** (chosen).

## Consequences

- EPIC 4.4 ships `crates/enterprise/zetik-portal` and `apps/portal-ui` covering B2B registration/auth/RBAC/TOTP, EU VIES VAT quotes, PO activation, Factur-X EN 16931 PDF/A-3b invoices, Mode A/B `.zlic` licensing with 3-QR/8-QR Fountain Code optical loops, `.zdiag`/`.zfix` air-gap support dropbox, and the Customer Document Vault.
- Partner-ready columns (`organizations.org_type`, `organizations.partner_id`, `subscriptions.partner_id`) and the reserved `PartnerAdmin` role exist from migration `001` in EPIC 4.4 so EPIC 4.5 requires zero destructive migrations.
- `PROGRESS.md` tracks EPIC 4.4 (Commercial Portal Backend & B2B Customer & License Portal) and EPIC 4.5 (Self-Service Integrator Partner Portal) as distinct Milestone 4 EPICs.
