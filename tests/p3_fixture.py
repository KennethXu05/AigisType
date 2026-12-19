"""Prepare synthetic P2-compatible profiles and AT2 frames for desktop smoke checks."""
import argparse
import base64
import json
from pathlib import Path

from at2_two_processes import Peer, ROOT, digest
from at2_profiles import pair

A_TEXT = "本地发送测试 · Alice"
B_TEXT = "你好，Alice 👋\r\n这是本地查看测试。"


def seed(folder):
    folder.mkdir(parents=True, exist_ok=True)
    data = folder / "data"
    data.mkdir(exist_ok=True)
    peer = ROOT / "build/p2/profile/at-profile.exe"
    with Peer(peer, data / "default") as a, Peer(peer, data / "fixture-bob") as b:
        a.command("create", "unlocked")
        b.command("create", "unlocked")
        alice = a.command("id").split()[1]
        bob = b.command("id").split()[1]
        sid = pair(a, b, "fixture")
        a.file("alice.txt", b"one")
        b.file("bob.txt", B_TEXT.encode())
        a.command(f"send {sid} alice.txt first.aigis", "sent")
        b.file("incoming.aigis", a.file("first.aigis"))
        assert b.command("view incoming.aigis").startswith("view peer ")
        b.command(f"send {sid} bob.txt reply.aigis", "sent")
        packet = b.file("reply.aigis")
        a.file("incoming.aigis", packet)
        assert a.command("view incoming.aigis").startswith("view peer ")
        a.command(f"edit {bob} {'本地 Bob 🐺'.encode().hex()} 1", "saved")
        a.stop()
        b.stop()
    (folder / "Bob-to-Alice.aigis").write_bytes(packet)
    transport = b"AT2." + base64.urlsafe_b64encode(packet).rstrip(b"=")
    (folder / "synthetic-transport.txt").write_bytes(transport)
    (folder / "fixture.json").write_text(json.dumps({
        "sid": sid, "alice": alice, "bob": bob,
        "incoming_plain_sha256": digest(B_TEXT.encode()),
        "outgoing_plain_sha256": digest(A_TEXT.encode()),
    }, indent=2), encoding="utf-8")
    print("PASS synthetic desktop fixture created with real PQMagic peer processes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    args = parser.parse_args()
    folder = args.folder.resolve()
    if not folder.is_relative_to((ROOT / "build/p3").resolve()):
        raise SystemExit("the smoke fixture must stay in the P3 build directory")
    seed(folder)
