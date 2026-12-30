//! A fillet weld between two parts that do not quite touch (T198, T199, T52; Q135, jyviko on
//! #24180: planar fillets in crates/doc, the curved ones later on the foot blend). The joint is an
//! inside corner [`find_joints`](crate::weld_joints::find_joints) found between the parts: an edge
//! of one part on or near a planar face of the other. The weld is built on the real faces; the
//! parts are only read.
//!
//! The root gap is read from the joint (the larger of its two ends) and judged by the weld's
//! standard ([`crate::weld_tolerance`], AlexanderMech, 29 Nov):
//! - within the silent band (ISO 5817 row 3.2 at the weld's level; AWS D1.1 7.21.1's 2 mm, D1.3's t/2 on sheet):
//!   legs as asked, no notice;
//! - past it, up to the standard's limit (ISO 5817 level D; AWS's 5 mm): both legs grow by the
//!   whole gap, measured from where the faces' planes meet, the root left open (Q224 a), with a
//!   notice;
//! - past the limit: refused, naming the gap and how far to close it, and where along the joint it
//!   gets too wide when only one end is past it.
//!
//! An overlap (the edge inside the other part) builds on the outer faces, legs from where they
//! meet, with a notice past the silent band. A leg that runs off its face is refused, except
//! where its face ends across the joint's end (a mitred tube on a rounded tube's flat, a leaning
//! brace's flat side): the weld is trimmed along that end. Over an opening under its toe that leaves the
//! joint whole (a notch, a hole) the bead runs on at its size ([`direct::rests`]).
//!
//! | Rust                     | What it is                                   |
//! |--------------------------|----------------------------------------------|
//! | [`fillet_weld_between`]  | The weld                                     |
//! | [`fillet_weld_between_joints`] | The weld along several joints, one body, wrapped round the outside corners (T264) |
//! | [`FilletBetween`]        | What it gives: the body, the legs, notices   |
//! | [`FilletNotice`]         | What the user is told about a weld that built |
//! | [`FilletRefusal`]        | Why it is refused                            |
//!
//! # Not covered
//!
//! Planar faces and straight joints only (curved ones follow the foot blend, #22031, #22284).
//! The throat for the ISO limit is read off the legs at the corner's own angle. A gap that changes
//! along the joint gives one section, its legs grown by the largest gap (the notice names both
//! ends); where it grows past the standard's limit the bead stops there, in an ISO document at the
//! size asked. Along several joints, a corner is wrapped only where the part's corner edge lies square
//! to both beads (a box's corner, a tab's); a slanted one is left open. Spans are not built here.

use cad_geom::plate_layout::seg_distance;
use solidcraft_kernel::api::{FaceHit, Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::bead::End;
use solidcraft_kernel::{
    Body, BoolOp, Contour, FillFailure, FillOptions, KernelError, PathSeg, affine, boolean, datum, extrude_planar_regions, face_edge_indices,
    fill_channel, half_space, levels_along_direction, profiles, revolve_whole, union_all,
};

use crate::weld::WeldSettings;
use crate::weld_build::plate_edge;
use crate::weld_build::{GAP_SLACK, TOUCH, direct, fillet_size, grows, in_halves, thick_beside, throat_per_leg};
use crate::weld_fillet::{FilletFace, FilletNotice as CrownNotice, FilletSize, crown_told};
use crate::weld_float::{FloatRefusal, FloatRun, FloatSection};
use crate::weld_groove::{ALLOWANCE, MARK_HEIGHT};
use crate::weld_joints::{FoundJoint, JointKind, PartFace};
use crate::weld_tolerance::{Band, Deviation, Family, Joint, Level, Sizes};

/// What [`fillet_weld_between`] tells the user about a weld that built (Q135).
#[derive(Debug, Clone, PartialEq, thiserror::Error, serde::Serialize, serde::Deserialize)]
pub enum FilletNotice {
    /// The parts stand `largest` apart (`smallest` at the joint's other end), past the silent band
    /// `band` of `standard`: both legs grew from `asked` to `legs`.
    #[error("the parts stand up to {largest:.2} mm apart, past the {band:.2} mm {standard} allows: the legs grow from {asked:.2} to {legs:.2} mm")]
    Gap {
        smallest: f64,
        largest: f64,
        band: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        standard: crate::weld_build::Fixed,
        asked: f64,
        legs: f64,
    },
    /// One part reaches `by` into the other at the joint, past the silent band: the weld stands
    /// on the outer faces, its legs from where they meet.
    #[error("one part reaches {by:.2} mm into the other: welded on the outer faces")]
    Overlap { by: f64 },
    /// A part is cut away under a leg (a notch, a cut-out) over `cut` of the joint: the bead is
    /// built on the rest, `kept` long in all (WW6).
    #[error("a part is cut away under the bead over {cut:.1} mm of the joint: built on the rest, {kept:.1} mm")]
    CutAway { cut: f64, kept: f64 },
    /// The gap grows along the joint (`length`) to `gap`, past the limit `limit` of `standard`: the bead stops
    /// there and leaves `bare` of it without one. `kept`: at the size asked, not grown by the gap.
    #[error(
        "{bare:.1} mm of the joint's {length:.1} mm carries no bead: the gap grows there to {gap:.2} mm, \
         past the {limit:.2} mm {standard} allows"
    )]
    StopsAtLimit {
        bare: f64,
        length: f64,
        gap: f64,
        limit: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        standard: crate::weld_build::Fixed,
        kept: bool,
    },
    /// A joint's gap `gap`, past the silent band `band` of `standard`, asks for legs of `asked`, but its bead runs
    /// round a corner into one that stops at the limit and keeps the size asked: it has that one's `legs`.
    #[error(
        "the parts stand up to {gap:.2} mm apart along one joint, past the {band:.2} mm {standard} allows: legs of {asked:.2} mm, but laid with \
         {legs:.2} mm as its bead runs round a corner into one that stops"
    )]
    SizeHeld {
        gap: f64,
        band: f64,
        #[serde(deserialize_with = "crate::weld_build::read_fixed")]
        standard: crate::weld_build::Fixed,
        asked: f64,
        legs: f64,
    },
    /// A half's own face, too high or too deep for its half, is laid as far as it fits, in these words.
    #[error("{0}")]
    HalfLowered(String),
}

/// Why [`fillet_weld_between`] refuses.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FilletRefusal {
    /// Input it cannot take: not an inside corner, legs that are not a size, faces that are not
    /// planes, parts that are not the joint's.
    #[error("{0}")]
    Invalid(&'static str),
    /// The gap `gap` is past the standard's limit `limit` (`standard`).
    #[error("gap {gap:.2} mm is past {standard} ({limit:.2}): close it by {by:.2} mm", by = .gap - .limit)]
    GapPastStandard { gap: f64, limit: f64, standard: &'static str },
    /// The gap grows along the weld (`length`) from `smallest` to `gap`, and is past the standard's
    /// limit from `within` on, measured from the end where the parts are closest (B14-9): too near that
    /// end for a bead.
    #[error(
        "the gap grows from {smallest:.2} to {gap:.2} mm along the weld, past {standard} ({limit:.2}) from {within:.1} mm on \
         (of {length:.1} mm, from the end where the parts are closest): close it by {by:.2} mm, or end the weld there (From/To)",
        by = .gap - .limit
    )]
    GapGrowsPast { smallest: f64, gap: f64, limit: f64, standard: &'static str, within: f64, length: f64 },
    /// A leg `legs` long (`part`: 0 along the face the edge lies on, 1 up the rising face) ends
    /// off its face; `fits`, where that face reaches far enough, the largest equal legs as asked
    /// that end on it ([`crate::weld_fillet::aws_edge_leg`]).
    #[error("the fillet's leg {legs:.2} mm runs past the end of {}{}", leg_face(*.part), fits_words(*.fits))]
    LegPastFace { part: usize, legs: f64, fits: Option<f64> },
    /// The face the fill cannot take, with the size that builds.
    #[error("the weld's face cannot be built: {why:?}")]
    Fill { why: FillFailure, fit: Option<f64> },
    /// The kernel's failure.
    #[error(transparent)]
    Kernel(#[from] KernelError),
}

type Result<T> = std::result::Result<T, FilletRefusal>;

/// The face a leg of [`FilletRefusal::LegPastFace`] lies on, in words.
fn leg_face(part: usize) -> &'static str {
    if part == 0 { "the face the joint's edge lies against" } else { "the face rising from the joint" }
}

/// What to do about it: the legs that fit, or, where none do, as over a hole, to pick beside it.
fn fits_words(fits: Option<f64>) -> String {
    match fits {
        Some(f) => format!(": legs up to {f:.2} mm fit"),
        None => ": if there is a hole or a cut-out at the pick, pick the joint beside it".to_owned(),
    }
}

/// A fillet weld between two parts.
#[derive(Debug)]
pub struct FilletBetween {
    /// The weld, a body of its own.
    pub body: Body,
    /// The legs it was built with (the legs asked, grown by the gap past the silent band), the
    /// longer of two unequal ones.
    pub legs: f64,
    /// What the user is told.
    pub notices: Vec<FilletNotice>,
    /// What is told of a convex face as on parts that touch (W376), and of a throat the gap takes from (W641), each with the
    /// place of its joint in the ones given.
    pub crown: Vec<(usize, CrownNotice)>,
}

/// The fillet weld of `legs` (equal legs, mm) in `joint`, an inside corner found between `parts`
/// (the parts as passed to [`find_joints`](crate::weld_joints::find_joints)), its face as
/// `options` asks (flat, convex or concave). The root gap and an overlap are judged by `settings`'
/// standard at `level` (see the module's docs). Nothing writes to a part.
///
/// # Errors
/// [`FilletRefusal::Invalid`], [`FilletRefusal::GapPastStandard`], [`FilletRefusal::LegPastFace`],
/// [`FilletRefusal::Fill`]; the kernel's failures.
pub fn fillet_weld_between(
    parts: [&Body; 2],
    joint: &FoundJoint,
    legs: f64,
    options: &FillOptions,
    settings: &WeldSettings,
    level: Level,
) -> Result<FilletBetween> {
    fillet_weld_between_shaped(parts, joint, [legs; 2], options, None, settings, level, [End::Square; 2])
}

/// [`fillet_weld_between`] with a leg of its own on each of `parts` (`legs`, in their order), its toes
/// blended where `options` runs them out, and its two ends shaped as `ends`, the one at the joint's
/// first end first, as a fillet's on parts that touch are (each stretch's, where a notch cuts it).
/// `halves`: a face of its own on each half, with which of `parts` the first one lies beside; `options` then
/// asks a flat face and no blended toes.
///
/// # Errors
/// As [`fillet_weld_between`].
#[allow(clippy::too_many_arguments)]
pub fn fillet_weld_between_shaped(
    parts: [&Body; 2],
    joint: &FoundJoint,
    legs: [f64; 2],
    options: &FillOptions,
    halves: Option<(usize, [FilletFace; 2])>,
    settings: &WeldSettings,
    level: Level,
    ends: [End; 2],
) -> Result<FilletBetween> {
    let b = bead(parts, joint, legs, options, halves, settings, level, None, true, ends)?;
    Ok(FilletBetween { body: b.body, legs: b.legs, notices: b.notices, crown: b.crown.into_iter().map(|n| (0, n)).collect() })
}

/// The equal legs a standard's bands are read at for `legs` ([`crate::weld_tolerance::throat_of_legs`]).
fn even([a, b]: [f64; 2]) -> f64 {
    a.min(b)
}

fn shape_refused(e: FloatRefusal) -> FilletRefusal {
    match e {
        FloatRefusal::Fill { why, fit } => FilletRefusal::Fill { why, fit },
        FloatRefusal::Kernel(e) => FilletRefusal::Kernel(e),
        e => FilletRefusal::Kernel(KernelError::Failed(format!("shaped ends: {e}"))),
    }
}

/// The fillet weld of `legs` along several inside corners `joints` found between the same two
/// `parts` (a tab's four sides on the plate it goes through), as one body: each joint's bead as
/// [`fillet_weld_between`] builds it, each joint's gap judged at the standard's limit by its
/// own, all of one size (the legs grown by the largest gap of them all past one silent band, the
/// tightest of the joints'; beside one that stops at an ISO limit each by its own gap,
/// [`beside_a_stop`]), and where two beads meet at an outside corner of the part they
/// lie against, the corner wrapped (2 beads wrap round): the one bead's section turned about
/// that part's corner edge to the other's face. Beads that meet otherwise (an inside corner of
/// that part) only join. Nothing writes to a part.
///
/// # Errors
/// As [`fillet_weld_between`] for each joint; [`FilletRefusal::Invalid`] for no joint.
pub fn fillet_weld_between_joints(
    parts: [&Body; 2],
    joints: &[FoundJoint],
    legs: f64,
    options: &FillOptions,
    settings: &WeldSettings,
    level: Level,
) -> Result<FilletBetween> {
    fillet_weld_between_joints_shaped(parts, joints, [legs; 2], options, None, settings, level, [End::Square; 2])
}

/// [`fillet_weld_between_joints`] with a leg of its own on each of `parts` (`legs`, in their order) and
/// the ends that meet no other joint's bead shaped as `ends`: of each run of beads, the first such end in
/// the joints' order takes the start's shape, the other one the last end's. `halves` as
/// [`fillet_weld_between_shaped`] takes them.
///
/// # Errors
/// As [`fillet_weld_between_joints`].
#[allow(clippy::too_many_arguments)]
pub fn fillet_weld_between_joints_shaped(
    parts: [&Body; 2],
    joints: &[FoundJoint],
    legs: [f64; 2],
    options: &FillOptions,
    halves: Option<(usize, [FilletFace; 2])>,
    settings: &WeldSettings,
    level: Level,
    ends: [End; 2],
) -> Result<FilletBetween> {
    let zone = profiles::zone_tolerance().map_err(|e| KernelError::Failed(format!("zone tolerance: {e}")))?;
    let mut widest = 0.0_f64;
    // one silent band for the whole weld, so every bead grows alike: the tightest of the joints'
    let mut silent = f64::INFINITY;
    let mut own = Vec::new();
    for j in joints {
        let [gap, _] = bands(parts, j, even(legs), options, settings, level, zone)?;
        silent = silent.min(gap.silent);
        // (a bead reaches no further than the limit, [`within_limit`])
        let most = j.gap[0].max(j.gap[1]);
        let limit = gap.refused_past.filter(|limit| most > limit + GAP_SLACK);
        let reached = limit.unwrap_or(most);
        widest = widest.max(reached);
        own.push(OwnGap {
            size: Group { widest: reached, silent: gap.silent },
            stops: limit.is_some() && !grows(settings, true),
            standard: gap.source,
        });
    }
    let lay = |sizes: &[Group], shapes: &[[End; 2]]| -> Result<Vec<Bead>> {
        let each = joints.iter().zip(sizes).zip(shapes);
        each.map(|((j, &size), &own)| bead(parts, j, legs, options, halves, settings, level, Some(size), false, own)).collect()
    };
    let square = vec![[End::Square; 2]; joints.len()];
    let mut sizes = vec![Group { widest, silent }; joints.len()];
    let mut held = Vec::new();
    if own.iter().any(|gap| gap.stops) {
        let as_asked = vec![Group { widest, silent: f64::INFINITY }; joints.len()];
        (sizes, held) = beside_a_stop(&lay(&as_asked, &square)?, &own, legs[0].max(legs[1]), zone)?;
    }
    let mut beads = lay(&sizes, &square)?;
    if ends != [End::Square; 2] {
        beads = lay(&sizes, &free_ends(&beads, ends, zone))?;
    }
    let crown = beads.iter().enumerate().flat_map(|(k, bead)| bead.crown.iter().map(move |n| (k, n.clone()))).collect();
    // the kernel joins a ring's beads in one order and refuses them in another (B7-9): begun at the next
    // bead where it does
    let mut joined = one_body(&beads, zone)?;
    for _ in 1..beads.len() {
        if joined.is_some() {
            break;
        }
        beads.rotate_left(1);
        joined = one_body(&beads, zone)?;
    }
    let body = joined.ok_or(FilletRefusal::Invalid("the beads round the corners do not join into one: weld the sides one by one"))?;
    let Some(first) = beads.first() else {
        return Err(FilletRefusal::Invalid("a fillet between two parts needs a joint"));
    };
    let mut notices: Vec<FilletNotice> = Vec::new();
    for n in beads.iter().flat_map(|b| b.notices.iter()).chain(&held) {
        if !notices.contains(n) {
            notices.push(n.clone());
        }
    }
    Ok(FilletBetween { body, legs: first.legs, notices, crown })
}

/// One joint's own gap in a weld of several: as far as its bead reaches, past its own silent band, and whether that
/// bead stops at an ISO limit and so keeps the size asked.
struct OwnGap {
    size: Group,
    stops: bool,
    standard: &'static str,
}

/// The size of each of `beads`, laid at the size asked with legs of `legs`, where one of their joints stops at an ISO limit
/// ([`OwnGap`]): what its own gap asks for. Beads wrapped round a corner into each other have one section: as wide as the
/// widest gap of them asks, or as asked where one of them stops, with what is told of the others.
fn beside_a_stop(beads: &[Bead], own: &[OwnGap], legs: f64, zone: f64) -> Result<(Vec<Group>, Vec<FilletNotice>)> {
    // the beads wrapped into each other, named by the first of them
    let mut run: Vec<usize> = (0..beads.len()).collect();
    for (i, a) in beads.iter().enumerate() {
        for (k, b) in beads.iter().enumerate().skip(i + 1) {
            if !wrap(a, b, zone)?.is_empty() {
                let (one, other) = (run[i].min(run[k]), run[i].max(run[k]));
                run.iter_mut().filter(|r| **r == other).for_each(|r| *r = one);
            }
        }
    }
    let (mut sizes, mut held) = (Vec::new(), Vec::new());
    for (r, gap) in run.iter().zip(own) {
        let mates: Vec<&OwnGap> = run.iter().zip(own).filter(|(other, _)| *other == r).map(|(_, own)| own).collect();
        let widest = mates.iter().map(|own| own.size.widest).fold(0.0, f64::max);
        let silent = mates.iter().map(|own| own.size.silent).fold(f64::INFINITY, f64::min);
        let kept = mates.iter().any(|own| own.stops);
        sizes.push(Group { widest, silent: if kept { f64::INFINITY } else { silent } });
        let Group { widest: most, silent: band } = gap.size;
        if kept && !gap.stops && most > band.max(zone) + GAP_SLACK {
            held.push(FilletNotice::SizeHeld { gap: most, band, standard: gap.standard, asked: legs + most, legs });
        }
    }
    Ok((sizes, held))
}

/// `beads` and the corner pieces between them as one body. None where the kernel does not join them in
/// this order.
fn one_body(beads: &[Bead], zone: f64) -> Result<Option<Body>> {
    let mut wraps = Vec::new();
    for (i, a) in beads.iter().enumerate() {
        for b in beads.iter().skip(i + 1) {
            wraps.extend(wrap(a, b, zone)?);
        }
    }
    let all: Vec<&Body> = beads.iter().map(|b| &b.body).chain(wraps.iter()).collect();
    match all[..] {
        [] => Err(FilletRefusal::Invalid("a fillet between two parts needs a joint")),
        [one] => Ok(Some(one.clone())),
        _ => Ok(union_all(&all).ok()),
    }
}

/// The end shapes of `beads`: square where one ends at another's end, else `ends`, the first free end
/// of each run of beads the start's shape and its other one the last end's.
fn free_ends(beads: &[Bead], ends: [End; 2], zone: f64) -> Vec<[End; 2]> {
    let o = [0.0; 3];
    let near = |p: [f64; 3], q: [f64; 3]| {
        let d = affine::parallelogram_point(p, q, o, -1.0, 0.0);
        affine::distance_along(o, d, d) <= zone * zone
    };
    // the run each bead is in, named by its first bead
    let mut run: Vec<usize> = (0..beads.len()).collect();
    let mut meets = vec![[false; 2]; beads.len()];
    for (i, a) in beads.iter().enumerate() {
        for (j, b) in beads.iter().enumerate().filter(|(j, _)| *j != i) {
            for k in [0, 1] {
                if b.ends.iter().any(|q| near(a.ends[k], *q)) {
                    meets[i][k] = true;
                    let (one, other) = (run[i].min(run[j]), run[i].max(run[j]));
                    run.iter_mut().filter(|r| **r == other).for_each(|r| *r = one);
                }
            }
        }
    }
    let mut started: Vec<usize> = Vec::new();
    run.iter()
        .zip(meets)
        .map(|(run, meets)| {
            meets.map(|met| {
                if met {
                    End::Square
                } else if started.contains(run) {
                    ends[1]
                } else {
                    started.push(*run);
                    ends[0]
                }
            })
        })
        .collect()
}

/// One joint's bead and what a corner between beads is built from.
struct Bead {
    body: Body,
    legs: f64,
    notices: Vec<FilletNotice>,
    /// What is told of its convex face ([`crown_told`]) and of its throat across the gap.
    crown: Vec<CrownNotice>,
    /// The joint's faces: the face the edge lies against, then the rising face.
    faces: [PartFace; 2],
    /// The outward normals of `faces`.
    normals: [[f64; 3]; 2],
    /// Where the faces' planes meet at the bead's two ends.
    ends: [[f64; 3]; 2],
    /// The section's frame axes (its plane square to the joint) and the section, the corner where
    /// the faces' planes meet at the origin.
    axes: [Vec3; 2],
    section: Region2,
}

/// The corner piece between beads `a` and `b` where they share one face and end at one point at an
/// outside corner of the other part, their other faces two faces of it: `a`'s section there turned
/// about that part's corner edge (square to both faces) from `a`'s face to `b`'s. A joint may name
/// its faces either way round, so the shared face is looked for in both places. None where the
/// beads do not meet so, or the corner edge does not lie square to both beads.
fn wrap(a: &Bead, b: &Bead, zone: f64) -> Result<Vec<Body>> {
    let Some((i, j)) = [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().find(|&(i, j)| a.faces[i] == b.faces[j]) else {
        return Ok(Vec::new());
    };
    let (fa, fb) = (a.faces[1 - i], b.faces[1 - j]);
    if fa.part != fb.part || fa.face == fb.face {
        return Ok(Vec::new());
    }
    let (na, nb) = (a.normals[1 - i], b.normals[1 - j]);
    let o = [0.0; 3];
    let near = |p: [f64; 3], q: [f64; 3]| {
        let d = affine::parallelogram_point(p, q, o, -1.0, 0.0);
        affine::distance_along(o, d, d) <= zone * zone
    };
    let Some((ka, kb)) = [(0, 0), (0, 1), (1, 0), (1, 1)].into_iter().find(|&(i, j)| near(a.ends[i], b.ends[j])) else {
        return Ok(Vec::new());
    };
    let p = a.ends[ka];
    // out of each bead through the shared end
    let out = |e: &[[f64; 3]; 2], k: usize| affine::directed_unit(affine::parallelogram_point(e[k], e[1 - k], o, -1.0, 0.0));
    let (Some(out_a), Some(out_b)) = (out(&a.ends, ka), out(&b.ends, kb)) else {
        return Ok(Vec::new());
    };
    // an outside corner: each bead leaves it the way the other's face looks
    if affine::distance_along(o, nb, out_a) <= zone || affine::distance_along(o, na, out_b) <= zone {
        return Ok(Vec::new());
    }
    // the corner edge, along na × nb (frame_axes' x runs along nb × na)
    let Ok([x, _]) = affine::frame_axes(na, nb) else {
        return Ok(Vec::new());
    };
    let axis = affine::parallelogram_point(o, x, o, -1.0, 0.0);
    if affine::distance_along(o, axis, out_a).abs() > zone || affine::distance_along(o, axis, out_b).abs() > zone {
        return Ok(Vec::new());
    }
    let angle = affine::signed_unit_angle(axis, na, nb).map_err(|e| KernelError::Failed(format!("corner angle: {e:?}")))?;
    let plane = Plane { origin: Vec3::from(p), x: a.axes[0], y: a.axes[1] };
    let along = Vec2::new(affine::distance_along(o, a.axes[0].into(), axis), affine::distance_along(o, a.axes[1].into(), axis));
    // the kernel turns a section toward its plane's normal for a positive angle, whatever the
    // axis: out past `a`'s end, never back over the bead
    // (frame_axes(y, x)'s first axis runs along x × y, the plane's normal)
    let [normal, _] = affine::frame_axes(a.axes[1].into(), a.axes[0].into()).map_err(|e| KernelError::Failed(format!("section normal: {e:?}")))?;
    let sweep = if affine::distance_along(o, normal, out_a) >= 0.0 { angle.abs() } else { -angle.abs() };
    Ok(revolve_whole(&plane, std::slice::from_ref(&a.section), Vec2::new(0.0, 0.0), along, sweep)?)
}

/// The beads of one weld along several joints: the widest gap of them all and the tightest silent
/// band, which size every bead alike.
#[derive(Clone, Copy)]
struct Group {
    widest: f64,
    silent: f64,
}

/// A joint's faces, checked: on the two parts, both planar; their outward normals.
fn joint_normals(parts: [&Body; 2], joint: &FoundJoint) -> Result<[[f64; 3]; 2]> {
    if joint.kind != JointKind::InsideCorner {
        return Err(FilletRefusal::Invalid("a fillet between two parts needs an inside corner"));
    }
    let [on, rising] = joint.faces;
    if on.part > 1 || rising.part > 1 || on.part == rising.part {
        return Err(FilletRefusal::Invalid("the joint's faces are not on the two parts"));
    }
    let plane = |b: &Body, f: usize| -> Result<[f64; 3]> {
        Ok(b.face_plane_normal(f)?.ok_or(FilletRefusal::Invalid("a fillet between two parts needs planar faces"))?.value)
    };
    Ok([plane(parts[on.part], on.face)?, plane(parts[rising.part], rising.face)?])
}

/// Where the planes of `joint`'s faces (outward normals `n` and `m`) meet at each of its ends: from the edge
/// down the rising face's plane (square to the edge) to the other face's plane, the gap along that face's
/// normal. With how steeply the rising face rises from the other.
fn root_line(joint: &FoundJoint, [n, m]: [[f64; 3]; 2], zone: f64) -> Result<([[f64; 3]; 2], f64)> {
    let o = [0.0; 3];
    let e = affine::directed_unit(affine::parallelogram_point(joint.path[1], joint.path[0], o, -1.0, 0.0))
        .ok_or(FilletRefusal::Invalid("a joint of no length"))?;
    let up = up_face(e, m, n, joint.air)?;
    let rise = affine::distance_along(o, n, up);
    if rise <= zone {
        return Err(FilletRefusal::Invalid("the rising face runs along the other face"));
    }
    Ok(([0, 1].map(|i| affine::parallelogram_point(joint.path[i], up, o, -joint.gap[i] / rise, 0.0)), rise))
}

/// The line the bead of `joint` between `parts` runs along: where its faces' planes meet. The lines of two
/// sides of a part meet at its corner, which the joints' own edges need not (a tab clear of its slot).
///
/// # Errors
/// [`FilletRefusal::Invalid`] for a joint [`fillet_weld_between`] takes no bead on.
pub(crate) fn root_of(parts: [&Body; 2], joint: &FoundJoint) -> Result<[[f64; 3]; 2]> {
    let zone = profiles::zone_tolerance().map_err(|e| KernelError::Failed(format!("zone tolerance: {e}")))?;
    Ok(root_line(joint, joint_normals(parts, joint)?, zone)?.0)
}

/// The root gap's and the overlap's bands `settings`' standard gives `joint` at `level` for
/// `legs`, read at the thinner of its parts there (the zone tolerance where it gives none).
fn bands(
    parts: [&Body; 2],
    joint: &FoundJoint,
    legs: f64,
    options: &FillOptions,
    settings: &WeldSettings,
    level: Level,
    zone: f64,
) -> Result<[Band; 2]> {
    let [n, m] = joint_normals(parts, joint)?;
    let [on, rising] = joint.faces;
    let thickness = [thickness(parts[on.part], on.face, [n, m], joint)?, thickness(parts[rising.part], rising.face, [m, n], joint)?];
    // the sheets' own thickness, a sheet welded on its end too, for AWS D1.3's shares and for ISO 5817's rows, whose t is
    // the "wall or plate thickness" (2023, clause 4): under the end its length was read, and a 2 mm sheet took the row of
    // plates over 3 mm
    let ends = [sheet_end(parts, joint, [n, m], 0)?, sheet_end(parts, joint, [n, m], 1)?];
    let own: [Option<f64>; 2] = std::array::from_fn(|i| ends[i].or(thickness[i]));
    // (a bar's narrower side is no end of a sheet of D1.3's Figure 5.2A)
    let corner = Family::of(&settings.symbol_standard) == Family::Aws
        && ends.iter().all(|t| t.is_some_and(|t| t <= crate::weld_tolerance::AWS_SHEET_CORNER_MAX));
    let t = own.into_iter().flatten().fold(f64::INFINITY, f64::min);
    // (the throat of the legs laid, legs / √2 in a square corner only, less what the face dips)
    let dip = if let Contour::Concave { depth } = options.face { depth } else { 0.0 };
    let a = (legs * throat_per_leg(n, m) - dip).max(0.0);
    let sizes = Sizes { t, a: Some(a), reach: Some(legs), corner, ..Sizes::default() };
    let band = |d: Deviation| -> Band {
        settings.tolerance(Joint::Fillet, d, sizes, level).unwrap_or(Band {
            silent: zone,
            outside: None,
            refused_past: None,
            source: "the zone tolerance",
            proposed: false,
            user: false,
        })
    };
    Ok([band(Deviation::Gap), band(Deviation::Overlap)])
}

/// `joint` up to where its gap reaches the limit of `band`, with what the user is told; `None` where all of it
/// is within the limit. `kept`: the bead keeps the size asked there. Refused where the gap is past the limit all
/// along, where no more than the longest of `legs` is left (as beside a notch, [`stretches`]), and where legs
/// that do not grow would end under the rising part.
///
/// The bead stops at the limit, the rest is told (AlexanderMech, 22 Dec 2026).
fn within_limit(joint: &FoundJoint, band: &Band, legs: [f64; 2], kept: bool) -> Result<Option<(FoundJoint, FilletNotice)>> {
    let ([a, b], [g0, g1]) = (joint.path, joint.gap);
    let (smallest, own) = (g0.min(g1), g0.max(g1));
    let Some(limit) = band.refused_past.filter(|limit| own > limit + GAP_SLACK) else { return Ok(None) };
    let standard = band.source;
    if smallest > limit {
        return Err(FilletRefusal::GapPastStandard { gap: own, limit, standard });
    }
    let o = [0.0; 3];
    let along = affine::directed_unit(affine::parallelogram_point(b, a, o, -1.0, 0.0)).ok_or(FilletRefusal::Invalid("a joint of no length"))?;
    let length = affine::distance_along(a, along, b);
    // the gap runs evenly from one end to the other
    let share = (limit - smallest) / (own - smallest);
    let within = length * share;
    if within <= legs[0].max(legs[1]) || (kept && limit >= even(legs)) {
        let smallest = if smallest.abs() <= GAP_SLACK { 0.0 } else { smallest };
        return Err(FilletRefusal::GapGrowsPast { smallest, gap: own, limit, standard, within, length });
    }
    let (path, gap) = if g0 <= g1 {
        ([a, affine::parallelogram_point(o, a, b, 1.0 - share, share)], [g0, limit])
    } else {
        ([affine::parallelogram_point(o, b, a, 1.0 - share, share), b], [limit, g1])
    };
    let told = FilletNotice::StopsAtLimit { bare: length - within, length, gap: own, limit, standard, kept };
    Ok(Some((FoundJoint { path, gap, ..joint.clone() }, told)))
}

/// One joint's bead. Where its own gap grows past the standard's limit it stops ([`within_limit`]),
/// and past it all along it is refused; with a `group`, the legs
/// grow by the group's widest gap past the group's silent band (so all its beads come out one
/// size), else by its own past its own band. With `trim`, a part cut away under a leg along only
/// part of the joint (a notch under the bead's end, WW6) leaves the bead on the rest
/// ([`FilletNotice::CutAway`]) instead of refusing it whole. `legs`: on each of `parts`, whichever
/// face of the joint is whose; `halves` as [`fillet_weld_between_shaped`] takes them.
#[allow(clippy::too_many_arguments)]
fn bead(
    parts: [&Body; 2],
    joint: &FoundJoint,
    legs: [f64; 2],
    options: &FillOptions,
    halves: Option<(usize, [FilletFace; 2])>,
    settings: &WeldSettings,
    level: Level,
    group: Option<Group>,
    trim: bool,
    ends: [End; 2],
) -> Result<Bead> {
    let zone = profiles::zone_tolerance().map_err(|e| KernelError::Failed(format!("zone tolerance: {e}")))?;
    if !legs.iter().all(|leg| leg.is_finite() && *leg > zone) {
        return Err(FilletRefusal::Invalid("a fillet's legs must be finite and longer than the zone tolerance"));
    }
    let [n, m] = joint_normals(parts, joint)?;
    let [on, rising] = joint.faces;
    let (base, web) = (parts[on.part], parts[rising.part]);
    // the legs on the joint's faces, in their order
    let asked = joint.faces.map(|face| legs[face.part]);
    let o = [0.0; 3];

    // the root gap and an overlap, by the weld's standard
    let [gap, overlap] = bands(parts, joint, even(legs), options, settings, level, zone)?;
    let mut notices = Vec::new();
    let mut size = asked;
    // the standard's limit holds whatever silent band the user set, judged by the joint's own gap
    let keeps = !grows(settings, true);
    let (cut_short, stop) = within_limit(joint, &gap, legs, keeps)?.unzip();
    let joint = cut_short.as_ref().unwrap_or(joint);
    let [g0, g1] = joint.gap;
    let (smallest, own) = (g0.min(g1), g0.max(g1));
    // (one that stops at an ISO limit keeps the size asked, its stretches beside a notch too)
    let kept = (keeps && stop.is_some()).then_some(Group { widest: own, silent: f64::INFINITY });
    let g = group.or(kept).unwrap_or(Group { widest: own, silent: gap.silent });
    if g.widest > g.silent.max(zone) + GAP_SLACK {
        size = asked.map(|leg| leg + g.widest);
        // (of two unequal legs the longer one is told)
        let (asked, legs) = (asked[0].max(asked[1]), size[0].max(size[1]));
        notices.push(FilletNotice::Gap { smallest, largest: g.widest, band: g.silent, standard: gap.source, asked, legs });
    }
    if -smallest > overlap.silent.max(zone) {
        notices.push(FilletNotice::Overlap { by: -smallest });
    }
    notices.extend(stop.clone());

    let (c, rise) = root_line(joint, [n, m], zone)?;
    let d = affine::directed_unit(affine::parallelogram_point(c[1], c[0], o, -1.0, 0.0)).ok_or(FilletRefusal::Invalid("a joint of no length"))?;
    let length = affine::distance_along(c[0], d, c[1]);
    // the section's frame: its normal along the joint, y the face's normal
    let [x, y] = affine::frame_axes(d, n).map_err(|e| KernelError::Failed(format!("joint frame: {e:?}")))?;
    let up = up_face(d, m, n, joint.air)?;
    let away = if affine::distance_along(o, x, joint.air) > 0.0 { 1.0 } else { -1.0 };
    let [z1, z2] = size;
    let on_base = Vec2::new(away * z1, 0.0);
    let on_web = Vec2::new(z2 * affine::distance_along(o, x, up), z2 * affine::distance_along(o, y, up));
    // a blended toe lies on its face too, that far past the leg
    let run = options.run_out.unwrap_or(0.0);
    let past = |toe: Vec2, leg: f64| Vec2::new(toe.x * (leg + run) / leg, toe.y * (leg + run) / leg);
    let frame = Plane { origin: Vec3::from(c[0]), x: Vec3::from(x), y: Vec3::from(y) };

    // each leg on a whole face all along the joint: the base's from C, the rising face's from where
    // it starts above the gap (legs no longer than the gap never reach the rising face)
    let in_frame = |v: [f64; 3]| Vec2::new(affine::distance_along(o, x, v), affine::distance_along(o, y, v));
    // (measured square to the joint on the other face: where the gap grows along the joint, the rising face starts
    // further up there than square to its own edge, W670)
    let start = own.max(0.0) * affine::distance_along(o, n, up) / (rise * rise);
    let sole = sole_rise(web, joint, m, up);
    let web_from = Vec2::new(on_web.x * start / z2, on_web.y * start / z2);
    let into = |v: [f64; 3]| in_frame(affine::parallelogram_point(o, v, o, -1.0, 0.0));
    // where a face ends across a joint's end (a mitred tube on a rounded tube's flat, a leaning
    // brace's flat side), the weld is trimmed along that end, not refused
    let base_ends = face_ends(base, on.face, n, c, affine::parallelogram_point(o, x, o, away * (z1 + run), 0.0), zone)?;
    let web_ends = face_ends(web, rising.face, m, joint.path, affine::parallelogram_point(o, up, o, z2 + run, 0.0), zone)?;
    // the rising part stands on the other face: its slab is kept above that face's plane
    // (`before`: how far up the leg from C its slab starts)
    // the leg on a plate follows the plate's own edge where its toe would pass it, square ends and one face
    let own = match options.face {
        Contour::Flat => Some(FilletFace::Flat),
        Contour::Convex { height } => Some(FilletFace::Convex { height }),
        _ => None,
    };
    let own = own.filter(|_| halves.is_none() && ends == [End::Square; 2] && !direct::stands(base, on.face, m, [c[0], d]));
    let out = affine::parallelogram_point(o, x, o, away, 0.0);
    let follow = own.and_then(|face| plate_edge::straight(&parts, (base, on.face, n), [c[0], d, up, out], [0.0, length], [z2, z1], face));
    // (one that cannot be sewn: as without it)
    let follow = follow.and_then(|follow| follow.bead(None));
    for (part, body, from, before, toe, leg, inward, above, trims) in [
        (0, base, Vec2::new(0.0, 0.0), 0.0, past(on_base, z1), z1 + run, into(n), None, base_ends.as_slice()),
        (1, web, web_from, start, past(on_web, z2), z2 - start + run, into(m), Some((web_from.y, sole)), web_ends.as_slice()),
    ] {
        if part == 0 && follow.is_some() {
            continue;
        }
        if leg - run <= 0.0 {
            return Err(FilletRefusal::LegPastFace { part, legs: size[part], fits: None });
        }
        if let Some((reach, [cut_from, cut_to])) = whole_under(body, &frame, d, length, [from, toe], leg, inward, above, trims, zone)? {
            // an opening under the toe that leaves the joint whole: the bead runs on over it, and the user is told
            // where. Not a leg off its face all along, nor where the face's own shape takes it off, or a side of the
            // plate that the bead is not cut along
            let toe_at = direct::TOE_ASKED * (size[part] + run);
            let (way, face, other, foot) =
                if part == 0 { (affine::parallelogram_point(o, x, o, away, 0.0), on.face, m, c[0]) } else { (up, rising.face, n, joint.path[0]) };
            let all = [0.0, length];
            let rests = || {
                let toe = affine::parallelogram_point(o, way, o, toe_at, 0.0);
                let narrow = || plate_edge::narrows(&parts, (body, face), [foot, d, way], all, toe_at - before);
                let shape = || direct::runs_off(body, face, other, [foot, d, way], all, toe_at - before) || narrow();
                let off = || shape() || (trims.is_empty() && direct::leans_in(body, face, [foot, d, way], all, toe_at - before));
                direct::rests(body, [c[0], d, toe], all, &[all], off) == Some(true)
            };
            if reach > MARK_HEIGHT && rests() {
                continue;
            }
            // the part cut away under the leg along only part of the joint (WW6: a notch under
            // the bead's end, refused whole as "legs up to 0.00 mm fit"): the bead on the rest.
            // Only where it is cut away at the root, so the joint itself stops there
            if trim && reach <= MARK_HEIGHT && cut_to - cut_from < length - zone {
                let mut rest = stretches(parts, joint, length, [cut_from, cut_to], legs, options, halves, settings, level, kept, ends)?;
                rest.notices.extend(stop);
                return Ok(rest);
            }
            // (past a notch in it the face reaches on to its own edge, or a wall's low nose)
            let edge = direct::own_edge(body, face, [c[0], d, way], all, before + TOUCH).unwrap_or(0.0);
            let nose = direct::nose(body, face, other, [foot, d, way], all, toe_at - before).map_or(f64::INFINITY, |nose| before + nose);
            let far = edge.min(nose);
            let own = direct::runs_off(body, face, other, [foot, d, way], all, toe_at - before)
                || plate_edge::narrows(&parts, (body, face), [foot, d, way], all, toe_at - before);
            let reach = if own {
                far - before
            } else if far < size[part] + run {
                reach.max(far - before)
            } else {
                reach
            };
            if run > 0.0 && reach >= leg - run {
                return Err(FilletRefusal::Invalid("the weld's blended toe runs past the end of its face: a smaller overlap or leg fits"));
            }
            // the face ends `before + reach` from C: legs up to there fit, grown by the gap as these were
            // (B41-5: 1.6 mm less was laid, AWS's for a lap's edge, though the full legs build); one that
            // ends at the root holds no leg (legs of 0.00 mm were laid, a weld of no metal: B28-4, B34-1)
            let fits = before + reach - (size[part] - asked[part]) - run;
            return Err(FilletRefusal::LegPastFace { part, legs: size[part], fits: (fits > MARK_HEIGHT && fits < asked[part]).then_some(fits) });
        }
    }

    // the fill takes its walls left and right of the chord from toe to toe, the corner below it:
    // the toe whose turn to the other toe has C on its right goes first
    let corner = Vec2::new(0.0, 0.0);
    let turn = cad_geom::section_path::cross2(on_web, on_base, corner);
    let (left, right) = if turn < 0.0 { (on_web, on_base) } else { (on_base, on_web) };
    let fill = match fill_channel(&[Seg2::Line { a: left, b: corner }], &[Seg2::Line { a: right, b: corner }], None, options)? {
        Ok(fill) => fill,
        Err(refusal) => return Err(FilletRefusal::Fill { why: refusal.why, fit: refusal.fit }),
    };
    let angle = cad_geom::vector::clamped_acos(away * in_frame(up).x);
    let mut region = fill.region;
    let face = match options.face {
        Contour::Convex { height } => FilletFace::Convex { height },
        // (a dip is no crown)
        _ => FilletFace::Flat,
    };
    let (mut faced, mut face) = (size, vec![face]);
    if let Some((first, faces)) = halves {
        // (judged at the legs laid, grown by the gap)
        let mut sides = [(on_base, z1), (on_web, z2)];
        if on.part != first {
            sides.reverse();
        }
        let [(p, a), (q, b)] = sides;
        let (laid, faces, told) = in_halves(&region, [p, q], [a, b], angle, faces);
        (faced, face) = ([a, b], faces.to_vec());
        notices.extend(told.into_iter().map(FilletNotice::HalfLowered));
        region = laid.ok_or(FilletRefusal::Invalid("a face on each half that runs past the bead's toes: make them lower"))?;
    }
    let family = settings.family();
    let own = settings.tolerances.get(Deviation::Convexity.key()).copied();
    let mut crown = crown_told((family, level), own, faced, &face, angle);
    // (blended toes run out along the parts)
    crown.retain(|n| run <= 0.0 || !matches!(n, CrownNotice::ToeAngleUnderStandard { .. }));
    // the throat left from the rising part's own edge, where the gap takes some of it: legs that do not grow, or grown in a
    // corner that is not square. A crown is no throat: no farther than the line between the toes
    if let Ok(FilletSize::Throat(asked)) = fillet_size(settings) {
        let chord = Seg2::Line { a: on_base, b: on_web };
        let laid = region.outer.segs.iter().filter(|seg| [corner, web_from].iter().all(|&p| seg_distance(seg, p) > zone));
        let throat = |from: Vec2| laid.clone().chain([&chord]).map(|seg| seg_distance(seg, from)).fold(f64::INFINITY, f64::min);
        let (closed, left) = (throat(corner), throat(web_from));
        if closed - left > GAP_SLACK && asked - left > GAP_SLACK {
            let at = joint.path[usize::from(g1 > g0)];
            crown.push(CrownNotice::ThroatAcrossGap { joint: 1, throat: left, asked, gap: g0.max(g1), at });
        }
    }
    let mut body = if let Some(followed) = follow {
        followed
    } else if ends == [End::Square; 2] {
        extrude_planar_regions(&frame, std::slice::from_ref(&region), 0.0, length)?
    } else {
        // the same section along the same line, its ends shaped as a floating fillet's
        let section = FloatSection::Fillet { legs: size, angle, flip_side: away < 0.0, flip_up: false };
        let path = [PathSeg::Line { a: Vec3::from(c[0]), b: Vec3::from(c[1]) }];
        let (welds, _) = FloatRun::of(&path, n, &section, &region, ends).and_then(|run| run.weld(&region)).map_err(shape_refused)?;
        welds.into_iter().next().ok_or(FilletRefusal::Invalid("a joint of no length"))?
    };
    for (part, end) in base_ends.iter().map(|e| (0, e)).chain(web_ends.iter().map(|e| (1, e))) {
        body = half_space(&body, end, true)?.0.ok_or(FilletRefusal::LegPastFace { part, legs: size[part], fits: None })?;
    }
    // shortcut: a corner wrap turns the untrimmed section; trim the wrap too if a trimmed bead
    // ever meets another at an outside corner
    let axes = [frame.x, frame.y];
    Ok(Bead { body, legs: z1.max(z2), notices, crown, faces: joint.faces, normals: [n, m], ends: c, axes, section: region })
}

/// The bead of `joint` (`length` long) on the stretches either side of `cut` (mm along it from
/// its start), where a part is cut away under a leg, each as [`bead`] builds it untrimmed, as one
/// body; a stretch no longer than the legs is left out. Refused as a leg past its face where no
/// stretch is left. Each stretch has both `ends`, as a fillet's on parts that touch, and `group`'s size.
#[allow(clippy::too_many_arguments)]
fn stretches(
    parts: [&Body; 2],
    joint: &FoundJoint,
    length: f64,
    [cut_from, cut_to]: [f64; 2],
    legs: [f64; 2],
    options: &FillOptions,
    halves: Option<(usize, [FilletFace; 2])>,
    settings: &WeldSettings,
    level: Level,
    group: Option<Group>,
    ends: [End; 2],
) -> Result<Bead> {
    let longest = legs[0].max(legs[1]);
    let o = [0.0; 3];
    let [a, b] = joint.path;
    let [g0, g1] = joint.gap;
    let at = |s: f64| {
        let t = s / length;
        (affine::parallelogram_point(o, a, b, 1.0 - t, t), g0 + (g1 - g0) * t)
    };
    let mut beads = Vec::new();
    for [from, to] in [[0.0, cut_from], [cut_to, length]] {
        if to - from <= longest {
            continue;
        }
        let ((p, gp), (q, gq)) = (at(from), at(to));
        let piece = FoundJoint { path: [p, q], gap: [gp, gq], ..joint.clone() };
        beads.push(bead(parts, &piece, legs, options, halves, settings, level, group, false, ends)?);
    }
    let kept: f64 = [cut_from, length - cut_to].into_iter().filter(|s| *s > longest).sum();
    let Some(first) = beads.first() else {
        return Err(FilletRefusal::LegPastFace { part: 0, legs: longest, fits: None });
    };
    let bodies: Vec<&Body> = beads.iter().map(|b| &b.body).collect();
    let body = if let [one] = bodies.as_slice() { (*one).clone() } else { union_all(&bodies)? };
    let mut notices: Vec<FilletNotice> = Vec::new();
    for n in beads.iter().flat_map(|b| &b.notices) {
        if !notices.contains(n) {
            notices.push(n.clone());
        }
    }
    notices.push(FilletNotice::CutAway { cut: cut_to - cut_from, kept });
    let (legs, faces, normals, ends, axes, section) = (first.legs, first.faces, first.normals, first.ends, first.axes, first.section.clone());
    let mut crown = first.crown.clone();
    // (the gap may be wider under the other one)
    let others = beads.iter().skip(1).flat_map(|b| &b.crown);
    crown.extend(others.filter(|n| matches!(n, CrownNotice::ThroatAcrossGap { .. })).cloned());
    Ok(Bead { body, legs, notices, crown, faces, normals, ends, axes, section })
}

/// The planes square to a leg's face (normal `n`) along its straight edges through the joint's
/// ends `c` (on that face) where the leg's toe (`toe` from the end) runs past them, each facing
/// the joint's other end: the face ends across the joint there. None where the toe would keep less
/// than a leg's length on the face (a sliver of a face): the weld is refused as before.
fn face_ends(body: &Body, face: usize, n: [f64; 3], c: [[f64; 3]; 2], toe: [f64; 3], zone: f64) -> Result<Vec<Plane>> {
    let o = [0.0; 3];
    let tol = zone * ALLOWANCE;
    // (where the face ends, the unit way into it)
    let mut ends: Vec<([f64; 3], [f64; 3])> = Vec::new();
    for (i, &at) in c.iter().enumerate() {
        let to_other = affine::parallelogram_point(c[1 - i], at, o, -1.0, 0.0);
        for edge in face_edge_indices(body, face) {
            // shortcut: the edge's line through the end, not its stretch; upgrade if a face's
            // edge lines meet at a joint's end on another edge
            let Ok((origin, along)) = datum::edge_line(body, edge) else { continue };
            let e = [along.x, along.y, along.z];
            let r = affine::parallelogram_point(at, [origin.x, origin.y, origin.z], o, -1.0, 0.0);
            let off = affine::parallelogram_point(r, e, o, -affine::distance_along(o, e, r), 0.0);
            if affine::distance_along(o, off, off) > tol * tol {
                continue;
            }
            // square to the edge in the face, towards the other end; a joint along the edge has none
            let w = affine::parallelogram_point(to_other, e, n, -affine::distance_along(o, e, to_other), -affine::distance_along(o, n, to_other));
            if affine::distance_along(o, w, w) <= tol * tol {
                continue;
            }
            let Some(w) = affine::directed_unit(w) else { continue };
            if affine::distance_along(o, w, toe) >= -tol {
                continue;
            }
            ends.push((at, w));
            break;
        }
    }
    // the toe's line from end to end, `t` 0..1, kept where it is on every end's inner side
    let run = affine::parallelogram_point(c[1], c[0], o, -1.0, 0.0);
    let from = affine::parallelogram_point(c[0], toe, o, 1.0, 0.0);
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for &(at, w) in &ends {
        let (a, b) = (affine::distance_along(at, w, from), affine::distance_along(o, w, run));
        if b > 0.0 {
            lo = lo.max(-a / b);
        } else if b < 0.0 {
            hi = hi.min(-a / b);
        } else if a < 0.0 {
            hi = lo;
        }
    }
    let leg = affine::distance_along(o, toe, toe).sqrt();
    if (hi - lo) * affine::distance_along(o, run, run).sqrt() < leg {
        return Ok(Vec::new());
    }
    ends.into_iter()
        .map(|(at, w)| {
            let [x, y] = affine::frame_axes(w, n).map_err(|e| KernelError::Failed(format!("face end: {e:?}")))?;
            Ok(Plane { origin: Vec3::from(at), x: Vec3::from(x), y: Vec3::from(y) })
        })
        .collect()
}

/// Whether `body` is whole under a leg `leg` long from `from` to `toe` (in the section's frame,
/// on a face whose way into the part is `inward`) all along the joint: a thin slab just under the
/// leg, cut by the part, leaves nothing, so a notch or a hole under the leg is caught (as
/// `weld_groove`'s `whole_under`). A part standing on the other face (`above`: that face's height
/// in the frame under the leg's start, and how steeply the part's own foot rises from there into the
/// part, [`sole_rise`]) holds no material below it, so near the root of an obtuse
/// corner (a mitred tube's end, the material a thin wedge) the slab starts further up the leg,
/// where it is `gap` above that plane. The slab is cut back to the faces' ends `trims` (each
/// keeping its positive side) as the weld is. `None` where it is whole; else how far up the leg
/// from `from` the part is first missing under it, and the stretch of the joint (mm along `along`,
/// the joint's way, from the frame's origin) where it is missing, taken to the joint's end where
/// it reaches the slab's.
#[allow(clippy::too_many_arguments)]
fn whole_under(
    body: &Body,
    frame: &Plane,
    along: [f64; 3],
    length: f64,
    [from, toe]: [Vec2; 2],
    leg: f64,
    inward: Vec2,
    above: Option<(f64, f64)>,
    trims: &[Plane],
    zone: f64,
) -> Result<Option<(f64, [f64; 2])>> {
    let gap = zone * ALLOWANCE;
    // a part ending in an edge sharper than square (a brace mitred in plan) is a wedge at the
    // joint's end: the slab stops its own depth short of each end, reading wedges down to 45°
    // (a joint shorter than that keeps the middle half of its length)
    let step = toe - from;
    if leg <= 2.0 * gap || length <= 2.0 * gap {
        return Ok(None);
    }
    let short = (gap + MARK_HEIGHT).min(length / 4.0).max(gap);
    let at = |s: f64, depth: f64| from + step * s + inward * depth;
    let (a, b) = (gap / leg, 1.0 - gap / leg);
    // where the slab's start may stand at `depth`: `gap` above the other face's plane and the foot
    let start = |depth: f64| match above {
        Some((floor, sole)) if step.y > 0.0 => {
            let over_foot = (gap + sole * (depth + gap)) / leg;
            a.max(cad_geom::section_points::share_to_level(floor + gap, from, step, inward, depth)).max(over_foot)
        }
        _ => a,
    };
    let (near, deep) = (start(gap), start(MARK_HEIGHT));
    if near >= b || deep >= b {
        // a wedge too thin all along the leg to hold a slab: nothing under it to read
        return Ok(None);
    }
    let mut corners = [at(near, gap), at(b, gap), at(b, MARK_HEIGHT), at(deep, MARK_HEIGHT)];
    // counter-clockwise
    if cad_geom::section_path::cross2(Vec2::ZERO, step, inward) < 0.0 {
        corners.reverse();
    }
    let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    let mut under = extrude_planar_regions(frame, &[region], short, length - short)?;
    for trim in trims {
        let Some(kept) = half_space(&under, trim, true)?.0 else { return Ok(None) };
        under = kept;
    }
    let Some(left) = boolean(&under, body, BoolOp::Cut)? else { return Ok(None) };
    // where the part is first missing: the nearest of what is left, measured up the leg
    let (x, y): ([f64; 3], [f64; 3]) = (frame.x.into(), frame.y.into());
    let at = affine::parallelogram_point(frame.origin.into(), x, y, from.x, from.y);
    let up = affine::parallelogram_point([0.0; 3], x, y, step.x / leg, step.y / leg);
    let [nearest, _] = levels_along_direction(&left, Vec3::from(at), Vec3::from(up))?;
    // where along the joint: the whole of it where that cannot be read
    let cut = match levels_along_direction(&left, frame.origin, Vec3::from(along)) {
        Ok([lo, hi]) => [if lo <= short + gap { 0.0 } else { lo }, if hi >= length - short - gap { length } else { hi }],
        Err(_) => [0.0, length],
    };
    Ok(Some((nearest.max(0.0), cut)))
}

/// How far up the rising face (outward normal `m`, `up` the way up it) the foot of `web` at `joint` rises for each mm into
/// the part: a post sawn askew, a bevelled edge. 0 for a foot square to that face or falling away behind it, and where it
/// is not flat.
fn sole_rise(web: &Body, joint: &FoundJoint, m: [f64; 3], up: [f64; 3]) -> f64 {
    let (part, edge) = joint.edge;
    let rising = joint.faces[1];
    if part != rising.part {
        return 0.0;
    }
    let edges = web.edge_faces_and_points();
    let foot = edges.get(edge).and_then(|(faces, _)| faces.iter().map(|&f| f as usize).find(|&f| f != rising.face));
    let Some(normal) = foot.and_then(|f| web.face_plane_normal(f).ok().flatten()) else { return 0.0 };
    let o = [0.0; 3];
    let (into, down) = (-affine::distance_along(o, normal.value, m), -affine::distance_along(o, normal.value, up));
    if into > 0.0 && down > 0.0 { into / down } else { 0.0 }
}

/// The unit direction up the rising face, square to `along`: in the plane of the face (normal
/// `m`), away from the other face (normal `n`), on the air's side.
fn up_face(along: [f64; 3], m: [f64; 3], n: [f64; 3], air: [f64; 3]) -> Result<[f64; 3]> {
    let [up, _] = affine::frame_axes(along, m).map_err(|e| KernelError::Failed(format!("rising face: {e:?}")))?;
    let o = [0.0; 3];
    // `frame_axes`' x is square to `along` and to `m`, so it lies in the face: turned to rise
    // from the other face (towards the air above it)
    let sense = affine::distance_along(o, n, up) + affine::distance_along(o, air, up) * 1e-6;
    Ok(if sense >= 0.0 { up } else { affine::parallelogram_point(o, up, o, -1.0, 0.0) })
}

/// How thick the sheet is whose end `joint`'s face `i` is (outward `normals`): how far apart the two sides are that this
/// face runs between, across the joint, read past a chamfer or a rounding of its edges. `None` where the part goes on
/// behind the face by no more than that, along those sides (a sheet's side, a plate's face), and where no such sides are found.
/// As two of three places along the joint have it: a window or a notch over one of them ends no sheet.
fn sheet_end(parts: [&Body; 2], joint: &FoundJoint, normals: [[f64; 3]; 2], i: usize) -> Result<Option<f64>> {
    let mut thick = Vec::new();
    for share in [0.25, 0.5, 0.75] {
        thick.push(sheet_end_at(parts, joint, normals, i, share)?.unwrap_or(f64::INFINITY));
    }
    thick.sort_by(f64::total_cmp);
    Ok(thick.get(1).copied().filter(|t| t.is_finite()))
}

/// [`sheet_end`] as it is `share` of the way along the joint.
fn sheet_end_at(parts: [&Body; 2], joint: &FoundJoint, normals: [[f64; 3]; 2], i: usize, share: f64) -> Result<Option<f64>> {
    /// How far under the face, or past a chamfer's end, it is read (mm).
    const UNDER: f64 = 0.05;
    /// How far two sides run one way (a cosine, 18 degrees): a rolled flange's do, a chamfer and a groove's bevel lean more.
    const ONE_WAY: f64 = 0.95;
    let o = [0.0; 3];
    let back = |v: [f64; 3]| affine::parallelogram_point(o, v, o, -1.0, 0.0);
    let (body, face, n) = (parts[joint.faces[i].part], joint.faces[i].face, normals[i]);
    let along = affine::directed_unit(affine::parallelogram_point(joint.path[1], joint.path[0], o, -1.0, 0.0))
        .ok_or(FilletRefusal::Invalid("a joint of no length"))?;
    // half way to the point 1 mm out into the air, so inside the end of a sheet thinner than that too
    let mid = affine::parallelogram_point(o, joint.path[0], joint.path[1], 1.0 - share, share);
    let on = |p: [f64; 3]| -> Result<Option<[f64; 3]>> { Ok(body.closest_to_point(&[face], &[], p)?.map(|foot| foot.to)) };
    let (Some(root), Some(out)) = (on(mid)?, on(affine::parallelogram_point(mid, joint.air, o, 1.0, 0.0))?) else { return Ok(None) };
    let foot = affine::parallelogram_point(o, root, out, 0.5, 0.5);
    let first = |depth: f64, way: [f64; 3]| -> Result<Option<FaceHit>> {
        let from = affine::parallelogram_point(foot, n, o, -depth, 0.0);
        Ok(body.face_hits_by_ray(from, way)?.into_iter().next())
    };
    // (as the side looks where the ray meets it: a rolled sheet's are round)
    let out_of = |hit: &FaceHit| -> Result<Option<[f64; 3]>> { Ok(body.face_normal_at(hit.face, hit.point.into())?.map(Into::into)) };
    let up = up_face(along, n, normals[1 - i], joint.air)?;
    let Some(deep) = first(UNDER, back(n))? else { return Ok(None) };
    let mut depth = UNDER;
    while depth < deep.distance {
        let (Some(over), Some(under)) = (first(depth, up)?, first(depth, back(up))?) else { return Ok(None) };
        if let (Some(a), Some(b)) = (out_of(&over)?, out_of(&under)?)
            && affine::distance_along(o, a, b) < -ONE_WAY
        {
            let thick = (over.distance + under.distance) * affine::distance_along(o, up, a).abs();
            let behind = first(depth, up_face(along, a, back(n), o)?)?;
            return Ok(behind.filter(|behind| thick < behind.distance).map(|_| thick));
        }
        // one of the two is a chamfer or a rounding: on where the first of them ends
        let end = |face: usize| {
            let middles = face_edge_indices(body, face).into_iter().filter_map(|e| solidcraft_kernel::edge_middle(body, e).ok().flatten());
            middles.map(|m| affine::distance_along(foot, back(n), m.into())).fold(0.0, f64::max)
        };
        let next = end(over.face).min(end(under.face)) + UNDER;
        if next <= depth {
            return Ok(None);
        }
        depth = next;
    }
    Ok(None)
}

/// How thick `body` is under its planar face `face` (outward normal `n`, the other face's `other`) near the joint's
/// middle, clear of a foot cut at a slant there ([`thick_beside`]). `None` where it cannot be read.
fn thickness(body: &Body, face: usize, [n, other]: [[f64; 3]; 2], joint: &FoundJoint) -> Result<Option<f64>> {
    let o = [0.0; 3];
    let mid = affine::parallelogram_point(o, joint.path[0], joint.path[1], 0.5, 0.5);
    // onto the face, a little into the air
    let foot = body.closest_to_point(&[face], &[], affine::parallelogram_point(mid, joint.air, o, 1.0, 0.0))?;
    Ok(foot.and_then(|foot| thick_beside(body, face, foot.to, n, other)))
}

#[cfg(test)]
#[path = "weld_fillet_apart_tests.rs"]
mod tests;
