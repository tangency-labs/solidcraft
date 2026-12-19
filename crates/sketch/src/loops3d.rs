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
//! search already lists (as its outer loop) is not listed again.

use std::collections::HashSet;

use cad_values::{Plane, Vec3};
use solidcraft_geom::prelude::*;

use crate::model::Sketch;
use crate::profiles3d::{MERGE_TOL, Nodes, Profile3D};
use crate::wire::WireSpace;

/// A closed chain of sketch curves lying in no plane of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop3D {
    /// The curve ids (sketch curves and 3D wires) in the order the loop runs through them.
    pub curves: Vec<String>,
}

/// One curve as an edge of the graph: its end nodes and its id.
struct Link {
    a: usize,
    b: usize,
    id: String,
    wire: bool,
    /// Whether the curve is one straight piece (a line, or a 3D curve of two points).
    straight: bool,
}

/// The closed loops of `sk`'s curves that lie in no plane, in the order of their first curve in
/// the sketch (its own curves first, then its wires); `planar` is the sketch's planar 3D
/// profiles ([`crate::find_planar_3d_profiles`] with the same `plane`), whose loops are left out.
///
/// `plane` is the sketch's plane in the frame the caller works in; drawn wires
/// (`WireSpace::Component`) are read in the same frame, as the planar search reads them. Returns
/// nothing unless the sketch has 3D Sketch on and wires.
pub fn find_spatial_3d_loops(sk: &Sketch, plane: Plane, planar: &[Profile3D]) -> Vec<Loop3D> {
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
            links.push(Link { a: node(a), b: node(b), id: c.id.clone(), wire: false, straight });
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
        links.push(Link { a: node(a), b: node(b), id: w.id.clone(), wire: true, straight: w.pts.len() == 2 });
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
        // Two straight curves between the same two ends (a 3D line drawn over a sketch line)
        // run along one line and enclose nothing.
        if order.len() == 2 && order.iter().all(|&i| links.get(i).is_some_and(|l| l.straight)) {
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
    out
}

#[cfg(test)]
#[path = "loops3d_tests.rs"]
mod tests;
