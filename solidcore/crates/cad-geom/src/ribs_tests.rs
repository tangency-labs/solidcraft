//! Thin walls across the housing in `hollow`'s tests, and one in the corner of an angle plate.

use std::f64::consts::PI;

use super::*;
use crate::hollow::tests::{Housing, RIBBED, UP, add};
use crate::profile::{Loop2Geom, Seg2Geom};
use crate::shell::tests::{Made, TOL, p};

fn among(ribs: &'static [[f64; 3]]) -> (Shell, Vec<Ribs>) {
    let shell = Housing { ribs, ..RIBBED }.shell();
    let found = super::ribs(&shell, &TOL);
    (shell, found)
}

/// 2 mm thick with its top at 12 mm, from wall to wall. What its line is drawn on into is the wall
/// of the housing: past its inner side, and not out at the other.
#[test]
fn a_thin_wall_is_found_with_the_line_of_its_top() {
    let (shell, found) = among(RIBBED.ribs);
    let [rib] = &found[..] else {
        panic!("{found:?}")
    };
    assert!(
        (rib.thickness - 2.0).abs() < 1e-9
            && (rib.level - 12.0).abs() < 1e-9
            && rib.lean.abs() < 1e-9
    );
    assert_eq!(
        (rib.top, &rib.faces, rib.flush),
        (12, &vec![12, 13, 14], false)
    );
    let [wall] = &rib.walls[..] else {
        panic!("{rib:?}")
    };
    assert_eq!(wall.free, [None, None]);
    let mut line = wall.line;
    line.sort_by(|a, b| a.y.total_cmp(&b.y));
    for (end, far) in line.iter().zip([false, true]) {
        assert!(
            (end.x - 30.0).abs() < 1e-9 && (end.z - 12.0).abs() < 1e-9,
            "{end:?}"
        );
        let y = if far { 40.0 - end.y } else { end.y };
        // Down to the floor the outside comes to meet it: nowhere does the line come out.
        let [outer, inner] = [false, true].map(|hollow| RIBBED.inset(2, hollow, 12.0));
        assert!(
            y > outer + 1e-3 && y < inner - 1e-3,
            "{y} is not between {outer} and {inner}"
        );
    }
    let (x, y) = (p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0));
    let on = |x: Vec3, y: Vec3| {
        let origin = Vec3::ZERO;
        wall.runs(&Plane { origin, x, y }, 1e-6)
    };
    assert_eq!((on(x, y), on(y, x * -1.0)), (Runs::AlongY, Runs::AlongX));
    let half = std::f64::consts::FRAC_1_SQRT_2;
    assert_eq!(on((x + y) * half, (y - x) * half), Runs::Askew);
    assert!(!rib.covered(&shell, &TOL));
    assert!((rib.floor(&shell, &TOL).unwrap() - 2.0).abs() < 1e-9);
    // Of the room it takes the sides lean with the walls it runs to.
    let rooms = rib.rooms(&shell, &TOL).unwrap();
    let [room] = &rooms[..] else {
        panic!("{rooms:?}")
    };
    assert!((room.half - 1.0).abs() < 1e-9 && room.without.is_empty());
    let long = |a: Vec2, b: Vec2| a.dist(b);
    let corners: Vec<Vec2> = room.outline.segs.iter().map(Seg2::start).collect();
    let [a, b, c, d] = corners[..] else {
        panic!("{room:?}")
    };
    let across = |z: f64| 40.0 - 2.0 * RIBBED.inset(2, true, z);
    assert!(
        (long(a, b) - across(2.0)).abs() < 1e-9 && (long(c, d) - across(12.0)).abs() < 1e-9,
        "{room:?}"
    );
    assert!((c.y - a.y - 10.0).abs() < 1e-9);
}

/// Those alike are one set, whatever is between them; others are on their own, the highest first.
#[test]
fn only_walls_alike_stand_together() {
    let (shell, found) = among(&[[2.0, 12.0, 20.0], [2.0, 12.0, 40.0]]);
    let [both] = &found[..] else {
        panic!("{found:?}")
    };
    assert_eq!((both.walls.len(), both.faces.len()), (2, 6));
    assert_eq!(both.rooms(&shell, &TOL).map(|r| r.len()), Some(2));
    let each = both.each(&shell, &TOL);
    assert_eq!(
        each.iter()
            .map(|r| (r.walls.len(), r.faces.len()))
            .collect::<Vec<_>>(),
        [(1, 3), (1, 3)]
    );

    let (_, thick) = among(&[[2.0, 12.0, 20.0], [2.1, 12.0, 40.0]]);
    assert_eq!(thick.len(), 2, "0.1 mm thicker: {thick:?}");
    let (_, high) = among(&[[2.0, 9.0, 20.0], [2.0, 12.0, 40.0]]);
    let levels: Vec<f64> = high.iter().map(|r| r.level.round()).collect();
    assert_eq!(levels, [12.0, 9.0]);
}

/// A plate 40 × 40 × 3 mm with a wall of 3 mm and 20 mm high at x = 0, from which a thin one of 2 mm
/// runs to the middle of another, 20 mm long: both 10 mm high.
fn joined() -> Shell {
    let (x, y) = (p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0));
    let mut made = Made::default();
    let flat = |z: f64| move |[u, v]: [f64; 2]| p(u, v, z);
    let square = |x: f64| [[x, 0.0], [x, 40.0]];
    let block = [[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]];
    add(&mut made, UP * -1.0, &block.map(flat(0.0)));
    for (at, way) in [(0.0, -1.0), (40.0, 1.0)] {
        let profile = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 3.0],
            [3.0, 3.0],
            [3.0, 20.0],
            [0.0, 20.0],
        ];
        add(&mut made, y * way, &profile.map(|[u, z]| p(u, at, z)));
    }
    let upright = |made: &mut Made, out: Vec3, [a, b]: [[f64; 2]; 2], [low, high]: [f64; 2]| {
        let corners = [flat(low)(a), flat(low)(b), flat(high)(b), flat(high)(a)];
        add(made, out, &corners);
    };
    upright(&mut made, x * -1.0, square(0.0), [0.0, 20.0]);
    upright(&mut made, x, square(40.0), [0.0, 3.0]);
    add(
        &mut made,
        UP,
        &[[0.0, 0.0], [3.0, 0.0], [3.0, 40.0], [0.0, 40.0]].map(flat(20.0)),
    );
    let inner = [
        [0.0, 3.0],
        [19.0, 3.0],
        [19.0, 13.0],
        [21.0, 13.0],
        [21.0, 3.0],
        [40.0, 3.0],
        [40.0, 20.0],
        [0.0, 20.0],
    ];
    add(&mut made, x, &inner.map(|[v, z]| p(3.0, v, z)));
    let tee = [
        [3.0, 19.0],
        [20.0, 19.0],
        [20.0, 10.0],
        [22.0, 10.0],
        [22.0, 30.0],
        [20.0, 30.0],
        [20.0, 21.0],
        [3.0, 21.0],
    ];
    let mut floor = vec![[3.0, 0.0], [40.0, 0.0], [40.0, 40.0], [3.0, 40.0]];
    floor.extend(tee.iter().rev());
    let floor: Vec<Vec3> = floor.into_iter().map(flat(3.0)).collect();
    add(&mut made, UP, &floor);
    add(&mut made, UP, &tee.map(flat(13.0)));
    for (k, out) in [y * -1.0, x * -1.0, y * -1.0, x, y, x * -1.0, y]
        .into_iter()
        .enumerate()
    {
        upright(&mut made, out, [tee[k], tee[k + 1]], [3.0, 13.0]);
    }
    made.shell()
}

/// The top is one face for both, and the side of the second along it is not where the first ends:
/// that is drawn on to the middle of the other.
#[test]
fn a_thin_wall_may_end_at_another() {
    let shell = joined();
    let found = ribs(&shell, &TOL);
    let [both] = &found[..] else {
        panic!("{found:?}")
    };
    assert_eq!(
        (both.walls.len(), both.faces.len(), both.flush),
        (2, 8, false)
    );
    let run = |w: &Wall| {
        let mut ends = w.line.map(|q| [q.x, q.y].map(|v| (v * 1e6).round() / 1e6));
        ends.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        ends
    };
    let mut lines: Vec<_> = both.walls.iter().map(run).collect();
    lines.sort_by(|a, b| a[0][0].total_cmp(&b[0][0]));
    assert_eq!(
        lines,
        [[[1.5, 20.0], [21.0, 20.0]], [[21.0, 10.0], [21.0, 30.0]]]
    );
    let [first, second] = &both.walls[..] else {
        panic!("{both:?}")
    };
    let at = |w: &Wall, o: &Wall| [0, 1].map(|k| w.ends_at(k, o, 1e-6));
    let mut met = [at(first, second), at(second, first)].concat();
    met.sort_unstable();
    assert_eq!(met, [false, false, false, true]);
    assert!(both.rooms(&shell, &TOL).is_none(), "one ends in the open");
}

/// The outline of a wall 10 mm high between two that lean inwards, one with a round of 2 mm at its
/// foot: what the round leaves out of the corner is missing in its area.
#[test]
fn the_room_of_a_wall_leaves_out_the_rounds_at_its_foot() {
    let ends = [[0.0, 1.0], [30.0, 29.0]];
    let whole = 0.5 * (30.0 + 28.0) * 10.0;
    let plain = outlined(ends, 10.0, [None, None], &TOL).unwrap();
    assert!(
        (plain.signed_area() - whole).abs() < 1e-9,
        "{}",
        plain.signed_area()
    );
    // In the corner between the foot and the wall, whose angle is `a`.
    let (radius, a) = (2.0, 10.0_f64.det_atan2(1.0));
    let along = radius / (0.5 * a).det_tan();
    let rounds =
        [Vec2::new(along, radius), Vec2::new(30.0 - along, radius)].map(|c| Some((c, radius)));
    let corner = radius * along - 0.5 * radius * radius * (PI - a);
    for (rounds, left_out) in [
        ([rounds[0], None], corner),
        ([None, rounds[1]], corner),
        (rounds, 2.0 * corner),
    ] {
        let outline = outlined(ends, 10.0, rounds, &TOL).unwrap();
        assert!(
            (outline.signed_area() - whole + left_out).abs() < 1e-9,
            "{}",
            outline.signed_area()
        );
        for (k, s) in outline.segs.iter().enumerate() {
            let next = &outline.segs[(k + 1) % outline.segs.len()];
            assert!(s.end().dist(next.start()) < 1e-9, "{outline:?}");
        }
    }
    // One that does not reach the floor is no round of that corner.
    let off = Some((Vec2::new(30.0 - along, radius + 0.1), radius));
    assert!(outlined(ends, 10.0, [None, off], &TOL).is_none());
}

/// A plate 40 × 20 × 3 mm with one 30 mm high and 3 mm thick on its end, and a thin wall of 2 mm
/// in the corner, 20 mm each way.
fn angle_plate() -> Shell {
    let (x, y) = (p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0));
    let mut made = Made::default();
    let profile = [
        [0.0, 0.0],
        [40.0, 0.0],
        [40.0, 3.0],
        [3.0, 3.0],
        [3.0, 30.0],
        [0.0, 30.0],
    ];
    for (at, way) in [(0.0, -1.0), (20.0, 1.0)] {
        add(&mut made, y * way, &profile.map(|[x, z]| p(x, at, z)));
    }
    let wide = |made: &mut Made, out: Vec3, [a, b]: [[f64; 2]; 2]| {
        add(
            made,
            out,
            &[
                p(a[0], 0.0, a[1]),
                p(b[0], 0.0, b[1]),
                p(b[0], 20.0, b[1]),
                p(a[0], 20.0, a[1]),
            ],
        );
    };
    wide(&mut made, UP * -1.0, [profile[0], profile[1]]);
    wide(&mut made, x, [profile[1], profile[2]]);
    wide(&mut made, UP, [profile[4], profile[5]]);
    wide(&mut made, x * -1.0, [profile[5], profile[0]]);
    // The foot and the wall, round the foot of the thin one.
    let round = [
        [0.0, 0.0],
        [9.0, 0.0],
        [9.0, 20.0],
        [11.0, 20.0],
        [11.0, 0.0],
        [20.0, 0.0],
    ];
    let edge = |out: Vec3, far: f64| {
        let mut points: Vec<Vec3> = round
            .iter()
            .map(|[y, h]| {
                if out.x > 0.0 {
                    p(3.0, *y, 3.0 + h)
                } else {
                    p(3.0 + h, *y, 3.0)
                }
            })
            .collect();
        points.extend([20.0, 0.0].map(|y| {
            if out.x > 0.0 {
                p(3.0, y, far)
            } else {
                p(far, y, 3.0)
            }
        }));
        points
    };
    add(&mut made, UP, &edge(UP, 40.0));
    add(&mut made, x, &edge(x, 30.0));
    for (at, way) in [(9.0, -1.0), (11.0, 1.0)] {
        add(
            &mut made,
            y * way,
            &[p(3.0, at, 3.0), p(23.0, at, 3.0), p(3.0, at, 23.0)],
        );
    }
    let slope = [
        p(23.0, 9.0, 3.0),
        p(23.0, 11.0, 3.0),
        p(3.0, 11.0, 23.0),
        p(3.0, 9.0, 23.0),
    ];
    add(&mut made, (x + UP).normalized().unwrap(), &slope);
    made.shell()
}

/// Its edge runs from 20 mm up the wall to 20 mm out on the foot, in the middle of its 2 mm.
#[test]
fn a_thin_wall_with_an_edge_that_runs_down_is_a_gusset() {
    let shell = angle_plate();
    // Seen square to its edge that is a flat top, the only one.
    let flat: Vec<usize> = ribs(&shell, &TOL).iter().map(|r| r.top).collect();
    assert_eq!(flat, [10]);
    let found = gussets(&shell, &TOL);
    let [gusset] = &found[..] else {
        panic!("{found:?}")
    };
    assert!((gusset.thickness - 2.0).abs() < 1e-9 && gusset.across.y.abs() > 0.999);
    assert_eq!((&gusset.over, &gusset.faces), (&vec![10], &vec![8, 9, 10]));
    let mut held = gusset.held;
    held.sort_unstable();
    assert_eq!(held, [6, 7]);
    assert!(
        gusset
            .line
            .iter()
            .all(|q| (q.y - 10.0).abs() < 1e-9 && (q.x + q.z - 26.0).abs() < 1e-9),
        "{gusset:?}"
    );
    let ends = [gusset.line[0], gusset.line[gusset.line.len() - 1]];
    assert!(
        ends.iter().any(|q| q.x <= 3.0 + 1e-9) && ends.iter().any(|q| q.z <= 3.0 + 1e-9),
        "{ends:?}"
    );
    assert!(gusset.out.dot(p(1.0, 0.0, 1.0)) > 0.0);
    // The side it looks to is the other one from behind.
    let sheet = |y: f64| Plane {
        origin: p(0.0, 10.0, 0.0),
        x: p(y, 0.0, 0.0),
        y: UP,
    };
    assert_ne!(
        gusset.looks_left(&sheet(1.0)),
        gusset.looks_left(&sheet(-1.0))
    );
}

#[test]
fn a_line_crosses_each_surface_where_it_is() {
    let (x, outward) = (p(1.0, 0.0, 0.0), true);
    let from = p(-10.0, 0.0, 1.0);
    let crossed = |shape: Shape| {
        let mut all = shape.crossings(from, x);
        all.sort_by(f64::total_cmp);
        all
    };
    let is = |shape: Shape, want: &[f64]| {
        let all = crossed(shape);
        assert!(
            all.len() == want.len() && all.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9),
            "{shape:?}: {all:?}"
        );
    };
    is(
        Shape::Plane {
            point: p(4.0, 7.0, 0.0),
            normal: x,
        },
        &[14.0],
    );
    is(
        Shape::Plane {
            point: p(4.0, 7.0, 0.0),
            normal: UP,
        },
        &[],
    );
    is(
        Shape::Cylinder {
            origin: Vec3::ZERO,
            axis: UP,
            radius: 3.0,
            outward,
        },
        &[7.0, 13.0],
    );
    is(
        Shape::Cylinder {
            origin: p(0.0, 5.0, 0.0),
            axis: UP,
            radius: 3.0,
            outward,
        },
        &[],
    );
    is(
        Shape::Sphere {
            centre: p(0.0, 0.0, 1.0),
            radius: 3.0,
            outward,
        },
        &[7.0, 13.0],
    );
    let half_angle = 1f64.det_atan();
    is(
        Shape::Cone {
            apex: p(0.0, 0.0, 5.0),
            axis: UP * -1.0,
            half_angle,
            outward,
        },
        &[6.0, 14.0],
    );
    is(
        Shape::Cone {
            apex: p(0.0, 0.0, 5.0),
            axis: UP,
            half_angle,
            outward,
        },
        &[],
    );

    // From inside the outer wall to where the material ends, along x and up.
    let shell = RIBBED.shell();
    let [outer, inner] = [false, true].map(|hollow| RIBBED.inset(0, hollow, 10.0));
    let at = p(outer + 0.5, 20.0, 10.0);
    assert!((shell.ends_after(at, x, &TOL).unwrap() - (inner - outer - 0.5)).abs() < 1e-9);
    assert!((shell.ends_after(p(30.0, 20.0, 5.0), UP, &TOL).unwrap() - 7.0).abs() < 1e-9);
}
