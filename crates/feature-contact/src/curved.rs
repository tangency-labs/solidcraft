//! Parts that are not flat, read from a body for [`cad_geom::curved`], which holds the maths and says
//! what is decided and how exactly. The kernel is asked here only.
use cad_geom::analytic::Analytic;
pub use cad_geom::curved::{Curved, CurvedContact, GAP_EPS};
use cad_geom::curved::{Given, GivenCurve, GivenEdge, GivenFace};
use cad_values::Vec3;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, face_surface};

/// Bodies with more faces or edges are not read.
const MAX_FACES: usize = 512;
const MAX_EDGES: usize = 2048;

/// `body` read as a curved part, once: `None` where a face is not a plane, cylinder, cone, sphere or
/// torus, an edge is not a line or a circular arc, the body is a mesh or a sheet, or anything else is
/// not read (the caller keeps its check on the solids).
pub fn curved(body: &Body) -> Option<Curved> {
    if body.is_mesh() || body.is_surface() || body.face_count() > MAX_FACES || body.edge_count() > MAX_EDGES {
        return None;
    }
    let topology = body.topology();
    let faces: Vec<GivenFace> = (0..body.face_count())
        .map(|f| Some(GivenFace { surface: analytic(face_surface(body, f)?), loops: topology.face_edge_loops(f)? }))
        .collect::<Option<_>>()?;
    let points: Vec<Vec3> = (0..topology.vertex_count()).map(|v| body.vertex_point(v)).collect::<Option<_>>()?;
    let edges: Vec<GivenEdge> = (0..body.edge_count()).map(|e| edge(body, e)).collect::<Option<_>>()?;
    Curved::new(&Given {
        size: body.size(),
        points: &points,
        edges: &edges,
        faces: &faces,
        outward: &|f, p| body.face_normal_at(f, p).ok().flatten(),
        on_face: &|f, p, tol| body.point_lies_on_face(f, p, tol).ok().map(|found| found.is_some()),
    })
}

fn edge(body: &Body, e: usize) -> Option<GivenEdge> {
    let topology = body.topology();
    let faces: Vec<usize> = topology.edge_uses(e)?.map(|u| u.face as usize).collect();
    let faces: [usize; 2] = faces.try_into().ok()?;
    let c = body.edge_curve(e)?;
    let [from, to] = c.interval();
    let curve = match c.kind() {
        EdgeCurveKind::Line => GivenCurve::Line,
        EdgeCurveKind::Circle { center, axis, radius, span } => GivenCurve::Circle { center, axis: axis.vec(), start: c.point(from)?, radius, span },
        // A traced curve may be a circle all the same, and so may a seam given as a spline.
        EdgeCurveKind::Other | EdgeCurveKind::Spline => {
            GivenCurve::Traced((0..=8).map(|i| c.point(from + (to - from) * f64::from(i) / 8.0)).collect::<Option<_>>()?)
        }
        _ => return None,
    };
    Some(GivenEdge { curve, faces, ends: topology.edge_vertices(e)?.map(|v| v as usize) })
}

fn analytic(surface: FaceSurface) -> Analytic {
    match surface {
        FaceSurface::Plane { normal, point } => Analytic::Plane { origin: point.into(), normal: normal.vec().into() },
        FaceSurface::Cylinder { origin, axis, radius } => Analytic::Cylinder { axis: axis.vec().into(), point: origin.into(), radius },
        FaceSurface::Cone { apex, axis, half_angle } => Analytic::Cone { axis: axis.vec().into(), apex: apex.into(), half_angle },
        FaceSurface::Sphere { center, radius } => Analytic::Sphere { center: center.into(), radius },
        FaceSurface::Torus { center, axis, major, minor } => Analytic::Torus { axis: axis.vec().into(), center: center.into(), major, minor },
    }
}

#[cfg(test)]
mod tests;
