// Written for solidcorex. Apache-2.0.
//! The geometry records' structure: numbers, radii, knots, weights, nesting, forms, intervals
//! and the item budget. The pin's `Brep::validate` (not its text): same rules, same order.

use core::f64::consts::{FRAC_PI_2, TAU};

use super::{
    Brep, Curve, MAX_DEPTH, MAX_SPLINE_CONTROLS, MAX_SPLINE_DEGREE, Site, StructureCause as C,
    StructureError, Surface, SweepWhy, blend,
};
use crate::record::sweep::{
    MAX_HALF_ANGLE, MAX_LAW, MAX_STATIONS, SweepDefinition, SweepMap, SweepMotion,
};
use crate::record::{Curve2, Frame, Loop};

type R = Result<(), C>;

/// The items counted so far and the most allowed.
pub(super) struct Budget {
    used: usize,
    limit: usize,
}

impl Budget {
    pub(super) const fn new(limit: usize) -> Self {
        Self { used: 0, limit }
    }

    pub(super) fn add(&mut self, n: usize) -> R {
        self.used = self.used.checked_add(n).ok_or(C::Budget)?;
        if self.used <= self.limit {
            Ok(())
        } else {
            Err(C::Budget)
        }
    }
}

fn numbers(values: impl IntoIterator<Item = f64>) -> R {
    if values.into_iter().all(|v| v.is_finite() && v.abs() <= 1e12) {
        Ok(())
    } else {
        Err(C::Coordinate)
    }
}

fn points<const N: usize>(values: &[[f64; N]], b: &mut Budget) -> R {
    b.add(values.len())?;
    numbers(values.iter().flatten().copied())
}

fn knots(values: &[f64], count: usize, b: &mut Budget) -> R {
    b.add(values.len())?;
    numbers(values.iter().copied())?;
    let degree = values
        .len()
        .checked_sub(count.saturating_add(1))
        .ok_or(C::SplineShape)?;
    if !((2..=MAX_SPLINE_CONTROLS).contains(&count)
        && (1..=MAX_SPLINE_DEGREE).contains(&degree)
        && degree < count)
    {
        return Err(C::SplineShape);
    }
    if !values.windows(2).all(|w| matches!(w, [a, b] if a <= b)) {
        return Err(C::UnorderedKnots);
    }
    if values.get(degree) >= values.get(count) {
        return Err(C::EmptyDomain);
    }
    let mut run = 1;
    for pair in values.windows(2) {
        run = if matches!(pair, [a, b] if a == b) {
            run + 1
        } else {
            1
        };
        if run > degree + 1 {
            return Err(C::KnotMultiplicity);
        }
    }
    Ok(())
}

fn weights(values: &[[f64; 4]]) -> R {
    if values.iter().all(|p| p[3] >= 1e-12) {
        Ok(())
    } else {
        Err(C::Weight)
    }
}

fn grid<const N: usize>(u: &[f64], v: &[f64], rows: &[Vec<[f64; N]>], b: &mut Budget) -> R {
    let columns = rows.first().map_or(0, Vec::len);
    knots(u, rows.len(), b)?;
    knots(v, columns, b)?;
    for row in rows {
        if row.len() != columns {
            return Err(C::RaggedNet);
        }
        points(row, b)?;
    }
    Ok(())
}

fn frame(f: &Frame, b: &mut Budget) -> R {
    points(&[f.origin, f.x_axis, f.y_axis], b)
}

fn radius(r: f64) -> R {
    if r.is_finite() && (1e-12..=1e12).contains(&r) {
        Ok(())
    } else {
        Err(C::Radius)
    }
}

fn tolerance(t: f64) -> R {
    if t.is_finite() && t > 0.0 && t <= 1e3 {
        Ok(())
    } else {
        Err(C::Tolerance)
    }
}

/// A parameter's natural range: periodic with period 2 pi, or between two bounds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Natural {
    Periodic,
    Range(f64, f64),
}

pub(crate) const UNBOUNDED: Natural = Natural::Range(f64::NEG_INFINITY, f64::INFINITY);

/// The active interval of a validated spline's knots: `[knots[degree], knots[count]]`.
pub(crate) fn knot_domain(k: &[f64], count: usize) -> Natural {
    let degree = k.len().saturating_sub(count + 1);
    match (k.get(degree), k.get(count)) {
        (Some(a), Some(b)) => Natural::Range(*a, *b),
        _ => Natural::Range(0.0, 0.0),
    }
}

/// The range of `t` on a validated curve record.
pub(crate) fn curve_natural(c: &Curve) -> Natural {
    match c {
        Curve::Line { .. } => UNBOUNDED,
        Curve::Circle { .. } | Curve::Ellipse { .. } => Natural::Periodic,
        Curve::Polyline { points } => Natural::Range(0.0, points.len().saturating_sub(1) as f64),
        Curve::Spline { knots, points } => knot_domain(knots, points.len()),
        Curve::RationalSpline { knots, homogeneous } => knot_domain(knots, homogeneous.len()),
        Curve::SurfaceIntersection { leader, .. } => curve_natural(leader),
    }
}

/// The natural ranges of a face's (u, v) on its parameters (a plane's or a spline's).
fn parameter_natural(s: &Surface) -> Option<[Natural; 2]> {
    Some(match s {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => [UNBOUNDED; 2],
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => [
            knot_domain(u_knots, points.len()),
            knot_domain(v_knots, points.first().map_or(0, Vec::len)),
        ],
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => [
            knot_domain(u_knots, homogeneous.len()),
            knot_domain(v_knots, homogeneous.first().map_or(0, Vec::len)),
        ],
        _ => return None,
    })
}

/// `[min, max]`: finite, min below max, inside `natural` (at most a turn where periodic).
fn interval(r: &[f64; 2], natural: Natural) -> R {
    numbers(*r)?;
    if r[0] >= r[1] {
        return Err(C::EmptyInterval);
    }
    match natural {
        Natural::Periodic => {
            let slack = 1e-12 * (1.0 + r[0].abs().max(r[1].abs()));
            if r[1] - r[0] <= TAU + slack {
                Ok(())
            } else {
                Err(C::PastATurn)
            }
        }
        Natural::Range(a, b) => {
            if a <= r[0] && r[1] <= b {
                Ok(())
            } else {
                Err(C::OutsideDomain)
            }
        }
    }
}

fn depth(d: usize) -> R {
    if d <= MAX_DEPTH {
        Ok(())
    } else {
        Err(C::Depth)
    }
}

fn curve(c: &Curve, d: usize, b: &mut Budget) -> R {
    depth(d)?;
    b.add(1)?;
    match c {
        Curve::Line { start, end } => {
            points(&[*start, *end], b)?;
            if start == end {
                Err(C::CollapsedLine)
            } else {
                Ok(())
            }
        }
        Curve::Circle {
            frame: f,
            radius: r,
        } => {
            frame(f, b)?;
            radius(*r)
        }
        Curve::Ellipse { frame: f, radii } => {
            frame(f, b)?;
            radii.iter().try_for_each(|r| radius(*r))
        }
        Curve::Polyline { points: p } => {
            if p.len() < 2 {
                return Err(C::ShortPolyline);
            }
            points(p, b)?;
            if p.windows(2).all(|w| matches!(w, [a, b] if a != b)) {
                Ok(())
            } else {
                Err(C::CollapsedSegment)
            }
        }
        Curve::Spline {
            knots: k,
            points: p,
        } => {
            knots(k, p.len(), b)?;
            points(p, b)
        }
        Curve::RationalSpline {
            knots: k,
            homogeneous: p,
        } => {
            knots(k, p.len(), b)?;
            points(p, b)?;
            weights(p)
        }
        Curve::SurfaceIntersection {
            surfaces,
            leader,
            tolerance,
        } => {
            if !(tolerance.is_finite() && (0.0..=1e3).contains(tolerance)) {
                return Err(C::IntersectionTolerance);
            }
            for s in &**surfaces {
                surface(s, d + 1, b)?;
            }
            // The leader is a starting guess for the trace: its knots are the producer's, and a
            // traced polyline may repeat a point.
            if d >= MAX_DEPTH {
                return Err(C::Depth);
            }
            b.add(1)?;
            match &**leader {
                Curve::Polyline { points: p } => {
                    if p.len() < 2 {
                        return Err(C::ShortPolyline);
                    }
                    points(p, b)
                }
                Curve::Spline {
                    knots: k,
                    points: p,
                } => {
                    knots(k, p.len(), b)?;
                    points(p, b)
                }
                _ => Err(C::IntersectionLeader),
            }
        }
    }
}

/// A face's own surface when it carries a form: a cone or torus label, a name for the form,
/// may be degenerate (a cone of half angle under 1e-12, a torus whose tube reaches its axis).
fn face_label(s: &Surface, b: &mut Budget) -> R {
    match s {
        Surface::Cone {
            frame: f,
            radius_at_origin,
            half_angle,
        } => {
            b.add(1)?;
            frame(f, b)?;
            numbers([*radius_at_origin, *half_angle])?;
            if *radius_at_origin >= 0.0 && half_angle.abs() < FRAC_PI_2 {
                Ok(())
            } else {
                Err(C::ConeDimensions)
            }
        }
        Surface::Torus {
            frame: f,
            major_radius,
            minor_radius,
            tube_start,
        } => {
            b.add(1)?;
            frame(f, b)?;
            radius(*major_radius)?;
            radius(*minor_radius)?;
            tube(*tube_start)
        }
        _ => surface(s, 0, b),
    }
}

fn tube(t: f64) -> R {
    if t.is_finite() && t.abs() <= TAU {
        Ok(())
    } else {
        Err(C::TubeStart)
    }
}

fn surface(s: &Surface, d: usize, b: &mut Budget) -> R {
    depth(d)?;
    b.add(1)?;
    match s {
        Surface::Plane {
            origin,
            u_axis,
            v_axis,
        } => points(&[*origin, *u_axis, *v_axis], b),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => points(&[*origin, *u_point, *v_point], b),
        Surface::Cylinder {
            frame: f,
            radius: r,
        }
        | Surface::Sphere {
            frame: f,
            radius: r,
        } => {
            frame(f, b)?;
            radius(*r)
        }
        Surface::Cone {
            frame: f,
            radius_at_origin,
            half_angle,
        } => {
            frame(f, b)?;
            numbers([*radius_at_origin, *half_angle])?;
            if *radius_at_origin >= 0.0 && half_angle.abs() >= 1e-12 && half_angle.abs() < FRAC_PI_2
            {
                Ok(())
            } else {
                Err(C::ConeDimensions)
            }
        }
        Surface::Torus {
            frame: f,
            major_radius,
            minor_radius,
            tube_start,
        } => {
            frame(f, b)?;
            radius(*major_radius)?;
            radius(*minor_radius)?;
            tube(*tube_start)?;
            if major_radius > minor_radius {
                Ok(())
            } else {
                Err(C::RingTorus)
            }
        }
        Surface::BallPatch { center, radius: r } => {
            points(&[*center], b)?;
            radius(*r)
        }
        Surface::Spline {
            u_knots,
            v_knots,
            points: p,
        } => grid(u_knots, v_knots, p, b),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous: p,
        } => {
            grid(u_knots, v_knots, p, b)?;
            p.iter().try_for_each(|row| weights(row))
        }
        Surface::PlacedRevolution {
            profile,
            origin,
            axis,
            matrix,
            ..
        } => {
            points(&[*origin, *axis], b)?;
            points(matrix, b)?;
            curve(profile, d + 1, b)
        }
        Surface::Blend { definition } => {
            blend::validate(definition)?;
            b.add(blend::items(definition))
        }
        Surface::Sweep { definition } => sweep(definition, b),
    }
}

/// `v` of length 1 within 1e-9: its squared length within `2e-9` of 1, the pin's rule (a
/// record takes no roots).
fn unit(v: [f64; 3]) -> bool {
    (dot(v, v) - 1.0).abs() <= 2e-9
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.iter().zip(&b).map(|(x, y)| x * y).sum()
}

const fn sweep_refused(why: SweepWhy) -> C {
    C::Sweep(why)
}

/// A sweep's structure, counted against `b`, in the pin's order (`SweepDefinition::validate`):
/// a 3D spline or rational spline profile; a unit axis, and a law's unit direction square to it,
/// within 1e-9; a finite, non-zero pitch; two to [`MAX_STATIONS`] stations, strictly ascending;
/// one half angle per span in `(0, MAX_HALF_ANGLE]`; a bound in `[0, 1000]`; a law of one to
/// [`MAX_LAW`] strictly ascending angles with an offset each; a map of finite terms and non-zero
/// scales; every number finite and within 1e12.
fn sweep(d: &SweepDefinition, b: &mut Budget) -> R {
    use SweepWhy as W;
    b.add(1)?;
    match &d.profile {
        Curve::Spline {
            knots: k,
            points: p,
        } => {
            knots(k, p.len(), b)?;
            points(p, b)?;
        }
        Curve::RationalSpline {
            knots: k,
            homogeneous,
        } => {
            knots(k, homogeneous.len(), b)?;
            points(homogeneous, b)?;
            weights(homogeneous)?;
        }
        _ => return Err(sweep_refused(W::Profile)),
    }
    let SweepMotion::Screw {
        origin,
        axis,
        pitch,
        law,
    } = &d.motion;
    points(&[*origin, *axis], b)?;
    numbers([*pitch])?;
    if !unit(*axis) {
        return Err(sweep_refused(W::Axis));
    }
    if *pitch == 0.0 {
        return Err(sweep_refused(W::Pitch));
    }
    if let Some(l) = law {
        if l.angles.is_empty() || l.angles.len() > MAX_LAW || l.angles.len() != l.offsets.len() {
            return Err(sweep_refused(W::LawCounts));
        }
        b.add(l.angles.len() + l.offsets.len())?;
        points(&[l.direction], b)?;
        numbers(l.angles.iter().chain(&l.offsets).copied())?;
        if !l.angles.windows(2).all(|w| w.first() < w.get(1)) {
            return Err(sweep_refused(W::LawAngles));
        }
        if !(unit(l.direction) && dot(l.direction, *axis).abs() <= 1e-9) {
            return Err(sweep_refused(W::LawDirection));
        }
    }
    let n = d.stations.len();
    if !(2..=MAX_STATIONS).contains(&n) {
        return Err(sweep_refused(W::Stations));
    }
    if d.half_angles.len() + 1 != n {
        return Err(sweep_refused(W::HalfAngleCount));
    }
    b.add(n + d.half_angles.len())?;
    numbers(d.stations.iter().copied())?;
    if !d.stations.windows(2).all(|w| w.first() < w.get(1)) {
        return Err(sweep_refused(W::StationOrder));
    }
    if !d
        .half_angles
        .iter()
        .all(|&h| h > 0.0 && h <= MAX_HALF_ANGLE)
    {
        return Err(sweep_refused(W::HalfAngle));
    }
    if !(d.bound.is_finite() && (0.0..=1e3).contains(&d.bound)) {
        return Err(sweep_refused(W::Bound));
    }
    let SweepMap { a, b: scale, .. } = d.map;
    numbers(a.into_iter().chain(scale))?;
    if scale.iter().all(|&x| x != 0.0) {
        Ok(())
    } else {
        Err(sweep_refused(W::MapScale))
    }
}

/// A label kind: its geometry is its form.
const fn is_label(s: &Surface) -> bool {
    matches!(
        s,
        Surface::Cylinder { .. }
            | Surface::Cone { .. }
            | Surface::Sphere { .. }
            | Surface::BallPatch { .. }
            | Surface::Torus { .. }
            | Surface::PlacedRevolution { .. }
            | Surface::Blend { .. }
            | Surface::Sweep { .. }
    )
}

const fn is_spline_surface(s: &Surface) -> bool {
    matches!(s, Surface::Spline { .. } | Surface::RationalSpline { .. })
}

fn edge(e: &crate::record::Edge, vertices: usize, b: &mut Budget) -> R {
    curve(&e.curve, 0, b)?;
    if let Some(n) = &e.nurbs {
        curve(n, 0, b)?;
        if !matches!(n, Curve::Spline { .. } | Curve::RationalSpline { .. }) {
            return Err(C::FormNotNurbs);
        }
        if !matches!(
            e.curve,
            Curve::Line { .. } | Curve::Circle { .. } | Curve::Ellipse { .. }
        ) {
            return Err(C::FormOnWrongKind);
        }
    }
    if e.nurbs.is_none() && matches!(e.curve, Curve::Circle { .. } | Curve::Ellipse { .. }) {
        return Err(C::LabelWithoutForm);
    }
    interval(
        &e.interval,
        curve_natural(e.nurbs.as_ref().unwrap_or(&e.curve)),
    )?;
    if !e.vertices.iter().all(|&v| (v as usize) < vertices) {
        return Err(C::Reference);
    }
    tolerance(e.tolerance)?;
    b.add(e.uses.len())
}

/// A face's surface, domain and pcurve counts; its pcurves' own structure is `curve2`.
fn face(f: &crate::record::Face, b: &mut Budget) -> R {
    if f.nurbs.is_some() {
        face_label(&f.surface, b)?;
    } else {
        surface(&f.surface, 0, b)?;
    }
    if let Some(n) = &f.nurbs {
        surface(n, 0, b)?;
        if !is_spline_surface(n) {
            return Err(C::FormNotNurbs);
        }
        if !is_label(&f.surface) {
            return Err(C::FormOnWrongKind);
        }
    }
    if f.nurbs.is_none() && is_label(&f.surface) {
        return Err(C::LabelWithoutForm);
    }
    let [u, v] =
        parameter_natural(f.nurbs.as_ref().unwrap_or(&f.surface)).ok_or(C::LabelWithoutForm)?;
    interval(&f.domain[0], u)?;
    interval(&f.domain[1], v)?;
    b.add(f.loops.len())?;
    for l in &f.loops {
        if let Loop::Edges { edges } = l {
            b.add(edges.len())?;
            for u in edges {
                curve2(&u.pcurve, b)?;
            }
        }
    }
    Ok(())
}

fn curve2(c: &Curve2, b: &mut Budget) -> R {
    b.add(1)?;
    match c {
        Curve2::Spline { knots: k, points } => {
            knots(k, points.len(), b)?;
            b.add(points.len())?;
            numbers(points.iter().flatten().copied())
        }
        Curve2::RationalSpline {
            knots: k,
            homogeneous,
        } => {
            knots(k, homogeneous.len(), b)?;
            b.add(homogeneous.len())?;
            numbers(homogeneous.iter().flatten().copied())?;
            if homogeneous.iter().all(|p| p[2] >= 1e-12) {
                Ok(())
            } else {
                Err(C::Weight)
            }
        }
    }
}

pub(super) fn check(body: &Brep, items: usize) -> Result<(), StructureError> {
    let mut b = Budget::new(items);
    let at = |site| move |cause| StructureError::at(site, cause);
    let whole = at(Site::Body);
    tolerance(body.tolerance).map_err(whole)?;
    if body.shells.is_empty() || body.shells.len() > super::MAX_SHELLS {
        return Err(whole(C::ShellCount));
    }
    if body.regions.is_empty() || body.regions.len() > 2 * super::MAX_SHELLS + 1 {
        return Err(whole(C::RegionCount));
    }
    b.add(body.regions.len() + body.faces.len() + body.edges.len())
        .map_err(whole)?;
    for (i, v) in body.vertices.iter().enumerate() {
        let at = at(Site::Vertex(i as u32));
        points(&[v.point], &mut b).map_err(at)?;
        tolerance(v.tolerance).map_err(at)?;
    }
    for (i, e) in body.edges.iter().enumerate() {
        edge(e, body.vertices.len(), &mut b).map_err(at(Site::Edge(i as u32)))?;
    }
    for (i, f) in body.faces.iter().enumerate() {
        face(f, &mut b).map_err(at(Site::Face(i as u32)))?;
    }
    Ok(())
}

pub(super) fn curve_alone(c: &Curve, items: usize) -> Result<(), StructureError> {
    curve(c, 0, &mut Budget::new(items)).map_err(|e| StructureError::at(Site::Body, e))
}

pub(super) fn surface_alone(s: &Surface, items: usize) -> Result<(), StructureError> {
    surface(s, 0, &mut Budget::new(items)).map_err(|e| StructureError::at(Site::Body, e))
}
