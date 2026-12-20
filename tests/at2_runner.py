"""Preserve the two local peers between Actions steps. Rehearse offline with 'local'."""
from contextlib import closing
from pathlib import Path
import os
import subprocess
import sys
import tempfile
import time
import traceback

from at2_exchange import PHASES, MAX_ENVELOPE, ROOT, host, validate

HERE = Path(__file__).resolve()
OUT = ROOT / "build/p4"
CHANNEL = OUT / "exchange"
EXE = OUT / "cargo/release" / ("at-profile.exe" if os.name == "nt" else "at-profile")
STEPS = (*PHASES, "done")


def post(path, data):
    temp = path.with_suffix(".part")
    temp.write_bytes(data)
    temp.replace(path)


def wait(folder, name, seconds=600):
    deadline = time.monotonic() + seconds
    path = folder / name
    while not path.is_file():
        if (folder / "failed").exists():
            raise RuntimeError((folder / "failed").read_text("utf8"))
        if time.monotonic() > deadline:
            raise TimeoutError(name)
        time.sleep(0.2)
    if path.stat().st_size > MAX_ENVELOPE:
        raise ValueError("oversized exchange envelope")
    return path.read_bytes()


def worker(folder, executable):
    try:
        with closing(host(executable)) as session:
            outgoing = next(session)
            for phase in PHASES:
                validate(phase, outgoing)
                post(folder / (phase + ".bin"), outgoing)
                incoming = wait(folder, phase + ".in", 1320 if phase == "invite" else 600)
                try:
                    outgoing = session.send(incoming)
                except StopIteration:
                    if phase != PHASES[-1]:
                        raise RuntimeError("premature end of handshake") from None
                    break
            else:
                raise RuntimeError("unexpected additional exchange")
        post(folder / "done", b"ok")
    except BaseException as exc:
        # No command arguments, return values, packet contents or profile paths in CI logs.
        frame = traceback.extract_tb(exc.__traceback__)[-1]
        post(folder / "failed", f"{type(exc).__name__} in {frame.name} line {frame.lineno}".encode())
        raise


def start(folder, executable):
    folder.mkdir()
    return subprocess.Popen([sys.executable, "-B", HERE, "worker", folder, executable],
                            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                            stderr=subprocess.DEVNULL, start_new_session=os.name != "nt")


def ready(folder, phase):
    if phase == "done":
        assert wait(folder, phase, 60) == b"ok"
        print("PASS both roles, tamper rejection, lock, restart and fresh sends")
    else:
        data = wait(folder, phase + ".bin", 60)
        validate(phase, data)
        print("Ready", phase, len(data))
        return data


def exchange(phase):
    # Only the foreground step receives a read-only token. Scope downloads to this
    # workflow run AND attempt. Never execute, unpack or follow a path from a peer.
    other = {"Windows": "macOS", "macOS": "Windows"}[os.environ["RUNNER_OS"]]
    pair = os.environ["AT2_PAIR"]
    if pair not in ("arm64", "x86_64"):
        raise ValueError("unknown exchange pair")
    name = f"at2-{pair}-{other}-{os.environ['GITHUB_RUN_ATTEMPT']}-{phase}"
    deadline = time.monotonic() + (1200 if phase == "invite" else 480)
    while time.monotonic() < deadline:
        with tempfile.TemporaryDirectory(dir=OUT) as temp:
            result = subprocess.run(["gh", "run", "download", os.environ["GITHUB_RUN_ID"],
                                     "--repo", os.environ["GITHUB_REPOSITORY"],
                                     "--name", name, "--dir", temp],
                                    capture_output=True, timeout=45)
            if result.returncode == 0:
                file = Path(temp) / (phase + ".bin")
                if file.is_symlink() or not file.is_file() or file.stat().st_size > MAX_ENVELOPE:
                    raise ValueError("invalid artifact")
                data = file.read_bytes()
                validate(phase, data)
                post(CHANNEL / (phase + ".in"), data)
                ready(CHANNEL, STEPS[STEPS.index(phase) + 1])
                return
        time.sleep(6)
    raise TimeoutError(name)


def local(left, right):
    with tempfile.TemporaryDirectory(dir=OUT) as temp:
        folders = [Path(temp) / side for side in ("left", "right")]
        workers = []
        try:
            for folder, exe in zip(folders, (left, right)):
                workers.append(start(folder, exe.resolve()))
            for phase in PHASES:
                packets = [ready(folder, phase) for folder in folders]
                for folder, data in zip(folders, reversed(packets)):
                    post(folder / (phase + ".in"), data)
            for folder in folders:
                ready(folder, "done")
            for proc in workers:
                assert proc.wait(timeout=10) == 0
        finally:
            for folder, proc in zip(folders, workers):
                if proc.poll() is None and not (folder / "failed").exists():
                    post(folder / "failed", b"local test stopping")
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait()


if __name__ == "__main__":
    if sys.argv[1] == "local":
        local(Path(sys.argv[2]), Path(sys.argv[-1]))
    elif sys.argv[1] == "worker":
        worker(Path(sys.argv[2]), Path(sys.argv[3]))
    elif sys.argv[1] == "start":
        start(CHANNEL, EXE)
        ready(CHANNEL, "invite")
    elif sys.argv[1] in PHASES:
        exchange(sys.argv[1])
    else:
        raise SystemExit("unknown stage")
