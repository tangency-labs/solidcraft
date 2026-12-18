# Mesh decisions

Functions that decide geometry with a mesh today, one file each:
`<source path>/<function>.txt` holds what the function decides with the mesh, on one line. A method
`Type::name` is the file `Type.name.txt`, so `crates/doc/src/eval.rs:blend_edges_on` is
`crates/doc/src/eval.rs/blend_edges_on.txt`.

`cargo xtask mesh-decisions` (xtask/src/mesh_decisions.rs) fails on a function that uses a mesh
outside display, export, previews and mesh bodies and has no file here, and on a file whose
function no longer does: a fix deletes its file in the same pull request. Never add a file: decide
with exact geometry (`Body::exact_bounds`, `kernel::apart`, the B-rep's faces and edges). These are
truck-era uses SMLib answers exactly. One file per function means two fixes never touch the same
file, so they never conflict.

The files marked "drawings branch only" are on the `drawings` branch alone and must be cleared
before it lands on main.

## Fix first: decisions that change with the tessellation

Most sites here give the same answer whichever mesh they read. The ones below do not: switching
the hidden reference mesh (`ModelBody::mesh`) to another tessellation mode at the same chord,
and nothing else, changes these tests' results (tangency-labs/collaborators#14). Each passes
today only because its expected value came from one particular mesh, so a new chord, a kernel
update or another kernel can silently change these designs. Fix these first: take the answer from
the exact faces and edges, and make the test assert the exact value with its derivation, not the
value a mesh gave.

| Test | What changed with the other tessellation |
|---|---|
| `thread_tests::a_thread_runs_up_to_a_plane_or_a_point` | the thread's end is read off the mesh: 8.00015 instead of 8 |
| `thread_tests::placed_thread_up_to_point_off_the_surface_maps_into_the_faces_frame` | as above, for a placed thread |
| `thread_tests::placed_thread_up_to_xyz_object_maps_like_an_array` | as above |
| `cmd::joints::face_tests::a_round_origin_saved_without_an_end_takes_the_end_it_took_before` | a joint origin on a round face takes the other end |
| `cmd::shaft_spline::tests::what_opens_in_a_shaft_stays_open_when_the_spline_resizes_it` | a picked side is lost and has to be picked again |
| `cmd::sketch_project::tests::intersect_keeps_its_exact_cuts` | projected sketch geometry moves |
| `cmd::sketch_project::tests::isoparametric_curves_of_a_cylinder` | as above |
| `modelled_external_threads_m3_to_m20` | the M3 thread removes 7.5945 mm³ where the ISO profile gives 2.6586 |
| `a_hole_open_along_the_thread_is_not_filled_in` | the chamfered thread hole is filled in |
| `unified_thread_takes_a_drilled_hole_and_refuses_the_wrong_side_class` | the unified thread body is not valid |
| `g2_fillet_meets_sloped_planar_ends` | volume 12636.80 instead of 13788.36 mm³ |
| `redefining_a_fillet_as_g2_on_sloped_ends_survives_undo_and_reopen` | as above |
| `a_filleted_corner_virtual_sharp_recovers_original_size_updates_and_repairs` | the dimension repair finds "no edge at [20, 40, 30]" |
| `emboss_on_a_cylinder_wall_keeps_the_cap_attachable` | the cylinder emboss result changes |
| `cylinder_emboss_edit_retains_second_source_and_author_paths_and_all_profiles` | as above |
| `a_copy_that_only_notches_the_part_or_merges_with_the_hole_is_not_a_hole` | the hole callout reads "a later feature moved or covered the face" |
| `a_closed_contour_extrudes_to_its_body_within_the_tolerance` | the sketch-fit extrude gives 523.41 instead of 1570.80 mm³ |
| `control_point_spline_takes_the_degree_it_is_drawn_at` | the degree-9 control-point spline's volume changes (2999.96 mm³) |
| `a_curve_pick_with_sides_cut_into_pieces_builds_its_pieces` | the profile fallback gives 255.2225 instead of 255.2186 mm³ |
| `fillet_a_rolling_ball_chain` | the history origin changes |

A fix that makes one of these exact removes its row here, along with the site's file above.
