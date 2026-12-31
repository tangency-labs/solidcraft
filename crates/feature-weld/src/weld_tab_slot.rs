//! Welds round a tab through a slot, its top flush with the plate's (T264; AlexanderMech, 7 Dec: both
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
//! | [`tab_in_slot_by_edge`] | The same, from the gap's edge picked                         |
//! | [`slot_groove`] | The butt weld: the clearance filled through the plate                |
//! | [`slot_groove_capped`] | The butt weld with its cap on top, as welded                  |
//! | [`slot_cap`]    | The edge weld: a cap round the slot on top                           |
//! | [`SlotRefusal`] | Why one is refused                                                   |
//!
//! # Not covered
//!
//! A tab whose top has straight sides only: an arc in its outline is refused for the cap. The plate
//! is read as one thickness round the slot, where the pick on its top face is. A tab sticking out of
//! the slot is welded round with a fillet ([`crate::weld_fillet_apart::fillet_weld_between_joints`]);
//! the slot is not filled round it (Q224).

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_kernel::{
    Body, BoolOp, KernelError, affine, boolean, extrude_planar_regions, planar_faces_on, planar_regions_boolean, profiles, regions_overlap,
};

use crate::weld_edge::{Edge, EdgeCorners, EdgeEnd, EdgeFace, EdgeRefusal, EdgeWeld, edge_weld_cornered, proposed_height};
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
    /// The plate's top face's outward unit normal (the tab's top faces the same way).
    normal: [f64; 3],
    /// The slot, as a region of the plane.
    hole: Region2,
    /// The tab's top, as a region of the plane.
    tab: Region2,
    /// How thick the plate is beside the tab.
    depth: f64,
}

impl TabInSlot {
    /// The way the plate's face and the tab's look where they are flush.
    pub(crate) fn normal(&self) -> [f64; 3] {
        self.normal
    }

    /// The slot's rim on the plate's top face, in that face's plane: what the weld runs round.
    pub(crate) fn rim(&self) -> (&Plane, &Loop2) {
        (&self.plane, &self.hole.outer)
    }

    /// Whether each of `points`, in the top plane, lies on the slot's rim (a free-form stretch of it,
    /// which gives no distance, is taken to hold them).
    fn holds_edge(&self, points: &[Vec3]) -> bool {
        let along = |p: &Vec3, way: Vec3| affine::distance_along(self.plane.origin.into(), way.into(), (*p).into());
        points.iter().all(|p| {
            let v = Vec2::new(along(p, self.plane.x), along(p, self.plane.y));
            self.hole.outer.segs.iter().any(|seg| affine::segment_distance(seg, v).is_none_or(|d| d <= OFF_EDGE))
        })
    }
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
    let regions = |b: &Body, f: usize| -> Result<Option<([f64; 3], Vec<Region2>)>> {
        Ok(planar_faces_on(b, &plane, zone)?.into_iter().find(|p| p.face == f).map(|p| (p.outward.into(), p.regions)))
    };
    let (Some((outward, top)), Some((tab_outward, tab_regions))) = (regions(plate, plate_top)?, regions(tab, tab_top)?) else {
        return Ok(None);
    };
    // both tops face the same way: a part standing on the plate's top (facing down) is no tab
    let o = [0.0; 3];
    if affine::distance_along(o, outward, tab_outward) <= 0.0 {
        return Ok(None);
    }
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
    let normal = outward;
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
    // the gap runs no deeper than the tab does beside it (SM18: a lid 2 mm thick let in a box,
    // whose rim reads the wall's 40 mm height): read down just inside the tab's edge nearest `at`
    let tab_depth = || -> Result<Option<f64>> {
        let Some(edge) = tab.closest_to_point(&[tab_top], &[], at)? else {
            return Ok(None);
        };
        let Some(inward) = affine::directed_unit(affine::parallelogram_point(edge.to, at, o, -1.0, 0.0)) else {
            return Ok(None);
        };
        let inside = affine::parallelogram_point(edge.to, inward, o, OFF_EDGE, 0.0);
        let from = affine::parallelogram_point(inside, normal, o, 1.0, 0.0);
        let down = affine::parallelogram_point(o, normal, o, -1.0, 0.0);
        Ok(match tab.face_hits_by_ray(from, down)?.as_slice() {
            [top, under, ..] if under.distance - top.distance > zone => Some(under.distance - top.distance),
            _ => None,
        })
    };
    let depth = tab_depth()?.map_or(depth, |t| depth.min(t));
    // (a pipe's end by its outline: its bore is no clearance to fill)
    let tab = Region2 { outer: tab_region.outer.clone(), holes: Vec::new() };
    Ok(Some(TabInSlot { plane, normal, hole, tab, depth }))
}

/// How far off the slot's edge the plate's thickness is read when the gap's edge was picked (mm).
const OFF_EDGE: f64 = 0.05;

/// The tab through a slot whose gap's edge was picked (pg2, 12 Dec): `edge_part`'s edge, whose
/// faces are `edge_faces`, an edge of the slot's top or of the tab's, `q` the click on it, `other`
/// the part across the gap. Each flat face of the edge is tried as a top with each face of `other`
/// in its plane, the edge's part as the plate, then as the tab ([`tab_in_slot`]); the plate's
/// thickness is read [`OFF_EDGE`] off the slot beside the click. `Some((slot, true))` where the
/// edge's part is the plate.
///
/// # Errors
/// The kernel's failure reading the faces.
pub fn tab_in_slot_by_edge(edge_part: &Body, edge_faces: &[usize], points: &[Vec3], q: [f64; 3], other: &Body) -> Result<Option<(TabInSlot, bool)>> {
    let zone = zone()?;
    // (another tab's slot that cannot be read from here does not hide the one clicked)
    let mut failed = None;
    for &f in edge_faces {
        let Some(plane) = edge_part.planar_face(f) else {
            continue;
        };
        for g in planar_faces_on(other, &plane, zone)? {
            for (plate, top, tab, tab_top, mine) in [(edge_part, f, other, g.face, true), (other, g.face, edge_part, f, false)] {
                let read = beside_slot(plate, top, tab, tab_top, q).and_then(|at| match at {
                    Some(at) => tab_in_slot(plate, top, at, tab, tab_top),
                    None => Ok(None),
                });
                match read {
                    Ok(Some(slot)) if !mine || slot.holds_edge(points) => return Ok(Some((slot, mine))),
                    Ok(_) => {}
                    Err(e) => failed = failed.or(Some(e)),
                }
            }
        }
    }
    failed.map_or(Ok(None), Err)
}

/// A point of `plate`'s face `top` [`OFF_EDGE`] off its point nearest `q`, away from `tab`'s face
/// `tab_top` across the gap; with no gap (a tab filling its slot, TS04: the slot's edge is the
/// tab's), away from the tab's middle, in the face's plane. None where neither gives a way.
fn beside_slot(plate: &Body, top: usize, tab: &Body, tab_top: usize, q: [f64; 3]) -> Result<Option<[f64; 3]>> {
    let o = [0.0; 3];
    let Some(foot) = plate.closest_to_point(&[top], &[], q)? else {
        return Ok(None);
    };
    let Some(near) = tab.closest_to_point(&[tab_top], &[], foot.to)? else {
        return Ok(None);
    };
    let away = match affine::directed_unit(affine::parallelogram_point(foot.to, near.to, o, -1.0, 0.0)) {
        Some(away) => away,
        None => {
            let (Ok(b), Some(n)) = (tab.exact_bounds(), plate.face_normal_at(top, foot.to.into())?) else {
                return Ok(None);
            };
            let middle = [(b.min.x + b.max.x) / 2.0, (b.min.y + b.max.y) / 2.0, (b.min.z + b.max.z) / 2.0];
            let out = affine::parallelogram_point(foot.to, middle, o, -1.0, 0.0);
            let n = [n.x, n.y, n.z];
            let Some(away) = affine::directed_unit(affine::parallelogram_point(out, n, o, -affine::distance_along(o, n, out), 0.0)) else {
                return Ok(None);
            };
            away
        }
    };
    Ok(Some(affine::parallelogram_point(foot.to, away, o, OFF_EDGE, 0.0)))
}

/// [`slot_groove`]'s fill with a cap on it ([`slot_cap`], `face` as it takes it), one body: the
/// square butt weld as welded, its weld standing proud of the plate (ISO 9692-1:2004 Table 1
/// ref. 1.2's weld illustration). With no clearance, the cap alone.
///
/// # Errors
/// Those of [`slot_groove`] and [`slot_cap`]; the kernel's failure joining them.
pub fn slot_groove_capped(
    slot: &TabInSlot,
    plate: &Body,
    depth: Option<f64>,
    face: Option<EdgeFace>,
    corner: impl Into<EdgeCorners>,
) -> Result<Body> {
    let cap = slot_cap(slot, plate, None, face, corner)?;
    let Some(fill) = slot_groove(slot, depth)? else {
        return Ok(cap);
    };
    boolean(&fill, &cap, BoolOp::Union)?.ok_or(SlotRefusal::Invalid("a fill and its cap that join to nothing"))
}

/// The butt weld round `slot`: the clearance between the slot and the tab filled from the plate's
/// top face down `depth` (a partial penetration's `s`), else down its whole thickness; never past
/// it. None where there is no clearance (the tab fills the slot within the zone tolerance): no
/// groove, the weld is a flat mark ([`slot_cap`], flush).
///
/// # Errors
/// [`SlotRefusal::Invalid`] for a depth that is not a size; the kernel's failure.
pub fn slot_groove(slot: &TabInSlot, depth: Option<f64>) -> Result<Option<Body>> {
    let zone = zone()?;
    let d = depth.map_or(slot.depth, |d| d.min(slot.depth));
    if !(d.is_finite() && d > 0.0) {
        return Err(SlotRefusal::Invalid("a penetration depth that is not finite and positive"));
    }
    let ring = planar_regions_boolean(std::slice::from_ref(&slot.hole), std::slice::from_ref(&slot.tab), BoolOp::Cut, zone)?;
    if ring.is_empty() {
        return Ok(None);
    }
    // into the plate: against the outward normal, whichever way the face's plane is turned
    let [plane_normal, _] = affine::frame_axes(slot.plane.y.into(), slot.plane.x.into())?;
    let (start, end) = if affine::distance_along([0.0; 3], plane_normal, slot.normal) >= 0.0 { (-d, 0.0) } else { (0.0, d) };
    Ok(Some(extrude_planar_regions(&slot.plane, &ring, start, end)?))
}

/// The edge weld round `slot`: a cap `width` wide over the clearance on top, the clearance left
/// open below, laid along the tab's top edges and round its corners (`corner`). Each side's cap
/// reaches as far onto the tab as onto the plate past the gap on that side (the widest gap to
/// `plate` along the side, read at its ends and middle). With no `width`, the clearance and the plate's thickness (the cap spans what an
/// edge weld's stack would). `face`: the cap's face, `None` a convex cap at
/// [`proposed_height`] of the width (the edge weld's). `corner`:
/// the cap run on to a mitre at each of the tab's corners (following the material) or wrapped round them.
///
/// # Errors
/// [`SlotRefusal::Invalid`] for a tab with a curved side, a side with no plate beside it or a width
/// that is not a size;
/// [`SlotRefusal::CapTooNarrow`] for a cap no wider than the gap; the edge weld's refusals.
pub fn slot_cap(slot: &TabInSlot, plate: &Body, width: Option<f64>, face: Option<EdgeFace>, corner: impl Into<EdgeCorners>) -> Result<Body> {
    slot_cap_told(slot, plate, width, face, corner).map(|cap| cap.body)
}

/// [`slot_cap`] with what the edge weld tells of it: each corner of the tab as it turns there
/// (pg2 W2, for the Weld panel to draw).
///
/// # Errors
/// Those of [`slot_cap`].
pub fn slot_cap_told(slot: &TabInSlot, plate: &Body, width: Option<f64>, face: Option<EdgeFace>, corner: impl Into<EdgeCorners>) -> Result<Edge> {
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
    let o = [0.0; 3];
    let (origin, x, y): ([f64; 3], [f64; 3], [f64; 3]) = (slot.plane.origin.into(), slot.plane.x.into(), slot.plane.y.into());
    let world = |v: Vec2| affine::parallelogram_point(origin, x, y, v.x, v.y);
    let middle = |a: Vec2, b: Vec2| Vec2::new(0.5 * (a.x + b.x), 0.5 * (a.y + b.y));
    // the tab's outline counter-clockwise in the plane (the kernel's signed area): the tab lies to
    // the left of each side there, the plate to the right
    let Some(ccw) = affine::loop_signed_area(&slot.tab.outer)?.sign() else {
        return Err(SlotRefusal::Invalid("the tab's top has no area"));
    };
    // the plane turned against the top's outward normal mirrors left and right for the cap
    let [plane_normal, _] = affine::frame_axes(y, x)?;
    let flipped = affine::distance_along(o, plane_normal, slot.normal) < 0.0;
    let tab_left = ccw != flipped;
    // the gap beside each side: the widest of rays square to it, away from the tab, from its ends
    // and its middle, just under the top (a slot wall that tapers is widest at an end)
    let eps = 10.0 * zone;
    let under = affine::parallelogram_point(o, slot.normal, o, -eps, 0.0);
    // (and the plate's material across beside it, the narrowest: a box's rim round a let-in lid is
    // a wall's thickness, however tall the wall below it)
    let gap_beside = |a: Vec2, b: Vec2| -> Result<(f64, f64)> {
        let no_length = SlotRefusal::Invalid("the tab's top has a side of no length");
        let wa = world(a);
        let side = affine::parallelogram_point(world(b), wa, o, -1.0, 0.0);
        let along = affine::directed_unit(side).ok_or(no_length.clone())?;
        let len = affine::distance_along(o, along, side);
        if !(len.is_finite() && len > zone) {
            return Err(no_length);
        }
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let (ux, uy) = if ccw { (dy, -dx) } else { (-dy, dx) };
        let away = affine::directed_unit(affine::parallelogram_point(o, x, y, ux, uy)).ok_or(no_length)?;
        // the ends taken a little in, off the corners where the walls meet
        let inset = (1e-3_f64).min(0.25 * len) / len;
        let (mut widest, mut wall): (f64, f64) = (0.0, f64::INFINITY);
        for t in [inset, 0.5, 1.0 - inset] {
            // a point of the side, a little into the tab and just under the top
            let on = affine::parallelogram_point(wa, side, away, t, -eps);
            let from = affine::parallelogram_point(on, under, o, 1.0, 0.0);
            let hits = plate.face_hits_by_ray(from, away)?;
            let Some(hit) = hits.first().map(|h| h.distance) else {
                return Err(SlotRefusal::Invalid("no plate beside a side of the tab"));
            };
            widest = widest.max(hit - eps);
            if let Some(out) = hits.get(1) {
                wall = wall.min(out.distance - hit);
            }
        }
        Ok((widest.max(0.0), wall))
    };
    let sides = (0..n).map(|i| gap_beside(corners[i], corners[(i + 1) % n])).collect::<Result<Vec<(f64, f64)>>>()?;
    let gaps: Vec<f64> = sides.iter().map(|s| s.0).collect();
    let widest = gaps.iter().copied().fold(0.0, f64::max);
    let wall = sides.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
    let width = width.unwrap_or(widest + slot.depth.min(wall));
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
    let start = world(middle(corners[0], corners[1 % n]));
    path.push(SeamPiece::Line { to: start });
    let mut across: Vec<[f64; 2]> = gaps.iter().map(|&g| across_of(g)).collect();
    across.push(across_of(gaps[0]));
    let face = face.unwrap_or(EdgeFace::Convex { height: proposed_height(width) });
    Ok(edge_weld_cornered(&EdgeWeld { start, path, normal: slot.normal, across, face }, [EdgeEnd::Square; 2], corner)?)
}

#[cfg(test)]
#[path = "weld_tab_slot_tests.rs"]
mod tests;
