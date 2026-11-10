from pathlib import Path
import stat
import tempfile
import unittest
import zipfile

from prepare_runtime import copy, copy_manifest, digest, wheel


class WheelExtractionTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)

    def extract(self, entries):
        source = self.root / "package.whl"
        with zipfile.ZipFile(source, "w") as archive:
            for entry, contents in entries:
                archive.writestr(entry, contents)
        wheel(source, self.root / "payload")

    def test_rejects_escaping_paths_before_writing_outside_payload(self):
        for name in ("../outside", "/absolute", "C:/drive"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.extract([(name, b"untrusted")])
        self.assertFalse((self.root / "outside").exists())

    def test_rejects_backslashes_in_untrusted_archive_headers(self):
        entry = zipfile.ZipInfo("sub/file")
        # A real foreign archive can contain this even though ZipInfo's
        # Windows constructor normalizes ordinary string input to slash.
        entry.filename = "sub\\file"
        with self.assertRaises(ValueError):
            self.extract([(entry, b"untrusted")])

    def test_rejects_symlink_entries(self):
        entry = zipfile.ZipInfo("module.py")
        entry.create_system = 3
        entry.external_attr = (stat.S_IFLNK | 0o777) << 16
        with self.assertRaises(ValueError):
            self.extract([(entry, b"../../outside")])

    def test_rejects_case_aliased_entries(self):
        with self.assertRaises(ValueError):
            self.extract([("module.py", b"original"), ("MODULE.py", b"replacement")])

    def test_rejects_normalized_and_windows_aliases(self):
        for name in ("./module.py", "pkg//module.py", "module.py.", "module.py ", "NUL.txt"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                entry = zipfile.ZipInfo("safe")
                entry.filename = name
                self.extract([(entry, b"untrusted")])


class NativePromotionTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.source = self.root / "inputs"
        self.source.mkdir()
        self.input = self.source / "module.dll"
        self.input.write_bytes(b"qualified")
        self.expected = {"size": 9, "sha256": digest(self.input)}

    def test_both_native_receipts_cannot_escape_source_or_destination(self):
        outside = self.root / "outside"
        outside.write_bytes(b"untouched")
        for component in ("pywin32", "git"):
            target = self.root / component / "package"
            for name in ("../../outside", "C:/outside", "module.dll:stream", "sub\\file", "./module.dll"):
                with self.subTest(component=component, name=name), self.assertRaises(ValueError):
                    copy_manifest(self.source, target, {name: self.expected}, {"module.dll": self.expected})
            self.assertFalse(target.exists())
        self.assertEqual(outside.read_bytes(), b"untouched")

    def test_changed_binary_and_forged_adjacent_receipt_cannot_promote(self):
        self.input.write_bytes(b"untrusted")
        forged = {"size": 9, "sha256": digest(self.input)}
        for receipt in (self.expected, forged):
            with self.subTest(receipt=receipt), self.assertRaises(ValueError):
                copy_manifest(self.source, self.root / "package", {"module.dll": receipt},
                              {"module.dll": self.expected})
        self.assertFalse((self.root / "package/module.dll").exists())

    def test_native_overlay_hash_is_checked_before_promotion(self):
        self.input.write_bytes(b"untrusted")
        with self.assertRaises(ValueError):
            copy(self.input, self.root / "package/module.dll", self.expected)
        self.assertFalse((self.root / "package/module.dll").exists())


if __name__ == "__main__":
    unittest.main()
