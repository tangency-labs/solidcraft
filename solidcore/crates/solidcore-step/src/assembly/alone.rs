//! One face apart from the rest of its assembly, for a trial whose writes are thrown away: what a
//! face's pcurves ([`Assembly::face_pcurves`]) and a whole spline's seam
//! ([`Assembly::whole_spline`]) read and write is the face, its edges and their vertices, so a
//! copy of those gives what a copy of the whole assembly does. A part with a trial on each of its
//! faces then copies each face once, not all of them for each.
//!
//! The copy numbers its edges and vertices anew, in the order they have in the assembly, so a
//! choice that goes by the order of the numbers is the same one. What the trial adds is numbered
//! after them, as it would be after the assembly's own ([`Alone::written`]).

use super::{Assembly, Bound, EdgeB, FaceB, R, index};
use solidcore_record::brep::Vertex;

/// A copy of one face with its edges and vertices ([`Assembly::face_alone`]).
pub(super) struct Alone<'t> {
    /// The assembly of that one face.
    pub(super) record: Assembly<'t>,
    /// The assembly's number of each edge copied, ascending.
    edges: Vec<u32>,
    /// The assembly's number of each vertex copied, ascending.
    vertices: Vec<u32>,
    /// How many edges the assembly had.
    edge_count: usize,
    /// How many vertices the assembly had.
    vertex_count: usize,
}

/// `numbers`, each once, ascending.
fn ascending(numbers: impl Iterator<Item = u32>) -> Vec<u32> {
    let mut numbers: Vec<u32> = numbers.collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

/// The place of `number` in `copied`.
fn place(copied: &[u32], number: u32) -> Option<u32> {
    copied.binary_search(&number).ok().and_then(|i| u32::try_from(i).ok())
}

/// The assembly's number of the copy's item `i`: the one it was copied from, or for an item the
/// trial added, its place after the assembly's own `count`.
fn number(copied: &[u32], count: usize, i: u32) -> R<u32> {
    let i = i as usize;
    match copied.get(i) {
        Some(&n) => Ok(n),
        None => index(count.saturating_add(i.saturating_sub(copied.len()))),
    }
}

impl<'t> Assembly<'t> {
    /// Face `fi` bounded by `loops`, the first its outer one, copied with the edges and vertices
    /// of those loops alone. Neither its measured box nor the producer's pcurves are copied: they
    /// are of the bounds the face has. `None` where the face, an edge or a vertex is missing.
    pub(super) fn face_alone(&self, fi: usize, loops: &[Vec<(u32, bool)>]) -> Option<Alone<'t>> {
        let face = self.faces.get(fi)?;
        let edges = ascending(loops.iter().flatten().map(|u| u.0));
        let mut own_edges = edges.iter().map(|&e| self.edges.get(e as usize).cloned()).collect::<Option<Vec<EdgeB>>>()?;
        let vertices = ascending(own_edges.iter().flat_map(|e| e.vertices));
        for v in own_edges.iter_mut().flat_map(|e| e.vertices.iter_mut()) {
            *v = place(&vertices, *v)?;
        }
        let own_vertices = vertices.iter().map(|&v| self.vertices.get(v as usize).cloned()).collect::<Option<Vec<Vertex>>>()?;
        let bounds = loops
            .iter()
            .map(|l| l.iter().map(|&(e, forward)| Some((place(&edges, e)?, forward))).collect::<Option<Vec<_>>>().map(Bound::Edges))
            .collect::<Option<Vec<Bound>>>()?;
        #[cfg(test)]
        counts::count_copy([1, own_edges.len(), own_vertices.len()]);
        let record = Assembly {
            stated: self.stated,
            source_bytes: self.source_bytes,
            vertices: own_vertices,
            edges: own_edges,
            faces: vec![FaceB {
                origin: face.origin,
                surface: face.surface.clone(),
                loops: bounds,
                outer: Some(0),
                forward: face.forward,
                extent: None,
                sided: face.sided,
                given: None,
                closed: face.closed,
                one_way: None,
            }],
            reseamed: self.reseamed.contains(&fi).then_some(0).into_iter().collect(),
            raised_edges: edges.iter().filter_map(|e| Some((place(&edges, *e)?, *self.raised_edges.get(e)?))).collect(),
            anchor_lines: self.anchor_lines,
            cone_simplification: self.cone_simplification,
            ..Assembly::new(self.tol, self.trims)
        };
        Some(Alone { record, edges, vertices, edge_count: self.edges.len(), vertex_count: self.vertices.len() })
    }
}

impl Alone<'_> {
    /// The copy's number of the assembly's vertex `v`.
    pub(super) fn vertex(&self, v: u32) -> Option<u32> {
        place(&self.vertices, v)
    }

    /// `bounds`, written in the copy's numbers, in the assembly's, and the edges and vertices the
    /// trial added, to be put after the assembly's own in this order. The assembly must have as
    /// many of each as when the copy was made.
    pub(super) fn written(self, bounds: Vec<Bound>) -> R<(Vec<Bound>, Vec<EdgeB>, Vec<Vertex>)> {
        let edge = |e: u32| number(&self.edges, self.edge_count, e);
        let vertex = |v: u32| number(&self.vertices, self.vertex_count, v);
        let bounds = bounds
            .into_iter()
            .map(|b| match b {
                Bound::Edges(es) => es.into_iter().map(|(e, forward)| edge(e).map(|e| (e, forward))).collect::<R<Vec<_>>>().map(Bound::Edges),
                Bound::Vertex(v) => vertex(v).map(Bound::Vertex),
            })
            .collect::<R<Vec<_>>>()?;
        let mut edges: Vec<EdgeB> = self.record.edges.into_iter().skip(self.edges.len()).collect();
        for v in edges.iter_mut().flat_map(|e| e.vertices.iter_mut()) {
            *v = vertex(*v)?;
        }
        Ok((bounds, edges, self.record.vertices.into_iter().skip(self.vertices.len()).collect()))
    }
}

/// Counts what the trials copy, in test builds, so a test can hold it to each trial's own face. A
/// count, not state: it changes no result.
#[cfg(test)]
pub(crate) mod counts {
    std::thread_local! {
        static COPIED: std::cell::Cell<[usize; 3]> = const { std::cell::Cell::new([0; 3]) };
    }

    pub(super) fn count_copy([faces, edges, vertices]: [usize; 3]) {
        COPIED.with(|c| {
            let [f, e, v] = c.get();
            c.set([f.saturating_add(faces), e.saturating_add(edges), v.saturating_add(vertices)]);
        });
    }

    /// The faces, edges and vertices copied on this thread since it was last asked.
    pub(crate) fn take_copied() -> [usize; 3] {
        COPIED.with(std::cell::Cell::take)
    }
}
