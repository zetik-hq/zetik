# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import unittest

from addons.odoo_zetik_print.core.chatter import (
    render_failover_badge,
    render_failed_badge,
    render_not_started_badge,
    render_printed_badge,
)


class TestChatterBadges(unittest.TestCase):
    def test_printed_badge_renders_green_status_and_escapes_html(self):
        html = render_printed_badge(
            job_id="job-123",
            pool_name="Dock <A>",
            total_labels=4,
            printed_by_printer={"zebra-01": 4},
            deduplicated=False,
            ledger_ref="sha512:abc",
            identifier_label="LOT-2026-001",
        )
        self.assertIn("bg-success", html)
        self.assertIn("job-123", html)
        self.assertIn("Dock &lt;A&gt;", html)
        self.assertIn("zebra-01 (4)", html)
        self.assertIn("LOT-2026-001", html)
        self.assertIn("sha512:abc", html)

    def test_failover_badge_renders_orange_status_with_transition(self):
        html = render_failover_badge(
            job_id="job-456",
            pool_name="Dock A",
            total_labels=10,
            printed_by_printer={"zebra-01": 3, "zebra-02": 7},
            failovers=[
                {
                    "from_printer_id": "zebra-01",
                    "to_printer_id": "zebra-02",
                    "reason": "Ribbon out",
                }
            ],
        )
        self.assertIn("bg-warning", html)
        self.assertIn("Auto-failover", html)
        self.assertIn("zebra-01", html)
        self.assertIn("zebra-02", html)
        self.assertIn("Ribbon out", html)

    def test_failed_badge_renders_red_alert_with_station_link_and_sanitizes_url(self):
        html = render_failed_badge(
            pool_name="Dock A",
            idempotency_key="odoo:db:stock.picking:42:rule:7:v1",
            error_message="Connection timed out <5s>",
            station_url="http://192.168.10.25:4175",
        )
        self.assertIn("bg-danger", html)
        self.assertIn("odoo:db:stock.picking:42:rule:7:v1", html)
        self.assertIn("Connection timed out &lt;5s&gt;", html)
        self.assertIn('href="http://192.168.10.25:4175"', html)

        unsafe_html = render_failed_badge(
            pool_name="Dock A",
            idempotency_key="odoo:db:stock.picking:42:rule:7:v1",
            error_message="Offline",
            station_url="javascript:alert(1)",
        )
        self.assertNotIn("javascript:", unsafe_html)

    def test_failed_badge_offers_retry_only_without_another_next_step(self):
        badge = {"pool_name": "Dock A", "idempotency_key": "key-1", "error_message": "Offline"}
        self.assertIn("<strong>Retry</strong>", render_failed_badge(**badge))

        html = render_failed_badge(**badge, next_step="Check <the label>, then print again.")
        self.assertIn("Check &lt;the label&gt;, then print again.", html)
        self.assertNotIn("Retry", html)

    def test_not_started_badge_names_the_rule_and_shows_html_as_text(self):
        html = render_not_started_badge(
            rule_name="Parcel <b>label</b>",
            reason="Cannot read value '<img src=x>' as a number",
        )
        self.assertIn("bg-danger", html)
        self.assertIn("Parcel &lt;b&gt;label&lt;/b&gt;", html)
        self.assertIn("&lt;img src=x&gt;", html)
        self.assertNotIn("Retry", html)


if __name__ == "__main__":
    unittest.main()
