"""Check the two desktop-generated packets against isolated copies of the P3 vaults."""
import argparse
from contextlib import ExitStack, closing
from pathlib import Path
import re
import sqlite3
import tempfile

from at2_two_processes import Peer, ROOT, digest

ALICE_BODY = "明天下午三点\n公园见 👋".encode()
BOB_BODY = ("好，到时见！\n" + "Bob 的本机验收回复。0123456789\n" * 28).encode()


def snapshot(source: Path, destination: Path):
    with closing(sqlite3.connect(source.as_uri() + "?mode=ro", uri=True)) as original:
        with closing(sqlite3.connect(destination)) as copy:
            original.backup(copy)


def verify(run: Path):
    parent = (ROOT / "build/p3").resolve()
    if run.parent != parent or not re.fullmatch(r"acceptance-\d{8}-\d{6}", run.name):
        raise SystemExit("Use an isolated P3 acceptance directory inside build/p3.")

    first = (run / "Alice-to-Bob.aigis").read_bytes()
    reply = (run / "AT2-密文.aigis").read_bytes()
    modified = (run / "Alice-to-Bob-tampered.aigis").read_bytes()
    init = (run / "AT2-邀请.aigis").read_bytes()
    response = (run / "AT2-应答.aigis").read_bytes()
    assert len(first) == 62 + len(ALICE_BODY)
    assert len(reply) == 62 + len(BOB_BODY)
    assert first[:5] == reply[:5] == b"AT\x02\x01\x10"
    sid = first[5:21].hex()
    assert first[5:21] == reply[5:21]
    assert (first[21], reply[21]) == (0, 1)
    assert modified == first[:-1] + bytes([first[-1] ^ 1])

    executable = ROOT / "build/p2/profile/at-profile.exe"
    with tempfile.TemporaryDirectory(dir=run, prefix="verify-") as folder, ExitStack() as stack:
        peers = []
        for name in ("Alice", "Bob"):
            source = (run / "data" / name / "profile.sqlite").resolve(strict=True)
            if not source.is_relative_to(run):
                raise SystemExit("The synthetic profile database must be inside the test directory.")
            dest = Path(folder) / name
            dest.mkdir()
            snapshot(source, dest / "profile.sqlite")
            peers.append(stack.enter_context(Peer(executable, dest)))

        alice, bob = peers
        for peer in peers:
            peer.command("id", "error Locked")
            peer.command("unlock", "unlocked")
        alice_id, bob_id = (peer.command("id").split()[1] for peer in peers)
        assert alice_id != bob_id
        for receiver, sender_id, role, packet, body in (
            (alice, bob_id, "A", reply, BOB_BODY),
            (bob, alice_id, "B", first, ALICE_BODY),
        ):
            for control in (init, response):
                receiver.file("control.aigis", control)
                receiver.command("view control.aigis", "error Protocol(WrongState)")
            assert receiver.command(f"status {sid}").split()[0] == f"ACTIVE_{role}"
            receiver.file("received.aigis", packet)
            for _ in range(3):
                observed = receiver.command("view received.aigis").split()[:4]
                assert observed == ["view", "peer", sender_id, digest(body)]
        bob.file("modified.aigis", modified)
        bob.command("view modified.aigis", "error Protocol(Verification)")
        for peer in peers:
            peer.stop()
    print("PASS desktop-created pair: ACTIVE after reopening, sender and UTF-8 bytes matched both ways")
    print("PASS tampered direct packet and controls rejected by the direct-message viewer")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("run", type=Path)
    verify(parser.parse_args().run.resolve(strict=True))
