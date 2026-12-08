//! How smooth the groups' outlines are (not in the studio).
//!
//! A group's outline should be as smooth as its tolerance allows: a face's true edge is a smooth curve, and a
//! jagged outline (a staircase of facets along a tangent edge) is a worse face for an export than one a little
//! further from its surface. The measure is the boundary's turning: every mesh edge between two groups is boundary,
//! and at each vertex where a boundary curve just continues (two boundary edges meet) it turns by the angle between
//! them. Vertices where three or more boundary edges meet are corners, where faces meet, and do not count. The
//! total, in turns (2 pi), is 1 for a circular edge and grows with every zig-zag; lower is better. The outline's
//! length, the perimeter (each edge between two groups once: half the sum of the groups' perimeters), is the other
//! measure: shorter is better.

use super::geom::*;
use super::mesh::{Mesh, exact_key};
use solidcraft_math::det::DetMath;
use std::collections::HashMap;

/// The boundary between the groups `owner` paints (facets < 0 belong to none, and border nothing): its vertices'
/// positions and, for each vertex, the vertices it is joined to by boundary edges.
fn boundary(mesh: &Mesh, owner: &[i64]) -> (Vec<V3>, Vec<Vec<usize>>) {
    let mut id: HashMap<[u64; 3], usize> = HashMap::new();
    let mut pos: Vec<V3> = Vec::new();
    let mut links: Vec<Vec<usize>> = Vec::new();
    let mut vertex = |q: V3, pos: &mut Vec<V3>, links: &mut Vec<Vec<usize>>| -> usize {
        *id.entry(exact_key(q)).or_insert_with(|| {
            pos.push(q);
            links.push(Vec::new());
            pos.len() - 1
        })
    };
    for t in 0..mesh.count {
        for e in &mesh.adjacency[t] {
            let n = e.neighbor;
            if n <= t || owner[t] < 0 || owner[n] < 0 || owner[t] == owner[n] {
                continue;
            }
            let theirs: Vec<[u64; 3]> = (0..3).map(|k| exact_key(mesh.corner(n, k))).collect();
            let shared: Vec<V3> = (0..3).map(|k| mesh.corner(t, k)).filter(|q| theirs.contains(&exact_key(*q))).collect();
            if shared.len() != 2 {
                continue;
            }
            let a = vertex(shared[0], &mut pos, &mut links);
            let b = vertex(shared[1], &mut pos, &mut links);
            if a != b && !links[a].contains(&b) {
                links[a].push(b);
                links[b].push(a);
            }
        }
    }
    (pos, links)
}

/// The turning (radians) at a boundary vertex `v` joined to `a` and `b`: pi less the angle between the two edges.
pub fn turning_at(v: V3, a: V3, b: V3) -> f64 {
    let (x, y) = (sub(a, v), sub(b, v));
    let (nx, ny) = (norm(x), norm(y));
    if !(nx > 0.0 && ny > 0.0) {
        return 0.0;
    }
    std::f64::consts::PI - (dot(x, y) / (nx * ny)).clamp(-1.0, 1.0).det_acos()
}

/// The groups' outlines: their total turning (in turns) and length.
#[derive(Clone, Copy, Debug)]
pub struct Outline {
    pub turns: f64,
    pub length: f64,
}

/// The total turning and length of the boundary between the groups `owner` paints.
pub fn outline(mesh: &Mesh, owner: &[i64]) -> Outline {
    let (pos, links) = boundary(mesh, owner);
    let mut turning = 0.0;
    let mut length = 0.0;
    for (v, l) in links.iter().enumerate() {
        for &w in l {
            if w > v {
                length += norm(sub(pos[w], pos[v]));
            }
        }
        if l.len() == 2 {
            turning += turning_at(pos[v], pos[l[0]], pos[l[1]]);
        }
    }
    Outline { turns: turning / std::f64::consts::TAU, length }
}

/// What a junction (three or more boundary edges at a vertex) or a loose end costs in the smoothing pass's score, in
/// radians: half a turn, so a move cannot buy smoothness by making corners.
const CORNER: f64 = std::f64::consts::PI;
/// A group stays connected when a facet leaves it: its facets next to the facet must reach each other within this
/// many steps through the group.
const REACH: usize = 64;
/// The most passes over the boundary.
const PASSES: usize = 20;

/// The mesh's vertices (by position) and edges, for local outline scores.
struct Topo {
    /// Vertex of each corner (t * 3 + k).
    vid: Vec<usize>,
    pos: Vec<V3>,
    /// Facets around each vertex.
    fan: Vec<Vec<usize>>,
    /// The facet across each edge (t * 3 + k: corners k, k + 1), if one.
    across: Vec<Option<usize>>,
}

impl Topo {
    fn new(mesh: &Mesh) -> Topo {
        let mut id: HashMap<[u64; 3], usize> = HashMap::new();
        let mut pos = Vec::new();
        let mut vid = Vec::with_capacity(mesh.count * 3);
        for t in 0..mesh.count {
            for k in 0..3 {
                let q = mesh.corner(t, k);
                let v = *id.entry(exact_key(q)).or_insert_with(|| {
                    pos.push(q);
                    pos.len() - 1
                });
                vid.push(v);
            }
        }
        let mut fan = vec![Vec::new(); pos.len()];
        let mut edges: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
        for t in 0..mesh.count {
            for k in 0..3 {
                fan[vid[t * 3 + k]].push(t);
                let (a, b) = (vid[t * 3 + k], vid[t * 3 + (k + 1) % 3]);
                edges.entry((a.min(b), a.max(b))).or_default().push(t);
            }
        }
        let mut across = vec![None; mesh.count * 3];
        for t in 0..mesh.count {
            for k in 0..3 {
                let (a, b) = (vid[t * 3 + k], vid[t * 3 + (k + 1) % 3]);
                let on = &edges[&(a.min(b), a.max(b))];
                // a manifold edge: the one other facet
                if on.len() == 2 {
                    across[t * 3 + k] = on.iter().copied().find(|&o| o != t);
                }
            }
        }
        Topo { vid, pos, fan, across }
    }

    /// The outline's score at vertex v: its turning if two boundary edges meet there, CORNER if one or three or
    /// more do, 0 off the boundary.
    fn score_at(&self, v: usize, owner: &[i64]) -> f64 {
        let mut ends: Vec<usize> = Vec::new();
        for &t in &self.fan[v] {
            for k in 0..3 {
                let (a, b) = (self.vid[t * 3 + k], self.vid[t * 3 + (k + 1) % 3]);
                if a != v && b != v {
                    continue;
                }
                let Some(n) = self.across[t * 3 + k] else {
                    continue;
                };
                if owner[t] < 0 || owner[n] < 0 || owner[t] == owner[n] {
                    continue;
                }
                let w = if a == v { b } else { a };
                if !ends.contains(&w) {
                    ends.push(w);
                }
            }
        }
        match ends.len() {
            0 => 0.0,
            2 => turning_at(self.pos[v], self.pos[ends[0]], self.pos[ends[1]]),
            _ => CORNER,
        }
    }

    fn score(&self, t: usize, owner: &[i64]) -> f64 {
        (0..3).map(|k| self.score_at(self.vid[t * 3 + k], owner)).sum()
    }

    /// The length of t's edges that are boundary.
    fn edge_length(&self, t: usize, owner: &[i64]) -> f64 {
        (0..3)
            .filter(|&k| self.across[t * 3 + k].is_some_and(|n| owner[n] >= 0 && owner[t] >= 0 && owner[n] != owner[t]))
            .map(|k| {
                let (a, b) = (self.vid[t * 3 + k], self.vid[t * 3 + (k + 1) % 3]);
                norm(sub(self.pos[a], self.pos[b]))
            })
            .sum()
    }

    /// Group g's facets next to t still reach each other through g without t.
    fn stays_connected(&self, t: usize, g: i64, owner: &[i64]) -> bool {
        let mine: Vec<usize> = (0..3).filter_map(|k| self.across[t * 3 + k]).filter(|&n| owner[n] == g).collect();
        if mine.len() < 2 {
            return true;
        }
        // from the first, reach the others
        let mut seen = vec![mine[0]];
        let mut queue = std::collections::VecDeque::from([mine[0]]);
        while let Some(f) = queue.pop_front() {
            if seen.len() > REACH {
                return false;
            }
            for k in 0..3 {
                let Some(n) = self.across[f * 3 + k] else {
                    continue;
                };
                if n != t && owner[n] == g && !seen.contains(&n) {
                    seen.push(n);
                    queue.push_back(n);
                }
            }
            if mine.iter().all(|m| seen.contains(m)) {
                return true;
            }
        }
        mine.iter().all(|m| seen.contains(m))
    }
}

/// A pass over every facet asks its watch every this many facets.
pub(crate) const WATCH_EVERY: usize = 4096;

/// Smooths the groups' outlines: a boundary facet moves to the neighbouring group across one of its edges when that
/// group's surface holds it (every vertex within the exact bar, or that group's own deviation; facing along it), the
/// outline gets smoother or shorter there and neither rougher nor longer (the score at its corners, the length of its
/// boundary edges), and the group it leaves stays connected and not empty. Repeats until no
/// move helps. The groups' deviations are refitted on their own surfaces; returns how many facets moved.
pub fn smooth_outlines(mesh: &Mesh, groups: &mut [super::paint::Group], owner: &mut [i64], watch: &super::watch::Watch) -> usize {
    use super::supergroup::{fit_on, holds};
    let topo = Topo::new(mesh);
    let exact = mesh.exact();
    let mut size: Vec<usize> = groups.iter().map(|g| g.tris.len()).collect();
    let mut moved = 0;
    let mut changed = vec![false; groups.len()];
    for _ in 0..PASSES {
        let mut any = false;
        for t in 0..mesh.count {
            // asked every so many facets: a pass over a large mesh is long
            if t % WATCH_EVERY == 0 && watch.cancelled() {
                break;
            }
            let a = owner[t];
            if a < 0 || size[a as usize] <= 1 {
                continue;
            }
            // neighbouring groups across t's edges, in edge order
            let mut cands: Vec<usize> = Vec::new();
            for k in 0..3 {
                if let Some(n) = topo.across[t * 3 + k] {
                    let b = owner[n];
                    if b >= 0 && b != a && !cands.contains(&(b as usize)) {
                        cands.push(b as usize);
                    }
                }
            }
            if cands.is_empty() {
                continue;
            }
            let before = topo.score(t, owner);
            let long = topo.edge_length(t, owner);
            let mut best: Option<(f64, usize)> = None;
            for b in cands {
                let g = &groups[b];
                let Some(fit) = g.fit else { continue };
                let near = exact.max(g.max_deviation);
                if !holds(&[t], mesh, &fit.surface, near) {
                    continue;
                }
                owner[t] = b as i64;
                let after = topo.score(t, owner);
                let longer = topo.edge_length(t, owner);
                owner[t] = a;
                // better in turning or length, and worse in neither
                let eps = 1e-9 * (1.0 + long);
                let better = (after < before - 1e-9 && longer <= long + eps) || (longer < long - eps && after <= before + 1e-9);
                if better && best.is_none_or(|(s, _)| after < s) {
                    best = Some((after, b));
                }
            }
            let Some((_, b)) = best else { continue };
            if !topo.stays_connected(t, a, owner) {
                continue;
            }
            owner[t] = b as i64;
            size[a as usize] -= 1;
            size[b] += 1;
            changed[a as usize] = true;
            changed[b] = true;
            moved += 1;
            any = true;
        }
        if !any {
            break;
        }
    }
    if moved == 0 {
        return 0;
    }
    for g in groups.iter_mut() {
        g.tris.clear();
    }
    for t in 0..mesh.count {
        if owner[t] >= 0 {
            groups[owner[t] as usize].tris.push(t);
        }
    }
    for (g, &c) in groups.iter_mut().zip(&changed) {
        if !c {
            continue;
        }
        if let Some(f) = g.fit {
            let (fit, max_deviation) = fit_on(&g.tris, mesh, &f.surface);
            g.fit = Some(fit);
            g.max_deviation = max_deviation;
        }
    }
    moved
}
