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

use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel as kernel;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_sketch::Sketch;

use super::{ModelState, SolvedSketch, Traced};
use crate::config::ExactSketchCurves;
use crate::{DocError, Document, FeatureKind, LoftConnector, LoftConnectorPoint, LoftEndLeave, Result};

/// A loft section as its shape control reads it: the sketch it is drawn in (in the frame the loft
/// is built in) and its segments as the loft hands them to the kernel.
pub(crate) struct ShapeSection<'a> {
    pub ss: &'a SolvedSketch,
    pub segs: &'a [Seg2],
}

/// The pieces a sketch curve is drawn as, which its parameter runs through
/// ([`crate::LoftConnectorPoint`]): a free-form curve's exact pieces, else its segments.
pub(super) fn curve_pieces(ss: &SolvedSketch, ci: usize) -> Vec<Seg2> {
    sketch_curve_pieces(&ss.sketch, ci)
}

fn sketch_curve_pieces(sketch: &Sketch, ci: usize) -> Vec<Seg2> {
    sketch.exact_segs(ci).unwrap_or_else(|| sketch.segs(ci))
}

impl Document {
    /// Whether a loft has a connector with a point on sketch `sketch`.
    pub fn has_loft_connectors_on(&self, sketch: u64) -> bool {
        self.features
            .iter()
            .any(|f| connector_sections(&f.kind).is_some_and(|(connectors, sections)| !connectors.is_empty() && sections.contains(&Some(sketch))))
    }

    /// A Break or Trim took sketch `sketch` from `before` to `after`: each loft connector's point
    /// on a curve it cut stays where it was, on the piece that now holds it. A point no piece
    /// holds is left as it is. A section of such a Surface Loft that lists its curves takes the
    /// new pieces of the ones it lists, so it keeps its whole run and the point's curve is on it.
    pub fn follow_loft_connectors(&mut self, sketch: u64, before: &Sketch, after: &Sketch) {
        // The curves the cut made: none when it only shortened a curve.
        let made: Vec<usize> =
            (0..after.curves.len()).filter(|&i| after.curves.get(i).is_some_and(|c| before.curve_index(&c.id).is_none())).collect();
        let moved = |point: &LoftConnectorPoint| -> Option<LoftConnectorPoint> {
            let p = on_curve(&sketch_curve_pieces(before, before.curve_index(&point.curve)?), point.at)?;
            let tolerance = on_section_tolerance(&sketch_curve_pieces(before, before.curve_index(&point.curve)?));
            let kept = after.curve_index(&point.curve);
            if kept.and_then(|i| on_curve(&sketch_curve_pieces(after, i), point.at)).is_some_and(|q| q.dist(p) <= tolerance) {
                return None;
            }
            kept.into_iter()
                .chain(made.iter().copied())
                .filter_map(|i| {
                    let (at, distance) = curve_fraction(&sketch_curve_pieces(after, i), p, None)?;
                    let curve = after.curves.get(i)?.id.clone();
                    (distance <= tolerance).then_some((distance, LoftConnectorPoint { curve, at }))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, point)| point)
        };
        // Each new curve with the one it was cut from: the one its middle lay on.
        let cut_from: Vec<(String, String)> = made
            .iter()
            .filter_map(|&i| {
                let middle = on_curve(&sketch_curve_pieces(after, i), 0.5)?;
                let old = (0..before.curves.len()).find(|&j| {
                    let pieces = sketch_curve_pieces(before, j);
                    curve_fraction(&pieces, middle, None).is_some_and(|(_, distance)| distance <= on_section_tolerance(&pieces))
                })?;
                Some((before.curves.get(old)?.id.clone(), after.curves.get(i)?.id.clone()))
            })
            .collect();
        let ids: Vec<u64> = self.features.iter().map(|f| f.id).collect();
        for id in ids {
            let Some(f) = self.feature(id) else { continue };
            let Some((connectors, sections)) = connector_sections(&f.kind) else { continue };
            if connectors.is_empty() || !sections.contains(&Some(sketch)) {
                continue;
            }
            let lists_cut = matches!(&f.kind, FeatureKind::SurfaceLoft { sections, .. }
                if sections.iter().any(|s| s.body.is_none() && s.sketch.0 == sketch && cut_from.iter().any(|(old, _)| s.curves.contains(old))));
            let mut changes = Vec::new();
            for (c, connector) in connectors.iter().enumerate() {
                for (s, point) in connector.points.iter().enumerate() {
                    if sections.get(s) == Some(&Some(sketch))
                        && let Some(new) = moved(point)
                    {
                        changes.push((c, s, new));
                    }
                }
            }
            if changes.is_empty() && !lists_cut {
                continue;
            }
            if let Some(f) = self.feature_mut(id)
                && let FeatureKind::Loft { connectors, .. } | FeatureKind::SurfaceLoft { connectors, .. } = &mut f.kind
            {
                for (c, s, new) in changes {
                    if let Some(point) = connectors.get_mut(c).and_then(|x| x.points.get_mut(s)) {
                        *point = new;
                    }
                }
            }
            if let Some(f) = self.feature_mut(id)
                && let FeatureKind::SurfaceLoft { sections, .. } = &mut f.kind
            {
                for section in sections.iter_mut().filter(|s| s.body.is_none() && s.sketch.0 == sketch) {
                    for (old, new) in &cut_from {
                        if let Some(i) = section.curves.iter().position(|c| c == old)
                            && !section.curves.contains(new)
                        {
                            section.curves.insert(i + 1, new.clone());
                        }
                    }
                }
            }
        }
    }
}

/// A loft's connectors and the sketch each of its sections is drawn in (`None` for a section
/// picked from a body's edges).
fn connector_sections(kind: &FeatureKind) -> Option<(&[LoftConnector], Vec<Option<u64>>)> {
    match kind {
        FeatureKind::Loft { sections, connectors, .. } => Some((connectors, sections.iter().map(|s| Some(s.sketch.0)).collect())),
        FeatureKind::SurfaceLoft { sections, connectors, .. } => {
            Some((connectors, sections.iter().map(|s| s.body.is_none().then_some(s.sketch.0)).collect()))
        }
        _ => None,
    }
}

/// The point of a curve (its `pieces`) at the fraction `at` of its parameter (solidcore's
/// [`kernel::profile_curve_point`]).
pub(super) fn on_curve(pieces: &[Seg2], at: f64) -> Option<Vec2> {
    kernel::profile_curve_point(pieces, at).ok()
}

/// The fraction of a curve's parameter (its `pieces`) nearest the point `p` (on piece `hint` alone
/// where given), and how far from `p` the curve is there (solidcore's
/// [`kernel::profile_curve_fraction`]).
fn curve_fraction(pieces: &[Seg2], p: Vec2, hint: Option<usize>) -> Option<(f64, f64)> {
    kernel::profile_curve_fraction(pieces, p, hint).ok().flatten()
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
    Ok(kernel::LoftShape { connectors, leave: kernel_leave(leave), ..Default::default() })
}

/// Keep circle start points on a loft with no connector given: where every section is one whole
/// sketch circle, a connector through each circle's start (the fraction 0 of its parameter), so
/// the walls pair the circles start to start and a circle drawn from another angle twists them.
/// `None` where any section is not one whole circle: its starts are paired as without the choice.
pub(crate) fn circle_start_connector(sections: &[ShapeSection]) -> Option<LoftConnector> {
    let points = sections
        .iter()
        .map(|sec| {
            let length: f64 = sec.segs.iter().map(|s| s.length()).sum();
            let tol = on_section_tolerance(sec.segs);
            sec.ss.sketch.curves.iter().enumerate().find_map(|(ci, c)| {
                let solidcraft_sketch::CurveKind::Circle { r, .. } = c.kind else { return None };
                if c.construction || !((std::f64::consts::TAU * r - length).abs() <= tol) {
                    return None;
                }
                // Three points of it on the section: another circle of its size only crosses it, in
                // no more than two.
                let pieces = curve_pieces(sec.ss, ci);
                let on_section = |at: f64| {
                    let point = sec.ss.plane.to_world(on_curve(&pieces, at)?);
                    let (_, distance) = kernel::loft_section_point(&sec.ss.plane, sec.segs, point).ok()??;
                    Some(distance <= tol)
                };
                [0.0, 0.25, 0.5].into_iter().all(|at| on_section(at) == Some(true)).then(|| LoftConnectorPoint { curve: c.id.clone(), at: 0.0 })
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(LoftConnector { points, nearest: false })
}

/// [`kernel_shape`] for the handles, which show what they can: the connectors that resolve, the
/// place of each in `connectors`, and why each other one is left out.
fn kernel_shape_kept(
    connectors: &[LoftConnector],
    leave: &[Option<LoftEndLeave>; 2],
    sections: &[ShapeSection],
) -> (kernel::LoftShape, Vec<usize>, Vec<String>) {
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
    (kernel::LoftShape { connectors: kept, leave: kernel_leave(leave), ..Default::default() }, places, problems)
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
    connector.points.iter().zip(sections).enumerate().map(|(s, (point, sec))| resolved(c, s, point, sec, connector.nearest)).collect()
}

/// Connector `c`'s point `point` on section `s`, `sec`, as the kernel takes it: the segment the
/// curve's point lies on, and the fraction of that segment's own parameter there (solidcore's
/// [`kernel::loft_section_point`]). Where a section crosses itself at the point, the segment is one
/// of the named curve's (#36244), unless `nearest` asks for the first of them, as before.
pub(super) fn resolved(c: usize, s: usize, point: &LoftConnectorPoint, sec: &ShapeSection, nearest: bool) -> Result<kernel::LoftPoint> {
    let id = &point.curve;
    if !(point.at.is_finite() && (0.0..=1.0).contains(&point.at)) {
        return Err(DocError::Invalid(format!("loft connector {}'s point on section {} must be at a fraction from 0 to 1", c + 1, s + 1)));
    }
    let lost = || DocError::LoftConnectorLost { connector: c, section: s, what: format!("curve `{id}`") };
    let ci = sec.ss.sketch.curve_index(id).ok_or_else(lost)?;
    let pieces = curve_pieces(sec.ss, ci);
    let p = on_curve(&pieces, point.at).ok_or_else(lost)?;
    let (found, distance) = kernel::loft_section_point(&sec.ss.plane, sec.segs, sec.ss.plane.to_world(p))?.ok_or_else(lost)?;
    if !(distance <= on_section_tolerance(sec.segs)) {
        return Err(lost());
    }
    if nearest {
        return Ok(found);
    }
    Ok(own_place(sec, &pieces, p, point.at)?.unwrap_or(found))
}

/// The place of `p`, a point of the sketch curve drawn as `pieces`, on a segment of `sec` that is
/// part of that curve (its start, its middle and its end lie on it), where more than one segment
/// passes through `p`: a section can cross itself there, or `p` is where two curves meet. A curve
/// that crosses itself passes `p` twice: of its segments, the one whose stretch of the curve is
/// nearest the fraction `at`. `None` where one segment alone does, or none of them is the curve's.
fn own_place(sec: &ShapeSection, pieces: &[Seg2], p: Vec2, at: f64) -> Result<Option<kernel::LoftPoint>> {
    let tolerance = on_section_tolerance(sec.segs);
    let q = sec.ss.plane.to_world(p);
    let mut through = Vec::new();
    for (i, seg) in sec.segs.iter().enumerate() {
        if let Some((place, distance)) = kernel::loft_section_point(&sec.ss.plane, std::slice::from_ref(seg), q)?
            && distance <= tolerance
        {
            through.push((kernel::LoftPoint { piece: i, fraction: place.fraction }, seg));
        }
    }
    if through.len() < 2 {
        return Ok(None);
    }
    // The fraction of the curve at `t` of a segment that is part of it.
    let along = |seg: &Seg2, t: f64| {
        let q = on_curve(std::slice::from_ref(seg), t)?;
        curve_fraction(pieces, q, None).filter(|(_, distance)| *distance <= tolerance).map(|(fraction, _)| fraction)
    };
    // How far `at` is from the segment's stretch of the curve. Its ends may be where the curve
    // crosses itself, at either fraction, so the stretch is read inside it: as long either side of
    // its middle as its quarter points are apart.
    let off = |seg: &Seg2| {
        let (middle, a, b) = (along(seg, 0.5)?, along(seg, 0.25)?, along(seg, 0.75)?);
        (along(seg, 0.0).is_some() && along(seg, 1.0).is_some()).then(|| ((at - middle).abs() - (b - a).abs()).max(0.0))
    };
    let mut best: Option<(kernel::LoftPoint, f64)> = None;
    for (place, seg) in through {
        // (a rounding's difference is none: the first of two segments that meet there)
        if let Some(off) = off(seg).filter(|off| best.as_ref().is_none_or(|(_, b)| *off < b - 1e-6)) {
            best = Some((place, off));
        }
    }
    Ok(best.map(|(place, _)| place))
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
/// section's curves: a connector's dot slides along it. `lengths` is the length along the
/// polyline at each of its points (0 at the first; a dot's place along the outline is in these
/// units) and `closed` whether it closes (solidcore's [`kernel::loft_outline_lengths`]).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandleSection {
    pub outline: Vec<LoftHandlePoint>,
    pub lengths: Vec<f64>,
    pub closed: bool,
}

/// A connector the loft shows: a stored one (its place in the feature's `connectors`), or a pair
/// of vertices the loft pairs by itself (`None`), with its point on every section in order and
/// each point's place along its section's outline (`places`, in the outline's `lengths`).
/// Dragging a dot of one the loft found stores it as a new connector with these points.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandleConnector {
    pub stored: Option<usize>,
    pub points: Vec<LoftHandlePoint>,
    pub places: Vec<f64>,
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
    /// Why this end takes no angle (rails, sections with holes, a section not in a plane, an end
    /// of the loft above g0); `None` where it takes one.
    pub angle_refused: Option<String>,
    /// Why this end takes no strength (rails, a surface loft end above g0, a solid loft's g0 end
    /// beside one above g0); `None` where it takes one.
    pub strength_refused: Option<String>,
    /// The unit direction the strength arrow stands in at angle 0: `leaving`, but at a solid
    /// loft's end above g0 the section plane's normal, along which the loft leaves there.
    /// Without either, the normal of the section's outline, turned towards the other end
    /// (solidcore's [`kernel::loft_end_arrows`]).
    pub direction: Option<[f64; 3]>,
    /// The unit direction square to `direction` that a positive angle turns the strength arrow
    /// towards, on the side of `outward` (else away from the section's middle).
    pub side: Option<[f64; 3]>,
}

/// A point of one section, as the app asks for a new connector through it: the section's place
/// (from 0, in the feature's order), the sketch curve and the fraction of its own parameter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LoftHandleAt {
    pub section: usize,
    pub curve: String,
    pub fraction: f64,
}

/// What the app draws to edit a loft's shape ([`loft_handles`]): as [`loft_handles`] gives it, in
/// the frame the loft is built in (its component's); [`LoftHandles::placed`] puts it where the
/// viewport draws it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LoftHandles {
    /// Each section's outline, in the feature's section order.
    pub sections: Vec<LoftHandleSection>,
    /// Every connector the loft shows: each stored one, and each pair of vertices it pairs by
    /// itself.
    pub connectors: Vec<LoftHandleConnector>,
    /// The first section's arrows, then the last's.
    pub ends: Vec<LoftHandleEnd>,
    /// A new connector through the point asked for ([`LoftHandleAt`]), with its point on every
    /// section where the loft's skin pairs that point; `None` when none was asked for or it cannot
    /// be placed (`problems` says why).
    pub proposed: Option<LoftHandleConnector>,
    /// Why connectors are missing: each stored connector that does not resolve on its sections,
    /// and the loft's refusal of the connectors when it does not match them (the stored ones
    /// are then shown as stored, and none the loft would find by itself).
    pub problems: Vec<String>,
}

impl LoftHandles {
    /// The handles carried by `m`, the placement of the loft's component as the viewport shows it
    /// (rigid): every point moved, every direction turned; fractions, speeds and the stored angle
    /// and strength unchanged.
    #[must_use]
    pub fn placed(mut self, m: &crate::Mat) -> Self {
        let point = |p: &mut LoftHandlePoint| p.at = <[f64; 3]>::from(crate::assembly::apply_point(m, Vec3::from(p.at)));
        let turn = |v: &mut Option<[f64; 3]>| *v = v.map(|d| <[f64; 3]>::from(crate::assembly::apply_vector(m, Vec3::from(d))));
        for s in &mut self.sections {
            s.outline.iter_mut().for_each(point);
        }
        for c in self.connectors.iter_mut().chain(&mut self.proposed) {
            c.points.iter_mut().for_each(point);
        }
        for e in &mut self.ends {
            point(&mut e.foot);
            turn(&mut e.leaving);
            turn(&mut e.tangent);
            turn(&mut e.normal);
            turn(&mut e.outward);
            turn(&mut e.direction);
            turn(&mut e.side);
        }
        self
    }
}

/// A section's lookups for its handles: each segment's curve, and each curve's pieces.
struct Lookup<'a, 'b> {
    sec: &'a ShapeSection<'b>,
    /// Whether the section closes: its last segment ends where its first starts.
    closed: bool,
    seg_curves: Vec<Option<String>>,
    /// For each segment, the piece of its curve it lies on (a region's segment is a whole piece
    /// of its curve or a part of one): found once, so placing a point is one projection.
    seg_pieces: Vec<Option<usize>>,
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
        let seg_pieces = sec
            .segs
            .iter()
            .zip(&seg_curves)
            .map(|(seg, id)| {
                let pieces = pieces.get(id.as_ref()?)?;
                let (f, _) = curve_fraction(pieces, seg.point_at(0.5), None)?;
                Some(((f * pieces.len() as f64).floor() as usize).min(pieces.len().saturating_sub(1)))
            })
            .collect();
        let closed = kernel::loft_section_closed(sec.segs);
        Lookup { sec, closed, seg_curves, seg_pieces, pieces }
    }

    /// The fraction of curve `id`'s parameter at `p`, a point of segment `seg`, searched on the
    /// segment's own piece of the curve.
    fn fraction_on(&self, id: &str, seg: usize, p: Vec2) -> Option<f64> {
        let pieces = self.pieces.get(id)?;
        let hint = self.seg_pieces.get(seg).copied().flatten();
        curve_fraction(pieces, p, hint).map(|(f, _)| f)
    }

    /// The point `p` of segment `piece`, for the app.
    fn point(&self, piece: usize, p: Vec2) -> LoftHandlePoint {
        let curve = self.seg_curves.get(piece).cloned().flatten();
        let fraction = curve.as_deref().and_then(|id| self.fraction_on(id, piece, p)).unwrap_or(0.0);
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
    /// curve of the segment before it where that is another curve, or the same curve at another
    /// fraction (a closed curve's seam: its end, 1, coming round to its start, 0). So every step
    /// of an outline has a label on its own curve at both its ends.
    fn joint(&self, piece: usize, p: Vec2) -> LoftHandlePoint {
        let mut point = self.point(piece, p);
        let before = self.previous(piece).and_then(|b| Some((b, self.seg_curves.get(b).cloned().flatten()?)));
        if let Some((b, id)) = before
            && let Some(fraction) = self.fraction_on(&id, b, p)
            && (point.curve.as_ref() != Some(&id) || (fraction - point.fraction).abs() > 1e-9)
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
        let points: Vec<Vec3> = outline.iter().map(|p| Vec3::from(p.at)).collect();
        let (lengths, closed) = kernel::loft_outline_lengths(&points);
        LoftHandleSection { outline, lengths, closed }
    }

    /// The point `at` (on the section, in space) placed on the segment nearest it (solidcore's
    /// [`kernel::loft_section_point`]).
    fn place(&self, at: Vec3) -> Option<LoftHandlePoint> {
        let (found, _) = kernel::loft_section_point(&self.sec.ss.plane, self.sec.segs, at).ok().flatten()?;
        Some(LoftHandlePoint { at: <[f64; 3]>::from(at), ..self.at(found.piece, found.fraction) })
    }

    /// The arrows at this section: the kernel's `frame` there (if it gave one), its end `leave` as
    /// stored, and why the loft takes no angle or strength (`refused`).
    fn end(&self, frame: Option<&kernel::LoftEndFrame>, leave: Option<LoftEndLeave>, refused: &LeaveRefused) -> Option<LoftHandleEnd> {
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
            angle_refused: refused.angle.clone().or_else(|| {
                frame.filter(|f| f.normal.is_none()).map(|_| "an end angle needs a section that lies in a plane: this one does not".to_string())
            }),
            strength_refused: refused.strength.clone(),
            direction: None,
            side: None,
        })
    }
}

/// Why an end of a loft takes no angle or no strength.
#[derive(Clone, Debug, Default)]
struct LeaveRefused {
    angle: Option<String>,
    strength: Option<String>,
    /// The end's continuity is above g0: the loft leaves square to the section's plane, so the
    /// strength arrow stands along its normal.
    square: bool,
}

impl LeaveRefused {
    /// Both refused at both ends, for `why`.
    fn both(why: &str) -> [Self; 2] {
        [(); 2].map(|()| LeaveRefused { angle: Some(why.to_string()), strength: Some(why.to_string()), square: false })
    }

    /// At the ends of a solid loft with one above g0: no angle, and a strength only where the
    /// `continuity` is above g0, which it scales.
    fn beside_continuity(continuity: [kernel::Continuity; 2]) -> [Self; 2] {
        continuity.map(|g| {
            let square = g != kernel::Continuity::G0;
            LeaveRefused {
                angle: Some("an end angle needs both ends of the loft at g0".into()),
                strength: (!square).then(|| "a strength at a g0 end needs the other end at g0 too".into()),
                square,
            }
        })
    }
}

/// The sentence a loft along rails is refused an end angle or strength with.
const RAILS_TAKE_NO_LEAVE: &str = "a loft that follows guide rails takes no end angle or strength: remove the rails to set them";

/// A new connector through `at`: its point on every section, as the loft's skin pairs that point
/// (solidcore's [`kernel::loft_paired_points`], through the sections matched with `shape`'s
/// connectors and the `rails`), or why it cannot be placed.
fn proposed(
    sections: &[ShapeSection],
    secs: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    shape: &kernel::LoftShape,
    ring: bool,
    at: &LoftHandleAt,
) -> std::result::Result<Vec<kernel::LoftPoint>, String> {
    let k = at.section;
    let sec = sections.get(k).ok_or_else(|| format!("the loft has no section {}", k + 1))?;
    let point = LoftConnectorPoint { curve: at.curve.clone(), at: at.fraction };
    let q = resolved(0, k, &point, sec, false).map_err(|_| format!("curve `{}` at {} is not on section {}", at.curve, at.fraction, k + 1))?;
    kernel::loft_paired_points(secs, joins, rails, shape, ring, k, q)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("the loft's pairing cannot be read at that point of section {}", k + 1))
}

/// The kernel's frames at the ends of a loft (first section given, then last), from its shape
/// control and its sections (plane and segments, in the feature's order); `None` where it has
/// none.
type EndFrames<'a> = Box<dyn FnOnce(&kernel::LoftShape, &[(Plane, Vec<Seg2>)]) -> Option<[kernel::LoftEndFrame; 2]> + 'a>;

/// The handles of a loft through `sections` (in the feature's order) with `joins` (which segments
/// of each section go on the drawn curve of the one before), `rails` (polylines), its stored
/// `connectors` and `leave`, and the kernel's `frames` at its ends. `ring`: a surface loft with both
/// ends g0, which takes closed sections in one plane ([`kernel::loft_shown`]). `steady_halves` as
/// [`kernel::LoftShape::steady_halves`].
fn handles_of(
    sections: &[ShapeSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    connectors: &[LoftConnector],
    leave: &[Option<LoftEndLeave>; 2],
    frames: EndFrames,
    refused: &[LeaveRefused; 2],
    ring: bool,
    steady_halves: bool,
    at: Option<&LoftHandleAt>,
) -> Result<LoftHandles> {
    let (shape, places, mut problems) = kernel_shape_kept(connectors, leave, sections);
    let shape = kernel::LoftShape { steady_halves, ..shape };
    let secs: Vec<_> = sections.iter().map(|s| (s.ss.plane, s.segs.to_vec())).collect();
    // A loft that does not match its sections with these connectors still shows them, as stored.
    let shown = kernel::loft_shown(&secs, joins, rails, &shape, ring).unwrap_or_else(|e| {
        problems.push(e.to_string());
        shape.connectors.iter().enumerate().map(|(i, points)| kernel::LoftShown { connector: Some(i), points: points.clone() }).collect()
    });
    let frames = frames(&shape, secs.as_slice());
    let [first, last] = match &frames {
        Some([a, b]) => [Some(a), Some(b)],
        None => [None, None],
    };
    let lookups: Vec<Lookup> = sections.iter().map(Lookup::new).collect();
    let outlines: Vec<LoftHandleSection> = lookups.iter().map(Lookup::outline).collect();
    let outline_points: Vec<Vec<Vec3>> = outlines.iter().map(|s| s.outline.iter().map(|p| Vec3::from(p.at)).collect()).collect();
    // Each point with its place along its section's outline.
    let connector = |stored: Option<usize>, points: Vec<LoftHandlePoint>| {
        let places = points
            .iter()
            .zip(outlines.iter().zip(&outline_points))
            .map(|(p, (s, pts))| kernel::loft_outline_place(pts, &s.lengths, Vec3::from(p.at)))
            .collect();
        LoftHandleConnector { stored, points, places }
    };
    let connectors = shown
        .iter()
        .map(|c| {
            let points = c.points.iter().zip(&lookups).map(|(p, l)| l.at(p.piece, p.fraction)).collect();
            connector(c.connector.and_then(|i| places.get(i).copied()), points)
        })
        .collect();
    let ends = [lookups.first().and_then(|l| l.end(first, leave[0], &refused[0])), lookups.last().and_then(|l| l.end(last, leave[1], &refused[1]))];
    let mut ends: Vec<LoftHandleEnd> = ends.into_iter().flatten().collect();
    // The directions the arrows stand in, each end's from its section's outline.
    let feet: Vec<Vec3> = ends.iter().map(|e| Vec3::from(e.foot.at)).collect();
    let last_section = outlines.len().saturating_sub(1);
    for (e, end) in ends.iter_mut().enumerate() {
        let k = if e == 0 { 0 } else { last_section };
        let (Some(s), Some(pts), Some(foot)) = (outlines.get(k), outline_points.get(k), feet.get(e)) else { continue };
        let given = kernel::LoftArrowsGiven {
            foot: *foot,
            other: feet.get(1 - e.min(1)).copied(),
            leaving: end.leaving.filter(|_| !refused.get(e).is_some_and(|r| r.square)).map(Vec3::from),
            normal: end.normal.map(Vec3::from),
            tangent: end.tangent.map(Vec3::from),
            outward: end.outward.map(Vec3::from),
            outline: pts,
            lengths: &s.lengths,
        };
        if let Some((direction, side)) = kernel::loft_end_arrows(&given) {
            end.direction = Some(<[f64; 3]>::from(direction));
            end.side = side.map(<[f64; 3]>::from);
        }
    }
    let proposed = at.and_then(|at| match proposed(sections, &secs, joins, rails, &shape, ring, at) {
        Ok(points) => Some(connector(None, points.iter().zip(&lookups).map(|(p, l)| l.at(p.piece, p.fraction)).collect())),
        Err(why) => {
            problems.push(format!("a new connector: {why}"));
            None
        }
    });
    Ok(LoftHandles { sections: outlines, connectors, ends, proposed, problems })
}

/// The guide rails as the loft through `sections` follows them, so its handles show the pairing it
/// is built with: chosen as the body's are ([`super::along_rails`]), by whether they meet the
/// sections. Rails that miss a section either way, which the loft refuses, as they are sampled.
fn rails_as_built(doc: &Document, st: &ModelState, rails: &[crate::SweepRail], component: u64, sections: &[ShapeSection]) -> Result<Vec<Vec<Vec3>>> {
    let start = sections.first().and_then(|s| s.segs.first().map(|seg| s.ss.plane.to_world(seg.start())));
    let Some(start) = start.filter(|_| !rails.is_empty()) else { return Ok(Vec::new()) };
    let planes: Vec<_> = sections.iter().map(|s| super::rail_plane(&s.ss.plane)).collect();
    let secs: Vec<_> = sections.iter().map(|s| (s.ss.plane, s.segs.to_vec())).collect();
    let met = super::along_rails(doc, st, rails, component, start, &planes, |rails| {
        kernel::loft_rails_meet(&secs, &rails)?;
        Ok(rails)
    });
    met.or_else(|_| super::rail_polylines(doc, st, rails, component, start, &[]))
}

/// The bodies of a loft whose sections have several separate profiles each (#5766), one for each
/// profile of the first section, in its order: it goes on to one profile of every section after
/// it, the ones that lie alike in their groups ([`cad_geom::pair_by_place`]). `regions` are the
/// profiles of each of `sketches`, `base` how far apart the loft takes the sections to be, and
/// `keep_starts` whether circles keep the points they were drawn from.
///
/// # Errors
/// Sections with different numbers of profiles, and whatever one of the lofts is refused for.
pub(super) fn several_profiles(
    sketches: &[SolvedSketch],
    regions: Vec<Vec<Region2>>,
    base: &kernel::LoftShape,
    keep_starts: bool,
) -> Result<Vec<Traced>> {
    let counts: Vec<usize> = regions.iter().map(Vec::len).collect();
    if counts.windows(2).any(|w| w.first() != w.last()) {
        let counts = counts.iter().map(usize::to_string).collect::<Vec<_>>().join(", ");
        return Err(DocError::Invalid(format!(
            "the loft's sections have {counts} separate profiles: pick the same number in every section, so that each goes on to one of the next"
        )));
    }
    // Section after section, its profiles in the order of the ones of the first they go with.
    let mut ordered: Vec<Vec<(Plane, Region2)>> = Vec::with_capacity(regions.len());
    let middles = |section: &[(Plane, Region2)]| section.iter().map(|(plane, r)| plane.to_world(r.outer.centroid())).collect::<Vec<_>>();
    for (ss, regions) in sketches.iter().zip(regions) {
        let section: Vec<(Plane, Region2)> = regions.into_iter().map(|r| (ss.plane, r)).collect();
        let Some(before) = ordered.last() else {
            ordered.push(section);
            continue;
        };
        let pairs = cad_geom::pair_by_place::pair_by_place(&middles(before), &middles(&section)).ok_or_else(|| {
            DocError::Invalid(format!(
                "a loft takes at most {} separate profiles at once: loft them in smaller groups",
                cad_geom::pair_by_place::MAX_PAIRED
            ))
        })?;
        ordered.push(pairs.into_iter().filter_map(|i| section.get(i).cloned()).collect());
    }
    let count = ordered.first().map_or(0, Vec::len);
    (0..count)
        .map(|k| {
            let secs: Vec<(Plane, Region2)> = ordered.iter().filter_map(|section| section.get(k).cloned()).collect();
            let with: Vec<_> = secs.iter().zip(sketches).collect();
            let joins: Vec<bool> = with
                .iter()
                .flat_map(|((_, r), ss)| std::iter::once(&r.outer).chain(&r.holes).flat_map(|lp| super::surface::section_joins(ss, &lp.segs)))
                .collect();
            let shaped: Vec<ShapeSection> = with.iter().map(|((_, r), ss)| ShapeSection { ss, segs: r.outer.segs.as_slice() }).collect();
            // As for one profile: with Keep circle start points a loft between whole circles pairs
            // them start to start.
            let keep = keep_starts && secs.iter().all(|(_, r)| r.holes.is_empty());
            let kept = keep.then(|| circle_start_connector(&shaped)).flatten();
            let connectors = kernel_shape(kept.as_slice(), &[None, None], &shaped)?.connectors;
            let shape = kernel::LoftShape { connectors, align_circle_seams: !keep, ..base.clone() };
            let said = if kept.is_some() { "; or switch off Keep circle start points" } else { "" };
            let body = kernel::loft_regions_shaped(&secs, &joins, &shape).map_err(|e| kernel::failure::and_said(e, said))?;
            let roles = crate::lineage::SectionRoles {
                sections: with
                    .iter()
                    .map(|((_, r), ss)| (crate::lineage::SectionCurves::Sketch(ss), std::iter::once(&r.outer).chain(&r.holes).collect()))
                    .collect(),
            };
            Ok(roles.tool(body))
        })
        .collect()
}

/// What the app draws to edit the shape of a loft described by `kind` (a [`FeatureKind::Loft`] or
/// [`FeatureKind::SurfaceLoft`], as a feature stores it or as its command would make it) in
/// `component`, read against the model `st`: every section's outline, every connector the loft
/// shows (stored ones and the vertex pairs it finds by itself) with its point on every section,
/// and the arrows at the first and the last section. Exact: from the sections' own segments and
/// the kernel's matching, no mesh.
///
/// # Errors
/// A loft to a point or along a centerline, a surface loft through a body's edges, through closed
/// 3D sketch sections, or through 3D sketch curves beside planar ones or with rails or ends above
/// g0 (not supported yet), a section that is not one profile or chain, and whatever the loft
/// itself refuses of its connectors.
/// `at`, when given, asks for a new connector through that point ([`LoftHandles::proposed`]).
pub fn loft_handles(doc: &Document, st: &ModelState, kind: &FeatureKind, component: u64, at: Option<&LoftHandleAt>) -> Result<LoftHandles> {
    match kind {
        FeatureKind::Loft { sections, rails, centerline, connectors, leave, continuity, measured_spacing, .. } => {
            if sections.iter().any(|s| s.point.is_some()) {
                return Err(DocError::Invalid("a loft to a point has no connectors or end arrows".into()));
            }
            if centerline.is_some() {
                return Err(DocError::Invalid("not supported yet: connectors and end arrows on a loft along a centerline".into()));
            }
            if sections.iter().any(|s| !s.loop_3d.is_empty()) {
                return Err(DocError::Invalid("not supported yet: connectors and end arrows on a loft through a 3D sketch loop".into()));
            }
            let mut found = Vec::with_capacity(sections.len());
            let mut holes = false;
            for sec in sections {
                let ss = super::require_sketch(doc, st, sec.sketch.0, "sketch")?;
                let ss = super::sketch_in_feature_frame(doc, ss, component)?;
                let r = super::loft_section_region(&ss, &sec.profiles)?;
                holes |= !r.holes.is_empty();
                found.push((ss, r.outer.segs));
            }
            let sections: Vec<ShapeSection> = found.iter().map(|(ss, segs)| ShapeSection { ss, segs: segs.as_slice() }).collect();
            let joins: Vec<Vec<bool>> = sections.iter().map(|s| super::surface::section_joins(s.ss, s.segs)).collect();
            let rails = rails_as_built(doc, st, rails, component, &sections)?;
            // The frames of the loft as it is built: through the outlines, without rails (a loft
            // with holes or rails takes no end angle, and has none).
            let plain = rails.is_empty() && !holes;
            let flat: Vec<bool> = joins.iter().flatten().copied().collect();
            let homogeneous_spacing = !*measured_spacing;
            let frames: EndFrames = Box::new(move |shape: &kernel::LoftShape, secs: &[(Plane, Vec<Seg2>)]| {
                if !plain {
                    return None;
                }
                let outlines: Vec<(Plane, Loop2)> = secs.iter().map(|(p, segs)| (*p, Loop2 { segs: segs.clone() })).collect();
                let shape = kernel::LoftShape { homogeneous_spacing, ..shape.clone() };
                kernel::loft_end_frames(&outlines, &flat, &shape).ok()
            });
            let refused = if !rails.is_empty() {
                LeaveRefused::both(RAILS_TAKE_NO_LEAVE)
            } else if continuity.iter().any(|c| *c != kernel::Continuity::G0) {
                // An end's continuity (#20545) is measured against its section's extrusion, not
                // against the loft without it: its direction is set, and its strength is not.
                LeaveRefused::beside_continuity(*continuity)
            } else if holes {
                let angle = Some("a loft through sections with holes takes no end angle yet".to_string());
                [(); 2].map(|()| LeaveRefused { angle: angle.clone(), ..LeaveRefused::default() })
            } else {
                <[LeaveRefused; 2]>::default()
            };
            handles_of(&sections, &joins, &rails, connectors, leave, frames, &refused, false, false, at)
        }
        FeatureKind::SurfaceLoft {
            sections,
            rails,
            rail_fit,
            centerline,
            connectors,
            leave,
            continuity,
            measured_spacing,
            omit_construction,
            steady_halves,
            ..
        } => {
            if centerline.is_some() {
                return Err(DocError::Invalid("not supported yet: connectors and end arrows on a surface loft along a centerline".into()));
            }
            // Open sections all drawn in 3D sketches, as the loft takes connectors on them
            // (#34055): both ends g0, no rails. Closed ones are refused below, as they take none.
            if !sections.is_empty()
                && sections.iter().all(|s| super::surface::section_in_space(st, s) && s.profiles.is_none())
                && rails.is_empty()
                && *continuity == [kernel::Continuity::G0, kernel::Continuity::G0]
            {
                let mut shown = Vec::with_capacity(sections.len());
                for sec in sections {
                    let (path, curves) = super::surface::space_section_path(doc, st, component, sec)?;
                    shown.push(SpaceShown { path, curves });
                }
                if !shown.iter().any(|s| kernel::space_loft_section_closed(&kernel::SpaceLoftSection::Space(s.path.clone()))) {
                    return space_handles(&shown, connectors, leave, *steady_halves, at);
                }
            }
            let mut found = Vec::with_capacity(sections.len());
            for (i, sec) in sections.iter().enumerate() {
                if sec.body.is_some() || super::surface::section_in_space(st, sec) {
                    return Err(DocError::Invalid(
                        "not supported yet: connectors and end arrows on a surface loft through 3D sketch curves or a body's edges".into(),
                    ));
                }
                let raw = super::surface::loft_section_sketch(doc, st, sec)?;
                let section = super::surface::planar_loft_section_in(doc, raw, component, sec, *omit_construction);
                found.push(section.map_err(|e| super::surface::in_loft_section(e, i, raw))?);
            }
            let sections: Vec<ShapeSection> = found.iter().map(|(ss, segs)| ShapeSection { ss, segs: segs.as_slice() }).collect();
            let joins: Vec<Vec<bool>> = sections.iter().map(|s| super::surface::section_joins(s.ss, s.segs)).collect();
            let rails = rails_as_built(doc, st, rails, component, &sections)?;
            // The frames of the sheet as it is built, through the same sections and rails.
            let fit = super::kernel_rail_fit(*rail_fit);
            let (frame_joins, frame_rails) = (joins.clone(), rails.clone());
            let homogeneous_spacing = !*measured_spacing;
            let frames: EndFrames = Box::new(move |shape: &kernel::LoftShape, secs: &[(Plane, Vec<Seg2>)]| {
                let shape = kernel::LoftShape { homogeneous_spacing, ..shape.clone() };
                kernel::loft_sheet_end_frames(secs, &frame_joins, &frame_rails, fit, &shape).ok()
            });
            let refused = if !rails.is_empty() {
                LeaveRefused::both(RAILS_TAKE_NO_LEAVE)
            } else if continuity.iter().any(|c| *c != kernel::Continuity::G0) {
                LeaveRefused::both("an end angle or strength needs both ends of the surface loft at g0")
            } else {
                <[LeaveRefused; 2]>::default()
            };
            let ring = *continuity == [kernel::Continuity::G0; 2];
            handles_of(&sections, &joins, &rails, connectors, leave, frames, &refused, ring, *steady_halves, at)
        }
        _ => Err(DocError::Invalid("only a loft or a surface loft has connectors".into())),
    }
}

/// Why an end of a surface loft through 3D sketch curves takes no angle or strength.
const SPACE_TAKES_NO_LEAVE: &str = "not supported yet: end angles and strengths on a surface loft through 3D sketch curves";

/// A section drawn in a 3D sketch, for its handles: its path, and for each piece of the path the
/// curve it is and whether the path runs against the curve's drawn direction.
struct SpaceShown {
    path: kernel::PointPath,
    curves: Vec<(String, bool)>,
}

impl SpaceShown {
    /// The fraction of its curve's own parameter at the fraction `t` of piece `piece`, and the
    /// other way round.
    fn turned(&self, piece: usize, t: f64) -> Option<LoftHandleLabel> {
        let (id, reversed) = self.curves.get(piece)?;
        Some(LoftHandleLabel { curve: id.clone(), fraction: if *reversed { 1.0 - t } else { t } })
    }

    /// The point `p` of the section for the app: on its curve; where two curves meet, as the
    /// start of the one that follows, with the end of the one before as `before`.
    fn label(&self, p: kernel::SpaceLoftPoint) -> LoftHandlePoint {
        let next = p.piece.checked_add(1).filter(|k| *k < self.curves.len() && p.fraction >= 1.0 - JOINT);
        let previous = p.piece.checked_sub(1).filter(|_| p.fraction <= JOINT);
        let (on, before) = match (next, previous) {
            (Some(k), _) => (self.turned(k, 0.0), self.turned(p.piece, 1.0)),
            (None, Some(k)) => (self.turned(p.piece, 0.0), self.turned(k, 1.0)),
            (None, None) => (self.turned(p.piece, p.fraction), None),
        };
        let fraction = on.as_ref().map_or(0.0, |l| l.fraction);
        LoftHandlePoint { at: <[f64; 3]>::from(p.at), curve: on.map(|l| l.curve), fraction, before }
    }

    /// The point at the fraction `t` of piece `piece`, along the path.
    fn point(&self, piece: usize, t: f64) -> Option<kernel::SpaceLoftPoint> {
        let one = kernel::PointPath { pieces: vec![self.path.pieces.get(piece)?.clone()] };
        let at = kernel::space_loft_curve_point(&one, t).ok().flatten()?;
        Some(kernel::SpaceLoftPoint { at, piece, fraction: t })
    }
}

/// How near an end of a curve, as a fraction of it, a point is that end.
const JOINT: f64 = 1e-9;

/// The handles of a surface loft through `sections` all open and drawn in 3D sketches (#34055),
/// with its stored `connectors` and `leave`: each section's outline, every connector the loft
/// shows (the stored ones that resolve, and the vertex pairs its 3D section match finds by
/// itself, [`kernel::loft_space_shown`]) and its ends, which take no angle or strength there yet.
/// `at` asks for a new connector through a point, as the match pairs it
/// ([`kernel::loft_space_paired`]). Every point comes with its place on its section, so none is searched for on
/// the section's curves. `steady` as [`kernel::LoftShape::steady_halves`].
fn space_handles(
    sections: &[SpaceShown],
    connectors: &[LoftConnector],
    leave: &[Option<LoftEndLeave>; 2],
    steady: bool,
    at: Option<&LoftHandleAt>,
) -> Result<LoftHandles> {
    let secs: Vec<kernel::SpaceLoftSection> = sections.iter().map(|s| kernel::SpaceLoftSection::Space(s.path.clone())).collect();
    let joins: Vec<Vec<bool>> = vec![Vec::new(); secs.len()];
    let mut outline_points: Vec<Vec<Vec3>> = Vec::with_capacity(sections.len());
    let mut outlines: Vec<LoftHandleSection> = Vec::with_capacity(sections.len());
    for s in sections {
        let points = kernel::point_path_outline(&s.path)?;
        let pts: Vec<Vec3> = points.iter().map(|p| p.at).collect();
        let (lengths, closed) = kernel::loft_outline_lengths(&pts);
        outlines.push(LoftHandleSection { outline: points.into_iter().map(|p| s.label(p)).collect(), lengths, closed });
        outline_points.push(pts);
    }
    // The stored connectors that resolve, and why each other one does not.
    let (mut kept, mut places, mut problems) = (Vec::new(), Vec::new(), Vec::new());
    for (c, stored) in connectors.iter().enumerate() {
        match space_connector(c, stored, sections) {
            Ok(points) => {
                kept.push(points);
                places.push(c);
            }
            Err(e) => problems.push(e.to_string()),
        }
    }
    // A loft that does not match its sections with these connectors still shows them, as stored.
    // One without any builds all the same (blended where the exact loft cannot), so it only
    // shows no pairs.
    let shown = kernel::loft_space_shown(&secs, &joins, &kept, steady).unwrap_or_else(|e| {
        if !kept.is_empty() {
            problems.push(e.to_string());
        }
        kept.iter().cloned().enumerate().map(|(i, points)| (Some(i), points)).collect()
    });
    let connector = |stored: Option<usize>, points: Vec<kernel::SpaceLoftPoint>| LoftHandleConnector {
        stored,
        places: points
            .iter()
            .zip(outlines.iter().zip(&outline_points))
            .map(|(p, (s, pts))| kernel::loft_outline_place(pts, &s.lengths, p.at))
            .collect(),
        points: points.iter().zip(sections).map(|(p, s)| s.label(*p)).collect(),
    };
    let connectors = shown.into_iter().map(|(stored, points)| connector(stored.and_then(|i| places.get(i).copied()), points)).collect();
    let proposed = at.and_then(|at| match space_proposed(sections, &secs, &joins, &kept, steady, at) {
        Ok(points) => Some(connector(None, points)),
        Err(why) => {
            problems.push(format!("a new connector: {why}"));
            None
        }
    });
    // Each end's foot: the middle of the section's first curve, along the outline's direction.
    let foot = |k: usize| sections.get(k).and_then(|s| Some(s.label(s.point(0, 0.5)?)));
    let last = outlines.len().saturating_sub(1);
    let feet = [foot(0), foot(last)];
    let mut ends = Vec::new();
    for (e, k) in [(0usize, 0usize), (1, last)] {
        let Some(foot) = feet.get(e).cloned().flatten() else { continue };
        let stored = leave.get(e).copied().flatten().unwrap_or(LoftEndLeave { angle: 0.0, strength: 1.0 });
        let (Some(s), Some(pts)) = (outlines.get(k), outline_points.get(k)) else { continue };
        let arrows = kernel::loft_end_arrows(&kernel::LoftArrowsGiven {
            foot: Vec3::from(foot.at),
            other: feet.get(1 - e.min(1)).cloned().flatten().map(|f| Vec3::from(f.at)),
            leaving: None,
            normal: None,
            tangent: None,
            outward: None,
            outline: pts,
            lengths: &s.lengths,
        });
        ends.push(LoftHandleEnd {
            foot,
            leaving: None,
            speed: None,
            tangent: None,
            normal: None,
            outward: None,
            angle: stored.angle,
            strength: stored.strength,
            angle_refused: Some(SPACE_TAKES_NO_LEAVE.to_string()),
            strength_refused: Some(SPACE_TAKES_NO_LEAVE.to_string()),
            direction: arrows.map(|(d, _)| <[f64; 3]>::from(d)),
            side: arrows.and_then(|(_, s)| s).map(<[f64; 3]>::from),
        });
    }
    Ok(LoftHandles { sections: outlines, connectors, ends, proposed, problems })
}

/// A new connector through `at` on `sections` drawn in 3D sketches (`secs` as the kernel takes
/// them): its point on every section, as the loft with the stored `connectors` pairs that point,
/// or why it cannot be placed.
fn space_proposed(
    sections: &[SpaceShown],
    secs: &[kernel::SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<kernel::SpaceLoftPoint>],
    steady: bool,
    at: &LoftHandleAt,
) -> std::result::Result<Vec<kernel::SpaceLoftPoint>, String> {
    let k = at.section;
    let sec = sections.get(k).ok_or_else(|| format!("the loft has no section {}", k + 1))?;
    let missing = || format!("curve `{}` at {} is not on section {}", at.curve, at.fraction, k + 1);
    let within = at.fraction.is_finite() && (0.0..=1.0).contains(&at.fraction);
    let piece = sec.curves.iter().position(|(id, _)| within && *id == at.curve).ok_or_else(missing)?;
    let along = sec.turned(piece, at.fraction).ok_or_else(missing)?.fraction;
    kernel::loft_space_paired(secs, joins, connectors, (k, piece, along), steady)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("the loft's pairing cannot be read at that point of section {}", k + 1))
}

/// Stored connector `c`'s points on `sections` drawn in 3D sketches: the point of each named curve
/// at the stored fraction of its parameter.
fn space_connector(c: usize, connector: &LoftConnector, sections: &[SpaceShown]) -> Result<Vec<kernel::SpaceLoftPoint>> {
    if connector.points.len() != sections.len() {
        return Err(DocError::Invalid(format!(
            "loft connector {} has {} points: it needs one on each of the {} sections, in order",
            c + 1,
            connector.points.len(),
            sections.len()
        )));
    }
    connector
        .points
        .iter()
        .zip(sections)
        .enumerate()
        .map(|(s, (point, sec))| {
            if !(point.at.is_finite() && (0.0..=1.0).contains(&point.at)) {
                return Err(DocError::Invalid(format!("loft connector {}'s point on section {} must be at a fraction from 0 to 1", c + 1, s + 1)));
            }
            let id = &point.curve;
            let lost = || DocError::LoftConnectorLost { connector: c, section: s, what: format!("curve `{id}`") };
            let piece = sec.curves.iter().position(|(k, _)| k == id).ok_or_else(lost)?;
            let along = sec.turned(piece, point.at).ok_or_else(lost)?.fraction;
            sec.point(piece, along).ok_or_else(lost)
        })
        .collect()
}
