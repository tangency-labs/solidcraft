//! Whether the edges to be moved are only a part of one curve ([`parts_a_curve`]). A curve that is
//! one where it was drawn can bound a face in several edges: an ellipse in its four quarters, a
//! spline in its spans, a circle imported in arcs. Moved alone, such a piece leaves the others
//! where they were, and the face comes out lopsided.
//!
//! Nothing in a face says which of its edges were one curve, so it is read from the two edges at a
//! corner they run on smoothly at, by how they bend across the surface (their geodesic curvature;
//! on a plane the curvature, with its side):
//! - edges that bend alike either side of the corner are pieces of one curve;
//! - a straight edge is no piece of a curved one, however gently that starts (a side beside a
//!   corner of continuous curvature);
//! - on a plane, so are two whose bend changes along each, though it jumps at the corner: a spline
//!   of degree 2, or one with a tangent moved by hand, has such joints, and two curves drawn apart
//!   that meet so cannot be told from it. A line and an arc bend evenly, so a jump there says two
//!   edges. So it does on a curved surface, where their images may both bend unevenly.
//!
//! The bend along an edge is read at the ends and quarters of its knot spans ([`pieces_of`]).

use crate::error::{native_failure, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::surface::Surface;

use super::super::curved::normal_at;
use super::crossings::pieces_of;
use super::{Use, OP, SMOOTH};

/// How far apart two bends may be, as a part of the larger, and be the same: an edge that is itself
/// an offset within a tolerance, or was imported from rounded numbers, bends a little off its curve.
const SAME_BEND: f64 = 0.02;

/// How an edge bends across the surface, to the left of its loop about the surface's normal.
struct Bends {
    /// At its start and its end, as the loop runs.
    ends: [f64; 2],
    /// Its least and its greatest.
    least: f64,
    greatest: f64,
    /// It leaves a straight run by no more than the tolerance over its whole length.
    flat: bool,
}

impl Bends {
    /// The tightest, to either side.
    fn most(&self) -> f64 {
        self.greatest.abs().max(self.least.abs())
    }

    /// Whether it changes along the edge (an arc's does not).
    fn varies(&self) -> bool {
        self.greatest - self.least > SAME_BEND * self.most()
    }
}

/// How `u` bends across `surf` (whose box is `dom`); about `normal` where that is one all over (a
/// plane's). `None` where it has no tangent, or the surface no normal, at one of its ends.
fn bends(
    k: &Kernel,
    (surf, dom): (&Surface, &Extent2d),
    normal: Option<Vec3>,
    u: &Use,
    tol: f64,
) -> Result<Option<Bends>> {
    let (lo, hi) = (u.interval.min(), u.interval.max());
    let mut long = 0.0;
    let mut before: Option<Point3> = None;
    // at the ends of its curve's interval
    let (mut first, mut last) = (None, None);
    let (mut least, mut greatest) = (f64::INFINITY, f64::NEG_INFINITY);
    for t in pieces_of(k, &u.curve, &u.interval)? {
        let d = u.curve.evaluate(k, t, 2, t >= hi, false)?;
        let (Some(&p), Some(&d1), Some(&d2)) = (d.first(), d.get(1), d.get(2)) else {
            return Err(SolidError::invalid_input(OP, "an edge without derivatives"));
        };
        if let Some(q) = before.replace(p) {
            long += (p - q).length();
        }
        let speed = d1.length();
        let up = match normal {
            Some(n) => Some(n),
            None => native_failure(normal_at(k, surf, dom, p))?,
        };
        let Some(up) = up.filter(|_| speed > 0.0) else {
            continue;
        };
        let to_left = up.cross(d1).dot(d2) / (speed * speed * speed);
        let bend = if u.same { to_left } else { -to_left };
        least = least.min(bend);
        greatest = greatest.max(bend);
        if t <= lo {
            first = Some(bend);
        }
        if t >= hi {
            last = Some(bend);
        }
    }
    let (Some(first), Some(last)) = (first, last) else {
        return Ok(None);
    };
    let mut out = Bends {
        ends: if u.same { [first, last] } else { [last, first] },
        least,
        greatest,
        flat: false,
    };
    // a curve that bends by no more than `b` rises from its chord by at most `b` long^2 / 8
    out.flat = out.most() * long * long <= 8.0 * tol;
    Ok(Some(out))
}

/// Whether `a` and `b`, which follows it in its loop, are pieces of one curve (module docs).
fn one_curve(
    k: &Kernel,
    (surf, dom): (&Surface, &Extent2d),
    plane: bool,
    (a, b): (&Use, &Use),
    tol: f64,
) -> Result<bool> {
    let (on, off) = (a.direction(k, true)?, b.direction(k, false)?);
    if on.dot(off) <= 0.0 || on.cross(off).length() > SMOOTH {
        return Ok(false);
    }
    let normal = if plane {
        Some(normal_at(k, surf, dom, b.start(k)?)?)
    } else {
        None
    };
    let (Some(a), Some(b)) = (
        bends(k, (surf, dom), normal, a, tol)?,
        bends(k, (surf, dom), normal, b, tol)?,
    ) else {
        return Ok(false);
    };
    let most = a.most().max(b.most());
    // a side split in two runs straight on ([`super::bends_along`] tells of it); one straight edge
    // is none of a curve's pieces, where a short piece of an arc, as flat, bends as the rest does
    let straight = |e: &Bends| e.flat && e.most() <= SAME_BEND * most;
    if (a.flat && b.flat) || straight(&a) || straight(&b) {
        return Ok(false);
    }
    let ([_, here], [there, _]) = (a.ends, b.ends);
    // where a curve turns from one side to the other both are next to nothing: against its bends
    let of = here.abs().max(there.abs()).max(SAME_BEND * most);
    Ok((here - there).abs() <= SAME_BEND * of || (plane && a.varies() && b.varies()))
}

/// Whether the `m` edges of the loop `uses` from place `at` on, which are to move, end within a
/// curve that is one with the edge next to them (module docs): it would be parted. `surf` is the
/// face's surface, a `plane` or not, and `dom` its box.
///
/// # Errors
///
/// Those of the curves' evaluators, of an edge without a tangent where it ends and of a plane
/// without a normal.
pub(super) fn parts_a_curve(
    k: &Kernel,
    (surf, dom): (&Surface, &Extent2d),
    plane: bool,
    uses: &[Use],
    (at, m): (usize, usize),
    tol: f64,
) -> Result<bool> {
    let n = uses.len();
    if m >= n {
        return Ok(false);
    }
    let from_run = |i: usize| uses.iter().cycle().nth(at.saturating_add(i));
    for (a, b) in [(m.saturating_sub(1), m), (n.saturating_sub(1), 0)] {
        if let (Some(a), Some(b)) = (from_run(a), from_run(b)) {
            if one_curve(k, (surf, dom), plane, (a, b), tol)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
