import type { Locale } from "@zetik/ui";
import { toWinAnsiSafe, truncateLine } from "../shared/pdf-utils.js";
import {
  ZETIK_ANNUAL_DISCOUNT_PERCENT,
  formatEuroCents,
  formatPercentBps,
  type TcoSimulationResult,
  type ZetikTcoTier,
} from "./tco-model.js";

const TIER_LABELS: Record<Locale, Record<ZetikTcoTier, string>> = {
  en: {
    pro: "Zetik Pro / Plant (EUR 190 HT/mo/site)",
    enterprise_490: "Zetik Enterprise Tier 1 (EUR 490 HT/mo/site)",
    enterprise_590: "Zetik Enterprise Standard (EUR 590 HT/mo/site)",
    enterprise_890: "Zetik Enterprise Critical (EUR 890 HT/mo/site)",
  },
  fr: {
    pro: "Zetik Pro / Usine (190 EUR HT/mois/site)",
    enterprise_490: "Zetik Enterprise Palier 1 (490 EUR HT/mois/site)",
    enterprise_590: "Zetik Enterprise Standard (590 EUR HT/mois/site)",
    enterprise_890: "Zetik Enterprise Critique (890 EUR HT/mois/site)",
  },
};

const PDF_COPY = {
  en: {
    title: "Zetik 36-Month TCO & ROI Budget Executive Summary",
    subtitle: "100% Client-Side Financial Simulation (0 bytes transmitted over network)",
    dateLabel: "Reference Date",
    section1: "1. Industrial Deployment Parameters",
    sites: "Industrial Sites",
    printers: "Total Thermal Printers",
    windowsSql: "Dedicated Windows Server / SQL Infrastructure",
    part11: "FDA 21 CFR Part 11 / Annex 11 Quality Validation",
    tier: "Selected Zetik Edition",
    billing: "Billing Mode",
    billingAnnual: `Annual commitment (-${ZETIK_ANNUAL_DISCOUNT_PERCENT}% discount applied)`,
    billingMonthly: "Monthly standard billing (list price)",
    yes: "Yes",
    no: "No",
    section2: "2. Competitor Baseline Assumptions (Editable)",
    perPrinter: "Legacy per-printer annual license (Loftware / BarTender)",
    escalation: "Compounded annual license escalation",
    winSqlPerSite: "Windows Server + CAL + SQL licenses per site (36 months)",
    itMaintPerSite: "Windows / Spooler IT maintenance per site (per year)",
    part11PerSite: "21 CFR Part 11 quality governance per site (per year)",
    section3: "3. 36-Month TCO Breakdown (EUR HT)",
    colItem: "Cost Category (36 Months)",
    colLegacy: "Legacy Suite",
    colZetik: "Zetik",
    rowSoftware: "Software Subscription & Governance (Y1 / Y2 / Y3)",
    rowWinSql: "Windows Server + CAL + SQL Infrastructure",
    rowItMaint: "Windows / Spooler IT Maintenance & Patching",
    rowSeasonal: "Adding Seasonal Printers (Unlimited on Zetik)",
    rowSeasonalLegacy: "Extra license quote",
    rowSeasonalZetik: "EUR 0 (Unlimited)",
    rowTotal: "TOTAL 36-MONTH TCO (HT)",
    section4: "4. Executive ROI & Sovereign Resilience Summary",
    netSavings: "36-Month Net Savings",
    annualAvg: "Average Annual Savings",
    discountSaved: "Additional 15% Annual Billing Discount Saved",
    resilienceNote:
      "Operational bonus: Zero Factory Stoppage (offline-autonomous zetik-edge + <500 ms HA), native GS1 Sunrise 2027, and ANSSI / CNSA 2.0 Post-Quantum signatures (Ed25519 + ML-DSA-65).",
    footer: "Generated 100% locally in your browser by Zetik Web Portal (pdf-lib, zero cloud).",
  },
  fr: {
    title: "Note de Synthese Budgetaire TCO & ROI 36 mois - Zetik",
    subtitle: "Simulation financiere 100 % locale dans le navigateur (0 octet transmis)",
    dateLabel: "Date de reference",
    section1: "1. Parametres de deploiement industriel",
    sites: "Sites industriels",
    printers: "Nombre total d'imprimantes thermiques",
    windowsSql: "Infrastructure Windows Server / SQL dediee",
    part11: "Validation Qualite FDA 21 CFR Part 11 / Annexe 11",
    tier: "Edition Zetik retenue",
    billing: "Mode de facturation",
    billingAnnual: `Engagement annuel (remise -${ZETIK_ANNUAL_DISCOUNT_PERCENT} % appliquee)`,
    billingMonthly: "Facturation mensuelle standard (tarif public)",
    yes: "Oui",
    no: "Non",
    section2: "2. Hypotheses concurrentes (editables)",
    perPrinter: "Licence annuelle par imprimante (Loftware / BarTender)",
    escalation: "Hausse tarifaire annuelle composee",
    winSqlPerSite: "Licences Windows Server + CAL + SQL par site (36 mois)",
    itMaintPerSite: "Maintenance IT Windows / Spooler par site (par an)",
    part11PerSite: "Gouvernance Qualite 21 CFR Part 11 par site (par an)",
    section3: "3. Comparatif detaille TCO 36 mois (EUR HT)",
    colItem: "Poste de cout (36 mois)",
    colLegacy: "Suite historique",
    colZetik: "Zetik",
    rowSoftware: "Souscription logicielle & Gouvernance (A1 / A2 / A3)",
    rowWinSql: "Infrastructure Windows Server + CAL + SQL",
    rowItMaint: "Maintenance IT & mises a jour Windows / Spooler",
    rowSeasonal: "Ajout d'imprimantes saisonnieres (illimite chez Zetik)",
    rowSeasonalLegacy: "Avenant + refacturation",
    rowSeasonalZetik: "0 EUR (Illimite)",
    rowTotal: "TOTAL TCO 36 MOIS (HT)",
    section4: "4. Synthese ROI & Souverainete industrielle",
    netSavings: "Economie nette sur 36 mois",
    annualAvg: "Economie annuelle moyenne",
    discountSaved: "Economie complementaire remise annuelle 15 %",
    resilienceNote:
      "Benefices operationnels : Zero Arret Usine (zetik-edge autonome hors-ligne + HA <500 ms), conformite GS1 Sunrise 2027 native et signatures Post-Quantiques ANSSI / CNSA 2.0.",
    footer: "Genere 100 % localement dans votre navigateur par Zetik Web Portal (pdf-lib, zero cloud).",
  },
} as const;

/**
 * Generates a localized EN/FR 36-Month TCO/ROI Budget Executive Summary PDF
 * 100% client-side via lazy-loaded `pdf-lib` with zero network requests.
 */
export async function generateTcoBudgetPdf(
  result: TcoSimulationResult,
  locale: Locale = "en",
): Promise<Uint8Array> {
  const { PDFDocument, StandardFonts, rgb } = await import("pdf-lib");
  const copy = PDF_COPY[locale];
  const fmt = (cents: number) => formatEuroCents(cents, locale, { asciiCurrency: true });
  const pct = (val: number) => (locale === "fr" ? `${val} %` : `${val}%`);

  const pdfDoc = await PDFDocument.create();
  pdfDoc.setTitle(toWinAnsiSafe(copy.title));
  pdfDoc.setSubject(
    toWinAnsiSafe(
      `36-Month TCO Simulation (${result.input.sites} sites, ${result.input.printers} printers) - ${result.referenceDate}`,
    ),
  );
  pdfDoc.setProducer("Zetik Web Portal (client-side pdf-lib)");
  pdfDoc.setCreator("Zetik 36-Month TCO/ROI Simulator");

  const fontRegular = await pdfDoc.embedFont(StandardFonts.Helvetica);
  const fontBold = await pdfDoc.embedFont(StandardFonts.HelveticaBold);
  const fontMono = await pdfDoc.embedFont(StandardFonts.Courier);

  // A4 portrait: 595.28 x 841.89 pt
  const page = pdfDoc.addPage([595.28, 841.89]);
  const margin = 42;
  const pageWidth = 595.28;
  let y = 800;

  const drawText = (
    text: string,
    opts: {
      size?: number;
      bold?: boolean;
      mono?: boolean;
      color?: ReturnType<typeof rgb>;
      x?: number;
      step?: number;
    } = {},
  ) => {
    const size = opts.size ?? 9.5;
    const font = opts.mono ? fontMono : opts.bold ? fontBold : fontRegular;
    page.drawText(truncateLine(text, 94), {
      x: opts.x ?? margin,
      y,
      size,
      font,
      color: opts.color ?? rgb(0.11, 0.13, 0.16),
    });
    y -= opts.step ?? size + 5.5;
  };

  const drawDivider = () => {
    page.drawLine({
      start: { x: margin, y: y + 4 },
      end: { x: pageWidth - margin, y: y + 4 },
      thickness: 0.75,
      color: rgb(0.84, 0.86, 0.9),
    });
    y -= 10;
  };

  // Header
  drawText(copy.title, { size: 15, bold: true, color: rgb(0.05, 0.07, 0.1), step: 20 });
  drawText(copy.subtitle, { size: 9, color: rgb(0.02, 0.47, 0.34), step: 14 });
  drawText(`${copy.dateLabel}: ${result.referenceDate}`, {
    size: 9,
    mono: true,
    color: rgb(0.35, 0.38, 0.44),
    step: 16,
  });
  drawDivider();

  // Section 1: Deployment Inputs
  drawText(copy.section1, { size: 11, bold: true, step: 16 });
  drawText(`- ${copy.sites}: ${result.input.sites}`, { size: 9.5 });
  drawText(`- ${copy.printers}: ${result.input.printers}`, { size: 9.5 });
  drawText(`- ${copy.windowsSql}: ${result.input.hasDedicatedWindowsSql ? copy.yes : copy.no}`, {
    size: 9.5,
  });
  drawText(`- ${copy.part11}: ${result.input.requiresPart11 ? copy.yes : copy.no}`, {
    size: 9.5,
  });
  drawText(`- ${copy.tier}: ${TIER_LABELS[locale][result.selectedTier]}`, {
    size: 9.5,
    bold: true,
  });
  drawText(
    `- ${copy.billing}: ${result.input.annualBillingDiscount ? copy.billingAnnual : copy.billingMonthly}`,
    { size: 9.5, step: 18 },
  );
  drawDivider();

  // Section 2: Editable Competitor Assumptions
  drawText(copy.section2, { size: 11, bold: true, step: 16 });
  drawText(`- ${copy.perPrinter}: ${fmt(result.assumptions.perPrinterAnnualLicenseCents)}`, {
    size: 9,
    mono: true,
  });
  drawText(`- ${copy.escalation}: ${pct(result.assumptions.annualEscalationPercent)}`, {
    size: 9,
    mono: true,
  });
  drawText(`- ${copy.winSqlPerSite}: ${fmt(result.assumptions.windowsSqlInfraPerSite36mCents)}`, {
    size: 9,
    mono: true,
  });
  drawText(
    `- ${copy.itMaintPerSite}: ${fmt(result.assumptions.annualItMaintenancePerSiteCents)}`,
    { size: 9, mono: true },
  );
  drawText(
    `- ${copy.part11PerSite}: ${fmt(result.assumptions.part11GovernanceAnnualPerSiteCents)}`,
    { size: 9, mono: true, step: 18 },
  );
  drawDivider();

  // Section 3: 36-Month Cost Comparison Table
  drawText(copy.section3, { size: 11, bold: true, step: 18 });
  const colLegacyX = 335;
  const colZetikX = 455;

  const drawRow = (
    label: string,
    legacyVal: string,
    zetikVal: string,
    opts: { bold?: boolean; highlight?: boolean; subline?: string } = {},
  ) => {
    const font = opts.bold ? fontBold : fontRegular;
    const monoFont = opts.bold ? fontBold : fontMono;
    const color = opts.highlight ? rgb(0.02, 0.47, 0.34) : rgb(0.11, 0.13, 0.16);
    page.drawText(truncateLine(label, 48), {
      x: margin,
      y,
      size: opts.bold ? 9.5 : 9,
      font,
      color: rgb(0.11, 0.13, 0.16),
    });
    page.drawText(truncateLine(legacyVal, 20), {
      x: colLegacyX,
      y,
      size: opts.bold ? 9.5 : 8.5,
      font: monoFont,
      color: rgb(0.25, 0.28, 0.33),
    });
    page.drawText(truncateLine(zetikVal, 20), {
      x: colZetikX,
      y,
      size: opts.bold ? 9.5 : 8.5,
      font: monoFont,
      color,
    });
    y -= 15;
    if (opts.subline) {
      page.drawText(truncateLine(opts.subline, 86), {
        x: margin + 8,
        y,
        size: 8,
        font: fontMono,
        color: rgb(0.42, 0.45, 0.5),
      });
      y -= 13;
    }
  };

  drawRow(copy.colItem, copy.colLegacy, copy.colZetik, { bold: true });
  const [y1, y2, y3] = result.competitorSoftwareYearlyCents;
  drawRow(
    copy.rowSoftware,
    fmt(result.competitorSoftware36mCents),
    fmt(result.zetikTotal36mCents),
    {
      subline: `Legacy Y1: ${fmt(y1)} | Y2: ${fmt(y2)} | Y3: ${fmt(y3)}`,
    },
  );
  drawRow(copy.rowWinSql, fmt(result.competitorWindowsSql36mCents), fmt(0));
  drawRow(copy.rowItMaint, fmt(result.competitorItMaintenance36mCents), fmt(0));
  drawRow(copy.rowSeasonal, copy.rowSeasonalLegacy, copy.rowSeasonalZetik);
  y -= 4;
  drawRow(
    copy.rowTotal,
    fmt(result.competitorTotal36mCents),
    fmt(result.zetikTotal36mCents),
    { bold: true, highlight: true },
  );
  y -= 10;
  drawDivider();

  // Section 4: Executive ROI & Net Savings
  drawText(copy.section4, { size: 11, bold: true, step: 18 });
  const savingsColor =
    result.netSavings36mCents >= 0 ? rgb(0.02, 0.47, 0.34) : rgb(0.75, 0.12, 0.12);
  drawText(
    `${copy.netSavings}: ${fmt(result.netSavings36mCents)} (${formatPercentBps(result.savingsPercentBps, locale)})`,
    { size: 12, bold: true, color: savingsColor, step: 18 },
  );
  drawText(`${copy.annualAvg}: ${fmt(result.annualAverageSavingsCents)}`, {
    size: 9.5,
    mono: true,
  });
  if (result.input.annualBillingDiscount) {
    drawText(
      `${copy.discountSaved}: ${fmt(result.zetikAnnualDiscountSavings36mCents)}`,
      { size: 9, mono: true, color: rgb(0.02, 0.47, 0.34) },
    );
  }
  y -= 6;

  // Wrap resilience note cleanly across 2 lines
  const words = toWinAnsiSafe(copy.resilienceNote).split(" ");
  let line = "";
  for (const word of words) {
    if (line.length + word.length + 1 > 92) {
      drawText(line, { size: 8.5, color: rgb(0.32, 0.35, 0.4), step: 12.5 });
      line = word;
    } else {
      line = line ? `${line} ${word}` : word;
    }
  }
  if (line) {
    drawText(line, { size: 8.5, color: rgb(0.32, 0.35, 0.4), step: 12.5 });
  }

  // Footer
  page.drawText(toWinAnsiSafe(copy.footer), {
    x: margin,
    y: 28,
    size: 8,
    font: fontRegular,
    color: rgb(0.45, 0.48, 0.54),
  });

  return pdfDoc.save();
}
