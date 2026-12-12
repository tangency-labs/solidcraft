//! solidcore surfaces as `ssi` patches.
//!
//! A surface goes to `ssi` as its own NURB's net, so a patch's (u, v) are the surface's
//! (u, v): solidcore evaluates its analytic surfaces at their NURB's parameters too
//! (`Cone::evaluate_point` converts them to STEP parameters first). A plane, cylinder,
//! cone, sphere or torus also carries its analytic surface, whose implicit equation
//! `ssi` traces the other surface against; it is attached only when the net's points
//! lie on it. A face's domain inside the surface's is cut out of the homogeneous net by
//! exact interval-tracked Boehm knot insertion (honoring every requested bound without
//! tolerance skipping and preserving the authoritative homogeneous control net for
//! [`crate::global_surface_intersect`]).

use crate::patches::geom3::{Frame, V3};
use crate::patches::patch::{insert_knot, span_of};
use crate::patches::piece::{HIvl, Piece, H};
use crate::patches::surface3::Surf;
use crate::patches::Patch;
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::vector3d::Vec3;
use solidcore::kernel::Kernel;
use solidcore::nurbs::math::NOW;
use solidcore::nurbs::srf_basic::Surface as NurbSurface;
use solidcore::surface::surface::{Surface, SurfaceKind};

use crate::Error;

/// How far, as a fraction of the net's size, the net's points may lie from the
/// analytic surface it is given with.
const ON_ANALYTIC: f64 = 1e-9;

/// Samples per direction when checking the analytic surface against the net.
const CHECK_SAMPLES: u32 = 7;

/// The NURB of a surface, made on a copy when the surface has none yet.
fn nurb(k: &Kernel, surface: &Surface) -> Result<NurbSurface, Error> {
    let made = match surface.kind() {
        SurfaceKind::BSpline(s) => s.gw_nurb().cloned(),
        // a blend by its definition: its net, within its certified bound of it
        SurfaceKind::ProceduralBlend(p) => p.net().gw_nurb().cloned(),
        // a ball patch: its net, exactly on its sphere
        SurfaceKind::BallPatch(p) => p.net().gw_nurb().cloned(),
        SurfaceKind::Plane(p) => p.base_with_nurb()?.gw_nurb().cloned(),
        SurfaceKind::Cone(c) => {
            if let Some(n) = c.rev().base().gw_nurb() {
                Some(n.clone())
            } else {
                let mut c = c.as_ref().clone();
                c.make_nurb(k)?;
                c.rev().base().gw_nurb().cloned()
            }
        }
        SurfaceKind::Sphere(s) => {
            if let Some(n) = s.base().base().gw_nurb() {
                Some(n.clone())
            } else {
                let mut s = s.copy();
                s.make_nurb(k)?;
                s.base().base().gw_nurb().cloned()
            }
        }
        SurfaceKind::Torus(t) => {
            if let Some(n) = t.base().base().gw_nurb() {
                Some(n.clone())
            } else {
                let mut t = t.copy();
                t.make_nurb(k)?;
                t.base().base().gw_nurb().cloned()
            }
        }
        SurfaceKind::SurfOfRevolution(s) => {
            if let Some(n) = s.base().gw_nurb() {
                Some(n.clone())
            } else {
                let mut s = s.copy();
                s.make_nurb(k)?;
                s.base().gw_nurb().cloned()
            }
        }
        SurfaceKind::SurfOfExtrusion(s) => s.base().gw_nurb().cloned(),
        SurfaceKind::CurveBounded(_) => return Err(Error::Unsupported("curve-bounded surface")),
        SurfaceKind::Step(_) => return Err(Error::Unsupported("STEP surface")),
        SurfaceKind::OffsetSurface(_) => return Err(Error::Unsupported("offset surface")),
        SurfaceKind::SrfInVolume(_) => return Err(Error::Unsupported("surface in a volume")),
    };
    made.ok_or(Error::Unsupported("a surface without its NURB"))
}

/// Untouched original rational B-spline control net and exact domain clip captured prior to
/// floating-point `split_srf` or `c / w` Cartesian projection (used for exact `ExactRat`
/// coincidence certification with zero floating-point round-trip).
#[derive(Clone, Debug)]
pub(crate) struct ExactPatchSource {
    pub u_degree: usize,
    pub v_degree: usize,
    pub u_count: usize,
    pub v_count: usize,
    pub u_knots: Vec<f64>,
    pub v_knots: Vec<f64>,
    pub hom_poles: Vec<[f64; 4]>,
    pub clip_domain: Option<[f64; 4]>,
}

/// A patch paired with its authoritative homogeneous control net and outward
/// interval enclosures (directly from `NurbSurface` + interval-tracked Boehm
/// domain restriction, with ZERO Cartesian `c / w` roundtrip).
pub(crate) struct ExactPatch {
    pub patch: Patch,
    pub source: ExactPatchSource,
    hom_poles: Vec<H>,
    hom_ivls: Vec<HIvl>,
}

impl ExactPatch {
    pub(crate) fn homogeneous(&self) -> (&[H], &[HIvl]) {
        (&self.hom_poles, &self.hom_ivls)
    }

    pub(crate) fn bezier_pieces(&self, index: usize) -> Result<Vec<Piece>, Error> {
        Ok(self
            .patch
            .bezier_pieces_from_hom(index, &self.hom_poles, &self.hom_ivls)?)
    }
}

/// Exact interval-tracked Boehm restriction of a 1D homogeneous B-spline curve
/// onto `[a, b]` (`knots[p] <= a < b <= knots[n + 1]`), honoring every requested
/// boundary strictly with ZERO tolerance skipping.
#[allow(clippy::type_complexity)]
fn restrict_hom_curve(
    knots_in: &[f64],
    p: usize,
    points_in: Vec<H>,
    ivls_in: Vec<HIvl>,
    a: f64,
    b: f64,
) -> Result<(Vec<f64>, Vec<H>, Vec<HIvl>), Error> {
    let bad = || Error::Unsupported("a net with invalid knots for exact restriction");
    if p == 0
        || points_in.len() <= p
        || ivls_in.len() != points_in.len()
        || knots_in.len() != points_in.len() + p + 1
        || !knots_in.iter().all(|k| k.is_finite())
        || !knots_in.windows(2).all(|w| match w {
            [x, y] => x <= y,
            _ => true,
        })
    {
        return Err(bad());
    }
    let mut knots = knots_in.to_vec();
    let mut points = points_in;
    let mut ivls = ivls_in;
    let n0 = points.len().checked_sub(1).ok_or_else(bad)?;
    let nat0 = *knots.get(p).ok_or_else(bad)?;
    let nat1 = *knots.get(n0 + 1).ok_or_else(bad)?;
    if !(nat0 <= a && a < b && b <= nat1) {
        return Err(Error::Unsupported("a domain outside its surface"));
    }

    if a > nat0 {
        let mut mult = knots.iter().filter(|&&k| k == a).count();
        while mult < p {
            (knots, points, ivls) = insert_knot(&knots, p, &points, &ivls, a).ok_or_else(bad)?;
            mult += 1;
        }
        let cur_n = points.len().checked_sub(1).ok_or_else(bad)?;
        let k_a = span_of(&knots, p, cur_n, a).ok_or_else(bad)?;
        let start_pt = k_a.checked_sub(p).ok_or_else(bad)?;
        points = points.get(start_pt..).ok_or_else(bad)?.to_vec();
        ivls = ivls.get(start_pt..).ok_or_else(bad)?.to_vec();
        let tail = knots.get(start_pt + 1..).ok_or_else(bad)?;
        let mut new_knots = Vec::with_capacity(tail.len() + 1);
        new_knots.push(a);
        new_knots.extend_from_slice(tail);
        knots = new_knots;
    }

    if b < nat1 {
        let mut mult = knots.iter().filter(|&&k| k == b).count();
        while mult < p {
            (knots, points, ivls) = insert_knot(&knots, p, &points, &ivls, b).ok_or_else(bad)?;
            mult += 1;
        }
        let j_first = knots.iter().position(|&k| k == b).ok_or_else(bad)?;
        if !(j_first > p && j_first + p <= knots.len()) {
            return Err(bad());
        }
        points = points.get(..j_first).ok_or_else(bad)?.to_vec();
        ivls = ivls.get(..j_first).ok_or_else(bad)?.to_vec();
        let head = knots.get(..j_first + p).ok_or_else(bad)?;
        let mut new_knots = Vec::with_capacity(head.len() + 1);
        new_knots.extend_from_slice(head);
        new_knots.push(b);
        knots = new_knots;
    }

    Ok((knots, points, ivls))
}

/// Converts `net` restricted strictly to `domain` (clamped to `net`'s active knot
/// domain) via exact interval-tracked Boehm knot insertion directly on the
/// authoritative homogeneous control net `[c.x, c.y, c.z, w]`.
fn exact_patch_of(net: &NurbSurface, domain: &Extent2d) -> Result<ExactPatch, Error> {
    let rational = net.is_rational();
    let (u_degree, v_degree) = net.degrees();
    let u_count = net.n() + 1;
    let v_count = net.m() + 1;
    let u_knots_in = net.u_knots();
    let v_knots_in = net.v_knots();
    let bad = || Error::Unsupported("a net whose knots and pole counts do not agree");
    if u_degree == 0
        || v_degree == 0
        || u_count <= u_degree
        || v_count <= v_degree
        || u_knots_in.len() != u_count + u_degree + 1
        || v_knots_in.len() != v_count + v_degree + 1
    {
        return Err(bad());
    }
    let nat_u0 = *u_knots_in.get(u_degree).ok_or_else(bad)?;
    let nat_u1 = *u_knots_in.get(u_count).ok_or_else(bad)?;
    let nat_v0 = *v_knots_in.get(v_degree).ok_or_else(bad)?;
    let nat_v1 = *v_knots_in.get(v_count).ok_or_else(bad)?;
    let (lo, hi) = (domain.min(), domain.max());
    let u = [lo.x.max(nat_u0), hi.x.min(nat_u1)];
    let v = [lo.y.max(nat_v0), hi.y.min(nat_v1)];
    if !(u[0] < u[1] && v[0] < v[1]) {
        return Err(Error::Unsupported("a domain outside its surface"));
    }

    let mut hom_in = Vec::with_capacity(u_count * v_count);
    let mut ivl_in = Vec::with_capacity(u_count * v_count);
    for row in net.rows() {
        for c in row {
            let w = if rational && c.w != NOW { c.w } else { 1.0 };
            if !(w > 0.0 && w.is_finite() && c.x.is_finite() && c.y.is_finite() && c.z.is_finite())
            {
                return Err(Error::Unsupported(
                    "a net with a weight that is not positive",
                ));
            }
            let h = [c.x, c.y, c.z, w];
            hom_in.push(h);
            ivl_in.push([(h[0], h[0]), (h[1], h[1]), (h[2], h[2]), (h[3], h[3])]);
        }
    }
    if hom_in.len() != u_count * v_count {
        return Err(bad());
    }

    // Restrict along v for every u row.
    let mut new_v_knots = Vec::new();
    let mut v_rows_pts = Vec::with_capacity(u_count);
    let mut v_rows_ivls = Vec::with_capacity(u_count);
    for (i, (row_pts, row_ivls)) in hom_in
        .chunks_exact(v_count)
        .zip(ivl_in.chunks_exact(v_count))
        .enumerate()
    {
        let (vk, pts, ivls) = restrict_hom_curve(
            v_knots_in,
            v_degree,
            row_pts.to_vec(),
            row_ivls.to_vec(),
            v[0],
            v[1],
        )?;
        if i == 0 {
            new_v_knots = vk;
        }
        v_rows_pts.push(pts);
        v_rows_ivls.push(ivls);
    }
    let new_v_count = v_rows_pts.first().map_or(0, Vec::len);
    if new_v_count <= v_degree {
        return Err(bad());
    }

    // Restrict along u for every v column.
    let mut new_u_knots = Vec::new();
    let mut u_cols_pts = Vec::with_capacity(new_v_count);
    let mut u_cols_ivls = Vec::with_capacity(new_v_count);
    for j in 0..new_v_count {
        let mut col_pts = Vec::with_capacity(u_count);
        let mut col_ivls = Vec::with_capacity(u_count);
        for (row_pts, row_ivls) in v_rows_pts.iter().zip(&v_rows_ivls) {
            col_pts.push(*row_pts.get(j).ok_or_else(bad)?);
            col_ivls.push(*row_ivls.get(j).ok_or_else(bad)?);
        }
        let (uk, pts, ivls) =
            restrict_hom_curve(u_knots_in, u_degree, col_pts, col_ivls, u[0], u[1])?;
        if j == 0 {
            new_u_knots = uk;
        }
        u_cols_pts.push(pts);
        u_cols_ivls.push(ivls);
    }
    let new_u_count = u_cols_pts.first().map_or(0, Vec::len);
    if new_u_count <= u_degree {
        return Err(bad());
    }

    let mut hom_poles = Vec::with_capacity(new_u_count * new_v_count);
    let mut hom_ivls = Vec::with_capacity(new_u_count * new_v_count);
    let mut poles = Vec::with_capacity(new_u_count * new_v_count);
    let mut weights = Vec::with_capacity(new_u_count * new_v_count);
    for i in 0..new_u_count {
        for (col_pts, col_ivls) in u_cols_pts.iter().zip(&u_cols_ivls) {
            let h = *col_pts.get(i).ok_or_else(bad)?;
            let hiv = *col_ivls.get(i).ok_or_else(bad)?;
            if !(h[3] > 0.0 && h[3].is_finite()) {
                return Err(Error::Unsupported(
                    "a net with a weight that is not positive",
                ));
            }
            hom_poles.push(h);
            hom_ivls.push(hiv);
            poles.push(if rational {
                [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
            } else {
                [h[0], h[1], h[2]]
            });
            weights.push(h[3]);
        }
    }

    let patch = Patch {
        u_degree,
        v_degree,
        u_count: new_u_count,
        v_count: new_v_count,
        poles,
        weights: rational.then_some(weights),
        u_knots: new_u_knots,
        v_knots: new_v_knots,
        analytic: None,
    };
    let natural = [nat_u0, nat_u1, nat_v0, nat_v1];
    let bounds = [u[0], u[1], v[0], v[1]];
    let source = ExactPatchSource {
        u_degree,
        v_degree,
        u_count,
        v_count,
        u_knots: u_knots_in.to_vec(),
        v_knots: v_knots_in.to_vec(),
        hom_poles: hom_in,
        clip_domain: (bounds != natural).then_some(bounds),
    };
    Ok(ExactPatch {
        patch,
        source,
        hom_poles,
        hom_ivls,
    })
}

fn v3(p: Vec3) -> V3 {
    V3::new(p.x, p.y, p.z)
}

/// The analytic surface of a plane, cylinder, cone, sphere or torus.
fn analytic(surface: &Surface) -> Option<Surf> {
    let frame = |o: Vec3, x: Vec3, z: Vec3| Frame {
        o: v3(o),
        z: v3(z),
        x: v3(x),
    };
    Some(match surface.kind() {
        SurfaceKind::Plane(p) => {
            let at = p.position();
            Surf::Plane {
                f: frame(at.origin(), at.x_axis(), at.z_axis()),
            }
        }
        SurfaceKind::Cone(c) => {
            let at = c.rev().position();
            let f = frame(at.origin(), at.x_axis(), at.z_axis());
            if c.is_cylinder() {
                Surf::Cylinder {
                    f,
                    r: c.base_radius(),
                }
            } else {
                Surf::Cone {
                    f,
                    r: c.base_radius(),
                    a: c.semi_angle_deg().to_radians(),
                }
            }
        }
        SurfaceKind::Sphere(s) => {
            let at = s.base().position();
            Surf::Sphere {
                f: frame(at.origin(), at.x_axis(), at.z_axis()),
                r: s.radius(),
            }
        }
        SurfaceKind::Torus(t) => {
            let at = t.base().position();
            Surf::Torus {
                f: frame(at.origin(), at.x_axis(), at.z_axis()),
                major: t.major_radius(),
                minor: t.minor_radius(),
            }
        }
        _ => return None,
    })
}

/// Whether the patch's points lie on `surf`, at a grid of parameters over its domain.
fn lies_on(patch: &Patch, surf: &Surf) -> bool {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for pole in &patch.poles {
        for ((l, h), &x) in lo.iter_mut().zip(&mut hi).zip(pole) {
            *l = l.min(x);
            *h = h.max(x);
        }
    }
    let size = hi
        .iter()
        .zip(&lo)
        .map(|(h, l)| (h - l) * (h - l))
        .sum::<f64>()
        .sqrt();
    let Some([u0, u1, v0, v1]) = patch.domain() else {
        return false;
    };
    let n = f64::from(CHECK_SAMPLES - 1);
    (0..CHECK_SAMPLES).all(|i| {
        (0..CHECK_SAMPLES).all(|j| {
            let (s, t) = (f64::from(i) / n, f64::from(j) / n);
            patch
                .evaluate(u0 + (u1 - u0) * s, v0 + (v1 - v0) * t)
                .is_some_and(|[x, y, z]| surf.dist(V3::new(x, y, z)) <= ON_ANALYTIC * size)
        })
    })
}

/// `surface` over `domain` as an [`ExactPatch`] carrying both the trimmed `Patch`
/// and its authoritative homogeneous control net + Boehm restriction intervals.
pub(crate) fn exact_patch(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
) -> Result<ExactPatch, Error> {
    let net = nurb(k, surface)?;
    let mut ep = exact_patch_of(&net, domain)?;
    ep.patch.analytic = analytic(surface).filter(|surf| lies_on(&ep.patch, surf));
    Ok(ep)
}

/// `surface` over `domain` as an `ssi` patch whose (u, v) are the surface's own: its
/// NURB's net cut strictly down to the requested domain by exact Boehm knot insertion
/// (never skipping narrow trims near natural boundaries), with the analytic surface
/// when it has one.
///
/// Note: [`Patch`] stores Cartesian poles `c / w` for compatibility with external
/// [`Patch`] literals; [`crate::global_surface_intersect`] and [`crate::intersect`]
/// carry the original homogeneous `NurbSurface` control net and restriction intervals
/// directly into `ssi` without Cartesian `c / w` rounding.
///
/// # Errors
///
/// [`Error::Unsupported`] for a kind with no NURB to give (curve-bounded, STEP,
/// offset, in a volume) or a domain outside the surface; [`Error::Kernel`] when
/// making the NURB fails.
pub fn patch(k: &Kernel, surface: &Surface, domain: &Extent2d) -> Result<Patch, Error> {
    exact_patch(k, surface, domain).map(|ep| ep.patch)
}

#[cfg(test)]
mod tests {
    use solidcore::geom::vector2d::{Point2, Vec2};
    use solidcore::surface::cone::Cone;
    use solidcore::surface::plane::Plane;
    use solidcore::surface::sphere::{Sphere, SphereOptions};
    use solidcore::surface::torus::{Torus, TorusOptions};

    use super::*;
    use solidcore::math::det;

    fn x() -> Vec3 {
        Vec3::new(1.0, 0.0, 0.0)
    }

    fn y() -> Vec3 {
        Vec3::new(0.0, 1.0, 0.0)
    }

    fn surfaces(k: &Kernel) -> Vec<(&'static str, Surface)> {
        let o = Vec3::new(0.3, -0.2, 0.1);
        let mut plane = Plane::new(
            o,
            x(),
            y(),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-2.0, -1.0, 2.0, 3.0),
        );
        plane.make_nurb().unwrap();
        let mut cyl =
            Cone::new_cylinder_bounded(o, x(), y(), 1.5, 0.0, 360.0, 2.0, false, false, false);
        cyl.make_nurb(k).unwrap();
        let mut sphere = Sphere::new(
            k,
            o,
            x(),
            y(),
            Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
            1.25,
            SphereOptions::default(),
        )
        .unwrap();
        sphere.make_nurb(k).unwrap();
        let mut torus = Torus::new(
            k,
            o,
            x(),
            y(),
            Extent2d::from_bounds(0.0, 0.0, 360.0, 360.0),
            2.0,
            0.5,
            TorusOptions::default(),
        )
        .unwrap();
        torus.make_nurb(k).unwrap();
        vec![
            ("plane", Surface::from(plane)),
            ("cylinder", Surface::from(cyl)),
            ("sphere", Surface::from(sphere)),
            ("torus", Surface::from(torus)),
        ]
    }

    /// The patch and the surface are one map from (u, v) to space, and the
    /// analytic surface is attached.
    #[test]
    fn patch_parameters_are_the_surfaces() {
        let k = Kernel::default();
        for (name, s) in surfaces(&k) {
            let d = s.natural_uv_domain_if_built();
            let p = patch(&k, &s, &d).unwrap();
            assert!(
                p.analytic.is_some(),
                "{name}: analytic surface not attached"
            );
            let (lo, hi) = (d.min(), d.max());
            for i in 0..=8 {
                for j in 0..=8 {
                    let u = lo.x + (hi.x - lo.x) * f64::from(i) / 8.0;
                    let v = lo.y + (hi.y - lo.y) * f64::from(j) / 8.0;
                    let a = p.evaluate(u, v).unwrap();
                    let b = s.evaluate_point(&k, Point2::new(u, v)).unwrap();
                    let e = (det::powi(a[0] - b.x, 2)
                        + det::powi(a[1] - b.y, 2)
                        + det::powi(a[2] - b.z, 2))
                    .sqrt();
                    assert!(e < 1e-12, "{name} at ({u}, {v}): {e:e} apart");
                }
            }
        }
    }

    /// A face domain inside the surface's cuts the net and keeps its parameters.
    #[test]
    fn a_face_domain_keeps_the_parameters() {
        let k = Kernel::default();
        for (name, s) in surfaces(&k) {
            let d = s.natural_uv_domain_if_built();
            let (lo, hi) = (d.min(), d.max());
            let (w, h) = (hi.x - lo.x, hi.y - lo.y);
            let inner = Extent2d::from_bounds(
                lo.x + 0.2 * w,
                lo.y + 0.3 * h,
                lo.x + 0.7 * w,
                lo.y + 0.9 * h,
            );
            let p = patch(&k, &s, &inner).unwrap();
            let got = p.domain().unwrap();
            let want = [
                lo.x + 0.2 * w,
                lo.x + 0.7 * w,
                lo.y + 0.3 * h,
                lo.y + 0.9 * h,
            ];
            for (g, e) in got.iter().zip(want) {
                assert!(
                    (g - e).abs() < 1e-12 * (w + h),
                    "{name}: domain {got:?}, want {want:?}"
                );
            }
            let (u, v) = (lo.x + 0.45 * w, lo.y + 0.6 * h);
            let a = p.evaluate(u, v).unwrap();
            let b = s.evaluate_point(&k, Point2::new(u, v)).unwrap();
            let e =
                (det::powi(a[0] - b.x, 2) + det::powi(a[1] - b.y, 2) + det::powi(a[2] - b.z, 2))
                    .sqrt();
            assert!(e < 1e-12, "{name}: {e:e} apart");
        }
    }

    /// Doot Round 7k #3a & #3b:
    /// 1) Requested domain trim `u ∈ [2^-42, 1]` MUST be honored strictly (never skipped
    ///    by a `1e-12` tolerance that restores `u = 0`).
    /// 2) Rational homogeneous poles `(3 + 2·2^-52, ..., 3)` and `(3 + 4·2^-52, ..., 3)`
    ///    whose Cartesian `c / w` divisions collide MUST remain distinct and exact inside
    ///    `exact_patch` / `ExactPatch::bezier_pieces`.
    #[test]
    fn doot_r7k_exact_trim_and_rational_homogeneous_preservation() {
        use solidcore::nurbs::b_spline_surface::BSplineSurface;
        use solidcore::nurbs::math::CPoint;

        let k = Kernel::default();

        // #3a: A(u, v) = (u, v, 0) trimmed strictly to u ∈ [2^-42, 1].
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
        let surf_a = Surface::from(BSplineSurface::from_nurb(net_a, false));
        let dom_a = Extent2d::from_bounds(delta, 0.0, 1.0, 1.0);
        let ep_a = exact_patch(&k, &surf_a, &dom_a).unwrap();
        assert_eq!(ep_a.patch.domain().unwrap()[0], delta);
        let pcs_a = ep_a.bezier_pieces(0).unwrap();
        assert_eq!(pcs_a.len(), 1);
        assert_eq!(pcs_a[0].c[0][0], delta);

        // #3b: Rational poles with w = 3 whose `c / w` collapses in binary64.
        let hx_a = 3.0 + 2.0 * f64::EPSILON;
        let hx_b = 3.0 + 4.0 * f64::EPSILON;
        assert_eq!(hx_a / 3.0, hx_b / 3.0, "precondition: c/w collapses");
        let make_rat_plane = |hx: f64| -> Surface {
            let net = NurbSurface::new(
                vec![
                    vec![
                        CPoint::new(hx, 0.0, 0.0, 3.0),
                        CPoint::new(hx, 3.0, 0.0, 3.0),
                    ],
                    vec![
                        CPoint::new(hx, 0.0, 3.0, 3.0),
                        CPoint::new(hx, 3.0, 3.0, 3.0),
                    ],
                ],
                1,
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap();
            Surface::from(BSplineSurface::from_nurb(net, false))
        };
        let unit_dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let ep1 = exact_patch(&k, &make_rat_plane(hx_a), &unit_dom).unwrap();
        let ep2 = exact_patch(&k, &make_rat_plane(hx_b), &unit_dom).unwrap();
        let p1 = ep1.bezier_pieces(0).unwrap();
        let p2 = ep2.bezier_pieces(1).unwrap();
        assert_eq!(p1[0].c[0][0], hx_a);
        assert_eq!(p2[0].c[0][0], hx_b);
        assert_ne!(p1[0].c[0][0], p2[0].c[0][0]);
        assert!(p1[0].is_exact_from_patch() && p2[0].is_exact_from_patch());
    }
}
