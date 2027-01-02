//! Closed loops of 3D sketch curves that lie in no plane (#34059).
//!
//! [`crate::find_planar_3d_profiles`] lists the loops the 3D sketch curves close in planes of
//! their own. A loop that lies in no plane (a saddle of four lines, a rim drawn in space) is in
//! no plane's face tracing, so it is listed here instead: a Patch fills it with one fitted face.
//!
//! Without a plane there are no faces to trace, so a loop is what the curves themselves close
//! with no choice to make: a connected piece of the curve graph (the drawn wires and the
//! sketch's own curves, end points merged as the planar search merges them) whose every node,
//! once curves hanging off it are dropped, joins exactly two curves. A piece where three or more
//! curves meet at a node holds several loops and none is the piece's own; it is left out. A loop
//! needs a 3D curve (one of the sketch's own curves only is a 2D profile), and a loop the planar
//! search already lists (as its outer loop) is not listed again; nor is one that crosses itself in
//! a plane (four lines drawn as a bow tie), where that search lists the parts it closes; nor
//! curves that all run along one line, or are no longer than the merge distance: they enclose
//! nothing.
//!
//! [`ClosedLoops3D`] is the one list of both kinds, numbered as `sketch.inspect` shows it: every
//! command that takes a 3D loop by its index, or finds a saved one by its curves, reads it there.

use std::collections::{HashMap, HashSet};

use cad_geom::path::PathSpan;
use cad_geom::space_section::span_hull;
use cad_geom::stepped_lines::hulls_along_one_line;
use cad_values::{Plane, Vec3};
use solidcraft_geom::prelude::*;

use crate::model::Sketch;
use crate::profiles3d::{MERGE_TOL, Nodes, Profile3D, sorted_ids};
use crate::wire::{Wire, WireSpace};

/// A closed chain of sketch curves lying in no plane of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop3D {
    /// The curve ids (sketch curves and 3D wires) in the order the loop runs through them.
    pub curves: Vec<String>,
}

/// A sketch's closed 3D loops as `sketch.inspect` lists them under `profiles_3d`, and as commands
/// pick them by index: the planar ones first, then those that lie in no plane.
#[derive(Clone, Debug)]
pub struct ClosedLoops3D<'a> {
    planar: &'a [Profile3D],
    spatial: Vec<Loop3D>,
}

/// One loop of [`ClosedLoops3D`].
#[derive(Clone, Copy, Debug)]
pub enum ClosedLoop3D<'a> {
    /// It lies in a plane of its own.
    Planar(&'a Profile3D),
    /// It lies in no plane.
    Spatial(&'a Loop3D),
}

impl<'a> ClosedLoops3D<'a> {
    /// The list of `sk`, whose planar loops are `planar` ([`crate::find_planar_3d_profiles`] with
    /// the same `plane`).
    #[must_use]
    pub fn new(sk: &Sketch, plane: Plane, planar: &'a [Profile3D]) -> ClosedLoops3D<'a> {
        ClosedLoops3D { planar, spatial: find_spatial_3d_loops(sk, plane, planar) }
    }

    /// The loops in the order of their indices.
    pub fn iter(&self) -> impl Iterator<Item = ClosedLoop3D<'_>> {
        self.planar.iter().map(ClosedLoop3D::Planar).chain(self.spatial.iter().map(ClosedLoop3D::Spatial))
    }

    /// Loop `index`, if there is one.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<ClosedLoop3D<'_>> {
        match index.checked_sub(self.planar.len()) {
            None => self.planar.get(index).map(ClosedLoop3D::Planar),
            Some(k) => self.spatial.get(k).map(ClosedLoop3D::Spatial),
        }
    }

    /// The loop whose outline is made of exactly the curves `outline` (as
    /// [`ClosedLoop3D::outline_ids`] gives them) and its index: how a loop saved by its curves is
    /// found again however the list has come to be numbered, and whether or not it has moved into
    /// a plane or out of one since.
    #[must_use]
    pub fn made_of(&self, outline: &[String]) -> Option<(usize, ClosedLoop3D<'_>)> {
        self.iter().enumerate().find(|(_, l)| l.outline_ids() == outline)
    }
}

/// The loop the curves `ids` (sorted, each once) of `sk` close by themselves, as its curves in the
/// order it runs through them: what the list leaves out where another curve joins them, as the
/// side two cells of a wire network share does (#45598). `None` when they close no one loop along
/// the whole of each of them (one is gone, they are open, they cross or make several loops).
#[must_use]
pub fn loop_of_curves(sk: &Sketch, plane: Plane, ids: &[String]) -> Option<Vec<String>> {
    let wanted: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let mut alone = sk.clone();
    alone.curves.retain(|c| wanted.contains(c.id.as_str()));
    alone.wires.retain(|w| wanted.contains(w.id.as_str()));
    let planar = crate::find_planar_3d_profiles(&alone, plane);
    let listed = ClosedLoops3D::new(&alone, plane, &planar);
    let (_, found) = listed.made_of(ids).filter(|(_, l)| l.whole())?;
    Some(found.curves().to_vec())
}

impl<'a> ClosedLoop3D<'a> {
    /// The curves of its outline, in the order the loop runs through them.
    #[must_use]
    pub fn curves(self) -> &'a [String] {
        match self {
            ClosedLoop3D::Planar(p) => &p.outer_curves,
            ClosedLoop3D::Spatial(l) => &l.curves,
        }
    }

    /// The ids of the curves of its outline, each once, sorted ([`ClosedLoops3D::made_of`]).
    #[must_use]
    pub fn outline_ids(self) -> Vec<String> {
        sorted_ids(self.curves())
    }

    /// Whether its outline runs along the whole of each of its curves ([`Profile3D::outer_whole`]);
    /// one that lies in no plane always does. The curves end to end are the loop only then.
    #[must_use]
    pub fn whole(self) -> bool {
        match self {
            ClosedLoop3D::Planar(p) => p.outer_whole,
            ClosedLoop3D::Spatial(_) => true,
        }
    }

    /// Whether curve `id` bounds it, its outline or a hole of it.
    #[must_use]
    pub fn bounded_by(self, id: &str) -> bool {
        let among = |ids: &[String]| ids.iter().any(|c| c == id);
        among(self.curves()) || matches!(self, ClosedLoop3D::Planar(p) if p.hole_curves.iter().any(|h| among(h)))
    }
}

/// One curve as an edge of the graph: its end nodes and its id.
struct Link {
    a: usize,
    b: usize,
    id: String,
    wire: bool,
    /// Whether the curve is one straight piece (a line, or a 3D curve of two points).
    straight: bool,
    /// Control points whose hull holds the curve, where it is known by such.
    hull: Option<Vec<[f64; 3]>>,
}

/// Control points whose hull holds the 3D curve `w`: a drawn arc's or spline's own, a linked
/// spline's, or the points of a curve that is its polyline. `None` for other linked curves.
fn wire_hull(w: &Wire) -> Option<Vec<[f64; 3]>> {
    use solidcraft_kernel::api::record::brep::Curve;
    let all = |points: &[Vec3]| points.iter().map(|&p| p.into()).collect::<Vec<[f64; 3]>>();
    if let Some(arc) = &w.arc {
        let span = PathSpan::Arc { a: arc.start, center: arc.center, axis: arc.normal, angle: crate::wire::arc_sweep(arc) };
        return span_hull(&span);
    }
    if w.control.is_some() {
        return Some(all(&w.fit));
    }
    if w.fit.len() >= 3 {
        return solidcraft_geom::catmull_rom::beziers(&w.fit).map(|spans| all(spans.as_flattened()));
    }
    if w.exact.is_empty() {
        return Some(all(&w.pts));
    }
    let mut out = Vec::new();
    for piece in &w.exact {
        match &piece.curve {
            Curve::Line { start, end } => out.extend([*start, *end]),
            Curve::Polyline { points } | Curve::Spline { points, .. } => out.extend(points),
            _ => return None,
        }
    }
    Some(out)
}

/// The closed loops of `sk`'s curves that lie in no plane, in the order of their first curve in
/// the sketch (its own curves first, then its wires); `planar` is the sketch's planar 3D
/// profiles ([`crate::find_planar_3d_profiles`] with the same `plane`), whose loops are left out.
///
/// `plane` is the sketch's plane in the frame the caller works in; drawn wires
/// (`WireSpace::Component`) are read in the same frame, as the planar search reads them. Returns
/// nothing unless the sketch has 3D Sketch on and wires.
pub(crate) fn find_spatial_3d_loops(sk: &Sketch, plane: Plane, planar: &[Profile3D]) -> Vec<Loop3D> {
    if !sk.view.three_d || sk.wires.is_empty() {
        return Vec::new();
    }
    let mut nodes = Nodes::new();
    let mut count = 0usize;
    let mut node = |p: Vec3| {
        let i = nodes.add(p);
        count = count.max(i + 1);
        i
    };
    let mut links: Vec<Link> = Vec::new();
    let lift = |p: cad_values::Vec2| plane.to_world(p);
    for (ci, c) in sk.curves.iter().enumerate() {
        if c.construction || c.centerline || c.infinite {
            continue;
        }
        let segs = sk.segs(ci);
        let (Some(first), Some(last)) = (segs.first(), segs.last()) else { continue };
        let (a, b) = (lift(first.start()), lift(last.end()));
        // A closed curve of the sketch plane (a circle) is a 2D profile of its own.
        if a.dist(b) > MERGE_TOL {
            let straight = matches!(c.kind, crate::model::CurveKind::Line { .. });
            let spans: Option<Vec<_>> = segs.iter().map(|s| span_hull(&PathSpan::of_sketch(&plane, s))).collect();
            links.push(Link { a: node(a), b: node(b), id: c.id.clone(), wire: false, straight, hull: spans.map(|s| s.concat()) });
        }
    }
    for w in &sk.wires {
        if w.space != WireSpace::Component {
            continue;
        }
        let (Some(&a), Some(&b)) = (w.pts.first(), w.pts.last()) else { continue };
        if w.pts.len() < 2 || !w.pts.iter().all(|p| p.is_finite()) {
            continue;
        }
        // A closed wire (its ends one node) is a loop of one curve.
        links.push(Link { a: node(a), b: node(b), id: w.id.clone(), wire: true, straight: w.pts.len() == 2, hull: wire_hull(w) });
    }
    // Curves hanging off a loop are dropped: a node on one curve end only takes that curve with
    // it, until every node left joins two or more ends.
    let mut ends = vec![0usize; count];
    for l in &links {
        for n in [l.a, l.b] {
            if let Some(e) = ends.get_mut(n) {
                *e += 1;
            }
        }
    }
    let mut kept = vec![true; links.len()];
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (i, l) in links.iter().enumerate() {
        for n in [l.a, l.b] {
            if let Some(list) = at.get_mut(n) {
                list.push(i);
            }
        }
    }
    let mut loose: Vec<usize> = (0..count).filter(|&n| ends.get(n) == Some(&1)).collect();
    while let Some(n) = loose.pop() {
        let Some(&i) = at.get(n).and_then(|l| l.iter().find(|&&i| kept.get(i) == Some(&true))) else { continue };
        if let Some(k) = kept.get_mut(i) {
            *k = false;
        }
        let Some(l) = links.get(i) else { continue };
        for m in [l.a, l.b] {
            if let Some(e) = ends.get_mut(m) {
                *e = e.saturating_sub(1);
                if *e == 1 {
                    loose.push(m);
                }
            }
        }
    }
    // The planar loops' curve sets, so none is listed twice.
    let planar_sets: HashSet<Vec<&str>> = planar
        .iter()
        .map(|p| {
            let mut ids: Vec<&str> = p.outer_curves.iter().map(String::as_str).collect();
            ids.sort_unstable();
            ids
        })
        .collect();
    // The ends of kept curves at each node (a closed curve meets itself there twice).
    let mut joins = vec![0usize; count];
    for (i, l) in links.iter().enumerate() {
        if kept.get(i) == Some(&true) {
            for n in [l.a, l.b] {
                if let Some(j) = joins.get_mut(n) {
                    *j += 1;
                }
            }
        }
    }
    let kept_at = |n: usize| at.get(n).map(|l| l.iter().copied().filter(|&i| kept.get(i) == Some(&true)).collect::<Vec<usize>>()).unwrap_or_default();
    let mut out = Vec::new();
    let mut seen = vec![false; links.len()];
    let mut expanded = vec![false; count];
    for start in 0..links.len() {
        if kept.get(start) != Some(&true) || seen.get(start) == Some(&true) {
            continue;
        }
        // The connected piece of kept curves holding `start`.
        let mut piece: Vec<usize> = Vec::new();
        let mut stack = vec![start];
        if let Some(s) = seen.get_mut(start) {
            *s = true;
        }
        while let Some(i) = stack.pop() {
            piece.push(i);
            let Some(l) = links.get(i) else { continue };
            for n in [l.a, l.b] {
                // Each node's curves are read once, however many curves meet there.
                match expanded.get_mut(n) {
                    Some(done) if !*done => *done = true,
                    _ => continue,
                }
                for j in kept_at(n) {
                    if let Some(s) = seen.get_mut(j).filter(|s| !**s) {
                        *s = true;
                        stack.push(j);
                    }
                }
            }
        }
        // One loop only when every node of the piece joins exactly two curve ends.
        let simple = piece.iter().all(|&i| links.get(i).is_some_and(|l| joins.get(l.a) == Some(&2) && joins.get(l.b) == Some(&2)));
        if !simple || !piece.iter().any(|&i| links.get(i).is_some_and(|l| l.wire)) {
            continue;
        }
        // Walk it from the first curve's start along that curve, at each node onto the other.
        let Some(first) = links.get(start) else { continue };
        let mut order = vec![start];
        let (mut here, mut came) = (first.b, start);
        while here != first.a && order.len() < piece.len() {
            let Some(next) = kept_at(here).into_iter().find(|&i| i != came) else { break };
            let Some(l) = links.get(next) else { break };
            here = if l.a == here { l.b } else { l.a };
            came = next;
            order.push(next);
        }
        if here != first.a || order.len() != piece.len() {
            continue;
        }
        // One straight curve (shorter than the merge distance, its ends one node), or two between
        // the same two ends (a 3D line drawn over a sketch line), run along one line and enclose
        // nothing.
        if order.len() <= 2 && order.iter().all(|&i| links.get(i).is_some_and(|l| l.straight)) {
            continue;
        }
        // Nor do curves of any kind that stay within the merge distance of one line, or of one
        // point: a spline of that size, or one drawn along a line.
        let hulls: Option<Vec<_>> = order.iter().map(|&i| links.get(i).and_then(|l| l.hull.as_deref())).collect();
        if hulls.is_some_and(|h| hulls_along_one_line(&h.concat(), MERGE_TOL)) {
            continue;
        }
        let ids: Vec<String> = order.iter().filter_map(|&i| links.get(i).map(|l| l.id.clone())).collect();
        let mut sorted: Vec<&str> = ids.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        if planar_sets.contains(&sorted) {
            continue;
        }
        out.push(Loop3D { curves: ids });
    }
    // A planar loop that uses only parts of curves all of one loop here is a part that loop closes
    // off where it crosses or touches itself: the loop bounds no one face, and is left out.
    let of: HashMap<&str, usize> = out.iter().enumerate().flat_map(|(k, l)| l.curves.iter().map(move |id| (id.as_str(), k))).collect();
    let crossed: HashSet<usize> = planar
        .iter()
        .filter(|p| !p.outer_whole)
        .filter_map(|p| {
            let mut loops = p.outer_curves.iter().map(|id| of.get(id.as_str()).copied());
            let first = loops.next()??;
            loops.all(|l| l == Some(first)).then_some(first)
        })
        .collect();
    out.into_iter().enumerate().filter(|(k, _)| !crossed.contains(k)).map(|(_, l)| l).collect()
}

#[cfg(test)]
#[path = "loops3d_tests.rs"]
mod tests;
