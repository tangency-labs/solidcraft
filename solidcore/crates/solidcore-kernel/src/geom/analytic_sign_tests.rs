#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test

use std::cmp::Ordering::{self, Equal, Greater, Less};

use super::*;
use cad_geom::interval::{next_down, next_up};

/// `2^k` for a normal power, built from its bits (`powi` is disallowed in solidcore).
fn pow2(k: i32) -> f64 {
    #[allow(clippy::cast_sign_loss)]
    let biased = (1023 + k) as u64;
    f64::from_bits(biased << 52)
}

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

/// An exact dyadic rational `n / 2^(d K)`, `K = SCALE`: the independent reference the tests
/// compare against, in checked `i128` arithmetic (a test that overflows panics, never passes).
#[derive(Clone, Copy)]
struct Q {
    n: i128,
    d: u32,
}

const SCALE: u32 = 8;

impl Q {
    /// A double that is a multiple of `2^-SCALE`, exactly.
    fn of(x: f64) -> Self {
        let scaled = x * f64::from(1_u32 << SCALE);
        assert!(
            scaled.fract() == 0.0 && scaled.abs() < pow2(60),
            "{x} is not on the test grid"
        );
        #[allow(clippy::cast_possible_truncation)]
        Self {
            n: scaled as i128,
            d: 1,
        }
    }
    fn int(k: i128) -> Self {
        Self { n: k, d: 0 }
    }
    fn align(self, d: u32) -> i128 {
        self.n
            .checked_mul(1_i128 << ((d - self.d) * SCALE))
            .unwrap()
    }
    fn add(self, o: Self) -> Self {
        let d = self.d.max(o.d);
        Self {
            n: self.align(d).checked_add(o.align(d)).unwrap(),
            d,
        }
    }
    fn neg(self) -> Self {
        Self {
            n: -self.n,
            d: self.d,
        }
    }
    fn sub(self, o: Self) -> Self {
        self.add(o.neg())
    }
    fn mul(self, o: Self) -> Self {
        Self {
            n: self.n.checked_mul(o.n).unwrap(),
            d: self.d + o.d,
        }
    }
    fn sign(self) -> Ordering {
        self.n.cmp(&0)
    }
}

fn q3(p: Vec3) -> [Q; 3] {
    [Q::of(p.x), Q::of(p.y), Q::of(p.z)]
}

fn qdot(a: [Q; 3], b: [Q; 3]) -> Q {
    a[0].mul(b[0]).add(a[1].mul(b[1])).add(a[2].mul(b[2]))
}

fn qsub3(a: [Q; 3], b: [Q; 3]) -> [Q; 3] {
    [a[0].sub(b[0]), a[1].sub(b[1]), a[2].sub(b[2])]
}

fn ref_plane(x: Vec3, o: Vec3, n: Vec3) -> Ordering {
    qdot(q3(n), qsub3(q3(x), q3(o))).sign()
}

fn ref_sphere(x: Vec3, c: Vec3, r: f64) -> Ordering {
    let d = qsub3(q3(x), q3(c));
    qdot(d, d).sub(Q::of(r).mul(Q::of(r))).sign()
}

fn ref_cone(x: Vec3, o: Vec3, a: Vec3, r: f64, t: f64) -> Ordering {
    let d = qsub3(q3(x), q3(o));
    let h = qdot(d, q3(a));
    let rad = Q::of(r).add(Q::of(t).mul(h));
    if rad.sign() == Less {
        return Greater;
    }
    qdot(d, d).sub(h.mul(h)).sub(rad.mul(rad)).sign()
}

fn ref_torus(x: Vec3, c: Vec3, a: Vec3, big: f64, small: f64) -> Ordering {
    let d = qsub3(q3(x), q3(c));
    let h = qdot(d, q3(a));
    let dd = qdot(d, d);
    let mm = Q::of(big).mul(Q::of(big));
    let s = dd.add(mm).sub(Q::of(small).mul(Q::of(small)));
    let q = Q::int(4).mul(mm).mul(dd.sub(h.mul(h)));
    s.mul(s).sub(q).sign()
}

/// A small xorshift generator: the tests need no dependency for their random inputs.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    /// A multiple of `2^-SCALE` in `(-2^bits, 2^bits)`.
    fn grid(&mut self, bits: u32) -> f64 {
        let span = 1_u64 << (bits + SCALE);
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_wrap)]
        let k = (self.next() % (2 * span)) as i64 - span as i64;
        #[allow(clippy::cast_precision_loss)]
        let x = k as f64;
        x / f64::from(1_u32 << SCALE)
    }
    fn grid3(&mut self, bits: u32) -> Vec3 {
        v(self.grid(bits), self.grid(bits), self.grid(bits))
    }
    /// A step of `-2, -1, 0, 1, 2` grid units, to land beside and on a surface.
    fn nudge(&mut self) -> f64 {
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_wrap)]
        let k = (self.next() % 5) as i64 - 2;
        #[allow(clippy::cast_precision_loss)]
        let x = k as f64;
        x / f64::from(1_u32 << SCALE)
    }
}

#[test]
fn window_and_roundoff_constants_are_the_powers_of_two_they_name() {
    assert_eq!(WINDOW_LO, pow2(-64));
    assert_eq!(WINDOW_HI, pow2(64));
    assert_eq!(U, pow2(-53));
    assert_eq!(err(4), 5.0 * pow2(-53));
}

#[test]
fn a_plane_side_is_exact_where_the_double_sum_cancels() {
    // (1 + 1e16) - 1e16 is 0 in doubles; the exact value is 1
    let n = v(1.0, 1.0, 1.0);
    assert_eq!(
        plane_side(v(1.0, 1e16, -1e16), Vec3::ZERO, n),
        Some(Greater)
    );
    assert_eq!(plane_side(v(-1.0, 1e16, -1e16), Vec3::ZERO, n), Some(Less));
    assert_eq!(plane_side(v(0.0, 1e16, -1e16), Vec3::ZERO, n), Some(Equal));
}

#[test]
fn a_plane_a_millionth_steep_is_told_from_its_neighbour() {
    // wedge-a-millionth-steep: the plane z = 1e-6 y through the x axis
    let n = v(0.0, -1e-6, 1.0);
    assert_eq!(plane_side(v(3.0, -5.0, 0.0), Vec3::ZERO, n), Some(Greater));
    assert_eq!(plane_side(v(3.0, 5.0, 0.0), Vec3::ZERO, n), Some(Less));
    assert_eq!(plane_side(v(3.0, 0.0, 0.0), Vec3::ZERO, n), Some(Equal));
}

#[test]
fn sphere_points_on_and_one_double_off_are_placed_exactly() {
    for c in [Vec3::ZERO, v(1_073_741_824.0, -3.0, 0.5)] {
        let on = v(c.x + 3.0, c.y + 4.0, c.z);
        assert_eq!(sphere_side(on, c, 5.0), Some(Equal));
        assert_eq!(
            sphere_side(v(on.x, next_up(on.y), on.z), c, 5.0),
            Some(Greater)
        );
        assert_eq!(
            sphere_side(v(on.x, next_down(on.y), on.z), c, 5.0),
            Some(Less)
        );
    }
    // thin-lens: the second ball's rim point (5, 0, 0) lies inside the first ball by 1e-6
    let second = v(9.999_999, 0.0, 0.0);
    assert_eq!(sphere_side(v(5.0, 0.0, 0.0), second, 5.0), Some(Less));
    assert_eq!(
        sphere_side(v(4.999_999, 0.0, 0.0), Vec3::ZERO, 5.0),
        Some(Less)
    );
}

#[test]
fn cylinder_and_cone_points_are_placed_exactly_and_past_the_apex_is_outside() {
    // the cylinder of radius 5 about the x axis
    let (o, ax) = (Vec3::ZERO, v(1.0, 0.0, 0.0));
    assert_eq!(cone_side(v(7.0, 3.0, 4.0), o, ax, 5.0, 0.0), Some(Equal));
    assert_eq!(
        cone_side(v(7.0, 3.0, next_up(4.0)), o, ax, 5.0, 0.0),
        Some(Greater)
    );
    assert_eq!(
        cone_side(v(7.0, 3.0, next_down(4.0)), o, ax, 5.0, 0.0),
        Some(Less)
    );
    // the cone of radius 1 + 0.75 h about z: radius 4 at h = 4
    let az = v(0.0, 0.0, 1.0);
    assert_eq!(cone_side(v(0.0, 4.0, 4.0), o, az, 1.0, 0.75), Some(Equal));
    assert_eq!(cone_side(v(0.0, 3.0, 4.0), o, az, 1.0, 0.75), Some(Less));
    // at h = -2 the radius is -0.5: past the apex, outside even on the axis
    assert_eq!(
        cone_side(v(0.0, 0.0, -2.0), o, az, 1.0, 0.75),
        Some(Greater)
    );
    // the apex itself, h = -4/3, is not a double; h = -2 with radius 1.5 puts it at h = -2
    assert_eq!(cone_side(v(0.0, 0.0, -2.0), o, az, 1.5, 0.75), Some(Equal));
}

#[test]
fn torus_points_are_placed_exactly() {
    let (c, az) = (Vec3::ZERO, v(0.0, 0.0, 1.0));
    for on in [
        v(13.0, 0.0, 4.0),
        v(10.0, 0.0, 5.0),
        v(15.0, 0.0, 0.0),
        v(5.0, 0.0, 0.0),
        v(0.0, -13.0, -4.0),
    ] {
        assert_eq!(
            torus_side(on, c, az, 10.0, 5.0),
            Some(ref_torus(on, c, az, 10.0, 5.0)),
            "{on:?}"
        );
    }
    assert_eq!(torus_side(v(13.0, 0.0, 4.0), c, az, 10.0, 5.0), Some(Equal));
    assert_eq!(
        torus_side(v(13.0, 0.0, next_up(4.0)), c, az, 10.0, 5.0),
        Some(Greater)
    );
    assert_eq!(torus_side(v(10.0, 0.0, 0.0), c, az, 10.0, 5.0), Some(Less));
    assert_eq!(torus_side(Vec3::ZERO, c, az, 10.0, 5.0), Some(Greater));
    // not a ring torus
    assert_eq!(torus_side(Vec3::ZERO, c, az, 5.0, 5.0), None);
    assert_eq!(torus_side(Vec3::ZERO, c, az, 5.0, 0.0), None);
}

#[test]
fn inputs_outside_the_window_answer_none() {
    let tiny = 1e-300;
    assert_eq!(sphere_side(v(5.0 + tiny, 0.0, tiny), Vec3::ZERO, 5.0), None);
    assert_eq!(sphere_side(v(f64::NAN, 0.0, 0.0), Vec3::ZERO, 5.0), None);
    assert_eq!(
        plane_side(v(1e30, 0.0, 0.0), Vec3::ZERO, v(1.0, 0.0, 0.0)),
        None
    );
    assert_eq!(
        plane_side(Vec3::ZERO, Vec3::ZERO, v(f64::INFINITY, 0.0, 0.0)),
        None
    );
    assert_eq!(
        cone_side(Vec3::ZERO, Vec3::ZERO, v(0.0, 0.0, 1.0), 1.0, f64::NAN),
        None
    );
}

/// Random points on the test grid, each set beside a surface by building the surface through
/// a grid point and nudging the point a few grid steps: every side test must equal the exact
/// reference, whether its filter decided or its exact path did.
#[test]
fn every_side_test_equals_the_exact_reference_on_random_grid_points() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..20_000 {
        let o = rng.grid3(6);
        let n = rng.grid3(3);
        let x = rng.grid3(6);
        assert_eq!(plane_side(x, o, n), Some(ref_plane(x, o, n)));
        // a plane through x along n's perpendicular: x itself, nudged
        let x2 = v(x.x + rng.nudge(), x.y, x.z);
        let o2 = v(x.x, x.y, x.z);
        assert_eq!(plane_side(x2, o2, n), Some(ref_plane(x2, o2, n)));

        let c = rng.grid3(5);
        let p = rng.grid3(5);
        let r = rng.grid(5).abs();
        assert_eq!(
            sphere_side(p, c, r),
            Some(ref_sphere(p, c, r)),
            "{p:?} {c:?} {r}"
        );

        let a = rng.grid3(1);
        let t = rng.grid(1);
        let rad = rng.grid(3);
        let q = rng.grid3(4);
        assert_eq!(
            cone_side(q, o, a, rad, t),
            Some(ref_cone(q, o, a, rad, t)),
            "{q:?} {o:?} {a:?} {rad} {t}"
        );

        let big = rng.grid(3).abs() + 4.0;
        let small = (rng.grid(1).abs() + 0.5).min(big - 1.0);
        assert_eq!(
            torus_side(q, c, a, big, small),
            Some(ref_torus(q, c, a, big, small))
        );
    }
}

/// Points on a sphere from Pythagorean quadruples `(m^2 + n^2 - p^2 - q^2, 2 (m q + n p),
/// 2 (n q - m p))` of norm `m^2 + n^2 + p^2 + q^2`, scaled onto the grid and moved off it by a
/// few steps: the filter cannot decide these, so they test the exact path against the
/// reference, the on-surface ones as `Equal`.
#[test]
fn points_on_a_sphere_and_steps_off_it_take_the_exact_path_and_equal_the_reference() {
    let mut rng = Rng(0x0123_4567_89ab_cdef);
    let mut on = 0;
    for _ in 0..20_000 {
        #[allow(clippy::cast_precision_loss)]
        let small = |rng: &mut Rng| (rng.next() % 9) as f64 - 4.0;
        let (m, n, p, q) = (
            small(&mut rng),
            small(&mut rng),
            small(&mut rng),
            small(&mut rng),
        );
        let norm = m * m + n * n + p * p + q * q;
        if norm == 0.0 {
            continue;
        }
        let unit = 1.0 / f64::from(1_u32 << SCALE);
        let k = rng.grid(2).abs() + unit;
        let c = rng.grid3(10);
        let d = v(
            m * m + n * n - p * p - q * q,
            2.0 * (m * q + n * p),
            2.0 * (n * q - m * p),
        );
        let x = v(
            c.x + d.x * k + rng.nudge(),
            c.y + d.y * k + rng.nudge(),
            c.z + d.z * k,
        );
        let want = ref_sphere(x, c, norm * k);
        assert_eq!(
            sphere_side(x, c, norm * k),
            Some(want),
            "{x:?} {c:?} {}",
            norm * k
        );
        on += usize::from(want == Equal);
    }
    assert!(on > 100, "only {on} points on their spheres");
}

/// The filter alone never contradicts the exact evaluation on random doubles of every size
/// in the window (not only grid points).
#[test]
fn filter_decisions_agree_with_the_exact_path_on_random_doubles() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let wide = |rng: &mut Rng| {
        #[allow(clippy::cast_precision_loss)]
        let m = (rng.next() >> 11) as f64 / pow2(53);
        #[allow(clippy::cast_possible_wrap)]
        let e = (rng.next() % 40) as i32 - 20;
        let s = if rng.next() & 1 == 0 { 1.0 } else { -1.0 };
        s * (0.5 + m) * pow2(e)
    };
    for _ in 0..20_000 {
        let x = v(wide(&mut rng), wide(&mut rng), wide(&mut rng));
        let o = v(wide(&mut rng), wide(&mut rng), wide(&mut rng));
        let a = v(wide(&mut rng), wide(&mut rng), wide(&mut rng));
        let (r, t) = (wide(&mut rng).abs(), wide(&mut rng));
        assert_eq!(plane_side(x, o, a), plane_side_exact(x, o, a));
        assert_eq!(sphere_side(x, o, r), sphere_side_exact(x, o, r));
        let rad = cone_radius_exact(x, o, a, r, t);
        let cone = if rad == Some(Less) {
            Some(Greater)
        } else {
            cone_side_exact(x, o, a, r, t)
        };
        assert_eq!(cone_side(x, o, a, r, t), cone);
        let (big, small) = (r + 1.0, r.min(1.0) * 0.5);
        assert_eq!(
            torus_side(x, o, a, big, small),
            torus_side_exact(x, o, a, big, small)
        );
    }
}
