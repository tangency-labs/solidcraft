//! New points on an existing fit spline (#6533): a fit point inserted where the curve already
//! runs, or a new first or last point the spline runs on to. One point taken out of a spline
//! (#10783). Also a spline's direction reversed (#8224).
//!
//! The spline keeps its curve index and every point it had (the new point is appended to
//! `Sketch::points`), so constraints on its points and on the curve stay as they were.
//!
//! A spline with tangent handles (#6502) gets a handle and its construction line at the new
//! point, and reversing it mirrors its handles so the curve keeps its shape.
//!
//! Control point splines take no new points yet: their knots are uniform, so one more control
//! point re-spreads every span and the whole curve moves, wherever the point goes.

use cad_values::{Seg2, Vec2};
use solidcraft_geom::prelude::*;

use crate::model::{ConstraintKind, CurveKind, Result, Sketch, SketchError};
use crate::union_find::{find, union};

/// Closer than this (relative to the spline's size) to one of its points, a new point would
/// double it.
const SAME_POINT: f64 = 1e-6;

fn polynomial_controls(segment: &Seg2, target_degree: u8) -> Result<Vec<Vec2>> {
    let controls = match segment {
        Seg2::Line { a, b } => vec![*a, *b],
        Seg2::Cubic { p0, p1, p2, p3 } => vec![*p0, *p1, *p2, *p3],
        Seg2::Bezier { n, p } if *n <= target_degree => {
            p.get(..=*n as usize).ok_or_else(|| SketchError::Invalid("incomplete polynomial spline span".into()))?.to_vec()
        }
        _ => return Err(SketchError::Invalid("this spline span is not an exact polynomial of a supported degree".into())),
    };
    if controls.len() < 2 || controls.len().saturating_sub(1) > usize::from(target_degree) {
        return Err(SketchError::Invalid("the target degree cannot preserve this spline span".into()));
    }
    solidcraft_kernel::curves::elevate_bezier_control_points(&controls, usize::from(target_degree))
        .map_err(|error| SketchError::Invalid(error.to_string()))
}

fn span_endpoint_derivatives(span: &[Vec2], order_count: usize, at_end: bool) -> Result<Vec<Vec2>> {
    solidcraft_kernel::curves::bezier_endpoint_derivatives(span, order_count, at_end).map_err(|error| SketchError::Invalid(error.to_string()))
}

fn segment_controls(segment: &Seg2) -> Result<Vec<Vec2>> {
    match segment {
        Seg2::Line { a, b } => Ok(vec![*a, *b]),
        Seg2::Cubic { p0, p1, p2, p3 } => Ok(vec![*p0, *p1, *p2, *p3]),
        Seg2::Bezier { n, p } => p
            .get(..=usize::from(*n))
            .map(|controls| controls.to_vec())
            .ok_or_else(|| SketchError::Invalid("incomplete polynomial spline span".into())),
        _ => Err(SketchError::Invalid("fit-point spline spans must be exact polynomials".into())),
    }
}

fn segment_derivatives(segment: &Seg2, order_count: usize, at_end: bool, interval: f64) -> Result<Vec<Vec2>> {
    let controls = segment_controls(segment)?;
    let degree = controls.len().saturating_sub(1);
    let available = order_count.min(degree);
    let mut values = solidcraft_kernel::curves::bezier_endpoint_derivatives(&controls, available, at_end)
        .map_err(|error| SketchError::Invalid(error.to_string()))?;
    values.resize(order_count, Vec2::ZERO);
    for (index, derivative) in values.iter_mut().enumerate() {
        let divisor =
            cad_geom::det::powi(interval, i32::try_from(index + 1).map_err(|_| SketchError::Invalid("derivative order is out of range".into()))?);
        *derivative = *derivative / divisor;
        if !derivative.is_finite() {
            return Err(SketchError::Invalid("spline derivative is outside the supported range".into()));
        }
    }
    Ok(values)
}

fn set_span_start_derivatives(span: &mut [Vec2], derivatives: &[Vec2]) -> Result<()> {
    solidcraft_kernel::curves::set_bezier_endpoint_derivatives(span, derivatives, false).map_err(|error| SketchError::Invalid(error.to_string()))
}

fn set_span_end_derivatives(span: &mut [Vec2], derivatives: &[Vec2]) -> Result<()> {
    solidcraft_kernel::curves::set_bezier_endpoint_derivatives(span, derivatives, true).map_err(|error| SketchError::Invalid(error.to_string()))
}

fn insertion_preserves_curve(original: &[Seg2], rebuilt: &[Seg2], split_span: usize, split_parameter: f64) -> bool {
    if original.len().saturating_add(1) != rebuilt.len() || split_span >= original.len() || !(0.0..1.0).contains(&split_parameter) {
        return false;
    }
    for (index, source) in original.iter().enumerate() {
        let Some(left) = rebuilt.get(if index <= split_span { index } else { index + 1 }) else { return false };
        let right = if index == split_span { rebuilt.get(index + 1) } else { None };
        for sample in 0..=16 {
            let t = sample as f64 / 16.0;
            let expected_left = if index == split_span { source.point_at(t * split_parameter) } else { source.point_at(t) };
            let actual_left = left.point_at(t);
            let tolerance = 1e-8 * (1.0 + expected_left.x.abs().max(expected_left.y.abs()));
            if actual_left.dist(expected_left) > tolerance {
                return false;
            }
            if let Some(right) = right {
                let expected_right = source.point_at(split_parameter + t * (1.0 - split_parameter));
                let actual_right = right.point_at(t);
                let tolerance = 1e-8 * (1.0 + expected_right.x.abs().max(expected_right.y.abs()));
                if actual_right.dist(expected_right) > tolerance {
                    return false;
                }
            }
        }
    }
    true
}

fn same_cubic_spans(first: &[Seg2], second: &[Seg2]) -> bool {
    if first.len() != second.len() {
        return false;
    }
    first.iter().zip(second).all(|(left, right)| {
        let controls = |segment: &Seg2| match segment {
            Seg2::Cubic { p0, p1, p2, p3 } => Some([*p0, *p1, *p2, *p3]),
            _ => None,
        };
        let (Some(left), Some(right)) = (controls(left), controls(right)) else { return false };
        left.into_iter().zip(right).all(|(a, b)| {
            let tolerance = 1e-8 * (1.0 + a.x.abs().max(a.y.abs()).max(b.x.abs()).max(b.y.abs()));
            a.dist(b) <= tolerance
        })
    })
}

fn derivative_handle_tip(point: Vec2, derivative: Vec2, order: usize, at_final: bool) -> Result<Vec2> {
    solidcraft_kernel::curves::fit_point_derivative_tip(point, derivative, order, at_final).map_err(|error| SketchError::Invalid(error.to_string()))
}

fn spline_chain_kind(sk: &mut Sketch, fit: &[usize], spans: &[Vec<Vec2>], degree: u8) -> Result<CurveKind> {
    if spans.is_empty() || fit.len() != spans.len() + 1 {
        return Err(SketchError::Invalid("the spline span chain is incomplete".into()));
    }
    let positions =
        fit.iter().map(|point| sk.point(*point).ok_or_else(|| SketchError::Invalid("missing fit point".into()))).collect::<Result<Vec<_>>>()?;
    let order_count = usize::from(degree.saturating_sub(1)) / 2;
    let mut handles = Vec::with_capacity(fit.len());
    for boundary in 0..fit.len() {
        let derivatives = if boundary == 0 {
            span_endpoint_derivatives(spans.first().ok_or_else(|| SketchError::Invalid("missing first spline span".into()))?, order_count, false)?
        } else if boundary + 1 == fit.len() {
            span_endpoint_derivatives(spans.last().ok_or_else(|| SketchError::Invalid("missing last spline span".into()))?, order_count, true)?
        } else {
            let incoming = span_endpoint_derivatives(
                spans.get(boundary - 1).ok_or_else(|| SketchError::Invalid("missing incoming spline span".into()))?,
                order_count,
                true,
            )?;
            let outgoing = span_endpoint_derivatives(
                spans.get(boundary).ok_or_else(|| SketchError::Invalid("missing outgoing spline span".into()))?,
                order_count,
                false,
            )?;
            incoming.iter().zip(outgoing).map(|(left, right)| (*left + right) * 0.5).collect()
        };
        let position = *positions.get(boundary).ok_or_else(|| SketchError::Invalid("missing fit point position".into()))?;
        let at_final = boundary + 1 == fit.len();
        handles.push(
            derivatives
                .iter()
                .enumerate()
                .map(|(index, derivative)| derivative_handle_tip(position, *derivative, index + 1, at_final).and_then(|tip| sk.add_point(tip, None)))
                .collect::<Result<Vec<_>>>()?,
        );
    }
    Ok(CurveKind::Spline { pts: fit.to_vec(), control: false, degree, periodic: false, nurbs: None, handles })
}

fn spline_spans_can_share_handles(left: &[Vec2], right: &[Vec2], degree: u8) -> Result<bool> {
    solidcraft_kernel::curves::spans_share_fit_point_handles(left, right, usize::from(degree))
        .map_err(|error| SketchError::Invalid(error.to_string()))
}

fn spline_fit_points(sk: &mut Sketch, curve_points: &[usize], spans: &[Vec<Vec2>], forced_boundaries: &[(usize, usize)]) -> Result<Vec<usize>> {
    let mut fit = Vec::with_capacity(spans.len() + 1);
    let mut used = std::collections::HashSet::new();
    let forced_points: std::collections::HashSet<usize> = forced_boundaries.iter().map(|(_, point)| *point).collect();
    for boundary in 0..=spans.len() {
        let position = if boundary == spans.len() {
            spans.last().and_then(|span| span.last()).copied()
        } else {
            spans.get(boundary).and_then(|span| span.first()).copied()
        }
        .ok_or_else(|| SketchError::Invalid("missing spline boundary control".into()))?;
        let existing = if let Some((_, point)) = forced_boundaries.iter().find(|(index, _)| *index == boundary) {
            let at = sk.point(*point).ok_or_else(|| SketchError::Invalid("a forced spline joint point is missing".into()))?;
            if at.dist(position) > 1e-8 || used.contains(point) {
                return Err(SketchError::Invalid("the accepted spline joint does not match its reconstructed boundary".into()));
            }
            Some(*point)
        } else {
            curve_points
                .iter()
                .copied()
                .find(|point| !used.contains(point) && !forced_points.contains(point) && sk.point(*point).is_some_and(|at| at.dist(position) <= 1e-8))
        };
        if let Some(point) = existing {
            used.insert(point);
            fit.push(point);
        } else {
            fit.push(sk.add_point(position, None)?);
        }
    }
    Ok(fit)
}

fn add_spline_handle_guides(sk: &mut Sketch, curve: usize, fit: &[usize]) -> Result<()> {
    let Some(parent) = sk.curves.get(curve).map(|curve| curve.id.clone()) else {
        return Err(SketchError::Invalid("the converted spline disappeared".into()));
    };
    let Some(CurveKind::Spline { pts, handles, .. }) = sk.curves.get(curve).map(|curve| &curve.kind) else {
        return Err(SketchError::Invalid("the converted curve is not a fit spline".into()));
    };
    if fit.len() != pts.len() || handles.len() != fit.len() {
        return Err(SketchError::Invalid("the converted spline handles do not match its fit points".into()));
    }
    if sk.curves.len().saturating_add(handles.len()) > crate::limits::max_curves() {
        return Err(SketchError::TooLarge);
    }
    let handles = handles.clone();
    for (index, (point, row)) in fit.iter().zip(handles).enumerate() {
        let handle = *row.first().ok_or_else(|| SketchError::Invalid("the converted spline is missing a tangent handle".into()))?;
        let (start, end) = if index + 1 == fit.len() { (handle, *point) } else { (*point, handle) };
        let id = sk.fresh("h")?;
        let guide = sk.add_line_pts(start, end, Some(&id))?;
        if let Some(curve) = sk.curves.get_mut(guide) {
            curve.construction = true;
            curve.spline_handle_of = Some(parent.clone());
        }
    }
    Ok(())
}

fn install_spline_span_groups(
    sk: &mut Sketch,
    first_curve: &str,
    fit: &[usize],
    spans: &[Vec<Vec2>],
    degree: u8,
    construction: bool,
) -> Result<Vec<String>> {
    if spans.is_empty() || fit.len() != spans.len() + 1 {
        return Err(SketchError::Invalid("the spline span chain is incomplete".into()));
    }
    let first = sk.curve_index(first_curve).ok_or_else(|| SketchError::Invalid("the source spline disappeared".into()))?;
    let mut groups = Vec::new();
    let mut group_start = 0;
    for boundary in 1..spans.len() {
        let left = spans.get(boundary - 1).ok_or_else(|| SketchError::Invalid("missing left spline span".into()))?;
        let right = spans.get(boundary).ok_or_else(|| SketchError::Invalid("missing right spline span".into()))?;
        if !spline_spans_can_share_handles(left, right, degree)? {
            groups.push(group_start..boundary);
            group_start = boundary;
        }
    }
    groups.push(group_start..spans.len());

    if groups.iter().any(|group| group.end.saturating_sub(group.start).saturating_add(1) > crate::curves::MAX_SPLINE_POINTS) {
        return Err(SketchError::Invalid(format!("a spline has at most {} points", crate::curves::MAX_SPLINE_POINTS)));
    }

    let differentiability = degree.saturating_sub(1) / 2;
    let mut ids = Vec::with_capacity(groups.len());
    for (index, group) in groups.into_iter().enumerate() {
        let group_fit = fit.get(group.start..=group.end).ok_or_else(|| SketchError::Invalid("missing spline fit points".into()))?;
        let group_spans = spans.get(group.clone()).ok_or_else(|| SketchError::Invalid("missing spline spans".into()))?;
        let kind = spline_chain_kind(sk, group_fit, group_spans, degree)?;
        let target = if index == 0 {
            let Some(curve) = sk.curves.get_mut(first) else {
                return Err(SketchError::Invalid("the source spline disappeared".into()));
            };
            curve.kind = kind;
            curve.construction = construction;
            curve.differentiability = Some(differentiability);
            curve.fit_parameters = Some((0..group_fit.len()).map(|index| index as f64).collect());
            ids.push(first_curve.to_string());
            first
        } else {
            let curve = sk.add_curve(kind, None)?;
            let Some(new_curve) = sk.curves.get_mut(curve) else {
                return Err(SketchError::Invalid("the converted spline disappeared".into()));
            };
            new_curve.construction = construction;
            new_curve.differentiability = Some(differentiability);
            new_curve.fit_parameters = Some((0..group_fit.len()).map(|index| index as f64).collect());
            ids.push(new_curve.id.clone());
            curve
        };
        add_spline_handle_guides(sk, target, group_fit)?;
    }
    Ok(ids)
}

fn spline_constraint_points(sk: &Sketch, points: &[usize]) -> bool {
    sk.constraints.iter().any(|constraint| constraint.kind.indices().0.iter().any(|point| points.contains(point)))
}

fn spline_curve_constraints(sk: &Sketch, curves: &[usize]) -> bool {
    sk.constraints.iter().any(|constraint| constraint.kind.indices().1.iter().any(|curve| curves.contains(curve)))
}

fn spline_guides(sk: &Sketch, ids: &[String]) -> Vec<usize> {
    sk.curves
        .iter()
        .enumerate()
        .filter_map(|(index, curve)| curve.spline_guide_owner().is_some_and(|owner| ids.iter().any(|id| id == owner)).then_some(index))
        .collect()
}

fn remove_orphan_spline_points(sk: &mut Sketch, points: &[usize]) {
    let mut remove: Vec<usize> =
        points.iter().copied().filter(|point| *point != 0 && !sk.point_used_by_curve(*point) && !spline_constraint_points(sk, &[*point])).collect();
    remove.sort_unstable();
    remove.dedup();
    sk.remove_points(&remove);
}

impl Sketch {
    /// Change the minimum continuity enforced at interior fit points of one or more editable
    /// fit-point splines. Newly solver-owned derivative values are refreshed before committing.
    pub fn change_fit_point_spline_differentiability(&mut self, curves: &[usize], differentiability: u8) -> Result<()> {
        if curves.is_empty() || !(1..=8).contains(&differentiability) {
            return Err(SketchError::Invalid("choose one or more splines and a supported differentiability".into()));
        }
        let mut candidate = self.clone();
        candidate.validate_spline_handles()?;
        let mut ids = std::collections::BTreeSet::new();
        for &curve_index in curves {
            let Some(curve) = candidate.curves.get(curve_index) else {
                return Err(SketchError::Invalid("unknown spline".into()));
            };
            let id = curve.id.clone();
            if !ids.insert(id.clone()) {
                return Err(SketchError::Invalid("select each spline only once".into()));
            }
            let degree = match &curve.kind {
                CurveKind::Spline { control: false, periodic: false, degree, .. } if curve.is_polynomial_fit_point_spline() => *degree,
                _ => return Err(SketchError::Invalid(format!("`{id}` is not an open fit-point spline"))),
            };
            let minimum = degree.saturating_sub(1) / 2;
            if differentiability < minimum || differentiability >= degree {
                return Err(SketchError::Invalid(format!("differentiability must be from {minimum} to {} for degree {degree}", degree - 1)));
            }
            if curve.link.is_some() || candidate.offset_distance(&id).is_some() || candidate.patterns.iter().any(|pattern| pattern.contains(&id)) {
                return Err(SketchError::Invalid(format!("linked, offset or patterned spline `{id}` cannot change differentiability")));
            }
            if let Some(curve) = candidate.curves.get_mut(curve_index) {
                curve.differentiability = Some(differentiability);
            }
        }
        candidate.refresh_spline_derivative_cache()?;
        candidate.validate_spline_handles()?;
        *self = candidate;
        Ok(())
    }

    /// Change the degree of one or more editable fit-point splines, deriving added derivative
    /// handles from the current spans and averaging one-sided values at interior fit points.
    pub fn change_fit_point_spline_degree(&mut self, curves: &[usize], degree: u8) -> Result<()> {
        if curves.is_empty() || !matches!(degree, 3 | 5 | 7 | 9) {
            return Err(SketchError::Invalid("choose one or more splines and a degree of 3, 5, 7 or 9".into()));
        }
        let mut candidate = self.clone();
        candidate.validate_spline_handles()?;
        let mut ids = std::collections::BTreeSet::new();
        let mut removed = Vec::new();
        for &curve_index in curves {
            let Some(curve) = candidate.curves.get(curve_index) else {
                return Err(SketchError::Invalid("unknown spline".into()));
            };
            let id = curve.id.clone();
            if !ids.insert(id.clone()) {
                return Err(SketchError::Invalid("select each spline only once".into()));
            }
            let (points, old_degree, periodic, handles) = match &curve.kind {
                CurveKind::Spline { pts, control: false, degree, periodic, handles, .. } if curve.is_polynomial_fit_point_spline() => {
                    (pts.clone(), *degree, *periodic, handles.clone())
                }
                _ => return Err(SketchError::Invalid(format!("`{id}` is not a fit-point spline"))),
            };
            if curve.link.is_some() || candidate.offset_distance(&id).is_some() || candidate.patterns.iter().any(|pattern| pattern.contains(&id)) {
                return Err(SketchError::Invalid(format!("linked, offset or patterned spline `{id}` cannot change degree")));
            }
            if periodic && degree != 3 {
                return Err(SketchError::Invalid("closed fit-point splines currently support degree three only".into()));
            }
            if old_degree == degree {
                continue;
            }
            let segments = candidate
                .exact_segs(curve_index)
                .filter(|segments| segments.len().saturating_add(1) == points.len())
                .ok_or_else(|| SketchError::Invalid("the spline has no exact polynomial spans".into()))?;
            let parameters =
                candidate.fit_point_parameters(curve_index).ok_or_else(|| SketchError::Invalid("the spline parameter values are invalid".into()))?;
            let new_order = usize::from(degree.saturating_sub(1)) / 2;
            let old_handle_tips: Vec<Vec<Vec2>> = handles
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|handle| candidate.point(*handle).ok_or_else(|| SketchError::Invalid("missing spline derivative handle".into())))
                        .collect()
                })
                .collect::<Result<_>>()?;
            let current_diff = candidate.curves.get(curve_index).map_or(0, |curve| curve.spline_differentiability());
            let degree_change = (i16::from(degree) - i16::from(old_degree)) / 2;
            let minimum_diff = degree.saturating_sub(1) / 2;
            let maximum_diff = degree.saturating_sub(1);
            let next_diff = u8::try_from((i16::from(current_diff) + degree_change).clamp(i16::from(minimum_diff), i16::from(maximum_diff)))
                .map_err(|_| SketchError::Invalid("unsupported spline differentiability".into()))?;
            let mut rows = Vec::with_capacity(points.len());
            let mut locked_higher_handles = vec![vec![false; new_order]; points.len()];
            for (row_index, old_row) in handles.iter().enumerate() {
                let fit_id = *points.get(row_index).ok_or_else(|| SketchError::Invalid("incomplete spline derivative rows".into()))?;
                let fit = candidate.point(fit_id).ok_or_else(|| SketchError::Invalid("missing fit point".into()))?;
                let mut row = Vec::with_capacity(new_order);
                for slot in 0..new_order {
                    if let Some(&handle) = old_row.get(slot) {
                        let locked = candidate.points.get(handle).is_some_and(|point| point.fixed || point.link.is_some())
                            || candidate.constraints.iter().any(|constraint| constraint.kind.refers_to_point(handle));
                        if slot > 0
                            && let Some(value) = locked_higher_handles.get_mut(row_index).and_then(|row| row.get_mut(slot))
                        {
                            *value = locked;
                        }
                        row.push(handle);
                    } else {
                        let order = slot + 1;
                        let incoming = if row_index > 0 {
                            let segment = segments.get(row_index - 1).ok_or_else(|| SketchError::Invalid("missing incoming spline span".into()))?;
                            let interval = parameters
                                .get(row_index)
                                .zip(parameters.get(row_index - 1))
                                .map(|(end, start)| end - start)
                                .ok_or_else(|| SketchError::Invalid("missing incoming spline parameter interval".into()))?;
                            segment_derivatives(segment, order, true, interval)?.get(slot).copied()
                        } else {
                            None
                        };
                        let outgoing = if row_index < segments.len() {
                            let segment = segments.get(row_index).ok_or_else(|| SketchError::Invalid("missing outgoing spline span".into()))?;
                            let interval = parameters
                                .get(row_index + 1)
                                .zip(parameters.get(row_index))
                                .map(|(end, start)| end - start)
                                .ok_or_else(|| SketchError::Invalid("missing outgoing spline parameter interval".into()))?;
                            segment_derivatives(segment, order, false, interval)?.get(slot).copied()
                        } else {
                            None
                        };
                        let derivative = match (incoming, outgoing) {
                            (Some(left), Some(right)) => (left + right) * 0.5,
                            (Some(value), None) | (None, Some(value)) => value,
                            (None, None) => Vec2::ZERO,
                        };
                        let tip = derivative_handle_tip(fit, derivative, order, row_index + 1 == points.len())?;
                        row.push(candidate.add_point(tip, None)?);
                    }
                }
                removed.extend(old_row.iter().skip(new_order).copied());
                rows.push(row);
            }
            if degree > old_degree {
                let fit_points: Vec<Vec2> = points
                    .iter()
                    .map(|point| candidate.point(*point).ok_or_else(|| SketchError::Invalid("missing fit point".into())))
                    .collect::<Result<_>>()?;
                let seeded_tips: Vec<Vec<Vec2>> = rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|handle| candidate.point(*handle).ok_or_else(|| SketchError::Invalid("missing spline derivative handle".into())))
                            .collect()
                    })
                    .collect::<Result<_>>()?;
                let optimized = solidcraft_kernel::curves::fit_point_spline_min_l1_handles(
                    &fit_points,
                    &old_handle_tips,
                    &seeded_tips,
                    &locked_higher_handles,
                    usize::from(degree),
                    usize::from(next_diff),
                    &parameters,
                )
                .map_err(|error| SketchError::Invalid(error.to_string()))?;
                for (row, tips) in rows.iter().zip(optimized) {
                    for (slot, tip) in tips.into_iter().enumerate().skip(1) {
                        let handle = *row.get(slot).ok_or_else(|| SketchError::Invalid("optimized spline derivative slot is missing".into()))?;
                        let Some(point) = candidate.points.get_mut(handle) else {
                            return Err(SketchError::Invalid("optimized spline derivative point is missing".into()));
                        };
                        point.pos = tip;
                    }
                }
            }
            for point in &removed {
                if candidate.points.get(*point).is_some_and(|point| point.fixed || point.link.is_some())
                    || candidate.constraints.iter().any(|constraint| constraint.kind.refers_to_point(*point))
                {
                    return Err(SketchError::Invalid(
                        "remove constraints and fixed points from higher derivative handles before lowering the degree".into(),
                    ));
                }
            }
            let Some(curve) = candidate.curves.get_mut(curve_index) else {
                return Err(SketchError::Invalid("the spline disappeared during degree change".into()));
            };
            let CurveKind::Spline { degree: curve_degree, handles: curve_handles, .. } = &mut curve.kind else {
                return Err(SketchError::Invalid("the spline changed kind during degree change".into()));
            };
            *curve_degree = degree;
            *curve_handles = rows;
            curve.differentiability = Some(next_diff);
        }
        removed.sort_unstable();
        removed.dedup();
        let used: std::collections::BTreeSet<usize> = candidate.curves.iter().flat_map(|curve| curve.kind.point_ids()).collect();
        removed.retain(|point| *point != 0 && !used.contains(point));
        candidate.remove_points(&removed);
        candidate.refresh_spline_derivative_cache()?;
        candidate.validate_spline_handles()?;
        *self = candidate;
        Ok(())
    }

    /// Replace an editable polynomial spline by degree-five, seven or nine fit-point splines,
    /// keeping adjacent source spans together when all derivative handles preserve both spans.
    pub fn convert_spline_to_fit_point(&mut self, curve: usize) -> Result<Vec<String>> {
        let mut candidate = self.clone();
        let ids = candidate.convert_spline_to_fit_point_inner(curve)?;
        *self = candidate;
        Ok(ids)
    }

    fn convert_spline_to_fit_point_inner(&mut self, curve: usize) -> Result<Vec<String>> {
        let source = self.curves.get(curve).ok_or_else(|| SketchError::Invalid("unknown spline".into()))?.clone();
        let CurveKind::Spline { pts, control: _, degree, periodic: false, handles, .. } = &source.kind else {
            return Err(SketchError::Invalid("conversion requires an open spline".into()));
        };
        if source.link.is_some() || self.offset_distance(&source.id).is_some() || self.patterns.iter().any(|pattern| pattern.contains(&source.id)) {
            return Err(SketchError::Invalid("linked, offset or patterned splines cannot be converted".into()));
        }
        if !matches!(&source.kind, CurveKind::Spline { control: true, .. }) {
            return Err(SketchError::Invalid("the spline is already a fit-point spline".into()));
        }
        let segments = self.exact_segs(curve).ok_or_else(|| SketchError::Invalid("the spline has no exact polynomial spans".into()))?;
        let target_degree = [5u8, 7, 9]
            .into_iter()
            .find(|target| *target >= *degree)
            .ok_or_else(|| SketchError::Invalid("the source spline degree cannot be represented by fit-point splines".into()))?;
        let spans: Vec<Vec<Vec2>> = segments.iter().map(|segment| polynomial_controls(segment, target_degree)).collect::<Result<_>>()?;
        if spans.is_empty() {
            return Err(SketchError::Invalid("the spline has no spans to convert".into()));
        }
        let guides = spline_guides(self, std::slice::from_ref(&source.id));
        if spline_curve_constraints(self, &[curve]) || spline_curve_constraints(self, &guides) {
            return Err(SketchError::Invalid("remove constraints on the spline or its handles before converting it".into()));
        }
        let old_parameter_points: Vec<usize> = handles.iter().flatten().copied().collect();
        if spline_constraint_points(self, &old_parameter_points) {
            return Err(SketchError::Invalid("remove constraints on the spline's handles before converting it".into()));
        }
        let construction = source.construction;
        let fit = spline_fit_points(self, pts, &spans, &[])?;
        self.drop_curves(&guides);
        let ids = install_spline_span_groups(self, &source.id, &fit, &spans, target_degree, construction)?;
        remove_orphan_spline_points(self, &old_parameter_points);
        if let CurveKind::Spline { control: true, .. } = source.kind {
            remove_orphan_spline_points(self, pts);
        }
        Ok(ids)
    }

    /// Join two editable open splines at a shared end, keeping adjacent source spans together
    /// when shared derivative handles preserve them and averaging all carried derivatives at the
    /// new joint.
    pub fn join_fit_point_splines(&mut self, a: usize, b: usize, joint: usize) -> Result<Vec<String>> {
        let mut candidate = self.clone();
        let ids = candidate.join_fit_point_splines_inner(a, b, joint)?;
        *self = candidate;
        Ok(ids)
    }

    fn join_fit_point_splines_inner(&mut self, a: usize, b: usize, joint: usize) -> Result<Vec<String>> {
        if a == b {
            return Err(SketchError::Invalid("select two different splines to join".into()));
        }
        let source_a = self.curves.get(a).ok_or_else(|| SketchError::Invalid("unknown spline".into()))?.clone();
        let source_b = self.curves.get(b).ok_or_else(|| SketchError::Invalid("unknown spline".into()))?.clone();
        let (pts_a, degree_a, pts_b, degree_b) = match (&source_a.kind, &source_b.kind) {
            (CurveKind::Spline { pts: pa, degree: da, periodic: false, .. }, CurveKind::Spline { pts: pb, degree: db, periodic: false, .. }) => {
                (pa, *da, pb, *db)
            }
            _ => return Err(SketchError::Invalid("join requires two open splines".into())),
        };
        if source_a.link.is_some()
            || source_b.link.is_some()
            || self.offset_distance(&source_a.id).is_some()
            || self.offset_distance(&source_b.id).is_some()
        {
            return Err(SketchError::Invalid("linked or offset splines cannot be joined".into()));
        }
        if source_a.construction != source_b.construction {
            return Err(SketchError::Invalid("both splines must have the same construction type".into()));
        }
        let groups = {
            let mut groups: Vec<usize> = (0..self.points.len()).collect();
            for constraint in &self.constraints {
                if let ConstraintKind::Coincident { p, q } = constraint.kind {
                    union(&mut groups, p, q);
                }
            }
            groups
        };
        let root = |point: usize| {
            let mut groups = groups.clone();
            find(&mut groups, point)
        };
        let ends_a = [
            *pts_a.first().ok_or_else(|| SketchError::Invalid("empty spline".into()))?,
            *pts_a.last().ok_or_else(|| SketchError::Invalid("empty spline".into()))?,
        ];
        let ends_b = [
            *pts_b.first().ok_or_else(|| SketchError::Invalid("empty spline".into()))?,
            *pts_b.last().ok_or_else(|| SketchError::Invalid("empty spline".into()))?,
        ];
        let shared = [(0usize, 0usize), (0, 1), (1, 0), (1, 1)]
            .into_iter()
            .filter(|(ia, ib)| {
                root(ends_a[*ia]) == root(ends_b[*ib]) || self.point(ends_a[*ia]).zip(self.point(ends_b[*ib])).is_some_and(|(x, y)| x.dist(y) <= 1e-6)
            })
            .collect::<Vec<_>>();
        let [(end_a, end_b)] = shared.as_slice() else { return Err(SketchError::Invalid("the splines must share exactly one endpoint".into())) };
        if root(joint) != root(ends_a[*end_a]) && self.point(joint).zip(self.point(ends_a[*end_a])).is_none_or(|(x, y)| x.dist(y) > 1e-6) {
            return Err(SketchError::Invalid("select their shared endpoint".into()));
        }
        let curves = [a, b];
        let guides = spline_guides(self, &[source_a.id.clone(), source_b.id.clone()]);
        let output_joint = joint;
        let output_root = root(output_joint);
        let external_use = |point: usize| {
            self.curves.iter().enumerate().any(|(index, curve)| index != a && index != b && !guides.contains(&index) && curve.kind.uses(point))
                || self.constraints.iter().any(|constraint| constraint.kind.refers_to_point(point))
        };
        for point in [ends_a[*end_a], ends_b[*end_b]] {
            if point != output_joint && root(point) != output_root && external_use(point) {
                return Err(SketchError::Invalid(
                    "joining nearby spline endpoints would detach other geometry or constraints; make the endpoints coincident first".into(),
                ));
            }
        }
        if spline_curve_constraints(self, &curves) || spline_curve_constraints(self, &guides) {
            return Err(SketchError::Invalid("remove constraints on the splines or their handles before joining them".into()));
        }
        let mut old_parameter_points = Vec::new();
        for source in [&source_a, &source_b] {
            if let CurveKind::Spline { handles, .. } = &source.kind {
                old_parameter_points.extend(handles.iter().flatten().copied());
            }
        }
        if spline_constraint_points(self, &old_parameter_points) {
            return Err(SketchError::Invalid("remove constraints on the spline handles before joining them".into()));
        }
        let degree = [5u8, 7, 9]
            .into_iter()
            .find(|degree| *degree >= degree_a.max(degree_b))
            .ok_or_else(|| SketchError::Invalid("the spline degree is outside the supported range".into()))?;
        let mut spans_a: Vec<Vec<Vec2>> = self
            .exact_segs(a)
            .ok_or_else(|| SketchError::Invalid("the first spline has no exact polynomial spans".into()))?
            .iter()
            .map(|segment| polynomial_controls(segment, degree))
            .collect::<Result<_>>()?;
        let mut spans_b: Vec<Vec<Vec2>> = self
            .exact_segs(b)
            .ok_or_else(|| SketchError::Invalid("the second spline has no exact polynomial spans".into()))?
            .iter()
            .map(|segment| polynomial_controls(segment, degree))
            .collect::<Result<_>>()?;
        if *end_a == 0 {
            spans_a.reverse();
            for span in &mut spans_a {
                span.reverse();
            }
        }
        if *end_b == 1 {
            spans_b.reverse();
            for span in &mut spans_b {
                span.reverse();
            }
        }
        let joint_position = self.point(output_joint).ok_or_else(|| SketchError::Invalid("the selected spline joint has no position".into()))?;
        let last_a = spans_a.last_mut().ok_or_else(|| SketchError::Invalid("the first spline has no spans".into()))?;
        let first_b = spans_b.first_mut().ok_or_else(|| SketchError::Invalid("the second spline has no spans".into()))?;
        let Some(last_control) = last_a.last_mut() else {
            return Err(SketchError::Invalid("the first spline's joint span has no endpoint control".into()));
        };
        *last_control = joint_position;
        let Some(first_control) = first_b.first_mut() else {
            return Err(SketchError::Invalid("the second spline's joint span has no endpoint control".into()));
        };
        *first_control = joint_position;
        let order_count = usize::from(degree.saturating_sub(1)) / 2;
        let derivatives_a = span_endpoint_derivatives(last_a, order_count, true)?;
        let derivatives_b = span_endpoint_derivatives(first_b, order_count, false)?;
        let shared_derivatives: Vec<Vec2> = derivatives_a.iter().zip(derivatives_b).map(|(left, right)| (*left + right) * 0.5).collect();
        set_span_end_derivatives(last_a, &shared_derivatives)?;
        set_span_start_derivatives(first_b, &shared_derivatives)?;
        let mut spans = spans_a;
        let joint_boundary = spans.len();
        spans.extend(spans_b);
        let joint_point = output_joint;
        let mut candidates = pts_a.iter().chain(pts_b).copied().collect::<Vec<_>>();
        candidates.push(joint_point);
        let fit = spline_fit_points(self, &candidates, &spans, &[(joint_boundary, output_joint)])?;
        // Keep the first source's id for the joined spline; remove the other curve and both sets
        // of tangent guides only after the exact spans have been collected.
        let mut remove_curves = guides;
        remove_curves.push(b);
        remove_curves.sort_unstable();
        remove_curves.dedup();
        self.drop_curves(&remove_curves);
        let ids = install_spline_span_groups(self, &source_a.id, &fit, &spans, degree, source_a.construction)?;
        let mut obsolete_points = old_parameter_points;
        if matches!(&source_a.kind, CurveKind::Spline { control: true, .. }) {
            obsolete_points.extend(pts_a.iter().copied());
        }
        if matches!(&source_b.kind, CurveKind::Spline { control: true, .. }) {
            obsolete_points.extend(pts_b.iter().copied());
        }
        remove_orphan_spline_points(self, &obsolete_points);
        Ok(ids)
    }

    /// Split an editable odd-degree fit spline at an existing interior fit point. The old id
    /// names the first half; the second gets a new id. Each half gets independent derivative
    /// handles at the shared point, copied from the original spline's exact values.
    pub fn split_fit_point_spline(&mut self, ci: usize, fit_point: usize) -> Result<(String, String)> {
        let mut candidate = self.clone();
        let pts = candidate.editable_spline(ci)?.to_vec();
        let (degree, periodic, differentiability, has_parameters, construction, fixed, id) = match candidate.curves.get(ci) {
            Some(curve) => match &curve.kind {
                CurveKind::Spline { degree, control: false, periodic, .. } => (
                    *degree,
                    *periodic,
                    curve.spline_differentiability(),
                    curve.fit_parameters.is_some(),
                    curve.construction,
                    curve.fixed,
                    curve.id.clone(),
                ),
                _ => return Err(SketchError::Invalid("split spline requires an open fit-point spline".into())),
            },
            None => return Err(SketchError::Invalid("unknown spline".into())),
        };
        if periodic || !matches!(degree, 3 | 5 | 7 | 9) {
            return Err(SketchError::Invalid("split spline requires an open fit-point spline of degree 3, 5, 7 or 9".into()));
        }
        let at = pts
            .iter()
            .position(|point| *point == fit_point)
            .filter(|at| *at > 0 && *at + 1 < pts.len())
            .ok_or_else(|| SketchError::Invalid("select an interior fit point to split the spline".into()))?;
        if degree == 3 && differentiability == 1 && !has_parameters {
            let positions: Vec<Vec2> = pts
                .iter()
                .map(|point| candidate.point(*point).ok_or_else(|| SketchError::Invalid("missing spline fit point".into())))
                .collect::<Result<_>>()?;
            candidate.add_spline_derivative_rows_in_place(ci, None)?;
            candidate.parameterize_cubic_for_exact_insert(ci, &pts, &positions)?;
        }
        let fit_parameters = candidate.curves.get(ci).and_then(|curve| curve.fit_parameters.clone());
        if fit_parameters.is_some() && candidate.fit_point_parameters(ci).is_none() {
            return Err(SketchError::Invalid("spline parameter values do not match the fit points".into()));
        }
        candidate.add_spline_handles(ci)?;
        let pts = candidate.editable_spline(ci)?.to_vec();
        let curve = candidate.curves.get(ci).ok_or_else(|| SketchError::Invalid("unknown spline".into()))?;
        let old_handles = match &curve.kind {
            CurveKind::Spline { handles, .. } => handles.clone(),
            _ => return Err(SketchError::Invalid("split spline requires an open fit-point spline".into())),
        };
        let helpers: Vec<usize> = candidate
            .curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| (curve.spline_guide_owner() == Some(id.as_str())).then_some(index))
            .collect();
        let segments = candidate.exact_segs(ci).ok_or_else(|| SketchError::Invalid("the spline has no exact spans".into()))?;
        if segments.len() + 1 != pts.len() {
            return Err(SketchError::Invalid("the spline has incomplete exact spans".into()));
        }
        let length_table = crate::curves::point_along_length_table(&segments)
            .ok_or_else(|| SketchError::Invalid("the spline has no measurable exact spans".into()))?;
        let total = *length_table.last().ok_or_else(|| SketchError::Invalid("the spline length table is empty".into()))?;
        let left_length = *length_table.get(at).ok_or_else(|| SketchError::Invalid("the split point has no cumulative length".into()))?;
        let right_length = total - left_length;
        if !total.is_finite() || left_length <= 1e-12 || right_length <= 1e-12 {
            return Err(SketchError::Invalid("the split would create a zero-length spline".into()));
        }
        let mut point_roots: Vec<usize> = (0..candidate.points.len()).collect();
        for constraint in &candidate.constraints {
            if let ConstraintKind::Coincident { p, q } = constraint.kind {
                union(&mut point_roots, p, q);
            }
        }
        let first = *pts.first().ok_or_else(|| SketchError::Invalid("empty spline".into()))?;
        let last = *pts.last().ok_or_else(|| SketchError::Invalid("empty spline".into()))?;
        let first_group = find(&mut point_roots, first);
        let last_group = find(&mut point_roots, last);
        let mut constraint_moves = Vec::new();
        for (index, constraint) in candidate.constraints.iter().enumerate() {
            let (_, curve_refs) = constraint.kind.indices();
            if !curve_refs.contains(&ci) {
                continue;
            }
            let target = match &constraint.kind {
                ConstraintKind::PointOnCurve { p, .. } => {
                    let point = candidate.point(*p).ok_or_else(|| SketchError::Invalid("missing constrained point".into()))?;
                    let distance = |parts: &[Seg2]| {
                        parts.iter().map(|segment| segment.point_at(segment.closest_param(point)).dist(point)).fold(f64::INFINITY, f64::min)
                    };
                    (
                        distance(segments.get(at..).ok_or_else(|| SketchError::Invalid("missing right spline spans".into()))?)
                            < distance(segments.get(..at).ok_or_else(|| SketchError::Invalid("missing left spline spans".into()))?),
                        None,
                    )
                }
                ConstraintKind::PointAlong { at: share, .. } => {
                    let length = share * total;
                    if length < left_length {
                        (false, Some((length / left_length).clamp(0.0, 1.0)))
                    } else {
                        (true, Some(((length - left_length) / right_length).clamp(0.0, 1.0)))
                    }
                }
                ConstraintKind::Tangent { a, b } | ConstraintKind::Smooth { a, b } => {
                    let other = if *a == ci { *b } else { *a };
                    let ends = candidate.curves.get(other).and_then(|curve| curve.kind.ends());
                    let at_first = ends.is_some_and(|(a, b)| find(&mut point_roots, a) == first_group || find(&mut point_roots, b) == first_group);
                    let at_last = ends.is_some_and(|(a, b)| find(&mut point_roots, a) == last_group || find(&mut point_roots, b) == last_group);
                    if at_first == at_last {
                        return Err(SketchError::Invalid("the spline's tangent constraint has no unique end".into()));
                    }
                    (at_last, None)
                }
                _ => return Err(SketchError::Invalid("remove curve-wide constraints before splitting this spline".into())),
            };
            constraint_moves.push((index, target.0, target.1));
        }
        let left_pts = pts.get(..=at).ok_or_else(|| SketchError::Invalid("missing left fit points".into()))?.to_vec();
        let right_pts = pts.get(at..).ok_or_else(|| SketchError::Invalid("missing right fit points".into()))?.to_vec();
        let mut left_handles = old_handles.get(..=at).ok_or_else(|| SketchError::Invalid("incomplete spline derivative handles".into()))?.to_vec();
        let split_row = old_handles.get(at).ok_or_else(|| SketchError::Invalid("missing split derivative row".into()))?;
        // Preserve the original handles on the right half, where the split point becomes the
        // start endpoint. The left half needs independent copies in final-endpoint orientation:
        // odd-order handle tips point outward there, opposite to their interior orientation.
        let split_position = candidate.point(fit_point).ok_or_else(|| SketchError::Invalid("missing split fit point position".into()))?;
        let mut left_joint_row = Vec::with_capacity(split_row.len());
        for (slot, handle) in split_row.iter().copied().enumerate() {
            let order = slot + 1;
            let position = candidate.point(handle).ok_or_else(|| SketchError::Invalid("missing split derivative point".into()))?;
            let left_tip = if order.is_multiple_of(2) { position } else { split_position * 2.0 - position };
            left_joint_row.push(candidate.add_point(left_tip, None)?);
        }
        let Some(left_joint) = left_handles.last_mut() else {
            return Err(SketchError::Invalid("missing split derivative row".into()));
        };
        *left_joint = left_joint_row.clone();
        let right_handles = old_handles.get(at..).ok_or_else(|| SketchError::Invalid("incomplete spline derivative handles".into()))?.to_vec();
        let left = candidate.curve_index(&id).ok_or_else(|| SketchError::Invalid("missing spline".into()))?;
        {
            let Some(curve) = candidate.curves.get_mut(left) else {
                return Err(SketchError::Invalid("the source curve is missing".into()));
            };
            let CurveKind::Spline { pts, handles, .. } = &mut curve.kind else {
                return Err(SketchError::Invalid("the source curve is no longer a spline".into()));
            };
            *pts = left_pts;
            *handles = std::mem::take(&mut left_handles);
            if let Some(parameters) = &fit_parameters {
                curve.fit_parameters =
                    Some(parameters.get(..=at).ok_or_else(|| SketchError::Invalid("missing left spline parameters".into()))?.to_vec());
            }
        }
        let right = candidate
            .add_curve(CurveKind::Spline { pts: right_pts, control: false, degree, periodic: false, nurbs: None, handles: right_handles }, None)?;
        let Some(right_curve) = candidate.curves.get_mut(right) else {
            return Err(SketchError::Invalid("the new spline half is missing".into()));
        };
        right_curve.construction = construction;
        right_curve.fixed = fixed;
        right_curve.differentiability = Some(differentiability);
        if let Some(parameters) = &fit_parameters {
            right_curve.fit_parameters =
                Some(parameters.get(at..).ok_or_else(|| SketchError::Invalid("missing right spline parameters".into()))?.to_vec());
        }
        let right_id = candidate.curves.get(right).map(|curve| curve.id.clone()).ok_or_else(|| SketchError::Invalid("missing split half".into()))?;
        for helper in &helpers {
            let handle_index = old_handles.iter().enumerate().find_map(|(index, row)| {
                let fit = pts.get(index)?;
                row.first()
                    .is_some_and(|handle| candidate.curves.get(*helper).is_some_and(|curve| curve.kind.uses(*handle) && curve.kind.uses(*fit)))
                    .then_some(index)
            });
            if handle_index.is_some_and(|index| index >= at)
                && let Some(guide) = candidate.curves.get_mut(*helper)
                && guide.spline_handle_of.as_deref() == Some(id.as_str())
            {
                guide.spline_handle_of = Some(right_id.clone());
            }
        }
        let fit_at = *pts.get(at).ok_or_else(|| SketchError::Invalid("missing split fit point".into()))?;
        let left_tangent = *left_joint_row.first().ok_or_else(|| SketchError::Invalid("missing split tangent handle".into()))?;
        let left_guide = candidate.add_line_pts(left_tangent, fit_at, None)?;
        if let Some(guide) = candidate.curves.get_mut(left_guide) {
            guide.construction = true;
            guide.spline_handle_of = Some(id.clone());
        }
        for (index, use_right, share) in constraint_moves {
            let Some(constraint) = candidate.constraints.get_mut(index) else { continue };
            match &mut constraint.kind {
                ConstraintKind::PointOnCurve { c, .. } | ConstraintKind::PointAlong { c, .. } if use_right => *c = right,
                ConstraintKind::Tangent { a, b } | ConstraintKind::Smooth { a, b } if use_right => {
                    if *a == left {
                        *a = right;
                    } else if *b == left {
                        *b = right;
                    }
                }
                _ => {}
            }
            if let (Some(value), ConstraintKind::PointAlong { at, .. }) = (share, &mut constraint.kind) {
                *at = value;
            }
        }
        candidate.refresh_spline_derivative_cache()?;
        candidate.validate_spline_handles()?;
        let rebuilt = [id.as_str(), right_id.as_str()]
            .iter()
            .flat_map(|id| candidate.curve_index(id).and_then(|index| candidate.exact_segs(index)).unwrap_or_default())
            .collect::<Vec<_>>();
        if rebuilt.len() != segments.len()
            || rebuilt.iter().zip(&segments).any(|(new, old)| {
                (0..=16).any(|sample| {
                    let t = sample as f64 / 16.0;
                    let original = old.point_at(t);
                    new.point_at(t).dist(original) > 1e-8 * (1.0 + original.x.abs().max(original.y.abs()))
                })
            })
        {
            return Err(SketchError::Invalid("the split could not preserve the exact spline".into()));
        }
        *self = candidate;
        Ok((id, right_id))
    }

    /// Insert a fit point and its dense derivative row into the spline.
    /// Insert a fit point into spline `ci` where the curve passes nearest to `at`, and return its
    /// index. Parameterized Hermite splines split the interval and retain the original curve.
    pub fn insert_spline_point(&mut self, ci: usize, at: Vec2) -> Result<usize> {
        let mut candidate = self.clone();
        let point = candidate.insert_spline_point_in_place(ci, at)?;
        *self = candidate;
        Ok(point)
    }

    /// Convert an unparameterized cubic fit spline to its exact polynomial representation.
    pub fn convert_cubic_fit_point_spline_to_polynomial(&mut self, ci: usize) -> Result<()> {
        let mut candidate = self.clone();
        let source = candidate.curves.get(ci).cloned().ok_or_else(|| SketchError::Invalid("unknown spline".into()))?;
        let CurveKind::Spline { pts, periodic: false, control: false, .. } = &source.kind else {
            return Err(SketchError::Invalid("conversion requires an open cubic fit-point spline".into()));
        };
        if !source.is_chord_scaled_cubic_fit_point_spline() || source.fixed {
            return Err(SketchError::Invalid("conversion requires an editable chord-scaled cubic fit-point spline".into()));
        }
        if source.link.is_some()
            || candidate.offset_distance(&source.id).is_some()
            || candidate.freeform_offsets.iter().any(|offset| offset.source == source.id || offset.output == source.id)
            || candidate.offsets.iter().any(|offset| offset.owns_output(&source.id))
            || candidate.patterns.iter().any(|pattern| pattern.contains(&source.id))
        {
            return Err(SketchError::Invalid("linked, offset or patterned splines cannot be converted".into()));
        }
        let positions: Vec<Vec2> = pts
            .iter()
            .map(|point| candidate.point(*point).ok_or_else(|| SketchError::Invalid("missing spline fit point".into())))
            .collect::<Result<_>>()?;
        let original = candidate.exact_segs(ci).ok_or_else(|| SketchError::Invalid("the spline has no exact spans".into()))?;
        candidate.add_spline_derivative_rows_in_place(ci, None)?;
        candidate.parameterize_cubic_for_exact_insert(ci, pts, &positions)?;
        candidate.validate_spline_handles()?;
        let rebuilt = candidate.exact_segs(ci).ok_or_else(|| SketchError::Invalid("the converted spline has no exact spans".into()))?;
        if !same_cubic_spans(&original, &rebuilt) {
            return Err(SketchError::Invalid("the spline could not be converted without changing its geometry".into()));
        }
        *self = candidate;
        Ok(())
    }

    /// Convert a cubic C1 spline's chord-scaled tangent tips to parameter derivatives and assign
    /// chord-proportional intervals. The resulting Hermite spans are identical to the current
    /// cubic spans, and subdividing one interval preserves its shape exactly.
    fn parameterize_cubic_for_exact_insert(&mut self, ci: usize, points: &[usize], positions: &[Vec2]) -> Result<Vec<f64>> {
        let (curve_id, rows) = match self.curves.get(ci) {
            Some(curve) => match &curve.kind {
                CurveKind::Spline { degree: 3, periodic: false, control: false, handles, .. }
                    if curve.is_chord_scaled_cubic_fit_point_spline() && curve.spline_differentiability() == 1 =>
                {
                    (curve.id.clone(), handles.clone())
                }
                _ => return Err(SketchError::Invalid("the cubic spline cannot be parameterized for exact insertion".into())),
            },
            None => return Err(SketchError::Invalid("unknown spline".into())),
        };
        if rows.len() != points.len() || positions.len() != points.len() || rows.iter().any(|row| row.len() != 1) {
            return Err(SketchError::Invalid("cubic tangent handles do not match the fit points".into()));
        }

        let raw_intervals: Vec<f64> = positions.windows(2).map(|pair| pair[0].dist(pair[1]).max(1e-9)).collect();
        let total: f64 = raw_intervals.iter().sum();
        if !total.is_finite() || total <= 0.0 {
            return Err(SketchError::Invalid("the spline parameter intervals are invalid".into()));
        }
        // The overall scale cancels in the Hermite spans, but sets the size of the stored
        // derivative tips. Give an even series of chords unit intervals so conversion keeps
        // those handles at their original size, regardless of the sketch's units or size.
        let shortest = raw_intervals.iter().copied().fold(f64::INFINITY, f64::min);
        let scale = (raw_intervals.len() as f64 / total).max(1e-10 / shortest).min(crate::MAX_COORD * 0.5 / total);
        let mut parameters = Vec::with_capacity(positions.len());
        parameters.push(0.0);
        for interval in raw_intervals {
            let interval = interval * scale;
            if !interval.is_finite() || interval <= 1e-12 {
                return Err(SketchError::Invalid("the spline parameter intervals are outside the supported range".into()));
            }
            let next = parameters.last().copied().unwrap_or(0.0) + interval;
            if !next.is_finite() || next.abs() > crate::MAX_COORD {
                return Err(SketchError::Invalid("the spline parameter values are outside the supported range".into()));
            }
            parameters.push(next);
        }

        let mut replacements = Vec::with_capacity(rows.len());
        for (index, row) in rows.iter().enumerate() {
            let handle = *row.first().ok_or_else(|| SketchError::Invalid("cubic tangent handle is missing".into()))?;
            let tip = self.point(handle).ok_or_else(|| SketchError::Invalid("missing cubic tangent handle".into()))?;
            let position = *positions.get(index).ok_or_else(|| SketchError::Invalid("missing spline fit point".into()))?;
            let unit = crate::curves::handle_unit(positions, false, index);
            let offset = if index + 1 == positions.len() { position - tip } else { tip - position };
            let derivative = offset / unit / scale;
            let replacement = derivative_handle_tip(position, derivative, 1, index + 1 == positions.len())?;
            replacements.push((handle, replacement));
        }

        let guide_ids: std::collections::BTreeSet<usize> = self
            .curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| (curve.spline_handle_of.as_deref() == Some(curve_id.as_str())).then_some(index))
            .collect();
        for (handle, replacement) in &replacements {
            let current = self.point(*handle).ok_or_else(|| SketchError::Invalid("missing cubic tangent handle".into()))?;
            let tolerance = 1e-12 * (1.0 + current.x.abs().max(current.y.abs()).max(replacement.x.abs()).max(replacement.y.abs()));
            if current.dist(*replacement) <= tolerance {
                continue;
            }
            let constrained_guide = self.constraints.iter().any(|constraint| constraint.kind.indices().1.iter().any(|line| guide_ids.contains(line)));
            let constrained_point = self.constraints.iter().any(|constraint| constraint.kind.refers_to_point(*handle));
            let protected = self.points.get(*handle).is_some_and(|point| point.fixed || point.link.is_some() || point.exprs.is_some());
            if constrained_point || constrained_guide || protected {
                return Err(SketchError::Invalid("exact parameterization would move a fixed or constrained tangent handle".into()));
            }
        }

        for (handle, replacement) in replacements {
            let Some(point) = self.points.get_mut(handle) else {
                return Err(SketchError::Invalid("missing cubic tangent handle".into()));
            };
            point.pos = replacement;
        }
        let Some(curve) = self.curves.get_mut(ci) else { return Err(SketchError::Invalid("unknown spline".into())) };
        curve.fit_parameters = Some(parameters.clone());
        curve.differentiability = Some(1);
        Ok(parameters)
    }

    fn insert_spline_point_in_place(&mut self, ci: usize, at: Vec2) -> Result<usize> {
        let pts = self.editable_spline(ci)?;
        if pts.len() >= crate::curves::MAX_SPLINE_POINTS {
            return Err(SketchError::Invalid(format!("a spline has at most {} points", crate::curves::MAX_SPLINE_POINTS)));
        }
        if !at.is_finite() {
            return Err(SketchError::Invalid("the position must be finite".into()));
        }
        let pos: Vec<Vec2> = pts.iter().map(|i| self.point(*i).ok_or_else(|| SketchError::Unknown(format!("point {i}")))).collect::<Result<_>>()?;
        // A fit spline has one exact piece between each pair of neighbouring fit points.
        let pieces = self.exact_segs(ci).filter(|p| !p.is_empty() && p.len() + 1 == pos.len());
        let pieces = pieces.ok_or_else(|| SketchError::Invalid("the spline has no exact pieces to place a point on".into()))?;
        let (piece, new, slope, local_parameter) = pieces
            .iter()
            .enumerate()
            .map(|(i, seg)| {
                let t = seg.closest_param(at);
                let q = seg.point_at(t);
                (i, q, seg.derivative(t), t, q.dist(at))
            })
            .min_by(|a, b| a.4.total_cmp(&b.4))
            .map(|(i, q, d, t, _)| (i, q, d, t))
            .ok_or_else(|| SketchError::Invalid("the spline has no exact pieces to place a point on".into()))?;
        let size = spread(&pos);
        if [pos.get(piece), pos.get(piece + 1)].into_iter().flatten().any(|p| p.dist(new) <= SAME_POINT * size) {
            return Err(SketchError::Invalid("there is already a spline point there".into()));
        }
        let (degree, continuity, periodic, has_parameters) = match self.curves.get(ci) {
            Some(curve) => match &curve.kind {
                CurveKind::Spline { degree, periodic, .. } => (*degree, curve.spline_differentiability(), *periodic, curve.fit_parameters.is_some()),
                _ => return Err(SketchError::Invalid("unknown spline".into())),
            },
            _ => return Err(SketchError::Invalid("unknown spline".into())),
        };
        if degree == 3 && continuity == 1 && !periodic && !has_parameters {
            self.add_spline_derivative_rows_in_place(ci, None)?;
            self.parameterize_cubic_for_exact_insert(ci, &pts, &pos)?;
        }
        let parameterized = self.curves.get(ci).is_some_and(|curve| curve.fit_parameters.is_some());
        let preserve_exactly = !periodic && (degree != 3 || continuity > 1 || parameterized);
        let old_parameters = if preserve_exactly {
            Some(self.fit_point_parameters(ci).ok_or_else(|| SketchError::Invalid("the spline parameter values are invalid".into()))?)
        } else {
            None
        };
        let (new_handle_tips, inserted_parameters) = if let Some(parameters) = old_parameters {
            let start = *parameters.get(piece).ok_or_else(|| SketchError::Invalid("missing spline parameter".into()))?;
            let end = *parameters.get(piece + 1).ok_or_else(|| SketchError::Invalid("missing spline parameter".into()))?;
            let interval = end - start;
            let controls = segment_controls(pieces.get(piece).ok_or_else(|| SketchError::Invalid("missing spline span".into()))?)?;
            let order_count = usize::from(degree.saturating_sub(1)) / 2;
            let derivatives = solidcraft_kernel::curves::bezier_derivatives_at(&controls, order_count, local_parameter)
                .map_err(|error| SketchError::Invalid(error.to_string()))?;
            let mut tips = Vec::with_capacity(order_count);
            for (slot, derivative) in derivatives.iter().enumerate() {
                let order = slot + 1;
                let parameter_derivative = *derivative
                    / cad_geom::det::powi(
                        interval,
                        i32::try_from(order).map_err(|_| SketchError::Invalid("derivative order is out of range".into()))?,
                    );
                tips.push(derivative_handle_tip(new, parameter_derivative, order, false)?);
            }
            let inserted_parameter = start + interval * local_parameter;
            if !inserted_parameter.is_finite() || inserted_parameter <= start || inserted_parameter >= end {
                return Err(SketchError::Invalid("the selected point is too close to a fit point to split its parameter interval".into()));
            }
            let mut split = Vec::with_capacity(parameters.len() + 1);
            for (index, value) in parameters.iter().copied().enumerate() {
                if index == piece + 1 {
                    split.push(inserted_parameter);
                }
                split.push(value);
            }
            (Some(tips), Some(split))
        } else {
            (None, None)
        };
        let handle = if let Some(tips) = new_handle_tips.as_ref().and_then(|row| row.first()).copied() {
            tips
        } else if degree == 3 {
            let chord = pos.get(piece).zip(pos.get(piece + 1)).map_or(1.0, |(a, b)| a.dist(*b).max(1e-9));
            let unit = pos.get(piece).zip(pos.get(piece + 1)).map_or(1.0, |(a, b)| ((a.dist(new) + new.dist(*b)) / 2.0).max(1e-9));
            new + slope * (unit / chord)
        } else {
            new + slope / 3.0
        };
        let p = self.add_point(new, None)?;
        if let Some(CurveKind::Spline { pts, .. }) = self.curves.get_mut(ci).map(|c| &mut c.kind) {
            pts.insert(piece + 1, p);
        }
        self.add_spline_handle(ci, piece + 1, p, handle, false)?;
        if let (Some(tips), Some(parameters)) = (new_handle_tips, inserted_parameters) {
            let ids = match self.curves.get(ci).map(|curve| &curve.kind) {
                Some(CurveKind::Spline { handles, .. }) => handles.get(piece + 1).cloned().unwrap_or_default(),
                _ => Vec::new(),
            };
            if ids.len() != tips.len() {
                return Err(SketchError::Invalid("the new derivative row does not match the spline degree".into()));
            }
            for (id, tip) in ids.into_iter().zip(tips) {
                let Some(point) = self.points.get_mut(id) else { return Err(SketchError::Invalid("missing newly created derivative handle".into())) };
                point.pos = tip;
            }
            let Some(curve) = self.curves.get_mut(ci) else { return Err(SketchError::Invalid("unknown spline".into())) };
            curve.fit_parameters = Some(parameters);
        }
        self.refresh_spline_derivative_cache()?;
        if preserve_exactly {
            let rebuilt = self.exact_segs(ci).ok_or_else(|| SketchError::Invalid("the updated spline has no exact polynomial spans".into()))?;
            if !insertion_preserves_curve(&pieces, &rebuilt, piece, local_parameter) {
                return Err(SketchError::Invalid("adding the fit point could not preserve the exact spline".into()));
            }
        }
        Ok(p)
    }

    /// Insert the dense derivative row for a new fit point and create a tangent guide when the
    /// spline already has tangent guides.
    fn add_spline_handle(&mut self, ci: usize, at: usize, p: usize, handle: Vec2, last: bool) -> Result<()> {
        let (spline_id, points, degree, periodic, show_guides, polynomial, has_rows) = match self.curves.get(ci) {
            Some(curve) => match &curve.kind {
                CurveKind::Spline { pts, control: false, degree, periodic, handles, .. } => (
                    curve.id.clone(),
                    pts.clone(),
                    *degree,
                    *periodic,
                    self.curves.iter().any(|helper| helper.spline_handle_of.as_deref() == Some(curve.id.as_str())),
                    curve.is_polynomial_fit_point_spline(),
                    !handles.is_empty(),
                ),
                _ => return Ok(()),
            },
            None => return Ok(()),
        };
        if !polynomial && !has_rows && !show_guides {
            return Ok(());
        }
        let fit: Vec<Vec2> = points
            .iter()
            .map(|point| self.point(*point).ok_or_else(|| SketchError::Invalid("missing spline fit point".into())))
            .collect::<Result<_>>()?;
        let mut tips = if polynomial {
            crate::curves::default_polynomial_fit_point_spline_handle_tips(&fit, degree, periodic)?
        } else {
            crate::curves::default_fit_point_spline_handle_tips(&fit, degree, periodic)?
        };
        let insert_at = at.min(tips.len().saturating_sub(1));
        let row = tips.get_mut(insert_at).ok_or_else(|| SketchError::Invalid("new spline point has no derivative row".into()))?;
        let tangent = row.first_mut().ok_or_else(|| SketchError::Invalid("new spline point has no tangent slot".into()))?;
        *tangent = handle;
        let new_row = row.iter().copied().map(|tip| self.add_point(tip, None)).collect::<Result<Vec<_>>>()?;
        if let Some(CurveKind::Spline { handles, .. }) = self.curves.get_mut(ci).map(|curve| &mut curve.kind) {
            handles.insert(insert_at.min(handles.len()), new_row.clone());
        }
        if show_guides {
            let tangent = *new_row.first().ok_or_else(|| SketchError::Invalid("new spline tangent point is missing".into()))?;
            let id = self.fresh("h")?;
            let (a, b) = if last { (tangent, p) } else { (p, tangent) };
            let line = self.add_line_pts(a, b, Some(&id))?;
            if let Some(curve) = self.curves.get_mut(line) {
                curve.construction = true;
                curve.spline_handle_of = Some(spline_id);
            }
        }
        Ok(())
    }

    /// Add `to` to fit spline `ci` as its new first (`at_start`) or last point, and return its
    /// index: the curve runs on from its old end through it. The old end becomes an inner point,
    /// so it must not be joined to anything (another curve, or a constraint on that point or a
    /// tangency of the spline).
    pub fn extend_spline(&mut self, ci: usize, to: Vec2, at_start: bool) -> Result<usize> {
        let pts = self.editable_spline(ci)?;
        if pts.len() >= crate::curves::MAX_SPLINE_POINTS {
            return Err(SketchError::Invalid(format!("a spline has at most {} points", crate::curves::MAX_SPLINE_POINTS)));
        }
        if matches!(self.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Spline { periodic: true, .. })) {
            return Err(SketchError::Invalid("a closed spline has no end to extend".into()));
        }
        if !to.is_finite() {
            return Err(SketchError::Invalid("the position must be finite".into()));
        }
        let end = if at_start { pts.first() } else { pts.last() }.copied().ok_or_else(|| SketchError::Invalid("empty spline".into()))?;
        let joined = self.curves.iter().enumerate().any(|(i, c)| i != ci && c.kind.uses(end))
            || self.constraints.iter().any(|k| {
                let (points, curves) = k.kind.indices();
                points.contains(&end) || (curves.contains(&ci) && matches!(k.kind, ConstraintKind::Tangent { .. } | ConstraintKind::Smooth { .. }))
            });
        if joined {
            return Err(SketchError::Invalid("that end of the spline is joined to other geometry; add the point inside the spline instead".into()));
        }
        let pos: Vec<Vec2> = pts.iter().filter_map(|i| self.point(*i)).collect();
        if pos.iter().any(|p| p.dist(to) <= SAME_POINT * spread(&pos)) {
            return Err(SketchError::Invalid("there is already a spline point there".into()));
        }
        // With tangent handles, the old end becomes an inner point: a last point's handle points
        // back along the curve, an inner one's forward, so it turns about its point. The new end
        // takes a handle along the chord to it.
        let old_end = pos.get(if at_start { 0 } else { pos.len().saturating_sub(1) }).copied().unwrap_or(to);
        let polynomial = self.curves.get(ci).is_some_and(|curve| curve.is_polynomial_fit_point_spline());
        let fit_parameters = self.curves.get(ci).and_then(|curve| curve.fit_parameters.clone());
        if fit_parameters.is_some() && self.fit_point_parameters(ci).is_none() {
            return Err(SketchError::Invalid("the spline parameter values are invalid".into()));
        }
        let extended_parameters = if let Some(mut parameters) = fit_parameters {
            let interval = if at_start {
                parameters.get(1).zip(parameters.first()).map(|(next, first)| next - first)
            } else {
                parameters.last().zip(parameters.get(parameters.len().saturating_sub(2))).map(|(last, previous)| last - previous)
            }
            .filter(|interval| interval.is_finite() && *interval > 1e-12)
            .ok_or_else(|| SketchError::Invalid("the spline parameter intervals are invalid".into()))?;
            if at_start {
                let first = parameters.first().copied().ok_or_else(|| SketchError::Invalid("the spline parameter values are missing".into()))?;
                let value = first - interval;
                if !value.is_finite() || value.abs() > crate::MAX_COORD {
                    return Err(SketchError::Invalid("the spline parameter values are outside the supported range".into()));
                }
                parameters.insert(0, value);
            } else {
                let last = parameters.last().copied().ok_or_else(|| SketchError::Invalid("the spline parameter values are missing".into()))?;
                let value = last + interval;
                if !value.is_finite() || value.abs() > crate::MAX_COORD {
                    return Err(SketchError::Invalid("the spline parameter values are outside the supported range".into()));
                }
                parameters.push(value);
            }
            Some(parameters)
        } else {
            None
        };
        if !at_start
            && let Some(CurveKind::Spline { handles, .. }) = self.curves.get(ci).map(|c| &c.kind)
            && let Some(row) = handles.last()
        {
            for handle in row.iter().enumerate().filter(|(slot, _)| slot.is_multiple_of(2)).map(|(_, handle)| handle) {
                if let Some(point) = self.points.get_mut(*handle) {
                    point.pos = old_end * 2.0 - point.pos;
                }
            }
        }
        let degree = match self.curves.get(ci).map(|curve| &curve.kind) {
            Some(CurveKind::Spline { degree, .. }) => *degree,
            _ => return Err(SketchError::Invalid("unknown spline".into())),
        };
        let along = (to - old_end).normalized().unwrap_or(Vec2::new(1.0, 0.0));
        let handle_scale = old_end.dist(to).max(1e-9) * if degree == 3 && !polynomial { 1.0 } else { 1.0 / 3.0 };
        let handle = to - along * handle_scale;
        let p = self.add_point(to, None)?;
        let count = if let Some(CurveKind::Spline { pts, .. }) = self.curves.get_mut(ci).map(|c| &mut c.kind) {
            if at_start {
                pts.insert(0, p);
            } else {
                pts.push(p);
            }
            pts.len()
        } else {
            0
        };
        self.add_spline_handle(ci, if at_start { 0 } else { count }, p, handle, !at_start)?;
        if let Some(parameters) = extended_parameters
            && let Some(curve) = self.curves.get_mut(ci)
        {
            curve.fit_parameters = Some(parameters);
        }
        self.refresh_spline_derivative_cache()?;
        Ok(p)
    }

    /// Take point `p` out of spline `ci` (#10783), and return whether the point itself went too.
    /// The spline runs through (or over) its other points, and keeps its curve index, so
    /// constraints on the curve and on its other points stay. The point goes with the constraints
    /// on it, unless another curve uses it (it stays, for that curve) or it is the origin.
    ///
    /// The spline keeps at least 2 points (a closed one 3 besides its closing point, which stays).
    /// An end of an open spline joined to other geometry stays, as for [`Sketch::extend_spline`]:
    /// the spline would no longer end where it is joined.
    pub fn remove_spline_point(&mut self, ci: usize, p: usize) -> Result<bool> {
        let curve = self.curves.get(ci).ok_or_else(|| SketchError::Unknown(format!("curve {ci}")))?;
        let CurveKind::Spline { pts, periodic, control, nurbs, handles, .. } = &curve.kind else {
            return Err(SketchError::WrongKind(curve.id.clone(), "only a spline has points to remove".into()));
        };
        if *control && *periodic {
            return Err(SketchError::Invalid("not supported yet: removing a control point from a closed control spline".into()));
        }
        if nurbs.is_some() {
            return Err(SketchError::Invalid("a spline with its own knots keeps every control point: its knots would no longer fit the rest".into()));
        }
        let (pts, periodic, stored_handles) = (pts.clone(), *periodic, handles.clone());
        let fit_parameters = curve.fit_parameters.clone();
        if fit_parameters.is_some() && self.fit_point_parameters(ci).is_none() {
            return Err(SketchError::Invalid("spline parameter values do not match the fit points".into()));
        }
        if curve.link.is_some() {
            return Err(SketchError::Invalid("a projected spline follows its source; its points can't be removed".into()));
        }
        if self.is_freeform_offset_output(&curve.id) {
            return Err(SketchError::Invalid("an offset spline follows its source; break the offset association first".into()));
        }
        if self.is_linked_freeform_offset_source(&curve.id) {
            return Err(SketchError::Invalid(
                "not supported yet: removing a point from a spline that has an offset; break the offset association first".into(),
            ));
        }
        if self.patterns.iter().any(|pattern| pattern.contains(&curve.id)) {
            return Err(SketchError::Invalid("not supported yet: removing a point from a patterned spline".into()));
        }
        let at = match pts.iter().enumerate().filter(|(_, q)| **q == p).map(|(i, _)| i).collect::<Vec<_>>().as_slice() {
            [] => return Err(SketchError::Invalid(format!("that point isn't one of {}'s points", curve.id))),
            [at] => *at,
            _ => return Err(SketchError::Invalid("that point closes the spline; remove another one".into())),
        };
        let last = pts.len().saturating_sub(1);
        if periodic && (at == 0 || at == last) {
            return Err(SketchError::Invalid("a closed spline's closing point stays; remove another one".into()));
        }
        if pts.len() < if periodic { 5 } else { 3 } {
            return Err(SketchError::Invalid(format!("a spline keeps at least {} points", if periodic { 3 } else { 2 })));
        }
        // The spline's own tangent handle lines (#6502) and control polygon sides are part of it,
        // not other geometry.
        let spline_id = curve.id.clone();
        let own = |c: &crate::model::Curve| c.spline_guide_owner() == Some(spline_id.as_str());
        if !periodic && (at == 0 || at == last) {
            let joined = self.curves.iter().enumerate().any(|(i, c)| i != ci && !own(c) && c.kind.uses(p))
                || self.constraints.iter().any(|k| {
                    let (points, curves) = k.kind.indices();
                    points.contains(&p) || (curves.contains(&ci) && matches!(k.kind, ConstraintKind::Tangent { .. } | ConstraintKind::Smooth { .. }))
                });
            if joined {
                return Err(SketchError::Invalid(
                    "that end of the spline is joined to other geometry or held by a constraint; remove those first".into(),
                ));
            }
        }
        let final_tip_replacements = if !periodic && at == last {
            let final_fit_point = *pts.get(last - 1).ok_or_else(|| SketchError::Invalid("the new final fit point is missing".into()))?;
            let final_position = self.point(final_fit_point).ok_or_else(|| SketchError::Invalid("the new final fit point has no position".into()))?;
            let row = stored_handles.get(last - 1).cloned().unwrap_or_default();
            let mut guides = std::collections::BTreeSet::new();
            for (index, guide) in self.curves.iter().enumerate().filter(|(_, guide)| own(guide)) {
                if row.iter().any(|handle| guide.kind.uses(*handle) && guide.kind.uses(final_fit_point)) {
                    guides.insert(index);
                }
            }
            let mut replacements = Vec::new();
            for (slot, handle) in row.into_iter().enumerate() {
                let order = slot + 1;
                if order.is_multiple_of(2) {
                    continue;
                }
                let current = self.point(handle).ok_or_else(|| SketchError::Invalid("the final derivative handle has no position".into()))?;
                let replacement = final_position * 2.0 - current;
                if !replacement.is_finite() || replacement.x.abs() >= crate::MAX_COORD || replacement.y.abs() >= crate::MAX_COORD {
                    return Err(SketchError::Invalid("reorienting the final derivative handle would exceed the coordinate range".into()));
                }
                let scale = 1.0 + current.x.abs().max(current.y.abs()).max(replacement.x.abs()).max(replacement.y.abs());
                if current.dist(replacement) <= 1e-12 * scale {
                    continue;
                }
                let protected = self.points.get(handle).is_some_and(|point| point.fixed || point.link.is_some() || point.exprs.is_some())
                    || self.constraints.iter().any(|constraint| constraint.kind.refers_to_point(handle))
                    || self.curves.iter().enumerate().any(|(index, curve)| index != ci && !own(curve) && curve.kind.uses(handle))
                    || self.constraints.iter().any(|constraint| constraint.kind.indices().1.iter().any(|curve| guides.contains(curve)));
                if protected {
                    return Err(SketchError::Invalid(
                        "remove constraints and fixed or linked derivative handles before removing the spline endpoint".into(),
                    ));
                }
                replacements.push((handle, replacement));
            }
            replacements
        } else {
            Vec::new()
        };
        // A control polygon (#34855) follows the spline: the sides at the point go, and an inner
        // point's two neighbours get one side across it. The other sides stay, with their names
        // and the constraints on them.
        let sides: Vec<usize> = self
            .curves
            .iter()
            .enumerate()
            .filter(|(_, c)| c.spline_control_polygon_of.as_deref() == Some(spline_id.as_str()) && c.kind.uses(p))
            .map(|(i, _)| i)
            .collect();
        let across = if sides.is_empty() || at == 0 || at == last { None } else { pts.get(at - 1).copied().zip(pts.get(at + 1).copied()) };
        if across.is_some_and(|(a, b)| a == b) {
            return Err(SketchError::Invalid("removing that point would put the same control point twice in a row; remove another one".into()));
        }
        let mut left = pts;
        left.remove(at);
        if periodic {
            let pos: Vec<Vec2> =
                left.iter().map(|i| self.point(*i).ok_or_else(|| SketchError::Unknown(format!("point {i}")))).collect::<Result<_>>()?;
            crate::periodic::validate_periodic_points(&pos)?;
        }
        let across = match across {
            Some((a, b)) => Some((a, b, self.fresh("h")?)),
            None => None,
        };
        for (handle, replacement) in final_tip_replacements {
            let Some(point) = self.points.get_mut(handle) else {
                return Err(SketchError::Invalid("the final derivative handle disappeared".into()));
            };
            point.pos = replacement;
        }
        // The point's tangent handle (#6502) goes with it: the handle point, and the construction
        // line from the point to it.
        let mut derivative_handles = Vec::new();
        if let Some(CurveKind::Spline { pts, handles, .. }) = self.curves.get_mut(ci).map(|c| &mut c.kind) {
            *pts = left;
            if at < handles.len() {
                derivative_handles = handles.remove(at);
            }
        }
        if let Some(parameters) = fit_parameters {
            let reduced = parameters.into_iter().enumerate().filter_map(|(index, value)| (index != at).then_some(value)).collect();
            if let Some(curve) = self.curves.get_mut(ci) {
                curve.fit_parameters = Some(reduced);
            }
        }
        if let Some(h) = derivative_handles.first().copied() {
            let lines: Vec<usize> =
                self.curves.iter().enumerate().filter(|(_, c)| own(c) && c.kind.uses(h) && c.kind.uses(p)).map(|(i, _)| i).collect();
            self.drop_curves(&lines);
        }
        let derivative_handles: Vec<usize> = derivative_handles.into_iter().filter(|h| *h != 0 && !self.point_used_by_curve(*h)).collect();
        if !sides.is_empty() {
            self.drop_curves(&sides);
        }
        if let Some((a, b, name)) = across {
            let line = self.add_line_pts(a, b, Some(&name))?;
            if let Some(side) = self.curves.get_mut(line) {
                side.construction = true;
                side.spline_control_polygon_of = Some(spline_id.clone());
            }
        }
        // The origin (point 0) is never removed.
        if p == 0 || self.point_used_by_curve(p) {
            let gone = derivative_handles;
            if !gone.is_empty() {
                self.keep_ties_through(&gone);
                self.remove_points(&gone);
            }
            return Ok(false);
        }
        let gone: Vec<usize> = std::iter::once(p).chain(derivative_handles).collect();
        self.keep_ties_through(&gone);
        self.remove_points(&gone);
        Ok(true)
    }

    /// Reverse spline `ci`'s direction: its last point becomes its first and the curve runs the
    /// other way along the same path. Its points are reversed in place, so every point, and every
    /// constraint on them and on the curve, stays. The shape doesn't change: a fit spline's chord
    /// lengths and natural ends, a control point spline's mirrored knots and reversed weights,
    /// and a closed spline's cyclic fit read the same both ways.
    pub fn reverse_spline(&mut self, ci: usize) -> Result<()> {
        let curve = self.curves.get(ci).ok_or_else(|| SketchError::Unknown(format!("curve {ci}")))?;
        if !matches!(curve.kind, CurveKind::Spline { .. }) {
            return Err(SketchError::WrongKind(curve.id.clone(), "only a spline can be reversed".into()));
        }
        if curve.link.is_some() {
            return Err(SketchError::Invalid("a projected spline follows its source; it can't be reversed on its own".into()));
        }
        let id = curve.id.as_str();
        // An offset's side is taken along its sources' directions.
        let offset = self.freeform_offsets.iter().any(|o| o.source == id || o.output == id)
            || self.freeform_chain_offsets.iter().any(|o| o.sources.iter().any(|(source, _)| source == id) || o.outputs.iter().any(|out| out == id))
            || self.offsets.iter().any(|o| o.sources.iter().any(|(source, _)| source == id) || o.owns_output(id));
        if offset {
            return Err(SketchError::Invalid("the spline is part of an offset; break the offset association first".into()));
        }
        let fit_point_count = match &curve.kind {
            CurveKind::Spline { pts, .. } => pts.len(),
            _ => return Err(SketchError::Invalid("only a spline can be reversed".into())),
        };
        let reversed_parameters = if let Some(parameters) = curve.fit_parameters.as_ref() {
            let first = parameters.first().copied().ok_or_else(|| SketchError::Invalid("spline parameter values are missing".into()))?;
            let last = parameters.last().copied().ok_or_else(|| SketchError::Invalid("spline parameter values are missing".into()))?;
            if parameters.len() != fit_point_count {
                return Err(SketchError::Invalid("spline parameter values do not match the fit points".into()));
            }
            let values: Vec<f64> = parameters.iter().rev().map(|value| first + (last - value)).collect();
            if values.iter().any(|value| !value.is_finite() || value.abs() > crate::MAX_COORD)
                || values.windows(2).any(|pair| pair.first().zip(pair.get(1)).is_none_or(|(previous, next)| next <= previous))
            {
                return Err(SketchError::Invalid("reversed spline parameter values are invalid".into()));
            }
            Some(values)
        } else {
            None
        };
        let mut mirrored = Vec::new();
        if let Some(curve) = self.curves.get_mut(ci) {
            let CurveKind::Spline { pts, handles, periodic, nurbs, .. } = &mut curve.kind else {
                return Err(SketchError::Invalid("only a spline can be reversed".into()));
            };
            pts.reverse();
            if let Some(knots) = nurbs {
                *knots = knots.reversed();
            }
            if !handles.is_empty() {
                if *periodic {
                    // The closing point repeats the first, which keeps its place: the handles of
                    // the others run the other way after it.
                    if handles.len() > 1 {
                        handles[1..].reverse();
                    }
                    mirrored.extend(pts.iter().zip(handles.iter()).flat_map(|(point, row)| {
                        row.iter().enumerate().filter(|(slot, _)| !(slot + 1).is_multiple_of(2)).map(move |(_, handle)| (*point, *handle))
                    }));
                } else {
                    // An open spline's end handles already point the other way along the curve;
                    // its inner ones turn about their points.
                    handles.reverse();
                    let n = handles.len();
                    mirrored.extend(pts.iter().zip(handles.iter()).enumerate().filter(|(i, _)| *i != 0 && *i + 1 != n).flat_map(
                        |(_, (point, row))| {
                            row.iter().enumerate().filter(|(slot, _)| !(slot + 1).is_multiple_of(2)).map(move |(_, handle)| (*point, *handle))
                        },
                    ));
                }
            }
            curve.fit_parameters = reversed_parameters;
        }
        for (p, h) in mirrored {
            if let Some(at) = self.point(p)
                && let Some(q) = self.points.get_mut(h)
            {
                q.pos = at * 2.0 - q.pos;
            }
        }
        Ok(())
    }

    /// The points of an editable fit spline `ci`.
    fn editable_spline(&self, ci: usize) -> Result<Vec<usize>> {
        let curve = self.curves.get(ci).ok_or_else(|| SketchError::Unknown(format!("curve {ci}")))?;
        let CurveKind::Spline { pts, control, .. } = &curve.kind else {
            return Err(SketchError::WrongKind(curve.id.clone(), "only a spline takes another point".into()));
        };
        if *control {
            return Err(SketchError::Invalid(
                "not supported yet: adding a point to a control point spline (it would reshape the whole curve)".into(),
            ));
        }
        if curve.link.is_some() {
            return Err(SketchError::Invalid("a projected spline follows its source; it takes no points of its own".into()));
        }
        if self.is_freeform_offset_output(&curve.id) {
            return Err(SketchError::Invalid("an offset spline follows its source; break the offset association first".into()));
        }
        if self.is_linked_freeform_offset_source(&curve.id) {
            return Err(SketchError::Invalid(
                "not supported yet: adding a point to a spline that has an offset; break the offset association first".into(),
            ));
        }
        if self.patterns.iter().any(|p| p.contains(&curve.id)) {
            return Err(SketchError::Invalid("not supported yet: adding a point to a patterned spline".into()));
        }
        Ok(pts.clone())
    }
}

/// The size of a set of points (its bounding box diagonal, at least 1 mm).
fn spread(pos: &[Vec2]) -> f64 {
    let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for p in pos {
        lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    if lo.is_finite() && hi.is_finite() { lo.dist(hi).max(1.0) } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    #[test]
    fn solver_owned_tangent_guides_cannot_be_constrained_as_independent_lines() {
        let mut sketch = Sketch::new();
        let fit = [v(0.0, 0.0), v(1.0, 1.0), v(2.0, 0.0)].into_iter().map(|p| sketch.add_point(p, None).unwrap()).collect();
        let spline = sketch
            .add_curve(CurveKind::Spline { pts: fit, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, Some("c2"))
            .unwrap();
        sketch.curves[spline].fit_parameters = Some(vec![0.0, 1.0, 2.0]);
        sketch.curves[spline].differentiability = Some(2);
        sketch.add_spline_handles(spline).unwrap();
        let guides: Vec<usize> = sketch
            .curves
            .iter()
            .enumerate()
            .filter_map(|(index, curve)| (curve.spline_handle_of.as_deref() == Some("c2")).then_some(index))
            .collect();
        assert_eq!(guides.len(), 3);
        let owned = sketch.noneditable_derivative_points();
        let owned_guide = guides
            .iter()
            .copied()
            .find(|guide| sketch.curves[*guide].kind.point_ids().into_iter().any(|point| owned.contains(&point)))
            .expect("the C2 middle guide ends at a solver-owned derivative");
        let editable_guide = guides.iter().copied().find(|guide| *guide != owned_guide).expect("an editable tangent guide");

        sketch.add_constraint(ConstraintKind::Horizontal { l: editable_guide }, None).unwrap();
        let on_spline = sketch.add_point(v(1.0, 0.5), None).unwrap();
        sketch.add_constraint(ConstraintKind::PointAlong { p: on_spline, c: spline, at: 0.5 }, None).unwrap();
        assert!(sketch.validate_spline_handles().is_ok(), "editable guide and spline constraints remain valid");

        sketch.add_constraint(ConstraintKind::Horizontal { l: owned_guide }, None).unwrap();
        assert!(sketch.validate_spline_handles().is_err(), "a solver-owned tangent guide cannot be constrained independently");
    }

    #[test]
    fn join_preserves_the_selected_joint_id_and_connected_geometry() {
        let mut sketch = Sketch::new();
        let first_start = sketch.add_point(v(0.0, 0.0), None).unwrap();
        let first_end = sketch.add_point(v(10.0, 0.0), None).unwrap();
        let second_start = sketch.add_point(v(10.0000005, 0.0), None).unwrap();
        let second_end = sketch.add_point(v(20.0, 0.0), None).unwrap();
        let first = sketch
            .add_curve(
                CurveKind::Spline { pts: vec![first_start, first_end], control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() },
                None,
            )
            .unwrap();
        let second = sketch
            .add_curve(
                CurveKind::Spline {
                    pts: vec![second_start, second_end],
                    control: false,
                    degree: 3,
                    periodic: false,
                    nurbs: None,
                    handles: Vec::new(),
                },
                None,
            )
            .unwrap();
        let tail = sketch.add_point(v(10.0, 5.0), None).unwrap();
        sketch.add_line_pts(first_end, tail, None).unwrap();

        let joined = sketch.join_fit_point_splines(first, second, first_end).unwrap();
        assert!(joined.iter().any(|id| { sketch.curve_index(id).is_some_and(|index| sketch.curves[index].kind.uses(first_end)) }));
        assert!(
            sketch
                .curves
                .iter()
                .any(|curve| { curve.id != joined[0] && curve.kind.uses(first_end) && !matches!(&curve.kind, CurveKind::Spline { .. }) })
        );
        let exact = sketch.exact_segs(sketch.curve_index(&joined[0]).unwrap()).unwrap();
        assert_eq!(exact.first().unwrap().start(), v(0.0, 0.0));
        assert_eq!(exact.last().unwrap().end(), v(20.0, 0.0));
    }

    #[test]
    fn join_refuses_selected_joint_that_would_detach_other_geometry() {
        let mut sketch = Sketch::new();
        let first_start = sketch.add_point(v(0.0, 0.0), None).unwrap();
        let first_end = sketch.add_point(v(10.0, 0.0), None).unwrap();
        let second_start = sketch.add_point(v(10.0000005, 0.0), None).unwrap();
        let second_end = sketch.add_point(v(20.0, 0.0), None).unwrap();
        let first = sketch
            .add_curve(
                CurveKind::Spline { pts: vec![first_start, first_end], control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() },
                None,
            )
            .unwrap();
        let second = sketch
            .add_curve(
                CurveKind::Spline {
                    pts: vec![second_start, second_end],
                    control: false,
                    degree: 3,
                    periodic: false,
                    nurbs: None,
                    handles: Vec::new(),
                },
                None,
            )
            .unwrap();
        let tail = sketch.add_point(v(10.0, 5.0), None).unwrap();
        sketch.add_line_pts(first_end, tail, None).unwrap();
        let before = sketch.clone();

        assert!(sketch.join_fit_point_splines(first, second, second_start).is_err());
        assert_eq!(sketch, before, "a refused join must leave connected geometry intact");
    }

    #[test]
    fn join_refuses_a_spline_that_exceeds_the_document_point_limit() {
        let mut sketch = Sketch::new();
        let first_points: Vec<usize> = (0..251).map(|x| sketch.add_point(v(x as f64, 0.0), None).unwrap()).collect();
        let joint = *first_points.last().unwrap();
        let mut second_points = vec![joint];
        second_points.extend((251..501).map(|x| sketch.add_point(v(x as f64, 0.0), None).unwrap()));
        let first = sketch
            .add_curve(CurveKind::Spline { pts: first_points, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        let second = sketch
            .add_curve(CurveKind::Spline { pts: second_points, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        let before = sketch.clone();

        let error = sketch.join_fit_point_splines(first, second, joint).unwrap_err();

        assert!(error.to_string().contains("at most 500 points"), "{error}");
        assert_eq!(sketch, before, "a refused join leaves both source splines unchanged");
    }

    #[test]
    fn split_remaps_point_along_with_the_solver_length_measure() {
        let mut sketch = Sketch::new();
        let fit = [v(0.0, 0.0), v(8.0, 12.0), v(8.0, 36.0)].into_iter().map(|point| sketch.add_point(point, None).unwrap()).collect::<Vec<_>>();
        let curve = sketch
            .add_curve(CurveKind::Spline { pts: fit.clone(), control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        if let Some(curve) = sketch.curves.get_mut(curve) {
            curve.fit_parameters = Some(vec![0.0, 1.0, 2.0]);
            curve.differentiability = Some(1);
        }
        sketch.add_spline_handles(curve).unwrap();
        let rows = match &sketch.curves[curve].kind {
            CurveKind::Spline { handles, .. } => handles.clone(),
            _ => panic!("fit-point spline"),
        };
        for (handle, tip) in [v(4.0, 0.0), v(8.0, 20.0), v(8.0, 28.0)].into_iter().enumerate() {
            let point = *rows.get(handle).and_then(|row| row.first()).unwrap();
            sketch.points[point].pos = tip;
        }
        let segments = sketch.exact_segs(curve).unwrap();
        assert_eq!(segments.len(), 2);
        let before = crate::curves::point_along(&segments, 0.5).unwrap();
        assert!(before.y > 16.0, "the 64-chord measure places this point just above y=16: {before:?}");
        let point = sketch.add_point(before, None).unwrap();
        sketch.add_constraint(ConstraintKind::PointAlong { p: point, c: curve, at: 0.5 }, None).unwrap();

        sketch.split_fit_point_spline(curve, fit[1]).unwrap();
        let (side, share) = sketch
            .constraints
            .iter()
            .find_map(|constraint| match &constraint.kind {
                ConstraintKind::PointAlong { p, c, at } if *p == point => Some((*c, *at)),
                _ => None,
            })
            .unwrap();
        let after_segments = sketch.exact_segs(side).unwrap();
        let after = crate::curves::point_along(&after_segments, share).unwrap();
        assert!(before.dist(after) < 1e-8, "PointAlong moved from {before:?} to {after:?}");
    }

    #[test]
    fn split_copies_construction_and_fixed_flags_to_both_halves() {
        for (construction, fixed) in [(true, false), (false, true), (true, true), (false, false)] {
            let mut sketch = Sketch::new();
            let fit = [v(0.0, 0.0), v(10.0, 8.0), v(20.0, 0.0)].into_iter().map(|point| sketch.add_point(point, None).unwrap()).collect::<Vec<_>>();
            let curve = sketch
                .add_curve(CurveKind::Spline { pts: fit.clone(), control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
                .unwrap();
            if let Some(curve) = sketch.curves.get_mut(curve) {
                curve.construction = construction;
                curve.fixed = fixed;
            }

            let (left_id, right_id) = sketch.split_fit_point_spline(curve, fit[1]).unwrap();
            for id in [left_id, right_id] {
                let index = sketch.curve_index(&id).unwrap();
                assert_eq!(sketch.curves[index].construction, construction);
                assert_eq!(sketch.curves[index].fixed, fixed);
            }
        }
    }

    fn straight_polynomial_cubic() -> (Sketch, usize, Vec<usize>, usize) {
        let mut sketch = Sketch::new();
        let fit = [v(0.0, 0.0), v(10.0, 0.0), v(20.0, 0.0)].into_iter().map(|point| sketch.add_point(point, None).unwrap()).collect::<Vec<_>>();
        let curve = sketch
            .add_curve(CurveKind::Spline { pts: fit.clone(), control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        if let Some(curve) = sketch.curves.get_mut(curve) {
            curve.fit_parameters = Some(vec![0.0, 1.0, 2.0]);
            curve.differentiability = Some(1);
        }
        sketch.add_spline_handles(curve).unwrap();
        let handle = match &sketch.curves[curve].kind {
            CurveKind::Spline { handles, .. } => *handles.get(1).and_then(|row| row.first()).unwrap(),
            _ => panic!("fit-point spline"),
        };
        (sketch, curve, fit, handle)
    }

    #[test]
    fn increasing_polynomial_fit_spline_degree_keeps_fit_points_and_tangents_and_bounds_higher_handles() {
        let mut sketch = Sketch::new();
        let fit =
            [v(0.0, 0.0), v(2.0, 3.0), v(5.0, -1.0), v(8.0, 2.0)].into_iter().map(|point| sketch.add_point(point, None).unwrap()).collect::<Vec<_>>();
        let curve = sketch
            .add_curve(CurveKind::Spline { pts: fit.clone(), control: false, degree: 5, periodic: false, nurbs: None, handles: Vec::new() }, None)
            .unwrap();
        sketch.curves[curve].fit_parameters = Some(vec![0.0, 1.0, 2.0, 3.0]);
        sketch.curves[curve].differentiability = Some(4);
        sketch.add_spline_handles(curve).unwrap();
        sketch.refresh_spline_derivative_cache().unwrap();

        let old_rows = match &sketch.curves[curve].kind {
            CurveKind::Spline { handles, .. } => handles.clone(),
            _ => panic!("polynomial fit-point spline"),
        };
        let old_fit: Vec<Vec2> = fit.iter().map(|point| sketch.point(*point).unwrap()).collect();
        let old_tangents: Vec<Vec2> = old_rows.iter().map(|row| sketch.point(row[0]).unwrap()).collect();
        let mut largest_old_coordinate: f64 = 0.0;
        for (row, point) in old_rows.iter().zip(&old_fit) {
            for handle in row {
                let offset = sketch.point(*handle).unwrap() - *point;
                largest_old_coordinate = largest_old_coordinate.max(offset.x.abs()).max(offset.y.abs());
            }
        }

        sketch.change_fit_point_spline_degree(&[curve], 7).unwrap();

        let curve_data = &sketch.curves[curve];
        assert_eq!(curve_data.spline_differentiability(), 5);
        let new_rows = match &curve_data.kind {
            CurveKind::Spline { degree: 7, handles, .. } => handles,
            _ => panic!("degree-seven polynomial fit-point spline"),
        };
        for (index, point) in fit.iter().enumerate() {
            assert_eq!(sketch.point(*point), Some(old_fit[index]), "fit points are preserved");
            assert_eq!(sketch.point(new_rows[index][0]), Some(old_tangents[index]), "tangent handles are preserved");
            for handle in new_rows[index].iter().skip(1) {
                let offset = sketch.point(*handle).unwrap() - old_fit[index];
                assert!(offset.x.abs() <= 20.0 * largest_old_coordinate + 1e-9);
                assert!(offset.y.abs() <= 20.0 * largest_old_coordinate + 1e-9);
            }
        }
        let segments = sketch.exact_segs(curve).unwrap();
        for pair in segments.windows(2) {
            let left = segment_derivatives(&pair[0], 5, true, 1.0).unwrap();
            let right = segment_derivatives(&pair[1], 5, false, 1.0).unwrap();
            for order in 0..5 {
                assert!(left[order].dist(right[order]) < 1e-5, "degree change preserves C5 continuity through derivative {}", order + 1);
            }
        }
    }

    #[test]
    fn removing_an_endpoint_reorients_the_new_final_tangent_and_refuses_a_fixed_tip() {
        let (mut sketch, curve, fit, handle) = straight_polynomial_cubic();
        let joint = sketch.point(fit[1]).unwrap();
        let old_tip = sketch.point(handle).unwrap();
        let expected_tip = joint * 2.0 - old_tip;
        assert!(old_tip.dist(expected_tip) > 1.0);
        let constraint = sketch.add_constraint(ConstraintKind::Fix { p: handle }, None).unwrap();
        let before = sketch.clone();
        assert!(sketch.remove_spline_point(curve, fit[2]).is_err());
        assert_eq!(sketch, before, "a protected derivative tip cannot be moved by a refused removal");
        sketch.constraints.retain(|item| item.id != constraint);

        assert_eq!(sketch.remove_spline_point(curve, fit[2]), Ok(true));
        let final_handle = match &sketch.curves[curve].kind {
            CurveKind::Spline { handles, .. } => *handles.last().and_then(|row| row.first()).unwrap(),
            _ => panic!("fit-point spline"),
        };
        // Removing a point compacts point indices; the final handle's location is the stable property.
        assert!(sketch.point(final_handle).unwrap().dist(expected_tip) < 1e-9);
        let final_span = sketch.exact_segs(curve).unwrap().pop().unwrap();
        assert!(final_span.point_at(0.9).x < 10.0, "the curve must approach its endpoint monotonically");
    }
}
