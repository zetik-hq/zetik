# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import logging

import psycopg2

from odoo.tools import mute_logger

from ..core.first_print import FIRST_PRINT_NOTIFICATION_TYPE, FIRST_PRINT_PARAMETER, is_completed_print

_logger = logging.getLogger(__name__)


def announce_first_print(job, response):
    """Show the message of the first completed print to the user of `job`, once in the life of the database.

    Nothing leaves Odoo: the text is in the module, and the browser of the user shows it. A message that
    cannot be shown never undoes the print.
    """
    if not is_completed_print(response):
        return
    # Outside the `try`: an earlier write that fails now is not a refused message.
    job.env.cr.flush()
    try:
        with job.env.cr.savepoint():
            if _claim_first_print(job.sudo()):
                partner = job.sudo().requested_by_id.partner_id
                job.env["bus.bus"].sudo()._sendone(partner, FIRST_PRINT_NOTIFICATION_TYPE, {})
    except Exception:
        _logger.exception("Could not show the message of the first Zetik print")


def _claim_first_print(job):
    """Whether `job` is the first completed job of the database. Only one job ever gets True."""
    Parameter = job.env["ir.config_parameter"]
    if Parameter.search([("key", "=", FIRST_PRINT_PARAMETER)], limit=1):
        return False
    # A database that printed before the module had this message.
    if job.search([("status", "=", "completed"), ("id", "!=", job.id)], limit=1):
        return False
    cr = job.env.cr
    # Without the lock, a print would wait for the end of another one that inserts the same key.
    cr.execute("SELECT pg_try_advisory_xact_lock(hashtext(%s))", [FIRST_PRINT_PARAMETER])
    if not cr.fetchone()[0]:
        return False
    try:
        with mute_logger("odoo.sql_db"), cr.savepoint():
            Parameter.create({"key": FIRST_PRINT_PARAMETER, "value": str(job.id)})
    except psycopg2.IntegrityError:
        # Another print finished after this transaction started, so the search above did not see its key.
        return False
    return True
