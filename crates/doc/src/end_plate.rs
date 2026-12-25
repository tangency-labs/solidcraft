//! Endplate Connectors: a reusable end plate type applied to many frame member ends, each end
//! getting an end plate (and a face plate when the type has one) drilled with the type's holes.
use crate::expr::{Kind, Value};
use crate::{DocError, Document, Expr, Feature, FeatureKind, ModelBody, ModelState, PlaneRef, Result, frame};
use cad_geom::det::DetMath;
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{self as kernel, Body, BoolOp};
use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};

/// Most ends one Endplate Connector fits.
pub const MAX_ENDS: usize = 256;
/// Most holes one Endplate Connector has.
pub const MAX_HOLES: usize = 64;
/// Plate sizes closer than this (mm) are the same: points merge, and a corner chamfer or slot
/// this near a limit snaps to it, so the kernel never gets a sub-micron edge.
const TOL: f64 = 1e-6;

#[cfg(test)]
thread_local! {
    /// How many plates [`plate_solid`] has built (not given again) on this thread.
    static PLATE_SOLIDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many plates [`plate_solid`] was asked for (built or given again) on this thread.
    static PLATE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// One fitted end: the member's planar end face, the member, and its number in the plate names
/// (`EP-1.3`), kept when other ends are removed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct End {
    pub plane: PlaneRef,
    pub member: crate::end_cap::Member,
    pub number: u32,
    /// How far this end's plates are turned in their plane about the profile's centre, in degrees,
    /// anticlockwise seen from outside the member. The member stays where it is.
    #[serde(default, skip_serializing_if = "crate::document::is_zero")]
    pub turn: f64,
}

/// A plate's chamfers, mm; 0 = none. What a person reads as Top is each plate's z = 0 face: on the
/// end plate, the tube side (the face welded to the member); on the face plate, the side against
/// the end plate. Bottom is the opposite face of each plate (z = t). The field names are older
/// and kept for files: `top` (the outline's edges at z = t) is the Bottom Chamfer, `bottom` (at
/// z = 0) the Top Chamfer; `hole_top` is the Hole Bottom Chamfer and `hole_bottom` the Hole Top
/// Chamfer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Chamfers {
    #[walk(length = "Corner Chamfer")]
    pub corner: Expr,
    #[walk(length = "Bottom Chamfer")]
    pub top: Expr,
    #[walk(length = "Top Chamfer")]
    pub bottom: Expr,
    #[walk(length = "Hole Bottom Chamfer")]
    pub hole_top: Expr,
    #[walk(length = "Hole Top Chamfer")]
    pub hole_bottom: Expr,
}

/// A plate's outline in the end face's plane (from the profile's centre, along its x and y),
/// thickness, hole diameter and chamfers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Plate {
    #[walk(length = "X0")]
    pub x0: Expr,
    #[walk(length = "X1")]
    pub x1: Expr,
    #[walk(length = "Y0")]
    pub y0: Expr,
    #[walk(length = "Y1")]
    pub y1: Expr,
    #[walk(length = "Thickness")]
    pub thickness: Expr,
    /// The hole diameter. None: on the end plate, the bolt's clearance hole ([`clearance`]: ISO
    /// 273 medium below M12, the bolt + 2 mm from M12 up); on the face plate, the end plate's hole
    /// diameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Hole Diameter")]
    pub hole: Option<Expr>,
    /// The Hole Edge Limit: the least distance from a hole's edge to the plate's edge. A rule for
    /// editing and the checks; it changes no geometry. None: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Hole Edge Limit")]
    pub edge_limit: Option<Expr>,
    pub chamfer: Chamfers,
}

/// A hole's centre on the plate, and whether its slot (if any) runs along y.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Hole {
    #[walk(length = "Hole X")]
    pub x: Expr,
    #[walk(length = "Hole Y")]
    pub y: Expr,
    #[serde(default)]
    pub vertical: bool,
}

/// The face plate: its own outline, thickness, chamfers and hole diameter, and its own slot
/// length (0 = round holes), at the type's hole positions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct FacePlate {
    pub plate: Plate,
    #[walk(length = "Slot")]
    pub slot: Expr,
}

/// The mating surface: holes through the member face each end plate bolts to (found at each
/// evaluation, never stored), at the type's hole positions, with their own diameter, slot length
/// (0 = round holes) and chamfers. Never set together with a face plate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Mating {
    /// The hole diameter. None: the end plate's hole diameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Hole Diameter")]
    pub hole: Option<Expr>,
    #[walk(length = "Slot")]
    pub slot: Expr,
    /// The chamfer on the face against the end plate.
    #[walk(length = "Hole Top Chamfer")]
    pub hole_top: Expr,
    /// The chamfer where the hole leaves the member (a tube: the far wall's outside).
    #[walk(length = "Hole Bottom Chamfer")]
    pub hole_bottom: Expr,
}

/// The profile axis an end's cut tilts about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum TiltAxis {
    X,
    Y,
}

/// Which ends fit the type, from the first end picked: the member's profile, the angle (rad,
/// 0..π/2) between the end face's normal and the member's axis, the profile axis it tilts about,
/// and which way the face slopes (only for a profile not symmetric about that axis).
///
/// A fingerprint, not an input: it holds the profile with its dimensions as plain resolved
/// numbers, captured when the type is made, and is not editable. So it walks nothing: no
/// parameters, references or geometry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub profile: crate::frame::MemberProfile,
    pub tilt: f64,
    pub axis: TiltAxis,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign: Option<i8>,
}

impl crate::walk::Walk for Variant {}

/// A plate's numbers, evaluated (mm). `ch` = [corner, top, bottom, hole_top, hole_bottom];
/// `limit` the Hole Edge Limit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateNums {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    pub t: f64,
    pub hole: f64,
    pub slot: f64,
    pub limit: f64,
    pub ch: [f64; 5],
}

/// A hole's centre on the plate, evaluated, and whether its slot runs along y.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoleAt {
    pub x: f64,
    pub y: f64,
    pub vertical: bool,
}

/// The ends of a hole's slot centreline, `slot` apart (the same point twice for a round hole).
pub(crate) fn slot_ends(h: &HoleAt, slot: f64) -> (Vec2, Vec2) {
    let half = if h.vertical { Vec2::new(0.0, slot / 2.0) } else { Vec2::new(slot / 2.0, 0.0) };
    let c = Vec2::new(h.x, h.y);
    (c - half, c + half)
}

/// A hole's clockwise loop: a circle of radius `r` round `a` when `a == b`, else the stadium
/// round the centreline `a`–`b` (two lines and two half circles).
pub(crate) fn hole_loop(a: Vec2, b: Vec2, r: f64) -> Loop2 {
    if a.dist(b) < TOL {
        return Loop2::circle(a, r).reversed();
    }
    let along = (b - a).angle();
    let side = |c: Vec2, angle: f64| c + Vec2::new(angle.det_cos(), angle.det_sin()) * r;
    let (right, left) = (along - FRAC_PI_2, along + FRAC_PI_2);
    Loop2 {
        segs: vec![
            Seg2::Line { a: side(a, right), b: side(b, right) },
            Seg2::Arc { center: b, radius: r, start: right, sweep: PI },
            Seg2::Line { a: side(b, left), b: side(a, left) },
            Seg2::Arc { center: a, radius: r, start: left, sweep: PI },
        ],
    }
    .reversed()
}

/// The plate as a region in plate coordinates: its outline with 45° corner chamfers of `ch[0]`
/// (counter-clockwise), less a round hole of diameter `hole` at each of `holes`, or a slot
/// `slot` long centre to centre (clockwise). Refuses a plate under 1 mm across, a corner
/// chamfer over half its shorter side, a negative Hole Edge Limit, more than [`MAX_HOLES`] holes, and holes that cross the
/// plate's edge or each other, naming them by number from 1.
pub fn plate_region(p: &PlateNums, holes: &[HoleAt]) -> Result<Region2> {
    let invalid = DocError::Invalid;
    let sane = |v: &f64| v.is_finite() && v.abs() <= 1e6;
    if ![p.x0, p.x1, p.y0, p.y1, p.hole, p.slot, p.limit].iter().chain(&p.ch).all(sane) || !holes.iter().all(|h| sane(&h.x) && sane(&h.y)) {
        return Err(invalid("the plate's sizes and hole positions must be finite numbers of at most 1000000 mm".into()));
    }
    let (w, h) = (p.x1 - p.x0, p.y1 - p.y0);
    if w < 1.0 || h < 1.0 {
        return Err(invalid(format!("the plate must be at least 1 mm each way (it is {} × {} mm)", frame::short(w), frame::short(h))));
    }
    let half = w.min(h) / 2.0;
    let c = match p.ch[0] {
        c if c.abs() < TOL => 0.0,
        c if (c - half).abs() < TOL => half,
        c => c,
    };
    if !(0.0..=half).contains(&c) {
        return Err(invalid(format!(
            "the corner chamfer ({} mm) must be from 0 to half the plate's shorter side ({} mm)",
            frame::short(c),
            frame::short(half)
        )));
    }
    if p.hole <= 0.0 {
        return Err(invalid("the hole diameter must be more than 0".into()));
    }
    if p.limit < 0.0 {
        return Err(invalid("the Hole Edge Limit can't be negative".into()));
    }
    let slot = if p.slot.abs() < TOL { 0.0 } else { p.slot };
    if slot < 0.0 {
        return Err(invalid("the slot length can't be negative".into()));
    }
    if holes.len() > MAX_HOLES {
        return Err(invalid(format!("a plate has at most {MAX_HOLES} holes")));
    }
    let (x0, x1, y0, y1) = (p.x0, p.x1, p.y0, p.y1);
    let mut pts: Vec<Vec2> = [(x0 + c, y0), (x1 - c, y0), (x1, y0 + c), (x1, y1 - c), (x1 - c, y1), (x0 + c, y1), (x0, y1 - c), (x0, y0 + c)]
        .into_iter()
        .map(|(x, y)| Vec2::new(x, y))
        .collect();
    // No chamfer, or one of half a side: corners that coincide become one.
    pts.dedup_by(|a, b| a.dist(*b) < TOL);
    if let (Some(first), Some(last)) = (pts.first(), pts.last())
        && pts.len() > 1
        && first.dist(*last) < TOL
    {
        pts.pop();
    }
    let outer = Loop2::polygon(&pts);
    let r = p.hole / 2.0;
    let ends: Vec<(Vec2, Vec2)> = holes.iter().map(|h| slot_ends(h, slot)).collect();
    // The outline is convex, so a hole is inside it when both ends of its centreline are more
    // than `r` inside every edge (on its left: the outline runs counter-clockwise).
    for (i, (a, b)) in ends.iter().enumerate() {
        let inside = outer.segs.iter().all(|s| match *s {
            Seg2::Line { a: s0, b: s1 } => kernel::planar::left_normal_between(s0.into(), s1.into())
                .is_some_and(|[nx, ny]| [a, b].iter().all(|q| along(s0.extend(0.0), Vec3::new(nx, ny, 0.0), q.extend(0.0)) > r + TOL)),
            _ => true,
        });
        if !inside {
            return Err(invalid(format!("Hole {} crosses the plate's edge", i + 1)));
        }
    }
    for (i, (a, b)) in ends.iter().enumerate() {
        for (j, (c, d)) in ends.iter().enumerate().skip(i + 1) {
            if seg_dist(*a, *b, *c, *d) <= 2.0 * r + TOL {
                return Err(invalid(format!("Holes {} and {} overlap", i + 1, j + 1)));
            }
        }
    }
    Ok(Region2 { outer, holes: ends.iter().map(|(a, b)| hole_loop(*a, *b, r)).collect() })
}

/// The plate as a solid in plate coordinates: [`plate_region`] extruded from the face against
/// the member (z = 0, the Top a person reads) to the face away from it (z = `t`, the Bottom),
/// with its edge chamfers (`ch[1]`, the field `top` shown as Bottom Chamfer, on the outline at
/// z = t; `ch[2]`, the field `bottom` shown as Top Chamfer, at z = 0) and hole chamfers (`ch[3]`,
/// `ch[4]` the same way). Refuses chamfers that are negative or add up to the plate's thickness
/// or more. The same numbers give the same solid, so one built lately for them is given again
/// ([`PLATES_KEPT`]): an edit evaluates every connector after it again, and a hole tool or a
/// symmetric plate's other hand often has a plate's numbers already. The parts `removed` (plate
/// coordinates) are cut off, with what they take of a hole; the new edges get the edge chamfers.
pub fn plate_solid(p: &PlateNums, holes: &[HoleAt], removed: &[Region2]) -> Result<solidcraft_kernel::Body> {
    #[cfg(test)]
    PLATE_CALLS.set(PLATE_CALLS.get() + 1);
    let key = PlateKey::of(p, holes, removed);
    let kept = PLATES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(|k| *k == key);
    if let Some(body) = kept {
        return Ok(body);
    }
    let body = build_plate_solid(p, holes, removed)?;
    let value = body.clone();
    // Dropped after the lock: the plate another thread put meanwhile, or the oldest.
    let dropped = PLATES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).put(key, value, |k, new| k == new);
    drop(dropped);
    Ok(body)
}

/// The most plate solids [`plate_solid`] keeps.
const PLATES_KEPT: usize = 64;

static PLATES: std::sync::Mutex<Recent<PlateKey, Body>> = std::sync::Mutex::new(Recent::new(PLATES_KEPT));

/// What a plate solid is built from: every number of the plate and its holes, exactly, and the
/// kernel's rigor and healing, so a plate built fast is never given to certified work (nor the
/// reverse), as the evaluation's own cache keeps them apart. In tests also the thread, so tests
/// running side by side never see each other's plates (they count the plates built).
#[derive(PartialEq)]
struct PlateKey {
    bits: Vec<u64>,
    removed: Vec<Region2>,
    rigor: kernel::rigor::Rigor,
    heals: bool,
    #[cfg(test)]
    thread: std::thread::ThreadId,
}

impl PlateKey {
    fn of(p: &PlateNums, holes: &[HoleAt], removed: &[Region2]) -> PlateKey {
        // Every field by name: a field added to either is a compile error here until keyed.
        let PlateNums { x0, x1, y0, y1, t, hole, slot, limit, ch } = *p;
        let mut bits: Vec<u64> = [x0, x1, y0, y1, t, hole, slot, limit].iter().chain(&ch).map(|v| v.to_bits()).collect();
        for &HoleAt { x, y, vertical } in holes {
            bits.extend([x.to_bits(), y.to_bits(), u64::from(vertical)]);
        }
        PlateKey {
            bits,
            removed: removed.to_vec(),
            rigor: kernel::rigor::rigor(),
            heals: kernel::heals_tolerance_defects(),
            #[cfg(test)]
            thread: std::thread::current().id(),
        }
    }
}

/// A few values by key, the least lately used dropped past `cap`: what the Endplate Connector
/// keeps between evaluations ([`plate_solid`], the mating wall scans). Looked up in order, so
/// `cap` stays small.
pub(crate) struct Recent<K, V> {
    items: std::collections::VecDeque<(K, V)>,
    cap: usize,
}

impl<K, V: Clone> Recent<K, V> {
    pub(crate) const fn new(cap: usize) -> Recent<K, V> {
        Recent { items: std::collections::VecDeque::new(), cap }
    }

    /// The value of the first key `is` takes, now the latest used.
    pub(crate) fn get(&mut self, is: impl Fn(&K) -> bool) -> Option<V> {
        let i = self.items.iter().position(|(k, _)| is(k))?;
        let item = self.items.remove(i)?;
        let value = item.1.clone();
        self.items.push_back(item);
        Some(value)
    }

    /// Keeps `value` for `key` in place of any key `same` takes as it (another thread's, put
    /// meanwhile), dropping the least lately used past the cap. What it no longer keeps, for the
    /// caller to drop outside its lock.
    pub(crate) fn put(&mut self, key: K, value: V, same: impl Fn(&K, &K) -> bool) -> Vec<(K, V)> {
        let mut dropped = Vec::new();
        if self.cap == 0 {
            dropped.push((key, value));
            return dropped;
        }
        if let Some(i) = self.items.iter().position(|(k, _)| same(k, &key)) {
            dropped.extend(self.items.remove(i));
        }
        while self.items.len() >= self.cap {
            dropped.extend(self.items.pop_front());
        }
        self.items.push_back((key, value));
        dropped
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }
}

/// [`plate_solid`], built.
fn build_plate_solid(p: &PlateNums, holes: &[HoleAt], removed: &[Region2]) -> Result<solidcraft_kernel::Body> {
    #[cfg(test)]
    PLATE_SOLIDS.set(PLATE_SOLIDS.get() + 1);
    let invalid = DocError::Invalid;
    if !(p.t.is_finite() && p.t > 0.0 && p.t <= 1e6) {
        return Err(invalid("the plate's thickness must be more than 0 and at most 1000000 mm".into()));
    }
    let [_, top, bottom, hole_top, hole_bottom] = p.ch;
    if [top, bottom, hole_top, hole_bottom].iter().any(|v| !(v.is_finite() && *v >= 0.0)) {
        return Err(invalid("Chamfers can't be negative".into()));
    }
    // Chamfers meeting in the middle leave the plate's edge a knife edge the kernel can't make.
    if top + bottom >= p.t - TOL {
        return Err(invalid("The top and bottom edge chamfers add up to the plate thickness or more".into()));
    }
    if hole_top + hole_bottom >= p.t - TOL {
        return Err(invalid("The top and bottom hole chamfers add up to the plate thickness or more".into()));
    }
    let mut region = plate_region(p, holes)?;
    // The rims of the holes the cut leaves whole, by their boxes: the rest of the loops are edges.
    let rims: Vec<solidcraft_geom::Aabb2> = region.holes.iter().map(|h| h.polyline(0.05).bounds()).collect();
    if !removed.is_empty() {
        let tol = kernel::affine::zone_tolerance_for_size(Vec2::new(p.x1 - p.x0, p.y1 - p.y0).len());
        let mut left = kernel::planar_regions_boolean(std::slice::from_ref(&region), removed, BoolOp::Cut, tol)?;
        region = left.pop().filter(|_| left.is_empty()).ok_or_else(|| invalid("the plate is not one solid".into()))?;
    }
    let is_rim = |l: &Loop2| {
        let b = l.polyline(0.05).bounds();
        rims.iter().any(|r| r.min.dist(b.min) < 0.1 && r.max.dist(b.max) < 0.1)
    };
    let (rims, mut edges): (Vec<Loop2>, Vec<Loop2>) = region.holes.iter().cloned().partition(is_rim);
    edges.push(region.outer.clone());
    let mut bodies = solidcraft_kernel::extrude(&Plane::XY, std::slice::from_ref(&region), 0.0, p.t)?;
    let mut body = bodies.pop().ok_or_else(|| invalid("the plate is not one solid".into()))?;
    if !bodies.is_empty() {
        return Err(invalid("the plate is not one solid".into()));
    }
    // An edge is picked by the middle of the segment it was swept from, at its face's height.
    let picks =
        |loops: &[Loop2], z: f64| -> Vec<Vec3> { loops.iter().flat_map(|l| &l.segs).map(|s| s.mid()).map(|m| Vec3::new(m.x, m.y, z)).collect() };
    for (loops, d, z) in [(&edges, top, p.t), (&edges, bottom, 0.0), (&rims, hole_top, p.t), (&rims, hole_bottom, 0.0)] {
        if d > TOL && !loops.is_empty() {
            body = solidcraft_kernel::chamfer(&body, &picks(loops, z), d)?;
        }
    }
    Ok(body)
}

/// Cuts within this angle (rad) of each other fit the same type; a cut this near square is square.
const ANGLE_TOL: f64 = 0.05 * PI / 180.0;

/// The cut of an end face: the angle (rad) between its normal and the member's line, the profile
/// axis it tilts about and which way it slopes (the sign of the normal along the other profile
/// axis; 1 for a square end). `axis`: the member's direction, `normal`: the face's outward normal,
/// `px`, `py`: the profile's x and y. Refuses a cut tilted about both (a compound cut).
pub fn tilt_of(axis: Vec3, normal: Vec3, px: Vec3, py: Vec3) -> Result<(f64, TiltAxis, i8)> {
    let invalid = DocError::Invalid;
    let unit = |v: Vec3| kernel::points::unit_direction(v.into()).map(Vec3::from);
    let (Some(axis), Some(n)) = (unit(axis), unit(normal)) else {
        return Err(invalid("the end's direction is degenerate".into()));
    };
    let cos = along(Vec3::ZERO, n, axis).abs();
    if cos < 1e-3 {
        return Err(invalid("the face lies along the member, not across its end".into()));
    }
    let (nx, ny) = (along(Vec3::ZERO, n, px), along(Vec3::ZERO, n, py));
    if nx.abs().min(ny.abs()) > ANGLE_TOL.det_sin() {
        return Err(invalid("the end has a compound cut (tilted about both profile axes); a plated end needs a cut about one".into()));
    }
    // Tilted about x: the normal leans along y, and the other way round.
    let (tilt_axis, slope) = if nx.abs() <= ny.abs() { (TiltAxis::X, ny) } else { (TiltAxis::Y, nx) };
    Ok((cos.min(1.0).det_acos(), tilt_axis, if slope < 0.0 { -1 } else { 1 }))
}

/// Whether a profile is symmetric about its x (`TiltAxis::X`) or y axis, so a cut sloping either
/// way about it fits the same plate. A sketch profile is taken as neither.
pub fn symmetric_about(profile: &frame::MemberProfile, axis: TiltAxis) -> bool {
    match profile {
        frame::MemberProfile::Library { profile } => match profile.kind.as_str() {
            "bar" | "round_bar" | "rect_tube" | "round_tube" | "i_beam" => true,
            "channel" => axis == TiltAxis::X,
            _ => false,
        },
        frame::MemberProfile::Sketch { .. } | frame::MemberProfile::Custom { .. } => false,
    }
}

/// "square cut" or "40.1° cut".
fn cut_label(tilt: f64) -> String {
    if tilt < ANGLE_TOL { "square cut".into() } else { format!("{}° cut", frame::short(tilt.to_degrees())) }
}

/// Why an end of variant `got` doesn't fit a type made for `want`; None: it fits. Profiles
/// compare by their resolved sizes, cuts within 0.05°, and the slope only when `want` has one.
pub fn misfit(want: &Variant, got: &Variant) -> Option<String> {
    use frame::MemberProfile::{Custom, Library, Sketch};
    let resolve = |p: &frame::ProfileSpec| p.resolve(|_, e, kind| crate::eval::val(&std::collections::BTreeMap::new(), e, kind)).map(|p| p.filled());
    match (&want.profile, &got.profile) {
        (Sketch { .. }, _) | (_, Sketch { .. }) => return Some("not supported yet: sketch profiles".into()),
        (Custom { .. }, _) | (_, Custom { .. }) => return Some("not supported yet: custom file profiles".into()),
        (Library { profile: w }, Library { profile: g }) => match (resolve(w), resolve(g)) {
            (Ok(w), Ok(g)) if w == g => {}
            (Ok(w), Ok(g)) => return Some(format!("this end's profile is {}; the type's is {}", g.description(), w.description())),
            (Err(e), _) | (_, Err(e)) => return Some(format!("the profile can't be worked out: {e}")),
        },
    }
    if (want.tilt - got.tilt).abs() > ANGLE_TOL {
        return Some(format!("this end has a {}; the type is sketched on a {}", cut_label(got.tilt), cut_label(want.tilt)));
    }
    if want.tilt < ANGLE_TOL {
        return None;
    }
    let name = |a: TiltAxis| if a == TiltAxis::X { "x" } else { "y" };
    if want.axis != got.axis {
        return Some(format!("this end's cut tilts about the profile's {}; the type's about its {}", name(got.axis), name(want.axis)));
    }
    if want.sign.is_some() && want.sign != got.sign {
        return Some("this end's cut slopes the other way from the type's".into());
    }
    None
}

/// Where one end's plate goes. `plane`: the origin (the profile's centre on the end face) and the
/// profile's x and y on the face, turned by the end's own `turn`; the plate stands on the face's outward side, which is
/// `plane.normal() * hand`. `hand` is +1 at one end of a member and −1 at the other.
#[derive(Clone, Debug)]
pub struct EndFrame {
    pub plane: Plane,
    pub hand: i8,
    /// The end's variant (profile resolved to numbers, cut, slope when it counts).
    pub variant: Variant,
    /// The member's body.
    pub body: String,
    /// This feature's frame to the member body's own (for the Inward cut).
    pub to_member: crate::Mat,
    /// The member's length as cut.
    pub len: f64,
    /// Out of the member at this end, along its axis (for [`EndFrame::back`]).
    pub out: Vec3,
    /// The projected section in plate mm: outer loop first, then holes.
    pub section: Vec<Vec<[f64; 2]>>,
}

/// How far behind the end face the end plate's back face (the face welded to the member) lies:
/// for inward plates the depth the member is cut back, the end plate's thickness `t` and the face
/// plate's `face_t`; for outward ones 0, on the end face itself (#30889).
pub fn back_depth(direction: crate::end_cap::Direction, t: f64, face_t: Option<f64>) -> f64 {
    match direction {
        crate::end_cap::Direction::Inward => t + face_t.unwrap_or(0.0),
        crate::end_cap::Direction::Outward => 0.0,
    }
}

/// How far `p` lies from `origin` along `dir` (a unit `dir`; a longer one scales it): the
/// kernel's [`kernel::affine::distance_along`].
pub(crate) fn along(origin: Vec3, dir: Vec3, p: Vec3) -> f64 {
    kernel::affine::distance_along(origin.into(), dir.into(), p.into())
}

/// Whether member body `b` (its line from `origin` along unit `axis`, `len` long) has a face at its
/// end `at` (0 or `len` along the line) that is neither flat nor runs along the member: the
/// saddle a tube fitted or coped to a round one ends in.
fn curved_end(b: &solidcraft_kernel::Body, origin: Vec3, axis: Vec3, at: f64, len: f64) -> bool {
    use solidcraft_kernel::FaceSurface;
    (0..b.face_count()).any(|i| {
        let lengthwise = match solidcraft_kernel::face_surface(b, i) {
            Some(FaceSurface::Plane { .. }) => return false,
            Some(FaceSurface::Cylinder { axis: a, .. }) => along(Vec3::ZERO, a.vec(), axis).abs() > 1.0 - 1e-9,
            _ => false,
        };
        let edges = b.face_edge_polylines(i);
        !lengthwise && !edges.is_empty() && edges.iter().flatten().all(|p| (along(origin, axis, *p) - at).abs() < len / 2.0)
    })
}

/// The plate frame of `end` in the frame of the feature's component `component`: any planar face
/// at an end of its member, wherever the member's end now is and however it is cut (about one
/// profile axis).
pub fn end_frame(
    doc: &Document,
    vals: &std::collections::BTreeMap<String, crate::expr::Value>,
    component: u64,
    st: &ModelState,
    end: &End,
) -> Result<EndFrame> {
    let invalid = DocError::Invalid;
    let lost = || invalid("the end is no longer on its member".into());
    let PlaneRef::Face { plane: picked, anchor: Some(anchor), .. } = &end.plane else { return Err(lost()) };
    if crate::end_cap::member(doc, st, &end.plane).ok().as_ref() != Some(&end.member) {
        return Err(lost());
    }
    let body = st.body(&anchor.target.body).ok_or_else(lost)?;
    let source = doc.feature(end.member.feature.0).ok_or_else(lost)?;
    let crate::FeatureKind::FrameMember { profile, .. } = &source.kind else { return Err(lost()) };
    let (section, len, region, _) = crate::eval::frame_member::member_section(doc, vals, source, st, &end.member.line)?;
    let pivot = crate::eval::frame_member::member_pivot(doc, vals, source, st, &end.member.line)?;
    let to_author = anchor.source_to_author(doc, component, body)?;
    let degenerate = || invalid("the member's placement is degenerate".into());
    let not_flat = || invalid("this end isn't flat; a plated end needs a plain cut (turn off fitting for this member)".into());
    let face = match doc.resolve_face_anchor(anchor, component, st) {
        Ok(face) => face,
        Err(DocError::Invalid(_)) => return Err(not_flat()),
        // The flat face is gone: fitted or coped to a round member, its end is now curved.
        Err(_) => {
            let picked = crate::apply_point(&crate::mat_inverse(&to_author).ok_or_else(degenerate)?, picked.origin);
            let axis = section.normal();
            let at = if along(section.origin, axis, picked) < len / 2.0 { 0.0 } else { len };
            return Err(if curved_end(&body.body, section.origin, axis, at, len) { not_flat() } else { lost() });
        }
    };
    let sec = Plane::new(
        crate::apply_point(&to_author, section.origin),
        crate::apply_vector(&to_author, section.x),
        crate::apply_vector(&to_author, section.y),
    )
    .ok_or_else(degenerate)?;
    let pivot = crate::apply_point(&to_author, pivot);
    let axis = sec.normal();
    let n = face.normal();
    // Along the member's line, onto the face.
    let across = along(Vec3::ZERO, n, axis);
    let onto = |v: Vec3| v - axis * (along(Vec3::ZERO, n, v) / across);
    let origin = pivot + axis * (along(pivot, n, face.origin) / across);
    let at = along(sec.origin, axis, origin);
    // Which end: the nearer one; the face's normal must look out of the member there.
    let out = if at < len / 2.0 { -axis } else { axis };
    // Not clearly away from the member: a face across its middle (a notch, a cope) or along it.
    if along(Vec3::ZERO, n, out) <= 1e-3 {
        return Err(invalid("the picked face is not an end of the member".into()));
    }
    // Facing out but set back from the end (a notch's or a cope's step): the end's face reaches
    // as far out as the member does.
    let slack = 1e-3 * len.max(1.0);
    let vertices: Vec<Vec3> =
        (0..body.body.vertex_count()).filter_map(|i| body.body.vertex_point(i)).map(|v| crate::apply_point(&to_author, v)).collect();
    let farthest = |on_face: bool| {
        vertices
            .iter()
            .filter(|v| !on_face || along(face.origin, n, **v).abs() < slack)
            .map(|v| along(Vec3::ZERO, out, *v))
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let member_far = farthest(false);
    if member_far.is_finite() && !(farthest(true) >= member_far - slack) {
        return Err(invalid("the picked face is not an end of the member".into()));
    }
    let (tilt, tilt_axis, sign) = tilt_of(axis, n, sec.x, sec.y)?;
    if !(at.is_finite() && (-len / 2.0..=1.5 * len).contains(&at)) {
        return Err(lost());
    }
    let (sx, sy) = (onto(sec.x), onto(sec.y));
    let (kx, ky) = (sx.len(), sy.len());
    let plane = Plane::new(origin, sx, sy).ok_or_else(degenerate)?;
    let hand = if along(Vec3::ZERO, plane.normal(), n) < 0.0 { -1 } else { 1 };
    let profile = match profile {
        frame::MemberProfile::Library { profile } => {
            frame::MemberProfile::Library { profile: frame::ProfileSpec::of_profile(&profile.resolve(|_, e, kind| crate::eval::val(vals, e, kind))?) }
        }
        sketch => sketch.clone(),
    };
    let sign = (!symmetric_about(&profile, tilt_axis)).then_some(sign);
    // The section about the pivot, stretched as the cut lays it on the face.
    let (pu, pv) = (along(sec.origin, sec.x, pivot), along(sec.origin, sec.y, pivot));
    let section = std::iter::once(&region.outer)
        .chain(&region.holes)
        .map(|lp| lp.polyline(0.05).iter().map(|q| [(q.x - pu) * kx, (q.y - pv) * ky]).collect())
        .collect();
    let (plane, section) = turned(plane, hand, section, end.turn)?;
    let to_member = crate::mat_inverse(&to_author).ok_or_else(degenerate)?;
    Ok(EndFrame {
        plane,
        hand,
        variant: Variant { profile, tilt, axis: tilt_axis, sign },
        body: anchor.target.body.clone(),
        to_member,
        len,
        out,
        section,
    })
}

/// The plate frame `plane` of a `hand` end turned `degrees` anticlockwise seen from outside the
/// member, and the `section`, which stays where it is, in the turned plate's mm.
fn turned(plane: Plane, hand: i8, section: Vec<Vec<[f64; 2]>>, degrees: f64) -> Result<(Plane, Vec<Vec<[f64; 2]>>)> {
    if !degrees.is_finite() {
        return Err(DocError::Invalid("the plate's turn must be a number of degrees".into()));
    }
    let degrees = degrees.rem_euclid(360.0);
    if degrees == 0.0 {
        return Ok((plane, section));
    }
    let to = plane.turned(degrees.to_radians() * f64::from(hand));
    let moved = |q: [f64; 2]| {
        let p = to.to_local(plane.to_world(Vec2::new(q[0], q[1])));
        [p.x, p.y]
    };
    Ok((to, section.into_iter().map(|lp| lp.into_iter().map(moved).collect()).collect()))
}

impl EndFrame {
    /// The section where the member, cut back `depth` behind its end face (an inward plate's
    /// pocket), meets the plane there: the end plate's back face, in plate mm (#30889). Every line
    /// along the member reaches that plane `depth / cos θ` back, so on a face tilted by θ the
    /// section moves `depth·tan θ` along the tilt; on a square end, or at depth 0, it is
    /// [`EndFrame::section`].
    pub fn section_at(&self, depth: f64) -> Vec<Vec<[f64; 2]>> {
        let n = self.plane.normal() * f64::from(self.hand);
        // `end_frame` refuses a face not clearly across the member, so this is well above 0.
        let across = along(Vec3::ZERO, n, self.out);
        if !(depth.is_finite() && across > 1e-3) {
            return self.section.clone();
        }
        let back = self.out * (-depth / across);
        let (du, dv) = (along(Vec3::ZERO, self.plane.x, back), along(Vec3::ZERO, self.plane.y, back));
        self.section.iter().map(|lp| lp.iter().map(|q| [q[0] + du, q[1] + dv]).collect()).collect()
    }

    /// How deep a cut parallel to the end face goes before it meets the member's other end: less
    /// than `len` on a mitred end's short side. Samples the member's edges (a round end counts
    /// where it reaches furthest), so only evaluation asks, not the editor's scan for ends that
    /// fit.
    pub fn back(&self, st: &ModelState) -> f64 {
        let Some(body) = st.body(&self.body) else { return self.len };
        let Some(to_author) = crate::mat_inverse(&self.to_member) else { return self.len };
        let (origin, n) = (self.plane.origin, self.plane.normal() * f64::from(self.hand));
        let points: Vec<Vec3> = match body.body.edge_polylines(0.05) {
            Ok(lines) => lines.into_iter().flatten().map(|v| crate::apply_point(&to_author, v)).collect(),
            Err(_) => (0..body.body.vertex_count()).filter_map(|i| body.body.vertex_point(i)).map(|v| crate::apply_point(&to_author, v)).collect(),
        };
        points
            .iter()
            .filter(|v| along(origin, self.out, **v) < -self.len / 2.0)
            .map(|v| -along(origin, n, *v))
            .fold(f64::INFINITY, f64::min)
            .min(self.len)
    }
}

/// The hole a bolt of diameter `bolt` (mm) gets when the plate gives none: ISO 273's medium
/// clearance for M4, M5, M6, M8 and M10 (4.5, 5.5, 6.6, 9, 11), else the bolt + 2 mm (M12 up).
pub fn clearance(bolt: f64) -> f64 {
    const SMALL: [(f64, f64); 5] = [(4.0, 4.5), (5.0, 5.5), (6.0, 6.6), (8.0, 9.0), (10.0, 11.0)];
    SMALL.iter().find(|(b, _)| (b - bolt).abs() < 1e-9).map_or(bolt + 2.0, |(_, hole)| *hole)
}

/// A plate's numbers: its outline, thickness and chamfers, its hole (none: the bolt's
/// [`clearance`]), its Hole Edge Limit (none: 0) and `slot`.
pub fn nums(vals: &BTreeMap<String, Value>, plate: &Plate, bolt: &Expr, slot: &Expr) -> Result<PlateNums> {
    let len = |e: &Expr| crate::eval::val(vals, e, Kind::Length);
    let c = &plate.chamfer;
    Ok(PlateNums {
        x0: len(&plate.x0)?,
        x1: len(&plate.x1)?,
        y0: len(&plate.y0)?,
        y1: len(&plate.y1)?,
        t: len(&plate.thickness)?,
        hole: match &plate.hole {
            Some(h) => len(h)?,
            None => clearance(len(bolt)?),
        },
        slot: len(slot)?,
        limit: plate.edge_limit.as_ref().map(len).transpose()?.unwrap_or(0.0),
        ch: [len(&c.corner)?, len(&c.top)?, len(&c.bottom)?, len(&c.hole_top)?, len(&c.hole_bottom)?],
    })
}

/// The holes' centres, evaluated.
pub fn holes_at(vals: &BTreeMap<String, Value>, holes: &[Hole]) -> Result<Vec<HoleAt>> {
    if holes.len() > MAX_HOLES {
        return Err(DocError::Invalid(format!("a plate has at most {MAX_HOLES} holes")));
    }
    let len = |e: &Expr| crate::eval::val(vals, e, Kind::Length);
    holes.iter().map(|h| Ok(HoleAt { x: len(&h.x)?, y: len(&h.y)?, vertical: h.vertical })).collect()
}

/// The solid `build` makes of a plate (by default [`plate_solid`]) in plate coordinates for each
/// hand an end has, `[right, left]`: the left-handed one is its mirror image (x negated), so
/// placing it with its x reversed is a rigid motion. `removed`: the parts of it cut off.
pub(crate) fn both_hands(
    p: &PlateNums,
    holes: &[HoleAt],
    removed: &[Region2],
    hands: [bool; 2],
    build: impl Fn(&PlateNums, &[HoleAt], &[Region2]) -> Result<Body>,
) -> Result<[Option<Body>; 2]> {
    let right = if hands[0] { Some(build(p, holes, removed)?) } else { None };
    let left = if hands[1] {
        let holes: Vec<HoleAt> = holes.iter().map(|h| HoleAt { x: -h.x, ..*h }).collect();
        let removed: Vec<Region2> = removed.iter().map(frame::mirrored).collect();
        Some(build(&PlateNums { x0: -p.x1, x1: -p.x0, ..*p }, &holes, &removed)?)
    } else {
        None
    };
    Ok([right, left])
}

/// A copy of the plate of `fr`'s hand from `solids` ([`both_hands`]), its face against the member
/// `z0` out along the end's outward normal.
pub(crate) fn place(solids: &[Option<Body>; 2], fr: &EndFrame, z0: f64) -> Result<Body> {
    let [right, left] = solids;
    let solid = if fr.hand < 0 { left } else { right };
    let solid = solid.as_ref().ok_or_else(|| DocError::Invalid("the plate for this end wasn't built".into()))?;
    let h = f64::from(fr.hand);
    let (x, y, n) = (fr.plane.x * h, fr.plane.y, fr.plane.normal() * h);
    let o = fr.plane.origin + n * z0;
    Ok(kernel::transform_matrix(solid, [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [n.x, n.y, n.z, 0.0], [o.x, o.y, o.z, 1.0]])?)
}

/// The member of `fr` cut back `depth` from its end, as an inward End Cap cuts it: by a slab wider
/// than the profile, from `depth` behind the end face to past it. Its index and the new body.
fn cut_back(st: &ModelState, fr: &EndFrame, depth: f64) -> Result<(usize, ModelBody)> {
    let invalid = |s: &str| DocError::Invalid(s.into());
    let i = st.bodies.iter().position(|b| b.name == fr.body).ok_or_else(|| invalid("the member's body no longer exists"))?;
    let mb = st.bodies.get(i).ok_or_else(|| invalid("the member's body no longer exists"))?;
    let bb: solidcraft_geom::Aabb2 = fr.section.first().into_iter().flatten().map(|q| Vec2::new(q[0], q[1])).collect();
    // Behind a face tilted by θ the section lies `depth·tan θ` further along the tilt.
    let m = 1.0 + 0.01 * (bb.max - bb.min).len() + depth * fr.variant.tilt.det_tan().abs();
    let (lo, hi) = (bb.min - Vec2::new(m, m), bb.max + Vec2::new(m, m));
    let slab = Region2 { outer: Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]), holes: Vec::new() };
    let at = Plane::new(
        crate::apply_point(&fr.to_member, fr.plane.origin),
        crate::apply_vector(&fr.to_member, fr.plane.x),
        crate::apply_vector(&fr.to_member, fr.plane.y),
    )
    .ok_or_else(|| invalid("the member's placement is degenerate"))?;
    // Along the plane's normal, which is the outward one only for a right-handed end.
    let (a, b) = if fr.hand > 0 { (-depth, m) } else { (-m, depth) };
    let mut tools = kernel::extrude(&at, std::slice::from_ref(&slab), a, b)?;
    let tool = tools.pop().filter(|_| tools.is_empty()).ok_or_else(|| invalid("the cut is not one solid"))?;
    let tool = crate::lineage::numbered_tool(tool);
    let cut =
        kernel::boolean(&mb.body, &tool.body, BoolOp::Cut)?.ok_or_else(|| invalid("cutting the member back for an inward plate left nothing"))?;
    Ok((i, mb.remade(crate::lineage::Traced::step(cut, &[&mb.traced(), &tool]))))
}

/// The lowest mark `EP-n` no Endplate Connector of `doc` has, and no body is called after: with a body
/// `EP-2.3` about, the third plate of a type `EP-2` would have no name of its own.
pub fn next_mark(doc: &Document) -> String {
    next_mark_beside(doc, &[])
}

/// [`next_mark`] for one of the connectors `ids`, whose own plates' names don't count.
fn next_mark_beside(doc: &Document, ids: &[u64]) -> String {
    let mut taken: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for f in &doc.features {
        let mut names: Vec<&String> = f.body_names.iter().chain(&f.kept_names).chain(&f.split_names).collect();
        match &f.kind {
            FeatureKind::FrameEndPlate { mark, .. } => {
                taken.insert(mark);
            }
            FeatureKind::FrameMember { names: members, .. } => names.extend(members.values()),
            _ => {}
        }
        if !ids.contains(&f.id) {
            taken.extend(names.into_iter().filter_map(|name| mark_of_plate(name)));
        }
    }
    (1u64..).map(|n| format!("EP-{n}")).find(|m| !taken.contains(m.as_str())).unwrap_or_default()
}

/// The mark in the name of an end's plate or face plate, `EP-1` in `EP-1.3` and `EP-1.3 FP`.
fn mark_of_plate(name: &str) -> Option<&str> {
    let (mark, number) = name.strip_suffix(" FP").unwrap_or(name).rsplit_once('.')?;
    (!number.is_empty() && number.bytes().all(|c| c.is_ascii_digit())).then_some(mark)
}

/// Each Endplate Connector of `ids` (copies just pasted or cloned) whose mark another one has
/// takes the next free mark, so every type keeps its own and the copy can be edited.
pub fn fresh_marks(doc: &mut Document, ids: &[u64]) {
    for &id in ids {
        let Some(FeatureKind::FrameEndPlate { mark, .. }) = doc.feature(id).map(|f| &f.kind) else { continue };
        let shared = doc.features.iter().any(|f| f.id != id && matches!(&f.kind, FeatureKind::FrameEndPlate { mark: m, .. } if m == mark));
        if !shared {
            continue;
        }
        let fresh = next_mark_beside(doc, ids);
        if let Some(FeatureKind::FrameEndPlate { mark, .. }) = doc.feature_mut(id).map(|f| &mut f.kind) {
            *mark = fresh;
        }
    }
}

/// The ends of connector `f` that take a plate on `st` (the state before it made any), each with
/// its place in the feature's ends and its plate's name; and a line for each that doesn't. `stack`:
/// how thick the plates are together.
fn fitted_ends(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    stack: f64,
) -> (Vec<(usize, String, EndFrame)>, Vec<String>) {
    let (mut fitted, mut skipped): (Vec<(usize, String, EndFrame)>, Vec<String>) = (Vec::new(), Vec::new());
    let FeatureKind::FrameEndPlate { mark, variant, ends, direction, .. } = &f.kind else { return (fitted, skipped) };
    for (i, end) in ends.iter().enumerate() {
        let name = format!("{mark}.{}", end.number);
        let fr = match end_frame(doc, vals, f.component, st, end) {
            Ok(fr) => fr,
            Err(e) => {
                skipped.push(format!("{name}: {e}"));
                continue;
            }
        };
        if let Some(why) = misfit(variant, &fr.variant) {
            skipped.push(format!("{name}: {why}"));
            continue;
        }
        if *direction == crate::end_cap::Direction::Inward && stack >= fr.back(st) - 1e-3 {
            skipped.push(format!("{name} needs a longer member for an inward plate {} mm thick", frame::short(stack)));
            continue;
        }
        let out = fr.plane.normal() * f64::from(fr.hand);
        let same = |o: &EndFrame| {
            o.body == fr.body
                && o.plane.origin.dist(fr.plane.origin) < 1e-6
                && along(Vec3::ZERO, o.plane.normal() * f64::from(o.hand), out) > 1.0 - 1e-9
        };
        if let Some((_, other, _)) = fitted.iter().find(|(_, _, o)| same(o)) {
            skipped.push(format!("{name}: the same end as {other}"));
            continue;
        }
        fitted.push((i, name, fr));
    }
    (fitted, skipped)
}

/// The plate solids of each hand: the end plate's, and the face plate's.
type Solids = ([Option<Body>; 2], Option<[Option<Body>; 2]>);

/// What connector `f`'s plates have nothing under, and what its Remove unsupported areas makes of
/// it. Evaluation builds from it and the editor shows it, so the two can't differ.
pub struct Trimmed {
    /// Its `why_not` also says when the plates can't be built with the parts cut off.
    pub unsupported: crate::end_plate_support::Unsupported,
    /// The cut plates; none when nothing is asked for or it can't be done.
    solids: Option<Solids>,
    /// While it is asked for: the holes the cut reaches, or why nothing was cut.
    pub lines: Vec<String>,
}

/// [`Trimmed`] of `f` on `st`, the state before it made any plate.
pub fn trimmed(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    st: &ModelState,
    ep: &PlateNums,
    fp: Option<&PlateNums>,
    at: &[HoleAt],
) -> Trimmed {
    trim(doc, f, st, &fitted_ends(doc, vals, f, st, ep.t + fp.map_or(0.0, |p| p.t)).0, ep, fp, at)
}

fn trim(
    doc: &Document,
    f: &Feature,
    st: &ModelState,
    fitted: &[(usize, String, EndFrame)],
    ep: &PlateNums,
    fp: Option<&PlateNums>,
    at: &[HoleAt],
) -> Trimmed {
    use crate::end_plate_support::{Unsupported, holes_reached, unsupported};
    let mut out = Trimmed { unsupported: Unsupported::default(), solids: None, lines: Vec::new() };
    let FeatureKind::FrameEndPlate { ends, trim_unsupported, direction, .. } = &f.kind else { return out };
    let numbered: Vec<(u32, EndFrame)> = fitted.iter().filter_map(|(i, _, fr)| Some((ends.get(*i)?.number, fr.clone()))).collect();
    // What couldn't be read is not "nothing there": it says so instead.
    out.unsupported = unsupported(doc, st, f, &numbered, ep, fp, at, *direction).unwrap_or_else(|e| Unsupported {
        supported: true,
        why_not: Some(e.to_string()),
        ..Unsupported::default()
    });
    if !*trim_unsupported {
        return out;
    }
    let u = &mut out.unsupported;
    if u.why_not.is_none() {
        match solids(ep, fp, at, fitted, &u.removed, &u.face_removed) {
            Ok(made) => out.solids = Some(made),
            Err(e) => u.why_not = Some(e.to_string()),
        }
    }
    out.lines = match &u.why_not {
        Some(why) => vec![format!("the unsupported areas were not removed: {why}")],
        None => {
            let face = fp.into_iter().flat_map(|p| holes_reached(p, at, &u.face_removed)).map(|l| format!("Face plate: {l}"));
            holes_reached(ep, at, &u.removed).into_iter().chain(face).collect()
        }
    };
    out
}

/// Every plate solid the ends `fitted` need, at most one per kind and hand, without the parts
/// `cut` and `face_cut`; the ends only place copies.
fn solids(
    ep: &PlateNums,
    fp: Option<&PlateNums>,
    at: &[HoleAt],
    fitted: &[(usize, String, EndFrame)],
    cut: &[Region2],
    face_cut: &[Region2],
) -> Result<Solids> {
    let hands = [1, -1].map(|h| fitted.iter().any(|(_, _, fr)| fr.hand == h));
    let end = both_hands(ep, at, cut, hands, plate_solid)?;
    Ok((end, fp.map(|p| both_hands(p, at, face_cut, hands, plate_solid)).transpose()?))
}

/// Builds the plates of a `FrameEndPlate` feature: each plate solid once per hand (see
/// [`both_hands`]), then per end one placed copy (and the Inward cut). An end that is lost or no
/// longer fits is skipped and named in `warning`; the feature fails only when every end is.
pub(crate) fn evaluate(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let invalid = DocError::Invalid;
    let FeatureKind::FrameEndPlate { mark, ends, plate, holes, bolt, slot, face, mating, trim_unsupported, direction, .. } = &f.kind else {
        return Err(invalid("not an Endplate Connector".into()));
    };
    if face.is_some() && mating.is_some() {
        return Err(invalid("an Endplate Connector has a face plate or a mating surface, not both".into()));
    }
    if ends.is_empty() {
        return Err(invalid("pick at least one member end".into()));
    }
    if ends.len() > MAX_ENDS {
        return Err(invalid(format!("an Endplate Connector fits at most {MAX_ENDS} ends")));
    }
    let ep = nums(vals, plate, bolt, slot)?;
    let fp = match face {
        Some(fc) => {
            let mut n = nums(vals, &fc.plate, bolt, &fc.slot)?;
            if fc.plate.hole.is_none() {
                n.hole = ep.hole;
            }
            Some(n)
        }
        None => None,
    };
    let at = holes_at(vals, holes)?;
    let (t, ft) = (ep.t, fp.map_or(0.0, |p| p.t));
    let inward = *direction == crate::end_cap::Direction::Inward;
    let (fitted, mut skipped) = fitted_ends(doc, vals, f, st, t + ft);
    // What lies under the plates is measured before any is placed, so none supports another.
    let mut cut = None;
    if *trim_unsupported && !fitted.is_empty() {
        let trimmed = trim(doc, f, st, &fitted, &ep, fp.as_ref(), &at);
        skipped.extend(trimmed.lines.into_iter().map(|l| format!("{mark}: {l}")));
        cut = trimmed.solids;
    }
    let (end_solids, face_solids) = match cut {
        Some(made) => made,
        None => solids(&ep, fp.as_ref(), &at, &fitted, &[], &[])?,
    };
    let (end_z, face_z) = if inward { (-(t + ft), -ft) } else { (0.0, t) };
    // Body-name slots are fixed by end: 2·i for end i's plate, 2·i + 1 for its face plate. A
    // stored name (a pin or a rename) in its slot wins.
    let named = |slot: usize, label: String| f.body_names.get(slot).filter(|n| !n.is_empty()).cloned().unwrap_or(label);
    let mut filled: Vec<usize> = Vec::new();
    // The ends that got their plate, by number, for the mating faces.
    let mut placed: Vec<(u32, EndFrame)> = Vec::new();
    for (i, name, fr) in &fitted {
        let (slot, face_slot) = (2 * i, 2 * i + 1);
        let made = (|| -> Result<_> {
            let mut names = vec![named(slot, name.clone())];
            if face_solids.is_some() {
                names.push(named(face_slot, format!("{name} FP")));
            }
            // Taken already, or the end plate pinned as the name its face plate gets.
            if let Some((_, b)) = names.iter().enumerate().find(|&(k, n)| st.body(n).is_some() || names.iter().take(k).any(|m| m == n)) {
                return Err(invalid(format!("another body is already named {b}")));
            }
            let cut = if inward { Some(cut_back(st, fr, t + ft)?) } else { None };
            let face = face_solids.as_ref().map(|s| place(s, fr, face_z)).transpose()?;
            Ok((cut, place(&end_solids, fr, end_z)?, face))
        })();
        let (cut, plate, face) = match made {
            Ok(made) => made,
            Err(e) => {
                skipped.push(format!("{name}: {e}"));
                continue;
            }
        };
        if let Some((i, mb)) = cut
            && let Some(slot) = st.bodies.get_mut(i)
        {
            *slot = mb;
        }
        for (body, (slot, label)) in std::iter::once(plate).chain(face).zip([(slot, name.clone()), (face_slot, format!("{name} FP"))]) {
            // `new_name` for a stored one: a pinned `BodyN` counts as handed out.
            let body_name = if f.body_names.get(slot).is_some_and(|n| !n.is_empty()) { crate::eval::new_name(st, f, slot) } else { label };
            st.bodies.push(ModelBody::traced_new(body_name, crate::lineage::numbered_tool(body), f.id));
            filled.push(slot);
        }
        if let Some(end) = ends.get(*i) {
            placed.push((end.number, fr.clone()));
        }
    }
    // The mating faces, found with every plate placed and nothing cut into them yet, then their
    // holes cut; their check lines join the warnings.
    st.mating.remove(&f.id);
    if mating.is_some() && !placed.is_empty() {
        let report = crate::end_plate_mating::mate(doc, vals, f, st, &placed)?;
        skipped.extend(report.lines.iter().cloned());
        st.mating.insert(f.id, std::sync::Arc::new(report));
    }
    *warning = crate::eval::import_warning(&skipped);
    // The slots left empty, so the session pins each name in its own (`Feature::body_name_slots_left_out`).
    let left_out: Vec<usize> = (0..2 * ends.len()).filter(|s| !filled.contains(s)).collect();
    st.pattern_left_out.remove(&f.id);
    if !left_out.is_empty() {
        st.pattern_left_out.insert(f.id, left_out);
    }
    if filled.is_empty() {
        return Err(invalid(skipped.into_iter().next().unwrap_or_else(|| "no end takes a plate".into())));
    }
    Ok(())
}

/// How much a [`Check`] matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckLevel {
    Ok,
    Info,
    Warn,
    Err,
}

/// One line of a plate type's checks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub level: CheckLevel,
    pub text: String,
}

/// A plate type's placeholder checks, with `bolt` as d: edge distances under 1.5d, holes nearer the
/// edge than the plate's Hole Edge Limit, spacing under 2.5d, holes that cut into the steel of `section` (the end plate's projected section, as
/// [`EndFrame::section`]), chamfers that don't fit and a plate that doesn't cover the section.
/// The face plate's lines follow, prefixed "Face plate: " and without its Info lines; Info comes
/// last.
pub fn checks(end: &PlateNums, face: Option<&PlateNums>, holes: &[HoleAt], bolt: f64, section: &[Vec<[f64; 2]>]) -> Vec<Check> {
    let holes = holes.get(..MAX_HOLES).unwrap_or(holes);
    let mut out = plate_checks(end, holes, bolt, Some(section));
    if let Some(face) = face {
        let face = plate_checks(face, holes, bolt, None).into_iter().filter(|c| c.level != CheckLevel::Info);
        out.extend(face.map(|c| Check { text: format!("Face plate: {}", c.text), ..c }));
    }
    out.sort_by_key(|c| c.level == CheckLevel::Info);
    out.push(Check { level: CheckLevel::Info, text: "These checks are placeholders; the standards rules come later".into() });
    out
}

/// What is wrong with the end plate `name` turned `turn` degrees on its end, whose `section` is as the turned plate
/// has it, as a warning naming it: the holes that land on the member's steel and a section the plate doesn't cover. None:
/// nothing.
pub fn turned_check(name: &str, turn: f64, p: &PlateNums, holes: &[HoleAt], section: &[Vec<[f64; 2]>]) -> Option<Check> {
    let cut: Vec<String> = (1..)
        .zip(holes.iter().take(MAX_HOLES))
        .filter(|(_, h)| {
            let (a, b) = slot_ends(h, p.slot.max(0.0));
            cuts_steel(section, a, b, p.hole / 2.0)
        })
        .map(|(i, _): (usize, _)| i.to_string())
        .collect();
    let steel = match cut.as_slice() {
        [] => None,
        [one] => Some(format!("hole {one} cuts into the profile's steel")),
        many => Some(format!("holes {} cut into the profile's steel", many.join(", "))),
    };
    let cover = (!covers(p, section)).then(|| "the plate doesn't cover the whole section".to_string());
    let found: Vec<String> = steel.into_iter().chain(cover).collect();
    let text = format!("{name}, turned {}°: {}", frame::short(turn), found.join("; "));
    (!found.is_empty()).then_some(Check { level: CheckLevel::Warn, text })
}

/// Whether the plate's outline reaches round the whole of `section` (none: nothing to cover).
fn covers(p: &PlateNums, section: &[Vec<[f64; 2]>]) -> bool {
    let bb: solidcraft_geom::Aabb2 = section.first().into_iter().flatten().map(|q| Vec2::new(q[0], q[1])).collect();
    bb.is_empty() || (p.x0 <= bb.min.x + 0.01 && p.x1 >= bb.max.x - 0.01 && p.y0 <= bb.min.y + 0.01 && p.y1 >= bb.max.y - 0.01)
}

/// One plate's checks; the steel and cover checks only with a `section`.
fn plate_checks(p: &PlateNums, holes: &[HoleAt], d: f64, section: Option<&[Vec<[f64; 2]>]>) -> Vec<Check> {
    use CheckLevel::*;
    let line = |level, text: &str| Check { level, text: text.into() };
    let f = |v: f64| frame::short((v * 10.0).round() / 10.0);
    let mut out = Vec::new();
    let (w, h, [cc, top, bottom, hole_top, hole_bottom]) = (p.x1 - p.x0, p.y1 - p.y0, p.ch);
    if !(w > 0.0 && h > 0.0 && p.t > 0.0) {
        out.push(line(Err, "Plate width, height and thickness must be more than 0"));
    }
    if p.ch.iter().any(|v| !(*v >= 0.0)) {
        out.push(line(Err, "Chamfers can't be negative"));
    }
    if !(p.slot >= 0.0) {
        out.push(line(Err, "The slot length can't be negative"));
    }
    if !(p.limit >= 0.0) {
        out.push(line(Err, "The Hole Edge Limit can't be negative"));
    }
    let cc = cc.max(0.0);
    if cc > w.min(h) / 2.0 {
        out.push(line(Err, "The corner chamfer is more than half the plate's width or height"));
    }
    if top + bottom >= p.t - TOL {
        out.push(line(Err, "The top and bottom edge chamfers add up to the plate thickness or more"));
    }
    if hole_top + hole_bottom >= p.t - TOL {
        out.push(line(Err, "The top and bottom hole chamfers add up to the plate thickness or more"));
    }
    let r = p.hole / 2.0;
    let ends: Vec<(Vec2, Vec2)> = holes.iter().map(|h| slot_ends(h, p.slot.max(0.0))).collect();
    // Each chamfered corner and the way out of it along its diagonal.
    let corners = [(p.x0, p.y0, -1.0, -1.0), (p.x1, p.y0, 1.0, -1.0), (p.x1, p.y1, 1.0, 1.0), (p.x0, p.y1, -1.0, 1.0)];
    for (i, (a, b)) in ends.iter().enumerate() {
        // The edge distance from the centre of the slot's nearer end, as for a round hole.
        let e = [a, b]
            .into_iter()
            .flat_map(|q| {
                let diag = corners
                    .map(|(x, y, sx, sy)| if cc > 0.0 { ((x - q.x) * sx + (y - q.y) * sy - cc) / std::f64::consts::SQRT_2 } else { f64::INFINITY });
                [q.x - p.x0, p.x1 - q.x, q.y - p.y0, p.y1 - q.y].into_iter().chain(diag)
            })
            .fold(f64::INFINITY, f64::min);
        if e < r {
            out.push(line(Err, &format!("Hole {} is off the plate", i + 1)));
        } else if e - r < p.limit - 1e-3 {
            // The hole's (or slot's) edge to the plate's: under the limit by more than rounding.
            out.push(line(Warn, &format!("Hole {} is {} mm from the edge, under the {} mm limit", i + 1, f(e - r), f(p.limit))));
        }
        if e >= r && e < 1.5 * d {
            out.push(line(Warn, &format!("Hole {}: edge distance {} (from the slot end's centre) is under 1.5d = {}", i + 1, f(e), f(1.5 * d))));
        }
        if section.is_some_and(|s| cuts_steel(s, *a, *b, r)) {
            out.push(line(Warn, &format!("Hole {} cuts into the profile's steel", i + 1)));
        }
    }
    for (i, (a, b)) in ends.iter().enumerate() {
        for (j, (c, e)) in ends.iter().enumerate().skip(i + 1) {
            let s = seg_dist(*a, *b, *c, *e);
            if s < 2.5 * d {
                out.push(line(Warn, &format!("Holes {} and {} are {} apart at their nearest, under 2.5d = {}", i + 1, j + 1, f(s), f(2.5 * d))));
            }
        }
    }
    if holes.is_empty() {
        out.push(line(Info, "No holes yet: choose Hole and click in the sketch"));
    } else if out.is_empty() {
        let n = holes.len();
        out.push(line(Ok, &format!("{n} hole{}: edge distances and spacing look fine", if n == 1 { "" } else { "s" })));
    }
    if section.is_some_and(|s| !covers(p, s)) {
        out.push(line(Info, "The plate doesn't cover the whole section"));
    }
    out
}

/// The distance between segments `a`–`b` and `c`–`d`.
pub(crate) fn seg_dist(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let to3 = |v: Vec2| Vec3::new(v.x, v.y, 0.0);
    let (m, n) = solidcraft_geom::mesh_distance::closest_on_segments(to3(a), to3(b), to3(c), to3(d));
    m.dist(n)
}

/// Whether the hole of radius `r` round `a`–`b` overlaps the section's steel: inside its outer
/// loop and outside every inner one.
fn cuts_steel(section: &[Vec<[f64; 2]>], a: Vec2, b: Vec2, r: f64) -> bool {
    let v = |q: &[f64; 2]| Vec2::new(q[0], q[1]);
    let edges = || section.iter().flat_map(|lp| lp.iter().zip(lp.iter().cycle().skip(1)).map(move |(p, q)| (v(p), v(q))));
    // Even-odd over every loop: `a` lies in the steel. Otherwise the hole reaches the steel only
    // across one of its edges.
    let crossings = edges().filter(|(p, q)| (p.y > a.y) != (q.y > a.y) && a.x < p.x + (a.y - p.y) / (q.y - p.y) * (q.x - p.x)).count();
    crossings % 2 == 1 || edges().any(|(p, q)| seg_dist(a, b, p, q) < r)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{Expr, FeatureKind, PlaneRef};
    use cad_geom::det::DetMath;
    use solidcraft_kernel::api::{Plane, Vec3};

    pub(crate) fn e(s: &str) -> Expr {
        Expr::from(s)
    }

    fn plate() -> Plate {
        Plate {
            x0: e("-60"),
            x1: e("60"),
            y0: e("-80"),
            y1: e("80"),
            thickness: e("12"),
            hole: None,
            edge_limit: None,
            chamfer: Chamfers { corner: e("5"), top: e("1"), bottom: e("0"), hole_top: e("0.5"), hole_bottom: e("0") },
        }
    }

    fn nums(slot: f64) -> PlateNums {
        PlateNums { x0: -60.0, x1: 60.0, y0: -100.0, y1: 100.0, t: 12.0, hole: 18.0, slot, limit: 0.0, ch: [10.0, 0.0, 0.0, 0.0, 0.0] }
    }

    fn at(x: f64, y: f64, vertical: bool) -> HoleAt {
        HoleAt { x, y, vertical }
    }

    /// An I-beam 100 deep and 50 wide (web 4.5, flanges 7), polylined as `end_frame` does.
    fn ibeam_section() -> Vec<Vec<[f64; 2]>> {
        section_of(frame::Profile::IBeam { height: 100.0, width: 50.0, web: 4.5, flange: 7.0, root_radius: Some(0.0) })
    }

    fn section_of(profile: frame::Profile) -> Vec<Vec<[f64; 2]>> {
        let r = profile.region().unwrap();
        std::iter::once(&r.outer).chain(&r.holes).map(|lp| lp.polyline(0.05).iter().map(|q| [q.x, q.y]).collect()).collect()
    }

    fn levels_and_texts(c: &[Check]) -> Vec<(CheckLevel, &str)> {
        c.iter().map(|c| (c.level, c.text.as_str())).collect()
    }

    #[test]
    fn bolt_clearance_is_iso_273_medium_below_m12_and_bolt_plus_two_above() {
        let holes: Vec<f64> = [4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 30.0].map(clearance).to_vec();
        assert_eq!(holes, [4.5, 5.5, 6.6, 9.0, 11.0, 14.0, 18.0, 32.0]);
        // A plate with no hole of its own takes its bolt's.
        let (p, vals) = (plate(), BTreeMap::new());
        assert_eq!(super::nums(&vals, &p, &e("10 mm"), &e("0 mm")).unwrap().hole, 11.0);
        assert_eq!(super::nums(&vals, &p, &e("16 mm"), &e("0 mm")).unwrap().hole, 18.0);
    }

    #[test]
    fn edge_distance_under_one_and_a_half_d_warns() {
        let c = checks(&nums(0.0), None, &[at(40.0, 0.0, false)], 16.0, &[]);
        let warn = c.iter().find(|c| c.level == CheckLevel::Warn).unwrap();
        assert!(warn.text.contains("edge distance 20") && warn.text.contains("1.5d = 24"), "{c:?}");
        // A slot's edge distance is from its nearer end's centre: 30 long along x puts it 15 nearer.
        let c = checks(&nums(30.0), None, &[at(25.0, 0.0, false)], 16.0, &[]);
        assert!(c.iter().any(|c| c.text == "Hole 1: edge distance 20 (from the slot end's centre) is under 1.5d = 24"), "{c:?}");
        let c = checks(&nums(30.0), None, &[at(25.0, 0.0, true)], 16.0, &[]);
        assert_eq!(levels_and_texts(&c)[0], (CheckLevel::Ok, "1 hole: edge distances and spacing look fine"));
    }

    /// The Hole Edge Limit: read as the plate's (0 unset), a hole whose edge is nearer the plate's
    /// edge (or a corner chamfer) is reported, and a negative one is an error.
    #[test]
    fn end_plate_hole_edge_limit_is_read_checked_and_refused_when_negative() {
        let vals = BTreeMap::new();
        assert_eq!(super::nums(&vals, &plate(), &e("16"), &e("0")).unwrap().limit, 0.0);
        let p = Plate { edge_limit: Some(e("10 mm")), ..plate() };
        assert_eq!(super::nums(&vals, &p, &e("16"), &e("0")).unwrap().limit, 10.0);
        // Ø 18 at x 42 on a plate to x 60: its edge is 9 from the side.
        let limited = PlateNums { limit: 10.0, ch: [0.0; 5], ..nums(0.0) };
        let c = checks(&limited, None, &[at(42.0, 0.0, false), at(0.0, 0.0, false), at(-38.0, 0.0, false)], 4.0, &[]);
        let warns: Vec<_> = c.iter().filter(|c| c.level == CheckLevel::Warn).map(|c| c.text.as_str()).collect();
        assert_eq!(warns, ["Hole 1 is 9 mm from the edge, under the 10 mm limit"], "{c:?}");
        // The corner chamfer's edge counts too.
        let c = checks(&PlateNums { ch: [30.0, 0.0, 0.0, 0.0, 0.0], ..limited }, None, &[at(35.0, 75.0, false)], 4.0, &[]);
        assert!(c.iter().any(|c| c.text.starts_with("Hole 1 is ") && c.text.ends_with("under the 10 mm limit")), "{c:?}");
        // The face plate's own limit, prefixed.
        let c = checks(&nums(0.0), Some(&limited), &[at(42.0, 0.0, false)], 4.0, &[]);
        assert!(c.iter().any(|c| c.text == "Face plate: Hole 1 is 9 mm from the edge, under the 10 mm limit"), "{c:?}");
        // Negative: an error line, and the plate isn't built.
        let bad = PlateNums { limit: -1.0, ..nums(0.0) };
        assert!(checks(&bad, None, &[], 4.0, &[]).iter().any(|c| c.level == CheckLevel::Err && c.text == "The Hole Edge Limit can't be negative"));
        assert!(plate_region(&bad, &[]).unwrap_err().to_string().contains("Hole Edge Limit"));
        assert!(plate_region(&PlateNums { limit: f64::NAN, ..nums(0.0) }, &[]).is_err());
    }

    #[test]
    fn holes_on_the_web_cut_steel() {
        let sec = ibeam_section();
        let c = checks(&nums(0.0), None, &[at(0.0, 0.0, false)], 16.0, &sec);
        assert!(c.iter().any(|c| c.level == CheckLevel::Warn && c.text == "Hole 1 cuts into the profile's steel"), "{c:?}");
        // Clear of the web and the flanges (in the notches beside the web), and outside the section: no cut.
        let c = checks(&nums(0.0), None, &[at(15.0, 0.0, false), at(-15.0, 0.0, false), at(0.0, -75.0, false)], 16.0, &sec);
        assert!(!c.iter().any(|c| c.text.contains("cuts into")), "{c:?}");
        // A slot along y from (15, 0) reaches the flange at y = 43 with its end only when long enough.
        let c = checks(&nums(80.0), None, &[at(15.0, 0.0, true)], 16.0, &sec);
        assert!(c.iter().any(|c| c.text == "Hole 1 cuts into the profile's steel"), "{c:?}");
    }

    #[test]
    fn holes_in_a_tube_cut_steel_only_across_its_wall() {
        let sec = section_of(frame::Profile::RectTube { width: 60.0, height: 60.0, wall: 4.0, outer_radius: None, inner_radius: None });
        assert_eq!(sec.len(), 2, "outline and the tube's hole");
        // Inside the void (the inner loop): no steel.
        let c = checks(&nums(0.0), None, &[at(0.0, 0.0, false)], 16.0, &sec);
        assert!(!c.iter().any(|c| c.text.contains("cuts into")), "{c:?}");
        // Straddling the wall at x = 26..30.
        let c = checks(&nums(0.0), None, &[at(28.0, 0.0, false)], 16.0, &sec);
        assert!(c.iter().any(|c| c.level == CheckLevel::Warn && c.text == "Hole 1 cuts into the profile's steel"), "{c:?}");
    }

    #[test]
    fn face_plate_checks_are_prefixed_and_info_comes_last() {
        let sec = ibeam_section();
        // The end plate is 80 deep, so it doesn't cover the 100-deep section; the face plate is 60 wide.
        let end = PlateNums { y0: -40.0, y1: 40.0, ..nums(0.0) };
        let face = PlateNums { x0: -30.0, x1: 30.0, ch: [0.0; 5], ..end };
        let c = checks(&end, Some(&face), &[at(15.0, 0.0, false)], 16.0, &sec);
        assert_eq!(
            levels_and_texts(&c),
            [
                (CheckLevel::Ok, "1 hole: edge distances and spacing look fine"),
                (CheckLevel::Warn, "Face plate: Hole 1: edge distance 15 (from the slot end's centre) is under 1.5d = 24"),
                (CheckLevel::Info, "The plate doesn't cover the whole section"),
                (CheckLevel::Info, "These checks are placeholders; the standards rules come later"),
            ]
        );
        // The face plate's own Info lines are dropped; errors and spacing carry the prefix.
        let bad = PlateNums { ch: [0.0, 7.0, 6.0, 0.0, 0.0], ..face };
        let c = checks(&nums(0.0), Some(&bad), &[], 16.0, &sec);
        assert_eq!(
            levels_and_texts(&c),
            [
                (CheckLevel::Err, "Face plate: The top and bottom edge chamfers add up to the plate thickness or more"),
                (CheckLevel::Info, "No holes yet: choose Hole and click in the sketch"),
                (CheckLevel::Info, "These checks are placeholders; the standards rules come later"),
            ]
        );
        let c = checks(&nums(0.0), Some(&face), &[at(0.0, 30.0, false), at(0.0, -5.0, false)], 16.0, &[]);
        assert!(c.iter().any(|c| c.text == "Face plate: Holes 1 and 2 are 35 apart at their nearest, under 2.5d = 40"), "{c:?}");
    }

    #[test]
    fn plate_region_area_is_rectangle_less_corners_and_holes() {
        let r = plate_region(&nums(0.0), &[at(-30.0, 50.0, false), at(30.0, -50.0, false)]).unwrap();
        let want = 120.0 * 200.0 - 4.0 * (10.0 * 10.0 / 2.0) - 2.0 * std::f64::consts::PI * 9.0 * 9.0;
        assert!((r.area() - want).abs() < 1e-6 * want, "area {} want {want}", r.area());
        assert!(r.outer.signed_area() > 0.0 && r.outer.segs.len() == 8);
        assert!(r.holes.iter().all(|h| h.signed_area() < 0.0) && r.holes.len() == 2);
    }

    #[test]
    fn slotted_holes_run_along_y_when_vertical() {
        let size = |vertical| {
            let r = plate_region(&nums(30.0), &[at(0.0, 0.0, vertical)]).unwrap();
            let lp = r.holes.first().unwrap();
            assert!(lp.signed_area() < 0.0 && lp.is_closed(1e-9));
            let b = lp.polyline(1e-4).bounds();
            (b.max.x - b.min.x, b.max.y - b.min.y)
        };
        let (w, h) = size(true);
        assert!((w - 18.0).abs() < 1e-3 && (h - 48.0).abs() < 1e-3, "{w} x {h}");
        let (w, h) = size(false);
        assert!((w - 48.0).abs() < 1e-3 && (h - 18.0).abs() < 1e-3, "{w} x {h}");
    }

    #[test]
    fn holes_crossing_the_edge_or_each_other_are_refused() {
        let err = plate_region(&nums(0.0), &[at(55.0, 0.0, false)]).unwrap_err().to_string();
        assert!(err.contains("Hole 1 crosses the plate's edge"), "{err}");
        let err = plate_region(&nums(0.0), &[at(0.0, 0.0, false), at(10.0, 0.0, false)]).unwrap_err().to_string();
        assert!(err.contains("Holes 1 and 2 overlap"), "{err}");
        // A slot reaching the edge, and slots crossing at right angles, are refused too.
        assert!(plate_region(&nums(30.0), &[at(0.0, 80.0, true)]).is_err());
        assert!(plate_region(&nums(30.0), &[at(0.0, 0.0, true), at(0.0, 30.0, false)]).is_err());
        // A corner chamfer cuts into a hole near the corner.
        assert!(plate_region(&nums(0.0), &[at(-50.0, 90.0, false)]).is_err());
        let bad = |f: fn(&mut PlateNums)| {
            let mut p = nums(0.0);
            f(&mut p);
            plate_region(&p, &[]).is_err()
        };
        assert!(bad(|p| p.x1 = p.x0 + 0.5));
        assert!(bad(|p| p.ch[0] = 61.0));
        assert!(bad(|p| p.hole = 0.0));
        assert!(bad(|p| p.y1 = f64::NAN));
        assert!(bad(|p| p.x1 = 2e6));
        assert!(bad(|p| p.slot = 2e6));
        assert!(bad(|p| p.ch[1] = 2e6));
        assert!(plate_region(&nums(0.0), &vec![at(0.0, 0.0, false); MAX_HOLES + 1]).is_err());
        // A chamfer of half the shorter side leaves a hexagon, not zero-length edges.
        let mut p = nums(0.0);
        p.ch[0] = 60.0;
        assert_eq!(plate_region(&p, &[]).unwrap().outer.segs.len(), 6);
    }

    #[test]
    fn near_boundary_sizes_snap_instead_of_making_sub_micron_edges() {
        let segs = |f: fn(&mut PlateNums), holes: &[HoleAt]| {
            let mut p = nums(0.0);
            f(&mut p);
            let r = plate_region(&p, holes).unwrap();
            (r.outer.segs.len(), r.holes.iter().map(|h| h.segs.len()).collect::<Vec<_>>())
        };
        assert_eq!(segs(|p| p.ch[0] = 1e-7, &[]).0, 4);
        assert_eq!(segs(|p| p.ch[0] = -1e-7, &[]).0, 4);
        assert_eq!(segs(|p| p.ch[0] = 60.0 - 1e-7, &[]).0, 6);
        assert_eq!(segs(|p| p.ch[0] = 60.0 + 1e-7, &[]).0, 6);
        assert_eq!(segs(|p| p.slot = 1e-7, &[at(0.0, 0.0, false)]).1, vec![1]);
    }

    fn square(top: f64, bottom: f64) -> PlateNums {
        PlateNums { x0: -50.0, x1: 50.0, y0: -50.0, y1: 50.0, t: 10.0, hole: 18.0, slot: 0.0, limit: 0.0, ch: [0.0, top, bottom, 0.0, 0.0] }
    }

    pub(crate) fn volume(b: &solidcraft_kernel::Body) -> f64 {
        b.volume_at(1e-6).unwrap()
    }

    #[test]
    fn plate_solid_volume_is_region_area_times_thickness() {
        let p = PlateNums { t: 10.0, ..nums(0.0) };
        let holes = [at(-30.0, 50.0, false), at(30.0, -50.0, false)];
        let want = plate_region(&p, &holes).unwrap().area() * 10.0;
        let v = volume(&plate_solid(&p, &holes, &[]).unwrap());
        assert!((v - want).abs() < 1e-6 * want, "volume {v} want {want}");
    }

    #[test]
    fn edge_chamfers_take_their_triangles_off() {
        let v = volume(&plate_solid(&square(2.0, 0.0), &[], &[]).unwrap());
        let want = 100.0 * 100.0 * 10.0 - 4.0 * 100.0 * 2.0 * 2.0 / 2.0;
        assert!((v - want).abs() < 1e-3 * want, "volume {v} want {want}");
        // 1 mm hole chamfers take a ring off each end of the Ø18 hole: a 1 × 1 / 2 triangle
        // turned round the axis at its centroid's radius, 9 + 1/3 (Pappus).
        let plain = volume(&plate_solid(&square(0.0, 0.0), &[at(0.0, 0.0, false)], &[]).unwrap());
        let p = PlateNums { ch: [0.0, 0.0, 0.0, 1.0, 1.0], ..square(0.0, 0.0) };
        let v = volume(&plate_solid(&p, &[at(0.0, 0.0, false)], &[]).unwrap());
        let ring = 2.0 * (0.5 * 2.0 * std::f64::consts::PI * (9.0 + 1.0 / 3.0));
        assert!((plain - v - ring).abs() < 1e-3 * ring, "removed {} want {ring}", plain - v);
        // Every chamfer at once on a chamfered outline with slots both ways.
        let p = PlateNums { ch: [10.0, 1.0, 1.0, 1.0, 1.0], ..nums(30.0) };
        let holes = [at(-30.0, 50.0, true), at(30.0, -50.0, false)];
        let full = plate_region(&p, &holes).unwrap().area() * 12.0;
        let v = volume(&plate_solid(&p, &holes, &[]).unwrap());
        assert!(v < full - 1.0, "volume {v} not less than {full}");
    }

    /// Whether `a` and `b` have the same faces, in the same order, with the same edges.
    fn same_faces(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
        a.face_count() == b.face_count()
            && a.vertex_count() == b.vertex_count()
            && (0..a.face_count()).all(|i| a.face_edge_polylines(i) == b.face_edge_polylines(i))
    }

    #[test]
    fn plate_solids_are_built_once_per_numbers_and_again_when_they_change() {
        let p = PlateNums { ch: [5.0, 1.0, 1.0, 0.5, 0.5], ..nums(20.0) };
        let holes = [at(-30.0, 50.0, true), at(30.0, -50.0, false)];
        PLATE_SOLIDS.set(0);
        let first = plate_solid(&p, &holes, &[]).unwrap();
        let again = plate_solid(&p, &holes, &[]).unwrap();
        assert_eq!(PLATE_SOLIDS.get(), 1, "the same numbers are built once");
        assert!(again.same_shape(&first));
        // What is given again is what a fresh build gives.
        let fresh = build_plate_solid(&p, &holes, &[]).unwrap();
        assert!(!fresh.same_shape(&first));
        assert!((volume(&fresh) - volume(&first)).abs() < 1e-9 * volume(&first));
        assert!(same_faces(&fresh, &first));
        // Any number changed is built: the thickness, a chamfer, a hole moved, one fewer or turned.
        PLATE_SOLIDS.set(0);
        let changed = [
            (PlateNums { t: 14.0, ..p }, holes.to_vec()),
            (PlateNums { ch: [5.0, 1.0, 1.5, 0.5, 0.5], ..p }, holes.to_vec()),
            (p, vec![holes[0], at(30.0, -40.0, false)]),
            (p, vec![holes[0]]),
            (p, vec![holes[0], at(30.0, -50.0, true)]),
        ];
        for (n, h) in &changed {
            let b = plate_solid(n, h, &[]).unwrap();
            assert!(!b.same_shape(&first));
            assert!(same_faces(&b, &build_plate_solid(n, h, &[]).unwrap()));
        }
        assert_eq!(PLATE_SOLIDS.get(), 2 * changed.len());
    }

    #[test]
    fn recent_keeps_the_latest_used_and_drops_the_oldest_past_its_cap() {
        let same = |a: &u32, b: &u32| a == b;
        let mut r: Recent<u32, &str> = Recent::new(2);
        assert!(r.put(1, "a", same).is_empty());
        assert!(r.put(2, "b", same).is_empty());
        assert_eq!(r.get(|k| *k == 1), Some("a"));
        // 2 is now the least lately used, and given back to be dropped.
        assert_eq!(r.put(3, "c", same), vec![(2, "b")]);
        assert_eq!(r.len(), 2);
        assert_eq!(r.get(|k| *k == 2), None);
        assert_eq!(r.get(|k| *k == 1), Some("a"));
        assert_eq!(r.get(|k| *k == 3), Some("c"));
        // A key put again (two threads that both built it) is kept once, the latest value.
        assert_eq!(r.put(1, "A", same), vec![(1, "a")]);
        assert_eq!(r.len(), 2);
        assert_eq!(r.get(|k| *k == 1), Some("A"));
        let mut none: Recent<u32, u32> = Recent::new(0);
        assert_eq!(none.put(1, 1, |a, b| a == b), vec![(1, 1)]);
        assert_eq!(none.get(|_| true), None);
    }

    #[test]
    fn a_plate_built_fast_is_never_given_to_certified_work() {
        // Chamfered, so the fast build may leave faces unchecked.
        let p = PlateNums { ch: [5.0, 1.0, 1.0, 0.5, 0.5], ..nums(0.0) };
        let holes = [at(-30.0, 50.0, false)];
        PLATE_SOLIDS.set(0);
        let fast = kernel::with_rigor(kernel::rigor::Rigor::Fast, || plate_solid(&p, &holes, &[])).unwrap();
        let certified = kernel::with_rigor(kernel::rigor::Rigor::Certified, || plate_solid(&p, &holes, &[])).unwrap();
        assert_eq!(PLATE_SOLIDS.get(), 2, "each rigor builds its own");
        assert!(!certified.same_shape(&fast));
        assert!(certified.unchecked_faces().is_empty(), "{:?}", certified.unchecked_faces());
        // Each is given again to work of its own rigor.
        let again = kernel::with_rigor(kernel::rigor::Rigor::Fast, || plate_solid(&p, &holes, &[])).unwrap();
        assert!(again.same_shape(&fast));
        assert!(plate_solid(&p, &holes, &[]).unwrap().same_shape(&certified));
        assert_eq!(PLATE_SOLIDS.get(), 2);
    }

    #[test]
    fn chamfers_adding_past_the_thickness_are_refused() {
        let err = plate_solid(&square(6.0, 6.0), &[], &[]).unwrap_err().to_string();
        assert!(err.contains("add up to the plate thickness or more"), "{err}");
        // Exactly the thickness leaves a knife edge: refused too.
        assert!(plate_solid(&square(5.0, 5.0), &[], &[]).is_err());
        let p = PlateNums { ch: [0.0, 0.0, 0.0, 6.0, 6.0], ..square(0.0, 0.0) };
        let err = plate_solid(&p, &[at(0.0, 0.0, false)], &[]).unwrap_err().to_string();
        assert!(err.contains("hole chamfers add up to the plate thickness or more"), "{err}");
        assert!(plate_solid(&PlateNums { t: f64::NAN, ..square(0.0, 0.0) }, &[], &[]).is_err());
        assert!(plate_solid(&square(-1.0, 0.0), &[], &[]).is_err());
    }

    /// `v` turned `deg` degrees about X, or about Y.
    fn rot_x(v: Vec3, deg: f64) -> Vec3 {
        let (s, c) = deg.to_radians().det_sin_cos();
        Vec3::new(v.x, v.y * c - v.z * s, v.y * s + v.z * c)
    }

    fn rot_y(v: Vec3, deg: f64) -> Vec3 {
        let (s, c) = deg.to_radians().det_sin_cos();
        Vec3::new(v.x * c + v.z * s, v.y, v.z * c - v.x * s)
    }

    #[test]
    fn square_end_has_no_tilt() {
        let (tilt, ..) = tilt_of(Vec3::Z, Vec3::Z, Vec3::X, Vec3::Y).unwrap();
        assert!(tilt.abs() < 1e-12, "{tilt}");
        // The start of a member faces back along it: still square.
        let (tilt, ..) = tilt_of(Vec3::Z, -Vec3::Z, Vec3::X, Vec3::Y).unwrap();
        assert!(tilt.abs() < 1e-12, "{tilt}");
    }

    #[test]
    fn tilt_about_x() {
        let (tilt, axis, sign) = tilt_of(Vec3::Z, rot_x(Vec3::Z, 40.0), Vec3::X, Vec3::Y).unwrap();
        assert!((tilt - 40f64.to_radians()).abs() < 1e-9, "{}", tilt.to_degrees());
        assert_eq!(axis, TiltAxis::X);
        // Sloping the other way flips the sign, not the tilt.
        let (tilt, axis, other) = tilt_of(Vec3::Z, rot_x(Vec3::Z, -40.0), Vec3::X, Vec3::Y).unwrap();
        assert!((tilt - 40f64.to_radians()).abs() < 1e-9 && axis == TiltAxis::X && other == -sign, "{sign} {other}");
        // About y, at a member's start (the face looking back along it).
        let (tilt, axis, _) = tilt_of(Vec3::Z, -rot_y(Vec3::Z, 25.0), Vec3::X, Vec3::Y).unwrap();
        assert!((tilt - 25f64.to_radians()).abs() < 1e-9 && axis == TiltAxis::Y, "{} {axis:?}", tilt.to_degrees());
    }

    #[test]
    fn compound_cut_is_refused() {
        let err = tilt_of(Vec3::Z, rot_y(rot_x(Vec3::Z, 30.0), 20.0), Vec3::X, Vec3::Y).unwrap_err().to_string();
        assert!(err.contains("compound cut"), "{err}");
        // A face lying along the member is no end at all.
        assert!(tilt_of(Vec3::Z, Vec3::X, Vec3::X, Vec3::Y).is_err());
    }

    fn library(json: serde_json::Value) -> crate::frame::MemberProfile {
        crate::frame::MemberProfile::Library { profile: serde_json::from_value(json).unwrap() }
    }

    fn i_beam(height: &str) -> crate::frame::MemberProfile {
        library(serde_json::json!({"kind": "i_beam", "height": height, "width": "100", "web": "5.6", "flange": "8.5"}))
    }

    fn variant(profile: crate::frame::MemberProfile, deg: f64) -> Variant {
        Variant { profile, tilt: deg.to_radians(), axis: TiltAxis::X, sign: None }
    }

    #[test]
    fn misfit_names_profile_and_angle() {
        let want = variant(i_beam("200"), 40.0);
        assert_eq!(misfit(&want, &variant(i_beam("200"), 40.04)), None);
        // The same size written another way fits: profiles compare by value.
        assert_eq!(misfit(&want, &variant(i_beam("200 mm"), 40.0)), None);
        let why = misfit(&want, &variant(i_beam("200"), 40.1)).unwrap();
        assert!(why.contains("40.1°"), "{why}");
        let channel = library(serde_json::json!({"kind": "channel", "height": "100", "width": "50", "web": "6", "flange": "8"}));
        let why = misfit(&want, &variant(channel, 40.0)).unwrap();
        assert!(why.contains("Channel 100x50x6"), "{why}");
        let why = misfit(&want, &variant(i_beam("210"), 40.0)).unwrap();
        assert!(why.contains("I-Beam 210x100x5.6"), "{why}");
        // About the other axis, or sloping the other way when the sign counts.
        assert!(misfit(&want, &Variant { axis: TiltAxis::Y, ..variant(i_beam("200"), 40.0) }).is_some());
        let signed = Variant { sign: Some(1), ..variant(i_beam("200"), 40.0) };
        assert!(misfit(&signed, &Variant { sign: Some(-1), ..signed.clone() }).is_some());
        assert_eq!(misfit(&signed, &signed), None);
        let sketch = crate::frame::MemberProfile::Sketch { sketch: crate::SketchId(1), profiles: crate::document::all_profiles() };
        let why = misfit(&variant(sketch.clone(), 0.0), &variant(sketch, 0.0)).unwrap();
        assert!(why.contains("not supported yet: sketch profiles"), "{why}");
    }

    #[test]
    fn channel_is_symmetric_about_x_only() {
        let channel = library(serde_json::json!({"kind": "channel", "height": "100", "width": "50", "web": "6", "flange": "8"}));
        assert!(symmetric_about(&channel, TiltAxis::X) && !symmetric_about(&channel, TiltAxis::Y));
        assert!(symmetric_about(&i_beam("200"), TiltAxis::X) && symmetric_about(&i_beam("200"), TiltAxis::Y));
        let angle = library(serde_json::json!({"kind": "angle", "width": "50", "height": "50", "thickness": "5"}));
        assert!(!symmetric_about(&angle, TiltAxis::X) && !symmetric_about(&angle, TiltAxis::Y));
        let sketch = crate::frame::MemberProfile::Sketch { sketch: crate::SketchId(1), profiles: crate::document::all_profiles() };
        assert!(!symmetric_about(&sketch, TiltAxis::X) && !symmetric_about(&sketch, TiltAxis::Y));
    }

    #[test]
    fn end_frames_of_a_square_end_and_a_mitred_end() {
        // An L of 40 tubes, mitred at (600, 0): the first member's start is square, its end cut at
        // 45° about the profile's vertical axis.
        let mut sk = solidcraft_sketch::Sketch::new();
        let p: Vec<usize> = [(0.0, 0.0), (600.0, 0.0), (600.0, 400.0)].iter().map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        sk.add_line_pts(p[0], p[1], None).unwrap();
        sk.add_line_pts(p[1], p[2], None).unwrap();
        let mut doc = Document::new("end frames");
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        let kind = serde_json::from_value(serde_json::json!({"type": "frame_member", "path_sketch": sketch, "corner": "mitre",
            "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": "40", "height": "40", "wall": "2"}}}))
        .unwrap();
        doc.add_feature(kind, None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let vals = doc.evaluation_values();
        // The end face of the member along x whose normal is `dir` (either way).
        let end_at = |dir: Vec3| {
            st.bodies
                .iter()
                .filter(|b| b.body.exact_bounds().unwrap().min.x < 1.0)
                .find_map(|b| {
                    let i = (0..b.body.face_count()).find(|i| b.body.planar_face(*i).is_some_and(|f| f.normal().dot(dir).abs() > 1.0 - 1e-9))?;
                    let picked = b.body.planar_face(i)?;
                    let anchor = doc.capture_face_anchor(b, i, &picked, &[], 0, &[]).unwrap();
                    let plane = PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor)), centred: false };
                    let member = crate::end_cap::member(&doc, &st, &plane).unwrap();
                    Some(end_frame(&doc, &vals, 0, &st, &End { plane, member, number: 1, turn: 0.0 }))
                })
                .unwrap()
        };
        let square = end_at(Vec3::X).unwrap();
        let mitre = end_at(Vec3::new(1.0, 1.0, 0.0).normalized().unwrap()).unwrap();
        // A side of the tube is no end.
        let err = end_at(Vec3::Z).unwrap_err().to_string();
        assert!(err.contains("the picked face is not an end of the member"), "{err}");
        assert!(square.plane.origin.dist(Vec3::ZERO) < 1e-6, "{:?}", square.plane.origin);
        assert!(mitre.plane.origin.dist(Vec3::new(600.0, 0.0, 0.0)) < 1e-6, "{:?}", mitre.plane.origin);
        assert_eq!(square.hand, -mitre.hand);
        assert!(square.variant.tilt.abs() < 1e-9 && (mitre.variant.tilt - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
        // The tube is symmetric: no slope kept. Its vertical axis is the profile's y.
        assert_eq!(mitre.variant.sign, None);
        assert_eq!(mitre.variant.axis, TiltAxis::Y);
        assert_eq!(misfit(&square.variant, &square.variant), None);
        assert!(misfit(&square.variant, &mitre.variant).unwrap().contains("45° cut"));
        // The section lies on the face: 40 square at the square end, 40√2 wide across the mitre.
        let size = |f: &EndFrame| {
            let b: solidcraft_geom::Aabb2 = f.section[0].iter().map(|q| Vec2::new(q[0], q[1])).collect();
            (b.max.x - b.min.x, b.max.y - b.min.y, b.max.x + b.min.x, b.max.y + b.min.y)
        };
        let (w, h, cx, cy) = size(&square);
        assert!((w - 40.0).abs() < 1e-6 && (h - 40.0).abs() < 1e-6 && cx.abs() < 1e-6 && cy.abs() < 1e-6, "{w} {h} {cx} {cy}");
        let (w, h, ..) = size(&mitre);
        assert!((w - 40.0 * 2f64.sqrt()).abs() < 1e-6 && (h - 40.0).abs() < 1e-6, "{w} {h}");
        assert_eq!(square.section.len(), 2, "outline and the tube's hole");
        // The plate's x and y lie in the face.
        for f in [&square, &mitre] {
            let n = f.plane.normal();
            assert!(n.dot(Vec3::Z).abs() < 1e-9 && f.plane.y.dot(Vec3::Z).abs() > 1.0 - 1e-9, "{:?}", f.plane);
        }
    }

    /// A sketch on XY of `lines`, each from its first point to its second.
    pub(crate) fn lines_sketch(lines: &[[[f64; 2]; 2]]) -> FeatureKind {
        let mut sk = solidcraft_sketch::Sketch::new();
        for [a, b] in lines {
            let a = sk.add_point(Vec2::new(a[0], a[1]), None).unwrap();
            let b = sk.add_point(Vec2::new(b[0], b[1]), None).unwrap();
            sk.add_line_pts(a, b, None).unwrap();
        }
        FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }
    }

    /// A Frame Member named `name` along each of `lines`, in `profile`, with `extra` fields.
    pub(crate) fn member_kind(sketch: u64, profile: serde_json::Value, name: &str, extra: serde_json::Value) -> FeatureKind {
        let mut p = serde_json::json!({"type": "frame_member", "path_sketch": sketch, "body_name": name,
            "profile": {"source": "library", "profile": profile}});
        for (k, v) in extra.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        serde_json::from_value(p).unwrap()
    }

    pub(crate) fn tube() -> serde_json::Value {
        serde_json::json!({"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"})
    }

    pub(crate) fn beam(height: &str) -> serde_json::Value {
        serde_json::json!({"kind": "i_beam", "height": height, "width": "100", "web": "6", "flange": "8"})
    }

    /// Adds one member along `line` and returns the Frame Member's id.
    pub(crate) fn add_member(doc: &mut Document, line: [[f64; 2]; 2], profile: serde_json::Value, name: &str, extra: serde_json::Value) -> u64 {
        let sketch = doc.add_feature(lines_sketch(&[line]), None).unwrap();
        doc.add_feature(member_kind(sketch, profile, name, extra), None).unwrap()
    }

    /// The end of body `name` whose face lies on the plane `p·dir = at` (normal along `dir`).
    pub(crate) fn end_at(doc: &Document, st: &ModelState, name: &str, dir: Vec3, at: f64, number: u32) -> End {
        let b = st.body(name).unwrap_or_else(|| panic!("no body {name}: {:?}", st.bodies.iter().map(|b| &b.name).collect::<Vec<_>>()));
        let i = (0..b.body.face_count())
            .find(|i| b.body.planar_face(*i).is_some_and(|f| f.normal().dot(dir).abs() > 1.0 - 1e-9 && (f.origin.dot(dir) - at).abs() < 1e-6))
            .unwrap();
        let picked = b.body.planar_face(i).unwrap();
        let anchor = doc.capture_face_anchor(b, i, &picked, &[], 0, &[]).unwrap();
        let plane = PlaneRef::Face { plane: picked, at: picked.origin, name: None, anchor: Some(Box::new(anchor)), centred: false };
        let member = crate::end_cap::member(doc, st, &plane).unwrap();
        End { plane, member, number, turn: 0.0 }
    }

    pub(crate) fn rect(x0: f64, x1: f64, y0: f64, y1: f64, t: f64) -> Plate {
        let z = || e("0");
        Plate {
            x0: e(&x0.to_string()),
            x1: e(&x1.to_string()),
            y0: e(&y0.to_string()),
            y1: e(&y1.to_string()),
            thickness: e(&t.to_string()),
            hole: None,
            edge_limit: None,
            chamfer: Chamfers { corner: z(), top: z(), bottom: z(), hole_top: z(), hole_bottom: z() },
        }
    }

    /// An Endplate Connector `EP-1` on `ends`, of the first end's variant, with M16 bolts.
    pub(crate) fn connector(
        doc: &Document,
        st: &ModelState,
        ends: Vec<End>,
        plate: Plate,
        holes: Vec<Hole>,
        face: Option<FacePlate>,
        direction: crate::end_cap::Direction,
    ) -> FeatureKind {
        let variant = end_frame(doc, &doc.evaluation_values(), 0, st, ends.first().unwrap()).unwrap().variant;
        FeatureKind::FrameEndPlate {
            mark: "EP-1".into(),
            variant,
            ends,
            plate,
            holes,
            bolt: e("16"),
            slot: e("0"),
            face,
            mating: None,
            trim_unsupported: false,
            direction,
        }
    }

    /// Evaluates `doc`; the end plate feature `fid` must not fail. Its warning and the state.
    pub(crate) fn run(doc: &Document, fid: u64) -> (Option<String>, std::sync::Arc<ModelState>) {
        let mut model = crate::Model::new();
        model.evaluate(doc);
        let r = model.results.iter().find(|r| r.id == fid).unwrap();
        assert!(r.error.is_none(), "{:?}", r.error);
        (r.warning.clone(), model.state())
    }

    pub(crate) fn bounds(st: &ModelState, name: &str) -> solidcraft_geom::Aabb3 {
        st.body(name).unwrap_or_else(|| panic!("no body {name}")).body.exact_bounds().unwrap()
    }

    /// A 600 tube `T` along X from the origin, evaluated.
    pub(crate) fn tube_doc() -> (Document, std::sync::Arc<ModelState>) {
        let mut doc = Document::new("end plates");
        add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], tube(), "T", serde_json::json!({}));
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        (doc, model.state())
    }

    #[test]
    fn end_plates_sit_on_each_end_and_cut_the_member_back() {
        let (mut doc, st) = tube_doc();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1), end_at(&doc, &st, "T", Vec3::X, 600.0, 2)];
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (warning, st) = run(&doc, fid);
        assert_eq!(warning, None);
        for name in ["EP-1.1", "EP-1.2"] {
            let v = volume(&st.body(name).unwrap().body);
            assert!((v - 80.0 * 80.0 * 10.0).abs() < 1e-6 * v, "{name}: {v}");
        }
        let (a, b, t) = (bounds(&st, "EP-1.1"), bounds(&st, "EP-1.2"), bounds(&st, "T"));
        assert!((t.max.x - t.min.x - 580.0).abs() < 1e-6, "{t:?}");
        // Each plate stands where the member's end was.
        assert!(a.min.x.abs() < 1e-6 && (a.max.x - 10.0).abs() < 1e-6, "{a:?}");
        assert!((b.min.x - 590.0).abs() < 1e-6 && (b.max.x - 600.0).abs() < 1e-6, "{b:?}");
    }

    /// Turning an end's plate moves the plate and its holes about the profile's centre, the same way
    /// round seen from outside at either end, and leaves the member and the other plate alone.
    #[test]
    fn a_turned_end_turns_its_plate_and_holes_anticlockwise_from_outside() {
        let (doc0, st0) = tube_doc();
        // 20 above the profile's centre and 100 below, 30 and 50 to its sides; one hole low down.
        let build = |turns: [f64; 2], direction: crate::end_cap::Direction| {
            let mut doc = doc0.clone();
            let mut ends = vec![end_at(&doc, &st0, "T", Vec3::X, 0.0, 1), end_at(&doc, &st0, "T", Vec3::X, 600.0, 2)];
            for (end, turn) in ends.iter_mut().zip(turns) {
                end.turn = turn;
            }
            let holes = vec![Hole { x: e("0"), y: e("-80"), vertical: false }];
            let kind = connector(&doc, &st0, ends, rect(-30.0, 50.0, -100.0, 20.0, 10.0), holes, None, direction);
            let fid = doc.add_feature(kind, None).unwrap();
            let (warning, st) = run(&doc, fid);
            assert_eq!(warning, None);
            st
        };
        let inward = crate::end_cap::Direction::Inward;
        let was = build([0.0, 0.0], inward);
        for (name, out) in [("EP-1.1", -1.0), ("EP-1.2", 1.0)] {
            let i = usize::from(name == "EP-1.2");
            let b = bounds(&was, name);
            for turn in [90.0, 180.0, 270.0, -90.0] {
                let mut turns = [0.0, 0.0];
                turns[i] = turn;
                let st = build(turns, inward);
                let t = bounds(&st, name);
                // About the end's outward normal, ±X: a quarter turn takes (y, z) to (-z, y) about +X.
                let quarter = |(y, z): (f64, f64)| (-z * out, y * out);
                let steps = (turn / 90.0_f64).rem_euclid(4.0) as usize;
                let (mut p, mut q) = ((b.min.y, b.min.z), (b.max.y, b.max.z));
                for _ in 0..steps {
                    (p, q) = (quarter(p), quarter(q));
                }
                let want = [p.0.min(q.0), p.0.max(q.0), p.1.min(q.1), p.1.max(q.1)];
                let got = [t.min.y, t.max.y, t.min.z, t.max.z];
                assert!(want.iter().zip(got).all(|(a, b)| (a - b).abs() < 1e-6), "{name} by {turn}: {got:?}, not {want:?}");
                assert!((t.min.x - b.min.x).abs() < 1e-6 && (t.max.x - b.max.x).abs() < 1e-6, "{t:?}");
                // Its hole went with it, and the member and the other plate stay as they were.
                assert!((volume(&st.body(name).unwrap().body) - volume(&was.body(name).unwrap().body)).abs() < 1e-3);
                let other = if i == 0 { "EP-1.2" } else { "EP-1.1" };
                for same in [other, "T"] {
                    let (a, b) = (bounds(&st, same), bounds(&was, same));
                    assert!(a.min.dist(b.min) < 1e-6 && a.max.dist(b.max) < 1e-6, "{same}: {a:?} {b:?}");
                }
            }
        }
    }

    /// The section is where the member is, so a turned plate sees it turned the other way: the
    /// member is still cut back whole on a mitred end, and a flipped mitre keeps its variant.
    #[test]
    fn a_turned_plate_sees_the_section_turned_and_keeps_the_type() {
        let (doc, st) = tube_doc();
        let vals = doc.evaluation_values();
        let mut end = end_at(&doc, &st, "T", Vec3::X, 600.0, 1);
        let was = end_frame(&doc, &vals, 0, &st, &end).unwrap();
        end.turn = 30.0;
        let fr = end_frame(&doc, &vals, 0, &st, &end).unwrap();
        assert_eq!(misfit(&was.variant, &fr.variant), None);
        for (a, b) in was.section.iter().flatten().zip(fr.section.iter().flatten()) {
            let (a, b) = (was.plane.to_world(Vec2::new(a[0], a[1])), fr.plane.to_world(Vec2::new(b[0], b[1])));
            assert!(a.dist(b) < 1e-9, "{a:?} {b:?}");
        }
        assert!((was.plane.x.dot(fr.plane.x) - 30f64.to_radians().det_cos()).abs() < 1e-12);
        end.turn = f64::NAN;
        assert!(end_frame(&doc, &vals, 0, &st, &end).is_err());
    }

    #[test]
    fn a_turned_plate_names_its_holes_on_steel_and_the_section_it_misses() {
        // An I-beam 100 deep and 50 wide on a plate as deep and as wide, holes beside the web.
        let s = ibeam_section();
        let quarter: Vec<Vec<[f64; 2]>> = s.iter().map(|lp| lp.iter().map(|q| [-q[1], q[0]]).collect()).collect();
        let p = PlateNums { x0: -30.0, x1: 30.0, y0: -60.0, y1: 60.0, hole: 10.0, ..nums(0.0) };
        let holes = [at(-15.0, 0.0, false), at(15.0, 0.0, false)];
        assert_eq!(turned_check("EP-1.2", 90.0, &p, &holes, &s), None);
        assert_eq!(
            turned_check("EP-1.2", 90.0, &p, &holes, &quarter).map(|c| c.text).as_deref(),
            Some("EP-1.2, turned 90°: holes 1, 2 cut into the profile's steel; the plate doesn't cover the whole section")
        );
        assert_eq!(turned_check("EP-1.2", 90.0, &p, &[], &s), None);
    }

    #[test]
    fn outward_plates_leave_the_member_alone() {
        let (mut doc, st) = tube_doc();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1), end_at(&doc, &st, "T", Vec3::X, 600.0, 2)];
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], None, crate::end_cap::Direction::Outward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (_, st) = run(&doc, fid);
        let (a, b, t) = (bounds(&st, "EP-1.1"), bounds(&st, "EP-1.2"), bounds(&st, "T"));
        assert!(t.min.x.abs() < 1e-6 && (t.max.x - 600.0).abs() < 1e-6, "{t:?}");
        assert!((a.min.x + 10.0).abs() < 1e-6 && a.max.x.abs() < 1e-6, "{a:?}");
        assert!((b.min.x - 600.0).abs() < 1e-6 && (b.max.x - 610.0).abs() < 1e-6, "{b:?}");
    }

    #[test]
    fn face_plate_sits_outside_the_end_plate() {
        let (mut doc, st) = tube_doc();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1), end_at(&doc, &st, "T", Vec3::X, 600.0, 2)];
        let face = FacePlate { plate: rect(-50.0, 50.0, -50.0, 50.0, 12.0), slot: e("0") };
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], Some(face), crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        PLATE_SOLIDS.set(0);
        PLATE_CALLS.set(0);
        let (_, st) = run(&doc, fid);
        // Two ends, one of each hand: an end plate and a face plate asked for each way, never
        // one per end. Neither plate has holes and each is symmetric, so its other hand has its
        // very numbers and is given again ([`plate_solid`]), not built.
        assert_eq!(PLATE_CALLS.get(), 4);
        assert_eq!(PLATE_SOLIDS.get(), 2);
        let t = bounds(&st, "T");
        assert!((t.min.x - 22.0).abs() < 1e-6 && (t.max.x - 578.0).abs() < 1e-6, "{t:?}");
        let (ep, fp) = (bounds(&st, "EP-1.1"), bounds(&st, "EP-1.1 FP"));
        assert!(fp.min.x.abs() < 1e-6 && (fp.max.x - 12.0).abs() < 1e-6 && (ep.min.x - 12.0).abs() < 1e-6, "{ep:?} {fp:?}");
        let (ep, fp) = (bounds(&st, "EP-1.2"), bounds(&st, "EP-1.2 FP"));
        assert!((fp.max.x - 600.0).abs() < 1e-6 && (fp.min.x - 588.0).abs() < 1e-6 && (ep.max.x - 588.0).abs() < 1e-6, "{ep:?} {fp:?}");
        assert!((fp.max.y - fp.min.y - 100.0).abs() < 1e-6, "{fp:?}");
    }

    #[test]
    fn a_member_changed_upstream_drops_only_its_plate() {
        let mut doc = Document::new("end plates");
        let first = add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], beam("200"), "B1", serde_json::json!({}));
        add_member(&mut doc, [[0.0, 500.0], [600.0, 500.0]], beam("200"), "B2", serde_json::json!({}));
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let ends = vec![end_at(&doc, &st, "B1", Vec3::X, 600.0, 1), end_at(&doc, &st, "B2", Vec3::X, 600.0, 2)];
        let kind = connector(&doc, &st, ends, rect(-60.0, 60.0, -110.0, 110.0, 10.0), vec![], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let sketch = doc.features.iter().find(|f| f.id == first).and_then(|f| match &f.kind {
            FeatureKind::FrameMember { path_sketch, .. } => *path_sketch,
            _ => None,
        });
        doc.feature_mut(first).unwrap().kind = member_kind(sketch.unwrap().0, beam("220"), "B1", serde_json::json!({}));
        let (warning, st) = run(&doc, fid);
        let warning = warning.unwrap();
        assert!(warning.contains("EP-1.1") && warning.contains("I-Beam 220x100x6"), "{warning}");
        assert!(st.body("EP-1.1").is_none() && st.body("EP-1.2").is_some());
        // The skipped end's member is left as it was; the other is cut back.
        let (b1, b2) = (bounds(&st, "B1"), bounds(&st, "B2"));
        assert!((b1.max.x - 600.0).abs() < 1e-6 && (b2.max.x - 590.0).abs() < 1e-6, "{b1:?} {b2:?}");
    }

    #[test]
    fn inward_plates_longer_than_the_member_are_skipped() {
        let mut doc = Document::new("end plates");
        add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], tube(), "T", serde_json::json!({}));
        add_member(&mut doc, [[0.0, 200.0], [15.0, 200.0]], tube(), "S", serde_json::json!({}));
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 600.0, 1), end_at(&doc, &st, "S", Vec3::X, 15.0, 2)];
        let face = FacePlate { plate: rect(-40.0, 40.0, -40.0, 40.0, 12.0), slot: e("0") };
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], Some(face), crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (warning, st) = run(&doc, fid);
        let warning = warning.unwrap();
        assert!(warning.contains("EP-1.2 needs a longer member for an inward plate 22 mm thick"), "{warning}");
        assert!(st.body("EP-1.2").is_none() && st.body("EP-1.2 FP").is_none() && st.body("EP-1.1 FP").is_some());
        let s = bounds(&st, "S");
        assert!((s.max.x - 15.0).abs() < 1e-6, "{s:?}");
    }

    #[test]
    fn every_end_skipped_fails_the_feature_with_the_first_reason() {
        let mut doc = Document::new("end plates");
        add_member(&mut doc, [[0.0, 0.0], [15.0, 0.0]], tube(), "S", serde_json::json!({}));
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let ends = vec![end_at(&doc, &st, "S", Vec3::X, 15.0, 1)];
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 20.0), vec![], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        model.evaluate(&doc);
        let err = model.results.iter().find(|r| r.id == fid).and_then(|r| r.error.clone()).unwrap();
        assert!(err.contains("EP-1.1 needs a longer member"), "{err}");
    }

    #[test]
    fn an_end_listed_twice_is_skipped_and_the_others_kept() {
        let (mut doc, st) = tube_doc();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1), end_at(&doc, &st, "T", Vec3::X, 0.0, 2), end_at(&doc, &st, "T", Vec3::X, 600.0, 3)];
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (warning, st) = run(&doc, fid);
        let warning = warning.unwrap();
        assert!(warning.contains("EP-1.2: the same end as EP-1.1"), "{warning}");
        assert!(st.body("EP-1.1").is_some() && st.body("EP-1.2").is_none() && st.body("EP-1.3").is_some());
    }

    #[test]
    fn next_mark_and_fresh_marks_keep_every_type_its_own() {
        let (mut doc, st) = tube_doc();
        assert_eq!(next_mark(&doc), "EP-1");
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1)];
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], None, crate::end_cap::Direction::Outward);
        let first = doc.add_feature(kind.clone(), None).unwrap();
        let copies = [doc.add_feature(kind.clone(), None).unwrap(), doc.add_feature(kind, None).unwrap()];
        fresh_marks(&mut doc, &copies);
        let mark = |id: u64| match &doc.feature(id).unwrap().kind {
            FeatureKind::FrameEndPlate { mark, .. } => mark.clone(),
            k => panic!("{k:?}"),
        };
        assert_eq!([mark(first), mark(copies[0]), mark(copies[1])], ["EP-1", "EP-2", "EP-3"]);
        assert_eq!(next_mark(&doc), "EP-4");
        // A body called as a plate of a type would be keeps its name: the type gets another mark.
        let other = doc.add_feature(FeatureKind::Remove { bodies: vec!["T".into()], body_features: vec![] }, None).unwrap();
        for (name, next) in [("EP-4.7", "EP-5"), ("EP-4.7 FP", "EP-5"), ("EP-4", "EP-4"), ("EP-4.7 (2)", "EP-4"), ("EP-5.1", "EP-4")] {
            doc.feature_mut(other).unwrap().body_names = vec![name.to_string()];
            assert_eq!(next_mark(&doc), next, "{name}");
        }
    }

    #[test]
    fn left_handed_ends_get_the_mirror_image() {
        let (mut doc, st) = tube_doc();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1), end_at(&doc, &st, "T", Vec3::X, 600.0, 2)];
        let vals = doc.evaluation_values();
        let frames: Vec<EndFrame> = ends.iter().map(|end| end_frame(&doc, &vals, 0, &st, end).unwrap()).collect();
        assert_eq!(frames[0].hand, -frames[1].hand);
        let hole = Hole { x: e("20"), y: e("50"), vertical: false };
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 80.0, 10.0), vec![hole], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        PLATE_SOLIDS.set(0);
        let (_, st) = run(&doc, fid);
        assert_eq!(PLATE_SOLIDS.get(), 2);
        // The hole's axis at each end, by the profile's x and y there: the same place on the profile,
        // so mirror images across the member's middle; not at x = −20.
        for (name, fr) in ["EP-1.1", "EP-1.2"].iter().zip(&frames) {
            let b = &st.body(name).unwrap().body;
            let n = fr.plane.normal() * f64::from(fr.hand);
            let at = |x: f64| fr.plane.origin + fr.plane.x * x + fr.plane.y * 50.0 - n * 5.0;
            let c = solidcraft_kernel::cylinder_face_at(b, at(20.0) + fr.plane.x * 9.0).unwrap();
            let off = at(20.0) - c.axis_point;
            let off = off - c.axis.vec() * off.dot(c.axis.vec());
            assert!(off.len() < 1e-6 && (c.radius - 9.0).abs() < 1e-6, "{name}: {c:?}");
            assert!(solidcraft_kernel::cylinder_face_at(b, at(-20.0) + fr.plane.x * 9.0).is_none_or(|c| (c.axis_point - at(-20.0)).len() > 1.0));
        }
        assert!(frames[0].plane.x.dist(frames[1].plane.x) < 1e-9 && frames[0].plane.y.dist(frames[1].plane.y) < 1e-9);
    }

    #[test]
    fn a_mirrored_channel_gets_a_plate_on_each_end() {
        let mut doc = Document::new("end plates");
        let channel = serde_json::json!({"kind": "channel", "height": "100", "width": "50", "web": "6", "flange": "8"});
        add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], channel, "C", serde_json::json!({"mirror": true}));
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let ends = vec![end_at(&doc, &st, "C", Vec3::X, 0.0, 1), end_at(&doc, &st, "C", Vec3::X, 600.0, 2)];
        // Wider on the profile's +x side, so a plate the wrong way round shows.
        let kind = connector(&doc, &st, ends, rect(-40.0, 60.0, -60.0, 60.0, 10.0), vec![], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (warning, st) = run(&doc, fid);
        assert_eq!(warning, None);
        let (a, b) = (bounds(&st, "EP-1.1"), bounds(&st, "EP-1.2"));
        assert!(a.min.x.abs() < 1e-6 && (b.max.x - 600.0).abs() < 1e-6, "{a:?} {b:?}");
        // Mirror images across the member's middle.
        assert!((a.min.y - b.min.y).abs() < 1e-6 && (a.max.y - b.max.y).abs() < 1e-6 && (a.max.y + a.min.y).abs() > 10.0, "{a:?} {b:?}");
    }

    /// Stores the names `fid`'s bodies have in `st` as the session pins them.
    fn pin(doc: &mut Document, st: &ModelState, fid: u64) {
        let made: Vec<String> = st.bodies.iter().filter(|b| b.feature == fid).map(|b| b.name.clone()).collect();
        doc.feature_mut(fid).unwrap().pin_body_names(&made, st.pattern_left_out(fid), st.pattern_body_layout(fid));
    }

    #[test]
    fn pinned_names_stay_with_their_ends_when_one_is_skipped() {
        let mut doc = Document::new("end plates");
        let first = add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], beam("200"), "B1", serde_json::json!({}));
        add_member(&mut doc, [[0.0, 500.0], [600.0, 500.0]], beam("200"), "B2", serde_json::json!({}));
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let ends = vec![end_at(&doc, &st, "B1", Vec3::X, 600.0, 1), end_at(&doc, &st, "B2", Vec3::X, 600.0, 2)];
        let kind = connector(&doc, &st, ends, rect(-60.0, 60.0, -110.0, 110.0, 10.0), vec![], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (_, st) = run(&doc, fid);
        pin(&mut doc, &st, fid);
        // Slot 2·i for end i's plate; no face plate, so slot 1 stays empty.
        assert_eq!(doc.feature(fid).unwrap().body_names, ["EP-1.1", "", "EP-1.2"]);
        doc.feature_mut(fid).unwrap().body_names[2] = "Right plate".into();
        let sketch = doc.features.iter().find(|f| f.id == first).and_then(|f| match &f.kind {
            FeatureKind::FrameMember { path_sketch, .. } => *path_sketch,
            _ => None,
        });
        doc.feature_mut(first).unwrap().kind = member_kind(sketch.unwrap().0, beam("220"), "B1", serde_json::json!({}));
        let (_, st) = run(&doc, fid);
        let names: Vec<&str> = st.bodies.iter().filter(|b| b.feature == fid).map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["Right plate"]);
        pin(&mut doc, &st, fid);
        // The skipped end keeps its stored name for when it comes back.
        assert_eq!(doc.feature(fid).unwrap().body_names, ["EP-1.1", "", "Right plate"]);
    }

    #[test]
    fn a_skipped_trailing_end_keeps_its_pinned_name() {
        let mut doc = Document::new("end plates");
        add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], beam("200"), "B1", serde_json::json!({}));
        let second = add_member(&mut doc, [[0.0, 500.0], [600.0, 500.0]], beam("200"), "B2", serde_json::json!({}));
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let ends = vec![end_at(&doc, &st, "B1", Vec3::X, 600.0, 1), end_at(&doc, &st, "B2", Vec3::X, 600.0, 2)];
        let kind = connector(&doc, &st, ends, rect(-60.0, 60.0, -110.0, 110.0, 10.0), vec![], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (_, st) = run(&doc, fid);
        pin(&mut doc, &st, fid);
        doc.feature_mut(fid).unwrap().body_names[2] = "Right plate".into();
        let fitting = doc.feature(second).unwrap().kind.clone();
        let FeatureKind::FrameMember { path_sketch: Some(sketch), .. } = &fitting else { panic!() };
        doc.feature_mut(second).unwrap().kind = member_kind(sketch.0, beam("220"), "B2", serde_json::json!({}));
        let (_, st) = run(&doc, fid);
        pin(&mut doc, &st, fid);
        // The last end is skipped for now: its pinned name stays for when it comes back.
        assert_eq!(doc.feature(fid).unwrap().body_names, ["EP-1.1", "", "Right plate"]);
        doc.feature_mut(second).unwrap().kind = fitting;
        let (_, st) = run(&doc, fid);
        let names: Vec<&str> = st.bodies.iter().filter(|b| b.feature == fid).map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["EP-1.1", "Right plate"]);
    }

    #[test]
    fn an_end_plate_pinned_as_its_face_plates_name_is_skipped_before_the_cut() {
        let (mut doc, st) = tube_doc();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1), end_at(&doc, &st, "T", Vec3::X, 600.0, 2)];
        let face = FacePlate { plate: rect(-50.0, 50.0, -50.0, 50.0, 12.0), slot: e("0") };
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], Some(face), crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        // End 1's plate is pinned as the name its unpinned face plate would get.
        doc.feature_mut(fid).unwrap().body_names = vec!["EP-1.1 FP".into()];
        let (warning, st) = run(&doc, fid);
        let warning = warning.unwrap_or_default();
        assert!(warning.contains("EP-1.1") && warning.contains("already named EP-1.1 FP"), "{warning}");
        let names: Vec<&str> = st.bodies.iter().filter(|b| b.feature == fid).map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["EP-1.2", "EP-1.2 FP"]);
        // The skipped end is not cut back.
        let t = bounds(&st, "T");
        assert!(t.min.x.abs() < 1e-6 && (t.max.x - 578.0).abs() < 1e-6, "{t:?}");
    }

    #[test]
    fn turning_the_face_plate_on_keeps_the_pinned_names() {
        let (mut doc, st) = tube_doc();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1), end_at(&doc, &st, "T", Vec3::X, 600.0, 2)];
        let kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], None, crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (_, st) = run(&doc, fid);
        pin(&mut doc, &st, fid);
        let FeatureKind::FrameEndPlate { face, .. } = &mut doc.feature_mut(fid).unwrap().kind else { panic!() };
        *face = Some(FacePlate { plate: rect(-50.0, 50.0, -50.0, 50.0, 12.0), slot: e("0") });
        let (warning, st) = run(&doc, fid);
        assert_eq!(warning, None);
        let names: Vec<&str> = st.bodies.iter().filter(|b| b.feature == fid).map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["EP-1.1", "EP-1.1 FP", "EP-1.2", "EP-1.2 FP"]);
        pin(&mut doc, &st, fid);
        assert_eq!(doc.feature(fid).unwrap().body_names, ["EP-1.1", "EP-1.1 FP", "EP-1.2", "EP-1.2 FP"]);
    }

    #[test]
    fn an_inward_plate_on_a_mitred_end_cuts_the_whole_section_back() {
        // An L of 40 tubes mitred at (600, 0); the plate goes on the first member's 45° end.
        let mut sk = solidcraft_sketch::Sketch::new();
        let p: Vec<usize> = [(0.0, 0.0), (600.0, 0.0), (600.0, 400.0)].iter().map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        sk.add_line_pts(p[0], p[1], None).unwrap();
        sk.add_line_pts(p[1], p[2], None).unwrap();
        let mut doc = Document::new("end plates");
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(member_kind(sketch, tube(), "T", serde_json::json!({"corner": "mitre"})), None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let name = st.bodies.iter().find(|b| b.body.exact_bounds().unwrap().min.x < 1.0).unwrap().name.clone();
        let dir = Vec3::new(1.0, 1.0, 0.0).normalized().unwrap();
        let end = end_at(&doc, &st, &name, dir, 600.0 * dir.x, 1);
        let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
        assert!((fr.variant.tilt - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
        let face = FacePlate { plate: rect(-50.0, 50.0, -50.0, 50.0, 12.0), slot: e("0") };
        let kind = connector(&doc, &st, vec![end], rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], Some(face), crate::end_cap::Direction::Inward);
        let fid = doc.add_feature(kind, None).unwrap();
        let (_, st) = run(&doc, fid);
        // In the end's frame (z out of the member from the face), nothing of it is left past z = −22.
        let h = f64::from(fr.hand);
        let (x, y, n) = (fr.plane.x * h, fr.plane.y, fr.plane.normal() * h);
        let o = fr.plane.origin;
        let to_end = [[x.x, y.x, n.x, 0.0], [x.y, y.y, n.y, 0.0], [x.z, y.z, n.z, 0.0], [-o.dot(x), -o.dot(y), -o.dot(n), 1.0]];
        let member = &st.body(&name).unwrap().body;
        let z = solidcraft_kernel::transform_matrix(member, to_end).unwrap().exact_bounds().unwrap().max.z;
        assert!((z + 22.0).abs() < 1e-6, "{z}");
        let overlap = solidcraft_kernel::boolean(member, &st.body("EP-1.1").unwrap().body, solidcraft_kernel::BoolOp::Intersect).unwrap();
        assert!(overlap.is_none_or(|b| volume(&b) < 1e-6));
    }

    #[test]
    fn an_inward_plate_s_section_is_where_the_cut_back_member_meets_its_back_face() {
        // The L of 40 tubes mitred at (600, 0), each member's 45° end in turn (one of each hand).
        // Behind an inward plate 10 thick and a face plate 12 the member is cut back 22, and meets
        // the end plate's back face with its section moved 22 along the tilt (#30889); at depth 0
        // (an outward plate, on the end face itself) the section is the end face's own.
        let mut sk = solidcraft_sketch::Sketch::new();
        let p: Vec<usize> = [(0.0, 0.0), (600.0, 0.0), (600.0, 400.0)].iter().map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        sk.add_line_pts(p[0], p[1], None).unwrap();
        sk.add_line_pts(p[1], p[2], None).unwrap();
        let mut doc = Document::new("end plates");
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(member_kind(sketch, tube(), "T", serde_json::json!({"corner": "mitre"})), None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let dir = Vec3::new(1.0, 1.0, 0.0).normalized().unwrap();
        let mut hands = Vec::new();
        for along_y in [false, true] {
            let name = st.bodies.iter().find(|b| (b.body.exact_bounds().unwrap().min.x > 1.0) == along_y).unwrap().name.clone();
            let end = end_at(&doc, &st, &name, dir, 600.0 * dir.x, 1);
            let fr = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap();
            hands.push(fr.hand);
            assert_eq!(fr.section_at(0.0), fr.section, "{name}");
            let mut doc = doc.clone();
            let face = FacePlate { plate: rect(-50.0, 50.0, -50.0, 50.0, 12.0), slot: e("0") };
            let kind = connector(&doc, &st, vec![end], rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], Some(face), crate::end_cap::Direction::Inward);
            let fid = doc.add_feature(kind, None).unwrap();
            let (_, cut) = run(&doc, fid);
            // The cut-back member's corners on the back face, in plate mm.
            let n = fr.plane.normal() * f64::from(fr.hand);
            let back = fr.plane.origin - n * 22.0;
            let member = &cut.body(&name).unwrap().body;
            let met: solidcraft_geom::Aabb2 = (0..member.vertex_count())
                .filter_map(|i| member.vertex_point(i))
                .filter(|v| (*v - back).dot(n).abs() < 1e-6)
                .map(|v| Vec2::new((v - back).dot(fr.plane.x), (v - back).dot(fr.plane.y)))
                .collect();
            let box_of = |s: &[Vec<[f64; 2]>]| -> solidcraft_geom::Aabb2 { s.first().into_iter().flatten().map(|q| Vec2::new(q[0], q[1])).collect() };
            let (drawn, face_own) = (box_of(&fr.section_at(22.0)), box_of(&fr.section));
            for (got, want) in [(drawn.min, met.min), (drawn.max, met.max)] {
                assert!((got - want).len() < 1e-6, "{name}: the section at 22 {drawn:?}, the member meets the back face over {met:?}");
            }
            assert!((drawn.min - face_own.min).len() > 20.0, "{name}: moved 22 along the tilt: {drawn:?} from {face_own:?}");
        }
        hands.sort_unstable();
        assert_eq!(hands, [-1, 1], "one end of each hand");
    }

    #[test]
    fn an_inward_stack_reaching_past_a_short_mitred_members_other_end_is_refused() {
        // An L of 40 tubes mitred at (100, 0): the first member's mitred end is 100 from its
        // square one at the centre but only 100 - 20 on the corner side (56.6 across the face).
        let mut sk = solidcraft_sketch::Sketch::new();
        let p: Vec<usize> = [(0.0, 0.0), (100.0, 0.0), (100.0, 400.0)].iter().map(|&(x, y)| sk.add_point(Vec2::new(x, y), None).unwrap()).collect();
        sk.add_line_pts(p[0], p[1], None).unwrap();
        sk.add_line_pts(p[1], p[2], None).unwrap();
        let mut doc = Document::new("end plates");
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.add_feature(member_kind(sketch, tube(), "T", serde_json::json!({"corner": "mitre"})), None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let name = st.bodies.iter().find(|b| b.body.exact_bounds().unwrap().min.x < 1.0).unwrap().name.clone();
        let dir = Vec3::new(1.0, 1.0, 0.0).normalized().unwrap();
        let end = end_at(&doc, &st, &name, dir, 100.0 * dir.x, 1);
        let with = |t: f64| {
            let mut doc = doc.clone();
            let kind = connector(&doc, &st, vec![end.clone()], rect(-40.0, 40.0, -40.0, 40.0, t), vec![], None, crate::end_cap::Direction::Inward);
            let fid = doc.add_feature(kind, None).unwrap();
            (doc, fid)
        };
        // 60 normal to the face is 84.9 along the member: past the corner side's 80.
        let (doc60, fid) = with(60.0);
        let mut model = crate::Model::new();
        model.evaluate(&doc60);
        let err = model.results.iter().find(|r| r.id == fid).unwrap().error.clone().unwrap_or_default();
        assert!(err.contains("needs a longer member"), "{err}");
        // 50 leaves the square end whole.
        let (doc50, fid) = with(50.0);
        let (warning, st) = run(&doc50, fid);
        assert_eq!(warning, None);
        let b = bounds(&st, &name);
        assert!(b.min.x.abs() < 1e-6, "{b:?}");
    }

    #[test]
    fn a_fitted_round_tube_end_is_refused() {
        let mut doc = Document::new("end plates");
        let round = |d: &str| serde_json::json!({"kind": "round_tube", "diameter": d, "wall": "3"});
        add_member(&mut doc, [[0.0, 0.0], [600.0, 0.0]], round("60"), "A", serde_json::json!({}));
        let b = add_member(&mut doc, [[300.0, 0.0], [300.0, 300.0]], round("40"), "B", serde_json::json!({"corner": "auto"}));
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let st = model.state();
        // Picked square, then fitted to A upstream: the end is saddle-shaped.
        let end = end_at(&doc, &st, "B", Vec3::Y, 0.0, 1);
        let FeatureKind::FrameMember { fit_ends, .. } = &mut doc.feature_mut(b).unwrap().kind else { panic!() };
        *fit_ends = true;
        model.evaluate(&doc);
        let st = model.state();
        let err = end_frame(&doc, &doc.evaluation_values(), 0, &st, &end).unwrap_err().to_string();
        assert!(err.contains("isn't flat"), "{err}");
    }

    pub(crate) fn mating() -> Mating {
        Mating { hole: Some(e("18")), slot: e("6"), hole_top: e("1"), hole_bottom: e("0.5") }
    }

    #[test]
    fn a_connector_with_mating_round_trips_through_the_format() {
        let (mut doc, st) = tube_doc();
        let ends = vec![end_at(&doc, &st, "T", Vec3::X, 0.0, 1)];
        let mut kind = connector(&doc, &st, ends, rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], None, crate::end_cap::Direction::Outward);
        let FeatureKind::FrameEndPlate { mating: m, .. } = &mut kind else { panic!() };
        *m = Some(mating());
        let fid = doc.add_feature(kind.clone(), None).unwrap();
        let back = Document::from_json(&doc.to_json_checked().unwrap()).unwrap();
        assert_eq!(back.feature(fid).unwrap().kind, kind);
    }

    #[test]
    fn a_connector_with_both_face_and_mating_is_an_error_on_the_feature() {
        let (mut doc, st) = tube_doc();
        let end = |n| end_at(&doc, &st, "T", Vec3::X, if n == 1 { 0.0 } else { 600.0 }, n);
        let face = FacePlate { plate: rect(-50.0, 50.0, -50.0, 50.0, 12.0), slot: e("0") };
        let mut both =
            connector(&doc, &st, vec![end(1)], rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], Some(face), crate::end_cap::Direction::Outward);
        let FeatureKind::FrameEndPlate { mating: m, .. } = &mut both else { panic!() };
        *m = Some(mating());
        let mut good = connector(&doc, &st, vec![end(2)], rect(-40.0, 40.0, -40.0, 40.0, 10.0), vec![], None, crate::end_cap::Direction::Outward);
        let FeatureKind::FrameEndPlate { mark, .. } = &mut good else { panic!() };
        *mark = "EP-2".into();
        let bad = doc.add_feature(both, None).unwrap();
        let good = doc.add_feature(good, None).unwrap();
        let mut model = crate::Model::new();
        model.evaluate(&doc);
        let err = model.results.iter().find(|r| r.id == bad).unwrap().error.clone().unwrap_or_default();
        assert!(err.contains("a face plate or a mating surface, not both"), "{err}");
        // The rest of the design still evaluates.
        assert!(model.results.iter().find(|r| r.id == good).unwrap().error.is_none());
        let st = model.state();
        assert!(st.body("EP-2.2").is_some() && st.body("T").is_some() && st.body("EP-1.1").is_none());
    }

    #[test]
    fn end_plate_feature_round_trips() {
        let top = Plane::new(Vec3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y).unwrap();
        let end = End {
            plane: PlaneRef::Face { plane: top, at: Vec3::new(5.0, 5.0, 10.0), name: None, anchor: None, centred: false },
            member: crate::end_cap::Member { feature: crate::FeatureId(3), line: "l1".into() },
            number: 1,
            turn: 0.0,
        };
        let kind = FeatureKind::FrameEndPlate {
            mark: "EP-1".into(),
            variant: Variant {
                profile: crate::frame::MemberProfile::Sketch { sketch: crate::SketchId(1), profiles: crate::document::all_profiles() },
                tilt: 0.0,
                axis: TiltAxis::Y,
                sign: Some(-1),
            },
            ends: vec![end],
            plate: plate(),
            holes: vec![Hole { x: e("-40"), y: e("60"), vertical: false }, Hole { x: e("40"), y: e("60"), vertical: true }],
            bolt: e("16"),
            slot: e("0"),
            face: Some(FacePlate { plate: Plate { hole: Some(e("20")), edge_limit: Some(e("6")), ..plate() }, slot: e("10") }),
            mating: None,
            trim_unsupported: false,
            direction: crate::end_cap::Direction::Inward,
        };
        let json = serde_json::to_value(&kind).unwrap();
        // Saved only where it is set.
        assert!(json.pointer("/plate/edge_limit").is_none(), "{json}");
        assert!(json.pointer("/face/plate/edge_limit").is_some(), "{json}");
        let back: FeatureKind = serde_json::from_value(json).unwrap();
        assert_eq!(back, kind);
        let labels: Vec<_> = kind.inputs().into_iter().map(|(label, ..)| label).collect();
        for want in ["Thickness", "Hole X", "Slot", "Hole Edge Limit"] {
            assert!(labels.contains(&want), "{want} missing from {labels:?}");
        }
    }
}
