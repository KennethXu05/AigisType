"""Measure 30 full request/response opens on an authenticated 30-byte AT2 file."""
import json
import statistics
import tempfile
import time
from pathlib import Path

from at2_profiles import pair
from at2_two_processes import Peer, ROOT, digest

message = b"0123456789" * 3
executable = ROOT / "build/p2/profile/at-profile.exe"
parent = ROOT / "build/p3"

with tempfile.TemporaryDirectory(dir=parent, prefix="bench-") as folder:
    base = Path(folder)
    with Peer(executable, base / "a") as a, Peer(executable, base / "b") as b:
        a.command("create", "unlocked")
        b.command("create", "unlocked")
        sid = pair(a, b, "timing")
        a_id = a.command("id").split()[1]
        a.file("plaintext.txt", message)
        a.command(f"send {sid} plaintext.txt sent.aigis", "sent")
        b.file("sample.aigis", a.file("sent.aigis"))
        expected = f"view peer {a_id} {digest(message)}"
        assert b.command("view sample.aigis").startswith(expected)
        samples = []
        for _ in range(30):
            start = time.perf_counter_ns()
            assert b.command("view sample.aigis").startswith(expected)
            samples.append((time.perf_counter_ns() - start) / 1_000_000)
        a.stop()
        b.stop()
result = dict(bytes=len(message), runs=len(samples), method="P2 receive command, includes file, SQLite and IPC",
              median_ms=round(statistics.median(samples), 3), p95_ms=round(sorted(samples)[28], 3))
print(json.dumps(result))
