//! How a part of a face bends, read at stations: its least radius, and where it turns over on
//! itself. What a T-spline sheet's notes tell beside its seams.
//!
//! Upstream: none (not in SMLib).

use crate::error::{Result, SolidError};
use crate::geom::tol::{is_degenerate_vec3, ANG_TOL_RAD};
use crate::kernel::Kernel;
use crate::math::{det, Vec3};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::Side;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_basic::Surface;
use crate::query::face_chart::natural_normal;
use crate::query::rim_turn::GAUSS;
use crate::surface::surface::assert_valid::grid_has_non_monotonic_points_to_rounding;

fn invalid(op: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(op, reason)
}

/// The least principal radius of `face` over its part inside `rect` (in the face's own
/// parameters), from its exact first and second derivatives
/// ([`crate::eval::normal_section::principal_curvatures`]) at `stations[0] × stations[1]` evenly
/// spaced stations of that part, its edges included: the tightest bend a thin band's report
/// gives (measured at stations, no floor). Each station is
/// read from inside the part: on a knot from the span that starts there ([`Side::Left`]), at the
/// part's upper end from the one that ends there ([`Side::Right`]).
/// `None` where the face meets `rect` in no area, or the part is flat at every station.
///
/// # Errors
/// `InvalidInput` for fewer than two stations either way; the evaluation's errors.
pub fn least_radius(
    face: &Surface,
    rect: [[f64; 2]; 2],
    stations: [usize; 2],
) -> Result<Option<f64>> {
    const OP_RADIUS: &str = "query::sheet_bend::least_radius";
    let [nu, nv] = stations;
    if nu < 2 || nv < 2 {
        return Err(invalid(OP_RADIUS, "fewer than two stations"));
    }
    let r = face.parameter_bounds();
    let [[a0, a1], [b0, b1]] = rect;
    let (u0, u1, v0, v1) = (r.ul.max(a0), r.ur.min(a1), r.vb.max(b0), r.vt.min(b1));
    if !(u0 < u1 && v0 < v1) {
        return Ok(None);
    }
    let at = |lo: f64, hi: f64, i: usize, n: usize| {
        let x = lo + (hi - lo) * (i as f64 / (n - 1) as f64);
        let side = if i + 1 == n { Side::Right } else { Side::Left };
        (if i + 1 == n { hi } else { x }, side)
    };
    let mut most = 0.0f64;
    for i in 0..nu {
        let (u, su) = at(u0, u1, i, nu);
        for j in 0..nv {
            let (v, sv) = at(v0, v1, j, nv);
            let d = face.derivs(u, v, su, sv, true, 2, 2)?;
            let get = |k: usize, l: usize| {
                d.get(k)
                    .and_then(|row| row.get(l))
                    .copied()
                    .unwrap_or(Vec3::ZERO)
            };
            let mut p: crate::eval::Partials = [[Vec3::ZERO; crate::eval::MAX_PARTIAL_ORDER + 1];
                crate::eval::MAX_PARTIAL_ORDER + 1];
            for (k, row) in p.iter_mut().enumerate().take(3) {
                for (l, x) in row.iter_mut().enumerate().take(3 - k) {
                    *x = get(k, l);
                }
            }
            if let Some([k1, k2]) = crate::eval::normal_section::principal_curvatures(&p) {
                most = most.max(k1.abs()).max(k2.abs());
            }
        }
    }
    Ok((most > 0.0).then(|| 1.0 / most))
}

/// The vector area of `face`, `∫∫ S_u × S_v`, and its area, `∫∫ |S_u × S_v|`: the 8-point Gauss-Legendre rule
/// over each knot span. The first is what the face's border encloses, whatever lies inside it; on a flat face
/// the second is larger by twice what is folded over, read to some hundredths of the fold in a span it starts in.
///
/// # Errors
/// The evaluation's errors.
fn extent(face: &Surface) -> Result<(Vec3, f64)> {
    let (mut vector, mut area) = (Vec3::ZERO, 0.0);
    for u in face.u_knots().windows(2) {
        for v in face.v_knots().windows(2) {
            let (&[u0, u1], &[v0, v1]) = (u, v) else {
                continue;
            };
            let [du, dv] = [0.5 * (u1 - u0), 0.5 * (v1 - v0)];
            if !(du > 0.0 && dv > 0.0) {
                continue;
            }
            for (x, a) in GAUSS {
                for (y, b) in GAUSS {
                    let at = [u0 + du * (1.0 + x), v0 + dv * (1.0 + y)];
                    let d = face.derivs(at[0], at[1], Side::Left, Side::Left, true, 1, 1)?;
                    let get = |k: usize, l: usize| {
                        d.get(k)
                            .and_then(|row| row.get(l))
                            .copied()
                            .unwrap_or(Vec3::ZERO)
                    };
                    let n = get(1, 0).cross(get(0, 1)) * (a * b * du * dv);
                    vector += n;
                    area += n.length();
                }
            }
        }
    }
    Ok((vector, area))
}

/// How far a sheet's points may lie from one plane, as a part of its size, for it to be flat: rounding's.
const FLAT: f64 = 1e-9;

/// What the border of a flat sheet encloses.
#[derive(Clone, Copy, Debug)]
pub struct FlatOutline(f64);

impl FlatOutline {
    /// The outline of the sheet with the faces `faces`, each with the part it belongs to; `None` for a sheet
    /// that is not flat. The faces of one part (a chart of a cage) are turned one way, so what one encloses
    /// the wrong way round counts against the others; the parts add up whichever way each is turned.
    ///
    /// # Errors
    /// The evaluation's errors.
    pub fn of(faces: &[Surface], parts: &[usize]) -> Result<Option<Self>> {
        let enclosed = enclosed_and_covered(faces, parts)?.map(|[enclosed, _]| enclosed);
        Ok(enclosed.filter(|x| *x > 0.0).map(Self))
    }

    /// By how much the sheet with the faces `faces` misses the outline, as a part of its area: what its own
    /// border encloses more or less, and what lies folded over inside that. The two are added, not taken off
    /// each other: a sheet with a dent and a fold of one size has the outline's area. `None` for a sheet that
    /// is not flat.
    ///
    /// # Errors
    /// The evaluation's errors.
    pub fn missed(&self, faces: &[Surface], parts: &[usize]) -> Result<Option<f64>> {
        let sheet = enclosed_and_covered(faces, parts)?;
        Ok(sheet
            .map(|[enclosed, covered]| ((enclosed - self.0).abs() + (covered - enclosed)) / self.0))
    }
}

/// What the border of a flat sheet encloses and the area of its faces ([`FlatOutline::of`]).
fn enclosed_and_covered(faces: &[Surface], parts: &[usize]) -> Result<Option<[f64; 2]>> {
    if !flat(faces) || parts.len() != faces.len() {
        return Ok(None);
    }
    let mut covered = 0.0;
    let mut each = std::collections::BTreeMap::new();
    for (f, part) in faces.iter().zip(parts) {
        let (vector, area) = extent(f)?;
        *each.entry(part).or_insert(Vec3::ZERO) += vector;
        covered += area;
    }
    Ok(Some([each.values().map(|a| a.length()).sum(), covered]))
}

/// Whether the points of the faces' nets lie in one plane: the one through the first, the farthest from it
/// and the farthest from the line of those two.
#[must_use]
pub fn flat(faces: &[Surface]) -> bool {
    let all: Vec<Vec3> = points(faces).collect();
    let Some(&at) = all.first() else {
        return false;
    };
    let farthest = |from: &dyn Fn(Vec3) -> Vec3| {
        all.iter()
            .map(|&p| from(p - at))
            .max_by(|a, b| a.length().total_cmp(&b.length()))
            .unwrap_or(Vec3::ZERO)
    };
    let along = farthest(&|d| d);
    let size = along.length();
    let n = farthest(&|d| along.cross(d));
    if !(size > 0.0 && n.length() > 0.0) {
        return false;
    }
    let n = n / n.length();
    all.iter().all(|&p| (p - at).dot(n).abs() <= FLAT * size)
}

/// Whether the kernel's check of a body refuses one of `faces`: its net doubles back on itself
/// ([`grid_has_non_monotonic_points_to_rounding`]), or two of its sides run on into each other at a corner.
///
/// # Errors
/// The check's; the evaluation's.
pub fn refused_by_the_check(faces: &[Surface]) -> Result<bool> {
    let kernel = Kernel::default();
    for f in faces {
        let net = f.cpts();
        let row = net.first().map_or(0, Vec::len);
        let points: Vec<Vec3> = net.into_iter().flatten().map(CPoint::to_euclid).collect();
        if grid_has_non_monotonic_points_to_rounding(&points, row, false, false)?
            || has_a_flat_corner(&kernel, f)?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the two sides of `face` at one of its corners lie in one line to the kernel's angle tolerance
/// ([`Surface::flat_corners`] with [`ANG_TOL_RAD`], for a surface no B-rep holds yet). A side no longer
/// there than the kernel's tolerance has no direction, and leaves no corner.
fn has_a_flat_corner(k: &Kernel, face: &Surface) -> Result<bool> {
    let r = face.parameter_bounds();
    for (u, su) in [(r.ul, Side::Left), (r.ur, Side::Right)] {
        for (v, sv) in [(r.vb, Side::Left), (r.vt, Side::Right)] {
            let d = face.derivs(u, v, su, sv, true, 1, 1)?;
            let get = |k: usize, l: usize| d.get(k).and_then(|row| row.get(l)).copied();
            let Some((du, dv)) = get(1, 0).zip(get(0, 1)) else {
                continue;
            };
            if !is_degenerate_vec3(k, du, None)
                && !is_degenerate_vec3(k, dv, None)
                && det::atan2(du.cross(dv).length(), du.dot(dv).abs()) < ANG_TOL_RAD
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The normal of `face` at a place, read from the sides `side`; `None` where it has none.
fn normal_at(face: &Surface, [u, v]: [f64; 2], [su, sv]: [Side; 2]) -> Result<Option<Vec3>> {
    let d = face.derivs(u, v, su, sv, true, 1, 1)?;
    let get = |k: usize, l: usize| d.get(k).and_then(|row| row.get(l)).copied();
    Ok(get(1, 0)
        .zip(get(0, 1))
        .and_then(|(du, dv)| natural_normal(du, dv)))
}

/// The angle between two normals, 0 where one is missing.
fn angle(a: Option<Vec3>, b: Option<Vec3>) -> f64 {
    a.zip(b)
        .map_or(0.0, |(a, b)| det::atan2(a.cross(b).length(), a.dot(b)))
}

/// The stations a crease is read at in each knot span along it.
const CREASE_STATIONS: usize = 4;

/// The largest angle between the normals of `before` and `after` along a line they share: `at` in the one
/// parameter (`u` with `across_u`), where `before` ends and `after` starts, over `along` in the other. Both
/// have the same parameters. Read at stations of each knot span of either.
///
/// # Errors
/// The evaluation's errors.
pub fn crease_between(
    [before, after]: [&Surface; 2],
    across_u: bool,
    at: f64,
    along: [f64; 2],
) -> Result<f64> {
    let [lo, hi] = along;
    let knots = |f: &Surface| -> Vec<f64> {
        let knots = if across_u { f.v_knots() } else { f.u_knots() };
        let inside = knots.iter().copied().filter(|&x| lo < x && x < hi);
        inside.collect()
    };
    let mut lines = vec![lo, hi];
    lines.extend(knots(before));
    lines.extend(knots(after));
    lines.sort_by(f64::total_cmp);
    lines.dedup();
    let mut most = 0.0_f64;
    for w in lines.windows(2) {
        let &[a, b] = w else { continue };
        for k in 0..=CREASE_STATIONS {
            let end = k == CREASE_STATIONS;
            let x = if end {
                b
            } else {
                a + (b - a) * (k as f64 / CREASE_STATIONS as f64)
            };
            let along = if end { Side::Right } else { Side::Left };
            let read = |f: &Surface, across: Side| {
                if across_u {
                    normal_at(f, [at, x], [across, along])
                } else {
                    normal_at(f, [x, at], [along, across])
                }
            };
            most = most.max(angle(read(before, Side::Right)?, read(after, Side::Left)?));
        }
    }
    Ok(most)
}

/// The largest angle between the normals on the two sides of a line inside `face` where its slope may jump:
/// a knot as often there as its degree ([`crease_between`]).
///
/// # Errors
/// The evaluation's errors.
pub fn crease_inside(face: &Surface) -> Result<f64> {
    let r = face.parameter_bounds();
    let (p, q) = face.degrees();
    let mut most = 0.0_f64;
    for (across_u, knots, degree, [lo, hi], along) in [
        (true, face.u_knots(), p, [r.ul, r.ur], [r.vb, r.vt]),
        (false, face.v_knots(), q, [r.vb, r.vt], [r.ul, r.ur]),
    ] {
        let mut inside: Vec<f64> = knots
            .iter()
            .copied()
            .filter(|&x| lo < x && x < hi)
            .collect();
        inside.dedup();
        for x in inside {
            if knots.iter().filter(|&&k| k == x).count() >= degree {
                most = most.max(crease_between([face, face], across_u, x, along)?);
            }
        }
    }
    Ok(most)
}

/// How far a flat sheet may miss its outline, as a part of its area, for the sheet to be kept as it is.
const OUTLINE_HELD: f64 = 1e-3;
/// How far a sheet's normals may differ on the two sides of a line of it, in radians (0.3°), for the sheet
/// to be kept as it is: a crease too small to see, and one a wall builds over.
const CREASE_HELD: f64 = 5e-3;
/// How far a flat sheet that passes the kernel's check may miss its outline, as a part of its area, and still be
/// taken before a nearer one that fails it.
const OUTLINE_NEAR: f64 = 5e-3;

/// What is wrong with a sheet by itself, read at stations.
#[derive(Clone, Copy, Debug)]
pub struct Faults {
    /// Whether it is folded: the kernel's check refuses it ([`refused_by_the_check`]), or it turns over ([`turned_over`]).
    pub folded: bool,
    /// Whether it is the check that refuses it: no body it is stitched into is valid.
    pub refused: bool,
    /// By how much a flat sheet misses its outline, as a part of its area ([`FlatOutline::missed`]).
    pub missed: Option<f64>,
    /// The largest angle between the normals on the two sides of a line of it, where it leaves its plane.
    pub crease: f64,
}

impl Faults {
    /// Whether nothing is wrong that anyone would see or that a later feature would.
    #[must_use]
    pub fn none(&self) -> bool {
        !self.folded && self.missed.is_none_or(|x| x <= OUTLINE_HELD) && self.crease <= CREASE_HELD
    }

    /// Whether this sheet is clearly better than `other`: it misses the outline by at most half as much, or has
    /// at most half the crease, and has no fold where the other has none, nor is refused where the other is not. A flat sheet with no fold may miss a
    /// little more than one with a fold.
    #[must_use]
    pub fn fewer_than(&self, other: &Self) -> bool {
        if (self.folded && !other.folded) || (self.refused && !other.refused) {
            return false;
        }
        let unfolds = other.folded && !self.folded;
        match (self.missed, other.missed) {
            (Some(x), Some(y)) => x <= 0.5 * y || (unfolds && x <= OUTLINE_NEAR),
            _ => unfolds || (!self.folded && self.crease <= 0.5 * other.crease),
        }
    }
}

/// The points of the faces' nets.
fn points(faces: &[Surface]) -> impl Iterator<Item = Vec3> + '_ {
    faces
        .iter()
        .flat_map(|f| f.cpts().into_iter().flatten().map(CPoint::to_euclid))
}

/// Where `face` turns over inside `rect` (in the face's own parameters): the first of
/// `stations[0] × stations[1]` evenly spaced places of that part, its edges included, whose normal
/// points against the one a station before it (`n · n' < 0`), along either parameter. `None` where
/// no two do. A sign, with no size in it. A place with no normal (a fold's own line, a pole) is
/// passed over, its neighbours compared with each other. A fold that turns over and back between two
/// stations is not seen.
///
/// # Errors
/// `InvalidInput` for fewer than two stations either way; the evaluation's errors.
pub fn turned_over(
    face: &Surface,
    rect: [[f64; 2]; 2],
    stations: [usize; 2],
) -> Result<Option<Vec3>> {
    const OP_OVER: &str = "query::sheet_bend::turned_over";
    let [nu, nv] = stations;
    if nu < 2 || nv < 2 {
        return Err(invalid(OP_OVER, "fewer than two stations"));
    }
    let r = face.parameter_bounds();
    let [[a0, a1], [b0, b1]] = rect;
    let (u0, u1, v0, v1) = (r.ul.max(a0), r.ur.min(a1), r.vb.max(b0), r.vt.min(b1));
    if !(u0 < u1 && v0 < v1) {
        return Ok(None);
    }
    let at = |lo: f64, hi: f64, i: usize, n: usize| {
        if i + 1 == n {
            (hi, Side::Right)
        } else {
            (lo + (hi - lo) * (i as f64 / (n - 1) as f64), Side::Left)
        }
    };
    // the last normal met on each line across, and on the line walked
    let mut below: Vec<Option<Vec3>> = vec![None; nv];
    for i in 0..nu {
        let (u, su) = at(u0, u1, i, nu);
        let mut before: Option<Vec3> = None;
        for (j, last) in below.iter_mut().enumerate() {
            let (v, sv) = at(v0, v1, j, nv);
            let d = face.derivs(u, v, su, sv, true, 1, 1)?;
            let get = |k: usize, l: usize| d.get(k).and_then(|row| row.get(l)).copied();
            let (Some(p), Some(du), Some(dv)) = (get(0, 0), get(1, 0), get(0, 1)) else {
                return Err(invalid(OP_OVER, "a surface with no derivatives"));
            };
            let Some(n) = natural_normal(du, dv) else {
                continue;
            };
            if [before, *last].iter().flatten().any(|m| m.dot(n) < 0.0) {
                return Ok(Some(p));
            }
            before = Some(n);
            *last = Some(n);
        }
    }
    Ok(None)
}

/// How many steps [`net_folds`] takes over each span of a net: for a section blend's, along the run,
/// where one span is all between two sections, and along the sections, where one is all between two
/// stations.
const FOLD_STEPS: [usize; 2] = [32, 8];

/// Whether a surface's net, a section blend's ([`crate::sweep::section_blend::section_blend`]), runs
/// over itself: its normals at two neighbouring points of a grid point against each other
/// ([`turned_over`]), [`FOLD_STEPS`] of them to each of its spans, or the check of a body refuses it
/// for a net that doubles back ([`refused_by_the_check`]), so nothing could be made of it. A blend
/// left almost across its support face does where the leaving directions of neighbouring stations
/// cross. Between two stations the net is one polynomial, so a grid in step with them finds a fold
/// as narrow as one station's.
///
/// # Errors
/// `InvalidInput` for a surface without a net; those of the evaluation.
pub fn net_folds(net: &BSplineSurface) -> Result<bool> {
    let (net, whole, stations) = fold_grid(net)?;
    Ok(turned_over(net, whole, stations)?.is_some()
        || refused_by_the_check(std::slice::from_ref(net))?)
}

/// The least radius a surface's net bends to ([`least_radius`]), at the places [`net_folds`] looks
/// at; `None` for a flat one.
///
/// # Errors
/// `InvalidInput` for a surface without a net; those of the evaluation.
pub fn net_least_radius(net: &BSplineSurface) -> Result<Option<f64>> {
    let (net, whole, stations) = fold_grid(net)?;
    least_radius(net, whole, stations)
}

/// A net with all of its parameters and the grid of [`FOLD_STEPS`] on it.
#[allow(clippy::type_complexity)]
fn fold_grid(net: &BSplineSurface) -> Result<(&Surface, [[f64; 2]; 2], [usize; 2])> {
    let net = net
        .gw_nurb()
        .ok_or_else(|| invalid("query::sheet_bend::fold_grid", "a blend without a net"))?;
    let steps = |knots: &[f64], per: usize| {
        let spans = knots
            .windows(2)
            .filter(|w| matches!(w, [a, b] if a < b))
            .count();
        spans.max(1) * per + 1
    };
    let stations = [
        steps(net.u_knots(), FOLD_STEPS[0]),
        steps(net.v_knots(), FOLD_STEPS[1]),
    ];
    let r = net.parameter_bounds();
    Ok((net, [[r.ul, r.ur], [r.vb, r.vt]], stations))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::disallowed_methods)]

    use super::*;

    const BEZ1: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

    /// A roof of two flat sides 0.3 rad out of one plane, as two faces and as one face with a knot on its
    /// ridge: the crease is that angle, read across either parameter. A face without such a knot has none.
    #[test]
    fn a_crease_is_the_angle_between_the_two_sides_of_a_line() {
        let (sin, cos) = det::sin_cos(0.3);
        let at = |t: f64, y: f64| {
            let (x, z) = if t > 1.0 {
                (1.0 + (t - 1.0) * cos, (t - 1.0) * sin)
            } else {
                (t, 0.0)
            };
            CPoint::from_point(Vec3::new(x, y, z))
        };
        let net = |places: &[f64], knots: &[f64]| {
            let points: Vec<Vec<CPoint>> = (places.iter())
                .map(|&t| vec![at(t, 0.0), at(t, 2.0)])
                .collect();
            Surface::new(points, 1, 1, knots.to_vec(), vec![0.0, 0.0, 2.0, 2.0]).unwrap()
        };
        let sides = [
            net(&[0.0, 1.0], &[0.0, 0.0, 1.0, 1.0]),
            net(&[1.0, 2.0], &[1.0, 1.0, 2.0, 2.0]),
        ];
        let one = net(&[0.0, 1.0, 2.0], &[0.0, 0.0, 1.0, 2.0, 2.0]);
        let crease = crease_between([&sides[0], &sides[1]], true, 1.0, [0.5, 1.5]).unwrap();
        assert!((crease - 0.3).abs() < 1e-12, "{crease}");
        let crease = crease_inside(&one).unwrap();
        assert!((crease - 0.3).abs() < 1e-12, "{crease}");
        assert_eq!(crease_inside(&sides[0]).unwrap(), 0.0);
    }

    /// A face whose two sides at a corner are turned away from each other until they lie 0.4 degrees off one line
    /// is refused by the kernel's check, at 1 degree it is not.
    #[test]
    fn two_sides_in_one_line_are_a_flat_corner() {
        for (degrees, refused) in [(0.4_f64, true), (1.0, false), (90.0, false)] {
            let (sin, cos) = det::sin_cos(degrees.to_radians());
            let at = |x: f64, y: f64| CPoint::from_point(Vec3::new(x, y, 0.0));
            let points = vec![
                vec![at(0.0, 0.0), at(-cos, sin)],
                vec![at(1.0, 0.0), at(0.5, 2.0)],
            ];
            let ends = vec![0.0, 0.0, 1.0, 1.0];
            let face = Surface::new(points, 1, 1, ends.clone(), ends).unwrap();
            assert_eq!(refused_by_the_check(&[face]).unwrap(), refused, "{degrees}");
        }
    }

    /// Which of two sheets is the better one: no fold comes first, then the one that misses the outline by at
    /// most half as much, then the one with at most half the crease.
    #[test]
    fn a_sheet_is_better_only_where_it_is_clearly_so() {
        let flat = |folded, missed| Faults {
            folded,
            refused: false,
            missed: Some(missed),
            crease: 0.0,
        };
        let bent = |folded, crease| Faults {
            folded,
            refused: false,
            missed: None,
            crease,
        };
        assert!(flat(false, 9e-4).none() && bent(false, 4e-3).none());
        assert!(!flat(true, 0.0).none() && !flat(false, 2e-3).none() && !bent(false, 6e-3).none());
        for (new, old, better) in [
            (flat(false, 1.4e-3), flat(false, 3e-3), true),
            (flat(false, 1.6e-3), flat(false, 3e-3), false),
            (flat(true, 0.0), flat(false, 3e-2), false),
            (flat(false, 8e-4), flat(false, 1.7e-3), true),
            (flat(false, 9e-4), flat(false, 1.1e-3), false),
            (flat(true, 1e-2), flat(true, 3e-2), true),
            (bent(true, 0.0), bent(true, 1e-2), false),
            (flat(false, 4e-3), flat(true, 0.0), true),
            (flat(false, 2e-2), flat(true, 0.0), false),
            (bent(false, 4e-3), bent(false, 6e-3), false),
            (bent(false, 4e-3), bent(false, 1e-2), true),
            (bent(false, 6e-3), bent(false, 1e-2), false),
            (bent(false, 1e-2), bent(true, 0.0), true),
            (bent(true, 0.0), bent(false, 1e-2), false),
        ] {
            assert_eq!(new.fewer_than(&old), better, "{new:?} after {old:?}");
        }
        // both are folded, but only the new one is refused by the kernel's check
        let refused = Faults {
            refused: true,
            ..flat(true, 1e-2)
        };
        assert!(!refused.fewer_than(&flat(true, 3e-2)));
    }

    /// The sheet `x(u) = 9u - 24u² + 16u³` by `y`, 1 by 1 between its ends: its border encloses 1, but it runs out
    /// to `x(1/4) = 1`, back to `x(3/4) = 0` and on to 1, over the square three times. Its Bernstein points
    /// are 0, 3, -2, 1.
    #[test]
    fn a_fold_adds_to_the_area_but_not_to_what_the_border_encloses() {
        for k in [1.0, 100.0] {
            let net = [0.0, 3.0, -2.0, 1.0]
                .map(|x| [0.0, 1.0].map(|y| CPoint::from_point(Vec3::new(x * k, y * k, 0.0))));
            let net = net.iter().map(|row| row.to_vec()).collect();
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            let s = Surface::new(net, 3, 1, knots, BEZ1.to_vec()).unwrap();
            let (enclosed, area) = extent(&s).unwrap();
            assert!((enclosed - Vec3::Z * (k * k)).length() < 1e-12 * k * k);
            // the rule takes the two turns inside the one span as smooth: 2.883 of 3
            assert!((area - 3.0 * k * k).abs() < 0.15 * k * k, "{area}");
            // it misses the square by what is folded over, and a bent sheet has no outline
            let corner = |z: f64| {
                let net = [0.0, 1.0].map(|x| {
                    [0.0, 1.0]
                        .map(|y| CPoint::from_point(Vec3::new(x * k, y * k, x * y * z)))
                        .to_vec()
                });
                Surface::new(net.to_vec(), 1, 1, BEZ1.to_vec(), BEZ1.to_vec()).unwrap()
            };
            let of = |faces: &[Surface], parts: &[usize]| FlatOutline::of(faces, parts).unwrap();
            let square = of(&[corner(0.0)], &[0]).unwrap();
            let missed = |faces: &[Surface], parts: &[usize]| square.missed(faces, parts).unwrap();
            assert!(missed(&[corner(0.0)], &[0]).unwrap() < 1e-12);
            let fold = missed(std::slice::from_ref(&s), &[0]).unwrap();
            assert!((fold - 2.0).abs() < 0.15, "{fold}");
            assert!(missed(&[corner(0.1 * k)], &[0]).is_none());
            assert!(of(&[corner(0.1 * k)], &[0]).is_none());
            // a face from `a` to `b` along x, turned against the square where `b < a`
            let beside = |a: f64, b: f64| {
                let net = [a, b].map(|x| {
                    [0.0, 1.0]
                        .map(|y| CPoint::from_point(Vec3::new(x * k, y * k, 0.0)))
                        .to_vec()
                });
                Surface::new(net.to_vec(), 1, 1, BEZ1.to_vec(), BEZ1.to_vec()).unwrap()
            };
            // two parts turned against each other enclose 2, not 0
            let pair = [corner(0.0), beside(2.0, 1.0)];
            let both = of(&pair, &[0, 1]).unwrap();
            assert!(both.missed(&pair, &[0, 1]).unwrap().unwrap() < 1e-12);
            assert!((both.missed(&pair[..1], &[0]).unwrap().unwrap() - 0.5).abs() < 1e-12);
            // in one part a strip that an edge crosses, laid the wrong way round, is taken off: 1 - 1/4
            let crossed = [corner(0.0), beside(1.0, 0.75)];
            let three_quarters = of(&crossed, &[0, 0]).unwrap();
            let exact = three_quarters.missed(&[beside(0.0, 0.75)], &[0]);
            assert!(exact.unwrap().unwrap() < 1e-12);
            // that sheet covers 5/4: it misses the square by the dent of 1/4 and by the 1/2 that lies double
            assert!((missed(&crossed, &[0, 0]).unwrap() - 0.75).abs() < 1e-12);
        }
    }

    /// A flat sheet whose parameter runs out along x, back over itself and on again (the cubic with control
    /// points at x = 0, 3, -2, 1), swept along y: its normal is turned over where it runs back, at any
    /// size. The same with its points in order is not.
    #[test]
    fn a_sheet_that_runs_back_over_itself_is_turned_over() {
        for k in [1.0, 100.0] {
            for (xs, over) in [([0.0, 3.0, -2.0, 1.0], true), ([0.0, 0.2, 0.7, 1.0], false)] {
                let net = xs
                    .iter()
                    .map(|x| {
                        [0.0, 1.0]
                            .map(|y| CPoint::from_point(Vec3::new(x * k, y * k, 0.0)))
                            .to_vec()
                    })
                    .collect();
                let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
                let s = Surface::new(net, 3, 1, knots, BEZ1.to_vec()).unwrap();
                let found = turned_over(&s, [[0.0, 1.0], [0.0, 1.0]], [17, 3]).unwrap();
                assert_eq!(found.is_some(), over, "size {k}, {xs:?}: {found:?}");
            }
        }
    }

    /// A strip of two quadratic spans across, tangent at the knot u = 1/2: control heights 0, 0, 0, 1, so
    /// the first span is flat (its three control points are) and the second is not, its second
    /// derivative at the knot included. Read over the flat span alone the strip has no bend, its last
    /// stations on the knot read from the span that ends there; over the curved one it has.
    #[test]
    fn a_part_that_ends_on_a_knot_is_read_from_inside_it() {
        let net = [[0.0, 0.0], [0.25, 0.0], [0.75, 0.0], [1.0, 1.0]]
            .iter()
            .map(|&[x, z]| {
                [0.0, 1.0]
                    .map(|y| CPoint::from_point(Vec3::new(x, y, z)))
                    .to_vec()
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
        let s = Surface::new(net, 2, 1, knots, BEZ1.to_vec()).unwrap();
        let over = |u: [f64; 2]| least_radius(&s, [u, [0.0, 1.0]], [5, 3]).unwrap();
        assert_eq!(over([0.0, 0.5]), None, "the flat span");
        assert!(over([0.5, 1.0]).is_some_and(|r| r > 0.0), "the curved span");
    }
}
