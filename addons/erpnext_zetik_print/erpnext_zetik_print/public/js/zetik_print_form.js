// Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
// SPDX-License-Identifier: GPL-3.0-or-later

/* global frappe, __ */
(function () {
    "use strict";

    if (typeof frappe === "undefined" || !frappe.ui || !frappe.ui.form) {
        return;
    }

    const DOCTYPES = [
        "Delivery Note",
        "Stock Entry",
        "Purchase Receipt",
        "Work Order",
        "Batch",
        "Serial No",
        "Item",
    ];

    // Every click is a new print. A request the browser sends twice keeps its number and prints once.
    function newClickNumber() {
        return 1 + Math.floor(Math.random() * Number.MAX_SAFE_INTEGER);
    }

    function printFeedback(res) {
        const jobId = res.job_id || "unknown";
        switch (res.outcome) {
            case "skipped":
                return {
                    indicator: "orange",
                    message: __("No printable label rows found for this document."),
                };
            case "printed":
                return {
                    indicator: "green",
                    message: __("Printed {0} label(s) via Zetik Edge (job {1}).", [res.total_labels || 0, jobId]),
                };
            case "already_printed":
                return {
                    indicator: "blue",
                    message: __("Label job {0} was already printed (deduplicated).", [jobId]),
                };
            default:
                return {
                    indicator: "orange",
                    message: __("Label job {0} is not printed yet (status: {1}).", [jobId, res.status]),
                };
        }
    }

    for (const doctype of DOCTYPES) {
        frappe.ui.form.on(doctype, {
            refresh(frm) {
                if (!frm.doc || frm.doc.__islocal) {
                    return;
                }
                frm.add_custom_button(__("Print Label"), () => {
                    frappe.call({
                        method: "erpnext_zetik_print.api.print_document",
                        args: {
                            doctype: frm.doctype,
                            docname: frm.doc.name,
                            click_number: newClickNumber(),
                        },
                        freeze: true,
                        freeze_message: __("Sending label to Zetik Edge..."),
                        callback(r) {
                            if (r && r.message) {
                                frappe.show_alert(printFeedback(r.message));
                            }
                        },
                    });
                });
            },
        });
    }
})();
