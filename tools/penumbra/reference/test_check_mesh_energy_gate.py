import unittest
from check_mesh_energy_gate import TERMS, gate, parse


def example(**overrides):
    rows = {key:(0.,0.,0.) for key in TERMS}
    rows.update(overrides)
    rows["escaped"] = tuple(1-sum(row[i] for row in rows.values()) for i in range(3))
    return "\n".join(f"{key} {' '.join(map(str,value))}" for key,value in rows.items()) + (
        "\nbranches_rgb 2 tir_rgb 0\nclosed cone_sr 1\n")


class PowerGateTests(unittest.TestCase):
    def test_closed_ledger_does_not_replace_known_angular_path(self):
        rows = parse(example(cutoff=(1e-7,1e-7,1e-7)))
        self.assertEqual(len(list(gate(rows,1e-6,False))),0)
        self.assertIn("known first-through",next(gate(rows,1e-6,True)))

    def test_failures_are_kept_separate(self):
        rows = parse(example(cutoff=(5e-5,0,0),unresolved=(0,0,1e-6),
                             receiver_first_through=(1e-4,1e-4,1e-4)))
        issues = list(gate(rows,1e-6,True))
        self.assertEqual(len(issues),2)
        self.assertIn("ambiguous",issues[0])
        self.assertIn("budget",issues[1])

    def test_duplicate_truncated_nonfinite_receipts_refuse(self):
        valid = example()
        for bad in (valid+"cutoff 0 0 0", valid.replace("closed","oops"),
                    valid.replace("escaped 1.0", "escaped nan",1)):
            with self.assertRaises(ValueError):
                parse(bad)


if __name__ == "__main__":
    unittest.main()
