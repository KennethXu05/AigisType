"""Exercise P2 on two independent Windows processes, then reopen their SQLite profiles."""
from contextlib import ExitStack
from pathlib import Path
import sys
import tempfile

from at2_two_processes import Peer, ROOT, damaged, digest

if not __debug__:
    raise RuntimeError("Run the integration suite with Python assertions enabled")


def pair(a, b, prefix):
    _, h = a.command(f"invite {prefix}-init.aigis").split()
    init = a.file(f"{prefix}-init.aigis")
    b.file(f"{prefix}-init.aigis", init)
    b_state = b.command(
        f"accept {prefix}-init.aigis {digest(init)} {prefix}-resp.aigis"
    ).split()
    response = b.file(f"{prefix}-resp.aigis")
    a.file(f"{prefix}-resp.aigis", response)
    a_state = a.command(f"response {prefix}-resp.aigis").split()
    assert a_state[0] == "CHECK_A" and b_state[0] == "CHECK_B"
    assert a_state[1:3] == b_state[1:3]
    assert len(a_state[4:]) == 8 and a_state[4:] == b_state[4:]
    a.command(f"confirm {h} match", "READY_A")
    b.command(f"confirm {h} match", "WAIT_FIRST_B")
    return a_state[2]


def run(executable):
    a_text = "明天三点见 👋\r\n".encode()
    b_text = "收到，Alice 🐺".encode()
    private_a = "室友小王 🐺".encode()
    private_b = "我的搭档".encode()
    with tempfile.TemporaryDirectory(dir=ROOT / "build/p2", prefix="profiles-") as d:
        folder = Path(d)
        alice, bob = folder / "alice", folder / "bob"
        with Peer(executable, alice) as a, Peer(executable, bob) as b:
            assert a.process.pid != b.process.pid
            for port in (a, b):
                port.command("id", "error Locked")
                port.command("create", "unlocked")
                port.command("create", "error Exists")
            a_id_line, b_id_line = a.command("id"), b.command("id")
            a_id, b_id = a_id_line.split()[1], b_id_line.split()[1]
            assert a_id != b_id
            sid = pair(a, b, "first")
            a.file("alice-body.txt", a_text)
            b.file("bob-body.txt", b_text)
            a.command(f"send {sid} alice-body.txt sent.aigis", "sent")
            b.file("inbox.aigis", a.file("sent.aigis"))
            assert b.command("view inbox.aigis").startswith(f"view peer {a_id} {digest(a_text)} ")
            b.command(f"send {sid} bob-body.txt reply.aigis", "sent")
            a.file("inbox.aigis", b.file("reply.aigis"))
            assert a.command("view inbox.aigis").startswith(f"view peer {b_id} {digest(b_text)} ")
            a.command(f"edit {b_id} {private_a.hex()} 1 {'室友'.encode().hex()}", "saved")
            b.command(f"edit {a_id} {private_b.hex()} 0", "saved")
            a_state, b_state = a.command(f"status {sid}"), b.command(f"status {sid}")
            assert a_state.startswith("ACTIVE_A ") and b_state.startswith("ACTIVE_B ")
            a.command("lock", "locked")
            a.command("view inbox.aigis", "error Locked")
            a.command("unlock", "unlocked")
            a.command("id", a_id_line)
            a.command("view inbox.aigis", f"view peer {b_id} {digest(b_text)} {private_a.hex()}")
            a.stop()
            b.stop()

        with Peer(executable, alice) as a, Peer(executable, bob) as b:
            a.command("id", "error Locked")
            b.command("id", "error Locked")
            a.command("unlock", "unlocked")
            b.command("unlock", "unlocked")
            a.command("id", a_id_line)
            b.command("id", b_id_line)
            a.command(f"status {sid}", a_state)
            b.command(f"status {sid}", b_state)
            a.command("view sent.aigis", f"view own {a_id} {digest(a_text)} -")
            b.command("view reply.aigis", f"view own {b_id} {digest(b_text)} -")
            a.command(f"edit {b_id} {'Bob'.encode().hex()} 1", "saved")
            record = a.command(f"contacts {'Bob'.encode().hex()}").split()
            assert record == ["contacts", f"{b_id},{sid},{a_state.split()[1]},1,426f62"]
            a.command(f"status {sid}", a_state)
            for _ in range(3):
                a.command("view inbox.aigis", f"view peer {b_id} {digest(b_text)} 426f62")
                b.command("view inbox.aigis", f"view peer {a_id} {digest(a_text)} {private_b.hex()}")
            a.file("damaged.aigis", damaged(a.file("inbox.aigis"), -1))
            a.command("view damaged.aigis", "error Protocol(Verification)")
            a.command("delete-confirm", "error InvalidContact")
            a.command(f"delete-plan {b_id}", "confirmation required")
            a.command("view inbox.aigis", f"view peer {b_id} {digest(b_text)} 426f62")
            a.command("delete-confirm", "revoked")
            a.command("view inbox.aigis", "error Protocol(Unknown)")
            a.stop()
            b.stop()

        with Peer(executable, alice) as a:
            a.command("unlock", "unlocked")
            a.command("id", a_id_line)
            a.command("contacts -", "contacts")
            a.command("view inbox.aigis", "error Protocol(Unknown)")
            a.command("view sent.aigis", "error Protocol(Unknown)")
            a.stop()
        print("PASS CT-01/02 DM-04 two Windows profiles survive lock and process restarts, rename is local, deletion stays in force")

        with ExitStack() as stack:
            a = stack.enter_context(Peer(executable, folder / "pending-alice"))
            b = stack.enter_context(Peer(executable, folder / "pending-bob"))
            a.command("create", "unlocked")
            b.command("create", "unlocked")
            a_id_line = a.command("id")
            sid = pair(a, b, "pending")
            a.file("body.txt", b"synthetic first")
            a.command(f"send {sid} body.txt initial.aigis", "sent")
            b.file("initial.aigis", a.file("initial.aigis"))
            assert b.command("view initial.aigis").startswith("view peer ")
            assert b.command(f"status {sid}").startswith("ACTIVE_B ")
            a.stop()
            reopened = stack.enter_context(Peer(executable, folder / "pending-alice"))
            reopened.command("unlock", "unlocked")
            reopened.command("id", a_id_line)
            reopened.command("response pending-resp.aigis", "error Protocol(Unknown)")
            reopened.command(f"status {sid}", "error Protocol(Unknown)")
            assert b.command(f"status {sid}").startswith("ACTIVE_B ")
            reopened.stop()
            b.stop()
        print("PASS PK-03 pending state is dropped on process restart, the other side's ACTIVE state stays usable")


if __name__ == "__main__":
    run(Path(sys.argv[1]).resolve())
