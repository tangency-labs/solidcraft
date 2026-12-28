//! Flare grooves (T350, T50): the bead in the channel a round leaves beside another wall, filled
//! flush with the line touching both (Q216 a), on the kernel's bridge ([`bridge_walls`]) and
//! channel fill ([`fill_channel`]), swept along the joint ([`extrude_planar_regions`]). The parts
//! are only read. A butt weld whose groove is `flare_bevel` or `flare_v` comes here
//! (`weld_build`, Q277).
//!
//! - [`flare_bead`] builds one channel from its two walls in a section square to the joint and the
//!   side it opens to. Any reader that has the walls calls it: the two below, and a tube's rounded
//!   corner beside a flat face is the same call with its own walls.
//! - [`rod_on_plate`] (flare-bevel) reads a round bar lying on a plate along a line (its side and
//!   the plate's face share no edge, so a fillet finds no corner). Of the two channels either side
//!   of the line of contact it fills the one on the side of the point picked on the bar (Q275),
//!   flush with the bar's side: its face square to the plate where the bar is widest, its toe on
//!   the plate under that point, its root the line of contact. A bar standing off the plate
//!   evenly is filled down to the plate and closed flat across the gap; the gap is given back for
//!   the weld tool's limit (pg2, 14 Dec).
//! - [`rounds_side_by_side`] (flare-V) reads two round bars side by side, their axes parallel. Of
//!   the two channels either side of the line between their axes it fills the one on the side of
//!   the points picked (Q275), flush with the line touching both. Bars apart are filled down to
//!   where they come nearest and closed flat across the gap (Q276); the gap is given back for the
//!   butt weld's gap notice.
//!
//! | Rust                     | What it is                                              |
//! |--------------------------|---------------------------------------------------------|
//! | [`flare_bead`]           | One flare channel's bead, from its walls in a section    |
//! | [`rod_on_plate`]         | The flare-bevel beside a rod lying on a plate            |
//! | [`rounds_side_by_side`]  | The flare-V between two rods side by side                |
//! | [`FlareBead`]            | A bead's body and its toes in the section                |
//! | [`FlareV`]               | A flare-V's bead, the gap between the rods, their radii  |
//! | [`FlareRefusal`]         | Why a flare is refused                                   |
//!
//! # Not covered
//!
//! One channel per weld: the other side is a second weld. A rod running past its plate's end or
//! edge, or a plate with a hole anywhere under the bead, is refused. A rod tilted to the plate,
//! rods not parallel, or a rod lying on a face that is not flat, is refused. Rounds that are not
//! whole bars (half a bar, a tube's rounded corner, a bar's side split into several faces) are
//! refused here and need their own reader.

use std::f64::consts::TAU;

use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    Body, BoolOp, CylinderFace, EdgeCurveKind, FaceSurface, FillFailure, FillOptions, KernelError, affine, boolean, bridge_walls,
    cylinder_between_rims, edge_circle, extrude_planar_regions, face_edge_indices, face_surface, fill_channel, levels_along_direction, points,
    profiles,
};

use crate::weld_groove::ALLOWANCE;

/// Why a flare is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FlareRefusal {
    /// Input the flare cannot take.
    #[error("{0}")]
    Invalid(&'static str),
    /// A point picked on a part (named) lies on no face of it.
    #[error("the point picked on the {0} lies on no face of it")]
    NoFace(&'static str),
    /// A face picked as a round is not a round bar's side: not a cylinder between two rims, or a
    /// hole's wall.
    #[error("the face picked as a round is not the side of a round bar")]
    NotRound,
    /// The plate's face picked is not flat.
    #[error("the plate's face is not flat")]
    NotFlat,
    /// The rod does not lie along the plate's face: it is tilted to it (its two ends stand off
    /// the face by amounts `off` mm apart) or sinks `off` mm into it, past the zone tolerance
    /// allowance. A rod standing off the face evenly is built across the gap.
    #[error("the rod does not lie along the plate: it is {off:.4} mm off")]
    NotLyingOn { off: f64 },
    /// The two rods are not side by side: their axes are not parallel (`off`, mm, how far the
    /// second one's leans over the first one's length), or they share no length along it.
    #[error("the two rods are not side by side: their axes are {off:.4} mm off parallel or share no length")]
    NotSideBySide { off: f64 },
    /// The two rods overlap by `by` (mm): no channel between them.
    #[error("the two rods overlap by {by:.4} mm")]
    Overlap { by: f64 },
    /// The points picked do not say which of the two channels to fill: they lie on the line
    /// between the channels (a rod's top, or across from each other).
    #[error("the points picked do not say which side to weld: pick the rounds on the side of the groove")]
    SideUnclear,
    /// The plate is not under the bead all along the rod: the rod runs past the plate's end or
    /// edge, or the plate has a hole under the bead.
    #[error("the plate is not under the bead all along the rod")]
    PlateShort,
    /// The channel cannot be filled as asked ([`FillFailure`]); `fit` is the nearest size that
    /// builds, where there is one.
    #[error("{}", fill_text(why, *fit))]
    Fill { why: FillFailure, fit: Option<f64> },
    /// A kernel call failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

type Result<T> = std::result::Result<T, FlareRefusal>;

/// The depth of the skin the plate under a flare-bevel's strip is read with, as a part of the
/// rod's radius: thinner than any plate a rod lies on.
const SKIN: f64 = 0.01;

/// One flare channel's bead.
#[derive(Debug)]
pub struct FlareBead {
    /// The bead, swept along the joint.
    pub body: Body,
    /// Where the bead's face meets each wall (its toes), left then right, in the section.
    pub toes: [Vec2; 2],
    /// How far apart the two parts are where they come nearest (mm, 0 touching), closed flat
    /// across by the bead; 0 where the reader does not measure it.
    pub gap: f64,
}

/// A flare-V's bead and what its notice reads.
#[derive(Debug)]
pub struct FlareV {
    pub bead: FlareBead,
    /// How far apart the rods are where they come nearest (mm, 0 touching).
    pub gap: f64,
    /// The two rods' radii, in the order picked.
    pub radii: [f64; 2],
}

/// The bead filling the channel between `walls` (left, then right, looking out along `up`: each
/// one line or one arc in `frame`'s coordinates) from the side `up`, flush with the line touching
/// both walls from that side ([`bridge_walls`]), its face as `options` asks ([`fill_channel`]),
/// swept from `frame` along its normal for `length`.
///
/// # Errors
/// [`FlareRefusal::Invalid`] for a length that is not finite and positive;
/// [`FlareRefusal::Fill`] for walls no line touches from that side, or a fill the channel cannot
/// take, with the size that builds where there is one; the kernel's errors otherwise.
pub fn flare_bead(frame: &Plane, length: f64, walls: [&Seg2; 2], up: Vec2, options: &FillOptions) -> Result<FlareBead> {
    if !(length.is_finite() && length > 0.0) {
        return Err(FlareRefusal::Invalid("a flare bead needs a length that is finite and positive"));
    }
    let bridged = match bridge_walls(walls[0], walls[1], up, 0.0)? {
        Ok(b) => b,
        Err(refusal) => return Err(FlareRefusal::Fill { why: refusal.why, fit: refusal.fit }),
    };
    let fill = match fill_channel(&bridged.left, &bridged.right, None, options)? {
        Ok(f) => f,
        Err(refusal) => return Err(FlareRefusal::Fill { why: refusal.why, fit: refusal.fit }),
    };
    let body = extrude_planar_regions(frame, std::slice::from_ref(&fill.region), 0.0, length)?;
    Ok(FlareBead { body, toes: bridged.toes, gap: 0.0 })
}

/// The flare-bevel beside a round bar lying on a plate: `rod_at` a point on the rod's side,
/// `plate_at` one on the plate's face it lies on. Of the channels either side of the line of
/// contact, the one on `rod_at`'s side (Q275), filled up to the line square to the plate where
/// the rod is widest, flush with the rod's side (Q216 a), its face as `options` asks, along the
/// rod's whole length. A rod standing off the plate evenly is filled down to the plate and closed
/// flat across the gap under it, the gap given back ([`FlareBead::gap`]) for the weld tool's limit.
///
/// # Errors
/// [`FlareRefusal::NoFace`] for a point on no face; [`FlareRefusal::NotRound`],
/// [`FlareRefusal::NotFlat`] for faces of another shape; [`FlareRefusal::NotLyingOn`] for a rod
/// sunk into the plate or tilted to it; [`FlareRefusal::SideUnclear`] for a rod point on its top or
/// bottom; [`FlareRefusal::PlateShort`] for a plate missing under the bead anywhere along it;
/// [`flare_bead`]'s refusals; the kernel's errors otherwise.
/// `other`: the channel on the far side of the rod from `rod_at` (a weld on both sides).
pub fn rod_on_plate(rod: &Body, rod_at: [f64; 3], plate: &Body, plate_at: [f64; 3], options: &FillOptions, other: bool) -> Result<FlareBead> {
    let zone = zone()?;
    let cylinder = round_at(rod, rod_at, zone, "rod")?;
    let plate_face = plate.face_within(Vec3::from(plate_at), zone)?.ok_or(FlareRefusal::NoFace("plate"))?;
    let Some(FaceSurface::Plane { normal, point }) = face_surface(plate, plate_face) else {
        return Err(FlareRefusal::NotFlat);
    };
    let (n, q) = (xyz(normal.vec()), xyz(point));
    let (o, a, r) = (xyz(cylinder.axis_point), xyz(cylinder.axis.vec()), cylinder.radius);
    // the axis at the rod's two ends, each its radius above the plate's face, plus the gap where
    // the rod stands off it (pg2, 14 Dec: the weld tool refuses past the standard's gap): the
    // same at both ends, and never into the plate
    let ends = [cylinder.start, cylinder.end].map(|t| affine::parallelogram_point(o, a, o, t, 0.0));
    let [h0, h1] = ends.map(|p| affine::distance_along(q, n, p) - r);
    let allowance = zone * ALLOWANCE;
    let off = (h0 - h1).abs().max(-h0.min(h1));
    if off > allowance {
        return Err(FlareRefusal::NotLyingOn { off });
    }
    let gap = if h0.max(h1) > allowance { h0.max(h1) } else { 0.0 };
    let length = cylinder.end - cylinder.start;
    // the section at the rod's start: its origin on the plate's face under the rod's lowest
    // line, y the plate's normal, x = y × a across the plate, its normal along the rod
    let origin = affine::parallelogram_point(ends[0], n, o, -(r + gap), 0.0);
    let [x, y] = affine::frame_axes(a, n)?;
    let frame = Plane { origin: Vec3::from(origin), x: Vec3::from(x), y: Vec3::from(y) };
    // the side picked: where the rod's point lies across the line of contact
    let s = side_of(affine::distance_along(origin, x, rod_at), zone)? * if other { -1.0 } else { 1.0 };
    // the plate under the whole strip from the line of contact to the toe, all along the rod: a
    // skin under that strip, `SKIN` of the rod's radius deep below the plate's face, less the
    // plate (the kernel's exact boolean) leaves nothing up at the plate's face only where nothing
    // is missing; any end, edge or hole under the strip leaves skin reaching up to the face. A
    // plate thinner than the skin leaves only skin below its far side, which is not missing. The
    // skin is laid on the picked plate face itself, not at the rod (which may stand off it or
    // lean to it within the allowance): its section square to the rod's run along the face, its
    // top in the face, and its reach read from the face
    let d = r * SKIN;
    let [lo, hi] = if s > 0.0 { [0.0, r] } else { [-r, 0.0] };
    let corners = [Vec2::new(lo, -d), Vec2::new(hi, -d), Vec2::new(hi, 0.0), Vec2::new(lo, 0.0)];
    let segs = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    let on_face = affine::parallelogram_point(origin, n, o, -affine::distance_along(q, n, origin), 0.0);
    let run = affine::parallelogram_point(a, n, o, -affine::distance_along([0.0; 3], n, a), 0.0);
    let [sx, sy] = affine::frame_axes(run, n)?;
    let skin_frame = Plane { origin: Vec3::from(on_face), x: Vec3::from(sx), y: Vec3::from(sy) };
    let skin = extrude_planar_regions(&skin_frame, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.0, length)?;
    if let Some(left) = boolean(&skin, plate, BoolOp::Cut)? {
        let [_, top] = levels_along_direction(&left, Vec3::from(on_face), Vec3::from(n))?;
        if top > -zone {
            return Err(FlareRefusal::PlateShort);
        }
    }
    // in the section the plate's face is y = 0 and the rod the circle about (0, r + gap); the
    // plate's wall from the toe through the line under the rod; looking out along `up` the rod is
    // on the left on the side x > 0, the plate on the other. A gap is filled down to the plate and
    // closed flat across under the rod, as a flare-V's
    let round = Seg2::Arc { center: Vec2::new(0.0, r + gap), radius: r, start: 0.0, sweep: TAU };
    let plate_wall = Seg2::Line { a: Vec2::new(s * r, 0.0), b: Vec2::new(-s * r, 0.0) };
    let walls = if s > 0.0 { [&round, &plate_wall] } else { [&plate_wall, &round] };
    Ok(FlareBead { gap, ..flare_bead(&frame, length, walls, Vec2::new(s, 0.0), options)? })
}

/// The flare-V between two round bars side by side: `at` a point on each one's side, in the
/// order picked. Of the channels either side of the line between their axes, the one on the
/// side of the points (Q275), flush with the line touching both (Q216 a); bars apart filled down
/// to where they come nearest and closed flat across the gap (Q276). Along the length they share.
///
/// # Errors
/// [`FlareRefusal::NoFace`], [`FlareRefusal::NotRound`] for points on no face or not on a bar's
/// side; [`FlareRefusal::NotSideBySide`] for axes not parallel or bars sharing no length;
/// [`FlareRefusal::Overlap`] for bars that overlap; [`FlareRefusal::SideUnclear`] for points on
/// the line between the channels; [`flare_bead`]'s refusals; the kernel's errors otherwise.
/// `other`: the channel on the far side of the line between the axes from `at` (both sides).
pub fn rounds_side_by_side(rods: [&Body; 2], at: [[f64; 3]; 2], options: &FillOptions, other: bool) -> Result<FlareV> {
    let zone = zone()?;
    let (first, second) = (round_at(rods[0], at[0], zone, "first rod")?, round_at(rods[1], at[1], zone, "second rod")?);
    let (o, a, r) = (xyz(first.axis_point), xyz(first.axis.vec()), first.radius);
    let (p, b, rb) = (xyz(second.axis_point), xyz(second.axis.vec()), second.radius);
    // the second axis at its ends: how far along the first one, and its offset square to it
    let reads = [second.start, second.end].map(|t| {
        let end = affine::parallelogram_point(p, b, o, t, 0.0);
        let along = affine::distance_along(o, a, end);
        (along, affine::parallelogram_point(end, a, o, -along, 0.0))
    });
    let [(along0, end0), (along1, end1)] = reads;
    // `end0`, `end1`: the second axis's ends moved along the first axis to its origin's level;
    // for parallel axes the same point
    let off = distance(end0, end1)?;
    let from = first.start.max(along0.min(along1));
    let to = first.end.min(along0.max(along1));
    if off > zone * ALLOWANCE || to - from <= zone {
        return Err(FlareRefusal::NotSideBySide { off });
    }
    let apart = distance(o, end0)?;
    let toward = affine::parallelogram_point(end0, o, o, -1.0, 0.0);
    let gap = apart - r - rb;
    if gap < -zone * ALLOWANCE {
        return Err(FlareRefusal::Overlap { by: -gap });
    }
    // the section at the shared length's start: the first axis at its origin, y towards the
    // second one, x = y × a, its normal along the rods
    let origin = affine::parallelogram_point(o, a, o, from, 0.0);
    let [x, y] = affine::frame_axes(a, toward)?;
    let frame = Plane { origin: Vec3::from(origin), x: Vec3::from(x), y: Vec3::from(y) };
    // the side picked: where each point lies across the line between the axes, the same for both
    let s = side_of(affine::distance_along(origin, x, at[0]), zone)?;
    if side_of(affine::distance_along(origin, x, at[1]), zone)? != s {
        return Err(FlareRefusal::SideUnclear);
    }
    let s = if other { -s } else { s };
    // in the section the first rod is the circle about (0, 0), the second about (0, apart);
    // looking out along `up` the second is on the left on the side x > 0, the first on the other
    let near = Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: r, start: 0.0, sweep: TAU };
    let far = Seg2::Arc { center: Vec2::new(0.0, apart), radius: rb, start: 0.0, sweep: TAU };
    let walls = if s > 0.0 { [&far, &near] } else { [&near, &far] };
    let bead = FlareBead { gap: gap.max(0.0), ..flare_bead(&frame, to - from, walls, Vec2::new(s, 0.0), options)? };
    Ok(FlareV { bead, gap: gap.max(0.0), radii: [r, rb] })
}

/// The kernel's zone tolerance.
fn zone() -> Result<f64> {
    profiles::zone_tolerance().map_err(|e| FlareRefusal::Kernel(KernelError::Failed(format!("zone tolerance: {e}"))))
}

/// The round bar whose side `at` lies on, `what` naming it in a refusal: of the faces within
/// `zone` of it (a point on a rim is also on the end), the first that is a bar's whole side.
fn round_at(body: &Body, at: [f64; 3], zone: f64, what: &'static str) -> Result<CylinderFace> {
    let faces = body.faces_within(Vec3::from(at), zone)?;
    if faces.is_empty() {
        return Err(FlareRefusal::NoFace(what));
    }
    faces.iter().find_map(|&(face, _)| whole_side(body, face)).ok_or(FlareRefusal::NotRound)
}

/// Face `face` as a bar's whole side: a cylinder with the material inside, bounded only by two
/// rims each all the way round (their edges at each end spanning a full turn) and seams running
/// straight from one rim to the other. A bar trimmed along its length (half a bar), or with a
/// notch, pocket or hole in its side (edges between the rims), is not one.
fn whole_side(body: &Body, face: usize) -> Option<CylinderFace> {
    let c = cylinder_between_rims(body, face).filter(|c| !c.internal)?;
    let (o, a) = (xyz(c.axis_point), xyz(c.axis.vec()));
    let tol = (c.end - c.start) * 1e-9;
    let at_end = |p: Vec3| {
        let along = affine::distance_along(o, a, xyz(p));
        if (along - c.start).abs() <= tol {
            Some(0)
        } else if (along - c.end).abs() <= tol {
            Some(1)
        } else {
            None
        }
    };
    let mut turned = [0.0, 0.0];
    for e in face_edge_indices(body, face) {
        if let Some(rim) = edge_circle(body, e) {
            turned[at_end(rim.center)?] += rim.angle;
            continue;
        }
        // a seam: a straight edge from one rim to the other
        let curve = body.edge_curve(e)?;
        let [t0, t1] = curve.interval();
        let ends = [at_end(curve.point(t0)?)?, at_end(curve.point(t1)?)?];
        if !matches!(curve.kind(), EdgeCurveKind::Line) || ends[0] == ends[1] {
            return None;
        }
    }
    turned.iter().all(|t| *t >= TAU * (1.0 - 1e-9)).then_some(c)
}

/// The distance between two points, the kernel's.
fn distance(p: [f64; 3], q: [f64; 3]) -> Result<f64> {
    points::point_distance(p, q).map(|d| d.value).map_err(|e| FlareRefusal::Kernel(KernelError::Failed(format!("point distance: {e:?}"))))
}

/// The side (+1 or −1) of a point `across` the line between the two channels; refused within
/// `zone` of it.
fn side_of(across: f64, zone: f64) -> Result<f64> {
    if across > zone {
        Ok(1.0)
    } else if across < -zone {
        Ok(-1.0)
    } else {
        Err(FlareRefusal::SideUnclear)
    }
}

fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A fill's refusal in weld words.
fn fill_text(why: &FillFailure, fit: Option<f64>) -> String {
    match fit {
        Some(fit) => format!("the flare groove cannot be filled as asked ({why:?}): {fit:.3} mm builds"),
        None => format!("the flare groove cannot be filled as asked ({why:?})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::{Contour, box_solid, cylinder};

    const FLUSH: FillOptions = FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None };

    /// A plate 100 × `plate_width` × 10 and a rod of radius 5, 80 long along x, lying on its top
    /// along y = 30 (axis at z = 15), `lift` above it.
    fn rod_and_plate(lift: f64, plate_width: f64) -> (Body, Body) {
        let rod = cylinder(Vec3::new(10.0, 30.0, 15.0 + lift), Vec3::new(1.0, 0.0, 0.0), 5.0, 80.0).unwrap();
        let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, plate_width, 10.0)).unwrap();
        (rod, plate)
    }

    /// The rod's top, and its side towards +y and towards −y.
    const TOP: [f64; 3] = [50.0, 30.0, 20.0];
    const PLUS_Y: [f64; 3] = [50.0, 35.0, 15.0];
    const MINUS_Y: [f64; 3] = [50.0, 25.0, 15.0];
    const ON_PLATE: [f64; 3] = [50.0, 10.0, 10.0];

    fn close(got: f64, want: f64, what: &str) {
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} against {want}");
    }

    /// T350: a rod lying on a plate gets the flare-bevel on the side of the point picked on it,
    /// flush with its side: the square r × r beside the line of contact less the rod's quarter
    /// disc (r² (1 − π/4)), along the rod's 80, from the plate's top (z = 10) up to the rod's
    /// widest point (z = 15), y 30 to 35 picked on +y and 25 to 30 on −y. Neither part changes.
    #[test]
    fn a_rod_lying_on_a_plate_gets_a_flush_flare_bevel_on_the_side_picked() {
        let (rod, plate) = rod_and_plate(0.0, 60.0);
        let before = (rod.try_record().unwrap().clone(), plate.try_record().unwrap().clone());
        let want = 25.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 80.0;
        for (at, ys) in [(PLUS_Y, [30.0, 35.0]), (MINUS_Y, [25.0, 30.0])] {
            let bead = rod_on_plate(&rod, at, &plate, ON_PLATE, &FLUSH, false).unwrap();
            close(bead.body.volume_at(1e-9).unwrap(), want, "volume");
            let b = bead.body.exact_bounds().unwrap();
            assert!((b.min.x - 10.0).abs() < 1e-6 && (b.max.x - 90.0).abs() < 1e-6, "{b:?}");
            assert!((b.min.z - 10.0).abs() < 1e-6 && (b.max.z - 15.0).abs() < 1e-6, "{b:?}");
            assert!((b.min.y - ys[0]).abs() < 1e-6 && (b.max.y - ys[1]).abs() < 1e-6, "{at:?}: {b:?}");
        }
        assert!(rod.try_record().unwrap() == &before.0 && plate.try_record().unwrap() == &before.1, "a part changed");
    }

    /// pg2, 14 Dec: a rod lifted 1 mm off the plate builds across the gap, filled down to the
    /// plate and closed flat under the rod: the r × (r + 1) strip less the rod's quarter disc,
    /// along its 80, the gap given back as 1.
    #[test]
    fn a_rod_standing_off_the_plate_is_filled_across_the_gap() {
        let (lifted, plate) = rod_and_plate(1.0, 60.0);
        let bead = rod_on_plate(&lifted, [50.0, 35.0, 16.0], &plate, ON_PLATE, &FLUSH, false).unwrap();
        close(bead.gap, 1.0, "gap");
        close(bead.body.volume_at(1e-9).unwrap(), (5.0 * 6.0 - 25.0 * std::f64::consts::FRAC_PI_4) * 80.0, "volume");
        let b = bead.body.exact_bounds().unwrap();
        assert!((b.min.z - 10.0).abs() < 1e-6 && (b.max.z - 16.0).abs() < 1e-6 && (b.min.y - 30.0).abs() < 1e-6, "{b:?}");
    }

    /// A rod sunk 1 mm into the plate, a tilted one, a plate too narrow for the toe (it ends at
    /// y = 33, the toe picked on +y is at y = 35), the rod picked on its top, a box's face picked
    /// as the rod, the rod's side picked as the plate and a point on no face are refused, each by
    /// name.
    #[test]
    fn a_rod_off_the_plate_a_plate_too_narrow_an_unclear_side_and_faces_of_another_shape_are_refused() {
        let (sunk, plate) = rod_and_plate(-1.0, 60.0);
        let got = rod_on_plate(&sunk, [50.0, 35.0, 14.0], &plate, ON_PLATE, &FLUSH, false).unwrap_err();
        assert!(matches!(got, FlareRefusal::NotLyingOn { off } if (off - 1.0).abs() < 1e-6), "{got:?}");
        // one end on the plate, the other 2 mm up over the 80
        let long = (80.0f64 * 80.0 + 4.0).sqrt();
        let tilted = cylinder(Vec3::new(10.0, 30.0, 15.0), Vec3::new(80.0 / long, 0.0, 2.0 / long), 5.0, long).unwrap();
        let got = rod_on_plate(&tilted, [50.0, 35.0, 16.0], &plate, ON_PLATE, &FLUSH, false).unwrap_err();
        assert!(matches!(got, FlareRefusal::NotLyingOn { off } if off > 1.9), "{got:?}");
        let (rod, narrow) = rod_and_plate(0.0, 33.0);
        assert_eq!(rod_on_plate(&rod, PLUS_Y, &narrow, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::PlateShort);
        let (rod, plate) = rod_and_plate(0.0, 60.0);
        assert_eq!(rod_on_plate(&rod, TOP, &plate, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::SideUnclear);
        assert_eq!(rod_on_plate(&plate, ON_PLATE, &plate, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::NotRound);
        assert_eq!(rod_on_plate(&rod, PLUS_Y, &rod, PLUS_Y, &FLUSH, false).unwrap_err(), FlareRefusal::NotFlat);
        assert_eq!(rod_on_plate(&rod, [50.0, 30.0, 40.0], &plate, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::NoFace("rod"));
    }

    /// CodeRabbit on #27469: a hole through the plate under the bead's strip between the rod's
    /// ends and middle (at x = 30, y 30.5 to 34.5), a pinhole of radius 0.1 on the toe line, and a
    /// plate edge slanting under the toe each refuse the +y side, and the −y side, whose plate is
    /// whole, still builds; a whole plate thinner than the skin it is read with builds, and so does a
    /// rod standing off a whole plate within the allowance. A point on
    /// the rod's rim (its side and its end both within reach) reads the side. Half a bar (its side trimmed at its axis), and a bar with a pocket in
    /// its side between whole rims, are not rounds.
    #[test]
    fn a_hole_under_the_bead_half_a_bar_and_a_pick_on_a_rim_are_read_right() {
        let (rod, plate) = rod_and_plate(0.0, 60.0);
        let hole = cylinder(Vec3::new(30.0, 32.5, -1.0), Vec3::new(0.0, 0.0, 1.0), 2.0, 12.0).unwrap();
        let holed = boolean(&plate, &hole, BoolOp::Cut).unwrap().unwrap();
        assert_eq!(rod_on_plate(&rod, PLUS_Y, &holed, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::PlateShort);
        rod_on_plate(&rod, MINUS_Y, &holed, ON_PLATE, &FLUSH, false).unwrap();
        // a pinhole of radius 0.1 on the toe line (x = 30, y = 35): no part of the strip may be
        // missing, however small
        let pin = cylinder(Vec3::new(30.0, 35.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 0.1, 12.0).unwrap();
        let pinholed = boolean(&plate, &pin, BoolOp::Cut).unwrap().unwrap();
        assert_eq!(rod_on_plate(&rod, PLUS_Y, &pinholed, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::PlateShort);
        rod_on_plate(&rod, MINUS_Y, &pinholed, ON_PLATE, &FLUSH, false).unwrap();
        // a plate edge slanting from (10, 30) to (20, 35): the toe at y = 35 has no plate under it
        // from x = 10 to 20, though the strip's box and face count would match
        let corner = [(10.0, 30.0), (22.0, 36.0), (0.0, 36.0), (0.0, 30.0)].map(|(x, y)| Vec2::new(x, y));
        let segs = (0..4).map(|i| Seg2::Line { a: corner[i], b: corner[(i + 1) % 4] }).collect();
        let below = Plane { origin: Vec3::new(0.0, 0.0, -1.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
        let cutter = extrude_planar_regions(&below, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.0, 12.0).unwrap();
        let slanted = boolean(&plate, &cutter, BoolOp::Cut).unwrap().unwrap();
        assert_eq!(rod_on_plate(&rod, PLUS_Y, &slanted, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::PlateShort);
        rod_on_plate(&rod, MINUS_Y, &slanted, ON_PLATE, &FLUSH, false).unwrap();
        // a whole plate thinner than the skin (0.03 mm against 0.05): supported, both sides build
        let thin = box_solid(Vec3::new(0.0, 0.0, 9.97), Vec3::new(100.0, 60.0, 10.0)).unwrap();
        for at in [PLUS_Y, MINUS_Y] {
            rod_on_plate(&rod, at, &thin, ON_PLATE, &FLUSH, false).unwrap_or_else(|e| panic!("thin plate, {at:?}: {e}"));
        }
        // a rod standing off a whole plate by 4 zone tolerances (within the allowance): it lies on
        // it, and the plate is read at its own face, so both sides build
        let lift = 4.0 * profiles::zone_tolerance().unwrap();
        let (lifted, plate) = rod_and_plate(lift, 60.0);
        for y in [35.0, 25.0] {
            rod_on_plate(&lifted, [50.0, y, 15.0 + lift], &plate, ON_PLATE, &FLUSH, false).unwrap_or_else(|e| panic!("lifted {lift}, y {y}: {e}"));
        }
        let rim = rod_on_plate(&rod, [10.0, 35.0, 15.0], &plate, ON_PLATE, &FLUSH, false).unwrap();
        close(rim.body.volume_at(1e-9).unwrap(), 25.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 80.0, "picked on the rim");
        let top_half = box_solid(Vec3::new(0.0, 0.0, 15.0), Vec3::new(100.0, 60.0, 30.0)).unwrap();
        let half = boolean(&rod, &top_half, BoolOp::Intersect).unwrap().unwrap();
        let side = [50.0, 30.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2, 15.0 + 5.0 * std::f64::consts::FRAC_1_SQRT_2];
        assert_eq!(rod_on_plate(&half, side, &plate, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::NotRound);
        // a pocket in the rod's side between its ends (x 40 to 60, from y = 33 out): both rims
        // whole, the side still one face, but not a whole side
        let pocket = box_solid(Vec3::new(40.0, 33.0, 13.0), Vec3::new(60.0, 40.0, 17.0)).unwrap();
        let notched = boolean(&rod, &pocket, BoolOp::Cut).unwrap().unwrap();
        assert_eq!(rod_on_plate(&notched, MINUS_Y, &plate, ON_PLATE, &FLUSH, false).unwrap_err(), FlareRefusal::NotRound);
    }

    /// Two rods of radius 5, 80 long along x, axes at z = 0 and y = ∓(5 + gap / 2).
    fn two_rods(gap: f64) -> [Body; 2] {
        let c = 5.0 + gap / 2.0;
        [-c, c].map(|y| cylinder(Vec3::new(10.0, y, 0.0), Vec3::new(1.0, 0.0, 0.0), 5.0, 80.0).unwrap())
    }

    /// T350: two rods side by side get the flare-V on the side of the points picked, flush with
    /// the line touching both: 1 mm apart, the rectangle 11 × 5 between their axes and their tops
    /// less two quarter discs, closed flat across the gap (Q276), along 80; picked on their tops
    /// it lies above z = 0, picked on their bottoms below. Touching, the gap reads 0.
    #[test]
    fn two_rods_side_by_side_get_a_flush_flare_v_on_the_side_picked() {
        let rods = two_rods(1.0);
        let want = (11.0 * 5.0 - 2.0 * 25.0 * std::f64::consts::FRAC_PI_4) * 80.0;
        for (z, below) in [(5.0, false), (-5.0, true)] {
            let v = rounds_side_by_side([&rods[0], &rods[1]], [[50.0, -5.5, z], [50.0, 5.5, z]], &FLUSH, false).unwrap();
            close(v.bead.body.volume_at(1e-9).unwrap(), want, "volume");
            assert!((v.gap - 1.0).abs() < 1e-9 && v.radii == [5.0, 5.0], "{v:?}");
            let b = v.bead.body.exact_bounds().unwrap();
            let (lo, hi) = if below { (-5.0, 0.0) } else { (0.0, 5.0) };
            assert!((b.min.z - lo).abs() < 1e-6 && (b.max.z - hi).abs() < 1e-6, "{z}: {b:?}");
            assert!((b.min.y + 5.5).abs() < 1e-6 && (b.max.y - 5.5).abs() < 1e-6, "{z}: {b:?}");
        }
        let touching = two_rods(0.0);
        let v = rounds_side_by_side([&touching[0], &touching[1]], [[50.0, -5.0, 5.0], [50.0, 5.0, 5.0]], &FLUSH, false).unwrap();
        assert!(v.gap.abs() < 1e-9, "{}", v.gap);
        close(v.bead.body.volume_at(1e-9).unwrap(), (50.0 - 2.0 * 25.0 * std::f64::consts::FRAC_PI_4) * 80.0, "touching");
    }

    /// Rods across from each other picked level with their axes give no side, nor one picked on
    /// its top and the other on its bottom (CodeRabbit on #27469); a rod crossing the other is
    /// not side by side; rods overlapping 1 mm are refused.
    #[test]
    fn rods_with_no_side_not_side_by_side_or_overlapping_are_refused() {
        let rods = two_rods(1.0);
        let level = rounds_side_by_side([&rods[0], &rods[1]], [[50.0, -10.5, 0.0], [50.0, 10.5, 0.0]], &FLUSH, false).unwrap_err();
        assert_eq!(level, FlareRefusal::SideUnclear);
        let split = rounds_side_by_side([&rods[0], &rods[1]], [[50.0, -5.5, 5.0], [50.0, 5.5, -5.0]], &FLUSH, false).unwrap_err();
        assert_eq!(split, FlareRefusal::SideUnclear);
        let across = cylinder(Vec3::new(50.0, -40.0, 11.0), Vec3::new(0.0, 1.0, 0.0), 5.0, 80.0).unwrap();
        let got = rounds_side_by_side([&rods[0], &across], [[50.0, -5.5, 5.0], [50.0, 0.0, 16.0]], &FLUSH, false).unwrap_err();
        assert!(matches!(got, FlareRefusal::NotSideBySide { .. }), "{got:?}");
        let overlapping = two_rods(-1.0);
        let got = rounds_side_by_side([&overlapping[0], &overlapping[1]], [[50.0, -4.5, 5.0], [50.0, 4.5, 5.0]], &FLUSH, false).unwrap_err();
        assert!(matches!(got, FlareRefusal::Overlap { by } if (by - 1.0).abs() < 1e-9), "{got:?}");
    }
}
