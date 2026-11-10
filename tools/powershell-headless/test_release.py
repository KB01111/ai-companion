import io
import json
from pathlib import Path
import stat
import unittest
from unittest import mock
import zipfile

import release


class ReleaseVerificationTests(unittest.TestCase):
    def test_rejects_traversal_windows_aliases_and_absolute_paths(self):
        for name in ("../outside", "/outside", "C:/outside", "folder\\outside", "file:stream",
                     "folder/./file", "folder//file", "CON.txt", "file.", "file ", "bad\x00name"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                release.validate_members([zipfile.ZipInfo(name)])

    def test_rejects_links_and_special_entries(self):
        for attributes in ((stat.S_IFLNK | 0o777) << 16, (stat.S_IFIFO | 0o600) << 16, 0x400):
            item = zipfile.ZipInfo("file")
            item.external_attr = attributes
            with self.subTest(attributes=attributes), self.assertRaises(ValueError):
                release.validate_members([item])

    def test_rejects_case_aliases_and_file_directory_collisions(self):
        for names in (("file", "FILE"), ("folder/a", "Folder/b"), ("folder", "folder/a"),
                      ("folder/a", "folder"), ("file", "file")):
            with self.subTest(names=names), self.assertRaises(ValueError):
                release.validate_members([zipfile.ZipInfo(name) for name in names])

    def test_rejects_oversized_or_encrypted_entries(self):
        large = zipfile.ZipInfo("large")
        large.file_size = release.MAX_FILE + 1
        encrypted = zipfile.ZipInfo("encrypted")
        encrypted.flag_bits = 1
        for item in (large, encrypted):
            with self.subTest(name=item.filename), self.assertRaises(ValueError):
                release.validate_members([item])

    def test_accepts_plain_archive_and_hashes_extracted_bytes(self):
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as archive:
            archive.writestr("folder/", b"")
            archive.writestr("folder/file", b"verified bytes")
        data.seek(0)
        with zipfile.ZipFile(data) as archive:
            members = release.validate_members(archive.infolist())
            output = io.BytesIO()
            entry = release.hash_zip_member(archive, members[1][0], output)
            self.assertEqual(output.getvalue(), b"verified bytes")
            self.assertEqual(entry["size"], 14)
            self.assertEqual(entry["sha256"], release.hashlib.sha256(b"verified bytes").hexdigest())

    def test_published_hash_must_be_unique_and_pinned(self):
        good = release.ARCHIVE_SHA256 + " *" + release.ARCHIVE
        self.assertEqual(release.published_archive_hash(good), release.ARCHIVE_SHA256)
        for text in (good + "\n" + good, "0" * 64 + " *" + release.ARCHIVE, ""):
            with self.assertRaises(ValueError):
                release.published_archive_hash(text)

    def test_failed_archive_verification_precedes_any_extraction(self):
        base = mock.Mock()
        with mock.patch.object(release, "BASE", base), mock.patch.object(release, "verify_downloads", side_effect=ValueError("hash mismatch")):
            with self.assertRaisesRegex(ValueError, "hash mismatch"):
                release.prepare()
        base.exists.assert_not_called()
        base.mkdir.assert_not_called()

    def test_editable_receipt_cannot_bless_a_modified_base(self):
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as archive:
            archive.writestr("file", b"publisher bytes")
        data.seek(0)
        forged = {"file": {"size": 15, "sha256": "0" * 64}}
        with zipfile.ZipFile(data) as archive, mock.patch.object(release, "verify_downloads"), \
                mock.patch.object(release.zipfile, "ZipFile", return_value=archive), \
                mock.patch.object(Path, "read_text", return_value=json.dumps(forged)), \
                mock.patch.object(release, "tree_manifest", return_value=forged):
            with self.assertRaisesRegex(ValueError, "inventory/hash mismatch"):
                release.verify_base()

    def test_missing_base_receipt_has_no_fallback(self):
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as archive:
            archive.writestr("file", b"publisher bytes")
        data.seek(0)
        with zipfile.ZipFile(data) as archive, mock.patch.object(release, "verify_downloads"), \
                mock.patch.object(release.zipfile, "ZipFile", return_value=archive), \
                mock.patch.object(Path, "read_text", side_effect=FileNotFoundError("missing receipt")):
            with self.assertRaises(FileNotFoundError):
                release.verify_base()


if __name__ == "__main__":
    unittest.main()
