# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from odoo import fields, models


class StockPickingType(models.Model):
    _inherit = "stock.picking.type"

    zetik_default_pool_id = fields.Many2one(
        "zetik.printer.pool",
        string="Zetik Default Printer Pool",
        help="Level 2 routing override for this warehouse operation type.",
    )


class StockLocation(models.Model):
    _inherit = "stock.location"

    zetik_default_pool_id = fields.Many2one(
        "zetik.printer.pool",
        string="Zetik Default Printer Pool",
        help="Level 2 routing override for this stock location / dock.",
    )


class StockWarehouse(models.Model):
    _inherit = "stock.warehouse"

    zetik_default_pool_id = fields.Many2one(
        "zetik.printer.pool",
        string="Zetik Default Printer Pool",
        help="Level 3 routing default for this warehouse.",
    )
