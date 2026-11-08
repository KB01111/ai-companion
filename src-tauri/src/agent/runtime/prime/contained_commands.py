"""Trusted one-shot wrapper. Only a fresh owned MXC kernel executes this module.

Request data selects managed identities and arguments, never executable paths,
environment values, credentials, Python imports or a mutable parent namespace.
"""
import base64
import hashlib
import json
import os
import stat
import subprocess
import sys
import threading

_helios_output_lock = threading.Lock()


def _helios_emit(value):
    with _helios_output_lock:
        print(json.dumps(value, separators=(",", ":")), flush=True)


def _helios_stream_bytes(name, data):
    # Only the execution thread owns the kernel's active output context.
    # Bound each frame independently of the total retained byte limit.
    for start in range(0, len(data), 8192):
        _helios_emit({"heliosContainedChunk": True, "stream": name,
                      "bytes": base64.b64encode(data[start:start + 8192]).decode("ascii")})


def _helios_process(payload, program, arguments, stream=True):
    root = os.path.dirname(sys.executable)
    paths = {"Python": sys.executable,
             "PowerShell": os.path.join(root, "powershell", "pwsh-headless.exe"),
             "Git": os.path.join(root, "git", "bin", "git.exe")}
    if program == "Python":
        arguments = ["-I", "-B"] + arguments
    if program == "PowerShell":
        arguments = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Mta"] + arguments
    if program == "Git":
        arguments = ["--no-pager", "--no-optional-locks", "-c", "core.fsmonitor=false",
                     "-c", "core.hooksPath=" + payload["scratch"], "-c", "core.pager=cat",
                     "-c", "diff.external=", "-c", "credential.helper="] + arguments
    env = dict(os.environ)
    for key in list(env):
        if key.upper().startswith("GIT_"):
            del env[key]
    env.update({"GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.path.join(root, "git", "helios-empty.gitconfig"),
                "GIT_CONFIG_COUNT": "0", "GIT_TERMINAL_PROMPT": "0",
                "GIT_ASKPASS": "", "GIT_OPTIONAL_LOCKS": "0"})
    caps = {"stdout": 65536, "stderr": 16384}
    kept = {"stdout": bytearray(), "stderr": bytearray()}
    truncated = [False]
    errors = []

    def drain(pipe, name):
        try:
            while True:
                chunk = pipe.read(8192)
                if not chunk:
                    break
                retained = chunk[:max(0, caps[name] - len(kept[name]))]
                kept[name].extend(retained)
                if len(retained) < len(chunk):
                    truncated[0] = True
        except Exception as error:
            errors.append("Contained pipe read failed: " + type(error).__name__)
            truncated[0] = True
        finally:
            pipe.close()

    process = subprocess.Popen([paths[program]] + arguments, cwd=payload["request"]["cwd"],
                               env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, shell=False)
    readers = [threading.Thread(target=drain, args=(process.stdout, "stdout"), daemon=True),
               threading.Thread(target=drain, args=(process.stderr, "stderr"), daemon=True)]
    for reader in readers:
        reader.start()
    timed_out = False
    status = None
    try:
        try:
            status = process.wait(timeout=payload["request"]["timeout_ms"] / 1000)
        except subprocess.TimeoutExpired:
            timed_out = True
            process.kill()
            status = process.wait(timeout=2)
    except Exception as error:
        # Return the bytes already drained even when no trustworthy exit code
        # could be observed. Rust still tears down the complete owned Job.
        errors.append("Contained process wait failed: " + type(error).__name__)
    for reader in readers:
        reader.join(timeout=2)
    blocked = any(reader.is_alive() for reader in readers)
    done = {"heliosContainedDone": True, "status": status, "timedOut": timed_out,
            "outputTruncated": truncated[0] or blocked,
            "error": "Contained command pipes did not drain" if blocked else (errors[0] if errors else None)}
    if stream:
        for name in ("stdout", "stderr"):
            _helios_stream_bytes(name, bytes(kept[name]))
    return done, bytes(kept["stdout"]), bytes(kept["stderr"])


def _helios_snapshot(payload):
    # This lane is available only after a separate host state-inspection decision.
    root = os.path.normcase(os.path.realpath(payload["request"]["cwd"]))
    pathspec = ["--", ".", ":(exclude).git", ":(exclude)node_modules", ":(exclude)target"]
    results = []
    for args in (["status", "--porcelain=v1", "-z", "-uall", "--no-renames"] + pathspec,
                 ["diff", "--no-ext-diff", "--no-textconv", "--binary", "HEAD"] + pathspec):
        done, stdout, stderr = _helios_process(payload, "Git", args, stream=False)
        if done["status"] != 0 or done["timedOut"] or done["outputTruncated"] or done["error"]:
            raise RuntimeError("Contained Git evidence failed: " + stderr.decode("utf-8", "replace"))
        results.append(stdout.decode("utf-8"))
    status_output, diff = results
    paths = sorted(record[3:] for record in status_output.split("\0") if record.startswith("?? "))
    if len(paths) > 512:
        raise ValueError("Contained snapshot file count exceeded")
    digest = hashlib.sha256()
    total = 0
    for relative in paths:
        path = os.path.join(root, relative)
        if os.path.commonpath([root, os.path.normcase(os.path.realpath(path))]) != root:
            raise ValueError("Contained snapshot path escaped its private working folder")
        metadata = os.lstat(path)
        item = hashlib.sha256()
        if stat.S_ISLNK(metadata.st_mode):
            item.update(os.readlink(path).encode("utf-8"))
        elif stat.S_ISREG(metadata.st_mode):
            if metadata.st_size > 8 * 1024 * 1024:
                raise ValueError("Contained snapshot file byte limit exceeded")
            with open(path, "rb") as source:
                while True:
                    chunk = source.read(65536)
                    if not chunk:
                        break
                    total += len(chunk)
                    if total > 16 * 1024 * 1024:
                        raise ValueError("Contained snapshot total byte limit exceeded")
                    item.update(chunk)
        else:
            raise ValueError("Contained snapshot does not inspect special files")
        digest.update(relative.encode("utf-8") + b"\0" + item.digest() + b"\0")
    data = json.dumps({"status": status_output, "diff": diff, "untrackedHash": digest.hexdigest()},
                      separators=(",", ":")).encode("utf-8")
    if len(data) > 65536:
        raise ValueError("Contained snapshot output byte limit exceeded")
    _helios_stream_bytes("stdout", data)
    _helios_emit({"heliosContainedDone": True, "status": 0, "timedOut": False,
                  "outputTruncated": False, "error": None})


def _helios_contained_command(payload):
    command = payload["request"]["command"]
    if command["kind"] == "GitSnapshot":
        return _helios_snapshot(payload)
    if command["kind"] == "PowerShell":
        program, args = "PowerShell", ["-Command", command["command"]]
    elif command["kind"] == "Git":
        program, args = "Git", command["args"]
    elif command["kind"] == "Probe":
        program, args = command["program"], command["args"]
    else:
        raise ValueError("Unsupported managed command")
    done, _, _ = _helios_process(payload, program, args)
    # The host kills/drains the complete owned Job before accepting any result.
    _helios_emit(done)
