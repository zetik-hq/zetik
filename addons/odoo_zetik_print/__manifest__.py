# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

{
    "name": "Zetik Industrial Thermal Printing",
    "summary": "Industrial GS1 thermal label printing via Zetik Edge with 1-click pairing, contextual routing, and Chatter audit trails.",
    "version": "18.0.1.0.1",
    "category": "Inventory/Inventory",
    "author": "Zetik",
    "website": "https://github.com/zetik-hq/zetik",
    "license": "LGPL-3",
    "images": [
        "static/description/banner.png",
        "static/description/label_mapper_screenshot.png",
        "static/description/pallet_chatter.png",
        "static/description/print_jobs.png",
        "static/description/edge_node.png",
    ],
    "depends": [
        "base",
        "mail",
        "stock",
    ],
    "external_dependencies": {
        "python": ["requests"],
    },
    "data": [
        "security/security.xml",
        "security/ir.model.access.csv",
        "views/zetik_edge_node_views.xml",
        "views/zetik_printer_pool_views.xml",
        "views/zetik_template_views.xml",
        "views/zetik_print_rule_views.xml",
        "views/zetik_print_job_views.xml",
        "views/zetik_reprint_wizard_views.xml",
        "views/stock_picking_views.xml",
        "views/stock_quant_package_views.xml",
        "views/stock_routing_views.xml",
        "views/zetik_menus.xml",
    ],
    "assets": {
        "web.assets_backend": [
            "odoo_zetik_print/static/src/core/odoo_version_adapter.js",
            "odoo_zetik_print/static/src/core/mapper_logic.js",
            "odoo_zetik_print/static/src/core/lan_fallback_logic.js",
            "odoo_zetik_print/static/src/core/webhook_bus_logic.js",
            "odoo_zetik_print/static/src/components/visual_mapper/visual_mapper.scss",
            "odoo_zetik_print/static/src/components/visual_mapper/visual_mapper.xml",
            "odoo_zetik_print/static/src/components/visual_mapper/visual_mapper.js",
            "odoo_zetik_print/static/src/services/lan_print_service.js",
            "odoo_zetik_print/static/src/services/webhook_bus_service.js",
        ],
    },
    "installable": True,
    "application": True,
    "auto_install": False,
}
