# Synthetic STEP generator

Writes synthetic test geometry: STEP parts built entity by entity from formulas, each with its
closed-form values. Plain Python 3.11+, standard library only.

```sh
python3 tools/synthetic-step/generate.py OUT                      # the whole sweep (135 files, ~46 MB)
python3 tools/synthetic-step/generate.py OUT --count 200 --seed 1 # larger deterministic sweep
python3 tools/synthetic-step/generate.py OUT --tier tools/synthetic-step/l1.toml   # one tier, checked
```

Each run writes `OUT/step/*.step`, `OUT/truth.json` and `OUT/manifest.toml` (each file's sha256, in
the shape `tests/external-corpus.toml` uses). Output is deterministic: `--tier` fails unless every
file matches the sha256 the tier pins.

- `stepbuild.py`: the STEP writer. Numbers are written as the shortest text that reads back to the
  same double. The header is fixed (`HEADER`); no user, machine, path or clock reaches a file.
- `families.py`, `box.py`: the parts. Solids of revolution from a profile of lines and arcs (planes,
  cylinders, cones, tori, spheres; rims as circles or rational splines), plates with through holes,
  blocks with a spline top, boxes with spline edges, a box with a void, an open sheet. Each returns
  its truth: volume (`None` where there is no closed form), box, face count, holes.
- `generate.py`: the sweep. Families × options × body counts, then multi-body files composed from
  one body per surface kind for each combination in `kind_mixes.json`. Two options write a known
  writer quirk on purpose (`rims_same_winding`: one rim loop of a band wound the wrong way;
  `edge_without_curve`: a spline top's edges written with no curve); those files don't import
  whole yet and are left out of the committed tests.
- `l1.toml`: 93 files that together cover every surface kind, kind mix, body and face count level
  and import outcome of the sweep, plus the heaviest single plate (600 holes, for drawing
  annotation and export limits). `l2.toml`: the smallest file for each import outcome.
  `drawing-l0.toml`: 20 files across every family and surface kind for `cargo xtask drawing-corpus`.

[`tests/synthetic-step`](../../tests/synthetic-step/README.md) holds ten of these files, read by a
kernel test against their truth.
