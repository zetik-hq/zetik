# Part of Zetik Print Connector for ERPNext (Frappe). See LICENSE file for details.
# SPDX-License-Identifier: GPL-3.0-or-later

from __future__ import annotations

import gzip
import hashlib
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[3]
PACKAGER_SCRIPT = REPO_ROOT / "scripts" / "package-erpnext-addon.py"
DETERMINISTIC_MTIME = 1767225600  # 2026-01-01T00:00:00Z


class TestErpNextPackagerDeterminism(unittest.TestCase):
    def test_packager_script_exists(self) -> None:
        self.assertTrue(PACKAGER_SCRIPT.is_file(), f"Missing {PACKAGER_SCRIPT}")

    def test_produces_byte_reproducible_tar_gz_matching_download_center(self) -> None:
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

            archives_a = sorted(out_a.glob("*.tar.gz"))
            archives_b = sorted(out_b.glob("*.tar.gz"))
            self.assertEqual(len(archives_a), 1)
            self.assertEqual([p.name for p in archives_a], [p.name for p in archives_b])

            archive_a = archives_a[0]
            archive_b = archives_b[0]
            self.assertRegex(
                archive_a.name,
                r"^erpnext_zetik_print-\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?\.tar\.gz$",
            )
            self.assertEqual(
                hashlib.sha512(archive_a.read_bytes()).hexdigest(),
                hashlib.sha512(archive_b.read_bytes()).hexdigest(),
                "ERPNext .tar.gz archive must be byte-for-byte reproducible",
            )

            # Verify gzip header mtime is deterministic (bytes 4..8 little-endian uint32).
            raw_bytes = archive_a.read_bytes()
            self.assertEqual(raw_bytes[:2], b"\x1f\x8b")
            gzip_mtime = int.from_bytes(raw_bytes[4:8], "little")
            self.assertEqual(gzip_mtime, DETERMINISTIC_MTIME)

            with archive_a.open("rb") as raw_fh, gzip.GzipFile(fileobj=raw_fh, mode="rb") as gz:
                with tarfile.open(fileobj=gz, mode="r:") as tf:
                    members = tf.getmembers()
                    names = [m.name for m in members]
                    self.assertEqual(names, sorted(names), "Tar entries must be sorted deterministically")
                    self.assertIn("erpnext_zetik_print/LICENSE", names)
                    self.assertIn("erpnext_zetik_print/pyproject.toml", names)
                    self.assertIn("erpnext_zetik_print/erpnext_zetik_print/__init__.py", names)
                    self.assertIn("erpnext_zetik_print/erpnext_zetik_print/hooks.py", names)

                    for m in members:
                        self.assertTrue(m.name.startswith("erpnext_zetik_print/"))
                        self.assertNotIn("/tests/", m.name)
                        self.assertNotIn("/tests_js/", m.name)
                        self.assertNotIn("/.github/", m.name)
                        self.assertNotIn("__pycache__", m.name)
                        self.assertFalse(m.name.endswith(".pyc"))
                        self.assertEqual(m.uid, 0)
                        self.assertEqual(m.gid, 0)
                        self.assertEqual(m.uname, "")
                        self.assertEqual(m.gname, "")
                        self.assertEqual(m.mtime, DETERMINISTIC_MTIME)

    def test_version_override_stamps_archive_name_and_init_without_mutating_source(self) -> None:
        init_src = REPO_ROOT / "addons" / "erpnext_zetik_print" / "erpnext_zetik_print" / "__init__.py"
        original_init = init_src.read_text(encoding="utf-8")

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

            expected = out_dir / "erpnext_zetik_print-1.0.0.tar.gz"
            self.assertTrue(expected.is_file(), f"Expected {expected}")

            with tarfile.open(expected, mode="r:gz") as tf:
                init_member = tf.extractfile("erpnext_zetik_print/erpnext_zetik_print/__init__.py")
                self.assertIsNotNone(init_member)
                assert init_member is not None
                packaged_init = init_member.read().decode("utf-8")
                self.assertIn('__version__ = "1.0.0"', packaged_init)

        # Source tree must remain untouched.
        self.assertEqual(init_src.read_text(encoding="utf-8"), original_init)


class TestAddonStaysCommunity(unittest.TestCase):
    # Lives here because this file is not exported to the public mirror, whose leakage gate
    # refuses the identifiers named below.
    def test_zero_reference_to_enterprise_zetik_erp_crate(self) -> None:
        addon_root = Path(__file__).resolve().parents[1]
        for path in addon_root.rglob("*"):
            if not path.is_file() or path == Path(__file__).resolve() or "__pycache__" in path.parts:
                continue
            text = path.read_text(encoding="utf-8", errors="ignore")
            self.assertNotIn("zetik-erp", text, f"Unexpected enterprise reference in {path}")
            self.assertNotIn("zetik_erp", text, f"Unexpected enterprise reference in {path}")


if __name__ == "__main__":
    unittest.main()
