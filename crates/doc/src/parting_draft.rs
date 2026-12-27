//! Parting Draft (#12626): every wall of a body drafted away from a parting plane, on both sides,
//! with no face picking (`FeatureKind::PartingDraft`).
//!
//! Faces are sorted from the kernel's facts about each face against the pull
//! ([`kernel::pull_side_facts`]: how its surface lies, its normals' proved angles, what keeps it
//! from pulling free, what it is tangent to), by the rules here ([`sort_side_with`]):
//! - walls, drafted: planes along the normal, and cylinders and cones whose axis runs along it;
//! - left alone: planes across the normal (tops, bottoms), and cylinders, cones, rings and
//!   spheres cut through their axis or center by the parting plane (natural draft: at φ round
//!   from the parting line they already have φ);
//! - on each side, any other face that already leans away from the parting plane by at least
//!   the angle everywhere (a tapered plane, a cone, a dome) is left alone too, from the kernel's
//!   proved range of the face's normals; a wall cone that already has the angle keeps its taper;
//!   a round across the pull tangent to two planes that already have the angle (a full-round
//!   end that followed an earlier draft, or a round added after one) is left alone with them;
//! - a full round between two walls the side drafts follows them when the kernel's draft gives
//!   it a new round tangent to both ([`kernel::draft_full_rounds`], read before drafting), unless
//!   the parting plane cuts it; one a hole through its top holds is refused with that reason;
//! - any other round across the pull (a cylinder or a torus: a Fillet's round, or an arc drawn
//!   in a profile) tangent to a wall the side drafts, along an edge, is left to the kernel's
//!   draft, which takes it off and puts it back at its radius against the drafted walls where it
//!   can ([`follows_drafted_wall`]); where that draft fails, those rounds are listed as rounds
//!   that can't follow, as before. Rounds that meet only tangentially (a chain of rounds through
//!   tori, a ball corner where three rounds meet, itself left to it: [`ball_corner_goes`]) go to
//!   it too. Rounds that meet another round along a crease, or a freeform corner patch, are
//!   refused before the draft, as before ([`meets_by_edges`], read exactly from the body's
//!   edges);
//! - refused, grouped by why and by the feature that made them: faces with negative draft, leaning
//!   back toward the parting plane by more than 0.01° (undercuts; less is taken as a drawing
//!   artefact), holes and inside rounds across the pull or at a slant to it, planes and wall cones
//!   that lean away by less than the angle (drafted before at a smaller angle), and faces with
//!   less than the angle that can't follow a drafted wall yet, such as a round along a top edge.
//! - a freeform face (a loft's, a sweep's or a Form's side) whose proved range of normals can't
//!   settle it is asked of the kernel point by point ([`kernel::normals_past`], #35612): an
//!   undercut only where a point of it is proved to lean back past 0.01°; left as it is where
//!   no point has less than the angle; else refused as a freeform face with too little draft
//!   (Parting Draft can't tilt one), or as one that can't be checked where neither is proved.
//!
//! The body is cut at the plane, each side's walls are drafted away from it, and the sides are
//! joined again (or kept apart with `split`). Drafting the sides separately is what works:
//! drafting split faces one side at a time leaves a gap at the parting line, which the kernel
//! refuses. A plane that misses the body is an error; one on a face of it (a flat-back pattern)
//! drafts the whole body away from it.
//!
//! Methods:
//! - Shrink: each side's walls keep their size at the parting line (neutral plane there).
//! - Enlarge: both sides grow to one outline at the parting line. The larger value of
//!   height × tan(angle) sets the growth for both sides. With equal angles the taller side
//!   sets it. Otherwise a steeper angle on the shorter side can set it.
use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::history::{FaceOrigin, History};
use solidcraft_kernel::pull_side::{Catch, FaceFacts, Lie, NormalsPast, Pull, Shape};
use solidcraft_kernel::{self as kernel};

use crate::expr::{Kind, Value};
use crate::lineage::Traced;
use crate::{BodyName, DocError, Document, Feature, ModelBody, ModelState, PartingMethod, PlaneRef, Result};

/// A face name cut short at its first nested part (`F16:blend(F6:…` → `F16:blend…`).
fn short_name(name: &str) -> String {
    match name.find(['(', '#']) {
        Some(i) => format!("{}…", &name[..i]),
        None => name.to_string(),
    }
}

/// An angle in degrees, without trailing zeros.
fn degrees(a: f64) -> String {
    let d = format!("{:.3}", a.to_degrees());
    let d = d.trim_end_matches('0').trim_end_matches('.');
    format!("{d}°")
}

/// The smallest gap (radians) between a face's normals and the quarter turn that still counts
/// as the angle's draft: a face drafted by exactly the angle before keeps it.
const DRAFT_SLACK: f64 = 1e-9;

/// How far (radians) a face may lean back toward the parting plane before it counts as an
/// undercut: 0.01°. Below it the lean is a drawing artefact, not a shape (a sketch arc through a
/// rounded point, 24.495 for √600, meets its wall 0.0028° off tangent), well under any casting
/// tolerance (0.01° over 25 mm is 0.004 mm). The face is then judged as square to the pull.
const UNDERCUT_SLACK: f64 = 0.01 * std::f64::consts::PI / 180.0;

/// The least lean (radians) that counts as leaning away from the parting plane at all: for
/// telling a face drafted before at a smaller angle from one never drafted.
const LEANS_AWAY: f64 = 1e-6;

/// Why a face is refused, the worst first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Why {
    /// Part of it has negative draft: it leans back toward the parting plane (an undercut).
    Undercut,
    /// Kept undrafted, but tangent to a wall that is drafted: it can't stay as drawn.
    KeptTangent,
    /// A hole or inside round whose axis runs across the pull or at a slant to it.
    HoleAcross,
    /// A plane or a cone about the pull that leans away, but by less than the angle (drafted
    /// before, or a gentle slope): drafting a face already tilted isn't supported.
    DraftedLess,
    /// A plane within the undercut threshold of square to the pull but not exactly: a draft
    /// takes only walls exactly along the pull.
    NearlySquare,
    /// A freeform face (a spline: a loft's, a sweep's or a Form's side) with less than the
    /// draft angle somewhere, proved at a point of it: Parting Draft tilts only planes,
    /// cylinders and cones.
    Freeform,
    /// It has less than the draft angle somewhere and can't follow the drafted walls.
    TooLittle,
    /// A full round that would follow the drafted walls, but a hole through its top is wider than
    /// the drafted round would be (the kernel's draft leaves it as it is: solidcore's
    /// `full_rounds_held_by_holes`).
    TipHole,
    /// Its draft can't be proved (a surface the kernel can't bound).
    Unproved,
}

/// What the draft does with a face that is not refused, by precedence.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Done {
    /// Kept exactly as drawn (Keep undrafted).
    Kept,
    /// A wall tilted by the angle.
    Drafted,
    /// A full round between two walls drafted on its side that the kernel's draft gives a new
    /// cylinder tangent to both drafted walls, its tip kept ([`Rounds`]).
    Follows,
    /// A round across the pull beside a wall drafted here ([`follows_drafted_wall`]): left to the
    /// kernel's draft, which takes it off and puts it back at its radius against the drafted
    /// walls. Where that draft fails, it is listed as a round that can't follow.
    FollowsWall,
    /// Already has the angle's draft: kept as it was.
    KeptTaper,
    /// A round cut through its axis by the plane: natural draft.
    NaturalDraft,
    /// A plane across the pull, left as it was.
    LeftAlone,
}

/// How the draft treats each face of one side: the faces it refuses, with why, and when there
/// are none, what it does with each, in face order.
#[derive(Clone, Debug, Default, PartialEq)]
struct Sorted {
    refused: Vec<(usize, Why)>,
    done: Vec<Done>,
}

/// Whether a face whose normals' proved angles to the pull reach up to `hi` leans away from the
/// parting plane by at least `angle` everywhere. The slack lets a face drafted by exactly the
/// angle before keep it, but never makes an upright face (`hi` a quarter turn) count as leaning,
/// however small the angle asked.
fn has_angle(hi: f64, angle: f64) -> bool {
    use std::f64::consts::FRAC_PI_2;
    hi <= FRAC_PI_2 - angle + DRAFT_SLACK && hi < FRAC_PI_2 - DRAFT_SLACK
}

/// Whether face `i` (`facts`) already has the draft `angle` everywhere.
fn has_draft(facts: &[FaceFacts], i: usize, angle: f64) -> bool {
    facts.get(i).and_then(|f| f.normals).is_some_and(|[_, hi]| has_angle(hi, angle))
}

/// Whether face `i` is a round across the pull whose normals run only between those of planes
/// that already have the draft `angle`: a cylinder whose axis is square to the pull, tangent to
/// at least two distinct planes that have it (two pieces of one split plane are one plane).
/// `hi` is the upper end of its normals' proved angles, `None` when it has none (a round held
/// as a blend). Its normals sweep the arc between the planes' normals at its tangent lines, both
/// within a quarter turn less the angle of the pull, so it has the draft when its bound shows no
/// normal past a quarter turn, or, for a blend, whose section never turns a half turn, always.
fn rides_drafted_planes(facts: &[FaceFacts], i: usize, angle: f64, hi: Option<f64>) -> bool {
    if hi.is_some_and(|hi| hi > std::f64::consts::FRAC_PI_2 + UNDERCUT_SLACK) {
        return false;
    }
    let Some(f) = facts.get(i).filter(|f| f.shape == Shape::Cylinder && f.lie == Lie::RoundAcross) else {
        return false;
    };
    let mut planes: Vec<usize> = Vec::new();
    // only planes the round meets along an edge bound its normals: one tangent to it only as a
    // surface, elsewhere on the body, says nothing about them
    for t in f.tangent.iter().filter(|t| t.shares_edge) {
        if let Some(plane) = facts.get(t.face).filter(|g| g.shape == Shape::Plane).and_then(|g| g.plane)
            && !planes.contains(&plane)
            && has_draft(facts, t.face, angle)
        {
            planes.push(plane);
        }
    }
    planes.len() >= 2
}

/// Whether face `i` is a round to leave to the kernel's draft of the walls this side drafts: a
/// cylinder or a torus (a Fillet's round along an edge, a boss's top round, an arc drawn in a
/// profile) that is not a full round (the kernel's full-round read decides those, [`Rounds`])
/// and is tangent, along an edge, to at least one wall drafted here (along the pull, not `kept`,
/// not already tapered by `angle`). The kernel's draft takes such a round off, drafts the walls
/// and puts it back at its radius against them, as solidcore's `OffsetFacesExecutive` follow
/// does for a single round, a concave root round, a boss's top round and a mitred loop with
/// sharp corners. A round that meets another round along a crease, or a freeform corner patch,
/// it can't take off yet: those are refused before the draft from the body's edges
/// ([`meets_by_edges`]), which the facts' tangencies (a cylinder and a plane, a torus and its
/// coaxial cylinder or a plane square to its axis) don't record.
fn follows_drafted_wall(facts: &[FaceFacts], i: usize, angle: f64, kept: &BTreeSet<usize>) -> bool {
    let Some(f) = facts.get(i).filter(|f| !f.full_round && matches!(f.shape, Shape::Cylinder | Shape::Torus)) else {
        return false;
    };
    let drafted = |k: usize| facts.get(k).is_some_and(|g| g.lie == Lie::Along) && !kept.contains(&k) && !has_draft(facts, k, angle);
    f.tangent.iter().any(|t| t.shares_edge && drafted(t.face))
}

/// Whether round `i` (of `facts`, `hi` the upper end of its normals' proved angles to the pull)
/// may lean back toward the parting plane, so it can't be left to the kernel's draft: by its
/// proved normals past a quarter turn; with none proved, a cylinder is judged by what keeps it
/// from pulling free (its catch, read apart), and a torus by the faces it rounds into along its
/// edges. A torus round's normals run, in each section through its axis, along the short arc
/// between those of the two faces it is tangent to, so it leans back nowhere when none of them
/// does. One with no such faces read, or `trimmed` (it meets a face along an edge it isn't
/// tangent to, so its section ends there, or runs on into a face those facts don't record and
/// whose normals aren't proved upright, `rounds.trimmed`, [`read_round`]), can't be told, so it
/// may. A ball corner with none proved is judged with its edges ([`ball_corner_goes`],
/// `rounds.corners`); any other face with none may.
fn leans_back(facts: &[FaceFacts], i: usize, hi: Option<f64>, rounds: &Rounds) -> bool {
    use std::f64::consts::FRAC_PI_2;
    let Some(f) = facts.get(i) else { return true };
    match hi {
        Some(hi) => hi > FRAC_PI_2 + UNDERCUT_SLACK,
        None if f.shape == Shape::Cylinder => false,
        None if f.shape == Shape::Sphere => !rounds.corners.contains(&i),
        None if rounds.trimmed.contains(&i) || f.shape != Shape::Torus => true,
        None => {
            let beside: Vec<&FaceFacts> = f.tangent.iter().filter(|t| t.shares_edge).filter_map(|t| facts.get(t.face)).collect();
            beside.is_empty() || !beside.iter().all(|g| g.normals.is_some_and(|[_, hi]| hi <= FRAC_PI_2 + UNDERCUT_SLACK))
        }
    }
}

/// Whether round `face` (of `facts`) meets another round along an edge, `neighbours` the faces
/// it shares an edge with: a torus, a sphere or a blend that isn't a wall (a chain of rounds
/// through tori, a corner where rounded edges meet), or, for a torus, a cylinder that isn't a
/// wall (a top round carried round a corner). Cylinders meeting cylinders are a mitred loop
/// with sharp corners, which the kernel's draft takes off and puts back; a torus beside the
/// wall it rounds into (a boss's top round) meets no other round.
fn meets_another_round(facts: &[FaceFacts], face: usize, neighbours: &[usize]) -> bool {
    let Some(f) = facts.get(face) else { return false };
    neighbours.iter().filter(|&&g| g != face).filter_map(|&g| facts.get(g)).any(|g| {
        g.lie != Lie::Along
            && match g.shape {
                Shape::Torus | Shape::Sphere | Shape::Other => true,
                Shape::Cylinder => f.shape == Shape::Torus,
                Shape::Plane | Shape::Cone => false,
            }
    })
}

/// How a round across the pull (`face` of `facts`, a cylinder or a torus) meets the faces it
/// shares an edge with, read exactly from the body's edges: `neighbours` all of them, `creases`
/// those it meets along an edge the kernel doesn't prove smooth ([`kernel::crease_neighbours`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Meets {
    /// It meets another round along a crease ([`meets_another_round`] of the creases: a mitre
    /// between a cylinder and a torus or a sphere), or a freeform face along any edge (a corner
    /// patch where rounds of unequal radii, or a sloped edge's round, meet): the
    /// kernel's draft can't take those off and put them back yet. Rounds that meet only
    /// tangentially (a top round carried round a corner round through a torus, the rounds of a
    /// ball corner) go to it; cylinders mitred into cylinders go to it as before.
    another: bool,
    /// A torus meets some face along a crease (one trimmed, or cut by the parting plane): its
    /// section doesn't end at two faces it rounds into ([`leans_back`]). [`read_round`] also
    /// counts a torus trimmed where it runs on smoothly into a face whose normals don't bound it.
    trimmed: bool,
}

fn meets_by_edges(facts: &[FaceFacts], face: usize, neighbours: &[usize], creases: &[usize]) -> Meets {
    let another = meets_another_round(facts, face, creases) || meets_a_corner_patch(facts, face, neighbours);
    let trimmed = facts.get(face).is_some_and(|f| f.shape == Shape::Torus) && creases.iter().any(|&g| g != face);
    Meets { another, trimmed }
}

/// Whether face `face` of `facts` meets a freeform face along one of the edges in `neighbours`.
/// [`read_round`] passes the faces it meets tangentially (while [`meets_by_edges`] reads every
/// freeform face beside it, so a hole on a freeform wall still meets another face it can't be
/// left with): a freeform corner patch, where rounds of
/// unequal radii or a sloped edge's round meet, runs on smoothly from the rounds beside it,
/// while a hole's rim on a freeform wall (a loft, a sweep, an imported spline) is a crease, and
/// that hole is still a hole. A round beside a corner patch is refused as a round that can't
/// follow the drafted walls yet, whatever else keeps it from pulling free (an inside round is not
/// worded as a hole): moving the draft before the Fillet that made them is the way out
/// (`rounds.patched`).
fn meets_a_corner_patch(facts: &[FaceFacts], face: usize, neighbours: &[usize]) -> bool {
    neighbours.iter().filter(|&&g| g != face).filter_map(|&g| facts.get(g)).any(|g| g.shape == Shape::Other)
}

/// Whether sphere `face` of `facts` across the pull is a ball corner to leave to the kernel's
/// draft with the rounds it joins: it meets every face beside it (`neighbours`) tangentially
/// (`creases`, those it doesn't, is empty), none of them is a freeform corner patch, and one of
/// them is a wall drafted here (`drafted`), a corner round along the pull. Its rounds across the
/// pull are judged on their own, and any one refused refuses the side, so it goes only with all
/// of them. One whose proved normals lean back is refused ([`leans_back`]). With none proved
/// (the kernel's bound for a sphere is a cone, too wide for a corner a quarter round across),
/// it's judged by its edges: a sphere's normals turn from the pull furthest at its point with
/// the normal against the pull, and nowhere else inside it, so where that point isn't on the
/// face (not [`Catch::FacesBack`]) they turn furthest on its edges, where they are those of the
/// rounds it meets tangentially. So it goes where every face beside it has proved normals that
/// don't lean back.
fn ball_corner_goes(facts: &[FaceFacts], face: usize, neighbours: &[usize], creases: &[usize], drafted: impl Fn(usize) -> bool) -> bool {
    let beside = || neighbours.iter().copied().filter(move |&g| g != face);
    facts.get(face).is_some_and(|f| f.shape == Shape::Sphere && matches!(f.lie, Lie::RoundAcross | Lie::Other))
        && creases.iter().all(|&g| g == face)
        && !beside().filter_map(|g| facts.get(g)).any(|g| g.shape == Shape::Other)
        && beside().any(drafted)
        && facts.get(face).is_some_and(|f| {
            let edges_upright =
                || beside().all(|g| facts.get(g).and_then(|g| g.normals).is_some_and(|[_, hi]| hi <= std::f64::consts::FRAC_PI_2 + UNDERCUT_SLACK));
            f.normals.is_some() || (f.catch != Catch::FacesBack && edges_upright())
        })
}

/// What the kernel's draft does with one side's rounds, read before drafting, as faces of that
/// side: the full rounds that follow the drafted walls (a new round tangent to both, its top
/// kept), and those a hole through their top holds ([`Why::TipHole`]), from
/// [`kernel::draft_full_rounds`]; any other full round can't follow. And the rounds that meet
/// another round along a crease or a freeform corner patch ([`meets_by_edges`], read from the
/// body's edges), which its draft can't take off and put back yet: never left to it
/// ([`follows_drafted_wall`]). And the tori that meet a face along an edge they aren't tangent
/// to (one trimmed or cut by the parting plane), whose section then doesn't end at two faces it
/// rounds into, or that run on smoothly into a face that isn't a round and has no proved normals
/// that stay upright ([`leans_back`], [`read_round`]). And the ball corners left to it with their rounds
/// ([`ball_corner_goes`]). And the rounds beside a freeform corner patch, refused as rounds that
/// can't follow even where they're inside rounds, where they meet the patch tangentially
/// ([`meets_a_corner_patch`]).
#[derive(Clone, Debug, Default, PartialEq)]
struct Rounds {
    following: BTreeSet<usize>,
    held: BTreeSet<usize>,
    meeting: BTreeSet<usize>,
    trimmed: BTreeSet<usize>,
    corners: BTreeSet<usize>,
    patched: BTreeSet<usize>,
}

/// Reads round `k` of `facts` across the pull into `rounds`, from the faces it shares an edge
/// with (`neighbours`) and those of them it meets along a crease (`creases`,
/// [`kernel::crease_neighbours`]); `drafted` says which faces are walls drafted here. A sphere is
/// a ball corner left to the kernel's draft or not ([`ball_corner_goes`]); a cylinder or a torus
/// meets another round it can't be left with ([`meets_by_edges`]), sits beside a freeform corner
/// patch it meets tangentially ([`meets_a_corner_patch`]), or is a torus whose normals the faces
/// beside it don't bound ([`leans_back`], `rounds.trimmed`).
///
/// A torus with no proved normals is judged by the faces it is tangent to (its `tangent` facts:
/// a coaxial cylinder, a plane square to its axis). It can't be told where it meets a face along
/// a crease (its section ends there), and where it runs on smoothly into a face those facts don't
/// record (a cone, a cylinder off its axis) that isn't a round judged on its own and has no proved
/// normals that stay upright: such a face, kept undrafted and leaning back, would let the torus
/// lean back unseen. A round across the pull beside it (a chain of rounds) is judged on its own,
/// and any one refused refuses the side.
fn read_round(facts: &[FaceFacts], k: usize, neighbours: &[usize], creases: &[usize], drafted: impl Fn(usize) -> bool, rounds: &mut Rounds) {
    use std::f64::consts::FRAC_PI_2;
    let Some(f) = facts.get(k) else { return };
    if f.shape == Shape::Sphere {
        if ball_corner_goes(facts, k, neighbours, creases, drafted) {
            rounds.corners.insert(k);
        }
        return;
    }
    let smooth: Vec<usize> = neighbours.iter().copied().filter(|g| *g != k && !creases.contains(g)).collect();
    let meets = meets_by_edges(facts, k, neighbours, creases);
    if meets.another {
        rounds.meeting.insert(k);
    }
    if meets_a_corner_patch(facts, k, &smooth) {
        rounds.patched.insert(k);
    }
    let unbounded = f.shape == Shape::Torus
        && smooth.iter().filter_map(|&g| facts.get(g)).any(|g| {
            let round = matches!(g.lie, Lie::RoundAcross | Lie::Other) && matches!(g.shape, Shape::Cylinder | Shape::Torus | Shape::Sphere);
            !round && !g.normals.is_some_and(|[_, hi]| hi <= FRAC_PI_2 + UNDERCUT_SLACK)
        });
    if (meets.trimmed || unbounded) && f.normals.is_none() {
        rounds.trimmed.insert(k);
    }
}

/// Whether face `i` of `facts` is a round the kernel's draft of the walls is left to put back
/// ([`follows_drafted_wall`]), or a ball corner among such rounds (`rounds.corners`), and meets
/// no other round it can't take off (`rounds.meeting`). Whether it leans back is asked apart.
fn left_to_the_kernel(facts: &[FaceFacts], i: usize, angle: f64, kept: &BTreeSet<usize>, rounds: &Rounds) -> bool {
    !rounds.meeting.contains(&i) && (rounds.corners.contains(&i) || follows_drafted_wall(facts, i, angle, kept))
}

/// The tori across the pull of one side (`facts`, its faces' facts), not kept, whose proved range
/// of normals straddles the undercut threshold (a quarter turn and [`UNDERCUT_SLACK`]): the range
/// is a bound, which reaches past the threshold where a round meets an upright face (a boss's top
/// round, from straight up to square to the pull, reads 0° to 90.37° on the kernel since
/// d063c1be74, #40694). Where such a torus meets two faces tangentially along its edges, each with
/// a proved range within the threshold, its normals run between theirs in each section
/// ([`leans_back`]), so it doesn't lean back: its range is taken as not proved, and it's judged
/// by those faces, as in 0.72.0. One with fewer such faces (a torus running on into another
/// round, as in a flared knob), or with one that leans back, keeps its range: an undercut, as on
/// main.
fn tori_within_their_faces(facts: &mut [FaceFacts], kept: &BTreeSet<usize>) {
    use std::f64::consts::FRAC_PI_2;
    let threshold = FRAC_PI_2 + UNDERCUT_SLACK;
    let upright = |g: usize| facts.get(g).is_some_and(|g| g.normals.is_some_and(|[_, hi]| hi <= threshold));
    let within: Vec<usize> = facts
        .iter()
        .enumerate()
        .filter(|&(i, f)| {
            let beside: BTreeSet<usize> = f.tangent.iter().filter(|t| t.shares_edge && t.face != i).map(|t| t.face).collect();
            !kept.contains(&i)
                && matches!(f.lie, Lie::RoundAcross | Lie::Other)
                && f.shape == Shape::Torus
                && f.catch == Catch::Free
                && f.normals.is_some_and(|[lo, hi]| lo <= threshold && hi > threshold)
                && beside.len() >= 2
                && beside.iter().all(|&g| upright(g))
        })
        .map(|(i, _)| i)
        .collect();
    for i in within {
        if let Some(f) = facts.get_mut(i) {
            f.normals = None;
        }
    }
}

/// What the kernel proves (`kernel::normals_past`) about the freeform faces of one side `body`
/// (`facts`, its faces' facts against `pull`) whose proved range of normals can't settle their
/// draft at `angle`: not kept (`kept`), a spline caught by nothing, with a range that doesn't
/// show the angle everywhere or no range at all (a long swept net past the range's own work
/// bound: the tube of #35612's QA). Those whose range reaches past the undercut threshold, or
/// that have none, are asked whether a point of them leans back past it; the rest of them,
/// whether a point has less than the angle. By face; `None` for a face not asked about (and an
/// empty list when none is).
///
/// # Errors
/// The kernel's, as [`kernel::normals_past`] gives them (a cancel among them).
fn freeform_proofs(body: &kernel::Body, facts: &[FaceFacts], pull: &Pull, angle: f64, kept: &BTreeSet<usize>) -> Result<Vec<Option<Proved>>> {
    use std::f64::consts::FRAC_PI_2;
    let hi = |i: usize| facts.get(i).and_then(|f| f.normals).map(|[_, hi]| hi);
    let asked: Vec<usize> = facts
        .iter()
        .enumerate()
        .filter(|&(i, f)| {
            !kept.contains(&i)
                && matches!(f.lie, Lie::RoundAcross | Lie::Other)
                && f.shape == Shape::Other
                && f.catch == Catch::Free
                // no range at all is asked too: the range has its own work bound, which a long
                // swept net passes (a tube along a curve), where the kernel's answer has its own
                && hi(i).is_none_or(|hi| !has_angle(hi, angle))
        })
        .map(|(i, _)| i)
        .collect();
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    let mut proved: Vec<Option<Proved>> = vec![None; facts.len()];
    let back: Vec<usize> = asked.iter().copied().filter(|&i| hi(i).is_none_or(|hi| hi > FRAC_PI_2 + UNDERCUT_SLACK)).collect();
    let mut leaning = BTreeSet::new();
    if !back.is_empty() {
        let found = kernel::normals_past(body, &back, pull, FRAC_PI_2 + UNDERCUT_SLACK)?;
        for (j, &i) in back.iter().enumerate() {
            // (an answer missing is one not proved)
            if matches!(found.get(j), Some(NormalsPast::Somewhere { .. })) {
                leaning.insert(i);
                if let Some(slot) = proved.get_mut(i) {
                    *slot = Some(Proved { leans_back: true, short: NormalsPast::Unknown });
                }
            }
        }
    }
    let rest: Vec<usize> = asked.into_iter().filter(|i| !leaning.contains(i)).collect();
    if !rest.is_empty() {
        // past the quarter turn less the angle is less than the angle; the slack as `has_angle`
        // has it, and never a quarter turn itself (an upright face never has the angle)
        let short_of = (FRAC_PI_2 - angle + DRAFT_SLACK).min(FRAC_PI_2 - 2.0 * DRAFT_SLACK);
        let found = kernel::normals_past(body, &rest, pull, short_of)?;
        for (j, &i) in rest.iter().enumerate() {
            let short = found.get(j).copied().unwrap_or(NormalsPast::Unknown);
            if let Some(slot) = proved.get_mut(i) {
                *slot = Some(Proved { leans_back: false, short });
            }
        }
    }
    Ok(proved)
}

/// How the draft treats each face of one side of the body (`facts`, its faces' facts against
/// the pull on that side), drafted at `angle` (radians), `kept` its faces kept exactly as drawn.
///
/// Refused: a kept face tangent to a drafted wall it meets; a wall cone that leans back, or
/// leans away by less than the angle; a ring cut through its axis beside a drafted plane; a
/// plane across the pull that hangs over material; and any face that is neither a wall, left
/// alone nor cut through its axis, unless it already has the angle's draft everywhere (a
/// tapered plane, a cone, a dome) or is a round riding drafted planes.
// (the unit tests' entry: no freeform face proved)
#[cfg(test)]
fn sort_side(facts: &[FaceFacts], angle: f64, kept: &BTreeSet<usize>) -> Sorted {
    sort_side_with(facts, angle, kept, &[])
}

// (the rounds' unit tests' entry: the side's rounds read, no freeform face proved)
#[cfg(test)]
fn sort_side_rounds(facts: &[FaceFacts], angle: f64, kept: &BTreeSet<usize>, rounds: &Rounds) -> Sorted {
    sort_side_with_rounds(facts, angle, kept, rounds, &[])
}

/// What the kernel proves about a freeform face whose proved range of normals can't settle its
/// draft ([`freeform_proofs`]): whether a point of it leans back past the undercut threshold
/// (0.01°), and, if not, whether a point of it has less than the draft angle.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Proved {
    /// A point of it leans back toward the parting plane by more than [`UNDERCUT_SLACK`].
    leans_back: bool,
    /// Whether its normals turn past the draft angle's quarter turn less the angle anywhere (a
    /// point with less than the angle): `Nowhere` is a face that has the angle everywhere.
    short: NormalsPast,
}

/// How the draft treats each face of one side (as `sort_side` did before #35612), with what the
/// kernel proves about some freeform faces (`proved`, by face, `None`
/// for a face not asked about): an undercut only where a point of the face leans back past
/// 0.01° (#35612: the range of a freeform face's normals is a bound, which reaches past the
/// quarter turn by up to about a degree where the face is square to the pull, a 0° wall, so it
/// can't prove one); else refused as a freeform face with too little draft where a point has
/// less than the angle, not refused where none has, and "can't be checked" where neither is
/// proved.
///
/// No rounds are read here: [`sort_side_with_rounds`] with none (the unit tests' entry; `side_of`
/// reads the side's rounds).
#[cfg(test)]
fn sort_side_with(facts: &[FaceFacts], angle: f64, kept: &BTreeSet<usize>, proved: &[Option<Proved>]) -> Sorted {
    sort_side_with_rounds(facts, angle, kept, &Rounds::default(), proved)
}

/// [`sort_side_with`], with the side's rounds read from the body (`rounds`). Beside the faces
/// [`sort_side_with`] leaves alone, a face isn't refused if it is a full round the kernel's draft
/// makes follow the drafted walls (`rounds`, whose held rounds are refused), a round tangent to a
/// drafted wall ([`follows_drafted_wall`], left to the kernel's draft unless it leans back toward
/// the plane or meets another round, `rounds.meeting`) or a ball corner among such rounds
/// (`rounds.corners`, left to it unless it leans back).
fn sort_side_with_rounds(facts: &[FaceFacts], angle: f64, kept: &BTreeSet<usize>, rounds: &Rounds, proved: &[Option<Proved>]) -> Sorted {
    use std::f64::consts::FRAC_PI_2;
    let lie = |i: usize| facts.get(i).map_or(Lie::Other, |f| f.lie);
    let wall = |i: usize| lie(i) == Lie::Along && !kept.contains(&i);
    let mut refused = Vec::new();
    for (i, f) in facts.iter().enumerate() {
        let hi = f.normals.map(|[_, hi]| hi);
        if kept.contains(&i) {
            // A kept face tangent to a wall that is drafted can't stay as drawn (the draft
            // rebuilds or loses the tangent edge).
            if f.tangent.iter().any(|t| t.shares_edge && wall(t.face)) {
                refused.push((i, Why::KeptTangent));
            }
            continue;
        }
        match f.lie {
            // A wall cone about the pull drafted before: kept when it has the angle, refused
            // when it leans back or leans away by less.
            Lie::Along if f.shape == Shape::Cone => match hi {
                Some(hi) if hi > FRAC_PI_2 + UNDERCUT_SLACK => refused.push((i, Why::Undercut)),
                Some(hi) if !has_angle(hi, angle) => refused.push((i, Why::DraftedLess)),
                _ => {}
            },
            Lie::Along => {}
            // A ring left alone (natural draft) that a drafted plane is tangent to can't stay put
            // while that plane tilts, and can't follow it: a boss's top round parted through its
            // axis.
            Lie::CutThroughAxis => {
                // A hole or inside round (the material outside it) cut through its axis is left
                // as drawn too, as it always was: a core pulled along its axis frees it. The
                // report names it as one that may need a core (`PartingDraftReport::may_need_core`),
                // where a hole off the plane is refused (bherbruck's review of #32671, 12-23).
                // only a wall it meets along an edge: one tangent to its surface elsewhere on the
                // body tilts without breaking anything of it
                let beside_a_wall = f.shape == Shape::Torus
                    && f.tangent.iter().any(|t| t.shares_edge && wall(t.face) && facts.get(t.face).is_some_and(|g| g.shape == Shape::Plane));
                if beside_a_wall {
                    refused.push((i, Why::TooLittle));
                }
            }
            // A face square to the pull that faces back at the plane over material: an undercut.
            Lie::Across => {
                if f.catch == Catch::Overhang {
                    refused.push((i, Why::Undercut));
                }
            }
            Lie::RoundAcross | Lie::Other => {
                if let Some(p) = proved.get(i).copied().flatten() {
                    match (p.leans_back, p.short) {
                        (true, _) => refused.push((i, Why::Undercut)),
                        // it has the angle everywhere: kept as it is, as a tapered plane is
                        (false, NormalsPast::Nowhere) => {}
                        (false, NormalsPast::Somewhere { .. }) => refused.push((i, Why::Freeform)),
                        (false, NormalsPast::Unknown) => refused.push((i, Why::Unproved)),
                    }
                    continue;
                }
                let why = if rounds.held.contains(&i) {
                    Why::TipHole
                } else if hi.is_some_and(|hi| has_angle(hi, angle)) || rides_drafted_planes(facts, i, angle, hi) || rounds.following.contains(&i) {
                    continue;
                } else if rides_drafted_planes(facts, i, LEANS_AWAY, hi) {
                    // A round riding planes that lean away, but by less than the angle: already
                    // tilted, not a round to add after.
                    Why::DraftedLess
                } else if f.shape == Shape::Plane && f.normals.is_some_and(|[lo, hi]| (0.5 * (lo + hi) - FRAC_PI_2).abs() < UNDERCUT_SLACK) {
                    Why::NearlySquare
                } else if f.catch != Catch::FacesBack && !leans_back(facts, i, hi, rounds) && left_to_the_kernel(facts, i, angle, kept, rounds) {
                    // a round the kernel's draft puts back against the drafted walls (a concave
                    // root round too, read as an inside round): left to it
                    continue;
                } else if f.catch == Catch::Hole && !rounds.patched.contains(&i) {
                    Why::HoleAcross
                } else if f.catch == Catch::FacesBack || hi.is_some_and(|hi| hi > FRAC_PI_2 + UNDERCUT_SLACK) {
                    Why::Undercut
                } else if hi.is_some() {
                    if f.shape == Shape::Plane { Why::DraftedLess } else { Why::TooLittle }
                } else if matches!(f.shape, Shape::Cylinder | Shape::Torus) {
                    // A round held as a blend has no bounded normals, but it meets its wall
                    // tangentially: no draft there.
                    Why::TooLittle
                } else {
                    Why::Unproved
                };
                refused.push((i, why));
            }
        }
    }
    if !refused.is_empty() {
        return Sorted { refused, done: Vec::new() };
    }
    let done = facts
        .iter()
        .enumerate()
        .map(|(i, f)| match f.lie {
            _ if kept.contains(&i) => Done::Kept,
            Lie::Along if has_draft(facts, i, angle) => Done::KeptTaper,
            Lie::Along => Done::Drafted,
            Lie::CutThroughAxis => Done::NaturalDraft,
            Lie::Across => Done::LeftAlone,
            // the kernel's draft gives it a new round, however this side read it
            Lie::RoundAcross | Lie::Other if rounds.following.contains(&i) => Done::Follows,
            // left to the kernel's draft past the refusals above, unless it already has the angle
            Lie::RoundAcross | Lie::Other
                if !f.normals.is_some_and(|[_, hi]| has_angle(hi, angle))
                    && !rides_drafted_planes(facts, i, angle, f.normals.map(|[_, hi]| hi))
                    && left_to_the_kernel(facts, i, angle, kept, rounds) =>
            {
                Done::FollowsWall
            }
            // past the refusals: it already has the angle's draft (a tapered plane, a dome, a
            // round riding drafted planes)
            Lie::RoundAcross | Lie::Other => Done::KeptTaper,
        })
        .collect();
    Sorted { refused, done }
}

/// Whether Parting Draft could come before feature `f`, so that its faces come after the draft:
/// a fillet or chamfer, a hole, or a cut. Any other feature (one that makes or joins material,
/// such as an extrude, a cylinder, a boss, a rib, a pattern or a mirror) shapes the body: coming
/// before it would leave its faces undrafted.
fn goes_after_the_draft(f: &Feature) -> bool {
    matches!(
        f.kind,
        crate::FeatureKind::Fillet { .. }
            | crate::FeatureKind::Chamfer { .. }
            | crate::FeatureKind::VertexChamfer { .. }
            | crate::FeatureKind::Hole { .. }
    ) || crate::eval::feature_operation(f) == Some(crate::Operation::Cut)
}

/// Whether feature `f` shapes the body: one Parting Draft can't come before ([`goes_after_the_draft`]).
fn shapes_the_body(f: &Feature) -> bool {
    !goes_after_the_draft(f)
}

/// The feature of `doc` that made a face of `mb` named `name` (`F15:side`), where it stands in the
/// History, and whether Parting Draft could move before it: a feature after the body's own one
/// that goes after the draft ([`goes_after_the_draft`]), with no feature after it that shapes the
/// body and left faces on it (moving before it brings those after the draft too, undrafted). The
/// body's own feature, a feature that shapes the body and one before the body (a side of an
/// earlier split) can't be gone before.
fn made_by(doc: &Document, mb: &ModelBody, name: &str) -> Option<(usize, String, bool)> {
    let id = feature_id(name)?;
    let at = doc.features.iter().position(|f| f.id == id)?;
    let feature = doc.features.get(at)?;
    let body_at = doc.features.iter().position(|f| f.id == mb.feature);
    let later = body_at.is_some_and(|b| {
        at > b && goes_after_the_draft(feature) && {
            let on_body: BTreeSet<u64> = crate::naming::face_names(mb).iter().filter_map(|n| feature_id(n)).collect();
            !doc.features.iter().skip(at + 1).any(|g| on_body.contains(&g.id) && shapes_the_body(g))
        }
    });
    Some((at, feature.name.clone(), later))
}

/// The id of the feature a face named `name` (`F15:side`) was made by.
fn feature_id(name: &str) -> Option<u64> {
    name.strip_prefix('F')?.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// The features faces named `names` were made by that Parting Draft could move before, in
/// History order, and whether some face came from a feature it can't (the body's own, a join,
/// one before the body, or none the design has).
fn some_later(doc: &Document, mb: &ModelBody, names: &[String]) -> (Vec<String>, bool) {
    let mut later: Vec<(usize, String)> = Vec::new();
    let mut others = false;
    for name in names {
        match made_by(doc, mb, name) {
            Some((at, feature, true)) => {
                if !later.iter().any(|(a, _)| *a == at) {
                    later.push((at, feature));
                }
            }
            _ => others = true,
        }
    }
    later.sort();
    (later.into_iter().map(|(_, f)| f).collect(), others)
}

/// Names joined as a list reads: "A", "A and B", "A, B and C".
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What can be done about rounds that can't follow the drafted walls, by the features that made
/// them, each list in History order: a later feature's (a Fillet's) rounds come after the draft
/// once Parting Draft moves before it (`later`); a corner round of the body's own feature or a
/// join can be drawn square there and rounded after the draft (`square`); a full round of one
/// (between two walls) must get smaller to follow them, which no advice helps (`full`); a round
/// whose feature the design doesn't have is told nothing either (`unnamed`).
#[derive(Default, Debug, Clone, PartialEq)]
pub(crate) struct RoundsAdvice {
    pub(crate) later: Vec<String>,
    pub(crate) square: Vec<String>,
    pub(crate) full: Vec<String>,
    pub(crate) unnamed: bool,
}

/// The [`RoundsAdvice`] for faces `faces` of `mb`: each its name and whether it is a full round
/// (the kernel's `full_round` fact).
pub(crate) fn rounds_advice(doc: &Document, mb: &ModelBody, faces: &[(String, bool)]) -> RoundsAdvice {
    let (mut later, mut square, mut full): (Vec<(usize, String)>, Vec<(usize, String)>, Vec<(usize, String)>) = Default::default();
    let mut unnamed = false;
    for (name, full_round) in faces {
        let list = match made_by(doc, mb, name) {
            Some((at, feature, true)) => Some((&mut later, at, feature)),
            Some((at, feature, false)) if *full_round => Some((&mut full, at, feature)),
            Some((at, feature, false)) => Some((&mut square, at, feature)),
            None => None,
        };
        match list {
            Some((list, at, feature)) => {
                if !list.iter().any(|(a, _)| *a == at) {
                    list.push((at, feature));
                }
            }
            None => unnamed = true,
        }
    }
    let names = |mut l: Vec<(usize, String)>| -> Vec<String> {
        l.sort();
        l.into_iter().map(|(_, f)| f).collect()
    };
    RoundsAdvice { later: names(later), square: names(square), full: names(full), unnamed }
}

/// [`RoundsAdvice`] `r` as the refusal's words say it, sentence for sentence as its list does.
fn rounds_words(r: &RoundsAdvice) -> String {
    let mut said = Vec::new();
    if !r.later.is_empty() {
        said.push(format!("move Parting Draft before {} in the History, so the rounds come after it", and_list(&r.later)));
    }
    if !r.square.is_empty() {
        said.push(format!("draw these corners square in {}, then round them after the draft", and_list(&r.square)));
    }
    if !r.full.is_empty() || r.unnamed {
        said.push(if said.is_empty() {
            "these can't follow the drafted walls yet".to_string()
        } else if r.full.is_empty() {
            "the others can't follow the drafted walls yet".to_string()
        } else {
            format!("those from {} can't follow the drafted walls yet", and_list(&r.full))
        });
    }
    said.join("; ")
}

/// What to do about faces `faces` (each its name and whether it is a full round) refused for
/// `why` (of `mb`, drafted at `angle`): the advice the refusal's list gives under that reason,
/// sentence for sentence.
fn advice(doc: &Document, mb: &ModelBody, why: Why, faces: &[(String, bool)], angle: f64) -> String {
    let names: Vec<String> = faces.iter().map(|(n, _)| n.clone()).collect();
    let rounds = names.iter().all(|n| crate::naming::blend_sides(n).is_some());
    match why {
        Why::Undercut => "keep undrafted if cored, or if the mold won't lock the pattern; otherwise check the parting plane".into(),
        Why::KeptTangent => {
            let listed = if faces.len() == 1 { "the listed face" } else { "the listed faces" };
            format!("remove {listed} from Keep undrafted, or add the walls next to {listed} to Keep undrafted")
        }
        Why::HoleAcross => "keep undrafted".into(),
        Why::DraftedLess => format!("give them at least {} where they're made: their sketch or an earlier draft", degrees(angle)),
        Why::NearlySquare => "make them exactly along the pull where they're made".into(),
        // the feature to build draft into, named where one feature made every face listed
        Why::Freeform => {
            let mut made: Vec<String> = Vec::new();
            let mut unnamed = false;
            for name in &names {
                match made_by(doc, mb, name) {
                    Some((_, feature, _)) if !made.contains(&feature) => made.push(feature),
                    Some(_) => {}
                    None => unnamed = true,
                }
            }
            let into = match made.as_slice() {
                [one] if !unnamed => one.clone(),
                _ => "the features that made them".to_string(),
            };
            format!("Parting Draft can't tilt freeform faces: keep undrafted if they draw from the mold, otherwise build draft into {into}")
        }
        Why::TooLittle => rounds_words(&rounds_advice(doc, mb, faces)),
        Why::TipHole => "make the hole smaller, or draft at a smaller angle".into(),
        // Faces of later rounds (a Fillet's) that can't be checked get the advice the rounds'
        // other faces get.
        Why::Unproved => match some_later(doc, mb, &names) {
            (later, false) if rounds && !later.is_empty() => {
                format!("move Parting Draft before {} in the History, so the rounds come after it", and_list(&later))
            }
            _ => "draft these faces by hand".into(),
        },
    }
}

/// The reasons a face is refused, in the order a refusal lists them.
const WHYS: [Why; 9] = [
    Why::Undercut,
    Why::KeptTangent,
    Why::HoleAcross,
    Why::DraftedLess,
    Why::NearlySquare,
    Why::Freeform,
    Why::TooLittle,
    Why::TipHole,
    Why::Unproved,
];

/// `refused` (faces by index, `names` the body's face names) with every round (a Fillet's or a
/// Chamfer's face, by its name) refused as a freeform face with too little draft refused instead
/// as a round that can't follow: it gets the rounds' advice (move the draft before it), not that
/// of a freeform face to shape with draft where it's made, which a Fillet can't do.
fn rounds_as_rounds(names: &[String], refused: &[(usize, Why)]) -> Vec<(usize, Why)> {
    refused
        .iter()
        .map(|&(k, why)| match why {
            Why::Freeform if names.get(k).is_some_and(|n| crate::naming::blend_sides(n).is_some()) => (k, Why::TooLittle),
            _ => (k, why),
        })
        .collect()
}

/// The refusal of faces `refused` of `mb` (faces of the body before the feature): its words are
/// [`refusal_message`]'s, and it carries the faces, grouped by why, for the dialog to list and
/// light. In each group the rows follow the History (the feature that made each face), then the
/// body's face order. Rounds that can't follow carry what [`rounds_advice`] says of them, and
/// faces of a later Fillet's rounds that can't be checked name the Fillet to move before, as the
/// words do ([`advice`]); no other group names a feature.
fn refusal_details(
    doc: &Document,
    mb: &ModelBody,
    refused: &[(usize, Why)],
    angle: f64,
    mb_facts: &[FaceFacts],
) -> (String, Vec<crate::RefusedGroup>) {
    let names = crate::naming::face_names(mb);
    let refused = rounds_as_rounds(&names, refused);
    let refused = refused.as_slice();
    let mut groups = Vec::new();
    for why in WHYS {
        let mut rows: Vec<(usize, usize, crate::RefusedFace)> = Vec::new();
        let mut group_names = Vec::new();
        let mut flagged = Vec::new();
        for &(k, _) in refused.iter().filter(|(_, w)| *w == why) {
            let name = names.get(k).cloned().unwrap_or_else(|| format!("face {k}"));
            let made = made_by(doc, mb, &name);
            let mut kind = crate::refused_faces::kind_of(mb_facts.get(k), &name);
            // An inside round drawn as an arc in a profile is a round, not a hole: a hole is a
            // whole circle there, or a cut's, a hole's or a tube's bore.
            if kind == crate::RefusedKind::HoleWall
                && made.as_ref().and_then(|(at, ..)| doc.features.get(*at)).is_some_and(|f| side_of_an_arc(doc, f, &name))
            {
                kind = crate::RefusedKind::Round;
            }
            let at = made.as_ref().map_or(0, |(at, ..)| *at);
            group_names.push(name.clone());
            flagged.push((name.clone(), mb_facts.get(k).is_some_and(|f| f.full_round)));
            rows.push((at, k, crate::RefusedFace { face: k, feature: made.map(|(_, f, _)| f), kind, name }));
        }
        if rows.is_empty() {
            continue;
        }
        rows.sort_by_key(|(at, k, _)| (*at, *k));
        let mut group =
            crate::RefusedGroup { why: refused_why(why), faces: Vec::new(), move_before: Vec::new(), draw_square: Vec::new(), cannot_follow: None };
        match why {
            Why::TooLittle => {
                let r = rounds_advice(doc, mb, &flagged);
                group.move_before = r.later;
                group.draw_square = r.square;
                group.cannot_follow = (!r.full.is_empty() || r.unnamed).then_some(r.full);
            }
            Why::Unproved => {
                let (later, others) = some_later(doc, mb, &group_names);
                let rounds = group_names.iter().all(|n| crate::naming::blend_sides(n).is_some());
                if rounds && !others {
                    group.move_before = later;
                }
            }
            _ => {}
        }
        group.faces = rows.into_iter().map(|(.., f)| f).collect();
        groups.push(group);
    }
    let message = refusal_message(doc, mb, refused, angle, mb_facts);
    (message, groups)
}

fn refusal_error(mb: &ModelBody, message: String, head: crate::RefusedHead, groups: Vec<crate::RefusedGroup>) -> DocError {
    let faces = crate::RefusedFaces { body: mb.name.clone(), head, groups };
    DocError::RefusedFaces { message, faces: Box::new(faces), code: None }
}

/// Enlarge's walls running into each other ([`refusal`]'s `message`), listed under the error,
/// reason and advice every refusal of faces has. Where the kernel names a face of `mb` (`face`: the
/// face whose moved outline crossed), it is listed; the kernel doesn't say which feature grows
/// into which, so the face is one involved, not the cause: the list says at least one feature
/// grows into another there. Where it names none, or the face isn't one of `mb`'s, the group lists
/// no face and its advice doesn't point at one.
fn grows_into(doc: &Document, mb: &ModelBody, face: Option<usize>, angle: f64, message: String, mb_facts: &[FaceFacts]) -> DocError {
    let listed = face.map(|face| {
        let names = crate::naming::face_names(mb);
        let name = names.get(face).cloned().unwrap_or_else(|| format!("face {face}"));
        let feature = made_by(doc, mb, &name).map(|(_, f, _)| f);
        let kind = crate::refused_faces::kind_of(mb_facts.get(face), &name);
        crate::RefusedFace { face, feature, kind, name }
    });
    let group = crate::RefusedGroup {
        why: grows_into_why(face.map(|face| mb_facts.get(face))),
        faces: listed.into_iter().collect(),
        move_before: Vec::new(),
        draw_square: Vec::new(),
        cannot_follow: None,
    };
    let faces = crate::RefusedFaces { body: mb.name.clone(), head: crate::RefusedHead::Enlarge { degrees: angle.to_degrees() }, groups: vec![group] };
    DocError::RefusedFaces { message, faces: Box::new(faces), code: None }
}

/// What the dialog's head says the refused faces were asked to do: kept undrafted when every
/// group is of faces picked in Keep undrafted that can't stay as drawn ("Can't keep 2 faces
/// undrafted."), else drafted at `angle`, which a list that also has faces to draft is about.
fn refused_head(groups: &[crate::RefusedGroup], angle: f64) -> crate::RefusedHead {
    if !groups.is_empty() && groups.iter().all(|g| g.why == crate::RefusedWhy::KeptTangent) {
        crate::RefusedHead::Keep
    } else {
        crate::RefusedHead::Draft { degrees: angle.to_degrees() }
    }
}

/// Why Enlarge's walls running into each other are listed: at a floor the face `listed` (its
/// facts) is, at another face, or with no face listed (`None`).
fn grows_into_why(listed: Option<Option<&FaceFacts>>) -> crate::RefusedWhy {
    match listed {
        None => crate::RefusedWhy::GrowsIntoUnlisted,
        Some(facts) if a_floor(facts) => crate::RefusedWhy::GrowsIntoOnFloor,
        Some(_) => crate::RefusedWhy::GrowsInto,
    }
}

/// Whether a face (its `facts`) is a floor features stand on: a plane square to the pull, a top
/// or a bottom, which the walls growing into each other rise from.
fn a_floor(facts: Option<&FaceFacts>) -> bool {
    facts.is_some_and(|f| f.lie == Lie::Across && f.shape == Shape::Plane)
}

/// Whether the face named `name` is a side of feature `f`'s profile drawn by an arc of its sketch
/// (`F<n>:side:<arc>`, an extrude's or a revolve's): an inside round drawn in the profile, where a
/// hole would be a whole circle or another feature's cut. Its name is compared whole with each
/// arc's side name (pieces and a copy's suffix set aside), so any curve id reads right.
fn side_of_an_arc(doc: &Document, f: &Feature, name: &str) -> bool {
    let sketch = match &f.kind {
        crate::FeatureKind::Extrude { sketch, .. } | crate::FeatureKind::Revolve { sketch, .. } => *sketch,
        _ => return false,
    };
    let stem = crate::naming::strip_piece(name);
    let stem = stem.split_once("@F").map_or(stem, |(s, _)| s);
    doc.sketch(sketch.0).is_ok_and(|s| {
        s.curves.iter().any(|c| matches!(c.kind, solidcraft_sketch::CurveKind::Arc { .. }) && stem == format!("F{}:side:{}", f.id, c.id))
    })
}

/// Whether Parting Draft's refusal of `faces` is one a certified run gives again: every face is
/// kept but tangent to a drafted wall ([`Why::KeptTangent`]: how the surfaces lie and touch) or a
/// plane nearly square to the pull ([`Why::NearlySquare`]: a plane's normal, exact), facts no
/// proof reads. The other reasons read a curved face's proved normals ([`FaceFacts::normals`]),
/// which the proofs may tighten, lose or fail on (C30), so their refusals are run again certified.
pub(crate) fn proofs_cannot_change_refusal(faces: &crate::RefusedFaces) -> bool {
    !faces.groups.is_empty() && faces.groups.iter().all(|g| matches!(g.why, crate::RefusedWhy::KeptTangent | crate::RefusedWhy::NearlySquare))
}

/// Why a face is refused, as the refusal's list says it.
fn refused_why(why: Why) -> crate::RefusedWhy {
    match why {
        Why::Undercut => crate::RefusedWhy::Undercut,
        Why::KeptTangent => crate::RefusedWhy::KeptTangent,
        Why::HoleAcross => crate::RefusedWhy::HoleAcross,
        Why::DraftedLess => crate::RefusedWhy::DraftedLess,
        Why::NearlySquare => crate::RefusedWhy::NearlySquare,
        Why::Freeform => crate::RefusedWhy::FreeformLess,
        Why::TooLittle => crate::RefusedWhy::TooLittle,
        Why::TipHole => crate::RefusedWhy::TipHole,
        Why::Unproved => crate::RefusedWhy::Unproved,
    }
}

/// The refusal for faces `refused` of `mb` (faces of the body before the feature), grouped by
/// why and by the feature that made them, with a few short names and what to do: the same
/// advice as the refusal's list ([`advice`]).
fn refusal_message(doc: &Document, mb: &ModelBody, refused: &[(usize, Why)], angle: f64, mb_facts: &[FaceFacts]) -> String {
    let names = crate::naming::face_names(mb);
    let deg = degrees(angle);
    let mut parts = Vec::new();
    for why in WHYS {
        let faces: Vec<String> =
            refused.iter().filter(|(_, w)| *w == why).map(|&(k, _)| names.get(k).cloned().unwrap_or_else(|| format!("face {k}"))).collect();
        if faces.is_empty() {
            continue;
        }
        // by feature, in timeline order of first appearance
        let mut by_feature: Vec<(String, usize)> = Vec::new();
        for f in &faces {
            let feat = made_by(doc, mb, f).map_or_else(|| "an earlier feature".to_string(), |(_, n, _)| n);
            match by_feature.iter_mut().find(|(n, _)| *n == feat) {
                Some((_, c)) => *c += 1,
                None => by_feature.push((feat, 1)),
            }
        }
        let from = by_feature.iter().map(|(f, c)| format!("{c} from {f}")).collect::<Vec<_>>().join(", ");
        let shown = faces.iter().take(3).map(|f| short_name(f)).collect::<Vec<_>>().join(", ");
        let more = if faces.len() > 3 { ", …" } else { "" };
        let one = faces.len() == 1;
        let what = match why {
            Why::Undercut => {
                if one {
                    "has negative draft (an undercut)"
                } else {
                    "have negative draft (undercuts)"
                }
            }
            Why::HoleAcross => {
                if one {
                    "is a hole or inside round that may need a core"
                } else {
                    "are holes or inside rounds that may need a core"
                }
            }
            Why::DraftedLess => {
                if one {
                    "already leans away, but by less than the angle"
                } else {
                    "already lean away, but by less than the angle"
                }
            }
            Why::Freeform => {
                if one {
                    "is a freeform face with less than the draft angle"
                } else {
                    "are freeform faces with less than the draft angle"
                }
            }
            Why::TooLittle => {
                if one {
                    "has less than the draft angle and can't follow the drafted walls yet"
                } else {
                    "have less than the draft angle and can't follow the drafted walls yet"
                }
            }
            Why::TipHole => {
                if one {
                    "can't follow the drafted walls: the hole through its top is wider than the drafted round"
                } else {
                    "can't follow the drafted walls: the hole through their top is wider than the drafted round"
                }
            }
            Why::KeptTangent => {
                if one {
                    "is tangent to a drafted wall and can't be kept undrafted"
                } else {
                    "are tangent to a drafted wall and can't be kept undrafted"
                }
            }
            Why::NearlySquare => {
                if one {
                    "is almost, but not exactly, along the pull (within 0.01°)"
                } else {
                    "are almost, but not exactly, along the pull (within 0.01°)"
                }
            }
            Why::Unproved => "can't be checked for draft",
        };
        let flagged: Vec<(String, bool)> = refused
            .iter()
            .filter(|(_, w)| *w == why)
            .zip(&faces)
            .map(|(&(k, _), name)| (name.clone(), mb_facts.get(k).is_some_and(|f| f.full_round)))
            .collect();
        let advice = advice(doc, mb, why, &flagged, angle);
        parts.push(format!("{} {what} ({from}: {shown}{more}): {advice}", faces.len()));
    }
    let total = refused.len();
    let head = if total == 1 { format!("can't draft one face at {deg}") } else { format!("can't draft {total} faces at {deg}") };
    format!("{head}: {}", parts.join("; "))
}

/// Error `e` of feature `f`, with the bodies to pick named where it is an unknown body that a
/// Parting Draft's Split body changed (F3): turned on, the body named is now its two sides;
/// turned off, a side named is the body again. A later feature aimed at the old name is refused
/// and told the names there are now (`st`, the bodies before `f`). It never guesses: any other
/// error, and an unknown body no Parting Draft before `f` split or joined, stays as it is.
pub(crate) fn name_body_choices(doc: &Document, f: &Feature, st: &ModelState, e: DocError) -> DocError {
    let DocError::Unknown(what) = &e else { return e };
    let Some(name) = what.strip_prefix("body `").and_then(|w| w.strip_suffix('`')) else { return e };
    let partings: Vec<&Feature> = doc
        .features
        .iter()
        .take_while(|g| g.id != f.id)
        .filter(|g| !g.suppressed && matches!(g.kind, crate::FeatureKind::PartingDraft { .. }))
        .collect();
    // Split on: the sides a Parting Draft made from the body named.
    let mut choices: Vec<String> = st
        .bodies
        .iter()
        .filter(|b| b.split_from.as_deref() == Some(name) && partings.iter().any(|g| g.id == b.feature))
        .map(|b| b.name.clone())
        .collect();
    // Split off: a side's name (as asked, or `<body> (pos)`, `<body> (neg)`) names the body it
    // was split from, which is whole again.
    if choices.is_empty() {
        let base = name.strip_suffix(" (pos)").or_else(|| name.strip_suffix(" (neg)"));
        for g in &partings {
            let crate::FeatureKind::PartingDraft { split: false, body, .. } = &g.kind else { continue };
            let was = match body {
                Some(b) if g.body_names.iter().any(|n| n == name) || base == Some(b.0.as_str()) => Some(b.0.clone()),
                None => base.map(str::to_string),
                Some(_) => None,
            };
            if let Some(was) = was.filter(|w| st.body(w).is_some() && !choices.contains(w)) {
                choices.push(was);
            }
        }
    }
    let pick = match choices.as_slice() {
        [] => return e,
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    };
    DocError::Unknown(format!("{what}: Split body in Parting Draft names the bodies here; pick {pick}"))
}

/// What Parting Draft did with each face of its body (the body before the feature), by face
/// name, from its last build: the reply lists them so a script or an agent sees what the tool
/// did without comparing face lists. A face the plane cut is listed once, under what it had done
/// on either side, in this order of precedence.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PartingDraftReport {
    /// Faces kept exactly as drawn (Keep undrafted).
    pub kept: Vec<String>,
    /// Walls tilted by the angle.
    pub drafted: Vec<String>,
    /// Full rounds remade to follow the walls drafted on both sides of them: a new round tangent
    /// to both drafted walls, its tip where it was.
    pub followed: Vec<String>,
    /// Faces that already had the angle's draft, kept as they were: tapered planes, cones
    /// drafted before, domes, and rounds riding drafted planes.
    pub kept_taper: Vec<String>,
    /// Rounds cut through their axis by the parting plane, which have natural draft, and holes
    /// and inside rounds cut through their axis, left as drawn.
    pub natural_draft: Vec<String>,
    /// Planes across the pull (tops, bottoms, faces in the parting plane), left as they were.
    pub left_alone: Vec<String>,
    /// The features, in History order, that made the holes and inside rounds the parting plane
    /// cuts through their axis (a bore, a groove inside one, a ball socket): left as drawn, among
    /// `natural_draft`, they may need a core ([`core_note`]).
    pub may_need_core: Vec<String>,
    /// The ledges the draft leaves where a feature left as drawn or kept undrafted is flush with a
    /// wall it drafts ([`Ledge`]): built for now, and said ([`ledge_warning`]; Bill's Q2, 12-26).
    pub ledges: Vec<Ledge>,
}

/// A feature left as drawn (natural draft, or a plane across the pull) or kept undrafted, flush
/// with walls Parting Draft drafts, so the draft leaves a ledge under it: a face of a drafted
/// wall's piece that now leans back toward the parting plane (a column on a pad, its side tangent
/// to the pad's flats, stands out past the flats as they tilt away under it). Filling the ledge
/// is later work (Bill's Q2, 12-26: fill the sliver and warn); for now the draft builds with it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Ledge {
    /// The feature that made the face left as it is (the column).
    pub feature: String,
    /// Whether that face is kept undrafted (Keep undrafted), else left as drawn.
    pub kept: bool,
    /// The drafted walls it is flush with, by face name.
    pub walls: Vec<String>,
    /// How many ledge faces the draft leaves under it.
    pub count: usize,
    /// The largest one's area, mm².
    pub largest_area: f64,
    /// A point of the largest one (its centre of area), mm.
    pub at: [f64; 3],
}

/// What the reply and the feature's History row warn of the ledges the draft leaves
/// ([`PartingDraftReport::ledges`]): "Cylinder1 is left as drawn and flush with F2:side:l1 and
/// F2:side:l2, which are drafted: the draft leaves 4 ledges under it, the largest 1.4e-4 mm² at
/// [0.111, 6.349, 9.523]". `None` when there are none.
pub fn ledge_warning(r: &PartingDraftReport) -> Option<String> {
    let area = |a: f64| if a >= 0.01 { format!("{a:.3}") } else { format!("{a:.1e}") };
    let said: Vec<String> = r
        .ledges
        .iter()
        .map(|l| {
            let how = if l.kept { "kept undrafted" } else { "left as drawn" };
            let which = if l.walls.len() == 1 { "which is drafted" } else { "which are drafted" };
            let ledges = if l.count == 1 { "a ledge".to_string() } else { format!("{} ledges", l.count) };
            let largest = if l.count == 1 { "" } else { ", the largest" };
            format!(
                "{} is {how} and flush with {}, {which}: the draft leaves {ledges} under it{largest} {} mm² at [{:.3}, {:.3}, {:.3}]",
                l.feature,
                and_list(&l.walls),
                area(l.largest_area),
                l.at[0],
                l.at[1],
                l.at[2]
            )
        })
        .collect();
    (!said.is_empty()).then(|| said.join("; "))
}

/// What the reply and the feature's History row say of the holes and inside rounds Parting Draft
/// left as drawn through their axis ([`PartingDraftReport::may_need_core`]): "Bore may need a
/// core: …". `None` when there are none.
pub fn core_note(r: &PartingDraftReport) -> Option<String> {
    (!r.may_need_core.is_empty()).then(|| {
        format!(
            "{} may need a core: holes and inside rounds the parting plane cuts through their axis are left as drawn.",
            and_list(&r.may_need_core)
        )
    })
}

/// The faces kept with their taper in `done` (faces of `mb`), for naming in a refusal: a few
/// short names and the features that made them ("F4:side:l2 from LongWalls").
fn kept_names(doc: &Document, mb: &ModelBody, done: &BTreeMap<usize, Done>) -> String {
    let names = crate::naming::face_names(mb);
    let kept: Vec<&String> = done.iter().filter(|(_, d)| **d == Done::KeptTaper).filter_map(|(&k, _)| names.get(k)).collect();
    let shown: Vec<String> = kept.iter().take(3).map(|n| short_name(n)).collect();
    let mut features: Vec<String> = Vec::new();
    for n in &kept {
        let id: Option<u64> = n.strip_prefix('F').and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()).and_then(|d| d.parse().ok());
        if let Some(f) = id.and_then(|id| doc.features.iter().find(|f| f.id == id))
            && !features.contains(&f.name)
        {
            features.push(f.name.clone());
        }
    }
    let more = if kept.len() > 3 { ", …" } else { "" };
    if shown.is_empty() {
        String::new()
    } else if features.is_empty() {
        format!("{}{more}", shown.join(", "))
    } else {
        format!("{}{more} from {}", shown.join(", "), features.join(", "))
    }
}

/// The report for faces `done` of `mb` (faces of the body before the feature, `facts` their
/// facts against the pull) in `doc`.
fn report(doc: &Document, mb: &ModelBody, done: &BTreeMap<usize, Done>, facts: &[FaceFacts]) -> PartingDraftReport {
    let names = crate::naming::face_names(mb);
    let mut r = PartingDraftReport::default();
    let mut cored: BTreeSet<usize> = BTreeSet::new();
    for (&k, &d) in done {
        let name = names.get(k).cloned().unwrap_or_else(|| format!("face {k}"));
        // a hole or inside round left as drawn through its axis: by the feature that made it,
        // in History order
        let hole = facts.get(k).is_some_and(|f| f.lie == Lie::CutThroughAxis && f.catch == Catch::Hole);
        if d == Done::NaturalDraft
            && hole
            && let Some(at) = feature_id(&name).and_then(|id| doc.features.iter().position(|f| f.id == id))
        {
            cored.insert(at);
        }
        match d {
            Done::Kept => r.kept.push(name),
            Done::Drafted => r.drafted.push(name),
            Done::Follows | Done::FollowsWall => r.followed.push(name),
            Done::KeptTaper => r.kept_taper.push(name),
            Done::NaturalDraft => r.natural_draft.push(name),
            Done::LeftAlone => r.left_alone.push(name),
        }
    }
    r.may_need_core = cored.into_iter().filter_map(|at| doc.features.get(at)).map(|f| f.name.clone()).collect();
    r
}

/// The lowest and highest level of `b` along `plane`'s normal, measured from the plane: the
/// kernel's exact reach of the body itself ([`kernel::levels_along`]), not of its box, so a
/// plane at an angle to the axes reads the body's own height.
fn heights(b: &kernel::Body, plane: &Plane) -> Result<(f64, f64)> {
    let [lo, hi] = kernel::levels_along(b, plane)?;
    Ok((lo, hi))
}

/// Whether `plane` only touches `b`, on one side of it (a flat-back pattern): it neither crosses
/// the body nor misses it.
pub fn lies_on_a_face(b: &kernel::Body, plane: &Plane) -> bool {
    let on_plane = stands_within(b);
    let Ok((lo, hi)) = heights(b, plane) else { return false };
    let reaches = lo <= on_plane && hi >= -on_plane;
    let crosses = lo < -on_plane && hi > on_plane;
    reaches && !crosses
}

/// How far (mm) a body may reach past the parting plane and still stand on it (a flat back): the
/// plane's own tolerance (1e-9 of the body's size), or twice the body's tolerance where that is
/// more. A sliver thinner than that (a plane a few hundredths of a micrometre into a flat face, a
/// part tilted by a rounding) is no side of its own: the kernel's cut leaves nothing of it
/// (#35612 QA).
fn stands_within(b: &kernel::Body) -> f64 {
    let t = b.tolerance();
    let own = (b.size() * 1e-9).max(1e-9);
    if t.is_finite() { own.max(2.0 * t) } else { own }
}

/// `plane` turned to face `side` (+1 its own way, −1 the other).
fn facing(plane: &Plane, side: f64) -> Plane {
    if side > 0.0 { *plane } else { Plane { y: plane.y * -1.0, ..*plane } }
}

/// What work handed to [`kernel::map_on_threads`] gives back: its result, with what the
/// evaluation keeps per thread read where the work ran, so the evaluation thread can keep it too
/// ([`landed`]): the result-version families it used (a saved result names them, so a build
/// that changes one makes it again) and its kernel error's failure code.
struct Carried<T> {
    result: Result<T>,
    used: kernel::result_versions::Used,
    code: Option<kernel::failure::ErrorCode>,
}

/// `work` run where it is called, with what it used and its error's code ([`Carried`]). The
/// families this thread had marked before are left marked, as they were.
fn carried<T>(work: impl FnOnce() -> Result<T>) -> Carried<T> {
    /// Marks the families taken before the work again when dropped: after it, or as a panic in
    /// it unwinds (the work runs under a guard that catches it, on this thread too).
    struct Restore(kernel::result_versions::Used);
    impl Drop for Restore {
        fn drop(&mut self) {
            kernel::result_versions::mark_used(self.0);
        }
    }
    let before = Restore(kernel::result_versions::take_used());
    let result = work();
    let used = kernel::result_versions::take_used();
    drop(before);
    let code = match &result {
        Err(DocError::Kernel(e)) => kernel::failure::code_for(e),
        _ => None,
    };
    Carried { result, used, code }
}

/// The result of work that ran on some thread, with its families marked and its error's code
/// kept on this one ([`carried`]).
fn landed<T>(c: Carried<T>) -> Result<T> {
    kernel::result_versions::mark_used(c.used);
    match (c.result, c.code) {
        (Err(DocError::Kernel(e)), Some(code)) => Err(DocError::Kernel(kernel::failure::with_code(e, Some(code)))),
        (result, _) => result,
    }
}

/// A free body name: `want`, or with `'` added until no body has it and none is reserved (a
/// suppressed feature's body keeps its name).
fn free_name(st: &ModelState, want: String) -> String {
    let mut name = want;
    while st.body(&name).is_some() || st.reserved_body_names.contains(&name) {
        name.push('\'');
    }
    name
}

/// The face of operand `operand` that face `face` of a result came from, when it came from that
/// one face alone (a face kept, trimmed, tilted or offset).
fn from_face(h: Option<&History>, face: usize, operand: usize) -> Option<usize> {
    let prov = h?.faces.get(face)?;
    let mut src = prov.origins.iter().filter_map(|o| match *o {
        FaceOrigin::Face { operand: op, face } | FaceOrigin::Offset { operand: op, face } if op == operand => Some(face),
        _ => None,
    });
    let first = src.next()?;
    src.all(|f| f == first).then_some(first)
}

/// The operands faces of a result came from, for face `face`.
fn operands_of(h: Option<&History>, face: usize) -> BTreeSet<usize> {
    h.and_then(|h| h.faces.get(face))
        .map(|prov| {
            prov.origins
                .iter()
                .filter_map(|o| match *o {
                    FaceOrigin::Face { operand, .. } | FaceOrigin::Offset { operand, .. } | FaceOrigin::Edge { operand, .. } => Some(operand),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// One side of the parting plane: the cut, and the cut with its walls drafted.
struct Side {
    cut: Traced,
    drafted: Traced,
    /// Whether `drafted` is a draft of `cut` (false: it had no walls, and is `cut` itself).
    did_draft: bool,
    /// The ledges `drafted` has ([`ledges_on`]), as faces of the body before the feature.
    ledges: Vec<SideLedge>,
}

/// A ledge face of one side's draft ([`ledges_on`]): the face left as it is that stands over it,
/// the drafted walls beside it, its area and its centre of area.
#[derive(Clone, Debug)]
struct SideLedge {
    undrafted: usize,
    walls: BTreeSet<usize>,
    area: f64,
    at: Vec3,
}

/// The ledges of `drafted`, a side's draft whose faces came from faces of the cut treated as
/// `done`, pulled along `pull`: each face that came from a face this side drafted yet leans back
/// toward the parting plane past [`UNDERCUT_SLACK`] (by the kernel's proved range of its normals),
/// with a face beside it that this side left as it is (kept undrafted, natural draft, a taper
/// kept, or a plane across the pull, in that order of preference) and the other drafted walls
/// beside it (else the wall it came from). A drafted wall leans away by the angle, so a piece of
/// one that leans back is a sliver the draft left under a face it didn't move. As faces of the
/// cut.
fn ledges_on(drafted: &kernel::Body, done: &[Done], pull: &Pull) -> std::result::Result<Vec<SideLedge>, kernel::KernelError> {
    use std::f64::consts::FRAC_PI_2;
    let facts = kernel::pull_side_facts(drafted, pull)?;
    let done_of = |k: usize| from_face(drafted.history(), k, 0).and_then(|c| done.get(c).map(|&d| (c, d)));
    let rank = |d: Done| match d {
        Done::Kept => Some(0),
        Done::NaturalDraft => Some(1),
        Done::KeptTaper => Some(2),
        Done::LeftAlone => Some(3),
        _ => None,
    };
    let mut out = Vec::new();
    for (k, f) in facts.iter().enumerate() {
        let Some((wall, Done::Drafted)) = done_of(k) else { continue };
        if !f.normals.is_some_and(|[_, hi]| hi > FRAC_PI_2 + UNDERCUT_SLACK) {
            continue;
        }
        let mut undrafted: Option<(u8, usize)> = None;
        let mut walls = BTreeSet::new();
        for j in kernel::face_neighbours(drafted, k) {
            let Some((c, d)) = done_of(j) else { continue };
            if d == Done::Drafted {
                if c != wall {
                    walls.insert(c);
                }
            } else if let Some(r) = rank(d)
                && undrafted.is_none_or(|(best, _)| r < best)
            {
                undrafted = Some((r, c));
            }
        }
        let Some((_, undrafted)) = undrafted else { continue };
        if walls.is_empty() {
            walls.insert(wall);
        }
        let Ok(Some((area, at))) = drafted.face_centroid(k) else { continue };
        out.push(SideLedge { undrafted, walls, area, at });
    }
    Ok(out)
}

/// `ledges` (faces of the body before the feature, `mb`, treated as `done`) as the report names
/// them, one per feature left as it is, in name order.
fn named_ledges(doc: &Document, mb: &ModelBody, ledges: &[SideLedge], done: &BTreeMap<usize, Done>) -> Vec<Ledge> {
    let names = crate::naming::face_names(mb);
    let name = |k: usize| names.get(k).cloned().unwrap_or_else(|| format!("face {k}"));
    let mut by: BTreeMap<String, Ledge> = BTreeMap::new();
    for l in ledges {
        let face = name(l.undrafted);
        let feature = feature_id(&face).and_then(|id| doc.features.iter().find(|f| f.id == id)).map_or_else(|| face.clone(), |f| f.name.clone());
        let at = [l.at.x, l.at.y, l.at.z];
        let e = by.entry(feature.clone()).or_insert_with(|| Ledge {
            feature,
            kept: done.get(&l.undrafted) == Some(&Done::Kept),
            walls: Vec::new(),
            count: 0,
            largest_area: l.area,
            at,
        });
        e.count += 1;
        for &w in &l.walls {
            let n = name(w);
            if !e.walls.contains(&n) {
                e.walls.push(n);
            }
        }
        if l.area > e.largest_area {
            e.largest_area = l.area;
            e.at = at;
        }
    }
    let mut out: Vec<Ledge> = by.into_values().collect();
    for l in &mut out {
        l.walls.sort();
    }
    out
}

impl Side {
    /// The face of the body before the feature that face `face` of `drafted` came from.
    fn input_face(&self, face: usize) -> Option<usize> {
        let in_cut = if self.did_draft { from_face(self.drafted.body.history(), face, 0)? } else { face };
        from_face(self.cut.body.history(), in_cut, 0)
    }

    /// The faces of the body before the feature that this side has a piece of.
    fn input_faces(&self) -> BTreeSet<usize> {
        (0..self.cut.body.face_count()).filter_map(|k| from_face(self.cut.body.history(), k, 0)).collect()
    }

    /// The side tag of each face of `drafted`: `role` for a piece of a face the parting plane
    /// cuts (one in `crossing`), `None` for any other face.
    fn pieces(&self, crossing: &BTreeSet<usize>, role: &str) -> Vec<Option<String>> {
        (0..self.drafted.body.face_count()).map(|k| self.input_face(k).filter(|j| crossing.contains(j)).map(|_| role.to_string())).collect()
    }
}

/// The part of `input` on one side of `plane` (`None` when nothing is there), with its history:
/// the face the cut leaves in the plane is named `F<feature>:parting`.
fn half(input: &Traced, plane: &Plane, positive: bool) -> Result<Option<Traced>> {
    let (part, tool) = kernel::half_space(&input.body, plane, positive)?;
    let Some(part) = part else { return Ok(None) };
    // The box's cap in the plane: its start cap on the positive side, its end cap on the other.
    let parting = Some("parting".to_string());
    let caps = if positive { [parting, None] } else { [None, parting] };
    let tool = crate::lineage::ProfileRoles { sketch: None, region: None, caps, cap_synonyms: Default::default(), thin: None }.tool(tool, None);
    Ok(Some(Traced::step(part, &[input, &tool])))
}

/// Whether the kernel's error `e` is passed on as it is rather than read as a refusal of the
/// design: a stop, a heal stopped, a measurement run's refusal, or the kernel's own fault.
fn passed_on(e: &kernel::KernelError) -> bool {
    matches!(
        e,
        kernel::KernelError::Stopped(_)
            | kernel::KernelError::Internal(_)
            | kernel::KernelError::Heal(kernel::api::HealFailure::Stopped)
            | kernel::KernelError::Refused { .. }
    )
}

/// The kernel's refusal to draft `which`, in the user's words where we know the cause: with
/// Shrink, a wall that closes to nothing is an angle too steep for the body; a result that fails
/// its check is that or the kernel's draft about the parting plane failing, so both are named.
fn refusal(e: kernel::KernelError, method: PartingMethod, which: &str, kept: &str, angle: f64) -> DocError {
    use kernel::OffsetCause as Cause;
    // The kernel's cause, where it names one; any other refusal is passed on as it is.
    let Some(cause) = (match &e {
        kernel::KernelError::Wrapper { error, .. } => error.offset,
        _ => None,
    }) else {
        return DocError::Kernel(e);
    };
    let closes = matches!(cause, Cause::FaceCloses | Cause::EdgeVanishes);
    match method {
        PartingMethod::Shrink if closes => DocError::Invalid(format!(
            "can't draft {which} at this angle with Shrink: a wall narrows to nothing before its far end. Use a smaller angle, or Enlarge"
        )),
        // A result that fails its check has two causes the kernel doesn't tell apart: a wall
        // that narrowed to nothing (a steep angle on a tall body), or the draft about a neutral
        // plane at the parting line failing (Model A at Boss: Enlarge's neutral plane at the far
        // end builds the same walls). Name both, with what to try for each.
        PartingMethod::Shrink if cause == Cause::FailsCheck => DocError::Invalid(format!(
            "can't draft {which} with Shrink: either a wall narrows to nothing before its far end (use a smaller angle), or the kernel can't draft these walls about the parting plane (Enlarge drafts them about the far end and may build)"
        )),
        // A drafted face Enlarge grows past a face kept with its taper (a wall tapered in its
        // sketch, flush with a drafted edge below it) would need a new ledge the kernel doesn't
        // make; Shrink, which doesn't grow the parting line, builds.
        PartingMethod::Enlarge if closes && !kept.is_empty() => DocError::Invalid(format!(
            "can't draft {which} with Enlarge: a drafted face would grow past a face kept with its taper beside it ({kept}), which needs a ledge the draft doesn't make. Try Shrink, or set the tapered wall back from the edge"
        )),
        // Enlarge moves every wall; where the kernel can't close the moved walls' loops (A1 on
        // YZ, an arc kept with its taper beside walls Enlarge grows), Shrink, which moves them
        // less near the parting line, has built: say so rather than pass the trace on.
        PartingMethod::Enlarge if closes || matches!(cause, Cause::LoopGap | Cause::NotManifold) => DocError::Invalid(format!(
            "can't draft {which} with Enlarge: the kernel can't close the drafted walls around the faces kept beside them. Try Shrink"
        )),
        // The kernel says only that a moved face's loops cross. With Enlarge that is most often
        // a short feature's walls, grown by the larger of the two height × tan(angle) values, meeting a taller
        // wall beside it (a gearbox cover: a 5 mm boss 0.7 mm from the housing); it is also a
        // round meeting a gusset at a steeper angle. "Would run into each other" fits both, and a
        // smaller angle is offered as it builds the gusset.
        PartingMethod::Enlarge if cause == Cause::LoopsCross => DocError::Invalid(format!(
            "can't draft {which} at {} with Enlarge: enlarged walls would run into each other. Use Shrink, lower the angle, or add clearance between the features",
            degrees(angle)
        )),
        _ => DocError::Kernel(e),
    }
}

/// Rebuilds a Parting Draft feature `f` in `st`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn evaluate(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &mut ModelState,
    f: &Feature,
    plane: &PlaneRef,
    angle: &str,
    angle2: Option<&str>,
    method: PartingMethod,
    split: bool,
    normal: Vec3,
    body: &Option<BodyName>,
    exclude: &[Vec3],
) -> Result<()> {
    let read_angle = |expr: &str, name: &str| {
        let a = crate::eval::val(vals, expr, Kind::Angle)?;
        if !(a > 0.0 && a < std::f64::consts::FRAC_PI_4) {
            return Err(DocError::Invalid(format!("the {name} must be more than 0 deg and less than 45 deg")));
        }
        Ok(a)
    };
    let pos_angle = read_angle(angle, "draft angle")?;
    let neg_angle = angle2.map(|expr| read_angle(expr, "opposite draft angle")).transpose()?.unwrap_or(pos_angle);
    let angle_on = |side: f64| if side > 0.0 { pos_angle } else { neg_angle };
    // A construction plane of another (moved) component is where that component shows it, as
    // Split takes it.
    let framed = crate::eval::construction_planes_in_frame(doc, st, f.component, plane)?;
    let pl = doc.resolve_plane_in(vals, &framed, 0, f.component, Some(st))?;
    // The sides are named after the normal recorded when the feature was made.
    let now = [pl.normal().x, pl.normal().y, pl.normal().z];
    let same_way = kernel::affine::same_sense(now, [normal.x, normal.y, normal.z]).is_none_or(|d| d == now);
    let pl = crate::eval::square_to_axes(&facing(&pl, if same_way { 1.0 } else { -1.0 }));
    let n = pl.normal();
    let i = match body {
        Some(name) => st.bodies.iter().position(|b| &b.name == name).ok_or_else(|| DocError::Unknown(format!("body `{name}`")))?,
        None => match st.bodies.len() {
            1 => 0,
            0 => return Err(DocError::Invalid("there is no body to draft".into())),
            _ => return Err(DocError::Invalid("there are several bodies: name the one to draft".into())),
        },
    };
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(DocError::Invalid("body".into())) };
    let on_plane = (mb.body.size() * 1e-9).max(1e-9);
    // Keep undrafted: the faces picked, as faces of the body before the feature.
    let pick_tol = (mb.body.size() * 1e-4).max(1e-4);
    let mut kept_input: BTreeSet<usize> = BTreeSet::new();
    for &at in exclude {
        let k = mb
            .body
            .face_at(at, pick_tol)
            .ok_or_else(|| DocError::Invalid(format!("Keep undrafted: no face of the body at [{:.3}, {:.3}, {:.3}]", at.x, at.y, at.z)))?;
        kept_input.insert(k);
    }
    // The kept faces of a side cut from it (faces from a kept face of the body).
    let kept_on = |piece: &Traced| -> BTreeSet<usize> {
        (0..piece.body.face_count()).filter(|&k| from_face(piece.body.history(), k, 0).is_some_and(|f| kept_input.contains(&f))).collect()
    };

    // Faces are refused side by side, after the cut ([`refused_on_side`]): a face's draft
    // depends on the side it is on.
    // The facts about the whole body's faces, pulled along the normal: for the walls it has,
    // and for naming its faces in a refusal.
    let pull = |side: f64| Pull { origin: pl.origin, direction: n * side, on_plane };
    let mb_facts = kernel::pull_side_facts(&mb.body, &pull(1.0))?;
    // A freeform face (a loft's, a sweep's or a Form's side) is judged with the others, side by
    // side, even with no wall to draft beside it (#35612): it may have the angle already, have
    // too little, or lean back, and the refusal below would say none of that.
    // Only a face the user would draft: one picked in Keep undrafted stays as drawn, and a
    // Fillet's or Chamfer's face (a blend, by its name) is a round, not a freeform side.
    let names = crate::naming::face_names(&mb);
    let freeform = mb_facts.iter().enumerate().any(|(k, f)| {
        f.shape == Shape::Other
            && matches!(f.lie, Lie::Other | Lie::RoundAcross)
            && !kept_input.contains(&k)
            && !names.get(k).is_some_and(|n| crate::naming::blend_sides(n).is_some())
    });
    if !mb_facts.iter().any(|f| f.lie == Lie::Along) && !freeform {
        // A body drafted before has no planes left along the normal: say so rather than that
        // it has nothing that could be drafted.
        let leaning = mb_facts.iter().any(|f| matches!(f.lie, Lie::Other | Lie::RoundAcross));
        return Err(DocError::Invalid(if leaning {
            "the body has no walls left to draft: its sides already lean away from the parting plane (drafted before?), and no planes along its normal or cylinders or cones around it remain".into()
        } else {
            "the body has no walls to draft: no planes along the parting plane's normal, and no cylinders or cones around it".into()
        }));
    }

    let (lo, hi) = heights(&mb.body, &pl)?;
    // a body a sliver off the plane stands on it too (`stands_within`)
    if lo > stands_within(&mb.body) || hi < -stands_within(&mb.body) {
        return Err(DocError::Invalid("the parting plane doesn't reach the body: pick a plane through it, or on one of its faces".into()));
    }
    let [pos_distance, neg_distance] = match method {
        PartingMethod::Shrink => [0.0; 2],
        PartingMethod::Enlarge => cad_geom::extrude::draft_neutral_distances([hi.max(0.0), (-lo).max(0.0)], [pos_angle, neg_angle])
            .ok_or_else(|| DocError::Invalid("cannot place the neutral planes for these draft angles with Enlarge".into()))?,
    };
    // Each side's neutral plane, facing away from the parting plane on that side.
    let neutral = |side: f64| {
        let d = if side > 0.0 { pos_distance } else { neg_distance };
        facing(&Plane { origin: pl.origin + n * (side * d), ..pl }, side)
    };
    // How solidcore's sorting treats each face of one side `body` (pulled along `side` × `n`),
    // `kept` its faces kept as drawn, `cut_here` its pieces of faces the parting plane cuts.
    let side_of = |body: &kernel::Body, side: f64, kept: &BTreeSet<usize>, cut_here: &BTreeSet<usize>| -> Result<Sorted> {
        let a = angle_on(side);
        let mut facts = kernel::pull_side_facts(body, &pull(side))?;
        tori_within_their_faces(&mut facts, kept);
        let proved = freeform_proofs(body, &facts, &pull(side), a, kept)?;
        // What the kernel's draft of the walls this side drafts does with its full rounds. A
        // round the parting plane cuts doesn't follow: the kernel keeps its top, which is on the
        // other side, so the two sides would no longer meet. With no reading (a refusal), no
        // round follows; a stop or the kernel's own fault is passed on.
        let walls: Vec<usize> = facts
            .iter()
            .enumerate()
            .filter(|&(k, f)| f.lie == Lie::Along && !kept.contains(&k) && !has_draft(&facts, k, a))
            .map(|(k, _)| k)
            .collect();
        let mut rounds = if walls.is_empty() {
            Rounds::default()
        } else {
            match kernel::draft_full_rounds(body, &walls, &neutral(side), n * side, a) {
                Ok((following, held)) => Rounds {
                    following: following.into_iter().filter(|k| !cut_here.contains(k)).collect(),
                    held: held.into_iter().filter(|k| !cut_here.contains(k)).collect(),
                    meeting: BTreeSet::new(),
                    trimmed: BTreeSet::new(),
                    corners: BTreeSet::new(),
                    patched: BTreeSet::new(),
                },
                Err(e) if passed_on(&e) => return Err(e.into()),
                Err(_) => Rounds::default(),
            }
        };
        // How each round across the pull meets the faces beside it, read exactly from the body's
        // edges ([`meets_by_edges`]; the facts' tangencies, a cylinder and a plane, a torus and
        // its coaxial cylinder or a plane square to its axis, don't record a round meeting a
        // round): those that meet another round along a crease or a freeform corner patch,
        // refused in the same pass as the rest, and the tori that meet a face along a crease
        // (trimmed, or cut by the parting plane), whose section doesn't end at two faces they
        // round into, or that run on smoothly into a face whose normals don't bound them
        // ([`read_round`]). And the ball corners among rounds ([`ball_corner_goes`]). An edge the
        // kernel can't tell smooth counts as a crease; a stop is passed on, and any other failure
        // takes every edge of the face as one.
        let drafted = |g: usize| walls.contains(&g);
        for (k, f) in facts.iter().enumerate() {
            if !(matches!(f.lie, Lie::RoundAcross | Lie::Other) && matches!(f.shape, Shape::Cylinder | Shape::Torus | Shape::Sphere)) {
                continue;
            }
            let neighbours = kernel::face_neighbours(body, k);
            let creases = match kernel::crease_neighbours(body, k) {
                Ok(creases) => creases,
                Err(e) if passed_on(&e) => return Err(e.into()),
                Err(_) => neighbours.clone(),
            };
            read_round(&facts, k, &neighbours, &creases, drafted, &mut rounds);
        }
        Ok(sort_side_with_rounds(&facts, a, kept, &rounds, &proved))
    };
    // The walls of `cut` that `done` (its faces' treatment) drafts: not kept as drawn (Keep
    // undrafted), and not a cone that already leans away by the angle (it keeps its taper).
    // `whole`: `cut` is the body itself, not cut (a flat back), so its faces are already the body's.
    // Faces of `mb` refused while one side's walls are drafted, at that side's angle: as the
    // sides' own refusals read, a flat back's alone, a cut body's named by its side where the
    // two sides' angles differ.
    let side_refused = |side: f64, whole: bool, faces: &[(usize, Why)]| -> DocError {
        let a = angle_on(side);
        let (message, groups) = refusal_details(doc, &mb, faces, a, &mb_facts);
        let message = if whole || pos_angle == neg_angle { message } else { format!("{} side: {message}", if side > 0.0 { "pos" } else { "neg" }) };
        refusal_error(&mb, message, refused_head(&groups, a), groups)
    };
    let draft_side = |cut: Traced, whole: bool, side: f64, which: &str, kept: &str, done: &[Done]| -> Result<Side> {
        let walls: Vec<usize> = done.iter().enumerate().filter(|(_, d)| **d == Done::Drafted).map(|(k, _)| k).collect();
        if walls.is_empty() {
            return Ok(Side { drafted: cut.clone(), cut, did_draft: false, ledges: Vec::new() });
        }
        let a = angle_on(side);
        let (drafted, followed) = kernel::draft_faces_reporting(&cut.body, &walls, &neutral(side), n * side, a).map_err(|e| {
            // Enlarge's walls running into each other: listed, with the face whose moved
            // outline crossed where the kernel names one (of `cut`: the body's own face for a
            // whole body, traced back to it for a cut piece), and with none where it doesn't.
            let crossed = match &e {
                kernel::KernelError::Wrapper { error, .. } if error.offset == Some(kernel::OffsetCause::LoopsCross) => {
                    Some(error.face.and_then(|f| usize::try_from(f).ok()))
                }
                _ => None,
            };
            // Rounds left to the kernel's draft ([`Done::FollowsWall`]) that it couldn't put
            // back, and full rounds the kernel's draft was to carry with the walls
            // ([`Done::Follows`]) when it couldn't: listed as rounds that can't follow the
            // drafted walls, as before this side let them through, rather than as a cause of the
            // walls' own (which would point at the method or the angle) or in the kernel's raw
            // words, unless, with Enlarge, the kernel names a wall whose outline crossed (listed
            // below as it was). A stop, a measurement run's refusal and the kernel's own fault
            // are passed on ([`passed_on`]).
            let sent_here: BTreeSet<usize> =
                done.iter().enumerate().filter(|(_, d)| matches!(d, Done::FollowsWall | Done::Follows)).map(|(k, _)| k).collect();
            // (Enlarge's own listing names it; with Shrink the rounds are listed)
            let a_wall_crossed = method == PartingMethod::Enlarge && crossed.flatten().is_some_and(|k| !sent_here.contains(&k));
            if !sent_here.is_empty() && !passed_on(&e) && !a_wall_crossed {
                let sent: Vec<(usize, Why)> = sent_here
                    .iter()
                    .filter_map(|&k| if whole { Some(k) } else { from_face(cut.body.history(), k, 0) })
                    .map(|k| (k, Why::TooLittle))
                    .collect::<BTreeMap<usize, Why>>()
                    .into_iter()
                    .collect();
                return side_refused(side, whole, &sent);
            }
            let crossed = crossed.filter(|_| method == PartingMethod::Enlarge);
            match (crossed, refusal(e, method, which, kept, a)) {
                (Some(face), DocError::Invalid(message)) => {
                    let face =
                        if whole { face.filter(|&k| k < mb.body.face_count()) } else { face.and_then(|k| from_face(cut.body.history(), k, 0)) };
                    grows_into(doc, &mb, face, a, message, &mb_facts)
                }
                (_, refused) => refused,
            }
        })?;
        // Full rounds this side let through as following the walls ([`Done::Follows`]) that the
        // kernel's draft kept as they were: its draft with them following failed, and the one
        // with them kept built the body (or it found no round to carry). Listed as rounds that
        // can't follow the drafted walls, as where its draft with them fails, never as followed.
        let not_carried: Vec<(usize, Why)> = done
            .iter()
            .enumerate()
            .filter(|&(k, d)| *d == Done::Follows && !followed.contains(&k))
            .filter_map(|(k, _)| if whole { Some(k) } else { from_face(cut.body.history(), k, 0) })
            .map(|k| (k, Why::TooLittle))
            .collect::<BTreeMap<usize, Why>>()
            .into_iter()
            .collect();
        if !not_carried.is_empty() {
            return Err(side_refused(side, whole, &not_carried));
        }
        // The ledges the draft left under faces it left as they are (Bill's Q2, 12-26): built,
        // and said. Best effort: a stop is passed on, any other failure to read them says none.
        let to_input = |k: usize| if whole { Some(k) } else { from_face(cut.body.history(), k, 0) };
        let ledges = match ledges_on(&drafted, done, &pull(side)) {
            Ok(ledges) => ledges,
            Err(e) if passed_on(&e) => return Err(e.into()),
            Err(_) => Vec::new(),
        }
        .into_iter()
        .filter_map(|l| {
            Some(SideLedge {
                undrafted: to_input(l.undrafted)?,
                walls: l.walls.iter().filter_map(|&w| to_input(w)).collect(),
                area: l.area,
                at: l.at,
            })
        })
        .collect();
        Ok(Side { drafted: Traced::step(drafted, &[&cut]), cut, did_draft: true, ledges })
    };
    let input = mb.traced();

    // A flat-back pattern: the plane lies on a face; the whole body is drafted away from it.
    let stands = stands_within(&mb.body);
    let mut flat = (lo >= -stands || hi <= stands).then(|| if hi > stands { 1.0 } else { -1.0 });
    let mut halves = None;
    if flat.is_none() {
        let cut = |positive: bool| -> Result<Option<Traced>> { half(&input, &pl, positive) };
        // The two cuts are independent too: made at the same time.
        let mut cuts = kernel::map_on_threads(&[true, false], 2, |positive| carried(|| cut(*positive))).into_iter();
        // a cut that panicked is the kernel's fault, not a refusal of the design
        let mut next_cut = || {
            cuts.next()
                .flatten()
                .map_or_else(|| Err(DocError::Kernel(kernel::KernelError::Internal("cutting the body at the parting plane panicked".into()))), landed)
        };

        // A side the cut leaves nothing of, though the body reaches past the plane there: a
        // sliver the kernel's cut takes as nothing, a little past `stands`, stands on the plane
        // too; anything deeper is the cut failing, refused as before (#35612 QA)
        let sliver = |depth: f64| depth <= 10.0 * stands;
        flat = match (next_cut()?, next_cut()?) {
            (Some(pos), Some(neg)) => {
                halves = Some((pos, neg));
                None
            }
            (Some(_), None) if sliver(-lo) => Some(1.0),
            (None, Some(_)) if sliver(hi) => Some(-1.0),
            _ => return Err(DocError::Invalid("the parting plane left nothing on one side".into())),
        };
    }
    if let Some(side) = flat {
        let sorted = side_of(&input.body, side, &kept_input, &BTreeSet::new())?;
        if !sorted.refused.is_empty() {
            let (message, groups) = refusal_details(doc, &mb, &sorted.refused, angle_on(side), &mb_facts);
            return Err(refusal_error(&mb, message, refused_head(&groups, angle_on(side)), groups));
        }
        let done: BTreeMap<usize, Done> = sorted.done.iter().copied().enumerate().collect();
        let faces = report(doc, &mb, &done, &mb_facts);
        // Nothing is cut, so every wall keeps its name.
        let kept = kept_names(doc, &mb, &done);
        let made = draft_side(input, true, side, "the walls", &kept, &sorted.done)?;
        let mut faces = faces;
        faces.ledges = named_ledges(doc, &mb, &made.ledges, &done);
        st.parting_drafts.insert(f.id, faces);
        if let Some(slot) = st.bodies.get_mut(i) {
            *slot = mb.remade(made.drafted);
        }
        return Ok(());
    }

    let Some((pos_cut, neg_cut)) = halves else {
        return Err(DocError::Kernel(kernel::KernelError::Internal("Parting Draft: no halves and no flat back".into())));
    };
    // Each side's refusals, as faces of the body before the feature (a face the plane cuts is
    // named once, the worse of its two sides).
    // The faces of the body the plane cuts: those with a piece on each side.
    let from_input =
        |piece: &Traced| -> BTreeSet<usize> { (0..piece.body.face_count()).filter_map(|k| from_face(piece.body.history(), k, 0)).collect() };
    let cut_faces: BTreeSet<usize> = from_input(&pos_cut).intersection(&from_input(&neg_cut)).copied().collect();
    let cut_on = |piece: &Traced| -> BTreeSet<usize> {
        (0..piece.body.face_count()).filter(|&k| from_face(piece.body.history(), k, 0).is_some_and(|f| cut_faces.contains(&f))).collect()
    };
    let (pos_sorted, neg_sorted) =
        (side_of(&pos_cut.body, 1.0, &kept_on(&pos_cut), &cut_on(&pos_cut))?, side_of(&neg_cut.body, -1.0, &kept_on(&neg_cut), &cut_on(&neg_cut))?);
    // Keep the worse refusal for each original face. For the same reason on both halves,
    // the larger angle is the requirement the face must meet.
    let mut refused = BTreeMap::<usize, (Why, f64)>::new();
    for (piece, sorted, angle) in [(&pos_cut, &pos_sorted, pos_angle), (&neg_cut, &neg_sorted, neg_angle)] {
        for &(k, why) in &sorted.refused {
            let face = from_face(piece.body.history(), k, 0).unwrap_or(k);
            let current = refused.entry(face).or_insert((why, angle));
            if why < current.0 || (why == current.0 && angle > current.1) {
                *current = (why, angle);
            }
        }
    }
    if !refused.is_empty() {
        let mut messages = Vec::new();
        let mut groups = Vec::new();
        let mut positive_groups = 0;
        for (angle, side) in [(pos_angle, "pos"), (neg_angle, "neg")] {
            let faces: Vec<_> = refused.iter().filter_map(|(&face, &(why, a))| (a == angle).then_some((face, why))).collect();
            if faces.is_empty() {
                continue;
            }
            let (message, side_groups) = refusal_details(doc, &mb, &faces, angle, &mb_facts);
            if pos_angle == neg_angle {
                return Err(refusal_error(&mb, message, refused_head(&side_groups, angle), side_groups));
            }
            messages.push(format!("{side} side: {message}"));
            if angle == pos_angle {
                positive_groups = side_groups.len();
            }
            groups.extend(side_groups);
        }
        let mut head = refused_head(&groups, if positive_groups == 0 { neg_angle } else { pos_angle });
        if positive_groups > 0 && positive_groups < groups.len() && head != crate::RefusedHead::Keep {
            head = crate::RefusedHead::Parting { positive_groups, positive: pos_angle.to_degrees(), negative: neg_angle.to_degrees() };
        }
        return Err(refusal_error(&mb, messages.join("; "), head, groups));
    }
    // What is done with each face, as faces of the body before the feature (the faces the cut
    // made, in the parting plane, are left out: they are no face of that body).
    let mut done: BTreeMap<usize, Done> = BTreeMap::new();
    for (piece, sorted) in [(&pos_cut, &pos_sorted), (&neg_cut, &neg_sorted)] {
        for (k, &d) in sorted.done.iter().enumerate() {
            if let Some(face) = from_face(piece.body.history(), k, 0) {
                let first = done.get(&face).map_or(d, |&e| e.min(d));
                done.insert(face, first);
            }
        }
    }
    st.parting_drafts.insert(f.id, report(doc, &mb, &done, &mb_facts));
    let kept = kept_names(doc, &mb, &done);
    // The two sides are independent: drafted at the same time (one after the other in the
    // browser build), as the kernel's draft is most of the feature's time.
    let jobs = [(pos_cut, 1.0, "the walls on the normal side", pos_sorted.done), (neg_cut, -1.0, "the walls on the other side", neg_sorted.done)];
    let mut sides =
        kernel::map_on_threads(&jobs, 2, |(cut, side, which, done)| carried(|| draft_side(cut.clone(), false, *side, which, &kept, done)))
            .into_iter();
    let mut next_side = || {
        sides
            .next()
            .flatten()
            .map_or_else(|| Err(DocError::Kernel(kernel::KernelError::Internal("drafting one side of the parting plane panicked".into()))), landed)
    };
    let pos = next_side()?;
    let neg = next_side()?;
    let ledges: Vec<SideLedge> = pos.ledges.iter().chain(&neg.ledges).cloned().collect();
    if let Some(r) = st.parting_drafts.get_mut(&f.id) {
        r.ledges = named_ledges(doc, &mb, &ledges, &done);
    }
    // The faces the plane cuts: those with a piece on each side. Only their pieces get side tags
    // (`#[F<n>:split:pos]`); a wall on one side is only tilted and keeps its name.
    let crossing: BTreeSet<usize> = pos.input_faces().intersection(&neg.input_faces()).copied().collect();

    if split {
        let named = |k: usize, fallback: String| -> String { f.body_names.get(k).filter(|n| !n.trim().is_empty()).cloned().unwrap_or(fallback) };
        // The same tags as when joined, so turning Split on or off renames no face.
        let pos_pieces = pos.pieces(&crossing, "pos");
        let neg_pieces = neg.pieces(&crossing, "neg");
        // Both sides are bodies this feature makes, the normal's side first: the names each
        // build leaves on the feature (`body_names`, one per body it made, in order) then
        // read back side by side on the next build.
        let names = [named(0, format!("{} (pos)", mb.name)), named(1, format!("{} (neg)", mb.name))];
        // A body moved into its component the older way is shown through an offset saved under
        // its name, which the sides don't have: they take it into their geometry, as Split
        // Body's pieces do.
        let offset = doc.model_body_offset(&mb).filter(|m| !crate::is_identity(m)).copied();
        let placed = |side: Traced| -> Result<Traced> {
            Ok(match offset {
                Some(m) => Traced::step(kernel::transform_matrix(&side.body, m)?, &[&side]),
                None => side,
            })
        };
        let sides = [placed(pos.drafted)?.with_pieces(pos_pieces), placed(neg.drafted)?.with_pieces(neg_pieces)];
        // In the body's place in the list, so the Browser keeps its order.
        st.bodies.remove(i);
        for (k, (want, made)) in names.into_iter().zip(sides).enumerate() {
            let mut side = ModelBody::traced_new(free_name(st, want), made, f.id);
            side.component = mb.component;
            side.transferred = true;
            // Both sides are pieces of the body: they take its material and looks, as Split
            // Body's pieces do.
            side.split_from = Some(mb.name.clone());
            side.source_transform = match offset {
                Some(m) => crate::mat_mul(&m, &mb.source_transform).into(),
                None => mb.source_transform.clone(),
            };
            st.bodies.insert((i + k).min(st.bodies.len()), side);
        }
        return Ok(());
    }

    let joined = kernel::boolean(&pos.drafted.body, &neg.drafted.body, kernel::BoolOp::Union)?
        .ok_or_else(|| DocError::Invalid("joining the two sides left nothing".into()))?;
    // Each face of the join from one side alone: that side's tag if the plane cut its face. A
    // face made from both sides (an untouched round across the plane, rejoined) keeps its name.
    let (pos_pieces, neg_pieces) = (pos.pieces(&crossing, "pos"), neg.pieces(&crossing, "neg"));
    let pieces: Vec<Option<String>> = (0..joined.face_count())
        .map(|k| {
            let from: Vec<usize> = operands_of(joined.history(), k).into_iter().collect();
            match from.as_slice() {
                [0] => from_face(joined.history(), k, 0).and_then(|m| pos_pieces.get(m).cloned().flatten()),
                [1] => from_face(joined.history(), k, 1).and_then(|m| neg_pieces.get(m).cloned().flatten()),
                _ => None,
            }
        })
        .collect();
    let joined = Traced::step(joined, &[&pos.drafted, &neg.drafted]).with_pieces(pieces);
    // The sides must meet on one outline: a new face in the parting plane is a step, and so is
    // one facing a way no face there faced before (the side behind the plane overhanging the
    // other, a ledge looking back over the gap, or the other sticking out past it), however many
    // faces there are.
    let (after, before) = (kernel::faces_on_pull_plane(&joined.body, &pull(1.0))?, kernel::faces_on_pull_plane(&mb.body, &pull(1.0))?);
    // (only where every face in the plane before was read: one not read then might have faced
    // that way)
    let read_all = before.count == before.along + before.against;
    let new_way = |now: usize, was: usize| read_all && now > 0 && was == 0;
    if after.count > before.count || new_way(after.along, before.along) || new_way(after.against, before.against) {
        // Faces left alone at the parting line (natural draft) don't move, while the walls they
        // meet on the other side do: name them, and what to try.
        let names = crate::naming::face_names(&mb);
        let still: Vec<String> = done
            .iter()
            .filter(|(_, d)| **d == Done::NaturalDraft)
            .map(|(&k, _)| short_name(&names.get(k).cloned().unwrap_or_else(|| format!("face {k}"))))
            .collect();
        let beside = if still.is_empty() { String::new() } else { format!(" beside {}", and_list(&still)) };
        // Shrink keeps every wall's size at the parting line, so it clears a step Enlarge's growth
        // leaves there; with Shrink itself there's nothing to try: the message names the cause.
        return Err(DocError::Invalid(match method {
            PartingMethod::Enlarge => format!("Enlarge leaves a step at the parting line{beside}. Try Shrink."),
            PartingMethod::Shrink => format!("Leaves a step at the parting line{beside}."),
        }));
    }
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = mb.remade(joined);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel::pull_side::Tangent;

    fn facts(lie: Lie, shape: Shape, normals: [f64; 2], tangent: Vec<Tangent>, plane: Option<usize>) -> FaceFacts {
        FaceFacts { lie, shape, normals: Some(normals), catch: Catch::Free, tangent, plane, full_round: false }
    }

    /// A list of only kept faces that can't stay as drawn is headed as faces kept undrafted; a
    /// list that also has faces to draft, or none, is headed as a draft at the angle.
    #[test]
    fn only_a_list_of_kept_faces_is_headed_as_kept_undrafted() {
        let group = |why| crate::RefusedGroup { why, faces: Vec::new(), move_before: Vec::new(), draw_square: Vec::new(), cannot_follow: None };
        let angle = 3.0_f64.to_radians();
        let draft = crate::RefusedHead::Draft { degrees: angle.to_degrees() };
        let kept = [group(crate::RefusedWhy::KeptTangent), group(crate::RefusedWhy::KeptTangent)];
        assert_eq!(super::refused_head(&kept, angle), crate::RefusedHead::Keep);
        let mixed = [group(crate::RefusedWhy::KeptTangent), group(crate::RefusedWhy::Undercut)];
        assert_eq!(super::refused_head(&mixed, angle), draft);
        assert_eq!(super::refused_head(&[group(crate::RefusedWhy::HoleAcross)], angle), draft);
        assert_eq!(super::refused_head(&[], angle), draft);
    }

    /// Only a plane square to the pull (a top or a bottom) is a floor features stand on; a wall,
    /// a round or a slanted face named by the kernel isn't.
    #[test]
    fn only_a_plane_across_the_pull_is_a_floor() {
        let q = std::f64::consts::FRAC_PI_2;
        assert!(a_floor(Some(&facts(Lie::Across, Shape::Plane, [0.0, 0.0], Vec::new(), Some(0)))));
        assert!(!a_floor(Some(&facts(Lie::Along, Shape::Plane, [q, q], Vec::new(), Some(0)))));
        assert!(!a_floor(Some(&facts(Lie::Along, Shape::Cylinder, [q, q], Vec::new(), None))));
        assert!(!a_floor(Some(&facts(Lie::Other, Shape::Plane, [0.3, 0.3], Vec::new(), Some(0)))));
        assert!(!a_floor(None));
    }

    /// Walls running into each other are listed under the floor's advice at a floor the kernel
    /// names, the general advice at another face, and the advice that points at no face where it
    /// names none, so the refusal always has its error, reason and advice.
    #[test]
    fn walls_that_run_into_each_other_are_listed_with_or_without_a_face() {
        let q = std::f64::consts::FRAC_PI_2;
        let floor = facts(Lie::Across, Shape::Plane, [0.0, 0.0], Vec::new(), Some(0));
        let wall = facts(Lie::Along, Shape::Plane, [q, q], Vec::new(), Some(0));
        assert_eq!(grows_into_why(Some(Some(&floor))), crate::RefusedWhy::GrowsIntoOnFloor);
        assert_eq!(grows_into_why(Some(Some(&wall))), crate::RefusedWhy::GrowsInto);
        assert_eq!(grows_into_why(Some(None)), crate::RefusedWhy::GrowsInto);
        assert_eq!(grows_into_why(None), crate::RefusedWhy::GrowsIntoUnlisted);
    }

    /// A full round follows the drafted walls only where the kernel's draft makes it follow
    /// (`following`, every piece of a round split at its seam): it is then reported as followed.
    /// One a hole through its top holds is refused with that reason, even beside walls that
    /// already have the angle, and one the kernel doesn't make follow is refused as a round that
    /// can't follow.
    #[test]
    fn a_full_round_follows_only_where_the_kernel_s_draft_makes_it() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let side = |face| Tangent { face, shares_edge: true };
        let round = |walls: Vec<Tangent>| FaceFacts { full_round: true, ..facts(Lie::RoundAcross, Shape::Cylinder, [0.0, FRAC_PI_2], walls, None) };
        let wall = |plane| facts(Lie::Along, Shape::Plane, [FRAC_PI_2, FRAC_PI_2], Vec::new(), Some(plane));
        let faces = vec![round(vec![side(2)]), round(vec![side(3)]), wall(2), wall(3)];
        let none = BTreeSet::new();
        let rounds = |following: &[usize], held: &[usize]| Rounds {
            following: following.iter().copied().collect(),
            held: held.iter().copied().collect(),
            ..Rounds::default()
        };
        assert_eq!(
            sort_side_rounds(&faces, angle, &none, &rounds(&[0, 1], &[])),
            Sorted { refused: Vec::new(), done: vec![Done::Follows, Done::Follows, Done::Drafted, Done::Drafted] }
        );
        assert_eq!(sort_side_rounds(&faces, angle, &none, &rounds(&[], &[0, 1])).refused, vec![(0, Why::TipHole), (1, Why::TipHole)]);
        assert_eq!(sort_side_rounds(&faces, angle, &none, &Rounds::default()).refused, vec![(0, Why::TooLittle), (1, Why::TooLittle)]);
        // a round this side reads as neither across nor along still follows where the kernel's
        // draft makes it (not reported as kept with its taper)
        let other = vec![FaceFacts { full_round: true, ..facts(Lie::Other, Shape::Cylinder, [0.0, FRAC_PI_2], vec![side(1)], None) }, wall(1)];
        assert_eq!(
            sort_side_rounds(&other, angle, &none, &rounds(&[0], &[])),
            Sorted { refused: Vec::new(), done: vec![Done::Follows, Done::Drafted] }
        );
        // beside walls that already lean away by the angle, the round rides them; held, it's
        // still refused
        let tapered = FRAC_PI_2 - 4f64.to_radians();
        let leaning = |plane| facts(Lie::Other, Shape::Plane, [tapered, tapered], Vec::new(), Some(plane));
        let faces = vec![facts(Lie::RoundAcross, Shape::Cylinder, [0.2, FRAC_PI_2], vec![side(1), side(2)], None), leaning(1), leaning(2)];
        assert!(sort_side_rounds(&faces, angle, &none, &Rounds::default()).refused.is_empty());
        assert_eq!(sort_side_rounds(&faces, angle, &none, &rounds(&[], &[0])).refused, vec![(0, Why::TipHole)]);
    }

    /// A round across the pull tangent to a wall this side drafts goes to the kernel's draft
    /// (C52), reported as followed, unless it leans back toward the plane (by its proved normals,
    /// or with none, for a cylinder what keeps it from pulling free, for a torus the faces it
    /// rounds into), meets another round, its wall is kept or already tapered, or it is a full
    /// round.
    #[test]
    fn a_round_beside_a_drafted_wall_goes_to_the_kernel_s_draft() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let none = BTreeSet::new();
        let side = |face| Tangent { face, shares_edge: true };
        let wall = facts(Lie::Along, Shape::Plane, [FRAC_PI_2, FRAC_PI_2], Vec::new(), Some(1));
        let top = facts(Lie::Across, Shape::Plane, [0.0, 0.0], Vec::new(), Some(2));
        let with = |round: FaceFacts| vec![round, wall.clone(), top.clone()];
        let round = |hi: f64| facts(Lie::RoundAcross, Shape::Cylinder, [0.0, hi], vec![side(1), side(2)], None);
        let sorted = |faces: &[FaceFacts], kept: &BTreeSet<usize>| sort_side_rounds(faces, angle, kept, &Rounds::default());
        let slack = UNDERCUT_SLACK;
        assert_eq!(sorted(&with(round(FRAC_PI_2)), &none).done.first(), Some(&Done::FollowsWall));
        assert_eq!(sorted(&with(round(FRAC_PI_2 + 0.5 * slack)), &none).done.first(), Some(&Done::FollowsWall));
        assert_eq!(sorted(&with(round(FRAC_PI_2 + 2.0 * slack)), &none).refused, vec![(0, Why::Undercut)]);
        let faces_back = FaceFacts { catch: Catch::FacesBack, ..round(FRAC_PI_2) };
        assert_eq!(sorted(&with(faces_back), &none).refused, vec![(0, Why::Undercut)]);
        // with no proved normals: a cylinder goes; a torus goes beside faces that don't face
        // back, and is refused beside one that does
        let unproved = |shape| FaceFacts { normals: None, shape, ..round(FRAC_PI_2) };
        assert_eq!(sorted(&with(unproved(Shape::Cylinder)), &none).done.first(), Some(&Done::FollowsWall));
        assert_eq!(sorted(&with(unproved(Shape::Torus)), &none).done.first(), Some(&Done::FollowsWall));
        let trimmed = Rounds { trimmed: BTreeSet::from([0]), ..Rounds::default() };
        assert_eq!(sort_side_rounds(&with(unproved(Shape::Torus)), angle, &none, &trimmed).refused, vec![(0, Why::TooLittle)]);
        let under = facts(Lie::Across, Shape::Plane, [std::f64::consts::PI; 2], Vec::new(), Some(2));
        assert_eq!(
            sort_side_rounds(&[unproved(Shape::Torus), wall.clone(), under], angle, &none, &Rounds::default()).refused,
            vec![(0, Why::TooLittle)]
        );
        // a round that meets another round stays in the refusals' order: an inside round is
        // listed as one
        let meeting = Rounds { meeting: BTreeSet::from([0]), ..Rounds::default() };
        assert_eq!(sort_side_rounds(&with(round(FRAC_PI_2)), angle, &none, &meeting).refused, vec![(0, Why::TooLittle)]);
        let inside = FaceFacts { catch: Catch::Hole, ..round(FRAC_PI_2) };
        assert_eq!(sort_side_rounds(&with(inside.clone()), angle, &none, &meeting).refused, vec![(0, Why::HoleAcross)]);
        assert_eq!(sorted(&with(inside), &none).done.first(), Some(&Done::FollowsWall));
        // its wall kept: refused as before; its wall already tapered by the angle: it rides that
        // wall and the top, so it keeps its taper (nothing to send)
        assert_eq!(sorted(&with(round(FRAC_PI_2)), &BTreeSet::from([1])).refused, vec![(0, Why::TooLittle)]);
        let tapered = facts(Lie::Along, Shape::Plane, [FRAC_PI_2 - 4f64.to_radians(); 2], Vec::new(), Some(1));
        let rides = sort_side_rounds(&[round(FRAC_PI_2), tapered, top.clone()], angle, &none, &Rounds::default());
        assert_eq!(rides.done.first(), Some(&Done::KeptTaper), "{rides:?}");
        // a full round goes only where the kernel's full-round read says it follows
        let full = FaceFacts { full_round: true, ..round(FRAC_PI_2) };
        assert_eq!(sorted(&with(full), &none).refused, vec![(0, Why::TooLittle)]);
    }

    /// A round meets another round along an edge when a neighbour that isn't a wall is a torus,
    /// a sphere or a blend, or, for a torus, a cylinder; cylinders meeting cylinders are a mitred
    /// loop, and a torus beside its wall cylinder (a boss's top round) meets none.
    #[test]
    fn a_round_meets_another_round_through_a_torus_a_sphere_or_a_blend() {
        use std::f64::consts::FRAC_PI_2;
        let q = [0.0, FRAC_PI_2];
        let across = |shape| facts(Lie::RoundAcross, shape, q, Vec::new(), None);
        let wall = |shape| facts(Lie::Along, shape, [FRAC_PI_2, FRAC_PI_2], Vec::new(), None);
        let faces = [
            across(Shape::Cylinder),
            across(Shape::Cylinder),
            across(Shape::Torus),
            across(Shape::Sphere),
            wall(Shape::Cylinder),
            across(Shape::Other),
        ];
        assert!(!meets_another_round(&faces, 0, &[1, 4]), "a mitred loop");
        assert!(meets_another_round(&faces, 0, &[2]), "a cylinder into a torus");
        assert!(meets_another_round(&faces, 0, &[3]), "a cylinder into a sphere");
        assert!(meets_another_round(&faces, 0, &[5]), "a cylinder into a blend");
        assert!(meets_another_round(&faces, 2, &[0]), "a torus into a cylinder across");
        assert!(!meets_another_round(&faces, 2, &[4]), "a torus into its wall cylinder");
        assert!(!meets_another_round(&faces, 0, &[0]), "itself");
    }

    /// A round meets another round it can't be left to the kernel's draft with only along a
    /// crease, or at a freeform corner patch however it meets it: a tangent chain through a
    /// torus, a ball corner met tangentially and a mitre between cylinders go. A torus is
    /// trimmed only where it meets a face along a crease (a plane cutting it), not beside the
    /// rounds and walls it runs on into tangentially. Twins whose neighbours come in another
    /// face order read alike.
    #[test]
    fn a_round_meets_another_round_only_along_a_crease_or_at_a_corner_patch() {
        use std::f64::consts::FRAC_PI_2;
        let q = [0.0, FRAC_PI_2];
        let across = |shape| facts(Lie::RoundAcross, shape, q, Vec::new(), None);
        let faces = [
            across(Shape::Cylinder),
            across(Shape::Torus),
            across(Shape::Sphere),
            facts(Lie::Along, Shape::Cylinder, [FRAC_PI_2, FRAC_PI_2], Vec::new(), None),
            across(Shape::Other),
            facts(Lie::Across, Shape::Plane, [0.0, 0.0], Vec::new(), Some(5)),
            across(Shape::Cylinder),
        ];
        let meets = |face, neighbours: &[usize], creases: &[usize]| meets_by_edges(&faces, face, neighbours, creases);
        let none = Meets { another: false, trimmed: false };
        assert_eq!(meets(0, &[1, 3, 5], &[]), none, "a tangent chain into a torus");
        assert_eq!(meets(0, &[1, 3, 5], &[1]), Meets { another: true, trimmed: false }, "a crease into a torus");
        assert_eq!(meets(0, &[2, 3], &[]), none, "a ball corner met tangentially");
        assert!(meets(0, &[2, 3], &[2]).another, "a crease into a sphere");
        assert_eq!(meets(0, &[5, 6], &[5, 6]), none, "a mitre into a cylinder, a sharp end on a plane");
        assert!(meets(1, &[3, 4], &[]).another, "a corner patch met tangentially");
        assert!(meets(0, &[4], &[4]).another, "a corner patch along a crease");
        assert_eq!(meets(1, &[0, 3, 5], &[]), none, "a torus running on into its chain and wall");
        assert_eq!(meets(1, &[0, 3, 5], &[5]), Meets { another: false, trimmed: true }, "a torus cut by a plane");
        assert!(!meets(0, &[5], &[5]).trimmed, "only a torus is trimmed");
        assert_eq!(meets(1, &[0, 3, 5], &[5]), meets(1, &[5, 3, 0], &[5]), "twins in another face order");
        assert_eq!(meets(1, &[1], &[1]), none, "itself");
    }

    /// A ball corner (a sphere where three rounds meet) goes to the kernel's draft with its
    /// rounds when it meets them all tangentially and one is a wall drafted here; along a crease,
    /// beside a corner patch or with no drafted wall it doesn't. With no proved normals of its
    /// own it goes where its point facing straight back isn't on it and the faces beside it have
    /// proved normals that don't lean back. Left to it, it's reported as following; one whose
    /// normals lean back is an undercut, and one with none proved not read as a ball corner
    /// can't be checked.
    #[test]
    fn a_ball_corner_goes_to_the_kernel_s_draft_with_its_rounds() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let none = BTreeSet::new();
        let ball = |hi: f64| facts(Lie::RoundAcross, Shape::Sphere, [0.0, hi], Vec::new(), None);
        let wall = facts(Lie::Along, Shape::Cylinder, [FRAC_PI_2, FRAC_PI_2], Vec::new(), None);
        let top = facts(Lie::RoundAcross, Shape::Cylinder, [0.0, FRAC_PI_2], Vec::new(), None);
        let patch = facts(Lie::RoundAcross, Shape::Other, [0.0, FRAC_PI_2], Vec::new(), None);
        let unproved = FaceFacts { normals: None, ..top.clone() };
        let faces = [ball(FRAC_PI_2), wall.clone(), top.clone(), top, patch, unproved];
        let drafted = |g: usize| g == 1;
        assert!(ball_corner_goes(&faces, 0, &[1, 2, 3], &[], drafted));
        assert!(!ball_corner_goes(&faces, 0, &[1, 2, 3], &[2], drafted), "a crease");
        assert!(!ball_corner_goes(&faces, 0, &[1, 2, 4], &[], drafted), "beside a corner patch");
        assert!(!ball_corner_goes(&faces, 0, &[1, 2, 3], &[], |_| false), "no drafted wall");
        assert!(!ball_corner_goes(&faces, 2, &[1], &[], drafted), "not a sphere");
        // with no proved normals of its own: judged by its edges
        let blind = |catch| {
            let mut faces = faces.clone();
            faces[0] = FaceFacts { normals: None, catch, ..ball(FRAC_PI_2) };
            faces
        };
        assert!(ball_corner_goes(&blind(Catch::Free), 0, &[1, 2, 3], &[], drafted));
        assert!(!ball_corner_goes(&blind(Catch::FacesBack), 0, &[1, 2, 3], &[], drafted), "facing back");
        assert!(!ball_corner_goes(&blind(Catch::Free), 0, &[1, 2, 5], &[], drafted), "a round beside it not proved");
        let leaning = FaceFacts { normals: Some([0.0, FRAC_PI_2 + 2.0 * UNDERCUT_SLACK]), ..faces[2].clone() };
        let mut tilted = blind(Catch::Free);
        tilted[2] = leaning;
        assert!(!ball_corner_goes(&tilted, 0, &[1, 2, 3], &[], drafted), "a round beside it leaning back");
        let corners = Rounds { corners: BTreeSet::from([0]), ..Rounds::default() };
        let side = |ball: FaceFacts, rounds: &Rounds| sort_side_rounds(&[ball, wall.clone()], angle, &none, rounds);
        assert_eq!(side(ball(FRAC_PI_2), &corners), Sorted { refused: Vec::new(), done: vec![Done::FollowsWall, Done::Drafted] });
        assert_eq!(side(ball(FRAC_PI_2), &Rounds::default()).refused, vec![(0, Why::TooLittle)], "not read as a ball corner");
        assert_eq!(side(ball(FRAC_PI_2 + 2.0 * UNDERCUT_SLACK), &corners).refused, vec![(0, Why::Undercut)]);
        let blind = FaceFacts { normals: None, ..ball(FRAC_PI_2) };
        assert_eq!(side(blind.clone(), &corners).done.first(), Some(&Done::FollowsWall));
        assert_eq!(side(blind, &Rounds::default()).refused, vec![(0, Why::Unproved)]);
        // marked as meeting a round it can't be left with, it stays refused
        let meeting = Rounds { meeting: BTreeSet::from([0]), ..corners };
        assert_eq!(side(ball(FRAC_PI_2), &meeting).refused, vec![(0, Why::TooLittle)]);
    }

    /// A round beside a freeform corner patch is refused before the draft with today's words, a
    /// round that can't follow, and the patch with them, as one that can't be checked; without
    /// the patch the same round goes to the kernel's draft. Mirror twins (the same facts in
    /// another face order) sort alike.
    #[test]
    fn a_round_beside_a_corner_patch_is_refused_as_before_and_twins_sort_alike() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let none = BTreeSet::new();
        let side = |face| Tangent { face, shares_edge: true };
        let round = |wall| facts(Lie::RoundAcross, Shape::Cylinder, [0.0, FRAC_PI_2], vec![side(wall)], None);
        let wall = facts(Lie::Along, Shape::Plane, [FRAC_PI_2, FRAC_PI_2], Vec::new(), Some(1));
        let patch = FaceFacts { normals: None, ..facts(Lie::RoundAcross, Shape::Other, [0.0, FRAC_PI_2], Vec::new(), None) };
        let faces = vec![round(1), wall.clone(), patch.clone()];
        let meeting: BTreeSet<usize> = [0].into_iter().filter(|&k| meets_by_edges(&faces, k, &[1, 2], &[]).another).collect();
        let rounds = Rounds { meeting, ..Rounds::default() };
        assert_eq!(sort_side_rounds(&faces, angle, &none, &rounds).refused, vec![(0, Why::TooLittle), (2, Why::Unproved)]);
        let alone = sort_side_rounds(&[round(1), wall.clone()], angle, &none, &Rounds::default());
        assert_eq!(alone.done.first(), Some(&Done::FollowsWall), "{alone:?}");
        // twins: a round each side of one wall, each with a patch, the twin's faces in another
        // order; both are read and sorted alike
        let twins = vec![round(2), patch.clone(), wall, patch, round(2)];
        let meeting: BTreeSet<usize> =
            [(0, [1, 2]), (4, [3, 2])].into_iter().filter(|(k, beside)| meets_by_edges(&twins, *k, beside, &[]).another).map(|(k, _)| k).collect();
        assert_eq!(meeting, BTreeSet::from([0, 4]));
        let rounds = Rounds { meeting, ..Rounds::default() };
        let refused = sort_side_rounds(&twins, angle, &none, &rounds).refused;
        let why = |k| refused.iter().find(|(i, _)| *i == k).map(|(_, w)| *w);
        assert_eq!(why(0), why(4), "{refused:?}");
        assert_eq!(why(1), why(3), "{refused:?}");
    }

    /// An inside round (a concave root round, read as a hole) beside a freeform corner patch is
    /// refused as a round that can't follow the drafted walls yet, with the Fillet's advice, not
    /// as a hole that may need a core; one marked as meeting another round along a crease, with no
    /// patch beside it, keeps the hole's words, as before.
    #[test]
    fn an_inside_round_beside_a_corner_patch_is_listed_as_a_round_that_can_t_follow() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let none = BTreeSet::new();
        let side = |face| Tangent { face, shares_edge: true };
        let inside = FaceFacts { catch: Catch::Hole, ..facts(Lie::RoundAcross, Shape::Cylinder, [0.0, FRAC_PI_2], vec![side(1)], None) };
        let wall = facts(Lie::Along, Shape::Plane, [FRAC_PI_2, FRAC_PI_2], Vec::new(), Some(1));
        let patch = FaceFacts { normals: None, ..facts(Lie::RoundAcross, Shape::Other, [0.0, FRAC_PI_2], Vec::new(), None) };
        let faces = vec![inside, wall, patch];
        assert!(meets_a_corner_patch(&faces, 0, &[1, 2]) && !meets_a_corner_patch(&faces, 0, &[1]));
        let beside_a_patch = Rounds { meeting: BTreeSet::from([0]), patched: BTreeSet::from([0]), ..Rounds::default() };
        assert_eq!(sort_side_rounds(&faces, angle, &none, &beside_a_patch).refused, vec![(0, Why::TooLittle), (2, Why::Unproved)]);
        let along_a_crease = Rounds { meeting: BTreeSet::from([0]), ..Rounds::default() };
        assert_eq!(sort_side_rounds(&faces, angle, &none, &along_a_crease).refused, vec![(0, Why::HoleAcross), (2, Why::Unproved)]);
    }

    /// A hole across the pull whose rim meets a freeform wall (a loft, a sweep, an imported
    /// spline) along a crease is a hole, not a round beside a corner patch: it keeps the hole's
    /// words. A round that meets a freeform face tangentially is still read as beside a corner
    /// patch.
    #[test]
    fn a_hole_on_a_freeform_wall_keeps_the_hole_s_words() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let none = BTreeSet::new();
        let hole = FaceFacts { catch: Catch::Hole, ..facts(Lie::RoundAcross, Shape::Cylinder, [0.0, FRAC_PI_2], Vec::new(), None) };
        let spline = FaceFacts { normals: None, ..facts(Lie::Other, Shape::Other, [0.0, FRAC_PI_2], Vec::new(), None) };
        let faces = vec![hole, spline];
        let read = |creases: &[usize]| {
            let mut rounds = Rounds::default();
            read_round(&faces, 0, &[1], creases, |_| false, &mut rounds);
            rounds
        };
        let rim = read(&[1]);
        assert!(!rim.patched.contains(&0), "{rim:?}");
        assert_eq!(sort_side_rounds(&faces, angle, &none, &rim).refused.first(), Some(&(0, Why::HoleAcross)));
        assert!(read(&[]).patched.contains(&0), "a freeform face met tangentially");
    }

    /// A torus with no proved normals, tangent to a drafted wall, goes to the kernel's draft
    /// where the faces it runs on into smoothly are rounds across the pull (a chain) or have
    /// proved normals that stay upright; beside a face its facts don't record whose normals lean
    /// back (a cone kept undrafted, flaring out below it), it can't be told, so it's refused.
    #[test]
    fn a_torus_beside_a_face_that_leans_back_is_not_left_to_the_kernel() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let side = |face| Tangent { face, shares_edge: true };
        let torus = FaceFacts { normals: None, ..facts(Lie::RoundAcross, Shape::Torus, [0.0, FRAC_PI_2], vec![side(1)], None) };
        let wall = facts(Lie::Along, Shape::Plane, [FRAC_PI_2, FRAC_PI_2], Vec::new(), Some(1));
        let flaring = facts(Lie::Along, Shape::Cone, [FRAC_PI_2, FRAC_PI_2 + 2.0 * UNDERCUT_SLACK], Vec::new(), None);
        let upright = facts(Lie::Along, Shape::Cone, [FRAC_PI_2 - 0.2, FRAC_PI_2 + UNDERCUT_SLACK], Vec::new(), None);
        let chain = FaceFacts { normals: None, ..facts(Lie::RoundAcross, Shape::Cylinder, [0.0, FRAC_PI_2], Vec::new(), None) };
        let faces = vec![torus, wall, flaring, upright, chain];
        let kept = BTreeSet::from([2, 3]);
        let read = |beside: &[usize]| {
            let mut rounds = Rounds::default();
            read_round(&faces, 0, beside, &[], |g| g == 1, &mut rounds);
            rounds
        };
        let refused = |rounds: &Rounds| sort_side_rounds(&faces, angle, &kept, rounds).refused.iter().any(|(i, _)| *i == 0);
        let leaning = read(&[1, 2]);
        assert!(leaning.trimmed.contains(&0) && refused(&leaning), "{leaning:?}");
        for beside in [&[1, 3][..], &[1, 4], &[1]] {
            let rounds = read(beside);
            assert!(!rounds.trimmed.contains(&0) && !refused(&rounds), "{beside:?}: {rounds:?}");
        }
    }

    /// A torus whose proved range only reaches past upright (a boss's top round, 0° to 90.37°:
    /// #40694) is judged by the two faces it meets tangentially along its edges, each upright (the
    /// post's wall and the boss's top), and goes to the kernel's draft. A torus whose range
    /// straddles the threshold and that meets only one face it can be judged by (an S-flare on a
    /// knob, two tori running on into each other below a wall: solidcore records no torus beside a
    /// torus), or meets one that leans back (a face facing down), keeps its range: an undercut.
    #[test]
    fn a_straddling_torus_is_judged_by_its_faces_only_where_two_are_upright() {
        use std::f64::consts::{FRAC_PI_2, PI};
        let angle = 3f64.to_radians();
        let none = BTreeSet::new();
        let side = |face| Tangent { face, shares_edge: true };
        let wall = |plane| facts(Lie::Along, Shape::Cylinder, [FRAC_PI_2, FRAC_PI_2], Vec::new(), plane);
        let sorted = |faces: &mut Vec<FaceFacts>| {
            tori_within_their_faces(faces, &none);
            sort_side_rounds(faces, angle, &none, &Rounds::default())
        };
        // the boss's top round, tangent to the post's wall and to the top
        let mut boss = vec![
            facts(Lie::Other, Shape::Torus, [0.0, FRAC_PI_2 + 0.372f64.to_radians()], vec![side(1), side(2)], None),
            wall(None),
            facts(Lie::Across, Shape::Plane, [0.0, 0.0], Vec::new(), Some(2)),
        ];
        let done = sorted(&mut boss);
        assert_eq!(boss[0].normals, None);
        assert!(done.refused.is_empty(), "{done:?}");
        // the S-flare: a concave torus below the upper wall, then a convex one above the lower
        // wall, meeting each other facing straight down; each records only its own wall
        let mut flare = vec![
            facts(Lie::Other, Shape::Torus, [FRAC_PI_2, PI], vec![side(2)], None),
            facts(Lie::Other, Shape::Torus, [FRAC_PI_2 - 0.1, PI], vec![side(3)], None),
            wall(None),
            wall(None),
        ];
        let refused = sorted(&mut flare).refused;
        assert!(flare[0].normals.is_some() && flare[1].normals.is_some());
        assert!(refused.contains(&(0, Why::Undercut)) && refused.contains(&(1, Why::Undercut)), "{refused:?}");
        // two faces met along edges, one of them facing down
        let mut under = vec![
            facts(Lie::Other, Shape::Torus, [FRAC_PI_2 - 0.1, PI], vec![side(1), side(2)], None),
            wall(None),
            facts(Lie::Across, Shape::Plane, [PI, PI], Vec::new(), Some(2)),
        ];
        let refused = sorted(&mut under).refused;
        assert!(under[0].normals.is_some() && refused.contains(&(0, Why::Undercut)), "{refused:?}");
    }

    /// A round across the pull rides two drafted planes only where it meets them along edges:
    /// tangent to them only as surfaces, elsewhere on the body, its normals aren't bounded by
    /// theirs, so it doesn't count as having the draft.
    #[test]
    fn a_round_rides_only_planes_it_meets_along_an_edge() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let drafted = FRAC_PI_2 - 4f64.to_radians();
        let side = |face, shares_edge| Tangent { face, shares_edge };
        let with = |shares_edge| {
            vec![
                facts(Lie::RoundAcross, Shape::Cylinder, [0.2, FRAC_PI_2], vec![side(1, shares_edge), side(2, shares_edge)], None),
                facts(Lie::Other, Shape::Plane, [drafted, drafted], Vec::new(), Some(1)),
                facts(Lie::Other, Shape::Plane, [drafted, drafted], Vec::new(), Some(2)),
            ]
        };
        assert!(rides_drafted_planes(&with(true), 0, angle, Some(FRAC_PI_2)));
        assert!(!rides_drafted_planes(&with(false), 0, angle, Some(FRAC_PI_2)));
    }

    /// A boss's top round cut through its axis is refused beside a wall it meets along an edge,
    /// not beside one tangent to its surface elsewhere on the body.
    #[test]
    fn a_ring_cut_through_its_axis_is_refused_only_beside_a_wall_it_meets() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 3f64.to_radians();
        let with = |shares_edge| {
            vec![
                facts(Lie::CutThroughAxis, Shape::Torus, [0.0, FRAC_PI_2], vec![Tangent { face: 1, shares_edge }], None),
                facts(Lie::Along, Shape::Plane, [FRAC_PI_2, FRAC_PI_2], Vec::new(), Some(1)),
            ]
        };
        let refused = |facts: &[FaceFacts]| sort_side(facts, angle, &BTreeSet::new()).refused;
        assert_eq!(refused(&with(true)), vec![(0, Why::TooLittle)]);
        assert!(refused(&with(false)).is_empty());
    }

    /// A split side's name passes over a name a suppressed feature's body keeps.
    #[test]
    fn a_side_s_name_passes_over_a_reserved_name() {
        let mut st = ModelState::default();
        assert_eq!(free_name(&st, "Block (pos)".into()), "Block (pos)");
        st.reserved_body_names.insert("Block (pos)".into());
        assert_eq!(free_name(&st, "Block (pos)".into()), "Block (pos)'");
    }

    /// Work on a helper thread hands back the result-version families it used, which the
    /// evaluation thread then names as if it had done the work itself; the helper thread's own
    /// marks don't leak, and the families marked before are kept.
    #[test]
    fn a_helper_s_families_land_on_the_evaluation_thread() {
        use kernel::result_versions::{Family, take_used};
        let _ = take_used();
        let c = std::thread::scope(|scope| {
            scope.spawn(|| carried(|| Ok(kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0))?))).join().unwrap()
        });
        assert!(c.used.has(Family::Make), "{:?}", c.used);
        assert!(take_used().is_empty(), "nothing marked here until it lands");
        assert!(landed(c).is_ok());
        assert!(take_used().has(Family::Make));
        // on this thread: what was marked before stays marked
        let _ = kernel::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0));
        let c = carried(|| Ok(()));
        assert!(c.used.is_empty());
        assert!(take_used().has(Family::Make));
    }

    /// A helper's kernel error keeps its failure code on the evaluation thread once it lands,
    /// as the feature's failure reads it there.
    #[test]
    fn a_helper_s_failure_code_lands_with_its_error() {
        let code = kernel::ErrorCode { call: "draft".into(), kind: 3, operation: "offset::draft".into(), class: "refusal".into() };
        let c = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    carried::<()>(|| {
                        Err(DocError::Kernel(kernel::failure::with_code(kernel::KernelError::Invalid("a wall closes".into()), Some(code.clone()))))
                    })
                })
                .join()
                .unwrap()
        });
        assert_eq!(c.code, Some(code.clone()));
        match landed(c) {
            Err(DocError::Kernel(e)) => assert_eq!(kernel::failure::code_for(&e), Some(code)),
            other => panic!("{other:?}"),
        }
    }

    /// Each kernel cause a draft of one side is refused with reads as its advice, by method: the
    /// typed cause (`OffsetCause`, as the kernel-api maps it), never the words. A refusal with no
    /// cause, or a cause a method has no advice for, is passed on as the kernel's.
    #[test]
    fn each_kernel_cause_reads_as_its_method_s_advice() {
        use kernel::OffsetCause as Cause;
        let refused = |cause: Option<Cause>| kernel::KernelError::Wrapper {
            call: "SMLib draft: operation".into(),
            error: kernel::api::CallError { words: "refused".into(), operation_failed: false, offset: cause, face: None },
            note: String::new(),
        };
        let says = |cause, method, kept: &str| match refusal(refused(Some(cause)), method, "Part", kept, 3f64.to_radians()) {
            DocError::Invalid(words) => words,
            other => panic!("{cause:?} {method:?}: {other:?}"),
        };
        for closes in [Cause::FaceCloses, Cause::EdgeVanishes] {
            assert!(says(closes, PartingMethod::Shrink, "").contains("with Shrink: a wall narrows to nothing"));
            assert!(says(closes, PartingMethod::Enlarge, "F4:side").contains("past a face kept with its taper beside it (F4:side)"));
            assert!(says(closes, PartingMethod::Enlarge, "").contains("can't close the drafted walls"));
        }
        assert!(says(Cause::FailsCheck, PartingMethod::Shrink, "").contains("either a wall narrows to nothing"));
        for gap in [Cause::LoopGap, Cause::NotManifold] {
            assert!(says(gap, PartingMethod::Enlarge, "").contains("can't close the drafted walls"));
        }
        assert!(says(Cause::LoopsCross, PartingMethod::Enlarge, "").contains("Part at 3° with Enlarge: enlarged walls would run into each other"));
        // no advice for these: the kernel's own error, unchanged
        for (cause, method) in [
            (Some(Cause::FailsCheck), PartingMethod::Enlarge),
            (Some(Cause::LoopGap), PartingMethod::Shrink),
            (Some(Cause::NotManifold), PartingMethod::Shrink),
            (Some(Cause::LoopsCross), PartingMethod::Shrink),
            (None, PartingMethod::Enlarge),
        ] {
            assert!(
                matches!(refusal(refused(cause), method, "Part", "", 3f64.to_radians()), DocError::Kernel(e) if e == refused(cause)),
                "{cause:?} {method:?}"
            );
        }
        let plain = kernel::KernelError::Failed("draft: refused".into());
        assert!(matches!(refusal(plain.clone(), PartingMethod::Shrink, "Part", "", 3f64.to_radians()), DocError::Kernel(e) if e == plain));
    }

    /// #35612: a round (a Fillet's face, by its name) with too little draft on a freeform body
    /// keeps the rounds' reason and advice (move Parting Draft before the Fillet); a freeform
    /// face that isn't a round keeps its own, and other reasons are left as they are.
    #[test]
    fn a_freeform_round_with_too_little_draft_is_a_round_that_can_t_follow() {
        let names: Vec<String> = ["F4:side:e1", "F5:blend(F4:side:e1|F4:end)", "F1:+x"].iter().map(|n| n.to_string()).collect();
        let refused = [(0, Why::Freeform), (1, Why::Freeform), (2, Why::Undercut), (7, Why::Freeform)];
        assert_eq!(rounds_as_rounds(&names, &refused), vec![(0, Why::Freeform), (1, Why::TooLittle), (2, Why::Undercut), (7, Why::Freeform)]);
    }

    /// #35612: what the kernel proves about a freeform face decides it, whatever its range of
    /// normals: a point leaning back is an undercut; no point short of the angle keeps it as it
    /// is (its taper); a point short of it is a freeform face with too little draft; neither
    /// proved is a face that can't be checked. A face not asked about is sorted as before.
    #[test]
    fn what_the_kernel_proves_about_a_freeform_face_decides_it() {
        use std::f64::consts::FRAC_PI_2;
        let angle = 2f64.to_radians();
        // reaching a degree past square to the pull: an undercut by its range alone
        let wide = facts(Lie::Other, Shape::Other, [FRAC_PI_2 - 0.5, FRAC_PI_2 + 0.02], Vec::new(), None);
        let side = |proved: Option<Proved>| sort_side_with(std::slice::from_ref(&wide), angle, &BTreeSet::new(), &[proved]);
        let point = NormalsPast::Somewhere { point: Vec3::new(1.0, 2.0, 3.0) };
        let by = |leans_back, short| Some(Proved { leans_back, short });
        assert_eq!(side(by(true, NormalsPast::Unknown)).refused, vec![(0, Why::Undercut)]);
        assert_eq!(side(by(false, point)).refused, vec![(0, Why::Freeform)]);
        assert_eq!(side(by(false, NormalsPast::Unknown)).refused, vec![(0, Why::Unproved)]);
        let kept = side(by(false, NormalsPast::Nowhere));
        assert!(kept.refused.is_empty(), "{kept:?}");
        assert_eq!(kept.done, vec![Done::KeptTaper]);
        assert_eq!(side(None).refused, vec![(0, Why::Undercut)]);
    }
}
