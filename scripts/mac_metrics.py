"""Measure native menu-bar application launch and idle costs on the disposable Mac."""
from contextlib import contextmanager
import json
import math
import platform
import statistics
import subprocess
import time


def stats(samples):
    if len(samples) != 30 or not all(isinstance(v, int) and v >= 0 for v in samples):
        raise ValueError("incomplete timings")
    return dict(samples_us=samples, median_us=statistics.median(samples),
                p95_us=sorted(samples)[math.ceil(0.95 * len(samples)) - 1])


def process_sample(pid):
    # Values for the main process only. Do not collect process lists or window titles.
    cpu, rss = subprocess.check_output(["ps", "-p", str(pid), "-o", "time=", "-o", "rss="],
                                       text=True).strip().split()
    seconds = 0
    for value in cpu.split(":"):
        seconds = seconds * 60 + float(value)
    return seconds, int(rss)


@contextmanager
def launch(binary, observer, hidden):
    started = time.perf_counter()
    args = [binary, "--profile=PackagePreview"]
    if hidden:
        args.append("--start-hidden")
    with subprocess.Popen(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as child:
        try:
            subprocess.run([observer, str(child.pid)], check=True, timeout=35)
            yield child.pid, round(1000 * (time.perf_counter() - started), 3)
            if child.poll() is not None:
                raise RuntimeError("preview exited")
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()


def measure(binary, out):
    observer = out / "native-tests"
    launch_ms = []
    for _ in range(3):
        with launch(binary, observer, False) as (_, elapsed):
            launch_ms.append(elapsed)
    with launch(binary, observer, True) as (pid, hidden_ms):
        time.sleep(5)
        start_cpu, initial_rss = process_sample(pid)
        start = time.monotonic()
        resident = [initial_rss]
        for _ in range(12):
            time.sleep(5)
            end_cpu, rss = process_sample(pid)
            resident.append(rss)
        interval = time.monotonic() - start
    data = dict(system=platform.platform(), arch=platform.machine(), launch_ms=launch_ms,
                hidden_launch_ms=hidden_ms, idle_seconds=round(interval, 3),
                main_cpu_percent=round(100 * (end_cpu - start_cpu) / interval, 4),
                main_rss_kib=resident, median_rss_kib=statistics.median(resident))
    for name in ["OPEN_US", "DECRYPT_US"]:
        data[name] = stats(json.loads((out / (name + ".json")).read_text("ascii")))
    (out / "timings.json").write_text(json.dumps(data, indent=2), encoding="utf8")
    print("PASS main-process idle, app launch, synthetic contacts dispatch, 30-byte decrypt", data)
