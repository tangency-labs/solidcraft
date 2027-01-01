//! The walls of the housing in `hollow`'s tests, which narrow upwards by 3°, and a block whose
//! upright corners are rounded to 6 mm at the bottom: drafted, they are cones.

use super::*;
use crate::hollow::tests::{EMPTY, Housing, UP, add};
use crate::shell::tests::{Made, TOL, arc, back, p};

/// The block of 60 × 40 × 20 mm with its sides in by `tan` of the height from `level` up, and its
/// corners, in one piece or two halves, rounded to 6 mm there.
fn rounded(tan: f64, level: f64, halves: bool) -> Shell {
    let (r, half_angle) = (6.0, tan.det_atan());
    let by = |z: f64| (z - level) * tan;
    let (x, y) = (p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0));
    // Counter-clockwise from above, each corner after the wall that runs to it.
    let centres = [
        p(r, r, 0.0),
        p(60.0 - r, r, 0.0),
        p(60.0 - r, 40.0 - r, 0.0),
        p(r, 40.0 - r, 0.0),
    ];
    let parts: &[[f64; 2]] = if halves {
        &[[0.0, 30.0], [30.0, 60.0]]
    } else {
        &[[0.0, 90.0]]
    };
    let corner = |k: usize, z: f64| -> Vec<Vec<Vec3>> {
        let turn = 180.0 + 90.0 * k as f64;
        let piece =
            |[from, on]: &[f64; 2]| arc(centres[k] + UP * z, x, y, r - by(z), [turn + from, *on]);
        parts.iter().map(piece).collect()
    };
    let between = |k: usize, z: f64| {
        let (a, b) = (corner(k, z), corner((k + 1) % 4, z));
        let (a, b) = (*a.last().unwrap().last().unwrap(), b[0][0]);
        vec![a, a.lerp(b, 0.5), b]
    };
    let ring = |z: f64| -> Vec<Vec<Vec3>> {
        (0..4)
            .flat_map(|k| corner(k, z).into_iter().chain([between(k, z)]))
            .collect()
    };
    let mut made = Made::default();
    made.flat(UP * -1.0, vec![back(ring(0.0))]);
    made.flat(UP, vec![ring(20.0)]);
    let out = [p(0.0, -1.0, 0.0), x, y, p(-1.0, 0.0, 0.0)];
    for (k, out) in out.iter().enumerate() {
        let (low, high) = (between(k, 0.0), between(k, 20.0));
        add(
            &mut made,
            *out * half_angle.det_cos() + UP * half_angle.det_sin(),
            &[low[0], low[2], high[2], high[0]],
        );
        let apex = centres[k] + UP * (level + r / tan);
        let cone = Shape::Cone {
            apex,
            axis: UP * -1.0,
            half_angle,
            outward: true,
        };
        for (low, high) in corner(k, 0.0).into_iter().zip(corner(k, 20.0)) {
            let line = |a: Vec3, b: Vec3| vec![a, a.lerp(b, 0.5), b];
            let (a, b) = (low[0], low[low.len() - 1]);
            let (c, d) = (high[0], high[high.len() - 1]);
            let on = low[0].dist(low[1]) * (low.len() - 1) as f64;
            let area = on * 20.0;
            made.round(
                cone,
                area,
                vec![vec![
                    low,
                    line(b, d),
                    back(vec![high]).remove(0),
                    line(c, a),
                ]],
            );
        }
    }
    made.shell()
}

fn one(shell: &Shell) -> Leaning {
    let found = leaning(shell, &TOL);
    assert_eq!(found.len(), 1, "{found:?}");
    found.into_iter().next().unwrap()
}

/// The area the outline at the end `end` is round, and how many lines and arcs it has.
fn outlined(shell: &Shell, of: &Leaning, end: usize) -> (f64, [usize; 2]) {
    let (on, region) = of.outline(shell, end, &TOL).unwrap();
    assert!((on.origin.z - of.at[end]).abs() < 1e-9 && region.holes.is_empty());
    let segs = &region.outer.segs;
    let arcs = segs
        .iter()
        .filter(|s| matches!(s, Seg2::Arc { .. }))
        .count();
    let area = segs.iter().map(|s| match s {
        Seg2::Line { a, b } => 0.5 * a.cross(*b),
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let at = |a: f64| *center + Vec2::new(a.det_cos(), a.det_sin()) * *radius;
            0.5 * (at(*start).cross(at(start + sweep))
                + radius * radius * (sweep - sweep.det_sin()))
        }
        other => panic!("{other:?}"),
    });
    (area.sum(), [segs.len() - arcs, arcs])
}

/// 60 × 40 mm at the bottom are round values, what is left of them at the top is not.
#[test]
fn walls_that_narrow_lean_between_two_flat_faces() {
    let solid = Housing {
        walls: [0.0; 5],
        ..EMPTY
    };
    let mut made = Made::default();
    let ring = |z: f64| {
        let by = solid.inset(0, false, z);
        [
            p(by, by, z),
            p(60.0 - by, by, z),
            p(60.0 - by, 40.0 - by, z),
            p(by, 40.0 - by, z),
        ]
    };
    let (low, high, a) = (ring(0.0), ring(20.0), 3f64.to_radians());
    add(&mut made, UP * -1.0, &low);
    add(&mut made, UP, &high);
    for (k, out) in [
        p(0.0, -1.0, 0.0),
        p(1.0, 0.0, 0.0),
        p(0.0, 1.0, 0.0),
        p(-1.0, 0.0, 0.0),
    ]
    .into_iter()
    .enumerate()
    {
        let next = (k + 1) % 4;
        add(
            &mut made,
            out * a.det_cos() + UP * a.det_sin(),
            &[low[k], low[next], high[next], high[k]],
        );
    }
    let shell = made.shell();
    let found = one(&shell);
    assert!(
        (found.angle - a).abs() < 1e-12 && found.pull.dist(UP) < 1e-12 && !found.hollow,
        "{found:?}"
    );
    assert_eq!(
        (found.ends, &found.faces),
        ([Some(0), Some(1)], &vec![2, 3, 4, 5])
    );
    assert!(found.at[0].abs() < 1e-9 && (found.at[1] - 20.0).abs() < 1e-9);
    assert_eq!(found.meant(&shell, 1e-6, &TOL), Some(0));
    let by = 2.0 * solid.inset(0, false, 20.0);
    for (end, want) in [(0, 2400.0), (1, (60.0 - by) * (40.0 - by))] {
        let (area, pieces) = outlined(&shell, &found, end);
        assert!(
            (area - want).abs() < 1e-6 && pieces == [4, 0],
            "{end}: {area}, not {want}"
        );
    }
}

/// The cavity leans with the outside and is told from it: it widens where the other narrows, and is
/// wider where it opens.
#[test]
fn the_walls_of_a_cavity_come_before_those_around_it() {
    let found = leaning(&EMPTY.shell(), &TOL);
    let [inner, outer] = &found[..] else {
        panic!("{found:?}")
    };
    assert!(inner.hollow && !outer.hollow);
    assert_eq!(
        (&inner.faces, &outer.faces),
        (&vec![6, 7, 8, 9], &vec![1, 2, 3, 4])
    );
    assert!(
        (inner.angle - outer.angle).abs() < 1e-12 && inner.pull.dot(outer.pull) < 0.0,
        "{found:?}"
    );
    assert!(
        outer.outline(&EMPTY.shell(), 0, &TOL).is_none(),
        "there is more to the part"
    );
}

/// The cones at the corners belong to the flat walls between them, also in two halves each, and are
/// the rounds they were at the end asked for.
#[test]
fn conical_corners_lean_with_the_flat_walls() {
    let tan = 3f64.to_radians().det_tan();
    for (level, halves) in [(0.0, false), (0.0, true), (20.0, false), (20.0, true)] {
        let name = format!("turned at {level}, in halves: {halves}");
        let shell = rounded(tan, level, halves);
        let found = one(&shell);
        assert!(
            (found.angle - 3f64.to_radians()).abs() < 1e-9,
            "{name}: {found:?}"
        );
        assert_eq!(
            found.faces,
            (2..shell.faces.len()).collect::<Vec<_>>(),
            "{name}"
        );
        let end = usize::from(level > 0.0);
        assert_eq!(found.meant(&shell, 1e-6, &TOL), Some(end), "{name}");
        let (area, pieces) = outlined(&shell, &found, end);
        let want = 2400.0 - (4.0 - std::f64::consts::PI) * 36.0;
        assert!((area - want).abs() < 1e-6, "{name}: {area}, not {want}");
        assert_eq!(pieces, [4, if halves { 8 } else { 4 }], "{name}");

        // Upright, each round is one face: those it was are found by where they were.
        let straight = rounded_block();
        let from = found.came_from(&shell, end, &straight, &TOL).unwrap();
        let each: Vec<usize> = from.iter().map(Vec::len).collect();
        let corner = if halves { 2 } else { 1 };
        assert_eq!(
            each,
            [1, 1, 1, corner, 1, corner, 1, corner, 1, corner],
            "{name}"
        );
        let other = found.came_from(&shell, 1 - end, &straight, &TOL);
        assert!(
            other.is_none(),
            "{name}: it was not that wide at the other end"
        );
    }
}

/// The same block with its walls upright.
fn rounded_block() -> Shell {
    let mut shell = rounded(1e-3, 0.0, false);
    let level = shell.faces.len();
    for f in 0..level {
        if let Some(shape) = shell.shape(f).upright(UP, 0.0, &TOL) {
            shell.faces[f].shape = shape;
        }
    }
    shell
}

/// One wall steeper than the rest is not of their draft.
#[test]
fn a_wall_at_another_angle_is_left_out() {
    let mut shell = EMPTY.shell();
    let a = 4f64.to_radians();
    let Shape::Plane { normal, .. } = &mut shell.faces[2].shape else {
        panic!("a flat wall")
    };
    *normal = p(a.det_cos(), 0.0, a.det_sin());
    for found in leaning(&shell, &TOL) {
        let of = [1, 2, 3, 4].map(|f| found.faces.contains(&f));
        assert!(of != [true; 4], "{found:?}");
    }
}

/// A cone fitted to facets is off by a little, so made upright it still is one by that much.
#[test]
fn a_cone_that_hardly_leans_is_taken_for_upright() {
    let tol = Tolerance {
        length: 1e-3,
        angle: 1e-3,
        area: 1e-2,
    };
    for (tan, upright) in [(5e-5, true), (1e-3, false)] {
        let mut shell = rounded(tan, 0.0, false);
        let all: Vec<usize> = (0..shell.faces.len()).collect();
        shell.straighten(&all, UP, &tol);
        let rounds = |s: &Shell| {
            s.faces
                .iter()
                .filter(|f| matches!(f.shape, Shape::Cylinder { .. }))
                .count()
        };
        assert_eq!(rounds(&shell), if upright { 4 } else { 0 }, "{tan}");
        if let Some(Shape::Cylinder { origin, radius, .. }) = upright.then(|| shell.shape(3)) {
            assert!(
                (radius - 6.0 + 10.0 * tan).abs() < 1e-9 && (origin.z - 10.0).abs() < 1e-6,
                "{radius} at {origin:?}"
            );
        }
    }
}

#[test]
fn a_lean_has_a_way_and_a_height_it_is_measured_at() {
    let a = 10f64.to_radians();
    let wall = Shape::Plane {
        point: p(0.0, -5.0, 0.0),
        normal: p(0.0, -a.det_cos(), a.det_sin()),
    };
    let cone = Shape::Cone {
        apex: p(0.0, 0.0, 30.0),
        axis: UP * -1.0,
        half_angle: a,
        outward: true,
    };
    for shape in [wall, cone] {
        assert!((shape.lean(UP, &TOL).unwrap() - a.det_sin()).abs() < 1e-12);
        assert!((shape.lean(UP * -1.0, &TOL).unwrap() + a.det_sin()).abs() < 1e-12);
        assert!((shape.turned_over().lean(UP, &TOL).unwrap() + a.det_sin()).abs() < 1e-12);
    }
    assert_eq!(cone.lean(p(1.0, 0.0, 0.0), &TOL), None);
    let (way, tan) = (p(0.0, 1.0, 0.0), a.det_tan());
    assert!((wall.place_at(way, UP, 10.0, &TOL).unwrap() + 5.0 - 10.0 * tan).abs() < 1e-9);
    assert_eq!(wall.place_at(p(1.0, 0.0, 0.0), UP, 10.0, &TOL), None);
    assert!((cone.radius_at(UP, 10.0, &TOL).unwrap() - 20.0 * tan).abs() < 1e-9);
    assert_eq!(cone.radius_at(UP, 31.0, &TOL), None, "above its apex");
    let Some(Shape::Plane { point, normal }) = wall.upright(UP, 10.0, &TOL) else {
        panic!("a flat wall")
    };
    assert!(normal.dist(way * -1.0) < 1e-9 && (point.y + 5.0 - 10.0 * tan).abs() < 1e-9);
}
