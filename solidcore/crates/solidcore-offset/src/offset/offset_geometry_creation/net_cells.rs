//! Conservative rejection of tensor-product knot cells using their actual homogeneous controls.
//! Strict inequalities alone remove cells. Every retained cell is passed on to the native solver.
use crate::blend::fillet_section::interval::Ivl;
use crate::curve::curve::p2::{Curve, CurveKind};
use crate::error::{nurbs::NurbsFailure, Failure};
use crate::geom::solution_array::{SolutionArray, SolutionObject, SolutionType};
use crate::geom::{extent1d::Extent1d, extent2d::Extent2d};
use crate::math::{Point2, EFF_ZERO};
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm};
use crate::nurbs::math::{CPoint, NOW, NOZ};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::{kernel::Kernel, Result};
use solidcore_kernel::sort::SliceSort as _;

const MAX_CELLS: usize = 64;
// This optional broad phase keeps at most one MiB of row masks before it
// falls back to the existing complete solve.
const MAX_CONTROL_ROWS_BYTES: usize = 1 << 20;
const MIN_CELL_COUNT: usize = 256;
const OP: &str = "offset::thread_trim_cells";

fn separating_sides(c: CPoint, bounds: [Ivl; 3]) -> Option<u8> {
    let w = if c.w == NOW { 1. } else { c.w };
    if !w.is_finite() || w <= 0. || c.z == NOZ {
        return None;
    }
    let mut mask = 0;
    for (i, (v, range)) in [c.x, c.y, c.z].into_iter().zip(bounds).enumerate() {
        if !v.is_finite() {
            return None;
        }
        let hull = range * Ivl::from(w);
        if v < hull.lo {
            mask |= 1 << (2 * i);
        }
        if v > hull.hi {
            mask |= 2 << (2 * i);
        }
    }
    Some(mask)
}

#[derive(Debug)]
struct Kept {
    cells: Vec<([f64; 4], [usize; 2])>,
    total: usize,
}

fn net_prune(
    k: &Kernel,
    s: &Surface,
    curve: &Curve,
    uv: Extent2d,
    iv: Extent1d,
    zone: f64,
) -> Option<Result<Kept>> {
    let shape = match curve.certified_bounding_box(k, &iv) {
        Ok(Some(shape)) => shape,
        Err(error) if error.is_unported_or_cancelled() => return Some(Err(error)),
        Ok(None) | Err(_) => return None,
    };
    let low = shape.min();
    let high = shape.max();
    let zone = Ivl::new(-zone, zone);
    let bounds = [
        Ivl::new(low.x, high.x) + zone,
        Ivl::new(low.y, high.y) + zone,
        Ivl::new(low.z, high.z) + zone,
    ];
    if !bounds.iter().all(|v| v.is_finite()) {
        return None;
    }
    let SurfaceKind::BSpline(surface) = s.kind() else {
        return None;
    };
    select_cells(k, surface, uv, bounds, MAX_CELLS)
}
fn valid_knots(knots: &[f64], degree: usize, points: usize) -> bool {
    degree > 0
        && degree < points
        && points.checked_add(degree).and_then(|n| n.checked_add(1)) == Some(knots.len())
        && knots.iter().all(|t| t.is_finite())
        && knots.iter().zip(knots.iter().skip(1)).all(|(a, b)| a <= b)
}

/// A B-spline cell reads exactly the most recent degree+1 rows. Classify each
/// positive homogeneous control once and recycle the oldest row as it leaves
/// that window. Each surviving knot rectangle still goes to the existing solver.
fn select_cells(
    k: &Kernel,
    surface: &BSplineSurface,
    uv: Extent2d,
    bounds: [Ivl; 3],
    limit: usize,
) -> Option<Result<Kept>> {
    if surface.form() == BSplineSurfaceForm::Polynomial {
        return None;
    }
    let net = surface.gw_nurb()?;
    let (p, q) = net.degrees();
    let rows = net.n().checked_add(1)?;
    let cols = net.m().checked_add(1)?;
    let uk = net.u_knots();
    let vk = net.v_knots();
    if !valid_knots(uk, p, rows) || !valid_knots(vk, q, cols) {
        return None;
    }
    let (lo, hi) = (uv.min(), uv.max());
    if !(*uk.get(p)? <= lo.x
        && lo.x < hi.x
        && hi.x <= *uk.get(rows)?
        && *vk.get(q)? <= lo.y
        && lo.y < hi.y
        && hi.y <= *vk.get(cols)?)
    {
        return None;
    }
    let height = p.checked_add(1)?;
    let length = height.checked_mul(cols)?;
    if length > MAX_CONTROL_ROWS_BYTES {
        return None;
    }
    let mut buffer = Vec::new();
    if buffer.try_reserve_exact(length).is_err() {
        return Some(Err(Failure::new(OP, NurbsFailure::Memory).into_error()));
    }
    buffer.resize(length, 0u8);
    let mut kept = Kept {
        cells: Vec::new(),
        total: 0,
    };
    let mut visited = 0;
    for (i, (row, (&left, &right))) in net
        .rows()
        .take(rows)
        .zip(uk.iter().zip(uk.iter().skip(1)))
        .enumerate()
    {
        if let Err(error) = k.check_cancelled(OP) {
            return Some(Err(error));
        }
        let start = i.checked_rem(height)?.checked_mul(cols)?;
        for (result, &point) in buffer
            .get_mut(start..start + cols)?
            .iter_mut()
            .zip(row.get(..cols)?)
        {
            *result = separating_sides(point, bounds)?;
        }
        visited += 1;
        if i < p {
            continue;
        }
        let u0 = left.max(lo.x);
        let u1 = right.min(hi.x);
        if u1 <= u0 {
            continue;
        }
        for (j, (&bottom, &top)) in vk
            .iter()
            .zip(vk.iter().skip(1))
            .take(cols)
            .enumerate()
            .skip(q)
        {
            let v0 = bottom.max(lo.y);
            let v1 = top.min(hi.y);
            if v1 <= v0 {
                continue;
            }
            kept.total = kept.total.checked_add(1)?;
            let mut sides = 0x3f;
            for row_index in 0..height {
                let begin = row_index.checked_mul(cols)?.checked_add(j - q)?;
                for &mask in buffer.get(begin..=begin.checked_add(q)?)? {
                    sides &= mask;
                }
                if sides == 0 {
                    break;
                }
            }
            if sides != 0 {
                continue;
            }
            // Too little was excluded for this bounded scratch operation.
            // The caller can still intersect the complete original surface.
            if kept.cells.len() == limit {
                return None;
            }
            if kept.cells.try_reserve(1).is_err() {
                return Some(Err(Failure::new(OP, NurbsFailure::Memory).into_error()));
            }
            kept.cells.push(([u0, v0, u1, v1], [i, j]));
        }
    }
    (visited == rows && kept.total > 0).then_some(Ok(kept))
}

/// A single Bézier cell in the original coordinates and its actual homogeneous
/// controls. Interior knots of multiplicity at least the degree need no knot
/// insertion. Reject any changed knot in the native B-spline constructor.
fn exact_bezier_piece(
    surface: &BSplineSurface,
    i: usize,
    j: usize,
) -> Result<Option<BSplineSurface>> {
    exact_knot_patch(surface, [(i, i), (j, j)])
}

pub(super) fn solve<O: SolutionObject>(
    k: &Kernel,
    s: &Surface,
    c: &Curve,
    uv: Extent2d,
    iv: Extent1d,
    tol: f64,
    handles: [Option<O>; 2],
) -> Result<Option<SolutionArray<O>>> {
    // A positive-weight control hull certifies separation on every omitted
    // span. Require the same constant-speed line recognized by the full solver.
    match c.kind() {
        CurveKind::Line(_) => {}
        CurveKind::BSpline(b) => {
            if b.degree()? != 1 || b.control_points()?.len() != 2 {
                return Ok(None);
            }
        }
        _ => return Ok(None),
    }
    if c.is_line(k, 10, EFF_ZERO)?.is_none() {
        return Ok(None);
    }
    let Some(sweep) = s.procedural_sweep() else {
        return Ok(None);
    };
    let bound = sweep.bound();
    if !(tol.is_finite() && tol > 0.0 && bound.is_finite() && bound >= 0.0) {
        return Ok(None);
    }
    // A discarded cell must miss even after accounting for the difference
    // between its stored controls and the exact screw at the same parameters.
    let zone = (Ivl::from(tol) + Ivl::from(bound)).hi;
    let Some(mut kept) = net_prune(k, s, c, uv, iv, zone).transpose()? else {
        return Ok(None);
    };
    if kept.total < MIN_CELL_COUNT {
        return Ok(None);
    }
    if kept.cells.is_empty() {
        return Ok(Some(SolutionArray::new()));
    }
    let separated = kept.cells.len() == 1
        || (0..3).any(|axis| separated_footprints(s, &kept.cells, axis, zone));
    if separated {
        let result = solve_separated_cells(k, s, c, iv, tol, handles, &kept.cells)?;
        if result.is_some() {
            return Ok(result);
        }
    }
    if matches!(c.kind(), CurveKind::BSpline(_)) && s.kept_sweep().is_some() {
        return Ok(crate::error::ignored(solve_angular_windows(
            k,
            s,
            c,
            iv,
            tol,
            handles,
            &mut kept.cells,
        ))?
        .flatten());
    }
    Ok(None)
}

fn solve_separated_cells<O: SolutionObject>(
    k: &Kernel,
    s: &Surface,
    c: &Curve,
    iv: Extent1d,
    tol: f64,
    handles: [Option<O>; 2],
    cells: &[([f64; 4], [usize; 2])],
) -> Result<Option<SolutionArray<O>>> {
    let Some(sweep) = s.procedural_sweep() else {
        return Ok(None);
    };
    let SurfaceKind::BSpline(parent) = s.kind() else {
        return Ok(None);
    };
    let mut template = s.clone_for_evaluation()?;
    template.clear_definition();
    *template.kind_mut() = SurfaceKind::BSpline(BSplineSurface::new());
    if template.net_is_fitted() != s.net_is_fitted() {
        return Ok(None);
    }
    let mut result = SolutionArray::try_with_capacity(cells.len())?;
    for &([u0, v0, u1, v1], [i, j]) in cells {
        k.check_cancelled(OP)?;
        let Some(piece) = exact_bezier_piece(parent, i, j)? else {
            return Ok(None);
        };
        let base = Surface::from(piece);
        // A cell of an evaluation copy remains a fitted net if the full
        // evaluated support was fitted. Preserve the general solver's mode.
        let cell = if s.net_is_fitted() {
            let mut clone = template.clone();
            *clone.kind_mut() = base.into_kind();
            clone
        } else {
            base
        };
        if cell.net_is_fitted() != s.net_is_fitted() {
            return Ok(None);
        }
        let domain = Extent2d::from_bounds(u0, v0, u1, v1);
        let sols = match cell.global_curve_intersect_in(k, handles, None, &domain, c, &iv, tol) {
            Ok(roots) => roots,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(None),
        };
        let [sol] = sols.as_slice() else {
            return Ok(None);
        };
        if sol.solution_type != SolutionType::SingleValue {
            return Ok(None);
        }
        let [t, u, v, ..] = sol.start.parameters;
        if !(iv.min() < t && t < iv.max() && u0 < u && u < u1 && v0 < v && v < v1) {
            return Ok(None);
        }
        let pos = c.evaluate_point(k, t)?;
        let actual = match sweep
            .definition()
            .evaluate_definition_point(Point2::new(u, v))
        {
            Ok(point) => point,
            Err(error) if error.is_unported_or_cancelled() => return Err(error),
            Err(_) => return Ok(None),
        };
        let residual = (actual - pos).length();
        if !residual.is_finite() || residual > tol {
            return Ok(None);
        }
        result.add(sol);
    }
    result
        .as_mut_slice()
        .sort_by_erased(|a, b| a.start.parameters[0].total_cmp(&b.start.parameters[0]));
    for pair in result.as_slice().windows(2) {
        let [a, b] = pair else { return Ok(None) };
        let p = c.evaluate_point(k, a.start.parameters[0])?;
        let q = c.evaluate_point(k, b.start.parameters[0])?;
        if (p - q).length() <= tol {
            return Ok(None);
        }
    }
    Ok(Some(result))
}

/// The source knots and controls needed for one axis of an unchanged patch.
/// The enclosing knots already have full multiplicity in the source.
struct PatchAxis<'a> {
    interior: &'a [f64],
    first_control: usize,
    last_control: usize,
}

impl<'a> PatchAxis<'a> {
    fn new(knots: &'a [f64], degree: usize, first: usize, last: usize) -> Option<Self> {
        let first_control = first.checked_sub(degree)?;
        let left = knots.get(first_control.checked_add(1)?..=first)?;
        let right = knots.get(last.checked_add(1)?..=last.checked_add(degree)?)?;
        let (low, high) = (*left.first()?, *right.first()?);
        if last < first
            || !(low < high && left.iter().all(|&x| x == low) && right.iter().all(|&x| x == high))
        {
            return None;
        }
        let interior = knots.get(first_control.checked_add(1)?..=last.checked_add(degree)?)?;
        Some(Self {
            interior,
            first_control,
            last_control: last.checked_sub(first_control)?,
        })
    }

    fn write_knots(&self, out: &mut [f64]) -> Option<()> {
        let (first, rest) = out.split_first_mut()?;
        let (last, interior) = rest.split_last_mut()?;
        if interior.len() != self.interior.len() {
            return None;
        }
        *first = *self.interior.first()?;
        *last = *self.interior.last()?;
        for (written, &source) in interior.iter_mut().zip(self.interior) {
            *written = source;
        }
        Some(())
    }

    fn keeps_knots(&self, written: &[f64]) -> bool {
        let Some((first, rest)) = written.split_first() else {
            return false;
        };
        let Some((last, interior)) = rest.split_last() else {
            return false;
        };
        Some(first) == self.interior.first()
            && Some(last) == self.interior.last()
            && interior == self.interior
    }
}

/// A knot-aligned patch with the source surface's original control points.
fn exact_knot_patch(
    surface: &BSplineSurface,
    [(u_first, u_last), (v_first, v_last)]: [(usize, usize); 2],
) -> Result<Option<BSplineSurface>> {
    use crate::nurbs::nurbs_srf::allocate_nurb_surface;
    let Some(net) = surface.gw_nurb() else {
        return Ok(None);
    };
    let (p, q) = net.degrees();
    let (Some(u), Some(v)) = (
        PatchAxis::new(net.u_knots(), p, u_first, u_last),
        PatchAxis::new(net.v_knots(), q, v_first, v_last),
    ) else {
        return Ok(None);
    };
    let (n, m) = (u.last_control, v.last_control);
    let (Some(ur), Some(vr)) = (
        u.interior.len().checked_add(1),
        v.interior.len().checked_add(1),
    ) else {
        return Ok(None);
    };
    let mut raw = allocate_nurb_surface(n, m, p, q, ur, vr)?;
    if u.write_knots(raw.u_knots_mut()).is_none() || v.write_knots(raw.v_knots_mut()).is_none() {
        return Ok(None);
    }
    for i in 0..=n {
        for j in 0..=m {
            *raw.cpt_mut(i, j)? = net.cpt(u.first_control + i, v.first_control + j)?;
        }
    }
    let piece = BSplineSurface::from_nurb(raw, false);
    let Some(result) = piece.gw_nurb() else {
        return Ok(None);
    };
    Ok((u.keeps_knots(result.u_knots()) && v.keeps_knots(result.v_knots())).then_some(piece))
}

type AngularWindow = ([f64; 4], [(usize, usize); 2]);

/// Intersect a constant-speed line with the exact knot patches in the angular
/// windows that survive the conservative cell filter. Outside those windows
/// the positive-weight control hulls exclude the curve, including tolerance
/// and the bound between the stored net and the screw definition.
/// Each patch must have one regular interior crossing. Ambiguous windows
/// leave the intersection to the general solver.
fn solve_angular_windows<O: SolutionObject>(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
    iv: Extent1d,
    tolerance: f64,
    handles: [Option<O>; 2],
    cells: &mut [([f64; 4], [usize; 2])],
) -> Result<Option<SolutionArray<O>>> {
    let Some(sweep) = surface.kept_sweep() else {
        return Ok(None);
    };
    let (_, _, swapped) = sweep.definition_map();
    let start = |&[u, v, ..]: &[f64; 4]| if swapped { u } else { v };
    let end = |&[.., u, v]: &[f64; 4]| if swapped { u } else { v };
    cells.sort_by_erased(|(a, _), (b, _)| start(a).total_cmp(&start(b)));
    let mut windows: Vec<AngularWindow> = Vec::new();
    windows
        .try_reserve_exact(cells.len())
        .map_err(|_| Failure::new(OP, NurbsFailure::Memory).into_error())?;
    for &(bounds, [u, v]) in cells.iter() {
        if let Some((prior, indices)) = windows.last_mut() {
            if start(&bounds) <= end(prior) {
                let [u0, v0, u1, v1] = bounds;
                let [prior_u0, prior_v0, prior_u1, prior_v1] = prior;
                *prior_u0 = prior_u0.min(u0);
                *prior_v0 = prior_v0.min(v0);
                *prior_u1 = prior_u1.max(u1);
                *prior_v1 = prior_v1.max(v1);
                let [prev_u, prev_v] = indices;
                *prev_u = (prev_u.0.min(u), prev_u.1.max(u));
                *prev_v = (prev_v.0.min(v), prev_v.1.max(v));
                continue;
            }
        }
        windows.push((bounds, [(u, u), (v, v)]));
    }
    let mut all = SolutionArray::try_with_capacity(windows.len())?;
    let SurfaceKind::BSpline(parent) = surface.kind() else {
        return Ok(None);
    };
    for ([u0, v0, u1, v1], indices) in windows {
        k.check_cancelled(OP)?;
        let [(i0, i1), (j0, j1)] = indices;
        if (i1 - i0 + 1)
            .checked_mul(j1 - j0 + 1)
            .is_none_or(|n| n > MAX_CELLS)
        {
            return Ok(None);
        }
        let Some(patch) = exact_knot_patch(parent, indices)? else {
            return Ok(None);
        };
        let domain = Extent2d::from_bounds(u0, v0, u1, v1);
        let mut cell = surface.clone_for_evaluation()?;
        cell.clear_definition();
        *cell.kind_mut() = SurfaceKind::BSpline(patch);
        if cell.net_is_fitted() != surface.net_is_fitted() {
            return Ok(None);
        }
        let roots = match cell
            .global_curve_intersect_in(k, handles, None, &domain, curve, &iv, tolerance)
        {
            Ok(roots) => roots,
            Err(error) if error.is_unported_or_cancelled() => return Err(error),
            Err(_) => return Ok(None),
        };
        let [root] = roots.as_slice() else {
            return Ok(None);
        };
        let [t, u, v, ..] = root.start.parameters;
        if root.solution_type != SolutionType::SingleValue
            || root.limit_root
            || !(iv.min() < t && t < iv.max() && u0 < u && u < u1 && v0 < v && v < v1)
        {
            return Ok(None);
        }
        let exact = match sweep.evaluate_definition_point(Point2::new(u, v)) {
            Ok(value) => value,
            Err(error) if error.is_unported_or_cancelled() => return Err(error),
            Err(_) => return Ok(None),
        };
        let residual = (exact - curve.evaluate_point(k, t)?).length();
        if !residual.is_finite() || residual > tolerance {
            return Ok(None);
        }
        all.add(root);
    }
    all.as_mut_slice()
        .sort_by_erased(|a, b| a.start.parameters[0].total_cmp(&b.start.parameters[0]));
    for pair in all.as_slice().windows(2) {
        let [a, b] = pair else { return Ok(None) };
        let p = curve.evaluate_point(k, a.start.parameters[0])?;
        let q = curve.evaluate_point(k, b.start.parameters[0])?;
        if (p - q).length() <= tolerance {
            return Ok(None);
        }
    }
    Ok(Some(all))
}

fn separated_footprints(
    s: &Surface,
    cells: &[([f64; 4], [usize; 2])],
    dim: usize,
    tol: f64,
) -> bool {
    let SurfaceKind::BSpline(base) = s.kind() else {
        return false;
    };
    let Some(net) = base.gw_nurb() else {
        return false;
    };
    let (p, q) = net.degrees();
    let mut storage = [Ivl::from(0.0); MAX_CELLS];
    let Some(ranges) = storage.get_mut(..cells.len()) else {
        return false;
    };
    for (&(_, [i, j]), dest) in cells.iter().zip(ranges.iter_mut()) {
        let mut range = None::<Ivl>;
        let (Some(first_row), Some(first_column)) = (i.checked_sub(p), j.checked_sub(q)) else {
            return false;
        };
        for u in first_row..=i {
            for v in first_column..=j {
                let Ok(c) = net.cpt(u, v) else { return false };
                let Some(&x) = [c.x, c.y, c.z].get(dim) else {
                    return false;
                };
                let w = if c.w == NOW { 1. } else { c.w };
                if !w.is_finite() || w <= 0. || !x.is_finite() {
                    return false;
                }
                let xi = Ivl::from(x) / Ivl::from(w);
                range = Some(match range {
                    Some(r) => r.hull(xi),
                    None => xi,
                });
            }
        }
        let Some(range) = range else { return false };
        *dest = range + Ivl::new(-tol, tol);
    }
    ranges.sort_by_erased(|x, y| x.lo.total_cmp(&y.lo));
    ranges
        .iter()
        .zip(ranges.iter().skip(1))
        .all(|(a, b)| a.hi < b.lo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_section::interval::Ivl;
    use crate::geom::extent2d::Extent2d;
    use crate::nurbs::b_spline_surface::{BSplineSurface as S, BSplineSurfaceForm};
    use crate::nurbs::math::{CPoint, NOW, NOZ};
    use crate::surface::surface::{Surface, SurfaceKind};

    fn sheet() -> S {
        let rows: Vec<_> = (0..=4)
            .map(|u| {
                (0..=3)
                    .map(|v| {
                        let w = 1.0 + f64::from(u + v);
                        CPoint {
                            x: f64::from(u) * w,
                            y: f64::from(v) * w,
                            z: 0.0,
                            w,
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        let uk = [0., 0., 1., 2., 3., 4., 4.];
        let vk = [0., 0., 1., 2., 3., 3.];
        S::from_data(4, 3, 1, 1, 6, 5, &rows, &uk, &vk).unwrap()
    }
    fn query(
        s: &S,
        uv: Extent2d,
        x: Ivl,
        y: Ivl,
        z: Ivl,
        budget: usize,
    ) -> Option<Vec<[usize; 2]>> {
        select_cells(&Kernel::default(), s, uv, [x, y, z], budget)
            .map(|result| result.expect("finite synthetic query"))
            .map(|hits| hits.cells.into_iter().map(|(_, ij)| ij).collect())
    }

    #[test]
    fn affine_cell_and_the_homogeneous_weights_are_preserved() {
        let full = Extent2d::from_bounds(0., 0., 4., 3.);
        let sheet = sheet();
        let x = Ivl::from(1.5);
        let y = Ivl::from(1.4);
        let z = Ivl::from(0.);
        assert_eq!(query(&sheet, full, x, y, z, 1), Some(vec![[2, 2]]));
        let source = Surface::from(sheet);
        let SurfaceKind::BSpline(base) = source.kind() else {
            panic!()
        };
        let cell = Surface::from(exact_bezier_piece(base, 2, 2).unwrap().unwrap());
        assert!(exact_bezier_piece(base, 0, 0).unwrap().is_none());
        let k = Kernel::default();
        for uv in [Point2::new(1.5, 1.4), Point2::new(1.75, 1.5)] {
            let from = source.evaluate_point(&k, uv).unwrap();
            let local = cell.evaluate_point(&k, uv).unwrap();
            assert!((from - local).length() < 8. * f64::EPSILON);
        }
        let SurfaceKind::BSpline(base) = source.kind() else {
            panic!()
        };
        assert!(query(base, full, x, y, z, 0).is_none());
    }
    #[test]
    fn contact_on_internal_knots_checks_each_closed_neighbor() {
        let s = sheet();
        let full = Extent2d::from_bounds(0., 0., 4., 3.);
        for (x, y, expected) in [
            (1. - 1e-10, 1. - 1e-10, vec![[1, 1]]),
            (1., 1., vec![[1, 1], [1, 2], [2, 1], [2, 2]]),
            (1. + 1e-10, 1. + 1e-10, vec![[2, 2]]),
        ] {
            assert_eq!(
                query(&s, full, x.into(), y.into(), 0.0.into(), 10),
                Some(expected)
            );
        }
    }
    #[test]
    fn line_close_to_a_fitted_net_remains_a_definition_candidate() {
        use crate::curve::line::Line;
        use crate::math::Point3;

        let surface = Surface::from(sheet());
        let k = Kernel::default();
        let uv = Extent2d::from_bounds(0.0, 0.0, 4.0, 3.0);
        let tolerance = 0.01;
        let bound = 0.10;
        let zone = (Ivl::from(tolerance) + Ivl::from(bound)).hi;
        let candidates = |distance, margin| {
            let line = Curve::from(
                Line::create_line_segment(
                    3,
                    Point3::new(1.25, 1.25, distance),
                    Point3::new(1.75, 1.75, distance),
                    None,
                )
                .unwrap(),
            );
            net_prune(&k, &surface, &line, uv, line.natural_interval(), margin)
                .unwrap()
                .unwrap()
                .cells
        };
        assert!(candidates(0.05, tolerance).is_empty());
        assert!(!candidates(0.05, zone).is_empty());
        assert!(!candidates(0.11, zone).is_empty());
        assert!(candidates(0.12, zone).is_empty());
    }

    #[test]
    fn filter_intersects_the_requested_domain_and_checks_its_ends() {
        let s = sheet();
        let y = Ivl::from(0.5);
        let z = Ivl::from(0.);
        let narrower = Extent2d::from_bounds(2.2, 0.2, 3.8, 1.8);
        assert_eq!(query(&s, narrower, 0.5.into(), y, z, 10), Some(vec![]));
        assert_eq!(
            query(&s, narrower, 2.4.into(), y, z, 10),
            Some(vec![[3, 1]])
        );
        let outside = Extent2d::from_bounds(-1e-12, 0., 4., 3.);
        assert!(query(&s, outside, 2.4.into(), y, z, 10).is_none());
    }
    #[test]
    fn degenerate_form_invalid_weights_and_nonfinite_components_fall_back() {
        let mut s = sheet();
        s.set_b_spline_surface_form(BSplineSurfaceForm::Polynomial);
        assert!(query(
            &s,
            Extent2d::from_bounds(0., 0., 4., 3.),
            0.5.into(),
            0.5.into(),
            0.0.into(),
            10
        )
        .is_none());
        let box_ = [Ivl::new(-1., 1.); 3];
        for point in [
            CPoint {
                x: 0.,
                y: 0.,
                z: 0.,
                w: 0.,
            },
            CPoint {
                x: 0.,
                y: 0.,
                z: 0.,
                w: -2.,
            },
            CPoint {
                x: 0.,
                y: 0.,
                z: NOZ,
                w: 1.,
            },
            CPoint {
                x: f64::INFINITY,
                y: 0.,
                z: 0.,
                w: 1.,
            },
        ] {
            assert!(separating_sides(point, box_).is_none());
        }
        assert_eq!(
            separating_sides(
                CPoint {
                    x: 2.,
                    y: 0.,
                    z: 0.,
                    w: NOW
                },
                box_
            ),
            Some(2)
        );
        assert_eq!(
            separating_sides(
                CPoint {
                    x: 2.,
                    y: 0.,
                    z: 0.,
                    w: 2.
                },
                box_
            ),
            Some(0)
        );
    }

    #[test]
    fn disjoint_hulls_need_a_strict_physical_gap() {
        let surface = Surface::from(sheet());
        let stub = [0.0; 4];
        let disconnected = [(stub, [1, 1]), (stub, [3, 1])];
        let touching = [(stub, [1, 1]), (stub, [2, 1])];
        assert!(separated_footprints(&surface, &disconnected, 0, 0.1));
        assert!(!separated_footprints(&surface, &disconnected, 0, 0.5));
        assert!(!separated_footprints(&surface, &disconnected, 1, 0.1));
        assert!(!separated_footprints(&surface, &touching, 0, 0.0));
    }
}
