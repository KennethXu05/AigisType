"""Repeat all Windows GNU P0 checks with a clean Cargo target and native scratch tree."""
import hashlib
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from rust_env import ROOT, SHA256, TOOLS, prepare

OUT = ROOT / "build/p0"
LOG = OUT / "verification.log"
PROBE = ROOT / "crates/aigis-native/p0/link.rs"


def run(args, env):
    cmd = subprocess.list2cmdline(list(map(str, args)))
    print("$", cmd, flush=True)
    res = subprocess.run(args, cwd=ROOT, env=env, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, timeout=480)
    output = res.stdout.decode("utf8", "replace").replace("\r", "")
    with LOG.open("a", encoding="utf8") as log:
        log.write(f"$ {cmd}\n{output}\n[exit {res.returncode}]\n")
    if res.returncode:
        raise SystemExit(output[-3000:])
    print("\n".join(s for s in output.splitlines() if "PASS" in s or "100% tests" in s or
                    s.startswith("test ") and s.endswith("... ok")), flush=True)


def check_link(env):
    manifest = json.loads((OUT / "manifest.json").read_text(encoding="utf8"))
    for name, expected in manifest["outputs"].items():
        if hashlib.sha256((OUT / name).read_bytes()).hexdigest() != expected:
            raise SystemExit("Output hash mismatch: " + name)
    probe_bin = OUT / "rust-native-test.exe"
    run([TOOLS / "bin/rustfmt.exe", "--edition", "2021", "--check", PROBE], env)
    run([TOOLS / "bin/rustc.exe", "--edition=2021", "--test", PROBE, "-Dwarnings",
         *env["RUSTFLAGS"].split(), "-L", f"native={OUT}", "-o", probe_bin], env)
    run([probe_bin, "--test-threads=1"], env)


if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    LOG.write_text(f"Windows GNU / Rust archive SHA-256 {SHA256}\n", encoding="utf8")
    base = os.environ.copy()
    base["PYTHONUTF8"] = "1"
    run([sys.executable, "-u", "scripts/p0.py"], base)
    run([sys.executable, "tests/spec_vectors.py"], base)
    with tempfile.TemporaryDirectory(dir=ROOT / "build", prefix="cargo-") as target:
        base["AT_CARGO_TARGET"] = target
        run([sys.executable, "-u", "scripts/check_workspace.py"], base)
    check_link(prepare())
    with LOG.open("a", encoding="utf8") as log:
        log.write("PASS P0 Windows x64 GNU\n")
    print("PASS P0 Windows x64 GNU")
