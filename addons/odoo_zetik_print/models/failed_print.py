# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).


def failed_print_action(title, reasons, fallback_job_ids=()):
    """The action that a button returns when a print failed after its job was recorded.

    Raising instead would roll back the job, its note, and the SSCC of a label that may be out already.
    The browser first prints `fallback_job_ids` over the LAN, then shows `reasons`. At the end, it closes
    the window of the button, or reloads the form.
    """
    action = {"type": "ir.actions.act_window_close"}
    if reasons:
        action = {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": {
                "title": title,
                "message": " | ".join(reasons),
                "type": "danger",
                "sticky": True,
                "next": action,
            },
        }
    if fallback_job_ids:
        action = {
            "type": "ir.actions.client",
            "tag": "zetik_lan_fallback_dispatch",
            "params": {"job_ids": list(fallback_job_ids), "next": action},
        }
    return action
