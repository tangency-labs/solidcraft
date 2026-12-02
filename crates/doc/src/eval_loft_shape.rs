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
use solidcore_record::{Seg2, Vec2, Vec3};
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
    let mut out = Vec::with_capacity(connectors.len());
    for (c, connector) in connectors.iter().enumerate() {
        if connector.points.len() != sections.len() {
            return Err(DocError::Invalid(format!(
                "loft connector {} has {} points: it needs one on each of the {} sections, in order",
                c + 1,
                connector.points.len(),
                sections.len()
            )));
        }
        let points = connector.points.iter().zip(sections).enumerate().map(|(s, (point, sec))| resolved(c, s, point, sec)).collect::<Result<Vec<_>>>()?;
        out.push(points);
    }
    let end = |l: &Option<LoftEndLeave>| l.map_or_else(kernel::LoftLeave::default, |l| kernel::LoftLeave { angle: l.angle, strength: l.strength });
    Ok(kernel::LoftShape { connectors: out, leave: [end(&leave[0]), end(&leave[1])] })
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
/// sketch curve it lies on and the fraction of that curve's parameter there, as a connector point
/// stores it. `curve` is `None` where the section's segment lies on no one curve; `fraction` is
/// then 0.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandlePoint {
    pub at: [f64; 3],
    pub curve: Option<String>,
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

/// The arrows at the first or the last section: their `foot` on the section's curve (the middle
/// of the section's first segment), the section plane's unit `normal` (as the sketch faces, not
/// turned towards the loft), the section's `tangent` there (its direction along the section,
/// not of unit length), the end's `angle` (degrees) and `strength` as stored (0 and 1 when
/// none). `leaving` (the unit direction the loft leaves the section in there today) and
/// `outward` (the unit outward direction in the section's plane) need a kernel query that does
/// not exist yet and are `None`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandleEnd {
    pub foot: LoftHandlePoint,
    pub normal: [f64; 3],
    pub tangent: [f64; 3],
    pub leaving: Option<[f64; 3]>,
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
}

/// A section's lookups for its handles: each segment's curve, and each curve's pieces.
struct Lookup<'a, 'b> {
    sec: &'a ShapeSection<'b>,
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
        Lookup { sec, seg_curves, pieces }
    }

    /// The point `p` of segment `piece`, for the app.
    fn point(&self, piece: usize, p: Vec2) -> LoftHandlePoint {
        let curve = self.seg_curves.get(piece).cloned().flatten();
        let fraction = curve.as_ref().and_then(|id| self.pieces.get(id)).and_then(|pieces| curve_fraction(pieces, p)).map_or(0.0, |(f, _)| f);
        LoftHandlePoint { at: <[f64; 3]>::from(self.sec.ss.plane.to_world(p)), curve, fraction }
    }

    /// The point of segment `piece` at the fraction `fraction` of its own parameter.
    fn at(&self, piece: usize, fraction: f64) -> Option<LoftHandlePoint> {
        let seg = self.sec.segs.get(piece)?;
        Some(self.point(piece, seg.point_at(fraction.clamp(0.0, 1.0))))
    }

    /// The section's outline as a polyline, each point placed on its curve.
    fn outline(&self) -> LoftHandleSection {
        let length: f64 = self.sec.segs.iter().map(|s| s.length()).sum();
        let tol = (length * 1e-3).max(1e-2);
        let mut outline = Vec::new();
        for (i, seg) in self.sec.segs.iter().enumerate() {
            let pts = seg.polyline(tol);
            // Each segment starts where the one before it ends.
            for p in pts.into_iter().skip(usize::from(i > 0)) {
                outline.push(self.point(i, p));
            }
        }
        LoftHandleSection { outline }
    }

    /// The arrows at this section, its end `leave` as stored.
    fn end(&self, leave: Option<LoftEndLeave>) -> Option<LoftHandleEnd> {
        let seg = self.sec.segs.first()?;
        let plane = &self.sec.ss.plane;
        let leave = leave.unwrap_or(LoftEndLeave { angle: 0.0, strength: 1.0 });
        Some(LoftHandleEnd {
            foot: self.point(0, seg.point_at(0.5)),
            normal: <[f64; 3]>::from(plane.normal()),
            tangent: <[f64; 3]>::from(plane.dir_to_world(seg.derivative(0.5))),
            leaving: None,
            outward: None,
            angle: leave.angle,
            strength: leave.strength,
        })
    }
}

/// The handles of a loft through `sections` (in the feature's order) with `joins` (which segments
/// of each section go on the drawn curve of the one before), `rails` (polylines) and its stored
/// `connectors` and `leave`.
fn handles_of(
    sections: &[ShapeSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    connectors: &[LoftConnector],
    leave: &[Option<LoftEndLeave>; 2],
) -> Result<LoftHandles> {
    let shape = kernel_shape(connectors, leave, sections)?;
    let secs: Vec<_> = sections.iter().map(|s| (s.ss.plane, s.segs.to_vec())).collect();
    let shown = kernel::loft_shown(&secs, joins, rails, &shape)?;
    let lookups: Vec<Lookup> = sections.iter().map(Lookup::new).collect();
    let connectors = shown
        .iter()
        .filter_map(|c| {
            let points = c.points.iter().zip(&lookups).map(|(p, l)| l.at(p.piece, p.fraction)).collect::<Option<Vec<_>>>()?;
            Some(LoftHandleConnector { stored: c.connector, points })
        })
        .collect();
    let ends = [lookups.first().and_then(|l| l.end(leave[0])), lookups.last().and_then(|l| l.end(leave[1]))].into_iter().flatten().collect();
    Ok(LoftHandles { sections: lookups.iter().map(Lookup::outline).collect(), connectors, ends })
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
            for sec in sections {
                let ss = st
                    .sketch(sec.sketch.0)
                    .ok_or_else(|| DocError::Unknown(format!("sketch {} (it must come earlier in the timeline)", sec.sketch)))?;
                let regions = solidcraft_sketch::merge_regions(&super::select_profiles(ss, &sec.profiles)?);
                let [r] = &regions[..] else { return Err(DocError::Invalid("each loft section must be one profile".into())) };
                found.push((ss, r.outer.segs.clone()));
            }
            let sections: Vec<ShapeSection> = found.iter().map(|(ss, segs)| ShapeSection { ss: *ss, segs: segs.as_slice() }).collect();
            let joins: Vec<Vec<bool>> = sections.iter().map(|s| super::surface::section_joins(s.ss, s.segs)).collect();
            let rails = match sections.first().and_then(|s| s.segs.first().map(|seg| s.ss.plane.to_world(seg.start()))) {
                Some(start) if !rails.is_empty() => super::rail_polylines(doc, st, rails, component, start)?,
                _ => Vec::new(),
            };
            handles_of(&sections, &joins, &rails, connectors, leave)
        }
        FeatureKind::SurfaceLoft { sections, rails, connectors, leave, .. } => {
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
            handles_of(&sections, &joins, &rails, connectors, leave)
        }
        _ => Err(DocError::Invalid("only a loft or a surface loft has connectors".into())),
    }
}
