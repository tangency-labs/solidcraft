//! Records drawn by hand for the tests: edges, the faces their loops use them on and the way each
//! face's shell uses it, built into a B-rep record and read through the kernel adapter's query.
//! Each record is leaked, so its query lives as long as the test.

use solidcore_record::brep::{self, Brep, Curve, Curve2, EdgeUseRef, OrientedEdge, OrientedFace, Shell, Surface};
use solidcraft_kernel::query::Query;

/// An edge: its curve, its interval on it and the faces whose loops use it.
pub(crate) struct Edge {
    pub(crate) curve: Option<Curve>,
    pub(crate) interval: [f64; 2],
    pub(crate) faces: Vec<usize>,
}

/// A loop's use of an edge, with its curve in the face's parameters.
pub(crate) struct Use {
    pub(crate) edge: usize,
    pub(crate) forward: bool,
    pub(crate) pcurve: Curve2,
}

/// A face's loop of edge uses.
pub(crate) enum Loop {
    Edges(Vec<Use>),
}

/// A face: the surface its parameters are on and the one it is, its domain, the way its shell
/// uses it (`None`: no shell lists it) and its loops.
pub(crate) struct Face {
    pub(crate) parameters: Option<Surface>,
    pub(crate) surface: Option<Surface>,
    pub(crate) domain: [[f64; 2]; 2],
    pub(crate) forward: Option<bool>,
    pub(crate) loops: Vec<Loop>,
}

/// The edges and faces of a record.
#[derive(Default)]
pub(crate) struct Record {
    pub(crate) edges: Vec<Edge>,
    pub(crate) faces: Vec<Face>,
}

/// `record` built and made ready for queries.
pub(crate) fn query(record: Record) -> Query<'static> {
    let shell = Shell::Faces {
        faces: record
            .faces
            .iter()
            .enumerate()
            .filter_map(|(i, f)| Some(OrientedFace { face: u32::try_from(i).ok()?, forward: f.forward? }))
            .collect(),
        wires: Vec::new(),
    };
    let point = Curve::Line { start: [0.0; 3], end: [1.0, 0.0, 0.0] };
    let edges = record
        .edges
        .into_iter()
        .map(|e| brep::Edge {
            curve: e.curve.unwrap_or_else(|| point.clone()),
            nurbs: None,
            interval: e.interval,
            vertices: [0, 0],
            tolerance: 1e-6,
            uses: e.faces.iter().map(|&f| EdgeUseRef { face: f as u32, r#loop: 0, position: 0, upper: false }).collect(),
        })
        .collect();
    let faces = record
        .faces
        .into_iter()
        .map(|f| {
            let surface = f.surface.clone().or_else(|| f.parameters.clone()).unwrap_or(Surface::Plane {
                origin: [0.0; 3],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, 1.0, 0.0],
            });
            let nurbs = f.parameters.filter(|p| *p != surface);
            brep::Face {
                surface,
                nurbs,
                domain: f.domain,
                loops: f
                    .loops
                    .into_iter()
                    .map(|Loop::Edges(uses)| brep::Loop::Edges {
                        edges: uses.into_iter().map(|u| OrientedEdge { edge: u.edge as u32, forward: u.forward, pcurve: u.pcurve }).collect(),
                    })
                    .collect(),
            }
        })
        .collect();
    let brep = Brep { version: 1, tolerance: 1e-6, regions: Vec::new(), shells: vec![shell], faces, edges, vertices: Vec::new() };
    Query::new(Box::leak(Box::new(brep)))
}
