"""Independent AT1 application-layer fixtures only. Never import this in product code."""
import base64
import hashlib
import hmac
import re
import unittest
from pathlib import Path

SPEC = (Path(__file__).resolve().parents[1] / "AigisType-Codex-Spec-v0.1.md").read_text("utf-8")


def frame(x):
    return len(x).to_bytes(4, "big") + x


def domain(label, *args):
    return frame(b"AigisType/1/" + label.encode("ascii")) + b"".join(map(frame, args))


def digest(x):
    return hashlib.sha256(x).digest()


def mac(k, x):
    return hmac.digest(k, x, "sha256")


def prefix(kind):
    return b"AT\x01\x01" + bytes([kind])


def text(x):
    return "AT1." + base64.urlsafe_b64encode(x).rstrip(b"=").decode("ascii")


class Fixtures(unittest.TestCase):
    def test_encoding(self):
        self.assertEqual(prefix(0x10).hex(), "4154010110")
        self.assertEqual(frame(b"A").hex(), "0000000141")
        self.assertEqual(domain("id", b"A").hex(), "0000000e4169676973547970652f312f69640000000141")
        for overhead, boundary, short in [(62, 1060, 127), (242, 880, 367)]:
            for n, expected in [(30, short), (boundary, 1500), (boundary+1, 1502)]:
                self.assertEqual(len(text(bytes(overhead+n))), expected)

    def test_public_examples(self):
        a, b = [digest(domain("id", x)) for x in (b"A", b"B")]
        t = digest(domain("transcript", b"M1", b"M2"))
        sid = digest(domain("sid", t))[:16]
        check = digest(domain("check", t))
        prk = mac(t, bytes(range(32)))
        labels = ("dm/A>B", "dm/B>A", "wrap/A>B", "wrap/B>A", "confirm/A", "confirm/B")
        keys = {k: mac(prk, domain(k, t, a, b) + b"\x01") for k in labels}
        self.assertEqual(len(set(keys.values())), 6)
        m3 = prefix(3) + sid + mac(keys["confirm/A"], domain("finish/A", sid, t))
        m4 = prefix(4) + sid + mac(keys["confirm/B"], domain("finish/B", sid, t, m3))
        values = dict(ID_A=a, ID_B=b, T=t, SID=sid, Check=check, PRK=prk, **keys)
        actual = {k: v.hex() for k, v in values.items()}
        actual.update(M3=text(m3), M4=text(m4))
        for name, value in actual.items():
            self.assertRegex(SPEC, rf"(?m)^{re.escape(name)} += {re.escape(value)}$")
        self.assertEqual((len(m3), len(m4)), (53, 53))
        self.assertIn(check[:16].hex(" ", 2).upper(), SPEC)


if __name__ == "__main__":
    unittest.main(verbosity=2)
