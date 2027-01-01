//! A quarter-round notch along the tilted edge where a box's face meets a slanted face
//! (#2538): the cut must give one closed solid of the closed-form volume.
//!
//! SolidCraft reports the design's cut failing with
//! `boolean::merge::p2::make_faceuse: upstream status 1001`, and the same cut with the
//! tool 2 mm longer refused with `SmFace::Test #36` ("Face Surface Seam has suspicious
//! Edge near seam"); the C++ fork refuses both. The mirror image about x = 0, whose
//! seam points away from the material, passes on both.
//!
//! The geometry says why #36 names the seam. The tool's axis is the edge itself, so the
//! cylinder meets the slanted face in the two lines a radius to either side of it, and
//! the design turns the seam onto world +y, which is exactly the line on the material
//! side. The seam is therefore an edge of the result, not a line inside a face. The
//! mirror turns the seam to -y, onto the line on the empty side, where no edge lands.
//!
//! Which line the seam lands on is therefore decided to the last bit: build the half
//! space the way the issue's repro builds it, from a rotation written out to twelve
//! digits, and the plane misses the axis by 1.5e-06 mm and 4.5e-07 rad. The seam then
//! crosses the intersection line instead of lying on it; before pre-merge grazing-seam
//! relocation (#13802, #16349) the merge left a ninth sliver face of 6.2e-4 mm2 whose
//! long edges coincided within 2e-5 mm over 85% of their length. Rotating the cylinder's
//! arbitrary parameter seam away from the transversely grazing slanted plane before the
//! merge gives the exact clean 8-face (`v5`), 7-face (`v13`) and 10-face (`v14`) solids
//! with no sliver.
//!
//! The case: the box 198 x 105.5 x 71.5 with its lower left corner at (-99, -6.5, -55),
//! first cut by the half space that leaves an edge along the line through the issue's
//! sketch origin (-12.07395, -6.5, 0.84551) along the unit of its `y_dir`
//! [0.069857, 0, 0.997557] (4.005773878 degrees from z), then cut by the cylinder of
//! radius 8 about that same line. The line lies in the box's own y = -6.5 face, so the
//! slanted face and that face meet along it at a right angle and the cylinder takes a
//! quarter of its own volume out of the wedge.
//!
//! The same case is in the kernel-rig corpus as
//! `tests/kernel_cases/booleans/2538-slant-edge-minus-tilted-notch-caps-on-faces`,
//! whose `expected.method` carries the derivation.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::field_reassign_with_default
)] // test

use solidcore::boolean::api_brep::boolean_difference;
use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::det;
use solidcore::math::{Point3, Vec3};
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::primitive::api_primitives as api;
use solidcore::sweep::api_brep::create_rotational_sweep;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::Brep;
use solidcore::Kernel;
use std::f64::consts::PI;

/// Tool radius.
const R: f64 = 8.0;
/// The box, as the issue builds it.
const BOX_LO: Point3 = Point3::new(-99.0, -6.5, -55.0);
const BOX_SIZE: (f64, f64, f64) = (198.0, 105.5, 71.5);
/// The issue's sketch origin: a point of the edge the notch runs along.
const SKETCH_O: Point3 = Point3::new(-12.07395, -6.5, 0.84551);
/// The box's top and bottom face planes, which the design's cap centres sit on.
const TOP_Z: f64 = 16.5;
const BOT_Z: f64 = -55.0;
/// The half space's cube, as the issue builds it (`solid.box` 2500 a side).
const HALF_SPACE: f64 = 2500.0;
/// The issue's `solid.move` on that cube: the axis, angle and offset as it prints them.
const ROT_AXIS: [f64; 3] = [-0.590_342_071_131, 0.590_342_071_131, -0.550_447_525_296];
const ROT_DEG: f64 = 122.339_047_500_510_76;
const MOVE: [f64; 3] = [1_230.961_628_400_702, 0.0, -142.320_693_724_926];
/// The integrator runs at accuracy 1e-7; `boolean_api.rs` grades volumes at 1e-6.
const VOLUME_REL_TOL: f64 = 1e-6;

/// How the tool body is built.
#[derive(Clone, Copy, Debug)]
enum Tool {
    /// `create_cylinder` placed by a rigid transform.
    Primitive,
    /// The issue's own path: the profile rectangle revolved a full turn.
    Revolve,
}

/// How far past the box's two faces the tool's cap centres sit, in mm along the axis.
///
/// 0 is the design (`v5` in the issue), where both cap centres land exactly on the face
/// planes; 2 is the issue's `v13`, where the whole of both caps is clear of the box and
/// the box's own faces do all the cutting.
#[derive(Clone, Copy, Debug)]
struct Past(f64);

/// Sine and cosine of the tilt: the unit of the issue's sketch `y_dir`.
fn axis_sin_cos() -> (f64, f64) {
    let (dx, dz) = (0.069857_f64, 0.997557_f64);
    let n = (dx * dx + dz * dz).sqrt();
    (dx / n, dz / n)
}

/// The notch's axis, pointing up, mirrored about x = 0 or not.
fn axis(mirror: bool) -> Vec3 {
    let (s, c) = axis_sin_cos();
    Vec3::new(if mirror { -s } else { s }, 0.0, c)
}

/// A point of the axis: the sketch origin, mirrored about x = 0 or not.
fn axis_point(mirror: bool) -> Point3 {
    let x = if mirror { -SKETCH_O.x } else { SKETCH_O.x };
    Point3::new(x, SKETCH_O.y, SKETCH_O.z)
}

/// The outward normal of the slanted face: perpendicular to the axis, in the xz plane,
/// pointing away from the material.
fn slant_normal(mirror: bool) -> Vec3 {
    let (s, c) = axis_sin_cos();
    Vec3::new(if mirror { -c } else { c }, 0.0, -s)
}

/// The seam direction the issue gives the tool: world +y unmirrored, which is the line
/// where the cylinder meets the slanted face on the material side, and -y mirrored, the
/// line on the empty side.
fn seam(mirror: bool) -> Vec3 {
    Vec3::new(0.0, if mirror { -1.0 } else { 1.0 }, 0.0)
}

/// The axial coordinate, measured from the axis point, at which the axis crosses `z`.
fn axial_at_z(z: f64) -> f64 {
    let (_, c) = axis_sin_cos();
    (z - SKETCH_O.z) / c
}

/// The box's height measured along the axis.
fn axial_height() -> f64 {
    let (_, c) = axis_sin_cos();
    BOX_SIZE.2 / c
}

/// The volume the two cuts must leave, for cap centres `past.0` mm clear of the faces.
///
/// Put (p, q, s) on the axis: p along the slanted face's outward normal, q along world
/// +y from the box's y = -6.5 face, s along the axis from the axis point. The frame is
/// orthonormal, the material of the clipped box is p <= 0 and q >= 0 near the axis, and
/// the box's own top and bottom faces bound s to an interval of the fixed length
/// `L = 71.5/cos(t)` that slides with p:
///
/// ```text
/// s in [axial_at_z(-55) + k p, axial_at_z(16.5) + k p],    k = tan(t)
/// ```
///
/// The clipped box is a prism: its cross section in x at height z runs from -99 to
/// -12.07395 + k (z - 0.84551), so
///
/// ```text
/// V_prism = 105.5 * integral(99 - 12.07395 + k (z - 0.84551) dz, -55 .. 16.5)
/// ```
///
/// The notch is the tool's quarter disc p <= 0, q >= 0 of radius 8 times the length in
/// s that both the box and the tool keep. With the caps `past` mm clear, the box's
/// bounds bind for every p and that length is L, giving `16 pi L`. With the cap centres
/// on the faces (`past` 0) the tool's own bottom cap is the lower bound instead, so the
/// length is `L + k p` and the notch leaves standing the ungula the tilted cap spares:
///
/// ```text
/// integral(p sqrt(64 - p^2) dp, -8 .. 0) = -512/3
/// ```
///
/// Past `8 k` the whole cap is clear of the face and nothing is spared, so the two
/// forms meet; 2 mm, the issue's `v13`, is well past that.
fn expected_volume(past: Past) -> f64 {
    let (sin_t, cos_t) = axis_sin_cos();
    let k = sin_t / cos_t;
    let top = TOP_Z - SKETCH_O.z;
    let bot = BOT_Z - SKETCH_O.z;
    let prism = BOX_SIZE.1 * (BOX_SIZE.2 * (99.0 + SKETCH_O.x) + k * (top * top - bot * bot) / 2.0);
    let spared = if past.0 >= R * k {
        0.0
    } else if past.0 == 0.0 {
        512.0 / 3.0 * k
    } else {
        // Only the two offsets the issue measures are derived here.
        panic!("no closed form for a cap {} mm clear of the face", past.0);
    };
    prism - 16.0 * PI * axial_height() + spared
}

fn the_box(k: &mut Kernel) -> Brep {
    api::create_box(k, BOX_LO, BOX_SIZE.0, BOX_SIZE.1, BOX_SIZE.2).unwrap()
}

/// The half space that leaves the slanted face: the issue's 2500 cube, placed so its
/// own face plane holds the axis exactly rather than to a rounded rotation.
fn the_half_space(k: &mut Kernel, mirror: bool) -> Brep {
    let half = HALF_SPACE / 2.0;
    let mut b = api::create_box(
        k,
        Point3::new(0.0, -half, -half),
        HALF_SPACE,
        HALF_SPACE,
        HALF_SPACE,
    )
    .unwrap();
    // Local +x onto the slanted face's outward normal, so the cube's local x = 0 face
    // is that face and the cube fills the side the cut takes away.
    let n = slant_normal(mirror);
    let pl = Axis2Placement::new(axis_point(mirror), n, Vec3::new(0.0, 1.0, 0.0));
    solidcore::topology::brep::p5::transform(k, &mut b, &pl, None, false).unwrap();
    b
}

/// The columns of the issue's rotation, from the axis and angle its `solid.move`
/// prints. `Axis2Placement` makes its frame canonical, so the 5e-13 by which that
/// rounded axis misses unit length is not what this measures.
fn rot_cols() -> [Vec3; 3] {
    let n =
        (ROT_AXIS[0] * ROT_AXIS[0] + ROT_AXIS[1] * ROT_AXIS[1] + ROT_AXIS[2] * ROT_AXIS[2]).sqrt();
    let u = [ROT_AXIS[0] / n, ROT_AXIS[1] / n, ROT_AXIS[2] / n];
    let (s, c) = (
        det::sin(ROT_DEG.to_radians()),
        det::cos(ROT_DEG.to_radians()),
    );
    let m = |i: usize, j: usize| {
        let kr = [[0.0, -u[2], u[1]], [u[2], 0.0, -u[0]], [-u[1], u[0], 0.0]];
        let kk: f64 = (0..3).map(|t| kr[i][t] * kr[t][j]).sum();
        (if i == j { 1.0 } else { 0.0 }) + s * kr[i][j] + (1.0 - c) * kk
    };
    [
        Vec3::new(m(0, 0), m(1, 0), m(2, 0)),
        Vec3::new(m(0, 1), m(1, 1), m(2, 1)),
        Vec3::new(m(0, 2), m(1, 2), m(2, 2)),
    ]
}

/// The half space the way the issue's repro builds it: the 2500 cube turned by that
/// rotation and moved, so its face plane misses the axis by 1.5e-06 mm and 4.5e-07 rad.
fn the_repros_half_space(k: &mut Kernel) -> Brep {
    let half = HALF_SPACE / 2.0;
    let mut b = api::create_box(
        k,
        Point3::new(-half, -half, -half),
        HALF_SPACE,
        HALF_SPACE,
        HALF_SPACE,
    )
    .unwrap();
    let cols = rot_cols();
    let pl = Axis2Placement::new(Point3::new(MOVE[0], MOVE[1], MOVE[2]), cols[0], cols[1]);
    solidcore::topology::brep::p5::transform(k, &mut b, &pl, None, false).unwrap();
    b
}

/// The notch tool: radius 8 about the axis, its seam turned as the issue turns it, its
/// cap centres `past.0` mm clear of the box's two face planes along the axis.
fn the_tool(k: &mut Kernel, tool: Tool, past: Past, mirror: bool) -> Brep {
    let ax = axis(mirror);
    let sm = seam(mirror);
    let hi = axial_at_z(TOP_Z) + past.0;
    let lo = axial_at_z(BOT_Z) - past.0;
    let h = hi - lo;
    let origin = axis_point(mirror);
    let top = origin + ax * hi;
    match tool {
        Tool::Primitive => {
            // Local: the top cap centre at the origin, the body from z = -h to 0, seam
            // along local +x. The placement maps that origin onto the cap centre
            // exactly, so the design's degeneracy is exact and not a rounded rotation.
            let mut b = api::create_cylinder(k, Point3::new(0.0, 0.0, -h), R, h).unwrap();
            let pl = Axis2Placement::new(top, sm, ax.cross(sm));
            solidcore::topology::brep::p5::transform(k, &mut b, &pl, None, false).unwrap();
            b
        }
        Tool::Revolve => {
            // The issue's sketch: x along the seam, y along the axis, the profile the
            // rectangle R wide from the axis, revolved a full turn about the axis.
            let at = |sx: f64, sy: f64| origin + sm * sx + ax * sy;
            let cs = [
                Curve::from(create_line_segment(at(0.0, lo), at(R, lo)).unwrap()),
                Curve::from(create_line_segment(at(R, lo), at(R, hi)).unwrap()),
                Curve::from(create_line_segment(at(R, hi), at(0.0, hi)).unwrap()),
                Curve::from(create_line_segment(at(0.0, hi), at(0.0, lo)).unwrap()),
            ];
            let refs: Vec<Option<&Curve>> = cs.iter().map(Some).collect();
            create_rotational_sweep(k, &refs, origin, ax, 360.0, false).unwrap()
        }
    }
}

/// Checks a cut result and returns its volume and face count.
fn graded(k: &mut Kernel, brep: &mut Brep, what: &str) -> (f64, usize) {
    solidcore::topology::integrity::check(brep).unwrap();
    assert!(
        solidcore::topology::brep::p2::is_manifold_solid(brep).unwrap(),
        "{what}: the result is not a closed manifold solid"
    );
    // Level2 runs face test 36, the one SolidCraft reports refusing this cut.
    let check = check_brep(k, brep, CheckLevel::Level2).unwrap();
    assert!(
        check.is_valid(),
        "{what}: Level2 check: {:?}",
        check.reports
    );
    let faces = solidcore::topology::brep::p1::faces(brep, None)
        .unwrap()
        .len();
    let store = AttributeStore::new();
    let key_of = |_| ObjectKey(0);
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &key_of,
    };
    let v = brep_volume(k, brep, 1e-7, &attrs).unwrap();
    (v, faces)
}

/// Clips the box by the half space, cuts the notch out of it and grades the result
/// against the closed form.
fn notch(tool: Tool, past: Past, mirror: bool, fixes: UpstreamFixes) -> (f64, usize) {
    let mut k = Kernel::default();
    k.fixes.clone_from(&fixes);
    let what = format!("{tool:?} past {} mirror {mirror}", past.0);
    let a = the_box(&mut k);
    let hs = the_half_space(&mut k, mirror);
    let clipped = boolean_difference(&mut k, a, hs)
        .unwrap_or_else(|e| panic!("{what}: the half space cut was refused: {e}"));
    let b = the_tool(&mut k, tool, past, mirror);
    let mut brep = boolean_difference(&mut k, clipped, b)
        .unwrap_or_else(|e| panic!("{what}: the notch cut was refused: {e}"));
    let (v, faces) = graded(&mut k, &mut brep, &what);
    let want = expected_volume(past);
    let rel = (v - want).abs() / want.abs();
    // Printed so a run reports what it measured, not only that it passed.
    println!(
        "past {:<5} mirror {mirror:<5} {tool:<12} faces {faces}  volume {v:.6}  \
         closed form {want:.6}  rel {rel:.1e}",
        past.0,
        tool = format!("{tool:?}")
    );
    assert!(
        rel <= VOLUME_REL_TOL,
        "{what}: volume {v} vs the closed form {want} (rel {rel:.2e})"
    );
    (v, faces)
}

/// The design of the issue (`v5`): both cap centres exactly on the box's face planes,
/// and the seam on the line where the cylinder meets the slanted face on the material
/// side. One closed solid of 641498.856 mm3, not a refusal, however the tool is built
/// and whichever upstream fixes are on (SolidCraft runs all of them).
#[test]
fn the_design_notch_leaves_one_closed_solid() {
    let want = expected_volume(Past(0.0));
    assert!(
        (want - 641_498.856_368_302_7).abs() < 1e-7,
        "the closed form of the design is the corpus entry's value, got {want}"
    );
    let (s, c) = axis_sin_cos();
    let top = axis_point(false) + axis(false) * axial_at_z(TOP_Z);
    let bot = axis_point(false) + axis(false) * axial_at_z(BOT_Z);
    assert_eq!(top.z, TOP_Z, "the top degeneracy must be exact");
    assert_eq!(bot.z, BOT_Z, "the bottom degeneracy must be exact");
    assert!(
        axis(false).dot(slant_normal(false)).abs() < 1e-16,
        "the slanted face holds the axis"
    );
    assert!((s * s + c * c - 1.0).abs() < 1e-15);
    for tool in [Tool::Primitive, Tool::Revolve] {
        for fixes in [UpstreamFixes::default(), UpstreamFixes::all()] {
            let (_, faces) = notch(tool, Past(0.0), false, fixes);
            assert_eq!(
                faces, 8,
                "{tool:?}: the prism's 6 faces, the notch wall and the cap face the \
                 tilted bottom cap plane leaves standing"
            );
        }
    }
}

/// The issue's `v13`, the tool 2 mm past both faces: the caps are clear of the box
/// altogether, so no cap plane cuts and the notch is a plain quarter cylinder through
/// the slab. The seam degeneracy is untouched, and this is the variant the issue
/// reports refused with `SmFace::Test #36` on both kernels.
#[test]
fn the_notch_two_mm_past_both_faces_leaves_one_closed_solid() {
    let (sin_t, cos_t) = axis_sin_cos();
    assert!(
        2.0 > R * sin_t / cos_t,
        "2 mm is past the offset at which the cap clears the face"
    );
    for tool in [Tool::Primitive, Tool::Revolve] {
        let (_, faces) = notch(tool, Past(2.0), false, UpstreamFixes::all());
        assert_eq!(faces, 7, "{tool:?}: the prism's 6 faces and the notch wall");
    }
    // Clear caps cut nothing, so they leave strictly less behind than the design's
    // spared ungula.
    assert!(expected_volume(Past(2.0)) < expected_volume(Past(0.0)));
}

/// The mirror image about x = 0 (`r1_pos`), which the issue reports passing on both
/// kernels: the same geometry, the same volume, and the seam turned onto the line where
/// the cylinder meets the slanted face on the empty side.
#[test]
fn the_mirrored_notch_leaves_the_same_solid() {
    for tool in [Tool::Primitive, Tool::Revolve] {
        let (v, faces) = notch(tool, Past(0.0), true, UpstreamFixes::all());
        assert_eq!(faces, 8, "{tool:?}: as many faces as the design");
        let (v0, _) = notch(tool, Past(0.0), false, UpstreamFixes::all());
        let rel = (v - v0).abs() / v0;
        assert!(
            rel <= VOLUME_REL_TOL,
            "{tool:?}: the mirror's volume {v} against the design's {v0} (rel {rel:.2e})"
        );
    }
    // The seam lies on the slanted face a radius from the axis, on the material side
    // unmirrored and on the empty side mirrored.
    for mirror in [false, true] {
        let on_face = axis_point(mirror) + seam(mirror) * R;
        let n = slant_normal(mirror);
        assert!(
            n.dot(on_face - axis_point(mirror)).abs() < 1e-15,
            "the seam line lies in the slanted face"
        );
        assert_eq!(
            on_face.y > BOX_LO.y,
            !mirror,
            "the seam is on the material side only unmirrored"
        );
    }
}

/// The issue's own construction of the half space (#13802, #16349).
///
/// The issue builds it by turning a 2500 cube about the axis
/// [-0.590342071131, 0.590342071131, -0.550447525296] by 122.33904750051076 degrees and
/// moving it, numbers written out to twelve digits. The plane that comes out misses the
/// notch's axis: its normal is tilted 4.4728e-07 rad from the exact one, and along the
/// seam the gap runs from -2.3540e-05 mm at the lower cap through +1.4954e-06 mm at the
/// sketch origin to +8.5134e-06 mm at the upper cap.
///
/// Before #13802 / #16349, this produced a sliver triangle of ~6.2e-4 mm2 whose two long
/// edges coincided within tolerance over ~85% of their length (9 faces for `v5`, 8 for
/// `v13`, 11 for `v14`). With pre-merge grazing-seam relocation, every variant (`v5`,
/// `v13`, `v14`) for both `Tool::Primitive` and `Tool::Revolve` — including when operands
/// carry edge/face provenance attributes as SolidCraft's `boolean_tagged` attaches —
/// yields one clean closed manifold solid, Level-2 valid, with no sliver face and the
/// closed-form volume of the rounded-plane prism (`V_prism_rounded - V_prism_exact =
/// +0.056814216 mm3`) less the notch:
/// - `v5` (`Past(0.0)`): 8 faces, `641498.913183 mm3`
/// - `v13` (`Past(2.0)`): 7 faces, `641486.961724 mm3`
/// - `v14` (`Past(-0.5)`): 10 faces, `641537.277841 mm3`
#[test]
fn the_repros_rounded_slant_plane_leaves_one_clean_solid() {
    use solidcore::error::EntityRef;
    use solidcore::geom::attribute::{ids, Attribute, Behavior};
    use solidcore::topology::brep::p1 as bp1;

    // Rounded-plane prism adds +0.056814216 mm3 to the exact prism volume; v14's notch
    // integrates sqrt(64 - p^2) * (min(L + k*p, L - 0.5) - max(k*p, 0.5)) over p in [-8, 0].
    let cases = [
        ("v5", Past(0.0), 8_usize, 641_498.913_183_f64),
        ("v13", Past(2.0), 7_usize, 641_486.961_724_f64),
        ("v14", Past(-0.5), 10_usize, 641_537.277_841_f64),
    ];
    for (label, past, want_faces, want_vol) in cases {
        for tool in [Tool::Primitive, Tool::Revolve] {
            for tagged in [false, true] {
                let what = format!("repro {label} {tool:?} tagged={tagged}");
                let mut k = Kernel::default();
                k.fixes = UpstreamFixes::all();
                let a = the_box(&mut k);
                let hs = the_repros_half_space(&mut k);
                let mut clipped = boolean_difference(&mut k, a, hs).expect("the half space cut");
                let mut b = the_tool(&mut k, tool, past, false);
                if tagged {
                    for (op_idx, body) in [&mut clipped, &mut b].into_iter().enumerate() {
                        for (i, &f) in body.face_list().to_vec().iter().enumerate() {
                            let attr = Attribute::long(
                                ids::USER_1 + 7,
                                (op_idx as i64) * 1000 + (i as i64),
                                Behavior::Copy,
                            );
                            body.add_attribute(EntityRef::Face(f), attr).unwrap();
                        }
                        for (i, &e) in body.edge_list().to_vec().iter().enumerate() {
                            let attr = Attribute::long(
                                ids::USER_1 + 7,
                                (op_idx as i64) * 1000 + 500 + (i as i64),
                                Behavior::Copy,
                            );
                            body.add_attribute(EntityRef::Edge(e), attr).unwrap();
                        }
                    }
                }
                let mut brep = boolean_difference(&mut k, clipped, b)
                    .unwrap_or_else(|e| panic!("{what}: notch cut refused: {e}"));
                let (v, faces) = graded(&mut k, &mut brep, &what);
                assert_eq!(faces, want_faces, "{what}: face count");
                let rel = (v - want_vol).abs() / want_vol.abs();
                assert!(
                    rel <= VOLUME_REL_TOL,
                    "{what}: volume {v} vs {want_vol} (rel {rel:.2e})"
                );
                // No sliver face: every face area is well above 1 mm2.
                for f in bp1::faces(&brep, None).unwrap() {
                    let area =
                        solidcore::mass::integrator::properties::face_area(&k, &mut brep, f, 1e-7)
                            .unwrap();
                    assert!(
                        area > 1.0,
                        "{what}: unexpected small/sliver face {f:?} with area {area}"
                    );
                }
            }
        }
    }
}

/// Small offsets and tilts of the slanted plane near the cylinder's seam (#13802 band):
/// every perturbation in the near-seam band must leave the exact clean solid without a
/// sliver face or check failure.
#[test]
fn perturbed_slant_plane_near_seam_leaves_no_sliver() {
    use solidcore::topology::brep::p1 as bp1;

    // Near-seam perturbations: with caps clear of the box (`Past(2)`), every small offset
    // and tilt yields a pure 7-face quarter-cylinder notch; with caps on the faces
    // (`Past(0)`), perturbations small enough not to pull the top cap below `z = 16.5`
    // (within 1e-5 mm offset or 1e-6 rad tilt, covering the repro's 4.47e-7 rad) yield the
    // clean 8-face solid with no sliver.
    let perturbations = [
        ("offset +1e-6", 1e-6_f64, 0.0_f64, true),
        ("offset -1e-6", -1e-6, 0.0, true),
        ("offset +1e-5", 1e-5, 0.0, true),
        ("offset -1e-5", -1e-5, 0.0, true),
        ("offset +5e-5", 5e-5, 0.0, false),
        ("offset -5e-5", -5e-5, 0.0, false),
        ("tilt +1e-6", 0.0, 1e-6, true),
        ("tilt -1e-6", 0.0, -1e-6, true),
        ("tilt +1e-5", 0.0, 1e-5, false),
        ("tilt -1e-5", 0.0, -1e-5, false),
    ];
    let (s0, c0) = axis_sin_cos();
    let half = HALF_SPACE / 2.0;

    for (name, offset, dtheta, test_past_zero) in perturbations {
        let theta = det::atan2(s0, c0) + dtheta;
        let (st, ct) = (det::sin(theta), det::cos(theta));
        let n = Vec3::new(ct, 0.0, -st);
        let origin = axis_point(false) + n * offset;
        let pasts: &[(Past, usize)] = if test_past_zero {
            &[(Past(0.0), 8_usize), (Past(2.0), 7_usize)]
        } else {
            &[(Past(2.0), 7_usize)]
        };
        for &(past, want_faces) in pasts {
            let what = format!("{name} past {}", past.0);
            let mut k = Kernel::default();
            k.fixes = UpstreamFixes::all();
            let a = the_box(&mut k);
            let mut hs = api::create_box(
                &mut k,
                Point3::new(0.0, -half, -half),
                HALF_SPACE,
                HALF_SPACE,
                HALF_SPACE,
            )
            .unwrap();
            let pl = Axis2Placement::new(origin, n, Vec3::new(0.0, 1.0, 0.0));
            solidcore::topology::brep::p5::transform(&mut k, &mut hs, &pl, None, false).unwrap();
            let clipped = boolean_difference(&mut k, a, hs)
                .unwrap_or_else(|e| panic!("{what}: half space refused: {e}"));
            let b = the_tool(&mut k, Tool::Primitive, past, false);
            let mut brep = boolean_difference(&mut k, clipped, b)
                .unwrap_or_else(|e| panic!("{what}: notch cut refused: {e}"));
            let (v, faces) = graded(&mut k, &mut brep, &what);
            assert_eq!(faces, want_faces, "{what}: face count");
            let want = expected_volume(past);
            let rel = (v - want).abs() / want.abs();
            assert!(rel <= 1e-5, "{what}: volume {v} vs {want} (rel {rel:.2e})");
            for f in bp1::faces(&brep, None).unwrap() {
                let area =
                    solidcore::mass::integrator::properties::face_area(&k, &mut brep, f, 1e-7)
                        .unwrap();
                assert!(
                    area > 1.0,
                    "{what}: unexpected sliver face {f:?} with area {area}"
                );
            }
        }
    }
}

/// Shallow transverse cut (plane normal 10 degrees off the cylinder normal at the seam) and
/// a short planar wall overlapping only part of a long cylinder's seam: both must relocate
/// the grazing seam cleanly and produce exact, sliver-free solids.
#[test]
fn shallow_transverse_and_short_wall_grazing_seams_build_cleanly() {
    use solidcore::topology::brep::p1 as bp1;

    // 1. Vertical cylinder of radius 8, height 20, seam along (+8, 0, z), cut by a half-space
    //    whose vertical plane has normal 10 degrees off +x and passes 5e-5 mm inside the seam
    //    at (8 - 5e-5 / cos(10 deg), 0, z). The plane cuts off a circular segment of central
    //    half-angle alpha = acos(d / R) where d = 8 * cos(10 deg) - 5e-5.
    {
        let mut k = Kernel::default();
        k.fixes = UpstreamFixes::all();
        let r = 8.0_f64;
        let h = 20.0_f64;
        let ang = 10.0_f64.to_radians();
        let (sa, ca) = (det::sin(ang), det::cos(ang));
        let n = Vec3::new(ca, sa, 0.0);
        let d = r * ca - 5e-5;
        let p_on = Point3::new(n.x * d, n.y * d, 0.0);
        let cyl = api::create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r, h).unwrap();
        let mut cutter =
            api::create_box(&mut k, Point3::new(0.0, -50.0, -5.0), 50.0, 100.0, 30.0).unwrap();
        let pl = Axis2Placement::new(p_on, n, Vec3::new(-sa, ca, 0.0));
        solidcore::topology::brep::p5::transform(&mut k, &mut cutter, &pl, None, false).unwrap();
        let mut out = boolean_difference(&mut k, cyl, cutter).unwrap();
        let (v, faces) = graded(&mut k, &mut out, "shallow 10-deg transverse cut");
        // Two caps, flat cut face, and the cylindrical wall (1 face if seam was removed, or
        // 2 large wall faces if the seam was relocated onto the surviving side away from the
        // cut — never a 5e-5 mm sliver).
        assert!(
            (4..=5).contains(&faces),
            "shallow cut unexpected face count: {faces}"
        );
        let alpha = det::acos(d / r);
        let seg_area = r * r * (alpha - det::sin(alpha) * det::cos(alpha));
        let want = (PI * r * r - seg_area) * h;
        let rel = (v - want).abs() / want;
        assert!(
            rel <= VOLUME_REL_TOL,
            "shallow cut volume {v} vs {want} (rel {rel:.2e})"
        );
        for f in bp1::faces(&out, None).unwrap() {
            let area =
                solidcore::mass::integrator::properties::face_area(&k, &mut out, f, 1e-7).unwrap();
            assert!(
                area > 1.0,
                "shallow cut unexpected sliver face {f:?} area {area}"
            );
        }
    }

    // 2. Long vertical cylinder (r = 8, z = 0..100, seam at (8, 0, z)) cut by a short box
    //    spanning z = 10..20 whose y = 5e-5 wall grazes the seam over z = 10..20 only.
    {
        let mut k = Kernel::default();
        k.fixes = UpstreamFixes::all();
        let r = 8.0_f64;
        let h = 100.0_f64;
        let y_wall = 5e-5_f64;
        let cyl = api::create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r, h).unwrap();
        let notch =
            api::create_box(&mut k, Point3::new(0.0, y_wall, 10.0), 20.0, 20.0, 10.0).unwrap();
        let mut out = boolean_difference(&mut k, cyl, notch).unwrap();
        let (v, faces) = graded(&mut k, &mut out, "short wall z=10..20 grazing long seam");
        // Cut removes quarter-circle (minus strip of width y_wall) over height 10:
        // area removed = int_{y_wall}^{r} sqrt(r^2 - y^2) dy
        let removed_area = 0.25 * PI * r * r
            - 0.5 * (y_wall * (r * r - y_wall * y_wall).sqrt() + r * r * det::asin(y_wall / r));
        let want = PI * r * r * h - 10.0 * removed_area;
        let rel = (v - want).abs() / want;
        assert!(
            rel <= VOLUME_REL_TOL,
            "short wall volume {v} vs {want} (rel {rel:.2e})"
        );
        assert!(faces <= 8, "short wall unexpected extra faces: {faces}");
        for f in bp1::faces(&out, None).unwrap() {
            let area =
                solidcore::mass::integrator::properties::face_area(&k, &mut out, f, 1e-7).unwrap();
            assert!(
                area > 1.0,
                "short wall unexpected sliver face {f:?} area {area}"
            );
        }
    }

    // 3. Parallel-normal plane sunk deeper than contact tolerance (`5e-5 > tol = 1e-6`) into
    //    a unit cylinder at its seam (`x = 1`, cutting plane `x = 0.99995`): not tangent, so
    //    the seam must relocate and the cut must produce the exact segment-removed solid.
    {
        let zone = 1e-6;
        let mut k = Kernel::new(&solidcore::KernelOptions {
            tolerances: solidcore::Tolerances {
                zone_tol_3d: zone,
                xsect_tol_3d: 2.0 * zone,
                approx_tol_3d: zone / 2.0,
                ..solidcore::Tolerances::default()
            },
            ..solidcore::KernelOptions::default()
        });
        k.fixes = UpstreamFixes::all();
        let r = 1.0_f64;
        let h = 4.0_f64;
        let d = 0.99995_f64;
        let cyl = api::create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r, h).unwrap();
        let cutter = api::create_box(&mut k, Point3::new(d, -2.0, -1.0), 2.0, 4.0, 6.0).unwrap();
        let mut out = boolean_difference(&mut k, cyl, cutter).unwrap();
        let (v, faces) = graded(&mut k, &mut out, "parallel-normal plane sunk 5e-5 past tol");
        assert!(
            (4..=5).contains(&faces),
            "parallel-normal sunk cut unexpected face count: {faces}"
        );
        let alpha = det::acos(d / r);
        let seg_area = r * r * (alpha - det::sin(alpha) * det::cos(alpha));
        let want = (PI * r * r - seg_area) * h;
        let rel = (v - want).abs() / want;
        assert!(
            rel <= VOLUME_REL_TOL,
            "parallel-normal sunk cut volume {v} vs {want} (rel {rel:.2e})"
        );
    }
}
