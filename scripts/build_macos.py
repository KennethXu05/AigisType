"""Build a local ad-hoc signed Apple Silicon preview after verify_p4.py."""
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
from p0 import ROOT, require, sha

P4 = ROOT / "build/p4"
OUT = P4 / "desktop"
TARGET = OUT / "cargo"
BINARY = TARGET / "release/aigis-type"
ARCHIVE = OUT / "AigisType-macOS-arm64.zip"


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
    run("lipo", exe, "-verify_arch", "arm64")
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
    with subprocess.Popen([binary, "--profile=PackagePreview", "--no-hotkeys"],
                          stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as child:
        try:
            run(OUT / "native-tests", str(child.pid))
            require(child.poll() is None, "preview exited during launch")
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
    archive.replace(ARCHIVE)
    digest = sha(ARCHIVE)
    (OUT / "SHA256.txt").write_text(f"{digest}  {ARCHIVE.name}\n", encoding="ascii")
    print("PASS verified ad-hoc macOS arm64 preview", digest)


def main():
    require(sys.platform == "darwin" and platform.machine() == "arm64", "Apple Silicon only")
    require(os.environ.get("GITHUB_ACTIONS") == "true" and
            (Path(os.environ["RUNNER_TEMP"]) / "at2.keychain-db").is_file(),
            "run only on a disposable runner with its temporary Keychain")
    verified = json.loads((P4 / "verified.json").read_text("utf8"))
    for lib in ("libpqmagic_std.a", "libsodium.a"):
        require(sha(P4 / "native" / lib) == verified["sha256"][lib], lib)
    OUT.mkdir(parents=True, exist_ok=True)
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
