import fs from "node:fs";
import path from "node:path";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";

const PRERENDER_CONTENT = {
  en: {
    lang: "en",
    title: "Zetik GS1 &amp; Sunrise 2027 Readiness Checker — 100% Local Thermal Audit",
    description:
      "Zero-signup, 100% browser-local GS1 &amp; Sunrise 2027 Readiness Checker. Audit GS1 strings, Digital Link URIs, Zetik IR JSON, and .zpl/.tspl files across 203/300/600 DPI with zero cloud uploads.",
    ogTitle: "Zetik GS1 &amp; Sunrise 2027 Readiness Checker",
    ogDescription:
      "Zero-cloud GS1 syntax, Modulo-10, FNC1, 203/300/600 DPI thermal Dot-Snapping, EU Battery DPP &amp; EU INCO 1169/2011 audit.",
    bodyHtml: `
      <main data-prerendered="en">
        <h1>Zetik GS1 &amp; Sunrise 2027 Readiness Checker</h1>
        <p>100% Local &amp; Air-Gap Safe — Zero bytes leave your browser. All GS1 validation, 203/300/600 DPI thermal Dot-Snapping simulation, and PDF audit report generation run locally via zetik-wasm.</p>
        <ul>
          <li>GS1 Application Identifier syntax, Modulo-10 check digits, and FNC1 (0x1D) verification</li>
          <li>203 / 300 / 600 DPI thermal Dot-Snapping and Quiet Zone simulation</li>
          <li>Automatic GS1 Sunrise 2027 DataMatrix and Digital Link QR conversion</li>
          <li>EU Battery Digital Product Passport (Feb 2027) and EU INCO 1169/2011 pre-checks</li>
          <li>Client-side PDF audit report and zero-cloud Zetik Studio #ir= handoff</li>
        </ul>
      </main>`.trim(),
  },
  fr: {
    lang: "fr",
    title: "Verificateur GS1 &amp; Sunrise 2027 Zetik — Audit thermique 100 % local",
    description:
      "Verificateur GS1 &amp; Sunrise 2027 sans inscription et 100 % local dans votre navigateur. Auditez chaines GS1, URI Digital Link, Zetik IR JSON et fichiers .zpl/.tspl en 203/300/600 DPI sans envoi cloud.",
    ogTitle: "Verificateur GS1 &amp; Sunrise 2027 — Zetik",
    ogDescription:
      "Audit local sans cloud : syntaxe GS1, Modulo-10, FNC1, Dot-Snapping 203/300/600 DPI, Passeport Batterie UE et UE INCO 1169/2011.",
    bodyHtml: `
      <main data-prerendered="fr">
        <h1>Verificateur GS1 &amp; Sunrise 2027 — Zetik</h1>
        <p>100 % local &amp; compatible air-gap — 0 octet ne quitte votre navigateur. Toute validation GS1, simulation thermique 203/300/600 DPI et generation de rapport PDF s'executent localement via zetik-wasm.</p>
        <ul>
          <li>Syntaxe des identifiants GS1, cles Modulo-10 et separateurs FNC1 (0x1D)</li>
          <li>Simulation thermique Dot-Snapping et Quiet Zone 203 / 300 / 600 DPI</li>
          <li>Conversion automatique GS1 Sunrise 2027 DataMatrix et QR Digital Link</li>
          <li>Pre-controles Passeport Numerique Batterie UE (fev. 2027) et UE INCO 1169/2011</li>
          <li>Rapport d'audit PDF cote client et transfert sans cloud #ir= vers Zetik Studio</li>
        </ul>
      </main>`.trim(),
  },
} as const;

function staticSeoPrerenderPlugin(): Plugin {
  let outDir = "dist";

  return {
    name: "zetik-static-seo-prerender",
    apply: "build",
    configResolved(config) {
      outDir = path.resolve(config.root, config.build.outDir);
    },
    closeBundle() {
      const enIndexPath = path.join(outDir, "index.html");
      if (!fs.existsSync(enIndexPath)) {
        return;
      }
      const templateHtml = fs.readFileSync(enIndexPath, "utf8");

      const hreflangTags = [
        '<link rel="alternate" hreflang="en" href="/" />',
        '<link rel="alternate" hreflang="fr" href="/fr/" />',
        '<link rel="alternate" hreflang="x-default" href="/" />',
      ].join("\n    ");
      const withAlternates = templateHtml.replace("</head>", `    ${hreflangTags}\n  </head>`);

      // Inject EN static prerendered content into dist/index.html.
      const enHtml = withAlternates.replace(
        '<div id="root"></div>',
        `<div id="root">${PRERENDER_CONTENT.en.bodyHtml}</div>`,
      );
      fs.writeFileSync(enIndexPath, enHtml, "utf8");

      // Emit FR static prerendered page at dist/fr/index.html with localized SEO metadata.
      const frDir = path.join(outDir, "fr");
      fs.mkdirSync(frDir, { recursive: true });
      const frHtml = withAlternates
        .replace('<html lang="en">', '<html lang="fr">')
        .replace(/<title>[\s\S]*?<\/title>/, `<title>${PRERENDER_CONTENT.fr.title}</title>`)
        .replace(
          /<meta\s+name="description"\s+content="[\s\S]*?"\s*\/>/,
          `<meta name="description" content="${PRERENDER_CONTENT.fr.description}" />`,
        )
        .replace(
          /<meta\s+property="og:title"\s+content="[\s\S]*?"\s*\/>/,
          `<meta property="og:title" content="${PRERENDER_CONTENT.fr.ogTitle}" />`,
        )
        .replace(
          /<meta\s+property="og:description"\s+content="[\s\S]*?"\s*\/>/,
          `<meta property="og:description" content="${PRERENDER_CONTENT.fr.ogDescription}" />`,
        )
        .replace(
          '<div id="root"></div>',
          `<div id="root">${PRERENDER_CONTENT.fr.bodyHtml}</div>`,
        );
      fs.writeFileSync(path.join(frDir, "index.html"), frHtml, "utf8");
    },
  };
}

export default defineConfig({
  plugins: [react(), tailwindcss(), staticSeoPrerenderPlugin()],
  worker: {
    format: "es",
  },
  server: {
    fs: {
      allow: ["../.."],
    },
  },
  build: {
    target: "es2023",
    sourcemap: false,
  },
});
