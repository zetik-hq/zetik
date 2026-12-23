import type { Locale } from "@zetik/ui";
import { toWinAnsiSafe, truncateLine, wrapText } from "../shared/pdf-utils.js";
import type { ReadinessAuditResult } from "./audit-engine.js";
import { CHECKER_DICTIONARY } from "./i18n.js";
import { encodeRgbaToPng } from "./rgba-to-png.js";

const PDF_LABELS = {
  en: {
    title: "Zetik GS1 & Sunrise 2027 Readiness Audit Report",
    subtitle: "100% Client-Side Local Verification (0 bytes transmitted over network)",
    section1: "1. GS1 Application Identifier Syntax, Modulo-10 & FNC1 (0x1D)",
    section2: "2. Multi-DPI Thermal Dot-Snapping & Quiet Zone Audit (203 / 300 / 600 DPI)",
    section3: "3. GS1 Sunrise 2027 Conversion (DataMatrix & Digital Link QR)",
    section4: "4. Regulatory Pre-Checks (EU Battery DPP Feb 2027 & EU INCO 1169/2011)",
    inputFormat: "Detected input format:",
    imageSymbol: "Barcode read in the image:",
    statusPass: "PASS",
    statusFail: "FAIL",
    noGs1: "No GS1 element string detected in input.",
    digitalLink: "Digital Link URI:",
    canonicalRaw: "Canonical GS1 with FNC1:",
    batteryLabel: "EU Battery Digital Product Passport (Feb 2027):",
    incoLabel: "EU INCO 1169/2011 (14 Allergens & 1.2 mm Floor):",
    incoNotPresent: "No INCO text layer in starter label (add in Zetik Studio).",
    footer: "Generated 100% locally in your browser by Zetik Community (zetik-wasm + pdf-lib).",
  },
  fr: {
    title: "Rapport d'audit GS1 & Sunrise 2027 — Zetik",
    subtitle: "Vérification 100 % locale dans le navigateur (0 octet transmis sur le réseau)",
    section1: "1. Syntaxe GS1, clé Modulo-10 et séparateur FNC1 (0x1D)",
    section2: "2. Quantification thermique multi-DPI & Quiet Zone (203 / 300 / 600 DPI)",
    section3: "3. Conversion GS1 Sunrise 2027 (DataMatrix & QR Digital Link)",
    section4: "4. Pré-contrôles réglementaires (Passeport Batterie UE & INCO 1169/2011)",
    inputFormat: "Format d'entrée détecté :",
    imageSymbol: "Code-barres lu dans l'image :",
    statusPass: "CONFORME",
    statusFail: "NON CONFORME",
    noGs1: "Aucune chaîne GS1 détectée dans l'entrée.",
    digitalLink: "URI Digital Link :",
    canonicalRaw: "Chaîne GS1 canonique avec FNC1 :",
    batteryLabel: "Passeport Numérique Batterie UE (fév. 2027) :",
    incoLabel: "UE INCO 1169/2011 (14 allergènes & plancher 1,2 mm) :",
    incoNotPresent: "Aucune couche INCO dans cette étiquette (configurable dans Zetik Studio).",
    footer: "Généré 100 % localement dans votre navigateur par Zetik Community (zetik-wasm + pdf-lib).",
  },
} as const;

/**
 * Generates a downloadable client-side PDF audit report by lazy-loading `pdf-lib`
 * on demand (`import("pdf-lib")`), embedding local standard fonts and Wasm-rendered
 * thermal barcode/QR bitmaps with zero network requests.
 */
export async function generateAuditReportPdf(
  result: ReadinessAuditResult,
  locale: Locale = "en",
): Promise<Uint8Array> {
  const { PDFDocument, StandardFonts, rgb } = await import("pdf-lib");
  const copy = PDF_LABELS[locale];

  const pdfDoc = await PDFDocument.create();
  pdfDoc.setTitle(toWinAnsiSafe(copy.title));
  pdfDoc.setProducer("Zetik Web Portal (client-side zetik-wasm)");
  pdfDoc.setCreator("Zetik GS1 & Sunrise 2027 Readiness Checker");

  const fontRegular = await pdfDoc.embedFont(StandardFonts.Helvetica);
  const fontBold = await pdfDoc.embedFont(StandardFonts.HelveticaBold);
  const fontMono = await pdfDoc.embedFont(StandardFonts.Courier);

  // A4 portrait: 595.28 x 841.89 pt
  const page = pdfDoc.addPage([595.28, 841.89]);
  const margin = 40;
  let y = 800;

  const drawText = (
    text: string,
    opts: { size?: number; bold?: boolean; mono?: boolean; color?: ReturnType<typeof rgb>; x?: number } = {},
  ) => {
    const size = opts.size ?? 9.5;
    const font = opts.mono ? fontMono : opts.bold ? fontBold : fontRegular;
    page.drawText(truncateLine(text), {
      x: opts.x ?? margin,
      y,
      size,
      font,
      color: opts.color ?? rgb(0.11, 0.13, 0.16),
    });
    y -= size + 5;
  };

  // Header
  drawText(copy.title, { size: 15, bold: true, color: rgb(0.05, 0.07, 0.1) });
  drawText(copy.subtitle, { size: 9, color: rgb(0.02, 0.47, 0.34) });
  drawText(
    `${copy.inputFormat} ${result.parsed.kind.toUpperCase()}${
      result.parsed.sourceName ? ` (${result.parsed.sourceName})` : ""
    }`,
    { size: 9, mono: true, color: rgb(0.35, 0.38, 0.44) },
  );
  const drawWrapped = (texts: string[], color: ReturnType<typeof rgb>) => {
    const size = 8;
    for (const line of texts.flatMap((text) =>
      wrapText(text, fontRegular, size, page.getWidth() - 2 * margin),
    )) {
      page.drawText(line, { x: margin, y, size, font: fontRegular, color });
      y -= size + 3;
    }
  };

  const { imageSymbol } = result.parsed;
  if (imageSymbol) {
    const notes = [...imageSymbol.notes, "imageScopeNote" as const];
    const limits = [
      `${copy.imageSymbol} ${imageSymbol.label}`,
      ...notes.map((note) => CHECKER_DICTIONARY[locale][note]),
    ];
    drawWrapped(limits, rgb(0.35, 0.38, 0.44));
  }
  if (result.parsed.kind === "gtin") {
    drawWrapped([CHECKER_DICTIONARY[locale].typedGtinNote], rgb(0.35, 0.38, 0.44));
  }
  y -= 8;

  // Section 1: GS1 Syntax
  drawText(copy.section1, { size: 11, bold: true });
  if (result.gs1Report) {
    const syntaxOk = result.gs1Report.syntax_errors.length === 0;
    drawText(
      `Status: ${syntaxOk ? copy.statusPass : copy.statusFail} | Format: ${result.gs1Report.format} | AIs: ${result.gs1Report.elements.length} | FNC1 (0x1D): ${result.fnc1Status.fnc1Count}`,
      {
        size: 9,
        mono: true,
        color: syntaxOk ? rgb(0.02, 0.47, 0.34) : rgb(0.75, 0.12, 0.12),
      },
    );
    for (const el of result.gs1Report.elements.slice(0, 6)) {
      drawText(`  AI (${el.ai}): ${el.value}`, { size: 8.5, mono: true });
    }
    for (const err of result.gs1Report.syntax_errors.slice(0, 4)) {
      drawText(`  [ERROR] ${err.message}`, { size: 8.5, color: rgb(0.75, 0.12, 0.12) });
    }
  } else {
    drawText(copy.noGs1, { size: 9, color: rgb(0.4, 0.43, 0.48) });
  }
  y -= 8;

  // Section 2: Multi-DPI Thermal Audit
  drawText(copy.section2, { size: 11, bold: true });
  for (const snap of result.multiDpi) {
    const firstBarcode = snap.audit.barcodes[0];
    const detail = firstBarcode
      ? `module=${firstBarcode.module_dots} dots (${(firstBarcode.actual_module_nm / 1000).toFixed(1)} um), jitter=${(firstBarcode.jitter_nm / 1000).toFixed(1)} um, QZ=${firstBarcode.quiet_zone_valid ? "OK" : "FAIL"}`
      : snap.preview
        ? `${snap.preview.widthDots}x${snap.preview.heightDots} dots`
        : "render overflow";
    drawText(
      `  ${snap.dpi} DPI | Grade ${snap.audit.iso_grade} | pitch ${(snap.audit.dot_pitch_nm / 1000).toFixed(1)} um | ${detail}`,
      {
        size: 8.5,
        mono: true,
        color:
          snap.audit.iso_grade === "A"
            ? rgb(0.02, 0.47, 0.34)
            : snap.audit.iso_grade === "F"
              ? rgb(0.75, 0.12, 0.12)
              : rgb(0.7, 0.35, 0.05),
      },
    );
  }
  y -= 8;

  // Section 3: Sunrise 2027 Conversion + embedded Wasm thermal previews
  drawText(copy.section3, { size: 11, bold: true });
  const { readiness } = result.sunrise2027;
  if (readiness) {
    const strings = CHECKER_DICTIONARY[locale];
    const color = readiness.ready ? rgb(0.02, 0.47, 0.34) : rgb(0.7, 0.35, 0.05);
    drawText(readiness.ready ? strings.sunriseReady : strings.sunriseNotReady, { size: 9, color });
    if (!readiness.ready) {
      drawWrapped([strings.sunriseNotReadyHint, ...readiness.violations], color);
    }
  }
  if (result.sunrise2027.digitalLinkUri) {
    drawText(`${copy.digitalLink} ${result.sunrise2027.digitalLinkUri}`, {
      size: 8.5,
      mono: true,
    });
  }
  if (result.sunrise2027.canonicalRawWithFnc1) {
    drawText(`${copy.canonicalRaw} ${result.sunrise2027.canonicalRawWithFnc1}`, {
      size: 8.5,
      mono: true,
    });
  }

  // Embed Wasm-rendered thermal preview & Sunrise 2027 2D bitmaps
  const preview300 = result.multiDpi.find((s) => s.dpi === 300)?.preview ?? result.multiDpi[0]?.preview;
  const bitmapRowHeight = 105;
  if (y > margin + bitmapRowHeight + 130) {
    const drawY = y - bitmapRowHeight;
    let cursorX = margin;

    if (preview300) {
      const pngBytes = await encodeRgbaToPng(
        preview300.rgba,
        preview300.widthDots,
        preview300.heightDots,
        320,
      );
      const image = await pdfDoc.embedPng(pngBytes);
      const scale = Math.min(180 / image.width, 95 / image.height);
      const drawW = image.width * scale;
      const drawH = image.height * scale;
      page.drawRectangle({
        x: cursorX - 2,
        y: drawY + (95 - drawH) - 2,
        width: drawW + 4,
        height: drawH + 4,
        borderColor: rgb(0.8, 0.82, 0.86),
        borderWidth: 0.75,
      });
      page.drawImage(image, {
        x: cursorX,
        y: drawY + (95 - drawH),
        width: drawW,
        height: drawH,
      });
      cursorX += drawW + 20;
    }

    if (result.sunrise2027.dataMatrixPreview) {
      const dm = result.sunrise2027.dataMatrixPreview;
      const pngBytes = await encodeRgbaToPng(dm.rgba, dm.widthDots, dm.heightDots, 180);
      const image = await pdfDoc.embedPng(pngBytes);
      const size = 86;
      page.drawImage(image, { x: cursorX, y: drawY + 6, width: size, height: size });
      page.drawText("GS1 DataMatrix", {
        x: cursorX,
        y: drawY - 6,
        size: 7.5,
        font: fontMono,
        color: rgb(0.35, 0.38, 0.44),
      });
      cursorX += size + 20;
    }

    if (result.sunrise2027.digitalLinkQrPreview) {
      const qr = result.sunrise2027.digitalLinkQrPreview;
      const pngBytes = await encodeRgbaToPng(qr.rgba, qr.widthDots, qr.heightDots, 180);
      const image = await pdfDoc.embedPng(pngBytes);
      const size = 86;
      page.drawImage(image, { x: cursorX, y: drawY + 6, width: size, height: size });
      page.drawText("GS1 Digital Link QR", {
        x: cursorX,
        y: drawY - 6,
        size: 7.5,
        font: fontMono,
        color: rgb(0.35, 0.38, 0.44),
      });
    }

    y = drawY - 22;
  }

  // Section 4: Regulatory Pre-Checks
  drawText(copy.section4, { size: 11, bold: true });
  const batOk = result.regulatory.batteryPassport.compliant;
  drawText(
    `  ${copy.batteryLabel} ${batOk ? copy.statusPass : copy.statusFail}`,
    {
      size: 9,
      bold: true,
      color: batOk ? rgb(0.02, 0.47, 0.34) : rgb(0.75, 0.12, 0.12),
    },
  );
  for (const v of result.regulatory.batteryPassport.violations.slice(0, 3)) {
    drawText(`    - ${v}`, { size: 8.5, color: rgb(0.75, 0.12, 0.12) });
  }

  const inco = result.regulatory.inco1169;
  if (inco.hasIncoLayers) {
    drawText(
      `  ${copy.incoLabel} ${inco.compliant ? copy.statusPass : copy.statusFail}`,
      {
        size: 9,
        bold: true,
        color: inco.compliant ? rgb(0.02, 0.47, 0.34) : rgb(0.75, 0.12, 0.12),
      },
    );
    for (const v of inco.violations.slice(0, 3)) {
      drawText(`    - ${v}`, { size: 8.5, color: rgb(0.75, 0.12, 0.12) });
    }
  } else {
    drawText(`  ${copy.incoLabel} ${copy.incoNotPresent}`, {
      size: 8.5,
      color: rgb(0.35, 0.38, 0.44),
    });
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
