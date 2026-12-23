import { createTranslator, type Locale } from "@zetik/ui";
import { toWinAnsiSafe, wrapText } from "../shared/pdf-utils.js";
import { TCO_DICTIONARY } from "./i18n.js";
import {
  TCO_METHODOLOGY_BASES,
  TCO_METHODOLOGY_DATE,
  buildTcoMethodology,
  formatMonths,
  formatWholePercent,
  zetikTierLabel,
  type TcoMethodologyBasis,
} from "./tco-methodology.js";
import {
  ZETIK_ANNUAL_DISCOUNT_PERCENT,
  formatEuroCents,
  formatPercentBps,
  type TcoSimulationResult,
} from "./tco-model.js";

const PDF_COPY = {
  en: {
    title: "Zetik 36-Month TCO & ROI Budget Executive Summary",
    subject: "36-Month TCO simulation (sites: {sites}, printers: {printers}) - {date}",
    subtitle: "100% Client-Side Financial Simulation (0 bytes transmitted over network)",
    dateLine: "Reference date: {date}",
    section1: "1. Industrial Deployment Parameters",
    sites: "Industrial sites: {value}",
    printers: "Permanent thermal printers: {value}",
    seasonal: "Extra seasonal printers: {value}",
    seasonalValue: "{count}, {months} per year",
    seasonalNone: "None",
    windowsSql: "Dedicated Windows Server / SQL infrastructure: {value}",
    part11: "FDA 21 CFR Part 11 / Annex 11 quality validation: {value}",
    tier: "Selected Zetik edition: {value}",
    billing: "Billing mode: {value}",
    billingAnnual: "Annual commitment ({percent} discount applied)",
    billingMonthly: "Monthly standard billing (list price)",
    yes: "Yes",
    no: "No",
    section2: "2. 36-Month TCO Breakdown (EUR HT)",
    rowTotal: "TOTAL 36-MONTH TCO (HT)",
    section3: "3. Executive ROI & Sovereign Resilience Summary",
    netSavings: "36-Month Net Savings: {amount} ({percent})",
    annualAvg: "Average annual savings: {amount}",
    discountSaved: "Zetik annual billing discount, included above: {amount}",
    resilienceNote:
      "Operational bonus: Zero Factory Stoppage (offline-autonomous zetik-edge + <500 ms HA), native GS1 Sunrise 2027, and ANSSI / CNSA 2.0 Post-Quantum signatures (Ed25519 + ML-DSA-65).",
    section4: "4. Methodology & Assumptions",
    footer: "Generated 100% locally in your browser by Zetik Web Portal (pdf-lib, zero cloud).",
  },
  fr: {
    title: "Note de Synthèse Budgétaire TCO & ROI 36 mois - Zetik",
    subject: "Simulation TCO 36 mois (sites : {sites}, imprimantes : {printers}) - {date}",
    subtitle: "Simulation financière 100 % locale dans le navigateur (0 octet transmis)",
    dateLine: "Date de référence : {date}",
    section1: "1. Paramètres de déploiement industriel",
    sites: "Sites industriels : {value}",
    printers: "Imprimantes thermiques permanentes : {value}",
    seasonal: "Imprimantes saisonnières en plus : {value}",
    seasonalValue: "{count}, {months} par an",
    seasonalNone: "Aucune",
    windowsSql: "Infrastructure Windows Server / SQL dédiée : {value}",
    part11: "Validation Qualité FDA 21 CFR Part 11 / Annexe 11 : {value}",
    tier: "Édition Zetik retenue : {value}",
    billing: "Mode de facturation : {value}",
    billingAnnual: "Engagement annuel (remise de {percent} appliquée)",
    billingMonthly: "Facturation mensuelle standard (tarif public)",
    yes: "Oui",
    no: "Non",
    section2: "2. Comparatif détaillé TCO 36 mois (EUR HT)",
    rowTotal: "TOTAL TCO 36 MOIS (HT)",
    section3: "3. Synthèse ROI & Souveraineté industrielle",
    netSavings: "Économie nette sur 36 mois : {amount} ({percent})",
    annualAvg: "Économie annuelle moyenne : {amount}",
    discountSaved: "Remise Zetik pour facturation annuelle, incluse ci-dessus : {amount}",
    resilienceNote:
      "Bénéfices opérationnels : Zéro Arrêt Usine (zetik-edge autonome hors-ligne + HA <500 ms), conformité GS1 Sunrise 2027 native et signatures Post-Quantiques ANSSI / CNSA 2.0.",
    section4: "4. Méthodologie et hypothèses",
    footer: "Généré 100 % localement dans votre navigateur par Zetik Web Portal (pdf-lib, zéro cloud).",
  },
} as const;

const PAGE_WIDTH = 595.28;
const PAGE_HEIGHT = 841.89;
const MARGIN = 42;
const TOP_Y = 800;
/** Lowest baseline of body text, above the footer. */
const BOTTOM_Y = 52;
const FOOTER_Y = 28;
const CONTENT_RIGHT = PAGE_WIDTH - MARGIN;
const COL_LEGACY_X = 335;
const COL_ZETIK_X = 455;
const COLUMN_GAP = 10;
const LINE_HEIGHT = 1.32;

/**
 * Generates a localized EN/FR 36-Month TCO/ROI Budget Executive Summary PDF, with the
 * dated methodology, 100% client-side via lazy-loaded `pdf-lib` with zero network requests.
 */
export async function generateTcoBudgetPdf(
  result: TcoSimulationResult,
  locale: Locale = "en",
): Promise<Uint8Array> {
  const { PDFDocument, StandardFonts, rgb } = await import("pdf-lib");
  const copy = createTranslator(PDF_COPY, locale);
  const t = createTranslator(TCO_DICTIONARY, locale);
  const fmt = (cents: number) => formatEuroCents(cents, locale, { asciiCurrency: true });
  const yesNo = (value: boolean) => (value ? copy("yes") : copy("no"));
  const { input } = result;

  const ink = rgb(0.11, 0.13, 0.16);
  const muted = rgb(0.35, 0.38, 0.44);
  const green = rgb(0.02, 0.47, 0.34);
  const red = rgb(0.75, 0.12, 0.12);

  const pdfDoc = await PDFDocument.create();
  pdfDoc.setLanguage(locale === "fr" ? "fr-FR" : "en-US");
  pdfDoc.setTitle(copy("title"));
  pdfDoc.setSubject(
    copy("subject", {
      sites: input.sites,
      printers: input.printers,
      date: result.referenceDate,
    }),
  );
  pdfDoc.setProducer("Zetik Web Portal (client-side pdf-lib)");
  pdfDoc.setCreator("Zetik 36-Month TCO/ROI Simulator");

  const fonts = {
    regular: await pdfDoc.embedFont(StandardFonts.Helvetica),
    bold: await pdfDoc.embedFont(StandardFonts.HelveticaBold),
    mono: await pdfDoc.embedFont(StandardFonts.Courier),
  };

  let page = pdfDoc.addPage([PAGE_WIDTH, PAGE_HEIGHT]);
  let y = TOP_Y;

  /** Starts a new page when a block of `height` points does not fit on the current one. */
  const ensureSpace = (height: number) => {
    if (y - height < BOTTOM_Y) {
      page = pdfDoc.addPage([PAGE_WIDTH, PAGE_HEIGHT]);
      y = TOP_Y;
    }
  };

  interface TextStyle {
    size: number;
    font?: keyof typeof fonts;
    color?: ReturnType<typeof rgb>;
    x?: number;
    maxWidth?: number;
    after?: number;
  }

  const measure = (text: string, style: TextStyle): number => {
    const maxWidth = style.maxWidth ?? CONTENT_RIGHT - (style.x ?? MARGIN);
    const lines = wrapText(text, fonts[style.font ?? "regular"], style.size, maxWidth);
    return lines.length * style.size * LINE_HEIGHT + (style.after ?? 0);
  };

  const drawLines = (text: string, style: TextStyle) => {
    const font = fonts[style.font ?? "regular"];
    const x = style.x ?? MARGIN;
    for (const line of wrapText(text, font, style.size, style.maxWidth ?? CONTENT_RIGHT - x)) {
      page.drawText(line, { x, y, size: style.size, font, color: style.color ?? ink });
      y -= style.size * LINE_HEIGHT;
    }
    y -= style.after ?? 0;
  };

  /** Draws consecutive paragraphs that must stay on the same page. */
  const drawBlock = (parts: readonly (readonly [string, TextStyle])[]) => {
    ensureSpace(parts.reduce((height, [text, style]) => height + measure(text, style), 0));
    for (const [text, style] of parts) {
      drawLines(text, style);
    }
  };

  const drawDivider = () => {
    page.drawLine({
      start: { x: MARGIN, y: y + 4 },
      end: { x: CONTENT_RIGHT, y: y + 4 },
      thickness: 0.75,
      color: rgb(0.84, 0.86, 0.9),
    });
    y -= 13;
  };

  const sectionTitle: TextStyle = { size: 11, font: "bold", after: 4 };

  // Header
  drawLines(copy("title"), { size: 15, font: "bold", after: 2 });
  drawLines(copy("subtitle"), { size: 9, color: green, after: 2 });
  drawLines(copy("dateLine", { date: result.referenceDate }), {
    size: 9,
    font: "mono",
    color: muted,
    after: 6,
  });
  drawDivider();

  // Section 1: deployment inputs
  drawLines(copy("section1"), sectionTitle);
  const seasonal =
    input.seasonalPrinters > 0
      ? copy("seasonalValue", {
          count: input.seasonalPrinters,
          months: formatMonths(input.seasonalMonths, locale),
        })
      : copy("seasonalNone");
  const billing = input.annualBillingDiscount
    ? copy("billingAnnual", { percent: formatWholePercent(ZETIK_ANNUAL_DISCOUNT_PERCENT, locale) })
    : copy("billingMonthly");
  for (const line of [
    copy("sites", { value: input.sites }),
    copy("printers", { value: input.printers }),
    copy("seasonal", { value: seasonal }),
    copy("windowsSql", { value: yesNo(input.hasDedicatedWindowsSql) }),
    copy("part11", { value: yesNo(input.requiresPart11) }),
    copy("tier", { value: zetikTierLabel(result.selectedTier, locale, { asciiCurrency: true }) }),
    copy("billing", { value: billing }),
  ]) {
    drawLines(`- ${line}`, { size: 9.5, after: 2 });
  }
  y -= 6;
  drawDivider();

  // Section 2: 36-month cost comparison table
  drawLines(copy("section2"), { ...sectionTitle, after: 6 });
  const drawRow = (
    label: string,
    legacyValue: string,
    zetikValue: string,
    options: { bold?: boolean; highlight?: boolean; subline?: string } = {},
  ) => {
    const size = options.bold ? 9.5 : 9;
    const valueFont = options.bold ? fonts.bold : fonts.mono;
    const valueSize = options.bold ? 9.5 : 8.5;
    // The label comes first so that text extraction and screen readers keep the row order.
    const rowY = y;
    drawLines(label, {
      size,
      font: options.bold ? "bold" : "regular",
      maxWidth: COL_LEGACY_X - MARGIN - COLUMN_GAP,
      after: 3,
    });
    page.drawText(legacyValue, {
      x: COL_LEGACY_X,
      y: rowY,
      size: valueSize,
      font: valueFont,
      color: muted,
    });
    page.drawText(zetikValue, {
      x: COL_ZETIK_X,
      y: rowY,
      size: valueSize,
      font: valueFont,
      color: options.highlight ? green : ink,
    });
    if (options.subline) {
      drawLines(options.subline, { size: 8, color: muted, x: MARGIN + 8, after: 3 });
    }
  };

  const [y1, y2, y3] = result.competitorSoftwareYearlyCents;
  drawRow(t("colItem"), t("colLegacy"), t("colZetik"), { bold: true });
  drawRow(t("rowSoftware"), fmt(result.competitorSoftware36mCents), fmt(result.zetikTotal36mCents), {
    subline: t("rowSoftwareSub", { y1: fmt(y1), y2: fmt(y2), y3: fmt(y3) }),
  });
  drawRow(t("rowSeasonal"), fmt(result.competitorSeasonalYearlyCents), fmt(0));
  drawRow(
    t("rowWinSql"),
    fmt(result.competitorWindowsSql36mCents),
    fmt(result.zetikWindowsSql36mCents),
  );
  drawRow(
    t("rowItMaint"),
    fmt(result.competitorItMaintenance36mCents),
    fmt(result.zetikItMaintenance36mCents),
  );
  y -= 3;
  drawRow(
    copy("rowTotal"),
    fmt(result.competitorTotal36mCents),
    fmt(result.zetikTotal36mCents),
    { bold: true, highlight: true },
  );
  y -= 4;
  drawDivider();

  // Section 3: ROI and net savings
  drawLines(copy("section3"), { ...sectionTitle, after: 6 });
  drawLines(
    copy("netSavings", {
      amount: fmt(result.netSavings36mCents),
      percent: formatPercentBps(result.savingsPercentBps, locale),
    }),
    { size: 12, font: "bold", color: result.netSavings36mCents >= 0 ? green : red, after: 3 },
  );
  drawLines(t("summaryAssumptionsNote"), { size: 9, color: muted, after: 4 });
  drawLines(copy("annualAvg", { amount: fmt(result.annualAverageSavingsCents) }), {
    size: 9.5,
    after: 2,
  });
  if (input.annualBillingDiscount) {
    drawLines(
      copy("discountSaved", { amount: fmt(result.zetikAnnualDiscountSavings36mCents) }),
      { size: 9.5, after: 2 },
    );
  }
  y -= 4;
  drawLines(copy("resilienceNote"), { size: 8.5, color: muted });

  // Section 4: dated methodology, on its own page so that it can be reviewed separately
  page = pdfDoc.addPage([PAGE_WIDTH, PAGE_HEIGHT]);
  y = TOP_Y;
  drawBlock([
    [copy("section4"), { size: 13, font: "bold", after: 2 }],
    [
      `${t("methodDateLabel")} ${TCO_METHODOLOGY_DATE}`,
      { size: 9, font: "mono", color: muted, after: 5 },
    ],
    [t("methodIntro"), { size: 9, after: 8 }],
  ]);

  const groupTitles: Record<TcoMethodologyBasis, string> = {
    list_price: t("methodGroupListPrice"),
    assumption: t("methodGroupAssumption"),
    rule: t("methodGroupRule"),
  };
  const entries = buildTcoMethodology(locale, {
    assumptions: result.assumptions,
    surge: input,
    asciiCurrency: true,
  });
  for (const basis of TCO_METHODOLOGY_BASES) {
    entries
      .filter((entry) => entry.basis === basis)
      .forEach((entry, index) => {
        const inUse = entry.valueInUse
          ? ` (${t("methodInUse", { value: entry.valueInUse })})`
          : "";
        drawBlock([
          ...(index === 0
            ? [[groupTitles[basis], { size: 10.5, font: "bold", color: green, after: 5 }] as const]
            : []),
          [entry.label, { size: 9.5, font: "bold" }],
          [`${entry.value}${inUse}`, { size: 9, font: "mono", color: green }],
          [entry.detail, { size: 9, after: 7 }],
        ]);
      });
    y -= 4;
  }

  // Footer on every page
  const pages = pdfDoc.getPages();
  pages.forEach((footerPage, index) => {
    const style = { y: FOOTER_Y, size: 8, font: fonts.regular, color: muted };
    const pageNumber = `Page ${index + 1}/${pages.length}`;
    footerPage.drawText(toWinAnsiSafe(copy("footer")), { ...style, x: MARGIN });
    footerPage.drawText(pageNumber, {
      ...style,
      x: CONTENT_RIGHT - fonts.regular.widthOfTextAtSize(pageNumber, style.size),
    });
  });

  return pdfDoc.save();
}
