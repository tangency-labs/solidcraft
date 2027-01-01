//! The round-face data of the record and the kernel's (`crate::round_face`), field for
//! field: a seat goes to the kernel, the readings come back, and a body's faces and edges go to
//! the kernel as the numbers its band reading takes.

use crate::round_face as k;
use cad_values::{Plane, Vec3};
use solidcraft_kernel::Body;
use solidcraft_kernel::api::record::brep::{Curve, Surface};

/// A record frame as a plane.
fn frame(f: &solidcraft_kernel::api::record::brep::Frame) -> Plane {
    Plane { origin: Vec3::from(f.origin), x: Vec3::from(f.x_axis), y: Vec3::from(f.y_axis) }
}

/// Edge `index` of `body` as the band reading takes it: its circle where its curve is one, a
/// straight line where it is one, and its two ends where its vertices are found. An edge the
/// body does not have, or gives no curve for, comes as one with neither. No points along it:
/// those are taken only where they are needed.
#[must_use]
pub fn band_edge(body: &Body, index: usize) -> k::BandEdge {
    let curve = body.edge_exact(index).map(|e| e.curve);
    let point = |v: u32| body.vertex_point(usize::try_from(v).ok()?);
    k::BandEdge {
        index,
        circle: match &curve {
            Some(Curve::Circle { frame: f, radius }) => Some(k::Round { frame: frame(f), radius: *radius }),
            _ => None,
        },
        line: matches!(curve, Some(Curve::Line { .. })),
        ends: body.topology().edge_vertices(index).and_then(|[a, b]| Some([point(a)?, point(b)?])),
        points: Vec::new(),
    }
}

/// Every face of `body` as the band reading takes it: its cylinder where its surface is one,
/// with every edge of that face's loops ([`band_edge`]). A face on another surface comes with no
/// edges, since the reading passes it over. `None` where the body gives no surface for a face it
/// has, or no ends for an edge read by them (one not on a circle): a seam without its ends would
/// read as an edge that cuts the band.
#[must_use]
pub fn band_faces(body: &Body) -> Option<Vec<k::BandFace>> {
    let topology = body.topology();
    (0..topology.face_count())
        .map(|f| {
            let Surface::Cylinder { frame: c, radius } = body.face_exact(f)?.surface else {
                return Some(k::BandFace::default());
            };
            let edges = topology.face_edge_loops(f)?.into_iter().flatten();
            let edges = edges.map(|(e, _)| {
                let edge = band_edge(body, usize::try_from(e).unwrap_or(usize::MAX));
                (edge.circle.is_some() || edge.ends.is_some()).then_some(edge)
            });
            Some(k::BandFace { cylinder: Some(k::Round { frame: frame(&c), radius }), edges: edges.collect::<Option<_>>()? })
        })
        .collect()
}
