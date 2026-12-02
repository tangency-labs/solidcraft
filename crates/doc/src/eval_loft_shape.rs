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
use solidcore_record::{Loop2, Plane, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use solidcraft_kernel as kernel;

use super::{ModelState, SolvedSketch};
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
fn curve_pieces(ss: &SolvedSketch, ci: usize) -> Vec<Seg2> {
    ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci))
}

/// Geometry in the app (#16528 review): evaluates a curve; to move into solidcore-ops (`profile_curve_point`).
///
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

/// Geometry in the app (#16528 review): projects onto a curve; to move into solidcore-ops
/// (`profile_curve_fraction`).
///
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

/// Geometry in the app (#16528 review): projects onto the section's segments; to move into solidcore-ops
/// (`loft_section_point`).
///
/// Connector `c`'s point `point` on section `s`, `sec`, as the kernel takes it: the segment the
/// curve's point lies on, and the fraction of that segment's own parameter there.
fn resolved(c: usize, s: usize, point: &LoftConnectorPoint, sec: &ShapeSection) -> Result<kernel::LoftPoint> {
    let id = &point.curve;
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
    /// Why this end takes no angle (rails, sections with holes, a section not in a plane, a
    /// surface loft end above g0); `None` where it takes one.
    pub angle_refused: Option<String>,
    /// Why this end takes no strength (rails, a surface loft end above g0); `None` where it takes
    /// one.
    pub strength_refused: Option<String>,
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
    /// section, keeping order with the connectors shown; `None` when none was asked for or it
    /// cannot be placed (`problems` says why).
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
                let (f, _) = curve_fraction(pieces, seg.point_at(0.5))?;
                Some(((f * pieces.len() as f64).floor() as usize).min(pieces.len().saturating_sub(1)))
            })
            .collect();
        let closed = sec.segs.first().zip(sec.segs.last()).is_some_and(|(a, b)| a.start().dist(b.end()) <= 1e-6);
        Lookup { sec, closed, seg_curves, seg_pieces, pieces }
    }

    /// Geometry in the app (#16528 review): projects onto a curve's piece; to move into solidcore-ops
    /// (`profile_curve_fraction`).
    ///
    /// The fraction of curve `id`'s parameter at `p`, a point of segment `seg` (whose piece of the
    /// curve is known).
    fn fraction_on(&self, id: &str, seg: usize, p: Vec2) -> Option<f64> {
        let pieces = self.pieces.get(id)?;
        let k = self.seg_pieces.get(seg).copied().flatten()?;
        let t = pieces.get(k)?.closest_param(p).clamp(0.0, 1.0);
        Some((k as f64 + t) / pieces.len() as f64)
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
        LoftHandleSection { outline }
    }

    /// Geometry in the app (#16528 review): projects onto the section's segments; to move into solidcore-ops
    /// (`loft_section_point`).
    ///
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
        })
    }
}

/// Why a loft's ends take no angle or no strength, at both ends alike.
#[derive(Clone, Debug, Default)]
struct LeaveRefused {
    angle: Option<String>,
    strength: Option<String>,
}

impl LeaveRefused {
    /// Both refused, for `why`.
    fn both(why: &str) -> Self {
        LeaveRefused { angle: Some(why.to_string()), strength: Some(why.to_string()) }
    }
}

/// The sentence a loft along rails is refused an end angle or strength with.
const RAILS_TAKE_NO_LEAVE: &str = "a loft that follows guide rails takes no end angle or strength: remove the rails to set them";

/// Parameter shares from the shown pairs (#16528 review): the skin's own pairing through the
/// matched sections is to come from solidcore-ops (`loft_paired_points`); until then this carries
/// the share of the point between its neighbouring shown connectors, along each section's
/// segments as given (segment index plus fraction), to the same share between the same
/// connectors on every other section. Closed sections with three or more connectors shown only.
///
/// A new connector through `at` (on `sections`, its point resolved there), keeping order with the
/// connectors `shown`: its point on every section as the kernel takes it, or why it cannot be
/// placed.
fn proposed(shown: &[kernel::LoftShown], sections: &[ShapeSection], lookups: &[Lookup], at: &LoftHandleAt) -> std::result::Result<Vec<kernel::LoftPoint>, String> {
    let k = at.section;
    let sec = sections.get(k).ok_or_else(|| format!("the loft has no section {}", k + 1))?;
    let point = LoftConnectorPoint { curve: at.curve.clone(), at: at.fraction };
    let q = resolved(0, k, &point, sec).map_err(|e| e.to_string())?;
    if !lookups.iter().all(|l| l.closed) {
        return Err("not supported yet: a new connector on open sections".into());
    }
    // Each section's place of a point along its segments: segment index plus fraction.
    let place = |p: &kernel::LoftPoint| p.piece as f64 + p.fraction;
    let length = |j: usize| sections.get(j).map_or(0.0, |s| s.segs.len() as f64);
    let forward = |a: f64, b: f64, n: f64| (b - a).rem_euclid(n);
    // The connectors shown, distinct on section k, in their order round it.
    let mut order: Vec<&kernel::LoftShown> = shown.iter().filter(|c| c.points.len() == sections.len()).collect();
    order.sort_by(|a, b| a.points.get(k).map(place).unwrap_or(0.0).total_cmp(&b.points.get(k).map(place).unwrap_or(0.0)));
    order.dedup_by(|a, b| (a.points.get(k).map(place).unwrap_or(0.0) - b.points.get(k).map(place).unwrap_or(0.0)).abs() <= 1e-12);
    if order.len() < 3 {
        return Err("not supported yet: a new connector where fewer than three connectors are shown".into());
    }
    let at_k = |c: &kernel::LoftShown| c.points.get(k).map(place).unwrap_or(0.0);
    let nk = length(k);
    let qk = place(&q);
    // The strip the point is in: from connector i to the next round section k.
    let i = (0..order.len())
        .find(|&i| {
            let (a, b) = (order.get(i).copied().map(at_k), order.get((i + 1) % order.len()).copied().map(at_k));
            matches!((a, b), (Some(a), Some(b)) if forward(a, qk, nk) < forward(a, b, nk) || forward(a, b, nk) == 0.0)
        })
        .unwrap_or(0);
    let (Some(a), Some(b)) = (order.get(i).copied(), order.get((i + 1) % order.len()).copied()) else { return Err("the connectors shown".into()) };
    let span = forward(at_k(a), at_k(b), nk);
    let share = if span > 0.0 { forward(at_k(a), qk, nk) / span } else { 0.0 };
    (0..sections.len())
        .map(|j| {
            if j == k {
                return Ok(q);
            }
            let nj = length(j);
            let at_j = |c: &kernel::LoftShown| c.points.get(j).map(place).unwrap_or(0.0);
            // Which way round section j the connectors come, in section k's order.
            let round = |next: &dyn Fn(f64, f64) -> f64| -> f64 {
                (0..order.len()).filter_map(|m| Some(next(at_j(order.get(m).copied()?), at_j(order.get((m + 1) % order.len()).copied()?)))).sum()
            };
            let ahead = round(&|x, y| forward(x, y, nj));
            let back = round(&|x, y| forward(y, x, nj));
            let target = if (ahead - nj).abs() <= 1e-9 * nj.max(1.0) {
                at_j(a) + share * forward(at_j(a), at_j(b), nj)
            } else if (back - nj).abs() <= 1e-9 * nj.max(1.0) {
                at_j(a) - share * forward(at_j(b), at_j(a), nj)
            } else {
                return Err(format!("the connectors come round section {} in another order", j + 1));
            };
            let target = target.rem_euclid(nj);
            let piece = (target.floor() as usize).min(sections.get(j).map_or(0, |s| s.segs.len().saturating_sub(1)));
            Ok(kernel::LoftPoint { piece, fraction: (target - piece as f64).clamp(0.0, 1.0) })
        })
        .collect()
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
    refused: &LeaveRefused,
    at: Option<&LoftHandleAt>,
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
    let ends = [lookups.first().and_then(|l| l.end(first, leave[0], refused)), lookups.last().and_then(|l| l.end(last, leave[1], refused))]
        .into_iter()
        .flatten()
        .collect();
    let proposed = at.and_then(|at| match proposed(&shown, sections, &lookups, at) {
        Ok(points) => Some(LoftHandleConnector { stored: None, points: points.iter().zip(&lookups).map(|(p, l)| l.at(p.piece, p.fraction)).collect() }),
        Err(why) => {
            problems.push(format!("a new connector: {why}"));
            None
        }
    });
    Ok(LoftHandles { sections: lookups.iter().map(Lookup::outline).collect(), connectors, ends, proposed, problems })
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
/// `at`, when given, asks for a new connector through that point ([`LoftHandles::proposed`]).
pub fn loft_handles(doc: &Document, st: &ModelState, kind: &FeatureKind, component: u64, at: Option<&LoftHandleAt>) -> Result<LoftHandles> {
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
            let refused = if !rails.is_empty() {
                LeaveRefused::both(RAILS_TAKE_NO_LEAVE)
            } else if holes {
                LeaveRefused { angle: Some("a loft through sections with holes takes no end angle yet".into()), strength: None }
            } else {
                LeaveRefused::default()
            };
            handles_of(&sections, &joins, &rails, connectors, leave, frames, &refused, at)
        }
        FeatureKind::SurfaceLoft { sections, rails, rail_fit, connectors, leave, continuity, .. } => {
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
            let refused = if !rails.is_empty() {
                LeaveRefused::both(RAILS_TAKE_NO_LEAVE)
            } else if continuity.iter().any(|c| *c != kernel::Continuity::G0) {
                LeaveRefused::both("an end angle or strength needs both ends of the surface loft at g0")
            } else {
                LeaveRefused::default()
            };
            handles_of(&sections, &joins, &rails, connectors, leave, frames, &refused, at)
        }
        _ => Err(DocError::Invalid("only a loft or a surface loft has connectors".into())),
    }
}
