//! How solidcore holds each face of a body, for the Surface Types view ([`face_kinds`],
//! [`face_debug`]). Read from the body's record as it is stored: its surface labels, NURBS forms,
//! loops and tolerances. Nothing is measured on the face's shape; whether a definition's bound is
//! proved may take the record's import into the kernel, which proves it (#32919).

use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::brep::blend::{BlendDefinition, ExactNetKindRecord};
use solidcore_record::brep::{Brep, Curve, Loop, Shell, Surface};
use solidcraft_kernel_api::HeldSurface;
pub use solidcraft_kernel_api::face_debug::{BlendKind, CurveKind, FaceDebug, FaceKind, OffsetOf, SplineNet};

use crate::Body;

/// The kind of every face of `b`, in face order. A mesh body has one face, [`FaceKind::Mesh`].
#[must_use]
pub fn face_kinds(b: &Body) -> Vec<FaceKind> {
    if b.is_mesh() {
        return vec![FaceKind::Mesh; b.face_count()];
    }
    if b.held_face_surface(0).is_some() {
        return (0..b.face_count()).map(|f| b.held_face_surface(f).map_or(FaceKind::Other, held_kind)).collect();
    }
    b.record().faces.iter().map(|f| surface_kind(&f.surface)).collect()
}

/// What solidcore keeps about face `face` of `b`; `None` past its faces. A body another kernel
/// holds gives its kind alone, as that kernel names it.
#[must_use]
pub fn face_debug(b: &Body, face: usize) -> Option<FaceDebug> {
    if face >= b.face_count() {
        return None;
    }
    if b.is_mesh() {
        return Some(FaceDebug::of_kind(FaceKind::Mesh));
    }
    if let Some(held) = b.held_face_surface(face) {
        return Some(FaceDebug::of_kind(held_kind(held)));
    }
    let mut out = record_face_debug(b.record(), face)?;
    // How far its net may be from what it stands for, and whether that is proved: an offset's
    // bound (sampled while the face is unchecked), or a fitted face's fit tolerance (#32919).
    if let Some(&(_, tol)) = b.fitted_faces().iter().find(|(f, _)| *f == face) {
        out.bound = Some(tol);
        out.proved = Some(false);
    } else if out.bound.is_some() {
        // proved only once the record's import into the kernel has proved it: a face marked
        // unchecked is not, and an unmarked one is proved by that import (done here if it hasn't
        // been, as for a body made from a record alone, whose import proves every definition or
        // refuses the record), never taken as proved for want of a mark
        out.proved = Some(!b.unchecked_faces().contains(&face) && b.reads_back().is_ok());
    }
    Some(out)
}

/// [`face_debug`] of face `face` of `record`.
fn record_face_debug(record: &Brep, face: usize) -> Option<FaceDebug> {
    let f = record.faces.get(face)?;
    let mut out = FaceDebug::of_kind(surface_kind(&f.surface));
    out.blend = match &f.surface {
        Surface::Blend { definition } => Some(match definition.as_ref() {
            BlendDefinition::Procedural(_) => BlendKind::Procedural,
            BlendDefinition::ExactRound(_) => BlendKind::ExactRound,
            BlendDefinition::Offset(_) => BlendKind::Offset,
            BlendDefinition::BlendOffset(_) => BlendKind::BlendOffset,
        }),
        _ => None,
    };
    if let Surface::Blend { definition } = &f.surface
        && let BlendDefinition::Offset(offset) = definition.as_ref()
    {
        let base = &offset.base;
        let count = |n: u32| usize::try_from(n).unwrap_or(usize::MAX);
        let (degree, points) = ([count(base.u_degree), count(base.v_degree)], [count(base.u_count), count(base.v_count)]);
        let knots = [base.u_knots.len(), base.v_knots.len()];
        out.offset = Some(OffsetOf { distance: offset.distance, base: SplineNet { degree, points, knots, rational: base.weights.is_some() } });
        out.bound = Some(offset.bound);
    }
    out.profile = match &f.surface {
        Surface::PlacedRevolution { profile, .. } => Some(curve_kind(profile)),
        _ => None,
    };
    out.nurbs_form = f.nurbs.is_some();
    out.net = spline_net(f.parameters());
    out.forward = record.shells.iter().find_map(|s| match s {
        Shell::Faces { faces, .. } => faces.iter().find(|o| o.face as usize == face).map(|o| o.forward),
        _ => None,
    });
    out.loops = f.loops.len();
    out.domain = Some(f.domain);
    // How often the face's loops run along each edge: twice is a seam.
    let mut uses: BTreeMap<u32, usize> = BTreeMap::new();
    let mut vertices: BTreeSet<u32> = BTreeSet::new();
    for l in &f.loops {
        match l {
            Loop::Edges { edges } => {
                for e in edges {
                    *uses.entry(e.edge).or_default() += 1;
                }
            }
            Loop::Vertex { vertex } => {
                vertices.insert(*vertex);
            }
        }
    }
    let mut curves: BTreeMap<CurveKind, usize> = BTreeMap::new();
    let mut tolerance: Option<f64> = None;
    let mut widen = |t: f64| {
        if t.is_finite() {
            tolerance = Some(tolerance.map_or(t, |m: f64| m.max(t)));
        }
    };
    for (&e, &n) in &uses {
        let Some(edge) = record.edges.get(e as usize) else { continue };
        *curves.entry(curve_kind(&edge.curve)).or_default() += 1;
        vertices.extend(edge.vertices);
        widen(edge.tolerance);
        if n > 1 {
            out.seam_edges += 1;
        }
    }
    for v in &vertices {
        if let Some(vertex) = record.vertices.get(*v as usize) {
            widen(vertex.tolerance);
        }
    }
    out.edges = uses.len();
    out.vertices = vertices.len();
    out.edge_curves = curves.into_iter().collect();
    out.tolerance = tolerance;
    Some(out)
}

/// The kind a record's surface label names.
fn surface_kind(s: &Surface) -> FaceKind {
    match s {
        Surface::Plane { .. } => FaceKind::Plane,
        Surface::PlaneThrough { .. } => FaceKind::PlaneThrough,
        Surface::Cylinder { .. } => FaceKind::Cylinder,
        Surface::Cone { .. } => FaceKind::Cone,
        Surface::Sphere { .. } => FaceKind::Sphere,
        Surface::BallPatch { .. } => FaceKind::BallPatch,
        Surface::Torus { .. } => FaceKind::Torus,
        Surface::Spline { .. } => FaceKind::Spline,
        Surface::RationalSpline { .. } => FaceKind::Nurbs,
        Surface::PlacedRevolution { .. } => FaceKind::Revolution,
        // a round about a circle is stored as a torus, its definition kept with it (Tickets #8049)
        Surface::Blend { definition } if matches!(definition.as_ref(), BlendDefinition::ExactRound(round) if round.net_kind == ExactNetKindRecord::Torus) => {
            FaceKind::Torus
        }
        Surface::Blend { .. } => FaceKind::Blend,
        Surface::Sweep { .. } => FaceKind::Sweep,
    }
}

/// The kind a record's curve label names.
fn curve_kind(c: &Curve) -> CurveKind {
    match c {
        Curve::Line { .. } => CurveKind::Line,
        Curve::Circle { .. } => CurveKind::Circle,
        Curve::Ellipse { .. } => CurveKind::Ellipse,
        Curve::Polyline { .. } => CurveKind::Polyline,
        Curve::Spline { .. } => CurveKind::Spline,
        Curve::RationalSpline { .. } => CurveKind::Nurbs,
        Curve::SurfaceIntersection { .. } => CurveKind::Intersection,
    }
}

/// The kind another kernel gives a face it holds.
fn held_kind(s: HeldSurface) -> FaceKind {
    match s {
        HeldSurface::Plane { .. } => FaceKind::Plane,
        HeldSurface::Cylinder { .. } => FaceKind::Cylinder,
        HeldSurface::Cone { .. } => FaceKind::Cone,
        HeldSurface::Sphere { .. } => FaceKind::Sphere,
        HeldSurface::Torus { .. } => FaceKind::Torus,
        HeldSurface::Spline => FaceKind::Spline,
        HeldSurface::Other => FaceKind::Other,
    }
}

/// The net of a spline surface, its knots given in full (a degree is knots - points - 1).
fn spline_net(s: &Surface) -> Option<SplineNet> {
    let (u_knots, v_knots, nu, nv, rational) = match s {
        Surface::Spline { u_knots, v_knots, points } => (u_knots, v_knots, points.len(), points.first().map_or(0, Vec::len), false),
        Surface::RationalSpline { u_knots, v_knots, homogeneous } => {
            (u_knots, v_knots, homogeneous.len(), homogeneous.first().map_or(0, Vec::len), true)
        }
        _ => return None,
    };
    let degree = |knots: &Vec<f64>, points: usize| knots.len().saturating_sub(points + 1);
    Some(SplineNet { degree: [degree(u_knots, nu), degree(v_knots, nv)], points: [nu, nv], knots: [u_knots.len(), v_knots.len()], rational })
}

#[cfg(test)]
#[path = "face_debug_tests.rs"]
mod tests;
