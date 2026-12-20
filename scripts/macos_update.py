"""Package a signed macOS app for Tauri. Test keys exist only inside a disposable fixture."""
import hashlib
import json
import os
from pathlib import Path
import plistlib
import secrets
import shutil
import subprocess
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[1]
CLI = ROOT / "crates/at-desktop/node_modules/.bin/tauri"
BASE = "https://github.com/KennethXu05/AigisType/releases/download"


def archive(app, target):
    # No links, alternate roots, metadata sidecars or deployment scripts.
    with tarfile.open(target, "w:gz") as output:
        for file in sorted(app.rglob("*")):
            if file.is_symlink():
                raise ValueError("links are not permitted")
            if file.is_file():
                output.add(file, arcname=file.relative_to(app.parent).as_posix(), recursive=False)


def sign(file, version, key, password):
    env = dict(os.environ, TAURI_SIGNING_PRIVATE_KEY_PASSWORD=password)
    subprocess.run([CLI, "signer", "sign", "--private-key-path", key,
                    "--app-version", version, file], check=True, capture_output=True, env=env)
    return Path(str(file) + ".sig").read_text("ascii").strip()


def entry(file, signature, arch, version):
    return dict(signature=signature, size=file.stat().st_size,
                sha256=hashlib.sha256(file.read_bytes()).hexdigest(),
                url=f"{BASE}/v{version}/AigisType-macOS-{arch}.app.tar.gz")


def fixture(folder, exe, arch):
    """Exercise installation in a fake old bundle, never replace a running application."""
    test = folder / "upgrade"
    old = test / "AigisType.app/Contents/MacOS/AigisType"
    old.parent.mkdir(parents=True)
    old.write_bytes(b"previous")
    version = "0.4.1"
    target = "darwin-aarch64" if arch == "arm64" else "darwin-x86_64"
    with tempfile.TemporaryDirectory(dir=folder) as private:
        key = Path(private) / "test"
        password = secrets.token_hex(24)
        if subprocess.run([CLI, "signer", "generate", "--ci", "-p", password, "-w", key],
                          capture_output=True).returncode:
            raise RuntimeError("temporary key generation failed")
        shutil.copyfile(key.with_suffix(".pub"), test / "test.pub")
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
                    f.seek(4)
                    f.write((0x1000007 if arch == "arm64" else 0x100000c).to_bytes(4, "little"))
            file = test / (stem + ".tar.gz")
            archive(app, file)
            sig = sign(file, version, key, password)
            manifest = dict(version=version, platforms={target: entry(file, sig, arch, version)})
            (test / (name + ".json")).write_text(json.dumps(manifest), encoding="utf8")
