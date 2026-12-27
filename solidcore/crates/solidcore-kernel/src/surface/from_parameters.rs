//! A surface made from a record's numbers and a parameter box: the one constructor that
//! turns the plain data of a surface (a plane's origin and axes, a cone's frame, radius and
//! half angle, a spline's knots and points) and the box of its parameters it is wanted over
//! into the kernel's [`Surface`], for every layer that holds records (the conversion of a
//! body's faces, an intersection's tools).
//!
//! Not upstream: SolidCraft's composition (its SSI tool constructors and their record
//! entry), moved into the kernel so the record, conversion and modelling layers compute no
//! geometry (docs/layers.md §1). Every geometric step of it is here: angles from the record's
//! radians to the kernel's degrees, a plane's parameters scaled by its axes' lengths, a
//! cone's apex and its radii `h tan(half angle)` along the axis, the torus's tube angle from
//! its start, and a rational spline's homogeneous points divided by their weights.
//!
//! **Exact classes at bound 0** (owner rule 13564): a plane, cylinder, cone, sphere or torus
//! is made as that analytic kind, and is returned only once its NURBS form is proved to lie
//! on the implicit surface of the record's own numbers ([`lies_on`], to the rounding of
//! checking it), so the kernel's surface is the record's, not one near it. A spline is its
//! own definition.
//!
//! The parametrisation is the kernel's: a plane runs along its axes made unit with unit
//! scales (its parameters the record's times the axes' lengths, its v axis made square to its
//! u where the record's are off square within a placement's tolerance), a revolution in
//! degrees.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::error::surface::SurfaceFailure;
use crate::error::{Result, SolidError};
use crate::eval::{Frame, Surface as Record};
use crate::geom::axis2_placement::{axes_are_orthonormal, Axis2Placement};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Vec2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::EFF_ZERO;
use crate::nurbs::b_spline_curve::KnotType;
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData};
use crate::nurbs::math::gamma;
use crate::nurbs::math::{CPoint, NOW};
use crate::surface::cone::Cone;
use crate::surface::implicit::{lies_on, Implicit};
use crate::surface::plane::Plane;
use crate::surface::sphere::{Sphere, SphereOptions};
use crate::surface::surface::Surface;
use crate::surface::torus::{Torus, TorusOptions};

const OP: &str = "surface::from_parameters::from_parameters";

/// The surface the record's numbers `record` describe, over the box `domain`
/// (`[[u0, u1], [v0, v1]]` in the record's parameters: radians for angles), and that box in
/// the kernel's parameters (the face's uv domain). A spline's parameters are the kernel's:
/// the surface is its whole knot domain and the box is returned as given.
///
/// - **Plane:** the kernel's plane with unit axes along the record's, unit scales, over the
///   box scaled by the axes' lengths. The kernel's plane cannot hold a skew
///   parametrisation: axes off square by no more than its placement keeps (10⁻¹²) are read
///   with the v axis made square to the u axis, the normal and point set kept; axes further
///   off (a sheared part's) are the plane's bilinear spline over the box, at the record's own
///   parameters.
/// - **Cylinder:** about the frame's z through the origin moved by `v0` along it, over the
///   angles in degrees and the height `v1 - v0`.
/// - **Cone:** from its apex (where the radius is 0, `-radius_at_origin / tan` along z),
///   between the heights from it `v0 - apex` and `v1 - apex`, radii `h tan`, over the angles
///   in degrees. The record's cone runs through its apex into the other nappe (its radius
///   goes negative past it); the kernel's is one nappe, so a box reaching past the apex
///   (beyond the rounding of finding it) is refused, never clipped.
/// - **Sphere, torus:** over the angles in degrees, the torus's tube angle from its start.
///
/// # Errors
///
/// `InvalidInput` for numbers not finite, axes of no length or not square (a frame's; a plane's
/// may be skew, read as above, but not parallel), a box not increasing,
/// a cone of half angle not in `(0, pi/2)` or with its box past the apex, or a result whose
/// NURBS form is not proved on the record's surface; `Unsupported` for a ball patch (its label
/// has no parameters: its face's NURBS form is the surface) and a placed revolution; those of the kind's constructor and of [`lies_on`].
pub fn from_parameters(
    k: &Kernel,
    record: &Record,
    domain: [[f64; 2]; 2],
) -> Result<(Surface, Extent2d)> {
    let [u, v] = domain;
    // a plane a hair off square is read as its record squared, here and in every check below
    let squared = square_record_plane(record);
    let record = squared.as_ref().unwrap_or(record);
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let finite = |xs: &[f64]| xs.iter().all(|x| x.is_finite());
    let analytic = !matches!(
        record,
        Record::Spline { .. } | Record::RationalSpline { .. }
    );
    if analytic && !(finite(&[u[0], u[1], v[0], v[1]]) && u[0] < u[1] && v[0] < v[1]) {
        return Err(bad("the box is not finite and increasing"));
    }
    let deg = |r: [f64; 2]| [r[0].to_degrees(), r[1].to_degrees()];
    // at most a turn, to the rounding of the difference
    let turn = |r: [f64; 2], what: &'static str| {
        let rounding = gamma(2) * (r[0].abs() + r[1].abs()).max(core::f64::consts::TAU);
        if r[1] - r[0] - core::f64::consts::TAU > rounding {
            Err(bad(what))
        } else {
            Ok(())
        }
    };
    // the record's parameters to the kernel's STEP ones, by kind
    let step_of: Box<dyn Fn([f64; 2]) -> [f64; 2]>;
    let p3 = |a: [f64; 3]| Point3::new(a[0], a[1], a[2]);
    // a plane parametrised skew (a sheared part's): the kernel's plane holds no skew
    // parametrisation, so the face is its bilinear spline over the box, the same points at the
    // same parameters (SMLib's import reads such a face so too)
    if let Some((o, du, dv)) = skew_plane(record) {
        if !(finite(&[u[0], u[1], v[0], v[1]]) && u[0] < u[1] && v[0] < v[1]) {
            return Err(bad("the box is not finite and increasing"));
        }
        let at = |s: f64, t: f64| {
            let p = o + du * s + dv * t;
            [p.x, p.y, p.z, 1.0]
        };
        // the net spans the box grown by an eighth of its width on each side: a face's pcurves
        // may run a hair past its box (by its edges' tolerance), and a reader clamps a point
        // past the net to its edge, off the plane continued; the plane is exact anywhere, so
        // the larger net is the same surface, and the face's domain stays the box
        let grown = |r: [f64; 2]| {
            let pad = 0.125 * (r[1] - r[0]);
            [r[0] - pad, r[1] + pad]
        };
        let (nu, nv) = (grown(u), grown(v));
        let rows = vec![
            vec![at(nu[0], nv[0]), at(nu[0], nv[1])],
            vec![at(nu[1], nv[0]), at(nu[1], nv[1])],
        ];
        let s = spline(
            &[nu[0], nu[0], nu[1], nu[1]],
            &[nv[0], nv[0], nv[1], nv[1]],
            &rows,
            false,
        )?;
        return Ok((s, given(u, v)));
    }
    let (surface, implicit) = match record {
        Record::Plane {
            origin,
            u_axis,
            v_axis,
        } => {
            let (sf, i, [la, lb]) = plane(p3(*origin), p3(*u_axis), p3(*v_axis), u, v)?;
            step_of = Box::new(move |[a, b]| [a * la, b * lb]);
            (sf, i)
        }
        Record::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let o = p3(*origin);
            let (sf, i, [la, lb]) = plane(o, p3(*u_point) - o, p3(*v_point) - o, u, v)?;
            step_of = Box::new(move |[a, b]| [a * la, b * lb]);
            (sf, i)
        }
        Record::Cylinder { frame, radius } => {
            let (fo, fx, fy, z) = axes(frame)?;
            if !(radius.is_finite() && *radius > 0.0) {
                return Err(bad("the radius is not finite and positive"));
            }
            turn(u, "the sweep is over a turn")?;
            let v0 = v[0];
            step_of = Box::new(move |[a, b]| [a.to_degrees(), b - v0]);
            let a = deg(u);
            let o = fo + z * v[0];
            let c = Cone::new_cylinder_bounded(
                o,
                fx,
                fy,
                *radius,
                a[0],
                a[1],
                v[1] - v[0],
                false,
                false,
                false,
            );
            let i = Implicit::Cone {
                origin: fo,
                axis: z,
                radius: *radius,
                tan_angle: 0.0,
            };
            (Surface::from(c), i)
        }
        Record::Cone {
            frame,
            radius_at_origin,
            half_angle,
        } => {
            let (fo, fx, fy, z) = axes(frame)?;
            if !(finite(&[*radius_at_origin, *half_angle])
                && *half_angle > 0.0
                && *half_angle < core::f64::consts::FRAC_PI_2)
            {
                return Err(bad("the half angle is not in (0, pi/2)"));
            }
            turn(u, "the sweep is over a turn")?;
            let t = det::tan(*half_angle);
            // the apex where the radius is 0, heights from it along z. The record's cone runs
            // through it (its radius goes negative past it, the other nappe); the kernel's is
            // one nappe, so a box reaching past the apex (beyond the rounding of finding it)
            // is refused, never clipped
            let at = -radius_at_origin / t;
            let rounding = gamma(4) * (at.abs() + v[0].abs());
            if v[0] - at < -rounding {
                return Err(bad("the box reaches past the cone's apex"));
            }
            let (h0, h1) = ((v[0] - at).max(0.0), v[1] - at);
            if h1 <= h0 {
                return Err(bad("the box has no height above the apex"));
            }
            let v0 = v[0];
            step_of = Box::new(move |[a, b]| [a.to_degrees(), b - v0]);
            let apex = fo + z * at;
            let pl = Axis2Placement::new(apex + z * h0, fx, fy);
            let mut c = Cone::create_canonical(k, &pl, h0 * t, h1 * t, h1 - h0, false, false)?;
            let a = deg(u);
            // the sweep as asked, a full turn included: its seam where the record's is
            c.adjust_step_uv_domain(k, &Extent2d::from_bounds(a[0], 0.0, a[1], h1 - h0))?;
            let i = Implicit::Cone {
                origin: fo,
                axis: z,
                radius: *radius_at_origin,
                tan_angle: t,
            };
            (Surface::from(c), i)
        }
        Record::Sphere { frame, radius } => {
            let (fo, fx, fy, _) = axes(frame)?;
            turn(u, "the sweep is over a turn")?;
            let pole = core::f64::consts::FRAC_PI_2;
            let rounding = gamma(2) * pole;
            if v[0] < -pole - rounding || v[1] > pole + rounding {
                return Err(bad("the latitude is past a pole"));
            }
            step_of = Box::new(|[a, b]| [a.to_degrees(), b.to_degrees()]);
            let (a, b) = (deg(u), deg(v));
            let anal = Extent2d::from_bounds(a[0], b[0], a[1], b[1]);
            let opts = SphereOptions {
                swap_uv: false,
                inside_out: false,
                circle_nurb: None,
            };
            let s = Sphere::new(k, fo, fx, fy, anal, *radius, opts)?;
            let i = Implicit::Sphere {
                centre: fo,
                radius: *radius,
            };
            (Surface::from(s), i)
        }
        Record::Torus {
            frame,
            major_radius,
            minor_radius,
            tube_start,
        } => {
            let (fo, fx, fy, z) = axes(frame)?;
            turn(u, "the sweep is over a turn")?;
            turn(v, "the tube angle is over a turn")?;
            let ts = *tube_start;
            step_of = Box::new(move |[a, b]| [a.to_degrees(), (b + ts).to_degrees()]);
            let (a, b) = (deg(u), deg([v[0] + tube_start, v[1] + tube_start]));
            let anal = Extent2d::from_bounds(a[0], b[0], a[1], b[1]);
            let t = Torus::new(
                k,
                fo,
                fx,
                fy,
                anal,
                *major_radius,
                *minor_radius,
                TorusOptions::default(),
            )?;
            let i = Implicit::Torus {
                centre: fo,
                axis: z,
                major: *major_radius,
                minor: *minor_radius,
            };
            (Surface::from(t), i)
        }
        Record::Spline {
            u_knots,
            v_knots,
            points,
        } => {
            let rows: Vec<Vec<[f64; 4]>> = points
                .iter()
                .map(|r| r.iter().map(|&[x, y, z]| [x, y, z, 1.0]).collect())
                .collect();
            let s = spline(u_knots, v_knots, &rows, false)?;
            in_knots(u, u_knots)?;
            in_knots(v, v_knots)?;
            return Ok((s, given(u, v)));
        }
        Record::RationalSpline {
            u_knots,
            v_knots,
            homogeneous,
        } => {
            let s = spline(u_knots, v_knots, homogeneous, true)?;
            in_knots(u, u_knots)?;
            in_knots(v, v_knots)?;
            return Ok((s, given(u, v)));
        }
        Record::BallPatch { .. } | Record::PlacedRevolution { .. } => {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "a ball patch or placed revolution is made from its face's form",
            });
        }
    };
    let form = crate::blend::fillet_section::station::as_b_spline(k, &surface)?
        .ok_or_else(|| bad("the surface has no NURBS form"))?;
    if !lies_on(&form, &implicit)? {
        return Err(bad("the surface is off the record's numbers"));
    }
    // the domain: the kernel's STEP box is the record box's image
    let [a0, b0] = step_of([u[0], v[0]]);
    let [a1, b1] = step_of([u[1], v[1]]);
    let got = surface.step_uv_domain_with_nurb(k)?;
    let near = |x: f64, y: f64| (x - y).abs() <= gamma(8) * (x.abs() + y.abs());
    let (lo, hi) = (got.min(), got.max());
    if !(near(lo.x, a0.min(a1))
        && near(hi.x, a0.max(a1))
        && near(lo.y, b0.min(b1))
        && near(hi.y, b0.max(b1)))
    {
        return Err(bad("the kernel's domain is not the record's box"));
    }
    // the parametrisation: the record's points are the kernel's at the mapped parameters,
    // at the box's corners, its sides' middles and its middle
    evaluates_as_record(k, record, &surface, &form, u, v, &*step_of)?;
    let box_ = surface.natural_uv_domain_with_nurb(k)?;
    Ok((surface, box_))
}

/// The record's evaluator against the kernel's surface at the parameters `step_of` maps the
/// record's to (STEP, then the kernel's NURBS), on a 3 x 3 grid of `u x v` (its corners
/// included). The two agree within the rounding of evaluating them: the kernel's de Boor
/// evaluation of its form (`16 (p + q + 2)` operations on the net, as
/// [`crate::surface::implicit`]'s form checks) and the record's trigonometry (16 more), times
/// the larger of the net's and the points' size.
fn evaluates_as_record(
    k: &Kernel,
    record: &Record,
    surface: &Surface,
    form: &BSplineSurface,
    u: [f64; 2],
    v: [f64; 2],
    step_of: &dyn Fn([f64; 2]) -> [f64; 2],
) -> Result<()> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let eval =
        crate::eval::SurfaceEval::new(record).map_err(|_| bad("the record does not evaluate"))?;
    let net = form
        .gw_nurb()
        .ok_or_else(|| {
            SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the B-spline form has no NURB, though `lies_on` read the same form's NURB before this check and returned an error without it",
                },
            )
        })?;
    let (p, q) = net.degrees();
    let size = net.rows().flatten().fold(0.0_f64, |m, c| {
        let w = if c.w == NOW { 1.0 } else { c.w };
        m.max((c.x / w).abs())
            .max((c.y / w).abs())
            .max((c.z / w).abs())
    });
    let g = gamma(32 * (p + q + 3));
    for s in [0.0, 0.5, 1.0] {
        for t in [0.0, 0.5, 1.0] {
            let ru = u[0] + s * (u[1] - u[0]);
            let rv = v[0] + t * (v[1] - v[0]);
            let want = eval
                .point([ru, rv])
                .ok_or_else(|| bad("the record does not evaluate"))?;
            let [a, b] = step_of([ru, rv]);
            let uv = surface.convert_uv_from_step_to_nurbs(k, Vec2::new(a, b))?;
            let got = surface.evaluate_point(k, uv)?;
            let off = (got - Point3::new(want.x, want.y, want.z)).length();
            if off.is_nan() || off > g * size.max(want.length()) {
                return Err(bad(
                    "the kernel's surface is not the record's at its parameters",
                ));
            }
        }
    }
    Ok(())
}

/// A spline box `r` finite, increasing and within the knot domain of `knots`.
fn in_knots(r: [f64; 2], knots: &[f64]) -> Result<()> {
    let (Some(&a), Some(&b)) = (knots.first(), knots.last()) else {
        return Err(SolidError::invalid_input(OP, "the spline has no knots"));
    };
    if !(r[0].is_finite() && r[1].is_finite() && r[0] < r[1] && r[0] >= a && r[1] <= b) {
        return Err(SolidError::invalid_input(
            OP,
            "the box is not finite, increasing and within the knots",
        ));
    }
    Ok(())
}

/// The box `u x v` as given.
fn given(u: [f64; 2], v: [f64; 2]) -> Extent2d {
    Extent2d::from_bounds(u[0], v[0], u[1], v[1])
}

/// A frame's origin, x, y and z axes, its x and y checked unit and square to rounding.
fn axes(f: &Frame) -> Result<(Point3, Vec3, Vec3, Vec3)> {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let (x, y) = (v(f.x_axis), v(f.y_axis));
    if !axes_are_orthonormal(x, y) {
        return Err(SolidError::invalid_input(
            OP,
            "the frame's axes are not unit and square",
        ));
    }
    Ok((v(f.origin), x, y, x.cross(y)))
}

/// The plane `origin + u du + v dv` over `u x v`: unit axes along `du`, `dv`, unit scales,
/// the box scaled by their lengths ([`axis_scale`]); and its implicit surface.
///
/// The axes must be square to rounding ([`plane_axes_square`]): the kernel's plane cannot
/// hold a skew parametrisation. A `Plane` record a hair off square comes here squared
/// ([`square_record_plane`]).
fn plane(
    origin: Point3,
    du: Vec3,
    dv: Vec3,
    u: [f64; 2],
    v: [f64; 2],
) -> Result<(Surface, Implicit, [f64; 2])> {
    let (a, b) = (du.length(), dv.length());
    if !(a.is_finite() && b.is_finite() && a > 0.0 && b > 0.0) {
        return Err(SolidError::invalid_input(OP, "a plane axis has no length"));
    }
    if !plane_axes_square(du, dv) {
        return Err(SolidError::invalid_input(
            OP,
            "the plane's axes are not square: the kernel's plane cannot hold a skew parametrisation",
        ));
    }
    let (a, b) = (axis_scale(du), axis_scale(dv));
    let dom = Extent2d::from_bounds(u[0] * a, v[0] * b, u[1] * a, v[1] * b);
    let p = Plane::new(origin, du, dv, Vec2::new(1.0, 1.0), &dom);
    // the record's own normal, du x dv made unit
    let n = du.cross(dv);
    let normal = n / n.length();
    Ok((Surface::from(p), Implicit::Plane { origin, normal }, [a, b]))
}

/// Whether a record plane's axes are square to the rounding of their dot product, as
/// [`plane`] requires and the record writes them ([`square_plane_axis`]).
#[must_use]
pub(crate) fn plane_axes_square(du: Vec3, dv: Vec3) -> bool {
    du.dot(dv).abs() <= gamma(3) * du.length() * dv.length()
}

/// A plane record whose axes are neither square nor a hair off it ([`square_record_plane`]
/// squares those): its origin and its two axes, each of some length and not parallel. `None`
/// for any other record, and for axes of no length or parallel (refused as a plane is).
fn skew_plane(record: &Record) -> Option<(Point3, Vec3, Vec3)> {
    let v3 = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let p3 = |a: [f64; 3]| Point3::new(a[0], a[1], a[2]);
    let (o, du, dv) = match record {
        Record::Plane {
            origin,
            u_axis,
            v_axis,
        } => (p3(*origin), v3(*u_axis), v3(*v_axis)),
        Record::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let o = p3(*origin);
            (o, p3(*u_point) - o, p3(*v_point) - o)
        }
        _ => return None,
    };
    let (a, b) = (du.length(), dv.length());
    let finite = a.is_finite() && b.is_finite() && a > 0.0 && b > 0.0;
    let crossing = du.cross(dv).length() > gamma(3) * a * b;
    (finite && crossing && !plane_axes_near_square(du, dv)).then_some((o, du, dv))
}

/// Whether a record plane's axes are off square by no more than the kernel's placement keeps
/// (`SetCanonical` keeps unit axes with `|x·y| ≤ EFF_ZERO`), to the rounding of their dot
/// product: the axes [`square_record_plane`] squares.
#[must_use]
fn plane_axes_near_square(du: Vec3, dv: Vec3) -> bool {
    du.dot(dv).abs() <= (EFF_ZERO + gamma(3)) * du.length() * dv.length()
}

/// A plane's y axis made square to its x: `y` itself when it is square to `x` to the rounding
/// the reader takes ([`plane_axes_square`]), else `y` with its part along `x` taken out and
/// made unit again. A placement keeps axes up to 10⁻¹² off square (`SetCanonical`), and a
/// plane fitted through far corners can be off by 10⁻¹⁴, which the record writes square and
/// reads square (solidcore#3377, [`square_record_plane`]).
/// `None` when two passes do not square it (axes parallel, or NaN); the reader refuses an axis
/// that is not finite on its own.
pub(crate) fn square_plane_axis(x: Vec3, y: Vec3) -> Option<Vec3> {
    let mut y = y;
    for _ in 0..2 {
        if plane_axes_square(x, y) {
            return Some(y);
        }
        let off = y - x * (x.dot(y) / x.length_squared());
        let len = off.length();
        if !(len.is_finite() && len > 0.0) {
            return None;
        }
        y = off / len;
    }
    plane_axes_square(x, y).then_some(y)
}

/// A `Plane` record whose axes are off square, but by no more than the kernel's placement
/// keeps ([`plane_axes_near_square`]; records written before solidcore#3377 carry about
/// 10⁻¹⁴), as the record with its v axis made square to its u ([`square_plane_axis`]) at its
/// own scale: unit where the kernel's placement takes it as unit ([`axis_scale`]), else its
/// length. `None` for every other record, which is read as it is ([`plane`] refuses a plane
/// further off square).
///
/// The plane's origin, u axis, normal and point set stay. A point at the record's `(u, v)`
/// moves along u by at most the skew angle times its distance `|v dv|` from the origin along
/// v, as the writer's squaring moves it ([`crate::surface::face_surface::record_face`]).
fn square_record_plane(record: &Record) -> Option<Record> {
    let Record::Plane {
        origin,
        u_axis,
        v_axis,
    } = record
    else {
        return None;
    };
    let v3 = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    let (du, dv) = (v3(*u_axis), v3(*v_axis));
    if plane_axes_square(du, dv) || !plane_axes_near_square(du, dv) {
        return None;
    }
    let y = square_plane_axis(du, dv)?;
    let y = if axis_scale(dv) == 1.0 {
        y
    } else {
        y * dv.length()
    };
    plane_axes_square(du, y).then_some(Record::Plane {
        origin: *origin,
        u_axis: *u_axis,
        v_axis: [y.x, y.y, y.z],
    })
}

/// How far a plane's parameter runs along its unit axis for a unit of the record's along
/// `axis`: the axis's length, except that an axis unit to the rounding the kernel's placement
/// keeps it as it is (`SetCanonical`) is the placement's axis itself, so the scale is 1 and
/// the record's parameters are the kernel's exactly.
#[must_use]
pub fn axis_scale(axis: Vec3) -> f64 {
    let kept = Axis2Placement::new(Point3::new(0.0, 0.0, 0.0), axis, Vec3::new(0.0, 0.0, 0.0));
    if kept.x_axis() == axis {
        1.0
    } else {
        axis.length()
    }
}

/// The box of a record plane's parameters over `lengths`, ranges of lengths along its axes
/// `u_axis` and `v_axis` made unit: each range divided by its axis's scale ([`axis_scale`]), which
/// [`from_parameters`] multiplies it by again. The axes need not be square to each other. A range
/// along an axis unit to rounding is the box's own, bit for bit; one along an axis of no length is
/// not finite, and [`from_parameters`] refuses it.
#[must_use]
pub fn plane_box_of_lengths(
    u_axis: [f64; 3],
    v_axis: [f64; 3],
    lengths: [[f64; 2]; 2],
) -> [[f64; 2]; 2] {
    let along = |a: [f64; 3], range: [f64; 2]| {
        let scale = axis_scale(Vec3::new(a[0], a[1], a[2]));
        range.map(|r| r / scale)
    };
    let [u, v] = lengths;
    [along(u_axis, u), along(v_axis, v)]
}

/// A spline from its knots and homogeneous rows `(w x, w y, w z, w)` (`w = 1` for a
/// polynomial one), as the kernel's: filled directly when both knot vectors are clamped, else
/// clamped to its domain by the kernel's component constructor.
/// A spline net from its knots and its homogeneous rows `[x, y, z, w]`. A `rational` net keeps its
/// weights; a polynomial one (`rational` false, its rows' `w` 1) is stored without weights, as the
/// record holds it, so its kernel surface is not rational.
fn spline(u: &[f64], v: &[f64], rows: &[Vec<[f64; 4]>], rational: bool) -> Result<Surface> {
    let bad = |reason: &'static str| SolidError::invalid_input(OP, reason);
    let (nu, nv) = (rows.len(), rows.first().map_or(0, Vec::len));
    if nu == 0 || nv == 0 || rows.iter().any(|r| r.len() != nv) {
        return Err(bad("the spline's net is empty or ragged"));
    }
    let p = u
        .len()
        .checked_sub(nu + 1)
        .ok_or_else(|| bad("too few u knots"))?;
    let q = v
        .len()
        .checked_sub(nv + 1)
        .ok_or_else(|| bad("too few v knots"))?;
    if rows.iter().flatten().any(|&[x, y, z, w]| {
        !(x.is_finite() && y.is_finite() && z.is_finite() && w.is_finite() && w > 0.0)
    }) {
        return Err(bad("a point is not finite or a weight not positive"));
    }
    let clamped = |k: &[f64], d: usize| {
        let (Some(a), Some(b)) = (k.first(), k.get(d)) else {
            return false;
        };
        let (Some(c), Some(e)) = (k.last(), k.len().checked_sub(d + 1).and_then(|i| k.get(i)))
        else {
            return false;
        };
        a == b && c == e
    };
    if clamped(u, p) && clamped(v, q) {
        let pw: Vec<Vec<CPoint>> = rows
            .iter()
            .map(|r| {
                r.iter()
                    .map(|&[x, y, z, w]| CPoint::new(x, y, z, if rational { w } else { NOW }))
                    .collect()
            })
            .collect();
        let (r, s) = (u.len() - 1, v.len() - 1); // u.len() > nu + 1 > 1: checked above
        return Ok(Surface::from(BSplineSurface::from_data(
            nu - 1, // nu > 0: checked above
            nv - 1, // nv > 0: checked above
            p,
            q,
            r,
            s,
            &pw,
            u,
            v,
        )?));
    }
    let unique = |k: &[f64]| {
        let (mut values, mut mults): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
        for &x in k {
            match (values.last(), mults.last_mut()) {
                (Some(&last), Some(m)) if last == x => *m += 1,
                _ => {
                    values.push(x);
                    mults.push(1);
                }
            }
        }
        (values, mults)
    };
    let (ku, mu) = unique(u);
    let (kv, mv) = unique(v);
    let pts: Vec<Point3> = rows
        .iter()
        .flatten()
        .map(|&[x, y, z, w]| Point3::new(x / w, y / w, z / w))
        .collect();
    let wts: Vec<f64> = rows.iter().flatten().map(|&[.., w]| w).collect();
    let data = CanonicalSurfaceData {
        u_degree: p,
        v_degree: q,
        control_points: &pts,
        form: BSplineSurfaceForm::Unspecified,
        u_multiplicities: &mu,
        v_multiplicities: &mv,
        u_knots: &ku,
        v_knots: &kv,
        knot_type: KnotType::Unspecified,
        weights: rational.then_some(&wts),
        uv_domain: None,
    };
    Ok(Surface::from(BSplineSurface::create_canonical(&data)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector2d::Point2;
    use crate::surface::implicit::AnalyticSupport;
    use crate::surface::side::BoxSide;
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    fn k() -> Kernel {
        Kernel::default()
    }

    fn frame(o: [f64; 3]) -> Frame {
        Frame {
            origin: o,
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
    }

    fn a(v: Vec3) -> [f64; 3] {
        [v.x, v.y, v.z]
    }

    /// The points at the corners of the surface's natural box.
    fn corners(s: &Surface) -> Vec<Vec3> {
        let k = k();
        let d = s.natural_uv_domain_with_nurb(&k).unwrap();
        let (lo, hi) = (d.min(), d.max());
        [lo, Point2::new(hi.x, lo.y), hi, Point2::new(lo.x, hi.y)]
            .into_iter()
            .map(|uv| s.evaluate_point(&k, uv).unwrap())
            .collect()
    }

    /// Every point of `got` is one of `want`, and every one of `want` is met.
    fn same_set(got: &[Vec3], want: &[[f64; 3]]) {
        let want: Vec<Vec3> = want.iter().map(|w| Vec3::new(w[0], w[1], w[2])).collect();
        let near = |a: &Vec3, set: &[Vec3]| set.iter().any(|b| a.distance(*b) < 1e-12);
        assert!(got.iter().all(|g| near(g, &want)), "{got:?} vs {want:?}");
        assert!(want.iter().all(|w| near(w, got)), "{got:?} vs {want:?}");
    }

    fn make(p: &Record, u: [f64; 2], v: [f64; 2]) -> Result<Surface> {
        from_parameters(&k(), p, [u, v]).map(|(s, _)| s)
    }

    #[test]
    fn a_plane_runs_along_its_axes_made_unit() {
        let p = Record::Plane {
            origin: a(Point3::new(1.0, 2.0, 3.0)),
            u_axis: a(Vec3::new(2.0, 0.0, 0.0)),
            v_axis: a(Vec3::new(0.0, 0.0, 3.0)),
        };
        let s = make(&p, [0.0, 1.0], [-1.0, 1.0]).unwrap();
        let d = s.natural_uv_domain_with_nurb(&k()).unwrap();
        assert_eq!(
            (d.min().x, d.max().x, d.min().y, d.max().y),
            (0.0, 2.0, -3.0, 3.0)
        );
        same_set(
            &corners(&s),
            &[
                [1.0, 2.0, 0.0],
                [3.0, 2.0, 0.0],
                [3.0, 2.0, 6.0],
                [1.0, 2.0, 6.0],
            ],
        );
        let through = Record::PlaneThrough {
            origin: a(Point3::new(1.0, 2.0, 3.0)),
            u_point: a(Point3::new(3.0, 2.0, 3.0)),
            v_point: a(Point3::new(1.0, 2.0, 6.0)),
        };
        same_set(
            &corners(&make(&through, [0.0, 1.0], [-1.0, 1.0]).unwrap()),
            &[
                [1.0, 2.0, 0.0],
                [3.0, 2.0, 0.0],
                [3.0, 2.0, 6.0],
                [1.0, 2.0, 6.0],
            ],
        );
        let skew = Record::Plane {
            origin: a(Point3::ZERO),
            u_axis: a(Vec3::X),
            v_axis: a(Vec3::new(1.0, 1.0, 0.0)),
        };
        skew_reads_as_its_bilinear_spline(&skew, Point3::ZERO, Vec3::X, Vec3::new(1.0, 1.0, 0.0));
    }

    /// A plane parametrised skew is the spline through its box's corners, the point at (u, v)
    /// being `origin + u du + v dv` exactly as the record states it, at the record's own
    /// parameters (the face's pcurves stay as written).
    fn skew_reads_as_its_bilinear_spline(p: &Record, o: Point3, du: Vec3, dv: Vec3) {
        let (u, v) = ([-0.5, 2.0], [0.25, 1.5]);
        let (s, d) = from_parameters(&k(), p, [u, v]).unwrap();
        assert_eq!(
            (d.min().x, d.max().x, d.min().y, d.max().y),
            (u[0], u[1], v[0], v[1])
        );
        assert!(!matches!(
            s.kind_with_nurb(&k()).unwrap(),
            crate::surface::surface::SurfaceKind::Plane(_)
        ));
        for (a, b) in [
            (u[0], v[0]),
            (u[1], v[0]),
            (u[1], v[1]),
            (u[0], v[1]),
            (0.3, 0.9),
            (1.7, 0.4),
            // a pcurve a hair past the box (#27880): the net covers it, the point on the plane
            (u[0] - 1e-6, v[0] - 1e-6),
            (u[1] + 1e-6, v[1] + 1e-6),
        ] {
            let got = s.evaluate_point(&k(), Point2::new(a, b)).unwrap();
            let want = o + du * a + dv * b;
            assert!(
                (got - want).length() < 1e-9,
                "({a}, {b}): {got:?} vs {want:?}"
            );
        }
    }

    /// A plane's box from lengths covers those lengths whatever its axes' own: 3 by 2 from the
    /// origin, along axes a quarter and 8 long, and along skew ones (0, 2, 0) and (0, 3, 4),
    /// the parallelogram to (0, 3, 0) and (0, 1.2, 1.6). Along unit axes it is the lengths.
    #[test]
    fn a_plane_box_of_lengths_covers_them() {
        let lengths = [[0.0, 3.0], [0.0, 2.0]];
        let (y, z) = ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(plane_box_of_lengths(y, z, lengths), lengths);
        let (u_axis, v_axis) = ([0.0, 0.25, 0.0], [0.0, 0.0, 8.0]);
        let at = plane_box_of_lengths(u_axis, v_axis, lengths);
        assert_eq!(at, [[0.0, 12.0], [0.0, 0.25]]);
        let p = Record::Plane {
            origin: [5.0, 0.0, 0.0],
            u_axis,
            v_axis,
        };
        same_set(
            &corners(&make(&p, at[0], at[1]).unwrap()),
            &[
                [5.0, 0.0, 0.0],
                [5.0, 3.0, 0.0],
                [5.0, 3.0, 2.0],
                [5.0, 0.0, 2.0],
            ],
        );
        let (u_axis, v_axis) = ([0.0, 2.0, 0.0], [0.0, 3.0, 4.0]);
        let at = plane_box_of_lengths(u_axis, v_axis, lengths);
        assert_eq!(at, [[0.0, 1.5], [0.0, 0.4]]);
        // no length to measure along: not finite, which `from_parameters` refuses
        let [none, _] = plane_box_of_lengths([0.0; 3], z, lengths);
        assert!(!none[1].is_finite());
    }

    /// A plane saved before its writer squared its axes (solidcore#3377, #21752) is off square
    /// by about 1.36e-14. Up to what the kernel's placement keeps (`SetCanonical`: `EFF_ZERO`)
    /// it reads with its v axis made square to its u, keeping its origin, u axis, normal and
    /// box; further off it is refused.
    #[test]
    fn a_plane_a_hair_off_square_reads_square() {
        use crate::math::EFF_ZERO;
        use crate::surface::surface::SurfaceKind;
        let skewed = |o: Point3, skew: f64, len: f64| Record::Plane {
            origin: a(o),
            u_axis: a(Vec3::X),
            v_axis: a(Vec3::new(skew * len, len, 0.0)),
        };
        let far = Point3::new(10010.0, 9997.58, 10.0);
        for (o, skew, len) in [
            (Point3::ZERO, 1.36e-14, 1.0),
            (Point3::ZERO, 0.5 * EFF_ZERO, 1.0),
            (Point3::ZERO, -0.5 * EFF_ZERO, 3.0),
            (far, 1.36e-14, 1.0),
            (far, -0.5 * EFF_ZERO, 1.0),
            (far, 0.5 * EFF_ZERO, 3.0),
        ] {
            let s = make(&skewed(o, skew, len), [0.0, 2.0], [-1.0, 1.0]).unwrap();
            let SurfaceKind::Plane(p) = s.kind_with_nurb(&k()).unwrap() else {
                panic!("{skew} at {o:?}: not a plane");
            };
            let (origin, x, y) = p.position().canonical();
            assert_eq!((origin, x), (o, Vec3::X), "{skew} at {o:?}");
            assert!(plane_axes_square(x, y), "{skew} at {o:?}: {y:?}");
            // in the plane of the record's axes, on the same side: the normal stays +z
            assert!(y.z == 0.0 && y.y > 0.0, "{skew} at {o:?}: {y:?}");
            // the box keeps the record's scales, to the rounding of the squared axis's length
            let d = s.natural_uv_domain_with_nurb(&k()).unwrap();
            let near = |a: f64, b: f64| (a - b).abs() <= gamma(4) * b.abs();
            assert!(
                (d.min().x, d.max().x) == (0.0, 2.0)
                    && near(d.min().y, -len)
                    && near(d.max().y, len),
                "{skew} at {o:?}: {d:?}"
            );
        }
        // further off, the plane's bilinear spline
        for skew in [2.0 * EFF_ZERO, -1e-9, 1e-6] {
            skew_reads_as_its_bilinear_spline(
                &skewed(far, skew, 1.0),
                far,
                Vec3::X,
                Vec3::new(skew, 1.0, 0.0),
            );
        }
    }

    #[test]
    fn a_cylinder_cone_sphere_and_torus_meet_their_closed_forms() {
        let cyl = Record::Cylinder {
            frame: frame([1.0, 0.0, 0.0]),
            radius: 2.0,
        };
        same_set(
            &corners(&make(&cyl, [0.0, FRAC_PI_2], [1.0, 4.0]).unwrap()),
            &[
                [3.0, 0.0, 1.0],
                [1.0, 2.0, 1.0],
                [1.0, 2.0, 4.0],
                [3.0, 0.0, 4.0],
            ],
        );
        // radius 1 at the origin, 2 at height 3
        let cone = Record::Cone {
            frame: frame([0.0, 0.0, 0.0]),
            radius_at_origin: 1.0,
            half_angle: det::atan(1.0f64 / 3.0),
        };
        same_set(
            &corners(&make(&cone, [0.0, TAU], [0.0, 3.0]).unwrap()),
            &[[1.0, 0.0, 0.0], [2.0, 0.0, 3.0]],
        );
        same_set(
            &corners(&make(&cone, [0.0, FRAC_PI_2], [-1.5, 3.0]).unwrap()),
            &[
                [0.5, 0.0, -1.5],
                [0.0, 0.5, -1.5],
                [0.0, 2.0, 3.0],
                [2.0, 0.0, 3.0],
            ],
        );
        // a box reaching past the apex (at -3) is refused, never clipped: the record's cone
        // runs on into the other nappe, the kernel's is one
        assert!(make(&cone, [0.0, FRAC_PI_2], [-5.0, 0.0]).is_err());
        assert!(make(&cone, [0.0, PI], [-9.0, -4.0]).is_err());
        // from the apex itself: built
        assert!(make(&cone, [0.0, FRAC_PI_2], [-3.0, 0.0]).is_ok());
        let sph = Record::Sphere {
            frame: frame([0.0, 1.0, 0.0]),
            radius: 2.0,
        };
        same_set(
            &corners(&make(&sph, [0.0, FRAC_PI_2], [0.0, FRAC_PI_2]).unwrap()),
            &[[2.0, 1.0, 0.0], [0.0, 3.0, 0.0], [0.0, 1.0, 2.0]],
        );
        let tor = Record::Torus {
            frame: frame([0.0, 0.0, 0.0]),
            major_radius: 5.0,
            minor_radius: 1.0,
            tube_start: 0.0,
        };
        same_set(
            &corners(&make(&tor, [0.0, FRAC_PI_2], [0.0, FRAC_PI_2]).unwrap()),
            &[
                [6.0, 0.0, 0.0],
                [0.0, 6.0, 0.0],
                [0.0, 5.0, 1.0],
                [5.0, 0.0, 1.0],
            ],
        );
    }

    #[test]
    fn a_full_turn_keeps_its_seam_and_more_than_a_turn_is_refused() {
        let cone = Record::Cone {
            frame: frame([0.0, 0.0, 0.0]),
            radius_at_origin: 1.0,
            half_angle: det::atan(1.0f64 / 3.0),
        };
        let cyl = Record::Cylinder {
            frame: frame([0.0, 0.0, 0.0]),
            radius: 2.0,
        };
        for rec in [&cone, &cyl] {
            let s = make(rec, [FRAC_PI_2, FRAC_PI_2 + TAU], [0.0, 3.0]).unwrap();
            let d = s.step_uv_domain_with_nurb(&k()).unwrap();
            assert!(
                (d.min().x - 90.0).abs() < 1e-12 && (d.max().x - 450.0).abs() < 1e-12,
                "{d:?}"
            );
            assert!(make(rec, [0.0, TAU + 1e-9], [0.0, 3.0]).is_err());
        }
        let sph = Record::Sphere {
            frame: frame([0.0, 0.0, 0.0]),
            radius: 2.0,
        };
        assert!(make(&sph, [0.0, TAU + 1e-9], [0.0, 1.0]).is_err());
        assert!(make(&sph, [0.0, 1.0], [0.0, FRAC_PI_2 + 1e-9]).is_err());
    }

    #[test]
    fn interior_points_are_the_records_at_their_parameters() {
        // the cone's middle, off its corners: the record's evaluator against the kernel's
        let cone = Record::Cone {
            frame: frame([1.0, -2.0, 0.5]),
            radius_at_origin: 1.0,
            half_angle: det::atan(1.0f64 / 3.0),
        };
        let (u, v) = ([0.3, 2.0], [-1.0, 2.5]);
        let (s, _) = from_parameters(&k(), &cone, [u, v]).unwrap();
        let e = crate::eval::SurfaceEval::new(&cone).unwrap();
        let (ru, rv) = (1.1, 0.7);
        let want = e.point([ru, rv]).unwrap();
        let uv = s
            .convert_uv_from_step_to_nurbs(&k(), Vec2::new(ru.to_degrees(), rv - v[0]))
            .unwrap();
        let got = s.evaluate_point(&k(), uv).unwrap();
        assert!(got.distance(want) < 1e-12, "{got:?} vs {want:?}");
    }

    #[test]
    fn a_spline_box_outside_its_knots_is_refused() {
        let p = Record::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 2.0, 2.0],
            points: vec![
                vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.5], [1.0, 1.0, 1.0]],
            ],
        };
        assert!(make(&p, [0.0, 1.5], [0.0, 2.0]).is_err());
        assert!(make(&p, [0.5, 0.5], [0.0, 2.0]).is_err());
        assert!(make(&p, [0.0, f64::NAN], [0.0, 2.0]).is_err());
        assert!(make(&p, [0.25, 0.75], [0.5, 2.0]).is_ok());
    }

    #[test]
    fn splines_polynomial_and_rational() {
        let p = Record::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 2.0, 2.0],
            points: vec![
                vec![[0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                vec![[1.0, 0.0, 0.5], [1.0, 1.0, 1.0]],
            ],
        };
        same_set(
            &corners(&make(&p, [0.0, 1.0], [0.0, 2.0]).unwrap()),
            &[
                [0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.5],
                [1.0, 1.0, 1.0],
            ],
        );
        // a quarter circle of radius 2 in u, a line in v
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let r = Record::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![
                vec![[2.0, 0.0, 0.0, 1.0], [2.0, 0.0, 1.0, 1.0]],
                vec![[2.0 * h, 2.0 * h, 0.0, h], [2.0 * h, 2.0 * h, h, h]],
                vec![[0.0, 2.0, 0.0, 1.0], [0.0, 2.0, 1.0, 1.0]],
            ],
        };
        let s = make(&r, [0.0, 1.0], [0.0, 1.0]).unwrap();
        let mid = s.evaluate_point(&k(), Point2::new(0.5, 0.5)).unwrap();
        assert!((det::hypot(mid.x, mid.y) - 2.0).abs() < 1e-14 && (mid.z - 0.5).abs() < 1e-14);
        let bad = Record::RationalSpline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            homogeneous: vec![vec![[0.0; 4]; 2]; 2],
        };
        assert!(make(&bad, [0.0, 0.0], [0.0, 0.0]).is_err());
    }

    #[test]
    fn bad_numbers_are_refused() {
        let skewed = Frame {
            origin: a(Point3::ZERO),
            x_axis: a(Vec3::X),
            y_axis: a(Vec3::new(1e-6, 1.0, 0.0)),
        };
        let cyl = Record::Cylinder {
            frame: skewed,
            radius: 1.0,
        };
        assert!(make(&cyl, [0.0, 1.0], [0.0, 1.0]).is_err());
        let cyl = Record::Cylinder {
            frame: frame([0.0; 3]),
            radius: 1.0,
        };
        assert!(make(&cyl, [1.0, 0.0], [0.0, 1.0]).is_err());
        assert!(make(&cyl, [0.0, f64::NAN], [0.0, 1.0]).is_err());
        let flat = Record::Cone {
            frame: frame([0.0; 3]),
            radius_at_origin: 1.0,
            half_angle: 0.0,
        };
        assert!(make(&flat, [0.0, 1.0], [0.0, 1.0]).is_err());
    }

    // TODO(#2554): once AnalyticSupport::build
    // takes a cone made by Cone::create_canonical, also round-trip the label through it.
    #[test]
    fn a_continued_cone_round_trips_through_its_record() {
        // a cone continued past a side, written as the record's numbers and made again:
        // the same surface, proved on the record's implicit surface
        let k = k();
        let pl = Axis2Placement::new(Vec3::new(1.0, -2.0, 0.5), Vec3::X, Vec3::Y);
        let mut c = Cone::create_canonical(&k, &pl, 1.0, 2.0, 3.0, false, false).unwrap();
        c.adjust_step_uv_domain(&k, &Extent2d::from_bounds(0.0, 0.0, 90.0, 3.0))
            .unwrap();
        let dom = Surface::from(c.clone())
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let grown = Surface::from(c.continued(&k, &dom, BoxSide::VMax, 1.0).unwrap());
        let Some(AnalyticSupport::Cone {
            placement,
            base_radius,
            semi_angle_deg,
        }) = AnalyticSupport::of(&grown)
        else {
            panic!("not a cone");
        };
        let b = grown.step_uv_domain_with_nurb(&k).unwrap();
        let record = Record::Cone {
            frame: Frame {
                origin: a(placement.origin()),
                x_axis: a(placement.x_axis()),
                y_axis: a(placement.y_axis()),
            },
            radius_at_origin: base_radius,
            half_angle: semi_angle_deg.to_radians(),
        };
        let (back, _) = from_parameters(
            &k,
            &record,
            [
                [b.min().x.to_radians(), b.max().x.to_radians()],
                [b.min().y, b.max().y],
            ],
        )
        .unwrap();
        let want: Vec<[f64; 3]> = corners(&grown).iter().map(|p| [p.x, p.y, p.z]).collect();
        same_set(&corners(&back), &want);
        AnalyticSupport::check(&k, &back).unwrap();
    }

    /// The conversion failures keep the operation, status and entity of the bare
    /// `Upstream` statuses they replace (a sample); the reviewed defect is class
    /// `stage_failed`.
    #[test]
    fn typed_surface_failures_keep_their_upstream_answers() {
        use crate::error::surface::SurfaceFailure;
        let samples: [(&'static str, SurfaceFailure, i32); 1] = [(
            OP,
            SurfaceFailure::Defect {
                why: "the B-spline form has no NURB, though `lies_on` read it",
            },
            crate::error::SM_ERR,
        )];
        for (operation, failure, code) in samples {
            let typed = SolidError::surface(operation, failure);
            let before = SolidError::Upstream {
                operation,
                code,
                entity: None,
            };
            assert_eq!(typed.sm_status(), before.sm_status(), "{typed:?}");
            assert_eq!(typed.upstream_status(), Some(code), "{typed:?}");
            assert_eq!(
                typed.kind(),
                crate::error::ErrorKind::StageFailed,
                "{typed:?}"
            );
            assert!(typed.is_defect(), "{typed:?}");
            assert_eq!(typed.operation(), before.operation(), "{typed:?}");
            assert_eq!(typed.entity(), None, "{typed:?}");
            assert_eq!(typed.is_port_failure(), before.is_port_failure());
            assert_eq!(typed.is_status_answer(), before.is_status_answer());
            assert_eq!(typed.surface_failure(), Some(&failure));
        }
    }
}
