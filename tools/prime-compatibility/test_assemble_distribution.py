import hashlib
import json
from pathlib import Path
import stat
import tempfile
import unittest
import zipfile

from assemble_distribution import assemble


def pin(data):
    return {"size": len(data), "sha256": hashlib.sha256(data).hexdigest()}


class DistributionTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.manifest = self.root / "manifest.json"
        self.lock = self.root / "distribution.json"
        self.output = self.root / "prepared"
        self.archive = self.root / "overlay.zip"

    def inputs(self, entries=None, files=None):
        with zipfile.ZipFile(self.archive, "w") as archive:
            for name, data in entries or [("module.py", b"qualified")]:
                archive.writestr(name, data)
        self.manifest.write_text(json.dumps({"files": files or {"Lib/module.py": pin(b"qualified")}}))
        self.distribution = {
            "schemaVersion": 1,
            "manifestSha256": pin(self.manifest.read_bytes())["sha256"],
            "archives": [{"source": "overlay.zip", "prefix": "Lib/",
                          **pin(self.archive.read_bytes()), "files": ["Lib/module.py"]}],
            "sources": {},
        }
        self.write_lock()

    def write_lock(self):
        self.lock.write_text(json.dumps(self.distribution))

    def run_assembly(self):
        assemble(self.root, self.manifest, self.lock, self.output, self.root / "cache", offline=True)

    def test_assembles_exact_pinned_files_without_native_build_caches(self):
        self.inputs()
        (self.root / "resource.py").write_bytes(b"resource")
        manifest = json.loads(self.manifest.read_text())
        manifest["files"]["kernel.py"] = pin(b"resource")
        self.manifest.write_text(json.dumps(manifest))
        self.distribution["manifestSha256"] = pin(self.manifest.read_bytes())["sha256"]
        self.distribution["sources"] = {"kernel.py": "resource.py"}
        self.write_lock()
        self.run_assembly()
        self.assertEqual((self.output / "Lib/module.py").read_bytes(), b"qualified")
        self.assertEqual((self.output / "kernel.py").read_bytes(), b"resource")

    def test_changed_archive_and_missing_member_never_publish_partial_package(self):
        self.inputs()
        self.archive.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "Changed"):
            self.run_assembly()
        self.assertFalse(self.output.exists())
        self.inputs(entries=[("other.py", b"qualified")])
        with self.assertRaisesRegex(ValueError, "Missing"):
            self.run_assembly()
        self.assertFalse(self.output.exists())

    def test_rejects_unsafe_and_linked_members_even_when_unselected(self):
        link = zipfile.ZipInfo("link")
        link.create_system = 3
        link.external_attr = (stat.S_IFLNK | 0o777) << 16
        for member in ("../escape", "C:/drive", "NUL.txt", "module.py.", link):
            with self.subTest(member=member):
                self.inputs(entries=[("module.py", b"qualified"), (member, b"unsafe")])
                with self.assertRaises(ValueError):
                    self.run_assembly()
                self.assertFalse(self.output.exists())

    def test_manifest_identity_and_complete_unique_assignments_are_required(self):
        self.inputs()
        self.distribution["manifestSha256"] = "0" * 64
        self.write_lock()
        with self.assertRaisesRegex(ValueError, "manifest"):
            self.run_assembly()
        self.inputs(files={"Lib/module.py": pin(b"qualified"), "missing.dll": pin(b"missing")})
        with self.assertRaisesRegex(ValueError, "assignment"):
            self.run_assembly()
        self.assertFalse(self.output.exists())

    def test_rejects_case_aliases_and_modified_member_bytes(self):
        self.inputs(entries=[("module.py", b"qualified"), ("MODULE.py", b"changed")])
        with self.assertRaisesRegex(ValueError, "alias"):
            self.run_assembly()
        self.inputs(entries=[("module.py", b"different")])
        with self.assertRaisesRegex(ValueError, "Changed"):
            self.run_assembly()
        self.assertFalse(self.output.exists())

    def test_missing_offline_archive_and_existing_output_are_not_replaced(self):
        self.inputs()
        archive = self.distribution["archives"][0]
        del archive["source"]
        archive["url"] = "https://www.python.org/pinned.zip"
        self.write_lock()
        with self.assertRaisesRegex(ValueError, "offline cache"):
            self.run_assembly()
        self.assertFalse(self.output.exists())
        self.inputs()
        self.output.mkdir()
        (self.output / "existing").write_bytes(b"keep")
        with self.assertRaisesRegex(ValueError, "existing"):
            self.run_assembly()
        self.assertEqual((self.output / "existing").read_bytes(), b"keep")


if __name__ == "__main__":
    unittest.main()
