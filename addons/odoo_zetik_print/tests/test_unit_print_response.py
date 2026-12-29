# Part of Zetik Print Connector for Odoo. See LICENSE file for full copyright and licensing details.
# License LGPL-3.0 or later (https://www.gnu.org/licenses/lgpl-3.0.html).

import unittest

from addons.odoo_zetik_print.core.print_response import failure_text, print_job_values


def replayed(status, **values):
    """The answer of Zetik Edge to an Idempotency-Key that it already knows."""
    return {
        "job_id": "job-1",
        "status": status,
        "deduplicated": True,
        "total_labels": 0,
        "printed_by_printer": {},
        "failovers": [],
        "wear_alerts": [],
        **values,
    }


class TestPrintJobValues(unittest.TestCase):
    def test_new_completed_print(self):
        values = print_job_values(
            {
                "job_id": "job-1",
                "status": "COMPLETED",
                "deduplicated": False,
                "total_labels": 2,
                "printed_by_printer": {"zebra-1": 2},
                "failovers": [{"from_printer_id": "zebra-0", "to_printer_id": "zebra-1", "reason": "ribbon out"}],
                "ledger_ref": "sha512:abc",
            },
            2,
        )
        self.assertEqual(
            values,
            {
                "remote_job_id": "job-1",
                "status": "completed",
                "total_labels": 2,
                "printed_by_printer_json": '{"zebra-1": 2}',
                "has_failover": True,
                "failover_summary": (
                    '[{"from_printer_id": "zebra-0", "reason": "ribbon out", "to_printer_id": "zebra-1"}]'
                ),
                "ledger_ref": "sha512:abc",
                "error_message": False,
                "next_step": False,
                "lan_fallback_eligible": False,
            },
        )

    def test_replayed_completed_job_is_deduplicated(self):
        values = print_job_values(replayed("COMPLETED", total_labels=3), 3)
        self.assertEqual((values["status"], values["total_labels"]), ("deduplicated", 3))
        self.assertFalse(values["error_message"])
        self.assertFalse(values["next_step"])

    def test_replayed_failed_job_is_not_printed(self):
        values = print_job_values(replayed("FAILED"), 1)
        self.assertEqual((values["status"], values["total_labels"]), ("failed", 0))
        self.assertEqual(values["error_message"], "Zetik Edge did not report this job as printed.")
        self.assertEqual(
            values["next_step"],
            "This job failed in Zetik Edge, and Retry can't print it. "
            "Check whether a label came out, then print again from the document.",
        )

    def test_labels_that_came_out_before_the_failure_are_counted(self):
        self.assertEqual(print_job_values(replayed("FAILED", total_labels=3), 10)["total_labels"], 3)

    def test_only_a_final_status_sends_the_operator_back_to_the_document(self):
        for status, expected in (
            ("PAUSED", "Resume or cancel it in Zetik Edge"),
            ("DISPATCHING", "Wait, then click Retry"),
        ):
            with self.subTest(status):
                values = print_job_values(replayed(status), 1)
                self.assertEqual((values["status"], values["total_labels"]), ("failed", 0))
                self.assertIn(expected, values["next_step"])
                self.assertNotIn("print again", values["next_step"])

    def test_any_other_status_is_not_printed(self):
        for status in ("QUEUED", "CANCELLED", "SOMETHING_NEW", "", None):
            with self.subTest(status):
                values = print_job_values(replayed(status), 1)
                self.assertEqual((values["status"], values["total_labels"]), ("failed", 0))
                self.assertIn(status or "", values["next_step"])
                self.assertIn("Zetik Edge", values["next_step"])
                self.assertNotIn("print again", values["next_step"])

    def test_the_error_does_not_depend_on_the_status(self):
        # Odoo keeps the first error of a job, and the status in Zetik Edge can change after it.
        errors = {
            print_job_values(replayed(status), 1)["error_message"]
            for status in ("FAILED", "PAUSED", "DISPATCHING", "CANCELLED", "")
        }
        self.assertEqual(len(errors), 1, errors)

    def test_missing_count(self):
        for status, expected in (("COMPLETED", 4), ("FAILED", 0)):
            with self.subTest(status):
                answer = replayed(status)
                del answer["total_labels"]
                self.assertEqual(print_job_values(answer, 4)["total_labels"], expected)


class TestFailureText(unittest.TestCase):
    def test_error_then_next_step(self):
        for error, next_step, expected in (
            ("Printer is offline", False, "Printer is offline"),
            ("Printer is offline", "Wait.", "Printer is offline. Wait."),
            ("Printer is offline.", "Wait.", "Printer is offline. Wait."),
            (False, "Wait.", "Wait."),
            (False, False, ""),
        ):
            with self.subTest(expected):
                self.assertEqual(failure_text(error, next_step), expected)


if __name__ == "__main__":
    unittest.main()
