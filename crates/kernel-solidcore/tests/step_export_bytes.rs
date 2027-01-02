//! SolidCraft's STEP export, byte for byte, and its round trip.
//!
//! Every STEP file in the repository's STEP fixtures (`tests/step-conformance`,
//! `tests/step-regressions`, the import kernel cases and solidcore-step's fixtures) is read
//! and written back through `step_export_bodies`. The written text's digest must be the one in
//! [`DIGESTS`]. These digests were taken from the export as it was before the AP242 product layer
//! moved into solidcore-step, except the torus-ring spline whose exact torus support is now
//! proved and written analytically (#16297). A small assembly
//! with names and a colour goes through `step_export_products` the same way.
//!
//! Four fixtures import to slightly different records on Windows x64 MSVC. On that
//! target the byte check uses their fixed Linux records. Live imports are still
//! exported and checked by the round trip below.
//!
//! The written file is then read again: the same bodies, each with the same face count and its
//! volume within 1e-6 (relative) of the first read.
//!
//! The merge queue runs this test, and so does a pull request that touches STEP code or one of
//! these files, or the kernel's curve and surface evaluation together with a crate the job tests
//! (`step_export_paths` in `.github/workflows/ci.yml`).
//!
//! `STEP_EXPORT_BYTES_PRINT=1` prints the table instead of checking it.

// The adapter's own tests and examples, written against the router's name for it.
use cad_geom::det::DetMath;

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::Vec3;
use solidcraft_kernel::{
    ExportBody, ExportProduct, IssueKind, StepHeader, box_solid, cylinder, measure, step_export_bodies, step_export_products, step_import,
};

/// FNV-1a, 64 bits: a stable digest of the written text.
fn digest(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The fixtures, relative to the repository root, in sorted order.
fn fixtures(root: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut walk = vec![
        root.join("tests/step-conformance"),
        root.join("tests/step-regressions"),
        root.join("tests/kernel-cases/import"),
        root.join("solidcore/crates/solidcore-step/tests/fixtures"),
    ];
    while let Some(dir) = walk.pop() {
        for entry in std::fs::read_dir(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk.push(path);
            } else if path.extension().is_some_and(|x| x.eq_ignore_ascii_case("step") || x.eq_ignore_ascii_case("stp")) {
                out.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    out.sort();
    out
}

/// Fixtures whose export is written but does not read back: none. The one there was, a face that
/// winds round its axis more than a turn (`thread_crest_band.step`), was written on its
/// multi-turn spline form, which laps over itself, and the reader put its helix's pcurve on
/// another sheet, 6 mm off; it is now written as the cylinder its form proves, the surface it
/// was read from (#17080). Shrinks only.
const NO_READ_BACK: &[&str] = &[];

/// Fixtures whose export needs repair on reading at every accuracy tried, from 1e-6 to 0.21 mm, though
/// the first read names none: the rod comes in as surfaces, five of its seven faces, and the reader
/// does not check such a part. Checked, it fails as read too. Its export fails for edges too loose for
/// the body up to 1e-4 mm, and for its edges' splines from 2e-4 mm up, so also at the 0.21 mm that was
/// stated before #42543. Shrinks only.
const NEEDS_REPAIR_BACK: &[&str] =
    &["solidcore/crates/solidcore-step/tests/fixtures/rod_doubled_edge.step", "tests/step-regressions/rod_doubled_edge.step"];

/// (fixture, digest of its export) as written before the move, plus new fixtures; the torus-ring spline
/// is now an exact torus (#16297), and an edge on a rational spline that is exactly a circular arc
/// is written as that circle (#17929). Kernel-case 3208 differs only in its uncertainty (line #8,
/// the largest edge tolerance): 1e-6 where main wrote 1.3356874714460462e-6, as the lazy UV trim
/// no longer raises its edge past the trim's proved distance, which 1e-6 covers (#18166).
/// The thread crest band's face, which winds 2.75 turns, is written as CYLINDRICAL_SURFACE with
/// no pcurves, where it was a spline surface that laps over itself and did not read back
/// (#17080): its row is the export that reads back as the same face.
/// Kernel-case 3098 writes its spline knots scaled exactly by a power of two, as the reader now
/// rescales a curve too fast to resolve its edges (#16441); the curves are the same point for point
/// (see `the_tiny_knot_span_block_exports_its_knots_scaled_exactly_and_reads_back_as_the_block`).
/// `discord-2026-10-30-fillet.step` keeps every 3D point, curve, surface and topology entity
/// bit-for-bit identical; its eight polynomial cubic edges now enter SMLib as non-rational
/// (`w = NOW`, #20422), shifting its eight SMLib-fitted 2D pcurves by at most 2.72e-15 in UV and
/// line #8 uncertainty by 9e-15 (0.017508281886215407 -> 0.01750828188620642).
/// `rod_cross_hole_rim_off_curve_start.step` writes its cross-hole cylinder starting at the
/// file's own seam (#5727): the cylinder's reference direction is (0, -1, 1.8e-16) where it was
/// (0, -1, 4.24e-12), a turn of 4.24e-12 rad to where a rim edge ended just past the seam; with it
/// the radius is 10.0 where it was 9.999999999999998, and the placement point's y and z move by
/// under 2e-15. These three lines are the whole difference.
/// `cylinder_rim_two_edges_at_spline_seam.step` writes its wall cylinder and top rim from the
/// rim spline's own seam the same way (#5727): the rim's knots start at 0.0 where they started at
/// 7.2e-16, the cylinder's placement point is the origin where its y was -1.8e-15, and the rim's
/// control points and the reference and axis directions move by under 1.6e-14. Topology is
/// unchanged, and the body reads back with volume 6283.185307179586 (2 pi x 1000, exact) where it
/// read 6283.185307179584.
/// An edge whose pcurve gap is past half its tolerance is raised to three times that gap, not
/// one and a half (solidcore#3388), so the record check's zone holds the gap: the fillet's
/// line #8 doubles (0.0175 -> 0.0350, its widest such edge), and both `rod_doubled_edge.step`
/// exports differ only on line #8 (0.21407051524973394 -> 0.21407085951836702), the widest
/// tolerance after the pcurves of its four raised edges are fitted to the wider zone.
/// `stepped_tapered_hole.step` is new (solidcore#3253): a block whose stepped, tapered hole has
/// whole-turn cone faces that close on their seams beside a quarter line.
/// `bent_strip_micrometre_cuts.step` is new (#22579): SolidCraft's export of a bent strip with two
/// cuts, which the reader reads finer than the file states.
/// `cone-wall-side-edge-bulging-into-its-gap.step` (#25655) and
/// `cone-wall-starting-at-a-vertex-coarse-tolerance.step` (#25698) are new: a drafted cone wall
/// whose whole-turn form's seam is turned into its face's gap.
/// A vertex at the end of an edge that lies off a face now covers its gap from that face at the
/// check's factor for a vertex, a quarter of its tolerance (solidcore#3508), so the widest such
/// vertex sets line #8, the uncertainty, and nothing else moves:
/// `cylinder_rim_off_its_wall.step` 6.000000000056722e-4 -> 1.1999999999972033e-3 (which now
/// reads without the Vertex/Face Bad Gaps it needed repair for) and
/// `tube_patch_shorter_than_its_face.step` 0.015000000000002345 -> 0.03000000000000469.
/// `rounded-cube-conic-corners.step` keeps #431's digest: on top of #431's remeasured edges and
/// vertices, solidcore#3508 leaves its export byte-identical.
/// A reversed trim now crosses SMLib's flat arrays as t -> -t, and a trim whose knots already span
/// its edge is not mapped onto it again (#11615): the remap rounded interior knots. Imported curves
/// keep their knots as the body carries them, by at most 2.7e-15 from what main wrote; on the
/// current base this moves four Linux rows: three cubic curves of the fillet,
/// `ruled-spline-patch-reparametrised.step` and `net_steps_back_within_tolerance.step` (one curve
/// each) and the assembly's pin circle (one knot, pi, one ulp); `thread_crest_band.step` matches
/// main. Degrees, multiplicities, end knots and control points are unchanged, and
/// every export reads back as before. The Windows fixed records' exports are unchanged; the macOS
/// rows were not measured again.
/// Rational B-spline surfaces of revolution are now recognised on STEP import as exact analytic
/// surfaces (`CYLINDRICAL_SURFACE`, `SPHERICAL_SURFACE`, `TOROIDAL_SURFACE`) instead of remaining
/// raw B-spline surfaces (#25511): `cylinder_nurbs.step` and `1721-closed-bspline-tube-face`
/// export as `CYLINDRICAL_SURFACE`, `dome_nurbs.step` and `3880-nurbs-hemisphere-dome` export as
/// `SPHERICAL_SURFACE`, `discord-2026-10-30-fillet.step`'s four toroidal fillet patches export as
/// `TOROIDAL_SURFACE`, and `torus_ring_nurbs.step` takes the revolution-derived torus placement.
/// Every one of the six reads back with identical face count and volume within 1e-6.
/// The record's spline and revolution surfaces are now evaluated by solidcore's evaluator
/// (`solidcore_ops::eval_surface::ExactSurface`), which differs from the services evaluator it
/// replaces in the last bits only (a 400k-record differential: spline points within 1.2e-14
/// relative, first derivatives 2.5e-13, projections 1.2e-11, second derivatives 1.8e-11). Three
/// rows move with it, each only on a cylinder recognised from another surface (a B-spline in the
/// rod, an extruded circle in 3208). Both `rod_doubled_edge.step` exports: the cylinder's radius
/// 19.999999999999783 -> 20.000000000000306
/// (5.2e-13, 2.6e-14 relative), its placement point by at most 5.4e-13 (4.5e-15 of the model's
/// 120 mm), its reference direction by 9.1e-15, and its axis comes out exactly (0, 0, 1) where it
/// was (0, 0, 1.0000000000000002), so the writer shares the file's existing +Z direction and
/// every later entity number drops by one (DIRECTION 14 -> 13); line #8, the uncertainty,
/// 0.21407085951836702 -> 0.2140708595183102 (2.7e-13 relative, inside the projection bound).
/// Kernel-case 3208: its cylinder's radius 10.000000000000009 -> 10.000000000000002 (7.1e-15),
/// one placement coordinate by 7.1e-15 and two direction components by at most 8.9e-16. In all
/// three every other entity, topology included, is the same text after that renumbering, and
/// every count of entities by type is equal apart from the shared direction. The macOS rows
/// were not measured again.
/// `rounded_disc_cut_vertices_off.step`'s cylinder side starts about 6e-9 rad before its frame's
/// x axis, within the tolerance's reach of the seam of its whole-turn form, and is now read with
/// its frame turned about the axis so the seam lies in the cut's gap (#29256): the cylinder's
/// reference direction is (1, 0, 0) where it was (0.85, 0.527, 0), and the bottom circle's pcurve
/// on its plane is the same arc (radius 10 within 6e-15, the same ends) on the turned quarter grid,
/// 9 control points where it had 11 with a first span of 8.5e-8 mm whose control points coincided.
/// Topology, every entity before that face and the volume (1722.084692653) are unchanged; the
/// file and its export now read without SMLib's checks #36 and #15 failing ("needs repair").
/// #28481 routed the kernel's transcendental functions (sin, cos, atan2, exp and the rest) through
/// one pure-Rust libm, so this export writes the same bytes on every platform and the macOS set
/// that stood beside this table is gone: macOS now writes each of these digests. Eleven rows moved
/// with it, measured as the exports' text just before and after #28481: `rod_doubled_edge.step`
/// (both copies, 2 numbers by 4 ulp), `curve_warnings_block.step` (7 numbers, at most 2.8e-14) and
/// `block_bore_rim_edge_without_curve.step` (385 numbers, at most 1.1e-14) change only in numbers.
/// In `discord-2026-10-30-fillet.step`, `torus_patch_and_rest.step` and
/// `tube_windows_covering_every_angle.step` a point, direction or axis now rounds to the same bits
/// as another, or apart from it, so the writer, which writes each value once, shares one more or
/// one fewer (the fillet one point fewer, the torus patch one direction more, the tube one point,
/// one direction and one axis fewer); every other count of entities by type is equal. The other three rows (`cylinder_inch.step`,
/// `cylinder_rim_two_edges_at_spline_seam.step`, `swept_tube_last_wall.step`) and the assembly
/// are the bytes macOS wrote before, which glibc's rounding had made different on Linux.
/// `elliptic_segment.step` (93f3d5f621) gets its pin.
/// `4005-cylinder-written-as-near-zero-cone` (the input's `CONICAL_SURFACE` has a semi angle of
/// 8e-12) is read since #33979 as the cylinder it is to rounding error, so its export writes
/// `CYLINDRICAL_SURFACE('',#69,5.0)` on the file's own origin and +Z, with the reference
/// direction (1, 0, -0), where it wrote `CONICAL_SURFACE('',#71,5.0,8.000000661922969E-12)` on
/// a placement a few 1e-16 off those. Line by line that is three entities fewer (the placement's
/// point and two directions) and one different (the surface); every other entity is the same text
/// after the renumbering.
/// Both `rod_doubled_edge.step` exports move with #33582, which gives a spline a tangent at a point
/// where its first derivative is zero, for the steps that ask for one. Measured as the exports' text
/// just before and just after it: of the 1750 lines only line #8, the uncertainty, differs,
/// 0.21407085951831023 -> 0.2140708595187045 (3.9e-13 mm, 1.8e-12 relative). It is the widest edge
/// tolerance, three times a measured gap, so the change is rounding in that measurement. Every
/// point, curve, surface and face is the same text.
///
/// `dome.step` and `tiny_rounds_coarse_tolerance.step` each have one arc along a sphere's meridian,
/// whose circle is now measured from the sphere's equator (solidcore#3780). That writes one more
/// DIRECTION, the circle's reference direction, and numbers the lines after it one higher. The
/// circle's centre, axis and radius, and every point and surface, are the same text.
/// In `ball_through_hole_and_flat_axes_turned.step` and `ball_through_hole_beside_flat_axes_turned.step`
/// (2 lines each), `ball_through_hole_seams_in_two_and_three_edges.step` and
/// `ball_two_flats_seam_runs_on_to_a_pole.step` (1 line each) such an arc was measured from the
/// equator already, and its axis and reference direction are now worked out from the sphere's frame:
/// `DIRECTION` lines alone, by at most 1.1e-16 a number, on top of the change below (#29354).
/// `ball_two_holes_one_touching_the_seam.step` has one too. Its reference direction, worked out from
/// the sphere's frame, is (1, 0, 0) where it was (1, 0, -0). That is a direction the file already
/// has, so the export has one DIRECTION less and the lines after it are numbered one lower. Every
/// other line is the same text.
///
/// A circle or ellipse edge now keeps the Y axis the body holds when it is read and written, where
/// it was made again from the axis and X (#29354). Measured as the exports' text just before and
/// just after, twelve rows move, in `DIRECTION` lines alone and by at most 3.4e-16 a number:
/// `discord-2026-10-30-fillet.step` (9 lines), `curve_warnings_block.step` (1),
/// `hole_round_revolved.step` (6), `swept_tube_last_wall.step` (3), `torus_patch_and_rest.step` (6),
/// `torus_patch_and_rest_revolved.step` (2), `ball_through_hole_and_flat_axes_turned.step` (5),
/// `ball_through_hole_seams_in_two_and_three_edges.step` (5),
/// `ball_two_flats_seam_runs_on_to_a_pole.step` (2), `elliptic_ring_ends_a_rounding_apart.step` (3) and
/// both `rod_doubled_edge.step` exports (3, by at most 6.7e-16). In the last, a circle's axis is
/// (0.9999999999999999, 0, 0) where it was exactly (1, 0, 0), a direction the writer had shared, so
/// the text has one `DIRECTION` more and later entities move up by one. Every other line is the
/// same text after that renumbering.
///
/// On this branch, `ring_arc_spline_10_digits.step` moves the same way with that change: 3
/// `DIRECTION` lines, by at most 3.4e-16 a number.
///
/// Two balls with holes across their sphere's seam, `ball_through_hole_seams_in_two_and_three_edges.step`
/// and `ball_two_holes_one_touching_the_seam.step`, move with #38427: the ball's face is written with
/// a point at a pole and one boundary for each hole, where one boundary ran along the seam. The first
/// moves with the `DIRECTION` lines above as well.
///
/// `tiny_rounds_stepped_bar.step` differs only on line #8, the uncertainty (#40245):
/// 0.0015307337294608824 -> 0.0015307337294600618, by hand r sqrt(2 - sqrt(2)) / 4 =
/// 0.00153073372946036. It is the finer tolerance the file is read at, a quarter of its shortest
/// edge, now measured on the whole body where it was measured on the face that enclosed no area.
/// Four `tests/step-regressions` exports move with #36256, which proves an imported edge's gap from
/// its trim by the composed bound where it was bisected. Measured as the exports' text with and
/// without it, only line #8, the uncertainty (the widest tolerance, set from that gap), differs:
/// `block_bore_rim_edge_without_curve.step` 1.9208422717179193e-6 -> 1.9091174181777193e-6,
/// `thin_plate_spline_round.step` 1.0166965944475413e-4 -> 1.0164963260401626e-4,
/// `thread_crest_band.step` 7.33824834479552e-5 -> 7.332980942880122e-5 and
/// `torus_ring_flat_one_loop.step` 2.5115022963742735e-4 -> 2.512526447711912e-4.
/// The same four move with #42762, which gives such an edge 1e-9 mm of room over its proved gap.
/// Measured the same way, again only line #8 differs, and each number is 2e-9 higher.
/// The gap between an edge and its pcurve is now also measured in the middle of each of a spline's
/// knot spans, where the kernel does not prove it (#42078). Measured as the exports' text just
/// before and just after, three rows move, in line #8 alone, the uncertainty, which is the widest
/// edge tolerance, three times a measured gap: `discord-2026-10-30-fillet.step` 0.03501656377241419 ->
/// 0.035140351871938716 and both `rod_doubled_edge.step` exports 0.2140708595187045 ->
/// 0.214283057298345. The new points show those edges 4.1e-5 mm and 7.1e-5 mm further off, so the
/// tolerance that covers them is wider. Every point, curve, surface and face is the same text.
/// On this branch, `lens-loft-rims-the-kernel-trims-hold.step` moves the same way with that change:
/// 2 `DIRECTION` lines, by at most 3.9e-31 a number (components of about 1e-15).
///
/// `lofted-bend-arc-on-a-loft-row.step` moved when main came in: the pcurve of its circle at
/// z = 57 has 201 points in place of 65 and is up to 9.66e-6 mm from the circle, not 9.68e-5 mm, and
/// the edge's tolerance stays the file's 2e-5 mm. Worked out from the exported text alone,
/// at 20,001 equal parameters, the circle was up to 9.68e-5 mm from its face with 65 points and is
/// up to 9.66e-6 mm from it with 201 (4.14e-2 mm with the row's plain straight line).
///
/// Three of them move again with #37028, whose bound is tighter where a trim crosses a knot of its
/// face and rounds less. Measured as the exports' text of the two builds, only line #8 differs:
/// `thin_plate_spline_round.step` by -6.2e-13, `thread_crest_band.step` by -1.7e-13 and
/// `torus_ring_flat_one_loop.step` by -2.3e-14.
///
/// Both `rod_doubled_edge.step` exports and `issue_38224.step` move with #45773, whose gap proof sums
/// a spline's derivatives one direction at a time and so rounds differently. Measured as the exports'
/// text with and without it, only line #8 differs: 0.214283057298345 -> 0.2142830572983462 and
/// 0.0726708984398965 -> 0.07267089843979703. The second has a closed form: its edges bow 0.0363 mm
/// off a face, and 2 x 0.0363 x (1 + 1/1024) = 0.0726708984375, which both cover.
/// With #42543 below they state a hundredth of that: 0.002142830572983462 and 0.0007267089843979703.
///
/// Twenty-one exports move with #42543: a body states what it needs to be read back sound, no longer
/// its loosest edge or vertex tolerance. The exports' text with and without it differs only in the
/// uncertainty (line #8).
#[rustfmt::skip]
const DIGESTS: &[(&str, &str)] = &[
    ("solidcore/crates/solidcore-step/tests/fixtures/ball-seam-in-two-arcs.step", "cd62af0b1f0f6132"),
    ("solidcore/crates/solidcore-step/tests/fixtures/closed-spline-cylinder.step", "5d02991369dbe395"),
    ("solidcore/crates/solidcore-step/tests/fixtures/cone-wall-side-edge-bulging-into-its-gap.step", "4dddb12145b3429c"),
    ("solidcore/crates/solidcore-step/tests/fixtures/cone-wall-starting-at-a-vertex-coarse-tolerance.step", "d24337364b1c676a"),
    ("solidcore/crates/solidcore-step/tests/fixtures/cylinder-cross-hole-occ.step", "3d5e36248565489c"),
    ("solidcore/crates/solidcore-step/tests/fixtures/discord-2026-10-30-fillet.step", "0b968627d063e992"),
    ("solidcore/crates/solidcore-step/tests/fixtures/lens-loft-rims-the-kernel-trims-hold.step", "cd70e3c221083ef9"),
    ("solidcore/crates/solidcore-step/tests/fixtures/lofted-bend-arc-on-a-loft-row.step", "f57f0918bda6f4d4"),
    ("solidcore/crates/solidcore-step/tests/fixtures/rod_doubled_edge.step", "9b258b91d2142fc4"),
    // #431: remeasuring the 24 over-wide edges and their vertices changes only #8, the
    // exported uncertainty (then twice the widest edge's proved distance from its trims, 1e-6
    // since #42543), from 0.00010310795324751082 mm to 9.994469179163577E-5 mm. `certified_lift`
    // has since proved 2.1315725474e-5 mm as the widest, which the 1e-6 does not show.
    ("solidcore/crates/solidcore-step/tests/fixtures/rounded-cube-conic-corners.step", "9afcfcaa522da3b7"),
    ("solidcore/crates/solidcore-step/tests/fixtures/ruled-spline-patch-reparametrised.step", "3efb101ccda94324"),
    ("solidcore/crates/solidcore-step/tests/fixtures/stepped_tapered_hole.step", "dfba907fbd37efb2"),
    // #43086: restoring the unflattened start tangent before subdividing a boundary drop span
    // removes a 2.97e-17 drift in u on three control points (#200-#202) of pcurve #301 along the
    // u = 0 boundary of loft surface #197 (2.96555327875108e-17 -> 0.0). Every other line of the
    // export (all 3D geometry, topology, and #8 uncertainty 2.000000000391887e-5) is unchanged,
    // and the body keeps volume 11974.981073565323 mm^3 and area 3161.642035583259 mm^2.
    ("solidcore/crates/solidcore-step/tests/fixtures/u-section-loft-half-circle-rims.step", "2103b90ed225832f"),
    ("tests/kernel-cases/import/1721-closed-bspline-tube-face/input.step", "f55e475a97e6fc98"),
    ("tests/kernel-cases/import/2043-outer-bound-opposing-surface-sense/input.step", "a4b0fec26512f855"),
    ("tests/kernel-cases/import/258-cone-point-vertex/input.step", "cffc334cd839f926"),
    ("tests/kernel-cases/import/258-cone-to-point/input.step", "87830e5e5d824221"),
    ("tests/kernel-cases/import/258-tiny-pin/input.step", "3e2f1b0a57364b65"),
    ("tests/kernel-cases/import/3098-bspline-edges-over-tiny-knot-span/input.step", "e4bc576aa8df989a"),
    ("tests/kernel-cases/import/3208-extruded-ellipse-face-over-parameter-seam/input.step", "d925d6e2d7c753fa"),
    ("tests/kernel-cases/import/3352-vertex-off-its-edge-curve/input.step", "13f271db3b5eece7"),
    ("tests/kernel-cases/import/3730-void-oriented-shell-false/input.step", "a9ae947390285cfe"),
    ("tests/kernel-cases/import/3880-cylinder-seam-edge/input.step", "b9784efcb770fad1"),
    ("tests/kernel-cases/import/3880-nurbs-hemisphere-dome/input.step", "dacbc0a3552be709"),
    ("tests/kernel-cases/import/3963-closed-spline-edge-vertex-past-start/input.step", "c47e035eaac39ae9"),
    ("tests/kernel-cases/import/4005-cylinder-written-as-near-zero-cone/input.step", "45b8d363d799f8f0"),
    ("tests/kernel-cases/import/4006-plane-written-as-cone-of-nearly-right-angle/input.step", "0536a7de75306433"),
    ("tests/step-conformance/cone_point.step", "3b37a55a54826861"),
    ("tests/step-conformance/cone_point_vertex.step", "149692078eb308d8"),
    ("tests/step-conformance/cylinder.step", "553309a3e65f8b8e"),
    ("tests/step-conformance/cylinder_inch.step", "e1ce5bf784bd1880"),
    ("tests/step-conformance/cylinder_nurbs.step", "42de067a39f7f74c"),
    ("tests/step-conformance/cylinder_placed.step", "898478a133dce315"),
    ("tests/step-conformance/cylinder_seam.step", "b60a283129af5519"),
    ("tests/step-conformance/cylinder_twice.step", "ab4a283074f75fd2"),
    ("tests/step-conformance/dome.step", "f14c4bac32009f2d"),
    ("tests/step-conformance/dome_nurbs.step", "df9b43d1a59d00af"),
    ("tests/step-conformance/far_cylinder.step", "c7182d0fc34571b0"),
    ("tests/step-conformance/grooved_shaft.step", "75ca9b64939ad7e6"),
    ("tests/step-conformance/plate_100_holes.step", "65f7840ff2a19047"),
    ("tests/step-conformance/sheet_disc.step", "cf2b249acd719565"),
    ("tests/step-conformance/tiny_pin.step", "d1f6bfc23f66e54d"),
    ("tests/step-conformance/torus_ring_nurbs.step", "07abc558d865feb7"),
    ("tests/step-conformance/washer.step", "3c03e85536ca0fb7"),
    ("tests/step-regressions/ball_screw_flank.step", "15ea1277b7339f02"),
    ("tests/step-regressions/ball_through_hole_and_flat_axes_turned.step", "8fa9511808789055"),
    ("tests/step-regressions/ball_through_hole_beside_flat_axes_turned.step", "70d1d86a6bbc4119"),
    ("tests/step-regressions/ball_through_hole_seams_in_two_and_three_edges.step", "1f95500ef085d9de"),
    ("tests/step-regressions/ball_two_flats_seam_runs_on_to_a_pole.step", "18c3e31df9171ff2"),
    ("tests/step-regressions/ball_two_holes_one_touching_the_seam.step", "dd0b51919e32acc0"),
    ("tests/step-regressions/bar_side_hole_swept_walls.step", "67e3eaacaada8186"),
    ("tests/step-regressions/bar_stepped_end_sloped.step", "9321edb557e6fba3"),
    ("tests/step-regressions/bent_strip_micrometre_cuts.step", "6f9ed7d251b04484"),
    ("tests/step-regressions/block_bore_rim_edge_without_curve.step", "4af9aea60e0a3173"),
    ("tests/step-regressions/block_edge_off_its_face.step", "965c5ec228372cfa"),
    ("tests/step-regressions/block_hole_two_half_arc_rims.step", "7f4a648928f0c5a8"),
    ("tests/step-regressions/block_hole_two_half_arc_rims_reversed.step", "ff13e4841fd6b528"),
    ("tests/step-regressions/block_vertex_off_its_edges.step", "0d7ed3c3a0dde2c0"),
    ("tests/step-regressions/box_edge_short_of_its_vertex.step", "48be0d57168efbac"),
    ("tests/step-regressions/box_top_face_above_its_edges.step", "31681935c048ac87"),
    ("tests/step-regressions/cone_band_rims_same_winding.step", "965316f7dce060a6"),
    ("tests/step-regressions/cone_band_split_rim_same_winding.step", "9d5e70fcd44060ad"),
    ("tests/step-regressions/cr_edgetol_0001.step", "30486266f0cfd41a"),
    ("tests/step-regressions/curve_warnings_block.step", "e65e43577abb23f6"),
    ("tests/step-regressions/cylinder_rim_off_its_wall.step", "f803fe8beebc9a47"),
    ("tests/step-regressions/cylinder_rim_two_edges_at_spline_seam.step", "bd0afd6201326154"),
    ("tests/step-regressions/cylinder_spline_rims.step", "09f9eb96001ac8bb"),
    ("tests/step-regressions/cylinders_offset_by_a_strip.step", "b3e359e2fd5ca6c6"),
    ("tests/step-regressions/elliptic_ring_ends_a_rounding_apart.step", "c9f405e7ffa04265"),
    ("tests/step-regressions/elliptic_ring_seam_opposite_spline_start.step", "1b0e9a2447a38916"),
    ("tests/step-regressions/elliptic_ring_seam_opposite_spline_start_above.step", "c061b713cc32a40c"),
    ("tests/step-regressions/elliptic_ring_stretched_ends_a_rounding_apart.step", "49fc8bc0efe4b23e"),
    ("tests/step-regressions/elliptic_segment.step", "df9c065cb182964d"),
    ("tests/step-regressions/grooved_shaft_one_cylinder_face.step", "747677f61238e15d"),
    ("tests/step-regressions/grooved_shaft_without_outer_bound.step", "e8b52b3c314cf40f"),
    ("tests/step-regressions/hole_round_revolved.step", "700c86e3dec6272c"),
    ("tests/step-regressions/issue_38224.step", "4765df25f6b87776"),
    ("tests/step-regressions/net_steps_back_within_tolerance.step", "a73ddd646251abb1"),
    ("tests/step-regressions/pipe_spline_bore_without_a_seam.step", "9cbda4a6cce50aa8"),
    ("tests/step-regressions/ring_arc_spline_10_digits.step", "90da08ba4d63da76"),
    ("tests/step-regressions/ring_spline_ends_apart.step", "5c4eccd4de4442fe"),
    ("tests/step-regressions/ring_spline_ends_apart_two_faces.step", "dcb475e42b54428e"),
    ("tests/step-regressions/rod_cross_hole_rim_off_curve_start.step", "be6493ef95ec5150"),
    ("tests/step-regressions/rod_doubled_edge.step", "9b258b91d2142fc4"),
    ("tests/step-regressions/rounded_cylinder_spline_8_digits.step", "d14adf8ecd40cb93"),
    ("tests/step-regressions/rounded_disc_cut_vertices_off.step", "7a43b7a79cff260e"),
    ("tests/step-regressions/stepped_block_lens.step", "08aa62c922b171d2"),
    ("tests/step-regressions/stepped_block_plain.step", "444a346a276a2a3d"),
    ("tests/step-regressions/stepped_block_wide_lens.step", "f9629621b8dd20cc"),
    ("tests/step-regressions/strip_past_its_patch.step", "beac7ed3905fb62f"),
    ("tests/step-regressions/swept_tube_last_wall.step", "859cd35314121f80"),
    ("tests/step-regressions/thin_plate_spline_round.step", "8565972f310d28b9"),
    ("tests/step-regressions/thread_crest_band.step", "2f95767146353f33"),
    ("tests/step-regressions/tiny_rounds_coarse_tolerance.step", "9bcf972684b247cc"),
    ("tests/step-regressions/tiny_rounds_stepped_bar.step", "561ea49a9b32b5aa"),
    ("tests/step-regressions/torus_patch_and_rest.step", "5e60327182b61bc7"),
    ("tests/step-regressions/torus_patch_and_rest_revolved.step", "6193a62e16430f82"),
    ("tests/step-regressions/torus_ring_flat_one_loop.step", "789c32eda9f6cd22"),
    ("tests/step-regressions/tube_fitted_edge_seam_vertex.step", "c2cc4af53981046a"),
    ("tests/step-regressions/tube_patch_shorter_than_its_face.step", "0ec89ef8a9a91b29"),
    ("tests/step-regressions/tube_windows_covering_every_angle.step", "1316f683b5c0bd50"),
    ("tests/step-regressions/two_prisms_overlapping_at_an_edge.step", "9f60bd5dca1e7c85"),
    // Line #8, the uncertainty, follows the widest edge's proved distance from its trims, 4.5497e-4 mm
    // on the flat end faces. The two wavy edges stand 4.1288e-4 mm off their trims on the wall (the
    // largest at 20,001 parameters) and `certified_lift` proves 4.4069e-4 for those.
    ("tests/step-regressions/wavy_wall_breaks_close_together.step", "081a79dc917fd767"),
    ("(assembly)", "86173d4e44182a16"),
];

/// Each body's (face count, volume) as read.
fn measures(bodies: &[solidcraft_kernel::ImportedBody]) -> Vec<(usize, f64)> {
    bodies
        .iter()
        .map(|b| {
            let m = measure(&b.body).unwrap();
            (m.faces, m.volume)
        })
        .collect()
}

/// Whether an import's checks name no body that needs repair.
fn sound(imp: &solidcraft_kernel::StepImport) -> bool {
    imp.report.issues.iter().all(|i| i.kind != IssueKind::NeedsRepair)
}

/// The export reads back as the same bodies: face counts equal, volumes within 1e-6, and none in
/// need of repair where none was (`was_sound`).
fn round_trip(name: &str, first: &[(usize, f64)], was_sound: bool, text: &str) -> Result<(), String> {
    let again = step_import(text).map_err(|e| format!("{name}: the export does not read back: {e}"))?;
    if was_sound && !sound(&again) {
        return Err(format!("{name}: sound as read, its export needs repair: {:?}", again.warnings));
    }
    let second = measures(&again.bodies);
    if first.len() != second.len() {
        return Err(format!("{name}: {} bodies read back as {}", first.len(), second.len()));
    }
    for (i, ((f0, v0), (f1, v1))) in first.iter().zip(&second).enumerate() {
        if f0 != f1 {
            return Err(format!("{name}: body {i}: {f0} faces read back as {f1}"));
        }
        if (v0 - v1).abs() > 1e-6 * v0.abs().max(v1.abs()) {
            return Err(format!("{name}: body {i}: volume {v0} read back as {v1}"));
        }
    }
    Ok(())
}

#[cfg(all(target_os = "windows", target_env = "msvc", target_arch = "x86_64"))]
fn fixed_input_digest(name: &str, live: &[solidcraft_kernel::ImportedBody], header: &StepHeader) -> Option<String> {
    use solidcraft_kernel::{decode_native_body, encode_native_body};

    // Inputs captured from the unchanged Linux test at 6ff467866. The existing
    // DIGESTS identify the writer's output for these exact records.
    let input: &[u8] = match name {
        "solidcore/crates/solidcore-step/tests/fixtures/discord-2026-10-30-fillet.step" => {
            include_bytes!("fixtures/step-export-inputs/discord-2026-10-30-fillet.scbrep")
        }
        "tests/step-regressions/cylinder_rim_off_its_wall.step" => include_bytes!("fixtures/step-export-inputs/cylinder_rim_off_its_wall.scbrep"),
        "tests/step-regressions/thread_crest_band.step" => include_bytes!("fixtures/step-export-inputs/thread_crest_band.scbrep"),
        "tests/step-regressions/torus_patch_and_rest.step" => include_bytes!("fixtures/step-export-inputs/torus_patch_and_rest.scbrep"),
        _ => return None,
    };
    let [live] = live else { panic!("{name}: expected one imported body, got {}", live.len()) };
    let fixed = decode_native_body(input).unwrap_or_else(|e| panic!("{name}: fixed input: {e}"));
    assert!(encode_native_body(&fixed).unwrap() == input, "{name}: fixed input bytes changed on decode");
    assert_eq!(fixed.face_count(), live.body.face_count(), "{name}: imported face count");
    assert_eq!(fixed.edge_count(), live.body.edge_count(), "{name}: imported edge count");
    assert_eq!(fixed.paint(), live.body.paint(), "{name}: imported face paint");

    let reference_volume = measure(&fixed).unwrap().volume;
    let live_volume = measure(&live.body).unwrap().volume;
    let volume_delta = (reference_volume - live_volume).abs();
    assert!(volume_delta <= 1e-6 * reference_volume.abs().max(live_volume.abs()), "{name}: imported volume {live_volume}, fixed {reference_volume}");

    // Keep the current import's name and colour in the byte check.
    let body = ExportBody { name: live.name.clone(), body: &fixed, color: live.color };
    let bytes = step_export_bodies(&[body], header).unwrap_or_else(|e| panic!("{name}: fixed input export: {e}"));
    // `discord-2026-10-30-fillet.scbrep` is still the 6ff467866 Linux capture (prior to #20422):
    // verify the STEP writer stays byte-identical on that record while `DIGESTS` pins the live
    // digest (post-#20422, and since #28481 the same on every platform). Both moved with the
    // accuracy a body states (#42543).
    if name == "solidcore/crates/solidcore-step/tests/fixtures/discord-2026-10-30-fillet.step" {
        assert_eq!(digest(&bytes), "d5ed74127d8b0503", "{name}: fixed input export changed");
        return Some("0b968627d063e992".to_string());
    }
    // `torus_patch_and_rest.scbrep` is the record read before #28481: the writer stays
    // byte-identical on it, while `DIGESTS` pins the live digest, whose export shares one direction
    // fewer now that two of them round apart.
    if name == "tests/step-regressions/torus_patch_and_rest.step" {
        assert_eq!(digest(&bytes), "53f942fe6c191fbb", "{name}: fixed input export changed");
        return Some("5e60327182b61bc7".to_string());
    }
    // `cylinder_rim_off_its_wall.scbrep` is the record read before solidcore#3508 covered its
    // vertices' gaps from their faces: the writer stays byte-identical on it, while `DIGESTS` pins
    // the live Linux digest, whose only change is line #8, the uncertainty. Both moved with the
    // accuracy a body states (#42543).
    if name == "tests/step-regressions/cylinder_rim_off_its_wall.step" {
        assert_eq!(digest(&bytes), "5b3f86cd435fc1cd", "{name}: fixed input export changed");
        return Some("f803fe8beebc9a47".to_string());
    }
    Some(digest(&bytes))
}

#[test]
fn step_export_keeps_its_bytes_and_reads_back() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let print = std::env::var_os("STEP_EXPORT_BYTES_PRINT").is_some();
    let mut table: Vec<(String, String)> = Vec::new();
    let mut failures = Vec::new();
    for name in fixtures(&root) {
        let text = std::fs::read_to_string(root.join(&name)).unwrap();
        let imp = step_import(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        let bodies: Vec<ExportBody> = imp.bodies.iter().map(|b| ExportBody { name: b.name.clone(), body: &b.body, color: b.color }).collect();
        let file_name = name.rsplit('/').next().unwrap_or(&name).to_string();
        let header = StepHeader { file_name, ..Default::default() };
        let out = step_export_bodies(&bodies, &header).unwrap_or_else(|e| panic!("{name}: {e}"));
        let output_digest = digest(&out);
        #[cfg(all(target_os = "windows", target_env = "msvc", target_arch = "x86_64"))]
        let output_digest = if print { output_digest } else { fixed_input_digest(&name, &imp.bodies, &header).unwrap_or(output_digest) };
        table.push((name.clone(), output_digest));
        let needs_repair = NEEDS_REPAIR_BACK.contains(&name.as_str());
        let read_back = round_trip(&name, &measures(&imp.bodies), sound(&imp) && !needs_repair, &out);
        if needs_repair && step_import(&out).is_ok_and(|again| sound(&again)) {
            failures.push(format!("{name}: its export needs no repair now; take it off NEEDS_REPAIR_BACK"));
        }
        if NO_READ_BACK.contains(&name.as_str()) {
            // Still the known gap: when it is fixed this fails, and the fixture leaves the list.
            if read_back.is_ok() {
                failures.push(format!("{name}: reads back now; take it off NO_READ_BACK"));
            }
        } else if let Err(e) = read_back {
            failures.push(e);
        }
    }
    // An assembly: a part placed twice, names (one not ASCII) and a colour.
    let bx = box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 5.0)).unwrap();
    let pin = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 8.0).unwrap();
    let rot90 = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [50.0, 0.0, 0.0, 1.0]];
    let shift = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 5.0, 1.0]];
    let products = vec![
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Root Ä".into(),
            bodies: vec![ExportBody { name: "Base".into(), body: &bx, color: Some([1.0, 0.0, 0.0]) }],
            children: vec![(1, shift, "Pin:1".into()), (1, rot90, String::new())],
        },
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Pin".into(),
            bodies: vec![ExportBody { name: "Shaft".into(), body: &pin, color: None }],
            children: vec![],
        },
    ];
    let header = StepHeader {
        part_number: String::new(),
        revision: String::new(),
        file_name: "assembly.step".into(),
        time_stamp: "2026-11-12T00:00:00".into(),
        author: "a".into(),
        organization: "o".into(),
        description: "d".into(),
        ..Default::default()
    };
    let out = step_export_products(&products, 0, &header).unwrap();
    table.push(("(assembly)".into(), digest(&out)));
    if print {
        for (name, d) in &table {
            println!("    (\"{name}\", \"{d}\"),");
        }
        return;
    }
    let expected: Vec<(String, String)> = DIGESTS.iter().map(|(n, d)| ((*n).to_string(), (*d).to_string())).collect();
    assert!(failures.is_empty(), "round trips: {failures:#?}");
    let changed: Vec<_> = table.iter().filter(|row| !expected.contains(row)).collect();
    assert_eq!(table, expected, "the export's bytes changed: {changed:#?}");
}

/// Kernel case 3098 is a 30 × 20 × 10 block whose 12 straight edges are degree-1 B-splines on the
/// knots (0, 1e-7). STEP import now rescales such a curve's parameter by a power of two (#16441),
/// so its export writes the scaled knots on the edges' curves and on their pcurves, which share the
/// edge's parameter: the only row of [`DIGESTS`] that moved. The curve itself is unchanged: every
/// written spline's knots are the file's (0, 1e-7) times 2^k exactly (a power-of-two
/// scale changes only the exponent, and 0 has no shift), and the export reads back as the same
/// block, measured against its closed form (V = 6000, A = 2(600 + 300 + 200) = 2200, box
/// [0, 30] × [0, 20] × [0, 10], 6 faces, 12 edges, 8 vertices) to measure's integration accuracy
/// (1e-8 relative).
#[test]
fn the_tiny_knot_span_block_exports_its_knots_scaled_exactly_and_reads_back_as_the_block() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let text = std::fs::read_to_string(root.join("tests/kernel-cases/import/3098-bspline-edges-over-tiny-knot-span/input.step")).unwrap();
    let imp = step_import(&text).unwrap();
    let bodies: Vec<ExportBody> = imp.bodies.iter().map(|b| ExportBody { name: b.name.clone(), body: &b.body, color: b.color }).collect();
    let out = step_export_bodies(&bodies, &StepHeader { file_name: "input.step".into(), ..Default::default() }).unwrap();

    let mut splines = 0;
    for entity in out.split(';').filter(|e| e.contains("B_SPLINE_CURVE_WITH_KNOTS(")) {
        let entity: String = entity.split_whitespace().collect();
        // The knots are the last parenthesised list before the knot spec.
        let end = entity.rfind("),").unwrap();
        let knots: Vec<f64> = entity[entity[..end].rfind('(').unwrap() + 1..end].split(',').map(|k| k.parse().unwrap()).collect();
        assert_eq!(knots.len(), 2, "{entity}");
        assert_eq!(knots[0], 0.0, "{entity}");
        let scale = knots[1] / 1e-7;
        let k = scale.det_log2().round() as i32;
        assert!(k >= 1, "{entity}: scale {scale}: not rescaled");
        assert_eq!(knots[1].to_bits(), (1e-7 * 2f64.det_powi(k)).to_bits(), "{entity}: {} is not 1e-7 · 2^{k}", knots[1]);
        splines += 1;
    }
    // The 12 edges' curves, and their pcurves on the same parameter.
    assert!(splines >= 12, "{splines} splines for 12 edges");

    let again = step_import(&out).unwrap();
    assert_eq!(again.bodies.len(), 1);
    let b = &again.bodies[0];
    assert!(b.closed);
    let m = measure(&b.body).unwrap();
    let rel = |a: f64, b: f64| (a - b).abs() / b.abs();
    assert!(rel(m.volume, 6000.0) <= 1e-8, "volume {}", m.volume);
    assert!(rel(m.area, 2200.0) <= 1e-8, "area {}", m.area);
    assert_eq!((m.faces, m.edges, m.vertices), (6, 12, 8));
    let (lo, hi) = (m.bbox.min, m.bbox.max);
    for (got, want) in [(lo.x, 0.0), (lo.y, 0.0), (lo.z, 0.0), (hi.x, 30.0), (hi.y, 20.0), (hi.z, 10.0)] {
        assert!((got - want).abs() <= 1e-8 * 30.0, "box {lo:?} .. {hi:?}");
    }
}

/// #44571: a quarter ring, its outer bottom edge rounded and the ring shelled open at one flat end,
/// written and read back. The rectangle 25 <= r <= 200, -150 <= z <= 0 turns a quarter turn about
/// Z; its outer bottom edge is rounded with radius 20, and Shell leaves walls of 10, open at the
/// end in the plane y = 0. Shell's inner round is its torus (major radius 180, minor 10) run on by
/// a straight strip a few ten-thousandths of a millimetre long past each tangent edge, and the face
/// reaches into the strips, so the file holds it as a rational spline. Read back, it was given the
/// torus SMLib's test works out of that spline, about 2e-9 mm off the round's, though nothing
/// proved it on the spline: at the check's midpoint (`SmSurfOfRevolution` test 3) it lay 7.9e-10
/// off its spline, where 1.9e-10 is allowed, and the import said the part needed repair. The spline
/// now stays the face's surface, and the part reads back with nothing to repair.
///
/// The volume is the closed form. The profile's first moment about the axis is that of the
/// rectangle, (200² − 25²)/2 · 150, less that of its corner outside the round: the square
/// [180, 200] × [−150, −130], (200² − 180²)/2 · 20, less the quarter disc of radius 20 about
/// (180, −130), 100π at 180 + 80/(3π) from the axis. Turned a quarter turn, the solid is π/2 times
/// that (Pappus). The hollow is the profile moved 10 inward, 35 <= r <= 190, −140 <= z <= −10, its
/// corner at (190, −140) rounded with radius 10, from the open end to the far end's wall moved 10
/// inward, the plane x = 10: at radius r it turns acos(10/r), so it is the integral of
/// r acos(10/r) h(r) dr, h the height at r. For 35 <= r <= 180, h = 130, and
/// ∫ r acos(a/r) dr = r²/2 acos(a/r) − (a/2) √(r² − a²); past 180 the round takes
/// 10 − √(100 − (r − 180)²) off h, which with r = 180 + 10 sin φ is a smooth integral over
/// [0, π/2], here by Simpson's rule (its error under 1e-10 mm³).
#[test]
fn a_shelled_ring_with_a_rounded_edge_reads_back_with_nothing_to_repair() {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    use solidcraft_kernel::{fillet, revolve, shell};
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

    let corners = [Vec2::new(25.0, 0.0), Vec2::new(200.0, 0.0), Vec2::new(200.0, 150.0), Vec2::new(25.0, 150.0)];
    let profile = Region2 { outer: Loop2::polygon(&corners), holes: vec![] };
    // On the XZ plane sketch y is −Z: the axis is Z.
    let ring = revolve(&Plane::XZ, &[profile], Vec2::ZERO, Vec2::Y, FRAC_PI_2).unwrap().pop().unwrap();
    // The quarter it turned through, on +Y or on −Y.
    let side = if measure(&ring).unwrap().bbox.max.y > 1.0 { 1.0 } else { -1.0 };
    let at = 200.0 * FRAC_1_SQRT_2;
    let rounded = fillet(&ring, &[Vec3::new(at, side * at, -150.0)], 20.0).unwrap();
    let shelled = shell(&rounded, &[Vec3::new(100.0, 0.0, -75.0)], 10.0).unwrap();

    let corner_outside = (200.0 * 200.0 - 180.0 * 180.0) / 2.0 * 20.0 - 100.0 * PI * (180.0 + 80.0 / (3.0 * PI));
    let moment = (200.0 * 200.0 - 25.0 * 25.0) / 2.0 * 150.0 - corner_outside;
    let turned = |r: f64| r * r / 2.0 * (10.0 / r).det_acos() - 5.0 * (r * r - 100.0).sqrt();
    let corner = |phi: f64| {
        let r = 180.0 + 10.0 * phi.det_sin();
        r * (10.0 / r).det_acos() * 10.0 * (1.0 - phi.det_cos()) * 10.0 * phi.det_cos()
    };
    let n = 2000;
    let step = FRAC_PI_2 / f64::from(n);
    let mut sum = corner(0.0) + corner(FRAC_PI_2);
    for i in 1..n {
        sum += if i % 2 == 1 { 4.0 } else { 2.0 } * corner(f64::from(i) * step);
    }
    let hollow = 130.0 * (turned(190.0) - turned(35.0)) - sum * step / 3.0;
    let volume = FRAC_PI_2 * moment - hollow;

    let made = measure(&shelled).unwrap();
    let rel = |a: f64| (a - volume).abs() / volume;
    assert!(rel(made.volume) <= 1e-8, "the shelled ring: {} against {volume}", made.volume);
    let ring = [ExportBody { name: "ring".into(), body: &shelled, color: None }];
    let text = step_export_bodies(&ring, &StepHeader { file_name: "ring.step".into(), ..Default::default() }).unwrap();
    // The case: the inner round goes as a spline (the other round is a torus).
    assert!(text.contains("B_SPLINE_SURFACE("), "no spline surface in the file");

    let read = step_import(&text).unwrap();
    assert!(!read.warnings.iter().any(|w| w.contains("needs repair")), "{:?}", read.warnings);
    assert_eq!(read.bodies.len(), 1);
    let back = measure(&read.bodies[0].body).unwrap();
    assert_eq!(back.faces, made.faces);
    assert!(rel(back.volume) <= 1e-8, "read back: {} against {volume}", back.volume);
}
