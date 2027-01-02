//! Exact evaluation of a portable surface in its record parameters: solidcore's
//! [`solidcore::eval::SurfaceEval`] over the record, in the record's vectors.

use solidcore::eval::{Axes, EvalSurface, SurfaceEval};
use solidcore_record::{
    brep::{Curve, Surface},
    Vec3,
};

pub use solidcore::eval::normal_section::SectionJet;
pub use solidcore::eval::{
    Domain, EvalError, MatchSide, MatchSideError, Starts, MAX_PARTIAL_ORDER,
};
pub use solidcore_convert::Table as Partials;

use solidcore_convert::{record_table, record_triple, record_vec3, vec3};

/// A frame's origin and axes, z = x × y, in the record's vectors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FormFrame {
    /// The origin.
    pub origin: Vec3,
    /// The x axis.
    pub x: Vec3,
    /// The y axis.
    pub y: Vec3,
    /// The z axis, x × y.
    pub z: Vec3,
}

/// The exact form of an [`ExactSurface`], in the record's own parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Form<'a> {
    /// `origin + u·du + v·dv`.
    Plane {
        /// The point at (0, 0).
        origin: Vec3,
        /// The step per unit u.
        du: Vec3,
        /// The step per unit v.
        dv: Vec3,
    },
    /// Angle u about the frame's z axis, height v along it.
    Cylinder {
        /// The frame.
        frame: FormFrame,
        /// The radius.
        radius: f64,
    },
    /// As a cylinder, with the radius `radius_at_origin + slope·v`.
    Cone {
        /// The frame.
        frame: FormFrame,
        /// The radius at v = 0.
        radius_at_origin: f64,
        /// The radius's change per unit height.
        slope: f64,
    },
    /// Longitude u about the frame's z axis, latitude v.
    Sphere {
        /// The frame.
        frame: FormFrame,
        /// The radius.
        radius: f64,
    },
    /// Angle u about the frame's z axis, tube angle v from `tube` at v = 0.
    Torus {
        /// The frame.
        frame: FormFrame,
        /// The ring's radius.
        major: f64,
        /// The tube's radius.
        minor: f64,
        /// The tube angle at v = 0.
        tube: f64,
    },
    /// A rational tensor B-spline: control `(i, j)` is `ctrl[j·count[0] + i]`, homogeneous
    /// `[x·w, y·w, z·w, w]`.
    Nurbs {
        /// The degree in u and v.
        degree: [usize; 2],
        /// The knots in u and v.
        knots: [&'a [f64]; 2],
        /// The control count in u and v.
        count: [usize; 2],
        /// The homogeneous controls.
        ctrl: &'a [[f64; 4]],
    },
    /// A profile turned about an axis.
    Other,
}

/// A surface evaluator that owns its geometry.
#[derive(Clone, Debug, PartialEq)]
pub struct ExactSurface(SurfaceEval);

impl ExactSurface {
    /// Read a portable surface record. A label with no (u, v) of its own (a blend, a sweep, a
    /// ball patch: its face evaluates its NURBS form), an unsupported degree or a malformed
    /// record is refused.
    pub fn new(surface: &Surface) -> Result<Self, EvalError> {
        let surface =
            solidcore_convert::surface(surface).map_err(|e| EvalError::Invalid(e.0.to_string()))?;
        SurfaceEval::new(&surface).map(Self)
    }

    /// The kernel's evaluator.
    pub fn eval(&self) -> &SurfaceEval {
        &self.0
    }

    /// The parameter box and periods.
    pub fn domain(&self) -> Domain {
        self.0.domain()
    }

    /// The surface's exact form in its record parameters, borrowed from the evaluator.
    pub fn form(&self) -> Form<'_> {
        let frame = |a: &Axes| FormFrame {
            origin: record_vec3(a.o),
            x: record_vec3(a.x),
            y: record_vec3(a.y),
            z: record_vec3(a.z),
        };
        match &self.0 {
            SurfaceEval::Eval(EvalSurface::Plane { origin, du, dv }, _) => Form::Plane {
                origin: record_vec3(*origin),
                du: record_vec3(*du),
                dv: record_vec3(*dv),
            },
            SurfaceEval::Eval(EvalSurface::Nurbs(n), _) => {
                let [ku, kv] = n.knots();
                Form::Nurbs {
                    degree: n.degree(),
                    knots: [ku, kv],
                    count: n.count(),
                    ctrl: n.ctrl(),
                }
            }
            SurfaceEval::Eval(EvalSurface::Revolved { .. }, _) => Form::Other,
            SurfaceEval::Cylinder { axes, radius } => Form::Cylinder {
                frame: frame(axes),
                radius: *radius,
            },
            SurfaceEval::Cone {
                axes,
                radius_at_origin,
                slope,
            } => Form::Cone {
                frame: frame(axes),
                radius_at_origin: *radius_at_origin,
                slope: *slope,
            },
            SurfaceEval::Sphere { axes, radius } => Form::Sphere {
                frame: frame(axes),
                radius: *radius,
            },
            SurfaceEval::Torus {
                axes,
                major,
                minor,
                tube,
            } => Form::Torus {
                frame: frame(axes),
                major: *major,
                minor: *minor,
                tube: *tube,
            },
        }
    }

    /// Point and first partial derivatives at (u, v).
    pub fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        self.0.derivs(u, v).map(record_triple)
    }

    /// The point at `uv`.
    pub fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        self.0.point(uv).map(record_vec3)
    }

    /// The second partial derivatives `(S_uu, S_uv, S_vv)` at (u, v).
    pub fn second(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        self.0.second(u, v).map(record_triple)
    }

    /// The partial derivatives at (u, v) up to [`MAX_PARTIAL_ORDER`].
    pub fn partials(&self, u: f64, v: f64) -> Option<Partials> {
        self.0.partials(u, v).map(|d| record_table(&d))
    }

    /// The first three derivatives of the parameter line `uv + t * direction` on an open spline
    /// ([`SurfaceEval::spline_line_derivatives`]); `None` on any other surface.
    pub fn spline_line_derivatives(&self, uv: [f64; 2], direction: [f64; 2]) -> Option<[Vec3; 3]> {
        self.0
            .spline_line_derivatives(uv, direction)
            .map(|d| d.map(record_vec3))
    }

    /// The partial derivatives of a spline on the side of a knot a face keeps, where the face's
    /// boundary runs along it in the direction `run`, for a shape read along the tangent `along`
    /// ([`SurfaceEval::partials_kept`]); `None` elsewhere.
    pub fn partials_kept(&self, uv: [f64; 2], run: Vec3, along: Vec3) -> Option<Partials> {
        self.0
            .partials_kept(uv, vec3(run), vec3(along))
            .map(|d| record_table(&d))
    }

    /// The parameters of `p`, a point within `accept` of the surface, from `near` when given.
    pub fn project(&self, p: Vec3, near: Option<[f64; 2]>, accept: f64) -> Option<[f64; 2]> {
        self.0.project(vec3(p), near, accept)
    }

    /// Whether the point at `uv` is the foot of `p` ([`SurfaceEval::is_foot`]): `p` lies off the
    /// surface along its normal there, sideways no more than `reach`. `None` where the point
    /// cannot be evaluated or the surface has no tangent plane there.
    pub fn is_foot(&self, uv: [f64; 2], p: Vec3, reach: f64) -> Option<bool> {
        self.0.is_foot(uv, vec3(p), reach)
    }

    /// [`Self::project`] with the search grid of a spline or revolution kept in `starts`, which
    /// must serve this surface only.
    pub fn project_with(
        &self,
        starts: &Starts,
        p: Vec3,
        near: Option<[f64; 2]>,
        accept: f64,
    ) -> Option<[f64; 2]> {
        self.0.project_with(starts, vec3(p), near, accept)
    }

    /// Whether the line through the point nearest `p` (within `accept`) square to `along` in the
    /// tangent plane is a straight line of the surface by its form: any line of a plane, a ruling
    /// of a cylinder, a cone or a spline straight one way where `along` is square to it within
    /// `tilt` ([`SurfaceEval::straight_square_to`]). False where `p` is not on the surface.
    pub fn straight_square_to(&self, p: Vec3, along: Vec3, accept: f64, tilt: f64) -> bool {
        self.project(p, None, accept)
            .is_some_and(|[u, v]| self.0.straight_square_to(u, v, vec3(along), tilt))
    }

    /// Whether moving along each direction at `uv` leaves the point where it is (a pole).
    pub fn pole(&self, uv: [f64; 2]) -> Result<[bool; 2], EvalError> {
        self.0.pole(uv)
    }

    /// [`Self::pole`], or within `reach` mm of one ([`SurfaceEval::pole_within`]).
    pub fn pole_within(&self, uv: [f64; 2], reach: f64) -> Result<[bool; 2], EvalError> {
        self.0.pole_within(uv, reach)
    }

    /// Which parameter-rectangle side of this surface should move to meet `target_poly` in a
    /// surface match ([`SurfaceEval::match_side`], #34799).
    pub fn match_side(
        &self,
        ranges: [(f64, f64); 2],
        target_poly: &[Vec3],
    ) -> Result<MatchSide, MatchSideError> {
        let poly: Vec<_> = target_poly.iter().copied().map(vec3).collect();
        self.0.match_side(ranges, &poly)
    }
}

/// Whether two faces face opposite ways at `p`: whether their normals at the points of their
/// surfaces nearest `p` lean against each other ([`SurfaceEval::normals_oppose`]). Each
/// face is its surface and whether it is used along that surface's natural normal. `None` where a
/// surface has no point for `p` or no normal there (a pole, an apex).
#[must_use]
pub fn faces_oppose(p: Vec3, a: (&ExactSurface, bool), b: (&ExactSurface, bool)) -> Option<bool> {
    let against = a.0 .0.normals_oppose(&b.0 .0, vec3(p))?;
    Some(against == (a.1 == b.1))
}

/// The first three derivatives of the parameter line along `direction` at the point of `d`
/// ([`solidcore::eval::line_derivatives`]).
#[must_use]
pub fn line_derivatives(d: &Partials, direction: [f64; 2]) -> Option<[Vec3; 3]> {
    solidcore::eval::line_derivatives(&solidcore_convert::table(d), direction)
        .map(|d| d.map(record_vec3))
}

/// The two principal curvatures `[k1, k2]` (1/mm, `k1 >= k2`) at the point of `d`
/// ([`solidcore::eval::normal_section::principal_curvatures`]).
#[must_use]
pub fn principal_curvatures(d: &Partials) -> Option<[f64; 2]> {
    solidcore::eval::normal_section::principal_curvatures(&solidcore_convert::table(d))
}

/// The natural unit normal at the point of `d`
/// ([`solidcore::eval::normal_section::natural_normal`]).
#[must_use]
pub fn natural_normal(d: &Partials) -> Option<Vec3> {
    solidcore::eval::normal_section::natural_normal(&solidcore_convert::table(d)).map(record_vec3)
}

/// The normal section at the point of `d` with unit normal `normal`, along the unit tangent
/// `direction` ([`solidcore::eval::normal_section::normal_section`]).
pub fn normal_section(d: &Partials, normal: Vec3, direction: Vec3) -> Option<SectionJet> {
    solidcore::eval::normal_section::normal_section(
        &solidcore_convert::table(d),
        vec3(normal),
        vec3(direction),
    )
}

/// The parameter box of a face on `label` over its boundary `loops` (each edge's curve, its
/// interval and whether the loop runs along it), a boundary point on a pole where the label is
/// collapsed there within `reach` mm (the face's tolerance): solidcore's
/// [`solidcore::eval::form::extent`] over records. `Ok(None)` where the label or a boundary point
/// has no parameters; a record the kernel cannot read is [`EvalError::Invalid`].
pub fn extent(
    label: &Surface,
    loops: &[Vec<(&Curve, [f64; 2], bool)>],
    reach: f64,
) -> Result<Option<[[f64; 2]; 2]>, EvalError> {
    extent_of(label, loops, reach, false)
}

/// [`extent`] of a face whose loops are known to run the right way round, so a loop through two
/// poles has the face on its left however wide that is: solidcore's
/// [`solidcore::eval::form::extent_by_side`] over records.
pub fn extent_by_side(
    label: &Surface,
    loops: &[Vec<(&Curve, [f64; 2], bool)>],
    reach: f64,
) -> Result<Option<[[f64; 2]; 2]>, EvalError> {
    extent_of(label, loops, reach, true)
}

/// [`extent`], or with `sided` [`extent_by_side`].
fn extent_of(
    label: &Surface,
    loops: &[Vec<(&Curve, [f64; 2], bool)>],
    reach: f64,
    sided: bool,
) -> Result<Option<[[f64; 2]; 2]>, EvalError> {
    let invalid = |e: solidcore_record::brep::Invalid| EvalError::Invalid(e.0.to_string());
    let label = solidcore_convert::surface(label).map_err(invalid)?;
    let curves = loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|(c, i, f)| Ok((solidcore_convert::curve(c).map_err(invalid)?, *i, *f)))
                .collect::<Result<Vec<_>, EvalError>>()
        })
        .collect::<Result<Vec<_>, EvalError>>()?;
    let borrowed: Vec<Vec<(&solidcore::eval::Curve, [f64; 2], bool)>> = curves
        .iter()
        .map(|l| l.iter().map(|(c, i, f)| (c, *i, *f)).collect())
        .collect();
    if sided {
        solidcore::eval::form::extent_by_side(&label, &borrowed, reach)
    } else {
        solidcore::eval::form::extent(&label, &borrowed, reach)
    }
}

/// Certifies that a spline or rational spline surface of the record lies on the sphere of `centre`
/// and `radius`, by its control points and never by samples: solidcore's
/// [`solidcore::eval::sphere::surface_on_sphere`], with the tolerance a ball patch's net is read
/// with. That tolerance is the answer: each coefficient of `|H - C W|^2 - R^2 W^2` is 0 to within
/// that much of `(R max W)^2`, past its own rounding. A caller that states how far the surface can
/// be from the sphere needs it.
///
/// # Errors
///
/// Those of the kernel's certificate, which say what is off the sphere and by how much; a record
/// the kernel cannot read is [`EvalError::Invalid`].
pub fn on_sphere(surface: &Surface, centre: [f64; 3], radius: f64) -> Result<f64, EvalError> {
    use solidcore::eval::sphere::{surface_on_sphere, ON_SPHERE_REL_TOL};
    let surface =
        solidcore_convert::surface(surface).map_err(|e| EvalError::Invalid(e.0.to_string()))?;
    surface_on_sphere(&surface, centre, radius, ON_SPHERE_REL_TOL).map(|()| ON_SPHERE_REL_TOL)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plane z = 0 (normal +z) and the cylinder of radius 10 about the y axis through (0, 0, -10),
    /// which touches it along the y axis, its normal +z there; used along or
    /// against their surfaces, and the plane turned over by its axes. A point off both is read at the
    /// nearest point of each.
    #[test]
    fn faces_oppose_by_their_normals_and_the_side_they_are_used_on() {
        let plane = |v: f64| {
            ExactSurface::new(&Surface::Plane {
                origin: [0.0; 3],
                u_axis: [1.0, 0.0, 0.0],
                v_axis: [0.0, v, 0.0],
            })
            .unwrap()
        };
        let (up, down) = (plane(1.0), plane(-1.0));
        let round = ExactSurface::new(&Surface::Cylinder {
            frame: solidcore_record::brep::Frame {
                origin: [0.0, 0.0, -10.0],
                x_axis: [0.0, 0.0, 1.0],
                y_axis: [1.0, 0.0, 0.0],
            },
            radius: 10.0,
        })
        .unwrap();
        for at in [Vec3::new(0.0, 3.0, 0.0), Vec3::new(0.5, -4.0, 2.0)] {
            for (a, b, against) in [
                (&up, &up, false),
                (&up, &down, true),
                (&up, &round, false),
                (&round, &down, true),
            ] {
                for (fa, fb) in [(true, true), (true, false), (false, true), (false, false)] {
                    let want = against != (fa != fb);
                    assert_eq!(
                        faces_oppose(at, (a, fa), (b, fb)),
                        Some(want),
                        "{at:?} {fa} {fb}"
                    );
                    assert_eq!(
                        faces_oppose(at, (b, fb), (a, fa)),
                        Some(want),
                        "{at:?} {fb} {fa}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_net_is_on_its_own_sphere_and_no_other() {
        // An octant of the sphere of radius 5 about (1, 2, 3): a quarter circle from the equator
        // to the pole, turned a quarter about z. Each arc's middle weight is 1/sqrt(2).
        let (centre, radius, half) = ([1.0, 2.0, 3.0], 5.0, core::f64::consts::FRAC_1_SQRT_2);
        let arc = [(1.0, 0.0, 1.0), (1.0, 1.0, half), (0.0, 1.0, 1.0)];
        let octant = |lift: f64| Surface::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: arc
                .iter()
                .map(|&(x, y, wu)| {
                    arc.iter()
                        .map(|&(out, up, wv)| {
                            let w = wu * wv;
                            let [cx, cy, cz] = centre;
                            let z = cz + radius * up + if w < 0.6 { lift } else { 0.0 };
                            [
                                w * (cx + radius * out * x),
                                w * (cy + radius * out * y),
                                w * z,
                                w,
                            ]
                        })
                        .collect()
                })
                .collect(),
        };
        let tolerance = on_sphere(&octant(0.0), centre, radius).unwrap();
        assert!(
            tolerance > 0.0 && tolerance <= 1e-11,
            "of the square of the radius: {tolerance}"
        );
        assert!(on_sphere(&octant(0.0), centre, radius + 1e-6).is_err());
        assert!(on_sphere(&octant(0.0), [1.0, 2.0, 3.0 + 1e-6], radius).is_err());
        // Its middle control point, the one of weight 1/2, a millionth of a millimetre up.
        assert!(on_sphere(&octant(1e-6), centre, radius).is_err());
        let plane = Surface::Plane {
            origin: [0.0; 3],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        assert!(matches!(
            on_sphere(&plane, centre, radius),
            Err(EvalError::Unsupported(_))
        ));
    }

    #[test]
    fn match_side_prefers_aligned_side_and_refuses_ambiguous_or_perpendicular() {
        let plane = Surface::Plane {
            origin: [0.0, 0.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        };
        let surf = ExactSurface::new(&plane).unwrap();
        let ranges = [(0.0, 20.0), (0.0, 20.0)];

        // Y-parallel target at x = 12 picks U1 (x = 20), not perpendicular V0 (y = 0).
        let line_at = |x: f64| [Vec3::new(x, -5.0, 3.0), Vec3::new(x, 25.0, 3.0)];
        assert_eq!(surf.match_side(ranges, &line_at(14.0)), Ok(MatchSide::U1));
        assert_eq!(surf.match_side(ranges, &line_at(12.0)), Ok(MatchSide::U1));
        assert_eq!(surf.match_side(ranges, &line_at(8.0)), Ok(MatchSide::U0));
        assert_eq!(surf.match_side(ranges, &line_at(6.0)), Ok(MatchSide::U0));

        // Exact midpoint x = 10 is ambiguous between U0 and U1.
        assert_eq!(
            surf.match_side(ranges, &line_at(10.0)),
            Err(MatchSideError::Ambiguous)
        );

        // Purely vertical Z target is perpendicular to every side of the XY plane.
        let vertical = [Vec3::new(12.0, 10.0, 0.0), Vec3::new(12.0, 10.0, 10.0)];
        assert_eq!(
            surf.match_side(ranges, &vertical),
            Err(MatchSideError::NoAlignedSide)
        );

        // Zero-length target is rejected cleanly.
        assert_eq!(
            surf.match_side(
                ranges,
                &[Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, 3.0)]
            ),
            Err(MatchSideError::DegenerateTarget)
        );

        // A slender 20 x 3000 face with a target coincident with x = 20 picks U1 cleanly:
        // boundary length along the target must not inflate the transverse ambiguity scale.
        assert_eq!(
            surf.match_side(
                [(0.0, 20.0), (0.0, 3000.0)],
                &[Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 3000.0, 0.0)]
            ),
            Ok(MatchSide::U1)
        );

        // Scaled parameterisation with small derivative magnitude (|dv| = 1e-10) on a
        // physically 20 x 20 face still normalises its tangent and picks U1.
        let scaled_plane = Surface::Plane {
            origin: [0.0, 0.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1e-10, 0.0],
        };
        let scaled_surf = ExactSurface::new(&scaled_plane).unwrap();
        assert_eq!(
            scaled_surf.match_side(
                [(0.0, 20.0), (0.0, 2e11)],
                &[Vec3::new(20.0, 0.0, 0.0), Vec3::new(20.0, 20.0, 0.0)]
            ),
            Ok(MatchSide::U1)
        );

        // Curved targets standing on / running along side y = 0 (V0) must keep V0, never
        // twisting to U0/U1 or refusing as NoAlignedSide/Ambiguous:
        let n = 32_i32;
        // Exact rational semicircle (r = 10, centre x = 10): s in [-1, 1] maps
        // (1 - s^2)/(1 + s^2) and 2s/(1 + s^2) around the full 180-degree arc without trig.
        let semi = |i: i32| -> (f64, f64) {
            let s = 2.0 * f64::from(i) / f64::from(n) - 1.0;
            let d = 1.0 + s * s;
            (10.0 + 10.0 * (2.0 * s / d), 10.0 * ((1.0 - s * s) / d))
        };
        // 1. Semicircle arch (r = 10) standing in XZ on side y = 0.
        let arch_xz: Vec<Vec3> = (0..=n)
            .map(|i| {
                let (x, h) = semi(i);
                Vec3::new(x, 0.0, h)
            })
            .collect();
        assert_eq!(surf.match_side(ranges, &arch_xz), Ok(MatchSide::V0));

        // 2. Semicircle arc (r = 10) lying in the plate's XY plane (bulging into the plate).
        let arc_xy: Vec<Vec3> = (0..=n)
            .map(|i| {
                let (x, h) = semi(i);
                Vec3::new(x, h, 0.0)
            })
            .collect();
        assert_eq!(surf.match_side(ranges, &arc_xy), Ok(MatchSide::V0));

        // 3. Semicircle arc offset below/above the plate at z = 5 (both in XZ and in XY).
        let arc_z5_xy: Vec<Vec3> = arc_xy.iter().map(|&p| Vec3::new(p.x, p.y, 5.0)).collect();
        let arc_z5_xz: Vec<Vec3> = arch_xz
            .iter()
            .map(|&p| Vec3::new(p.x, p.y, p.z + 5.0))
            .collect();
        assert_eq!(surf.match_side(ranges, &arc_z5_xy), Ok(MatchSide::V0));
        assert_eq!(surf.match_side(ranges, &arc_z5_xz), Ok(MatchSide::V0));

        // 4. S-wave (amplitude ~6) along side y = 0.
        let s_wave: Vec<Vec3> = (0..=n)
            .map(|i| {
                let t = f64::from(i) / f64::from(n);
                let y = 62.353_829 * t * (1.0 - t) * (1.0 - 2.0 * t);
                Vec3::new(20.0 * t, y, 0.0)
            })
            .collect();
        assert_eq!(surf.match_side(ranges, &s_wave), Ok(MatchSide::V0));

        // 5. Long overhanging target beside a narrow 100 x 2 strip: paired scores fall within
        // 1% because of the 100 mm overhang at each end, so mean nearest-point distance breaks
        // the tie in favour of the nearer long side while exact midpoint stays ambiguous.
        let strip_ranges = [(0.0, 100.0), (0.0, 2.0)];
        assert_eq!(
            surf.match_side(
                strip_ranges,
                &[Vec3::new(-100.0, -1.0, 3.0), Vec3::new(200.0, -1.0, 3.0)]
            ),
            Ok(MatchSide::V0)
        );
        assert_eq!(
            surf.match_side(
                strip_ranges,
                &[Vec3::new(-100.0, 3.0, 3.0), Vec3::new(200.0, 3.0, 3.0)]
            ),
            Ok(MatchSide::V1)
        );
        assert_eq!(
            surf.match_side(
                strip_ranges,
                &[Vec3::new(-100.0, 1.0, 3.0), Vec3::new(200.0, 1.0, 3.0)]
            ),
            Err(MatchSideError::Ambiguous)
        );

        // 6. Quarter cylinder sheet (r = 10, z in [0, 20]) matched to a full circular rim
        // (r = 12 at z = 25): paired alignment over the whole circle is below 0.5, but mean
        // nearest-segment alignment along the quarter arc is ~1.0, picking the top arc V1.
        let cyl = Surface::Cylinder {
            frame: solidcore_record::brep::Frame {
                origin: [0.0, 0.0, 0.0],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 10.0,
        };
        let cyl_surf = ExactSurface::new(&cyl).unwrap();
        let mut full_rim: Vec<Vec3> = Vec::new();
        for half in 0..2 {
            let sign = if half == 0 { 1.0 } else { -1.0 };
            for i in 0..32_i32 {
                let s = 2.0 * f64::from(i) / 32.0 - 1.0;
                let d = 1.0 + s * s;
                let x = sign * 12.0 * ((1.0 - s * s) / d);
                let y = sign * 12.0 * (2.0 * s / d);
                full_rim.push(Vec3::new(x, y, 25.0));
            }
        }
        if let Some(&first) = full_rim.first() {
            full_rim.push(first);
        }
        assert_eq!(
            cyl_surf.match_side(
                [(0.0, core::f64::consts::FRAC_PI_2), (0.0, 20.0)],
                &full_rim
            ),
            Ok(MatchSide::V1)
        );
    }
}
