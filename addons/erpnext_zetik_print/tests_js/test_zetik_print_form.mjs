// Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
// SPDX-License-Identifier: GPL-3.0-or-later

import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const FORM_SCRIPT = new URL("../erpnext_zetik_print/public/js/zetik_print_form.js", import.meta.url);

/** Run the script that ERPNext loads, with a stand-in for the Frappe desk. */
function loadFormScript({ answer = null, draws = [0.5] } = {}) {
    const forms = {};
    const calls = [];
    const alerts = [];
    const frappe = {
        ui: {
            form: {
                on(doctype, handlers) {
                    forms[doctype] = handlers;
                },
            },
        },
        call(options) {
            calls.push(options);
            if (answer) {
                options.callback({ message: answer });
            }
        },
        show_alert(alert) {
            alerts.push(alert);
        },
    };
    const translate = (text, values = []) => text.replace(/\{(\d+)\}/g, (_match, index) => values[index]);
    const fixedMath = Object.create(Math, { random: { value: () => draws.shift() } });
    vm.runInNewContext(readFileSync(FORM_SCRIPT, "utf8"), { frappe, __: translate, Math: fixedMath });
    return { forms, calls, alerts };
}

/** Open a form and return its buttons, by label. */
function openForm(forms, doctype, doc) {
    const buttons = {};
    forms[doctype].refresh({
        doctype,
        doc,
        add_custom_button(label, handler) {
            buttons[label] = handler;
        },
    });
    return buttons;
}

/** Click Print Label once and return the message the user sees. */
function alertFor(answer) {
    const { forms, alerts } = loadFormScript({ answer });
    openForm(forms, "Item", { name: "ITEM-1" })["Print Label"]();
    assert.equal(alerts.length, 1);
    return alerts[0];
}

test("the 7 logistics and manufacturing forms get a Print Label button", () => {
    const { forms, calls } = loadFormScript();
    assert.deepEqual(Object.keys(forms).sort(), [
        "Batch",
        "Delivery Note",
        "Item",
        "Purchase Receipt",
        "Serial No",
        "Stock Entry",
        "Work Order",
    ]);

    openForm(forms, "Delivery Note", { name: "MAT-DN-2026-0001" })["Print Label"]();
    assert.equal(calls.length, 1);
    assert.equal(calls[0].method, "erpnext_zetik_print.api.print_document");
    assert.equal(calls[0].args.doctype, "Delivery Note");
    assert.equal(calls[0].args.docname, "MAT-DN-2026-0001");
});

test("a document that is not saved yet has no button", () => {
    const { forms } = loadFormScript();
    assert.deepEqual(openForm(forms, "Item", { name: "new-item-1", __islocal: 1 }), {});
});

test("each click draws its own number, from 1 to the largest safe integer", () => {
    // The smallest and the largest value Math.random() can return, and one between them.
    const { forms, calls } = loadFormScript({ draws: [0, 0.25, 1 - 2 ** -53] });
    const click = openForm(forms, "Item", { name: "ITEM-1" })["Print Label"];
    click();
    click();
    click();
    assert.deepEqual(
        calls.map((call) => call.args.click_number),
        [1, 2 ** 51, 9007199254740991]
    );
});

test("a printed label is reported in green", () => {
    const alert = alertFor({ outcome: "printed", status: "COMPLETED", job_id: "job-7", total_labels: 3 });
    assert.equal(alert.indicator, "green");
    assert.equal(alert.message, "Printed 3 label(s) via Zetik Edge (job job-7).");
});

test("a repeated request is reported as already printed", () => {
    const alert = alertFor({ outcome: "already_printed", status: "COMPLETED", job_id: "job-7", total_labels: 3 });
    assert.equal(alert.indicator, "blue");
    assert.match(alert.message, /job-7 was already printed/);
});

for (const status of ["PAUSED", "DISPATCHING"]) {
    test(`a ${status} job is reported as not printed yet`, () => {
        const alert = alertFor({ outcome: "not_printed_yet", status, job_id: "job-7", total_labels: 3 });
        assert.equal(alert.indicator, "orange");
        assert.equal(alert.message, `Label job job-7 is not printed yet (status: ${status}).`);
    });
}

test("a document without label rows is reported as such", () => {
    const alert = alertFor({ outcome: "skipped", status: "SKIPPED", job_id: null, total_labels: 0 });
    assert.equal(alert.indicator, "orange");
    assert.equal(alert.message, "No printable label rows found for this document.");
});
