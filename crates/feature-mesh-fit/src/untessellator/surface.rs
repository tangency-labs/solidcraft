//! The analytic surfaces and their distance and normal at a point (regionGrow.surfaceEval).

use super::geom::*;
use solidcraft_math::det::DetMath;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Plane, Kind::Cylinder, Kind::Cone, Kind::Sphere, Kind::Torus];
    /// Simplest first: the order the classifier prefers (paintCore.ORDER_RANK).
    pub fn rank(self) -> usize {
        self as usize
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::Plane => "plane",
            Kind::Cylinder => "cylinder",
            Kind::Cone => "cone",
            Kind::Sphere => "sphere",
            Kind::Torus => "torus",
        }
    }
    pub fn curved(self) -> bool {
        self != Kind::Plane
    }
    /// Degrees of freedom (paintCore.DOF).
    pub fn dof(self) -> usize {
        match self {
            Kind::Plane => 3,
            Kind::Cylinder => 5,
            Kind::Cone => 6,
            Kind::Sphere => 4,
            Kind::Torus => 7,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Surface {
    Plane { origin: V3, normal: V3 },
    Cylinder { axis: V3, point: V3, radius: f64 },
    Cone { axis: V3, apex: V3, half_angle: f64 },
    Sphere { center: V3, radius: f64 },
    Torus { axis: V3, center: V3, major: f64, minor: f64 },
}

impl Surface {
    pub fn kind(&self) -> Kind {
        match self {
            Surface::Plane { .. } => Kind::Plane,
            Surface::Cylinder { .. } => Kind::Cylinder,
            Surface::Cone { .. } => Kind::Cone,
            Surface::Sphere { .. } => Kind::Sphere,
            Surface::Torus { .. } => Kind::Torus,
        }
    }

    /// The axis, or a plane's normal (used to tell fit starts apart); None for a sphere.
    pub fn direction(&self) -> Option<V3> {
        match *self {
            Surface::Plane { normal, .. } => Some(normal),
            Surface::Cylinder { axis, .. } | Surface::Cone { axis, .. } | Surface::Torus { axis, .. } => Some(axis),
            Surface::Sphere { .. } => None,
        }
    }

    /// Signed distance from the surface.
    pub fn distance(&self, q: V3) -> f64 {
        match *self {
            Surface::Plane { origin, normal } => dot(sub(q, origin), normal),
            Surface::Cylinder { axis, point, radius } => norm(radial(q, point, axis)) - radius,
            Surface::Cone { axis, apex, half_angle } => {
                let d = sub(q, apex);
                let z = dot(d, axis);
                let r = sub(d, scale(axis, z));
                norm(r) * half_angle.det_cos() - z * half_angle.det_sin()
            }
            Surface::Sphere { center, radius } => norm(sub(q, center)) - radius,
            Surface::Torus { axis, center, major, minor } => norm(sub(q, tube_centre(q, axis, center, major))) - minor,
        }
    }

    /// Unit normal at (the point nearest) q.
    pub fn normal(&self, q: V3) -> V3 {
        match *self {
            Surface::Plane { normal, .. } => normal,
            Surface::Cylinder { axis, point, .. } => normalize(radial(q, point, axis)),
            Surface::Cone { axis, apex, half_angle } => {
                let d = sub(q, apex);
                let z = dot(d, axis);
                let r = sub(d, scale(axis, z));
                let rn = norm(r);
                if rn < 1e-12 {
                    return axis;
                }
                let u = scale(r, 1.0 / rn);
                normalize(sub(scale(u, half_angle.det_cos()), scale(axis, half_angle.det_sin())))
            }
            Surface::Sphere { center, .. } => normalize(sub(q, center)),
            Surface::Torus { axis, center, major, .. } => {
                let v = sub(q, tube_centre(q, axis, center, major));
                let vn = norm(v);
                if vn > 1e-12 { scale(v, 1.0 / vn) } else { axis }
            }
        }
    }
}

fn radial(q: V3, point: V3, axis: V3) -> V3 {
    let d = sub(q, point);
    sub(d, scale(axis, dot(d, axis)))
}

/// The point of a torus's spine circle nearest q.
fn tube_centre(q: V3, axis: V3, center: V3, major: f64) -> V3 {
    let r = radial(q, center, axis);
    let rn = norm(r);
    let u = if rn > 1e-12 { scale(r, 1.0 / rn) } else { perp_of(axis) };
    add(center, scale(u, major))
}

/// regionGrow.perpOf: a perpendicular from the axis direction the vector is smallest along.
fn perp_of(a: V3) -> V3 {
    let k = if a[0].abs() < a[1].abs() {
        if a[0].abs() < a[2].abs() { 0 } else { 2 }
    } else if a[1].abs() < a[2].abs() {
        1
    } else {
        2
    };
    let mut e = [0.0; 3];
    e[k] = 1.0;
    normalize(cross(a, e))
}
