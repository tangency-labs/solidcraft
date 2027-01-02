//! Welds round a tab through a slot, its top flush with the plate's (T264; AlexanderMech, 7 Dec: both
//! welds offered, the user's choice). The butt weld fills the clearance round the tab through the
//! plate ([`slot_groove`]); the edge weld caps it on top, the clearance left open below
//! ([`slot_cap`]). Either runs all round the slot, whichever of its seams was picked. Both are read
//! from the two top faces picked ([`tab_in_slot`]): the tab's top lies in the plane of the plate's, and the
//! plate's metal closes the room round it on every side. Every read and every body is a kernel call; nothing
//! writes to a part.
//!
//! | Rust            | What it is                                                          |
//! |-----------------|---------------------------------------------------------------------|
//! | [`TabInSlot`]   | The slot, the tab's top and the plate's thickness, in the top plane  |
//! | [`tab_in_slot`] | Whether two top faces picked are a flush tab in a slot               |
//! | [`tab_in_slot_by_edge`] | The same, from the gap's edge picked                         |
//! | [`slot_groove`] | The butt weld: the clearance filled through the plate                |
//! | [`slot_groove_capped`] | The butt weld with its cap on top, as welded                  |
//! | `slot_crowned`  | The butt weld partly deep, its face between the slot's walls         |
//! | [`slot_cap`]    | The edge weld: a cap round the slot on top                           |
//! | [`SlotRefusal`] | Why one is refused                                                   |
//!
//! # Not covered
//!
//! A tab whose top has an elliptic or a free-form side is refused for the cap. The plate is read as
//! one thickness round the slot, where the pick on its top face is. A tab sticking out of
//! the slot is welded round with a fillet ([`crate::weld_fillet_apart::fillet_weld_between_joints`]);
//! the slot is not filled round it (Q224).

use std::borrow::Cow;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

use cad_geom::det::DetMath;
use solidcraft_geom::Seg2Geom as _;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    Body, BoolOp, KernelError, affine, boolean, extrude_planar_regions, planar_faces_on, planar_regions_boolean, profiles, regions_overlap, union_all,
};

use crate::weld_edge::{
    EDGE_MELT, Edge, EdgeCorners, EdgeEnd, EdgeFace, EdgeNotice, EdgeRefusal, EdgeWeld, FLUSH_MARK, edge_weld, edge_weld_cornered, past,
    proposed_height, ring_weld,
};
use crate::weld_plug::{PlugRefusal, inner_point, open_room};
use crate::weld_seam::{SeamPiece, Turn, add, len, scale, sub};
use crate::weld_tolerance::ACCURACY;

mod let_in;

pub(crate) use let_in::{lid_between_walls, lid_let_in};

/// Why a weld round a tab in a slot is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum SlotRefusal {
    /// What the weld cannot take: a tab with a free-form side under a cap, a plate whose thickness
    /// beside the tab cannot be read, a width that is not a size.
    #[error("{0}")]
    Invalid(&'static str),
    /// The cap is no wider than the clearance it bridges (`gap`, the widest round the tab).
    #[error("the cap ({width:.2} mm) is no wider than the clearance round the tab ({gap:.2} mm): widen it")]
    CapTooNarrow { gap: f64, width: f64 },
    /// A face between the slot's walls higher than half a circle over the gap there: `fits` is the most.
    #[error("a convex face between the tab and the slot is at most half as high as the gap is wide: make it at most {fits:.2} mm")]
    CrownTooHigh { fits: f64 },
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
    /// The walls a lid lies between, run on through the box's open corners ([`lid_between_walls`]): what
    /// the cap reads beside it in place of the box. None round a slot.
    walls: Option<Body>,
    /// The holes in the tab's top: a tube's bore, no clearance to fill.
    bores: Vec<Loop2>,
    /// The tops of the other tabs in the slot, once asked for ([`TabInSlot::tabs`]).
    others: Vec<Region2>,
}

impl TabInSlot {
    /// The way the plate's face and the tab's look where they are flush.
    pub(crate) fn normal(&self) -> [f64; 3] {
        self.normal
    }

    /// How thick the plate is beside the tab.
    pub(crate) fn thickness(&self) -> f64 {
        self.depth
    }

    /// The slot's rim on the plate's top face, in that face's plane: what the weld runs round.
    pub(crate) fn rim(&self) -> (&Plane, &Loop2) {
        (&self.plane, &self.hole.outer)
    }

    /// How far `p`, a point of the top plane, is from the slot's rim there. None where the rim is free-form
    /// all round.
    pub(crate) fn rim_distance(&self, p: [f64; 3]) -> Option<f64> {
        let along = |way: Vec3| affine::distance_along(self.plane.origin.into(), way.into(), p);
        let v = Vec2::new(along(self.plane.x), along(self.plane.y));
        self.hole.outer.segs.iter().filter_map(|seg| affine::segment_distance(seg, v)).min_by(f64::total_cmp)
    }

    /// How thick the metal of `plate` across from the tab is past the gap, at the middle of each of its sides, the
    /// widest: what a box's walls all are round a lid. None where a side is not straight or has none beside it.
    pub(crate) fn widest_wall(&self, plate: &Body) -> Option<f64> {
        let (sides, tab_left) = sides_of(self).ok()?;
        sides.iter().try_fold(0.0_f64, |widest, side| {
            let Side::Line { .. } = side else { return None };
            let middle = Side::Line { a: side.at(0.4).ok()?, b: side.at(0.6).ok()? };
            Some(widest.max(gap_beside(self, plate, &middle, tab_left).ok()?.1))
        })
    }

    /// Whether `other`, of the same slot, is read round the same tab: its outline lies within `reach` of this one's (a
    /// free-form side, which gives no distance, is taken to).
    pub(crate) fn same_tab(&self, other: &TabInSlot, reach: f64) -> bool {
        let along = |way: Vec3, p: [f64; 3]| affine::distance_along(self.plane.origin.into(), way.into(), p);
        other.tab.outer.segs.iter().flat_map(|seg| [0.0, 0.5].map(|t| other.world(seg.point_at(t)))).all(|p| {
            let v = Vec2::new(along(self.plane.x, p), along(self.plane.y, p));
            self.tab.outer.segs.iter().any(|seg| affine::segment_distance(seg, v).is_none_or(|d| d <= reach))
        })
    }

    /// The tabs of `parts`, all but the plate, that stand flush in the slot, this one first, each with the others
    /// beside it. What runs all round this tab, a weld made a body, is none.
    pub(crate) fn tabs(&self, parts: &[&Body]) -> Vec<TabInSlot> {
        let Ok(zone) = zone() else { return vec![self.clone()] };
        let outline = |r: &Region2| Region2 { outer: r.outer.clone(), holes: Vec::new() };
        let mut tops = vec![Region2 { outer: self.tab.outer.clone(), holes: self.bores.clone() }];
        for part in parts {
            // (a part the kernel cannot read there is no tab)
            for face in planar_faces_on(part, &self.plane, zone).unwrap_or_default() {
                if affine::distance_along([0.0; 3], self.normal, face.outward.into()) > 0.0 {
                    tops.extend(face.regions.into_iter().filter(|r| {
                        regions_overlap(r, &self.hole, zone) == Some(true) && regions_overlap(&outline(r), &self.tab, zone) != Some(true)
                    }));
                }
            }
        }
        let tab = |k: usize| {
            let mut others = tops.clone();
            let own = others.remove(k);
            TabInSlot { tab: outline(&own), bores: own.holes, others, ..self.clone() }
        };
        (0..tops.len()).map(tab).collect()
    }

    /// What a face laid round the tab lies beside: the plate, or the walls a lid lies between, and the other tabs.
    fn beside<'a>(&'a self, plate: &'a Body) -> Result<Cow<'a, Body>> {
        let walls = self.walls.as_ref().unwrap_or(plate);
        if self.others.is_empty() {
            return Ok(Cow::Borrowed(walls));
        }
        let tabs = self.under(&self.others, [0.0, self.depth])?;
        let both = boolean(walls, &tabs, BoolOp::Union)?.ok_or(SlotRefusal::Invalid("a plate and its tabs that join to nothing"))?;
        Ok(Cow::Owned(both))
    }

    /// `regions` of the top plane as a solid, from `top` under it to `bottom`.
    fn under(&self, regions: &[Region2], [top, bottom]: [f64; 2]) -> Result<Body> {
        // into the plate: against the outward normal, whichever way the face's plane is turned
        let [plane_normal, _] = affine::frame_axes(self.plane.y.into(), self.plane.x.into())?;
        let (start, end) = if affine::distance_along([0.0; 3], plane_normal, self.normal) >= 0.0 { (-bottom, -top) } else { (top, bottom) };
        Ok(extrude_planar_regions(&self.plane, regions, start, end)?)
    }

    /// This slot as if the root gap asked, `gap`, lay round the tabs in it: its wall in `plate` and their sides each half the
    /// difference off where they are. The parts stay.
    /// shortcut: by the narrowest place round this tab; upgrade when one off its slot's middle is to have one gap all round.
    ///
    /// # Errors
    /// [`SlotRefusal::Invalid`] for an outline the kernel does not offset (a free-form one); the kernel's failure.
    pub(crate) fn at_gap(&self, plate: &Body, gap: f64) -> Result<Self> {
        let zone = zone()?;
        let half = (gap - affine::loop_distance(&self.tab.outer, &self.hole.outer, zone).unwrap_or(0.0)) / 2.0;
        // (outward: to the right of a loop that turns to the left)
        let moved = |outline: &Loop2, out: f64| -> Result<Loop2> {
            let right = if affine::loop_signed_area(outline)?.sign() == Some(false) { -out } else { out };
            // (a free curve is moved as one curve of its kind: each half of it lies some ten times nearer the true offset)
            let halved = |seg: &Seg2| match seg {
                Seg2::Line { .. } | Seg2::Arc { .. } => vec![*seg],
                free => <[Seg2; 2]>::from(free.split_half()).to_vec(),
            };
            let outline = Loop2 { segs: outline.segs.iter().flat_map(halved).collect() };
            let segs = solidcraft_kernel::offset_loop(&outline, right).map_err(|_| {
                SlotRefusal::Invalid("the root gap asked cannot be laid round a tab of this shape: leave it empty for the gap the parts have")
            })?;
            Ok(Loop2 { segs: segs.into_iter().flatten().collect() })
        };
        let mut slot = self.clone();
        slot.hole.outer = moved(&self.hole.outer, half)?;
        slot.tab.outer = moved(&self.tab.outer, -half)?;
        for other in &mut slot.others {
            other.outer = moved(&other.outer, -half)?;
        }
        // the walls a face on top is laid beside
        let (wide, narrow, op) = if half > 0.0 { (&slot.hole, &self.hole, BoolOp::Cut) } else { (&self.hole, &slot.hole, BoolOp::Union) };
        let strip = planar_regions_boolean(std::slice::from_ref(wide), std::slice::from_ref(narrow), BoolOp::Cut, zone)?;
        if !strip.is_empty() {
            slot.walls = boolean(self.walls.as_ref().unwrap_or(plate), &self.under(&strip, [0.0, self.depth])?, op)?;
        }
        Ok(slot)
    }

    /// The slot less all that stands in it, as regions of the top plane.
    fn clearance(&self) -> Result<Vec<Region2>> {
        let mut stands = vec![self.tab.clone()];
        stands.extend(self.others.iter().map(|r| Region2 { outer: r.outer.clone(), holes: Vec::new() }));
        Ok(planar_regions_boolean(std::slice::from_ref(&self.hole), &stands, BoolOp::Cut, zone()?)?)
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

    /// Whether the tab is round, a disc or a tube, and lies no more than `gap` off a tube round it: `plate`
    /// is narrower beside it than it is deep, on all four sides.
    ///
    /// # Errors
    /// [`SlotRefusal::Invalid`] where there is no plate beside the tab; the kernel's failure.
    pub(crate) fn round_in_tube(&self, plate: &Body, gap: f64) -> Result<bool> {
        let zone = zone()?;
        let segs = &self.tab.outer.segs;
        let Some(&Seg2::Arc { center, radius, .. }) = segs.first() else { return Ok(false) };
        let on_it = |seg: &Seg2| matches!(*seg, Seg2::Arc { center: c, radius: r, .. } if affine::same_circle((center, radius), (c, r), zone));
        if !segs.iter().all(on_it) {
            return Ok(false);
        }
        let centre = self.world(center);
        let [_, first] = affine::orthonormal_axes(self.normal, [1.0, 0.0, 0.0])?;
        for k in 0..4 {
            let away = affine::apply_point(&affine::rotation([0.0; 3], self.normal, f64::from(k) * FRAC_PI_2)?, first);
            let (off, wall) = across_from(plate, self.normal, add(centre, scale(away, radius)), away, 10.0 * zone)?;
            if off > gap || !wall.is_finite() {
                return Ok(false);
            }
            // down through the middle of the wall
            let over = add(add(centre, scale(away, radius + off + 0.5 * wall)), self.normal);
            let hits = plate.face_hits_by_ray(over, scale(self.normal, -1.0))?;
            if !matches!(hits.as_slice(), [top, under, ..] if under.distance - top.distance > wall) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The point `v` of the top plane, in space.
    fn world(&self, v: Vec2) -> [f64; 3] {
        affine::parallelogram_point(self.plane.origin.into(), self.plane.x.into(), self.plane.y.into(), v.x, v.y)
    }
}

fn zone() -> Result<f64> {
    profiles::zone_tolerance().map_err(|e| SlotRefusal::Kernel(KernelError::Failed(format!("zone tolerance: {e}"))))
}

/// Whether `plate`'s face `plate_top` and `tab`'s face `tab_top` are the tops of a tab through a
/// slot in the plate, flush: the plate's face planar, the tab's lying in its plane, and the plate's metal
/// all round the tab there, that face round the room it leaves. The plate's thickness is read down from `at`, a point of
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
    let (Some((outward, _)), Some((tab_outward, tab_regions))) = (regions(plate, plate_top)?, regions(tab, tab_top)?) else {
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
    let Some(hole) = room_round(plate, &plane, outward, tab, tab_top, tab_region)? else {
        return Ok(None);
    };
    // (another flat face of the plate in that plane may be the one round the tab)
    let on_rim = hole.outer.segs.first().map(|seg| seg.point_at(0.0));
    let on_rim = on_rim.map(|v| affine::parallelogram_point(plane.origin.into(), plane.x.into(), plane.y.into(), v.x, v.y));
    let Some(on_rim) = on_rim else { return Ok(None) };
    if plate.closest_to_point(&[plate_top], &[], on_rim)?.is_none_or(|c| c.distance > 10.0 * zone) {
        return Ok(None);
    }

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
    Ok(Some(TabInSlot { plane, normal, hole, tab, depth, walls: None, bores: tab_region.holes.clone(), others: Vec::new() }))
}

/// The slot a tab whose top is its face `tab_top`, `top` in `plane`, stands in, as a region of the plane: the
/// room `plate` leaves round the tab just under its top, `up` the way out of it ([`open_room`]). None where that
/// is open at a side, or the tab's top lies on the plate's metal.
fn room_round(plate: &Body, plane: &Plane, up: [f64; 3], tab: &Body, tab_top: usize, top: &Region2) -> Result<Option<Region2>> {
    let zone = zone()?;
    let on = inner_point(tab, tab_top).ok_or(SlotRefusal::Invalid("a tab's top with no point the kernel can find"))?;
    let under = |by: f64| affine::parallelogram_point(on, up, [0.0; 3], -by, 0.0);
    let across = |way: Vec2| affine::region_extent_along(top, way, zone).map_or(0.0, |(from, to)| to - from);
    let near = across(Vec2::new(1.0, 0.0)) + across(Vec2::new(0.0, 1.0));
    let room = open_room(plate, up, under(OFF_EDGE), OFF_EDGE, under(0.5 * OFF_EDGE), near).map_err(|why| match why {
        PlugRefusal::Kernel(why) => SlotRefusal::Kernel(why),
        why => SlotRefusal::Kernel(KernelError::Failed(why.to_string())),
    })?;
    let Some(room) = room else { return Ok(None) };
    let tops = planar_faces_on(&room, plane, zone)?;
    Ok(tops.into_iter().flat_map(|f| f.regions).find(|r| regions_overlap(r, top, zone) == Some(true)))
}

/// How far off the slot's edge the plate's thickness is read when the gap's edge was picked, and how deep the
/// room round a tab is read under its top (mm).
const OFF_EDGE: f64 = 0.05;

/// The tab through a slot whose gap's edge was picked (pg2, 12 Dec): `edge_part`'s edge, whose
/// faces are `edge_faces`, an edge of the slot's top or of the tab's, `q` the click on it, `other`
/// the part across the gap. Each flat face of the edge is tried as a top with each face of `other`
/// in its plane, the edge's part as the plate, then as the tab ([`tab_in_slot`]); the plate's
/// thickness is read [`OFF_EDGE`] off the slot beside the click. `Some((slot, true))` where the
/// edge's part is the plate: the slot whose rim the edge, through `points`, lies on, of a plate with
/// several (B7-4).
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
/// tab's), away from the middle of the tab's top (a sheet with several tabs has its own middle
/// elsewhere), in the face's plane. None where neither gives a way.
fn beside_slot(plate: &Body, top: usize, tab: &Body, tab_top: usize, q: [f64; 3]) -> Result<Option<[f64; 3]>> {
    let (o, zone) = ([0.0; 3], zone()?);
    let Some(foot) = plate.closest_to_point(&[top], &[], q)? else {
        return Ok(None);
    };
    let Some(near) = tab.closest_to_point(&[tab_top], &[], foot.to)? else {
        return Ok(None);
    };
    // (where the two touch, a click on the rim is a rounding off one of them, in no direction: the slot was
    // read or not by where the rim was clicked, B40-U5. Each of the two points is only as near its place as the
    // kernel's zone tolerance, so the two may lie twice that apart)
    let apart = affine::parallelogram_point(foot.to, near.to, o, -1.0, 0.0);
    let away = match affine::directed_unit(apart).filter(|_| len(apart) > 10.0 * zone) {
        Some(away) => away,
        None => {
            let (Some((_, middle)), Some(n)) = (tab.face_centroid(tab_top)?, plate.face_normal_at(top, foot.to.into())?) else {
                return Ok(None);
            };
            let out = affine::parallelogram_point(foot.to, middle.into(), o, -1.0, 0.0);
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

/// The butt weld round `slot`: the clearance between the slot and the tabs in it filled through the plate, or
/// its lowest `depth` (a partial penetration's `s`), the rest left open over it as in every gap open
/// right through (AlexanderMech, 22 Dec); never past the plate. None where there is no clearance (the tab fills the slot within the zone tolerance): no
/// groove, the weld is a flat mark ([`slot_cap`], flush).
///
/// # Errors
/// [`SlotRefusal::Invalid`] for a depth that is not a size; the kernel's failure.
pub fn slot_groove(slot: &TabInSlot, depth: Option<f64>) -> Result<Option<Body>> {
    let d = depth.map_or(slot.depth, |d| d.min(slot.depth));
    if !(d.is_finite() && d > 0.0) {
        return Err(SlotRefusal::Invalid("a penetration depth that is not finite and positive"));
    }
    let ring = slot.clearance()?;
    if ring.is_empty() {
        return Ok(None);
    }
    slot.under(&ring, [slot.depth - d, slot.depth]).map(Some)
}

/// The edge weld round `slot`: a cap `width` wide over the clearance on top, the clearance left
/// open below, laid along the tab's top edges and round its corners (`corner`). Each side's cap
/// reaches as far onto the tab as onto the plate past the gap on that side (the widest gap to
/// `plate` along the side, read at its ends and middle). With no `width`, the clearance and the plate's thickness (the cap spans what an
/// edge weld's stack would; round a box section at most twice its wall and the clearance, wider asked is
/// cut to that and told; round a tab that is a whole circle, [`ring_cap`]'s). `face`: the cap's face, `None` a convex cap at
/// [`proposed_height`] of the width (the edge weld's). `corner`:
/// the cap run on to a mitre at each of the tab's corners (following the material) or wrapped round them.
///
/// # Errors
/// [`SlotRefusal::Invalid`] for a tab with an elliptic or a free-form side, a side with no plate beside it or a width
/// that is not a size;
/// [`SlotRefusal::CapTooNarrow`] for a cap no wider than the gap; the edge weld's refusals.
pub fn slot_cap(slot: &TabInSlot, plate: &Body, width: Option<f64>, face: Option<EdgeFace>, corner: impl Into<EdgeCorners>) -> Result<Body> {
    slot_cap_told(slot, plate, width, face, corner).map(|cap| cap.body)
}

/// How far out past a convex cap's a cap's toes lie with no width asked: blended ones run on over the parts.
fn run_out(face: Option<EdgeFace>) -> f64 {
    match face {
        Some(EdgeFace::Blended { overlap, .. }) if overlap.is_finite() => overlap.max(0.0),
        _ => 0.0,
    }
}

/// One side of the tab's top, in space.
#[derive(Debug, Clone, Copy)]
enum Side {
    Line {
        a: [f64; 3],
        b: [f64; 3],
    },
    /// From `a` by `turn` (positive) about `axis`, the top's normal (`left`) or back along it.
    /// `bulges`: the centre lies on the tab's side.
    Arc {
        a: [f64; 3],
        centre: [f64; 3],
        axis: [f64; 3],
        turn: f64,
        left: bool,
        bulges: bool,
    },
}

impl Side {
    /// The point at fraction `t` of the side.
    fn at(&self, t: f64) -> Result<[f64; 3]> {
        Ok(match *self {
            Side::Line { a, b } => add(a, scale(sub(b, a), t)),
            Side::Arc { a, centre, axis, turn, .. } => affine::apply_point(&affine::rotation(centre, axis, turn * t)?, a),
        })
    }

    /// The unit way the side runs at its point at fraction `t`.
    fn way(&self, t: f64) -> Result<[f64; 3]> {
        let along = match *self {
            Side::Line { a, b } => sub(b, a),
            Side::Arc { centre, axis, .. } => affine::apply_point(&affine::rotation([0.0; 3], axis, FRAC_PI_2)?, sub(self.at(t)?, centre)),
        };
        affine::directed_unit(along).ok_or(SlotRefusal::Invalid("the tab's top has a side of no length"))
    }

    /// The fraction of the side at its place nearest `p`, a point of the top plane.
    fn nearest(&self, p: [f64; 3]) -> Result<f64> {
        Ok(match *self {
            Side::Line { a, .. } => (affine::distance_along(a, self.way(0.0)?, p) / self.length()).clamp(0.0, 1.0),
            Side::Arc { a, centre, axis, turn, .. } => {
                let (Some(from), Some(to)) = (affine::directed_unit(sub(a, centre)), affine::directed_unit(sub(p, centre))) else { return Ok(0.0) };
                let on = affine::signed_unit_angle(axis, from, to)?.rem_euclid(TAU);
                // (past its end, the nearer of its two ends)
                if on <= turn {
                    on / turn
                } else if on - turn <= TAU - on {
                    1.0
                } else {
                    0.0
                }
            }
        })
    }

    fn length(&self) -> f64 {
        match *self {
            Side::Line { a, b } => len(sub(b, a)),
            Side::Arc { a, centre, turn, .. } => len(sub(a, centre)) * turn,
        }
    }

    /// The side as a piece of the cap's path, from wherever the path has come on it to its point at `t`.
    fn piece(&self, t: f64) -> Result<SeamPiece> {
        let to = self.at(t)?;
        Ok(match *self {
            Side::Line { .. } => SeamPiece::Line { to },
            Side::Arc { centre, left, .. } => SeamPiece::Arc { center: centre, to, turn: if left { Turn::Left } else { Turn::Right } },
        })
    }
}

/// What of `sides`, which follow each other round the tab, lies beside a stretch of the slot's rim, told by its two ends
/// and a point between them: each side by its number and the fractions of it the stretch starts and ends at, in order.
fn beside_stretch(sides: &[Side], [end, between, other]: [[f64; 3]; 3]) -> Result<Vec<(usize, [f64; 2])>> {
    let lengths: Vec<f64> = sides.iter().map(Side::length).collect();
    let round: f64 = lengths.iter().sum();
    let place = |p: [f64; 3]| -> Result<f64> {
        let (mut best, mut before) = ((f64::INFINITY, 0.0), 0.0);
        for (side, length) in sides.iter().zip(&lengths) {
            let t = side.nearest(p)?;
            let off = len(sub(p, side.at(t)?));
            if off < best.0 {
                best = (off, before + t * length);
            }
            before += length;
        }
        Ok(best.1)
    };
    let (a, b, between) = (place(end)?, place(other)?, place(between)?);
    let on = |from: f64, to: f64| (to - from).rem_euclid(round);
    // (the way round from one end to the other that passes the point between)
    let (from, long) = if on(a, between) <= on(a, b) { (a, on(a, b)) } else { (b, on(b, a)) };
    let mut runs = Vec::new();
    for by in [0.0, round] {
        let mut before = by;
        for (i, length) in lengths.iter().enumerate() {
            let (lo, hi) = (from.max(before), (from + long).min(before + length));
            if hi - lo > crate::weld_build::TOUCH {
                runs.push((i, [(lo - before) / length, (hi - before) / length]));
            }
            before += length;
        }
    }
    Ok(runs)
}

/// Unit ways with a dot product past this run the same way.
const SAME_WAY: f64 = 0.9999;

/// The gap from the tab's outline at `on` to `plate` along unit `away`, and the plate's material across
/// behind it (infinite where the ray never leaves it), read `eps` under the top of normal `normal`. In a slot's
/// corner the ray meets its two walls at one point: the metal goes on behind it.
fn across_from(plate: &Body, normal: [f64; 3], on: [f64; 3], away: [f64; 3], eps: f64) -> Result<(f64, f64)> {
    let from = sub(sub(on, scale(away, eps)), scale(normal, eps));
    let hits = plate.face_hits_by_ray(from, away)?;
    let Some(hit) = hits.first() else {
        return Err(SlotRefusal::Invalid("no plate beside a side of the tab"));
    };
    let out = hits.iter().map(|out| out.distance - hit.distance).find(|across| *across > eps);
    Ok(((hit.distance - eps).max(0.0), out.unwrap_or(f64::INFINITY)))
}

/// The circle the tab's top is, as its centre and radius: every side an arc of it, all the way round.
fn whole_circle(sides: &[Side], zone: f64) -> Option<([f64; 3], f64)> {
    let &Side::Arc { a, centre, .. } = sides.first()? else { return None };
    let radius = len(sub(a, centre));
    let mut turned = 0.0;
    for side in sides {
        let &Side::Arc { a, centre: c, turn, bulges: true, .. } = side else { return None };
        if len(sub(c, centre)) > zone || (len(sub(a, c)) - radius).abs() > zone {
            return None;
        }
        turned += turn;
    }
    ((TAU - turned).abs() * radius <= zone).then_some((centre, radius))
}

/// The cap round a tab whose top is a whole circle, a disc or a tube let in flush (W403), in one ring.
/// With no `width`, each part's edge is melted [`EDGE_MELT`] in from the gap, a thinner wall whole, as
/// an edge weld along round ends does; a width past both walls spans them, told; where the ring would
/// close over a solid tab's middle the cap covers it. `beside`: what lies beside the tab, the plate with the other tabs
/// in the slot, and the plate alone; the gap towards another tab asks for no wider cap.
fn ring_cap(slot: &TabInSlot, beside: [&Body; 2], (centre, radius): ([f64; 3], f64), width: Option<f64>, face: Option<EdgeFace>) -> Result<Edge> {
    let zone = zone()?;
    let mut read = gaps_round(slot, beside[0], centre, radius)?;
    if !slot.others.is_empty() {
        let to_plate = gaps_round(slot, beside[1], centre, radius)?;
        let own: Vec<bool> = read.iter().zip(&to_plate).map(|(near, plate)| near.0 >= plate.0 - zone).collect();
        if own.contains(&true) {
            let mut own = own.into_iter();
            read.retain(|_| own.next() == Some(true));
        }
    }
    let ([_, gap], wall) = least_and_widest(&read);
    // the tab's own wall: in to the farthest-out point of its holes, right across where it has none
    let mut bore: Option<f64> = None;
    for seg in slot.bores.iter().flat_map(|h| &h.segs) {
        let out = |v: Vec2| len(sub(slot.world(v), centre));
        let far = match *seg {
            Seg2::Arc { center, radius, .. } => out(center) + radius,
            _ => [0.0, 0.5, 1.0].map(|t| out(seg.point_at(t))).into_iter().fold(0.0, f64::max),
        };
        bore = Some(bore.map_or(far, |b| b.max(far)));
    }
    let own = bore.map_or(2.0 * radius, |bore| radius - bore);
    if own <= zone {
        return Err(SlotRefusal::Invalid("a tab with no wall beside its round side"));
    }
    let across = own + gap + wall;
    let mut notices = Vec::new();
    let toes = match width {
        None => [-(EDGE_MELT + run_out(face)).min(own), gap + (EDGE_MELT + run_out(face)).min(wall)],
        Some(w) if !(w.is_finite() && w > 0.0) => return Err(SlotRefusal::Invalid("a cap width that is not finite and positive")),
        Some(w) if w <= gap + 2.0 * zone => return Err(SlotRefusal::CapTooNarrow { gap, width: w }),
        Some(w) if w >= across - zone => {
            if w > across + zone {
                notices.push(EdgeNotice::Wider { asked: w, spans: across });
            }
            [-own, gap + wall]
        }
        // centred on the gap, moved in where it would pass a wall
        Some(w) => {
            let lo = ((gap - w) / 2.0).max(-own).min(gap + wall - w);
            [lo, lo + w]
        }
    };
    let face = face.unwrap_or(EdgeFace::Convex { height: proposed_height(toes[1] - toes[0]) });
    Ok(Edge { body: ring_weld(centre, slot.normal, radius, toes, face)?, notices })
}

/// The sides of the tab's top in space, in its outline's order, and whether the tab lies to their left about
/// the top's normal (the plate then to their right).
fn sides_of(slot: &TabInSlot) -> Result<(Vec<Side>, bool)> {
    // the tab's outline counter-clockwise in the plane (the kernel's signed area): the tab lies to
    // the left of each side there, the plate to the right
    let Some(ccw) = affine::loop_signed_area(&slot.tab.outer)?.sign() else {
        return Err(SlotRefusal::Invalid("the tab's top has no area"));
    };
    // the plane turned against the top's outward normal mirrors left and right for the cap
    let [plane_normal, _] = affine::frame_axes(slot.plane.y.into(), slot.plane.x.into())?;
    let flipped = affine::distance_along([0.0; 3], plane_normal, slot.normal) < 0.0;
    let tab_left = ccw != flipped;
    let mut sides: Vec<Side> = Vec::new();
    for seg in &slot.tab.outer.segs {
        sides.push(match *seg {
            Seg2::Line { a, b } => Side::Line { a: slot.world(a), b: slot.world(b) },
            Seg2::Arc { center, sweep, .. } => {
                let left = (sweep > 0.0) != flipped;
                Side::Arc {
                    a: slot.world(seg.point_at(0.0)),
                    centre: slot.world(center),
                    axis: if left { slot.normal } else { scale(slot.normal, -1.0) },
                    turn: sweep.abs(),
                    left,
                    bulges: left == tab_left,
                }
            }
            _ => return Err(SlotRefusal::Invalid("a cap round a tab with an elliptic or a free-form side is not built yet")),
        });
    }
    Ok((sides, tab_left))
}

/// The gap to `plate` beside `side` of the tab, the least and the widest of rays square to it from its ends
/// and its middle, and the plate's material across behind it, the narrowest.
fn gap_beside(slot: &TabInSlot, plate: &Body, side: &Side, tab_left: bool) -> Result<([f64; 2], f64)> {
    let zone = zone()?;
    let quarter = affine::rotation([0.0; 3], slot.normal, FRAC_PI_2)?;
    let no_length = SlotRefusal::Invalid("the tab's top has a side of no length");
    let length = side.length();
    if !(length.is_finite() && length > zone) {
        return Err(no_length);
    }
    // the ends taken a little in, off the corners where the walls meet
    let inset = (1e-3_f64).min(0.25 * length) / length;
    let (mut least, mut widest, mut wall) = (f64::INFINITY, 0.0_f64, f64::INFINITY);
    for t in [inset, 0.5, 1.0 - inset] {
        let on = side.at(t)?;
        let (way, out) = match *side {
            Side::Line { a, b } => (affine::apply_point(&quarter, sub(b, a)), !tab_left),
            Side::Arc { centre, bulges, .. } => (sub(on, centre), bulges),
        };
        let way = affine::directed_unit(way).ok_or(no_length.clone())?;
        let (gap, behind) = across_from(plate, slot.normal, on, if out { way } else { scale(way, -1.0) }, 10.0 * zone)?;
        (least, widest, wall) = (least.min(gap), widest.max(gap), wall.min(behind));
    }
    Ok(([least, widest], wall))
}

/// [`gap_beside`] all round a tab that is a whole circle: eight places, the sides and the corners of a
/// square slot round it too.
fn gap_round(slot: &TabInSlot, plate: &Body, centre: [f64; 3], radius: f64) -> Result<([f64; 2], f64)> {
    Ok(least_and_widest(&gaps_round(slot, plate, centre, radius)?))
}

/// The gap at each of the eight places of [`gap_round`], and the plate's material behind it.
fn gaps_round(slot: &TabInSlot, plate: &Body, centre: [f64; 3], radius: f64) -> Result<Vec<(f64, f64)>> {
    let zone = zone()?;
    let [_, first] = affine::orthonormal_axes(slot.normal, [1.0, 0.0, 0.0])?;
    let mut gaps = Vec::new();
    for k in 0..8 {
        let away = affine::apply_point(&affine::rotation([0.0; 3], slot.normal, f64::from(k) * FRAC_PI_4)?, first);
        gaps.push(across_from(plate, slot.normal, add(centre, scale(away, radius)), away, 10.0 * zone)?);
    }
    Ok(gaps)
}

/// The least and the widest of `gaps`, and the narrowest of the material behind them.
fn least_and_widest(gaps: &[(f64, f64)]) -> ([f64; 2], f64) {
    gaps.iter()
        .fold(([f64::INFINITY, 0.0], f64::INFINITY), |([least, widest], wall), &(gap, behind)| ([least.min(gap), widest.max(gap)], wall.min(behind)))
}

/// `fill`, the lowest `depth` of `slot` filled ([`slot_groove`]), with a convex face on it, or one with
/// `blended` toes, laid between the slot's walls (AlexanderMech, 21 Dec: what a welder can lay is built): as wide
/// as the gap beside each side of the tab, `height` high, the edge weld's own height for that width with none.
///
/// # Errors
/// [`SlotRefusal::CrownTooHigh`] for more than half a circle over the narrowest side's gap; [`SlotRefusal::Invalid`]
/// where the face would not reach the wall beside a side, a corner of the slot is rounder than the tab's, a round
/// side of the tab ends in a corner, or for a free-form side; the kernel's failure.
pub(crate) fn slot_crowned(slot: &TabInSlot, plate: &Body, fill: &Body, depth: f64, height: Option<f64>, blended: bool) -> Result<Body> {
    let mut low = slot.clone();
    low.plane.origin = sub(slot.plane.origin.into(), scale(slot.normal, slot.depth - depth)).into();
    crowned(&low, &*slot.beside(plate)?, fill, height, blended)
}

/// `fill`, a plug round a part standing in the hole of `plate`, with a convex face `height` high on its top,
/// record face `face` facing `up`, between the hole's walls and that part.
///
/// # Errors
/// Those of [`slot_crowned`]; [`SlotRefusal::Invalid`] where the top is not one ring round one part.
pub(crate) fn plug_crowned(fill: &Body, face: usize, up: [f64; 3], plate: &Body, height: f64) -> Result<Body> {
    let no_ring = SlotRefusal::Invalid("the weld's top is not one ring round one part");
    let Some(plane) = fill.planar_face(face) else { return Err(no_ring) };
    let regions = planar_faces_on(fill, &plane, zone()?)?.into_iter().find(|p| p.face == face).map(|p| p.regions).unwrap_or_default();
    let [Region2 { outer, holes }] = &regions[..] else { return Err(no_ring) };
    let [tab] = &holes[..] else { return Err(no_ring) };
    let whole = |outer: &Loop2| Region2 { outer: outer.clone(), holes: Vec::new() };
    let slot = TabInSlot { plane, normal: up, hole: whole(outer), tab: whole(tab), depth: 0.0, walls: None, bores: Vec::new(), others: Vec::new() };
    crowned(&slot, plate, fill, Some(height), false)
}

/// `fill` with a face between the tab and the slot's walls on it, in the plane of `slot`: [`slot_crowned`].
///
/// shortcut: one height all round, by the narrowest gap, and each side's face as wide as its gap at its narrowest;
/// upgrade if a tab far off its slot's middle needs more on its wide sides.
fn crowned(slot: &TabInSlot, plate: &Body, fill: &Body, height: Option<f64>, blended: bool) -> Result<Body> {
    let zone = zone()?;
    let (sides, tab_left) = sides_of(slot)?;
    let circle = whole_circle(&sides, zone);
    let gaps = match circle {
        Some((centre, radius)) => vec![gap_round(slot, plate, centre, radius)?.0],
        None => sides.iter().map(|side| Ok(gap_beside(slot, plate, side, tab_left)?.0)).collect::<Result<Vec<_>>>()?,
    };
    let open = |g: &[f64; 2]| g[1] > zone;
    // sides that run on into each other round an arc take one width, the least gap (between the rays too)
    let one_width = sides.iter().any(|side| matches!(side, Side::Arc { .. }));
    let nearest = if one_width { affine::loop_distance(&slot.tab.outer, &slot.hole.outer, zone) } else { None };
    let least = gaps.iter().filter(|g| open(g)).map(|g| g[0]).chain(nearest).fold(f64::INFINITY, f64::min);
    // (a side that lies against its wall has none)
    let widths: Vec<f64> = gaps
        .iter()
        .map(|g| {
            if !open(g) {
                g[1]
            } else if one_width {
                least
            } else {
                g[0]
            }
        })
        .collect();
    let narrowest = widths.iter().copied().filter(|w| *w > zone).fold(f64::INFINITY, f64::min);
    if !narrowest.is_finite() {
        return Err(SlotRefusal::Invalid("no gap round the tab to lay a face in"));
    }
    // (a strip as narrow as a built bead's accuracy may stay flat beside it; round a pin the corners of a square
    // hole do)
    let short = |(g, w): (&[f64; 2], &f64)| open(g) && (*w <= zone || (circle.is_none() && g[0] - w > ACCURACY));
    if gaps.iter().zip(&widths).any(short) {
        return Err(SlotRefusal::Invalid("a face that does not reach the wall beside every side of the tab"));
    }
    // whether the walls run along the tab all the way round
    let even = gaps.iter().all(|g| g[1] - g[0] <= zone) && (circle.is_some() || slot.hole.outer.segs.len() == sides.len());
    // higher than half a circle a face bulges into the walls (Q135)
    let fits = narrowest / 2.0;
    let height = height.unwrap_or(proposed_height(narrowest));
    if height > fits + zone {
        return Err(SlotRefusal::CrownTooHigh { fits });
    }
    let face = if blended { EdgeFace::Blended { height, overlap: 0.0 } } else { EdgeFace::Convex { height } };

    let mut pieces = Vec::new();
    if let Some((centre, radius)) = circle {
        pieces.push(ring_weld(centre, slot.normal, radius, [0.0, narrowest], face)?);
    } else {
        let quarter = affine::rotation([0.0; 3], slot.normal, FRAC_PI_2)?;
        let dot = |a: [f64; 3], b: [f64; 3]| affine::distance_along([0.0; 3], a, b);
        // off the tab, to the left of a side or to its right
        let out = if tab_left { -1.0 } else { 1.0 };
        // where sides `i` and `j` meet, in that order: from the tab's corner to the slot's, and the way on
        // square to that. None where one runs on into the other, or lies against its wall.
        let corner = |i: usize, j: usize| -> Result<Option<([f64; 3], [f64; 3])>> {
            let (t1, t2) = (sides[i].way(1.0)?, sides[j].way(0.0)?);
            let c = dot(t1, t2);
            if c > SAME_WAY || widths[i] <= zone || widths[j] <= zone {
                return Ok(None);
            }
            if c < -SAME_WAY {
                return Err(SlotRefusal::Invalid("a side of the tab that turns back on itself"));
            }
            let off = |t: [f64; 3], w: f64| scale(affine::apply_point(&quarter, t), out * w / (1.0 - c * c));
            let across = add(off(t1, widths[i] - c * widths[j]), off(t2, widths[j] - c * widths[i]));
            // (a milled slot's round corner lies nearer the tab's than its sides do: the face would end there in a step)
            if !even {
                let at = add(sides[i].at(1.0)?, across);
                let along = |way: Vec3| affine::distance_along(slot.plane.origin.into(), way.into(), at);
                let v = Vec2::new(along(slot.plane.x), along(slot.plane.y));
                let on = |seg: &Seg2| affine::segment_distance(seg, v).is_some_and(|d| d <= zone);
                if affine::loop_holds(&slot.hole.outer, v) == Some(false) && !slot.hole.outer.segs.iter().any(on) {
                    return Err(SlotRefusal::Invalid("a corner of the slot rounder than the tab's"));
                }
            }
            let on = affine::directed_unit(affine::apply_point(&quarter, across));
            let on = on.ok_or(SlotRefusal::Invalid("a corner of the tab with no gap outside it"))?;
            Ok(Some((across, if dot(on, add(t1, t2)) < 0.0 { scale(on, -1.0) } else { on })))
        };
        let n = sides.len();
        for (i, side) in sides.iter().enumerate() {
            let width = widths[i];
            if width <= zone {
                continue;
            }
            // run on past each corner and cut there, on the line to the slot's own corner
            let (mut from, mut to) = (side.at(0.0)?, side.at(1.0)?);
            let mut cuts = Vec::new();
            for (at_end, met) in [(false, corner((i + n - 1) % n, i)?), (true, corner(i, (i + 1) % n)?)] {
                let Some((across, on)) = met else { continue };
                if matches!(side, Side::Arc { .. }) {
                    return Err(SlotRefusal::Invalid("a round side of the tab that ends in a corner"));
                }
                let past = len(across) + width;
                let at = if at_end { to } else { from };
                let way = if at_end { on } else { scale(on, -1.0) };
                cuts.push((at, way, scale(across, 1.0 / len(across)), 2.0 * (past + height)));
                let run_on = scale(side.way(0.0)?, past);
                if at_end { to = add(to, run_on) } else { from = sub(from, run_on) }
            }
            let path = vec![if matches!(side, Side::Line { .. }) { SeamPiece::Line { to } } else { side.piece(1.0)? }];
            let across = vec![if tab_left { [-width, 0.0] } else { [0.0, width] }];
            let mut piece = edge_weld(&EdgeWeld { start: from, path, normal: slot.normal, across, face })?.body;
            for (at, way, across, r) in cuts {
                piece = boolean(&piece, &past(at, way, across, slot.normal, r)?, BoolOp::Cut)?
                    .ok_or(SlotRefusal::Invalid("a side of the tab shorter than its corners"))?;
            }
            pieces.push(piece);
        }
    }
    let mut crown = if pieces.len() == 1 { pieces.remove(0) } else { union_all(&pieces.iter().collect::<Vec<_>>())? };

    // what would lie in a wall is cut off, where neither the walls run along the tab all the way round nor the face
    // is as wide as the least gap of them all
    if !even && nearest.is_none() {
        let ring = slot.clearance()?;
        let room = extrude_planar_regions(&slot.plane, &ring, -(height + 1.0), height + 1.0)?;
        crown = boolean(&crown, &room, BoolOp::Intersect)?.ok_or(SlotRefusal::Invalid("a face that lies in the walls"))?;
    }
    boolean(fill, &crown, BoolOp::Union)?.ok_or(SlotRefusal::Invalid("a fill and its face that join to nothing"))
}

/// Where the sides beside round corner `i` of the tab would meet if it were sharp: both straight and
/// running on into it. None for any other side, and near a half turn, where they run side by side.
fn sharp_corner(sides: &[Side], i: usize) -> Result<Option<[f64; 3]>> {
    let n = sides.len();
    let (before, after) = ((i + n - 1) % n, (i + 1) % n);
    let (Some(&Side::Arc { a, centre, axis, turn, .. }), Some(&Side::Line { a: a0, b: b0 }), Some(&Side::Line { a: a1, b: b1 })) =
        (sides.get(i), sides.get(before), sides.get(after))
    else {
        return Ok(None);
    };
    if before == after || turn > 0.9 * PI {
        return Ok(None);
    }
    let quarter = affine::rotation([0.0; 3], axis, FRAC_PI_2)?;
    let runs_on = |arc: [f64; 3], from: [f64; 3], to: [f64; 3]| {
        let ways = (affine::directed_unit(sub(arc, centre)), affine::directed_unit(sub(to, from)));
        matches!(ways, (Some(r), Some(d)) if affine::distance_along([0.0; 3], affine::apply_point(&quarter, r), d) > SAME_WAY)
    };
    let side = Side::Arc { a, centre, axis, turn, left: true, bulges: true };
    if !(runs_on(a, a0, b0) && runs_on(side.at(1.0)?, a1, b1)) {
        return Ok(None);
    }
    Ok(Some(add(centre, scale(sub(side.at(0.5)?, centre), 1.0 / (turn / 2.0).det_cos()))))
}

/// The corners of `cap`, laid round `slot`, that were wrapped only for being sharp (as `corners` say) and leave the
/// clearance open: the slot's own corner lies farther out than the wrap reaches (at 45 degrees where the cap goes
/// less than 1.6 times the gap past it). A mitre covers it.
fn open_corners(slot: &TabInSlot, cap: &Edge, corners: &EdgeCorners) -> Result<Vec<[f64; 3]>> {
    use crate::weld_edge::EdgeCorner;
    let turned: Vec<([f64; 3], EdgeCorner)> =
        cap.notices.iter().filter_map(|n| if let EdgeNotice::Corner { at, corner, .. } = n { Some((*at, *corner)) } else { None }).collect();
    let unasked = |(at, corner): ([f64; 3], EdgeCorner)| corner == EdgeCorner::Wrap && corners.mitred_unasked(at);
    if !turned.iter().any(|&c| unasked(c)) {
        return Ok(Vec::new());
    }
    // (a slot's corner is where its sides meet, or halfway round the arc between them)
    let points: Vec<[f64; 3]> = slot.hole.outer.segs.iter().flat_map(|seg| [0.0, 0.5].map(|t| slot.world(seg.point_at(t)))).collect();
    let faces: Vec<usize> = (0..cap.body.face_count()).collect();
    let mut open = Vec::new();
    for (p, near) in points.iter().zip(cap.body.closest_to_points(&faces, &points)?) {
        if near.is_none_or(|near| near.distance <= crate::weld_build::CORNER_SAME_MM) {
            continue;
        }
        let corner = turned.iter().copied().min_by(|a, b| len(sub(a.0, *p)).total_cmp(&len(sub(b.0, *p))));
        open.extend(corner.filter(|&c| unasked(c)).map(|c| c.0));
    }
    Ok(open)
}

/// [`slot_cap`] with what the edge weld tells of it: each corner of the tab as it turns there
/// (pg2 W2, for the Weld panel to draw).
///
/// Round a tab with round sides the cap keeps one width and turns with them; a round corner tighter
/// than the cap's toe is turned as a sharp one (`corner`); between round ends that leave no room for
/// the toes asked it is as wide as fits, told. A corner wrapped only for being sharp is mitred where the wrap
/// leaves the slot's corner open.
///
/// # Errors
/// Those of [`slot_cap`].
pub fn slot_cap_told(slot: &TabInSlot, plate: &Body, width: Option<f64>, face: Option<EdgeFace>, corner: impl Into<EdgeCorners>) -> Result<Edge> {
    cap_laid(slot, plate, width, face, corner.into(), None)
}

/// The part of [`slot_cap`]'s cap that lies beside a `stretch` of the slot's rim (its two ends and a point between them), its
/// ends square: laid along that stretch alone (W789).
///
/// # Errors
/// Those of [`slot_cap`]; [`SlotRefusal::Invalid`] for a tab that is a whole circle and a stretch of no length.
pub(crate) fn slot_cap_beside(
    slot: &TabInSlot,
    plate: &Body,
    width: Option<f64>,
    face: Option<EdgeFace>,
    corners: EdgeCorners,
    stretch: [[f64; 3]; 3],
) -> Result<Body> {
    cap_laid(slot, plate, width, face, corners, Some(stretch)).map(|cap| cap.body)
}

/// [`slot_cap_told`], all round the tab or beside a `stretch` of the slot's rim ([`slot_cap_beside`]).
fn cap_laid(
    slot: &TabInSlot,
    plate: &Body,
    width: Option<f64>,
    face: Option<EdgeFace>,
    corners: EdgeCorners,
    stretch: Option<[[f64; 3]; 3]>,
) -> Result<Edge> {
    let zone = zone()?;
    let walls = slot.walls.as_ref().unwrap_or(plate);
    let beside = slot.beside(plate)?;
    let plate: &Body = &beside;
    let (mut sides, tab_left) = sides_of(slot)?;
    if let Some(circle) = whole_circle(&sides, zone) {
        if stretch.is_some() {
            return Err(SlotRefusal::Invalid("a length of the cap round a round tab"));
        }
        return ring_cap(slot, [plate, walls], circle, width, face);
    }
    // from the middle of a straight side where there is one, so every corner lies inside the path
    let straight = sides.iter().position(|s| matches!(s, Side::Line { .. })).unwrap_or(0);
    sides.rotate_left(straight);
    let curved = sides.iter().any(|s| matches!(s, Side::Arc { .. }));
    if sides.len() < 2 || (sides.len() < 3 && !curved) {
        return Err(SlotRefusal::Invalid("the tab's top has fewer than three sides"));
    }
    // the gap beside each side: the widest of rays square to it, away from the tab, from its ends
    // and its middle, just under the top (a slot wall that tapers is widest at an end)
    // (and the plate's material across beside it, the narrowest: a box's rim round a let-in lid is
    // a wall's thickness, however tall the wall below it)
    let read = sides.iter().map(|side| gap_beside(slot, plate, side, tab_left)).collect::<Result<Vec<_>>>()?;
    // (the gap towards another tab in the slot is that side's own and asks for no wider cap: where the cap is wide
    // enough it lies across it, one strip with that tab's, else as far out as towards the plate)
    let mut towards = vec![false; sides.len()];
    if !slot.others.is_empty() {
        for (side, (towards, (gap, _))) in sides.iter().zip(towards.iter_mut().zip(&read)) {
            *towards = gap[0] < gap_beside(slot, walls, side, tab_left)?.0[0] - zone;
        }
        if towards.iter().all(|t| *t) {
            towards.fill(false);
        }
    }
    let to_plate: Vec<bool> = towards.iter().map(|t| !t).collect();
    let mut gaps: Vec<f64> = read.iter().zip(&to_plate).map(|((gap, _), to_plate)| gap[usize::from(*to_plate)]).collect();
    let asked = width;
    // the tab's own wall beside its outline, a box section's: no toe lies past it, over the bore
    let own = slot.bores.iter().filter_map(|bore| affine::loop_distance(&slot.tab.outer, bore, zone)).fold(f64::INFINITY, f64::min);
    if own <= zone {
        return Err(SlotRefusal::Invalid("a tab with no wall beside its sides"));
    }
    let toe = |of: &[bool]| {
        let wall = read.iter().zip(of).filter(|(_, of)| **of).map(|(side, _)| side.1).fold(f64::INFINITY, f64::min);
        (slot.depth.min(wall) / 2.0 + run_out(face)).min(wall).min(own)
    };
    let widest = |of: &[bool]| gaps.iter().zip(of).filter(|(_, of)| **of).map(|(gap, _)| *gap).fold(0.0, f64::max);
    let alone = asked.unwrap_or(widest(&to_plate) + 2.0 * toe(&to_plate));
    // the sides the cap lies right across the gap of
    let over: Vec<bool> = gaps.iter().zip(&to_plate).map(|(gap, to_plate)| *to_plate || gap + 2.0 * zone < alone).collect();
    // (round sides take one gap all round)
    let widest = widest(if curved { &over } else { &to_plate });
    let mut width = asked.unwrap_or(widest + 2.0 * toe(&over));
    if !(width.is_finite() && width > 0.0) {
        return Err(SlotRefusal::Invalid("a cap width that is not finite and positive"));
    }
    if width <= widest + 2.0 * zone {
        return Err(SlotRefusal::CapTooNarrow { gap: widest, width });
    }
    let mut notices = Vec::new();
    let spans = widest + 2.0 * own;
    if width > spans + zone {
        notices.push(EdgeNotice::Wider { asked: width, spans });
        width = spans;
    }
    for (gap, to_plate) in gaps.iter_mut().zip(&to_plate) {
        if !to_plate && *gap + 2.0 * zone >= width {
            *gap = widest;
        }
    }
    if curved {
        // one gap all round, the widest: the sections of sides that run on into each other match
        gaps.fill(widest);
        // how far a toe may lie from the gap inside each arc before it passes the arc's centre
        let mut rounds = Vec::new();
        for (i, side) in sides.iter().enumerate() {
            if let Side::Arc { a, centre, bulges, .. } = *side {
                let radius = len(sub(a, centre));
                rounds.push((i, if bulges { radius } else { radius - widest }, sharp_corner(&sides, i)?));
            }
        }
        // a round end that is no corner of two straight sides: the toes stay the flush mark's
        // thickness off its middle, so that the cap stays one ring
        let room = rounds.iter().filter(|r| r.2.is_none()).map(|r| r.1).fold(f64::INFINITY, f64::min);
        let fits = widest + 2.0 * (room - FLUSH_MARK.min(room / 2.0));
        if width > fits {
            if fits <= widest + 2.0 * zone {
                return Err(EdgeRefusal::ArcTighterThanCap { piece: 0 }.into());
            }
            // (told once, as narrow as it is laid)
            notices = asked.map(|asked| EdgeNotice::Wider { asked, spans: fits }).into_iter().collect();
            width = fits;
        }
        // shortcut: a round corner the toe passes the centre of is turned as the sharp corner of its
        // two sides; upgrade if a cap much wider than such a corner's radius looks wrong there
        let toe = 0.5 * (width - widest);
        let n = sides.len();
        for &(i, room, sharp) in rounds.iter().rev() {
            let Some(at) = sharp.filter(|_| toe >= room - zone) else { continue };
            if let Some(Side::Line { b, .. }) = sides.get_mut((i + n - 1) % n) {
                *b = at;
            }
            if let Some(Side::Line { a, .. }) = sides.get_mut((i + 1) % n) {
                *a = at;
            }
        }
        let gone: Vec<usize> = rounds.iter().filter(|r| r.2.is_some() && toe >= r.1 - zone).map(|r| r.0).collect();
        let mut i = 0;
        sides.retain(|_| (!gone.contains(&i), i += 1).0);
        gaps.truncate(sides.len());
    }
    // toes to the path's left: the plate's side is the right one when the tab is on the left
    let across_of = |gap: f64| {
        let on_tab = (0.5 * (width - gap)).min(own);
        if tab_left { [on_tab - width, on_tab] } else { [-on_tab, width - on_tab] }
    };
    let (start, path, across) = if let Some(stretch) = stretch {
        let runs = beside_stretch(&sides, stretch)?;
        let Some(&(first, [from, _])) = runs.first() else {
            return Err(SlotRefusal::Invalid("a length of the cap that is none"));
        };
        let path = runs.iter().map(|&(i, [_, to])| sides[i].piece(to)).collect::<Result<Vec<SeamPiece>>>()?;
        (sides[first].at(from)?, path, runs.iter().map(|&(i, _)| across_of(gaps[i])).collect())
    } else {
        // from the middle of the first side round to it again, so every corner lies inside the path
        let (Some(first), Some(&gap)) = (sides.first(), gaps.first()) else {
            return Err(SlotRefusal::Invalid("the tab's top has fewer than three sides"));
        };
        let mut path = sides.iter().map(|side| side.piece(1.0)).collect::<Result<Vec<SeamPiece>>>()?;
        path.push(first.piece(0.5)?);
        let mut across: Vec<[f64; 2]> = gaps.iter().map(|&g| across_of(g)).collect();
        across.push(across_of(gap));
        (first.at(0.5)?, path, across)
    };
    let face = face.unwrap_or(EdgeFace::Convex { height: proposed_height(width) });
    let weld = EdgeWeld { start, path, normal: slot.normal, across, face };
    let mut cap = edge_weld_cornered(&weld, [EdgeEnd::Square; 2], corners.clone())?;
    // (where the corners cannot be read the cap stays wrapped as it is built)
    let open = open_corners(slot, &cap, &corners).unwrap_or_default();
    if !open.is_empty() {
        let mitred = open.into_iter().map(|at| (at, crate::weld_edge::EdgeCorner::Material));
        let at = corners.at.iter().copied().chain(mitred).collect();
        // (a mitre that does not build: wrapped as it is)
        if let Ok(closed) = edge_weld_cornered(&weld, [EdgeEnd::Square; 2], EdgeCorners { at, ..corners }) {
            cap = closed;
        }
    }
    cap.notices.extend(notices);
    Ok(cap)
}

#[cfg(test)]
#[path = "weld_tab_slot_tests.rs"]
mod tests;
