//! A face's surface evaluated in the face's own (u, v), the record's: its point, its unit normal,
//! and the point of it nearest a given point, found from a guess. The surface is the face's exact
//! one ([`FaceSurface`]: an analytic surface on its form, a blend by its definition, or its NURBS),
//! so a blend is evaluated on its definition S, not on its net. A round of the exact circle class
//! also has its torus read off its definition ([`circle_round_torus`]).
//!
//! The nearest point is a Newton iteration on the squared distance from the guess, each step the
//! Newton step where the distance's Hessian is positive and the Gauss-Newton step otherwise,
//! clamped to the face's parameter box, at most [`MAX_NEAREST_STEPS`] steps: it stops when a step
//! moves (u, v) by no more than their rounding, or once a step within the square root of the
//! rounding no longer halves the one before (Newton's quadratic steps have reached the noise of
//! the evaluations, which dither (u, v) in their last bits), and is refused (`NotConverged`) past
//! the cap. A step that stops where the Hessian is not positive may sit on a maximum or a saddle
//! of the distance (a point on a cylinder's seam searched from the middle of the face's box, the
//! opposite side of the circle, #30531): there the iteration goes on from the least distance along
//! the Hessian's direction of negative curvature ([`leave_saddle_along`]), and stops there when
//! that direction gives no fall.
//! Nothing is sampled but that line's search, and the steps are a function of the inputs alone.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion.

use crate::blend::fillet_exact::class::{class_surface, classify_supports};
use crate::error::{Result, SolidError};
use crate::geom::vector2d::Point2;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::nurbs::b_spline_surface_n_lib::EvaluateFlags;
use crate::surface::face_surface::FaceSurface;
use crate::surface::implicit::{ClassSurface, Implicit};
use crate::surface::procedural_blend::exact::ExactClass;
use crate::surface::procedural_blend::BlendRef;
use crate::surface::surface_point_solve::p3::{leave_saddle_along, SaddlePartials};

const OP_NORMAL: &str = "surface::face_evaluation::normal";
const OP_CURVATURES: &str = "surface::face_evaluation::principal_curvatures";
const OP_NEAREST: &str = "surface::face_evaluation::nearest";
const OP_TORUS: &str = "surface::face_evaluation::circle_round_torus";

/// The most Newton steps [`nearest`] takes.
pub const MAX_NEAREST_STEPS: u32 = 64;

/// The point of a face's surface nearest a given point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nearest {
    /// Its (u, v), the face's (the record's).
    pub uv: [f64; 2],
    /// The point.
    pub point: Point3,
    /// Its distance from the given point.
    pub distance: f64,
    /// The Newton steps taken.
    pub steps: u32,
}

/// The torus a round of the exact circle class is, from its definition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RoundTorus {
    /// Its centre.
    pub centre: Point3,
    /// Its unit axis.
    pub axis: Vec3,
    /// The major radius: the circle the ball's centre runs on.
    pub major: f64,
    /// The minor radius: the ball's.
    pub minor: f64,
}

/// The kernel's (u, v) of the face's: `[su u, sv v]` ([`FaceSurface::scale`]).
fn kernel_uv(f: &FaceSurface, uv: [f64; 2]) -> Point2 {
    Point2::new(f.scale[0] * uv[0], f.scale[1] * uv[1])
}

/// The partial `d[i][j]` of an evaluation.
fn partial(d: &[Vec<Vec3>], i: usize, j: usize, op: &'static str) -> Result<Vec3> {
    d.get(i)
        .and_then(|row| row.get(j))
        .copied()
        .ok_or_else(|| SolidError::invalid_input(op, "a short evaluation"))
}

/// The face's parameter box in its own (u, v), `[[u0, u1], [v0, v1]]`: the kernel's over the
/// scales.
#[must_use]
pub fn face_domain(f: &FaceSurface) -> [[f64; 2]; 2] {
    let d = &f.uv_domain;
    let side = |a: f64, b: f64, s: f64| {
        let (a, b) = (a / s, b / s);
        [a.min(b), a.max(b)]
    };
    [
        side(d.u_min(), d.u_max(), f.scale[0]),
        side(d.v_min(), d.v_max(), f.scale[1]),
    ]
}

/// The point of the face's surface at its (u, v).
///
/// # Errors
///
/// Those of the surface's evaluation.
pub fn point(k: &Kernel, f: &FaceSurface, uv: [f64; 2]) -> Result<Point3> {
    f.surface.evaluate_point(k, kernel_uv(f, uv))
}

/// The point [`principal_curvatures`] reads at the face's (u, v): [`point`], but for an offset
/// sheet the point of its definition `S + d n`, which its net only comes within a distance of.
///
/// # Errors
///
/// Those of the evaluation.
pub fn curvature_point(k: &Kernel, f: &FaceSurface, uv: [f64; 2]) -> Result<Point3> {
    match f.surface.offset_definition() {
        Some(offset) => offset.evaluate_definition(k, kernel_uv(f, uv)),
        None => point(k, f, uv),
    }
}

/// The unit normal of the face's surface at its (u, v): `∂S/∂u × ∂S/∂v` in the face's parameters,
/// made unit.
///
/// # Errors
///
/// `Degenerate` where the partials are parallel (a pole, an apex); those of the evaluation.
pub fn normal(k: &Kernel, f: &FaceSurface, uv: [f64; 2]) -> Result<Vec3> {
    let d = f
        .surface
        .evaluate(k, kernel_uv(f, uv), 1, 1, EvaluateFlags::default())?;
    let n = partial(&d, 1, 0, OP_NORMAL)?.cross(partial(&d, 0, 1, OP_NORMAL)?);
    // the face's parameters are the kernel's over the scales: its normal turns with their sign
    let n = if f.scale[0] * f.scale[1] < 0.0 {
        n * -1.0
    } else {
        n
    };
    n.unitize().map_err(|_| SolidError::Degenerate {
        operation: OP_NORMAL,
        entity: None,
    })
}

/// The two principal curvatures `[k1, k2]` (1/mm, `k1 >= k2`) of the face's surface at its
/// (u, v), signed positive where it bends towards [`normal`]: the surface's own
/// ([`crate::surface::surface::Surface::evaluate_geometric`]), so a blend's are its definition's,
/// not its net's, and an offset sheet's are those of `S + d n`
/// ([`crate::surface::offset_definition::OffsetDefinition::evaluate_definition_partials`]): its
/// net comes within a distance of that, which bounds no curvature. They do not depend on how the
/// parameters are scaled, only the normal's side.
///
/// # Errors
///
/// Those of the evaluation, and the evaluator's refusal at a singular point (a pole, an apex) or
/// where the fundamental forms degenerate.
pub fn principal_curvatures(k: &Kernel, f: &FaceSurface, uv: [f64; 2]) -> Result<[f64; 2]> {
    use crate::nurbs::knots::Side;
    let at = kernel_uv(f, uv);
    let g = match f.surface.offset_definition() {
        Some(offset) => {
            let d = offset.evaluate_definition_partials(k, at, 2, 2)?;
            let d = |i, j| partial(&d, i, j, OP_CURVATURES);
            let mut table = [
                [d(0, 0)?, d(0, 1)?, d(0, 2)?],
                [d(1, 0)?, d(1, 1)?, Vec3::ZERO],
                [d(2, 0)?, Vec3::ZERO, Vec3::ZERO],
            ];
            crate::surface::surface::p2::evaluate_geometric(&mut table)?
        }
        None => f
            .surface
            .evaluate_geometric(k, at, Side::Left, Side::Left)?,
    };
    let (k1, k2) = (g.principle_curvature1, g.principle_curvature2);
    // the face's parameters are the kernel's over the scales: its normal turns with their sign
    Ok(if f.scale[0] * f.scale[1] < 0.0 {
        [-k2, -k1]
    } else {
        [k1, k2]
    })
}

/// The point of the face's surface nearest `p`, searched from the middle of the face's parameter
/// box ([`face_domain`]): [`nearest`] seeded at its centre.
///
/// # Errors
///
/// As [`nearest`].
pub fn nearest_from_middle(k: &Kernel, f: &FaceSurface, p: Point3) -> Result<Nearest> {
    let [[u0, u1], [v0, v1]] = face_domain(f);
    nearest(k, f, p, [0.5 * (u0 + u1), 0.5 * (v0 + v1)])
}

/// The point of the face's surface nearest `p`, from the guess `guess` (the face's (u, v)), within
/// the face's parameter box (module docs).
///
/// # Errors
///
/// `NotConverged` past [`MAX_NEAREST_STEPS`]; `InvalidInput` for a point or guess not finite; those
/// of the evaluations.
pub fn nearest(k: &Kernel, f: &FaceSurface, p: Point3, guess: [f64; 2]) -> Result<Nearest> {
    let finite = [p.x, p.y, p.z, guess[0], guess[1]]
        .iter()
        .all(|x| x.is_finite());
    if !finite {
        return Err(SolidError::invalid_input(
            OP_NEAREST,
            "a point or guess not finite",
        ));
    }
    let flags = EvaluateFlags::default();
    let mut uv = f.uv_domain.clamp_point(kernel_uv(f, guess));
    // the last step's size, relative to (u, v)
    let mut last = f64::INFINITY;
    for step in 1..=MAX_NEAREST_STEPS {
        let d = f.surface.evaluate(k, uv, 2, 2, flags)?;
        let (s, su, sv) = (
            partial(&d, 0, 0, OP_NEAREST)?,
            partial(&d, 1, 0, OP_NEAREST)?,
            partial(&d, 0, 1, OP_NEAREST)?,
        );
        let (suu, suv, svv) = (
            partial(&d, 2, 0, OP_NEAREST)?,
            partial(&d, 1, 1, OP_NEAREST)?,
            partial(&d, 0, 2, OP_NEAREST)?,
        );
        let r = s - p;
        let (fu, fv) = (r.dot(su), r.dot(sv));
        let (guu, guv, gvv) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let (a, b, c) = (guu + r.dot(suu), guv + r.dot(suv), gvv + r.dot(svv));
        let det = a * c - b * b;
        // Newton where the Hessian is positive, else Gauss-Newton (the first fundamental form)
        let newton = det > 0.0 && a > 0.0 && det.is_finite();
        let (a, b, c, det) = if newton {
            (a, b, c, det)
        } else {
            (guu, guv, gvv, guu * gvv - guv * guv)
        };
        let usable = det > 0.0 && det.is_finite();
        if !usable {
            return Err(SolidError::Degenerate {
                operation: OP_NEAREST,
                entity: None,
            });
        }
        let du = -(c * fu - b * fv) / det;
        let dv = -(a * fv - b * fu) / det;
        let next = f.uv_domain.clamp_point(Point2::new(uv.x + du, uv.y + dv));
        let size = ((next.x - uv.x).abs() / (1.0 + uv.x.abs()))
            .max((next.y - uv.y).abs() / (1.0 + uv.y.abs()));
        let settled =
            size <= 4.0 * f64::EPSILON || (size <= f64::EPSILON.sqrt() && size >= 0.5 * last);
        last = size;
        let here = uv;
        uv = next;
        if settled && !newton {
            // not a minimum where the Hessian is not positive: on from the least distance along
            // its direction of negative curvature, where that falls
            let at = SaddlePartials {
                gap: r,
                su,
                sv,
                suu,
                suv,
                svv,
            };
            if let Some(to) = leave_saddle_along(k, &f.surface, &f.uv_domain, p, here, 0.0, &at)? {
                uv = to;
                last = f64::INFINITY;
                continue;
            }
        }
        if settled {
            let point = f.surface.evaluate_point(k, uv)?;
            return Ok(Nearest {
                uv: [uv.x / f.scale[0], uv.y / f.scale[1]],
                point,
                distance: (point - p).length(),
                steps: step,
            });
        }
    }
    Err(SolidError::NotConverged {
        operation: OP_NEAREST,
        iterations: MAX_NEAREST_STEPS,
    })
}

/// The torus a round of the exact circle class is (a plane square to a cylinder's axis, coaxial
/// cones, a sphere and a coaxial cone): the class's torus its supports give, with the net certified
/// on it within the tolerance the class was read in (`ExactRound::supports_distance`). `None` for
/// any other surface.
///
/// # Errors
///
/// `InvalidInput` for a circle-class round whose supports give no torus; those of classifying the
/// supports and of the certificate.
pub fn circle_round_torus(k: &Kernel, f: &FaceSurface) -> Result<Option<RoundTorus>> {
    let Some(BlendRef::Exact { round, net }) = f.surface.procedural_blend() else {
        return Ok(None);
    };
    if round.class() != ExactClass::Circle {
        return Ok(None);
    }
    let (Some(a), Some(b)) = (round.support(0), round.support(1)) else {
        return Err(SolidError::invalid_input(
            OP_TORUS,
            "an exact round without its two supports",
        ));
    };
    let blend = classify_supports(k, [a, b], round.inputs())?;
    let Some(ClassSurface::Implicit(Implicit::Torus {
        centre,
        axis,
        major,
        minor,
    })) = class_surface(&blend, round.leader(), round.leader_map())
    else {
        return Err(SolidError::invalid_input(
            OP_TORUS,
            "a round of the circle class whose supports give no torus",
        ));
    };
    round.supports_distance(k, net)?;
    Ok(Some(RoundTorus {
        centre,
        axis,
        major,
        minor,
    }))
}
