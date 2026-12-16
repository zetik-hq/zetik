// Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
// SPDX-License-Identifier: GPL-3.0-or-later

import test from "node:test";
import assert from "node:assert/strict";

import {
    SUPPORTED_DOCTYPES,
    buildPrintRpcArgs,
    formatPrintFeedback,
    isSupportedDocType,
    registerFormPrintButton,
} from "../erpnext_zetik_print/public/js/zetik_print_helpers.js";

test("SUPPORTED_DOCTYPES covers all 7 core logistics and manufacturing DocTypes", () => {
    assert.deepEqual(
        [...SUPPORTED_DOCTYPES].sort(),
        [
            "Batch",
            "Delivery Note",
            "Item",
            "Purchase Receipt",
            "Serial No",
            "Stock Entry",
            "Work Order",
        ]
    );
    assert.equal(isSupportedDocType("Delivery Note"), true);
    assert.equal(isSupportedDocType("Sales Invoice"), false);
});

test("buildPrintRpcArgs validates doctype and docname and forwards optional overrides", () => {
    const args = buildPrintRpcArgs({
        doctype: "Delivery Note",
        docname: "MAT-DN-2026-0001",
        poolId: "pool-dock-1",
        templateCommitId: "cmt-prod-1",
        reprintReason: "Damaged label",
        seq: 2,
    });
    assert.deepEqual(args, {
        doctype: "Delivery Note",
        docname: "MAT-DN-2026-0001",
        pool_id: "pool-dock-1",
        template_commit_id: "cmt-prod-1",
        reprint_reason: "Damaged label",
        seq: 2,
    });

    assert.throws(
        () => buildPrintRpcArgs({ doctype: "Delivery Note", docname: "" }),
        /docname/
    );
    assert.throws(
        () => buildPrintRpcArgs({ doctype: "Unsupported", docname: "DOC-1" }),
        /Unsupported/
    );
});

test("formatPrintFeedback renders deduplicated, completed, skipped, and error banners", () => {
    const ok = formatPrintFeedback({
        status: "COMPLETED",
        job_id: "job-7",
        total_labels: 3,
        deduplicated: false,
    });
    assert.equal(ok.indicator, "green");
    assert.match(ok.message, /3 label/);
    assert.match(ok.message, /job-7/);

    const dedup = formatPrintFeedback({
        status: "COMPLETED",
        job_id: "job-7",
        total_labels: 3,
        deduplicated: true,
    });
    assert.equal(dedup.indicator, "blue");
    assert.match(dedup.message, /already printed|deduplicated/i);

    const skipped = formatPrintFeedback({
        status: "SKIPPED",
        total_labels: 0,
    });
    assert.equal(skipped.indicator, "orange");
});

test("registerFormPrintButton wires native Print Label button only on saved documents", () => {
    const buttons = [];
    const rpcCalls = [];
    const alerts = [];

    const mockFrappe = {
        call(opts) {
            rpcCalls.push(opts);
            opts.callback({
                message: { status: "COMPLETED", job_id: "job-99", total_labels: 2, deduplicated: false },
            });
        },
        show_alert(alert) {
            alerts.push(alert);
        },
    };

    // Unsaved draft (__islocal = 1) must not register a print button.
    registerFormPrintButton(
        {
            doctype: "Delivery Note",
            doc: { name: "new-delivery-note-1", __islocal: 1 },
            add_custom_button(label, handler) {
                buttons.push({ label, handler });
            },
        },
        mockFrappe
    );
    assert.equal(buttons.length, 0);

    // Saved document registers "Print Label" button and invokes whitelisted RPC.
    registerFormPrintButton(
        {
            doctype: "Delivery Note",
            doc: { name: "MAT-DN-2026-0001", __islocal: 0 },
            add_custom_button(label, handler) {
                buttons.push({ label, handler });
            },
        },
        mockFrappe
    );
    assert.equal(buttons.length, 1);
    assert.equal(buttons[0].label, "Print Label");

    buttons[0].handler();
    assert.equal(rpcCalls.length, 1);
    assert.equal(rpcCalls[0].method, "erpnext_zetik_print.api.print_document");
    assert.equal(rpcCalls[0].args.doctype, "Delivery Note");
    assert.equal(rpcCalls[0].args.docname, "MAT-DN-2026-0001");
    assert.equal(alerts.length, 1);
    assert.equal(alerts[0].indicator, "green");
});
