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

#![allow(clippy::disallowed_methods)] // volumes in closed form, not ops geometry
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test

#[path = "../../solidcore/tests/support/solidcraft_fixes.rs"]
mod solidcraft_fixes;

use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{loft, Curve};
use solidcore_ops::{
    make_box, make_cylinder, session, shell, Body, BooleanOp, CheckLevel, Contract, Error,
    OffsetRefusal,
};
use solidcore_record::brep::Brep as Record;
use std::io::Read as _;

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
