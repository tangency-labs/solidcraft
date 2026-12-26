//! Bounded quad topology tools independent of document and viewport state.
use super::{Cage, Result, bad, key, symmetry::Symmetry};
use cad_geom::{loop_flatten::newell_plane, plane_geom::farthest_from_plane, ring::Ring};
use cad_values::Vec3;
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FillMode {
    Automatic,
    Single,
    Minimal,
    Star,
}

pub use solidcraft_kernel::form_services::form_cage::MAX_BRIDGE_SEGMENTS;

/// How [`Cage::bridge_with`] joins two openings. The default is one row of faces between the
/// nearest pairing of their points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BridgeOptions {
    /// Rows of faces across the gap, 1 to [`MAX_BRIDGE_SEGMENTS`]. Every row after the first puts a
    /// ring of new points between the openings, on curves that leave each opening the way its
    /// faces reach it (the kernel's `form_cage::bridge`).
    pub segments: usize,
    /// Turns the pairing by this many points of the second opening, the way the first opening
    /// runs; negative turns it back. 0 keeps the nearest pairing.
    pub offset: i64,
    /// How far the rings' curves follow the faces' direction at both openings, 0 to 1: 0 puts
    /// the rings on straight lines, 1 lets each curve leave fully along the faces. One row has
    /// no rings and ignores it.
    pub blend: f64,
}
impl Default for BridgeOptions {
    fn default() -> Self {
        Self { segments: 1, offset: 0, blend: 1.0 }
    }
}

/// One row of quads between two closed rings of `first` and `second` points, as the steps it takes
/// along both: each cell is where it starts and where it ends, counted along the first ring and
/// along the second. The last cell ends where the first starts, one turn on.
///
/// A cell that takes one step along each ring is an ordinary quad. Where the rings differ, some
/// cells take two steps along the longer ring and none along the other: a quad with three corners
/// on the longer ring, which takes up two of its extra points. Those cells are spread evenly around
/// the rings. `first + second` must be even.
pub(super) fn bridge_cells(first: usize, second: usize) -> Vec<[[usize; 2]; 2]> {
    let (mut i, mut j) = (0, 0);
    let mut cells = Vec::with_capacity((first + second) / 2);
    while i < first || j < second {
        let start = [i, j];
        for _ in 0..2 {
            if i < first && (j == second || (i + 1) * second <= (j + 1) * first) {
                i += 1;
            } else {
                j += 1;
            }
        }
        cells.push([start, [i, j]]);
    }
    cells
}

/// The faces of one row of quads between the rings `a` and `b`, appended to `faces`. Both rings
/// run the same way round, against the winding of the new faces along `a` and with it along `b`.
fn bridge_row(a: &[usize], b: &[usize], faces: &mut Vec<Vec<usize>>) {
    let (on_a, on_b) = (|i: usize| a[i % a.len()], |j: usize| b[j % b.len()]);
    for [[i, j], [next_i, next_j]] in bridge_cells(a.len(), b.len()) {
        faces.push(match (next_i - i, next_j - j) {
            (2, _) => vec![on_a(next_i), on_a(i + 1), on_a(i), on_b(j)],
            (_, 2) => vec![on_a(i), on_b(j), on_b(j + 1), on_b(next_j)],
            _ => vec![on_a(next_i), on_a(i), on_b(j), on_b(next_j)],
        });
    }
}

/// The strands along which the rings of a bridge lie, between openings of `first` and `second`
/// points: one for each point of the opening with fewer points, in its order, as the place of its
/// point in the first opening and in the second. A point faces the point it shares an edge with in
/// [`bridge_cells`], or the middle one of the points that cells of three corners join it to.
pub(super) fn bridge_strands(first: usize, second: usize) -> Result<Vec<[usize; 2]>> {
    let first_has_fewer = first <= second;
    // For each point of the opening with fewer points, the first and last point it is joined to.
    let mut joined: Vec<Option<[usize; 2]>> = vec![None; first.min(second)];
    for [[i, j], _] in bridge_cells(first, second) {
        let (own, other) = if first_has_fewer { (i, j) } else { (j, i) };
        let slot = joined.get_mut(own).ok_or_else(|| bad("bridge pairing left its opening"))?;
        *slot = Some(slot.map_or([other, other], |[low, high]| [low.min(other), high.max(other)]));
    }
    joined
        .into_iter()
        .enumerate()
        .map(|(own, span)| {
            let [low, high] = span.ok_or_else(|| bad("bridge pairing skipped a point"))?;
            let other = (low + high) / 2;
            Ok(if first_has_fewer { [own, other] } else { [other, own] })
        })
        .collect()
}

/// How many points a [`BridgeOptions::offset`] turns a boundary of `count` points on: a whole
/// turn is no turn.
pub(super) fn bridge_turn(count: usize, offset: i64) -> Result<usize> {
    let whole = i64::try_from(count).map_err(|_| bad("bridge boundary budget exceeded"))?;
    let turn = offset.checked_rem_euclid(whole).ok_or_else(|| bad("empty bridge boundary"))?;
    usize::try_from(turn).map_err(|_| bad("invalid bridge offset"))
}

/// The faces of a bridge of `segments` rows from ring `a` to ring `b`, both running the same way
/// round, and the strands its rings lie along, as the two points each strand joins. The rows of
/// points are the two rings and between them `segments - 1` rings of new points, which have as
/// many points as the ring with fewer: ring `r` is the points `first_new + r * strands + s`, one
/// on each strand `s`, counted from `a`. One row of faces has no strands.
pub(super) fn bridge_rows(a: &[usize], b: &[usize], segments: usize, first_new: usize) -> Result<(Vec<[usize; 2]>, Vec<Vec<usize>>)> {
    let mut strands = Vec::new();
    let mut rows = vec![a.to_vec()];
    if segments > 1 {
        strands = bridge_strands(a.len(), b.len())?.into_iter().map(|[i, j]| [a[i], b[j]]).collect();
        for ring in 0..segments - 1 {
            rows.push((0..strands.len()).map(|strand| first_new + ring * strands.len() + strand).collect());
        }
    }
    rows.push(b.to_vec());
    let mut faces = Vec::new();
    for (near, far) in rows.iter().zip(rows.iter().skip(1)) {
        bridge_row(near, far, &mut faces);
    }
    Ok((strands, faces))
}

impl Cage {
    /// Split a closed base cage along a separating seam, with independent
    /// compact controls on each new free boundary.
    pub fn split_seam(&self, selected: &[[usize; 2]]) -> Result<[Self; 2]> {
        Ok(self.split_seam_with_map(selected)?.map(|(part, _)| part))
    }
    /// [`Cage::split_seam`], with where each point went in each part. A seam point is in both.
    pub fn split_seam_with_map(&self, selected: &[[usize; 2]]) -> Result<[(Self, BTreeMap<usize, usize>); 2]> {
        self.validate()?;
        if self.faces.iter().any(|f| f.len() != 4) || !self.boundary_loops()?.is_empty() {
            return Err(bad("Unweld requires a closed all-quad base cage"));
        }
        let seam: BTreeSet<_> = selected.iter().map(|e| key(e[0], e[1])).collect();
        let topology = self.topology()?;
        if seam.is_empty()
            || seam.len() != selected.len()
            || seam.iter().any(|e| topology.lookup.get(e).and_then(|&id| topology.edges.get(id)).is_none_or(|e| e.faces.len() != 2))
        {
            return Err(bad("select distinct interior seam edges to unweld"));
        }
        let mut adjacency = vec![Vec::new(); self.faces.len()];
        for edge in &topology.edges {
            if seam.contains(&key(edge.a, edge.b)) {
                continue;
            }
            if let [a, b] = edge.faces.as_slice() {
                adjacency[*a].push(*b);
                adjacency[*b].push(*a);
            }
        }
        let mut seen = BTreeSet::new();
        let mut region = vec![0; self.faces.len()];
        let mut parts = Vec::new();
        for first in 0..self.faces.len() {
            if seen.contains(&first) {
                continue;
            }
            let mut pending = vec![first];
            let mut faces = BTreeSet::new();
            while let Some(id) = pending.pop() {
                if !seen.insert(id) {
                    continue;
                }
                faces.insert(id);
                *region.get_mut(id).ok_or_else(|| bad("invalid seam face"))? = parts.len();
                pending.extend(adjacency.get(id).ok_or_else(|| bad("missing seam adjacency"))?.iter().copied().filter(|id| !seen.contains(id)));
            }
            if parts.len() == 2 {
                return Err(bad("the selected seam must separate exactly two face regions"));
            }
            let mut part = self.clone();
            part.faces = faces.into_iter().map(|id| self.faces.get(id).cloned().ok_or_else(|| bad("invalid seam face"))).collect::<Result<_>>()?;
            parts.push(part.finish_edit_with_map()?);
        }
        if parts.len() != 2 {
            return Err(bad("the selected seam does not separate the cage"));
        }
        for edge in topology.edges.iter().filter(|edge| seam.contains(&key(edge.a, edge.b))) {
            if let [a, b] = edge.faces.as_slice()
                && region.get(*a) == region.get(*b)
            {
                return Err(bad("each selected seam edge must separate the two face regions"));
            }
        }
        let second = parts.pop().ok_or_else(|| bad("missing second seam region"))?;
        let first = parts.pop().ok_or_else(|| bad("missing first seam region"))?;
        Ok([first, second])
    }
    /// `ring` (points of `other`) turned to start where its points lie nearest to those of `a`, and
    /// the sum of the squared distances there.
    fn nearest_pairing(&self, a: &[usize], other: &Self, ring: &[usize]) -> Result<(Vec<usize>, f64)> {
        let mut best = (0, f64::INFINITY);
        for offset in 0..ring.len() {
            let mut score = 0.0;
            for (&v, &w) in a.iter().zip(ring.iter().cycle().skip(offset)) {
                score += (self.point(v)? - other.point(w)?).len2();
            }
            if score < best.1 {
                best = (offset, score);
            }
        }
        let mut ring = ring.to_vec();
        ring.rotate_left(best.0);
        Ok((ring, best.1))
    }
    /// Whether the seam halfway between the paired rings `a` and `b` encloses next to nothing beside
    /// the openings. Between two openings that meet at an angle it encloses the sine of half that
    /// angle, so 5 % is an angle of about 6 degrees.
    fn seam_folds_flat(&self, a: &[usize], other: &Self, b: &[usize]) -> Result<bool> {
        let first = a.iter().map(|&v| self.point(v)).collect::<Result<Vec<_>>>()?;
        let second = b.iter().map(|&v| other.point(v)).collect::<Result<Vec<_>>>()?;
        let seam: Vec<_> = first.iter().zip(&second).map(|(&p, &q)| (p + q) * 0.5).collect();
        let area = |ring: Vec<Vec3>| Ring::new(ring).area_vector().len();
        Ok(area(seam) < 0.05 * area(first).min(area(second)))
    }
    /// Whether the faces joined to the free `edge` all lie in the plane of its opening `ring`: a flat
    /// sheet has no inside, so turning it over changes nothing but its winding.
    fn is_flat_beside(&self, ring: &[usize], edge: [usize; 2]) -> Result<bool> {
        let ring = ring.iter().map(|&v| self.point(v)).collect::<Result<Vec<_>>>()?;
        let Some((centre, normal)) = newell_plane(&ring) else { return Ok(false) };
        let size = ring.iter().map(|&p| (p - centre).len()).fold(0.0, f64::max);
        let mut sheet = Vec::new();
        for id in self.faces_joined_to(edge)? {
            for &v in self.faces.get(id).ok_or_else(|| bad("missing Weld face"))? {
                sheet.push(self.point(v)?);
            }
        }
        Ok(farthest_from_plane(centre, normal, sheet).is_some_and(|(distance, ..)| distance <= 1e-6 * size))
    }
    /// The faces that reach `edge` across shared edges.
    fn faces_joined_to(&self, edge: [usize; 2]) -> Result<BTreeSet<usize>> {
        let topology = self.topology()?;
        let mut neighbours: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for e in &topology.edges {
            if let [f, g] = *e.faces.as_slice() {
                neighbours.entry(f).or_default().push(g);
                neighbours.entry(g).or_default().push(f);
            }
        }
        let seed = topology.lookup.get(&key(edge[0], edge[1])).and_then(|&id| topology.edges.get(id));
        let mut pending = seed.ok_or_else(|| bad("select a free boundary edge on each Form"))?.faces.clone();
        let mut joined = BTreeSet::new();
        while let Some(face) = pending.pop() {
            if joined.insert(face) {
                pending.extend(neighbours.get(&face).into_iter().flatten());
            }
        }
        Ok(joined)
    }
    /// Join equal free openings by identifying their controls; no extra faces
    /// are introduced. Both cages must already use the same coordinate frame.
    pub fn weld_openings(&self, other: &Self, first_edge: [usize; 2], second_edge: [usize; 2]) -> Result<Self> {
        self.validate()?;
        other.validate()?;
        if self.faces.iter().chain(&other.faces).any(|f| f.len() != 4) {
            return Err(bad("Weld requires all-quad base cages"));
        }
        let containing = |cage: &Cage, edge: [usize; 2]| -> Result<Vec<usize>> {
            cage.boundary_loops()?
                .into_iter()
                .find(|l| l.iter().copied().zip(l.iter().copied().cycle().skip(1)).take(l.len()).any(|(a, b)| key(a, b) == key(edge[0], edge[1])))
                .ok_or_else(|| bad("select a free boundary edge on each Form"))
        };
        let a = containing(self, first_edge)?;
        let mut b = containing(other, second_edge)?;
        if a.len() != b.len() || a.len() > 256 {
            return Err(bad("Weld requires equal openings within256 controls"));
        }
        // Matching outward windings run opposite ways around their openings, so `other`'s opening is
        // reversed. Two openings wound the same way round (an open Form Face under a bottomless Box)
        // pair unreversed instead, and the part of `other` that borders `b` is turned over so the
        // welded cage keeps one winding (#40506).
        let reversed: Vec<_> = b.iter().rev().copied().collect();
        let (crossed, crossed_score) = self.nearest_pairing(&a, other, &reversed)?;
        let (same_way, same_way_score) = self.nearest_pairing(&a, other, &b)?;
        // How near the corners are doesn't settle it alone: two Forms that meet at a sharp angle
        // are nearer unreversed too, but both already face outwards.
        let flip = same_way_score < crossed_score
            && (self.seam_folds_flat(&a, other, &crossed)? || self.is_flat_beside(&a, first_edge)? || other.is_flat_beside(&b, second_edge)?);
        b = if flip { same_way } else { crossed };
        let flipped_faces = if flip { other.faces_joined_to(second_edge)? } else { BTreeSet::new() };
        let mut out = self.clone();
        let mut remap: BTreeMap<_, _> = b.iter().copied().zip(a.iter().copied()).collect();
        for (&source, &target) in &remap {
            *out.points.get_mut(target).ok_or_else(|| bad("missing Weld control"))? = (self.point(target)? + other.point(source)?) * 0.5;
        }
        for (id, &p) in other.points.iter().enumerate() {
            if let std::collections::btree_map::Entry::Vacant(entry) = remap.entry(id) {
                entry.insert(out.points.len());
                out.points.push(p);
            }
        }
        let mut existing: BTreeSet<_> = self.faces.iter().map(|f| f.iter().copied().collect::<BTreeSet<_>>()).collect();
        for (face_id, face) in other.faces.iter().enumerate() {
            let mut face: Vec<_> = face.iter().map(|id| remap.get(id).copied().ok_or_else(|| bad("missing Weld remap"))).collect::<Result<_>>()?;
            if flipped_faces.contains(&face_id) {
                face.reverse();
            }
            if !existing.insert(face.iter().copied().collect()) {
                return Err(bad("Weld would create faces with identical controls"));
            }
            out.faces.push(face);
        }
        let mut edge_weights: BTreeMap<_, f64> = out.edge_creases.iter().map(|c| (key(c.edge[0], c.edge[1]), c.sharpness)).collect();
        for crease in &other.edge_creases {
            let mapped = crease.edge.map(|v| remap.get(&v).copied());
            let [Some(a), Some(b)] = mapped else { return Err(bad("missing Weld crease control")) };
            edge_weights.entry(key(a, b)).and_modify(|w| *w = w.max(crease.sharpness)).or_insert(crease.sharpness);
        }
        out.edge_creases = edge_weights.into_iter().map(|((a, b), sharpness)| super::EdgeCrease { edge: [a, b], sharpness }).collect();
        let mut vertex_weights: BTreeMap<_, f64> = out.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
        for crease in &other.vertex_creases {
            let mapped = *remap.get(&crease.vertex).ok_or_else(|| bad("missing Weld corner control"))?;
            vertex_weights.entry(mapped).and_modify(|w| *w = w.max(crease.sharpness)).or_insert(crease.sharpness);
        }
        out.vertex_creases = vertex_weights.into_iter().map(|(vertex, sharpness)| super::VertexCrease { vertex, sharpness }).collect();
        out.edit_budget()?;
        out.finish_edit()
    }
    pub fn disjoint_union(&self, other: &Self) -> Result<Self> {
        self.validate()?;
        other.validate()?;
        let mut out = self.clone();
        let offset = out.points.len();
        out.points.extend_from_slice(&other.points);
        out.faces.extend(other.faces.iter().map(|f| f.iter().map(|v| v + offset).collect()));
        out.edge_creases.extend(other.edge_creases.iter().map(|c| super::EdgeCrease { edge: c.edge.map(|v| v + offset), sharpness: c.sharpness }));
        out.vertex_creases.extend(other.vertex_creases.iter().map(|c| super::VertexCrease { vertex: c.vertex + offset, sharpness: c.sharpness }));
        out.edit_budget()?;
        out.finish_edit()
    }
    pub fn fill_boundaries(&self, selected: &[[usize; 2]], mode: FillMode) -> Result<Self> {
        let loops = self.boundary_loops()?;
        let requested: BTreeSet<_> = selected.iter().map(|e| key(e[0], e[1])).collect();
        let available: BTreeSet<_> = loops
            .iter()
            .flat_map(|ring| ring.iter().copied().zip(ring.iter().copied().cycle().skip(1)).take(ring.len()).map(|(a, b)| key(a, b)))
            .collect();
        if requested.is_empty() || !requested.is_subset(&available) {
            return Err(bad("select free boundary edges to fill"));
        }
        let mut out = self.clone();
        for ring in loops {
            if !ring.iter().copied().zip(ring.iter().copied().cycle().skip(1)).take(ring.len()).any(|(a, b)| requested.contains(&key(a, b))) {
                continue;
            }
            if ring.len() < 4 || ring.len() % 2 != 0 || ring.len() > 256 {
                return Err(bad("quad filling requires an even boundary within4..256 vertices"));
            }
            let mut fill = ring;
            fill.reverse();
            if fill.len() == 4 && mode != FillMode::Star {
                out.faces.push(fill);
                continue;
            }
            if mode == FillMode::Single {
                return Err(bad("single-face filling requires four boundary edges"));
            }
            if mode == FillMode::Minimal {
                for i in (1..fill.len() - 2).step_by(2) {
                    out.faces.push(vec![fill[0], fill[i], fill[i + 1], fill[i + 2]]);
                }
            } else {
                let center = fill.iter().map(|&v| self.point(v)).collect::<Result<Vec<_>>>()?.into_iter().fold(Vec3::ZERO, |sum, p| sum + p)
                    / fill.len() as f64;
                let id = out.points.len();
                out.points.push(center);
                for i in (0..fill.len()).step_by(2) {
                    out.faces.push(vec![fill[i], fill[i + 1], fill[(i + 2) % fill.len()], id]);
                }
            }
        }
        out.edit_budget()?;
        out.finish_edit()
    }

    pub fn erase_and_fill(&self, selected: &[usize]) -> Result<Self> {
        self.erase_and_fill_with_map(selected).map(|(cage, _)| cage)
    }
    /// [`Cage::erase_and_fill`], with where each kept point went: the erased interior points are dropped.
    pub fn erase_and_fill_with_map(&self, selected: &[usize]) -> Result<(Self, BTreeMap<usize, usize>)> {
        let topology = self.topology()?;
        let removed = self.selected_faces(selected)?;
        if removed.len() == self.faces.len() {
            return Err(bad("erasing every face would leave an empty Form"));
        }
        if topology.edges.iter().any(|edge| matches!(edge.faces.as_slice(), [face] if removed.contains(face))) {
            return Err(bad("the erased region must stay clear of existing openings"));
        }
        let interface: Vec<_> = topology
            .edges
            .iter()
            .filter(|e| e.faces.len() == 2 && e.faces.iter().filter(|f| removed.contains(f)).count() == 1)
            .map(|e| [e.a, e.b])
            .collect();
        if interface.is_empty() {
            return Err(bad("the erased region must border retained faces"));
        }
        let mut out = self.clone();
        out.faces = self.faces.iter().enumerate().filter(|(id, _)| !removed.contains(id)).map(|(_, f)| f.clone()).collect();
        let (out, remap) = out.finish_edit_with_map()?;
        let edges = interface
            .into_iter()
            .map(|e| {
                Ok([
                    *remap.get(&e[0]).ok_or_else(|| bad("missing retained boundary"))?,
                    *remap.get(&e[1]).ok_or_else(|| bad("missing retained boundary"))?,
                ])
            })
            .collect::<Result<Vec<_>>>()?;
        // A minimal fill only adds faces, so the kept points keep their numbers.
        Ok((out.fill_boundaries(&edges, FillMode::Minimal)?, remap))
    }

    pub fn insert_edge_ring(&self, seed: [usize; 2], fraction: f64) -> Result<(Self, Vec<[usize; 2]>)> {
        let topology = self.topology()?;
        if !fraction.is_finite() || !(1e-6..=1.0 - 1e-6).contains(&fraction) || self.faces.iter().any(|f| f.len() != 4) {
            return Err(bad("edge-ring insertion requires quads and an interior fraction"));
        }
        let start = key(seed[0], seed[1]);
        if !topology.lookup.contains_key(&start) {
            return Err(bad("select an existing control edge"));
        }
        let mut directions = BTreeMap::from([(start, [start.0, start.1])]);
        let mut pending = vec![start];
        let mut crossed = BTreeSet::new();
        while let Some(current) = pending.pop() {
            let direction = *directions.get(&current).ok_or_else(|| bad("missing ring direction"))?;
            let index = *topology.lookup.get(&current).ok_or_else(|| bad("missing ring edge"))?;
            for &id in &topology.edges.get(index).ok_or_else(|| bad("missing edge topology"))?.faces {
                crossed.insert(id);
                let face = self.faces.get(id).ok_or_else(|| bad("missing ring face"))?;
                let k = (0..4).find(|&k| key(face[k], face[(k + 1) % 4]) == current).ok_or_else(|| bad("edge is outside its ring face"))?;
                let next = if direction == [face[k], face[(k + 1) % 4]] {
                    [face[(k + 3) % 4], face[(k + 2) % 4]]
                } else {
                    [face[(k + 2) % 4], face[(k + 3) % 4]]
                };
                let next_key = key(next[0], next[1]);
                if let Some(previous) = directions.get(&next_key) {
                    if *previous != next {
                        return Err(bad("the ring reverses its parameter direction"));
                    }
                } else {
                    directions.insert(next_key, next);
                    pending.push(next_key);
                }
            }
        }
        if self.points.len() + directions.len() > super::MAX_POINTS || self.faces.len() + crossed.len() > super::MAX_FACES {
            return Err(bad("edge-ring insertion exceeds the editing budget"));
        }
        let mut out = self.clone();
        let mut inserted = BTreeMap::new();
        let corners: BTreeMap<_, _> = self.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
        for (&edge, &[a, b]) in &directions {
            let id = out.points.len();
            inserted.insert(edge, id);
            out.points.push(self.point(a)?.lerp(self.point(b)?, fraction));
            let sharpness = corners.get(&a).copied().unwrap_or(0.0) * (1.0 - fraction) + corners.get(&b).copied().unwrap_or(0.0) * fraction;
            if sharpness > 0.0 {
                out.vertex_creases.push(super::VertexCrease { vertex: id, sharpness });
            }
        }
        out.faces.clear();
        let mut seams = Vec::new();
        for face in &self.faces {
            let cuts: Vec<_> = (0..4).filter(|&k| inserted.contains_key(&key(face[k], face[(k + 1) % 4]))).collect();
            if cuts.is_empty() {
                out.faces.push(face.clone());
                continue;
            }
            let k = *cuts.first().ok_or_else(|| bad("missing ring crossing"))?;
            if cuts.len() != 2 || !cuts.contains(&((k + 2) % 4)) {
                return Err(bad("the ring crosses one face more than once"));
            }
            let p = *inserted.get(&key(face[k], face[(k + 1) % 4])).ok_or_else(|| bad("missing inserted endpoint"))?;
            let q = *inserted.get(&key(face[(k + 2) % 4], face[(k + 3) % 4])).ok_or_else(|| bad("missing opposite endpoint"))?;
            out.faces.push(vec![face[k], p, q, face[(k + 3) % 4]]);
            out.faces.push(vec![p, face[(k + 1) % 4], face[(k + 2) % 4], q]);
            seams.push([p.min(q), p.max(q)]);
        }
        out.edge_creases.clear();
        for crease in &self.edge_creases {
            if let Some(&id) = inserted.get(&key(crease.edge[0], crease.edge[1])) {
                out.edge_creases.extend(crease.edge.map(|v| super::EdgeCrease { edge: [v, id], sharpness: crease.sharpness }));
            } else {
                out.edge_creases.push(crease.clone());
            }
        }
        out.edit_budget()?;
        let (out, remap) = out.finish_edit_with_map()?;
        let seams = seams
            .into_iter()
            .map(|e| {
                Ok([*remap.get(&e[0]).ok_or_else(|| bad("inserted seam was lost"))?, *remap.get(&e[1]).ok_or_else(|| bad("inserted seam was lost"))?])
            })
            .collect::<Result<Vec<_>>>()?;
        Ok((out, seams))
    }

    /// [`Cage::insert_edge_ring`] on a mirrored cage: the ring's mirror image is cut as well, unless the
    /// ring is its own image. `fraction` starts at the seed's lower vertex ID, as it does there.
    pub fn insert_mirrored_edge_ring(&self, seed: [usize; 2], fraction: f64, symmetry: &Symmetry) -> Result<(Self, Vec<[usize; 2]>)> {
        let (first, seams) = self.insert_edge_ring(seed, fraction)?;
        if symmetry.rederive(&first).is_ok() {
            return Ok((first, seams));
        }
        // The ring only appends points, so the partners recorded for this cage still hold in `first`.
        let image = |v: usize| symmetry.partners.get(v).copied().ok_or_else(|| bad("invalid mirror partner"));
        let (low, high) = key(seed[0], seed[1]);
        let (a, b) = (image(low)?, image(high)?);
        let edges = first.topology()?.lookup;
        let ([a, b], fraction) = if edges.contains_key(&key(a, b)) {
            ([a, b], fraction)
        } else {
            // The ring crosses the plane and comes back against its own direction. It has cut this
            // edge at `fraction` from `b`; the image belongs at `fraction` from `a`, in the longer part.
            let cut = (self.points.len()..first.points.len())
                .find(|&cut| edges.contains_key(&(a, cut)) && edges.contains_key(&(b, cut)))
                .ok_or_else(|| bad("missing inserted endpoint"))?;
            if fraction < 0.5 { ([a, cut], fraction / (1.0 - fraction)) } else { ([b, cut], (1.0 - fraction) / fraction) }
        };
        let (mut out, mut seams) = first.insert_edge_ring([a, b], if a < b { fraction } else { 1.0 - fraction })?;
        let partners = symmetry.rederive(&out)?.partners;
        let image = |v: usize| partners.get(v).copied().ok_or_else(|| bad("invalid mirror partner"));
        // The second ring may have split seams of the first, so the first ring's are read as images.
        let mirrored = seams.iter().map(|&[p, q]| Ok(<[usize; 2]>::from(key(image(p)?, image(q)?)))).collect::<Result<Vec<_>>>()?;
        seams.extend(mirrored);
        seams.sort_unstable();
        seams.dedup();
        // A point's sharpness must equal its image's exactly, not up to the rounding of the two cuts.
        let sharpness: BTreeMap<_, _> = out.vertex_creases.iter().map(|c| (c.vertex, c.sharpness)).collect();
        for crease in &mut out.vertex_creases {
            if let Some(&given) = sharpness.get(&image(crease.vertex)?.min(crease.vertex)) {
                crease.sharpness = given;
            }
        }
        Ok((out, seams))
    }

    /// Join two openings with rows of quads. `vertices` names a point on each. The openings may have
    /// different numbers of points, as long as both counts are even or both are odd: every face
    /// then has four sides (see [`bridge_cells`]). The points of both openings keep their places and
    /// numbers; the rings of [`BridgeOptions::segments`] are new points after them.
    pub fn bridge_with(&self, vertices: [usize; 2], options: BridgeOptions) -> Result<Self> {
        let (a, mut b) = self.bridge_loops(vertices, options)?;
        self.bridge_paired(&a, &mut b, options.offset)?;
        let (strands, faces) = bridge_rows(&a, &b, options.segments, self.points.len())?;
        self.with_bridge(self.bridge_rings(&strands, options)?, faces)
    }
    /// The two boundaries a bridge joins, the second one against its winding. Refuses what
    /// `options` cannot be.
    pub(super) fn bridge_loops(&self, vertices: [usize; 2], options: BridgeOptions) -> Result<(Vec<usize>, Vec<usize>)> {
        let loops = self.boundary_loops()?;
        let first = loops.iter().position(|l| l.contains(&vertices[0])).ok_or_else(|| bad("pick the first boundary"))?;
        let second = loops.iter().position(|l| l.contains(&vertices[1])).ok_or_else(|| bad("pick the second boundary"))?;
        let a = loops.get(first).ok_or_else(|| bad("missing first boundary"))?.clone();
        let mut b = loops.get(second).ok_or_else(|| bad("missing second boundary"))?.clone();
        if first == second || a.len() > 256 || b.len() > 256 {
            return Err(bad("bridge requires separate compatible boundaries within256 controls"));
        }
        if (a.len() + b.len()) % 2 != 0 {
            return Err(bad(&format!(
                "these openings have {} and {} points; Bridge needs both counts even or both odd, so that every new face has four sides. Add a point to one of them or delete one first",
                a.len(),
                b.len()
            )));
        }
        if !(1..=MAX_BRIDGE_SEGMENTS).contains(&options.segments) {
            return Err(bad(&format!("Bridge takes 1 to {MAX_BRIDGE_SEGMENTS} segments, not {}", options.segments)));
        }
        if !(0.0..=1.0).contains(&options.blend) {
            return Err(bad(&format!("Bridge takes a blend from 0 to 1, not {}", options.blend)));
        }
        b.reverse();
        Ok((a, b))
    }
    /// Turns `b` to its nearest pairing with `a`, of equally near ones the least turn, and on by
    /// `offset` points.
    pub(super) fn bridge_paired(&self, a: &[usize], b: &mut [usize], offset: i64) -> Result<()> {
        let mut best = None;
        for shift in 0..b.len() {
            let mut score = 0.0;
            for (i, &v) in a.iter().enumerate() {
                score += self.point(v)?.dist(self.point(b[(i * b.len() / a.len() + shift) % b.len()])?);
            }
            if best.is_none_or(|(_, old)| score < old) {
                best = Some((shift, score));
            }
        }
        let nearest = best.ok_or_else(|| bad("empty bridge boundary"))?.0;
        // The nearest pairing, turned by the offset: a whole turn is no turn.
        let turned = (nearest + bridge_turn(b.len(), offset)?) % b.len();
        b.rotate_left(turned);
        Ok(())
    }
    /// Where the points of a bridge's rings lie, ring by ring and in each ring strand by strand
    /// (the kernel's `form_cage::bridge`). One row of faces has no strands and no rings.
    pub(super) fn bridge_rings(&self, strands: &[[usize; 2]], options: BridgeOptions) -> Result<Vec<Vec3>> {
        if strands.is_empty() {
            return Ok(Vec::new());
        }
        solidcraft_kernel::form_services::form_cage::bridge_rings(&self.points, &self.faces, strands, options.segments, options.blend)
            .map_err(|error| bad(&error.to_string()))
    }
    /// This cage with more points after its own, and more faces.
    pub(super) fn with_bridge(&self, points: Vec<Vec3>, faces: Vec<Vec<usize>>) -> Result<Self> {
        let mut out = self.clone();
        out.points.extend(points);
        out.faces.extend(faces);
        out.edit_budget()?;
        out.finish_edit()
    }

    /// Add one face on `points`: 3 or 4 existing points, in order around the face. Its winding follows
    /// the faces it shares an edge with, whichever way round the points were picked, and every point
    /// keeps its number. Refused, in words, where the points lie on one line, the face would lie on
    /// or fold back over another one, give an edge a third face, touch the Form only at points, or
    /// run against one of its neighbours (points not picked in order around it, or neighbours that
    /// face opposite ways).
    pub fn add_face(&self, points: &[usize]) -> Result<Self> {
        if !(3..=4).contains(&points.len()) {
            return Err(bad(&format!("a new face takes 3 or 4 points, not {}", points.len())));
        }
        let corners: BTreeSet<_> = points.iter().copied().collect();
        if corners.len() != points.len() || points.iter().any(|&v| v >= self.points.len()) {
            return Err(bad("pick distinct existing points of the cage"));
        }
        let topology = self.topology()?;
        if let Some((id, face)) = self.faces.iter().enumerate().find(|(_, face)| corners.iter().all(|v| face.contains(v))) {
            let names = super::edit::named(points);
            return Err(bad(&if face.len() == points.len() {
                format!("{names} are already the corners of face {id}")
            } else {
                format!("{names} are corners of face {id}, so the new face would lie on it")
            }));
        }
        let at: Vec<Vec3> = points.iter().map(|&v| self.point(v)).collect::<Result<_>>()?;
        if solidcraft_kernel::form_services::form_cage::on_one_line(&at).map_err(|error| bad(&error.to_string()))? {
            return Err(bad(&format!("{} lie on one line, so the new face would have no area", super::edit::named(points))));
        }
        let sides: Vec<(usize, usize)> = points.iter().copied().zip(points.iter().copied().cycle().skip(1)).take(points.len()).collect();
        // Whether the points run the same way as the first neighbour along their shared edge, and that edge.
        let mut first: Option<(bool, (usize, usize))> = None;
        let mut neighbours = BTreeSet::new();
        for &(a, b) in &sides {
            let Some(edge) = topology.lookup.get(&key(a, b)).and_then(|&id| topology.edges.get(id)) else { continue };
            let [neighbour] = edge.faces.as_slice() else {
                return Err(bad(&format!("edge {a}-{b} already has a face on both sides; a third face there would make the Form non-manifold")));
            };
            if !neighbours.insert(*neighbour) {
                return Err(bad(&format!("the new face would fold back over face {neighbour}: it shares two of its edges")));
            }
            let face = self.faces.get(*neighbour).ok_or_else(|| bad("invalid neighbouring face"))?;
            let along = face.iter().copied().zip(face.iter().copied().cycle().skip(1)).take(face.len()).any(|side| side == (a, b));
            match first {
                None => first = Some((along, (a, b))),
                Some((given, (c, d))) if given != along => {
                    return Err(bad(&format!(
                        "the new face cannot run along both edges {c}-{d} and {a}-{b}: either its points are not picked in order around it, or the faces beside those edges face opposite ways"
                    )));
                }
                Some(_) => {}
            }
        }
        let Some((along, _)) = first else {
            return Err(bad(
                "the new face shares no edge with the Form, so it would touch it only at points; pick neighbouring points along an open edge",
            ));
        };
        // Every point already has faces, so each corner must share a side with them, or it would get a second fan.
        let shared = |(a, b): (usize, usize)| topology.lookup.contains_key(&key(a, b));
        for (&before, &after) in sides.iter().cycle().skip(sides.len() - 1).zip(&sides) {
            let v = after.0;
            if !shared(before) && !shared(after) {
                return Err(bad(&format!(
                    "the new face would touch the Form at point {v} without sharing an edge there, which would leave that point non-manifold"
                )));
            }
        }
        let mut face = points.to_vec();
        if along {
            // A shared edge runs the other way in each of its two faces.
            face.reverse();
        }
        let mut out = self.clone();
        out.faces.push(face);
        out.edit_budget()?;
        out.validate()?;
        Ok(out)
    }

    /// [`Cage::add_face`] on a symmetric cage: the face's mirror image, or its copies around the axis,
    /// are added too, unless the face is its own image. A copy that cannot be added refuses the whole edit.
    pub fn add_mirrored_face(&self, points: &[usize], symmetry: &Symmetry) -> Result<Self> {
        let mut out = self.add_face(points)?;
        let what = if symmetry.circular.is_some() { "a copy of the new face around the axis" } else { "the mirror image of the new face" };
        let mut added = BTreeSet::from([points.iter().copied().collect::<BTreeSet<_>>()]);
        let mut image = points.to_vec();
        for _ in 1..symmetry.order() {
            image = image.iter().map(|&v| symmetry.image(v)).collect::<Result<_>>()?;
            if added.insert(image.iter().copied().collect()) {
                out = out.add_face(&image).map_err(|e| bad(&format!("{what}: {}", e.0)))?;
            }
        }
        symmetry.validate_reflection(&out)?;
        Ok(out)
    }

    fn edit_budget(&self) -> Result<()> {
        if self.faces.len() > super::MAX_FACES || self.points.len() > super::MAX_POINTS {
            return Err(bad("edited cage exceeds the editing budget"));
        }
        Ok(())
    }
}
