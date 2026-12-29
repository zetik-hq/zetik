// Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
// License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import test from "node:test";
import assert from "node:assert/strict";

import {
    buildBarcodeRpcArgs,
    executeBarcodePrint,
    formatHandheldToast,
} from "../static/src/core/barcode_print_logic.js";

test("buildBarcodeRpcArgs extracts clean record id and active scanner context", () => {
    const req = buildBarcodeRpcArgs({
        resModel: "stock.picking",
        resId: 42,
        activeLineId: 108,
        activePackageId: 19,
        scannedBarcode: " 0103760123456789 ",
    });
    assert.equal(req.model, "stock.picking");
    assert.equal(req.method, "action_zetik_barcode_print");
    assert.deepEqual(req.args, [[42]]);
    assert.deepEqual(req.kwargs, {
        line_id: 108,
        package_id: 19,
        scanned_barcode: "0103760123456789",
    });

    assert.equal(buildBarcodeRpcArgs({ resModel: "stock.picking", resId: null }), null);
});

test("formatHandheldToast builds compact belt-printer, failover, and retry toasts", () => {
    const beltToast = formatHandheldToast({
        ok: true,
        severity: "success",
        title: "Zetik Printed",
        message: "Printed 1 label to belt printer (ZQ630).",
        is_belt_printer: true,
    });
    assert.equal(beltToast.type, "success");
    assert.equal(beltToast.sticky, false);
    assert.equal(beltToast.canRetry, false);

    const failoverToast = formatHandheldToast({
        ok: true,
        severity: "warning",
        title: "Zetik Auto-Failover",
        message: "Printed 2 labels on Dock A — failover: z1 -> z2 (ribbon out).",
        has_failover: true,
    });
    assert.equal(failoverToast.type, "warning");
    assert.equal(failoverToast.sticky, false);

    const errorToast = formatHandheldToast({
        ok: false,
        severity: "danger",
        title: "Zetik Print Failed",
        message: "Dock A: printer offline",
        retry_job_id: 77,
        can_retry: true,
    });
    assert.equal(errorToast.type, "danger");
    assert.equal(errorToast.sticky, true);
    assert.equal(errorToast.canRetry, true);
    assert.equal(errorToast.retryJobId, 77);
});

test("executeBarcodePrint triggers LAN fallback automatically and never throws on RPC failure", async () => {
    const fallbackCalls = [];
    const recovered = await executeBarcodePrint({
        context: { resModel: "stock.picking", resId: 42 },
        rpcCall: async () => ({
            ok: false,
            severity: "danger",
            job_id: 88,
            retry_job_id: 88,
            pool_name: "Dock A",
            lan_fallback_eligible: true,
            message: "Cloud relay 502",
        }),
        lanFallback: async (jobIds) => {
            fallbackCalls.push(jobIds);
            return [{ ok: true, response: { total_labels: 1 } }];
        },
    });
    assert.deepEqual(fallbackCalls, [[88]]);
    assert.equal(recovered.ok, true);
    assert.equal(recovered.toast.type, "success");
    assert.match(recovered.toast.message, /LAN/i);

    const instruction = "Check whether a label came out, then print again from the document.";
    for (const [outcome, expected] of [
        // Zetik Edge answered the browser: Odoo says what to do now.
        [{ ok: false, rpcResult: { status: "failed" }, error: instruction }, instruction],
        // It did not: the error of the relay stays.
        [{ ok: false, error: "Direct LAN fallback timed out after 5000 ms" }, "Cloud relay 502"],
    ]) {
        const refused = await executeBarcodePrint({
            context: { resModel: "stock.picking", resId: 42 },
            rpcCall: async () => ({
                ok: false,
                severity: "danger",
                job_id: 88,
                retry_job_id: 88,
                lan_fallback_eligible: true,
                message: "Cloud relay 502",
            }),
            lanFallback: async () => [outcome],
        });
        assert.equal(refused.ok, false);
        assert.equal(refused.toast.type, "danger");
        assert.equal(refused.toast.message, expected);
        assert.equal(refused.toast.retryJobId, 88);
    }

    const networkErr = await executeBarcodePrint({
        context: { resModel: "stock.picking", resId: 42 },
        rpcCall: async () => {
            throw new Error("Connection timed out");
        },
    });
    assert.equal(networkErr.ok, false);
    assert.equal(networkErr.toast.type, "danger");
    assert.match(networkErr.toast.message, /Connection timed out/);
});
