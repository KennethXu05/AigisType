"""Replay pinned KATs against a separately built, test-disabled PQMagic DLL."""
from ctypes import CDLL, c_void_p, c_size_t, c_int, byref, create_string_buffer
from pathlib import Path
import sys


def check(condition, name):
    if not condition:
        raise RuntimeError(name)


def records(path):
    chunks = path.read_text("ascii").split("TEST VEC ")
    check(len(chunks) == 11 and chunks[0].strip() == "NUM = 10", "vector count")
    for i, chunk in enumerate(chunks[1:]):
        index, *lines = chunk.strip().splitlines()
        check(int(index) == i, "vector order")
        yield {k: bytes.fromhex(v) for k, v in (s.split(" = ") for s in lines if s)
               if k not in ("mlen", "ctx_len")}


def main(dll, root):
    lib = CDLL(str(dll.resolve()))
    ptr, size = c_void_p, c_size_t

    def api(symbol, *types):
        fn = getattr(lib, "pqmagic_aigis_" + symbol)
        fn.argtypes, fn.restype = types, c_int
        return fn

    keygen = api("enc_3_std_keypair_internal", ptr, ptr, ptr)
    enc = api("enc_3_std_enc_internal", ptr, ptr, ptr, ptr)
    dec = api("enc_3_std_dec", ptr, ptr, ptr)
    for v in records(root / "aigis-enc/fips202-3.txt"):
        pk, sk, ct, ss, recovered = map(create_string_buffer, [992, 2304, 1056, 32, 32])
        check(len(v["keypair coins"]) == 64 and len(v["kem_enc coins"]) == 32, "KEM coins")
        check(keygen(pk, sk, v["keypair coins"]) == 0, "KEM keygen")
        check(pk.raw == v["pk"] and sk.raw == v["sk"], "KEM key mismatch")
        check(enc(ct, ss, pk, v["kem_enc coins"]) == 0, "encaps")
        check(ct.raw == v["ct"] and ss.raw == v["ss"], "encaps mismatch")
        check(dec(recovered, ct, sk) == 0 and recovered.raw == ss.raw, "decaps")
    print("PASS DLL Aigis-Enc-III FIPS202 10/10")

    keygen = api("sig2_std_keypair_internal", ptr, ptr, ptr)
    sign = api("sig2_std_signature", ptr, ptr, ptr, size, ptr, size, ptr)
    verify = api("sig2_std_verify", ptr, size, ptr, size, ptr, size, ptr)
    for v in records(root / "aigis-sig/fips202-2.txt"):
        pk, sk, sig = map(create_string_buffer, [1312, 3376, 2445])
        check(len(v["keypair coins"]) == 32, "signature coins")
        check(keygen(pk, sk, v["keypair coins"]) == 0, "signature keygen")
        check(pk.raw == v["pk"] and sk.raw == v["sk"], "signature key mismatch")
        length = size(0)
        args = (v["m"], len(v["m"]), v["ctx"], len(v["ctx"]))
        check(sign(sig, byref(length), *args, sk) == 0, "sign")
        check(length.value == 2445 and sig.raw == v["sig"], "signature mismatch")
        check(verify(sig, length, *args, pk) == 0, "verify")
    print("PASS DLL Aigis-Sig-II FIPS202 10/10")


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
