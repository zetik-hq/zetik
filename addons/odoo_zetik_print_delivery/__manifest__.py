# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

{
    "name": "Thermal Labels: Delivery",
    "summary": "Print rules by carrier, and the Odoo A4 delivery slip when you click Print Zetik Labels. To print the slip on validation, tick Delivery Slip in the Hardware tab of the Odoo operation type.",
    "version": "18.0.1.1.0",
    "category": "Inventory/Delivery",
    "author": "Zetik",
    "website": "https://docs.zetik.io/connect-your-erp-or-machines/odoo/",
    "license": "LGPL-3",
    "images": [
        "static/description/banner.png",
        "static/description/delivery_rule_screenshot.png",
        "static/description/delivery_order.png",
    ],
    "depends": [
        "odoo_zetik_print",
        "stock_delivery",
    ],
    "data": [
        "views/zetik_print_rule_views.xml",
    ],
    "installable": True,
    "application": False,
    "auto_install": True,
}
