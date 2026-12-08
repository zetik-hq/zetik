# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from odoo import fields, models


class ResUsers(models.Model):
    _inherit = "res.users"

    zetik_default_pool_id = fields.Many2one(
        "zetik.printer.pool",
        string="Zetik Default Printer Pool",
        help="Level 1 routing override (e.g., mobile operator Wi-Fi belt printer).",
    )
