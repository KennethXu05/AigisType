"""Build and verify the headless AT2 core using only the project's locked offline artifacts."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import zipfile

from p0 import BASE, COMMIT, KIT, KIT_HASH, LOCK, RC, ROOT, TREE, sha
from rust_env import TOOLS, prepare

P0 = ROOT / "build/p0"
P1 = ROOT / "build/p1"
SODIUM = RC / "bin/libsodium.dll"


def stage(target):
    manifest = json.loads((P0 / "manifest.json").read_text(encoding="utf-8"))
    if not ((P0 / "verification.log").read_text(encoding="utf-8").endswith("PASS P0 Windows x64 GNU\n")
            and manifest["pqmagic"] == COMMIT and manifest["git_tree"] == TREE
            and manifest["flags"] == BASE and manifest["kit_sha256"] == KIT_HASH):
        raise RuntimeError("Run python -u scripts/verify_p0.py with the locked inputs first")
    library = P0 / "libpqmagic_std.a"
    if sha(library) != manifest["outputs"][library.name] or sha(KIT) != KIT_HASH:
        raise RuntimeError("P0 static library or native archive hash differs")
    with zipfile.ZipFile(KIT) as kit:
        sodium = kit.read(SODIUM.as_posix())
    copy_sodium(target / "release", sodium)
    return library, sodium


def copy_sodium(folder, sodium):
    folder.mkdir(parents=True, exist_ok=True)
    dll = folder / SODIUM.name
    dll.write_bytes(sodium)
    if sha(dll) != LOCK[SODIUM]:
        raise RuntimeError("libsodium SHA-256 mismatch")


def verify(target):
    library, sodium = stage(target)
    env = prepare()
    env["CARGO_TARGET_DIR"] = str(target)
    env["AT_PQMAGIC_LIB_DIR"] = str(P0)
    env["PYTHONUTF8"] = "1"
    log_path = P1 / "verification.log"
    cargo = TOOLS / "bin/cargo.exe"
    features = ("--features", "at-protocol/native")
    offline = ("--locked", "--offline")
    release = target / "release"
    compile_tests = [cargo, "test", "--workspace", *features, *offline, "--no-run", "--message-format=json"]
    commands = [
        [cargo, "fmt", "--all", "--", "--check"],
        [cargo, "test", "-p", "at-protocol", "--no-default-features", *offline],
        [cargo, "clippy", "--workspace", "--all-targets", *features, *offline, "--", "-D", "warnings"],
        [cargo, "test", "--workspace", *features, *offline, "--", "--nocapture"],
        [cargo, "build", "--release", "--workspace", *features, *offline],
        [sys.executable, "-B", "tests/spec_vectors_v2.py", release / SODIUM.name],
        [sys.executable, "-B", "tests/at2_two_processes.py", release / "at-peer.exe"],
    ]
    with log_path.open("w", encoding="utf-8", newline="\n") as log:
        def report(message):
            print(message, flush=True)
            log.write(f"{message}\n")
            log.flush()

        report(f"PQMagic {COMMIT} / Windows x64 GNU\nlibpqmagic_std.a SHA-256 {sha(library)}")
        report(f"libsodium.dll SHA-256 {LOCK[SODIUM]}")
        report(f"P0 verification.log SHA-256 {sha(P0 / 'verification.log')}")
        report("$ " + subprocess.list2cmdline(list(map(str, compile_tests))))
        prepared = subprocess.run(compile_tests, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, encoding="utf-8", errors="replace", timeout=300)
        test_dirs = set()
        for line in prepared.stdout.splitlines():
            event = json.loads(line)
            if event.get("reason") == "compiler-artifact" and event.get("executable"):
                test_dirs.add(Path(event["executable"]).parent)
            if event.get("reason") == "compiler-message" and event["message"].get("rendered"):
                report(event["message"]["rendered"].rstrip())
        report(prepared.stderr.rstrip())
        report(f"[exit {prepared.returncode}]")
        prepared.check_returncode()
        if not test_dirs:
            raise RuntimeError("Cargo did not report test executables")
        for directory in test_dirs:
            if not directory.resolve().is_relative_to(target.resolve()):
                raise RuntimeError("Cargo test executable is outside the P1 target")
            copy_sodium(directory, sodium)
        for command in commands:
            command = list(map(str, command))
            report("$ " + subprocess.list2cmdline(command))
            result = subprocess.run(command, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                                    stderr=subprocess.STDOUT, timeout=300)
            report(result.stdout.decode("utf-8", errors="replace").replace("\r\n", "\n").rstrip())
            report(f"[exit {result.returncode}]")
            result.check_returncode()
        output = P1 / "peer"
        output.mkdir(exist_ok=True)
        for name in ("at-peer.exe", SODIUM.name):
            shutil.copyfile(release / name, output / name)
            report(f"{name} SHA-256 {sha(output / name)}")
        report("PASS P1 AT2 Windows x64 GNU")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--incremental", action="store_true", help="reuse the P1 Cargo target during development")
    args = parser.parse_args()
    P1.mkdir(exist_ok=True)
    if args.incremental:
        verify(P1 / "cargo")
    else:
        with tempfile.TemporaryDirectory(dir=P1, prefix="verify-") as folder:
            verify(Path(folder))
