"""Run only the ci-smoke desktop binary, with new synthetic profiles."""
from pathlib import Path
import os
import json
import platform
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager

ROOT = Path(__file__).resolve().parents[1]
PASS = b"PASS WebView IPC, desktop pairing, both directions, lock and resumed sends"


@contextmanager
def scratch():
    folder = tempfile.TemporaryDirectory(dir=ROOT / "build", prefix="desktop-smoke-")
    try:
        yield folder.name
    finally:
        # WebView2 may still hold handles or recreate Code Cache during shutdown.
        # Retry only transient Windows failures in this invocation's scratch tree.
        deadline = time.monotonic() + 20
        while True:
            try:
                folder.cleanup()
                break
            except OSError as error:
                if (os.name != "nt" or getattr(error, "winerror", None) not in (5, 32, 33, 145)
                        or time.monotonic() >= deadline):
                    raise
                time.sleep(.4)


def smoke(exe, shift=False):
    args = [exe.resolve(), "--profile=DesktopSmoke"]
    if shift:
        args.append("--shift-hotkeys")
    if os.name == "nt":
        args.append("--no-hotkeys")
    with scratch() as folder:
        sys.path.insert(0, str(ROOT / "scripts"))
        from macos_update import fixture
        args[0] = fixture(Path(folder), exe.resolve(), "win" if os.name == "nt" else platform.machine())
        result = subprocess.run(args, env=dict(os.environ, AT_SMOKE_DIR=folder),
                                capture_output=True, timeout=180)
        if result.returncode or PASS not in result.stdout:
            for line in result.stderr.decode("utf8", "replace").splitlines():
                if line.startswith(("Desktop smoke failed:", "Desktop initialization failed:", "thread ")):
                    print(line[:240])
            raise RuntimeError(f"desktop smoke did not finish, status {result.returncode}")
        if not all((Path(folder) / p / "profile.sqlite").is_file() for p in ("fresh", "fresh/peer")):
            raise RuntimeError("missing independent profiles")
    assert b"PASS shortcut swap, rebind and restore" in result.stdout
    print("PASS shortcut swap, rebind and restore")
    print(PASS.decode("ascii"))
    if "AT_RELEASE_VERIFY" in os.environ:
        assert b"PASS release metadata and all three signed packages" in result.stdout
        print("PASS release metadata and all three signed packages", "online" if "AT_LIVE_VERIFY" in os.environ else "offline")
    assert b"PASS signed updater:" in result.stdout
    print("PASS signed updater: offline, unchanged, downgrade, channel, architecture, signature, version, cancel and install")
    if sys.platform == "darwin" or os.environ.get("AT_MEASURE_OPEN"):
        print("PASS profile checkpoint, restore, repeat unlock and no overwrite", "Shift" if shift else "default")
        for line in result.stdout.splitlines():
            if line.startswith((b"OPEN_US ",b"DECRYPT_US ")):
                label, values = line.split(b" ", 1)
                timings = json.loads(values)
                assert len(timings) == 30 and all(isinstance(v,int) and v >= 0 for v in timings)
                if not shift:
                    out = ROOT / "build/p4/desktop"
                    out.mkdir(parents=True, exist_ok=True)
                    (out / (label.decode() + ".json")).write_bytes(values)


if __name__ == "__main__":
    smoke(Path(sys.argv[1]))
    if sys.platform == "darwin":
        smoke(Path(sys.argv[1]), shift=True)
