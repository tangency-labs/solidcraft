# Vendored test input

## `issue_17016_six_section_loft_boss.brep` (Apache-2.0)

A body file (`SCBREP05`) saved by SolidCraft 0.44.1: the pre-fillet body of solidcore's public
issue #17016 (six superellipse sections lofted and joined to a radius-6 cylinder; 16 faces).
Used by `tests/native.rs` to check that a real file reads and writes back byte for byte.

- Origin: the pinned solidcore, `solidcore/crates/solidcore-ops/tests/data/`, commit
  `03e16c9ee766de5b9b1ced845e5149d62ff493b8` (where its test
  `a_cylinder_foot_round_rolls_across_the_reported_six_section_loft` reads it).
- Licence: Apache-2.0, solidcore's licence. Copied unchanged (88,108 bytes).

## `thread_rod_m10_one_turn.brep`, `thread_rod_m10_one_turn_fine.brep` (Apache-2.0)

Two body files (`SCBREP05`) written for solidcorex's PF1270 by the pinned solidcore (08ddd4cd09),
the way SolidCraft saves a body (`Body::to_record`, then `native::encode`): a cylinder of radius
5 and height 20 with one turn of a V groove subtracted, the groove `screw_sweep` of the triangle
(4.25, 0, 2), (5.5, 0, 1.28), (5.5, 0, 2.72) about the z axis at pitch 1.5. The first at
SolidCraft's thread tolerance (pitch / 10^4), the second at 1e-6. Used by
`tests/sweep_threads.rs`, against the pin's volumes of the read body and of three Booleans.

## `cache_*.brep` (Apache-2.0)

Eight body files (`SCBREP05`) from the model caches (`cache/bodies.bin`, one slice each) of
designs older SolidCraft releases saved, SolidCraft's own test fixtures for opening such a
design as saved (`crates/engine/src/tests/fixtures/<design>.sc`, SolidCraft at
`0c0da31e547`): each name is `cache_<design>_<slice>`. Written by solidcore's writer in
SolidCraft 0.62.0, 0.63.0 and 0.64.0. Chosen to cover every curve and surface kind in the
131 cached bodies of those 40 designs (cylinder, plane, torus, spline and rational spline
faces; line, circle, ellipse, spline and rational spline edges), sheets and solids. Used by
`tests/old_designs.rs` (PF5137). Copied unchanged.

A ninth, `cache_imported_band_rims_wind_alike_0_69_0_0.brep` (PF7470), is the one body of
`imported-band-rims-wind-alike-0.69.0.sc`, written by SolidCraft 0.69.0 (SolidCraft at
`0711cd35e3`): an open shell in two pieces. Copied unchanged (4,373 bytes).
