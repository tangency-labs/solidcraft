//! Transactional topology edits. Invalid, nonmanifold results never replace the source cage.
use super::hierarchy::{Merge, MergeRefusal};
use super::{Cage, Result, bad, key};
use cad_values::Vec3;
#[cfg(test)]
use solidcraft_geom::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// "points 0, 4 and 7", for a message; a long list is cut after eight.
pub(super) fn named(points: &[usize]) -> String {
    let mut names: Vec<_> = points.iter().take(8).map(ToString::to_string).collect();
    if points.len() > 8 {
        names.push(format!("{} more", points.len() - 8));
    }
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("points {} and {last}", rest.join(", ")),
        _ => format!("point {}", names.concat()),
    }
}

impl Cage {
    fn copy_creases(&mut self, source: &Self, duplicates: &BTreeMap<usize, usize>) {
        self.edge_creases.extend(source.edge_creases.iter().filter_map(|crease| {
            let [a, b] = crease.edge;
            Some(super::EdgeCrease { edge: [*duplicates.get(&a)?, *duplicates.get(&b)?], sharpness: crease.sharpness })
        }));
        self.vertex_creases.extend(
            source
                .vertex_creases
                .iter()
                .filter_map(|crease| Some(super::VertexCrease { vertex: *duplicates.get(&crease.vertex)?, sharpness: crease.sharpness })),
        );
    }
    pub(super) fn selected_faces(&self, selected: &[usize]) -> Result<BTreeSet<usize>> {
        let set: BTreeSet<_> = selected.iter().copied().collect();
        if set.is_empty() || set.len() != selected.len() || set.iter().any(|&i| i >= self.faces.len()) {
            return Err(bad("select distinct existing faces"));
        }
        Ok(set)
    }
    pub(super) fn finish_edit(self) -> Result<Self> {
        self.finish_edit_with_map().map(|(cage, _)| cage)
    }
    pub(super) fn finish_edit_with_map(mut self) -> Result<(Self, BTreeMap<usize, usize>)> {
        let used: BTreeSet<_> = self.faces.iter().flatten().copied().collect();
        let mut remap = BTreeMap::new();
        let mut points = Vec::with_capacity(used.len());
        for old in used {
            remap.insert(old, points.len());
            points.push(self.point(old)?);
        }
        for face in &mut self.faces {
            for id in face {
                *id = *remap.get(id).ok_or_else(|| bad("missing edited vertex"))?;
            }
        }
        let edges: BTreeSet<_> =
            self.faces.iter().flat_map(|f| f.iter().copied().zip(f.iter().copied().cycle().skip(1)).take(f.len()).map(|(a, b)| key(a, b))).collect();
        self.edge_creases.retain(|c| {
            remap.contains_key(&c.edge[0]) && remap.contains_key(&c.edge[1]) && edges.contains(&key(remap[&c.edge[0]], remap[&c.edge[1]]))
        });
        for c in &mut self.edge_creases {
            c.edge = c.edge.map(|v| remap[&v]);
        }
        self.vertex_creases.retain(|c| remap.contains_key(&c.vertex));
        for c in &mut self.vertex_creases {
            c.vertex = remap[&c.vertex];
        }
        self.points = points;
        self.validate()?;
        Ok((self, remap))
    }
    pub fn delete_faces(&self, selected: &[usize]) -> Result<Self> {
        self.delete_faces_with_map(selected).map(|(cage, _)| cage)
    }
    /// [`Cage::delete_faces`], with where each kept point went: points used by no face are dropped.
    pub fn delete_faces_with_map(&self, selected: &[usize]) -> Result<(Self, BTreeMap<usize, usize>)> {
        let selected = self.selected_faces(selected)?;
        let mut out = self.clone();
        out.faces = self.faces.iter().enumerate().filter(|(i, _)| !selected.contains(i)).map(|(_, f)| f.clone()).collect();
        out.finish_edit_with_map()
    }
    /// Extrude a connected or disconnected face region, retaining its internal connectivity.
    pub fn extrude_faces(&self, selected: &[usize], delta: Vec3) -> Result<Self> {
        self.extrude_faces_with_map(selected, delta).map(|(cage, _)| cage)
    }
    /// [`Cage::extrude_faces`], with where each kept point went: points inside the extruded region
    /// are dropped.
    pub fn extrude_faces_with_map(&self, selected: &[usize], delta: Vec3) -> Result<(Self, BTreeMap<usize, usize>)> {
        self.validate()?;
        let selected = self.selected_faces(selected)?;
        if !solidcraft_kernel::form_services::form_subdivision::extrusion_delta(delta) {
            return Err(bad("extrusion needs a finite nonzero displacement"));
        }
        let mut out = self.clone();
        let mut duplicates = BTreeMap::new();
        let mut boundary = BTreeMap::new();
        for &fi in &selected {
            let face = &self.faces[fi];
            for &v in face {
                if let std::collections::btree_map::Entry::Vacant(entry) = duplicates.entry(v) {
                    entry.insert(out.points.len());
                    out.points.push(solidcraft_kernel::form_services::form_cage::displaced(self.point(v)?, delta).map_err(|e| bad(&e.to_string()))?);
                }
            }
            for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)).take(face.len()) {
                boundary.entry(key(a, b)).and_modify(|v: &mut Option<(usize, usize)>| *v = None).or_insert(Some((a, b)));
            }
        }
        for &fi in &selected {
            out.faces[fi] = self.faces[fi].iter().map(|v| duplicates[v]).collect();
        }
        for (a, b) in boundary.values().flatten().copied() {
            out.faces.push(vec![a, b, duplicates[&b], duplicates[&a]]);
        }
        out.copy_creases(self, &duplicates);
        out.finish_edit_with_map()
    }
    pub fn extrude_edges(&self, selected: &[[usize; 2]], delta: Vec3) -> Result<Self> {
        let topology = self.topology()?;
        if selected.is_empty() || selected.len() > self.points.len() || !solidcraft_kernel::form_services::form_subdivision::extrusion_delta(delta) {
            return Err(bad("select boundary edges and a nonzero extrusion"));
        }
        let mut out = self.clone();
        let mut duplicates = BTreeMap::new();
        let mut seen = BTreeSet::new();
        for &[a, b] in selected {
            let ei = *topology.lookup.get(&key(a, b)).ok_or_else(|| bad("invalid edge"))?;
            if !seen.insert(ei) {
                return Err(bad("duplicate edge"));
            }
            let edge = &topology.edges[ei];
            if edge.faces.len() != 1 {
                return Err(bad("edge extrusion requires a boundary"));
            }
            for v in [a, b] {
                if let std::collections::btree_map::Entry::Vacant(entry) = duplicates.entry(v) {
                    entry.insert(out.points.len());
                    out.points.push(solidcraft_kernel::form_services::form_cage::displaced(self.point(v)?, delta).map_err(|e| bad(&e.to_string()))?);
                }
            }
            let face = &self.faces[edge.faces[0]];
            let (a, b) = face
                .iter()
                .copied()
                .zip(face.iter().copied().cycle().skip(1))
                .take(face.len())
                .find(|&(x, y)| key(x, y) == key(a, b))
                .ok_or_else(|| bad("invalid boundary"))?;
            out.faces.push(vec![b, a, duplicates[&a], duplicates[&b]]);
        }
        out.copy_creases(self, &duplicates);
        out.finish_edit()
    }
    /// Boundary loops follow the source face winding. The first vertex is not repeated.
    pub fn boundary_loops(&self) -> Result<Vec<Vec<usize>>> {
        self.boundary_loops_where(|_| true)
    }
    pub(super) fn boundary_loops_where(&self, active: impl Fn(usize) -> bool) -> Result<Vec<Vec<usize>>> {
        let t = self.topology()?;
        let mut next = BTreeMap::new();
        for e in &t.edges {
            let mut adjacent = e.faces.iter().copied().filter(|&face| active(face));
            let Some(face) = adjacent.next().filter(|_| adjacent.next().is_none()) else { continue };
            let face = self.faces.get(face).ok_or_else(|| bad("invalid boundary face"))?;
            let (a, b) = face
                .iter()
                .copied()
                .zip(face.iter().copied().cycle().skip(1))
                .take(face.len())
                .find(|&(a, b)| key(a, b) == key(e.a, e.b))
                .ok_or_else(|| bad("invalid boundary"))?;
            if next.insert(a, b).is_some() {
                return Err(bad("branching boundary"));
            }
        }
        let mut loops = Vec::new();
        while let Some((&start, _)) = next.first_key_value() {
            let mut path = vec![start];
            let mut at = start;
            loop {
                let to = next.remove(&at).ok_or_else(|| bad("open boundary chain"))?;
                if to == start {
                    break;
                }
                if path.len() > self.points.len() {
                    return Err(bad("cyclic boundary chain"));
                }
                path.push(to);
                at = to;
            }
            loops.push(path);
        }
        Ok(loops)
    }
    pub fn fill_hole(&self, vertex: usize) -> Result<Self> {
        let ring = self.boundary_loops()?.into_iter().find(|l| l.contains(&vertex)).ok_or_else(|| bad("pick a hole boundary"))?;
        let a = *ring.first().ok_or_else(|| bad("empty boundary"))?;
        let b = *ring.get(1).ok_or_else(|| bad("incomplete boundary"))?;
        self.fill_boundaries(&[[a, b]], super::topology_tools::FillMode::Automatic)
    }
    /// [`Cage::bridge_with`] with one row of faces and the nearest pairing.
    pub fn bridge(&self, vertices: [usize; 2]) -> Result<Self> {
        self.bridge_with(vertices, super::topology_tools::BridgeOptions::default())
    }
    pub fn dissolve_edge(&self, edge: [usize; 2]) -> Result<Self> {
        let t = self.topology()?;
        let e = &t.edges[*t.lookup.get(&key(edge[0], edge[1])).ok_or_else(|| bad("invalid edge"))?];
        if e.faces.len() != 2 {
            return Err(bad("dissolve requires an interior edge"));
        }
        let mut next = BTreeMap::new();
        for &fi in &e.faces {
            let f = &self.faces[fi];
            for (&a, &b) in f.iter().zip(f.iter().cycle().skip(1)).take(f.len()) {
                if key(a, b) != key(e.a, e.b) && next.insert(a, b).is_some() {
                    return Err(bad("faces share more than the dissolved edge"));
                }
            }
        }
        let start = *next.first_key_value().ok_or_else(|| bad("empty dissolved boundary"))?.0;
        let mut ring = vec![start];
        let mut at = start;
        loop {
            let to = next.remove(&at).ok_or_else(|| bad("invalid dissolved boundary"))?;
            if to == start {
                break;
            }
            ring.push(to);
            at = to;
            if ring.len() > 32 {
                return Err(bad("dissolved face exceeds 32 vertices"));
            }
        }
        if !next.is_empty() {
            return Err(bad("dissolved boundary has multiple loops"));
        }
        let mut out = self.clone();
        out.faces = self.faces.iter().enumerate().filter(|(i, _)| !e.faces.contains(i)).map(|(_, f)| f.clone()).collect();
        out.faces.push(ring);
        out.finish_edit()
    }
    /// `edges`, and the edges whose two ends are both in `points`: the edges that Delete Points takes out.
    /// On a refined Form's logical cage these are its visible edges.
    pub fn with_edges_between(&self, edges: &[[usize; 2]], points: &[usize]) -> Vec<[usize; 2]> {
        let points: BTreeSet<_> = points.iter().collect();
        let picked: BTreeSet<_> = edges.iter().map(|&[a, b]| key(a, b)).collect();
        let mut seen = picked;
        let sides = self.faces.iter().flat_map(|f| f.iter().zip(f.iter().cycle().skip(1)).map(|(&a, &b)| key(a, b)));
        let between = sides.filter(|&(a, b)| points.contains(&a) && points.contains(&b) && seen.insert((a, b))).map(|(a, b)| [a, b]);
        edges.iter().copied().chain(between).collect()
    }
    /// Delete edges, merging the faces on both sides. A point left with two edges goes, and its two edges
    /// become one with the larger crease of the two. Each of `points` must be left with no edge or two, and
    /// goes. Every face this changes must end with four sides; the other points keep their places.
    pub fn delete_edges(&self, edges: &[[usize; 2]], points: &[usize]) -> Result<Self> {
        self.delete_edges_with_map(edges, points).map(|(cage, _)| cage)
    }
    /// [`Cage::delete_edges`], with where each kept point went: the points it deletes are dropped.
    pub fn delete_edges_with_map(&self, edges: &[[usize; 2]], points: &[usize]) -> Result<(Self, BTreeMap<usize, usize>)> {
        if edges.is_empty() && points.is_empty() {
            return Err(bad("select edges or points to delete"));
        }
        let t = self.topology()?;
        let selected: BTreeSet<_> = points.iter().copied().collect();
        let deleted: BTreeSet<_> = edges.iter().map(|&[a, b]| key(a, b)).collect();
        if selected.len() != points.len()
            || selected.last().is_some_and(|&v| v >= self.points.len())
            || !deleted.iter().all(|e| t.lookup.contains_key(e))
        {
            return Err(bad("select distinct existing cage edges and points"));
        }
        let mut kept = BTreeMap::<usize, usize>::new();
        for v in t.edges.iter().filter(|e| !deleted.contains(&(e.a, e.b))).flat_map(|e| [e.a, e.b]) {
            *kept.entry(v).or_default() += 1;
        }
        self.without_edges(edges, &deleted, &selected, &kept).map_err(|error| {
            // Points on every corner of a face take all its edges, also those between two neighbouring loops.
            let enclosed = self.faces.iter().find(|f| {
                f.iter().all(|v| selected.contains(v))
                    && f.iter().any(|v| kept.contains_key(v))
                    && f.iter().zip(f.iter().cycle().skip(1)).all(|(&a, &b)| deleted.contains(&key(a, b)))
            });
            enclosed.map_or(error, |f| {
                super::SubdivisionError(format!(
                    "{} are the corners of one face, so all its edges would go while others at these points stay; pick those other edges too, or one loop at a time",
                    named(f)
                ))
            })
        })
    }
    /// The checks and the result of `delete_edges`, with the edges each point keeps counted in `kept`.
    fn without_edges(
        &self,
        edges: &[[usize; 2]],
        deleted: &BTreeSet<(usize, usize)>,
        selected: &BTreeSet<usize>,
        kept: &BTreeMap<usize, usize>,
    ) -> Result<(Self, BTreeMap<usize, usize>)> {
        let merge = Merge::across(&self.faces, edges).map_err(|refusal| match refusal {
            MergeRefusal::NotInterior([a, b]) => super::SubdivisionError(format!(
                "edge {a}-{b} is on the Form's open boundary and has no second face to merge with; delete its face with Delete Faces"
            )),
            _ => bad("select distinct existing cage edges and points"),
        })?;
        let owner: BTreeMap<usize, usize> =
            merge.groups.iter().flat_map(|group| group.iter().map(|&f| (f, group.first().copied().unwrap_or(f)))).collect();
        if let Some((a, b)) = merge.left_inside(deleted) {
            return Err(super::SubdivisionError(format!("edge {a}-{b} would be left inside the merged face; delete it as well, or fewer edges")));
        }
        let mut merged = BTreeMap::new();
        for group in &merge.groups {
            let ring = merge.boundary(group, 1..=usize::MAX).map_err(|refusal| match refusal {
                MergeRefusal::Branching(v) => super::SubdivisionError(format!(
                    "the faces joined across these edges would meet at point {v} without a shared edge; delete fewer edges"
                )),
                MergeRefusal::Hole => bad("the faces joined across these edges would surround another face or an opening; delete fewer edges"),
                MergeRefusal::Corners => bad("deleting every edge of a closed piece would leave its merged face without a boundary"),
                _ => bad("invalid merged boundary"),
            })?;
            merged.insert(group.first().copied().unwrap_or_default(), ring);
        }
        if let Some((v, k)) = selected.iter().find_map(|v| kept.get(v).filter(|&&k| k != 2).map(|k| (v, k))) {
            return Err(super::SubdivisionError(format!("point {v} would keep {k} of its edges; a point can go only when two or none stay")));
        }
        let mut removed = selected.clone();
        removed.extend(deleted.iter().flat_map(|&(a, b)| [a, b]).filter(|v| kept.get(v) == Some(&2)));
        // A joined edge takes the larger sharpness of its parts; a part without a crease counts 0.
        let sharp: BTreeMap<_, _> = self.edge_creases.iter().map(|c| (key(c.edge[0], c.edge[1]), c.sharpness)).collect();
        let mut creases = BTreeMap::new();
        // The lowest part of each edge of the result. Its faces on both sides must find the same one:
        // otherwise two chains of edges would become one, and close a ring or an opening.
        let mut parts = BTreeMap::new();
        let mut doubled = None;
        let mut faces = Vec::with_capacity(self.faces.len());
        for (fi, f) in self.faces.iter().enumerate() {
            let polygon = match (owner.get(&fi), merged.get(&fi)) {
                (Some(_), Some(ring)) => ring,
                (Some(_), None) => continue,
                (None, _) => f,
            };
            let face: Vec<_> = polygon.iter().copied().filter(|v| !removed.contains(v)).collect();
            if (owner.contains_key(&fi) || face.len() != polygon.len()) && face.len() != 4 {
                return Err(super::SubdivisionError(format!(
                    "this would leave a face with {} sides at {}; every changed face must end with four sides",
                    face.len(),
                    named(if face.is_empty() { polygon } else { &face })
                )));
            }
            let first = polygon.iter().position(|v| !removed.contains(v)).ok_or_else(|| bad("empty merged face"))?;
            let (mut from, mut weight, mut part) = (polygon[first], None::<f64>, None);
            for step in 1..=polygon.len() {
                let [a, b] = [first + step - 1, first + step].map(|i| polygon[i % polygon.len()]);
                if let Some(&s) = sharp.get(&key(a, b)) {
                    weight = Some(weight.map_or(s, |w| w.max(s)));
                }
                let lowest = part.map_or(key(a, b), |p| key(a, b).min(p));
                part = Some(lowest);
                if !removed.contains(&b) {
                    if *parts.entry(key(from, b)).or_insert(lowest) != lowest {
                        doubled = Some(key(from, b));
                    }
                    if let Some(s) = weight.take() {
                        creases.insert(key(from, b), s);
                    }
                    (from, part) = (b, None);
                }
            }
            faces.push(face);
        }
        if let Some((a, b)) = doubled {
            return Err(super::SubdivisionError(format!(
                "points {a} and {b} would be joined by two separate edges; keep at least one more loop between them"
            )));
        }
        let mut out = self.clone();
        out.faces = faces;
        out.edge_creases = creases.into_iter().map(|((a, b), sharpness)| super::EdgeCrease { edge: [a, b], sharpness }).collect();
        out.finish_edit_with_map()
    }
    pub fn weld(&self, selected: &[usize]) -> Result<Self> {
        self.weld_with_map(selected).map(|(cage, _)| cage)
    }
    /// [`Cage::weld`], with where each kept point went. The welded points become the lowest of them; the
    /// others are absent from the map, so a frozen one counts as removed.
    pub fn weld_with_map(&self, selected: &[usize]) -> Result<(Self, BTreeMap<usize, usize>)> {
        self.validate()?;
        let set = self.weld_selection(selected)?;
        let center = self.weld_centre(&set)?;
        self.weld_groups_with_map(&[(set, center)])
    }
    pub(super) fn weld_selection(&self, selected: &[usize]) -> Result<BTreeSet<usize>> {
        let set: BTreeSet<_> = selected.iter().copied().collect();
        if set.len() < 2 || set.len() != selected.len() {
            return Err(bad("weld requires at least two distinct vertices"));
        }
        Ok(set)
    }
    /// Where welded points meet: their centroid.
    pub(super) fn weld_centre(&self, set: &BTreeSet<usize>) -> Result<Vec3> {
        let controls = set.iter().map(|&id| self.point(id)).collect::<Result<Vec<_>>>()?;
        solidcraft_kernel::form_services::form_subdivision::centroid(controls.into_iter()).map_err(|e| bad(&e.to_string()))
    }
    /// Weld each group of points, which share none, into its lowest point, put where the group says.
    pub(super) fn weld_groups_with_map(&self, groups: &[(BTreeSet<usize>, Vec3)]) -> Result<(Self, BTreeMap<usize, usize>)> {
        let mut out = self.clone();
        let mut kept = BTreeMap::new();
        for (set, center) in groups {
            let first = *set.first().ok_or_else(|| bad("empty weld"))?;
            *out.points.get_mut(first).ok_or_else(|| bad("missing weld vertex"))? = *center;
            for &id in set {
                if kept.insert(id, first).is_some() {
                    return Err(bad("weld groups share a vertex"));
                }
            }
        }
        let representative = |id: usize| kept.get(&id).copied().unwrap_or(id);
        for f in &mut out.faces {
            for v in f.iter_mut() {
                *v = representative(*v);
            }
            f.dedup();
            if f.first() == f.last() {
                f.pop();
            }
        }
        out.faces.retain(|f| f.len() >= 3);
        let mut edge_weights = BTreeMap::<_, f64>::new();
        for crease in &self.edge_creases {
            let [a, b] = crease.edge.map(representative);
            if a != b {
                edge_weights.entry(key(a, b)).and_modify(|weight| *weight = weight.max(crease.sharpness)).or_insert(crease.sharpness);
            }
        }
        let mut vertex_weights = BTreeMap::<_, f64>::new();
        for crease in &self.vertex_creases {
            vertex_weights
                .entry(representative(crease.vertex))
                .and_modify(|weight| *weight = weight.max(crease.sharpness))
                .or_insert(crease.sharpness);
        }
        out.edge_creases = edge_weights.into_iter().map(|((a, b), sharpness)| super::EdgeCrease { edge: [a, b], sharpness }).collect();
        out.vertex_creases = vertex_weights.into_iter().map(|(vertex, sharpness)| super::VertexCrease { vertex, sharpness }).collect();
        out.finish_edit_with_map()
    }
    /// Detach a face region into a separate connected component, keeping its shape.
    pub fn unweld(&self, selected: &[usize]) -> Result<Self> {
        self.unweld_with_map(selected).map(|(cage, _)| cage)
    }
    /// [`Cage::unweld`], with where each kept point went: points inside the detached region are
    /// dropped.
    pub fn unweld_with_map(&self, selected: &[usize]) -> Result<(Self, BTreeMap<usize, usize>)> {
        self.validate()?;
        let selected = self.selected_faces(selected)?;
        let mut out = self.clone();
        let mut duplicates = BTreeMap::new();
        for fi in selected {
            let mut face = self.faces[fi].clone();
            for v in &mut face {
                let old = *v;
                *v = match duplicates.entry(old) {
                    std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        let id = out.points.len();
                        out.points.push(self.point(old)?);
                        *entry.insert(id)
                    }
                };
            }
            out.faces[fi] = face;
        }
        out.copy_creases(self, &duplicates);
        out.finish_edit_with_map()
    }
    /// Where Thicken puts the copied skin's controls: each one's limit point `distance` off the
    /// sheet's limit surface, along the surface's normal there, so the wall is as thick as asked
    /// wherever the skins run side by side, also where the sheet is curved. Moving the controls
    /// themselves by `distance` left a curved wall thinner: 9.8 % on a tube of eight sides. On a
    /// sharp crease the limit point goes `distance` off both sides up to a fold of 120°, and
    /// twice `distance` along the bisector beside a sharper one (`offset_aims`). Where no
    /// controls give every aim (a closed box of one face a side in the Form), the controls kept
    /// miss by at most twice the least miss reached, everywhere in the Form: close, not exact.
    fn limit_offset(&self, distance: f64) -> Result<Vec<Vec3>> {
        use solidcraft_kernel::form_services::form_cage;
        let aims = self.limit_aims(distance)?;
        let rows = self.net().limit_rows(&self.topology()?)?;
        form_cage::offset_limit(&self.points, &rows, &aims, distance).map_err(|error| bad(&error.to_string()))
    }
    /// Where each control's limit point is aimed: its step from the sheet's limit point.
    fn limit_aims(&self, distance: f64) -> Result<Vec<Vec3>> {
        use solidcraft_kernel::form_services::form_cage;
        // Each control's normal is sampled on the faces around it two levels finer, within the
        // evaluation budget for every sheet Thicken takes (at most half the editable faces).
        const NORMAL_LEVELS: usize = 2;
        self.refined_budget_at(NORMAL_LEVELS, NORMAL_LEVELS, super::MAX_EVAL_FACES)?;
        let mut fine = self.clone();
        for _ in 0..NORMAL_LEVELS {
            fine = fine.step()?;
        }
        let sharp: Vec<[usize; 2]> = fine.edge_creases.iter().filter(|c| c.sharpness >= 10.0).map(|c| c.edge).collect();
        let aims = form_cage::offset_aims(&fine.limit_vertices()?, &fine.faces, &sharp, self.points.len(), distance)
            .map_err(|error| bad(&error.to_string()))?;
        // Kept within what the cage allows: an aim leaning far off both the aim taken on the cage
        // and the cage normal takes the aim on the cage, and a mitre is shortened on the inside of
        // a fold whose faces are narrow.
        let creased: Vec<[usize; 2]> = self.edge_creases.iter().filter(|c| c.sharpness >= 10.0).map(|c| c.edge).collect();
        form_cage::bound_aims(&self.points, &self.faces, &creased, &aims, distance).map_err(|error| bad(&error.to_string()))
    }
    pub fn thicken(&self, distance: f64, sharp: bool) -> Result<Self> {
        self.validate()?;
        if self.faces.iter().any(|f| f.len() != 4) {
            return Err(bad("thicken requires a quad control cage"));
        }
        if !distance.is_finite() || distance.abs() < 1e-6 || distance.abs() > 10_000.0 {
            return Err(bad("thickness must be finite, nonzero and within 10000 mm"));
        }
        let loops = self.boundary_loops()?;
        if loops.is_empty() {
            return Err(bad("thicken requires an open sheet"));
        }
        let walls: usize = loops.iter().map(Vec::len).sum();
        if self.points.len().saturating_mul(2) > super::MAX_POINTS || self.faces.len().saturating_mul(2) + walls > super::MAX_FACES {
            return Err(bad("thickened cage exceeds the editing budget"));
        }
        let moved = self.limit_offset(distance)?;
        let mut out = self.clone();
        let n = self.points.len();
        out.vertex_creases.extend(self.vertex_creases.iter().map(|c| super::VertexCrease { vertex: c.vertex + n, sharpness: c.sharpness }));
        out.edge_creases.extend(self.edge_creases.iter().map(|c| super::EdgeCrease { edge: c.edge.map(|v| v + n), sharpness: c.sharpness }));
        out.points.extend(moved);
        // For positive thickness the source is the lower side.
        if distance > 0.0 {
            for f in &mut out.faces {
                f.reverse();
            }
        }
        for f in &self.faces {
            let mut f: Vec<_> = f.iter().map(|v| v + n).collect();
            if distance < 0.0 {
                f.reverse();
            }
            out.faces.push(f);
        }
        let mut rims = BTreeSet::new();
        for ring in loops {
            for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)).take(ring.len()) {
                let mut f = vec![a, b, b + n, a + n];
                if distance < 0.0 {
                    f.reverse();
                }
                out.faces.push(f);
                rims.insert(key(a, b));
                rims.insert(key(a + n, b + n));
            }
        }
        let mut meeting: BTreeMap<usize, Vec<f64>> = rims.iter().flat_map(|&(a, b)| [a, b]).filter(|&v| v < n).map(|v| (v, Vec::new())).collect();
        if sharp {
            out.edge_creases.retain(|c| !rims.contains(&key(c.edge[0], c.edge[1])));
            out.edge_creases.extend(rims.into_iter().map(|(a, b)| super::EdgeCrease { edge: [a, b], sharpness: 10.0 }));
        }
        // Where three creases meet at a rim point, it is a corner of both skins, and the wall's
        // edge to its copy is as sharp as the third of them; a sharp point is a corner by itself,
        // so it counts as three. Left smooth, that edge is drawn towards the walls beside it;
        // where the rim bends at the point that is along the edge itself, and the wall folds.
        let edges = out.edge_creases.iter().flat_map(|c| c.edge.map(|v| (v, c.sharpness)));
        for (v, sharpness) in edges.chain(self.vertex_creases.iter().flat_map(|c| [(c.vertex, c.sharpness); 3])) {
            if let Some(creases) = meeting.get_mut(&v) {
                creases.push(sharpness);
            }
        }
        for (v, mut creases) in meeting {
            creases.sort_by(|a, b| b.total_cmp(a));
            if let Some(&sharpness) = creases.get(2) {
                out.edge_creases.push(super::EdgeCrease { edge: [v, v + n], sharpness });
            }
        }
        out.finish_edit()
    }
}

#[cfg(test)]
mod tests {
    use super::super::primitives::Parameters;
    use cad_geom::det::DetMath;
    #[test]
    fn hierarchical_face_extrusion_replays_after_serialization_and_refinement() {
        use super::super::hierarchy::Hierarchy;
        use cad_values::Vec3;

        let plane = Parameters { kind: "face".into(), dimensions: [20.0, 20.0, 1.0], segments: [4, 4, 1], ..Default::default() }.build().unwrap();
        let roots = plane.faces.len();
        let source = Hierarchy::new(plane.clone()).unwrap().subdivide(&[5], [2, 2]).unwrap();
        let old_layout = source.layout().unwrap();
        let old_cage = source.evaluate().unwrap();
        let selected = roots;
        let displacement = Vec3::Z * 3.0;
        let mut hierarchy = source.extrude_faces(&[selected], displacement).unwrap();
        let layout = hierarchy.layout().unwrap();
        let cage = hierarchy.evaluate().unwrap();
        assert_eq!(hierarchy.base, plane);
        assert_eq!(hierarchy.depth, source.depth);
        assert_eq!(cage.faces.len(), old_cage.faces.len() + 4);
        assert_eq!(hierarchy.leaves.len(), source.leaves.len() + 4);
        for (id, owner) in old_layout.owners.iter().enumerate() {
            assert_eq!(&layout.owners[id], owner);
        }
        assert_eq!(layout.faces[15], old_layout.faces[15]);
        let cap = layout.faces[selected][0];
        assert!(cap >= old_cage.points.len());
        assert_eq!(cage.points[cap], old_cage.points[old_layout.faces[selected][0]] + displacement);

        let mut moved = hierarchy.clone();
        let base = old_layout.faces[15][0];
        let delta = Vec3::X * 0.2;
        let influence = hierarchy.basis(base).unwrap();
        moved.add_deltas(&[base], &[delta]).unwrap();
        let changed = moved.evaluate().unwrap();
        for (i, p) in cage.points.iter().enumerate() {
            assert!(changed.points[i].dist(*p + delta * influence.points[i].x) < 1e-10);
        }
        let influence = hierarchy.basis(cap).unwrap();
        hierarchy.add_deltas(&[cap], &[delta]).unwrap();
        let changed = hierarchy.evaluate().unwrap();
        for (i, p) in cage.points.iter().enumerate() {
            assert!(changed.points[i].dist(*p + delta * influence.points[i].x) < 1e-10);
        }

        let other = selected + 3;
        let before_other = hierarchy.layout().unwrap();
        let mut hierarchy = hierarchy.extrude_faces(&[other], displacement).unwrap();
        let latest = hierarchy.layout().unwrap();
        let other_cap = latest.faces[other][0];
        assert_ne!(other_cap, before_other.faces[other][0]);
        let influence = hierarchy.basis(other_cap).unwrap();
        let before = hierarchy.evaluate().unwrap();
        hierarchy.add_deltas(&[other_cap], &[delta]).unwrap();
        let after = hierarchy.evaluate().unwrap();
        for (i, p) in before.points.iter().enumerate() {
            assert!(after.points[i].dist(*p + delta * influence.points[i].x) < 1e-10);
        }

        let wall = source.leaves.len();
        let refined = hierarchy.subdivide(&[wall], [2, 1]).unwrap();
        assert_eq!(refined.depth, source.depth + 1);
        assert!(!refined.leaves[wall].active);
        assert_eq!(refined.evaluate().unwrap(), after.refined(1).unwrap());
        assert!(refined.layout().is_ok());
        let mut marked = hierarchy.with_evaluator(&after.with_creases(&[], &[other_cap], 10.0).unwrap()).unwrap().subdivide(&[wall], [2, 1]).unwrap();
        assert_ne!(marked.evaluate().unwrap(), refined.evaluate().unwrap());
        marked
            .restore_level_sharpness(
                &super::super::hierarchy::LevelSharpness {
                    level: hierarchy.depth,
                    edges: Vec::new(),
                    vertices: vec![super::super::VertexCrease { vertex: other_cap, sharpness: 0.0 }],
                },
                10.0,
            )
            .unwrap();
        assert_eq!(marked.evaluate().unwrap(), refined.evaluate().unwrap());
        let saved = serde_json::to_string(&refined).unwrap();
        let reopened: Hierarchy = serde_json::from_str(&saved).unwrap();
        assert_eq!(reopened, refined);
        assert_eq!(reopened.evaluate().unwrap(), refined.evaluate().unwrap());
    }

    #[test]
    fn hierarchical_free_edge_extrusion_owns_each_wall_and_rejects_hidden_stencil_edges() {
        use super::super::{fitting::RootBasis, hierarchy::Hierarchy, key};
        use cad_values::Vec3;

        let plane = Parameters { kind: "face".into(), dimensions: [20.0, 20.0, 1.0], segments: [4, 4, 1], ..Default::default() }.build().unwrap();
        let hierarchy = Hierarchy::new(plane).unwrap().subdivide(&[5], [2, 2]).unwrap();
        let source = hierarchy.evaluate().unwrap();
        let old_layout = hierarchy.layout().unwrap();
        let ring = source.boundary_loops().unwrap().remove(0);
        let free: std::collections::BTreeSet<_> =
            ring.iter().copied().zip(ring.iter().copied().cycle().skip(1)).take(ring.len()).map(|(a, b)| key(a, b)).collect();
        let (edge, path) = old_layout
            .paths
            .iter()
            .find(|(_, path)| {
                path.len() == 3 && path.iter().all(|&v| source.points[v].x < -8.0) && path.windows(2).all(|p| free.contains(&key(p[0], p[1])))
            })
            .unwrap();
        let delta = Vec3::Z * 3.0;
        let (mut extruded, front) = hierarchy.extrude_edges(&[*edge], delta).unwrap();
        let result = extruded.evaluate().unwrap();
        let layout = extruded.layout().unwrap();
        assert_eq!(front.len(), 2);
        assert_eq!(result.points.len(), source.points.len() + 3);
        assert_eq!(&result.points[..source.points.len()], source.points);
        assert_eq!(&result.faces[..source.faces.len()], source.faces);
        assert_eq!(&layout.owners[..source.faces.len()], old_layout.owners);
        assert_eq!(&layout.owners[source.faces.len()..], &[Some(hierarchy.leaves.len()), Some(hierarchy.leaves.len() + 1)]);
        for pair in front {
            let wall = layout.paths.iter().find(|(edge, _)| *edge == pair).unwrap();
            assert_eq!(wall.1, pair);
            for cap in pair {
                assert!(path.iter().any(|&old| result.points[cap] == source.points[old] + delta));
            }
        }

        let far = source.faces.iter().position(|f| f.iter().all(|&v| source.points[v].x > 7.0)).unwrap();
        let basis = RootBasis { level: 2, indices: (0..=4).collect() };
        let before = solidcraft_geom::tess::nurbs_surface(&basis.fit(&source).unwrap()[far]);
        let after = solidcraft_geom::tess::nurbs_surface(&basis.fit(&result).unwrap()[far]);
        for u in [0.0, 0.5, 1.0] {
            for v in [0.0, 0.5, 1.0] {
                let a = before.jet(u, v).unwrap();
                let b = after.jet(u, v).unwrap();
                for (p, q) in [a.point, a.du, a.dv, a.duu, a.duv, a.dvv].into_iter().zip([b.point, b.du, b.dv, b.duu, b.duv, b.dvv]) {
                    assert!(p.dist(q) < 1e-10);
                }
            }
        }

        let wall = hierarchy.leaves.len();
        let control = source.points.len();
        let influence = extruded.basis(control).unwrap();
        let detail = Vec3::Y * 0.2;
        extruded.add_deltas(&[control], &[detail]).unwrap();
        let after = extruded.evaluate().unwrap();
        for (i, p) in result.points.iter().enumerate() {
            assert!(after.points[i].dist(*p + detail * influence.points[i].x) < 1e-10);
        }
        let extruded = extruded.subdivide(&[wall], [2, 1]).unwrap();
        assert_eq!(extruded.evaluate().unwrap(), after.refined(1).unwrap());
        let saved = serde_json::to_string(&extruded).unwrap();
        let reopened: Hierarchy = serde_json::from_str(&saved).unwrap();
        assert_eq!(reopened, extruded);
        assert!(reopened.layout().is_ok());

        let trimmed = hierarchy.delete_faces(&[0]).unwrap();
        let boundary = trimmed.layout().unwrap();
        let edge = boundary
            .paths
            .iter()
            .find(|(edge, path)| {
                path.windows(2).all(|p| !free.contains(&key(p[0], p[1])))
                    && boundary
                        .faces
                        .iter()
                        .filter(|f| {
                            f.iter().copied().zip(f.iter().copied().cycle().skip(1)).take(f.len()).any(|(a, b)| key(a, b) == key(edge[0], edge[1]))
                        })
                        .count()
                        == 1
            })
            .unwrap()
            .0;
        assert!(trimmed.extrude_edges(&[edge], delta).unwrap_err().0.contains("true free evaluator edge"));
    }

    #[test]
    fn hierarchical_face_extrusion_reflects_separate_regions_and_keeps_joined_caps_on_the_plane() {
        use super::super::{hierarchy::Hierarchy, symmetry::Symmetry};
        use cad_values::Vec3;

        let plane = Parameters { kind: "face".into(), dimensions: [16.0, 12.0, 1.0], segments: [4, 3, 1], ..Default::default() }.build().unwrap();
        let base_symmetry = Symmetry::new(&plane, 0).unwrap();
        let seed = plane.faces.iter().position(|f| f.iter().all(|&v| plane.points[v].x >= 4.0)).unwrap();
        let roots = base_symmetry.mirror_face_selection(&plane.faces, &[seed]).unwrap();
        let root_count = plane.faces.len();
        let h = Hierarchy::new(plane).unwrap().subdivide(&roots, [2, 2]).unwrap();
        let cage = h.evaluate().unwrap();
        let symmetry = Symmetry::new(&cage, 0).unwrap();
        let old = h.layout().unwrap();
        let positive =
            old.faces.iter().enumerate().skip(root_count).position(|(_, f)| f.iter().all(|&v| cage.points[v].x > 3.5)).unwrap() + root_count;
        let pair = symmetry.mirror_face_selection(&old.faces, &[positive]).unwrap();
        assert_eq!(pair.len(), 2);
        let negative = *pair.iter().find(|&&id| id != positive).unwrap();
        let delta = Vec3::new(1.5, 0.0, 3.0);
        let edited = h.extrude_symmetric_faces(&[positive], delta, &symmetry).unwrap();
        let after = edited.evaluate().unwrap();
        let layout = edited.layout().unwrap();
        assert_eq!(edited.base, h.base);
        assert_eq!(after.faces.len(), cage.faces.len() + 8);
        assert_eq!(edited.leaves.len(), h.leaves.len() + 8);
        assert_eq!(&layout.owners[..old.owners.len()], old.owners);
        let mirrored = Symmetry::new(&after, 0).unwrap();
        mirrored.validate_reflection(&after).unwrap();
        for (a, b) in [(positive, delta), (negative, symmetry.reflect_vector(delta))] {
            let cell = old.owners.iter().position(|owner| *owner == Some(a)).unwrap();
            for (&new, &prior) in after.faces[cell].iter().zip(&cage.faces[cell]) {
                assert_eq!(after.points[new], cage.points[prior] + b);
            }
        }
        assert_eq!(&mirrored.partners[..cage.points.len()], symmetry.partners);
        let saved = serde_json::to_string(&edited).unwrap();
        assert!(saved.contains("face_offsets"));
        let reopened: Hierarchy = serde_json::from_str(&saved).unwrap();
        assert_eq!(reopened.evaluate().unwrap(), after);
        assert_eq!(reopened.layout().unwrap().faces, layout.faces);

        let touching = old
            .faces
            .iter()
            .position(|f| {
                !f.is_empty()
                    && f.iter().any(|&v| symmetry.partners[v] == v)
                    && f.iter().any(|&v| cage.points[v].x > 0.0)
                    && f.iter().all(|&v| cage.points[v].x >= 0.0)
            })
            .unwrap();
        let pair = symmetry.mirror_face_selection(&old.faces, &[touching]).unwrap();
        assert_eq!(pair.len(), 2);
        let seam = h.extrude_symmetric_faces(&[touching], delta, &symmetry).unwrap();
        assert_eq!(seam, h.extrude_faces(&pair, Vec3::Z * 3.0).unwrap());
        let seam_cage = seam.evaluate().unwrap();
        Symmetry::new(&seam_cage, 0).unwrap().validate_reflection(&seam_cage).unwrap();
        assert!(h.extrude_symmetric_faces(&[touching], Vec3::X, &symmetry).unwrap_err().0.contains("along the plane"));

        let odd = Parameters { kind: "face".into(), segments: [3, 2, 1], ..Default::default() }.build().unwrap();
        let symmetry = Symmetry::new(&odd, 0).unwrap();
        let face = odd
            .faces
            .iter()
            .enumerate()
            .find_map(|(id, f)| (f.iter().any(|&v| odd.points[v].x < 0.0) && f.iter().any(|&v| odd.points[v].x > 0.0)).then_some(id))
            .unwrap();
        assert_eq!(symmetry.mirror_face_selection(&odd.faces, &[face]).unwrap(), vec![face]);
        let h = Hierarchy::new(odd).unwrap();
        let edited = h.extrude_symmetric_faces(&[face], delta, &symmetry).unwrap();
        assert_eq!(edited, h.extrude_faces(&[face], Vec3::Z * 3.0).unwrap());
    }

    #[test]
    fn hierarchical_mirrored_edge_extrusion_reflects_the_rim_and_keeps_seam_paths_joined() {
        use super::super::{hierarchy::Hierarchy, symmetry::Symmetry};
        use std::collections::BTreeSet;

        let plane = Parameters { kind: "face".into(), dimensions: [16.0, 12.0, 1.0], segments: [4, 3, 1], ..Default::default() }.build().unwrap();
        let base_symmetry = Symmetry::new(&plane, 0).unwrap();
        let seed = plane.faces.iter().position(|f| f.iter().all(|&v| plane.points[v].x >= 4.0)).unwrap();
        let roots = base_symmetry.mirror_face_selection(&plane.faces, &[seed]).unwrap();
        let hierarchy = Hierarchy::new(plane).unwrap().subdivide(&roots, [2, 2]).unwrap();
        let before = hierarchy.evaluate().unwrap();
        let symmetry = Symmetry::new(&before, 0).unwrap();
        let layout = hierarchy.layout().unwrap();
        let ring = before.boundary_loops().unwrap().remove(0);
        let rim: BTreeSet<_> = ring.iter().zip(ring.iter().cycle().skip(1)).map(|(&a, &b)| key(a, b)).collect();
        let is_free = |path: &[usize]| path.windows(2).all(|p| rim.contains(&key(p[0], p[1])));
        let (edge, path) = layout.paths.iter().find(|(_, path)| is_free(path) && path.iter().all(|&v| before.points[v].x >= 3.5)).unwrap();
        let delta = Vec3::new(1.5, 0.0, 3.0);
        let (extruded, front) = hierarchy.extrude_symmetric_edges(&[*edge], delta, &symmetry).unwrap();
        let after = extruded.evaluate().unwrap();
        assert_eq!(&after.points[..before.points.len()], before.points);
        assert_eq!(&after.faces[..before.faces.len()], before.faces);
        assert_eq!(front.len(), 2 * (path.len() - 1));
        assert_eq!(after.faces.len(), before.faces.len() + front.len());
        assert_eq!(after.points.len(), before.points.len() + 2 * path.len());
        let new_symmetry = Symmetry::new(&after, 0).unwrap();
        new_symmetry.validate_reflection(&after).unwrap();
        for &v in path {
            let cap = after.points.iter().position(|&p| p == before.points[v] + delta).unwrap();
            assert_eq!(after.points[new_symmetry.partners[cap]], before.points[symmetry.partners[v]] + symmetry.reflect_vector(delta));
        }
        let saved = serde_json::to_string(&extruded).unwrap();
        assert!(saved.contains("edge_offsets"));
        let restored: Hierarchy = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored.evaluate().unwrap(), after);
        assert!(hierarchy.extrude_symmetric_edges(&[*edge], Vec3::new(1.0, 0.0, 1e6), &symmetry).is_err());

        let (seam_edge, _) = layout
            .paths
            .iter()
            .find(|(_, path)| is_free(path) && path.iter().any(|&v| symmetry.partners[v] == v) && path.iter().any(|&v| before.points[v].x > 0.0))
            .unwrap();
        let reflected = seam_edge.map(|v| symmetry.partners[v]);
        assert!(hierarchy.extrude_symmetric_edges(&[*seam_edge], Vec3::X, &symmetry).is_err());
        let joined = hierarchy.extrude_symmetric_edges(&[*seam_edge], delta, &symmetry).unwrap();
        assert_eq!(joined, hierarchy.extrude_edges(&[*seam_edge, reflected], Vec3::Z * 3.0).unwrap());
    }

    #[test]
    fn logical_face_frame_centre_transports_u_through_rotated_evaluator_cells() {
        use super::super::hierarchy::Hierarchy;

        let parameters = Parameters { kind: "face".into(), dimensions: [10.0; 3], segments: [1; 3], ..Default::default() };
        let h = Hierarchy::new(parameters.build().unwrap()).unwrap().subdivide(&[0], [2, 1]).unwrap();
        let original = h.face_frame_sites(true).unwrap();
        assert_eq!(
            original.iter().map(|site| (site.owner, site.chart, site.uv, site.along_u)).collect::<Vec<_>>(),
            [(1, 0, [0.25, 0.5], [1.0, 0.0]), (2, 0, [0.75, 0.5], [1.0, 0.0]),]
        );
        let evaluator = h.face_frame_sites(false).unwrap();
        assert_eq!(
            evaluator.iter().map(|site| (site.owner, site.chart, site.uv, site.along_u)).collect::<Vec<_>>(),
            [(1, 3, [1.0, 0.5], [0.0, 0.125]), (2, 2, [0.5, 1.0], [-0.125, 0.0]),]
        );
        let edge = h.seam_endpoints(0, 0).unwrap();
        let merged = h.dissolve_edges(&[edge]).unwrap();
        assert!(merged.face_frame_sites(true).unwrap().is_empty());
        assert!(merged.face_frame_sites(false).unwrap().is_empty());
    }

    #[test]
    fn trimmed_ribbon_uses_the_exact_active_boundary_and_leaves_the_stencil_intact() {
        use super::super::{hierarchy::Hierarchy, key};
        use cad_values::Vec3;

        let plane = Parameters { kind: "face".into(), dimensions: [20.0, 20.0, 1.0], segments: [4, 4, 1], ..Default::default() }.build().unwrap();
        let deleted = plane.faces.len();
        let mut h = Hierarchy::new(plane).unwrap().subdivide(&[5], [2, 2]).unwrap();
        let layout = h.layout().unwrap();
        let deleted_face = &layout.faces[deleted];
        let cage = h.evaluate().unwrap();
        let inserted = *deleted_face.iter().find(|&&v| h.controls[&v] == 1 && cage.points[v].x.abs() > 1.0 && cage.points[v].y.abs() > 1.0).unwrap();
        h.add_deltas(&[inserted], &[Vec3::Z * 0.6]).unwrap();
        let h = h.delete_faces(&[deleted]).unwrap();
        let cage = h.evaluate().unwrap();
        let layout = h.layout().unwrap();
        let fit = h.fit_root_patches(0.05).unwrap();
        let snapshot = h.clone();
        let attachment = deleted_face
            .iter()
            .copied()
            .zip(deleted_face.iter().copied().cycle().skip(1))
            .take(deleted_face.len())
            .find_map(|(a, b)| {
                h.trim_attachments(&[[a, b]])
                    .ok()?
                    .into_iter()
                    .find(|trace| trace.root == 5 && (0..2).any(|i| trace.uv[0][i] == 0.5 && trace.uv[1][i] == 0.5))
            })
            .unwrap();
        let source = &fit.patches[attachment.root];
        let delta = Vec3::new(0.25, -0.2, 2.0);
        let wall = attachment.ruled_patch(source, delta).unwrap();
        let [[a, b], _] = wall.domain();
        let [begin, end] = attachment.uv;
        let skin = solidcraft_geom::tess::nurbs_surface(source);
        let surface = solidcraft_geom::tess::nurbs_surface(&wall);
        let vary = usize::from(begin[0] == end[0]);
        let head = source.eval(begin[0], begin[1]).unwrap();
        let tail = source.eval(end[0], end[1]).unwrap();
        let mid = wall.eval((a + b) * 0.5, 0.0).unwrap();
        assert!(mid.dist(head.lerp(tail, 0.5)) > 1e-3, "fixture must exercise a curved trim");
        for i in 0..=16 {
            let fraction = i as f64 / 16.0;
            let u = a + (b - a) * fraction;
            let uv = [end[0] + (begin[0] - end[0]) * fraction, end[1] + (begin[1] - end[1]) * fraction];
            let parent = skin.jet(uv[0], uv[1]).unwrap();
            for v in [0.0, 0.25, 0.5, 1.0] {
                let child = surface.jet(u, v).unwrap();
                assert!(child.point.dist(parent.point + delta * v) < 1e-10);
                assert!(child.dv.dist(delta) < 1e-10);
                let tangent = if vary == 0 { parent.du } else { parent.dv };
                let ratio = (begin[vary] - end[vary]) / (b - a);
                assert!(child.du.dist(tangent * ratio) < 1e-10);
            }
        }
        let visible = &layout.faces[attachment.owner];
        assert!(visible.iter().copied().zip(visible.iter().copied().cycle().skip(1)).take(visible.len()).any(|(a, b)| [a, b] == attachment.edge));
        assert_eq!(h.trim_attachments(&[[attachment.edge[1], attachment.edge[0]]]).unwrap(), vec![attachment.clone()]);
        assert!(h.trim_attachments(&[[attachment.edge[1], attachment.edge[0]], attachment.edge]).is_err());
        let true_free = cage.boundary_loops().unwrap().remove(0);
        let edge = layout
            .paths
            .iter()
            .find(|(_, p)| {
                p.windows(2).all(|pair| {
                    true_free
                        .iter()
                        .copied()
                        .zip(true_free.iter().copied().cycle().skip(1))
                        .take(true_free.len())
                        .any(|(a, b)| key(a, b) == key(pair[0], pair[1]))
                })
            })
            .unwrap()
            .0;
        assert!(h.trim_attachments(&[edge]).is_err());
        assert!(attachment.ruled_patch(source, Vec3::Z * 200000.0).is_err());
        assert_eq!(h, snapshot);
        assert_eq!(h.evaluate().unwrap(), cage);
        assert_eq!(h.fit_root_patches(0.05).unwrap().patches, fit.patches);
    }

    #[test]
    fn trimmed_ribbon_retains_rational_weights_through_subranges_and_reversal() {
        use super::super::hierarchy::TrimAttachment;
        use cad_values::Vec3;
        use solidcraft_geom::bspline::NurbsSurface;
        let row = [Vec3::X, Vec3::X + Vec3::Y, Vec3::Y];
        let points: Vec<_> = row.into_iter().chain(row.map(|p| p + Vec3::Z)).collect();
        let weights = [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0].repeat(2);
        let skin = NurbsSurface::new([2, 1], [vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], vec![0.0, 0.0, 1.0, 1.0]], &points, &weights).unwrap();
        let attach = TrimAttachment { edge: [0, 1], owner: 0, root: 0, uv: [[0.25, 0.5], [0.75, 0.5]] };
        let wall = attach.ruled_patch(&skin, Vec3::Z * 2.0).unwrap();
        let count = wall.count()[0];
        let (base, translated) = wall.homogeneous().split_at(count);
        assert_eq!(base.iter().map(|p| p.w).collect::<Vec<_>>(), translated.iter().map(|p| p.w).collect::<Vec<_>>());
        assert!(base.iter().any(|p| p.w < 1.0));
        for t in [0.25, 0.35, 0.5, 0.65, 0.75] {
            let same = skin.eval(1.0 - t, 0.5).unwrap();
            assert!(wall.eval(t, 0.0).unwrap().dist(same) < 1e-12);
            assert!(wall.eval(t, 1.0).unwrap().dist(same + Vec3::Z * 2.0) < 1e-12);
        }
    }

    #[test]
    fn persisted_trim_wall_has_editable_preview_rim_without_evaluator_changes() {
        use super::super::hierarchy::Hierarchy;
        use cad_values::Vec3;

        let cage = Parameters { kind: "face".into(), dimensions: [20.0, 20.0, 1.0], segments: [4, 4, 1], ..Default::default() }.build().unwrap();
        let deleted = cage.faces.len();
        let source = Hierarchy::new(cage).unwrap().subdivide(&[5], [2, 2]).unwrap();
        let face = source.layout().unwrap().faces[deleted].clone();
        let h = source.delete_faces(&[deleted]).unwrap();
        let edge = face
            .iter()
            .copied()
            .zip(face.iter().copied().cycle().skip(1))
            .take(face.len())
            .find_map(|(a, b)| h.trim_attachments(&[[a, b]]).ok()?.into_iter().find(|t| t.root == 5).map(|t| t.edge))
            .unwrap();
        let cage = h.evaluate().unwrap();
        let (skin, logical) = h.surface(&cage, 1).unwrap();
        let owner = logical.faces.len();
        let front = [cage.points.len(), cage.points.len() + 1];
        let delta = Vec3::Z * 2.0;
        let (edited, rim) = h.extend_edges(&[edge], delta).unwrap();
        assert_eq!(rim, vec![front]);
        assert_eq!(edited.evaluate().unwrap(), cage);
        let (wall, logical_wall) = edited.surface(&cage, 1).unwrap();
        assert_eq!(&wall.mesh.positions[..skin.mesh.positions.len()], skin.mesh.positions);
        assert_eq!(&wall.mesh.triangles[..skin.mesh.triangles.len()], skin.mesh.triangles);
        assert!(wall.mesh.tri_face[skin.mesh.tri_face.len()..].iter().all(|id| *id == owner as u32));
        assert_eq!(logical_wall.faces[owner], vec![edge[1], edge[0], front[0], front[1]]);
        for i in 0..2 {
            assert_eq!(wall.vertices[front[i]], skin.vertices[edge[i]] + delta);
        }

        let changed = edited.move_trim_rim(Vec3::Z).unwrap();
        let (moved, _) = changed.surface(&cage, 2).unwrap();
        for &vertex in &front {
            assert!(moved.vertices[vertex].dist(wall.vertices[vertex] + Vec3::Z) < 1e-10);
        }
        assert_eq!(changed.evaluate().unwrap(), cage);
        assert!(changed.subdivide(&[5], [2, 2]).is_err());
        let symmetry = super::super::symmetry::Symmetry::new(&cage, 0).unwrap();
        assert!(changed.extrude_symmetric_edges(&[edge], delta, &symmetry).unwrap_err().0.contains("source topology"));
        assert_eq!(changed.delete_faces(&[owner]).unwrap(), h);
        let saved = serde_json::to_string(&changed).unwrap();
        let reopened: Hierarchy = serde_json::from_str(&saved).unwrap();
        assert_eq!(reopened, changed);
        assert_eq!(reopened.surface(&cage, 1).unwrap().1, changed.surface(&cage, 1).unwrap().1);
        let mut tampered = serde_json::to_value(&changed).unwrap();
        tampered["trim_wall"]["attachment"]["root"] = serde_json::json!(999);
        let tampered: Hierarchy = serde_json::from_value(tampered).unwrap();
        assert!(tampered.validated_trim_wall().is_err());
    }

    #[test]
    fn stable_extrusion_of_refined_cells_preserves_face_slots_and_remote_surface() {
        use super::super::{fitting::RootBasis, hierarchy::Hierarchy, stable_extrusion};
        use cad_values::Vec3;

        let plane = Parameters { kind: "face".into(), dimensions: [40.0, 40.0, 1.0], segments: [8, 8, 1], ..Default::default() }.build().unwrap();
        let root_count = plane.faces.len();
        let mut hierarchy = Hierarchy::new(plane).unwrap().subdivide(&[27], [2, 1]).unwrap();
        let (&detail, _) = hierarchy.controls.iter().find(|(_, level)| **level == 1).unwrap();
        hierarchy.add_deltas(&[detail], &[Vec3::Z * 0.4]).unwrap();
        let original = hierarchy.clone();
        let source = hierarchy.evaluate().unwrap();
        let selected: Vec<_> = hierarchy
            .layout()
            .unwrap()
            .owners
            .iter()
            .enumerate()
            .filter_map(|(face, owner)| owner.is_some_and(|id| id >= root_count).then_some(face))
            .collect();
        assert_eq!(selected.len(), 4);

        let delta = Vec3::Z * 5.0;
        let result = stable_extrusion::faces(&source, &selected, delta).unwrap();
        assert_eq!(result.walls.len(), 8);
        assert_eq!(result.cage.points.len(), source.points.len() + 8);
        assert_eq!(result.cage.faces.len(), source.faces.len() + 8);
        assert_eq!(result.cap.iter().filter(|(old, cap)| old == cap).count(), 1);
        for (id, face) in source.faces.iter().enumerate() {
            if selected.contains(&id) {
                assert_eq!(result.cage.faces[id], face.iter().map(|v| result.cap[v]).collect::<Vec<_>>());
            } else {
                assert_eq!(result.cage.faces[id], *face);
            }
        }
        for (&old, &cap) in &result.cap {
            assert_eq!(result.cage.points[cap], source.points[old] + delta);
            if old != cap {
                assert_eq!(result.cage.points[old], source.points[old]);
            }
        }
        for (index, wall) in result.walls.iter().enumerate() {
            assert_eq!(wall.face, source.faces.len() + index);
            assert_eq!(wall.cap, wall.base.map(|v| result.cap[&v]));
            assert_eq!(result.cage.faces[wall.face], vec![wall.base[0], wall.base[1], wall.cap[1], wall.cap[0]]);
        }
        assert_eq!(hierarchy, original);

        let far = source.faces.iter().position(|f| f.iter().all(|&v| source.points[v].x < -14.0 && source.points[v].y < -14.0)).unwrap();
        let basis = RootBasis { level: 2, indices: (0..=4).collect() };
        let before = solidcraft_geom::tess::nurbs_surface(&basis.fit(&source).unwrap()[far]);
        let after = solidcraft_geom::tess::nurbs_surface(&basis.fit(&result.cage).unwrap()[far]);
        for u in [0.0, 0.3, 0.5, 0.7, 1.0] {
            for v in [0.0, 0.3, 0.5, 0.7, 1.0] {
                let a = before.jet(u, v).unwrap();
                let b = after.jet(u, v).unwrap();
                for (x, y) in [a.point, a.du, a.dv, a.duu, a.duv, a.dvv].into_iter().zip([b.point, b.du, b.dv, b.duu, b.duv, b.dvv]) {
                    assert!(x.dist(y) < 1e-10);
                }
            }
        }
        assert!(stable_extrusion::faces(&source, &[selected[0], selected[0]], delta).is_err());
    }

    #[test]
    fn legacy_face_extrusion_and_unweld_copy_creases_to_both_rims() {
        let cage = Parameters { kind: "face".into(), segments: [2, 1, 1], ..Default::default() }.build().unwrap();
        let mut seam = cage.faces[0].iter().copied().filter(|point| cage.faces[1].contains(point));
        let edge = [seam.next().unwrap(), seam.next().unwrap()];
        let cage = cage.with_creases(&[edge], &[edge[0]], 2.75).unwrap();
        let extruded = cage.extrude_faces(&[0], Vec3::Z).unwrap();
        let unwelded = cage.unweld(&[0]).unwrap();
        for (edited, shift) in [(&extruded, Vec3::Z), (&unwelded, Vec3::ZERO)] {
            assert_eq!(edited.edge_creases.len(), 2);
            assert_eq!(edited.vertex_creases.len(), 2);
            let locations = edited
                .edge_creases
                .iter()
                .map(|crease| {
                    assert_eq!(crease.sharpness, 2.75);
                    crease.edge.map(|id| edited.points[id])
                })
                .collect::<Vec<_>>();
            let original = edge.map(|id| cage.points[id]);
            for expected in [original, original.map(|point| point + shift)] {
                assert!(locations.iter().any(|points| *points == expected || *points == [expected[1], expected[0]]));
            }
            assert!(edited.vertex_creases.iter().all(|crease| crease.sharpness == 2.75));
        }
    }

    #[test]
    fn welding_coalesces_surviving_creases_with_maximum_sharpness() {
        let cage = Parameters { kind: "face".into(), segments: [1; 3], ..Default::default() }.build().unwrap();
        let [a, b, c, d] = <[usize; 4]>::try_from(cage.faces[0].as_slice()).unwrap();
        let marked =
            cage.with_creases(&[[c, d]], &[b], 1.0).unwrap().with_creases(&[[b, c]], &[c], 3.0).unwrap().with_creases(&[[d, a]], &[], 2.0).unwrap();
        let welded = marked.weld(&[b, c]).unwrap();
        assert_eq!(welded.faces[0].len(), 3);
        assert_eq!(welded.edge_creases.len(), 2);
        let center = (cage.points[b] + cage.points[c]) / 2.0;
        let at = welded.points.iter().position(|&point| point == center).unwrap();
        assert!(welded.vertex_creases.iter().any(|crease| crease.vertex == at && crease.sharpness == 3.0));
        assert!(welded.edge_creases.iter().any(|crease| crease.edge.contains(&at) && crease.sharpness == 1.0));
        assert!(welded.edge_creases.iter().any(|crease| crease.sharpness == 2.0));
    }

    #[test]
    fn erase_and_fill_refuses_faces_along_the_existing_opening() {
        let cage = Parameters { kind: "face".into(), segments: [3, 3, 1], ..Default::default() }.build().unwrap();
        let failure = cage.erase_and_fill(&[0]).unwrap_err();
        assert!(failure.to_string().contains("existing openings"));
        assert!(cage.erase_and_fill(&[4]).is_ok());
    }

    #[test]
    fn stable_extrusion_of_free_edges_preserves_source_points_and_creases() {
        use super::super::{fitting::RootBasis, stable_extrusion};
        use cad_values::Vec3;

        let source = Parameters { kind: "face".into(), segments: [2, 2, 1], ..Default::default() }.build().unwrap();
        let ring = source.boundary_loops().unwrap().remove(0);
        let edge = [ring[0], ring[1]];
        let source = source.with_creases(&[edge], &[edge[0]], 4.0).unwrap();
        let delta = Vec3::Z * 5.0;
        let result = stable_extrusion::boundary(&source, &[edge], delta).unwrap();
        assert_eq!(&result.cage.faces[..source.faces.len()], source.faces);
        assert_eq!(&result.cage.points[..source.points.len()], source.points);
        assert_eq!(result.walls.len(), 1);
        let wall = result.walls[0];
        assert_eq!(wall.face, source.faces.len());
        assert_eq!(wall.base, edge);
        assert_eq!(wall.cap, edge.map(|v| result.cap[&v]));
        for e in [wall.base, wall.cap] {
            assert!(
                result
                    .cage
                    .edge_creases
                    .iter()
                    .any(|c| super::super::key(c.edge[0], c.edge[1]) == super::super::key(e[0], e[1]) && c.sharpness == 4.0)
            );
        }
        for v in [wall.base[0], wall.cap[0]] {
            assert!(result.cage.vertex_creases.iter().any(|c| c.vertex == v && c.sharpness == 4.0));
        }
        assert!(RootBasis { level: 2, indices: (0..=4).collect() }.fit(&result.cage).is_ok());
        assert!(stable_extrusion::boundary(&source, &[[usize::MAX, 0]], delta).is_err());
    }
    #[test]
    fn matched_openings_are_checked_between_constraints_and_keep_editable_topology() {
        use super::super::matching::{Config, Target, Tolerances, match_opening, quadratic_extension};
        use solidcraft_geom::tess::EvalSurface;
        for order in 0..=2 {
            let mut cage = if order == 2 {
                let box_cage = Parameters { dimensions: [2.0; 3], segments: [3; 3], ..Default::default() }.build().unwrap();
                let top: Vec<_> = box_cage
                    .faces
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| f.iter().all(|&i| (box_cage.points[i].z - 1.0).abs() < 1e-10))
                    .map(|(i, _)| i)
                    .collect();
                box_cage.delete_faces(&top).unwrap()
            } else {
                Parameters { kind: "face".into(), dimensions: [2.0; 3], segments: [2; 3], ..Default::default() }.build().unwrap()
            };
            let ring = cage.boundary_loops().unwrap().remove(0);
            let corners: Vec<_> = ring
                .iter()
                .copied()
                .filter(|&v| (cage.points[v].x.abs() - 1.0).abs() < 1e-10 && (cage.points[v].y.abs() - 1.0).abs() < 1e-10)
                .collect();
            cage = cage.with_creases(&[], &corners, 10.0).unwrap();
            let source = cage.clone();
            let z = 2.0;
            let plane = EvalSurface::Plane { origin: cad_values::Vec3::Z * z, du: cad_values::Vec3::X, dv: cad_values::Vec3::Y };
            let target = |fraction: f64| {
                let at = fraction * ring.len() as f64;
                let i = (at.floor() as usize).min(ring.len() - 1);
                let (a, b) = (source.points[ring[i]], source.points[ring[(i + 1) % ring.len()]]);
                let mut point = a.lerp(b, at - i as f64);
                point.z = z;
                Ok(Target { corner: false, point, tangent: b - a, normal: cad_values::Vec3::Z, support: plane.jet(point.x, point.y).unwrap() })
            };
            let config = Config {
                edge: [ring[0], ring[1]],
                coordinates: (0..ring.len()).map(|i| i as f64 / ring.len() as f64).collect(),
                reverse: false,
                order,
                tolerances: Tolerances::default(),
            };
            let result = match_opening(&cage, &config, target, 0.01).unwrap_or_else(|e| panic!("G{order}: {e}"));
            assert_eq!(result.cage.faces, source.faces);
            assert_eq!(result.cage.points.len(), source.points.len());
            assert!(result.report.position_mm <= 0.001);
            assert!(order == 0 || result.report.tangent_deg <= 0.1);
            assert!(order < 2 || result.report.curvature_relative <= 0.01);
            assert_eq!(cage, source);
            if order == 2 {
                let eval = quadratic_extension(&result.cage).unwrap();
                assert_eq!(eval, result.cage, "Pinned corners retain the original open-boundary rules");
            }
            let mut invalid = config.clone();
            invalid.coordinates.clear();
            assert!(
                match_opening(&cage, &invalid, |_| Err(super::super::bad("invalid configuration must be rejected before querying support")), 0.01)
                    .is_err()
            );
        }
    }
    #[test]
    fn smooth_g2_match_uses_a_noneditable_quadratic_ring_and_checks_the_fitted_surface_jets() {
        use super::super::matching::{Config, Target, Tolerances, match_opening, quadratic_extension};
        use cad_values::Vec3;
        use solidcraft_geom::tess::EvalSurface;
        let source = Parameters { kind: "cylinder".into(), dimensions: [2.0; 3], segments: [4, 3, 1], ..Default::default() }.build().unwrap();
        let top: Vec<_> =
            source.faces.iter().enumerate().filter(|(_, f)| f.iter().all(|&i| (source.points[i].z - 1.0).abs() < 1e-10)).map(|(i, _)| i).collect();
        let cage = source.delete_faces(&top).unwrap();
        let ring = cage.boundary_loops().unwrap().remove(0);
        assert_eq!(ring.len(), 32);
        let tau = std::f64::consts::TAU;
        let coordinates: Vec<_> = ring.iter().map(|&i| cage.points[i].y.det_atan2(cage.points[i].x).rem_euclid(tau) / tau).collect();
        let area = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .take(ring.len())
            .map(|(&a, &b)| cage.points[a].x * cage.points[b].y - cage.points[a].y * cage.points[b].x)
            .sum::<f64>();
        let config = Config { edge: [ring[0], ring[1]], coordinates, reverse: area < 0.0, order: 2, tolerances: Tolerances::default() };
        for curved in [false, true] {
            let support = if curved {
                let mut ctrl = Vec::new();
                for j in 0..3 {
                    for i in 0..3 {
                        let z = 1.6 + if i == 2 { 3.2 } else { 0.0 } + if j == 2 { 3.2 } else { 0.0 } - 1.6 * (i + j) as f64;
                        ctrl.push([2.0 * i as f64 - 2.0, 2.0 * j as f64 - 2.0, z, 1.0]);
                    }
                }
                EvalSurface::Nurbs {
                    degree: [2, 2],
                    knots: [vec![0., 0., 0., 1., 1., 1.], vec![0., 0., 0., 1., 1., 1.]],
                    count: [3, 3],
                    ctrl,
                    closed: [false, false],
                }
            } else {
                EvalSurface::Plane { origin: Vec3::Z * 2.0, du: Vec3::X, dv: Vec3::Y }
            };
            let target = |fraction: f64| {
                let (s, c) = (fraction * tau).det_sin_cos();
                let point = Vec3::new(c, s, if curved { 0.2 } else { 2.0 });
                let jet = if curved { support.jet((c + 2.0) / 4.0, (s + 2.0) / 4.0) } else { support.jet(c, s) }.unwrap();
                Ok(Target { corner: false, point, tangent: Vec3::new(-s, c, 0.0), normal: jet.normal().unwrap(), support: jet })
            };
            let result = match_opening(&cage, &config, target, 0.01).unwrap_or_else(|e| panic!("curved={curved}: {e}"));
            solidcraft_geom::note!("G2 curved={curved}: {:?}", result.report);
            assert!(result.report.position_mm <= 0.001);
            assert!(result.report.tangent_deg <= 0.1);
            assert!(result.report.curvature_relative <= 0.01);
            assert_eq!(result.cage.faces, cage.faces);
            assert_eq!(result.cage.points.len(), cage.points.len());
            assert!(result.report.controls <= 256);
            let eval = quadratic_extension(&result.cage).unwrap();
            assert_eq!(eval.faces.len(), cage.faces.len() + 32);
            assert_eq!(eval.points.len(), cage.points.len() + 32);
            let preview = super::super::matching::preview(&result.cage, 2, 2).unwrap();
            assert_eq!(preview.vertices.len(), cage.points.len());
            assert_eq!(preview.boundaries.len(), cage.edges().unwrap().len());
            assert!(preview.mesh.tri_face.iter().all(|&face| (face as usize) < cage.faces.len()));
            let used: std::collections::BTreeSet<_> = preview.mesh.triangles.iter().flatten().copied().collect();
            assert_eq!(used.len(), preview.mesh.positions.len());
            let refined = super::super::matching::refine_g2(&result.cage, 1).unwrap();
            let before = eval.refined(1).unwrap();
            let after = quadratic_extension(&refined).unwrap();
            let basis = super::super::fitting::RootBasis { level: 2, indices: (0..=4).collect() };
            let before = basis.fit(&before).unwrap();
            let after = basis.fit(&after).unwrap();
            for (old, new) in before.iter().zip(&after).take(refined.faces.len()) {
                let old = solidcraft_geom::tess::nurbs_surface(old);
                let new = solidcraft_geom::tess::nurbs_surface(new);
                for u in [0.0, 0.25, 0.5, 0.75, 1.0] {
                    for v in [0.0, 0.25, 0.5, 0.75, 1.0] {
                        let old = old.jet(u, v).unwrap();
                        let new = new.jet(u, v).unwrap();
                        for (a, b) in [old.point, old.du, old.dv, old.duu, old.duv, old.dvv]
                            .into_iter()
                            .zip([new.point, new.du, new.dv, new.duu, new.duv, new.dvv])
                        {
                            assert!(a.dist(b) < 1e-8, "refinement changed a G2 limit-surface jet: {a:?} versus {b:?}");
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn separating_unweld_and_boundary_weld_are_topological_inverses() {
        use cad_values::Vec3;
        let cage = Parameters { segments: [1; 3], dimensions: [2.0; 3], ..Default::default() }.build().unwrap();
        let face = &cage.faces[0];
        let seam: Vec<_> = face.iter().copied().zip(face.iter().copied().cycle().skip(1)).take(4).map(|(a, b)| [a, b]).collect();
        let cage = cage.with_creases(&[seam[0]], &[seam[0][0]], 2.5).unwrap();
        let [a, b] = cage.split_seam(&seam).unwrap();
        assert_eq!(a.faces.len() + b.faces.len(), 6);
        assert_eq!(a.points.len() + b.points.len(), 12);
        assert_eq!(a.boundary_loops().unwrap()[0].len(), 4);
        assert_eq!(b.boundary_loops().unwrap()[0].len(), 4);
        let edge = |c: &super::super::Cage| {
            let r = c.boundary_loops().unwrap().remove(0);
            [r[0], r[1]]
        };
        let welded = a.weld_openings(&b, edge(&a), edge(&b)).unwrap();
        assert_eq!((welded.points.len(), welded.faces.len()), (8, 6));
        assert!(welded.boundary_loops().unwrap().is_empty());
        assert_eq!(welded.edge_creases.len(), 1);
        assert_eq!(welded.edge_creases[0].sharpness, 2.5);
        assert!(welded.points.iter().all(|p| cage.points.contains(p)));
        let both = a.disjoint_union(&b).unwrap();
        assert_eq!((both.points.len(), both.faces.len()), (12, 6));
        assert_eq!(both.boundary_loops().unwrap().len(), 2);
        let mut moved = b.clone();
        for p in &mut moved.points {
            *p += Vec3::Z * 0.4;
        }
        let shifted = a.weld_openings(&moved, edge(&a), edge(&moved)).unwrap();
        let boundary = a.boundary_loops().unwrap().remove(0);
        assert!(boundary.iter().all(|&id| shifted.points.iter().any(|p| p.dist(a.points[id] + Vec3::Z * 0.2) < 1e-12)));
        assert!(cage.split_seam(&seam[..1]).is_err());
        assert!(a.split_seam(&seam).is_err());
        assert!(a.weld_openings(&b, [usize::MAX, 0], edge(&b)).is_err());
    }
    #[test]
    fn boundary_weld_refuses_to_drop_an_operand_with_the_same_face_controls() {
        let cage = Parameters { kind: "plane".into(), segments: [1; 3], ..Default::default() }.build().unwrap();
        assert_eq!(cage.faces.len(), 1);
        let mut opposite = cage.clone();
        opposite.faces[0].reverse();
        let edge = [cage.faces[0][0], cage.faces[0][1]];
        let error = cage.weld_openings(&opposite, edge, edge).unwrap_err();
        assert!(error.to_string().contains("identical controls"));
        // Same-winding duplicate plane is also refused instead of folding crosswise.
        let same_error = cage.weld_openings(&cage, edge, edge).unwrap_err();
        assert!(same_error.to_string().contains("identical controls"));
    }

    /// #40506: welding two equal openings that run the same way round (e.g. a 40 × 40 mm Form Face
    /// under an open 40 × 40 × 20 mm Box) pairs each corner with its matching partner and flips
    /// the welded component of `other`, instead of crossing corners onto x = 0.
    #[test]
    fn boundary_weld_pairs_same_winding_openings_without_crossing_corners() {
        use cad_values::Vec3;
        let face = Parameters { kind: "plane".into(), dimensions: [40.0, 40.0, 20.0], segments: [1; 3], ..Default::default() }.build().unwrap();
        let full_box = Parameters { kind: "box".into(), dimensions: [40.0, 40.0, 20.0], segments: [1; 3], ..Default::default() }.build().unwrap();
        let bottom = full_box.faces.iter().position(|f| f.iter().all(|&v| full_box.points[v].z < 0.0)).expect("bottom face of box");
        let mut open_box = full_box.delete_faces(&[bottom]).unwrap();
        for p in &mut open_box.points {
            p.z += 13.0;
        }
        let edge_of = |c: &super::super::Cage| {
            let r = c.boundary_loops().unwrap().remove(0);
            [r[0], r[1]]
        };
        // Both orders: box welding face, and face welding box.
        for (first, second) in [(&open_box, &face), (&face, &open_box)] {
            let welded = first.weld_openings(second, edge_of(first), edge_of(second)).unwrap();
            assert_eq!((welded.points.len(), welded.faces.len()), (8, 6));
            assert!(welded.boundary_loops().unwrap().is_empty());
            // Seam corners sit at (±20, ±20, 1.5), never collapsed onto x = 0 or y = 0.
            let seam_pts: Vec<Vec3> = welded.points.iter().copied().filter(|p| (p.z - 1.5).abs() < 1e-9).collect();
            assert_eq!(seam_pts.len(), 4, "{seam_pts:?}");
            for p in &seam_pts {
                assert!((p.x.abs() - 20.0).abs() < 1e-9, "seam x collapsed: {p:?}");
                assert!((p.y.abs() - 20.0).abs() < 1e-9, "seam y collapsed: {p:?}");
            }
        }
        // An unrelated disconnected component in `other` keeps its own original winding.
        let mut detached = face.clone();
        for p in &mut detached.points {
            p.x += 100.0;
        }
        let other = face.disjoint_union(&detached).unwrap();
        let seed = edge_of(&face);
        let welded = open_box.weld_openings(&other, edge_of(&open_box), seed).unwrap();
        assert_eq!(welded.faces.len(), 7);
        let kept_face = welded.faces.iter().find(|f| f.iter().all(|&v| welded.points[v].x > 50.0)).expect("detached face");
        let orig_pts: Vec<Vec3> = detached.faces[0].iter().map(|&v| detached.points[v]).collect();
        let kept_pts: Vec<Vec3> = kept_face.iter().map(|&v| welded.points[v]).collect();
        assert_eq!(kept_pts, orig_pts, "disconnected component must not be flipped");
    }
    /// Two open boxes set as an elbow both face outwards, so neither is turned over, although their
    /// corners are nearer unreversed below 90 degrees. The boxes mirror each other in x = 0, so the
    /// seam corners lie on it, at 20 sin(angle / 2) to each side of the middle.
    #[test]
    fn boundary_weld_of_a_sharp_elbow_keeps_both_boxes_the_right_way_round() {
        use cad_values::Vec3;
        for degrees in [80.0_f64, 60.0] {
            let (s, c) = cad_geom::det::sin_cos((degrees / 2.0).to_radians());
            let open_box = |side: f64| {
                let whole =
                    Parameters { kind: "box".into(), dimensions: [40.0, 30.0, 60.0], segments: [1; 3], ..Default::default() }.build().unwrap();
                let end = whole.faces.iter().position(|f| f.iter().all(|&v| whole.points[v].z < 0.0)).unwrap();
                let mut cage = whole.delete_faces(&[end]).unwrap();
                for p in &mut cage.points {
                    // The open end's middle at (side, 0, 0), the box running away along (side s, 0, c).
                    let (x, z) = (p.x, p.z + 30.0);
                    *p = Vec3::new(side + c * x + side * s * z, p.y, c * z - side * s * x);
                }
                cage
            };
            let (first, second) = (open_box(1.0), open_box(-1.0));
            let edge_of = |cage: &super::super::Cage| {
                let ring = cage.boundary_loops().unwrap().remove(0);
                [ring[0], ring[1]]
            };
            let welded = first.weld_openings(&second, edge_of(&first), edge_of(&second)).unwrap();
            assert_eq!((welded.points.len(), welded.faces.len()), (12, 10));
            assert!(welded.boundary_loops().unwrap().is_empty());
            for (y, z) in [(-15.0, -20.0 * s), (-15.0, 20.0 * s), (15.0, -20.0 * s), (15.0, 20.0 * s)] {
                assert!(welded.points.iter().any(|&p| (p - Vec3::new(0.0, y, z)).len() < 1e-9), "{degrees}: no seam corner at {y}, {z}");
            }
            // Each half is 30 thick over the quad of its two seam corners and its two far corners,
            // whose area is half the cross product of its diagonals.
            let (d1, d2) = ((1.0 + 60.0 * s + 20.0 * c, 60.0 * c - 40.0 * s), (1.0 + 60.0 * s - 20.0 * c, 60.0 * c + 40.0 * s));
            let want = 2.0 * 30.0 * (d1.0 * d2.1 - d1.1 * d2.0).abs() / 2.0;
            let got: f64 = welded
                .faces
                .iter()
                .map(|f| {
                    let p = |i: usize| welded.points[f[i]];
                    (p(0).dot(p(1).cross(p(2))) + p(0).dot(p(2).cross(p(3)))) / 6.0
                })
                .sum();
            assert!((got - want).abs() < 1e-6 * want, "{degrees}: cage volume {got}, want {want}");
        }
    }
    /// A flat Face has no inside: wound like the box above it and tilted 20 degrees, it is still
    /// turned over and closes the box without crossing the seam.
    #[test]
    fn boundary_weld_turns_a_tilted_flat_face_over() {
        use cad_values::Vec3;
        let whole = Parameters { kind: "box".into(), dimensions: [40.0, 40.0, 20.0], segments: [1; 3], ..Default::default() }.build().unwrap();
        let bottom = whole.faces.iter().position(|f| f.iter().all(|&v| whole.points[v].z < 0.0)).unwrap();
        let open_box = whole.delete_faces(&[bottom]).unwrap();
        let mut face = Parameters { kind: "plane".into(), dimensions: [40.0, 40.0, 20.0], segments: [1; 3], ..Default::default() }.build().unwrap();
        let (s, c) = cad_geom::det::sin_cos(20.0_f64.to_radians());
        for p in &mut face.points {
            *p = Vec3::new(c * p.x, p.y, s * p.x - 20.0);
        }
        let edge_of = |cage: &super::super::Cage| {
            let ring = cage.boundary_loops().unwrap().remove(0);
            [ring[0], ring[1]]
        };
        for (first, second) in [(&open_box, &face), (&face, &open_box)] {
            let welded = first.weld_openings(second, edge_of(first), edge_of(second)).unwrap();
            assert!(welded.boundary_loops().unwrap().is_empty());
            for (x, y) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                let corner = Vec3::new(x * (10.0 + 10.0 * c), y * 20.0, x * 10.0 * s - 15.0);
                assert!(welded.points.iter().any(|&p| (p - corner).len() < 1e-9), "no seam corner at {corner:?}: {:?}", welded.points);
            }
        }
    }
    /// A 2 mm box (8 points, 6 faces) cut around its top face: `a` is the top face (4 points),
    /// `b` the open box (8 points, 5 faces), their rims at the same places.
    fn top_and_open_box() -> (super::super::Cage, super::super::Cage, super::super::Cage) {
        let cage = Parameters { segments: [1; 3], dimensions: [2.0; 3], ..Default::default() }.build().unwrap();
        let face = &cage.faces[0];
        let seam: Vec<_> = face.iter().copied().zip(face.iter().copied().cycle().skip(1)).take(4).map(|(a, b)| [a, b]).collect();
        let [a, b] = cage.split_seam(&seam).unwrap();
        assert_eq!([a.points.len(), b.points.len(), a.faces.len(), b.faces.len()], [4, 8, 1, 5]);
        (cage, a, b)
    }
    #[test]
    fn weld_within_joins_rim_points_closer_than_the_distance_and_only_those() {
        use super::super::topology_tools::WeldCount;
        use cad_values::Vec3;
        let (cage, a, b) = top_and_open_box();
        let both = a.disjoint_union(&b).unwrap();
        assert_eq!((both.points.len(), both.boundary_loops().unwrap().len()), (12, 2));
        // The four pairs of rim points join; the box's four bottom corners lie inside the surface.
        let (welded, map, count) = both.weld_within_with_map(&[], 0.01).unwrap();
        assert_eq!(count, WeldCount { points: 8, into: 4 });
        assert_eq!((welded.points.len(), welded.faces.len(), map.len()), (8, 6, 8));
        assert!(welded.boundary_loops().unwrap().is_empty());
        let mut expected: Vec<_> = cage.points.iter().map(|p| <[f64; 3]>::from(*p)).collect();
        let mut got: Vec<_> = welded.points.iter().map(|p| <[f64; 3]>::from(*p)).collect();
        expected.sort_by(|x, y| x.partial_cmp(y).unwrap());
        got.sort_by(|x, y| x.partial_cmp(y).unwrap());
        assert_eq!(got, expected);
        // Picked points limit it: one edge's two pairs, 4 points into 2, leave one rim of 3 + 3 edges.
        let rim = both.boundary_loops().unwrap().remove(0);
        let mut picked = Vec::new();
        for &p in &rim[..2] {
            picked.extend((0..both.points.len()).filter(|&id| both.points[id] == both.points[p]));
        }
        assert_eq!(picked.len(), 4);
        let (edge, _, count) = both.weld_within_with_map(&picked, 0.01).unwrap();
        assert_eq!(count, WeldCount { points: 4, into: 2 });
        assert_eq!((edge.points.len(), edge.faces.len()), (10, 6));
        assert_eq!(edge.boundary_loops().unwrap().iter().map(Vec::len).collect::<Vec<_>>(), [6]);
        // The top lifted 0.5 mm: nothing within 0.4 mm, all four pairs at 0.5 mm, met halfway.
        let mut lifted = a.clone();
        lifted.points.iter_mut().for_each(|p| *p += Vec3::Z * 0.5);
        let apart = lifted.disjoint_union(&b).unwrap();
        let error = apart.weld_within_with_map(&[], 0.4).unwrap_err().0;
        assert_eq!(error, "no two points on open rims, other than points of one face, lie within 0.4 mm of each other");
        let error = apart.weld_within_with_map(&[0, 4, 5], 0.4).unwrap_err().0;
        assert_eq!(error, "no two of the picked points on open rims, other than points of one face, lie within 0.4 mm of each other");
        let (met, _, count) = apart.weld_within_with_map(&[], 0.5).unwrap();
        assert_eq!(count, WeldCount { points: 8, into: 4 });
        assert!(a.points.iter().all(|&p| met.points.contains(&(p + Vec3::Z * 0.25))));
        for distance in [0.0, -1.0, f64::NAN, 10_001.0] {
            let error = both.weld_within_with_map(&[], distance).unwrap_err().0;
            assert_eq!(error, "the weld distance must be greater than 0 and at most 10000 mm", "{distance}");
        }
        assert_eq!(both.weld_within_with_map(&[12], 0.01).unwrap_err().0, "there is no point 12 to weld");
    }
    #[test]
    fn weld_within_refuses_what_would_not_leave_a_valid_cage() {
        use super::super::Cage;
        use cad_values::Vec3;
        let (_, a, b) = top_and_open_box();
        let both = a.disjoint_union(&b).unwrap();
        // One pair alone: the two pieces would touch at a single point.
        let rim = &both.boundary_loops().unwrap()[0];
        let partner = (0..both.points.len()).find(|&id| id != rim[0] && both.points[id] == both.points[rim[0]]).unwrap();
        let error = both.weld_within_with_map(&[rim[0], partner], 0.01).unwrap_err().0;
        assert!(error.starts_with("welding the points within 0.01 mm would not leave a valid cage (unused or nonmanifold vertex)"), "{error}");
        // Within 2.5 mm each rim point also reaches the other piece's points beside its partner (2 mm
        // away), so two corners of the top face would join each other.
        let error = both.weld_within_with_map(&[], 2.5).unwrap_err().0;
        assert!(
            error.starts_with("welding within 2.5 mm would join points ") && error.ends_with(", which lie on one face; set a smaller distance"),
            "{error}"
        );
        // The top face turned over: its rim runs the same way as the open box's, so no seam forms.
        let mut flipped = a.clone();
        flipped.faces[0].reverse();
        let error = flipped.disjoint_union(&b).unwrap().weld_within_with_map(&[], 0.01).unwrap_err().0;
        assert!(error.contains("would not leave a valid cage (nonmanifold edge or inconsistent winding)"), "{error}");
        // A quad whose corner sits on the inner point of a 2 x 2 grid: that point is inside the
        // surface, so nothing is welded.
        let grid = Parameters { kind: "face".into(), dimensions: [10.0, 10.0, 1.0], segments: [2, 2, 1], ..Default::default() }.build().unwrap();
        let rim: Vec<_> = grid.boundary_loops().unwrap().concat();
        let inner = (0..grid.points.len()).find(|id| !rim.contains(id)).unwrap();
        let c = grid.points[inner];
        let quad = Cage { points: vec![c, c + Vec3::X, c + Vec3::X + Vec3::Z, c + Vec3::Z], faces: vec![vec![0, 1, 2, 3]], ..Default::default() };
        let error = grid.disjoint_union(&quad).unwrap().weld_within_with_map(&[], 0.01).unwrap_err().0;
        assert_eq!(error, "no two points on open rims, other than points of one face, lie within 0.01 mm of each other");
        // Within 6 mm the grid's rim points reach only their neighbours 5 mm along the rim, each
        // of one face with them (the next rim points are 7.07 mm away), so nothing is welded.
        let error = grid.weld_within_with_map(&[], 6.0).unwrap_err().0;
        assert_eq!(error, "no two points on open rims, other than points of one face, lie within 6 mm of each other");
    }
    #[test]
    fn weld_of_another_form_within_a_distance_joins_its_rim_points_to_this_one() {
        use super::super::topology_tools::WeldCount;
        use cad_values::Vec3;
        let (cage, a, b) = top_and_open_box();
        let (welded, map, count) = b.weld_rims_within(&a, 0.01).unwrap();
        assert_eq!(count, WeldCount { points: 8, into: 4 });
        assert!((0..8).all(|id| map.get(&id) == Some(&id)), "{map:?}");
        assert_eq!((welded.points.len(), welded.faces.len()), (8, 6));
        assert!(welded.boundary_loops().unwrap().is_empty());
        assert!(welded.points.iter().all(|p| cage.points.contains(p)));
        // This Form's points keep their numbers; the other's welded points are gone.
        assert_eq!(welded.points[..8], b.points[..]);
        let mut far = a.clone();
        far.points.iter_mut().for_each(|p| *p += Vec3::Z * 5.0);
        let error = b.weld_rims_within(&far, 0.01).unwrap_err().0;
        assert_eq!(error, "no rim point of the other Form lies within 0.01 mm of a rim point of this Form");
        // Rims of this Form that meet each other stay as they are: only the other Form's points join.
        let both = a.disjoint_union(&b).unwrap();
        let error = both.weld_rims_within(&far, 0.01).unwrap_err().0;
        assert_eq!(error, "no rim point of the other Form lies within 0.01 mm of a rim point of this Form");
        // Within 2.5 mm a top corner reaches two open-box points of one face.
        let error = b.weld_rims_within(&a, 2.5).unwrap_err().0;
        assert!(
            error.starts_with("welding within 2.5 mm would join points ") && error.ends_with(", which lie on one face; set a smaller distance"),
            "{error}"
        );
    }
    #[test]
    fn weld_within_takes_a_gap_typed_exactly_as_it_is() {
        use super::super::topology_tools::WeldCount;
        // The open box's rim at z 0.1 and the top at z 0.4: in binary the gap comes out as
        // 0.30000000000000004, and still a typed 0.3 takes it.
        let (_, mut a, mut b) = top_and_open_box();
        let top = b.points.iter().map(|p| p.z).fold(f64::MIN, f64::max);
        b.points.iter_mut().for_each(|p| p.z = if p.z == top { 0.1 } else { -1.9 });
        a.points.iter_mut().for_each(|p| p.z = 0.4);
        let (welded, _, count) = b.weld_rims_within(&a, 0.3).unwrap();
        assert_eq!(count, WeldCount { points: 8, into: 4 });
        assert!(welded.boundary_loops().unwrap().is_empty());
    }
    #[test]
    fn weld_of_another_form_is_not_refused_for_many_points_of_this_form_close_together() {
        use super::super::{Cage, topology_tools::WeldCount};
        use cad_values::Vec3;
        // This Form: a 200 mm quad and, about 150 mm from its right edge, a grille of 9 x 7 cells
        // of 0.5 mm with every second cell of every second row left open, 4 x 3 holes. All its
        // 80 points lie on rims, within 4.5 x 3.5 mm, inside one cube of side 10 / sqrt 3 mm.
        let mut this = Cage::default();
        this.points.extend([Vec3::new(150.0, 0.0, 0.0), Vec3::new(350.0, 0.0, 0.0), Vec3::new(350.0, 200.0, 0.0), Vec3::new(150.0, 200.0, 0.0)]);
        this.faces.push(vec![0, 1, 2, 3]);
        let at = |i: usize, j: usize| 4 + j * 10 + i;
        for j in 0..8 {
            for i in 0..10 {
                this.points.push(Vec3::new(0.1 + 0.5 * i as f64, 0.1 + 0.5 * j as f64, 0.0));
            }
        }
        for j in 0..7 {
            for i in 0..9 {
                if i % 2 == 0 || j % 2 == 0 {
                    this.faces.push(vec![at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)]);
                }
            }
        }
        assert_eq!((this.points.len(), this.faces.len(), this.boundary_loops().unwrap().len()), (84, 52, 14));
        // The other Form: a quad 8 mm right of the big one, its left edge against the seam.
        let other = Cage {
            points: vec![Vec3::new(358.0, 0.0, 0.0), Vec3::new(458.0, 0.0, 0.0), Vec3::new(458.0, 200.0, 0.0), Vec3::new(358.0, 200.0, 0.0)],
            faces: vec![vec![0, 1, 2, 3]],
            ..Default::default()
        };
        let (welded, _, count) = this.weld_rims_within(&other, 10.0).unwrap();
        assert_eq!(count, WeldCount { points: 4, into: 2 });
        assert_eq!((welded.points.len(), welded.faces.len()), (86, 53));
    }
    #[test]
    fn weld_within_refuses_to_put_two_points_of_one_face_at_the_same_place() {
        // A box 4 x 20 x 10 mm of 2 x 1 x 1 segments with both top faces deleted: one rim of six
        // points, three on each end, 2 mm apart. Within 5 mm the two outer points of an end (4 mm
        // apart, of no face together) join midway, where the end's middle point already lies, so
        // both end faces would get an edge of no length.
        let cage = Parameters { segments: [2, 1, 1], dimensions: [4.0, 20.0, 10.0], ..Default::default() }.build().unwrap();
        let top = cage.points.iter().map(|p| p.z).fold(f64::MIN, f64::max);
        let tops: Vec<_> = (0..cage.faces.len()).filter(|&f| cage.faces[f].iter().all(|&v| cage.points[v].z == top)).collect();
        assert_eq!(tops.len(), 2);
        let open = cage.delete_faces(&tops).unwrap();
        assert_eq!(open.boundary_loops().unwrap().iter().map(Vec::len).collect::<Vec<_>>(), [6]);
        let error = open.weld_within_with_map(&[], 5.0).unwrap_err().0;
        assert_eq!(error, "welding within 5 mm would put two points of one face at the same place; set a smaller distance");
        // The same box moved 0.1 mm along x: the joined point lands a rounding step beside the
        // middle point, and that is still the same place.
        let mut moved = open.clone();
        moved.points.iter_mut().for_each(|p| p.x += 0.1);
        let error = moved.weld_within_with_map(&[], 5.0).unwrap_err().0;
        assert_eq!(error, "welding within 5 mm would put two points of one face at the same place; set a smaller distance");
        // Within 3 mm the outer points find only the middle ones, each of one face with them.
        let error = open.weld_within_with_map(&[], 3.0).unwrap_err().0;
        assert_eq!(error, "no two points on open rims, other than points of one face, lie within 3 mm of each other");
    }
    #[test]
    fn weld_within_refuses_more_points_than_one_point_can_take_at_once() {
        use super::super::Cage;
        use cad_values::Vec3;
        // n separate 1 mm quads with one corner each at the origin: welding all n corners would
        // give the origin 2n edges.
        let fan = |n: usize| {
            let mut cage = Cage::default();
            for q in 0..n {
                let turn = q as f64 / n as f64 * std::f64::consts::TAU;
                let (u, v) = (Vec3::new(cad_geom::det::cos(turn), cad_geom::det::sin(turn), 0.0), Vec3::Z);
                let base = cage.points.len();
                cage.points.extend([Vec3::ZERO, u, u + v, v]);
                cage.faces.push(vec![base, base + 1, base + 2, base + 3]);
            }
            cage
        };
        // 65 corners in one place are more than the limit of 64 points in one small cube.
        let error = fan(65).weld_within_with_map(&[], 0.01).unwrap_err().0;
        assert_eq!(error, "too many points lie within 0.01 mm of one another; set a smaller distance");
        // 64 pass that limit and are welded, and the cage check refuses the fan of quads that
        // meet only at that point.
        let error = fan(64).weld_within_with_map(&[], 0.01).unwrap_err().0;
        assert!(error.starts_with("welding the points within 0.01 mm would not leave a valid cage ("), "{error}");
    }
    #[test]
    fn ring_insertion_keeps_quads_and_transfers_sharpness_to_split_edges() {
        let cage = Parameters { segments: [1; 3], dimensions: [2.0; 3], ..Default::default() }.build().unwrap();
        let seed = cage.edges().unwrap()[0];
        let cage = cage.with_creases(&[seed], &[seed[0]], 2.0).unwrap();
        let (inserted, seams) = cage.insert_edge_ring(seed, 0.5).unwrap();
        assert_eq!(seams.len(), 4);
        assert_eq!((inserted.points.len(), inserted.faces.len()), (12, 10));
        assert!(inserted.faces.iter().all(|f| f.len() == 4));
        assert_eq!(&inserted.points[..8], &cage.points);
        assert_eq!(inserted.edge_creases.len(), 2);
        assert!(inserted.edge_creases.iter().all(|c| c.sharpness == 2.0));
        assert!(inserted.vertex_creases.iter().any(|c| c.vertex >= 8 && c.sharpness == 1.0));
        assert!(inserted.boundary_loops().unwrap().is_empty());
        assert!(cage.insert_edge_ring(seed, f64::NAN).is_err());
        assert!(cage.insert_edge_ring([usize::MAX, 0], 0.5).is_err());
    }
    #[test]
    fn a_mirrored_ring_cuts_its_image_too_wherever_the_mirror_plane_lies() {
        use super::super::symmetry::Symmetry;
        use cad_geom::symmetry::SymmetryMap;
        let sheet = |points: &[[f64; 2]], faces: &[[usize; 4]]| Cage {
            points: points.iter().map(|&[x, y]| Vec3::new(x, y, 0.0)).collect(),
            faces: faces.iter().map(|f| f.to_vec()).collect(),
            ..Default::default()
        };
        // The new points by position, and the seams between them by theirs.
        let cut = |cage: &Cage, symmetry: &Symmetry, seed, fraction| {
            let (out, seams) = cage.insert_mirrored_edge_ring(seed, fraction, symmetry).unwrap();
            symmetry.rederive(&out).unwrap().validate_reflection(&out).unwrap();
            assert_eq!(&out.points[..cage.points.len()], cage.points.as_slice());
            let at = |id: usize| [out.points[id].x, out.points[id].y].map(|v| (v * 1e9).round() / 1e9);
            let mut points: Vec<_> = (cage.points.len()..out.points.len()).map(at).collect();
            let mut seams: Vec<_> = seams.iter().map(|&[a, b]| if at(a) < at(b) { [at(a), at(b)] } else { [at(b), at(a)] }).collect();
            points.sort_by(|a, b| a.partial_cmp(b).unwrap());
            seams.sort_by(|a, b| a.partial_cmp(b).unwrap());
            (points, seams)
        };
        // Two faces that meet on the plane: the ring is in one, its image in the other.
        let pair = sheet(&[[-4.0, 0.0], [0.0, 0.0], [4.0, 0.0], [-4.0, 2.0], [0.0, 2.0], [4.0, 2.0]], &[[0, 1, 4, 3], [1, 2, 5, 4]]);
        let symmetry = Symmetry::new(&pair, 0).unwrap();
        // The two cuts round the sharpness 0.7 x 0.3 of the creased corners differently.
        for pair in [pair.clone(), pair.with_creases(&[], &[0, 2], 0.7).unwrap()] {
            let expected = (vec![[-1.2, 0.0], [-1.2, 2.0], [1.2, 0.0], [1.2, 2.0]], vec![[[-1.2, 0.0], [-1.2, 2.0]], [[1.2, 0.0], [1.2, 2.0]]]);
            assert_eq!(cut(&pair, &symmetry, [1, 2], 0.3), expected);
            assert_eq!(cut(&pair, &symmetry, [2, 1], 0.3), expected, "the fraction starts at the lower vertex ID in either order");
        }
        // One face across the plane: the ring runs against its image, so each crossed edge has two cuts.
        let across = sheet(&[[-4.0, 0.0], [4.0, 0.0], [4.0, 2.0], [-4.0, 2.0]], &[[0, 1, 2, 3]]);
        let symmetry = Symmetry::new(&across, 0).unwrap();
        for fraction in [0.25, 0.75] {
            let expected = (vec![[-2.0, 0.0], [-2.0, 2.0], [2.0, 0.0], [2.0, 2.0]], vec![[[-2.0, 0.0], [-2.0, 2.0]], [[2.0, 0.0], [2.0, 2.0]]]);
            assert_eq!(cut(&across, &symmetry, [0, 1], fraction), expected);
        }
        let middle = (vec![[0.0, 0.0], [0.0, 2.0]], vec![[[0.0, 0.0], [0.0, 2.0]]]);
        assert_eq!(cut(&across, &symmetry, [0, 1], 0.5), middle, "the middle lies on the plane");
        // A ring and its image need the room every cut needs, a millionth of the edge it cuts. At 0.5000002 of these
        // 8 mm the image would lie 3.2e-6 mm from the ring, 0.8 millionths of the part it cuts: both are refused.
        assert!(across.insert_mirrored_edge_ring([0, 1], 0.5000002, &symmetry).is_err());
        let beside = (vec![[-8e-6, 0.0], [-8e-6, 2.0], [8e-6, 0.0], [8e-6, 2.0]], vec![[[-8e-6, 0.0], [-8e-6, 2.0]], [[8e-6, 0.0], [8e-6, 2.0]]]);
        assert_eq!(cut(&across, &symmetry, [0, 1], 0.500001), beside);
        // A ring along the plane's normal direction is its own image at every fraction.
        let along = (vec![[-4.0, 0.5], [4.0, 0.5]], vec![[[-4.0, 0.5], [4.0, 0.5]]]);
        assert_eq!(cut(&across, &symmetry, [1, 2], 0.25), along);
        // A plane through two opposite corners: the image crosses the ring and splits its seam.
        let square = sheet(&[[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]], &[[0, 1, 2, 3]]);
        let diagonal = cad_geom::symmetry::MirrorPlane::new(Vec3::new(1.0, -1.0, 0.0).normalized().unwrap(), 0.0).unwrap();
        let symmetry = Symmetry::of(SymmetryMap::Mirror(diagonal), vec![0, 3, 2, 1]);
        let expected = (
            vec![[0.0, 1.0], [1.0, 0.0], [1.0, 1.0], [1.0, 4.0], [4.0, 1.0]],
            vec![[[0.0, 1.0], [1.0, 1.0]], [[1.0, 0.0], [1.0, 1.0]], [[1.0, 1.0], [1.0, 4.0]], [[1.0, 1.0], [4.0, 1.0]]],
        );
        assert_eq!(cut(&square, &symmetry, [0, 1], 0.25), expected);
    }
    #[test]
    fn quad_fill_modes_and_erasing_an_extrusion_preserve_unrelated_openings() {
        use super::super::topology_tools::FillMode;
        let cylinder =
            Parameters { kind: "cylinder".into(), segments: [1; 3], dimensions: [10.0; 3], radii: [5.0, 2.0], ..Default::default() }.build().unwrap();
        let caps: Vec<_> =
            cylinder.faces.iter().enumerate().filter_map(|(id, f)| f.iter().all(|&v| cylinder.points[v].z > 4.9).then_some(id)).collect();
        let open = cylinder.delete_faces(&caps).unwrap();
        let ring = open.boundary_loops().unwrap().remove(0);
        assert_eq!(ring.len(), 8);
        let edge = [ring[0], ring[1]];
        let star = open.fill_boundaries(&[edge], FillMode::Automatic).unwrap();
        let minimal = open.fill_boundaries(&[edge], FillMode::Minimal).unwrap();
        assert_eq!(star.faces.len(), open.faces.len() + 4);
        assert_eq!(minimal.faces.len(), open.faces.len() + 3);
        assert_eq!(star.points.len(), open.points.len() + 1);
        assert!(star.faces.iter().chain(&minimal.faces).all(|f| f.len() == 4));
        assert!(star.boundary_loops().unwrap().is_empty());
        assert!(open.fill_boundaries(&[edge], FillMode::Single).is_err());

        let cube = Parameters { segments: [1; 3], dimensions: [10.0; 3], ..Default::default() }.build().unwrap();
        let bottom = cube.faces.iter().position(|f| f.iter().all(|&v| cube.points[v].z < -4.9)).unwrap();
        let cage = cube.delete_faces(&[bottom]).unwrap();
        let count = cage.faces.len();
        let extruded = cage.extrude_faces(&[0], cad_values::Vec3::Z * 3.0).unwrap();
        let mut region = vec![0];
        region.extend(count..extruded.faces.len());
        let restored = extruded.erase_and_fill(&region).unwrap();
        assert_eq!(restored.faces.len(), count);
        assert_eq!(restored.points.len(), cage.points.len());
        assert_eq!(restored.boundary_loops().unwrap().len(), 1);
        let positions =
            |c: &super::Cage| c.points.iter().map(|p| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()]).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(positions(&restored), positions(&cage));
    }
    #[test]
    fn thickened_curved_sheets_keep_the_wall_asked_on_the_limit_surface() {
        // An open tube of eight sides: the cylinder without its caps. Its skins are B-spline
        // circles; at each control the limit point is (previous + 4 × own + next) / 6 around it,
        // so moving the controls out by 2 moved the limit only 2 (2 + cos 45°) / 3 = 1.8047.
        let cylinder = Parameters { kind: "cylinder".into(), dimensions: [40.0; 3], segments: [1, 4, 1], ..Default::default() }.build().unwrap();
        let caps: Vec<usize> =
            (0..cylinder.faces.len()).filter(|&f| cylinder.faces[f].iter().all(|&v| (cylinder.points[v].z.abs() - 20.0).abs() < 1e-9)).collect();
        let tube = cylinder.delete_faces(&caps).unwrap();
        let n = tube.points.len();
        let rim: BTreeSet<usize> = tube.boundary_loops().unwrap().into_iter().flatten().collect();
        let radius = |p: Vec3| (p.x * p.x + p.y * p.y).sqrt();
        for (distance, sharp) in [(2.0, true), (-2.0, true), (2.0, false), (-2.0, false)] {
            let limit = tube.thicken(distance, sharp).unwrap().limit_vertices().unwrap();
            for i in 0..n {
                // Smooth rims round the join: only the controls off the rim keep the wall there.
                if sharp || !rim.contains(&i) {
                    let wall = radius(limit[i + n]) - radius(limit[i]);
                    // The solve stops once every limit point is within a millionth of the distance.
                    assert!((wall - distance).abs() < 1e-5, "{distance} {sharp}: wall {wall} at control {i}");
                }
            }
        }
        // A sheet bent round a cylinder of radius 30 about Y, as wide as 2 rad, in seven columns
        // of controls. Away from its two straight rims (two columns in from each) the limit is
        // round about that axis and its normal points away from it, so the wall is the step in
        // radius: 1.9675 before, as thin as on the tube for the same reason.
        let mut sheet = Parameters { kind: "face".into(), dimensions: [60.0, 40.0, 1.0], segments: [6, 4, 1], ..Default::default() }.build().unwrap();
        let middle: Vec<bool> = sheet.points.iter().map(|p| p.x.abs() < 15.0).collect();
        for p in &mut sheet.points {
            let angle = p.x / 30.0;
            *p = Vec3::new(30.0 * angle.det_sin(), p.y, 30.0 * angle.det_cos());
        }
        let n = sheet.points.len();
        let around = |p: Vec3| (p.x * p.x + p.z * p.z).sqrt();
        for distance in [2.0, -2.0] {
            let limit = sheet.thicken(distance, true).unwrap().limit_vertices().unwrap();
            for i in (0..n).filter(|&i| middle[i]) {
                let wall = around(limit[i + n]) - around(limit[i]);
                assert!((wall - distance).abs() < 1e-3, "{distance}: wall {wall} at control {i}");
            }
        }
    }
    /// Each control's step from the sheet's limit point to the copy's, in the thickened Form.
    fn limit_steps(sheet: &Cage, distance: f64) -> Vec<Vec3> {
        let limit = sheet.thicken(distance, true).unwrap().limit_vertices().unwrap();
        let n = sheet.points.len();
        (0..n).map(|i| limit[i + n] - limit[i]).collect()
    }
    /// Every control's limit point steps `distance`, as a control off any crease does (its aim
    /// is the normal times the distance, and the solve lands it within 1e-6 of the distance).
    fn assert_limit_steps(sheet: &Cage, distance: f64) {
        for (i, step) in limit_steps(sheet, distance).into_iter().enumerate() {
            assert!((step.length() - distance.abs()).abs() < 1e-5, "{distance}: step {} at control {i}", step.length());
        }
    }
    #[test]
    fn limit_rows_give_the_limit_points_at_every_kind_of_crease() {
        // A wavy sheet with a semi-sharp column, a fully sharp half row ending inside (a dart),
        // a fully sharp row crossing it (a corner of three sharp edges) and a semi-sharp point.
        let mut sheet = Parameters { kind: "face".into(), dimensions: [60.0, 40.0, 1.0], segments: [6, 4, 1], ..Default::default() }.build().unwrap();
        for p in &mut sheet.points {
            p.z = 4.0 * (p.x / 13.0).det_sin() * (p.y / 9.0).det_cos();
        }
        let at =
            |x: f64, y: f64| (0..sheet.points.len()).find(|&i| (sheet.points[i].x - x).abs() < 1e-9 && (sheet.points[i].y - y).abs() < 1e-9).unwrap();
        let semi: Vec<[usize; 2]> = [-20.0, -10.0, 0.0, 10.0].iter().map(|&y| [at(0.0, y), at(0.0, y + 10.0)]).collect();
        let dart: Vec<[usize; 2]> = [-30.0, -20.0, -10.0].iter().map(|&x| [at(x, 0.0), at(x + 10.0, 0.0)]).collect();
        let row: Vec<[usize; 2]> = [-30.0, -20.0, -10.0, 0.0, 10.0, 20.0].iter().map(|&x| [at(x, 10.0), at(x + 10.0, 10.0)]).collect();
        let cage = sheet
            .with_creases(&semi, &[], 2.5)
            .unwrap()
            .with_creases(&dart, &[], 10.0)
            .unwrap()
            .with_creases(&row, &[], 10.0)
            .unwrap()
            .with_creases(&[], &[at(20.0, -10.0)], 1.5)
            .unwrap();
        let rows = cage.net().limit_rows(&cage.topology().unwrap()).unwrap();
        for (i, (row, limit)) in rows.iter().zip(cage.limit_vertices().unwrap()).enumerate() {
            let made = row.iter().fold(Vec3::ZERO, |sum, &(j, w)| sum + cage.points[j] * w);
            assert!(made.dist(limit) < 1e-9, "point {i}: {made:?} for {limit:?}");
        }
    }
    #[test]
    fn a_flat_plate_thickens_by_exactly_the_distance() {
        let plate = Parameters { kind: "face".into(), segments: [3; 3], dimensions: [30.0; 3], ..Default::default() }.build().unwrap();
        for distance in [0.1, -0.7, 2.5] {
            let thick = plate.thicken(distance, false).unwrap();
            for (copy, source) in thick.points[plate.points.len()..].iter().zip(&plate.points) {
                assert_eq!(*copy, *source + Vec3::Z * distance);
            }
        }
    }
    #[test]
    fn the_copy_steps_along_the_surface_normal_not_the_cage_normal() {
        // An unevenly divided curved sheet. Off its rim every control has four edges and no
        // crease, so the surface there is the uniform bicubic B-spline's, whose tangents at a
        // control are exact: (1, 4, 1) / 6 across, times the central difference along.
        let xs = [-30.0, -24.0, -10.0, -4.0, 8.0, 12.0, 30.0];
        let ys = [-20.0, -14.0, 0.0, 6.0, 20.0];
        let mut points = Vec::new();
        for &y in &ys {
            for &x in &xs {
                points.push(Vec3::new(x, y, 8.0 * (x / 11.0).det_sin() * (y / 13.0).det_cos()));
            }
        }
        let faces = (0..4).flat_map(|j| (0..6).map(move |i| vec![j * 7 + i, j * 7 + i + 1, (j + 1) * 7 + i + 1, (j + 1) * 7 + i])).collect();
        let sheet = Cage { points, faces, ..Default::default() };
        let cage_normals = crate::pull::point_normals(&sheet.points, &sheet.faces).unwrap();
        let steps = limit_steps(&sheet, 2.0);
        let (mut aimed, mut leaning) = (0.0_f64, 0.0_f64);
        let degrees = |a: Vec3, b: Vec3| a.dot(b).clamp(-1.0, 1.0).det_acos().to_degrees();
        for j in 1..4 {
            for i in 1..6 {
                // The control at (i, j) and its ring: p(a, b) at (i + a - 1, j + b - 1).
                let p = |a: usize, b: usize| sheet.points[(j + b - 1) * 7 + i + a - 1];
                let along_x = (p(2, 0) - p(0, 0)) + (p(2, 1) - p(0, 1)) * 4.0 + (p(2, 2) - p(0, 2));
                let along_y = (p(0, 2) - p(0, 0)) + (p(1, 2) - p(1, 0)) * 4.0 + (p(2, 2) - p(2, 0));
                let normal = along_x.cross(along_y).normalized().unwrap();
                let k = j * 7 + i;
                aimed = aimed.max(degrees(steps[k] / 2.0, normal));
                leaning = leaning.max(degrees(cage_normals[k].unwrap(), normal));
            }
        }
        // About 0.55° at most from the normals two levels finer, against 5.7° from the cage's.
        assert!(aimed < 1.5, "{aimed}° off the surface's normal");
        assert!(leaning > 5.0, "the cage normals lean only {leaning}°");
    }
    #[test]
    fn a_sheet_round_a_point_of_two_edges_thickens() {
        // A bent sheet of 3 x 3 faces whose middle face is four faces round a point of two edges
        // (two more of three): the limit map's least eigenvalue is about 0.037 there, so its
        // misses shrink slowly.
        let mut points = Vec::new();
        for y in [-15.0, -5.0, 5.0, 15.0] {
            for x in [0.0, 1.0, 2.0, 3.0_f64] {
                points.push(Vec3::new(10.0 * x - 15.0, y, 2.0 * (x - 1.5) * (x - 1.5)));
            }
        }
        let mut faces: Vec<Vec<usize>> = Vec::new();
        for j in 0..3 {
            for i in 0..3 {
                if (i, j) != (1, 1) {
                    faces.push(vec![j * 4 + i, j * 4 + i + 1, (j + 1) * 4 + i + 1, (j + 1) * 4 + i]);
                }
            }
        }
        let [d1, x, d2, y] = [5, 6, 10, 9];
        let middle = (points[d1] + points[x] + points[d2] + points[y]) * 0.25;
        let (a, b, v) = (16, 17, 18);
        points.extend([middle + (points[x] - middle) * 0.5, middle + (points[y] - middle) * 0.5, middle]);
        faces.extend([vec![a, d1, x, d2], vec![b, d2, y, d1], vec![b, d1, a, v], vec![a, d2, b, v]]);
        let sheet = Cage { points, faces, ..Default::default() };
        sheet.validate().unwrap();
        assert_limit_steps(&sheet, 2.0);
    }
    #[test]
    fn an_open_box_of_one_face_a_side_thickens() {
        let cage = Parameters { kind: "box".into(), segments: [1; 3], dimensions: [40.0; 3], ..Default::default() }.build().unwrap();
        let top = (0..cage.faces.len()).find(|&f| cage.faces[f].iter().all(|&v| cage.points[v].z > 19.0)).unwrap();
        let open = cage.delete_faces(&[top]).unwrap();
        assert_limit_steps(&open, 2.0);
        assert_limit_steps(&open, -2.0);
    }
    #[test]
    fn a_sheet_with_a_semi_sharp_crease_thickens() {
        let mut sheet = Parameters { kind: "face".into(), dimensions: [60.0, 40.0, 1.0], segments: [6, 4, 1], ..Default::default() }.build().unwrap();
        for p in &mut sheet.points {
            let angle = p.x / 30.0;
            *p = Vec3::new(30.0 * angle.det_sin(), p.y, 30.0 * angle.det_cos());
        }
        let column: Vec<usize> = (0..sheet.points.len()).filter(|&i| sheet.points[i].x.abs() < 1e-9).collect();
        let edges: Vec<[usize; 2]> = sheet.edges().unwrap().into_iter().filter(|e| e.iter().all(|v| column.contains(v))).collect();
        assert_eq!(edges.len(), 4);
        let creased = sheet.with_creases(&edges, &[], 2.5).unwrap();
        assert_limit_steps(&creased, 2.0);
    }
    /// A sheet folded 90° at a sharp crease along Y: flat at z = 0 for x from -3 × `left` to the
    /// crease at x = 0, then standing at x = 0 up to z = 3 × `up`, in rows 10 mm apart.
    fn folded(left: f64, up: f64) -> Cage {
        let mut points = Vec::new();
        for y in [0.0, 10.0, 20.0, 30.0] {
            for k in [-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0_f64] {
                points.push(if k <= 0.0 { Vec3::new(left * k, y, 0.0) } else { Vec3::new(0.0, y, up * k) });
            }
        }
        let faces = (0..3).flat_map(|j| (0..6).map(move |i| vec![j * 7 + i, j * 7 + i + 1, (j + 1) * 7 + i + 1, (j + 1) * 7 + i])).collect();
        let cage = Cage { points, faces, ..Default::default() };
        cage.with_creases(&[[3, 10], [10, 17], [17, 24]], &[], 10.0).unwrap()
    }
    #[test]
    fn both_flat_sides_of_a_sharp_fold_keep_the_wall() {
        // The flat side's faces run +X then +Y, its normal +Z; the standing side's +Z then +Y,
        // its normal -X. Each side's limit surface is its plane, so the copy's must be that plane
        // moved by the thickness: z = d where x <= 0 on the flat side and the crease, x = -d where
        // z >= 0 on the standing side and the crease. Inside the fold with 1 mm faces standing (2
        // mm), the crease's mitre would step 2 mm up them, so it is shortened and the wall there
        // is not exact; outside it is.
        for (left, up, distances) in [(10.0, 10.0, &[2.0, -2.0][..]), (10.0, 1.0, &[-2.0][..])] {
            let sheet = folded(left, up);
            let n = sheet.points.len();
            for &distance in distances {
                let limit = sheet.thicken(distance, true).unwrap().limit_vertices().unwrap();
                for i in 0..n {
                    let column = i % 7;
                    let copy = limit[i + n];
                    if column <= 3 {
                        assert!((copy.z - distance).abs() < 1e-9, "{left}/{up} {distance}: z {} at control {i}", copy.z);
                    }
                    if column >= 3 {
                        assert!((copy.x + distance).abs() < 1e-9, "{left}/{up} {distance}: x {} at control {i}", copy.x);
                    }
                }
            }
        }
    }
    #[test]
    fn inside_a_sharp_fold_the_copy_does_not_fold_over_where_its_faces_are_narrow() {
        // 90° fold, 10 mm faces, 10 mm thick on the inside: the full mitre would step the crease
        // 10 mm along each side and the flat side's copy would fold back over itself (from 8 mm
        // on); shortened to step 7.5 mm, its points stay in order along the flat side.
        let sheet = folded(10.0, 10.0);
        let n = sheet.points.len();
        let thick = sheet.thicken(10.0, true).unwrap();
        let copy = Cage { points: thick.points[n..].to_vec(), ..sheet.clone() };
        let (source, copy) = (sheet.refined(2).unwrap().limit_vertices().unwrap(), copy.refined(2).unwrap().limit_vertices().unwrap());
        let mut row: Vec<usize> =
            (0..source.len()).filter(|&i| source[i].z.abs() < 1e-9 && (source[i].y - 10.0).abs() < 1e-9 && source[i].x < 1e-9).collect();
        row.sort_by(|&a, &b| source[a].x.total_cmp(&source[b].x));
        assert!(row.len() > 8);
        for pair in row.windows(2) {
            assert!(copy[pair[1]].x > copy[pair[0]].x, "the copy folds over at x {}", source[pair[1]].x);
        }
    }
    /// The farthest the limit surface of `copy` (a sheet of `sheet`'s faces), off its rim, is from
    /// the thickness `distance` off `sheet`'s: each refined limit point of the copy against the
    /// triangles of the sheet's limit surface refined three times.
    fn worst_wall(sheet: &Cage, copy: &[Vec3], distance: f64) -> f64 {
        let fine = sheet.refined(3).unwrap();
        let surface = fine.limit_vertices().unwrap();
        let triangles: Vec<[Vec3; 3]> =
            fine.faces.iter().flat_map(|f| [[surface[f[0]], surface[f[1]], surface[f[2]]], [surface[f[0]], surface[f[2]], surface[f[3]]]]).collect();
        let copy = Cage { points: copy.to_vec(), ..sheet.clone() }.refined(2).unwrap();
        let rim: BTreeSet<usize> = copy.boundary_loops().unwrap().concat().into_iter().collect();
        let limit = copy.limit_vertices().unwrap();
        (0..limit.len())
            .filter(|i| !rim.contains(i))
            .map(|i| {
                let near = |[a, b, c]: [Vec3; 3]| limit[i].dist(cad_geom::simplify::closest_on_triangle(limit[i], a, b, c));
                (triangles.iter().fold(f64::INFINITY, |d, &t| d.min(near(t))) - distance.abs()).abs()
            })
            .fold(0.0, f64::max)
    }
    /// A sheet of 4 x 4 faces 10 mm wide, bent to z = `bend` (x - 20)², with its corner at the
    /// origin dragged in by `drag` along x and y.
    fn dragged(bend: f64, drag: f64) -> Cage {
        moved(bend, 0, Vec3::new(drag, drag, 0.0))
    }
    /// The sheet of [`dragged`] with its column at x = 20 fully sharp and that column's rim end,
    /// at (20, 0), moved by `by`.
    fn creased(bend: f64, by: Vec3) -> Cage {
        let column: Vec<[usize; 2]> = (0..4).map(|j| [j * 5 + 2, (j + 1) * 5 + 2]).collect();
        moved(bend, 2, by).with_creases(&column, &[], 10.0).unwrap()
    }
    fn moved(bend: f64, point: usize, by: Vec3) -> Cage {
        let mut points = Vec::new();
        for j in 0..5 {
            for i in 0..5 {
                let x = 10.0 * i as f64;
                points.push(Vec3::new(x, 10.0 * j as f64, bend * (x - 20.0) * (x - 20.0)));
            }
        }
        points[point] += by;
        let faces = (0..4).flat_map(|j| (0..4).map(move |i| vec![j * 5 + i, j * 5 + i + 1, (j + 1) * 5 + i + 1, (j + 1) * 5 + i])).collect();
        Cage { points, faces, ..Default::default() }
    }
    #[test]
    fn a_rim_corner_dragged_in_moves_its_copy_as_the_released_thicken_did() {
        // Flat: from a drag of about 7 mm the limit surface folds beside the corner and its
        // normal there points down; the corner then moves along its cage normal, so the copy is
        // the sheet moved by the thickness, to the bit.
        for distance in [2.0, -2.0] {
            let flat = dragged(0.0, 7.5);
            let thick = flat.thicken(distance, true).unwrap();
            for (copy, source) in thick.points[flat.points.len()..].iter().zip(&flat.points) {
                assert_eq!(*copy, *source + Vec3::Z * distance);
            }
        }
        // Slightly bent: no farther off the thickness than moving every control along its cage
        // normal (the released Thicken) leaves it.
        let bent = dragged(0.002, 7.5);
        let normals = crate::pull::point_normals(&bent.points, &bent.faces).unwrap();
        let released: Vec<Vec3> = bent.points.iter().zip(&normals).map(|(p, n)| *p + n.unwrap() * 2.0).collect();
        let n = bent.points.len();
        let (now, before) = (worst_wall(&bent, &bent.thicken(2.0, true).unwrap().points[n..], 2.0), worst_wall(&bent, &released, 2.0));
        assert!(now <= before + 1e-3, "{now} off the thickness, released {before}");
    }
    #[test]
    fn the_rim_end_of_a_crease_dragged_moves_its_copy_as_the_released_thicken_did() {
        // Flat, the crease's end moved 12 mm along it: the limit surface folds beside it, and its
        // aim leans far off the cage's (here +Z on both sides of the crease), so it takes that one
        // and the copy is the sheet moved by the thickness, to the bit.
        for distance in [2.0, -2.0] {
            let flat = creased(0.0, Vec3::new(0.0, 12.0, 0.0));
            let thick = flat.thicken(distance, true).unwrap();
            for (copy, source) in thick.points[flat.points.len()..].iter().zip(&flat.points) {
                assert_eq!(*copy, *source + Vec3::Z * distance);
            }
        }
        // Slightly bent, the end dragged in by 7 mm along x and y: no farther off the thickness
        // than moving every control along its cage normal leaves it.
        for distance in [2.0, -2.0] {
            let bent = creased(0.002, Vec3::new(7.0, 7.0, 0.0));
            let normals = crate::pull::point_normals(&bent.points, &bent.faces).unwrap();
            let released: Vec<Vec3> = bent.points.iter().zip(&normals).map(|(p, n)| *p + n.unwrap() * distance).collect();
            let n = bent.points.len();
            let now = worst_wall(&bent, &bent.thicken(distance, true).unwrap().points[n..], distance);
            let before = worst_wall(&bent, &released, distance);
            assert!(now <= before + 1e-3, "{distance}: {now} off the thickness, released {before}");
        }
    }
    #[test]
    fn a_sheet_of_tiny_faces_thickens_as_the_released_thicken_did() {
        // 3 x 3 faces 0.05 µm wide, flat and with a sharp crease along x = 0.05 µm, 0.01 µm
        // thick. Twice subdivided, the faces at a rim corner have a vector area of 3e-10, below the
        // 1e-9 a unit vector takes; on the cage, 5e-9, so the released Thicken took the sheet. The
        // copy is the sheet moved by the thickness, to the bit.
        let size = 5e-5;
        for creased in [false, true] {
            let points = (0..4).flat_map(|j| (0..4).map(move |i| Vec3::new(size * i as f64, size * j as f64, 0.0))).collect();
            let faces = (0..3).flat_map(|j| (0..3).map(move |i| vec![j * 4 + i, j * 4 + i + 1, (j + 1) * 4 + i + 1, (j + 1) * 4 + i])).collect();
            let mut sheet = Cage { points, faces, ..Default::default() };
            if creased {
                sheet = sheet.with_creases(&[[1, 5], [5, 9], [9, 13]], &[], 10.0).unwrap();
            }
            assert!(crate::pull::point_normals(&sheet.points, &sheet.faces).unwrap().iter().all(Option::is_some));
            let thick = sheet.thicken(1e-5, true).unwrap();
            for (copy, source) in thick.points[16..].iter().zip(&sheet.points) {
                assert_eq!(*copy, *source + Vec3::Z * 1e-5, "creased {creased}");
            }
        }
    }
    #[test]
    fn a_crease_point_dragged_off_a_wavy_sheet_keeps_the_aims_its_neighbours_had() {
        // A wavy sheet of 4 x 4 faces with columns 10, 3, 10 and 3 mm wide and rows 10, 5, 10 and
        // 3 mm, sharp along x = 10 from the rim to the last row, the crease's second point dragged
        // by (4.4, -7.6, 1.1). The cage's own mitre at the crease's rim end leans far off, but its
        // aim does not lean off its cage normal and is kept: the wall is no farther off the
        // thickness than with every control moved along its cage normal.
        let (xs, ys) = ([0.0, 10.0, 13.0, 23.0, 26.0], [0.0, 10.0, 15.0, 25.0, 28.0_f64]);
        let mut points: Vec<Vec3> =
            ys.iter().flat_map(|&y| xs.map(|x: f64| Vec3::new(x, y, 2.0 * (x / 7.0).det_sin() * (y / 9.0).det_cos()))).collect();
        points[6] += Vec3::new(4.4, -7.6, 1.1);
        let faces = (0..4).flat_map(|j| (0..4).map(move |i| vec![j * 5 + i, j * 5 + i + 1, (j + 1) * 5 + i + 1, (j + 1) * 5 + i])).collect();
        let sheet = Cage { points, faces, ..Default::default() }.with_creases(&[[1, 6], [6, 11], [11, 16]], &[], 10.0).unwrap();
        for distance in [2.0, -2.0] {
            let normals = crate::pull::point_normals(&sheet.points, &sheet.faces).unwrap();
            let released: Vec<Vec3> = sheet.points.iter().zip(&normals).map(|(p, n)| *p + n.unwrap() * distance).collect();
            let n = sheet.points.len();
            let now = worst_wall(&sheet, &sheet.thicken(distance, true).unwrap().points[n..], distance);
            let before = worst_wall(&sheet, &released, distance);
            assert!(now <= before + 1e-3, "{distance}: {now} off the thickness, released {before}");
        }
    }
    #[test]
    fn a_crease_that_reaches_the_rim_goes_through_the_thickened_wall() {
        // A roof of two faces, 10 mm each way, its ridge 5 mm up and sharp from rim to rim: the
        // rim bends at both ends of the ridge. With sharp rims the wall's edge from each end to
        // its copy is as sharp as the ridge, so it is the straight line between the two: of the
        // wall subdivided twice, 2² + 1 limit points lie on it. Left smooth it bowed towards the
        // walls beside it, here along itself, and no point between its ends lay on the line.
        let points = [0.0, 10.0].into_iter().flat_map(|y| [(0.0, 0.0), (10.0, 5.0), (20.0, 0.0)].map(|(x, z)| Vec3::new(x, y, z))).collect();
        let roof = Cage { points, faces: vec![vec![0, 1, 4, 3], vec![1, 2, 5, 4]], ..Default::default() };
        for (sharpness, distance) in [(10.0, 1.0), (10.0, -1.0), (4.0, 1.0)] {
            let thick = roof.with_creases(&[[1, 4]], &[], sharpness).unwrap().thicken(distance, true).unwrap();
            for end in [1, 4] {
                let wall = thick.edge_creases.iter().find(|c| key(c.edge[0], c.edge[1]) == (end, end + 6));
                assert_eq!(wall.map(|c| c.sharpness), Some(sharpness), "{sharpness} {distance}: end {end}");
            }
            assert_eq!(thick.edge_creases.len(), 4 + 12, "the ridge, its copy, the two wall edges and both rims of six edges");
            if sharpness < 10.0 {
                continue;
            }
            let (from, to) = (thick.points[1], thick.points[7]);
            let along = to - from;
            let on_edge = |p: Vec3| {
                let t = (p - from).dot(along) / along.dot(along);
                (-1e-9..=1.0 + 1e-9).contains(&t) && p.dist(from + along * t) < 1e-9
            };
            let limit = thick.refined(2).unwrap().limit_vertices().unwrap();
            assert_eq!(limit.into_iter().filter(|&p| on_edge(p)).count(), 5, "{distance}");
        }
        // Soft rims leave the wall as it was, unless the sheet's own rim is creased beside the end.
        let soft = roof.with_creases(&[[1, 4]], &[], 10.0).unwrap();
        assert_eq!(soft.thicken(1.0, false).unwrap().edge_creases.len(), 2);
        let wall = |cage: &Cage, distance, sharp| {
            let thick = cage.thicken(distance, sharp).unwrap();
            thick.edge_creases.iter().filter(|c| c.edge[1] == c.edge[0] + 6).map(|c| (c.edge[0], c.sharpness)).collect::<Vec<_>>()
        };
        let rim = soft.with_creases(&[[0, 1], [1, 2]], &[], 3.0).unwrap();
        assert_eq!(wall(&rim, 1.0, false), [(1, 3.0)]);
        // A sharp point is a corner without the ridge, on a soft rim too; one crease of the rim is not.
        let point = roof.with_creases(&[], &[1], 5.0).unwrap();
        assert_eq!(wall(&point, -1.0, true), [(1, 5.0)]);
        assert_eq!(wall(&point, -1.0, false), [(1, 5.0)]);
        assert_eq!(wall(&roof.with_creases(&[[0, 1]], &[], 3.0).unwrap(), 1.0, true), []);
    }
    #[test]
    fn a_fold_past_120_degrees_keeps_its_crease_twice_the_wall_off() {
        // The sheet folded at a sharp crease along Y so that its normals part by 150°: flat at
        // z = 0 (normal +Z) for x <= 0, then leaning 60° back over it (normal (-1/2, 0, -√3/2)).
        // Each side's controls aim at that side's normal times the distance, those on the crease
        // at twice the distance along the bisector, so 2·d·cos 75° = 0.52·d off each side.
        let (s, c) = (std::f64::consts::FRAC_PI_3.det_sin(), std::f64::consts::FRAC_PI_3.det_cos());
        let mut points = Vec::new();
        for y in [0.0, 10.0, 20.0, 30.0] {
            for k in [-3.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0_f64] {
                points.push(if k <= 0.0 { Vec3::new(10.0 * k, y, 0.0) } else { Vec3::new(-10.0 * k * s, y, 10.0 * k * c) });
            }
        }
        let faces = (0..3).flat_map(|j| (0..6).map(move |i| vec![j * 7 + i, j * 7 + i + 1, (j + 1) * 7 + i + 1, (j + 1) * 7 + i])).collect();
        let sheet = Cage { points, faces, ..Default::default() }.with_creases(&[[3, 10], [10, 17], [17, 24]], &[], 10.0).unwrap();
        let (flat, leaning) = (Vec3::Z, Vec3::new(-c, 0.0, -s));
        let bisector = (flat + leaning).normalized().unwrap();
        for distance in [2.0, -2.0] {
            for (i, step) in limit_steps(&sheet, distance).into_iter().enumerate() {
                let aim = match i % 7 {
                    0..=2 => flat * distance,
                    3 => bisector * 2.0 * distance,
                    _ => leaning * distance,
                };
                assert!(step.dist(aim) < 1e-5, "{distance}: step {step:?} at control {i}, aimed {aim:?}");
            }
        }
    }
    #[test]
    fn a_closed_box_beside_a_sheet_keeps_the_best_wall_it_reaches() {
        // A box of one face a side with one face cut loose as a sheet and the hole filled: the
        // closed box's limit map misses a mode (eigenvalue 0), so once a corner is moved its aims
        // can't all be met. Thicken still completes, its miss no larger than that of moving the
        // controls along their cage normals, and the controls stay near.
        let cube = Parameters { kind: "box".into(), segments: [1; 3], dimensions: [40.0; 3], ..Default::default() }.build().unwrap();
        let loose = cube.unweld(&[0]).unwrap();
        let used = |cage: &Cage, v: usize| cage.faces.iter().filter(|f| f.contains(&v)).count();
        let hole = loose.boundary_loops().unwrap().into_iter().find(|ring| used(&loose, ring[0]) > 1).unwrap();
        let filled = loose.fill_hole(hole[0]).unwrap();
        let corner = (0..filled.points.len()).find(|&v| used(&filled, v) == 3).unwrap();
        for shift in [Vec3::X, Vec3::new(5.0, 3.0, 2.0)] {
            let mut sheet = filled.clone();
            sheet.points[corner] += shift;
            let distance = 2.0;
            let n = sheet.points.len();
            let aims = sheet.limit_aims(distance).unwrap();
            let thick = sheet.thicken(distance, true).unwrap();
            // Main's offset: each control along the unit sum of its faces' vector areas.
            let mut plain = thick.clone();
            for v in 0..n {
                let area = sheet.faces.iter().filter(|f| f.contains(&v)).fold(Vec3::ZERO, |sum, f| {
                    let p = |k: usize| sheet.points[f[k]];
                    sum + (p(2) - p(0)).cross(p(3) - p(1))
                });
                plain.points[v + n] = sheet.points[v] + area.normalized().unwrap() * distance;
            }
            let miss = |cage: &Cage| {
                let limit = cage.limit_vertices().unwrap();
                (0..n).map(|i| (limit[i + n] - limit[i]).dist(aims[i])).fold(0.0_f64, f64::max)
            };
            let (kept, main) = (miss(&thick), miss(&plain));
            assert!(kept > 1e-5, "{shift:?}: the box met every aim ({kept}), so it does not stall");
            assert!(kept <= main, "{shift:?}: miss {kept} against {main} moving along the cage normals");
            for v in 0..n {
                let moved = thick.points[v + n].dist(sheet.points[v]);
                assert!(moved < 4.0 * distance, "{shift:?}: control {v} moved {moved}");
            }
        }
    }
    #[test]
    fn a_mirrored_curved_sheet_thickens_mirrored() {
        use super::super::symmetry::Symmetry;
        let mut sheet = Parameters { kind: "face".into(), dimensions: [60.0, 40.0, 1.0], segments: [6, 4, 1], ..Default::default() }.build().unwrap();
        for p in &mut sheet.points {
            *p = Vec3::new(p.x, p.y, 0.01 * p.x * p.x + 0.004 * p.y * p.y * p.y / 20.0);
        }
        let mirrored = Symmetry::new(&sheet, 0).unwrap();
        mirrored.validate(&sheet).unwrap();
        let thick = sheet.thicken(2.0, true).unwrap();
        Symmetry::new(&thick, 0).unwrap().validate(&thick).unwrap();
    }
    #[test]
    fn sharp_thickening_preserves_the_two_skins_and_duplicates_source_creases() {
        let cage = Parameters { kind: "face".into(), segments: [2; 3], dimensions: [10.0; 3], ..Default::default() }.build().unwrap();
        let sharp = cage.thicken(2.0, true).unwrap();
        let smooth = cage.thicken(2.0, false).unwrap();
        assert_eq!((sharp.points.len(), sharp.faces.len()), (18, 16));
        assert_eq!(sharp.edge_creases.len(), 16);
        assert!(sharp.edge_creases.iter().all(|c| c.sharpness == 10.0));
        assert!(sharp.boundary_loops().unwrap().is_empty());
        assert_eq!(sharp.limit_vertices().unwrap()[0].z, 0.0);
        assert!(smooth.limit_vertices().unwrap()[0].z > 0.0);
        let crease = cage.edges().unwrap()[0];
        let cage = cage.with_creases(&[crease], &[0], 1.5).unwrap();
        let thick = cage.thicken(-2.0, false).unwrap();
        assert_eq!(thick.edge_creases.len(), 3, "the crease, its copy and the wall's edge at the sharp point");
        assert_eq!(thick.vertex_creases.len(), 2);
        assert!(thick.edge_creases.iter().all(|c| c.sharpness == 1.5));
        assert_eq!(thick.limit_vertices().unwrap().iter().map(|p| p.z).fold(f64::INFINITY, f64::min), -2.0);
    }
    #[test]
    fn unequal_boundary_bridge_is_a_closed_quad_transition() {
        let a = Parameters { kind: "face".into(), segments: [1; 3], dimensions: [10.0; 3], ..Default::default() }.build().unwrap();
        let b = Parameters { kind: "face".into(), segments: [2; 3], dimensions: [10.0; 3], ..Default::default() }.build().unwrap();
        let offset = a.points.len();
        let mut cage = a.clone();
        for f in &mut cage.faces {
            f.reverse();
        }
        cage.points.extend(b.points.iter().map(|p| *p + cad_values::Vec3::Z * 4.0));
        cage.faces.extend(b.faces.iter().map(|f| f.iter().map(|v| v + offset).collect()));
        assert_eq!(cage.boundary_loops().unwrap().iter().map(Vec::len).collect::<Vec<_>>(), vec![4, 8]);
        let bridged = cage.bridge([0, offset]).unwrap();
        assert_eq!(bridged.faces.len(), 11);
        assert!(bridged.faces.iter().all(|f| f.len() == 4));
        assert!(bridged.boundary_loops().unwrap().is_empty());
        assert!(!bridged.surface(2).unwrap().mesh.triangles.is_empty());
    }

    /// Two open tubes on the Z axis: one from z = -10 up to its opening at z = 0 with the outline
    /// `low`, one from its opening at z = `gap` up to z = `gap` + 10 with the outline `high`. Both
    /// outlines run counter-clockwise seen from above. Points, each row in outline order: the far
    /// end of the lower tube, its opening, the upper tube's opening, its far end.
    fn tubes(low: &[[f64; 2]], high: &[[f64; 2]], gap: f64) -> Cage {
        let mut cage = Cage::default();
        for (outline, levels) in [(low, [-10.0, 0.0]), (high, [gap, gap + 10.0])] {
            let (first, n) = (cage.points.len(), outline.len());
            for z in levels {
                cage.points.extend(outline.iter().map(|&[x, y]| Vec3::new(x, y, z)));
            }
            cage.faces.extend((0..n).map(|i| vec![first + i, first + (i + 1) % n, first + n + (i + 1) % n, first + n + i]));
        }
        cage.validate().unwrap();
        cage
    }
    fn bridged(cage: &Cage, low: usize, segments: usize, offset: i64) -> Cage {
        cage.bridge_with([low, 2 * low], super::super::topology_tools::BridgeOptions { segments, offset, blend: 1.0 }).unwrap()
    }
    fn near(a: Vec3, b: Vec3) -> bool {
        a.dist(b) < 1e-12
    }
    const SQUARE: [[f64; 2]; 4] = [[5.0, 5.0], [-5.0, 5.0], [-5.0, -5.0], [5.0, -5.0]];
    /// 10 / sqrt(2) and 10 * sqrt(3) / 2: the points of an octagon, a hexagon and a dodecagon of radius 10.
    const H: f64 = 7.071_067_811_865_475_5;
    const S: f64 = 8.660_254_037_844_386;
    const DIAMOND: [[f64; 2]; 4] = [[10.0, 0.0], [0.0, 10.0], [-10.0, 0.0], [0.0, -10.0]];
    const HEXAGON: [[f64; 2]; 6] = [[10.0, 0.0], [5.0, S], [-5.0, S], [-10.0, 0.0], [-5.0, -S], [5.0, -S]];
    const OCTAGON: [[f64; 2]; 8] = [[10.0, 0.0], [H, H], [0.0, 10.0], [-H, H], [-10.0, 0.0], [-H, -H], [0.0, -10.0], [H, -H]];
    const DODECAGON: [[f64; 2]; 12] = [
        [10.0, 0.0],
        [S, 5.0],
        [5.0, S],
        [0.0, 10.0],
        [-5.0, S],
        [-S, 5.0],
        [-10.0, 0.0],
        [-S, -5.0],
        [-5.0, -S],
        [0.0, -10.0],
        [5.0, -S],
        [S, -5.0],
    ];

    /// One row of faces between equal openings, as Bridge was before it had options: the points
    /// stay, and each new quad joins two neighbours of one opening to the two above them.
    #[test]
    fn bridge_by_default_joins_equal_openings_point_to_point_with_one_row() {
        let cage = tubes(&SQUARE, &SQUARE, 6.0);
        // The lower opening is points 4..8 and runs 4, 7, 6, 5 (its faces' winding); the upper
        // is 8..12, each point above the one four lower. So 4 pairs with 8, 7 with 11, and so on.
        assert_eq!(cage.boundary_loops().unwrap()[1..3], [vec![4, 7, 6, 5], vec![8, 9, 10, 11]]);
        let joined = cage.bridge([4, 8]).unwrap();
        assert_eq!(joined, bridged(&cage, 4, 1, 0));
        assert_eq!(joined.points, cage.points);
        assert_eq!(joined.faces[..8], cage.faces[..]);
        assert_eq!(joined.faces[8..], [vec![7, 4, 8, 11], vec![6, 7, 11, 10], vec![5, 6, 10, 9], vec![4, 5, 9, 8]]);
        // The two far ends stay open.
        assert_eq!(joined.boundary_loops().unwrap(), [vec![0, 1, 2, 3], vec![12, 15, 14, 13]]);
        // Either opening may be named first, by any of its points: the same faces, each starting
        // at another corner ([9, 8, 4, 5] for [4, 5, 9, 8]).
        let other = cage.bridge([10, 6]).unwrap();
        assert_eq!(other.faces[8..], [vec![9, 8, 4, 5], vec![10, 9, 5, 6], vec![11, 10, 6, 7], vec![8, 11, 7, 4]]);
        assert_eq!(face_cycles(&other), face_cycles(&joined));
    }

    #[test]
    fn bridge_segments_add_rings_on_curves_that_leave_along_the_walls() {
        // Equal tubes in line: the walls reach both openings along Z, so the strands are straight
        // and three rows of faces put rings at a third and two thirds of the 6 mm gap.
        let cage = tubes(&SQUARE, &SQUARE, 6.0);
        let joined = bridged(&cage, 4, 3, 0);
        assert_eq!((joined.points.len(), joined.faces.len()), (24, 20));
        assert_eq!(joined.points[..16], cage.points[..]);
        // A ring has its points in the order of the lower opening, 4, 7, 6, 5: corners 0, 3, 2, 1.
        for (ring, z) in [(16, 2.0), (20, 4.0)] {
            for (place, corner) in [0, 3, 2, 1].into_iter().enumerate() {
                let [x, y] = SQUARE[corner];
                assert!(near(joined.points[ring + place], Vec3::new(x, y, z)), "{ring} {place}");
            }
        }
        let rows = [
            [vec![7, 4, 16, 17], vec![6, 7, 17, 18], vec![5, 6, 18, 19], vec![4, 5, 19, 16]],
            [vec![17, 16, 20, 21], vec![18, 17, 21, 22], vec![19, 18, 22, 23], vec![16, 19, 23, 20]],
            [vec![21, 20, 8, 11], vec![22, 21, 11, 10], vec![23, 22, 10, 9], vec![20, 23, 9, 8]],
        ];
        assert_eq!(joined.faces[8..], rows.concat());
        assert_eq!(joined.boundary_loops().unwrap().len(), 2);
        // A wider upper tube (16 mm): the strand from (5, 5, 0) to (8, 8, 6) is sqrt(54) long and
        // leaves and arrives along +Z with tangents of that length. At t = 1/3 the curve is
        // start + 7/27 * (3, 3, 6) + 2/27 * (0, 0, sqrt(54)), at t = 2/3 it is
        // start + 20/27 * (3, 3, 6) - 2/27 * (0, 0, sqrt(54)): the rings lie further along the
        // walls' direction than the straight line's (5.78, 5.78, 1.56) and (7.22, 7.22, 4.44).
        let wide = [[8.0, 8.0], [-8.0, 8.0], [-8.0, -8.0], [8.0, -8.0]];
        let flared = bridged(&tubes(&SQUARE, &wide, 6.0), 4, 3, 0);
        assert_eq!(flared.faces, joined.faces);
        let lift = 2.0 / 27.0 * 54.0_f64.sqrt();
        for (ring, out, z) in [(16, 5.0 + 7.0 / 9.0, 14.0 / 9.0 + lift), (20, 5.0 + 20.0 / 9.0, 40.0 / 9.0 - lift)] {
            for (place, corner) in [0, 3, 2, 1].into_iter().enumerate() {
                let [x, y] = SQUARE[corner];
                let want = Vec3::new(x.signum() * out, y.signum() * out, z);
                assert!(near(flared.points[ring + place], want), "{ring} {place} {:?}", flared.points[ring + place]);
            }
        }
        assert!((flared.points[16].z - 2.099_886_609_507_373).abs() < 1e-12 && (flared.points[20].z - 3.900_113_390_492_627).abs() < 1e-12);
        // Blend 0 puts the rings on the straight lines, a third and two thirds of (3, 3, 6) on.
        // Blend 1/2 takes each tangent half from the line and half from the wall:
        // t = 1/3 is start + 8/27 * (3, 3, 6) + 1/27 * (0, 0, sqrt(54)),
        // t = 2/3 is start + 19/27 * (3, 3, 6) - 1/27 * (0, 0, sqrt(54)).
        let lift = 54.0_f64.sqrt() / 27.0;
        for (blend, rings) in [(0.0, [(6.0, 2.0), (7.0, 4.0)]), (0.5, [(5.0 + 8.0 / 9.0, 16.0 / 9.0 + lift), (5.0 + 19.0 / 9.0, 38.0 / 9.0 - lift)])]
        {
            let options = super::super::topology_tools::BridgeOptions { segments: 3, offset: 0, blend };
            let flared = tubes(&SQUARE, &wide, 6.0).bridge_with([4, 8], options).unwrap();
            assert_eq!(flared.faces, joined.faces);
            for (ring, (out, z)) in rings.into_iter().enumerate() {
                let got = flared.points[16 + 4 * ring];
                assert!(near(got, Vec3::new(out, out, z)), "{blend} {ring} {got:?}");
            }
        }
        // With one row there is no ring, so the blend changes nothing.
        let straight = super::super::topology_tools::BridgeOptions { blend: 0.0, ..Default::default() };
        assert_eq!(cage.bridge_with([4, 8], straight).unwrap(), cage.bridge([4, 8]).unwrap());
    }

    #[test]
    fn bridge_offset_turns_the_pairing_by_whole_points() {
        let cage = tubes(&SQUARE, &SQUARE, 6.0);
        let new_faces = |offset: i64| bridged(&cage, 4, 1, offset).faces[8..].to_vec();
        // One point on along the lower opening's direction 4, 7, 6, 5: point 4 pairs with 11.
        assert_eq!(new_faces(1), [vec![7, 4, 11, 10], vec![6, 7, 10, 9], vec![5, 6, 9, 8], vec![4, 5, 8, 11]]);
        // One point back: point 4 pairs with 9.
        assert_eq!(new_faces(-1), [vec![7, 4, 9, 8], vec![6, 7, 8, 11], vec![5, 6, 11, 10], vec![4, 5, 10, 9]]);
        // A whole turn is no turn, and any whole number is taken.
        assert_eq!(new_faces(4), new_faces(0));
        assert_eq!(new_faces(-7), new_faces(1));
        assert_eq!(new_faces(i64::MIN), new_faces(0));
        assert_eq!(new_faces(i64::MAX), new_faces(3));
        // Twisted by one point, each strand runs from a corner to the next corner 6 mm higher and
        // leaves and arrives along +Z with equal tangents, so its middle is the middle of that
        // line: the ring of two rows of faces is the midpoints of the square's sides at z = 3.
        let twisted = bridged(&cage, 4, 2, 1);
        assert_eq!((twisted.points.len(), twisted.faces.len()), (20, 16));
        for (id, want) in [(16, [5.0, 0.0]), (17, [0.0, -5.0]), (18, [-5.0, 0.0]), (19, [0.0, 5.0])] {
            assert!(near(twisted.points[id], Vec3::new(want[0], want[1], 3.0)), "{id} {:?}", twisted.points[id]);
        }
        let rows = [
            [vec![7, 4, 16, 17], vec![6, 7, 17, 18], vec![5, 6, 18, 19], vec![4, 5, 19, 16]],
            [vec![17, 16, 11, 10], vec![18, 17, 10, 9], vec![19, 18, 9, 8], vec![16, 19, 8, 11]],
        ];
        assert_eq!(twisted.faces[8..], rows.concat());
    }

    #[test]
    fn bridge_joins_eight_and_twelve_points_with_two_quads_of_three_corners_on_the_twelve() {
        // An octagon below (opening: points 8..16, running 8, 15, 14, ..., at 0, -45, -90, ...
        // degrees) and a dodecagon above (16..28; paired it runs 16, 27, 26, ..., at 0, -30,
        // -60, ... degrees). Ten quads: eight join an edge of each, and at -90 and -270 degrees
        // (points 14 and 10) one quad takes two edges of the dodecagon.
        let cage = tubes(&OCTAGON, &DODECAGON, 6.0);
        assert_eq!(cage.boundary_loops().unwrap().iter().map(Vec::len).collect::<Vec<_>>(), [8, 8, 12, 12]);
        let joined = bridged(&cage, 8, 1, 0);
        assert_eq!(joined.points, cage.points);
        let row = [
            vec![15, 8, 16, 27],
            vec![14, 15, 27, 26],
            vec![14, 26, 25, 24],
            vec![13, 14, 24, 23],
            vec![12, 13, 23, 22],
            vec![11, 12, 22, 21],
            vec![10, 11, 21, 20],
            vec![10, 20, 19, 18],
            vec![9, 10, 18, 17],
            vec![8, 9, 17, 16],
        ];
        assert_eq!(joined.faces[20..], row);
        assert_eq!(joined.boundary_loops().unwrap().len(), 2);
        // Two rows of faces: the ring has the octagon's eight points, eight ordinary quads join it
        // to the octagon and the same ten join it to the dodecagon.
        let two = bridged(&cage, 8, 2, 0);
        assert_eq!((two.points.len(), two.faces.len()), (48, 38));
        assert!(two.faces.iter().all(|f| f.len() == 4));
        let first: Vec<Vec<usize>> = (0..8).map(|i| vec![8 + (7 - i), 8 + (8 - i) % 8, 40 + i, 40 + (i + 1) % 8]).collect();
        assert_eq!(two.faces[20..28], first);
        let ring = |id: usize| if (8..16).contains(&id) { 40 + (16 - id) % 8 } else { id };
        let second: Vec<Vec<usize>> = row.iter().map(|face| face.iter().map(|&id| ring(id)).collect()).collect();
        assert_eq!(two.faces[28..], second);
        // Each ring point is the middle of its strand (both tangents along +Z): from the octagon's
        // point to the dodecagon's point it shares an edge with, or at -90 and -270 degrees to the
        // middle one of the three its two quads reach.
        let (x, y) = ((H + S) / 2.0, (H + 5.0) / 2.0);
        let want = [[10.0, 0.0], [x, -y], [0.0, -10.0], [-x, -y], [-10.0, 0.0], [-x, y], [0.0, 10.0], [x, y]];
        for (place, [x, y]) in want.into_iter().enumerate() {
            assert!(near(two.points[40 + place], Vec3::new(x, y, 3.0)), "{place} {:?}", two.points[40 + place]);
        }
    }

    #[test]
    fn bridge_joins_four_and_six_points_whichever_opening_has_more() {
        // A square on its corner below (opening 4..8, running 4, 7, 6, 5 at 0, -90, -180, -270
        // degrees), a hexagon above (8..14; paired 8, 13, 12, 11, 10, 9 at 0, -60, ... degrees).
        // Five quads; the one at -180 degrees (point 6) takes two edges of the hexagon.
        let cage = tubes(&DIAMOND, &HEXAGON, 6.0);
        let joined = bridged(&cage, 4, 1, 0);
        assert_eq!(joined.faces[10..], [vec![7, 4, 8, 13], vec![6, 7, 13, 12], vec![6, 12, 11, 10], vec![5, 6, 10, 9], vec![4, 5, 9, 8]]);
        assert_eq!(joined.boundary_loops().unwrap().len(), 2);
        // The hexagon below (opening 6..12, running 6, 11, 10, 9, 8, 7) and the square above
        // (12..16; paired 12, 15, 14, 13): the second quad takes two edges of the hexagon.
        let cage = tubes(&HEXAGON, &DIAMOND, 6.0);
        let joined = bridged(&cage, 6, 1, 0);
        let row = [vec![11, 6, 12, 15], vec![9, 10, 11, 15], vec![8, 9, 15, 14], vec![7, 8, 14, 13], vec![6, 7, 13, 12]];
        assert_eq!(joined.faces[10..], row);
        // Two rows: the ring has the square's four points (20..24) and takes the hexagon's row.
        let two = bridged(&cage, 6, 2, 0);
        assert_eq!((two.points.len(), two.faces.len()), (24, 19));
        let ring = |id: usize| if (12..16).contains(&id) { 20 + (16 - id) % 4 } else { id };
        let first: Vec<Vec<usize>> = row.iter().map(|face| face.iter().map(|&id| ring(id)).collect()).collect();
        assert_eq!(two.faces[10..15], first);
        assert_eq!(two.faces[15..], [vec![21, 20, 12, 15], vec![22, 21, 15, 14], vec![23, 22, 14, 13], vec![20, 23, 13, 12]]);
        // The strands end at the square's points 12, 15, 14, 13 and start at the hexagon's points
        // 6, 10, 8 and 7: the point each shares an edge with, and for 15 the middle one of 11, 10, 9.
        let want = [[10.0, 0.0], [-2.5, -(S + 10.0) / 2.0], [-7.5, S / 2.0], [2.5, (S + 10.0) / 2.0]];
        for (place, [x, y]) in want.into_iter().enumerate() {
            assert!(near(two.points[20 + place], Vec3::new(x, y, 3.0)), "{place} {:?}", two.points[20 + place]);
        }
    }

    /// Every pair of counts Bridge takes gives one row of quads that uses each edge of both rings
    /// once, and a strand for every point of the smaller ring.
    #[test]
    fn bridge_rows_are_quads_for_every_pair_of_counts() {
        use super::super::topology_tools::{Sides, bridge_cells, bridge_strands};
        for first in 3..=48_usize {
            for second in (3..=48_usize).filter(|second| (first + second) % 2 == 0) {
                let cells = bridge_cells(first, second);
                assert_eq!(cells.len(), (first + second) / 2, "{first} {second}");
                assert_eq!((cells[0][0], cells[cells.len() - 1][1]), ([0, 0], [first, second]));
                let (mut wide, mut most) = (0, std::collections::BTreeMap::new());
                for pair in cells.windows(2) {
                    assert_eq!(pair[0][1], pair[1][0], "{first} {second}");
                }
                for [[i, j], [next_i, next_j]] in cells {
                    // Two steps: one along each ring, or both along the longer one.
                    match (next_i - i, next_j - j) {
                        (1, 1) => {}
                        (2, 0) if first > second => *most.entry(j).or_insert(0) += 1,
                        (0, 2) if second > first => *most.entry(i).or_insert(0) += 1,
                        steps => panic!("{first} {second}: {steps:?}"),
                    }
                    wide += usize::from(next_i - i != 1);
                }
                assert_eq!(wide, first.abs_diff(second) / 2, "{first} {second}");
                // Up to three times the points, no point of the smaller ring has two such quads.
                if first.max(second) <= 3 * first.min(second) {
                    assert!(most.values().all(|&count| count == 1), "{first} {second}");
                }
                let strands = bridge_strands(first, second, Sides::Rings).unwrap();
                assert_eq!(strands.len(), first.min(second));
                let (own, other): (Vec<usize>, Vec<usize>) = strands.iter().map(|&[i, j]| if first <= second { (i, j) } else { (j, i) }).unzip();
                assert_eq!(own, (0..first.min(second)).collect::<Vec<_>>(), "{first} {second}");
                assert!(other.windows(2).all(|pair| pair[0] < pair[1]) && other.iter().all(|&id| id < first.max(second)), "{first} {second}");
            }
        }
        assert_eq!(bridge_strands(4, 4, Sides::Rings).unwrap(), [[0, 0], [1, 1], [2, 2], [3, 3]]);
        assert_eq!(bridge_strands(4, 6, Sides::Rings).unwrap(), [[0, 0], [1, 1], [2, 3], [3, 5]]);
        assert_eq!(bridge_strands(6, 4, Sides::Rings).unwrap(), [[0, 0], [2, 1], [4, 2], [5, 3]]);
        assert_eq!(bridge_strands(8, 12, Sides::Rings).unwrap(), [[0, 0], [1, 1], [2, 3], [3, 5], [4, 6], [5, 7], [6, 9], [7, 11]]);
    }

    /// The same between two runs of edges, whose cells also lie the same from either end wherever
    /// they can: one cell of three corners among an even number of cells has no middle to lie in.
    #[test]
    fn bridge_rows_between_runs_are_the_same_from_both_ends() {
        use super::super::topology_tools::{Sides, bridge_rows, bridge_strands};
        for first in 1..=40_usize {
            for second in (1..=40_usize).filter(|second| (first + second) % 2 == 0) {
                let (a, b): (Vec<_>, Vec<_>) = ((0..=first).collect(), (100..=100 + second).collect());
                let (_, faces) = bridge_rows(&a, &b, Sides::Runs, 1, 0).unwrap();
                assert_eq!(faces.len(), (first + second) / 2);
                // Every edge of both runs is a side of one face, and so are the two at the ends.
                let mut sides: Vec<_> = faces.iter().flat_map(|face| (0..4).map(|k| super::key(face[k], face[(k + 1) % 4]))).collect();
                sides.sort_unstable();
                let once: Vec<_> = sides.iter().copied().filter(|side| sides.iter().filter(|other| *other == side).count() == 1).collect();
                let mut rim: Vec<_> =
                    (0..first).map(|i| (i, i + 1)).chain((100..100 + second).map(|j| (j, j + 1))).chain([(0, 100), (first, 100 + second)]).collect();
                rim.sort_unstable();
                assert_eq!(once, rim, "{first} {second}");
                let turned = |faces: &[Vec<usize>]| -> std::collections::BTreeSet<Vec<usize>> {
                    faces
                        .iter()
                        .map(|face| {
                            let mut face: Vec<_> = face.iter().map(|&id| if id < 100 { first - id } else { 200 + second - id }).collect();
                            face.sort_unstable();
                            face
                        })
                        .collect()
                };
                let sorted: std::collections::BTreeSet<Vec<usize>> = faces
                    .iter()
                    .map(|face| {
                        let mut face = face.clone();
                        face.sort_unstable();
                        face
                    })
                    .collect();
                let odd = (first.abs_diff(second) / 2) % 2 == 1 && faces.len() % 2 == 0;
                assert_eq!(turned(&faces) == sorted, !odd, "{first} {second}");
                let strands = bridge_strands(first + 1, second + 1, Sides::Runs).unwrap();
                assert_eq!((strands.len(), strands[0], strands[strands.len() - 1]), (first.min(second) + 1, [0, 0], [first, second]));
                assert!(strands.windows(2).all(|pair| pair[0][0] < pair[1][0] && pair[0][1] < pair[1][1]), "{first} {second} {strands:?}");
            }
        }
    }

    #[test]
    fn bridge_keeps_creases_and_refuses_odd_counts_and_bad_segments() {
        use super::super::topology_tools::{BridgeOptions, MAX_BRIDGE_SEGMENTS};
        // Creases on both openings and beside them stay where they are, with their sharpness;
        // the rings and the new edges get none.
        let cage = tubes(&OCTAGON, &DODECAGON, 6.0)
            .with_creases(&[[8, 9], [9, 10], [16, 17], [0, 8]], &[12, 20], 2.5)
            .unwrap()
            .with_creases(&[[26, 27]], &[], 7.0)
            .unwrap();
        let joined = bridged(&cage, 8, 3, 1);
        assert_eq!(sorted_creases(&joined), sorted_creases(&cage));
        assert_eq!(joined.edge_creases.len(), 5);
        assert_eq!(joined.vertex_creases, cage.vertex_creases);
        assert_eq!(joined.points[..40], cage.points[..]);
        // Four and five points: one face could not have four sides.
        let pentagon = [[10.0, 0.0], [3.0, 9.5], [-8.0, 6.0], [-8.0, -6.0], [3.0, -9.5]];
        let odd = tubes(&DIAMOND, &pentagon, 6.0);
        assert_eq!(
            refusal(odd.bridge([4, 8])),
            "these openings have 4 and 5 points; Bridge needs both counts even or both odd, so that every new face has four sides. Add a point to one of them or delete one first"
        );
        // Five and five are fine.
        assert_eq!(tubes(&pentagon, &pentagon, 6.0).bridge([5, 10]).unwrap().faces.len(), 15);
        let cage = tubes(&SQUARE, &SQUARE, 6.0);
        for segments in [0, MAX_BRIDGE_SEGMENTS + 1, usize::MAX] {
            let options = BridgeOptions { segments, ..Default::default() };
            assert_eq!(refusal(cage.bridge_with([4, 8], options)), format!("Bridge takes 1 to 64 segments, not {segments}"));
        }
        for (blend, named) in [(-0.5, "-0.5"), (1.25, "1.25"), (f64::NAN, "NaN"), (f64::INFINITY, "inf")] {
            let options = BridgeOptions { segments: 2, blend, ..Default::default() };
            assert_eq!(refusal(cage.bridge_with([4, 8], options)), format!("Bridge takes a blend from 0 to 1, not {named}"));
        }
        // 64 rows of faces: 63 rings of four points.
        let most = bridged(&cage, 4, MAX_BRIDGE_SEGMENTS, 0);
        assert_eq!((most.points.len(), most.faces.len()), (16 + 63 * 4, 8 + 64 * 4));
        assert!(near(most.points[16 + 31 * 4], Vec3::new(5.0, 5.0, 3.0)));
        // Two points of one opening, and a point that is on none.
        assert!(cage.bridge([4, 5]).is_err());
        assert!(cage.bridge([4, 99]).is_err());
    }
    use super::*;
    #[test]
    fn edits_preserve_manifold_orientation_and_undo_source() {
        let c = Parameters { segments: [1; 3], ..Default::default() }.build().unwrap();
        let raised = c.extrude_faces(&[0], Vec3::Z * 5.0).unwrap();
        assert_eq!(raised.faces.len(), 10);
        assert!(raised.boundary_loops().unwrap().is_empty());
        let hole = c.delete_faces(&[0]).unwrap();
        assert_eq!(hole.boundary_loops().unwrap().len(), 1);
        let filled = hole.fill_hole(hole.boundary_loops().unwrap()[0][0]).unwrap();
        assert!(filled.boundary_loops().unwrap().is_empty());
        let dissolved = c.dissolve_edge(c.edges().unwrap()[0]).unwrap();
        assert_eq!(dissolved.faces.len(), 5);
        assert_eq!(dissolved.faces.iter().map(Vec::len).max(), Some(6));
        assert!(!dissolved.mesh(2).unwrap().triangles.is_empty());
        let detached = c.unweld(&[0]).unwrap();
        assert_eq!(detached.boundary_loops().unwrap().len(), 2);
        let rings = detached.boundary_loops().unwrap();
        let joined = detached.bridge([rings[0][0], rings[1][0]]).unwrap();
        assert!(joined.boundary_loops().unwrap().is_empty());
        let plane = Parameters { kind: "face".into(), segments: [1; 3], ..Default::default() }.build().unwrap();
        let thick = plane.thicken(2.0, false).unwrap();
        assert_eq!(thick.faces.len(), 6);
        assert!(thick.boundary_loops().unwrap().is_empty());
        let extruded = plane.extrude_edges(&[plane.edges().unwrap()[0]], Vec3::Z * 5.0).unwrap();
        assert_eq!(extruded.faces.len(), 2);
        assert_eq!(c.faces.len(), 6);
        assert!(c.extrude_faces(&[999], Vec3::Z).is_err());
    }

    /// The edges of `cage` whose two ends both pass `on`.
    fn edges_where(cage: &Cage, on: impl Fn(Vec3) -> bool) -> Vec<[usize; 2]> {
        cage.edges().unwrap().into_iter().filter(|e| e.iter().all(|&v| on(cage.points[v]))).collect()
    }
    /// Faces as point positions, each turned to start at its smallest point, then sorted.
    fn face_cycles(cage: &Cage) -> Vec<Vec<[u64; 3]>> {
        let mut cycles: Vec<Vec<[u64; 3]>> = cage
            .faces
            .iter()
            .map(|f| {
                let mut cycle: Vec<_> = f.iter().map(|&v| [cage.points[v].x, cage.points[v].y, cage.points[v].z].map(f64::to_bits)).collect();
                let first = (0..cycle.len()).min_by_key(|&i| cycle[i]).unwrap();
                cycle.rotate_left(first);
                cycle
            })
            .collect();
        cycles.sort();
        cycles
    }
    fn sorted_creases(cage: &Cage) -> Vec<((usize, usize), u64)> {
        let mut creases: Vec<_> = cage.edge_creases.iter().map(|c| (key(c.edge[0], c.edge[1]), c.sharpness.to_bits())).collect();
        creases.sort();
        creases
    }
    fn refusal(result: Result<Cage>) -> String {
        result.unwrap_err().0
    }
    /// What Delete Points says when `points` hold every corner of a face and other edges at them stay.
    fn enclosed(cage: &Cage, points: &[usize]) -> String {
        let face = cage.faces.iter().find(|f| f.iter().all(|v| points.contains(v))).unwrap();
        format!(
            "points {}, {}, {} and {} are the corners of one face, so all its edges would go while others at these points stay; pick those other edges too, or one loop at a time",
            face[0], face[1], face[2], face[3]
        )
    }
    /// Delete Points as the command runs it, with `edges` picked as well.
    fn delete_points(cage: &Cage, edges: &[[usize; 2]], points: &[usize]) -> Result<Cage> {
        cage.delete_edges(&cage.with_edges_between(edges, points), points)
    }

    #[test]
    fn deleting_a_box_middle_loop_or_its_points_gives_the_one_segment_box() {
        let source = Parameters { segments: [2, 1, 1], ..Default::default() }.build().unwrap();
        assert_eq!((source.points.len(), source.faces.len()), (12, 10));
        let middle = edges_where(&source, |p| p.x == 0.0);
        assert_eq!(middle.len(), 4);
        let result = source.delete_edges(&middle, &[]).unwrap();
        assert_eq!((result.points.len(), result.faces.len()), (8, 6));
        assert!(result.faces.iter().all(|f| f.len() == 4));
        // The other points keep their exact positions and their order.
        let kept: Vec<_> = source.points.iter().copied().filter(|p| p.x != 0.0).collect();
        assert_eq!(result.points, kept);
        let one = Parameters { segments: [1, 1, 1], ..Default::default() }.build().unwrap();
        assert_eq!(face_cycles(&result), face_cycles(&one), "the same faces, with the same winding");
        let points: Vec<_> = (0..source.points.len()).filter(|&v| source.points[v].x == 0.0).collect();
        assert_eq!(source.with_edges_between(&[], &points), middle);
        assert_eq!(delete_points(&source, &[], &points).unwrap(), result);
        assert_eq!(delete_points(&source, &middle, &points).unwrap(), result, "each edge goes once");
        // One end by its four points and the four edges that lead away from them: the box becomes shorter.
        let end: Vec<_> = (0..source.points.len()).filter(|&v| source.points[v].x == -20.0).collect();
        let away: Vec<_> = source.edges().unwrap().into_iter().filter(|e| end.contains(&e[0]) != end.contains(&e[1])).collect();
        assert_eq!((end.len(), away.len()), (4, 4));
        let shorter = delete_points(&source, &away, &end).unwrap();
        assert_eq!(shorter.points, source.points.iter().copied().filter(|p| p.x != -20.0).collect::<Vec<_>>());
        assert_eq!((shorter.faces.len(), shorter.boundary_loops().unwrap().len()), (6, 0));
        assert_eq!(refusal(delete_points(&source, &[], &end)), enclosed(&source, &end), "the four points alone");
    }

    #[test]
    fn deleting_the_loop_insert_edge_ring_added_gives_back_the_cage() {
        let plain = Parameters { segments: [2, 2, 1], dimensions: [30.0, 20.0, 10.0], ..Default::default() }.build().unwrap();
        let seed = plain.edges().unwrap()[0];
        let far = *plain.edges().unwrap().iter().find(|e| !e.iter().any(|v| seed.contains(v))).unwrap();
        let source = plain.with_creases(&[seed], &[seed[0]], 2.5).unwrap().with_creases(&[far], &[], 1.0).unwrap();
        for fraction in [0.3, 0.5] {
            let (inserted, seams) = source.insert_edge_ring(seed, fraction).unwrap();
            assert!(inserted.points.len() > source.points.len() && inserted.vertex_creases.len() > 1, "{fraction}");
            let added: Vec<_> = (source.points.len()..inserted.points.len()).collect();
            for back in [inserted.delete_edges(&seams, &[]).unwrap(), delete_points(&inserted, &[], &added).unwrap()] {
                assert_eq!(back.points, source.points, "{fraction}");
                assert_eq!(back.faces.len(), source.faces.len());
                for (face, original) in back.faces.iter().zip(&source.faces) {
                    assert!((0..face.len()).any(|turn| face.iter().cycle().skip(turn).take(face.len()).eq(original.iter())), "{face:?} {original:?}");
                }
                assert_eq!(sorted_creases(&back), sorted_creases(&source), "{fraction}");
                assert_eq!(back.vertex_creases, source.vertex_creases, "{fraction}");
            }
        }
    }

    #[test]
    fn an_open_strip_takes_its_rim_points_with_it() {
        let strip = Parameters { kind: "face".into(), segments: [2, 1, 1], ..Default::default() }.build().unwrap();
        assert_eq!((strip.points.len(), strip.faces.len()), (6, 2));
        let seam = edges_where(&strip, |p| p.x == 0.0);
        assert_eq!(seam.len(), 1);
        let result = strip.delete_edges(&seam, &[]).unwrap();
        assert_eq!((result.points.len(), result.faces.len()), (4, 1));
        assert_eq!(result.points, strip.points.iter().copied().filter(|p| p.x != 0.0).collect::<Vec<_>>());
        assert_eq!(result.boundary_loops().unwrap()[0].len(), 4);
        // Every inner edge of a 2 × 2 plane: the centre point goes with its last edge.
        let plane = Parameters { kind: "face".into(), segments: [2, 2, 1], ..Default::default() }.build().unwrap();
        let rim: BTreeSet<_> = plane.boundary_loops().unwrap().concat().into_iter().collect();
        let centre = (0..plane.points.len()).find(|v| !rim.contains(v)).unwrap();
        let spokes: Vec<_> = plane.edges().unwrap().into_iter().filter(|e| e.contains(&centre)).collect();
        let one = Parameters { kind: "face".into(), segments: [1, 1, 1], ..Default::default() }.build().unwrap();
        let result = plane.delete_edges(&spokes, &[]).unwrap();
        assert_eq!(face_cycles(&result), face_cycles(&one));
        // By points: the centre is joined to four others, which is a crossing, not two neighbouring loops.
        let mut points: Vec<_> = spokes.iter().flatten().copied().collect();
        points.sort_unstable();
        points.dedup();
        assert_eq!(delete_points(&plane, &[], &points).unwrap(), result);
    }

    #[test]
    fn a_joined_edge_keeps_the_larger_sharpness_of_its_halves() {
        let source = Parameters { segments: [2, 1, 1], ..Default::default() }.build().unwrap();
        let at = |x: f64, y: f64, z: f64| source.points.iter().position(|&p| p == Vec3::new(x, y, z)).unwrap();
        let (a, m, b) = (at(-20.0, -20.0, 20.0), at(0.0, -20.0, 20.0), at(20.0, -20.0, 20.0));
        let (c, n, d) = (at(-20.0, 20.0, -20.0), at(0.0, 20.0, -20.0), at(20.0, 20.0, -20.0));
        let marked = source
            .with_creases(&[[a, m]], &[a], 1.5)
            .unwrap()
            .with_creases(&[[m, b]], &[m], 3.0)
            .unwrap()
            .with_creases(&[[n, d]], &[], 2.0)
            .unwrap()
            .with_creases(&[[c, n]], &[], 0.0)
            .unwrap();
        let result = marked.delete_edges(&edges_where(&source, |p| p.x == 0.0), &[]).unwrap();
        let id = |v: usize| result.points.iter().position(|&p| p == source.points[v]).unwrap();
        let mut expected = vec![(key(id(a), id(b)), 3.0_f64.to_bits()), (key(id(c), id(d)), 2.0_f64.to_bits())];
        expected.sort();
        assert_eq!(sorted_creases(&result), expected);
        assert_eq!(result.vertex_creases, vec![super::super::VertexCrease { vertex: id(a), sharpness: 1.5 }], "the removed point's crease goes");
    }

    #[test]
    fn delete_edges_refuses_what_would_not_leave_quads() {
        let plane = Parameters { kind: "face".into(), segments: [3, 3, 1], ..Default::default() }.build().unwrap();
        let rim: BTreeSet<_> = plane.boundary_loops().unwrap().concat().into_iter().collect();
        let inner = *plane.edges().unwrap().iter().find(|e| e.iter().all(|v| !rim.contains(v))).unwrap();
        let outer = *plane.edges().unwrap().iter().find(|e| e.iter().all(|v| rim.contains(v))).unwrap();
        assert_eq!(refusal(plane.delete_edges(&[], &[])), "select edges or points to delete");
        // A triangle that the deletion does not touch stays as it is.
        let mut beside = Parameters { kind: "box".into(), segments: [2, 1, 1], ..Default::default() }.build().unwrap();
        let middle = edges_where(&beside, |p| p.x == 0.0);
        let n = beside.points.len();
        beside.points.extend([Vec3::X * 500.0, Vec3::X * 510.0, Vec3::X * 500.0 + Vec3::Y * 10.0]);
        beside.faces.push(vec![n, n + 1, n + 2]);
        let left = beside.delete_edges(&middle, &[]).unwrap();
        assert_eq!((left.faces.len(), left.faces.iter().filter(|f| f.len() == 3).count()), (7, 1));
        for (edges, points) in [
            (vec![[usize::MAX, 0]], vec![]),
            (vec![[inner[0], inner[0]]], vec![]),
            (vec![inner, [inner[1], inner[0]]], vec![]),
            (vec![], vec![plane.points.len()]),
            (vec![], vec![inner[0], inner[0]]),
        ] {
            assert_eq!(refusal(plane.delete_edges(&edges, &points)), "select distinct existing cage edges and points", "{edges:?} {points:?}");
        }
        let open = format!(
            "edge {}-{} is on the Form's open boundary and has no second face to merge with; delete its face with Delete Faces",
            outer[0], outer[1]
        );
        assert_eq!(refusal(plane.delete_edges(&[outer], &[])), open);
        assert_eq!(refusal(plane.delete_edges(&[outer], &outer)), open);
        // Between two points with four edges each: both stay, and the two quads become a hexagon.
        let message = refusal(plane.delete_edges(&[inner], &[]));
        assert!(message.starts_with("this would leave a face with 6 sides at points "), "{message}");
        for (edges, points, kept) in [(vec![], vec![inner[0]], 4), (vec![inner], inner.to_vec(), 3)] {
            let expected = format!("point {} would keep {kept} of its edges; a point can go only when two or none stay", inner[0]);
            assert_eq!(refusal(plane.delete_edges(&edges, &points)), expected);
        }
        // A corner point of a sheet, by hand; a ridge of a box, whose ends are corners with three edges.
        let quad = Cage { points: vec![Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y], faces: vec![vec![0, 1, 2, 3]], ..Default::default() };
        assert_eq!(
            refusal(quad.delete_edges(&[], &[0])),
            "this would leave a face with 3 sides at points 1, 2 and 3; every changed face must end with four sides"
        );
        // Its four points: no other edge stays at them, so the open boundary is the reason. And the corners of
        // the middle face without its edges, as a mirrored pick can have them: the points are the reason.
        assert!(refusal(delete_points(&quad, &[], &[0, 1, 2, 3])).starts_with("edge 0-1 is on the Form's open boundary "));
        let centre: Vec<_> = (0..plane.points.len()).filter(|v| !rim.contains(v)).collect();
        let expected = format!("point {} would keep 4 of its edges; a point can go only when two or none stay", centre[0]);
        assert_eq!(refusal(plane.delete_edges(&[], &centre)), expected);
        let boxed = Parameters::default().build().unwrap();
        let ridge = edges_where(&boxed, |p| p.y == -20.0 && p.z == 20.0);
        assert_eq!(ridge.len(), 2);
        let message = refusal(boxed.delete_edges(&ridge, &[]));
        assert!(message.starts_with("this would leave a face with 3 sides at points "), "{message}");
        // Only the middle loop of the box stays: the face on each side of it would have no corner.
        let only: Vec<_> = boxed.edges().unwrap().into_iter().filter(|e| !e.iter().all(|&v| boxed.points[v].x == 0.0)).collect();
        let message = refusal(boxed.delete_edges(&only, &[]));
        assert!(message.starts_with("this would leave a face with 0 sides at points "), "{message}");
        assert_eq!(named(&(0..10).collect::<Vec<_>>()), "points 0, 1, 2, 3, 4, 5, 6, 7 and 2 more");
        // The edges between the eight outer faces: they would join into a ring around the middle face.
        let spokes = plane.edges().unwrap().into_iter().filter(|e| rim.contains(&e[0]) != rim.contains(&e[1])).collect::<Vec<_>>();
        assert_eq!(spokes.len(), 8);
        assert_eq!(
            refusal(plane.delete_edges(&spokes, &[])),
            "the faces joined across these edges would surround another face or an opening; delete fewer edges"
        );
        // Seven faces of a 4 × 4 plane joined in a chain whose ends touch only at one corner.
        let wide = Parameters { kind: "face".into(), segments: [4, 4, 1], ..Default::default() }.build().unwrap();
        let mut lines: [Vec<f64>; 2] = [0, 1].map(|axis| wide.points.iter().map(|p| if axis == 0 { p.x } else { p.y }).collect());
        for line in &mut lines {
            line.sort_by(f64::total_cmp);
            line.dedup();
        }
        let at = |column: usize, row: usize| wide.points.iter().position(|p| p.x == lines[0][column] && p.y == lines[1][row]).unwrap();
        // (row, column) faces (1,1) (0,1) (0,2) (0,3) (1,3) (2,3) (2,2), joined across the edges between them.
        let chain =
            [[at(1, 1), at(2, 1)], [at(2, 0), at(2, 1)], [at(3, 0), at(3, 1)], [at(3, 1), at(4, 1)], [at(3, 2), at(4, 2)], [at(3, 2), at(3, 3)]];
        assert_eq!(
            refusal(wide.delete_edges(&chain, &[])),
            format!("the faces joined across these edges would meet at point {} without a shared edge; delete fewer edges", at(2, 2))
        );
        // Two neighbouring loops by their points, on a box and on a strip: the edges between them would go too.
        for kind in ["box", "face"] {
            let two = Parameters { kind: kind.into(), segments: [3, 1, 1], ..Default::default() }.build().unwrap();
            let mut columns: Vec<f64> = two.points.iter().map(|p| p.x).collect();
            columns.sort_by(f64::total_cmp);
            columns.dedup();
            let both: Vec<_> = (0..two.points.len()).filter(|&v| two.points[v].x == columns[1] || two.points[v].x == columns[2]).collect();
            assert_eq!(refusal(delete_points(&two, &[], &both)), enclosed(&two, &both), "{kind}");
        }
        // Three of the four inner edges of a 2 × 2 plane: the fourth would end inside the merged face.
        let small = Parameters { kind: "face".into(), segments: [2, 2, 1], ..Default::default() }.build().unwrap();
        let rim: BTreeSet<_> = small.boundary_loops().unwrap().concat().into_iter().collect();
        let mut spokes: Vec<_> = small.edges().unwrap().into_iter().filter(|e| !rim.contains(&e[0]) || !rim.contains(&e[1])).collect();
        let last = spokes.pop().unwrap();
        assert_eq!(
            refusal(small.delete_edges(&spokes, &[])),
            format!("edge {}-{} would be left inside the merged face; delete it as well, or fewer edges", last[0], last[1])
        );
        // One edge of a one-segment box: its ends keep two edges each and go, so the faces beside them lose a corner.
        let cube = Parameters { segments: [1; 3], ..Default::default() }.build().unwrap();
        let edges = cube.edges().unwrap();
        let message = refusal(cube.delete_edges(&edges[..1], &[]));
        assert!(message.starts_with("this would leave a face with 3 sides at points "), "{message}");
        assert_eq!(refusal(cube.delete_edges(&edges, &[])), "deleting every edge of a closed piece would leave its merged face without a boundary");
    }

    #[test]
    fn delete_edges_keeps_rings_and_openings_open() {
        // A torus of four rings: three rings are still a torus; with two, both spans would use the same points.
        let torus = Parameters { kind: "torus".into(), segments: [1; 3], ..Default::default() }.build().unwrap();
        assert_eq!((torus.points.len(), torus.faces.len()), (16, 16));
        let ring = |x: f64| edges_where(&torus, move |p| p.y.abs() < 1e-9 && p.x * x > 0.0);
        let one = torus.delete_edges(&ring(1.0), &[]).unwrap();
        assert_eq!((one.points.len(), one.faces.len()), (12, 12));
        let message = refusal(torus.delete_edges(&[ring(1.0), ring(-1.0)].concat(), &[]));
        assert!(
            message.starts_with("points ") && message.ends_with(" would be joined by two separate edges; keep at least one more loop between them"),
            "{message}"
        );
        // A sheet with the opening 0-1-2-3. Without points 1 and 3 both its sides would be one edge 0-2,
        // a valid cage in which the opening is gone.
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let sheet = Cage {
            points: [(-2, 0), (0, 1), (2, 0), (0, -1), (3, 4), (0, 4), (-3, 4), (3, -4), (0, -4), (-3, -4), (6, 0), (-6, 0)]
                .map(|(x, y)| at(f64::from(x), f64::from(y)))
                .to_vec(),
            faces: [[0, 1, 5, 6], [1, 2, 4, 5], [2, 3, 8, 7], [3, 0, 9, 8], [2, 7, 10, 4], [0, 6, 11, 9]].map(|f| f.to_vec()).to_vec(),
            ..Default::default()
        };
        assert_eq!(sheet.boundary_loops().unwrap().len(), 2);
        let seams = [[1, 5], [3, 8]];
        assert_eq!(
            refusal(sheet.delete_edges(&seams, &[])),
            "points 0 and 2 would be joined by two separate edges; keep at least one more loop between them"
        );
        assert_eq!(sheet.delete_edges(&seams[..1], &[]).unwrap().boundary_loops().unwrap().len(), 2);
    }

    /// A flat sheet of `segments` faces of 10 mm about the origin. Its faces run anticlockwise seen from
    /// +Z: (s, t), (s + 1, t), (s + 1, t + 1), (s, t + 1), numbered row by row from -X -Y.
    fn sheet(segments: [usize; 2]) -> Cage {
        let [nx, ny] = segments;
        Parameters { kind: "face".into(), segments: [nx, ny, 1], dimensions: [10.0 * nx as f64, 10.0 * ny as f64, 1.0], ..Default::default() }
            .build()
            .unwrap()
    }
    /// The id of the point of `cage` at `(x, y)`.
    fn at(cage: &Cage, x: f64, y: f64) -> usize {
        // A third of 30 mm is not exact in binary, so the points are found to within a nanometre.
        cage.points.iter().position(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9).unwrap()
    }

    #[test]
    fn a_face_by_points_closes_a_missing_quad_whichever_way_round_it_is_picked() {
        // A sheet of 3 × 3 without its middle face: picking the four corners of the gap gives the full sheet.
        let full = sheet([3, 3]);
        let holed = full.delete_faces(&[4]).unwrap();
        assert_eq!(holed.points, full.points, "the gap's corners are kept by the faces around it");
        let corners = [at(&holed, -5.0, -5.0), at(&holed, 5.0, -5.0), at(&holed, 5.0, 5.0), at(&holed, -5.0, 5.0)];
        let mut clockwise = corners;
        clockwise.reverse();
        let mut turned = corners;
        turned.rotate_left(2);
        for picks in [corners, clockwise, turned] {
            let closed = holed.add_face(&picks).unwrap();
            assert_eq!(closed.points, full.points, "{picks:?}");
            assert_eq!(face_cycles(&closed), face_cycles(&full), "{picks:?}: the new face runs like its neighbours");
            assert_eq!(closed.boundary_loops().unwrap().len(), 1);
        }
        // A strip of three faces without the middle one is two sheets: one face joins them again.
        let strip = sheet([3, 1]);
        let apart = strip.delete_faces(&[1]).unwrap();
        assert_eq!(apart.boundary_loops().unwrap().len(), 2);
        let gap = [at(&apart, -5.0, -5.0), at(&apart, 5.0, -5.0), at(&apart, 5.0, 5.0), at(&apart, -5.0, 5.0)];
        for picks in [gap, [gap[3], gap[2], gap[1], gap[0]]] {
            let joined = apart.add_face(&picks).unwrap();
            assert_eq!(face_cycles(&joined), face_cycles(&strip), "{picks:?}");
            assert_eq!(joined.boundary_loops().unwrap().len(), 1);
        }
    }

    #[test]
    fn a_face_by_three_points_fills_a_notch_at_the_rim_with_a_triangle() {
        // A sheet of 2 × 2 without its face at x, y in 0..10: the corner (10, 10) goes with it, and the
        // notch has three points left. The triangle runs (0, 0), (10, 0), (0, 10) like the sheet.
        let notched = sheet([2, 2]).delete_faces(&[3]).unwrap();
        assert_eq!(notched.points.len(), 8);
        let (middle, right, top) = (at(&notched, 0.0, 0.0), at(&notched, 10.0, 0.0), at(&notched, 0.0, 10.0));
        let mut expected = notched.clone();
        expected.faces.push(vec![middle, right, top]);
        for picks in [[middle, right, top], [top, right, middle], [right, middle, top]] {
            let filled = notched.add_face(&picks).unwrap();
            assert_eq!(face_cycles(&filled), face_cycles(&expected), "{picks:?}");
            assert_eq!(filled.boundary_loops().unwrap().iter().map(Vec::len).collect::<Vec<_>>(), [7]);
        }
    }

    #[test]
    fn a_face_by_points_is_refused_in_words_where_the_form_would_break() {
        let full = sheet([3, 3]);
        let p = |x: f64, y: f64| at(&full, x, y);
        let (a, b, c, d) = (p(-5.0, -5.0), p(5.0, -5.0), p(5.0, 5.0), p(-5.0, 5.0));
        assert_eq!(refusal(full.add_face(&[a, b])), "a new face takes 3 or 4 points, not 2");
        assert_eq!(refusal(full.add_face(&[a, b, c, d, p(15.0, 15.0)])), "a new face takes 3 or 4 points, not 5");
        assert_eq!(refusal(full.add_face(&[a, a, b])), "pick distinct existing points of the cage");
        assert_eq!(refusal(full.add_face(&[a, b, full.points.len()])), "pick distinct existing points of the cage");
        assert_eq!(refusal(full.add_face(&[c, b, a, d])), format!("points {c}, {b}, {a} and {d} are already the corners of face 4"));
        assert_eq!(refusal(full.add_face(&[a, b, c])), format!("points {a}, {b} and {c} are corners of face 4, so the new face would lie on it"));
        // a-b lies between faces 1 and 4.
        assert_eq!(
            refusal(full.add_face(&[a, b, p(15.0, 15.0)])),
            format!("edge {a}-{b} already has a face on both sides; a third face there would make the Form non-manifold")
        );
        // Three rim points of the sheet without its middle face, none of them neighbours.
        let holed = full.delete_faces(&[4]).unwrap();
        assert_eq!(
            refusal(holed.add_face(&[p(-15.0, -15.0), p(15.0, -15.0), p(15.0, 15.0)])),
            "the new face shares no edge with the Form, so it would touch it only at points; pick neighbouring points along an open edge"
        );
        // Two sheets apart: a triangle on the left sheet's edge whose third point is a rim point of the right one.
        let apart = sheet([3, 1]).delete_faces(&[1]).unwrap();
        let q = |x: f64, y: f64| at(&apart, x, y);
        assert_eq!(
            refusal(apart.add_face(&[q(-5.0, -5.0), q(5.0, -5.0), q(-5.0, 5.0)])),
            format!(
                "the new face would touch the Form at point {} without sharing an edge there, which would leave that point non-manifold",
                q(5.0, -5.0)
            )
        );
        // Two squares side by side, the right one turned over: a face between them cannot run against both.
        let square = |x: f64| [Vec3::new(x, 0.0, 0.0), Vec3::new(x + 10.0, 0.0, 0.0), Vec3::new(x + 10.0, 10.0, 0.0), Vec3::new(x, 10.0, 0.0)];
        let turned = Cage { points: [square(0.0), square(20.0)].concat(), faces: vec![vec![0, 1, 2, 3], vec![7, 6, 5, 4]], ..Default::default() };
        let against = |c: usize, d: usize, a: usize, b: usize| {
            format!(
                "the new face cannot run along both edges {c}-{d} and {a}-{b}: either its points are not picked in order around it, or the faces beside those edges face opposite ways"
            )
        };
        assert_eq!(refusal(turned.add_face(&[1, 4, 7, 2])), against(4, 7, 2, 1));
        // Picked crosswise between the same squares, the face fits both neighbours (its sides 7-4 and 2-1 run
        // the other way in faces 1 and 0, as shared edges do), so it is built as picked: a crossed face, whose
        // sides 1-7 and 4-2 are the diagonals of the gap between the squares.
        assert_eq!(turned.add_face(&[1, 7, 4, 2]).unwrap().faces.last(), Some(&vec![1, 7, 4, 2]));
        // The gap's corners picked crosswise: its side c-b runs with face 5, but d-a against face 3.
        assert_eq!(refusal(holed.add_face(&[a, c, b, d])), against(c, b, d, a));
        // On a sheet of 2 × 2, (-10, 0), (-10, -10), (0, -10) and (10, -10) take two rim edges of face 0
        // as sides, so the face would lie folded back over face 0.
        let small = sheet([2, 2]);
        let s = |x: f64, y: f64| at(&small, x, y);
        assert_eq!(
            refusal(small.add_face(&[s(-10.0, 0.0), s(-10.0, -10.0), s(0.0, -10.0), s(10.0, -10.0)])),
            "the new face would fold back over face 0: it shares two of its edges"
        );
        // Three and four rim points in a row give a face without area.
        let strip = sheet([3, 1]);
        let r = |x: f64| at(&strip, x, -5.0);
        let row = [r(-15.0), r(-5.0), r(5.0), r(15.0)];
        assert_eq!(
            refusal(strip.add_face(&row[..3])),
            format!("points {}, {} and {} lie on one line, so the new face would have no area", row[0], row[1], row[2])
        );
        assert_eq!(
            refusal(strip.add_face(&[row[1], row[3], row[0], row[2]])),
            format!("points {}, {}, {} and {} lie on one line, so the new face would have no area", row[1], row[3], row[0], row[2])
        );
        // The right square the same way round as the left one: the face fits.
        let alike = Cage { faces: vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]], ..turned };
        assert_eq!(alike.add_face(&[1, 4, 7, 2]).unwrap().faces.last(), Some(&vec![1, 4, 7, 2]));
        assert_eq!(alike.add_face(&[2, 7, 4, 1]).unwrap().faces.last(), Some(&vec![1, 4, 7, 2]));
    }

    #[test]
    fn a_face_by_points_on_a_mirrored_cage_adds_its_mirror_image_too() {
        use super::super::symmetry::Symmetry;
        // A sheet of 4 × 3 about x = 0 without the middle face of each side's rim: the face on the left adds
        // the one on the right, and the sheet is whole again.
        let full = sheet([4, 3]);
        let notched = full.delete_faces(&[4, 7]).unwrap();
        let symmetry = Symmetry::new(&notched, 0).unwrap();
        let left = [at(&notched, -20.0, -5.0), at(&notched, -10.0, -5.0), at(&notched, -10.0, 5.0), at(&notched, -20.0, 5.0)];
        for picks in [left, [left[2], left[1], left[0], left[3]]] {
            let whole = notched.add_mirrored_face(&picks, &symmetry).unwrap();
            assert_eq!(face_cycles(&whole), face_cycles(&full), "{picks:?}");
        }
        // The middle face of a sheet of 3 × 3 is its own mirror image: it is added once.
        let full = sheet([3, 3]);
        let holed = full.delete_faces(&[4]).unwrap();
        let symmetry = Symmetry::new(&holed, 0).unwrap();
        let middle = [at(&holed, -5.0, -5.0), at(&holed, 5.0, -5.0), at(&holed, 5.0, 5.0), at(&holed, -5.0, 5.0)];
        assert_eq!(face_cycles(&holed.add_mirrored_face(&middle, &symmetry).unwrap()), face_cycles(&full));
        // A sheet of 4 × 2 without its two upper middle faces. The quad from (-10, 10) down to (0, 0) and on
        // to (10, 0) fits alone, but its mirror image would give the edge (0, 0)-(10, 0) a third face.
        let notched = sheet([4, 2]).delete_faces(&[5, 6]).unwrap();
        let symmetry = Symmetry::new(&notched, 0).unwrap();
        let r = |x: f64, y: f64| at(&notched, x, y);
        let picks = [r(-10.0, 10.0), r(-10.0, 0.0), r(0.0, 0.0), r(10.0, 0.0)];
        assert!(notched.add_face(&picks).is_ok());
        assert_eq!(
            refusal(notched.add_mirrored_face(&picks, &symmetry)),
            format!(
                "the mirror image of the new face: edge {}-{} already has a face on both sides; a third face there would make the Form non-manifold",
                r(10.0, 0.0),
                r(0.0, 0.0)
            )
        );
    }
}
