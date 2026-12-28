"""Regression coverage for parsing PE module inventories."""

import unittest

from verify_runtime import pe_imports


class PeImportsTests(unittest.TestCase):
    def test_ordinary_imports(self):
        dump = """  Image has the following dependencies:

    kernel32.dll
    unknown module.ocx

  Summary
"""
        self.assertEqual(pe_imports(dump, 0), ({"kernel32.dll", "unknown module.ocx"}, set()))
        with self.assertRaises(RuntimeError):
            pe_imports(dump, 256)

    def test_delay_load_imports(self):
        dump = """  Image has the following dependencies:

    kernel32.dll

  Image has the following delay load dependencies:

    api-ms-win-core-synch-l1-2-0.dll
    Vendor Runtime.dll

  Summary
"""
        self.assertEqual(pe_imports(dump, 256),
                         ({"kernel32.dll"}, {"api-ms-win-core-synch-l1-2-0.dll", "vendor runtime.dll"}))
        with self.assertRaises(RuntimeError):
            pe_imports(dump, 0)
