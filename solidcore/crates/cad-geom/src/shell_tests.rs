//! Parts made here face by face: the box of 40 × 24 × 10 mm with a bore, a round or a bevel.

use super::*;
use crate::turned::Tolerance;

pub(crate) const TOL: Tolerance = Tolerance {
    length: 1e-6,
    angle: 1e-6,
    area: 1e-5,
};

pub(crate) fn p(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// Faces by their surface, area and loops of edges; which face is beside which edge is found.
#[derive(Default)]
pub(crate) struct Made(Vec<(Shape, f64, Loops)>);

/// The points of the edges of each loop.
type Loops = Vec<Vec<Vec<Vec3>>>;

/// The edges of a corner after corner outline.
pub(crate) fn corners(points: &[Vec3]) -> Vec<Vec<Vec3>> {
    let next = points.iter().cycle().skip(1);
    points
        .iter()
        .zip(next)
        .map(|(a, b)| vec![*a, a.lerp(*b, 0.5), *b])
        .collect()
}

/// Part of a circle about `centre`, from `from` degrees through `on` degrees, in the plane of `x`
/// and `y`.
pub(crate) fn arc(centre: Vec3, x: Vec3, y: Vec3, r: f64, [from, on]: [f64; 2]) -> Vec<Vec3> {
    let at = |i: u32| (from + on * f64::from(i) / 48.0).to_radians();
    (0..=48)
        .map(at)
        .map(|a| centre + x * (r * a.det_cos()) + y * (r * a.det_sin()))
        .collect()
}

/// A whole circle about the z direction.
pub(crate) fn ring(centre: Vec3, r: f64, turn: f64) -> Vec<Vec3> {
    let (x, y) = (p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0));
    arc(centre, x, y, r, [0.0, 360.0 * turn])
}

pub(crate) fn back(mut edges: Vec<Vec<Vec3>>) -> Vec<Vec<Vec3>> {
    edges.reverse();
    for e in &mut edges {
        e.reverse();
    }
    edges
}

impl Made {
    /// A flat face; its area is that of its corners unless given.
    pub(crate) fn flat(&mut self, normal: Vec3, loops: Vec<Vec<Vec<Vec3>>>) -> &mut Self {
        let area = |l: &Vec<Vec<Vec3>>| {
            let points: Vec<Vec3> = l.iter().flatten().copied().collect();
            let pairs = points.iter().zip(points.iter().skip(1));
            pairs
                .map(|(a, b)| (*a - points[0]).cross(*b - points[0]).dot(normal) / 2.0)
                .sum::<f64>()
        };
        let whole = loops.iter().map(area).sum::<f64>().abs();
        let point = loops[0][0][0];
        self.0.push((Shape::Plane { point, normal }, whole, loops));
        self
    }

    pub(crate) fn round(
        &mut self,
        shape: Shape,
        area: f64,
        loops: Vec<Vec<Vec<Vec3>>>,
    ) -> &mut Self {
        self.0.push((shape, area, loops));
        self
    }

    /// The faces of `other` with these: two lumps of one part.
    pub(crate) fn with(mut self, other: Made) -> Made {
        self.0.extend(other.0);
        self
    }

    pub(crate) fn shell(&self) -> Shell {
        let edges = |k: usize| self.0[k].2.iter().flatten();
        let middle = |e: &Vec<Vec3>| e[e.len() / 2];
        let same = |a: &Vec<Vec3>, b: &Vec<Vec3>| {
            let ends = |e: &Vec<Vec3>| (e[0], e[e.len() - 1]);
            let ((a0, a1), (b0, b1)) = (ends(a), ends(b));
            let near = |a: Vec3, b: Vec3| a.dist(b) < 1e-6;
            near(middle(a), middle(b))
                && ((near(a0, b0) && near(a1, b1)) || (near(a0, b1) && near(a1, b0)))
        };
        let beside = |k: usize, e: &Vec<Vec3>| {
            (0..self.0.len())
                .filter(|j| *j != k)
                .find(|j| edges(*j).any(|o| same(o, e)))
        };
        let step = |k: usize, e: &Vec<Vec3>| Step {
            beside: beside(k, e),
            points: e.clone(),
        };
        let loops = (0..self.0.len()).map(|k| {
            let own = self.0[k].2.iter();
            own.map(|l| l.iter().map(|e| step(k, e)).collect())
                .collect()
        });
        let faces = self.0.iter().map(|(shape, area, loops)| Face {
            shape: *shape,
            area: *area,
            rim: loops.iter().flatten().flatten().copied().collect(),
        });
        Shell {
            faces: faces.collect(),
            loops: loops.collect(),
        }
    }
}

/// The walls of a block from `z` to `top` round `points`, counter-clockwise from above, and what
/// is on its two ends besides.
pub(crate) fn block(
    points: &[[f64; 2]],
    [z, top]: [f64; 2],
    under: Vec<Vec<Vec<Vec3>>>,
    over: Vec<Vec<Vec<Vec3>>>,
) -> Made {
    let at = |z: f64| points.iter().map(move |[x, y]| p(*x, *y, z));
    let mut made = Made::default();
    let mut low: Vec<Vec3> = at(z).collect();
    low.reverse();
    let mut loops = vec![corners(&low)];
    loops.extend(under);
    made.flat(p(0.0, 0.0, -1.0), loops);
    let mut loops = vec![corners(&at(top).collect::<Vec<_>>())];
    loops.extend(over);
    made.flat(p(0.0, 0.0, 1.0), loops);
    for (k, [x, y]) in points.iter().enumerate() {
        let [u, v] = points[(k + 1) % points.len()];
        let way = p(u - x, v - y, 0.0).normalized().unwrap();
        let wall = [p(*x, *y, z), p(u, v, z), p(u, v, top), p(*x, *y, top)];
        made.flat(way.cross(p(0.0, 0.0, 1.0)), vec![corners(&wall)]);
    }
    made
}

pub(crate) const PLATE: [[f64; 2]; 4] = [[0.0, 0.0], [40.0, 0.0], [40.0, 24.0], [0.0, 24.0]];

/// The plate with bores through it at these places, each in two halves.
pub(crate) fn holed(at: &[(f64, f64)], d: f64) -> Shell {
    let r = d / 2.0;
    let half = |(x, y): (f64, f64), z: f64, from: f64| {
        let (right, up) = (p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0));
        arc(p(x, y, z), right, up, r, [from, 180.0])
    };
    let rim = |at: (f64, f64), z: f64| vec![half(at, z, 0.0), half(at, z, 180.0)];
    let mut made = block(
        &PLATE,
        [0.0, 10.0],
        at.iter().map(|p| rim(*p, 0.0)).collect(),
        at.iter().map(|p| back(rim(*p, 10.0))).collect(),
    );
    for &(x, y) in at {
        let wall = Shape::Cylinder {
            origin: p(x, y, 3.0),
            axis: p(0.0, 0.0, 1.0),
            radius: r,
            outward: false,
        };
        for from in [0.0, 180.0] {
            let (low, high) = (half((x, y), 0.0, from), half((x, y), 10.0, from));
            let up = |k: usize| vec![low[k], low[k].lerp(high[k], 0.5), high[k]];
            let edges = vec![low.clone(), up(48), high.iter().rev().copied().collect(), {
                let mut down = up(0);
                down.reverse();
                down
            }];
            made.round(wall, TAU * r * 10.0 / 2.0, vec![edges]);
        }
    }
    made.shell()
}

/// The plate with one bore through it.
pub(crate) fn bored(x: f64, y: f64, d: f64) -> Shell {
    holed(&[(x, y)], d)
}

/// No face without a counterpart.
const NONE: [Vec<usize>; 2] = [Vec::new(), Vec::new()];

#[test]
fn a_bore_moved_by_a_millimetre_is_another_face_with_the_same_totals() {
    let (here, there) = (bored(12.0, 12.0, 6.0), bored(13.0, 12.0, 6.0));
    let area = |s: &Shell| s.faces.iter().map(|f| f.area).sum::<f64>();
    assert_eq!(here.faces.len(), there.faces.len());
    assert!((area(&here) - area(&there)).abs() < 1e-9);
    // The two halves of the bore, and the ends it comes out at.
    assert_eq!(
        here.unlike(&there, &TOL),
        [vec![0, 1, 6, 7], vec![0, 1, 6, 7]]
    );
    assert_eq!(here.unlike(&here.clone(), &TOL), NONE);
    // Within what is allowed they are the same.
    let near = Tolerance { length: 1.1, ..TOL };
    assert_eq!(here.unlike(&there, &near), NONE);
}

#[test]
fn a_round_in_two_halves_is_the_same_as_in_other_two() {
    let here = bored(12.0, 12.0, 6.0);
    let mut turned = bored(12.0, 12.0, 6.0);
    // Halves that meet elsewhere: each a quarter of a turn on about the bore's axis.
    let turn = |q: Vec3| p(12.0 - (q.y - 12.0), 12.0 + (q.x - 12.0), q.z);
    for f in [6, 7] {
        turned.faces[f].rim.iter_mut().for_each(|q| *q = turn(*q));
        let steps = turned.loops[f].iter_mut().flatten();
        steps.for_each(|s| s.points.iter_mut().for_each(|q| *q = turn(*q)));
    }
    assert_eq!(here.unlike(&turned, &TOL), NONE);
    assert_eq!(here.patch(6, &TOL), [6, 7]);
}

#[test]
fn walls_rise_from_a_floor_and_fall_away_at_the_edge() {
    // A step cut out of the block's corner: its floor is face 6, the block's wall beside it 4.
    let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 24.0], [0.0, 24.0]];
    let shell = block(&outline, [0.0, 10.0], vec![], vec![]).shell();
    for step in &shell.loops[1][0] {
        assert_eq!(shell.rises(1, step, &TOL), Some(false));
    }
    let hollow = pocketed([6.0, 8.0, 14.0, 8.0], 3.0);
    let floor = hollow.faces.len() - 1;
    for step in &hollow.loops[floor][0] {
        assert_eq!(hollow.rises(floor, step, &TOL), Some(true));
    }
}

/// The plate with a rectangular pocket `[x, y, width, height]` of `depth`; its floor is last.
pub(crate) fn pocketed([x, y, w, h]: [f64; 4], depth: f64) -> Shell {
    let at = |z: f64| {
        [
            p(x, y, z),
            p(x + w, y, z),
            p(x + w, y + h, z),
            p(x, y + h, z),
        ]
    };
    let mut made = block(&PLATE, [0.0, 10.0], vec![], vec![back(corners(&at(10.0)))]);
    hollow(&mut made, &at(10.0 - depth), &at(10.0));
    made.flat(p(0.0, 0.0, 1.0), vec![corners(&at(10.0 - depth))]);
    made.shell()
}

/// The walls of a hollow between two outlines, facing in.
pub(crate) fn hollow(made: &mut Made, low: &[Vec3], high: &[Vec3]) {
    for k in 0..low.len() {
        let n = (k + 1) % low.len();
        let way = (low[n] - low[k]).normalized().unwrap();
        let wall = [low[n], low[k], high[k], high[n]];
        made.flat(p(0.0, 0.0, 1.0).cross(way), vec![corners(&wall)]);
    }
}

#[test]
fn a_point_is_held_by_the_face_round_it() {
    let s = bored(12.0, 12.0, 6.0);
    assert!(s.holds(1, p(30.0, 12.0, 10.0), 1e-6));
    assert!(!s.holds(1, p(12.0, 12.0, 10.0), 1e-6), "over the bore");
    assert!(!s.holds(1, p(30.0, 12.0, 9.0), 1e-6), "under the face");
    assert!(!s.holds(1, p(41.0, 12.0, 10.0), 1e-6));
    // On the half of the bore that is there, and on the other's side.
    assert!(s.holds(6, p(12.0, 15.0, 5.0), 1e-6));
    assert!(!s.holds(6, p(12.0, 9.0, 5.0), 1e-6));
    assert!(!s.holds(6, p(12.0, 15.0, 11.0), 1e-6));
}

/// Where two edges meet, their points differ by rounding. A point just as high as such a corner is
/// still inside, or outside: the outline is counted round as a whole.
#[test]
fn a_point_as_high_as_a_corner_is_held_all_the_same() {
    let outline = [
        (5.0, 0.0),
        (35.0, 0.0),
        (40.0, 5.0),
        (40.0, 19.0),
        (35.0, 24.0),
        (5.0, 24.0),
        (0.0, 19.0),
        (0.0, 5.0),
    ]
    .map(|(x, y)| p(x, y, 0.0));
    let mut made = Made::default();
    made.flat(p(0.0, 0.0, 1.0), vec![corners(&outline)]);
    let mut s = made.shell();
    for off in [4e-15, -4e-15] {
        for step in s.loops[0].iter_mut().flatten() {
            let n = step.points.len();
            step.points[0] += p(off, off, 0.0);
            step.points[n - 1] -= p(off, off, 0.0);
        }
        for (x, y) in [5.0, 12.0, 19.0, 20.0, 35.0]
            .iter()
            .flat_map(|x| [5.0, 12.0, 19.0].map(|y| (*x, y)))
        {
            assert!(s.holds(0, p(x, y, 0.0), 1e-6), "({x}, {y}) is inside");
        }
        for (x, y) in [
            (-9.0, 5.0),
            (-9.0, 19.0),
            (49.0, 5.0),
            (5.0, -9.0),
            (35.0, 33.0),
        ] {
            assert!(!s.holds(0, p(x, y, 0.0), 1e-6), "({x}, {y}) is outside");
        }
    }
}

#[test]
fn a_box_reaches_as_far_as_its_rounds() {
    // Half a disc: its edges alone end short of where the round reaches.
    let (x, y) = (p(1.0, 0.0, 0.0), p(0.0, 1.0, 0.0));
    let at = |z: f64| arc(p(0.0, 0.0, z), x, y, 5.0, [10.0, 100.0]);
    let (low, high) = (at(0.0), at(2.0));
    let up = |k: usize| vec![low[k], low[k].lerp(high[k], 0.5), high[k]];
    let edges = vec![
        low.clone(),
        up(48),
        high.iter().rev().copied().collect(),
        up(0),
    ];
    let mut made = Made::default();
    let shape = Shape::Cylinder {
        origin: p(0.0, 0.0, 1.0),
        axis: p(0.0, 0.0, 1.0),
        radius: 5.0,
        outward: true,
    };
    let [least, most] = made
        .round(shape, 1.0, vec![edges])
        .shell()
        .bounds()
        .unwrap();
    assert!((most.y - 5.0).abs() < 1e-12, "{most:?}");
    assert!((most.x - 5.0 * 10.0_f64.to_radians().det_cos()).abs() < 1e-12);
    assert_eq!((least.z, most.z), (0.0, 2.0));
}

/// A cap of a ball of R 1 above z = 0.8 reaches 0.6 to the sides, and what is left of the ball
/// under it all round. Of a hollow the edges run the other way: the part is outside it.
#[test]
fn a_piece_of_a_ball_ends_at_its_edges() {
    let (south, side) = (p(0.0, 0.0, -1.0), p(1.0, 0.0, 0.0));
    let ball = |outward: bool, loops: Vec<Vec<Vec<Vec3>>>| {
        let shape = Shape::Sphere {
            centre: Vec3::ZERO,
            radius: 1.0,
            outward,
        };
        Made::default().round(shape, 1.0, loops).shell()
    };
    let edge = |turn: f64| vec![ring(p(0.0, 0.0, 0.8), 0.6, turn)];
    for outward in [true, false] {
        let turn = if outward { 1.0 } else { -1.0 };
        let cap = ball(outward, vec![edge(turn)]);
        assert!(cap.holds(0, p(0.0, 0.0, 1.0), 1e-6) && !cap.holds(0, south, 1e-6));
        assert!(cap.holds(0, p(0.6, 0.0, 0.8), 1e-6) && !cap.holds(0, side, 1e-6));
        let [low, high] = cap.bounds().unwrap();
        assert!(low.dist(p(-0.6, -0.6, 0.8)) < 1e-9 && high.dist(p(0.6, 0.6, 1.0)) < 1e-9);
        let rest = ball(outward, vec![edge(-turn)]);
        assert!(rest.holds(0, south, 1e-6) && !rest.holds(0, p(0.0, 0.0, 1.0), 1e-6));
        let [low, high] = rest.bounds().unwrap();
        assert!(low.dist(p(-1.0, -1.0, -1.0)) < 1e-9 && high.dist(p(1.0, 1.0, 0.8)) < 1e-9);
        // Between two edges neither end is on it.
        let under = vec![ring(p(0.0, 0.0, -0.8), 0.6, turn)];
        let belt = ball(outward, vec![edge(-turn), under]);
        assert!(belt.holds(0, side, 1e-6) && !belt.holds(0, south, 1e-6));
        assert!(!belt.holds(0, p(0.0, 0.0, 1.0), 1e-6));
    }
    assert!(ball(true, Vec::new()).holds(0, south, 1e-6), "a whole ball");
}

/// The middle of a facet over 30° is r (1 - cos 15°) inside its round.
#[test]
fn the_coarsest_facet_says_how_far_it_goes_round() {
    let inside = |sag: f64| Region {
        sag,
        ..Region::default()
    };
    let sag = 3.0 * (1.0 - 15.0_f64.to_radians().det_cos());
    assert!((inside(sag).widest(3.0).to_degrees() - 30.0).abs() < 1e-9);
    assert!(inside(0.0).widest(3.0).abs() < 1e-12 && inside(1.0).widest(0.0).abs() < 1e-12);
    // Past the axis: no more than round to the other side and back.
    assert!((inside(9.0).widest(3.0) - PI).abs() < 1e-12);
}

#[test]
fn what_is_measured_moves_with_the_faces() {
    let s = bored(12.0, 12.0, 6.0);
    // Faces 5 and 6 of the block are its left wall and the first half of the bore.
    let along = p(1.0, 0.0, 0.0);
    let place = |face: usize, out: f64| Place::Face { face, out };
    let to = |out: f64| Gauge::Between {
        from: place(5, 0.0),
        to: place(6, out),
        along,
    };
    assert_eq!(s.measure(&to(0.0), &TOL), Some(12.0));
    assert_eq!(s.measure(&to(1.0), &TOL), Some(15.0));
    assert_eq!(s.measure(&Gauge::Diameter(6), &TOL), Some(6.0));
    assert_eq!(s.measure(&Gauge::Diameter(1), &TOL), None);
    // A face of another direction is at no place along this one.
    let across = Gauge::Between {
        from: place(5, 0.0),
        to: place(1, 0.0),
        along,
    };
    assert_eq!(s.measure(&across, &TOL), None);
}

#[test]
fn the_triangles_of_a_mesh_lie_on_their_faces() {
    // The bore's own, sixteen round, and two on the top.
    let s = bored(12.0, 12.0, 6.0);
    let round = |k: u32, z: f64| {
        let a = TAU * f64::from(k) / 16.0;
        p(12.0 + 3.0 * a.det_cos(), 12.0 + 3.0 * a.det_sin(), z)
    };
    let mut corners: Vec<Vec3> = (0..16).map(|k| round(k, 0.0)).collect();
    corners.extend((0..16).map(|k| round(k, 10.0)));
    corners.extend([p(20.0, 1.0, 10.0), p(39.0, 1.0, 10.0), p(39.0, 20.0, 10.0)]);
    let mut sides: Vec<[u32; 3]> = Vec::new();
    for k in 0..16_u32 {
        let n = (k + 1) % 16;
        sides.extend([[n, k, k + 16], [n, k + 16, n + 16]]);
    }
    sides.push([32, 33, 34]);
    let found = s.regions(&Triangles { corners, sides }, 1e-3);
    assert_eq!(found[1].triangles, [32]);
    assert_eq!((found[1].count(), found[1].runs()), (1, vec![[32, 32]]));
    assert_eq!(found[6].triangles.len() + found[7].triangles.len(), 32);
    assert!(found[6].most < 1e-9);
    // 3 mm less its cosine at half a sixteenth of a turn.
    let sag = 3.0 * (1.0 - (TAU / 32.0).det_cos());
    assert!((found[6].sag - sag).abs() < 1e-9, "{}", found[6].sag);
}

/// A face that comes back in two parts, or runs on into one more, is found in both.
#[test]
fn a_wall_split_in_two_still_has_its_face() {
    let split = bored(12.0, 12.0, 6.0);
    // The same wall as one face, and only as far as half the height.
    let mut whole = split.clone();
    let rim: Vec<Vec3> = [6, 7]
        .iter()
        .flat_map(|f| split.faces[*f].rim.clone())
        .collect();
    whole.faces[6].rim.clone_from(&rim);
    whole.faces[6].area *= 2.0;
    assert_eq!(split.holder(&whole, 6, &TOL), None);
    let (of, lost) = split.holding(&whole, &[0, 1, 2, 3, 4, 5, 6], &TOL);
    assert!(
        lost.is_empty() && of[6] == [6] && of[7] == [6],
        "{of:?} {lost:?}"
    );
    // Of one half only, the other goes on from it.
    let (of, _) = split.holding(&split, &[6], &TOL);
    assert!(of[6] == [6] && of[7] == [6] && of[0].is_empty(), "{of:?}");
    let (_, lost) = split.holding(&bored(13.0, 12.0, 6.0), &[2, 6], &TOL);
    assert_eq!(lost, [6]);
}
