//! #43041: a pipe with an off-centre reducer, shelled closed, is hollowed. The reducer's seam runs
//! on past the rim where its inset meets the next pipe's, so the kernel's first shell of these
//! three fails the body check, and the one with the seam turned clear is the answer.

use std::f64::consts::TAU;

use cad_geom::det::DetMath;
use solidcore_record::{Loop2, Plane, Region2, Vec2};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::Rigor;
use solidcraft_kernel_solidcore::rigor::{with_rigor, within_retry};
use solidcraft_kernel_solidcore::{Body, BoolOp, boolean, extrude, loft, measure, shell};

/// Points round a section.
const ROUND: usize = 4000;

/// The side between a circle at height `z` (centre and radius) and one `h` above it: at `z + s` the
/// circle moves by `s * slope` and its radius grows by `s * widen`.
struct Side {
    z: f64,
    h: f64,
    centre: Vec2,
    radius: f64,
    slope: Vec2,
    widen: f64,
}

impl Side {
    fn new(z: f64, h: f64, [a, b]: [(Vec2, f64); 2]) -> Side {
        Side { z, h, centre: a.0, radius: a.1, slope: (b.0 - a.0) * (1.0 / h), widen: (b.1 - a.1) / h }
    }

    fn volume(&self) -> f64 {
        let (a, b) = (self.radius, self.radius + self.widen * self.h);
        std::f64::consts::PI * self.h * (a * a + a * b + b * b) / 3.0
    }

    /// The side moved in by `t`, cut at height `z`: its distance from `about` in direction `u`. The
    /// side's normal at angle `v` round the circle is `(e, -k) / q`, with `e` the direction of `v`,
    /// `k = slope . e + widen` and `q = sqrt(1 + k^2)`: a point moved in by `t` rises `t k / q`,
    /// so it comes from the circle that much lower.
    fn moved_in(&self, z: f64, t: f64, about: Vec2) -> Vec<(f64, f64)> {
        (0..ROUND)
            .map(|i| {
                let v = TAU * i as f64 / ROUND as f64;
                let e = Vec2::new(v.det_cos(), v.det_sin());
                let k = self.slope.x * e.x + self.slope.y * e.y + self.widen;
                let q = (1.0 + k * k).sqrt();
                let s = z - self.z - t * k / q;
                let p = self.centre + self.slope * s + e * (self.radius + self.widen * s - t / q) - about;
                (p.y.det_atan2(p.x).rem_euclid(TAU), p.x.det_hypot(p.y))
            })
            .collect()
    }
}

/// The distance at each of [`ROUND`] even directions, from points `(direction, distance)` round once.
fn at_even_directions(mut points: Vec<(f64, f64)>) -> Vec<f64> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (first, last) = (points[0], points[points.len() - 1]);
    points.insert(0, (last.0 - TAU, last.1));
    points.push((first.0 + TAU, first.1));
    let mut i = 0;
    (0..ROUND)
        .map(|n| {
            let u = TAU * n as f64 / ROUND as f64;
            while points[i + 1].0 < u {
                i += 1;
            }
            let (a, b) = (points[i], points[i + 1]);
            a.1 + (b.1 - a.1) * (u - a.0) / (b.0 - a.0)
        })
        .collect()
}

/// The hollow `t` inside `sides`, stacked and closed at both ends, summed over its flat
/// sections. The hollow is bounded by each side moved in, and beside a joint by both: by the nearer
/// one where the body bulges there and the farther one where it is waisted.
fn hollow(sides: &[Side], t: f64) -> f64 {
    let (bottom, top) = (t, sides.iter().map(|s| s.h).sum::<f64>() - t);
    let joints: Vec<f64> = sides[1..].iter().map(|s| s.z).collect();
    let reach = 1.6 * t;
    let area = |z: f64| {
        let at = |s: &Side, about| at_even_directions(s.moved_in(z, t, about));
        let square = |r: &[f64]| r.iter().map(|r| r * r).sum::<f64>() * TAU / (2.0 * ROUND as f64);
        match joints.iter().position(|j| (z - j).abs() <= reach) {
            None => {
                let s = sides.iter().rfind(|s| s.z <= z).unwrap();
                square(&at(s, s.centre + s.slope * (z - s.z)))
            }
            Some(j) => {
                let (below, above) = (&sides[j], &sides[j + 1]);
                let (a, b) = (at(below, above.centre), at(above, above.centre));
                let both: Vec<f64> = (0..ROUND)
                    .map(|i| {
                        let v = TAU * i as f64 / ROUND as f64;
                        let k = |s: &Side| s.slope.x * v.det_cos() + s.slope.y * v.det_sin() + s.widen;
                        if k(above) > k(below) { a[i].max(b[i]) } else { a[i].min(b[i]) }
                    })
                    .collect();
                square(&both)
            }
        }
    };
    let mut cuts = vec![bottom, top];
    cuts.extend(joints.iter().flat_map(|j| [j - reach, *j, j + reach]));
    cuts.sort_by(f64::total_cmp);
    cuts.windows(2)
        .map(|w| {
            let n = 100;
            let h = (w[1] - w[0]) / n as f64;
            (0..n).map(|i| area(w[0] + (i as f64 + 0.5) * h)).sum::<f64>() * h
        })
        .sum()
}

fn pipe(centre: Vec2, radius: f64, from: f64, to: f64) -> Body {
    extrude(&Plane::XY, &[Region2 { outer: Loop2::circle(centre, radius), holes: vec![] }], from, to).unwrap().pop().unwrap()
}

#[test]
fn a_closed_pipe_with_an_off_centre_reducer_is_hollowed() {
    // the lower pipe's radius and height, the reducer's height, the upper pipe's radius, centre and
    // height, the wall
    let pipes = [
        (16.096614, 21.601096, 12.040199, 11.66562, [0.628105, -12.520984], 6.358705, 0.202136),
        (95.333182, 103.999321, 218.435343, 115.663537, [45.010748, 53.637289], 77.565335, 2.251386),
        (105.348707, 121.285804, 126.800797, 106.846388, [60.515159, 28.918475], 151.913399, 4.479831),
    ];
    for (r, h, l, r2, [x, y], top, wall) in pipes {
        let (lower, upper) = ((Vec2::ZERO, r), (Vec2::new(x, y), r2));
        let sides = [Side::new(0.0, h, [lower, lower]), Side::new(h, l, [lower, upper]), Side::new(h + l, top, [upper, upper])];
        let want = sides.iter().map(Side::volume).sum::<f64>() - hollow(&sides, wall);
        let reducer = loft(&[(Plane::XY.offset(h), Loop2::circle(Vec2::ZERO, r)), (Plane::XY.offset(h + l), Loop2::circle(upper.0, r2))]).unwrap();
        let body = boolean(&pipe(Vec2::ZERO, r, 0.0, h), &reducer, BoolOp::Union).unwrap().unwrap();
        let body = boolean(&body, &pipe(upper.0, r2, h + l, h + l + top), BoolOp::Union).unwrap().unwrap();
        // as a design is worked out: without proofs first, and with them where that is refused
        let fast = with_rigor(Rigor::Fast, || within_retry(true, || shell(&body, &[], wall)).0);
        let certified = with_rigor(Rigor::Certified, || shell(&body, &[], wall));
        for made in [fast.or_else(|_| certified.clone()), certified.clone()] {
            let made = made.unwrap_or_else(|e| panic!("r {r}, wall {wall}: {e}"));
            assert!(made.validity().is_empty(), "r {r}: {:?}", made.validity());
            assert_eq!(made.shell_count(), 2, "r {r}");
            let volume = measure(&made).unwrap().volume;
            assert!((volume - want).abs() < 1e-4 * want, "r {r}: {volume} against {want}");
        }
    }
}
