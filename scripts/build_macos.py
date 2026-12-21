"""Build a local ad-hoc signed macOS preview after verify_p4.py."""
import json
import os
import platform
import plistlib
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

from desktop_notices import DESKTOP, notices
from make_desktop_icon import icon
from mac_metrics import measure
from macos_update import archive as update_archive
from p0 import ROOT, require, sha

P4 = ROOT / "build/p4"
OUT = P4 / "desktop"
TARGET = OUT / "cargo"
BINARY = TARGET / "release/aigis-type"
ARCH = platform.machine()
ARCHIVE = OUT / f"AigisType-macOS-{ARCH}.zip"
DMG = OUT / f"AigisType-macOS-{ARCH}.dmg"


def run(*cmd, cwd=ROOT):
    print("$", *cmd, flush=True)
    subprocess.run(cmd, cwd=cwd, check=True, timeout=1500)


def cargo(command, *options):
    run("cargo", command, "--locked", "--release", *options, cwd=DESKTOP)


def app_info():
    config = json.loads((DESKTOP / "tauri.conf.json").read_text("utf8"))
    return dict(CFBundleName="AigisType", CFBundleDisplayName="AigisType",
                CFBundleIdentifier=config["identifier"], CFBundleExecutable="AigisType",
                CFBundlePackageType="APPL", CFBundleIconFile="AigisType.icns",
                CFBundleShortVersionString=config["version"], CFBundleVersion=config["version"],
                LSMinimumSystemVersion="15.0", LSUIElement=True, NSHighResolutionCapable=True,
                NSAccessibilityUsageDescription="仅在主动使用框选加密或查看时读取前台选区。")


def package(folder):
    app = folder / "AigisType.app"
    contents = app / "Contents"
    resources = contents / "Resources"
    resources.mkdir(parents=True)
    exe = contents / "MacOS/AigisType"
    exe.parent.mkdir()
    shutil.copy2(BINARY, exe)
    (contents / "Info.plist").write_bytes(plistlib.dumps(app_info()))
    run("plutil", "-lint", contents / "Info.plist")
    icons = folder / "AigisType.iconset"
    icons.mkdir()
    for size in (16, 32, 128, 256, 512):
        for scale, suffix in [(1, ""), (2, "@2x")]:
            (icons / f"icon_{size}x{size}{suffix}.png").write_bytes(icon(size * scale))
    run("iconutil", "-c", "icns", icons, "-o", resources / "AigisType.icns")
    registry = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/src"
    text = notices(None, registry)
    require("### tauri " in text and "### vue " in text, "missing desktop notices")
    (resources / "THIRD-PARTY.md").write_text(text, encoding="utf8")
    shutil.copyfile(ROOT / "LICENSE", resources / "LICENSE")
    shutil.copyfile(ROOT / "docs/macOS-preview.md", resources / "README.md")
    run("codesign", "--force", "--sign", "-", "--timestamp=none", app)
    run("codesign", "--verify", "--strict", "--verbose=2", app)
    run("lipo", exe, "-verify_arch", ARCH)
    libraries = subprocess.check_output(["otool", "-L", exe], text=True).splitlines()[1:]
    require(libraries and all(line.strip().startswith(("/usr/lib/", "/System/Library/"))
                              for line in libraries), "unexpected external dylib")
    archive = folder / ARCHIVE.name
    run("ditto", "-c", "-k", "--norsrc", "--keepParent", app, archive)
    expected = {"MacOS/AigisType", "Info.plist", "_CodeSignature/CodeResources",
                "Resources/AigisType.icns", "Resources/LICENSE", "Resources/README.md",
                "Resources/THIRD-PARTY.md"}
    with zipfile.ZipFile(archive) as z:
        entries = [f.filename for f in z.infolist() if not f.is_dir()]
        require(len(entries) == len(expected) and
                set(entries) == {"AigisType.app/Contents/" + s for s in expected} and
                z.testzip() is None, "unexpected desktop package contents")
    restored = folder / "restored"
    run("ditto", "-x", "-k", archive, restored)
    run("codesign", "--verify", "--strict", restored / app.name)
    # Exercise the exact extracted, ad-hoc signed binary without enabling ci-smoke.
    binary = restored / app.name / "Contents/MacOS/AigisType"
    # No network activity in the idle measurement on this disposable runner.
    prefs = Path.home() / "Library/Application Support/AigisType/.updates"
    prefs.mkdir(parents=True, exist_ok=True)
    (prefs / "disabled").write_bytes(b"off")
    measure(binary, OUT)
    archive.replace(ARCHIVE)
    payload = OUT / f"AigisType-macOS-{ARCH}.app.tar.gz"
    update_archive(app, payload)
    disk_image(app, folder)
    packages = [ARCHIVE, DMG, payload, OUT / "timings.json"]
    (OUT / "SHA256.txt").write_text("".join(f"{sha(f)}  {f.name}\n" for f in packages), encoding="ascii")
    print("PASS verified ad-hoc macOS", ARCH, "preview", sha(ARCHIVE))


def disk_image(app, folder):
    source = folder / "disk"
    source.mkdir()
    run("ditto", app, source / app.name)
    (source / "Applications").symlink_to("/Applications", target_is_directory=True)
    image = folder / DMG.name
    run("hdiutil", "create", "-srcfolder", source, "-format", "UDZO", "-fs", "HFS+",
        "-volname", "AigisType", image)
    run("hdiutil", "verify", image)
    mount = folder / "mounted"
    mount.mkdir()
    run("hdiutil", "attach", "-readonly", "-nobrowse", "-mountpoint", mount, image)
    try:
        run("codesign", "--verify", "--strict", mount / app.name)
        require(os.readlink(mount / "Applications") == "/Applications", "installation shortcut")
        for file in app.rglob("*"):
            if file.is_file():
                require(sha(file) == sha(mount / app.name / file.relative_to(app)), file)
    finally:
        run("hdiutil", "detach", mount)
    image.replace(DMG)
    print("PASS mounted read-only DMG and verified app contents", sha(DMG))


def main():
    require(sys.platform == "darwin" and ARCH in ("x86_64", "arm64") and ARCH == os.environ.get("AT2_PAIR"), "runner architecture mismatch")
    require(os.environ.get("GITHUB_ACTIONS") == "true" and
            (Path(os.environ["RUNNER_TEMP"]) / "at2.keychain-db").is_file(),
            "run only on a disposable runner with its temporary Keychain")
    verified = json.loads((P4 / "verified.json").read_text("utf8"))
    for lib in ("libpqmagic_std.a", "libsodium.a"):
        require(sha(P4 / "native" / lib) == verified["sha256"][lib], lib)
    OUT.mkdir(parents=True, exist_ok=True)
    require(not os.environ.get("TAURI_SIGNING_PRIVATE_KEY"), "build jobs must not use release credentials")
    os.environ.update(CARGO_TARGET_DIR=str(TARGET), AT_PQMAGIC_LIB_DIR=str(P4 / "native"),
                      MACOSX_DEPLOYMENT_TARGET="15.0")
    run("clang", "-fobjc-arc", "-fblocks", "-Wall", "-Wextra", "-Werror", "-Wno-deprecated-declarations",
        "tests/p43_native.m", "-framework", "Cocoa", "-framework", "ApplicationServices",
        "-framework", "CoreGraphics", "-o", OUT / "native-tests")
    run(OUT / "native-tests")
    run("rustc", "--edition=2021", "--test", "tests/p3_view_queue.rs", "-o", OUT / "queue-tests")
    run(OUT / "queue-tests")
    run("npm", "ci", "--ignore-scripts", "--no-fund", "--no-audit", cwd=DESKTOP)
    for task in ("check", "build"):
        run("npm", "run", task, cwd=DESKTOP)
    run("cargo", "fmt", "--all", "--", "--check", cwd=DESKTOP)
    cargo("clippy", "--all-targets", "--features", "ci-smoke", "--", "-D", "warnings")
    cargo("test", "--bin", "aigis-type")
    cargo("build", "--features", "ci-smoke")
    run(sys.executable, "-B", "tests/p43_launch.py", BINARY)
    smoke_hash = sha(BINARY)
    cargo("build")
    require(sha(BINARY) != smoke_hash, "do not package the test harness")
    with tempfile.TemporaryDirectory(dir=OUT) as work:
        package(Path(work))


if __name__ == "__main__":
    main()
