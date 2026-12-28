# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

{
    "name": "Thermal Labels: Barcode",
    "summary": "Print and retry labels from the footer of the Barcode app, and see the result without leaving the operation.",
    "version": "18.0.1.1.0",
    "category": "Inventory/Inventory",
    "author": "Zetik",
    "website": "https://docs.zetik.io/connect-your-erp-or-machines/odoo/",
    "license": "LGPL-3",
    "images": [
        "static/description/banner.png",
        "static/description/edge_cockpit_screenshot.png",
    ],
    "depends": [
        "odoo_zetik_print",
        "stock_barcode",
    ],
    "data": [],
    "assets": {
        "web.assets_backend": [
            "odoo_zetik_print_barcode/static/src/core/barcode_print_logic.js",
            "odoo_zetik_print_barcode/static/src/components/barcode_print_button.scss",
            "odoo_zetik_print_barcode/static/src/components/barcode_print_button.xml",
            "odoo_zetik_print_barcode/static/src/components/barcode_print_button.js",
        ],
    },
    "installable": True,
    "application": False,
    "auto_install": ["odoo_zetik_print", "stock_barcode"],
}
