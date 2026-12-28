# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).


def check_read_access(records):
    """Raise an `AccessError` unless the user can read every one of `records`.

    Call it before `sudo()`. Reading a field is not a check: a value already in the cache comes without one.
    """
    if hasattr(records, "check_access"):
        records.check_access("read")
    else:
        # Until Odoo 17.
        records.check_access_rights("read")
        records.check_access_rule("read")


def can_read_print_rules(env):
    """Whether the user can print: only the Operator group, and code that runs with `sudo()`, can read print rules.

    Automatic printing asks first, so that Odoo packs and validates as usual for everyone else.
    """
    rules = env["zetik.print.rule"]
    if hasattr(rules, "has_access"):
        return rules.has_access("read")
    # Until Odoo 17.
    return rules.check_access_rights("read", raise_exception=False)
