"""Offline checks for the public relay boundary, with fresh synthetic identities."""
from contextlib import closing
import json
from pathlib import Path
import sys
import unittest

from at2_exchange import host, validate, MAX_ENVELOPE


class Rejection(unittest.TestCase):
    def test_reject_non_packets_and_unexpected_fields(self):
        for phase, blob in [
            ("invite", b"SQLite format 3\0" + bytes(4782 - 16)),
            ("response", b"AT\x02\x01\x01" + bytes(4889)),
            ("first", b'{"private":"unrecognized"}'),
            ("reply", b'["AT2.AA"]'),
            ("checks", b'["1234","5678"]'),
            ("checks", bytes(MAX_ENVELOPE + 1)),
        ]:
            with self.subTest(phase=phase):
                with self.assertRaises(AssertionError):
                    validate(phase, blob)

    def test_wrong_last_group_stops_before_first_direct(self):
        with closing(host(EXE)) as left, closing(host(EXE)) as right:
            left_data, right_data = next(left), next(right)
            for _phase in ("invite", "response"):
                left_data, right_data = left.send(right_data), right.send(left_data)
            checks = validate("checks", right_data)
            checks[1] = checks[1][:-1] + ("1" if checks[1][-1] == "0" else "0")
            with self.assertRaisesRegex(AssertionError, "safety code"):
                left.send(json.dumps(checks).encode("ascii"))


if __name__ == "__main__":
    EXE = Path(sys.argv.pop(1)).resolve()
    unittest.main(verbosity=2)
