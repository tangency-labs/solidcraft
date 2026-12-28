//! Tangent handles of the fit point splines drawn in a 3D sketch (#29544), as a fit point spline
//! on the sketch plane has them.
//!
//! A handle turns and stretches the curve's derivative at one fit point
//! ([`solidcraft_geom::catmull_rom::handled_beziers`]). Its end is kept on the spline
//! ([`Wire::handles`]), so everything that reads the curve needs the spline alone. In the sketch it
//! is a drawn 3D line from the fit point to that end ([`Wire::handle_of`]), so every 3D constraint a
//! line takes works on it: held square to a face, the curve meets the face squarely there. The
//! line is reference geometry: no path, loop or export takes it.
//!
//! The line starts at its fit point without a constraint that says so: the two are one point to the
//! solver, and a reference to the line's start names the spline's point. After every move and every
//! solve [`Sketch::follow_handles`] takes the lines' ends to the spline and makes its curve again.

use serde::{Deserialize, Serialize};
use solidcraft_geom::catmull_rom;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::record::brep::Curve;

use crate::model::{Result, Sketch, SketchError, in_range3};
use crate::wire::{Wire, WireCurve, WireSpace, drawn_polyline};
use crate::wire_solve::WirePoint;

/// The spline a drawn 3D line is a tangent handle of, and which of its fit points it is at.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct WireHandleOf {
    pub wire: String,
    pub index: usize,
}

/// How far, as a share of its own length, a handle may lie from where the fit points put it and
/// still count as one nobody has turned.
const NATURAL: f64 = 1e-6;

/// What the rounding of coordinates adds to that, as a share of their distance from the origin.
const ROUNDING: f64 = 1e-14;

/// A drawn point by its curve's id and its number.
pub(crate) type PointName<'a> = (&'a str, usize);

/// The point `p` stands for: a tangent handle's start is the fit point `starts` has for its line
/// ([`Sketch::handle_starts`]).
pub(crate) fn point_name<'a>(starts: &std::collections::HashMap<&'a str, PointName<'a>>, p: &'a WirePoint) -> PointName<'a> {
    (p.index == 0).then(|| starts.get(p.wire.as_str()).copied()).flatten().unwrap_or((p.wire.as_str(), p.index))
}

/// A spline with handles as it was before its points moved, for [`Sketch::follow_handles`].
pub(crate) struct HandledBefore {
    wire: usize,
    fit: Vec<Vec3>,
    handles: Vec<Vec3>,
    /// Every handle lay where the fit points put it.
    natural: bool,
}

/// The cubic `pieces` of a spline as the one exact curve they make.
pub fn joined_pieces(pieces: &[[Vec3; 4]]) -> Option<WireCurve> {
    let (points, knots) = catmull_rom::joined(pieces)?;
    let end = *knots.last()?;
    Some(WireCurve { curve: Curve::Spline { knots, points: points.iter().map(|p| [p.x, p.y, p.z]).collect() }, interval: [0.0, end] })
}

/// The samples of the spline through `fit` with tangent `handles`, checked.
pub(crate) fn handled_polyline(fit: &[Vec3], handles: &[Vec3]) -> Result<Vec<Vec3>> {
    // The fit points are checked as those of any drawn curve.
    drawn_polyline(fit)?;
    let bad = |m: &str| SketchError::Invalid(m.into());
    if fit.iter().zip(handles).any(|(p, h)| p.dist(*h) < 1e-9) {
        return Err(bad("a tangent handle of a 3D spline must have a length"));
    }
    let pieces = catmull_rom::handled_beziers(fit, handles).ok_or_else(|| bad("a 3D spline's tangent handles do not match its fit points"))?;
    if handles.iter().chain(pieces.iter().flatten()).any(|p| !in_range3(*p)) {
        return Err(bad("a 3D spline's tangent handle is out of range"));
    }
    Ok(catmull_rom::piece_samples(&pieces))
}

impl Wire {
    /// Whether this is a spline drawn through its fit points, which can have tangent handles.
    pub fn is_fit_spline(&self) -> bool {
        self.fit.len() >= 3
            && self.link.is_none()
            && self.ink_diameter.is_none()
            && self.arc.is_none()
            && self.control.is_none()
            && self.exact.is_empty()
            && self.blend.is_none()
            && self.handle_of.is_none()
    }

    /// The cubic pieces of a spline drawn through its fit points, one per span, as its tangent
    /// handles shape it. `None` for any other curve.
    pub fn fit_pieces(&self) -> Option<Vec<[Vec3; 4]>> {
        if self.fit.len() < 3 || self.link.is_some() || self.arc.is_some() || self.control.is_some() {
            return None;
        }
        if self.handles.is_empty() { catmull_rom::beziers(&self.fit) } else { catmull_rom::handled_beziers(&self.fit, &self.handles) }
    }

    /// The exact curve of a drawn spline that its fit points alone do not give: a control point
    /// spline's ([`Wire::control_curve`]), or that of a spline with tangent handles. `None` for
    /// any other wire.
    pub fn shaped_curve(&self) -> Option<WireCurve> {
        if self.handles.is_empty() { self.control_curve() } else { joined_pieces(&self.fit_pieces()?) }
    }

    /// Whether [`Wire::shaped_curve`] is this wire's curve.
    pub fn is_shaped(&self) -> bool {
        self.control.is_some() || !self.handles.is_empty()
    }

    /// Whether [`Sketch::follow_handles`] makes this wire again: a spline with handles, or the line
    /// of one.
    pub(crate) fn has_or_is_handle(&self) -> bool {
        !self.handles.is_empty() || self.handle_of.is_some()
    }

    /// Whether the handles and the handle mark a saved wire has fit what else it says.
    pub(crate) fn handles_ok(&self) -> bool {
        let n = self.fit.len();
        let ends = self.handles.is_empty()
            || (self.is_fit_spline() && (self.handles.len() == n || self.handles.len() + 1 == n) && self.handles.iter().all(|p| in_range3(*p)));
        let line = self.handle_of.is_none()
            || (n == 2 && self.link.is_none() && self.arc.is_none() && self.control.is_none() && self.exact.is_empty() && self.blend.is_none());
        ends && line
    }
}

impl Sketch {
    /// The drawn lines that are tangent handles of spline `id`, in the order of its fit points.
    pub fn handle_lines(&self, id: &str) -> Vec<usize> {
        let mut lines: Vec<(usize, usize)> =
            self.wires.iter().enumerate().filter_map(|(i, w)| w.handle_of.as_ref().filter(|h| h.wire == id).map(|h| (h.index, i))).collect();
        lines.sort_unstable();
        lines.into_iter().map(|(_, i)| i).collect()
    }

    /// The tangent handles of spline `id`: each one's drawn line and where its end (point 1) is.
    pub fn handle_ends(&self, id: &str) -> Vec<(String, Vec3)> {
        self.handle_lines(id).iter().filter_map(|i| self.wires.get(*i)).filter_map(|w| Some((w.id.clone(), *w.fit.get(1)?))).collect()
    }

    /// The point a reference to a drawn point stands for: a tangent handle starts at a fit point
    /// of its spline and is held there, so its start is that point.
    pub(crate) fn handle_start(&self, p: &WirePoint) -> Option<WirePoint> {
        let of = self.wires.iter().find(|w| w.id == p.wire)?.handle_of.as_ref().filter(|_| p.index == 0)?;
        Some(WirePoint { wire: of.wire.clone(), index: of.index })
    }

    /// The fit point each tangent handle's line starts at, by the line's id.
    pub(crate) fn handle_starts(&self) -> std::collections::HashMap<&str, PointName<'_>> {
        self.wires.iter().filter_map(|w| w.handle_of.as_ref().map(|of| (w.id.as_str(), (of.wire.as_str(), of.index)))).collect()
    }

    /// Why the 3D curve `id` may not take tangent handles, if it may not.
    fn wire_handles_allowed(&self, id: &str) -> Result<&Wire> {
        let w = self.wire_index(id).and_then(|i| self.wires.get(i)).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        if !w.is_fit_spline() {
            return Err(SketchError::Invalid(format!("`{id}` is not a 3D spline drawn through its fit points: only those have tangent handles")));
        }
        if self.equations.iter().any(|e| e.curve == id) {
            return Err(SketchError::Invalid("an equation curve's shape comes from its formula; it has no tangent handles".into()));
        }
        Ok(w)
    }

    /// Where the tangent handles of the 3D spline `id` start, one per fit point, while it has no
    /// lines for them: on the curve as it runs. `None` for a spline that has them and for a curve
    /// that cannot.
    pub fn wire_handle_preview(&self, id: &str) -> Option<Vec<Vec3>> {
        let w = self.wire_handles_allowed(id).ok()?;
        if !self.handle_lines(id).is_empty() {
            return None;
        }
        if w.handles.is_empty() { catmull_rom::tangent_handles(&w.fit) } else { Some(w.handles.clone()) }
    }

    /// Give the 3D spline `id` a tangent handle at each fit point, as a drawn line where the curve
    /// already runs, so its shape does not change. Returns the lines' ids in fit point order. A
    /// closed spline has none for its last point, which is its first.
    pub fn add_wire_handles(&mut self, id: &str) -> Result<Vec<String>> {
        let space = self.wire_handles_allowed(id)?.space;
        let ends = self.wire_handle_preview(id).ok_or_else(|| {
            SketchError::Invalid(if self.handle_lines(id).is_empty() {
                format!("`{id}` has no tangents to give handles")
            } else {
                format!("`{id}` already has tangent handles")
            })
        })?;
        let mut candidate = self.clone();
        let made = candidate.draw_handles(id, space, &ends)?;
        candidate.follow_handles(&[], |_| true).map_err(|(_, e)| e)?;
        *self = candidate;
        Ok(made)
    }

    /// [`Sketch::add_wire_handles`] with the handles' ends given, one per fit point: the curve
    /// turns to them.
    pub fn add_wire_handles_at(&mut self, id: &str, ends: &[Vec3]) -> Result<Vec<String>> {
        let w = self.wire_handles_allowed(id)?;
        let pts = handled_polyline(&w.fit, ends)?;
        if !self.handle_lines(id).is_empty() {
            return Err(SketchError::Invalid(format!("`{id}` already has tangent handles")));
        }
        let mut candidate = self.clone();
        if let Some(w) = candidate.wires.iter_mut().find(|w| w.id == id) {
            w.handles = ends.to_vec();
            w.pts = pts;
        }
        let made = candidate.add_wire_handles(id)?;
        *self = candidate;
        Ok(made)
    }

    fn draw_handles(&mut self, id: &str, space: WireSpace, ends: &[Vec3]) -> Result<Vec<String>> {
        let wi = self.wire_index(id).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        let fit = self.wires.get(wi).map(|w| w.fit.clone()).unwrap_or_default();
        // The ends first: each line's place in the sketch's budget is counted with them.
        if let Some(w) = self.wires.get_mut(wi) {
            w.handles = ends.to_vec();
        }
        let mut made = Vec::with_capacity(ends.len());
        for (index, (at, end)) in fit.iter().zip(ends).enumerate() {
            let line = self.add_drawn_wire_in(&[*at, *end], space)?;
            if let Some(w) = self.wires.last_mut() {
                w.handle_of = Some(WireHandleOf { wire: id.to_string(), index });
            }
            made.push(line);
        }
        Ok(made)
    }

    /// Take the tangent handles of the 3D spline `id` away, their lines and the constraints on
    /// them, so the curve runs through its fit points as if they had never been turned. Returns
    /// the ids of the lines. The splines blended with it follow.
    pub fn reset_wire_handles(&mut self, id: &str) -> Result<Vec<String>> {
        let lines: Vec<String> = self.handle_lines(id).iter().filter_map(|i| self.wires.get(*i)).map(|w| w.id.clone()).collect();
        let w = self.wire_index(id).and_then(|i| self.wires.get(i)).ok_or_else(|| SketchError::Unknown(id.to_string()))?;
        if w.handles.is_empty() {
            return Err(SketchError::Invalid(format!("`{id}` has no tangent handles")));
        }
        let mut candidate = self.clone();
        candidate.drop_handles(id)?;
        candidate.remove_wires(&lines);
        candidate.follow_blends();
        *self = candidate;
        Ok(lines)
    }

    /// Make spline `id` the one its fit points alone give; its handle lines are the caller's.
    fn drop_handles(&mut self, id: &str) -> Result<()> {
        if let Some(w) = self.wires.iter_mut().find(|w| w.id == id && !w.handles.is_empty()) {
            w.pts = drawn_polyline(&w.fit)?;
            w.handles.clear();
        }
        Ok(())
    }

    /// The wires to remove with `ids`: with a spline its handle lines, and with one handle line
    /// the others of its spline, which then runs through its fit points alone.
    pub(crate) fn with_handle_lines(&mut self, ids: &[String]) -> Vec<String> {
        let mut splines: Vec<String> =
            self.wires.iter().filter(|w| ids.contains(&w.id)).filter_map(|w| w.handle_of.as_ref()).map(|h| h.wire.clone()).collect();
        splines.sort_unstable();
        splines.dedup();
        // A spline whose own points no longer make a curve keeps the shape its handles gave it.
        splines.retain(|id| ids.contains(id) || self.drop_handles(id).is_ok());
        let mut all = ids.to_vec();
        for w in &self.wires {
            if let Some(of) = &w.handle_of
                && (ids.contains(&of.wire) || splines.contains(&of.wire))
                && !ids.contains(&w.id)
            {
                all.push(w.id.clone());
            }
        }
        all
    }

    /// The splines with handles as they are, before their points move.
    pub(crate) fn handles_before(&self) -> Vec<HandledBefore> {
        self.wires
            .iter()
            .enumerate()
            .filter(|(_, w)| !w.handles.is_empty())
            .map(|(wire, w)| {
                let unturned = |((at, end), now): ((&Vec3, &Vec3), &Vec3)| end.dist(*now) <= NATURAL * end.dist(*at) + ROUNDING * end.len();
                let natural = catmull_rom::tangent_handles(&w.fit)
                    .is_some_and(|ends| ends.len() == w.handles.len() && w.fit.iter().zip(&ends).zip(&w.handles).all(unturned));
                HandledBefore { wire, fit: w.fit.clone(), handles: w.handles.clone(), natural }
            })
            .collect()
    }

    /// Take every handle line's end to its spline and make the curve again, after the drawn points
    /// moved from `before`. A handle that did not move itself goes with its fit point, keeping its
    /// direction and length; those of a spline nobody had turned go where the fit points now put
    /// them, so it stays the spline through its points. `free` says which handle lines may be
    /// moved like that, by their ids. An error comes with the index of the spline that cannot be
    /// made, and leaves the sketch half done.
    pub(crate) fn follow_handles(&mut self, before: &[HandledBefore], free: impl Fn(&str) -> bool) -> std::result::Result<(), (usize, SketchError)> {
        let mut lines: std::collections::HashMap<(String, usize), usize> = std::collections::HashMap::new();
        for (i, w) in self.wires.iter().enumerate() {
            if let Some(of) = &w.handle_of {
                lines.insert((of.wire.clone(), of.index), i);
            }
        }
        for wi in 0..self.wires.len() {
            let Some(w) = self.wires.get(wi).filter(|w| !w.handles.is_empty()) else { continue };
            let (id, fit, mut handles) = (w.id.clone(), w.fit.clone(), w.handles.clone());
            let line = |index: usize| lines.get(&(id.clone(), index)).copied();
            let was = before.iter().find(|b| b.wire == wi && b.fit.len() == fit.len() && b.handles.len() == handles.len());
            let natural =
                was.filter(|b| b.natural && b.fit != fit).and_then(|_| catmull_rom::tangent_handles(&fit)).filter(|n| n.len() == handles.len());
            for (index, handle) in handles.iter_mut().enumerate() {
                let drawn = line(index).and_then(|i| self.wires.get(i));
                let now = drawn.and_then(|l| l.fit.get(1)).copied().unwrap_or(*handle);
                *handle = now;
                let Some(was) = was else { continue };
                let (Some(old), Some(from), Some(to)) = (was.handles.get(index), was.fit.get(index), fit.get(index)) else { continue };
                // One that moved itself, or that a constraint places, is where it should be.
                if now.dist(*old) > 1e-9 || drawn.is_some_and(|l| !free(&l.id)) {
                    continue;
                }
                *handle = natural.as_ref().and_then(|n| n.get(index)).copied().unwrap_or(*old + (*to - *from));
            }
            let pts = handled_polyline(&fit, &handles).map_err(|e| (wi, e))?;
            for (index, (at, end)) in fit.iter().zip(&handles).enumerate() {
                if let Some(l) = line(index).and_then(|i| self.wires.get_mut(i)) {
                    l.fit = vec![*at, *end];
                    l.pts = l.fit.clone();
                }
            }
            if let Some(w) = self.wires.get_mut(wi) {
                w.handles = handles;
                w.pts = pts;
            }
        }
        Ok(())
    }

    /// [`Sketch::follow_handles`] after a solve: a handle that a driving constraint names is where
    /// the solve put it.
    pub(crate) fn follow_solved_handles(&mut self, before: &[HandledBefore]) -> std::result::Result<(), (usize, SketchError)> {
        if before.is_empty() {
            return Ok(());
        }
        let named: std::collections::HashSet<String> =
            self.wire_constraints.iter().filter(|c| !c.driven).flat_map(|c| c.kind.wires()).map(str::to_string).collect();
        self.follow_handles(before, |line| !named.contains(line))
    }

    /// Whether the saved handle lines each stand at a fit point of a spline with handles, one at
    /// each at most.
    pub(crate) fn handle_lines_ok(&self) -> bool {
        let handled: std::collections::HashMap<&str, usize> =
            self.wires.iter().filter(|w| !w.handles.is_empty()).map(|w| (w.id.as_str(), w.handles.len())).collect();
        let mut seen = std::collections::HashSet::new();
        self.wires
            .iter()
            .filter_map(|w| w.handle_of.as_ref())
            .all(|of| handled.get(of.wire.as_str()).is_some_and(|n| of.index < *n) && seen.insert(of))
    }
}

#[cfg(test)]
#[path = "wire_handles_tests.rs"]
mod tests;
