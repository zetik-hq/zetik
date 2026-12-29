// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import test from "node:test";
import assert from "node:assert/strict";

import {
    applyLanOutcome,
    buildWeighAndLabelRpcPayload,
    formatMgAsKg,
    formatShopFloorFeedback,
} from "../static/src/core/weigh_and_label_logic.js";

test("formatMgAsKg converts integer milligrams to exact 3-decimal kg string without float drift", () => {
    assert.equal(formatMgAsKg(1250000), "1.250");
    assert.equal(formatMgAsKg(300000), "0.300");
    assert.equal(formatMgAsKg(500), "0.001");
    assert.equal(formatMgAsKg(0), "0.000");
    assert.equal(formatMgAsKg(1250500), "1.251");
});

test("buildWeighAndLabelRpcPayload normalizes optional manual weight and flags", () => {
    const payload = buildWeighAndLabelRpcPayload({
        manualWeight: " 1.450 ",
        lotName: " LOT-42 ",
        allergens: "gluten, milk",
        shelfLifeDays: 14,
        useTheoretical: false,
    });
    assert.deepEqual(payload, {
        manual_weight: "1.450",
        weight_uom: "kg",
        lot_name: "LOT-42",
        allergens: "gluten, milk",
        shelf_life_days: 14,
        use_theoretical: false,
    });

    const empty = buildWeighAndLabelRpcPayload({});
    assert.deepEqual(empty, {
        manual_weight: null,
        // Without a typed weight, the server may use the work order's own, which is not in kilograms.
        weight_uom: null,
        lot_name: null,
        allergens: null,
        shelf_life_days: null,
        use_theoretical: false,
    });
});

test("applyLanOutcome shows what Zetik Edge answered to the browser", () => {
    const relayFailure = { ok: false, error: "Cloud relay 502", retry_job_id: 91, pool_name: "Line 2 Printer" };

    const printed = formatShopFloorFeedback(applyLanOutcome(relayFailure, { ok: true }));
    assert.equal(printed.severity, "success");

    const instruction = "Check whether a label came out, then print again from the document.";
    const replayed = { ok: false, rpcResult: { status: "failed" }, error: instruction };
    const failed = formatShopFloorFeedback(applyLanOutcome(relayFailure, replayed));
    assert.equal(failed.severity, "danger");
    assert.equal(failed.message, instruction);
    assert.equal(failed.retryJobId, 91);

    // Without an answer of Zetik Edge, the error of the relay stays.
    const timedOut = { ok: false, error: "Direct LAN fallback timed out after 5000 ms" };
    for (const outcome of [timedOut, undefined]) {
        assert.equal(formatShopFloorFeedback(applyLanOutcome(relayFailure, outcome)).message, "Cloud relay 502");
    }
});

test("formatShopFloorFeedback maps success, failover, and non-blocking retry errors", () => {
    const ok = formatShopFloorFeedback({
        ok: true,
        pool_name: "Line 2 Printer",
        weight_kg: "1.250",
        weight_source: "scale",
        lot_name: "LOT-42",
        has_failover: false,
    });
    assert.equal(ok.severity, "success");
    assert.match(ok.message, /1\.250 kg/);
    assert.match(ok.message, /Line 2 Printer/);
    assert.equal(ok.canRetry, false);

    const failover = formatShopFloorFeedback({
        ok: true,
        pool_name: "Line 2 Printer",
        weight_kg: "1.250",
        weight_source: "manual",
        has_failover: true,
    });
    assert.equal(failover.severity, "warning");
    assert.match(failover.message, /failover/i);

    const failed = formatShopFloorFeedback({
        ok: false,
        error: "Edge node unreachable",
        retry_job_id: 91,
    });
    assert.equal(failed.severity, "danger");
    assert.equal(failed.canRetry, true);
    assert.equal(failed.retryJobId, 91);
});
