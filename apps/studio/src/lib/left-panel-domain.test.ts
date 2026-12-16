import { describe, expect, it } from "vitest";
import { SAMPLE_LABEL_DATA, SAMPLE_LABEL_DOCUMENT } from "@zetik/wasm-client";
import { createFakeWasmClient } from "@zetik/wasm-client/testing";
import {
  DOMAIN_COMPONENTS,
  buildDomainComponentInsertion,
} from "./domain-components.js";
import {
  DEFAULT_MASTER_FRAGMENTS,
  buildCanonicalFragmentPayload,
  computeFragmentCommitId,
  createMasterFragment,
  insertFragmentIntoDocument,
} from "./master-fragments.js";
import {
  bindVariableToLayer,
  removeErpVariable,
  upsertErpVariable,
} from "./erp-variables.js";

describe("domain-components, master-fragments & erp-variables", () => {
  it("builds valid integer-micrometer Zetik IR layers for every domain component", () => {
    const ids = DOMAIN_COMPONENTS.map((c) => c.id);
    expect(ids).toEqual(
      expect.arrayContaining([
        "gs1_datamatrix",
        "pallet_gs1_128",
        "itf14",
        "qr_digital_link",
        "inco_ingredients",
        "rich_text",
        "ghs_pictogram",
        "shape_box",
        "line",
        "rfid_zone",
      ]),
    );

    for (const def of DOMAIN_COMPONENTS) {
      const result = buildDomainComponentInsertion(
        def.id,
        SAMPLE_LABEL_DOCUMENT,
        SAMPLE_LABEL_DATA,
        { x_um: 12_345, y_um: 14_678 },
      );

      expect(result.layer.layer_id.length).toBeGreaterThan(0);
      if (result.layer.type === "line") {
        expect(Number.isInteger(result.layer.x1_um)).toBe(true);
        expect(Number.isInteger(result.layer.y1_um)).toBe(true);
        expect(Number.isInteger(result.layer.x2_um)).toBe(true);
        expect(Number.isInteger(result.layer.y2_um)).toBe(true);
      } else {
        expect(Number.isInteger(result.layer.x_um)).toBe(true);
        expect(Number.isInteger(result.layer.y_um)).toBe(true);
        expect(Number.isInteger(result.layer.width_um)).toBe(true);
        expect(Number.isInteger(result.layer.height_um)).toBe(true);
        expect(result.layer.width_um).toBeGreaterThan(0);
        expect(result.layer.height_um).toBeGreaterThan(0);
      }

      if (def.id === "inco_ingredients") {
        expect(result.layer.type).toBe("rich_text");
        if (result.layer.type === "rich_text") {
          expect(result.layer.font_size_um).toBeGreaterThanOrEqual(1_200);
          expect(result.layer.auto_shrink_min_um).toBeGreaterThanOrEqual(1_200);
          expect(result.layer.inco_formatter).toBeDefined();
        }
      }

      if (def.id === "rfid_zone") {
        expect(result.nextDocument.rfid).toBeDefined();
        expect(result.nextDocument.rfid?.scheme).toBe("sgtin_96");
      }
    }
  });

  it("inserts an RFID zone whose default SGTIN-96 config resolves to a valid EPC", async () => {
    const client = createFakeWasmClient();
    const onSample = buildDomainComponentInsertion("rfid_zone", SAMPLE_LABEL_DOCUMENT, SAMPLE_LABEL_DATA);
    const sampleOutcome = await client.previewRfidEpc(
      JSON.stringify(onSample.nextDocument),
      JSON.stringify(onSample.nextSampleData),
    );
    expect(sampleOutcome.status).toBe("ok");

    const blank = { ...structuredClone(SAMPLE_LABEL_DOCUMENT), variables: {} };
    const onBlank = buildDomainComponentInsertion("rfid_zone", blank, {});
    const blankOutcome = await client.previewRfidEpc(
      JSON.stringify(onBlank.nextDocument),
      JSON.stringify(onBlank.nextSampleData),
    );
    expect(blankOutcome).toMatchObject({
      status: "ok",
      scheme: "sgtin_96",
      pure_identity_uri: "urn:epc:id:sgtin:3760123.145020.1001",
    });
  });

  it("authors, locks, and inserts Master Fragments preserving real SHA-512 FragmentInclusion and prefixed relative layers", async () => {
    expect(DEFAULT_MASTER_FRAGMENTS.length).toBeGreaterThanOrEqual(3);

    // NIST FIPS 180-4 SHA-512("abc") independent reference vector
    expect(await computeFragmentCommitId("abc")).toBe(
      "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
    );

    // Every built-in Master Fragment carries the exact SHA-512 digest of its canonical payload.
    for (const builtin of DEFAULT_MASTER_FRAGMENTS) {
      const expectedDigest = await computeFragmentCommitId(buildCanonicalFragmentPayload(builtin));
      expect(builtin.commitId).toBe(expectedDigest);
    }

    const custom = await createMasterFragment({
      name: "EU Importer Block",
      alias: "eu_importer",
      widthMm: 45,
      heightMm: 14,
      text: "ZETIK SAS - 69007 LYON FR",
      locked: true,
    });

    expect(custom.locked).toBe(true);
    expect(custom.commitId).toMatch(/^[0-9a-f]{128}$/);
    expect(custom.commitId).toBe(
      await computeFragmentCommitId(buildCanonicalFragmentPayload(custom)),
    );
    expect(custom.width_um).toBe(45_000);
    expect(custom.height_um).toBe(14_000);

    const inserted = insertFragmentIntoDocument(SAMPLE_LABEL_DOCUMENT, custom, {
      x_um: 10_000,
      y_um: 20_000,
    });

    expect(inserted.inclusion.fragment).toBe(`${custom.id}@${custom.commitId}`);
    expect(inserted.inclusion.alias).toBe("eu_importer");
    expect(inserted.inclusion.x_um).toBe(10_000);
    expect(inserted.inclusion.y_um).toBe(20_000);
    expect(inserted.nextDocument.fragments).toContainEqual(inserted.inclusion);

    const insertedLayers = inserted.nextDocument.layers.filter((l) =>
      l.layer_id.startsWith("eu_importer/"),
    );
    expect(insertedLayers.length).toBe(custom.layers.length);
    for (const layer of insertedLayers) {
      if (layer.type !== "line") {
        expect(layer.x_um).toBeGreaterThanOrEqual(10_000);
        expect(layer.y_um).toBeGreaterThanOrEqual(20_000);
      }
    }
  });

  it("upserts, removes, and binds typed ERP variables without leaking unknown fields into LabelDocument", () => {
    const upserted = upsertErpVariable(SAMPLE_LABEL_DOCUMENT, SAMPLE_LABEL_DATA, {
      name: "net_weight_g",
      spec: { type: "int", min: 50, max: 25000 },
      sampleValue: "450",
    });

    expect(upserted.nextDocument.variables?.net_weight_g).toEqual({
      type: "int",
      min: 50,
      max: 25000,
    });
    expect(upserted.nextSampleData.net_weight_g).toBe(450);

    // Ensure no UI-only field (like `required`) was injected into VariableSpec.
    expect("required" in (upserted.nextDocument.variables?.net_weight_g ?? {})).toBe(false);

    const textLayer = upserted.nextDocument.layers.find((l) => l.layer_id === "inco_text");
    expect(textLayer).toBeDefined();
    if (textLayer) {
      const bound = bindVariableToLayer(textLayer, "net_weight_g", {
        type: "int",
        min: 50,
        max: 25000,
      });
      expect(bound.type === "rich_text" && bound.text_expr).toBe("net_weight_g");
    }

    const removed = removeErpVariable(
      upserted.nextDocument,
      upserted.nextSampleData,
      "net_weight_g",
    );
    expect(removed.nextDocument.variables?.net_weight_g).toBeUndefined();
    expect(removed.nextSampleData.net_weight_g).toBeUndefined();
  });
});
