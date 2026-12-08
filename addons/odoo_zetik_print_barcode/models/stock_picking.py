# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import json

from odoo import _, models

from ..core.barcode_dispatch import (
    build_barcode_dispatch_result,
    resolve_barcode_scan_context,
)


class StockPickingBarcodeZetik(models.Model):
    _inherit = "stock.picking"

    def _job_to_barcode_result(self, job):
        failovers = []
        if job.failover_summary:
            try:
                failovers = json.loads(job.failover_summary)
            except ValueError:
                failovers = []
        return build_barcode_dispatch_result(
            ok=(job.status in ("completed", "deduplicated")),
            job_id=job.id,
            status=job.status,
            pool_name=job.pool_id.name if job.pool_id else "",
            routing_level=job.routing_level or "",
            total_labels=job.total_labels or 0,
            has_failover=bool(job.has_failover),
            failovers=failovers,
            error_message=job.error_message or "",
            lan_fallback_eligible=bool(job.lan_fallback_eligible),
        )

    def action_zetik_barcode_print(self, line_id=None, package_id=None, scanned_barcode=None):
        """Dispatch thermal labels directly from `stock_barcode` with zero page reload / zero PDF popup."""
        self.ensure_one()
        rules = self._matching_zetik_rules("manual")
        if not rules:
            rules = self._matching_zetik_rules("on_validate")
        if not rules:
            return build_barcode_dispatch_result(
                ok=False,
                error_message=_(
                    "No active Zetik Print Rule configured for %s."
                )
                % (self.picking_type_id.display_name or self.name),
            )

        package_name = ""
        lot_name = ""
        product_code = ""

        if line_id:
            line = self.env["stock.move.line"].browse(int(line_id)).exists()
            if line:
                if line.result_package_id:
                    package_name = line.result_package_id.name or ""
                elif line.package_id:
                    package_name = line.package_id.name or ""
                if line.lot_id:
                    lot_name = line.lot_id.name or ""
                elif line.lot_name:
                    lot_name = line.lot_name or ""
                if line.product_id:
                    product_code = line.product_id.default_code or ""

        if package_id and not package_name:
            pkg = self.env["stock.quant.package"].browse(int(package_id)).exists()
            if pkg:
                package_name = pkg.name or ""

        extra_vars = resolve_barcode_scan_context(
            picking_name=self.name or "",
            line_id=line_id,
            package_name=package_name,
            lot_name=lot_name,
            product_code=product_code,
            scanned_barcode=scanned_barcode or "",
        )

        jobs = self.env["zetik.print.job"]
        for rule in rules:
            job = rule.dispatch_for_record(self, extra_variables=extra_vars, raise_on_error=False)
            if job:
                jobs |= job

        primary_job = jobs[:1]
        if not primary_job:
            return build_barcode_dispatch_result(
                ok=False,
                error_message=_(
                    "No Printer Pool resolved for operator or zone. "
                    "Configure a belt printer on the user or a dock pool on the operation type."
                ),
            )
        return self._job_to_barcode_result(primary_job)

    def action_zetik_barcode_retry(self, job_id):
        """Idempotently retry a failed Zetik Print Job directly from the handheld scanner screen."""
        self.ensure_one()
        job = self.env["zetik.print.job"].sudo().browse(int(job_id)).exists()
        if not job or job.res_model != "stock.picking" or job.res_id != self.id:
            return build_barcode_dispatch_result(
                ok=False,
                error_message=_("Zetik Print Job #%s not found for this transfer.") % job_id,
            )
        try:
            job.action_retry()
        except Exception as err:
            return build_barcode_dispatch_result(
                ok=False,
                job_id=job.id,
                status="failed",
                pool_name=job.pool_id.name if job.pool_id else "",
                routing_level=job.routing_level or "",
                error_message=str(err),
                lan_fallback_eligible=bool(job.lan_fallback_eligible),
            )
        return self._job_to_barcode_result(job)
