//! The housing of 60 × 40 × 20 mm made here face by face: its sides narrow upwards by 3°, it is open
//! at the top, and a thin wall can stand across it.

use super::*;
use crate::shell::tests::{Made, TOL, back, corners, p};

/// What a housing is made with.
#[derive(Clone, Copy)]
pub(crate) struct Housing {
    /// Of the outside, in degrees.
    pub draft: f64,
    /// How thick it is at x = 0, x = 60, y = 0 and y = 40, and at the floor.
    pub walls: [f64; 5],
    /// The thickness, height and place along x of each thin wall across it.
    pub ribs: &'static [[f64; 3]],
}

pub(crate) const EMPTY: Housing = Housing {
    draft: 3.0,
    walls: [2.0; 5],
    ribs: &[],
};

pub(crate) const RIBBED: Housing = Housing {
    ribs: &[[2.0, 12.0, 30.0]],
    ..EMPTY
};

pub(crate) const UP: Vec3 = Vec3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

/// A flat face with its corners in the order its side wants.
pub(crate) fn add(made: &mut Made, normal: Vec3, points: &[Vec3]) {
    let about = |k: usize| (points[k] - points[0]).cross(points[k + 1] - points[0]);
    let turns: f64 = (1..points.len() - 1).map(|k| about(k).dot(normal)).sum();
    let edges = corners(points);
    made.flat(normal, vec![if turns > 0.0 { edges } else { back(edges) }]);
}

impl Housing {
    /// How far the side `k` of the outside, or of the cavity, is in from that of the block at `z`.
    pub(crate) fn inset(&self, k: usize, hollow: bool, z: f64) -> f64 {
        let a = self.draft.to_radians();
        let wall = if hollow { self.walls[k] } else { 0.0 };
        z * a.det_tan() + wall / a.det_cos()
    }

    fn corner(&self, [far_x, far_y]: [bool; 2], hollow: bool, z: f64) -> Vec3 {
        let x = self.inset(usize::from(far_x), hollow, z);
        let y = self.inset(2 + usize::from(far_y), hollow, z);
        let from = |far: bool, size: f64, by: f64| if far { size - by } else { by };
        p(from(far_x, 60.0, x), from(far_y, 40.0, y), z)
    }

    /// The bottom, the four sides of the outside, the rim, those of the cavity, and its floor: in
    /// one piece or cut by the thin walls, whose tops and sides come last.
    pub(crate) fn made(&self) -> Made {
        let (floor, top) = (self.walls[4], 20.0);
        let (sin, cos) = {
            let a = self.draft.to_radians();
            (a.det_sin(), a.det_cos())
        };
        let round = [[false, false], [true, false], [true, true], [false, true]];
        let ring = |hollow: bool, z: f64| round.map(|c| self.corner(c, hollow, z));
        let mut made = Made::default();
        add(&mut made, UP * -1.0, &ring(false, 0.0));
        let out = [
            p(0.0, -1.0, 0.0),
            p(1.0, 0.0, 0.0),
            p(0.0, 1.0, 0.0),
            p(-1.0, 0.0, 0.0),
        ];
        for (k, out) in out.iter().enumerate() {
            let (a, b) = (round[k], round[(k + 1) % 4]);
            let at = |c, z| self.corner(c, false, z);
            add(
                &mut made,
                *out * cos + UP * sin,
                &[at(a, 0.0), at(b, 0.0), at(b, top), at(a, top)],
            );
        }
        made.flat(
            UP,
            vec![corners(&ring(false, top)), back(corners(&ring(true, top)))],
        );
        for (k, out) in out.iter().enumerate() {
            let (a, b) = (round[k], round[(k + 1) % 4]);
            let at = |c, z| self.corner(c, true, z);
            let (low, high) = ([at(a, floor), at(b, floor)], [at(b, top), at(a, top)]);
            let mut points = vec![low[0]];
            if out.x == 0.0 {
                // Round the foot of each thin wall.
                let mut ribs = self.ribs.to_vec();
                if low[0].x > low[1].x {
                    ribs.reverse();
                }
                let way = (low[1].x - low[0].x).signum();
                for [thickness, level, x] in ribs {
                    let y = |z: f64| at(a, z).y;
                    let half = 0.5 * thickness * way;
                    points.extend([p(x - half, y(floor), floor), p(x - half, y(level), level)]);
                    points.extend([p(x + half, y(level), level), p(x + half, y(floor), floor)]);
                }
            }
            points.push(low[1]);
            points.extend(high);
            add(&mut made, *out * -cos - UP * sin, &points);
        }
        let y = |z: f64| [false, true].map(|far| self.corner([false, far], true, z).y);
        let ends = [false, true].map(|far| self.corner([far, false], true, floor).x);
        let mut from = ends[0];
        for to in self
            .ribs
            .iter()
            .map(|[t, _, x]| x - 0.5 * t)
            .chain([ends[1]])
        {
            let [near, far] = y(floor);
            add(
                &mut made,
                UP,
                &[
                    p(from, near, floor),
                    p(to, near, floor),
                    p(to, far, floor),
                    p(from, far, floor),
                ],
            );
            let of = self.ribs.iter().find(|[t, _, x]| x - 0.5 * t == to);
            from = to + of.map_or(0.0, |[t, ..]| *t);
        }
        for [thickness, level, x] in self.ribs {
            let ([a, b], [c, d]) = (y(floor), y(*level));
            let (left, right) = (x - 0.5 * thickness, x + 0.5 * thickness);
            add(
                &mut made,
                UP,
                &[
                    p(left, c, *level),
                    p(right, c, *level),
                    p(right, d, *level),
                    p(left, d, *level),
                ],
            );
            for (x, way) in [(left, -1.0), (right, 1.0)] {
                let side = [
                    p(x, a, floor),
                    p(x, b, floor),
                    p(x, d, *level),
                    p(x, c, *level),
                ];
                add(&mut made, p(way, 0.0, 0.0), &side);
            }
        }
        made
    }

    pub(crate) fn shell(&self) -> Shell {
        self.made().shell()
    }
}

/// Every wall is as thick as the floor, so the cavity is the outside moved in, drafted as it is.
/// What stands in it does not change that, but is in the way of it.
#[test]
fn a_cavity_of_one_thickness_is_known_with_what_it_is_open_at() {
    let shell = EMPTY.shell();
    let [found] = &hollows(&shell, &TOL)[..] else {
        panic!("{:?}", hollows(&shell, &TOL))
    };
    assert!(
        (found.thickness - 2.0).abs() < 1e-9 && found.clear,
        "{found:?}"
    );
    assert_eq!(
        (&found.faces, &found.open),
        (&vec![6, 7, 8, 9, 10], &vec![5])
    );
    let outside: std::collections::BTreeSet<_> = found.outside.iter().copied().collect();
    assert_eq!(outside, [0, 1, 2, 3, 4].into());
    assert!(
        found
            .walls
            .iter()
            .all(|[inner, outer]| found.faces.contains(inner) && outside.contains(outer))
    );
    assert!(found.opens(&shell, UP, &TOL) && !found.opens(&shell, UP * -1.0, &TOL));

    let shell = RIBBED.shell();
    let all = hollows(&shell, &TOL);
    assert!(
        (all[0].thickness - 2.0).abs() < 1e-9 && !all[0].clear,
        "{all:?}"
    );
    assert!((6..=11).all(|f| all[0].faces.contains(&f)), "{all:?}");
    assert!(
        (12..=14).all(|f| !all[0].faces.contains(&f)),
        "the thin wall is none of it: {all:?}"
    );
}

/// A wall 0.1 mm thicker than the others, or a floor of its own thickness: no one value says it.
/// What the rest of them enclose is open at the odd one, which is in the way.
#[test]
fn a_cavity_of_two_thicknesses_is_none() {
    for walls in [
        [2.0, 2.1, 2.0, 2.0, 2.0],
        [2.0, 2.0, 3.0, 3.0, 2.0],
        [2.0, 2.0, 2.0, 2.0, 4.0],
    ] {
        let uneven = Housing { walls, ..EMPTY };
        for found in hollows(&uneven.shell(), &TOL) {
            let whole = (6..=10).all(|f| found.faces.contains(&f));
            assert!(!whole && !found.clear, "{walls:?}: {found:?}");
        }
    }
}

/// Every surface moved in by 2 mm is 2 mm from where it was, and that is how thick the wall between
/// them is. A cone keeps its angle: at one height its radius is 2/cos 3° less.
#[test]
fn a_surface_moved_in_is_one_thickness_away() {
    let (centre, axis, outward) = (p(3.0, 4.0, 0.0), UP, true);
    let half_angle = 3f64.to_radians();
    let round = |radius: f64| Shape::Cylinder {
        origin: centre,
        axis,
        radius,
        outward,
    };
    let cone = |apex: f64| Shape::Cone {
        apex: p(3.0, 4.0, apex),
        axis: UP * -1.0,
        half_angle,
        outward,
    };
    let flat = |x: f64| Shape::Plane {
        point: p(x, 0.0, 0.0),
        normal: p(1.0, 0.0, 0.0),
    };
    for (shape, want) in [
        (flat(5.0), flat(3.0)),
        (round(6.0), round(4.0)),
        (cone(100.0), cone(100.0 - 2.0 / half_angle.det_sin())),
    ] {
        let moved = shape.moved(-2.0).unwrap();
        assert!(moved.same_as(&want, &TOL), "{moved:?}, not {want:?}");
        let inner = moved.turned_over();
        assert!(
            (shape.thickness_to(&inner, &TOL).unwrap() - 2.0).abs() < 1e-9,
            "{shape:?}"
        );
        let gap = shape.turned_over().thickness_to(&moved, &TOL);
        assert_eq!(gap, None, "there is air between them");
        assert_eq!(
            shape.thickness_to(&moved, &TOL),
            None,
            "both look the same way"
        );
    }
    let at = |s: &Shape| s.radius_at(UP, 10.0, &TOL).unwrap();
    let inner = cone(100.0).moved(-2.0).unwrap();
    assert!((at(&cone(100.0)) - at(&inner) - 2.0 / half_angle.det_cos()).abs() < 1e-9);

    let ball = Shape::Sphere {
        centre,
        radius: 3.0,
        outward,
    };
    assert!(
        matches!(ball.moved(-1.0), Some(Shape::Sphere { radius, .. }) if (radius - 2.0).abs() < 1e-12)
    );
    let tube = Shape::Torus {
        centre,
        axis,
        major: 9.0,
        minor: 3.0,
        outward,
    };
    assert!(
        matches!(tube.moved(-1.0), Some(Shape::Torus { major, minor, .. }) if major == 9.0 && (minor - 2.0).abs() < 1e-12)
    );
    for shape in [round(6.0), ball, tube] {
        assert_eq!(shape.moved(-6.0), None, "nothing is left of {shape:?}");
    }
    // Two cylinders that are not about one axis have no one thickness between them.
    let Shape::Cylinder { axis, .. } = round(4.0) else {
        unreachable!()
    };
    let beside = Shape::Cylinder {
        origin: p(3.1, 4.0, 0.0),
        axis,
        radius: 4.0,
        outward: false,
    };
    assert_eq!(round(6.0).thickness_to(&beside, &TOL), None);
}
