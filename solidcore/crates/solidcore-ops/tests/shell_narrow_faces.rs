//! solidcore#3772 (T-7802): the reporter's part (shared as a test case) with the fillet behind
//! solidcore#3767's face 115 suppressed, shelled 2 mm inward with no face open. Many of its faces
//! are narrower than that wall: its 0.006 in (0.1524 mm) rounds, which collapse, and plane
//! ledges about 0.8 mm wide at z = 5.08, whose insets close up between their neighbours. The
//! extended offset takes them out and mates the faces beside them, but a run of them in a row
//! it cannot yet close across, and the shell is refused at plane face 63 (the ledge from
//! (81.40065, 53.975, 5.08) to (80.6069, 54.1877, 5.08)). A plane has no radius of curvature:
//! the refusal says the face is narrower than the wall, not that its offset "collapses (a
//! radius of curvature 2)", the wall given as a radius it never had.
//!
//! And tangency-labs/solidcraft#40880: a pocket whose floor is only a narrow rim round a recess
//! with shallow sides, shelled with that rim open. The wall below the recess comes out of the
//! rim's level past the pocket's wall, so it covers the rim, or some of its sides.
//!
//! And a cone with a variable round on its rim (solidcraft#29727), 0.04 at its narrowest once it is
//! moved in, whose two ends meet in a loose edge.
//!
//! And a ball and a cone cut flat and opened there, with a wall so thick that the hollow closes
//! before it reaches the opening (tangency-labs/solidcraft#13704).
//!
//! And a recess beside a concave round, its three edges there rounded together, with a wall thicker
//! than the flat strip between the two is wide (tangency-labs/solidcraft#45988).

#![allow(clippy::disallowed_methods)] // volumes in closed form, not ops geometry
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use solidcore::math::det;
use solidcore_ops::affine::rotation;
use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{extrude, DraftCorner};
use solidcore_ops::sweep::{loft, revolve, Curve};
use solidcore_ops::{blend, Blend, Corners};
use solidcore_ops::{
    make_box, make_cone, make_cylinder, make_sphere, session, shell, Body, BooleanOp, CheckLevel,
    Contract, Error, OffsetRefusal, Order, PointClass,
};
use solidcore_record::brep::Brep as Record;
use std::f64::consts::{PI, TAU};
use std::io::Read as _;

fn all_fixes() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
}

/// The shell's operand: the part's body record, as the 0.68.0 app exports it with feature 25
/// suppressed.
fn operand() -> Record {
    let gz = std::fs::File::open(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/t7802_shell_operand.record.json.gz"
    ))
    .unwrap();
    let mut text = String::new();
    flate2::read::GzDecoder::new(gz)
        .read_to_string(&mut text)
        .unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
    serde_json::from_value(file["body"].take()).unwrap()
}

#[test]
fn a_ledge_narrower_than_the_wall_is_refused_as_narrower_not_by_a_radius() {
    session::set_thread_fixes(solidcraft_fixes::solidcraft_fix_names()).unwrap();
    let (body, order) = Body::from_record(&operand(), true).unwrap();
    let e =
        solidcore_ops::offset::shell_with(&body, &order, &[], -2.0, Contract::Closed).unwrap_err();
    let Error::OffsetRefused { face, why } = &e else {
        panic!("not an offset refusal: {e:?}");
    };
    assert_eq!(*face, Some(63), "{e}");
    assert!(
        matches!(why, OffsetRefusal::NarrowerThanWall { .. }),
        "{e:?}"
    );
    let said = e.to_string();
    assert!(said.contains("narrower than the wall"), "{said}");
    assert!(!said.contains("radius"), "{said}");
}

/// The corners x0, y0, x1, y1 of a rectangle in x and y.
type Rect = [f64; 4];

/// A block from the origin to `size` with a pocket over `pocket` down to the height `floor`, and
/// in the pocket's floor a recess from the rectangle `rim` there to `bottom`, `deep` below it.
#[derive(Debug, Clone, Copy)]
struct Recessed {
    size: [f64; 3],
    pocket: Rect,
    floor: f64,
    rim: Rect,
    bottom: Rect,
    deep: f64,
}

fn less(a: Body, b: Body) -> Body {
    boolean(a, b, BooleanOp::Subtract).unwrap().unwrap()
}

/// Outwards from a rectangle's middle, for each of its corners' numbers.
const OUT: [f64; 4] = [-1.0, -1.0, 1.0, 1.0];

fn area([x0, y0, x1, y1]: Rect) -> f64 {
    (x1 - x0) * (y1 - y0)
}

impl Recessed {
    /// The part of tangency-labs/solidcraft#40880, without its round hole.
    const ISSUE: Self = Self {
        size: [900.0, 480.0, 160.0],
        pocket: [171.16, 328.84, 728.84, 428.84],
        floor: 40.0,
        rim: [171.66, 329.34, 728.34, 428.34],
        bottom: [410.0, 338.84, 490.0, 418.84],
        deep: 4.0,
    };

    fn body(&self) -> Body {
        let [x0, y0, x1, y1] = self.pocket;
        let block = make_box([0.0; 3], self.size).unwrap();
        let pocket = make_box(
            [x0, y0, self.floor],
            [x1 - x0, y1 - y0, self.size[2] - self.floor],
        );
        let section = |[x0, y0, x1, y1]: Rect, z: f64| -> Vec<Curve> {
            let at = [[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]];
            (0..4)
                .map(|i| Curve::Line {
                    start: at[i],
                    end: at[(i + 1) % 4],
                })
                .collect()
        };
        let recess = loft(
            &[
                section(self.bottom, self.floor - self.deep),
                section(self.rim, self.floor),
            ],
            1,
            true,
        );
        less(less(block, pocket.unwrap()), recess.unwrap())
    }

    /// How far side `i` of the recess runs out for each mm it rises.
    fn run(&self, i: usize) -> f64 {
        OUT[i] * (self.rim[i] - self.bottom[i]) / self.deep
    }

    /// The body's volume. The recess' section is a rectangle whose sides are linear in the
    /// height, so its area is a quadratic, which Simpson's rule sums exactly.
    fn volume(&self) -> f64 {
        let middle = std::array::from_fn(|i| 0.5 * (self.rim[i] + self.bottom[i]));
        let recess = (area(self.bottom) + 4.0 * area(middle) + area(self.rim)) * self.deep / 6.0;
        self.size.iter().product::<f64>() - area(self.pocket) * (self.size[2] - self.floor) - recess
    }

    /// The volume of the shell with walls of `t`, the rim open.
    ///
    /// The hollow is the block's box moved in by `t` on all sides, without the walls of the
    /// pocket and of the recess. Above the floor's level the first are the pocket moved out by
    /// `t`. Below it the walls are the recess moved out by `t`, up to that level (the rim itself
    /// asks for no wall), as far as the pocket's own walls go: beyond them there is nothing of
    /// the rim or the recess to cover. A side of the recess that runs out by `s` for each mm it
    /// rises moves out by `t sqrt(1 + s^2)` in the level.
    fn shelled(&self, t: f64) -> f64 {
        let walls: Rect = std::array::from_fn(|i| self.pocket[i] + OUT[i] * t);
        let moved = |i: usize, z: f64| {
            let s = self.run(i);
            self.rim[i] + OUT[i] * (s * (z - self.floor) + t * (1.0 + s * s).sqrt())
        };
        let low = self.floor - self.deep - t;
        // the heights where a side of the recess' wall reaches the pocket's: between two of
        // them the section's area is a quadratic again
        let mut heights = vec![low, self.floor];
        for i in 0..4 {
            let past = OUT[i] * (moved(i, self.floor) - walls[i]);
            let z = self.floor - past / self.run(i);
            if z > low && z < self.floor {
                heights.push(z);
            }
        }
        heights.sort_by(f64::total_cmp);
        let section = |z: f64| {
            area(std::array::from_fn(|i| {
                OUT[i] * (OUT[i] * moved(i, z)).min(OUT[i] * walls[i])
            }))
        };
        let below: f64 = heights
            .windows(2)
            .map(|w| {
                let sum = section(w[0]) + 4.0 * section(0.5 * (w[0] + w[1])) + section(w[1]);
                sum * (w[1] - w[0]) / 6.0
            })
            .sum();
        let inside: f64 = self.size.iter().map(|s| s - 2.0 * t).product();
        self.volume() - inside + area(walls) * (self.size[2] - t - self.floor) + below
    }

    /// A point of the rim, on its side towards -x.
    fn on_rim(&self) -> [f64; 3] {
        let [x0, y0, _, y1] = self.pocket;
        [0.5 * (x0 + self.rim[0]), 0.5 * (y0 + y1), self.floor]
    }
}

/// Shells `body` by `t` with the face at `at` open and holds its volume against `want`.
#[track_caller]
fn shells_to(body: &Body, at: [f64; 3], t: f64, want: f64) {
    let order = body.to_record().unwrap().1;
    let open = body.face_at(&order, at, 1e-3).unwrap().expect("the rim");
    shell(body, &order, &[open], -t).unwrap_or_else(|e| panic!("t {t}: {e}"));
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "t {t}: {}", report.text);
    let got = body.volume(1e-10).unwrap();
    assert!(
        (got - want).abs() < 1e-9 * want,
        "t {t}: {got} against {want}"
    );
}

/// tangency-labs/solidcraft#40880's part: its recess falls 4 mm over 238 mm towards x and over
/// 9.5 mm towards y, so of its 0.5 mm rim a wall of 0.1 covers the sides towards x and one of 0.2
/// all of it. Refused before at each of these.
#[test]
fn a_rim_narrower_than_the_wall_beside_a_shallow_recess_is_shelled() {
    for t in [0.1, 0.4, 0.5, 0.6, 2.0] {
        let part = Recessed::ISSUE;
        let body = part.body();
        assert!((body.volume(1e-10).unwrap() - part.volume()).abs() < 1e-3);
        shells_to(&body, part.on_rim(), t, part.shelled(t));
    }
}

/// A smaller block, its recess 0.4 deep. A wall of 1 left it with 102919.83 mm^3 before, a lump of
/// the hollow missing with no refusal. And with a wide rim on three sides, of which the wall
/// covers only the narrow one: the rest stays open.
#[test]
fn a_shallow_recess_with_a_narrow_rim_keeps_its_whole_hollow() {
    let narrow = Recessed {
        size: [80.0, 70.0, 40.0],
        pocket: [20.0, 20.0, 60.0, 50.0],
        floor: 20.0,
        rim: [20.5, 20.5, 59.5, 49.5],
        bottom: [36.0, 30.0, 44.0, 40.0],
        deep: 0.4,
    };
    let wide = Recessed {
        rim: [20.5, 28.0, 52.0, 42.0],
        deep: 4.0,
        ..narrow
    };
    for part in [narrow, wide] {
        for t in [0.5, 1.0, 2.0] {
            shells_to(&part.body(), part.on_rim(), t, part.shelled(t));
        }
    }
}

/// The same with a round pocket of radius 16 and a cone below it, from the radius 15.5 at the
/// floor to 5, 4 lower. The cone's wall is the cone moved out by `t sqrt(1 + s^2)` in the level,
/// `s = 10.5 / 4`, up to the radius `16 + t` of the pocket's wall.
#[test]
fn a_round_rim_round_a_shallow_cone_is_shelled() {
    use std::f64::consts::PI;
    let (floor, deep, pocket, rim, bottom) = (20.0, 4.0, 16.0, 15.5, 5.0);
    let circle = |radius: f64, z: f64| {
        vec![Curve::Arc {
            center: [40.0, 35.0, z],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius,
            start: 0.0,
            end: 2.0 * PI,
        }]
    };
    // a frustum's volume, by its height and end radii
    let frustum = |h: f64, a: f64, b: f64| PI * h * (a * a + a * b + b * b) / 3.0;
    let s = (rim - bottom) / deep;
    for t in [0.5, 1.0, 2.0] {
        let block = make_box([0.0; 3], [80.0, 70.0, 40.0]).unwrap();
        let hole = make_cylinder([40.0, 35.0, floor], pocket, 20.0).unwrap();
        let cone = loft(&[circle(bottom, floor - deep), circle(rim, floor)], 1, true);
        let body = less(less(block, hole), cone.unwrap());
        let whole = 80.0 * 70.0 * 40.0 - PI * pocket * pocket * 20.0 - frustum(deep, bottom, rim);
        // the cone's wall: its radius at the level `low`, and the level where it is `walls`
        let walls = pocket + t;
        let low = floor - deep - t;
        let least = bottom - s * t + t * (1.0 + s * s).sqrt();
        let meets = low + (walls - least) / s;
        assert!(meets < floor, "t {t}: the wall covers the rim");
        let inside = (80.0 - 2.0 * t) * (70.0 - 2.0 * t) * (40.0 - 2.0 * t);
        let want = whole - inside
            + PI * walls * walls * (40.0 - t - meets)
            + frustum(meets - low, least, walls);
        shells_to(&body, [55.75, 35.0, floor], t, want);
    }
}

/// A hole from the top that ends 0.5 above the rim's level, beside the pocket. The walls below it
/// are as thick as asked where the shell builds: 0.4 stays above the level, and at 1, where the
/// hole's wall reaches below it, the shell is refused rather than made with 0.5 there.
#[test]
fn a_hole_ending_just_above_a_narrow_rim_keeps_its_wall() {
    use std::f64::consts::PI;
    let part = Recessed {
        size: [80.0, 70.0, 40.0],
        pocket: [20.0, 20.0, 60.0, 50.0],
        floor: 20.0,
        rim: [20.5, 20.5, 59.5, 49.5],
        bottom: [36.0, 30.0, 44.0, 40.0],
        deep: 4.0,
    };
    let holed = || {
        let hole = make_cylinder([10.0, 10.0, 20.5], 3.0, 19.5).unwrap();
        less(part.body(), hole)
    };
    // the hole gone from the body, and its wall from the hollow
    let want = |t: f64| {
        let wall = PI * (3.0 + t) * (3.0 + t) * (40.0 - t - (20.5 - t));
        part.shelled(t) - PI * 9.0 * 19.5 + wall
    };
    shells_to(&holed(), part.on_rim(), 0.4, want(0.4));
    let body = holed();
    let order = body.to_record().unwrap().1;
    let open = body.face_at(&order, part.on_rim(), 1e-3).unwrap();
    if shell(&body, &order, &[open.expect("the rim")], -1.0).is_ok() {
        let got = body.volume(1e-10).unwrap();
        assert!(
            (got - want(1.0)).abs() < 1e-4,
            "{got} against {}",
            want(1.0)
        );
    }
}

/// solidcraft#29727: SolidCraft's cone, 2 to 1 across and 3 tall, its top rim rounded 0.14 at
/// (1, 0, 3) and 0.28 opposite. The round closes on itself there with an edge of tolerance 0.0072.
#[allow(clippy::disallowed_methods)] // the test's operand, not ops computing geometry
fn cone_with_a_variable_rim_round() -> (Body, Order) {
    let line = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let section = [
        line([0.0, 0.0, 0.0], [2.0, 0.0, 0.0]),
        line([2.0, 0.0, 0.0], [1.0, 0.0, 3.0]),
        line([1.0, 0.0, 3.0], [0.0, 0.0, 3.0]),
        line([0.0, 0.0, 3.0], [0.0, 0.0, 0.0]),
    ];
    let round_trip = |b: &Body| Body::from_record(&b.to_record().unwrap().0, true).unwrap();
    // turned about -z, as SolidCraft turns it
    let turned = revolve(&section, [0.0; 3], [0.0, 0.0, -1.0], TAU, true).unwrap();
    let (cone, _) = round_trip(&turned);
    let rim = solidcore_ops::pick::edges(&cone, &[[0.0, -1.0, 3.0]], 1e-6);
    solidcore_ops::fillet_variable_from(
        &cone,
        rim.unwrap().unwrap()[0],
        [1.0, 0.0, 3.0],
        1,
        &[0.0, 0.0, 0.5, 1.0, 1.0],
        &[0.14, 0.28, 0.14],
    )
    .unwrap();
    round_trip(&cone)
}

/// The volume of a frustum with radius `low` at its base and `high` at its top, `tall` high, its
/// top rim rounded `r`: the frustum less the corner the round cuts off, turned about the axis at
/// its centroid (Pappus). The corner is the kite of the rim, the arc's two ends and its centre,
/// less the arc's sector.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn rounded_frustum(low: f64, high: f64, tall: f64, r: f64) -> f64 {
    let frustum = PI * tall * (low * low + low * high + high * high) / 3.0;
    // half the angle of the material at the rim, and the way from the rim to the arc's centre
    let slope = det::atan2(tall, low - high);
    let half = 0.5 * (PI - slope);
    let toward = -det::cos(half);
    let centre = high + toward * r / det::sin(half);
    let reach = r / det::tan(half);
    let ends = high - reach + (high + reach * det::cos(slope));
    // the kite is two triangles, each with the rim, the centre and one end
    let kite = r * reach;
    let kite_moment = 0.5 * kite * (2.0 * (high + centre) + ends) / 3.0;
    let turn = PI - 2.0 * half;
    let sector = 0.5 * r * r * turn;
    let sector_moment = sector * (centre - toward * 4.0 * r * det::sin(0.5 * turn) / (3.0 * turn));
    frustum - TAU * (kite_moment - sector_moment)
}

/// solidcraft#29727: every point here is inside the cone, near the plane y = 0 its seam and the
/// loose edge of its round lie in. The ray along +x from it passed between the faces of that
/// edge, within the edge's tolerance, met nothing, and the point counted as outside.
#[test]
fn points_whose_ray_passes_a_loose_edge_are_inside() {
    all_fixes();
    let (cone, _) = cone_with_a_variable_rim_round();
    let mut wrong = Vec::new();
    for z in [2.91, 2.93, 2.95, 2.97, 2.99] {
        for x in [-0.6, -0.3, 0.0, 0.3, 0.5] {
            for y in [0.0, 1e-9, -1e-9, 1e-6, -1e-6, 1e-3] {
                let class = cone.classify_point([x, y, z]).unwrap();
                if class != PointClass::Inside {
                    wrong.push(format!("({x}, {y}, {z}): {class:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// solidcraft#29727: the cone hollowed with a wall of 0.1. The loose edge that closes the round
/// was raised to twice its tolerance on the hollow's side, past what the check accepts, and the
/// result was refused.
///
/// The wall is a cone's with a constant round of 0.14 less that of its hollow, and of 0.28 less
/// that, or between: the hollow is a frustum `wall` in from each face, its round smaller by
/// `wall`.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn a_cone_with_a_variable_rim_round_is_hollowed() {
    all_fixes();
    let wall = 0.1;
    let (cone, order) = cone_with_a_variable_rim_round();
    shell(&cone, &order, &[], -wall).unwrap();
    let report = cone.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // the base, the side, the top and the round's two pieces, outside and inside
    assert_eq!(cone.counts().unwrap()[0], 10);
    assert_eq!(cone.solid_count().unwrap(), 1);
    let hollowed = |r: f64| {
        let radius = |z: f64| 2.0 - (z + wall * 10.0_f64.sqrt()) / 3.0;
        let inside = rounded_frustum(radius(wall), radius(3.0 - wall), 3.0 - 2.0 * wall, r - wall);
        rounded_frustum(2.0, 1.0, 3.0, r) - inside
    };
    let (small, large) = (hollowed(0.14), hollowed(0.28));
    let got = cone.volume(1e-8).unwrap();
    assert!(large < got && got < small, "{got} not in {large}..{small}");
}

/// Shells `body` by `t` with the faces at `at` open and holds its volume against `want`, to 1e-9.
#[track_caller]
fn shells_open_at(body: &Body, at: &[[f64; 3]], t: f64, want: f64) {
    let order = body.to_record().unwrap().1;
    let open: Vec<usize> = at
        .iter()
        .map(|&p| body.face_at(&order, p, 1e-3).unwrap().expect("a face"))
        .collect();
    shell(body, &order, &open, -t).unwrap_or_else(|e| panic!("t {t}: {e}"));
    let report = body.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "t {t}: {}", report.text);
    let got = body.volume(1e-10).unwrap();
    assert!((got - want).abs() < 1e-9 * want, "t {t}: {got} for {want}");
}

/// solidcraft#13704: a ball of radius 5 cut flat at the height `h` and opened there. Its inside is
/// the ball of radius `5 - t`, whole where it stays below the cut: `t > 5 - h`. The hollow is then
/// closed, and the opening keeps its face.
#[test]
fn a_ball_opened_where_its_hollow_does_not_reach_is_shelled() {
    all_fixes();
    for (h, t) in [(4.1, 1.0), (4.5, 1.0), (4.5, 0.6), (4.5, 3.0), (1.0, 4.5)] {
        let ball = make_sphere([0.0; 3], 5.0).unwrap();
        let above = make_cylinder([0.0, 0.0, h], 6.0, 6.0).unwrap();
        let body = less(ball, above);
        let whole = PI * (250.0 / 3.0 + 25.0 * h - h * h * h / 3.0);
        let inside = 4.0 / 3.0 * PI * (5.0_f64 - t).powi(3);
        shells_open_at(&body, &[[0.0, 0.0, h]], t, whole - inside);
    }
}

/// The same ball cut on two sides, along the axis its poles lie on, square to it and between, and
/// where the cut takes off a piece of its seam: at
/// the height 4.5, where the hollow of a wall of 1 stays short of the opening, and as far below
/// the middle or at 2, where the hollow reaches the opening.
#[test]
fn a_ball_opened_on_two_sides_keeps_the_opening_its_hollow_does_not_reach() {
    all_fixes();
    let (r, t) = (5.0_f64, 1.0);
    // a ball's part from its middle up to the height `h`
    let half = |r: f64, h: f64| PI * (r * r * h - h * h * h / 3.0);
    let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    for (axis, tilt) in [
        (x, 0.0),
        (x, 0.7),
        (x, 0.5 * PI),
        (y, -0.7),
        (y, -0.5 * PI),
        (y, 0.5 * PI),
    ] {
        for (low, inside) in [
            (4.5, 2.0 * half(r - t, r - t)),
            (2.0, half(r - t, r - t) + half(r - t, 2.0)),
        ] {
            let ball = make_sphere([0.0; 3], r).unwrap();
            let turn = rotation([0.0; 3], axis, tilt).unwrap();
            ball.transform(&turn).unwrap();
            let above = make_cylinder([0.0, 0.0, 4.5], 6.0, 6.0).unwrap();
            let below = make_cylinder([0.0, 0.0, -low - 6.0], 6.0, 6.0).unwrap();
            let body = less(less(ball, above), below);
            let whole = half(r, 4.5) + half(r, low);
            shells_open_at(
                &body,
                &[[0.0, 0.0, 4.5], [0.0, 0.0, -low]],
                t,
                whole - inside,
            );
        }
    }
}

/// The volume of a cone of the base radius `r` that narrows by `s` per unit of height.
fn pointed(r: f64, s: f64) -> f64 {
    PI * r * r * r / (3.0 * s)
}

/// The same with a cone from radius 6 to 3 over a height of 4, whose inside is a cone too, and
/// ends in its tip below the opening from a wall of 2.4 on. Opened at both ends, the hollow still
/// opens at the wide one, as a pointed pocket.
#[test]
fn a_cone_opened_past_the_tip_of_its_hollow_is_shelled() {
    all_fixes();
    let (s, slant) = (0.75, 1.25);
    for t in [2.45, 2.7, 2.9] {
        let cone = || make_cone([0.0; 3], 6.0, 3.0, 4.0).unwrap();
        let whole = pointed(6.0, s) - pointed(3.0, s);
        let (top, bottom) = ([0.0, 0.0, 4.0], [0.0; 3]);
        let closed = pointed(6.0 - slant * t - s * t, s);
        shells_open_at(&cone(), &[top], t, whole - closed);
        let pocket = pointed(6.0 - slant * t, s);
        shells_open_at(&cone(), &[top, bottom], t, whole - pocket);
    }
}

/// The hollow beside the opening is what a body without that cut would have, so a bore up from the
/// flat bottom of the cone keeps its wall too, wherever the part stands.
#[test]
fn a_leaning_cone_with_a_bore_opened_past_the_tip_of_its_hollow_is_shelled() {
    all_fixes();
    let (s, slant, t, bore, deep) = (0.05, 1.0025_f64.sqrt(), 2.1, 1.0, 5.0);
    // from radius 12 down to 2 over 200, the bore's wall 3.1 wide and its top 7.1 up
    let cone = make_cone([0.0; 3], 12.0, 2.0, 200.0).unwrap();
    let hole = make_cylinder([0.0, 0.0, -1.0], bore, deep + 1.0).unwrap();
    let body = less(cone, hole);
    let whole = pointed(12.0, s) - pointed(2.0, s) - PI * bore * bore * deep;
    let inside = pointed(12.0 - slant * t - s * t, s) - PI * (bore + t).powi(2) * deep;
    let turn = rotation([3.0, -7.0, 11.0], [1.0, 2.0, -1.5], 0.8).unwrap();
    body.transform(&turn).unwrap();
    let top = [0, 1, 2].map(|i| 200.0 * turn[2][i] + turn[3][i]);
    shells_open_at(&body, &[top], t, whole - inside);
}

/// Cones with a hole across them, whose hollow ends below the open top: the ordinary offset builds
/// them, and they stay as it builds them. The volumes are sums over thin slices.
#[test]
fn a_cone_with_a_hole_across_it_keeps_its_hollow_below_the_opening() {
    all_fixes();
    // the cone's radii and height; a point of the hole's axis, its direction and radius; the wall
    let cones = [
        (
            [26.8248, 6.5667, 70.1637],
            (
                [55.385_937_104_504_72, 83.261_023_120_400_4, 30.7492],
                [-0.553_859_371_045_047_2, -0.832_610_231_204_003_9, 0.0],
                1.8856,
            ),
            ([0.0, 0.0, 1.0], 8.797_345),
            60700.613,
        ),
        (
            [132.4842, 40.2499, 187.4585],
            (
                [
                    -31.665_620_929_115_946,
                    391.070_501_436_660_5,
                    118.371_667_836_131_11,
                ],
                [
                    0.225_352_176_097_789_87,
                    -0.965_824_690_279_151_3,
                    -0.128_058_831_695_327_75,
                ],
                10.0358,
            ),
            (
                [
                    0.655_796_945_611_191_7,
                    0.053_165_871_619_650_015,
                    0.753_062_916_509_606_3,
                ],
                49.092_679,
            ),
            4_751_535.824,
        ),
    ];
    for ([r0, r1, h], (from, along, r), (axis, wall), want) in cones {
        let turn = |b: &Body, to: [f64; 3]| {
            // about the line square to Z and `to`
            let about = [-to[1], to[0], 0.0];
            if about[0].hypot(about[1]) > 1e-12 {
                let turn = rotation([0.0; 3], about, det::acos(to[2])).unwrap();
                b.transform(&turn).unwrap();
            }
        };
        let cone = make_cone([0.0; 3], r0, r1, h).unwrap();
        turn(&cone, axis);
        let hole = make_cylinder([0.0; 3], r, 800.0).unwrap();
        turn(&hole, along);
        let mut shift = rotation([0.0; 3], [0.0, 0.0, 1.0], 0.0).unwrap();
        shift[3][..3].copy_from_slice(&from);
        hole.transform(&shift).unwrap();
        let body = less(cone, hole);
        let order = body.to_record().unwrap().1;
        let top = axis.map(|x| h * x);
        let open = body.face_at(&order, top, 1e-3).unwrap().expect("the top");
        shell(&body, &order, &[open], -wall).unwrap_or_else(|e| panic!("wall {wall}: {e}"));
        let report = body.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "wall {wall}: {}", report.text);
        let got = body.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-8 * want,
            "wall {wall}: {got} for {want}"
        );
    }
}

/// A plate 10.2 thick with its top at z = 0 and a wall 10 high on it, a concave round of 5 at the
/// wall's foot that starts at x = `strip`, and a recess 3 deep from x = -6 to 0, `3` to each side of
/// y = 0 at x = 0, whose sides lean outwards by `lean` degrees. The recess's edge at x = 0 and its two
/// sides' top edges are rounded by 1 together. With `twice` the same wall, round and strip lie
/// behind the recess too, mirrored about its middle, and its fourth edge is rounded as well.
struct BesideARound {
    strip: f64,
    lean: f64,
    twice: bool,
}

impl BesideARound {
    const FOOT: f64 = 5.0;
    const HALF: f64 = 3.0;
    const LONG: f64 = 6.0;
    const DEEP: f64 = 3.0;
    const LOW: f64 = -10.2;
    const HIGH: f64 = 10.0;
    const WIDE: f64 = 36.0;
    const ROUND: f64 = 1.0;

    /// The cosine and the sine of the sides' angle.
    fn lean(&self) -> (f64, f64) {
        (
            det::cos(self.lean.to_radians()),
            det::sin(self.lean.to_radians()),
        )
    }

    fn body(&self) -> Body {
        let x = self.strip + Self::FOOT;
        let low = [-30.0, -0.5 * Self::WIDE, Self::LOW];
        let plate = make_box(low, [x + 30.0, Self::WIDE, -Self::LOW]).unwrap();
        let size = [8.0, Self::WIDE, Self::HIGH - Self::LOW];
        let wall = make_box([x, low[1], Self::LOW], size).unwrap();
        let body = boolean(plate, wall, BooleanOp::Union).unwrap().unwrap();
        let edge = |b: &Body, at: [f64; 3]| {
            solidcore_ops::pick::edges(b, &[at], 1e-6)
                .unwrap()
                .expect("an edge")[0]
        };
        let foot = edge(&body, [x, 0.0, 0.0]);
        blend(
            &body,
            Blend::Round,
            &[foot],
            &[Self::FOOT],
            &[],
            Corners::Filled,
        )
        .unwrap();
        let body = if self.twice {
            let x = -Self::LONG - x;
            let wall = make_box([x - 8.0, low[1], Self::LOW], size).unwrap();
            let body = boolean(body, wall, BooleanOp::Union).unwrap().unwrap();
            let foot = edge(&body, [x, 0.0, 0.0]);
            blend(
                &body,
                Blend::Round,
                &[foot],
                &[Self::FOOT],
                &[],
                Corners::Filled,
            )
            .unwrap();
            body
        } else {
            body
        };
        let (cos, sin) = self.lean();
        let far = Self::HALF + Self::LONG * sin / cos;
        let corner = [
            [0.0, -Self::HALF],
            [0.0, Self::HALF],
            [-Self::LONG, far],
            [-Self::LONG, -far],
        ];
        let sides: Vec<Curve> = (0..4)
            .map(|i| {
                let ([ax, ay], [bx, by]) = (corner[i], corner[(i + 1) % 4]);
                Curve::Line {
                    start: [ax, ay, -Self::DEEP],
                    end: [bx, by, -Self::DEEP],
                }
            })
            .collect();
        let up = [0.0, 0.0, 1.0];
        let recess = extrude(
            &sides,
            up,
            Self::DEEP + 1.0,
            0.0,
            DraftCorner::default(),
            true,
        );
        let body = less(body, recess.unwrap());
        let middle = 0.5 * (Self::HALF + far);
        let mut edges = vec![
            [0.0; 3],
            [-0.5 * Self::LONG, middle, 0.0],
            [-0.5 * Self::LONG, -middle, 0.0],
        ];
        if self.twice {
            edges.push([-Self::LONG, 0.0, 0.0]);
        }
        let edges: Vec<usize> = edges.into_iter().map(|at| edge(&body, at)).collect();
        let size = vec![Self::ROUND; edges.len()];
        blend(&body, Blend::Round, &edges, &size, &[], Corners::Filled).unwrap();
        body
    }

    /// The volume of the part with each of its faces but the bottom moved in by `t`.
    ///
    /// The recess grows by `t`, with sharp corners. The plate's top falls by `t`, and the foot's
    /// round keeps its centre and has the radius `5 + t`. A round of the recess's edges keeps the
    /// centres of its ball, 1 from the recess's side and 1 below the top, and has the radius
    /// `rho = 1 - t`. Along a line square to the recess's side it takes off the height from the top
    /// down to the highest of its balls, as far as its contact with the top. Past the corner both
    /// rounds run on to where they cross, so the lower height of the two is taken off there.
    /// Integrated with the midpoint rule, `n` lines across a round, set closer towards the recess's
    /// side, where the height falls as a root. With `twice`, this is done for the half in front of the
    /// recess's middle, and the plate behind the second wall is added.
    fn moved_in(&self, t: f64, n: usize) -> f64 {
        let rho = Self::ROUND - t;
        // the height of a surface `d` below the top, and where the ball centred at `x` meets the top
        let level = |x: f64, d: f64| {
            let (out, r) = ((x - self.strip).max(0.0), Self::FOOT + d);
            Self::FOOT - (r * r - out * out).sqrt()
        };
        let met = |x: f64| x - (x - self.strip).max(0.0) * rho / (Self::FOOT + Self::ROUND);
        let (cos, sin) = self.lean();
        let side = Self::HALF * cos + t;
        let centres = Self::HALF * cos + Self::ROUND;
        // what a side's round takes off at `across` from y = 0 and `along` the side
        let by_side = |across: f64, along: f64| {
            let x_of = |s: f64| s * cos + centres * sin;
            let (mut low, mut high) = (along - 3.0, along + 3.0);
            for _ in 0..50 {
                let s = 0.5 * (low + high);
                if s + (met(x_of(s)) - x_of(s)) * cos < along {
                    low = s;
                } else {
                    high = s;
                }
            }
            let x = x_of(0.5 * (low + high));
            if across >= centres + (met(x) - x) * sin {
                return 0.0;
            }
            let half = (rho * rho - (across - centres).powi(2)).max(0.0);
            let ball = |s: f64| {
                let up = (half - (s - along).powi(2)).max(0.0).sqrt();
                level(x_of(s), Self::ROUND) + up
            };
            let (mut low, mut high) = (along - half.sqrt(), along + half.sqrt());
            for _ in 0..60 {
                let third = (high - low) / 3.0;
                if ball(low + third) < ball(high - third) {
                    low += third;
                } else {
                    high -= third;
                }
            }
            (level(along * cos + across * sin, t) - ball(0.5 * (low + high))).max(0.0)
        };
        let end = met(Self::ROUND);
        let by_front = |x: f64| {
            let up = (rho * rho - (x - Self::ROUND).powi(2)).max(0.0).sqrt();
            (level(x, t) - level(Self::ROUND, Self::ROUND) - up).max(0.0)
        };
        let middles = |n: usize| (0..n).map(move |i| (i as f64 + 0.5) / n as f64);
        let y_of = |across: f64, x: f64| (across - x * sin) / cos;
        // the top is flat up to the foot's round, then that round's arc up to the wall's side
        let r = Self::FOOT + t;
        let back = if self.twice {
            assert!(self.lean == 0.0, "the two halves are mirrored");
            -0.5 * Self::LONG
        } else {
            -30.0 + t
        };
        let plate = (self.strip - back) * (-t - Self::LOW);
        let under = r * (Self::FOOT - Self::LOW) - 0.25 * PI * r * r;
        let wall = (8.0 - 2.0 * t) * (Self::HIGH - t - Self::LOW);
        let mut volume = (plate + under + wall) * (Self::WIDE - 2.0 * t);
        let from = if self.twice { back } else { -Self::LONG - t };
        let long = t - from;
        for p in middles(20_000) {
            let x = from + long * p;
            let deep = level(x, t) + Self::DEEP + t;
            volume -= 2.0 * y_of(side, x) * deep * long / 20_000.0;
            let x = t + (end - t) * p * p;
            let wide = (end - t) * 2.0 * p / 20_000.0;
            volume -= 2.0 * by_front(x) * y_of(side, x) * wide;
        }
        // across a side's round, a little past its widest contact
        let reach = 1.6 * rho;
        for p in middles(n) {
            let across = side + reach * p * p;
            let wide = reach * 2.0 * p / n as f64 / cos;
            let off = |x: f64| by_side(across, x * cos - y_of(across, x) * sin);
            for q in middles(2 * n) {
                volume -= 2.0 * off(from + long * q) * wide * long / (2 * n) as f64;
            }
            for q in middles(n) {
                let x = t + (end - t) * q * q;
                let step = (end - t) * 2.0 * q / n as f64;
                volume -= 2.0 * off(x).min(by_front(x)) * wide * step;
            }
        }
        if self.twice {
            let behind = 30.0 - Self::LONG - self.strip - Self::FOOT - 8.0;
            volume = 2.0 * volume + behind * (-t - Self::LOW) * (Self::WIDE - 2.0 * t);
        }
        volume
    }
}

/// solidcraft#45988: the round on a recess's side is carried on over the concave round as a face of
/// its own. Where the wall is thicker than the strip, the hollow's corner comes to lie beside that
/// face. Refused before at each of these but the wall of 0.05 and that of 0.3 at 10 degrees, which
/// build as they did. Between two walls the sides' rounds are carried on at both ends.
#[test]
fn a_recess_beside_a_concave_round_is_shelled_by_more_than_the_strip_between_them() {
    all_fixes();
    for (strip, lean, twice, walls) in [
        (0.2, 0.0, false, &[0.21, 0.5, 0.75][..]),
        (0.2, 10.0, false, &[0.05, 0.3]),
        (0.2, -5.0, false, &[0.5]),
        (0.2, -9.0, false, &[0.45]),
        (0.2, -12.0, false, &[0.76, 0.8, 0.84]),
        (0.6, 30.0, false, &[0.3]),
        (0.2, 0.0, true, &[0.5]),
    ] {
        let part = BesideARound { strip, lean, twice };
        let whole = part.moved_in(0.0, 80);
        let bottom = [-29.0, 0.0, BesideARound::LOW];
        for &t in walls {
            let body = part.body();
            assert!((body.volume(1e-8).unwrap() - whole).abs() < 2e-3);
            let order = body.to_record().unwrap().1;
            let open = body.face_at(&order, bottom, 1e-3).unwrap().expect("a face");
            let what = format!("strip {strip}, lean {lean}, twice {twice}, wall {t}");
            shell(&body, &order, &[open], -t).unwrap_or_else(|e| panic!("{what}: {e}"));
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{what}: {}", report.text);
            let (got, want) = (body.volume(1e-8).unwrap(), whole - part.moved_in(t, 80));
            assert!((got - want).abs() < 2e-3, "{what}: {got} for {want}");
        }
    }
}
