//! Flare grooves (T350, T50): the bead in the channel a round leaves beside another wall, filled
//! flush with the line touching both (Q216 a), on the kernel's bridge ([`bridge_walls`]) and
//! channel fill ([`fill_channel`]), swept along the joint ([`extrude_planar_regions`]). The parts
//! are only read. A butt weld whose groove is `flare_bevel` or `flare_v` comes here
//! (`weld_build`, Q277).
//!
//! - [`flare_bead`] builds one channel from its two walls in a section square to the joint and the
//!   side it opens to. Any reader that has the walls calls it, as the two below.
//! - A round is a whole bar's side, or an arc of one along its whole length: a box section's rounded
//!   corner, the outside of a sheet's bend (W420). An arc welds on the side it turns to; a bend of less
//!   than a quarter turn is filled to where its round ends. A flat face picked beside the
//!   round stands for it.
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
//! A rod whose plate ends short of the bead's toe, or has a hole under the bead, is refused; where the rod
//! runs past the plate's end, or the plate is cut away under it, the bead stops (W421). A rod tilted to the plate, rods not parallel, or a rod lying on a face that is not
//! flat, is refused. A round with a notch in it, or cut at a slant at its ends, is refused.

use std::f64::consts::{FRAC_PI_2, PI, TAU};

use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::{
    Body, BoolOp, BridgedWalls, CylinderFace, EdgeCurveKind, FaceSurface, FillFailure, FillOptions, KernelError, affine, boolean, bridge_walls,
    cylinder_between_rims, edge_circle, extrude_planar_regions, face_edge_indices, face_neighbours, face_surface, fill_channel,
    levels_along_direction, planar_faces_on, planar_regions_boolean, points, profiles,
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
    /// A face picked as a round is no round facing the other part, nor beside one: not a cylinder
    /// (or an arc of one) between two rims, a hole's wall, or an arc turned away.
    #[error("the face picked as a round is not the side of a round bar, a rounded corner or a bend facing the other part")]
    NotRound,
    /// Both sides asked of a part with no round on the far one (a sheet's bend).
    #[error("the part has no round on the other side of the joint")]
    NoOther,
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
    /// The plate is nowhere under the whole bead: it ends short of the bead's toe, or has a hole under
    /// the bead.
    #[error("the plate is not under the bead: it ends short of the bead's edge, or has a hole under it")]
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
    /// How deep it is filled (mm), in from the line between its toes: its size `s` (ISO 2553:2019 Table 6 No. 1.6
    /// and 1.7).
    pub depth: f64,
    /// The plane its passes are laid out in: from the channel's root, the joint along its normal, `y` out of the channel.
    pub laid: Plane,
    /// Which of the two parts its round is on, 0 or 1 in the order picked, where it lies on a flat ([`round_and_flat`]).
    pub round: usize,
    /// The beads farther along the rod, past a stretch where no plate lies under it.
    pub more: Vec<FlareBead>,
    /// The wall whose end the bead fills under, where the plate is a hollow part's end over the round (B17-8).
    pub open_end: Option<OpenEnd>,
}

/// The wall of a hollow part ending over a round, the channel open at its root.
#[derive(Debug, Clone, Copy)]
pub struct OpenEnd {
    /// How much of the wall's length lies past the bead's two ends (mm): its rounded corners.
    pub bare: f64,
    /// A point of the wall's outer face at its end, and the way out of it.
    pub at: [f64; 3],
    pub out: [f64; 3],
    /// How far in from that face the round lies nearest the end (mm).
    pub deep: f64,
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
    let bridged = bridged(walls, up)?;
    filled(frame, length, [&bridged.left, &bridged.right], bridged.toes, up, options, walls)
}

/// [`bridge_walls`], flush, its refusal the flare's.
fn bridged(walls: [&Seg2; 2], up: Vec2) -> Result<BridgedWalls> {
    bridge_walls(walls[0], walls[1], up, 0.0)?.map_err(|refusal| FlareRefusal::Fill { why: refusal.why, fit: refusal.fit })
}

/// What lies inside the flat a part runs on in past the toe `toe` of its round `wall` (a box section's
/// corner, a bend): the square on the round's last radius. `None` for a wall that goes on round there, or
/// a flat one.
fn past_round(wall: &Seg2, toe: Vec2, zone: f64) -> Result<Option<Region2>> {
    let &Seg2::Arc { center, sweep, .. } = wall else { return Ok(None) };
    let end = affine::segment_point(wall, 1.0);
    if sweep.abs() >= TAU || distance([end.x, end.y, 0.0], [toe.x, toe.y, 0.0])? > zone * ALLOWANCE {
        return Ok(None);
    }
    let out = toe - center;
    let on = if sweep > 0.0 { Vec2::new(-out.y, out.x) } else { Vec2::new(out.y, -out.x) };
    let mut corners = [center, toe, toe + on, center + on];
    if sweep < 0.0 {
        corners.reverse();
    }
    let segs = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    Ok(Some(Region2 { outer: Loop2 { segs }, holes: Vec::new() }))
}

/// The rounds of `chains` from a hair (`zone`) inside their toes: the face starts level with each round, so
/// which side of the round a blended toe lies on would hang on rounding.
pub(crate) fn inside_toes(chains: &mut [Vec<Seg2>; 2], zone: f64) {
    for chain in chains {
        if let Some(Seg2::Arc { radius, start, sweep, .. }) = chain.first_mut() {
            let hair = (zone / *radius).copysign(*sweep);
            *start += hair;
            *sweep -= hair;
        }
    }
}

/// The channel between `walls` (left, then right, each from its toe down), open to the side `up`,
/// filled and swept. `whole`: the parts' own walls they are cut from, past the toes too. A depth lies at the
/// face, the root under it left open, not from the root up as in a cut groove: ISO 2553:2019 Table 6 No. 1.6 and
/// 1.7 draw a flare's `s` so, and fusion seldom gets to its narrow root (AWS A2.4:2012 D7.2.10, Figure D.3).
fn filled(
    frame: &Plane,
    length: f64,
    walls: [&[Seg2]; 2],
    toes: [Vec2; 2],
    up: Vec2,
    options: &FillOptions,
    whole: [&Seg2; 2],
) -> Result<FlareBead> {
    let zone = zone()?;
    let mut chains = walls.map(<[Seg2]>::to_vec);
    if options.run_out.is_some() {
        inside_toes(&mut chains, zone);
    }
    let fill = match fill_channel(&chains[0], &chains[1], None, options)? {
        Ok(f) => f,
        Err(refusal) => return Err(FlareRefusal::Fill { why: refusal.why, fit: refusal.fit }),
    };
    let depth = fill.filled_depth;
    let mut regions = vec![fill.region];
    // a blended toe runs out along its wall's own round; where the part runs on flat instead, what the
    // toe would sink into it is taken off
    if options.run_out.is_some() {
        for (wall, toe) in whole.into_iter().zip(toes) {
            if let Some(inside) = past_round(wall, toe, zone)? {
                regions = planar_regions_boolean(&regions, &[inside], BoolOp::Cut, zone)?;
            }
        }
        if regions.len() != 1 {
            return Err(FlareRefusal::Invalid("the blended toes do not fit this flare groove"));
        }
    }
    let body = extrude_planar_regions(frame, &regions, 0.0, length)?;
    let across = |s: f64, t: f64| Vec3::from(affine::parallelogram_point([0.0; 3], xyz(frame.x), xyz(frame.y), s, t));
    let root = chains[0].last().map_or(Vec2::new(0.0, 0.0), |wall| affine::segment_point(wall, 1.0));
    let origin = Vec3::from(affine::parallelogram_point(xyz(frame.origin), xyz(frame.x), xyz(frame.y), root.x, root.y));
    let laid = Plane { origin, x: across(up.y, -up.x), y: across(up.x, up.y) };
    Ok(FlareBead { body, toes, gap: 0.0, depth, laid, round: 0, more: Vec::new(), open_end: None })
}

/// The flare-bevel beside a round bar lying on a plate: `rod_at` a point on the rod's side,
/// `plate_at` one on the plate's face it lies on. Of the channels either side of the line of
/// contact, the one on `rod_at`'s side (Q275), filled up to the line square to the plate where
/// the rod is widest, flush with the rod's side (Q216 a), its face as `options` asks, along the
/// rod wherever the plate lies under it. A rod standing off the plate evenly is filled down to the plate and closed
/// flat across the gap under it, the gap given back ([`FlareBead::gap`]) for the weld tool's limit.
/// A rounded corner or a bend lying on the plate is a rod that turns to one side only: that side is
/// welded, wherever it was picked.
///
/// # Errors
/// [`FlareRefusal::NoFace`] for a point on no face; [`FlareRefusal::NotRound`],
/// [`FlareRefusal::NotFlat`] for faces of another shape; [`FlareRefusal::NotLyingOn`] for a rod
/// sunk into the plate or tilted to it; [`FlareRefusal::SideUnclear`] for a rod point on its top or
/// bottom; [`FlareRefusal::PlateShort`] for a plate nowhere under the whole bead, or with a hole there;
/// [`flare_bead`]'s refusals; the kernel's errors otherwise.
/// `other`: the channel on the far side of the rod from `rod_at` (a weld on both sides); of a box
/// section, its corner across.
pub fn rod_on_plate(rod: &Body, rod_at: [f64; 3], plate: &Body, plate_at: [f64; 3], options: &FillOptions, other: bool) -> Result<FlareBead> {
    let found = lying_on(rod, rod_at, plate, plate_at, false, zone()?)?;
    bead_beside(&found, plate, options, other)
}

/// [`rod_on_plate`] whichever of the two parts is the round, picked at `at`. Where the faces picked name no
/// round on a flat (a branch as wide as its run, picked on its side wall, B17-8), the round and the flat
/// of the two parts that touch.
///
/// # Errors
/// [`rod_on_plate`]'s.
pub fn round_and_flat(bodies: [&Body; 2], at: [[f64; 3]; 2], options: &FillOptions, other: bool) -> Result<FlareBead> {
    let [a, b] = bodies;
    let [p, q] = at;
    let shape = |e: &FlareRefusal| matches!(e, FlareRefusal::NotRound | FlareRefusal::NotFlat);
    let on = |round: usize, built: Result<FlareBead>| built.map(|bead| FlareBead { round, ..bead });
    let refused = match on(0, rod_on_plate(a, p, b, q, options, other)) {
        Err(first) if shape(&first) => match on(1, rod_on_plate(b, q, a, p, options, other)) {
            Err(FlareRefusal::NotRound) => first,
            Err(second) => second,
            built => return built,
        },
        Err(first) => first,
        built => return built,
    };
    if shape(&refused) || matches!(refused, FlareRefusal::NotLyingOn { .. }) {
        let zone = zone()?;
        for (round, (rod, rod_at, plate, plate_at)) in [(a, p, b, q), (b, q, a, p)].into_iter().enumerate() {
            if let Ok(found) = lying_on(rod, rod_at, plate, plate_at, true, zone)
                && let Ok(bead) = bead_beside(&found, plate, options, other)
            {
                return Ok(FlareBead { round, ..bead });
            }
        }
    }
    Err(refused)
}

/// A round of a part lying on a flat of the other, the flat's face through `q` with the normal `n`.
struct OnFlat<'a> {
    lies: Lying<'a>,
    q: [f64; 3],
    n: [f64; 3],
}

/// The round of `rod` picked at `rod_at` lying on the flat of `plate` picked at `plate_at` (at an edge, of
/// either face); with `touched`, on the flat of `plate` it touches nearest `plate_at`, whatever was picked.
fn lying_on<'a>(rod: &'a Body, rod_at: [f64; 3], plate: &Body, plate_at: [f64; 3], touched: bool, zone: f64) -> Result<OnFlat<'a>> {
    let direct = rounds_at(rod, rod_at, zone, "rod")?;
    let every = rounds_of(rod);
    if direct.is_empty() && every.is_empty() {
        return Err(FlareRefusal::NotRound);
    }
    let toward = Toward::Pick(rod_at);
    // the round picked; a flat of the part picked, or a round of it facing away: the one that lies
    // nearest the plate, then nearest the pick
    let read = |q: [f64; 3], n: [f64; 3]| -> Result<OnFlat<'a>> {
        let lies = match direct.iter().map(|r| lying(r, q, n, toward, zone)).find(|l| !matches!(l, Err(FlareRefusal::NotRound))) {
            Some(lies) => lies?,
            None => {
                let lies = every.iter().filter_map(|r| lying(r, q, n, toward, zone).ok());
                nearest(lies.map(|l| (l.gap, l.round.off_axis(rod_at), l))).ok_or(FlareRefusal::NotRound)?
            }
        };
        Ok(OnFlat { lies, q, n })
    };
    let flat = |face: usize| match face_surface(plate, face) {
        Some(FaceSurface::Plane { normal, point }) => Some((xyz(point), xyz(normal.vec()))),
        _ => None,
    };
    if touched {
        let touches = (0..plate.face_count()).filter_map(flat).filter_map(|(q, n)| read(q, n).ok()).filter(|f| f.lies.gap <= 0.0);
        return nearest(touches.map(|f| (affine::distance_along(f.q, f.n, plate_at).abs(), 0.0, f))).ok_or(FlareRefusal::NotRound);
    }
    let picked = plate.faces_within(Vec3::from(plate_at), zone)?;
    if picked.is_empty() {
        return Err(FlareRefusal::NoFace("plate"));
    }
    let mut refused = None;
    for (q, n) in picked.iter().filter_map(|&(face, _)| flat(face)) {
        match read(q, n) {
            Ok(found) => return Ok(found),
            Err(why) => {
                refused.get_or_insert(why);
            }
        }
    }
    Err(refused.unwrap_or(FlareRefusal::NotFlat))
}

/// The flare-bevel beside the round `on` a flat of `plate`, or on its far side with `other`.
fn bead_beside(on: &OnFlat<'_>, plate: &Body, options: &FillOptions, other: bool) -> Result<FlareBead> {
    let zone = zone()?;
    let (q, n) = (on.q, on.n);
    let far;
    let found = if other {
        let mate = on.lies.round.mate(&on.lies.view, -1.0, -on.lies.s, zone)?;
        far = lying(&mate, q, n, Toward::Out(on.lies.view.across(-on.lies.s)), zone)?;
        &far
    } else {
        &on.lies
    };
    let (view, s, cover, gap, r) = (&found.view, found.s, found.cover, found.gap, found.round.c.radius);
    // in the section the plate's face is y = 0 and the rod the circle about (0, r + gap); the bead
    // reaches to where the rod is widest, or to where a bend's round ends before that
    let round_wall = wall(Vec2::new(0.0, r + gap), r, -1.0, s, cover);
    let reach = if cover >= FRAC_PI_2 { r } else { s * affine::segment_point(&round_wall, 1.0).x };
    // the plate's wall from the toe through the line under the rod; looking out along `up` the rod is
    // on the left on the side x > 0, the plate on the other. A gap is filled down to the plate and
    // closed flat across under the rod, as a flare-V's
    let plate_wall = Seg2::Line { a: Vec2::new(s * reach, 0.0), b: Vec2::new(-s * r, 0.0) };
    let walls = if s > 0.0 { [&round_wall, &plate_wall] } else { [&plate_wall, &round_wall] };
    let up = Vec2::new(s, 0.0);
    let mut beads = Vec::new();
    // (blended toes run out over the plate too)
    for part in under_bead(on, found, plate, reach + options.run_out.unwrap_or(0.0), zone)? {
        let start = affine::parallelogram_point(view.origin, view.a, view.a, part.from, 0.0);
        let (frame, length) = (Plane { origin: Vec3::from(start), ..view.frame() }, part.to - part.from);
        if part.root <= 0.0 {
            beads.push(FlareBead { gap, ..flare_bead(&frame, length, walls, up, options)? });
            continue;
        }
        // the plate begins out from the line of contact (the wall of a hollow end): the channel ends
        // there, closed flat across from the plate to the round over it
        let bridge = bridged(walls, up)?;
        let on_round = if s > 0.0 { bridge.left.first() } else { bridge.right.first() };
        let Some(&Seg2::Arc { center, radius, start, .. }) = on_round else { return Err(FlareRefusal::NotRound) };
        let edge = Vec2::new(s * part.root, 0.0);
        let across = Seg2::Line { a: edge, b: Vec2::new(edge.x, center.y) };
        let over = affine::segment_crossings(&round_wall, &across).into_iter().min_by(|p, q| p.y.total_cmp(&q.y)).ok_or(FlareRefusal::NotRound)?;
        let toe = affine::segment_point(&Seg2::Arc { center, radius, start, sweep: TAU }, 0.0);
        let ray = |p: Vec2| p - center;
        let turn = affine::counterclockwise_sweep(Vec2::new(0.0, 0.0), ray(toe), ray(over)).ok_or(FlareRefusal::NotRound)?;
        let on_round = [Seg2::Arc { center, radius, start, sweep: if s > 0.0 { turn - TAU } else { turn } }];
        let on_plate = [Seg2::Line { a: Vec2::new(s * reach, 0.0), b: edge }];
        let sides = if s > 0.0 { [&on_round[..], &on_plate[..]] } else { [&on_plate[..], &on_round[..]] };
        let at = affine::parallelogram_point(view.origin, view.x, view.a, s * reach, part.from);
        let open_end = Some(OpenEnd { bare: part.bare, at, out: view.across(s), deep: reach });
        beads.push(FlareBead { gap: over.y, open_end, ..filled(&frame, length, sides, bridge.toes, up, options, walls)? });
    }
    let mut beads = beads.into_iter();
    let mut first = beads.next().ok_or(FlareRefusal::PlateShort)?;
    first.more = beads.collect();
    first.gap = first.more.iter().map(|b| b.gap).fold(first.gap, f64::max);
    Ok(first)
}

/// A stretch along a rod with its plate under the bead, `from` and `to` from the rod's start.
struct Under {
    from: f64,
    to: f64,
    /// How far out from the line of contact the plate begins: 0, or the inside of a hollow end's wall.
    root: f64,
    /// How much of a hollow end over the rod lies past the stretches found (mm); 0 for a plate.
    bare: f64,
}

/// Where along the rod `found` its plate lies under the bead, which reaches `reach` out from the line of
/// contact. The bead stops where the plate ends under it, or is cut away from the line of contact out.
///
/// # Errors
/// [`FlareRefusal::PlateShort`] where that is nowhere, or a hole lies under the bead.
fn under_bead(on: &OnFlat<'_>, found: &Lying<'_>, plate: &Body, reach: f64, zone: f64) -> Result<Vec<Under>> {
    let (q, n, s, length) = (on.q, on.n, found.s, found.length);
    let (origin, a, o, r) = (found.view.origin, found.view.a, xyz(found.round.c.axis_point), found.round.c.radius);
    // the plate under the whole strip from the line of contact to the toe, all along the rod: a
    // skin under that strip, `SKIN` of the rod's radius deep below the plate's face, less the
    // plate (the kernel's exact boolean) leaves nothing up at the plate's face only where nothing
    // is missing; any end, edge or hole under the strip leaves skin reaching up to the face. A
    // plate thinner than the skin leaves only skin below its far side, which is not missing. The
    // skin is laid on the picked plate face itself, not at the rod (which may stand off it or
    // lean to it within the allowance): its section square to the rod's run along the face, its
    // top in the face, and its reach read from the face
    let d = r * SKIN;
    let [lo, hi] = if s > 0.0 { [0.0, reach] } else { [-reach, 0.0] };
    let corners = [Vec2::new(lo, -d), Vec2::new(hi, -d), Vec2::new(hi, 0.0), Vec2::new(lo, 0.0)];
    let segs = (0..4).map(|i| Seg2::Line { a: corners[i], b: corners[(i + 1) % 4] }).collect();
    let on_face = affine::parallelogram_point(origin, n, o, -affine::distance_along(q, n, origin), 0.0);
    let run = affine::parallelogram_point(a, n, o, -affine::distance_along([0.0; 3], n, a), 0.0);
    let [sx, sy] = affine::frame_axes(run, n)?;
    let skin_frame = Plane { origin: Vec3::from(on_face), x: Vec3::from(sx), y: Vec3::from(sy) };
    let skin = extrude_planar_regions(&skin_frame, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.0, length)?;
    let whole = || vec![Under { from: 0.0, to: length, root: 0.0, bare: 0.0 }];
    let Some(left) = boolean(&skin, plate, BoolOp::Cut)? else { return Ok(whole()) };
    let [_, top] = levels_along_direction(&left, Vec3::from(on_face), Vec3::from(n))?;
    if top <= -zone {
        return Ok(whole());
    }
    // what is missing at the plate's face, each piece as far as it reaches along the rod and out from
    // the line of contact (`back` looks along −x of the section: x = n × run)
    let [back, along] = affine::frame_axes(n, run)?;
    let at_face = Plane { origin: Vec3::from(on_face), x: Vec3::from(back), y: Vec3::from(along) };
    let Ok(faces) = planar_faces_on(&left, &at_face, zone) else { return Err(FlareRefusal::PlateShort) };
    let missing = faces.iter().filter(|f| affine::distance_along([0.0; 3], n, xyz(f.outward)) > 0.0).flat_map(|f| &f.regions);
    let reaches = |region: &Region2| {
        let along = affine::region_extent_along(region, Vec2::new(0.0, 1.0), zone)?;
        Some((along, affine::region_extent_along(region, Vec2::new(-s, 0.0), zone)?))
    };
    let missing: Vec<((f64, f64), (f64, f64))> = missing.map(reaches).collect::<Option<_>>().ok_or(FlareRefusal::PlateShort)?;
    if missing.is_empty() {
        return Err(FlareRefusal::PlateShort);
    }
    let allowance = zone * ALLOWANCE;
    let (at_toe, inside): (Vec<_>, Vec<_>) = missing.into_iter().partition(|(_, (_, far))| *far >= reach - allowance);
    let mut open = vec![(0.0, length)];
    for ((from, to), (near, _)) in at_toe {
        // (a hole or a notch under the toe alone is no end of the plate)
        if from > allowance && to < length - allowance && near > allowance {
            return Err(FlareRefusal::PlateShort);
        }
        open = open.into_iter().flat_map(|(lo, hi)| [(lo, from.min(hi)), (to.max(lo), hi)]).filter(|(lo, hi)| hi - lo > allowance).collect();
    }
    // how long the plate's own faces there are over the rod
    let along = |region: &Region2| affine::region_extent_along(region, Vec2::new(0.0, 1.0), zone);
    let own = planar_faces_on(plate, &at_face, zone).unwrap_or_default();
    let own = own.iter().filter(|f| affine::distance_along([0.0; 3], n, xyz(f.outward)) > 0.0).flat_map(|f| &f.regions).filter_map(along);
    let (lo, hi) = own.fold((length, 0.0_f64), |(lo, hi), (from, to)| (lo.min(from.max(0.0)), hi.max(to.min(length))));
    let bare = (hi - lo - open.iter().map(|(from, to)| to - from).sum::<f64>()).max(0.0);
    open.into_iter()
        .map(|(from, to)| {
            let mut root = 0.0_f64;
            for ((lo, hi), (near, far)) in inside.iter().filter(|((lo, hi), _)| *lo < to - allowance && *hi > from + allowance) {
                // (all along, from the line of contact out: a hollow end's bore; else a hole)
                if *near > allowance || *lo > from + allowance || *hi < to - allowance {
                    return Err(FlareRefusal::PlateShort);
                }
                root = root.max(*far);
            }
            Ok(Under { from, to, root, bare: if root > 0.0 { bare } else { 0.0 } })
        })
        .collect()
}

/// The flare-V between two round bars side by side: `at` a point on each one's side, in the
/// order picked. Of the channels either side of the line between their axes, the one on the
/// side of the points (Q275), flush with the line touching both (Q216 a); bars apart filled down
/// to where they come nearest and closed flat across the gap (Q276). Along the length they share.
/// Rounded corners and bends are bars that turn to one side only; where one's round ends above the
/// other's (two radii side by side) its flat wall carries on down.
///
/// # Errors
/// [`FlareRefusal::NoFace`], [`FlareRefusal::NotRound`] for points on no face or not on a bar's
/// side; [`FlareRefusal::NotSideBySide`] for axes not parallel or bars sharing no length;
/// [`FlareRefusal::Overlap`] for bars that overlap; [`FlareRefusal::SideUnclear`] for points on
/// the line between the channels; [`flare_bead`]'s refusals; the kernel's errors otherwise.
/// `other`: the channel on the far side of the line between the axes from `at` (both sides); of box
/// sections, between their corners across.
pub fn rounds_side_by_side(rods: [&Body; 2], at: [[f64; 3]; 2], options: &FillOptions, other: bool) -> Result<FlareV> {
    let zone = zone()?;
    let direct = [rounds_at(rods[0], at[0], zone, "first rod")?, rounds_at(rods[1], at[1], zone, "second rod")?];
    let toward = at.map(Toward::Pick);
    let mut pair = match pairs(&direct, toward, zone).into_iter().find(|p| !matches!(p, Err(FlareRefusal::NotRound))) {
        Some(pair) => pair?,
        // a flat picked beside its round: of the rounds round both faces, the pair standing nearest
        // each other, then nearest the picks
        None => {
            let beside = [rounds_beside(rods[0], at[0], zone)?, rounds_beside(rods[1], at[1], zone)?];
            let keyed = pairs(&beside, toward, zone).into_iter().filter_map(Result::ok).map(|p| {
                let gap = if p.gap > zone * ALLOWANCE { p.gap } else { 0.0 };
                (gap, p.rounds[0].off_axis(at[0]) + p.rounds[1].off_axis(at[1]), p)
            });
            nearest(keyed).ok_or(FlareRefusal::NotRound)?
        }
    };
    if other {
        let mates = [pair.rounds[0].mate(&pair.view, 1.0, -pair.s, zone)?, pair.rounds[1].mate(&pair.view, -1.0, -pair.s, zone)?];
        pair = side_by_side(&mates[0], &mates[1], [Toward::Out(pair.view.across(-pair.s)); 2], zone)?;
    }
    let gap = pair.gap.max(0.0);
    let radii = [pair.rounds[0].c.radius, pair.rounds[1].c.radius];
    Ok(FlareV { bead: FlareBead { gap, ..pair.bead(options, zone)? }, gap, radii })
}

/// The kernel's zone tolerance.
fn zone() -> Result<f64> {
    profiles::zone_tolerance().map_err(|e| FlareRefusal::Kernel(KernelError::Failed(format!("zone tolerance: {e}"))))
}

/// A part's round: its cylinder, the material inside, and where an arc of one begins and ends
/// (counter-clockwise about its axis); `None` all the way round.
#[derive(Clone)]
struct Round<'a> {
    body: &'a Body,
    face: usize,
    c: CylinderFace,
    arc: Option<[[f64; 3]; 2]>,
}

/// The section a flare is read in: `x` across the joint, `y` out of the plate or towards the second
/// round, `a` along the joint.
struct View {
    origin: [f64; 3],
    a: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
}

impl View {
    fn frame(&self) -> Plane {
        Plane { origin: Vec3::from(self.origin), x: Vec3::from(self.x), y: Vec3::from(self.y) }
    }

    /// The direction out on the side `s` (+1 or −1 along `x`).
    fn across(&self, s: f64) -> [f64; 3] {
        affine::parallelogram_point([0.0; 3], self.x, self.x, s, 0.0)
    }
}

/// Which side of a round is asked: the one of a point picked, or the one in a direction.
#[derive(Clone, Copy)]
enum Toward {
    Pick([f64; 3]),
    Out([f64; 3]),
}

impl<'a> Round<'a> {
    /// The angle a round's end is read to.
    fn slack(&self, zone: f64) -> f64 {
        zone * ALLOWANCE / self.c.radius
    }

    /// How far the round turns from where it faces the other part (`face` +1: along `y`, −1:
    /// against it) to the side −x and to +x, in radians; `None` where it does not face it.
    fn covers(&self, view: &View, face: f64, zone: f64) -> Option<[f64; 2]> {
        let Some([p, q]) = self.arc else { return Some([TAU, TAU]) };
        let (o, a) = (xyz(self.c.axis_point), xyz(self.c.axis.vec()));
        let turn = |p: [f64; 3]| {
            let to = Vec2::new(affine::distance_along(o, view.x, p), affine::distance_along(o, view.y, p));
            affine::counterclockwise_sweep(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), to)
        };
        let [start, end] = if affine::distance_along([0.0; 3], view.a, a) > 0.0 { [turn(p)?, turn(q)?] } else { [turn(q)?, turn(p)?] };
        let sweep = (end - start).rem_euclid(TAU);
        let past = (face * FRAC_PI_2 - start).rem_euclid(TAU);
        let slack = self.slack(zone);
        let [back, on] = if past <= sweep + slack {
            [past.min(sweep), (sweep - past).max(0.0)]
        } else if past >= TAU - slack {
            [0.0, sweep]
        } else {
            return None;
        };
        Some(if face > 0.0 { [on, back] } else { [back, on] })
    }

    /// The span of the round along the line through `o` along `a`, its start moved along `a` to
    /// `o`'s level, and how far (mm) its axis leans to `a`.
    fn along(&self, o: [f64; 3], a: [f64; 3]) -> Result<([f64; 2], [f64; 3], f64)> {
        let (p, b) = (xyz(self.c.axis_point), xyz(self.c.axis.vec()));
        let [(along0, end0), (along1, end1)] = [self.c.start, self.c.end].map(|t| {
            let end = affine::parallelogram_point(p, b, o, t, 0.0);
            let along = affine::distance_along(o, a, end);
            (along, affine::parallelogram_point(end, a, o, -along, 0.0))
        });
        Ok(([along0.min(along1), along0.max(along1)], end0, distance(end0, end1)?))
    }

    /// How far `p` lies from the round's axis.
    fn off_axis(&self, p: [f64; 3]) -> f64 {
        let (o, a) = (xyz(self.c.axis_point), xyz(self.c.axis.vec()));
        let foot = affine::parallelogram_point(p, a, o, -affine::distance_along(o, a, p), 0.0);
        distance(foot, o).unwrap_or(f64::INFINITY)
    }

    /// The way out of an arc's end, the end turned most towards `toward`: square to the flat wall
    /// that carries on there.
    fn end_toward(&self, toward: [f64; 3]) -> Option<[f64; 3]> {
        let (o, a) = (xyz(self.c.axis_point), xyz(self.c.axis.vec()));
        let outs = self.arc?.map(|p| {
            let foot = affine::parallelogram_point(o, a, o, affine::distance_along(o, a, p), 0.0);
            affine::parallelogram_point(p, foot, o, -1.0, 0.0)
        });
        let along = |v: &[f64; 3]| affine::distance_along([0.0; 3], toward, *v);
        outs.into_iter().max_by(|v, w| along(v).total_cmp(&along(w)))
    }

    /// The round of the same part that faces the other part (`face`, as for [`Round::covers`]) at
    /// the same level and turns to the side `s`: itself where it turns both ways, else the
    /// nearest one on that side (a box section's corner across).
    fn mate(&self, view: &View, face: f64, s: f64, zone: f64) -> Result<Round<'a>> {
        let (o, a) = (xyz(self.c.axis_point), xyz(self.c.axis.vec()));
        let turns = |r: &Round<'a>| r.covers(view, face, zone).is_some_and(|c| c[usize::from(s > 0.0)] > r.slack(zone));
        if turns(self) {
            return Ok(self.clone());
        }
        let across = |r: &Round<'a>| s * affine::distance_along(view.origin, view.x, xyz(r.c.axis_point));
        let level = |r: &Round<'a>| face * affine::distance_along(view.origin, view.y, xyz(r.c.axis_point)) + r.c.radius;
        let beside = |r: &Round<'a>| {
            r.along(o, a).is_ok_and(|([from, to], _, off)| {
                off <= zone * ALLOWANCE && to.min(self.c.end) - from.max(self.c.start) > zone
            })
        };
        rounds_of(self.body)
            .into_iter()
            .filter(|r| r.face != self.face && beside(r) && turns(r) && across(r) > across(self))
            .filter(|r| (level(r) - level(self)).abs() <= zone * ALLOWANCE)
            .min_by(|p, q| across(p).total_cmp(&across(q)))
            .ok_or(FlareRefusal::NoOther)
    }
}

/// The side of `view` (+1 or −1) a round that turns `covers` to either side is welded on: the
/// one it turns to, of both the one asked.
fn side(round: &Round<'_>, covers: [f64; 2], toward: Toward, view: &View, zone: f64) -> Result<f64> {
    let [minus, plus] = covers.map(|c| c > round.slack(zone));
    match (toward, minus, plus) {
        (_, false, false) => Err(FlareRefusal::NotRound),
        (Toward::Out(d), ..) => {
            let s = if affine::distance_along([0.0; 3], view.x, d) > 0.0 { 1.0 } else { -1.0 };
            if (s > 0.0 && plus) || (s < 0.0 && minus) { Ok(s) } else { Err(FlareRefusal::NotRound) }
        }
        (Toward::Pick(p), true, true) => side_of(affine::distance_along(view.origin, view.x, p), zone),
        (Toward::Pick(_), true, false) => Ok(-1.0),
        (Toward::Pick(_), false, true) => Ok(1.0),
    }
}

/// A round's wall in the section: from a quarter turn behind where it faces the other part (`face`,
/// as for [`Round::covers`]; the walls may come nearest a little past the round's end) to as far as
/// it turns to the side `s`; a whole bar's whole circle.
fn wall(center: Vec2, radius: f64, face: f64, s: f64, cover: f64) -> Seg2 {
    if cover >= TAU {
        return Seg2::Arc { center, radius, start: 0.0, sweep: TAU };
    }
    let turn = -face * s;
    Seg2::Arc { center, radius, start: (face - turn) * FRAC_PI_2, sweep: turn * (FRAC_PI_2 + cover.min(PI)) }
}

/// A round lying on a plate.
struct Lying<'a> {
    round: Round<'a>,
    /// From the plate's face under the round's lowest line at its start.
    view: View,
    s: f64,
    /// How far the round turns up from the plate on that side.
    cover: f64,
    gap: f64,
    length: f64,
}

/// `round` read lying on the plate's face through `q` with the normal `n`.
fn lying<'a>(round: &Round<'a>, q: [f64; 3], n: [f64; 3], toward: Toward, zone: f64) -> Result<Lying<'a>> {
    let c = &round.c;
    let (o, a, r) = (xyz(c.axis_point), xyz(c.axis.vec()), c.radius);
    // the axis at the rod's two ends, each its radius above the plate's face, plus the gap where
    // the rod stands off it (pg2, 14 Dec: the weld tool refuses past the standard's gap): the
    // same at both ends, and never into the plate
    let ends = [c.start, c.end].map(|t| affine::parallelogram_point(o, a, o, t, 0.0));
    let [h0, h1] = ends.map(|p| affine::distance_along(q, n, p) - r);
    let allowance = zone * ALLOWANCE;
    let off = (h0 - h1).abs().max(-h0.min(h1));
    if off > allowance {
        return Err(FlareRefusal::NotLyingOn { off });
    }
    let gap = if h0.max(h1) > allowance { h0.max(h1) } else { 0.0 };
    // the section at the rod's start: its origin on the plate's face under the rod's lowest
    // line, y the plate's normal, x = y × a across the plate, its normal along the rod
    let origin = affine::parallelogram_point(ends[0], n, o, -(r + gap), 0.0);
    let [x, y] = affine::frame_axes(a, n)?;
    let view = View { origin, a, x, y };
    let covers = round.covers(&view, -1.0, zone).ok_or(FlareRefusal::NotRound)?;
    let s = side(round, covers, toward, &view, zone)?;
    Ok(Lying { round: round.clone(), view, s, cover: covers[usize::from(s > 0.0)], gap, length: c.end - c.start })
}

/// Two rounds side by side.
struct Pair<'a> {
    rounds: [Round<'a>; 2],
    /// From the first round's axis where the length they share starts, `y` towards the second.
    view: View,
    /// The second round's axis in the view.
    far: Vec2,
    s: f64,
    /// How far each turns to that side from where it faces the other.
    cover: [f64; 2],
    /// Whether they come nearest on the line between their axes; else a flat wall that carries
    /// on from one of them faces the other.
    centred: bool,
    gap: f64,
    length: f64,
}

/// `first` and `second` read side by side.
fn side_by_side<'a>(first: &Round<'a>, second: &Round<'a>, toward: [Toward; 2], zone: f64) -> Result<Pair<'a>> {
    let allowance = zone * ALLOWANCE;
    let (o, a, r) = (xyz(first.c.axis_point), xyz(first.c.axis.vec()), first.c.radius);
    let rb = second.c.radius;
    // `foot`: the second axis moved along the first one to its origin's level
    let ([along0, along1], foot, off) = second.along(o, a)?;
    let (from, to) = (first.c.start.max(along0), first.c.end.min(along1));
    if off > allowance || to - from <= zone {
        return Err(FlareRefusal::NotSideBySide { off });
    }
    let apart = distance(o, foot)?;
    if apart - r - rb < -allowance {
        return Err(FlareRefusal::Overlap { by: r + rb - apart });
    }
    // the section at the shared length's start: the first axis at its origin, y towards the
    // second one, x = y × a, its normal along the rods
    let origin = affine::parallelogram_point(o, a, o, from, 0.0);
    let read = |towards: [f64; 3]| -> Result<(View, [Option<[f64; 2]>; 2])> {
        let [x, y] = affine::frame_axes(a, towards)?;
        let view = View { origin, a, x, y };
        let covers = [first.covers(&view, 1.0, zone), second.covers(&view, -1.0, zone)];
        Ok((view, covers))
    };
    let between = affine::parallelogram_point(foot, o, o, -1.0, 0.0);
    let back = |v: [f64; 3]| affine::parallelogram_point([0.0; 3], v, v, -1.0, 0.0);
    let (mut view, mut covers) = read(between)?;
    let centred = covers.iter().all(Option::is_some);
    if !centred {
        // a corner whose round ends before the line between the axes: its flat wall faces the
        // other part
        let out = if covers[0].is_none() { first.end_toward(between) } else { second.end_toward(back(between)).map(back) };
        (view, covers) = read(out.ok_or(FlareRefusal::NotRound)?)?;
    }
    let [Some(near), Some(far)] = covers else { return Err(FlareRefusal::NotRound) };
    let s = side(first, near, toward[0], &view, zone)?;
    if side(second, far, toward[1], &view, zone)? != s {
        return Err(FlareRefusal::SideUnclear);
    }
    let k = usize::from(s > 0.0);
    let cover = [near[k], far[k]];
    let (across, up) =
        if centred { (0.0, apart) } else { (affine::distance_along(origin, view.x, foot), affine::distance_along(origin, view.y, foot)) };
    let gap = up - r - rb;
    if gap < -allowance {
        return Err(FlareRefusal::Overlap { by: -gap });
    }
    let rounds = [first.clone(), second.clone()];
    Ok(Pair { rounds, view, far: Vec2::new(across, up), s, cover, centred, gap, length: to - from })
}

/// Each round of the first part read beside each of the second.
fn pairs<'a>(rounds: &[Vec<Round<'a>>; 2], toward: [Toward; 2], zone: f64) -> Vec<Result<Pair<'a>>> {
    rounds[0].iter().flat_map(|p| rounds[1].iter().map(move |q| side_by_side(p, q, toward, zone))).collect()
}

impl Pair<'_> {
    /// The channel between the two filled, its gap not told.
    fn bead(&self, options: &FillOptions, zone: f64) -> Result<FlareBead> {
        let s = self.s;
        // in the section the first rod is the circle about (0, 0), the second about `far`;
        // looking out along `up` the second is on the left on the side x > 0, the first on the other
        let near = wall(Vec2::new(0.0, 0.0), self.rounds[0].c.radius, 1.0, s, self.cover[0]);
        let far = wall(self.far, self.rounds[1].c.radius, -1.0, s, self.cover[1]);
        let walls = if s > 0.0 { [&far, &near] } else { [&near, &far] };
        let (frame, up) = (self.view.frame(), Vec2::new(s, 0.0));
        if self.centred {
            return flare_bead(&frame, self.length, walls, up, options);
        }
        let bridge = bridged(walls, up)?;
        // each round from its toe to where it faces the other part
        let down = |chain: &[Seg2], face: f64| match chain.first() {
            Some(&Seg2::Arc { center, radius, start, .. }) => {
                let turn = face * s;
                let sweep = ((face * FRAC_PI_2 - start) * turn).rem_euclid(TAU);
                if sweep < PI { Ok(Seg2::Arc { center, radius, start, sweep: turn * sweep }) } else { Err(FlareRefusal::NotRound) }
            }
            _ => Err(FlareRefusal::NotRound),
        };
        let ([near, far], [near_toe, far_toe]) = if s > 0.0 {
            ([down(&bridge.right, 1.0)?, down(&bridge.left, -1.0)?], [bridge.toes[1], bridge.toes[0]])
        } else {
            ([down(&bridge.left, 1.0)?, down(&bridge.right, -1.0)?], bridge.toes)
        };
        let ends = [affine::segment_point(&near, 1.0), affine::segment_point(&far, 1.0)];
        // one round wholly above the other: they do not face each other
        if s * ends[0].x >= s * far_toe.x || s * ends[1].x >= s * near_toe.x {
            return Err(FlareRefusal::NotRound);
        }
        // the round that ends higher carries on down its part's flat wall to the other's end
        let (short, deep) = if s * ends[0].x > s * ends[1].x { (0, 1) } else { (1, 0) };
        let beside = affine::parallelogram_point(self.view.origin, self.view.x, self.view.y, ends[deep].x, ends[short].y);
        let middle = affine::parallelogram_point(beside, self.view.a, self.view.a, self.length / 2.0, 0.0);
        if self.rounds[short].body.face_within(Vec3::from(middle), zone * ALLOWANCE)?.is_none() {
            return Err(FlareRefusal::NotRound);
        }
        let root = if self.gap > zone { Vec2::new(ends[deep].x, ends[short].y) } else { ends[deep] };
        let mut chains = [vec![near], vec![far]];
        chains[short].push(Seg2::Line { a: ends[short], b: root });
        let [near, far] = &chains;
        let sides = if s > 0.0 { [far.as_slice(), near.as_slice()] } else { [near.as_slice(), far.as_slice()] };
        filled(&frame, self.length, sides, bridge.toes, up, options, walls)
    }
}

/// Of what was `found`, each with two distances, the one of the least first distance, then second.
fn nearest<T>(found: impl Iterator<Item = (f64, f64, T)>) -> Option<T> {
    found.min_by(|p, q| p.0.total_cmp(&q.0).then(p.1.total_cmp(&q.1))).map(|f| f.2)
}

/// The rounds `at` lies on, `what` naming the part in a refusal: of the faces within `zone` of it (a
/// point on a rim is also on the end).
fn rounds_at<'a>(body: &'a Body, at: [f64; 3], zone: f64, what: &'static str) -> Result<Vec<Round<'a>>> {
    let faces = body.faces_within(Vec3::from(at), zone)?;
    if faces.is_empty() {
        return Err(FlareRefusal::NoFace(what));
    }
    Ok(faces.iter().filter_map(|&(face, _)| round_of(body, face)).collect())
}

/// The rounds of the faces `at` lies on and of the faces beside them.
fn rounds_beside(body: &Body, at: [f64; 3], zone: f64) -> Result<Vec<Round<'_>>> {
    let picked: Vec<usize> = body.faces_within(Vec3::from(at), zone)?.iter().map(|&(face, _)| face).collect();
    let mut faces: Vec<usize> = picked.iter().flat_map(|&f| face_neighbours(body, f)).chain(picked.iter().copied()).collect();
    faces.sort_unstable();
    faces.dedup();
    Ok(faces.into_iter().filter_map(|face| round_of(body, face)).collect())
}

/// Every round of `body`.
fn rounds_of(body: &Body) -> Vec<Round<'_>> {
    (0..body.face_count()).filter_map(|face| round_of(body, face)).collect()
}

/// Face `face` as a round: a cylinder with the material inside, bounded only by two rims and
/// straight edges running from one rim to the other. The rims go all the way round (their edges at
/// each end spanning a full turn), or are one arc each, as long as the other (a rounded corner, a
/// bend, half a bar). A bar with a notch, pocket or hole in its side (edges between the rims) is
/// not one.
fn round_of(body: &Body, face: usize) -> Option<Round<'_>> {
    if !matches!(face_surface(body, face), Some(FaceSurface::Cylinder { .. })) {
        return None;
    }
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
    let mut rims = Vec::new();
    for e in face_edge_indices(body, face) {
        if let Some(rim) = edge_circle(body, e) {
            turned[at_end(rim.center)?] += rim.angle;
            rims.push(rim);
            continue;
        }
        // a seam or a side: a straight edge from one rim to the other
        let curve = body.edge_curve(e)?;
        let [t0, t1] = curve.interval();
        let ends = [at_end(curve.point(t0)?)?, at_end(curve.point(t1)?)?];
        if !matches!(curve.kind(), EdgeCurveKind::Line) || ends[0] == ends[1] {
            return None;
        }
    }
    if turned.iter().all(|t| *t >= TAU * (1.0 - 1e-9)) {
        return Some(Round { body, face, c, arc: None });
    }
    let [rim, _] = rims[..] else { return None };
    if (turned[0] - turned[1]).abs() > TAU * 1e-9 {
        return None;
    }
    // (an edge runs counter-clockwise about its own circle's axis)
    let [start, end] = [xyz(rim.start), xyz(rim.end)];
    let arc = if affine::distance_along([0.0; 3], a, xyz(rim.axis.vec())) > 0.0 { [start, end] } else { [end, start] };
    Some(Round { body, face, c, arc: Some(arc) })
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
    let text = match why {
        FillFailure::ConcaveFaceCrossesWall { .. } | FillFailure::ConcaveFaceTooDeep { .. } => "a concave face that deep cuts into the parts",
        FillFailure::ConvexFaceTooHigh { .. } => "a convex face that high is more than half a circle over the groove",
        FillFailure::FaceTooShallow { .. } => "a curved face that shallow cannot be drawn",
        FillFailure::NoTouchingLine => "no line touches both parts from the side picked",
        _ => "that face does not fit this groove",
    };
    match fit.filter(|f| *f >= 0.01) {
        Some(fit) => format!("the flare groove cannot be filled as asked: {text}; {fit:.2} mm builds"),
        None => format!("the flare groove cannot be filled as asked: {text}"),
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

    /// A bar 80 long along x from x = 10, its section the rectangle from `lo` to `hi` (y, z) with
    /// corners rounded to `r`: a box section's outside.
    fn rounded_bar(lo: [f64; 2], hi: [f64; 2], r: f64) -> Body {
        along_x(rounded(lo, hi, r))
    }

    /// The outline of the rectangle from `lo` to `hi`, its corners rounded to `r`.
    fn rounded(lo: [f64; 2], hi: [f64; 2], r: f64) -> Vec<Seg2> {
        let quarter = std::f64::consts::FRAC_PI_2;
        let arcs = [(hi[0] - r, lo[1] + r, -1.0), (hi[0] - r, hi[1] - r, 0.0), (lo[0] + r, hi[1] - r, 1.0), (lo[0] + r, lo[1] + r, 2.0)]
            .map(|(y, z, k)| Seg2::Arc { center: Vec2::new(y, z), radius: r, start: k * quarter, sweep: quarter });
        let point = affine::segment_point;
        (0..4).flat_map(|i| [arcs[i], Seg2::Line { a: point(&arcs[i], 1.0), b: point(&arcs[(i + 1) % 4], 0.0) }]).collect()
    }

    /// The section `segs` (x the world's y, y its z) swept along x from 10 to 90.
    fn along_x(segs: Vec<Seg2>) -> Body {
        let plane = Plane { origin: Vec3::new(10.0, 0.0, 0.0), x: Vec3::new(0.0, 1.0, 0.0), y: Vec3::new(0.0, 0.0, 1.0) };
        extrude_planar_regions(&plane, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.0, 80.0).unwrap()
    }

    /// The part of a round's square a flare leaves to fill: r² less the quarter disc.
    fn corner(r: f64) -> f64 {
        r * r * (1.0 - std::f64::consts::FRAC_PI_4)
    }

    /// W420 (B17-4, B21-5, B30-2): a 40 × 40 box section with corners r 6 lying on a plate gets the
    /// flare-bevel at the corner picked, 6² (1 − π/4) along its 80; the side wall or the upper corner
    /// picked means the corner below it, and the other side is the corner across.
    #[test]
    fn a_box_sections_rounded_corner_on_a_plate_gets_the_flare_bevel() {
        let (tube, (_, plate)) = (rounded_bar([12.0, 10.0], [52.0, 50.0], 6.0), rod_and_plate(0.0, 60.0));
        let d = 6.0 * std::f64::consts::FRAC_1_SQRT_2;
        for (at, other, ys) in [
            ([50.0, 46.0 + d, 16.0 - d], false, [46.0, 52.0]),
            ([50.0, 52.0, 30.0], false, [46.0, 52.0]),
            ([50.0, 46.0 + d, 44.0 + d], false, [46.0, 52.0]),
            ([50.0, 46.0 + d, 16.0 - d], true, [12.0, 18.0]),
        ] {
            let bead = rod_on_plate(&tube, at, &plate, ON_PLATE, &FLUSH, other).unwrap_or_else(|e| panic!("{at:?}: {e}"));
            close(bead.body.volume_at(1e-9).unwrap(), corner(6.0) * 80.0, "volume");
            let b = bead.body.exact_bounds().unwrap();
            assert!((b.min.y - ys[0]).abs() < 1e-6 && (b.max.y - ys[1]).abs() < 1e-6, "{at:?}: {b:?}");
            assert!((b.min.z - 10.0).abs() < 1e-6 && (b.max.z - 16.0).abs() < 1e-6, "{at:?}: {b:?}");
        }
    }

    /// B21-U2: blended toes on a flare-bevel, face 1 high, run out 1 past each toe. The face is the circle R 3.625
    /// (rod r 5) or 5 (corner r 6) through the toes; each run-out the circle tangent to it and to the
    /// plate or the round at its end. Section areas integrated from those circles, apart from the builder:
    /// 9.115811 mm² beside the rod; 12.114477 beside the corner, where the bead stops at the tube's flat
    /// side wall (12.123855 if it ran on into it along the round). Plain toes at 1 high are less.
    #[test]
    fn blended_toes_run_out_over_the_plate_and_the_round_w422() {
        let blended = FillOptions { run_out: Some(1.0), face: Contour::Convex { height: 1.0 }, ..FLUSH };
        let (rod, plate) = rod_and_plate(0.0, 60.0);
        let tube = rounded_bar([12.0, 10.0], [52.0, 50.0], 6.0);
        for (what, round, at, area, out) in [("rod", &rod, PLUS_Y, 9.115811, 35.0), ("box section", &tube, [50.0, 52.0, 30.0], 12.114477, 52.0)] {
            let bead = rod_on_plate(round, at, &plate, ON_PLATE, &blended, false).unwrap_or_else(|e| panic!("{what}: {e}"));
            let got = bead.body.volume_at(1e-9).unwrap();
            assert!((got - area * 80.0).abs() <= 1e-5 * got, "{what}: {got} against {}", area * 80.0);
            let b = bead.body.exact_bounds().unwrap();
            assert!((b.max.y - out - 1.0).abs() < 1e-6 && (b.min.z - 10.0).abs() < 1e-6, "{what}: {b:?}");
        }
    }

    /// W420 (B9-11, B37-15): a 2 mm sheet bent 30° over an outside radius of 5, its flange on the plate:
    /// the bead fills under the round to where it ends, 5 sin 30° = 2.5 out and 5 (1 − cos 30°) up:
    /// r² (sin θ − (θ + sin θ cos θ) / 2) = 0.5424 mm² along the 80. The sheet has no round on the
    /// other side.
    #[test]
    fn a_sheets_bend_of_30_degrees_is_filled_to_where_its_round_ends() {
        let (_, plate) = rod_and_plate(0.0, 60.0);
        let (turn, cos) = (std::f64::consts::FRAC_PI_6, 3.0f64.sqrt() / 2.0);
        let center = Vec2::new(30.0, 15.0);
        let outer = Seg2::Arc { center, radius: 5.0, start: -std::f64::consts::FRAC_PI_2, sweep: turn };
        let inner = Seg2::Arc { center, radius: 3.0, start: -std::f64::consts::FRAC_PI_2 + turn, sweep: -turn };
        let point = affine::segment_point;
        let up = |p: Vec2| Vec2::new(p.x + 20.0 * cos, p.y + 10.0);
        let corners = [Vec2::new(10.0, 10.0), point(&outer, 0.0), point(&outer, 1.0), point(&inner, 0.0), point(&inner, 1.0), Vec2::new(10.0, 12.0)];
        let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
        let sheet = along_x(vec![
            line(corners[0], corners[1]),
            outer,
            line(corners[2], up(corners[2])),
            line(up(corners[2]), up(corners[3])),
            line(up(corners[3]), corners[3]),
            inner,
            line(corners[4], corners[5]),
            line(corners[5], corners[0]),
        ]);
        let middle = point(&outer, 0.5);
        let at = [50.0, middle.x, middle.y];
        let bead = rod_on_plate(&sheet, at, &plate, ON_PLATE, &FLUSH, false).unwrap();
        close(bead.body.volume_at(1e-9).unwrap(), 25.0 * (0.5 - (turn + 0.5 * cos) / 2.0) * 80.0, "volume");
        let b = bead.body.exact_bounds().unwrap();
        assert!((b.min.y - 30.0).abs() < 1e-6 && (b.max.y - 32.5).abs() < 1e-6 && (b.max.z - (15.0 - 5.0 * cos)).abs() < 1e-6, "{b:?}");
        assert_eq!(rod_on_plate(&sheet, at, &plate, ON_PLATE, &FLUSH, true).unwrap_err(), FlareRefusal::NoOther);
    }

    /// W420 (B17-4, B5-12): two 40 × 40 box sections side by side, tops level at z = 0, get the flare-V
    /// between their upper corners, picked on the rounds or on the tops, and the lower ones for the
    /// other side: both corners' r² (1 − π/4), of r 6 and 6, and of r 8 beside r 4, where the
    /// second box's flat wall closes the channel from 4 to 8 deep.
    #[test]
    fn two_box_sections_side_by_side_get_the_flare_v_between_their_rounded_corners() {
        for (r, q) in [(6.0, 6.0), (8.0, 4.0), (4.0, 8.0)] {
            let tubes = [rounded_bar([-40.0, -40.0], [0.0, 0.0], r), rounded_bar([0.0, -40.0], [40.0, 0.0], q)];
            let up = |r: f64| r * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
            let rounds = [[50.0, -up(r), -up(r)], [50.0, up(q), -up(q)]];
            let tops = [[50.0, -20.0, 0.0], [50.0, 20.0, 0.0]];
            let deep = f64::max(r, q);
            for (at, other, zs) in [(rounds, false, [-deep, 0.0]), (tops, false, [-deep, 0.0]), (rounds, true, [-40.0, deep - 40.0])] {
                let v = rounds_side_by_side([&tubes[0], &tubes[1]], at, &FLUSH, other).unwrap_or_else(|e| panic!("r {r}, {q}, {at:?}: {e}"));
                assert!(v.gap.abs() < 1e-9 && (v.radii[0] - r).abs() < 1e-9 && (v.radii[1] - q).abs() < 1e-9, "{:?}, gap {}", v.radii, v.gap);
                close(v.bead.body.volume_at(1e-9).unwrap(), (corner(r) + corner(q)) * 80.0, "volume");
                let b = v.bead.body.exact_bounds().unwrap();
                assert!((b.min.z - zs[0]).abs() < 1e-6 && (b.max.z - zs[1]).abs() < 1e-6, "r {r}, {q}: {b:?}");
                assert!((b.min.y + r).abs() < 1e-6 && (b.max.y - q).abs() < 1e-6, "r {r}, {q}: {b:?}");
            }
        }
    }

    /// W421 (B19-5, B21-6): a rod from x = 10 to 90 on a plate that ends at x = 60 is welded over the 50 they
    /// share; across a plate with a channel 20 wide milled in its top (x 30 to 50), on either side of it:
    /// 20 and 40 long.
    #[test]
    fn a_rod_longer_than_its_plate_is_welded_where_the_plate_lies_under_it() {
        let (rod, plate) = rod_and_plate(0.0, 60.0);
        let short = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(60.0, 60.0, 10.0)).unwrap();
        let channel = box_solid(Vec3::new(30.0, -1.0, 5.0), Vec3::new(50.0, 61.0, 11.0)).unwrap();
        let milled = boolean(&plate, &channel, BoolOp::Cut).unwrap().unwrap();
        for (plate, at, want) in [(&short, ON_PLATE, vec![[10.0, 60.0]]), (&milled, [70.0, 10.0, 10.0], vec![[10.0, 30.0], [50.0, 90.0]])] {
            for side in [PLUS_Y, MINUS_Y] {
                let bead = rod_on_plate(&rod, side, plate, at, &FLUSH, false).unwrap();
                let beads: Vec<&FlareBead> = std::iter::once(&bead).chain(&bead.more).collect();
                assert_eq!(beads.len(), want.len());
                for (bead, [from, to]) in beads.into_iter().zip(&want) {
                    let (got, volume) = (bead.body.volume_at(1e-9).unwrap(), corner(5.0) * (to - from));
                    assert!((got - volume).abs() <= 1e-4 * volume, "{got} against {volume}");
                    let b = bead.body.exact_bounds().unwrap();
                    assert!((b.min.x - from).abs() < 1e-4 && (b.max.x - to).abs() < 1e-4, "{b:?}");
                }
            }
        }
    }

    /// W421 (B17-8): a 60 x 60 x 4 branch (corners r 8) standing on a run as wide, r 8: its wall, 4 thick, ends
    /// over the run's round from 4 to 8 out from the round's top line. Along the straight 44 of the wall the
    /// bead fills under that end, 8 (8 - 4) less the round's part ∫ √(64 - u²) du from 4 to 8, open at its root by
    /// 8 - √48 = 1.07. Picked on the run's round and the branch's end or its side wall; the other side across.
    #[test]
    fn a_branch_as_wide_as_its_run_gets_the_flare_bevel_under_its_wall() {
        let run = rounded_bar([-30.0, 0.0], [30.0, 60.0], 8.0);
        let upright = |half: f64, r: f64, from: f64, to: f64| {
            let plane = Plane { origin: Vec3::new(50.0, 0.0, 60.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
            let segs = rounded([-half, -half], [half, half], r);
            extrude_planar_regions(&plane, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], from, to).unwrap()
        };
        let branch = boolean(&upright(30.0, 8.0, 0.0, 80.0), &upright(26.0, 4.0, -1.0, 81.0), BoolOp::Cut).unwrap().unwrap();
        let d = 8.0 * std::f64::consts::FRAC_1_SQRT_2;
        let on_run = [50.0, 22.0 + d, 52.0 + d];
        let under = 32.0 * (PI / 2.0 - PI / 6.0) - 2.0 * 48.0f64.sqrt();
        for on_branch in [[50.0, 28.0, 60.0], [50.0, 30.0, 100.0]] {
            for (other, ys) in [(false, [26.0, 30.0]), (true, [-30.0, -26.0])] {
                let bead = round_and_flat([&branch, &run], [on_branch, on_run], &FLUSH, other).unwrap_or_else(|e| panic!("{on_branch:?}: {e}"));
                assert!(bead.more.is_empty(), "one bead");
                // (its two rounded corners, 8 each, lie past the bead)
                let bare = bead.open_end.map(|end| end.bare);
                assert!(bare.is_some_and(|bare| (bare - 16.0).abs() < 1e-3), "{bare:?}");
                assert!((bead.gap - (8.0 - 48.0f64.sqrt())).abs() < 1e-4, "{}", bead.gap);
                let (got, want) = (bead.body.volume_at(1e-9).unwrap(), (32.0 - under) * 44.0);
                assert!((got - want).abs() <= 1e-4 * want, "{got} against {want}");
                let b = bead.body.exact_bounds().unwrap();
                assert!((b.min.x - 28.0).abs() < 1e-4 && (b.max.x - 72.0).abs() < 1e-4, "{b:?}");
                assert!((b.min.y - ys[0]).abs() < 1e-4 && (b.max.y - ys[1]).abs() < 1e-4, "{b:?}");
                assert!((b.min.z - 52.0).abs() < 1e-4 && (b.max.z - 60.0).abs() < 1e-4, "{b:?}");
            }
        }
    }

    /// N4: a brace wider than its run, 60 wide with r 8. A tube 60.3 x 60.3 x 4, r 8: its wall lies over the round from 4.15
    /// out, so the bead is 8 (8 - 4.15) less the integral of sqrt(64 - u^2) from 4.15 to 8, 12.17871, flush with the run's side, along
    /// what is straight over that side, 2 (22.15 + sqrt(64 - 7.85^2)) = 47.38383. A solid square bar 80 wide: the whole channel,
    /// 64 - 16 pi = 13.73452, along all of its 80.
    #[test]
    fn a_brace_wider_than_its_run_gets_the_flare_bevel_flush_with_the_run_n4() {
        let run = rounded_bar([-30.0, 0.0], [30.0, 60.0], 8.0);
        let plane = Plane { origin: Vec3::new(50.0, 0.0, 60.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
        let upright = |segs: Vec<Seg2>, from: f64, to: f64| {
            extrude_planar_regions(&plane, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], from, to).unwrap()
        };
        let (outside, bore) = (rounded([-30.15; 2], [30.15; 2], 8.0), rounded([-26.15; 2], [26.15; 2], 4.0));
        let tube = boolean(&upright(outside, 0.0, 80.0), &upright(bore, -1.0, 81.0), BoolOp::Cut).unwrap().unwrap();
        let corners = [[-40.0, -40.0], [40.0, -40.0], [40.0, 40.0], [-40.0, 40.0]].map(|[x, y]| Vec2::new(x, y));
        let bar = upright(Loop2::polygon(&corners).segs, 0.0, 80.0);
        let d = 8.0 * std::f64::consts::FRAC_1_SQRT_2;
        for (what, brace, half, area, long) in [("tube", &tube, 30.15, 12.178_71, 47.383_83), ("bar", &bar, 40.0, 64.0 - 16.0 * PI, 80.0)] {
            for (other, ys) in [(false, [22.0, 30.0]), (true, [-30.0, -22.0])] {
                let bead = round_and_flat([brace, &run], [[50.0, half, 100.0], [50.0, 22.0 + d, 52.0 + d]], &FLUSH, other);
                let bead = bead.unwrap_or_else(|e| panic!("{what}, {other}: {e}"));
                let (got, want) = (bead.body.volume_at(1e-9).unwrap(), area * long);
                assert!((got - want).abs() <= 1e-4 * want, "{what}, {other}: {got} against {want}");
                let b = bead.body.exact_bounds().unwrap();
                assert!(b.min.y > ys[0] - 1e-3 && b.max.y < ys[1] + 1e-3 && (b.max.x - b.min.x - long).abs() < 1e-3, "{what}, {other}: {b:?}");
            }
        }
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
    /// plate edge slanting under the toe: the holes refuse the +y side, the slant ends its bead where the
    /// plate is whole (W421); the −y side, whose plate is whole, still builds; a whole plate thinner than the skin it is read with builds, and so does a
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
        let slant = [(10.0, 30.0), (22.0, 36.0), (0.0, 36.0), (0.0, 30.0)].map(|(x, y)| Vec2::new(x, y));
        let segs = (0..4).map(|i| Seg2::Line { a: slant[i], b: slant[(i + 1) % 4] }).collect();
        let below = Plane { origin: Vec3::new(0.0, 0.0, -1.0), x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0) };
        let cutter = extrude_planar_regions(&below, &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.0, 12.0).unwrap();
        let slanted = boolean(&plate, &cutter, BoolOp::Cut).unwrap().unwrap();
        let cut = rod_on_plate(&rod, PLUS_Y, &slanted, ON_PLATE, &FLUSH, false).unwrap();
        assert!(cut.more.is_empty() && (cut.body.exact_bounds().unwrap().min.x - 20.0).abs() < 1e-4, "from x = 20");
        assert!((cut.body.volume_at(1e-9).unwrap() - corner(5.0) * 70.0).abs() < 1e-2, "70 long");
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
