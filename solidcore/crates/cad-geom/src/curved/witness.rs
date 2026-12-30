//! The exact signed distance from a point to a part, and with it the two answers that need a point
//! of one part inside the other: whether one part holds the other where their boundaries are apart,
//! and a point of one boundary deep inside the other where they come within the touch band.
use cad_values::Vec3;

use crate::prelude::*;

use super::Curved;
use super::geom::Kind;
use super::search::{Found, Pair, Side, Spot, ring_points};
use super::trim::{NEAR, edge_distance, holds_with};

/// The exact signed distance from `p` (the part's own frame) to the part's boundary, negative
/// inside: the nearest of its faces' interiors, edges and vertices, signed by that feature's
/// outward normal (for an edge the sum of its faces' normals, for a vertex the normals weighted by
/// the angle each face has there). `None` where the nearest feature's side cannot be told (a point
/// on a face's axis or centre, a vertex without a normal) or features as near disagree.
pub(crate) fn signed_distance(body: &Curved, p: Vec3) -> Option<f64> {
    let near = NEAR * body.scale;
    // Each feature's distance and the sign it gives (`None`: not known).
    let mut found: Vec<(f64, Option<f64>)> = Vec::new();
    let mut best = f64::INFINITY;
    let mut add = |d: f64, sign: Option<f64>, best: &mut f64| {
        *best = best.min(d);
        found.push((d, sign));
    };
    for face in &body.faces {
        if p.dist(face.center) - face.radius > best {
            continue;
        }
        let nr = face.surf.near(p);
        let g = nr.g;
        if let Some(foot) = nr.foot {
            let (on, by_edge) = if matches!(face.surf.kind, Kind::Cone { .. })
                && foot.dist(face.surf.f.o) <= near
            {
                (Some(face.apex), false)
            } else {
                let ed = edge_distance(&body.edges, face, foot);
                (holds_with(body.scale, face, foot, ed), ed <= near)
            };
            // Within the edges' reach the face's own sign still holds: an edge as near is
            // signed the same way. Further from them, a foot the face's test cannot place
            // (its path passes an edge's end) may be off the face: its sign is not told.
            match on {
                Some(true) => add(g.abs(), Some(g), &mut best),
                None if by_edge => add(g.abs(), Some(g), &mut best),
                None => add(g.abs(), None, &mut best),
                Some(false) => {}
            }
        } else {
            // On the axis or at the centre: a circle of points (or the whole sphere) is as near;
            // the face's sign holds where one of them is on the face.
            let ring = ring_points(&face.surf, p);
            let on = if ring.is_empty() {
                Some(face.cells.iter().any(|c| c.inside))
            } else {
                ring.iter()
                    .map(|q| holds_with(body.scale, face, *q, edge_distance(&body.edges, face, *q)))
                    .find(|x| *x != Some(false))
                    .map(|x| x == Some(true))
            };
            match on {
                Some(true) => add(g.abs(), Some(g), &mut best),
                Some(false) => add(g.abs(), None, &mut best),
                None => {}
            }
        }
    }
    for e in &body.edges {
        if p.dist(e.center) - e.radius > best {
            continue;
        }
        let (t, q) = e.curve.nearest(p);
        if t <= 0.0 || t >= e.curve.end() {
            continue;
        }
        let normal = |f: usize| body.faces.get(f).and_then(|x| x.surf.normal(q));
        let sign = match (normal(e.faces[0]), normal(e.faces[1])) {
            (Some(n1), Some(n2)) => {
                let s = (p - q).dot(n1 + n2);
                (s != 0.0).then_some(s)
            }
            _ => None,
        };
        add(p.dist(q), sign, &mut best);
    }
    for v in &body.vertices {
        let d = p.dist(v.p);
        if d > best {
            continue;
        }
        let sign = v.normal.map(|n| (p - v.p).dot(n)).filter(|s| *s != 0.0);
        add(d, sign, &mut best);
    }
    for face in body.faces.iter().filter(|f| f.apex) {
        let o = face.surf.f.o;
        let s = (p - o).dot(face.surf.f.a * (-face.surf.sense));
        add(p.dist(o), (s != 0.0).then_some(s), &mut best);
    }
    // The features as near as the nearest: those whose side is known have to agree; one whose side
    // is not known (a vertex at a sphere's pole, a circle of points on an axis) is left to them.
    let tie = best + 1e-12 * body.scale + 1e-9 * best;
    let mut sign = 0.0;
    for (_, s) in found.iter().filter(|(d, _)| *d <= tie) {
        let Some(s) = s else { continue };
        if sign != 0.0 && s.signum() != sign {
            return None;
        }
        sign = s.signum();
    }
    (sign != 0.0).then_some(sign * best)
}

/// Most points tried along each local search.
const STEPS: usize = 200;

impl Pair<'_> {
    /// The signed distance from `x` (first part's frame) to side `s`'s part.
    fn depth_in(&self, s: usize, x: Vec3) -> Option<f64> {
        let side = self.side(s);
        signed_distance(side.body, side.to_own.point(x))
    }

    /// Where the boundaries are apart: whether a piece of one part's boundary is inside the other,
    /// told by one point of each piece. `None` where a point's side cannot be told.
    pub fn holds_other(&self) -> Option<bool> {
        for s in 0..2 {
            let me = self.side(s);
            for shell in &me.body.shells {
                let mut told = None;
                for x in shell_points(me, shell) {
                    if let Some(d) = self.depth_in(1 - s, x) {
                        told = Some(d < 0.0);
                        break;
                    }
                }
                match told {
                    Some(true) => return Some(true),
                    Some(false) => {}
                    None => return None,
                }
            }
        }
        Some(false)
    }

    /// Where the boundaries come within `touch`: how deep a point of one boundary is inside the
    /// other part, where one deeper than `touch` is found near the pairs the search found, at the
    /// parts' vertices and edges, or by a local search from the deepest of those.
    pub fn witness(&self, found: &Found, touch: f64) -> Option<f64> {
        let mut tried: Vec<(f64, usize, Spot)> = Vec::new();
        let look = |s: usize, spot: Spot, tried: &mut Vec<(f64, usize, Spot)>| -> Option<f64> {
            let x = self.side(s).spot_point(spot)?;
            let d = self.depth_in(1 - s, x)?;
            tried.push((d, s, spot));
            (d < -touch).then_some(-d)
        };
        for (a, b) in found.seeds.iter().rev() {
            for (s, spot) in [(0, *a), (1, *b)] {
                if let Some(d) = look(s, spot, &mut tried) {
                    return Some(d);
                }
            }
        }
        for (s, side) in self.sides.iter().enumerate() {
            for i in 0..side.points.len() {
                if let Some(d) = look(s, Spot::Point(i), &mut tried) {
                    return Some(d);
                }
            }
        }
        for (s, side) in self.sides.iter().enumerate() {
            for (e, edge) in side.body.edges.iter().enumerate() {
                for p in &edge.pieces {
                    if let Some(d) = look(s, Spot::Edge(e, 0.5 * (p.s0 + p.s1)), &mut tried) {
                        return Some(d);
                    }
                }
            }
        }
        // Local searches from the seeds and the deepest points tried.
        let mut starts: Vec<(f64, usize, Spot)> = tried
            .iter()
            .filter(|t| !matches!(t.2, Spot::Point(_)))
            .copied()
            .collect();
        starts.sort_by(|a, b| a.0.total_cmp(&b.0));
        starts.truncate(2);
        for (a, b) in found.seeds.iter().rev().take(2) {
            starts.push((0.0, 0, *a));
            starts.push((0.0, 1, *b));
        }
        for (_, s, spot) in starts {
            if let Some(d) = self.descend(s, spot, touch) {
                return Some(d);
            }
        }
        None
    }

    /// A compass search from `spot` along its face or edge for the point deepest in the other part.
    fn descend(&self, s: usize, spot: Spot, touch: f64) -> Option<f64> {
        let side = self.side(s);
        let scale = side.body.scale;
        let depth = |spot: Spot| side.spot_point(spot).and_then(|x| self.depth_in(1 - s, x));
        let mut here = spot;
        let mut best = depth(here)?;
        let mut step = 0.02 * scale;
        let mut tries = 0;
        while step > 1e-7 * scale && tries < STEPS {
            let moves: Vec<Spot> = match here {
                Spot::Face(f, uv) => {
                    let sp = side.surfs.get(f)?.spread(uv, uv);
                    let (du, dv) = (
                        step / sp.su.max(1e-9 * scale),
                        step / sp.sv.max(1e-9 * scale),
                    );
                    vec![
                        Spot::Face(f, [uv[0] + du, uv[1]]),
                        Spot::Face(f, [uv[0] - du, uv[1]]),
                        Spot::Face(f, [uv[0], uv[1] + dv]),
                        Spot::Face(f, [uv[0], uv[1] - dv]),
                    ]
                }
                Spot::Edge(e, t) => {
                    let c = side.curves.get(e)?;
                    let dt = step / c.speed();
                    vec![
                        Spot::Edge(e, (t + dt).min(c.end())),
                        Spot::Edge(e, (t - dt).max(0.0)),
                    ]
                }
                Spot::Point(_) => return None,
            };
            let mut moved = false;
            for m in moves {
                tries += 1;
                if let Some(d) = depth(m)
                    && d < best
                {
                    best = d;
                    here = m;
                    moved = true;
                    if best < -touch {
                        return Some(-best);
                    }
                    break;
                }
            }
            if !moved {
                step *= 0.5;
            }
        }
        (best < -touch).then_some(-best)
    }
}

/// Points of a shell's boundary (first part's frame): its edges' middles, and the middles of cells
/// wholly on its faces.
fn shell_points(side: &Side<'_>, shell: &[usize]) -> Vec<Vec3> {
    let body = side.body;
    let mut out = Vec::new();
    for f in shell {
        let Some(face) = body.faces.get(*f) else {
            continue;
        };
        for e in face.bounds.iter().take(2) {
            if let Some(c) = side.curves.get(*e) {
                out.push(c.point(0.37 * c.end()));
            }
        }
        if let (Some(cell), Some(surf)) = (face.cells.iter().find(|c| c.inside), side.surfs.get(*f))
        {
            out.push(surf.point(
                0.5 * (cell.lo[0] + cell.hi[0]),
                0.5 * (cell.lo[1] + cell.hi[1]),
            ));
        }
        if out.len() >= 6 {
            break;
        }
    }
    out
}
