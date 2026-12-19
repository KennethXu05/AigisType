"""Independent AT2 §11 fixtures using hashlib and the verified project libsodium library."""
import base64
import ctypes as c
import hashlib
import hmac
from pathlib import Path
import re
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
SPEC = (ROOT / "AigisType-Codex-Spec-v0.2.md").read_text(encoding="utf-8")
EXPECTED = dict(re.findall(r"(?m)^([A-Za-z_/>]+) + = (\S+)$", SPEC))
LABELS = ("dm/A>B", "dm/B>A", "wrap/A>B", "wrap/B>A")


def field(value):
    return len(value).to_bytes(4, "big") + value


def domain(label, *parts):
    return field(("AigisType/2/" + label).encode("ascii")) + b"".join(map(field, parts))


def digest(value):
    return hashlib.sha256(value).digest()


def transport(packet):
    return "AT2." + base64.urlsafe_b64encode(packet).rstrip(b"=").decode("ascii")


def vectors():
    ida, idb = (digest(domain("id", part)) for part in (b"A", b"B"))
    transcript = digest(domain("transcript", b"M1", b"M2"))
    sid = digest(domain("sid", transcript))[:16]
    check = digest(domain("check", transcript))
    prk = hmac.digest(transcript, bytes(range(32)), "sha256")
    keys = {
        label: hmac.digest(prk, domain(label, transcript, ida, idb) + b"\x01", "sha256")
        for label in LABELS
    }
    return dict(ID_A=ida, ID_B=idb, T=transcript, SID=sid, Check=check, PRK=prk, **keys)


class Vectors(unittest.TestCase):
    def test_encoding_and_lengths(self):
        self.assertEqual(b"AT\x02\x01\x10".hex(), "4154020110")
        self.assertEqual(field(b"A").hex(), "0000000141")
        self.assertEqual(domain("id", b"A").hex(), "0000000e4169676973547970652f322f69640000000141")
        common = 5 + 16 + 12 + 1312 + 2445
        self.assertEqual(common + 992, 4782)
        self.assertEqual(common + 32 + 16 + 1056, 4894)
        for overhead, limit, short in [(62, 1060, 127), (242, 880, 367)]:
            for body, expected in [(30, short), (limit, 1500), (limit + 1, 1502)]:
                self.assertEqual(len(transport(bytes(overhead + body))), expected)

    def test_transcript_and_kdf(self):
        fields = vectors()
        for name, value in fields.items():
            self.assertEqual(value.hex(), EXPECTED[name], name)
        self.assertEqual(len({fields[label] for label in LABELS}), 4)
        self.assertIn(fields["Check"][:16].hex(" ", 2).upper(), SPEC)

    def test_direct_and_tampering(self):
        fields = vectors()
        sodium = c.CDLL(str(DLL))
        sodium.sodium_version_string.restype = c.c_char_p
        self.assertEqual(sodium.sodium_version_string(), b"1.0.20")
        self.assertGreaterEqual(sodium.sodium_init(), 0)
        enc = sodium.crypto_aead_xchacha20poly1305_ietf_encrypt
        dec = sodium.crypto_aead_xchacha20poly1305_ietf_decrypt
        p, n = c.c_void_p, c.c_ulonglong
        enc.argtypes = [p, c.POINTER(n), p, n, p, n, p, p, p]
        dec.argtypes = [p, c.POINTER(n), p, p, n, p, n, p, p]
        messages = ["\u4f60\u597d\uff0cBob \U0001f44b", "\u6536\u5230\uff0cAlice"]
        for direction, name in enumerate(("DIRECT_A", "DIRECT_B")):
            with self.subTest(vector=name):
                text = messages[direction].encode()
                nonce = bytes(range(direction * 24, (direction + 1) * 24))
                hdr = b"AT\x02\x01\x10" + fields["SID"] + bytes([direction]) + nonce
                key = fields[LABELS[direction]]
                cipher = c.create_string_buffer(len(text) + 16)
                written = n()
                self.assertEqual(enc(cipher, c.byref(written), text, len(text),
                                     hdr, len(hdr), None, nonce, key), 0)
                self.assertEqual(written.value, len(cipher))
                self.assertEqual(transport(hdr + cipher.raw), EXPECTED[name])
                plain = c.create_string_buffer(len(text))
                for index in (None, 21, 46, len(hdr) + len(cipher) - 1):
                    packet = bytearray(hdr + cipher.raw)
                    if index is not None:
                        packet[index] ^= 1
                    aad, raw = bytes(packet[:46]), bytes(packet[46:])
                    code = dec(plain, c.byref(written), None, raw, len(raw), aad,
                               len(aad), nonce, key)
                    if index is None:
                        self.assertEqual((code, written.value, plain.raw), (0, len(text), text))
                    else:
                        self.assertEqual((code, written.value), (-1, 0))


def run_vectors(library):
    """Use only after verifying the legacy DLL or building from digest-locked archives."""
    global DLL
    DLL = library.resolve()
    result = unittest.TextTestRunner(verbosity=2).run(unittest.defaultTestLoader.loadTestsFromTestCase(Vectors))
    if not result.wasSuccessful():
        raise SystemExit(1)


if __name__ == "__main__":
    library = Path(sys.argv[1]).resolve()
    with library.open("rb") as archive:
        if hashlib.file_digest(archive, "sha256").hexdigest() != (
            "fb07f569fffab802f5636cbcb34744ff99e6d797abdcb2ce1ed66dbf894e3268"
        ):
            raise RuntimeError("libsodium SHA-256 mismatch")
    run_vectors(library)
