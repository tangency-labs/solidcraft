//! A body's topology ([`Topologies`]): how many faces, edges and vertices it has, each face's
//! loops (its edges in order round each, and which way the loop runs along each), and each
//! edge's vertices and faces. Indices are the body's canonical order (`docs/native-brep.md`,
//! "Canonical order"), the order names and picks use, whichever kernel holds the body. No
//! geometry: a feature reads a face's boundary here, then asks the kernel about each edge.

use crate::Backend;

/// One loop of a face.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FaceLoop {
    /// Edges in order round the loop, each with whether the loop runs along it (from its start
    /// vertex to its end).
    Edges(Vec<(usize, bool)>),
    /// A loop of one vertex (the apex of a cone, the pole of a sphere).
    Vertex(usize),
}

impl FaceLoop {
    /// The loop's edges in order; none for a loop of one vertex.
    pub fn edges(&self) -> impl Iterator<Item = usize> + '_ {
        let edges: &[(usize, bool)] = match self {
            FaceLoop::Edges(e) => e,
            FaceLoop::Vertex(_) => &[],
        };
        edges.iter().map(|&(e, _)| e)
    }
}

/// How many faces, edges and vertices a body has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TopologyCounts {
    /// Faces.
    pub faces: usize,
    /// Edges.
    pub edges: usize,
    /// Vertices.
    pub vertices: usize,
}

/// A kernel's reading of its bodies' topology, general to any B-rep kernel.
pub trait Topologies: Backend {
    /// How many faces, edges and vertices `body` has.
    fn topology_counts(&self, body: &Self::Form) -> Result<TopologyCounts, Self::Error>;

    /// Face `face`'s loops in the order the body stores them (for a face of a solid, its outer
    /// loop first). An error past the faces.
    fn face_loops(&self, body: &Self::Form, face: usize) -> Result<Vec<FaceLoop>, Self::Error>;

    /// Edge `edge`'s start and end vertices. An error past the edges.
    fn edge_vertices(&self, body: &Self::Form, edge: usize) -> Result<[usize; 2], Self::Error>;

    /// The faces edge `edge` bounds, each once, in the order of its uses (two for an edge of a
    /// closed manifold solid, one for a sheet's boundary, none for a wire). An error past the
    /// edges.
    fn edge_faces(&self, body: &Self::Form, edge: usize) -> Result<Vec<usize>, Self::Error>;

    /// Face `face`'s edges, each once, in loop order: what a feature walks to read a face's
    /// boundary.
    fn face_edges(&self, body: &Self::Form, face: usize) -> Result<Vec<usize>, Self::Error> {
        let mut out = Vec::new();
        for l in self.face_loops(body, face)? {
            for e in l.edges() {
                if !out.contains(&e) {
                    out.push(e);
                }
            }
        }
        Ok(out)
    }
}
