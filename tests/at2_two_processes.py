"""Run AT2 through two independent Windows processes with separate synthetic test directories."""
from contextlib import ExitStack
import hashlib
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]

if not __debug__:
    raise RuntimeError("Run the integration suite with Python assertions enabled")

def digest(data):
    return hashlib.sha256(data).hexdigest()


class Peer:
    def __init__(self, executable, directory):
        self.directory = directory
        self.directory.mkdir(exist_ok=True)
        self.process = subprocess.Popen(
            [executable], cwd=directory, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, encoding="ascii",
        )
        self.lines = queue.Queue()
        self.reader = threading.Thread(target=self._read, daemon=True)
        self.reader.start()

    def __enter__(self):
        try:
            assert self.read() == "ready"
        except BaseException:
            self.__exit__()
            raise
        return self

    def __exit__(self, *_):
        if self.process.poll() is None:
            self.process.kill()
        self.process.wait(timeout=5)
        self.reader.join(timeout=5)
        for pipe in (self.process.stdin, self.process.stdout, self.process.stderr):
            pipe.close()

    def _read(self):
        try:
            for line in self.process.stdout:
                self.lines.put(line.rstrip("\r\n"))
        finally:
            self.lines.put(None)

    def read(self):
        line = self.lines.get(timeout=15)
        if line is None:
            raise RuntimeError(f"peer exited before answering ({self.process.wait(timeout=5)})")
        return line

    def command(self, command, expected=None):
        self.process.stdin.write(command + "\n")
        self.process.stdin.flush()
        result = self.read()
        if expected is not None:
            assert result == expected, (command.split()[0], result, expected)
        return result

    def file(self, name, data=None):
        file = self.directory / name
        if data is None:
            return file.read_bytes()
        file.write_bytes(data)

    def stop(self, command="quit"):
        self.command(command, "closed")
        assert self.process.wait(timeout=5) == 0
        assert self.process.stderr.read() == ""


def damaged(data, offset):
    result = bytearray(data)
    result[offset] ^= 1
    return bytes(result)


def pair(a, b):
    assert a.process.pid != b.process.pid
    a_id = a.command("id").split()[1]
    b_id = b.command("id").split()[1]
    assert a_id != b_id
    stage, h = a.command("invite init.aigis").split()
    assert stage == "WAIT_RESP"
    m1 = a.file("init.aigis")
    assert len(m1) == 4782 and m1[:5] == b"AT\x02\x01\x01"
    a.command("invite-again " + h + " same-init.aigis", "saved")
    assert a.file("same-init.aigis") == m1
    a.command("preview init.aigis", "error Verification")
    b.file("init.aigis", m1)
    b.file("tampered.aigis", damaged(m1, -1))
    b.command("preview tampered.aigis", "error Verification")
    assert b.command("preview init.aigis") == f"preview {h} {a_id} {digest(m1)}"
    b.command(f"accept init.aigis {'0' * 64} resp.aigis", "error Verification")
    b_words = b.command(f"accept init.aigis {digest(m1)} resp.aigis").split()
    assert b_words[:2] == ["CHECK_B", h]
    m2 = b.file("resp.aigis")
    assert len(m2) == 4894 and m2[:5] == b"AT\x02\x01\x02"
    b.command(f"response-again {h} same-resp.aigis", "saved")
    assert b.file("same-resp.aigis") == m2
    b.command(f"accept init.aigis {digest(m1)} repeated-resp.aigis", " ".join(b_words))
    assert b.file("repeated-resp.aigis") == m2
    b.file("wrong-step.aigis", m2)
    b.command("response wrong-step.aigis", "error Conflict")
    a.file("resp.aigis", m2)
    a.file("wrong-h.aigis", damaged(m2, 5))
    a.file("wrong-hash.aigis", damaged(m2, 21))
    a.file("tampered.aigis", damaged(m2, -1))
    a.command("response wrong-h.aigis", "error Unknown")
    a.command("response wrong-hash.aigis", "error Verification")
    a.command("response tampered.aigis", "error Verification")
    a.command(f"pending {h}", "WAIT_RESP")
    a_words = a.command("response resp.aigis").split()
    sid = a_words[2]
    assert a_words[:4] == ["CHECK_A", h, sid, b_id]
    assert b_words[:4] == ["CHECK_B", h, sid, a_id]
    assert len(a_words[4:]) == 8 and a_words[4:] == b_words[4:]
    assert len("".join(a_words[4:])) == 32
    a.command("response resp.aigis", " ".join(a_words))
    # The harness compares the complete displayed safety code and issues
    # the same two separate local confirmations a human would issue.
    return h, sid, a_id, b_id


def interoperate(a, b):
    h, sid, a_id, b_id = pair(a, b)
    print("PASS PK-01/02 valid signed files, tampering, self-pairing, h/hash, and retry")
    a_text = " \u660e\u5929\u4e0b\u5348\u4e09\u70b9\r\n\u516c\u56ed\u89c1 \U0001f44b\n ".encode()
    b_text = "\u597d\uff0c\u5230\u65f6\u89c1\uff01".encode()
    a.file("body.txt", a_text)
    b.file("body.txt", b_text)
    a.command(f"send {sid} body.txt outgoing.aigis", "error WrongState")
    a.command(f"confirm {h} match", "READY_A")
    b.command(f"send {sid} body.txt reply.aigis", "error WrongState")
    assert a.command(f"send {sid} body.txt -").startswith("AT2.")
    assert a.read() == "sent"
    a.command(f"status {sid}", "WAIT_REPLY_A")

    # Drop the initial message and generate another normal DIRECT.
    a.command(f"send {sid} body.txt outgoing.aigis", "sent")
    packet = a.file("outgoing.aigis")
    b.file("incoming.aigis", packet)
    b.command("view incoming.aigis", "error WrongState")
    b.command(f"confirm {h} match", "WAIT_FIRST_B")
    b.command(f"send {sid} body.txt reply.aigis", "error WrongState")
    for offset, expected in [
        (2, "error Wire(Version)"), (5, "error Unknown"), (21, "error Verification"),
        (22, "error Verification"), (46, "error Verification"), (-1, "error Verification"),
    ]:
        b.file("wrong-direct.aigis", damaged(packet, offset))
        b.command("view wrong-direct.aigis", expected)
        b.command(f"status {sid}", "WAIT_FIRST_B")
    b.file("wrong-direct.aigis", packet[:62])
    b.command("view wrong-direct.aigis", "error Wire(Length)")
    b.file("wrong-direct.aigis", packet + packet)
    b.command("view wrong-direct.aigis", "error Verification")
    for kind in [3, 4]:
        b.file("wrong-direct.aigis", b"AT\x02\x01" + bytes([kind]) + bytes(48))
        b.command("view wrong-direct.aigis", "error Wire(Type)")
    b.command(f"status {sid}", "WAIT_FIRST_B")

    a.command("view outgoing.aigis", f"view own {a_id} {digest(a_text)}")
    a.command(f"status {sid}", "WAIT_REPLY_A")
    b.command("view incoming.aigis", f"view peer {a_id} {digest(a_text)}")
    b.command(f"status {sid}", "ACTIVE_B")
    b.command("response-again " + h + " late.aigis", "error Unknown")
    b.command(f"accept init.aigis {digest(a.file('init.aigis'))} late.aigis", "error Conflict")
    b.command(f"send {sid} body.txt reply.aigis", "sent")
    a.command(f"status {sid}", "WAIT_REPLY_A")
    text = b.command(f"send {sid} body.txt -")
    assert b.read() == "sent"
    assert text.startswith("AT2.")
    a.command("view-text " + text.replace("AT2.", "AT1.", 1), "error Wire(Version)")
    a.command("view-text " + text, f"view peer {b_id} {digest(b_text)}")
    a.command(f"status {sid}", "ACTIVE_A")

    a.file("reply.aigis", b.file("reply.aigis"))
    for _ in range(3):
        a.command("view reply.aigis", f"view peer {b_id} {digest(b_text)}")
        b.command("view incoming.aigis", f"view peer {a_id} {digest(a_text)}")
    b.command(f"send {sid} body.txt resend.aigis", "sent")
    assert b.file("resend.aigis")[22:46] != b.file("reply.aigis")[22:46]
    a.file("resend.aigis", b.file("resend.aigis"))
    a.command("view resend.aigis", f"view peer {b_id} {digest(b_text)}")
    a.command("view reply.aigis", f"view peer {b_id} {digest(b_text)}")
    a.command("view outgoing.aigis", f"view own {a_id} {digest(a_text)}")
    b.command("view resend.aigis", f"view own {b_id} {digest(b_text)}")

    for size in (0, 1, 1060, 1061, 32768, 32769):
        a.file("edge.txt", b"x" * size)
        if size in (0, 32769):
            a.command(f"send {sid} edge.txt edge-{size}.aigis",
                      "error InvalidBody" if size == 0 else "error Wire(Length)")
            continue
        if size <= 1060:
            encoded = a.command(f"send {sid} edge.txt -")
            assert len(encoded) <= 1500 and (size != 1060 or len(encoded) == 1500)
            assert a.read() == "sent"
            b.command("view-text " + encoded, f"view peer {a_id} {digest(b'x' * size)}")
        elif size == 1061:
            a.command(f"send {sid} edge.txt -", "error Output")
        a.command(f"send {sid} edge.txt edge-{size}.aigis", "sent")
        b.file(f"edge-{size}.aigis", a.file(f"edge-{size}.aigis"))
        b.command(f"view edge-{size}.aigis", f"view peer {a_id} {digest(b'x' * size)}")

    print("PASS PK-04/05/06 two files, discarded first DIRECT and reply, explicit local activation, AT1 rejected")
    print("PASS DM-01/02/04/05 text/file limits, exact UTF-8 and CRLF, tampering, reread, disorder and own digest")
    return h, sid


def restart_pending(executable, folder, step):
    with ExitStack() as stack:
        a = stack.enter_context(Peer(executable, folder / "alice"))
        b = stack.enter_context(Peer(executable, folder / "bob"))
        if step == 0:
            stage, h = a.command("invite init.aigis").split()
            assert stage == "WAIT_RESP"
            m1 = a.file("init.aigis")
            b.file("init.aigis", m1)
            b.command(f"accept init.aigis {digest(m1)} resp.aigis")
        else:
            h, sid, _, _ = pair(a, b)
            if step == 1:
                a.command(f"pending {h}", "CHECK_A")
            if step in (2, 3, 5):
                a.command(f"confirm {h} match", "READY_A")
                b.command(f"confirm {h} match", "WAIT_FIRST_B")
            if step == 3:
                a.file("body.txt", b"hello")
                a.command(f"send {sid} body.txt first.aigis", "sent")
                b.file("first.aigis", a.file("first.aigis"))
                assert b.command("view first.aigis").startswith("view peer ")
                b.command(f"status {sid}", "ACTIVE_B")
        if step in (4, 5):
            b.command(f"pending {h}", "CHECK_B" if step == 4 else "WAIT_FIRST_B")
            b.stop("lock")
            fresh = stack.enter_context(Peer(executable, folder / "bob-restarted"))
            fresh.command(f"response-again {h} old.aigis", "error Unknown")
            fresh.command(f"status {sid}", "error Unknown")
            m1 = a.file("init.aigis")
            fresh.file("init.aigis", m1)
            assert fresh.command("preview init.aigis").startswith("preview ")
            fresh.command(f"pending {h}", "error Unknown")
            fresh.stop()
            if step == 4:
                a.command(f"confirm {h} mismatch", "error Verification")
            else:
                a.command(f"cancel {h}", "cancelled")
            a.command("response resp.aigis", "error Unknown")
            a.stop()
            return
        a.stop("lock" if step == 3 else "quit")
        fresh = stack.enter_context(Peer(executable, folder / "alice-restarted"))
        fresh.file("old.aigis", b.file("resp.aigis"))
        fresh.command("response old.aigis", "error Unknown")
        assert fresh.command("invite fresh.aigis").split()[1] != h
        if step == 3:
            b.command(f"status {sid}", "ACTIVE_B")
            b.command(f"accept init.aigis {digest(b.file('init.aigis'))} more.aigis", "error Conflict")
        fresh.stop()
        b.stop()


def main(executable):
    with tempfile.TemporaryDirectory(dir=ROOT / "build", prefix="two-peers-") as temporary:
        folder = Path(temporary)
        with Peer(executable, folder / "alice") as a, Peer(executable, folder / "bob") as b:
            interoperate(a, b)
            a.stop()
            b.stop()
        for step in range(6):
            recovery = folder / f"interruption-{step}"
            recovery.mkdir()
            restart_pending(executable, recovery, step)
    print("PASS PK-03 cancel, lock, process restart and B active while A loses pending state")
    print("PASS AT2 two isolated processes, actual Aigis-Enc-III, Aigis-Sig-II and libsodium")


if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve())
