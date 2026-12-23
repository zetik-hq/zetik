# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

{
    "name": "Zetik Print — Manufacturing Shop Floor Bridge",
    "summary": "Workcenter printer pool routing and Weigh & Label via Zetik for Odoo Manufacturing Shop Floor.",
    "version": "18.0.1.0.0",
    "category": "Manufacturing/Manufacturing",
    "author": "Zetik",
    "website": "https://github.com/zetik-hq/zetik",
    "license": "LGPL-3",
    "images": [
        "static/description/banner.png",
        "static/description/weigh_and_label_screenshot.png",
        "static/description/work_center.png",
    ],
    "depends": [
        "odoo_zetik_print",
        "mrp",
    ],
    "data": [
        "views/mrp_workcenter_views.xml",
        "views/mrp_workorder_views.xml",
    ],
    "assets": {
        "web.assets_backend": [
            "odoo_zetik_print_mrp/static/src/core/weigh_and_label_logic.js",
            "odoo_zetik_print_mrp/static/src/components/weigh_and_label/weigh_and_label.scss",
            "odoo_zetik_print_mrp/static/src/components/weigh_and_label/weigh_and_label.xml",
            "odoo_zetik_print_mrp/static/src/components/weigh_and_label/weigh_and_label.js",
        ],
    },
    "installable": True,
    "application": False,
    "auto_install": ["odoo_zetik_print", "mrp"],
}
