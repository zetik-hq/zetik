import { inflateSync } from "node:zlib";
import { PDFDocument, PDFRawStream, StandardFonts, type PDFPage } from "pdf-lib";

export interface DrawnText {
  page: number;
  x: number;
  y: number;
  right: number;
  text: string;
}

function pageContent(page: PDFPage): string {
  const contents = page.node.normalizedEntries().Contents;
  let out = "";
  for (let i = 0; contents && i < contents.size(); i += 1) {
    const stream = page.node.context.lookup(contents.get(i));
    if (stream instanceof PDFRawStream) {
      out += inflateSync(stream.getContents()).toString("latin1");
    }
  }
  return out;
}

/** Reads every text run of a generated PDF with its position and measured right edge. */
export async function readDrawnTexts(bytes: Uint8Array): Promise<DrawnText[]> {
  const doc = await PDFDocument.load(bytes);
  const fonts = {
    "Helvetica-Bold": await doc.embedFont(StandardFonts.HelveticaBold),
    Helvetica: await doc.embedFont(StandardFonts.Helvetica),
    Courier: await doc.embedFont(StandardFonts.Courier),
  };
  const runs: DrawnText[] = [];
  doc.getPages().forEach((page, index) => {
    const pattern =
      /\/(Helvetica-Bold|Helvetica|Courier)-\d+ ([\d.]+) Tf[\s\S]*?1 0 0 1 ([\d.]+) ([\d.]+) Tm\s*<([0-9A-Fa-f]+)>\s*Tj/g;
    for (const [, font, size, x, y, hex] of pageContent(page).matchAll(pattern)) {
      const text = Buffer.from(hex ?? "", "hex").toString("latin1");
      const width = fonts[font as keyof typeof fonts].widthOfTextAtSize(text, Number(size));
      runs.push({
        page: index + 1,
        x: Number(x),
        y: Number(y),
        right: Number(x) + width,
        text,
      });
    }
  });
  return runs;
}

/** Joins text on single spaces, so that a comparison ignores how lines wrap. */
export function flatten(text: string): string {
  return text.replace(/[\s\u00a0]+/g, " ");
}
