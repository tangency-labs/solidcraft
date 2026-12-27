//! Misdeclared faceted STEP shells. A doubled triangle has no enclosed volume. When these
//! shells extend beyond the alleged outer shell, keep the distinct faces as open surfaces.

use solidcore::sort::SliceSort as _;
use std::collections::{BTreeMap, BTreeSet};

use super::{Assembly, BCurve, Bound, Kind, P3, R, Solid, brep, index, plane_frame};

type Facet = (u32, bool);
type Triangle = [P3; 3];
type TriangleKey = [[u64; 3]; 3];
type EdgeKey = [[u64; 3]; 2];
type KeyedFacet = (TriangleKey, Facet);

impl Assembly<'_> {
    /// Detect an outer shell and doubled triangular voids that cannot lie inside it. Require
    /// planar line-bounded triangles throughout, and keep the usual solid reading for other
    /// voids. The tolerances of both sides leave room for their endpoints to differ.
    pub(crate) fn exterior_void_facets(&self, shells: &[Vec<Facet>]) -> Option<Vec<Facet>> {
        let (outer, voids) = shells.split_first()?;
        if outer.is_empty() || voids.is_empty() {
            return None;
        }
        let mut lower = [f64::INFINITY; 3];
        let mut upper = [f64::NEG_INFINITY; 3];
        let mut seen = BTreeSet::new();
        let mut facets = Vec::new();
        for &facet in outer {
            let points = self.facet_points(facet.0)?;
            for point in points {
                for ((lo, hi), value) in lower.iter_mut().zip(&mut upper).zip(point) {
                    *lo = lo.min(value);
                    *hi = hi.max(value);
                }
            }
            if seen.insert(triangle_key(points)) {
                facets.push(facet);
            }
        }

        let mut doubled_shells = Vec::new();
        let mut exterior_seeds = Vec::new();
        for shell in voids {
            let mut copies = BTreeMap::<TriangleKey, usize>::new();
            let mut distinct = Vec::new();
            let mut exterior = false;
            for &facet in shell {
                let points = self.facet_points(facet.0)?;
                exterior |= points.into_iter().any(|p| {
                    p.into_iter().zip(lower).zip(upper).any(|((coord, lo), hi)| coord + self.tol < lo - self.tol || coord - self.tol > hi + self.tol)
                });
                let key = triangle_key(points);
                let count = copies.entry(key).or_default();
                *count += 1;
                if *count == 1 {
                    distinct.push((key, facet));
                }
            }
            if copies.values().any(|count| *count != 2) {
                return None;
            }
            if exterior {
                exterior_seeds.push(doubled_shells.len());
            }
            doubled_shells.push(distinct);
        }
        if exterior_seeds.is_empty() {
            return None;
        }

        let exterior = connected_exterior_shells(&doubled_shells, exterior_seeds);
        for (shell, distinct) in doubled_shells.into_iter().enumerate() {
            if exterior.contains(&shell) {
                facets.extend(distinct.into_iter().filter_map(|(key, facet)| seen.insert(key).then_some(facet)));
            }
        }
        (facets.len() <= brep::MAX_SHELLS).then_some(facets)
    }

    fn facet_points(&self, face: u32) -> Option<Triangle> {
        let face = self.faces.get(face as usize)?;
        plane_frame(&face.surface)?;
        let [Bound::Edges(uses)] = face.loops.as_slice() else { return None };
        let &[a, b, c] = uses.as_slice() else { return None };
        let [Some(a), Some(b), Some(c)] = [a, b, c].map(|(edge, forward)| {
            let edge = self.edges.get(edge as usize)?;
            if !matches!(edge.curve, BCurve::Line { .. }) {
                return None;
            }
            let [start, end] = edge.vertices;
            self.point(if forward { start } else { end }).ok()
        }) else {
            return None;
        };
        (a != b && b != c && c != a).then_some([a, b, c])
    }

    /// Each triangle has its own edges and vertices. The file does not specify how to join the
    /// surviving triangles into a solid, and a shared edge may have more than two uses.
    pub(crate) fn finish_exterior_facets(&self, item: u64, name: String, facets: Vec<Facet>) -> R<Solid> {
        let mut open = Self::new(self.tol, self.trims);
        open.stated = self.stated;
        open.source_bytes = self.source_bytes;
        let mut shells = Vec::new();
        for (face, side) in facets {
            let mut face = self.faces.get(face as usize).cloned().ok_or("facet reference")?;
            let [Bound::Edges(uses)] = face.loops.as_mut_slice() else { return Err("facet boundary".into()) };
            let mut vertices = BTreeMap::new();
            for (edge, _) in uses {
                let mut next = self.edges.get(*edge as usize).cloned().ok_or("facet edge reference")?;
                for vertex in &mut next.vertices {
                    let key = *vertex;
                    *vertex = if let Some(new) = vertices.get(&key) {
                        *new
                    } else {
                        let new = index(open.vertices.len())?;
                        open.vertices.push(self.vertices.get(key as usize).cloned().ok_or("facet vertex reference")?);
                        vertices.insert(key, new);
                        new
                    };
                }
                *edge = index(open.edges.len())?;
                open.edges.push(next);
            }
            face.given = None;
            shells.push(vec![(index(open.faces.len())?, side)]);
            open.faces.push(face);
        }
        let mut part = open.finish(item, name, shells, Kind::Model)?;
        part.notes.push("doubled void shells outside the outer shell are kept as open surfaces".into());
        Ok(part)
    }
}

/// Shells form one exterior surface where they share a complete edge. The outer shell itself
/// supplies the bounds. It is omitted from this graph so it cannot bridge to a separate void.
fn connected_exterior_shells(shells: &[Vec<KeyedFacet>], mut pending: Vec<usize>) -> BTreeSet<usize> {
    let edges = |[a, b, c]: TriangleKey| [[a, b], [a, c], [b, c]];
    let mut incident = BTreeMap::<EdgeKey, Vec<usize>>::new();
    for (shell, facets) in shells.iter().enumerate() {
        for &(triangle, _) in facets {
            for edge in edges(triangle) {
                incident.entry(edge).or_default().push(shell);
            }
        }
    }
    let mut selected = BTreeSet::new();
    while let Some(shell) = pending.pop() {
        if !selected.insert(shell) {
            continue;
        }
        if let Some(facets) = shells.get(shell) {
            for &(triangle, _) in facets {
                for edge in edges(triangle) {
                    if let Some(neighbours) = incident.remove(&edge) {
                        pending.extend(neighbours);
                    }
                }
            }
        }
    }
    selected
}

/// Triangle keys ignore winding and normalize the two IEEE encodings of zero.
fn triangle_key(points: Triangle) -> TriangleKey {
    let mut key = points.map(|p| p.map(|x| if x == 0.0 { 0 } else { x.to_bits() }));
    key.sort_erased();
    key
}
