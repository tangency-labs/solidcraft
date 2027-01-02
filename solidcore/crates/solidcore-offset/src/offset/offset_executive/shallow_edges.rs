//! Not upstream (solidcraft#37984): the angle a shell counts faces as smooth within, on a body
//! whose flat faces meet at less than half a degree.
//!
//! The offset takes two faces that meet at under half a degree for smooth: the edge's offset is
//! then its old line carried over, ended where a smooth edge's would be, not the line the two
//! offsets meet in. That is right for a round's rail a fraction of a degree off, as fitted or
//! imported faces have. Two planes at 0.2 degrees are not smooth: their offsets meet in a line of
//! their own, `wall * tan(angle / 2)` along the face from the old one, and a third face at the
//! edge's end cuts both. The same holds of two planes with a step between them so low that the
//! wall takes it up: their offsets meet though they do not. A pocket whose floor is tilted that
//! little, starting at the face it is cut into, was refused for it: the edges at its corners
//! ended apart, or its floor's inset never met the inset of the face beside it.
//!
//! Two planes meet in an exact line however small the angle, so nothing but the tolerance stands
//! against taking the edge as the corner it is. [`finer_tangency`] gives the angle that does; a
//! shell refused with half a degree is tried again with it
//! ([`crate::offset::thin_features::shell_brep`]), so every shell that built stays as it was.

use super::consumed::plane;
use crate::error::Result;
use crate::math::{det, Vec3};
use crate::offset::offset_geometry_creation::OffsetGeometryCreation as Creator;
use crate::topology::brep::p1 as bp1;
use crate::topology::{edge, Brep, FaceId};
use std::collections::{BTreeMap, BTreeSet};

/// The least angle between two planes, in degrees, taken for a corner: below it a face of a
/// hundred millimetres rises less than two micrometres, and the two are one flat face to every
/// other step.
const FINEST_DEG: f64 = 1.0e-3;

/// Half the least angle, in radians, between two flat faces of `b` that meet at an edge or both
/// meet one face between them, where that is within the creator's tangency tolerance: with it as
/// the tolerance neither they nor their offsets, which can meet past a face the wall consumes
/// between them, count as smooth. `None` where no flat faces lie so.
///
/// # Errors
///
/// Those of listing the edges and their faces.
pub(in crate::offset) fn finer_tangency(b: &Brep) -> Result<Option<f64>> {
    let smooth = det::sin(Creator::default_tangency_tol_radians());
    let finest = det::sin(FINEST_DEG.to_radians());
    // each face with itself and the faces beside it, and the outward normals of the flat ones
    let mut beside: BTreeMap<FaceId, BTreeSet<FaceId>> = BTreeMap::new();
    for e in bp1::edges(b, None)? {
        let faces = edge::faces(b, e, None)?;
        for &f in &faces {
            beside.entry(f).or_default().extend(&faces);
        }
    }
    let mut normals: BTreeMap<FaceId, Vec3> = BTreeMap::new();
    for &f in beside.keys() {
        if let Some(p) = plane(b, f)? {
            normals.insert(f, p.normal);
        }
    }
    let mut least: Option<f64> = None;
    for faces in beside.values() {
        let flat: Vec<Vec3> = faces
            .iter()
            .filter_map(|f| normals.get(f).copied())
            .collect();
        for (i, &p) in flat.iter().enumerate() {
            for &q in flat.iter().skip(i + 1) {
                let sine = p.cross(q).length();
                if p.dot(q) > 0.0 && sine > finest && sine <= smooth {
                    least = Some(least.map_or(sine, |l| l.min(sine)));
                }
            }
        }
    }
    Ok(least.map(|sine| 0.5 * sine))
}
