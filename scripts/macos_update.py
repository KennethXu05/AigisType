"""Create allowlisted beta payloads and disposable updater test fixtures."""
import hashlib
import json
import os
from pathlib import Path
import plistlib
import secrets
import shutil
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CLI = ["node", ROOT / "crates/at-desktop/node_modules/@tauri-apps/cli/tauri.js"]
BASE = "https://github.com/KennethXu05/AigisType/releases/download"
WINDOWS_FILES = ("AigisType.exe", "libsodium.dll", "WebView2Loader.dll", "THIRD-PARTY.md", "QQ试用步骤.md")
TARGETS = {"arm64": "darwin-aarch64", "x86_64": "darwin-x86_64", "win": "windows-x86_64"}


def payload_name(arch):
    if arch == "win":
        return "AigisType-Windows-x64.tar.gz"
    return f"AigisType-macOS-{arch}.app.tar.gz"


def archive(app, target):
    with tarfile.open(target, "w:gz") as output:
        for file in sorted(app.rglob("*")):
            if file.is_symlink():
                raise ValueError("links are not permitted")
            if file.is_file():
                output.add(file, arcname=file.relative_to(app.parent).as_posix(), recursive=False)


def portable_archive(folder, target, version):
    with tarfile.open(target, "w:gz") as output, tempfile.TemporaryDirectory(dir=folder.parent) as work:
        marker = Path(work) / "version.txt"
        marker.write_bytes(version.encode("ascii"))
        for file in [marker, *(folder / name for name in WINDOWS_FILES)]:
            if not file.is_file() or file.is_symlink():
                raise ValueError("invalid program file")
            output.add(file, arcname=file.name, recursive=False)


def sign(file, version, key=None, password=None):
    env = os.environ.copy()
    if key:
        env.pop("TAURI_SIGNING_PRIVATE_KEY", None)
        env.update(TAURI_SIGNING_PRIVATE_KEY_PATH=str(key), TAURI_SIGNING_PRIVATE_KEY_PASSWORD=password)
    if subprocess.run([*CLI, "signer", "sign", "--app-version", version, file],
                      capture_output=True, env=env).returncode:
        raise RuntimeError("signing failed")
    return Path(str(file) + ".sig").read_text("ascii").strip()


def entry(file, signature, arch, version):
    return dict(signature=signature, size=file.stat().st_size,
                sha256=hashlib.sha256(file.read_bytes()).hexdigest(),
                url=f"{BASE}/v{version}-beta/{payload_name(arch)}")


def fixture(folder, exe, arch):
    """Return an isolated executable. On Windows exercise a live portable file swap."""
    test = folder / "upgrade"
    test.mkdir()
    current = json.loads((ROOT / "crates/at-desktop/tauri.conf.json").read_text("utf8"))["version"]
    prefix, patch = current.rsplit(".", 1)
    version = f"{prefix}.{int(patch)+1}"
    target = TARGETS[arch]
    launch = exe
    with tempfile.TemporaryDirectory(dir=folder) as private:
        key = Path(private) / "test"
        password = secrets.token_hex(24)
        if subprocess.run([*CLI, "signer", "generate", "--ci", "-p", password, "-w", key],
                          capture_output=True).returncode:
            raise RuntimeError("temporary key generation failed")
        shutil.copyfile(key.with_suffix(".pub"), test / "test.pub")
        if arch == "win":
            old = test / "portable"
            app = Path(private) / "portable"
            for stage in [old, app]:
                stage.mkdir()
                for name in WINDOWS_FILES:
                    if name.endswith(".md"):
                        (stage / name).write_bytes(b"previous" if stage == old else b"updated")
                    else:
                        shutil.copy2(exe if name.endswith(".exe") else exe.parent / name, stage / name)
            launch = old / "AigisType.exe"
            (old / "data").mkdir()
            (old / "data/sentinel").write_bytes(b"unchanged")
            binary = app / "AigisType.exe"
        else:
            old = test / "AigisType.app/Contents/MacOS/AigisType"
            old.parent.mkdir(parents=True)
            old.write_bytes(b"previous")
            app = Path(private) / "AigisType.app"
            binary = app / "Contents/MacOS/AigisType"
            binary.parent.mkdir(parents=True)
            shutil.copy2(exe, binary)
            (app / "Contents/Resources").mkdir()
            (app / "Contents/Resources/Test.txt").write_text("fixture", encoding="utf8")
            info = dict(CFBundleIdentifier="com.aigistype.preview", CFBundleExecutable="AigisType",
                        CFBundleShortVersionString=version, CFBundlePackageType="APPL")
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps(info))
            subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", app], check=True)
        for stem, name in [("package", "latest"), ("wrong", "wrong")]:
            if stem == "wrong":
                with binary.open("r+b") as f:
                    if arch == "win":
                        f.seek(60)
                        offset = int.from_bytes(f.read(4), "little")
                        f.seek(offset + 4)
                        f.write(b"\x64\xaa")
                    else:
                        f.seek(4)
                        f.write((0x1000007 if arch == "arm64" else 0x100000c).to_bytes(4, "little"))
            file = test / (stem + ".tar.gz")
            if arch == "win":
                portable_archive(app, file, version)
            else:
                archive(app, file)
            sig = sign(file, version, key, password)
            manifest = dict(product="AigisType", channel="beta", version=version, notes="fixture",
                            platforms={target: entry(file, sig, arch, version)})
            path = test / (name + ".json")
            path.write_text(json.dumps(manifest), encoding="utf8")
            sign(path, version, key, password)
    return launch
