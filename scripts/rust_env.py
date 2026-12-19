"""Project-local Windows GNU toolchain. Do not modify the user's PATH or rustup."""
import hashlib
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-gnu"
VERSION = "1.100.1"
NAME = f"rust-{VERSION}-{TARGET}"
SHA256 = "d417e6755ab6739e5e1c385bcdd4eae8e5080a98bed95a0ab634786488d33e4e"
TOOLS = ROOT / "build/rust"
ARCHIVE = ROOT / f"build/packages/{NAME}.tar.xz"


def prepare():
    if not ARCHIVE.is_file():
        raise SystemExit(f"Missing {ARCHIVE}\nhttps://static.rust-lang.org/dist/{NAME}.tar.xz")
    with ARCHIVE.open("rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != SHA256:
            raise SystemExit("Rust archive SHA-256 mismatch")
    if not TOOLS.exists():
        components = ["rustc", "cargo", "rust-std-" + TARGET, "rustfmt-preview",
                      "clippy-preview", "rust-mingw"]
        with tempfile.TemporaryDirectory(dir=ROOT / "build") as tmp:
            dest = Path(tmp) / "rust"
            dest.mkdir()
            subprocess.run(["tar", "-xJf", ARCHIVE, "-C", dest, "--strip-components", "2",
                            *[NAME + "/" + component for component in components]], check=True)
            dest.rename(TOOLS)
    env = os.environ.copy()
    bins = [TOOLS / "bin", TOOLS / "lib/rustlib" / TARGET / "bin"]
    env["PATH"] = os.pathsep.join([str(p) for p in bins] + [env["PATH"]])
    env["CARGO_HOME"] = str(ROOT / "build/cargo-home")
    env["CARGO_NET_OFFLINE"] = "true"
    env["CARGO_TARGET_DIR"] = env.get("AT_CARGO_TARGET", str(ROOT / "target"))
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    env["RUSTFLAGS"] = "-C linker=rust-lld -C linker-flavor=ld.lld"
    for tool in ("rustc", "cargo", "rustfmt", "cargo-fmt", "clippy-driver", "cargo-clippy", "rust-lld"):
        if not any((d / (tool + ".exe")).is_file() for d in bins):
            raise SystemExit("Missing project tool: " + tool)
    info = subprocess.check_output([TOOLS / "bin/rustc.exe", "-Vv"], env=env, text=True)
    if f"host: {TARGET}" not in info or f"release: {VERSION}" not in info:
        raise SystemExit("Unexpected Rust toolchain")
    return env
