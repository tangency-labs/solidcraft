//! Whether two analytic surfaces, given by their parameters, are one surface within a
//! tolerance inside a box: the test an application asks of two faces anywhere on two bodies
//! (does a cut leave a face on a surface the body had before?).
//!
//! Upstream: none. [`crate::query::faces_continue`] proves two faces across an edge continue
//! one surface bit for bit; this one takes the surfaces as numbers, as an application reads
//! them from a record's labels or from a round's torus.
//!
//! | Rust             | Upstream |
//! |------------------|----------|
//! | [`same_surface`] | (none)   |
//! | [`Analytic`]     | (none)   |
//! | [`same_revolution`] | (none) |
//! | [`same_offset_revolution`] | (none) |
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
//! The bound of how far apart two meridians' tangents are ([`directions_apart`]), which an offset
//! multiplies by its distance, counts the rounding of the Bézier spans (sized by the whole net), of their halvings and of
//! every step after ([`Coefficients`]), and rounds up. It is of the two meridians as they come,
//! already mapped into one half-plane: the mapping's rounding is not in it, as it is not in the
//! comparison of their nets beside it.
//!
//! Deviations: not upstream. One function calls itself: [`directions_apart`] asks each half of a
//! span that turns too far, at most [`DIRECTION_HALVINGS`] (8) halvings deep, so at most 511 calls a
//! span; where that finds no bound it gives none, and the two offsets are taken as two surfaces.

use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::extent3d::Extent3d;
use crate::math::det;
use crate::nurbs::math::gamma;
use crate::offset::construction::sheets::turn_tolerance;
use crate::surface::face_surface::spline_record;
use crate::surface::procedural_blend::convert::surface_of;
use crate::surface::procedural_blend::record::{NurbsSurfaceRecord, OffsetDefinitionRecord};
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

/// Whether every point of either plane inside `region` surely lies within `tol` of the other
/// (module notes).
fn planes_agree(a: (Vec3, Vec3), b: (Vec3, Vec3), tol: f64, region: &Extent3d) -> bool {
    // the farthest the points of `on` inside the box lie from `from`, with its rounding
    let within = |from: (Vec3, Vec3), on: (Vec3, Vec3)| {
        let ((p, n), (q, m)) = (from, on);
        region.corners().iter().all(|&c| {
            let (to_p, to_q) = (c - p, c - q);
            let gap = (to_p.dot(n) - to_q.dot(m) * m.dot(n)).abs();
            gap + gamma(27) * (to_p.length() + to_q.length()) <= tol
        })
    };
    within(a, b) && within(b, a)
}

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
    one_revolution(a, a_out, b, b_out, tol, None)
}

/// An offset two surfaces of revolution are moved by together ([`one_revolution`]).
#[derive(Clone, Copy)]
struct Moved {
    /// How far each point moves along the normal.
    distance: f64,
    /// How far apart the turn of the normals may leave the two offsets.
    room: f64,
}

/// [`same_revolution`], and with `moved` also whether the two surfaces' offsets stay together:
/// the distance times how far apart the unit normals are at one place of the two, the turn of the
/// axes with that of the meridians ([`meridian_normals_apart`]), is within its room. That compares the
/// meridians parameter by parameter, so with `moved` their control nets must agree
/// ([`same_meridian_control_net`]): two that only trace one curve are not taken for one.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
fn one_revolution(
    a: &crate::eval::Surface,
    a_out: bool,
    b: &crate::eval::Surface,
    b_out: bool,
    tol: f64,
    moved: Option<Moved>,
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

    let one_net = same_meridian_control_net(&ca_rec, &cb_rec, want_same_dir, meridian_tol);
    if let Some(Moved { distance, room }) = moved {
        let apart = one_net
            .then(|| meridian_normals_apart(&ca_rec, &cb_rec, want_same_dir))
            .flatten();
        // (a normal is a turn of the meridian's about the axis, so an axis turned by an angle
        // turns it, and the plane it is in, by no more than that angle each)
        return Ok(apart.is_some_and(|meridians| {
            let axes = 2.0 * (axis_a - axis_b_aligned).length();
            distance.abs() * (meridians + axes) <= room
        }));
    }
    if one_net {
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

/// Whether two certified offset sheets, given by their definitions `a` and `b`, are one surface
/// with the same outward side: the one surface of revolution ([`same_revolution`]) moved by the
/// one distance to the one side. `a_out` and `b_out` say whether the outward normal of the face
/// on each sheet is its net's own.
///
/// The definitions answer it, not the nets. A turned base's net is its circles raised to degree 3
/// ([`crate::offset::construction::sheets`]), so [`same_revolution`], which reads circles of
/// degree 2, takes it for no revolution, and a net lies only within its certificate's bound of
/// the offset.
///
/// `tol` bounds how far apart the two offsets are, up to rounding: what the distances differ by,
/// how far apart the bases are, and the distance times how far apart their unit normals are at one
/// place, which a bound on the bases alone does not hold ([`Moved`]). The bases are held to a tighter bound than what is
/// left of `tol`: how near a base's own control points must be to its profile's turn for the
/// offset's construction to take it as turned (`turn_tolerance`). Halves of one turned face agree
/// to rounding; two faces that only look alike don't, and stay two. So do two bases whose
/// meridians are one curve on different control nets: their normals are not compared.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] when `tol` is negative or not finite; those of making the bases'
/// surfaces and of [`same_revolution`].
#[allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing guards
pub fn same_offset_revolution(
    a: &OffsetDefinitionRecord,
    a_out: bool,
    b: &OffsetDefinitionRecord,
    b_out: bool,
    tol: f64,
) -> Result<bool> {
    if !(tol.is_finite() && tol >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "tolerance must be finite and non-negative",
        ));
    }
    // Whether the outward side is the base's own normal's, and the distance towards it. The
    // net's normal is its base's, turned over by a map that reverses one direction or swaps them.
    let outward = |d: &OffsetDefinitionRecord, out: bool| {
        let [bu, bv] = d.map.b;
        let turned_over = ((bu < 0.0) != (bv < 0.0)) != d.map.swapped;
        let out = out != turned_over;
        (out, if out { d.distance } else { -d.distance })
    };
    let ((a_out, a_distance), (b_out, b_distance)) = (outward(a, a_out), outward(b, b_out));
    let apart = (a_distance - b_distance).abs();
    if !(apart <= tol) {
        return Ok(false);
    }
    let base = |d: &OffsetDefinitionRecord| spline_record(&surface_of(&d.base)?);
    let near = base_tolerance(&a.base)
        .max(base_tolerance(&b.base))
        .min(0.5 * (tol - apart));
    let moved = Moved {
        distance: a_distance.abs().max(b_distance.abs()),
        room: tol - apart - near,
    };
    one_revolution(&base(a)?, a_out, &base(b)?, b_out, near, Some(moved))
}

/// `turn_tolerance` for the control net of a turned base: its points' largest coordinate and
/// how far they reach from the first of them.
fn base_tolerance(net: &NurbsSurfaceRecord) -> f64 {
    let mut first = None;
    let (mut extent, mut size) = (0.0_f64, 0.0_f64);
    for (i, &[x, y, z]) in net.points.iter().enumerate() {
        let w = net.weights.as_ref().and_then(|w| w.get(i)).unwrap_or(&1.0);
        let p = Vec3::new(x / w, y / w, z / w);
        extent = extent.max((p - *first.get_or_insert(p)).length());
        size = size.max(p.max_dimension());
    }
    turn_tolerance(extent, size)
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

/// How often [`directions_apart`] halves a span before it gives up on a direction of its own.
const DIRECTION_HALVINGS: u32 = 8;

/// How far apart, at most, the unit tangents of two meridians are at one place of
/// the two, span by span on their Bézier forms, `b` run backwards where they run against each other: so their
/// unit normals in the half-plane too. For meridians whose control nets agree
/// ([`same_meridian_control_net`]), whose spans then answer to each other. `None` where there is no
/// bound: the spans don't pair up, or a tangent vanishes.
fn meridian_normals_apart(
    a: &crate::eval::Curve,
    b: &crate::eval::Curve,
    same_dir: bool,
) -> Option<f64> {
    let ((spans_a, rounded_a), (mut spans_b, rounded_b)) =
        (homogeneous_spans(a)?, homogeneous_spans(b)?);
    let rounded = [rounded_a, rounded_b];
    if !same_dir {
        spans_b.reverse();
        for span in &mut spans_b {
            span.reverse();
        }
    }
    if spans_a.len() != spans_b.len() {
        return None;
    }
    let mut most = 0.0_f64;
    for (x, y) in spans_a.iter().zip(&spans_b) {
        if x.len() != y.len() {
            return None;
        }
        most = most.max(directions_apart(x, y, rounded, DIRECTION_HALVINGS)?);
    }
    Some(most)
}

/// How the coordinates of a homogeneous span were rounded on the way from the net it was made of:
/// `times` over, and by no more each time than a rounding of the net's largest, since each step is a mean of what
/// was there. A finished span can be much smaller than the net it came from, so the sizes are the net's.
#[derive(Clone, Copy)]
struct Rounded {
    times: usize,
    /// The length of the net's largest coordinates.
    far: f64,
    /// The net's largest weight.
    weight: f64,
}

impl Rounded {
    fn of(net: &[[f64; 4]], times: usize) -> Self {
        let [x, y, z, weight] = net.iter().fold([0.0_f64; 4], |[x, y, z, w], p| {
            let [a, b, c, d] = p.map(f64::abs);
            [x.max(a), y.max(b), z.max(c), w.max(d)]
        });
        Self {
            times,
            far: Vec3::new(x, y, z).length(),
            weight,
        }
    }

    /// Rounded `times` more.
    fn and(self, times: usize) -> Self {
        Self {
            times: self.times + times,
            ..self
        }
    }
}

/// The Bézier spans of a line or a spline, homogeneous, and how their coordinates were rounded: not at all
/// where the net is one span as it stands. Else a span's control is made by at most `degree` insertions at each of the
/// at most `degree + 1` knots inside the support of a control of that span, and an insertion is a mean of
/// two controls whose shares (two differences and a quotient), products and sum round 5 times.
#[allow(clippy::type_complexity)] // spans of controls, and their rounding
fn homogeneous_spans(c: &crate::eval::Curve) -> Option<(Vec<Vec<[f64; 4]>>, Rounded)> {
    use crate::curve::spline_projection::bezier_spans;
    use crate::eval::Curve as RecordCurve;
    let on = |&[x, y, z]: &[f64; 3]| [x, y, z, 1.0];
    let spans = |knots: &[f64], points: &[[f64; 4]]| {
        let degree = knots.len().checked_sub(points.len() + 1)?;
        let (first, last) = knots.split_at_checked(degree + 1)?;
        let one = |ks: &[f64]| ks.windows(2).all(|k| matches!(k, [s, t] if s == t));
        let whole = last.len() == degree + 1 && one(first) && one(last);
        let times = if whole { 0 } else { 5 * degree * (degree + 1) };
        let rounded = Rounded::of(points, times);
        Some((bezier_spans(degree, knots, points).ok()?, rounded))
    };
    match c {
        RecordCurve::Line { start, end } => {
            let span = vec![on(start), on(end)];
            let rounded = Rounded::of(&span, 0);
            Some((vec![span], rounded))
        }
        RecordCurve::Spline { knots, points } => {
            spans(knots, &points.iter().map(on).collect::<Vec<_>>())
        }
        RecordCurve::RationalSpline { knots, homogeneous } => spans(knots, homogeneous),
        _ => None,
    }
}

/// A bound of how far apart the unit tangents of the Bézier spans `a` and `b`, of one degree, are at each
/// parameter. The tangent runs along `N = w X' - w' X`, a polynomial whose Bernstein
/// coefficients ([`tangent_coefficients`]) bound it: `N_a` and `N_b`, the latter scaled to the former (a
/// direction has no length), differ by at most their coefficients' largest difference, and `N_a` is no
/// shorter than the least of its coefficients along one direction. Two vectors' units differ by at
/// most twice the vectors' difference over the length of either. Where the coefficients turn too far for a
/// direction, each half is asked, `halvings` times over; `None` where that finds none.
///
/// `rounded` says how the coordinates of each were rounded. The difference is taken with what both
/// spans' coefficients may be off by added, the least length with `N_a`'s taken off; the direction and the
/// scale are any, so their own rounding costs nothing.
fn directions_apart(
    a: &[[f64; 4]],
    b: &[[f64; 4]],
    rounded: [Rounded; 2],
    halvings: u32,
) -> Option<f64> {
    let [rounded_a, rounded_b] = rounded;
    let &[x, y, z, w] = a.first()?;
    let about = Vec3::new(x / w, y / w, z / w);
    let (na, nb) = (
        tangent_coefficients(a, about, rounded_a),
        tangent_coefficients(b, about, rounded_b),
    );
    let (total_a, total_b) = (na.total(), nb.total());
    if let Ok(along) = total_a.unitize() {
        let least = na
            .at
            .iter()
            .map(|v| v.dot(along))
            .fold(f64::INFINITY, f64::min);
        let (longest, longest_b) = (na.longest(), nb.longest());
        let scale = total_a.length() / total_b.length();
        // `along` is a unit to within `gamma(6)`; a dot product rounds 3 times.
        let sure = least - (na.off + gamma(12) * longest) * (1.0 + gamma(12));
        if sure > 0.0 && scale.is_finite() && (least >= 0.25 * longest || halvings == 0) {
            let gap = na
                .at
                .iter()
                .zip(&nb.at)
                .map(|(p, q)| (*p - *q * scale).length())
                .fold(0.0_f64, f64::max);
            let off = na.off + nb.off * scale + gamma(8) * (longest + longest_b * scale);
            return Some(2.0 * (gap + off) / sure * (1.0 + gamma(12)));
        }
    }
    let deeper = halvings.checked_sub(1)?;
    // Each half is `a.len() - 1` rows of means from its span, a mean one rounding.
    let rounded = rounded.map(|r| r.and(a.len().saturating_sub(1)));
    let ((a0, a1), (b0, b1)) = (halves(a), halves(b));
    Some(
        directions_apart(&a0, &b0, rounded, deeper)?
            .max(directions_apart(&a1, &b1, rounded, deeper)?),
    )
}

/// The Bernstein coefficients of a span's `w X' - w' X` ([`tangent_coefficients`]), and how far at
/// most each may be from the exact one, as a vector.
struct Coefficients {
    at: Vec<Vec3>,
    off: f64,
}

impl Coefficients {
    fn total(&self) -> Vec3 {
        self.at.iter().fold(Vec3::new(0.0, 0.0, 0.0), |s, v| s + *v)
    }

    fn longest(&self) -> f64 {
        self.at.iter().map(|v| v.length()).fold(0.0_f64, f64::max)
    }
}

/// The Bernstein coefficients of `w X' - w' X` of a homogeneous Bézier span, its points taken
/// from `about` (which changes no tangent, and keeps far coordinates from cancelling), up to one
/// positive factor.
///
/// Their rounding, with `W` the span's largest weight: a weight is off by at most `dw`, `gamma(rounded.times)` of the
/// net's largest, a point `x - about w` by `dx`, its coordinates'
/// share and `about dw`, then the product's and the difference's rounding. With `X` the longest such point,
/// a term `(x1 - x0) w - x (w1 - w0)`, at most `3 X W` long, is off by `3 W dx + 4 X dw` for what it is
/// made of, and it rounds 5 times itself. Its share is three binomials of `degree` factors in all
/// `4 degree`, 2 roundings a factor, a product and a quotient; the shares of one coefficient sum to 1; and
/// at most `degree` terms are summed.
fn tangent_coefficients(span: &[[f64; 4]], about: Vec3, rounded: Rounded) -> Coefficients {
    let near: Vec<(Vec3, f64)> = span
        .iter()
        .map(|&[x, y, z, w]| (Vec3::new(x, y, z) - about * w, w))
        .collect();
    let degree = near.len().saturating_sub(1);
    let mut at = vec![Vec3::new(0.0, 0.0, 0.0); 2 * degree];
    for (i, &(x, w)) in near.iter().enumerate() {
        for (j, pair) in near.windows(2).enumerate() {
            let (&[(x0, w0), (x1, w1)], Some(sum)) = (pair, at.get_mut(i + j)) else {
                continue;
            };
            let share =
                binomial(degree, i) * binomial(degree - 1, j) / binomial(2 * degree - 1, i + j);
            *sum += ((x1 - x0) * w - x * (w1 - w0)) * share;
        }
    }
    let weight = near.iter().fold(0.0_f64, |m, (_, w)| m.max(w.abs()));
    let long = near.iter().map(|(x, _)| x.length()).fold(0.0_f64, f64::max);
    let dw = gamma(rounded.times) * rounded.weight;
    let dx = gamma(rounded.times) * rounded.far
        + about.length() * dw
        + gamma(2) * about.length() * weight
        + gamma(1) * long;
    let long = long + dx;
    let off = 3.0 * weight * dx + 4.0 * long * dw + gamma(9 * degree + 8) * 3.0 * long * weight;
    // (its own sums and lengths round up to 32 times)
    let off = off * (1.0 + gamma(32));
    Coefficients { at, off }
}

/// `n` over `k`.
#[allow(clippy::cast_precision_loss)] // a spline's degree
fn binomial(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |c, i| c * (n - i) as f64 / (i + 1) as f64)
}

/// The two halves of a Bézier span (de Casteljau).
fn halves(span: &[[f64; 4]]) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let (mut row, mut first, mut second) = (span.to_vec(), Vec::new(), Vec::new());
    while let (Some(&start), Some(&end)) = (row.first(), row.last()) {
        first.push(start);
        second.push(end);
        row = row
            .iter()
            .zip(row.iter().skip(1))
            .map(|(&[px, py, pz, pw], &[qx, qy, qz, qw])| {
                [
                    0.5 * (px + qx),
                    0.5 * (py + qy),
                    0.5 * (pz + qz),
                    0.5 * (pw + qw),
                ]
            })
            .collect();
    }
    second.reverse();
    (first, second)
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

    /// The offset by `distance` of a quarter of a barrel about z, turned from the quarter
    /// `quarter` on: the profile (20, 0), (`bulge`, 15), (20, 30) in (r, z), the circles along u
    /// as they turn, so the base's normal points away from the axis; `reversed`, with the
    /// profile the other way round, so it points at the axis. The map is the identity.
    fn barrel_offset(
        quarter: usize,
        bulge: f64,
        reversed: bool,
        distance: f64,
    ) -> OffsetDefinitionRecord {
        use crate::surface::procedural_blend::record::ParameterMapRecord;
        let around = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)];
        let ((x0, y0), (x1, y1)) = (around[quarter], around[quarter + 1]);
        let circle = [
            (x0, y0, 1.0),
            (x0 + x1, y0 + y1, core::f64::consts::FRAC_1_SQRT_2),
            (x1, y1, 1.0),
        ];
        let mut profile = [(20.0, 0.0), (bulge, 15.0), (20.0, 30.0)];
        if reversed {
            profile.reverse();
        }
        let (mut points, mut weights) = (Vec::new(), Vec::new());
        for (x, y, w) in circle {
            for (r, z) in profile {
                points.push([r * x * w, r * y * w, z * w]);
                weights.push(w);
            }
        }
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        OffsetDefinitionRecord {
            base: NurbsSurfaceRecord {
                u_degree: 2,
                v_degree: 2,
                u_count: 3,
                v_count: 3,
                u_knots: knots.clone(),
                v_knots: knots,
                points,
                weights: Some(weights),
            },
            distance,
            bound: 1e-6,
            map: ParameterMapRecord {
                a: [0.0, 0.0],
                b: [1.0, 1.0],
                swapped: false,
            },
        }
    }

    /// Two quarters of a barrel, offset by 0.5 away from its axis, are one surface where they
    /// face the same way, however either base or net runs: a base with its profile reversed has
    /// its normal at the axis, so its distance is -0.5 and its outward side its net's other one,
    /// and a net that runs against its base in one direction, or swaps the two, turns its normal
    /// over. Not with another distance, on the other side, or facing the other way.
    ///
    /// Two barrels 5e-4 apart in their middle control point are one surface within 1e-3
    /// ([`same_revolution`]), but their offsets by 100 aren't: at (20, 0) the profile's direction
    /// is (4, 15) against (4.0005, 15), an angle of 15 * 5e-4 / (4² + 15²) = 3.1e-5, which moves
    /// the offset there by 3.1e-3. So the bases must agree to rounding, and these are two.
    #[test]
    fn same_offset_revolution_asks_the_one_base_the_distance_and_the_side() {
        let tol = 1e-3;
        let one = |a: (&OffsetDefinitionRecord, bool), b: (&OffsetDefinitionRecord, bool)| {
            let answer = same_offset_revolution(a.0, a.1, b.0, b.1, tol).unwrap();
            let back = same_offset_revolution(b.0, b.1, a.0, a.1, tol).unwrap();
            assert_eq!(answer, back, "not symmetric");
            answer
        };
        let first = barrel_offset(0, 24.0, false, 0.5);
        let second = barrel_offset(1, 24.0, false, 0.5);
        assert!(one((&first, true), (&first, true)));
        assert!(one((&first, true), (&second, true)));
        assert!(one((&first, false), (&second, false)));
        assert!(!one((&first, true), (&second, false)));

        let reversed = barrel_offset(1, 24.0, true, -0.5);
        assert!(one((&first, true), (&reversed, false)));
        assert!(!one((&first, true), (&reversed, true)));
        let mut backwards = second.clone();
        (backwards.map.a, backwards.map.b) = ([1.0, 0.0], [-1.0, 1.0]);
        let mut swapped = second.clone();
        swapped.map.swapped = true;
        for net in [&backwards, &swapped] {
            assert!(one((&first, true), (net, false)));
            assert!(!one((&first, true), (net, true)));
        }

        for distance in [0.7, -0.5, 0.0] {
            let other = barrel_offset(1, 24.0, false, distance);
            assert!(!one((&first, true), (&other, true)), "{distance}");
        }
        assert!(!one(
            (&first, true),
            (&barrel_offset(1, 24.0, true, 0.5), false)
        ));

        let (near, far) = (
            barrel_offset(0, 24.0, false, 100.0),
            barrel_offset(1, 24.0005, false, 100.0),
        );
        let base =
            |d: &OffsetDefinitionRecord| spline_record(&surface_of(&d.base).unwrap()).unwrap();
        assert!(same_revolution(&base(&near), true, &base(&far), true, tol).unwrap());
        assert!(!one((&near, true), (&far, true)));

        for bad in [-1.0, f64::NAN, f64::INFINITY] {
            assert!(same_offset_revolution(&first, true, &second, true, bad).is_err());
        }
    }

    /// The normals' turn counts times the distance. Two barrels over one quarter, their middle
    /// control points 1e-8 apart, are 5e-9 apart: one revolution, nearer than the 4e-8 the offset's
    /// construction takes a base as turned by. At (20, 0) their profiles' directions, (4, 15) and
    /// (4 + 1e-8, 15), are 15 * 1e-8 / (4² + 15²) = 6.2e-10 apart, so their offsets by 10 000 are 6.2e-6
    /// apart, past a tolerance of 1e-6: two surfaces. The offsets by 0.5 are one, and so are the offsets by
    /// 10 000 of two barrels that are the same, over one quarter or over two.
    #[test]
    fn same_offset_revolution_counts_the_normals_turn_times_the_distance() {
        let tol = 1e-6;
        let bulged = 24.0 + 1e-8;
        let one = |a: &OffsetDefinitionRecord, b: &OffsetDefinitionRecord| {
            let answer = same_offset_revolution(a, true, b, true, tol).unwrap();
            assert_eq!(
                answer,
                same_offset_revolution(b, true, a, true, tol).unwrap()
            );
            answer
        };
        for (distance, stay) in [(10_000.0, false), (0.5, true)] {
            let barrel = barrel_offset(0, 24.0, false, distance);
            let other = barrel_offset(0, bulged, false, distance);
            let base =
                |d: &OffsetDefinitionRecord| spline_record(&surface_of(&d.base).unwrap()).unwrap();
            let near = base_tolerance(&barrel.base);
            assert!(near < 0.5 * tol, "{near}");
            assert!(same_revolution(&base(&barrel), true, &base(&other), true, near).unwrap());
            assert_eq!(one(&barrel, &other), stay, "{distance}");
            for quarter in [0, 1] {
                let same = barrel_offset(quarter, 24.0, false, distance);
                assert!(one(&barrel, &same), "{distance}, quarter {quarter}");
            }
        }
    }

    /// The bound counts its rounding. Two lines of one length 30 at 1e9, in homogeneous coordinates: one
    /// starts at `r = 1e9`, the other, of weight `w = 1 + 2^-52` there, at `r w` rounded over `w`. That is
    /// `r` to the last place but not exactly, so their exact directions differ, by the start's distance
    /// from `r` over 30. The computed coefficients are the same, and a bound that takes them as
    /// they come is 0.
    #[test]
    fn directions_apart_counts_its_rounding() {
        let r = 1e9;
        let w = 1.0 + f64::EPSILON;
        let end = [r, 0.0, 30.0, 1.0];
        let (a, b) = ([[r, 0.0, 0.0, 1.0], end], [[r * w, 0.0, 0.0, w], end]);
        // r w is r + 1e9 2^-52 exactly; what its rounding changes is the start's distance from r, times w.
        // (the difference of two neighbours below is exact)
        let apart = (r * f64::EPSILON - (r * w - r)).abs() / 30.0;
        assert!(apart > 5.4e-10, "{apart}");
        let (ra, rb) = (Rounded::of(&a, 0), Rounded::of(&b, 0));
        let bound = directions_apart(&a, &b, [ra, rb], DIRECTION_HALVINGS).unwrap();
        assert!(bound >= apart && bound < 1e-6, "{bound}, {apart}");
        let back = directions_apart(&b, &a, [rb, ra], DIRECTION_HALVINGS).unwrap();
        assert!(back >= apart && back < 1e-6, "{back}, {apart}");
    }

    /// A span's rounding is that of the net it was made of. This net starts at 1e6 and its last span
    /// is (11, 12.5), (10, 15), (11, 20): the bound against itself is that of 30 roundings at 1e6, near 1e-8,
    /// where the span's own size gives near 1e-12.
    #[test]
    fn a_spans_rounding_is_sized_by_its_whole_net() {
        let points = vec![
            [1e6, 0.0, 0.0],
            [10.0, 0.0, 5.0],
            [12.0, 0.0, 10.0],
            [10.0, 0.0, 15.0],
            [11.0, 0.0, 20.0],
        ];
        let knots = vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0];
        let curve = crate::eval::Curve::Spline { knots, points };
        let (spans, rounded) = homogeneous_spans(&curve).unwrap();
        let last = spans.last().unwrap();
        assert_eq!((spans.len(), rounded.times), (3, 30));
        let bound = |r: Rounded| directions_apart(last, last, [r; 2], DIRECTION_HALVINGS).unwrap();
        let (net, own) = (bound(rounded), bound(Rounded::of(last, 30)));
        assert!(net > 1e-9 && net < 1e-6 && own < 1e-11, "{net}, {own}");
    }

    /// The bound of the tangents' difference holds what a fine sampling finds, on a rational span
    /// that turns by more than a right angle, and is no more than a few times it; run backwards it is the same,
    /// and a span whose tangent vanishes has none.
    #[test]
    fn meridian_normals_apart_bounds_the_sampled_tangents() {
        use crate::eval::{Curve as RecordCurve, CurveEval};
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let curve = |lift: f64, back: bool| {
            let mut homogeneous = vec![
                [20.0, 0.0, 0.0, 1.0],
                [30.0 * 0.8, 0.0, (5.0 + lift) * 0.8, 0.8],
                [30.0, 0.0, 25.0, 1.0],
                [18.0, 0.0, 28.0, 1.0],
            ];
            if back {
                homogeneous.reverse();
            }
            RecordCurve::RationalSpline {
                knots: knots.clone(),
                homogeneous,
            }
        };
        let (a, b) = (curve(0.0, false), curve(1e-4, false));
        let bound = meridian_normals_apart(&a, &b, true).unwrap();
        let (ea, eb) = (CurveEval::new(&a).unwrap(), CurveEval::new(&b).unwrap());
        let mut seen = 0.0_f64;
        for i in 0..=1000 {
            let t = f64::from(i) / 1000.0;
            let unit = |e: &CurveEval| e.derivs(t).unwrap().1.unitize().unwrap();
            seen = seen.max((unit(&ea) - unit(&eb)).length());
        }
        assert!(seen > 1e-6 && seen <= bound, "{seen} sampled, {bound}");
        assert!(bound <= 20.0 * seen, "{seen} sampled, {bound}");
        let back = meridian_normals_apart(&a, &curve(1e-4, true), false).unwrap();
        assert!((back - bound).abs() <= 1e-9 * bound, "{back}, {bound}");

        let still = RecordCurve::Spline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            points: vec![[20.0, 0.0, 0.0], [20.0, 0.0, 0.0], [20.0, 0.0, 30.0]],
        };
        assert_eq!(meridian_normals_apart(&still, &still, true), None);
    }
}
