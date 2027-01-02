//! An edge that runs along both sides of a narrow place, one that bends tightly away from its ends
//! and its middle, and one with a corner within it or where it closes: of an outline, and of a hole.

use super::super::crossings::crosses_itself;
use super::*;
use crate::math::Vec2;
use crate::nurbs::math::CPoint;
use crate::surface::plane::Plane;

/// A step of an outline drawn from a point in a direction.
#[derive(Clone, Copy)]
pub(super) enum Go {
    /// Straight on this far.
    On(f64),
    /// A quarter turn to the left or to the right, from tangent to tangent this long: on a plane
    /// the arc of that radius.
    Left(f64),
    Right(f64),
}
use Go::{Left, On, Right};

/// The points where the steps `go` from `at` in the direction `way` start and end, and between
/// each two the middle of a straight one or the corner of the tangents of a turn (`true`).
pub(super) fn drawn(mut at: [f64; 2], mut way: [f64; 2], go: &[Go]) -> Vec<([f64; 2], bool)> {
    let mut out = vec![(at, false)];
    for step in go {
        let (len, next, turns) = match *step {
            On(l) => (0.5 * l, way, false),
            Left(r) => (r, [-way[1], way[0]], true),
            Right(r) => (r, [way[1], -way[0]], true),
        };
        let mid = [at[0] + len * way[0], at[1] + len * way[1]];
        at = [mid[0] + len * next[0], mid[1] + len * next[1]];
        way = next;
        out.extend([(mid, turns), (at, false)]);
    }
    out
}

/// One B-spline of Bezier pieces of this degree end to end, its knots at whole numbers up to a
/// power of two (where an approximation that halves its spans comes to each).
fn end_to_end(net: &[CPoint], degree: usize) -> Curve {
    let pieces = (net.len() - 1) / degree;
    let longer = pieces.next_power_of_two() - pieces;
    let mut knots = vec![0.0; degree + 1];
    let mut at = 0.0;
    for i in 0..pieces {
        at += if i < longer { 2.0 } else { 1.0 };
        let last = usize::from(i + 1 == pieces);
        knots.extend(vec![at; degree + last]);
    }
    Curve::from(
        BSplineCurve::from_data(3, net.len() - 1, knots.len() - 1, degree, net, &knots).unwrap(),
    )
}

/// A plane drawn on: where its (0, 0) lies, its axes (square to one another, one long) and the
/// length of its 1.
struct Sheet {
    from: Point3,
    x: Vec3,
    y: Vec3,
    unit: f64,
}

impl Sheet {
    fn at(&self, p: [f64; 2]) -> Point3 {
        self.from + (self.x * p[0] + self.y * p[1]) * self.unit
    }

    /// The outline drawn on it as one curve: lines, and arcs as rational quadratics.
    fn curve(&self, drawn: &[([f64; 2], bool)]) -> Curve {
        let net: Vec<CPoint> = drawn
            .iter()
            .map(|&(p, turns)| {
                let w = if turns {
                    std::f64::consts::FRAC_1_SQRT_2
                } else {
                    1.0
                };
                let p = self.at(p) * w;
                CPoint {
                    x: p.x,
                    y: p.y,
                    z: p.z,
                    w,
                }
            })
            .collect();
        end_to_end(&net, 2)
    }

    /// The face to the left of `edge`, or of it and the sides from its end through `sides` back to
    /// its start.
    fn face(&self, k: &mut Kernel, edge: Curve, sides: &[[f64; 2]]) -> (Brep, FaceId) {
        let (surface, curves) = self.bounded(edge, sides);
        face_on(k, surface, curves)
    }

    /// What bounds [`Sheet::face`], and its plane.
    fn bounded(&self, edge: Curve, sides: &[[f64; 2]]) -> (Surface, Vec<(Curve, OrientType)>) {
        let far = 100.0 * self.unit;
        let domain = Extent2d::from_bounds(-far, -far, far, far);
        let one = Vec2::new(1.0, 1.0);
        let surface = Surface::from(Plane::new(self.from, self.x, self.y, one, &domain));
        let mut curves = vec![(edge, OrientType::Same)];
        for w in sides.windows(2) {
            let c = create_line_segment(self.at(w[0]), self.at(w[1])).unwrap();
            curves.push((Curve::from(c), OrientType::Same));
        }
        (surface, curves)
    }

    /// The edge of `b` through the point drawn at `p`.
    fn edge(&self, k: &Kernel, b: &Brep, p: [f64; 2]) -> EdgeId {
        let p = self.at(p);
        edge_at(k, b, [p.x, p.y, p.z])
    }
}

const LEVEL: Sheet = Sheet {
    from: Point3::ZERO,
    x: Vec3::X,
    y: Vec3::Y,
    unit: 1.0,
};

/// The refusal of the pull-back of `e` by `d`: its kind and the longest that builds.
fn too_far_by(k: &mut Kernel, (b, f): &(Brep, FaceId), e: EdgeId, d: f64) -> (ExtendRefusal, f64) {
    match shrink_trim(k, b, *f, &[e], d) {
        Err(SolidError::ExtendRefused {
            refusal,
            distance: Some(l),
            ..
        }) => (refusal, l),
        Err(e) => panic!("{d}: {e:?}"),
        Ok(mut out) => panic!("{d} built: {}", area(k, &mut out.brep, out.face)),
    }
}

/// The top of a sheet with a head on a neck `2 h` wide, one smooth edge from (8, 6) to (-8, 6):
/// up the neck from y = 6 to 11, round the head (12 wide to y = 18, its corners of radius 3) and
/// down the neck, the neck's four corners of radius 1.
fn necked(h: f64) -> Vec<([f64; 2], bool)> {
    drawn(
        [8.0, 6.0],
        [-1.0, 0.0],
        &[
            On(7.0 - h),
            Right(1.0),
            On(3.0),
            Right(1.0),
            On(2.0 - h),
            Left(3.0),
            On(1.0),
            Left(3.0),
            On(6.0),
            Left(3.0),
            On(1.0),
            Left(3.0),
            On(2.0 - h),
            Right(1.0),
            On(3.0),
            Right(1.0),
            On(7.0 - h),
        ],
    )
}

/// The sides of the sheet under that top, down to y = 0.
const UNDER: [[f64; 2]; 4] = [[-8.0, 6.0], [-8.0, 0.0], [8.0, 0.0], [8.0, 6.0]];

/// The edge of [`necked`] pulled back, on a sheet of its own size, on one tilted and turned, and a
/// hundred times smaller and larger. The sheet is 16 by 6 (96), the neck 2h by 5, four fillets
/// outside its corners, 4 - pi, and the head, 12 by 7 less its corners, 84 - 9 (4 - pi): 148 +
/// 10h + 8 pi in all. The edge is 32 - 4h + 8 pi long and turns as far to the left as to the right,
/// so pulled back `d` it takes its length times `d` away, as long as it stays an outline. That is
/// up to `d` = h, half the neck's width, where its two sides meet: they do at h, and at 2h they
/// have passed one another, while every bend of the edge toward the face (radius 3) still is
/// wider than that. Refused as crossing itself, the longest h.
#[test]
fn an_edge_along_both_sides_of_a_neck_is_pulled_back_half_its_width() {
    let mut k = Kernel::default();
    let turned = |unit: f64| Sheet {
        from: Point3::new(3.0, -7.0, 11.0) * unit,
        x: Vec3::new(2.0, 2.0, 1.0) / 3.0,
        y: Vec3::new(-2.0, 1.0, 2.0) / 3.0,
        unit,
    };
    for (sheet, h, too_far) in [
        (LEVEL, 0.5, vec![0.5, 1.0]),
        (LEVEL, 1.0, vec![1.0, 2.0]),
        (LEVEL, 1.4, vec![1.4, 2.8]),
        (turned(1.0), 1.0, vec![2.0]),
        (turned(0.01), 1.0, vec![2.0]),
        (turned(100.0), 1.0, vec![2.0]),
    ] {
        let unit = sheet.unit;
        let edge = sheet.curve(&necked(h));
        let s = sheet.face(&mut k, edge, &UNDER);
        let e = sheet.edge(&k, &s.0, [0.0, 18.0]);
        let whole = 148.0 + 10.0 * h + 8.0 * PI;
        let long = 32.0 - 4.0 * h + 8.0 * PI;
        for d in [0.5 * h, 0.9 * h] {
            let mut out = shrink_trim(&mut k, &s.0, s.1, &[e], d * unit).unwrap();
            assert!(out.added.is_empty());
            let a = area(&k, &mut out.brep, out.face);
            let want = (whole - long * d) * unit * unit;
            // the moved edge lies within a tenth of the tolerance of its place
            let near = TOL * long * unit + 1e-9 * want;
            assert!(
                (a - want).abs() < near,
                "{unit}, {h} by {d}: {a} not {want}"
            );
        }
        for d in too_far {
            let (why, l) = too_far_by(&mut k, &s, e, d * unit);
            assert_eq!(why, ExtendRefusal::CrossesItself, "{unit}, {h} by {d}");
            let most = h * unit;
            assert!(
                l < most && most - l <= short_of(TOL, d * unit),
                "{unit}, {h} by {d}: {l}"
            );
        }
    }
}

/// A sheet all inside one closed edge, two such heads one above the other on a neck `2 h` wide and
/// 5 long between them: 2 (48 + 9 pi) + 10h + 4 - pi = 100 + 10h + 17 pi. The edge is
/// 30 - 4h + 14 pi long and turns once round, so pulled back `d` it takes its length times `d`
/// less pi d^2 away, up to `d` = h, where the neck's sides meet.
#[test]
fn a_closed_edge_with_a_waist_is_pulled_back_half_its_width() {
    let mut k = Kernel::default();
    let head = |h: f64| {
        [
            On(3.0),
            Left(3.0),
            On(1.0),
            Left(3.0),
            On(2.0 - h),
            Right(1.0),
            On(3.0),
            Right(1.0),
            On(2.0 - h),
            Left(3.0),
            On(1.0),
            Left(3.0),
            On(3.0),
        ]
    };
    for h in [0.6, 1.3] {
        // from the middle of the upper head's top round to that of the lower one's bottom and back
        let round: Vec<Go> = head(h).into_iter().chain(head(h)).collect();
        let edge = LEVEL.curve(&drawn([0.0, 18.0], [-1.0, 0.0], &round));
        let s = LEVEL.face(&mut k, edge, &[]);
        assert_eq!(s.0.edge_list().len(), 1);
        let e = LEVEL.edge(&k, &s.0, [0.0, -1.0]);
        let whole = 100.0 + 10.0 * h + 17.0 * PI;
        let long = 30.0 - 4.0 * h + 14.0 * PI;
        for d in [0.5 * h, 0.9 * h] {
            let mut out = shrink_trim(&mut k, &s.0, s.1, &[e], d).unwrap();
            let a = area(&k, &mut out.brep, out.face);
            let want = whole - long * d + PI * d * d;
            assert!((a - want).abs() < TOL * long, "{h} by {d}: {a} not {want}");
        }
        for d in [h, 2.0 * h] {
            let (why, l) = too_far_by(&mut k, &s, e, d);
            assert_eq!(why, ExtendRefusal::CrossesItself, "{h} by {d}");
            assert!(l < h && h - l <= short_of(TOL, d), "{h} by {d}: {l}");
        }
    }
}

/// The curve drawn on the half cylinder of radius 10, x along its circles from its middle ruling
/// (0, 10) and y up it: exactly on it. With `u` the tangent of half the angle `x / 10`, a
/// quadratic of the parameter as `y` is, its point is (-20 u, 10 (1 - u^2), y (1 + u^2)) over
/// 1 + u^2: rational of degree 6.
pub(super) fn on_half_cylinder(drawn: &[([f64; 2], bool)]) -> Curve {
    let choose = |n: usize, i: usize| (0..i).fold(1.0, |c, j| c * (n - j) as f64 / (j + 1) as f64);
    // the product of two polynomials by their Bezier coefficients
    let times = |a: &[f64], b: &[f64]| -> Vec<f64> {
        let (m, n) = (a.len() - 1, b.len() - 1);
        let mut out = vec![0.0; m + n + 1];
        for (i, p) in a.iter().enumerate() {
            for (j, q) in b.iter().enumerate() {
                out[i + j] += choose(m, i) * choose(n, j) / choose(m + n, i + j) * p * q;
            }
        }
        out
    };
    let ones = [1.0; 5];
    let mut net: Vec<CPoint> = Vec::new();
    for i in (0..drawn.len() - 1).step_by(2) {
        let p = [drawn[i].0, drawn[i + 1].0, drawn[i + 2].0];
        let u = p.map(|[x, _]| det::tan(x / 20.0));
        let square = times(&u, &u);
        let w: Vec<f64> = square.iter().map(|s| 1.0 + s).collect();
        let less: Vec<f64> = square.iter().map(|s| 1.0 - s).collect();
        let (x, y) = (times(&u, &ones), times(&less, &ones[..3]));
        let (z, w) = (times(&p.map(|[_, y]| y), &w), times(&w, &ones[..3]));
        let points = x.iter().zip(&y).zip(z.iter().zip(&w));
        // the first of a piece is the last of the one before
        net.extend(
            points
                .skip(usize::from(i > 0))
                .map(|((x, y), (&z, &w))| CPoint {
                    x: -20.0 * x,
                    y: 10.0 * y,
                    z,
                    w,
                }),
        );
    }
    end_to_end(&net, 6)
}

/// The same on a curved face, the half cylinder of radius 10: a neck 2 wide between two rulings,
/// its corners smooth curves on the cylinder from tangent to tangent. Unrolled, the edge turns as
/// far to the left as to the right, so it takes its length times `d` away here too; the neck's
/// sides, 1 either side of the middle ruling along the circles, meet at 1.
#[test]
fn an_edge_along_both_sides_of_a_neck_on_a_cylinder_is_pulled_back_half_its_width() {
    let mut k = Kernel::default();
    let top = drawn(
        [8.0, 6.0],
        [-1.0, 0.0],
        &[
            On(6.0),
            Right(1.0),
            On(3.0),
            Right(1.0),
            Left(4.0),
            Left(4.0),
            On(4.0),
            Left(4.0),
            Left(4.0),
            Right(1.0),
            On(3.0),
            Right(1.0),
            On(6.0),
        ],
    );
    let side = |x: f64, z: f64| [-10.0 * det::sin(x / 10.0), 10.0 * det::cos(x / 10.0), z];
    let foot = drawn([-8.0, 0.0], [1.0, 0.0], &[On(16.0)]);
    let surface = half_cylinder(&k);
    let mut s = face_on(
        &mut k,
        surface,
        vec![
            (on_half_cylinder(&top), OrientType::Same),
            (line(side(-8.0, 6.0), side(-8.0, 0.0)), OrientType::Same),
            (on_half_cylinder(&foot), OrientType::Same),
            (line(side(8.0, 0.0), side(8.0, 6.0)), OrientType::Same),
        ],
    );
    let e = edge_at(&k, &s.0, side(0.0, 19.0));
    let long = crate::topology::edge::evaluation_curve(&s.0, e)
        .unwrap()
        .unwrap();
    let long = long
        .length(&k, &s.0.edge(e).unwrap().interval, 1e-9)
        .unwrap();
    let whole = area(&k, &mut s.0, s.1);
    let mut out = shrink_trim(&mut k, &s.0, s.1, &[e], 0.8).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    let want = whole - 0.8 * long;
    assert!((a - want).abs() < 1e-5 * want, "{a} not {want}");
    let (why, l) = too_far_by(&mut k, &s, e, 2.0);
    assert_eq!(why, ExtendRefusal::CrossesItself);
    assert!(l < 1.0 && 1.0 - l <= short_of(TOL, 2.0), "{l}");
}

/// An edge whose tight bends are neither at its ends nor at its middle, which run straight: the
/// 16 by 6 sheet with a bump on its top, 5 wide and 4 high, its outer corners of radius 1 and its
/// inner ones of radius 2: 96 + 20 - 2 (1 - pi/4) + 2 (4 - pi) = 122 - 1.5 pi, the edge 12 + 3 pi
/// long. Pulled back 0.5 it takes half its length away; past 1 its offset turns back on itself at
/// the outer corners: folded, the longest 1, less the radius of 1.5e-4 the corners must keep to be
/// built (measured).
#[test]
fn an_edge_that_bends_tightly_between_its_ends_and_its_middle_folds_there() {
    let mut k = Kernel::default();
    let top = drawn(
        [8.0, 6.0],
        [-1.0, 0.0],
        &[
            On(1.0),
            Right(2.0),
            On(1.0),
            Left(1.0),
            On(3.0),
            Left(1.0),
            On(1.0),
            Right(2.0),
            On(6.0),
        ],
    );
    let s = LEVEL.face(&mut k, LEVEL.curve(&top), &UNDER);
    let e = LEVEL.edge(&k, &s.0, [2.5, 10.0]);
    let mut out = shrink_trim(&mut k, &s.0, s.1, &[e], 0.5).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    assert!((a - (116.0 - 3.0 * PI)).abs() < 1e-5, "{a}");
    for d in [1.2, 2.0] {
        let (why, l) = too_far_by(&mut k, &s, e, d);
        assert_eq!(why, ExtendRefusal::Folds, "{d}");
        assert!(l < 1.0 && 1.0 - l < 2e-4, "{d}: {l}");
    }
}

/// Why pulling back `e` by `d` is not supported.
fn not_supported(k: &mut Kernel, (b, f): &(Brep, FaceId), e: EdgeId, d: f64) -> &'static str {
    match shrink_trim(k, b, *f, &[e], d) {
        Err(SolidError::Unsupported { reason, .. }) => reason,
        Err(e) => panic!("{d}: {e:?}"),
        Ok(mut out) => panic!("{d} built: {}", area(k, &mut out.brep, out.face)),
    }
}

/// A drop: the cubic with control points (0, 0), (10, 10), (-10, 10), (0, 0), one closed edge that
/// leaves (0, 0) along (1, 1) and comes back to it along (1, -1), square to it. Its offset's ends
/// part or cross there at every distance: refused for the corner, by 0.5 and by 50, where the
/// offset is turned over as well, not as an edge the face does not have.
#[test]
fn a_closed_edge_with_a_corner_where_it_closes_is_refused_for_it() {
    let mut k = Kernel::default();
    let drop = [[0.0, 0.0], [10.0, 10.0], [-10.0, 10.0], [0.0, 0.0]].map(|p| LEVEL.at(p));
    let drop = Curve::from(crate::primitive::api_curves::create_curve(&drop).unwrap());
    let s = LEVEL.face(&mut k, drop, &[]);
    assert_eq!(s.0.edge_list().len(), 1);
    let e = LEVEL.edge(&k, &s.0, [0.0, 7.5]);
    for d in [0.5, 50.0] {
        let why = not_supported(&mut k, &s, e, d);
        assert!(why.contains("a corner where it closes"), "{d}: {why}");
    }
}

/// One edge that is a sheet's roof, up from (20, 10) to (10, 15) and down to (0, 10): its two
/// halves moved in part at the ridge, whatever the distance.
#[test]
fn an_edge_with_a_corner_within_it_is_refused_for_it() {
    let mut k = Kernel::default();
    let roof = [
        [20.0, 10.0],
        [15.0, 12.5],
        [10.0, 15.0],
        [5.0, 12.5],
        [0.0, 10.0],
    ];
    let sides = [[0.0, 10.0], [0.0, 0.0], [20.0, 0.0], [20.0, 10.0]];
    let (surface, curves) = LEVEL.bounded(LEVEL.curve(&roof.map(|p| (p, false))), &sides);
    let s = face_unchecked(&mut k, surface, curves);
    let e = LEVEL.edge(&k, &s.0, [15.0, 12.5]);
    for d in [1.0, 60.0] {
        let why = not_supported(&mut k, &s, e, d);
        assert!(why.contains("a corner within it"), "{d}: {why}");
    }
}

/// The longest is named however far past it the distance asked is: the side x = 20 of the 20
/// square, asked for a million. The search closes to a millionth of the longest itself, not of the
/// distance asked (1): within [`short_of`] of 20 for a request of 20.
#[test]
fn a_distance_far_too_long_still_names_the_longest_pull_back() {
    let mut k = Kernel::default();
    let s = square(&mut k);
    let e = edge_at(&k, &s.0, [20.0, 10.0, 0.0]);
    let (why, l) = too_far_by(&mut k, &s, e, 1.0e6);
    assert_eq!(why, ExtendRefusal::PastFarSide);
    let tol = s.0.tolerance();
    assert!(l < 20.0 && 20.0 - l <= short_of(tol, 20.0), "{l}");
}

/// A curve crosses itself where two parts of it that do not follow one another meet: the cubic
/// with control points (0, 0), (10, 10), (-6, 10), (4, 0) does (its ends cross over), the arch
/// (0, 0), (0, 10), (10, 10), (10, 0) does not, nor a circle, which only closes.
#[test]
fn a_curve_that_crosses_itself_is_told() {
    let k = Kernel::default();
    let cubic = |p: [[f64; 2]; 4]| {
        let p: Vec<Point3> = p.iter().map(|q| Point3::new(q[0], q[1], 0.0)).collect();
        Curve::from(crate::primitive::api_curves::create_curve(&p).unwrap())
    };
    let looped = cubic([[0.0, 0.0], [10.0, 10.0], [-6.0, 10.0], [4.0, 0.0]]);
    assert!(crosses_itself(&k, &looped, TOL).unwrap());
    // the control points of the cubic with these coefficients of 1, t, t^2 and t^3
    let power = |x: [f64; 4], y: [f64; 4]| {
        let points =
            |[a, b, c, d]: [f64; 4]| [a, a + b / 3.0, a + 2.0 * b / 3.0 + c / 3.0, a + b + c + d];
        let (x, y) = (points(x), points(y));
        cubic([0, 1, 2, 3].map(|i| [x[i], y[i]]))
    };
    // two that cross within the first quarter of their one span: x = 1000 (t - 0.05) (t - 0.15),
    // y = x (t - 0.1) at t = 0.05 and 0.15; and, with s = t - 1/16, x = s^2 - 1/1024, y = 1024 s x
    // at s = -1/32 and 1/32, whose tangents at the quarter's ends and middle are nearly one
    let small = power([7.5, -200.0, 1000.0, 0.0], [-0.75, 27.5, -300.0, 1000.0]);
    assert!(crosses_itself(&k, &small, TOL).unwrap());
    let thin = power(
        [3.0 / 1024.0, -0.125, 1.0, 0.0],
        [-0.1875, 11.0, -192.0, 1024.0],
    );
    assert!(crosses_itself(&k, &thin, TOL).unwrap());
    let arch = cubic([[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]]);
    assert!(!crosses_itself(&k, &arch, TOL).unwrap());
    assert!(!crosses_itself(&k, &arc(0.0, 0.0, 5.0, 0.0, 360.0), TOL).unwrap());
}

/// The face on `surface` bounded by `outline`, with the hole `hole` drawn round counter-clockwise
/// (so its loop runs the other way along it), in one edge or several, each from the last one's end.
pub(super) fn with_hole(
    k: &mut Kernel,
    surface: Surface,
    outline: Vec<(Curve, OrientType)>,
    hole: Vec<Curve>,
) -> (Brep, FaceId) {
    let domain = surface.natural_uv_domain_with_nurb(k).unwrap();
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    b.set_tolerance(TOL);
    let g = Grown {
        surface,
        domain,
        counts: vec![outline.len(), hole.len()],
        curves: outline
            .into_iter()
            .chain(hole.into_iter().rev().map(|c| (c, OrientType::Opposite)))
            .map(|(curve, orientation)| NewCurve {
                from: None,
                curve,
                orientation,
            })
            .collect(),
        run_on: Vec::new(),
        tol: TOL,
    };
    let built = build_into(k, &mut b, g).unwrap();
    assert!(
        check_brep_with_keys(k, &mut b, CheckLevel::Level2, &notify_ref)
            .unwrap()
            .is_valid()
    );
    (b, built.face)
}

/// The level sheet from (-30, -30) to (30, 40), 60 by 70 = 4200, less `hole`.
fn sheet_with(k: &mut Kernel, hole: Curve) -> (Brep, FaceId) {
    let domain = Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0);
    let one = Vec2::new(1.0, 1.0);
    let surface = Surface::from(Plane::new(LEVEL.from, LEVEL.x, LEVEL.y, one, &domain));
    let outline = rectangle(-30.0, -30.0, 30.0, 40.0)
        .into_iter()
        .map(|c| (c, OrientType::Same))
        .collect();
    with_hole(k, surface, outline, vec![hole])
}

/// The hole of [`a_closed_edge_with_a_waist_is_pulled_back_half_its_width`]'s outline, one edge
/// 30 - 4h + 14 pi long round 100 + 10h + 17 pi. Moved `d` into it, it takes its length times `d`
/// less pi d^2 off the hole, up to h, where the sides of its waist meet: past it the hole would
/// cross itself, the longest h. Moved into the face, the waist opens and the hole takes its length
/// times `d` and pi d^2 more, up to 1, the radius of the four corners of the waist: folded there.
#[test]
fn a_hole_with_a_waist_moves_half_its_width_into_itself() {
    let mut k = Kernel::default();
    let h = 0.6;
    let head = [
        On(3.0),
        Left(3.0),
        On(1.0),
        Left(3.0),
        On(2.0 - h),
        Right(1.0),
        On(3.0),
        Right(1.0),
        On(2.0 - h),
        Left(3.0),
        On(1.0),
        Left(3.0),
        On(3.0),
    ];
    let round = [head, head].concat();
    let s = sheet_with(
        &mut k,
        LEVEL.curve(&drawn([0.0, 18.0], [-1.0, 0.0], &round)),
    );
    let at = [[0.0, 18.0]];
    let whole = 100.0 + 10.0 * h + 17.0 * PI;
    let long = 30.0 - 4.0 * h + 14.0 * PI;
    for d in [0.5 * h, 0.9 * h, -0.5] {
        let (a, added) = moved(&mut k, &s, &at, d);
        let want = 4200.0 - (whole - long * d + PI * d * d);
        assert!((a - want).abs() < TOL * long, "{d}: {a} not {want}");
        assert_eq!(added, 0);
    }
    for (d, kind, most) in [
        (h, ExtendRefusal::CrossesItself, h),
        (2.0 * h, ExtendRefusal::CrossesItself, h),
        (-1.5, ExtendRefusal::Folds, 1.0),
    ] {
        let (why, l) = refused(&mut k, &s, &at, d);
        assert_eq!(why, kind, "{d}");
        assert!(l.is_some_and(|l| l < most && most - l < 2e-4), "{d}: {l:?}");
    }
}

/// A hole round three sides of a head on a neck `2 h` wide, [`necked`]'s: the face runs into it
/// from below. Drawn round, it runs along that head from (-8, 6) to (8, 6) and back outside it,
/// 22 by 19 with corners of radius 3: 382 + 9 pi less the head and neck, 52 + 10h + 8 pi, so
/// 330 - 10h + pi, and 74 - 4h + 14 pi long. Moved `d` into the face it takes its length times `d`
/// and pi d^2 more, up to h, where the neck of the face is gone.
#[test]
fn a_hole_round_a_neck_of_the_face_is_pulled_back_half_its_width() {
    let mut k = Kernel::default();
    let h = 1.0;
    let round = [
        On(7.0 - h),
        Left(1.0),
        On(3.0),
        Left(1.0),
        On(2.0 - h),
        Right(3.0),
        On(1.0),
        Right(3.0),
        On(6.0),
        Right(3.0),
        On(1.0),
        Right(3.0),
        On(2.0 - h),
        Left(1.0),
        On(3.0),
        Left(1.0),
        On(7.0 - h),
        Left(3.0),
        On(13.0),
        Left(3.0),
        On(16.0),
        Left(3.0),
        On(13.0),
        Left(3.0),
    ];
    let s = sheet_with(&mut k, LEVEL.curve(&drawn([-8.0, 6.0], [1.0, 0.0], &round)));
    let at = [[0.0, 25.0]];
    let whole = 330.0 - 10.0 * h + PI;
    let long = 74.0 - 4.0 * h + 14.0 * PI;
    for d in [0.5 * h, 0.9 * h] {
        let (a, _) = moved(&mut k, &s, &at, -d);
        let want = 4200.0 - (whole + long * d + PI * d * d);
        assert!((a - want).abs() < TOL * long, "{d}: {a} not {want}");
    }
    let (why, l) = refused(&mut k, &s, &at, -2.0 * h);
    assert_eq!(why, ExtendRefusal::CrossesItself);
    assert!(l.is_some_and(|l| l < h && h - l < 1e-4), "{l:?}");
}

/// [`a_closed_edge_with_a_corner_where_it_closes_is_refused_for_it`]'s drop as a hole, moved into
/// itself and into the face, by a little and by far too much: the corner is why.
#[test]
fn a_hole_with_a_corner_where_it_closes_is_refused_for_it() {
    let mut k = Kernel::default();
    let drop = [[0.0, 0.0], [10.0, 10.0], [-10.0, 10.0], [0.0, 0.0]].map(|p| LEVEL.at(p));
    let drop = Curve::from(crate::primitive::api_curves::create_curve(&drop).unwrap());
    let (b, f) = sheet_with(&mut k, drop);
    let e = LEVEL.edge(&k, &b, [0.0, 7.5]);
    for d in [0.5, 50.0] {
        for out in [
            shrink_trim(&mut k, &b, f, &[e], d),
            extend_hole_trim(&mut k, &b, f, &[e], d),
        ] {
            match out {
                Err(SolidError::Unsupported { reason, .. }) => {
                    assert!(reason.contains("a corner where it closes"), "{d}: {reason}");
                }
                other => panic!("{d}: {:?}", other.map(|_| ())),
            }
        }
    }
}

/// A smooth hole in a whole tube (radius 10, 20 high, its seam at (10, 0)), 4 by 4 about the point
/// 8 round from the ruling (0, 10) toward the seam, 5 pi round from it, and 10 up. Moved 4 into the
/// face it takes its length times 4 and 16 pi more. Its nearest side is 10 round from that ruling,
/// so it reaches the seam at 5 pi - 10 = 5.7079..., while the rims are 8 from it: refused by 7 for
/// the seam, which nobody sees, the longest up to it.
#[test]
fn a_hole_in_a_tube_is_refused_where_it_reaches_the_seam() {
    let mut k = Kernel::default();
    let hole = drawn(
        [-8.0, 8.0],
        [1.0, 0.0],
        &[Left(2.0), Left(2.0), Left(2.0), Left(2.0)],
    );
    let outline = vec![
        (seam::circle(0.0, 10.0), OrientType::Same),
        (line([10.0, 0.0, 0.0], [10.0, 0.0, 20.0]), OrientType::Same),
        (seam::circle(20.0, 10.0), OrientType::Opposite),
        (line([10.0, 0.0, 20.0], [10.0, 0.0, 0.0]), OrientType::Same),
    ];
    let surface = seam::round_surface(&k, 10.0, 10.0, 20.0);
    let hole = on_half_cylinder(&hole);
    let long = hole.length(&k, &hole.natural_interval(), 1e-9).unwrap();
    let (mut b, f) = with_hole(&mut k, surface, outline, vec![hole]);
    let whole = area(&k, &mut b, f);
    let side = [10.0 * det::sin(1.0), 10.0 * det::cos(1.0), 10.0];
    let e = edge_at(&k, &b, side);
    let mut out = shrink_trim(&mut k, &b, f, &[e], 4.0).unwrap();
    let a = area(&k, &mut out.brep, out.face);
    let want = whole - 4.0 * long - 16.0 * PI;
    assert!((a - want).abs() < 1e-5 * want, "{a} not {want}");
    let (why, l) = too_far_by(&mut k, &(b, f), e, 7.0);
    assert_eq!(why, ExtendRefusal::ReachesSeam);
    let most = 5.0 * PI - 10.0;
    assert!(l < most && most - l <= short_of(TOL, 7.0), "{l}");
}
