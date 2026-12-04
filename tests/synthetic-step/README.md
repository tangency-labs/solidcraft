# Synthetic STEP parts

Synthetic test geometry: every file here is written entity by entity from formulas by
[`tools/synthetic-step/generate.py`](../../tools/synthetic-step/README.md). None comes from another
program or another file. Header fields and names are fixed or generated (`cr_<family>_<NNNN>` for a
file, `<file>_bNN` for its bodies).

`truth.json` holds each body's closed-form values: volume (where the formulas give one), box, face
count, and each hole's axis and diameter. `step_in::tests::synthetic_parts_read_back_their_formula_truth`
in `crates/kernel` reads every file and checks each body against it.

Regenerate them (the bytes and `manifest.toml`'s sha256 stay the same):

```sh
python3 tools/synthetic-step/generate.py tests/synthetic-step --only cr_mix_0054 cr_mix_0076 \
  cr_plate_0012 cr_plate_0014 cr_shaft_0000 cr_shaft_0002 cr_spline_block_0020 \
  cr_spline_block_0022 cr_washer_0006 cr_washer_0008
```
