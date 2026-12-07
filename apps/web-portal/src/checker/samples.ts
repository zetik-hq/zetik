import { SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";

export interface CheckerSamplePreset {
  id: string;
  label: string;
  fileName?: string;
  content: string;
}

export const DEFAULT_CHECKER_INPUT = "(01)03456789012340(10)LOT2026A(21)SN20270001";

export const CHECKER_SAMPLE_PRESETS: readonly CheckerSamplePreset[] = [
  {
    id: "hri",
    label: "GS1 HRI",
    content: DEFAULT_CHECKER_INPUT,
  },
  {
    id: "raw_gs1",
    label: "Raw GS1 + <GS>",
    content: "010345678901234010LOT2026A<GS>17271231",
  },
  {
    id: "digital_link",
    label: "Digital Link URI",
    content: "https://id.gs1.org/01/03456789012340/10/LOT2026A/21/SN20270001",
  },
  {
    id: "zetik_ir",
    label: "Zetik IR .json",
    fileName: "sample-inco.zetik.json",
    content: JSON.stringify(SAMPLE_LABEL_DOCUMENT, null, 2),
  },
  {
    id: "zpl",
    label: "Legacy .zpl",
    fileName: "bartender-export.zpl",
    content: [
      "^XA",
      "^PW812",
      "^LL480",
      "^FO40,40^A0N,30,30^FDBarTender Export^FS",
      "^FO40,120^BY3^BCN,120,Y,N,N^FH\\^FD>;>8010345678901234010LOT2026A\\1d21SN20270001^FS",
      "^XZ",
    ].join("\n"),
  },
  {
    id: "tspl",
    label: "Legacy .tspl",
    fileName: "warehouse.tspl",
    content: [
      "SIZE 100 mm, 60 mm",
      "GAP 3 mm, 0 mm",
      "CLS",
      'BARCODE 40,120,"128",100,1,0,3,3,"(01)03456789012340(10)LOT2026A"',
      "PRINT 1,1",
    ].join("\n"),
  },
];
