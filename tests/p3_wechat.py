"""Create fresh, separate desktop test profiles in the project. Never reuse user data."""
import base64
import tempfile
from pathlib import Path

from at2_profiles import pair
from at2_two_processes import ROOT, Peer, digest


def seed(folder: Path):
    peer = ROOT / "build/p2/profile/at-profile.exe"
    names = ("Alice", "Bob")
    profiles = [folder / name / "data/default" for name in names]
    if any(path.exists() for path in profiles):
        raise SystemExit("Test profiles already exist. Refusing to overwrite.")
    folder.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=folder) as tmp:
        paths = [Path(tmp) / name for name in names]
        with Peer(peer, paths[0]) as a, Peer(peer, paths[1]) as b:
            for port in (a, b):
                port.command("create", "unlocked")
            ids = [port.command("id").split()[1] for port in (a, b)]
            assert ids[0] != ids[1] and a.process.pid != b.process.pid
            sid = pair(a, b, "wechat")
            for i, (sender, receiver) in enumerate(((a, b), (b, a))):
                body = f"AT2 local test from {names[i]}".encode()
                sender.file("body.txt", body)
                sender.command(f"send {sid} body.txt sent.aigis", "sent")
                receiver.file("received.aigis", sender.file("sent.aigis"))
                expected = f"view peer {ids[i]} {digest(body)} "
                assert receiver.command("view received.aigis").startswith(expected)
            assert a.command(f"status {sid}").startswith("ACTIVE_A ")
            assert b.command(f"status {sid}").startswith("ACTIVE_B ")
            for i, port in enumerate((a, b)):
                j = 1 - i
                port.command(f"edit {ids[j]} {names[j].encode().hex()} 1", "saved")
                port.stop()
        for src, dest in zip(paths, profiles):
            assert not (src / "profile.sqlite-wal").exists()
            dest.mkdir(parents=True)
            with (dest / "profile.sqlite").open("xb") as db:
                db.write((src / "profile.sqlite").read_bytes())
        # Ensure the two profiles work at their final paths after restart.
        for i, dest in enumerate(profiles):
            with Peer(peer, dest) as port:
                port.command("unlock", "unlocked")
                assert port.command("id").split()[1] == ids[i]
                assert port.command(f"status {sid}").startswith("ACTIVE_")
                port.stop()
        packet = (paths[0] / "sent.aigis").read_bytes()
        with (folder / "Alice-to-Bob.txt").open("xb") as file:
            file.write(b"AT2." + base64.urlsafe_b64encode(packet).rstrip(b"="))
    print("PASS two real AT2 peers, both plaintext digests, ACTIVE profiles after restart")


if __name__ == "__main__":
    seed(ROOT / "build/p3/wechat-check")
