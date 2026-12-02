//! Attached gusset profiles: choose the support material, check both contact strips,
//! and return the exact outline and extrusion levels. All coordinate calculations are in
//! `crate::gusset`, the planar booleans and areas the kernel's; this layer converts and
//! sequences.

use crate::gusset as geometry;
use crate::vec::{Frame, record_v3, v3};
use solidcraft_kernel_api::{Affine, BoolOp, Plane, Region2, Regions, Seg2, Vec3};

pub use solidcraft_kernel_api::record::frame::{Dimensions, Placement, Prepared, SupportData, SupportFrames};

/// A gusset's support or plate refused, with the reason alone, or the kernel's own error.
#[derive(Clone, Debug, PartialEq)]
pub enum Failure<E> {
    /// Refused, with why.
    Refused(String),
    /// The kernel's error (a planar boolean's).
    Kernel(E),
}

impl<E> From<geometry::Refused> for Failure<E> {
    fn from(r: geometry::Refused) -> Self {
        Self::Refused(r.0)
    }
}

/// A gusset's result, or its failure with the kernel's error `E`.
pub type Result<T, E> = std::result::Result<T, Failure<E>>;

/// Exact support material with its captured placement.
pub struct Support(geometry::Face);

impl Support {
    /// Its frames, tolerance and material, field for field.
    #[must_use]
    pub fn data(&self) -> SupportData {
        crate::convert::record_support(&self.0)
    }

    /// The support whose data is `data`: every support's own [`Support::data`] makes that
    /// support again, field for field.
    ///
    /// # Errors
    /// Frames [`support`] refuses (a number not finite, a tolerance not above zero), or a
    /// support without material, which [`support`] never returns.
    pub fn from_data<E>(data: &SupportData) -> Result<Self, E> {
        sound(&data.frames)?;
        if data.regions.is_empty() {
            return Err(refused("gusset support has no material"));
        }
        Ok(Self(crate::convert::support_face(&data.frames, &data.regions)))
    }
}

/// Refuses frames with a number not finite or a tolerance not above zero: no support is made
/// on them.
fn sound<E>(frames: &SupportFrames) -> Result<(), E> {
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

fn refused<E>(reason: &'static str) -> Failure<E> {
    Failure::Refused(reason.to_string())
}

/// Select the common source plane, refusing non-coplanar split faces.
///
/// # Errors
/// The kernel's refusal when the candidate is not on the first face's plane.
pub fn support_plane<E>(first: Option<&Plane>, candidate: &Plane, size: f64, tolerance: f64) -> Result<Plane, E> {
    if let Some(first) = first {
        geometry::same_plane(&Frame::of(first), &Frame::of(candidate), size, tolerance)?;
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
pub fn support<K: Affine + Regions>(kernel: &K, frames: &SupportFrames, faces: &[Vec<Vec<Seg2>>]) -> Result<Support, K::Error> {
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
            loops.push(geometry::counter_clockwise(kernel, lp)?);
        }
        let areas = loops.iter().map(|lp| geometry::loop_signed_area(kernel, lp)).collect::<geometry::Result<Vec<_>>>()?;
        let outer = areas
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(i, _)| i)
            .ok_or_else(|| refused("gusset support face has no boundary"))?;
        // `outer` came from this nonempty list, in exactly the same order as `loops`.
        let material = Region2 { outer: loops.swap_remove(outer), holes: Vec::new() };
        let holes: Vec<_> = loops.iter().map(|outer| Region2 { outer: outer.clone(), holes: Vec::new() }).collect();
        let material = if holes.is_empty() {
            vec![material]
        } else {
            kernel.region_boolean(&[material], &holes, BoolOp::Cut, frames.tolerance).map_err(Failure::Kernel)?
        };
        regions = if regions.is_empty() {
            material
        } else {
            kernel.region_boolean(&regions, &material, BoolOp::Union, frames.tolerance).map_err(Failure::Kernel)?
        };
    }
    if regions.is_empty() {
        return Err(refused("gusset support has no material"));
    }
    Ok(Support(crate::convert::support_face(frames, &regions)))
}

/// Construct the plate outline and prove both contact strips fit on their
/// supports' material, including holes or notches between the strip corners.
///
/// # Errors
/// Invalid dimensions, unsupported support placement, incomplete contact, or the
/// underlying planar Boolean's error. No document state is modified.
pub fn prepare<K: Affine + Regions>(kernel: &K, supports: [&Support; 2], dimensions: Dimensions, placement: Placement) -> Result<Prepared, K::Error> {
    let [a, b] = supports;
    let (dimensions, placement) = (crate::convert::dimensions(&dimensions), crate::convert::placement(placement));
    let plan = geometry::plan(kernel, [&a.0, &b.0], dimensions, placement)?;
    for (support, contact) in [a, b].into_iter().zip(&plan.contacts) {
        let strip = contact.region.clone();
        let left = kernel.region_boolean(&[strip], &support.0.regions, BoolOp::Cut, support.0.tolerance).map_err(Failure::Kernel)?;
        let uncovered = geometry::regions_area(kernel, &left)?;
        if !uncovered.is_finite() || uncovered > contact.maximum_uncovered {
            return Err(refused("gusset contact must fit entirely on both selected faces; reduce the legs/thickness or change the joint offset"));
        }
    }
    Ok(Prepared { plane: plan.plane.plane(), profile: plan.profile, start: plan.start, end: plan.end })
}

/// Return a saved support pick on the current exact plane, for an edit dialog.
#[must_use]
pub fn support_pick(plane: &Plane, at: Vec3) -> Vec3 {
    record_v3(geometry::support_pick(&Frame::of(plane), v3(at)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use solidcraft_kernel::Solidcore;
    use solidcraft_kernel_api::Vec2;

    const IDENTITY: [[f64; 4]; 4] = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

    #[test]
    fn a_supports_data_makes_it_again_and_no_material_is_refused() {
        let frames = SupportFrames { plane: Plane::XY, source: Plane::XY, to_source: IDENTITY, to_author: IDENTITY, tolerance: 1e-6 };
        let p = Vec2::new;
        let corners = [p(0.0, 0.0), p(40.0, 0.0), p(40.0, 30.0), p(0.0, 30.0)];
        let square: Vec<Seg2> = (0..4).map(|k| Seg2::Line { a: corners[k], b: corners[(k + 1) % 4] }).collect();
        let made = support(&Solidcore, &frames, &[vec![square.clone()]]).unwrap();
        let data = made.data();
        assert_eq!(data.frames, frames);
        assert_eq!(data.regions.len(), 1);
        assert_eq!(Support::from_data::<()>(&data).unwrap().data(), data);
        let empty = SupportData { frames, regions: Vec::new() };
        assert!(Support::from_data::<()>(&empty).is_err());
        // a NaN tolerance is refused, making a support or taking one back
        let nan = SupportFrames { tolerance: f64::NAN, ..frames };
        assert!(support(&Solidcore, &nan, &[vec![square]]).is_err());
        let bad = SupportData { frames: nan, ..data };
        assert!(Support::from_data::<()>(&bad).is_err());
    }
}
