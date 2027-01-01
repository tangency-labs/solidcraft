//! Straight parts made here from their outline: the plate of 40 × 24 × 10 mm with one corner of R3
//! and a bore of ⌀6 at (12, 12), and others.

use super::*;
use crate::plane_geom::PlaneGeom;

pub(crate) const TOL: Tolerance = Tolerance {
    length: 1e-6,
    angle: 1e-6,
    area: 1e-5,
};

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

pub(crate) fn line(a: [f64; 2], b: [f64; 2]) -> Side {
    Side {
        curve: Curve::Line,
        a: a.into(),
        b: b.into(),
        faces: Vec::new(),
    }
}

pub(crate) fn arc(a: [f64; 2], b: [f64; 2], centre: [f64; 2], turn: f64) -> Side {
    let (a, centre): (Vec2, Vec2) = (a.into(), centre.into());
    Side {
        curve: Curve::Arc {
            centre,
            radius: a.dist(centre),
            turn,
        },
        a,
        b: b.into(),
        faces: Vec::new(),
    }
}

pub(crate) fn circle(centre: [f64; 2], radius: f64) -> Side {
    let centre: Vec2 = centre.into();
    let a = centre + v(radius, 0.0);
    Side {
        curve: Curve::Circle { centre, radius },
        a,
        b: a,
        faces: Vec::new(),
    }
}

/// The plate with its corner at (40, 0) rounded.
pub(crate) fn plate(r: f64, d: f64) -> Vec<Vec<Side>> {
    vec![
        vec![
            line([0.0, 0.0], [40.0 - r, 0.0]),
            arc([40.0 - r, 0.0], [40.0, r], [40.0 - r, r], 1.0),
            line([40.0, r], [40.0, 24.0]),
            line([40.0, 24.0], [0.0, 24.0]),
            line([0.0, 24.0], [0.0, 0.0]),
        ],
        vec![circle([12.0, 12.0], d / 2.0)],
    ]
}

/// A part's faces and each one's edges.
pub(crate) struct Part3 {
    pub(crate) faces: Vec<Face>,
    pub(crate) loops: Vec<Vec<Vec<Step>>>,
}

fn points(s: &Side) -> Vec<Vec2> {
    let Some((centre, radius)) = s.curve.round() else {
        return vec![s.a, s.b];
    };
    let (from, on) = match s.curve {
        Curve::Arc { turn, .. } => {
            let on = (s.b - centre).angle() - (s.a - centre).angle();
            let on = (on * turn).rem_euclid(TAU) * turn;
            ((s.a - centre).angle(), on)
        }
        _ => (0.0, TAU),
    };
    (0..=24)
        .map(|i| centre + Vec2::from_angle(from + on * f64::from(i) / 24.0) * radius)
        .collect()
}

/// The outline on `on`, each loop from height 0 up to its own; a lower one has a floor.
pub(crate) fn part(loops: &[Vec<Side>], heights: &[f64], on: &Plane) -> Part3 {
    let up = on.x.cross(on.y);
    let at = |p: Vec2, z: f64| on.origin + on.x * p.x + on.y * p.y + up * z;
    let top = heights[0];
    let area = |l: &[Side]| turned_area(l).abs() / 2.0;
    let through = |k: &usize| (heights[*k] - top).abs() < 1e-9;
    let holes: Vec<usize> = (1..loops.len()).collect();
    let low = area(&loops[0]) - holes.iter().map(|&k| area(&loops[k])).sum::<f64>();
    let high = area(&loops[0])
        - holes
            .iter()
            .filter(|k| through(k))
            .map(|&k| area(&loops[k]))
            .sum::<f64>();
    let rim = |ks: &[usize], z: f64| -> Vec<Vec3> {
        let sides = ks.iter().flat_map(|&k| &loops[k]);
        sides.flat_map(points).map(|p| at(p, z)).collect()
    };
    let all: Vec<usize> = (0..loops.len()).collect();
    let open: Vec<usize> = all.iter().copied().filter(through).collect();
    let plane = |z: f64, way: f64| Shape::Plane {
        point: at(v(0.0, 0.0), z),
        normal: up * way,
    };
    let mut faces = vec![
        Face {
            shape: plane(0.0, -1.0),
            area: low,
            rim: rim(&all, 0.0),
        },
        Face {
            shape: plane(top, 1.0),
            area: high,
            rim: rim(&open, top),
        },
    ];
    let mut first = Vec::new();
    for (k, l) in loops.iter().enumerate() {
        let mut steps = Vec::new();
        for s in l {
            let shape = if let Some((c, r)) = s.curve.round() {
                Shape::Cylinder {
                    origin: at(c, 3.0),
                    axis: up,
                    radius: r,
                    outward: k == 0,
                }
            } else {
                let u = (s.b - s.a).normalized().unwrap();
                Shape::Plane {
                    point: at(s.a, 1.0),
                    normal: on.x * u.y - on.y * u.x,
                }
            };
            steps.push(Step {
                beside: Some(faces.len()),
                points: points(s).into_iter().map(|p| at(p, 0.0)).collect(),
            });
            let rim = [0.0, heights[k]].into_iter();
            faces.push(Face {
                shape,
                area: s.length() * heights[k],
                rim: rim
                    .flat_map(|z| points(s).into_iter().map(move |p| (p, z)))
                    .map(|(p, z)| at(p, z))
                    .collect(),
            });
        }
        first.push(steps);
    }
    for k in holes.iter().filter(|k| !through(k)) {
        faces.push(Face {
            shape: plane(heights[*k], -1.0),
            area: area(&loops[*k]),
            rim: rim(&[*k], heights[*k]),
        });
    }
    let mut edges = vec![Vec::new(); faces.len()];
    edges[0] = first;
    Part3 {
        faces,
        loops: edges,
    }
}

pub(crate) fn read(p: &Part3, own: &Plane) -> Result<Profile, Unclosed> {
    let run = suggest_runs(&p.faces, &TOL).remove(0);
    profile(&p.faces, &|f| p.loops[f].clone(), &run, own, None, &TOL)
}

/// The plate as it is first read.
pub(crate) fn plate_profile(r: f64, d: f64) -> Profile {
    let p = part(&plate(r, d), &[10.0, 10.0], &Plane::XY);
    read(&p, &Plane::XY).unwrap()
}

fn the_hole(p: &Profile) -> (Vec2, f64) {
    p.loops[1][0].curve.round().unwrap()
}

#[test]
fn a_plate_is_read_from_its_end() {
    let p = plate_profile(3.0, 6.0);
    assert_eq!(p.unresolved, []);
    assert_eq!((p.loops.len(), p.loops[0].len()), (2, 5));
    assert!((p.size()[0] - 40.0).abs() < 1e-9 && (p.size()[1] - 24.0).abs() < 1e-9);
    assert!((p.reach[0]).abs() < 1e-9 && (p.reach[1] - 10.0).abs() < 1e-9);
    let (c, r) = the_hole(&p);
    assert!(c.dist(v(12.0, 12.0)) < 1e-9 && (r - 3.0).abs() < 1e-9);
    let (_, r) = p.loops[0].iter().find_map(|s| s.curve.round()).unwrap();
    assert!((r - 3.0).abs() < 1e-9);
}

#[test]
fn a_plate_at_an_angle_is_read_by_its_own_axes() {
    // Its own x, y and z along z, -x and -y of the world: read by the world's axes, the bore would
    // be 28 mm from the corner.
    let own = Plane {
        origin: Vec3::new(5.0, -7.0, 3.0),
        x: Vec3::new(0.0, 0.0, -1.0),
        y: Vec3::new(-0.6, 0.8, 0.0),
    };
    let p = read(&part(&plate(3.0, 6.0), &[10.0, 10.0], &own), &own).unwrap();
    assert_eq!(p.unresolved, []);
    assert!(the_hole(&p).0.dist(v(12.0, 12.0)) < 1e-9);
    assert!((p.frame.origin - own.origin).len() < 1e-9);
}

#[test]
fn a_blind_bore_is_named_by_its_floor_and_its_wall() {
    let p = part(&plate(3.0, 6.0), &[10.0, 7.0], &Plane::XY);
    let found = read(&p, &Plane::XY).unwrap();
    let floor = p.faces.len() - 1;
    let wall = floor - 1;
    assert!(
        matches!(found.unresolved.as_slice(), [(a, Why::Short(c)), (b, Why::Level)]
            if *a == wall && *b == floor && (c - 0.7).abs() < 1e-9),
        "{:?}",
        found.unresolved
    );
    // From the end without its mouth, the bore is not in the outline at all, and still named.
    let mut other = part(&plate(3.0, 6.0), &[10.0, 7.0], &Plane::XY);
    other.loops[0].truncate(1);
    let closed = read(&other, &Plane::XY).unwrap();
    assert_eq!(
        closed.unresolved,
        [(wall, Why::Short(0.0)), (floor, Why::Level)]
    );
}

/// A wall whose area is no number is not explained by the outline.
#[test]
fn a_wall_without_an_area_is_named() {
    let mut p = part(&plate(3.0, 6.0), &[10.0, 10.0], &Plane::XY);
    let wall = plate_profile(3.0, 6.0).faces(Part::Side((0, 2)))[0];
    p.faces[wall].area = f64::NAN;
    // The direction is the plate's: only the wall is in question.
    let run = run_along(&p.faces, Vec3::new(0.0, 0.0, 1.0), &TOL).unwrap();
    let found = profile(
        &p.faces,
        &|f| p.loops[f].clone(),
        &run,
        &Plane::XY,
        None,
        &TOL,
    )
    .unwrap();
    assert_eq!(found.unresolved, [(wall, Why::Short(0.0))]);
}

/// Three bores nearly above each other: with "nearly" taken as "equal" they had no order, 15 before
/// 15.0000015 by x, the one between them after either by y. In columns 1e-6 wide they have one,
/// from whichever they are read first.
#[test]
fn bores_nearly_above_each_other_have_one_order() {
    let bores = [[15.0, 3.0], [15.000_000_75, 2.0], [15.000_001_5, 1.0]];
    let outer = vec![
        line([0.0, 0.0], [40.0, 0.0]),
        line([40.0, 0.0], [40.0, 24.0]),
        line([40.0, 24.0], [0.0, 24.0]),
        line([0.0, 24.0], [0.0, 0.0]),
    ];
    for read_as in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let mut loops = vec![outer.clone()];
        loops.extend(read_as.map(|i| vec![circle(bores[i], 0.25)]));
        let ordered = in_order(loops).unwrap();
        let heights: Vec<f64> = ordered[1..]
            .iter()
            .map(|l| l[0].curve.round().unwrap().0.y)
            .collect();
        assert_eq!(heights, [2.0, 3.0, 1.0], "read as {read_as:?}");
    }
}

#[test]
fn a_split_wall_and_a_split_bore_are_one_side_each() {
    let mut loops = plate(3.0, 6.0);
    loops[0].splice(
        3..4,
        [
            line([40.0, 24.0], [15.0, 24.0]),
            line([15.0, 24.0], [0.0, 24.0]),
        ],
    );
    loops[1] = vec![
        arc([15.0, 12.0], [9.0, 12.0], [12.0, 12.0], 1.0),
        arc([9.0, 12.0], [15.0, 12.0], [12.0, 12.0], 1.0),
    ];
    let p = read(&part(&loops, &[10.0, 10.0], &Plane::XY), &Plane::XY).unwrap();
    assert_eq!((p.loops[0].len(), p.loops[1].len()), (5, 1));
    assert_eq!(p.unresolved, []);
    assert!(matches!(p.loops[1][0].curve, Curve::Circle { .. }));
}

#[test]
fn a_part_with_a_slanted_or_unknown_face_names_it() {
    let mut p = part(&plate(3.0, 6.0), &[10.0, 10.0], &Plane::XY);
    p.faces.push(Face {
        shape: Shape::Plane {
            point: Vec3::new(1.0, 1.0, 1.0),
            normal: Vec3::new(0.0, 0.6, 0.8),
        },
        area: 1.0,
        rim: Vec::new(),
    });
    p.faces.push(Face {
        shape: Shape::Other,
        area: 1.0,
        rim: Vec::new(),
    });
    p.loops.extend([Vec::new(), Vec::new()]);
    let n = p.faces.len();
    let read = read(&p, &Plane::XY).unwrap();
    assert_eq!(read.unresolved, [(n - 2, Why::Tilted), (n - 1, Why::Kind)]);
}

#[test]
fn only_what_lies_elsewhere_has_moved() {
    let (before, after) = (plate_profile(3.0, 6.0), plate_profile(5.0, 6.0));
    // The walls beside the corner end elsewhere, and lie where they were.
    assert_eq!(before.moved(&after, 1e-6), [Part::Side((0, 1))]);
    assert_eq!(before.unmatched(&after, 1e-6)[0].len(), 3);
    assert_eq!(before.unmatched(&before, 1e-6), [vec![], vec![]]);
    let bore = plate_profile(3.0, 8.0);
    assert_eq!(before.moved(&bore, 1e-6), [Part::Side((1, 0))]);
    // The corner the other way round between the same ends: three quarters of its circle.
    let mut other_way = before.clone();
    if let Curve::Arc { turn, .. } = &mut other_way.loops[0][1].curve {
        *turn = -*turn;
    }
    let corner = vec![Part::Side((0, 1))];
    assert_eq!(before.unmatched(&other_way, 1e-6), [corner.clone(), corner]);
    assert_eq!(before.moved(&other_way, 1e-6), []);
}

/// The walls of `loops` as triangles, each round in steps of `step` degrees.
fn walls(loops: &[Vec<Side>], heights: &[f64], step: f64) -> Triangles {
    let mut out = Triangles::default();
    for (l, h) in loops.iter().zip(heights) {
        for s in l {
            let along: Vec<Vec2> = match s.curve.round() {
                None => vec![s.a, s.b],
                Some((c, r)) => {
                    let n = (s.length() / r / step.to_radians()).round() as usize;
                    let from = (s.a - c).angle();
                    let on = s.length() / r;
                    (0..=n)
                        .map(|i| c + Vec2::from_angle(from + on * i as f64 / n as f64) * r)
                        .collect()
                }
            };
            for w in along.windows(2) {
                let k = u32::try_from(out.corners.len()).unwrap();
                for (p, z) in [(w[0], 0.0), (w[1], 0.0), (w[1], *h), (w[0], *h)] {
                    out.corners.push(Vec3::new(p.x, p.y, z));
                }
                out.sides.extend([[k, k + 1, k + 2], [k, k + 2, k + 3]]);
            }
        }
    }
    out
}

#[test]
fn a_mesh_shows_how_far_round_its_corners_go() {
    let p = plate_profile(3.0, 6.0);
    let shown = support(
        &p,
        &walls(&plate(3.0, 6.0), &[10.0, 10.0], 15.0).corners,
        1e-6,
    );
    assert_eq!(shown.len(), 2);
    for (at, s) in &shown {
        assert!(
            s.enough() && (s.gap.to_degrees() - 15.0).abs() < 1e-6,
            "{at:?} {s:?}"
        );
    }
    let (corner, bore) = (shown[0].1.directions, shown[1].1.directions);
    assert_eq!((corner, bore), (7, 24));
    // A corner of two flats is a chamfered one, not a round.
    let few = support(
        &p,
        &walls(&plate(3.0, 6.0), &[10.0, 10.0], 45.0).corners,
        1e-6,
    );
    assert!(few.iter().all(|(_, s)| !s.enough()), "{few:?}");
}

/// An arc of 20° spans less than a facet may, so its ends alone would look like enough.
#[test]
fn a_short_arc_needs_corners_of_its_own() {
    let at = |deg: f64| Vec2::from_angle(deg.to_radians()) * 9.0;
    let (a, b) = (at(0.0), at(20.0));
    let mut p = plate_profile(3.0, 6.0);
    p.loops = vec![vec![
        arc([a.x, a.y], [b.x, b.y], [0.0, 0.0], 1.0),
        line([b.x, b.y], [0.0, 0.0]),
        line([0.0, 0.0], [a.x, a.y]),
    ]];
    let shown = |corners: &[Vec2]| {
        let up: Vec<Vec3> = corners.iter().map(|c| p.frame.to_world(*c)).collect();
        support(&p, &up, 1e-6)[0].1.enough()
    };
    assert!(!shown(&[]) && !shown(&[v(3.0, 0.0)]) && shown(&[a, b]));
}

/// Each explains as much as the next within the tolerance, and the first not as much as the last:
/// one order, whichever they are found in, and the larger ends first only among those alike.
#[test]
fn runs_near_each_other_have_one_order() {
    let run = |share: f64| Run {
        axis: Axis::new(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0)).unwrap(),
        share,
        ends: [Vec::new(), Vec::new()],
        walls: Vec::new(),
        at: [0.0, 1.0],
    };
    let all = [(0.8, 300.0), (0.800_007_5, 200.0), (0.800_015, 100.0)];
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let found = order.map(|k| (run(all[k].0), all[k].1)).to_vec();
        let shares: Vec<f64> = ranked(found, 1e-5).iter().map(|r| r.share).collect();
        assert_eq!(shares, [0.800_007_5, 0.800_015, 0.8], "{order:?}");
    }
}

/// The plate's left and lower wall, and the round that a disc ends on.
#[test]
fn an_outline_says_what_it_is_lowest_at() {
    let p = plate_profile(3.0, 6.0);
    let wall = |axis: usize| {
        let own = p.square_sides(1e-6).into_iter();
        let mut there =
            own.filter(|(at, _, k, place)| at.0 == 0 && *k == axis && place.abs() < 1e-9);
        there.next().unwrap().1.faces[0]
    };
    for axis in [0, 1] {
        assert_eq!(p.lowest(axis), Some(Lowest::Wall(wall(axis))));
    }
    let places: Vec<(usize, f64)> = p.square_sides(1e-6).iter().map(|s| (s.2, s.3)).collect();
    assert_eq!(places.len(), 4, "{places:?}");
    for want in [(1, 0.0), (0, 40.0), (1, 24.0), (0, 0.0)] {
        let is = |(k, at): &(usize, f64)| *k == want.0 && (at - want.1).abs() < 1e-9;
        assert!(places.iter().any(is), "{want:?} {places:?}");
    }
    let disc = vec![vec![circle([7.0, 7.0], 7.0)]];
    let disc = read(&part(&disc, &[5.0], &Plane::XY), &Plane::XY).unwrap();
    let face = disc.loops[0][0].faces[0];
    assert_eq!(disc.lowest(0), Some(Lowest::Round(face)));
    let [a, b] = p.run();
    assert!((a.dist(b) - 10.0).abs() < 1e-9 && a.dist(p.frame.origin) < 1e-12);
}

#[test]
fn cuts_from_end_to_end_find_a_blind_pocket() {
    let p = plate_profile(3.0, 6.0);
    let whole = level_cuts(&p, &walls(&plate(3.0, 6.0), &[10.0, 10.0], 5.0), 10);
    // A facet's middle is r(1 - cos 2.5°) inside.
    let sag = 3.0 * (1.0 - 2.5_f64.to_radians().det_cos()) + 1e-9;
    assert!(
        whole
            .iter()
            .all(|c| c.off <= sag && (c.covered - 1.0).abs() < 1e-3),
        "{whole:?}"
    );
    let blind = level_cuts(&p, &walls(&plate(3.0, 6.0), &[10.0, 7.0], 5.0), 10);
    let round = 6.0 * PI;
    let all = 40.0 + 24.0 + 37.0 + 21.0 + 1.5 * PI + round;
    for c in blind {
        let want = if c.at < 7.0 { 1.0 } else { 1.0 - round / all };
        assert!((c.covered - want).abs() < 1e-3, "{c:?}, not {want}");
    }
}

#[test]
fn a_picked_face_says_which_way_the_part_runs() {
    let p = part(&plate(3.0, 6.0), &[10.0, 10.0], &Plane::XY);
    let runs = suggest_runs(&p.faces, &TOL);
    let of = |points: &[Vec3], sag: f64| -> Vec<bool> {
        let d = |r: &Run| r.axis.direction.z.abs() > 0.5;
        let holds = |r: &&Run| holds_points(&p.faces, r, points, 1e-6, sag);
        runs.iter().filter(holds).map(d).collect()
    };
    // A point inside the upper end is on no other's end; one on the bore is along it only.
    assert_eq!(of(&[Vec3::new(30.0, 11.0, 10.0)], 0.0), [true]);
    assert_eq!(of(&[Vec3::new(15.0, 12.0, 5.0)], 0.0), [true]);
    assert_eq!(of(&[Vec3::new(0.0, 11.0, 5.0)], 0.0), [false]);
    assert!(of(&[Vec3::new(14.95, 12.0, 5.0)], 0.0).is_empty());
    assert_eq!(of(&[Vec3::new(14.95, 12.0, 5.0)], 0.035), [true]);
    // In the plane of an end, and beside the part.
    assert!(of(&[Vec3::new(100.0, 11.0, 10.0)], 0.0).is_empty());
}

#[test]
fn a_profile_can_be_put_in_another_ones_order() {
    let p = plate_profile(3.0, 6.0);
    let mut other = plate_profile(3.1, 6.1);
    other.loops[0].rotate_left(3);
    other.loops.reverse();
    let same = other.ordered_as(&p).unwrap();
    for (at, s) in p.sides() {
        let kind = |s: &Side| std::mem::discriminant(&s.curve);
        assert_eq!(kind(s), kind(same.side(at).unwrap()));
        assert!(
            s.middle().dist(same.side(at).unwrap().middle()) < 0.2,
            "{at:?}"
        );
    }
    let on = p.clone().renumbered(&|f| Some(20 - f)).unwrap();
    assert_eq!(p.face_in((1, 0), &on), None);
    let back = on.renumbered(&|f| 20_usize.checked_sub(f)).unwrap();
    assert_eq!(p.face_in((1, 0), &back), Some((1, 0)));
    assert_eq!(p.clone().renumbered(&|f| (f > 2).then_some(f)), None);
    assert_eq!(p.number((1, 0)), 5);
    assert!(p.runs_up((0, 2)) && !p.runs_up((0, 0)));
    let mut fewer = p.clone();
    fewer.loops.pop();
    assert_eq!(fewer.ordered_as(&p), None);
}
