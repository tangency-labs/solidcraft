//! Edge welds over round ends (W311): plates lying one on the other whose flush ends turn, the
//! rounded corners of a plate, a disc's rim, a hole through both. The joint is an arc of one plate's
//! edge on the other ([`round_joints`]), its open side along the arc's radius (round a bend, ED22, it
//! lies along the arc's axis: that one is [`super::edge_weld_laid`]'s). The cap is the straight run's
//! section turned about the arc's axis, so it meets the straight runs beside it end to end
//! ([`super::edge_welds_joined`]).
//!
//! shortcut: arcs of circles only, on the arrow side; upgrade when an elliptic or a free end is welded.

use std::f64::consts::{FRAC_PI_2, PI};

use solidcraft_kernel::{Body, BoolOp, FaceSurface, RunArc, affine, edge_circle, face_surface, profiles};

use super::{
    EDGE_MELT, Edge, EdgeAsked, EdgeEnd, EdgeFace, EdgeNotice, EdgePlate, EdgeRefusal, EdgeRun, EndSite, MEET, Part, Result, Section, Shape, apart,
    bad, cap_shape, depth_in_plates, fills, foot, outline, proposed_height, stack_at, stands, way_out,
};
use crate::weld::WeldSettings;
use crate::weld_joints::{FoundJoint, JointKind, PartFace};
use crate::weld_seam::{add, scale, sub};
use crate::weld_tolerance::{Deviation, Joint, Level, Sizes};

fn dot(u: [f64; 3], v: [f64; 3]) -> f64 {
    affine::distance_along([0.0; 3], u, v)
}

/// The arc of a joint along round ends: its open side `air` square to the arc's axis (round a bend
/// it lies along the axis, so halfway tells them apart).
pub(super) fn round_arc(arc: Option<RunArc>, air: [f64; 3]) -> Option<RunArc> {
    arc.filter(|arc| dot(air, arc.axis).abs() < 0.5)
}

/// Whether a run along `arc` from `path`'s one end to the other comes round to where it started.
pub(super) fn whole_turn(arc: Option<RunArc>, path: [[f64; 3]; 2]) -> bool {
    arc.is_some_and(|arc| arc.sweep > PI) && apart(path[0], path[1]) <= MEET
}

/// The flush joints of two parts lying one on the other along a round end: each arc or circle of
/// part 0 between a flat face and a round end, where part 1 lies within `reach` of that flat face
/// and has a round end of its own about the same way, its skin within `reach` of the arc.
///
/// # Errors
/// The errors of the kernel calls that read the parts.
pub(crate) fn round_joints(parts: [&Body; 2], reach: f64) -> Result<Vec<FoundJoint>> {
    // unit directions with a dot product past this run the same way
    const SAME: f64 = 0.9999;
    let [a, b] = parts;
    let mut found = Vec::new();
    for edge in 0..a.edge_count() {
        let (Some(circle), Some([f, g])) = (edge_circle(a, edge), a.topology().edge_face_pair(edge)) else { continue };
        let centre = [circle.center.x, circle.center.y, circle.center.z];
        let axis = [circle.axis.x, circle.axis.y, circle.axis.z];
        let [start, end]: [[f64; 3]; 2] = [circle.start, circle.end].map(Into::into);
        // the flat face it bounds lies in the circle's own plane, and the round one is about its axis
        for (flat, round) in [(f as usize, g as usize), (g as usize, f as usize)] {
            let Some(n) = a.face_plane_normal(flat)?.map(|n| n.value) else { continue };
            if !matches!(face_surface(a, round), Some(FaceSurface::Cylinder { .. })) {
                continue;
            }
            let q = affine::apply_point(&affine::rotation(centre, axis, circle.angle / 2.0)?, start);
            let radial = scale(sub(q, centre), 1.0 / circle.radius);
            let Some(skin) = a.face_normal_at(round, q.into())? else { continue };
            // out of a hole's wall is towards the centre
            let sign = dot(skin.into(), radial).signum();
            let out = scale(radial, sign);
            // the other part, straight off the flat face from just inside the end (deeper where its own
            // end lies lower)
            let mut under = None;
            for deep in [MEET, reach.min(circle.radius)] {
                let from = sub(sub(q, scale(out, deep)), scale(n, MEET));
                if let Some(hit) = b.face_hits_by_ray(from, n)?.into_iter().next()
                    && hit.distance <= reach + MEET
                    && looks(b, hit.face, hit.point, n)? < 0.0
                {
                    under = Some(hit.distance - MEET);
                    break;
                }
            }
            let Some(gap) = under else { continue };
            // its end there: the first skin met from outside, just past the face it lies with
            let high = reach.min(circle.radius);
            let from = add(add(q, scale(n, gap + MEET)), scale(out, high));
            let Some(hit) = b.face_hits_by_ray(from, scale(out, -1.0))?.into_iter().next() else { continue };
            let alike = match face_surface(b, hit.face) {
                Some(FaceSurface::Cylinder { axis, .. }) => dot(n, [axis.x, axis.y, axis.z]).abs() > SAME,
                _ => false,
            };
            if !alike || hit.distance > high + reach || looks(b, hit.face, hit.point, out)? <= 0.0 {
                continue;
            }
            found.push(FoundJoint {
                kind: JointKind::Flush,
                faces: [PartFace { part: 0, face: round }, PartFace { part: 1, face: hit.face }],
                edge: (0, edge),
                path: [start, end],
                arc: Some(RunArc { centre, axis, radius: circle.radius, sweep: circle.angle }),
                gap: [gap; 2],
                air: scale(sub(start, centre), sign / circle.radius),
            });
            break;
        }
    }
    Ok(found)
}

/// How far face `face` of `body` looks along unit `way` at `p` (1 straight along it, -1 against it).
fn looks(body: &Body, face: usize, p: [f64; 3], way: [f64; 3]) -> Result<f64> {
    Ok(body.face_normal_at(face, p.into())?.map_or(0.0, |n| dot(n.into(), way)))
}

/// Two plates at a joint along their round ends, read at places round its arc.
struct Round<'a> {
    plates: [EdgePlate<'a>; 2],
    start: [f64; 3],
    arc: RunArc,
    /// Out of the ends is towards the centre: a hole through both, an inside corner.
    hole: bool,
    /// Across the plates, the path's left about the way out: the arc's axis, or back along it.
    s: [f64; 3],
    /// Farther than either plate reaches.
    far: f64,
    tol: f64,
}

impl<'a> Round<'a> {
    fn of(parts: [&'a Body; 2], joint: &FoundJoint, arc: RunArc) -> Result<Self> {
        let [a, b] = joint.faces;
        let (Some(&pa), Some(&pb)) = (parts.get(a.part), parts.get(b.part)) else {
            return bad("a found joint names a part other than the two given");
        };
        let mut far = 1.0;
        for part in [pa, pb] {
            let span = part.exact_bounds()?;
            far += apart(span.min.into(), span.max.into());
        }
        let start = joint.path[0];
        let hole = dot(sub(start, arc.centre), joint.air) < 0.0;
        let s = if hole { scale(arc.axis, -1.0) } else { arc.axis };
        let plates = [EdgePlate { body: pa, end: a.face }, EdgePlate { body: pb, end: b.face }];
        Ok(Self { plates, start, arc, hole, s, far, tol: profiles::zone_tolerance()? })
    }

    /// The point `turn` round the arc and the way out of the ends there.
    fn at(&self, turn: f64) -> Result<([f64; 3], [f64; 3])> {
        let at = affine::apply_point(&affine::rotation(self.arc.centre, self.arc.axis, turn)?, self.start);
        let sign = if self.hole { -1.0 } else { 1.0 };
        Ok((at, scale(sub(at, self.arc.centre), sign / self.arc.radius)))
    }

    /// Where each plate lies across at `turn`, `depth` below the arc.
    fn spans(&self, turn: f64, depth: f64) -> Result<[(f64, f64); 2]> {
        let (at, out) = self.at(turn)?;
        match stack_at(&self.plates, at, self.s, out, self.far, self.tol, depth)?[..] {
            [a, b] => Ok([a, b]),
            _ => Err(EdgeRefusal::OnePlate),
        }
    }

    /// How far out from the arc plate `i`'s skins lie at `turn`, `off` across: its end, then the ones
    /// behind it. (From a hole's middle: from farther off its other side is met first.)
    fn skins(&self, i: usize, turn: f64, off: f64) -> Result<Vec<f64>> {
        let (at, out) = self.at(turn)?;
        let high = if self.hole { self.arc.radius } else { self.far };
        let from = add(add(at, scale(self.s, off)), scale(out, high));
        Ok(self.plates[i].body.face_hits_by_ray(from, scale(out, -1.0))?.iter().map(|h| high - h.distance).collect())
    }

    /// The highest and the lowest of the plates' ends at `turn`, each read at both sides of its width.
    fn levels(&self, turn: f64, spans: &[(f64, f64); 2]) -> Result<[f64; 2]> {
        let mut span = [f64::NEG_INFINITY, f64::INFINITY];
        for (i, &(lo, hi)) in spans.iter().enumerate() {
            let inset = ((hi - lo) / 100.0).min(0.01);
            for off in [lo + inset, hi - inset] {
                let Some(&level) = self.skins(i, turn, off)?.first() else { return Err(EdgeRefusal::NotAlongside { plate: i }) };
                span = [span[0].max(level), span[1].min(level)];
            }
        }
        Ok(span)
    }
}

/// Whether the parts at a joint along round ends lie flat on each other there, flush: either of them
/// deeper in from its end than it is thick (discs, plates; two rods or tubes end to end are not).
pub(crate) fn lies_flat(parts: [&Body; 2], joint: &FoundJoint) -> Result<bool> {
    let Some(arc) = round_arc(joint.arc, joint.air) else { return Ok(false) };
    let round = Round::of(parts, joint, arc)?;
    let turn = arc.sweep / 2.0;
    let spans = round.spans(turn, 10.0 * round.tol)?;
    let [top, low] = round.levels(turn, &spans)?;
    if top - low > MEET {
        return Ok(false);
    }
    for (i, (lo, hi)) in spans.into_iter().enumerate() {
        if let [end, back, ..] = round.skins(i, turn, (lo + hi) / 2.0)?[..]
            && end - back > hi - lo
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The edge weld along a joint of [`round_joints`], as `asked`: read and built by the rules of
/// [`super::edge_weld_on_as`], its section turned about the arc's axis.
pub(super) fn round_weld(
    parts: [&Body; 2],
    joint: &FoundJoint,
    arc: RunArc,
    asked: &EdgeAsked,
    settings: &WeldSettings,
    level: Level,
) -> Result<Edge> {
    let round = Round::of(parts, joint, arc)?;
    let ends = if whole_turn(joint.arc, joint.path) { [EdgeEnd::Square; 2] } else { asked.ends };
    let width = asked.width.or_else(|| settings.size.get("w").copied().filter(|w| *w > 0.0));
    if width.is_some_and(|w| !(w.is_finite() && w > 0.0)) {
        return bad("an edge weld width that is not a size");
    }
    let lay = |melt: bool| laid(&round, asked.face, ends, width, settings, level, melt);
    match lay(asked.melt && width.is_none()) {
        Err(EdgeRefusal::NarrowerThanGap { .. } | EdgeRefusal::JointMoves { .. }) if asked.melt && width.is_none() => lay(false),
        built => built,
    }
}

/// [`round_weld`], each plate melted at most [`EDGE_MELT`] in from the joint when `melt`.
fn laid(
    round: &Round,
    face: Option<EdgeFace>,
    ends: [EdgeEnd; 2],
    width: Option<f64>,
    settings: &WeldSettings,
    level: Level,
    melt: bool,
) -> Result<Edge> {
    let tol = round.tol;
    let RunArc { centre, axis, radius, sweep } = round.arc;
    // a first look just below the start: the stack is then read below its highest end by the cap's height
    let first = round.spans(0.0, 10.0 * tol)?;
    let [top, _] = round.levels(0.0, &first)?;
    let stack = |[a, b]: &[(f64, f64); 2]| [a.0.min(b.0), a.1.max(b.1)];
    let rough = stack(&first);
    let width = if melt {
        let past: f64 = first.iter().map(|&(lo, hi)| (hi - lo - EDGE_MELT).max(0.0)).sum();
        (past > tol).then_some(rough[1] - rough[0] - past)
    } else {
        width
    };
    let reads = match face {
        Some(EdgeFace::Convex { height } | EdgeFace::Blended { height, .. } | EdgeFace::Crowned { height, .. }) => height,
        Some(EdgeFace::Flush | EdgeFace::Concave { .. }) => 10.0 * tol,
        None => proposed_height(width.unwrap_or(f64::INFINITY).min(rough[1] - rough[0])),
    };
    let depth = (reads - top).max(10.0 * tol);

    let mut span = [f64::NEG_INFINITY, f64::INFINITY];
    let (mut gap, mut overlap, mut thinnest) = (f64::NEG_INFINITY, 0.0_f64, f64::INFINITY);
    let (mut wider, mut caps) = (0.0_f64, Vec::new());
    for k in 0..=4 {
        let turn = sweep * f64::from(k) / 4.0;
        let spans = round.spans(turn, depth)?;
        let [top, low] = round.levels(turn, &spans)?;
        span = [span[0].max(top), span[1].min(low)];
        thinnest = spans.iter().fold(thinnest, |m, s| m.min(s.1 - s.0));
        let [a, b] = spans;
        let (below, above) = if a.0 <= b.0 { (a, b) } else { (b, a) };
        let between = above.0 - below.1;
        gap = gap.max(between);
        overlap = overlap.max(-between);
        let whole = stack(&spans);
        let across = whole[1] - whole[0];
        caps.push(match width {
            Some(w) if w < across - tol => {
                if between >= w - tol {
                    return Err(EdgeRefusal::NarrowerThanGap { width: w, gap: between });
                }
                // centred on the joint, moved in where it would pass the stack's side
                let lo = ((below.1 + above.0) / 2.0 - w / 2.0).max(whole[0]).min(whole[1] - w);
                [lo, lo + w]
            }
            Some(w) => {
                if w > across + tol {
                    wider = wider.max(across);
                }
                whole
            }
            None => whole,
        });
    }
    let [lo, hi] = caps[0];
    let face = face.unwrap_or(EdgeFace::Convex { height: proposed_height(hi - lo) });
    let (height, shape) = cap_shape(face)?;
    if let Shape::Concave { dip } = shape
        && dip > (hi - lo) / 2.0
    {
        return Err(EdgeRefusal::ConcaveTooDeep { depth: dip, fits: (hi - lo) / 2.0 });
    }
    let fills = fills(face, hi - lo);
    let sizes = Sizes { t: thinnest, reach: Some(fills), ..Sizes::default() };
    let band = |d: Deviation| settings.tolerance(Joint::Edge, d, sizes, level);
    let silent = |d: Deviation| band(d).map_or(tol, |b| b.silent.max(tol));

    let mut notices = Vec::new();
    // (a melted cap was not asked: no notice where the stack narrows under it)
    if let Some(asked) = width.filter(|_| wider > 0.0 && !melt) {
        notices.push(EdgeNotice::Wider { asked, spans: wider });
    }
    // (a value of the user's own silences no gap or step the cap does not fill, nor a joint that moves over half the cap's
    // width, out from under it: those are refused all the same, W645)
    let own_to = |d: Deviation, most: f64| if band(d).is_some_and(|b| b.user) { silent(d).min(most.max(tol)) } else { silent(d) };
    let filled = |d: Deviation| own_to(d, fills - tol);
    let drifts = own_to(Deviation::Drift, width.unwrap_or(hi - lo) / 2.0);
    if gap > filled(Deviation::Gap) {
        if gap >= fills {
            return Err(EdgeRefusal::GapTooWide { gap, fits: fills });
        }
        notices.push(EdgeNotice::Gap { by: gap });
    }
    if overlap > silent(Deviation::Overlap) {
        notices.push(EdgeNotice::Overlap { by: overlap });
    }
    let [top, low] = span;
    let step = top - low;
    let within = step <= filled(Deviation::Misalignment);
    if !within {
        if step >= fills {
            return Err(EdgeRefusal::EndsApart { step });
        }
        let outside = band(Deviation::Misalignment).filter(|b| b.outside.is_some_and(|o| step > o)).map(|b| b.source);
        notices.push(EdgeNotice::Step { by: step, outside });
    }
    // (the shape keeps its rise or dip on straight sides `lift` higher)
    let (base, lift) = stands(face, [top, low], within);
    let height = height + lift;
    let drift = caps.iter().fold(0.0_f64, |m, c| m.max((c[0] - lo).abs()).max((c[1] - hi).abs()));
    if drift > drifts {
        if let Some(width) = width {
            return Err(EdgeRefusal::JointMoves { width, by: drift, piece: 0 });
        }
        notices.push(EdgeNotice::Drift { by: drift });
    }
    if round.hole && base + height >= radius - tol {
        return Err(EdgeRefusal::ArcTighterThanCap { piece: 0 });
    }

    let turned = |lift: f64, height: f64, shape: Shape| -> Result<Body> {
        let (at, n) = round.at(0.0)?;
        let sec = Section { n, lo, hi, height, shape, tol };
        let Some(profile) = sec.part_at(add(at, scale(n, lift)), round.s, Part::Whole)? else {
            return bad("an edge weld cap thinner than the zone tolerance");
        };
        Ok(profiles::revolve_curves(&profile, centre, axis, sweep, true, None)?)
    };
    let mut body = turned(base, height, shape)?;
    // shortcut: a shaped end's ramp runs straight along the arc's end, not round it; exact enough
    // while the cap is low beside the radius
    let needs = ends.map(|end| if end == EdgeEnd::Square { 0.0 } else { height });
    if needs[0] + needs[1] > radius * sweep + tol {
        return Err(EdgeRefusal::EndTooShort { needs: needs[0] + needs[1], has: radius * sweep });
    }
    for (k, (end, need)) in ends.into_iter().zip(needs).enumerate() {
        if end == EdgeEnd::Square {
            continue;
        }
        let (at, n) = round.at(if k == 0 { 0.0 } else { sweep })?;
        // at the start the way out runs back, so its left is the path's right
        let (s, toes) = if k == 0 { (scale(round.s, -1.0), [-hi, -lo]) } else { (round.s, [lo, hi]) };
        let site = EndSite { end, need, at: add(at, scale(n, base)), out: leaves(round.arc, at, k)?, s, toes };
        let sec = Section { n, lo, hi, height, shape, tol };
        body = site.shape(Some(body), sec)?.ok_or(EdgeRefusal::Invalid("an edge weld cut away whole by its ends"))?;
    }
    // the cap stands on the lowest end: cut away where it runs into a plate's end above it
    if top - base > tol {
        for p in &round.plates {
            body = solidcraft_kernel::boolean(&body, p.body, BoolOp::Cut)?.ok_or(EdgeRefusal::Invalid("an edge weld cut away whole"))?;
        }
    }
    // the depth `s` lying in the plates, as [`super::edge_weld_laid`] lays it
    if let Some(depth) = depth_in_plates(settings, (height, shape), &mut notices)? {
        if !round.hole && depth >= radius + base - tol {
            return bad("an edge weld depth `s` that reaches past the middle of the round end");
        }
        let below = turned(base - depth, depth, Shape::Mark)?;
        body = solidcraft_kernel::boolean(&body, &below, BoolOp::Union)?.ok_or(EdgeRefusal::Invalid("an edge weld whose depth leaves nothing"))?;
    }
    Ok(Edge { body, notices })
}

/// The unit way out of a run along `arc` at its start (`k` 0) or its end (1), which lies at `at`.
fn leaves(arc: RunArc, at: [f64; 3], k: usize) -> Result<[f64; 3]> {
    let quarter = affine::rotation([0.0; 3], arc.axis, FRAC_PI_2)?;
    let on = affine::apply_point(&quarter, scale(sub(at, arc.centre), 1.0 / arc.radius));
    Ok(if k == 0 { scale(on, -1.0) } else { on })
}

/// How a run's cap ends at the run's start or end.
pub(super) struct RunEnd {
    /// The cap's own way up there, out of the plates' ends.
    pub up: [f64; 3],
    /// How far its foot lies off the run along `up`.
    pub lift: f64,
    /// The unit way out of its end.
    pub out: [f64; 3],
    /// Its flat end face.
    pub face: usize,
}

/// How the cap of `run` ends at its start (`k` 0) or its end (1): read from its flat foot, or along
/// round ends, where the foot is round and the way up turns with it, from the arc. None: it does not
/// end square there.
pub(super) fn run_end(run: &EdgeRun, k: usize) -> Result<Option<RunEnd>> {
    let (cap, at) = (&run.edge.body, run.path[k]);
    let Some(arc) = round_arc(run.arc, run.normal) else {
        let Some((up, lift)) = foot(cap, run.normal, at)? else { return Ok(None) };
        return Ok(way_out(cap, up, at, run.path[1 - k])?.map(|(out, face)| RunEnd { up, lift, out, face }));
    };
    let sign = dot(sub(run.path[0], arc.centre), run.normal).signum();
    let up = scale(sub(at, arc.centre), sign / arc.radius);
    let out = leaves(arc, at, k)?;
    // (after half a turn both ends lie in one plane and look the same way: the one nearest the point)
    let mut found: Option<(f64, RunEnd)> = None;
    for face in 0..cap.face_count() {
        if !cap.face_square_level(face, out.into(), at.into())?.is_some_and(|l| l.level.abs() <= MEET) {
            continue;
        }
        let Some(curves) = outline(cap, face)? else { continue };
        let corners = curves.iter().filter_map(|c| if let profiles::ProfileCurve::Line { start, end } = c { Some([*start, *end]) } else { None });
        let far = (f64::INFINITY, f64::INFINITY);
        let (off, lift) = corners.flatten().fold(far, |(off, low), p| (off.min(apart(p, at)), low.min(dot(up, sub(p, at)))));
        if off.is_finite() && found.as_ref().is_none_or(|(best, _)| off < *best) {
            found = Some((off, RunEnd { up, lift, out, face }));
        }
    }
    Ok(found.map(|(_, end)| end))
}
