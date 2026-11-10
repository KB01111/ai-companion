"""Preparation regressions. Every subprocess is replaced; no host Git is executed."""
from pathlib import Path
import contextlib
import io
import os
import stat
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

SOURCE = Path("src-tauri/src/agent/prime/checkout_prepare.py")


class Child:
    def __init__(self, stdout=b""):
        self.stdout = io.BytesIO(stdout)
        self.stderr = io.BytesIO()

    def wait(self, timeout):
        return 0


class Tests(unittest.TestCase):
    def setUp(self):
        self.module = {}
        exec(compile(SOURCE.read_text(encoding="utf-8"), str(SOURCE), "exec"), self.module)

    def setup_tree(self, root):
        source, target, scratch = [root / name for name in ("source", "target", "scratch")]
        for path in (source, target, scratch, source / "objects", source / "refs", source / "refs/heads"):
            path.mkdir()
        (source / "HEAD").write_text("ref: refs/heads/main\n")
        (source / "refs/heads/main").write_text("a" * 40 + "\n")
        (source / "config").write_text("[filter dangerous]\nrequired = true\n")
        return {"source": str(source), "target": str(target), "scratch": str(scratch)}

    @staticmethod
    def fast_stat_without_links(original):
        def inspect(path, *args, **kwargs):
            metadata = original(path, *args, **kwargs)
            if stat.S_ISREG(metadata.st_mode):
                return SimpleNamespace(st_mode=metadata.st_mode, st_size=metadata.st_size,
                                       st_nlink=0, st_file_attributes=getattr(metadata, "st_file_attributes", 0))
            return metadata
        return inspect

    def test_path_stat_missing_link_count_uses_real_open_handle_without_copying_source_config(self):
        with tempfile.TemporaryDirectory() as directory:
            payload = self.setup_tree(Path(directory))
            target = Path(payload["target"])
            calls = []

            def command(argv, **options):
                calls.append((argv, options))
                if "rev-parse" in argv:
                    return Child(b"a" * 40 + b"\n")
                if "ls-tree" in argv:
                    return Child(b"100644 blob " + b"b" * 40 + b"\tfile.txt\0")
                if "pack-objects" in argv:
                    self.assertEqual(options["stdin"].read(), b"a" * 40 + b"\n")
                    return Child(b"PACK-fixture")
                if "index-pack" in argv:
                    self.assertEqual(options["stdin"].read(), b"PACK-fixture")
                    return Child(b"pack-fixture\n")
                (target / "file.txt").write_text("committed\n")
                return Child()

            original = os.lstat
            output = io.StringIO()
            with patch.object(os, "lstat", side_effect=self.fast_stat_without_links(original)), \
                    patch("subprocess.Popen", side_effect=command), contextlib.redirect_stdout(output):
                self.module["_prepare_checkout"](payload)
            self.assertEqual(len(calls), 5)
            self.assertIn('"uncommittedChangesIncluded":false', output.getvalue())
            self.assertNotIn("dangerous", (target / ".git/config").read_text())
            self.assertEqual(Path(calls[0][1]["env"]["GIT_CONFIG_GLOBAL"]).name, "helios-empty.gitconfig")

    def test_actual_hardlink_is_rejected_even_when_fast_path_stat_omits_link_count(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            payload = self.setup_tree(root)
            os.link(Path(payload["source"]) / "HEAD", root / "linked-head")
            original = os.lstat
            with patch.object(os, "lstat", side_effect=self.fast_stat_without_links(original)), \
                    patch("subprocess.Popen") as command:
                with self.assertRaisesRegex(ValueError, "linked or special"):
                    self.module["_prepare_checkout"](payload)
            command.assert_not_called()


if __name__ == "__main__":
    unittest.main()
