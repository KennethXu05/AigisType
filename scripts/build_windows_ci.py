"""Build the portable desktop on a disposable Windows runner after verify_p4.py."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from build_p3 import package
import windows_setup
from desktop_env import DESKTOP
from verify_p4 import OUT, NATIVE, RELEASE, ROOT, windows_compiler, require, sha


def run(*args, cwd=DESKTOP):
    print("$", *args, flush=True)
    subprocess.run(args, check=True, cwd=cwd, timeout=1500)


def main():
    require(sys.platform == "win32" and os.environ.get("GITHUB_ACTIONS") == "true", "Windows CI only")
    require(not os.environ.get("TAURI_SIGNING_PRIVATE_KEY"), "no signing keys in builds")
    verified = json.loads((OUT / "verified.json").read_text("utf8"))
    lib = RELEASE / "libsodium.dll"
    for file in (lib, NATIVE / "libpqmagic_std.a"):
        require(sha(file) == verified["sha256"][file.name], file.name)
    target = OUT / "desktop/cargo"
    binary = target / "release/aigis-type.exe"
    binary.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(lib, binary.parent / lib.name)
    flags = ["-C", "linker=rust-lld", "-C", "linker-flavor=ld.lld"]
    home = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    for src, dest in ((ROOT, "/aigistype"), (home, "/cargo")):
        flags.extend(f"--remap-path-prefix={p}={dest}" for p in [str(src), src.as_posix()])
    os.environ.update(CARGO_TARGET_DIR=str(target), AT_PQMAGIC_LIB_DIR=str(NATIVE),
                      CARGO_ENCODED_RUSTFLAGS="\x1f".join(flags))
    with tempfile.TemporaryDirectory(prefix="aigis-") as scratch:
        windows_compiler(Path(scratch))
        libdir = Path(subprocess.check_output(["rustc", "--print", "target-libdir"], text=True).strip())
        os.environ["PATH"] = os.pathsep.join((str(libdir.parent / "bin"), os.environ["PATH"]))
        run("npm.cmd", "ci", "--ignore-scripts", "--no-audit", "--no-fund")
        run("npm.cmd", "run", "check")
        run("npm.cmd", "run", "build")
        run("cargo", "fmt", "--all", "--", "--check")
        flags = ["--release", "--locked"]
        run("cargo", "clippy", *flags, "--all-targets", "--features", "ci-smoke", "--", "-D", "warnings")
        run("cargo", "test", *flags)
        run("cargo", "build", *flags, "--features", "ci-smoke")
        os.environ["AT_MEASURE_OPEN"] = "1"
        run(sys.executable, "-B", "tests/p43_launch.py", binary, cwd=ROOT)
        smoke = sha(binary)
        run("cargo", "build", *flags)
        require(sha(binary) != smoke and b"AT_SMOKE_DIR" not in binary.read_bytes(), "test harness in release")
        package(target, lib.read_bytes(), home / "registry/src")
        version = json.loads((DESKTOP / "tauri.conf.json").read_text("utf8"))["version"]
        dest = OUT / "windows-upload"
        dest.mkdir()
        installer = windows_setup.build(version)
        windows_setup.verify(installer, version, dest)
        shutil.copyfile(installer, dest / installer.name)
        for file in (OUT / f"windows-{version}").iterdir():
            if file.is_file() and file.name.endswith((".zip", ".tar.gz", "SHA256.txt")):
                shutil.copyfile(file, dest / file.name)


if __name__ == "__main__":
    main()
