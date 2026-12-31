//! A surface put onto what it was made to lie on, where it is a hair off: a side of it onto the
//! curve it was fitted to ([`side_onto`]), and the whole of it back behind a plane it was made to
//! touch ([`kept_behind`]).
//!
//! Not upstream (solidcraft#41734). A surface fitted through given curves meets them only to its
//! fit's tolerance, and swings to both sides of them; one that should touch a plane passes it a
//! little. A cut by such a surface finds crossings that are not meant, or none where one is. Both
//! functions change the net alone, after refining it (which changes nothing), and each change is
//! at most the distance asked for: a point of the surface is a mean of its control points, so it
//! moves no farther than they do.
//!
//! **A side** ([`side_onto`]). Only its row of control points is set, to the curve through the
//! nearest points of the target at the row's Greville abscissae ([`interp`]). The surface's knots
//! along the side are halved until the side lies on the target at points between the stations too.
//! Those are samples: a caller that needs the whole side on the target proves it
//! ([`crate::query::tool_fit`]).
//!
//! **A plane** ([`kept_behind`]). A control point past the plane is put on it. A net lies farther
//! from its surface than the surface passes the plane, so the spans of the control points that
//! are too far past are halved first; where the surface itself is too far past, it crosses the
//! plane and is left alone.
//!
//! Rational and unclamped surfaces are left alone. Bounded: [`HALVINGS`] halvings and
//! [`MAX_POINTS`] control points; no recursion.

use super::{from_left, interp, point, row, to_left, with_rows};
use crate::error::Result;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::crv_basic::Boundary;
use crate::nurbs::math::CPoint;
use crate::nurbs::srf_attach::strip::clamped;
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_tool::p1::insert_knots;

/// The most times a surface's spans are halved.
const HALVINGS: usize = 6;

/// The most control points a surface is refined to.
const MAX_POINTS: usize = 40_000;

/// The points asked inside each knot span of a side, as parts of the span.
const BETWEEN: [f64; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];

/// `srf` with its side `side` on the target `nearest` gives the nearest point of (`None`: the
/// target is not there), refined along the side as that needs: the side within `on` of the
/// target at the points asked, no control point moved farther than `within`. `None` where the side lies within `on` of
/// the target already, is farther than `within` from it somewhere, or cannot be put on it.
///
/// # Errors
///
/// Those of `nearest`, the refinement, the interpolation and the evaluations.
pub fn side_onto(
    srf: &Surface,
    side: Boundary,
    within: f64,
    on: f64,
    mut nearest: impl FnMut(Vec3) -> Result<Option<Vec3>>,
) -> Result<Option<Surface>> {
    if srf.is_rational() || !clamped(srf) {
        return Ok(None);
    }
    let mut s = to_left(srf, side)?;
    let gap = |s: &Surface, nearest: &mut dyn FnMut(Vec3) -> Result<Option<Vec3>>| {
        let mut most = 0.0_f64;
        for v in between(s.v_knots()) {
            let p = point(s, s.parameter_bounds().ul, v)?;
            match nearest(p)? {
                Some(q) => most = most.max((q - p).length()),
                None => return Ok(None),
            }
            if most > within {
                break;
            }
        }
        Ok::<_, crate::error::SolidError>(Some(most))
    };
    match gap(&s, &mut nearest)? {
        Some(most) if most > on && most <= within => {}
        _ => return Ok(None),
    }
    for halving in 0..=HALVINGS {
        if halving > 0 {
            let halves = middles(s.v_knots(), |_| true);
            if halves.is_empty() || (s.m() + 1 + halves.len()) * (s.n() + 1) > MAX_POINTS {
                return Ok(None);
            }
            s = insert_knots(&s, &halves, Direction::V)?;
        }
        let (_, q) = s.degrees();
        let knots = s.v_knots().to_vec();
        let stations: Vec<f64> = (0..=s.m()).map(|j| greville(&knots, q, j)).collect();
        let mut targets = Vec::new();
        for v in &stations {
            match nearest(point(&s, s.parameter_bounds().ul, *v)?)? {
                Some(p) => targets.push(p),
                None => return Ok(None),
            }
        }
        let first = interp(&targets, &stations, &knots, q)?;
        let old = row(&s, 0)?;
        if old
            .iter()
            .zip(&first)
            .any(|(a, b)| !((*b - *a).length() <= within))
        {
            continue;
        }
        let made = with_rows(&s, &[first])?;
        if gap(&made, &mut nearest)?.is_some_and(|most| most <= on) {
            return Ok(Some(from_left(made, side)?));
        }
    }
    Ok(None)
}

/// `srf`, which lies on one side of the plane through `origin` with unit normal `normal` but for
/// at most `within`, with nothing of it past the plane: refined where that needs, its control
/// points past the plane put on it. `None` where nothing of its net is past the plane, where it
/// lies along the plane (within `within` all over), or where the surface crosses it.
///
/// # Errors
///
/// Those of the refinement and the evaluations.
pub fn kept_behind(
    srf: &Surface,
    origin: Vec3,
    normal: Vec3,
    within: f64,
) -> Result<Option<Surface>> {
    if srf.is_rational() || !clamped(srf) {
        return Ok(None);
    }
    let (mut above, mut below) = (0.0_f64, 0.0_f64);
    for p in srf.rows().flatten() {
        let d = (p.to_euclid() - origin).dot(normal);
        above = above.max(d);
        below = below.max(-d);
    }
    let rounding = EFF_ZERO * (1.0 + origin.length());
    let (past, behind) = (above.min(below), above.max(below));
    if !(past > rounding && behind > within) {
        return Ok(None);
    }
    // the side it is mostly on is behind the plane
    let out = if above > below { -normal } else { normal };
    let past_plane = |p: Vec3| (p - origin).dot(out);
    let mut s = srf.clone();
    for _ in 0..=HALVINGS {
        let (p, q) = s.degrees();
        let (u, v) = (s.u_knots().to_vec(), s.v_knots().to_vec());
        let mut far = Vec::new();
        for (i, r) in s.rows().enumerate() {
            for (j, c) in r.iter().enumerate() {
                if past_plane(c.to_euclid()) > within {
                    far.push((i, j));
                }
            }
        }
        if far.is_empty() {
            let mut made = s.clone();
            for i in 0..=s.n() {
                for (j, c) in s.row(i)?.iter().enumerate() {
                    let at = c.to_euclid();
                    let d = past_plane(at);
                    if d > 0.0 {
                        *made.cpt_mut(i, j)? = CPoint::from_point(at - out * d);
                    }
                }
            }
            return Ok(Some(made));
        }
        for &(i, j) in &far {
            if past_plane(point(&s, greville(&u, p, i), greville(&v, q, j))?) > within {
                return Ok(None);
            }
        }
        // the spans a control point `i` of degree `d` acts on start at knots `i` to `i + d`
        let rows = middles(&u, |at| far.iter().any(|&(i, _)| (i..=i + p).contains(&at)));
        let columns = middles(&v, |at| far.iter().any(|&(_, j)| (j..=j + q).contains(&at)));
        if (s.n() + 1 + rows.len()) * (s.m() + 1 + columns.len()) > MAX_POINTS {
            return Ok(None);
        }
        if !rows.is_empty() {
            s = insert_knots(&s, &rows, Direction::U)?;
        }
        if !columns.is_empty() {
            s = insert_knots(&s, &columns, Direction::V)?;
        }
    }
    Ok(None)
}

/// The Greville abscissa of control point `j` of a curve of degree `q` on `knots`.
fn greville(knots: &[f64], q: usize, j: usize) -> f64 {
    let sum: f64 = knots.iter().skip(j + 1).take(q).sum();
    sum / q.max(1) as f64
}

/// The nonempty spans of `knots`, each with the index of the knot it starts at.
fn spans(knots: &[f64]) -> impl Iterator<Item = (usize, f64, f64)> + '_ {
    knots
        .iter()
        .zip(knots.iter().skip(1))
        .enumerate()
        .filter(|(_, (a, b))| b > a)
        .map(|(i, (a, b))| (i, *a, *b))
}

/// The middles of the nonempty spans of `knots` that start at a knot `wanted` takes.
fn middles(knots: &[f64], wanted: impl Fn(usize) -> bool) -> Vec<f64> {
    spans(knots)
        .filter(|(i, _, _)| wanted(*i))
        .map(|(_, a, b)| 0.5 * (a + b))
        .collect()
}

/// The ends of `knots`' range and [`BETWEEN`] each span's.
fn between(knots: &[f64]) -> Vec<f64> {
    let ends = knots.first().into_iter().chain(knots.last()).copied();
    ends.chain(spans(knots).flat_map(|(_, a, b)| BETWEEN.map(|t| a + t * (b - a))))
        .collect()
}
