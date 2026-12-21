"""Build and package the locked Windows desktop preview with project-local tools."""
import argparse
import json
from pathlib import Path
import shutil
import zipfile

from desktop_env import BUILD, DESKTOP, TARGET, WEB, environment, run
from desktop_notices import notices
from p0 import KIT, KIT_HASH, LOCK, ROOT, sha
from rust_env import TOOLS
from verify_p1 import SODIUM, stage


def prepare_windows_resources(env):
    if sha(KIT) != KIT_HASH:
        raise RuntimeError("native tool archive digest mismatch")
    kit = BUILD / "resource-tools"
    if not (kit / "mingw/bin/windres.exe").is_file():
        with zipfile.ZipFile(KIT) as archive:
            for info in archive.infolist():
                if info.filename.startswith("mingw/"):
                    if ".." in Path(info.filename).parts:
                        raise RuntimeError("invalid archive path")
                    archive.extract(info, kit)
    if sha(kit / "mingw/bin/gcc.exe") != LOCK[Path("mingw/bin/gcc.exe")]:
        raise RuntimeError("resource toolchain digest mismatch")
    import os
    env["PATH"] = str(kit / "mingw/bin") + os.pathsep + env["PATH"]


def build(deps_only=False, selection_check=False):
    BUILD.mkdir(parents=True, exist_ok=True)
    _, sodium = stage(TARGET)
    env = environment()
    prepare_windows_resources(env)
    cargo = TOOLS / "bin/cargo.exe"
    if selection_check:
        run([cargo, "build", "--release", "--offline", "--locked", "--example", "selection_check"], env)
        print("PASS selection check build", TARGET / "release/examples/selection_check.exe")
        return
    if deps_only:
        WEB.mkdir(parents=True, exist_ok=True)
        placeholder = WEB / "index.html"
        if not placeholder.exists():
            placeholder.write_text("<!doctype html><title>Preparing AigisType</title>", encoding="utf-8")
        run([cargo, "build", "--release", "--locked", "--offline"], env)
        return
    run(["npm.cmd", "run", "check"], env)
    run(["npm.cmd", "run", "build"], env)
    run([cargo, "fmt", "--all", "--", "--check"], env)
    run([cargo, "clippy", "--release", "--locked", "--offline", "--all-targets", "--", "-D", "warnings"], env)
    run([cargo, "test", "--release", "--locked", "--offline"], env)
    run([cargo, "build", "--release", "--locked", "--offline"], env)
    package(TARGET, sodium)


def package(target, sodium, registry=None):
    from macos_update import portable_archive, payload_name
    version = json.loads((DESKTOP / "tauri.conf.json").read_text("utf8"))["version"]
    folder = ROOT / "build/p4" / f"windows-{version}"
    output = folder / "portable"
    output.mkdir(parents=True, exist_ok=True)
    exe = (target / "release/aigis-type.exe").read_bytes()
    if any(path.encode(enc) in exe for path in (str(ROOT), ROOT.as_posix()) for enc in ("utf8", "utf-16-le")):
        raise RuntimeError("desktop executable contains a local build path")
    shutil.copyfile(target / "release/aigis-type.exe", output / "AigisType.exe")
    shutil.copyfile(target / "release/WebView2Loader.dll", output / "WebView2Loader.dll")
    (output / SODIUM.name).write_bytes(sodium)
    shutil.copyfile(ROOT / "docs/p35-quickstart.md", output / "QQ试用步骤.md")
    (output / "THIRD-PARTY.md").write_text(notices(output / "WebView2Loader.dll", registry), encoding="utf-8")
    dest = folder / f"AigisType-v{version}-preview-Windows-x64-portable.zip"
    with zipfile.ZipFile(dest, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for file in sorted(output.iterdir()):
            if file.is_file() and file.name in ("AigisType.exe", "libsodium.dll", "WebView2Loader.dll", "QQ试用步骤.md", "THIRD-PARTY.md"):
                archive.write(file, "AigisType/" + file.name)
    with zipfile.ZipFile(dest) as archive:
        if archive.testzip() is not None or len(archive.namelist()) != 5:
            raise RuntimeError("portable ZIP verification failed")
    payload = folder / payload_name("win")
    portable_archive(output, payload, version)
    (folder / "SHA256.txt").write_text("".join(f"{sha(p)}  {p.name}\n" for p in (dest, payload)), encoding="ascii")

    print(f"PASS desktop portable build {dest} SHA-256 {sha(dest)}")


if __name__ == "__main__":
    args = argparse.ArgumentParser(description=__doc__)
    mode = args.add_mutually_exclusive_group()
    mode.add_argument("--deps-only", action="store_true")
    mode.add_argument("--selection-check", action="store_true",
                      help="Build the separate, one-shot Windows text pattern checker")
    mode.add_argument("--selection-preview", action="store_true",
                      help="Compatibility alias for the current preview")
    options = args.parse_args()
    build(deps_only=options.deps_only, selection_check=options.selection_check)
