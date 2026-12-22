#![allow(clippy::unwrap_used, clippy::indexing_slicing)] // test

use std::cmp::Ordering;

use super::*;
use cad_geom::interval::{next_down, next_up};
use Contact::{Apart, Crossing, Inside, Same, Touching, TouchingInside};
use Meets::{Along, Never, Once, Twice};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3 { x, y, z }
}

#[test]
fn spheres_touch_cross_nest_and_coincide_exactly() {
    let o = Vec3::ZERO;
    assert_eq!(
        sphere_sphere(o, 5.0, v(10.0, 0.0, 0.0), 5.0),
        Some(Touching)
    );
    assert_eq!(
        sphere_sphere(o, 5.0, v(next_up(10.0), 0.0, 0.0), 5.0),
        Some(Apart)
    );
    // thin-lens: centres 9.999999 apart, overlapping 1e-6 deep
    assert_eq!(
        sphere_sphere(o, 5.0, v(9.999_999, 0.0, 0.0), 5.0),
        Some(Crossing)
    );
    assert_eq!(
        sphere_sphere(o, 5.0, v(2.0, 0.0, 0.0), 3.0),
        Some(TouchingInside)
    );
    assert_eq!(sphere_sphere(o, 5.0, v(1.0, 0.0, 0.0), 3.0), Some(Inside));
    assert_eq!(sphere_sphere(o, 5.0, o, 5.0), Some(Same));
    assert_eq!(sphere_sphere(o, 5.0, o, 4.0), Some(Inside));
    // a large offset keeps the decision exact
    let far = v(1_073_741_824.0, 7.0, -3.0);
    assert_eq!(
        sphere_sphere(far, 5.0, v(far.x + 6.0, far.y + 8.0, far.z), 5.0),
        Some(Touching)
    );
}

#[test]
fn a_plane_and_a_sphere_touch_only_at_the_radius() {
    let n = v(0.0, 0.0, 2.0);
    assert_eq!(
        plane_sphere(Vec3::ZERO, n, v(1.0, 2.0, 5.0), 5.0),
        Some(Touching)
    );
    assert_eq!(
        plane_sphere(Vec3::ZERO, n, v(1.0, 2.0, 5.0), next_up(5.0)),
        Some(Crossing)
    );
    assert_eq!(
        plane_sphere(Vec3::ZERO, n, v(1.0, 2.0, next_up(5.0)), 5.0),
        Some(Apart)
    );
    assert_eq!(
        plane_sphere(Vec3::ZERO, Vec3::ZERO, v(1.0, 2.0, 5.0), 5.0),
        None
    );
}

#[test]
fn planes_a_millionth_apart_in_slope_or_offset_are_not_one_plane() {
    let z = v(0.0, 0.0, 1.0);
    // wedge-a-millionth-steep: z = 0 against z = 1e-6 y
    assert_eq!(
        plane_plane(Vec3::ZERO, z, Vec3::ZERO, v(0.0, -1e-6, 1.0)),
        Some(Crossing)
    );
    // boxes-a-hair-apart: faces 1e-8 apart
    assert_eq!(
        plane_plane(Vec3::ZERO, z, v(3.0, 4.0, 1e-8), z),
        Some(Apart)
    );
    assert_eq!(
        plane_plane(Vec3::ZERO, z, v(3.0, 4.0, 0.0), v(0.0, 0.0, -7.0)),
        Some(Same)
    );
    assert_eq!(plane_plane(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, z), None);
    // a NaN normal is outside the window, even where the first cross component is decided
    let y = v(0.0, 1.0, 0.0);
    assert_eq!(
        plane_plane(Vec3::ZERO, v(f64::NAN, 0.0, 1.0), Vec3::ZERO, y),
        None
    );
    assert_eq!(
        plane_plane(Vec3::ZERO, y, Vec3::ZERO, v(f64::NAN, 0.0, 1.0)),
        None
    );
    assert_eq!(
        plane_plane(Vec3::ZERO, v(f64::INFINITY, 0.0, 1.0), Vec3::ZERO, y),
        None
    );
    // and so is an origin, for normals that cross whatever the origins are
    for bad in [f64::NAN, f64::INFINITY] {
        assert_eq!(plane_plane(v(bad, 0.0, 0.0), z, Vec3::ZERO, y), None);
        assert_eq!(plane_plane(Vec3::ZERO, z, v(0.0, 0.0, bad), y), None);
    }
    assert_eq!(
        plane_plane(Vec3::ZERO, z, v(3.0, 4.0, 5.0), y),
        Some(Crossing)
    );
}

#[test]
fn a_plane_across_a_cylinder_s_axis_answers_none_for_a_bad_origin_or_radius() {
    let z = v(0.0, 0.0, 1.0);
    let o = Vec3::ZERO;
    assert_eq!(
        plane_cylinder(o, z, v(3.0, 4.0, 5.0), z, 2.0),
        Some(Crossing)
    );
    for bad in [f64::NAN, f64::INFINITY] {
        assert_eq!(plane_cylinder(o, z, o, z, bad), None);
        assert_eq!(plane_cylinder(v(bad, 0.0, 0.0), z, o, z, 2.0), None);
        assert_eq!(plane_cylinder(o, z, v(0.0, bad, 0.0), z, 2.0), None);
    }
}

#[test]
fn a_plane_and_a_cylinder_cross_unless_the_axis_lies_along_the_plane() {
    let z = v(0.0, 0.0, 1.0);
    let x = v(1.0, 0.0, 0.0);
    assert_eq!(
        plane_cylinder(Vec3::ZERO, z, v(0.0, 0.0, 5.0), x, 5.0),
        Some(Touching)
    );
    assert_eq!(
        plane_cylinder(Vec3::ZERO, z, v(0.0, 0.0, 4.999_999), x, 5.0),
        Some(Crossing)
    );
    assert_eq!(
        plane_cylinder(Vec3::ZERO, z, v(0.0, 0.0, 5.000_001), x, 5.0),
        Some(Apart)
    );
    assert_eq!(
        plane_cylinder(Vec3::ZERO, z, v(0.0, 0.0, 50.0), v(1.0, 0.0, 1e-12), 5.0),
        Some(Crossing)
    );
}

#[test]
fn crossed_and_parallel_cylinders_are_classified_exactly() {
    let (x, y) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
    let o1 = v(-15.0, 0.0, 0.0);
    // grazing-cylinders: axes 9.99 apart, radii 5 and 5
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(0.0, -15.0, 9.99), y, 5.0),
        Some(Crossing)
    );
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(0.0, -15.0, 10.0), y, 5.0),
        Some(Touching)
    );
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(0.0, -15.0, next_up(10.0)), y, 5.0),
        Some(Apart)
    );
    // axes that meet, equal radii: the Steinmetz pair, tangent at two points
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(0.0, -15.0, 0.0), y, 5.0),
        Some(TouchingInside)
    );
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(0.0, -15.0, 2.0), v(0.0, 3.0, 0.0), 3.0),
        Some(TouchingInside)
    );
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(0.0, -15.0, 1.0), y, 3.0),
        Some(Crossing)
    );
    // parallel axes
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(4.0, 6.0, 8.0), v(-2.0, 0.0, 0.0), 5.0),
        Some(Touching)
    );
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(4.0, 0.0, 2.0), x, 3.0),
        Some(TouchingInside)
    );
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(4.0, 0.0, 1.0), x, 3.0),
        Some(Inside)
    );
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(9.0, 0.0, 0.0), v(3.0, 0.0, 0.0), 5.0),
        Some(Same)
    );
    assert_eq!(
        cylinder_cylinder(o1, x, 5.0, v(9.0, 0.0, 0.0), x, 4.0),
        Some(Inside)
    );
}

#[test]
fn a_tangent_line_or_circle_meets_once() {
    let o = Vec3::ZERO;
    let x = v(1.0, 0.0, 0.0);
    assert_eq!(line_sphere(v(0.0, 5.0, 0.0), x, o, 5.0), Some(Once));
    assert_eq!(
        line_sphere(v(0.0, next_down(5.0), 0.0), x, o, 5.0),
        Some(Twice)
    );
    assert_eq!(line_sphere(v(0.0, 6.0, 0.0), x, o, 5.0), Some(Never));
    let z = v(0.0, 0.0, 1.0);
    assert_eq!(
        line_cylinder(v(5.0, 0.0, 0.0), v(0.0, 1.0, 1.0), o, z, 5.0),
        Some(Once)
    );
    assert_eq!(
        line_cylinder(v(next_down(5.0), 0.0, 0.0), v(0.0, 1.0, 1.0), o, z, 5.0),
        Some(Twice)
    );
    assert_eq!(
        line_cylinder(v(3.0, 4.0, 7.0), v(0.0, 0.0, -2.0), o, z, 5.0),
        Some(Along)
    );
    assert_eq!(line_cylinder(v(6.0, 0.0, 0.0), z, o, z, 5.0), Some(Never));
    assert_eq!(line_cylinder(o, x, o, z, 5.0), Some(Twice));
    // the circle of radius 5 in the xz plane against the planes z = c
    let y = v(0.0, 1.0, 0.0);
    assert_eq!(circle_plane(o, y, 5.0, v(0.0, 0.0, 5.0), z), Some(Once));
    assert_eq!(
        circle_plane(o, y, 5.0, v(0.0, 0.0, next_down(5.0)), z),
        Some(Twice)
    );
    assert_eq!(
        circle_plane(o, y, 5.0, v(0.0, 0.0, next_up(5.0)), z),
        Some(Never)
    );
    assert_eq!(
        circle_plane(o, z, 5.0, v(1.0, 1.0, 0.0), v(0.0, 0.0, -3.0)),
        Some(Along)
    );
    assert_eq!(circle_plane(o, z, 5.0, v(1.0, 1.0, 1e-9), z), Some(Never));
}

// ---- a reference in exact integers, on small integer inputs where tangencies are common ----

fn i(x: f64) -> i128 {
    assert!(x.fract() == 0.0 && x.abs() < 1e6);
    #[allow(clippy::cast_possible_truncation)]
    let k = x as i128;
    k
}

fn iv(p: Vec3) -> [i128; 3] {
    [i(p.x), i(p.y), i(p.z)]
}

fn idot(a: [i128; 3], b: [i128; 3]) -> i128 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn isub(a: [i128; 3], b: [i128; 3]) -> [i128; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn icross(a: [i128; 3], b: [i128; 3]) -> [i128; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn ref_round(outer: i128, inner: i128, same: bool) -> Contact {
    match outer.cmp(&0) {
        Ordering::Greater => Apart,
        Ordering::Equal => Touching,
        Ordering::Less => match inner.cmp(&0) {
            Ordering::Greater => Crossing,
            Ordering::Equal if same => Same,
            Ordering::Equal => TouchingInside,
            Ordering::Less => Inside,
        },
    }
}

fn ref_meets(f: i128) -> Meets {
    match f.cmp(&0) {
        Ordering::Greater => Twice,
        Ordering::Equal => Once,
        Ordering::Less => Never,
    }
}

struct Rng(u64);

impl Rng {
    fn int(&mut self, lo: i64, hi: i64) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        #[allow(clippy::cast_possible_wrap, clippy::cast_sign_loss)]
        let k = lo + (self.0 % ((hi - lo + 1) as u64)) as i64;
        #[allow(clippy::cast_precision_loss)]
        let x = k as f64;
        x
    }
    fn vec(&mut self, lo: i64, hi: i64) -> Vec3 {
        v(self.int(lo, hi), self.int(lo, hi), self.int(lo, hi))
    }
}

#[test]
fn every_contact_equals_the_integer_reference_on_small_integer_inputs() {
    let mut rng = Rng(0x5851_f42d_4c95_7f2d);
    let mut counts = [0usize; 6];
    for _ in 0..40_000 {
        let (c1, c2) = (rng.vec(-3, 3), rng.vec(-3, 3));
        let (r1, r2) = (rng.int(1, 4), rng.int(1, 4));
        let w = isub(iv(c2), iv(c1));
        let ww = idot(w, w);
        let (s, t) = (i(r1) + i(r2), i(r1) - i(r2));
        let want = ref_round(ww - s * s, ww - t * t, ww == 0 && t == 0);
        assert_eq!(
            sphere_sphere(c1, r1, c2, r2),
            Some(want),
            "{c1:?} {r1} {c2:?} {r2}"
        );
        counts[want as usize] += 1;

        let (n, a) = (rng.vec(-2, 2), rng.vec(-2, 2));
        if n != Vec3::ZERO {
            let g = idot(iv(n), w);
            let f = g * g - i(r1) * i(r1) * idot(iv(n), iv(n));
            let want = match f.cmp(&0) {
                Ordering::Greater => Apart,
                Ordering::Equal => Touching,
                Ordering::Less => Crossing,
            };
            assert_eq!(plane_sphere(c1, n, c2, r1), Some(want));
            if a != Vec3::ZERO {
                let want = if idot(iv(n), iv(a)) != 0 {
                    Crossing
                } else {
                    want
                };
                assert_eq!(plane_cylinder(c1, n, c2, a, r1), Some(want));
                let want = if icross(iv(n), iv(a)) != [0; 3] {
                    Crossing
                } else if idot(iv(n), w) == 0 {
                    Same
                } else {
                    Apart
                };
                assert_eq!(plane_plane(c1, n, c2, a), Some(want));
            }
        }

        let (a1, a2) = (rng.vec(-2, 2), rng.vec(-2, 2));
        if a1 != Vec3::ZERO && a2 != Vec3::ZERO {
            let c = icross(iv(a1), iv(a2));
            let want = if c == [0; 3] {
                let aa = idot(iv(a1), iv(a1));
                let wa = idot(w, iv(a1));
                let p = ww * aa - wa * wa;
                ref_round(p - s * s * aa, p - t * t * aa, t == 0)
            } else {
                let d = idot(w, c);
                let cc = idot(c, c);
                match ref_round(d * d - s * s * cc, d * d - t * t * cc, false) {
                    Inside => Crossing,
                    other => other,
                }
            };
            assert_eq!(
                cylinder_cylinder(c1, a1, r1, c2, a2, r2),
                Some(want),
                "{c1:?} {a1:?} {r1} {c2:?} {a2:?} {r2}"
            );
        }

        let (p, dir) = (rng.vec(-6, 6), rng.vec(-2, 2));
        if dir != Vec3::ZERO {
            let d = isub(iv(p), iv(c1));
            let vd = idot(iv(dir), d);
            let f = vd * vd - idot(iv(dir), iv(dir)) * (idot(d, d) - i(r1) * i(r1));
            assert_eq!(line_sphere(p, dir, c1, r1), Some(ref_meets(f)));
            if a1 != Vec3::ZERO {
                let aa = idot(iv(a1), iv(a1));
                let da = idot(d, iv(a1));
                let gamma = idot(d, d) * aa - da * da - i(r1) * i(r1) * aa;
                let want = if icross(iv(dir), iv(a1)) == [0; 3] {
                    if gamma == 0 {
                        Along
                    } else {
                        Never
                    }
                } else {
                    let va = idot(iv(dir), iv(a1));
                    let b = vd * aa - da * va;
                    let alpha = idot(iv(dir), iv(dir)) * aa - va * va;
                    ref_meets(b * b - alpha * gamma)
                };
                assert_eq!(
                    line_cylinder(p, dir, c1, a1, r1),
                    Some(want),
                    "{p:?} {dir:?} {c1:?} {a1:?} {r1}"
                );
            }
            if a2 != Vec3::ZERO {
                // the circle about p with normal dir and radius r2, against the plane (c1, a2)
                let n = iv(a2);
                let g = idot(n, d);
                let want = if icross(n, iv(dir)) == [0; 3] {
                    if g == 0 {
                        Along
                    } else {
                        Never
                    }
                } else {
                    let mm = idot(iv(dir), iv(dir));
                    let nm = idot(n, iv(dir));
                    ref_meets(i(r2) * i(r2) * (idot(n, n) * mm - nm * nm) - g * g * mm)
                };
                assert_eq!(
                    circle_plane(p, dir, r2, c1, a2),
                    Some(want),
                    "{p:?} {dir:?} {r2} {c1:?} {a2:?}"
                );
            }
        }
    }
    // the sphere pairs reached every contact
    assert!(counts.iter().all(|&k| k > 0), "{counts:?}");
}

/// The filters never contradict the exact evaluations on random doubles of every size.
#[test]
fn filter_decisions_agree_with_the_exact_paths_on_random_doubles() {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut wide = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        #[allow(clippy::cast_precision_loss)]
        let m = (state >> 11) as f64 / 9_007_199_254_740_992.0;
        let e = i32::try_from(state % 24).unwrap() - 12;
        let s = if state & (1 << 40) == 0 { 1.0 } else { -1.0 };
        #[allow(clippy::cast_sign_loss)]
        let scale = f64::from_bits(((1023 + e) as u64) << 52);
        s * (0.5 + m) * scale
    };
    for _ in 0..20_000 {
        let mut p = || v(wide(), wide(), wide());
        let (a, b, c, d) = (p(), p(), p(), p());
        let (r, q) = (wide().abs(), wide().abs());
        let decided = |side: Ordering, exact: Option<Ordering>| assert_eq!(Some(side), exact);
        if let Some(contact) = plane_sphere(a, b, c, r) {
            let side = match contact {
                Apart => Ordering::Greater,
                Touching => Ordering::Equal,
                _ => Ordering::Less,
            };
            decided(side, plane_sphere_exact(a, b, c, r));
        }
        if let Some(m) = line_sphere(a, b, c, r) {
            let side = match m {
                Twice => Ordering::Greater,
                Once => Ordering::Equal,
                _ => Ordering::Less,
            };
            decided(side, line_sphere_exact(a, b, c, r));
        }
        if let Some(m) = line_cylinder(a, b, c, d, r) {
            if !parallel(b, d).unwrap() {
                let side = match m {
                    Twice => Ordering::Greater,
                    Once => Ordering::Equal,
                    _ => Ordering::Less,
                };
                decided(side, line_cylinder_exact(a, b, c, d, r, false));
            }
        }
        if let Some(m) = circle_plane(a, b, r, c, d) {
            if !parallel(b, d).unwrap() {
                let side = match m {
                    Twice => Ordering::Greater,
                    Once => Ordering::Equal,
                    _ => Ordering::Less,
                };
                decided(side, circle_plane_exact(a, b, r, c, d));
            }
        }
        if let Some(contact) = cylinder_cylinder(a, b, r, c, d, q) {
            if !parallel(b, d).unwrap() {
                let outer = skew_pair_exact(a, b, r, c, d, q, false).unwrap();
                let want = match outer {
                    Ordering::Greater => Apart,
                    Ordering::Equal => Touching,
                    Ordering::Less => {
                        if skew_pair_exact(a, b, r, c, d, q, true).unwrap() == Ordering::Equal {
                            TouchingInside
                        } else {
                            Crossing
                        }
                    }
                };
                assert_eq!(contact, want);
            }
        }
        if let Some(contact) = sphere_sphere(a, r, c, q) {
            let outer = sphere_pair_exact(a, r, c, q, false).unwrap();
            let inner = || sphere_pair_exact(a, r, c, q, true);
            assert_eq!(Some(contact), round_contact(outer, inner, a == c && r == q));
        }
    }
}
