"""Odoo 19 replaces the package model `stock.quant.package` with `stock.package`.

This runs before Odoo loads the module: at the end of the update, Odoo deletes the row of the old model,
and the database would delete with it every print rule that still points to that row.

The idempotency keys of past jobs keep the old name. A retry sends the stored key again, and zetik-edge must
recognize it to avoid a second label.
"""

OLD_MODEL = "stock.quant.package"
NEW_MODEL = "stock.package"


def migrate(cr, version):
    cr.execute(
        """
        UPDATE zetik_print_rule AS rule
           SET model_id = new_model.id, model_name = new_model.model
          FROM ir_model AS new_model
         WHERE new_model.model = %s AND rule.model_name = %s
        """,
        (NEW_MODEL, OLD_MODEL),
    )
    cr.execute(
        "UPDATE zetik_print_job SET res_model = %s WHERE res_model = %s",
        (NEW_MODEL, OLD_MODEL),
    )
