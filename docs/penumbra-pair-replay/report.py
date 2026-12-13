"""Recompute paired GPU savings and check image hashes. Run with Python 3."""
import json
from pathlib import Path
from statistics import mean

data = json.loads(Path(__file__).with_name("results.json").read_text())
for group in "zcto":
    print("view | marked/active | R vs A (%) | Q vs R (%) | F vs R (%)")
    for view, diag in data[group + "D1"]["rows"].items():
        rows = {key[1:]: run["rows"][view] for key, run in data.items()
                if key.startswith(group)}
        if len({r["sha"] for r in rows.values()}) != 1:
            raise ValueError(f"{group} {view}: image mismatch")
        if sum(diag["bounce"][1::2]) != diag["marked"]:
            raise ValueError(f"{view}: inconsistent replay count")
        def timing(mode):
            return mean(rows[mode + i]["gpu"] for i in "12")
        gains = [100 * (1 - timing(x) / timing(y)) for x, y in ("RA", "QR", "FR")]
        print(view, f'{diag["marked"]}/{diag["active"]}',
              *(f"{v:.2f}" for v in gains), sep=" | ")
