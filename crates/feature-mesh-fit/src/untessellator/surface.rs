//! The analytic surfaces and their distance and normal at a point (regionGrow.surfaceEval).

use super::geom::V3;
use solidcraft_math::analytic::Analytic;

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

    /// The same surface as solidcore measures it.
    pub fn analytic(&self) -> Analytic {
        match *self {
            Surface::Plane { origin, normal } => Analytic::Plane { origin, normal },
            Surface::Cylinder { axis, point, radius } => Analytic::Cylinder { axis, point, radius },
            Surface::Cone { axis, apex, half_angle } => Analytic::Cone { axis, apex, half_angle },
            Surface::Sphere { center, radius } => Analytic::Sphere { center, radius },
            Surface::Torus { axis, center, major, minor } => Analytic::Torus { axis, center, major, minor },
        }
    }

    /// The surface solidcore made, as the fitter keeps it.
    pub fn of(s: Analytic) -> Surface {
        match s {
            Analytic::Plane { origin, normal } => Surface::Plane { origin, normal },
            Analytic::Cylinder { axis, point, radius } => Surface::Cylinder { axis, point, radius },
            Analytic::Cone { axis, apex, half_angle } => Surface::Cone { axis, apex, half_angle },
            Analytic::Sphere { center, radius } => Surface::Sphere { center, radius },
            Analytic::Torus { axis, center, major, minor } => Surface::Torus { axis, center, major, minor },
        }
    }

    /// Signed distance from the surface.
    pub fn distance(&self, q: V3) -> f64 {
        self.analytic().signed_distance(q)
    }

    /// Unit normal at (the point nearest) q.
    pub fn normal(&self, q: V3) -> V3 {
        self.analytic().unit_normal(q)
    }
}
