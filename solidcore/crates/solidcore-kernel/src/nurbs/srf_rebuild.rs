//! A B-spline surface refitted to new degrees with spans of one length over its own domain, and
//! the boundary rows of its net that such a refit holds exactly.
//!
//! [`refit`] is the least-squares fit through the boundary rows of The NURBS Book §9.4.3, made
//! separable: the surface is sampled at even steps of each parameter (four samples per control
//! point each way, and one more), each column of samples is fitted along u ([`approx_knots`]),
//! then each row of the result along v. The fit is linear in the samples and reproduces
//! constants (its end points are interpolated and its basis sums to one), so a boundary row of
//! the fit depends only on that boundary's samples, and every control point of the fit is an
//! affine combination of samples: a boundary in a plane, or on a line, is refitted in that plane
//! or on that line. The fit is non-rational whatever the surface is: a rational surface is sampled
//! at its points (its homogeneous points over its weights), and the fit of those is a polynomial
//! net. How close the fit is, is not claimed here: a caller certifies it
//! ([`crate::nurbs::srf_deviation::certified_distance`], or
//! [`crate::nurbs::srf_deviation::certified_rational_distance`] for a rational surface), which
//! the fit's domain allows directly, since the fit is on the surface's own domain, its ends the
//! very same numbers.
//!
//! A side the surface closes to one point (a pole: its boundary row one point, or for a rational
//! surface one point projectively) is that point in the refit too, exactly: the row's first
//! Euclidean point.
//!
//! [`held_row`] answers whether a boundary row of the surface lies in the space of a refit
//! along that boundary, and gives it there: the boundary raised to the refit's degree and refined
//! to its knots, exactly ([`elevate_degree`], [`insert_knots`]), when its knots are a part of
//! the refit's. Whether they are is read from the knots alone, before anything is raised, and
//! only the boundary is raised, never the whole net. A refit that takes that row for its own
//! boundary leaves the boundary where it was. A rational surface's boundary row is a polynomial
//! curve with the very same numbers only where every weight along it is exactly 1 (its points are
//! then its Euclidean points): such a row is held as a non-rational one, any other is not.
//!
//! Deviations: none (no upstream counterpart).

use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO_PARAM};
use crate::nurbs::crv_basic::Boundary;
use crate::nurbs::crv_fit::p1::approx_knots;
use crate::nurbs::knots::{clamped_uniform, KnotVector, Side, MAX_DEGREE};
use crate::nurbs::math::{CPoint, NOW};
use crate::nurbs::nurbs_crv::is_clamped as clamped;
use crate::nurbs::srf_basic::{clamped_collapsed_side_cpoint, CollapseBound, Direction, Surface};
use crate::nurbs::srf_deviation::patch_points;
use crate::nurbs::srf_tool::p1::insert_knots;
use crate::nurbs::srf_tool::p2::elevate_degree;

const OP: &str = "nurbs::srf_rebuild";

/// The most control points a refit makes along one direction.
pub const MAX_COUNT: usize = 4096;

/// The most control points [`uniform_on`] places knots for: a refit's samples along one
/// direction at [`MAX_COUNT`] control points ([`refit_samples`], four a point and one more), the
/// most any caller here asks for.
pub const MAX_PLACED: usize = 4 * MAX_COUNT + 1;

/// The control points a refit of `degree` with `spans` spans makes along one direction,
/// `spans + degree`; `None` for a degree of 0 or past [`MAX_DEGREE`], no spans, or a count past
/// [`MAX_COUNT`].
#[must_use]
pub fn refit_count(degree: usize, spans: usize) -> Option<usize> {
    if degree == 0 || degree > MAX_DEGREE || spans == 0 {
        return None;
    }
    spans
        .checked_add(degree)
        .filter(|c| (2..=MAX_COUNT).contains(c))
}

/// The samples a refit of `count` control points takes along one direction: four per control
/// point and one more; `None` past `usize`.
#[must_use]
pub fn refit_samples(count: usize) -> Option<usize> {
    count.checked_mul(4)?.checked_add(1)
}

/// The samples [`refit`] takes for `degree` (u, v) with `spans` (u, v) spans, rows times
/// columns; `None` where [`refit_count`] refuses either way, or past `usize`.
#[must_use]
pub fn refit_budget(degree: [usize; 2], spans: [usize; 2]) -> Option<usize> {
    let [du, dv] = degree;
    let [su, sv] = spans;
    let rows = refit_samples(refit_count(du, su)?)?;
    let columns = refit_samples(refit_count(dv, sv)?)?;
    rows.checked_mul(columns)
}

/// The clamped knot vector of `count` control points of `degree`, its spans of one length, on
/// `[a, b]`: the ends exactly `a` and `b`, each inner knot `a + (b - a) t` of the unit vector's
/// `t` ([`clamped_uniform`]).
///
/// # Errors
/// `InvalidInput` for a count past [`MAX_PLACED`] (refused before anything is allocated), ends
/// not finite or not rising, the unit vector's refusals, and knots that do not rise once placed
/// where the unit vector's rise (a domain too narrow for the count: two inner knots, or an inner
/// knot and an end, one number).
pub fn uniform_on(count: usize, degree: usize, [a, b]: [f64; 2]) -> Result<Vec<f64>> {
    if count > MAX_PLACED {
        return Err(SolidError::invalid_input(
            OP,
            "more control points than a refit places",
        ));
    }
    if !(a.is_finite() && b.is_finite() && a < b) {
        return Err(SolidError::invalid_input(
            OP,
            "a domain not finite or not rising",
        ));
    }
    let length = b - a;
    if !length.is_finite() {
        return Err(SolidError::invalid_input(
            OP,
            "a domain longer than the floating range",
        ));
    }
    let unit = clamped_uniform(count, degree)?;
    let placed: Vec<f64> = unit
        .iter()
        .map(|&t| {
            if t <= 0.0 {
                a
            } else if t >= 1.0 {
                b
            } else {
                a + length * t
            }
        })
        .collect();
    // each knot as far above the one before as the unit vector's is: equal where they repeat
    // (the clamped ends), strictly above where they rise
    let rises = unit
        .windows(2)
        .zip(placed.windows(2))
        .all(|pair| match pair {
            ([t, s], [x, y]) if t == s => x == y,
            ([_, _], [x, y]) => x < y,
            _ => false,
        });
    if !rises {
        return Err(SolidError::invalid_input(
            OP,
            "a domain too narrow for its knots",
        ));
    }
    Ok(placed)
}

/// The domain `[first, last]` of a clamped knot vector.
fn ends(knots: &[f64]) -> Result<[f64; 2]> {
    match (knots.first(), knots.last()) {
        (Some(&a), Some(&b)) => Ok([a, b]),
        _ => Err(SolidError::invalid_input(OP, "an empty knot vector")),
    }
}

/// The knots a refit of `s` to `degree` with `spans` spans is made on ([`refit`]): each way,
/// spans of one length over `s`'s own domain ([`uniform_on`]). `None` where [`refit_count`]
/// refuses either way.
///
/// # Errors
/// `InvalidInput` for knots not clamped; those of [`uniform_on`].
pub fn refit_knots(
    s: &Surface,
    degree: [usize; 2],
    spans: [usize; 2],
) -> Result<Option<[Vec<f64>; 2]>> {
    if !(clamped(s.u_knots(), s.p()) && clamped(s.v_knots(), s.q())) {
        return Err(SolidError::invalid_input(OP, "knots not clamped"));
    }
    let [du, dv] = degree;
    let [su, sv] = spans;
    let (Some(nu), Some(nv)) = (refit_count(du, su), refit_count(dv, sv)) else {
        return Ok(None);
    };
    Ok(Some([
        uniform_on(nu, du, ends(s.u_knots())?)?,
        uniform_on(nv, dv, ends(s.v_knots())?)?,
    ]))
}

/// The control points of the Bézier patches the certified bound of `s` against a surface of
/// `degree` on `knots` (u, v; on `s`'s domain) cuts each surface into ([`patch_points`]), from
/// the knots alone. A caller sizes a certificate by it before any fit, on the knots the fit will
/// have; `None` past `usize`.
#[must_use]
pub fn certificate_points(s: &Surface, degree: [usize; 2], knots: [&[f64]; 2]) -> Option<usize> {
    let [du, dv] = degree;
    let [uk, vk] = knots;
    patch_points(
        [s.u_knots(), uk],
        [s.v_knots(), vk],
        (s.p().max(du), s.q().max(dv)),
    )
}

/// The control points of the Bézier patches the certified bound of `s` against its refit to
/// `degree` with `spans` cuts each surface into ([`certificate_points`] on [`refit_knots`]),
/// before any fit: a caller bounds the certificate by it as it bounds the fit by
/// [`refit_budget`]. `None` where [`refit_count`] refuses, or past `usize`.
///
/// # Errors
/// Those of [`refit_knots`].
pub fn refit_certificate(
    s: &Surface,
    degree: [usize; 2],
    spans: [usize; 2],
) -> Result<Option<usize>> {
    Ok(refit_knots(s, degree, spans)?
        .and_then(|[uk, vk]| certificate_points(s, degree, [&uk, &vk])))
}

/// `s` refitted to `degree` (u, v) with `spans` (u, v) spans of one length each way over its own
/// domain ([`uniform_on`]): the least-squares fit through its boundary rows of its samples at
/// even steps of each parameter, four per control point each way and one more (module docs).
/// The result is on the very same domain as `s`, its knots' ends the same numbers. The work
/// polls `k`'s cancel token at each column and row it fits.
///
/// # Errors
/// `InvalidInput` for knots not clamped, a degree or span count [`refit_count`] refuses, more
/// samples than `max_samples` (rows times columns); `Cancelled` when `k` is cancelled; those of
/// the evaluation and the fits.
pub fn refit(
    k: &Kernel,
    s: &Surface,
    degree: [usize; 2],
    spans: [usize; 2],
    max_samples: usize,
) -> Result<Surface> {
    if !(clamped(s.u_knots(), s.p()) && clamped(s.v_knots(), s.q())) {
        return Err(SolidError::invalid_input(OP, "knots not clamped"));
    }
    let [du, dv] = degree;
    let [su, sv] = spans;
    let (Some(nu), Some(nv)) = (refit_count(du, su), refit_count(dv, sv)) else {
        return Err(SolidError::invalid_input(
            OP,
            "a degree or span count out of range",
        ));
    };
    let (Some(mu), Some(mv)) = (refit_samples(nu), refit_samples(nv)) else {
        return Err(SolidError::invalid_input(OP, "too many samples"));
    };
    if mu.checked_mul(mv).is_none_or(|n| n > max_samples) {
        return Err(SolidError::invalid_input(OP, "too many samples"));
    }
    let (u_domain, v_domain) = (ends(s.u_knots())?, ends(s.v_knots())?);
    // even steps: the distinct knots of a polyline of that many points
    let steps = |count: usize, domain: [f64; 2]| -> Result<Vec<f64>> {
        let knots = uniform_on(count, 1, domain)?;
        knots
            .get(1..=count)
            .map(<[f64]>::to_vec)
            .ok_or_else(|| SolidError::invalid_input(OP, "a sample count past its knots"))
    };
    let (pu, pv) = (steps(mu, u_domain)?, steps(mv, v_domain)?);
    let [uk, vk] = refit_knots(s, degree, spans)?
        .ok_or_else(|| SolidError::invalid_input(OP, "a degree or span count out of range"))?;
    // the samples, row a at u = pu[a], column b at v = pv[b]
    let mut grid: Vec<Vec<Vec3>> = Vec::new();
    for &a in &pu {
        k.check_cancelled(OP)?;
        grid.push(
            pv.iter()
                .map(|&b| s.eval(a, b, Side::Left, Side::Left))
                .collect::<Result<_>>()?,
        );
    }
    // along u, column by column: along_u[i][b] is the i-th u point of column b
    let knots_u = KnotVector::from_slice(&uk)?;
    let mut along_u: Vec<Vec<Vec3>> = (0..nu).map(|_| Vec::new()).collect();
    for b in 0..mv {
        k.check_cancelled(OP)?;
        let column: Vec<Vec3> = grid.iter().filter_map(|row| row.get(b).copied()).collect();
        let fit = approx_knots(&column, &pu, &knots_u, nu.saturating_sub(1), du)?;
        for (row, p) in along_u.iter_mut().zip(fit.cpts()) {
            row.push(Vec3::new(p.x, p.y, p.z));
        }
    }
    // then along v, row by row
    let knots_v = KnotVector::from_slice(&vk)?;
    let mut net: Vec<Vec<CPoint>> = Vec::new();
    for row in &along_u {
        k.check_cancelled(OP)?;
        let fit = approx_knots(row, &pv, &knots_v, nv.saturating_sub(1), dv)?;
        net.push(fit.cpts().to_vec());
    }
    let mut out = Surface::new(net, du, dv, uk, vk)?;
    // a side the surface closes to one point (a pole: its boundary row the very same numbers, or
    // projectively one point) stays one point: the fit of its constant samples is that point only
    // to rounding
    let [u_min, v_min, u_max, v_max] = exact_poles(s);
    let (n, m) = (out.n(), out.m());
    for (pole, at_u, index) in [
        (u_min, true, 0),
        (u_max, true, n),
        (v_min, false, 0),
        (v_max, false, m),
    ] {
        let Some(p) = pole else {
            continue;
        };
        let along = if at_u { m } else { n };
        for c in 0..=along {
            let (i, j) = if at_u { (index, c) } else { (c, index) };
            *out.cpt_mut(i, j)? = CPoint::from_point(p);
        }
    }
    // a cancel that came during the last fit stops the call, not only the next one
    k.check_cancelled(OP)?;
    Ok(out)
}

/// The point each clamped side of `s` closes to, in `[UMin, VMin, UMax, VMax]` order: where
/// every control point of the side's boundary row is the very same numbers, or for a rational
/// surface the very same point projectively ([`CollapseBound::ExactReal`]): its first Euclidean
/// point (the homogeneous point over its weight). Not within a tolerance: a distance's square
/// underflows to 0 for rows apart by less than about 1e-154, which are no pole.
fn exact_poles(s: &Surface) -> [Option<Vec3>; 4] {
    let (n, m) = (s.n(), s.m());
    let rational = s.is_rational();
    let side = |knots: &[f64],
                degree: usize,
                at_max: bool,
                count: usize,
                at: &dyn Fn(usize) -> Option<CPoint>| {
        clamped_collapsed_side_cpoint(
            knots,
            degree,
            at_max,
            None,
            count,
            at,
            rational,
            CollapseBound::ExactReal,
        )
        .map(|c| {
            if c.w == NOW {
                Vec3::new(c.x, c.y, c.z)
            } else {
                Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w)
            }
        })
    };
    let (rows, columns) = (m.saturating_add(1), n.saturating_add(1));
    [
        side(s.u_knots(), s.p(), false, rows, &|j: usize| {
            s.cpt(0, j).ok()
        }),
        side(s.v_knots(), s.q(), false, columns, &|i: usize| {
            s.cpt(i, 0).ok()
        }),
        side(s.u_knots(), s.p(), true, rows, &|j: usize| s.cpt(n, j).ok()),
        side(s.v_knots(), s.q(), true, columns, &|i: usize| {
            s.cpt(i, m).ok()
        }),
    ]
}

/// The direction a boundary row along `side` runs in: the u = const sides run along v.
fn along(side: Boundary) -> Direction {
    match side {
        Boundary::Left | Boundary::Right => Direction::V,
        Boundary::Bottom | Boundary::Top => Direction::U,
    }
}

/// Each distinct value of `knots` strictly inside its ends, with how often it is there.
fn inner(knots: &[f64]) -> Vec<(f64, usize)> {
    let (Some(&a), Some(&b)) = (knots.first(), knots.last()) else {
        return Vec::new();
    };
    let mut out: Vec<(f64, usize)> = Vec::new();
    for &k in knots.iter().filter(|&&k| k > a && k < b) {
        match out.last_mut() {
            Some((x, m)) if *x == k => *m = m.saturating_add(1),
            _ => out.push((k, 1)),
        }
    }
    out
}

/// The rounding allowed in placing a knot on the domain from `a` to `b`: eight units in the last
/// place of its largest end, or of its length where that is larger. A knot within it of another
/// is the same knot placed twice ([`held_row`] keeps a surface's own knot within it of a
/// target's), so one value stands for both.
fn placement_slack(a: f64, b: f64) -> f64 {
    8.0 * f64::EPSILON * a.abs().max(b.abs()).max(b - a)
}

/// A boundary row of a surface in a refit's space ([`held_row`]): its control points and the
/// knots they are on.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldRow {
    /// The control points, in the order of the other parameter.
    pub points: Vec<CPoint>,
    /// The knots along the row: the space's, with each of the surface's own knots at its own
    /// value (within eight units in the last place of the domain's largest end of the space's).
    pub knots: Vec<f64>,
}

/// The boundary row of `s` along `side` (its control points, in the order of the other
/// parameter) in the space of `degree` on `knots` (a clamped knot vector along that side, on the
/// same domain), when that space holds it: the row raised to `degree` and refined to `knots`
/// exactly. Whether the space holds it is decided from the knots alone (raising a degree by `t`
/// adds `t` to each interior knot's multiplicity) before anything is raised, and then only the
/// boundary row is raised and refined, as a one-span strip of the row and a copy of it: each row
/// of a net is raised and refined on its own, so the row is the very numbers raising `s` would
/// give it, at the cost of one row. A knot of `s` counts as one of `knots` within the rounding
/// of placing it ([`uniform_on`]: eight units in the last place of the domain's largest end);
/// its own value is kept, so the row is `s`'s boundary exactly on the knots returned with it,
/// which are `knots` with those values in place of the ones they matched. A caller installs the
/// row on those knots, never on `knots`. `None` when the space does not hold the row: a degree
/// of `s` above `degree`, a knot of `s` that `knots` lacks, or one more often in `s` once raised
/// than in `knots`; and for a rational `s`, a row with a weight other than exactly 1 (no
/// polynomial row is that curve with the very same numbers). A rational row of weights 1 comes
/// back non-rational, its points the very same numbers.
///
/// # Errors
/// `InvalidInput` for knots not clamped; those of the elevation and the refinement.
pub fn held_row(
    s: &Surface,
    side: Boundary,
    degree: usize,
    knots: &[f64],
) -> Result<Option<HeldRow>> {
    let dir = along(side);
    let own_degree = match dir {
        Direction::V => s.q(),
        _ => s.p(),
    };
    // clamped both ways: across the side too, or its first or last row is not its boundary
    if !(clamped(s.u_knots(), s.p()) && clamped(s.v_knots(), s.q()) && clamped(knots, degree)) {
        return Err(SolidError::invalid_input(OP, "knots not clamped"));
    }
    if own_degree > degree || !weights_one(s, side)? {
        return Ok(None);
    }
    let raise = degree - own_degree;
    let own_knots = match dir {
        Direction::V => s.v_knots(),
        _ => s.u_knots(),
    };
    // raising keeps the ends and adds `raise` to each interior knot's multiplicity, so the
    // raised knots are known before anything is raised
    let [a, b] = ends(knots)?;
    if ends(own_knots)? != [a, b] {
        return Ok(None);
    }
    let slack = placement_slack(a, b);
    let own: Vec<(f64, usize)> = inner(own_knots)
        .into_iter()
        .map(|(x, m)| (x, m.saturating_add(raise)))
        .collect();
    let target = inner(knots);
    // each own knot must be a target knot at least as often: an exact match first, then one
    // within the slack in knot order, each target knot taken by one own knot only
    let mut matched: Vec<Option<(f64, usize)>> = target.iter().map(|_| None).collect();
    let mut rounded: Vec<(f64, usize)> = Vec::new();
    for &(x, m) in &own {
        match target.iter().position(|&(y, _)| y == x) {
            Some(at) => {
                let (Some(&(_, wanted)), Some(slot)) = (target.get(at), matched.get_mut(at)) else {
                    return Ok(None);
                };
                if m > wanted {
                    return Ok(None);
                }
                *slot = Some((x, m));
            }
            None => rounded.push((x, m)),
        }
    }
    // the rounded own knots take target slots in order, decided over all of them at once
    // ([`rounded_slots`]): the first slot within the slack can break the order with a target knot
    // after it, and a later one can leave a slot before it to a knot that needs it
    let Some(taken) = rounded_slots(&target, &matched, &rounded, slack, a) else {
        return Ok(None);
    };
    for (at, (x, m)) in taken.into_iter().zip(rounded) {
        let Some(slot) = matched.get_mut(at) else {
            return Ok(None);
        };
        *slot = Some((x, m));
    }
    // the own values kept in place must still rise with the target's
    let placed: Vec<f64> = target
        .iter()
        .zip(&matched)
        .map(|(&(y, _), found)| found.map_or(y, |(x, _)| x))
        .collect();
    if placed.windows(2).any(|w| matches!(w, [p, q] if p >= q)) {
        return Ok(None);
    }
    // the knots to insert: what each target knot lacks, at the own value where there is one
    let mut insert: Vec<f64> = Vec::new();
    for (&(y, wanted), found) in target.iter().zip(&matched) {
        let (value, have) = found.unwrap_or((y, 0));
        insert.extend(std::iter::repeat_n(value, wanted.saturating_sub(have)));
    }
    // the space holds the row: raise and refine the row alone
    let strip = boundary_strip(s, side)?;
    let raised = if raise > 0 {
        elevate_degree(&strip, raise, dir)?
    } else {
        strip
    };
    let refined = if insert.is_empty() {
        raised
    } else {
        insert_knots(&raised, &insert, dir)?
    };
    let count = knots.len().saturating_sub(degree.saturating_add(1));
    let (row, refined_knots): (Vec<CPoint>, &[f64]) = match dir {
        Direction::V => (refined.row(0)?.to_vec(), refined.v_knots()),
        _ => (
            (0..=refined.n())
                .map(|i| refined.cpt(i, 0))
                .collect::<Result<_>>()?,
            refined.u_knots(),
        ),
    };
    if row.len() != count || refined_knots.len() != knots.len() {
        return Err(SolidError::invalid_input(
            OP,
            "a refined row of another length than its knots",
        ));
    }
    Ok(Some(HeldRow {
        points: row,
        knots: refined_knots.to_vec(),
    }))
}

/// The target slots the rounded own knots `own` take ([`held_row`]), one each, in order, so that
/// own knot `j` is within `slack` of its slot's value, the slot wants it at least as often as it
/// is there, the slot is not one an exact match holds already (`fixed`), and the knots placed
/// rise from `start`: an own knot in each slot it takes, the target's own value in every other.
/// `None` where no such slots exist.
///
/// A walk of the slots in order, each state the own knots placed so far and whether the slot
/// before took one (which says the value placed there), each step keeping the target's value
/// where it rises or placing the next own knot where it may go. Each state remembers the one
/// it came from, so the slots are read back from the end. An own knot is placed only within the
/// slack of a slot, so a state whose next own knot no later slot comes within the slack of is
/// dropped, and the states alive at a slot are the few own knots near it.
fn rounded_slots(
    target: &[(f64, usize)],
    fixed: &[Option<(f64, usize)>],
    own: &[(f64, usize)],
    slack: f64,
    start: f64,
) -> Option<Vec<usize>> {
    use std::collections::BTreeMap;
    // each state reached at a slot: (own knots placed, whether this slot took one), with the
    // state it came from
    let mut steps: Vec<BTreeMap<(usize, bool), (usize, bool)>> = Vec::new();
    let mut alive: Vec<(usize, bool)> = vec![(0, false)];
    for (i, &(y, wanted)) in target.iter().enumerate() {
        let free = fixed.get(i).is_some_and(Option::is_none);
        let mut next: BTreeMap<(usize, bool), (usize, bool)> = BTreeMap::new();
        for &(j, took) in &alive {
            // the value placed in the slot before: the last own knot placed, the target's, or
            // the domain's start
            let before = if took {
                own.get(j.checked_sub(1)?)?.0
            } else {
                match i.checked_sub(1) {
                    Some(k) => target.get(k)?.0,
                    None => start,
                }
            };
            if y > before {
                next.entry((j, false)).or_insert((j, took));
            }
            let fits = |&(x, m): &(f64, usize)| {
                free && (x - y).abs() <= slack && m <= wanted && x > before
            };
            if own.get(j).is_some_and(fits) {
                next.entry((j.saturating_add(1), true)).or_insert((j, took));
            }
        }
        // an own knot below every later slot's reach is lost
        if let Some(&(later, _)) = target.get(i.saturating_add(1)) {
            next.retain(|&(j, _), _| own.get(j).is_none_or(|&(x, _)| later - x <= slack));
        }
        if next.is_empty() {
            return None;
        }
        alive = next.keys().copied().collect();
        steps.push(next);
    }
    let mut at = alive.into_iter().find(|&(j, _)| j == own.len())?;
    let mut slots = vec![0_usize; own.len()];
    for (i, step) in steps.iter().enumerate().rev() {
        let &before = step.get(&at)?;
        if at.1 {
            *slots.get_mut(at.0.checked_sub(1)?)? = i;
        }
        at = before;
    }
    Some(slots)
}

/// The boundary row of `s` along `side` as a surface of its own: the row and a copy of it, one
/// straight span across on `s`'s own domain that way, the row's degree and knots along it as
/// `s`'s. Its first row (u = const sides) or first column (v = const sides) is the boundary, and
/// raising or refining it along the boundary does to that row exactly what doing so to `s` does
/// to `s`'s boundary row, since each row of a net is raised and refined on its own.
fn boundary_strip(s: &Surface, side: Boundary) -> Result<Surface> {
    let across = |k: &[f64]| ends(k).map(|[a, b]| vec![a, a, b, b]);
    match side {
        Boundary::Left | Boundary::Right => {
            let i = if side == Boundary::Left { 0 } else { s.n() };
            let row: Vec<CPoint> = s.row(i)?.iter().map(polynomial).collect();
            Surface::new(
                vec![row.clone(), row],
                1,
                s.q(),
                across(s.u_knots())?,
                s.v_knots().to_vec(),
            )
        }
        Boundary::Bottom | Boundary::Top => {
            let j = if side == Boundary::Bottom { 0 } else { s.m() };
            let net = (0..=s.n())
                .map(|i| s.cpt(i, j).map(|c| vec![polynomial(&c), polynomial(&c)]))
                .collect::<Result<Vec<_>>>()?;
            Surface::new(net, s.p(), 1, s.u_knots().to_vec(), across(s.v_knots())?)
        }
    }
}

/// `c` as a non-rational point: itself where it is one, and its homogeneous coordinates (the very
/// same numbers as its Euclidean ones) where its weight is exactly 1. Only rows
/// [`weights_one`] passes are read through it.
fn polynomial(c: &CPoint) -> CPoint {
    if c.w == 1.0 {
        CPoint::new(c.x, c.y, c.z, NOW)
    } else {
        *c
    }
}

/// Whether every control point of `s`'s boundary row along `side` is non-rational or of weight
/// exactly 1, so the row is a polynomial curve with the very same numbers ([`held_row`]).
fn weights_one(s: &Surface, side: Boundary) -> Result<bool> {
    let one = |c: &CPoint| c.w == NOW || c.w == 1.0;
    match side {
        Boundary::Left => Ok(s.row(0)?.iter().all(one)),
        Boundary::Right => Ok(s.row(s.n())?.iter().all(one)),
        Boundary::Bottom => (0..=s.n()).try_fold(true, |all, i| Ok(all && one(&s.cpt(i, 0)?))),
        Boundary::Top => (0..=s.n()).try_fold(true, |all, i| Ok(all && one(&s.cpt(i, s.m())?))),
    }
}

/// `knots`, a knot vector, carried affinely onto the domain of `onto` (its first knot to its
/// last), the other way round for `reversed`: each knot at the same place along the domain,
/// measured from its end for `reversed`, the result rising. A row on `knots` and the same row
/// on the result (reversed for `reversed`) are one curve. Each end knot is `onto`'s end exactly,
/// and an interior knot is within rounding of its place. Where the domains are the same and
/// `reversed` is not set, it is `knots` itself, exactly. `None` where the new domain cannot hold
/// them: a knot not finite there, or rounding that merges two distinct knots (a span lost) or
/// splits a repeated one, so the knots would no longer describe the same spans.
///
/// # Errors
/// `InvalidInput` for knot vectors of different lengths, or a domain with no length.
pub fn knots_onto(knots: &[f64], onto: &[f64], reversed: bool) -> Result<Option<Vec<f64>>> {
    if knots.len() != onto.len() {
        return Err(SolidError::invalid_input(
            OP,
            "knot vectors of different lengths",
        ));
    }
    let [first, last] = ends(knots)?;
    let [a, b] = ends(onto)?;
    if !(last > first && b > a) {
        return Err(SolidError::invalid_input(OP, "a domain with no length"));
    }
    if !reversed && first == a && last == b {
        return Ok(Some(knots.to_vec()));
    }
    let (span, to) = (last - first, b - a);
    let place = |k: f64| {
        if k == first {
            if reversed {
                b
            } else {
                a
            }
        } else if k == last {
            if reversed {
                a
            } else {
                b
            }
        } else if reversed {
            a + to * ((last - k) / span)
        } else {
            a + to * ((k - first) / span)
        }
    };
    // the source in the order the result reads it, and the result
    let source: Vec<f64> = if reversed {
        knots.iter().rev().map(|&k| -k).collect()
    } else {
        knots.to_vec()
    };
    let out: Vec<f64> = if reversed {
        knots.iter().rev().map(|&k| place(k)).collect()
    } else {
        knots.iter().map(|&k| place(k)).collect()
    };
    // every step kept: a rise stays a rise, a repeat stays a repeat
    let kept = out.iter().all(|k| k.is_finite())
        && source
            .windows(2)
            .zip(out.windows(2))
            .all(|(s, o)| matches!((s, o), ([s0, s1], [o0, o1]) if (s0 < s1) == (o0 < o1) && (s0 == s1) == (o0 == o1)));
    Ok(kept.then_some(out))
}

/// Whether knot vectors `a` and `b` are one up to an affine map (`b` reversed for `reversed`):
/// each knot's place along its domain is the same on both to the kernel's zero for parameters
/// ([`EFF_ZERO_PARAM`]), as the seam check asks of two rows that are one curve.
///
/// `false` where `b` cannot be carried onto `a`'s domain ([`knots_onto`]).
///
/// # Errors
/// Those of [`knots_onto`].
pub fn knots_match(a: &[f64], b: &[f64], reversed: bool) -> Result<bool> {
    let [first, last] = ends(a)?;
    let span = last - first;
    let Some(mapped) = knots_onto(b, a, reversed)? else {
        return Ok(false);
    };
    Ok(a.iter()
        .zip(&mapped)
        .all(|(&x, &y)| (x - y).abs() <= EFF_ZERO_PARAM * span))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::math::NOW;
    use crate::nurbs::srf_deviation::certified_distance;

    /// A bicubic Bézier patch on `[0, 2] x [1, 4]`, bent both ways.
    fn bent() -> Surface {
        let net: Vec<Vec<CPoint>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let (x, y) = (f64::from(i), f64::from(j));
                        CPoint::new(
                            x,
                            y,
                            (x - 1.5) * (y - 1.5) * 0.25 + if i == 1 && j == 2 { 0.5 } else { 0.0 },
                            NOW,
                        )
                    })
                    .collect()
            })
            .collect();
        Surface::new(
            net,
            3,
            3,
            vec![0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0],
            vec![1.0, 1.0, 1.0, 1.0, 4.0, 4.0, 4.0, 4.0],
        )
        .unwrap()
    }

    #[test]
    fn counts_samples_and_knots_on_the_domain() {
        assert_eq!(refit_count(3, 4), Some(7));
        assert_eq!(
            refit_count(1, 1),
            Some(2),
            "a straight direction of one span is two points"
        );
        assert_eq!(refit_count(0, 4), None);
        assert_eq!(refit_count(MAX_DEGREE + 1, 1), None);
        assert_eq!(refit_count(3, 0), None);
        assert_eq!(refit_count(3, MAX_COUNT), None);
        assert_eq!(refit_samples(7), Some(29));
        assert_eq!(refit_samples(usize::MAX), None);
        let k = uniform_on(7, 3, [1.0, 5.0]).unwrap();
        assert_eq!(
            k,
            vec![1.0, 1.0, 1.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0, 5.0, 5.0]
        );
        assert!(uniform_on(7, 3, [1.0, 1.0]).is_err());
        assert!(uniform_on(7, 3, [f64::NAN, 1.0]).is_err());
        // solidcraft#32569's review: a count is bounded before any knot is allocated; the most a
        // refit samples along one direction still places
        assert_eq!(refit_samples(MAX_COUNT), Some(MAX_PLACED));
        assert_eq!(
            uniform_on(MAX_PLACED, 1, [0.0, 1.0]).map(|k| k.len()).ok(),
            Some(MAX_PLACED + 2)
        );
        assert!(uniform_on(MAX_PLACED + 1, 1, [0.0, 1.0]).is_err());
        assert!(uniform_on(usize::MAX, 1, [0.0, 1.0]).is_err());
        // solidcraft#32569's review: a domain one step wide places the inner knots on the end,
        // which repeat where the unit vector's rise
        let narrow = [1.0, 1.0_f64.next_up()];
        assert!(uniform_on(3, 1, narrow).is_err());
        assert!(
            uniform_on(2, 1, narrow).is_ok(),
            "no inner knot to collapse"
        );
    }

    /// solidcraft#32569's review: the certificate's size is counted from the knots before any
    /// fit: the union of the surface's breakpoints and the refit's, at the higher degrees.
    #[test]
    fn a_refit_s_certificate_is_counted_before_the_fit() {
        let s = bent();
        // u on [0, 2]: the refit's 0.5, 1, 1.5, four patches; v on [1, 4]: 2.5, two patches;
        // degrees 3 and 4
        assert_eq!(
            refit_certificate(&s, [2, 4], [4, 2]).unwrap(),
            Some(4 * 4 * 2 * 5)
        );
        assert_eq!(refit_certificate(&s, [3, 3], [0, 1]).unwrap(), None);
    }

    /// solidcraft#32569's review: the refit polls its kernel's cancel token.
    #[test]
    fn a_refit_under_a_cancelled_kernel_is_cancelled() {
        let mut k = Kernel::default();
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        assert!(matches!(
            refit(&k, &bent(), [3, 3], [1, 1], 1 << 20),
            Err(SolidError::Cancelled { .. })
        ));
    }

    /// A surface refitted into a space that holds it comes back itself, on its own domain: the
    /// certified bound is rounding.
    #[test]
    fn a_patch_refitted_into_its_own_space_is_itself_on_its_domain() {
        let s = bent();
        let r = refit(&Kernel::default(), &s, [3, 3], [1, 1], 1 << 20).unwrap();
        assert_eq!(
            (r.u_knots().first(), r.u_knots().last()),
            (Some(&0.0), Some(&2.0))
        );
        assert_eq!(
            (r.v_knots().first(), r.v_knots().last()),
            (Some(&1.0), Some(&4.0))
        );
        let bound = certified_distance(&s, &r).unwrap();
        assert!(bound < 1e-12, "{bound}");
        // a finer space holds it too
        let finer = refit(&Kernel::default(), &s, [3, 4], [3, 2], 1 << 20).unwrap();
        assert!(certified_distance(&s, &finer).unwrap() < 1e-12);
    }

    /// A bilinear refit of the bent patch keeps its corners (the fit interpolates them) and moves
    /// the rest; a sample budget it would pass is refused.
    #[test]
    fn a_coarser_refit_keeps_the_corners_and_minds_the_budget() {
        let s = bent();
        let r = refit(&Kernel::default(), &s, [1, 1], [1, 1], 1 << 20).unwrap();
        assert_eq!((r.n(), r.m()), (1, 1));
        for (i, j, ri, rj) in [(0, 0, 0, 0), (3, 0, 1, 0), (0, 3, 0, 1), (3, 3, 1, 1)] {
            let (p, q) = (s.cpt(i, j).unwrap(), r.cpt(ri, rj).unwrap());
            assert!(
                (p.x - q.x).abs() + (p.y - q.y).abs() + (p.z - q.z).abs() < 1e-12,
                "{p:?} {q:?}"
            );
        }
        assert!(
            certified_distance(&s, &r).unwrap() > 0.01,
            "the bend is not bilinear"
        );
        assert!(refit(&Kernel::default(), &s, [3, 3], [100, 100], 1000).is_err());
    }

    /// A pole (a side whose row is one point) stays one point, exactly, in a refit that moves the
    /// rest.
    #[test]
    fn a_pole_stays_one_point() {
        let mut s = bent();
        let apex = s.cpt(0, 0).unwrap();
        for j in 0..=s.m() {
            *s.cpt_mut(0, j).unwrap() = apex;
        }
        let r = refit(&Kernel::default(), &s, [2, 3], [3, 2], 1 << 20).unwrap();
        for j in 0..=r.m() {
            assert_eq!(r.cpt(0, j).unwrap(), apex, "point {j} of the pole row");
        }
        assert!(
            r.cpt(r.n(), 0).unwrap() != r.cpt(r.n(), r.m()).unwrap(),
            "the far side is no pole"
        );
    }

    /// solidcraft#32569's review: a side is a pole only where its row is the very same numbers.
    /// A row from the apex to a point 1e-170 off it (whose squared distance underflows to 0) is
    /// no pole: its far end is fitted, not overwritten with the apex.
    #[test]
    fn a_row_a_hair_apart_is_no_pole() {
        let mut s = bent();
        let apex = s.cpt(0, 0).unwrap();
        for j in 0..s.m() {
            *s.cpt_mut(0, j).unwrap() = apex;
        }
        let end = CPoint::new(apex.x, apex.y + 1e-170, apex.z, NOW);
        assert_ne!(end.y, apex.y);
        *s.cpt_mut(0, s.m()).unwrap() = end;
        assert_eq!(exact_poles(&s)[0], None);
        let r = refit(&Kernel::default(), &s, [2, 3], [3, 2], 1 << 20).unwrap();
        assert!(
            r.cpt(0, r.m()).unwrap().y > apex.y,
            "the far end of the row is its own: {:?}",
            r.cpt(0, r.m()).unwrap()
        );
    }

    /// solidcraft#32569's review: refit polls once more after the last fit, so a cancel that
    /// comes during it stops the call. Its polls: each sampled row, each column fitted along u,
    /// each row fitted along v, and that last one; a token cancelled from the last poll on is
    /// seen, one that never turns is not.
    #[test]
    fn a_refit_polls_after_its_last_fit() {
        let (degree, spans) = ([3, 3], [1, 1]);
        let count = refit_count(3, 1).unwrap();
        let samples = refit_samples(count).unwrap();
        let polls = (samples + samples + count) as u64 + 1;
        let mut k = Kernel::default();
        let counting = crate::kernel::CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(counting.clone());
        let done = refit(&k, &bent(), degree, spans, 1 << 20).unwrap();
        assert_eq!(counting.polls(), Some(polls));
        k.set_cancel_token(crate::kernel::CancelToken::after_polls(polls));
        assert!(matches!(
            refit(&k, &bent(), degree, spans, 1 << 20),
            Err(SolidError::Cancelled { .. })
        ));
        k.set_cancel_token(crate::kernel::CancelToken::after_polls(polls + 1));
        assert_eq!(refit(&k, &bent(), degree, spans, 1 << 20).unwrap(), done);
    }

    /// A cubic boundary is held by a cubic space on knots that contain its own (none here, a
    /// Bézier), and by a quintic one after raising; not by a quadratic one.
    #[test]
    fn a_row_is_held_where_the_space_contains_it() {
        let s = bent();
        let knots = uniform_on(5, 3, [1.0, 4.0]).unwrap();
        let held = held_row(&s, Boundary::Left, 3, &knots)
            .unwrap()
            .expect("a Bézier row in a cubic spline space");
        let row = &held.points;
        assert_eq!(row.len(), 5);
        // the row is the boundary: its ends are the corners
        assert_eq!(row.first().copied(), Some(s.cpt(0, 0).unwrap()));
        assert_eq!(row.last().copied(), Some(s.cpt(0, 3).unwrap()));
        // a Bézier row has no knot of its own: its knots are the space's
        assert_eq!(held.knots, knots);
        let raised = uniform_on(7, 5, [1.0, 4.0]).unwrap();
        assert!(held_row(&s, Boundary::Left, 5, &raised).unwrap().is_some());
        let quadratic = uniform_on(4, 2, [1.0, 4.0]).unwrap();
        assert!(held_row(&s, Boundary::Left, 2, &quadratic)
            .unwrap()
            .is_none());
        // along u (bottom), on the u domain
        let along_u = uniform_on(4, 3, [0.0, 2.0]).unwrap();
        assert_eq!(
            held_row(&s, Boundary::Bottom, 3, &along_u)
                .unwrap()
                .map(|r| r.points.len()),
            Some(4)
        );
    }

    /// A row whose own knot is the space's within the rounding of placing it comes back on its
    /// own knot, not the space's: the row and the knots it is installed on are one curve.
    #[test]
    fn a_held_row_comes_with_the_knots_it_is_on() {
        let s = bent();
        // the space's middle knot 2.5, the surface's one unit in the last place above it
        let own = 2.5_f64.next_up();
        let with_knot = insert_knots(&s, &[own], Direction::V).unwrap();
        let four = uniform_on(7, 3, [1.0, 4.0]).unwrap();
        assert_eq!(four[5], 2.5);
        let held = held_row(&with_knot, Boundary::Left, 3, &four)
            .unwrap()
            .expect("a knot within rounding of the space's");
        let mut want = four.clone();
        want[5] = own;
        assert_eq!(held.knots, want);
        assert_eq!(held.points.len(), 7);
        // the row is the boundary refined on those knots, exactly
        let refined = insert_knots(&with_knot, &[1.75, 3.25], Direction::V).unwrap();
        assert_eq!(refined.v_knots(), held.knots.as_slice());
        assert_eq!(refined.row(0).unwrap(), held.points.as_slice());
    }

    /// Knots carried onto another domain keep their places, their ends exact: the same domain
    /// gives the knots themselves, a reversal reads them from the other end, and knots that are
    /// one up to the map match while a knot moved off its place does not.
    #[test]
    fn knots_carried_onto_a_domain_keep_their_places() {
        let own = [0.0, 0.0, 0.0, 0.25, 0.5, 1.0, 1.0, 1.0];
        assert_eq!(knots_onto(&own, &own, false).unwrap(), Some(own.to_vec()));
        let onto = [2.0, 2.0, 2.0, 2.5, 3.0, 6.0, 6.0, 6.0];
        let carried = knots_onto(&own, &onto, false).unwrap().unwrap();
        assert_eq!(carried.first(), Some(&2.0));
        assert_eq!(carried.last(), Some(&6.0));
        assert!((carried[3] - 3.0).abs() <= 1e-15 && (carried[4] - 4.0).abs() <= 1e-14);
        assert!(knots_match(&carried, &own, false).unwrap());
        let back = knots_onto(&own, &onto, true).unwrap().unwrap();
        assert_eq!(back.first(), Some(&2.0));
        assert_eq!(back.last(), Some(&6.0));
        assert!((back[3] - 4.0).abs() <= 1e-14 && (back[4] - 5.0).abs() <= 1e-14);
        assert!(back.windows(2).all(|w| w[0] <= w[1]));
        assert!(knots_match(&back, &own, true).unwrap());
        let mut moved = carried.clone();
        moved[3] += 1e-6;
        assert!(!knots_match(&moved, &own, false).unwrap());
        assert!(knots_onto(&own, &onto[1..], false).is_err());
    }

    /// solidcraft#32946's review: a domain too short to hold the knots' spans is refused, not
    /// rounded into other spans. A knot at a quarter of `[0, 1]` carried onto `[1, 1 + 2 ulp]`
    /// rounds onto the domain's start, losing its span, either way round; onto `[0, 1]` it stays.
    #[test]
    fn knots_a_domain_cannot_hold_are_not_carried() {
        let own = [0.0, 0.0, 0.25, 1.0, 1.0];
        let tiny = 1.0_f64.next_up().next_up();
        let onto = [1.0, 1.0, 1.0_f64.next_up(), tiny, tiny];
        assert_eq!(knots_onto(&own, &onto, false).unwrap(), None);
        assert_eq!(knots_onto(&own, &onto, true).unwrap(), None);
        assert!(!knots_match(&onto, &own, false).unwrap());
        let unit = [0.0, 0.0, 0.5, 1.0, 1.0];
        assert_eq!(knots_onto(&own, &unit, false).unwrap(), Some(own.to_vec()));
    }

    /// solidcraft#32946's review: a surface not clamped across a side does not give that side's
    /// boundary as its first row, so `held_row` refuses it, though the knots along the side are
    /// clamped. A degree-2 u direction on `[-2, 4]` whose rows stand at x = 0, 2, 4, 6 has its
    /// boundary at u = 0 at x = 1, not at the first row.
    #[test]
    fn a_surface_not_clamped_across_a_side_is_refused() {
        let net: Vec<Vec<CPoint>> = (0..4)
            .map(|i| {
                (0..2)
                    .map(|j| CPoint::new(2.0 * f64::from(i), f64::from(j), 0.0, NOW))
                    .collect()
            })
            .collect();
        let s = Surface::new(
            net,
            2,
            1,
            vec![-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        assert!(held_row(&s, Boundary::Left, 1, &[0.0, 0.0, 1.0, 1.0]).is_err());
    }

    /// solidcraft#32946's review: a surface's own knots that are the target's exactly match
    /// those, even where two of them lie within the placement rounding of each other: on a
    /// degree-1 direction from 1 to 1 + 3 ulp with knots at 1 + 1 ulp and 1 + 2 ulp, the row
    /// on the same knots is held, as it is, on those knots.
    #[test]
    fn own_knots_equal_to_the_target_s_are_matched_exactly_first() {
        let up = |k: usize| (0..k).fold(1.0_f64, |x, _| x.next_up());
        let v = vec![1.0, 1.0, up(1), up(2), up(3), up(3)];
        let net: Vec<Vec<CPoint>> = (0..2)
            .map(|i| {
                (0..4)
                    .map(|j| CPoint::new(f64::from(i), f64::from(j), f64::from(i * j), NOW))
                    .collect()
            })
            .collect();
        let s = Surface::new(net, 1, 1, vec![0.0, 0.0, 1.0, 1.0], v.clone()).unwrap();
        let held = held_row(&s, Boundary::Left, 1, &v)
            .unwrap()
            .expect("the row on its own knots");
        assert_eq!(held.knots, v);
        assert_eq!(held.points.as_slice(), s.row(0).unwrap());
    }

    /// On every side, the held row is the very row raising and refining the whole surface gives,
    /// bit for bit, with the same knots: only the row is raised, and raising it alone changes
    /// no number.
    #[test]
    fn a_held_row_is_the_whole_surface_s_row_raised_and_refined() {
        let s = insert_knots(&bent(), &[2.5], Direction::V).unwrap();
        let s = insert_knots(&s, &[1.0], Direction::U).unwrap();
        for (side, dir, extra) in [
            (Boundary::Left, Direction::V, 3.25),
            (Boundary::Right, Direction::V, 3.25),
            (Boundary::Bottom, Direction::U, 0.5),
            (Boundary::Top, Direction::U, 0.5),
        ] {
            let raised = elevate_degree(&s, 2, dir).unwrap();
            let whole = insert_knots(&raised, &[extra], dir).unwrap();
            let (knots, row): (&[f64], Vec<CPoint>) = match side {
                Boundary::Left => (whole.v_knots(), whole.row(0).unwrap().to_vec()),
                Boundary::Right => (whole.v_knots(), whole.row(whole.n()).unwrap().to_vec()),
                Boundary::Bottom => (
                    whole.u_knots(),
                    (0..=whole.n()).map(|i| whole.cpt(i, 0).unwrap()).collect(),
                ),
                Boundary::Top => (
                    whole.u_knots(),
                    (0..=whole.n())
                        .map(|i| whole.cpt(i, whole.m()).unwrap())
                        .collect(),
                ),
            };
            let held = held_row(&s, side, 5, knots)
                .unwrap()
                .unwrap_or_else(|| panic!("{side:?}: the raised and refined space holds its row"));
            assert_eq!(held.knots, knots, "{side:?}");
            assert_eq!(held.points, row, "{side:?}");
        }
    }

    /// Whether the space holds a row is read from the knots before anything is raised: a space
    /// with no interior knot cannot hold a row with one, and is turned away even at a degree
    /// raising could not reach (raising first refused it as an error, after raising the net).
    #[test]
    fn a_row_the_space_cannot_hold_is_turned_away_before_raising() {
        let with_knot = insert_knots(&bent(), &[2.5], Direction::V).unwrap();
        let degree = MAX_DEGREE + 1;
        let bezier: Vec<f64> = std::iter::repeat_n(1.0, degree + 1)
            .chain(std::iter::repeat_n(4.0, degree + 1))
            .collect();
        for side in [Boundary::Left, Boundary::Right] {
            assert_eq!(
                held_row(&with_knot, side, degree, &bezier).unwrap(),
                None,
                "{side:?}"
            );
        }
    }

    /// solidcraft#32569's review: a rounded own knot takes the slot that holds it as often as it
    /// is there and keeps the knots rising, not merely the first within the slack. The space's
    /// knots 2.5 and 2.5 + 1 ulp: an own knot at 2.5 + 2 ulps is within the slack of both. Twice
    /// there, it takes the second (twice in the space), not the first (once); once there, it
    /// takes the second too, since in the first slot it would stand above the second's 2.5 + 1
    /// ulp. Either way the row is held on its own knot, the space's 2.5 inserted.
    #[test]
    fn a_rounded_knot_takes_the_slot_that_holds_it_in_order() {
        let y2 = 2.5_f64.next_up();
        let x = y2.next_up();
        for (own, space) in [(vec![x, x], vec![2.5, y2, y2]), (vec![x], vec![2.5, y2])] {
            let s = insert_knots(&bent(), &own, Direction::V).unwrap();
            let knots: Vec<f64> = [1.0; 4]
                .into_iter()
                .chain(space.iter().copied())
                .chain([4.0; 4])
                .collect();
            let held = held_row(&s, Boundary::Left, 3, &knots)
                .unwrap()
                .unwrap_or_else(|| panic!("{own:?} in {space:?}: held on its own knot"));
            let refined = insert_knots(&s, &[2.5], Direction::V).unwrap();
            assert_eq!(held.knots, refined.v_knots(), "{own:?} in {space:?}");
            assert_eq!(held.points, refined.row(0).unwrap(), "{own:?} in {space:?}");
        }
    }

    /// solidcraft#32569's review: rounded own knots take slots in order over all of them, not
    /// one at a time. The space's knots 2.5 and 2.5 + 1 ulp, own knots 2.5 + 2 ulps and 2.5 + 3
    /// ulps (all within the slack of both): the first takes 2.5's slot and the second the next.
    /// Taken one at a time, the first took the second slot (in the first, the space's 2.5 + 1 ulp
    /// after it stood below it) and left the second none. The row is held on its own knots,
    /// nothing inserted.
    #[test]
    fn rounded_knots_take_their_slots_in_order() {
        let y2 = 2.5_f64.next_up();
        let (x1, x2) = (y2.next_up(), y2.next_up().next_up());
        let s = insert_knots(&bent(), &[x1, x2], Direction::V).unwrap();
        let knots: Vec<f64> = [1.0; 4]
            .into_iter()
            .chain([2.5, y2])
            .chain([4.0; 4])
            .collect();
        let held = held_row(&s, Boundary::Left, 3, &knots)
            .unwrap()
            .expect("two own knots, two slots, in order");
        assert_eq!(held.knots, s.v_knots());
        assert_eq!(held.points, s.row(0).unwrap());
    }

    /// Rounded own knots with no slots to take in order are not held: two own knots within the
    /// slack of the space's one knot there (the space's other knot far off), and one own knot
    /// twice where each nearby slot of the space wants it once.
    #[test]
    fn rounded_knots_with_no_slots_in_order_are_not_held() {
        let y2 = 2.5_f64.next_up();
        let (x1, x2) = (y2, y2.next_up());
        for (own, space) in [
            (vec![x1, x2], vec![2.5, 3.25]),
            (vec![x2, x2], vec![2.5, y2]),
        ] {
            let s = insert_knots(&bent(), &own, Direction::V).unwrap();
            let knots: Vec<f64> = [1.0; 4]
                .into_iter()
                .chain(space.iter().copied())
                .chain([4.0; 4])
                .collect();
            assert_eq!(
                held_row(&s, Boundary::Left, 3, &knots).unwrap(),
                None,
                "{own:?} in {space:?}"
            );
        }
    }

    /// A row with an inner knot the space lacks is not held; one whose knot the space has is.
    #[test]
    fn a_row_with_a_knot_the_space_lacks_is_not_held() {
        let s = bent();
        let with_knot = insert_knots(&s, &[2.5], Direction::V).unwrap();
        // 4 spans on [1, 4] have knots 1.75, 2.5, 3.25: 2.5 is among them
        let four = uniform_on(7, 3, [1.0, 4.0]).unwrap();
        assert!(held_row(&with_knot, Boundary::Right, 3, &four)
            .unwrap()
            .is_some());
        // 3 spans (knots 2, 3) do not
        let three = uniform_on(6, 3, [1.0, 4.0]).unwrap();
        assert!(held_row(&with_knot, Boundary::Right, 3, &three)
            .unwrap()
            .is_none());
    }

    /// `bent()` made rational: every point of weight 1 but the interior ones (rows and columns
    /// 1 and 2), of weight 3 there; each homogeneous point its weight times the point, so the
    /// boundary rows are the polynomial's.
    fn bent_weighted() -> Surface {
        let mut s = bent();
        for i in 0..=s.n() {
            for j in 0..=s.m() {
                let w = if (1..=2).contains(&i) && (1..=2).contains(&j) {
                    3.0
                } else {
                    1.0
                };
                let c = s.cpt_mut(i, j).unwrap();
                *c = CPoint::new(c.x * w, c.y * w, c.z * w, w);
            }
        }
        s
    }

    /// solidcraft#34063: a rational surface is refitted to a non-rational net on its own domain,
    /// and the refit of a space that holds the polynomial with the same points (a bicubic
    /// Bézier) is not the rational surface: the rational bound says how far it is, at least
    /// every sampled gap.
    #[test]
    fn a_rational_surface_is_refitted_to_a_polynomial_net() {
        use crate::nurbs::srf_deviation::certified_rational_distance;
        let s = bent_weighted();
        let r = refit(&Kernel::default(), &s, [3, 3], [4, 4], 1 << 20).unwrap();
        assert!(!r.is_rational());
        assert!(r.rows().flatten().all(|c| c.w == NOW));
        assert_eq!(
            (r.u_knots().first(), r.u_knots().last()),
            (Some(&0.0), Some(&2.0))
        );
        let d = certified_rational_distance(&s, &r, 0.0).unwrap();
        for i in 0..=20 {
            for j in 0..=20 {
                let (u, v) = (0.1 * f64::from(i), 1.0 + 0.15 * f64::from(j));
                let p = s.eval(u, v, Side::Left, Side::Left).unwrap();
                let q = r.eval(u, v, Side::Left, Side::Left).unwrap();
                assert!((p - q).length() <= d, "at ({u}, {v}): {p:?} {q:?} past {d}");
            }
        }
    }

    /// solidcraft#34063: a rational side that closes projectively to one point (each homogeneous
    /// point its weight times the apex, weights 1, 2, 4, 1: every quotient exact) is that point
    /// in the refit, exactly.
    #[test]
    fn a_rational_pole_stays_its_point() {
        let mut s = bent_weighted();
        let apex = bent().cpt(0, 0).unwrap();
        for (j, w) in [1.0, 2.0, 4.0, 1.0].into_iter().enumerate() {
            *s.cpt_mut(0, j).unwrap() = CPoint::new(apex.x * w, apex.y * w, apex.z * w, w);
        }
        let r = refit(&Kernel::default(), &s, [2, 3], [3, 2], 1 << 20).unwrap();
        for j in 0..=r.m() {
            assert_eq!(r.cpt(0, j).unwrap(), apex, "point {j} of the pole row");
        }
    }

    /// solidcraft#34063: a rational surface's boundary row of weights all 1 is the polynomial
    /// curve on those very points, held as a non-rational row (the same numbers as the
    /// polynomial surface's row); a row with a weight other than 1 is a rational curve no
    /// polynomial row is, and is not held.
    #[test]
    fn a_rational_row_is_held_only_where_its_weights_are_one() {
        let s = bent_weighted();
        let plain = bent();
        let knots = uniform_on(5, 3, [1.0, 4.0]).unwrap();
        let held = held_row(&s, Boundary::Left, 3, &knots).unwrap().unwrap();
        let same = held_row(&plain, Boundary::Left, 3, &knots)
            .unwrap()
            .unwrap();
        assert_eq!(held, same);
        assert!(held.points.iter().all(|c| c.w == NOW));
        let along_u = uniform_on(4, 3, [0.0, 2.0]).unwrap();
        assert_eq!(
            held_row(&s, Boundary::Bottom, 3, &along_u).unwrap(),
            held_row(&plain, Boundary::Bottom, 3, &along_u).unwrap()
        );
        let mut heavy = s.clone();
        let c = heavy.cpt_mut(0, 1).unwrap();
        *c = CPoint::new(c.x * 2.0, c.y * 2.0, c.z * 2.0, 2.0);
        assert!(held_row(&heavy, Boundary::Left, 3, &knots)
            .unwrap()
            .is_none());
        assert!(held_row(&heavy, Boundary::Right, 3, &knots)
            .unwrap()
            .is_some());
    }
}
