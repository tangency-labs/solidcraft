//! Multi-section blends: one face that runs through many cross-sections and still leaves the
//! first and last of them the way a support surface wants.
//!
//! The sections run in order along the face's **u**, each sampled at the same `samples` stations
//! along the face's **v**. Section `i` sits at `u = i/(n−1)`, and the face passes through it
//! exactly: its v-curve there is that section's own cross-section curve through its stations.
//! Along v the stations are interpolated by a B-spline of degree `min(3, samples − 1)` — the same
//! interpolation [`crate::bridge`] builds its boundary curves with — so every station of every
//! section lies on the face.
//!
//! Along u the face is a B-spline whose knots are clamped at both ends and repeated at every
//! interior section, so every span is one Bézier; a span's leading control rows are the Hermite
//! rows of `bridge::section` — position, tangent (`leave`), curvature (`bend`) and change of
//! curvature (`bend_change`), scaled to that span's parameter interval. The degree is the largest
//! `c + c′ − 1` over the spans (`c` conditions at the section the span leaves, `c′` at the one it
//! arrives at), and a span whose two ends carry fewer conditions than that is elevated exactly,
//! which moves no point of the curve. A blend of two sections is therefore the [`crate::bridge`]
//! of those two boundaries, only with the two parameters the other way round.
//!
//! **The first and last section** take their tangent, curvature and change of curvature from the
//! caller's frames, exactly as a bridge takes them from a support surface's boundary, and hold
//! them to the requested [`Continuity`] (G0 up to G3). The `leave` direction of the last section's
//! frames points back into the blend, towards the interior, as a bridge's far boundary does.
//!
//! **Interior sections** take nothing from the caller's frames but their positions: the run
//! direction's tangent there is the secant of the two neighbouring sections' stations, its
//! curvature their second difference and its change of curvature their third difference, all
//! along the run. The two spans that meet at such a section are given exactly those rows, so they
//! agree in ∂/∂u, ∂²/∂u² and ∂³/∂u³ there and the joint is **C³** in the run parameter (hence G³)
//! whenever a fourth station is there to take the third difference over — that is, whenever the
//! blend runs through at least four sections. A blend of exactly three sections has only its one
//! interior section's two neighbours to read, so no third difference can be taken: the interior
//! section then keeps position, tangent and curvature only and its joint is **C²** (G²). Dropping
//! interior conditions, never the surface, is also how this blend stays within
//! [`MAX_SPLINE_DEGREE`]: a section family asks for at most `c + c′ − 1 ≤ 7` at the four conditions
//! a section can carry today, and a caller that ever asked for more would lose interior
//! conditions (change of curvature first, then curvature, then tangent) rather than fail.
//!
//! `crown` scales how fast the face leaves the first and the last section (0 the plain blend, up
//! to 3 fuller, down to −0.9 flatter), exactly as a bridge's crown does. It shapes the middle of
//! each end span and leaves every joint's conditions alone.
//!
//! The surface is solidcore's ([`solidcore_ops::sweep::railed::loft_blend`], its
//! `sweep::section_blend`), and so are a section's frames read off a body
//! ([`solidcore_ops::sweep::railed::section_frames_ordered`]): this module only turns picks into
//! the body's edges and the frames into solidcore's, and checks the continuity a bridge builds.

use solidcore_ops::sweep::railed::{self, STRIPS_BEND_APART, STRIPS_BEND_CHANGE_APART, STRIPS_LEAVE_APART};
use solidcore_record::Vec3;

use solidcraft_kernel_api::PointPiece;
use solidcraft_kernel_api::op_values::{ClosedLoftSection, SpaceLoftSection};

use crate::body::Body;
use crate::bridge::{Continuity, Frame};
use crate::{KernelError, Result};

/// Most cross-sections one blend may run through (solidcore's `section_blend::MAX_SECTIONS`).
pub const MAX_BLEND_SECTIONS: usize = 50;
/// Fewest stations one cross-section may be sampled at (a straight line across it).
pub const MIN_BLEND_STATIONS: usize = 2;
/// Most stations one cross-section may be sampled at (solidcore's `section_blend::MAX_STATIONS`).
pub const MAX_BLEND_STATIONS: usize = 257;

/// The least share of the leave direction the support face's tangent plane must keep for
/// [`section_frames`]: a direction nearer the face's normal has no tangent plane to leave in. A
/// shallow loft whose next section lies well to the side keeps a small share (0.18 for one 3.6 out
/// and 0.6 down) and still builds smooth; one across the wall, at a right angle to it, keeps none.
const MIN_IN_PLANE: f64 = 0.05;

/// The share of the leave direction from which a blend is not looked at for a fold
/// ([`refuse_folded`]). Below it the direction, turned into a curved face at each station, swings
/// within a few degrees from straight on to nearly along the edge, and a wide blend can run over
/// itself there while a narrow one is smooth: no single share tells the two apart.
const CLEAR_IN_PLANE: f64 = 0.2;

/// The share of the leave direction from which a blend is taken as it is ([`straight_on_is_clear`]).
/// Of 672 blends from a round wall to arcs from half to 2.5 times as wide, none with a larger share
/// folded or bent to less than half the radius of the one left from the middle of the edge; the
/// largest share of one that did was 0.59.
const STRAIGHT_IN_PLANE: f64 = 0.7;

/// How much tighter a blend straight on may bend than the one left from the middle of the edge
/// before that one is taken ([`bends_much_tighter`]).
const MUCH_TIGHTER: f64 = 0.5;

/// What an end held past G0 is told where the blend cannot leave through its face.
const LIES_IN_NO_FACE: &str =
    "the direction towards the next section lies in no face at the picked edges: set that end to G0, or move the next section";

/// A blend surface through `sections`, in order, that leaves the first and the last of them with
/// the continuity their frames ask for.
///
/// Each section is one cross-section: `samples` stations (`samples` must match every section's
/// length, so that the stations correspond from one section to the next). Section `i` is
/// interpolated at `u = i/(n−1)`, and its stations run along `v`, so the face of the body holds
/// every station of every section. `orders[0]` and `orders[1]` are what the face holds at the
/// first and the last section, read from their frames; the interior sections join the face
/// smoothly by finite differences along the run (see the module comment for the order each joint
/// holds). `crown` scales how fast the face leaves the first (`crown[0]`) and the last
/// (`crown[1]`) section and must be within −0.9 and 3.
///
/// Refused, without ever panicking: fewer than 2 or more than [`MAX_BLEND_SECTIONS`] sections,
/// sections of unequal station counts or a `samples` below [`MIN_BLEND_STATIONS`] or above
/// [`MAX_BLEND_STATIONS`], a frame that is not finite or a `leave` with no direction, a crown
/// outside its range, and two neighbouring sections that meet at a station (no room for a blend).
pub fn loft_blend(sections: &[Vec<Frame>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<Body> {
    let ends = end_orders(orders)?;
    let frames = blend_sections(sections, samples)?;
    let sheet = railed::loft_blend(&frames, ends, crown).map_err(|e| crate::body::ops_failure("loft blend", e))?;
    sheet_body(&sheet)
}

/// [`loft_blend`] in strips side by side along the cross-sections (`strips[j][i]` is section `i`
/// of strip `j`), sewn into one surface: for an end whose edge chain runs along several faces,
/// one strip for each. Refused where two strips do not carry on from one another.
pub fn loft_blend_strips(strips: &[Vec<Vec<Frame>>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<Body> {
    let ends = end_orders(orders)?;
    let frames = strips.iter().map(|s| blend_sections(s, samples)).collect::<Result<Vec<_>>>()?;
    let sheets = railed::loft_blend_strips(&frames, ends, crown).map_err(|e| match e {
        solidcore_ops::Error::Refused { reason, .. } if reason.contains(STRIPS_LEAVE_APART) => {
            KernelError::Invalid("the faces beside the picked edges do not run smoothly into one another".into())
        }
        solidcore_ops::Error::Refused { reason, .. } if reason.contains(STRIPS_BEND_APART) => KernelError::Invalid(
            "the faces beside the picked edges curve differently where they meet; use g1 continuity, or put the next section straight on from them"
                .into(),
        ),
        solidcore_ops::Error::Refused { reason, .. } if reason.contains(STRIPS_BEND_CHANGE_APART) => KernelError::Invalid(
            "the curvature of the faces beside the picked edges changes differently where they meet; use g2 continuity or lower".into(),
        ),
        e => crate::body::ops_failure("loft blend", e),
    })?;
    let bodies = sheets.iter().map(sheet_body).collect::<Result<Vec<_>>>()?;
    let refs: Vec<&Body> = bodies.iter().collect();
    crate::surfaces::stitch(&refs, 0.0)
}

/// Refuses the blend `body` where it runs over itself and one of its ends leaves its face with
/// less than [`CLEAR_IN_PLANE`] of its direction in the face's plane. `ends` are the frames of
/// [`section_frames_in_parts`] for each end held past G0, with the direction they were read along.
pub fn refuse_folded(body: &Body, ends: &[(Vec<Frame>, Vec3)]) -> Result<()> {
    if keeps_in_face(ends, CLEAR_IN_PLANE) || tightest_bend(body)?.is_some() {
        return Ok(());
    }
    Err(KernelError::Invalid(LIES_IN_NO_FACE.into()))
}

/// Whether every one of `ends` (as [`refuse_folded`] takes them) leaves so far along its face that
/// the blend neither folds nor bends much more tightly than a steeper one would.
pub fn straight_on_is_clear(ends: &[(Vec<Frame>, Vec3)]) -> bool {
    keeps_in_face(ends, STRAIGHT_IN_PLANE)
}

/// Whether the blend `straight` runs over itself, or bends to less than half the least radius of
/// `steeper`, which does not run over itself.
pub fn bends_much_tighter(straight: &Body, steeper: &Body) -> Result<bool> {
    let Some(steeper) = tightest_bend(steeper)? else { return Ok(false) };
    Ok(tightest_bend(straight)?.is_none_or(|least| least < steeper * MUCH_TIGHTER))
}

/// Whether the blend `body` runs over itself.
pub fn folds(body: &Body) -> Result<bool> {
    Ok(tightest_bend(body)?.is_none())
}

/// Whether each of `ends` keeps at least `share` of its direction in its face's plane.
fn keeps_in_face(ends: &[(Vec<Frame>, Vec3)], share: f64) -> bool {
    ends.iter().all(|(frames, leave)| railed::share_in_face(&ops_frames(frames), [leave.x, leave.y, leave.z]) >= share)
}

/// The least radius the blend `body` bends to, infinite for a flat one; `None` where it runs over
/// itself.
fn tightest_bend(body: &Body) -> Result<Option<f64>> {
    let form = body.ops_body_result("loft blend", || KernelError::Invalid("a mesh body has no blend to look at".into()))?;
    let failed = |e| crate::body::ops_failure("loft blend", e);
    if railed::blend_folds(&form.0).map_err(failed)? {
        return Ok(None);
    }
    Ok(Some(railed::blend_least_radius(&form.0).map_err(failed)?.unwrap_or(f64::INFINITY)))
}

/// Frames as solidcore's.
fn ops_frames(frames: &[Frame]) -> Vec<railed::BlendFrame> {
    let a = |v: Vec3| [v.x, v.y, v.z];
    frames.iter().map(|f| railed::BlendFrame { p: a(f.p), leave: a(f.leave), bend: a(f.bend), bend_change: a(f.bend_change) }).collect()
}

/// A blend's cross-sections as solidcore's, each checked to have `samples` stations.
fn blend_sections(sections: &[Vec<Frame>], samples: usize) -> Result<Vec<Vec<railed::BlendFrame>>> {
    if !(MIN_BLEND_STATIONS..=MAX_BLEND_STATIONS).contains(&samples) {
        return Err(KernelError::Invalid(format!("a cross-section takes {MIN_BLEND_STATIONS} to {MAX_BLEND_STATIONS} stations")));
    }
    if sections.iter().any(|s| s.len() != samples) {
        return Err(KernelError::Invalid("every cross-section must have the same number of stations".into()));
    }
    // A frame always names the direction the blend leaves in, though solidcore reads it only at
    // the first and the last section.
    if sections.iter().flatten().any(|f| f.leave.x == 0.0 && f.leave.y == 0.0 && f.leave.z == 0.0) {
        return Err(KernelError::Invalid("a cross-section's frame leaves in no direction".into()));
    }
    Ok(sections.iter().map(|s| ops_frames(s)).collect())
}

fn sheet_body(sheet: &solidcore_ops::Body) -> Result<Body> {
    let (record, _) = sheet.to_record().map_err(|e| crate::body::ops_failure("loft blend", e))?;
    Body::from_record(record)
}

/// The continuity of a blend's two ends as solidcore's, refused past what a blend builds.
fn end_orders(orders: [Continuity; 2]) -> Result<[railed::Continuity; 2]> {
    let mut ends = [railed::Continuity::G0; 2];
    for (g, end) in orders.into_iter().zip(ends.iter_mut()) {
        crate::continuity_order::built_by(g, crate::continuity_order::Construction::Bridge)?;
        *end = match g {
            Continuity::G0 => railed::Continuity::G0,
            Continuity::G1 => railed::Continuity::G1,
            Continuity::G2 => railed::Continuity::G2,
            Continuity::G3 => railed::Continuity::G3,
            Continuity::G4 => return Err(KernelError::Invalid("a blend holds at most G3 at its ends".into())),
        };
    }
    Ok(ends)
}

/// Whether the edges of `body` picked at `edges` make a chain that closes on itself.
pub fn section_closes(body: &Body, edges: &[Vec3]) -> Result<bool> {
    let chain = crate::bridge::chain(body, edges)?;
    Ok(crate::bridge::chain_closes(body, &chain))
}

/// A sheet of one face through closed sections, in order, and whether one of them has a corner.
///
/// solidcore reads and pairs the sections ([`solidcore_ops::sweep::railed::closed_loft`]): the way
/// a section is drawn round and where it starts make no difference. A corner is rounded by the
/// curve through the `samples` stations of its section, except at the sheet's own seam. A body's
/// edges without corners at either end get more stations where the sheet would otherwise lie too far
/// from them for a stitch to sew the two.
pub fn closed_loft(sections: &[ClosedLoftSection<'_, Body>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<(Body, bool)> {
    let ends = end_orders(orders)?;
    // Each body's form first: the sections below borrow them.
    let mut read = Vec::with_capacity(sections.len());
    for section in sections {
        read.push(match section {
            ClosedLoftSection::Edges { body, edges } => {
                let chain = crate::bridge::chain(body, edges)?;
                let form = body.ops_body_result("loft blend", || KernelError::Invalid("a mesh body has no edges to blend from".into()))?;
                (Some(form), chain.iter().map(|&(e, _)| e).collect::<Vec<usize>>(), (Vec::new(), Vec::new()))
            }
            ClosedLoftSection::Curves { section, chords } => (None, Vec::new(), section_curves(section, chords)?),
        });
    }
    let closed: Vec<railed::ClosedSection<'_>> = read
        .iter()
        .map(|(form, edges, (curves, chords))| match form.as_deref() {
            Some((body, order)) => railed::ClosedSection::Edges { body, order: Some(order), edges: edges.clone() },
            None => railed::ClosedSection::Curves { curves: curves.clone(), chords: chords.clone() },
        })
        .collect();
    let reach = sections
        .iter()
        .filter_map(|section| match section {
            ClosedLoftSection::Edges { body, .. } => Some(crate::surfaces::stitch_reach(body.size())),
            ClosedLoftSection::Curves { .. } => None,
        })
        .fold(f64::INFINITY, f64::min);
    // Well inside what Stitch bridges: a gap as wide as its tolerance is sewn, and then refused by
    // the check of the result. Half of it still sews, where no sheet comes nearer.
    let follow = [0.1 * reach, 0.5 * reach];
    let made = railed::closed_loft(&closed, ends, crown, samples, follow).map_err(|e| match e {
        // solidcore says what to change; its routine's name is not the user's.
        solidcore_ops::Error::Refused { reason, .. } => KernelError::Invalid(reason.into()),
        e => crate::body::ops_failure("loft blend", e),
    })?;
    let (record, _) = made.body.to_record().map_err(|e| crate::body::ops_failure("loft blend", e))?;
    Ok((Body::from_record(record)?, made.corners))
}

/// The curves of a closed sketch section, exactly, with the small gaps its curves may meet with
/// closed, and which of them are the chord after the one before on one curve held by points.
fn section_curves(section: &SpaceLoftSection, chords: &[bool]) -> Result<(Vec<solidcore_ops::sweep::Curve>, Vec<bool>)> {
    let (mut spans, _) = crate::surfaces::space_section_spans(0, section, &[])?;
    crate::surfaces::close_round(&mut spans);
    let chords = match section {
        SpaceLoftSection::Planar { .. } => chords.to_vec(),
        SpaceLoftSection::Space(path) => {
            let pieces: Vec<usize> = crate::point_path::path_segs_by_piece(path)?.into_iter().map(|(_, piece)| piece).collect();
            let by_points = |piece: &usize| matches!(path.pieces.get(*piece), Some(PointPiece::Polyline(_)));
            // (a path's first segment starts its first curve)
            std::iter::once(false).chain(pieces.windows(2).map(|w| w[0] == w[1] && by_points(&w[0]))).collect()
        }
    };
    Ok((spans.iter().map(crate::smlib_sweeps::path_curve).collect::<Result<_>>()?, chords))
}

/// The frames of one cross-section picked as an edge chain of a body, sampled at `stations`
/// stations: the chain itself, with the neighbouring face's tangent plane, curvature vector and
/// change of curvature read along `leave` — the direction the blend runs on from this section —
/// exactly as [`crate::bridge::frames`] reads a support surface's own boundary.
///
/// Hand the result to [`loft_blend`] as one section. The face the section repeats is the body's
/// face that holds the whole chain and faces the run best; `leave` must have a part in that face's
/// tangent plane (a direction normal to it has no tangent plane to leave in). The last section's
/// `leave` runs back into the blend, towards the section before it.
pub fn section_frames(body: &Body, edges: &[Vec3], leave: Vec3, stations: usize) -> Result<Vec<Frame>> {
    first_part(section_frames_in_parts(body, edges, leave, stations, &[[0.0, 1.0]])?)
}

/// The shares of an open edge chain's length at which it passes from one of the body's faces to
/// the next: a blend held past G0 there takes a strip for each part ([`loft_blend_strips`]).
/// Empty for a chain one face bounds, and for a closed one.
pub fn face_breaks(body: &Body, edges: &[Vec3]) -> Result<Vec<f64>> {
    let chain = crate::bridge::chain(body, edges)?;
    if crate::bridge::chain_closes(body, &chain) {
        return Ok(Vec::new());
    }
    let form = body.ops_body_result("loft blend", || KernelError::Invalid("a mesh body has no edges to blend from".into()))?;
    let (ops, order) = &*form;
    let edges: Vec<usize> = chain.iter().map(|&(e, _)| e).collect();
    railed::face_breaks_ordered(ops, Some(order), &edges).map_err(|e| crate::body::ops_failure("loft blend", e))
}

/// The frames of the one part asked for.
fn first_part(parts: Vec<Vec<Frame>>) -> Result<Vec<Frame>> {
    parts.into_iter().next().ok_or_else(|| KernelError::Failed("loft blend: a section without frames".into()))
}

/// Where to cut the cross-sections of a loft held past G0 on chains over several faces, given the
/// [`face_breaks`] of its first and last section and which sections run the other way than the
/// first: for each section its parts, in strip order, for [`section_frames_in_parts`] and
/// [`section_positions_in_parts`]. The frames of a section that runs the other way are then
/// reversed, part by part.
pub fn strip_parts(breaks: [&[f64]; 2], turned: &[bool]) -> Vec<Vec<[f64; 2]>> {
    railed::strip_parts(breaks, turned)
}

/// [`section_frames`] on each of the `parts` of the chain, a part running between two shares of
/// its length: it repeats the face its own edges bound, one for all parts between two breaks.
pub fn section_frames_in_parts(body: &Body, edges: &[Vec3], leave: Vec3, stations: usize, parts: &[[f64; 2]]) -> Result<Vec<Vec<Frame>>> {
    let chain = crate::bridge::chain(body, edges)?;
    // solidcore refuses a leave that is not finite or has no length, and makes it a unit vector.
    let form = body.ops_body_result("loft blend", || KernelError::Invalid("a mesh body has no edges to blend from".into()))?;
    let (ops, order) = &*form;
    let edges: Vec<usize> = chain.iter().map(|&(e, _)| e).collect();
    let frames = railed::section_frames_ordered(ops, Some(order), &edges, [leave.x, leave.y, leave.z], stations, MIN_IN_PLANE, parts).map_err(
        |e| match e {
            // solidcore names its own routine; the caller's refusal says what to change: the run
            // lies across the face's normal, so an end held past G0 cannot leave through it.
            solidcore_ops::Error::Refused { reason, .. } if reason.contains("lies in no face at the chain") => {
                KernelError::Invalid(LIES_IN_NO_FACE.into())
            }
            solidcore_ops::Error::Refused { reason, .. }
                if reason.contains("direction that is not finite") || reason.contains("direction of no length") =>
            {
                KernelError::Invalid("the leave direction must be a finite vector".into())
            }
            e => crate::body::ops_failure("loft blend", e),
        },
    )?;
    Ok(frames.into_iter().map(frames_here).collect())
}

/// The frames of one cross-section picked as an edge chain of a body, for a section the blend
/// holds by position alone (an interior one, or an end at G0): the chain at the stations
/// [`section_frames`] puts on it (the same chain walk and arc lengths), each leaving along `leave`
/// and bending nowhere. No face of the body is read, so the run may leave the chain in any
/// direction.
pub fn section_positions(body: &Body, edges: &[Vec3], leave: Vec3, stations: usize) -> Result<Vec<Frame>> {
    first_part(section_positions_in_parts(body, edges, leave, stations, &[[0.0, 1.0]])?)
}

/// [`section_positions`] on each of the `parts` of the chain.
pub fn section_positions_in_parts(body: &Body, edges: &[Vec3], leave: Vec3, stations: usize, parts: &[[f64; 2]]) -> Result<Vec<Vec<Frame>>> {
    let chain = crate::bridge::chain(body, edges)?;
    // solidcore refuses a leave that is not finite or has no length, and makes it a unit vector.
    let form = body.ops_body_result("loft blend", || KernelError::Invalid("a mesh body has no edges to blend from".into()))?;
    let (ops, order) = &*form;
    let edges: Vec<usize> = chain.iter().map(|&(e, _)| e).collect();
    let frames = railed::section_positions_ordered(ops, Some(order), &edges, [leave.x, leave.y, leave.z], stations, parts).map_err(|e| match e {
        // Say it in the app's words, as `section_frames` does, rather than name solidcore's routine.
        solidcore_ops::Error::Refused { reason, .. } if reason.contains("leave direction") => {
            KernelError::Invalid("the leave direction must be a finite vector".into())
        }
        e => crate::body::ops_failure("loft blend", e),
    })?;
    Ok(frames.into_iter().map(frames_here).collect())
}

fn frames_here(frames: Vec<railed::BlendFrame>) -> Vec<Frame> {
    let v = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    frames.into_iter().map(|f| Frame { p: v(f.p), leave: v(f.leave), bend: v(f.bend), bend_change: v(f.bend_change) }).collect()
}

#[cfg(test)]
#[path = "loft_blend_tests.rs"]
mod tests;
