#!/usr/bin/env python3
"""engine/scripts/check-driver-version.py: which DriverVer may ship with a catalog of ours."""

import contextlib
import importlib.util
import io
import os
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../../engine/scripts/check-driver-version.py")
spec = importlib.util.spec_from_file_location("check_driver_version", SCRIPT)
cdv = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cdv)


class Version(unittest.TestCase):
    def run_check(self, driver, driver_ver, catalog=b"signed by us", encoding="utf-8"):
        """(exit status, output) for a package with this DriverVer line; None leaves it out"""
        name = cdv.SHIPPED[driver][0]
        line = "" if driver_ver is None else f"DriverVer = {driver_ver} ; date,version\r\n"
        inf = f"[Version]\r\nClass=Display\r\n{line}[Strings]\r\nDriverVer=1\r\n".encode(encoding)
        with tempfile.TemporaryDirectory() as folder:
            for suffix, data in ((".inf", inf), (".cat", catalog)):
                with open(os.path.join(folder, name + suffix), "wb") as f:
                    f.write(data)
            out = io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
                return cdv.main([driver, folder]), out.getvalue()

    def test_newer_ships(self):
        self.assertEqual(self.run_check("display", "12/22/2026,1.6.4.1")[0], 0)
        self.assertEqual(self.run_check("display", "12/22/2026, 1.6.5.0", encoding="utf-16")[0], 0)

    def test_shipped_version_is_refused(self):
        for driver, (_, shipped, _) in cdv.SHIPPED.items():
            if shipped is None:
                continue
            code, out = self.run_check(driver, shipped)
            self.assertEqual(code, 1, driver)
            self.assertIn("would keep its old driver", out)

    def test_same_version_with_a_newer_date_is_refused(self):
        self.assertEqual(self.run_check("display", "12/22/2026,1.6.4.0")[0], 1)

    def test_older_date_is_refused(self):
        self.assertEqual(self.run_check("display", "10/03/2026,1.6.4.1")[0], 1)

    def test_versions_compare_as_numbers(self):
        self.assertEqual(self.run_check("display", "12/22/2026,1.6.3.10")[0], 1)

    def test_a_first_driver_ships(self):
        self.assertEqual(self.run_check("gamepad", "12/22/2026,0.1.10.1")[0], 0)
        self.assertEqual(self.run_check("gamepad", "12/22/2026,0.1.10")[0], 2)

    def test_the_release_s_own_catalog_ships(self):
        name, shipped, _ = cdv.SHIPPED["display"]
        saved = dict(cdv.SHIPPED)
        self.addCleanup(cdv.SHIPPED.update, saved)
        cdv.SHIPPED["display"] = (name, shipped, cdv.hashlib.sha256(b"release").hexdigest())
        self.assertEqual(self.run_check("display", shipped, b"release")[0], 0)

    def test_unreadable(self):
        self.assertEqual(self.run_check("display", None)[0], 2)
        self.assertEqual(self.run_check("display", "13/40/2026,1.6.4.1")[0], 2)
        self.assertEqual(self.run_check("display", "12/22/2026,1.6.4")[0], 2)
        with contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(cdv.main(["display", "/nonexistent"]), 2)
            self.assertEqual(cdv.main(["other", "."]), 2)


if __name__ == "__main__":
    unittest.main()
