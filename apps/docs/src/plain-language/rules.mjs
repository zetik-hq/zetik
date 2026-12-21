/**
 * Single source of truth for plain-language docs rules.
 *
 * Shared by the checker (`checker.mjs`), the screenshot capture script
 * (`e2e/docs-capture/capture-screenshots.ts`), and the published EN/FR style
 * guide (`src/components/StyleGuideRules.astro`) so the rules cannot drift.
 */

export const MAX_SENTENCE_WORDS = 25;
export const MAX_SCREENSHOT_BYTES = 200 * 1024;

export const HOWTO_HEADINGS = {
  en: ["What you need", "Steps", "Check that it worked", "Next step"],
  fr: [
    "Ce dont vous avez besoin",
    "Étapes",
    "Vérifier que cela fonctionne",
    "Étape suivante",
  ],
};

export const BANNED_JARGON = [
  {
    term: "SQLite WAL",
    locales: ["en", "fr"],
    replacement: {
      en: "local database",
      fr: "base de données locale",
    },
  },
  {
    term: "Tokio",
    locales: ["en", "fr"],
    replacement: {
      en: "print engine",
      fr: "moteur d'impression",
    },
  },
  {
    term: "print_ledger",
    locales: ["en", "fr"],
    replacement: {
      en: "print log (or wrap it in backticks)",
      fr: "journal d'impression (ou placez-le entre apostrophes inverses)",
    },
  },
  {
    term: "chained SHA-512",
    locales: ["en", "fr"],
    replacement: {
      en: "tamper-evident log",
      fr: "journal infalsifiable",
    },
  },
  {
    term: "idempotency_key",
    locales: ["en", "fr"],
    replacement: {
      en: "unique job reference (or wrap it in backticks)",
      fr: "référence unique de tâche (ou placez-la entre apostrophes inverses)",
    },
  },
  {
    term: "idempotent",
    locales: ["en"],
    replacement: {
      en: "safe to retry",
      fr: "sans risque en cas de relance",
    },
  },
  {
    term: "idempotente",
    locales: ["fr"],
    replacement: {
      en: "safe to retry",
      fr: "sans risque en cas de relance",
    },
  },
  {
    term: "spooler",
    locales: ["en", "fr"],
    replacement: {
      en: "print queue",
      fr: "file d'impression",
    },
  },
  {
    term: "daemon",
    locales: ["en"],
    replacement: {
      en: "background service",
      fr: "service en arrière-plan",
    },
  },
  {
    term: "démon",
    locales: ["fr"],
    replacement: {
      en: "background service",
      fr: "service en arrière-plan",
    },
  },
  {
    term: "i64",
    locales: ["en", "fr"],
    replacement: {
      en: "exact whole numbers",
      fr: "nombres entiers exacts",
    },
  },
  {
    term: "micrometers",
    locales: ["en"],
    replacement: {
      en: "millimeters",
      fr: "millimètres",
    },
  },
  {
    term: "micromètres",
    locales: ["fr"],
    replacement: {
      en: "millimeters",
      fr: "millimètres",
    },
  },
  {
    term: "nanometers",
    locales: ["en"],
    replacement: {
      en: "millimeters",
      fr: "millimètres",
    },
  },
  {
    term: "nanomètres",
    locales: ["fr"],
    replacement: {
      en: "millimeters",
      fr: "millimètres",
    },
  },
  {
    term: "WebAssembly",
    locales: ["en", "fr"],
    replacement: {
      en: "in your browser",
      fr: "dans votre navigateur",
    },
  },
  {
    term: "base64url",
    locales: ["en", "fr"],
    replacement: {
      en: "share link",
      fr: "lien de partage",
    },
  },
  {
    term: "deflate-raw",
    locales: ["en", "fr"],
    replacement: {
      en: "compressed link",
      fr: "lien compressé",
    },
  },
  {
    term: "ML-DSA-65",
    locales: ["en", "fr"],
    replacement: {
      en: "digital signature",
      fr: "signature numérique",
    },
  },
  {
    term: "post-quantum",
    locales: ["en"],
    replacement: {
      en: "digital signature",
      fr: "signature numérique",
    },
  },
  {
    term: "post-quantique",
    locales: ["fr"],
    replacement: {
      en: "digital signature",
      fr: "signature numérique",
    },
  },
  {
    term: "mTLS",
    locales: ["en", "fr"],
    replacement: {
      en: "encrypted link",
      fr: "connexion chiffrée",
    },
  },
  {
    term: "BTreeMap",
    locales: ["en", "fr"],
    replacement: {
      en: "fixed order",
      fr: "ordre fixe",
    },
  },
  {
    term: "ZPL",
    locales: ["en", "fr"],
    replacement: {
      en: "printer format (or wrap it in backticks)",
      fr: "format d'imprimante (ou placez-le entre apostrophes inverses)",
    },
  },
];
