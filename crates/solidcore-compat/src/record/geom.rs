// Written for solidcorex. Apache-2.0.
//! The geometry a body record names: frames, unbounded curves and surfaces, and pcurves, as
//! plain data. Nothing here evaluates anything; building geometry is `IS2`.

use super::blend::BlendDefinition;
use super::read::{Fields, R, boolean, fixed, float, floats, list, nest, tagged, unknown_kind};
use super::sweep::SweepDefinition;
use crate::Value;

/// A right-handed frame by an origin and two axes (z is `x_axis` × `y_axis`). The same record
/// is a surface's or curve's placement and a sketch plane in the metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    /// The origin.
    pub origin: [f64; 3],
    /// The x axis.
    pub x_axis: [f64; 3],
    /// The y axis.
    pub y_axis: [f64; 3],
}

impl Frame {
    /// The frame an object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`](super::RecordError) with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["origin", "x_axis", "y_axis"])?;
        Ok(Self {
            origin: f.req("origin", floats)?,
            x_axis: f.req("x_axis", floats)?,
            y_axis: f.req("y_axis", floats)?,
        })
    }
}

/// An unbounded 3D curve, by its parameter `t`.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve {
    /// `start + t (end - start)`.
    Line {
        /// The point at t = 0.
        start: [f64; 3],
        /// The point at t = 1.
        end: [f64; 3],
    },
    /// A circle about the frame's origin, in its x-y plane.
    Circle {
        /// The placement.
        frame: Frame,
        /// The radius.
        radius: f64,
    },
    /// An ellipse about the frame's origin with the radii along x and y.
    Ellipse {
        /// The placement.
        frame: Frame,
        /// The radii along x and y.
        radii: [f64; 2],
    },
    /// Straight segments, segment i over t in [i, i + 1].
    Polyline {
        /// The points.
        points: Vec<[f64; 3]>,
    },
    /// A B-spline.
    Spline {
        /// The full knot vector.
        knots: Vec<f64>,
        /// The control points.
        points: Vec<[f64; 3]>,
    },
    /// A NURBS curve.
    RationalSpline {
        /// The full knot vector.
        knots: Vec<f64>,
        /// The homogeneous control points `[x w, y w, z w, w]`.
        homogeneous: Vec<[f64; 4]>,
    },
    /// The intersection of two surfaces, traced from a leader.
    SurfaceIntersection {
        /// The two surfaces.
        surfaces: Box<[Surface; 2]>,
        /// The polyline or spline the trace starts from; t is its parameter.
        leader: Box<Curve>,
        /// The tolerance of the trace.
        tolerance: f64,
    },
}

impl Curve {
    /// The curve a tagged object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`](super::RecordError) with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        Self::read(v, 0)
    }

    pub(super) fn read(v: &Value, depth: usize) -> R<Self> {
        nest(depth)?;
        let (kind, obj) = tagged(v)?;
        match kind {
            "line" => {
                let f = Fields::of(obj, &["end", "kind", "start"])?;
                Ok(Self::Line {
                    start: f.req("start", floats)?,
                    end: f.req("end", floats)?,
                })
            }
            "circle" => {
                let f = Fields::of(obj, &["frame", "kind", "radius"])?;
                Ok(Self::Circle {
                    frame: f.req("frame", Frame::from_value)?,
                    radius: f.req("radius", float)?,
                })
            }
            "ellipse" => {
                let f = Fields::of(obj, &["frame", "kind", "radii"])?;
                Ok(Self::Ellipse {
                    frame: f.req("frame", Frame::from_value)?,
                    radii: f.req("radii", floats)?,
                })
            }
            "polyline" => {
                let f = Fields::of(obj, &["kind", "points"])?;
                Ok(Self::Polyline {
                    points: f.req("points", |v| list(v, floats))?,
                })
            }
            "spline" => {
                let f = Fields::of(obj, &["kind", "knots", "points"])?;
                Ok(Self::Spline {
                    knots: f.req("knots", |v| list(v, float))?,
                    points: f.req("points", |v| list(v, floats))?,
                })
            }
            "rational_spline" => {
                let f = Fields::of(obj, &["homogeneous", "kind", "knots"])?;
                Ok(Self::RationalSpline {
                    knots: f.req("knots", |v| list(v, float))?,
                    homogeneous: f.req("homogeneous", |v| list(v, floats))?,
                })
            }
            "surface_intersection" => {
                let f = Fields::of(obj, &["kind", "leader", "surfaces", "tolerance"])?;
                Ok(Self::SurfaceIntersection {
                    surfaces: Box::new(
                        f.req("surfaces", |v| fixed(v, |s| Surface::read(s, depth + 1)))?,
                    ),
                    leader: Box::new(f.req("leader", |v| Self::read(v, depth + 1))?),
                    tolerance: f.req("tolerance", float)?,
                })
            }
            other => unknown_kind(other),
        }
    }
}

/// An unbounded surface, by its (u, v).
#[derive(Debug, Clone, PartialEq)]
pub enum Surface {
    /// `origin + u u_axis + v v_axis`.
    Plane {
        /// The origin.
        origin: [f64; 3],
        /// The u axis.
        u_axis: [f64; 3],
        /// The v axis.
        v_axis: [f64; 3],
    },
    /// The plane through three points, as its producer holds them.
    PlaneThrough {
        /// The origin.
        origin: [f64; 3],
        /// The point at u = 1.
        u_point: [f64; 3],
        /// The point at v = 1.
        v_point: [f64; 3],
    },
    /// A cylinder about the frame's z.
    Cylinder {
        /// The placement.
        frame: Frame,
        /// The radius.
        radius: f64,
    },
    /// A cone about the frame's z.
    Cone {
        /// The placement.
        frame: Frame,
        /// The radius at the origin.
        radius_at_origin: f64,
        /// The half angle, radians.
        half_angle: f64,
    },
    /// A sphere about the frame's origin.
    Sphere {
        /// The placement.
        frame: Frame,
        /// The radius.
        radius: f64,
    },
    /// A torus about the frame's z.
    Torus {
        /// The placement.
        frame: Frame,
        /// The major radius.
        major_radius: f64,
        /// The minor radius.
        minor_radius: f64,
        /// Where the meridian angle starts, radians; 0 when the file does not say (every record
        /// written before the field, and a torus that starts on the outer equator).
        tube_start: f64,
    },
    /// A rational patch on the sphere of `center` and `radius`.
    BallPatch {
        /// The sphere's centre.
        center: [f64; 3],
        /// The sphere's radius.
        radius: f64,
    },
    /// A tensor-product B-spline.
    Spline {
        /// The full u knot vector.
        u_knots: Vec<f64>,
        /// The full v knot vector.
        v_knots: Vec<f64>,
        /// The control points, `points[i][j]`, i along u.
        points: Vec<Vec<[f64; 3]>>,
    },
    /// A NURBS surface.
    RationalSpline {
        /// The full u knot vector.
        u_knots: Vec<f64>,
        /// The full v knot vector.
        v_knots: Vec<f64>,
        /// The homogeneous control points `[x w, y w, z w, w]`, `[i][j]`, i along u.
        homogeneous: Vec<Vec<[f64; 4]>>,
    },
    /// A profile revolved about an axis, then mapped by an affine matrix.
    PlacedRevolution {
        /// The profile curve.
        profile: Box<Curve>,
        /// A point of the axis.
        origin: [f64; 3],
        /// The axis direction.
        axis: [f64; 3],
        /// The column-major affine matrix.
        matrix: [[f64; 4]; 4],
        /// Whether u is the profile's parameter (else u and v swap).
        forward: bool,
    },
    /// A blend by its definition.
    Blend {
        /// The definition.
        definition: Box<BlendDefinition>,
    },
    /// A screw-swept wall by its definition (a thread's flank, a coil): a label for its form,
    /// the wall's net.
    Sweep {
        /// The definition.
        definition: Box<SweepDefinition>,
    },
}

impl Surface {
    /// The surface a tagged object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`](super::RecordError) with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        Self::read(v, 0)
    }

    pub(super) fn read(v: &Value, depth: usize) -> R<Self> {
        nest(depth)?;
        let (kind, obj) = tagged(v)?;
        match kind {
            "plane" => {
                let f = Fields::of(obj, &["kind", "origin", "u_axis", "v_axis"])?;
                Ok(Self::Plane {
                    origin: f.req("origin", floats)?,
                    u_axis: f.req("u_axis", floats)?,
                    v_axis: f.req("v_axis", floats)?,
                })
            }
            "plane_through" => {
                let f = Fields::of(obj, &["kind", "origin", "u_point", "v_point"])?;
                Ok(Self::PlaneThrough {
                    origin: f.req("origin", floats)?,
                    u_point: f.req("u_point", floats)?,
                    v_point: f.req("v_point", floats)?,
                })
            }
            "cylinder" => {
                let f = Fields::of(obj, &["frame", "kind", "radius"])?;
                Ok(Self::Cylinder {
                    frame: f.req("frame", Frame::from_value)?,
                    radius: f.req("radius", float)?,
                })
            }
            "cone" => {
                let f = Fields::of(obj, &["frame", "half_angle", "kind", "radius_at_origin"])?;
                Ok(Self::Cone {
                    frame: f.req("frame", Frame::from_value)?,
                    radius_at_origin: f.req("radius_at_origin", float)?,
                    half_angle: f.req("half_angle", float)?,
                })
            }
            "sphere" => {
                let f = Fields::of(obj, &["frame", "kind", "radius"])?;
                Ok(Self::Sphere {
                    frame: f.req("frame", Frame::from_value)?,
                    radius: f.req("radius", float)?,
                })
            }
            "torus" => {
                let f = Fields::of(
                    obj,
                    &[
                        "frame",
                        "kind",
                        "major_radius",
                        "minor_radius",
                        "tube_start",
                    ],
                )?;
                Ok(Self::Torus {
                    frame: f.req("frame", Frame::from_value)?,
                    major_radius: f.req("major_radius", float)?,
                    minor_radius: f.req("minor_radius", float)?,
                    // The one optional number: absent means 0, as in the pin's `serde(default)`.
                    tube_start: f.opt("tube_start", float)?.unwrap_or(0.0),
                })
            }
            "ball_patch" => {
                let f = Fields::of(obj, &["center", "kind", "radius"])?;
                Ok(Self::BallPatch {
                    center: f.req("center", floats)?,
                    radius: f.req("radius", float)?,
                })
            }
            "spline" => {
                let f = Fields::of(obj, &["kind", "points", "u_knots", "v_knots"])?;
                Ok(Self::Spline {
                    u_knots: f.req("u_knots", |v| list(v, float))?,
                    v_knots: f.req("v_knots", |v| list(v, float))?,
                    points: f.req("points", |v| list(v, |r| list(r, floats)))?,
                })
            }
            "rational_spline" => {
                let f = Fields::of(obj, &["homogeneous", "kind", "u_knots", "v_knots"])?;
                Ok(Self::RationalSpline {
                    u_knots: f.req("u_knots", |v| list(v, float))?,
                    v_knots: f.req("v_knots", |v| list(v, float))?,
                    homogeneous: f.req("homogeneous", |v| list(v, |r| list(r, floats)))?,
                })
            }
            "placed_revolution" => {
                let f = Fields::of(
                    obj,
                    &["axis", "forward", "kind", "matrix", "origin", "profile"],
                )?;
                Ok(Self::PlacedRevolution {
                    profile: Box::new(f.req("profile", |v| Curve::read(v, depth + 1))?),
                    origin: f.req("origin", floats)?,
                    axis: f.req("axis", floats)?,
                    matrix: f.req("matrix", |v| fixed(v, floats))?,
                    forward: f.req("forward", boolean)?,
                })
            }
            "blend" => {
                let f = Fields::of(obj, &["definition", "kind"])?;
                Ok(Self::Blend {
                    definition: Box::new(
                        f.req("definition", |v| BlendDefinition::read(v, depth + 1))?,
                    ),
                })
            }
            "sweep" => {
                let f = Fields::of(obj, &["definition", "kind"])?;
                Ok(Self::Sweep {
                    definition: Box::new(
                        f.req("definition", |v| SweepDefinition::read(v, depth + 1))?,
                    ),
                })
            }
            other => unknown_kind(other),
        }
    }
}

/// A pcurve: an edge in its face's surface parameters, a 2D B-spline.
#[derive(Debug, Clone, PartialEq)]
pub enum Curve2 {
    /// A B-spline.
    Spline {
        /// The full knot vector.
        knots: Vec<f64>,
        /// The control points (u, v).
        points: Vec<[f64; 2]>,
    },
    /// A NURBS curve.
    RationalSpline {
        /// The full knot vector.
        knots: Vec<f64>,
        /// The homogeneous control points `[u w, v w, w]`.
        homogeneous: Vec<[f64; 3]>,
    },
}

impl Curve2 {
    /// The pcurve a tagged object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`](super::RecordError) with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let (kind, obj) = tagged(v)?;
        match kind {
            "spline" => {
                let f = Fields::of(obj, &["kind", "knots", "points"])?;
                Ok(Self::Spline {
                    knots: f.req("knots", |v| list(v, float))?,
                    points: f.req("points", |v| list(v, floats))?,
                })
            }
            "rational_spline" => {
                let f = Fields::of(obj, &["homogeneous", "kind", "knots"])?;
                Ok(Self::RationalSpline {
                    knots: f.req("knots", |v| list(v, float))?,
                    homogeneous: f.req("homogeneous", |v| list(v, floats))?,
                })
            }
            other => unknown_kind(other),
        }
    }
}
