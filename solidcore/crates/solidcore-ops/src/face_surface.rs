//! A body face's exact surface, for an application: what the face is ([`Exact`]: its analytic
//! label, the torus a round of the exact circle class is, a blend by its definition, or its
//! NURBS), and on it, in the face's own (u, v), its point, its unit normal and the point of it
//! nearest a given point from a guess. A blend is evaluated on its definition S, rebuilt from the
//! record and its net certified again; the nearest point is a bounded Newton iteration, refused
//! when it does not settle. The kernel computes every value (`surface::face_evaluation`); this
//! module reads the record and converts.

use solidcore::kernel::Kernel;
use solidcore::surface::face_evaluation as fe;
use solidcore::surface::face_surface::{face_surface, FaceSurface as KernelFace};
use solidcore::surface::implicit::{normal_toward, recognised_implicit, AnalyticSupport, Implicit};
use solidcore::surface::procedural_blend::convert::definition_surface;
use solidcore::surface::surface::{Surface as KernelSurface, SurfaceKind};
use solidcore_record::brep::{Brep, Loop, Surface};

use crate::error::{Error, Result};
use crate::session::{run, Answer};

/// Whether the natural orientations of two qualified coplanar supports oppose.
pub fn opposed(
    face: &solidcore_record::brep::Face,
    support: &solidcore_record::brep::Face,
) -> Result<bool> {
    let evaluator = |surface: &Surface| {
        let surface = solidcore_convert::surface(surface).map_err(|_| Error::Argument)?;
        solidcore::eval::SurfaceEval::new(&surface).map_err(|_| Error::Argument)
    };
    let a = evaluator(&face.surface)?;
    let b = evaluator(&support.surface)?;
    a.opposed_to(face.domain, &b, support.domain)
        .ok_or(Error::Argument)
}

/// Give a planar tensor face an analytic support, projecting its existing
/// boundary curves without changing their intervals or weights.
pub fn planar_tensor(
    face: &mut solidcore_record::brep::Face,
    edges: &[solidcore_record::brep::Edge],
) -> Result<bool> {
    use solidcore::eval::planar_tensor::PlanarTensor;
    let surface = solidcore_convert::surface(&face.surface).map_err(|_| Error::Argument)?;
    let evaluator = solidcore::eval::SurfaceEval::new(&surface).map_err(|_| Error::Argument)?;
    let Some(plane) = PlanarTensor::of(&evaluator, face.domain) else {
        return Ok(false);
    };
    let mut loops = face.loops.clone();
    let mut curves = Vec::new();
    for boundary in &mut loops {
        let Loop::Edges { edges: uses } = boundary else {
            return Err(Error::Argument);
        };
        for edge_use in uses {
            let edge = edges.get(edge_use.edge as usize).ok_or(Error::Argument)?;
            let curve = solidcore_convert::curve(&edge.curve).map_err(|_| Error::Argument)?;
            let pcurve = plane.parameter_curve(curve).ok_or(Error::Argument)?;
            edge_use.pcurve = solidcore_convert::record_curve2(pcurve.clone());
            curves.push(pcurve);
        }
    }
    let domain = PlanarTensor::parameter_box(curves.iter()).ok_or(Error::Argument)?;
    let xyz = |p: solidcore::Vec3| [p.x, p.y, p.z];
    face.nurbs = None;
    face.surface = Surface::Plane {
        origin: xyz(plane.origin),
        u_axis: xyz(plane.u),
        v_axis: xyz(plane.v),
    };
    face.domain = domain;
    face.loops = loops;
    Ok(true)
}

/// Exact spline evaluator and parameter map for a native surface record.
pub fn eval_surface(
    surface: &Surface,
    domain: [[f64; 2]; 2],
) -> Result<(
    solidcore::eval::plan::EvalSurface,
    solidcore::eval::surface_plan::Params,
)> {
    let surface = solidcore_convert::surface(surface).map_err(|_| Error::Argument)?;
    solidcore::eval::surface_plan::eval_surface(&surface, domain).map_err(|error| match error {
        solidcore::eval::EvalError::Unsupported(_) => {
            Error::Unsupported("the face has no supported exact evaluator")
        }
        other => Error::Record(other.to_string()),
    })
}

/// Resolve a point on a qualified chart, retaining the unwrapped branch near a hint.
pub fn chart_parameters(
    surface: &solidcore::eval::plan::EvalSurface,
    point: solidcore_record::Vec3,
    near: Option<[f64; 2]>,
    tolerance: f64,
) -> Option<[f64; 2]> {
    solidcore::eval::plan::uv::qualified_parameters(
        surface,
        solidcore_convert::vec3(point),
        near,
        tolerance,
    )
}

/// Verify that one outer trim follows all sides of the chart rectangle.
pub fn rectangular_trim(face: &solidcore_record::brep::Face, span: [[f64; 2]; 2]) -> bool {
    let [Loop::Edges { edges }] = face.loops.as_slice() else {
        return false;
    };
    let curves: Vec<_> = edges
        .iter()
        .map(|edge| solidcore_convert::curve2(&edge.pcurve))
        .collect();
    solidcore::eval::planar_tensor::rectangular_trim(&curves, span)
}

/// What a face's exact surface is.
#[derive(Clone, Debug, PartialEq)]
pub enum Exact {
    /// An analytic surface, as the record labels it (a plane, cylinder, cone, sphere, torus, ball
    /// patch or revolution); the face's (u, v) are its NURBS form's.
    Label(Surface),
    /// A round of the exact circle class: the torus its definition gives.
    Torus {
        /// The torus's centre.
        centre: [f64; 3],
        /// Its unit axis.
        axis: [f64; 3],
        /// The major radius: the circle the ball's centre runs on.
        major: f64,
        /// The minor radius: the ball's.
        minor: f64,
    },
    /// A blend by its definition S, its net within `bound` of it (0 for an exact round).
    Blend {
        /// The net's certified bound from S.
        bound: f64,
    },
    /// A B-spline or NURBS surface that is exactly one of the analytic surfaces (a plane,
    /// cylinder, cone, sphere or torus, its whole net proved on it; a plane's normal is on the
    /// side of the face's own normal): the face's
    /// (u, v) stay its NURBS's.
    Recognised(Analytic),
    /// A B-spline or NURBS surface: the face is its NURBS.
    Nurbs,
}

/// The point of a face's surface nearest a given point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Closest {
    /// Its (u, v), the face's.
    pub uv: [f64; 2],
    /// The point.
    pub point: [f64; 3],
    /// Its distance from the given point.
    pub distance: f64,
}

/// A body face's exact surface ([`FaceSurface::of`]).
#[derive(Debug)]
pub struct FaceSurface {
    face: KernelFace,
    exact: Exact,
}

/// The analytic surface a spline face's surface exactly is: the whole net proved on a plane,
/// cylinder, cone, sphere or torus ([`recognised_implicit`]), not sampled. The face's (u, v)
/// stay its NURBS's, whatever the analytic surface's own parameters. A surface only near one
/// is none, as is a revolution or extrusion of any other shape, and a recogniser that fails
/// is none too: the face stays its NURBS.
fn recognised(k: &Kernel, surface: &KernelSurface) -> Option<Analytic> {
    match surface.kind() {
        SurfaceKind::BSpline(net) => analytic_of_implicit(&recognised_implicit(k, net)?),
        _ => analytic_of(surface),
    }
}

/// The numbers of a surface that is a plane, cylinder, cone, sphere or torus (`None`: any
/// other, or numbers that are not finite).
fn analytic_of(surface: &KernelSurface) -> Option<Analytic> {
    analytic_of_implicit(&AnalyticSupport::of(surface)?.implicit())
}

/// The numbers of an implicit surface's data (`None`: numbers that are not finite).
fn analytic_of_implicit(implicit: &Implicit) -> Option<Analytic> {
    use solidcore::query::same_surface::Analytic as K;
    let v = |p: solidcore::Vec3| [p.x, p.y, p.z];
    Some(match K::from_implicit(implicit)? {
        K::Plane { point, normal } => Analytic::Plane {
            point: v(point),
            normal: v(normal),
        },
        K::Cylinder {
            origin,
            axis,
            radius,
        } => Analytic::Cylinder {
            origin: v(origin),
            axis: v(axis),
            radius,
        },
        K::Cone {
            apex,
            axis,
            half_angle,
        } => Analytic::Cone {
            apex: v(apex),
            axis: v(axis),
            half_angle,
        },
        K::Sphere { centre, radius } => Analytic::Sphere {
            centre: v(centre),
            radius,
        },
        K::Torus {
            centre,
            axis,
            major,
            minor,
        } => Analytic::Torus {
            centre: v(centre),
            axis: v(axis),
            major,
            minor,
        },
        // (a kind this crate does not name yet: not reported)
        _ => return None,
    })
}

// ([f64; 3] answers through measure.rs's impl.)
impl Answer for Closest {}

fn triple(p: solidcore::Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

impl FaceSurface {
    /// Face `face` of `record`'s exact surface. A blend's definition is rebuilt from the record
    /// and its net, the face's NURBS form, certified against it again.
    ///
    /// # Errors
    ///
    /// [`Error::Argument`] for a face past the record's, or a record the conversion refuses;
    /// [`Error::Unsupported`] for a face whose (u, v) are its label's own (an analytic label with
    /// no NURBS form, whose parameters are not the kernel's); [`Error::DefinitionNotCertified`]
    /// for a blend whose net its definition does not certify; the kernel's refusals.
    pub fn of(record: &Brep, face: usize) -> Result<FaceSurface> {
        let f = record.faces.get(face).ok_or(Error::Argument)?;
        let conv = |s: &Surface| solidcore_convert::surface(s).map_err(|_| Error::Argument);
        // A blend is built on its net; a label on its form; a ball patch's loops, which the
        // kernel certifies on its sphere.
        let (label, form, definition) = match (&f.surface, &f.nurbs) {
            (Surface::Blend { definition }, Some(net)) => (
                conv(net)?,
                None,
                Some(solidcore_convert::blend::blend(definition)),
            ),
            (Surface::Blend { .. } | Surface::Sweep { .. }, None) => return Err(Error::Argument),
            // A sweep is built on its net (its definition is not yet given back).
            (Surface::Sweep { .. }, Some(net)) => (conv(net)?, None, None),
            (label, form) => (conv(label)?, form.as_ref().map(conv).transpose()?, None),
        };
        let mut boundary = Vec::new();
        if matches!(f.surface, Surface::BallPatch { .. }) {
            for l in &f.loops {
                if let Loop::Edges { edges } = l {
                    for u in edges {
                        let e = record.edges.get(u.edge as usize).ok_or(Error::Argument)?;
                        boundary.push(
                            solidcore_convert::curve(e.nurbs.as_ref().unwrap_or(&e.curve))
                                .map_err(|_| Error::Argument)?,
                        );
                    }
                }
            }
        }
        let domain = f.domain;
        let labelled = !matches!(
            f.surface,
            Surface::Spline { .. }
                | Surface::RationalSpline { .. }
                | Surface::Blend { .. }
                | Surface::Sweep { .. }
        );
        let surface_label = f.surface.clone();
        run("face_surface::of", move |k: &mut Kernel| {
            let mut made = face_surface(k, &label, form.as_ref(), domain, &boundary)?;
            if !made.trims {
                return Ok(Err(Error::Unsupported(
                    "a face whose (u, v) are its label's own",
                )));
            }
            let exact = match &definition {
                Some(definition) => match definition_surface(k, definition, &made.surface)? {
                    Ok(surface) => {
                        made.surface = surface;
                        match fe::circle_round_torus(k, &made)? {
                            Some(t) => Exact::Torus {
                                centre: triple(t.centre),
                                axis: triple(t.axis),
                                major: t.major,
                                minor: t.minor,
                            },
                            None => Exact::Blend {
                                bound: made.surface.certified_bound(),
                            },
                        }
                    }
                    Err(eps) => {
                        return Ok(Err(Error::DefinitionNotCertified { face, eps }));
                    }
                },
                None if labelled => Exact::Label(surface_label),
                None => match recognised(k, &made.surface) {
                    Some(a) => Exact::Recognised(a),
                    None => Exact::Nurbs,
                },
            };
            Ok(Ok(FaceSurface { face: made, exact }))
        })?
        .map(FaceSurface::with_plane_normal_along_face)
    }

    /// A recognised plane's normal turned to the side of the face's own normal
    /// (`dS/du x dS/dv`, at the middle of its (u, v) box), as the face's NURBS runs.
    fn with_plane_normal_along_face(mut self) -> Self {
        let [[u0, u1], [v0, v1]] = self.domain();
        let own = self.normal([u0.midpoint(u1), v0.midpoint(v1)]);
        if let (Exact::Recognised(Analytic::Plane { normal, .. }), Ok(own)) = (&mut self.exact, own)
        {
            let v = |a: [f64; 3]| solidcore::Vec3::new(a[0], a[1], a[2]);
            let turned = normal_toward(v(*normal), v(own));
            *normal = [turned.x, turned.y, turned.z];
        }
        self
    }

    /// What the face's exact surface is.
    #[must_use]
    pub fn exact(&self) -> &Exact {
        &self.exact
    }

    /// The face's parameter box, `[[u0, u1], [v0, v1]]`, in its own (u, v).
    #[must_use]
    pub fn domain(&self) -> [[f64; 2]; 2] {
        fe::face_domain(&self.face)
    }

    /// The point at the face's (u, v).
    ///
    /// # Errors
    ///
    /// The kernel's refusal of the evaluation.
    pub fn point(&self, uv: [f64; 2]) -> Result<[f64; 3]> {
        run("face_surface::point", |k| {
            fe::point(k, &self.face, uv).map(triple)
        })
    }

    /// The unit normal at the face's (u, v), `∂S/∂u × ∂S/∂v` made unit.
    ///
    /// # Errors
    ///
    /// [`Error::Degenerate`] where the partials are parallel; the kernel's refusal of the
    /// evaluation.
    pub fn normal(&self, uv: [f64; 2]) -> Result<[f64; 3]> {
        run("face_surface::normal", |k| {
            fe::normal(k, &self.face, uv).map(triple)
        })
    }

    /// The point of the face's surface nearest `p`, from the guess `guess` (the face's (u, v)),
    /// within the face's parameter box: a bounded Newton iteration
    /// (`face_evaluation::MAX_NEAREST_STEPS` steps).
    ///
    /// # Errors
    ///
    /// The kernel's `NotConverged` past its steps, as [`Error::Status`]; [`Error::Degenerate`];
    /// the kernel's refusal of the evaluations.
    pub fn closest_point(&self, p: [f64; 3], guess: [f64; 2]) -> Result<Closest> {
        let p = solidcore::Vec3::new(p[0], p[1], p[2]);
        run("face_surface::closest_point", |k| {
            fe::nearest(k, &self.face, p, guess).map(|n| Closest {
                uv: n.uv,
                point: triple(n.point),
                distance: n.distance,
            })
        })
    }

    /// The point of the face's surface nearest `p`, searched from the middle of the face's
    /// parameter box (the kernel's seed): [`Self::closest_point`] without a guess.
    ///
    /// # Errors
    ///
    /// As [`Self::closest_point`].
    pub fn closest_point_from_middle(&self, p: [f64; 3]) -> Result<Closest> {
        let p = solidcore::Vec3::new(p[0], p[1], p[2]);
        run("face_surface::closest_point_from_middle", |k| {
            fe::nearest_from_middle(k, &self.face, p).map(|n| Closest {
                uv: n.uv,
                point: triple(n.point),
                distance: n.distance,
            })
        })
    }
}

/// An analytic surface by its parameters, for [`same_surface`] (the kernel's
/// `query::same_surface::Analytic`). Directions need not be unit.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Analytic {
    /// The plane through `point` with normal `normal` (either way round).
    Plane {
        /// A point of the plane.
        point: [f64; 3],
        /// Its normal.
        normal: [f64; 3],
    },
    /// The cylinder of radius `radius` about the line through `origin` along `axis`.
    Cylinder {
        /// A point of the axis.
        origin: [f64; 3],
        /// The axis's direction (either way round).
        axis: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// The cone with apex `apex`, axis `axis` pointing into the cone, and half-angle
    /// `half_angle` (radians).
    Cone {
        /// The apex.
        apex: [f64; 3],
        /// The axis, pointing into the cone.
        axis: [f64; 3],
        /// The half-angle, in radians.
        half_angle: f64,
    },
    /// The sphere of radius `radius` about `centre`.
    Sphere {
        /// The centre.
        centre: [f64; 3],
        /// The radius.
        radius: f64,
    },
    /// The torus about the line through `centre` along `axis`: its ring (major) and tube
    /// (minor) radii.
    Torus {
        /// The centre of the ring.
        centre: [f64; 3],
        /// The axis (either way round).
        axis: [f64; 3],
        /// The ring's radius.
        major: f64,
        /// The tube's radius.
        minor: f64,
    },
}

impl Analytic {
    fn kernel(self) -> solidcore::query::same_surface::Analytic {
        use solidcore::query::same_surface::Analytic as K;
        let v = |p: [f64; 3]| solidcore::Vec3::new(p[0], p[1], p[2]);
        match self {
            Self::Plane { point, normal } => K::Plane {
                point: v(point),
                normal: v(normal),
            },
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => K::Cylinder {
                origin: v(origin),
                axis: v(axis),
                radius,
            },
            Self::Cone {
                apex,
                axis,
                half_angle,
            } => K::Cone {
                apex: v(apex),
                axis: v(axis),
                half_angle,
            },
            Self::Sphere { centre, radius } => K::Sphere {
                centre: v(centre),
                radius,
            },
            Self::Torus {
                centre,
                axis,
                major,
                minor,
            } => K::Torus {
                centre: v(centre),
                axis: v(axis),
                major,
                minor,
            },
        }
    }
}

/// Whether `a` and `b` are one surface within `tol` inside the box from `min` to `max`
/// (`solidcore::query::same_surface::same_surface`): cones (a cylinder is one of half-angle
/// 0), spheres and tori by the definitions the boolean compares them by, planes when every point
/// of either inside the box surely lies within `tol` of the other; surfaces of two kinds never.
/// The test whether two faces anywhere on two bodies lie on one surface, with the bodies' box.
///
/// # Errors
///
/// [`Error::Refused`] for a `tol` that is negative or not finite, a box that is empty, not
/// finite or of no extent, a number that is not finite, a direction of zero length, or a cone's
/// half-angle of a right angle or more.
pub fn same_surface(
    a: Analytic,
    b: Analytic,
    tol: f64,
    min: [f64; 3],
    max: [f64; 3],
) -> Result<bool> {
    let region = solidcore::geom::extent3d::Extent3d::from_bounds(
        min[0], min[1], min[2], max[0], max[1], max[2],
    );
    solidcore::query::same_surface::same_surface(&a.kernel(), &b.kernel(), tol, &region)
        .map_err(crate::error::status)
}

/// The analytic surface `found` (a plane, cylinder, cone, sphere or torus a reader recognised in a
/// face's NURBS) rebuilt on `form`, that NURBS as written, so a written face reads back to the same
/// numbers (#24663): the kernel's `AnalyticSupport::build`, which proves that `form` lies on `found`
/// and evaluates as it at its own parameters, keeps `found`'s placement, radii and semi-angle, and
/// takes `form` as its NURB. `None` where `found` has no analytic support.
///
/// # Errors
/// The kernel's: `form` off `found` or not its parametrisation, those of the recognisers and
/// evaluations, a cancellation.
pub fn analytic_on_written_form(
    k: &Kernel,
    form: solidcore::nurbs::b_spline_surface::BSplineSurface,
    found: &solidcore::surface::surface::Surface,
) -> solidcore::Result<Option<solidcore::surface::surface::Surface>> {
    match AnalyticSupport::of(found) {
        Some(support) => support.build(k, form).map(Some),
        None => Ok(None),
    }
}
