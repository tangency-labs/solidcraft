//! Whether two analytic surfaces, given by their parameters, are one surface within a
//! tolerance inside a box: the test an application asks of two faces anywhere on two bodies
//! (does a cut leave a face on a surface the body had before?).
//!
//! Upstream: none. [`crate::query::faces_continue`] proves two faces across an edge continue
//! one surface bit for bit; this one takes the surfaces as numbers, as an application reads
//! them from a record's labels or from a round's torus.
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`same_surface`]     | (none)   |
//! | [`any_same_surface`] | (none)   |
//! | [`Analytic`]         | (none)   |
//!
//! **The comparison.** A cylinder is a cone of half-angle 0, and a torus with no hole (major
//! radius within `tol` of 0) is the sphere of its minor radius, as
//! [`crate::surface::surface::Surface::same_analytic_surface`] takes them; any other two kinds are never one surface.
//! Two cones, two spheres, or two tori are compared by the definitions
//! [`crate::surface::surface::Surface::same_analytic_surface`] compares them by, the same code
//! ([`coaxial_cones_agree`], [`balls_agree`], [`tori_agree`]): coaxial within `tol`, radii
//! within `tol` at both ends of the box along the axis (both nappes of a cone are one surface),
//! centres and radii within `tol`. The axes are read where the box is: each cone's placement is
//! first moved along its own axis to the point nearest the box's middle (its radius there with
//! it), and two axes are then one line within `tol` over the box's diagonal from there; a
//! torus's axis over the farthest corner of the box from its centre, where its ring moves most
//! when the axis tilts. Its further enclosure of two cones or
//! spheres that fail that comparison but stay within `tol` over the box (two axes a little
//! apart) is not run here: an application asks this of every pair of faces of two bodies, and
//! that search reads up to 256 boxes for every pair it cannot settle. Such a pair is two
//! surfaces here.
//!
//! Identical surfaces (every number the same) are one surface at any tolerance.
//!
//! Two planes are one surface when every point of either inside the box lies within `tol` of
//! the other. The points of plane `B` inside the box lie in the hull of the box's corners
//! dropped onto `B`, and the distance to plane `A` is affine on `B`, so it is largest at one of
//! those eight points: `|(c - p)·n - ((c - q)·m)(m·n)|` for a corner `c`, `p` and `n` the point
//! and unit normal of `A`, `q` and `m` those of `B`.
//!
//! **Rounding.** The plane test counts its rounding, `gamma(27) (|c - p| + |c - q|)`, and adds it
//! before the comparison, so a pair is one surface only when every corner surely lies within
//! `tol`. The count: each normal is divided by its largest coordinate before it is squared (so
//! no finite length overflows or underflows) and made unit, within `gamma(5)` of the exact unit
//! normal; `c - p` rounds once in each coordinate, so `(c - p)·n` is within `gamma(9) |c - p|`;
//! likewise `(c - q)·m` within `gamma(9) |c - q|`, `m·n` (at most 1 in size) within
//! `gamma(13)`, their product within `gamma(23) |c - q|`, and the difference adds one rounding
//! of each, `gamma(24)` in all; the lengths and the sum in the comparison add three more. The rounding grows with the
//! distance from each plane's given point to the box: a plane given by a point far from the
//! faces (the foot of the world origin) is known there only to that. The cone, sphere and torus comparisons are the boolean's, which compare
//! their computed values with `tol` as they come; their rounding is a few units in the last
//! place of the coordinates and the box's diagonal.
//!
//! **Many surfaces.** An application asks whether a surface is one with any face of a body
//! ([`any_same_surface`]): after a cut, of each new face against every face the body had. The
//! answer is the scan of them all by [`same_surface`]; the comparison is asked only of the pairs
//! a prefilter cannot rule out, and the prefilter rules a pair out only where [`same_surface`]
//! surely does not answer yes. Identical surfaces are always left to it. Of two others:
//! - two surfaces of two classes (`class`, the variant `kind` reads a surface as: a cylinder
//!   a cone, a torus with no hole a ball) are ruled out: no arm of the comparison takes them as
//!   one, and when the tolerance, the box or a number is refused the comparison answers no
//!   either;
//! - two planes are ruled out when the box's lowest or highest corner (the first and last the
//!   plane test reads) fails that test, either way round, computed by the same code from the
//!   same numbers as the comparison computes it there (`kind`'s point and unit normal,
//!   `at_corner`, `corner_within`): the comparison then fails it too, a pair being one surface
//!   only when every corner passes both ways. A number that is not finite fails it in both
//!   alike.
//!
//! So a pair is skipped only when its answer is no, the first surface that is one is the same,
//! and values that are not finite, a refused tolerance and an empty box give the same answer.
//! Every other pair, and every two cones, balls or tori, is left to the comparison.
//!
//! Deviations: not upstream. No recursion.

use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::math::det;
use crate::nurbs::math::gamma;
use crate::surface::surface::p8::{balls_agree, coaxial_cones_agree, tori_agree};
use crate::Vec3;

const OP: &str = "query::same_surface";

/// An analytic surface by its parameters. Directions need not be unit; they must be finite
/// and not zero.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum Analytic {
    /// The plane through `point` with normal `normal` (either way round).
    Plane {
        /// A point of the plane.
        point: Vec3,
        /// Its normal.
        normal: Vec3,
    },
    /// The cylinder of radius `radius` about the line through `origin` along `axis`.
    Cylinder {
        /// A point of the axis.
        origin: Vec3,
        /// The axis's direction (either way round).
        axis: Vec3,
        /// The radius.
        radius: f64,
    },
    /// The cone with apex `apex`, axis `axis` pointing into the cone, and half-angle
    /// `half_angle` (radians, below a right angle in size).
    Cone {
        /// The apex.
        apex: Vec3,
        /// The axis, pointing into the cone.
        axis: Vec3,
        /// The half-angle, in radians.
        half_angle: f64,
    },
    /// The sphere of radius `radius` about `centre`.
    Sphere {
        /// The centre.
        centre: Vec3,
        /// The radius.
        radius: f64,
    },
    /// The torus about the line through `centre` along `axis`: its ring (major) and tube
    /// (minor) radii.
    Torus {
        /// The centre of the ring.
        centre: Vec3,
        /// The axis (either way round).
        axis: Vec3,
        /// The ring's radius.
        major: f64,
        /// The tube's radius.
        minor: f64,
    },
}

/// What [`same_surface`] compares a surface as (module notes).
enum Kind {
    Plane {
        point: Vec3,
        normal: Vec3,
    },
    /// A cone's axis placement, its radius at the placement's origin and its slope.
    Cone(Axis2Placement, f64, f64),
    /// A sphere's centre and radius.
    Ball(Vec3, f64),
    /// A torus's placement and its major and minor radii.
    Torus(Axis2Placement, f64, f64),
}

/// Whether `a` and `b` are one surface within `tol` inside `region` (module notes): cones,
/// spheres and tori by the definitions [`crate::surface::surface::Surface::same_analytic_surface`] compares, planes when
/// every point of either inside the box surely lies within `tol` of the other.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `tol` that is negative or not finite, a box that is
/// empty, not finite or of no extent, a number of either surface that is not finite, a
/// direction of zero length, or a cone's half-angle of a right angle or more in size.
pub fn same_surface(a: &Analytic, b: &Analytic, tol: f64, region: &Extent3d) -> Result<bool> {
    if !(tol.is_finite() && tol >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "a tolerance that is negative or not finite",
        ));
    }
    let (lo, hi) = (region.min(), region.max());
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let reach = region.size().length();
    if !(finite(lo) && finite(hi) && lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z)
        || !(reach.is_finite() && reach > 0.0)
    {
        return Err(SolidError::invalid_input(
            OP,
            "a box that is empty, not finite or of no extent",
        ));
    }
    let (ka, kb) = (kind(a, tol)?, kind(b, tol)?);
    if a == b {
        return Ok(true);
    }
    // the point of an axis through `origin` along `z` nearest the box's middle, and how far
    // along `z` it lies from `origin`
    let middle = region.mid();
    let near_middle = |p: &Axis2Placement| {
        let along = (middle - p.origin()).dot(p.z_axis());
        (
            Axis2Placement::from_stored(p.origin() + p.z_axis() * along, p.x_axis(), p.y_axis()),
            along,
        )
    };
    // the farthest corner of the box from `centre`
    let farthest = |centre: Vec3| {
        region
            .corners()
            .iter()
            .map(|&c| (c - centre).length())
            .fold(0.0, f64::max)
    };
    Ok(match (ka, kb) {
        (
            Kind::Plane {
                point: p,
                normal: n,
            },
            Kind::Plane {
                point: q,
                normal: m,
            },
        ) => planes_agree((p, n), (q, m), tol, region),
        (Kind::Cone(pa, ra, sa), Kind::Cone(pb, rb, sb)) => {
            let ((pa, ta), (pb, tb)) = (near_middle(&pa), near_middle(&pb));
            let (ra, rb) = (ra + sa * ta, rb + sb * tb);
            coaxial_cones_agree((&pa, ra, sa), (&pb, rb, sb), tol, region) == Some(true)
        }
        (Kind::Ball(c, r), Kind::Ball(d, s)) => balls_agree((c, r), (d, s), tol),
        (Kind::Torus(pa, ra, ta), Kind::Torus(pb, rb, tb)) => {
            let reach = farthest(pa.origin()).max(farthest(pb.origin()));
            tori_agree((&pa, ra, ta), (&pb, rb, tb), tol, reach)
        }
        _ => false,
    })
}

/// Whether any of `olds` is one surface with `candidate` by [`same_surface`], asked as
/// `same_surface(old, candidate, ..)`, a pair it refuses counting as not one: the scan of every
/// face of a body for one on a surface. Only the pairs a prefilter cannot rule out are compared;
/// the answer is the scan's (module notes).
pub fn any_same_surface(
    olds: impl IntoIterator<Item = Analytic>,
    candidate: &Analytic,
    tol: f64,
    region: &Extent3d,
) -> bool {
    any_same_surface_by(olds, candidate, tol, region, |old, candidate| {
        matches!(same_surface(old, candidate, tol, region), Ok(true))
    })
}

/// [`any_same_surface`], `same` answering for [`same_surface`]: it is asked only of the pairs
/// the prefilter leaves (module notes).
fn any_same_surface_by(
    olds: impl IntoIterator<Item = Analytic>,
    candidate: &Analytic,
    tol: f64,
    region: &Extent3d,
    mut same: impl FnMut(&Analytic, &Analytic) -> bool,
) -> bool {
    // the box's lowest and highest corners, the first and last `planes_agree` reads
    let [first, .., last] = region.corners();
    // a plane's unit normal as `kind` gives it, with its numbers at those two corners
    let plane = |s: &Analytic| match kind(s, tol) {
        Ok(Kind::Plane { point, normal }) => {
            Some((normal, [first, last].map(|c| at_corner(c, (point, normal)))))
        }
        _ => None,
    };
    let class_of_candidate = class(candidate, tol);
    // read only for a plane, so no other surface is made into its kind twice
    let plane_of_candidate = if class_of_candidate == Class::Plane {
        plane(candidate)
    } else {
        None
    };
    olds.into_iter().any(|old| {
        let may_be_one = old == *candidate
            || (class(&old, tol) == class_of_candidate
                && match (
                    plane_of_candidate,
                    plane_of_candidate.and_then(|_| plane(&old)),
                ) {
                    // `planes_agree((p, n), (q, m))` at the two corners: `within(a, b)` reads
                    // `m·n`, `within(b, a)` reads `n·m`
                    (Some((m, b)), Some((n, a))) => {
                        let (k_ab, k_ba) = (m.dot(n), n.dot(m));
                        a.iter().zip(&b).all(|(&a, &b)| {
                            corner_within(a, b, k_ab, tol) && corner_within(b, a, k_ba, tol)
                        })
                    }
                    _ => true,
                });
        may_be_one && same(&old, candidate)
    })
}

/// What [`kind`] reads `s` as, from its variant alone (module notes): [`same_surface`] never
/// takes two surfaces of two classes as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Plane,
    Cone,
    Ball,
    Torus,
}

/// The class of `s` ([`Class`]): a cylinder is a cone, a torus whose major radius is within
/// `tol` of 0 a ball, as [`kind`] takes them.
fn class(s: &Analytic, tol: f64) -> Class {
    match *s {
        Analytic::Plane { .. } => Class::Plane,
        Analytic::Cylinder { .. } | Analytic::Cone { .. } => Class::Cone,
        Analytic::Sphere { .. } => Class::Ball,
        Analytic::Torus { major, .. } if major.abs() <= tol => Class::Ball,
        Analytic::Torus { .. } => Class::Torus,
    }
}

/// Corner `c`'s numbers for the plane through `p` with unit normal `n`: `(c - p)·n` and
/// `|c - p|`.
fn at_corner(c: Vec3, (p, n): (Vec3, Vec3)) -> (f64, f64) {
    let to_p = c - p;
    (to_p.dot(n), to_p.length())
}

/// Whether a corner of the box surely lies within `tol` of plane `A` once dropped onto plane
/// `B`, given its numbers for `A` and for `B` ([`at_corner`]) and the normals' product `m·n`
/// (module notes).
fn corner_within(a: (f64, f64), b: (f64, f64), m_n: f64, tol: f64) -> bool {
    let ((along_n, to_p), (along_m, to_q)) = (a, b);
    let gap = (along_n - along_m * m_n).abs();
    gap + gamma(27) * (to_p + to_q) <= tol
}

/// Whether every point of either plane inside `region` surely lies within `tol` of the other
/// (module notes).
fn planes_agree(a: (Vec3, Vec3), b: (Vec3, Vec3), tol: f64, region: &Extent3d) -> bool {
    // the farthest the points of `on` inside the box lie from `from`, with its rounding
    let within = |from: (Vec3, Vec3), on: (Vec3, Vec3)| {
        let m_n = on.1.dot(from.1);
        region
            .corners()
            .iter()
            .all(|&c| corner_within(at_corner(c, from), at_corner(c, on), m_n, tol))
    };
    within(a, b) && within(b, a)
}

#[cfg(test)]
#[path = "same_surface_any_tests.rs"]
mod any_tests;

/// What `s` is compared as, its numbers checked and its directions made unit.
fn kind(s: &Analytic, tol: f64) -> Result<Kind> {
    let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    let bad = || SolidError::invalid_input(OP, "a surface number that is not finite");
    let at = |v: Vec3| if finite(v) { Ok(v) } else { Err(bad()) };
    let num = |x: f64| if x.is_finite() { Ok(x) } else { Err(bad()) };
    // scaled before squaring, so a direction of any finite length is made unit
    let dir = |v: Vec3| match at(v)?.length_and_unit() {
        Some((_, unit)) => Ok(unit),
        None => Err(SolidError::invalid_input(OP, "a direction of zero length")),
    };
    // the placement whose Z axis is the line through `origin` along `axis`
    let line = |origin: Vec3, axis: Vec3| -> Result<Axis2Placement> {
        let [_, y, z] = dir(axis)?.make_unit_ortho_vectors(None)?;
        Ok(Axis2Placement::from_stored(at(origin)?, y, z))
    };
    Ok(match *s {
        Analytic::Plane { point, normal } => Kind::Plane {
            point: at(point)?,
            normal: dir(normal)?,
        },
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        } => Kind::Cone(line(origin, axis)?, num(radius)?, 0.0),
        Analytic::Cone {
            apex,
            axis,
            half_angle,
        } => {
            if num(half_angle)?.abs() >= core::f64::consts::FRAC_PI_2 {
                return Err(SolidError::invalid_input(
                    OP,
                    "a cone's half-angle of a right angle or more",
                ));
            }
            Kind::Cone(line(apex, axis)?, 0.0, det::tan(half_angle))
        }
        Analytic::Sphere { centre, radius } => Kind::Ball(at(centre)?, num(radius)?),
        Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        } => {
            let (major, minor) = (num(major)?, num(minor)?);
            let placement = line(centre, axis)?;
            if major.abs() <= tol {
                Kind::Ball(placement.origin(), minor)
            } else {
                Kind::Torus(placement, major, minor)
            }
        }
    })
}

/// Whether two revolved record surfaces (`PlacedRevolution`, or `RationalSpline` recognised as a
/// revolution with outward-normal parity adjusted when recognition reverses the natural normal)
/// are the same surface of revolution with the same outward side (`a_out`, `b_out`) within `tol`:
/// collinear axes over the profiles' actual axial region, meridian profiles measured from their
/// own axes that coincide within the remaining tolerance budget
/// ([`crate::curve::curve::Curve::proved_together`]), and agreeing outward normals. Returns
/// `Ok(false)` for surfaces that are neither `PlacedRevolution` nor recognisable `RationalSpline`
/// revolutions, or that have non-rigid placements.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] when `tol` is negative or not finite; propagates kernel errors
/// from recognition and [`crate::curve::curve::Curve::proved_together`].
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
pub fn same_revolution(
    a: &crate::eval::Surface,
    a_out: bool,
    b: &crate::eval::Surface,
    b_out: bool,
    tol: f64,
) -> Result<bool> {
    use crate::eval::{Curve as RecordCurve, CurveEval, Surface as RecordSurface};
    use crate::surface::face_surface::{meridian_direction, transform_record_curve};

    if !(tol.is_finite() && tol >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "tolerance must be finite and non-negative",
        ));
    }
    let k = crate::kernel::Kernel::default();
    let Some((a_cow, a_out)) = resolve_revolution(&k, a, a_out)? else {
        return Ok(false);
    };
    let Some((b_cow, b_out)) = resolve_revolution(&k, b, b_out)? else {
        return Ok(false);
    };
    let (
        RecordSurface::PlacedRevolution {
            profile: pa,
            origin: oa,
            axis: aa,
            matrix: ma,
            forward: fa,
        },
        RecordSurface::PlacedRevolution {
            profile: pb,
            origin: ob,
            axis: ab,
            matrix: mb,
            forward: fb,
        },
    ) = (a_cow.as_ref(), b_cow.as_ref())
    else {
        return Ok(false);
    };

    let Some((origin_a, axis_a, prof_a)) = placed_revolution_world(*oa, *aa, ma, pa) else {
        return Ok(false);
    };
    let Some((origin_b, axis_b, prof_b)) = placed_revolution_world(*ob, *ab, mb, pb) else {
        return Ok(false);
    };

    let axis_dot = axis_a.dot(axis_b);
    if !(axis_dot.abs() > 1.0 - 1e-9) {
        return Ok(false);
    }
    let axis_flipped = axis_dot < 0.0;
    let axis_b_aligned = if axis_flipped { -axis_b } else { axis_b };

    // Measure each profile in its own axis's meridian half-plane so radial distances come from
    // each revolution's true axis, and bound axis separation symmetrically over the profiles'
    // actual axial and radial region rather than at an arbitrary axis origin.
    let Some(e_a) = meridian_direction(origin_a, axis_a, &prof_a) else {
        return Ok(false);
    };
    let y_a = axis_a.cross(e_a);
    let Some((ha0, ha1, ra_max)) = meridian_bounds(origin_a, axis_a, e_a, y_a, &prof_a, tol) else {
        return Ok(false);
    };
    let Some(e_b) = meridian_direction(origin_b, axis_b_aligned, &prof_b) else {
        return Ok(false);
    };
    let y_b = axis_b_aligned.cross(e_b);
    let Some((hb0, hb1, rb_max)) =
        meridian_bounds(origin_b, axis_b_aligned, e_b, y_b, &prof_b, tol)
    else {
        return Ok(false);
    };

    let Ok(axis_mid) = (axis_a + axis_b_aligned).unitize() else {
        return Ok(false);
    };
    let o_a_mid = origin_a + axis_a * (0.5 * (ha0 + ha1));
    let o_b_mid = origin_b + axis_b_aligned * (0.5 * (hb0 + hb1));
    let o_mid = (o_a_mid + o_b_mid) * 0.5;
    let a_lo = origin_a + axis_a * ha0;
    let a_hi = origin_a + axis_a * ha1;
    let b_lo = origin_b + axis_b_aligned * hb0;
    let b_hi = origin_b + axis_b_aligned * hb1;
    let h_min = [a_lo, a_hi, b_lo, b_hi]
        .iter()
        .map(|p| (*p - o_mid).dot(axis_mid))
        .fold(f64::INFINITY, f64::min);
    let h_max = [a_lo, a_hi, b_lo, b_hi]
        .iter()
        .map(|p| (*p - o_mid).dot(axis_mid))
        .fold(f64::NEG_INFINITY, f64::max);
    let axis_pt = |o: Vec3, ax: Vec3, h: f64| -> Vec3 {
        let off = (o - o_mid).dot(axis_mid);
        let denom = ax.dot(axis_mid);
        o + ax * ((h - off) / denom)
    };
    let sep_lo =
        (axis_pt(o_a_mid, axis_a, h_min) - axis_pt(o_b_mid, axis_b_aligned, h_min)).length();
    let sep_hi =
        (axis_pt(o_a_mid, axis_a, h_max) - axis_pt(o_b_mid, axis_b_aligned, h_max)).length();
    let axis_sep = sep_lo.max(sep_hi);
    let r_max = ra_max.max(rb_max);
    let axis_drift = axis_sep + axis_a.cross(axis_b_aligned).length() * r_max;
    if !(axis_drift.is_finite() && axis_drift <= tol) {
        return Ok(false);
    }
    let meridian_tol = (tol - axis_drift).max(0.0);

    // Map each profile from its own `(axis_origin_at_o_mid, e, y_m, axis)` into one canonical 2D
    // half-plane `(x_ref, y_ref, axis_mid)` anchored at `o_mid`, preserving exact radial and
    // axial coordinates relative to each revolution's own axis.
    let seed = if axis_mid.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let Ok(x_ref) = (seed - axis_mid * seed.dot(axis_mid)).unitize() else {
        return Ok(false);
    };
    let y_ref = axis_mid.cross(x_ref);

    let to_canonical = |o: Vec3, ax: Vec3, e: Vec3, y_m: Vec3, prof: &RecordCurve| {
        let base = axis_pt(o, ax, 0.0);
        let rot_vec = |v: Vec3| x_ref * v.dot(e) + y_ref * v.dot(y_m) + axis_mid * v.dot(ax);
        let rot_pt = |p: Vec3| o_mid + rot_vec(p - base);
        transform_record_curve(prof, &rot_pt, &rot_vec)
    };

    let (Some(ca_rec), Some(cb_rec)) = (
        to_canonical(o_a_mid, axis_a, e_a, y_a, &prof_a),
        to_canonical(o_b_mid, axis_b_aligned, e_b, y_b, &prof_b),
    ) else {
        return Ok(false);
    };

    let (Some(ia), Some(ib)) = (curve_interval(&ca_rec), curve_interval(&cb_rec)) else {
        return Ok(false);
    };
    let (Ok(ea), Ok(eb)) = (CurveEval::new(&ca_rec), CurveEval::new(&cb_rec)) else {
        return Ok(false);
    };
    let (Some(a0), Some(a1), Some(b0), Some(b1)) = (
        ea.point(ia[0]),
        ea.point(ia[1]),
        eb.point(ib[0]),
        eb.point(ib[1]),
    ) else {
        return Ok(false);
    };
    let want_same_dir = (a_out == b_out) == ((*fa == *fb) ^ axis_flipped);
    let ends_match = if want_same_dir {
        (a0 - b0).length() <= meridian_tol && (a1 - b1).length() <= meridian_tol
    } else {
        (a0 - b1).length() <= meridian_tol && (a1 - b0).length() <= meridian_tol
    };
    if !ends_match {
        return Ok(false);
    }
    if (a0 - a1).length() <= meridian_tol {
        let Some((_, da)) = ea.derivs(0.5 * (ia[0] + ia[1])) else {
            return Ok(false);
        };
        let Some((_, db)) = eb.derivs(0.5 * (ib[0] + ib[1])) else {
            return Ok(false);
        };
        let aligned = da.dot(db);
        if want_same_dir && !(aligned > 0.0) || !want_same_dir && !(aligned < 0.0) {
            return Ok(false);
        }
    }

    if same_meridian_control_net(&ca_rec, &cb_rec, want_same_dir, meridian_tol) {
        return Ok(true);
    }

    let (Ok(ka), Ok(kb)) = (
        crate::curve::from_parameters::from_parameters(&k, &ca_rec, ia),
        crate::curve::from_parameters::from_parameters(&k, &cb_rec, ib),
    ) else {
        return Ok(false);
    };
    ka.curve
        .proved_together(&k, &ka.interval, &kb.curve, &kb.interval, meridian_tol, &[])
}

/// Resolve a `PlacedRevolution` directly or recognise a `RationalSpline` as one, adjusting
/// outward-normal parity when recognition reverses the natural normal.
fn resolve_revolution<'a>(
    k: &crate::kernel::Kernel,
    s: &'a crate::eval::Surface,
    out: bool,
) -> Result<Option<(std::borrow::Cow<'a, crate::eval::Surface>, bool)>> {
    match s {
        crate::eval::Surface::PlacedRevolution { .. } => {
            Ok(Some((std::borrow::Cow::Borrowed(s), out)))
        }
        crate::eval::Surface::RationalSpline { .. } => {
            match crate::surface::face_surface::recognise_placed_revolution(k, s)? {
                Some((rec, flip)) => Ok(Some((std::borrow::Cow::Owned(rec), out ^ flip))),
                None => Ok(None),
            }
        }
        _ => Ok(None),
    }
}

/// Fast exact check for two canonicalised meridian curves with identical (or reversed) normalised
/// knots, control points within `tol` and matching positive weight ratios.
fn same_meridian_control_net(
    a: &crate::eval::Curve,
    b: &crate::eval::Curve,
    same_dir: bool,
    tol: f64,
) -> bool {
    use crate::eval::Curve as RecordCurve;
    type MeridianNet = (Vec<f64>, Vec<(Vec3, f64)>);
    let unpack = |c: &RecordCurve| -> Option<MeridianNet> {
        match c {
            RecordCurve::Line { start, end } => Some((
                vec![0.0, 0.0, 1.0, 1.0],
                vec![
                    (Vec3::new(start[0], start[1], start[2]), 1.0),
                    (Vec3::new(end[0], end[1], end[2]), 1.0),
                ],
            )),
            RecordCurve::Spline { knots, points } => {
                let (&k0, &k1) = (knots.first()?, knots.last()?);
                let span = k1 - k0;
                if !(span.is_finite() && span > 0.0) {
                    return None;
                }
                let nk = knots.iter().map(|&t| (t - k0) / span).collect();
                let pts = points
                    .iter()
                    .map(|p| (Vec3::new(p[0], p[1], p[2]), 1.0))
                    .collect();
                Some((nk, pts))
            }
            RecordCurve::RationalSpline { knots, homogeneous } => {
                let (&k0, &k1) = (knots.first()?, knots.last()?);
                let span = k1 - k0;
                if !(span.is_finite() && span > 0.0) {
                    return None;
                }
                let nk = knots.iter().map(|&t| (t - k0) / span).collect();
                let pts: Vec<(Vec3, f64)> = homogeneous
                    .iter()
                    .map(|h| {
                        (h[3].is_finite() && h[3] > 0.0)
                            .then(|| (Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]), h[3]))
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((nk, pts))
            }
            _ => None,
        }
    };
    let (Some((ka, pa)), Some((mut kb, mut pb))) = (unpack(a), unpack(b)) else {
        return false;
    };
    if !same_dir {
        kb.reverse();
        for t in &mut kb {
            *t = 1.0 - *t;
        }
        pb.reverse();
    }
    if ka.len() != kb.len() || pa.len() != pb.len() || pa.is_empty() {
        return false;
    }
    let max_knot_diff = ka
        .iter()
        .zip(&kb)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0_f64, f64::max);
    if !(max_knot_diff.is_finite() && max_knot_diff <= 1e-12) {
        return false;
    }
    let Some((p0, wa0)) = pa.first().copied() else {
        return false;
    };
    let Some((_, wb0)) = pb.first().copied() else {
        return false;
    };
    if !(wa0 > 0.0 && wb0 > 0.0) {
        return false;
    }
    let mut max_pt_diff = 0.0_f64;
    let mut max_weight_rel_diff = 0.0_f64;
    let mut max_span = 0.0_f64;
    for (&(p, wa), &(q, wb)) in pa.iter().zip(&pb) {
        let ra = wa / wa0;
        let rb = wb / wb0;
        let denom = ra.min(rb);
        if !(denom.is_finite() && denom > 0.0) {
            return false;
        }
        max_pt_diff = max_pt_diff.max((p - q).length());
        max_weight_rel_diff = max_weight_rel_diff.max((ra - rb).abs() / denom);
        max_span = max_span.max((p - p0).length()).max((q - p0).length());
    }
    #[allow(clippy::cast_precision_loss)]
    let deg = ka.len().saturating_sub(pa.len() + 1).max(1) as f64;
    let param_budget = max_span * (2.0 * max_weight_rel_diff + deg * max_knot_diff);
    param_budget.is_finite() && max_pt_diff.is_finite() && max_pt_diff + param_budget <= tol
}

/// Apply a proper rigid 4×4 matrix to a revolution's origin, axis and profile.
fn placed_revolution_world(
    origin: [f64; 3],
    axis: [f64; 3],
    matrix: &[[f64; 4]; 4],
    profile: &crate::eval::Curve,
) -> Option<(Vec3, Vec3, crate::eval::Curve)> {
    use crate::surface::face_surface::transform_record_curve;

    if !matrix.iter().flatten().all(|x| x.is_finite()) {
        return None;
    }
    let c0 = Vec3::new(matrix[0][0], matrix[1][0], matrix[2][0]);
    let c1 = Vec3::new(matrix[0][1], matrix[1][1], matrix[2][1]);
    let c2 = Vec3::new(matrix[0][2], matrix[1][2], matrix[2][2]);
    let t = Vec3::new(matrix[0][3], matrix[1][3], matrix[2][3]);
    let ortho = (c0.length_squared() - 1.0).abs() < 1e-9
        && (c1.length_squared() - 1.0).abs() < 1e-9
        && (c2.length_squared() - 1.0).abs() < 1e-9
        && c0.dot(c1).abs() < 1e-9
        && c0.dot(c2).abs() < 1e-9
        && c1.dot(c2).abs() < 1e-9
        && c0.cross(c1).dot(c2) > 1.0 - 1e-9
        && matrix[3][0].abs() < 1e-12
        && matrix[3][1].abs() < 1e-12
        && matrix[3][2].abs() < 1e-12
        && (matrix[3][3] - 1.0).abs() < 1e-12;
    if !ortho {
        return None;
    }
    let map_vec = |v: Vec3| c0 * v.x + c1 * v.y + c2 * v.z;
    let map_pt = |p: Vec3| map_vec(p) + t;
    let o = map_pt(Vec3::new(origin[0], origin[1], origin[2]));
    let a = map_vec(Vec3::new(axis[0], axis[1], axis[2]))
        .unitize()
        .ok()?;
    let prof = transform_record_curve(profile, &map_pt, &map_vec)?;
    Some((o, a, prof))
}

/// Verify that `prof` lies in the meridian half-plane `(e, axis)` within `tol` and return its
/// axial range `(h_min, h_max)` and maximum radial distance `r_max` from the axis.
fn meridian_bounds(
    origin: Vec3,
    axis: Vec3,
    e: Vec3,
    y_m: Vec3,
    prof: &crate::eval::Curve,
    tol: f64,
) -> Option<(f64, f64, f64)> {
    use crate::eval::Curve as RecordCurve;
    let (mut h_min, mut h_max, mut r_max) = (f64::INFINITY, f64::NEG_INFINITY, 0.0_f64);
    let mut check = |p: [f64; 3]| -> bool {
        let d = Vec3::new(p[0], p[1], p[2]) - origin;
        if !(d.x.is_finite() && d.y.is_finite() && d.z.is_finite()) {
            return false;
        }
        let off = d.dot(y_m).abs();
        let rad = d.dot(e);
        if !(off <= tol && rad >= -tol) {
            return false;
        }
        let h = d.dot(axis);
        h_min = h_min.min(h);
        h_max = h_max.max(h);
        r_max = r_max.max(rad.max(0.0));
        true
    };
    match prof {
        RecordCurve::Line { start, end } => {
            if !check(*start) || !check(*end) {
                return None;
            }
        }
        RecordCurve::Circle { frame, radius } => {
            let o = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]);
            let x = Vec3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]);
            let y = Vec3::new(frame.y_axis[0], frame.y_axis[1], frame.y_axis[2]);
            for q in [
                o,
                o + x * *radius,
                o - x * *radius,
                o + y * *radius,
                o - y * *radius,
            ] {
                if !check([q.x, q.y, q.z]) {
                    return None;
                }
            }
        }
        RecordCurve::Ellipse { frame, radii } => {
            let o = Vec3::new(frame.origin[0], frame.origin[1], frame.origin[2]);
            let x = Vec3::new(frame.x_axis[0], frame.x_axis[1], frame.x_axis[2]);
            let y = Vec3::new(frame.y_axis[0], frame.y_axis[1], frame.y_axis[2]);
            for q in [
                o,
                o + x * radii[0],
                o - x * radii[0],
                o + y * radii[1],
                o - y * radii[1],
            ] {
                if !check([q.x, q.y, q.z]) {
                    return None;
                }
            }
        }
        RecordCurve::Polyline { points } | RecordCurve::Spline { points, .. } => {
            for &p in points {
                if !check(p) {
                    return None;
                }
            }
        }
        RecordCurve::RationalSpline { homogeneous, .. } => {
            for &h in homogeneous {
                if !(h[3].is_finite() && h[3] > 0.0) {
                    return None;
                }
                if !check([h[0] / h[3], h[1] / h[3], h[2] / h[3]]) {
                    return None;
                }
            }
        }
        RecordCurve::SurfaceIntersection { .. } => return None,
    }
    if !(h_min.is_finite() && h_max.is_finite() && r_max.is_finite()) {
        return None;
    }
    Some((h_min, h_max, r_max))
}

/// Natural parameter interval of a record curve.
fn curve_interval(c: &crate::eval::Curve) -> Option<[f64; 2]> {
    use crate::eval::Curve as RecordCurve;
    match c {
        RecordCurve::Line { .. } => Some([0.0, 1.0]),
        RecordCurve::Circle { .. } | RecordCurve::Ellipse { .. } => {
            Some([0.0, core::f64::consts::TAU])
        }
        RecordCurve::Polyline { points } if points.len() >= 2 => {
            Some([0.0, (points.len() - 1) as f64])
        }
        RecordCurve::Spline { knots, .. } | RecordCurve::RationalSpline { knots, .. } => {
            let (&lo, &hi) = (knots.first()?, knots.last()?);
            (lo.is_finite() && hi.is_finite() && lo < hi).then_some([lo, hi])
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    /// The box of half-side `half` about `centre`.
    fn cube(centre: Vec3, half: f64) -> Extent3d {
        Extent3d::from_points(centre - v(half, half, half), centre + v(half, half, half))
    }

    /// `same_surface(a, b)`, checked to be `same_surface(b, a)`.
    fn same(a: Analytic, b: Analytic, tol: f64, region: &Extent3d) -> bool {
        let (Ok(x), Ok(y)) = (
            same_surface(&a, &b, tol, region),
            same_surface(&b, &a, tol, region),
        ) else {
            panic!("refused: {a:?} {b:?}");
        };
        assert_eq!(x, y, "not symmetric: {a:?} {b:?}");
        x
    }

    fn plane(point: Vec3, normal: Vec3) -> Analytic {
        Analytic::Plane { point, normal }
    }

    #[test]
    fn a_plane_is_one_surface_with_itself_turned_over_and_moved_along_it() {
        let region = cube(v(0.0, 0.0, 0.0), 50.0);
        let p = plane(v(0.0, 0.0, 2.0), v(0.0, 0.0, 1.0));
        assert!(same(p, p, 1e-9, &region));
        assert!(same(
            p,
            plane(v(5.0, -3.0, 2.0), v(0.0, 0.0, -2.0)),
            1e-9,
            &region
        ));
        // 1e-6 above: within a tolerance of 1.1e-6, not of 1e-7
        let above = plane(v(0.0, 0.0, 2.0 + 1e-6), v(0.0, 0.0, 1.0));
        assert!(same(p, above, 1.1e-6, &region));
        assert!(!same(p, above, 1e-7, &region));
        // an oblique plane given by another point and a longer normal
        let oblique = plane(v(1.0, 2.0, 3.0), v(1.0, 2.0, 3.0));
        assert!(same(
            oblique,
            plane(v(4.0, 2.0, 2.0), v(3.0, 6.0, 9.0)),
            1e-9,
            &region
        ));
        // a plane at right angles is never the same
        assert!(!same(
            p,
            plane(v(0.0, 0.0, 2.0), v(1.0, 0.0, 0.0)),
            1.0,
            &region
        ));
    }

    #[test]
    fn a_tilted_plane_is_one_surface_only_while_it_stays_within_the_tolerance_in_the_box() {
        // tilted by the angle whose sine is 1e-8 about the x axis, through the origin: at
        // |y| = 50, the box's side, it is 5e-7 off
        let s: f64 = 1e-8;
        let c = (1.0 - s * s).sqrt();
        let p = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let tilted = plane(v(0.0, 0.0, 0.0), v(0.0, s, c));
        let region = cube(v(0.0, 0.0, 0.0), 50.0);
        assert!(same(p, tilted, 5.1e-7, &region));
        assert!(!same(p, tilted, 4.9e-7, &region));
        // a box of half-side 5 about (1000, 0, 0) with the plane tilted about the y axis by
        // 5e-8: the plane's own points lie at the origin, but the body is 5e-5 off at x = 1000
        let body = cube(v(1000.0, 0.0, 0.0), 5.0);
        let far_tilt = plane(v(0.0, 0.0, 0.0), v(-5e-8, 0.0, (1.0 - 2.5e-15_f64).sqrt()));
        assert!(!same(p, far_tilt, 1e-6, &body));
        assert!(same(p, far_tilt, 5.1e-5, &body));
    }

    #[test]
    fn an_identical_surface_is_one_surface_at_no_tolerance_however_far_the_box() {
        let region = cube(v(1e9, -1e9, 1e9), 5.0);
        for s in [
            plane(v(0.0, 0.0, 0.0), v(1.0, 2.0, 3.0)),
            cylinder(v(3.0, 1.0, 2.0), v(1.0, 2.0, 3.0), 4.0),
            cone(v(-1.0, 0.0, 5.0), v(3.0, -1.0, 2.0), 0.3),
            torus(v(1e9, -1e9, 1e9), v(3.0, -1.0, 2.0), 5.0, 1.0),
        ] {
            assert!(same(s, s, 0.0, &region), "{s:?}");
        }
    }

    #[test]
    fn far_from_the_origin_planes_a_hair_apart_compare_by_their_gap() {
        let far = 1e6;
        let region = cube(v(far, far, far), 10.0);
        let n = v(1.0, 2.0, 2.0);
        let p = plane(v(far, far, far), n);
        // moved 3e-7 along the unit normal (1, 2, 2)/3
        let q = plane(v(far + 1e-7, far + 2e-7, far + 2e-7), n * 4.0);
        assert!(same(p, q, 1e-6, &region));
        assert!(!same(p, q, 1e-7, &region));
    }

    fn cylinder(origin: Vec3, axis: Vec3, radius: f64) -> Analytic {
        Analytic::Cylinder {
            origin,
            axis,
            radius,
        }
    }

    #[test]
    fn a_cylinder_is_one_surface_with_one_on_the_same_axis_line_either_way_round() {
        let region = cube(v(0.0, 0.0, 0.0), 25.0);
        let c = cylinder(v(1.0, 2.0, 0.0), v(0.0, 0.0, 1.0), 3.0);
        assert!(same(
            c,
            cylinder(v(1.0, 2.0, -40.0), v(0.0, 0.0, -5.0), 3.0),
            1e-9,
            &region
        ));
        let wider = cylinder(v(1.0, 2.0, 0.0), v(0.0, 0.0, 1.0), 3.0 + 2e-6);
        assert!(same(c, wider, 3e-6, &region));
        assert!(!same(c, wider, 1e-6, &region));
        // the axis moved 2e-6 across
        let beside = cylinder(v(1.0 + 2e-6, 2.0, 0.0), v(0.0, 0.0, 1.0), 3.0);
        assert!(same(c, beside, 3e-6, &region));
        assert!(!same(c, beside, 1e-6, &region));
        // the axis tilted by 1e-9 about its origin: 8.7e-8 off at the box's diagonal, 86.6
        let s: f64 = 1e-9;
        let tilted = cylinder(v(1.0, 2.0, 0.0), v(s, 0.0, (1.0 - s * s).sqrt()), 3.0);
        assert!(same(c, tilted, 1e-7, &region));
        assert!(!same(c, tilted, 1e-8, &region));
        // the same tilt of 5e-8 about the origin, read in a box of half-side 5 about
        // (0, 0, 1000): the axes are 5e-5 apart there
        let far = cube(v(0.0, 0.0, 1000.0), 5.0);
        let z = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 3.0);
        let s: f64 = 5e-8;
        let leaning = cylinder(v(0.0, 0.0, 0.0), v(s, 0.0, (1.0 - s * s).sqrt()), 3.0);
        assert!(!same(z, leaning, 1e-6, &far));
        assert!(same(z, leaning, 6e-5, &far));
        // a cylinder given by another point of its axis is the same cylinder
        let s: f64 = 1e-8;
        let axis = v(s, 0.0, (1.0 - s * s).sqrt());
        let low = cylinder(v(0.0, 0.0, 0.0), axis, 5.0);
        let high = cylinder(axis * 1000.0, axis, 5.0);
        let near = cube(v(0.0, 0.0, 0.0), 5.0);
        assert!(same(low, high, 1e-9, &near));
        // and within 1e-6 of the untilted one of its radius over that box
        let upright = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 5.0);
        assert!(same(upright, high, 1e-6, &near));
    }

    fn cone(apex: Vec3, axis: Vec3, half_angle: f64) -> Analytic {
        Analytic::Cone {
            apex,
            axis,
            half_angle,
        }
    }

    #[test]
    fn a_cone_is_one_surface_with_the_same_apex_axis_and_half_angle() {
        let half = 0.5_f64;
        let region = cube(v(0.0, 0.0, 0.0), 10.0);
        let c = cone(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), half);
        assert!(same(
            c,
            cone(v(0.0, 0.0, 0.0), v(0.0, 0.0, 7.0), half),
            1e-9,
            &region
        ));
        // the other nappe is the same surface, as the boolean takes it
        assert!(same(
            c,
            cone(v(0.0, 0.0, 0.0), v(0.0, 0.0, -1.0), half),
            1e-9,
            &region
        ));
        // a half-angle whose tangent is 1e-7 larger: radii 1e-6 apart at the box's ends
        let k = det::atan(det::tan(half) + 1e-7);
        let wider = cone(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), k);
        assert!(same(c, wider, 1.01e-6, &region));
        assert!(!same(c, wider, 0.99e-6, &region));
        // the apex moved 1e-5 along the axis: radii tan(0.5) 1e-5 apart
        let moved = cone(v(0.0, 0.0, 1e-5), v(0.0, 0.0, 1.0), half);
        assert!(!same(c, moved, 1e-6, &region));
        // the axis tilted by 1e-6
        let s: f64 = 1e-6;
        let tilted = cone(v(0.0, 0.0, 0.0), v(s, 0.0, (1.0 - s * s).sqrt()), half);
        assert!(!same(c, tilted, 1e-6, &region));
        // a cylinder is a cone of half-angle 0: never this one
        assert!(!same(
            c,
            cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0),
            1e-3,
            &region
        ));
    }

    #[test]
    fn spheres_compare_their_centres_and_radii() {
        let region = cube(v(0.0, 0.0, 0.0), 10.0);
        let s = Analytic::Sphere {
            centre: v(1.0, 1.0, 1.0),
            radius: 2.0,
        };
        let moved = |d: f64| Analytic::Sphere {
            centre: v(1.0, 1.0, 1.0 + d),
            radius: 2.0,
        };
        assert!(same(s, moved(1e-6), 2e-6, &region));
        assert!(!same(s, moved(1e-5), 2e-6, &region));
        let bigger = Analytic::Sphere {
            centre: v(1.0, 1.0, 1.0),
            radius: 2.0 + 1e-5,
        };
        assert!(!same(s, bigger, 2e-6, &region));
    }

    fn torus(centre: Vec3, axis: Vec3, major: f64, minor: f64) -> Analytic {
        Analytic::Torus {
            centre,
            axis,
            major,
            minor,
        }
    }

    #[test]
    fn tori_compare_their_centres_axes_and_both_radii() {
        let region = cube(v(0.0, 0.0, 0.0), 10.0);
        let o = v(0.0, 0.0, 0.0);
        let t = torus(o, v(0.0, 1.0, 0.0), 5.0, 1.0);
        assert!(same(
            t,
            torus(o, v(0.0, -1.0, 0.0), 5.0, 1.0),
            1e-9,
            &region
        ));
        assert!(!same(
            t,
            torus(v(0.0, 0.0, 1e-5), v(0.0, 1.0, 0.0), 5.0, 1.0),
            1e-6,
            &region
        ));
        assert!(!same(
            t,
            torus(o, v(0.0, 1.0, 0.0), 5.0 + 1e-5, 1.0),
            1e-6,
            &region
        ));
        assert!(!same(
            t,
            torus(o, v(0.0, 1.0, 0.0), 5.0, 1.0 + 1e-5),
            1e-6,
            &region
        ));
        assert!(!same(
            t,
            torus(o, v(1.0, 0.0, 0.0), 5.0, 1.0),
            1e-3,
            &region
        ));
        // a ring of radius 1000 read in a box of half-side 5 at (1000, 0, 0): an axis tilted
        // by 5e-8 moves the ring there by 5e-5
        let ring = cube(v(1000.0, 0.0, 0.0), 5.0);
        let s: f64 = 5e-8;
        let big = torus(o, v(0.0, 0.0, 1.0), 1000.0, 2.0);
        let leaning = torus(o, v(s, 0.0, (1.0 - s * s).sqrt()), 1000.0, 2.0);
        assert!(!same(big, leaning, 1e-6, &ring));
        assert!(same(big, leaning, 6e-5, &ring));
        // a torus with no hole is the sphere of its minor radius
        let ball = Analytic::Sphere {
            centre: o,
            radius: 1.0,
        };
        assert!(same(
            torus(o, v(0.0, 0.0, 1.0), 0.0, 1.0),
            ball,
            1e-9,
            &region
        ));
        assert!(!same(t, ball, 1e-3, &region));
    }

    #[test]
    fn surfaces_of_two_kinds_are_never_one() {
        let region = cube(v(0.0, 0.0, 0.0), 1.0);
        let ball = Analytic::Sphere {
            centre: v(0.0, 0.0, 0.0),
            radius: 1.0,
        };
        let flat = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let round = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 1.0);
        let ring = torus(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), 3.0, 1.0);
        for (a, b) in [
            (flat, ball),
            (flat, round),
            (round, ball),
            (round, ring),
            (flat, ring),
        ] {
            assert!(!same(a, b, 1.0, &region), "{a:?} {b:?}");
        }
    }

    #[test]
    fn directions_of_any_finite_length_are_made_unit() {
        let region = cube(v(0.0, 0.0, 0.0), 20.0);
        for scale in [1e200, 1e-200] {
            let x = v(scale, 0.0, 0.0);
            // x = 0 and x = 10 stay two planes, x = 0 stays itself
            let at = |d: f64, normal: Vec3| plane(v(d, 0.0, 0.0), normal);
            assert!(!same(at(0.0, x), at(10.0, x), 1e-6, &region), "{scale}");
            assert!(same(at(0.0, x), at(0.0, v(1.0, 0.0, 0.0)), 1e-9, &region));
            // a cylinder's axis likewise
            let along = |axis: Vec3, r: f64| cylinder(v(0.0, 0.0, 0.0), axis, r);
            assert!(same(
                along(x, 3.0),
                along(v(-1.0, 0.0, 0.0), 3.0),
                1e-9,
                &region
            ));
            assert!(!same(
                along(x, 3.0),
                along(v(0.0, 1.0, 0.0), 3.0),
                1e-6,
                &region
            ));
        }
    }

    #[test]
    fn bad_numbers_are_refused() {
        let region = cube(v(0.0, 0.0, 0.0), 1.0);
        let p = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let zero = plane(v(0.0, 0.0, 0.0), v(0.0, 0.0, 0.0));
        let nan = Analytic::Sphere {
            centre: v(f64::NAN, 0.0, 0.0),
            radius: 1.0,
        };
        let inf = cylinder(v(0.0, 0.0, 0.0), v(0.0, 0.0, 1.0), f64::INFINITY);
        let flat_cone = cone(
            v(0.0, 0.0, 0.0),
            v(0.0, 0.0, 1.0),
            core::f64::consts::FRAC_PI_2,
        );
        let point = Extent3d::from_points(v(1.0, 1.0, 1.0), v(1.0, 1.0, 1.0));
        let unbounded = Extent3d::from_points(v(0.0, 0.0, 0.0), v(f64::INFINITY, 1.0, 1.0));
        for (a, b, tol, region) in [
            (p, zero, 1.0, &region),
            (nan, nan, 1.0, &region),
            (inf, inf, 1.0, &region),
            (flat_cone, flat_cone, 1.0, &region),
            (p, p, -1.0, &region),
            (p, p, f64::NAN, &region),
            (p, p, 1.0, &Extent3d::new()),
            (p, p, 1.0, &point),
            (p, p, 1.0, &unbounded),
        ] {
            assert!(
                matches!(
                    same_surface(&a, &b, tol, region),
                    Err(SolidError::InvalidInput { .. })
                ),
                "{a:?} {b:?} {tol} {region:?}"
            );
        }
    }

    #[test]
    fn same_revolution_matches_rotated_and_reversed_halves_and_rejects_opposite_sides() {
        use crate::eval::{Curve as RecordCurve, Surface as RecordSurface};
        let identity = [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let rev =
            |pts: Vec<[f64; 3]>, axis: [f64; 3], forward: bool| RecordSurface::PlacedRevolution {
                profile: Box::new(RecordCurve::Spline {
                    knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    points: pts,
                }),
                origin: [0.0, 0.0, 0.0],
                axis,
                matrix: identity,
                forward,
            };
        let half_pos = rev(
            vec![[20.0, 0.0, 0.0], [24.0, 0.0, 15.0], [20.0, 0.0, 30.0]],
            [0.0, 0.0, 1.0],
            false,
        );
        // Second 180-degree half in the -X half-plane.
        let half_neg = rev(
            vec![[-20.0, 0.0, 0.0], [-24.0, 0.0, 15.0], [-20.0, 0.0, 30.0]],
            [0.0, 0.0, 1.0],
            false,
        );
        // Same wall with reversed v parameterization and flipped forward flag.
        let half_rev_v = rev(
            vec![[0.0, 20.0, 30.0], [0.0, 24.0, 15.0], [0.0, 20.0, 0.0]],
            [0.0, 0.0, 1.0],
            true,
        );
        let thicker = rev(
            vec![[20.0, 0.0, 0.0], [25.0, 0.0, 15.0], [20.0, 0.0, 30.0]],
            [0.0, 0.0, 1.0],
            false,
        );
        assert!(same_revolution(&half_pos, true, &half_neg, true, 1e-6).unwrap());
        assert!(same_revolution(&half_pos, true, &half_rev_v, true, 1e-6).unwrap());
        // Opposite outward side must not merge.
        assert!(!same_revolution(&half_pos, true, &half_neg, false, 1e-6).unwrap());
        // Distinct profile bulge must not merge.
        assert!(!same_revolution(&half_pos, true, &thicker, true, 1e-6).unwrap());

        // Axis-gap check must be symmetric when origins sit far apart along the axis.
        let tilt = 1e-6_f64;
        let rev_origin = |origin: [f64; 3], axis: [f64; 3], pts: Vec<[f64; 3]>| {
            RecordSurface::PlacedRevolution {
                profile: Box::new(RecordCurve::Spline {
                    knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    points: pts,
                }),
                origin,
                axis,
                matrix: identity,
                forward: false,
            }
        };
        let high_a = rev_origin(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            vec![
                [20.0, 0.0, 1000.0],
                [20.0, 0.0, 1000.5],
                [20.0, 0.0, 1001.0],
            ],
        );
        let high_b = rev_origin(
            [0.0, 0.0, 1000.0],
            [tilt, 0.0, (1.0 - tilt * tilt).sqrt()],
            vec![
                [20.0, 0.0, 1000.0],
                [20.0, 0.0, 1000.5],
                [20.0, 0.0, 1001.0],
            ],
        );
        assert_eq!(
            same_revolution(&high_a, true, &high_b, true, 1e-4).unwrap(),
            same_revolution(&high_b, true, &high_a, true, 1e-4).unwrap()
        );

        // Parallel axes offset by 0.75 * tol sharing a world-space line differ by 1.5 * tol on the
        // opposite side and must not merge.
        let tol = 1e-3;
        let off_a = rev_origin(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            vec![[20.0, 0.0, 0.0], [20.0, 0.0, 15.0], [20.0, 0.0, 30.0]],
        );
        let off_b = rev_origin(
            [0.75 * tol, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            vec![[20.0, 0.0, 0.0], [20.0, 0.0, 15.0], [20.0, 0.0, 30.0]],
        );
        assert!(!same_revolution(&off_a, true, &off_b, true, tol).unwrap());

        // Profiles far from the origin with a small axis tilt drift by ~1.0 at z = 1e6 and must
        // not merge at tol = 1e-3.
        let far_a = rev_origin(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            vec![
                [20.0, 0.0, 1e6],
                [20.0, 0.0, 1e6 + 15.0],
                [20.0, 0.0, 1e6 + 30.0],
            ],
        );
        let far_b = rev_origin(
            [0.0, 0.0, 0.0],
            [tilt, 0.0, (1.0 - tilt * tilt).sqrt()],
            vec![
                [20.0, 0.0, 1e6],
                [20.0, 0.0, 1e6 + 15.0],
                [20.0, 0.0, 1e6 + 30.0],
            ],
        );
        assert!(!same_revolution(&far_a, true, &far_b, true, 1e-3).unwrap());

        // A small middle-weight perturbation shifts the barrel's midpoint past tol = 1e-12 and
        // must not pass the control-net fast path.
        let w1 = 1.0 + f64::from_bits(0x3E00_0000_0000_0000); // 1 + 2^-31
        let rat_b = RecordSurface::PlacedRevolution {
            profile: Box::new(RecordCurve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![
                    [20.0, 0.0, 0.0, 1.0],
                    [24.0 * w1, 0.0, 15.0 * w1, w1],
                    [20.0, 0.0, 30.0, 1.0],
                ],
            }),
            origin: [0.0, 0.0, 0.0],
            axis: [0.0, 0.0, 1.0],
            matrix: identity,
            forward: false,
        };
        assert!(!same_revolution(&half_pos, true, &rat_b, true, 1e-12).unwrap());
    }
}
