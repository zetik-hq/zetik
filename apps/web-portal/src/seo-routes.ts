import { renderLegalBodyHtml } from "./legal/legal-content.js";

export type PortalLocale = "en" | "fr";

export const PORTAL_ROUTE_IDS = [
  "home",
  "checker",
  "playground",
  "tco",
  "pricing",
  "downloads",
  "privacy",
  "terms",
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
  en: LocalizedRouteSeo;
  fr: LocalizedRouteSeo;
}

/**
 * Maps a canonical root-relative portal path to its static HTML output file
 * relative to `dist/`, aligned with Cloudflare Workers Static Assets
 * `html_handling: "auto-trailing-slash"`:
 * - Trailing-slash paths (`"/"`, `"/fr/"`) -> `"index.html"`, `"fr/index.html"`
 * - Slashless paths (`"/checker"`, `"/fr/checker"`) -> `"checker.html"`, `"fr/checker.html"`
 */
export function resolvePrerenderedHtmlFile(canonicalPath: string): string {
  const trimmed = canonicalPath.replace(/^\/+/, "");
  if (!trimmed || trimmed.endsWith("/")) {
    return `${trimmed}index.html`;
  }
  return `${trimmed}.html`;
}

export const PORTAL_SEO_ROUTES: Readonly<Record<PortalRouteId, PortalRouteSeoSpec>> = {
  home: {
    id: "home",
    enPath: "/",
    frPath: "/fr/",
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
      plainTitle: "Zetik — Étiquetage thermique industriel & Zetik Studio Live (100 % local)",
      title: "Zetik — Étiquetage thermique industriel &amp; Zetik Studio Live (100 % local)",
      description:
        "Modifiez en direct une étiquette palette GS1-128 et DataMatrix Sunrise 2027 en 203, 300 et 600 DPI dans votre navigateur sans aucun envoi cloud.",
      ogTitle: "Zetik — Preuve en 10 secondes avec Zetik Studio Live",
      ogDescription:
        "Rendu thermique 100 % local, quantification Dot-Snapping Grade ISO A et transfert sans cloud #ir= vers Zetik Studio.",
      bodyHtml: `<main data-prerendered="fr" data-route="home">
  <h1>Zetik — Plateforme d'étiquetage thermique industriel (Preuve en 10 secondes)</h1>
  <p>100 % local &amp; compatible air-gap — 0 octet ne quitte votre navigateur. Modifiez en direct une étiquette palette GS1-128 et DataMatrix Sunrise 2027 en 203, 300 et 600 DPI via zetik-wasm.</p>
  <ul>
    <li>Édition en direct Lot, GTIN et DDM avec quantification thermique Dot-Snapping</li>
    <li>Sélecteur instantané 203 / 300 / 600 DPI avec contrôle optique Grade ISO A</li>
    <li>Transfert en un clic #ir= sans cloud vers Zetik Studio</li>
    <li>Plateforme Open Core Linux — imprimantes illimitées, zéro taxe par imprimante</li>
  </ul>
</main>`,
    },
  },
  checker: {
    id: "checker",
    enPath: "/checker",
    frPath: "/fr/checker",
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
      plainTitle: "Vérificateur GS1 & Sunrise 2027 Zetik — Audit thermique 100 % local",
      title: "Vérificateur GS1 &amp; Sunrise 2027 Zetik — Audit thermique 100 % local",
      description:
        "Vérificateur GS1 &amp; Sunrise 2027 sans inscription et 100 % local dans votre navigateur. Auditez chaînes GS1, URI Digital Link, Zetik IR JSON et fichiers .zpl/.tspl en 203/300/600 DPI sans envoi cloud.",
      ogTitle: "Vérificateur GS1 &amp; Sunrise 2027 — Zetik",
      ogDescription:
        "Audit local sans cloud : syntaxe GS1, Modulo-10, FNC1, Dot-Snapping 203/300/600 DPI, Passeport Batterie UE et UE INCO 1169/2011.",
      bodyHtml: `<main data-prerendered="fr" data-route="checker">
  <h1>Vérificateur GS1 &amp; Sunrise 2027 — Zetik</h1>
  <p>100 % local &amp; compatible air-gap — 0 octet ne quitte votre navigateur. Toute validation GS1, simulation thermique 203/300/600 DPI et génération de rapport PDF s'exécutent localement via zetik-wasm.</p>
  <ul>
    <li>Syntaxe des identifiants GS1, clés Modulo-10 et séparateurs FNC1 (0x1D)</li>
    <li>Simulation thermique Dot-Snapping et Quiet Zone 203 / 300 / 600 DPI</li>
    <li>Conversion automatique GS1 Sunrise 2027 DataMatrix et QR Digital Link</li>
    <li>Pré-contrôles Passeport Numérique Batterie UE (fév. 2027) et UE INCO 1169/2011</li>
    <li>Rapport d'audit PDF côté client et transfert sans cloud #ir= vers Zetik Studio</li>
  </ul>
</main>`,
    },
  },
  playground: {
    id: "playground",
    enPath: "/playground",
    frPath: "/fr/playground",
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
      plainTitle: "Zetik Playground — 4 scénarios industriels interactifs 100 % locaux",
      title: "Zetik Playground — 4 scénarios industriels interactifs 100 % locaux",
      description:
        "Testez le formatage UE INCO 1169/2011, Zetik Migrate Live (.zpl/.tspl), la balance virtuelle SICS Zetik Station et la signature post-quantique 21 CFR Part 11 localement en WebAssembly.",
      ogTitle: "Zetik Playground interactif WebAssembly",
      ogDescription:
        "4 scénarios d'étiquetage industriel sans inscription exécutés à 100 % dans votre navigateur.",
      bodyHtml: `<main data-prerendered="fr" data-route="playground">
  <h1>Zetik Playground — 4 scénarios industriels</h1>
  <p>100 % local &amp; compatible air-gap — 0 octet ne quitte votre navigateur. Exécutez nos moteurs Rust en WebAssembly sans inscription.</p>
  <ul>
    <li>Scénario 1 : Agroalimentaire UE INCO 1169/2011 (14 allergènes) et comparaison 203 vs 600 DPI</li>
    <li>Scénario 2 : Zetik Migrate Live (.zpl, .prn, .tspl) avec superposition d'équivalence optique</li>
    <li>Scénario 3 : Zetik Station atelier mode sombre avec balance virtuelle SICS Auto-Print</li>
    <li>Scénario 4 : Revue quatre yeux FDA 21 CFR Part 11 et scellement post-quantique Ed25519 + ML-DSA-65</li>
  </ul>
</main>`,
    },
  },
  tco: {
    id: "tco",
    enPath: "/tco",
    frPath: "/fr/tco",
    en: {
      plainTitle: "Zetik 36-Month TCO & ROI Simulator — Per-Site vs. Per-Printer Licensing",
      title: "Zetik 36-Month TCO &amp; ROI Simulator — Per-Site vs. Per-Printer Licensing",
      description:
        "Calculate 36-month total cost of ownership comparing Zetik flat site pricing against per-printer legacy licenses plus Windows Server/SQL overhead. Export a CFO-ready PDF locally.",
      ogTitle: "Zetik 36-Month TCO &amp; ROI Simulator",
      ogDescription:
        "Transparent 36-month industrial labeling ROI calculator with editable legacy suite assumptions and client-side Budget Executive Summary PDF.",
      bodyHtml: `<main data-prerendered="en" data-route="tco">
  <h1>36-Month TCO &amp; ROI Simulator</h1>
  <p>100% Local &amp; Air-Gap Safe — Quantify 36-month savings switching from per-printer legacy licensing to Zetik flat per-site pricing.</p>
  <ul>
    <li>Three example fleets: single-site SME, seasonal peak logistics fleet, and multi-site regulated mid-size company</li>
    <li>Interactive sliders for sites, permanent and seasonal printers, Windows Server/SQL infrastructure, and 21 CFR Part 11 validation</li>
    <li>Editable legacy suite assumptions with a dated methodology that explains each default figure</li>
    <li>One-click client-side Budget Executive Summary PDF export</li>
  </ul>
</main>`,
    },
    fr: {
      plainTitle: "Simulateur TCO & ROI 36 mois Zetik — Licence par site ou par imprimante",
      title: "Simulateur TCO &amp; ROI 36 mois Zetik — Licence par site ou par imprimante",
      description:
        "Calculez votre coût total de possession sur 36 mois entre la tarification par site Zetik et des licences historiques par imprimante avec Windows Server/SQL. Export PDF local.",
      ogTitle: "Simulateur TCO &amp; ROI 36 mois — Zetik",
      ogDescription:
        "Calculateur transparent de ROI sur 36 mois avec hypothèses modifiables sur la suite historique et synthèse budgétaire PDF côté client.",
      bodyHtml: `<main data-prerendered="fr" data-route="tco">
  <h1>Simulateur TCO &amp; ROI 36 mois</h1>
  <p>100 % local &amp; compatible air-gap — Quantifiez vos économies sur 36 mois face à des licences historiques par imprimante.</p>
  <ul>
    <li>Trois parcs types : PME mono-site, flotte logistique à pic saisonnier et ETI multi-sites réglementée</li>
    <li>Curseurs interactifs : sites industriels, imprimantes permanentes et saisonnières, serveurs Windows/SQL et validation 21 CFR Part 11</li>
    <li>Hypothèses modifiables sur la suite historique, avec une méthodologie datée qui explique chaque valeur par défaut</li>
    <li>Export PDF Synthèse Budgétaire en un clic côté client</li>
  </ul>
</main>`,
    },
  },
  pricing: {
    id: "pricing",
    enPath: "/pricing",
    frPath: "/fr/pricing",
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
        "Tarification transparente d'étiquetage industriel : Zetik Community (0 EUR AGPLv3), Zetik Pro (190 EUR HT/mois/site) et Zetik Enterprise (490-890 EUR HT/mois/site), imprimantes et utilisateurs illimités.",
      ogTitle: "Tarifs publics transparents — Zetik",
      ogDescription:
        "Imprimantes et utilisateurs illimités par site industriel. Zéro taxe par imprimante, souveraineté Linux et Zéro Arrêt Usine.",
      bodyHtml: `<main data-prerendered="fr" data-route="pricing">
  <h1>Tarification industrielle transparente</h1>
  <p>Imprimantes et utilisateurs illimités par site. Comparez Zetik Community (0 EUR AGPLv3), Zetik Pro (190 EUR HT/mois/site) et Zetik Enterprise (490-890 EUR HT/mois/site).</p>
  <ul>
    <li>Zetik Community : 0 EUR — Open Core AGPLv3, moteur thermique local et Zetik Studio</li>
    <li>Zetik Pro : 190 EUR HT/mois/site — Licence commerciale, connecteurs industriels et support</li>
    <li>Zetik Enterprise : 490-890 EUR HT/mois/site — Haute disponibilité, 21 CFR Part 11, scellement post-quantique et ERP certifiés</li>
  </ul>
</main>`,
    },
  },
  downloads: {
    id: "downloads",
    enPath: "/downloads",
    frPath: "/fr/downloads",
    en: {
      plainTitle: "Zetik Download Center — Air-Gap Appliances, Binaries & SHA-512 Checksums",
      title: "Zetik Download Center — Air-Gap Appliances, Binaries &amp; SHA-512 Checksums",
      description:
        "Open, no-registration downloads for Zetik OS Appliance images (.ova, .qcow2, .vhdx, .img.zst), zetik-edge Linux binaries, ERP addons (Odoo, ERPNext, Dolibarr), NIS2/ANSSI matrix, and SHA-512 checksums.",
      ogTitle: "Zetik Air-Gap Download Center",
      ogDescription:
        "Verifiable SHA-512 checksums, Cold Root fingerprint, Zetik OS Appliance images, and static Linux binaries.",
      bodyHtml: `<main data-prerendered="en" data-route="downloads">
  <h1>Zetik Air-Gap Download Center</h1>
  <p>Open, zero-registration access to Zetik OS Appliance images, static Linux binaries, open-source External ERP Addons, and verifiable SHA-512 checksums.</p>
  <ul>
    <li>Zetik OS Appliance images (.ova, .qcow2, .vhdx, .img.zst) for x86_64 and ARM64</li>
    <li>Static zetik-edge Linux binaries with one-click SHA-512 verification</li>
    <li>Open-source External ERP Addons for Odoo (LGPL-3), and for ERPNext and Dolibarr (GPL-3.0-or-later)</li>
    <li>NIS2 / ANSSI post-quantum compliance matrix and public Cold Root fingerprint</li>
  </ul>
</main>`,
    },
    fr: {
      plainTitle: "Centre de téléchargement Zetik — Appliances air-gap, binaires & SHA-512",
      title: "Centre de téléchargement Zetik — Appliances air-gap, binaires &amp; SHA-512",
      description:
        "Téléchargement libre sans inscription : images Zetik OS Appliance (.ova, .qcow2, .vhdx, .img.zst), binaires Linux zetik-edge, addons ERP (Odoo, ERPNext, Dolibarr), matrice NIS2/ANSSI et empreintes SHA-512.",
      ogTitle: "Centre de téléchargement air-gap — Zetik",
      ogDescription:
        "Empreintes SHA-512 vérifiables, clé Cold Root publique, images Zetik OS Appliance et binaires Linux statiques.",
      bodyHtml: `<main data-prerendered="fr" data-route="downloads">
  <h1>Centre de téléchargement air-gap Zetik</h1>
  <p>Accès libre sans inscription aux images Zetik OS Appliance, binaires Linux statiques, addons ERP open-source et empreintes SHA-512 vérifiables.</p>
  <ul>
    <li>Images Zetik OS Appliance (.ova, .qcow2, .vhdx, .img.zst) pour x86_64 et ARM64</li>
    <li>Binaires Linux statiques zetik-edge avec vérification SHA-512 en un clic</li>
    <li>Addons ERP externes open source pour Odoo (LGPL-3), et pour ERPNext et Dolibarr (GPL-3.0-or-later)</li>
    <li>Matrice de conformité post-quantique NIS2 / ANSSI et empreinte Cold Root publique</li>
  </ul>
</main>`,
    },
  },
  privacy: {
    id: "privacy",
    enPath: "/privacy",
    frPath: "/fr/privacy",
    en: {
      plainTitle: "Zetik privacy policy — website, documentation and ERP connectors",
      title: "Zetik privacy policy — website, documentation and ERP connectors",
      description:
        "How zetik.io, docs.zetik.io and the Zetik Print connectors for Odoo, ERPNext and Dolibarr handle data: no cookies, no advertising trackers, and print data sent to your own Zetik Edge node.",
      ogTitle: "Zetik privacy policy",
      ogDescription: "What data the Zetik website and ERP connectors handle, and who receives it.",
      bodyHtml: renderLegalBodyHtml("privacy", "en"),
    },
    fr: {
      plainTitle: "Politique de confidentialité de Zetik — site, documentation et connecteurs ERP",
      title: "Politique de confidentialité de Zetik — site, documentation et connecteurs ERP",
      description:
        "Les données que traitent zetik.io, docs.zetik.io et les connecteurs Zetik Print pour Odoo, ERPNext et Dolibarr : aucun cookie, aucun traceur publicitaire, impressions envoyées à votre propre nœud Zetik Edge.",
      ogTitle: "Politique de confidentialité de Zetik",
      ogDescription: "Les données que traitent le site et les connecteurs ERP de Zetik, et leurs destinataires.",
      bodyHtml: renderLegalBodyHtml("privacy", "fr"),
    },
  },
  terms: {
    id: "terms",
    enPath: "/terms",
    frPath: "/fr/terms",
    en: {
      plainTitle: "Zetik terms of service — website, online tools and ERP connectors",
      title: "Zetik terms of service — website, online tools and ERP connectors",
      description:
        "The terms for using zetik.io, its online label tools and the Zetik Print connectors for Odoo, ERPNext and Dolibarr, with the license of each program.",
      ogTitle: "Zetik terms of service",
      ogDescription: "The terms for using the Zetik website, online tools and ERP connectors.",
      bodyHtml: renderLegalBodyHtml("terms", "en"),
    },
    fr: {
      plainTitle: "Conditions d'utilisation de Zetik — site, outils en ligne et connecteurs ERP",
      title: "Conditions d'utilisation de Zetik — site, outils en ligne et connecteurs ERP",
      description:
        "Les conditions d'utilisation de zetik.io, de ses outils en ligne et des connecteurs Zetik Print pour Odoo, ERPNext et Dolibarr, avec la licence de chaque logiciel.",
      ogTitle: "Conditions d'utilisation de Zetik",
      ogDescription: "Les conditions d'utilisation du site, des outils en ligne et des connecteurs ERP de Zetik.",
      bodyHtml: renderLegalBodyHtml("terms", "fr"),
    },
  },
};

export const PORTAL_OG_IMAGE_PATH = "/og-image.png";
export const PORTAL_OG_IMAGE_WIDTH = 1200;
export const PORTAL_OG_IMAGE_HEIGHT = 630;

export interface RenderPrerenderOptions {
  /** Optional public site origin (e.g. "https://zetik.io") from `VITE_SITE_ORIGIN`. */
  siteOrigin?: string | null;
}

/**
 * Normalizes an optional `VITE_SITE_ORIGIN` value to a canonical `http(s)://host[:port]`
 * origin without trailing slash, or returns `null` when unset/blank.
 * Throws if a non-empty value is not a valid HTTP(S) origin.
 */
export function normalizeSiteOrigin(rawOrigin: string | undefined | null): string | null {
  const trimmed = (rawOrigin ?? "").trim();
  if (!trimmed) {
    return null;
  }
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    throw new Error(`Invalid VITE_SITE_ORIGIN "${rawOrigin}": expected an http(s) origin URL`);
  }
  if (parsed.protocol !== "https:" && parsed.protocol !== "http:") {
    throw new Error(
      `Invalid VITE_SITE_ORIGIN "${rawOrigin}": protocol must be http: or https:`,
    );
  }
  return parsed.origin;
}

function requireSiteOrigin(siteOrigin: string): string {
  const normalized = normalizeSiteOrigin(siteOrigin);
  if (!normalized) {
    throw new Error("siteOrigin must be a non-empty http(s) origin URL");
  }
  return normalized;
}

/**
 * Generates `robots.txt` pointing crawlers to the absolute `sitemap.xml` URL.
 */
export function renderRobotsTxt(siteOrigin: string): string {
  const origin = requireSiteOrigin(siteOrigin);
  return [`User-agent: *`, `Allow: /`, ``, `Sitemap: ${origin}/sitemap.xml`, ``].join("\n");
}

/**
 * Generates a bilingual `sitemap.xml` with `xhtml:link` alternates for every EN/FR route.
 */
export function renderSitemapXml(siteOrigin: string): string {
  const origin = requireSiteOrigin(siteOrigin);
  const urlBlocks: string[] = [];

  for (const route of PORTAL_ROUTE_IDS) {
    const spec = PORTAL_SEO_ROUTES[route];
    const enUrl = `${origin}${spec.enPath}`;
    const frUrl = `${origin}${spec.frPath}`;

    for (const loc of [enUrl, frUrl]) {
      urlBlocks.push(
        [
          `  <url>`,
          `    <loc>${loc}</loc>`,
          `    <xhtml:link rel="alternate" hreflang="en" href="${enUrl}" />`,
          `    <xhtml:link rel="alternate" hreflang="fr" href="${frUrl}" />`,
          `    <xhtml:link rel="alternate" hreflang="x-default" href="${enUrl}" />`,
          `  </url>`,
        ].join("\n"),
      );
    }
  }

  return [
    `<?xml version="1.0" encoding="UTF-8"?>`,
    `<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9" xmlns:xhtml="http://www.w3.org/1999/xhtml">`,
    ...urlBlocks,
    `</urlset>`,
    ``,
  ].join("\n");
}

/**
 * Transforms a built Vite `index.html` template into a static SEO-prerendered
 * HTML document for a specific route and locale, preserving root-absolute asset links
 * and injecting route-specific metadata, hreflang alternates, and semantic body HTML.
 */
export function renderPrerenderedRouteHtml(
  templateHtml: string,
  route: PortalRouteId,
  locale: PortalLocale,
  options?: RenderPrerenderOptions,
): string {
  const spec = PORTAL_SEO_ROUTES[route];
  const localized = spec[locale];
  const siteOrigin = normalizeSiteOrigin(options?.siteOrigin);

  const enHref = siteOrigin ? `${siteOrigin}${spec.enPath}` : spec.enPath;
  const frHref = siteOrigin ? `${siteOrigin}${spec.frPath}` : spec.frPath;
  const canonicalHref = locale === "en" ? enHref : frHref;

  const headTags: string[] = [];
  if (siteOrigin) {
    const ogImageUrl = `${siteOrigin}${PORTAL_OG_IMAGE_PATH}`;
    headTags.push(
      `<link rel="canonical" href="${canonicalHref}" />`,
      `<meta property="og:url" content="${canonicalHref}" />`,
      `<meta property="og:locale" content="${locale === "fr" ? "fr_FR" : "en_US"}" />`,
      `<meta property="og:image" content="${ogImageUrl}" />`,
      `<meta property="og:image:width" content="${PORTAL_OG_IMAGE_WIDTH}" />`,
      `<meta property="og:image:height" content="${PORTAL_OG_IMAGE_HEIGHT}" />`,
      `<meta property="og:image:alt" content="${localized.ogTitle}" />`,
      `<meta name="twitter:card" content="summary_large_image" />`,
      `<meta name="twitter:title" content="${localized.ogTitle}" />`,
      `<meta name="twitter:description" content="${localized.ogDescription}" />`,
      `<meta name="twitter:image" content="${ogImageUrl}" />`,
    );
  }
  headTags.push(
    `<link rel="alternate" hreflang="en" href="${enHref}" />`,
    `<link rel="alternate" hreflang="fr" href="${frHref}" />`,
    `<link rel="alternate" hreflang="x-default" href="${enHref}" />`,
  );

  // Each character class stops at the next delimiter, so every regex reads the template once.
  return templateHtml
    .replace(/<html\s[^<>]*>/, (tag) => tag.replace(/(\s)lang="[^"]*"/, `$1lang="${locale}"`))
    .replace(/<title>[^<]*<\/title>/, `<title>${localized.title}</title>`)
    .replace(
      /<meta\s+name="description"\s+content="[^"]*"\s*\/>/,
      `<meta name="description" content="${localized.description}" />`,
    )
    .replace(
      /<meta\s+property="og:title"\s+content="[^"]*"\s*\/>/,
      `<meta property="og:title" content="${localized.ogTitle}" />`,
    )
    .replace(
      /<meta\s+property="og:description"\s+content="[^"]*"\s*\/>/,
      `<meta property="og:description" content="${localized.ogDescription}" />`,
    )
    .replace("</head>", `    ${headTags.join("\n    ")}\n  </head>`)
    .replace('<div id="root"></div>', `<div id="root">${localized.bodyHtml}</div>`);
}
