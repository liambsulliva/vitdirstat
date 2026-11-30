#!/usr/bin/env python3
"""Host tests for the file operation suite's card listing: which entries it
compares, and the check that a skipped file was never written by the app.
No Vita needed.

Usage: python3 test/test_e2e_fileops.py
"""

import os
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import e2e_fileops as ef  # noqa: E402

BEFORE = [
    "drwxr-xr-x 1 vita vita 0 Nov 30 09:00 VitDirStat",
    "-rw-r--r-- 1 vita vita 214433 Nov 30 16:42 vitadb.json",
    "-rw-r--r-- 1 vita vita 12 Nov 30 09:00 notes.txt",
    "vita: via lan (10.0.0.1)",
]


class Listing(unittest.TestCase):
    def test_entry_path(self):
        self.assertEqual(ef.entry_path("ux0:data", BEFORE[1]), "ux0:data/vitadb.json")
        self.assertEqual(ef.entry_path("ux0:", "drwxr-xr-x 1 vita vita 0 Nov 30 09:00 data"), "ux0:data")
        self.assertEqual(ef.entry_path("ux0:data", "-rw-r--r-- 1 vita vita 3 Nov 30 09:00 a name.txt"), "ux0:data/a name.txt")

    def test_another_apps_rewrite_is_not_a_change(self):
        # Run 1 on device: VitaDB refreshed vitadb.json an hour on.
        after = [l.replace("16:42", "17:42") for l in BEFORE]
        self.assertEqual(ef.kept("ux0:data", BEFORE), ef.kept("ux0:data", after))

    def test_the_same_name_elsewhere_still_counts(self):
        before = ["-rw-r--r-- 1 vita vita 5 Nov 30 09:00 vitadb.json"]
        after = ["-rw-r--r-- 1 vita vita 6 Nov 30 10:00 vitadb.json"]
        self.assertNotEqual(ef.kept("uma0:", before), ef.kept("uma0:", after))

    def test_other_changes_still_count(self):
        after = BEFORE[:2] + ["-rw-r--r-- 1 vita vita 13 Nov 30 10:00 notes.txt"]
        self.assertNotEqual(ef.kept("ux0:data", BEFORE), ef.kept("ux0:data", after))

    def test_a_dry_run_write_to_a_skipped_file_fails(self):
        log = [
            "[ 10.000] dry run: Delete ux0:data/sample.iso (1 bytes, 1 files) to None: Pending",
            "[ 11.000] dry run: remove ux0:data/vitadb.json",
        ]
        self.assertEqual(ef.writes_to(log, ef.OTHER_APPS), [log[1]])
        self.assertEqual(ef.writes_to(log[:1], ef.OTHER_APPS), [])


if __name__ == "__main__":
    unittest.main()
