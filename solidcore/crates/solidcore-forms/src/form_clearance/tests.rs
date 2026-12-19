use super::*;
use crate::form_cage::{build, Primitive};
use solidcore_kernel::boolean::api_brep::{boolean_difference, boolean_union};
use solidcore_kernel::curve::curve::Curve;
use solidcore_kernel::geom::axis2_placement::Axis2Placement;
use solidcore_kernel::math::det;
use solidcore_kernel::primitive::api_curves::create_line_segment;
use solidcore_kernel::primitive::api_primitives::{
    create_box, create_cylinder, create_planar_circle, create_plane, create_sphere,
};
use solidcore_kernel::primitive::api_trim_ops::create_planar_faces;
use solidcore_kernel::topology::brep::p5::transform;

const T: f64 = 0.005;

fn want(offset: f64) -> Want {
    Want {
        offset,
        tolerance: T,
    }
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A flat square panel of `spans` x `spans` faces at height `z`, `size` across.
fn panel(size: f64, spans: usize, z: f64) -> ControlCage {
    let made = build(Primitive::Plane, [size; 3], [spans; 3], [0.0; 2], &[]).unwrap();
    ControlCage {
        points: made.points.iter().map(|p| v(p.x, p.y, z)).collect(),
        faces: made.faces,
        ..ControlCage::default()
    }
}

fn ball(size: f64, spans: usize) -> ControlCage {
    let made = build(Primitive::Quadball, [size; 3], [spans; 3], [0.0; 2], &[]).unwrap();
    ControlCage {
        points: made.points,
        faces: made.faces,
        ..ControlCage::default()
    }
}

/// An open tube about Z whose surface has radius `r` at its `n` control rows.
fn tube(n: usize, r: f64, length: f64) -> ControlCage {
    let step = std::f64::consts::TAU / n as f64;
    // a uniform cubic B-spline through a circle's points: controls at r / k
    let k = (4.0 + 2.0 * det::cos(step)) / 6.0;
    let rows = 8;
    let mut cage = ControlCage::default();
    for j in 0..=rows {
        for i in 0..n {
            let a = step * i as f64;
            let z = length * (j as f64 / rows as f64 - 0.5);
            cage.points
                .push(v(r / k * det::cos(a), r / k * det::sin(a), z));
        }
    }
    for j in 0..rows {
        for i in 0..n {
            let next = (i + 1) % n;
            cage.faces.push(vec![
                j * n + i,
                j * n + next,
                (j + 1) * n + next,
                (j + 1) * n + i,
            ]);
        }
    }
    cage
}

fn ask(k: &mut Kernel, b: &mut Brep, cage: &ControlCage, offset: f64) -> Clearance {
    let faces: Vec<usize> = (0..cage.faces.len()).collect();
    clearance(k, b, cage, &faces, want(offset), &mut { MAX_LOOKS }).unwrap()
}

/// A 300 mm plate whose top is z = 0.
fn plate(k: &mut Kernel) -> Brep {
    create_box(k, v(-150.0, -150.0, -20.0), 300.0, 300.0, 20.0).unwrap()
}

fn turned(p: Vec3) -> Vec3 {
    let (c, s) = (det::cos(0.3), det::sin(0.3));
    v(c * p.x - s * p.z, p.y, s * p.x + c * p.z)
}

#[test]
fn a_flat_fit_exactly_at_its_offset_is_kept_on_few_cells() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let found = ask(&mut k, &mut b, &panel(200.0, 4, 0.5), 0.5);
    assert_eq!(found.answer, Answer::Kept);
    assert!(found.cells <= 64, "{found:?}");
    let (distance, _) = found.least.unwrap();
    assert!((distance - 0.5).abs() < 1e-9, "{distance}");
    // a hundredth of a millimetre lower it is not, and the place measured says so
    let found = ask(&mut k, &mut b, &panel(200.0, 4, 0.49), 0.5);
    assert_eq!(found.answer, Answer::Broken);
    assert!((found.least.unwrap().0 - 0.49).abs() < 1e-9);
}

#[test]
fn a_tilted_flat_fit_is_kept_as_a_level_one_is() {
    // Plate and panel turned together by 0.3 rad about Y: no box of either is thin any more, and
    // the fit is the same.
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let mut tilt = Axis2Placement::default();
    tilt.rotate_about_axis(-0.3, Vec3::Y);
    assert!(tilt.x_axis().distance(turned(Vec3::X)) < 1e-12, "{tilt:?}");
    transform(&mut k, &mut b, &tilt, None, false).unwrap();
    for (z, answer) in [(0.5, Answer::Kept), (0.49, Answer::Broken)] {
        let mut cage = panel(200.0, 4, z);
        for p in &mut cage.points {
            *p = turned(*p);
        }
        let found = ask(&mut k, &mut b, &cage, 0.5);
        assert_eq!(found.answer, answer, "{found:?}");
        assert!((found.least.unwrap().0 - z).abs() < 1e-9, "{found:?}");
        assert!(answer == Answer::Broken || found.cells <= 64, "{found:?}");
    }
}

#[test]
fn a_pin_through_a_panel_is_found_however_thin() {
    let mut k = Kernel::default();
    for radius in [2.0, 0.2, 0.02] {
        let pin = create_cylinder(&mut k, v(31.7, 47.3, -5.0), radius, 14.0).unwrap();
        let base = plate(&mut k);
        let mut b = boolean_union(&mut k, base, pin).unwrap();
        let found = ask(&mut k, &mut b, &panel(200.0, 4, 1.0), 1.0);
        assert_eq!(found.answer, Answer::Broken, "radius {radius}");
        assert!(found.cells < 4_000, "radius {radius}: {found:?}");
        // over the pin's top (z = 9) by the offset it is kept
        let found = ask(&mut k, &mut b, &panel(200.0, 4, 10.0), 1.0);
        assert_eq!(found.answer, Answer::Kept, "radius {radius}: {found:?}");
    }
}

#[test]
fn a_ridge_through_a_panel_is_found_however_narrow() {
    let mut k = Kernel::default();
    for width in [0.2, 0.02] {
        let ridge = create_box(&mut k, v(31.7, -20.0, -5.0), width, 30.0, 10.0).unwrap();
        let base = plate(&mut k);
        let mut b = boolean_union(&mut k, base, ridge).unwrap();
        let found = ask(&mut k, &mut b, &panel(200.0, 4, 1.0), 1.0);
        assert_eq!(found.answer, Answer::Broken, "width {width}");
        let found = ask(&mut k, &mut b, &panel(200.0, 4, 6.0), 1.0);
        assert_eq!(found.answer, Answer::Kept, "width {width}: {found:?}");
    }
}

#[test]
fn a_concentric_fit_is_kept_and_a_coarser_one_that_dips_is_not() {
    let mut k = Kernel::default();
    let mut b = create_cylinder(&mut k, v(0.0, 0.0, -50.0), 25.0, 100.0).unwrap();
    // Half way between two control rows the spline's radius is r (23 cos(a/2) + cos(3a/2)) / (24 k)
    // with k = (2 + cos a) / 3: for 24 rows it dips 0.0003 mm below 26, for 10 rows 0.0118.
    let dip = |n: f64| {
        let a = std::f64::consts::TAU / n;
        let k = (2.0 + det::cos(a)) / 3.0;
        26.0 * (1.0 - (23.0 * det::cos(a / 2.0) + det::cos(1.5 * a)) / (24.0 * k))
    };
    assert!(
        dip(24.0) < 5e-4 && dip(10.0) > 0.01,
        "{} {}",
        dip(24.0),
        dip(10.0)
    );
    let found = ask(&mut k, &mut b, &tube(24, 26.0, 96.0), 1.0);
    assert_eq!(found.answer, Answer::Kept, "{found:?}");
    let found = ask(&mut k, &mut b, &tube(10, 26.0, 96.0), 1.0);
    assert_eq!(found.answer, Answer::Broken, "{found:?}");
    let (least, at) = found.least.unwrap();
    assert!((least - (1.0 - dip(10.0))).abs() < 2e-3, "{least}");
    assert!((det::hypot(at.x, at.y) - 25.0 - least).abs() < 1e-6);
}

#[test]
fn a_form_beside_the_rim_of_a_round_end_is_kept() {
    // The end of a cylinder is a disc: its plane goes on past the rim, the face does not. A
    // panel standing 1 mm beside the rim, from below the end to above it, crosses that plane.
    let mut k = Kernel::default();
    let mut b = create_cylinder(&mut k, v(0.0, 0.0, 0.0), 25.0, 40.0).unwrap();
    let mut cage = panel(60.0, 4, 0.0);
    for p in &mut cage.points {
        *p = v(26.0, p.x, 40.0 + p.y);
    }
    let found = ask(&mut k, &mut b, &cage, 1.0);
    assert_eq!(found.answer, Answer::Kept, "{found:?}");
    assert!(found.cells < 3_000, "{found:?}");
    // and half a millimetre nearer it is not
    for p in &mut cage.points {
        p.x = 25.5;
    }
    let found = ask(&mut k, &mut b, &cage, 1.0);
    assert_eq!(found.answer, Answer::Broken);
}

/// A body with a face that has no loops is not judged. A plate and, 40 mm over it, a ball of
/// radius 20 about (0, 0, 60). A panel half a millimetre over the ball's top is asked for 1 mm:
/// broken, 0.5 mm measured; half way between plate and ball, 20 mm from either, kept. Then the
/// ball's one face loses its loop, as a whole sphere may come without one. The classifier answers
/// "unknown" for every point of such a face, and the kernel's own measure does not see it (it
/// measures the plate, 80.5 mm below). Taken for "off the face" the ball was left out of the
/// target, and the panel over it was "kept". Now neither panel is judged, and no look is spent.
#[test]
fn a_body_with_a_face_without_loops_is_not_judged() {
    use solidcore_kernel::surface::implicit::AnalyticSupport;
    use solidcore_kernel::topology::face::{p1::remove_loop, p2::loops};
    let mut k = Kernel::default();
    let base = plate(&mut k);
    let ball = create_sphere(&mut k, v(0.0, 0.0, 60.0), 20.0).unwrap();
    let mut b = boolean_union(&mut k, base, ball).unwrap();
    let over = |z: f64| panel(6.0, 4, z);
    let all: Vec<usize> = (0..16).collect();
    let near = clearance(&mut k, &mut b, &over(80.5), &all, want(1.0), &mut 3000).unwrap();
    assert_eq!(near.answer, Answer::Broken, "{near:?}");
    // (a place x and y beside the top is farther by (x^2 + y^2) / 41: 0.001 at 0.2 mm)
    assert!((near.least.unwrap().0 - 0.5).abs() < 1e-3, "{near:?}");
    let between = clearance(&mut k, &mut b, &over(20.0), &all, want(1.0), &mut 3000).unwrap();
    assert_eq!(between.answer, Answer::Kept, "{between:?}");
    let mut whole = 0;
    for f in b.face_list().to_vec() {
        let surface = b.face(f).unwrap().surface.as_ref().unwrap();
        if !matches!(
            AnalyticSupport::of(surface),
            Some(AnalyticSupport::Plane { .. })
        ) {
            for l in loops(&b, f, false, None).unwrap() {
                remove_loop(&mut b, f, l).unwrap();
            }
            whole += 1;
        }
    }
    assert_eq!((b.face_list().len(), whole), (7, 1));
    for z in [80.5, 20.0] {
        let mut looks = 3000;
        let found = clearance(&mut k, &mut b, &over(z), &all, want(1.0), &mut looks).unwrap();
        assert_eq!(
            (found.answer, found.least, looks),
            (Answer::Unproven(Why::TargetSurface), None, 3000),
            "{z}"
        );
    }
}

/// A stop reaches the walks of the target's tree where no solve would ask for it: a look at a
/// cell half a metre from a plate (its box alone proves every node clear) and the nearest point
/// seen from there both end as cancelled, and so does making the tree.
#[test]
fn the_walks_of_the_targets_tree_end_when_stopped() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let mut target = Target::new(&k, &mut b, Vec3::ZERO).unwrap().unwrap();
    let all = target.all();
    let far = [v(0.0, 0.0, 500.0), v(1.0, 0.0, 500.0), v(0.0, 1.0, 501.0)];
    let clear = target.not_clear(&k, &mut b, (&far, 0.0, 0.0), &all, (1.0, 0.01));
    assert!(clear.unwrap().is_empty());
    assert!(target.seen(&k, &mut b, far[0], 1e-6).unwrap().is_some());
    let token = solidcore_kernel::CancelToken::default();
    token.cancel();
    k.set_cancel_token(token);
    let stopped = target.not_clear(&k, &mut b, (&far, 0.0, 0.0), &all, (1.0, 0.01));
    assert!(stopped.unwrap_err().is_cancelled());
    let stopped = target.seen(&k, &mut b, far[0], 1e-6);
    assert!(stopped.unwrap_err().is_cancelled());
    assert!(Target::new(&k, &mut b, Vec3::ZERO)
        .unwrap_err()
        .is_cancelled());
}

#[test]
fn a_form_leaning_over_a_round_edge_is_kept_at_its_offset() {
    // A rod of radius 10 cut off square and at a slant: round the edge the trim curves of both
    // faces bend, and the rod's face has weights other than 1. The rod is convex, so a flat panel
    // square to the sum of both faces' normals at a point of the edge is nearest there.
    for tilt in [0.0, 0.5] {
        let mut k = Kernel::default();
        let rod = create_cylinder(&mut k, v(0.0, 0.0, -20.0), 10.0, 40.0).unwrap();
        let mut off = create_box(&mut k, v(-50.0, -50.0, 5.0), 100.0, 100.0, 100.0).unwrap();
        let mut turn = Axis2Placement::default();
        turn.rotate_about_axis(tilt, Vec3::Y);
        transform(&mut k, &mut off, &turn, None, false).unwrap();
        let cut = turn.z_axis();
        let mut b = boolean_difference(&mut k, rod, off).unwrap();
        for angle in [0.2, 1.0, 1.9, 3.4, 5.5] {
            let out = v(det::cos(angle), det::sin(angle), 0.0);
            let edge = out * 10.0 + Vec3::Z * ((5.0 - 10.0 * out.dot(cut)) / cut.z);
            let normal = (out + cut).normalized().unwrap();
            let along = normal.cross(Vec3::X).normalized().unwrap();
            let up = normal.cross(along);
            for (distance, answer) in [(2.0, Answer::Kept), (1.99, Answer::Broken)] {
                let mut cage = panel(20.0, 4, 0.0);
                for p in &mut cage.points {
                    *p = edge + normal * distance + along * p.x + up * p.y;
                }
                let found = ask(&mut k, &mut b, &cage, 2.0);
                assert_eq!(found.answer, answer, "{tilt} {angle}: {found:?}");
                let least = found.least.unwrap().0;
                assert!((least - distance).abs() < 1e-3, "{tilt} {angle}: {found:?}");
                assert!(found.cells < 1_000, "{tilt} {angle}: {found:?}");
            }
        }
    }
}

#[test]
fn the_rim_of_a_single_round_sheet_is_seen() {
    // A disc of radius 25 in z = 0, one face and nothing else at its rim. A panel standing beside
    // it crosses its plane; the middles of the panel's own faces are 7.5 mm and more off it. By
    // hand the panel's surface is x - 25 from the rim where it passes y = z = 0.
    let mut k = Kernel::default();
    let mut b = create_planar_circle(&mut k, Vec3::ZERO, 25.0).unwrap();
    assert_eq!(b.face_list().len(), 1);
    // At 1.4 the pieces at the place are crossed by an arc that begins and ends beyond them.
    for (x, angle, answer) in [
        (26.0, 0.0, Answer::Kept),
        (26.0, 1.4, Answer::Kept),
        (25.98, 0.0, Answer::Broken),
        (25.3, 0.0, Answer::Broken),
    ] {
        let out = v(det::cos(angle), det::sin(angle), 0.0);
        let mut cage = panel(60.0, 4, 0.0);
        for p in &mut cage.points {
            *p = out * x + Vec3::Z.cross(out) * p.x + Vec3::Z * p.y;
        }
        let found = ask(&mut k, &mut b, &cage, 1.0);
        assert_eq!(found.answer, answer, "{x} {angle}: {found:?}");
        assert!(found.cells < 1_000, "{x} {angle}: {found:?}");
    }
    // lying over the rim, 1 mm up and 0.9 mm up
    for (z, answer) in [(1.0, Answer::Kept), (0.9, Answer::Broken)] {
        let mut cage = panel(10.0, 4, z);
        for p in &mut cage.points {
            p.x += 24.0;
        }
        let found = ask(&mut k, &mut b, &cage, 1.0);
        assert_eq!(found.answer, answer, "z {z}: {found:?}");
    }
}

#[test]
fn the_corner_of_a_trimmed_face_is_seen_to_a_hair() {
    // A square sheet with a corner at (10, 10, 0), and a flat panel square to (1, 1, 1) off it. By
    // hand the corner is the sheet's nearest point and the panel's distance is `d`.
    let mut k = Kernel::default();
    let ends =
        [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)].map(|(x, y)| v(x, y, 0.0));
    let sides = ends.iter().zip(ends.iter().cycle().skip(1));
    let sides: Vec<Curve> = sides
        .map(|(&a, &b)| create_line_segment(a, b).unwrap().into())
        .collect();
    let mut b = create_planar_faces(&mut k, &sides).unwrap();
    let out = v(1.0, 1.0, 1.0).normalized().unwrap();
    let along = v(1.0, -1.0, 0.0).normalized().unwrap();
    for (d, answer) in [
        (1.0, Answer::Kept),
        (0.9955, Answer::Kept),
        (0.9951, Answer::Kept),
        (0.9949, Answer::Broken),
    ] {
        let mut cage = panel(6.0, 3, 0.0);
        for p in &mut cage.points {
            *p =
                v(10.0, 10.0, 0.0) + out * d + along * (p.x + 0.3) + out.cross(along) * (p.y + 0.2);
        }
        let found = ask(&mut k, &mut b, &cage, 1.0);
        assert_eq!(found.answer, answer, "{d}: {found:?}");
        assert!(found.cells < 1_000, "{d}: {found:?}");
    }
}

#[test]
fn the_edge_of_a_hole_is_seen_and_its_middle_is_not() {
    // A plate with a hole of radius 20: a small panel lying in the hole, level with the plate,
    // is clear of it by the distance to the hole's edge; one that reaches over the edge is not.
    let mut k = Kernel::default();
    let drill = create_cylinder(&mut k, v(0.0, 0.0, -30.0), 20.0, 60.0).unwrap();
    let base = plate(&mut k);
    let mut b = boolean_difference(&mut k, base, drill).unwrap();
    // a 4 x 4 panel 20 mm across: its limit surface's corner is at most 10 sqrt 2 = 14.14 out
    let found = ask(&mut k, &mut b, &panel(20.0, 4, -10.0), 5.0);
    assert_eq!(found.answer, Answer::Kept, "{found:?}");
    let found = ask(&mut k, &mut b, &panel(20.0, 4, -10.0), 7.5);
    assert_eq!(found.answer, Answer::Broken, "{found:?}");
    let found = ask(&mut k, &mut b, &panel(60.0, 4, 0.0), 1.0);
    assert_eq!(found.answer, Answer::Broken, "{found:?}");
    // wholly in the plate's material beside the hole: far from every face, on the wrong side
    let mut inside = panel(20.0, 2, -10.0);
    for p in &mut inside.points {
        p.x += 80.0;
    }
    let found = ask(&mut k, &mut b, &inside, 5.0);
    assert_eq!(found.answer, Answer::Broken, "{found:?}");
    assert!((found.least.unwrap().0 + 10.0).abs() < 1e-6);
}

#[test]
fn a_negative_offset_is_kept_only_deep_enough_inside() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    for (z, offset, answer) in [
        (-5.0, -5.0, Answer::Kept),
        (-5.0, -5.01, Answer::Broken),
        (-5.0, 5.0, Answer::Broken),
        (5.0, -5.0, Answer::Broken),
        (-16.0, -5.0, Answer::Broken),
        (-0.001, -0.001, Answer::Kept),
        (0.006, -0.0, Answer::Kept),
    ] {
        let found = ask(&mut k, &mut b, &panel(200.0, 4, z), offset);
        assert_eq!(found.answer, answer, "z {z} offset {offset}: {found:?}");
    }
}

#[test]
fn at_no_offset_a_form_may_touch_and_not_cut_in() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    for (z, answer) in [
        (0.0, Answer::Kept),
        (-0.004, Answer::Kept),
        (-0.006, Answer::Broken),
        (3.0, Answer::Kept),
        (-9.0, Answer::Broken),
    ] {
        let found = ask(&mut k, &mut b, &panel(200.0, 4, z), 0.0);
        assert_eq!(found.answer, answer, "z {z}: {found:?}");
    }
    let mut b = create_cylinder(&mut k, v(0.0, 0.0, -50.0), 25.0, 100.0).unwrap();
    let found = ask(&mut k, &mut b, &tube(24, 25.0, 96.0), 0.0);
    assert_eq!(found.answer, Answer::Kept, "{found:?}");
    let found = ask(&mut k, &mut b, &tube(10, 25.0, 96.0), 0.0);
    assert_eq!(found.answer, Answer::Broken, "{found:?}");
}

#[test]
fn a_sheet_keeps_a_distance_and_has_no_side() {
    let mut k = Kernel::default();
    let mut b = create_plane(&mut k, v(-50.0, -50.0, 0.0), 100.0, 100.0).unwrap();
    for (z, offset, answer) in [
        (1.0, 1.0, Answer::Kept),
        (-1.0, 1.0, Answer::Kept),
        (0.9, 1.0, Answer::Broken),
        (0.0, 0.0, Answer::Unproven(Why::Sheet)),
    ] {
        let found = ask(&mut k, &mut b, &panel(60.0, 4, z), offset);
        assert_eq!(found.answer, answer, "z {z}: {found:?}");
    }
}

/// The surface's smallest distance from a body by the body's own formula, on the limits of the
/// middles of every cell down to `halvings` halvings of each face.
fn densest(cage: &ControlCage, halvings: usize, distance: impl Fn(Vec3) -> f64) -> f64 {
    let links = cage.links().unwrap();
    let mut cells: Vec<Cell> = (0..cage.faces.len())
        .map(|f| Cell::of_face(cage, &links, f).unwrap())
        .collect();
    let mut least = f64::INFINITY;
    for _ in 0..halvings {
        for cell in &cells {
            least = least.min(distance(cell.centre().unwrap()));
        }
        cells = cells
            .iter()
            .flat_map(|c| c.split(1e-9).unwrap())
            .map(|(_, c)| c)
            .collect();
    }
    least
}

#[test]
fn round_a_sphere_extraordinary_points_are_decided_to_a_hair() {
    let mut k = Kernel::default();
    let mut b = create_sphere(&mut k, Vec3::ZERO, 20.0).unwrap();
    let cage = ball(50.0, 3);
    let least = densest(&cage, 7, |x| x.length() - 20.0);
    assert!(least > 1.0);
    let found = ask(&mut k, &mut b, &cage, least + T - 0.003);
    assert_eq!(found.answer, Answer::Kept, "{least} {found:?}");
    let found = ask(&mut k, &mut b, &cage, least + T + 1e-4);
    assert_eq!(found.answer, Answer::Broken, "{least} {found:?}");
}

fn box_distance(p: Vec3, half: f64) -> f64 {
    let over = p.to_array().map(|x| x.abs() - half);
    let outside: f64 = over.iter().map(|o| o.max(0.0) * o.max(0.0)).sum();
    if outside > 0.0 {
        outside.sqrt()
    } else {
        over.into_iter().fold(f64::NEG_INFINITY, f64::max)
    }
}

/// Bumpy Forms round a box, with and without creases: asked for a hair more than the smallest
/// distance a dense look finds, none is kept; asked for a little less, most are.
#[test]
fn whatever_is_kept_holds_on_a_dense_look_at_the_form() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, v(-10.0, -10.0, -10.0), 20.0, 20.0, 20.0).unwrap();
    let mut state = 12345_u64;
    let mut random = move || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as f64 / f64::from(1_u32 << 31) - 0.5
    };
    let (mut kept, mut asked) = (0, 0);
    for round in 0..24 {
        let mut cage = ball(52.0, 2 + round % 2);
        for p in &mut cage.points {
            *p += v(random(), random(), random()) * 3.0;
        }
        if round % 3 == 0 {
            let edges: Vec<[usize; 2]> = cage
                .faces
                .iter()
                .map(|f| [f[0].min(f[1]), f[0].max(f[1])])
                .collect();
            for (edge, sharpness) in edges.into_iter().zip([10.0, 2.5, 0.6, 10.0]) {
                cage.edges.insert(edge, sharpness);
            }
            cage.vertices.insert(1, 10.0);
        }
        let least = densest(&cage, 6, |x| box_distance(x, 10.0));
        if least < 0.1 {
            continue;
        }
        let more = ask(&mut k, &mut b, &cage, least + T + 1e-4);
        assert_ne!(more.answer, Answer::Kept, "round {round}: {least} {more:?}");
        let less = ask(&mut k, &mut b, &cage, least + T - 0.02);
        asked += 1;
        kept += usize::from(less.answer == Answer::Kept);
    }
    assert!(asked >= 12 && kept * 10 >= asked * 8, "{kept} of {asked}");
}

/// A cylinder of radius 10 and height 24 about Z with a hole of radius 4 about X through it.
fn crossed(k: &mut Kernel) -> Brep {
    let rod = create_cylinder(k, v(0.0, 0.0, -12.0), 10.0, 24.0).unwrap();
    let mut along = Axis2Placement::default();
    along.rotate_about_axis(std::f64::consts::FRAC_PI_2, Vec3::Y);
    assert!((along.z_axis().x.abs() - 1.0).abs() < 1e-12);
    let mut drill = create_cylinder(k, v(0.0, 0.0, -20.0), 4.0, 40.0).unwrap();
    transform(k, &mut drill, &along, None, false).unwrap();
    boolean_difference(k, rod, drill).unwrap()
}

/// The signed distance from that body: the nearest of its faces' own nearest points that are on
/// it and of the two curves the hole leaves, each searched finely; inside by its definition.
fn crossed_distance(p: Vec3) -> f64 {
    let on = |q: Vec3, slack: f64| {
        det::hypot(q.x, q.y) <= 10.0 + slack
            && q.z.abs() <= 12.0 + slack
            && det::hypot(q.y, q.z) >= 4.0 - slack
    };
    let mut feet = Vec::new();
    let across = det::hypot(p.x, p.y).max(1e-300);
    let z = p.z.clamp(-12.0, 12.0);
    feet.push(v(10.0 * p.x / across, 10.0 * p.y / across, z));
    let shrink = (10.0 / across).min(1.0);
    feet.push(v(p.x * shrink, p.y * shrink, 12.0));
    feet.push(v(p.x * shrink, p.y * shrink, -12.0));
    let from_x = det::hypot(p.y, p.z).max(1e-300);
    let (y, z) = (4.0 * p.y / from_x, 4.0 * p.z / from_x);
    let end = (100.0 - y * y).sqrt();
    feet.push(v(p.x.max(-end).min(end), y, z));
    feet.retain(|&q| on(q, 1e-9));
    for side in [-1.0, 1.0] {
        let rim = |a: f64| {
            let y = 4.0 * det::cos(a);
            v(side * (100.0 - y * y).sqrt(), y, 4.0 * det::sin(a))
        };
        let step = std::f64::consts::TAU / 64.0;
        let start = (0..64)
            .map(|i| step * f64::from(i))
            .min_by(|&a, &b| p.distance(rim(a)).total_cmp(&p.distance(rim(b))))
            .unwrap();
        let (mut low, mut high) = (start - step, start + step);
        for _ in 0..60 {
            let (a, b) = (low + 0.4 * (high - low), low + 0.6 * (high - low));
            if p.distance(rim(a)) < p.distance(rim(b)) {
                high = b;
            } else {
                low = a;
            }
        }
        feet.push(rim(0.5 * (low + high)));
    }
    let distance = feet
        .into_iter()
        .map(|q| p.distance(q))
        .fold(f64::INFINITY, f64::min);
    if on(p, 0.0) {
        -distance
    } else {
        distance
    }
}

/// Trims on curved faces: the rod's side is cut by the hole's rim, the hole's wall by the rod.
#[test]
fn round_a_drilled_rod_whatever_is_kept_holds() {
    let mut k = Kernel::default();
    let mut b = crossed(&mut k);
    assert_eq!(b.face_list().len(), 4);
    for (spans, stretch) in [(2, 1.0), (3, 1.2), (4, 0.95)] {
        // (the rod's edge is 15.6 mm from its middle; a 44 mm ball's surface stays outside it)
        let mut cage = ball(44.0, spans);
        for (i, p) in cage.points.iter_mut().enumerate() {
            *p = v(p.x, p.y * stretch, p.z) * (1.0 + 0.01 * ((i * 5 % 7) as f64 - 3.0));
        }
        // and a Form through the hole: thin, along X
        let mut pin = cage.clone();
        for p in &mut pin.points {
            *p = v(p.x * 1.5, p.y * 0.12, p.z * 0.12);
        }
        for form in [cage, pin] {
            let least = densest(&form, 9 - spans / 2, crossed_distance);
            assert!(least > 0.3, "{least}");
            let more = ask(&mut k, &mut b, &form, least + T + 1e-4);
            assert_eq!(more.answer, Answer::Broken, "{least} {more:?}");
            let less = ask(&mut k, &mut b, &form, least + T - 0.02);
            assert_eq!(less.answer, Answer::Kept, "{least} {less:?}");
        }
    }
    // a Form in the wall of the hole, level with nothing: through material and air
    let mut through = ball(6.0, 2);
    for p in &mut through.points {
        p.z += 5.0;
    }
    let found = ask(&mut k, &mut b, &through, 0.1);
    assert_eq!(found.answer, Answer::Broken, "{found:?}");
}

#[test]
fn what_the_controls_and_the_body_may_be_off_is_taken_off_the_proof() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let mut cage = panel(200.0, 4, 0.5);
    // control points known to 0.004 mm leave the fit within its 0.005, to 0.006 they do not
    for (error, kept) in [(0.004, true), (0.006, false)] {
        cage.error = error;
        let found = ask(&mut k, &mut b, &cage, 0.5);
        assert_eq!(found.answer == Answer::Kept, kept, "{error}: {found:?}");
        assert_ne!(found.answer, Answer::Broken);
    }
    cage.error = 0.0;
    // two faces may be parted by twice an edge's tolerance: 0.3 mm leaves a gap of 0.6, wider
    // than the 0.495 proved; 0.2 mm does not
    let edge = b.edge_list()[0];
    for (tolerance, answer) in [
        (0.2, Answer::Kept),
        (0.3, Answer::Unproven(Why::TargetTolerance)),
    ] {
        b.edge_mut(edge).unwrap().tolerance = tolerance;
        let found = ask(&mut k, &mut b, &cage, 0.5);
        assert_eq!(found.answer, answer, "{tolerance}: {found:?}");
    }
}

/// What is proved of a shadow is at least what is asked of the surface: the distance proved less
/// the farthest a point of it was moved is the offset less the tolerance or more.
#[test]
fn a_shadow_is_held_to_the_offset_it_stands_for() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let target = Target::new(&k, &mut b, Vec3::ZERO).unwrap().unwrap();
    for offset in [0.0, 0.001, 0.004, 0.005, 0.00501, 1.0, -0.001, -0.004, -2.0] {
        let goal = Goal::new(want(offset), &target).unwrap();
        assert!(
            goal.floor - goal.shift >= f64::abs(offset) - T - 1e-15,
            "{offset} {goal:?}"
        );
        assert!(
            goal.floor > 2.0 * target.tolerance && goal.shift < T,
            "{offset} {goal:?}"
        );
        assert!(goal.aim > goal.floor, "{offset} {goal:?}");
        assert_eq!(
            goal.shift > 0.0,
            f64::abs(offset) < 0.00502,
            "{offset} {goal:?}"
        );
        assert_eq!(goal.side, if offset < 0.0 { -1.0 } else { 1.0 });
    }
}

#[test]
fn far_from_every_face_the_side_still_decides() {
    // (asked of the last step alone: before it a look at each face's middle has told the same)
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    for (z, offset, right) in [
        (5.0, 2.0, true),
        (-10.0, 2.0, false),
        (-10.0, -2.0, true),
        (5.0, -2.0, false),
    ] {
        let mut cage = panel(40.0, 2, 5.0);
        let second = panel(40.0, 2, z);
        // two panels apart from each other: one above the plate, one at z
        let first = cage.points.len();
        cage.points
            .extend(second.points.iter().map(|&p| p + Vec3::X * 60.0));
        cage.faces.extend(
            second
                .faces
                .iter()
                .map(|f| f.iter().map(|i| i + first).collect()),
        );
        let faces: Vec<usize> = if offset < 0.0 {
            (4..8).collect()
        } else {
            (0..8).collect()
        };
        let target = Target::new(&k, &mut b, Vec3::ZERO).unwrap().unwrap();
        let goal = Goal::new(want(offset), &target).unwrap();
        let links = cage.links().unwrap();
        assert_eq!(links.parts(&faces).len(), if offset < 0.0 { 1 } else { 2 });
        let looks = &mut { MAX_LOOKS };
        let mut work = Work::new(&mut k, &mut b, target, goal, looks);
        let found = work.on_its_side(&cage, &links, &faces).unwrap();
        assert_eq!(found, Some(right), "z {z} offset {offset}");
    }
}

#[test]
fn the_answers_about_an_edit_share_one_number_of_looks() {
    // A panel exactly at its offset needs a look at each of its 16 faces. An answer takes at most
    // half of the looks left, and is unproven where that is too few.
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let cage = panel(200.0, 4, 0.5);
    let all: Vec<usize> = (0..cage.faces.len()).collect();
    let mut looks = 20;
    for left in [10, 5, 3, 2, 1, 1] {
        let found = clearance(&mut k, &mut b, &cage, &all, want(0.5), &mut looks).unwrap();
        assert_eq!(found.answer, Answer::Unproven(Why::WorkLimit), "{found:?}");
        assert_eq!(looks, left, "{found:?}");
    }
    // where it is enough, what is left over is for the next answer
    looks = 2_000;
    let found = clearance(&mut k, &mut b, &cage, &all, want(0.5), &mut looks).unwrap();
    assert_eq!(found.answer, Answer::Kept, "{found:?}");
    assert!((1_000..=1_984).contains(&looks), "{looks}");
}

#[test]
fn a_coarse_look_leaves_half_of_the_works_looks() {
    // A panel of 64 faces exactly at its offset, a look a face. Of 40 looks 20 are this work's; a
    // coarse look takes 10 of them, the next 5 of the 10 left, and a full one what is there.
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let cage = panel(200.0, 8, 0.5);
    let all: Vec<usize> = (0..cage.faces.len()).collect();
    let links = cage.links().unwrap();
    let target = Target::new(&k, &mut b, Vec3::ZERO).unwrap().unwrap();
    let goal = Goal::new(want(0.5), &target).unwrap();
    let mut looks = 40;
    let mut work = Work::new(&mut k, &mut b, target, goal, &mut looks);
    for (depth, left) in [(Depth::Coarse, 30), (Depth::Coarse, 25), (Depth::Full, 20)] {
        let exam = work.examine(&cage, &links, &all, depth, None).unwrap();
        assert!(!exam.clear && *work.looks == left, "{left}: {}", work.looks);
    }
}

#[test]
fn a_cancelled_look_and_hostile_input_are_errors() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let cage = panel(200.0, 4, 1.0);
    let looks = &mut { MAX_LOOKS };
    for bad in [
        Want {
            offset: f64::NAN,
            ..want(1.0)
        },
        Want {
            tolerance: 0.0,
            ..want(1.0)
        },
    ] {
        assert!(
            clearance(&mut k, &mut b, &cage, &[0], bad, looks).is_err(),
            "{bad:?}"
        );
    }
    assert!(clearance(&mut k, &mut b, &cage, &[999], want(1.0), looks).is_err());
    let token = solidcore_kernel::CancelToken::default();
    token.cancel();
    k.set_cancel_token(token);
    let stopped = clearance(&mut k, &mut b, &cage, &[0], want(1.0), looks);
    assert!(stopped.unwrap_err().is_cancelled());
}

#[test]
fn a_request_is_refused_before_anything_is_left_unproved() {
    // At no offset a sheet has no side to keep to: not proved, whatever the surface. A face the
    // cage does not have and an offset that is none are refused all the same.
    let mut k = Kernel::default();
    let mut b = create_plane(&mut k, v(-50.0, -50.0, 0.0), 100.0, 100.0).unwrap();
    let cage = panel(60.0, 4, 0.0);
    let looks = &mut { MAX_LOOKS };
    let found = clearance(&mut k, &mut b, &cage, &[0], want(0.0), looks).unwrap();
    assert_eq!(found.answer, Answer::Unproven(Why::Sheet));
    assert!(clearance(&mut k, &mut b, &cage, &[999], want(0.0), looks).is_err());
    let none = Want {
        offset: f64::NAN,
        ..want(0.0)
    };
    assert!(clearance(&mut k, &mut b, &cage, &[0], none, looks).is_err());
    // So is a crease whose sharpness is none or over 10 (it was looked at only after the
    // answers that leave the request unproved, so on this sheet it was never refused).
    for sharpness in [f64::NAN, 11.0, -1.0] {
        let mut creased = cage.clone();
        creased.edges.insert([0, 1], sharpness);
        assert!(
            clearance(&mut k, &mut b, &creased, &[0], want(0.0), looks).is_err(),
            "edge {sharpness}"
        );
        let mut creased = cage.clone();
        creased.vertices.insert(0, sharpness);
        assert!(
            clearance(&mut k, &mut b, &creased, &[0], want(0.0), looks).is_err(),
            "vertex {sharpness}"
        );
    }
    // A sharpness of 10, the most there is, is no reason to refuse.
    let mut creased = cage.clone();
    creased.edges.insert([0, 1], 10.0);
    let found = clearance(&mut k, &mut b, &creased, &[0], want(0.0), looks).unwrap();
    assert_eq!(found.answer, Answer::Unproven(Why::Sheet));
}

#[test]
fn the_lowest_places_of_a_coarse_look_leave_the_full_look_its_looks() {
    // The panel of 16 faces exactly at its offset, a look a face, on 20 looks: 10 are this
    // answer's. The coarse look takes 5 of them and compares 5 cells. Cutting round its lowest
    // places then takes 2 of the 5 left (it took all 5), and the full look compares 3 cells more
    // (it compared none): 8 cells in all.
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let cage = panel(200.0, 4, 0.5);
    let all: Vec<usize> = (0..cage.faces.len()).collect();
    let mut looks = 20;
    let found = clearance(&mut k, &mut b, &cage, &all, want(0.5), &mut looks).unwrap();
    assert_eq!(found.answer, Answer::Unproven(Why::WorkLimit), "{found:?}");
    assert_eq!((found.cells, looks), (8, 10), "{found:?}");
}

#[test]
fn a_place_within_the_control_points_error_of_the_offset_is_not_broken() {
    // 0.5 mm less the tolerance is 0.495. A panel stored at 0.494 whose control points are known
    // to 0.002 mm may be at 0.496: nothing measured says that it is too low, and nothing proves
    // that it is not. Stored at 0.49 it is at most at 0.49 + sqrt(3) 0.002 = 0.4935: broken.
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    for (z, broken) in [(0.494, false), (0.49, true)] {
        let mut cage = panel(200.0, 4, z);
        cage.error = 0.002;
        let found = ask(&mut k, &mut b, &cage, 0.5);
        assert_eq!(found.answer == Answer::Broken, broken, "{z}: {found:?}");
        assert_ne!(found.answer, Answer::Kept, "{z}: {found:?}");
        assert!((found.least.unwrap().0 - z).abs() < 1e-9, "{z}: {found:?}");
    }
}

#[test]
fn a_place_whose_side_is_not_decided_is_broken_only_where_either_side_is() {
    // Within the body's tolerance of a face the classification does not say which side a point
    // is on; its distance is measured all the same. Asked to stay half that tolerance outside
    // (the offset is the tolerance asked and that half), a panel 0.7 of it above the plate is
    // not broken if it is outside, and nothing says that it is not. At 0.3 it is too low on
    // either side.
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let target = Target::new(&k, &mut b, Vec3::ZERO).unwrap().unwrap();
    let tolerance = target.tolerance;
    assert!(tolerance > 0.0 && tolerance < 1e-3, "{tolerance}");
    for (z, broken) in [(0.7 * tolerance, false), (0.3 * tolerance, true)] {
        let found = ask(&mut k, &mut b, &panel(200.0, 4, z), T + 0.5 * tolerance);
        assert_eq!(found.answer == Answer::Broken, broken, "{z}: {found:?}");
    }
}
