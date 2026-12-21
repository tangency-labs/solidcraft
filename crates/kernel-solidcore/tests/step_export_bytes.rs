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
//! `STEP_EXPORT_BYTES_PRINT=1` prints the table instead of checking it.

// The adapter's own tests and examples, written against the router's name for it.
use cad_geom::det::DetMath;

extern crate solidcraft_kernel_solidcore as solidcraft_kernel;

use solidcore_record::Vec3;
use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, cylinder, measure, step_export_bodies, step_export_products, step_import};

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
#[rustfmt::skip]
const DIGESTS: &[(&str, &str)] = &[
    ("solidcore/crates/solidcore-step/tests/fixtures/closed-spline-cylinder.step", "2b7d457b87394f2c"),
    ("solidcore/crates/solidcore-step/tests/fixtures/cone-wall-side-edge-bulging-into-its-gap.step", "f69c2c4bb066ee1f"),
    ("solidcore/crates/solidcore-step/tests/fixtures/cone-wall-starting-at-a-vertex-coarse-tolerance.step", "299a413ead9e56dc"),
    ("solidcore/crates/solidcore-step/tests/fixtures/discord-2026-10-30-fillet.step", "e277845d64c64e05"),
    ("solidcore/crates/solidcore-step/tests/fixtures/rod_doubled_edge.step", "81af2a0906562b5a"),
    // #431: remeasuring the 24 over-wide edges and their vertices changes only #8, the
    // exported uncertainty, from 0.00010310795324751082 mm to 9.994469179163577E-5 mm.
    ("solidcore/crates/solidcore-step/tests/fixtures/rounded-cube-conic-corners.step", "bc5058ffbe75374e"),
    ("solidcore/crates/solidcore-step/tests/fixtures/ruled-spline-patch-reparametrised.step", "5289d02cb6b82e50"),
    ("solidcore/crates/solidcore-step/tests/fixtures/stepped_tapered_hole.step", "580fd86750a6eb21"),
    ("tests/kernel-cases/import/1721-closed-bspline-tube-face/input.step", "fdd65baea04385f7"),
    ("tests/kernel-cases/import/2043-outer-bound-opposing-surface-sense/input.step", "d8c5f6b3ce4ea3cf"),
    ("tests/kernel-cases/import/258-cone-point-vertex/input.step", "be8c91bead2f5a20"),
    ("tests/kernel-cases/import/258-cone-to-point/input.step", "112fb1ed128b8863"),
    ("tests/kernel-cases/import/258-tiny-pin/input.step", "7b4b8437f83a83a3"),
    ("tests/kernel-cases/import/3098-bspline-edges-over-tiny-knot-span/input.step", "07d600c03b506f20"),
    ("tests/kernel-cases/import/3208-extruded-ellipse-face-over-parameter-seam/input.step", "4223dcb36d301b5f"),
    ("tests/kernel-cases/import/3352-vertex-off-its-edge-curve/input.step", "5e6454bed8d85bc3"),
    ("tests/kernel-cases/import/3730-void-oriented-shell-false/input.step", "e461e3732a479928"),
    ("tests/kernel-cases/import/3880-cylinder-seam-edge/input.step", "183935caa3bdda17"),
    ("tests/kernel-cases/import/3880-nurbs-hemisphere-dome/input.step", "6d3e604e3fe966e6"),
    ("tests/kernel-cases/import/3963-closed-spline-edge-vertex-past-start/input.step", "3bc30242fa9c3a3f"),
    ("tests/kernel-cases/import/4005-cylinder-written-as-near-zero-cone/input.step", "ca163f057275220e"),
    ("tests/kernel-cases/import/4006-plane-written-as-cone-of-nearly-right-angle/input.step", "05c07f99a56d82c1"),
    ("tests/step-conformance/cone_point.step", "f8011a27d4b1fa9f"),
    ("tests/step-conformance/cone_point_vertex.step", "bc4c5fab88085533"),
    ("tests/step-conformance/cylinder.step", "e4e777124e084560"),
    ("tests/step-conformance/cylinder_inch.step", "885161835ff6f7e7"),
    ("tests/step-conformance/cylinder_nurbs.step", "58fd3cbedb9a4db8"),
    ("tests/step-conformance/cylinder_placed.step", "54916a649b258555"),
    ("tests/step-conformance/cylinder_seam.step", "fba8ee481853a674"),
    ("tests/step-conformance/cylinder_twice.step", "0d40e99e9e7e5d6d"),
    ("tests/step-conformance/dome.step", "054949758cf68925"),
    ("tests/step-conformance/dome_nurbs.step", "b6562ae5224b28da"),
    ("tests/step-conformance/far_cylinder.step", "dcaaaadcc9f0ef04"),
    ("tests/step-conformance/grooved_shaft.step", "83cb26c7776bcf55"),
    ("tests/step-conformance/plate_100_holes.step", "414bd143a34716e6"),
    ("tests/step-conformance/sheet_disc.step", "a88c4d5661255edc"),
    ("tests/step-conformance/tiny_pin.step", "e86130e9cc19deff"),
    ("tests/step-conformance/torus_ring_nurbs.step", "c25cd0c7ff01c91b"),
    ("tests/step-conformance/washer.step", "490ba83889e1002f"),
    ("tests/step-regressions/bar_stepped_end_sloped.step", "a1a26d28168d9b8c"),
    ("tests/step-regressions/bent_strip_micrometre_cuts.step", "7455340237d821cc"),
    ("tests/step-regressions/block_bore_rim_edge_without_curve.step", "10205667d1003636"),
    ("tests/step-regressions/block_edge_off_its_face.step", "8e25cc9a701de87d"),
    ("tests/step-regressions/block_hole_two_half_arc_rims.step", "8310504fe42be5b0"),
    ("tests/step-regressions/block_hole_two_half_arc_rims_reversed.step", "38a80d0b4a2e8441"),
    ("tests/step-regressions/block_vertex_off_its_edges.step", "72efdd244485d69a"),
    ("tests/step-regressions/cone_band_rims_same_winding.step", "5b6e4ab61f0e83df"),
    ("tests/step-regressions/cone_band_split_rim_same_winding.step", "d0cb565cdcb2a360"),
    ("tests/step-regressions/cr_edgetol_0001.step", "7773eee7c76dc421"),
    ("tests/step-regressions/curve_warnings_block.step", "8f67cfc7269c3aa3"),
    ("tests/step-regressions/cylinder_rim_off_its_wall.step", "87df449c1ae0a37d"),
    ("tests/step-regressions/cylinder_rim_two_edges_at_spline_seam.step", "07ac2f82e6bbfe7c"),
    ("tests/step-regressions/cylinder_spline_rims.step", "ed34ee7908eddf1d"),
    ("tests/step-regressions/cylinders_offset_by_a_strip.step", "9e227c320bec5ff8"),
    ("tests/step-regressions/elliptic_segment.step", "2e0709f084f5a1b1"),
    ("tests/step-regressions/grooved_shaft_one_cylinder_face.step", "3f37d2b9d6ff6c7a"),
    ("tests/step-regressions/grooved_shaft_without_outer_bound.step", "6d71a0aace555fe6"),
    ("tests/step-regressions/hole_round_revolved.step", "260e07ac4dec005d"),
    ("tests/step-regressions/net_steps_back_within_tolerance.step", "f05af8eafaea1448"),
    ("tests/step-regressions/rod_cross_hole_rim_off_curve_start.step", "9a0a7306662bdff7"),
    ("tests/step-regressions/rod_doubled_edge.step", "81af2a0906562b5a"),
    ("tests/step-regressions/rounded_disc_cut_vertices_off.step", "a0003d8feb3cfb6e"),
    ("tests/step-regressions/stepped_block_lens.step", "04c9ae5be0257814"),
    ("tests/step-regressions/stepped_block_plain.step", "1c2cdf7982d5694f"),
    ("tests/step-regressions/stepped_block_wide_lens.step", "7d224cd4212e4d8a"),
    ("tests/step-regressions/swept_tube_last_wall.step", "37fa0abf7c51eb7b"),
    ("tests/step-regressions/thin_plate_spline_round.step", "4a1427d30421c6aa"),
    ("tests/step-regressions/thread_crest_band.step", "3a61cca531bd124b"),
    ("tests/step-regressions/tiny_rounds_coarse_tolerance.step", "0909a2e6b030bd2c"),
    ("tests/step-regressions/torus_patch_and_rest.step", "021df09f0ee43427"),
    ("tests/step-regressions/torus_patch_and_rest_revolved.step", "6b2f15c1dc602029"),
    ("tests/step-regressions/torus_ring_flat_one_loop.step", "ded747bda316bbb6"),
    ("tests/step-regressions/tube_fitted_edge_seam_vertex.step", "9d0e6a896ea263d2"),
    ("tests/step-regressions/tube_patch_shorter_than_its_face.step", "fb3871bc4126a806"),
    ("tests/step-regressions/tube_windows_covering_every_angle.step", "391d9bb5c7644a82"),
    ("(assembly)", "4256f9f7676566de"),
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

/// The export reads back as the same bodies: face counts equal, volumes within 1e-6.
fn round_trip(name: &str, first: &[(usize, f64)], text: &str) -> Result<(), String> {
    let again = step_import(text).map_err(|e| format!("{name}: the export does not read back: {e}"))?;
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
    // digest (post-#20422, and since #28481 the same on every platform).
    if name == "solidcore/crates/solidcore-step/tests/fixtures/discord-2026-10-30-fillet.step" {
        assert_eq!(digest(&bytes), "5545d4ee93431803", "{name}: fixed input export changed");
        return Some("e277845d64c64e05".to_string());
    }
    // `torus_patch_and_rest.scbrep` is the record read before #28481: the writer stays
    // byte-identical on it, while `DIGESTS` pins the live digest, whose export shares one direction
    // fewer now that two of them round apart.
    if name == "tests/step-regressions/torus_patch_and_rest.step" {
        assert_eq!(digest(&bytes), "a82c8cbad7038460", "{name}: fixed input export changed");
        return Some("021df09f0ee43427".to_string());
    }
    // `cylinder_rim_off_its_wall.scbrep` is the record read before solidcore#3508 covered its
    // vertices' gaps from their faces: the writer stays byte-identical on it, while `DIGESTS` pins
    // the live Linux digest, whose only change is line #8, the uncertainty.
    if name == "tests/step-regressions/cylinder_rim_off_its_wall.step" {
        assert_eq!(digest(&bytes), "e07c2fdbef7cc0c6", "{name}: fixed input export changed");
        return Some("87df449c1ae0a37d".to_string());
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
        let read_back = round_trip(&name, &measures(&imp.bodies), &out);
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
    assert_eq!(table, expected, "the export's bytes changed");
    assert!(failures.is_empty(), "round trips: {failures:#?}");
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
