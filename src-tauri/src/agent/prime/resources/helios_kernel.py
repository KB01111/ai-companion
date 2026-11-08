"""Trusted packaged entry point. The host-owned Job precedes every kernel import."""
import os
import sys


def main():
    # Only the host owns the write end. No marker in a model-writable directory
    # can release this gate or survive from an earlier kernel generation.
    if os.read(0, 1) != b"!":
        raise RuntimeError("Prime host resource limits were not established")
    if sys.version_info[:3] != (3, 13, 17):
        raise RuntimeError("Prime requires the packaged CPython 3.13.17 runtime")
    root = os.path.dirname(os.path.abspath(__file__))
    sys.path.insert(0, os.path.join(root, "Lib"))
    sys.path.insert(0, root)
    os.environ["PYTHONDONTWRITEBYTECODE"] = "1"
    os.environ["PROCESSOR_ARCHITECTURE"] = "AMD64"
    import platform
    platform._wmi = None
    import asyncio
    from mxc_asyncio import MxcEventLoopPolicy
    asyncio.set_event_loop_policy(MxcEventLoopPolicy())
    from rlm import repl
    repl.main(external_lifecycle=True)


if __name__ == "__main__":
    main()
