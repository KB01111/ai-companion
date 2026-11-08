"""Fixed host preparation program, executed once in a dedicated offline MXC Job.

Only Git objects and references are read from the source. Its working files,
configuration, hooks, alternates, credentials and executable filters are never copied.
"""
import base64
import contextlib
import hashlib
import json
import os
import re
import stat
import subprocess
import sys
import threading
import time


def _prepare_checkout(payload):
    source = payload["source"]
    target = payload["target"]
    scratch = payload["scratch"]
    deadline = time.monotonic() + 50
    total = 0
    files = 0

    def plain(path, directory=False):
        metadata = os.lstat(path)
        # Windows' path-based fast stat can omit the link count inside MXC.
        # Require the full opened-handle information; zero is never accepted.
        if not directory and stat.S_ISREG(metadata.st_mode) and not (getattr(metadata, "st_file_attributes", 0) & 0x400):
            with open(path, "rb") as opened:
                metadata = os.fstat(opened.fileno())
        if (getattr(metadata, "st_file_attributes", 0) & 0x400
                or stat.S_ISLNK(metadata.st_mode)
                or (not directory and (not stat.S_ISREG(metadata.st_mode) or metadata.st_nlink != 1))
                or (directory and not stat.S_ISDIR(metadata.st_mode))):
            raise ValueError("Repository preparation refuses linked or special objects: "
                             + os.path.relpath(path, source) + "; mode=" + oct(metadata.st_mode)
                             + "; links=" + str(metadata.st_nlink) + "; attributes="
                             + str(getattr(metadata, "st_file_attributes", 0)))
        return metadata

    def copy_file(path, destination):
        nonlocal total, files
        metadata = plain(path)
        total += metadata.st_size
        files += 1
        if metadata.st_size > 128 * 1024 * 1024 or total > 512 * 1024 * 1024 or files > 100000:
            raise ValueError("Repository object copy exceeds the preparation limit")
        if time.monotonic() >= deadline:
            raise TimeoutError("Repository preparation exceeded its time limit")
        os.makedirs(os.path.dirname(destination), exist_ok=True)
        with open(path, "rb") as incoming, open(destination, "xb") as outgoing:
            remaining = metadata.st_size
            while remaining:
                chunk = incoming.read(min(65536, remaining))
                if not chunk:
                    raise ValueError("Repository object changed during preparation")
                outgoing.write(chunk)
                remaining -= len(chunk)
            if incoming.read(1):
                raise ValueError("Repository object changed during preparation")

    def walk(root):
        plain(root, directory=True)
        for parent, directories, names in os.walk(root, followlinks=False):
            for name in directories:
                plain(os.path.join(parent, name), directory=True)
            for name in sorted(names):
                if not name.endswith(".lock"):
                    path = os.path.join(parent, name)
                    plain(path)
                    yield path, os.path.relpath(path, root)

    def references():
        result = []
        for name in ("HEAD", "packed-refs"):
            path = os.path.join(source, name)
            if os.path.lexists(path):
                result.append((path, name))
        refs = os.path.join(source, "refs")
        if os.path.lexists(refs):
            result.extend((path, os.path.join("refs", relative)) for path, relative in walk(refs))
        result.sort(key=lambda item: item[1])
        digest = hashlib.sha256()
        count = 0
        for path, name in result:
            metadata = plain(path)
            count += metadata.st_size
            if count > 4 * 1024 * 1024 or len(result) > 20000:
                raise ValueError("Repository reference copy exceeds the preparation limit")
            with open(path, "rb") as incoming:
                body = incoming.read(metadata.st_size + 1)
            if len(body) != metadata.st_size:
                raise ValueError("Repository references changed during preparation")
            digest.update(name.encode("utf-8") + b"\0" + body + b"\0")
        return result, digest.digest()

    plain(source, directory=True)
    plain(target, directory=True)
    if os.listdir(target):
        raise ValueError("Private checkout target must be empty")
    if os.path.lexists(os.path.join(source, "objects", "info", "alternates")):
        raise ValueError("Shared Git object stores require a standalone repository")
    refs, reference_hash = references()
    def create_gitdir(path, bare):
        os.mkdir(path)
        os.mkdir(os.path.join(path, "refs"))
        os.mkdir(os.path.join(path, "objects"))
        with open(os.path.join(path, "config"), "x", encoding="utf-8") as config:
            config.write("[core]\nrepositoryformatversion = 0\nbare = " + ("true" if bare else "false")
                         + "\nlogallrefupdates = false\nautocrlf = false\nsymlinks = false\n")

    # This temporary store is discarded before any model receives the checkout.
    # Source stores can include staged blobs, stash refs and unreachable objects.
    staging = os.path.join(scratch, "repository")
    create_gitdir(staging, True)
    for path, relative in refs:
        copy_file(path, os.path.join(staging, relative))
    objects = os.path.join(source, "objects")
    for path, relative in walk(objects):
        copy_file(path, os.path.join(staging, "objects", relative))
    if references()[1] != reference_hash:
        raise ValueError("Repository HEAD changed; select the repository again")

    # The source config is never loaded. This new repository has no remote, hook,
    # alias, executable filter, signing helper or shared-object configuration.
    git = os.path.join(os.path.dirname(sys.executable), "git", "bin", "git.exe")
    env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
    env.update({"GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.path.join(os.path.dirname(git), "..", "helios-empty.gitconfig"),
                "GIT_CONFIG_COUNT": "0", "GIT_TERMINAL_PROMPT": "0", "GIT_ASKPASS": "",
                "GIT_OPTIONAL_LOCKS": "0", "GIT_NO_REPLACE_OBJECTS": "1",
                "GIT_ALLOW_PROTOCOL": "", "GIT_EXEC_PATH": os.path.dirname(git)})

    def run(args, limit=65536, input_path=None, output_path=None):
        with (open(input_path, "rb") if input_path else contextlib.nullcontext(subprocess.DEVNULL)) as incoming:
            process = subprocess.Popen([git, "--no-pager", "--no-optional-locks", "-c", "core.fsmonitor=false",
                                        "-c", "core.hooksPath=" + scratch, "-c", "core.autocrlf=false",
                                        "-c", "core.protectNTFS=true", "-c", "credential.helper=",
                                        "-C", target] + args,
                                       env=env, stdin=incoming,
                                       stdout=subprocess.PIPE, stderr=subprocess.PIPE, shell=False)
        kept = [bytearray(), bytearray()]
        retained = [0, 0]
        errors = []

        def drain(pipe, index, cap):
            try:
                with pipe, (open(output_path, "xb") if index == 0 and output_path else contextlib.nullcontext()) as outgoing:
                    while chunk := pipe.read(8192):
                        available = max(0, cap - retained[index])
                        data = chunk[:available]
                        retained[index] += len(data)
                        if outgoing:
                            outgoing.write(data)
                        else:
                            kept[index].extend(data)
                        if len(chunk) > available:
                            if not errors:
                                errors.append("Repository command output exceeded its limit")
            except Exception:
                errors.append("Repository command pipe failed")

        readers = [threading.Thread(target=drain, args=(process.stdout, 0, limit), daemon=True),
                   threading.Thread(target=drain, args=(process.stderr, 1, 16384), daemon=True)]
        for reader in readers:
            reader.start()
        try:
            status = process.wait(timeout=max(0.01, deadline - time.monotonic()))
        except subprocess.TimeoutExpired:
            process.kill()
            raise TimeoutError("Repository command exceeded the preparation time limit")
        for reader in readers:
            reader.join(timeout=1)
        if any(reader.is_alive() for reader in readers) or errors:
            raise ValueError("Repository command pipes did not complete within their limits")
        if status:
            raise ValueError("Managed Git could not prepare this committed repository")
        return bytes(kept[0])

    revision = run(["--git-dir=" + staging, "rev-parse", "--verify", "HEAD^{commit}"]).decode("ascii").strip()
    if not re.fullmatch("[0-9a-f]{40}", revision):
        raise ValueError("Repository HEAD is not a supported committed revision")
    tree = run(["--git-dir=" + staging, "ls-tree", "-r", "-z", "--full-tree", revision], 8 * 1024 * 1024)
    paths = []
    seen = set()
    reserved = {"CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"}
    reserved.update("COM" + str(i) for i in range(1, 10))
    reserved.update("LPT" + str(i) for i in range(1, 10))
    for entry in tree.split(b"\0"):
        if not entry:
            continue
        descriptor, path = entry.split(b"\t", 1)
        if descriptor.split(b" ", 1)[0] not in (b"100644", b"100755"):
            raise ValueError("Initial Coding checkout requires ordinary files; links and submodules are unsupported")
        path = path.decode("utf-8", "strict")
        parts = path.split("/")
        if (len(path) > 220 or any(not part or part in (".", "..") or part.lower() == ".git"
                                  or part.endswith((".", " ")) or part.split(".")[0].upper() in reserved
                                  or any(c in part for c in '\\:\0"<>|?*') or any(ord(c) < 32 for c in part)
                                  for part in parts)):
            raise ValueError("Committed tree contains an unsafe Windows path")
        normalized = path.casefold()
        if normalized in seen or len(paths) >= 20000:
            raise ValueError("Committed tree has colliding paths or exceeds the file limit")
        seen.add(normalized)
        paths.append(path)
    gitdir = os.path.join(target, ".git")
    create_gitdir(gitdir, False)
    with open(os.path.join(gitdir, "HEAD"), "x", encoding="ascii", newline="\n") as head:
        head.write(revision + "\n")
    revision_input = os.path.join(scratch, "selected-revision")
    with open(revision_input, "x", encoding="ascii", newline="\n") as selected:
        selected.write(revision + "\n")
    pack = os.path.join(scratch, "committed.pack")
    run(["--git-dir=" + staging, "-c", "pack.allowPackReuse=false", "pack-objects", "--revs", "--stdout",
         "--no-reuse-object", "--no-reuse-delta", "--no-use-bitmap-index"],
        512 * 1024 * 1024, input_path=revision_input, output_path=pack)
    run(["index-pack", "--stdin", "--strict"], input_path=pack)
    run(["-c", "core.symlinks=false", "reset", "--hard", revision])
    for path in paths:
        plain(os.path.join(target, *path.split("/")))
    print(json.dumps({"baseRevision": revision, "fileCount": len(paths),
                      "copiedObjectBytes": total, "uncommittedChangesIncluded": False}, separators=(",", ":")), flush=True)
