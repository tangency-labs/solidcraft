//! SolidCraft Stretch (#20512): a finished part made longer, wider or taller. The body is cut
//! across square to a direction, the part beyond the cut moves on by the distance, and the gap is
//! filled with the body's own section there, so holes, rounds, bosses and walls keep their size;
//! a negative distance takes a slice out instead.
//!
//! [`plan`] works out every number from the body's box; [`ops`] cuts, maps and joins the body
//! with the SolidCraft kernel; this module words the refusals and gives the document and the
//! engine their entry points. Where the body keeps one section along the direction is the
//! kernel's (`solidcraft_kernel::prism_band`, `solidcraft_kernel::longest_run_middle`).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod ops;
pub mod plan;

use solidcraft_kernel::{Body, KernelError, PrismCrossing as Crossing, Result};
use solidcraft_math::Vec3;

use crate::ops::Refused;
use crate::plan::Refusal;
pub use crate::plan::{Lies as StretchLies, SketchPlane as StretchSketchPlane};

/// `body` stretched by `distance` (mm) along unit `normal` at the plane through `at`: the part
/// on `normal`'s side of the plane moves by `distance` (a negative distance shrinks it), the rest
/// stays where it is. Refused, with why, when the body is not a prism along `normal` at the plane,
/// the plane misses the body, or a shrink would take out more than lies in front of the plane.
/// With `straight` (Fill straight), a face sloping or curving across the cut is cut through
/// instead: a lengthening fills the gap with the section at the cut drawn straight, and a shrink
/// takes its slice out as it is ([`ops::stretch`]).
pub fn stretch(body: &Body, at: Vec3, normal: Vec3, distance: f64, straight: bool) -> Result<Body> {
    body.require_brep("Stretch")?;
    match ops::stretch(body, at.into(), normal.into(), distance, straight)? {
        Ok(made) => Ok(made),
        Err(refused) => Err(KernelError::Invalid(words(&refused))),
    }
}

/// A point on the cut plane of a stretch of `body` along `normal`: `at` mm along it from the
/// picked face point `from`, or with no face, from the side of the body that stays put.
pub fn stretch_cut(body: &Body, normal: Vec3, from: Option<Vec3>, at: f64) -> Result<Vec3> {
    let b = body.exact_bounds()?;
    let invalid = || KernelError::Invalid("the stretch direction has no length".into());
    let [low, _] = solidcraft_kernel::affine::span_along(b.min.into(), b.max.into(), [0.0; 3], normal.into()).map_err(|_| invalid())?;
    let p = plan::cut_point(normal.into(), from.map(Into::into), low, at).ok_or_else(invalid)?;
    Ok(p.into())
}

/// Where a straight feature on the stretched body goes (a cosmetic thread's axis): the axis
/// through `point` along unit `axis`, used from `start` to `end`, after the stretch at `at`
/// along `normal` by `distance` ([`plan::moved_axis`]).
pub fn stretch_axis(point: Vec3, axis: Vec3, start: f64, end: f64, at: Vec3, normal: Vec3, distance: f64) -> (Vec3, f64, f64) {
    let (p, s, e) = plan::moved_axis(point.into(), axis.into(), start, end, at.into(), normal.into(), distance);
    (p.into(), s, e)
}

/// Where a stretch of `body` along `normal` is best cut when no place is given, as a Cut At: the
/// distance from the picked face point `from`, else from the side that stays put, to the middle
/// of the longest run where the body keeps one section (`solidcraft_kernel::longest_run_middle`).
pub fn stretch_proposal(body: &Body, normal: Vec3, from: Option<Vec3>) -> Result<f64> {
    solidcraft_kernel::longest_run_middle(body, normal, from)?
        .ok_or_else(|| KernelError::Invalid("the body has no length along the stretch direction".into()))
}

/// Whether `a` is the part `b` is, to a millionth of its size: the same box and volume
/// ([`plan::same_part`]).
pub fn same_stretched_part(a: &Body, b: &Body) -> bool {
    let (Ok(x), Ok(y)) = (solidcraft_kernel::measure(a), solidcraft_kernel::measure(b)) else { return false };
    plan::same_part((x.bbox.min.into(), x.bbox.max.into(), x.volume), (y.bbox.min.into(), y.bbox.max.into(), y.volume))
}

/// How a sketch plane with normal `plane_normal` lies to a stretch along `normal`
/// ([`plan::plane_lies`]).
pub fn stretch_plane_lies(plane_normal: Vec3, normal: Vec3) -> StretchLies {
    plan::plane_lies(plane_normal.into(), normal.into())
}

/// The refusal in the user's words.
fn words(refused: &Refused) -> String {
    match refused {
        Refused::Stretch(why) => refusal(why),
        Refused::Shrink { why, most } => format!("{} The most it can shrink here is {} mm.", refusal(why), shown(*most)),
    }
}

fn refusal(why: &Refusal) -> String {
    match why {
        Refusal::Argument => "the stretch direction has no length, or the cut plane or the distance is not a number".into(),
        Refusal::Misses => "the cut plane does not cross the body: move it between the body's sides".into(),
        Refusal::Crosses { crossing, at } => {
            let kind = match crossing {
                Crossing::Step => "a step",
                Crossing::SlopedFace => "a sloped face",
                Crossing::SidewaysRound => "a round face across the direction",
                Crossing::CurvedFace => "a curved face (a cone, a ball, a rounded edge or a free-form face)",
            };
            format!(
                "The cut plane crosses {kind} near ({}, {}, {}), which a stretch would change: move the plane clear of it, or tick Fill straight to cut through it.",
                place(at[0]),
                place(at[1]),
                place(at[2])
            )
        }
        Refusal::TooDeep { shrink, room } => {
            format!("a shrink of {} mm takes out everything in front of the cut plane, which is {} mm deep", shown(*shrink), shown(*room))
        }
    }
}

/// A length as shown in a message: to a thousandth of a millimetre, never more than it is (the
/// most a shrink can take, shown, is a shrink that builds).
fn shown(x: f64) -> String {
    thousandths((x * 1000.0).floor())
}

/// A coordinate as shown in a message: to the nearest thousandth of a millimetre.
fn place(x: f64) -> String {
    thousandths((x * 1000.0).round())
}

fn thousandths(t: f64) -> String {
    // No "-0" for a value a hair below zero.
    if t == 0.0 { "0".into() } else { format!("{}", t / 1000.0) }
}

#[cfg(test)]
#[path = "lib_tests.rs"]
mod tests;
