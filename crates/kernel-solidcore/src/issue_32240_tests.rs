//! #32240: a blend of a round form's rim that ends on the rim of a ball beside it. The ball's
//! rim circle is split at two points that are no feature of the part, where its seam starts and
//! where the circle does: at some positions of the ball every size past one of them was refused.

use cad_geom::det::DetMath;
use solidcore_record::Vec3;
use std::f64::consts::PI;

use Blend::{Chamfer, Round};
use Form::{Ball, Bore, Boss, Pocket};

use crate::build::{box_solid, cylinder, sphere};
use crate::{Body, BoolOp, boolean, chamfer, fillet, tangent_chain};

/// The plate's top.
const TOP: f64 = 20.0;

/// What stands in or on the plate's top, by its radius there.
#[derive(Clone, Copy, Debug)]
enum Form {
    /// A hole 10 deep.
    Bore(f64),
    /// A cylinder 10 high.
    Boss(f64),
    /// A ball centred in the top, cut away.
    Pocket(f64),
    /// The same ball, joined.
    Ball(f64),
}

#[derive(Clone, Copy, Debug)]
enum Blend {
    Chamfer(f64),
    Round(f64),
}

impl Form {
    fn radius(self) -> f64 {
        match self {
            Bore(r) | Boss(r) | Pocket(r) | Ball(r) => r,
        }
    }

    /// Its radius at the depth (a boss: the height) `z` from the plate's top.
    fn radius_at(self, z: f64) -> f64 {
        match self {
            Bore(r) | Boss(r) => r,
            Pocket(r) | Ball(r) => (r * r - z * z).sqrt(),
        }
    }

    fn put(self, part: &Body, x: f64, y: f64) -> Body {
        let up = |z, height| cylinder(Vec3::new(x, y, z), Vec3::Z, self.radius(), height).unwrap();
        let ball = || sphere(Vec3::new(x, y, TOP), self.radius()).unwrap();
        let (tool, op) = match self {
            Bore(_) => (up(TOP - 10.0, 11.0), BoolOp::Cut),
            Boss(_) => (up(TOP, 10.0), BoolOp::Union),
            Pocket(_) => (ball(), BoolOp::Cut),
            Ball(_) => (ball(), BoolOp::Union),
        };
        boolean(part, &tool, op).unwrap().unwrap()
    }
}

/// The area two circles of radius `a` and `b` share, their centres `d` apart.
fn shared(a: f64, b: f64, d: f64) -> f64 {
    if d >= a + b {
        return 0.0;
    }
    if d <= (a - b).abs() {
        return PI * a.min(b) * a.min(b);
    }
    let half = |r: f64, s: f64| ((d * d + r * r - s * s) / (2.0 * d * r)).det_acos();
    let (u, v) = (half(a, b), half(b, a));
    a * a * u + b * b * v - d * a * u.det_sin()
}

/// The volume between the blend of the rim of `form` and that form, less the part inside
/// `beside`, its centre `apart`: the rings' areas summed over the depth by Simpson's rule, at
/// depths that grow with the square, as a round leaves the plate's top tangentially.
fn blended(form: Form, beside: Form, apart: f64, blend: Blend) -> f64 {
    let r = form.radius();
    let (deep, out): (f64, Box<dyn Fn(f64) -> f64>) = match (blend, form) {
        (Chamfer(d), Bore(_) | Boss(_)) => (d, Box::new(move |z| r + d - z)),
        (Round(d), Bore(_) | Boss(_)) => (d, Box::new(move |z| r + d - (z * (2.0 * d - z)).sqrt())),
        // the chord from the rim round the ball is `d` long
        (Chamfer(d), _) => {
            let (sin, cos) = (2.0 * (d / (2.0 * r)).det_asin()).det_sin_cos();
            (r * sin, Box::new(move |z| r + d - (r + d - r * cos) * z / (r * sin)))
        }
        // the round touches the ball on the line of their centres
        (Round(d), _) => {
            let centre = (r * (r + 2.0 * d)).sqrt();
            (d * r / (r + d), Box::new(move |z| centre - (z * (2.0 * d - z)).sqrt()))
        }
    };
    let n = 2000;
    (0..=n)
        .map(|i| {
            let weight = if i == 0 || i == n {
                1.0
            } else if i % 2 == 1 {
                4.0
            } else {
                2.0
            };
            let s = f64::from(i) / f64::from(n);
            let z = deep * s * s;
            let free = |rho: f64| PI * rho * rho - shared(rho, beside.radius_at(z), apart);
            weight / (3.0 * f64::from(n)) * 2.0 * deep * s * (free(out(z)) - free(form.radius_at(z)))
        })
        .sum()
}

/// The sizes and positions of the issue's tables that were refused and build now, and the other
/// forms it names, each against its closed form. Its ball at (2, -5) is left out: that part
/// builds in the app, but not from the bodies made here.
#[test]
fn a_rim_cut_by_a_ball_blends_past_the_points_the_balls_rim_is_split_at() {
    let cases: [(Form, Form, &[[f64; 2]], &[Blend]); 10] = [
        (Bore(8.0), Pocket(6.0), &[[5.0, 2.0], [-5.0, 2.0]], &[Chamfer(1.44), Chamfer(2.0), Chamfer(3.0), Round(1.44), Round(2.0)]),
        (Bore(9.0), Pocket(8.0), &[[-4.0, 1.0], [4.0, 1.0]], &[Chamfer(2.0)]),
        (Bore(8.0), Pocket(7.0), &[[8.0, -5.0], [-8.0, -5.0]], &[Chamfer(2.0)]),
        (Bore(6.0), Pocket(3.0), &[[6.0, -1.0], [-6.0, -1.0], [6.0, 1.0]], &[Chamfer(2.0)]),
        (Bore(5.0), Pocket(6.0), &[[-5.0, -2.0], [5.0, -2.0]], &[Chamfer(2.0)]),
        (Bore(8.0), Pocket(9.0), &[[-8.0, -5.0], [8.0, -5.0]], &[Chamfer(2.0)]),
        (Pocket(8.0), Pocket(6.0), &[[5.0, 2.0], [-5.0, 2.0]], &[Chamfer(2.0)]),
        (Boss(8.0), Pocket(6.0), &[[5.0, 2.0], [-5.0, 2.0]], &[Chamfer(2.0)]),
        (Bore(8.0), Ball(6.0), &[[5.0, 2.0], [-5.0, 2.0]], &[Chamfer(2.0)]),
        (Pocket(5.0), Pocket(3.0), &[[5.0, -2.8], [-5.0, -2.8]], &[Chamfer(0.2), Chamfer(1.0), Chamfer(2.0)]),
    ];
    let plate = box_solid(Vec3::new(-30.0, -30.0, 0.0), Vec3::new(30.0, 30.0, TOP)).unwrap();
    let mut wrong = Vec::new();
    for (form, beside, centres, blends) in cases {
        for &[x, y] in centres {
            let apart = x.det_hypot(y);
            let part = beside.put(&form.put(&plate, 0.0, 0.0), x, y);
            let before = crate::measure(&part).unwrap().volume;
            // the side of the rim away from the ball, and what runs on from it
            let far = -form.radius() / apart;
            let rim = tangent_chain(&part, &[Vec3::new(x * far, y * far, TOP)]).unwrap();
            for &blend in blends {
                let case = format!("{form:?}, {beside:?} at {x}, {y}, {blend:?}");
                let built = match blend {
                    Chamfer(d) => chamfer(&part, &rim, d),
                    Round(d) => fillet(&part, &rim, d),
                };
                let b = match built {
                    Ok(b) => b,
                    Err(e) => {
                        wrong.push(format!("{case}: {e}"));
                        continue;
                    }
                };
                assert!(b.validity().is_empty(), "{case}: {:?}", b.validity());
                let after = crate::measure(&b).unwrap().volume;
                // taken off a rim cut into the plate, added at the foot of what stands on it
                let v = match form {
                    Bore(_) | Pocket(_) => before - after,
                    Boss(_) | Ball(_) => after - before,
                };
                let want = blended(form, beside, apart, blend);
                if (v - want).abs() > 1e-3 {
                    wrong.push(format!("{case}: {v} for {want}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

/// A square tongue rounded to a rod as thick as it is long, its end rounded by the rod's radius:
/// half a ball, a quarter from each of the rod's four faces. No ball's rim, so its pieces are not
/// joined where the rod's foot comes within the round's reach (#26082).
#[test]
fn a_rod_tongues_end_rounds_to_a_quarter_ball_from_each_of_its_faces() {
    let r = 0.85;
    let tab = box_solid(Vec3::new(16.5, 5.55, 0.0), Vec3::new(21.1, 11.95, 3.0)).unwrap();
    let tongue = box_solid(Vec3::new(17.95, 4.7, 0.9), Vec3::new(19.65, 5.55, 2.6)).unwrap();
    let part = boolean(&tab, &tongue, BoolOp::Union).unwrap().unwrap();
    let sides = [[19.65, 2.6], [17.95, 2.6], [17.95, 0.9], [19.65, 0.9]].map(|[x, z]| Vec3::new(x, 5.125, z));
    let rod = fillet(&part, &tangent_chain(&part, &sides).unwrap(), r).unwrap();
    let end = tangent_chain(&rod, &[Vec3::new(18.8, 4.7, 2.6)]).unwrap();
    let b = fillet(&rod, &end, r).unwrap();
    assert!(b.validity().is_empty(), "{:?}", b.validity());
    let (v, want) = (crate::measure(&b).unwrap().volume, 4.6 * 6.4 * 3.0 + 2.0 / 3.0 * PI * r * r * r);
    assert!((v - want).abs() < 1e-6, "{v} for {want}");
    // the flat end is gone, the four rod faces are the ball's quarters
    assert_eq!((rod.face_count(), b.face_count()), (11, 10));
}
