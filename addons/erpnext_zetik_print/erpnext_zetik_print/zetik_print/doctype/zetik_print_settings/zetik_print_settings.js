// Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
// SPDX-License-Identifier: GPL-3.0-or-later

/* global frappe, __ */
frappe.ui.form.on("Zetik Print Settings", {
    refresh(frm) {
        frm.add_custom_button(__("Pair with Zetik Edge"), () => {
            frappe.call({
                method: "erpnext_zetik_print.api.pair_with_edge",
                args: { pairing_key: frm.doc.pairing_key || null },
                freeze: true,
                freeze_message: __("Pairing with Zetik Edge..."),
                callback(r) {
                    if (r.message) {
                        frappe.show_alert({
                            message: __("Paired with Zetik Edge node {0}", [r.message.node_id]),
                            indicator: "green",
                        });
                        frm.reload_doc();
                    }
                },
            });
        });

        frm.add_custom_button(__("Test Connection"), () => {
            frappe.call({
                method: "erpnext_zetik_print.api.test_connection",
                freeze: true,
                freeze_message: __("Testing Zetik Edge connectivity..."),
                callback(r) {
                    if (r.message && r.message.ok) {
                        frappe.show_alert({
                            message: __("Connected to {0} ({1} printer pools)", [
                                r.message.node_id,
                                r.message.pool_count,
                            ]),
                            indicator: "green",
                        });
                    }
                },
            });
        });
    },
});
