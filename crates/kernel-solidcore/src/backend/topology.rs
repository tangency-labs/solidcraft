//! solidcore's reading of a body's topology ([`Topologies`]), in canonical indices. A body
//! another kernel holds answers from the topology its kernel gives, numbered by the router
//! ([`crate::topology`]), and reads no record.

use solidcraft_kernel_api::{FaceLoop, Topologies, TopologyCounts};

use super::Solidcore;
use crate::body::Body;
use crate::topology::TopoLoop;
use crate::{KernelError, Result};

fn past(what: &str, i: usize) -> KernelError {
    KernelError::Invalid(format!("{what} {i} is past the body's {what}s"))
}

impl Topologies for Solidcore {
    fn topology_counts(&self, body: &Body) -> Result<TopologyCounts> {
        let t = body.topology();
        Ok(TopologyCounts { faces: t.face_count(), edges: t.edge_count(), vertices: t.vertex_count() })
    }

    fn face_loops(&self, body: &Body, face: usize) -> Result<Vec<FaceLoop>> {
        let loops = body.topology().face_loops(face).ok_or_else(|| past("face", face))?;
        Ok(loops
            .into_iter()
            .map(|l| match l {
                TopoLoop::Edges(edges) => FaceLoop::Edges(edges.into_iter().map(|(e, forward)| (e as usize, forward)).collect()),
                TopoLoop::Vertex(v) => FaceLoop::Vertex(v as usize),
            })
            .collect())
    }

    fn edge_vertices(&self, body: &Body, edge: usize) -> Result<[usize; 2]> {
        body.topology().edge_vertices(edge).map(|v| v.map(|v| v as usize)).ok_or_else(|| past("edge", edge))
    }

    fn edge_faces(&self, body: &Body, edge: usize) -> Result<Vec<usize>> {
        let t = body.topology();
        if edge >= t.edge_count() {
            return Err(past("edge", edge));
        }
        Ok(t.edge_faces(edge))
    }
}

#[cfg(test)]
mod tests {
    use solidcore_record::Vec3;
    use solidcraft_kernel_api::{FaceLoop, Topologies, TopologyCounts};

    use crate::backend::Solidcore;

    /// A box reads as six faces of one four-edge loop each, every edge between two faces and
    /// running opposite ways round them, and asks past the end are refused.
    #[test]
    fn a_box_reads_as_six_four_sided_faces() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let k = Solidcore;
        assert_eq!(k.topology_counts(&b).unwrap(), TopologyCounts { faces: 6, edges: 12, vertices: 8 });
        for f in 0..6 {
            let loops = k.face_loops(&b, f).unwrap();
            assert!(matches!(&loops[..], [FaceLoop::Edges(e)] if e.len() == 4), "{loops:?}");
            assert_eq!(k.face_edges(&b, f).unwrap().len(), 4);
        }
        for e in 0..12 {
            let faces = k.edge_faces(&b, e).unwrap();
            assert_eq!(faces.len(), 2);
            let sense = |f: usize| {
                k.face_loops(&b, f).unwrap().iter().find_map(|l| match l {
                    FaceLoop::Edges(es) => es.iter().find(|(x, _)| *x == e).map(|(_, s)| *s),
                    FaceLoop::Vertex(_) => None,
                })
            };
            assert_ne!(sense(faces[0]), sense(faces[1]), "edge {e} runs one way round each face");
            let [s, t] = k.edge_vertices(&b, e).unwrap();
            assert!(s != t && s < 8 && t < 8);
        }
        assert!(k.face_loops(&b, 6).is_err() && k.edge_faces(&b, 12).is_err() && k.edge_vertices(&b, 12).is_err());
    }

    /// A body another kernel holds reads the same, from the topology that kernel gives, and no
    /// record is made to answer.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_held_body_reads_as_the_body_and_reads_no_record() {
        let b = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let held = crate::loopback::hold(crate::Body::from_record_unheld(b.record().clone()).unwrap());
        let k = Solidcore;
        assert_eq!(k.topology_counts(&held).unwrap(), k.topology_counts(&b).unwrap());
        for f in 0..6 {
            assert_eq!(k.face_loops(&held, f).unwrap(), k.face_loops(&b, f).unwrap());
        }
        for e in 0..12 {
            assert_eq!(k.edge_faces(&held, e).unwrap(), k.edge_faces(&b, e).unwrap());
            assert_eq!(k.edge_vertices(&held, e).unwrap(), k.edge_vertices(&b, e).unwrap());
        }
        assert!(!held.held_record_reads().is_some_and(|(made, _)| made), "{:?}", crate::record_reads().sites);
    }
}
