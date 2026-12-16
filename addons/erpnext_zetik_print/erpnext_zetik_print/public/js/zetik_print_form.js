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
                        },
                        freeze: true,
                        freeze_message: __("Sending label to Zetik Edge..."),
                        callback(r) {
                            if (r && r.message) {
                                const res = r.message;
                                const indicator = res.status === "SKIPPED"
                                    ? "orange"
                                    : res.deduplicated
                                        ? "blue"
                                        : "green";
                                const message = res.status === "SKIPPED"
                                    ? __("No printable label rows found for this document.")
                                    : res.deduplicated
                                        ? __("Label job {0} was already printed (deduplicated).", [res.job_id || "unknown"])
                                        : __("Printed {0} label(s) via Zetik Edge (job {1}).", [res.total_labels || 0, res.job_id || "unknown"]);
                                frappe.show_alert({ message, indicator });
                            }
                        },
                    });
                });
            },
        });
    }
})();
