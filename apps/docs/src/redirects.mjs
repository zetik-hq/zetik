/**
 * Single-source redirect map for Zetik Docs.
 *
 * Rework tickets add entries here whenever a legacy URL moves or is removed.
 * Use root-relative paths with leading and trailing slashes so keys match
 * `trailingSlash: "always"` and Cloudflare `html_handling: "auto-trailing-slash"`.
 * Target internal portal routes (such as `/contribute/` or `/fr/contribute/`)
 * rather than external URLs: Astro emits `<link rel="canonical" href="...">` in
 * static redirect stubs, which fails air-gap checks on cross-origin targets.
 *
 * @type {Record<string, string | { status: 300 | 301 | 302 | 303 | 304 | 307 | 308; destination: string }>}
 */
export const redirects = {
  // Install (moved from /installation/*)
  "/installation/linux-packages/": "/install/linux-packages/",
  "/installation/zetik-os-appliance/": "/install/zetik-os-appliance/",
  "/installation/docker-and-binaries/": "/install/docker-and-binaries/",
  "/installation/air-gapped-deployment/": "/install/air-gapped-deployment/",
  "/fr/installation/linux-packages/": "/fr/install/linux-packages/",
  "/fr/installation/zetik-os-appliance/": "/fr/install/zetik-os-appliance/",
  "/fr/installation/docker-and-binaries/": "/fr/install/docker-and-binaries/",
  "/fr/installation/air-gapped-deployment/": "/fr/install/air-gapped-deployment/",

  // Design a label (moved from /tutorials/studio-quickstart/)
  "/tutorials/studio-quickstart/": "/design-a-label/studio-quickstart/",
  "/fr/tutorials/studio-quickstart/": "/fr/design-a-label/studio-quickstart/",

  // Print (moved from /tutorials/edge-quickstart/ and /tutorials/station-quickstart/)
  "/tutorials/edge-quickstart/": "/print/edge-quickstart/",
  "/tutorials/station-quickstart/": "/print/station-quickstart/",
  "/fr/tutorials/edge-quickstart/": "/fr/print/edge-quickstart/",
  "/fr/tutorials/station-quickstart/": "/fr/print/station-quickstart/",

  // Supervise (moved from /tutorials/hub-quickstart/)
  "/tutorials/hub-quickstart/": "/supervise/hub-quickstart/",
  "/fr/tutorials/hub-quickstart/": "/fr/supervise/hub-quickstart/",

  // Connect your ERP or machines (moved from /integrations/*)
  "/integrations/odoo/": "/connect-your-erp-or-machines/odoo/",
  "/integrations/erpnext/": "/connect-your-erp-or-machines/erpnext/",
  "/integrations/dolibarr/": "/connect-your-erp-or-machines/dolibarr/",
  "/integrations/enterprise-erp/": "/connect-your-erp-or-machines/enterprise-erp/",
  "/integrations/ot-bridge/": "/connect-your-erp-or-machines/ot-bridge/",
  "/fr/integrations/odoo/": "/fr/connect-your-erp-or-machines/odoo/",
  "/fr/integrations/erpnext/": "/fr/connect-your-erp-or-machines/erpnext/",
  "/fr/integrations/dolibarr/": "/fr/connect-your-erp-or-machines/dolibarr/",
  "/fr/integrations/enterprise-erp/": "/fr/connect-your-erp-or-machines/enterprise-erp/",
  "/fr/integrations/ot-bridge/": "/fr/connect-your-erp-or-machines/ot-bridge/",

  // Move from your old labels (moved from /guides/zetik-migrate/)
  "/guides/zetik-migrate/": "/move-from-your-old-labels/zetik-migrate/",
  "/fr/guides/zetik-migrate/": "/fr/move-from-your-old-labels/zetik-migrate/",

  // Use cases (moved from /guides/*)
  "/guides/gs1-sunrise-2027/": "/use-cases/gs1-sunrise-2027/",
  "/guides/eu-inco-agrifood/": "/use-cases/eu-inco-agrifood/",
  "/guides/uhf-rain-rfid/": "/use-cases/uhf-rain-rfid/",
  "/guides/regulated-compliance/": "/use-cases/regulated-compliance/",
  "/fr/guides/gs1-sunrise-2027/": "/fr/use-cases/gs1-sunrise-2027/",
  "/fr/guides/eu-inco-agrifood/": "/fr/use-cases/eu-inco-agrifood/",
  "/fr/guides/uhf-rain-rfid/": "/fr/use-cases/uhf-rain-rfid/",
  "/fr/guides/regulated-compliance/": "/fr/use-cases/regulated-compliance/",

  // Contribute (removed ADRs and internal operations runbooks -> internal Contribute pages)
  "/adr/": "/contribute/",
  "/adr/0001-ean13-module-floor-and-quiet-zone/": "/contribute/",
  "/adr/0002-split-zetik-os-appliance-into-epic-3-4/": "/contribute/",
  "/adr/0003-open-core-split-air-gap-diagnostics-and-pqc-licensing/": "/contribute/",
  "/adr/0004-zdiag-hybrid-kem-encryption-and-key-custody/": "/contribute/",
  "/adr/0005-two-tier-pqc-trust-chain-for-zfix-and-zlic/": "/contribute/",
  "/adr/0006-mandatory-geometric-pii-scrubber/": "/contribute/",
  "/adr/0007-in-house-systematic-lt-fountain-code-base45/": "/contribute/",
  "/adr/0008-zlic-grace-state-machine-clock-guard-and-fingerprint/": "/contribute/",
  "/adr/0009-zfix-allowlisted-declarative-diffs-and-visual-review/": "/contribute/",
  "/adr/0010-immutable-a-b-root-slots-zos-bundle-and-boot-assessment/": "/contribute/",
  "/adr/0011-zdr-hybrid-kem-disaster-recovery-and-offline-recovery-key/": "/contribute/",
  "/adr/0012-zetik-os-crate-appliance-host-port-and-zero-shell-console/": "/contribute/",
  "/adr/0013-level-3-allowlisted-typed-maintenance-rpcs/": "/contribute/",
  "/adr/0014-split-erp-connectors-into-epic-4-2/": "/contribute/",
  "/adr/0015-open-core-boundary-for-ot-and-erp/": "/contribute/",
  "/adr/0016-clean-room-opc-ua-and-sparkplug-b/": "/contribute/",
  "/adr/0017-split-commercial-portal-into-epic-4-4/": "/contribute/",
  "/adr/0018-split-integrator-partner-portal-into-epic-4-5/": "/contribute/",
  "/adr/0019-private-monorepo-and-public-community-mirror/": "/contribute/",
  "/fr/adr/": "/fr/contribute/",
  "/fr/adr/0001-ean13-module-floor-and-quiet-zone/": "/fr/contribute/",
  "/fr/adr/0002-split-zetik-os-appliance-into-epic-3-4/": "/fr/contribute/",
  "/fr/adr/0003-open-core-split-air-gap-diagnostics-and-pqc-licensing/": "/fr/contribute/",
  "/fr/adr/0004-zdiag-hybrid-kem-encryption-and-key-custody/": "/fr/contribute/",
  "/fr/adr/0005-two-tier-pqc-trust-chain-for-zfix-and-zlic/": "/fr/contribute/",
  "/fr/adr/0006-mandatory-geometric-pii-scrubber/": "/fr/contribute/",
  "/fr/adr/0007-in-house-systematic-lt-fountain-code-base45/": "/fr/contribute/",
  "/fr/adr/0008-zlic-grace-state-machine-clock-guard-and-fingerprint/": "/fr/contribute/",
  "/fr/adr/0009-zfix-allowlisted-declarative-diffs-and-visual-review/": "/fr/contribute/",
  "/fr/adr/0010-immutable-a-b-root-slots-zos-bundle-and-boot-assessment/": "/fr/contribute/",
  "/fr/adr/0011-zdr-hybrid-kem-disaster-recovery-and-offline-recovery-key/": "/fr/contribute/",
  "/fr/adr/0012-zetik-os-crate-appliance-host-port-and-zero-shell-console/": "/fr/contribute/",
  "/fr/adr/0013-level-3-allowlisted-typed-maintenance-rpcs/": "/fr/contribute/",
  "/fr/adr/0014-split-erp-connectors-into-epic-4-2/": "/fr/contribute/",
  "/fr/adr/0015-open-core-boundary-for-ot-and-erp/": "/fr/contribute/",
  "/fr/adr/0016-clean-room-opc-ua-and-sparkplug-b/": "/fr/contribute/",
  "/fr/adr/0017-split-commercial-portal-into-epic-4-4/": "/fr/contribute/",
  "/fr/adr/0018-split-integrator-partner-portal-into-epic-4-5/": "/fr/contribute/",
  "/fr/adr/0019-private-monorepo-and-public-community-mirror/": "/fr/contribute/",
  "/ops/cold-root-ceremony/": "/contribute/",
  "/ops/edge-appliance-ops/": "/contribute/",
  "/ops/incident-response-compliance/": "/contribute/",
  "/ops/rfid-lock-key/": "/contribute/",
  "/ops/server-deployment/": "/contribute/",
  "/ops/shadow-mode-homologation/": "/contribute/",
  "/fr/ops/cold-root-ceremony/": "/fr/contribute/",
  "/fr/ops/edge-appliance-ops/": "/fr/contribute/",
  "/fr/ops/incident-response-compliance/": "/fr/contribute/",
  "/fr/ops/rfid-lock-key/": "/fr/contribute/",
  "/fr/ops/server-deployment/": "/fr/contribute/",
  "/fr/ops/shadow-mode-homologation/": "/fr/contribute/",
};
