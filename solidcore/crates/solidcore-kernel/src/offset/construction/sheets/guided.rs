//! The offset of a sheet by a distance that runs along a curved guide (solidcraft#40206):
//! [`DistanceByGuide`] on one face, in the certificate of [`super::varying`].
//!
//! Upstream: none (not in SMLib).
//!
//! The distance is no polynomial of the parameters, so on each patch the certificate reads a
//! polynomial in its place ([`Guided::on`]): the one of degree [`MODEL`] each way through the
//! distance at the patch's Chebyshev-Lobatto points. How far it is from the distance is measured
//! between those points, where the error of such an interpolation is largest, and
//! [`super::SAMPLED_BOUND_FACTOR`] times that is carried as the coefficients' own error through
//! every later bound. So the net's distance from the surface moved by that polynomial is proved,
//! and the polynomial's from the guide's distance is measured. It drops with the sixth power of a
//! patch's size, and the net's with the fourth, so it does not decide how fine the net is.
//!
//! [`prove_guided`] first covers the face with boxes of its parameters on which the guide's
//! nearest point is known to be one ([`Guide::feet`]); a face with a point where it is not is
//! refused with that point. Then, on the same boxes, it certifies the offset regular. Off the face
//! neither is asked: the surface under a trimmed face can reach over the guide's centre of
//! curvature though the face does not, and a net patch that meets none of the boxes is not judged
//! ([`Guided::is_off`]).
//!
//! Deviations: no upstream counterpart.
//!
//! [`Guide::feet`]: crate::offset::construction::distance_by_guide::Guide::feet

use super::varying::{regularity_forms, wall_at, Distance, OnPatch};
use super::{
    eval3, invalid, local, offset_net, patches_in, restrict_patch, witness_net, Bernstein2,
    Binomials, Bounded, CertifiedOffset, FaceRegion, Geometry, Judge, Patch, Piece, Place, Reach,
    RegularityForms, SAMPLED_BOUND_FACTOR, WITHIN_SLACK,
};
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::nurbs::math::gamma;
use crate::nurbs::srf_basic::Surface as Nurb;
use crate::offset::construction::distance_by_guide::{Cell, DistanceByGuide, Run, Unclear};

const OP: &str = "offset::construction::sheets::guided";

/// The degree of the polynomial that stands for the distance on a patch, and its points per
/// direction.
const MODEL: usize = 5;
const NODES: usize = MODEL + 1;
/// The Chebyshev-Lobatto points `(1 - cos(i pi / 5)) / 2`.
const AT: [f64; NODES] = [
    0.0,
    0.095_491_502_812_526_29,
    0.345_491_502_812_526_3,
    0.654_508_497_187_473_7,
    0.904_508_497_187_473_7,
    1.0,
];
/// Where the model is measured: the ends, and the middles between the points.
const BETWEEN: [f64; NODES + 1] = [
    0.0,
    0.047_745_751_406_263_14,
    0.220_491_502_812_526_3,
    0.5,
    0.779_508_497_187_473_7,
    0.952_254_248_593_736_9,
    1.0,
];

/// The most refinement rounds of a net: more than [`super::MAX_ROUNDS`], as next to the face the
/// distance is smooth only near it, which takes a few rounds of its own.
pub(super) const GUIDED_ROUNDS: usize = 20;
/// The most boxes [`prove_guided`] looks at in each of its two passes.
const MOST_BOXES: usize = 40_000;
/// How often a box is quartered.
const DEEPEST: usize = 26;
/// How often a box that strays from its run's part of space is quartered to follow the
/// face's boundary.
const ALONG_BOUNDARY: usize = 6;
/// How far, in tolerances, a point of a face may lie past its run: the faces are cut to within
/// the tolerance.
const PAST_RUN: f64 = 64.0;

/// The distance of one run along a guide on one face.
#[derive(Debug, Clone)]
pub struct Guided<'a> {
    course: &'a DistanceByGuide,
    run: &'a Run,
    /// Boxes of the surface's parameters that hold the face.
    held: Vec<[f64; 4]>,
    /// From the values at [`AT`] to the Bernstein coefficients.
    to_bernstein: [[f64; NODES]; NODES],
}

/// What [`prove_guided`] finds.
#[derive(Debug, Clone)]
pub enum Proved<'a> {
    /// The guide's nearest point is one for every point of the face, and the offset is regular.
    Regular(Box<Guided<'a>>),
    /// The distance is the same all over the face; whether that offset is regular is not looked
    /// at.
    Constant(f64),
    /// At the point `at` of the face, or as near as the search tells, the nearest point of the
    /// guide is not one, or its centre of curvature is there.
    Unclear {
        /// Which of the two.
        why: Unclear,
        /// The point.
        at: [f64; 3],
    },
    /// The offset folds at the point `at`: the distance there is past the radius of curvature
    /// `largest`.
    Folds {
        /// The distance there.
        distance: f64,
        /// The radius.
        largest: f64,
        /// The point.
        at: Option<[f64; 3]>,
    },
    /// Neither is decided.
    NotCertified,
}

/// The matrix that takes values at [`AT`] to the coefficients of the Bernstein polynomial of
/// degree [`MODEL`] through them: the inverse of the basis there, by elimination with pivots.
fn to_bernstein(b: &Binomials) -> Result<[[f64; NODES]; NODES]> {
    let basis = |t: f64, i: usize| {
        let ones = |x: f64, n: usize| (0..n).fold(1.0, |p, _| p * x);
        b.get(MODEL, i) * ones(t, i) * ones(1.0 - t, MODEL - i)
    };
    let mut rows: Vec<(Vec<f64>, Vec<f64>)> = AT
        .iter()
        .enumerate()
        .map(|(k, &t)| {
            let one = |i: usize| if i == k { 1.0 } else { 0.0 };
            (
                (0..NODES).map(|i| basis(t, i)).collect(),
                (0..NODES).map(one).collect(),
            )
        })
        .collect();
    let lost = || invalid("a basis with no inverse");
    let mut done: Vec<(Vec<f64>, Vec<f64>)> = Vec::new();
    for column in 0..NODES {
        let size = |row: &(Vec<f64>, Vec<f64>)| row.0.get(column).map_or(0.0, |x| x.abs());
        let pivot = (0..rows.len())
            .max_by(|&i, &j| {
                let of = |i: usize| rows.get(i).map_or(0.0, size);
                of(i).total_cmp(&of(j))
            })
            .ok_or_else(lost)?;
        let (mut left, mut right) = rows.swap_remove(pivot);
        let p = left.get(column).copied().ok_or_else(lost)?;
        for x in left.iter_mut().chain(right.iter_mut()) {
            *x /= p;
        }
        for (l, r) in rows.iter_mut().chain(done.iter_mut()) {
            let f = l.get(column).copied().ok_or_else(lost)?;
            for (x, y) in l.iter_mut().zip(&left) {
                *x -= f * y;
            }
            for (x, y) in r.iter_mut().zip(&right) {
                *x -= f * y;
            }
        }
        done.push((left, right));
    }
    let mut out = [[0.0; NODES]; NODES];
    for (to, (_, from)) in out.iter_mut().zip(&done) {
        for (x, y) in to.iter_mut().zip(from) {
            if !y.is_finite() {
                return Err(lost());
            }
            *x = *y;
        }
    }
    Ok(out)
}

/// The point of `patch` at `(s, t)` of its own square.
fn point_on(patch: &Patch, s: f64, t: f64) -> Vec3 {
    let w = patch.w.as_ref().map_or(1.0, |w| w.eval(s, t));
    eval3(&patch.p, s, t) * (1.0 / w)
}

impl Guided<'_> {
    pub(super) fn at(&self, x: Vec3) -> f64 {
        self.course.on_run(self.run, x)
    }

    pub(super) fn reach(&self) -> f64 {
        self.course.stations().largest()
    }

    /// Whether the box `[u0, u1, v0, v1]` holds no point of the face.
    pub(super) fn is_off(&self, [u0, u1, v0, v1]: [f64; 4]) -> bool {
        !self
            .held
            .iter()
            .any(|&[a, b, c, e]| u0 < b && a < u1 && v0 < e && c < v1)
    }

    /// The distance on `patch`, as the certificate reads it.
    pub(super) fn on(&self, patch: &Patch, b: &Binomials) -> Result<OnPatch> {
        let at = |s: f64, t: f64| self.at(point_on(patch, s, t));
        // the coefficients along v of each row of values, then along u
        let along = |values: &[f64; NODES]| -> [f64; NODES] {
            self.to_bernstein.map(|row| {
                row.iter()
                    .zip(values)
                    .fold(0.0, |sum, (m, v)| m.mul_add(*v, sum))
            })
        };
        let rows: [[f64; NODES]; NODES] = AT.map(|s| along(&AT.map(|t| at(s, t))));
        let mut coefficients = [[0.0; NODES]; NODES];
        for j in 0..NODES {
            let column = rows
                .each_ref()
                .map(|row| row.get(j).copied().unwrap_or(f64::NAN));
            for (row, c) in coefficients.iter_mut().zip(along(&column)) {
                if let Some(slot) = row.get_mut(j) {
                    *slot = c;
                }
            }
        }
        let f = Bernstein2::new(
            MODEL,
            MODEL,
            coefficients.iter().flatten().copied().collect(),
        )?;
        let mut worst = 0.0_f64;
        for s in BETWEEN {
            for t in BETWEEN {
                let gap = (f.eval(s, t) - at(s, t)).abs();
                if !gap.is_finite() {
                    return Err(invalid("a distance that is not finite"));
                }
                worst = worst.max(gap);
            }
        }
        // the matrix' entries are below 40 in size, and each coefficient sums 36 products
        let rounding = gamma(64) * 64.0 * f.max_abs_coefficient();
        let model = Bounded {
            f,
            err: SAMPLED_BOUND_FACTOR.mul_add(worst, rounding),
        };
        let w = patch.w.clone().map(Bounded::exact);
        let delta = match &w {
            Some(w) => model.mul(w, b)?,
            None => model,
        };
        Ok(OnPatch { delta, w, m: 1 })
    }
}

/// A box of the search, with the cells of the guide that can hold its feet.
struct Held {
    piece: usize,
    range: [f64; 4],
    depth: usize,
    inside: bool,
    cells: Vec<Cell>,
}

/// A piece of the surface with what its boxes read.
struct Spanned {
    piece: Piece,
    one: RegularityForms,
    geometry: Geometry,
    scale: f64,
}

impl Spanned {
    /// `range` in the span's own square, widened by the map's rounding.
    fn within(&self, [u0, u1, v0, v1]: [f64; 4]) -> [f64; 4] {
        let (s0, t0) = local(self.piece.span.range, u0, v0);
        let (s1, t1) = local(self.piece.span.range, u1, v1);
        let (less, more) = (
            |x: f64| (x - WITHIN_SLACK).max(0.0),
            |x: f64| (x + WITHIN_SLACK).min(1.0),
        );
        [less(s0), more(s1), less(t0), more(t1)]
    }

    fn point(&self, [u, v]: [f64; 2]) -> Vec3 {
        let (s, t) = local(self.piece.span.range, u, v);
        point_on(&self.piece.span, s, t)
    }

    fn reach(&self, range: [f64; 4]) -> Reach {
        let within = self.within(range);
        let x2 = super::restricted(&self.one.x2, within);
        let mut reach = self.geometry.restricted(within).reach(&x2, self.scale);
        if self.one.pole_factored {
            reach.stretch = 0.0;
        }
        reach
    }
}

/// Where `range` lies against the face, `reach` made only where the trims do not tell.
fn placed_on(face: &dyn FaceRegion, spanned: &Spanned, range: [f64; 4]) -> Place {
    match face.place(range, &Reach::NONE) {
        Place::Unknown if face.needs_reach() => face.place(range, &spanned.reach(range)),
        place => place,
    }
}

fn middle([u0, u1, v0, v1]: [f64; 4]) -> [f64; 2] {
    [0.5 * (u0 + u1), 0.5 * (v0 + v1)]
}

fn quarters(range: [f64; 4]) -> Option<[[f64; 4]; 4]> {
    let ([u0, u1, v0, v1], [u, v]) = (range, middle(range));
    (u0 < u && u < u1 && v0 < v && v < v1).then_some([
        [u0, u, v0, v],
        [u, u1, v0, v],
        [u0, u, v, v1],
        [u, u1, v, v1],
    ])
}

/// The parts of `held` on the face, `None` where its box cannot be parted.
fn parted(held: &Held, spanned: &Spanned, face: &dyn FaceRegion) -> Option<Vec<Held>> {
    let quarters = quarters(held.range).filter(|_| held.depth < DEEPEST)?;
    let part = |range: [f64; 4]| {
        let inside = held.inside
            || match placed_on(face, spanned, range) {
                Place::Outside => return None,
                Place::Inside => true,
                Place::Unknown => false,
            };
        Some(Held {
            piece: held.piece,
            range,
            depth: held.depth + 1,
            inside,
            cells: held.cells.clone(),
        })
    };
    Some(quarters.into_iter().filter_map(part).collect())
}

/// Whether the offset of the face `face` of `s` (over its parameter box `uv_box`) by the distance
/// `course` gives is regular, with what [`certified_offset_guided`] needs of it. The face lies on
/// one run of the course: a caller cuts it at [`DistanceByGuide::planes`] first, to within `tol`.
///
/// # Errors
///
/// A cancel; those of the Bezier decomposition and the Bernstein products.
pub fn prove_guided<'a>(
    k: &Kernel,
    s: &Nurb,
    course: &'a DistanceByGuide,
    uv_box: [f64; 4],
    face: &dyn FaceRegion,
    tol: f64,
) -> Result<Proved<'a>> {
    let b = Binomials::new();
    let spanned: Vec<Spanned> = patches_in(s, Some(uv_box))?
        .into_iter()
        .map(|piece| {
            let [u0, u1, v0, v1] = piece.span.range;
            Ok(Spanned {
                one: RegularityForms::new(&piece.span, 1.0, &b)?,
                geometry: Geometry::of(&piece.span, &b)?,
                scale: (u1 - u0).max(v1 - v0),
                piece,
            })
        })
        .collect::<Result<_>>()?;
    let (mut held, positions) = match clear(k, course, &spanned, face)? {
        Ok(found) => found,
        Err((why, at)) => {
            return Ok(Proved::Unclear {
                why,
                at: [at.x, at.y, at.z],
            })
        }
    };
    let Some(run) = course.run_of(&positions) else {
        return Ok(Proved::NotCertified);
    };
    if positions
        .iter()
        .any(|&p| course.outside(run, p) > PAST_RUN * tol)
    {
        return Ok(Proved::NotCertified);
    }
    if let Some(d) = run.constant() {
        return Ok(Proved::Constant(d));
    }
    held = along_boundary(course, run, held, &spanned, face);
    let guided = Guided {
        course,
        run,
        held: held.iter().map(|h| h.range).collect(),
        to_bernstein: to_bernstein(&b)?,
    };
    let distance = Distance::Guided(&guided);
    let net = witness_net(s).ok();
    let mut examined = 0usize;
    while let Some(h) = held.pop() {
        k.check_cancelled(OP)?;
        examined += 1;
        let Some(spanned) = spanned.get(h.piece) else {
            return Err(invalid("a box of no piece"));
        };
        let within = spanned.within(h.range);
        let on = guided.on(&restrict_patch(&spanned.piece.span, h.range), &b)?;
        if regularity_forms(&spanned.one.restricted(within), on, &b)?.certified(&b)? {
            continue;
        }
        let at = middle(h.range);
        let [u, v] = at;
        if net.as_ref().is_some_and(|n| distance.folds_at(n, u, v))
            && (h.inside || face.contains(u, v))
        {
            let x = spanned.point(at);
            let d = guided.at(x);
            let region: Vec<(Piece, bool)> = vec![(spanned.piece.clone(), false)];
            let largest = wall_at(&region, d.signum(), at);
            return Ok(if largest.is_finite() {
                Proved::Folds {
                    distance: d,
                    largest,
                    at: Some([x.x, x.y, x.z]),
                }
            } else {
                Proved::NotCertified
            });
        }
        match parted(&h, spanned, face).filter(|_| examined < MOST_BOXES) {
            Some(parts) => held.extend(parts),
            None => return Ok(Proved::NotCertified),
        }
    }
    Ok(Proved::Regular(Box::new(guided)))
}

/// Boxes that hold the face, on each of which the guide's nearest point is one, and the positions
/// of points of the face; or the point where it is not one.
type Cleared = core::result::Result<(Vec<Held>, Vec<f64>), (Unclear, Vec3)>;

fn clear(
    k: &Kernel,
    course: &DistanceByGuide,
    spanned: &[Spanned],
    face: &dyn FaceRegion,
) -> Result<Cleared> {
    let guide = course.guide();
    let mut stack: Vec<Held> = Vec::new();
    for (piece, one) in spanned.iter().enumerate() {
        let range = one.piece.range;
        let inside = match placed_on(face, one, range) {
            Place::Outside => continue,
            place => place == Place::Inside,
        };
        stack.push(Held {
            piece,
            range,
            depth: 0,
            inside,
            cells: guide.cells().to_vec(),
        });
    }
    let mut kept: Vec<Held> = Vec::new();
    let mut positions: Vec<f64> = Vec::new();
    let mut examined = 0usize;
    while let Some(mut h) = stack.pop() {
        k.check_cancelled(OP)?;
        examined += 1;
        let Some(one) = spanned.get(h.piece) else {
            return Err(invalid("a box of no piece"));
        };
        let feet = match one.reach(h.range).hull {
            Some([x0, x1, y0, y1, z0, z1]) => {
                let (lo, hi) = (Vec3::new(x0, y0, z0), Vec3::new(x1, y1, z1));
                guide.feet((lo + hi) * 0.5, 0.5 * (hi - lo).length(), &h.cells)
            }
            None => Err(Unclear::Jumps),
        };
        let at = middle(h.range);
        let [u, v] = at;
        let x = one.point(at);
        match feet {
            Ok(cells) => {
                h.cells = cells;
                if h.inside || face.contains(u, v) {
                    positions.push(guide.position(x));
                }
                kept.push(h);
            }
            Err(why) => {
                if let Err(why) = guide.feet(x, 0.0, &h.cells) {
                    if h.inside || face.contains(u, v) {
                        return Ok(Err((why, x)));
                    }
                }
                match parted(&h, one, face).filter(|_| examined < MOST_BOXES) {
                    Some(parts) => stack.extend(parts),
                    None => return Ok(Err((why, x))),
                }
            }
        }
    }
    // a face too thin for a box's middle to lie on it: finer boxes, to find a point of it
    let mut finer: Vec<([f64; 4], usize)> = Vec::new();
    if positions.is_empty() {
        finer.extend(kept.iter().map(|h| (h.range, h.piece)));
    }
    let mut next = 0;
    while let Some(&(range, piece)) = finer.get(next).filter(|_| next < MOST_BOXES) {
        k.check_cancelled(OP)?;
        next += 1;
        let at = middle(range);
        let [u, v] = at;
        if face.contains(u, v) {
            positions.extend(spanned.get(piece).map(|one| guide.position(one.point(at))));
            break;
        }
        finer.extend(quarters(range).into_iter().flatten().map(|r| (r, piece)));
    }
    Ok(Ok((kept, positions)))
}

/// `held` with the boxes in which a point strays ([`DistanceByGuide::strays`]) quartered along the
/// face's boundary, so that little of the surface off the face is left in them: past the run and
/// towards the guide's centre of curvature the distance is smooth only near.
fn along_boundary(
    course: &DistanceByGuide,
    run: &Run,
    held: Vec<Held>,
    spanned: &[Spanned],
    face: &dyn FaceRegion,
) -> Vec<Held> {
    let mut stack: Vec<(Held, usize)> = held.into_iter().map(|h| (h, 0)).collect();
    let mut out = Vec::new();
    while let Some((h, quartered)) = stack.pop() {
        let one = spanned.get(h.piece);
        let strays = |one: &Spanned| {
            let [u0, u1, v0, v1] = h.range;
            [[u0, v0], [u1, v0], [u0, v1], [u1, v1], middle(h.range)]
                .iter()
                .any(|&at| course.strays(run, one.point(at)))
        };
        let parts = one
            .filter(|one| !h.inside && quartered < ALONG_BOUNDARY && strays(one))
            .and_then(|one| parted(&h, one, face));
        match parts {
            Some(parts) => stack.extend(parts.into_iter().map(|h| (h, quartered + 1))),
            None => out.push(h),
        }
    }
    out
}

/// The offset of `s` by `guided`'s distance, within `tol` of it at every parameter of the face,
/// so far as the distance itself is measured (the module says how). Off the face the surface goes
/// on as the net's knots there leave it.
///
/// # Errors
///
/// Those of [`super::certified_offset`].
pub fn certified_offset_guided(
    k: &Kernel,
    s: &Nurb,
    guided: &Guided<'_>,
    tol: f64,
) -> Result<CertifiedOffset> {
    offset_net(k, s, Distance::Guided(guided), tol, Judge::Proved, false)?
        .ok_or_else(|| invalid("an unbudgeted net"))
}

#[cfg(test)]
#[path = "guided_tests.rs"]
mod tests;
