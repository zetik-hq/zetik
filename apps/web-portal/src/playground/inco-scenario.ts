import {
  WasmCancelledError,
  isWasmCancelledError,
  type IncoEmphasis,
  type IncoLanguage,
  type LabelAuditReport,
  type LabelDocument,
  type PreviewFrameResult,
  type SupportedDpi,
  type WasmClient,
} from "@zetik/wasm-client";

export const INCO_LANGUAGES: readonly IncoLanguage[] = ["fr", "en", "de", "es", "it", "nl"];
export const INCO_EMPHASIS_MODES: readonly IncoEmphasis[] = [
  "bold",
  "underline",
  "bold_underline",
  "uppercase",
];
export const INCO_COMPARISON_DPIS: readonly SupportedDpi[] = [203, 600];

export const DEFAULT_INCO_PRODUCT_NAMES: Readonly<Record<IncoLanguage, string>> = {
  fr: "Brioche Feuilletée Beurre & Noisettes — 450g",
  en: "Artisan Butter & Hazelnut Brioche — 450g",
  de: "Butter-Haselnuss-Brioche — 450g",
  es: "Brioche Artesanal de Mantequilla y Avellanas — 450g",
  it: "Brioche Artigianale al Burro e Nocciole — 450g",
  nl: "Ambachtelijke Boter- & Hazelnootbrioche — 450g",
};

export const DEFAULT_INCO_INGREDIENTS: Readonly<Record<IncoLanguage, string>> = {
  fr: "Eau, farine de blé (42%), beurre (lait), sucre, œufs frais (12%), noisettes grillées (5%), crème fraîche, levure, beurre de cacao, sel, graines de sésame, traces possibles de soja et moutarde.",
  en: "Water, wheat flour (42%), butter (milk), sugar, fresh eggs (12%), roasted hazelnuts (5%), cream, yeast, cocoa butter, salt, sesame seeds, may contain traces of soy and mustard.",
  de: "Wasser, Weizenmehl (42%), Butter (Milch), Zucker, Vollei (12%), geröstete Haselnüsse (5%), Vollmilchpulver, Hefe, Kakaobutter, Salz, Sesamsamen, Spuren von Soja und Senf.",
  es: "Agua, harina de trigo (42%), mantequilla (leche), azúcar, huevo fresco (12%), avellanas tostadas (5%), nata, levadura, manteca de cacao, sal, sésamo, posibles trazas de soja y mostaza.",
  it: "Acqua, farina di grano tenero (42%), burro (latte), zucchero, uova fresche (12%), nocciole tostate (5%), panna, lievito, burro di cacao, sale, sesamo, possibili tracce di soia e senape.",
  nl: "Water, tarwebloem (42%), boter (melk), suiker, vrije-uitloopeieren (12%), geroosterde hazelnoten (5%), melkpoeder, gist, cacaoboter, zout, sesamzaad, sporen van soja en mosterd.",
};

export interface IncoSpan {
  text: string;
  isAllergen: boolean;
}

export interface IncoHighlightResult {
  spans: IncoSpan[];
  detectedAllergens: string[];
}

interface NormChar {
  ch: string;
  origStart: number;
  origEnd: number;
}

const EXACT_TERMS: Readonly<Record<IncoLanguage, readonly string[]>> = {
  fr: [
    "gluten",
    "farine de ble",
    "semoule de ble",
    "amidon de ble",
    "ble",
    "froment",
    "seigle",
    "orge",
    "avoine",
    "epeautre",
    "kamut",
    "malt",
    "crustaces",
    "crustace",
    "crevettes",
    "crevette",
    "homard",
    "crabe",
    "oeufs",
    "oeuf",
    "jaune d'oeuf",
    "blanc d'oeuf",
    "albumine",
    "poissons",
    "poisson",
    "saumon",
    "thon",
    "cabillaud",
    "anchois",
    "arachides",
    "arachide",
    "cacahuetes",
    "cacahuete",
    "soja",
    "lecithine de soja",
    "tofu",
    "lait",
    "creme fraiche",
    "creme",
    "beurre",
    "lactose",
    "fromage",
    "yaourt",
    "caseine",
    "lactoserum",
    "noisettes",
    "noisette",
    "amandes",
    "amande",
    "noix",
    "pistaches",
    "pistache",
    "noix de cajou",
    "noix de pecan",
    "celeri",
    "moutarde",
    "graines de sesame",
    "sesame",
    "sulfites",
    "sulfite",
    "anhydride sulfureux",
    "lupin",
    "mollusques",
    "mollusque",
    "moules",
    "huitres",
    "calamar",
  ],
  en: [
    "gluten",
    "wheat flour",
    "wheat",
    "rye",
    "barley",
    "oats",
    "oat",
    "spelt",
    "kamut",
    "malt",
    "crustaceans",
    "crustacean",
    "shrimp",
    "prawns",
    "prawn",
    "lobster",
    "crab",
    "eggs",
    "egg",
    "egg yolk",
    "egg white",
    "albumin",
    "fish",
    "salmon",
    "tuna",
    "cod",
    "anchovy",
    "anchovies",
    "peanuts",
    "peanut",
    "groundnut",
    "soybeans",
    "soybean",
    "soya",
    "soy",
    "soy lecithin",
    "tofu",
    "milk",
    "milk powder",
    "butter",
    "cream",
    "lactose",
    "cheese",
    "whey",
    "casein",
    "hazelnuts",
    "hazelnut",
    "almonds",
    "almond",
    "walnuts",
    "walnut",
    "cashews",
    "cashew",
    "pistachios",
    "pistachio",
    "pecans",
    "pecan",
    "celery",
    "mustard",
    "sesame seeds",
    "sesame",
    "sulphites",
    "sulfites",
    "sulphur dioxide",
    "sulfur dioxide",
    "lupin",
    "molluscs",
    "mollusks",
    "mussels",
    "oysters",
    "squid",
  ],
  de: [
    "gluten",
    "weizen",
    "weizenmehl",
    "roggen",
    "gerste",
    "hafer",
    "dinkel",
    "kamut",
    "malz",
    "krebstiere",
    "garnelen",
    "hummer",
    "krabben",
    "eier",
    "ei",
    "vollei",
    "eigelb",
    "eiweiss",
    "fisch",
    "lachs",
    "thunfisch",
    "erdnusse",
    "erdnuss",
    "soja",
    "sojabohnen",
    "milch",
    "butter",
    "sahne",
    "rahm",
    "laktose",
    "kase",
    "molke",
    "haselnusse",
    "haselnuss",
    "mandeln",
    "mandel",
    "walnusse",
    "walnuss",
    "pistazien",
    "cashew",
    "sellerie",
    "senf",
    "senfsaat",
    "sesam",
    "sesamsamen",
    "sulfite",
    "schwefeldioxid",
    "lupine",
    "lupinen",
    "weichtiere",
    "muscheln",
    "tintenfisch",
  ],
  es: [
    "gluten",
    "harina de trigo",
    "trigo",
    "centeno",
    "cebada",
    "avena",
    "espelta",
    "kamut",
    "malta",
    "crustaceos",
    "gambas",
    "langostinos",
    "bogavante",
    "cangrejo",
    "huevo",
    "huevos",
    "yema de huevo",
    "clara de huevo",
    "pescado",
    "salmon",
    "atun",
    "bacalao",
    "anchoa",
    "cacahuetes",
    "cacahuete",
    "mani",
    "soja",
    "lecitina de soja",
    "leche",
    "mantequilla",
    "nata",
    "lactosa",
    "queso",
    "suero de leche",
    "avellanas",
    "avellana",
    "almendras",
    "almendra",
    "nueces",
    "nuez",
    "pistachos",
    "anacardos",
    "apio",
    "mostaza",
    "sesamo",
    "ajonjoli",
    "sulfitos",
    "dioxido de azufre",
    "altramuces",
    "altramuz",
    "moluscos",
    "mejillones",
    "calamar",
  ],
  it: [
    "glutine",
    "farina di grano",
    "grano",
    "frumento",
    "segale",
    "orzo",
    "avena",
    "farro",
    "kamut",
    "malto",
    "crostacei",
    "gamberi",
    "gamberetti",
    "astice",
    "granchio",
    "uova",
    "uovo",
    "tuorlo",
    "albume",
    "pesce",
    "salmone",
    "tonno",
    "merluzzo",
    "acciughe",
    "arachidi",
    "arachide",
    "soia",
    "lecitina di soia",
    "latte",
    "burro",
    "panna",
    "lattosio",
    "formaggio",
    "siero di latte",
    "nocciole",
    "nocciola",
    "mandorle",
    "mandorla",
    "noci",
    "noce",
    "pistacchi",
    "anacardi",
    "sedano",
    "senape",
    "sesamo",
    "solfiti",
    "anidride solforosa",
    "lupini",
    "lupino",
    "molluschi",
    "cozze",
    "calamari",
  ],
  nl: [
    "gluten",
    "tarwe",
    "tarwebloem",
    "rogge",
    "gerst",
    "haver",
    "spelt",
    "kamut",
    "mout",
    "schaaldieren",
    "garnalen",
    "kreeft",
    "krab",
    "eieren",
    "ei",
    "eigeel",
    "eiwit",
    "vis",
    "zalm",
    "tonijn",
    "kabeljauw",
    "pinda",
    "pindas",
    "aardnoten",
    "soja",
    "sojabonen",
    "melk",
    "boter",
    "room",
    "lactose",
    "kaas",
    "wei",
    "hazelnoten",
    "hazelnoot",
    "amandelen",
    "amandel",
    "walnoten",
    "pistachenoten",
    "cashewnoten",
    "selderij",
    "mosterd",
    "sesam",
    "sesamzaad",
    "sulfiet",
    "sulfieten",
    "zwaveldioxide",
    "lupine",
    "weekdieren",
    "mosselen",
    "inktvis",
  ],
};

const COMPOUND_STEMS: Readonly<Partial<Record<IncoLanguage, readonly string[]>>> = {
  de: [
    "weizen",
    "roggen",
    "gerste",
    "hafer",
    "dinkel",
    "milch",
    "butter",
    "sahne",
    "laktose",
    "haselnuss",
    "walnuss",
    "erdnuss",
    "mandel",
    "soja",
    "senf",
    "sesam",
    "sellerie",
    "fisch",
    "lupin",
    "sulfit",
    "vollei",
    "eigelb",
    "eiweiss",
  ],
  nl: [
    "tarwe",
    "rogge",
    "gerst",
    "haver",
    "spelt",
    "melk",
    "boter",
    "lactose",
    "hazelnoot",
    "hazelnoten",
    "walnoot",
    "amandel",
    "pinda",
    "soja",
    "mosterd",
    "sesam",
    "selderij",
    "eieren",
    "eigeel",
    "eiwit",
    "lupine",
    "sulfiet",
  ],
};

const EXCLUSION_TERMS: Readonly<Record<IncoLanguage, readonly string[]>> = {
  fr: ["beurre de cacao", "lait de coco", "noix de coco", "noix de muscade"],
  en: ["cocoa butter", "coconut milk", "coconut", "nutmeg", "shea butter"],
  de: ["kakaobutter", "kokosmilch", "kokosnuss", "muskatnuss"],
  es: ["manteca de cacao", "leche de coco", "nuez moscada"],
  it: ["burro di cacao", "latte di cocco", "noce moscata"],
  nl: ["cacaoboter", "kokosmelk", "kokosnoot", "nootmuskaat"],
};

function isWordChar(ch: string): boolean {
  return /[a-z0-9]/.test(ch);
}

function normalizeWithOffsets(input: string): NormChar[] {
  const out: NormChar[] = [];

  for (let i = 0; i < input.length; ) {
    const codePoint = input.codePointAt(i);
    if (codePoint === undefined) {
      break;
    }
    const rawChar = String.fromCodePoint(codePoint);
    const origStart = i;
    const origEnd = i + rawChar.length;
    i = origEnd;

    let folded = rawChar
      .normalize("NFKD")
      .replace(/[\u0300-\u036f]/g, "")
      .toLowerCase();

    if (folded === "œ") {
      folded = "oe";
    } else if (folded === "æ") {
      folded = "ae";
    } else if (folded === "ß") {
      folded = "ss";
    }

    for (const c of folded) {
      if (/\s/.test(c) || c === "-") {
        const last = out[out.length - 1];
        if (last && last.ch === " ") {
          last.origEnd = origEnd;
        } else {
          out.push({ ch: " ", origStart, origEnd });
        }
      } else {
        out.push({ ch: c, origStart, origEnd });
      }
    }
  }

  return out;
}

function findWholeWordRanges(norm: NormChar[], term: string): Array<[number, number]> {
  const ranges: Array<[number, number]> = [];
  const tLen = term.length;
  if (tLen === 0 || norm.length < tLen) {
    return ranges;
  }

  for (let start = 0; start <= norm.length - tLen; start += 1) {
    let matches = true;
    for (let k = 0; k < tLen; k += 1) {
      if (norm[start + k]?.ch !== term[k]) {
        matches = false;
        break;
      }
    }
    if (!matches) {
      continue;
    }
    const prev = start > 0 ? norm[start - 1]?.ch ?? " " : " ";
    const next = start + tLen < norm.length ? norm[start + tLen]?.ch ?? " " : " ";
    if (!isWordChar(prev) && !isWordChar(next)) {
      ranges.push([start, start + tLen]);
    }
  }
  return ranges;
}

function extractWordSpans(norm: NormChar[]): Array<[number, number]> {
  const words: Array<[number, number]> = [];
  let start = -1;
  for (let i = 0; i < norm.length; i += 1) {
    const ch = norm[i]?.ch ?? " ";
    if (isWordChar(ch)) {
      if (start === -1) {
        start = i;
      }
    } else if (start !== -1) {
      words.push([start, i]);
      start = -1;
    }
  }
  if (start !== -1) {
    words.push([start, norm.length]);
  }
  return words;
}

/**
 * Highlights EU Regulation 1169/2011 (INCO) 14 allergens in an ingredient string
 * across FR/EN/DE/ES/IT/NL while preserving every byte of the original text.
 */
export function highlightIncoAllergens(input: string, language: IncoLanguage): IncoHighlightResult {
  if (input.length === 0) {
    return { spans: [], detectedAllergens: [] };
  }

  const norm = normalizeWithOffsets(input);
  if (norm.length === 0) {
    return { spans: [{ text: input, isAllergen: false }], detectedAllergens: [] };
  }

  const excluded = new Array<boolean>(norm.length).fill(false);
  for (const excl of EXCLUSION_TERMS[language]) {
    for (const [s, e] of findWholeWordRanges(norm, excl)) {
      for (let i = s; i < e; i += 1) {
        excluded[i] = true;
      }
    }
  }

  const intervals: Array<[number, number]> = [];
  for (const term of EXACT_TERMS[language]) {
    for (const [s, e] of findWholeWordRanges(norm, term)) {
      let isExcl = false;
      for (let i = s; i < e; i += 1) {
        if (excluded[i]) {
          isExcl = true;
          break;
        }
      }
      if (!isExcl) {
        const startItem = norm[s];
        const endItem = norm[e - 1];
        if (startItem && endItem) {
          intervals.push([startItem.origStart, endItem.origEnd]);
        }
      }
    }
  }

  const stems = COMPOUND_STEMS[language];
  if (stems && stems.length > 0) {
    const words = extractWordSpans(norm);
    for (const [ws, we] of words) {
      let allExcluded = true;
      for (let i = ws; i < we; i += 1) {
        if (!excluded[i]) {
          allExcluded = false;
          break;
        }
      }
      if (allExcluded) {
        continue;
      }
      const wordText = norm
        .slice(ws, we)
        .map((n) => n.ch)
        .join("");
      if (stems.some((stem) => wordText.includes(stem))) {
        const startItem = norm[ws];
        const endItem = norm[we - 1];
        if (startItem && endItem) {
          intervals.push([startItem.origStart, endItem.origEnd]);
        }
      }
    }
  }

  if (intervals.length === 0) {
    return { spans: [{ text: input, isAllergen: false }], detectedAllergens: [] };
  }

  intervals.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  const merged: Array<[number, number]> = [];
  for (const [start, end] of intervals) {
    const prev = merged[merged.length - 1];
    if (prev && start <= prev[1]) {
      prev[1] = Math.max(prev[1], end);
    } else {
      merged.push([start, end]);
    }
  }

  const spans: IncoSpan[] = [];
  const detectedAllergens: string[] = [];
  let cursor = 0;
  for (const [start, end] of merged) {
    if (start > cursor) {
      spans.push({ text: input.slice(cursor, start), isAllergen: false });
    }
    const text = input.slice(start, end);
    spans.push({ text, isAllergen: true });
    detectedAllergens.push(text);
    cursor = end;
  }
  if (cursor < input.length) {
    spans.push({ text: input.slice(cursor), isAllergen: false });
  }

  return { spans, detectedAllergens };
}

/**
 * Builds the pre-loaded EU INCO 1169/2011 agrifood `LabelDocument` (100x70 mm)
 * with an `inco_formatter` rich-text layer and a GS1-128 batch barcode.
 */
export function buildIncoLabelDocument(
  language: IncoLanguage,
  emphasis: IncoEmphasis = "bold_underline",
): LabelDocument {
  return {
    ir_version: "1.0",
    id: "0195f2c0-7a1b-7000-8000-000000000190",
    canvas: {
      width_um: 100_000,
      height_um: 70_000,
      corner_radius_um: 2_000,
      gap_um: 3_000,
      media_type: "direct_thermal",
      orientation: 0,
    },
    variables: {
      product_name: { type: "string", max_length: 100 },
      ingredients: { type: "string", max_length: 800 },
      gtin: { type: "gs1_gtin14" },
      lot: { type: "string", max_length: 20 },
      best_before: { type: "string", max_length: 6 },
    },
    computed: {},
    fragments: [],
    translations: {},
    layers: [
      {
        type: "shape_box",
        layer_id: "agrifood_frame",
        x_um: 2_000,
        y_um: 2_000,
        width_um: 96_000,
        height_um: 66_000,
        stroke_um: 350,
        corner_radius_um: 0,
        filled: false,
      },
      {
        type: "rich_text",
        layer_id: "product_header",
        x_um: 5_000,
        y_um: 5_000,
        width_um: 90_000,
        height_um: 9_000,
        font_family: "Inter",
        font_size_um: 2_800,
        auto_shrink_min_um: 1_800,
        text_expr: "product_name",
        align: "left",
        rotation: 0,
      },
      {
        type: "rich_text",
        layer_id: "inco_ingredients",
        x_um: 5_000,
        y_um: 15_000,
        width_um: 90_000,
        height_um: 27_000,
        font_family: "Inter",
        font_size_um: 1_800,
        auto_shrink_min_um: 1_200,
        text_expr: "ingredients",
        align: "left",
        inco_formatter: {
          language,
          emphasis,
        },
        rotation: 0,
      },
      {
        type: "barcode_1d",
        layer_id: "agrifood_gs1_128",
        x_um: 5_000,
        y_um: 45_000,
        width_um: 90_000,
        height_um: 20_000,
        symbology: "gs1_128",
        target_module_um: 250,
        quiet_zone_modules: 10,
        show_human_readable: true,
        gs1_elements: [
          { ai: "01", expr: "gtin" },
          { ai: "10", expr: "lot" },
          { ai: "15", expr: "best_before" },
        ],
        rotation: 0,
      },
    ],
  };
}

export interface IncoScenarioInput {
  productName: string;
  ingredients: string;
  language: IncoLanguage;
  emphasis: IncoEmphasis;
  lot: string;
  bestBefore: string;
}

export interface IncoDpiSnapshot {
  dpi: SupportedDpi;
  audit: LabelAuditReport;
  preview: PreviewFrameResult | null;
}

export interface IncoMultiDpiResult {
  document: LabelDocument;
  data: Record<string, string>;
  snapshots: IncoDpiSnapshot[];
  incoCompliant: boolean;
  incoViolations: string[];
}

/**
 * Renders and audits the Scenario 1 EU INCO agrifood label at 203 DPI and 600 DPI
 * sequentially so latest-wins Worker channels never cancel each other.
 */
export async function runIncoMultiDpiPreview(
  wasmClient: WasmClient,
  input: IncoScenarioInput,
  referenceDate: string = new Date().toISOString().slice(0, 10),
  isCancelled?: () => boolean,
): Promise<IncoMultiDpiResult> {
  const assertNotCancelled = (): void => {
    if (isCancelled?.()) {
      throw new WasmCancelledError("INCO preview superseded by newer run");
    }
  };

  const document = buildIncoLabelDocument(input.language, input.emphasis);
  const data: Record<string, string> = {
    product_name: input.productName.trim() || DEFAULT_INCO_PRODUCT_NAMES[input.language],
    ingredients: input.ingredients,
    gtin: "03456789012340",
    lot: input.lot.trim() || "LOT2026A",
    best_before: input.bestBefore.trim() || "261115",
  };

  const docJson = JSON.stringify(document);
  const dataJson = JSON.stringify(data);

  const snapshots: IncoDpiSnapshot[] = [];
  for (const dpi of INCO_COMPARISON_DPIS) {
    assertNotCancelled();
    const [audit, preview] = await Promise.all([
      wasmClient.auditLabel(docJson, dataJson, {
        dpi,
        regulatory_profile: "sunrise_2027",
        validation_profile: "standard",
        reference_date: referenceDate,
        holiday_country: "FR",
      }),
      wasmClient
        .renderPreview(docJson, dataJson, {
          dpi,
          reference_date: referenceDate,
          holiday_country: "FR",
        })
        .catch((err: unknown) => {
          if (isWasmCancelledError(err)) {
            throw err;
          }
          return null;
        }),
    ]);
    assertNotCancelled();
    snapshots.push({ dpi, audit, preview });
  }

  const primaryAudit = snapshots[0]?.audit;
  const incoViolations =
    primaryAudit?.ir_validation.diagnostics
      .filter((d) => d.code.includes("inco"))
      .map((d) => d.message) ?? [];

  return {
    document,
    data,
    snapshots,
    incoCompliant: incoViolations.length === 0,
    incoViolations,
  };
}
