import { useEffect, useState } from "react";
import { FourEyesComparator, type ComplianceChange } from "@zetik/compliance-ui";
import { createWorkerWasmClient, type WasmClient } from "@zetik/wasm-client";

export interface FourEyesComparatorMountProps {
  /** Factory for the Wasm client this review owns. Must be referentially stable. */
  createClient?: () => WasmClient;
  beforeDocJson: string;
  afterDocJson: string;
  /** Placeholder ERP record rendered into both revisions. */
  dataJson: string;
  changes?: readonly ComplianceChange[];
  referenceDate: string;
}

/**
 * Lazily loaded boundary that pulls `@zetik/compliance-ui` and the
 * `@zetik/wasm-client` worker into the Hub console only when a reviewer opens
 * a Four-Eyes review, so the base console bundle stays free of the Wasm engine.
 */
export default function FourEyesComparatorMount({
  createClient = createWorkerWasmClient,
  beforeDocJson,
  afterDocJson,
  dataJson,
  changes,
  referenceDate,
}: FourEyesComparatorMountProps) {
  const [client, setClient] = useState<WasmClient | null>(null);
  useEffect(() => {
    const created = createClient();
    setClient(created);
    return () => {
      created.dispose();
      setClient(null);
    };
  }, [createClient]);

  if (!client) {
    return null;
  }
  return (
    <FourEyesComparator
      client={client}
      beforeDocJson={beforeDocJson}
      afterDocJson={afterDocJson}
      dataJson={dataJson}
      referenceDate={referenceDate}
      holidayCountry="FR"
      {...(changes ? { changes } : {})}
    />
  );
}
