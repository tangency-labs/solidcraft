//! Attached gusset profiles: choose the support material, check both contact strips,
//! and return the exact outline and extrusion levels. All coordinate calculations are in
//! `crate::gusset`; this layer sequences them with the kernel's planar boolean.

use cad_values::{Plane, Region2, Seg2, Vec3};
use solidcraft_kernel::{BoolOp, planar_regions_boolean};

use crate::frames_api::GussetFailure;
use crate::gusset as geometry;

pub use crate::frame_data::{Dimensions, Placement, Prepared, SupportData, SupportFrames};
pub use crate::gusset::{Error, Result};

/// Exact support material with its captured placement.
pub struct Support(SupportData);

impl Support {
    /// Its frames, tolerance and material, field for field.
    #[must_use]
    pub fn data(&self) -> SupportData {
        self.0.clone()
    }

    /// The support whose data is `data`: every support's own [`Support::data`] makes that
    /// support again, field for field.
    ///
    /// # Errors
    /// Frames [`support`] refuses (a number not finite, a tolerance not above zero), or a
    /// support without material, which [`support`] never returns.
    pub fn from_data(data: &SupportData) -> Result<Self> {
        sound(&data.frames)?;
        if data.regions.is_empty() {
            return Err(refused("gusset support has no material"));
        }
        Ok(Self(data.clone()))
    }
}

/// Refuses frames with a number not finite or a tolerance not above zero: no support is made
/// on them.
fn sound(frames: &SupportFrames) -> Result<()> {
    let SupportFrames { plane, source, to_source, to_author, tolerance } = frames;
    let finite = [plane, source]
        .iter()
        .flat_map(|p| [p.origin, p.x, p.y])
        .flat_map(|v| [v.x, v.y, v.z])
        .chain(to_source.iter().chain(to_author).flatten().copied())
        .all(f64::is_finite);
    if !(finite && tolerance.is_finite() && *tolerance > 0.0) {
        return Err(refused("gusset support frames need finite numbers and a tolerance above zero"));
    }
    Ok(())
}

fn refused(reason: &'static str) -> Error {
    GussetFailure::Refused(reason.to_string())
}

/// Select the common source plane, refusing non-coplanar split faces.
///
/// # Errors
/// The kernel's refusal when the candidate is not on the first face's plane.
pub fn support_plane(first: Option<&Plane>, candidate: &Plane, size: f64, tolerance: f64) -> Result<Plane> {
    if let Some(first) = first {
        geometry::same_plane(first, candidate, size, tolerance)?;
        Ok(*first)
    } else {
        Ok(*candidate)
    }
}

/// Reconstruct each split face's material from its trimmed edge pieces, keeping
/// holes and joining split faces by the existing exact planar Boolean operation.
///
/// # Errors
/// Frames with a number not finite or a tolerance not above zero; malformed, open or
/// over-budget loops; empty material; the planar Boolean's error.
pub fn support(frames: &SupportFrames, faces: &[Vec<Vec<Seg2>>]) -> Result<Support> {
    sound(frames)?;
    if faces.len() > 4096 {
        return Err(refused("gusset support exceeds the 4096-face limit"));
    }
    let mut regions = Vec::new();
    for face in faces {
        if face.len() > 4096 {
            return Err(refused("gusset support face has too many loops"));
        }
        let mut loops = Vec::new();
        for pieces in face {
            if pieces.len() > 65536 {
                return Err(refused("gusset support face has too many edge pieces"));
            }
            let lp = geometry::chain(pieces.clone(), frames.tolerance)?;
            loops.push(geometry::counter_clockwise(lp)?);
        }
        let areas = loops.iter().map(geometry::loop_signed_area).collect::<Result<Vec<_>>>()?;
        let outer = areas
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .ok_or_else(|| refused("gusset support face has no boundary"))?;
        // `outer` came from this nonempty list, in exactly the same order as `loops`.
        let material = Region2 { outer: loops.swap_remove(outer), holes: Vec::new() };
        let holes: Vec<_> = loops.into_iter().map(|outer| Region2 { outer, holes: Vec::new() }).collect();
        let material = if holes.is_empty() {
            vec![material]
        } else {
            planar_regions_boolean(&[material], &holes, BoolOp::Cut, frames.tolerance).map_err(GussetFailure::Kernel)?
        };
        regions = if regions.is_empty() {
            material
        } else {
            planar_regions_boolean(&regions, &material, BoolOp::Union, frames.tolerance).map_err(GussetFailure::Kernel)?
        };
    }
    if regions.is_empty() {
        return Err(refused("gusset support has no material"));
    }
    Ok(Support(SupportData { frames: *frames, regions }))
}

/// Construct the plate outline and prove both contact strips fit on their
/// supports' material, including holes or notches between the strip corners.
///
/// # Errors
/// Invalid dimensions, unsupported support placement, incomplete contact, or the
/// underlying planar Boolean's error. No document state is modified.
pub fn prepare(supports: [&Support; 2], dimensions: Dimensions, placement: Placement) -> Result<Prepared> {
    let plan = geometry::plan(supports.map(|s| &s.0), dimensions, placement)?;
    let profile = plan.profile?;
    for (support, contact) in supports.into_iter().zip(&plan.contacts) {
        if !covered(support, contact)? {
            let fits =
                largest_fit(supports, dimensions, placement).unwrap_or_else(|| "reduce the legs/thickness or change the joint offset".to_string());
            return Err(GussetFailure::Refused(format!("gusset contact must fit entirely on both selected faces; {fits}")));
        }
    }
    Ok(Prepared { plane: plan.plane, profile, start: plan.start, end: plan.end })
}

/// Whether the support's material covers the whole contact strip.
fn covered(support: &Support, contact: &geometry::Contact) -> Result<bool> {
    let strip = std::slice::from_ref(&contact.region);
    let left = planar_regions_boolean(strip, &support.0.regions, BoolOp::Cut, support.0.frames.tolerance).map_err(GussetFailure::Kernel)?;
    let uncovered = geometry::regions_area(&left)?;
    Ok(uncovered.is_finite() && uncovered <= contact.maximum_uncovered)
}

/// The most boundary pieces of both supports that [`largest_sizes`] searches: it repeats the contact
/// check about a hundred times.
const FIT_PIECES: usize = 256;
/// The smallest leg and thickness, and the step the suggested sizes are given in, mm.
const FIT_STEP: f64 = 0.01;

/// The sizes that are too large for the supports, each with the largest that fits: "First Leg
/// 25 mm". `None` as for [`largest_sizes`].
fn largest_fit(supports: [&Support; 2], wanted: Dimensions, placement: Placement) -> Option<String> {
    let best = largest_sizes(supports, wanted, placement)?;
    let sizes: Vec<String> =
        [("First Leg", wanted.leg1, best.leg1), ("Second Leg", wanted.leg2, best.leg2), ("Thickness", wanted.thickness, best.thickness)]
            .into_iter()
            .filter(|(_, wanted, best)| best < wanted)
            .map(|(name, _, best)| format!("{name} {best} mm"))
            .collect();
    (!sizes.is_empty()).then(|| format!("the largest that fits here: {}", sizes.join(", ")))
}

/// The wanted sizes with each leg and the thickness made no larger than fits on the supports:
/// `wanted` itself where it all fits. `None` when smaller legs and a thinner plate don't help, as
/// where the faces don't reach the joint or the offset is past their end.
#[must_use]
pub fn largest_sizes(supports: [&Support; 2], wanted: Dimensions, placement: Placement) -> Option<Dimensions> {
    let pieces: usize = supports.iter().flat_map(|s| &s.0.regions).flat_map(Region2::loops).map(|l| l.segs.len()).sum();
    if pieces > FIT_PIECES {
        return None;
    }
    let shortest = wanted.relief + wanted.clip + FIT_STEP;
    let faces = supports.map(|s| &s.0);
    let lies = |side: usize, contacts: &[geometry::Contact; 2]| {
        supports.get(side).zip(contacts.get(side)).is_some_and(|(support, contact)| covered(support, contact).unwrap_or(false))
    };
    // Only the contact strips are searched: two short legs whose outline a large clipping would use
    // up are no reason to stop.
    let fits = |side: usize, d: Dimensions| geometry::plan(faces, d, placement).is_ok_and(|plan| lies(side, &plan.contacts));
    let with_leg = |side: usize, d: Dimensions, leg: f64| if side == 0 { Dimensions { leg1: leg, ..d } } else { Dimensions { leg2: leg, ..d } };
    // The thickness first, at the shortest legs: a plate thicker than the face fits with no leg.
    let mut best = wanted;
    for side in [0, 1] {
        best.thickness = largest(FIT_STEP, best.thickness, |t| fits(side, with_leg(side, Dimensions { thickness: t, ..wanted }, shortest)))?;
    }
    let legs = Dimensions { thickness: best.thickness, ..wanted };
    best.leg1 = largest(shortest, wanted.leg1, |leg| fits(0, with_leg(0, legs, leg)))?;
    best.leg2 = largest(shortest, wanted.leg2, |leg| fits(1, with_leg(1, legs, leg)))?;
    // Only what builds together is suggested.
    let plan = geometry::plan(faces, best, placement).ok()?;
    if plan.profile.is_err() || ![0, 1].into_iter().all(|side| lies(side, &plan.contacts)) {
        return None;
    }
    Some(best)
}

/// The largest size from `least` to `wanted` that `fits`, where every smaller one fits too: `wanted`
/// itself, or one in whole [`FIT_STEP`]s. `None` when not even `least` fits.
fn largest(least: f64, wanted: f64, fits: impl Fn(f64) -> bool) -> Option<f64> {
    if fits(wanted) {
        return Some(wanted);
    }
    if !fits(least) {
        return None;
    }
    let (mut good, mut bad) = (least, wanted);
    // A size is at most 1e6 mm, so 32 halvings end well within a step.
    for _ in 0..32 {
        if bad - good < FIT_STEP * 0.1 {
            break;
        }
        let middle = (good + bad) * 0.5;
        if fits(middle) { good = middle } else { bad = middle }
    }
    let nearest = (good / FIT_STEP).round() / FIT_STEP.recip();
    let below = (good / FIT_STEP).floor() / FIT_STEP.recip();
    [nearest, below, good].into_iter().find(|size| *size < wanted && fits(*size))
}

/// Return a saved support pick on the current exact plane, for an edit dialog.
#[must_use]
pub fn support_pick(plane: &Plane, at: Vec3) -> Vec3 {
    geometry::support_pick(plane, at)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;
    use cad_values::Vec2;

    const IDENTITY: [[f64; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

    #[test]
    fn a_supports_data_makes_it_again_and_no_material_is_refused() {
        let frames = SupportFrames { plane: Plane::XY, source: Plane::XY, to_source: IDENTITY, to_author: IDENTITY, tolerance: 1e-6 };
        let p = Vec2::new;
        let corners = [p(0.0, 0.0), p(40.0, 0.0), p(40.0, 30.0), p(0.0, 30.0)];
        let square: Vec<Seg2> = (0..4).map(|k| Seg2::Line { a: corners[k], b: corners[(k + 1) % 4] }).collect();
        let made = support(&frames, &[vec![square.clone()]]).unwrap();
        let data = made.data();
        assert_eq!(data.frames, frames);
        assert_eq!(data.regions.len(), 1);
        assert_eq!(Support::from_data(&data).unwrap().data(), data);
        let empty = SupportData { frames, regions: Vec::new() };
        assert!(Support::from_data(&empty).is_err());
        // a NaN tolerance is refused, making a support or taking one back
        let nan = SupportFrames { tolerance: f64::NAN, ..frames };
        assert!(support(&nan, &[vec![square]]).is_err());
        let bad = SupportData { frames: nan, ..data };
        assert!(Support::from_data(&bad).is_err());
    }

    /// Two faces that almost lie in one plane, 200 mm long each: the outline of the shortest legs is
    /// a sliver that no plate is made of, and the search still goes on to the leg that fits.
    #[test]
    fn a_large_clipping_on_a_nearly_flat_joint_still_names_the_leg_that_fits() {
        let p = Vec2::new;
        let face = |plane: Plane, y: f64| {
            let frames = SupportFrames { plane, source: plane, to_source: IDENTITY, to_author: IDENTITY, tolerance: 1e-6 };
            let corners = [p(0.0, y), p(200.0, y), p(200.0, y + 40.0), p(0.0, y + 40.0)];
            let border = (0..4).map(|k| Seg2::Line { a: corners[k], b: corners[(k + 1) % 4] }).collect();
            support(&frames, &[vec![border]]).unwrap()
        };
        let tilted = Plane { origin: Vec3::ZERO, x: Vec3::new(-0.999998555003132, 0.0, 0.0016999975435053243), y: Vec3::new(0.0, -1.0, 0.0) };
        let (first, second) = (face(Plane::XY, 0.0), face(tilted, -40.0));
        let sizes = |leg1: f64| Dimensions { leg1, leg2: 100.02, thickness: 10.0, relief: 0.0, clip: 100.0, offset: 0.0 };
        let Err(GussetFailure::Refused(said)) = prepare([&first, &second], sizes(400.0), Placement::Center) else { panic!("too long") };
        assert!(said.ends_with("the largest that fits here: First Leg 300 mm"), "{said}");
        assert!(prepare([&first, &second], sizes(300.0), Placement::Center).is_ok());
    }
}
