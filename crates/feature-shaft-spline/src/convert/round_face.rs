//! The round-face data of the record and the kernel's (`crate::round_face`), field for
//! field: a seat goes to the kernel, the readings come back, and a body record's faces and edges go
//! to the kernel as the numbers its band reading takes.

use crate::round_face as k;
use cad_values::{Plane, Vec3};
use solidcraft_kernel::api::record::brep::{Brep, Curve, Loop, Surface};

/// A record frame as a plane.
fn frame(f: &solidcraft_kernel::api::record::brep::Frame) -> Plane {
    Plane { origin: Vec3::from(f.origin), x: Vec3::from(f.x_axis), y: Vec3::from(f.y_axis) }
}

/// Edge `index` of `record` as the band reading takes it: its circle where its curve is one, a
/// straight line where it is one, and its two ends where its vertices are found. An edge the
/// record does not have comes as one with nothing known of it. No points along it: those are
/// the body's to give.
#[must_use]
pub fn band_edge(record: &Brep, index: usize) -> k::BandEdge {
    let Some(edge) = record.edges.get(index) else {
        return k::BandEdge { index, ..k::BandEdge::default() };
    };
    let point = |v: u32| {
        let v = usize::try_from(v).ok()?;
        record.vertices.get(v).map(|v| Vec3::from(v.point))
    };
    let [a, b] = edge.vertices;
    k::BandEdge {
        index,
        circle: match &edge.curve {
            Curve::Circle { frame: f, radius } => Some(k::Round { frame: frame(f), radius: *radius }),
            _ => None,
        },
        line: matches!(edge.curve, Curve::Line { .. }),
        ends: point(a).zip(point(b)).map(|(a, b)| [a, b]),
        points: Vec::new(),
    }
}

/// Every face of `record` as the band reading takes it: its cylinder where its surface is one,
/// and every edge of its loops ([`band_edge`]).
#[must_use]
pub fn band_faces(record: &Brep) -> Vec<k::BandFace> {
    record
        .faces
        .iter()
        .map(|f| k::BandFace {
            cylinder: match &f.surface {
                Surface::Cylinder { frame: c, radius } => Some(k::Round { frame: frame(c), radius: *radius }),
                _ => None,
            },
            edges: f
                .loops
                .iter()
                .flat_map(|l| match l {
                    Loop::Edges { edges } => edges.iter().map(|u| u.edge).collect::<Vec<u32>>(),
                    Loop::Vertex { .. } => Vec::new(),
                })
                .map(|e| band_edge(record, usize::try_from(e).unwrap_or(usize::MAX)))
                .collect(),
        })
        .collect()
}
