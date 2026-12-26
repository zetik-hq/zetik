# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json

from odoo import fields, models


class ZetikTemplate(models.Model):
    _name = "zetik.template"
    _description = "Zetik Approved Label Template"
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
    template_id = fields.Char(
        string="Remote Template ID",
        required=True,
        index=True,
    )
    slug = fields.Char(readonly=True)
    active_commit_id = fields.Char(string="Active Commit ID", readonly=True)
    ir_version = fields.Char(string="IR Version", readonly=True)
    width_um = fields.Integer(string="Width (µm)", readonly=True)
    height_um = fields.Integer(string="Height (µm)", readonly=True)
    gap_um = fields.Integer(string="Gap (µm)", readonly=True)
    default_dpi = fields.Integer(string="Default DPI", default=203, readonly=True)
    supported_dpi_json = fields.Char(string="Supported DPI", default="[203, 300, 600]", readonly=True)
    variable_schema_json = fields.Text(string="Variable Schema JSON", default="[]", readonly=True)
    last_sync_at = fields.Datetime(readonly=True)

    # Odoo 19 ignores `_sql_constraints`. Both forms create the same constraint.
    if hasattr(models, "Constraint"):
        _zetik_template_node_unique = models.Constraint(
            "UNIQUE(edge_node_id, template_id)",
            "A Template ID must be unique per Edge Node.",
        )
    else:
        _sql_constraints = [
            (
                "zetik_template_node_unique",
                "UNIQUE(edge_node_id, template_id)",
                "A Template ID must be unique per Edge Node.",
            ),
        ]

    def get_variable_schema(self):
        """Return the parsed list of expected template variable descriptors."""
        self.ensure_one()
        if not self.variable_schema_json:
            return []
        try:
            data = json.loads(self.variable_schema_json)
            return data if isinstance(data, list) else []
        except ValueError:
            return []
