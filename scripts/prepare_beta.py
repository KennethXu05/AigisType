"""Sign only the release tag's previously tested artifacts, never build with release keys."""
from pathlib import Path
import hashlib
import json
import os
import shutil
import tarfile
import zipfile

from macos_update import ROOT, TARGETS, WINDOWS_FILES, entry, payload_name, sign

DESKTOP = ROOT / "crates/at-desktop"
VERSION = json.loads((DESKTOP / "tauri.conf.json").read_text("utf8"))["version"]
TAG = f"v{VERSION}-beta"
BASE = "https://github.com/KennethXu05/AigisType"
OUTPUT = ROOT / "build/beta"
INPUT = ROOT / "build/verified"


def require(test):
    if not test:
        raise ValueError("unexpected beta input")


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def collect():
    OUTPUT.mkdir(parents=True)
    for arch in TARGETS:
        group = "windows-x64" if arch == "win" else f"macos-{arch}"
        folder = INPUT / f"desktop-{group}-{os.environ['BUILD_ATTEMPT']}"
        checks = {name: h for h, name in [line.split() for line in (folder / "SHA256.txt").read_text().splitlines()]}
        installer = (f"AigisType-v{VERSION}-preview-Windows-x64-portable.zip" if arch == "win"
                     else f"AigisType-macOS-{arch}.dmg")
        payload = payload_name(arch)
        files = [installer, payload]
        if arch == "win":
            setup = f"AigisType-v{VERSION}-beta-Windows-x64-Setup.exe"
            files.append(setup)
            with (folder / setup).open("rb") as binary:
                require(binary.read(2) == b"MZ")
        for name in files:
            file = folder / name
            require(file.is_file() and not file.is_symlink() and 0 < file.stat().st_size <= 128*1024*1024)
            require(digest(file) == checks[name])
            shutil.copyfile(file, OUTPUT / name)
        if arch == "win":
            with zipfile.ZipFile(folder / installer) as z, tarfile.open(folder / payload) as t:
                names = {"AigisType/" + n for n in WINDOWS_FILES}
                require(len(z.namelist()) == len(names) and set(z.namelist()) == names and z.testzip() is None)
                require(len(t.getnames()) == len(names)+1 and set(t.getnames()) == {*WINDOWS_FILES, "version.txt"})
                require(t.extractfile("version.txt").read().decode("ascii") == VERSION)
                for name in WINDOWS_FILES:
                    require(t.extractfile(name).read() == z.read("AigisType/" + name))
        else:
            with (folder / installer).open("rb") as dmg:
                dmg.seek(-512, 2)
                require(dmg.read(4) == b"koly")
            with zipfile.ZipFile(folder / f"AigisType-macOS-{arch}.zip") as z, tarfile.open(folder / payload) as t:
                names = {i.filename for i in z.infolist() if not i.is_dir()}
                require(len(names) == len(t.getnames()) == 7 and names == set(t.getnames()))
                for member in t:
                    require(member.isfile() and t.extractfile(member).read() == z.read(member.name))


def sign_outputs():
    notes = (ROOT / "docs/beta-notes.md").read_text("utf8").strip()
    require(0 < len(notes) <= 700)
    manifest = dict(product="AigisType", channel="beta", version=VERSION, notes=notes, platforms={})
    for arch, target in TARGETS.items():
        file = OUTPUT / payload_name(arch)
        signature = sign(file, VERSION)
        manifest["platforms"][target] = entry(file, signature, arch, VERSION)
    path = OUTPUT / "latest.json"
    path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2)+"\n", encoding="utf8")
    sign(path, VERSION)
    files = sorted(OUTPUT.iterdir())
    require(len(files) == 12)
    (OUTPUT / "SHA256.txt").write_text("".join(f"{digest(p)}  {p.name}\n" for p in files), encoding="ascii")
    links = f"{BASE}/releases/download/{TAG}"
    (ROOT / "build/notes.md").write_text(f"""## Windows 与 macOS 测试版

{notes}

### 下载安装

| 适用系统 | 文件 |
| --- | --- |
| Windows 11 x64 | [当前用户安装版 EXE]({links}/AigisType-v{VERSION}-beta-Windows-x64-Setup.exe) |
| Windows 11 x64 | [便携版 ZIP]({links}/AigisType-v{VERSION}-preview-Windows-x64-portable.zip) |
| macOS 15+ · Apple Silicon | [M 系列 DMG]({links}/AigisType-macOS-arm64.dmg) |
| macOS 15+ · Intel | [Intel DMG]({links}/AigisType-macOS-x86_64.dmg) |

[核对 SHA-256]({links}/SHA256.txt) · [Windows 操作与迁移]({BASE}/blob/{TAG}/docs/p35-quickstart.md) · [Mac 操作与权限]({BASE}/blob/{TAG}/docs/macOS-preview.md) · [自动测试]({BASE}/actions/runs/{os.environ['BUILD_RUN']})

0.4.0 及更早的用户需手动升级一次。先退出所有实例并备份。Windows 便携版保留原 data 目录，Mac 保留原资料库和钥匙串。请下载上表对应的安装包，其他 tar.gz、签名和清单供更新器使用。

自动检查默认开启，可以从托盘或菜单栏关闭。检查会访问 GitHub 公开版本信息，不上传身份或聊天数据。请仅用测试身份和非敏感消息。聊天软件仍可读取发送前的草稿。

更新包和清单使用项目专用密钥签名。Windows EXE 未做平台代码签名，Mac 应用使用临时签名，未做 Developer ID 签名或公证，系统可能阻止启动。真实聊天窗口、输入法与系统权限仍需实机验证。
""", encoding="utf8")


if __name__ == "__main__":
    require(os.environ["GITHUB_REF"] == f"refs/tags/{TAG}")
    require(os.environ["GITHUB_REPOSITORY"] == "KennethXu05/AigisType")
    require(os.environ["BUILD_RUN"].isdigit() and os.environ["BUILD_ATTEMPT"].isdigit())
    collect()
    sign_outputs()
