//! Split Face and Split Body against closed forms (moved from SolidCraft's split tests): face,
//! edge and vertex counts, volumes and areas, how many faces each chosen face became; and the
//! corpus's cases (`crates/solidcore/tests/kernel_cases/`) against the values SolidCraft's rig
//! measured.
// The closed forms use pi and square roots; the tests compute them, not ops.
#![allow(
    clippy::disallowed_methods,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::make_box;
use crate::test_corpus::{area, entry, kernel_order, operand, rel, rig, rig_fixes, valid};
use solidcore::math::det;
use solidcore_record::brep::Frame;

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// The 10 mm cube [0, 10]^3 and its order (the kernel's own lists).
fn cube() -> (Body, Order) {
    let b = make_box([0.0; 3], [10.0; 3]).unwrap();
    let o = kernel_order(&b);
    (b, o)
}

fn plane(origin: [f64; 3], u_axis: [f64; 3], v_axis: [f64; 3], u: [f64; 2], v: [f64; 2]) -> Tool {
    Tool {
        surface: RecordSurface::Plane {
            origin,
            u_axis,
            v_axis,
        },
        domain: [u, v],
    }
}

/// The plane x = `at` over u (along y) and v (along z) in `[-1, 11]`: it reaches over the cube.
fn plane_x(at: f64) -> Tool {
    plane([at, 0.0, 0.0], Y, Z, [-1.0, 11.0], [-1.0, 11.0])
}

fn cylinder(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    radius: f64,
    angle_deg: [f64; 2],
    height: [f64; 2],
) -> Tool {
    Tool {
        surface: RecordSurface::Cylinder {
            frame: Frame {
                origin,
                x_axis,
                y_axis,
            },
            radius,
        },
        domain: [angle_deg.map(f64::to_radians), height],
    }
}

/// The cylinder of radius 3 about the vertical line through (5, 5), from z = -1 to 11.
fn cylinder_3() -> Tool {
    cylinder([5.0, 5.0, 0.0], X, Y, 3.0, [0.0, 360.0], [-1.0, 11.0])
}

/// The corpus's tool (SolidCraft's spec of it, angles in degrees) as a record tool: a plane's
/// axes are unit in every case, so its parameters are the record's.
fn corpus_tool(t: &serde_json::Value) -> Tool {
    let v3 = |v: &serde_json::Value| -> [f64; 3] { [0, 1, 2].map(|i| v[i].as_f64().unwrap()) };
    let v2 = |v: &serde_json::Value| -> [f64; 2] { [0, 1].map(|i| v[i].as_f64().unwrap()) };
    if let Some(p) = t.get("plane") {
        let (x, y) = (v3(&p["xaxis"]), v3(&p["yaxis"]));
        for a in [x, y] {
            assert!(
                (det::hypot(det::hypot(a[0], a[1]), a[2]) - 1.0).abs() < 1e-15,
                "{a:?}"
            );
        }
        return plane(v3(&p["origin"]), x, y, v2(&p["u"]), v2(&p["v"]));
    }
    let c = &t["cylinder"];
    cylinder(
        v3(&c["origin"]),
        v3(&c["xaxis"]),
        v3(&c["yaxis"]),
        c["radius"].as_f64().unwrap(),
        v2(&c["angle_deg"]),
        v2(&c["height"]),
    )
}

fn volume(b: &Body) -> f64 {
    b.volume(1e-8).unwrap()
}

#[test]
fn faces_by_a_plane() {
    let (b, o) = cube();
    let all: Vec<usize> = (0..6).collect();
    // four faces cross x = 5, each cut in two; the four edges along x are cut at it
    let (r, made) = split_faces(&b, &o, &all, &[plane_x(5.0)]).unwrap().unwrap();
    valid("plane", &r);
    assert!(rel(volume(&r), 1000.0) < 1e-9);
    assert_eq!(r.counts().unwrap(), [10, 20, 12]);
    assert_eq!(made.iter().sum::<usize>(), 4);
}

#[test]
fn faces_by_a_cylinder() {
    let (b, o) = cube();
    let all: Vec<usize> = (0..6).collect();
    // the cylinder meets the top and the bottom in a circle each: a disc and a holed face
    let (r, made) = split_faces(&b, &o, &all, &[cylinder_3()]).unwrap().unwrap();
    valid("cylinder", &r);
    assert!(rel(volume(&r), 1000.0) < 1e-9);
    assert_eq!(r.counts().unwrap(), [8, 14, 10]);
    assert_eq!(made.iter().sum::<usize>(), 2);
}

#[test]
fn faces_by_two_planes_in_turn() {
    let (b, o) = cube();
    let all: Vec<usize> = (0..6).collect();
    let (r, made) = split_faces(&b, &o, &all, &[plane_x(3.0), plane_x(7.0)])
        .unwrap()
        .unwrap();
    valid("two planes", &r);
    assert!(rel(volume(&r), 1000.0) < 1e-9);
    assert_eq!(r.counts().unwrap(), [14, 28, 16]);
    assert_eq!(made.iter().sum::<usize>(), 8);
}

#[test]
fn faces_missed_by_the_tool() {
    let (b, o) = cube();
    let all: Vec<usize> = (0..6).collect();
    assert!(split_faces(&b, &o, &all, &[plane_x(20.0)])
        .unwrap()
        .is_none());
}

#[test]
fn body_by_a_plane() {
    let (b, _) = cube();
    let (back, front) = split_body(&b, &plane_x(3.0)).unwrap().unwrap();
    valid("back", &back);
    valid("front", &front);
    // the plane's normal is +x: behind it x < 3
    assert!(rel(volume(&back), 300.0) < 1e-9 && rel(volume(&front), 700.0) < 1e-9);
    assert_eq!(back.counts().unwrap(), [6, 12, 8]);
    assert_eq!(front.counts().unwrap(), [6, 12, 8]);
}

/// A tool that misses leaves both parts the whole body.
#[test]
fn body_missed_by_the_tool() {
    let (b, _) = cube();
    let (back, front) = split_body(&b, &plane_x(20.0)).unwrap().unwrap();
    assert!(rel(volume(&back), 1000.0) < 1e-9 && rel(volume(&front), 1000.0) < 1e-9);
}

/// tangency-labs/solidcraft#40732: a cavity the tool passes by stays in the part whose material
/// is round it, and the other part has no trace of it. The cube has a ball of radius 1 in its
/// middle, inside the tool, and a box of 1 x 1 x 2 in a corner, outside it.
#[test]
fn body_with_cavities_the_tool_passes_by() {
    use crate::boolean::{boolean, BooleanOp};
    let (b, _) = cube();
    let ball = crate::make_sphere([5.0; 3], 1.0).unwrap();
    let hollow = boolean(b, ball, BooleanOp::Subtract).unwrap().unwrap();
    let corner = make_box([1.0, 1.0, 4.0], [1.0, 1.0, 2.0]).unwrap();
    let hollow = boolean(hollow, corner, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let before = hollow.counts().unwrap();
    let pi = std::f64::consts::PI;
    let (core, ball) = (90.0 * pi, 4.0 / 3.0 * pi);
    let (back, front) = split_body(&hollow, &cylinder_3()).unwrap().unwrap();
    valid("back", &back);
    valid("front", &front);
    assert!(rel(volume(&back), core - ball) < 1e-9, "{}", volume(&back));
    assert!(
        rel(volume(&front), 1000.0 - core - 2.0) < 1e-9,
        "{}",
        volume(&front)
    );
    // the core's side and two ends with the ball's face; the cube's six faces, the hole's side
    // and the box's six
    assert_eq!(back.counts().unwrap()[0], 4);
    assert_eq!(front.counts().unwrap()[0], 13);
    // the body itself is as it was
    assert_eq!(hollow.counts().unwrap(), before);
}

#[test]
fn bad_asks_are_refused() {
    let (b, o) = cube();
    let p = plane_x(5.0);
    let one = std::slice::from_ref(&p);
    assert_eq!(
        split_faces(&b, &o, &[], one).err(),
        Some(Error::Argument),
        "no face"
    );
    assert_eq!(
        split_faces(&b, &o, &[0], &[]).err(),
        Some(Error::Argument),
        "no tool"
    );
    assert_eq!(
        split_faces(&b, &o, &[0, 0], one).err(),
        Some(Error::Argument),
        "a face twice"
    );
    assert_eq!(
        split_faces(&b, &o, &[6], one).err(),
        Some(Error::Argument),
        "no face 6"
    );
    assert_eq!(
        split_faces(&b, &o, &[usize::MAX], one).err(),
        Some(Error::Argument)
    );
    let many = vec![p.clone(); MAX_TOOLS + 1];
    assert_eq!(
        split_faces(&b, &o, &[0], &many).err(),
        Some(Error::Argument),
        "too many tools"
    );
    let faces: Vec<usize> = (0..=MAX_FACES).collect();
    assert_eq!(
        split_faces(&b, &o, &faces, one).err(),
        Some(Error::Argument),
        "too many faces"
    );
    // a tool the kernel refuses: a box not increasing, axes parallel
    let flat = plane([5.0, 0.0, 0.0], Y, Z, [1.0, 1.0], [0.0, 1.0]);
    let refused = split_body(&b, &flat).err();
    assert!(
        matches!(refused, Some(Error::Refused { reason, .. }) if !reason.is_empty()),
        "{refused:?}"
    );
    let parallel = plane([5.0, 0.0, 0.0], Y, Y, [0.0, 1.0], [0.0, 1.0]);
    let refused = split_faces(&b, &o, &[0], &[parallel]).err();
    assert!(
        matches!(refused, Some(Error::Refused { reason, .. }) if !reason.is_empty()),
        "{refused:?}"
    );
    // axes not square: read as the plane's bilinear spline (solidcore-kernel from_parameters),
    // a unit parallelogram at x = 5, y and y + z in [0, 1], which ends inside the face it meets
    let skew = plane([5.0, 0.0, 0.0], Y, [0.0, 1.0, 1.0], [0.0, 1.0], [0.0, 1.0]);
    assert_eq!(
        split_faces(&b, &o, &[0], &[skew]).err(),
        Some(Error::ToolStopsShort),
        "a skew tool that stops short"
    );
}

#[test]
fn a_contact_search_refuses_a_plane_that_is_none() {
    let (b, _) = cube();
    for (origin, normal) in [
        ([f64::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0]),
        ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
    ] {
        let refused = touch_on_plane(&b, origin, normal).err();
        assert!(
            matches!(refused, Some(Error::Refused { reason, .. }) if !reason.is_empty()),
            "{origin:?} {normal:?}: {refused:?}"
        );
    }
    // a box touches itself nowhere
    assert_eq!(
        touch_on_plane(&b, [5.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        Ok(None)
    );
}

/// A sheet is no solid to split in two.
#[test]
fn a_sheet_is_not_split_into_two_bodies() {
    let (sheet, _) = lid(false);
    assert_eq!(
        split_body(&sheet, &plane_x(5.0)).err(),
        Some(Error::NotSolid)
    );
}

/// A tool that enters the body and stops inside it leaves no closed solid on both sides, so it
/// is refused (`None`), and the body is as it was.
#[test]
fn body_by_a_tool_ending_inside_is_refused() {
    let (b, _) = cube();
    // the plane x = 5 over y in [-1, 11] and z in [-1, 5]: it enters through three faces and
    // ends at z = 5, inside the cube
    let ends_inside = plane([5.0, 0.0, 0.0], Y, Z, [-1.0, 11.0], [-1.0, 5.0]);
    assert!(split_body(&b, &ends_inside).unwrap().is_none());
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    assert!(rel(volume(&b), 1000.0) < 1e-12);
}

/// A closed B-spline tube, radius 3 about the vertical through (5, 5) (its circle nine
/// rational points, weights 1 and √½), from z = −2 to 12, as a face tool against the cube: its
/// ends are outside the cube, and the only sides of its box that meet the cube's inside are
/// u = 0 and u = 1, its seam, the line through (8, 5), where the surface closes on itself.
/// Nothing is there to continue, so the tool is as it is, not continued past no side (which
/// the adapter would refuse for a round as not continued past its own edges).
#[test]
fn a_tube_meeting_the_body_only_along_its_seam_is_as_it_is() {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let ring = [
        (3.0, 0.0, 1.0),
        (3.0, 3.0, h),
        (0.0, 3.0, 1.0),
        (-3.0, 3.0, h),
        (-3.0, 0.0, 1.0),
        (-3.0, -3.0, h),
        (0.0, -3.0, 1.0),
        (3.0, -3.0, h),
        (3.0, 0.0, 1.0),
    ];
    // column i of the net is the ring's point i, at z = -2 and 12, weighted
    let homogeneous = ring
        .iter()
        .map(|&(x, y, w)| {
            [-2.0, 12.0]
                .iter()
                .map(|&z| [(5.0 + x) * w, (5.0 + y) * w, z * w, w])
                .collect()
        })
        .collect();
    let tube = Tool {
        surface: RecordSurface::RationalSpline {
            u_knots: vec![
                0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
            ],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous,
        },
        domain: [[0.0, 1.0], [0.0, 1.0]],
    };
    let (b, o) = cube();
    assert_eq!(
        face_tool(&tube, &b, &o, &[], true, None).unwrap(),
        Reached::AsItIs
    );
}

/// A tool that ends in a face of the body cuts it through all the same: the plane x = 3 with
/// one edge in the cube's bottom, its top, its side y = 0 or its side y = 10 and reaching over
/// the cube elsewhere, then with all four edges in those faces (the cube's own section). An
/// edge of the tool lying in a face is a lamina edge of the slicing sheet, with the face on
/// both sides of it.
#[test]
fn body_by_a_tool_ending_in_a_face() {
    let (b, _) = cube();
    for (u, v) in [
        ([-1.0, 11.0], [0.0, 11.0]),
        ([-1.0, 11.0], [-1.0, 10.0]),
        ([0.0, 11.0], [-1.0, 11.0]),
        ([-1.0, 10.0], [-1.0, 11.0]),
        ([0.0, 10.0], [0.0, 10.0]),
    ] {
        let tool = plane([3.0, 0.0, 0.0], Y, Z, u, v);
        let (back, front) = split_body(&b, &tool)
            .unwrap()
            .unwrap_or_else(|| panic!("y in {u:?}, z in {v:?}: the tool cuts the cube through"));
        valid("back", &back);
        valid("front", &front);
        // the plane's normal is +x: behind it x < 3
        let (vb, vf) = (volume(&back), volume(&front));
        assert!(
            rel(vb, 300.0) < 1e-9 && rel(vf, 700.0) < 1e-9,
            "y in {u:?}, z in {v:?}: {vb} + {vf}"
        );
        assert_eq!(back.counts().unwrap(), [6, 12, 8]);
        assert_eq!(front.counts().unwrap(), [6, 12, 8]);
    }
}

/// A tool that ends on edges of the body: the plane through two opposite upright edges of the
/// 3 x 4 x 10 box, as wide as its diagonal (5). Each half is a prism on a 3-4-5 triangle, 60.
#[test]
fn body_by_a_tool_ending_on_edges() {
    let b = make_box([0.0; 3], [3.0, 4.0, 10.0]).unwrap();
    let diagonal = plane([0.0; 3], [0.6, 0.8, 0.0], Z, [0.0, 5.0], [-1.0, 11.0]);
    let (back, front) = split_body(&b, &diagonal)
        .unwrap()
        .expect("the diagonal cuts the box through");
    for part in [&back, &front] {
        valid("half", part);
        assert!(rel(volume(part), 60.0) < 1e-9, "{}", volume(part));
        assert_eq!(part.counts().unwrap(), [5, 9, 6]);
    }
}

/// A 40 mm cube with the upper 30 x 20 mm corner removed, cut from the inside edge
/// (x, z) = (10, 20). At the bottom exit x, the right piece is a trapezoid of widths
/// 30 and 40 - x, height 20, extruded 40. Reversing the sheet exchanges the pieces.
#[test]
fn body_by_a_sheet_starting_at_a_concave_edge() {
    use crate::boolean::{boolean, BooleanOp};
    use crate::sweep::{planar_faces, Curve};

    let block = make_box([0.0; 3], [40.0; 3]).unwrap();
    let notch = make_box([10.0, -5.0, 20.0], [35.0, 50.0, 25.0]).unwrap();
    let body = boolean(block, notch, BooleanOp::Subtract).unwrap().unwrap();
    for x in [20.0, 30.0, 10.0] {
        let right = (30.0 + 40.0 - x) / 2.0 * 20.0 * 40.0;
        for (y, other_y, front) in [(-5.0, 45.0, right), (45.0, -5.0, 40000.0 - right)] {
            let corners = [
                [10.0, y, 20.0],
                [x, y, 0.0],
                [x, other_y, 0.0],
                [10.0, other_y, 20.0],
            ];
            let edges = [0, 1, 2, 3].map(|i| Curve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            });
            let sheet = planar_faces(&edges).unwrap();
            let (a, b) = split_body_by_sheet(&body, &sheet, &sheet.own_order(), 0)
                .unwrap()
                .expect("the sheet crosses the block from the inside edge to the bottom");
            valid("back", &a);
            valid("front", &b);
            assert!(rel(volume(&a), 40000.0 - front) < 1e-9, "{}", volume(&a));
            assert!(rel(volume(&b), front) < 1e-9, "{}", volume(&b));
        }
    }
}

/// Join the two bottom rims of a stepped bore. The cut frees a frustum of height 30
/// and radii 16 and 7, less the bore of radius 7 running through it.
#[test]
fn body_by_a_sheet_between_concave_circular_edges() {
    use crate::boolean::{boolean, BooleanOp};
    use crate::sweep::{loft_sheet, Curve};
    use std::f64::consts::{PI, TAU};

    let mut body = make_box([-30.0, -30.0, 0.0], [60.0; 3]).unwrap();
    for (radius, z) in [(16.0, 40.0), (7.0, 10.0)] {
        let tool = crate::make_cylinder([0.0, 0.0, z], radius, 65.0 - z).unwrap();
        body = boolean(body, tool, BooleanOp::Subtract).unwrap().unwrap();
    }
    let ring = |radius, z| {
        vec![Curve::Arc {
            center: [0.0, 0.0, z],
            axis: Z,
            reference: X,
            radius,
            start: 0.0,
            end: TAU,
        }]
    };
    let (sheet, _) = loft_sheet(&[ring(16.0, 40.0), ring(7.0, 10.0)], 1).unwrap();
    let (a, b) = split_body_by_sheet(&body, &sheet, &sheet.own_order(), 0)
        .unwrap()
        .expect("the sheet joins both rims");
    valid("back", &a);
    valid("front", &b);
    let whole = 216000.0 - PI * (20.0 * 16.0 * 16.0 + 30.0 * 7.0 * 7.0);
    let annulus = PI * (10.0 * (16.0 * 16.0 + 16.0 * 7.0 + 7.0 * 7.0) - 30.0 * 7.0 * 7.0);
    let (va, vb) = (volume(&a), volume(&b));
    assert!(rel(va, annulus) < 1e-9);
    assert!(rel(vb, whole - annulus) < 1e-9);
}

/// A tool leaning 60 degrees on the cube's bottom and ending in it, at x = 3 leaning towards
/// +x and at x = 7 leaning towards -x. It leaves through the top 10/√3 further on, so the
/// cube's section on the side of the foot is a trapezium of area 30 + 50/√3.
#[test]
fn body_by_a_leaning_tool_ending_in_a_face() {
    let (b, _) = cube();
    let h = 3.0_f64.sqrt() / 2.0;
    let foot_side = 300.0 + 500.0 / 3.0_f64.sqrt();
    for (at, lean, behind) in [(3.0, 0.5, foot_side), (7.0, -0.5, 1000.0 - foot_side)] {
        let tool = plane([at, 0.0, 0.0], Y, [lean, 0.0, h], [-1.0, 11.0], [0.0, 12.0]);
        let (back, front) = split_body(&b, &tool)
            .unwrap()
            .unwrap_or_else(|| panic!("the tool from x = {at} cuts the cube through"));
        valid("back", &back);
        valid("front", &front);
        let (vb, vf) = (volume(&back), volume(&front));
        assert!(
            rel(vb, behind) < 1e-9 && rel(vf, 1000.0 - behind) < 1e-9,
            "from x = {at}: {vb} + {vf}"
        );
        assert_eq!(back.counts().unwrap(), [6, 12, 8]);
        assert_eq!(front.counts().unwrap(), [6, 12, 8]);
    }
}

/// A tool that ends in a curved face: a plane as wide as the chord it cuts in the cylinder of
/// radius 5 and height 10, ending in the wall on both sides. Through the axis each half is
/// 125 π; at x = 3 (the chord from y = -4 to 4) the segment in front is 10 (25 acos(3/5) - 12).
#[test]
fn body_by_a_tool_ending_in_a_curved_face() {
    let c = crate::make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
    let whole = 250.0 * std::f64::consts::PI;
    let segment = 10.0 * (25.0 * 0.6_f64.acos() - 12.0);
    for (at, half_width, in_front) in [(0.0, 5.0, whole / 2.0), (3.0, 4.0, segment)] {
        let tool = plane(
            [at, 0.0, 0.0],
            Y,
            Z,
            [-half_width, half_width],
            [-1.0, 11.0],
        );
        let (back, front) = split_body(&c, &tool)
            .unwrap()
            .unwrap_or_else(|| panic!("the chord at x = {at} cuts the cylinder through"));
        valid("back", &back);
        valid("front", &front);
        let (vb, vf) = (volume(&back), volume(&front));
        assert!(
            rel(vb, whole - in_front) < 1e-9 && rel(vf, in_front) < 1e-9,
            "at x = {at}: {vb} + {vf}"
        );
        // behind the plane: the piece of the wall, the cut and two caps; two arcs, two chords
        // and the cut's two lines on the wall
        assert_eq!(back.counts().unwrap(), [4, 6, 4]);
        // in front the wall holds the cylinder's seam, an edge between two faces
        // now that the wall is open: one face, three edges (the seam and an arc split in two
        // on either cap) and two vertices more
        assert_eq!(front.counts().unwrap(), [5, 9, 6]);
    }
}

/// A tool that only touches a face of the body from outside is no cut: the plane x = 3 below
/// the cube with its edge in the bottom (right across it, or over a part of it) or above the
/// cube with its edge in the top. Nor is one that cuts a part of the body through and ends
/// at another it only touches from outside: a slab, a roof over it and a pillar between them,
/// the plane x = 7 through the slab and the pillar up to the roof's underside. The roof
/// still joins the two sides.
#[test]
fn body_touched_by_a_tool_from_outside_is_refused() {
    let (b, _) = cube();
    for (u, v) in [
        ([-1.0, 11.0], [-5.0, 0.0]),
        ([2.0, 8.0], [-5.0, 0.0]),
        ([-1.0, 11.0], [10.0, 15.0]),
    ] {
        let tool = plane([3.0, 0.0, 0.0], Y, Z, u, v);
        assert!(
            split_body(&b, &tool).unwrap().is_none(),
            "y in {u:?}, z in {v:?}"
        );
    }
    let roofed = crate::boolean::union_all(vec![
        make_box([0.0; 3], [10.0, 10.0, 4.0]).unwrap(),
        make_box([5.0, 0.0, 4.0], [5.0, 2.0, 2.0]).unwrap(),
        make_box([0.0, 0.0, 6.0], [10.0, 10.0, 2.0]).unwrap(),
    ])
    .unwrap();
    let tool = plane([7.0, 0.0, 0.0], Y, Z, [-1.0, 11.0], [-1.0, 6.0]);
    assert!(split_body(&roofed, &tool).unwrap().is_none());
}

/// The body split is never changed.
#[test]
fn the_body_stays_as_it_was() {
    let (b, o) = cube();
    let _ = split_faces(&b, &o, &[0, 1, 2, 3, 4, 5], &[plane_x(5.0)]).unwrap();
    let _ = split_body(&b, &plane_x(5.0)).unwrap();
    assert_eq!(b.counts().unwrap(), [6, 12, 8]);
    assert!(rel(volume(&b), 1000.0) < 1e-12);
}

/// The top z = 5 of the box -20..5 x -20..20 x -20..5 and, with `side`, its side x = 5 too, as a
/// sheet: each face's surface over its face box, sewn where they meet.
fn lid(side: bool) -> (Body, Order) {
    use solidcore::topology::brep::p2::ArenaNotifyState;
    use solidcore::topology::brep::p7::copy_faces;
    let slab = make_box([-20.0; 3], [25.0, 40.0, 25.0]).unwrap();
    let b = crate::session::run("lid", |k| {
        let mut whole = brep_copy(k, &slab.lock())?;
        let mut picked = Vec::new();
        for f in brep_p1::faces(&whole, None)? {
            let p = solidcore::query::api_queries::face_internal_point(k, &mut whole, f)?;
            if (p.z - 5.0).abs() < 1e-9 || (side && (p.x - 5.0).abs() < 1e-9) {
                picked.push(f);
            }
        }
        assert_eq!(picked.len(), if side { 2 } else { 1 });
        let mut w = solidcore::topology::brep::p3::new_brep(
            k,
            solidcore::geom::tol::USE_DEFAULT,
            solidcore::geom::tol::USE_DEFAULT,
        )?;
        w.set_tolerance(whole.tolerance());
        {
            let mut state = ArenaNotifyState::new(&w);
            let mut env = state.env(None);
            let key_of = env.key_of;
            let this_face = |f| key_of(EntityRef::Face(f));
            copy_faces(k, &mut whole, &picked, &mut w, true, &this_face, &mut env)?;
        }
        w.refresh_cached_topology();
        Ok(w)
    })
    .map(Body::new)
    .unwrap();
    let o = kernel_order(&b);
    (b, o)
}

/// A cube 0..10 cut by an L of two faces: the corner x < 5, z < 5 (250) on one side, the rest
/// (750) on the other, whichever face the sides are read from.
#[test]
fn body_by_an_l_sheet() {
    let (c, _) = cube();
    let (sheet, so) = lid(true);
    for face in 0..2 {
        let (b, f) = split_body_by_sheet(&c, &sheet, &so, face)
            .unwrap()
            .expect("the sheet divides the cube");
        valid("L sheet", &b);
        valid("L sheet", &f);
        let (vb, vf) = (volume(&b), volume(&f));
        assert!(
            rel(vb.min(vf), 250.0) < 1e-9 && rel(vb.max(vf), 750.0) < 1e-9,
            "face {face}: {vb} + {vf}"
        );
    }
}

/// A body that is no sheet, a face out of range, the sheet as its own body; a face that ends
/// inside the cube only nicks it, which is no cut.
#[test]
fn by_a_sheet_refuses() {
    let (c, co) = cube();
    let (sheet, so) = lid(true);
    let slab = make_box([-20.0; 3], [25.0, 40.0, 25.0]).unwrap();
    let slab_order = kernel_order(&slab);
    assert_eq!(
        split_body_by_sheet(&c, &slab, &slab_order, 0).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        split_body_by_sheet(&c, &sheet, &so, 2).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        split_body_by_sheet(&c, &c, &co, 0).err(),
        Some(Error::Argument)
    );
    let (nick, no) = lid(false);
    assert!(split_body_by_sheet(&c, &nick, &no, 0).unwrap().is_none());
    assert_eq!(
        split_body_by_sheet(&sheet, &nick, &no, 0).err(),
        Some(Error::NotSolid)
    );
}

/// A one-face sheet on a B-spline surface (the cubic through (0, 0), (13, -8), (27, 8),
/// (40, 0) in x and z, straight along y over [0, 40]) cut by four plane strips standing on the
/// square [12, 28]^2: the strips meet the face inside its bounds, so the face's surface is
/// intersected through its face's trimmed cache. The square comes out as a face of its own,
/// the sheet holed by it, and the pieces cover the sheet.
#[test]
fn a_spline_sheet_is_cut_by_strips_inside_it() {
    let curve = [[0.0, 0.0], [13.0, -8.0], [27.0, 8.0], [40.0, 0.0]];
    let points: Vec<Vec<[f64; 3]>> = curve
        .iter()
        .map(|[x, z]| vec![[*x, 0.0, *z], [*x, 40.0, *z]])
        .collect();
    let spline = RecordSurface::Spline {
        u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 40.0, 40.0],
        points,
    };
    let sheet = crate::session::run("sheet", |k| {
        let (s, _) = from_parameters(
            k,
            &solidcore_convert::surface(&spline).unwrap(),
            [[0.0, 1.0], [0.0, 40.0]],
        )?;
        Ok(sheet_on(k, s, 1e-6)?.0)
    })
    .map(Body::new)
    .unwrap();
    let so = kernel_order(&sheet);
    assert_eq!(sheet.counts().unwrap(), [1, 4, 4]);
    let whole = area(&sheet);
    // the strip standing on the line from `o` along `d` (16 long), reaching past the sheet in z
    let strip = |o: [f64; 3], d: [f64; 3]| plane(o, Z, d, [-60.0, 60.0], [0.0, 16.0]);
    let tools = [
        strip([12.0, 12.0, 0.0], X),
        strip([28.0, 12.0, 0.0], Y),
        strip([28.0, 28.0, 0.0], [-1.0, 0.0, 0.0]),
        strip([12.0, 28.0, 0.0], [0.0, -1.0, 0.0]),
    ];
    let (cut, made) = split_faces(&sheet, &so, &[0], &tools)
        .unwrap()
        .expect("the strips cut the sheet");
    valid("spline sheet", &cut);
    assert_eq!(cut.counts().unwrap(), [2, 8, 8]);
    assert_eq!(made, [1]);
    assert!(rel(area(&cut), whole) < 1e-9);
}

// The corpus's cases. Each runs the traced operation on the traced operand and checks what it
// makes against the rig's measured values: the volume and area summed over the case's result
// bodies (a body the case carries through unchanged added from its own record), and the face,
// edge and vertex counts where the result is the operation's own output.

/// A body the case makes with another family's operation, carried to its end unchanged: its
/// closed-form volume, area and counts.
struct Closed {
    volume: f64,
    area: f64,
    counts: [usize; 3],
}

/// A face split: the result body's volume, area and counts, with those of a body the case
/// carries through (`carried`, its closed form), are the rig's.
fn faces_case(case: &str, operand_name: &str, carried: Option<Closed>) {
    rig_fixes();
    let e = entry(case);
    let call = e["calls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["op"] == "split_faces")
        .unwrap();
    let faces: Vec<usize> = call["params"]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_u64().unwrap() as usize)
        .collect();
    let tools: Vec<Tool> = call["params"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(corpus_tool)
        .collect();
    let (b, o) = operand(case, operand_name);
    let (r, _) = split_faces(&b, &o, &faces, &tools)
        .unwrap()
        .expect("the tool cuts the face");
    valid(case, &r);
    let m = rig(&e);
    let (mut v, mut a) = (volume(&r), area(&r));
    let mut counts = r.counts().unwrap();
    if let Some(c) = carried {
        v += c.volume;
        a += c.area;
        counts = [0, 1, 2].map(|i| counts[i] + c.counts[i]);
    }
    println!(
        "{case}: volume {v} (rig {}), area {a} (rig {}), counts {counts:?} (rig {:?})",
        m.volume, m.area, m.counts
    );
    assert!(
        rel(v, m.volume) < 1e-9,
        "{case}: volume {v} vs rig {}",
        m.volume
    );
    assert!(rel(a, m.area) < 1e-9, "{case}: area {a} vs rig {}", m.area);
    assert_eq!(counts, m.counts, "{case}: counts");
}

/// A block's top face split by a sketch circle on it: a disc face and the face around it; the
/// shape unchanged (closed form: V 12000, A 3800, 7 faces).
#[test]
fn corpus_split_face_by_a_sketch_circle() {
    faces_case("booleans/cov-split-face-by-a-sketch-circle", "b2", None);
}

/// A block's top face split by the side of a cylinder standing on it (closed form: the block
/// keeps V 12000, the cylinder 250 pi; 7 + 3 faces).
#[test]
fn corpus_split_face_by_another_bodys_face() {
    // the cutter, the extrude of the circle r 5 at (20, 15, 10) 10 up: a cylinder, its side
    // and two discs, one seam edge and two circles, a vertex on each circle
    let cutter = Closed {
        volume: 250.0 * std::f64::consts::PI,
        area: 150.0 * std::f64::consts::PI,
        counts: [3, 3, 2],
    };
    faces_case(
        "booleans/cov-split-face-by-another-bodys-face",
        "b3",
        Some(cutter),
    );
}

/// A body split: both parts' volume and area summed are the rig's (the rig's counts are after
/// a later merge of faces, so the parts' counts are checked against the corpus's record of the
/// part that merge took, `merged`, and the other part's counts are added).
fn body_case(
    case: &str,
    operand_name: &str,
    by_sheet: Option<&str>,
    carried: Option<&str>,
    merged: Option<&str>,
) {
    rig_fixes();
    let e = entry(case);
    let (b, _) = operand(case, operand_name);
    let parts = match by_sheet {
        None => {
            let call = e["calls"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["op"] == "split_body")
                .unwrap();
            split_body(&b, &corpus_tool(&call["params"]["tool"])).unwrap()
        }
        Some(s) => {
            let call = e["calls"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["op"] == "split_body_by_sheet")
                .unwrap();
            let face = call["params"]["face"].as_u64().unwrap() as usize;
            let (sheet, so) = operand(case, s);
            split_body_by_sheet(&b, &sheet, &so, face).unwrap()
        }
    };
    let (back, front) = parts.expect("the tool divides the body");
    valid(case, &back);
    valid(case, &front);
    let m = rig(&e);
    let (v, mut a) = (volume(&back) + volume(&front), area(&back) + area(&front));
    let mut counts = [0, 1, 2].map(|i| back.counts().unwrap()[i] + front.counts().unwrap()[i]);
    if let Some(c) = carried {
        // a sheet: an area and no volume
        let (cb, _) = operand(case, c);
        a += area(&cb);
        let n = cb.counts().unwrap();
        counts = [0, 1, 2].map(|i| counts[i] + n[i]);
    }
    println!(
        "{case}: volume {v} (rig {}), area {a} (rig {}), parts {:?} {:?} {} {}, counts {counts:?} (rig raw {:?})",
        m.volume,
        m.area,
        back.counts().unwrap(),
        front.counts().unwrap(),
        volume(&back),
        volume(&front),
        crate::test_corpus::raw_counts(&e),
    );
    let want = CLOSED_GAP_VOLUMES
        .iter()
        .find(|(c, _)| *c == case)
        .map_or(m.volume, |(_, v)| *v);
    assert!(
        rel(v, want) < 1e-9,
        "{case}: volume {v} vs {want} (rig {})",
        m.volume
    );
    assert!(rel(a, m.area) < 1e-9, "{case}: area {a} vs rig {}", m.area);
    match merged {
        // the rig's counts are after a later merge of faces: the part it merged is the corpus's
        // record of it, the other part is in the rig's counts as it is
        Some(name) => {
            let (mb, _) = operand(case, name);
            let n = mb.counts().unwrap();
            let (cb, cf) = (back.counts().unwrap(), front.counts().unwrap());
            let other = if cb == n { cf } else { cb };
            assert!(
                cb == n || cf == n,
                "{case}: neither part {cb:?} {cf:?} is the record {n:?}"
            );
            let raw = crate::test_corpus::raw_counts(&e);
            assert!(
                (0..3).all(|i| raw[i] >= other[i]),
                "{case}: {other:?} past the rig's {raw:?}"
            );
            println!("{case}: merged part {n:?}, other {other:?}, rig raw {raw:?}");
        }
        None => assert_eq!(counts, crate::test_corpus::raw_counts(&e), "{case}: counts"),
    }
}

/// Split body where the splitting plane contains an end face (with a boss on it and an R1
/// fillet on the face's edge): two bodies, 17116.19 and 3434.0 (closed form 17117.44 within the
/// fillet's 1e-3).
#[test]
fn corpus_split_along_plane_of_a_face() {
    body_case(
        "booleans/3447-split-along-plane-of-a-face",
        "b17",
        None,
        None,
        Some("b23"),
    );
}

/// An L-shaped body split by its own face x = 15 extended through the base: 9000 + 5000.
#[test]
fn corpus_split_body_by_its_own_face_extended() {
    body_case(
        "booleans/4654-split-body-by-its-own-face-extended",
        "b12",
        None,
        None,
        Some("b18"),
    );
}

/// The cases whose parts' volume moved off the rig's when `brep_volume` began closing tolerant
/// edges' gaps (#16735): the rig measures with SMLib's integrator, which leaks through them as
/// this one did. Each is held to its volume now, as the others to the rig's.
const CLOSED_GAP_VOLUMES: [(&str, f64); 1] = [(
    // the rig's 3348.9377643252164, 1.3e-9 below
    "booleans/3830-split-cup-by-extended-spline-surface",
    3_348.937_768_682_578_3,
)];

/// A thin-walled cup split by an extruded spline sheet extended at both ends: the two parts add
/// up to the cup (closed form 3349.04); the sheet stays, a third body.
#[test]
fn corpus_split_cup_by_extended_spline_surface() {
    body_case(
        "booleans/3830-split-cup-by-extended-spline-surface",
        "b25",
        Some("b24"),
        Some("b24"),
        None,
    );
}

/// A body whose face ids are not its copy's (made by a split, its face list then reversed, as
/// an importer may leave it): each record face is the body's own, not the one a renumbered
/// copy has under its id. The plane y = 5 cuts exactly the faces whose box straddles it.
#[test]
fn a_face_list_out_of_id_order_splits_the_faces_asked() {
    let (b, o) = cube();
    let all: Vec<usize> = (0..6).collect();
    let (r, _) = split_faces(&b, &o, &all, &[plane_x(5.0)]).unwrap().unwrap();
    {
        let mut g = r.lock();
        let mut faces = g.face_list().to_vec();
        faces.reverse();
        g.set_face_list(faces).unwrap();
    }
    let o = kernel_order(&r);
    let plane_y = plane([0.0, 5.0, 0.0], Z, X, [-1.0, 11.0], [-1.0, 11.0]);
    let k = Kernel::default();
    for (i, &f) in o.faces.iter().enumerate() {
        let bx = calculate_bounding_box(&k, &mut *r.lock(), f, false).unwrap();
        let crosses = bx.min().y < 5.0 - 1e-6 && bx.max().y > 5.0 + 1e-6;
        let made = split_faces(&r, &o, &[i], std::slice::from_ref(&plane_y))
            .unwrap()
            .map_or(0, |(_, made)| made[0]);
        assert_eq!(made, usize::from(crosses), "record face {i}: {bx:?}");
    }
}

/// The canopy the tests below split: `[x, y, z]` at `s` in `[-1, 1]` across it and `t` in
/// `[0, 1]` along it, mm.
fn canopy_point(s: f64, t: f64) -> [f64; 3] {
    let t5 = t * t * t * t * t;
    [
        550.0 * s * (1.0 - 0.05 * t),
        1780.0 * t,
        1200.0 - 70.0 * s * s - 20.0 * t - 390.0 * t5,
    ]
}

/// The clamped uniform cubic knots of `n` control points over `[0, 1]`.
fn cubic_knots(n: usize) -> Vec<f64> {
    let spans = n - 3;
    let mut k = vec![0.0; 4];
    k.extend((1..spans).map(|i| i as f64 / spans as f64));
    k.extend([1.0; 4]);
    k
}

/// A one-face sheet on a cubic B-spline surface of `nu` by `nv` control points, each the
/// canopy's point at its Greville parameters.
fn canopy(nu: usize, nv: usize) -> (Body, Order) {
    let greville = |knots: &[f64], i: usize| (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
    let (ku, kv) = (cubic_knots(nu), cubic_knots(nv));
    let points: Vec<Vec<[f64; 3]>> = (0..nu)
        .map(|i| {
            (0..nv)
                .map(|j| canopy_point(2.0 * greville(&ku, i) - 1.0, greville(&kv, j)))
                .collect()
        })
        .collect();
    let spline = RecordSurface::Spline {
        u_knots: ku,
        v_knots: kv,
        points,
    };
    let sheet = crate::session::run("sheet", |k| {
        let (s, _) = from_parameters(
            k,
            &solidcore_convert::surface(&spline).unwrap(),
            [[0.0, 1.0], [0.0, 1.0]],
        )?;
        Ok(sheet_on(k, s, 1e-6)?.0)
    })
    .map(Body::new)
    .unwrap();
    let o = kernel_order(&sheet);
    (sheet, o)
}

/// A closed curve of `n` cubic pieces in the plane y = 1900 (a rounded rectangle 760 by 180
/// about (0, 950)), each piece swept along y from -200 to 2200: `n` strips, each sharing its
/// two end rulings with its neighbours.
fn window(n: usize) -> Vec<Tool> {
    let at = |i: usize| {
        let a = std::f64::consts::TAU * (i % n) as f64 / n as f64;
        let (c, s) = (det::cos(a), det::sin(a));
        [
            380.0 * c.abs().sqrt().copysign(c),
            950.0 + 90.0 * s.abs().sqrt().copysign(s),
        ]
    };
    (0..n)
        .map(|i| {
            let (before, p0, p1, after) = (at(i + n - 1), at(i), at(i + 1), at(i + 2));
            let ctrl = [
                p0,
                [
                    p0[0] + (p1[0] - before[0]) / 6.0,
                    p0[1] + (p1[1] - before[1]) / 6.0,
                ],
                [
                    p1[0] - (after[0] - p0[0]) / 6.0,
                    p1[1] - (after[1] - p0[1]) / 6.0,
                ],
                p1,
            ];
            let row = |y: f64| {
                ctrl.iter()
                    .map(|[x, z]| [*x, y, *z, 1.0])
                    .collect::<Vec<_>>()
            };
            Tool {
                surface: RecordSurface::RationalSpline {
                    u_knots: vec![0.0, 0.0, 1.0, 1.0],
                    v_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    homogeneous: vec![row(-200.0), row(2200.0)],
                },
                domain: [[0.0, 1.0], [0.0, 1.0]],
            }
        })
        .collect()
}

/// A sheet split by a closed curve of six cubic pieces, each swept into a strip (#26359).
/// Each strip is cut against the whole face, and the search for the cut's start points
/// solves the strip's two end rulings against the face's surface cache. Each solve took two
/// copies of that cache, each a pass over the face's whole decomposition: four for a strip.
/// The solves of one strip now read one copy. The loop cuts the sheet in two, and the two
/// faces keep its area.
#[test]
fn a_strip_of_a_closed_curve_copies_the_faces_cache_once_for_its_start_points() {
    let (b, o) = canopy(20, 30);
    let whole = area(&b);
    let tools = window(6);
    let (r, copies) = crate::session::counted(
        solidcore::kernel::WorkCounters::boundary_solve_cache_copies,
        || split_faces(&b, &o, &[0], &tools),
    );
    let (cut, made) = r.unwrap().expect("the strips cut the sheet");
    valid("canopy", &cut);
    assert_eq!(made, [1]);
    assert!(rel(area(&cut), whole) < 1e-9);
    assert_eq!(copies, 6, "one copy of the face's cache for each strip");
}

/// The sheet of the test above, split by the same six strips (#26359). Each strip leaves an
/// edge in the face, so the face's trimmed cache is made again for the next one, and each
/// of the six built the surface's decomposition from its whole net before implanting the
/// boundary. The surface keeps the decomposition its second build makes, and the later
/// caches start from it.
#[test]
fn a_face_cut_by_strips_in_turn_builds_the_surfaces_decomposition_twice() {
    let (b, o) = canopy(20, 30);
    let whole = area(&b);
    let tools = window(6);
    let (r, builds) = crate::session::counted(
        solidcore::kernel::WorkCounters::derived_cache_tree_builds,
        || split_faces(&b, &o, &[0], &tools),
    );
    let (cut, made) = r.unwrap().expect("the strips cut the sheet");
    valid("canopy", &cut);
    assert_eq!(made, [1]);
    assert!(rel(area(&cut), whole) < 1e-9);
    assert_eq!(builds, 2, "the first build is noted, the second kept");
}

/// The faceted body of `a_faceted_body_cut_on_its_flat_top_splits`: a 20 x 20 x 5 slab with a
/// 4 x 4 tower to z = 45 on it, as a triangle mesh. The slab's top is flat at z = 5 but for the
/// tower's corner `b0` = (8, 8), which lies `drop` below it, as a vertex of a scanned or
/// exported mesh lies off the flat it belongs to. The tower's two walls through `b0` are folded
/// outward by 0.01 at their top middle, so each has a thin triangle with `b0` as its apex and
/// its 2 mm base 40 mm up: the plane z = 5 cuts that triangle `drop / 20` long.
fn slab_and_tower(drop: f64) -> (Vec<solidcore_record::Vec3>, Vec<[u32; 3]>) {
    let f = 0.01;
    let points: [[f64; 3]; 18] = [
        // 0-3: the slab's bottom; 4-7: its top corners
        [0.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [20.0, 20.0, 0.0],
        [0.0, 20.0, 0.0],
        [0.0, 0.0, 5.0],
        [20.0, 0.0, 5.0],
        [20.0, 20.0, 5.0],
        [0.0, 20.0, 5.0],
        // 8-11: the tower's foot, b0 to b3; 12-15: its top, t0 to t3
        [8.0, 8.0, 5.0 - drop],
        [12.0, 8.0, 5.0],
        [12.0, 12.0, 5.0],
        [8.0, 12.0, 5.0],
        [8.0, 8.0, 45.0],
        [12.0, 8.0, 45.0],
        [12.0, 12.0, 45.0],
        [8.0, 12.0, 45.0],
        // 16, 17: the folds' top middles on the walls y = 8 and x = 8
        [10.0, 8.0 - f, 45.0],
        [8.0 - f, 10.0, 45.0],
    ];
    let (p0, p1, p2, p3, q0, q1, q2, q3) = (0, 1, 2, 3, 4, 5, 6, 7);
    let (b0, b1, b2, b3, t0, t1, t2, t3, m01, m30) = (8, 9, 10, 11, 12, 13, 14, 15, 16, 17);
    let triangles = vec![
        // the slab's bottom and sides
        [p0, p2, p1],
        [p0, p3, p2],
        [p0, p1, q1],
        [p0, q1, q0],
        [p1, p2, q2],
        [p1, q2, q1],
        [p2, p3, q3],
        [p2, q3, q2],
        [p3, p0, q0],
        [p3, q0, q3],
        // the slab's top round the tower's foot
        [q0, q1, b1],
        [q0, b1, b0],
        [q1, q2, b2],
        [q1, b2, b1],
        [q2, q3, b3],
        [q2, b3, b2],
        [q3, q0, b0],
        [q3, b0, b3],
        // the tower's walls: y = 8 folded (the thin triangle b0, m01, t0), x = 12, y = 12,
        // x = 8 folded (the thin triangle b0, t0, m30)
        [b0, b1, m01],
        [b1, t1, m01],
        [b0, m01, t0],
        [b1, b2, t2],
        [b1, t2, t1],
        [b2, b3, t3],
        [b2, t3, t2],
        [b3, b0, m30],
        [b0, t0, m30],
        [b3, m30, t3],
        // the tower's top
        [t2, t3, m30],
        [t2, m30, t0],
        [t2, t0, m01],
        [t2, m01, t1],
    ];
    let points = points
        .iter()
        .map(|&[x, y, z]| solidcore_record::Vec3::new(x, y, z))
        .collect();
    (points, triangles)
}

/// The volume of the closed triangle mesh `(points, triangles)` above (`above`) or below the
/// plane z = `at`: the flux of the field (0, 0, z - at) through its boundary, which is zero on
/// the cut at z = `at`, so only each triangle's piece on that side counts, and whose divergence
/// is 1 on either side. Exact for planar pieces: the integral of z - at over a triangle is its
/// area times its centroid's height.
fn mesh_volume_beside(
    points: &[solidcore_record::Vec3],
    triangles: &[[u32; 3]],
    at: f64,
    above: bool,
) -> f64 {
    let side = |z: f64| if above { z - at } else { at - z };
    let flux = |a: [f64; 3], b: [f64; 3], c: [f64; 3]| {
        let nz = 0.5 * ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]));
        nz * ((a[2] + b[2] + c[2]) / 3.0 - at)
    };
    let mut v = 0.0;
    for t in triangles {
        let corner = |i: u32| {
            let p = points[i as usize];
            [p.x, p.y, p.z]
        };
        let tri = [corner(t[0]), corner(t[1]), corner(t[2])];
        // the triangle clipped to the side: walk its edges, keeping corners on the side and
        // the crossings of the plane
        let mut piece: Vec<[f64; 3]> = Vec::new();
        for i in 0..3 {
            let (a, b) = (tri[i], tri[(i + 1) % 3]);
            let (sa, sb) = (side(a[2]), side(b[2]));
            if sa >= 0.0 {
                piece.push(a);
            }
            if (sa > 0.0 && sb < 0.0) || (sa < 0.0 && sb > 0.0) {
                let s = sa / (sa - sb);
                piece.push([0, 1, 2].map(|k| a[k] + s * (b[k] - a[k])));
            }
        }
        for i in 1..piece.len().saturating_sub(1) {
            v += flux(piece[0], piece[i], piece[i + 1]);
        }
    }
    v
}

/// A faceted body (a mesh converted facet for facet) split on the plane of its flat top, z = 5,
/// where one vertex of that flat lies 1.4e-5 below it (tangency-labs/solidcore#3700). The plane
/// cuts the tower just above its foot, and the two thin wall triangles at that corner each in a
/// segment 7e-7 long: longer than a vertex's tolerance (5e-7), shorter than two. Both parts are
/// closed solids whose volumes are the mesh's own on either side of the plane.
#[test]
fn a_faceted_body_cut_on_its_flat_top_splits() {
    rig_fixes();
    let drop = 1.4e-5;
    let (points, triangles) = slab_and_tower(drop);
    let made = crate::mesh_fit::reconstruct_mesh(&points, &triangles, 0.05).unwrap();
    assert_eq!(made.kind, crate::mesh_fit::ReconstructionKind::Faceted);
    let (body, _) = Body::from_record(&made.body, true).unwrap();
    let whole = mesh_volume_beside(&points, &triangles, -1.0, true);
    assert!(rel(volume(&body), whole) < 1e-12);
    let tool = plane([0.0, 0.0, 5.0], X, Y, [-50.0, 70.0], [-50.0, 70.0]);
    let (below, above) = split_body(&body, &tool)
        .unwrap()
        .expect("the plane cuts the tower off the slab");
    valid("below", &below);
    valid("above", &above);
    let (v_below, v_above) = (
        mesh_volume_beside(&points, &triangles, 5.0, false),
        mesh_volume_beside(&points, &triangles, 5.0, true),
    );
    assert!(rel(v_below + v_above, whole) < 1e-12);
    let (got_below, got_above) = (volume(&below), volume(&above));
    assert!(rel(got_below, v_below) < 1e-9, "{got_below} {v_below}");
    assert!(rel(got_above, v_above) < 1e-9, "{got_above} {v_above}");
    // The cut runs b1, b2, b3 (on the plane), Q on b0-m30, C on b0-t0, P on b0-m01, back to
    // b1. Below: the slab's bottom and four sides, the flat top (the five triangles at z = 5
    // as one face), the three triangles tilted to b0, the four wall triangles' slivers at b0
    // and the cap b1 b2 b3 Q C P: 14 faces; the 12 corners, b0 to b3, P, C and Q: 15
    // vertices; the slab's 12 edges, q0-b1, b1-b0, b0-q0, q3-b0, b0-b3, q3-b3, b1-b2, b2-b3,
    // the slivers' b0-P, P-b1, P-C, b0-C, C-Q, b0-Q and Q-b3: 27 edges. Above: the folded
    // walls' three faces each, the two flat walls, the top (four triangles as one face) and
    // the cap: 10 faces; t0 to t3, m01, m30, b1 to b3, P, C, Q: 12 vertices; the top's 6
    // edges, the 8 running down (t0-C, m01-P, m01-b1, t1-b1, t2-b2, t3-b3, m30-b3, m30-Q) and
    // the cap's 6: 20 edges.
    assert_eq!(below.counts().unwrap(), [14, 27, 15]);
    assert_eq!(above.counts().unwrap(), [10, 20, 12]);
}

/// The faceted body of `a_faceted_body_splits_beside_a_foot_that_turns_by_a_hair`: the slab
/// [-10, 10]^2 x [-10, 0] with a five-sided tower to z = 5 on it, as a triangle mesh. The slab's
/// top is flat at z = 0 but for its corner (10, 10), which stands `up` above it.
fn slab_and_turned_foot(up: f64) -> (Vec<solidcore_record::Vec3>, Vec<[u32; 3]>) {
    let slab = [[10.0, 10.0], [-10.0, 10.0], [-10.0, -10.0], [10.0, -10.0]];
    let foot = [
        [4.0, 0.0],
        [1.0, 4.99],
        [-4.0, 3.0],
        [-4.0, -3.0],
        [1.0, -5.0],
    ];
    let at = |[x, y]: [f64; 2], z: f64| solidcore_record::Vec3::new(x, y, z);
    // 0-3: the slab's bottom; 4-7: its top; 8-12: the tower's foot; 13-17: its top
    let mut points: Vec<_> = slab.iter().map(|&c| at(c, -10.0)).collect();
    points.push(at(slab[0], up));
    points.extend(slab[1..].iter().chain(&foot).map(|&c| at(c, 0.0)));
    points.extend(foot.iter().map(|&c| at(c, 5.0)));
    let mut triangles = vec![[0, 2, 1], [0, 3, 2]];
    for i in 0..4 {
        let j = (i + 1) % 4;
        triangles.extend([[i, j, 4 + j], [i, 4 + j, 4 + i]]);
    }
    for i in 0..5 {
        let j = (i + 1) % 5;
        triangles.extend([[8 + i, 8 + j, 13 + j], [8 + i, 13 + j, 13 + i]]);
    }
    triangles.extend([[13, 14, 15], [13, 15, 16], [13, 16, 17]]);
    // the slab's top round the tower's foot
    triangles.extend([
        [7, 4, 8],
        [4, 9, 8],
        [4, 5, 9],
        [5, 10, 9],
        [5, 6, 10],
        [6, 11, 10],
        [6, 12, 11],
        [6, 7, 12],
        [7, 8, 12],
    ]);
    (points, triangles)
}

/// The two parts of `slab_and_turned_foot(up)` below and above z = 0, against the values worked out
/// at `a_faceted_body_splits_beside_a_foot_that_turns_by_a_hair`.
fn check_turned_foot_parts([below, above]: &[(&str, Body); 2], up: f64, case: &str) {
    let wedge = 140.07 * up.abs() / 3.0;
    // Up: the foot's edge from (4, 0) to (1, 4.99) lies in the plane, so it parts the cut's cap in
    // two, under the tower and under the raised facets. Below are the bottom, four sides, the flat
    // top and the two caps; the slab's 8 corners and the foot's 5; the slab's 12 edges, the foot's
    // 5 and the 2 from the slab's corners to the foot where the flat top meets the raised facets.
    // Above are the two caps, the slivers of two sides, the two facets, the tower's five sides and
    // its top; the foot's and the top's 5 corners each, the raised one, and the slab's 3 the caps
    // reach; the 8 edges round the caps, the one between them, 4 at the raised corner, and the
    // tower's 5 upright and 5 top ones. The wedge has no thickness at the edge between the caps, so
    // it touches the tower along that edge alone: 14 - 23 + 12 = 3 for two solids with a shared
    // edge.
    //
    // Down: below are the bottom, four sides, the two facets, the flat top and the cap; the same
    // 13 corners; the slab's 12 edges, the foot's 5, and 3 from the slab's corners to the foot.
    // Above is the tower, a five-sided prism.
    //
    // A split keeps the caps apart from the flat top. A cut makes one face of what lies in one
    // plane: up, that leaves a plain block; down, the bottom, four sides, the two facets and one
    // top, with the slab's 8 corners and the 2 where the facets meet the foot, the slab's 12 edges,
    // the foot's edge between those 2, and the 3 from the slab's corners.
    let below_counts = match (up > 0.0, below.0 == "cut below") {
        (true, false) => [8, 19, 13],
        (true, true) => [6, 12, 8],
        (false, false) => [9, 20, 13],
        (false, true) => [8, 16, 10],
    };
    let want = if up > 0.0 {
        [(4000.0, 1, below_counts), (274.8 + wedge, 2, [12, 23, 14])]
    } else {
        [(4000.0 - wedge, 1, below_counts), (274.8, 1, [7, 15, 10])]
    };
    // The face made of two facets lies within 1e-7 of them (Convert Mesh's own bound), over their
    // area 60 + 29.97. The integration adds a rounding of the volume.
    let off = 1e-7 * (60.0 + 29.97);
    for ((name, part), (holds, solids, counts)) in [below, above].into_iter().zip(want) {
        valid(name, part);
        let got = volume(part);
        assert!(
            (got - holds).abs() < off + 1e-12 * holds,
            "{case}, {name}: {got} for {holds}"
        );
        assert_eq!(part.solid_count().unwrap(), solids, "{case}, {name}");
        assert_eq!(part.counts().unwrap(), counts, "{case}, {name}");
    }
}

/// A faceted body split on the plane of its flat top, z = 0, which one corner of the slab leaves
/// by a hair (tangency-labs/solidcore#3700, the rest). The two facets from that corner to the
/// tower's foot corner (4, 0) are flat to 1e-7 and one face of the body. Its foot runs from
/// (10, -10) to (4, 0) and turns there by 0.06 degrees to (1, 4.99), 0.005 short of the straight
/// line's (1, 5). The face's plane crosses z = 0 in that straight line, which goes on past (4, 0)
/// beside the foot and ends in nothing on the edge to the raised corner. It was imprinted beside
/// the foot, and the split was refused: "no radial sector of the edge takes the new edge use".
/// (1, 4.99) is `up` / 2000 off the plane of the other facet, so the two are one face for an `up`
/// under 2e-4.
///
/// The part below is the slab, 20 x 20 x 10. The part above is the tower and the wedge under the
/// three facets at the raised corner. The tower's foot has the area 54.96 (shoelace), so it holds
/// 274.8; the facets' areas are 60, 29.97 and 50.1, so the wedge holds 140.07 up / 3. With the
/// corner below the plane the wedge is missing from the slab instead; that split was built, with a
/// sliver face between the straight line and the foot. A block over the plane cuts the body in
/// the same two parts.
#[test]
fn a_faceted_body_splits_beside_a_foot_that_turns_by_a_hair() {
    use crate::boolean::{boolean, BooleanOp};
    rig_fixes();
    let third = 1.0 / 3.0;
    // each place's origin and its x, y and z directions
    let places = [
        ("upright", [0.0; 3], [X, Y, Z]),
        (
            "tilted",
            [11.0, -7.0, 3.0],
            [
                [2.0 * third, third, 2.0 * third],
                [-2.0 * third, 2.0 * third, third],
                [-third, -2.0 * third, 2.0 * third],
            ],
        ),
        (
            "turned",
            [600.0, -450.0, 0.0],
            [[0.8, 0.6, 0.0], [-0.6, 0.8, 0.0], Z],
        ),
    ];
    for up in [3e-5, 5e-5, 1e-4, 1.5e-4, -5e-5, -1.5e-4] {
        for (place, origin, axes) in places {
            let case = format!("{up:e} up, {place}");
            let (points, triangles) = slab_and_turned_foot(up);
            let points: Vec<_> = points
                .iter()
                .map(|p| {
                    let [x, y, z] = [0, 1, 2].map(|i| {
                        origin[i] + p.x * axes[0][i] + p.y * axes[1][i] + p.z * axes[2][i]
                    });
                    solidcore_record::Vec3::new(x, y, z)
                })
                .collect();
            let made = crate::mesh_fit::reconstruct_mesh(&points, &triangles, 0.05).unwrap();
            assert_eq!(made.kind, crate::mesh_fit::ReconstructionKind::Faceted);
            let (body, _) = Body::from_record(&made.body, true).unwrap();
            let tool = plane(origin, axes[0], axes[1], [-50.0, 50.0], [-50.0, 50.0]);
            let (below, above) = split_body(&body, &tool)
                .unwrap_or_else(|e| panic!("{case}: {e}"))
                .expect("the plane cuts the tower off the slab");
            let parts = [("split below", below), ("split above", above)];
            check_turned_foot_parts(&parts, up, &case);
            // the same body cut by a block over the plane, and what the block takes
            if place == "upright" {
                let block = || make_box([-50.0, -50.0, 0.0], [100.0, 100.0, 50.0]).unwrap();
                let made = |op| {
                    boolean(body.copy().unwrap(), block(), op)
                        .unwrap_or_else(|e| panic!("{case}, {op:?}: {e}"))
                        .expect("the block takes the tower alone")
                };
                let parts = [
                    ("cut below", made(BooleanOp::Subtract)),
                    ("cut above", made(BooleanOp::Intersect)),
                ];
                check_turned_foot_parts(&parts, up, &case);
                // and with the block as the first operand
                let swapped = boolean(block(), body.copy().unwrap(), BooleanOp::Intersect)
                    .unwrap_or_else(|e| panic!("{case}, swapped: {e}"))
                    .expect("the tower is in the block");
                let [below, _] = parts;
                check_turned_foot_parts(&[below, ("swapped above", swapped)], up, &case);
            }
        }
    }
}

/// The body of `slab_and_turned_foot` cut between its flat top, z = 0, and the slab's raised corner,
/// `up` above it, by the blocks under and over the plane z = `cut`, as the app's Split Body does
/// (tangency-labs/solidcraft#45203, a converted mesh with a tower). The flat top and the raised
/// corner both lie in the plane within the tolerance. The plane crosses the two raised faces in two
/// lines from side to side of the slab, which meet on the edge between the faces.
///
/// The tower's foot has the area 54.96, so 54.96 (5 - `cut`) of it is over the plane. Each raised
/// facet falls from `up` at the corner to 0 on its far edge, so the wedge under the facets, which
/// holds 140.07 `up` / 3, has (1 - `cut` / `up`)^3 of that over the plane. What lies between the plane
/// and the faces within the tolerance of it can go to either part: no more than the slab's top,
/// 400, times the height of the corner. The part below is the slab: the bottom, four sides, the flat
/// top, the two raised faces and the cap, with the slab's 8 corners and the foot's 5, and the slab's
/// 12 edges, the foot's 5 and the 3 from the slab's corners to the foot. The part above is the
/// tower, a five-sided prism.
#[test]
fn a_faceted_body_splits_between_its_flat_top_and_a_raised_corner() {
    use crate::boolean::{boolean, BooleanOp};
    rig_fixes();
    for (up, share) in [(1e-5, 0.4), (1.48e-5, 0.4), (2e-5, 0.25), (2e-5, 0.4)] {
        let case = format!("{up:e} up, cut at {share} of it");
        let (points, triangles) = slab_and_turned_foot(up);
        let made = crate::mesh_fit::reconstruct_mesh(&points, &triangles, 0.05).unwrap();
        assert_eq!(made.kind, crate::mesh_fit::ReconstructionKind::Faceted);
        let (body, _) = Body::from_record(&made.body, true).unwrap();
        let cut = share * up;
        let left = 1.0 - share;
        let over = 54.96 * (5.0 - cut) + 140.07 * up / 3.0 * left * left * left;
        let whole = 4000.0 + 274.8 + 140.07 * up / 3.0;
        for (side, from, holds, counts) in [
            ("below", cut - 50.0, whole - over, [9, 20, 13]),
            ("above", cut, over, [7, 15, 10]),
        ] {
            let block = make_box([-50.0, -50.0, from], [100.0, 100.0, 50.0]).unwrap();
            let part = boolean(body.copy().unwrap(), block, BooleanOp::Intersect)
                .unwrap_or_else(|e| panic!("{case}, {side}: {e}"))
                .unwrap_or_else(|| panic!("{case}, {side}: nothing left"));
            valid(side, &part);
            let got = volume(&part);
            assert!(
                (got - holds).abs() < 400.0 * up,
                "{case}, {side}: {got} for {holds}"
            );
            assert_eq!(part.solid_count().unwrap(), 1, "{case}, {side}");
            assert_eq!(part.counts().unwrap(), counts, "{case}, {side}");
        }
    }
}

/// The body of `a_faceted_body_splits_between_its_flat_top_and_a_raised_corner` joined with the
/// block over the plane, as the app joins them, with its second try: the join is refused with the
/// two lines across the raised faces, and builds without them. The join holds the block, 500000, and
/// the part under the plane, by the closed form there. Its tower is in the block, and the two meet
/// along the slab's top alone, so it is one solid. How the wedge in the joint, thinner than the
/// tolerance, is parted into faces is not asserted.
#[test]
fn a_faceted_body_joins_a_block_between_its_flat_top_and_a_raised_corner() {
    use crate::boolean::{boolean, BooleanOp};
    rig_fixes();
    for (up, share) in [(1e-5, 0.4), (1.48e-5, 0.4), (1.48e-5, 0.5), (1.48e-5, 0.6)] {
        let case = format!("{up:e} up, joined at {share} of it");
        let (points, triangles) = slab_and_turned_foot(up);
        let made = crate::mesh_fit::reconstruct_mesh(&points, &triangles, 0.05).unwrap();
        let (body, _) = Body::from_record(&made.body, true).unwrap();
        let cut = share * up;
        let left = 1.0 - share;
        let block = make_box([-50.0, -50.0, cut], [100.0, 100.0, 50.0]).unwrap();
        let joined = crate::session::settling_splits(
            || boolean(body.copy()?, block.copy()?, BooleanOp::Union),
            Result::is_ok,
            |_| true,
        )
        .unwrap_or_else(|e| panic!("{case}: {e}"))
        .expect("a join holds both");
        valid(&case, &joined);
        let under = 4000.0 + 54.96 * cut + 140.07 * up / 3.0 * (1.0 - left * left * left);
        let got = volume(&joined);
        assert!(
            (got - 500_000.0 - under).abs() < 400.0 * up + 1e-12 * got,
            "{case}: {got} for {under} under the block"
        );
        assert_eq!(joined.solid_count().unwrap(), 1, "{case}");
    }
}

/// A square frustum as a triangle mesh: its top, 10 x 10, at z = `up`, its bottom, 12 x 12, at
/// z = -`down`, with the bottom's corner (6, 6) cut off along the points `cut`. The wall facets to
/// the edges between those points fan out from the top's corner (5, 5).
fn frustum_with_a_fan(
    cut: &[[f64; 2]],
    up: f64,
    down: f64,
) -> (Vec<solidcore_record::Vec3>, Vec<[u32; 3]>) {
    let top = [[5.0, 5.0], [-5.0, 5.0], [-5.0, -5.0], [5.0, -5.0]];
    let mut bottom = vec![[6.0, -6.0]];
    bottom.extend_from_slice(cut);
    bottom.extend([[-6.0, 6.0], [-6.0, -6.0]]);
    let at = |&[x, y]: &[f64; 2], z: f64| solidcore_record::Vec3::new(x, y, z);
    // 0-3: the top; from 4: the bottom, (6, -6) first, then `cut`, (-6, 6) and (-6, -6)
    let mut points: Vec<_> = top.iter().map(|c| at(c, up)).collect();
    points.extend(bottom.iter().map(|c| at(c, -down)));
    let last = 4 + cut.len() as u32;
    let mut triangles = vec![[0, 1, 2], [0, 2, 3]];
    triangles.extend((5..last + 2).map(|i| [4, i + 1, i]));
    triangles.extend([[4, 5, 0], [4, 0, 3]]);
    triangles.extend((5..last).map(|i| [i, i + 1, 0]));
    triangles.extend([[last, last + 1, 1], [last, 1, 0]]);
    triangles.extend([[last + 1, last + 2, 2], [last + 1, 2, 1]]);
    triangles.extend([[last + 2, 4, 3], [last + 2, 3, 2]]);
    (points, triangles)
}

/// A faceted body split a hair under its flat top, where facets of its wall are narrower than the
/// tolerance (tangency-labs/solidcore#3700, the reported mesh). The facets fan out from the top's
/// corner (5, 5) to edges of the bottom a quarter to 0.6 long, 10 to 24 below, so the plane, 1.3e-5
/// to 3e-5 under that corner, crosses each of them over 1.4e-7 to 5.1e-7. The crossing of such a
/// facet was dropped as a point, the loop on the plane stayed open there, and nothing was split;
/// Split Body said "a separate piece of one body was put on the wrong side of the other".
///
/// The part above is the top, 10 x 10, `up` thick; its walls lean out by 1 in `down`, which adds
/// 20 `up`² / `down`, under 1e-9. The part below is the rest of the mesh.
#[test]
fn a_faceted_body_splits_where_wall_facets_are_narrower_than_the_tolerance() {
    rig_fixes();
    let quarter: &[[f64; 2]] = &[[6.0, 5.7], [5.85, 5.9]];
    let wider: &[[f64; 2]] = &[[6.0, 5.5], [5.6, 5.95]];
    let two: &[[f64; 2]] = &[[6.0, 5.3], [5.8, 5.834], [5.4, 6.061]];
    let three: &[[f64; 2]] = &[[6.0, 5.2], [5.9, 5.7], [5.6, 6.0], [5.2, 6.1]];
    for (cut, up, down) in [
        (quarter, 1.3e-5, 10.0),
        (quarter, 2e-5, 10.0),
        (quarter, 1.3e-5, 24.0),
        (quarter, 3e-5, 24.0),
        (wider, 1.3e-5, 20.0),
        (wider, 2e-5, 24.0),
        (two, 1.3e-5, 20.0),
        (two, 1.3e-5, 24.0),
        (two, 2e-5, 24.0),
        (three, 2e-5, 20.0),
    ] {
        let case = format!("{} narrow facets, {up:e} up, {down} down", cut.len() - 1);
        let (points, triangles) = frustum_with_a_fan(cut, up, down);
        let made = crate::mesh_fit::reconstruct_mesh(&points, &triangles, 0.05).unwrap();
        assert_eq!(made.kind, crate::mesh_fit::ReconstructionKind::Faceted);
        let (body, _) = Body::from_record(&made.body, true).unwrap();
        let tool = plane([0.0; 3], X, Y, [-50.0, 50.0], [-50.0, 50.0]);
        let (below, above) = split_body(&body, &tool)
            .unwrap_or_else(|e| panic!("{case}: {e}"))
            .unwrap_or_else(|| panic!("{case}: nothing split"));
        valid("below", &below);
        valid("above", &above);
        let holds = 100.0 * up + 20.0 * up * up / down;
        let whole = mesh_volume_beside(&points, &triangles, 1.0, false);
        let (got_below, got_above) = (volume(&below), volume(&above));
        assert!(
            (got_above - holds).abs() < 1e-8,
            "{case}: {got_above} for {holds}"
        );
        assert!(rel(got_below, whole - holds) < 1e-9, "{case}: {got_below}");
        // The wall over y = 6 is two triangles, the others one face each: five faces, and one for
        // each narrow facet. So the plane cuts five edges down from the top and one more at the
        // corner (5, 5) for each narrow facet, and the cap has five corners there, the ones beside
        // (5, 5) glued into one. Below, the bottom has a corner for each point of `cut` and three
        // more. Above, each narrow facet would be left between two edges from (5, 5) to that one
        // corner that are one edge, so it goes: the top, the cap and five walls, five edges between
        // the walls, four round the top and five round the cap.
        let n = cut.len();
        assert_eq!(
            below.counts().unwrap(),
            [n + 6, 2 * n + 12, n + 8],
            "{case}"
        );
        assert_eq!(above.counts().unwrap(), [7, 14, 9], "{case}");
        assert_eq!(below.solid_count().unwrap(), 1, "{case}");
        assert_eq!(above.solid_count().unwrap(), 1, "{case}");
    }
}

/// A faceted body cut by a block whose face lies a hair under its flat top, as `split_body` of an
/// application cuts with a plane (tangency-labs/solidcore#3700). Of the two narrow facets that fan
/// out from the top's corner (5, 5), the one down to (6, 5.4) and (5.8, 5.85) has a plane that
/// meets the block's bottom in a line over the facet's box and ends with it, `up` / `down` * 0.4
/// and less past the two edges of the facet. Both edges are crossed there; one of the crossings
/// was lost, the loop on the block's face stayed open, and all three operations were refused.
///
/// The part above z = 0 is the top, 10 x 10, `up` thick, its walls leaning out by 1 in `down`.
#[test]
fn a_block_cuts_a_faceted_body_where_a_facets_line_ends_beside_two_of_its_edges() {
    use crate::boolean::{boolean, BooleanOp};
    rig_fixes();
    let cut = &[[6.0, 5.4], [5.8, 5.85], [5.4, 6.0]];
    for (up, down) in [
        (1.3e-5, 20.0),
        (2e-5, 10.0),
        (3e-5, 24.0),
        (5e-5, 20.0),
        (1e-4, 10.0),
        (1e-4, 24.0),
    ] {
        let (points, triangles) = frustum_with_a_fan(cut, up, down);
        let made = crate::mesh_fit::reconstruct_mesh(&points, &triangles, 0.05).unwrap();
        assert_eq!(made.kind, crate::mesh_fit::ReconstructionKind::Faceted);
        let (body, _) = Body::from_record(&made.body, true).unwrap();
        let above = 100.0 * up + 20.0 * up * up / down;
        let below = mesh_volume_beside(&points, &triangles, 1.0, false) - above;
        // The body has a bottom with six corners, a top with four and six walls, two of them the
        // narrow facets, and an edge down to each corner of the bottom. Below z = 0 the walls
        // stay and the cut takes the top's place. Its corners beside (5, 5) are nearer one
        // another than the tolerance and are one, so it has four: 8 faces, 6 + 4 + 6 edges and 10
        // corners. Above, the narrow facets go, as they do where a plane splits the body: a box's
        // 6 faces, 12 edges and 8 corners. In the union the block adds its 6 faces, 12 edges and
        // 8 corners, and the cut is a hole in its bottom.
        for (op, holds, counts) in [
            (BooleanOp::Subtract, below, [8, 16, 10]),
            (BooleanOp::Intersect, above, [6, 12, 8]),
            (BooleanOp::Union, below + 500_000.0, [13, 28, 18]),
        ] {
            let case = format!("{op:?}, {up:e} up, {down} down");
            let block = make_box([-50.0, -50.0, 0.0], [100.0, 100.0, 50.0]).unwrap();
            let made = boolean(body.copy().unwrap(), block, op)
                .unwrap_or_else(|e| panic!("{case}: {e}"))
                .unwrap_or_else(|| panic!("{case}: nothing left"));
            valid(&case, &made);
            let got = volume(&made);
            assert!(
                (got - holds).abs() < 1e-8 + 1e-11 * holds,
                "{case}: {got} for {holds}"
            );
            assert_eq!(made.counts().unwrap(), counts, "{case}");
            assert_eq!(made.solid_count().unwrap(), 1, "{case}");
        }
    }
}

/// tangency-labs/solidcraft#35235: a cylinder exactly tangent to a box's top face cuts the box
/// all the way through into one closed solid below and two closed wedges above that kiss along
/// the tangent line (y = 0, z = 7). `split_body` and `split_body_by_sheet` must keep the cut
/// regardless of the cylinder's parametric seam angle, and each separated lump must be a valid
/// manifold solid matching the closed-form volumes; a cylinder that only kisses the top face from
/// the outside still returns `None`.
#[test]
fn a_cylinder_tangent_to_a_box_top_splits_it_into_closed_solids() {
    rig_fixes();
    let body = make_box([0.0, -30.0, 0.0], [700.0, 60.0, 7.0]).unwrap();
    let r = 250.0_f64;
    let half_w = 30.0_f64;
    let wedge_want = 700.0
        * (r * half_w
            - 0.5 * (half_w * (r * r - half_w * half_w).sqrt() + r * r * (half_w / r).asin()));
    let back_want = 294_000.0 - 2.0 * wedge_want;
    let front_want = 2.0 * wedge_want;

    let check_tangent = |label: &str, back: &Body, front: &Body| {
        valid(&format!("{label} back"), back);
        valid(&format!("{label} front"), front);
        assert!(back.is_manifold_solid().unwrap(), "{label} back manifold");
        assert_eq!(back.solid_count().unwrap(), 1, "{label} back solids");
        assert!(
            rel(volume(back), back_want) < 1e-9,
            "{label} back vol {} vs {back_want}",
            volume(back)
        );
        assert_eq!(front.solid_count().unwrap(), 2, "{label} front solids");
        assert!(
            rel(volume(front), front_want) < 1e-9,
            "{label} front vol {} vs {front_want}",
            volume(front)
        );
        let (rec, _) = front.to_record().unwrap();
        let regs = rec.material_regions();
        assert_eq!(regs.len(), 2, "{label} front material regions");
        for (i, &reg) in regs.iter().enumerate() {
            let part = rec.part(&[reg]).unwrap();
            let (lump, _) = Body::from_record(&part.brep, true).unwrap();
            valid(&format!("{label} lump {i}"), &lump);
            assert!(
                lump.is_manifold_solid().unwrap(),
                "{label} lump {i} manifold"
            );
            assert_eq!(lump.counts().unwrap(), [5, 9, 6], "{label} lump {i} counts");
            assert!(
                rel(volume(&lump), wedge_want) < 1e-9,
                "{label} lump {i} vol {} vs {wedge_want}",
                volume(&lump)
            );
        }
    };

    for (seam_deg, u_axis, v_axis) in [
        (0, Y, Z),
        (90, Z, [0.0, -1.0, 0.0]),
        (180, [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]),
        (270, [0.0, 0.0, -1.0], Y),
    ] {
        let tool = cylinder(
            [0.0, 0.0, -243.0],
            u_axis,
            v_axis,
            r,
            [0.0, 360.0],
            [-10.0, 710.0],
        );
        let (back, front) = split_body(&body, &tool)
            .unwrap()
            .unwrap_or_else(|| panic!("split_body seam={seam_deg}: tangent cylinder must split"));
        check_tangent(&format!("split_body seam={seam_deg}"), &back, &front);

        // Also exercise `split_body_by_sheet` (the path Split Body uses for a sketch circle).
        let sheet = run_on("tangent_sheet", &[("brep", &body)], |k| {
            let tol = body.lock().tolerance();
            let t = made(k, &tool)?;
            Ok(sheet_on(k, t.surface, tol)?.0)
        })
        .map(Body::new)
        .unwrap();
        let (s_back, s_front) = split_body_by_sheet(&body, &sheet, &sheet.own_order(), 0)
            .unwrap()
            .unwrap_or_else(|| {
                panic!("split_body_by_sheet seam={seam_deg}: tangent cylinder must split")
            });
        check_tangent(
            &format!("split_body_by_sheet seam={seam_deg}"),
            &s_back,
            &s_front,
        );
    }

    // A cylinder tangent to the top face from the outside does not cut the box.
    let outside_kiss = cylinder([0.0, 0.0, 257.0], Y, Z, r, [0.0, 360.0], [-10.0, 710.0]);
    assert!(
        split_body(&body, &outside_kiss).unwrap().is_none(),
        "an exterior tangent cylinder must not split the box"
    );
}

/// tangency-labs/solidcraft#41061: a round cut that touches a hole from outside leaves the block
/// touching itself along the line where they meet, and the record writes that line as two edges,
/// each with one round wall on both of its sides. A line that touches the same hole and crosses
/// the round cut then parts a wedge from the block, which meets the rest along the two lines
/// only: two solids, in whichever order the cuts are made. The slice took the two edges as they
/// were, so the walls held the wedge to the block and both came back as one solid.
///
/// The hole (r 2.5) stands at the origin and the round cut (r 3) touches it at `contact`; the
/// line touches it a quarter turn on. The wedge's section is the trapezoid of the hole's centre,
/// its foot on the line, the round cut's crossing of the line and its centre, less a quarter of
/// the hole and the round cut's sector between the two. The kernel's own cylinders have their
/// seam at angle 0, so the hole's seam lies on the first contact and on none of the others, and
/// the round cut's on every contact where `seam` is 0.
#[test]
fn a_round_cut_and_a_line_that_touch_one_hole_part_the_wedge_between_them() {
    rig_fixes();
    let (a, b, h) = (2.5_f64, 3.0_f64, 20.0_f64);
    let again = |b: &Body| {
        Body::from_record(&b.to_record().unwrap().0, true)
            .unwrap()
            .0
    };
    let lumps = |b: &Body| -> Vec<f64> {
        let (rec, _) = b.to_record().unwrap();
        let mut out: Vec<f64> = rec
            .material_regions()
            .iter()
            .map(|&reg| {
                let (lump, _) = Body::from_record(&rec.part(&[reg]).unwrap().brep, true).unwrap();
                valid("lump", &lump);
                volume(&lump)
            })
            .collect();
        out.sort_by(f64::total_cmp);
        out
    };
    let pi = std::f64::consts::PI;
    // the round cut's centre is `a` from the line, on the hole's side; it crosses at `half`
    let half = (b * b - a * a).sqrt();
    let sector = (a / b).asin();
    let wedge = h * (a * (2.0 * (a + b) - half) / 2.0 - pi * a * a / 4.0 - b * b * sector / 2.0);
    // the block's part on the hole's side of the line, less the hole and the round cut there
    let cut_there = pi * b * b - (b * b * (a / b).acos() - a * half);
    let rest = h * (60.0 * (30.0 + a) - pi * a * a - cut_there) - wedge;
    for (contact, seam) in [([1.0, 0.0], 0.0), ([0.0, 1.0], 0.0), ([-1.0, 0.0], 50.0)] {
        let label = format!("contact {contact:?} seam {seam}");
        let [x, y]: [f64; 2] = contact;
        // a quarter turn on: the line's touching point, and its normal away from the hole
        let foot = [-y, x];
        let block = make_box([-30.0, -30.0, 0.0], [60.0, 60.0, h]).unwrap();
        let hole = crate::make_cylinder([0.0, 0.0, -5.0], a, 30.0).unwrap();
        let part = crate::boolean::boolean(block, hole, crate::boolean::BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let (s, c) = f64::to_radians(seam).sin_cos();
        let axis = [-x * c + y * s, -y * c - x * s, 0.0];
        let ring = cylinder(
            [x * (a + b), y * (a + b), 0.0],
            axis,
            [-axis[1], axis[0], 0.0],
            b,
            [0.0, 360.0],
            [-5.0, 25.0],
        );
        let line = plane(
            [foot[0] * a, foot[1] * a, 0.0],
            [-foot[1], foot[0], 0.0],
            Z,
            [-90.0, 90.0],
            [-90.0, 90.0],
        );
        let check = |order: &str, got: &Body| {
            valid(&format!("{label} {order}"), got);
            let got = lumps(got);
            assert_eq!(got.len(), 2, "{label} {order}: {got:?}");
            for (got, want) in got.iter().zip([wedge, rest]) {
                assert!(rel(*got, want) < 1e-8, "{label} {order}: {got} vs {want}");
            }
        };
        let (_, outside) = split_body(&part, &ring).unwrap().unwrap();
        let outside = again(&outside);
        let (above, _) = split_body(&outside, &line).unwrap().unwrap();
        check("round cut, then line", &above);
        let (above, _) = split_body(&part, &line).unwrap().unwrap();
        let (_, above) = split_body(&again(&above), &ring).unwrap().unwrap();
        check("line, then round cut", &above);
        // a cut and an intersect with a block on one side of the line part it the same
        let big = make_box([-40.0, -40.0, -5.0], [80.0, 80.0, 30.0]).unwrap();
        let (keep, drop) = split_body(&big, &line).unwrap().unwrap();
        let cut = |tool: Body, op| {
            crate::boolean::boolean(again(&outside), tool, op)
                .unwrap()
                .unwrap()
        };
        check("cut", &cut(drop, crate::boolean::BooleanOp::Subtract));
        check(
            "intersect",
            &cut(keep, crate::boolean::BooleanOp::Intersect),
        );
    }
}

/// A 40 x 30 x 20 block whose four corners are cubic splines 2 wide and 1.2 deep (each with
/// its handles 0.6 of the way to the corner), placed ten metres from the origin along each
/// axis and turned, then written to the record and read back as the app hands a body over.
/// Split at half height, both halves are valid and each holds half the block. The check held
/// the stored point of each spline wall's plane to 1e-12 mm (`SmSurfOfExtrusion` test #9),
/// less than coordinates of 10,000 can carry, so halves were invalid and Split Body refused.
#[test]
fn a_block_with_spline_corners_splits_far_from_the_origin() {
    use crate::sweep::{extrude, Curve, DraftCorner};

    let (w, h, high, rx, ry) = (40.0, 30.0, 20.0, 2.0, 1.2);
    // each corner takes off 97/500 of its rx by ry box: the area between the cubic and the
    // corner, the integral of x dy along the curve in closed form
    let half = (w * h - 4.0 * 97.0 / 500.0 * rx * ry) * high / 2.0;
    let o = [1e4, -1e4, 1e4];
    let k = [1.0 / 3.0, 2.0 / 3.0, 2.0 / 3.0];
    for turn in [0.3, 0.7, 1.1, 1.5, 1.9, 2.3, 2.7, 3.1] {
        // the frame turned by `turn` about k (Rodrigues)
        let (c, s) = (f64::cos(turn), f64::sin(turn));
        let rot = |v: [f64; 3]| -> [f64; 3] {
            let kv = k[0] * v[0] + k[1] * v[1] + k[2] * v[2];
            let kxv = [
                k[1] * v[2] - k[2] * v[1],
                k[2] * v[0] - k[0] * v[2],
                k[0] * v[1] - k[1] * v[0],
            ];
            std::array::from_fn(|i| v[i] * c + kxv[i] * s + k[i] * kv * (1.0 - c))
        };
        let (x, y, z) = (rot(X), rot(Y), rot(Z));
        let at = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|i| o[i] + p[0] * x[i] + p[1] * y[i] + p[2] * z[i])
        };
        let p = |u: f64, v: f64| at([u, v, 0.0]);
        let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
        let toward = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * 0.6)
        };
        let corner = |a: [f64; 3], tip: [f64; 3], b: [f64; 3]| Curve::Nurbs {
            degree: 3,
            points: [a, toward(a, tip), toward(b, tip), b]
                .iter()
                .map(|q| [q[0], q[1], q[2], 1.0])
                .collect(),
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let profile = [
            line(p(rx, 0.0), p(w - rx, 0.0)),
            corner(p(w - rx, 0.0), p(w, 0.0), p(w, ry)),
            line(p(w, ry), p(w, h - ry)),
            corner(p(w, h - ry), p(w, h), p(w - rx, h)),
            line(p(w - rx, h), p(rx, h)),
            corner(p(rx, h), p(0.0, h), p(0.0, h - ry)),
            line(p(0.0, h - ry), p(0.0, ry)),
            corner(p(0.0, ry), p(0.0, 0.0), p(rx, 0.0)),
        ];
        let made = extrude(&profile, z, high, 0.0, DraftCorner::Curvature, true).unwrap();
        let (record, _) = made.to_record().unwrap();
        let (b, _) = Body::from_record(&record, false).unwrap();
        let tool = plane(
            at([0.0, 0.0, high / 2.0]),
            x,
            y,
            [-100.0, 100.0],
            [-100.0, 100.0],
        );
        let (back, front) = split_body(&b, &tool)
            .unwrap()
            .expect("the plane cuts the block");
        valid(&format!("back, turned {turn}"), &back);
        valid(&format!("front, turned {turn}"), &front);
        for part in [&back, &front] {
            assert!(
                rel(volume(part), half) < 1e-9,
                "turned {turn}: {}",
                volume(part)
            );
        }
    }
}

/// tangency-labs/solidcraft#40941: the side of a post r 20 x 40 with a bar r 5 along x at
/// mid-height joined to it, or a hole of that size through it, split by a level plane. Where the
/// plane only touches the bar's or the hole's rim (z = 25 above it, 15 below) the side parts into
/// two as it does a hair higher or lower. The body's area stays.
#[test]
fn a_posts_side_splits_where_the_plane_touches_the_rim_of_a_bar_or_a_hole() {
    rig_fixes();
    let mut wrong = Vec::new();
    let angles = [0.0_f64, 0.6131, std::f64::consts::FRAC_PI_2, 2.5];
    let mut rows = Vec::new();
    for hole in [false, true] {
        for z in [15.0, 25.0] {
            for seam in angles {
                rows.extend(angles.map(|turned| (hole, z, seam, turned, 1.0, 0.0)));
            }
            // far from the origin, larger and smaller
            for (scale, far) in [(1.0, 1000.0), (10.0, 0.0), (0.1, 0.0)] {
                rows.push((hole, z, 0.6131, 0.6131, scale, far));
            }
        }
    }
    for (hole, z, seam, turned, scale, far) in rows {
        let row = format!("hole {hole} z {z} seam {seam} turned {turned} x{scale} at {far}");
        match post_side_split(hole, [20.0, 5.0], 0.0, z, [seam, turned], scale, far) {
            Ok((1, rel)) if rel < 1e-9 => {}
            other => wrong.push(format!("{row}: {other:?}")),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Splits the side of a post of radius `radii[0]` and height 40, its axis at (`far`, `far`),
/// with a bar of radius `radii[1]` along x at (`y`, 20) joined to it, or a hole there, by the
/// plane at height `z`: the faces gained and the area's relative change, or the refusal. The
/// seams lie at `seams` from y (the bar's) and from x (the post's); all is `scale` times as large.
fn post_side_split(
    hole: bool,
    radii: [f64; 2],
    y: f64,
    z: f64,
    seams: [f64; 2],
    scale: f64,
    far: f64,
) -> std::result::Result<(usize, f64), String> {
    let post = crate::make_cylinder([0.0; 3], radii[0] * scale, 40.0 * scale).unwrap();
    let (s, c) = seams[1].sin_cos();
    let at = far * scale;
    let turn = [
        [c, s, 0.0, 0.0],
        [-s, c, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [at, at, 0.0, 1.0],
    ];
    post.transform(&turn).unwrap();
    let reach = 1.5 * radii[0];
    let (from, length) = if hole {
        (-reach, 2.0 * reach)
    } else {
        (0.0, reach)
    };
    let bar = crate::make_cylinder([0.0; 3], radii[1] * scale, length * scale).unwrap();
    let (s, c) = seams[0].sin_cos();
    let along_x = [
        [0.0, c, s, 0.0],
        [0.0, -s, c, 0.0],
        [1.0, 0.0, 0.0, 0.0],
        [at + from * scale, at + y * scale, 20.0 * scale, 1.0],
    ];
    bar.transform(&along_x).unwrap();
    let op = if hole {
        crate::BooleanOp::Subtract
    } else {
        crate::BooleanOp::Union
    };
    let b = crate::boolean::boolean(post, bar, op)
        .map_err(|e| format!("part: {e}"))?
        .ok_or("no part")?;
    let o = kernel_order(&b);
    let faces = o.faces.len();
    let whole = area(&b);
    let reach = [-2.0 * radii[0] * scale, 2.0 * radii[0] * scale];
    let level = |z: f64| plane([at, at, z * scale], X, Y, reach, reach);
    // the side is the one face a plane near the foot parts
    let side = (0..faces)
        .find(|&f| {
            matches!(split_faces(&b, &o, &[f], &[level(2.0)]),
                Ok(Some((r, _))) if kernel_order(&r).faces.len() > faces)
        })
        .ok_or("no side")?;
    let (r, _) = split_faces(&b, &o, &[side], &[level(z)])
        .map_err(|e| e.to_string())?
        .ok_or("not cut")?;
    let report = r.check(crate::CheckLevel::All).unwrap();
    if !report.is_valid() {
        return Err(report.text);
    }
    Ok((kernel_order(&r).faces.len() - faces, rel(area(&r), whole)))
}

/// A cubic spline sheet over `[0, 1]^2`, its rows of control points at (x, z), straight along y
/// from 0 to 10, the first row's inner points `waver` to both sides along x.
fn cubic_sheet(rows: [[f64; 2]; 4], waver: f64) -> Tool {
    let bezier = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let mut points: Vec<Vec<[f64; 3]>> = rows
        .iter()
        .map(|[x, z]| {
            (0..4)
                .map(|j| [*x, f64::from(j) * 10.0 / 3.0, *z])
                .collect()
        })
        .collect();
    points[0][1][0] += waver;
    points[0][2][0] -= waver;
    Tool {
        surface: RecordSurface::Spline {
            u_knots: bezier.clone(),
            v_knots: bezier,
            points,
        },
        domain: [[0.0, 1.0]; 2],
    }
}

/// A sheet from one edge of the cube to the edge across from it, a fit's error off the first,
/// is put on it; over a part of its box it is left alone, as what came back would cover it all
/// (solidcraft#41734).
#[test]
fn a_tool_is_fitted_over_its_whole_box_only() {
    let (c, _) = cube();
    let mut tool = cubic_sheet([[0.0, 10.0], [3.0, 7.0], [6.0, 4.0], [10.0, 0.0]], 1e-3);
    let made = fitted_tool(&tool, &c, 5e-3).unwrap().expect("a hair off");
    let RecordSurface::Spline { points, .. } = &made.surface else {
        panic!("a spline")
    };
    let side: Vec<_> = points[0].iter().collect();
    assert!(
        side.iter()
            .all(|p| p[0].abs() < 1e-6 && (p[2] - 10.0).abs() < 1e-6),
        "{side:?}"
    );
    for part in [[[0.25, 0.75], [0.0, 1.0]], [[0.0, 1.0], [0.0, 0.5]]] {
        tool.domain = part;
        assert!(fitted_tool(&tool, &c, 5e-3).unwrap().is_none(), "{part:?}");
    }
}

/// A sheet that starts at a sharp edge and first runs a hair out of it is past both walls there:
/// put behind one it is past the other again, so it is left alone (solidcraft#41734). At one
/// wall only it is kept behind it.
#[test]
fn a_tool_past_both_walls_of_a_sharp_edge_is_not_fitted() {
    use crate::sweep::{extrude, Curve, DraftCorner};
    let tip = [[0.0, 0.0, 0.0], [20.0, 0.0, 3.5], [20.0, 0.0, -3.5]];
    let lines: Vec<Curve> = (0..3)
        .map(|i| Curve::Line {
            start: tip[i],
            end: tip[(i + 1) % 3],
        })
        .collect();
    let up = [0.0, 1.0, 0.0];
    let wedge = extrude(&lines, up, 10.0, 0.0, DraftCorner::Curvature, true).unwrap();
    let out = cubic_sheet([[0.0, 0.0], [-1e-3, 0.0], [5.0, 0.0], [12.0, 0.0]], 0.0);
    assert!(fitted_tool(&out, &wedge, 1e-3).unwrap().is_none());
    let one = cubic_sheet([[0.0, 0.0], [1e-3, 4e-4], [5.0, 0.0], [12.0, 0.0]], 0.0);
    assert!(fitted_tool(&one, &wedge, 1e-3).unwrap().is_some());
}
