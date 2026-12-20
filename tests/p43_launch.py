"""Run only the ci-smoke desktop binary, with new synthetic profiles."""
from pathlib import Path
import os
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
        # WebView2 can retain a cache handle briefly after its parent exits.
        for attempt in range(31):
            try:
                folder.cleanup()
                break
            except PermissionError:
                if os.name != "nt" or attempt == 30:
                    raise
                time.sleep(.2)


def smoke(exe, shift=False):
    args = [exe.resolve(), "--profile=DesktopSmoke"]
    if shift:
        args.append("--shift-hotkeys")
    if os.name == "nt":
        args.append("--no-hotkeys")
    with scratch() as folder:
        result = subprocess.run(args, env=dict(os.environ, AT_SMOKE_DIR=folder),
                                capture_output=True, timeout=60)
        if result.returncode or PASS not in result.stdout:
            for line in result.stderr.decode("utf8", "replace").splitlines():
                if line.startswith(("Desktop smoke failed:", "Desktop initialization failed:", "thread ")):
                    print(line[:240])
            raise RuntimeError(f"desktop smoke did not finish, status {result.returncode}")
        if not all((Path(folder) / p / "profile.sqlite").is_file() for p in ("fresh", "fresh/peer")):
            raise RuntimeError("missing independent profiles")
    print(PASS.decode("ascii"))


if __name__ == "__main__":
    smoke(Path(sys.argv[1]))
    if sys.platform == "darwin":
        smoke(Path(sys.argv[1]), shift=True)
