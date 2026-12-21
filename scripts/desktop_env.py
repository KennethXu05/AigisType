"""Project-local desktop toolchain. Pass fetch once to acquire the locked GUI dependencies."""
import os
from pathlib import Path
import subprocess
import sys

from rust_env import ROOT, TOOLS, prepare
from verify_p1 import P0, stage

DESKTOP = ROOT / "crates/at-desktop"
BUILD = ROOT / "build/p3"
TARGET = BUILD / "cargo"
WEB = BUILD / "web"


def environment(online=False):
    env = prepare()
    # Rust panic locations include absolute dependency paths. Keep the builder's
    # home directory out of desktop distributions, including paths with spaces.
    flags = env.pop("RUSTFLAGS").split()
    flags.extend(f"--remap-path-prefix={p}=/aigistype" for p in dict.fromkeys((str(ROOT), ROOT.as_posix())))
    env["CARGO_ENCODED_RUSTFLAGS"] = "\x1f".join(flags)
    env["CARGO_TARGET_DIR"] = str(TARGET)
    env["AT_PQMAGIC_LIB_DIR"] = str(P0)
    env["CARGO_NET_OFFLINE"] = "false" if online else "true"
    env["npm_config_cache"] = str(BUILD / "npm-cache")
    env["npm_config_audit"] = "false"
    env["npm_config_fund"] = "false"
    env["npm_config_offline"] = "false" if online else "true"
    env["PYTHONUTF8"] = "1"
    return env


def run(command, env, cwd=DESKTOP):
    args = list(map(str, command))
    print("$", subprocess.list2cmdline(args), flush=True)
    subprocess.run(args, env=env, cwd=cwd, check=True)


if __name__ == "__main__":
    BUILD.mkdir(parents=True, exist_ok=True)
    if sys.argv[1:] != ["fetch"]:
        raise SystemExit("Usage: python -u scripts/desktop_env.py fetch")
    env = environment(online=True)
    cargo = TOOLS / "bin/cargo.exe"
    args = ["--locked"] if (DESKTOP / "Cargo.lock").is_file() else []
    run([cargo, "fetch", "--target", "x86_64-pc-windows-gnu", *args], env)
    npm = "npm.cmd"
    if not (DESKTOP / "package-lock.json").is_file():
        run([npm, "install", "--package-lock-only", "--ignore-scripts", "--no-audit", "--no-fund"], env)
    run([npm, "ci", "--ignore-scripts", "--no-audit", "--no-fund"], env)
