//! The end of a trimmed face's extreme search ([`super::face_directed_max_with`]) once it has
//! divided as many cells as it may: the cells left, the one with the greatest bound first.
//!
//! Not the fork's (#37200). The search takes its cells last first, so at its limit the cells
//! left are the first ones cut, still large, and each counts with its own bound: a dome that
//! touches its loop's plane was boxed 0.6 mm to 255 mm past it. Such a face reaches its cells
//! by touching the plane along a trim that runs across the cells: `S . dir` is level there to
//! first order, so no cell on the trim is monotone, and its control points pass the plane by a
//! part of the cell's size squared however finely it is cut.
//!
//! Two things settle it. The cell with the greatest bound is cut first, so the bounds left come
//! down together. And a cell within one span each way is bounded by the quadratic nearest its
//! control values ([`quadratic_max`]), which is exact where the surface only touches: what is
//! left is a part of the cell's size cubed.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use super::{
    cell_division, cell_outside_face, cell_patch, cell_sub_surface, patch_hull_max, patch_rises,
    round_up, unsolved_cell_top, CellSolve, SearchLimits, SetAside, OP_TIGHT,
};
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Vec3, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::math::gamma;
use crate::query::brep::LazyBrep;
use crate::surface::surface::Surface;
use crate::topology::FaceId;

/// How many boxes each way the face's trims are followed by here: a cell on a slanted trim's
/// own box, off the trim itself, is then seen to be off the face.
const TRIM_BOXES: f64 = 256.0;

/// A cell with the bound it is taken by.
struct Bounded {
    bound: f64,
    cell: Extent2d,
    depth: u32,
    /// Its subpatch; `None` when the cell has none, and `bound` is then [`unsolved_cell_top`]'s.
    patch: Option<BSplineSurface>,
}

impl Ord for Bounded {
    fn cmp(&self, other: &Self) -> Ordering {
        // (then by place, so that equal bounds are taken in one order)
        let place = |c: &Extent2d| (c.min().x, c.min().y);
        let ((x, y), (ox, oy)) = (place(&self.cell), place(&other.cell));
        self.bound
            .total_cmp(&other.bound)
            .then_with(|| ox.total_cmp(&x))
            .then_with(|| oy.total_cmp(&y))
    }
}

impl PartialOrd for Bounded {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Bounded {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Bounded {}

/// The face the cells are of, and how it is searched.
pub(super) struct Search<'a> {
    pub face: FaceId,
    pub surface: &'a Surface,
    pub dir: Vec3,
    /// How far the face's trim may lie from its edges.
    pub zone_tol: f64,
    /// How far a subpatch's control points may lie from their exact values.
    pub rounding: f64,
    pub limits: SearchLimits,
}

/// `best` raised to a bound on the greatest `S . dir` of the face over `cells`, as the search
/// before it decides a cell, save that the cell with the greatest bound is taken first and that
/// the search ends once no bound left is past `best` by more than the face's zone tolerance: the
/// greatest one left then counts, as it does at the cell limit. Monotone cells go to
/// `set_aside`, whose sides the caller holds.
///
/// # Errors
///
/// Those of the solves, the classifications and [`unsolved_cell_top`], and
/// [`crate::error::SolidError::Cancelled`].
pub(super) fn settle<'b>(
    k: &Kernel,
    lb: &mut LazyBrep<'b>,
    search: &Search<'_>,
    cells: Vec<(Extent2d, u32)>,
    mut best: f64,
    set_aside: &mut SetAside<'_>,
    solve: &mut CellSolve<'_, 'b>,
) -> Result<f64> {
    let &Search {
        face,
        surface,
        dir,
        zone_tol,
        rounding,
        limits,
    } = search;
    // (a surface closed in a way has no trims here: a loop may be stored a period away)
    let fine = match set_aside.trims {
        Some(_) => fine_trims(k, lb, face, &cells)?,
        None => None,
    };
    let trims = fine.as_deref().or(set_aside.trims);
    let mut heap = BinaryHeap::new();
    for (cell, depth) in cells {
        heap.push(bounded(k, lb, search, cell, depth)?);
    }
    let mut divided = 0usize;
    while let Some(Bounded {
        bound,
        cell,
        depth,
        patch,
    }) = heap.pop()
    {
        k.check_cancelled(OP_TIGHT)?;
        // Every cell left is bounded by this one's bound.
        if bound <= best + EFF_ZERO_SQRT {
            break;
        }
        if let Some(trims) = trims {
            if cell_outside_face(k, lb, face, trims, &cell, zone_tol)? {
                continue;
            }
        }
        if bound <= best + zone_tol || divided >= limits.max_cells {
            best = bound;
            break;
        }
        let Some(patch) = patch else {
            best = bound;
            continue;
        };
        let top = solve(lb, &cell_sub_surface(surface, patch.clone()), &cell, dir)?;
        best = best.max(top.face_top);
        if bound <= best + EFF_ZERO_SQRT {
            continue;
        }
        // The whole cell lies above every point of the face's boundary, and its solutions are
        // outside: it is outside.
        if top.outside
            && patch_hull_max(&patch, -dir).is_some_and(|l| -l - rounding > best + zone_tol)
        {
            continue;
        }
        let rises = patch_rises(&patch, dir, Some(rounding));
        if !rises.is_empty() {
            set_aside.cells.push((cell, rises));
            continue;
        }
        if depth >= limits.max_depth {
            best = bound;
            continue;
        }
        divided += 1;
        let (u0, v0, u1, v1) = (cell.min().x, cell.min().y, cell.max().x, cell.max().y);
        let (at_u, at_v) = cell_division(set_aside.knots_u, set_aside.knots_v, &cell);
        let halves = |lo: f64, hi: f64, at: Option<f64>| match at {
            Some(at) => [Some((lo, at)), Some((at, hi))],
            None => [Some((lo, hi)), None],
        };
        for (lo_v, hi_v) in halves(v0, v1, at_v).into_iter().flatten() {
            for (lo_u, hi_u) in halves(u0, u1, at_u).into_iter().flatten() {
                let part = Extent2d::from_bounds(lo_u, lo_v, hi_u, hi_v);
                heap.push(bounded(k, lb, search, part, depth + 1)?);
            }
        }
    }
    Ok(best)
}

/// The face's trims in boxes about a [`TRIM_BOXES`]th of the cells' box across; `None` when a
/// loop has none ([`crate::query::r#loop::trim_boxes`]).
fn fine_trims(
    k: &Kernel,
    lb: &LazyBrep<'_>,
    f: FaceId,
    cells: &[(Extent2d, u32)],
) -> Result<Option<Vec<[f64; 4]>>> {
    let b = lb.get();
    let reach = |pick: fn(&Extent2d) -> (f64, f64)| {
        let (lo, hi) = cells
            .iter()
            .map(|(c, _)| pick(c))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), (a, z)| {
                (l.min(a), h.max(z))
            });
        hi - lo
    };
    let fine =
        reach(|c| (c.min().x, c.max().x)).min(reach(|c| (c.min().y, c.max().y))) / TRIM_BOXES;
    let mut out = Vec::new();
    for l in crate::topology::face::p2::loops(b, f, false, None)? {
        match crate::query::r#loop::trim_boxes(k, b, l, fine)? {
            Some(boxes) => out.extend(boxes),
            None => return Ok(None),
        }
    }
    Ok((!out.is_empty()).then_some(out))
}

/// `cell` with the least bound known on `S . dir` over it.
fn bounded(
    k: &Kernel,
    lb: &LazyBrep<'_>,
    search: &Search<'_>,
    cell: Extent2d,
    depth: u32,
) -> Result<Bounded> {
    let (surface, dir) = (search.surface, search.dir);
    let patch = cell_patch(k, surface, &cell)?;
    let hull = patch.as_ref().and_then(|p| patch_hull_max(p, dir));
    let (bound, patch) = if let (Some(patch), Some(hull)) = (patch, hull) {
        let near = quadratic_max(&patch, dir).map_or(hull, |q| q.min(hull));
        (round_up(near + search.rounding), Some(patch))
    } else {
        let top = unsolved_cell_top(k, lb, search.face, surface, &cell, None, dir)?;
        (top, None)
    };
    Ok(Bounded {
        bound,
        cell,
        depth,
        patch,
    })
}

/// A bound on `S . dir` over `patch`, a polynomial patch of one span each way, by the quadratic
/// nearest its control values; `None` for any other patch.
///
/// A quadratic in a control point's place `(i, j)` is the control net of a quadratic `Q(u, v)`
/// over the patch (Bernstein's coefficients of `u` are `i/p`, those of `u^2`
/// `i(i - 1)/(p(p - 1))`). So `S . dir` is `Q` plus the patch of what is left of each control
/// value, and is at most the greatest of `Q` over the patch, in closed form, plus the greatest
/// of what is left. That holds for any quadratic; the least-squares one leaves the least.
fn quadratic_max(patch: &BSplineSurface, dir: Vec3) -> Option<f64> {
    let net = patch.control_point_net().ok()?;
    let (p, q) = (
        patch.degree(SurfParamType::U),
        patch.degree(SurfParamType::V),
    );
    let one = net.weights.first().copied().unwrap_or(1.0);
    if net.u_count != p + 1
        || net.v_count != q + 1
        || net.points.len() != net.u_count * net.v_count
        || !(one > 0.0 && net.weights.iter().all(|w| *w == one))
    {
        return None;
    }
    // On the net's places the constant, the first and the second discrete orthogonal
    // polynomial, each way: the least-squares factors come apart.
    let basis = |n: usize| {
        let middle = 0.5 * n as f64;
        let mean = (0..=n).map(|i| square(i as f64 - middle)).sum::<f64>() / (n + 1) as f64;
        move |i: usize| {
            let x = i as f64 - middle;
            [1.0, x, x * x - mean]
        }
    };
    let (along_u, along_v) = (basis(p), basis(q));
    let places = (0..=p).flat_map(|i| (0..=q).map(move |j| (i, j)));
    let values: Vec<(usize, usize, f64)> = places
        .zip(&net.points)
        .map(|((i, j), c)| (i, j, c.x * dir.x + c.y * dir.y + c.z * dir.z))
        .collect();
    let factor = |a: usize, b: usize| {
        let (mut sum, mut norm) = (0.0, 0.0);
        for &(i, j, value) in &values {
            let w = at(along_u(i), a) * at(along_v(j), b);
            sum += w * value;
            norm += w * w;
        }
        if norm > 0.0 {
            sum / norm
        } else {
            0.0
        }
    };
    let c = [
        factor(0, 0),
        factor(1, 0),
        factor(0, 1),
        factor(2, 0),
        factor(1, 1),
        factor(0, 2),
    ];
    let near = |i: usize, j: usize| {
        let ([_, u, uu], [_, v, vv]) = (along_u(i), along_v(j));
        c[0] + c[1] * u + c[2] * v + c[3] * uu + c[4] * u * v + c[5] * vv
    };
    let mut left = f64::NEG_INFINITY;
    let mut size = 0.0f64;
    for &(i, j, value) in &values {
        if value.is_nan() {
            return None;
        }
        left = left.max(value - near(i, j));
        size = size.max(value.abs());
    }
    // `Q` in the patch's own parameters: `i` is the net of `p u`, `i^2` that of
    // `p (p - 1) u^2 + p u`.
    let (pf, qf) = (p as f64, q as f64);
    let (mu, mv) = (0.5 * pf, 0.5 * qf);
    let (cu, cv) = (at(along_u(0), 2), at(along_v(0), 2));
    let quadratic = [
        c[0] - c[1] * mu - c[2] * mv + c[3] * cu + c[4] * mu * mv + c[5] * cv,
        pf * (c[1] + c[3] * (1.0 - 2.0 * mu) - c[4] * mv),
        qf * (c[2] + c[5] * (1.0 - 2.0 * mv) - c[4] * mu),
        c[3] * pf * (pf - 1.0),
        c[4] * pf * qf,
        c[5] * qf * (qf - 1.0),
    ];
    // (each factor is a mean of the control values with weights of at most a few units, and `Q`
    // a sum of a few of their products: rounding of a few hundred units of the largest)
    let slack = gamma(1024) * size;
    let bound = round_up(greatest_on_square(quadratic) + left + slack);
    bound.is_finite().then_some(bound)
}

/// `x` kept within 0 and 1.
fn unit(x: f64) -> f64 {
    x.clamp(0.0, 1.0)
}

fn square(x: f64) -> f64 {
    x * x
}

fn at(row: [f64; 3], i: usize) -> f64 {
    row.get(i).copied().unwrap_or(f64::NAN)
}

/// The greatest `c0 + c1 u + c2 v + c3 u^2 + c4 u v + c5 v^2` over the unit square: at a corner,
/// at a side's own peak, or at the peak inside.
fn greatest_on_square([c0, c1, c2, c3, c4, c5]: [f64; 6]) -> f64 {
    let value = |u: f64, v: f64| c0 + c1 * u + c2 * v + c3 * u * u + c4 * u * v + c5 * v * v;
    // The greatest of a side `a + b t + c t^2` is at an end or, `c` negative, at its peak.
    let peak = |b: f64, c: f64| {
        if c < 0.0 {
            unit(-0.5 * b / c)
        } else {
            0.0
        }
    };
    let mut top = f64::NEG_INFINITY;
    for end in [0.0, 1.0] {
        top = top
            .max(value(end, 0.0))
            .max(value(end, 1.0))
            .max(value(end, peak(c2 + c4 * end, c5)))
            .max(value(peak(c1 + c4 * end, c3), end));
    }
    let bend = 4.0 * c3 * c5 - c4 * c4;
    if c3 < 0.0 && bend > 0.0 {
        let (u, v) = (
            (c4 * c2 - 2.0 * c5 * c1) / bend,
            (c4 * c1 - 2.0 * c3 * c2) / bend,
        );
        top = top.max(value(unit(u), unit(v)));
    }
    top
}

#[cfg(test)]
#[path = "greatest_first_tests.rs"]
mod tests;
