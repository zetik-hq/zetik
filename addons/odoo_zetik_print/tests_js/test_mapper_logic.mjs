// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import test from "node:test";
import assert from "node:assert/strict";

import {
    appendPathSegment,
    buildPreviewRpcPayload,
    classifyDiagnostics,
    createDebouncer,
    formatRoutingLevelBadge,
    mergeSchemaWithMappings,
    parseFieldPath,
    popPathSegment,
    rpcErrorText,
    serializeFieldPath,
} from "../static/src/core/mapper_logic.js";

test("rpcErrorText shows the reason of Odoo, which is in the data of the error", () => {
    const refused = Object.assign(new Error("Odoo Server Error"), {
        data: { message: "Field `zipp` does not exist on model `res.partner` (path `partner_id.zipp`)" },
    });
    assert.equal(rpcErrorText(refused), refused.data.message);
    assert.equal(rpcErrorText(new Error("Connection lost")), "Connection lost");
    assert.equal(rpcErrorText("aborted"), "aborted");
});

test("serializeFieldPath and parseFieldPath validate and roundtrip safe dotted paths", () => {
    assert.equal(serializeFieldPath(["partner_id", "country_id", "code"]), "partner_id.country_id.code");
    assert.deepEqual(parseFieldPath("partner_id.country_id.code"), ["partner_id", "country_id", "code"]);
    assert.deepEqual(parseFieldPath(""), []);
    assert.equal(appendPathSegment("partner_id", "name"), "partner_id.name");
    assert.equal(appendPathSegment("", "partner_id"), "partner_id");
    assert.equal(popPathSegment("partner_id.country_id.code"), "partner_id.country_id");
    assert.equal(popPathSegment("partner_id"), "");

    assert.throws(() => serializeFieldPath(["partner_id", "__class__"]), /Illegal field path segment/);
    assert.throws(() => appendPathSegment("partner_id", "Bad-Name"), /Illegal field path segment/);
});

test("mergeSchemaWithMappings aligns template schema variables with saved mappings", () => {
    const schema = [
        { name: "sscc", type: "string", required: true, gs1_hint: { ai: "00", label: "AI (00) SSCC-18" } },
        { name: "expiry_date", type: "date", required: false, gs1_hint: { ai: "17", label: "AI (17) Expiration Date (YYMMDD)" } },
    ];
    const existing = [
        { variable_name: "sscc", field_path: "name", formatter: "none", prefix: "", suffix: "", static_fallback: "" },
        { variable_name: "custom_note", field_path: "note", formatter: "strip", prefix: "", suffix: "", static_fallback: "N/A" },
    ];

    const merged = mergeSchemaWithMappings(schema, existing);
    assert.equal(merged.length, 3);
    assert.equal(merged[0].variable_name, "sscc");
    assert.equal(merged[0].field_path, "name");
    assert.equal(merged[0].required, true);
    assert.equal(merged[0].gs1_hint.ai, "00");

    assert.equal(merged[1].variable_name, "expiry_date");
    assert.equal(merged[1].field_path, "");
    assert.equal(merged[1].formatter, "date_yymmdd");

    assert.equal(merged[2].variable_name, "custom_note");
    assert.equal(merged[2].fromSchema, false);
});

test("buildPreviewRpcPayload normalizes dpi, lineIndex, and mapping overrides", () => {
    const payload = buildPreviewRpcPayload({
        recordId: 42,
        dpi: 300,
        lineIndex: -5,
        granularity: "per_line",
        lineField: "move_line_ids",
        qtyField: "quantity",
        rows: [
            { variable_name: "sku", field_path: "product_id.default_code", formatter: "upper", prefix: "", suffix: "", static_fallback: "" },
            { variable_name: "   ", field_path: "ignored" },
        ],
    });

    assert.equal(payload.record_id, 42);
    assert.equal(payload.dpi, 300);
    assert.equal(payload.line_index, 0);
    assert.equal(payload.granularity_override, "per_line");
    assert.equal(payload.line_field_override, "move_line_ids");
    assert.equal(payload.mapping_overrides.length, 1);
    assert.equal(payload.mapping_overrides[0].variable_name, "sku");

    const fallbackDpi = buildPreviewRpcPayload({ recordId: 1, dpi: 999, rows: [] });
    assert.equal(fallbackDpi.dpi, 203);
});

test("formatRoutingLevelBadge maps cascade levels to clear labels and badge classes", () => {
    const op = formatRoutingLevelBadge({
        pool_id: "pool-1",
        name: "Dock 1",
        level: "operator",
        health_status: "ready",
    });
    assert.equal(op.levelLabel, "Level 1: Operator");
    assert.equal(op.badgeClass, "text-bg-success");

    const fallback = formatRoutingLevelBadge({
        pool_id: "pool-4",
        name: "Default",
        level: "rule_default",
        health_status: "degraded",
    });
    assert.equal(fallback.levelLabel, "Level 4: Rule Default");
    assert.equal(fallback.badgeClass, "text-bg-warning");

    const err = formatRoutingLevelBadge({ error: "No pool configured" });
    assert.equal(err.badgeClass, "text-bg-danger");
    assert.equal(err.error, "No pool configured");
});

test("classifyDiagnostics orders errors before warnings and preserves GS1/INCO categories", () => {
    const classified = classifyDiagnostics([
        { category: "INCO", severity: "warning", code: "ALLERGEN_BOLD", message: "Highlight allergens" },
        { category: "GS1", severity: "error", code: "SSCC_CHECK_DIGIT", message: "Invalid Mod-10 check digit" },
    ]);
    assert.equal(classified.errorCount, 1);
    assert.equal(classified.warningCount, 1);
    assert.equal(classified.items[0].code, "SSCC_CHECK_DIGIT");
    assert.equal(classified.items[0].alertClass, "alert-danger");
    assert.equal(classified.items[1].alertClass, "alert-warning");
});

test("createDebouncer coalesces rapid preview calls and supports cancel", async () => {
    let calls = [];
    const debounced = createDebouncer((val) => {
        calls.push(val);
    }, 25);

    debounced("first");
    debounced("second");
    debounced("third");

    await new Promise((r) => setTimeout(r, 60));
    assert.deepEqual(calls, ["third"]);

    debounced("cancelled");
    debounced.cancel();
    await new Promise((r) => setTimeout(r, 50));
    assert.deepEqual(calls, ["third"]);
});
