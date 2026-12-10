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
    use crate::nurbs::nurbs_srf::allocate_nurb_surface;

    fn segment(knots: &[f64], i: usize, degree: usize) -> Option<(f64, f64)> {
        let start = *knots.get(i)?;
        let end = *knots.get(i.checked_add(1)?)?;
        let left = knots.get(i.checked_add(1)?.checked_sub(degree)?..=i)?;
        let right = knots.get(i.checked_add(1)?..=i.checked_add(degree)?)?;
        (degree > 0
            && start < end
            && left.iter().all(|&x| x == start)
            && right.iter().all(|&x| x == end))
        .then_some((start, end))
    }

    fn fill_clamped_knots(knots: &mut [f64], degree: usize, low: f64, high: f64) -> bool {
        let Some((left, right)) = knots.split_at_mut_checked(degree + 1) else {
            return false;
        };
        left.fill(low);
        right.fill(high);
        true
    }

    let Some(net) = surface.gw_nurb() else {
        return Ok(None);
    };
    let (p, q) = net.degrees();
    let (Some(first_row), Some(first_col)) = (i.checked_sub(p), j.checked_sub(q)) else {
        return Ok(None);
    };
    let (Some((u0, u1)), Some((v0, v1))) =
        (segment(net.u_knots(), i, p), segment(net.v_knots(), j, q))
    else {
        return Ok(None);
    };
    let (Some(ur), Some(vr)) = (
        p.checked_mul(2).and_then(|v| v.checked_add(1)),
        q.checked_mul(2).and_then(|v| v.checked_add(1)),
    ) else {
        return Ok(None);
    };
    let mut raw = allocate_nurb_surface(p, q, p, q, ur, vr)?;
    if !(fill_clamped_knots(raw.u_knots_mut(), p, u0, u1)
        && fill_clamped_knots(raw.v_knots_mut(), q, v0, v1))
    {
        return Ok(None);
    }
    for a in 0..=p {
        for b in 0..=q {
            *raw.cpt_mut(a, b)? = net.cpt(first_row + a, first_col + b)?;
        }
    }
    let piece = BSplineSurface::from_nurb(raw, false);
    let Some(result) = piece.gw_nurb() else {
        return Ok(None);
    };
    if result
        .u_knots()
        .iter()
        .enumerate()
        .any(|(index, &value)| value != if index <= p { u0 } else { u1 })
        || result
            .v_knots()
            .iter()
            .enumerate()
            .any(|(index, &value)| value != if index <= q { v0 } else { v1 })
    {
        return Ok(None);
    }
    Ok(Some(piece))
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
    let Some(kept) = net_prune(k, s, c, uv, iv, zone).transpose()? else {
        return Ok(None);
    };
    if kept.cells.len() > 1 && !(0..3).any(|axis| separated_footprints(s, &kept.cells, axis, zone))
    {
        return Ok(None);
    }
    if kept.total < MIN_CELL_COUNT {
        return Ok(None);
    }
    if kept.cells.is_empty() {
        return Ok(Some(SolutionArray::new()));
    }
    let SurfaceKind::BSpline(parent) = s.kind() else {
        return Ok(None);
    };
    let mut template = s.clone_for_evaluation()?;
    template.clear_definition();
    *template.kind_mut() = SurfaceKind::BSpline(BSplineSurface::new());
    if template.net_is_fitted() != s.net_is_fitted() {
        return Ok(None);
    }
    let mut result = SolutionArray::try_with_capacity(kept.cells.len())?;
    for &([u0, v0, u1, v1], [i, j]) in &kept.cells {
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
        .sort_unstable_by(|a, b| a.start.parameters[0].total_cmp(&b.start.parameters[0]));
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
    ranges.sort_unstable_by(|x, y| x.lo.total_cmp(&y.lo));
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
