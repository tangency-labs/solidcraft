//! What SolidCraft asks of a body scx holds, answered by scx on its own faces and edges.

use scx_brep::{Document, EdgeId, EdgeShape};
use scx_curve::Curve;
use scx_num::vector3d::{Point3, Vec3 as Direction};
use scx_nurbs::Approach;
use solidcraft_kernel_api::{BackendError, HeldCurve, HeldCurveKind};

use crate::body::ScxBody;
use crate::call::with_cx;
use crate::refusal::{fault, sorted};

fn array(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn direction(v: Direction) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The body's own `kind` that the interface names `id`.
fn named<T: Copy>(ids: &[T], id: u64, kind: &str) -> Result<T, BackendError> {
    let found = usize::try_from(id).ok().and_then(|at| ids.get(at));
    found.copied().ok_or_else(|| BackendError::Invalid(format!("the body has no {kind} {id}")))
}

impl ScxBody {
    /// The unit normal of `face` at `point`, out of the material (a sheet's: the way its surface
    /// faces), and `None` for a point off the face.
    pub(crate) fn normal(&self, face: u64, [x, y, z]: [f64; 3]) -> Result<Option<[f64; 3]>, BackendError> {
        let what = "face normal";
        let id = named(&self.ids().faces, face, "face")?;
        let (at, brep) = (Point3::new(x, y, z), self.brep());
        with_cx(what, &Document::default(), |cx| {
            let mut budget = cx.budget();
            if let Some(normal) = scx_bodyq::face_normal_at(brep, id, at, &mut budget, cx.stop).map_err(|e| sorted(what, e.kind(), e))? {
                return Ok(Some(direction(normal)));
            }
            // scx says `None` of a pole too, where the point is on the face.
            let reach = brep.resolution().zone();
            match scx_bodyq::point_on_face(brep, id, at, reach, &mut budget, cx.stop).map_err(|e| sorted(what, e.kind(), e))? {
                Some(_) => Err(BackendError::Invalid(format!("scx {what}: the face has none at ({x:.3}, {y:.3}, {z:.3})"))),
                None => Ok(None),
            }
        })
    }

    /// The curve `edge` runs on, from its start to its end.
    pub(crate) fn curve(&self, edge: u64) -> Result<EdgeCurve, BackendError> {
        let id: EdgeId = named(&self.ids().edges, edge, "edge")?;
        match self.brep().edge(id).map(|e| e.shape()) {
            Some(EdgeShape::Curve { curve, interval }) => Ok(EdgeCurve { curve: curve.clone(), interval: [interval.min(), interval.max()] }),
            _ => Err(fault("edge curve", format_args!("edge {edge} has no curve"))),
        }
    }
}

/// The curve of an edge, over the edge.
#[derive(Debug)]
pub(crate) struct EdgeCurve {
    curve: Curve,
    interval: [f64; 2],
}

impl HeldCurve for EdgeCurve {
    fn interval(&self) -> [f64; 2] {
        self.interval
    }

    fn point(&self, t: f64) -> Option<[f64; 3]> {
        let p = t.is_finite().then(|| self.curve.point(t))?;
        p.is_finite().then(|| array(p))
    }

    fn tangent(&self, t: f64) -> Option<[f64; 3]> {
        let [along] = t.is_finite().then(|| self.curve.jet::<1>(t, Approach::Above).d)?;
        Some(direction(along.normalized()?.as_vec()))
    }

    fn kind(&self) -> HeldCurveKind {
        match &self.curve {
            Curve::Line(_) => HeldCurveKind::Line,
            Curve::Circle(c) => HeldCurveKind::Circle {
                center: array(c.frame().origin()),
                axis: direction(c.frame().z().as_vec() * c.sense().sign()),
                radius: c.radius().mm(),
                span: self.interval[1] - self.interval[0],
            },
            Curve::Ellipse(_) => HeldCurveKind::Ellipse,
            Curve::Nurbs(_) => HeldCurveKind::Spline,
            _ => HeldCurveKind::Other,
        }
    }
}
