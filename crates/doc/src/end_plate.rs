//! Endplate Connectors: a reusable end plate type applied to many frame member ends, each end
//! getting an end plate (and a face plate when the type has one) drilled with the type's holes.
use crate::{DocError, Document, Expr, Feature, ModelState, PlaneRef, Result, frame};
use serde::{Deserialize, Serialize};
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, PI};

/// Most ends one Endplate Connector fits.
pub const MAX_ENDS: usize = 256;
/// Most holes one Endplate Connector has.
pub const MAX_HOLES: usize = 64;
/// Plate sizes closer than this (mm) are the same: points merge, and a corner chamfer or slot
/// this near a limit snaps to it, so the kernel never gets a sub-micron edge.
const TOL: f64 = 1e-6;

/// One fitted end: the member's planar end face, the member, and its number in the plate names
/// (`EP-1.3`), kept when other ends are removed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct End {
    pub plane: PlaneRef,
    pub member: crate::end_cap::Member,
    pub number: u32,
}

/// A plate's chamfers, mm; 0 = none. `top` and `bottom` are the edges on the outer face and on
/// the face against the member, `hole_top` and `hole_bottom` the same for the holes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Chamfers {
    #[walk(length = "Corner Chamfer")]
    pub corner: Expr,
    #[walk(length = "Top Chamfer")]
    pub top: Expr,
    #[walk(length = "Bottom Chamfer")]
    pub bottom: Expr,
    #[walk(length = "Hole Top Chamfer")]
    pub hole_top: Expr,
    #[walk(length = "Hole Bottom Chamfer")]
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
    /// The hole diameter. None: on the end plate, the bolt's diameter + 2 mm; on the face plate,
    /// the end plate's hole diameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Hole Diameter")]
    pub hole: Option<Expr>,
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

/// A plate's numbers, evaluated (mm). `ch` = [corner, top, bottom, hole_top, hole_bottom].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateNums {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
    pub t: f64,
    pub hole: f64,
    pub slot: f64,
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
fn slot_ends(h: &HoleAt, slot: f64) -> (Vec2, Vec2) {
    let half = if h.vertical { Vec2::new(0.0, slot / 2.0) } else { Vec2::new(slot / 2.0, 0.0) };
    let c = Vec2::new(h.x, h.y);
    (c - half, c + half)
}

/// A hole's clockwise loop: a circle of radius `r` round `a` when `a == b`, else the stadium
/// round the centreline `a`–`b` (two lines and two half circles).
fn hole_loop(a: Vec2, b: Vec2, r: f64) -> Loop2 {
    if a.dist(b) < TOL {
        return Loop2::circle(a, r).reversed();
    }
    let along = (b - a).angle();
    let side = |c: Vec2, angle: f64| c + Vec2::new(angle.cos(), angle.sin()) * r;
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
/// chamfer over half its shorter side, more than [`MAX_HOLES`] holes, and holes that cross the
/// plate's edge or each other, naming them by number from 1.
pub fn plate_region(p: &PlateNums, holes: &[HoleAt]) -> Result<Region2> {
    let invalid = DocError::Invalid;
    if [p.x0, p.x1, p.y0, p.y1, p.hole, p.slot, p.ch[0]].iter().any(|v| !v.is_finite()) || holes.iter().any(|h| !(h.x.is_finite() && h.y.is_finite()))
    {
        return Err(invalid("the plate's sizes and hole positions must be finite numbers".into()));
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
            Seg2::Line { a: s0, b: s1 } => [a, b].iter().all(|q| (s1 - s0).cross(**q - s0) > (r + TOL) * s0.dist(s1)),
            _ => true,
        });
        if !inside {
            return Err(invalid(format!("Hole {} crosses the plate's edge", i + 1)));
        }
    }
    let to3 = |v: Vec2| Vec3::new(v.x, v.y, 0.0);
    for (i, (a, b)) in ends.iter().enumerate() {
        for (j, (c, d)) in ends.iter().enumerate().skip(i + 1) {
            let (m, n) = solidcraft_geom::mesh_distance::closest_on_segments(to3(*a), to3(*b), to3(*c), to3(*d));
            if m.dist(n) <= 2.0 * r + TOL {
                return Err(invalid(format!("Holes {} and {} overlap", i + 1, j + 1)));
            }
        }
    }
    Ok(Region2 { outer, holes: ends.iter().map(|(a, b)| hole_loop(*a, *b, r)).collect() })
}

/// The plate as a solid in plate coordinates: [`plate_region`] extruded from the face against
/// the member (z = 0) to the outer face (z = `t`), with its edge chamfers (`ch[1]` on the
/// outline at z = t, `ch[2]` at z = 0) and hole chamfers (`ch[3]`, `ch[4]` the same way). Refuses
/// chamfers that are negative or add up to more than the plate's thickness.
pub fn plate_solid(p: &PlateNums, holes: &[HoleAt]) -> Result<solidcraft_kernel::Body> {
    let invalid = DocError::Invalid;
    if !(p.t.is_finite() && p.t > 0.0 && p.t <= 1e6) {
        return Err(invalid("the plate's thickness must be more than 0 and at most 1000000 mm".into()));
    }
    let [_, top, bottom, hole_top, hole_bottom] = p.ch;
    if [top, bottom, hole_top, hole_bottom].iter().any(|v| !(v.is_finite() && *v >= 0.0)) {
        return Err(invalid("Chamfers can't be negative".into()));
    }
    if top + bottom > p.t {
        return Err(invalid("The top and bottom edge chamfers add up to more than the plate thickness".into()));
    }
    if hole_top + hole_bottom > p.t {
        return Err(invalid("The top and bottom hole chamfers add up to more than the plate thickness".into()));
    }
    let region = plate_region(p, holes)?;
    let mut bodies = solidcraft_kernel::extrude(&Plane::XY, std::slice::from_ref(&region), 0.0, p.t)?;
    let mut body = bodies.pop().ok_or_else(|| invalid("the plate is not one solid".into()))?;
    if !bodies.is_empty() {
        return Err(invalid("the plate is not one solid".into()));
    }
    // An edge is picked by the middle of the segment it was swept from, at its face's height.
    let picks =
        |loops: &[Loop2], z: f64| -> Vec<Vec3> { loops.iter().flat_map(|l| &l.segs).map(|s| s.mid()).map(|m| Vec3::new(m.x, m.y, z)).collect() };
    let outline = std::slice::from_ref(&region.outer);
    for (loops, d, z) in [(outline, top, p.t), (outline, bottom, 0.0), (&region.holes[..], hole_top, p.t), (&region.holes[..], hole_bottom, 0.0)] {
        if d > TOL && !loops.is_empty() {
            body = solidcraft_kernel::chamfer(&body, &picks(loops, z), d)?;
        }
    }
    Ok(body)
}

/// Builds the plates of a `FrameEndPlate` feature.
pub(crate) fn evaluate(
    _doc: &Document,
    _vals: &std::collections::BTreeMap<String, crate::expr::Value>,
    _f: &Feature,
    _st: &mut ModelState,
) -> Result<()> {
    // Task 5 builds the plates.
    Err(DocError::Invalid("not built yet".into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Expr, FeatureKind, PlaneRef};
    use solidcore_record::{Plane, Vec3};

    fn e(s: &str) -> Expr {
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
            chamfer: Chamfers { corner: e("5"), top: e("1"), bottom: e("0"), hole_top: e("0.5"), hole_bottom: e("0") },
        }
    }

    fn nums(slot: f64) -> PlateNums {
        PlateNums { x0: -60.0, x1: 60.0, y0: -100.0, y1: 100.0, t: 12.0, hole: 18.0, slot, ch: [10.0, 0.0, 0.0, 0.0, 0.0] }
    }

    fn at(x: f64, y: f64, vertical: bool) -> HoleAt {
        HoleAt { x, y, vertical }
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
        PlateNums { x0: -50.0, x1: 50.0, y0: -50.0, y1: 50.0, t: 10.0, hole: 18.0, slot: 0.0, ch: [0.0, top, bottom, 0.0, 0.0] }
    }

    fn volume(b: &solidcraft_kernel::Body) -> f64 {
        b.volume_at(1e-6).unwrap()
    }

    #[test]
    fn plate_solid_volume_is_region_area_times_thickness() {
        let p = PlateNums { t: 10.0, ..nums(0.0) };
        let holes = [at(-30.0, 50.0, false), at(30.0, -50.0, false)];
        let want = plate_region(&p, &holes).unwrap().area() * 10.0;
        let v = volume(&plate_solid(&p, &holes).unwrap());
        assert!((v - want).abs() < 1e-6 * want, "volume {v} want {want}");
    }

    #[test]
    fn edge_chamfers_take_their_triangles_off() {
        let v = volume(&plate_solid(&square(2.0, 0.0), &[]).unwrap());
        let want = 100.0 * 100.0 * 10.0 - 4.0 * 100.0 * 2.0 * 2.0 / 2.0;
        assert!((v - want).abs() < 1e-3 * want, "volume {v} want {want}");
        // 1 mm hole chamfers take a ring off each end of the Ø18 hole: a 1 × 1 / 2 triangle
        // turned round the axis at its centroid's radius, 9 + 1/3 (Pappus).
        let plain = volume(&plate_solid(&square(0.0, 0.0), &[at(0.0, 0.0, false)]).unwrap());
        let p = PlateNums { ch: [0.0, 0.0, 0.0, 1.0, 1.0], ..square(0.0, 0.0) };
        let v = volume(&plate_solid(&p, &[at(0.0, 0.0, false)]).unwrap());
        let ring = 2.0 * (0.5 * 2.0 * std::f64::consts::PI * (9.0 + 1.0 / 3.0));
        assert!((plain - v - ring).abs() < 1e-3 * ring, "removed {} want {ring}", plain - v);
        // Every chamfer at once on a chamfered outline with slots both ways.
        let p = PlateNums { ch: [10.0, 1.0, 1.0, 1.0, 1.0], ..nums(30.0) };
        let holes = [at(-30.0, 50.0, true), at(30.0, -50.0, false)];
        let full = plate_region(&p, &holes).unwrap().area() * 12.0;
        let v = volume(&plate_solid(&p, &holes).unwrap());
        assert!(v < full - 1.0, "volume {v} not less than {full}");
    }

    #[test]
    fn chamfers_adding_past_the_thickness_are_refused() {
        let err = plate_solid(&square(6.0, 6.0), &[]).unwrap_err().to_string();
        assert!(err.contains("add up to more than the plate thickness"), "{err}");
        let p = PlateNums { ch: [0.0, 0.0, 0.0, 6.0, 6.0], ..square(0.0, 0.0) };
        let err = plate_solid(&p, &[at(0.0, 0.0, false)]).unwrap_err().to_string();
        assert!(err.contains("hole chamfers add up to more than the plate thickness"), "{err}");
        assert!(plate_solid(&PlateNums { t: f64::NAN, ..square(0.0, 0.0) }, &[]).is_err());
        assert!(plate_solid(&square(-1.0, 0.0), &[]).is_err());
    }

    #[test]
    fn end_plate_feature_round_trips() {
        let top = Plane::new(Vec3::new(0.0, 0.0, 10.0), Vec3::X, Vec3::Y).unwrap();
        let end = End {
            plane: PlaneRef::Face { plane: top, at: Vec3::new(5.0, 5.0, 10.0), name: None, anchor: None },
            member: crate::end_cap::Member { feature: crate::FeatureId(3), line: "l1".into() },
            number: 1,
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
            face: Some(FacePlate { plate: Plate { hole: Some(e("20")), ..plate() }, slot: e("10") }),
            direction: crate::end_cap::Direction::Inward,
        };
        let json = serde_json::to_value(&kind).unwrap();
        let back: FeatureKind = serde_json::from_value(json).unwrap();
        assert_eq!(back, kind);
        let labels: Vec<_> = kind.inputs().into_iter().map(|(label, ..)| label).collect();
        for want in ["Thickness", "Hole X", "Slot"] {
            assert!(labels.contains(&want), "{want} missing from {labels:?}");
        }
    }
}
