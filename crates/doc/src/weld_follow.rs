//! Welds that follow their parts (T80, #15130): a weld's face and edge picks are saved with their
//! persistent names ([`WeldPick::name`]), and after its parts change, [`follow_weld`] finds each
//! name again, moves the pick onto the face or edge it finds and builds the weld there through
//! [`build_weld`], the one place that dispatches on the weld type. What comes out is the weld's
//! [`WeldStatus`]: built, no longer fitting (with the size that fits), or lost.
//!
//! A pick saved without a name (a design from before names were saved) is named from its part as
//! it is now, so it follows from then on.
//!
//! A lost weld is never built somewhere else: it keeps its last good shape, shown red, with a
//! notice until its picks are made again (Q24); the caller keeps that shape, this module builds
//! nothing for it.

use solidcraft_kernel::api::record::Vec3;

use crate::ModelBody;
use crate::name_lookup::{locate_edge, locate_on};
use crate::naming::{edge_names, face_names, face_spot};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::{BuiltWeld, WeldBuildRefusal, build_weld};
use crate::weld_fusion::FusionRefusal;
use crate::weld_seam::SeamRefusal;
use crate::weld_spot::SpotRefusal;
use crate::weld_stake::StakeRefusal;

/// Where a weld stands with its parts after they changed.
#[derive(Debug, Clone, PartialEq)]
pub enum WeldStatus {
    /// Built where its picks' names are now.
    Built,
    /// Its picks' names are all found, but the weld no longer fits there: the builder's refusal,
    /// and the size that fits: its key among the weld's sizes (`d`, `w`) and its value in mm.
    NoLongerFits { why: String, size: &'static str, fits: f64 },
    /// A part, face or edge it was picked on is gone: why. It keeps its last good shape, shown
    /// red, until it is picked again (Q24).
    Lost(String),
    /// Its picks' names are all found, but it does not build there: the builder's refusal.
    Failed(String),
}

/// A weld followed onto its parts as they are now.
pub struct FollowedWeld {
    /// The weld's settings with its picks moved onto the faces and edges their names found, and
    /// named where they were not: what the weld saves. Unchanged when the weld is lost.
    pub settings: WeldSettings,
    pub status: WeldStatus,
    /// The weld built ([`WeldStatus::Built`] only).
    pub built: Option<BuiltWeld>,
}

/// Follows the weld `settings` describe onto `parts` as they are now, each found by its name:
/// every face or edge pick is found again by its saved name, then the weld is built there.
pub fn follow_weld(settings: &WeldSettings, parts: &[&ModelBody]) -> FollowedWeld {
    let now = match follow_picks(settings, parts) {
        Ok(now) => now,
        Err(why) => return FollowedWeld { settings: settings.clone(), status: WeldStatus::Lost(why), built: None },
    };
    let named: Vec<_> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    match build_weld(&now, &named) {
        Ok(built) => FollowedWeld { settings: now, status: WeldStatus::Built, built: Some(built) },
        Err(refusal) => {
            let status = match size_that_fits(&refusal) {
                Some((size, fits)) => WeldStatus::NoLongerFits { why: refusal.to_string(), size, fits },
                None => WeldStatus::Failed(refusal.to_string()),
            };
            FollowedWeld { settings: now, status, built: None }
        }
    }
}

/// The weld's settings with every face and edge pick found again on `parts` by its saved name
/// (its index and point moved there), and named from its part where it has no name yet.
///
/// # Errors
/// Why the weld is lost: a part it names is not among `parts`, or a name finds no face or edge.
pub fn follow_picks(settings: &WeldSettings, parts: &[&ModelBody]) -> Result<WeldSettings, String> {
    let mut now = settings.clone();
    for (kind, picks) in &mut now.picks {
        for pick in picks.iter_mut() {
            follow_pick(pick, kind == "point", parts)?;
        }
    }
    Ok(now)
}

/// One pick found again (see [`follow_picks`]). A face pick whose point no longer lies on its face
/// moves to the middle of the face's roomiest part, so it cannot fall on the face's edge and read
/// as the face beside it; a spot's place (`at_point`) moves to the nearest point of the face.
fn follow_pick(pick: &mut WeldPick, at_point: bool, parts: &[&ModelBody]) -> Result<(), String> {
    // a fixed point names nothing; a pick without its part or index is refused by the builder
    let (None, Some(part_name), Some(index)) = (pick.point, pick.body.as_deref(), pick.index) else {
        return Ok(());
    };
    let part = parts.iter().find(|b| b.name == part_name).ok_or_else(|| format!("part `{part_name}` is gone"))?;
    let Some(name) = pick.name.clone() else {
        let names = if pick.edge.is_some() { edge_names(part) } else { face_names(part).to_vec() };
        pick.name = names.get(index).filter(|n| !n.is_empty()).cloned();
        return Ok(());
    };
    if let Some(at) = pick.edge {
        let hit = locate_edge(part, &name, Vec3::from(at)).map_err(|why| format!("edge `{name}` of part `{part_name}` is gone: {why}"))?;
        pick.index = Some(hit.edge);
        pick.edge = Some([hit.point.x, hit.point.y, hit.point.z]);
        return Ok(());
    }
    // a face pick without a point is looked for from where its face was
    let near = pick.face.map(Vec3::from).or_else(|| face_spot(part, index).map(|s| s.point)).unwrap_or(Vec3::ZERO);
    let hit = locate_on(part, &name, near).ok_or_else(|| format!("face `{name}` of part `{part_name}` is gone"))?;
    pick.index = Some(hit.face);
    if pick.face.is_some() && !hit.on_point {
        let moved = if at_point { hit.point } else { inside(part, hit.face).unwrap_or(hit.point) };
        pick.face = Some([moved.x, moved.y, moved.z]);
    }
    Ok(())
}

/// A point inside face `face` of `part`, clear of its edges: the middle of its roomiest triangle,
/// taken onto the exact face.
fn inside(part: &ModelBody, face: usize) -> Option<Vec3> {
    let spot = face_spot(part, face)?;
    match solidcraft_kernel::point_closest(spot.point, &part.body, solidcraft_kernel::Members::Faces(&[face])) {
        Ok(Some(nearest)) => Some(nearest.to),
        _ => Some(spot.point),
    }
}

/// The size that fits, where the builder's refusal names one: its key among the weld's sizes and
/// its value.
fn size_that_fits(refusal: &WeldBuildRefusal) -> Option<(&'static str, f64)> {
    let seam = |r: &SeamRefusal| match r {
        SeamRefusal::ArcTighterThanSeam { fits, .. } | SeamRefusal::PastFaceEdge { fits, .. } => Some(("w", *fits)),
        _ => None,
    };
    let fusion = |r: &FusionRefusal| match r {
        FusionRefusal::ArcTighterThanSeam { fits, .. } => Some(("w", *fits)),
        FusionRefusal::Path(r) => seam(r),
        _ => None,
    };
    match refusal {
        WeldBuildRefusal::Spot(r) => match r {
            SpotRefusal::PastFaceEdge { fits, .. } | SpotRefusal::OffsetFolds { fits, .. } => Some(("d", *fits)),
            SpotRefusal::FaceNotSingleValued { fits, .. } | SpotRefusal::DishUnderFace { fits, .. } => fits.map(|f| ("d", f)),
            _ => None,
        },
        WeldBuildRefusal::Seam(r) | WeldBuildRefusal::Stake(StakeRefusal::Path(r)) => seam(r),
        WeldBuildRefusal::Fusion(r) | WeldBuildRefusal::Stake(StakeRefusal::Fusion(r)) => fusion(r),
        WeldBuildRefusal::Stake(StakeRefusal::PastFaceEdge { fits, .. }) => Some(("w", *fits)),
        _ => None,
    }
}

#[cfg(test)]
#[path = "weld_follow_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
