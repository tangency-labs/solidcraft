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
use solidcore::surface::procedural_blend::convert::definition_surface;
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
            edge_use.pcurve = solidcore_convert::record_curve2(pcurve.clone()).into();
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
    solidcore::eval::plan::uv::qualified_parameters(surface, point, near, tolerance)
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
        let (label, form, definition) = match (&f.surface, f.nurbs.as_deref()) {
            (Surface::Blend { definition }, Some(net)) => (
                conv(net)?,
                None,
                Some(solidcore_convert::blend::blend(definition)),
            ),
            (Surface::Blend { .. } | Surface::Sweep { .. }, None) => return Err(Error::Argument),
            // A sweep is built on its net (its definition is not yet given back).
            (Surface::Sweep { .. }, Some(net)) => (conv(net)?, None, None),
            (label, form) => (conv(label)?, form.map(conv).transpose()?, None),
        };
        let mut boundary = Vec::new();
        if matches!(f.surface, Surface::BallPatch { .. }) {
            for l in &f.loops {
                if let Loop::Edges { edges } = l {
                    for u in edges {
                        let e = record.edges.get(u.edge as usize).ok_or(Error::Argument)?;
                        boundary.push(
                            solidcore_convert::curve(e.nurbs.as_deref().unwrap_or(&e.curve))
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
                None => Exact::Nurbs,
            };
            Ok(Ok(FaceSurface { face: made, exact }))
        })?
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

    /// The point [`FaceSurface::principal_curvatures`] reads at the face's (u, v):
    /// [`FaceSurface::point`], but for an offset sheet the point of its definition, not its net's.
    ///
    /// # Errors
    ///
    /// The kernel's refusal of the evaluation.
    pub fn curvature_point(&self, uv: [f64; 2]) -> Result<[f64; 3]> {
        run("face_surface::curvature_point", |k| {
            fe::curvature_point(k, &self.face, uv).map(triple)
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

    /// The two principal curvatures `[k1, k2]` (1/mm, `k1 >= k2`) at the face's (u, v), signed
    /// positive where the surface bends towards [`Self::normal`]: the exact surface's, so a
    /// blend's are its definition's, not its net's.
    ///
    /// # Errors
    ///
    /// The kernel's refusal at a singular point (a pole, an apex), where the fundamental forms
    /// degenerate, or of the evaluation.
    pub fn principal_curvatures(&self, uv: [f64; 2]) -> Result<[f64; 2]> {
        run("face_surface::principal_curvatures", |k| {
            fe::principal_curvatures(k, &self.face, uv)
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

/// The plane of a spline face whose complete positive-weight control hull is planar
/// to roundoff and which covers that plane without folding back on itself: a folded sheet
/// lies in one plane too, but has more area than its outline encloses, so it isn't a flat
/// side. The record and its parameter curves are unchanged. `forward` is the face's
/// orientation in its shell, relative to the spline's natural normal.
///
/// # Errors
///
/// [`Error::Argument`] for a missing face or a surface the conversion refuses.
pub fn spline_plane(
    record: &Brep,
    face: usize,
    forward: bool,
) -> Result<Option<crate::datum::Plane>> {
    use solidcore::eval::planar_tensor::PlanarTensor;
    let face = record.faces.get(face).ok_or(Error::Argument)?;
    if !matches!(
        face.surface,
        Surface::Spline { .. } | Surface::RationalSpline { .. }
    ) {
        return Ok(None);
    }
    let surface = solidcore_convert::surface(&face.surface).map_err(|_| Error::Argument)?;
    let evaluator = solidcore::eval::SurfaceEval::new(&surface).map_err(|_| Error::Argument)?;
    Ok(PlanarTensor::of(&evaluator, face.domain)
        .filter(|_| PlanarTensor::runs_one_way(&evaluator))
        .map(|plane| crate::datum::Plane {
            origin: triple(plane.origin),
            normal: triple(plane.oriented_normal(forward)),
            x: triple(plane.u),
        }))
}

/// The torus a face's B-spline or NURBS surface is ([`spline_torus`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplineTorus {
    /// The centre of the ring.
    pub centre: [f64; 3],
    /// The axis.
    pub axis: [f64; 3],
    /// The ring's radius, above 0.
    pub major: f64,
    /// The tube's radius.
    pub minor: f64,
    /// Whether the face lies on the part of the torus past its axis from its tube's centre:
    /// the lemon of a spindle torus (its tube wider than its ring).
    pub past_axis: bool,
}

/// The torus face `face` of `record` lies on, where the record holds its surface as a
/// B-spline or NURBS surface: the kernel's
/// [`torus_of`](solidcore::surface::recognise::torus_of) over the face's parameter box, read
/// off the surface's circles and proved on that part of it to the rounding of its stored
/// points, or else fitted to it and holding every point of a dense grid within the model's
/// zone tolerance (a surface written with fewer digits). A surface farther than that from a
/// torus is none. `None` for a face the record holds as another surface, and for a surface
/// that is no torus by either step.
///
/// # Errors
///
/// [`Error::Argument`] for a face past the record's, or a surface the conversion refuses; the
/// kernel's refusals.
pub fn spline_torus(record: &Brep, face: usize) -> Result<Option<SplineTorus>> {
    use solidcore::surface::implicit::Implicit;
    let f = record.faces.get(face).ok_or(Error::Argument)?;
    if !matches!(
        f.surface,
        Surface::Spline { .. } | Surface::RationalSpline { .. }
    ) {
        return Ok(None);
    }
    let label = solidcore_convert::surface(&f.surface).map_err(|_| Error::Argument)?;
    let domain = f.domain;
    run("face_surface::spline_torus", move |k: &mut Kernel| {
        let made = face_surface(k, &label, None, domain, &[])?;
        Ok(
            match solidcore::surface::recognise::torus_of(k, &made.surface, &made.uv_domain)? {
                Some(solidcore::surface::recognise::RecognisedTorus {
                    implicit:
                        Implicit::Torus {
                            centre,
                            axis,
                            major,
                            minor,
                        },
                    past_axis,
                    ..
                }) => Some(SplineTorus {
                    centre: triple(centre),
                    axis: triple(axis),
                    major,
                    minor,
                    past_axis,
                }),
                _ => None,
            },
        )
    })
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
    pub(crate) fn kernel(self) -> solidcore::query::same_surface::Analytic {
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

/// The plane a face surface lies in: a plane's own, or that of a B-spline, polynomial or rational,
/// whose whole control net lies in one to the rounding of its stored points
/// (`solidcore::surface::implicit::plane_of_net`). The surface then lies in it too, by the convex
/// hull of its net, so a file that writes its flat faces as splines is read as one that writes
/// planes. `None` for any other surface, for a net bowed or twisted by more than that rounding
/// (however large the face's tolerance), and for one with a weight that is not positive, whose
/// surface can leave its net's hull.
#[must_use]
pub fn support_plane(surface: &Surface) -> Option<Analytic> {
    use crate::surface_cvs::{kernel_surface, RecordNet};
    use solidcore::nurbs::b_spline_surface::BSplineSurface;
    use solidcore::surface::implicit::{plane_of_net, Implicit};
    let (u, v, net) = match surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => {
            let surface = solidcore_convert::surface(surface).ok()?;
            return match solidcore::geom::datum::surface::analytic_of(&surface).ok()? {
                solidcore::geom::datum::Analytic::Plane { point, normal } => {
                    Some(Analytic::Plane {
                        point: triple(point),
                        normal: triple(normal),
                    })
                }
                _ => None,
            };
        }
        Surface::Spline {
            u_knots,
            v_knots,
            points,
        } => (u_knots, v_knots, RecordNet::Plain(points)),
        Surface::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => (u_knots, v_knots, RecordNet::Rational(homogeneous)),
        _ => return None,
    };
    net.hull_box()?;
    let form = kernel_surface(u, v, net).ok()?;
    match plane_of_net(&BSplineSurface::from_gw_nurb(&form)).ok()?? {
        Implicit::Plane { origin, normal } => Some(Analytic::Plane {
            point: triple(origin),
            normal: triple(normal),
        }),
        _ => None,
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

/// Whether two revolved face surfaces (`PlacedRevolution` or `RationalSpline` recognised as a
/// revolution, adjusting outward-normal parity when recognition reverses the natural normal) lie
/// on the same surface of revolution with the same outward side (`a_out`, `b_out`) within `tol`
/// (`solidcore::query::same_surface::same_revolution`).
///
/// # Errors
///
/// [`Error::Argument`] if either surface cannot convert; [`Error::Refused`] for a negative or
/// non-finite tolerance.
pub fn same_revolution(
    a: &Surface,
    a_out: bool,
    b: &Surface,
    b_out: bool,
    tol: f64,
) -> Result<bool> {
    let a = solidcore_convert::surface(a).map_err(|_| Error::Argument)?;
    let b = solidcore_convert::surface(b).map_err(|_| Error::Argument)?;
    solidcore::query::same_surface::same_revolution(&a, a_out, &b, b_out, tol)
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

/// Whether `surface` passes the kernel's own check of a surface and its base classes
/// (`Surface::assert_valid`), the one a body's check makes of each of its faces: for a reader that
/// can choose between two surfaces for a face, before it takes one the body's check would refuse.
///
/// # Errors
/// The kernel's: those of the evaluations the check makes, a cancellation.
pub fn passes_its_own_check(
    k: &Kernel,
    surface: &solidcore::surface::surface::Surface,
) -> solidcore::Result<bool> {
    surface.assert_valid(k, None, 0, solidcore::geom::assert_array::ObjectKey(1))
}

/// Whether face `f` of `b` passes the tests a body's check makes of it at a periodic surface's
/// seam (`SmFace::Test` 29, 31 and 36): for a reader that can choose between two surfaces for a
/// face that is already in its body.
///
/// # Errors
/// The kernel's: those of the seam's classification that the check does not ignore, a cancellation.
pub fn passes_its_seam_tests(
    k: &Kernel,
    b: &mut solidcore::topology::Brep,
    f: solidcore::topology::FaceId,
) -> solidcore::Result<bool> {
    Ok(solidcore::topology::face::p4::face_seam_problem(k, b, f)?.is_clear())
}

/// Whether every edge of face `f` of `b` lies on the face's surface within the edge's tolerance, by
/// the gap a body's check measures (`SmBrep::Test` 4, "Edge/Surface gap"): for the same reader.
///
/// # Errors
/// The kernel's: those of the face's edge uses and of the gap's calculation, a cancellation.
pub fn its_edges_lie_on_it(
    k: &Kernel,
    b: &mut solidcore::topology::Brep,
    f: solidcore::topology::FaceId,
) -> solidcore::Result<bool> {
    use solidcore::topology::{edge, edgeuse::p1 as edgeuse, face::p2 as face};
    let Some(faceuse) = face::upward_faceuse(b, f)? else {
        return Ok(false);
    };
    for eu in edgeuse::faceuse_edgeuses(b, faceuse, false, None)? {
        let Some(e) = edgeuse::edge(b, eu)? else {
            continue;
        };
        let tolerance = edge::tolerance(b, e)?;
        if edgeuse::max_edge_face_gap(k, b, eu, false)?.is_some_and(|gap| gap.gap_3d > tolerance) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether face `f` of `b` lies under its edges and vertices as a body's check measures them:
/// every edge within its tolerance of the surface ([`its_edges_lie_on_it`], `SmBrep::Test` 4) and
/// every vertex within half its tolerance (`SmBrep::Test` 1 and 3, "Vertex/Face gap across
/// Edgeuse"): for a reader that chooses between two surfaces for a face, to take the one its edges
/// and vertices were made on.
///
/// # Errors
/// The kernel's: those of the face's edge and vertex uses and of the gaps' calculation, a
/// cancellation.
pub fn its_edges_and_vertices_lie_on_it(
    k: &Kernel,
    b: &mut solidcore::topology::Brep,
    f: solidcore::topology::FaceId,
) -> solidcore::Result<bool> {
    use solidcore::topology::{edgeuse::p1 as edgeuse, face::p2 as face, vertexuse};
    if !its_edges_lie_on_it(k, b, f)? {
        return Ok(false);
    }
    let Some(faceuse) = face::upward_faceuse(b, f)? else {
        return Ok(false);
    };
    // the start of each edge use: every vertex use of the face's loops, where the check's tests 1
    // and 3 meet them at the edge uses' starts and ends
    for eu in edgeuse::faceuse_edgeuses(b, faceuse, false, None)? {
        let Some(vu) = edgeuse::vertexuse(b, eu)? else {
            continue;
        };
        if !vertexuse::lies_on_its_face(k, b, vu)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The cone `found` a reader recognised in a face's NURBS `form`, with its own numbers and
/// generator heights, carrying `form` as its NURB where it evaluates as that form, so the face
/// writes the same form again and the next read finds the same cone: the kernel's
/// `found_cone_on_form`. `None` for another surface, or where the cone does not so evaluate.
///
/// # Errors
/// The kernel's: those of the form's knots and of the evaluations, a cancellation.
pub fn found_cone_on_form(
    k: &Kernel,
    found: &solidcore::surface::surface::Surface,
    form: &solidcore::nurbs::b_spline_surface::BSplineSurface,
) -> solidcore::Result<Option<solidcore::surface::surface::Surface>> {
    solidcore::surface::implicit::found_cone_on_form(k, found, form)
}

/// A sphere, cone, torus, cylinder or plane given by its numbers, as a reader's label names it.
pub use solidcore::surface::implicit::AnalyticSupport;

/// The surface of a reader's own numbers `label` on `form`, the face's NURBS as written, where
/// the reader needs it: the kernel's `AnalyticSupport::build_unless_found_stands`. `found` is the
/// surface the reader worked back out of the form; `None` is returned where the form proves it,
/// and where the label gives no surface.
///
/// # Errors
/// The kernel's, as [`analytic_on_written_form`]'s.
pub fn label_unless_found_stands(
    k: &Kernel,
    label: &AnalyticSupport,
    form: &solidcore::nurbs::b_spline_surface::BSplineSurface,
    found: Option<&solidcore::surface::surface::Surface>,
) -> solidcore::Result<Option<solidcore::surface::surface::Surface>> {
    label.build_unless_found_stands(k, form, found)
}

use solidcore::query::walls_square::Wall;

/// How a loft end on the planar face `face` of `body` (record `record`, numbered by `order`)
/// follows the faces beside it: the kernel's [`walls_draft`](solidcore::query::walls_square::walls_draft)
/// of each face beside it, along every edge they share, with the two faces' outward normals at
/// that edge's middle ([`crate::Body::face_normal_at_edge`]). A normal the kernel cannot give
/// there (no side faces out, a pole) makes it [`Draft::Other`]. `None` when `face` is past the
/// record's or is not a plane.
#[must_use]
pub fn walls_draft_to(
    body: &crate::Body,
    order: &crate::order::Order,
    record: &Brep,
    face: usize,
) -> Option<Draft> {
    use solidcore::query::walls_square::{walls_draft, WallAt};
    let f = record.faces.get(face)?;
    if !matches!(
        f.surface,
        Surface::Plane { .. } | Surface::PlaneThrough { .. }
    ) {
        return None;
    }
    let mut beside = Vec::new();
    for e in f.loops.iter().flat_map(|l| match l {
        Loop::Edges { edges } => edges.iter().map(|u| u.edge as usize).collect(),
        Loop::Vertex { .. } => Vec::new(),
    }) {
        let Some(edge) = record.edges.get(e) else {
            return Some(Draft::Other);
        };
        for g in edge
            .uses
            .iter()
            .map(|u| u.face as usize)
            .filter(|g| *g != face)
        {
            let at = (|| {
                let normal = body.face_normal_at_edge(order, e, g).ok()?.value;
                let face_normal = body.face_normal_at_edge(order, e, face).ok()?.value;
                let wall = record
                    .faces
                    .get(g)
                    .map_or(Wall::Other, |w| wall(&w.surface));
                Some(WallAt {
                    wall,
                    normal,
                    face_normal,
                })
            })();
            match at {
                Some(at) => beside.push(at),
                None => return Some(Draft::Other),
            }
        }
    }
    walls_draft(&wall(&f.surface), &beside)
}

pub use solidcore::query::walls_square::Draft;

/// A record surface as the kernel's [`walls_square`](solidcore::query::walls_square::walls_square)
/// takes it.
fn wall(s: &Surface) -> Wall {
    match s {
        Surface::Plane { u_axis, v_axis, .. } => Wall::Plane {
            u: *u_axis,
            v: *v_axis,
        },
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => Wall::PlaneThrough {
            origin: *origin,
            u_point: *u_point,
            v_point: *v_point,
        },
        Surface::Cylinder { frame, .. } => Wall::Cylinder {
            x: frame.x_axis,
            y: frame.y_axis,
        },
        Surface::Cone { frame, .. } => Wall::Cone {
            x: frame.x_axis,
            y: frame.y_axis,
        },
        Surface::Spline { points, .. } => Wall::Net(
            points
                .iter()
                .map(|row| row.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect())
                .collect(),
        ),
        Surface::RationalSpline { homogeneous, .. } => Wall::Net(homogeneous.clone()),
        _ => Wall::Other,
    }
}
