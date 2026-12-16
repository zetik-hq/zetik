# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

"""Frappe app hooks for ERPNext Zetik Print Connector."""

app_name = "erpnext_zetik_print"
app_title = "Zetik Print"
app_publisher = "Zetik"
app_description = "Open-source ERPNext (Frappe) thermal label printing connector for Zetik Edge"
app_email = "oss@zetik.io"
app_license = "GPL-3.0-or-later"
required_apps = ["frappe", "erpnext"]

# Client-side form hooks adding native "Print Label" buttons on core logistics and manufacturing forms.
doctype_js = {
    "Delivery Note": "public/js/zetik_print_form.js",
    "Stock Entry": "public/js/zetik_print_form.js",
    "Purchase Receipt": "public/js/zetik_print_form.js",
    "Work Order": "public/js/zetik_print_form.js",
    "Batch": "public/js/zetik_print_form.js",
    "Serial No": "public/js/zetik_print_form.js",
    "Item": "public/js/zetik_print_form.js",
}

# Server-side automatic print triggers on core logistics and manufacturing DocTypes.
doc_events = {
    "Delivery Note": {
        "on_submit": "erpnext_zetik_print.events.on_delivery_note_submit",
    },
    "Stock Entry": {
        "on_submit": "erpnext_zetik_print.events.on_stock_entry_submit",
    },
    "Purchase Receipt": {
        "on_submit": "erpnext_zetik_print.events.on_purchase_receipt_submit",
    },
    "Work Order": {
        "on_submit": "erpnext_zetik_print.events.on_work_order_submit",
    },
    "Batch": {
        "after_insert": "erpnext_zetik_print.events.on_batch_insert",
    },
    "Serial No": {
        "after_insert": "erpnext_zetik_print.events.on_serial_no_insert",
    },
    "Item": {
        "on_update": "erpnext_zetik_print.events.on_item_update",
    },
}
