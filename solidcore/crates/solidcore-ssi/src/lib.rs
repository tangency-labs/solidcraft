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
/// (`ssi`'s default when `None`) and `ang_tol_rad` the most a curve turns between its
/// points (at most [`DENSIFY_TURN`]).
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
    let options = approx_tol_3d.map_or_else(Options::default, |t| {
        shapes::resolving(t, &[&a.patch, &b.patch])
    });
    let (body_a, body_b) = (
        std::slice::from_ref(&a.patch),
        std::slice::from_ref(&b.patch),
    );
    let homs_a = [Some((a.hom_poles.as_slice(), a.hom_ivls.as_slice()))];
    let homs_b = [Some((b.hom_poles.as_slice(), b.hom_ivls.as_slice()))];
    let mut found = intersect_bodies_exact(
        body_a, body_b, &pieces_a, &pieces_b, &homs_a, &homs_b, &options,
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
    use crate::patches::intersect_bodies;
    use solidcore::curve::curve::Curve;
    use solidcore::geom::vector2d::{Point2, Vec2};
    use solidcore::geom::vector3d::Vec3;
    use solidcore::surface::cone::Cone;
    use solidcore::surface::plane::Plane;
    use solidcore::surface::sphere::{Sphere, SphereOptions};
    use solidcore::surface::surface::p2::TsectCurveType;

    use super::*;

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
