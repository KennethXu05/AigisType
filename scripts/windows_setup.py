"""Build the per-user setup from exactly the files in the portable package."""
from pathlib import Path
import json
import os
import subprocess
import tempfile
import time
import zipfile

from verify_p4 import OUT, ROOT, fetch, require, sha
from macos_update import WINDOWS_FILES
from mac_metrics import stats


def build(version):
    archive = ROOT / "third_party/nsis-3.13.zip"
    fetch(archive, "https://github.com/tauri-apps/binary-releases/releases/download/nsis-3.13/nsis-3.13.zip",
          "ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8")
    folder = OUT / f"windows-{version}"
    installer = folder / f"AigisType-v{version}-beta-Windows-x64-Setup.exe"
    with tempfile.TemporaryDirectory(dir=OUT) as work:
        with zipfile.ZipFile(archive) as z:
            z.extractall(work)
        nsis = Path(work) / "nsis-3.13/Bin/makensis.exe"
        subprocess.run([nsis, "/V2", "/INPUTCHARSET", "UTF8", f"/DSOURCE={folder / 'portable'}",
                        f"/DVERSION={version}", f"/DOUTPUT={installer}", ROOT / "scripts/windows_setup.nsi"],
                       check=True, timeout=120)
    checks = folder / "SHA256.txt"
    records = [line for line in checks.read_text("ascii").splitlines() if not line.endswith(installer.name)]
    checks.write_text("\n".join(records + [f"{sha(installer)}  {installer.name}"]) + "\n", encoding="ascii")
    return installer


def verify(installer, version, upload):
    import winreg
    require(os.environ.get("GITHUB_ACTIONS") == "true" and os.environ.get("AT_HOSTED") == "github-hosted",
            "only exercise setup on a disposable hosted runner")
    local = Path(os.environ["LOCALAPPDATA"])
    root = local / "Programs/AigisType"
    data = local / "AigisType/data"
    shortcut = Path(os.environ["APPDATA"]) / "Microsoft/Windows/Start Menu/Programs/AigisType.lnk"
    key = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\AigisType"

    def registered():
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key, 0, winreg.KEY_READ | winreg.KEY_WOW64_64KEY) as k:
                return winreg.QueryValueEx(k, "DisplayVersion")[0]
        except FileNotFoundError:
            return None

    def setup(code=0):
        result = subprocess.run([installer, "/S"], timeout=90)
        require(result.returncode == code, f"unexpected setup status {result.returncode}, expected {code}")
        require(registered() == version and shortcut.is_file() and (root / "installed.flag").is_file(), "registration")
        for name in WINDOWS_FILES:
            require(sha(root / name) == sha(installer.parent / "portable" / name), name)

    require(not any(p.exists() for p in [root, data.parent, shortcut]) and registered() is None, "not a clean user")
    setup()
    sentinel = data / "SetupTest/preserve.txt"
    sentinel.parent.mkdir(parents=True)
    sentinel.write_bytes(b"unchanged")
    disabled = data / ".updates/disabled"
    disabled.parent.mkdir()
    disabled.write_bytes(b"off")
    (root / "THIRD-PARTY.md").unlink()
    setup()
    started = time.monotonic()
    with subprocess.Popen([root / "AigisType.exe", "--no-hotkeys", "--start-hidden", "--profile=SetupTest"]) as app:
        try:
            while not (data / ".updates/running.lock").is_file():
                require(app.poll() is None and time.monotonic() - started < 40, "installed desktop startup")
                time.sleep(.02)
            launch = round((time.monotonic() - started) * 1000, 2)
            setup(2)
            require(not (root / "data").exists() and (sentinel.parent / "webview").is_dir(), "profile path")
            command = """
            Start-Sleep -Seconds 5
            $p=Get-Process -Id PID_NUMBER -ErrorAction Stop
            $start=$p.CPU
            $watch=[Diagnostics.Stopwatch]::StartNew()
            $rss=1..12 | ForEach-Object {Start-Sleep -Seconds 5; $p.Refresh(); $p.WorkingSet64 / 1KB}
            @{main_cpu_percent=100*($p.CPU-$start)/$watch.Elapsed.TotalSeconds
              idle_seconds=$watch.Elapsed.TotalSeconds
              main_rss_kib=$rss} | ConvertTo-Json -Compress
            """
            metrics = json.loads(subprocess.check_output(["pwsh", "-NoProfile", "-Command",
                                                         command.replace("PID_NUMBER", str(app.pid))], timeout=100))
            require(app.poll() is None and min(metrics["main_rss_kib"]) > 0, "idle")
        finally:
            if app.poll() is None:
                app.terminate()
    metrics["hidden_launch_to_lock_ms"] = launch
    for name in ("OPEN_US", "DECRYPT_US"):
        metrics[name] = stats(json.loads((OUT / "desktop" / (name + ".json")).read_text("ascii")))
    (upload / "timings.json").write_text(json.dumps(metrics, indent=2), encoding="ascii")
    time.sleep(2)
    subprocess.run([root / "Uninstall.exe", "/S"], timeout=60, check=True)
    for _ in range(150):
        if not root.exists():
            break
        time.sleep(.2)
    require(not root.exists() and not shortcut.exists() and registered() is None, "uninstall")
    require(sentinel.read_bytes() == b"unchanged" and disabled.read_bytes() == b"off", "data preservation")
    print("PASS per-user install, file identity, repair, running lock, idle, uninstall and profile retention")


if __name__ == "__main__":
    print(build(json.loads((ROOT / "crates/at-desktop/tauri.conf.json").read_text("utf8"))["version"]))
