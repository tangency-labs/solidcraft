# Boundary surface with an S-shaped guide

The minimal design from the report in #32443: two section splines (Sketch3, Sketch4) crossed by
two guide splines (Sketch1, Sketch7), the second a short S-shaped spline whose fit points at the
crossings are linked to the sections. `Boundary3` builds a boundary surface through them.

`script.json` builds it by commands (`Session::run_script`), as saved from `solidcraft-cli run
... --save` by the reporter (it holds no personal data). The fit of the network's spline space
fails on it inside the kernel; `a_failed_spline_fit_keeps_its_cause` in
`crates/engine/src/cmd/surface_boundary_tests.rs` checks that the failure is reported with its
reason and the fit it was making, not as a bare status (#34253).
