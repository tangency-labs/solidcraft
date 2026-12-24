//! Queries on one body in one kernel session ([`Body::probe`]): where a ray meets its faces, the
//! outward normal of a face at a point, whether a point lies on a face, and which side of the
//! body's material a point is on, each answered on the kernel's own B-rep. A caller that asks many
//! of these in a row (a scan of rays, a search for a peak) asks them in one session, so the body
//! is taken once, as one call would take it. The kernel's zone tolerance for a model of a given
//! size ([`zone_tolerance_for_size`]) and the evaluation of a surface by its parameters
//! ([`SurfaceEvaluator`]) go with them.

use std::collections::HashMap;

use solidcore::eval::{EvalSurface, SurfaceEval};
use solidcore::geom::tol::{brep_zone_tol_3d, size_estimate_to_zone_tol_3d, SmallTopoType};
use solidcore::geom::vector3d::Point3;
use solidcore::kernel::Kernel;
use solidcore::line_layers;
use solidcore::mass::integrator::properties::region_material;
use solidcore::query::brep::{face_hits_kept, BrepClassifier, KeptRays, Ray};
use solidcore::query::face::p1 as face_p1;
use solidcore::surface::surface::SurfaceKind;
use solidcore::topology::{Brep, FaceId};
use solidcore_record::brep::Surface;

use crate::body::Body;
use crate::order::Order;
use crate::session::with_body;
use crate::Result;

/// The kernel's zone tolerance (mm) for a model whose size is about `size` (mm): how far apart
/// two of its points may be and still be one (`SmTol` from a size estimate).
#[must_use]
pub fn zone_tolerance_for_size(size: f64) -> f64 {
    size_estimate_to_zone_tol_3d(size)
}

/// Where a ray met a face of the probed body ([`Probe::ray_hits`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeHit {
    /// The face, by its index in the body's record; `None` for a face the record order does not
    /// name.
    pub face: Option<usize>,
    /// The point where the ray meets the face.
    pub point: [f64; 3],
    /// The distance from the ray's origin to the point, along the ray.
    pub distance: f64,
}

/// One body in one kernel session ([`Body::probe`]).
pub struct Probe<'s> {
    k: &'s Kernel,
    b: &'s mut Brep,
    order: &'s Order,
    index: Option<HashMap<FaceId, usize>>,
    rays: usize,
    /// The body's queries the rays share ([`KeptRays`]): its cache is built once a session.
    kept: KeptRays,
}

fn p3(p: [f64; 3]) -> Point3 {
    Point3::new(p[0], p[1], p[2])
}

impl Probe<'_> {
    /// The kernel face of record face `face`, `None` past the faces.
    fn face(&self, face: usize) -> Option<FaceId> {
        self.order.faces.get(face).copied()
    }

    /// The body's zone tolerance (mm), as the kernel measures it for normals
    /// (`brep_zone_tol_3d` at `SmallTopoType::NormalSize`).
    pub fn zone_tolerance(&mut self) -> f64 {
        brep_zone_tol_3d(self.k, self.b, SmallTopoType::NormalSize)
    }

    /// Where the ray from `origin` along `direction` meets the body's faces, in the kernel's
    /// order (`query::brep::face_hits`). `None` for a ray the kernel refuses (a point or
    /// direction that is not finite, a direction of no length) or a query that fails.
    pub fn ray_hits(&mut self, origin: [f64; 3], direction: [f64; 3]) -> Option<Vec<ProbeHit>> {
        self.rays = self.rays.saturating_add(1);
        let ray = Ray::new(p3(origin), p3(direction)).ok()?;
        let hits = face_hits_kept(self.k, self.b, ray, &mut self.kept).ok()?;
        let order = self.order;
        let index = self.index.get_or_insert_with(|| {
            order
                .faces
                .iter()
                .enumerate()
                .map(|(i, &f)| (f, i))
                .collect()
        });
        Some(
            hits.into_iter()
                .map(|h| ProbeHit {
                    face: index.get(&h.face).copied(),
                    point: [h.point.x, h.point.y, h.point.z],
                    distance: h.distance,
                })
                .collect(),
        )
    }

    /// The least and the most layers of material the line through `through` along `direction`
    /// runs in: from `reach` before `through`, which the caller puts outside the body, a face
    /// met against its outward normal starts a layer and one met along it ends one. A body
    /// whose faces do not run through each other has 0 at least and 1 at most on every line. One
    /// that an edit ran through itself has more, or fewer: a pocket sunk past a bore takes the
    /// bore's air away a second time, and the line has -1 there. `None` where the line does not
    /// tell: it touches a face without crossing it, meets two at one place (an edge), or does
    /// not end outside; or a query fails.
    pub fn layers_along(
        &mut self,
        through: [f64; 3],
        direction: [f64; 3],
        reach: f64,
    ) -> Option<[i32; 2]> {
        let v = |p: [f64; 3]| solidcore::Vec3::new(p[0], p[1], p[2]);
        let line = line_layers::line(v(through), v(direction), reach)?;
        let a = |v: solidcore::Vec3| [v.x, v.y, v.z];
        let hits = self.ray_hits(a(line.start), a(line.direction))?;
        let met = hits
            .into_iter()
            .map(|hit| {
                let normal = self.outward_normal(hit.face?, hit.point)?;
                Some((hit.distance, v(normal)))
            })
            .collect::<Option<Vec<_>>>()?;
        line_layers::layers(line.direction, &met, self.zone_tolerance())
    }

    /// The normal of record face `face` at `p`, out of the material, as the face is used by
    /// the side that faces out: `p` taken onto the face within the face's own band of the body's
    /// zone tolerance. Not scaled to length one. `None` for a face past the record's, a point
    /// not on the face, a face with material on both sides, or a query that fails.
    pub fn outward_normal(&mut self, face: usize, p: [f64; 3]) -> Option<[f64; 3]> {
        let f = self.face(face)?;
        let tol = brep_zone_tol_3d(self.k, self.b, SmallTopoType::NormalSize);
        crate::measure::face_normal_in_body(self.k, self.b, f, p3(p), tol)
            .ok()
            .flatten()
            .map(|n| n.value)
    }

    /// Whether `p` lies on record face `face` itself within `tolerance`: on its trimmed area,
    /// an edge or a vertex of it (`query::face::p1::point_on_face`). `false` for a face past
    /// the record's or a query that fails.
    pub fn lies_on_face(&mut self, face: usize, p: [f64; 3], tolerance: f64) -> bool {
        let Some(f) = self.face(face) else {
            return false;
        };
        matches!(
            face_p1::point_on_face(self.k, self.b, f, p3(p), tolerance),
            Ok(Some(_))
        )
    }

    /// Whether `p`, within `tolerance` of record face `face`'s surface, lies inside the face's
    /// outer boundary or on it, over an opening its inner loops cut too
    /// (`query::face::p1::point_within_face_outline`); a point farther from the surface is not.
    /// `None` for a face past the record's or a query that fails.
    pub fn within_outline(&mut self, face: usize, p: [f64; 3], tolerance: f64) -> Option<bool> {
        let f = self.face(face)?;
        face_p1::point_within_face_outline(self.k, self.b, f, p3(p), tolerance)
            .ok()
            .map(|n| n.is_some())
    }

    /// Whether record face `face` lies on a plane: its surface is the kernel's plane. `false`
    /// for a face past the record's or one without a surface.
    pub fn planar(&mut self, face: usize) -> bool {
        let Some(f) = self.face(face) else {
            return false;
        };
        matches!(
            solidcore::topology::face::surface(self.b, f),
            Ok(Some(s)) if matches!(s.kind(), SurfaceKind::Plane(_))
        )
    }

    /// How many rays [`Probe::ray_hits`] has cast in this session.
    #[must_use]
    pub fn rays(&self) -> usize {
        self.rays
    }

    /// Whether the record names face `face`.
    #[must_use]
    pub fn has_face(&self, face: usize) -> bool {
        self.face(face).is_some()
    }

    /// The tight box `(min, max)` of record face `face`
    /// (`query::api_queries::face_bounding_box`); `None` for a face past the record's or a
    /// query that fails.
    pub fn face_box(&mut self, face: usize) -> Option<([f64; 3], [f64; 3])> {
        let f = self.face(face)?;
        let e = solidcore::query::api_queries::face_bounding_box(self.k, self.b, f, true).ok()?;
        Some(([e.min.x, e.min.y, e.min.z], [e.max.x, e.max.y, e.max.z]))
    }

    /// The principal curvatures `(k1, k2)` (1/mm, `k1 >= k2`) of record face `face` where `p`
    /// drops on its surface, signed convex positive against the face's outward normal
    /// (`query::continuity::principal_curvatures_on_use` on its outer use): a solid cylinder's
    /// side reads `(1/r, 0)`, a bore's `(0, -1/r)`, a plane `(0, 0)`. `None` for a face past the
    /// record's, a face with material on both sides, a singular point or a query that fails.
    pub fn principal_curvatures(&mut self, face: usize, p: [f64; 3]) -> Option<(f64, f64)> {
        let f = self.face(face)?;
        let outer = crate::measure::outer_faceuse(self.b, f).ok()?.ok()?;
        let pr = solidcore::query::continuity::principal_curvatures_on_use(
            self.k,
            self.b,
            f,
            outer,
            p3(p),
        )
        .ok()??;
        Some((pr.k1, pr.k2))
    }

    /// The body's point classifier ([`Classifier`]); while it lives, the probe asks nothing
    /// else.
    pub fn classifier(&mut self) -> Classifier<'_> {
        Classifier {
            k: self.k,
            c: BrepClassifier::of_brep(self.b),
        }
    }
}

/// The point classifier of a probed body ([`Probe::classifier`]): one search structure for all
/// the points it is asked about.
pub struct Classifier<'s> {
    k: &'s Kernel,
    c: BrepClassifier<'static, 's>,
}

impl Classifier<'_> {
    /// Whether `p` lies in the body's material (`Some(true)`) or in a void or outside it
    /// (`Some(false)`), classified within `tolerance`; `None` for a point on a face, an edge or
    /// a vertex, or a classification that fails.
    pub fn material_at(&mut self, p: [f64; 3], tolerance: f64) -> Option<bool> {
        let pc = self
            .c
            .point_3d_classify(self.k, p3(p), tolerance, true)
            .ok()?;
        let Some(solidcore::error::EntityRef::Region(region)) = pc.object() else {
            return None;
        };
        region_material(self.c.brep(), region).ok()
    }
}

impl Body {
    /// `f` with this body in one kernel session ([`Probe`]), record faces named through
    /// `order`. Everything `f` asks is answered on the body as it is; `call` names the session
    /// in reports.
    ///
    /// # Errors
    /// Those of [`with_body`]: a body the kernel cannot take, or one an earlier failure left
    /// unfinished.
    pub fn probe<T>(
        &self,
        order: &Order,
        call: &'static str,
        f: impl FnOnce(&mut Probe<'_>) -> T,
    ) -> Result<T> {
        let mut out = None;
        with_body(call, self, |k, b| {
            out = Some(f(&mut Probe {
                k,
                b,
                order,
                index: None,
                rays: 0,
                kept: KeptRays::default(),
            }));
            Ok(())
        })?;
        out.ok_or(crate::Error::Exception)
    }

    /// Whether each of `points` lies in the material ([`Classifier::material_at`], within the
    /// body's own zone tolerance), for many points at once, neighbours one after the other.
    /// `clear` holds for each point a distance no face of the body is nearer than (0 where none is
    /// known, [`Body::surface_distances`] less its slack): where two points are nearer to each
    /// other than their clear distances together, the balls of those round them overlap and hold
    /// no face, so the points are on the same side, and the second is not classified. One kernel
    /// call.
    ///
    /// # Errors
    /// [`crate::Error::Argument`] for a coordinate that is not finite or a `clear` that does not
    /// hold a distance for each point; [`crate::Error::Cancelled`] when the token over the call
    /// stops it; those of [`with_body`].
    pub fn material_at_points(
        &self,
        points: &[[f64; 3]],
        clear: &[f64],
    ) -> Result<Vec<Option<bool>>> {
        let finite = points.iter().flatten().all(|x| x.is_finite());
        let distances = points.len() == clear.len() && clear.iter().all(|d| *d >= 0.0);
        if !(finite && distances) {
            return Err(crate::Error::Argument);
        }
        with_body("material_at_points", self, |k, b| {
            let tolerance = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
            let mut classifier = Classifier {
                k,
                c: BrepClassifier::of_brep(b),
            };
            // The last point whose side is known, its clear distance and its side.
            let mut last: Option<(Point3, f64, bool)> = None;
            let mut out = Vec::new();
            for (p, clear) in points.iter().zip(clear) {
                k.check_cancelled("material_at_points")?;
                let at = p3(*p);
                let near = last.filter(|(q, d, _)| at.distance(*q) < d + clear);
                let side = match near {
                    Some((_, _, side)) => Some(side),
                    None => classifier.material_at(*p, tolerance),
                };
                if let Some(side) = side {
                    last = Some((at, *clear, side));
                }
                out.push(side);
            }
            // (a stop inside the last classification reads as no answer about its point)
            k.check_cancelled("material_at_points")?;
            Ok(out)
        })
    }
}

/// The control net of a B-spline surface as the kernel evaluates it ([`SurfaceEvaluator::net`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SplineNet {
    /// The degrees along u and v.
    pub degree: [usize; 2],
    /// The number of control points along u and v.
    pub count: [usize; 2],
    /// The knots along u and v.
    pub knots: [Vec<f64>; 2],
    /// The homogeneous control points `[wx, wy, wz, w]`, u fastest.
    pub ctrl: Vec<[f64; 4]>,
}

/// A record surface evaluated by its parameters, exactly ([`SurfaceEvaluator::new`]).
#[derive(Clone, Debug)]
pub struct SurfaceEvaluator(SurfaceEval);

impl SurfaceEvaluator {
    /// The evaluator of `surface`; `None` for one the kernel cannot read or evaluate (a blend's
    /// or a sweep's label, whose geometry is its face's NURBS form).
    #[must_use]
    pub fn new(surface: &Surface) -> Option<Self> {
        let s = solidcore_convert::surface(surface).ok()?;
        SurfaceEval::new(&s).ok().map(Self)
    }

    /// The point and its first derivatives along u and v at `(u, v)`.
    #[must_use]
    pub fn derivs(&self, u: f64, v: f64) -> Option<([f64; 3], [f64; 3], [f64; 3])> {
        let a = |v: solidcore::Vec3| [v.x, v.y, v.z];
        self.0.derivs(u, v).map(|(p, du, dv)| (a(p), a(du), a(dv)))
    }

    /// The parameters of the point of the surface nearest `p`, accepted within `accept` (mm).
    #[must_use]
    pub fn project(&self, p: [f64; 3], accept: f64) -> Option<[f64; 2]> {
        self.0.project(p3(p), None, accept)
    }

    /// The control net when the surface evaluates as a B-spline, else `None`.
    #[must_use]
    pub fn net(&self) -> Option<SplineNet> {
        let SurfaceEval::Eval(EvalSurface::Nurbs(n), _) = &self.0 else {
            return None;
        };
        Some(SplineNet {
            degree: n.degree(),
            count: n.count(),
            knots: n.knots().clone(),
            ctrl: n.ctrl().to_vec(),
        })
    }
}
