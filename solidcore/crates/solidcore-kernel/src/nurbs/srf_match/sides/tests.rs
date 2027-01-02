//! Several sides matched at once: neighbours cut from one surface (a polynomial graph, a cylinder,
//! a sphere), held on two to four sides; neighbours that disagree at a corner, refused or measured;
//! and what the rest of the face does.

use super::*;
use std::f64::consts::FRAC_PI_2;
use std::rc::Rc;

type CurveAt = Box<dyn Fn(f64) -> Option<(Vec3, Vec3)>>;

/// A target surface in closed form.
#[derive(Clone)]
struct Shape {
    /// The partials at the parameters of a point on it.
    partials: Rc<dyn Fn(Vec3) -> Partials>,
    /// A signed distance from it, to first order.
    off: Rc<dyn Fn(Vec3) -> f64>,
}

fn table(f: impl Fn(usize, usize) -> Vec3) -> Partials {
    let mut t: Partials = [[Vec3::ZERO; 5]; 5];
    for (i, row) in t.iter_mut().enumerate() {
        for (j, d) in row.iter_mut().enumerate() {
            *d = f(i, j);
        }
    }
    t
}

/// z = f(x, y), `f(i, j, x, y)` its partials, x and y its parameters.
fn graph(f: impl Fn(usize, usize, f64, f64) -> f64 + 'static) -> Shape {
    let f = Rc::new(f);
    let g = f.clone();
    Shape {
        partials: Rc::new(move |p| {
            table(|i, j| {
                let z = f(i, j, p.x, p.y);
                match (i, j) {
                    (0, 0) => Vec3::new(p.x, p.y, z),
                    (1, 0) => Vec3::new(1.0, 0.0, z),
                    (0, 1) => Vec3::new(0.0, 1.0, z),
                    _ => Vec3::new(0.0, 0.0, z),
                }
            })
        }),
        off: Rc::new(move |p| p.z - g(0, 0, p.x, p.y)),
    }
}

/// -((x-15)² + (y-15)²)/200 + twist (x-15)(y-15) + cubic ((x-15)³ + (y-15)³), by its partials.
fn dome(twist: f64, cubic: f64) -> Shape {
    graph(move |i, j, x, y| {
        let (x, y) = (x - 15.0, y - 15.0);
        // The k-th derivative of -t²/200 + cubic t³.
        let one = |k: usize, t: f64| match k {
            0 => -t * t / 200.0 + cubic * t * t * t,
            1 => -t / 100.0 + 3.0 * cubic * t * t,
            2 => -0.01 + 6.0 * cubic * t,
            3 => 6.0 * cubic,
            _ => 0.0,
        };
        match (i, j) {
            (0, 0) => one(0, x) + one(0, y) + twist * x * y,
            (1, 0) => one(1, x) + twist * y,
            (0, 1) => one(1, y) + twist * x,
            (1, 1) => twist,
            (_, 0) => one(i, x),
            (0, _) => one(j, y),
            _ => 0.0,
        }
    })
}

/// a + b x + c y + d x y.
fn bilinear(a: f64, b: f64, c: f64, d: f64) -> Shape {
    graph(move |i, j, x, y| match (i, j) {
        (0, 0) => a + b * x + c * y + d * x * y,
        (1, 0) => b + d * y,
        (0, 1) => c + d * x,
        (1, 1) => d,
        _ => 0.0,
    })
}

/// The i-th derivative of (sin t, cos t).
fn turn(t: f64, i: usize) -> (f64, f64) {
    let t = t + i as f64 * FRAC_PI_2;
    (det::sin(t), det::cos(t))
}

/// The cylinder of radius `r` along y whose top runs through the y axis, by angle and height.
fn cylinder(r: f64) -> Shape {
    Shape {
        partials: Rc::new(move |p| {
            let angle = det::atan2(p.x, p.z + r);
            table(|i, j| {
                let (s, c) = turn(angle, i);
                let ring = if j == 0 {
                    Vec3::new(r * s, 0.0, r * c)
                } else {
                    Vec3::ZERO
                };
                let rest = match (i, j) {
                    (0, 0) => Vec3::new(0.0, p.y, -r),
                    (0, 1) => Vec3::new(0.0, 1.0, 0.0),
                    _ => Vec3::ZERO,
                };
                ring + rest
            })
        }),
        off: Rc::new(move |p| (p.x * p.x + (p.z + r) * (p.z + r)).sqrt() - r),
    }
}

/// The sphere of radius `r` about (0, 0, -r), by longitude about the y axis and latitude.
fn sphere(r: f64) -> Shape {
    Shape {
        partials: Rc::new(move |p| {
            let ring = (p.x * p.x + (p.z + r) * (p.z + r)).sqrt();
            let (around, up) = (det::atan2(p.x, p.z + r), det::atan2(p.y, ring));
            table(|i, j| {
                let ((s, c), (su, cu)) = (turn(around, i), turn(up, j));
                let pole = if i == 0 { r * su } else { 0.0 };
                let centre = if (i, j) == (0, 0) { -r } else { 0.0 };
                Vec3::new(r * s * cu, pole, r * c * cu + centre)
            })
        }),
        off: Rc::new(move |p| (p - Vec3::new(0.0, 0.0, -r)).length() - r),
    }
}

/// A curve by its share, its derivative by central differences of `f` (only its direction and
/// length are read, to about 1e-10).
fn curve(f: impl Fn(f64) -> Vec3 + 'static) -> CurveAt {
    const H: f64 = 1e-3;
    Box::new(move |t| {
        let d = f(t - 2.0 * H) - f(t - H) * 8.0 + f(t + H) * 8.0 - f(t + 2.0 * H);
        Some((f(t), d * (1.0 / (12.0 * H))))
    })
}

struct Neighbour {
    side: Boundary,
    order: usize,
    shape: Shape,
    chain: Vec<CurveAt>,
    carried: Option<Carried>,
    runs_along: Option<bool>,
}

/// The neighbour of a 30 x 30 square on `side`, its edge the graph's over that side, run evenly.
fn beside_square(side: Boundary, order: usize, shape: Shape) -> Neighbour {
    beside_at_pace(side, order, shape, |t| t, 3)
}

/// The same with the edge's place along the side a function of its parameter.
fn beside_at_pace(
    side: Boundary,
    order: usize,
    shape: Shape,
    pace: fn(f64) -> f64,
    degree: usize,
) -> Neighbour {
    let on = shape.off.clone();
    let edge = curve(move |t| {
        let t = 30.0 * pace(t);
        let p = match side {
            Boundary::Left => Vec3::new(0.0, t, 0.0),
            Boundary::Right => Vec3::new(30.0, t, 0.0),
            Boundary::Bottom => Vec3::new(t, 0.0, 0.0),
            Boundary::Top => Vec3::new(t, 30.0, 0.0),
        };
        Vec3::new(p.x, p.y, -on(p))
    });
    Neighbour {
        side,
        order,
        shape,
        chain: vec![edge],
        carried: Some(Carried {
            degree,
            knots: Vec::new(),
        }),
        runs_along: None,
    }
}

const LIMITS: SidesLimits = SidesLimits {
    gap: 1e-5,
    angle: 8.7e-4,
    curvature: 5e-3,
    change: 5e-2,
    corner: 1e-3,
};

fn run(s: &Surface, n: &[Neighbour]) -> std::result::Result<SidesMatched, SidesRefused> {
    run_to(s, n, &LIMITS)
}

fn run_to(
    s: &Surface,
    n: &[Neighbour],
    limits: &SidesLimits,
) -> std::result::Result<SidesMatched, SidesRefused> {
    run_polled(s, n, limits, &|| Ok(())).unwrap()
}

fn run_polled(
    s: &Surface,
    n: &[Neighbour],
    limits: &SidesLimits,
    poll: &dyn Fn() -> Result<()>,
) -> Result<std::result::Result<SidesMatched, SidesRefused>> {
    let partials: Vec<_> = n
        .iter()
        .map(|n| move |p: Vec3, _: Vec3, _: Vec3| Some((n.shape.partials)(p)))
        .collect();
    let asks: Vec<SideAsk<'_>> = n
        .iter()
        .zip(&partials)
        .map(|(n, partials)| SideAsk {
            side: n.side,
            order: n.order,
            chain: n.chain.iter().map(|c| &**c as ChainCurve<'_>).collect(),
            partials,
            carried: n.carried.clone(),
            runs_along: n.runs_along,
        })
        .collect();
    match_sides(s, &asks, limits, poll)
}

/// The clamped surface of degree `p` both ways on `spans` even spans, its control point (i, j) at
/// the abscissae mapped to the box [x0, x1] x [y0, y1], put where `f` has it.
fn net(
    p: usize,
    spans: usize,
    [x0, x1, y0, y1]: [f64; 4],
    f: impl Fn(f64, f64) -> Vec3,
) -> Surface {
    let mut knots = vec![0.0; p + 1];
    knots.extend((1..spans).map(|i| i as f64 / spans as f64));
    knots.extend(vec![1.0; p + 1]);
    let count = p + spans;
    let g = |i: usize| knots[i + 1..=i + p].iter().sum::<f64>() / p as f64;
    let point = |i, j| CPoint::from_point(f(x0 + (x1 - x0) * g(i), y0 + (y1 - y0) * g(j)));
    let rows = (0..count)
        .map(|i| (0..count).map(|j| point(i, j)).collect())
        .collect();
    Surface::new(rows, p, p, knots.clone(), knots.clone()).unwrap()
}

/// A flat 30 x 30 square 2 above z = 0.
fn square() -> Surface {
    net(1, 1, [0.0, 30.0, 0.0, 30.0], |x, y| Vec3::new(x, y, 2.0))
}

fn point(s: &Surface, u: f64, v: f64) -> Vec3 {
    surface_point(s, u, v).unwrap()
}

const SIDES: [Boundary; 4] = [
    Boundary::Left,
    Boundary::Bottom,
    Boundary::Right,
    Boundary::Top,
];

/// Every side of `made` leaves its neighbour as its order says: along the sections from the side,
/// the distance from the neighbour's surface at the depths 0.04 and 0.02 falls by 2^(order + 1)
/// (to 20 percent, for the terms after that one), unless it is under `floor`. That is read from the
/// finished surface and the neighbour's equation alone.
fn assert_contact(made: &SidesMatched, n: &[Neighbour], floor: f64) {
    assert_contact_to(0.04, made, n, floor);
}

/// The same read at `deep` and half of it. The terms after the first count for more the larger a
/// part of the first span `deep` is, so a net of many spans is read nearer the side.
fn assert_contact_to(deep: f64, made: &SidesMatched, n: &[Neighbour], floor: f64) {
    for (i, n) in n.iter().enumerate() {
        for f in [0.0, 0.07, 0.33, 0.5, 0.81, 1.0] {
            let off = |depth: f64| {
                let (u, v) = match n.side {
                    Boundary::Left => (depth, f),
                    Boundary::Right => (1.0 - depth, f),
                    Boundary::Bottom => (f, depth),
                    Boundary::Top => (f, 1.0 - depth),
                };
                (n.shape.off)(point(&made.surface, u, v)).abs()
            };
            assert!(off(0.0) < LIMITS.gap, "side {i} at {f}: {} off", off(0.0));
            let (far, near) = (off(deep), off(deep / 2.0));
            let fall = f64::from(2u32.pow(n.order as u32 + 1)) * 0.8;
            assert!(
                far < floor || far > fall * near,
                "side {i}, order {}, at {f}: {far:e} then {near:e}",
                n.order
            );
        }
    }
}

/// Every seam measured under these: the gap, the angle, the curvature and its change.
fn assert_under(made: &SidesMatched, gap: f64, angle: f64, curvature: f64, change: f64) {
    for s in &made.seams {
        assert!(
            s.gap < gap && s.angle < angle && s.curvature < curvature && s.change < change,
            "{s:?}"
        );
    }
}

fn assert_held(made: &SidesMatched, order: usize, what: &str) {
    for s in &made.seams {
        assert_eq!(s.held(order, &LIMITS), Some(order), "{what}: {s:?}");
    }
}

/// The net's highest control point numbers and its degrees.
fn size_of(s: &Surface) -> (usize, usize, (usize, usize)) {
    (s.n(), s.m(), s.degrees())
}

/// Four neighbours that are parts of one dome: a flat square 2 above it meets all four in
/// curvature, to rounding, on one span each way. Six rows are what two sides of three rows need, so
/// the net is 6 x 6 of degree 5. With a twist term the corners' mixed derivative is not 0, and both
/// neighbours of each corner have the same: it holds too.
#[test]
fn four_sides_of_one_surface_hold_together_in_curvature() {
    for twist in [0.0, 1.0 / 300.0] {
        let n: Vec<_> = SIDES
            .iter()
            .map(|s| beside_square(*s, 2, dome(twist, 0.0)))
            .collect();
        let made = run(&square(), &n).unwrap();
        assert_eq!(size_of(&made.surface), (5, 5, (5, 5)));
        assert_under(&made, 1e-10, 1e-10, 1e-10, 1.0);
        assert!(made.conflicts.is_empty() && !made.folds, "{made:?}");
        assert_contact(&made, &n, 1e-10);
    }
}

/// The same with a cubic term and the change of curvature asked for: 8 rows, degree 7.
#[test]
fn four_sides_of_one_surface_hold_together_in_the_change_of_curvature() {
    let n: Vec<_> = SIDES
        .iter()
        .map(|s| beside_square(*s, 3, dome(1.0 / 300.0, 1.0 / 5000.0)))
        .collect();
    let made = run(&square(), &n).unwrap();
    assert_eq!(size_of(&made.surface), (7, 7, (7, 7)));
    assert_under(&made, 1e-10, 1e-10, 1e-10, 1e-10);
    assert_contact(&made, &n, 1e-10);
}

/// Two sides that meet at (0, 0), and the two not asked for: the corner opposite both stays at
/// z = 2, and the corner (30, 0) goes to the end of the front neighbour's edge, where the dome is
/// -(15² + 15²)/200 - 15 · 15/300 = -3.
#[test]
fn two_adjacent_sides_hold_and_the_far_corner_stays() {
    let n = [Boundary::Left, Boundary::Bottom].map(|s| beside_square(s, 2, dome(1.0 / 300.0, 0.0)));
    let made = run(&square(), &n).unwrap();
    assert_under(&made, 1e-10, 1e-10, 1e-10, 1.0);
    assert_contact(&made, &n, 1e-10);
    for (u, v, z) in [
        (1.0, 1.0, 2.0),
        (1.0, 0.0, -3.0),
        (0.0, 1.0, -3.0),
        (0.0, 0.0, -1.5),
    ] {
        let p = point(&made.surface, u, v);
        let want = Vec3::new(30.0 * u, 30.0 * v, z);
        assert!((p - want).length() < 1e-9, "{u} {v}: {p:?}");
    }
}

/// Two opposite sides on level neighbours at z = 0: both sides' rows go down by 2, and the least
/// bending between them is none, so the whole square lies on z = 0.
#[test]
fn two_opposite_sides_on_one_plane_give_the_plane() {
    let n = [Boundary::Left, Boundary::Right]
        .map(|s| beside_square(s, 1, bilinear(0.0, 0.0, 0.0, 0.0)));
    let made = run(&square(), &n).unwrap();
    for i in 0..=6 {
        for j in 0..=6 {
            let (u, v) = (f64::from(i) / 6.0, f64::from(j) / 6.0);
            let p = point(&made.surface, u, v);
            let want = Vec3::new(30.0 * u, 30.0 * v, 0.0);
            assert!((p - want).length() < 1e-9, "{p:?}");
        }
    }
}

/// Sides of orders 0, 1, 2 and 3 in one match, and the same sides listed the other way round.
#[test]
fn mixed_orders_hold_and_the_order_of_the_list_does_not_matter() {
    let list = || -> Vec<Neighbour> {
        let sides = SIDES.iter().enumerate();
        sides
            .map(|(k, s)| beside_square(*s, k, dome(1.0 / 300.0, 0.0)))
            .collect()
    };
    let (n, mut back) = (list(), list());
    back.reverse();
    let made = run(&square(), &n).unwrap();
    let other = run(&square(), &back).unwrap();
    assert_under(&made, 1e-9, 1e-9, 1e-9, 1e-9);
    assert_contact(&made, &n, 1e-9);
    assert_eq!(size_of(&made.surface), size_of(&other.surface));
    for i in 0..=made.surface.n() {
        for j in 0..=made.surface.m() {
            let at = |s: &Surface| s.cpt(i, j).unwrap().to_euclid();
            let d = (at(&made.surface) - at(&other.surface)).length();
            assert!(d < 1e-10, "{i} {j}: {d:e}");
        }
    }
}

/// Neighbours whose tangent planes agree at the corner and whose twists do not: along x = 0 the
/// left one (z = xy/300) leans by y/300, along y = 0 the front one (z = 0) is level, so
/// the second fundamental form on the two edges' directions is 1/300 and 0 there. Both edges are met; no surface meets both planes all along.
#[test]
fn a_twist_that_disagrees_at_the_corner_is_named_and_measured() {
    let n = [
        beside_square(Boundary::Left, 1, bilinear(0.0, 0.0, 0.0, 1.0 / 300.0)),
        beside_square(Boundary::Bottom, 1, bilinear(0.0, 0.0, 0.0, 0.0)),
    ];
    let made = run(&square(), &n).unwrap();
    let [conflict] = made.conflicts.as_slice() else {
        panic!("{:?}", made.conflicts)
    };
    assert_eq!(conflict.sides, [0, 1]);
    assert!(conflict.at.length() < 1e-9, "{conflict:?}");
    let worst = made.seams.iter().map(|s| s.angle).fold(0.0, f64::max);
    assert!((0.05..1.0).contains(&worst.to_degrees()), "{worst}");
    for s in &made.seams {
        assert!(s.gap < 1e-9, "{s:?}");
    }
    assert!(made.seams.iter().any(|s| s.held(1, &LIMITS) == Some(0)));
    let count = made.surface.n();
    assert!(count < 8, "the spans are not squeezed: {count}");
}

/// The same disagreement at the corner (0, 0), and a third side that has none: its edge,
/// z = 2 (1 - cos(y / 4)), waves over 30, so that the first halvings do not yet bring it nearer by the
/// factor a settled one does. It is held all the same, and the corner named.
#[test]
fn a_side_beside_a_disagreement_is_still_held() {
    let wave = graph(|i, j, _, y| match (i, j) {
        (0, 0) => 2.0 - 2.0 * det::cos(y / 4.0),
        // The j-th derivative of -2 cos(y / 4).
        (0, j) => -2.0 * det::powi(0.25, j as i32) * turn(y / 4.0, j).1,
        _ => 0.0,
    });
    let mut right = beside_square(Boundary::Right, 1, wave);
    right.carried = None;
    let n = [
        beside_square(Boundary::Left, 1, bilinear(0.0, 0.0, 0.0, 1.0 / 300.0)),
        beside_square(Boundary::Bottom, 1, bilinear(0.0, 0.0, 0.0, 0.0)),
        right,
    ];
    let made = run(&square(), &n).unwrap();
    println!("beside: {:?} {:?}", size_of(&made.surface), made.seams);
    assert!(matches!(made.conflicts.as_slice(), [c] if c.sides == [0, 1]));
    assert_eq!(made.seams[2].held(1, &LIMITS), Some(1));
    for s in &made.seams {
        assert!(s.gap < LIMITS.gap, "{s:?}");
    }
}

/// The patch with the section `rows` (x, z), the same at y = 0 and y = 30, of one span.
fn swept(rows: &[(f64, f64)]) -> Surface {
    swept_over(1.0, rows)
}

/// That with its knots across from 0 to `range`.
fn swept_over(range: f64, rows: &[(f64, f64)]) -> Surface {
    let row = |(x, z): &(f64, f64)| {
        let at = |y| CPoint::from_point(Vec3::new(*x, y, *z));
        vec![at(0.0), at(30.0)]
    };
    let p = rows.len() - 1;
    let u = [vec![0.0; p + 1], vec![range; p + 1]].concat();
    let rows = rows.iter().map(row).collect();
    Surface::new(rows, p, 1, u, vec![0.0, 0.0, 1.0, 1.0]).unwrap()
}

/// `made` is [`swept`] of `rows`.
fn assert_swept(made: &SidesMatched, rows: &[(f64, f64)], what: &str) {
    assert_eq!(made.surface.n() + 1, rows.len(), "{what}");
    for (i, (x, z)) in rows.iter().enumerate() {
        let p = made.surface.cpt(i, 0).unwrap().to_euclid();
        let off = (p - Vec3::new(*x, 0.0, *z)).length();
        assert!(off < 1e-9, "{what}, row {i}: {p:?}, not {x} {z}");
    }
}

/// A plane beside the square, straight along y: on the left through x = 0 (`down` of it lost for
/// each 1 towards -x), on the right through x = 30 the same way out. Its face lies outside: on the
/// left the boundary runs the chain's way (+y), counter-clockwise about the normal up, and on the right
/// against it.
fn falling(side: Boundary, order: usize, down: f64) -> Neighbour {
    let left = side == Boundary::Left;
    let shape = if left {
        bilinear(0.0, down, 0.0, 0.0)
    } else {
        bilinear(30.0 * down, -down, 0.0, 0.0)
    };
    let mut n = beside_square(side, order, shape);
    n.runs_along = Some(left);
    n
}

/// A patch that starts from x = 0 with the row (`second`, 15) after it and ends at (30, 0). Put in
/// the plane z = 0 the row keeps its x, which goes on from a neighbour at x < 0 for a positive one.
/// Where the face starts back over its neighbour, or straight up, it is turned: half of the length
/// of the way it leaves, sqrt(10² + 15²) = 18.03 or 15, goes on from the neighbour. Where no
/// one says which side the neighbour is on, the face keeps its own way, and one that leaves straight
/// up has none.
#[test]
fn a_side_that_starts_back_over_its_target_is_turned() {
    let half = 325.0f64.sqrt() / 2.0;
    for (second, runs_along, x) in [
        (-10.0, Some(true), Some(half)),
        (-10.0, Some(false), Some(-10.0)),
        (10.0, Some(true), Some(10.0)),
        (10.0, Some(false), Some(-half)),
        (0.0, Some(true), Some(7.5)),
        (0.0, None, None),
        (10.0, None, Some(10.0)),
        (-10.0, None, Some(-10.0)),
    ] {
        let what = format!("{second}, {runs_along:?}");
        let mut left = falling(Boundary::Left, 1, 0.0);
        left.runs_along = runs_along;
        let patch = swept(&[(0.0, 0.0), (second, 15.0), (30.0, 0.0)]);
        let made = run(&patch, &[left, falling(Boundary::Right, 0, 0.0)]);
        if let Some(x) = x {
            let made = made.unwrap();
            assert_swept(&made, &[(0.0, 0.0), (x, 0.0), (30.0, 0.0)], &what);
            assert_eq!(made.seams[0].held(1, &LIMITS), Some(1), "{what}");
        } else {
            let back = matches!(made, Err(SidesRefused::Back { side: 0, .. }));
            assert!(back, "{what}: {made:?}");
        }
    }
}

/// A patch that bulges out past both its neighbours, which fall away at 45 degrees. It starts
/// along (-5, 10), which still goes on from the left one: its way on is (1, 1)/sqrt 2. Moved straight
/// down into that one's plane the row (-5, 10) would be (-5, -5), back over the neighbour. Along the
/// neighbour's own normal it goes to its foot, (2.5, 2.5), and the right one's to (27.5, 2.5). The
/// patch then stays between x = 0 and 30.
#[test]
fn two_sides_are_not_turned_back_by_one_direction_for_both() {
    let patch = swept(&[(0.0, 0.0), (-5.0, 10.0), (35.0, 10.0), (30.0, 0.0)]);
    let n = [Boundary::Left, Boundary::Right].map(|s| falling(s, 1, 1.0));
    let made = run(&patch, &n).unwrap();
    let want = [(0.0, 0.0), (2.5, 2.5), (27.5, 2.5), (30.0, 0.0)];
    assert_swept(&made, &want, "bulge");
    assert_held(&made, 1, "bulge");
    assert!(!made.folds);
    for i in 0..=100 {
        let p = point(&made.surface, f64::from(i) / 100.0, 0.5);
        assert!((0.0..=30.0).contains(&p.x), "{p:?}");
    }
}

/// A level neighbour on the left, which the patch leaves steeply but the right way, along (1, 10): alone
/// it is moved straight down, to (1, 0). The neighbour on the right falls at 80 degrees, too steep
/// for that direction, so that the one nearest both is their normals' mean, 40 degrees from upright;
/// along it the row on the left would come to x = 1 - 10 tan 40 = -7.4, back over its neighbour, for
/// the right one's sake alone. It goes to (1, 0) here too, and the row on the right, (-1, 10) from its
/// edge, to its foot on that neighbour's way on, d = (-cos 80, sin 80): d (cos 80 + 10 sin 80).
#[test]
fn a_side_is_not_turned_back_for_its_neighbours_sake() {
    let patch = swept(&[(0.0, 0.0), (1.0, 10.0), (29.0, 10.0), (30.0, 0.0)]);
    let steep = 80.0f64.to_radians();
    let left = || falling(Boundary::Left, 1, 0.0);
    let right = falling(Boundary::Right, 1, det::tan(steep));
    let alone = run(&patch, &[left()]).unwrap();
    let want = [(0.0, 0.0), (1.0, 0.0), (29.0, 10.0), (30.0, 0.0)];
    assert_swept(&alone, &want, "alone");
    let made = run(&patch, &[left(), right]).unwrap();
    let (c, s) = (det::cos(steep), det::sin(steep));
    let foot = c + 10.0 * s;
    let third = (30.0 - c * foot, s * foot);
    assert_swept(&made, &[(0.0, 0.0), (1.0, 0.0), third, (30.0, 0.0)], "both");
    assert_held(&made, 1, "both");
}

/// The front side, in position only, is to go to an edge that leaves the corner (0, 0) towards -x, back
/// over the left side's neighbour, and turns round for (30, 0). How the left side leaves that corner is
/// that edge, so no surface goes on from the neighbour there: refused, as the left side's.
#[test]
fn an_edge_that_runs_back_over_the_other_sides_target_is_refused() {
    let mut front = beside_square(Boundary::Bottom, 0, bilinear(0.0, 0.0, 0.0, 0.0));
    front.chain = vec![curve(|t| Vec3::new(-20.0 * t + 50.0 * t * t, 0.0, 0.0))];
    let refused = run(&square(), &[front, falling(Boundary::Left, 1, 0.0)]).unwrap_err();
    assert!(
        matches!(refused, SidesRefused::Back { side: 1, at } if at.length() < 1e-9),
        "{refused:?}"
    );
}

/// The way on along a curved target, for a straight edge and for an arc: the walls of the cylinder of
/// radius 10 past the angle -80 degrees, and past y = -15. Beside the first the target's boundary runs
/// towards +y, counter-clockwise about its normal outwards, as the edge is given here, and beside the
/// second against the edge, which runs up the angle. An edge given the other way round, its boundary's
/// way turned with it, makes the same surface; a target on the other side of it has the patch turned.
#[test]
fn the_way_on_holds_on_a_curved_target_and_for_a_reversed_edge() {
    let a = 80.0f64.to_radians();
    let on = on_cylinder(10.0);
    let arch = net(4, 1, [-1.0, 1.0, 0.0, 1.0], |x, y| on(a * x, y) * 1.05);
    for (which, runs_along) in [(0, true), (1, false)] {
        let one = |reversed: bool, runs_along: bool| {
            let mut n = round(a, 1, &cylinder(10.0), on).remove(which);
            n.runs_along = Some(runs_along);
            if reversed {
                n.chain = vec![curve(move |t| {
                    let t = 1.0 - t;
                    if which == 0 {
                        on(-a, t)
                    } else {
                        on(a * (2.0 * t - 1.0), 0.0)
                    }
                })];
            }
            n
        };
        let side = one(false, true).side;
        // Up the wall at -80 degrees; away from y = -15.
        let way = if which == 0 {
            Vec3::new(det::cos(a), 0.0, det::sin(a))
        } else {
            Vec3::new(0.0, 1.0, 0.0)
        };
        let onward = |made: &SidesMatched, f: f64| {
            let ([_, across, ..], _) = section(&made.surface, side, f).unwrap();
            across.dot(way) / across.length()
        };
        let made = run(&arch, &[one(false, runs_along)]).unwrap();
        let back = run(&arch, &[one(true, !runs_along)]).unwrap();
        let turned = run(&arch, &[one(false, !runs_along)]).unwrap();
        assert_held(&made, 1, "curved");
        for f in [0.0, 0.3, 0.5, 1.0] {
            assert!(onward(&made, f) > 0.9, "{which} at {f}");
            assert!(onward(&turned, f) < -0.5, "{which} at {f}, turned");
        }
        assert_eq!(size_of(&made.surface), size_of(&back.surface));
        for (u, v) in [(0.1, 0.2), (0.5, 0.5), (0.8, 0.9)] {
            let d = point(&made.surface, u, v) - point(&back.surface, u, v);
            assert!(d.length() < 1e-8, "{which} at {u} {v}: {d:?}");
        }
    }
}

/// A side that runs into a point: the patch closes to (0, 20) along its back. Its left side cannot be
/// smooth there, and the reason is the point.
#[test]
fn a_side_that_runs_into_a_point_is_refused_for_that() {
    let at = |x, y| CPoint::from_point(Vec3::new(x, y, 0.0));
    let rows = vec![
        vec![at(0.0, 0.0), at(0.0, 20.0)],
        vec![at(30.0, 0.0), at(0.0, 20.0)],
    ];
    let knots = || vec![0.0, 0.0, 1.0, 1.0];
    let patch = Surface::new(rows, 1, 1, knots(), knots()).unwrap();
    let mut left = falling(Boundary::Left, 1, 0.0);
    left.chain = vec![curve(|t| Vec3::new(0.0, 20.0 * t, 0.0))];
    let refused = run(&patch, &[left]).unwrap_err();
    let point = Vec3::new(0.0, 20.0, 0.0);
    assert!(
        matches!(refused, SidesRefused::Narrow { side: 0, at } if (at - point).length() < 1e-9),
        "{refused:?}"
    );
}

/// How long the knots across run says nothing about the width of a patch: the one of 30 whose row at
/// (10, 15) goes down to (10, 0), over a range of 1e9, at which its speed across is 2 sqrt(10² + 15²) / 1e9.
#[test]
fn a_long_range_of_knots_is_no_point() {
    let patch = swept_over(1e9, &[(0.0, 0.0), (10.0, 15.0), (30.0, 0.0)]);
    let n = [
        falling(Boundary::Left, 1, 0.0),
        falling(Boundary::Right, 0, 0.0),
    ];
    let made = run(&patch, &n).unwrap();
    assert_swept(&made, &[(0.0, 0.0), (10.0, 0.0), (30.0, 0.0)], "1e9");
    assert_held(&made, 1, "1e9");
}

/// A side that is turned may come out past the one opposite. The row (-62, 1) goes to
/// x = a = sqrt(62² + 1)/2 = 31.004, so the section, x = 2 a t (1 - t) + 30 t², runs to
/// a² / (2a - 30) = 30.031 at t = a / (2a - 30) = 0.969 and back to 30: a fold nearer the border
/// than any place of the grid, the last at 23/24 = 0.958. From (-59, 1) it is a = 29.504, less than
/// 30, and the section never turns. From (-63.5, 1) the fold is wide enough for the grid.
#[test]
fn a_narrow_fold_at_the_border_is_found() {
    for (second, folds) in [(-62.0, true), (-63.5, true), (-59.0, false)] {
        let patch = swept(&[(0.0, 0.0), (second, 1.0), (30.0, 0.0)]);
        let n = [
            falling(Boundary::Left, 1, 0.0),
            falling(Boundary::Right, 0, 0.0),
        ];
        let made = run(&patch, &n).unwrap();
        let a = (second * second + 1.0).sqrt() / 2.0;
        assert_swept(&made, &[(0.0, 0.0), (a, 0.0), (30.0, 0.0)], "narrow");
        assert_held(&made, 1, "narrow");
        assert_eq!(made.folds, folds, "{second}");
    }
}

/// A normal that turns by 120 degrees over the last twentieth, bit by bit, as in a tight roll, is no fold:
/// half of that stretch turns it by less than a right angle. One that turns over at one place is.
#[test]
fn a_hard_bend_at_the_border_is_no_fold() {
    let bent = |f: f64| {
        // The normal of a section that turns from 0 to 120 degrees over the last twentieth.
        let turned = ((f - 0.95) / 0.05).clamp(0.0, 1.0) * 120.0f64.to_radians();
        Ok(Some(Vec3::new(-det::sin(turned), 0.0, det::cos(turned))))
    };
    let at_once = |f: f64| Ok(Some(Vec3::new(0.0, 0.0, if f > 0.97 { -1.0 } else { 1.0 })));
    let stretch = [1.0, 23.0 / 24.0];
    assert!(!turns_at_once(&bent, stretch).unwrap());
    assert!(turns_at_once(&at_once, stretch).unwrap());
}

/// The side opposite a matched one keeps its place and its tangent planes, whatever the order: four
/// rows for the change of curvature on the left and two kept on the right are six, a span of degree 5.
/// How the patch, z = (30 - x)²/50 + y/10, meets its right side does not change.
#[test]
fn the_side_opposite_keeps_its_place_and_tangent_planes() {
    let patch = net(2, 1, [0.0, 30.0, 0.0, 30.0], |x, y| {
        // The points at x = 0, 15 and 30 of that parabola: 18, 0 and 0.
        Vec3::new(x, y, (18.0 - 1.2 * x).max(0.0) + y / 10.0)
    });
    let made = run(&patch, &[falling(Boundary::Left, 3, 0.0)]).unwrap();
    assert_eq!(made.surface.n(), 5);
    for f in [0.0, 0.4, 1.0] {
        let ([was, across, ..], _) = section(&patch, Boundary::Right, f).unwrap();
        let ([p, now, ..], _) = section(&made.surface, Boundary::Right, f).unwrap();
        assert!((p - was).length() < 1e-9, "{f}: {p:?}, was {was:?}");
        assert!((now - across).length() < 1e-9, "{f}: {now:?}");
    }
}

/// Twists that differ by 0.0007 at the corner: on one span the left plane, z = 0.0007 xy, is missed by
/// more than the 0.05 degrees allowed and with the spans halved by less. That gains little, as at every
/// such corner, but every side holds, so it is what is given.
#[test]
fn a_halving_that_brings_every_side_within_the_limits_is_kept() {
    let n = [
        beside_square(Boundary::Left, 1, bilinear(0.0, 0.0, 0.0, 0.0007)),
        beside_square(Boundary::Bottom, 1, bilinear(0.0, 0.0, 0.0, 0.0)),
    ];
    let made = run(&square(), &n).unwrap();
    assert_eq!(made.conflicts.len(), 1);
    assert_held(&made, 1, "a small twist");
    assert_eq!(made.surface.n(), 4, "one halving of degree 3");
}

/// At its limit of control points one way, a surface is still halved the other way.
#[test]
fn a_direction_at_its_limit_does_not_hold_the_other() {
    let rows = |count: usize| -> Surface {
        let at = |i: usize, y: f64| CPoint::from_point(Vec3::new(i as f64, y, 0.0));
        let knots = [
            vec![0.0],
            tabulate(count, |i| i as f64),
            vec![(count - 1) as f64],
        ]
        .concat();
        let rows = tabulate(count, |i| vec![at(i, 0.0), at(i, 1.0)]);
        Surface::new(rows, 1, 1, knots, vec![0.0, 0.0, 1.0, 1.0]).unwrap()
    };
    let wide = rows(200);
    let finer = halved(&wide, [true, true]).unwrap().unwrap();
    assert_eq!((finer.n() + 1, finer.m() + 1), (200, 3));
    assert!(halved(&wide, [true, false]).unwrap().is_none());
    // A net of more than 1000 either way is not taken on.
    let n = [falling(Boundary::Left, 1, 0.0)];
    let refused = run_polled(&rows(1001), &n, &LIMITS, &|| Ok(())).unwrap_err();
    assert!(refused.to_string().contains("1000"), "{refused}");
}

/// A stop asked for before the third stage ends the match with that error.
#[test]
fn a_stop_ends_the_match() {
    let asked = std::cell::Cell::new(0);
    let poll = || {
        asked.set(asked.get() + 1);
        if asked.get() == 3 {
            return Err(invalid("stopped"));
        }
        Ok(())
    };
    let n = SIDES.map(|s| beside_square(s, 2, dome(0.0, 0.0)));
    let stopped = run_polled(&square(), &n, &LIMITS, &poll);
    assert!(
        matches!(
            stopped,
            Err(SolidError::InvalidInput {
                reason: "stopped",
                ..
            })
        ),
        "{stopped:?}"
    );
    assert_eq!(asked.get(), 3);
}

/// `n` and all about it `k` times as large.
fn scaled(n: Neighbour, k: f64) -> Neighbour {
    let (partials, off) = (n.shape.partials, n.shape.off);
    let larger = |c: CurveAt| -> CurveAt { Box::new(move |t| c(t).map(|(p, d)| (p * k, d * k))) };
    Neighbour {
        shape: Shape {
            partials: Rc::new(move |p| {
                let t = partials(p * (1.0 / k));
                table(|i, j| t[i][j] * k)
            }),
            off: Rc::new(move |p| off(p * (1.0 / k)) * k),
        },
        chain: n.chain.into_iter().map(larger).collect(),
        ..n
    }
}

/// A hundred times smaller and larger: the same surface, as much smaller or larger, for the dome's four
/// neighbours in curvature and for the bulge that one direction would turn back.
#[test]
fn a_match_is_the_same_at_every_size() {
    let bulge = swept(&[(0.0, 0.0), (-5.0, 10.0), (35.0, 10.0), (30.0, 0.0)]);
    let four = || SIDES.map(|s| beside_square(s, 2, dome(1.0 / 300.0, 0.0)));
    let two = || [Boundary::Left, Boundary::Right].map(|s| falling(s, 1, 1.0));
    for k in [0.01, 100.0] {
        for (patch, n, large) in [
            (square(), Vec::from(four()), Vec::from(four())),
            (bulge.clone(), Vec::from(two()), Vec::from(two())),
        ] {
            let mut larger = patch.clone();
            for i in 0..=patch.n() {
                for j in 0..=patch.m() {
                    let p = patch.cpt(i, j).unwrap().to_euclid();
                    *larger.cpt_mut(i, j).unwrap() = CPoint::from_point(p * k);
                }
            }
            let large: Vec<_> = large.into_iter().map(|n| scaled(n, k)).collect();
            let limits = SidesLimits {
                gap: LIMITS.gap * k,
                corner: LIMITS.corner * k,
                ..LIMITS
            };
            let made = run(&patch, &n).unwrap().surface;
            let other = run_to(&larger, &large, &limits).unwrap().surface;
            assert_eq!(size_of(&made), size_of(&other), "{k}");
            for i in 0..=made.n() {
                for j in 0..=made.m() {
                    let at = |s: &Surface| s.cpt(i, j).unwrap().to_euclid();
                    let d = (at(&other) - at(&made) * k).length();
                    assert!(d < 1e-9 * k, "{k}, {i} {j}: {d:e}");
                }
            }
        }
    }
}

/// A side held in position only may end where its target has no tangent plane, here nowhere: the
/// other side, level, is held beside it.
#[test]
fn a_side_in_position_only_needs_no_tangent_plane() {
    let mut front = beside_square(Boundary::Bottom, 0, bilinear(0.0, 0.0, 0.0, 0.0));
    front.shape.partials = Rc::new(|_| table(|_, _| Vec3::ZERO));
    let left = beside_square(Boundary::Left, 1, bilinear(0.0, 0.0, 0.0, 0.0));
    let made = run(&square(), &[left, front]).unwrap();
    assert_eq!(made.seams[0].held(1, &LIMITS), Some(1));
    assert!(made.seams[1].gap < 1e-9);
}

/// What no surface can meet: chains that end 1 apart, planes leaning 30 degrees about their own
/// edges, whose normals (-sin 30, 0, cos 30) and (0, -sin 30, cos 30) have the product cos² 30 =
/// 3/4, 41.41 degrees apart, and one side named twice. With the front side held in position only,
/// its edge, level along x, still leaves the left one's plane by 30 degrees.
#[test]
fn neighbours_that_cannot_meet_are_refused_with_the_difference() {
    let t = det::tan(30.0f64.to_radians());
    let left = |order| beside_square(Boundary::Left, order, bilinear(0.0, t, 0.0, 0.0));
    let front = |order| beside_square(Boundary::Bottom, order, bilinear(0.0, 0.0, t, 0.0));
    let refused = |n: &[Neighbour]| run(&square(), n).unwrap_err();
    let high = beside_square(Boundary::Left, 1, bilinear(1.0, 0.0, 0.0, 0.0));
    let apart = refused(&[high, front(1)]);
    assert!(
        matches!(apart, SidesRefused::Apart { sides: [0, 1], distance, .. } if (distance - 1.0).abs() < 1e-9),
        "{apart:?}"
    );
    for (order, degrees) in [(1, 41.409_622_109), (0, 30.0)] {
        let planes = refused(&[left(1), front(order)]);
        let SidesRefused::Planes {
            sides: [0, 1],
            angle,
            ..
        } = planes
        else {
            panic!("{planes:?}")
        };
        let angle = angle.to_degrees();
        assert!((angle - degrees).abs() < 1e-6, "{angle}");
    }
    assert_eq!(
        refused(&[left(1), front(1), left(0)]),
        SidesRefused::OneSide { sides: [0, 2] }
    );
    let position = run(&square(), &[left(0), front(0)]);
    assert!(position.is_ok(), "in position both can be met");
}

/// Neighbours whose edges run at an uneven pace, (t + t²)/2 of the way: the speed grows from half
/// to one and a half times the mean. The edge's heights are then of degree 4, which the net takes
/// over.
#[test]
fn edges_of_an_uneven_pace_are_held() {
    for count in [2, 4] {
        let n: Vec<_> = SIDES
            .iter()
            .take(count)
            .map(|s| beside_at_pace(*s, 2, dome(1.0 / 300.0, 0.0), |t| 0.5 * t * (1.0 + t), 4))
            .collect();
        let made = run(&square(), &n).unwrap();
        println!(
            "uneven {count}: {:?} {:?}",
            size_of(&made.surface),
            made.seams
        );
        assert_held(&made, 2, "uneven");
        assert_contact(&made, &n, 1e-5);
        assert!(!made.folds);
    }
}

/// The four edges of a part of a round surface of radius `r`, from the angle -a to a round the y
/// axis: `at` is the point at an angle and a share of the other way.
fn round(
    a: f64,
    order: usize,
    shape: &Shape,
    at: impl Fn(f64, f64) -> Vec3 + Copy + 'static,
) -> Vec<Neighbour> {
    SIDES
        .iter()
        .map(|side| {
            let side = *side;
            let f = move |t: f64| match side {
                Boundary::Left => at(-a, t),
                Boundary::Right => at(a, t),
                Boundary::Bottom => at(a * (2.0 * t - 1.0), 0.0),
                Boundary::Top => at(a * (2.0 * t - 1.0), 1.0),
            };
            Neighbour {
                side,
                order,
                shape: shape.clone(),
                chain: vec![curve(f)],
                carried: None,
                runs_along: None,
            }
        })
        .collect()
}

fn on_cylinder(r: f64) -> impl Fn(f64, f64) -> Vec3 + Copy {
    move |angle, t| {
        Vec3::new(
            r * det::sin(angle),
            30.0 * t - 15.0,
            r * det::cos(angle) - r,
        )
    }
}

fn on_sphere(r: f64) -> impl Fn(f64, f64) -> Vec3 + Copy {
    move |angle, t| {
        let up = 0.3 * (2.0 * t - 1.0);
        let ring = r * det::cos(up);
        Vec3::new(
            ring * det::sin(angle),
            r * det::sin(up),
            ring * det::cos(angle) - r,
        )
    }
}

/// Round neighbours, which no polynomial repeats, on all four sides of a flat patch: a cylinder
/// (two straight edges, two arcs) and a sphere (four circles), up to curvature and its change. The
/// seams hold within the limits, measured between the places they were solved at.
#[test]
fn four_sides_on_a_cylinder_and_on_a_sphere_hold() {
    let patch = net(1, 1, [-15.0, 15.0, -15.0, 15.0], |x, y| {
        Vec3::new(x, y, 1.0)
    });
    for order in [1, 2, 3] {
        for (name, n) in [
            (
                "cylinder",
                round(0.3, order, &cylinder(50.0), on_cylinder(50.0)),
            ),
            ("sphere", round(0.3, order, &sphere(50.0), on_sphere(50.0))),
        ] {
            let made = run(&patch, &n).unwrap();
            assert!(made.conflicts.is_empty(), "{name}: {:?}", made.conflicts);
            println!(
                "{name} {order}: {:?} {:?}",
                size_of(&made.surface),
                made.seams
            );
            assert_held(&made, order, name);
            assert_contact(&made, &n, 1e-5);
            let (rows, cols, _) = size_of(&made.surface);
            assert!(rows < 40 && cols < 40, "{name}: {rows} x {cols}");
        }
    }
}

/// The miss on a round neighbour goes on falling as the spans are halved: limits 10 000 times
/// tighter are reached too, a gap of g = 1e-9 and an angle of 8.7e-8 on a patch 30 wide. The sphere
/// takes 16 spans each way, so the contact is read at 0.01, a sixth of a span, 0.3 in: there the
/// angle alone makes up to l = 2.6e-8. Of a deviation l + q, q growing with the square of the depth,
/// half the depth leaves l/2 + q/4: the fall is 3.2 (4 less 20 percent) from q = 3l on, with a gap
/// beside it from 3l + 21g = 1e-7 on. Less than that is what the limits allow.
#[test]
fn round_neighbours_are_met_as_closely_as_asked() {
    let patch = net(1, 1, [-15.0, 15.0, -15.0, 15.0], |x, y| {
        Vec3::new(x, y, 1.0)
    });
    let tight = SidesLimits {
        gap: LIMITS.gap * 1e-4,
        angle: LIMITS.angle * 1e-4,
        curvature: LIMITS.curvature * 1e-4,
        change: LIMITS.change * 1e-4,
        ..LIMITS
    };
    for order in [1, 2] {
        for (name, n) in [
            (
                "cylinder",
                round(0.3, order, &cylinder(50.0), on_cylinder(50.0)),
            ),
            ("sphere", round(0.3, order, &sphere(50.0), on_sphere(50.0))),
        ] {
            let made = run_to(&patch, &n, &tight).unwrap();
            for s in &made.seams {
                assert_eq!(s.held(order, &tight), Some(order), "{name} {order}: {s:?}");
            }
            assert_contact_to(0.01, &made, &n, 1e-7);
        }
    }
}

/// Neighbours that are no height field: the walls of a cylinder of radius 10 from -80 to 80
/// degrees, whose normals at the two straight edges are 160 degrees apart, so that no one
/// direction serves. The patch is the same arch as a polynomial of degree 4, 5 percent larger.
#[test]
fn neighbours_round_an_arch_hold_along_their_own_normals() {
    let a = 80.0f64.to_radians();
    let on = on_cylinder(10.0);
    let arch = net(4, 1, [-1.0, 1.0, 0.0, 1.0], |x, y| on(a * x, y) * 1.05);
    for order in [1, 2] {
        let n = round(a, order, &cylinder(10.0), on);
        let made = run(&arch, &n).unwrap();
        println!(
            "arch {order}: {:?} {:?}",
            size_of(&made.surface),
            made.seams
        );
        assert_held(&made, order, "arch");
        assert_contact(&made, &n, 1e-4);
        assert!(!made.folds);
    }
}

/// An edge in two curves (the left one's, cut at y = 12, the second run unevenly) is read by its
/// length: the seam holds across the place they meet.
#[test]
fn a_chain_of_two_curves_is_held_through_their_joint() {
    let mut n = [Boundary::Left, Boundary::Bottom].map(|s| beside_square(s, 2, dome(0.0, 0.0)));
    let on = |y: f64| Vec3::new(0.0, y, -(225.0 + (y - 15.0) * (y - 15.0)) / 200.0);
    n[0].chain = vec![
        curve(move |t| on(12.0 * t)),
        curve(move |t| on(12.0 + 9.0 * t * (1.0 + t))),
    ];
    n[0].carried = None;
    let made = run(&square(), &n).unwrap();
    println!("two curves: {:?} {:?}", size_of(&made.surface), made.seams);
    assert_held(&made, 2, "two curves");
    assert_contact(&made, &n, 1e-5);
}

/// A patch with knots of its own, and a bump in its middle: its control point (5, 5) of 11 x 11
/// stands 3 up. That point is in none of the rows the sides set, and the sides move by the same
/// whatever the middle is, so the match moves the bumped and the plain patch alike: what differs
/// afterwards is the bump as it was, everywhere.
#[test]
fn a_patch_with_its_own_knots_keeps_its_middle() {
    let patch = |bump: f64| {
        let mut s = net(3, 8, [0.0, 30.0, 0.0, 30.0], |x, y| Vec3::new(x, y, 2.0));
        *s.cpt_mut(5, 5).unwrap() = CPoint::from_point(Vec3::new(15.0, 15.0, 2.0 + bump));
        s
    };
    let n: Vec<_> = SIDES
        .iter()
        .map(|s| beside_square(*s, 2, dome(1.0 / 300.0, 0.0)))
        .collect();
    let plain = run(&patch(0.0), &n).unwrap();
    let bumped = run(&patch(3.0), &n).unwrap();
    assert_under(&bumped, 1e-9, 1e-9, 1e-9, 1.0);
    assert_contact(&bumped, &n, 1e-9);
    assert_eq!(size_of(&bumped.surface), (10, 10, (3, 3)), "no knot added");
    for i in 0..=10 {
        for j in 0..=10 {
            let (u, v) = (f64::from(i) / 10.0, f64::from(j) / 10.0);
            let was = point(&patch(3.0), u, v) - point(&patch(0.0), u, v);
            let now = point(&bumped.surface, u, v) - point(&plain.surface, u, v);
            assert!((was - now).length() < 1e-9, "{u} {v}: {was:?} {now:?}");
        }
    }
}

/// A target edge with a knot: z = 0 up to y = 12 and (y - 12)³/2000 from there, all along x, a
/// cubic whose third derivative jumps at y = 12. The knot goes into the net, so the seam is exact
/// without a span halved.
#[test]
fn a_targets_knot_is_taken_over() {
    let bent = |j: usize, y: f64| {
        let t = (y - 12.0).max(0.0);
        match j {
            0 => t * t * t / 2000.0,
            1 => 3.0 * t * t / 2000.0,
            2 => 6.0 * t / 2000.0,
            _ => 0.0,
        }
    };
    let shape = graph(move |i, j, _, y| if i == 0 { bent(j, y) } else { 0.0 });
    let n = [Boundary::Left, Boundary::Right].map(|s| {
        let mut n = beside_square(s, 2, shape.clone());
        n.carried = Some(Carried {
            degree: 3,
            knots: vec![(0.4, 1)],
        });
        n
    });
    let made = run(&square(), &n).unwrap();
    assert_under(&made, 1e-9, 1e-9, 1e-9, 1.0);
    assert_eq!(
        size_of(&made.surface),
        (5, 4, (5, 3)),
        "one knot along, none across"
    );
}
