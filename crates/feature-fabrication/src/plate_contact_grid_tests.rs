//! Parity of the grid-pre-filtered [`plate_faces`] with its old all-pairs form, and the counts
//! that show the pairs tested drop. The old body is kept here verbatim as the reference.

use super::*;
use solidcraft_math::det::DetMath;
use std::cell::Cell;

thread_local! {
    /// Pairs the old form tested with `bearing`.
    static OLD_PAIR_TESTS: Cell<usize> = const { Cell::new(0) };
}

fn plate_faces_old(
    candidates: &[Plane],
    n: Vec3,
    tol: f64,
    strip_extent: impl Fn(Vec3) -> Result<(f64, f64)>,
) -> Result<core::result::Result<PlateFaces, NoPlateFaces>> {
    check_tol(tol)?;
    check_unit(n)?;
    for f in candidates {
        check_plane(*f)?;
    }
    let mut best: Option<PlateFaces> = None;
    let mut tied = false;
    for (i, a) in candidates.iter().enumerate() {
        if bearing(n, a.normal)? != Bearing::Square {
            continue;
        }
        for b in candidates.iter().skip(i + 1) {
            OLD_PAIR_TESTS.with(|c| c.set(c.get() + 1));
            if bearing(a.normal, b.normal)? != Bearing::Opposite {
                continue;
            }
            let (lo_face, hi_face) = if leads(b.normal) { (*a, *b) } else { (*b, *a) };
            let m = hi_face.normal;
            let lo = -lo_face.offset;
            let hi = hi_face.offset;
            let thickness = hi - lo;
            if thickness <= tol {
                continue;
            }
            let (s_lo, s_hi) = strip_extent(m)?;
            if !(s_lo.is_finite() && s_hi.is_finite() && s_lo <= s_hi) {
                return Err(invalid("the strip's extent is not finite and ordered"));
            }
            if (s_lo - lo).abs() > tol || (s_hi - hi).abs() > tol {
                continue;
            }
            let (w_lo, w_hi) = strip_extent(n.cross(m))?;
            if !(w_lo.is_finite() && w_hi.is_finite() && w_lo <= w_hi) {
                return Err(invalid("the strip's extent is not finite and ordered"));
            }
            if thickness > w_hi - w_lo + tol {
                continue;
            }
            let pair = PlateFaces { a: lo_face, b: hi_face, thickness };
            match best {
                Some(cur) if (cur.thickness - thickness).abs() <= tol => tied = true,
                Some(cur) if cur.thickness < thickness => {}
                _ => {
                    best = Some(pair);
                    tied = false;
                }
            }
        }
    }
    Ok(match best {
        None => Err(NoPlateFaces::NoPair),
        Some(_) if tied => Err(NoPlateFaces::NotAPlate),
        Some(p) => Ok(p),
    })
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
    fn below(&mut self, k: usize) -> usize {
        ((self.next() * k as f64) as usize).min(k - 1)
    }
}

/// `m` turned about `n` by `angle` radians (stays unit).
fn turned(m: Vec3, n: Vec3, angle: f64) -> Vec3 {
    (m * angle.det_cos() + n.cross(m) * angle.det_sin()).unitized().expect("unit")
}

fn plane_of(normal: Vec3, offset: f64) -> Plane {
    Plane { normal, offset }
}

/// A strip extent function: the rectangle `[0, len] x [0, wid]` in the plane `z = 0`.
fn rect_strip(len: f64, wid: f64) -> impl Fn(Vec3) -> Result<(f64, f64)> {
    move |m: Vec3| {
        let levels = [(0.0, 0.0), (len, 0.0), (0.0, wid), (len, wid)].map(|(x, y)| m.dot(Vec3::new(x, y, 0.0)));
        Ok((levels.iter().copied().fold(f64::INFINITY, f64::min), levels.iter().copied().fold(f64::NEG_INFINITY, f64::max)))
    }
}

const TOL: f64 = 1.0e-3;
const N: Vec3 = Vec3::Z;

/// Candidate sets holding the plate's faces (the rectangle's), tilted by `tilt`, plus `extra`
/// random planes (some within the slack of an opposite of another).
fn random_case(rng: &mut Rng, extra: usize) -> (Vec<Plane>, f64, f64) {
    let (len, wid) = (10.0 + rng.next() * 100.0, 1.0 + rng.next() * 20.0);
    let slacks = [0.0, 0.5e-6, 0.999e-6, 1.0e-6, 1.001e-6, 2.0e-6, 1.0e-4];
    let mut out = Vec::new();
    for dir in [Vec3::X, Vec3::Y] {
        let (lo, hi) = if dir == Vec3::X { (0.0, len) } else { (0.0, wid) };
        let tilt = slacks[rng.below(slacks.len())] * if rng.next() < 0.5 { 1.0 } else { -1.0 };
        let off = if rng.next() < 0.3 { TOL * (rng.next() * 2.2 - 1.1) } else { 0.0 };
        out.push(plane_of(turned(-dir, N, tilt), -lo));
        out.push(plane_of(turned(dir, N, -tilt), hi + off));
    }
    for _ in 0..extra {
        let base = [Vec3::X, Vec3::Y, -Vec3::X, -Vec3::Y, Vec3::Z][rng.below(5)];
        let ang = if rng.next() < 0.5 { slacks[rng.below(slacks.len())] } else { (rng.next() - 0.5) * 3.0 };
        let normal = turned(base, N, ang);
        let normal = if rng.next() < 0.1 { normal.cross(Vec3::Y).unitized().unwrap_or(normal) } else { normal };
        out.push(plane_of(normal, (rng.next() - 0.2) * 120.0));
    }
    for i in (1..out.len()).rev() {
        out.swap(i, rng.below(i + 1));
    }
    (out, len, wid)
}

fn same(a: &[Plane], n: Vec3, tol: f64, len: f64, wid: f64) {
    let new = plate_faces(a, n, tol, rect_strip(len, wid));
    let old = plate_faces_old(a, n, tol, rect_strip(len, wid));
    assert_eq!(format!("{new:?}"), format!("{old:?}"), "{a:?}");
}

#[test]
fn parity_random_with_fixed_seed() {
    let mut rng = Rng(0x5eed_1234_abcd_0001);
    let mut found = 0;
    for case in 0..3000 {
        let (c, len, wid) = random_case(&mut rng, case % 12);
        same(&c, N, TOL, len, wid);
        found += usize::from(matches!(plate_faces(&c, N, TOL, rect_strip(len, wid)), Ok(Ok(_))));
    }
    assert!(found > 100, "only {found} cases found a plate");
}

#[test]
fn parity_on_ties_and_duplicates() {
    // A square post, a plate with every face doubled, and the same face listed three times.
    let post = [plane_of(-Vec3::X, 0.0), plane_of(Vec3::X, 5.0), plane_of(-Vec3::Y, 0.0), plane_of(Vec3::Y, 5.0)];
    same(&post, N, TOL, 5.0, 5.0);
    let doubled = [post[0], post[1], post[0], post[1], post[1], post[2], post[3], post[2]];
    same(&doubled, N, TOL, 5.0, 40.0);
    // Offsets exactly at the tolerance of the strip's extent.
    for d in [TOL, TOL * (1.0 + 1e-12), TOL * (1.0 - 1e-12)] {
        let c = [plane_of(-Vec3::X, 0.0), plane_of(Vec3::X, 5.0 + d), plane_of(-Vec3::Y, 0.0), plane_of(Vec3::Y, 30.0)];
        same(&c, N, TOL, 5.0, 30.0);
    }
    // Degenerate: nothing, one plane, a zero tolerance.
    same(&[], N, TOL, 5.0, 5.0);
    same(&post[..1], N, TOL, 5.0, 5.0);
    same(&post, N, 0.0, 5.0, 5.0);
}

#[test]
fn parity_on_invalid_inputs_and_strip_errors() {
    let good = [plane_of(-Vec3::X, 0.0), plane_of(Vec3::X, 5.0)];
    let nan = Vec3::new(f64::NAN, 0.0, 0.0);
    let big = Vec3::new(1.0e300, 0.0, 0.0);
    let inf = Vec3::new(f64::INFINITY, 0.0, 0.0);
    for bad in [
        plane_of(nan, 0.0),
        plane_of(big, 0.0),
        plane_of(inf, 0.0),
        plane_of(-Vec3::X, f64::NAN),
        plane_of(-Vec3::X, f64::INFINITY),
        plane_of(Vec3::X * 2.0, 0.0),
    ] {
        same(&[good[0], bad, good[1]], N, TOL, 5.0, 5.0);
    }
    for tol in [f64::NAN, f64::INFINITY, -1.0] {
        same(&good, N, tol, 5.0, 5.0);
    }
    same(&good, nan, TOL, 5.0, 5.0);
    // A strip extent that fails, or is not ordered, is hit at the same pair by both.
    let c = [plane_of(-Vec3::X, 0.0), plane_of(Vec3::X, 5.0), plane_of(-Vec3::Y, 0.0), plane_of(Vec3::Y, 5.0)];
    let bad_strips: [&dyn Fn(Vec3) -> Result<(f64, f64)>; 3] =
        [&|m| if m.y.abs() > 0.5 { Err(invalid("strip failed")) } else { rect_strip(5.0, 5.0)(m) }, &|_| Ok((1.0, 0.0)), &|_| Ok((f64::NAN, 1.0))];
    for s in bad_strips {
        let new = plate_faces(&c, N, TOL, s);
        let old = plate_faces_old(&c, N, TOL, s);
        assert_eq!(format!("{new:?}"), format!("{old:?}"));
    }
}

/// `p` normals spread over directions square to `N`, each with an opposite twin.
fn many(p: usize) -> Vec<Plane> {
    let mut out = Vec::new();
    for k in 0..p / 2 {
        let m = turned(Vec3::X, N, k as f64 * 0.0123);
        out.push(plane_of(-m, 0.0));
        out.push(plane_of(m, 1.0 + (k % 7) as f64));
    }
    out
}

fn counts(p: usize) -> (usize, usize) {
    let c = many(p);
    OLD_PAIR_TESTS.with(|x| x.set(0));
    PAIR_TESTS.with(|x| x.set(0));
    let old = plate_faces_old(&c, N, TOL, rect_strip(1000.0, 1000.0));
    let new = plate_faces(&c, N, TOL, rect_strip(1000.0, 1000.0));
    assert_eq!(format!("{new:?}"), format!("{old:?}"));
    (OLD_PAIR_TESTS.with(Cell::get), PAIR_TESTS.with(Cell::get))
}

#[test]
fn pairs_tested_drop_by_a_large_factor() {
    let (old, new) = counts(400);
    assert!(new * 50 < old, "old {old}, new {new}");
}

#[test]
#[ignore = "prints the pair counts"]
fn bench_pair_counts() {
    for p in [100, 400, 1600, 3200] {
        let (old, new) = counts(p);
        println!("plate_faces P={p}: bearing pair tests old={old} new={new}");
    }
}
