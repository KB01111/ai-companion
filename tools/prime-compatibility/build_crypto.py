"""Build-only cryptography recipe with pinned sources and real OneCore OpenSSL."""
from pathlib import Path
import importlib.util
import subprocess


def main():
    root = Path(__file__).resolve().parents[2]
    sources = {
        "cryptography-prime": "4dda5c7fe4ae71b8925f2551910a0ef959df9c7a",
        "openssl-prime": "45e844fa2a14ec92d146bd8f5778ac130b6625fb",
    }
    for name, expected in sources.items():
        revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root / "src-tauri/target" / name, text=True).strip()
        if revision != expected:
            raise SystemExit("Unexpected build source revision: " + name)
    source = root / "src-tauri/target/cryptography-prime"
    if subprocess.run(["git", "diff", "--quiet", "HEAD"], cwd=source).returncode:
        raise SystemExit("Cryptography sources differ from the pinned revision")
    spec = importlib.util.spec_from_file_location('headless_build', root / 'tools/powershell-headless/build.py')
    build = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(build)
    env = build.environment()
    openssl = root / 'src-tauri/target/openssl-prime'
    env.update(OPENSSL_DIR=str(openssl), OPENSSL_LIB_DIR=str(openssl), OPENSSL_INCLUDE_DIR=str(openssl / 'include'), OPENSSL_STATIC='0', OPENSSL_LIBS='libssl:libcrypto', CARGO_BUILD_JOBS='2', RUSTUP_TOOLCHAIN='1.95.0', CARGO_TARGET_DIR=str(root / 'src-tauri/target/prime-crypto-build'))
    python = root / 'src-tauri/target/prime-build-tools/Scripts/python.exe'
    with (root / 'src-tauri/target/prime-crypto-build.log').open('w', encoding='utf-8') as log:
        result = subprocess.run([str(python), '-m', 'maturin', 'build', '--release', '--locked', '--jobs', '2', '--features', 'pyo3/abi3-py311', '--interpreter', str(python), '--out', str(root / 'src-tauri/target/prime-crypto-wheels')], cwd=source, env=env, stdout=log, stderr=subprocess.STDOUT)
    print('cryptography_build_exit=' + str(result.returncode))
    raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
