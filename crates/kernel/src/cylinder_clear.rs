//! Whether a body's faces are all clear of a round pencil of space, from the body's exact
//! surfaces and edges (never its mesh): the proof a hole callout takes to skip measuring the
//! material in a hole's space (`solidcraft-doc`, `drawing::hole_callout`).

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Curve, Face, Loop, Surface};

use crate::Body;

type V3 = [f64; 3];

/// How far an axis may stray from parallel (radians) and still be taken as parallel.
const PARALLEL: f64 = 1e-9;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: V3) -> Option<V3> {
    let l = len(a);
    (l.is_finite() && l > 1e-12).then(|| [a[0] / l, a[1] / l, a[2] / l])
}

fn along(p: V3, d: V3, t: f64) -> V3 {
    [p[0] + d[0] * t, p[1] + d[1] * t, p[2] + d[2] * t]
}

fn finite(v: V3) -> bool {
    v.iter().all(|x| x.is_finite())
}

impl Body {
    /// Whether every face of this body is proved to lie more than `margin` from the solid
    /// cylinder of `radius` about the axis segment `top` to `bottom`, and no material of the
    /// body is inside it unless the body swallows it: `true` only when proved, `false` for any
    /// doubt (a mesh body, a tolerance not far under `margin`, a surface or edge it does not
    /// read, a failure of the kernel).
    ///
    /// Each face is placed by its exact surface, which holds the face:
    /// - a plane with the whole cylinder on one side of it by more than `margin`;
    /// - a cylinder with an axis parallel to the segment, with the pencil inside it or outside it
    ///   by more than `margin`;
    /// - a plane square to the axis that the segment crosses, by its trim: every edge of the face
    ///   (lines and circles) is more than `radius + margin` from the point `c` where the plane
    ///   meets the axis, so the disc of `radius` about `c` (all the cylinder there is in the
    ///   plane) is wholly in the face or wholly out of it, and the kernel says `c` is not on the
    ///   face (`point_lies_on_face`).
    ///
    /// Nothing else is placed (cone, sphere, torus, spline, a tilted plane across the axis).
    /// The pencil's inside is connected, so with every face clear of it, it is wholly inside
    /// the material or wholly outside it: the caller must have a point of it (on the axis) that
    /// is not in the material to conclude that the body holds none of it.
    pub fn faces_clear_of_cylinder(&self, top: Vec3, bottom: Vec3, radius: f64, margin: f64) -> bool {
        let (top, bottom) = ([top.x, top.y, top.z], [bottom.x, bottom.y, bottom.z]);
        let tol = self.tolerance();
        if self.is_mesh() || !(tol.is_finite() && tol <= margin / 4.0) || !(radius.is_finite() && radius > 0.0 && margin.is_finite() && margin > 0.0)
        {
            return false;
        }
        let record = self.record();
        if !(record.tolerance.is_finite() && record.tolerance <= margin / 4.0) || !finite(top) || !finite(bottom) {
            return false;
        }
        let span = sub(bottom, top);
        let Some(a) = unit(span) else { return false };
        let pencil = Pencil { top, bottom, a, length: len(span), radius, margin };
        record.faces.iter().enumerate().all(|(i, face)| self.face_clear(record, i, face, &pencil))
    }

    fn face_clear(&self, record: &Brep, i: usize, face: &Face, p: &Pencil) -> bool {
        match &face.surface {
            Surface::Plane { origin, u_axis, v_axis } => {
                if !(finite(*origin) && finite(*u_axis) && finite(*v_axis)) {
                    return false;
                }
                let Some(n) = unit(cross(*u_axis, *v_axis)) else { return false };
                // How far the axis's ends are from the plane, and how far the round side goes
                // either way of that.
                let (s_top, s_bottom) = (dot(n, sub(p.top, *origin)), dot(n, sub(p.bottom, *origin)));
                let tilt = len(cross(n, p.a));
                let spread = p.radius * tilt;
                if s_top.min(s_bottom) - spread > p.margin || s_top.max(s_bottom) + spread < -p.margin {
                    return true;
                }
                // A plane across the pencil: only one square to the axis is read, by its trim.
                let cos = dot(n, p.a);
                if !(tilt <= PARALLEL && cos.abs() > 0.5) {
                    return false;
                }
                let c = along(p.top, p.a, -s_top / cos);
                if !finite(c) {
                    return false;
                }
                let near = p.radius + p.margin;
                for l in &face.loops {
                    let Loop::Edges { edges } = l else { return false };
                    for oe in edges {
                        let Some(edge) = usize::try_from(oe.edge).ok().and_then(|k| record.edges.get(k)) else { return false };
                        if !edge_beyond(&edge.curve, c, p.a, near) {
                            return false;
                        }
                    }
                }
                matches!(self.point_lies_on_face(i, Vec3::new(c[0], c[1], c[2]), p.margin), Ok(None))
            }
            Surface::Cylinder { frame, radius } => {
                if !(finite(frame.origin) && finite(frame.x_axis) && finite(frame.y_axis) && radius.is_finite() && *radius > 0.0) {
                    return false;
                }
                let Some(z) = unit(cross(frame.x_axis, frame.y_axis)) else { return false };
                let tilt = len(cross(z, p.a));
                if tilt > PARALLEL {
                    return false;
                }
                let d = len(cross(sub(frame.origin, p.top), p.a));
                let drift = tilt * p.length;
                radius - (d + p.radius + drift) > p.margin || (d - p.radius - drift) - radius > p.margin
            }
            _ => false,
        }
    }
}

/// The pencil: the axis from `top` to `bottom` (unit direction `a`, `length` long), its radius
/// and the margin the faces must clear it by.
struct Pencil {
    top: V3,
    bottom: V3,
    a: V3,
    length: f64,
    radius: f64,
    margin: f64,
}

/// Whether the curve (the whole line or circle it is a piece of) is more than `near` from the
/// point `c` on the axis `a`: a line by its distance, a circle square to the axis by its radius
/// and the distance of its centre from the axis.
fn edge_beyond(curve: &Curve, c: V3, a: V3, near: f64) -> bool {
    match curve {
        Curve::Line { start, end } => {
            if !(finite(*start) && finite(*end)) {
                return false;
            }
            let Some(d) = unit(sub(*end, *start)) else { return false };
            let dist = len(cross(sub(c, *start), d));
            dist.is_finite() && dist > near
        }
        Curve::Circle { frame, radius } => {
            if !(finite(frame.origin) && finite(frame.x_axis) && finite(frame.y_axis) && radius.is_finite() && *radius > 0.0) {
                return false;
            }
            let Some(z) = unit(cross(frame.x_axis, frame.y_axis)) else { return false };
            if len(cross(z, a)) > PARALLEL {
                return false;
            }
            let lateral = len(cross(sub(frame.origin, c), a));
            lateral.is_finite() && (lateral - radius).abs() > near
        }
        _ => false,
    }
}
