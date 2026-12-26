# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from odoo import fields, models


class ZetikPrinterPool(models.Model):
    _name = "zetik.printer.pool"
    _description = "Zetik Printer Pool"
    _order = "edge_node_id, name, id"

    name = fields.Char(required=True)
    active = fields.Boolean(default=True)
    edge_node_id = fields.Many2one(
        "zetik.edge.node",
        string="Edge Node",
        required=True,
        ondelete="cascade",
        index=True,
    )
    pool_id = fields.Char(
        string="Remote Pool ID",
        required=True,
        index=True,
        help="Printer pool identifier on the paired zetik-edge daemon.",
    )
    failover_policy = fields.Char(readonly=True)
    health_status = fields.Selection(
        selection=[
            ("ready", "Ready"),
            ("degraded", "Degraded (Failover)"),
            ("offline", "Offline"),
            ("unknown", "Unknown"),
        ],
        default="unknown",
        readonly=True,
    )
    primary_printer = fields.Char(readonly=True)
    standby_printers = fields.Char(readonly=True)
    printers_json = fields.Text(string="Live Printers JSON", readonly=True)
    wear_alert_active = fields.Boolean(string="Printhead Wear Alert", default=False, readonly=True)
    last_sync_at = fields.Datetime(readonly=True)

    # Odoo 19 ignores `_sql_constraints`. Both forms create the same constraint.
    if hasattr(models, "Constraint"):
        _zetik_pool_node_unique = models.Constraint(
            "UNIQUE(edge_node_id, pool_id)",
            "A Printer Pool ID must be unique per Edge Node.",
        )
    else:
        _sql_constraints = [
            (
                "zetik_pool_node_unique",
                "UNIQUE(edge_node_id, pool_id)",
                "A Printer Pool ID must be unique per Edge Node.",
            ),
        ]
