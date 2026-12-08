# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from odoo import fields, models


class MrpWorkcenter(models.Model):
    _inherit = "mrp.workcenter"

    zetik_default_pool_id = fields.Many2one(
        "zetik.printer.pool",
        string="Zetik Default Printer Pool",
        help="Level 2 routing override for this manufacturing workcenter.",
    )
    zetik_scale_id = fields.Char(
        string="Zetik Scale ID",
        help=(
            "Optional industrial scale identifier exposed by the linked Zetik Edge Node "
            "(GET /api/v1/scales/{scale_id}/weight)."
        ),
    )
