import hashlib
import struct
import unittest

from rotor_receiver_receipt import Scope, validate_grid


def grid(*entries):
    return b"".join(struct.pack("<4f", *entry) for entry in entries).ljust(4096, b"\0")


class ReceiptTests(unittest.TestCase):
    def setUp(self):
        self.scope = Scope("a"*64, "b"*64, "c"*64, "d"*64, "one-reflection", "return", 128)
        self.data = grid((.125, .25, 1, 2), (.375, 0, 3, 0))

    def verify(self, data=None, claimed=None, trust=None):
        data = self.data if data is None else data
        digest = hashlib.sha256(data).hexdigest()
        receipt = dict(vars(self.scope))
        receipt.pop("launches_per_emitter")
        receipt["grid_sha256"] = digest
        receipt.update(claimed or {})
        return validate_grid(data, receipt, self.scope, digest if trust is None else trust)

    def test_pinned_ledgers_keep_emitters_separate(self):
        self.assertEqual(self.verify(), ((.5, 4), (.25, 2)))

    def test_zero_reflection_is_valid_evidence(self):
        self.assertEqual(self.verify(grid()), ((0., 0), (0., 0)))

    def test_reject_other_receivers_inputs_and_branches(self):
        for key in ("scene", "receiver", "emitters", "launches", "branch", "side"):
            with self.subTest(key=key), self.assertRaisesRegex(ValueError, "identity"):
                self.verify(claimed={key: "x"})

    def test_reject_self_consistent_untrusted_grid(self):
        old = hashlib.sha256(self.data).hexdigest()
        with self.assertRaisesRegex(ValueError, "identity"):
            self.verify(grid(), trust=old)
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            self.verify(grid(), claimed={"grid_sha256": old}, trust=old)

    def test_reject_invalid_deposits_even_when_pinned(self):
        for entry in ((float("nan"), 0, 1, 0), (.1, 0, 0, 0),
                      (0, 0, .5, 0), (-.1, 0, 1, 0), (0, 0, 129, 0)):
            with self.subTest(entry=entry), self.assertRaises(ValueError):
                self.verify(grid(entry))

    def test_reject_over_budget_across_bins(self):
        with self.assertRaisesRegex(ValueError, "launch budget"):
            self.verify(grid((1, 0, 128, 0), (1, 0, 1, 0)))
