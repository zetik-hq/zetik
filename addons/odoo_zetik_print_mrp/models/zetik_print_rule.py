# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from odoo import models


class ZetikPrintRuleMrp(models.Model):
    _inherit = "zetik.print.rule"

    def _extract_routing_candidates(self, record=None, user=None):
        """Extend the 4-level cascade so `mrp.workorder` inherits location/warehouse from `production_id`."""
        candidates = super()._extract_routing_candidates(record=record, user=user)
        if not record or "production_id" not in record._fields or not record.production_id:
            return candidates

        production = record.production_id
        if not candidates.get("location_pool"):
            for loc_field in ("location_dest_id", "location_src_id"):
                if loc_field in production._fields and production[loc_field]:
                    loc = production[loc_field]
                    if "zetik_default_pool_id" in loc._fields and loc.zetik_default_pool_id:
                        candidates["location_pool"] = loc.zetik_default_pool_id
                        break

        if not candidates.get("warehouse_pool"):
            if "picking_type_id" in production._fields and production.picking_type_id:
                wh = production.picking_type_id.warehouse_id
                if wh and "zetik_default_pool_id" in wh._fields and wh.zetik_default_pool_id:
                    candidates["warehouse_pool"] = wh.zetik_default_pool_id
        return candidates

    def _zetik_note_record(self, record):
        """A work order has no Chatter: its notes go to the manufacturing order."""
        if record._name == "mrp.workorder":
            return record.production_id
        return super()._zetik_note_record(record)
