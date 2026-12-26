# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from odoo import models


class StockMoveLine(models.Model):
    _inherit = "stock.move.line"

    def _post_put_in_pack_hook(self, package):
        """Print the label of the package that the lines went into.

        Only Odoo 19 has this hook: every way of packing lines goes through it. Odoo 16 to 18 print
        from `stock.picking.action_put_in_pack`.
        """
        res = super()._post_put_in_pack_hook(package)
        # With "Print Package Label" on the operation type, Odoo returns the report of its own label.
        if package and not isinstance(res, dict):
            package._zetik_print_on_pack(self.picking_id[:1])
        return res
