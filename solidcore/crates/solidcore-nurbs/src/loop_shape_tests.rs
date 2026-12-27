use std::f64::consts::PI;

use super::*;
use crate::fill::{fill_loop, fill_loop_by, FillRule, LoopFill};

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
/// with an edge on an uneven parameter, has the same places, to the bit. Run the other way it
/// starts at the same corner, back along the edge that ends there: the third of the four, which is
/// the second of them in turn.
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
            for edges in [back(&turned), turned] {
                let got = shape(&edges).unwrap();
                assert_eq!(got.sides(), 4, "{what}");
                assert_eq!(got.points(37), want.points(37), "{what} from edge {k}");
            }
        }
    }
    assert_eq!(shape(&back(&bent())).unwrap().first(), Some((1, false)));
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

/// The lines round `corners`.
fn lines(corners: &[Vec3]) -> Vec<Edge> {
    let n = corners.len();
    (0..n)
        .map(|k| line(corners[k], corners[(k + 1) % n]))
        .collect()
}

/// The fill an end of a loft has (kernel-solidcore's `patch_edge_loop`), within `tol` or else a
/// hundred times that.
fn end_fill(edges: &[Edge], tol: f64) -> LoopFill {
    let s = shape(edges).unwrap();
    let pieces = s.pieces(64);
    let mut point = |k: usize, t: f64| {
        let (side, [a, b]) = pieces[k];
        s.point(side, a + (b - a) * t)
    };
    let rule = FillRule {
        tol,
        loosest: 100.0 * tol,
        alike: ALIKE,
    };
    fill_loop_by(pieces.len(), &mut point, rule, 0.0).unwrap()
}

/// Every way to give the loop: from each edge, both ways round.
fn ways(edges: &[Edge]) -> Vec<Vec<Edge>> {
    (0..edges.len())
        .flat_map(|k| [from(edges, k), back(&from(edges, k))])
        .collect()
}

/// Three loops of four lines on which a choice of the fill's sits exactly on its edge, so that
/// rounding made it:
///
/// - a rhombus with diagonals 86 and 64.5 (3/4 of it): the box round it is 3/4 as wide as long, and
///   of 8 spans along it 3/4 is 6, or 7 when the quotient rounds up;
/// - one with diagonals 40 and 20 (1/2 of it), turned: 16 of 32 spans, or 17;
/// - a rectangle bent up and down on a plane at 45 degrees, whose area vector's first two components
///   are as large as each other: which of them was the largest gave the normal its sign, and so said
///   which pair of corners is the higher.
///
/// Each has one surface, the same numbers to the bit, from every corner, both ways round, and with a
/// line cut in two at a third of it.
#[test]
fn a_loop_on_the_edge_of_a_choice_has_one_surface_however_it_is_given() {
    let loops = [
        [
            [93.0, 6.0, -43.0],
            [50.0, 38.25, -49.0],
            [7.0, 6.0, -43.0],
            [50.0, -26.25, -49.0],
        ],
        [
            [52.0, 10.1, 40.3],
            [30.0, 6.1, 35.3],
            [20.0, -13.9, 40.3],
            [42.0, -9.9, 35.3],
        ],
        [
            [-15.0, -20.0, 53.0],
            [-81.0, -74.0, 53.0],
            [-75.0, -80.0, 13.0],
            [-21.0, -14.0, 13.0],
        ],
    ];
    for corners in loops {
        let corners = corners.map(Vec3::from);
        let [a, b] = [corners[1], corners[2]];
        let third = a + (b - a) / 3.0;
        let mut cut = lines(&corners);
        cut.splice(1..2, [line(a, third), line(third, b)]);
        let want = end_fill(&lines(&corners), 1e-4);
        for edges in ways(&lines(&corners)).into_iter().chain(ways(&cut)) {
            let got = end_fill(&edges, 1e-4);
            assert_eq!(got.surface, want.surface, "{corners:?}");
        }
    }
}

/// A curved loop whose box is exactly half as wide as long, cut into other arcs, has other numbers,
/// so its fill can only agree to rounding, and the choices must keep clear of their edges: seen from above
/// the ellipse with half axes 40 and 20, at the height 3 (x²/1600 - y²/400), so 3 up at the ends of the long
/// axis, 3 down at the ends of the short one, and smooth all round. A quarter of the ellipse has the
/// homogeneous control points (x, y, w) = (a, 1), ((a + b) v, v), (b, 1) with v = √½; times its own w,
/// with the height's two squares, it is one arc of degree 4, whose control points are the products'
/// (`times`). Whole, cut in halves, or at a fifth, the grids are the same and the control points agree
/// to 1e-5: those past the loop hang on little and take up more of the rounding.
#[test]
fn a_curved_loop_cut_elsewhere_has_the_same_grid() {
    // The Bernstein control values of the product of two quadratics.
    let times = |f: [f64; 3], g: [f64; 3]| -> [f64; 5] {
        [
            f[0] * g[0],
            0.5 * (f[0] * g[1] + f[1] * g[0]),
            (f[0] * g[2] + 4.0 * f[1] * g[1] + f[2] * g[0]) / 6.0,
            0.5 * (f[1] * g[2] + f[2] * g[1]),
            f[2] * g[2],
        ]
    };
    let v = 0.5f64.sqrt();
    let quarter = |k: usize| -> Vec<[f64; 4]> {
        let end = |k: usize| [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]][k % 4];
        let (a, b) = (end(k), end(k + 1));
        let [x, y] = [0, 1].map(|i| [a[i], (a[i] + b[i]) * v, b[i]]);
        let w = [1.0, v, 1.0];
        let (xw, yw, ww) = (times(x, w), times(y, w), times(w, w));
        let (xx, yy) = (times(x, x), times(y, y));
        (0..5)
            .map(|i| [40.0 * xw[i], 20.0 * yw[i], 3.0 * (xx[i] - yy[i]), ww[i]])
            .collect()
    };
    let mix = |a: [f64; 4], b: [f64; 4], t: f64| -> [f64; 4] {
        std::array::from_fn(|i| a[i] * (1.0 - t) + b[i] * t)
    };
    let knots: Vec<f64> = [[0.0; 5], [1.0; 5]].concat();
    // Each quarter cut at `t` by de Casteljau's steps: the first points of the levels, and the last.
    let cut_at = |t: f64| -> Vec<Edge> {
        (0..4)
            .flat_map(|k| {
                let mut level = quarter(k);
                let (mut first, mut second) = (vec![level[0]], vec![level[4]]);
                while level.len() > 1 {
                    level = level.windows(2).map(|p| mix(p[0], p[1], t)).collect();
                    first.push(level[0]);
                    second.push(level[level.len() - 1]);
                }
                second.reverse();
                [first, second].map(|points| Edge(4, knots.clone(), points))
            })
            .collect()
    };
    let whole: Vec<Edge> = (0..4).map(|k| Edge(4, knots.clone(), quarter(k))).collect();
    let want = end_fill(&whole, 1e-4);
    let points = want.surface.homogeneous();
    for edges in [whole, cut_at(0.5), cut_at(0.2)]
        .iter()
        .flat_map(|e| ways(e))
    {
        let got = end_fill(&edges, 1e-4);
        assert_eq!(got.surface.count(), want.surface.count());
        for (g, w) in got.surface.homogeneous().iter().zip(points) {
            near(g.xyz(), w.xyz(), 1e-5, "a control point");
        }
    }
}

/// A loop of curves with corners, cut elsewhere: four parabolas between (40, 20, 3), (-40, 20, -3),
/// (-40, -20, 3) and (40, -20, -3), each bent inwards (its middle control point 8 or 6 inside the line
/// between its ends). All four corners are as far from the centroid and two are as high, so the start
/// hangs on the coordinates. Whole, cut in halves, or at a fifth, the sides are four and the grid and its
/// control points are the same, to 1e-5 as for the smooth loop above.
#[test]
fn a_curved_loop_with_corners_cut_elsewhere_has_the_same_grid() {
    let corner = |k: usize| {
        [
            [40.0, 20.0, 3.0, 1.0],
            [-40.0, 20.0, -3.0, 1.0],
            [-40.0, -20.0, 3.0, 1.0],
            [40.0, -20.0, -3.0, 1.0],
        ][k % 4]
    };
    let middle = |k: usize| {
        [
            [0.0, 12.0, 2.0, 1.0],
            [-34.0, 0.0, 0.0, 1.0],
            [0.0, -12.0, 2.0, 1.0],
            [34.0, 0.0, 0.0, 1.0],
        ][k]
    };
    let mix = |a: [f64; 4], b: [f64; 4], t: f64| -> [f64; 4] {
        std::array::from_fn(|i| a[i] * (1.0 - t) + b[i] * t)
    };
    let edge = |points: [[f64; 4]; 3]| Edge(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points.to_vec());
    let whole: Vec<Edge> = (0..4)
        .map(|k| edge([corner(k), middle(k), corner(k + 1)]))
        .collect();
    let cut_at = |t: f64| -> Vec<Edge> {
        (0..4)
            .flat_map(|k| {
                let (a, m, b) = (corner(k), middle(k), corner(k + 1));
                let (p, q) = (mix(a, m, t), mix(m, b, t));
                let c = mix(p, q, t);
                [edge([a, p, c]), edge([c, q, b])]
            })
            .collect()
    };
    let want = end_fill(&whole, 1e-4);
    let points = want.surface.homogeneous();
    for edges in [whole, cut_at(0.5), cut_at(0.2)]
        .iter()
        .flat_map(|e| ways(e))
    {
        assert_eq!(shape(&edges).unwrap().sides(), 4);
        let got = end_fill(&edges, 1e-4);
        assert_eq!(got.surface.count(), want.surface.count());
        for (g, w) in got.surface.homogeneous().iter().zip(points) {
            near(g.xyz(), w.xyz(), 1e-5, "a control point");
        }
    }
}

/// Two loops of eight corners, about 200 across, that no grid follows within a millionth of their
/// size: they are filled by the closest one, within 10 times that, from every corner to the bit.
/// Held to the one tolerance they are refused, and so was a loft that ended on them.
#[test]
fn a_loop_past_the_first_tolerance_gets_the_closest_grid() {
    let loops = [
        [
            [93.0, 0.0, 29.0],
            [62.0, 43.0, -22.0],
            [4.0, 89.0, 15.0],
            [-66.0, 74.0, -30.0],
            [-80.0, -11.0, 23.0],
            [-82.0, -56.0, 16.0],
            [17.0, -88.0, -19.0],
            [71.0, -49.0, -25.0],
        ],
        [
            [98.0, -19.0, -24.0],
            [61.0, 62.0, 29.0],
            [-8.0, 99.0, 24.0],
            [-54.0, 57.0, -21.0],
            [-98.0, -8.0, 10.0],
            [-67.0, -60.0, 9.0],
            [-9.0, -92.0, -18.0],
            [43.0, -63.0, -1.0],
        ],
    ];
    for corners in loops {
        let edges = lines(&corners.map(Vec3::from));
        let want = end_fill(&edges, 2e-4);
        assert!(
            want.deviation > 2e-4 && want.deviation <= 2e-3,
            "{}",
            want.deviation
        );
        let s = shape(&edges).unwrap();
        let pieces = s.pieces(64);
        let mut point = |k: usize, t: f64| {
            let (side, [a, b]) = pieces[k];
            s.point(side, a + (b - a) * t)
        };
        let one = fill_loop(pieces.len(), &mut point, 2e-4, 0.0);
        assert!(matches!(one, Err(SplineError::Unsupported(_))));
        for edges in [from(&edges, 3), back(&from(&edges, 6))] {
            assert_eq!(end_fill(&edges, 2e-4).surface, want.surface);
        }
    }
}

/// A bend drawn in lines that turn by the corner angle itself, one degree each, has no corner,
/// however rounding has it: a ring of 360 such lines is one side, wherever it starts.
#[test]
fn lines_that_turn_by_the_corner_angle_are_no_corners() {
    let corners: Vec<Vec3> = (0..360u32)
        .map(|k| {
            let a = f64::from(k).to_radians();
            Vec3::new(40.0 * a.det_cos(), 40.0 * a.det_sin(), 0.0)
        })
        .collect();
    for edges in [lines(&corners), from(&lines(&corners), 77)] {
        assert_eq!(shape(&edges).unwrap().sides(), 1);
    }
}

/// A round of radius 20 about the origin on two sides, 60 degrees each, joined smoothly by two flatter
/// curves that stay inside it: its farthest places from its centroid are all of both rounds. Of those
/// the one with the greatest x starts it, (20, 0), however the rounds are cut into arcs.
#[test]
fn a_loop_as_far_all_along_an_arc_starts_at_a_place_of_its_own() {
    let at = |d: f64| {
        let t = d.to_radians();
        Vec3::new(20.0 * t.det_cos(), 20.0 * t.det_sin(), 0.0)
    };
    // From the round's end at `a` to the next one's start at `b`, with its directions there: at
    // `a` + 90 degrees and `b` + 90 degrees.
    let flatter = |a: f64, b: f64| {
        let way = |d: f64| at(d + 90.0) * (8.0 / 20.0);
        let points = [at(a), at(a) + way(a), at(b) - way(b), at(b)];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        Edge(3, knots, points.map(|p| h(p, 1.0)).to_vec())
    };
    let rounds = |cuts: &[f64]| -> Vec<Edge> {
        let round = |middle: f64| -> Vec<Edge> {
            cuts.windows(2)
                .map(|w| arc(Vec3::ZERO, 20.0, middle + w[0], middle + w[1]))
                .collect()
        };
        [
            round(0.0),
            vec![flatter(30.0, 150.0)],
            round(180.0),
            vec![flatter(210.0, 330.0)],
        ]
        .concat()
    };
    for cuts in [
        &[-30.0, 30.0][..],
        &[-30.0, 7.0, 30.0],
        &[-30.0, -20.0, 0.0, 11.0, 30.0],
    ] {
        for edges in ways(&rounds(cuts)) {
            let s = shape(&edges).unwrap();
            assert_eq!(s.sides(), 1);
            near(
                s.point(0, 0.0).unwrap(),
                Vec3::new(20.0, 0.0, 0.0),
                1e-9,
                &format!("{cuts:?}"),
            );
        }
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
    let flat = loop_of([30.0, 10.0], 0.0);
    assert!((flat.shortest_side() - 10.0).abs() < 1e-12);
    let mut got = count(&flat, 5);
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
