use std::f64::consts::PI;

use super::*;
use crate::fill::fill_loop;

/// An edge as a loop is given: degree, knots, homogeneous points.
#[derive(Clone)]
struct Edge(usize, Vec<f64>, Vec<[f64; 4]>);

fn h(p: Vec3, w: f64) -> [f64; 4] {
    [p.x * w, p.y * w, p.z * w, w]
}

/// The straight edge from `a` to `b`.
fn line(a: Vec3, b: Vec3) -> Edge {
    Edge(1, vec![0.0, 0.0, 1.0, 1.0], vec![h(a, 1.0), h(b, 1.0)])
}

/// The same straight edge on an uneven parameter, over `[2, 7]`: a quadratic whose middle control
/// point is a fifth of the way along.
fn uneven(a: Vec3, b: Vec3) -> Edge {
    let m = a + (b - a) * 0.2;
    let knots = vec![2.0, 2.0, 2.0, 7.0, 7.0, 7.0];
    Edge(2, knots, vec![h(a, 1.0), h(m, 1.0), h(b, 1.0)])
}

/// The arc of radius `r` about `c` in the xy plane from angle `a` to `b` (degrees, less than 180
/// apart), a rational quadratic: its middle control point where the end tangents meet.
fn arc(c: Vec3, r: f64, a: f64, b: f64) -> Edge {
    let at = |d: f64, r: f64| {
        let t = d.to_radians();
        c + Vec3::new(r * t.det_cos(), r * t.det_sin(), 0.0)
    };
    let w = (0.5 * (b - a)).to_radians().det_cos();
    let points = vec![
        h(at(a, r), 1.0),
        h(at(0.5 * (a + b), r / w), w),
        h(at(b, r), 1.0),
    ];
    Edge(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points)
}

/// The loop run the other way round.
fn back(edges: &[Edge]) -> Vec<Edge> {
    edges
        .iter()
        .rev()
        .map(|Edge(p, knots, points)| {
            let end = knots[0] + knots[knots.len() - 1];
            let knots = knots.iter().rev().map(|k| end - k).collect();
            Edge(*p, knots, points.iter().rev().copied().collect())
        })
        .collect()
}

fn from(edges: &[Edge], k: usize) -> Vec<Edge> {
    [&edges[k..], &edges[..k]].concat()
}

fn moved(edges: &[Edge], f: impl Fn(Vec3) -> Vec3) -> Vec<Edge> {
    let point = |&[x, y, z, w]: &[f64; 4]| h(f(Vec3::new(x / w, y / w, z / w)), w);
    edges
        .iter()
        .map(|Edge(p, knots, points)| Edge(*p, knots.clone(), points.iter().map(point).collect()))
        .collect()
}

fn shape(edges: &[Edge]) -> SplineResult<LoopShape> {
    let edges: Vec<RingEdge<'_>> = edges
        .iter()
        .map(|Edge(degree, knots, points)| RingEdge {
            degree: *degree,
            knots,
            points,
        })
        .collect();
    LoopShape::new(&edges, 1f64.to_radians())
}

fn near(got: Vec3, want: Vec3, within: f64, what: &str) {
    assert!(got.dist(want) <= within, "{what}: {got:?} for {want:?}");
}

/// The same places on two loops, to `within`.
fn alike(got: &LoopShape, want: &LoopShape, within: f64, what: &str) {
    assert_eq!(got.sides(), want.sides(), "{what}");
    let (got, want) = (got.points(37).unwrap(), want.points(37).unwrap());
    for (g, w) in got.iter().zip(&want) {
        near(*g, *w, within, what);
    }
}

const CORNERS: [Vec3; 4] = [
    Vec3::new(0.0, 0.0, 0.0),
    Vec3::new(40.0, 0.0, 3.0),
    Vec3::new(40.0, 30.0, 0.0),
    Vec3::new(0.0, 20.0, 5.0),
];

fn bent() -> Vec<Edge> {
    (0..4)
        .map(|k| line(CORNERS[k], CORNERS[(k + 1) % 4]))
        .collect()
}

/// A bent loop of four lines: its centroid is (21.44, 12.81, 1.97), so the corner farthest from it
/// is the third, (40, 30, 0), 25.37 away against 25.06, 22.58 and 22.81. Seen from above the corners are
/// given counter-clockwise, the way the loop is run. So side `k` runs from corner `2 + k` to the
/// next, and a quarter of its length is a quarter of the line.
#[test]
fn a_loop_of_lines_is_measured_from_its_farthest_corner() {
    let s = shape(&bent()).unwrap();
    assert_eq!((s.sides(), s.first()), (4, Some((2, true))));
    for k in 0..4 {
        let (a, b) = (CORNERS[(2 + k) % 4], CORNERS[(3 + k) % 4]);
        for t in [0.0, 0.25, 0.7, 1.0] {
            near(s.point(k, t).unwrap(), a + (b - a) * t, 1e-13, "a place");
        }
    }
}

/// The same loop from every corner and either way round, with an edge cut in two or three, and
/// with an edge on an uneven parameter, has the same places. Run the other way it starts at the
/// same corner, back along the edge that ends there.
#[test]
fn a_loops_places_do_not_depend_on_how_it_is_given() {
    let want = shape(&bent()).unwrap();
    let [a, b] = [CORNERS[1], CORNERS[2]];
    let at = |t: f64| a + (b - a) * t;
    let mut cut = bent();
    cut.splice(
        1..2,
        [line(a, at(0.3)), uneven(at(0.3), at(0.5)), line(at(0.5), b)],
    );
    let mut other = bent();
    other[1] = uneven(a, b);
    for (what, edges) in [("as given", bent()), ("cut", cut), ("uneven", other)] {
        for k in 0..edges.len() {
            let turned = from(&edges, k);
            alike(&shape(&turned).unwrap(), &want, 1e-12, what);
            alike(&shape(&back(&turned)).unwrap(), &want, 1e-12, what);
        }
    }
    assert_eq!(shape(&back(&bent())).unwrap().first(), Some((2, false)));
}

/// Two half circles of radius 5 joined by lines of length 20 run smooth all round, so the loop is
/// one side of length 40 + 10π. Its farthest points from the middle are (15, 0) and (-15, 0), as
/// far as each other and as high; the greater x starts it. A quarter of the length, 10 + 2.5π, is
/// a quarter circle and half a line: (0, 5). Then (-15, 0) and (0, -5). A twelfth of the circle,
/// 5π/6 of the length, is (10 + 5 cos 30°, 5 sin 30°). It is so with the half circles in three
/// arcs, whose middle one holds the start inside, and in four, which meet there.
#[test]
fn a_smooth_loop_starts_at_its_farthest_point() {
    let (right, left) = (Vec3::new(10.0, 0.0, 0.0), Vec3::new(-10.0, 0.0, 0.0));
    let slot = |n: u32| -> Vec<Edge> {
        let cap = |c: Vec3, a: f64| -> Vec<Edge> {
            let step = 180.0 / f64::from(n);
            (0..n)
                .map(|i| {
                    let a = a + step * f64::from(i);
                    arc(c, 5.0, a, a + step)
                })
                .collect()
        };
        let top = line(Vec3::new(10.0, 5.0, 0.0), Vec3::new(-10.0, 5.0, 0.0));
        let bottom = line(Vec3::new(-10.0, -5.0, 0.0), Vec3::new(10.0, -5.0, 0.0));
        [cap(right, -90.0), vec![top], cap(left, 90.0), vec![bottom]].concat()
    };
    let length = 40.0 + 10.0 * PI;
    for (n, edges) in [(3, slot(3)), (4, slot(4))] {
        for k in 0..edges.len() {
            for edges in [from(&edges, k), back(&from(&edges, k))] {
                let s = shape(&edges).unwrap();
                assert_eq!(s.sides(), 1);
                let what = format!("{n} arcs from edge {k}");
                let at = |t: f64| s.point(0, t).unwrap();
                near(at(0.0), Vec3::new(15.0, 0.0, 0.0), 1e-11, &what);
                near(at(0.25), Vec3::new(0.0, 5.0, 0.0), 1e-11, &what);
                near(at(0.5), Vec3::new(-15.0, 0.0, 0.0), 1e-11, &what);
                near(at(0.75), Vec3::new(0.0, -5.0, 0.0), 1e-11, &what);
                let twelfth = Vec3::new(10.0 + 5.0 * 0.75f64.sqrt(), 2.5, 0.0);
                near(at(5.0 * PI / 6.0 / length), twelfth, 1e-11, &what);
            }
        }
    }
}

/// A loop moved far off, turned or mirrored has its places moved, turned and mirrored with it. A
/// mirrored loop is run the other way in space, so its places are compared from the start back.
#[test]
fn a_loops_places_move_with_it() {
    let want = shape(&bent()).unwrap();
    let points = want.points(8).unwrap();
    let far = |p: Vec3| p + Vec3::new(1e5, -2e5, 3e5);
    let turned = |p: Vec3| Vec3::new(p.z, p.x, p.y);
    let got = shape(&moved(&bent(), far)).unwrap().points(8).unwrap();
    for (g, p) in got.iter().zip(&points) {
        near(*g, far(*p), 1e-9, "far off");
    }
    let got = shape(&moved(&bent(), turned)).unwrap().points(8).unwrap();
    for (g, p) in got.iter().zip(&points) {
        near(*g, turned(*p), 1e-12, "turned");
    }
    let mirrored = |p: Vec3| Vec3::new(-p.x, p.y, p.z);
    let got = shape(&moved(&bent(), mirrored)).unwrap();
    let got = got.points(8).unwrap();
    for (k, p) in points.iter().enumerate() {
        let g = got[(points.len() - k) % points.len()];
        near(g, mirrored(*p), 1e-12, "mirrored");
    }
}

/// The surface through a bent loop is the same however the loop is given: its control points agree
/// to 1e-6 with an edge cut, on another parameter and the loop run back from another corner. (The
/// points fitted agree to 1e-12; the control points past the loop hang on little and take up more
/// of the rounding.) Taken at even steps of each edge's own parameter, the cut loop gives a
/// surface that is not the same.
#[test]
fn one_loop_has_one_surface_through_it() {
    let fill = |edges: &[Edge]| {
        let s = shape(edges).unwrap();
        let pieces = s.pieces(64);
        let mut point = |k: usize, t: f64| {
            let (side, [a, b]) = pieces[k];
            s.point(side, a + (b - a) * t)
        };
        fill_loop(pieces.len(), &mut point, 2e-5, 0.0).unwrap()
    };
    let want = fill(&bent());
    let mut cut = bent();
    let [a, b] = [CORNERS[1], CORNERS[2]];
    let m = a + (b - a) * 0.3;
    cut.splice(1..2, [uneven(a, m), line(m, b)]);
    for edges in [cut.clone(), back(&from(&cut, 3)), back(&bent())] {
        let got = fill(&edges);
        assert_eq!(
            got.surface.homogeneous().len(),
            want.surface.homogeneous().len()
        );
        for (g, w) in got
            .surface
            .homogeneous()
            .iter()
            .zip(want.surface.homogeneous())
        {
            near(g.xyz(), w.xyz(), 1e-6, "a control point");
        }
    }
    let mut corners = CORNERS.to_vec();
    corners.insert(2, m);
    let n = corners.len();
    let mut steps = |k: usize, t: f64| {
        let (a, b) = (corners[k], corners[(k + 1) % n]);
        Some(a + (b - a) * t)
    };
    let by_steps = fill_loop(n, &mut steps, 2e-5, 0.0).unwrap();
    let off = by_steps
        .surface
        .homogeneous()
        .iter()
        .zip(want.surface.homogeneous())
        .map(|(g, w)| g.xyz().dist(w.xyz()))
        .fold(0.0, f64::max);
    assert!(off > 1e-5, "{off}");
}

/// Pieces of about one length. A square of side 10, bent, has four equal sides, so 8 pieces are two a
/// side, exactly, and 9 are three. Of a rectangle's sides 30, 10, 30 and 10, 3/8 and 1/8 of its
/// length, 5 pieces are at least 1.875 and 0.625 a side: 2, 1, 2 and 1.
#[test]
fn a_loops_pieces_are_about_as_long_as_each_other() {
    let loop_of = |[a, b]: [f64; 2], up: f64| {
        let c = [[0.0, 0.0, up], [a, 0.0, 0.0], [a, b, up], [0.0, b, 0.0]].map(Vec3::from);
        let edges: Vec<Edge> = (0..4).map(|k| line(c[k], c[(k + 1) % 4])).collect();
        shape(&edges).unwrap()
    };
    let count = |s: &LoopShape, n: u32| {
        let pieces = s.pieces(n);
        (0..4)
            .map(|k| pieces.iter().filter(|(side, _)| *side == k).count())
            .collect::<Vec<_>>()
    };
    let square = loop_of([10.0, 10.0], 2.0);
    assert_eq!(count(&square, 8), [2, 2, 2, 2]);
    assert_eq!(count(&square, 9), [3, 3, 3, 3]);
    assert_eq!(square.pieces(8)[1], (0, [0.5, 1.0]));
    let mut got = count(&loop_of([30.0, 10.0], 0.0), 5);
    got.sort_unstable();
    assert_eq!(got, [1, 1, 2, 2]);
}

/// No loop: nothing given, a point, and a way there and back.
#[test]
fn what_is_no_loop_is_refused() {
    let (a, b) = (CORNERS[0], CORNERS[1]);
    for edges in [vec![], vec![line(a, a)], vec![line(a, b), line(b, a)]] {
        assert!(matches!(shape(&edges), Err(SplineError::Invalid(_))));
    }
}
