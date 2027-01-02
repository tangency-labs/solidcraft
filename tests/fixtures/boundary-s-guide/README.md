# Boundary surface with an S-shaped guide

The minimal design from the report in #32443: two section splines (Sketch3, Sketch4) crossed by
two guide splines (Sketch1, Sketch7), the second a short S-shaped spline whose fit points at the
crossings are linked to the sections. `Boundary3` builds a boundary surface through them.

`script.json` builds it by commands (`Session::run_script`), as saved from `solidcraft-cli run
... --save` by the reporter (it holds no personal data). The guide's fit points are read a
rounding error beside the crossings, and the fit of the surface used to be refused because of it.
`a_guide_with_its_fit_points_on_the_sections_builds` in
`crates/engine/src/cmd/surface_boundary_tests.rs` checks that the surface builds, with the area
the report gives for the same curves without the links (10.4 mm²).
