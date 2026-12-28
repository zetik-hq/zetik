# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import logging

from markupsafe import Markup

from .read_access import check_read_access

_logger = logging.getLogger(__name__)


def post_chatter_note(record, html_body):
    """Add a print note to the Chatter of `record`, if it has one. A refused note never undoes the print.

    The module writes the note, and the user stays its author. With the rights of the user, Odoo asks for
    write access on the record and, until Odoo 18, for the email address of the user. The user must still be
    able to read the record: an operator can create a print job that names any record.
    """
    if not record or not hasattr(record, "message_post"):
        return
    # Outside the `try`: an earlier write that fails now is not a refused note.
    record.env.cr.flush()
    try:
        with record.env.cr.savepoint():
            check_read_access(record)
            record.sudo().message_post(body=Markup(html_body), subtype_xmlid="mail.mt_note")
    except Exception:
        _logger.exception("Could not add the Zetik print note to %s(%s)", record._name, record.id)
