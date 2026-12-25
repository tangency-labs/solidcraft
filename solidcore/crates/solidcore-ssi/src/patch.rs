//! solidcore surfaces as `ssi` patches.
//!
//! A surface goes to `ssi` as its own NURB's net, so a patch's (u, v) are the surface's
//! (u, v): solidcore evaluates its analytic surfaces at their NURB's parameters too
//! (`Cone::evaluate_point` converts them to STEP parameters first). A plane, cylinder,
//! cone, sphere or torus also carries its analytic surface, whose implicit equation
//! `ssi` traces the other surface against; it is attached only when the net's points
//! lie on it. A face's domain inside the surface's is cut out by
//! outward interval-tracked homogeneous knot insertion, which keeps the parameters.

use crate::patches::geom3::{Frame, V3};
use crate::patches::patch::{insert_knot, span_of};
use crate::patches::piece::{HIvl, H};
use crate::patches::surface3::Surf;
use crate::patches::Patch;
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::vector3d::Vec3;
use solidcore::kernel::Kernel;
use solidcore::nurbs::knots::MAX_DEGREE;
use solidcore::nurbs::math::NOW;
use solidcore::nurbs::srf_basic::Surface as NurbSurface;
use solidcore::surface::surface::{Surface, SurfaceKind};

use crate::Error;

/// How far, as a fraction of the net's size, the net's points may lie from the
/// analytic surface it is given with.
const ON_ANALYTIC: f64 = 1e-9;

/// Samples per direction when checking the analytic surface against the net.
const CHECK_SAMPLES: u32 = 7;

/// A domain edge this close to the natural one (as a fraction of the domain's width)
/// is the natural one: the net is not cut there.
const SAME_EDGE: f64 = 1e-12;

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
/// floating-point restriction or `c / w` Cartesian projection (used for exact `ExactRat`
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
    restricted: Option<RestrictedHomogeneous>,
}

/// Rounded homogeneous poles plus bounds for the exact restricted poles.
#[derive(Clone, Debug)]
struct RestrictedHomogeneous {
    poles: Vec<H>,
    intervals: Vec<HIvl>,
}

/// Extract solver pieces from the certified trim, when present.
pub(crate) fn solver_pieces(
    patch: &Patch,
    source: Option<&ExactPatchSource>,
    index: usize,
) -> Result<Vec<crate::patches::piece::Piece>, crate::patches::Error> {
    match source.and_then(|s| s.restricted.as_ref()) {
        Some(net) => patch.bezier_pieces_from_hom(index, &net.poles, &net.intervals),
        None => patch.bezier_pieces(index),
    }
}

/// Captures the untouched homogeneous control net of `net` plus its exact applied clip domain.
fn exact_source_of(net: &NurbSurface, clip_domain: Option<[f64; 4]>) -> Option<ExactPatchSource> {
    let rational = net.is_rational();
    let (u_degree, v_degree) = net.degrees();
    let u_count = net.n() + 1;
    let v_count = net.m() + 1;
    let mut hom_poles = Vec::with_capacity(u_count * v_count);
    for row in net.rows() {
        for c in row {
            let w = if rational && c.w != NOW { c.w } else { 1.0 };
            if !(w.is_finite()
                && (clip_domain.is_some() || w > 0.0)
                && c.x.is_finite()
                && c.y.is_finite()
                && c.z.is_finite())
            {
                return None;
            }
            hom_poles.push([c.x, c.y, c.z, w]);
        }
    }
    Some(ExactPatchSource {
        u_degree,
        v_degree,
        u_count,
        v_count,
        u_knots: net.u_knots().to_vec(),
        v_knots: net.v_knots().to_vec(),
        hom_poles,
        clip_domain,
        restricted: None,
    })
}

/// The applied clip rectangle after preserving the established near-edge tolerance.
fn applied_clip(raw: &NurbSurface, domain: &Extent2d) -> Result<Option<[f64; 4]>, Error> {
    let natural = raw.parameter_bounds();
    let (lo, hi) = (domain.min(), domain.max());
    let u = [lo.x.max(natural.ul), hi.x.min(natural.ur)];
    let v = [lo.y.max(natural.vb), hi.y.min(natural.vt)];
    if !(u[0] < u[1] && v[0] < v[1]) {
        return Err(Error::Unsupported("a domain outside its surface"));
    }
    let bounds = [natural.ul, natural.ur, natural.vb, natural.vt];
    let applied_axis = |[a, b]: [f64; 2], [n0, n1]: [f64; 2]| {
        let eps = SAME_EDGE * (n1 - n0);
        [
            if a > n0 + eps { a } else { n0 },
            if b < n1 - eps { b } else { n1 },
        ]
    };
    let [u0, u1] = applied_axis(u, [natural.ul, natural.ur]);
    let [v0, v1] = applied_axis(v, [natural.vb, natural.vt]);
    let applied = [u0, u1, v0, v1];
    Ok((applied != bounds).then_some(applied))
}

/// Exact interval-tracked Boehm restriction of a 1D homogeneous B-spline curve
/// onto the already normalized `[a, b]` (`knots[p] <= a < b <= knots[n + 1]`).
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
    // A kept outer edge can precede/follow the active interval of an
    // unclamped knot vector. Leave that end intact rather than clipping it.
    let a = if Some(&a) == knots.first() { nat0 } else { a };
    let b = if Some(&b) == knots.last() { nat1 } else { b };
    if !(nat0 <= a && a < b && b <= nat1) {
        return Err(Error::Unsupported("a domain outside its surface"));
    }

    if a > nat0 {
        let mut mult = knots.iter().filter(|&&k| k == a).count();
        while mult < p {
            (knots, points, ivls) = insert_knot(&knots, p, &points, &ivls, a).ok_or_else(bad)?;
            mult += 1;
        }
        if mult > p + 1 {
            return Err(bad());
        }
        let cur_n = points.len().checked_sub(1).ok_or_else(bad)?;
        let k_a = span_of(&knots, p, cur_n, a).ok_or_else(bad)?;
        let start_pt = k_a.checked_sub(p).ok_or_else(bad)?;
        points = points.get(start_pt..).ok_or_else(bad)?.to_vec();
        ivls = ivls.get(start_pt..).ok_or_else(bad)?.to_vec();
        // A multiplicity-p cut shares one pole. At a full break the
        // right side already starts with p+1 knots and owns its first pole.
        let tail = knots
            .get(start_pt + usize::from(mult == p)..)
            .ok_or_else(bad)?;
        let mut new_knots = Vec::new();
        if mult == p {
            new_knots.push(a);
        }
        new_knots.extend_from_slice(tail);
        knots = new_knots;
    }

    if b < nat1 {
        let mut mult = knots.iter().filter(|&&k| k == b).count();
        while mult < p {
            (knots, points, ivls) = insert_knot(&knots, p, &points, &ivls, b).ok_or_else(bad)?;
            mult += 1;
        }
        if mult > p + 1 {
            return Err(bad());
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

/// Restrict the authoritative homogeneous net before any Cartesian projection.
fn restrict_exact(
    source: &ExactPatchSource,
    [u0, u1, v0, v1]: [f64; 4],
    rational: bool,
) -> Result<(Patch, RestrictedHomogeneous), Error> {
    let ExactPatchSource {
        u_degree,
        v_degree,
        u_count,
        v_count,
        u_knots,
        v_knots,
        hom_poles,
        ..
    } = source;
    let (u_degree, v_degree, u_count, v_count) = (*u_degree, *v_degree, *u_count, *v_count);
    let bad = || Error::Unsupported("a net whose knots and pole counts do not agree");
    if u_count == 0 || v_count == 0 || u_count.checked_mul(v_count) != Some(hom_poles.len()) {
        return Err(bad());
    }
    let u_knots_in = u_knots.as_slice();
    let v_knots_in = v_knots.as_slice();
    let hom_in = hom_poles.as_slice();
    let ivl_in: Vec<_> = hom_in.iter().map(|h| h.map(|x| (x, x))).collect();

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
            v0,
            v1,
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
        let (uk, pts, ivls) = restrict_hom_curve(u_knots_in, u_degree, col_pts, col_ivls, u0, u1)?;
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

    let restricted_len = new_u_count.checked_mul(new_v_count).ok_or_else(bad)?;
    let mut hom_poles = Vec::with_capacity(restricted_len);
    let mut hom_ivls = Vec::with_capacity(restricted_len);
    let mut poles = Vec::with_capacity(restricted_len);
    let mut weights = Vec::with_capacity(restricted_len);
    for i in 0..new_u_count {
        for (col_pts, col_ivls) in u_cols_pts.iter().zip(&u_cols_ivls) {
            let mut h = *col_pts.get(i).ok_or_else(bad)?;
            let mut hiv = *col_ivls.get(i).ok_or_else(bad)?;
            if !rational {
                // A polynomial spline has exactly unit weights after insertion.
                h[3] = 1.0;
                hiv[3] = (1.0, 1.0);
            }
            let [x, y, z, w] = h;
            let [_, _, _, (w_lo, _)] = hiv;
            if !(w > 0.0
                && w_lo > 0.0
                && h.iter().all(|v| v.is_finite())
                && hiv
                    .iter()
                    .all(|&(a, b)| a.is_finite() && b.is_finite() && a <= b))
            {
                return Err(Error::Unsupported(
                    "a restricted net without finite enclosures and positive weights",
                ));
            }
            hom_poles.push(h);
            hom_ivls.push(hiv);
            let pole = if rational {
                [x / w, y / w, z / w]
            } else {
                [x, y, z]
            };
            if !pole.iter().all(|v| v.is_finite()) {
                return Err(bad());
            }
            poles.push(pole);
            weights.push(w);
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
    Ok((
        patch,
        RestrictedHomogeneous {
            poles: hom_poles,
            intervals: hom_ivls,
        },
    ))
}

/// The net as an `ssi` patch: Cartesian poles, weights when rational, full knots.
fn patch_of(net: &NurbSurface) -> Result<Patch, Error> {
    let rational = net.is_rational();
    let (u_degree, v_degree) = net.degrees();
    let mut poles = Vec::new();
    let mut weights = Vec::new();
    for row in net.rows() {
        for c in row {
            let w = if rational && c.w != NOW { c.w } else { 1.0 };
            if !(w > 0.0) {
                return Err(Error::Unsupported(
                    "a net with a weight that is not positive",
                ));
            }
            poles.push([c.x / w, c.y / w, c.z / w]);
            weights.push(w);
        }
    }
    Ok(Patch {
        u_degree,
        v_degree,
        u_count: net.n() + 1,
        v_count: net.m() + 1,
        poles,
        weights: rational.then_some(weights),
        u_knots: net.u_knots().to_vec(),
        v_knots: net.v_knots().to_vec(),
        analytic: None,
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

/// `surface` over `domain` as an `ssi` patch, plus its untouched exact rational B-spline source
/// prior to restriction and Cartesian `c / w` projection.
pub(crate) fn patch_with_exact(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
) -> Result<(Patch, Option<ExactPatchSource>), Error> {
    let raw_net = nurb(k, surface)?;
    let clip_domain = applied_clip(&raw_net, domain)?;
    if clip_domain.is_some() {
        // The original splitter checked both degrees, even for a one-axis cut.
        let (u_degree, v_degree) = raw_net.degrees();
        if u_degree.max(v_degree) > MAX_DEGREE {
            return Err(Error::Unsupported(
                "a trim above the kernel split degree limit",
            ));
        }
    }
    // Restriction is homogeneous: the untouched net needs finite poles, not
    // positive weights. Prove positivity after restriction, before projection.
    // The coincidence constructor separately checks the untouched weights.
    let mut exact = exact_source_of(&raw_net, clip_domain);
    let mut patch = if let Some(clip) = clip_domain {
        let source = exact.as_mut().ok_or(Error::Unsupported(
            "a restricted net without finite homogeneous poles",
        ))?;
        let (patch, restricted) = restrict_exact(source, clip, raw_net.is_rational())?;
        source.restricted = Some(restricted);
        patch
    } else {
        patch_of(&raw_net)?
    };
    patch.analytic = analytic(surface).filter(|surf| lies_on(&patch, surf));
    Ok((patch, exact))
}

/// `surface` over `domain` as an `ssi` patch whose (u, v) are the surface's own: its
/// NURB's net cut down to the domain, with the analytic surface when it has one.
///
/// # Errors
///
/// [`Error::Unsupported`] for a kind with no NURB to give (curve-bounded, STEP,
/// offset, in a volume) or a domain outside the surface; [`Error::Kernel`] when
/// making the NURB fails.
pub fn patch(k: &Kernel, surface: &Surface, domain: &Extent2d) -> Result<Patch, Error> {
    patch_with_exact(k, surface, domain).map(|(p, _)| p)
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
    /// On this affine patch, `H_x` at the lower U edge is exactly `1 + 6*a`.
    /// For a=the binary64 value 0.1 this lies strictly between two floats:
    /// the old rounded split followed by unit-weight extraction had zero error.
    #[test]
    fn restricted_solver_piece_encloses_nonrepresentable_corner() {
        use crate::patches::piece::{add_up, sub_dn};
        use solidcore::nurbs::b_spline_surface::BSplineSurface;
        use solidcore::nurbs::math::CPoint;

        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let a = 0.1;
        let scale = 36_028_797_018_963_968_i64;
        let exact_x_units = scale + 6 * 3_602_879_701_896_397_i64;
        for swap in [false, true] {
            let net = (0..2)
                .map(|row| {
                    (0..2)
                        .map(|col| {
                            let (u, v) = if swap { (col, row) } else { (row, col) };
                            CPoint {
                                x: 1.0 + 6.0 * f64::from(u),
                                y: f64::from(v),
                                z: 0.0,
                                w: NOW,
                            }
                        })
                        .collect()
                })
                .collect();
            let raw = NurbSurface::new(net, 1, 1, knots.clone(), knots.clone()).unwrap();
            let surface = Surface::from(BSplineSurface::from_nurb(raw, false));
            let [u0, u1, v0, v1] = if swap {
                [0.125, 0.875, a, 0.75]
            } else {
                [a, 0.75, 0.125, 0.875]
            };
            let (patch, source) = patch_with_exact(
                &Kernel::default(),
                &surface,
                &Extent2d::from_bounds(u0, v0, u1, v1),
            )
            .unwrap();
            assert_eq!(source.as_ref().unwrap().clip_domain, Some([u0, u1, v0, v1]));
            let pieces = solver_pieces(&patch, source.as_ref(), 0).unwrap();
            assert_eq!(pieces.len(), 1);
            let piece = &pieces[0];
            assert_eq!([piece.u0, piece.u1, piece.v0, piece.v1], [u0, u1, v0, v1]);
            let x = piece.c[0][0];
            let x_err = piece
                .c_err
                .as_ref()
                .map_or(piece.hom_err[0], |errs| errs[0][0]);
            let units = |v: f64| (v * scale as f64) as i64;
            assert!(units(sub_dn(x, x_err)) <= exact_x_units);
            assert!(exact_x_units <= units(add_up(x, x_err)));
            assert!(x_err > 0.0 && x_err < 1e-12);
        }
    }

    #[test]
    fn restriction_keeps_near_edge_and_rejects_outside_domain() {
        let k = Kernel::default();
        let (_, surface) = surfaces(&k).remove(0);
        let d = surface.natural_uv_domain_if_built();
        let (lo, hi) = (d.min(), d.max());
        let near = lo.x + (hi.x - lo.x) * det::powi(2.0, -42);
        let midpoint = f64::midpoint(lo.x, hi.x);
        let request = Extent2d::from_bounds(near, lo.y, midpoint, hi.y);
        let (patch, exact) = patch_with_exact(&k, &surface, &request).unwrap();
        let want = [lo.x, midpoint, lo.y, hi.y];
        assert_eq!(patch.domain().unwrap(), want);
        assert_eq!(exact.unwrap().clip_domain, Some(want));
        let outside = Extent2d::from_bounds(hi.x + 1.0, lo.y, hi.x + 2.0, hi.y);
        assert!(matches!(
            patch_with_exact(&k, &surface, &outside),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn restriction_at_a_full_knot_break_selects_the_owning_poles() {
        let knots = [0.0, 0.0, 0.5, 0.5, 1.0, 1.0];
        let points = [1.0, 2.0, 7.0, 8.0].map(|x| [x, 0.0, 0.0, 1.0]);
        let ivls = points.map(|h| h.map(|x| (x, x)));
        let left = restrict_hom_curve(&knots, 1, points.to_vec(), ivls.to_vec(), 0.0, 0.5).unwrap();
        let right =
            restrict_hom_curve(&knots, 1, points.to_vec(), ivls.to_vec(), 0.5, 1.0).unwrap();
        assert_eq!(
            left,
            (
                vec![0.0, 0.0, 0.5, 0.5],
                points[..2].to_vec(),
                ivls[..2].to_vec()
            )
        );
        assert_eq!(
            right,
            (
                vec![0.5, 0.5, 1.0, 1.0],
                points[2..].to_vec(),
                ivls[2..].to_vec()
            )
        );
    }

    #[test]
    fn restriction_preserves_trim_degree_limit_on_both_axes() {
        use solidcore::nurbs::b_spline_surface::BSplineSurface;
        use solidcore::nurbs::math::CPoint;

        let k = Kernel::default();
        let knots = |p: usize| {
            let mut knots = vec![0.0; p + 1];
            knots.resize(2 * (p + 1), 1.0);
            knots
        };
        for (u_degree, v_degree) in [(17, 1), (1, 17), (18, 1), (1, 18)] {
            let poles = (0..=u_degree)
                .map(|u| {
                    (0..=v_degree)
                        .map(|v| CPoint {
                            x: f64::from(u) / f64::from(u_degree),
                            y: f64::from(v) / f64::from(v_degree),
                            z: 0.0,
                            w: NOW,
                        })
                        .collect()
                })
                .collect();
            let raw = NurbSurface::new(
                poles,
                u_degree as usize,
                v_degree as usize,
                knots(u_degree as usize),
                knots(v_degree as usize),
            )
            .unwrap();
            let surface = Surface::from(BSplineSurface::from_nurb(raw, false));
            let full = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
            assert!(patch_with_exact(&k, &surface, &full).is_ok());
            for clip in [
                Extent2d::from_bounds(0.25, 0.0, 0.75, 1.0),
                Extent2d::from_bounds(0.0, 0.25, 1.0, 0.75),
            ] {
                let result = patch_with_exact(&k, &surface, &clip);
                if u_degree.max(v_degree) > 17 {
                    assert!(matches!(result, Err(Error::Unsupported(_))));
                } else {
                    assert!(result.is_ok());
                }
            }
        }
    }

    #[test]
    fn restriction_requires_positive_weights_after_clipping() {
        use solidcore::nurbs::b_spline_surface::BSplineSurface;
        use solidcore::nurbs::math::CPoint;

        // The raw quadratic weights are [1, -1/2, 1]. The right quarter
        // has exact restricted weights [7/16, 5/8, 1].
        let poles = [1.0, -0.5, 1.0]
            .into_iter()
            .enumerate()
            .map(|(u, w)| {
                [0.0, 1.0]
                    .into_iter()
                    .map(|v| CPoint {
                        x: (u as f64) * 0.5 * w,
                        y: v * w,
                        z: 0.0,
                        w,
                    })
                    .collect()
            })
            .collect();
        let raw = NurbSurface::new(
            poles,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(raw, false));
        let k = Kernel::default();
        let right = Extent2d::from_bounds(0.75, 0.0, 1.0, 1.0);
        let (patch, source) = patch_with_exact(&k, &surface, &right).unwrap();
        let source = source.unwrap();
        assert_eq!(source.hom_poles[2][3], -0.5);
        let restricted = source.restricted.as_ref().unwrap();
        for (intervals, want) in restricted
            .intervals
            .chunks_exact(2)
            .zip([0.4375, 0.625, 1.0])
        {
            for interval in intervals {
                let (lo, hi) = interval[3];
                assert!(lo > 0.0 && lo <= want && want <= hi);
            }
        }
        assert_eq!(solver_pieces(&patch, Some(&source), 0).unwrap().len(), 1);

        // This cut has a negative restricted control weight (-1/8).
        let left = Extent2d::from_bounds(0.0, 0.0, 0.75, 1.0);
        let full = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        for domain in [left, full] {
            assert!(matches!(
                patch_with_exact(&k, &surface, &domain),
                Err(Error::Unsupported(_))
            ));
        }
    }
}

pub(crate) mod equator_strip;
