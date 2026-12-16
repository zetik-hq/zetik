export type PortalLocale = "en" | "fr";

export const PORTAL_ROUTE_IDS = [
  "home",
  "checker",
  "playground",
  "tco",
  "pricing",
  "downloads",
] as const;

export type PortalRouteId = (typeof PORTAL_ROUTE_IDS)[number];

export interface LocalizedRouteSeo {
  /** Plain title text for client-side document.title updates. */
  plainTitle: string;
  /** HTML-escaped title for static prerendered <title>. */
  title: string;
  description: string;
  ogTitle: string;
  ogDescription: string;
  bodyHtml: string;
}

export interface PortalRouteSeoSpec {
  id: PortalRouteId;
  /** Canonical EN path (root-relative, e.g. "/" or "/checker"). */
  enPath: string;
  /** Canonical FR path (root-relative, e.g. "/fr/" or "/fr/checker"). */
  frPath: string;
  /** Output subdirectory relative to dist/ for EN ("" for root). */
  enOutSubdir: string;
  /** Output subdirectory relative to dist/ for FR ("fr" for /fr/). */
  frOutSubdir: string;
  en: LocalizedRouteSeo;
  fr: LocalizedRouteSeo;
}

export const PORTAL_SEO_ROUTES: Readonly<Record<PortalRouteId, PortalRouteSeoSpec>> = {
  home: {
    id: "home",
    enPath: "/",
    frPath: "/fr/",
    enOutSubdir: "",
    frOutSubdir: "fr",
    en: {
      plainTitle: "Zetik — Industrial Thermal Labeling & Zetik Studio Live (100% Local)",
      title: "Zetik — Industrial Thermal Labeling &amp; Zetik Studio Live (100% Local)",
      description:
        "Edit a live GS1-128 &amp; Sunrise 2027 DataMatrix pallet label in your browser across 203, 300, and 600 DPI with zero cloud uploads. Open Core Linux industrial labeling platform.",
      ogTitle: "Zetik — 10-Second Proof with Zetik Studio Live",
      ogDescription:
        "100% local thermal label rendering, Dot-Snapping ISO Grade A verification, and zero-cloud #ir= handoff to Zetik Studio.",
      bodyHtml: `<main data-prerendered="en" data-route="home">
  <h1>Zetik — Industrial Thermal Labeling Platform (10-Second Proof)</h1>
  <p>100% Local &amp; Air-Gap Safe — Zero bytes leave your browser. Edit a live GS1-128 and Sunrise 2027 DataMatrix pallet label across 203, 300, and 600 DPI directly via zetik-wasm.</p>
  <ul>
    <li>Live Lot, GTIN, and Best-Before editing with deterministic thermal Dot-Snapping</li>
    <li>Instant 203 / 300 / 600 DPI switcher with ISO Grade A optical verification</li>
    <li>One-click #ir= zero-cloud handoff to Zetik Studio</li>
    <li>Open Core Linux platform — unlimited printers, zero per-printer tax</li>
  </ul>
</main>`,
    },
    fr: {
      plainTitle: "Zetik — Etiquetage thermique industriel & Zetik Studio Live (100 % local)",
      title: "Zetik — Etiquetage thermique industriel &amp; Zetik Studio Live (100 % local)",
      description:
        "Modifiez en direct une etiquette palette GS1-128 et DataMatrix Sunrise 2027 en 203, 300 et 600 DPI dans votre navigateur sans aucun envoi cloud.",
      ogTitle: "Zetik — Preuve en 10 secondes avec Zetik Studio Live",
      ogDescription:
        "Rendu thermique 100 % local, quantification Dot-Snapping Grade ISO A et transfert sans cloud #ir= vers Zetik Studio.",
      bodyHtml: `<main data-prerendered="fr" data-route="home">
  <h1>Zetik — Plateforme d'etiquetage thermique industriel (Preuve en 10 secondes)</h1>
  <p>100 % local &amp; compatible air-gap — 0 octet ne quitte votre navigateur. Modifiez en direct une etiquette palette GS1-128 et DataMatrix Sunrise 2027 en 203, 300 et 600 DPI via zetik-wasm.</p>
  <ul>
    <li>Edition en direct Lot, GTIN et DDM avec quantification thermique Dot-Snapping</li>
    <li>Selecteur instantane 203 / 300 / 600 DPI avec controle optique Grade ISO A</li>
    <li>Transfert en un clic #ir= sans cloud vers Zetik Studio</li>
    <li>Plateforme Open Core Linux — imprimantes illimitees, zero taxe par imprimante</li>
  </ul>
</main>`,
    },
  },
  checker: {
    id: "checker",
    enPath: "/checker",
    frPath: "/fr/checker",
    enOutSubdir: "checker",
    frOutSubdir: "fr/checker",
    en: {
      plainTitle: "Zetik GS1 & Sunrise 2027 Readiness Checker — 100% Local Thermal Audit",
      title: "Zetik GS1 &amp; Sunrise 2027 Readiness Checker — 100% Local Thermal Audit",
      description:
        "Zero-signup, 100% browser-local GS1 &amp; Sunrise 2027 Readiness Checker. Audit GS1 strings, Digital Link URIs, Zetik IR JSON, and .zpl/.tspl files across 203/300/600 DPI with zero cloud uploads.",
      ogTitle: "Zetik GS1 &amp; Sunrise 2027 Readiness Checker",
      ogDescription:
        "Zero-cloud GS1 syntax, Modulo-10, FNC1, 203/300/600 DPI thermal Dot-Snapping, EU Battery DPP &amp; EU INCO 1169/2011 audit.",
      bodyHtml: `<main data-prerendered="en" data-route="checker">
  <h1>Zetik GS1 &amp; Sunrise 2027 Readiness Checker</h1>
  <p>100% Local &amp; Air-Gap Safe — Zero bytes leave your browser. All GS1 validation, 203/300/600 DPI thermal Dot-Snapping simulation, and PDF audit report generation run locally via zetik-wasm.</p>
  <ul>
    <li>GS1 Application Identifier syntax, Modulo-10 check digits, and FNC1 (0x1D) verification</li>
    <li>203 / 300 / 600 DPI thermal Dot-Snapping and Quiet Zone simulation</li>
    <li>Automatic GS1 Sunrise 2027 DataMatrix and Digital Link QR conversion</li>
    <li>EU Battery Digital Product Passport (Feb 2027) and EU INCO 1169/2011 pre-checks</li>
    <li>Client-side PDF audit report and zero-cloud Zetik Studio #ir= handoff</li>
  </ul>
</main>`,
    },
    fr: {
      plainTitle: "Verificateur GS1 & Sunrise 2027 Zetik — Audit thermique 100 % local",
      title: "Verificateur GS1 &amp; Sunrise 2027 Zetik — Audit thermique 100 % local",
      description:
        "Verificateur GS1 &amp; Sunrise 2027 sans inscription et 100 % local dans votre navigateur. Auditez chaines GS1, URI Digital Link, Zetik IR JSON et fichiers .zpl/.tspl en 203/300/600 DPI sans envoi cloud.",
      ogTitle: "Verificateur GS1 &amp; Sunrise 2027 — Zetik",
      ogDescription:
        "Audit local sans cloud : syntaxe GS1, Modulo-10, FNC1, Dot-Snapping 203/300/600 DPI, Passeport Batterie UE et UE INCO 1169/2011.",
      bodyHtml: `<main data-prerendered="fr" data-route="checker">
  <h1>Verificateur GS1 &amp; Sunrise 2027 — Zetik</h1>
  <p>100 % local &amp; compatible air-gap — 0 octet ne quitte votre navigateur. Toute validation GS1, simulation thermique 203/300/600 DPI et generation de rapport PDF s'executent localement via zetik-wasm.</p>
  <ul>
    <li>Syntaxe des identifiants GS1, cles Modulo-10 et separateurs FNC1 (0x1D)</li>
    <li>Simulation thermique Dot-Snapping et Quiet Zone 203 / 300 / 600 DPI</li>
    <li>Conversion automatique GS1 Sunrise 2027 DataMatrix et QR Digital Link</li>
    <li>Pre-controles Passeport Numerique Batterie UE (fev. 2027) et UE INCO 1169/2011</li>
    <li>Rapport d'audit PDF cote client et transfert sans cloud #ir= vers Zetik Studio</li>
  </ul>
</main>`,
    },
  },
  playground: {
    id: "playground",
    enPath: "/playground",
    frPath: "/fr/playground",
    enOutSubdir: "playground",
    frOutSubdir: "fr/playground",
    en: {
      plainTitle: "Zetik Playground — 4 Interactive Browser-Local Industrial Scenarios",
      title: "Zetik Playground — 4 Interactive Browser-Local Industrial Scenarios",
      description:
        "Test EU INCO 1169/2011 allergen formatting, Zetik Migrate Live .zpl/.tspl decompilation, Zetik Station virtual SICS scale, and Four-Eyes 21 CFR Part 11 post-quantum signatures locally in WebAssembly.",
      ogTitle: "Zetik Interactive Wasm Playground",
      ogDescription:
        "4 zero-signup industrial labeling scenarios running 100% client-side in WebAssembly.",
      bodyHtml: `<main data-prerendered="en" data-route="playground">
  <h1>Zetik Playground — 4 Industrial Scenarios</h1>
  <p>100% Local &amp; Air-Gap Safe — Zero bytes leave your browser. Run real Rust engines compiled to WebAssembly with zero signup.</p>
  <ul>
    <li>Scenario 1: Agrifood EU INCO 1169/2011 14-allergen highlighting and 203 vs 600 DPI Dot-Snapping</li>
    <li>Scenario 2: Zetik Migrate Live (.zpl, .prn, .tspl) reverse decompilation with optical equivalence overlay</li>
    <li>Scenario 3: Zetik Station shop-floor dark mode with virtual SICS scale Auto-Print</li>
    <li>Scenario 4: Four-Eyes FDA 21 CFR Part 11 visual diff and Ed25519 + ML-DSA-65 post-quantum seal</li>
  </ul>
</main>`,
    },
    fr: {
      plainTitle: "Zetik Playground — 4 scenarios industriels interactifs 100 % locaux",
      title: "Zetik Playground — 4 scenarios industriels interactifs 100 % locaux",
      description:
        "Testez le formatage UE INCO 1169/2011, Zetik Migrate Live (.zpl/.tspl), la balance virtuelle SICS Zetik Station et la signature post-quantique 21 CFR Part 11 localement en WebAssembly.",
      ogTitle: "Zetik Playground interactif WebAssembly",
      ogDescription:
        "4 scenarios d'etiquetage industriel sans inscription executes a 100 % dans votre navigateur.",
      bodyHtml: `<main data-prerendered="fr" data-route="playground">
  <h1>Zetik Playground — 4 scenarios industriels</h1>
  <p>100 % local &amp; compatible air-gap — 0 octet ne quitte votre navigateur. Executez nos moteurs Rust en WebAssembly sans inscription.</p>
  <ul>
    <li>Scenario 1 : Agroalimentaire UE INCO 1169/2011 (14 allergenes) et comparaison 203 vs 600 DPI</li>
    <li>Scenario 2 : Zetik Migrate Live (.zpl, .prn, .tspl) avec superposition d'equivalence optique</li>
    <li>Scenario 3 : Zetik Station atelier mode sombre avec balance virtuelle SICS Auto-Print</li>
    <li>Scenario 4 : Revue quatre yeux FDA 21 CFR Part 11 et scellement post-quantique Ed25519 + ML-DSA-65</li>
  </ul>
</main>`,
    },
  },
  tco: {
    id: "tco",
    enPath: "/tco",
    frPath: "/fr/tco",
    enOutSubdir: "tco",
    frOutSubdir: "fr/tco",
    en: {
      plainTitle: "Zetik 36-Month TCO & ROI Simulator — Loftware & BarTender Cost Comparison",
      title: "Zetik 36-Month TCO &amp; ROI Simulator — Loftware &amp; BarTender Cost Comparison",
      description:
        "Calculate 36-month total cost of ownership comparing Zetik flat site pricing against per-printer Loftware and BarTender licenses plus Windows Server/SQL overhead. Export a CFO-ready PDF locally.",
      ogTitle: "Zetik 36-Month TCO &amp; ROI Simulator",
      ogDescription:
        "Transparent 36-month industrial labeling ROI calculator with editable competitor assumptions and client-side Budget Executive Summary PDF.",
      bodyHtml: `<main data-prerendered="en" data-route="tco">
  <h1>36-Month TCO &amp; ROI Simulator</h1>
  <p>100% Local &amp; Air-Gap Safe — Quantify 36-month savings switching from per-printer Loftware or BarTender licensing to Zetik flat per-site pricing.</p>
  <ul>
    <li>Interactive sliders for sites, printers, Windows Server/SQL infrastructure, and 21 CFR Part 11 validation</li>
    <li>Editable Advanced Competitor Assumptions drawer with documented baselines</li>
    <li>One-click client-side Budget Executive Summary PDF export</li>
  </ul>
</main>`,
    },
    fr: {
      plainTitle: "Simulateur TCO & ROI 36 mois Zetik — Comparatif Loftware & BarTender",
      title: "Simulateur TCO &amp; ROI 36 mois Zetik — Comparatif Loftware &amp; BarTender",
      description:
        "Calculez votre cout total de possession sur 36 mois entre la tarification par site Zetik et les licences par imprimante Loftware ou BarTender avec Windows Server/SQL. Export PDF local.",
      ogTitle: "Simulateur TCO &amp; ROI 36 mois — Zetik",
      ogDescription:
        "Calculateur transparent de ROI sur 36 mois avec hypotheses concurrents editables et synthese budgetaire PDF cote client.",
      bodyHtml: `<main data-prerendered="fr" data-route="tco">
  <h1>Simulateur TCO &amp; ROI 36 mois</h1>
  <p>100 % local &amp; compatible air-gap — Quantifiez vos economies sur 36 mois face aux licences par imprimante Loftware ou BarTender.</p>
  <ul>
    <li>Curseurs interactifs : sites industriels, imprimantes, serveurs Windows/SQL et validation 21 CFR Part 11</li>
    <li>Tiroir d'hypotheses concurrents editables base sur nos references documentees</li>
    <li>Export PDF Synthese Budgetaire en un clic cote client</li>
  </ul>
</main>`,
    },
  },
  pricing: {
    id: "pricing",
    enPath: "/pricing",
    frPath: "/fr/pricing",
    enOutSubdir: "pricing",
    frOutSubdir: "fr/pricing",
    en: {
      plainTitle: "Zetik Pricing — Transparent Community, Pro & Enterprise Site Licensing",
      title: "Zetik Pricing — Transparent Community, Pro &amp; Enterprise Site Licensing",
      description:
        "Transparent industrial labeling pricing: Zetik Community (0 EUR AGPLv3), Zetik Pro (190 EUR/month/site), and Zetik Enterprise (490-890 EUR/month/site) with unlimited printers and users.",
      ogTitle: "Zetik Transparent Public Pricing",
      ogDescription:
        "Unlimited printers and users per industrial site. Zero per-printer tax, Linux sovereignty, and Zero Factory Stoppage.",
      bodyHtml: `<main data-prerendered="en" data-route="pricing">
  <h1>Transparent Industrial Licensing</h1>
  <p>Unlimited printers and users per site. Compare Zetik Community (0 EUR AGPLv3), Zetik Pro (190 EUR HT/month/site), and Zetik Enterprise (490-890 EUR HT/month/site).</p>
  <ul>
    <li>Zetik Community: 0 EUR — AGPLv3 Open Core, full local thermal engine and Zetik Studio</li>
    <li>Zetik Pro: 190 EUR HT/month/site — Commercial license, industrial connectors, priority updates</li>
    <li>Zetik Enterprise: 490-890 EUR HT/month/site — HA active-active, 21 CFR Part 11, post-quantum sealing, ERP certified</li>
  </ul>
</main>`,
    },
    fr: {
      plainTitle: "Tarifs Zetik — Licences transparentes Community, Pro & Enterprise par site",
      title: "Tarifs Zetik — Licences transparentes Community, Pro &amp; Enterprise par site",
      description:
        "Tarification transparente d'etiquetage industriel : Zetik Community (0 EUR AGPLv3), Zetik Pro (190 EUR HT/mois/site) et Zetik Enterprise (490-890 EUR HT/mois/site), imprimantes et utilisateurs illimites.",
      ogTitle: "Tarifs publics transparents — Zetik",
      ogDescription:
        "Imprimantes et utilisateurs illimites par site industriel. Zero taxe par imprimante, souverainete Linux et Zero Arret Usine.",
      bodyHtml: `<main data-prerendered="fr" data-route="pricing">
  <h1>Tarification industrielle transparente</h1>
  <p>Imprimantes et utilisateurs illimites par site. Comparez Zetik Community (0 EUR AGPLv3), Zetik Pro (190 EUR HT/mois/site) et Zetik Enterprise (490-890 EUR HT/mois/site).</p>
  <ul>
    <li>Zetik Community : 0 EUR — Open Core AGPLv3, moteur thermique local et Zetik Studio</li>
    <li>Zetik Pro : 190 EUR HT/mois/site — Licence commerciale, connecteurs industriels et support</li>
    <li>Zetik Enterprise : 490-890 EUR HT/mois/site — Haute disponibilite, 21 CFR Part 11, scellement post-quantique et ERP certifies</li>
  </ul>
</main>`,
    },
  },
  downloads: {
    id: "downloads",
    enPath: "/downloads",
    frPath: "/fr/downloads",
    enOutSubdir: "downloads",
    frOutSubdir: "fr/downloads",
    en: {
      plainTitle: "Zetik Download Center — Air-Gap Appliances, Binaries & SHA-512 Checksums",
      title: "Zetik Download Center — Air-Gap Appliances, Binaries &amp; SHA-512 Checksums",
      description:
        "Open, no-registration downloads for Zetik OS Appliance images (.ova, .qcow2, .img.zst), zetik-edge Linux binaries, ERP addons (Odoo, ERPNext, Dolibarr), NIS2/ANSSI matrix, and SHA-512 checksums.",
      ogTitle: "Zetik Air-Gap Download Center",
      ogDescription:
        "Verifiable SHA-512 checksums, Cold Root fingerprint, Zetik OS Appliance images, and static Linux binaries.",
      bodyHtml: `<main data-prerendered="en" data-route="downloads">
  <h1>Zetik Air-Gap Download Center</h1>
  <p>Open, zero-registration access to Zetik OS Appliance images, static Linux binaries, open-source External ERP Addons, and verifiable SHA-512 checksums.</p>
  <ul>
    <li>Zetik OS Appliance images (.ova, .qcow2, .img.zst) for x86_64 and ARM64</li>
    <li>Static zetik-edge Linux binaries with one-click SHA-512 verification</li>
    <li>GPL-3.0-or-later External ERP Addons for Odoo, ERPNext, and Dolibarr</li>
    <li>NIS2 / ANSSI post-quantum compliance matrix and public Cold Root fingerprint</li>
  </ul>
</main>`,
    },
    fr: {
      plainTitle: "Centre de telechargement Zetik — Appliances air-gap, binaires & SHA-512",
      title: "Centre de telechargement Zetik — Appliances air-gap, binaires &amp; SHA-512",
      description:
        "Telechargement libre sans inscription : images Zetik OS Appliance (.ova, .qcow2, .img.zst), binaires Linux zetik-edge, addons ERP (Odoo, ERPNext, Dolibarr), matrice NIS2/ANSSI et empreintes SHA-512.",
      ogTitle: "Centre de telechargement air-gap — Zetik",
      ogDescription:
        "Empreintes SHA-512 verifiables, cle Cold Root publique, images Zetik OS Appliance et binaires Linux statiques.",
      bodyHtml: `<main data-prerendered="fr" data-route="downloads">
  <h1>Centre de telechargement air-gap Zetik</h1>
  <p>Acces libre sans inscription aux images Zetik OS Appliance, binaires Linux statiques, addons ERP open-source et empreintes SHA-512 verifiables.</p>
  <ul>
    <li>Images Zetik OS Appliance (.ova, .qcow2, .img.zst) pour x86_64 et ARM64</li>
    <li>Binaires Linux statiques zetik-edge avec verification SHA-512 en un clic</li>
    <li>Addons ERP externes GPL-3.0-or-later pour Odoo, ERPNext et Dolibarr</li>
    <li>Matrice de conformite post-quantique NIS2 / ANSSI et empreinte Cold Root publique</li>
  </ul>
</main>`,
    },
  },
};

/**
 * Transforms a built Vite `index.html` template into a static SEO-prerendered
 * HTML document for a specific route and locale, preserving root-absolute asset links
 * and injecting route-specific metadata, hreflang alternates, and semantic body HTML.
 */
export function renderPrerenderedRouteHtml(
  templateHtml: string,
  route: PortalRouteId,
  locale: PortalLocale,
): string {
  const spec = PORTAL_SEO_ROUTES[route];
  const localized = spec[locale];
  const hreflangTags = [
    `<link rel="alternate" hreflang="en" href="${spec.enPath}" />`,
    `<link rel="alternate" hreflang="fr" href="${spec.frPath}" />`,
    `<link rel="alternate" hreflang="x-default" href="${spec.enPath}" />`,
  ].join("\n    ");

  return templateHtml
    .replace(/<html\s+lang="[^"]*"\s*>/, `<html lang="${locale}">`)
    .replace(/<title>[\s\S]*?<\/title>/, `<title>${localized.title}</title>`)
    .replace(
      /<meta\s+name="description"\s+content="[\s\S]*?"\s*\/>/,
      `<meta name="description" content="${localized.description}" />`,
    )
    .replace(
      /<meta\s+property="og:title"\s+content="[\s\S]*?"\s*\/>/,
      `<meta property="og:title" content="${localized.ogTitle}" />`,
    )
    .replace(
      /<meta\s+property="og:description"\s+content="[\s\S]*?"\s*\/>/,
      `<meta property="og:description" content="${localized.ogDescription}" />`,
    )
    .replace("</head>", `    ${hreflangTags}\n  </head>`)
    .replace('<div id="root"></div>', `<div id="root">${localized.bodyHtml}</div>`);
}
