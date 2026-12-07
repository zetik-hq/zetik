import type { WasmClient } from "@zetik/wasm-client";
import { RightInspectorPanel } from "./right-inspector/RightInspectorPanel.js";

export interface RightInspectorSlotProps {
  client?: WasmClient;
}

/** Right inspector slot hosting geometry, EU INCO floor, DLC formula wizard, and SKU stepping. */
export function RightInspectorSlot({ client }: RightInspectorSlotProps) {
  return <RightInspectorPanel {...(client !== undefined ? { client } : {})} />;
}
