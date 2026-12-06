//! Welds round a tab through a slot, its top flush with the plate's (T264; Alexander, 7 Dec: both
//! welds offered, the user's choice). The butt weld fills the clearance round the tab through the
//! plate ([`slot_groove`]); the edge weld caps it on top, the clearance left open below
//! ([`slot_cap`]). Either runs all round the slot, whichever of its seams was picked. Both are read
//! from the two top faces picked ([`tab_in_slot`]): the plate's top face has a hole round the tab's
//! top face, in one plane. Every read and every body is a kernel call; nothing writes to a part.
//!
//! | Rust            | What it is                                                          |
//! |-----------------|---------------------------------------------------------------------|
//! | [`TabInSlot`]   | The slot, the tab's top and the plate's thickness, in the top plane  |
//! | [`tab_in_slot`] | Whether two top faces picked are a flush tab in a slot               |
//! | [`slot_groove`] | The butt weld: the clearance filled through the plate                |
//! | [`slot_cap`]    | The edge weld: a cap round the slot on top                           |
//! | [`SlotRefusal`] | Why one is refused                                                   |
//!
//! # Not covered
//!
//! A tab whose top has straight sides only: an arc in its outline is refused for the cap. The plate
//! is read as one thickness round the slot, where the pick on its top face is. A tab sticking out of
//! the slot is welded round with a fillet ([`crate::weld_fillet_apart::fillet_weld_between_joints`]);
//! the slot is not filled round it (Q224).

use solidcraft_kernel::api::{Plane, Region2, RegionPlace, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    Body, BoolOp, KernelError, affine, extrude_planar_regions, planar_faces_on, planar_regions_boolean, profiles, region_place, regions_overlap,
};

use crate::weld_edge::{EdgeFace, EdgeRefusal, EdgeWeld, edge_weld, proposed_height};
use crate::weld_seam::SeamPiece;

/// Why a weld round a tab in a slot is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SlotRefusal {
    /// What the weld cannot take: a tab with a curved side under a cap, a plate whose thickness
    /// beside the tab cannot be read, a width that is not a size.
    #[error("{0}")]
    Invalid(&'static str),
    /// The cap is no wider than the clearance it bridges (`gap`, the widest round the tab).
    #[error("the cap ({width:.2} mm) is no wider than the clearance round the tab ({gap:.2} mm): widen it")]
    CapTooNarrow { gap: f64, width: f64 },
    /// The cap, in the edge weld's words.
    #[error(transparent)]
    Edge(#[from] EdgeRefusal),
    /// A kernel call failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

type Result<T> = std::result::Result<T, SlotRefusal>;

/// A tab through a slot, its top flush with the plate's: read in the plate's top plane.
#[derive(Debug, Clone)]
pub struct TabInSlot {
    /// The plate's top face's plane, facing out of the plate.
    plane: Plane,
    /// That plane's unit normal.
    normal: [f64; 3],
    /// The slot, as a region of the plane.
    hole: Region2,
    /// The tab's top, as a region of the plane.
    tab: Region2,
    /// How thick the plate is beside the tab.
    depth: f64,
}

fn zone() -> Result<f64> {
    profiles::zone_tolerance().map_err(|e| SlotRefusal::Kernel(KernelError::Failed(format!("zone tolerance: {e}"))))
}

/// Whether `plate`'s face `plate_top` and `tab`'s face `tab_top` are the tops of a tab through a
/// slot in the plate, flush: the plate's face planar, the tab's lying in its plane, and a hole of
/// the plate's face sharing area with it. The plate's thickness is read down from `at`, a point of
/// the plate's face beside the tab (a pick on it). None when they are not.
///
/// # Errors
/// [`SlotRefusal::Invalid`] where they are a tab in a slot but the plate's thickness at `at` cannot
/// be read; the kernel's failure reading the faces.
pub fn tab_in_slot(plate: &Body, plate_top: usize, at: [f64; 3], tab: &Body, tab_top: usize) -> Result<Option<TabInSlot>> {
    let zone = zone()?;
    let Some(plane) = plate.planar_face(plate_top) else {
        return Ok(None);
    };
    let regions = |b: &Body, f: usize| -> Result<Option<Vec<Region2>>> {
        Ok(planar_faces_on(b, &plane, zone)?.into_iter().find(|p| p.face == f).map(|p| p.regions))
    };
    let (Some(top), Some(tab_regions)) = (regions(plate, plate_top)?, regions(tab, tab_top)?) else {
        return Ok(None);
    };
    let [tab_region] = &tab_regions[..] else {
        return Ok(None);
    };
    // the face's holes as regions of their own: each region's outer loop filled, less the face
    let mut hole = None;
    for r in top.iter().filter(|r| !r.holes.is_empty()) {
        let filled = Region2 { outer: r.outer.clone(), holes: Vec::new() };
        let holes = planar_regions_boolean(&[filled], std::slice::from_ref(r), BoolOp::Cut, zone)?;
        hole = holes.into_iter().find(|h| regions_overlap(h, tab_region, zone) == Some(true));
        if hole.is_some() {
            break;
        }
    }
    let Some(hole) = hole else {
        return Ok(None);
    };

    // the plate's thickness: a ray down from just over the face at `at`
    let o = [0.0; 3];
    let [normal, _] = affine::frame_axes(plane.y.into(), plane.x.into())?;
    let thickness = || -> Result<Option<f64>> {
        let Some(foot) = plate.closest_to_point(&[plate_top], &[], at)? else {
            return Ok(None);
        };
        let from = affine::parallelogram_point(foot.to, normal, o, 1.0, 0.0);
        let down = affine::parallelogram_point(o, normal, o, -1.0, 0.0);
        Ok(match plate.face_hits_by_ray(from, down)?.as_slice() {
            [top, under, ..] if top.face == plate_top && under.distance - top.distance > zone => Some(under.distance - top.distance),
            _ => None,
        })
    };
    let depth = thickness()?.ok_or(SlotRefusal::Invalid("the plate's thickness beside the tab cannot be read at the pick"))?;
    Ok(Some(TabInSlot { plane, normal, hole, tab: tab_region.clone(), depth }))
}

/// The butt weld round `slot`: the clearance between the slot and the tab filled through the
/// plate, from its top face down its thickness. None where there is no clearance (the tab fills the
/// slot within the zone tolerance): no groove, the weld is a flat mark ([`slot_cap`], flush).
///
/// # Errors
/// The kernel's failure.
pub fn slot_groove(slot: &TabInSlot) -> Result<Option<Body>> {
    let zone = zone()?;
    let ring = planar_regions_boolean(std::slice::from_ref(&slot.hole), std::slice::from_ref(&slot.tab), BoolOp::Cut, zone)?;
    if ring.is_empty() {
        return Ok(None);
    }
    Ok(Some(extrude_planar_regions(&slot.plane, &ring, -slot.depth, 0.0)?))
}

/// The edge weld round `slot`: a cap `width` wide over the clearance on top, the clearance left
/// open below, laid along the tab's top edges and wrapped round its corners. Each side's cap
/// reaches as far onto the tab as onto the plate past the gap on that side (read from `plate` at the
/// side's middle). With no `width`, the clearance and the plate's thickness (the cap spans what an
/// edge weld's stack would). `flush`: a flat mark instead of a convex cap (the edge weld's).
///
/// # Errors
/// [`SlotRefusal::Invalid`] for a tab with a curved side or a width that is not a size;
/// [`SlotRefusal::CapTooNarrow`] for a cap no wider than the gap; the edge weld's refusals.
pub fn slot_cap(slot: &TabInSlot, plate: &Body, width: Option<f64>, flush: bool) -> Result<Body> {
    let zone = zone()?;
    let mut corners: Vec<Vec2> = Vec::new();
    for seg in &slot.tab.outer.segs {
        match *seg {
            Seg2::Line { a, .. } => corners.push(a),
            _ => return Err(SlotRefusal::Invalid("a cap round a tab with a curved side is not built yet")),
        }
    }
    let n = corners.len();
    if n < 3 {
        return Err(SlotRefusal::Invalid("the tab's top has fewer than three sides"));
    }
    let (origin, x, y): ([f64; 3], [f64; 3], [f64; 3]) = (slot.plane.origin.into(), slot.plane.x.into(), slot.plane.y.into());
    let world = |v: Vec2| affine::parallelogram_point(origin, x, y, v.x, v.y);
    let middle = |a: Vec2, b: Vec2| Vec2::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y));
    // whether the tab lies to the left of its outline (about the plane's normal)
    let (a, b) = (corners[0], corners[1 % n]);
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    if !(dx.is_finite() && dy.is_finite() && dx.abs() + dy.abs() > zone) {
        return Err(SlotRefusal::Invalid("the tab's top has a side of no length"));
    }
    let m = middle(a, b);
    // a thousandth of the side's length off its middle, square to it
    let step = 1e-3;
    let tab_left = matches!(region_place(&slot.tab, Vec2::new(m.x - dy * step, m.y + dx * step))?, RegionPlace::Inside);
    // the gap beside each side, from its middle to the plate
    let gaps: Vec<f64> = (0..n)
        .map(|i| {
            let p = world(middle(corners[i], corners[(i + 1) % n]));
            plate.nearest_face(Vec3::from(p)).map_or(0.0, |(d, _)| d)
        })
        .collect();
    let widest = gaps.iter().copied().fold(0.0, f64::max);
    let width = width.unwrap_or(widest + slot.depth);
    if !(width.is_finite() && width > 0.0) {
        return Err(SlotRefusal::Invalid("a cap width that is not finite and positive"));
    }
    if width <= widest + 2.0 * zone {
        return Err(SlotRefusal::CapTooNarrow { gap: widest, width });
    }
    // toes to the path's left: the plate's side is the right one when the tab is on the left
    let across_of = |gap: f64| {
        let toe = 0.5 * (width - gap);
        if tab_left { [-(gap + toe), toe] } else { [-toe, gap + toe] }
    };
    // from the middle of the first side round to it again, so every corner lies inside the path
    let mut path: Vec<SeamPiece> = (1..=n).map(|i| SeamPiece::Line { to: world(corners[i % n]) }).collect();
    let start = world(m);
    path.push(SeamPiece::Line { to: start });
    let mut across: Vec<[f64; 2]> = gaps.iter().map(|&g| across_of(g)).collect();
    across.push(across_of(gaps[0]));
    let face = if flush { EdgeFace::Flush } else { EdgeFace::Convex { height: proposed_height(width) } };
    Ok(edge_weld(&EdgeWeld { start, path, normal: slot.normal, across, face })?.body)
}

#[cfg(test)]
#[path = "weld_tab_slot_tests.rs"]
mod tests;
