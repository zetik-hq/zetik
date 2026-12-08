# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

from . import core

try:
    import odoo  # noqa: F401
except ImportError:
    odoo = None

if odoo is not None:
    from . import controllers, models
