//! Laying a sheet's panels out flat through its bends and seams.
//!
//! Not upstream (SolidCraft's sheet development, moved into the kernel, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion: the pieces are laid out by a
//! breadth-first walk over the joints, each joint followed once, and every subdivision
//! ([`roots`], [`span_crossings`]) runs on an explicit stack with a budget.
use cad_geom::det::DetMath;
use cad_geom::plate_layout::{clip_half_plane, distances_off_line, inside_convex, outside_convex};
use cad_geom::sketch::{outline_bends, outline_turns, turns_in_within};
use std::collections::VecDeque;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::chart::Flatten;
use super::fold::Wrap;
use super::prune;
use super::{
    Anchor, Bend, Corner, CornerRelief, Datum, Development, EdgeFrom, FlatPanel, Joint, JointKind, JointRefusal, Lap, Mismatch, Panel, PanelRefusal,
    Refusal, Relief, Rigid2, Rip, RuleRefusal, Sheet, Surface, Tail, Trim, Zone,
};
use cad_values::{Loop2, Region2, Seg2};
use cad_values::{Vec2, Vec3};
use solidcraft_kernel::api::record::brep::{Curve, Frame};
use solidcraft_kernel::developables as hermite;
use solidcraft_kernel::profiles::seg_spans;
use solidcraft_math::Box2;
use solidcraft_math::prelude::*;

/// How far from a unit vector an anchor's direction may be.
const UNIT_TOL: f64 = 1e-9;

/// Points closer than this (mm) along a polyline are one point when a panel's reach is measured.
const REACH_TOL: f64 = 1e-3;

/// A panel's edge this close (mm) to a bend zone's end ends with it.
const EDGE_TOL: f64 = 1e-6;

/// Two bends less than twice this apart (mm) are too close to sew apart: well over the kernel's own
/// tolerance, and far less than any set-back made to part them.
const CONTACT_GAP: f64 = 1e-4;

/// Two bends meet along more than this (mm); less is a corner's point.
const CONTACT_REACH: f64 = 1e-2;

/// How far (mm) a rip's cut points may lie off the line through its ends and still be drawn as it.
const RIP_TOL: f64 = 1e-9;

/// How far (mm) a torn end's spline may lie from the curve the tear follows: well inside what a
/// press brake holds, so that a couple of spans do; the most spans it takes; and how many points
/// along it are looked at.
const TEAR_TOL: f64 = 1e-3;
const MAX_TEAR_SPANS: usize = 16;

/// How far apart (mm) two pieces of a cut under a bend ([`Zone::cuts`]) may end and start where
/// neither can be moved onto the other: the document's planar booleans close a loop whose segments
/// end within 1e-7 of each other (`CLOSE` in the document's `sheet_surface`), less a nanometre for
/// each of the two points the document rounds onto its grid before it cuts.
const CUT_CLOSE: f64 = 1e-7 - 2e-9;
const TEAR_SAMPLES: usize = 64;

/// A joint's frame in the flat: where its `a` anchor lies, the joint's direction, and the
/// direction from the `a` panel toward the `b` panel.
struct JointFrame {
    origin: Vec2,
    along: Vec2,
    toward_b: Vec2,
}

impl JointFrame {
    fn from_a(joint: &Joint, a: &Rigid2) -> Option<JointFrame> {
        let along = a.vector(joint.a.dir).normalized()?;
        Some(JointFrame { origin: a.point(joint.a.origin), along, toward_b: -along.perp() })
    }

    /// The frame seen from the `b` panel, whose anchor lies `offset` from the `a` one.
    fn from_b(joint: &Joint, b: &Rigid2, offset: f64) -> Option<JointFrame> {
        let along = b.vector(joint.b.dir).normalized()?;
        let toward_b = -along.perp();
        Some(JointFrame { origin: b.point(joint.b.origin) - toward_b * offset, along, toward_b })
    }

    fn place_b(&self, joint: &Joint, offset: f64) -> Option<Rigid2> {
        Rigid2::onto(joint.b.origin, joint.b.dir, self.origin + self.toward_b * offset, self.along)
    }

    fn place_a(&self, joint: &Joint) -> Option<Rigid2> {
        Rigid2::onto(joint.a.origin, joint.a.dir, self.origin, self.along)
    }

    fn at(&self, along: f64, across: f64) -> Vec2 {
        self.origin + self.along * along + self.toward_b * across
    }

    /// Where `q` lies in the frame: how far along the joint from its origin, and how far across
    /// it toward the `b` panel. The vector from the origin is turned back by the turn that takes
    /// the x axis along the joint; `toward_b` is that turn's y axis reversed.
    fn coords(&self, q: Vec2) -> (f64, f64) {
        let p = Rigid2::along_unit(self.along, Vec2::ZERO).inverse().vector(q - self.origin);
        (p.x, -p.y)
    }
}

/// How far the `b` anchor lies from the `a` one in the flat, toward the `b` panel, for a joint
/// the layout follows: for a bend, the zone's width less each panel's setback from its tangent
/// line to its anchor; for a seam, nothing. A rip is not followed.
fn anchor_offset(kind: &JointKind, sheet: &Sheet) -> Option<f64> {
    match kind {
        JointKind::Bend(bend) => Some(bend.allowance(sheet.thickness, sheet.k_factor) - 2.0 * bend.setback(sheet.thickness)),
        JointKind::Seam => Some(0.0),
        JointKind::Rip(_) => None,
    }
}

/// Lays the sheet out flat. Each panel is first put on its neutral surface (a roll's is longer
/// or shorter round it than its sheet). The flat frame is the sheet's own, given by `anchors`:
/// where some panels' neutral charts lie in it (a sheet's flat as it was made, see the caller). A
/// piece of the flat (the panels a chain of bends and seams holds together) with an anchored
/// panel is laid out from it, where its anchor puts it: every panel the chain reaches is turned
/// and shifted so that each bend's zone fits between its two panels and each seam's panels meet
/// edge to edge. Of several anchored panels in one piece, the one with the most material starts
/// it (see [`most_material`]); a panel whose material is all cut away anchors it as well, as it
/// keeps its place. A piece with no anchored panel (one that rips keep apart) is laid out from its
/// panel with the most material and beside the anchored ones, left to right; with no anchors at
/// all, the first such piece keeps the flat frame. Nothing depends on the panels' order. A joint
/// that closes a loop is laid out once, through the rest of the loop, and reported in
/// [`Development::loops`].
pub fn develop(sheet: &Sheet, anchors: &[(usize, Rigid2)]) -> Result<Development, Refusal> {
    if sheet.panels.len() > super::MAX_PANELS || sheet.joints.len() > super::MAX_JOINTS {
        return Err(Refusal::TooLarge);
    }
    check_rule(sheet)?;
    if let Some(&(i, _)) = anchors.iter().find(|(i, _)| *i >= sheet.panels.len()) {
        return Err(Refusal::NoPanel(i));
    }
    for (j, joint) in sheet.joints.iter().enumerate() {
        check_joint(sheet, j, joint)?;
    }
    // Every panel on its neutral surface, and the joints' anchors with them: from here on the
    // layout works on planar charts.
    let maps: Vec<Flatten> = sheet
        .panels
        .iter()
        .enumerate()
        .map(|(i, p)| Flatten::of(&p.surface, sheet).map_err(|why| Refusal::Panel { panel: i, why }))
        .collect::<Result<_, _>>()?;
    let mut neutral = Sheet {
        thickness: sheet.thickness,
        k_factor: sheet.k_factor,
        panels: Vec::new(),
        joints: Vec::new(),
        corners: sheet.corners.clone(),
        cuts: sheet.cuts.clone(),
    };
    let mut origins = Vec::new();
    for (i, (panel, map)) in sheet.panels.iter().zip(&maps).enumerate() {
        let (region, from) = map.region(&panel.region).map_err(|why| Refusal::Panel { panel: i, why })?;
        neutral.panels.push(Panel { name: panel.name.clone(), surface: Surface::Plane, region });
        origins.push(from.into_iter().map(|l| l.into_iter().map(EdgeFrom::Own).collect::<Vec<_>>()).collect::<Vec<_>>());
    }
    // What each rip takes off its panels, worked out on their own surfaces and carried into their
    // neutral charts.
    let mut bands: Vec<[Option<RipBand>; 2]> = Vec::new();
    for (j, joint) in sheet.joints.iter().enumerate() {
        bands.push(match &joint.kind {
            JointKind::Rip(rip) => rip_bands(sheet, &maps, j, joint, rip)?,
            _ => [None, None],
        });
    }
    for (j, joint) in sheet.joints.iter().enumerate() {
        let moved = |a: &Anchor| -> Result<Anchor, Refusal> {
            let map = maps.get(a.panel).ok_or(Refusal::NoPanel(a.panel))?;
            let unlaid = |why| Refusal::Panel { panel: a.panel, why };
            let dir = map.dir(a.origin, a.dir).map_err(unlaid)?.ok_or(Refusal::Joint { joint: j, why: JointRefusal::NoDirection })?;
            Ok(Anchor { panel: a.panel, origin: map.point(a.origin).map_err(unlaid)?, dir })
        };
        neutral.joints.push(Joint { a: moved(&joint.a)?, b: moved(&joint.b)?, kind: joint.kind.clone() });
    }
    let sheet = &neutral;

    let mut touching: Vec<Vec<usize>> = vec![Vec::new(); sheet.panels.len()];
    for (j, joint) in sheet.joints.iter().enumerate() {
        if anchor_offset(&joint.kind, sheet).is_some() {
            for p in [joint.a.panel, joint.b.panel] {
                touching.get_mut(p).ok_or(Refusal::NoPanel(p))?.push(j);
            }
        }
    }
    let mut placements: Vec<Option<Rigid2>> = vec![None; sheet.panels.len()];
    let mut followed = vec![false; sheet.joints.len()];
    let mut pieces = Vec::new();
    // The anchored pieces, each from its anchored panel with the most material.
    let anchored = |placements: &[Option<Rigid2>]| most_material(sheet, anchors.iter().map(|a| a.0).filter(|i| unplaced(placements, *i)));
    while let Some(start) = anchored(&placements) {
        if let (Some(p), Some(&(_, at))) = (placements.get_mut(start), anchors.iter().find(|a| a.0 == start)) {
            *p = Some(at);
        }
        pieces.push(lay_out(sheet, start, &touching, &mut placements, &mut followed)?);
    }
    let held = pieces.len().max(1);
    // Then the rest, each from its panel with the most material.
    while let Some(start) = most_material(sheet, (0..sheet.panels.len()).filter(|i| unplaced(&placements, *i))) {
        if let Some(p) = placements.get_mut(start) {
            *p = Some(Rigid2::IDENTITY);
        }
        pieces.push(lay_out(sheet, start, &touching, &mut placements, &mut followed)?);
    }
    // The pieces no anchor holds beside those it does, left to right, with their lowest edges
    // level.
    let gap = (10.0 * sheet.thickness).max(5.0);
    let bounds: Vec<Option<Box2>> = pieces.iter().map(|piece| piece_bounds(sheet, piece, &placements)).collect();
    let fixed = bounds.iter().take(held).flatten().copied().reduce(|a, b| a.union(&b));
    if let Some(first) = fixed {
        let mut x = first.max.x + gap;
        for (piece, b) in pieces.iter().zip(&bounds).skip(held) {
            let Some(b) = b else { continue };
            let shift = Vec2::new(x - b.min.x, first.min.y - b.min.y);
            for &p in piece {
                if let Some(Some(place)) = placements.get_mut(p) {
                    *place = place.then_shift(shift);
                }
            }
            x += b.max.x - b.min.x + gap;
        }
    }

    let mut out = Development { pieces, ..Development::default() };
    out.panels = sheet
        .panels
        .iter()
        .zip(&placements)
        .zip(origins)
        .map(|((panel, place), origins)| match place {
            Some(place) if !panel.region.outer.segs.is_empty() => Some(FlatPanel { region: place.region(&panel.region), origins }),
            _ => None,
        })
        .collect();
    out.placements = placements;
    let mut sides: Vec<Vec<RipSide>> = (0..sheet.panels.len()).map(|_| Vec::new()).collect();
    let mut bends: Vec<(usize, JointFrame, Rigid2, Rigid2)> = Vec::new();
    for (j, joint) in sheet.joints.iter().enumerate() {
        let (Some(a), Some(b)) = (out.placements.get(joint.a.panel).copied().flatten(), out.placements.get(joint.b.panel).copied().flatten()) else {
            continue;
        };
        let frame = JointFrame::from_a(joint, &a).ok_or(Refusal::Joint { joint: j, why: JointRefusal::NoDirection })?;
        let closes =
            anchor_offset(&joint.kind, sheet).filter(|_| !followed.get(j).copied().unwrap_or(false)).and_then(|offset| frame.place_b(joint, offset));
        if let Some(fits) = closes {
            let distance = b.point(joint.b.origin).dist(fits.point(joint.b.origin));
            out.loops.push(Mismatch { joint: j, distance, angle: fits.inverse().then(&b).angle().abs() });
        }
        match &joint.kind {
            JointKind::Bend(_) => bends.push((j, frame, a, b)),
            JointKind::Seam => {}
            JointKind::Rip(_) => {
                let Some(bands) = bands.get(j) else { continue };
                // Each panel's loops run with its material on the left: the `a` panel's along
                // the rip, the `b` panel's against it.
                for ((band, place), (panel, along)) in bands.iter().zip([&a, &b]).zip([(joint.a.panel, true), (joint.b.panel, false)]) {
                    let Some(band) = band else { continue };
                    let cut: Vec<Seg2> = band.inner.iter().map(|s| place.seg(s)).collect();
                    let ends = band.ends.map(|p| place.point(p));
                    let side = if along {
                        RipSide { joint: j, ends, middle: place.point(band.middle), cut }
                    } else {
                        RipSide {
                            joint: j,
                            ends: [ends[1], ends[0]],
                            middle: place.point(band.middle),
                            cut: cut.iter().rev().map(Seg2::reversed).collect(),
                        }
                    };
                    sides.get_mut(panel).ok_or(Refusal::NoPanel(panel))?.push(side);
                }
            }
        }
    }
    for (flat, sides) in out.panels.iter_mut().zip(&sides) {
        if let Some(flat) = flat
            && !sides.is_empty()
        {
            *flat = cut_by_rips(flat, sides)?;
        }
    }
    let taken: Vec<TakenBand> = bends
        .iter()
        .filter_map(|(j, frame, ..)| Some((*j, sheet.joints.get(*j)?, frame)))
        .flat_map(|(j, joint, frame)| taken_bands(sheet, j, joint, frame))
        .collect();
    for (j, frame, a, b) in bends {
        let Some(joint) = sheet.joints.get(j) else { continue };
        add_zone(&mut out, sheet, j, joint, &taken, &frame, (&a, &b))?;
    }
    out.cuts = sheet.corners.iter().filter_map(|c| corner_cut(&out, c)).collect();
    for cut in &sheet.cuts {
        let place = out.placements.get(cut.panel).copied().flatten().ok_or(Refusal::Panel { panel: cut.panel, why: PanelRefusal::CutUnplaced })?;
        out.cuts.push(place.region(&cut.region));
    }
    Ok(out)
}

/// Whether panel `i` is not laid out yet.
fn unplaced(placements: &[Option<Rigid2>], i: usize) -> bool {
    placements.get(i).is_some_and(Option::is_none)
}

/// Of the panels `among`, the one with the most material, then the first by name: what a piece
/// of the flat is laid out from. Taken from what the panels are, never from their order, so that
/// adding, cutting away or reordering other panels moves no piece.
fn most_material(sheet: &Sheet, among: impl Iterator<Item = usize>) -> Option<usize> {
    among
        .filter_map(|i| Some((i, sheet.panels.get(i)?)))
        .min_by(|(_, a), (_, b)| b.region.area().total_cmp(&a.region.area()).then_with(|| a.name.cmp(&b.name)))
        .map(|(i, _)| i)
}

/// Lays out the piece that bends and seams hold together with `start`, already placed: a
/// breadth-first walk that places each panel from the first joint that reaches it. Returns the
/// piece's panels.
fn lay_out(
    sheet: &Sheet,
    start: usize,
    touching: &[Vec<usize>],
    placements: &mut [Option<Rigid2>],
    followed: &mut [bool],
) -> Result<Vec<usize>, Refusal> {
    let mut piece = vec![start];
    let mut queue = VecDeque::from([start]);
    while let Some(panel) = queue.pop_front() {
        let Some(at) = placements.get(panel).copied().flatten() else {
            continue;
        };
        for &j in touching.get(panel).map(Vec::as_slice).unwrap_or_default() {
            let (Some(joint), Some(false)) = (sheet.joints.get(j), followed.get(j).copied()) else {
                continue;
            };
            let Some(offset) = anchor_offset(&joint.kind, sheet) else {
                continue;
            };
            let (other, placed) = if joint.a.panel == panel {
                (joint.b.panel, JointFrame::from_a(joint, &at).and_then(|f| f.place_b(joint, offset)))
            } else {
                (joint.a.panel, JointFrame::from_b(joint, &at, offset).and_then(|f| f.place_a(joint)))
            };
            if placements.get(other).copied().flatten().is_some() {
                continue;
            }
            let placed = placed.ok_or(Refusal::Joint { joint: j, why: JointRefusal::NoDirection })?;
            if let Some(slot) = placements.get_mut(other) {
                *slot = Some(placed);
            }
            if let Some(f) = followed.get_mut(j) {
                *f = true;
            }
            piece.push(other);
            queue.push_back(other);
        }
    }
    Ok(piece)
}

/// The flat bounding box of a piece's material.
fn piece_bounds(sheet: &Sheet, piece: &[usize], placements: &[Option<Rigid2>]) -> Option<Box2> {
    let mut b: Option<Box2> = None;
    for &p in piece {
        let (Some(panel), Some(Some(place))) = (sheet.panels.get(p), placements.get(p)) else {
            continue;
        };
        if panel.region.outer.segs.is_empty() {
            continue;
        }
        let pb = loop_box(&place.loop2(&panel.region.outer));
        b = Some(b.map_or(pb, |b| b.union(&pb)));
    }
    b
}

/// The points of segment `s` that reach furthest along each of `ways` and against it: a line's
/// ends; an arc's ends and each point of its circle furthest along a way or against it that lies
/// within its sweep; a Bézier's or a conic's control points, which hold the curve (a conic's
/// weight is above 0) but may lie off it. Read along any of `ways`, the least and the greatest of
/// them are the segment's own for a line and an arc, and reach at least as far as the segment
/// does for any other curve.
pub(crate) fn extremes(s: &Seg2, ways: &[Vec2]) -> Vec<Vec2> {
    match *s {
        Seg2::Line { a, b } => vec![a, b],
        Seg2::Arc { center, radius, start, sweep } => {
            let mut pts = vec![s.start(), s.end()];
            // Any way of some length, however small: along one of none, the ends answer.
            for w in ways.iter().filter(|w| w.len() > 0.0).map(|w| *w / w.len()) {
                pts.extend([w, -w].into_iter().filter(|d| on_arc(*d, start, sweep)).map(|d| center + d * radius));
            }
            pts
        }
        Seg2::Cubic { p0, p1, p2, p3 } => vec![p0, p1, p2, p3],
        Seg2::Conic { a, apex, b, .. } => vec![a, apex, b],
        // a rational piece's weights are positive: its control points hold it too
        Seg2::Bezier { n, p } | Seg2::Rational { n, p, .. } => p.iter().take(usize::from(n) + 1).copied().collect(),
    }
}

/// Whether the way `d` from an arc's center lies within the arc, from angle `start` round `sweep`
/// (counter-clockwise where above 0): at most the sweep round from the start, the way the arc
/// turns.
fn on_arc(d: Vec2, start: f64, sweep: f64) -> bool {
    sweep.abs() >= TAU || ((d.y.det_atan2(d.x) - start) * sweep.signum()).rem_euclid(TAU) <= sweep.abs()
}

/// The parameters of curve `s` where its way runs square to `way`: where it reaches furthest
/// along `way` or against it between its ends (or stops there and runs on). They are the roots
/// of its rate along `way` ([`roots`]): for a cubic or a Bézier the Bernstein polynomial on its
/// control points' steps along `way` (its derivative's, scaled); for a conic, its point along
/// `way` `N/D` (`N` the point times its weight, `D` the weight), the quotient rule's numerator
/// `N′D − ND′`, a quadratic. None for a line; an arc's are its circle's (see [`extremes`]).
fn square_to(s: &Seg2, way: Vec2) -> Vec<f64> {
    // The size of the terms the coefficients are worked from, for their rounding.
    let size = |pts: &[Vec2]| 2.0 * way.len() * pts.iter().map(|p| p.len()).fold(0.0, f64::max);
    let steps = |pts: &[Vec2]| -> Vec<f64> { pts.iter().zip(pts.iter().skip(1)).map(|(p, q)| (*q - *p).dot(way)).collect() };
    match *s {
        Seg2::Line { .. } | Seg2::Arc { .. } => Vec::new(),
        Seg2::Cubic { p0, p1, p2, p3 } => {
            let pts = [p0, p1, p2, p3];
            roots(&steps(pts.as_slice()), size(pts.as_slice()))
        }
        Seg2::Bezier { n, p } => {
            let pts: Vec<Vec2> = p.iter().take(usize::from(n) + 1).copied().collect();
            roots(&steps(pts.as_slice()), size(pts.as_slice()))
        }
        // The slope's numerator A'W - AW' of A / W, A = Σ w_i (p_i - p_0)·way B_i, W = Σ w_i B_i
        // (measured from p_0, which leaves the slope as it was), its roots read on the signs of
        // its coefficients alone (no rounding floor): weights far apart leave coefficients far
        // below the size of the terms some others cancel from, and a floor set by that size took
        // a whole bump for a constant (#34064). A root rounding adds is a point of the curve
        // too, which can't reach past it; `roots` bounds the halvings.
        Seg2::Rational { n, p, w } => roots(&cad_geom::rational_piece::slope_along(n, &p, &w, way).0, 0.0),
        Seg2::Conic { a, apex, b, w } => {
            // In powers of t, measured from `a` (which moves N by a constant times D, and leaves
            // N/D's rate as it was): N = 2 w q₁ t + (q₂ − 2 w q₁) t²,
            // D = 1 + 2 (w − 1) t + 2 (1 − w) t².
            let (q1, q2) = ((apex - a).dot(way), (b - a).dot(way));
            let (n1, n2) = (2.0 * w * q1, q2 - 2.0 * w * q1);
            let (e1, e2) = (2.0 * (w - 1.0), 2.0 * (1.0 - w));
            // N′D − ND′ = n₁ + 2 n₂ t + (n₂ e₁ − n₁ e₂) t², on the Bernstein basis.
            let (c0, c1, c2) = (n1, 2.0 * n2, n2 * e1 - n1 * e2);
            roots(&[c0, c0 + 0.5 * c1, c0 + c1 + c2], 16.0 * (1.0 + w.abs()).det_powi(2) * size([a, apex, b].as_slice()))
        }
    }
}

/// The box of loop `l`: each of its segments' points furthest along x and along y and against
/// them (see [`extremes`]). The loop's own box where it is made of lines and arcs (an arc's ends
/// and each of its circle's four points center ± radius along x and along y that lies within its
/// sweep); a sure box that holds it where it has any other curve, whose control points' box it
/// takes. Empty for a loop of no segments.
pub(crate) fn loop_box(l: &Loop2) -> Box2 {
    l.segs.iter().flat_map(|s| extremes(s, &[Vec2::X, Vec2::Y])).collect()
}

#[cfg(feature = "test-support")]
static SWITCHED_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Makes every [`develop`] and [`super::fold`] fail for the rest of the process, whichever way they are
/// called: the test that builds every sheet part without a flat (#6748, check 8 of the sheet metal plan,
/// #34174) runs in a process of its own.
#[cfg(feature = "test-support")]
pub fn the_flat_fails_from_now_on() {
    SWITCHED_OFF.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// How often [`super::fold`] was called in this process: the same test asks that no part's solid comes from it.
#[cfg(feature = "test-support")]
pub fn folds_so_far() -> usize {
    FOLDS.load(std::sync::atomic::Ordering::SeqCst)
}

#[cfg(feature = "test-support")]
pub(crate) static FOLDS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// The sheet's thickness and K-factor are a rule's, bounded as the rule's own check bounds them:
/// a thickness of more than 0, and a K-factor from 0 to 1 that keeps the neutral surface within
/// the thickness. Anything else (a NaN, a negative thickness) would lay every zone out NaN or
/// wrongly wide, and place every panel past it nowhere.
pub(crate) fn check_rule(sheet: &Sheet) -> Result<(), Refusal> {
    #[cfg(feature = "test-support")]
    if SWITCHED_OFF.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(Refusal::SwitchedOff);
    }
    if !(sheet.thickness > 0.0 && sheet.thickness.is_finite()) {
        return Err(Refusal::Rule(RuleRefusal::Thickness));
    }
    if !(0.0..=1.0).contains(&sheet.k_factor) {
        return Err(Refusal::Rule(RuleRefusal::KFactor));
    }
    Ok(())
}

fn check_joint(sheet: &Sheet, j: usize, joint: &Joint) -> Result<(), Refusal> {
    for anchor in [&joint.a, &joint.b] {
        if anchor.panel >= sheet.panels.len() {
            return Err(Refusal::NoPanel(anchor.panel));
        }
        if !anchor.origin.is_finite() || !((anchor.dir.len() - 1.0).abs() <= UNIT_TOL) {
            return Err(Refusal::Joint { joint: j, why: JointRefusal::NotUnit });
        }
    }
    // A rip may part a panel from itself: a tube cut open along its own seam.
    if joint.a.panel == joint.b.panel && !matches!(joint.kind, JointKind::Rip(_)) {
        return Err(Refusal::Joint { joint: j, why: JointRefusal::OnePanel });
    }
    match &joint.kind {
        JointKind::Bend(bend) => {
            if !(bend.angle > 0.0 && bend.angle <= PI && bend.radius >= 0.0 && bend.radius.is_finite()) {
                return Err(Refusal::Joint { joint: j, why: JointRefusal::BendRange });
            }
            // A K-factor of the bend's own (from a bend allowance it may lie outside 0 to 1) leaves
            // a neutral arc to lay flat: a radius of 0 or less has no width.
            if bend.k_factor.is_some_and(|k| !(k.is_finite() && bend.neutral(sheet.thickness, sheet.k_factor) > 0.0)) {
                return Err(Refusal::Joint { joint: j, why: JointRefusal::BendNeutral });
            }
            if bend.datum == Datum::Sharp && !(bend.setback(sheet.thickness).is_finite() && bend.angle < PI) {
                return Err(Refusal::Joint { joint: j, why: JointRefusal::HalfTurnSharp });
            }
            let (near, far) = (bend.ends.near, bend.ends.far);
            if ![near.0, near.1, far.0, far.1].iter().all(|v| v.is_finite()) {
                return Err(Refusal::Joint { joint: j, why: JointRefusal::ZoneEnds });
            }
            let flat = |a: &Anchor| sheet.panels.get(a.panel).is_some_and(|p| p.surface == Surface::Plane);
            if !(flat(&joint.a) && flat(&joint.b)) {
                return Err(Refusal::Joint { joint: j, why: JointRefusal::BendOnRoll });
            }
        }
        JointKind::Seam => {}
        JointKind::Rip(rip) => {
            let n = rip.turns.len();
            if n < 2 || rip.edges.0.len() != n || rip.edges.1.len() != n {
                return Err(Refusal::Joint { joint: j, why: JointRefusal::RipPoints });
            }
            // Every number of each curve: its ends, an arc's radius and angles, a Bezier's or
            // conic's inner control points and weight.
            let finite = |s: &Seg2| match *s {
                Seg2::Line { a, b } => a.is_finite() && b.is_finite(),
                Seg2::Arc { center, radius, start, sweep } => center.is_finite() && radius.is_finite() && start.is_finite() && sweep.is_finite(),
                Seg2::Cubic { p0, p1, p2, p3 } => p0.is_finite() && p1.is_finite() && p2.is_finite() && p3.is_finite(),
                Seg2::Conic { a, apex, b, w } => a.is_finite() && apex.is_finite() && b.is_finite() && w.is_finite(),
                Seg2::Bezier { n, p } => p.iter().take(usize::from(n) + 1).all(|q| q.is_finite()),
                Seg2::Rational { n, p, w } => p.iter().zip(&w).take(usize::from(n) + 1).all(|(q, k)| q.is_finite() && k.is_finite()),
            };
            if !rip.edges.0.iter().chain(&rip.edges.1).all(|p| p.is_finite())
                || !rip.turns.iter().all(|t| t.is_finite())
                || !rip.curves.0.iter().chain(&rip.curves.1).all(finite)
            {
                return Err(Refusal::Joint { joint: j, why: JointRefusal::RipNotFinite });
            }
            let fine = match rip.lap {
                Lap::Miter { gap } => gap >= 0.0 && gap.is_finite(),
                Lap::Overlap { amount, gap, .. } => {
                    let overlap = amount.unwrap_or(sheet.thickness);
                    if !(gap > 0.0 && gap.is_finite() && overlap > 0.0 && overlap <= sheet.thickness && overlap.is_finite()) {
                        return Err(Refusal::Joint { joint: j, why: JointRefusal::OverlapRange });
                    }
                    if !rip.turns.iter().all(|turn| turn.abs() > UNIT_TOL && turn.abs() < PI - UNIT_TOL)
                        || rip.turns.windows(2).any(|pair| matches!(pair, [first, second] if first.is_sign_positive() != second.is_sign_positive()))
                    {
                        return Err(Refusal::Joint { joint: j, why: JointRefusal::OverlapTurn });
                    }
                    // A cut below 0 runs its panel on past the edge, so only its being a
                    // number is asked here.
                    rip.turns.iter().all(|turn| {
                        let (a, b) = rip.lap.cuts(*turn, sheet.thickness);
                        a.is_finite() && b.is_finite()
                    })
                }
                Lap::Cut(a, b) => a >= 0.0 && b >= 0.0 && a.is_finite() && b.is_finite(),
            };
            if !fine {
                return Err(Refusal::Joint { joint: j, why: JointRefusal::RipLap });
            }
        }
    }
    Ok(())
}

/// What a rip leaves of one of its panels, in the panel's neutral chart: the panel's new edge,
/// its edge moved into the panel by the cut at each point, square to the edge on the panel's own
/// surface; and where its edge along the rip starts, ends and has its middle, for finding that
/// stretch of the panel's outline. All run the edge's way.
struct RipBand {
    inner: Vec<Seg2>,
    ends: [Vec2; 2],
    middle: Vec2,
}

/// The bands a rip takes off its panels `[a, b]` (see [`RipBand`]), `None` where it takes
/// nothing. The cut at each point of the edge is the lap's for the sheet's turn there; the way
/// square to the edge is found with the panel's surface metric, so every kind of surface, and
/// every course the edge takes on it, is one computation. Where the cut is the same all along
/// and the edge is known exactly as lines and arcs in a plane, it is moved exactly.
fn rip_bands(sheet: &Sheet, maps: &[Flatten], j: usize, joint: &Joint, rip: &Rip) -> Result<[Option<RipBand>; 2], Refusal> {
    let cuts: Vec<(f64, f64)> = rip.turns.iter().map(|turn| rip.lap.cuts(*turn, sheet.thickness)).collect();
    let off = || Refusal::Joint { joint: j, why: JointRefusal::RipOffSurface };
    let mut out = [None, None];
    // The `a` panel's material lies on the left of the edge's way, the `b` panel's on the right.
    for (slot, (panel, edge, side)) in out.iter_mut().zip([(joint.a.panel, &rip.edges.0, 1.0), (joint.b.panel, &rip.edges.1, -1.0)]) {
        let depth: Vec<f64> = cuts.iter().map(|c| if side > 0.0 { c.0 } else { c.1 }).collect();
        // An overlap's cut below 0 moves the edge too: out, past where it was.
        if depth.iter().all(|d| *d == 0.0) {
            continue;
        }
        let (Some(surface), Some(map)) = (sheet.panels.get(panel).map(|p| &p.surface), maps.get(panel)) else {
            return Err(Refusal::NoPanel(panel));
        };
        let (Some(first), Some(last)) = (edge.first(), edge.last()) else {
            return Err(off());
        };
        let middle = if edge.len() == 2 { first.lerp(*last, 0.5) } else { edge.get(edge.len() / 2).copied().unwrap_or(*first) };
        let unlaid = |why| Refusal::Panel { panel, why };
        let (ends, middle) = ([map.point(*first).map_err(unlaid)?, map.point(*last).map_err(unlaid)?], map.point(middle).map_err(unlaid)?);
        // A plane's chart is its neutral chart.
        let curve = if side > 0.0 { &rip.curves.0 } else { &rip.curves.1 };
        let even = depth.first().filter(|d0| depth.iter().all(|d| (*d - **d0).abs() <= RIP_TOL));
        let exact = match (surface, even) {
            (Surface::Plane, Some(d)) => {
                let offset = side * d;
                if matches!(rip.lap, Lap::Overlap { amount: None, .. }) {
                    for span in curve {
                        if let Seg2::Arc { radius, sweep, .. } = *span {
                            let shifted = radius - offset * sweep.signum();
                            if shifted <= 0.0 {
                                return Err(Refusal::Joint { joint: j, why: JointRefusal::OverlapArcRadius });
                            }
                        }
                    }
                }
                moved(curve, offset)
            }
            _ => None,
        };
        if let Some(inner) = exact {
            *slot = Some(RipBand { inner, ends, middle });
            continue;
        }
        let mut inner = Vec::new();
        for (k, (q, d)) in edge.iter().zip(&depth).enumerate() {
            let way = edge_way(edge, k).ok_or_else(off)?;
            let [e, f, g] = super::fold::metric(surface, *q);
            let dot = |x: Vec2, y: Vec2| x.x * y.x * e + (x.x * y.y + x.y * y.x) * f + x.y * y.y * g;
            // Square to the edge on the surface, toward the panel's material, a unit long there.
            let across = Vec2::new(-way.y, way.x) * side;
            let square = across - way * (dot(across, way) / dot(way, way));
            let length = dot(square, square).sqrt();
            if !(length > 0.0) {
                return Err(off());
            }
            inner.push(map.point(*q + square * (*d / length)).map_err(unlaid)?);
        }
        *slot = Some(RipBand { inner: curve_through(&inner), ends, middle });
    }
    Ok(out)
}

/// `curve` moved `d` to the left of its way (to its right for `d` below 0), exactly: in a plane
/// a line moves to a line and a circular arc to an arc about the same center. None for a
/// free-form span, for an arc that would turn inside out, and for pieces that would come apart.
fn moved(curve: &[Seg2], d: f64) -> Option<Vec<Seg2>> {
    let out: Vec<Seg2> = curve
        .iter()
        .map(|s| match *s {
            Seg2::Line { a, b } => {
                let u = (b - a).normalized()?;
                let left = Vec2::new(-u.y, u.x) * d;
                Some(Seg2::Line { a: a + left, b: b + left })
            }
            // Turning counter-clockwise, the left is toward the center.
            Seg2::Arc { center, radius, start, sweep } => {
                let radius = radius - d * sweep.signum();
                (radius > 0.0).then_some(Seg2::Arc { center, radius, start, sweep })
            }
            _ => None,
        })
        .collect::<Option<_>>()?;
    let whole = out.windows(2).all(|w| matches!(w, [p, q] if p.end().dist(q.start()) <= RIP_TOL));
    (whole && !out.is_empty()).then_some(out)
}

/// The way an edge given as points runs at its `k`th point: across its neighbors, and at its ends
/// to second order, (-3 p0 + 4 p1 - p2) / 2, so that a curve's ends lean no more than its middle.
fn edge_way(edge: &[Vec2], k: usize) -> Option<Vec2> {
    let at = |i: usize| edge.get(i).copied();
    let n = edge.len();
    match (k, n) {
        (_, 0 | 1) => None,
        (_, 2) => Some(at(1)? - at(0)?),
        (0, _) => Some((at(1)? * 4.0 - at(0)? * 3.0 - at(2)?) * 0.5),
        (k, n) if k + 1 == n => Some((at(k)? * 3.0 - at(k - 1)? * 4.0 + at(k - 2)?) * 0.5),
        (k, _) => Some((at(k + 1)? - at(k - 1)?) * 0.5),
    }
}

/// A rip's cut on one of its panels, in the flat frame, run the way the panel's loops run (its
/// material on the left): the panel's edge along the rip from `ends[0]` through `middle` to
/// `ends[1]`, and the panel's new edge in its place.
struct RipSide {
    joint: usize,
    ends: [Vec2; 2],
    middle: Vec2,
    cut: Vec<Seg2>,
}

/// A rip's side whose edge is straight and is cut back along one line (as an even cut of a
/// straight edge on a plane is): the edge from `start` along `way` for `length`, and the new edge
/// from `cut[0]`, beside the edge's start, to `cut[1]`, beside its end.
struct Straight {
    start: Vec2,
    way: Vec2,
    length: f64,
    cut: [Vec2; 2],
}

impl Straight {
    fn of(side: &RipSide) -> Option<Straight> {
        let [Seg2::Line { a, b }] = side.cut.as_slice() else {
            return None;
        };
        let [start, end] = side.ends;
        let way = (end - start).normalized()?;
        // Its middle on the line through its ends.
        if (side.middle - start).cross(way).abs() > ON_OUTLINE {
            return None;
        }
        Some(Straight { start, way, length: start.dist(end), cut: [*a, *b] })
    }

    /// Whether `p` lies on the edge's line, within [`ON_OUTLINE`].
    fn on(&self, p: Vec2) -> bool {
        (p - self.start).cross(self.way).abs() <= ON_OUTLINE
    }
}

/// The stretches of loop `l` that run along the straight rip edge `line`, its way, within its ends:
/// each from and to (as places on the loop, see [`place_on`]), with the part of the rip's new edge
/// beside it (its points answer the edge's in proportion along it). Edges one after another along
/// the line are one stretch.
fn stretches_along(l: &Loop2, line: &Straight) -> Vec<(f64, f64, Seg2)> {
    let along = |p: Vec2| (p - line.start).dot(line.way);
    let mut runs: Vec<(f64, f64, f64, f64)> = Vec::new();
    for (k, g) in l.segs.iter().enumerate() {
        let Seg2::Line { a, b } = *g else { continue };
        if !(line.on(a) && line.on(b)) || (b - a).dot(line.way) <= 0.0 {
            continue;
        }
        let (sa, sb) = (along(a), along(b));
        let (lo, hi) = (sa.max(0.0), sb.min(line.length));
        if hi - lo <= ON_OUTLINE {
            continue;
        }
        let place = |s: f64| k as f64 + (s - sa) / (sb - sa);
        let (from, to) = (place(lo), place(hi));
        // An edge that starts where the last stretch ended (at the end of the edge before it)
        // carries it on.
        match runs.last_mut() {
            Some(run) if run.1 == from => {
                run.1 = to;
                run.3 = hi;
            }
            _ => runs.push((from, to, lo, hi)),
        }
    }
    let at = |s: f64| line.cut[0] + (line.cut[1] - line.cut[0]) * (s / line.length);
    runs.into_iter().map(|(from, to, lo, hi)| (from, to, Seg2::Line { a: at(lo), b: at(hi) })).collect()
}

/// A stretch of a loop's new outline, each edge with what it is.
type Stretch = Vec<(Seg2, EdgeFrom)>;

/// How near (mm) a rip's ends lie to its panel's outline, and two edges' ends that meet.
const ON_OUTLINE: f64 = 1e-6;

/// A stretch of a loop a rip cuts back: from and to (as places on the loop), the rip's joint and
/// its new edge there.
type CutBack = (f64, f64, usize, Vec<Seg2>);
/// How near (mm) the middle of a rip's edge, drawn by its points, lies to the outline's curve.
const MIDDLE_TOL: f64 = 1e-3;
/// A number worked from terms of some size is zero to rounding within this much of zero,
/// relative to that size.
const ROUNDING: f64 = 64.0 * f64::EPSILON;
/// Most halvings of a piece of a Bernstein polynomial while [`roots`] isolates its roots: a
/// piece halved this often is within rounding of a point.
const ROOT_HALVINGS: u32 = 60;
/// Most pieces [`roots`] halves for one polynomial.
const ROOT_PIECES: usize = 1 << 12;
/// Bisections of a piece of a Bernstein polynomial that holds one root: enough to reach rounding.
const ROOT_BISECTIONS: u32 = 64;
/// How small, relative to the curves' size, two pieces of curves that [`span_crossings`] cannot
/// keep apart grow before they are where the curves meet.
const CROSSING_FINE: f64 = 1e-12;
/// Most pairs of pieces [`span_crossings`] looks at for two spans of curves.
const CROSSING_PAIRS: usize = 1 << 12;
/// How far, in gaps it closes, a join carries two edges on to where they meet. Past that they
/// run on nearly straight, and are stepped across instead of carried on in a long sliver.
const MITER_LIMIT: f64 = 4.0;
/// How far, in gaps it closes, a join finds two edges crossing: a crossing farther from the
/// corner is another part of the outline, not this corner's.
const CROSSING_LIMIT: f64 = 50.0;

/// The panel with each rip's stretch of its outline replaced by the rip's new edge. Each new edge
/// is joined to the edge before and after it: both trimmed back to where they cross; else carried
/// on, the way they leave, to where they meet; else, where they run side by side (a cut ending on
/// a tangent edge cut less), stepped square across. So the outline is made whole by what each
/// edge is, never by cutting pieces away, and every edge of it says what it is. Where a cut took
/// part of a straight rip's edge out to the rip's line (its lap is never material), the outline
/// runs along the edge in stretches, and each is cut back on its own (see [`stretches_along`]).
fn cut_by_rips(flat: &FlatPanel, sides: &[RipSide]) -> Result<FlatPanel, Refusal> {
    let loops: Vec<&Loop2> = std::iter::once(&flat.region.outer).chain(&flat.region.holes).collect();
    let far = flat.region.outer.segs.iter().map(Seg2::length).sum::<f64>() + 1.0;
    // Each loop's stretches to cut back: from and to (as places on the loop), the rip's joint and
    // its new edge there.
    let mut on: Vec<Vec<CutBack>> = vec![Vec::new(); loops.len()];
    for side in sides {
        let lost = || Refusal::Joint { joint: side.joint, why: JointRefusal::RipOffOutline };
        let found = loops.iter().enumerate().find_map(|(li, l)| {
            let (s, e) = (place_on(&l.segs, side.ends[0], ON_OUTLINE)?, place_on(&l.segs, side.ends[1], ON_OUTLINE)?);
            Some((li, s, e, place_on(&l.segs, side.middle, MIDDLE_TOL)?))
        });
        let straight = Straight::of(side);
        if let Some((li, s, e, m)) = found {
            // The stretch from its start to its end the way the loop runs holds its middle.
            let n = loops.get(li).map_or(1.0, |l| l.segs.len() as f64);
            if (m - s).rem_euclid(n) > (e - s).rem_euclid(n) && (e - s).rem_euclid(n) > 0.0 {
                return Err(Refusal::Joint { joint: side.joint, why: JointRefusal::RipAgainstOutline });
            }
            // The whole edge, and nothing else, as it was drawn; a straight edge a cut took part
            // of is read by its stretches (below).
            let along = |g: &Seg2, line: &Straight| matches!(g, Seg2::Line { .. }) && line.on(g.start()) && line.on(g.end());
            let whole = match (&straight, loops.get(li)) {
                (Some(line), Some(l)) => portion(&l.segs, s, e).iter().all(|(g, _)| along(g, line)),
                _ => true,
            };
            if whole {
                on.get_mut(li).ok_or_else(lost)?.push((s, e, side.joint, side.cut.clone()));
                continue;
            }
        }
        let Some(line) = straight else {
            return Err(lost());
        };
        let mut any = false;
        for (li, l) in loops.iter().enumerate() {
            let runs = stretches_along(l, &line);
            any |= !runs.is_empty();
            on.get_mut(li).ok_or_else(lost)?.extend(runs.into_iter().map(|(s, e, cut)| (s, e, side.joint, vec![cut])));
        }
        if !any {
            return Err(lost());
        }
    }
    let mut out = flat.clone();
    for (li, rips) in on.iter_mut().enumerate() {
        let (Some(lp), Some(from)) = (loops.get(li), flat.origins.get(li)) else {
            continue;
        };
        if rips.is_empty() {
            continue;
        }
        rips.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut stretches: Vec<Stretch> = Vec::new();
        for (i, (_, e, joint, cut)) in rips.iter().enumerate() {
            stretches.push(cut.iter().map(|c| (*c, EdgeFrom::Rip(*joint))).collect());
            let next = rips.get((i + 1).checked_rem(rips.len()).unwrap_or(0)).map_or(*e, |r| r.0);
            let rest = portion(&lp.segs, *e, next);
            stretches.push(rest.into_iter().map(|(seg, k)| (seg, from.get(k).copied().unwrap_or(EdgeFrom::Own(k)))).collect());
        }
        stretches.retain(|s| !s.is_empty());
        let count = stretches.len();
        for i in 0..count {
            let next = (i + 1).checked_rem(count).unwrap_or(0);
            if next == i {
                continue;
            }
            let mut b = stretches.get_mut(next).map(std::mem::take).unwrap_or_default();
            if let Some(a) = stretches.get_mut(i) {
                join(a, &mut b, far, count == 2);
            }
            if let Some(slot) = stretches.get_mut(next) {
                *slot = b;
            }
        }
        // An edge the joins trimmed to a hair (a rip's new edge meeting a step its own cut was
        // drawn for) goes, the lines beside it closed up on each other.
        let hair = RIP_TOL * 10.0;
        let mut edges: Stretch = stretches.into_iter().flatten().filter(|(s, _)| s.length() > hair).collect();
        let count = edges.len();
        for i in 0..count {
            let Some(end) = edges.get(i).map(|e| e.0.end()) else {
                continue;
            };
            if let Some((Seg2::Line { a, .. }, _)) = edges.get_mut((i + 1).checked_rem(count).unwrap_or(0))
                && a.dist(end) <= hair
            {
                *a = end;
            }
        }
        edges.retain(|(s, _)| s.length() > hair);
        let new = Loop2 { segs: edges.iter().map(|e| e.0).collect() };
        if li == 0 {
            out.region.outer = new;
        } else if let Some(h) = out.region.holes.get_mut(li - 1) {
            *h = new;
        }
        if let Some(o) = out.origins.get_mut(li) {
            *o = edges.iter().map(|e| e.1).collect();
        }
    }
    Ok(out)
}

/// Where `p` lies on a loop, within `tol`: its segment's place in the loop plus the parameter
/// along it, so that places compare along the loop.
fn place_on(segs: &[Seg2], p: Vec2, tol: f64) -> Option<f64> {
    let mut best: Option<(f64, f64)> = None;
    for (k, s) in segs.iter().enumerate() {
        let t = s.closest_param(p);
        let d = s.point_at(t).dist(p);
        if d <= tol && best.is_none_or(|b| d < b.1) {
            best = Some((k as f64 + t, d));
        }
    }
    best.map(|b| b.0)
}

/// The stretch of a loop from place `from` to place `to` the way it runs (see [`place_on`]), each
/// piece with the index of the segment it is of; nothing where they are one place.
fn portion(segs: &[Seg2], from: f64, to: f64) -> Vec<(Seg2, usize)> {
    let n = segs.len();
    let total = n as f64;
    let snap = |x: f64| {
        if (x - x.round()).abs() < 1e-9 { x.round() } else { x }
    };
    let (from, mut to) = (snap(from).rem_euclid(total), snap(to).rem_euclid(total));
    if (to - from).abs() < 1e-9 {
        return Vec::new();
    }
    if to < from {
        to += total;
    }
    let mut out = Vec::new();
    let mut x = from;
    while to - x > 1e-9 {
        let k = x.floor();
        let end = (k + 1.0).min(to);
        let i = (k as usize).checked_rem(n).unwrap_or(0);
        if let Some(s) = segs.get(i) {
            let piece = part(s, x - k, end - k);
            if piece.length() > 0.0 {
                out.push((piece, i));
            }
        }
        x = end;
    }
    out
}

/// The part of `s` from parameter `t0` to `t1`.
fn part(s: &Seg2, t0: f64, t1: f64) -> Seg2 {
    if let Seg2::Line { .. } = s {
        return Seg2::Line { a: s.point_at(t0), b: s.point_at(t1) };
    }
    let right = if t0 > 0.0 { s.split_at(t0).1 } else { *s };
    let t = if t0 < 1.0 { (t1 - t0) / (1.0 - t0) } else { 1.0 };
    if t >= 1.0 { right } else { right.split_at(t.max(0.0)).0 }
}

/// Joins the stretch `a` to the stretch `b` after it (see [`cut_by_rips`]). An edge the join adds
/// is the rip's that made the corner: `a`'s where both are rips' and it carries `a` on. `twice`
/// where `b` runs on round the loop to `a` again, so that the two are joined at both their ends.
fn join(a: &mut Stretch, b: &mut Stretch, far: f64, twice: bool) {
    let (Some(&(last, from_a)), Some(&(first, from_b))) = (a.last(), b.first()) else {
        return;
    };
    let (pa, pb) = (last.end(), first.start());
    if pa.dist(pb) <= ON_OUTLINE {
        return;
    }
    let made = |x: EdgeFrom, y: EdgeFrom| if matches!(x, EdgeFrom::Rip(_)) { x } else { y };
    let gap = pa.dist(pb);
    // The crossing nearest the corner within `limit` gaps of it, and not where either stretch
    // meets the stretch on its far side.
    let (a_far, b_far) = (a.first().map_or(pa, |e| e.0.start()), b.last().map_or(pb, |e| e.0.end()));
    let nearest = |found: Vec<(usize, f64, usize, f64, Vec2)>, limit: f64| {
        found
            .into_iter()
            .filter(|c| c.4.dist(pa) <= limit * gap && c.4.dist(pb) <= limit * gap)
            .filter(|c| c.4.dist(a_far) > ON_OUTLINE && c.4.dist(b_far) > ON_OUTLINE)
            .min_by(|p, q| (p.4.dist(pa) + p.4.dist(pb)).total_cmp(&(q.4.dist(pa) + q.4.dist(pb))))
    };
    let segs = |s: &Stretch| s.iter().map(|e| e.0).collect::<Vec<Seg2>>();
    // Where they cross. Two stretches joined at both their ends may cross at each, and a crossing
    // nearer the far ends than this corner is the join's there, whichever join is made first: a
    // rip's new edge that starts outside its panel (where the panel's edge crosses the rip's lap
    // short of the rip's end, as the top of a wall that reaches a little past a slanted rip does)
    // crosses the stretch after it near its start.
    let here = |c: &(usize, f64, usize, f64, Vec2)| !twice || c.4.dist(pa) + c.4.dist(pb) <= c.4.dist(a_far) + c.4.dist(b_far);
    if let Some((ia, u, ib, v, _)) = nearest(crossings(&segs(a), &segs(b)).into_iter().filter(here).collect(), CROSSING_LIMIT) {
        trim_end(a, ia, u);
        trim_start(b, ib, v);
        return;
    }
    let (Some(ta), Some(tb)) = (last.end_tangent().normalized(), first.start_tangent().normalized()) else {
        a.push((Seg2::Line { a: pa, b: pb }, made(from_a, from_b)));
        return;
    };
    // `a` carried on to `b`'s first edge.
    if let Some((_, _, _, v, x)) = nearest(crossings(&[Seg2::Line { a: pa, b: pa + ta * far }], &[first]), MITER_LIMIT) {
        a.push((Seg2::Line { a: pa, b: x }, made(from_a, from_b)));
        trim_start(b, 0, v);
        return;
    }
    // `b` carried back to `a`'s last edge.
    if let Some((_, u, _, _, x)) = nearest(crossings(&[last], &[Seg2::Line { a: pb - tb * far, b: pb }]), MITER_LIMIT) {
        trim_end(a, a.len() - 1, u);
        push_front(b, (Seg2::Line { a: x, b: pb }, made(from_b, from_a)));
        return;
    }
    // Both carried on, to where they meet; else a step across.
    let across = ta.cross(tb);
    if across.abs() > 1e-12 {
        let (u, v) = ((pb - pa).cross(tb) / across, (pb - pa).cross(ta) / across);
        if u > 0.0 && v > 0.0 && u <= MITER_LIMIT * gap && v <= MITER_LIMIT * gap {
            let x = pa + ta * u;
            a.push((Seg2::Line { a: pa, b: x }, made(from_a, from_b)));
            push_front(b, (Seg2::Line { a: x, b: pb }, made(from_b, from_a)));
            return;
        }
    }
    a.push((Seg2::Line { a: pa, b: pb }, made(from_a, from_b)));
}

/// `a` ending at parameter `u` of its edge `ia`.
fn trim_end(a: &mut Stretch, ia: usize, u: f64) {
    a.truncate(ia + 1);
    if let Some(last) = a.last_mut() {
        last.0 = part(&last.0, 0.0, u);
        if last.0.length() <= ON_OUTLINE * 1e-3 {
            a.pop();
        }
    }
}

/// `b` starting at parameter `v` of its edge `ib`.
fn trim_start(b: &mut Stretch, ib: usize, v: f64) {
    *b = b.iter().skip(ib).copied().collect();
    if let Some(first) = b.first_mut() {
        first.0 = part(&first.0, v, 1.0);
        if first.0.length() <= ON_OUTLINE * 1e-3 {
            *b = b.iter().skip(1).copied().collect();
        }
    }
}

/// `b` with `edge` put before its first edge.
fn push_front(b: &mut Stretch, edge: (Seg2, EdgeFrom)) {
    let mut out = vec![edge];
    out.append(b);
    *b = out;
}

/// Where the edges of `a` cross those of `b`: each crossing's edge and parameter on either, and
/// its point. Every place two edges meet is found on the edges themselves ([`meetings`]: two
/// lines in closed form, a line and a curve by the roots of the curve's distance from the line,
/// two curves by halving them until their hulls part), followed onto the edges by Newton's
/// method, and kept once where the edges meet there within [`ON_OUTLINE`].
pub fn crossings(a: &[Seg2], b: &[Seg2]) -> Vec<(usize, f64, usize, f64, Vec2)> {
    // Two edges are kept only where they meet within `ON_OUTLINE`, so a pair whose boxes lie
    // further apart than that (the sweep grows them by more) cannot be: `prune` only pre-filters,
    // and keeps the full loop's order. Past a few pairs, or with a segment it cannot bound, the
    // full loop runs.
    let pairs = if a.len().saturating_mul(b.len()) <= 4 {
        None
    } else {
        let (ba, bb): (Vec<_>, Vec<_>) = (a.iter().map(prune::seg_box).collect(), b.iter().map(prune::seg_box).collect());
        prune::candidates(&ba, &bb, 2.0 * ON_OUTLINE)
    };
    crossings_of(a, b, &pairs.unwrap_or_else(|| prune::all_pairs(a.len(), b.len())))
}

/// [`crossings`] over the pairs `(ia, ib)` of edges given, in the order they are read.
fn crossings_of(a: &[Seg2], b: &[Seg2], pairs: &[(usize, usize)]) -> Vec<(usize, f64, usize, f64, Vec2)> {
    let mut out: Vec<(usize, f64, usize, f64, Vec2)> = Vec::new();
    for &(ia, ib) in pairs {
        let (Some(sa), Some(sb)) = (a.get(ia), b.get(ib)) else {
            continue;
        };
        #[cfg(test)]
        prune::count::pair();
        for (mut u, mut v) in meetings(sa, sb) {
            // Onto the edges themselves: Newton on a(u) = b(v).
            for _ in 0..20 {
                let f = sa.point_at(u) - sb.point_at(v);
                let (du, dv) = (sa.derivative(u), sb.derivative(v));
                let det = du.cross(-dv);
                if f.len() <= 1e-13 || det.abs() <= 1e-300 {
                    break;
                }
                let (step_u, step_v) = ((-f).cross(-dv) / det, du.cross(-f) / det);
                (u, v) = ((u + step_u).clamp(0.0, 1.0), (v + step_v).clamp(0.0, 1.0));
            }
            let x = sa.point_at(u);
            let fresh = out.iter().all(|c| c.4.dist(x) > ON_OUTLINE);
            if x.dist(sb.point_at(v)) <= ON_OUTLINE && fresh {
                out.push((ia, u, ib, v, x));
            }
        }
    }
    out
}

/// Where segments `sa` and `sb` cross or touch: pairs of their parameters, every one found. Two
/// lines meet where their equations say, a hair past their ends taken onto them. A line meets a
/// curve where the curve's distance from the line's own line is zero: on each of the curve's
/// spans ([`spans`]) that distance, times the span's weight, is the Bernstein polynomial on its
/// control points' distances, whose roots [`roots`] isolates; each is kept where it lies on the
/// line between its ends (a hair past them taken onto them). Two curves meet where pieces of
/// their spans that their hulls cannot keep apart grow too small to tell apart
/// ([`span_crossings`]).
fn meetings(sa: &Seg2, sb: &Seg2) -> Vec<(f64, f64)> {
    #[cfg(test)]
    prune::count::meeting();
    let on = |r: f64| (-1e-9..=1.0 + 1e-9).contains(&r).then(|| r.clamp(0.0, 1.0));
    match (*sa, *sb) {
        (Seg2::Line { a: p0, b: p1 }, Seg2::Line { a: q0, b: q1 }) => {
            let (d1, d2) = (p1 - p0, q1 - q0);
            let den = d1.cross(d2);
            if den.abs() <= 1e-15 * d1.len() * d2.len() {
                return Vec::new();
            }
            let (s, r) = ((q0 - p0).cross(d2) / den, (q0 - p0).cross(d1) / den);
            on(s).zip(on(r)).into_iter().collect()
        }
        (Seg2::Line { a, b }, _) => line_meetings(a, b, sb).into_iter().filter_map(|(r, v)| Some((on(r)?, v))).collect(),
        (_, Seg2::Line { a, b }) => line_meetings(a, b, sa).into_iter().filter_map(|(r, u)| Some((u, on(r)?))).collect(),
        _ => {
            let (ka, kb) = (spans(sa), spans(sb));
            let size = |h: &[f64; 3]| (h[0] / h[2]).abs().max((h[1] / h[2]).abs());
            let scale = ka.iter().chain(&kb).flatten().filter(|h| h[2] > 0.0).map(size).fold(1.0, f64::max);
            let mut out = Vec::new();
            for (i, ca) in ka.iter().enumerate() {
                for (k, cb) in kb.iter().enumerate() {
                    for (x, y) in span_crossings(ca, cb, scale) {
                        if let (Some(pa), Some(pb)) = (span_point(ca, x), span_point(cb, y)) {
                            out.push((seg_param(sa, i, x, pa), seg_param(sb, k, y, pb)));
                        }
                    }
                }
            }
            out
        }
    }
}

/// Where the line from `a` to `b` meets curve `s` (see [`meetings`]): each place's parameter
/// on the line's own line and on `s`.
fn line_meetings(a: Vec2, b: Vec2, s: &Seg2) -> Vec<(f64, f64)> {
    let d = b - a;
    let len2 = d.len2();
    if !(len2 > 0.0) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (k, c) in spans(s).iter().enumerate() {
        // Each control point's distance from the line times its weight and the line's length.
        let g: Vec<f64> = c.iter().map(|h| d.cross(Vec2::new(h[0] - a.x * h[2], h[1] - a.y * h[2]))).collect();
        let size = d.len() * c.iter().map(|h| h[0].abs() + h[1].abs() + (a.x.abs() + a.y.abs()) * h[2].abs()).fold(0.0, f64::max);
        for x in roots(&g, size) {
            if let Some(p) = span_point(c, x) {
                out.push(((p - a).dot(d) / len2, seg_param(s, k, x, p)));
            }
        }
    }
    out
}

/// A segment's Bézier spans as homogeneous points `(x·w, y·w, w)`, in the order it runs
/// (the kernel's: an arc's are rational quadratics of at most a quarter turn each). A segment
/// the kernel's profile cannot read (an arc past two turns, a Bézier of no degree) has none, and
/// meets nothing.
fn spans(s: &Seg2) -> Vec<Vec<[f64; 3]>> {
    seg_spans(s).unwrap_or_default()
}

/// The parameter on `s` of its point `at`, `x` along its span `k` (see [`spans`]): the span's own
/// where `s` is one span; an arc's from the angle of `at` round its center, within its `k`-th
/// piece of at most a quarter turn.
fn seg_param(s: &Seg2, k: usize, x: f64, at: Vec2) -> f64 {
    match *s {
        Seg2::Arc { center, start, sweep, .. } => {
            let n = (sweep.abs() / FRAC_PI_2).ceil().clamp(1.0, 8.0);
            let step = sweep / n;
            let turn = (at - center).angle() - (start + step * k as f64);
            let turn = turn - TAU * (turn / TAU).round();
            ((k as f64 + turn / step) / n).clamp(0.0, 1.0)
        }
        _ => x,
    }
}

/// The point at `x` of a span of homogeneous points (see [`spans`]).
fn span_point(c: &[[f64; 3]], x: f64) -> Option<Vec2> {
    let [hx, hy, w] = *split(c, |p, q| Vec3::from(p).lerp(Vec3::from(q), x).into()).0.last()?;
    (w > 0.0).then(|| Vec2::new(hx / w, hy / w))
}

/// A Bézier's control points (or a Bernstein polynomial's coefficients) split by de Casteljau,
/// `lerp(p, q)` the point the split's way from `p` to `q`: the control points of the part before
/// the split and of the part after it, the point at the split last of the one and first of the
/// other.
fn split<T: Copy>(c: &[T], lerp: impl Fn(T, T) -> T) -> (Vec<T>, Vec<T>) {
    let mut q = c.to_vec();
    let (mut before, mut after) = (Vec::new(), Vec::new());
    while let (Some(&first), Some(&last)) = (q.first(), q.last()) {
        before.push(first);
        after.push(last);
        q = q.iter().zip(q.iter().skip(1)).map(|(p, r)| lerp(*p, *r)).collect();
    }
    after.reverse();
    (before, after)
}

/// Where the Bernstein polynomial with coefficients `b` on [0, 1] is zero, in order, every root
/// isolated by the coefficients themselves: on any piece the polynomial lies between their least
/// and greatest, and has no more roots inside it than they change sign, with as many of the same
/// parity (Descartes' rule for the Bernstein basis). A piece whose coefficients keep one sign
/// holds none; one whose coefficients change sign once holds one, found by bisection to rounding;
/// an end whose coefficient is zero is one; a piece whose coefficients are all zero to rounding of
/// `size` (the size of the terms they were worked from) is zero along it, and its ends are given;
/// any other piece is halved (de Casteljau). A piece halved [`ROOT_HALVINGS`] times, or past
/// [`ROOT_PIECES`] halvings in all, holds roots within rounding of each other (where a curve
/// touches a line, a double root): its middle is given.
fn roots(b: &[f64], size: f64) -> Vec<f64> {
    let zero = ROUNDING * size;
    let mut out = Vec::new();
    let mut todo = vec![(b.to_vec(), 0.0, 1.0, 0u32)];
    let mut halved = 0usize;
    while let Some((c, lo, hi, depth)) = todo.pop() {
        let (Some(&first), Some(&last)) = (c.first(), c.last()) else {
            continue;
        };
        if !c.iter().all(|x| x.is_finite()) {
            continue;
        }
        if c.iter().all(|x| x.abs() <= zero) {
            out.extend([lo, hi]);
            continue;
        }
        if first == 0.0 {
            out.push(lo);
        }
        if last == 0.0 {
            out.push(hi);
        }
        let signs: Vec<bool> = c.iter().filter(|x| **x != 0.0).map(|x| *x > 0.0).collect();
        let changes = signs.windows(2).filter(|w| w.first() != w.get(1)).count();
        if changes == 0 {
            continue;
        }
        if changes == 1 && first != 0.0 && last != 0.0 {
            out.push(lo + (hi - lo) * bisect(&c));
            continue;
        }
        halved += 1;
        if depth >= ROOT_HALVINGS || halved > ROOT_PIECES {
            out.push(0.5 * (lo + hi));
            continue;
        }
        let mid = 0.5 * (lo + hi);
        let (left, right) = split(&c, |p, q| 0.5 * (p + q));
        todo.push((right, mid, hi, depth + 1));
        todo.push((left, lo, mid, depth + 1));
    }
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}

/// The root inside (0, 1) of a Bernstein polynomial whose coefficients change sign once, its end
/// coefficients of opposite signs: by bisection, to rounding.
fn bisect(c: &[f64]) -> f64 {
    let rising = c.first().is_some_and(|x| *x < 0.0);
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for _ in 0..ROOT_BISECTIONS {
        let mid = 0.5 * (lo + hi);
        if !(lo < mid && mid < hi) {
            break;
        }
        let Some(&f) = split(c, |p, q| p + (q - p) * mid).0.last() else {
            break;
        };
        if f == 0.0 {
            return mid;
        }
        if (f < 0.0) == rising {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

/// Where spans `a` and `b` (homogeneous points, their weights above 0; see [`spans`]) cross or
/// touch: pairs of their parameters. A span lies within the hull of its control points, so two
/// pieces of them are apart where their boxes are, or where one lies wholly to one side of the
/// band the other's control points take up across the other's chord ([`apart`]). Pieces that
/// are not apart are halved, the larger first, until both are within [`CROSSING_FINE`] of the
/// curves' size (`scale`): their middles are where the spans meet. Past [`CROSSING_PAIRS`] pairs
/// in all (curves that run along each other, which meet along a stretch, not at points) each
/// pair still to look at gives its middles.
fn span_crossings(a: &[[f64; 3]], b: &[[f64; 3]], scale: f64) -> Vec<(f64, f64)> {
    let fine = CROSSING_FINE * scale;
    let margin = ROUNDING * scale;
    let points = |c: &[[f64; 3]]| c.iter().map(|h| (h[2] > 0.0).then(|| Vec2::new(h[0] / h[2], h[1] / h[2]))).collect::<Option<Vec<Vec2>>>();
    let mid = |r: [f64; 2]| 0.5 * (r[0] + r[1]);
    let half = |p: [f64; 3], q: [f64; 3]| -> [f64; 3] { Vec3::from(p).lerp(Vec3::from(q), 0.5).into() };
    let mut out = Vec::new();
    let mut todo = vec![(a.to_vec(), [0.0, 1.0], b.to_vec(), [0.0, 1.0])];
    let mut looked = 0usize;
    while let Some((pa, ra, pb, rb)) = todo.pop() {
        let (Some(qa), Some(qb)) = (points(&pa), points(&pb)) else {
            continue;
        };
        if apart(&qa, &qb, margin) || apart(&qb, &qa, margin) {
            continue;
        }
        let (sa, sb) = (qa.iter().copied().collect::<Box2>().diagonal(), qb.iter().copied().collect::<Box2>().diagonal());
        looked += 1;
        if (sa <= fine && sb <= fine) || looked > CROSSING_PAIRS {
            out.push((mid(ra), mid(rb)));
            continue;
        }
        if sa >= sb {
            let (before, after) = split(&pa, half);
            todo.push((after, [mid(ra), ra[1]], pb.clone(), rb));
            todo.push((before, [ra[0], mid(ra)], pb, rb));
        } else {
            let (before, after) = split(&pb, half);
            todo.push((pa.clone(), ra, after, [mid(rb), rb[1]]));
            todo.push((pa, ra, before, [rb[0], mid(rb)]));
        }
    }
    out
}

/// Whether the piece of a curve whose control points are `qb` lies apart from the one whose
/// control points are `qa`, as their hulls show: their boxes apart, or every point of `qb` past
/// the band the points of `qa` take up across the chord of `qa` (from its first point to its
/// last), on one side. `margin` (mm) allows for the rounding of the points.
fn apart(qa: &[Vec2], qb: &[Vec2], margin: f64) -> bool {
    let (Some(&s), Some(&e)) = (qa.first(), qa.last()) else {
        return true;
    };
    if !qa.iter().copied().collect::<Box2>().inflated(margin).meets(&qb.iter().copied().collect::<Box2>()) {
        return true;
    }
    let Some(across) = (e - s).normalized().map(|v| v.perp()) else {
        return false;
    };
    let side = |p: &Vec2| (*p - s).dot(across);
    let (lo, hi) = qa.iter().map(side).fold((0.0f64, 0.0f64), |(lo, hi), x| (lo.min(x), hi.max(x)));
    qb.iter().all(|p| side(p) > hi + margin) || qb.iter().all(|p| side(p) < lo - margin)
}

/// A curve through `points` in order: a line where they lie on one, else a clamped cubic spline
/// through every one of them, joined with no change of curvature. Points that end where they start
/// (a closed edge's) have the spline too, with the corner they close in; empty only for points
/// that are all in one place.
pub fn curve_through(points: &[Vec2]) -> Vec<Seg2> {
    let (Some(&a), Some(&b)) = (points.first(), points.last()) else {
        return Vec::new();
    };
    match (b - a).normalized() {
        Some(d) if points.iter().all(|p| (*p - a).cross(d).abs() <= RIP_TOL) => return vec![Seg2::Line { a, b }],
        None if points.iter().all(|p| p.dist(a) <= RIP_TOL) => return Vec::new(),
        _ => {}
    }
    let n = points.len();
    // Its way at its ends to second order: (-3 p0 + 4 p1 - p2) / 2, and the same from the end.
    // Two points have no third from either end.
    let back = |k: usize| n.checked_sub(k).and_then(|i| points.get(i));
    let (start, end) = match (points.get(1), points.get(2), back(2), back(3)) {
        (Some(p1), Some(p2), Some(q1), Some(q2)) if n > 2 => ((*p1 * 4.0 - a * 3.0 - *p2) * 0.5, (b * 3.0 - *q1 * 4.0 + *q2) * 0.5),
        _ => (b - a, b - a),
    };
    let rates = clamped_rates(points, 1.0, start, end);
    points
        .windows(2)
        .zip(rates.windows(2))
        .filter_map(|(p, m)| match (p, m) {
            ([p0, p1], [m0, m1]) => Some(Seg2::Cubic { p0: *p0, p1: *p0 + *m0 * (1.0 / 3.0), p2: *p1 - *m1 * (1.0 / 3.0), p3: *p1 }),
            _ => None,
        })
        .collect()
}

/// The band a bend takes from one of its panels, in the flat: the metal between the bend's two
/// ends, from the panel's tangent line to a thickness past its anchor.
struct TakenBand {
    joint: usize,
    panel: usize,
    /// Counter-clockwise.
    corners: [Vec2; 4],
}

/// How far a panel's band runs across the joint from its tangent line: across its anchor, and a
/// thickness past it so that an edge lying on the anchor leaves no sliver.
fn band_depth(sheet: &Sheet, bend: &Bend) -> f64 {
    bend.setback(sheet.thickness) + sheet.thickness.max(REACH_TOL)
}

/// The bands the bend `joint` takes from its two panels, each end square across the joint where
/// the zone ends on that panel's tangent line. None for a joint that is no bend.
fn taken_bands(sheet: &Sheet, j: usize, joint: &Joint, frame: &JointFrame) -> Vec<TakenBand> {
    let JointKind::Bend(bend) = &joint.kind else { return Vec::new() };
    let (width, setback, depth) = (bend.allowance(sheet.thickness, sheet.k_factor), bend.setback(sheet.thickness), band_depth(sheet, bend));
    let far_line = width - setback;
    // `toward_b` lies to the right of `along`, so each loop starts on its line further that way.
    let band = |panel, (u0, u1): (f64, f64), hi: f64| TakenBand {
        joint: j,
        panel,
        corners: [frame.at(u0, hi), frame.at(u1, hi), frame.at(u1, hi - depth), frame.at(u0, hi - depth)],
    };
    vec![band(joint.a.panel, bend.ends.near, depth - setback), band(joint.b.panel, bend.ends.far, far_line)]
}

/// Whether all that the panel `region` has past a bend's end, in the bend's band there, lies in
/// the bands other bends take from it (`others`): the strip a flange's edge moved out by, beside
/// this bend at a wide corner. Those bends take that metal, so the panel does not run on past the
/// end. The band past the end is where `(p - point)·way >= 0` for each of `within`. An outline with
/// a curve other than an arc is not told (`false`).
fn past_is_taken(region: &Region2, within: [(Vec2, Vec2); 3], others: &[&TakenBand]) -> bool {
    if others.is_empty() || region.outer.segs.iter().any(|s| !matches!(s, Seg2::Line { .. } | Seg2::Arc { .. })) {
        return false;
    }
    let past = within.iter().fold(region.outer.clone(), |l, &(p, way)| clip_half_plane(&l, p, -way));
    let mut left = vec![past];
    for band in others {
        left = left.iter().flat_map(|l| outside_convex(l, &band.corners, 2.0 * EDGE_TOL)).collect();
    }
    left.iter().all(|l| l.segs.is_empty())
}

/// Whether two bends in the panel `region` need a relief to part them. They do where they take some
/// of the same metal or one's end lies along the other, for more than [`CONTACT_REACH`], as where
/// both start inside the edges of a square corner; and where one stops a hair short of the line the
/// other runs along, which leaves a step in the outline too small to sew. Bends that only meet at
/// the corner's point need none.
fn need_parting(region: &Region2, a: &TakenBand, b: &TakenBand) -> bool {
    let hair = |of: &TakenBand, by: &TakenBand| {
        // The two sides that run along the joint.
        let [p, q, r, s] = by.corners;
        [(p, q), (r, s)]
            .into_iter()
            .flat_map(|(from, to)| distances_off_line(&of.corners, from, to))
            .any(|off| off > EDGE_TOL && off <= 2.0 * CONTACT_GAP)
    };
    if hair(a, b) || hair(b, a) {
        return true;
    }
    let both = inside_convex(&inside_convex(&region.outer, &a.corners, CONTACT_GAP), &b.corners, CONTACT_GAP);
    let bounds: Box2 = both.segs.iter().flat_map(|s| extremes(s, &[Vec2::X, Vec2::Y])).collect();
    !both.segs.is_empty() && bounds.size().len() > CONTACT_REACH
}

/// The bend's zone, and what each panel loses to it. `taken` has the bands every bend of the sheet
/// takes from its panels.
fn add_zone(
    out: &mut Development,
    sheet: &Sheet,
    j: usize,
    joint: &Joint,
    taken: &[TakenBand],
    frame: &JointFrame,
    placed: (&Rigid2, &Rigid2),
) -> Result<(), Refusal> {
    let JointKind::Bend(bend) = &joint.kind else { return Ok(()) };
    let width = bend.allowance(sheet.thickness, sheet.k_factor);
    let setback = bend.setback(sheet.thickness);
    // Across the joint, from the `a` anchor: the `a` panel's tangent line, then the zone, then
    // the `b` panel's tangent line.
    let (near_line, far_line) = (-setback, width - setback);
    let (near, far) = (bend.ends.near, bend.ends.far);
    if width > 0.0 && (near.1 > near.0 || far.1 > far.0) {
        let (n0, n1, f0, f1) = (frame.at(near.0, near_line), frame.at(near.1, near_line), frame.at(far.0, far_line), frame.at(far.1, far_line));
        // Each end straight across, or torn along the curve it follows; the loop runs along the
        // `a` side, up the end, back along the `b` side and down the start. A torn end that no
        // spline of the most spans keeps within its tolerance of its curve is refused, never laid
        // out off the curve.
        let stray = || Refusal::Joint { joint: j, why: JointRefusal::TornEnd };
        let end = |relief: &Relief, (from, to): (f64, f64)| match *relief {
            Relief::Tear { normal, offset } => torn(sheet, bend, frame, (normal, offset), (from, to)).ok_or_else(stray),
            Relief::Outline => outline_end(sheet, joint, bend, frame, placed, (from, to)).map_err(|why| Refusal::Joint { joint: j, why }),
            _ => Ok(vec![Seg2::Line { a: frame.at(from, near_line), b: frame.at(to, far_line) }]),
        };
        let mut segs = vec![Seg2::Line { a: n0, b: n1 }];
        segs.extend(end(&bend.relief.1, (near.1, far.1))?);
        segs.push(Seg2::Line { a: f1, b: f0 });
        segs.extend(end(&bend.relief.0, (near.0, far.0))?.iter().rev().map(Seg2::reversed));
        // What the panels' outlines leave out under the bend, carried into the zone: only what
        // lies along the joint within the zone's own span can reach it.
        let cuts = match BendMap::of(sheet, bend) {
            Some(map) => {
                let span = segs
                    .iter()
                    .flat_map(|s| extremes(s, &[frame.along]))
                    .map(|q| frame.coords(q).0)
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| (lo.min(x), hi.max(x)));
                let why = |why| Refusal::Joint { joint: j, why };
                let mut cuts = under(sheet, joint.a.panel, placed.0, frame, &map, false, span).map_err(why)?;
                cuts.extend(under(sheet, joint.b.panel, placed.1, frame, &map, true, span).map_err(why)?);
                cuts
            }
            None => Vec::new(),
        };
        out.zones.push(Zone {
            joint: j,
            region: Region2 { outer: Loop2 { segs }.ccw(), holes: Vec::new() },
            near: [n0, n1],
            far: [f0, f1],
            panels: [joint.a.panel, joint.b.panel],
            cuts,
        });
    }
    let depth = band_depth(sheet, bend);
    let bands = [(joint.a.panel, placed.0, near, near_line, depth, bend.tails.0), (joint.b.panel, placed.1, far, far_line, -depth, bend.tails.1)];
    // Where each end of the zone lies across the joint: on the line from its end on the `a`
    // panel's tangent line to its end on the `b` panel's, carried on across both bands (an end
    // that follows a slanted outline is slanted).
    let end_at = |e: usize, across: f64| {
        let (n, f) = if e == 0 { (near.0, far.0) } else { (near.1, far.1) };
        if far_line - near_line > 1e-12 { n + (f - n) * (across - near_line) / (far_line - near_line) } else { n }
    };
    let relieved = |r: &Relief| matches!(r, Relief::Notch | Relief::Outline | Relief::Taper | Relief::Lean { .. } | Relief::Tear { .. });
    // A panel that runs on past an end by less than the bend relief's width keeps none of it in
    // its band: left, it would lie against the zone's end, face on face. Only what a relief left
    // stays, where a cut took the panel beyond it and the relief with it: the bend keeps that.
    let narrow = |r: &Relief, run_on: f64| match *r {
        Relief::Slot { width, .. } | Relief::Obround { width, .. } => width > 0.0 && run_on < width + EDGE_TOL,
        _ => false,
    };
    for (side_no, (panel, place, (u0, u1), line, depth, tail)) in bands.into_iter().enumerate() {
        let keeps = bend.keeps_overhang.get(side_no).copied().unwrap_or_default();
        let goes = |end: usize, r: &Relief, run_on: f64| narrow(r, run_on) && !keeps.get(end).copied().unwrap_or_default();
        // The band's ends run on past the panel wherever nothing of the panel lies beyond them
        // in the band: always for a trimmed tail, which goes the same way, and for a kept one
        // where the panel ends with the zone. Either way the cut is the same, and an end left
        // on the panel's own edge would be a rounding away from it, for the planar booleans to
        // trip on.
        let reach = panel_reach(sheet, panel)?;
        let (region, region_place) = match out.panels.get(panel).and_then(Option::as_ref) {
            Some(flat) => (&flat.region, &Rigid2::IDENTITY),
            None => (&sheet.panels.get(panel).ok_or(Refusal::NoPanel(panel))?.region, place),
        };
        let sign = depth.signum();
        let extent = if tail == Tail::Keep { band_extent(region, region_place, frame, line, depth, 0.0) } else { None };
        // Material in the band past an end (and its bend relief slot) only stays attached to the
        // panel if the post-rip panel also reaches past it beyond the full relief footprint (both
        // width and depth); otherwise keeping it and cutting the slot severs a loose triangular
        // corner (#34871). A strip with an end of its own, or what a later cut left there, is not the
        // bend's to trim (#37295).
        let far_outside = band_extent(region, region_place, frame, line + depth + sign * 2.0 * EDGE_TOL, 0.0, 0.0);
        let kept_end = |out_dir: f64| if out_dir < 0.0 { keeps[0] } else { keeps[1] };
        let origins = out.panels.get(panel).and_then(Option::as_ref).and_then(|flat| flat.origins.first()).map(Vec::as_slice).unwrap_or_default();
        // The bend ends at `u`, and its relief's slot `width` past it.
        let overhang = |width: f64, u: f64, out_dir: f64, slot_depth: f64| {
            let inner = line - sign * (slot_depth + 2.0 * EDGE_TOL);
            Overhang::of(region, origins, region_place, frame, (inner, line + depth), line, u + width * out_dir, out_dir)
        };
        // Whether all the panel has in the band past the end at `u` is the strip another flange's edge
        // moved out by, beside this bend at a wide corner: that flange's bend takes it, so the panel
        // does not run on there (#34074).
        let others: Vec<&TakenBand> = taken.iter().filter(|x| x.joint != j && x.panel == panel).collect();
        let past_taken = |u: f64, out_dir: f64| {
            let (from, to) = (line + sign * 2.0 * EDGE_TOL, line + depth - sign * 2.0 * EDGE_TOL);
            let within = [
                (frame.at(u + out_dir * EDGE_TOL, line), frame.along * out_dir),
                (frame.at(u, from), frame.toward_b * sign),
                (frame.at(u, to), frame.toward_b * -sign),
            ];
            let region = region_place.region(region);
            // Bends too close there keep the relief that parts them: without it their faces touch,
            // and the body does not sew.
            let own = taken.iter().find(|x| x.joint == j && x.panel == panel);
            let close = || own.is_some_and(|own| others.iter().any(|x| need_parting(&region, own, x)));
            !kept_end(out_dir) && past_is_taken(&region, within, &others) && !close()
        };
        let supported = |r: &Relief, u: f64, out_dir: f64| {
            let (w, slot_depth) = match *r {
                Relief::Slot { width, depth: d } | Relief::Obround { width, depth: d } if width > 0.0 => (width, d.max(0.0)),
                _ => (0.0, 0.0),
            };
            let kept = band_extent(region, region_place, frame, line - sign * (slot_depth + 2.0 * EDGE_TOL), 0.0, 0.0);
            let outside = match (kept, far_outside) {
                (Some((a0, a1)), Some((b0, b1))) => Some((a0.min(b0), a1.max(b1))),
                (Some(x), None) | (None, Some(x)) => Some(x),
                (None, None) => None,
            };
            kept_end(out_dir)
                || overhang(w, u, out_dir, slot_depth).strip
                || outside.is_some_and(|(klo, khi)| if out_dir < 0.0 { klo < u - w - EDGE_TOL } else { khi > u + w + EDGE_TOL })
        };
        let (other, beyond) = if depth > 0.0 { (joint.b.panel, far_line) } else { (joint.a.panel, near_line) };
        let other_anchor = if depth > 0.0 { &joint.b } else { &joint.a };
        let (over, over_ends) = if depth > 0.0 { (placed.1, far) } else { (placed.0, near) };
        // How far across the joint a relief slot `w` wide runs: past the band, and beside the
        // whole of the other panel. That one's anchor lies its setback back across the zone from
        // its tangent line.
        let slot_end = |across: f64, w: f64| {
            let past = beyond + sign * (across - setback + w);
            if depth > 0.0 { (line + depth).max(past) } else { (line + depth).min(past) }
        };
        // The whole band's extent bridges gaps between strips. Ask within this end's own slot, as
        // far as it runs, so a distant strip cannot turn a tangent-line edge into material inside
        // the band. With no width, ask just beside the end for the warning.
        let local = |r: &Relief, u: f64, out_dir: f64| {
            let w = match *r {
                Relief::Slot { width, .. } | Relief::Obround { width, .. } | Relief::Lean { width, .. } => width.max(0.0),
                _ => return true,
            };
            let u_over = if out_dir < 0.0 { over_ends.0 } else { over_ends.1 };
            let slanted = side_end(sheet, other, over, frame, (u_over, beyond), sign).is_some_and(|(u_end, _)| (u_end - u_over).abs() > EDGE_TOL);
            if slanted || (u_over - u).abs() > EDGE_TOL {
                // The slot may follow a slanted side: its cut stays.
                return true;
            }
            let Ok(across) = panel_across(sheet, other, other_anchor) else { return true };
            let (end, l1) = (u + out_dir * if w > 0.0 { w } else { REACH_TOL }, slot_end(across, w));
            let slot = Loop2::polygon(&[frame.at(u, line), frame.at(end, line), frame.at(end, l1), frame.at(u, l1)]).ccw();
            // An overlap that is not decided keeps the cut too.
            solidcraft_kernel::regions_overlap(&region_place.region(region), &Region2 { outer: slot, holes: Vec::new() }, EDGE_TOL) != Some(false)
                // Keep the existing cut in a deeper gap: the inward part of the slot can still
                // remove material there. Only an edge along the whole footprint is exempt.
                || super::segment_in_region(
                    region,
                    region_place.inverse().point(frame.at(u + out_dir * EDGE_TOL, line - sign * 2.0 * EDGE_TOL)),
                    region_place.inverse().point(frame.at(end - out_dir * EDGE_TOL, line - sign * 2.0 * EDGE_TOL)),
                ) != Some(true)
        };
        // At an end that follows the panels' outlines, the panel's side there bounds what the
        // zone takes: the band runs just past that side, square across, and no further, so that
        // whatever of the panel lies on beyond a gap (a notch in the edge) keeps its band.
        let follow_side =
            |u: f64, way: f64| side_reach(sheet, panel, place, frame, (line, depth), u, way).map(|(x, y)| (x + way * REACH_TOL, y + way * REACH_TOL));
        let side = |relief: &Relief, u: f64, way: f64| match *relief {
            Relief::Outline | Relief::Taper if tail == Tail::Keep => follow_side(u, way),
            // The `a` panel (its band runs up from its tangent line) ends square at the end where
            // it runs on far enough for its relief, and is trimmed past it where it does not; the
            // `b` panel's side bounds what the zone takes of it.
            Relief::Lean { width, .. } if tail == Tail::Keep && depth > 0.0 => extent.map(|(lo, hi)| {
                let run_on = if way < 0.0 { u - lo } else { hi - u };
                let x = if run_on < width + EDGE_TOL { u + way * reach } else { u };
                (x, x)
            }),
            Relief::Lean { .. } if tail == Tail::Keep => follow_side(u, way),
            _ => None,
        };
        let sides = (side(&bend.relief.0, u0, -1.0), side(&bend.relief.1, u1, 1.0));
        if let (Tail::Keep, Some((lo, hi))) = (tail, extent) {
            for (end, relief, run_on) in [(0, &bend.relief.0, u0 - lo), (1, &bend.relief.1, hi - u1)] {
                if run_on > EDGE_TOL && narrow(relief, run_on) {
                    out.narrow.push((j, side_no, end));
                }
            }
            for (end_no, relief, u, end, run_on) in [(0, &bend.relief.0, u0, lo, u0 - lo), (1, &bend.relief.1, u1, hi, hi - u1)] {
                let width = match *relief {
                    Relief::Slot { width, .. } | Relief::Obround { width, .. } => width,
                    Relief::Lean { width, .. } if depth > 0.0 => width,
                    _ => continue,
                };
                if !(run_on > EDGE_TOL && width > 0.0 && run_on < width + EDGE_TOL) {
                    continue;
                }
                // What the bend keeps beside a relief stays material: no corner that it takes.
                if narrow(relief, run_on) && !goes(end_no, relief, run_on) {
                    continue;
                }
                let stretch = |from: f64, to: f64| {
                    let corners = [frame.at(u, from), frame.at(end, from), frame.at(end, to), frame.at(u, to)];
                    Region2 { outer: Loop2::polygon(&corners).ccw(), holes: Vec::new() }
                };
                out.corners.push(Trim {
                    panel,
                    joint: j,
                    region: stretch(line, line + depth),
                    line: [frame.at(u, line), frame.at(end, line)],
                    slot: Some(stretch(line, line - sign * width)),
                });
            }
            let trimmed = |relief: &Relief, run_on: f64, u: f64, out_dir: f64| {
                run_on > EDGE_TOL && !relieved(relief) && !narrow(relief, run_on) && !supported(relief, u, out_dir) && local(relief, u, out_dir)
            };
            let (at_start, at_end) = (trimmed(&bend.relief.0, u0 - lo, u0, -1.0), trimmed(&bend.relief.1, hi - u1, u1, 1.0));
            for (end, at, u, out_dir) in [(0, at_start, u0, -1.0), (1, at_end, u1, 1.0)] {
                if !at {
                    continue;
                }
                // Where the bend's end leans out over the overhang (at a corner sharper than square),
                // the flat has the bend there: nothing of the sheet is missing.
                let lean = if far_line - near_line > 1e-12 { (end_at(end, far_line) - end_at(end, near_line)) / (far_line - near_line) } else { 0.0 };
                let under_bend = band_extent(region, region_place, frame, line, depth, lean).is_some_and(|(lo, hi)| {
                    let past = if out_dir < 0.0 { u - lo } else { hi - u };
                    past <= 2.0 * EDGE_TOL * (1.0 + lean.abs())
                });
                if !under_bend && !overhang(0.0, u, out_dir, 0.0).closed && !past_taken(u, out_dir) {
                    out.trimmed_corners.push((j, panel, u));
                }
                out.overhangs.push((j, side_no, end));
            }
        }
        let (s0, s1) = match (tail, extent) {
            (Tail::Trim, _) => (u0.min(u1) - reach, u0.max(u1) + reach),
            (Tail::Keep, None) => continue,
            (Tail::Keep, Some((lo, hi))) => (
                if let Some((x, y)) = sides.0 {
                    x.min(y)
                } else if lo >= u0 - EDGE_TOL || relieved(&bend.relief.0) || goes(0, &bend.relief.0, u0 - lo) || !supported(&bend.relief.0, u0, -1.0)
                {
                    u0 - reach
                } else {
                    u0
                },
                if let Some((x, y)) = sides.1 {
                    x.max(y)
                } else if hi <= u1 + EDGE_TOL || relieved(&bend.relief.1) || goes(1, &bend.relief.1, hi - u1) || !supported(&bend.relief.1, u1, 1.0) {
                    u1 + reach
                } else {
                    u1
                },
            ),
        };
        if s1 > s0 {
            // Past each end by what the tail asks, along the end's own line; just past a side
            // the end follows, on each of the band's lines (`far` its far one).
            let (e0, e1) = (s0 - u0, s1 - u1);
            let at_end = |e: usize, far: bool| {
                let across = if far { line + depth } else { line };
                match (e, sides) {
                    (0, (Some((x, y)), _)) | (1, (_, Some((x, y)))) => {
                        if far {
                            y
                        } else {
                            x
                        }
                    }
                    (0, _) => end_at(0, across) + e0,
                    _ => end_at(1, across) + e1,
                }
            };
            let corners = [
                frame.at(at_end(0, false), line),
                frame.at(at_end(1, false), line),
                frame.at(at_end(1, true), line + depth),
                frame.at(at_end(0, true), line + depth),
            ];
            let region = Region2 { outer: Loop2::polygon(&corners).ccw(), holes: Vec::new() };
            out.trims.push(Trim { panel, joint: j, region, line: [corners[0], corners[1]], slot: None });
        }
        // A bend relief where the panel runs on past an end: a slot past the end, from inside
        // the panel's tangent line out through the band, and on beside the zone and the other
        // panel as far as that panel reaches across the joint, and the slot's width further,
        // so that whatever of this panel lies beside them in the flat lets them go. `out_dir`
        // runs past the end.
        if extent.is_none() {
            continue;
        }
        // Only what runs on inside the band takes a relief: an edge lying along the panel's
        // tangent line runs on beside the zone, not into it.
        let inner = band_extent(region, region_place, frame, line + sign * 2.0 * EDGE_TOL, depth - sign * 2.0 * EDGE_TOL, 0.0);
        let Some((lo, hi)) = inner else { continue };
        let across = panel_across(sheet, other, other_anchor)?;
        for (relief, u, out_dir) in [(bend.relief.0, u0, -1.0), (bend.relief.1, u1, 1.0)] {
            let (w, d, round) = match relief {
                Relief::Slot { width, depth } => (width, depth, false),
                Relief::Obround { width, depth } => (width, depth, true),
                Relief::Lean { width, depth: reach_in, round } if depth > 0.0 && width > 0.0 => (width, reach_in, round),
                _ => continue,
            };
            let runs_on = supported(&relief, u, out_dir)
                && if out_dir < 0.0 { lo < u - w - EDGE_TOL } else { hi > u + w + EDGE_TOL }
                && local(&relief, u, out_dir);
            if !runs_on {
                continue;
            }
            // Nor does another flange's strip: a relief cut there would run into that bend's zone.
            if past_taken(u, out_dir) {
                continue;
            }
            if !(w > 0.0) {
                out.unrelieved.push((j, panel, u));
                continue;
            }
            let (s0, s1) = if out_dir < 0.0 { (u - w, u) } else { (u, u + w) };
            let (from, to) = if out_dir < 0.0 { (lo, s0) } else { (s1, hi) };
            let run_on = [frame.at(from, line), frame.at(to, line), frame.at(to, line + depth), frame.at(from, line + depth)];
            let slot = Some(Region2 { outer: Loop2::polygon(&run_on).ccw(), holes: Vec::new() });
            let (l0, l1) = (line - depth.signum() * d.max(0.0), slot_end(across, w));
            // An arm of this panel beside the other one (at a corner this panel turns in at) lies
            // along that one's side, which may leave the zone at a slant. The slot follows the
            // zone's end and that side there, as wide along the joint all the way.
            let u_over = if out_dir < 0.0 { over_ends.0 } else { over_ends.1 };
            let turn = |a: f64, b: f64| if depth > 0.0 { a.max(b) } else { a.min(b) };
            let past_band = turn(line + depth, beyond);
            let (u_end, v_end) = side_end(sheet, other, over, frame, (u_over, beyond), depth.signum()).unwrap_or((u_over, beyond));
            if (l1 - past_band) * depth.signum() > EDGE_TOL
                && ((u_over - u).abs() > EDGE_TOL || (u_end - u_over).abs() > EDGE_TOL)
                && band_extent(region, region_place, frame, past_band, l1 - past_band, 0.0)
                    .is_some_and(|(lo, hi)| if out_dir < 0.0 { lo < u } else { hi > u })
            {
                // Folded, the two sides are one line on the surfaces. The flat brings the other
                // panel in by what the bend takes, so along a slant the arm may lie under it by
                // that much of the slant: the strip takes that too.
                let slant = if (v_end - beyond).abs() > EDGE_TOL { (u_end - u_over) / (v_end - beyond) } else { 0.0 };
                let under = (slant * (2.0 * setback - width)).abs() + REACH_TOL;
                // Along the strip: across the joint, and the zone's end and the side, with how
                // far inside them the strip starts.
                let foot = [(u, l0, 0.0), (u, line, 0.0)];
                let way = [(u_over, beyond, under), (u_end, v_end, under), (u_end, turn(l1, v_end), under)];
                let mut side: Vec<(f64, f64, f64)> = Vec::new();
                for p in foot.into_iter().skip(usize::from(round)).chain(way) {
                    if side.last().is_none_or(|q| (p.1 - q.1).abs() > EDGE_TOL) {
                        side.push(p);
                    }
                }
                let beside = side.iter().rev().map(|&(x, v, _)| frame.at(x + out_dir * w, v));
                let strip: Vec<Vec2> = side.iter().map(|&(x, v, under)| frame.at(x - out_dir * under, v)).chain(beside).collect();
                let ends = [frame.at(s0, l0), frame.at(s1, l0)];
                out.trims.push(Trim {
                    panel,
                    joint: j,
                    region: Region2 { outer: Loop2::polygon(&strip).ccw(), holes: Vec::new() },
                    line: ends,
                    slot: slot.clone(),
                });
                if round {
                    let outer = obround(frame, (s0, s1), (l0, line + depth), depth.signum()).ccw();
                    out.trims.push(Trim { panel, joint: j, region: Region2 { outer, holes: Vec::new() }, line: ends, slot });
                }
                continue;
            }
            let corners = [frame.at(s0, l0), frame.at(s1, l0), frame.at(s1, l1), frame.at(s0, l1)];
            let outer = if round { obround(frame, (s0, s1), (l0, l1), depth.signum()) } else { Loop2::polygon(&corners) };
            let region = Region2 { outer: outer.ccw(), holes: Vec::new() };
            out.trims.push(Trim { panel, joint: j, region, line: [corners[0], corners[1]], slot });
        }
    }
    Ok(())
}

/// An obround bend relief's outline: the slot `s0`…`s1` along the joint and `l0`…`l1` across
/// it (`sign` the way from `l0` toward `l1`), its `l0` end a half round as wide as the slot that
/// reaches `l0` at its deepest. A slot no longer than its half width is left square: there is
/// no straight part for the round to end.
fn obround(frame: &JointFrame, (s0, s1): (f64, f64), (l0, l1): (f64, f64), sign: f64) -> Loop2 {
    let r = (s1 - s0).abs() / 2.0;
    let mid = l0 + sign * r;
    if !(r > 0.0 && (l1 - mid) * sign > EDGE_TOL) {
        return Loop2::polygon(&[frame.at(s0, l0), frame.at(s1, l0), frame.at(s1, l1), frame.at(s0, l1)]);
    }
    let along = (s0 + s1) / 2.0;
    let (c, a, b, deep) = (frame.at(along, mid), frame.at(s0, mid), frame.at(s1, mid), frame.at(along, l0));
    let start = (b.y - c.y).det_atan2(b.x - c.x);
    // The half turn from `b` to `a` through the slot's deepest point.
    let halfway = |sweep: f64| c + Vec2::new((start + sweep / 2.0).det_cos(), (start + sweep / 2.0).det_sin()) * r;
    let sweep = if halfway(PI).dist(deep) <= halfway(-PI).dist(deep) { PI } else { -PI };
    let (a1, b1) = (frame.at(s0, l1), frame.at(s1, l1));
    Loop2 {
        segs: vec![Seg2::Arc { center: c, radius: r, start, sweep }, Seg2::Line { a, b: a1 }, Seg2::Line { a: a1, b: b1 }, Seg2::Line { a: b1, b }],
    }
}

/// A torn end of a bend's zone in the flat, from `from` along the joint on the `a` panel's tangent
/// line to `to` on the `b` panel's, as a cubic spline within [`TEAR_TOL`] of the curve it follows:
/// at each turn round the bend, the length along the joint where the bend's metal, through its
/// whole thickness, keeps off the tear's plane by as much as the ends give in proportion. `None`
/// where no spline of at most [`MAX_TEAR_SPANS`] spans keeps within [`TEAR_TOL`] of it.
fn torn(sheet: &Sheet, bend: &Bend, frame: &JointFrame, (normal, offset): (Vec3, f64), (from, to): (f64, f64)) -> Option<Vec<Seg2>> {
    let (t, theta) = (sheet.thickness, bend.angle);
    let wrap = Wrap::of(bend, t, sheet.k_factor);
    let neutral = bend.neutral(t, sheet.k_factor);
    let straight = vec![Seg2::Line { a: frame.at(from, -bend.setback(t)), b: frame.at(to, theta * neutral - bend.setback(t)) }];
    // Along the joint, the distance off the plane changes alike at every depth.
    if !(normal.x.abs() > 1e-9 && neutral > 0.0 && theta > 0.0) {
        return Some(straight);
    }
    let off = |along: f64, phi: f64, depth: f64| wrap.at(along, phi, depth).dot(normal) - offset;
    let least = |along: f64, phi: f64| off(along, phi, 0.0).min(off(along, phi, t));
    let (c0, c1) = (least(from, 0.0), least(to, theta));
    // Where along the joint each face of the sheet would keep its share off the plane: the
    // nearer of the two to the plane keeps the metal off it.
    let need = |phi: f64| {
        let clear = c0 + (c1 - c0) * phi / theta;
        [0.0, t].map(|depth| from + (clear - off(from, phi, depth)) / normal.x)
    };
    let deep = |phi: f64| {
        let [sheet, deep] = need(phi);
        if normal.x > 0.0 { deep > sheet } else { deep < sheet }
    };
    let at_depth = |phi: f64, use_deep: bool| -> Vec2 {
        let [sheet, deep] = need(phi);
        let along = if use_deep { deep } else { sheet };
        frame.at(along, phi * neutral - bend.setback(t))
    };
    let at = |phi: f64| -> Vec2 { at_depth(phi, deep(phi)) };
    // The curve is smooth but where the face that keeps the metal off changes: there it turns a
    // corner. Check the end intervals [0, mid(0)] and [mid(last), theta] too so a flip within half
    // a sample of either tangent line is split cleanly. When a split would leave a stub shorter than
    // TEAR_TOL, omit that split and keep the endpoint on the neighbouring branch so the spline
    // stays smooth and exact on the tangent line without creating a degenerate edge.
    let mut breaks = vec![0.0];
    let (mut start_branch, mut end_branch) = (None, None);
    let mut samples = Vec::with_capacity(TEAR_SAMPLES + 2);
    samples.push(0.0);
    samples.extend((0..TEAR_SAMPLES).map(|k| theta * (k as f64 + 0.5) / TEAR_SAMPLES as f64));
    samples.push(theta);
    for w in samples.windows(2) {
        let [mut lo, mut hi] = *w else { continue };
        if deep(lo) != deep(hi) {
            let side = deep(lo);
            for _ in 0..60 {
                let m = (lo + hi) / 2.0;
                if deep(m) == side {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            let split = (lo + hi) / 2.0;
            if split * neutral <= TEAR_TOL {
                start_branch = Some((split, !side));
            } else if (theta - split) * neutral <= TEAR_TOL {
                end_branch = Some((split, side));
            } else {
                breaks.push(split);
            }
        }
    }
    breaks.push(theta);
    let at_smooth = |phi: f64| -> Vec2 {
        if let Some((split, branch)) = start_branch
            && phi <= split
        {
            at_depth(phi, branch)
        } else if let Some((split, branch)) = end_branch
            && phi >= split
        {
            at_depth(phi, branch)
        } else {
            at(phi)
        }
    };
    let mut out = Vec::new();
    for w in breaks.windows(2) {
        if let [p0, p1] = w {
            out.extend(spline(&at_smooth, *p0, *p1)?);
        }
    }
    // Keep the outer loop endpoints exactly on `at(0)` and `at(theta)` so the zone closes to the bit.
    if start_branch.is_some()
        && let Some(first) = out.first_mut()
    {
        match first {
            Seg2::Line { a, .. } => *a = at(0.0),
            Seg2::Cubic { p0, .. } => *p0 = at(0.0),
            _ => {}
        }
    }
    if end_branch.is_some()
        && let Some(last) = out.last_mut()
    {
        match last {
            Seg2::Line { b, .. } => *b = at(theta),
            Seg2::Cubic { p3, .. } => *p3 = at(theta),
            _ => {}
        }
    }
    Some(out)
}

/// The bend's map: a point of a panel's surface between its tangent line and the sharp, carried
/// into the bend's zone square through the sheet, along the ray from the bend's axis. The rays
/// from the axis are square to the bend's surfaces, and to each panel's where it meets the bend,
/// so an edge cut square through the folded sheet lies on one ray at each of its points: what a
/// panel's surface holds under the bend is what the zone holds there, and the zone follows from
/// the part's surfaces whatever the bend's radius, thickness or K-factor. The ray `φ` round the
/// bend from a panel's tangent line meets the panel's surface `r tan φ` past it, `r` the radius of
/// the bend's surface on the panels' side of the sheet; in the flat the neutral arc puts it
/// `(R + K T) φ` past the tangent line. The sharp, `r tan(θ / 2)` past each tangent line, lands in
/// the middle of the zone from both sides. Across the joint in the flat, as [`add_zone`] measures
/// it from the `a` anchor.
#[derive(Clone, Copy, Debug)]
struct BendMap {
    setback: f64,
    surface_radius: f64,
    neutral: f64,
    width: f64,
}

impl BendMap {
    /// The map of a bend anchored at its sharp. None for one anchored at its tangent lines (a
    /// hem), which has no band of its panels under it, or whose panels' surfaces meet at their
    /// tangent lines (round the inside of a radius of 0).
    fn of(sheet: &Sheet, bend: &Bend) -> Option<BendMap> {
        let t = sheet.thickness;
        let surface_radius = if bend.toward_material { bend.radius + t } else { bend.radius };
        let setback = bend.setback(t);
        (bend.datum == Datum::Sharp && setback > 0.0 && surface_radius > 0.0).then(|| BendMap {
            setback,
            surface_radius,
            neutral: bend.neutral(t, sheet.k_factor),
            width: bend.allowance(t, sheet.k_factor),
        })
    }

    /// Where a point of a panel's surface `past` its tangent line toward the sharp lands in the
    /// flat, past the same tangent line.
    fn in_zone(&self, past: f64) -> f64 {
        self.neutral * (past / self.surface_radius).det_atan()
    }

    /// Bounds on the lengths of the map's first four derivatives anywhere under the bend, as
    /// multilinear maps of the flat: along the joint it is the identity, and across it the neutral
    /// arc `(R + K T) atan(q / r)` of the way `q` past the tangent line, whose `k`th derivative is
    /// `(R + K T) / r^k` times atan's, which is at most 1, 3√3/8, 2 and, the fourth, 24x(1 − x²)/
    /// (1 + x²)⁴ at x² = 1 − 2/√5. Rounded out by [`hermite::ROUNDING`].
    fn bounds(&self) -> [f64; 4] {
        let (k, r) = (self.neutral / self.surface_radius, self.surface_radius);
        let x2 = 1.0 - 2.0 / 5f64.sqrt();
        let fourth = 24.0 * x2.sqrt() * (1.0 - x2) / (1.0 + x2).det_powi(4);
        [k.max(1.0), k / r * 3.0 * 3f64.sqrt() / 8.0, k / (r * r) * 2.0, k / (r * r * r) * fourth].map(|g| g * (1.0 + hermite::ROUNDING))
    }

    /// Where the point `q` of a panel laid flat under the bend lands in the zone: the `b` panel's
    /// when `on_b`.
    fn carry(&self, frame: &JointFrame, on_b: bool, q: Vec2) -> Vec2 {
        let (tangent, way) = self.side(on_b);
        let p = q - frame.origin;
        // Not held to the band: the map runs on smoothly past its lines, as its bounds and
        // rates do, so a point a hair outside it is carried by the same map they prove.
        let past = (p.dot(frame.toward_b) - tangent) * way;
        frame.at(p.dot(frame.along), tangent + way * self.in_zone(past))
    }

    /// [`BendMap::carry`] of the point `q`, and of a curve's rate `d` there: along the joint the
    /// rate stays, across it it is stretched by the neutral arc's `(R + K T) / (r (1 + x²))`,
    /// `x` the way past the tangent line over `r`.
    fn carry_rate(&self, frame: &JointFrame, on_b: bool, q: Vec2, d: Vec2) -> (Vec2, Vec2) {
        let (tangent, way) = self.side(on_b);
        let x = ((q - frame.origin).dot(frame.toward_b) - tangent) * way / self.surface_radius;
        let stretch = self.neutral / self.surface_radius / (1.0 + x * x);
        (self.carry(frame, on_b, q), frame.along * d.dot(frame.along) + frame.toward_b * (d.dot(frame.toward_b) * stretch))
    }

    /// A panel's tangent line across the joint, and the way from it toward the sharp: the `a`
    /// panel's, or the `b` panel's when `b`.
    fn side(&self, b: bool) -> (f64, f64) {
        if b { (self.width - self.setback, -1.0) } else { (-self.setback, 1.0) }
    }
}

/// The end of a bend's zone that follows its panels' outlines (see [`Relief::Outline`]): from
/// `from` along the joint on the `a` panel's tangent line to `to` on the `b` panel's. Each
/// panel's outline, from where it crosses its tangent line there on to the sharp, is carried into
/// the zone by the bend's map (see [`BendMap`]); where the two reach the sharp apart, a line joins
/// them along the middle of the zone. A bend with no map (a hem) runs straight across, as at a
/// notch, as does a sheet whose given ends no longer lie on its outlines. Refused
/// ([`JointRefusal::OutlineEnd`]) where an outline runs along its tangent line at the end or
/// meets it again before it reaches the sharp, and ([`JointRefusal::OutlineFit`]) where no cubic
/// pieces are proved to follow an outline's image (see [`carried`]).
fn outline_end(
    sheet: &Sheet,
    joint: &Joint,
    bend: &Bend,
    frame: &JointFrame,
    placed: (&Rigid2, &Rigid2),
    (from, to): (f64, f64),
) -> Result<Vec<Seg2>, JointRefusal> {
    let t = sheet.thickness;
    let width = bend.allowance(t, sheet.k_factor);
    let (start, end) = (frame.at(from, -bend.setback(t)), frame.at(to, width - bend.setback(t)));
    let straight = vec![Seg2::Line { a: start, b: end }];
    let Some(map) = BendMap::of(sheet, bend) else {
        return Ok(straight);
    };
    // A sheet some change has left before its ends are settled again (a given end off its
    // outline) runs straight across between its given ends, as at a notch, whatever the other
    // side does.
    let (mut out, back) =
        match (carried(sheet, joint.a.panel, placed.0, frame, &map, false, from), carried(sheet, joint.b.panel, placed.1, frame, &map, true, to)) {
            (Carried::Along(a), Carried::Along(b)) => (a, b),
            (Carried::Off, _) | (_, Carried::Off) => return Ok(straight),
            (Carried::Unfit, _) | (_, Carried::Unfit) => return Err(JointRefusal::OutlineFit),
            _ => return Err(JointRefusal::OutlineEnd),
        };
    let mut back: Vec<Seg2> = back.iter().rev().map(Seg2::reversed).collect();
    // Moving a cubic's end by `d` moves none of its points further than `d`: the ends are moved
    // onto the zone's corners, and the two sides onto one point at the sharp, only within the
    // quarter of the tolerance `follow` leaves for it.
    let moved = |a: Option<Vec2>, b: Vec2| a.map_or(0.0, |a| a.dist(b));
    let snaps = [moved(out.first().map(Seg2::start), start), moved(back.last().map(Seg2::end), end)];
    if snaps.iter().any(|d| !(*d <= TEAR_TOL / 4.0)) {
        return Err(JointRefusal::OutlineFit);
    }
    let mid = (out.last().map_or(start, Seg2::end), back.first().map_or(end, Seg2::start));
    if mid.0.dist(mid.1) > EDGE_TOL {
        out.push(Seg2::Line { a: mid.0, b: mid.1 });
    } else if let Some(first) = back.first_mut() {
        // The two sides meet at the sharp: one point, mid-zone.
        *first = with_ends(first, Some(mid.0), None);
    }
    out.extend(back);
    // The ends lie exactly on the zone's corners, which the loop's sides run to.
    if let Some(first) = out.first_mut() {
        *first = with_ends(first, Some(start), None);
    }
    if let Some(last) = out.last_mut() {
        *last = with_ends(last, None, Some(end));
    }
    // Lines that run on in one line are one: a square end is the one line across a notch's is.
    let mut joined: Vec<Seg2> = Vec::new();
    for s in out {
        if let (Some(Seg2::Line { a, b: m }), Seg2::Line { a: m2, b }) = (joined.last().copied(), s) {
            let (u, v) = (m - a, b - m2);
            if m.dist(m2) <= EDGE_TOL && u.dot(v) > 0.0 && u.cross(v).abs() <= EDGE_TOL * u.len().max(v.len()) {
                if let Some(last) = joined.last_mut() {
                    *last = Seg2::Line { a, b };
                }
                continue;
            }
        }
        joined.push(s);
    }
    Ok(joined)
}

/// `s` with its start moved to `a` and its end to `b`, where given: for a line its ends, for a
/// cubic its end points (its inner control points stay); any other kind is kept as it is.
fn with_ends(s: &Seg2, a: Option<Vec2>, b: Option<Vec2>) -> Seg2 {
    match *s {
        Seg2::Line { a: p, b: q } => Seg2::Line { a: a.unwrap_or(p), b: b.unwrap_or(q) },
        Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: a.unwrap_or(p0), p1, p2, p3: b.unwrap_or(p3) },
        other => other,
    }
}

/// Panel `panel`'s outline, or the hole of it the crossing lies on (see [`walk_region`]), placed
/// by `place`, from where it crosses its tangent line at `at` along the joint on to the sharp,
/// carried into the zone by `map` (see [`outline_end`]): the
/// `b` panel's when `on_b`. The outline is walked from the crossing the way that runs into the band
/// between the tangent line and the sharp, up to where it first meets either line again, found
/// on the segments' own crossings with them (see [`first_meeting`]). A stretch square across the
/// joint (a line whose place along the joint does not change) stays a line; any other is carried
/// by cubic pieces each proved within [`TEAR_TOL`] of its image (see [`follow`]).
/// [`Carried::Off`] where the crossing is on no loop of it: a sheet some change has left before
/// its bends' ends are settled again, whose given ends no longer mark its outlines.
/// [`Carried::Astray`] where the outline runs along the tangent line there, meets it again before
/// it reaches the sharp, or never reaches it; [`Carried::Unfit`] where no cubic pieces are proved
/// to follow its image.
fn carried(sheet: &Sheet, panel: usize, place: &Rigid2, frame: &JointFrame, map: &BendMap, on_b: bool, at: f64) -> Carried {
    let Some(p) = sheet.panels.get(panel) else {
        return Carried::Astray;
    };
    let (tangent, way) = map.side(on_b);
    let sharp = tangent + way * map.setback;
    let walk = match walk_region(&p.region, place, frame.at(at, tangent), |q: Vec2| ((q - frame.origin).dot(frame.toward_b) - tangent) * way) {
        Walk::Round(walk) => walk,
        Walk::NotOn => return Carried::Off,
        Walk::Along => return Carried::Astray,
    };
    let mut pieces = Vec::new();
    let mut reached = false;
    for s in walk {
        match first_meeting(&s, frame, &[tangent, sharp]) {
            // Back across the tangent line before the sharp: the outline turns back.
            Some((_, 0)) => return Carried::Astray,
            Some((t, _)) => {
                pieces.push(part(&s, 0.0, t));
                reached = true;
                break;
            }
            None => pieces.push(s),
        }
    }
    if !reached {
        return Carried::Astray;
    }
    let along = |q: Vec2| (q - frame.origin).dot(frame.along);
    let mut out = Vec::new();
    for s in pieces {
        match s {
            Seg2::Line { a, b } if (along(a) - along(b)).abs() <= EDGE_TOL => {
                out.push(Seg2::Line { a: map.carry(frame, on_b, a), b: map.carry(frame, on_b, b) });
            }
            _ => match follow(&s, frame, map, on_b) {
                Some(followed) => out.extend(followed),
                None => return Carried::Unfit,
            },
        }
    }
    Carried::Along(out)
}

/// The loop of `region` (placed by `place`) that `from` lies on, its outline or one of its holes,
/// walked from there as [`walk_from`] walks it: a bend on a hole's edge ends on the hole's loop,
/// beside a slit run out from the hole's corner for one (#11903). [`Walk::NotOn`] where `from`
/// lies on none.
fn walk_region(region: &Region2, place: &Rigid2, from: Vec2, into: impl Fn(Vec2) -> f64) -> Walk {
    for l in std::iter::once(&region.outer).chain(&region.holes) {
        let segs: Vec<Seg2> = l.segs.iter().map(|s| place.seg(s)).collect();
        if segs.is_empty() {
            continue;
        }
        let walk = walk_from(&segs, from, &into);
        if !matches!(walk, Walk::NotOn) {
            return walk;
        }
    }
    Walk::NotOn
}

/// The loop `segs` walked from the point of it at `from` the way `into` grows (the way into a
/// band), round to where it started, as segments in that order (see [`Walk`]).
fn walk_from(segs: &[Seg2], from: Vec2, into: impl Fn(Vec2) -> f64) -> Walk {
    let n = segs.len();
    let Some(start) = place_on(segs, from, EDGE_TOL) else {
        return Walk::NotOn;
    };
    let total = n as f64;
    let point = |x: f64| {
        let x = x.rem_euclid(total);
        let k = (x.floor() as usize).min(n.saturating_sub(1));
        segs.get(k).map(|s| s.point_at(x - k as f64))
    };
    let probe = 1e-4;
    let (Some(ahead), Some(behind)) = (point(start + probe), point(start - probe)) else {
        return Walk::Along;
    };
    let (ahead, behind) = (into(ahead), into(behind));
    if (ahead - behind).abs() <= EDGE_TOL * probe {
        return Walk::Along;
    }
    Walk::Round(if ahead > behind {
        portion(segs, start, start + total - probe * 1e-3).into_iter().map(|(s, _)| s).collect()
    } else {
        portion(segs, start + probe * 1e-3, start + total).into_iter().rev().map(|(s, _)| s.reversed()).collect()
    })
}

/// What [`walk_from`] finds where it starts.
enum Walk {
    /// The point is not on the loop.
    NotOn,
    /// The loop runs along the band's edge there, so that no way leads in.
    Along,
    /// The loop from there, round to where it started.
    Round(Vec<Seg2>),
}

/// The line along the joint at `level` across it, long enough to hold segment `s`: by a box round
/// its points and control points.
fn line_along(s: &Seg2, frame: &JointFrame, level: f64) -> [Seg2; 1] {
    let b: Box2 = extremes(s, &[Vec2::X, Vec2::Y]).into_iter().collect();
    let far = (b.min - frame.origin).len() + b.size().len() + 1.0;
    let o = frame.origin + frame.toward_b * level;
    [Seg2::Line { a: o - frame.along * far, b: o + frame.along * far }]
}

/// Where along `s`, past its start, it first meets one of the lines along the joint at `levels`
/// across it: the parameter and which level. Read off the segment's own crossings with each line
/// ([`crossings`]), never off points of it, so that a curve that leaves a band and comes back
/// between two of its points is caught.
fn first_meeting(s: &Seg2, frame: &JointFrame, levels: &[f64]) -> Option<(f64, usize)> {
    let mut first: Option<(f64, usize)> = None;
    for (k, level) in levels.iter().enumerate() {
        let line = line_along(s, frame, *level);
        for c in crossings(&line, std::slice::from_ref(s)) {
            // Where the segment starts on the line it is not met again.
            let t = c.3;
            if s.point_at(t).dist(s.start()) > EDGE_TOL && first.is_none_or(|(f, _)| t < f) {
                first = Some((t, k));
            }
        }
    }
    first
}

/// Segment `s` of a panel's outline under a bend, carried into the zone by `map` (the `b` panel's
/// when `on_b`) as cubic pieces proved within three quarters of [`TEAR_TOL`] of its image: the
/// segment as its record curve ([`record_curve`]), its proved smooth pieces and their bounds
/// ([`hermite`]), and the map's bounds ([`BendMap::bounds`]) give each piece's remainder over a
/// step (Faà di Bruno, then the Hermite remainder), and steps are halved until every piece is
/// within half the tolerance, the rounding of reading the curve carried in; the rounding of the
/// cubics' own control points takes at most a quarter more. The last quarter is
/// [`outline_end`]'s, for moving the pieces' ends onto the zone's corners. `None` where no such
/// pieces are had.
fn follow(s: &Seg2, frame: &JointFrame, map: &BendMap, on_b: bool) -> Option<Vec<Seg2>> {
    let (curve, span) = record_curve(s)?;
    let g = map.bounds();
    // How large the numbers the pieces are made of can be: the furthest of the segment's points
    // and control points from the origin, and the frame's origin.
    let size_of = |s: &Seg2| extremes(s, &[Vec2::X, Vec2::Y]).iter().map(|p| p.len()).fold(0.0, f64::max);
    let inputs = size_of(s) + frame.origin.len();
    let mut out = Vec::new();
    for piece in hermite::smooth_pieces(&curve, span)? {
        let fourth = hermite::fourth(piece.rates(), g);
        let slack = piece.slack() * g[0];
        let nodes = hermite::nodes(|t0, t1| Some(hermite::remainder(t1 - t0, fourth) + slack), piece.span(), TEAR_TOL / 2.0)?;
        let carried_at = |t: f64| {
            let (p, d) = piece.at(t)?;
            Some(map.carry_rate(frame, on_b, Vec2::new(p.x, p.y), Vec2::new(d.x, d.y)))
        };
        for w in nodes.windows(2) {
            let [t0, t1] = [*w.first()?, *w.get(1)?];
            let ((p0, d0), (p3, d3)) = (carried_at(t0)?, carried_at(t1)?);
            let cubic = hermite::cubic(p0, d0, p3, d3, t1 - t0);
            // Its control points are read with the rounding of a few operations on the numbers
            // they are made of: the segment's points, the joint's frame they are measured from
            // (carried points are taken off its origin and put back on it) and the control
            // points themselves.
            if !(hermite::ROUNDING * (inputs + size_of(&cubic)) <= TEAR_TOL / 4.0) {
                return None;
            }
            out.push(cubic);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A segment as the record's curve in the plane z = 0, and the span of its parameter it runs over.
fn record_curve(s: &Seg2) -> Option<(Curve, [f64; 2])> {
    let at = |p: Vec2| [p.x, p.y, 0.0];
    Some(match *s {
        Seg2::Line { a, b } => (Curve::Line { start: at(a), end: at(b) }, [0.0, 1.0]),
        Seg2::Arc { center, radius, start, sweep } => {
            // A clockwise arc runs forward round a frame whose y axis is turned over.
            let y = if sweep >= 0.0 { [0.0, 1.0, 0.0] } else { [0.0, -1.0, 0.0] };
            let from = if sweep >= 0.0 { start } else { -start };
            (Curve::Circle { frame: Frame { origin: at(center), x_axis: [1.0, 0.0, 0.0], y_axis: y }, radius }, [from, from + sweep.abs()])
        }
        Seg2::Cubic { p0, p1, p2, p3 } => {
            (Curve::Spline { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], points: vec![at(p0), at(p1), at(p2), at(p3)] }, [0.0, 1.0])
        }
        Seg2::Bezier { n, p } => {
            let n = usize::from(n);
            let points: Vec<[f64; 3]> = p.iter().take(n + 1).map(|q| at(*q)).collect();
            if points.len() != n + 1 {
                return None;
            }
            let knots = (0..=n).map(|_| 0.0).chain((0..=n).map(|_| 1.0)).collect();
            (Curve::Spline { knots, points }, [0.0, 1.0])
        }
        Seg2::Conic { a, apex, b, w } => (
            Curve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![[a.x, a.y, 0.0, 1.0], [apex.x * w, apex.y * w, 0.0, w], [b.x, b.y, 0.0, 1.0]],
            },
            [0.0, 1.0],
        ),
        Seg2::Rational { n, p, w } => {
            let homogeneous: Vec<[f64; 4]> = cad_geom::rational_piece::homogeneous(n, &p, &w).into_iter().map(|[x, y, k]| [x, y, 0.0, k]).collect();
            let n = usize::from(n);
            if homogeneous.len() != n + 1 {
                return None;
            }
            let knots = (0..=n).map(|_| 0.0).chain((0..=n).map(|_| 1.0)).collect();
            (Curve::RationalSpline { knots, homogeneous }, [0.0, 1.0])
        }
    })
}

/// What panel `panel`'s outline, placed by `place`, leaves out under a bend whose zone spans `span`
/// along the joint, carried into the zone by the bend's `map` (see [`Zone::cuts`]): the `b`
/// panel's when `on_b`. Each hole of the panel that reaches past its tangent line toward the sharp
/// and stays on the panel's side of the sharp, and each notch its outline makes in from the sharp
/// (see [`notches`]), laid out as the bend lays the panel's surface out (see [`laid_under`]). A
/// hole that reaches past the sharp lies past the panel's edge along the bend, where the other
/// panel's outline speaks for the zone: a tongue bends from a hole's edge and is laid out in the
/// hole (#11903). A loop that lies along the joint clear of the span reaches no zone. Refused
/// ([`JointRefusal::CutFit`]) where no cubic pieces are proved to follow one's image.
fn under(
    sheet: &Sheet,
    panel: usize,
    place: &Rigid2,
    frame: &JointFrame,
    map: &BendMap,
    on_b: bool,
    span: (f64, f64),
) -> Result<Vec<Region2>, JointRefusal> {
    let Some(p) = sheet.panels.get(panel) else {
        return Ok(Vec::new());
    };
    let (tangent, way) = map.side(on_b);
    let placed = |l: &Loop2| l.segs.iter().map(|s| place.seg(s)).collect::<Vec<Seg2>>();
    // Read off the points that hold each segment, which reach at least as far as it does.
    let reaches = |l: &[Seg2]| {
        let pts: Vec<Vec2> = l.iter().flat_map(|s| extremes(s, &[frame.along, frame.toward_b])).collect();
        let along = |q: &Vec2| frame.coords(*q).0;
        let into = |q: &Vec2| (frame.coords(*q).1 - tangent) * way;
        let lo = pts.iter().map(along).fold(f64::INFINITY, f64::min);
        let hi = pts.iter().map(along).fold(f64::NEG_INFINITY, f64::max);
        pts.iter().any(|q| into(q) > EDGE_TOL) && hi > span.0 + EDGE_TOL && lo < span.1 - EDGE_TOL
    };
    // Past the sharp, as `notches` reads it.
    let past =
        |l: &[Seg2]| l.iter().flat_map(|s| extremes(s, &[frame.toward_b])).any(|q| (frame.coords(q).1 - tangent) * way - map.setback > EDGE_TOL);
    let mut gaps: Vec<Vec<Seg2>> = p.region.holes.iter().map(placed).filter(|h| reaches(h) && !past(h)).collect();
    let outline = placed(&p.region.outer.clone().ccw());
    gaps.extend(notches(&outline, frame, tangent + way * map.setback, way).into_iter().filter(|n| reaches(n)));
    gaps.iter()
        .map(|g| {
            let segs = laid_under(g, frame, map, on_b).ok_or(JointRefusal::CutFit)?;
            Ok(Region2 { outer: Loop2 { segs }.ccw(), holes: Vec::new() })
        })
        .collect()
}

/// The notches a panel's outline `segs` (counter-clockwise round its material) makes in from a
/// bend's sharp, which runs along the joint `sharp` across it, `way` the way past it from the
/// panel: each stretch of the outline from one of its segments that lie along the sharp to the
/// next, closed by the sharp's line back to where it left, that goes round no material (clockwise,
/// as the outline goes round its material the other way) and stays on the panel's side of the
/// sharp. The stretch that goes round the rest of the panel goes round its material.
fn notches(segs: &[Seg2], frame: &JointFrame, sharp: f64, way: f64) -> Vec<Vec<Seg2>> {
    let across = |q: Vec2| frame.coords(q).1;
    let off = |s: &Seg2| extremes(s, &[frame.toward_b]).into_iter().map(|q| across(q) - sharp);
    let on_sharp = |s: &Seg2| off(s).all(|d| d.abs() <= EDGE_TOL);
    let past = |s: &Seg2| off(s).any(|d| d * way > EDGE_TOL);
    let n = segs.len();
    let Some(first) = segs.iter().position(on_sharp) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut run: Vec<Seg2> = Vec::new();
    for k in 1..=n {
        let Some(s) = segs.get((first + k) % n) else {
            continue;
        };
        if !on_sharp(s) {
            run.push(*s);
            continue;
        }
        let mut stretch = std::mem::take(&mut run);
        let (Some(a), Some(b)) = (stretch.first().map(Seg2::start), stretch.last().map(Seg2::end)) else {
            continue;
        };
        if stretch.iter().any(past) {
            continue;
        }
        stretch.push(Seg2::Line { a: b, b: a });
        let notch = Loop2 { segs: stretch };
        if notch.signed_area() < 0.0 {
            out.push(notch.segs);
        }
    }
    out
}

/// The loop `segs`, a gap in a panel's outline that reaches under a bend, as the bend lays the
/// panel's surface out (see [`Zone::cuts`]): split where it crosses the panel's tangent line, each
/// piece past the line toward the sharp carried into the zone by `map` (the `b` panel's when
/// `on_b`), and each piece before it left where the panel has it, so that the loop crosses the
/// zone's edge where the panel's outline does. A stretch square across the joint or along it stays
/// a line; any other is carried by cubic pieces proved within three quarters of [`TEAR_TOL`] of
/// its image (see [`follow`]), and each line's or cubic's start is moved onto the end of the piece
/// before it within the last quarter. Any other piece (an arc kept as the panel has it) can't be
/// moved, and must start within [`CUT_CLOSE`] of it. `None` where no such pieces are had.
fn laid_under(segs: &[Seg2], frame: &JointFrame, map: &BendMap, on_b: bool) -> Option<Vec<Seg2>> {
    let (tangent, way) = map.side(on_b);
    let along = |q: Vec2| frame.coords(q).0;
    let across = |q: Vec2| frame.coords(q).1;
    let mut out: Vec<Seg2> = Vec::new();
    for s in segs {
        // Where it crosses the tangent line, short of its ends.
        let line = line_along(s, frame, tangent);
        let mut breaks: Vec<f64> = crossings(&line, std::slice::from_ref(s))
            .into_iter()
            .map(|c| c.3)
            .filter(|t| {
                let p = s.point_at(*t);
                p.dist(s.start()) > EDGE_TOL && p.dist(s.end()) > EDGE_TOL
            })
            .collect();
        breaks.sort_by(f64::total_cmp);
        let mut t0 = 0.0;
        for t1 in breaks.into_iter().chain([1.0]) {
            let piece = part(s, t0, t1);
            t0 = t1;
            if (across(piece.point_at(0.5)) - tangent) * way <= 0.0 {
                out.push(piece);
                continue;
            }
            match piece {
                Seg2::Line { a, b } if (along(a) - along(b)).abs() <= EDGE_TOL || (across(a) - across(b)).abs() <= EDGE_TOL => {
                    out.push(Seg2::Line { a: map.carry(frame, on_b, a), b: map.carry(frame, on_b, b) });
                }
                _ => out.extend(follow(&piece, frame, map, on_b)?),
            }
        }
    }
    // Each piece starts where the one before it ends: carried and kept pieces meet at the
    // tangent line, and carried ones end where the map puts the point they end at, a rounding
    // off where the next is read to start. Only a line's or a cubic's start moves onto it
    // ([`with_ends`]); any other piece must already start where the booleans close the loop.
    let n = out.len();
    for k in 0..n {
        let before = out.get((k + n - 1) % n).map(Seg2::end)?;
        let piece = out.get_mut(k)?;
        let reach = if matches!(piece, Seg2::Line { .. } | Seg2::Cubic { .. }) { TEAR_TOL / 4.0 } else { CUT_CLOSE };
        if !(before.dist(piece.start()) <= reach) {
            return None;
        }
        *piece = with_ends(piece, Some(before), None);
    }
    Some(out)
}

/// Where along the joint panel `panel`'s side at a bend's end bounds its band, the band running
/// from `line` to `line + depth` across the joint: on `line` and on `line + depth`. The side is
/// the loop of the panel's outline or of one of its holes (a bend on a hole's edge beside a slit,
/// see [`walk_region`]) from where it crosses its tangent line (`line`) at `at` along the joint,
/// walked on through the band until it first meets either of its lines again
/// ([`first_meeting`]). A side that runs straight across the band, out through its far line (a
/// slanted slit or a slanted edge), bounds it where it crosses each line: the band's end follows
/// it, so that a slit's far side, which a square end there would cross, keeps its band (#11903).
/// A straight side split at vertices of its loop is one side there ([`straight_start`]).
/// Any other side bounds it square across at its reach, its furthest point the way `way` (−1
/// past the zone's start, 1 past its end), never short of `at`, read off the points that hold
/// each segment ([`extremes`]). `None` where the crossing is on no loop of the panel (a sheet
/// whose ends are not settled yet, see [`carried`]).
fn side_reach(sheet: &Sheet, panel: usize, place: &Rigid2, frame: &JointFrame, (line, depth): (f64, f64), at: f64, way: f64) -> Option<(f64, f64)> {
    let region = &sheet.panels.get(panel)?.region;
    let sign = depth.signum();
    let walk = match walk_region(region, place, frame.at(at, line), |q: Vec2| ((q - frame.origin).dot(frame.toward_b) - line) * sign) {
        Walk::Round(walk) => straight_start(walk),
        Walk::Along => Vec::new(),
        Walk::NotOn => return None,
    };
    let along = |q: Vec2| (q - frame.origin).dot(frame.along);
    let mut reach = 0.0f64;
    for (k, s) in walk.iter().enumerate() {
        let met = first_meeting(s, frame, &[line, line + depth]);
        // Straight across: its first segment, a line, leaves through the far line, or ends on it.
        if let (0, Seg2::Line { .. }) = (k, s) {
            let ends_on_far = ((s.end() - frame.origin).dot(frame.toward_b) - (line + depth)).abs() <= EDGE_TOL;
            match met {
                Some((t, 1)) => return Some((at, along(s.point_at(t)))),
                None if ends_on_far => return Some((at, along(s.end()))),
                _ => {}
            }
        }
        let inside = part(s, 0.0, met.map_or(1.0, |(t, _)| t));
        for q in extremes(&inside, &[frame.along]) {
            reach = reach.max((along(q) - at) * way);
        }
        if met.is_some() {
            break;
        }
    }
    let x = at + way * reach;
    Some((x, x))
}

/// `walk` with the lines it starts with read as one where they run on in line, each from where
/// the last ended to a point further along their line, within [`EDGE_TOL`] of it: a straight
/// side split at vertices of its loop (an edge of the part split there) is one side.
fn straight_start(walk: Vec<Seg2>) -> Vec<Seg2> {
    let Some(&Seg2::Line { a, b }) = walk.first() else {
        return walk;
    };
    let mut end = b;
    let mut k = 1;
    while let Some(&Seg2::Line { a: p, b: q }) = walk.get(k) {
        let Some(dir) = (end - a).normalized() else {
            break;
        };
        if p.dist(end) > EDGE_TOL || dir.cross(q - a).abs() > EDGE_TOL || (q - end).dot(dir) <= EDGE_TOL {
            break;
        }
        end = q;
        k += 1;
    }
    if k == 1 {
        return walk;
    }
    std::iter::once(Seg2::Line { a, b: end }).chain(walk.into_iter().skip(k)).collect()
}

/// What [`carried`] makes of a panel's outline at a bend's end.
enum Carried {
    /// The outline from the tangent line to the sharp, carried into the zone.
    Along(Vec<Seg2>),
    /// The end's given place is not on the outline.
    Off,
    /// The outline turns back before the sharp, or runs along the tangent line.
    Astray,
    /// No cubic pieces are proved to follow the outline's image.
    Unfit,
}

/// The curve `at` from `a` to `b` as a cubic spline in the fewest even spans that keep within
/// [`TEAR_TOL`] of it: through the curve at the spans' ends, along it at its two ends (its
/// direction there taken from inside the run), and joined with no change of curvature. `None`
/// where no number of spans up to [`MAX_TEAR_SPANS`] does, or the curve is not numbers: a point
/// whose distance from the curve is not a number keeps within nothing.
fn spline(at: &dyn Fn(f64) -> Vec2, a: f64, b: f64) -> Option<Vec<Seg2>> {
    let rate = |x: f64, h: f64| (at(x) * -3.0 + at(x + h) * 4.0 - at(x + 2.0 * h)) * (1.0 / (2.0 * h));
    let step = (b - a) * 1e-5;
    let (start, end) = (rate(a, step), rate(b, -step));
    for spans in 1..=MAX_TEAR_SPANS {
        let h = (b - a) / spans as f64;
        let points: Vec<Vec2> = (0..=spans).map(|i| at(a + h * i as f64)).collect();
        let rates = clamped_rates(&points, h, start, end);
        let segs: Vec<Seg2> = points
            .windows(2)
            .zip(rates.windows(2))
            .filter_map(|(p, m)| match (p, m) {
                ([p0, p1], [m0, m1]) => Some(Seg2::Cubic { p0: *p0, p1: *p0 + *m0 * (h / 3.0), p2: *p1 - *m1 * (h / 3.0), p3: *p1 }),
                _ => None,
            })
            .collect();
        let strays = (0..=TEAR_SAMPLES).any(|k| {
            let x = k as f64 / TEAR_SAMPLES as f64 * spans as f64;
            let i = (x.floor() as usize).min(spans - 1);
            segs.get(i).is_some_and(|seg| !(seg.point_at(x - i as f64).dist(at(a + h * x)) <= TEAR_TOL))
        });
        if !strays {
            return Some(segs);
        }
    }
    None
}

/// A clamped cubic spline's rates (per unit of its parameter) at `points`, `h` apart: `start` and
/// `end` at its ends, and between them those that keep its curvature unbroken,
/// `m[i - 1] + 4 m[i] + m[i + 1] = 3 (p[i + 1] - p[i - 1]) / h`, solved down the tridiagonal.
fn clamped_rates(points: &[Vec2], h: f64, start: Vec2, end: Vec2) -> Vec<Vec2> {
    let n = points.len().saturating_sub(1);
    let mut m = vec![start; n + 1];
    if let Some(last) = m.last_mut() {
        *last = end;
    }
    if n < 2 {
        return m;
    }
    // Forward sweep over the inner rates 1 ..= n - 1, then back. Every index below is within
    // 0 ..= n, the lengths of `m`, `diag` and `rhs` (`points` has n + 1).
    let (mut diag, mut rhs) = (vec![4.0; n + 1], vec![Vec2::ZERO; n + 1]);
    let at = |v: &[Vec2], i: usize| v.get(i).copied().unwrap_or(Vec2::ZERO);
    for i in 1..n {
        if let Some(r) = rhs.get_mut(i) {
            *r = (at(points, i + 1) - at(points, i - 1)) * (3.0 / h);
        }
    }
    if let Some(r) = rhs.get_mut(1) {
        *r -= start;
    }
    if let Some(r) = rhs.get_mut(n - 1) {
        *r -= end;
    }
    for i in 2..n {
        let f = 1.0 / diag.get(i - 1).copied().unwrap_or(1.0);
        if let Some(d) = diag.get_mut(i) {
            *d -= f;
        }
        let carried = at(&rhs, i - 1) * f;
        if let Some(r) = rhs.get_mut(i) {
            *r -= carried;
        }
    }
    for i in (1..n).rev() {
        let next = if i + 1 < n { at(&m, i + 1) } else { Vec2::ZERO };
        let value = (at(&rhs, i) - next) * (1.0 / diag.get(i).copied().unwrap_or(1.0));
        if let Some(slot) = m.get_mut(i) {
            *slot = value;
        }
    }
    m
}

/// The relief a corner cuts from the flat: centered where its two bends' zones' center lines
/// cross. `None` where either bend has no zone, or the two run alike.
fn corner_cut(dev: &Development, corner: &Corner) -> Option<Region2> {
    let [ja, jb] = corner.joints;
    let zone = |j: usize| dev.zones.iter().find(|z| z.joint == j);
    let (za, zb) = (zone(ja)?, zone(jb)?);
    let center_line = |z: &Zone| {
        let [n0, n1] = z.near;
        let [f0, f1] = z.far;
        let (a, b) = ((n0 + f0) * 0.5, (n1 + f1) * 0.5);
        Some((a, (b - a).normalized()?))
    };
    let ((p, u), (q, w)) = (center_line(za)?, center_line(zb)?);
    let cross = u.cross(w);
    let r = corner.size / 2.0;
    if !(cross.abs() > 1e-9 && r > 0.0) {
        return None;
    }
    let c = p + u * ((q - p).cross(w) / cross);
    let round = match corner.relief {
        CornerRelief::Round => true,
        CornerRelief::Square => false,
        CornerRelief::Notch | CornerRelief::Tear => return None,
    };
    let outer = if round {
        // Two arcs that meet only in the gap past the corner ([`gap_span`]), a quarter of
        // the way in from each side of it: the relief takes all the material there, so the
        // points where its arcs meet, which become vertices of the flat's outline, lie on no
        // outline it leaves, and no wall it leaves is split at one. Where the circle reaches no
        // gap, two halves from 0.
        let [s1, s2] = gap_span(za, zb, c, r).map_or([0.0, PI], |[lo, hi]| {
            let in_by = (hi - lo) / 4.0;
            [lo + in_by, hi - in_by]
        });
        let arc = |start: f64, sweep: f64| Seg2::Arc { center: c, radius: r, start, sweep };
        Loop2 { segs: vec![arc(s1, s2 - s1), arc(s2, TAU - (s2 - s1))] }
    } else {
        // Its sides run along the two bends, each `r` from the center.
        let k = r / cross.abs();
        Loop2::polygon(&[c + (u + w) * k, c + (w - u) * k, c - (u + w) * k, c + (u - w) * k])
    };
    Some(Region2 { outer: outer.ccw(), holes: Vec::new() })
}

/// The angles round `c` at which the circle of radius `r` lies in the gap past the corner of
/// two bends' zones `a` and `b`: beyond both zones' far lines, away from the panel both bends
/// hold. `[lo, hi]` with `lo < hi`, or `None` where the bends share no panel or the circle
/// doesn't reach past both lines at once.
///
/// A point `c + r (cos θ, sin θ)` lies past a zone's far line where `cos(θ − τ) > d / r`: `τ`
/// the angle of the zone's way out (from its near line to its far one, away from the shared
/// panel), `d` the far line's distance from `c` that way. So within `acos(d / r)` of `τ`.
fn gap_span(a: &Zone, b: &Zone, c: Vec2, r: f64) -> Option<[f64; 2]> {
    let shared = a.panels.iter().find(|p| b.panels.contains(p))?;
    let past = |z: &Zone| -> Option<(f64, f64)> {
        let ([n0, n1], [f0, f1]) = (z.near, z.far);
        let (near, far) = ((n0 + n1) * 0.5, (f0 + f1) * 0.5);
        let way = if z.panels.first() == Some(shared) { far - near } else { near - far };
        let out = way.normalized()?;
        let d = (far - c).dot(out);
        (d < r).then(|| (out.angle(), ((d / r).max(-1.0)).det_acos()))
    };
    let ((ta, wa), (tb, wb)) = (past(a)?, past(b)?);
    // `b`'s way taken within a half turn of `a`'s.
    let tb = ta + (tb - ta + PI).rem_euclid(TAU) - PI;
    let (lo, hi) = ((ta - wa).max(tb - wb), (ta + wa).min(tb + wb));
    (hi > lo).then_some([lo, hi])
}

/// What bounds a panel's material past a bend's end, in the band the bend takes there.
struct Overhang {
    /// It is a strip with an end of its own: the outline runs out past the bend's end and back to it
    /// inside the band, as round what a cut-out next to the bend left (#37295). A corner that widens
    /// towards the bend is none, however many edges it has (a chamfer, a round, a split side): its
    /// side runs on into the panel, or starts at the bend's end on the tangent line.
    strip: bool,
    /// It is a corner closed against another flange: an edge that a rip gave the panel bounds it
    /// towards the panel, or its side starts at the bend's end, which the closing put there. What
    /// goes with the bend there is the closing's, so nothing is said of it.
    closed: bool,
}

/// How an outline that ran out past a bend's end comes back to it inside the band.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Return {
    /// Round a strip: it turns up into the panel as at a cut-out's inner corner, sharp or rounded,
    /// before the panel's tangent line or after it came back along the bend.
    Strip,
    /// Up a side that starts at the bend's end on the panel's tangent line.
    TangentLine,
    /// On up a side that crosses the bend's end on its way into the panel, straight or curving in.
    Side,
}

/// An outline's edges as [`Overhang`] follows them, one after the other round the loop.
struct Course {
    /// Each edge's start: its length past the bend's end, and how far into the band it lies.
    at: Vec<(f64, f64)>,
    /// How far the outline turns at each edge's start, and along each edge, positive as at a convex
    /// corner of the panel.
    turn: Vec<(f64, f64)>,
    /// Where each edge that is no line turns along its way ([`outline_bends`]): the place, as
    /// `at`, and how far.
    bends: Vec<Vec<(Vec2, f64)>>,
    /// How deep each edge that is no line crosses the bend's end, in order along it.
    over: Vec<Vec<f64>>,
}

impl Course {
    /// Less than this (radians) is no turn: a point put on a straight side, to four decimals.
    const STRAIGHT: f64 = 1e-3;
    /// A cut-out's inner corner turns by this much or more (radians) within a length of the panel's
    /// reach under the bend, whether it is sharp or rounded. The side of a panel that widens towards
    /// the bend curves in far more gently, and a kink in it is far less.
    const INNER_CORNER: f64 = PI / 6.0;
    /// The same past an end of the strip's own, where a cut-out's far side may lean.
    const LEANING_CORNER: f64 = PI / 12.0;

    /// `end` is a line along the bend's end, past the outline both ways.
    fn of(outline: &[Seg2], end: Seg2, at: impl Fn(Vec2) -> (f64, f64)) -> Self {
        let place = |p: Vec2| {
            let (past, deep) = at(p);
            Vec2::new(past, deep)
        };
        let over = |s: &Seg2| {
            if matches!(s, Seg2::Line { .. }) {
                return Vec::new();
            }
            let mut met: Vec<(f64, f64)> = crossings(&[end], std::slice::from_ref(s)).into_iter().map(|c| (c.3, at(c.4).1)).collect();
            met.sort_by(|a, b| a.0.total_cmp(&b.0));
            met.into_iter().map(|(_, deep)| deep).collect()
        };
        Self {
            at: outline.iter().map(|s| at(s.start())).collect(),
            over: outline.iter().map(over).collect(),
            turn: outline_turns(outline),
            bends: outline_bends(outline).into_iter().map(|bends| bends.into_iter().map(|(p, turn)| (place(p), turn)).collect()).collect(),
        }
    }

    /// The ways the outline, having run out past the bend's end inside the band (`depth` deep, the
    /// panel's tangent line `tangent` into it), comes back to the bend's end inside it.
    fn returns(&self, depth: f64, tangent: f64) -> Vec<Return> {
        let n = self.at.len();
        // `i` edges on from `k`, forwards or backwards round the loop.
        let on = |k: usize, i: usize, fwd: bool| if fwd { (k + i) % n } else { (k + n - i % n) % n };
        let (past, within) = (|p: (f64, f64)| p.0 > EDGE_TOL, |d: f64| (-EDGE_TOL..=depth + EDGE_TOL).contains(&d));
        let mut found = Vec::new();
        for (k, &a) in self.at.iter().enumerate() {
            for fwd in [true, false] {
                let place = |i: usize| self.at.get(on(k, i, fwd)).copied().unwrap_or_default();
                // The turns at the place `i` edges on, and along the edge that leads there.
                let turns = |i: usize| {
                    let along = self.turn.get(on(k, if fwd { i - 1 } else { i }, fwd)).map_or(0.0, |t| t.1);
                    (self.turn.get(on(k, i, fwd)).map_or(0.0, |t| t.0), along)
                };
                // How deep the edge that leads to the place `i` edges on crosses the bend's end, one of
                // its ends being past that: a curve where it does so next to that end, not its chord (a
                // cut-out's rounded inner corner crosses further out than its chord, #38093).
                let crossing = |i: usize| {
                    let (p, q) = (place(i - 1), place(i));
                    let over = self.over.get(on(k, if fwd { i - 1 } else { i }, fwd)).map(Vec::as_slice).unwrap_or_default();
                    let starts_past = past(if fwd { p } else { q });
                    let met = if starts_past { over.first() } else { over.last() };
                    let along_the_chord =
                        || if (q.0 - p.0).abs() > EDGE_TOL { p.1 + (q.1 - p.1) * ((-p.0 / (q.0 - p.0)).clamp(0.0, 1.0)) } else { p.1 };
                    met.copied().unwrap_or_else(along_the_chord)
                };
                let out = crossing(1);
                if past(a) || !past(place(1)) || !within(out) {
                    continue;
                }
                let Some(back) = (2..=n).find(|&i| !past(place(i)) || place(i).1 < -EDGE_TOL) else { continue };
                let home = crossing(back);
                // Over the band's outer line, round the panel (a corner's side runs on into it, and
                // the outline comes back above the band), or the same way seen from its other end.
                if past(place(back)) || !within(home) || home <= out {
                    continue;
                }
                // On along what brought it back, to where that turns.
                let last = (back..back + n).find(|&i| turns(i).0.abs() > Self::STRAIGHT).unwrap_or(back);
                let sides: usize = (1..=last)
                    .map(|i| {
                        let (at, along) = turns(i);
                        usize::from(i < last && at > Self::STRAIGHT)
                            + usize::from(i > 1 && along > Self::STRAIGHT) * if along > 0.75 * PI { 2 } else { 1 }
                    })
                    .sum();
                // Back along the bend (at less than 1 : 2) somewhere in the band, round an end of the
                // strip's own, it may turn up as far past the tangent line again, or as deep as the bend's
                // relief: a closed corner's side is steeper. A strip's top does so before the cut-out's
                // rounded inner corner, which may cross the bend's end where it is steeper already.
                let runs_back = |p: (f64, f64), q: (f64, f64)| {
                    p.1.max(q.1) >= -EDGE_TOL && p.1.min(q.1) <= depth + EDGE_TOL && p.0 - q.0 > 2.0 * (q.1 - p.1).abs()
                };
                let own_end = sides > 1;
                let along_the_bend = own_end && ((2..=back).any(|i| runs_back(place(i - 1), place(i))) || runs_back(place(back - 1), (0.0, home)));
                let up_to = if along_the_bend { depth.max(2.0 * tangent) } else { tangent - EDGE_TOL };
                // Its way from there: on till it is that deep, so a round drawn as short lines is seen
                // whole.
                let mut path = Vec::new();
                for i in 1..n {
                    if i > last && place(i - 1).1 >= up_to {
                        break;
                    }
                    if i > 1 {
                        let bends = self.bends.get(on(k, if fwd { i - 1 } else { i }, fwd)).map(Vec::as_slice).unwrap_or_default();
                        if fwd { path.extend(bends) } else { path.extend(bends.iter().rev()) }
                    }
                    path.push((Vec2::new(place(i).0, place(i).1), turns(i).0));
                }
                path.retain(|(p, _)| (-EDGE_TOL..up_to).contains(&p.y));
                let corner = if own_end { Self::LEANING_CORNER } else { Self::INNER_CORNER };
                let strip = turns_in_within(&path, tangent) >= corner;
                let on_the_tangent_line = (back..=last).any(|i| within(place(i).1) && place(i).1 > tangent - EDGE_TOL);
                found.push(match () {
                    () if strip => Return::Strip,
                    () if on_the_tangent_line => Return::TangentLine,
                    () => Return::Side,
                });
            }
        }
        found
    }
}

impl Overhang {
    /// Of `region` (its outer loop's edges from `origins`) past `u` (the bend's end, or its relief's
    /// far side) the way of `out_dir`, between the two lines `band` across the bend, the one on the
    /// panel's side first; `line` is the panel's tangent line.
    fn of(region: &Region2, origins: &[EdgeFrom], place: &Rigid2, frame: &JointFrame, band: (f64, f64), line: f64, u: f64, out_dir: f64) -> Self {
        let depth = (band.0 - band.1).abs();
        // How far into the band a place across the bend lies, from the line away from the panel.
        let inward = |v: f64| (v - band.1) * (band.0 - band.1).signum();
        let outline: Vec<Seg2> = region.outer.segs.iter().map(|s| place.seg(s)).collect();
        // Along the bend's end, from as far off one way as nothing of the outline reaches to as far
        // the other.
        let b: Box2 = outline.iter().flat_map(|s| extremes(s, &[Vec2::X, Vec2::Y])).collect();
        let far = (b.min - frame.origin).len() + b.size().len() + 1.0;
        let end = Seg2::Line { a: frame.at(u, -far), b: frame.at(u, far) };
        let course = Course::of(&outline, end, |q| {
            let (x, v) = frame.coords(q);
            ((x - u) * out_dir, inward(v))
        });
        // How far in the panel's own edges past the end reach, and those a rip made.
        let (mut own, mut rip) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (k, (a, b)) in course.at.iter().zip(course.at.iter().cycle().skip(1)).enumerate() {
            if a.0.max(b.0) <= EDGE_TOL || a.1.max(b.1) < -EDGE_TOL || a.1.min(b.1) > depth + EDGE_TOL {
                continue;
            }
            let reach = if matches!(origins.get(k), Some(EdgeFrom::Rip(_))) { &mut rip } else { &mut own };
            *reach = reach.max(a.1.max(b.1).min(depth));
        }
        let by_rip = rip > own + EDGE_TOL;
        let returns = course.returns(depth, inward(line));
        let strip = returns.contains(&Return::Strip);
        // A corner is no strip, whatever its edges further out are (a flange set outside the edge
        // carries the panel on square past the corner).
        Self { strip: strip && !by_rip, closed: by_rip || (!strip && returns.contains(&Return::TangentLine)) }
    }
}

/// Where along a bend a panel's outline lies inside the band from `line` to `line + depth`
/// across it, in the flat: the least and greatest lengths along the bend, or `None` when none
/// of it does. Read off the outline's own segments, placed in the flat: the ends of each piece of
/// a segment inside the band (its own ends there, and where it crosses either of the band's
/// lines), and between them its points furthest along the bend and against it that lie in the
/// band: an arc's within its sweep (see [`extremes`]), any other curve's where its way runs
/// square to the bend (see [`square_to`]). A line's and an arc's crossings are found in closed
/// form, any other curve's by [`crossings`].
/// With a `lean`, lengths along the bend are measured from a line that runs `lean` along it for each
/// unit across, and is where it is at `line`.
fn band_extent(region: &Region2, place: &Rigid2, frame: &JointFrame, line: f64, depth: f64, lean: f64) -> Option<(f64, f64)> {
    let (lo, hi) = (line.min(line + depth) - EDGE_TOL, line.max(line + depth) + EDGE_TOL);
    // A point of the flat's length along the bend and its place across it.
    let uv = |q: Vec2| {
        let p = q - frame.origin;
        (p.dot(frame.along), p.dot(frame.toward_b))
    };
    let mut extent: Option<(f64, f64)> = None;
    let mut take = |u: f64, v: f64| {
        let u = u - lean * (v - line);
        extent = Some(extent.map_or((u, u), |(a, b)| (a.min(u), b.max(u))));
    };
    let way = frame.along - frame.toward_b * lean;
    for s in region.outer.segs.iter().map(|s| place.seg(s)) {
        // Its ends, and its points furthest along the bend and against it between them, where they
        // lie in the band: an arc's on its circle, any other curve's where its way runs square to
        // the bend (its control points lie off it).
        let points = match s {
            Seg2::Line { .. } | Seg2::Arc { .. } => extremes(&s, &[way]),
            _ => std::iter::once(s.start()).chain(square_to(&s, way).into_iter().map(|t| s.point_at(t))).chain([s.end()]).collect(),
        };
        for (u, v) in points.into_iter().map(uv) {
            if (lo..=hi).contains(&v) {
                take(u, v);
            }
        }
        // Where it crosses the band's lines.
        match s {
            Seg2::Line { a, b } => {
                // The line clipped to the band.
                let ((u_a, v_a), (u_b, v_b)) = (uv(a), uv(b));
                let at = |v: f64| {
                    if (v_b - v_a).abs() > 1e-15 { u_a + (u_b - u_a) * (v - v_a) / (v_b - v_a) } else { u_a }
                };
                let (t0, t1) = (v_a.min(v_b).max(lo), v_a.max(v_b).min(hi));
                if t0 <= t1 {
                    take(at(t0), t0);
                    take(at(t1), t1);
                }
            }
            Seg2::Arc { center, radius, start, sweep } => {
                // The circle meets the line `level` across the bend `half` either way along it
                // from the center's foot there.
                let (u_c, v_c) = uv(center);
                for level in [lo, hi] {
                    let off = level - v_c;
                    if off.abs() > radius {
                        continue;
                    }
                    let half = (radius * radius - off * off).sqrt();
                    for k in [-1.0, 1.0] {
                        if on_arc(frame.toward_b * off + frame.along * (half * k), start, sweep) {
                            take(u_c + half * k, level);
                        }
                    }
                }
            }
            _ => {
                // A line along the bend at each of the band's lines, far enough past the curve
                // by a box that holds it (see [`extremes`]).
                let b: Box2 = extremes(&s, &[Vec2::X, Vec2::Y]).into_iter().collect();
                let far = (b.min - frame.origin).len() + b.size().len() + 1.0;
                for level in [lo, hi] {
                    let o = frame.origin + frame.toward_b * level;
                    let across = [Seg2::Line { a: o - frame.along * far, b: o + frame.along * far }];
                    for c in crossings(&across, std::slice::from_ref(&s)) {
                        let (u, v) = uv(c.4);
                        take(u, v);
                    }
                }
            }
        }
    }
    extent
}

/// Where the straight side of panel `panel`'s outline that leaves a joint's zone at `(u, v)`, along
/// the joint and across it, ends: `way` (1 or -1) is the way across the joint it runs on from there.
/// `None` where no straight side does.
fn side_end(sheet: &Sheet, panel: usize, place: &Rigid2, frame: &JointFrame, (u, v): (f64, f64), way: f64) -> Option<(f64, f64)> {
    // Seen from the joint's frame: along it is x, and across it, toward the `b` panel, is -y.
    let seen = place.then(&Rigid2::onto(frame.origin, frame.along, Vec2::ZERO, Vec2::X)?);
    let uv = |q: Vec2| {
        let p = seen.point(q);
        (p.x, -p.y)
    };
    sheet.panels.get(panel)?.region.outer.segs.iter().find_map(|s| {
        let Seg2::Line { a, b } = *s else { return None };
        let (a, b) = (uv(a), uv(b));
        let (from, to) = if (b.1 - a.1) * way > 0.0 { (a, b) } else { (b, a) };
        let runs = (to.1 - v) * way > EDGE_TOL && (from.1 - v) * way <= EDGE_TOL;
        (runs && (from.0 + (to.0 - from.0) * (v - from.1) / (to.1 - from.1) - u).abs() <= REACH_TOL).then_some(to)
    })
}

/// How far panel `panel`'s region reaches across a joint from its anchor `at` there: what a bend
/// relief beside it runs on past. A curved panel's is not measured yet (none).
fn panel_across(sheet: &Sheet, panel: usize, at: &Anchor) -> Result<f64, Refusal> {
    let p = sheet.panels.get(panel).ok_or(Refusal::NoPanel(panel))?;
    if p.surface != Surface::Plane || p.region.outer.segs.is_empty() {
        return Ok(0.0);
    }
    // Across the joint is square to the anchor: the outline's points furthest that way and
    // against it (see [`extremes`]).
    let pts = p.region.outer.segs.iter().flat_map(|s| extremes(s, &[at.dir.perp()]));
    Ok(pts.map(|q| (q - at.origin).cross(at.dir).abs()).fold(0.0, f64::max))
}

/// How far a panel's material reaches: the diagonal of its region's bounding box, which bounds
/// how far along a joint a trimmed tail must go.
fn panel_reach(sheet: &Sheet, panel: usize) -> Result<f64, Refusal> {
    let region = &sheet.panels.get(panel).ok_or(Refusal::NoPanel(panel))?.region;
    if region.outer.segs.is_empty() {
        return Ok(0.0);
    }
    Ok(loop_box(&region.outer).size().len())
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    use super::{JointFrame, band_extent, crossings, crossings_of, meetings, prune, square_to};
    use crate::flat::Rigid2;
    use cad_values::Vec2;
    use cad_values::{Loop2, Region2, Seg2};

    /// #34064 (review): the bump (493, 0), (497, 2), (497, 4), (493, 6) with weights 2·10⁻⁶, 10⁶,
    /// 10⁶, 2·10⁻⁶ turns back along x half way, by its symmetry, at `x = 493 + Σ B_i w_i (x_i −
    /// 493) / Σ B_i w_i = 493 + 3·10⁶ / (7.5·10⁵ + 5·10⁻⁷)`, within 3·10⁻¹² of 497. Over the
    /// largest weight its slope's coefficients are 2.4·10⁻¹¹, 1.2·10⁻¹¹, 0, −1.2·10⁻¹¹,
    /// −2.4·10⁻¹¹, all under the floor the controls' size set (about 5.6·10⁻¹¹), which read it as
    /// constant and gave only its ends: a band holding the bump reached x = 493, not 497. On the
    /// 493 × 60 panel with this bump on its right side, the band from −4 to 2 across (y −2..4)
    /// holds that turn (y = 3 there by the symmetry) and reaches 0 to 497 along.
    #[test]
    fn a_bump_of_weights_far_apart_turns_half_way() {
        let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
        p[..4].copy_from_slice(&[Vec2::new(493.0, 0.0), Vec2::new(497.0, 2.0), Vec2::new(497.0, 4.0), Vec2::new(493.0, 6.0)]);
        let mut w = [0.0; cad_values::MAX_BEZIER_CTRL];
        w[..4].copy_from_slice(&[2e-6, 1e6, 1e6, 2e-6]);
        let bump = Seg2::Rational { n: 3, p, w };
        let ts = square_to(&bump, Vec2::new(1.0, 0.0));
        let half = ts.iter().find(|t| (*t - 0.5).abs() < 1e-9).unwrap_or_else(|| panic!("{ts:?}"));
        assert!(bump.point_at(*half).dist(Vec2::new(497.0, 3.0)) < 1e-9, "{:?}", bump.point_at(*half));
        let segs = vec![
            Seg2::Line { a: Vec2::ZERO, b: Vec2::new(493.0, 0.0) },
            bump,
            Seg2::Line { a: Vec2::new(493.0, 6.0), b: Vec2::new(493.0, 60.0) },
            Seg2::Line { a: Vec2::new(493.0, 60.0), b: Vec2::new(0.0, 60.0) },
            Seg2::Line { a: Vec2::new(0.0, 60.0), b: Vec2::ZERO },
        ];
        let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        let frame = JointFrame { origin: Vec2::ZERO, along: Vec2::X, toward_b: Vec2::new(0.0, -1.0) };
        let whole = band_extent(&region, &Rigid2::IDENTITY, &frame, -4.0, 6.0, 0.0);
        assert!(whole.is_some_and(|(lo, hi)| lo.abs() < 1e-12 && (hi - 497.0).abs() < 1e-9), "{whole:?}");
    }

    /// #34064: a rational bump, controls (93, 0), (97, 2), (97, 4), (93, 6), turns back along x
    /// half way (t = 1/2 by its symmetry, x = 96.43) with weights 1, 2, 2, 1 at any common
    /// scale: with them all 10⁻⁸ its slope's numerator was under the rounding floor and only the
    /// ends were found.
    #[test]
    fn a_rational_bump_turns_half_way_at_any_weight_scale() {
        let mut p = [Vec2::ZERO; cad_values::MAX_BEZIER_CTRL];
        p[..4].copy_from_slice(&[Vec2::new(93.0, 0.0), Vec2::new(97.0, 2.0), Vec2::new(97.0, 4.0), Vec2::new(93.0, 6.0)]);
        for scale in [1.0, 1e-8] {
            let mut w = [0.0; cad_values::MAX_BEZIER_CTRL];
            w[..4].copy_from_slice(&[scale, 2.0 * scale, 2.0 * scale, scale]);
            let ts = square_to(&Seg2::Rational { n: 3, p, w }, Vec2::new(1.0, 0.0));
            assert!(ts.iter().any(|t| (t - 0.5).abs() < 1e-9), "{scale}: {ts:?}");
        }
    }
    use solidcraft_math::prelude::*;

    /// Where a panel's outline lies inside a band across a bend is read off its own curves. The
    /// bend runs along x from the origin, the other panel toward −y, so a band from `line` to
    /// `line + depth` across holds y from −`line` − `depth` to −`line` (and a millionth past
    /// each). The panel is a 93 × 60 rectangle above y = 0 with a bump on its right side: a half
    /// turn of radius 3 round (93, 3), from (93, 0) out through (96, 3) to (93, 6). The band from
    /// −4 to 2 across (y −2..4) holds the bump's furthest point (96, 3): 0 to 96 along. The band
    /// from −6 to −5 (y 5..6) holds the left side at x 0, and the bump from its end (93, 6) to
    /// where it crosses the band's edge a millionth below y = 5: x = 93 + √(9 − (2 − 1e-6)²), √5
    /// (2.2360…) and 9e-7 past 93. Chords 1e-3 inside the arc would read either short.
    #[test]
    fn a_bands_extent_is_read_off_the_outlines_curves() {
        let segs = vec![
            Seg2::Line { a: Vec2::ZERO, b: Vec2::new(93.0, 0.0) },
            Seg2::Arc { center: Vec2::new(93.0, 3.0), radius: 3.0, start: -FRAC_PI_2, sweep: PI },
            Seg2::Line { a: Vec2::new(93.0, 6.0), b: Vec2::new(93.0, 60.0) },
            Seg2::Line { a: Vec2::new(93.0, 60.0), b: Vec2::new(0.0, 60.0) },
            Seg2::Line { a: Vec2::new(0.0, 60.0), b: Vec2::ZERO },
        ];
        let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        let frame = JointFrame { origin: Vec2::ZERO, along: Vec2::X, toward_b: Vec2::new(0.0, -1.0) };
        let near = |a: &Option<(f64, f64)>, b: (f64, f64)| a.is_some_and(|a| (a.0 - b.0).abs() < 1e-12 && (a.1 - b.1).abs() < 1e-12);
        let whole = band_extent(&region, &Rigid2::IDENTITY, &frame, -4.0, 6.0, 0.0);
        assert!(near(&whole, (0.0, 96.0)), "{whole:?}");
        let top = band_extent(&region, &Rigid2::IDENTITY, &frame, -6.0, 1.0, 0.0);
        let reach = 93.0 + (9.0 - (2.0 - 1e-6f64).det_powi(2)).sqrt();
        assert!(near(&top, (0.0, reach)), "{top:?}");
    }

    /// A curve's furthest point along a bend counts where it lies in the band, between its ends.
    /// The panel above with its bump a cubic instead, (93, 0), (97, 2), (97, 4), (93, 6): it is
    /// x = 93 + 12 t (1 − t), y = 6 t, and its rate along x, 12 (1 − 2 t), is zero at t = 1/2, at
    /// (96, 3). The band from −4 to 2 across (y −2..4) reaches 96 there, though the cubic's ends
    /// reach 93 and it leaves the band (t = (4 + 1e-6)/6) at 93 + (8 − 2e-6 − 1e-12)/3, 95.67. The
    /// band from −6 to −5 (y 5..6) leaves (96, 3) out: it reaches where the cubic crosses its edge
    /// a millionth below y = 5, t = (5 − 1e-6)/6, x = 93 + 12 t (1 − t) = 93 + (5 + 4e-6 − 1e-12)/3
    /// (94.666668), past the cubic's end at 93.
    #[test]
    fn a_bands_extent_holds_a_curves_furthest_point_between_its_ends() {
        let segs = vec![
            Seg2::Line { a: Vec2::ZERO, b: Vec2::new(93.0, 0.0) },
            Seg2::Cubic { p0: Vec2::new(93.0, 0.0), p1: Vec2::new(97.0, 2.0), p2: Vec2::new(97.0, 4.0), p3: Vec2::new(93.0, 6.0) },
            Seg2::Line { a: Vec2::new(93.0, 6.0), b: Vec2::new(93.0, 60.0) },
            Seg2::Line { a: Vec2::new(93.0, 60.0), b: Vec2::new(0.0, 60.0) },
            Seg2::Line { a: Vec2::new(0.0, 60.0), b: Vec2::ZERO },
        ];
        let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
        let frame = JointFrame { origin: Vec2::ZERO, along: Vec2::X, toward_b: Vec2::new(0.0, -1.0) };
        let near = |a: &Option<(f64, f64)>, b: (f64, f64), tol: f64| a.is_some_and(|a| (a.0 - b.0).abs() < tol && (a.1 - b.1).abs() < tol);
        let whole = band_extent(&region, &Rigid2::IDENTITY, &frame, -4.0, 6.0, 0.0);
        assert!(near(&whole, (0.0, 96.0), 1e-12), "{whole:?}");
        let top = band_extent(&region, &Rigid2::IDENTITY, &frame, -6.0, 1.0, 0.0);
        let reach = 93.0 + (5.0 + 4e-6 - 1e-12) / 3.0;
        assert!(near(&top, (0.0, reach), 1e-9), "{top:?}");
    }

    /// Two crossings inside one sixteenth of a curve are both found. The parabola from
    /// (0, 0.0008) with control point (0.5, −0.0292) to (1, 0.9408) is x = t,
    /// y = (t − 0.02)(t − 0.04): it dips under y = 0 between x = 0.02 and x = 0.04, both inside its
    /// first sixteenth (t up to 0.0625), whose ends (y = 0.0008 and 0.00095625) are both above the
    /// line, so a chord there crossed nothing. The line y = 0 from (−1, 0) to (2, 0) meets it at
    /// both, x + 1 thirds along: 0.34 and 0.3466…. The same line as a cubic (its control points
    /// evenly along it, so the same parameter) is a curve, and meets it at both too.
    #[test]
    fn two_crossings_in_one_sixteenth_of_a_curve_are_both_found() {
        let dip = Seg2::Conic { a: Vec2::new(0.0, 0.0008), apex: Vec2::new(0.5, -0.0292), b: Vec2::new(1.0, 0.9408), w: 1.0 };
        let line = Seg2::Line { a: Vec2::new(-1.0, 0.0), b: Vec2::new(2.0, 0.0) };
        let straight = Seg2::Cubic { p0: Vec2::new(-1.0, 0.0), p1: Vec2::ZERO, p2: Vec2::new(1.0, 0.0), p3: Vec2::new(2.0, 0.0) };
        for across in [line, straight] {
            let mut found = crossings(&[across], &[dip]);
            found.sort_by(|p, q| p.4.x.total_cmp(&q.4.x));
            assert_eq!(found.len(), 2, "{across:?}: {found:?}");
            for (c, x) in found.iter().zip([0.02, 0.04]) {
                assert!(c.4.dist(Vec2::new(x, 0.0)) < 1e-12, "{across:?}: {found:?}");
                assert!((c.1 - (x + 1.0) / 3.0).abs() < 1e-12 && (c.3 - x).abs() < 1e-12, "{across:?}: {found:?}");
            }
        }
    }

    /// Two whole circles of radius 1 about (0, 0) and (1, 0), each from its own 0°, cross at
    /// (1/2, ±√3/2): 60° and 300° round the first, a sixth and five sixths of the way, and 120°
    /// and 240° round the second, a third and two thirds of the way.
    #[test]
    fn two_circles_cross_where_they_should_on_each() {
        let a = Seg2::Arc { center: Vec2::ZERO, radius: 1.0, start: 0.0, sweep: TAU };
        let b = Seg2::Arc { center: Vec2::new(1.0, 0.0), radius: 1.0, start: 0.0, sweep: TAU };
        let mut found = crossings(&[a], &[b]);
        found.sort_by(|p, q| q.4.y.total_cmp(&p.4.y));
        let h = 3f64.sqrt() / 2.0;
        assert_eq!(found.len(), 2, "{found:?}");
        for (c, (u, v, x)) in found.iter().zip([(1.0 / 6.0, 1.0 / 3.0, Vec2::new(0.5, h)), (5.0 / 6.0, 2.0 / 3.0, Vec2::new(0.5, -h))]) {
            assert!((c.1 - u).abs() < 1e-12 && (c.3 - v).abs() < 1e-12 && c.4.dist(x) < 1e-12, "{found:?}");
        }
    }

    /// [`crossings`] as it was before the sweep: every pair of the full double loop.
    fn crossings_full(a: &[Seg2], b: &[Seg2]) -> Vec<(usize, f64, usize, f64, Vec2)> {
        let pairs = prune::all_pairs(a.len(), b.len());
        crossings_of(a, b, &pairs)
    }

    /// [`crossings`] as it was written before the sweep, kept as it stood: the reference the
    /// sweep is held to.
    fn crossings_old(a: &[Seg2], b: &[Seg2]) -> Vec<(usize, f64, usize, f64, Vec2)> {
        let mut out: Vec<(usize, f64, usize, f64, Vec2)> = Vec::new();
        for (ia, sa) in a.iter().enumerate() {
            for (ib, sb) in b.iter().enumerate() {
                prune::count::pair();
                for (mut u, mut v) in meetings(sa, sb) {
                    for _ in 0..20 {
                        let f = sa.point_at(u) - sb.point_at(v);
                        let (du, dv) = (sa.derivative(u), sb.derivative(v));
                        let det = du.cross(-dv);
                        if f.len() <= 1e-13 || det.abs() <= 1e-300 {
                            break;
                        }
                        let (step_u, step_v) = ((-f).cross(-dv) / det, du.cross(-f) / det);
                        (u, v) = ((u + step_u).clamp(0.0, 1.0), (v + step_v).clamp(0.0, 1.0));
                    }
                    let x = sa.point_at(u);
                    let fresh = out.iter().all(|c| c.4.dist(x) > super::ON_OUTLINE);
                    if x.dist(sb.point_at(v)) <= super::ON_OUTLINE && fresh {
                        out.push((ia, u, ib, v, x));
                    }
                }
            }
        }
        out
    }

    type Bits = Vec<(usize, u64, usize, u64, u64, u64)>;

    fn bits(c: &[(usize, f64, usize, f64, Vec2)]) -> Bits {
        c.iter().map(|c| (c.0, c.1.to_bits(), c.2, c.3.to_bits(), c.4.x.to_bits(), c.4.y.to_bits())).collect()
    }

    /// Runs the sweep and the old loops on `a` and `b` and asks for the same, to the bit, in the
    /// same order; returns the counts `(old pairs, new pairs, old meetings, new meetings)`.
    fn same(a: &[Seg2], b: &[Seg2]) -> (u64, u64, u64, u64) {
        prune::count::reset();
        let old = crossings_old(a, b);
        let (old_pairs, old_meetings) = prune::count::get();
        prune::count::reset();
        let new = crossings(a, b);
        let (new_pairs, new_meetings) = prune::count::get();
        prune::count::reset();
        let full = crossings_full(a, b);
        assert_eq!(bits(&old), bits(&new), "a: {a:?}\nb: {b:?}");
        assert_eq!(bits(&old), bits(&full), "the full loop through the pair list differs");
        assert!(new_pairs <= old_pairs && new_meetings <= old_meetings);
        (old_pairs, new_pairs, old_meetings, new_meetings)
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }
    }

    /// Far-off segments that bring a call past the few pairs the sweep is not asked for.
    fn filler(n: usize, at: f64) -> Vec<Seg2> {
        (0..n).map(|i| line((at + i as f64, at), (at + i as f64 + 0.5, at + 0.25))).collect()
    }

    #[test]
    fn crossings_of_random_edges_are_those_of_the_full_loop_to_the_bit() {
        let mut r = prune::sample::Rng(0x2545_F491_4F6C_DD1D);
        let mut found = 0;
        for round in 0..300 {
            let (na, nb) = (r.below(30), r.below(30));
            let (a, b) = (prune::sample::segs(&mut r, na, round % 4 == 0), prune::sample::segs(&mut r, nb, round % 5 == 0));
            same(&a, &b);
            found += crossings(&a, &b).len();
        }
        assert!(found > 500, "the random edges meet too seldom to say anything: {found}");
    }

    #[test]
    fn crossings_of_edges_that_touch_at_the_tolerance_are_those_of_the_full_loop() {
        let t = super::ON_OUTLINE;
        for gap in [0.0, t * 0.5, t * 0.999, t, t * 1.001, t * 2.0, t * 3.0, 1e-3] {
            // A line standing on another's end or middle, `gap` short of it or past it.
            for (a, b) in [
                (line((0.0, 0.0), (1.0, 0.0)), line((0.5, gap), (0.5, 1.0))),
                (line((0.0, 0.0), (1.0, 0.0)), line((0.5, -gap), (0.5, -1.0))),
                (line((0.0, 0.0), (1.0, 0.0)), line((1.0 + gap, 0.0), (2.0, 1.0))),
                (line((0.0, 0.0), (1.0, 0.0)), line((1.0 + gap, 0.0), (2.0, 0.0))),
                (line((0.0, 0.0), (1.0, 0.0)), line((0.2, gap), (0.9, gap))),
            ] {
                let (mut aa, mut bb) = (vec![a], vec![b]);
                aa.extend(filler(5, 100.0));
                bb.extend(filler(5, 200.0));
                same(&aa, &bb);
                same(&[a], &[b]);
            }
        }
        // A pair `ON_OUTLINE` or less apart is one the sweep hands to the predicate.
        let a = [line((0.0, 0.0), (1.0, 0.0))];
        let b = [line((0.5, super::ON_OUTLINE), (0.5, 1.0))];
        let boxes = |s: &[Seg2]| s.iter().map(prune::seg_box).collect::<Vec<_>>();
        assert_eq!(prune::candidates(&boxes(&a), &boxes(&b), 2.0 * super::ON_OUTLINE), Some(vec![(0, 0)]));
    }

    #[test]
    fn crossings_of_overlapping_collinear_zero_length_and_duplicate_edges_are_the_full_loops() {
        let long = line((0.0, 0.0), (4.0, 0.0));
        let mut aa = vec![long, line((1.0, 0.0), (3.0, 0.0)), line((2.0, 0.0), (2.0, 0.0)), long, line((4.0, 0.0), (0.0, 0.0))];
        let mut bb =
            vec![line((1.0, 0.0), (5.0, 0.0)), line((2.0, 0.0), (2.0, 0.0)), line((2.0, -1.0), (2.0, 1.0)), long, line((2.0, 1e-7), (2.0, 1.0))];
        aa.extend(filler(3, 50.0));
        bb.extend(filler(3, 60.0));
        same(&aa, &bb);
        same(&bb, &aa);
        same(&aa, &aa);
        same(&[line((1.0, 1.0), (1.0, 1.0))], &[line((1.0, 1.0), (1.0, 1.0))]);
    }

    #[test]
    fn crossings_with_edges_that_are_not_numbers_or_huge_run_the_full_loop() {
        let bad = [
            line((f64::NAN, 0.0), (1.0, 1.0)),
            line((0.0, 0.0), (f64::INFINITY, 1.0)),
            line((0.0, 0.0), (1e12, 1e12)),
            line((-1e300, 0.0), (1e300, 0.0)),
            Seg2::Arc { center: Vec2::ZERO, radius: f64::NAN, start: 0.0, sweep: 1.0 },
            Seg2::Conic { a: Vec2::ZERO, apex: Vec2::new(1.0, 1.0), b: Vec2::new(2.0, 0.0), w: -1.0 },
        ];
        for s in bad {
            let mut aa = vec![s];
            aa.extend(filler(5, 0.0));
            let mut bb = vec![line((0.0, 1.0), (3.0, 0.0))];
            bb.extend(filler(5, 0.0));
            same(&aa, &bb);
            same(&bb, &aa);
        }
    }

    #[test]
    fn crossings_of_curves_are_those_of_the_full_loop() {
        let arc = Seg2::Arc { center: Vec2::new(1.0, 0.0), radius: 1.0, start: 0.0, sweep: PI };
        let conic = Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(1.0, 2.0), b: Vec2::new(2.0, 0.0), w: 0.7 };
        let cubic = Seg2::Cubic { p0: Vec2::new(0.0, 0.5), p1: Vec2::new(0.5, 3.0), p2: Vec2::new(1.5, -2.0), p3: Vec2::new(2.0, 0.5) };
        let (mut aa, mut bb) = (vec![arc, conic, cubic], vec![line((0.0, 0.5), (2.0, 0.5)), conic, arc, cubic]);
        aa.extend(filler(4, 30.0));
        bb.extend(filler(4, 40.0));
        let (.., new_meetings) = same(&aa, &bb);
        assert!(new_meetings < 7 * 8);
        assert!(!crossings(&aa, &bb).is_empty());
    }

    /// Counts the work on an unfolding of many pieces: the two long edge chains of a run of
    /// pieces laid side by side, whose edges cross only where neighbours do. Prints the pairs the
    /// predicate was asked about and the calls of `meetings`, before the sweep and after.
    /// `cargo test --profile profiling -p solidcraft-feature-sheet-metal --lib -- --ignored --nocapture crossings_count`
    #[test]
    #[ignore = "prints counts; run by hand"]
    fn crossings_count_before_and_after_on_a_long_unfolding() {
        for n in [100_usize, 400, 1600] {
            // A zigzag of n teeth along x, and the chain of the next piece, a tooth out of step,
            // so that every tooth of the one crosses two of the other.
            let tooth = |i: usize, shift: f64, up: f64| {
                let x = i as f64 * 2.0 + shift;
                [line((x, 0.0), (x + 1.0, up)), line((x + 1.0, up), (x + 2.0, 0.0))]
            };
            let a: Vec<Seg2> = (0..n).flat_map(|i| tooth(i, 0.0, 3.0)).collect();
            let b: Vec<Seg2> = (0..n).flat_map(|i| tooth(i, 1.0, 2.0)).collect();
            let (op, np, om, nm) = same(&a, &b);
            println!("{} x {} edges: pairs tested {op} -> {np}, meetings {om} -> {nm}, crossings {}", a.len(), b.len(), crossings(&a, &b).len());
        }
    }
}
