//! The plain loft across sections some of whose neighbours are one shape, only shifted.
//!
//! Upstream: none (not in SMLib). Across more than two sections the plain loft takes each control
//! point along one curve through its counterparts in every section. A section far along then
//! moves the loft everywhere: between two equal sections it narrows or widens, though both ask
//! for the same shape (tangency-labs/solidcraft's airfoil: root and middle equal, a smaller tip).
//!
//! [`HeldSections`] cuts that curve at the first and the last section of each run of equal ones.
//! Inside a run every control point moves alike, along the curve through the run's own sections
//! (a line between two), so the shape is kept. Between the runs it is the same curve as before,
//! through the sections there, starting and ending with the slope of the run beside it, so the
//! loft has one tangent through every section. Where no two neighbours are equal, or all are,
//! there is nothing to cut ([`HeldSections::of`] gives none) and the one curve stays.
//!
//! Every control point's path is the same linear map of its places in the sections, so curves
//! that meet still meet and a side in one plane in every section stays in it.

use super::invalid;
use crate::error::Result;
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve as NurbCurve;
use crate::nurbs::crv_fit::p1::{
    interp_given_params, interp_knot_vector, interp_knots_and_deriv, interp_knots_and_derivs,
    knot_vector_deriv, knot_vector_end_derivs, DerivEnd,
};
use crate::nurbs::knots::{KnotVector, Side};

/// A section's control points per curve: each its place and its weight (`x, y, z, w`).
pub type SectionPoints = Vec<Vec<[f64; 4]>>;

/// How far two equal sections' control points may be from one shift, relative to the sections'
/// coordinates: the rounding of placing one drawn shape on two planes (a few sums and products
/// of coordinates that size).
const PLACED: f64 = 64.0 * f64::EPSILON;

/// The plain loft across sections with equal neighbours (the module's notes).
#[derive(Clone, Debug)]
pub struct HeldSections {
    pieces: Vec<Piece>,
}

/// The loft between two sections where it is cut, up to the parameter `end`.
#[derive(Clone, Debug)]
struct Piece {
    end: f64,
    /// Per (curve, control point), its path.
    paths: Vec<Vec<Path>>,
}

/// A control point's path along the loft: its place, and its weight as an `x`.
#[derive(Clone, Debug)]
struct Path {
    place: NurbCurve,
    weight: NurbCurve,
}

impl HeldSections {
    /// The loft through `sections` at the increasing parameters `along`; `None` where no two
    /// neighbouring sections are equal and only shifted, or all of them are.
    ///
    /// # Errors
    ///
    /// Invalid input for fewer than two sections, a parameter for each not given, or sections
    /// whose curves or control points do not pair; the interpolation's refusals.
    pub fn of(sections: &[SectionPoints], along: &[f64]) -> Result<Option<Self>> {
        let lead = sections.first().ok_or_else(|| invalid("sections"))?;
        let paired = |s: &SectionPoints| {
            s.len() == lead.len() && s.iter().zip(lead).all(|(a, b)| a.len() == b.len())
        };
        if sections.len() < 2 || along.len() != sections.len() || !sections.iter().all(paired) {
            return Err(invalid("a loft's sections do not pair"));
        }
        let equal: Vec<bool> = sections
            .windows(2)
            .map(|w| matches!(w, [a, b] if only_shifted(a, b)))
            .collect();
        if !equal.contains(&true) || equal.iter().all(|e| *e) {
            return Ok(None);
        }
        // the runs of equal sections, and the stretches between them: by their first and last
        // section, in turn
        let mut stretches: Vec<(usize, usize, bool)> = Vec::new();
        let mut at = 0;
        for part in equal.chunk_by(|a, b| a == b) {
            let last = at + part.len();
            stretches.push((at, last, part.first() == Some(&true)));
            at = last;
        }
        let of = |first: usize, last: usize, from: Option<&Piece>, to: Option<&Piece>| {
            let rows = sections
                .get(first..=last)
                .ok_or_else(|| invalid("sections"))?;
            let us = along.get(first..=last).ok_or_else(|| invalid("sections"))?;
            Piece::through(rows, us, from, to)
        };
        let runs: Vec<Option<Piece>> = stretches
            .iter()
            .map(|&(first, last, held)| held.then(|| of(first, last, None, None)).transpose())
            .collect::<Result<_>>()?;
        let mut pieces = Vec::new();
        for (i, &(first, last, _)) in stretches.iter().enumerate() {
            let beside = |i: Option<usize>| i.and_then(|i| runs.get(i)).and_then(Option::as_ref);
            pieces.push(if let Some(run) = beside(Some(i)) {
                run.clone()
            } else {
                of(first, last, beside(i.checked_sub(1)), beside(Some(i + 1)))?
            });
        }
        Ok(Some(Self { pieces }))
    }

    /// The control points at the loft parameter `v`.
    ///
    /// # Errors
    ///
    /// The evaluation's refusals.
    pub fn at(&self, v: f64) -> Result<SectionPoints> {
        let piece = self
            .pieces
            .iter()
            .find(|p| v <= p.end)
            .or_else(|| self.pieces.last())
            .ok_or_else(|| invalid("sections"))?;
        let point = |path: &Path| -> Result<[f64; 4]> {
            let p = path.place.eval(v, Side::Left)?;
            Ok([p.x, p.y, p.z, path.weight.eval(v, Side::Left)?.x])
        };
        piece
            .paths
            .iter()
            .map(|per| per.iter().map(point).collect())
            .collect()
    }
}

impl Piece {
    /// The loft through `rows` at `us`, starting with the slope `from` ends with and ending with
    /// the one `to` starts with.
    fn through(
        rows: &[SectionPoints],
        us: &[f64],
        from: Option<&Self>,
        to: Option<&Self>,
    ) -> Result<Self> {
        let lead = rows.first().ok_or_else(|| invalid("sections"))?;
        let mut paths = Vec::new();
        for (k, points) in lead.iter().enumerate() {
            let mut per = Vec::new();
            for j in 0..points.len() {
                let beside = |p: Option<&Self>| -> Result<Option<Path>> {
                    p.map(|p| {
                        let path = p.paths.get(k).and_then(|per| per.get(j));
                        path.cloned().ok_or_else(|| invalid("sections"))
                    })
                    .transpose()
                };
                let (before, after) = (beside(from)?, beside(to)?);
                let column: Vec<[f64; 4]> = rows
                    .iter()
                    .filter_map(|r| r.get(k).and_then(|per| per.get(j)).copied())
                    .collect();
                let places: Vec<Vec3> =
                    column.iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect();
                let weights: Vec<Vec3> = column.iter().map(|p| Vec3::new(p[3], 0.0, 0.0)).collect();
                per.push(Path {
                    place: curve_through(
                        &places,
                        us,
                        before.as_ref().map(|p| &p.place),
                        after.as_ref().map(|p| &p.place),
                    )?,
                    weight: curve_through(
                        &weights,
                        us,
                        before.as_ref().map(|p| &p.weight),
                        after.as_ref().map(|p| &p.weight),
                    )?,
                });
            }
            paths.push(per);
        }
        let end = *us.last().ok_or_else(|| invalid("sections"))?;
        Ok(Self { end, paths })
    }
}

/// Whether `b` is `a` shifted: every control point by the same way, within [`PLACED`], and of
/// the same weight.
fn only_shifted(a: &[Vec<[f64; 4]>], b: &[Vec<[f64; 4]>]) -> bool {
    let place = |p: &[f64; 4]| Vec3::new(p[0], p[1], p[2]);
    let pairs = || a.iter().flatten().zip(b.iter().flatten());
    let Some(shift) = pairs().next().map(|(p, q)| place(q) - place(p)) else {
        return false;
    };
    let size = pairs().fold(0.0_f64, |m, (p, q)| {
        m.max(place(p).length()).max(place(q).length())
    });
    pairs().all(|(p, q)| {
        (place(q) - place(p) - shift).length() <= PLACED * size
            && (p[3] - q[3]).abs() <= PLACED * p[3].abs().max(q[3].abs())
    })
}

/// The curve through `points` at the parameters `us`, of degree 3 or as high as they and the
/// slopes allow, starting with the slope `before` ends with and ending with the one `after`
/// starts with.
fn curve_through(
    points: &[Vec3],
    us: &[f64],
    before: Option<&NurbCurve>,
    after: Option<&NurbCurve>,
) -> Result<NurbCurve> {
    let start = before.map(|c| end_slope(c, DerivEnd::End)).transpose()?;
    let end = after.map(|c| end_slope(c, DerivEnd::Start)).transpose()?;
    let given = points.len() + usize::from(start.is_some()) + usize::from(end.is_some());
    let degree = given.saturating_sub(1).min(3);
    let one = |slope: Vec3, whr: DerivEnd| {
        let knots = knot_vector_deriv(us, degree, whr)?;
        let knots = KnotVector::from_slice(&knots)?;
        interp_knots_and_deriv(points, us, &knots, degree, slope, whr)
    };
    match (start, end) {
        (Some(start), Some(end)) => {
            let knots = knot_vector_end_derivs(us, degree)?;
            let knots = KnotVector::from_slice(&knots)?;
            interp_knots_and_derivs(points, us, &knots, degree, start, end)
        }
        (Some(start), None) => one(start, DerivEnd::Start),
        (None, Some(end)) => one(end, DerivEnd::End),
        (None, None) => {
            let knots = interp_knot_vector(us, degree)?;
            interp_given_params(points, us, &KnotVector::from_slice(&knots)?, degree)
        }
    }
}

/// The slope of a clamped, non-rational curve at one of its ends, from its last two control
/// points there (The NURBS Book, eq. 3.7).
#[allow(clippy::cast_precision_loss)] // a degree of at most 3
fn end_slope(c: &NurbCurve, whr: DerivEnd) -> Result<Vec3> {
    let p = c.degree();
    let last = c.n();
    // the leg between control points `i` and `i + 1`, and its knots
    let i = if whr == DerivEnd::Start {
        0
    } else {
        last.checked_sub(1).ok_or_else(|| invalid("sections"))?
    };
    let point = |i: usize| c.cpts().get(i).map(|q| Vec3::new(q.x, q.y, q.z));
    let knot = |i: usize| c.knots().get(i).copied();
    let (Some(a), Some(b), Some(u), Some(w)) =
        (point(i), point(i + 1), knot(i + 1), knot(i + p + 1))
    else {
        return Err(invalid("sections"));
    };
    Ok((b - a) * (p as f64 / (w - u)))
}

#[cfg(test)]
mod tests {
    use super::{HeldSections, SectionPoints};

    /// The square with corners at -7 and 7 as four lines, its corners times `scale`, moved by
    /// `to`.
    fn square(scale: f64, to: [f64; 3]) -> SectionPoints {
        let corner = |x: f64, y: f64| [scale * x + to[0], scale * y + to[1], to[2], 1.0];
        let c = [
            corner(7.0, 7.0),
            corner(-7.0, 7.0),
            corner(-7.0, -7.0),
            corner(7.0, -7.0),
        ];
        vec![
            vec![c[0], c[1]],
            vec![c[1], c[2]],
            vec![c[2], c[3]],
            vec![c[3], c[0]],
        ]
    }

    /// The largest difference between two sections' control points.
    fn off(a: &[Vec<[f64; 4]>], b: &[Vec<[f64; 4]>]) -> f64 {
        a.iter()
            .flatten()
            .flatten()
            .zip(b.iter().flatten().flatten())
            .fold(0.0, |m, (x, y)| m.max((x - y).abs()))
    }

    /// Two equal squares 63 apart, then one of 0.7 their size, 19 further on and 11 aside. The
    /// first span only shifts. In the second, `t` of the way across, the path has no slope in x
    /// and y at its start and 84 a unit along z (63 over the 0.75 before), 21 over this 0.25: the
    /// quadratic from there to the last square is `t²` of the change in x and y, and
    /// `63 + 21 t - 2 t²` in z.
    #[test]
    fn equal_sections_stay_equal_before_a_taper() {
        let at = |z: f64| square(1.0, [0.0, 0.0, z]);
        let tip = square(0.7, [11.0, 0.0, 82.0]);
        let sections = [at(0.0), at(63.0), tip.clone()];
        let held = HeldSections::of(&sections, &[0.0, 0.75, 1.0])
            .unwrap()
            .unwrap();
        for step in 0..=8 {
            let t = f64::from(step) / 8.0;
            assert!(off(&held.at(0.75 * t).unwrap(), &at(63.0 * t)) < 1e-12);
            let s = t * t;
            let taper = square(1.0 - 0.3 * s, [11.0 * s, 0.0, 63.0 + 21.0 * t - 2.0 * s]);
            assert!(
                off(&held.at(0.75 + 0.25 * t).unwrap(), &taper) < 1e-11,
                "{t}"
            );
        }
        // the same loft the other way round
        let back = [tip, at(63.0), at(0.0)];
        let back = HeldSections::of(&back, &[0.0, 0.25, 1.0]).unwrap().unwrap();
        for step in 0..=20 {
            let v = f64::from(step) / 20.0;
            assert!(off(&held.at(v).unwrap(), &back.at(1.0 - v).unwrap()) < 1e-11);
        }
    }

    /// Between two runs of equal sections the loft leaves the first and meets the second with
    /// their slope, none in the size: half way it is of the mean size, and a quarter of the way
    /// `3/16 - 2/64 = 5/32` of the change is done.
    #[test]
    fn a_taper_between_two_runs_of_equal_sections() {
        let at = |scale: f64, z: f64| square(scale, [0.0, 0.0, z]);
        let sections = [at(1.0, 0.0), at(1.0, 9.0), at(0.6, 18.0), at(0.6, 27.0)];
        let along = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let held = HeldSections::of(&sections, &along).unwrap().unwrap();
        for (t, scale) in [
            (0.0, 1.0),
            (0.25, 1.0 - 0.4 * 5.0 / 32.0),
            (0.5, 0.8),
            (1.0, 0.6),
        ] {
            let there = held.at((1.0 + t) / 3.0).unwrap();
            assert!(off(&there, &at(scale, 9.0 + 9.0 * t)) < 1e-11, "{t}");
        }
        for (s, v) in sections.iter().zip(along) {
            assert!(off(&held.at(v).unwrap(), s) < 1e-11);
        }
    }

    /// Nothing is cut where no neighbours are equal, where all are (the one curve through them
    /// moves every point alike), or where equal sections are not neighbours.
    #[test]
    fn sections_with_nothing_to_hold() {
        let none = |sections: &[SectionPoints]| {
            let along: Vec<f64> = (0..sections.len()).map(|i| i as f64).collect();
            HeldSections::of(sections, &along).unwrap().is_none()
        };
        let at = |scale: f64, x: f64, z: f64| square(scale, [x, 0.0, z]);
        assert!(none(&[
            at(1.0, 0.0, 0.0),
            at(0.9, 0.0, 9.0),
            at(0.8, 0.0, 23.0)
        ]));
        assert!(none(&[
            at(1.0, 0.0, 0.0),
            at(1.0, 2.0, 9.0),
            at(1.0, 0.0, 23.0)
        ]));
        assert!(none(&[
            at(1.0, 0.0, 0.0),
            at(0.9, 0.0, 9.0),
            at(1.0, 0.0, 23.0)
        ]));
        assert!(!none(&[
            at(1.0, 0.0, 0.0),
            at(1.0, 2.0, 9.0),
            at(0.9, 0.0, 23.0)
        ]));
        // equal but for the rounding far from the origin
        let far = |z: f64| square(1.0, [1.0e5 + 0.1 * z, -3.0e5 + 0.3 * z, z]);
        assert!(!none(&[far(0.0), far(7.0), at(0.9, 1.0e5, 23.0)]));
        // the same corners, one weight not
        let mut heavier = at(1.0, 0.0, 9.0);
        heavier[0][0][3] = 1.5;
        assert!(none(&[at(1.0, 0.0, 0.0), heavier, at(0.8, 0.0, 23.0)]));
    }

    #[test]
    fn sections_that_do_not_pair_are_refused() {
        let a = square(1.0, [0.0; 3]);
        let mut short = a.clone();
        short.pop();
        assert!(HeldSections::of(&[a.clone(), short], &[0.0, 1.0]).is_err());
        assert!(HeldSections::of(&[a.clone(), a.clone()], &[0.0]).is_err());
        assert!(HeldSections::of(&[a], &[0.0]).is_err());
    }
}
