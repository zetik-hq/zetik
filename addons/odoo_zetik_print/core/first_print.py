# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""When a print is the one that brings the one-time message of the first print."""

from __future__ import annotations

from typing import Any, Mapping

from .print_response import is_printed

FIRST_PRINT_NOTIFICATION_TYPE = "zetik_first_print"
FIRST_PRINT_PARAMETER = "odoo_zetik_print.first_print_job_id"


def is_completed_print(response: Mapping[str, Any]) -> bool:
    """Whether this answer of Zetik Edge says that labels came out now, and not in an earlier job."""
    return is_printed(response) and not response.get("deduplicated")
