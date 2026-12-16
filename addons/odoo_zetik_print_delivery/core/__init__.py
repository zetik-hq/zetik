# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from .dual_output import DualOutputResult, orchestrate_dual_output, rule_matches_carrier

__all__ = [
    "DualOutputResult",
    "orchestrate_dual_output",
    "rule_matches_carrier",
]
