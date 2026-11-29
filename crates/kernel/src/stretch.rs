//! Stretch (#20512): make a body longer or shorter along one direction, keeping its details
//! their size. The geometry and the recipe are solidcore's ([`solidcore_ops::stretch`]): this
//! module hands the body over, takes the result back and words the refusals.

use solidcore_ops::stretch::{Crossing, Refusal, Refused};

/// How a sketch plane lies to a stretch, and a sketch plane in the world, for Edit sketch
/// (`solidcore_ops::stretch`): the engine reaches solidcore through this crate.
pub use solidcore_ops::stretch::{Lies as StretchLies, SketchPlane as StretchSketchPlane};
use solidcore_record::Vec3;

use crate::{Body, KernelError, Result};

/// `body` stretched by `distance` (mm) along unit `normal` at the plane through `at`: the part
/// on `normal`'s side of the plane moves by `distance` (a negative distance shrinks it), the rest
/// stays where it is. Refused, with why, when the body is not a prism along `normal` at the plane,
/// the plane misses the body, or a shrink would take out more than lies in front of the plane.
pub fn stretch(body: &Body, at: Vec3, normal: Vec3, distance: f64) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "stretch");
    body.require_brep("Stretch")?;
    let form = body.ops_body().ok_or_else(|| KernelError::Failed("Stretch: the body could not be read".into()))?;
    let (ops, _) = &*form;
    let failed = |e: solidcore_ops::Error| KernelError::Failed(format!("Stretch: {e}"));
    match solidcore_ops::stretch::stretch(ops, arr(at), arr(normal), distance).map_err(failed)? {
        Ok(made) => {
            let (record, _) = made.to_record().map_err(failed)?;
            Body::from_record(record)
        }
        Err(refused) => Err(KernelError::Invalid(words(&refused))),
    }
}

/// A point on the cut plane of a stretch of `body` along `normal`: `at` mm along it from the
/// picked face point `from`, or with no face, from the side of the body that stays put.
pub fn stretch_cut(body: &Body, normal: Vec3, from: Option<Vec3>, at: f64) -> Result<Vec3> {
    let b = body.exact_bounds()?;
    let invalid = || KernelError::Invalid("the stretch direction has no length".into());
    let [low, _] = solidcore_ops::affine::span_along(arr(b.min), arr(b.max), [0.0; 3], arr(normal)).map_err(|_| invalid())?;
    let p = solidcore_ops::stretch::cut_point(arr(normal), from.map(arr), low, at).ok_or_else(invalid)?;
    Ok(Vec3::new(p[0], p[1], p[2]))
}

/// Where a straight feature on the stretched body goes (a cosmetic thread's axis): the axis
/// through `point` along unit `axis`, used from `start` to `end`, after the stretch at `at`
/// along `normal` by `distance` ([`solidcore_ops::stretch::moved_axis`]).
pub fn stretch_axis(point: Vec3, axis: Vec3, start: f64, end: f64, at: Vec3, normal: Vec3, distance: f64) -> (Vec3, f64, f64) {
    let (p, s, e) = solidcore_ops::stretch::moved_axis(arr(point), arr(axis), start, end, arr(at), arr(normal), distance);
    (Vec3::new(p[0], p[1], p[2]), s, e)
}

/// Where a stretch of `body` along `normal` is best cut when no place is given, as a Cut At: the
/// distance from the picked face point `from`, else from the side that stays put
/// ([`solidcore_ops::stretch::proposed_cut`]): the middle of the longest run where the body
/// keeps one section.
pub fn stretch_proposal(body: &Body, normal: Vec3, from: Option<Vec3>) -> Result<f64> {
    body.require_brep("Stretch")?;
    let form = body.ops_body().ok_or_else(|| KernelError::Failed("Stretch: the body could not be read".into()))?;
    let (ops, _) = &*form;
    solidcore_ops::stretch::proposed_cut(ops, arr(normal), from.map(arr))
        .map_err(|e| KernelError::Failed(format!("Stretch: {e}")))?
        .ok_or_else(|| KernelError::Invalid("the body has no length along the stretch direction".into()))
}

/// Whether `a` is the part `b` is, to a millionth of its size: the same box and volume
/// ([`solidcore_ops::stretch::same_part`]).
pub fn same_part(a: &Body, b: &Body) -> bool {
    let (Ok(x), Ok(y)) = (crate::measure(a), crate::measure(b)) else { return false };
    solidcore_ops::stretch::same_part((arr(x.bbox.min), arr(x.bbox.max), x.volume), (arr(y.bbox.min), arr(y.bbox.max), y.volume))
}

/// How a sketch plane with normal `plane_normal` lies to a stretch along `normal`
/// ([`solidcore_ops::stretch::plane_lies`]).
pub fn stretch_plane_lies(plane_normal: Vec3, normal: Vec3) -> StretchLies {
    solidcore_ops::stretch::plane_lies(arr(plane_normal), arr(normal))
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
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
                "The cut plane crosses {kind} near ({}, {}, {}), which a stretch would change: move the plane clear of it.",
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
#[path = "stretch_tests.rs"]
mod tests;
