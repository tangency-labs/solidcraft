# surface.surf_of_extrusion_p1: a generator ellipse flat to doubles gets its angles (2026-11-29)

- **Cases.** `review6_ell_5e-324_{canonical,infinite}_{build,eval_step,adjust,update}`, from `fixtures/surface.surf_of_extrusion_p1/review2_extra_cases.json` (upstream review: extreme tiny generators). The generator is an ellipse of radii 1 and 5e-324 over [0, 180], extruded along z.
- **What was wrong.** The ellipse's own end angles and its STEP inversion read `atan2(rx / ry * y, x)`. With `rx / ry = inf` and `y = 0` that is `atan2(NaN, x)`, NaN, for the points (1, 0), (-1, 0) and (0.9558632461069743, 0). The NaN flowed on: the surface's STEP u domain was the sentinel `[-1e20, 1e20]` (its analytic one `[1e20, -1e20]`), `adjust` failed with 1001 and `update` with 1007. The C++ defect is `plan/upstream-issues/WR-24194--an-ellipse-point-s-angle-is-read-off-the-affine-frame-not-its-foot.md`.
- **What changes.** A point's angle on an ellipse is now its nearest point's (`foot_angle`). On this flat ellipse those points get 0, pi and acos(0.9558632461069743) = 0.2982123600549539: the parameters at which the ellipse passes through them. The STEP u domain is `[0, 180]`, the generator's own.
  - `build`: the domain and the values that hang on it change; the block's absolute sum goes from 4.0e20 (the sentinels) to 2.33e7.
  - `eval_step`: evaluates on that domain.
  - `adjust`: 1001 becomes 0, with 188 finite values.
  - `update`: 1007 becomes 0, with 122 finite values.
- **Against the C++.** The C++ was not re-run. The earlier finding (`plan/findings/curve.ellipse_p1--reject-collapsed-step-intervals.md`, its `surface.surf_of_extrusion_p1` table) lists the two `update` cases as differing from the C++, where the C++ returned 152 values and Rust none. The Rust result now builds too, with 122 values; they were not compared value by value with the C++ output. The `build`, `eval_step` and `adjust` cases matched the C++ before (they are not in that list), so they now differ from it, in the way the upstream issue above records.
- **Blessed** with tangency-labs/solidcraft#24194 (the bracketed foot of a point on an ellipse); only `values` change.
