//! solidcore's surfaces through the `ssi` crate's surface/surface intersection.
//!
//! The port's `Surface::global_surface_intersect` is SMLib's method, kept faithful for
//! parity. This crate offers `ssi` beside it, behind the same inputs and the same
//! output ([`SurfaceIntersection`]), so a caller can choose per call ([`Engine`]):
//!
//! * in: each surface over its domain becomes an `ssi` patch whose (u, v) are the
//!   surface's own, with its analytic surface when it is a plane, cylinder, cone,
//!   sphere or torus ([`patch`]);
//! * out: each `ssi` curve becomes a 3D curve and a UV curve on each surface, built
//!   together on one parameter from the intersection's own points, split at seams and
//!   poles, with touch points as the port marks them ([`curves`]); the singular points
//!   where branches cross or meet come beside them ([`Intersection::vertices`]), where
//!   a B-rep builder splits its edges.
//!
//! Nothing in `crates/solidcore` calls this yet: it is the seam for an opt-in SSI, to
//! be measured against the port on the corpus and on real models first.

// Comparisons are written `!(x > 0.0)` where NaN must fail the test, which
// `x <= 0.0` would pass (as in `ssi`).
#![allow(clippy::neg_cmp_op_on_partial_ord)]

pub mod curves;
pub mod patch;
pub mod patches;

use std::fmt;

use crate::patches::{densify_with_pieces, intersect_bodies_exact, shapes, Options, Patch};
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::vector3d::Vec3;
use solidcore::kernel::Kernel;
use solidcore::surface::surface::p2::SurfaceIntersection;
use solidcore::surface::surface::Surface;
use solidcore::SolidError;

/// The most a filled-in curve turns between points (radians) when the caller gives no
/// angular tolerance, and the most it may turn when the caller gives a larger one: the
/// curves are cubic Hermite interpolants, whose error grows as the fourth power of
/// the turn.
pub const DENSIFY_TURN: f64 = 0.02;

/// Why the `ssi` path did not give an intersection.
#[derive(Debug)]
pub enum Error {
    /// A surface or domain this crate does not give `ssi` (yet).
    Unsupported(&'static str),
    /// solidcore failed: making a NURB, cutting a net, evaluating a surface, making a
    /// curve.
    Kernel(SolidError),
    /// `ssi` refused (a contact it has not built, named) or failed.
    Ssi(patches::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unsupported(what) => write!(f, "not given to ssi: {what}"),
            Error::Kernel(e) => write!(f, "{e}"),
            Error::Ssi(e) => write!(f, "{} ({e})", e.code()),
        }
    }
}

impl std::error::Error for Error {}

impl From<SolidError> for Error {
    fn from(e: SolidError) -> Self {
        Error::Kernel(e)
    }
}

impl From<patches::Error> for Error {
    fn from(e: patches::Error) -> Self {
        Error::Ssi(e)
    }
}

/// The intersection curves in the port's form, and the singular points on them.
#[derive(Debug, Clone, Default)]
pub struct Intersection {
    /// The curves, as the port's `Surface::global_surface_intersect` returns them.
    pub curves: SurfaceIntersection,
    /// Where branches cross or meet (`ssi`'s vertices). The curves pass through them, as
    /// the corpus's branches do; a B-rep builder splits its edges there (upstream issue
    /// #393). Empty from the port, which does not find them.
    pub vertices: Vec<Vec3>,
}

/// Which surface/surface intersection runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    /// The port's `Surface::global_surface_intersect` (SMLib's method).
    #[default]
    Port,
    /// `ssi` alone: a refusal or an unsupported surface is an error.
    Ssi,
    /// `ssi`, and the port wherever `ssi` gives no intersection.
    SsiThenPort,
}

/// The absolute distance within which `ssi` takes two points as one, for `options`
/// on these patches (as `ssi` scales it: its options are fractions of the bodies'
/// size, floored at the accuracy of a grazing point).
fn link(options: &Options, patches: [&Patch; 2]) -> f64 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for pole in patches.iter().flat_map(|p| &p.poles) {
        for ((l, h), &x) in lo.iter_mut().zip(&mut hi).zip(pole) {
            *l = l.min(x);
            *h = h.max(x);
        }
    }
    let size = match hi
        .iter()
        .zip(&lo)
        .map(|(h, l)| (h - l) * (h - l))
        .sum::<f64>()
        .sqrt()
    {
        s if s > 0.0 => s,
        _ => 1.0,
    };
    let magnitude = lo.iter().chain(&hi).fold(0.0_f64, |m, x| m.max(x.abs()));
    (options.link * size).max(8.0 * (f64::EPSILON * magnitude).sqrt())
}

/// The intersection curves of `surface1` over `domain1` with `surface2` over `domain2`
/// by `ssi`, in the port's form: `approx_tol_3d` is the smallest feature to resolve
/// (`ssi`'s default when `None`) and `ang_tol_rad` the most a non-coincident densified
/// curve turns between its points (at most [`DENSIFY_TURN`]).
///
/// Note on exact B-spline coincidence: `patches::bspline_coincide` proves algebraic
/// identity/peel separation in `ExactRat` and certifies the discrete polyline chords
/// (`max_step` and `max_sag`) and UV witnesses (splitting into UV-continuous open runs at
/// any collapsed pole or periodic seam not flagged by `Patch::closed()`). Exact-certified
/// curves bypass [`patches::densify`] (so `ang_tol_rad` does not promise a turn bound on them);
/// `curves::build` then skips proximity deduplication and fits smooth 3D/UV B-spline
/// curves via its standard bounded refinement loop (`build_run`).
///
/// # Errors
///
/// [`Error::Unsupported`] for a surface kind or domain not given to `ssi`;
/// [`Error::Ssi`] where `ssi` refuses (a tangency it has not built, by name) or fails;
/// [`Error::Kernel`] where solidcore fails on the way in or out.
pub fn global_surface_intersect(
    k: &Kernel,
    surface1: &Surface,
    domain1: &Extent2d,
    surface2: &Surface,
    domain2: &Extent2d,
    approx_tol_3d: Option<f64>,
    ang_tol_rad: Option<f64>,
) -> Result<Intersection, Error> {
    let a = patch::exact_patch(k, surface1, domain1)?;
    let b = patch::exact_patch(k, surface2, domain2)?;
    let pieces_a = vec![a.bezier_pieces(0)?];
    let pieces_b = vec![b.bezier_pieces(0)?];
    let mut options = approx_tol_3d.map_or_else(Options::default, |t| {
        shapes::resolving(t, &[&a.patch, &b.patch])
    });
    options.exact_nets =
        solidcore::surface::bspline_coincide::is_exact_bspline_definition(surface1)
            && solidcore::surface::bspline_coincide::is_exact_bspline_definition(surface2);
    let mut found = intersect_bodies_exact(
        std::slice::from_ref(&a.patch),
        std::slice::from_ref(&b.patch),
        &pieces_a,
        &pieces_b,
        &options,
        Some(std::slice::from_ref(&a)),
        Some(std::slice::from_ref(&b)),
    )?;
    let turn = ang_tol_rad.map_or(DENSIFY_TURN, |t| t.min(DENSIFY_TURN));
    densify_with_pieces(&mut found, pieces_a, pieces_b, turn);
    let link = link(&options, [&a.patch, &b.patch]);
    // the curves are refined to the caller's tolerance, else to ten times the link
    let tol = approx_tol_3d.unwrap_or(10.0 * link);
    Ok(Intersection {
        curves: curves::build(
            k,
            [surface1, surface2],
            [&a.patch, &b.patch],
            &found,
            link,
            tol,
        )?,
        vertices: found
            .vertices
            .iter()
            .map(|&[x, y, z]| Vec3::new(x, y, z))
            .collect(),
    })
}

/// The intersection curves of `surface1` over `domain1` with `surface2` over `domain2`
/// by `engine`, with the port's arguments (`use_surface_edges` is the port's alone).
///
/// # Errors
///
/// Those of the port's `Surface::global_surface_intersect` (as [`Error::Kernel`]) or of
/// [`global_surface_intersect`]; for [`Engine::SsiThenPort`], the port's.
#[allow(clippy::too_many_arguments)]
pub fn intersect(
    engine: Engine,
    k: &Kernel,
    surface1: &Surface,
    domain1: &Extent2d,
    surface2: &Surface,
    domain2: &Extent2d,
    use_surface_edges: [bool; 2],
    approx_tol_3d: Option<f64>,
    ang_tol_rad: Option<f64>,
) -> Result<Intersection, Error> {
    let port = || {
        surface1
            .global_surface_intersect(
                k,
                domain1,
                surface2,
                domain2,
                use_surface_edges,
                approx_tol_3d,
                ang_tol_rad,
            )
            .map(|curves| Intersection {
                curves,
                vertices: Vec::new(),
            })
            .map_err(Error::Kernel)
    };
    match engine {
        Engine::Port => port(),
        Engine::Ssi => global_surface_intersect(
            k,
            surface1,
            domain1,
            surface2,
            domain2,
            approx_tol_3d,
            ang_tol_rad,
        ),
        Engine::SsiThenPort => global_surface_intersect(
            k,
            surface1,
            domain1,
            surface2,
            domain2,
            approx_tol_3d,
            ang_tol_rad,
        )
        .or_else(|_| port()),
    }
}

#[cfg(test)]
mod tests {
    use solidcore::curve::curve::Curve;
    use solidcore::geom::vector2d::{Point2, Vec2};
    use solidcore::geom::vector3d::Vec3;
    use solidcore::surface::cone::Cone;
    use solidcore::surface::plane::Plane;
    use solidcore::surface::sphere::{Sphere, SphereOptions};
    use solidcore::surface::surface::p2::TsectCurveType;

    use super::*;
    use crate::patches::intersect_bodies;

    fn plane(origin: Vec3, x: Vec3, y: Vec3) -> Surface {
        let mut p = Plane::new(
            origin,
            x,
            y,
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-3.0, -3.0, 3.0, 3.0),
        );
        p.make_nurb().unwrap();
        Surface::from(p)
    }

    fn sphere(k: &Kernel, r: f64) -> Surface {
        let mut s = Sphere::new(
            k,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
            r,
            SphereOptions::default(),
        )
        .unwrap();
        s.make_nurb(k).unwrap();
        Surface::from(s)
    }

    fn cylinder(k: &Kernel, r: f64) -> Surface {
        let mut c = Cone::new_cylinder_bounded(
            Vec3::new(0.0, 0.0, -2.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            r,
            0.0,
            360.0,
            4.0,
            false,
            false,
            false,
        );
        c.make_nurb(k).unwrap();
        Surface::from(c)
    }

    fn run(k: &Kernel, s1: &Surface, s2: &Surface) -> SurfaceIntersection {
        global_surface_intersect(
            k,
            s1,
            &s1.natural_uv_domain_if_built(),
            s2,
            &s2.natural_uv_domain_if_built(),
            Some(1e-6),
            None,
        )
        .unwrap()
        .curves
    }

    /// Samples a curve at `n` + 1 parameters over its interval.
    fn samples(k: &Kernel, c: &Curve, n: u32) -> Vec<Vec3> {
        let ivl = c.natural_interval();
        (0..=n)
            .map(|i| {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / f64::from(n);
                c.evaluate_point(k, t).unwrap()
            })
            .collect()
    }

    /// Every curve's 3D samples, and each surface at its UV samples, lie on the true
    /// intersection within `tol`; the deviation reported is that small too.
    fn check(
        k: &Kernel,
        x: &SurfaceIntersection,
        s: [&Surface; 2],
        on: impl Fn(Vec3) -> f64,
        tol: f64,
    ) {
        for (i, c3) in x.curves_3d.iter().enumerate() {
            for p in samples(k, c3, 400) {
                assert!(on(p) < tol, "curve {i}: 3D point {:e} off", on(p));
            }
            for (uvs, surface) in [&x.surface1_uv_curves, &x.surface2_uv_curves].iter().zip(s) {
                let uv = uvs[i].as_ref().unwrap();
                let a = samples(k, c3, 400);
                let b = samples(k, uv, 400);
                for (p, q) in a.iter().zip(&b) {
                    let on_surface = surface.evaluate_point(k, Point2::new(q.x, q.y)).unwrap();
                    let e = (*p - on_surface).length();
                    assert!(e < tol, "curve {i}: UV curve {e:e} from the 3D curve");
                }
            }
            assert!(
                x.deviations[i] < tol,
                "curve {i}: deviation {:e}",
                x.deviations[i]
            );
        }
    }

    #[test]
    fn plane_cuts_a_sphere_in_one_circle() {
        let k = Kernel::default();
        let (s, p) = (
            sphere(&k, 1.0),
            plane(
                Vec3::new(0.0, 0.0, 0.5),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ),
        );
        let x = run(&k, &p, &s);
        assert!(!x.curves_3d.is_empty());
        assert!(x.curve_types.iter().all(|&t| t == TsectCurveType::Crossing));
        let r = 0.75f64.sqrt();
        check(
            &k,
            &x,
            [&p, &s],
            |q| {
                ((q.x * q.x + q.y * q.y).sqrt() - r)
                    .abs()
                    .max((q.z - 0.5).abs())
            },
            1e-7,
        );
    }

    /// A tilted plane cuts the cylinder in an ellipse that crosses the seam: each UV
    /// curve on the cylinder stays in its domain.
    #[test]
    fn an_ellipse_across_the_seam() {
        let k = Kernel::default();
        let c = cylinder(&k, 1.0);
        let n = Vec3::new(0.3, 0.1, 1.0);
        let p = plane(
            Vec3::new(0.0, 0.0, 0.2),
            Vec3::new(1.0, 0.0, -0.3),
            Vec3::new(0.0, 1.0, -0.1),
        );
        let x = run(&k, &c, &p);
        assert!(!x.curves_3d.is_empty());
        let d = c.natural_uv_domain_if_built();
        for uv in x.surface1_uv_curves.iter().flatten() {
            for q in samples(&k, uv, 200) {
                assert!(
                    q.x >= d.min().x - 1e-9 && q.x <= d.max().x + 1e-9,
                    "u {} outside the domain",
                    q.x
                );
            }
        }
        let on = |q: Vec3| {
            let radial = ((q.x * q.x + q.y * q.y).sqrt() - 1.0).abs();
            let planar = ((q.x * n.x + q.y * n.y + (q.z - 0.2) * n.z) / n.length()).abs();
            radial.max(planar)
        };
        check(&k, &x, [&c, &p], on, 1e-7);
    }

    /// A plane through the sphere's poles cuts it in a great circle that `ssi` steps
    /// across each pole: the curves are split there, and each UV curve stays on its
    /// meridian and in its domain.
    #[test]
    fn a_great_circle_through_the_poles() {
        let k = Kernel::default();
        let s = sphere(&k, 1.0);
        let p = plane(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let x = run(&k, &p, &s);
        assert!(x.curves_3d.len() >= 2, "{} curves", x.curves_3d.len());
        let d = s.natural_uv_domain_if_built();
        for uv in x.surface2_uv_curves.iter().flatten() {
            for q in samples(&k, uv, 400) {
                assert!(
                    q.x >= d.min().x && q.x <= d.max().x && q.y >= d.min().y && q.y <= d.max().y,
                    "UV ({}, {}) outside the domain",
                    q.x,
                    q.y
                );
            }
        }
        let on = |q: Vec3| q.x.abs().max(((q.y * q.y + q.z * q.z).sqrt() - 1.0).abs());
        check(&k, &x, [&p, &s], on, 1e-6);
    }

    /// A plane touching a sphere gives one touch point, marked as the port marks it.
    #[test]
    fn a_plane_touching_a_sphere() {
        let k = Kernel::default();
        let (s, p) = (
            sphere(&k, 1.0),
            plane(
                Vec3::new(0.0, 0.0, 1.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ),
        );
        let x = run(&k, &p, &s);
        assert_eq!(x.curve_types, vec![TsectCurveType::Touching], "{x:?}");
        let q = samples(&k, &x.curves_3d[0], 1)[0];
        assert!((q - Vec3::new(0.0, 0.0, 1.0)).length() < 1e-7, "{q:?}");
    }

    /// The engines answer through one entry point, the port's when `ssi` gives none.
    #[test]
    fn engines_share_one_entry_point() {
        let k = Kernel::default();
        let (s, p) = (
            sphere(&k, 1.0),
            plane(
                Vec3::new(0.0, 0.0, 0.5),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
            ),
        );
        let (d1, d2) = (
            p.natural_uv_domain_if_built(),
            s.natural_uv_domain_if_built(),
        );
        for engine in [Engine::Ssi, Engine::SsiThenPort] {
            let x =
                intersect(engine, &k, &p, &d1, &s, &d2, [true, true], Some(1e-6), None).unwrap();
            assert!(!x.curves.curves_3d.is_empty(), "{engine:?}");
        }
    }

    /// A shallow crossing (sin(angle) ~ 4.47e-4, below `curves::SIN_CROSSING = 1e-3`,
    /// depth 1e-4 = 10x tolerance) keeps its proved `Crossing` kind instead of being
    /// relabeled `Tangent` from sampled normals; true tangent curves stay `Tangent`
    /// and coincident region boundaries stay `RegionBoundary`.
    #[test]
    fn proved_curve_kind_survives_curve_fitting() {
        let k = Kernel::default();

        // 1. Shallow sphere/plane crossing: R = 1000, plane at z = R - 1e-4.
        //    Circle radius sqrt(h * (2R - h)) ~ 0.4472, sin(theta) = r / R ~ 4.47e-4 < 1e-3.
        let r_sphere = 1000.0;
        let h = 1e-4;
        let z_cut = r_sphere - h;
        let s = sphere(&k, r_sphere);
        let p = plane(
            Vec3::new(0.0, 0.0, z_cut),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let x = global_surface_intersect(
            &k,
            &p,
            &p.natural_uv_domain_if_built(),
            &s,
            &s.natural_uv_domain_if_built(),
            Some(1e-5),
            None,
        )
        .unwrap()
        .curves;
        assert!(!x.curves_3d.is_empty());
        assert!(
            x.curve_types.iter().all(|&t| t == TsectCurveType::Crossing),
            "shallow crossing misclassified as {:?}",
            x.curve_types
        );
        let expected_r = (h * (2.0 * r_sphere - h)).sqrt();
        check(
            &k,
            &x,
            [&p, &s],
            |q| {
                ((q.x * q.x + q.y * q.y).sqrt() - expected_r)
                    .abs()
                    .max((q.z - z_cut).abs())
            },
            1e-5,
        );

        // 2. True tangent curve: cylinder of radius 1 tangent to plane x = 1.
        let cyl = cylinder(&k, 1.0);
        let tan_plane = plane(
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let x_tan = run(&k, &tan_plane, &cyl);
        assert!(!x_tan.curves_3d.is_empty());
        assert!(
            x_tan
                .curve_types
                .iter()
                .all(|&t| t == TsectCurveType::Tangent),
            "true tangent line misclassified as {:?}",
            x_tan.curve_types
        );

        // 3. Coincident region boundary: two overlapping squares on z = 0.
        let p1 = plane(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let p2 = plane(
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        let x_coinc = run(&k, &p1, &p2);
        assert!(!x_coinc.curves_3d.is_empty());
        assert!(
            x_coinc
                .curve_types
                .iter()
                .all(|&t| t == TsectCurveType::RegionBoundary),
            "coincident region boundary misclassified as {:?}",
            x_coinc.curve_types
        );
    }

    /// Helper: builds the 19x7 wavy bicubic B-spline patch from SolidCraft #4547.
    fn issue_4547_wavy_patch() -> Patch {
        use solidcore::math::det;
        let z_bot = |x: f64, y: f64| -> f64 {
            48.0 + 3.0 * det::sin(x / 20.0)
                + 2.5 * det::cos(y / 18.0)
                + 1.2 * det::sin((x + y) / 25.0)
        };
        let mut poles = Vec::new();
        for k in 0..19 {
            let x = -45.0 + 90.0 * f64::from(k) / 18.0;
            for j in 0..7 {
                let y = -45.0 + 15.0 * f64::from(j);
                poles.push([x, y, z_bot(x, y)]);
            }
        }
        let u_knots = vec![
            0.0,
            0.0,
            0.0,
            0.0,
            1.0 / 16.0,
            2.0 / 16.0,
            3.0 / 16.0,
            4.0 / 16.0,
            5.0 / 16.0,
            6.0 / 16.0,
            7.0 / 16.0,
            8.0 / 16.0,
            9.0 / 16.0,
            10.0 / 16.0,
            11.0 / 16.0,
            12.0 / 16.0,
            13.0 / 16.0,
            14.0 / 16.0,
            15.0 / 16.0,
            1.0,
            1.0,
            1.0,
            1.0,
        ];
        let v_knots = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
        Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 19,
            v_count: 7,
            poles,
            weights: None,
            u_knots,
            v_knots,
            analytic: None,
        }
    }

    /// Helper: builds a `solidcore::nurbs::srf_basic::Surface` from a `Patch`.
    fn patch_to_nurb(p: &Patch) -> solidcore::nurbs::srf_basic::Surface {
        use solidcore::nurbs::math::{CPoint, NOW};
        let mut net = Vec::with_capacity(p.u_count);
        for i in 0..p.u_count {
            let mut row = Vec::with_capacity(p.v_count);
            for j in 0..p.v_count {
                let idx = i * p.v_count + j;
                let [x, y, z] = p.poles[idx];
                let cp = match &p.weights {
                    Some(ws) => {
                        let w = ws[idx];
                        CPoint {
                            x: x * w,
                            y: y * w,
                            z: z * w,
                            w,
                        }
                    }
                    None => CPoint { x, y, z, w: NOW },
                };
                row.push(cp);
            }
            net.push(row);
        }
        solidcore::nurbs::srf_basic::Surface::new(
            net,
            p.u_degree,
            p.v_degree,
            p.u_knots.clone(),
            p.v_knots.clone(),
        )
        .unwrap()
    }

    /// Helper: converts a `solidcore::nurbs::srf_basic::Surface` back to a `Patch`.
    fn nurb_to_patch(s: &solidcore::nurbs::srf_basic::Surface) -> Patch {
        let (u_degree, v_degree) = s.degrees();
        let rows: Vec<&[solidcore::nurbs::math::CPoint]> = s.rows().collect();
        let u_count = rows.len();
        let v_count = rows.first().map_or(0, |r| r.len());
        let rational = s.is_rational();
        let mut poles = Vec::with_capacity(u_count * v_count);
        let mut weights = if rational {
            Some(Vec::with_capacity(u_count * v_count))
        } else {
            None
        };
        for row in rows {
            for cp in row {
                if let Some(ws) = &mut weights {
                    poles.push([cp.x / cp.w, cp.y / cp.w, cp.z / cp.w]);
                    ws.push(cp.w);
                } else {
                    poles.push([cp.x, cp.y, cp.z]);
                }
            }
        }
        Patch {
            u_degree,
            v_degree,
            u_count,
            v_count,
            poles,
            weights,
            u_knots: s.u_knots().to_vec(),
            v_knots: s.v_knots().to_vec(),
            analytic: None,
        }
    }

    /// Helper: applies a dihedral orientation `(swap_uv, flip_u, flip_v)` and affine knot map
    /// `(u_scale * u + u_shift, v_scale * v + v_shift)` to a `Patch`.
    fn reparam_patch(
        p: &Patch,
        swap_uv: bool,
        flip_u: bool,
        flip_v: bool,
        u_scale: f64,
        u_shift: f64,
        v_scale: f64,
        v_shift: f64,
    ) -> Patch {
        let mut nu = p.u_count;
        let mut nv = p.v_count;
        let mut grid: Vec<Vec<([f64; 3], Option<f64>)>> = (0..nu)
            .map(|i| {
                (0..nv)
                    .map(|j| {
                        let idx = i * nv + j;
                        (p.poles[idx], p.weights.as_ref().map(|ws| ws[idx]))
                    })
                    .collect()
            })
            .collect();
        let mut uk = p.u_knots.clone();
        let mut vk = p.v_knots.clone();
        let mut du = p.u_degree;
        let mut dv = p.v_degree;
        if flip_u {
            grid.reverse();
            uk = uk.into_iter().rev().map(|k| -k).collect();
        }
        if flip_v {
            for row in &mut grid {
                row.reverse();
            }
            vk = vk.into_iter().rev().map(|k| -k).collect();
        }
        if swap_uv {
            let mut t = vec![vec![([0.0; 3], None); nu]; nv];
            for i in 0..nu {
                for j in 0..nv {
                    t[j][i] = grid[i][j];
                }
            }
            grid = t;
            core::mem::swap(&mut nu, &mut nv);
            core::mem::swap(&mut du, &mut dv);
            core::mem::swap(&mut uk, &mut vk);
        }
        uk = uk.into_iter().map(|k| k * u_scale + u_shift).collect();
        vk = vk.into_iter().map(|k| k * v_scale + v_shift).collect();
        let mut poles = Vec::with_capacity(nu * nv);
        let mut weights = p.weights.as_ref().map(|_| Vec::with_capacity(nu * nv));
        for row in grid {
            for (pt, w) in row {
                poles.push(pt);
                if let (Some(ws), Some(wv)) = (&mut weights, w) {
                    ws.push(wv);
                }
            }
        }
        Patch {
            u_degree: du,
            v_degree: dv,
            u_count: nu,
            v_count: nv,
            poles,
            weights,
            u_knots: uk,
            v_knots: vk,
            analytic: None,
        }
    }

    /// SolidCraft #4547: 19x7 wavy bicubic B-spline pair (identical, reversed + shifted knots,
    /// swapped/flipped sub-patch, and end-to-end `global_surface_intersect`) must certify exact
    /// `RegionBoundary` without hitting `Error::Tangent`.
    #[test]
    fn issue_4547_wavy_bspline_coincident_identical_reversed_and_subpatch() {
        use solidcore::nurbs::b_spline_surface::BSplineSurface;

        let a = issue_4547_wavy_patch();

        // 1. Identical pair.
        let inter_id = intersect_bodies(
            core::slice::from_ref(&a),
            core::slice::from_ref(&a),
            &Options::default(),
        )
        .expect("identical wavy B-splines must succeed");
        assert_eq!(inter_id.curves.len(), 1);
        assert!(inter_id.curves[0].closed);
        assert_eq!(inter_id.curves[0].kind, patches::CurveKind::RegionBoundary);
        assert_eq!(inter_id.stats.pairs, 0);

        // 2. Reversed v + shifted v_knots [3..4] + affinely scaled u_knots (as in opposite-normal contact).
        let b_rev = reparam_patch(&a, false, false, true, 2.0, -5.0, 1.0, 4.0);
        let inter_rev = intersect_bodies(
            core::slice::from_ref(&a),
            core::slice::from_ref(&b_rev),
            &Options::default(),
        )
        .expect("reversed + affinely reparameterized wavy B-splines must succeed");
        assert_eq!(inter_rev.curves.len(), 1);
        assert!(inter_rev.curves[0].closed);
        assert_eq!(inter_rev.curves[0].kind, patches::CurveKind::RegionBoundary);
        assert_eq!(inter_rev.stats.pairs, 0);

        // 3a. Exact dyadic sub-patch [0.0, 0.5] x [0.0, 0.5], swapped u<->v and flipped u:
        //     pure power-of-2 knot insertion preserves exact algebraic identity so `ExactRat`
        //     Tier 1 certifies exact `RegionBoundary` directly.
        let dyadic_k = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let mut dyadic_poles = Vec::with_capacity(25);
        for i in 0..5 {
            let x = -20.0 + 10.0 * f64::from(i);
            for j in 0..5 {
                let y = -16.0 + 8.0 * f64::from(j);
                let z = 40.0 + 0.0625 * x * x - 0.03125 * y * y + 0.03125 * x * y;
                dyadic_poles.push([x, y, z]);
            }
        }
        let a_dyadic = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 5,
            v_count: 5,
            poles: dyadic_poles,
            weights: None,
            u_knots: dyadic_k.clone(),
            v_knots: dyadic_k,
            analytic: None,
        };
        let nurb_dyadic = patch_to_nurb(&a_dyadic);
        let sub_dyadic = solidcore::nurbs::srf_tool::p1::extract_patch(
            &nurb_dyadic,
            solidcore::nurbs::geom::Rectangle {
                ul: 0.0,
                ur: 0.5,
                vb: 0.0,
                vt: 0.5,
            },
        )
        .unwrap();
        let b_sub = reparam_patch(
            &nurb_to_patch(&sub_dyadic),
            true,
            true,
            false,
            1.5,
            2.0,
            0.5,
            -1.0,
        );
        let inter_sub = intersect_bodies(
            core::slice::from_ref(&a_dyadic),
            &[b_sub],
            &Options::default(),
        )
        .expect("exact dyadic swapped/flipped sub-patch must certify exact RegionBoundary");
        assert_eq!(inter_sub.curves.len(), 1);
        assert!(inter_sub.curves[0].closed);
        assert_eq!(inter_sub.curves[0].kind, patches::CurveKind::RegionBoundary);
        for pt in &inter_sub.curves[0].points {
            assert!(
                pt.a.u >= -1e-9 && pt.a.u <= 0.5 + 1e-9 && pt.a.v >= -1e-9 && pt.a.v <= 0.5 + 1e-9,
                "sub-patch boundary point outside [0.0, 0.5]^2: {:?}",
                pt.a
            );
        }

        // 3b. Uniform-knot 19x7 `extract_patch` sub-patch [0.25, 0.75]^2 introduces `2/3` f64
        //     rounding (~1e-15) plus Boehm outward rounding (~1e-11 at coordinate scale ~50), so
        //     Tier 2 certifies tight proximity <= 1e-9 while Tier 1 exact identity does not falsely
        //     claim zero.
        let nurb_a = patch_to_nurb(&a);
        let sub_nurb = solidcore::nurbs::srf_tool::p1::extract_patch(
            &nurb_a,
            solidcore::nurbs::geom::Rectangle {
                ul: 0.25,
                ur: 0.75,
                vb: 0.25,
                vt: 0.75,
            },
        )
        .unwrap();
        let b_sub_nd = reparam_patch(
            &nurb_to_patch(&sub_nurb),
            true,
            true,
            false,
            1.5,
            2.0,
            0.5,
            -1.0,
        );
        let nurb_sub_nd = patch_to_nurb(&b_sub_nd);
        let prox = solidcore::surface::bspline_coincide::certify_nurbs_within_tolerance(
            &nurb_a,
            &nurb_sub_nd,
            1e-9,
            false,
        )
        .expect("19x7 extracted sub-patch must certify Tier-2 proximity <= 1e-9");
        assert!(prox <= 1e-9, "expected tight proximity bound, got {prox:e}");

        // 4. End-to-end `global_surface_intersect` on `solidcore::surface::Surface` -> `TsectCurveType::RegionBoundary`.
        let k = Kernel::default();
        let sa = Surface::from(BSplineSurface::from_nurb(nurb_a, false));
        let sb = Surface::from(BSplineSurface::from_nurb(patch_to_nurb(&b_rev), false));
        let x = global_surface_intersect(
            &k,
            &sa,
            &sa.natural_uv_domain_if_built(),
            &sb,
            &sb.natural_uv_domain_if_built(),
            Some(1e-5),
            None,
        )
        .expect("global_surface_intersect on #4547 wavy B-splines must succeed")
        .curves;
        assert!(!x.curves_3d.is_empty());
        assert!(
            x.curve_types
                .iter()
                .all(|&t| t == TsectCurveType::RegionBoundary),
            "expected RegionBoundary, got {:?}",
            x.curve_types
        );
    }

    /// Rational bicubic B-spline pair with scaled weights `(lambda X, lambda W)`, degree elevation,
    /// and `u <-> v` swap certifies exact `RegionBoundary` via `X1 W2 - X2 W1 == 0`.
    #[test]
    fn rational_bicubic_scaled_weights_and_swapped_uv_certified_coincident() {
        use solidcore::nurbs::b_spline_surface::BSplineSurface;

        // Part 1 (end-to-end `global_surface_intersect`): alternating `(i + j) % 2` weights
        // produce non-power-of-2 elevated weights (`w = 5, 6, 7`) whose `c / w` Cartesian
        // division is non-terminating in binary, proving `ExactPatchSource` certifies exact
        // algebraic identity directly on untouched homogeneous poles without `c / w` round-trip.
        let k = Kernel::default();
        let uk = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let vk = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let mut poles = Vec::new();
        let mut weights = Vec::new();
        for i in 0..5 {
            for j in 0..4 {
                let x = -4.0 + 2.0 * f64::from(i);
                let y = -3.0 + 2.0 * f64::from(j);
                let z = 1.0 + 0.25 * x * x - 0.125 * y * y + 0.0625 * x * y;
                poles.push([x, y, z]);
                weights.push(if (i + j) % 2 == 0 { 1.0 } else { 2.0 });
            }
        }
        let a_alt = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 5,
            v_count: 4,
            poles: poles.clone(),
            weights: Some(weights.clone()),
            u_knots: uk.clone(),
            v_knots: vk.clone(),
            analytic: None,
        };
        let b_alt_scaled = Patch {
            weights: Some(weights.iter().map(|&w| 4.0 * w).collect()),
            ..a_alt.clone()
        };
        let b_alt_elev = solidcore::nurbs::srf_tool::p2::elevate_degree(
            &patch_to_nurb(&b_alt_scaled),
            1,
            solidcore::nurbs::srf_basic::Direction::U,
        )
        .unwrap();
        let sa = Surface::from(BSplineSurface::from_nurb(patch_to_nurb(&a_alt), false));
        let sb = Surface::from(BSplineSurface::from_nurb(b_alt_elev, false));
        let da = sa.natural_uv_domain_if_built();
        let db = sb.natural_uv_domain_if_built();
        let gsi = global_surface_intersect(&k, &sa, &da, &sb, &db, None, None)
            .expect("global_surface_intersect must certify exact rational identity with w=5,6,7");
        assert!(
            !gsi.curves.curves_3d.is_empty()
                && gsi
                    .curves
                    .curve_types
                    .iter()
                    .all(|&t| t == TsectCurveType::RegionBoundary),
            "expected RegionBoundary curves from global_surface_intersect, got {:?}",
            gsi.curves.curve_types
        );

        // Part 2 (direct `intersect_bodies` with swapped/flipped/remapped Cartesian `Patch`):
        // vary weights along `v` only so `u`-elevation keeps exact power-of-2 weights (`4.0`, `8.0`)
        // and the Cartesian `Patch` itself is an exact algebraic identity over Q.
        let weights_v: Vec<f64> = (0..5)
            .flat_map(|_| (0..4).map(|j| if j % 2 == 0 { 1.0 } else { 2.0 }))
            .collect();
        let a = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 5,
            v_count: 4,
            poles,
            weights: Some(weights_v.clone()),
            u_knots: uk,
            v_knots: vk,
            analytic: None,
        };
        let b_scaled = Patch {
            weights: Some(weights_v.iter().map(|&w| 4.0 * w).collect()),
            ..a.clone()
        };
        let b_elev = solidcore::nurbs::srf_tool::p2::elevate_degree(
            &patch_to_nurb(&b_scaled),
            1,
            solidcore::nurbs::srf_basic::Direction::U,
        )
        .unwrap();
        let b = reparam_patch(
            &nurb_to_patch(&b_elev),
            true,
            true,
            false,
            2.0,
            -2.0,
            0.5,
            4.0,
        );

        let inter = intersect_bodies(&[a], &[b], &Options::default())
            .expect("rational scaled/elevated/swapped pair must certify RegionBoundary");
        assert_eq!(inter.curves.len(), 1);
        assert!(inter.curves[0].closed);
        assert_eq!(inter.curves[0].kind, patches::CurveKind::RegionBoundary);
        assert_eq!(inter.stats.pairs, 0);
    }

    /// Doot Round 6 partial-coincidence `C^2` peel fixture:
    /// `S1(u, v) = (u, v, h(u, v))`, `S2(u, v) = (u, v, h(u, v) + (u - 0.5)_+^3)`.
    /// Values, normals, and 2nd derivatives all agree at `u = 0.5`.
    /// Must certify exact `RegionBoundary` on `u <= 0.5` (including the peel line `u = 0.5`)
    /// without falsely marking `u > 0.5` coincident; AND when `S2` subsequently crosses back
    /// through `S1` on `[0.7, 1.0]`, must emit BOTH the `RegionBoundary` AND the `Crossing`!
    #[test]
    fn doot_round6_partial_coincidence_c2_peel_fixture() {
        // Part 1: Pure C^2 peel at u = 0.5 (`u <= 0.5` Identical, `u > 0.5` GraphPeelApart).
        let uk = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let vk = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let gu = [0.0, 1.0 / 6.0, 0.5, 5.0 / 6.0, 1.0];
        let gv = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
        let mut poles1 = Vec::new();
        for &u in &gu {
            for &v in &gv {
                let z = 0.2 * u * u * u - 0.1 * u * v + 0.15 * v * v * v;
                poles1.push([u, v, z]);
            }
        }
        let mut poles2 = poles1.clone();
        // On uk = [0,0,0,0, 0.5, 1,1,1,1], N_{4,3}(u) = 8 * (u - 0.5)_+^3, so +0.125 is exact.
        for p in &mut poles2[16..20] {
            p[2] += 0.125;
        }
        let s1 = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 5,
            v_count: 4,
            poles: poles1,
            weights: None,
            u_knots: uk.clone(),
            v_knots: vk.clone(),
            analytic: None,
        };
        let s2 = Patch {
            poles: poles2,
            ..s1.clone()
        };

        let inter = intersect_bodies(&[s1], &[s2], &Options::default())
            .expect("C^2 peel partial coincidence must succeed");
        assert_eq!(inter.curves.len(), 1);
        assert!(inter.curves[0].closed);
        assert_eq!(inter.curves[0].kind, patches::CurveKind::RegionBoundary);
        assert_eq!(inter.stats.pairs, 0);
        // No boundary point may stray into the diverging region u > 0.5.
        for pt in &inter.curves[0].points {
            assert!(
                pt.a.u <= 0.5 + 1e-9,
                "diverging region u > 0.5 falsely marked coincident: u = {}",
                pt.a.u
            );
        }
        // The peel line u = 0.5 must be present across v in [0, 1].
        let peel_pts: Vec<f64> = inter.curves[0]
            .points
            .iter()
            .filter(|pt| (pt.a.u - 0.5).abs() < 1e-9)
            .map(|pt| pt.a.v)
            .collect();
        assert!(
            peel_pts.len() >= 2,
            "peel line u = 0.5 missing from RegionBoundary"
        );
        let v_min = peel_pts.iter().copied().fold(f64::INFINITY, f64::min);
        let v_max = peel_pts.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        assert!(
            v_min <= 1e-9 && v_max >= 1.0 - 1e-9,
            "peel span [{v_min}, {v_max}]"
        );

        // Part 2: Coincident on [0, 0.4], C^2 peel upward on [0.4, 0.7], transverse crossing back
        // through S1 inside [0.7, 1.0]. Because unresolved non-separated cells remain on [0.7, 1.0],
        // Doot Round 7d #4 requires exact coincidence interception to disable itself rather than
        // dropping the crossing or handing off rounded zero-error rational Bézier cells; the
        // fallback SSI solver must never return a false crossing-free coincidence result.
        let uk3 = vec![0.0, 0.0, 0.0, 0.0, 0.4, 0.7, 1.0, 1.0, 1.0, 1.0];
        let gu3 = [0.0, 0.4 / 3.0, 1.1 / 3.0, 2.1 / 3.0, 2.7 / 3.0, 1.0];
        let mut p1_3 = Vec::new();
        for &u in &gu3 {
            for &v in &gv {
                p1_3.push([u, v, 0.1 * u * u - 0.05 * v * v]);
            }
        }
        let mut p2_3 = p1_3.clone();
        // Row 4 affects [0.4, 1.0] (+0.2 -> strict upward peel on (0.4, 0.7]);
        // Row 5 affects [0.7, 1.0] (-0.3 -> transverse crossing back through S1 inside (0.7, 1.0)).
        for p in &mut p2_3[16..20] {
            p[2] += 0.2;
        }
        for p in &mut p2_3[20..24] {
            p[2] -= 0.3;
        }
        let a3 = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 6,
            v_count: 4,
            poles: p1_3,
            weights: None,
            u_knots: uk3,
            v_knots: vk,
            analytic: None,
        };
        let b3 = Patch {
            poles: p2_3,
            ..a3.clone()
        };
        // Interception must disable itself when unresolved crossing cells remain on [0.7, 1.0]:
        // fallback SSI must NEVER return a crossing-free coincidence-only Ok result.
        match intersect_bodies(&[a3], &[b3], &Options::default()) {
            Err(_) => {}
            Ok(inter3) => {
                let has_cross = inter3
                    .curves
                    .iter()
                    .any(|c| c.kind == patches::CurveKind::Crossing);
                assert!(
                    has_cross,
                    "peel + crossing patch pair must never silently drop the crossing on [0.7, 1.0]"
                );
            }
        }
    }

    /// Doot Round 6 adversarial counterexample: two patches with 4 identical boundary edges +
    /// identical coarse-grid samples plus a localized interior spline bump MUST NOT certify
    /// the bumped spans as coincident.
    #[test]
    fn doot_round6_interior_unsampled_spline_bump_not_certified_coincident() {
        use solidcore::math::det;

        // Case A: 4x4 spans (7x7 poles), center pole (3, 3) bumped -> support covers all spans,
        // all 4 boundaries remain identical -> ZERO coincident spans.
        let uk = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
        let mut poles_a = Vec::new();
        for i in 0..7 {
            let u = f64::from(i) / 6.0;
            for j in 0..7 {
                let v = f64::from(j) / 6.0;
                poles_a.push([u, v, 0.1 * det::sin(3.0 * u) * det::cos(3.0 * v)]);
            }
        }
        let mut poles_b = poles_a.clone();
        poles_b[3 * 7 + 3][2] += 1e-3;
        let a = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 7,
            v_count: 7,
            poles: poles_a,
            weights: None,
            u_knots: uk.clone(),
            v_knots: uk,
            analytic: None,
        };
        let b = Patch {
            poles: poles_b,
            ..a.clone()
        };
        let net_a = solidcore::surface::bspline_coincide::SurfaceNet::from_nurb(&patch_to_nurb(&a))
            .unwrap();
        let net_b = solidcore::surface::bspline_coincide::SurfaceNet::from_nurb(&patch_to_nurb(&b))
            .unwrap();
        assert!(
            solidcore::surface::bspline_coincide::certify_bspline_coincidence(&net_a, &net_b)
                .is_none()
        );
        let opts = Options {
            budget: 200,
            ..Options::default()
        };
        if let Ok(inter) = intersect_bodies(&[a], &[b], &opts) {
            assert!(
                inter
                    .curves
                    .iter()
                    .all(|c| c.kind != patches::CurveKind::RegionBoundary),
                "interior bumped patch must never be certified RegionBoundary"
            );
        }

        // Case B: 7x7 spans (10x10 poles), center pole (5, 5) bumped -> localized interior blister
        // on [2/7, 6/7]^2 surrounded by an outer ring of identical spans. The blister cells must
        // be excluded as GraphPeelApart (creating an inner hole peel boundary around the blister).
        let uk7: Vec<f64> = [0.0, 0.0, 0.0, 0.0]
            .into_iter()
            .chain((1..7).map(|i| f64::from(i) / 7.0))
            .chain([1.0, 1.0, 1.0, 1.0])
            .collect();
        let mut p7_a = Vec::new();
        for i in 0..10 {
            let u = f64::from(i) / 9.0;
            for j in 0..10 {
                let v = f64::from(j) / 9.0;
                p7_a.push([u, v, 0.05 * u * v]);
            }
        }
        let mut p7_b = p7_a.clone();
        p7_b[5 * 10 + 5][2] += 1e-2;
        let a7 = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 10,
            v_count: 10,
            poles: p7_a,
            weights: None,
            u_knots: uk7.clone(),
            v_knots: uk7,
            analytic: None,
        };
        let b7 = Patch {
            poles: p7_b,
            ..a7.clone()
        };
        let inter7 = intersect_bodies(&[a7], &[b7], &Options::default()).expect(
            "localized interior blister must resolve via outer RegionBoundary + inner peel loop",
        );
        assert_eq!(
            inter7.curves.len(),
            2,
            "expected outer domain loop + inner blister peel hole, got {}",
            inter7.curves.len()
        );
        assert!(inter7
            .curves
            .iter()
            .all(|c| c.closed && c.kind == patches::CurveKind::RegionBoundary));
    }

    /// Doot Round 6 proximity counterexample: `Delta = eps * (1 - u^2) * (1 - v^2)` with
    /// `eps = 0.5 * tol` (`tol = 1e-5`, so `sup |Delta| = 5e-6 < tol`, vanishing on all 4 edges)
    /// MUST NOT be certified as exact algebraic identity `RegionBoundary`.
    #[test]
    fn doot_round6_proximity_counterexample_not_exact_identity() {
        let qk = vec![-1.0, -1.0, -1.0, 1.0, 1.0, 1.0];
        let eps = 0.5e-5;
        let b2 = [0.0, 2.0, 0.0];
        let mut poles_a = Vec::new();
        let mut poles_b = Vec::new();
        for (i, &bi) in b2.iter().enumerate() {
            let x = -1.0 + (i as f64);
            for (j, &bj) in b2.iter().enumerate() {
                let y = -1.0 + (j as f64);
                let z = 0.1 * x * y;
                poles_a.push([x, y, z]);
                poles_b.push([x, y, z + eps * bi * bj]);
            }
        }
        let a = Patch {
            u_degree: 2,
            v_degree: 2,
            u_count: 3,
            v_count: 3,
            poles: poles_a,
            weights: None,
            u_knots: qk.clone(),
            v_knots: qk,
            analytic: None,
        };
        let b = Patch {
            poles: poles_b,
            ..a.clone()
        };
        let net_a = solidcore::surface::bspline_coincide::SurfaceNet::from_nurb(&patch_to_nurb(&a))
            .unwrap();
        let net_b = solidcore::surface::bspline_coincide::SurfaceNet::from_nurb(&patch_to_nurb(&b))
            .unwrap();
        assert!(
            solidcore::surface::bspline_coincide::certify_bspline_coincidence(&net_a, &net_b)
                .is_none()
        );
        let opts = Options {
            budget: 200,
            ..Options::default()
        };
        if let Ok(inter) = intersect_bodies(&[a], &[b], &opts) {
            assert!(
                inter
                    .curves
                    .iter()
                    .all(|c| c.kind != patches::CurveKind::RegionBoundary),
                "sub-tolerance proximity must NEVER be emitted as exact RegionBoundary"
            );
        }
    }

    /// Guard: `Options { exact_nets: false, .. }` (used when either surface has a fitted or
    /// uncertified procedural net) must refuse exact B-spline coincidence.
    #[test]
    fn fitted_net_flag_disables_exact_bspline_coincidence() {
        use solidcore::math::det;
        // 2x2-span piecewise bicubic wavy patch (not a single algebraic polynomial, so only
        // `bspline_coincide::check` can certify exact coincidence).
        let uk = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let mut poles = Vec::new();
        for i in 0..5 {
            let x = f64::from(i) / 4.0;
            for j in 0..5 {
                let y = f64::from(j) / 4.0;
                poles.push([
                    x,
                    y,
                    0.3 * det::sin(3.0 * x) + 0.25 * det::cos(2.5 * y) + 0.1 * x * y,
                ]);
            }
        }
        let a = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 5,
            v_count: 5,
            poles,
            weights: None,
            u_knots: uk.clone(),
            v_knots: uk,
            analytic: None,
        };
        // Exact nets enabled -> certified RegionBoundary.
        let ok = intersect_bodies(
            core::slice::from_ref(&a),
            core::slice::from_ref(&a),
            &Options::default(),
        )
        .expect("exact_nets: true should certify exact B-spline coincidence");
        assert_eq!(ok.curves.len(), 1);
        assert_eq!(ok.curves[0].kind, patches::CurveKind::RegionBoundary);
        // Exact nets disabled -> must NOT claim exact RegionBoundary.
        let opts = Options {
            exact_nets: false,
            budget: 100,
            ..Options::default()
        };
        let res = intersect_bodies(core::slice::from_ref(&a), core::slice::from_ref(&a), &opts);
        assert!(
            res.is_err(),
            "exact_nets: false must bypass exact B-spline coincidence, got {res:?}"
        );
    }

    /// Doot Round 7c Blocker 1: `patch_of` divides `c / w` before `Patch` construction, which is
    /// non-injective at `q = 1.515625`, `q' = q.next_up()`, `w = 3.0` (`q / 3.0 == q' / 3.0` in
    /// `f64`). Passing two parallel bilinear rational `NurbSurface`s with homogeneous `z`-poles
    /// `q` vs `q'` and `w = 3.0` through `global_surface_intersect` MUST inspect the untouched
    /// homogeneous nets in `ExactRat` and NOT certify exact coincidence!
    #[test]
    fn non_injective_hom_roundtrip_distinct_planes_not_coincident() {
        use solidcore::nurbs::b_spline_surface::BSplineSurface;
        use solidcore::nurbs::math::CPoint;
        use solidcore::nurbs::srf_basic::Surface as NurbSurface;

        let q = 1.515_625_f64;
        let q_prime = f64::from_bits(q.to_bits() + 1);
        let w = 3.0_f64;
        assert_ne!(q.to_bits(), q_prime.to_bits());
        assert_eq!((q / w).to_bits(), (q_prime / w).to_bits());

        let make_plane = |z_hom: f64| -> Surface {
            let uk = vec![0.0, 0.0, 1.0, 1.0];
            let vk = vec![0.0, 0.0, 1.0, 1.0];
            let net = vec![
                vec![
                    CPoint {
                        x: 0.0,
                        y: 0.0,
                        z: z_hom,
                        w,
                    },
                    CPoint {
                        x: 0.0,
                        y: w,
                        z: z_hom,
                        w,
                    },
                ],
                vec![
                    CPoint {
                        x: w,
                        y: 0.0,
                        z: z_hom,
                        w,
                    },
                    CPoint {
                        x: w,
                        y: w,
                        z: z_hom,
                        w,
                    },
                ],
            ];
            let nurb = NurbSurface::new(net, 1, 1, uk, vk).unwrap();
            Surface::from(BSplineSurface::from_nurb(nurb, false))
        };

        let k = Kernel::default();
        let s1 = make_plane(q);
        let s2 = make_plane(q_prime);
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        // Must NOT certify exact coincidence (`RegionBoundary`)! Because Cartesian projection collapses
        // the `Patch` poles to equal planes, the exact check rejects and general SSI sees a
        // parallel plane tangency/empty result — verify via `bspline_coincide::check` directly
        // AND verify `global_surface_intersect` never certifies exact `BSplineCoincidence`.
        let a = patch::exact_patch(&k, &s1, &dom).unwrap();
        let b = patch::exact_patch(&k, &s2, &dom).unwrap();
        let (pa, ea) = (a.patch, a.source);
        let (pb, eb) = (b.patch, b.source);
        let net_a =
            solidcore::surface::bspline_coincide::SurfaceNet::from_exact_homogeneous_restricted(
                ea.u_degree,
                ea.v_degree,
                ea.u_count,
                ea.v_count,
                ea.u_knots.clone(),
                ea.v_knots.clone(),
                ea.hom_poles.clone(),
                ea.clip_domain,
                pa.domain().unwrap(),
                vec![],
            );
        // Also verify with non-empty pieces via `global_surface_intersect`:
        assert!(net_a.is_none()); // empty pieces guard
        let (pieces_a, pieces_b) = (pa.bezier_pieces(0).unwrap(), pb.bezier_pieces(0).unwrap());
        let to_bez = |p: &patches::piece::Piece| solidcore::surface::bspline_coincide::BezCell {
            u0: p.u0,
            u1: p.u1,
            v0: p.v0,
            v1: p.v1,
            du: p.du,
            dv: p.dv,
            c: p.c.clone(),
            err_xyz: 0.0,
            err_w: 0.0,
        };
        let net_a =
            solidcore::surface::bspline_coincide::SurfaceNet::from_exact_homogeneous_restricted(
                ea.u_degree,
                ea.v_degree,
                ea.u_count,
                ea.v_count,
                ea.u_knots,
                ea.v_knots,
                ea.hom_poles,
                ea.clip_domain,
                pa.domain().unwrap(),
                pieces_a.iter().map(to_bez).collect(),
            )
            .unwrap();
        let net_b =
            solidcore::surface::bspline_coincide::SurfaceNet::from_exact_homogeneous_restricted(
                eb.u_degree,
                eb.v_degree,
                eb.u_count,
                eb.v_count,
                eb.u_knots,
                eb.v_knots,
                eb.hom_poles,
                eb.clip_domain,
                pb.domain().unwrap(),
                pieces_b.iter().map(to_bez).collect(),
            )
            .unwrap();
        assert!(
            solidcore::surface::bspline_coincide::certify_bspline_coincidence_exact(&net_a, &net_b)
                .is_none(),
            "distinct homogeneous planes q vs next_up(q) at w=3 MUST NOT certify exact coincidence"
        );

        // Also test end-to-end through `global_surface_intersect` on a 2x2-span wavy rational
        // bicubic (no algebraic form, so only `bspline_coincide::check` can intercept): shifting
        // one homogeneous z-pole from `q` to `q_prime` at `w = 3.0` leaves `patch_of`'s rounded
        // Cartesian poles bit-identical, yet `global_surface_intersect` MUST refuse exact
        // coincidence (never emitting a false `RegionBoundary`).
        let uk = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let mut net_w1 = Vec::new();
        for i in 0..5 {
            let mut row = Vec::new();
            let x = f64::from(i) / 4.0;
            for j in 0..5 {
                let y = f64::from(j) / 4.0;
                let z = if i == 2 && j == 2 {
                    q
                } else {
                    w * (0.3 * solidcore::math::det::sin(3.0 * x)
                        + 0.25 * solidcore::math::det::cos(2.5 * y))
                };
                row.push(CPoint {
                    x: x * w,
                    y: y * w,
                    z,
                    w,
                });
            }
            net_w1.push(row);
        }
        let mut net_w2 = net_w1.clone();
        net_w2[2][2].z = q_prime;
        let sw1 = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(net_w1, 3, 3, uk.clone(), uk.clone()).unwrap(),
            false,
        ));
        let sw2 = Surface::from(BSplineSurface::from_nurb(
            NurbSurface::new(net_w2, 3, 3, uk.clone(), uk).unwrap(),
            false,
        ));
        let res = global_surface_intersect(&k, &sw1, &dom, &sw2, &dom, None, None);
        assert!(
            res.is_err(),
            "global_surface_intersect must NOT certify exact coincidence on non-injective c/w round-trip, got {res:?}"
        );
    }

    /// Doot Round 7c Blocker 3: a non-collapsed cubic wave edge `S(u, 0) = (2^-42 u, 0, u(u-1/2)(u-1))`
    /// whose endpoints `(0, 0, 0)`, `(2^-42, 0, 0)` and midpoint `(2^-43, 0, 0)` all lie within `2^-42`
    /// while hitting `z = +-3/64` at `u = 1/4, 3/4` MUST NOT be omitted as collapsed!
    #[test]
    fn cubic_wave_edge_not_omitted_as_collapsed() {
        use solidcore::math::det;

        let eps = det::powi(2.0, -42);
        // Exact cubic Bernstein coefficients of `u(u - 1/2)(u - 1)` on [0, 1] are `[0, 1/6, -1/6, 0]`.
        let bz = [0.0, 1.0 / 6.0, -1.0 / 6.0, 0.0];
        let mut poles = Vec::with_capacity(8);
        for (i, &z) in bz.iter().enumerate() {
            let x = eps * (i as f64) / 3.0;
            poles.push([x, 0.0, z]);
            poles.push([x, 1.0, z]);
        }
        let patch = Patch {
            u_degree: 3,
            v_degree: 1,
            u_count: 4,
            v_count: 2,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let inter = intersect_bodies(
            core::slice::from_ref(&patch),
            core::slice::from_ref(&patch),
            &Options::default(),
        )
        .expect("identical cubic-wave patches must resolve via exact RegionBoundary");
        assert!(
            !inter.curves.is_empty()
                && inter
                    .curves
                    .iter()
                    .all(|c| c.kind == patches::CurveKind::RegionBoundary),
            "all emitted boundary curves must be RegionBoundary, got {:?}",
            inter.curves.iter().map(|c| c.kind).collect::<Vec<_>>()
        );
        // Verify BOTH the `v = 0` and `v = 1` wave edges were genuinely sampled (not omitted as
        // collapsed!) and reach both +3/64 and -3/64!
        let (v0_z_min, v0_z_max) = inter
            .curves
            .iter()
            .flat_map(|c| c.points.iter())
            .filter(|q| q.a.v.abs() < 1e-9)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| {
                (lo.min(q.p[2]), hi.max(q.p[2]))
            });
        assert!(
            v0_z_max >= 0.045 && v0_z_min <= -0.045,
            "v=0 cubic wave edge must reach +-3/64 (~+-0.046875), got [{v0_z_min}, {v0_z_max}]"
        );
        let (v1_z_min, v1_z_max) = inter
            .curves
            .iter()
            .flat_map(|c| c.points.iter())
            .filter(|q| (q.a.v - 1.0).abs() < 1e-9)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), q| {
                (lo.min(q.p[2]), hi.max(q.p[2]))
            });
        assert!(
            v1_z_max >= 0.045 && v1_z_min <= -0.045,
            "v=1 cubic wave edge must reach +-3/64 (~+-0.046875), got [{v1_z_min}, {v1_z_max}]"
        );
    }

    /// Doot Round 7d #2: identical thin patches `S(u, v) = (2^-25 * u, v, v^3)` have
    /// two long rims `u = 0` and `u = 1` separated by only `2^-25 < ctx.link (2^-23)`.
    /// Exact topological stitching MUST preserve BOTH long rims intact (never letting
    /// 3D-proximity twin deduplication delete one rim).
    #[test]
    fn thin_patch_2_pow_neg_25_keeps_both_long_rims() {
        let w = solidcore::math::det::powi(2.0, -25);
        // z(v) = v^3 in degree-3 Bernstein on [0, 1]: control values [0, 0, 0, 1].
        // y(v) = v in degree-3 Bernstein on [0, 1]: control values [0, 1/3, 2/3, 1].
        // Using dyadic cubic z(v) = v^3 with dyadic y(v) = v (exact in binary -> [0, 1/4, 3/4, 1]
        // or degree-1 in u, degree-3 in v):
        let ys = [0.0, 0.25, 0.75, 1.0];
        let zs = [0.0, 0.0, 0.0, 1.0];
        let mut poles = Vec::with_capacity(8);
        for x in [0.0, w] {
            for (&y, &z) in ys.iter().zip(&zs) {
                poles.push([x, y, z]);
            }
        }
        let patch = Patch {
            u_degree: 1,
            v_degree: 3,
            u_count: 2,
            v_count: 4,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        let inter = intersect_bodies(
            core::slice::from_ref(&patch),
            core::slice::from_ref(&patch),
            &Options::default(),
        )
        .expect("identical thin patches must resolve via exact RegionBoundary");
        assert_eq!(
            inter.curves.len(),
            1,
            "thin patch boundary must stitch into 1 exact closed loop, got {}",
            inter.curves.len()
        );
        assert!(inter.curves[0].closed);
        assert_eq!(inter.curves[0].kind, patches::CurveKind::RegionBoundary);
        let pts = &inter.curves[0].points;
        let has_u0_mid = pts
            .iter()
            .any(|q| q.a.u == 0.0 && q.a.v > 0.2 && q.a.v < 0.8);
        let has_u1_mid = pts
            .iter()
            .any(|q| q.a.u == 1.0 && q.a.v > 0.2 && q.a.v < 0.8);
        assert!(
            has_u0_mid && has_u1_mid,
            "BOTH long rims u=0 ({has_u0_mid}) and u=1 ({has_u1_mid}) must survive stitching"
        );
    }

    /// Doot Round 7d #3 (periodic seam): two identical closed periodic B-spline tubes
    /// (closed along u with exact equal one-sided seam edges) MUST cancel the identified
    /// periodic seam in `ExactRat` and emit ONLY the two closed end rims (`v = 0` and `v = 1`).
    #[test]
    fn periodic_coincident_tube_cancels_seam() {
        // Exact closed 4-segment piecewise-linear square tube (closed in u: first and last
        // u-rows are identical, 4 spans in u ∈ [0, 1], 1 span in v ∈ [0, 1]).
        let ring = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]];
        let mut poles = Vec::with_capacity(10);
        for [x, y] in ring {
            poles.push([x, y, 0.0]);
            poles.push([x, y, 2.0]);
        }
        let patch = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 5,
            v_count: 2,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        assert!(patch.closed()[0] && !patch.closed()[1]);
        let inter = intersect_bodies(
            core::slice::from_ref(&patch),
            core::slice::from_ref(&patch),
            &Options::default(),
        )
        .expect("identical periodic tubes must resolve via exact RegionBoundary");
        assert_eq!(
            inter.curves.len(),
            2,
            "periodic tube coincidence must cancel the u-seam and emit only the 2 end rims, got {}",
            inter.curves.len()
        );
        for c in &inter.curves {
            assert!(c.closed, "each end rim must be a closed loop");
            assert_eq!(c.kind, patches::CurveKind::RegionBoundary);
            // Every point must lie on z == 0 or z == 2 (no vertical seam edges at 0 < z < 2!).
            assert!(
                c.points
                    .iter()
                    .all(|q| q.p[2].abs() < 1e-12 || (q.p[2] - 2.0).abs() < 1e-12),
                "unexpected interior seam point on periodic tube: {:?}",
                c.points.iter().map(|q| q.p[2]).collect::<Vec<_>>()
            );
        }
    }

    /// Doot Round 7e #3: square periodic tube with final U row weights `[2, 2]` and all
    /// other rows `[1, 1]` has projectively identical first and last U edges. Raw weight
    /// comparison MUST NOT veto periodic seam cancellation: must emit ONLY the 2 end rims.
    #[test]
    fn weighted_periodic_tube_cancels_seam() {
        let ring = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0], [1.0, 0.0]];
        let mut poles = Vec::with_capacity(10);
        for [x, y] in ring {
            poles.push([x, y, 0.0]);
            poles.push([x, y, 2.0]);
        }
        let weights = vec![1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 2.0];
        let patch = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 5,
            v_count: 2,
            poles,
            weights: Some(weights),
            u_knots: vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        // Exact projective seam cancellation runs inside `ExactRat` (`all_u_seam_exact`) even
        // though `Patch::closed()` stays untouched for general SSI (`!patch.closed()[0]`).
        assert!(!patch.closed()[1]);
        let inter = intersect_bodies(
            core::slice::from_ref(&patch),
            core::slice::from_ref(&patch),
            &Options::default(),
        )
        .expect("identical projectively-weighted periodic tubes must resolve");
        assert_eq!(
            inter.curves.len(),
            2,
            "weighted periodic tube coincidence must cancel the u-seam and emit only 2 end rims, got {}",
            inter.curves.len()
        );
        for c in &inter.curves {
            // `!patch.closed()[0]` (unequal raw seam weights `[1, 1]` vs `[2, 2]`):
            // `stitch_exact_segments` splits at the unflagged seam so BOTH exact one-sided
            // UV endpoints (`u = 0` and `u = 1`) are preserved without a UV wrap jump.
            assert!(
                !c.closed,
                "unflagged-seam rim must stay open to preserve both one-sided UVs"
            );
            assert_eq!(c.kind, patches::CurveKind::RegionBoundary);
            let p0 = c.points.first().unwrap();
            let p1 = c.points.last().unwrap();
            assert!(
                (p0.p[0] - p1.p[0]).abs() + (p0.p[1] - p1.p[1]).abs() + (p0.p[2] - p1.p[2]).abs()
                    < 1e-12
            );
            assert!(
                (p0.a.u == 0.0 && p1.a.u == 1.0) || (p0.a.u == 1.0 && p1.a.u == 0.0),
                "expected exact one-sided seam UVs (0, 1), got ({}, {})",
                p0.a.u,
                p1.a.u
            );
            assert!(
                c.points
                    .iter()
                    .all(|q| q.p[2].abs() < 1e-12 || (q.p[2] - 2.0).abs() < 1e-12),
                "unexpected interior seam point on weighted periodic tube: {:?}",
                c.points.iter().map(|q| q.p[2]).collect::<Vec<_>>()
            );
        }
    }

    /// Doot Round 7f #3: single-span clamped degree-`(3, 2)` periodic tube whose opposite seam
    /// edges coincide projectively with non-proportional positive weights (`W = 1` vs `W = 1 + 2v`,
    /// `Z = v` vs `Z = v(1 + 2v)`) MUST cancel its seam in BOTH `u`-periodic and `v`-periodic
    /// orientations of a 1×1 grid (emitting only the 2 end rims), while `Patch::closed()` MUST
    /// return `false` on underflowing unequal weight rows `[2^-600, 2^-600]` vs `[2^-600, 2^-599]`.
    #[test]
    fn single_span_nonproportional_periodic_tube_and_subnormal_closed() {
        let xy_rows = [[0.0_f64, 0.0], [1.0, 0.0], [0.0, 1.0], [0.0, 0.0]];
        let z_rows = [
            [0.0_f64, 0.5, 1.0],
            [0.0, 0.5, 1.0],
            [0.0, 0.5, 1.0],
            [0.0, 0.25, 1.0],
        ];
        let w_rows = [
            [1.0_f64, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
            [1.0, 2.0, 3.0],
        ];
        // Orientation 1: 1-span u-periodic (`mu == 1, nv == 1`).
        let mut poles_u = Vec::with_capacity(12);
        let mut weights_u = Vec::with_capacity(12);
        for iu in 0..4usize {
            for iv in 0..3usize {
                poles_u.push([xy_rows[iu][0], xy_rows[iu][1], z_rows[iu][iv]]);
                weights_u.push(w_rows[iu][iv]);
            }
        }
        let tube_u = Patch {
            u_degree: 3,
            v_degree: 2,
            u_count: 4,
            v_count: 3,
            poles: poles_u,
            weights: Some(weights_u),
            u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        assert!(!tube_u.closed()[0] && !tube_u.closed()[1]);
        let inter_u = intersect_bodies(
            core::slice::from_ref(&tube_u),
            core::slice::from_ref(&tube_u),
            &Options::default(),
        )
        .expect("1-span u-periodic tube must resolve cleanly");
        assert_eq!(
            inter_u.curves.len(),
            2,
            "1-span u-periodic tube must cancel its exact projective seam and emit only 2 rims, got {}",
            inter_u.curves.len()
        );
        for c in &inter_u.curves {
            assert!(
                !c.closed,
                "u-periodic rim with !Patch::closed()[0] must stay open to preserve both one-sided UVs"
            );
            assert_eq!(c.kind, patches::CurveKind::RegionBoundary);
            let p0 = c.points.first().unwrap();
            let p1 = c.points.last().unwrap();
            assert!(
                (p0.p[0] - p1.p[0]).abs() + (p0.p[1] - p1.p[1]).abs() + (p0.p[2] - p1.p[2]).abs()
                    < 1e-12
            );
            assert!(
                (p0.a.u == 0.0 && p1.a.u == 1.0) || (p0.a.u == 1.0 && p1.a.u == 0.0),
                "expected exact one-sided u seam endpoints, got ({}, {})",
                p0.a.u,
                p1.a.u
            );
            assert!(
                c.points
                    .iter()
                    .all(|q| q.p[2].abs() < 1e-12 || (q.p[2] - 1.0).abs() < 1e-12),
                "unexpected artificial seam point on 1-span u-periodic tube"
            );
        }

        // End-to-end `global_surface_intersect` on `tube_u` (u-periodic): verify same-parameter
        // 3D/UV agreement AND zero UV span straddling the wrapped `0 <-> 1` seam!
        let k = Kernel::default();
        let surf_u = Surface::from(
            solidcore::nurbs::b_spline_surface::BSplineSurface::from_nurb(
                patch_to_nurb(&tube_u),
                false,
            ),
        );
        let dom_u = surf_u.natural_uv_domain_if_built();
        let gsi_u =
            global_surface_intersect(&k, &surf_u, &dom_u, &surf_u, &dom_u, Some(1e-5), None)
                .expect("global_surface_intersect on 1-span u-periodic tube must succeed")
                .curves;
        assert_eq!(
            gsi_u.curves_3d.len(),
            2,
            "expected 2 rims from global_surface_intersect on tube_u"
        );
        assert!(gsi_u
            .curve_types
            .iter()
            .all(|&t| t == TsectCurveType::RegionBoundary));
        check(
            &k,
            &gsi_u,
            [&surf_u, &surf_u],
            |p| p.z.abs().min((p.z - 1.0).abs()),
            1e-4,
        );
        for (i, c3) in gsi_u.curves_3d.iter().enumerate() {
            let pts3 = samples(&k, c3, 64);
            assert!((*pts3.first().unwrap() - *pts3.last().unwrap()).length() < 1e-4);
            for uvs in [&gsi_u.surface1_uv_curves, &gsi_u.surface2_uv_curves] {
                let uv_pts = samples(&k, uvs[i].as_ref().unwrap(), 64);
                let u0 = uv_pts.first().unwrap().x;
                let u1 = uv_pts.last().unwrap().x;
                assert!(
                    (u0.abs() < 1e-6 && (u1 - 1.0).abs() < 1e-6)
                        || ((u0 - 1.0).abs() < 1e-6 && u1.abs() < 1e-6),
                    "tube_u UV curve must span exact [0, 1] without wrapping across seam: u0={u0}, u1={u1}"
                );
                let dir = if u1 > u0 { 1.0 } else { -1.0 };
                for w in uv_pts.windows(2) {
                    let step = dir * (w[1].x - w[0].x);
                    assert!(
                        (-1e-6..=0.1).contains(&step),
                        "tube_u UV curve must be monotone without wrap jump, got step={step}"
                    );
                }
            }
        }

        // Orientation 2: transposed 1-span v-periodic (`mu == 1, nv == 1`).
        let mut poles_v = Vec::with_capacity(12);
        let mut weights_v = Vec::with_capacity(12);
        for iu in 0..3usize {
            for iv in 0..4usize {
                poles_v.push([xy_rows[iv][0], xy_rows[iv][1], z_rows[iv][iu]]);
                weights_v.push(w_rows[iv][iu]);
            }
        }
        let tube_v = Patch {
            u_degree: 2,
            v_degree: 3,
            u_count: 3,
            v_count: 4,
            poles: poles_v,
            weights: Some(weights_v),
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        let inter_v = intersect_bodies(
            core::slice::from_ref(&tube_v),
            core::slice::from_ref(&tube_v),
            &Options::default(),
        )
        .expect("1-span v-periodic tube must resolve cleanly");
        assert_eq!(
            inter_v.curves.len(),
            2,
            "1-span v-periodic tube must cancel its exact projective seam and emit only 2 rims, got {}",
            inter_v.curves.len()
        );
        for c in &inter_v.curves {
            assert!(
                !c.closed,
                "v-periodic rim with !Patch::closed()[1] must stay open to preserve both one-sided UVs"
            );
            assert_eq!(c.kind, patches::CurveKind::RegionBoundary);
            let p0 = c.points.first().unwrap();
            let p1 = c.points.last().unwrap();
            assert!(
                (p0.p[0] - p1.p[0]).abs() + (p0.p[1] - p1.p[1]).abs() + (p0.p[2] - p1.p[2]).abs()
                    < 1e-12
            );
            assert!(
                (p0.a.v == 0.0 && p1.a.v == 1.0) || (p0.a.v == 1.0 && p1.a.v == 0.0),
                "expected exact one-sided v seam endpoints, got ({}, {})",
                p0.a.v,
                p1.a.v
            );
            assert!(
                c.points
                    .iter()
                    .all(|q| q.p[2].abs() < 1e-12 || (q.p[2] - 1.0).abs() < 1e-12),
                "unexpected artificial seam point on 1-span v-periodic tube"
            );
        }

        // End-to-end `global_surface_intersect` on `tube_v` (v-periodic orientation).
        let surf_v = Surface::from(
            solidcore::nurbs::b_spline_surface::BSplineSurface::from_nurb(
                patch_to_nurb(&tube_v),
                false,
            ),
        );
        let dom_v = surf_v.natural_uv_domain_if_built();
        let gsi_v =
            global_surface_intersect(&k, &surf_v, &dom_v, &surf_v, &dom_v, Some(1e-5), None)
                .expect("global_surface_intersect on 1-span v-periodic tube must succeed")
                .curves;
        assert_eq!(
            gsi_v.curves_3d.len(),
            2,
            "expected 2 rims from global_surface_intersect on tube_v"
        );
        assert!(gsi_v
            .curve_types
            .iter()
            .all(|&t| t == TsectCurveType::RegionBoundary));
        check(
            &k,
            &gsi_v,
            [&surf_v, &surf_v],
            |p| p.z.abs().min((p.z - 1.0).abs()),
            1e-4,
        );
        for (i, c3) in gsi_v.curves_3d.iter().enumerate() {
            let pts3 = samples(&k, c3, 64);
            assert!((*pts3.first().unwrap() - *pts3.last().unwrap()).length() < 1e-4);
            for uvs in [&gsi_v.surface1_uv_curves, &gsi_v.surface2_uv_curves] {
                let uv_pts = samples(&k, uvs[i].as_ref().unwrap(), 64);
                let v0 = uv_pts.first().unwrap().y;
                let v1 = uv_pts.last().unwrap().y;
                assert!(
                    (v0.abs() < 1e-6 && (v1 - 1.0).abs() < 1e-6)
                        || ((v0 - 1.0).abs() < 1e-6 && v1.abs() < 1e-6),
                    "tube_v UV curve must span exact [0, 1] without wrapping across seam: v0={v0}, v1={v1}"
                );
                let dir = if v1 > v0 { 1.0 } else { -1.0 };
                for w in uv_pts.windows(2) {
                    let step = dir * (w[1].y - w[0].y);
                    assert!(
                        (-1e-6..=0.1).contains(&step),
                        "tube_v UV curve must be monotone without wrap jump, got step={step}"
                    );
                }
            }
        }

        // Underflowing unequal weight rows `[2^-600, 2^-600]` vs `[2^-600, 2^-599]` must NEVER
        // spuriously evaluate as closed in `Patch::closed()`.
        let w_lo = solidcore::math::det::powi(2.0, -600);
        let w_hi = solidcore::math::det::powi(2.0, -599);
        let bad_w_patch = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            ],
            weights: Some(vec![w_lo, w_lo, w_lo, w_hi]),
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        assert!(
            !bad_w_patch.closed()[0],
            "unequal weight rows [2^-600, 2^-600] vs [2^-600, 2^-599] must NOT pass Patch::closed()"
        );
    }

    /// Doot Round 7e #2: 4-valent pinch vertex on degree-`(1, 1)`, `u ∈ [0, 4], v ∈ [0, 2]`,
    /// `A = (u, v, u v)`, `B = (u, v, u v + h)` with bilinear lift control net rows (low->high v)
    /// `00100 / 00000 / 00001`. Exact coincident cells are rows `1001` (v∈[0,1]) and `1110`
    /// (v∈[1,2]), meeting ONLY at `(3, 1)`. Sector-paired stitching MUST emit TWO separate simple
    /// closed `RegionBoundary` loops (neither visiting `(3, 1)` twice), NOT one figure-eight walk!
    #[test]
    fn four_valent_pinch_vertex_emits_two_separate_loops() {
        let lift_rows = [
            [0.0, 0.0, 1.0, 0.0, 0.0], // v = 0
            [0.0, 0.0, 0.0, 0.0, 0.0], // v = 1
            [0.0, 0.0, 0.0, 0.0, 1.0], // v = 2
        ];
        let mut poles_a = Vec::with_capacity(15);
        let mut poles_b = Vec::with_capacity(15);
        for iu in 0..5usize {
            let u = iu as f64;
            for (iv, row) in lift_rows.iter().enumerate() {
                let v = iv as f64;
                let h = row.get(iu).copied().unwrap_or(0.0);
                poles_a.push([u, v, u * v]);
                poles_b.push([u, v, u * v + h]);
            }
        }
        let patch_a = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 5,
            v_count: 3,
            poles: poles_a,
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0],
            v_knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
            analytic: None,
        };
        let patch_b = Patch {
            poles: poles_b,
            ..patch_a.clone()
        };
        let inter = intersect_bodies(&[patch_a], &[patch_b], &Options::default())
            .expect("pinch-vertex partial coincidence must resolve cleanly");
        assert_eq!(
            inter.curves.len(),
            2,
            "two diagonally meeting coincident regions at (3, 1) MUST emit 2 separate simple loops (not 1 figure-eight), got {}",
            inter.curves.len()
        );
        for c in &inter.curves {
            assert!(c.closed, "each region boundary must be a closed loop");
            assert_eq!(c.kind, patches::CurveKind::RegionBoundary);
            // Neither loop may visit the pinch vertex (3, 1) more than once!
            let visits_pinch = c
                .points
                .iter()
                .filter(|q| (q.a.u - 3.0).abs() < 1e-9 && (q.a.v - 1.0).abs() < 1e-9)
                .count();
            assert_eq!(
                visits_pinch, 1,
                "each simple loop must visit pinch vertex (3, 1) exactly once, got {visits_pinch}"
            );
        }
    }

    /// Doot Round 7k: identical clamped degree-`(1, 1)` unit-weight squares with poles
    /// `(X, i * 2^-22, j * 2^-22)` for `i, j ∈ {0, 1}` at `X = 0` (untranslated control) AND
    /// `X = 2^50` (translated on constant axis), `approx_tol_3d = Some(2^-32)`.
    /// Even though `link` floors at `8 * sqrt(EPS * 2^50) = 4.0 >> 3.37e-7` (diameter of the
    /// square), `curves::build` MUST NOT proximity-dedup `exact_certified` boundary nodes or
    /// silently drop the rim: BOTH untranslated and `2^50`-translated squares MUST emit all 4
    /// exact `RegionBoundary` edges through `global_surface_intersect`.
    #[test]
    fn translated_2_pow_50_small_square_preserves_rim_through_global_surface_intersect() {
        use solidcore::math::det;
        use solidcore::nurbs::b_spline_surface::BSplineSurface;

        let k = Kernel::default();
        let side = det::powi(2.0, -22);
        let tol = det::powi(2.0, -32);
        let x_shifts = [0.0_f64, det::powi(2.0, 50)];

        for x0 in x_shifts {
            let patch = Patch {
                u_degree: 1,
                v_degree: 1,
                u_count: 2,
                v_count: 2,
                poles: vec![
                    [x0, 0.0, 0.0],
                    [x0, 0.0, side],
                    [x0, side, 0.0],
                    [x0, side, side],
                ],
                weights: Some(vec![1.0; 4]),
                u_knots: vec![0.0, 0.0, 1.0, 1.0],
                v_knots: vec![0.0, 0.0, 1.0, 1.0],
                analytic: None,
            };
            let surf = Surface::from(BSplineSurface::from_nurb(patch_to_nurb(&patch), false));
            let dom = surf.natural_uv_domain_if_built();
            let gsi = global_surface_intersect(&k, &surf, &dom, &surf, &dom, Some(tol), None)
                .expect("global_surface_intersect must preserve exact rim on small square")
                .curves;
            assert_eq!(
                gsi.curves_3d.len(),
                4,
                "x0={x0:e}: expected all 4 square boundary edges, got {}",
                gsi.curves_3d.len()
            );
            assert!(
                gsi.curve_types
                    .iter()
                    .all(|&t| t == TsectCurveType::RegionBoundary),
                "x0={x0:e}: expected RegionBoundary curve types"
            );
            let x_tol = (4.0 * f64::EPSILON * x0.abs()).max(1e-12);
            for (i, c3) in gsi.curves_3d.iter().enumerate() {
                let pts3 = samples(&k, c3, 64);
                for &p in &pts3 {
                    let dx = (p.x - x0).abs();
                    let dy = p.y.abs().min((p.y - side).abs());
                    let dz = p.z.abs().min((p.z - side).abs());
                    assert!(
                        dx <= x_tol && dy.min(dz) <= 1e-12,
                        "x0={x0:e} curve {i}: 3D point {p:?} off rim (dx={dx:e}, dy_min={dy:e}, dz_min={dz:e})"
                    );
                }
                for (uvs, surface) in [
                    (&gsi.surface1_uv_curves, &surf),
                    (&gsi.surface2_uv_curves, &surf),
                ] {
                    let uv = uvs[i].as_ref().unwrap();
                    let uv_pts = samples(&k, uv, 64);
                    for (&p, &q) in pts3.iter().zip(&uv_pts) {
                        let on_s = surface.evaluate_point(&k, Point2::new(q.x, q.y)).unwrap();
                        assert!(
                            (p.x - on_s.x).abs() <= x_tol
                                && (p.y - on_s.y).abs() <= 1e-12
                                && (p.z - on_s.z).abs() <= 1e-12,
                            "x0={x0:e} curve {i}: UV surface point {on_s:?} disagrees with 3D {p:?}"
                        );
                    }
                }
            }
            if x0 == 0.0 {
                let on_rim = |p: Vec3| -> f64 {
                    let dx = p.x.abs();
                    let dy = p.y.abs().min((p.y - side).abs());
                    let dz = p.z.abs().min((p.z - side).abs());
                    dx.max(dy.min(dz))
                };
                check(&k, &gsi, [&surf, &surf], on_rim, 1e-10);
            }
            let corners = [
                Vec3::new(x0, 0.0, 0.0),
                Vec3::new(x0, side, 0.0),
                Vec3::new(x0, side, side),
                Vec3::new(x0, 0.0, side),
            ];
            let mut endpoints = Vec::new();
            for c3 in &gsi.curves_3d {
                let ivl = c3.natural_interval();
                endpoints.push(c3.evaluate_point(&k, ivl.min()).unwrap());
                endpoints.push(c3.evaluate_point(&k, ivl.max()).unwrap());
            }
            for corner in corners {
                assert!(
                    endpoints.iter().any(|&ep| (ep - corner).length() <= 1e-12),
                    "x0={x0:e}: missing square corner {corner:?} in endpoints {endpoints:?}"
                );
            }
        }
    }

    /// Exact domain-boundary clipping regressions (`quadric::clip` and `trace2d::Emit::emit`):
    /// narrow arcs, small partner faces on large bodies, narrow outside gaps, and boundary
    /// tangency must never be dropped or merged by uniform curve sampling.
    #[test]
    fn exact_domain_clipping_preserves_narrow_arcs_and_gaps() {
        use solidcore::math::det;

        let k = Kernel::default();

        // 1. A0-2 `009-near-tangent-overlap-1e-3`: cylinder r=10 rotated 35 deg off knot lines,
        //    dipping 1e-3 into the box's end-cap plane x=0 ([0,40]x[0,20]), chord ~0.283 mm.
        let mut pln_009 = Plane::new(
            Vec3::new(0.0, 40.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 40.0, 20.0),
        );
        pln_009.make_nurb().unwrap();
        let mut cyl_009 = Cone::new_cylinder_bounded(
            Vec3::new(-5.0, 20.0, 29.999),
            Vec3::new(0.0, 0.817_868_193_157_977_3, 0.575_405_612_260_173_7),
            Vec3::new(0.0, -0.575_405_612_260_173_7, 0.817_868_193_157_977_3),
            10.0,
            0.0,
            360.0,
            70.0,
            false,
            false,
            false,
        );
        cyl_009.make_nurb(&k).unwrap();
        let (p009, c009) = (Surface::from(pln_009), Surface::from(cyl_009));
        let x009 = run(&k, &p009, &c009);
        assert_eq!(
            x009.curves_3d.len(),
            1,
            "009 rotated 1e-3 dip must produce 1 Crossing arc, got {}",
            x009.curves_3d.len()
        );
        assert_eq!(x009.curve_types, vec![TsectCurveType::Crossing]);
        check(
            &k,
            &x009,
            [&p009, &c009],
            |q| {
                q.x.abs()
                    .max((det::hypot(q.y - 20.0, q.z - 29.999) - 10.0).abs())
            },
            1e-6,
        );

        // 2. A0-2 `19685`: 1005 mm cone intersecting a tiny 0.4 mm cylinder (r=0.05) strictly
        //    inside the cone's height domain (so max_step = 20 mm >> 0.4 mm).
        let mut cone_19685 = Cone::new_bounded(
            Vec3::new(0.0, 0.0, 1005.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            0.4375,
            2.95,
            0.0,
            360.0,
            1005.0,
            false,
            false,
            false,
        );
        cone_19685.make_nurb(&k).unwrap();
        let mut cyl_19685 = Cone::new_cylinder_bounded(
            Vec3::new(-0.4, -0.15, 999.6),
            Vec3::new(0.817_868_193_157_977_3, 0.575_405_612_260_173_7, 0.0),
            Vec3::new(-0.575_405_612_260_173_7, 0.817_868_193_157_977_3, 0.0),
            0.05,
            0.0,
            360.0,
            0.4,
            false,
            false,
            false,
        );
        cyl_19685.make_nurb(&k).unwrap();
        let (k19685, c19685) = (Surface::from(cone_19685), Surface::from(cyl_19685));
        let x19685 = run(&k, &k19685, &c19685);
        assert_eq!(
            x19685.curves_3d.len(),
            2,
            "19685 1005mm cone vs 0.4mm cylinder must produce 2 Crossing arcs, got {}",
            x19685.curves_3d.len()
        );
        assert!(x19685
            .curve_types
            .iter()
            .all(|&t| t == TsectCurveType::Crossing));

        // 3. A0-2 `5126` Menger sponge / `023` lip: 100 mm plane vs tiny 0.01 mm plane strictly
        //    in the interior (max_step ~ 2.8 mm >> 0.01 mm).
        let mut big_p = Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 100.0, 100.0),
        );
        big_p.make_nurb().unwrap();
        let mut tiny_p = Plane::new(
            Vec3::new(37.13, 41.29, -0.005),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(0.0, 0.0, 0.01, 0.01),
        );
        tiny_p.make_nurb().unwrap();
        let (bp, tp) = (Surface::from(big_p), Surface::from(tiny_p));
        let x_pp = run(&k, &bp, &tp);
        assert_eq!(
            x_pp.curves_3d.len(),
            1,
            "100mm plane vs 0.01mm plane must produce 1 Crossing line, got {}",
            x_pp.curves_3d.len()
        );
        assert_eq!(x_pp.curve_types, vec![TsectCurveType::Crossing]);
        check(
            &k,
            &x_pp,
            [&bp, &tp],
            |q| q.z.abs().max((q.y - 41.29).abs()),
            1e-7,
        );

        // 4. `quadric::clip` Plane/Sphere narrow arcs AND narrow outside gap (gen0072/tess0033):
        //    (a) R=10 sphere cut by narrow 0.01 mm planar strip off knot lines -> 2 open arcs.
        let s10 = sphere(&k, 10.0);
        let mut strip_p = Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(3.713, -12.0, 3.723, 12.0),
        );
        strip_p.make_nurb().unwrap();
        let strip_s = Surface::from(strip_p);
        let x_strip = run(&k, &strip_s, &s10);
        assert_eq!(
            x_strip.curves_3d.len(),
            2,
            "Plane/Sphere narrow 0.01mm strip must produce 2 arcs, got {}",
            x_strip.curves_3d.len()
        );

        //    (b) R=10 sphere cut by plane [-12, 12] x [-9.999, 12]: circle dips 1e-3 OUTSIDE
        //        y < -9.999 over a 0.283 mm gap -> must be ONE OPEN arc, NOT a closed loop!
        let mut gap_p = Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-12.0, -9.999, 12.0, 12.0),
        );
        gap_p.make_nurb().unwrap();
        let gap_s = Surface::from(gap_p);
        let x_gap = run(&k, &gap_s, &s10);
        assert!(
            !x_gap.curves_3d.is_empty(),
            "Plane/Sphere with 0.283mm outside gap must produce curve(s)"
        );
        let any_inside_gap = x_gap
            .curves_3d
            .iter()
            .any(|c| samples(&k, c, 400).into_iter().any(|q| q.y < -9.999 - 1e-5));
        assert!(
            !any_inside_gap,
            "Plane/Sphere must NOT bridge across the 0.283mm outside gap at y < -9.999"
        );
        // Must actually be open (at least one endpoint near y = -9.999, not closed across the gap).
        let ivl0 = x_gap.curves_3d[0].natural_interval();
        let end_a = x_gap.curves_3d[0].evaluate_point(&k, ivl0.min()).unwrap();
        let end_b = x_gap.curves_3d[0].evaluate_point(&k, ivl0.max()).unwrap();
        assert!(
            end_a.distance(end_b) > 0.2 || x_gap.curves_3d.len() >= 2,
            "Plane/Sphere curve must stay open across the 0.283mm gap: ends {end_a:?} .. {end_b:?}"
        );

        //    (c) Doot Round 6 tangency event (not a toggle): unit sphere vs plane kissing circle
        //        from outside (x in [1.0, 5.0]) -> 0 crossing arcs; kissing from inside
        //        (x in [-5.0, 1.0]) -> full circle retained (not broken or dropped).
        let s1 = sphere(&k, 1.0);
        let mut out_tan_p = Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(1.0, -5.0, 5.0, 5.0),
        );
        out_tan_p.make_nurb().unwrap();
        let x_out_tan = run(&k, &Surface::from(out_tan_p), &s1);
        assert!(
            x_out_tan
                .curve_types
                .iter()
                .all(|&t| t == TsectCurveType::Touching),
            "externally tangent plane boundary must produce no crossing arcs, got {:?}",
            x_out_tan.curve_types
        );

        let mut in_tan_p = Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-5.0, -5.0, 1.0, 5.0),
        );
        in_tan_p.make_nurb().unwrap();
        let in_tan_s = Surface::from(in_tan_p);
        let x_in_tan = run(&k, &in_tan_s, &s1);
        assert!(
            !x_in_tan.curves_3d.is_empty()
                && x_in_tan
                    .curve_types
                    .iter()
                    .all(|&t| t == TsectCurveType::Crossing),
            "internally tangent plane boundary must retain full Crossing circle, got {:?}",
            x_in_tan.curve_types
        );
    }

    /// Narrow faceted prisms (`3368`), non-planar cubic spline boundaries, and
    /// partial torus top-ridge boundaries (`v = pi/2`, where the constant-z plane
    /// is tangent to the torus and must fall back to exact 3D curve-surface hits).
    #[test]
    fn exact_domain_clipping_curved_edges_and_facets() {
        use crate::patches::geom3::{Frame, V3 as Exact3};
        use crate::patches::surface3::Surf;

        let k = Kernel::default();

        // 1. A0-2 `3368`-style narrow 0.15 mm facet on a 40 mm bore cylinder.
        let mut bore = Cone::new_cylinder_bounded(
            Vec3::new(0.0, 0.0, -20.0),
            Vec3::new(0.817_868_193_157_977_3, 0.575_405_612_260_173_7, 0.0),
            Vec3::new(-0.575_405_612_260_173_7, 0.817_868_193_157_977_3, 0.0),
            10.0,
            0.0,
            360.0,
            40.0,
            false,
            false,
            false,
        );
        bore.make_nurb(&k).unwrap();
        let mut facet = Plane::new(
            Vec3::new(0.0, -0.075, 3.713),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(9.0, 0.0, 11.0, 0.15),
        );
        facet.make_nurb().unwrap();
        let (sb, sf) = (Surface::from(bore), Surface::from(facet));
        let x_facet = run(&k, &sb, &sf);
        assert_eq!(
            x_facet.curves_3d.len(),
            1,
            "narrow 0.15mm facet on 40mm bore must produce 1 Crossing arc, got {}",
            x_facet.curves_3d.len()
        );
        assert_eq!(x_facet.curve_types, vec![TsectCurveType::Crossing]);

        // 2. Large plane (100 mm) vs narrow 0.05 mm twisted cubic B-spline patch
        //    whose boundary edges are non-planar 3D cubic curves (`curved_edges` path).
        let big_plane = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, 0.0, 0.0],
                [0.0, 100.0, 0.0],
                [100.0, 0.0, 0.0],
                [100.0, 100.0, 0.0],
            ],
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: Some(Surf::Plane {
                f: Frame {
                    o: Exact3::new(0.0, 0.0, 0.0),
                    z: Exact3::new(0.0, 0.0, 1.0),
                    x: Exact3::new(1.0, 0.0, 0.0),
                },
            }),
        };
        // Twisted cubic strip: x in [37.10, 37.15] (0.05 mm wide), z in [-1, 1],
        // y = 41.0 + 0.4 * u^3 + 0.3 * sin-like cubic wave in v (non-planar boundaries!).
        let mut poles = Vec::with_capacity(16);
        for i in 0..4usize {
            let u = i as f64 / 3.0;
            let x = 37.10 + 0.05 * u;
            for j in 0..4usize {
                let v = j as f64 / 3.0;
                let z = -1.0 + 2.0 * v;
                let y = 41.0 + 0.4 * u * u * u + [0.0, 0.35, -0.35, 0.0][j] + 0.1 * u * z;
                poles.push([x, y, z]);
            }
        }
        let twisted = Patch {
            u_degree: 3,
            v_degree: 3,
            u_count: 4,
            v_count: 4,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        let x_twisted = intersect_bodies(&[big_plane], &[twisted], &Options::default()).unwrap();
        assert_eq!(
            x_twisted.curves.len(),
            1,
            "100mm plane vs 0.05mm twisted cubic strip must produce 1 Crossing curve, got {}",
            x_twisted.curves.len()
        );
        assert!(x_twisted.curves[0].points.len() >= 2);
        for q in &x_twisted.curves[0].points {
            assert!(q.p[2].abs() < 1e-9, "point off z=0 plane: {:?}", q.p);
            assert!(
                q.p[0] >= 37.10 - 1e-6 && q.p[0] <= 37.15 + 1e-6,
                "point outside x strip: {:?}",
                q.p
            );
        }

        // 3. Partial torus ending right at the top ridge v = +pi/2 (where z = +r
        //    is tangent to the torus, so the ridge boundary must be clipped via
        //    exact 3D curve-surface hits) cut by a large vertical plane x = 0.
        let mut torus = solidcore::surface::torus::Torus::new(
            &k,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent2d::from_bounds(0.0, 0.0, 360.0, 90.0),
            10.0,
            2.0,
            solidcore::surface::torus::TorusOptions::default(),
        )
        .unwrap();
        torus.make_nurb(&k).unwrap();
        let mut v_plane = Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-100.0, -100.0, 100.0, 100.0),
        );
        v_plane.make_nurb().unwrap();
        let (st, svp) = (Surface::from(torus), Surface::from(v_plane));
        let x_torus = run(&k, &st, &svp);
        assert_eq!(
            x_torus.curves_3d.len(),
            2,
            "partial torus [0, 90 deg] vs vertical plane must produce 2 quarter-circle arcs, got {}",
            x_torus.curves_3d.len()
        );
        for c in &x_torus.curves_3d {
            for q in samples(&k, c, 64) {
                assert!(q.z >= -1e-6 && q.z <= 2.0 + 1e-6, "z out of [0, 2]: {q:?}");
                assert!(
                    q.y.abs() >= 10.0 - 1e-5,
                    "crossed top ridge into inner half: {q:?}"
                );
            }
        }
    }

    /// Round 7d regression: exact boundary clipping across (1) Viviani figure-8
    /// where `Sphere::make_nurb` has `1 ulp` (`5e-32`) pole noise that must not be
    /// promoted to an infinite coordinate plane, (2) `y23_fig1c` deg-6 vs deg-2
    /// shared curved boundary + `7.8e-16` triangular pole, and (3) `y23_t6_ex6`
    /// folded quadratic straight edges meeting curved and collinear boundaries.
    #[test]
    fn doot_r7d_viviani_fig1c_ex6_exact_clip_regression() {
        // 1. c4_viviani_figure8 via global_surface_intersect
        let k = Kernel::default();
        let mut sp = Sphere::new(
            &k,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
            2.0,
            SphereOptions::default(),
        )
        .unwrap();
        sp.make_nurb(&k).unwrap();
        let mut cy = Cone::new_cylinder_bounded(
            Vec3::new(1.0, 0.0, -3.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.0),
            1.0,
            0.0,
            360.0,
            6.0,
            false,
            false,
            false,
        );
        cy.make_nurb(&k).unwrap();
        let (s1, s2) = (Surface::from(sp), Surface::from(cy));
        let (d1, d2) = (
            s1.natural_uv_domain_if_built(),
            s2.natural_uv_domain_if_built(),
        );
        let viviani = global_surface_intersect(&k, &s1, &d1, &s2, &d2, Some(1e-6), None).unwrap();
        assert_eq!(viviani.curves.curves_3d.len(), 4);

        // 2. y23_fig1c_boundary_triangle
        let p_fig1c_a = Patch {
            u_degree: 6,
            v_degree: 2,
            u_count: 7,
            v_count: 3,
            poles: vec![
                [-1.0, -0.84477, -0.26908],
                [-0.79872, 0.0, -0.26827],
                [-1.0, 0.84477, 0.1673],
                [-0.6666666666666667, -0.7880915648, -0.08996333333333334],
                [
                    -0.5458010458666667,
                    -0.05590828655000001,
                    -0.41193694048333335,
                ],
                [-0.6400245749333334, 0.6762749917, 0.1433031695666666],
                [-0.33333333333333337, -0.75408450368, 0.04659866666666664],
                [-0.29031550336, -0.13676868254657282, -0.44692996249333333],
                [-0.2894140498958891, 0.4805471385868544, 0.28961156655407694],
                [0.0, -0.74274881664, 0.140606],
                [
                    -0.020127999999999972,
                    -0.23908152132985921,
                    -0.34465767274000003,
                ],
                [0.024270744959999938, 0.2645857739802815, 0.4572596491361154],
                [0.33333333333333326, -0.7540845036800001, 0.1920586666666666],
                [0.2768968366933333, -0.3730159343865728, -0.1368196779333335],
                [
                    0.28941404989588887,
                    0.008052634906854289,
                    0.3785858219252623,
                ],
                [0.6666666666666667, -0.7880915648, 0.20095666666666678],
                [0.6128943792000001, -0.5624098513500001, 0.0845934152166663],
                [
                    0.5591220917333333,
                    -0.3367281379000002,
                    -0.03176983623333379,
                ],
                [1.0, -0.84477, 0.1673],
                [1.0000000000000002, -0.84477, 0.16729999999999956],
                [0.9999999999999998, -0.8447700000000002, 0.16729999999999923],
            ],
            weights: Some(vec![1.0; 21]),
            u_knots: vec![
                0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
            ],
            v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        let p_fig1c_b = Patch {
            u_degree: 2,
            v_degree: 2,
            u_count: 3,
            v_count: 3,
            poles: vec![
                [-1.0, -0.84477, -0.26908],
                [-0.79872, 0.0, -0.26827],
                [-1.0, 0.84477, 0.1673],
                [0.0, -0.6747346944, 0.26827],
                [2.7755575615628914e-17, 0.0, 0.05088999999999999],
                [0.0, 0.6747346943999999, 0.26827],
                [1.0, -0.84477, 0.1673],
                [0.7987200000000001, 0.0, -0.26827],
                [1.0, 0.84477, -0.26908],
            ],
            weights: Some(vec![1.0; 9]),
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        let r_fig1c = intersect_bodies(&[p_fig1c_a], &[p_fig1c_b], &Options::default()).unwrap();
        assert_eq!(r_fig1c.curves.len(), 3);

        // 3. y23_t6_ex6_four_boundary_curves
        let p_ex6_a = Patch {
            u_degree: 2,
            v_degree: 2,
            u_count: 3,
            v_count: 3,
            poles: vec![
                [-1.0, 0.0, 0.352239],
                [-0.967, -2.227752, 0.13274100000000003],
                [-1.0, 0.0, 0.352239],
                [0.0, 0.0, -0.383485],
                [0.04672450200000003, -3.1542606902880004, 3.5393490987880005],
                [0.021693045, -1.4644461934800002, -0.5277753027699994],
                [1.0, 0.0, 0.41473099999999996],
                [1.033, -2.2277519999999997, 0.195233],
                [0.9999999999999998, 0.0, 0.41473099999999974],
            ],
            weights: Some(vec![1.0; 9]),
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        let p_ex6_b = Patch {
            u_degree: 2,
            v_degree: 2,
            u_count: 3,
            v_count: 3,
            poles: vec![
                [-1.0, 0.0, 0.352239],
                [-0.99175, -0.556938, 0.29736450000000003],
                [-0.9835, -1.113876, 0.24249000000000004],
                [0.0, 0.0, -0.383485],
                [0.013294924499999979, -0.897508928628, -0.471915585997],
                [0.026589848999999957, -1.795017857256, -0.560346171994],
                [1.0, 0.0, 0.41473099999999996],
                [1.0082499999999999, -0.556938, 0.3598565],
                [1.0165, -1.113876, 0.3049820000000001],
            ],
            weights: Some(vec![1.0; 9]),
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            analytic: None,
        };
        let r_ex6 = intersect_bodies(&[p_ex6_a], &[p_ex6_b], &Options::default()).unwrap();
        assert_eq!(r_ex6.curves.len(), 4);
    }

    /// Doot Round 7k #3a end-to-end through `global_surface_intersect`:
    /// `A(u, v) = (u, v, 0)` on requested `u ∈ [2^-42, 1]` vs
    /// `B(s, t) = (2^-43, s, t - 1/2)` are strictly disjoint -> MUST return 0 curves
    /// (never restoring `u = 0` via a `1e-12` trim-skip tolerance).
    #[test]
    fn doot_r7k_global_surface_intersect_honors_narrow_domain_trim() {
        use solidcore::math::det;
        use solidcore::nurbs::b_spline_surface::BSplineSurface;
        use solidcore::nurbs::math::{CPoint, NOW};
        use solidcore::nurbs::srf_basic::Surface as NurbSurface;

        let k = Kernel::default();
        let delta = det::powi(2.0, -42);
        let net_a = NurbSurface::new(
            vec![
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(0.0, 1.0, 0.0, NOW),
                ],
                vec![
                    CPoint::new(1.0, 0.0, 0.0, NOW),
                    CPoint::new(1.0, 1.0, 0.0, NOW),
                ],
            ],
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let net_b = NurbSurface::new(
            vec![
                vec![
                    CPoint::new(0.5 * delta, 0.0, -0.5, NOW),
                    CPoint::new(0.5 * delta, 0.0, 0.5, NOW),
                ],
                vec![
                    CPoint::new(0.5 * delta, 1.0, -0.5, NOW),
                    CPoint::new(0.5 * delta, 1.0, 0.5, NOW),
                ],
            ],
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let surf_a = Surface::from(BSplineSurface::from_nurb(net_a, false));
        let surf_b = Surface::from(BSplineSurface::from_nurb(net_b, false));
        let dom_a = Extent2d::from_bounds(delta, 0.0, 1.0, 1.0);
        let dom_b = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let res = global_surface_intersect(&k, &surf_a, &dom_a, &surf_b, &dom_b, None, None)
            .expect("disjoint trimmed planes must succeed cleanly");
        assert!(
            res.curves.curves_3d.is_empty(),
            "disjoint trimmed plane u ∈ [2^-42, 1] vs x = 2^-43 must return 0 curves, got {}",
            res.curves.curves_3d.len()
        );
    }
}
