# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

"""Odoo TransactionCase integration tests for the core `odoo_zetik_print` tracer bullet.

Runs under `odoo-bin --test-tags /odoo_zetik_print` in Odoo 17/18 environments.
"""

from unittest.mock import patch

try:
    from odoo.tests.common import TransactionCase, tagged
except ImportError:  # pragma: no cover - pure-Python test environment without Odoo
    TransactionCase = None
    tagged = None


if TransactionCase is not None:

    @tagged("post_install", "-at_install")
    class TestOdooZetikTracerBullet(TransactionCase):
        @classmethod
        def setUpClass(cls):
            super().setUpClass()
            cls.node = cls.env["zetik.edge.node"].create(
                {
                    "name": "Dock North Edge",
                    "node_id": "edge-dock-01",
                    "connection_mode": "lan",
                    "edge_url": "http://127.0.0.1:4175",
                    "api_key": "ztk_connector_test_key",
                    "status": "online",
                }
            )
            cls.pool_default = cls.env["zetik.printer.pool"].create(
                {
                    "name": "Dock A Pool",
                    "edge_node_id": cls.node.id,
                    "pool_id": "pool-dock-a",
                    "health_status": "ready",
                }
            )
            cls.pool_operator = cls.env["zetik.printer.pool"].create(
                {
                    "name": "Belt Printer Pool",
                    "edge_node_id": cls.node.id,
                    "pool_id": "pool-belt-01",
                    "health_status": "ready",
                }
            )
            cls.template = cls.env["zetik.template"].create(
                {
                    "name": "Receipt Label",
                    "edge_node_id": cls.node.id,
                    "template_id": "tpl-receipt-01",
                    "active_commit_id": "commit-01",
                    "variable_schema_json": '[{"name": "picking", "type": "string", "required": true}]',
                }
            )
            picking_model = cls.env["ir.model"]._get("stock.picking")
            cls.rule = cls.env["zetik.print.rule"].create(
                {
                    "name": "Auto Receipt Label",
                    "model_id": picking_model.id,
                    "trigger_event": "on_validate",
                    "granularity": "record",
                    "template_id": cls.template.id,
                    "default_pool_id": cls.pool_default.id,
                    "mapping_ids": [
                        (
                            0,
                            0,
                            {
                                "variable_name": "picking",
                                "field_path": "name",
                                "formatter": "upper",
                            },
                        ),
                    ],
                }
            )

        def test_routing_cascade_operator_wins(self):
            self.env.user.zetik_default_pool_id = self.pool_operator
            decision = self.rule.resolve_target_pool()
            self.assertEqual(decision.pool, self.pool_operator)
            self.assertEqual(decision.level, "operator")

        def test_non_blocking_outage_logs_failed_job_and_retries_with_same_key(self):
            from ..core.zetik_client import ZetikEdgeClient, ZetikTransportError

            picking_type = self.env.ref("stock.picking_type_in")
            picking = self.env["stock.picking"].create(
                {
                    "picking_type_id": picking_type.id,
                    "location_id": picking_type.default_location_src_id.id
                    or self.env.ref("stock.stock_location_suppliers").id,
                    "location_dest_id": picking_type.default_location_dest_id.id
                    or self.env.ref("stock.stock_location_stock").id,
                }
            )

            with patch.object(
                ZetikEdgeClient,
                "print_single",
                side_effect=ZetikTransportError("Edge node unreachable"),
            ):
                job = self.rule.dispatch_for_record(picking, raise_on_error=False)

            self.assertEqual(job.status, "failed")
            self.assertIn("Edge node unreachable", job.error_message)
            original_key = job.idempotency_key
            self.assertIn(f":stock.picking:{picking.id}:rule:{self.rule.id}:v1", original_key)

            captured_keys = []

            def _fake_print_single(_self, **kwargs):
                captured_keys.append(kwargs["idempotency_key"])
                return {
                    "job_id": "job-retry-ok",
                    "status": "COMPLETED",
                    "deduplicated": False,
                    "total_labels": 1,
                    "printed_by_printer": {"zebra-01": 1},
                    "failovers": [],
                    "wear_alerts": [],
                }

            with patch.object(ZetikEdgeClient, "print_single", _fake_print_single):
                job.action_retry()

            self.assertEqual(captured_keys, [original_key])
            self.assertEqual(job.status, "completed")
            self.assertEqual(job.remote_job_id, "job-retry-ok")
