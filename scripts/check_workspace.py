"""Fail explicitly if the actual Rust tools cannot be run."""
from pathlib import Path
import subprocess
import tomllib
from rust_env import prepare, TOOLS

root = Path(__file__).resolve().parents[1]


def read(path):
    return tomllib.loads((root / path).read_text("utf-8"))


ws = read("Cargo.toml")["workspace"]
packages = []
for path in ws["members"]:
    name = read(path + "/Cargo.toml")["package"]["name"]
    if not (root / path / "src/lib.rs").is_file() or Path(path).name != name:
        raise SystemExit(f"invalid crate: {name}")
    packages.append((name, ws["package"]["version"]))
locked = [(p["name"], p["version"]) for p in read("Cargo.lock")["package"]]
if len(set(packages)) != 4 or sorted(packages) != sorted(locked):
    raise SystemExit("workspace manifest mismatch")
print("PASS TOML structure and lock entries for 4 local crates", flush=True)
env = prepare()
for cmd in ["rustc -Vv", "cargo -V", "cargo build --workspace --release --locked --offline",
            "cargo test --workspace --locked --offline", "cargo fmt --all -- --check",
            "cargo clippy --workspace --all-targets --locked --offline -- -D warnings"]:
    print("$", cmd, flush=True)
    tool, *args = cmd.split()
    subprocess.run([TOOLS / "bin" / (tool + ".exe"), *args], cwd=root, env=env, check=True)
print("PASS Rust release build, tests, rustfmt and Clippy")
