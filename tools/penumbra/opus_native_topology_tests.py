import unittest

from opus_native_topology import parse_receipt
from opus_release_gates import Refused


class NativeTopologyReceipts(unittest.TestCase):
    def setUp(self):
        self.ok = "a.tri\tpass\t110\t23\t0\t0\t0\t0\t0"
        self.bad = "b.tri\trefused\t50\tInvalidScene\tself-intersection"
        self.expected = {"a.tri": 110, "b.tri": 50}

    def test_complete_native_refusal_is_not_a_pass(self):
        r = parse_receipt(self.ok+"\n"+self.bad, self.expected)
        self.assertEqual(r, {"a.tri": "pass", "b.tri": "refused"})

    def test_duplicate_missing_or_changed_shell_refuses(self):
        for text in (
            self.ok,
            self.ok+"\n"+self.bad+"\n"+self.ok,
            self.ok+"\n"+self.bad.replace("b.tri","other.tri"),
            self.ok+"\n"+self.bad.replace("\t50\t","\t49\t"),
        ):
            with self.assertRaises(Refused):
                parse_receipt(text,self.expected)

    def test_unrecognized_native_status_refuses(self):
        for bad in (self.bad.replace("InvalidScene", "DeviceLoss"),
                    self.ok.replace("\tpass\t", "\trunning\t")):
            with self.assertRaises(Refused):
                parse_receipt(self.ok+"\n"+bad,self.expected)


if __name__ == "__main__":
    unittest.main()
