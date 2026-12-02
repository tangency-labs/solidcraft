//! Shape control of a loft (#16528), for Loft and Surface Loft: each connector's point found from
//! the sketch curve it names on the section's segments as the kernel takes them, the end angles
//! and strengths for the kernel, and the handles the app draws to edit them ([`loft_handles`]).
//!
//! A connector point follows the design: it names a curve of the section's sketch and a fraction
//! of that curve's own parameter. Here it becomes the kernel's piece (a segment of the section, as
//! the profile or chain gives it) and the fraction of that segment's own parameter, by finding the
//! segment the curve's point lies on. A curve the section no longer has is the typed error
//! [`DocError::LoftConnectorLost`]; a connector is never dropped.

use std::collections::BTreeMap;

use serde::Serialize;
use solidcore_record::{Loop2, Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel as kernel;

use super::{ModelState, SolvedSketch};
use crate::config::ExactSketchCurves;
use crate::{DocError, Document, FeatureKind, LoftConnector, LoftConnectorOn, LoftConnectorPoint, LoftEndLeave, Result};

/// A loft section as its shape control reads it: the sketch it is drawn in (in the frame the loft
/// is built in) and its segments as the loft hands them to the kernel.
pub(crate) struct ShapeSection<'a> {
    pub ss: &'a SolvedSketch,
    pub segs: &'a [Seg2],
}

/// The pieces a sketch curve is drawn as, which its parameter runs through
/// ([`crate::LoftConnectorPoint`]): a free-form curve's exact pieces, else its segments.
fn curve_pieces(ss: &SolvedSketch, ci: usize) -> Vec<Seg2> {
    ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci))
}

/// The point of a curve (its `pieces`) at the fraction `at` of its parameter.
fn on_curve(pieces: &[Seg2], at: f64) -> Option<Vec2> {
    let n = pieces.len();
    if n == 0 || !at.is_finite() {
        return None;
    }
    let x = at.clamp(0.0, 1.0) * n as f64;
    let k = (x.floor() as usize).min(n - 1);
    pieces.get(k).map(|s| s.point_at((x - k as f64).clamp(0.0, 1.0)))
}

/// The fraction of a curve's parameter (its `pieces`) nearest the point `p`, and how far from `p`
/// the curve is there.
fn curve_fraction(pieces: &[Seg2], p: Vec2) -> Option<(f64, f64)> {
    let n = pieces.len() as f64;
    pieces
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let t = s.closest_param(p).clamp(0.0, 1.0);
            ((k as f64 + t) / n, s.point_at(t).dist(p))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// How far from a section's segments (mm) a connector's point may be and still be on them: a
/// millionth of the section's length, and at least a millionth of a millimetre.
fn on_section_tolerance(segs: &[Seg2]) -> f64 {
    1e-6 * segs.iter().map(|s| s.length()).sum::<f64>().max(1.0)
}

/// The kernel's shape control for a loft's `connectors` and `leave` on its `sections` (in the
/// feature's order).
///
/// # Errors
/// A connector without one point a section, a point outside 0 to 1, or on a section picked from a
/// body's edges (not supported yet); [`DocError::LoftConnectorLost`] for a point whose curve the
/// section no longer has.
pub(crate) fn kernel_shape(connectors: &[LoftConnector], leave: &[Option<LoftEndLeave>; 2], sections: &[ShapeSection]) -> Result<kernel::LoftShape> {
    let connectors = connectors.iter().enumerate().map(|(c, connector)| resolved_connector(c, connector, sections)).collect::<Result<Vec<_>>>()?;
    Ok(kernel::LoftShape { connectors, leave: kernel_leave(leave) })
}

/// [`kernel_shape`] for the handles, which show what they can: the connectors that resolve, the
/// place of each in `connectors`, and why each other one is left out.
fn kernel_shape_kept(connectors: &[LoftConnector], leave: &[Option<LoftEndLeave>; 2], sections: &[ShapeSection]) -> (kernel::LoftShape, Vec<usize>, Vec<String>) {
    let (mut kept, mut places, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    for (c, connector) in connectors.iter().enumerate() {
        match resolved_connector(c, connector, sections) {
            Ok(points) => {
                kept.push(points);
                places.push(c);
            }
            Err(e) => problems.push(e.to_string()),
        }
    }
    (kernel::LoftShape { connectors: kept, leave: kernel_leave(leave) }, places, problems)
}

/// The ends as the kernel takes them: none is angle 0 and strength 1.
fn kernel_leave(leave: &[Option<LoftEndLeave>; 2]) -> [kernel::LoftLeave; 2] {
    leave.map(|l| l.map_or_else(kernel::LoftLeave::default, |l| kernel::LoftLeave { angle: l.angle, strength: l.strength }))
}

/// Connector `c`'s points as the kernel takes them, one on each of `sections`.
fn resolved_connector(c: usize, connector: &LoftConnector, sections: &[ShapeSection]) -> Result<Vec<kernel::LoftPoint>> {
    if connector.points.len() != sections.len() {
        return Err(DocError::Invalid(format!(
            "loft connector {} has {} points: it needs one on each of the {} sections, in order",
            c + 1,
            connector.points.len(),
            sections.len()
        )));
    }
    connector.points.iter().zip(sections).enumerate().map(|(s, (point, sec))| resolved(c, s, point, sec)).collect()
}

/// Connector `c`'s point `point` on section `s`, `sec`, as the kernel takes it: the segment the
/// curve's point lies on, and the fraction of that segment's own parameter there.
fn resolved(c: usize, s: usize, point: &LoftConnectorPoint, sec: &ShapeSection) -> Result<kernel::LoftPoint> {
    let id = match &point.on {
        LoftConnectorOn::Curve(id) => id,
        LoftConnectorOn::Edge(_) => {
            return Err(DocError::Invalid("not supported yet: a loft connector on a section picked from a body's edges".into()));
        }
    };
    if !(point.at.is_finite() && (0.0..=1.0).contains(&point.at)) {
        return Err(DocError::Invalid(format!("loft connector {}'s point on section {} must be at a fraction from 0 to 1", c + 1, s + 1)));
    }
    let lost = || DocError::LoftConnectorLost { connector: c, section: s, what: format!("curve `{id}`") };
    let ci = sec.ss.sketch.curve_index(id).ok_or_else(lost)?;
    let p = on_curve(&curve_pieces(sec.ss, ci), point.at).ok_or_else(lost)?;
    let (piece, fraction, distance) = sec
        .segs
        .iter()
        .enumerate()
        .map(|(i, seg)| {
            let t = seg.closest_param(p).clamp(0.0, 1.0);
            (i, t, seg.point_at(t).dist(p))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .ok_or_else(lost)?;
    if !(distance <= on_section_tolerance(sec.segs)) {
        return Err(lost());
    }
    Ok(kernel::LoftPoint { piece, fraction })
}

/// A point of a loft section, for the app: where it is (in the frame the loft is built in), the
/// sketch curve it lies on and the fraction of that curve's own parameter there (in the curve's
/// drawn direction, whichever way the section runs), as a connector point stores it. `curve` is
/// `None` where the section's segment lies on no one curve; `fraction` is then 0. At a joint
/// between two curves `curve` and `fraction` are the point as the start of the curve that
/// follows (in the section's order) and `before` is the same point as the end of the curve before
/// it; `before` is left out elsewhere, and where both are one curve.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandlePoint {
    pub at: [f64; 3],
    pub curve: Option<String>,
    pub fraction: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<LoftHandleLabel>,
}

/// A point of a section as a point of one sketch curve: the curve's id and the fraction of its own
/// parameter there.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandleLabel {
    pub curve: String,
    pub fraction: f64,
}

/// A section's outline for the app, as a polyline whose every point says where it is on the
/// section's curves: a connector's dot slides along it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandleSection {
    pub outline: Vec<LoftHandlePoint>,
}

/// A connector the loft shows: a stored one (its place in the feature's `connectors`), or a pair
/// of vertices the loft pairs by itself (`None`), with its point on every section in order.
/// Dragging a dot of one the loft found stores it as a new connector with these points.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandleConnector {
    pub stored: Option<usize>,
    pub points: Vec<LoftHandlePoint>,
}

/// The arrows at the first or the last section. `foot` is on the section's curve: the middle of
/// the first curve of the section as the loft's skin takes it (after matching), placed on the
/// sketch curve it lies on. The kernel's frame there, from the loft built without end
/// conditions: `leaving` the unit direction the loft leaves the section in (into the loft),
/// `speed` the length of its derivative across the sections, `tangent` the section's unit
/// tangent, `normal` the section plane's unit normal towards the loft and `outward` the
/// section's unit outward normal in its plane (the side a positive angle turns to). The end's
/// `angle` (degrees) and `strength` as stored (0 and 1 when none). Where the kernel gives no
/// frame (a loft along rails, sections with holes, a section that is not planar for `normal`
/// and `outward`), those fields are `None` and `foot` is the middle of the section's first
/// segment as drawn.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandleEnd {
    pub foot: LoftHandlePoint,
    pub leaving: Option<[f64; 3]>,
    pub speed: Option<f64>,
    pub tangent: Option<[f64; 3]>,
    pub normal: Option<[f64; 3]>,
    pub outward: Option<[f64; 3]>,
    pub angle: f64,
    pub strength: f64,
}

/// What the app draws to edit a loft's shape ([`loft_handles`]), all in the frame the loft is
/// built in (the model's, without the feature's component placement).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandles {
    /// Each section's outline, in the feature's section order.
    pub sections: Vec<LoftHandleSection>,
    /// Every connector the loft shows: each stored one, and each pair of vertices it pairs by
    /// itself.
    pub connectors: Vec<LoftHandleConnector>,
    /// The first section's arrows, then the last's.
    pub ends: Vec<LoftHandleEnd>,
    /// Why connectors are missing: each stored connector that does not resolve on its sections,
    /// and the loft's refusal of the connectors when it does not match them (the stored ones
    /// are then shown as stored, and none the loft would find by itself).
    pub problems: Vec<String>,
}

/// A section's lookups for its handles: each segment's curve, and each curve's pieces.
struct Lookup<'a, 'b> {
    sec: &'a ShapeSection<'b>,
    /// Whether the section closes: its last segment ends where its first starts.
    closed: bool,
    seg_curves: Vec<Option<String>>,
    pieces: BTreeMap<String, Vec<Seg2>>,
}

impl<'a, 'b> Lookup<'a, 'b> {
    fn new(sec: &'a ShapeSection<'b>) -> Self {
        let curves = ExactSketchCurves::new(sec.ss);
        let seg_curves: Vec<Option<String>> =
            sec.segs.iter().map(|seg| curves.find_free_form(seg).or_else(|| curves.find_all_along(seg).into_iter().next())).collect();
        let mut pieces = BTreeMap::new();
        for id in seg_curves.iter().flatten() {
            if !pieces.contains_key(id)
                && let Some(ci) = sec.ss.sketch.curve_index(id)
            {
                pieces.insert(id.clone(), curve_pieces(sec.ss, ci));
            }
        }
        let closed = sec.segs.first().zip(sec.segs.last()).is_some_and(|(a, b)| a.start().dist(b.end()) <= 1e-6);
        Lookup { sec, closed, seg_curves, pieces }
    }

    /// The point `p` of segment `piece`, for the app.
    fn point(&self, piece: usize, p: Vec2) -> LoftHandlePoint {
        let curve = self.seg_curves.get(piece).cloned().flatten();
        let fraction = curve.as_ref().and_then(|id| self.pieces.get(id)).and_then(|pieces| curve_fraction(pieces, p)).map_or(0.0, |(f, _)| f);
        LoftHandlePoint { at: <[f64; 3]>::from(self.sec.ss.plane.to_world(p)), curve, fraction, before: None }
    }

    /// The segment after `piece` in the section's order, round a closed section.
    fn next(&self, piece: usize) -> Option<usize> {
        let n = self.sec.segs.len();
        if piece + 1 < n { Some(piece + 1) } else { self.closed.then_some(0).filter(|_| n > 0) }
    }

    /// The segment before `piece` in the section's order, round a closed section.
    fn previous(&self, piece: usize) -> Option<usize> {
        match piece.checked_sub(1) {
            Some(before) => Some(before),
            None => self.closed.then(|| self.sec.segs.len().checked_sub(1)).flatten(),
        }
    }

    /// The point `p` where segment `piece` starts: the start of its curve, and the end of the
    /// curve of the segment before it where that is another curve.
    fn joint(&self, piece: usize, p: Vec2) -> LoftHandlePoint {
        let mut point = self.point(piece, p);
        let before = self.previous(piece).and_then(|b| self.seg_curves.get(b).cloned().flatten());
        if let Some(id) = before
            && point.curve.as_ref() != Some(&id)
            && let Some((fraction, _)) = self.pieces.get(&id).and_then(|pieces| curve_fraction(pieces, p))
        {
            point.before = Some(LoftHandleLabel { curve: id, fraction });
        }
        point
    }

    /// The point of segment `piece` at the fraction `fraction` of its own parameter (a piece past
    /// the section's last is its last, so a point is never lost; `curve` says where it is).
    fn at(&self, piece: usize, fraction: f64) -> LoftHandlePoint {
        let piece = piece.min(self.sec.segs.len().saturating_sub(1));
        let Some(seg) = self.sec.segs.get(piece) else {
            return LoftHandlePoint { at: <[f64; 3]>::from(self.sec.ss.plane.origin), curve: None, fraction: 0.0, before: None };
        };
        let fraction = fraction.clamp(0.0, 1.0);
        let p = seg.point_at(fraction);
        // A point at a segment's end is a joint: the start of the segment that follows.
        if fraction <= 1e-12 {
            self.joint(piece, p)
        } else if fraction >= 1.0 - 1e-12 {
            match self.next(piece) {
                Some(next) => self.joint(next, p),
                None => self.point(piece, p),
            }
        } else {
            self.point(piece, p)
        }
    }

    /// The section's outline as a polyline, each point placed on its curve.
    fn outline(&self) -> LoftHandleSection {
        let length: f64 = self.sec.segs.iter().map(|s| s.length()).sum();
        let tol = (length * 1e-3).max(1e-2);
        let n = self.sec.segs.len();
        let mut outline = Vec::new();
        for (i, seg) in self.sec.segs.iter().enumerate() {
            let pts = seg.polyline(tol);
            let last = pts.len().saturating_sub(1);
            for (k, p) in pts.into_iter().enumerate() {
                if k == last && i + 1 < n {
                    // The next segment starts here, and labels the joint.
                    continue;
                }
                outline.push(if k == 0 {
                    self.joint(i, p)
                } else if k == last && self.closed {
                    // The section closes where it started.
                    self.joint(0, p)
                } else {
                    self.point(i, p)
                });
            }
        }
        LoftHandleSection { outline }
    }

    /// The point `at` (on the section, in space) placed on the segment nearest it.
    fn place(&self, at: Vec3) -> Option<LoftHandlePoint> {
        let p = self.sec.ss.plane.to_local(at);
        let (piece, t, _) = self
            .sec
            .segs
            .iter()
            .enumerate()
            .map(|(i, seg)| {
                let t = seg.closest_param(p).clamp(0.0, 1.0);
                (i, t, seg.point_at(t).dist(p))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let seg = self.sec.segs.get(piece)?;
        Some(LoftHandlePoint { at: <[f64; 3]>::from(at), ..self.point(piece, seg.point_at(t)) })
    }

    /// The arrows at this section: the kernel's `frame` there (if it gave one), and its end
    /// `leave` as stored.
    fn end(&self, frame: Option<&kernel::LoftEndFrame>, leave: Option<LoftEndLeave>) -> Option<LoftHandleEnd> {
        let seg = self.sec.segs.first()?;
        let leave = leave.unwrap_or(LoftEndLeave { angle: 0.0, strength: 1.0 });
        let v = |v: Vec3| <[f64; 3]>::from(v);
        let foot = match frame.and_then(|f| self.place(f.foot)) {
            Some(foot) => foot,
            None => self.point(0, seg.point_at(0.5)),
        };
        Some(LoftHandleEnd {
            foot,
            leaving: frame.map(|f| v(f.leaving)),
            speed: frame.map(|f| f.speed),
            tangent: frame.map(|f| v(f.tangent)),
            normal: frame.and_then(|f| f.normal).map(v),
            outward: frame.and_then(|f| f.outward).map(v),
            angle: leave.angle,
            strength: leave.strength,
        })
    }
}

/// The kernel's frames at the ends of a loft (first section given, then last), from its shape
/// control and its sections (plane and segments, in the feature's order); `None` where it has
/// none.
type EndFrames<'a> = Box<dyn FnOnce(&kernel::LoftShape, &[(Plane, Vec<Seg2>)]) -> Option<[kernel::LoftEndFrame; 2]> + 'a>;

/// The handles of a loft through `sections` (in the feature's order) with `joins` (which segments
/// of each section go on the drawn curve of the one before), `rails` (polylines), its stored
/// `connectors` and `leave`, and the kernel's `frames` at its ends.
fn handles_of(
    sections: &[ShapeSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    connectors: &[LoftConnector],
    leave: &[Option<LoftEndLeave>; 2],
    frames: EndFrames,
) -> Result<LoftHandles> {
    let (shape, places, mut problems) = kernel_shape_kept(connectors, leave, sections);
    let secs: Vec<_> = sections.iter().map(|s| (s.ss.plane, s.segs.to_vec())).collect();
    // A loft that does not match its sections with these connectors still shows them, as stored.
    let shown = kernel::loft_shown(&secs, joins, rails, &shape).unwrap_or_else(|e| {
        problems.push(e.to_string());
        shape.connectors.iter().enumerate().map(|(i, points)| kernel::LoftShown { connector: Some(i), points: points.clone() }).collect()
    });
    let frames = frames(&shape, secs.as_slice());
    let [first, last] = match &frames {
        Some([a, b]) => [Some(a), Some(b)],
        None => [None, None],
    };
    let lookups: Vec<Lookup> = sections.iter().map(Lookup::new).collect();
    let connectors = shown
        .iter()
        .map(|c| LoftHandleConnector {
            stored: c.connector.and_then(|i| places.get(i).copied()),
            points: c.points.iter().zip(&lookups).map(|(p, l)| l.at(p.piece, p.fraction)).collect(),
        })
        .collect();
    let ends = [lookups.first().and_then(|l| l.end(first, leave[0])), lookups.last().and_then(|l| l.end(last, leave[1]))].into_iter().flatten().collect();
    Ok(LoftHandles { sections: lookups.iter().map(Lookup::outline).collect(), connectors, ends, problems })
}

/// What the app draws to edit the shape of a loft described by `kind` (a [`FeatureKind::Loft`] or
/// [`FeatureKind::SurfaceLoft`], as a feature stores it or as its command would make it) in
/// `component`, read against the model `st`: every section's outline, every connector the loft
/// shows (stored ones and the vertex pairs it finds by itself) with its point on every section,
/// and the arrows at the first and the last section. Exact: from the sections' own segments and
/// the kernel's matching, no mesh.
///
/// # Errors
/// A loft to a point or along a centerline, a surface loft through 3D sketch curves or a body's
/// edges (not supported yet), a section that is not one profile or chain, and whatever the loft
/// itself refuses of its connectors.
pub fn loft_handles(doc: &Document, st: &ModelState, kind: &FeatureKind, component: u64) -> Result<LoftHandles> {
    match kind {
        FeatureKind::Loft { sections, rails, centerline, connectors, leave, .. } => {
            if sections.iter().any(|s| s.point.is_some()) {
                return Err(DocError::Invalid("a loft to a point has no connectors or end arrows".into()));
            }
            if centerline.is_some() {
                return Err(DocError::Invalid("not supported yet: connectors and end arrows on a loft along a centerline".into()));
            }
            let mut found = Vec::with_capacity(sections.len());
            let mut holes = false;
            for sec in sections {
                let ss = st
                    .sketch(sec.sketch.0)
                    .ok_or_else(|| DocError::Unknown(format!("sketch {} (it must come earlier in the timeline)", sec.sketch)))?;
                let regions = solidcraft_sketch::merge_regions(&super::select_profiles(ss, &sec.profiles)?);
                let [r] = &regions[..] else { return Err(DocError::Invalid("each loft section must be one profile".into())) };
                holes |= !r.holes.is_empty();
                found.push((ss, r.outer.segs.clone()));
            }
            let sections: Vec<ShapeSection> = found.iter().map(|(ss, segs)| ShapeSection { ss: *ss, segs: segs.as_slice() }).collect();
            let joins: Vec<Vec<bool>> = sections.iter().map(|s| super::surface::section_joins(s.ss, s.segs)).collect();
            let rails = match sections.first().and_then(|s| s.segs.first().map(|seg| s.ss.plane.to_world(seg.start()))) {
                Some(start) if !rails.is_empty() => super::rail_polylines(doc, st, rails, component, start)?,
                _ => Vec::new(),
            };
            // The frames of the loft as it is built: through the outlines, without rails (a loft
            // with holes or rails takes no end angle, and has none).
            let plain = rails.is_empty() && !holes;
            let flat: Vec<bool> = joins.iter().flatten().copied().collect();
            let frames: EndFrames = Box::new(move |shape: &kernel::LoftShape, secs: &[(Plane, Vec<Seg2>)]| {
                if !plain {
                    return None;
                }
                let outlines: Vec<(Plane, Loop2)> = secs.iter().map(|(p, segs)| (*p, Loop2 { segs: segs.clone() })).collect();
                kernel::loft_end_frames(&outlines, &flat, shape).ok()
            });
            handles_of(&sections, &joins, &rails, connectors, leave, frames)
        }
        FeatureKind::SurfaceLoft { sections, rails, rail_fit, connectors, leave, .. } => {
            let mut found = Vec::with_capacity(sections.len());
            for sec in sections {
                if sec.body.is_some() || super::surface::section_in_space(st, sec) {
                    return Err(DocError::Invalid(
                        "not supported yet: connectors and end arrows on a surface loft through 3D sketch curves or a body's edges".into(),
                    ));
                }
                let raw = super::surface::loft_section_sketch(st, sec)?;
                found.push(super::surface::planar_loft_section_in(doc, raw, component, sec)?);
            }
            let sections: Vec<ShapeSection> = found.iter().map(|(ss, segs)| ShapeSection { ss, segs: segs.as_slice() }).collect();
            let joins: Vec<Vec<bool>> = sections.iter().map(|s| super::surface::section_joins(s.ss, s.segs)).collect();
            let rails = match sections.first().and_then(|s| s.segs.first().map(|seg| s.ss.plane.to_world(seg.start()))) {
                Some(start) if !rails.is_empty() => super::rail_polylines(doc, st, rails, component, start)?,
                _ => Vec::new(),
            };
            // The frames of the sheet as it is built, through the same sections and rails.
            let fit = super::kernel_rail_fit(*rail_fit);
            let (frame_joins, frame_rails) = (joins.clone(), rails.clone());
            let frames: EndFrames = Box::new(move |shape: &kernel::LoftShape, secs: &[(Plane, Vec<Seg2>)]| {
                kernel::loft_sheet_end_frames(secs, &frame_joins, &frame_rails, fit, shape).ok()
            });
            handles_of(&sections, &joins, &rails, connectors, leave, frames)
        }
        _ => Err(DocError::Invalid("only a loft or a surface loft has connectors".into())),
    }
}
