"""Fixed native-Git qualification, called only inside the gated MXC kernel."""
from pathlib import Path
import os
import subprocess


def exercise():
    root = Path(__file__).parent
    scratch = Path.cwd()
    executable = root / "git/bin/git.exe"
    hooks = scratch / "empty-hooks"
    hooks.mkdir()
    environment = {**os.environ, "PATH": ""}

    def git(*arguments, cwd=scratch, expected=True):
        command = [str(executable), "-c", "core.hooksPath=" + str(hooks),
                   "-c", "core.fsmonitor=false", "-c", "commit.gpgSign=false",
                   "-c", "gc.auto=0", "-c", "maintenance.auto=false", *arguments]
        result = subprocess.run(command, cwd=cwd, env=environment, stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=15)
        if expected and result.returncode:
            raise RuntimeError("Native Git failed: " + repr(arguments) + ": " + result.stderr[:8192].decode(errors="replace"))
        if not expected and not result.returncode:
            raise AssertionError("Native Git unexpectedly allowed: " + repr(arguments))
        return result

    source = scratch / "source space & data"
    source.mkdir()
    git("init", "--initial-branch=main", str(source))
    git("config", "user.name", "Helios Qualification", cwd=source)
    git("config", "user.email", "runtime-qualification@invalid.local", cwd=source)
    original = source / "example.txt"
    original.write_bytes(b"committed base\n")
    git("add", "example.txt", cwd=source)
    git("commit", "--no-verify", "-m", "qualification base", cwd=source)
    revision = git("rev-parse", "HEAD", cwd=source).stdout.decode().strip()
    assert len(revision) == 40
    original.write_bytes(b"uncommitted source changes\n")

    for label, location in [("local-copy", str(source)), ("file-url-copy", source.as_uri())]:
        private = scratch / label
        git("clone", "--no-local", "--no-hardlinks", "--no-checkout", location, str(private))
        git("checkout", "--detach", revision, cwd=private)
        assert (private / "example.txt").read_bytes() == b"committed base\n"
        assert (private / ".git").is_dir()
        assert not (private / ".git/objects/info/alternates").exists()
        assert all(p.stat().st_nlink == 1 for p in private.rglob("*") if p.is_file())
        (private / "example.txt").write_bytes(b"contained edit\n")
        patch = git("diff", "--binary", "--", "example.txt", cwd=private).stdout
        assert b"+contained edit" in patch and b"-committed base" in patch
        patch_file = scratch / (label + ".patch")
        patch_file.write_bytes(patch)
        git("checkout", "--", "example.txt", cwd=private)
        git("apply", "--check", str(patch_file), cwd=private)
        git("apply", str(patch_file), cwd=private)
        assert (private / "example.txt").read_bytes() == b"contained edit\n"
    assert original.read_bytes() == b"uncommitted source changes\n"
    forbidden = git("-c", "protocol.file.allow=never", "clone", "--no-local", str(source), str(scratch / "forbidden"), expected=False)
    assert b"not allowed" in forbidden.stderr
    git("clone", "--no-local", "--upload-pack=unapproved-custom-helper", str(source), str(scratch / "custom-helper"), expected=False)
    git("-c", "alias.unapproved=!echo ambient-shell", "unapproved", expected=False)
    print("HELIOS_NATIVE_GIT_PRIVATE_CLONES_DIFF_APPLY_OK", flush=True)
