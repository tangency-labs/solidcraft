//! Not upstream (solidcraft#40804): the exact offset of a torus held as a NURBS net.
//!
//! A turned arc whose circle touches or crosses the axis (`r >= R`, a horn or spindle torus) is
//! kept as a net: a body's record labels ring tori only. Offset as any net is, it came out fitted,
//! a micrometre's thousandth off its circle, which is enough for the next move not to find the
//! circle again and to carry the face on straight past its walls. A torus's offset is the torus of
//! tube radius `r + d`: with `C(u)` the tube's centre on the meridian at `u`,
//! `S'(u, v) = C(u) + (r + d) / r (S(u, v) - C(u))`. `C(u)` is a circle on the net's own rows
//! round the axis, so the same weights and knots hold it, and the formula holds for the control
//! points as it stands: the offset is a net again, exact to rounding, on the parameters of the old.
//!
//! The result is a bare net, never a torus with `r >= R`. It is taken only where it is proved on
//! its torus ([`implicit::lies_on`]), and only where no control point of either net reaches the
//! axis, so that the face keeps to its side of the axis: it gets no pole and does not cross
//! itself. Otherwise the caller goes on as before.

use crate::blend::fillet_section::station::as_b_spline;
use crate::error::{Result, SolidError};
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::Side;
use crate::nurbs::math::{CPoint, NOW};
use crate::surface::implicit::{self, AnalyticSupport, Implicit, SupportKind};
use crate::surface::recognise::analytic_of;
use crate::surface::surface::{Surface, SurfaceKind};

/// A torus `R >= r (1 + RING_REL)` is labelled one in a body's record (`face_surface`'s ring
/// torus); any other is held as a net.
const RING_REL: f64 = 1e-9;

/// The numbers of an [`Implicit::Torus`].
#[derive(Debug, Clone, Copy)]
struct Tube {
    centre: Vec3,
    axis: Vec3,
    major: f64,
    minor: f64,
}

impl Tube {
    fn of(torus: &Implicit) -> Option<Self> {
        match *torus {
            Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            } => Some(Self {
                centre,
                axis: axis.unitize().ok()?,
                major,
                minor,
            }),
            _ => None,
        }
    }

    fn is_ring(&self) -> bool {
        self.major > self.minor * (1.0 + RING_REL)
    }

    /// The part of `p - centre` square to the axis.
    fn across(&self, p: Vec3) -> Vec3 {
        let d = p - self.centre;
        d - self.axis * d.dot(self.axis)
    }

    /// The direction from the axis to the tube's centre on the meridian through `p`, a point of
    /// the torus off the axis: towards `p`, or away from it where the tube has passed the axis.
    /// With `rho` the distance of `p` from the axis towards the tube's centre and `h` its height,
    /// `(rho - R)^2 + h^2 = r^2` gives `rho^2 + h^2 = r^2 - R^2 + 2 R rho`.
    fn towards_tube(&self, p: Vec3) -> Option<Vec3> {
        let out = self.across(p).unitize().ok()?;
        let near = (p - self.centre).length_squared();
        let level = self.minor * self.minor - self.major * self.major;
        Some(if near > level { out } else { -out })
    }
}

/// The torus `surface` is held as a bare NURBS net of, proved to the rounding of its points;
/// `None` for a labelled surface, for the net of a definition (a blend, a sweep, an offset
/// sheet) and for any other net.
///
/// # Errors
///
/// Only a cancellation.
pub(crate) fn torus_of_net(k: &Kernel, surface: &Surface) -> Result<Option<Implicit>> {
    if !matches!(surface.kind(), SurfaceKind::BSpline(_)) || !is_bare(surface) {
        return Ok(None);
    }
    Ok(recognised(k, surface)?.map(|(torus, _)| torus))
}

/// The torus `surface`'s NURBS form is proved to be to the rounding of its points, with its support
/// where the form gives one: the torus [`analytic_of`] finds, or the one the form's own arcs give.
/// The first fits distances from the axis, so it does not find a tube seen past the axis from its
/// centre (a barrel's wall, its arc's centre beyond the axis). `None` where the recognition fails.
///
/// # Errors
///
/// Only a cancellation.
pub(crate) fn recognised(
    k: &Kernel,
    surface: &Surface,
) -> Result<Option<(Implicit, Option<AnalyticSupport>)>> {
    match read_torus(k, surface) {
        Err(e) if !e.is_cancelled() => Ok(None),
        found => found,
    }
}

fn read_torus(
    k: &Kernel,
    surface: &Surface,
) -> Result<Option<(Implicit, Option<AnalyticSupport>)>> {
    if let Some(found) = analytic_of(k, surface, 0.0)? {
        let torus = found.exact && matches!(found.implicit, Implicit::Torus { .. });
        return Ok(torus.then_some((found.implicit, found.support)));
    }
    let Some(form) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    let support = AnalyticSupport::derive(k, SupportKind::Torus, &form)?;
    let torus = support.implicit();
    Ok(implicit::lies_on(&form, &torus)?.then_some((torus, Some(support))))
}

/// How far `p` is from the whole of `torus`, on whichever side of the axis from the tube's centre:
/// [`Implicit::distance`] measures the near side only, all there is of a ring. `None` for any
/// other surface.
pub(crate) fn distance(torus: &Implicit, p: Vec3) -> Option<f64> {
    let tube = Tube::of(torus)?;
    let rho = tube.across(p).length();
    let h = (p - tube.centre).dot(tube.axis);
    let off = |rho: f64| {
        let a = rho - tube.major;
        ((a * a + h * h).sqrt() - tube.minor).abs()
    };
    Some(off(rho).min(off(-rho)))
}

/// Whether `surface` is its own net and no definition's.
fn is_bare(surface: &Surface) -> bool {
    surface.procedural_definition().is_none()
        && surface.offset_definition().is_none()
        && !surface.net_is_fitted()
}

/// `surface` offset by `signed` along its natural normal, where it is a torus held as a net, or a
/// labelled torus or a revolution whose tube reaches the axis before the move or after it: the net
/// of the torus of the new tube radius, on the same parameters. `None` for any other surface, for a tube left with no
/// radius above `tolerance`, where a net reaches the axis, and where the result is not proved: the
/// surface is then offset as before.
///
/// # Errors
///
/// Only a cancellation.
pub(crate) fn offset_torus_net(
    k: &Kernel,
    surface: &Surface,
    signed: f64,
    tolerance: f64,
) -> Result<Option<Surface>> {
    match offset_net(k, surface, signed, tolerance) {
        Err(e) if !e.is_cancelled() => Ok(None),
        made => made,
    }
}

fn offset_net(
    k: &Kernel,
    surface: &Surface,
    signed: f64,
    tolerance: f64,
) -> Result<Option<Surface>> {
    if !is_bare(surface) {
        return Ok(None);
    }
    let (torus, turned) = match surface.kind() {
        SurfaceKind::Torus(_) => (
            AnalyticSupport::of(surface).map(|support| support.implicit()),
            true,
        ),
        SurfaceKind::SurfOfRevolution(_) => (recognised(k, surface)?.map(|(torus, _)| torus), true),
        _ => (torus_of_net(k, surface)?, false),
    };
    let Some(tube) = torus.as_ref().and_then(Tube::of) else {
        return Ok(None);
    };
    // which way the normal points from the tube's centre, read at the middle
    let middle = surface.natural_uv_domain_with_nurb(k)?.evaluate(0.5, 0.5);
    let p = surface.evaluate_point(k, middle)?;
    let Some(towards) = tube.towards_tube(p) else {
        return Ok(None);
    };
    let normal = surface.evaluate_normal(k, middle, Side::Right, Side::Right)?;
    let outward = normal.dot(p - tube.centre - towards * tube.major);
    let minor = if outward > 0.0 {
        tube.minor + signed
    } else {
        tube.minor - signed
    };
    // (a NaN fails the test)
    if !(minor > tolerance && minor.is_finite()) {
        return Ok(None);
    }
    let moved = Tube { minor, ..tube };
    // (a ring that stays one is offset exactly by its label, or its circle by the revolution)
    if turned && tube.is_ring() && moved.is_ring() {
        return Ok(None);
    }
    let Some(form) = as_b_spline(k, surface)? else {
        return Ok(None);
    };
    let Some(net) = scaled_about_the_tube(&form, &tube, minor / tube.minor, tolerance)? else {
        return Ok(None);
    };
    let on = Implicit::Torus {
        centre: tube.centre,
        axis: tube.axis,
        major: tube.major,
        minor,
    };
    if !implicit::lies_on(&net, &on)? {
        return Ok(None);
    }
    Ok(Some(Surface::from(net)))
}

/// `form`, a net on the torus `tube`, with every control point moved from its meridian's tube
/// centre by the factor `scale` (module docs). `None` where a row round the axis has no point off
/// it to read its directions from, or a control point of either net is within `tolerance` of the
/// axis or on its other side than the first.
fn scaled_about_the_tube(
    form: &BSplineSurface,
    tube: &Tube,
    scale: f64,
    tolerance: f64,
) -> Result<Option<BSplineSurface>> {
    let mut net = form.clone_exact();
    let nurb = net.get_or_create_gw_nurb()?;
    let (nu, nv) = (nurb.n(), nurb.m());
    let mut points: Vec<Vec<Vec3>> = Vec::with_capacity(nu + 1);
    for i in 0..=nu {
        let mut row = Vec::with_capacity(nv + 1);
        for j in 0..=nv {
            row.push(euclid(nurb.cpt_mut(i, j)?));
        }
        points.push(row);
    }
    let at = |i: usize, j: usize| points.get(i).and_then(|row| row.get(j)).copied();
    // Round the axis the heights stay: the direction whose rows spread least in height.
    let height = |p: Vec3| (p - tube.centre).dot(tube.axis);
    let spread = |line: &mut dyn Iterator<Item = Vec3>| {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for p in line {
            lo = lo.min(height(p));
            hi = hi.max(height(p));
        }
        hi - lo
    };
    let along_u = (0..=nv)
        .map(|j| spread(&mut (0..=nu).filter_map(|i| at(i, j))))
        .fold(0.0, f64::max);
    let along_v = (0..=nu)
        .map(|i| spread(&mut (0..=nv).filter_map(|j| at(i, j))))
        .fold(0.0, f64::max);
    let sweep_along_u = along_u <= along_v;
    let (sweep, profile) = if sweep_along_u { (nu, nv) } else { (nv, nu) };
    let point = |s: usize, t: usize| if sweep_along_u { at(s, t) } else { at(t, s) };
    // The first meridian: its ends are points of the torus, and name the side its tube is on.
    let (Some(first), Some(last)) = (point(0, 0), point(0, profile)) else {
        return Ok(None);
    };
    let far = if tube.across(first).length_squared() >= tube.across(last).length_squared() {
        first
    } else {
        last
    };
    let Some(x) = tube.towards_tube(far) else {
        return Ok(None);
    };
    // the first meridian's control points' distances from the axis towards the tube's centre
    let radii: Vec<f64> = (0..=profile)
        .filter_map(|t| point(0, t))
        .map(|p| tube.across(p).dot(x))
        .collect();
    let side = tube.across(far).dot(x).signum();
    let clear = |radius: f64| radius * side > tolerance;
    if !radii
        .iter()
        .all(|&rho| clear(rho) && clear(tube.major + scale * (rho - tube.major)))
    {
        return Ok(None);
    }
    let Some((widest, rho)) = radii
        .iter()
        .copied()
        .enumerate()
        .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
    else {
        return Ok(None);
    };
    for s in 0..=sweep {
        // C's control point on this row: the direction is 1 long on a meridian, 1 / cos of the
        // half angle at a corner between two, as the row's own points are
        let Some(on) = point(s, widest) else {
            return Ok(None);
        };
        let centre = tube.centre + tube.across(on) * (tube.major / rho);
        for t in 0..=profile {
            let Some(p) = point(s, t) else {
                return Ok(None);
            };
            let q = centre + (p - centre) * scale;
            let (i, j) = if sweep_along_u { (s, t) } else { (t, s) };
            let stored = nurb.cpt_mut(i, j)?;
            let w = weight(stored);
            (stored.x, stored.y, stored.z) = (q.x * w, q.y * w, q.z * w);
            if !(stored.x.is_finite() && stored.y.is_finite() && stored.z.is_finite()) {
                return Err(SolidError::invalid_input(
                    "offset::torus_net",
                    "a control point of a torus's offset is not finite",
                ));
            }
        }
    }
    Ok(Some(net))
}

fn weight(p: &CPoint) -> f64 {
    if p.w == NOW {
        1.0
    } else {
        p.w
    }
}

fn euclid(p: &CPoint) -> Vec3 {
    let w = weight(p);
    Vec3::new(p.x / w, p.y / w, p.z / w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::extent2d::Extent2d;
    use crate::surface::torus::{Torus, TorusOptions};

    /// A torus's net over a part of its sweep and tube (degrees), off the origin and its frame
    /// tilted, without the torus's label.
    fn net(k: &Kernel, major: f64, minor: f64, tube: [f64; 2], options: TorusOptions) -> Surface {
        let x = Vec3::new(0.6, 0.0, 0.8);
        let placement = Axis2Placement::new(Vec3::new(3.0, -7.0, 11.0), x, Vec3::Y);
        let domain = Extent2d::from_bounds(20.0, tube[0], 290.0, tube[1]);
        let torus =
            Torus::create_canonical(k, &placement, major, minor, options, Some(&domain)).unwrap();
        let labelled = Surface::from(torus);
        let form = as_b_spline(k, &labelled).unwrap().unwrap().into_owned();
        Surface::from(form)
    }

    /// `moved` is `from` moved by `d` along its normal at the same parameters, on a grid.
    fn is_offset(k: &Kernel, from: &Surface, moved: &Surface, d: f64) {
        let domain = from.natural_uv_domain_with_nurb(k).unwrap();
        for i in 0..=12 {
            for j in 0..=12 {
                let uv = domain.evaluate(f64::from(i) / 12.0, f64::from(j) / 12.0);
                let n = from
                    .evaluate_normal(k, uv, Side::Right, Side::Right)
                    .unwrap();
                let want = from.evaluate_point(k, uv).unwrap() + n * d;
                let off = (moved.evaluate_point(k, uv).unwrap() - want).length();
                assert!(off < 1e-11, "{i} {j}: {off:e}");
            }
        }
    }

    /// Tubes that touch the axis (25 on 25), cross it (40 on 25), and seen past it from their
    /// centre (a barrel's wall, the tube's far side), and a ring's, each way, with the four ways a
    /// net can run: the offset is exact, proved a torus of the new radius, and back again it is
    /// the first surface.
    #[test]
    fn the_offset_of_a_torus_held_as_a_net_is_exact_both_ways() {
        let k = Kernel::default();
        for (major, minor, tube) in [
            (25.0, 25.0, [55.0, 125.0]),
            (25.0, 25.0, [235.0, 305.0]),
            (25.0, 40.0, [70.0, 110.0]),
            (25.0, 40.0, [-20.0, 25.0]),
            (5.0, 40.0, [160.0, 200.0]),
            (26.0, 25.0, [60.0, 120.0]),
        ] {
            for (swap_uv, inside_out) in
                [(false, false), (true, false), (false, true), (true, true)]
            {
                let options = TorusOptions {
                    swap_uv,
                    inside_out,
                    ..TorusOptions::default()
                };
                let from = net(&k, major, minor, tube, options);
                assert!(
                    torus_of_net(&k, &from).unwrap().is_some(),
                    "{major} {minor}"
                );
                for d in [2.0, -2.0, 1e-3] {
                    let moved = offset_torus_net(&k, &from, d, 1e-5).unwrap();
                    let moved = moved.unwrap_or_else(|| panic!("{major} {minor} {tube:?} {d}"));
                    assert!(AnalyticSupport::of(&moved).is_none(), "a bare net");
                    is_offset(&k, &from, &moved, d);
                    let Some(Implicit::Torus { minor: r, .. }) = torus_of_net(&k, &moved).unwrap()
                    else {
                        panic!("{major} {minor} {tube:?} {d}: no torus");
                    };
                    assert!(((r - minor).abs() - d.abs()).abs() < 1e-10, "{r}");
                    let back = offset_torus_net(&k, &moved, -d, 1e-5).unwrap().unwrap();
                    is_offset(&k, &from, &back, 0.0);
                }
            }
        }
    }

    /// A labelled ring whose tube comes to reach its axis (25 on 26, moved out 2) turns into the
    /// exact net; one that stays a ring is left to its label.
    #[test]
    fn a_ring_that_reaches_its_axis_becomes_a_net() {
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 60.0, 360.0, 120.0);
        let placement = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let options = TorusOptions::default();
        let ring = Surface::from(
            Torus::create_canonical(&k, &placement, 26.0, 25.0, options, Some(&domain)).unwrap(),
        );
        // which way the normal points is the surface's own affair: one of the two grows the tube
        let made = |d| offset_torus_net(&k, &ring, d, 1e-5).unwrap();
        assert!(made(0.5).is_none() && made(-0.5).is_none());
        let grown = match (made(2.0), made(-2.0)) {
            (Some(moved), None) => (moved, 2.0),
            (None, Some(moved)) => (moved, -2.0),
            other => panic!("one way only: {other:?}"),
        };
        is_offset(&k, &ring, &grown.0, grown.1);
    }

    /// Refused, for the caller to go on as before: a tube left with no radius or turned over, a
    /// net that reaches the axis, and one brought to it by the move.
    #[test]
    fn a_tube_turned_over_and_a_net_over_the_axis_are_not_made() {
        let k = Kernel::default();
        let one = |major, minor, tube, d| {
            let from = net(&k, major, minor, tube, TorusOptions::default());
            [d, -d]
                .iter()
                .filter(|&&d| offset_torus_net(&k, &from, d, 1e-5).unwrap().is_some())
                .count()
        };
        // 25 less 25 and less 26: only the way out
        assert_eq!(one(25.0, 25.0, [70.0, 110.0], 25.0), 1);
        assert_eq!(one(25.0, 25.0, [70.0, 110.0], 26.0), 1);
        // the tube of 40 on 25 is over the axis from 128.7 degrees on
        assert_eq!(one(25.0, 40.0, [60.0, 140.0], 1.0), 0);
        // at 125 degrees it is 2.06 off the axis; moved out by 10 it has passed it
        assert_eq!(one(25.0, 40.0, [80.0, 125.0], 10.0), 1);
    }

    /// The distance to a tube past the axis from its centre is measured to that side.
    #[test]
    fn a_far_sheet_is_no_distance_off() {
        let torus = Implicit::Torus {
            centre: Vec3::ZERO,
            axis: Vec3::Z,
            major: 5.0,
            minor: 40.0,
        };
        assert!(distance(&torus, Vec3::new(35.0, 0.0, 0.0)).unwrap() < 1e-12);
        assert!(distance(&torus, Vec3::new(0.0, 45.0, 0.0)).unwrap() < 1e-12);
        assert!((distance(&torus, Vec3::new(37.0, 0.0, 0.0)).unwrap() - 2.0).abs() < 1e-12);
    }
}
