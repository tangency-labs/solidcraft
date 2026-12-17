//! Exact planar booleans on closed loops of lines and arcs, and the sweep of a toolpath at one
//! depth.
//!
//! A region is a set of closed loops of [`Piece`]s, outer loops counter-clockwise and holes
//! clockwise, so the region is always on the left of every piece. Union, intersection and
//! difference are found the elementary way: both operands are cut at every crossing, the piece
//! between two consecutive cuts is classified by its midpoint (inside or outside the other
//! operand), and the pieces the operation keeps are chained end to start into loops. The point
//! test is an exact winding count: the signed crossings of a ray from the point, solved for a
//! line and for an arc (where `y(θ) = p.y` is one arcsine), with a crossing at a joint counted
//! once and an arc end on the ray is half-open like a line's (owned when the arc is above the ray
//! just inside it), with a grazing end taking the second-order side — which does not depend on the
//! direction of travel — so a cusp the ray runs through still balances. Nothing here approximates a
//! boundary by a polygon.
//!
//! **Coincident edges** — a wall both operands share — are the case crossings cannot report. A
//! piece is *shared* when its two ends and its middle all lie on one piece of the other operand
//! and the tangents agree; it is *same-sided* when those tangents point the same way, that is
//! when both interiors are on the same side of the wall. Per operation:
//!
//! - union and intersection keep a shared wall once, as the first operand has it, when the two
//!   operands are same-sided, and drop it when they are opposite-sided (there it is interior to
//!   the result);
//! - difference keeps a shared wall as the first operand has it when the operands are
//!   opposite-sided (it still bounds what is left), and drops it when they are same-sided: there
//!   the wall lies inside the region being cut away.
//!
//! Every kept piece has the result on its left, so a chain that meets several pieces at a pinch
//! takes the right-most one. That is what makes two squares touching at one corner a single
//! loop rather than two.
//!
//! All the counts are bounded: the pieces of an operand, the pieces after cutting, and the loops
//! of a result, each with its own [`CamError::TooLarge`]. The output is canonical — loops and
//! their start pieces are ordered by geometry — so equal inputs give byte-identical
//! [`Region::to_regions`]. Pieces shorter than the distance the loops close at are dropped: a
//! wall that thin cannot be carried, and the chain closes over the gap they leave.

#![allow(dead_code)] // nothing outside this module calls it yet: the tests and the
// remaining-region work that follows are its only users.

use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::path::{Move, Toolpath, arc_sweep};
use crate::piece::{Piece, turn};
use crate::tool::Tool;
use crate::{CamError, Result, invalid};

/// Most boundary pieces one operand may have.
const MAX_OPERAND_PIECES: usize = 4000;
/// Most pieces the operands may become once cut where they cross.
const MAX_SPLIT_PIECES: usize = 200_000;
/// Most loops one result may have.
const MAX_LOOPS: usize = 50_000;
/// How far apart a loop's consecutive pieces may start and end (mm).
const JOIN_TOL: f64 = 1e-6;
/// A point this close to a piece counts as on it (mm).
const ON_TOL: f64 = 1e-9;
/// Loops enclosing less than this are dropped (mm²).
pub(crate) const MIN_AREA: f64 = 1e-9;
/// A move ending within this of a depth is at that depth (mm), as in the engagement analysis.
const LEVEL_TOL: f64 = 1e-6;
/// A move whose path is shorter than this does not travel in XY (mm).
const STILL: f64 = 1e-9;

/// A planar area bounded by lines and arcs. Each face is an outer loop and its holes.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Region {
    faces: Vec<Face>,
}

#[derive(Clone, Debug, PartialEq)]
struct Face {
    outer: Vec<Piece>,
    holes: Vec<Vec<Piece>>,
}

impl Region {
    /// The boundary of `regions` as lines and arcs. `tol`: chord error allowed where a spline or
    /// conic boundary is followed by lines. An empty list is the empty region.
    ///
    /// The regions, and the loops of one region, must not overlap each other: this turns their
    /// boundaries into loops, it does not union them (use [`Region::union`] for that). A loop
    /// enclosing less than [`MIN_AREA`] is refused, since no area that small can be told from a
    /// sliver of arithmetic.
    pub fn from_regions(regions: &[Region2], tol: f64) -> Result<Region> {
        if !(tol > 0.0) || !tol.is_finite() {
            return invalid("the tolerance must be above 0");
        }
        let mut loops = Vec::new();
        let mut total = 0usize;
        for region in regions {
            for (lp, ccw) in std::iter::once((&region.outer, true)).chain(region.holes.iter().map(|h| (h, false))) {
                let pieces = loop_pieces(lp, tol)?;
                total += pieces.len();
                if total > MAX_OPERAND_PIECES {
                    return Err(CamError::TooLarge(format!("the regions have more than {MAX_OPERAND_PIECES} pieces")));
                }
                let area: f64 = pieces.iter().map(Piece::area_term).sum();
                if !(area.abs() > MIN_AREA) {
                    return invalid("a region encloses no area");
                }
                loops.push(if (area > 0.0) == ccw { pieces } else { reversed(&pieces) });
            }
        }
        canonical(loops)
    }

    /// A region from loops that are already its boundary: counter-clockwise outer loops and
    /// clockwise holes, the region on their left. [`Region::from_regions`] re-orients each loop by
    /// its declared role — outer or hole — so it cannot carry loops that offsetting has already
    /// oriented; the clipping of a grown remaining region needs exactly that.
    pub(crate) fn from_loops(loops: Vec<Vec<Piece>>) -> Result<Region> {
        canonical(loops)
    }

    /// Everything in either region.
    pub fn union(&self, other: &Region) -> Result<Region> {
        operate(self, other, Op::Union)
    }

    /// Only what is in both regions.
    pub fn intersection(&self, other: &Region) -> Result<Region> {
        operate(self, other, Op::Intersection)
    }

    /// `self` with `other` cut away.
    pub fn difference(&self, other: &Region) -> Result<Region> {
        operate(self, other, Op::Difference)
    }

    pub fn is_empty(&self) -> bool {
        self.faces.is_empty()
    }

    /// The exact area: outer loops count positive, holes negative. A result narrower than
    /// [`JOIN_TOL`] (1e-6 mm) is merged with what it borders, so the area is exact only to within
    /// that: a 10 mm wall against a copy offset by 1e-6 mm reports 5d instead of 10d for the
    /// d-wide strip, an error of at most about 1e-5 mm² in that case.
    pub fn area(&self) -> f64 {
        self.pieces().map(Piece::area_term).sum()
    }

    /// Whether `p` is inside, by the exact winding count over the loops.
    pub fn contains(&self, p: Vec2) -> bool {
        self.winding(p).round() != 0.0
    }

    /// The region as well-formed [`Region2`]s: one per face, its holes oriented clockwise and
    /// its arcs kept as arcs.
    pub fn to_regions(&self) -> Vec<Region2> {
        self.faces
            .iter()
            .map(|f| Region2 {
                outer: Loop2 { segs: f.outer.iter().map(|p| p.seg()).collect() },
                holes: f.holes.iter().map(|h| Loop2 { segs: h.iter().map(|p| p.seg()).collect() }).collect(),
            })
            .collect()
    }

    fn pieces(&self) -> impl Iterator<Item = &Piece> {
        self.faces.iter().flat_map(|f| f.outer.iter().chain(f.holes.iter().flatten()))
    }

    fn winding(&self, p: Vec2) -> f64 {
        self.pieces().map(|piece| crossings(piece, p)).sum()
    }
}

/// A boundary loop as lines and arcs; other curves are followed by lines within `tol`.
fn loop_pieces(lp: &Loop2, tol: f64) -> Result<Vec<Piece>> {
    let mut out = Vec::new();
    for seg in &lp.segs {
        match *seg {
            Seg2::Line { a, b } => {
                if a.dist(b) > STILL {
                    out.push(Piece::Line { a, b });
                }
            }
            Seg2::Arc { center, radius, start, sweep } => {
                if !(radius > 0.0) || !radius.is_finite() {
                    return invalid("an arc has no radius");
                }
                if !sweep.is_finite() || sweep.abs() > TAU + 1e-9 {
                    return invalid("an arc sweeps more than a full turn");
                }
                if sweep.abs() > 1e-12 {
                    out.push(Piece::Arc { c: center, r: radius, a0: start, sweep });
                }
            }
            _ => {
                for w in seg.polyline(tol).windows(2) {
                    if let [a, b] = *w
                        && a.dist(b) > STILL
                    {
                        out.push(Piece::Line { a, b });
                    }
                }
            }
        }
        if out.len() > MAX_OPERAND_PIECES {
            return Err(CamError::TooLarge(format!("a profile has more than {MAX_OPERAND_PIECES} pieces")));
        }
    }
    if out.is_empty() {
        return invalid("a profile is empty");
    }
    if !out.iter().all(Piece::is_finite) {
        return invalid("a profile has a coordinate that is not a finite number");
    }
    if out.iter().zip(out.iter().cycle().skip(1)).any(|(a, b)| a.end().dist(b.start()) > JOIN_TOL) {
        return invalid("a profile is not closed");
    }
    Ok(out)
}

fn reversed(lp: &[Piece]) -> Vec<Piece> {
    lp.iter().rev().map(Piece::reversed).collect()
}

// ---- winding ----

/// How many times a loop winds around `p`, by counting the signed crossings of the ray from `p`
/// towards +x: a piece crossing upward counts +1, downward −1. Exact for lines and arcs, and a
/// crossing at a joint of two pieces is counted once, by the piece whose other end is strictly
/// above the ray, as the crossing number counts it. An arc end on the ray follows the same
/// half-open rule as a line: it is owned by this piece only when the arc is above the ray just
/// inside that end — travelling up into a start, or down into an end — so exactly one of the two
/// pieces at a transverse joint counts it. At a grazing end the tangent is horizontal and the
/// side is second-order (`-sin θ`), which does not depend on the direction the arc is traversed;
/// two arcs meeting in a cusp on the ray must balance the rest of the loop rather than leaving it
/// uncounted.
fn winding_of(loops: &[Piece], p: Vec2) -> f64 {
    loops.iter().map(|piece| crossings(piece, p)).sum()
}

pub(crate) fn crossings(piece: &Piece, p: Vec2) -> f64 {
    match *piece {
        Piece::Line { a, b } => {
            if (a.y > p.y) == (b.y > p.y) {
                return 0.0;
            }
            let t = (p.y - a.y) / (b.y - a.y);
            let x = a.x + (b.x - a.x) * t;
            if !(x > p.x) {
                return 0.0;
            }
            if b.y > a.y { 1.0 } else { -1.0 }
        }
        Piece::Arc { c, r, sweep, .. } => {
            let s = (p.y - c.y) / r;
            if !(s.abs() <= 1.0) {
                return 0.0;
            }
            let base = s.clamp(-1.0, 1.0).det_asin();
            let eps = ON_TOL / piece.length().max(ON_TOL);
            // A whole circle has no joint where its ends meet: its seam counts like any other
            // crossing.
            let whole = sweep.abs() >= TAU - 1e-9;
            let mut total = 0.0;
            let mut first: Option<Vec2> = None;
            for theta in [base, PI - base] {
                let q = c + Vec2::from_angle(theta) * r;
                // At a tangent to the ray both solutions of `sin θ = s` are the same point.
                if first.is_some_and(|q0| q.dist(q0) <= ON_TOL) {
                    continue;
                }
                if first.is_none() {
                    first = Some(q);
                }
                if !(q.x > p.x) || piece.dist(q) > ON_TOL {
                    continue;
                }
                let Some(t) = param_on(piece, q) else { continue };
                // Half-open endpoint rule, as for a line: an end on the ray is owned by this
                // piece only when the arc is above the ray just inside it — travelling up into
                // a start, or down into an end. At a grazing end the tangent is horizontal, so
                // "above" is second-order: the side -sin θ. An interior crossing always counts.
                let dy = theta.det_cos() * sweep.signum();
                let tangent = dy.abs() <= 1e-9;
                if !whole && t <= eps {
                    let above = if tangent { -theta.det_sin() > 0.0 } else { dy > 0.0 };
                    if above {
                        total += 1.0;
                    }
                } else if !whole && t >= 1.0 - eps {
                    let above = if tangent { -theta.det_sin() > 0.0 } else { dy < 0.0 };
                    if above {
                        total -= 1.0;
                    }
                } else if dy > 1e-9 {
                    total += 1.0;
                } else if dy < -1e-9 {
                    total -= 1.0;
                }
            }
            total
        }
    }
}

/// The parameter at which `p` lies on `piece`, if it does.
fn param_on(piece: &Piece, p: Vec2) -> Option<f64> {
    match *piece {
        Piece::Line { a, b } => {
            let d = b - a;
            let l2 = d.len2();
            if !(l2 > 0.0) {
                return None;
            }
            let t = (p - a).dot(d) / l2;
            if (a + d * t).dist(p) <= ON_TOL && (-1e-9..=1.0 + 1e-9).contains(&t) { Some(t.clamp(0.0, 1.0)) } else { None }
        }
        Piece::Arc { c, r, a0, sweep } => {
            if (p.dist(c) - r).abs() > ON_TOL {
                return None;
            }
            crate::piece::arc_param(a0, sweep, (p - c).angle())
        }
    }
}

// ---- canonical form ----
/// Orders loops into faces: outer loops counter-clockwise, holes clockwise by nesting. Loops
/// enclosing no area are dropped, and a hole with no outer loop to belong to is dropped with it.
fn canonical(loops: Vec<Vec<Piece>>) -> Result<Region> {
    let mut total = 0usize;
    for lp in &loops {
        total += lp.len();
    }
    if total > MAX_SPLIT_PIECES {
        return Err(CamError::TooLarge(format!("the result has more than {MAX_SPLIT_PIECES} pieces")));
    }
    // Orientation says what a loop is: counter-clockwise bounds a piece of the region,
    // clockwise bounds a hole in one. A hole with no outer loop around it belongs to nothing and
    // is dropped, which is how a difference that leaves no area comes out empty.
    let mut outers: Vec<(Vec<Piece>, f64, Vec2)> = Vec::new();
    let mut holes: Vec<(Vec<Piece>, Vec2)> = Vec::new();
    for lp in loops {
        let area: f64 = lp.iter().map(Piece::area_term).sum();
        if !(area.abs() > MIN_AREA) {
            continue;
        }
        let probe = interior_probe(&lp);
        if area > 0.0 {
            outers.push((lp, area, probe));
        } else {
            holes.push((lp, probe));
        }
    }
    if outers.len() + holes.len() > MAX_LOOPS {
        return Err(CamError::TooLarge(format!("the result has more than {MAX_LOOPS} loops")));
    }
    outers.sort_by(|a, b| key(&a.0).partial_cmp(&key(&b.0)).unwrap_or(std::cmp::Ordering::Equal));
    let mut faces: Vec<Face> = outers.iter().map(|(lp, _, _)| Face { outer: rotate(lp), holes: Vec::new() }).collect();
    for (lp, probe) in &holes {
        // The smallest outer loop that contains the hole.
        let mut best: Option<(usize, f64)> = None;
        for (k, (outer, area, _)) in outers.iter().enumerate() {
            if winding_of(outer, *probe).round() == 0.0 {
                continue;
            }
            if best.is_none_or(|(_, a)| *area < a) {
                best = Some((k, *area));
            }
        }
        if let Some((k, _)) = best
            && let Some(face) = faces.get_mut(k)
        {
            face.holes.push(rotate(lp));
        }
    }
    for face in &mut faces {
        face.holes.sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
    }
    faces.sort_by(|a, b| key(&a.outer).partial_cmp(&key(&b.outer)).unwrap_or(std::cmp::Ordering::Equal));
    Ok(Region { faces })
}

/// A point strictly inside a loop's enclosed area: the middle of the longest piece moved a
/// little to its left (to its right for a clockwise loop), away from every boundary.
fn interior_probe(lp: &[Piece]) -> Vec2 {
    let area: f64 = lp.iter().map(Piece::area_term).sum();
    let mut best: Option<(f64, Piece)> = None;
    for piece in lp {
        if best.is_none_or(|(l, _)| piece.length() > l) {
            best = Some((piece.length(), *piece));
        }
    }
    let Some((len, piece)) = best else { return Vec2::ZERO };
    // Left of travel is inside a counter-clockwise loop, right of it inside a clockwise one.
    let side = if area >= 0.0 { 1.0 } else { -1.0 };
    let step = (area.abs().sqrt() * 1e-7).min(len * 0.25) * side;
    piece.point_at(0.5) + piece.tangent_at(0.5).perp() * step
}

/// The loop rotated to start at its lowest-and-leftmost piece, so the same loop always comes
/// out the same way.
fn rotate(lp: &[Piece]) -> Vec<Piece> {
    let mut idx = 0usize;
    for (i, p) in lp.iter().enumerate() {
        let k = key_piece(p);
        let Some(q) = lp.get(idx) else { continue };
        if k.partial_cmp(&key_piece(q)) == Some(std::cmp::Ordering::Less) {
            idx = i;
        }
    }
    let mut out = Vec::with_capacity(lp.len());
    out.extend_from_slice(lp.get(idx..).unwrap_or(&[]));
    out.extend_from_slice(lp.get(..idx).unwrap_or(&[]));
    out
}

fn key_piece(p: &Piece) -> (f64, f64, f64, f64) {
    let (a, b) = (p.start(), p.end());
    (a.x, a.y, b.x, b.y)
}

fn key(lp: &[Piece]) -> (f64, f64, f64, f64, f64) {
    let mut lo = (f64::INFINITY, f64::INFINITY);
    let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in lp {
        let (a, b) = p.bounds();
        lo = (lo.0.min(a.x), lo.1.min(a.y));
        hi = (hi.0.max(b.x), hi.1.max(b.y));
    }
    let area: f64 = lp.iter().map(Piece::area_term).sum();
    (lo.0, lo.1, hi.0, hi.1, area)
}

// ---- the boolean ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Union,
    Intersection,
    Difference,
}

/// One piece of an operand after cutting, with what an operation needs to know about it.
#[derive(Clone, Copy)]
struct Cut {
    piece: Piece,
    inside: bool,
    /// `Some(same_side)` when the piece lies along the other operand's boundary: the tangents
    /// agree, and `same_side` says they point the same way.
    shared: Option<bool>,
}

fn operate(a: &Region, b: &Region, op: Op) -> Result<Region> {
    if a.is_empty() {
        return Ok(match op {
            Op::Union => b.clone(),
            Op::Intersection | Op::Difference => Region::default(),
        });
    }
    if b.is_empty() {
        return Ok(match op {
            Op::Intersection => Region::default(),
            Op::Union | Op::Difference => a.clone(),
        });
    }
    let pa: Vec<Piece> = a.pieces().copied().collect();
    let pb: Vec<Piece> = b.pieces().copied().collect();
    if pa.len() > MAX_OPERAND_PIECES || pb.len() > MAX_OPERAND_PIECES {
        return Err(CamError::TooLarge(format!("an operand has more than {MAX_OPERAND_PIECES} pieces")));
    }
    let sa = cut(&pa, &pb)?;
    let sb = cut(&pb, &pa)?;
    let mut kept: Vec<Piece> = Vec::new();
    for c in &sa {
        match (op, c.shared) {
            (Op::Difference, Some(true)) => {}
            (Op::Difference, Some(false)) | (_, Some(true)) => kept.push(c.piece),
            (_, Some(false)) => {}
            (Op::Union, None) => {
                if !c.inside {
                    kept.push(c.piece);
                }
            }
            (Op::Intersection, None) => {
                if c.inside {
                    kept.push(c.piece);
                }
            }
            (Op::Difference, None) => {
                if !c.inside {
                    kept.push(c.piece);
                }
            }
        }
    }
    for c in &sb {
        match (op, c.shared) {
            (_, Some(_)) => {}
            (Op::Union, None) => {
                if !c.inside {
                    kept.push(c.piece);
                }
            }
            (Op::Intersection, None) => {
                if c.inside {
                    kept.push(c.piece);
                }
            }
            (Op::Difference, None) => {
                if c.inside {
                    kept.push(c.piece.reversed());
                }
            }
        }
    }
    // Every kept piece belongs to the boundary of the result, so a piece left out of a closed
    // chain would mean the answer is wrong rather than empty: report it instead of dropping it.
    let (loops, whole) = stitch(&kept, JOIN_TOL);
    if !whole {
        return invalid("the kept boundary does not close into loops");
    }
    canonical(loops)
}

/// Cuts every piece of `own` where it crosses a piece of `other` or meets one of its ends, and
/// classifies the pieces in between.
fn cut(own: &[Piece], other: &[Piece]) -> Result<Vec<Cut>> {
    let boxes: Vec<(Vec2, Vec2)> = other.iter().map(Piece::bounds).collect();
    let mut out = Vec::new();
    let mut cuts: Vec<f64> = Vec::new();
    let mut hits: Vec<(f64, f64)> = Vec::new();
    for piece in own {
        let (lo, hi) = piece.bounds();
        cuts.clear();
        cuts.push(0.0);
        cuts.push(1.0);
        for (o, (olo, ohi)) in other.iter().zip(&boxes) {
            if lo.x > ohi.x + ON_TOL || olo.x > hi.x + ON_TOL || lo.y > ohi.y + ON_TOL || olo.y > hi.y + ON_TOL {
                continue;
            }
            hits.clear();
            piece.intersections(o, &mut hits);
            for (t, _) in &hits {
                cuts.push(t.clamp(0.0, 1.0));
            }
            for end in [o.start(), o.end()] {
                if let Some(t) = param_on(piece, end) {
                    cuts.push(t);
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        let mut prev = 0.0f64;
        for &t in &cuts {
            if !(t > prev + 1e-12) {
                continue;
            }
            let sub = piece.sub(prev, t);
            prev = t;
            // Shorter than the distance the loops close at: the chain joins across it, so the
            // piece would be a gap of its own making rather than an edge.
            if sub.length() <= JOIN_TOL {
                continue;
            }
            if out.len() >= MAX_SPLIT_PIECES {
                return Err(CamError::TooLarge(format!("the operands cross more than {MAX_SPLIT_PIECES} times")));
            }
            out.push(classify(&sub, other, &boxes));
        }
    }
    Ok(out)
}

/// Whether a piece between two cuts lies along the other operand's boundary, or inside it.
fn classify(sub: &Piece, other: &[Piece], boxes: &[(Vec2, Vec2)]) -> Cut {
    let m = sub.point_at(0.5);
    let ends = [sub.start(), sub.end()];
    for (o, (olo, ohi)) in other.iter().zip(boxes) {
        if m.x < olo.x - ON_TOL || m.x > ohi.x + ON_TOL || m.y < olo.y - ON_TOL || m.y > ohi.y + ON_TOL {
            continue;
        }
        if o.dist(m) > ON_TOL || !ends.iter().all(|e| o.dist(*e) <= ON_TOL) {
            continue;
        }
        let Some(um) = param_on(o, m) else { continue };
        let dot = sub.tangent_at(0.5).dot(o.tangent_at(um));
        if dot.abs() > 0.999 {
            return Cut { piece: *sub, inside: false, shared: Some(dot > 0.0) };
        }
    }
    Cut { piece: *sub, inside: winding_of(other, m).round() != 0.0, shared: None }
}

/// Joins pieces end to start into closed loops, turning right-most where several pieces leave a
/// point: every piece has the region on its left, so the right-most turn keeps walking the
/// boundary of the region rather than closing off a pinch. Chains that do not close are dropped.
fn stitch(pieces: &[Piece], tol: f64) -> (Vec<Vec<Piece>>, bool) {
    let mut used = vec![false; pieces.len()];
    let mut loops = Vec::new();
    for s in 0..pieces.len() {
        if used.get(s).copied().unwrap_or(true) {
            continue;
        }
        if let Some(flag) = used.get_mut(s) {
            *flag = true;
        }
        let Some(first) = pieces.get(s) else { continue };
        let origin = first.start();
        let mut chain = vec![*first];
        let mut closed = false;
        for _ in 0..pieces.len() {
            let Some(last) = chain.last() else { break };
            let end = last.end();
            let dir = last.tangent_at(1.0);
            let whole_circle = chain.len() == 1 && matches!(last, Piece::Arc { sweep, .. } if sweep.abs() >= TAU - 1e-9);
            let closed_alone = chain.len() == 1 && last.length() <= tol;
            if end.dist(origin) <= tol && (chain.len() > 1 || whole_circle || closed_alone) {
                closed = true;
                break;
            }
            let mut best: Option<(usize, f64)> = None;
            for (j, c) in pieces.iter().enumerate() {
                if used.get(j).copied().unwrap_or(true) || c.start().dist(end) > tol {
                    continue;
                }
                let bend = turn(dir, c.tangent_at(0.0));
                if best.is_none_or(|(_, b)| bend < b) {
                    best = Some((j, bend));
                }
            }
            let Some((j, _)) = best else { break };
            if let (Some(flag), Some(piece)) = (used.get_mut(j), pieces.get(j)) {
                *flag = true;
                chain.push(*piece);
            }
        }
        if closed {
            loops.push(chain);
        }
    }
    let whole = loops.iter().map(Vec::len).sum::<usize>() == pieces.len();
    (loops, whole)
}

// ---- the sweep ----

/// The union of the tool disc swept along the toolpath's cutting moves at `depth`. A move counts
/// when it reaches the depth — when its *end* is within [`LEVEL_TOL`] of it, as in the engagement
/// analysis — so a move that starts at the depth and ends below it is not swept here, and a move
/// that starts elsewhere and ends at the depth is swept along all of its XY path. A feed that
/// does not travel in XY sweeps the disc at its point.
///
/// Every coordinate of the path must be finite. A circular move whose path radius is no wider
/// than the tool radius is refused with [`CamError::Unsupported`]: the disc it sweeps is then a
/// lobed curve with cusps, which lines and arcs cannot carry.
pub(crate) fn sweep(path: &Toolpath, tool: &Tool, depth: f64) -> Result<Region> {
    tool.validate()?;
    if !depth.is_finite() {
        return invalid("the depth must be finite");
    }
    let r = tool.radius();
    let mut acc = Region::default();
    let mut from: Option<Vec3> = None;
    for m in &path.moves {
        let Some(to) = m.target() else { continue };
        if !to.is_finite() {
            return invalid("the toolpath has a coordinate that is not a finite number");
        }
        if let Move::Arc { center, .. } = *m
            && !center.is_finite()
        {
            return invalid("the toolpath has an arc centre that is not a finite number");
        }
        let start = from.unwrap_or(to);
        from = Some(to);
        if (to.z - depth).abs() > LEVEL_TOL {
            continue;
        }
        let shape = match *m {
            Move::Feed { .. } => swept(&Piece::Line { a: flat(start), b: flat(to) }, r)?,
            Move::Arc { center, ccw, .. } => swept(&arc_piece(start, to, center, ccw), r)?,
            _ => continue,
        };
        acc = acc.union(&canonical(shape)?)?;
    }
    Ok(acc)
}

fn flat(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.y)
}

/// A circular move as a piece; a move that turns nothing is the straight chord.
fn arc_piece(from: Vec3, to: Vec3, center: Vec2, ccw: bool) -> Piece {
    let a = flat(from) - center;
    let sweep = arc_sweep(from, to, center, ccw);
    if !(a.len() > STILL) || sweep.abs() <= 1e-12 {
        return Piece::Line { a: flat(from), b: flat(to) };
    }
    Piece::Arc { c: center, r: a.len(), a0: a.angle(), sweep }
}

/// The area one cutting move sweeps: a straight move a stadium, a circular move the annulus it
/// passes through with a half disc at each end (a single hole for a full turn). A circular move
/// no wider than the tool radius is [`CamError::Unsupported`]: the shape is then a lobed curve
/// with cusps, not arcs.
fn swept(piece: &Piece, r: f64) -> Result<Vec<Vec<Piece>>> {
    if !(r > 0.0) || !r.is_finite() {
        return invalid("the tool must have a positive radius");
    }
    match *piece {
        Piece::Line { a, b } => {
            let d = b - a;
            let len = d.len();
            if !(len > STILL) {
                return Ok(vec![circle(a, r)]);
            }
            let dir = d / len;
            let n = Vec2::new(dir.y, -dir.x) * r;
            let phi = n.angle();
            Ok(vec![vec![
                Piece::Line { a: a + n, b: b + n },
                Piece::Arc { c: b, r, a0: phi, sweep: PI },
                Piece::Line { a: b - n, b: a - n },
                Piece::Arc { c: a, r, a0: phi + PI, sweep: PI },
            ]])
        }
        Piece::Arc { c, r: rho, a0, sweep } => {
            if !(rho > r) {
                return Err(CamError::Unsupported(format!("a circular move of radius {rho} is no wider than the tool radius {r}")));
            }
            if sweep.abs() >= TAU - 1e-9 {
                return Ok(vec![circle(c, rho + r), reversed(&circle(c, rho - r))]);
            }
            let cap = sweep.signum() * PI;
            let start = c + Vec2::from_angle(a0) * rho;
            let end = c + Vec2::from_angle(a0 + sweep) * rho;
            let sector = [
                Piece::Arc { c, r: rho + r, a0, sweep },
                Piece::Arc { c: end, r, a0: a0 + sweep, sweep: cap },
                Piece::Arc { c, r: rho - r, a0: a0 + sweep, sweep: -sweep },
                Piece::Arc { c: start, r, a0: a0 + PI, sweep: cap },
            ];
            // The loop is built along the direction of travel, so a clockwise move makes it
            // clockwise; the area it bounds does not depend on that, and a region keeps its
            // pieces counter-clockwise around it.
            Ok(vec![if sweep < 0.0 { sector.iter().rev().map(Piece::reversed).collect() } else { sector.to_vec() }])
        }
    }
}

fn circle(c: Vec2, r: f64) -> Vec<Piece> {
    vec![Piece::Arc { c, r, a0: 0.0, sweep: TAU }]
}
