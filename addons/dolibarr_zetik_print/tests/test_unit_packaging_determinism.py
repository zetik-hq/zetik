# Part of Zetik Print Connector for Dolibarr. See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

import hashlib
import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
PACKAGER_SCRIPT = REPO_ROOT / "scripts" / "package-dolibarr-addon.py"
DETERMINISTIC_ZIP_TIME = (2026, 1, 1, 0, 0, 0)


class TestDolibarrPackagerDeterminism(unittest.TestCase):
    def test_packager_script_exists(self) -> None:
        self.assertTrue(PACKAGER_SCRIPT.is_file(), f"Missing {PACKAGER_SCRIPT}")

    def test_produces_byte_reproducible_zip_matching_download_center(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            out_a = tmp_path / "run-a"
            out_b = tmp_path / "run-b"

            for out_dir in (out_a, out_b):
                res = subprocess.run(
                    [sys.executable, str(PACKAGER_SCRIPT), "--output", str(out_dir)],
                    capture_output=True,
                    text=True,
                    check=False,
                )
                self.assertEqual(res.returncode, 0, f"stderr: {res.stderr}\nstdout: {res.stdout}")

            archives_a = sorted(out_a.glob("*.zip"))
            archives_b = sorted(out_b.glob("*.zip"))
            self.assertEqual(len(archives_a), 1)
            self.assertEqual([p.name for p in archives_a], [p.name for p in archives_b])

            archive_a = archives_a[0]
            archive_b = archives_b[0]
            self.assertRegex(archive_a.name, r"^dolibarr_zetik_print-\d+\.\d+\.\d+\.zip$")
            self.assertEqual(
                hashlib.sha512(archive_a.read_bytes()).hexdigest(),
                hashlib.sha512(archive_b.read_bytes()).hexdigest(),
                "Dolibarr .zip archive must be byte-for-byte reproducible",
            )

            with zipfile.ZipFile(archive_a, "r") as zf:
                infos = zf.infolist()
                names = [i.filename for i in infos]
                self.assertEqual(names, sorted(names), "ZIP entries must be sorted deterministically")
                self.assertIn("dolibarr_zetik_print/LICENSE", names)
                self.assertIn("dolibarr_zetik_print/core/modules/modZetikPrint.class.php", names)
                self.assertIn("dolibarr_zetik_print/admin/setup.php", names)

                for info in infos:
                    self.assertTrue(info.filename.startswith("dolibarr_zetik_print/"))
                    self.assertNotIn("/tests/", info.filename)
                    self.assertEqual(info.date_time, DETERMINISTIC_ZIP_TIME)
                    unix_mode = (info.external_attr >> 16) & 0o777
                    self.assertIn(unix_mode, (0o644, 0o755))

    def test_version_override_stamps_archive_name_and_descriptor_without_mutating_source(self) -> None:
        desc_src = (
            REPO_ROOT
            / "addons"
            / "dolibarr_zetik_print"
            / "core"
            / "modules"
            / "modZetikPrint.class.php"
        )
        original_desc = desc_src.read_text(encoding="utf-8")

        with tempfile.TemporaryDirectory() as tmp:
            out_dir = Path(tmp) / "out"
            res = subprocess.run(
                [
                    sys.executable,
                    str(PACKAGER_SCRIPT),
                    "--version",
                    "1.0.0",
                    "--output",
                    str(out_dir),
                ],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(res.returncode, 0, f"stderr: {res.stderr}\nstdout: {res.stdout}")

            expected = out_dir / "dolibarr_zetik_print-1.0.0.zip"
            self.assertTrue(expected.is_file(), f"Expected {expected}")

            with zipfile.ZipFile(expected, "r") as zf:
                packaged_desc = zf.read(
                    "dolibarr_zetik_print/core/modules/modZetikPrint.class.php"
                ).decode("utf-8")
                self.assertIn("$this->version = '1.0.0';", packaged_desc)

        # Source tree must remain untouched.
        self.assertEqual(desc_src.read_text(encoding="utf-8"), original_desc)


if __name__ == "__main__":
    unittest.main()
