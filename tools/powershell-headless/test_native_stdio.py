"""The source recipe must reject inputs outside its reviewed patch/lock set."""
from contextlib import ExitStack
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

import build_native_stdio as recipe


class SourceIdentityTests(unittest.TestCase):
    def setUp(self):
        self.stack = ExitStack()
        self.addCleanup(self.stack.close)
        root = Path(self.stack.enter_context(tempfile.TemporaryDirectory(prefix="helios-pwsh-test-")))
        self.source = root / "source"
        self.source.mkdir()
        here = root / "recipe"
        here.mkdir()
        self.git("init", "--quiet")
        for relative in recipe.CHANGED:
            path = self.source / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("original\n", encoding="utf-8")
        (self.source / "another.cs").write_text("untouched\n", encoding="utf-8")
        self.git("add", ".")
        self.git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid",
                 "commit", "--quiet", "-m", "source")
        revision = self.git("rev-parse", "HEAD").decode().strip()
        self.git("tag", recipe.TAG)
        patch = here / "source.patch"
        patch.write_text("".join(
            f"--- a/{relative}\n+++ b/{relative}\n@@ -1 +1 @@\n-original\n+reviewed\n"
            for relative in recipe.CHANGED), encoding="utf-8")
        self.git("apply", str(patch))
        for index in range(10):
            path = here / f"nuget-locks/project{index}/packages.lock.json"
            path.parent.mkdir(parents=True)
            path.write_text("{}\n", encoding="utf-8")
            target = self.source / path.relative_to(here / "nuget-locks")
            target.parent.mkdir(parents=True)
            target.write_bytes(path.read_bytes())
        for name, value in {"SOURCE": self.source, "HERE": here, "PATCH": patch, "COMMIT": revision}.items():
            self.stack.enter_context(mock.patch.object(recipe, name, value))

    def git(self, *args):
        return subprocess.check_output(["git", "-c", "core.autocrlf=false", *args], cwd=self.source)

    def test_accepts_only_exact_reconstructed_patch_and_lock_inputs(self):
        self.assertEqual(len(recipe.source_identity()["nuget_locks"]), 10)

    def test_reverse_applicable_patch_does_not_authorize_additional_edits(self):
        path = self.source / recipe.CHANGED[0]
        path.write_text("reviewed\nunreviewed\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "differs from reviewed patch"):
            recipe.source_identity()

    def test_rejects_other_tracked_and_untracked_source_inputs(self):
        path = self.source / "another.cs"
        path.write_text("changed\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "tracked PowerShell source modifications"):
            recipe.source_identity()
        path.write_text("untouched\n", encoding="utf-8")
        (self.source / "injected.cs").write_text("unreviewed\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "untracked PowerShell build inputs"):
            recipe.source_identity()


if __name__ == "__main__":
    unittest.main()
