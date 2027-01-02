//! Several sides of one face matched together (#46636), each against the equation its neighbours
//! were made from.

use solidcore_record::{Loop2, Plane, Region2, Vec2};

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
