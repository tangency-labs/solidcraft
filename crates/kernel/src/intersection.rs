//! Where two bodies meet, each whole or one face of it: the edges SMLib's imprint of the first by
//! the second makes (`capi/include/smlib.h`, "Imprint": each face the tool meets is cut along the
//! intersection). SMLib intersects the faces' surfaces and trims each curve to both faces, so an
//! edge it makes is exactly where they meet: its record curve (a B-spline SMLib fitted within its
//! tolerance, or the line, circle or ellipse it is) on its interval. Which edges are new comes from
//! the imprint's own history: an edge no edge of either operand became.

use solidcore_record::Vec3;
use solidcore_record::brep::{Curve, Curve2, Frame};

use crate::body::{Body, MeshTolerance};
use crate::{KernelError, Result};

/// One edge where two bodies meet.
#[derive(Clone, Debug, PartialEq)]
pub struct MeetingEdge {
    /// The edge's record curve, exactly as SMLib made it.
    pub curve: Curve,
    /// Its interval on `curve`.
    pub interval: [f64; 2],
    /// Its points at the chord tolerance asked for, from its start to its end.
    pub points: Vec<Vec3>,
}

fn failed(what: &str, e: impl crate::Cause) -> KernelError {
    KernelError::smlib(format!("SMLib intersection curve: {what}"), e)
}

/// `body` itself, or its faces `faces` (in its face order) alone as a surface body.
fn part(body: &Body, faces: Option<&[usize]>) -> Result<Body> {
    let Some(faces) = faces else { return Ok(body.clone()) };
    let count = body.record().faces.len();
    if let Some(f) = faces.iter().find(|f| **f >= count) {
        return Err(KernelError::Invalid(format!("the body has no face {f}")));
    }
    if faces.is_empty() {
        return Err(KernelError::Invalid("no face given".into()));
    }
    let taken: Vec<(usize, bool)> = faces.iter().map(|f| (*f, false)).collect();
    crate::surfaces::taken(body, body.record(), &taken)
}

/// Where `a` (or its faces `a_face`) meets `b` (or its faces `b_face`): every edge SMLib's imprint
/// of the one by the other makes, its points at `chord` mm. Empty where they do not meet.
pub fn meeting_edges(a: &Body, a_face: Option<&[usize]>, b: &Body, b_face: Option<&[usize]>, chord: f64) -> Result<Vec<MeetingEdge>> {
    let (a, b) = (part(a, a_face)?, part(b, b_face)?);
    let ta = a.smlib()?.tagged(0).map_err(|e| failed("tag", e))?;
    let tb = b.smlib()?.tagged(1).map_err(|e| failed("tag", e))?;
    let Some(cut) = ta.imprint(&tb).map_err(|e| failed("imprint", e))? else { return Ok(Vec::new()) };
    let history = cut.history().map_err(|e| failed("history", e))?;
    let (body, order) = crate::native::body_from_smlib_ordered(&cut)?;
    let order = order.ok_or_else(|| failed("history", "the imprint's edges cannot be numbered"))?;
    let mesh = body.mesh(&MeshTolerance::chord(chord))?;
    let record = body.record();
    let mut out = Vec::new();
    for (i, edge) in history.edges.iter().enumerate() {
        if !edge.origins.is_empty() {
            continue;
        }
        let at = if order.edges.is_empty() { Some(i) } else { order.edges.get(i).copied() };
        let (Some(e), Some(points)) = (at.and_then(|k| record.edges.get(k)), at.and_then(|k| mesh.edges.get(k))) else {
            return Err(failed("history", format!("edge {i} is not in the imprinted body")));
        };
        out.push(MeetingEdge { curve: e.parameters().clone(), interval: e.interval, points: points.clone() });
    }
    Ok(out)
}

/// Reverse a record curve and remap its interval to keep the same trimmed portion.
pub fn reverse_record_curve(curve: &Curve, [t0, t1]: [f64; 2]) -> (Curve, [f64; 2]) {
    let mirror = |knots: &[f64]| {
        let (a, b) = (knots.first().copied().unwrap_or(0.0), knots.last().copied().unwrap_or(0.0));
        (knots.iter().rev().map(|k| a + b - k).collect::<Vec<_>>(), a + b)
    };
    match curve {
        Curve::Line { start, end } => (Curve::Line { start: *end, end: *start }, [1.0 - t1, 1.0 - t0]),
        Curve::Circle { frame, radius } => (Curve::Circle { frame: flipped(frame), radius: *radius }, [-t1, -t0]),
        Curve::Ellipse { frame, radii } => (Curve::Ellipse { frame: flipped(frame), radii: *radii }, [-t1, -t0]),
        Curve::Polyline { points } => {
            let n = points.len().saturating_sub(1) as f64;
            (Curve::Polyline { points: points.iter().rev().copied().collect() }, [n - t1, n - t0])
        }
        Curve::Spline { knots, points } => {
            let (k, s) = mirror(knots);
            (Curve::Spline { knots: k, points: points.iter().rev().copied().collect() }, [s - t1, s - t0])
        }
        Curve::RationalSpline { knots, homogeneous } => {
            let (k, s) = mirror(knots);
            (Curve::RationalSpline { knots: k, homogeneous: homogeneous.iter().rev().copied().collect() }, [s - t1, s - t0])
        }
        Curve::SurfaceIntersection { surfaces, leader, tolerance } => {
            let (leader, interval) = reverse_record_curve(leader, [t0, t1]);
            (Curve::SurfaceIntersection { surfaces: surfaces.clone(), leader: Box::new(leader), tolerance: *tolerance }, interval)
        }
        // The surface stays; its UV curve runs the other way, on the mirrored knots.
        Curve::OnSurface { surface, uv_curve, domain } => {
            let (uv_curve, s) = reversed_uv(uv_curve, &mirror);
            (Curve::OnSurface { surface: surface.clone(), uv_curve, domain: *domain }, [s - t1, s - t0])
        }
        Curve::OnSurfaceRef { owner, uv_curve, domain } => {
            let (uv_curve, s) = reversed_uv(uv_curve, &mirror);
            (Curve::OnSurfaceRef { owner: *owner, uv_curve, domain: *domain }, [s - t1, s - t0])
        }
    }
}

/// A UV curve run the other way, and the sum of its knot domain's ends (`mirror`'s).
fn reversed_uv(c: &Curve2, mirror: &impl Fn(&[f64]) -> (Vec<f64>, f64)) -> (Curve2, f64) {
    match c {
        Curve2::Spline { knots, points } => {
            let (k, s) = mirror(knots);
            (Curve2::Spline { knots: k, points: points.iter().rev().copied().collect() }, s)
        }
        Curve2::RationalSpline { knots, homogeneous } => {
            let (k, s) = mirror(knots);
            (Curve2::RationalSpline { knots: k, homogeneous: homogeneous.iter().rev().copied().collect() }, s)
        }
    }
}

/// `f` with its y axis turned over, so a circle or ellipse on it runs the other way.
fn flipped(f: &Frame) -> Frame {
    let [x, y, z] = f.y_axis;
    Frame { origin: f.origin, x_axis: f.x_axis, y_axis: [-x, -y, -z] }
}
