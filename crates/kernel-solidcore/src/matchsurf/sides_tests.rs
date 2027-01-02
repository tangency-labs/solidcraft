//! Several sides of one face matched together (#46636), each against the equation its neighbours
//! were made from.

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2};

use super::*;

/// z = `up` - `bowl` ((x - 15)² + (y - 15)²) + `twist` x y.
#[derive(Clone, Copy)]
struct Graph {
    up: f64,
    bowl: f64,
    twist: f64,
}

/// The four neighbours' one surface.
const BOWL: Graph = Graph { up: 0.0, bowl: 1.0 / 200.0, twist: 0.0 };
const FLAT: Graph = Graph { up: 0.0, bowl: 0.0, twist: 0.0 };

impl Graph {
    fn z(self, x: f64, y: f64) -> f64 {
        self.up - self.bowl * ((x - 15.0).det_powi(2) + (y - 15.0).det_powi(2)) + self.twist * x * y
    }

    /// The part of it over a rectangle as one biquadratic patch, exactly: a control point is the
    /// polynomial's blossom at two ends each way, in which t² reads s t and t reads (s + t) / 2.
    fn over(self, x: [f64; 2], y: [f64; 2]) -> Body {
        let ends = |[a, b]: [f64; 2]| [[a, a], [a, b], [b, b]];
        let square = |[s, t]: [f64; 2]| (s - 15.0) * (t - 15.0);
        let mid = |[s, t]: [f64; 2]| 0.5 * (s + t);
        let mut controls = Vec::new();
        for v in ends(y) {
            for u in ends(x) {
                let z = self.up - self.bowl * (square(u) + square(v)) + self.twist * mid(u) * mid(v);
                controls.push(Vec3::new(mid(u), mid(v), z));
            }
        }
        sheet([2, 2], &controls)
    }
}

/// A one-span polynomial sheet on `controls`, along u first.
fn sheet(degree: [usize; 2], controls: &[Vec3]) -> Body {
    let knots = degree.map(|d| [vec![0.0; d + 1], vec![1.0; d + 1]].concat());
    let weights = vec![1.0; controls.len()];
    crate::surfaces::tensor_sheet(&solidcraft_geom::bspline::NurbsSurface::new(degree, knots, controls, &weights).unwrap()).unwrap()
}

/// A flat 30 x 30 face 2 mm up, in the gap the neighbours leave.
fn face() -> Body {
    let at = |x, y| Vec3::new(x, y, 2.0);
    sheet([1, 1], &[at(0.0, 0.0), at(30.0, 0.0), at(0.0, 30.0), at(30.0, 30.0)])
}

/// The neighbour of the gap at its left (0), right (1), front (2) or back (3), cut from `g`, with the
/// middle of the edge it has there.
fn beside(g: Graph, which: usize) -> (Body, [Vec3; 1]) {
    let (x, y, [a, b]) = match which {
        0 => ([-20.0, 0.0], [0.0, 30.0], [0.0, 15.0]),
        1 => ([30.0, 50.0], [0.0, 30.0], [30.0, 15.0]),
        2 => ([0.0, 30.0], [-20.0, 0.0], [15.0, 0.0]),
        _ => ([0.0, 30.0], [30.0, 50.0], [15.0, 30.0]),
    };
    (g.over(x, y), [Vec3::new(a, b, g.z(a, b))])
}

fn matched(body: &Body, at: Vec3, beside: &[(Body, [Vec3; 1])], order: Continuity) -> Result<(Body, Option<String>)> {
    let sides: Vec<_> = beside.iter().map(|(target, pick)| SideTarget { target, pick, order }).collect();
    match_sides_with_warning(body, &[at], &sides)
}

const MIDDLE: Vec3 = Vec3::new(15.0, 15.0, 2.0);

/// The farthest the boundary of `made` over the line `x` = or `y` = `at` is from `g`.
fn off(made: &Body, g: Graph, which: usize) -> f64 {
    let patch = Patch::of(made.record(), 0).unwrap();
    let on = |p: Vec3| match which {
        0 => p.x,
        1 => p.x - 30.0,
        2 => p.y,
        _ => p.y - 30.0,
    };
    let side = Side::ALL.into_iter().min_by(|a, b| {
        let d = |s: Side| on(patch.at(s, 0.5).unwrap()).abs();
        d(*a).total_cmp(&d(*b))
    });
    (0..=40)
        .map(|i| {
            let p = patch.at(side.unwrap(), f64::from(i) / 40.0).unwrap();
            on(p).abs().max((p.z - g.z(p.x, p.y)).abs())
        })
        .fold(0.0, f64::max)
}

/// Two, three and four sides put on neighbours cut from one surface: every seam lies on that
/// surface's equation and holds G2, where matching them in turn leaves all but the last 0.2 mm off.
#[test]
fn every_side_listed_holds() {
    for which in [vec![0, 2], vec![0, 1], vec![0, 2, 1], vec![0, 2, 1, 3]] {
        let all: Vec<_> = which.iter().map(|w| beside(BOWL, *w)).collect();
        let (made, warning) = matched(&face(), MIDDLE, &all, Continuity::G2).unwrap();
        assert_eq!(warning, None, "{which:?}");
        for (w, (target, pick)) in which.iter().zip(&all) {
            assert!(off(&made, BOWL, *w) < 1e-9, "{which:?}: side {w} off by {}", off(&made, BOWL, *w));
            let (gap, degrees, order) = seam_continuity(&made, target, pick).unwrap();
            assert!(order.conditions() >= Continuity::G2.conditions(), "{which:?}: side {w} holds {order:?}, {gap} mm, {degrees} deg");
        }
    }
}

/// With two sides that meet, the corner opposite both stays, 2 mm up, and the listing's order says
/// nothing: the same surface point for point.
#[test]
fn the_corner_no_side_is_for_stays() {
    let [left, front] = [0, 2].map(|w| beside(BOWL, w));
    let (made, _) = matched(&face(), MIDDLE, &[left, front], Continuity::G2).unwrap();
    let corners = |b: &Body| -> Vec<Vec3> { b.record().vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect() };
    let far = Vec3::new(30.0, 30.0, 2.0);
    assert!(corners(&made).iter().any(|c| c.dist(far) < 1e-9), "{:?}", corners(&made));
    let [front, left] = [2, 0].map(|w| beside(BOWL, w));
    let (swapped, _) = matched(&face(), MIDDLE, &[front, left], Continuity::G2).unwrap();
    let (a, b) = (Patch::of(made.record(), 0).unwrap(), Patch::of(swapped.record(), 0).unwrap());
    for uv in [[0.5, 0.5], [0.2, 0.7], [0.9, 0.1]] {
        assert!(a.surface.point(uv).unwrap().dist(b.surface.point(uv).unwrap()) < 1e-9);
    }
}

/// Neighbours that end 1 mm apart at the corner, and flat ones that lean 30 degrees about their own
/// edges, are refused with the size: their normals there are (-sin 30, 0, cos 30) and
/// (0, -sin 30, cos 30), whose product is cos² 30 = 3/4, an angle of 41.41 degrees.
#[test]
fn targets_that_disagree_at_the_corner_are_refused() {
    let refused = |sides: &[(Body, [Vec3; 1])]| matched(&face(), MIDDLE, sides, Continuity::G1).unwrap_err().to_string();
    let said = refused(&[beside(FLAT, 0), beside(Graph { up: 1.0, ..FLAT }, 2)]);
    assert!(said.contains("sides 1 and 2") && said.contains("1.000 mm apart"), "{said}");
    let drop = 20.0 / 3.0f64.sqrt();
    let at = Vec3::new;
    let left = sheet([1, 1], &[at(-20.0, 0.0, -drop), at(0.0, 0.0, 0.0), at(-20.0, 30.0, -drop), at(0.0, 30.0, 0.0)]);
    let front = sheet([1, 1], &[at(0.0, -20.0, -drop), at(30.0, -20.0, -drop), at(0.0, 0.0, 0.0), at(30.0, 0.0, 0.0)]);
    let said = refused(&[(left, [at(0.0, 15.0, 0.0)]), (front, [at(15.0, 0.0, 0.0)])]);
    assert!(said.contains("41.41 degrees"), "{said}");
}

/// z = xy/300 at the left and z = 0 in front have one tangent plane at the corner but twists of 1/300
/// and 0: no surface has both, so the face is built, both seams without a gap, and the warning
/// names the corner.
#[test]
fn targets_that_twist_apart_are_built_with_a_warning() {
    let twisted = Graph { twist: 1.0 / 300.0, ..FLAT };
    let (made, warning) = matched(&face(), MIDDLE, &[beside(twisted, 0), beside(FLAT, 2)], Continuity::G1).unwrap();
    assert!(off(&made, twisted, 0) < 1e-6 && off(&made, FLAT, 2) < 1e-6);
    let said = warning.unwrap();
    assert!(said.contains("curve differently at the corner") && said.contains("not smooth with the target"), "{said}");
}

/// A side held in position only ends on the edge of a wall square to the face, which no side that is to
/// be smooth with it could: the wall stands in x = 0 under z = 0, and its edge lies on the flat
/// neighbour the other side goes on from.
#[test]
fn a_side_in_position_only_ends_on_a_wall_square_to_it() {
    let at = Vec3::new;
    let wall = sheet([1, 1], &[at(0.0, 0.0, -20.0), at(0.0, 30.0, -20.0), at(0.0, 0.0, 0.0), at(0.0, 30.0, 0.0)]);
    let (front, edge) = beside(FLAT, 2);
    let sides = |order: Continuity| {
        let left = SideTarget { target: &wall, pick: &[at(0.0, 15.0, 0.0)], order };
        let front = SideTarget { target: &front, pick: &edge, order: Continuity::G1 };
        match_sides_with_warning(&face(), &[MIDDLE], &[left, front])
    };
    let (made, warning) = sides(Continuity::G0).unwrap();
    assert_eq!(warning, None);
    assert!(off(&made, FLAT, 0) < 1e-9 && off(&made, FLAT, 2) < 1e-9);
    let why = sides(Continuity::G1).unwrap_err().to_string();
    assert!(why.contains("side 1: no face of the target holds the picked edges"), "{why}");
}

/// Two entries for one side are refused by their numbers, and a fifth side is one too many.
#[test]
fn one_side_twice_is_refused() {
    let twice = [beside(FLAT, 0), beside(Graph { up: 0.5, ..FLAT }, 0)];
    let said = matched(&face(), MIDDLE, &twice, Continuity::G1).unwrap_err().to_string();
    assert!(said.contains("sides 1 and 2 are both for one side"), "{said}");
    let five: Vec<_> = [0, 1, 2, 3, 0].map(|w| beside(FLAT, w)).into();
    assert!(matched(&face(), MIDDLE, &five, Continuity::G1).is_err());
}

/// A hole of radius 3 in the middle is cut again: seen from above it stays a circle of that radius.
#[test]
fn a_hole_stays() {
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(30.0, 30.0), Vec2::new(0.0, 30.0)]);
    let holes = vec![Loop2::circle(Vec2::new(15.0, 15.0), 3.0)];
    let plane = Plane { origin: Vec3::new(0.0, 0.0, 0.1), ..Plane::XY };
    let holed = crate::patch_region(&plane, &Region2 { outer, holes }).unwrap();
    let all: Vec<_> = (0..4).map(|w| beside(FLAT, w)).collect();
    let (made, warning) = matched(&holed, Vec3::new(5.0, 5.0, 0.1), &all, Continuity::G1).unwrap();
    assert_eq!(warning, None);
    let r = made.record();
    assert_eq!(r.faces[0].loops.len(), 2);
    let b::Loop::Edges { edges } = &r.faces[0].loops[1] else { panic!("a hole of edges") };
    for u in edges {
        let e = &r.edges[u.edge as usize];
        let (p, _) = ExactCurve::read(e.parameters()).unwrap().at(e.interval, 0.3).unwrap();
        // The four neighbours are z = 0, which the face meets, 0.1 mm lower, flat; the cut drops the
        // hole square onto it.
        assert!(((p.x - 15.0).det_hypot(p.y - 15.0) - 3.0).abs() < 1e-4 && p.z.abs() < 1e-6, "{p}");
    }
}

/// A face of a cylinder (radius 50, an arc 30 wide from x = 0 to 30 whose middle is 2 mm up, 30 long)
/// has no net of its own: one within the refit's share of its size takes its place, which is said, and
/// all four sides of that hold.
#[test]
fn a_cylinders_face_is_matched_on_a_net_of_its_own() {
    // Seen along -y (x right, z up) the arc runs from the angle whose cosine is 15 / 50 to its mirror.
    let start = 0.3f64.det_acos();
    let arc = Seg2::Arc { center: Vec2::new(15.0, -48.0), radius: 50.0, start, sweep: std::f64::consts::PI - 2.0 * start };
    // The plane's normal is X x Z = -Y.
    let upright = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let wall = crate::extrude_sheet(&upright, &[vec![arc]], -30.0, 0.0).unwrap();
    let all: Vec<_> = (0..4).map(|w| beside(BOWL, w)).collect();
    let (made, warning) = matched(&wall, MIDDLE, &all, Continuity::G2).unwrap();
    let said = warning.unwrap();
    assert!(said.starts_with("the face has no net of its own") && !said.contains("; "), "{said}");
    for (w, (target, pick)) in all.iter().enumerate() {
        assert!(off(&made, BOWL, w) < 1e-6, "side {w} off by {}", off(&made, BOWL, w));
        let (gap, degrees, order) = seam_continuity(&made, target, pick).unwrap();
        assert!(order.conditions() >= Continuity::G2.conditions(), "side {w} holds {order:?}, {gap} mm, {degrees} deg");
    }
}

/// Another face of the sheet stays, joined along the side no entry is for. The flat face over x from
/// 5 to 25 is moved to x = 0 on its left and keeps y = 0 in front, where its second target is: 25 x 30
/// is 750 mm², and the wall 10 high on its side x = 25 stays 300.
#[test]
fn another_face_of_the_sheet_stays_joined() {
    let at = Vec3::new;
    let wall = sheet([1, 1], &[at(25.0, 0.0, 0.0), at(25.0, 30.0, 0.0), at(25.0, 0.0, 10.0), at(25.0, 30.0, 10.0)]);
    let bent = crate::stitch(&[&FLAT.over([5.0, 25.0], [0.0, 30.0]), &wall], 1e-6).unwrap();
    let joined = |b: &Body| b.record().edges.iter().filter(|e| e.uses.len() == 2).count();
    assert_eq!((bent.face_count(), joined(&bent)), (2, 1));
    let front = (FLAT.over([0.0, 25.0], [-20.0, 0.0]), [at(12.5, 0.0, 0.0)]);
    let (made, warning) = matched(&bent, at(15.0, 15.0, 0.0), &[beside(FLAT, 0), front], Continuity::G1).unwrap();
    assert_eq!((made.face_count(), joined(&made)), (2, 1));
    assert_eq!(warning, None);
    assert_eq!(made.history().unwrap().operands, 3, "over the body and both targets");
    let area = crate::measure(&made).unwrap().area;
    assert!((area - 1050.0).abs() < 1e-6, "{area}");
}

/// A face that starts from x = 0 towards `target`, which lies level at x < 0 with the picked edges on x = 0,
/// its control points (0, 0), (-10, 15) and (30, 10) in x and z, is turned: half of the length of that
/// start, sqrt(10² + 15²)/2 = 9.014, goes on from the target. The point then goes down to z = 0 along the
/// normal of the plane of the face's corners, (-1, 0, 3), by which 15 down is 5 along x. So the middle of a
/// section, a quarter of the first and last points and half of this one, is at
/// x = (9.014 + 5)/2 + 30/4 = 14.507 and z = 10/4, and no point is over the target.
fn assert_turned_away_from(target: &Body, pick: &[Vec3]) {
    let at = Vec3::new;
    let bulged = sheet(
        [2, 1],
        &[at(0.0, 0.0, 0.0), at(-10.0, 0.0, 15.0), at(30.0, 0.0, 10.0), at(0.0, 30.0, 0.0), at(-10.0, 30.0, 15.0), at(30.0, 30.0, 10.0)],
    );
    let (high, far) = beside(Graph { up: 10.0, ..FLAT }, 1);
    let sides = [SideTarget { target, pick, order: Continuity::G1 }, SideTarget { target: &high, pick: &far, order: Continuity::G0 }];
    // Half way across (0, -10, 30) and (0, 15, 10): 2.5 and 10.
    let (made, warning) = match_sides_with_warning(&bulged, &[at(2.5, 15.0, 10.0)], &sides).unwrap();
    assert!(!warning.is_some_and(|said| said.contains("side ")), "both hold");
    assert!(off(&made, FLAT, 0) < 1e-9);
    let patch = Patch::of(made.record(), 0).unwrap();
    let front = front_side(&patch);
    let middle = at((325.0f64.sqrt() / 2.0 + 5.0) / 2.0 + 7.5, 0.0, 2.5);
    assert!(patch.at(front, 0.5).unwrap().dist(middle) < 1e-6, "{}", patch.at(front, 0.5).unwrap());
    assert!((0..=20).all(|i| patch.at(front, f64::from(i) / 20.0).unwrap().x > -1e-9));
}

/// The side of `patch` in the plane y = 0.
fn front_side(patch: &Patch) -> Side {
    Side::ALL.into_iter().find(|s| patch.at(*s, 0.5).unwrap().y.abs() < 1e-9).unwrap()
}

/// A block 20 deep under z = 0 over x in [-20, 0], its top's edge x = 0 the target. A flat face beside it
/// goes on from the top: with the front held on z = 0 too, all of it is that plane, 900 mm². One that
/// starts from that edge towards the block is turned.
#[test]
fn a_side_goes_on_from_a_solids_face_and_not_back_over_it() {
    let at = Vec3::new;
    let outer = Loop2::polygon(&[Vec2::new(-20.0, 0.0), Vec2::new(0.0, 0.0), Vec2::new(0.0, 30.0), Vec2::new(-20.0, 30.0)]);
    let block = crate::extrude(&Plane::XY, &[Region2 { outer, holes: vec![] }], -20.0, 0.0).unwrap().pop().unwrap();
    let edge = (block, [at(0.0, 15.0, 0.0)]);
    let (made, warning) = matched(&face(), MIDDLE, &[edge.clone(), beside(FLAT, 2), beside(FLAT, 1)], Continuity::G1).unwrap();
    assert_eq!(warning, None);
    assert!((crate::measure(&made).unwrap().area - 900.0).abs() < 1e-6);
    assert_turned_away_from(&edge.0, &edge.1);
}

/// The level target's edge x = 0 is two edges, y from 0 to 15 and from 15 to 30, and past the second a
/// face of the same sheet goes on, level too. That one doesn't tell on which side the target's face lies,
/// but the first, which is free, does: a face that starts back over the target is turned, along all of it.
#[test]
fn one_free_edge_of_a_chain_tells_where_the_target_lies() {
    let flat = |corners: &[[f64; 2]]| {
        let outer = Loop2::polygon(&corners.iter().map(|[x, y]| Vec2::new(*x, *y)).collect::<Vec<_>>());
        crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap()
    };
    let level = flat(&[[-20.0, 0.0], [0.0, 0.0], [0.0, 15.0], [0.0, 30.0], [-20.0, 30.0]]);
    let past = flat(&[[0.0, 15.0], [10.0, 15.0], [10.0, 30.0], [0.0, 30.0]]);
    let target = crate::stitch(&[&level, &past], 1e-6).unwrap();
    let edges = &target.record().edges;
    // 5 + 4, one of them shared.
    assert_eq!((target.face_count(), edges.len(), edges.iter().filter(|e| e.uses.len() == 2).count()), (2, 8, 1));
    assert_turned_away_from(&target, &[Vec3::new(0.0, 7.5, 0.0), Vec3::new(0.0, 22.5, 0.0)]);
}

/// A target that falls at 80 degrees from x = 30, which the face leaves steeply upwards, its control points
/// (0, 0), (1, 10), (29, 10) and (30, 0) in x and z: close to square to the way to the side opposite, but not
/// to the face, so that is no reason to refuse it. The point (-1, 10) from the edge goes to its foot on the
/// target's way on, d = (-cos 80, sin 80): d (cos 80 + 10 sin 80). That on the left goes down to (1, 0), onto
/// the level target there. Half way along a section are an eighth of the ends and three of the others.
#[test]
fn a_steep_target_the_face_leaves_along_is_met() {
    let at = Vec3::new;
    let (c, s) = (80.0f64.to_radians().det_cos(), 80.0f64.to_radians().det_sin());
    let rows =
        |section: &[[f64; 2]]| -> Vec<Vec3> { [0.0, 30.0].into_iter().flat_map(|y| section.iter().map(move |[x, z]| at(*x, y, *z))).collect() };
    let humped = sheet([3, 1], &rows(&[[0.0, 0.0], [1.0, 10.0], [29.0, 10.0], [30.0, 0.0]]));
    let steep = sheet([1, 1], &rows(&[[30.0, 0.0], [30.0 + 20.0 * c, -20.0 * s]]));
    let (made, warning) = matched(&humped, at(15.0, 15.0, 7.5), &[beside(FLAT, 0), (steep, [at(30.0, 15.0, 0.0)])], Continuity::G1).unwrap();
    assert_eq!(warning, None);
    let foot = c + 10.0 * s;
    let middle = at((3.0 * (1.0 + 30.0 - c * foot) + 30.0) / 8.0, 0.0, 3.0 * s * foot / 8.0);
    let patch = Patch::of(made.record(), 0).unwrap();
    let got = patch.at(front_side(&patch), 0.5).unwrap();
    assert!(got.dist(middle) < 1e-9, "{got}, not {middle}");
}

/// A spline face cut smaller than its surface is refused by the cut, for now: here a 60 x 60 one cut
/// at x = 30, whose side there is no side of the net.
#[test]
fn a_face_cut_from_a_larger_one_is_refused() {
    let whole = Graph { up: 2.0, ..BOWL }.over([0.0, 60.0], [0.0, 30.0]);
    let cut = crate::SplitTool::Plane(Plane { origin: Vec3::new(30.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z });
    let part = crate::trim(&whole, &cut, MIDDLE).unwrap();
    let why = matched(&part, MIDDLE, &[beside(BOWL, 0), beside(BOWL, 2)], Continuity::G2).unwrap_err().to_string();
    assert!(why.contains("along a line that is not a side of its surface"), "{why}");
}

/// Edges that end 0.0002 mm apart at the corner, past the face's own tolerance, are refused with that
/// number, not with 0.000.
#[test]
fn a_small_gap_at_the_corner_is_given_as_it_is() {
    let sides = [beside(FLAT, 0), beside(Graph { up: 2e-4, ..FLAT }, 2)];
    let said = matched(&face(), MIDDLE, &sides, Continuity::G0).unwrap_err().to_string();
    assert!(said.contains("they end 2.0e-4 mm apart"), "{said}");
}

/// A flat face with three edges closes to a point along one side of its net: a side to be smooth that
/// runs into it is refused for that point.
#[test]
fn a_side_that_runs_into_a_point_says_so() {
    let at = |x, y| Vec3::new(x, y, 0.0);
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(30.0, 0.0), Vec2::new(0.0, 20.0)]);
    let triangle = crate::patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let left = (FLAT.over([-20.0, 0.0], [0.0, 20.0]), [at(0.0, 10.0)]);
    let said = matched(&triangle, at(5.0, 5.0), &[left, beside(FLAT, 2)], Continuity::G1).unwrap_err().to_string();
    assert!(said.contains("closes to a point"), "{said}");
}
