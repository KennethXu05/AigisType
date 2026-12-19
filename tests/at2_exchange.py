"""Two independent roles per host. Only the six validated envelopes leave a host."""
import base64
from contextlib import ExitStack
import json
from pathlib import Path
import re
import sys
import tempfile

from at2_two_processes import Peer, ROOT, damaged, digest

PHASES = ("invite", "response", "checks", "first", "reply", "resumed")
MAX_ENVELOPE = 60000
SHORT = (" 明天下午三点\r\n公园见 👋\n ", " 好，到时见！\n收到 🐺\r\n")
BODIES = [b"x", b"y" * 1060, b"z" * 1061, b"w" * 32768]


def bodies(direction):
    return [SHORT[direction].encode(), *BODIES]


def text_packet(carrier):
    assert re.fullmatch(r"AT2\.[A-Za-z0-9_-]{1,1496}", carrier)
    raw = base64.urlsafe_b64decode(carrier[4:] + "===")
    assert base64.urlsafe_b64encode(raw).rstrip(b"=").decode("ascii") == carrier[4:]
    return raw


def validate(phase, envelope):
    assert 0 < len(envelope) <= MAX_ENVELOPE
    if phase in ("invite", "response"):
        kind = 1 if phase == "invite" else 2
        assert len(envelope) == (4782 if kind == 1 else 4894)
        assert envelope[:5] == b"AT\x02\x01" + bytes([kind])
        return envelope
    data = json.loads(envelope.decode("ascii"))
    assert isinstance(data, list) and json.dumps(data).encode("ascii") == envelope
    if phase == "checks":
        assert len(data) == 2
        for check in data:
            assert re.fullmatch(r"[0-9a-f]{32} [0-9a-f]{32}( [0-9A-F]{4}){8}", check)
        return data
    if phase == "resumed":
        # The two local profiles resume distinct sessions with opposite roles.
        expected = [(i, text.encode()) for i, text in enumerate(SHORT)]
    else:
        assert phase in ("first", "reply")
        direction = int(phase == "reply")
        expected = [(direction, body) for body in bodies(direction)]
    for carrier, (direction, body) in zip(data, expected, strict=True):
        if len(body) <= 1060:
            raw = text_packet(carrier)
            assert len(body) != 1060 or len(carrier) == 1500
        else:
            raw = base64.b64decode(carrier, validate=True)
            assert base64.b64encode(raw).decode("ascii") == carrier
        assert len(raw) == len(body) + 62 and raw[:5] == b"AT\x02\x01\x10"
        assert raw[21] == direction
    return data


def encode(phase, data):
    envelope = data if isinstance(data, bytes) else json.dumps(data).encode("ascii")
    validate(phase, envelope)
    return envelope


def send(peer, sid, direction):
    carriers = []
    for body in bodies(direction):
        peer.file("draft.txt", body)
        if len(body) <= 1060:
            carriers.append(peer.command(f"send {sid} draft.txt -"))
        else:
            if len(body) == 1061:
                peer.command(f"send {sid} draft.txt -", "error Protocol(Output)")
            name = f"sent-{len(body)}.aigis"
            peer.command(f"send {sid} draft.txt {name}", "sent")
            carriers.append(base64.b64encode(peer.file(name)).decode("ascii"))
    return carriers


def receive(peer, sid, identity, direction, carriers):
    waiting, active = ("WAIT_REPLY_A", "ACTIVE_A") if direction else ("WAIT_FIRST_B", "ACTIVE_B")
    before = peer.command(f"status {sid}")
    assert before == waiting + " 0"
    first = text_packet(carriers[0])
    peer.file("bad.aigis", damaged(first, -1))
    peer.command("view bad.aigis", "error Protocol(Verification)")
    peer.command(f"status {sid}", before)
    for carrier, body in zip(carriers, bodies(direction), strict=True):
        if len(body) <= 1060:
            cmd = "view-text " + carrier
        else:
            name = f"in-{len(body)}.aigis"
            peer.file(name, base64.b64decode(carrier, validate=True))
            cmd = "view " + name
        assert peer.command(cmd).startswith(f"view peer {identity} {digest(body)} ")
        assert peer.command(f"status {sid}").startswith(active + " ")
    peer.file("bad-file.aigis", damaged(peer.file("in-32768.aigis"), -1))
    peer.command("view bad-file.aigis", "error Protocol(Verification)")


def restart(stack, executable, peer, sid, own, remote, direction, text):
    status = peer.command(f"status {sid}")
    identity = peer.command("id")
    expected = f"view peer {remote} {digest(bodies(direction)[0])} "
    peer.command("lock", "locked")
    peer.command("view-text " + text, "error Locked")
    peer.command("unlock", "unlocked")
    assert peer.command("view-text " + text).startswith(expected)
    peer.stop()
    fresh = stack.enter_context(Peer(executable, peer.directory))
    fresh.command("id", "error Locked")
    fresh.command("unlock", "unlocked")
    fresh.command("id", identity)
    fresh.command(f"status {sid}", status)
    assert fresh.command("view-text " + text).startswith(expected)
    assert fresh.command("view in-32768.aigis").startswith(f"view peer {remote} {digest(BODIES[-1])} ")
    body = SHORT[1 - direction].encode()
    own_view = f"view own {identity.split()[1]} {digest(body)} "
    assert fresh.command("view-text " + own).startswith(own_view)
    fresh.command("view bad.aigis", "error Protocol(Verification)")
    # Re-encrypt the same bytes to exercise the persisted sender key and fresh nonce.
    fresh.file("again.txt", body)
    again = fresh.command(f"send {sid} again.txt -")
    before, after = text_packet(own), text_packet(again)
    assert before[:22] == after[:22]
    assert before[22:46] != after[22:46], "expected fresh nonce"
    assert fresh.command("view-text " + again).startswith(own_view)
    return fresh, again


def receive_resumed(peer, sid, remote, previous, received, direction, unrelated):
    before, after = text_packet(previous), text_packet(received)
    assert before[:22] == after[:22]
    assert before[22:46] != after[22:46], "expected fresh nonce"
    assert after[5:21].hex() == sid and after[21] == direction
    status = peer.command(f"status {sid}")
    peer.command("view-text " + unrelated, "error Protocol(Unknown)")
    peer.file("bad-restart.aigis", damaged(after, -1))
    peer.command("view bad-restart.aigis", "error Protocol(Verification)")
    peer.command(f"status {sid}", status)
    expected = f"view peer {remote} {digest(SHORT[direction].encode())} "
    for text in (received, previous, received):
        assert peer.command("view-text " + text).startswith(expected)
    peer.command(f"status {sid}", status)
    peer.stop()


def host(executable):
    """Each yield returns one outgoing envelope and receives the other host's envelope."""
    with tempfile.TemporaryDirectory(dir=ROOT / "build", prefix="private-") as d, ExitStack() as stack:
        a, b = [stack.enter_context(Peer(executable, Path(d) / role)) for role in ("a", "b")]
        for peer in (a, b):
            peer.command("create", "unlocked")
        stage, h = a.command("invite init.aigis").split()
        assert stage == "WAIT_RESP"
        invite = validate("invite", (yield encode("invite", a.file("init.aigis"))))
        b.file("init.aigis", invite)
        b.file("bad-init.aigis", damaged(invite, -1))
        b.command("preview bad-init.aigis", "error Protocol(Verification)")
        preview = b.command("preview init.aigis").split()
        assert preview[0] == "preview" and preview[3] == digest(invite)
        bv = b.command(f"accept init.aigis {preview[3]} resp.aigis").split()
        assert bv[:2] == ["CHECK_B", preview[1]] and bv[3] == preview[2]
        response = validate("response", (yield encode("response", b.file("resp.aigis"))))
        a.file("resp.aigis", response)
        a.file("bad-resp.aigis", damaged(response, -1))
        a.command("response bad-resp.aigis", "error Protocol(Verification)")
        av = a.command("response resp.aigis").split()
        assert av[:2] == ["CHECK_A", h]
        assert len({av[3], bv[3], a.command("id").split()[1], b.command("id").split()[1]}) == 4
        checks = [" ".join(v[1:3] + v[4:]) for v in (av, bv)]
        other = validate("checks", (yield encode("checks", checks)))
        assert checks == other[::-1], "safety code, handshake or session mismatch"
        a.command(f"confirm {h} match", "READY_A")
        b.command(f"confirm {bv[1]} match", "WAIT_FIRST_B")
        b.file("draft.txt", b"x")
        b.command(f"send {bv[2]} draft.txt -", "error Protocol(WrongState)")
        first = send(a, av[2], 0)
        incoming = validate("first", (yield encode("first", first)))
        receive(b, bv[2], bv[3], 0, incoming)
        reply = send(b, bv[2], 1)
        returned = validate("reply", (yield encode("reply", reply)))
        receive(a, av[2], av[3], 1, returned)
        a, sent_a = restart(stack, executable, a, av[2], first[0], av[3], 1, returned[0])
        b, sent_b = restart(stack, executable, b, bv[2], reply[0], bv[3], 0, incoming[0])
        new_a, new_b = validate("resumed", (yield encode("resumed", [sent_a, sent_b])))
        receive_resumed(a, av[2], av[3], returned[0], new_b, 1, new_a)
        receive_resumed(b, bv[2], bv[3], incoming[0], new_a, 0, new_b)


def local(left, right):
    with ExitStack() as stack:
        hosts = [host(exe.resolve()) for exe in (left, right)]
        for runner in hosts:
            stack.callback(runner.close)
        outgoing = [next(runner) for runner in hosts]
        for phase in PHASES:
            received = outgoing[::-1]
            outgoing = []
            for runner, packet in zip(hosts, received, strict=True):
                try:
                    outgoing.append(runner.send(packet))
                except StopIteration:
                    assert phase == PHASES[-1]
            print("PASS local exchange", phase)
        assert not outgoing
    print("PASS local role reversal, four isolated profiles, lock, restart, fresh sends and tamper rejection")


if __name__ == "__main__":
    local(Path(sys.argv[1]), Path(sys.argv[-1]))
