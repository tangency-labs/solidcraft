//! Planar 3D profile detection (#741).
//!
//! With 3D Sketch on, drawn curves (wires) may leave the sketch plane. When such curves close a
//! loop that lies in a plane — possibly together with ordinary in-plane lines, which then lie
//! along the intersection of that plane with the sketch plane — the loop is a profile in its own
//! plane: a patch or extrude of it builds a tilted face (the sides of a pyramid, for one).
//!
//! The sketch's own 2D detection (`profiles`) only reads in-plane curves, so these loops take no
//! part in it. This module lifts the in-plane lines into space, adds the wire segments, finds the
//! planes the points span, and runs the ordinary 2D face tracing on the edges lying in each plane
//! (projected into it), so holes nest exactly as they do in the sketch plane. A profile bounded
//! entirely by in-plane curves is left out: it is already one of the 2D profiles.
//!
//! Wire points are taken in the sketch's component frame (the frame of the `plane` passed in);
//! linked World-space wires take no part.

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};

use cad_geom::loop_sides::{LoopSide, RunCurve, loop_sides};
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;

use crate::model::{Curve, CurveKind, Sketch};
use crate::profiles::{ENDPOINT_JOIN_TOL, find_profiles};
use crate::wire::{WireArc, WireSpace};

/// A closed loop of sketch curves lying in a plane of its own, with the ids of the curves
/// bounding it. The region is in the plane's own coordinates (`plane.origin + u·plane.x +
/// v·plane.y`); the centroid is in the frame `plane` was given in.
#[derive(Clone, Debug)]
pub struct Profile3D {
    pub plane: Plane,
    pub region: Region2,
    /// Curve ids of the outer loop (a wire that contributes several segments is listed once).
    pub outer_curves: Vec<String>,
    /// Curve ids of each hole loop.
    pub hole_curves: Vec<Vec<String>>,
    /// Whether the outer loop runs along the whole of each of its curves. It does not where they
    /// cross each other or themselves (one lobe of a figure eight), run on past the loop or leave
    /// its plane: the whole curves of `outer_curves`, end to end, are then not this loop.
    pub outer_whole: bool,
    /// The same for each hole loop.
    pub holes_whole: Vec<bool>,
    /// The side of each of `outer_curves` the region lies on, in their order, left and right seen
    /// against `plane`'s normal: what tells regions of the same curves apart (#39730). Empty where
    /// the loop runs along the whole of its curves, as no other then has the same ones, and where
    /// the sides can't be told.
    pub outer_sides: Vec<LoopSide>,
    pub area: f64,
    pub centroid: Vec3,
}

impl Profile3D {
    /// The ids of the curves of its outline, each once, sorted: what finds the loop again among a
    /// sketch's planar 3D loops however they come to be numbered (a solid loft's section, #32026).
    #[must_use]
    pub fn outline_ids(&self) -> Vec<String> {
        let mut ids = self.outer_curves.clone();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// End points within this (mm) are one node; plane coincidence is tested to it too.
const MERGE_TOL: f64 = 1e-5;
/// Total lifted segments allowed: the most the 2D tracing run on each plane's edges takes, so a
/// long loop is never cut short here and left with a gap (#19464).
const MAX_EDGES: usize = crate::profiles::MAX_PROFILE_EDGES;
/// Distinct planes considered.
const MAX_PLANES: usize = 256;
/// An exact arc lies in a plane when its normal is within this (degrees) of the plane's, either
/// way: 1e-9 rad.
const ARC_PLANE_DEG: f64 = 5.729_577_951_308_232e-8;
/// A face smaller than this (mm²) is round-off, not a profile.
const MIN_AREA: f64 = 1e-9;
/// How much shorter (mm) than its curves a loop may be for each of them and still run along the
/// whole of it: the tracing joins ends up to [`ENDPOINT_JOIN_TOL`] apart, and takes a piece that
/// short beside a tangent joint as a point, at either end of a curve.
const WHOLE_CURVE_TOL: f64 = 2.0 * ENDPOINT_JOIN_TOL;

/// How far (mm) a traced loop may lie from the curve it runs along: a drawn arc's samples keep
/// within this of it.
const SIDE_TOL: f64 = crate::wire::ARC_TOL;
/// Pieces of loops times points of their curves looked at for the sides the loops lie on, for all of
/// a sketch's loops: past it the rest have no sides.
const MAX_SIDE_LOOKS: usize = 5_000_000;

/// A lifted segment: node indices and the curve it came from.
struct Edge3 {
    a: usize,
    b: usize,
    id: String,
    from_wire: bool,
}

/// Node set with end points merged within `MERGE_TOL` (a uniform grid, one node per cell).
struct Nodes {
    pts: Vec<Vec3>,
    cells: HashMap<(i64, i64, i64), Vec<usize>>,
}

impl Nodes {
    fn new() -> Nodes {
        Nodes { pts: Vec::new(), cells: HashMap::new() }
    }
    fn cell(v: f64) -> i64 {
        (v / MERGE_TOL).floor() as i64
    }
    fn add(&mut self, p: Vec3) -> usize {
        let key = (Self::cell(p.x), Self::cell(p.y), Self::cell(p.z));
        for dx in [-1, 0, 1] {
            for dy in [-1, 0, 1] {
                for dz in [-1, 0, 1] {
                    if let Some(ids) = self.cells.get(&(key.0 + dx, key.1 + dy, key.2 + dz))
                        && let Some(&near) = ids.iter().find(|&&i| self.pts[i].is_finite() && p.dist(self.pts[i]) <= MERGE_TOL)
                    {
                        return near;
                    }
                }
            }
        }
        self.cells.entry(key).or_default().push(self.pts.len());
        self.pts.push(p);
        self.pts.len() - 1
    }
}

/// A candidate plane: unit normal, signed offset (`n·p` for its points), and one point on it.
struct Candidate {
    n: Vec3,
    off: f64,
    anchor: Vec3,
}

/// The plane with its normal's sign made canonical (the first dominant component positive), so
/// the same plane found from different triples compares equal.
fn canonical(n: Vec3, off: f64) -> (Vec3, f64) {
    let flip = n.z < -1e-12 || (n.z.abs() <= 1e-12 && (n.y < -1e-12 || (n.y.abs() <= 1e-12 && n.x < 0.0)));
    if flip { (-n, -off) } else { (n, off) }
}

/// Planar closed loops the 3D sketch curves take part in, in planes of their own.
///
/// `plane` is the sketch's plane in the frame the caller works in; drawn wires (`WireSpace::Component`)
/// are read in the same frame. Returns nothing unless the sketch has 3D Sketch on and wires to
/// work with, so it is cheap to call for every sketch on every evaluation.
pub fn find_planar_3d_profiles(sk: &Sketch, plane: Plane) -> Vec<Profile3D> {
    if !sk.view.three_d || sk.wires.is_empty() {
        return Vec::new();
    }
    // Lift the in-plane lines into space and add the wire segments. Only lines can lie on a
    // plane other than the sketch's own (curves in two planes lie on their intersection).
    let mut nodes = Nodes::new();
    let mut edges: Vec<Edge3> = Vec::new();
    let mut plane_line_ids: HashSet<String> = HashSet::new();
    for c in &sk.curves {
        if c.construction || c.centerline || c.infinite {
            continue;
        }
        if let CurveKind::Line { a, b } = c.kind
            && let (Some(u), Some(v)) = (sk.point(a), sk.point(b))
        {
            let lift = |p: Vec2| plane.origin + plane.x * p.x + plane.y * p.y;
            let (a, b) = (lift(u), lift(v));
            if a.dist(b) > MERGE_TOL && edges.len() < MAX_EDGES {
                let (a, b) = (nodes.add(a), nodes.add(b));
                edges.push(Edge3 { a, b, id: c.id.clone(), from_wire: false });
                plane_line_ids.insert(c.id.clone());
            }
        }
    }
    let mut wire_ids: HashSet<String> = HashSet::new();
    // The wires drawn as exact arcs, each with the nodes its samples start and end at: a loop
    // traced in the arc's own plane takes the arc itself, not its samples (#32991).
    let mut arcs: Vec<(&str, WireArc, usize, usize)> = Vec::new();
    for w in &sk.wires {
        if w.space != WireSpace::Component {
            continue;
        }
        wire_ids.insert(w.id.clone());
        if let (Some(arc), Some(&first), Some(&last)) = (w.arc, w.pts.first(), w.pts.last())
            && w.pts.len() >= 2
            && w.pts.iter().all(|p| p.is_finite())
            && edges.len() + w.pts.len() <= MAX_EDGES
            && cad_geom::arc_plane::samples_span_arc(first, last, arc.start, arc.end, MERGE_TOL)
        {
            arcs.push((w.id.as_str(), arc, nodes.add(first), nodes.add(last)));
        }
        for pair in w.pts.windows(2) {
            if pair[0].dist(pair[1]) > MERGE_TOL && edges.len() < MAX_EDGES {
                let (a, b) = (nodes.add(pair[0]), nodes.add(pair[1]));
                edges.push(Edge3 { a, b, id: w.id.clone(), from_wire: true });
            }
        }
    }
    if edges.is_empty() {
        return Vec::new();
    }
    // How long each curve is as its edges, in whatever planes they lie.
    let mut drawn: HashMap<&str, f64> = HashMap::new();
    for e in &edges {
        if let (Some(a), Some(b)) = (nodes.pts.get(e.a), nodes.pts.get(e.b)) {
            *drawn.entry(e.id.as_str()).or_default() += a.dist(*b);
        }
    }
    // The planes the nodes span, deduplicated. A plane needs at least three edges on it, one of
    // them from a wire, to bound anything this module should report. The sketch plane itself is a
    // candidate too (flat 3D loops take part there); profiles bounded only by in-plane curves are
    // dropped below, so nothing is listed twice.
    let mut candidates: Vec<Candidate> = Vec::new();
    add_cycle_planes(&edges, &nodes.pts, &mut candidates);
    if candidates.is_empty() {
        return Vec::new();
    }
    candidates.sort_by(|x, y| x.n.x.total_cmp(&y.n.x).then(x.n.y.total_cmp(&y.n.y)).then(x.n.z.total_cmp(&y.n.z)).then(x.off.total_cmp(&y.off)));

    let mut out: Vec<Profile3D> = Vec::new();
    // The plane (its place in `candidates`) each set of curves was first found bounding a region in.
    // One plane may hold several regions of the same curves: two circles that cross make a lens and
    // two crescents (#39730). The ones after the first are listed after every plane's: a saved Patch
    // keeps its loops by their number, and only the first was listed before.
    let mut seen: HashMap<(i64, i64, i64, i64, String), usize> = HashMap::new();
    let mut more: Vec<Profile3D> = Vec::new();
    let mut looks = MAX_SIDE_LOOKS;
    for (nth_plane, cand) in candidates.iter().enumerate() {
        let on = |p: Vec3| (cand.n.dot(p) - cand.off).abs() <= MERGE_TOL;
        let edges_on: Vec<&Edge3> = edges.iter().filter(|e| on(nodes.pts[e.a]) && on(nodes.pts[e.b])).collect();
        if edges_on.len() < 3 || !edges_on.iter().any(|e| e.from_wire) {
            continue;
        }
        // Project the plane's edges into it and let the ordinary 2D tracing close and nest them.
        let basis = Plane::from_normal(cand.anchor, cand.n);
        let Some(basis) = basis else { continue };
        let mut temp = Sketch::new();
        let mut at: HashMap<usize, usize> = HashMap::new();
        let mut bad = false;
        // The exact arcs that lie in this plane (their own plane is it: the centre on it, the
        // normal along its normal), each as the arc it is; its samples are left out below.
        // With each, whether its normal points against the plane's.
        let mut in_plane: HashMap<&str, Option<(WireArc, usize, usize, bool)>> = arcs
            .iter()
            .filter(|&&(id, _, a, b)| a != b && edges_on.iter().any(|e| e.id == id))
            .filter_map(|&(id, arc, a, b)| {
                let against =
                    cad_geom::arc_plane::arc_sense_in_plane(arc.center, arc.normal, arc.radius, cand.n, cand.off, MERGE_TOL, ARC_PLANE_DEG)?;
                Some((id, Some((arc, a, b, against))))
            })
            .collect();
        let project = |p: Vec3| Vec2 { x: (p - basis.origin).dot(basis.x), y: (p - basis.origin).dot(basis.y) };
        for e in &edges_on {
            // An arc stands where the first of its samples' edges stood: loops are listed in the
            // order of their first curve, and a saved Patch keeps its loops by that number (#36574).
            if let Some(slot) = in_plane.get_mut(e.id.as_str()) {
                if let Some((arc, a, b, against)) = slot.take() {
                    // Its ends are the nodes its neighbours end at, one sketch point each.
                    let mut ends = [0usize; 2];
                    for (slot, end) in ends.iter_mut().zip([a, b]) {
                        *slot = match at.get(&end) {
                            Some(&i) => i,
                            None => match temp.add_point(project(nodes.pts[end]), None) {
                                Ok(i) => {
                                    at.insert(end, i);
                                    i
                                }
                                Err(_) => {
                                    bad = true;
                                    break;
                                }
                            },
                        };
                    }
                    let Ok(c) = temp.add_point(project(arc.center), None) else {
                        bad = true;
                        break;
                    };
                    if bad {
                        break;
                    }
                    let [a, b] = ends;
                    // Counter-clockwise about the arc's normal: the other way round seen from the plane's
                    // other side.
                    let (a, b) = if against { (b, a) } else { (a, b) };
                    temp.curves.push(Curve {
                        id: e.id.clone(),
                        kind: CurveKind::Arc { c, a, b },
                        construction: false,
                        reversed: false,
                        link: None,
                        centerline: false,
                        fixed: false,
                        infinite: false,
                        spline_handle_of: None,
                        spline_control_polygon_of: None,
                        cut_from: None,
                    });
                }
                continue;
            }
            for end in [e.a, e.b] {
                if at.contains_key(&end) {
                    continue;
                }
                match temp.add_point(project(nodes.pts[end]), None) {
                    Ok(i) => {
                        at.insert(end, i);
                    }
                    Err(_) => {
                        bad = true;
                        break;
                    }
                }
            }
            if bad {
                break;
            }
            let (Some(&a), Some(&b)) = (at.get(&e.a), at.get(&e.b)) else {
                bad = true;
                break;
            };
            if a == b {
                continue;
            }
            temp.curves.push(Curve {
                id: e.id.clone(),
                kind: CurveKind::Line { a, b },
                construction: false,
                reversed: false,
                link: None,
                centerline: false,
                fixed: false,
                infinite: false,
                spline_handle_of: None,
                spline_control_polygon_of: None,
                cut_from: None,
            });
        }
        if bad {
            continue;
        }
        // The arcs traced as the arcs they are, by their own length rather than their samples'.
        let arcs = temp.curves.iter().enumerate().filter(|(_, c)| matches!(c.kind, CurveKind::Arc { .. }));
        let arc_lengths: HashMap<&str, f64> = arcs.map(|(k, c)| (c.id.as_str(), temp.segs(k).iter().map(Seg2::length).sum())).collect();
        let whole = |lp: &Loop2, ids: &[String]| {
            let length = |id: &String| arc_lengths.get(id.as_str()).or_else(|| drawn.get(id.as_str())).copied().unwrap_or(f64::INFINITY);
            runs_along_whole(lp, ids.iter().map(length))
        };
        for p in find_profiles(&temp) {
            if p.area < MIN_AREA {
                continue;
            }
            let outer = dedupe(&p.outer_curves);
            let holes: Vec<Vec<String>> = p.hole_curves.iter().map(|h| dedupe(h)).collect();
            // A loop bounded only by in-plane curves is already one of the sketch's 2D profiles.
            if outer.iter().chain(holes.iter().flatten()).all(|id| plane_line_ids.contains(id)) {
                continue;
            }
            let key = (
                (cand.n.x * 1e6).round() as i64,
                (cand.n.y * 1e6).round() as i64,
                (cand.n.z * 1e6).round() as i64,
                (cand.off * 1e4).round() as i64,
                {
                    let mut ids: Vec<&str> = outer.iter().map(String::as_str).chain(holes.iter().flatten().map(String::as_str)).collect();
                    ids.sort_unstable();
                    ids.join("|")
                },
            );
            let list = match seen.entry(key) {
                Entry::Vacant(new) => {
                    new.insert(nth_plane);
                    &mut out
                }
                Entry::Occupied(had) if *had.get() == nth_plane => &mut more,
                // The same plane again, a rounding away: its regions are listed.
                Entry::Occupied(_) => continue,
            };
            let outer_whole = whole(&p.region.outer, &outer);
            let holes_whole = holes.iter().enumerate().map(|(k, ids)| p.region.holes.get(k).is_some_and(|h| whole(h, ids))).collect();
            let outer_sides = if outer_whole { Vec::new() } else { sides_of(sk, plane, &basis, &p.region.outer, &outer, &mut looks) };
            list.push(Profile3D {
                plane: basis,
                region: p.region,
                outer_curves: outer,
                hole_curves: holes,
                outer_whole,
                holes_whole,
                outer_sides,
                area: p.area,
                centroid: basis.origin + basis.x * p.centroid.x + basis.y * p.centroid.y,
            });
        }
    }
    out.append(&mut more);
    out
}

/// The side of each of the curves `ids` that the loop `outer` of the plane `basis` lies on
/// ([`Profile3D::outer_sides`]); `looks` is what is left of [`MAX_SIDE_LOOKS`].
fn sides_of(sk: &Sketch, plane: Plane, basis: &Plane, outer: &Loop2, ids: &[String], looks: &mut usize) -> Vec<LoopSide> {
    // The curve's points in space and, for an exact arc, its centre and normal.
    let run = |id: &String| -> Option<(Cow<'_, [Vec3]>, Option<(Vec3, Vec3)>)> {
        if let Some(w) = sk.wire_index(id).and_then(|i| sk.wires.get(i)) {
            return Some((Cow::Borrowed(w.pts.as_slice()), w.arc.map(|a| (a.center, a.normal))));
        }
        let CurveKind::Line { a, b } = sk.curves.get(sk.curve_index(id)?)?.kind else { return None };
        Some((Cow::Owned(vec![plane.to_world(sk.point(a)?), plane.to_world(sk.point(b)?)]), None))
    };
    let Some(runs) = ids.iter().map(run).collect::<Option<Vec<_>>>() else { return Vec::new() };
    let points: usize = runs.iter().map(|(points, _)| points.len()).sum();
    let Some(left) = looks.checked_sub(points.saturating_mul(outer.segs.len())) else { return Vec::new() };
    *looks = left;
    let curves: Vec<RunCurve> = runs.iter().map(|(points, circle)| RunCurve { points, circle: *circle }).collect();
    loop_sides(basis, outer, &curves, SIDE_TOL).unwrap_or_default()
}

/// Whether the traced loop `lp` runs along the whole of each of its curves, `lengths` theirs. The
/// tracing goes along each part of a curve at most once, so the loop is as long as its curves
/// together when it uses all of each, and shorter by whatever part it leaves out.
fn runs_along_whole(lp: &Loop2, lengths: impl Iterator<Item = f64>) -> bool {
    let (all, slack) = lengths.fold((0.0, 0.0), |(all, slack), l| (all + l, slack + WHOLE_CURVE_TOL));
    let run: f64 = lp.segs.iter().map(Seg2::length).sum();
    all - run <= slack
}

/// Union-find root with path halving; an index outside `parent` is its own root.
fn find_root(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&p) = parent.get(i) {
        if p == i {
            break;
        }
        let gp = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(i) {
            *slot = gp;
        }
        i = gp;
    }
    i
}

/// Adds the plane through three points if it is new and there is room.
fn push_plane(a: Vec3, b: Vec3, c: Vec3, candidates: &mut Vec<Candidate>) {
    if candidates.len() >= MAX_PLANES {
        return;
    }
    let (ab, ac) = (b - a, c - a);
    let n = ab.cross(ac);
    let len = n.len();
    if len < 1e-12 || len < 1e-9 * ab.len().max(1e-300) * ac.len().max(1e-300) {
        return;
    }
    let (n, off) = canonical(n / len, n.dot(a) / len);
    if candidates.iter().any(|p| (p.n.dot(n) - 1.0).abs() < 1e-9 && (p.off - off).abs() < 1e-6) {
        return;
    }
    candidates.push(Candidate { n, off, anchor: a });
}

/// The plane through the first point, the one farthest from it, and the one farthest from their
/// line: the plane a planar point set lies in, found from the points themselves.
fn add_spanning_plane(ids: &[usize], pts: &[Vec3], candidates: &mut Vec<Candidate>) {
    let p = |i: usize| pts.get(i).copied();
    let Some(a) = ids.first().and_then(|&i| p(i)) else { return };
    let dist = |i: usize, f: &dyn Fn(Vec3) -> f64| p(i).map_or(0.0, f);
    let Some(b) = ids.iter().copied().max_by(|&i, &j| dist(i, &|q| q.dist(a)).total_cmp(&dist(j, &|q| q.dist(a)))).and_then(p) else { return };
    let chord = b - a;
    let Some(c) =
        ids.iter().copied().max_by(|&i, &j| dist(i, &|q| chord.cross(q - a).len()).total_cmp(&dist(j, &|q| chord.cross(q - a).len()))).and_then(p)
    else {
        return;
    };
    push_plane(a, b, c, candidates);
}

/// Candidate planes from the graph's cycles. A closed loop only uses edges that lie on a cycle,
/// so edges that do not (a wire hanging off the loop, a branch leading elsewhere) are dropped
/// first: they cannot bound anything, and however many there are they cannot crowd a loop's plane
/// out. Each remaining connected piece gives the plane its points span (a planar loop of any
/// length lies wholly in it), and each corner gives the plane through it and its two neighbours
/// (a loop lies in the plane of any of its corners, and a plane holding only part of a wire, one
/// tooth of a zigzag, is found the same way). Nothing is thinned, so the work is linear in the
/// edges plus the pairs of cycle edges meeting at a node.
fn add_cycle_planes(edges: &[Edge3], pts: &[Vec3], candidates: &mut Vec<Candidate>) {
    let n = pts.len();
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); n];
    for (i, e) in edges.iter().enumerate() {
        if e.a == e.b {
            continue;
        }
        if let Some(l) = adj.get_mut(e.a) {
            l.push((e.b, i));
        }
        if let Some(l) = adj.get_mut(e.b) {
            l.push((e.a, i));
        }
    }
    let bridge = bridges(&adj, edges.len());
    // Neighbours over cycle edges only, and the pieces they connect.
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut parent: Vec<usize> = (0..n).collect();
    for (i, e) in edges.iter().enumerate() {
        if e.a == e.b || bridge.get(i).copied().unwrap_or(true) {
            continue;
        }
        if let Some(l) = near.get_mut(e.a) {
            l.push(e.b);
        }
        if let Some(l) = near.get_mut(e.b) {
            l.push(e.a);
        }
        let (ra, rb) = (find_root(&mut parent, e.a), find_root(&mut parent, e.b));
        if let Some(slot) = parent.get_mut(ra) {
            *slot = rb;
        }
    }
    let mut pieces: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for v in 0..n {
        if near.get(v).is_some_and(|l| !l.is_empty()) {
            pieces.entry(find_root(&mut parent, v)).or_default().push(v);
        }
    }
    for ids in pieces.values() {
        add_spanning_plane(ids, pts, candidates);
    }
    for (v, l) in near.iter_mut().enumerate() {
        l.sort_unstable();
        l.dedup();
        let Some(&c) = pts.get(v) else { continue };
        for (i, &x) in l.iter().enumerate() {
            for &y in l.iter().skip(i + 1) {
                if candidates.len() >= MAX_PLANES {
                    return;
                }
                if let (Some(&a), Some(&b)) = (pts.get(x), pts.get(y)) {
                    // A nearly straight corner gives a plane that is mostly round-off.
                    let (u, w) = (a - c, b - c);
                    if u.cross(w).len() > 1e-4 * u.len() * w.len() {
                        push_plane(c, a, b, candidates);
                    }
                }
            }
        }
    }
}

/// Which edges are bridges (on no cycle): an iterative depth-first search with low-links, so a
/// long chain cannot overflow the stack. Parallel edges are told apart by their index.
fn bridges(adj: &[Vec<(usize, usize)>], edge_count: usize) -> Vec<bool> {
    let n = adj.len();
    let mut bridge = vec![false; edge_count];
    let mut disc = vec![usize::MAX; n];
    let mut low = vec![0usize; n];
    let mut clock = 0usize;
    for root in 0..n {
        if disc.get(root).copied() != Some(usize::MAX) {
            continue;
        }
        // (node, edge it was reached by, next neighbour to look at)
        let mut stack: Vec<(usize, usize, usize)> = vec![(root, usize::MAX, 0)];
        if let Some(d) = disc.get_mut(root) {
            *d = clock;
        }
        if let Some(l) = low.get_mut(root) {
            *l = clock;
        }
        clock += 1;
        while let Some(&(v, via, k)) = stack.last() {
            if let Some(&(w, ei)) = adj.get(v).and_then(|l| l.get(k)) {
                if let Some(top) = stack.last_mut() {
                    top.2 += 1;
                }
                if ei == via {
                    continue;
                }
                match disc.get(w).copied() {
                    Some(usize::MAX) => {
                        if let Some(d) = disc.get_mut(w) {
                            *d = clock;
                        }
                        if let Some(l) = low.get_mut(w) {
                            *l = clock;
                        }
                        clock += 1;
                        stack.push((w, ei, 0));
                    }
                    Some(dw) => {
                        if let Some(l) = low.get_mut(v) {
                            *l = (*l).min(dw);
                        }
                    }
                    None => {}
                }
            } else {
                stack.pop();
                if let Some(&(p, _, _)) = stack.last() {
                    let lv = low.get(v).copied().unwrap_or(0);
                    if let Some(l) = low.get_mut(p) {
                        *l = (*l).min(lv);
                    }
                    if lv > disc.get(p).copied().unwrap_or(0)
                        && let Some(b) = bridge.get_mut(via)
                    {
                        *b = true;
                    }
                }
            }
        }
    }
    bridge
}

/// The list with repeats dropped, order kept (a wire of several segments bounds one loop edge).
fn dedupe(ids: &[String]) -> Vec<String> {
    let mut seen: HashSet<&str> = HashSet::new();
    ids.iter().filter(|id| seen.insert(id.as_str())).cloned().collect()
}

#[cfg(test)]
#[path = "profiles3d_tests.rs"]
mod tests;
