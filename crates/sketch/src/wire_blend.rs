//! 3D Blend Curve (#7831): one curve that joins an end of a 3D sketch curve to an end of another
//! and is tangent (G1) to both where it meets them.
//!
//! The blend is the cubic Bézier `A`, `A + a·L/3`, `B + b·L/3`, `B`: `A` and `B` are the two
//! ends, `a` and `b` the unit directions in which each curve would run on past its end, and `L`
//! the distance from `A` to `B`. A Bézier leaves its first control point towards the second and
//! arrives at its last from the one before, so the blend leaves `A` along `a` and arrives at `B`
//! against `b`: it continues the first curve and runs into the second. This is the construction
//! the Blend Curve on the sketch plane makes at G1. It is kept as a 3D control point spline of
//! degree 3, which over four control points is that Bézier.
//!
//! Each direction is read from the curve's exact form at its end: a line's two points, an arc's
//! circle, a control point spline's first or last leg, a fit point spline's own cubic, and the
//! record curve of an edge included from the model. Only a curve that is known as nothing but
//! its points (one projected onto a face, say) gives the direction of its last segment.
//!
//! G2 to G4 (#34066): one Bézier of degree 5, 7 or 9 whose derivatives along its arc length at
//! each end are the curve's there (curvature vector, then its rate with the torsion, ...), from
//! each curve's exact form at its end ([`Wire::end_piece`]) and the kernel's derivatives of it;
//! the maths is [`cad_geom::hermite::blend_bezier`], which at G1 is the cubic above. A blend keeps
//! what it was made on ([`WireBlend`]) and is made again from its curves after every solve of
//! the sketch's 3D constraints and every move of their points ([`Sketch::follow_blends`]), so it
//! follows a curve that moves or turns.

use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::record::brep::Curve;
use solidcraft_kernel::curves::{self, CurveAt, CurveOrder};

use crate::model::{Result, Sketch, SketchError};
use crate::wire::{Wire, WireCurve, WireSpace, drawn_control};
use crate::wire_solve::{ACCEPT, WireConstraintKind};

/// Degree of the curve a 3D blend is kept as.
const BLEND_DEGREE: u8 = 3;

/// Highest continuity a 3D blend keeps with its curves: G4, a Bézier of degree 9.
pub const MAX_BLEND_ORDER: usize = solidcraft_geom::MAX_DERIVATIVE_ORDER;

/// An end of a 3D sketch curve: where it starts or where it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WireEnd {
    Start,
    End,
}

/// What a 3D blend curve was made on and keeps to (#34066): end `a_end` of curve `a`, where it
/// starts, end `b_end` of curve `b`, where it ends, and its continuity with them, 1 to
/// [`MAX_BLEND_ORDER`] (G1 to G4). Saved with the blend ([`Wire::blend`]); a design saved before
/// it has none, and its blends keep the shape they were made with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireBlend {
    /// The blend's own id: a record that finds itself on another curve (an older build that
    /// saved the design put it back by its place in the list, say) is not followed.
    #[serde(default)]
    pub wire: String,
    pub a: String,
    pub a_end: WireEnd,
    pub b: String,
    pub b_end: WireEnd,
    pub order: u8,
}

/// The unit direction from the first of two points to the second, when they differ.
fn towards(from: Option<&Vec3>, to: Option<&Vec3>) -> Option<Vec3> {
    (*to? - *from?).normalized().filter(|d| d.is_finite())
}

/// The parameter of the exact piece `piece` at the place `at`, one of its two ends, and the
/// parameter at its other end. `natural` says which end of the interval `at` is when both are at
/// the same place (a closed curve).
fn exact_end(piece: &WireCurve, at: Vec3, natural: WireEnd) -> Option<(f64, f64)> {
    let eval = |t| curves::curve_at(&piece.curve, t, CurveOrder::Point).ok().flatten();
    let [t0, t1] = piece.interval;
    let (d0, d1) = (eval(t0)?.point().dist(at), eval(t1)?.point().dist(at));
    let at_first = match natural {
        WireEnd::Start => d0 <= d1 + 1e-9,
        WireEnd::End => d0 + 1e-9 < d1,
    };
    Some(if at_first { (t0, t1) } else { (t1, t0) })
}

/// The unit direction in which the exact piece `piece` runs on past the place `at`, one of its
/// two ends: its tangent there, turned to point away from its other end. `natural` says which
/// end of the interval `at` is when both are at the same place (a closed curve).
fn exact_leaving(piece: &WireCurve, at: Vec3, natural: WireEnd) -> Option<Vec3> {
    let (here, other) = exact_end(piece, at, natural)?;
    let Some(CurveAt::Jet { tangent, .. }) = curves::curve_at(&piece.curve, here, CurveOrder::Jet).ok().flatten() else {
        return None;
    };
    Some(if here >= other { tangent } else { tangent * -1.0 })
}

/// Whether the 3D constraint `kind` holds the blend `id` of `count` control points: names an
/// inner control point of it, or names it as a curve (a tangency, say). One on its two ends
/// only (a Coincident, a Fix, a distance) leaves it to follow: its ends sit on its curves'.
fn holds_blend(kind: &WireConstraintKind, id: &str, count: usize) -> bool {
    let last = count.saturating_sub(1);
    let points = kind.points();
    let ends = points.iter().filter(|p| p.wire == id && (p.index == 0 || p.index == last)).count();
    let inner = points.iter().any(|p| p.wire == id && p.index != 0 && p.index != last);
    inner || kind.wires().iter().filter(|w| **w == id).count() > ends
}

/// A point as the record keeps it.
fn coordinates(p: &Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

impl Wire {
    /// Where the curve ends at `end`, and the unit direction in which it would run on past that
    /// end (see the module notes for where the direction comes from). `None` for a 3D point,
    /// and for a curve with no direction there.
    pub fn end_leaving(&self, end: WireEnd) -> Option<(Vec3, Vec3)> {
        if self.pts.len() < 2 {
            return None;
        }
        let start = end == WireEnd::Start;
        let at = *(if start { self.pts.first() } else { self.pts.last() })?;
        // The last segment of a polyline, read outwards.
        let segment = |pts: &[Vec3]| {
            if start { towards(pts.get(1), pts.first()) } else { towards(pts.get(pts.len().checked_sub(2)?), pts.last()) }
        };
        let exact_end = if start { self.exact.first() } else { self.exact.last() };
        let leaving = if let Some(arc) = &self.arc {
            // The arc runs counter-clockwise about its normal: its tangent is normal × radius.
            let along = arc.normal.cross((if start { arc.start } else { arc.end }) - arc.center);
            (along * if start { -1.0 } else { 1.0 }).normalized()
        } else if self.link.is_none() && self.control.is_some() {
            // A clamped B-spline leaves its first control point towards the second.
            segment(&self.fit)
        } else if self.link.is_none() && self.fit.len() >= 3 {
            let pieces = solidcraft_geom::catmull_rom::beziers(&self.fit)?;
            let piece = if start { pieces.first() } else { pieces.last() }?;
            let outwards: Vec<Vec3> = if start { piece.to_vec() } else { piece.iter().rev().copied().collect() };
            // A Bézier leaves its end along its first leg, or the next where that has no length.
            let end_point = outwards.first();
            outwards.iter().skip(1).find_map(|q| towards(Some(q), end_point))
        } else if let Some(piece) = exact_end {
            exact_leaving(piece, at, end).or_else(|| segment(&self.pts))
        } else {
            segment(&self.pts)
        }?;
        leaving.is_finite().then_some((at, leaving))
    }

    /// The exact curve of the curve's piece at `end`, read where [`Wire::end_leaving`] reads its
    /// direction, the parameter of that end, and whether the parameter rises towards it (runs on
    /// past it the way the curve leaves it): a line as itself, an arc as the kernel's exact arc
    /// through its three points, a control point spline as its B-spline, a fit point spline as
    /// its end cubic, an included curve as its exact piece. `None` for a curve known only as its
    /// points, and for a 3D point.
    pub fn end_piece(&self, end: WireEnd) -> Option<(Curve, f64, bool)> {
        if self.pts.len() < 2 {
            return None;
        }
        let start = end == WireEnd::Start;
        let unit = |curve: Curve| Some((curve, if start { 0.0 } else { 1.0 }, !start));
        if self.arc.is_some() {
            let [a, m, b] = self.fit.as_slice() else {
                return None;
            };
            return unit(curves::arc_through([coordinates(a), coordinates(m), coordinates(b)]).ok()?);
        }
        if self.link.is_none() && self.control.is_some() {
            return unit(self.control_curve()?.curve);
        }
        if self.link.is_none() && self.fit.len() >= 3 {
            let pieces = solidcraft_geom::catmull_rom::beziers(&self.fit)?;
            let piece = if start { pieces.first() } else { pieces.last() }?;
            let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
            return unit(Curve::Spline { knots, points: piece.iter().map(coordinates).collect() });
        }
        if let Some(piece) = if start { self.exact.first() } else { self.exact.last() } {
            let at = *(if start { self.pts.first() } else { self.pts.last() })?;
            let (here, other) = exact_end(piece, at, end)?;
            return Some((piece.curve.clone(), here, here >= other));
        }
        match self.fit.as_slice() {
            [a, b] if self.link.is_none() => unit(Curve::Line { start: coordinates(a), end: coordinates(b) }),
            _ => None,
        }
    }
}

impl Sketch {
    /// Join end `a` of one 3D curve to end `b` of another (each the curve's id and which end)
    /// with a curve tangent to both: a 3D control point spline of degree 3 over
    /// [`Sketch::blend_control_points`], in the curves' own coordinates. Returns the new curve's
    /// id. Refused, with the sketch as it was, where there are no such control points.
    pub fn blend_wire_ends(&mut self, a: (&str, WireEnd), b: (&str, WireEnd)) -> Result<String> {
        let (control, space) = self.blend_control_points(a, b)?;
        self.add_drawn_control_in(&control, BLEND_DEGREE, space)
    }

    /// [`Sketch::blend_wire_ends`] with continuity `order` (1 to [`MAX_BLEND_ORDER`], G1 to G4):
    /// a 3D control point spline of degree `2·order + 1` over
    /// [`Sketch::blend_control_points_to`], which keeps what it was made on ([`Wire::blend`]) and
    /// so follows its curves. Returns the new curve's id.
    pub fn blend_wire_ends_to(&mut self, a: (&str, WireEnd), b: (&str, WireEnd), order: usize) -> Result<String> {
        let (control, space) = self.blend_control_points_to(a, b, order)?;
        let degree =
            u8::try_from(control.len().saturating_sub(1)).map_err(|_| SketchError::Invalid("the blend has too many control points".into()))?;
        let order = u8::try_from(order).map_err(|_| SketchError::Invalid("continuity out of range".into()))?;
        let id = self.add_drawn_control_in(&control, degree, space)?;
        if let Some(w) = self.wires.iter_mut().find(|w| w.id == id) {
            w.blend = Some(WireBlend { wire: id.clone(), a: a.0.to_string(), a_end: a.1, b: b.0.to_string(), b_end: b.1, order });
        }
        Ok(id)
    }

    /// The control points of the blend from end `a` of one 3D curve to end `b` of another with
    /// continuity `order` (G1 to G4), and the coordinates the curves are kept in: at G1 those of
    /// [`Sketch::blend_control_points`]; above it the Bézier of degree `2·order + 1` that meets
    /// each curve's derivatives along its arc length ([`cad_geom::hermite::blend_bezier`]), from
    /// the curve's exact form at that end ([`Wire::end_piece`]). Refused as
    /// [`Sketch::blend_control_points`] is, for an order out of range, and above G1 for a curve
    /// known only as its points or with no derivatives that far at its end.
    pub fn blend_control_points_to(&self, a: (&str, WireEnd), b: (&str, WireEnd), order: usize) -> Result<(Vec<Vec3>, WireSpace)> {
        if !(1..=MAX_BLEND_ORDER).contains(&order) {
            return Err(SketchError::Invalid(format!("a 3D blend's continuity is G1 to G{MAX_BLEND_ORDER}")));
        }
        let (g1, space) = self.blend_control_points(a, b)?;
        if order == 1 {
            return Ok((g1.to_vec(), space));
        }
        let [pa, _, _, pb] = g1;
        let read = |(id, end): (&str, WireEnd)| -> Result<(Vec<Vec3>, bool)> {
            let w = self.wires.iter().find(|w| w.id == id).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
            let (curve, t, rising) = w
                .end_piece(end)
                .ok_or_else(|| SketchError::Invalid(format!("`{id}` is known only as its points: it has no curvature for a blend above G1")))?;
            // The curve lies below `t` where its parameter rises to its end: the span that ends
            // there is the curve's, at a knot of a spline it is a piece of.
            let d = curves::curve_derivatives(&curve, t, order, rising)
                .map_err(|e| SketchError::Invalid(format!("`{id}`: {}", e.0)))?
                .ok_or_else(|| SketchError::Invalid(format!("`{id}` has no derivatives up to order {order} at that end")))?;
            Ok((d.into_iter().skip(1).collect(), rising))
        };
        let ((da, rising_a), (db, rising_b)) = (read(a)?, read(b)?);
        // The blend runs away from `a` and into `b`: `a`'s parameter runs with it where it rises
        // towards `a`'s end, `b`'s where it falls from `b`'s end into the curve.
        let control = cad_geom::hermite::blend_bezier(pa, &da, !rising_a, pb, &db, rising_b)
            .ok_or_else(|| SketchError::Invalid("the blend could not be built from the curves' derivatives at those ends".into()))?;
        Ok((control, space))
    }

    /// Make every blend that follows its curves ([`Wire::blend`]) again from them as they are now,
    /// in the order the curves are kept (a blend made on another blend follows it after it has
    /// moved). A blend follows while both its curves are there, its ends still sit on theirs, and
    /// no 3D constraint holds an inner control point of it or it as a curve; otherwise it stays as
    /// it is. Returns the blends that follow but could not be made again (a curve's end with no
    /// tangent now, say): they keep the shape they had.
    pub fn follow_blends(&mut self) -> Vec<String> {
        let mut kept = Vec::new();
        for i in 0..self.wires.len() {
            let Some(w) = self.wires.get(i) else { continue };
            let Some(link) = w.blend.clone() else { continue };
            if !self.blend_follows(w, &link) {
                continue;
            }
            let (a, b) = ((link.a.as_str(), link.a_end), (link.b.as_str(), link.b_end));
            let degree = w.control.map_or(0, |c| c.degree);
            let made = self
                .blend_control_points_to(a, b, usize::from(link.order))
                .ok()
                .filter(|(control, _)| control.len() == w.fit.len())
                .and_then(|(control, _)| drawn_control(&control, degree).ok().map(|pts| (control, pts)));
            let Some((control, pts)) = made else {
                kept.push(w.id.clone());
                continue;
            };
            if let Some(w) = self.wires.get_mut(i) {
                w.fit = control;
                w.pts = pts;
            }
        }
        kept
    }

    /// Stop the blends that `kind`, a 3D constraint being added, holds from following their
    /// curves ([`Sketch::follow_blends`]): those it names at an inner control point or as a curve.
    pub fn release_blends_held_by(&mut self, kind: &WireConstraintKind) {
        let held: Vec<String> =
            self.wires.iter().filter(|w| w.blend.is_some() && holds_blend(kind, &w.id, w.fit.len())).map(|w| w.id.clone()).collect();
        for w in self.wires.iter_mut().filter(|w| held.contains(&w.id)) {
            w.blend = None;
        }
    }

    /// The blends made on a curve of `curves`, by id ([`Wire::blend`]).
    pub fn blends_on(&self, curves: &[String]) -> Vec<String> {
        let on = |link: &WireBlend| curves.contains(&link.a) || curves.contains(&link.b);
        self.wires.iter().filter(|w| w.blend.as_ref().is_some_and(|link| link.wire == w.id && on(link))).map(|w| w.id.clone()).collect()
    }

    /// Stop the blends made on a curve of `curves`, which is gone, from following: each stays where
    /// it is.
    pub fn release_blends_on(&mut self, curves: &[String]) {
        for w in &mut self.wires {
            if w.blend.as_ref().is_some_and(|link| curves.contains(&link.a) || curves.contains(&link.b)) {
                w.blend = None;
            }
        }
    }

    /// The blends that follow end `end` of curve `from` follow the same end of curve `to` from
    /// now on: `from` was cut and that end is `to`'s now.
    pub(crate) fn move_blend_ends(&mut self, from: &str, end: WireEnd, to: &str) {
        for link in self.wires.iter_mut().filter_map(|w| w.blend.as_mut()) {
            if link.a == from && link.a_end == end {
                link.a = to.to_string();
            }
            if link.b == from && link.b_end == end {
                link.b = to.to_string();
            }
        }
    }

    /// Whether the 3D curve `id` is a blend that follows its curves now
    /// ([`Sketch::follow_blends`]): its inner control points are theirs to set.
    pub fn is_following_blend(&self, id: &str) -> bool {
        self.wires.iter().find(|w| w.id == id).is_some_and(|w| w.blend.as_ref().is_some_and(|link| self.blend_follows(w, link)))
    }

    /// Whether blend `w` follows the curves `link` names now (see [`Sketch::follow_blends`]).
    fn blend_follows(&self, w: &Wire, link: &WireBlend) -> bool {
        let on = |(id, end): (&str, WireEnd), at: Option<&Vec3>| {
            let curve = self.wires.iter().find(|c| c.id == id && c.id != w.id);
            match (curve.and_then(|c| c.end_leaving(end)), at) {
                (Some((there, _)), Some(at)) => there.dist(*at) <= ACCEPT,
                _ => false,
            }
        };
        let free = !self.wire_constraints.iter().any(|c| !c.driven && holds_blend(&c.kind, &w.id, w.fit.len()));
        let order = usize::from(link.order);
        link.wire == w.id
            && w.link.is_none()
            && (1..=MAX_BLEND_ORDER).contains(&order)
            && w.control.is_some_and(|c| usize::from(c.degree) == 2 * order + 1)
            && w.fit.len() == 2 * order + 2
            && free
            && on((link.a.as_str(), link.a_end), w.fit.first())
            && on((link.b.as_str(), link.b_end), w.fit.last())
    }

    /// The four control points of the blend from end `a` of one 3D curve to end `b` of another
    /// (the module notes have the construction), and the coordinates the two curves are kept in.
    /// The two ends may be of one curve. Refused for a curve that is not there, a 3D point, an
    /// end with no direction, two ends at one place, and two curves kept in different
    /// coordinates.
    pub fn blend_control_points(&self, a: (&str, WireEnd), b: (&str, WireEnd)) -> Result<([Vec3; 4], WireSpace)> {
        let read = |(id, end): (&str, WireEnd)| -> Result<(Vec3, Vec3, WireSpace)> {
            let w = self.wires.iter().find(|w| w.id == id).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
            if w.pts.len() < 2 {
                return Err(SketchError::Invalid(format!("`{id}` is a 3D point: a blend joins the ends of curves")));
            }
            let (at, leaving) = w.end_leaving(end).ok_or_else(|| SketchError::Invalid(format!("`{id}` has no direction at that end")))?;
            Ok((at, leaving, w.space))
        };
        let ((pa, ta, space), (pb, tb, space_b)) = (read(a)?, read(b)?);
        if space != space_b {
            return Err(SketchError::Invalid(format!(
                "`{}` and `{}` are kept in different coordinates (one stays in the world, one follows its component): draw one of them again",
                a.0, b.0
            )));
        }
        let span = pa.dist(pb);
        if span.is_nan() || span < 1e-9 {
            return Err(SketchError::Invalid("the two ends are at the same place: there is nothing to join".into()));
        }
        // Neighbouring control points always differ: each inner one is a third of the span from
        // its own end, so the two are at least a third of the span apart.
        let reach = span / 3.0;
        Ok(([pa, pa + ta * reach, pb + tb * reach, pb], space))
    }
}

#[cfg(test)]
#[path = "wire_blend_tests.rs"]
mod tests;
