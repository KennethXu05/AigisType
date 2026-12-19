"""Build P2 from the locked P0 inputs, run P1 regressions and verify Windows profiles."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from p0 import COMMIT, ROOT, sha
from rust_env import TOOLS, prepare
from verify_p1 import P0, SODIUM, copy_sodium, stage

P2 = ROOT / "build/p2"


def verify(target):
    library, sodium = stage(target)
    env = prepare()
    env["CARGO_TARGET_DIR"] = str(target)
    env["AT_PQMAGIC_LIB_DIR"] = str(P0)
    env["PYTHONUTF8"] = "1"
    cargo = TOOLS / "bin/cargo.exe"
    flags = ["--workspace", "--locked", "--offline", "--features", "at-store/windows"]
    release = target / "release"
    with (P2 / "verification.log").open("w", encoding="utf-8", newline="\n") as log:
        def report(line):
            print(line, flush=True)
            log.write(line + "\n")
            log.flush()

        def execute(command):
            command = list(map(str, command))
            report("$ " + subprocess.list2cmdline(command))
            return subprocess.run(command, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                                  stderr=subprocess.PIPE, encoding="utf-8", errors="replace", timeout=300)

        report(f"Windows x64 GNU / PQMagic {COMMIT}")
        report(f"libpqmagic_std.a SHA-256 {sha(library)}")
        report(f"libsodium.dll SHA-256 {sha(release / SODIUM.name)}")
        build_tests = execute([cargo, "test", *flags, "--no-run", "--message-format=json"])
        report(build_tests.stderr.rstrip())
        for line in build_tests.stdout.splitlines():
            event = json.loads(line)
            if event.get("reason") == "compiler-message" and event["message"].get("rendered"):
                report(event["message"]["rendered"].rstrip())
        report(f"[exit {build_tests.returncode}]")
        build_tests.check_returncode()
        executables = {
            Path(item["executable"]).parent
            for item in map(json.loads, build_tests.stdout.splitlines())
            if item.get("reason") == "compiler-artifact" and item.get("executable")
        }
        if not executables:
            raise RuntimeError("Cargo did not report test executables")
        for directory in executables:
            if not directory.resolve().is_relative_to(target.resolve()):
                raise RuntimeError("Cargo executable is outside the P2 target")
            copy_sodium(directory, sodium)

        commands = [
            [cargo, "fmt", "--all", "--", "--check"],
            [cargo, "clippy", *flags, "--all-targets", "--", "-D", "warnings"],
            [cargo, "test", *flags, "--", "--nocapture"],
            [cargo, "build", *flags, "--release"],
            [sys.executable, "-B", "tests/spec_vectors_v2.py", release / SODIUM.name],
            [sys.executable, "-B", "tests/at2_two_processes.py", release / "at-peer.exe"],
            [sys.executable, "-B", "tests/at2_profiles.py", release / "at-profile.exe"],
        ]
        for command in commands:
            result = execute(command)
            report((result.stdout + result.stderr).rstrip())
            report(f"[exit {result.returncode}]")
            result.check_returncode()
        output = P2 / "profile"
        output.mkdir(exist_ok=True)
        for name in ("at-profile.exe", SODIUM.name):
            shutil.copyfile(release / name, output / name)
            report(f"{name} SHA-256 {sha(output / name)}")
        report("PASS P2 Windows x64 GNU")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--incremental", action="store_true", help="reuse the P2 Cargo target during development")
    arguments = parser.parse_args()
    P2.mkdir(exist_ok=True)
    if arguments.incremental:
        verify(P2 / "cargo")
    else:
        with tempfile.TemporaryDirectory(dir=P2, prefix="verify-") as directory:
            verify(Path(directory))
