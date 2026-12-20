"""Collect available license notices from the locked desktop inputs."""
import hashlib
import json
from pathlib import Path
import tarfile
import tomllib

from desktop_env import DESKTOP
from p0 import ARCHIVE, COMMIT, ROOT

SODIUM = "43964d976a6db3fb986af689d05f8ca0e9971878bccae709750dac8fdc4a99cf"


def files(folder):
    return [file for file in sorted(folder.iterdir())
            if file.is_file() and file.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE"))]


def notices(loader, registry=None):
    sections = ["# AigisType desktop preview\n\nThird-party components and included notices."]
    if loader is not None:
        sections.extend(["\n## Microsoft WebView2Loader x64",
                "Copyright Microsoft Corporation. Distributed alongside the program per the "
                "[WebView2 distribution guidance](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution).",
                f"SHA-256 {hashlib.sha256(loader.read_bytes()).hexdigest()}"])
    with tarfile.open(ARCHIVE) as archive:
        upstream = archive.extractfile(f"PQMagic-{COMMIT}/LICENSE").read()
    sections.extend([f"\n## PQMagic {COMMIT}", upstream.decode("utf-8", errors="replace")])
    sodium = (ROOT / "third_party/libsodium-1.0.20-LICENSE.txt").read_bytes()
    if hashlib.sha256(sodium).hexdigest() != SODIUM:
        raise RuntimeError("libsodium license digest mismatch")
    sections.extend(["\n## libsodium 1.0.20", sodium.decode("utf-8")])
    sections.append("\n## Desktop Rust dependencies\n\nThis list covers cached packages from the locked build, including build tools.")
    registry = registry or ROOT / "build/cargo-home/registry/src"
    locked = tomllib.loads((DESKTOP / "Cargo.lock").read_text(encoding="utf-8"))
    for entry in locked["package"]:
        if "source" not in entry:
            continue
        folders = list(registry.glob(f"*/{entry['name']}-{entry['version']}"))
        if not folders:
            continue
        folder = folders[0]
        package = tomllib.loads((folder / "Cargo.toml").read_text(encoding="utf-8"))["package"]
        sections.append(f"\n### {entry['name']} {entry['version']}")
        sections.append(package.get("license", package.get("license-file", "See upstream metadata")))
        for file in files(folder):
            sections.append(f"\n{file.name}\n\n" + file.read_text(encoding="utf-8", errors="replace"))
    sections.append("\n## Desktop frontend dependencies")
    locked_js = json.loads((DESKTOP / "package-lock.json").read_text(encoding="utf-8"))
    for name, package in locked_js["packages"].items():
        if not name or package.get("dev"):
            continue
        folder = DESKTOP / name
        if not folder.is_dir():
            continue
        sections.append(f"\n### {name.rsplit('node_modules/', 1)[-1]} {package['version']}")
        sections.append(package.get("license", "See upstream metadata"))
        for file in files(folder):
            sections.append(f"\n{file.name}\n\n" + file.read_text(encoding="utf-8", errors="replace"))
    return "\n".join(sections) + "\n"
