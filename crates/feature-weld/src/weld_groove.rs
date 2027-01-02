//! Groove welds (#18500): the joint of a groove (butt) weld, read from the two parts the user
//! picked: each part's groove faces as one chain from the toe ([`chain`]), the joint's direction
//! and frame ([`joint_frame`]), and the weld that fills the groove ([`groove_weld`]), or one
//! stretch of it that keeps one section ([`groove_weld_over`]).
//!
//! SolidCraft's own: solidcore and solidcore-ops hold no weld (bherbruck on #18409). Every read
//! here is a kernel call through the kernel interface (`solidcraft_kernel`, after #22903); this
//! module adds the weld's rules and refusals. Nothing writes to a part.
//!
//! | Rust              | What it is                                                         |
//! |-------------------|--------------------------------------------------------------------|
//! | [`GroovePick`]    | One part's side of the joint: its groove faces and its outer face   |
//! | [`JointPart`]     | Which of the two parts something is about                           |
//! | [`Chain`]         | A part's groove faces in order from the toe, and its toe edges      |
//! | [`chain`]         | The chain of one pick                                               |
//! | [`joint_frame`]   | The joint's frame: a plane whose normal is the joint's direction    |
//! | [`groove_weld`]   | The weld: the groove's walls, its fill and its body                  |
//! | [`groove_weld_over`] | The weld over one stretch of the joint                           |
//! | [`groove_weld_to_part_end`] | The weld up to where one part ends (T208)                 |
//! | [`Stretch`]       | A stretch of the joint that keeps one section                       |
//! | [`GrooveWeld`]    | What [`groove_weld`] gives                                          |
//! | [`WeldNote`]      | What the weld tool tells the user about a weld that built           |
//! | [`NoGroove`]      | A joint with no groove modelled: its seams, and the mark on one     |
//! | [`Seam`]          | Where the seam runs on one welded side                              |
//! | [`groove_fillet_weld`] | The weld of a T joint's groove with a fillet over it            |
//! | [`TFillet`]       | The legs of that fillet                                             |
//! | [`groove_weld_on_backing`] | The weld of a groove on a backing strip (T50)              |
//! | [`Backing`]       | The backing strip and its face under the root                       |
//! | [`GrooveRefusal`] | Why a joint is refused                                              |
//!
//! # Not covered
//!
//! A T joint's through part has no toe edge: its outer face is its only groove face, and its
//! toe is where the stem's outer face meets it ([`groove_weld`]). A joint with no groove modelled
//! gets a seam and a flat mark ([`NoGroove`]) only between butt plates. A fillet over a groove
//! ([`groove_fillet_weld`]) is built at T joints only, over the whole joint. A joint whose section
//! changes along it, or whose parts do not run alongside each other all along it, is refused
//! with the stretches that keep one section ([`GrooveRefusal::SectionChanges`], brett19 on
//! #18500, Q56); each one builds on its own ([`groove_weld_over`]). Where the one stretch is
//! just where both parts run alongside (a part ends square before the other), the saved weld
//! builds it with a note ([`groove_weld_to_part_end`], T208). Stretches that lie end to end, where the
//! section steps, the saved weld builds each with its own section ([`stepped`], W25). [`joint_frame`] reads one chain over the whole joint, so a groove face split
//! along the joint into faces side by side is refused there ([`GrooveRefusal::ArrowFaceNotAtToe`]);
//! [`groove_weld`] reads the chain piece by piece (brett19's point 7 on #22033). An outer face
//! split along the joint into faces side by side is not covered: one outer face is picked, so
//! the toe is read only where that face meets the groove. Faces that lie on one surface are read
//! as separate faces.
//!
//! A groove face drawn a little off straight (a draft, a sloppy model) is read as drifting across
//! the joint ([`face_read`]): the weld lies on it from end to end ([`tapered`]), with a notice past
//! [`DRIFT`] (T203, Q135, Q215, Q223); any number of flat groove faces may, and an outer face, on a plate
//! that tapers in thickness (Q269), and a bevel whose angle changes along the joint. Butt plates not level are filled from toe to toe, their offset read for the weld's build
//! to tell ([`HighLow`]); square ends touching with a step between them are
//! no groove, their mark following the step (T202, Q214).
//!
//! A groove on a backing strip ([`groove_weld_on_backing`], T50) is filled through to the strip's
//! face and stops there: the strip's fusion zone is not modelled, and the strip is the same whether
//! it stays on or comes off. Flare-bevel and flare-V grooves are [`crate::weld_flare`]'s.
//!
//! A groove face whose end is not square to the joint (a plate end cut at an angle) is read where
//! its whole section is present ([`groove_weld`]): past that the section shrinks, so the joint is
//! refused with the stretch where every groove face is whole, which builds on its own, as for
//! parts of different length (brett19's point 1 on #22033 review 5). A plate that ends square to
//! the joint before the other is welded up to its end with a note ([`groove_weld_to_part_end`],
//! T208); an end cut at an angle is still refused there, and a weld whose end follows such an end
//! comes later. A J or U face reads its arc from an end square to the joint: one whose
//! ends are both cut at an angle gives no section.

use cad_geom::det::DetMath;
pub(crate) use cad_geom::section_points::near;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::affine;
use solidcraft_kernel::api::UnitNormal;
use solidcraft_kernel::{
    Body, BoolOp, ChannelFill, Contour, FillFailure, FillNote, FillOptions, FillSide, KernelError, PlanarPiece, Straight, boolean,
    extrude_planar_regions, fill_channel, fill_margin, profiles, straight_direction,
};

use crate::weld_inspected::Prepared;

mod tapered;
mod toes;

pub(crate) use tapered::twists;
use tapered::{Stations, cut, root_gap};

mod off_flat;
pub(crate) use off_flat::off_flat_note;

/// Which of the two parts of a joint something is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum JointPart {
    /// The left part (the first one passed).
    Left,
    /// The right part.
    Right,
}

impl std::fmt::Display for JointPart {
    /// As a refusal begins with it; the weld builder puts the part's name in its place.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Left => "the first part",
            Self::Right => "the second part",
        })
    }
}

/// Why a groove joint is refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum GrooveRefusal {
    /// Input the joint cannot take: no groove face picked, or a face the part does not have.
    #[error("{0}")]
    Invalid(&'static str),
    /// The groove faces picked on a part do not form one chain of faces that share edges, from
    /// the toe to the root: record face `face` is off the chain (not joined to it, or a third
    /// neighbour of a face on it).
    #[error("{part}: its groove faces do not join each other in one row: pick faces that share an edge")]
    PicksNotOneChain { part: JointPart, face: usize },
    /// A part's outer face `face` (on the arrow side) does not meet its groove faces at one end
    /// of their chain: there is no toe.
    #[error("{part}: the face the weld is made from does not meet its groove faces at an edge")]
    ArrowFaceNotAtToe { part: JointPart, face: usize },
    /// A part's outer face is one of several groove faces picked on it: a T joint's through part
    /// has its outer face as its only groove face. [`chain`] refuses any outer face among the
    /// groove faces: a through part has no chain.
    #[error("{part}: its outer face is picked as a groove face too: on a T joint's through part pick the outer face alone")]
    TJoint { part: JointPart },
    /// A T joint whose stem (`part`) does not stand on the through part's outer face: the stem's
    /// outer face does not meet that face ahead of the stem's toe, or the stem's groove does not
    /// end on it nor, over a root gap, nearest to it ([`over_gap`]).
    #[error("{part}: its groove does not end on the outer face of the part it stands on")]
    StemOffThroughPart { part: JointPart },
    /// A fillet's leg on `part` ends off that part's outer face: the face is shorter than the leg.
    #[error("{part}: the fillet's leg runs past its outer face")]
    LegPastFace { part: JointPart },
    /// A fillet over a T joint with no groove under it: the stem's toe lies on the through part's
    /// outer face (a square-ended stem), so the stem's side does not run down to C (brett19's
    /// point 4 on #22504).
    #[error("there is no groove under the fillet: the stem's toe is on the through part's face")]
    NoGrooveUnderFillet,
    /// A part's outer face `face` is not a plane.
    #[error("{part}: its outer face at the joint is not flat")]
    OuterFaceNotPlane { part: JointPart, face: usize },
    /// The second part's outer face `face` is not on the arrow side the first one's sets: facing
    /// within 45° of the first outer face's side (a butt) it does not run away from the first
    /// part; facing more out of the joint (a corner) it does not run away from the arrow side; or
    /// it faces neither way: turned back over the groove or into the joint by 45° or more, or by
    /// less than [`same_side`]'s margin short of it, too near 45° to tell (brett19's point A on
    /// #22033 review 6).
    #[error("{part}: its outer face is not on the side the weld is made from: it is turned back over the groove or into it, or too near 45° to tell")]
    OuterFaceWrongSide { part: JointPart, face: usize },
    /// Face `face` of a part (a groove face or its outer face) strays across the joint's direction
    /// by more than the zone tolerance ([`Body::face_straying`]): it does not run straight along
    /// the joint. From the direction search, no direction runs every face straight, and the face
    /// named is the first, in the order the faces are read (the left part's, then the right one's,
    /// each part's outer face last), that strays from the first direction tried. [`groove_weld`]
    /// also names a groove face with no length along the joint.
    #[error("{part}: one of its faces at the groove is not straight along the joint")]
    GrooveFaceNotStraight { part: JointPart, face: usize },
    /// Groove face `face` of a part is never whole across the joint: its runs along the joint
    /// ([`face_read`]) overlap by no more than the zone tolerance (a plate whose ends lean past
    /// each other), so no stretch has its whole section (brett19's point D on #22033 review 6).
    #[error("{part}: its ends lean past each other, so the groove is whole on no stretch of the joint")]
    GrooveFaceNeverWhole { part: JointPart, face: usize },
    /// Groove face `face` of a part is interrupted inside its span along the joint: a hole or
    /// cut-out inside it (a second loop), or a notch in one of its edges along the joint (a run
    /// with a gap, [`face_read`]), so its section is not whole all along (CodeRabbit on #22033).
    #[error("{part}: a hole, cut-out or notch interrupts one of its faces at the groove, so the groove is not whole all along the joint")]
    GrooveFaceInterrupted { part: JointPart, face: usize },
    /// Face `face` of a part (a groove face or its outer face) is a surface whose straightness
    /// along the joint the kernel cannot prove (no bound from [`Body::face_straying`]): it may be
    /// straight, but it is not taken unproved.
    #[error("{part}: one of its faces at the groove could not be shown to run straight along the joint")]
    GrooveFaceNotProved { part: JointPart, face: usize },
    /// The faces give no direction for the joint: no two of their planes are proved apart and none
    /// is a cylinder (a groove of other curved faces between plates whose outer faces are
    /// parallel).
    #[error("the faces give no direction for the joint")]
    DirectionUndetermined,
    /// The groove does not keep one section all along the joint: its section changes at a face
    /// boundary or inside a face, or one part has no groove face over part of it. `stretches`
    /// are the stretches that do keep one section, in order along the joint (none, if no stretch
    /// does); [`groove_weld_over`] builds one of them.
    #[error("{}", stretches_text(stretches))]
    SectionChanges { stretches: Vec<Stretch> },
    /// The groove cannot be filled as asked ([`FillFailure`]); `fit` is the nearest size that
    /// builds, where there is one.
    #[error("{}", fill_text(why, *fit))]
    Fill { why: FillFailure, fit: Option<f64> },
    /// No groove is modelled: the two walls coincide within the zone tolerance (brett19 on
    /// #18500). Its own outcome, not a failure: the weld tool draws a seam line and a flat mark
    /// ([`NoGroove::mark`]) instead of a body that fills a groove.
    #[error("no groove is modelled between the parts: a seam and a mark, no fill")]
    NoGroove(Box<NoGroove>),
    /// The walls are apart, but nowhere by more than `gap` (mm), within the zone tolerance plus
    /// the fill's depth margin ([`fill_margin`]): a sliver too thin to fill or to call no groove
    /// (brett19 on #18500).
    #[error("the groove is a sliver {gap:.6} mm wide: too thin to fill")]
    Sliver { gap: f64 },
    /// Butt plates `opening` apart at the root, past `limit`, the widest root opening that may be
    /// built up by welding before the plates are joined: twice the thinner plate, at most 20 mm
    /// (AWS D1.1:2025 7.21.4.2, also for ISO documents; pg2-1 #3, W30).
    #[error(
        "the plates stand {opening:.2} mm apart at the root, past the {limit:.2} mm a groove weld can bridge (AWS D1.1:2025 7.21.4.2: twice the thinner plate, at most 20 mm): move them {by:.2} mm closer",
        by = .opening - .limit
    )]
    RootOpeningPastLimit { opening: f64, limit: f64 },
    /// The search for a direction the faces all run straight along was not decided (the kernel's
    /// [`Straight::Undecided`]: too many faces for its budget, or bands it cannot reach): the
    /// joint may run straight, but no direction is proved. Not a fault of the picks.
    #[error("the joint's direction could not be decided for these faces")]
    DirectionUndecided,
    /// A groove on a backing strip ([`groove_weld_on_backing`]) whose root is not on the strip's
    /// face `face`: a root off the face (at either end too, where a groove face drifts), the face
    /// not whole under the gap between the roots all along the joint (a strip too narrow or too
    /// short, a hole in it), a face facing away from the groove, or a face that is not flat.
    #[error("the backing strip does not lie under the groove's root all along the joint")]
    BackingNotUnderRoot { face: usize },
    /// A kernel call failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

type Result<T> = std::result::Result<T, GrooveRefusal>;

/// One part's side of a groove joint.
#[derive(Debug, Clone, Copy)]
pub struct GroovePick<'a> {
    /// The part (only read); the faces below are its record face indices.
    pub part: &'a Body,
    /// Its groove faces (bevel, root face, J or U radius, square wall), in any order.
    pub faces: &'a [usize],
    /// Its plate face on the arrow side: the side the weld is made from.
    pub outer: usize,
}

/// A part's groove faces in order from the toe. Only [`chain`] makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    /// The groove faces (record indices), the one beside the outer face first, each next one
    /// sharing an edge with the one before.
    faces: Vec<usize>,
    /// The toe: the edges (record indices) the first face shares with the outer face.
    toe: Vec<usize>,
}

impl Chain {
    /// The groove faces (record indices), the one beside the outer face first, each next one
    /// sharing an edge with the one before.
    #[must_use]
    pub fn faces(&self) -> &[usize] {
        &self.faces
    }

    /// The toe: the edges (record indices) the first face shares with the outer face.
    #[must_use]
    pub fn toe(&self) -> &[usize] {
        &self.toe
    }
}

/// The picked groove faces of `pick` as one chain from the toe, read from the part's topology
/// only: which faces share an edge ([`Body::rim_edges`] of each face). The order of the picks
/// changes nothing. `part` names the part in a refusal.
///
/// # Errors
/// [`GrooveRefusal::Invalid`] for no groove face, or a face past the part's faces;
/// [`GrooveRefusal::TJoint`] when the outer face is among the groove faces;
/// [`GrooveRefusal::PicksNotOneChain`] when a face has three picked neighbours or is not joined
/// to the chain; [`GrooveRefusal::ArrowFaceNotAtToe`] when the outer face meets no picked face,
/// more than one, or one that is not an end of the chain. The errors of the kernel calls otherwise.
pub fn chain(pick: &GroovePick<'_>, part: JointPart) -> Result<Chain> {
    let faces = picked(pick, part)?;
    // each face's edges, the outer face's last
    let edges = faces.iter().chain([&pick.outer]).map(|&f| pick.part.rim_edges(&[f])).collect::<solidcraft_kernel::Result<Vec<_>>>()?;
    let outer_edges = edges.last().map_or(&[][..], Vec::as_slice);
    let shared = |a: &[usize], b: &[usize]| a.iter().copied().filter(|e| b.contains(e)).collect::<Vec<usize>>();
    // each picked face's picked neighbours, by position in `faces`
    let mut next: Vec<Vec<usize>> = Vec::with_capacity(faces.len());
    for (i, f) in faces.iter().enumerate() {
        let near: Vec<usize> = (0..faces.len()).filter(|&j| j != i && !shared(&edges[i], &edges[j]).is_empty()).collect();
        if near.len() > 2 {
            return Err(GrooveRefusal::PicksNotOneChain { part, face: *f });
        }
        next.push(near);
    }
    // the toe: the one picked face beside the outer face, at an end of the chain (a closed ring
    // of faces has no end, so it lands here too)
    let beside: Vec<usize> = (0..faces.len()).filter(|&i| !shared(&edges[i], outer_edges).is_empty()).collect();
    let start = match beside.as_slice() {
        [i] if next[*i].len() <= 1 => *i,
        _ => return Err(GrooveRefusal::ArrowFaceNotAtToe { part, face: pick.outer }),
    };
    let mut order = vec![start];
    let mut at = start;
    while let Some(&j) = next[at].iter().find(|&&j| !order.contains(&j)) {
        order.push(j);
        at = j;
    }
    if let Some(off) = (0..faces.len()).find(|i| !order.contains(i)) {
        return Err(GrooveRefusal::PicksNotOneChain { part, face: faces[off] });
    }
    Ok(Chain { toe: shared(&edges[start], outer_edges), faces: order.into_iter().map(|i| faces[i]).collect() })
}

/// The picked groove faces of `pick`, sorted, each once.
///
/// # Errors
/// [`GrooveRefusal::Invalid`] for no groove face, or a face past the part's faces;
/// [`GrooveRefusal::TJoint`] when the outer face is among the groove faces.
fn picked(pick: &GroovePick<'_>, part: JointPart) -> Result<Vec<usize>> {
    let mut faces = pick.faces.to_vec();
    faces.sort_unstable();
    faces.dedup();
    if faces.is_empty() {
        return Err(GrooveRefusal::Invalid("no groove face picked"));
    }
    if faces.iter().chain([&pick.outer]).any(|&f| f >= pick.part.topology().face_count()) {
        return Err(GrooveRefusal::Invalid("a groove or outer face the part does not have"));
    }
    if faces.contains(&pick.outer) {
        return Err(GrooveRefusal::TJoint { part });
    }
    Ok(faces)
}

/// The joint's frame, from both picks: a plane whose normal is the joint's direction `d`, along
/// which every groove and outer face of both parts runs straight. Each pick's groove faces are
/// read as one chain from the toe first ([`chain`]).
///
/// `d` is the direction those faces are proved straight along ([`straight_direction`], the kernel's), the
/// first of these that proves every face straight within the zone tolerance: the cross product of
/// the two plane normals furthest from parallel when two are proved apart; else a direction inside
/// every plane's and cylinder's band (how far `d` may lean for the face to stay within the zone);
/// else a cylinder's axis (a round groove between coplanar plates). Which faces give it depends on
/// their normals only, so the order of the picks and of the parts changes nothing but `d`'s sign.
///
/// The frame (brett19 on #18500): `y` is the left outer face's outward normal with its part along
/// `d` taken out, `x = y × d` ([`affine::frame_axes`], an exact cross product), and `d` takes the
/// sign that makes `x` point out of the left part at its toe: against the direction into the left
/// outer face from its toe edge ([`Body::edge_inward`], read from the face's loop, so an outer face
/// that is not convex is read as a convex one is). Swapping the parts reverses `d`. The origin is
/// the middle of the left toe's first edge. The right outer face must lie on the same side: facing
/// within 45° of `y` (45° out of the joint included) and running from its toe away from the left
/// part (a butt), or facing more along `x` and running from its toe away from the arrow side (a
/// corner). Which it is comes from the outer normal alone, so a face square to the left one
/// (brett19's point 3 on #22033 review 5) and one at 45° out of the joint (his point 2 on #22504)
/// are each decided away from the rounding. Facing back over the groove or down into the joint,
/// the face must clear 45° by a margin ([`same_side`]; his point A on #22033 review 6).
///
/// A T joint has no frame here: a through part's pick (its outer face its only groove face) is
/// refused as [`GrooveRefusal::TJoint`] by [`chain`]. [`groove_weld`] takes a T joint's frame
/// from the stem.
///
/// # Errors
/// The errors of [`chain`] for either pick; [`GrooveRefusal::OuterFaceNotPlane`];
/// [`GrooveRefusal::DirectionUndetermined`]; [`GrooveRefusal::DirectionUndecided`];
/// [`GrooveRefusal::GrooveFaceNotStraight`]; [`GrooveRefusal::GrooveFaceNotProved`];
/// [`GrooveRefusal::OuterFaceWrongSide`]. The errors of the kernel calls otherwise.
pub fn joint_frame(picks: [&GroovePick<'_>; 2]) -> Result<Plane> {
    let parts = [JointPart::Left, JointPart::Right];
    let chains = [chain(picks[0], parts[0])?, chain(picks[1], parts[1])?];
    let outer = [outer_normal(picks[0], parts[0])?, outer_normal(picks[1], parts[1])?];
    // every face of the joint: left part first, groove faces from the toe, then the outer face
    let mut faces: Vec<(JointPart, &GroovePick<'_>, usize)> = Vec::new();
    for ((pick, chain), part) in picks.into_iter().zip(&chains).zip(parts) {
        faces.extend(chain.faces.iter().chain([&pick.outer]).map(|&f| (part, pick, f)));
    }
    let d = direction(&faces)?;
    let [left, right] = picks;
    // chain() gives a toe edge on every chain it makes
    let (Some(&toe), Some(&right_toe)) = (chains[0].toe.first(), chains[1].toe.first()) else {
        return Err(GrooveRefusal::Invalid("a chain with no toe edge"));
    };
    let (frame, _) = signed_frame(left, toe, d, outer[0].value)?;
    let margin = side_margin(picks, &outer, zone_tolerance()?)?;
    same_side(right, JointPart::Right, right_toe, &frame, outer[1].value, margin)?;
    Ok(frame)
}

/// The outward normal of `pick`'s outer face, with its proved bound.
///
/// # Errors
/// [`GrooveRefusal::OuterFaceNotPlane`] for an outer face that is not a plane.
fn outer_normal(pick: &GroovePick<'_>, part: JointPart) -> Result<UnitNormal> {
    match pick.part.face_plane_normal(pick.outer)? {
        Some(n) => Ok(n),
        None => Err(GrooveRefusal::OuterFaceNotPlane { part, face: pick.outer }),
    }
}

/// The outward normal of `pick`'s outer face at its toe: a plane's ([`outer_normal`]), or a cylinder's that
/// runs straight along the joint, a rolled shell's side at its long seam (B6-2, B6-3).
///
/// # Errors
/// [`GrooveRefusal::OuterFaceNotPlane`] for any other face, a tube's side at its end and a T joint's
/// through part among them.
fn side_normal(pick: &GroovePick<'_>, part: JointPart) -> Result<UnitNormal> {
    let round = matches!(solidcraft_kernel::face_surface(pick.part, pick.outer), Some(solidcraft_kernel::FaceSurface::Cylinder { .. }));
    if round
        && !pick.faces.contains(&pick.outer)
        && let Some(toe) = toe_edge(pick, pick.faces)?
        && let [solidcraft_kernel::PathSeg::Line { .. }] = solidcraft_kernel::edge_path(pick.part, toe)?.as_slice()
    {
        let [x, y, z] = edge_middle(pick.part, toe)?;
        if let Some(n) = pick.part.face_normal_at(pick.outer, Vec3::new(x, y, z))? {
            // shortcut: rounded, not certified; a proved bound for it if a side this near 45° comes up
            return Ok(UnitNormal { value: point(n), bound: f64::EPSILON });
        }
    }
    outer_normal(pick, part)
}

/// The way out between the sides of a butt joint where one of them or both are round at it: halfway between
/// their normals at the toes, which lean apart across the groove of a rolled shell, so that both sides are
/// level there. `None` for flat sides, and for sides more than 45° apart, a corner joint ([`same_side`]).
///
/// # Errors
/// As [`side_normal`].
fn round_seam(picks: [&GroovePick<'_>; 2]) -> Result<Option<[f64; 3]>> {
    let [left, right] = picks;
    if left.part.face_plane_normal(left.outer)?.is_some() && right.part.face_plane_normal(right.outer)?.is_some() {
        return Ok(None);
    }
    let (l, r) = (side_normal(left, JointPart::Left)?.value, side_normal(right, JointPart::Right)?.value);
    let butt = affine::distance_along([0.0; 3], l, r) >= std::f64::consts::FRAC_1_SQRT_2;
    Ok(butt.then(|| affine::parallelogram_point(l, r, [0.0; 3], 1.0, 0.0)))
}

/// The radius of the sides of `picks` at their seam where both lie on one cylinder: out from its axis, or
/// negative for two bores. `None` for any other sides.
///
/// # Errors
/// As [`side_normal`].
fn seam_radius(picks: [&GroovePick<'_>; 2], tol: f64) -> Result<Option<f64>> {
    let mut radii = [0.0; 2];
    for ((pick, part), radius) in picks.into_iter().zip([JointPart::Left, JointPart::Right]).zip(&mut radii) {
        let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, .. }) = solidcraft_kernel::face_surface(pick.part, pick.outer) else {
            return Ok(None);
        };
        let Some(toe) = toe_edge(pick, pick.faces)? else { return Ok(None) };
        *radius = -affine::distance_along(edge_middle(pick.part, toe)?, side_normal(pick, part)?.value, point(origin));
    }
    Ok(((radii[0] - radii[1]).abs() <= tol).then_some(radii[0]))
}

/// How far short of 45° back over the groove or down into the joint [`same_side`] refuses rather
/// than decides (brett19's point A on #22033 review 6): the two outer normals' proved bounds
/// ([`Body::face_plane_normal`]), the product of the two outer faces' band half widths for the
/// zone tolerance `zone` ([`Body::face_plane_band`]: the joint's direction may lean inside them, which
/// moves `y · outer` by up to that product), and a few ulps for the comparisons' own rounding.
/// shortcut: the direction into the right outer face from its toe is rounded, not certified
/// ([`Body::edge_inward`]); a proved bound for it if a face this near 45° comes up.
///
/// # Errors
/// [`GrooveRefusal::OuterFaceNotPlane`] for an outer face the kernel gives no plane band; the
/// errors of the kernel calls.
fn side_margin(picks: [&GroovePick<'_>; 2], outer: &[UnitNormal; 2], zone: f64) -> Result<f64> {
    let mut slopes = [0.0; 2];
    for ((pick, part), slope) in picks.into_iter().zip([JointPart::Left, JointPart::Right]).zip(&mut slopes) {
        match pick.part.face_plane_band(pick.outer, zone)? {
            Some(s) => *slope = s,
            // (a round side has no band: its normal is read at its toe, [`side_normal`])
            None if pick.part.face_plane_normal(pick.outer)?.is_none() => {}
            None => return Err(GrooveRefusal::OuterFaceNotPlane { part, face: pick.outer }),
        }
    }
    Ok(outer[0].bound + outer[1].bound + slopes[0] * slopes[1] + 8.0 * f64::EPSILON)
}

/// Whether face `f` runs straight along `d` within the zone tolerance ([`Body::face_straying`]).
fn straight(pick: &GroovePick<'_>, f: usize, d: [f64; 3], zone: f64) -> Result<bool> {
    Ok(pick.part.face_straying(f, d)?.is_some_and(|e| e <= zone))
}

/// The direction every one of `faces` is proved straight along, of either sign: one kernel call over
/// both parts' faces ([`straight_direction`]), its refusals named by part and face.
///
/// A groove face drawn a little off straight (a draft, a sloppy model; T203) fails that call: then
/// one, else two, plane groove faces are set aside, the right part's first (the frame is the left
/// part's), and the call is made over the rest; the first set that gives a direction wins, and
/// [`face_read`] reads the faces set aside as drifting. An outer face is never set aside.
/// shortcut: where each part's faces run straight along a direction of their own, either part may
/// be the drifting one and the right one is taken, so swapping the parts changes which; a
/// tie-break on the plates' other faces (their ends) if that matters.
///
/// # Errors
/// [`GrooveRefusal::DirectionUndetermined`], [`GrooveRefusal::DirectionUndecided`],
/// [`GrooveRefusal::GrooveFaceNotStraight`], [`GrooveRefusal::GrooveFaceNotProved`] (of the call
/// over every face, where no set aside gives a direction); the errors of the kernel calls.
fn direction(faces: &[(JointPart, &GroovePick<'_>, usize)]) -> Result<[f64; 3]> {
    let all: Vec<usize> = (0..faces.len()).collect();
    let first = search(faces, &all)?;
    if !matches!(first, Straight::NotStraight { .. }) {
        return found(faces, &all, first);
    }
    let mut spare: Vec<usize> = Vec::new();
    for (i, &(_, pick, f)) in faces.iter().enumerate().rev() {
        if f != pick.outer && pick.part.face_plane_normal(f)?.is_some() {
            spare.push(i);
        }
    }
    let singles: Vec<Vec<usize>> = spare.iter().map(|&i| vec![i]).collect();
    let pairs: Vec<Vec<usize>> = spare.iter().enumerate().flat_map(|(k, &i)| spare[k + 1..].iter().map(move |&j| vec![i, j])).collect();
    for aside in singles.iter().chain(&pairs) {
        let kept: Vec<usize> = all.iter().copied().filter(|i| !aside.contains(i)).collect();
        if let Straight::Along { direction, .. } = search(faces, &kept)? {
            return Ok(direction);
        }
    }
    found(faces, &all, first)
}

/// The kernel's search for a direction over the faces at the positions `kept` in `faces`.
fn search(faces: &[(JointPart, &GroovePick<'_>, usize)], kept: &[usize]) -> Result<Straight> {
    let reads: Vec<(&Body, usize)> = kept.iter().filter_map(|&i| faces.get(i)).map(|&(_, pick, f)| (pick.part, f)).collect();
    Ok(straight_direction(&reads)?)
}

/// What the search over the faces at the positions `kept` in `faces` found, its faces named by part.
fn found(faces: &[(JointPart, &GroovePick<'_>, usize)], kept: &[usize], straight: Straight) -> Result<[f64; 3]> {
    let at = |i: usize| {
        kept.get(i).and_then(|&k| faces.get(k)).map(|&(part, _, f)| (part, f)).ok_or(GrooveRefusal::Invalid("a face index the kernel does not have"))
    };
    match straight {
        Straight::Along { direction, .. } => Ok(direction),
        Straight::Undetermined => Err(GrooveRefusal::DirectionUndetermined),
        Straight::Undecided => Err(GrooveRefusal::DirectionUndecided),
        Straight::NotStraight { face } => {
            let (part, face) = at(face)?;
            Err(GrooveRefusal::GrooveFaceNotStraight { part, face })
        }
        Straight::Unproved { face } => {
            let (part, face) = at(face)?;
            Err(GrooveRefusal::GrooveFaceNotProved { part, face })
        }
    }
}

/// The joint's frame on the left part's toe edge `toe` (brett19 on #18500): `y` the left outer
/// normal `outer` square to `d`, `x = y × d` ([`affine::frame_axes`]), `d` signed so `x` points
/// out of the left part at its toe, against the direction into the left outer face from `toe`
/// ([`Body::edge_inward`]); its origin the toe edge's middle. The frame and the signed `d`.
fn signed_frame(left: &GroovePick<'_>, toe: usize, d: [f64; 3], outer: [f64; 3]) -> Result<(Plane, [f64; 3])> {
    let [mut x, y] = affine::frame_axes(d, outer)?;
    let mut d = d;
    let inward = left.part.edge_inward(toe, left.outer)?;
    if affine::distance_along([0.0; 3], x, inward) > 0.0 {
        x = x.map(|v| -v);
        d = d.map(|v| -v);
    }
    let toe = edge_middle(left.part, toe)?;
    let v = |[a, b, c]: [f64; 3]| Vec3::new(a, b, c);
    Ok((Plane { origin: v(toe), x: v(x), y: v(y) }, d))
}

/// Whether the second part's outer face, of outward normal `outer`, lies on the arrow side the
/// first one sets in `frame`, as at a butt joint or at a corner. The outer normal alone says which
/// (brett19's point 2 on #22504): facing at least as much along `y` as across the joint, a butt;
/// facing more along `x` (out of the joint), a corner. 45° out of the joint is a butt's, so no
/// rounding falls between the two. Where the face turns back over the groove (against `x`) or
/// down into the joint (against `y`), the line at 45° parts it from a face off the arrow side, so
/// it must clear that line by `margin` ([`side_margin`]; his point A on #22033 review 6). The face
/// must then run from the toe edge `toe` ([`Body::edge_inward`]) away from the first part (along
/// `x`) at a butt, or away from the arrow side (along `-y`) at a corner: a sign read where the
/// direction is near ±1 for a face square to the first one, and near ±0.7 at 45°.
///
/// # Errors
/// [`GrooveRefusal::OuterFaceWrongSide`] naming `part`; the errors of the kernel calls.
fn same_side(right: &GroovePick<'_>, part: JointPart, toe: usize, frame: &Plane, outer: [f64; 3], margin: f64) -> Result<()> {
    let inward = right.part.edge_inward(toe, right.outer)?;
    let along = |axis: Vec3, v: [f64; 3]| affine::distance_along([0.0; 3], point(axis), v);
    let (across, up) = (along(frame.x, outer), along(frame.y, outer));
    let butt = up >= across && (across >= 0.0 || up > -across + margin);
    let corner = across > up && (up >= 0.0 || across > -up + margin);
    let runs_away = if butt {
        along(frame.x, inward) > 0.0
    } else if corner {
        along(frame.y, inward) < 0.0
    } else {
        false
    };
    if runs_away { Ok(()) } else { Err(GrooveRefusal::OuterFaceWrongSide { part, face: right.outer }) }
}

/// A groove weld: its body and what built it.
#[derive(Debug)]
pub struct GrooveWeld {
    /// The weld's body: the fill swept along the joint over the stretch built.
    pub body: Body,
    /// The joint's frame: the section lies in it, the body runs along its normal. Its origin is
    /// the middle of a toe edge of the left part, which need not be in the stretch built.
    pub frame: Plane,
    /// The section's fill: its region in the frame, its depths, what a caller may report.
    pub fill: ChannelFill,
    /// The zone tolerance it was built to: a dip below a plate's surface no deeper is no dip.
    zone: f64,
    /// Where the body runs along the frame's normal (from, to) when it is the fill's region
    /// extruded straight; `None` for fills lofted between the stretch's ends.
    along: Option<[f64; 2]>,
    /// Where walls drift past the zone tolerance: the sections the body goes through, in order, each where it
    /// lies along the frame's normal (one, half way, for a body in one section all the same). Empty elsewhere.
    drifting: Vec<(f64, Region2)>,
    /// Whether the walls that drift are flat, so that passes can lie on them from one section to the next.
    flat: bool,
    /// Where walls drift, but by no more than a built bead's accuracy ([`strays`]): the same as `along`, for passes
    /// laid straight in the section half way.
    near: Option<[f64; 2]>,
    /// The same where the groove's back is as the section has it: there too where only the depth changes.
    back: Option<[f64; 2]>,
    /// The two ends of the joint's line the body runs between.
    run: [[f64; 3]; 2],
    /// Its notes that are not the fill's: a groove face drifting past [`DRIFT`] (T203).
    own: Vec<WeldNote>,
    /// Butt plates' root, for [`GrooveWeld::back_run`]; `None` at a T or a corner joint.
    root: Option<Root>,
    /// The groove as it is cut in the parts, for what is told of it before welding (W70), read in the middle of the
    /// joint; `None` where a groove face drifts along it by more than [`DRIFT`].
    pub(crate) prepared: Option<Prepared>,
    /// Butt plates standing off each other (T202).
    pub offset: Option<HighLow>,
}

/// The root of a groove between butt plates.
#[derive(Debug, Clone, Copy)]
struct Root {
    /// Where the left and the right wall start at the plates' outer faces, in the frame.
    toe: [Vec2; 2],
    /// Where they end.
    at: [Vec2; 2],
    /// The thinner plate's thickness (mm).
    thickness: f64,
    /// The joint's direction, the frame's normal.
    d: [f64; 3],
}

/// A stretch of the joint that keeps one section: from `from` to `to` mm along the joint from
/// its start, in the direction of the joint frame's normal (so swapping the parts reverses it).
/// The joint's start is where the first picked groove face's whole section begins along that
/// normal (the lowest such start of any groove face of either part), not the frame's origin, which
/// is the middle of a toe edge (brett19's point 9 on #22033).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    /// Where the stretch starts (mm from the joint's start).
    pub from: f64,
    /// Where it ends.
    pub to: f64,
}

/// The weld that fills the groove between the two picks all along the joint, as `options` asks.
///
/// The joint runs along the direction all its picked faces are proved straight along
/// ([`joint_frame`]) and is cut where each picked groove face's whole section starts and ends
/// along it (brett19 on #18500; [`face_read`]: an end not square to the joint is cut where the
/// face is whole). A piece between two cuts keeps one section where, on each part, the groove
/// faces over the whole piece are one chain from the toe ([`chain`]), they and the outer face run
/// straight along the joint ([`Body::face_straying`]), and each face reads one line or arc across
/// it ([`face_read`]); neighbouring pieces of the same section are one stretch. Where no piece
/// keeps one section because its faces are not one chain from the toe, that refusal is returned.
/// A joint that is one stretch is built: the channel between the walls filled
/// ([`fill_channel`]) and swept along the joint ([`extrude_planar_regions`]). The depth is
/// measured from the left outer face's level where both outer faces are square to the frame's
/// `y` (a butt joint), else from the chord between the toes. Nothing writes to a part.
///
/// A wall whose last face is a plane that runs on past the other wall's end (an upright plate's
/// side at a corner joint) ends where that end lies on it. A part whose outer face is its only
/// groove face is a T joint's through part (brett19 on #18500): its toe is where the other
/// part's (the stem's) outer face meets that face, found by a ray from the stem's toe along the
/// frame's `x`, and its wall runs along that face from the toe to the stem's root, which must
/// lie on it or, over a root gap, stand nearest to it. The frame is then the stem's, whichever part was passed first, and the through
/// part only counts where it runs alongside the stem.
///
/// # Errors
/// [`GrooveRefusal::SectionChanges`] with the stretches that keep one section, for a joint that
/// is not one stretch ([`groove_weld_over`] builds one of them); the errors of [`chain`] where no
/// piece keeps one section and the faces of one are not one chain; [`GrooveRefusal::Invalid`]
/// (both parts through parts among them), [`GrooveRefusal::TJoint`],
/// [`GrooveRefusal::StemOffThroughPart`], [`GrooveRefusal::OuterFaceNotPlane`];
/// [`GrooveRefusal::ArrowFaceNotAtToe`] when no groove face of a part meets its outer face (of the
/// stem, in a T joint); [`GrooveRefusal::OuterFaceWrongSide`];
/// [`GrooveRefusal::DirectionUndetermined`]; [`GrooveRefusal::DirectionUndecided`];
/// [`GrooveRefusal::GrooveFaceNotStraight`] for a picked face not straight along the joint or a groove face with no length along it;
/// [`GrooveRefusal::GrooveFaceNeverWhole`]; [`GrooveRefusal::GrooveFaceInterrupted`];
/// [`GrooveRefusal::GrooveFaceNotProved`];
/// [`GrooveRefusal::Fill`] with the size that builds; [`GrooveRefusal::NoGroove`] (an outcome:
/// a seam and a mark, [`NoGroove::mark`]) where the walls coincide between butt plates;
/// [`GrooveRefusal::Sliver`] where they are only just apart. The errors of the kernel calls otherwise, a
/// fill's input the kernel refuses among them.
pub fn groove_weld(picks: [&GroovePick<'_>; 2], options: &FillOptions) -> Result<GrooveWeld> {
    whole_joint(picks, options, false, None, false, &[])
}

/// [`groove_weld`], except where one part ends before the other along the joint (T208): where the
/// joint's one stretch is the stretch both parts' groove faces span, and each of its ends inside
/// the joint is where a part's whole body ends (a square end), the weld is built over it, stopping
/// where the shorter part ends, with a note naming the length built and the joint's. Any other
/// joint as [`groove_weld`], refused with its stretches: a partial pick of a part's groove faces,
/// and a plate end cut at an angle (the part reaches past where its section is whole) among them.
///
/// # Errors
/// As [`groove_weld`].
pub fn groove_weld_to_part_end(picks: [&GroovePick<'_>; 2], options: &FillOptions) -> Result<GrooveWeld> {
    whole_joint(picks, options, true, None, false, &[])
}

/// [`groove_weld_to_part_end`] with the root gap `gap` asked (mm): between butt plates the bead is
/// built at that gap whatever the plates' own, each wall moved half the difference across; the
/// plates do not move and the bead may lie in them (ruling of 18 Dec). `None`: the plates' gap.
/// `level`: one side of a groove cut from both faces, closed level with its root ([`level_ends`]).
/// A depth less than the groove's fills the groove's lowest part ([`lowest`]).
///
/// # Errors
/// As [`groove_weld`].
pub fn groove_weld_to_part_end_at_gap(picks: [&GroovePick<'_>; 2], options: &FillOptions, gap: Option<f64>, level: bool) -> Result<GrooveWeld> {
    whole_joint(picks, options, true, gap, level, &[])
}

/// [`groove_weld_to_part_end_at_gap`] with the depths `depths` along the joint: `[place, depth]` in order,
/// the place in mm from the joint's start as a [`Stretch`]'s is, straight from one to the next. None: the
/// depth of `options`.
///
/// # Errors
/// As [`groove_weld_to_part_end_at_gap`]; the errors of the fill at a place.
pub(crate) fn groove_weld_to_part_end_with(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    gap: Option<f64>,
    level: bool,
    depths: &[[f64; 2]],
) -> Result<GrooveWeld> {
    whole_joint(picks, options, true, gap, level, depths)
}

/// [`groove_weld`], and with `to_part_end` [`groove_weld_to_part_end`], at the root gap `gap`.
fn whole_joint(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    to_part_end: bool,
    gap: Option<f64>,
    level: bool,
    depths: &[[f64; 2]],
) -> Result<GrooveWeld> {
    let zone = zone_tolerance()?;
    let (picks, parts, through) = stem_first(picks)?;
    let joint = Joint { depths: depths.to_vec(), ..cut(picks, parts, through, zone)?.ended(level, to_part_end, zone) };
    let length = joint.end - joint.start;
    let [(s, walls)] = joint.stretches.as_slice() else {
        return Err(joint.refusal());
    };
    let [starts, stops] = if to_part_end { joint.roundings(picks, zone * ALLOWANCE)? } else { [Vec::new(), Vec::new()] };
    let rounds = |places: &[f64], at: f64| places.iter().any(|p| (p - at).abs() <= zone * ALLOWANCE);
    let (from_round, to_round) = (rounds(&starts, s.from), rounds(&stops, s.to));
    let built = || {
        let built = build(picks, &joint, *s, walls, options, zone, gap);
        if from_round || to_round { rounded_off(built, s.to - s.from) } else { built }
    };
    if s.from <= zone && s.to >= length - zone {
        return built();
    }
    let shared = joint.shared().is_some_and(|[lo, hi]| (s.from - lo).abs() <= zone && (s.to - hi).abs() <= zone);
    // each end of the stretch inside the joint is where a part itself ends, not where its picked
    // faces do (a partial pick; CodeRabbit on #27997)
    let reach = joint.reach(picks);
    // (or at a rounding of the part's outline: a laser cut sheet's corner, B35-7)
    let from_part = s.from > zone && reach.iter().any(|r| (r[0] - s.from).abs() <= zone);
    let to_part = s.to < length - zone && reach.iter().any(|r| (r[1] - s.to).abs() <= zone);
    let from_end = s.from <= zone || from_part || from_round;
    let to_end = s.to >= length - zone || to_part || to_round;
    if !(to_part_end && shared && from_end && to_end) {
        return Err(joint.refusal());
    }
    let mut weld = built()?;
    if !(from_part || to_part) {
        return Ok(weld);
    }
    weld.own.push(to_part_end_note(s.to - s.from, length));
    Ok(weld)
}

/// What the user is told of a weld `built` long that stops where a part of a joint `length` long ends.
fn to_part_end_note(built: f64, length: f64) -> WeldNote {
    let text = format!("a part ends before the other along the joint: the weld stops there, {built:.2} mm of the joint's {length:.2} mm");
    WeldNote::plain(text)
}

/// [`groove_weld`] over `over` only: a stretch of the joint, or a part of one, that keeps one
/// section (the stretches [`GrooveRefusal::SectionChanges`] names), for the app's "weld 0 to 60
/// mm" (Q56).
///
/// An `over` that reaches past its stretch by no more than the zone tolerance is held to the
/// stretch, so the weld never runs past the plates' faces (CodeRabbit on #22033). `gap`: the root
/// gap asked, `level`: one side of a double groove, and the depth, as
/// [`groove_weld_to_part_end_at_gap`] takes them.
///
/// # Errors
/// [`GrooveRefusal::SectionChanges`] for an `over` that is not within one such stretch, or, held
/// to it, no longer than the zone tolerance; otherwise as [`groove_weld`].
pub fn groove_weld_over(picks: [&GroovePick<'_>; 2], options: &FillOptions, over: Stretch, gap: Option<f64>, level: bool) -> Result<GrooveWeld> {
    groove_weld_over_with(picks, options, over, gap, level, &[])
}

/// [`groove_weld_over`] with the depths `depths` along the joint, as [`groove_weld_to_part_end_with`] takes them.
///
/// # Errors
/// As [`groove_weld_over`].
pub(crate) fn groove_weld_over_with(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    over: Stretch,
    gap: Option<f64>,
    level: bool,
    depths: &[[f64; 2]],
) -> Result<GrooveWeld> {
    let zone = zone_tolerance()?;
    let (picks, parts, through) = stem_first(picks)?;
    let joint = Joint { depths: depths.to_vec(), ..cut(picks, parts, through, zone)?.ended(level, true, zone) };
    let within = |s: &Stretch| s.from <= over.from + zone && over.to <= s.to + zone;
    match joint.stretches.iter().find(|(s, _)| within(s)) {
        Some((s, walls)) => {
            let held = Stretch { from: over.from.max(s.from), to: over.to.min(s.to) };
            if held.to - held.from > zone { build(picks, &joint, held, walls, options, zone, gap) } else { Err(joint.refusal()) }
        }
        None => Err(joint.refusal()),
    }
}

/// The weld on one flat wall of a hollow section's end: `walls` is the groove across that wall, read half
/// way along the toe ([`crate::weld_groove_bent::hollow_section`]), `toe` the toe's first edge and `run` its
/// two ends, which the bead runs between. `gap`: the root gap asked. A joint with no groove gets no seam in
/// the bore.
///
/// # Errors
/// As [`groove_weld`]'s once its section is read.
pub(crate) fn groove_weld_on_wall(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    toe: usize,
    run: [[f64; 3]; 2],
    walls: &[Vec<Seg2>; 2],
    gap: Option<f64>,
) -> Result<GrooveWeld> {
    let zone = zone_tolerance()?;
    let parts = [JointPart::Left, JointPart::Right];
    let outer = outer_normal(picks[0], parts[0])?;
    let [p, q] = run;
    let d = affine::directed_unit([q[0] - p[0], q[1] - p[1], q[2] - p[2]]).ok_or(GrooveRefusal::Invalid("a toe with no length"))?;
    let (frame, d) = signed_frame(picks[0], toe, d, outer.value)?;
    let [a, b] = run.map(|at| affine::distance_along(point(frame.origin), d, at));
    let (start, end) = (a.min(b), a.max(b));
    let reads = [Vec::new(), Vec::new()];
    let stretches = Vec::new();
    let joint = Joint { frame, d, start, end, stretches, reads, parts, through: false, drift: None, level: false, lowest: true, depths: Vec::new() };
    build(picks, &joint, Stretch { from: 0.0, to: end - start }, walls, options, zone, gap).map_err(|e| match e {
        GrooveRefusal::NoGroove(none) => GrooveRefusal::NoGroove(Box::new(NoGroove { other: None, ..*none })),
        e => e,
    })
}

/// `built`, a weld (or the mark of a joint with no groove) `length` long, with the note that it stops
/// where a plate's outline rounds off.
fn rounded_off(built: Result<GrooveWeld>, length: f64) -> Result<GrooveWeld> {
    let note =
        WeldNote::plain(format!("a plate is rounded off at the end of the joint: the weld stops where its straight edge ends, {length:.2} mm long"));
    match built {
        Ok(mut weld) => {
            weld.own.push(note);
            Ok(weld)
        }
        Err(GrooveRefusal::NoGroove(mut none)) => {
            none.notes.push(note);
            Err(GrooveRefusal::NoGroove(none))
        }
        refused => refused,
    }
}

/// Whether face `face` of `part` rounds off the outline of a plate whose sides lie square to
/// `square`: a cylinder with its axis along it (a rounded corner, the wall of a hole or of a round
/// cut-out), not a groove's round face, whose axis runs along the joint.
pub(crate) fn rounds_outline(part: &Body, face: usize, square: [f64; 3]) -> bool {
    match solidcraft_kernel::face_surface(part, face) {
        Some(solidcraft_kernel::FaceSurface::Cylinder { axis, .. }) => affine::distance_along([0.0; 3], square, point(axis.vec())).abs() > 0.999,
        _ => false,
    }
}

/// The stretches of the joint between `picks` where a hole or a notch interrupts its walls: two or
/// more with one section (or walls that drift) and nothing between them, or the one left where it takes an end of the
/// joint. `None` for a joint in one stretch from where a part begins to where one ends, and where the
/// section itself changes.
///
/// # Errors
/// As [`groove_weld`]'s before its section is built.
pub(crate) fn interrupted(picks: [&GroovePick<'_>; 2]) -> Result<Option<Vec<Stretch>>> {
    let zone = zone_tolerance()?;
    let (picks, parts, through) = stem_first(picks)?;
    let joint = cut(picks, parts, through, zone)?;
    let [(s, first), rest @ ..] = joint.stretches.as_slice() else { return Ok(None) };
    if rest.is_empty() {
        let reach = joint.reach(picks);
        let of_part = |k: usize, at: f64| reach.iter().any(|r| (r[k] - at).abs() <= zone);
        let taken = (s.from > zone && !of_part(0, s.from)) || (s.to < joint.end - joint.start - zone && !of_part(1, s.to));
        return Ok(taken.then(|| vec![*s]));
    }
    let alike = |walls: &[Vec<Seg2>; 2]| first.iter().zip(walls).all(|(a, b)| a.len() == b.len());
    let one = rest.iter().all(|(_, walls)| same_walls(first, walls, zone * ALLOWANCE) || (joint.drift.is_some() && alike(walls)));
    Ok(one.then(|| joint.stretches.iter().map(|(s, _)| *s).collect()))
}

/// Where the section of a joint steps from one stretch to the next ([`stepped`]).
pub(crate) struct Step {
    /// How far from the joint's start (mm).
    pub(crate) at: f64,
    /// Where it ends: as far, or past the slant or the rounding it runs over.
    pub(crate) to: f64,
    /// The root gap before the step and after it (mm).
    pub(crate) gaps: [f64; 2],
}

/// A joint whose groove steps along it ([`stepped`]).
pub(crate) struct Stepped {
    /// Its stretches of one section each, in order, with those over a slanted or rounded step between them.
    pub(crate) stretches: Vec<Stretch>,
    /// The steps between them.
    pub(crate) steps: Vec<Step>,
    /// What is told where a part ends before the other along the joint.
    pub(crate) ends: Option<WeldNote>,
}

/// The stretches of the joint between `picks` where they lie end to end all along it, or to where a part itself
/// ends, each with a section
/// of its own (a gap or a bevel that steps), and the steps between them (none where walls that drift only
/// go from one face to the next). `None` for a joint in one stretch,
/// and where something parts two of them or lies beside them; `slopes`: how many slanted or rounded steps the
/// caller found, which may.
///
/// # Errors
/// As [`groove_weld`]'s before its section is built.
pub(crate) fn stepped(picks: [&GroovePick<'_>; 2], slopes: usize) -> Result<Option<Stepped>> {
    let zone = zone_tolerance()?;
    let (picks, parts, through) = stem_first(picks)?;
    let joint = cut(picks, parts, through, zone)?;
    let [(first, _), .., (last, _)] = joint.stretches.as_slice() else { return Ok(None) };
    let pairs = || joint.stretches.windows(2);
    let apart = pairs().filter(|pair| !matches!(pair, [(a, _), (b, _)] if b.from - a.to <= zone)).count();
    if apart > slopes || (apart > 0 && joint.drift.is_some()) {
        return Ok(None);
    }
    let length = joint.end - joint.start;
    let (short, long) = (first.from > zone, last.to < length - zone);
    let reach = if short || long { joint.reach(picks) } else { Vec::new() };
    let ends_there = |k: usize, at: f64| reach.iter().any(|r| (r[k] - at).abs() <= zone);
    if (short && !ends_there(0, first.from)) || (long && !ends_there(1, last.to)) {
        return Ok(None);
    }
    let ends = (short || long).then(|| to_part_end_note(last.to - first.from, length));
    // the walls of a stretch at its end `at`, where they drift
    let there = |(s, walls): &(Stretch, [Vec<Seg2>; 2]), at: f64| -> Result<[Vec<Seg2>; 2]> {
        let read = match joint.drift {
            Some(_) => Stations::of(picks, &joint, [joint.start + s.from, joint.start + s.to], zone)?,
            None => None,
        };
        Ok(read.map_or_else(|| walls.clone(), |read| read.walls_at(joint.start + at)))
    };
    let mut steps = Vec::new();
    let mut stretches = vec![*first];
    for pair in pairs() {
        let [a, b] = pair else { continue };
        if b.0.from - a.0.to > zone {
            stretches.push(Stretch { from: a.0.to, to: b.0.from });
        }
        stretches.push(b.0);
        let (before, after) = (there(a, a.0.to)?, there(b, b.0.from)?);
        // (walls that drift past a cut and meet there do not step)
        if let (false, Some(one), Some(other)) = (same_walls(&before, &after, zone * ALLOWANCE), root_gap(&before), root_gap(&after)) {
            steps.push(Step { at: a.0.to, to: b.0.from.max(a.0.to), gaps: [one, other] });
        }
    }
    // (a short stretch that drifts between two longer ones that do not: a step with a slant slight enough to be read so)
    for trio in joint.stretches.windows(3).filter(|_| joint.drift.is_some()) {
        let [a, b, c] = trio else { continue };
        let long = |(s, _): &(Stretch, [Vec<Seg2>; 2])| s.to - s.from;
        if long(b) >= long(a).min(long(c)) {
            continue;
        }
        let ends = |s: &(Stretch, [Vec<Seg2>; 2])| -> Result<[[Vec<Seg2>; 2]; 2]> { Ok([there(s, s.0.from)?, there(s, s.0.to)?]) };
        let still = |[p, q]: &[[Vec<Seg2>; 2]; 2]| same_walls(p, q, zone * ALLOWANCE);
        let slant = ends(b)?;
        if !still(&slant)
            && still(&ends(a)?)
            && still(&ends(c)?)
            && let (Some(one), Some(other)) = (root_gap(&slant[0]), root_gap(&slant[1]))
        {
            steps.push(Step { at: b.0.from, to: b.0.to, gaps: [one, other] });
        }
    }
    steps.sort_by(|p, q| p.at.total_cmp(&q.at));
    Ok(Some(Stepped { stretches, steps, ends }))
}

/// The weld over `over`, within a step of the joint that runs at a slant or is rounded ([`Stepped::stretches`]): the
/// beads of the stretches on both sides of it run on over it, less the parts, so it fills what is open between them
/// whatever the step's shape. At a root gap asked, which the parts do not bound, each runs on half way.
///
/// # Errors
/// [`GrooveRefusal::SectionChanges`] for an `over` that is in no such step, and where the two beads do not meet;
/// otherwise as [`groove_weld_over`].
pub(crate) fn groove_weld_over_step(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    over: Stretch,
    gap: Option<f64>,
    level: bool,
    depths: &[[f64; 2]],
) -> Result<GrooveWeld> {
    let zone = zone_tolerance()?;
    let (picks, parts, through) = stem_first(picks)?;
    let joint = Joint { depths: depths.to_vec(), ..cut(picks, parts, through, zone)?.ended(level, true, zone) };
    let beside = joint.stretches.windows(2).find_map(|pair| match pair {
        [(a, before), (b, after)] if a.to <= over.from + zone && over.to <= b.from + zone => Some(((a.to + b.from) / 2.0, [before, after])),
        _ => None,
    });
    let Some((half, walls)) = beside.filter(|_| joint.drift.is_none()) else { return Err(joint.refusal()) };
    let runs = if gap.is_some() {
        [Stretch { from: over.from, to: over.to.min(half) }, Stretch { from: over.from.max(half), to: over.to }]
    } else {
        [over, over]
    };
    let mut laid = Vec::new();
    for (walls, run) in walls.into_iter().zip(runs).filter(|(_, run)| run.to - run.from > zone) {
        match build(picks, &joint, run, walls, options, zone, gap) {
            // (the plates touch on that side of the step: the other side's bead fills it)
            Err(GrooveRefusal::NoGroove(_)) => {}
            built => laid.push(built?),
        }
    }
    let mut body = match laid.iter().map(|weld| &weld.body).collect::<Vec<_>>().as_slice() {
        [] => return Err(joint.refusal()),
        [one] => Body::clone(one),
        both => solidcraft_kernel::union_all(both)?,
    };
    if gap.is_none() {
        for pick in picks {
            body = boolean(&body, pick.part, BoolOp::Cut)?.ok_or_else(|| joint.refusal())?;
        }
    }
    if body.lumps()?.len() != 1 {
        return Err(joint.refusal());
    }
    let weld = laid.into_iter().next().ok_or_else(|| joint.refusal())?;
    let along = [joint.start + over.from, joint.start + over.to];
    let piece = Piece { frame: &joint.frame, d: joint.d, along, zone };
    let drifting = vec![((along[0] + along[1]) / 2.0, weld.fill.region.clone())];
    let run = along.map(|at| piece.at(Vec2::new(0.0, 0.0), at));
    Ok(GrooveWeld { body, along: None, near: None, back: None, flat: false, drifting, run, ..weld })
}

/// How long the joint between `picks` is, along which its [`Stretch`]es are measured.
///
/// # Errors
/// As [`groove_weld`]'s before its section is built.
pub(crate) fn joint_length(picks: [&GroovePick<'_>; 2]) -> Result<f64> {
    let (picks, parts, through) = stem_first(picks)?;
    let joint = cut(picks, parts, through, zone_tolerance()?)?;
    Ok(joint.end - joint.start)
}

/// The joint's start and its end, on the line its [`Stretch`]es are measured along: a point's distance
/// from the first is its place in one.
///
/// # Errors
/// As [`groove_weld`]'s before its section is read.
pub(crate) fn joint_run(picks: [&GroovePick<'_>; 2]) -> Result<[[f64; 3]; 2]> {
    let (picks, parts, through) = stem_first(picks)?;
    let joint = cut(picks, parts, through, zone_tolerance()?)?;
    let at = |along: f64| affine::parallelogram_point(point(joint.frame.origin), joint.d, [0.0; 3], along, 0.0);
    Ok([at(joint.start), at(joint.end)])
}

/// The legs of a fillet over a T joint's groove (Q100): each measured from C, where the stem's
/// side meets the through part's outer face.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TFillet {
    /// The leg up the stem's side (z1, mm).
    pub stem: f64,
    /// The leg along the through part's outer face, away from the stem (z2, mm).
    pub through: f64,
    /// The root gap asked under it, not the parts' own: the stem's wall moves, the parts stay.
    pub gap: Option<f64>,
}

/// The weld of a T joint's groove with a fillet over it, as one body (Q23): the groove filled
/// whole and the fillet's wedge between the stem's side and the through part's face filled as
/// `options.face` asks ([`fill_channel`]), all along the joint, or to where a part itself ends before the
/// other as [`groove_weld_to_part_end`]. The legs are measured from C,
/// where the stem's side meets the through part (Q100). A leg up the stem shorter than the
/// groove leaves the groove flush with the stem's side from the stem's toe down to the fillet's
/// toe (Q101). Nothing writes to a part.
///
/// # Errors
/// [`GrooveRefusal::Invalid`] for a joint that is not a T joint, or a leg that is not finite and
/// longer than the zone tolerance (a depth is no refusal: [`depth_under_fillet`]);
/// [`GrooveRefusal::LegPastFace`] where a leg ends off its part's outer face;
/// [`GrooveRefusal::NoGrooveUnderFillet`] where the stem's toe is on the through part's face;
/// [`GrooveRefusal::Fill`] for a face the fillet cannot take, with the size that builds;
/// [`GrooveRefusal::GrooveFaceNotStraight`] for a stem face drifting past [`DRIFT`];
/// otherwise as [`groove_weld`].
pub fn groove_fillet_weld(picks: [&GroovePick<'_>; 2], options: &FillOptions, fillet: TFillet) -> Result<GrooveWeld> {
    fillet_along(picks, options, fillet, None)
}

/// [`groove_fillet_weld`] over `over` only, as [`groove_weld_over`] is [`groove_weld`].
///
/// # Errors
/// [`GrooveRefusal::SectionChanges`] for an `over` that is not within a stretch of one section, or no longer than the
/// zone tolerance; otherwise as [`groove_fillet_weld`].
pub fn groove_fillet_weld_over(picks: [&GroovePick<'_>; 2], options: &FillOptions, fillet: TFillet, over: Stretch) -> Result<GrooveWeld> {
    fillet_along(picks, options, fillet, Some(over))
}

/// [`groove_fillet_weld`], or with `over` [`groove_fillet_weld_over`].
fn fillet_along(picks: [&GroovePick<'_>; 2], options: &FillOptions, fillet: TFillet, over: Option<Stretch>) -> Result<GrooveWeld> {
    let zone = zone_tolerance()?;
    let legs = [fillet.stem, fillet.through];
    if !legs.iter().all(|&l| l.is_finite() && l > zone) {
        return Err(GrooveRefusal::Invalid("a fillet's legs must be finite and longer than the zone tolerance"));
    }
    let (picks, parts, through) = stem_first(picks)?;
    if !through {
        return Err(GrooveRefusal::Invalid("a fillet over a groove needs a T joint: one part picks its outer face alone"));
    }
    let joint = cut(picks, parts, through, zone)?;
    let length = joint.end - joint.start;
    let whole = |s: &Stretch| s.from <= zone && s.to >= length - zone;
    let mut to_end = None;
    let (over, walls) = match (over, joint.stretches.as_slice()) {
        (Some(over), stretches) => {
            let within = |s: &Stretch| s.from <= over.from + zone && over.to <= s.to + zone;
            let Some((s, walls)) = stretches.iter().find(|(s, _)| within(s)) else { return Err(joint.refusal()) };
            let held = Stretch { from: over.from.max(s.from), to: over.to.min(s.to) };
            if held.to - held.from <= zone {
                return Err(joint.refusal());
            }
            (held, walls)
        }
        (None, [(s, walls)]) if whole(s) => (*s, walls),
        (None, [(s, walls)]) if ends_with_a_part(&joint, picks, s, zone) => {
            to_end = Some(to_part_end_note(s.to - s.from, length));
            (*s, walls)
        }
        _ => return Err(joint.refusal()),
    };
    let piece = Piece { frame: &joint.frame, d: joint.d, along: [joint.start + over.from, joint.start + over.to], zone };
    let (moved, tol) = (fillet.gap.map(|gap| t_or_corner_at_gap(picks, &joint, walls, gap, &piece)).transpose()?, zone * ALLOWANCE);
    // a stem drifting past [`DRIFT`] is followed, as [`build`] follows it: the fillet keeps its legs
    let followed = 'followed: {
        if let Some((part, face, _)) = joint.drift.filter(|(_, _, drift)| *drift > DRIFT) {
            let not_straight = GrooveRefusal::GrooveFaceNotStraight { part, face };
            let Some(read) = Stations::of(picks, &joint, piece.along, zone)? else { return Err(not_straight) };
            let seat = moved.as_ref().and_then(|moved| root_face_end(walls, moved));
            let walls_at = |at: f64| match fillet.gap {
                Some(gap) => drifting_stem_at_gap(read.walls_at(at), seat, gap, tol),
                None => read.walls_at(at),
            };
            // how much deeper the groove is than the fillet's leg up the stem at each end
            let deeper = piece.along.map(|at| {
                let [stem, through] = walls_at(at);
                stem.first().zip(through.first()).map_or(0.0, |(s, t)| cad_geom::section_points::right_of(ends(s).0, ends(t).0) - fillet.stem)
            });
            let plain = FillOptions { depth: None, ..*options };
            // the fillet's toe passes the groove's own on the way, the section then having one line more on one side of that place:
            // the groove by itself and the fillet on its face, made one
            if !(deeper.iter().all(|d| *d > tol) || deeper.iter().all(|d| *d < -tol)) {
                let Some(&Seg2::Line { a: c, b: root }) = walls[1].first() else { return Err(not_straight) };
                let [left, right] = fillet_toes(picks[1], parts[1], [c, root], &piece, fillet)?;
                for (at, deeper) in piece.along.into_iter().zip(deeper) {
                    if deeper < -tol && !on_face(picks[0], picks[0].outer, piece.at(left, at), tol)? {
                        return Err(GrooveRefusal::LegPastFace { part: parts[0] });
                    }
                }
                // shortcut: refused with blended toes, which are read on the whole section; run each piece's out if it is asked for
                if toes::sharp(options, zone).1.is_some() {
                    return Err(not_straight);
                }
                let flush = FillOptions { face: Contour::Flat, ..plain };
                let groove = tapered::body(&joint, piece.along, &walls_at, None, &flush, zone, None)?.body;
                let wedge = fill_of(&[Seg2::Line { a: left, b: c }], &[Seg2::Line { a: right, b: c }], None, &plain)?.region;
                let wedge = extrude_planar_regions(&joint.frame, &[wedge], piece.along[0], piece.along[1])?;
                break 'followed Some(boolean(&groove, &wedge, BoolOp::Union)?.ok_or(not_straight)?);
            }
            let region = |at: f64| -> Result<Region2> { Ok(fillet_fill(picks, parts, &walls_at(at), &piece, &plain, fillet)?.0.region) };
            Some(tapered::lofted(&joint, piece.along, &region, zone)?.0)
        } else {
            None
        }
    };
    let walls = moved.as_ref().unwrap_or(walls);
    let plain = FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None };
    let deep = if options.depth.is_some() { fill_of(&walls[0], &walls[1], None, &plain)?.filled_depth } else { 0.0 };
    let (fill, told) = fillet_fill(picks, parts, walls, &piece, &FillOptions { depth: None, ..*options }, fillet)?;
    let told: Vec<WeldNote> = told.into_iter().chain(depth_under_fillet(options.depth, deep, zone * ALLOWANCE)).chain(to_end).collect();
    let lofted = followed.is_some();
    let body = match followed {
        Some(body) => body,
        None => extrude_planar_regions(&joint.frame, std::slice::from_ref(&fill.region), piece.along[0], piece.along[1])?,
    };
    let run = piece.along.map(|at| piece.at(Vec2::new(0.0, 0.0), at));
    let drifts = joint.drift.and_then(|(part, _, drift)| if lofted { Some(follows(part, drift, "")) } else { laid_straight(part, drift, 0.0) });
    let own = told.into_iter().chain(drifts).collect();
    let mut drifting = Vec::new();
    if joint.drift.is_some_and(|(_, _, drift)| strays(drift, zone)) {
        drifting.push((joint.start + (over.from + over.to) / 2.0, fill.region.clone()));
    }
    let along = (!lofted).then_some(piece.along);
    let prepared = if lofted { None } else { prepared(picks, walls, [true, false], &piece) };
    Ok(GrooveWeld {
        prepared,
        body,
        frame: joint.frame,
        fill,
        zone,
        along,
        drifting,
        flat: false,
        near: None,
        back: None,
        run,
        own,
        root: None,
        offset: None,
    })
}

/// Whether the stretch `s` of `joint` is the one both parts' groove faces span, each of its ends inside the joint being
/// where a part's whole body ends, as [`whole_joint`] reads it.
fn ends_with_a_part(joint: &Joint, picks: [&GroovePick<'_>; 2], s: &Stretch, zone: f64) -> bool {
    let reach = joint.reach(picks);
    let part_ends = |at: f64, end: usize| reach.iter().any(|r| (r[end] - at).abs() <= zone);
    joint.shared().is_some_and(|[lo, hi]| (s.from - lo).abs() <= zone && (s.to - hi).abs() <= zone)
        && (s.from <= zone || part_ends(s.from, 0))
        && (s.to >= joint.end - joint.start - zone || part_ends(s.to, 1))
}

/// What the user is told of a depth `asked` for a T joint's groove `deep` deep with a fillet over it. The fillet
/// lies on the groove's face, so the groove is filled whole under it, however deep it was asked: over one
/// filled only at its root the fillet would lie on nothing. `None` where no depth is asked, or just the groove's.
pub(crate) fn depth_under_fillet(asked: Option<f64>, deep: f64, tol: f64) -> Option<WeldNote> {
    let asked = asked.filter(|asked| (asked - deep).abs() > tol)?;
    // (told as without a fillet)
    if asked > deep {
        return Some(weld_note(&FillNote::DeeperThanChannel { asked, channel: deep }, tol));
    }
    let text = format!("the added fillet lies on the groove's face, so the groove is filled whole under it, deeper than the {asked:.2} mm asked");
    Some(WeldNote::plain(text))
}

/// A backing strip under a groove (T50): the strip and its face that the groove's root lies on,
/// a record face index of `part`. Whether it stays on (ISO 2553 `M`) or comes off after welding
/// (`MR`) is the weld's `root` setting: the weld is the same.
#[derive(Debug, Clone, Copy)]
pub struct Backing<'a> {
    /// The strip (only read).
    pub part: &'a Body,
    /// Its face under the root.
    pub face: usize,
}

/// The weld of a groove on a backing strip (T50): as [`groove_weld`], the root filled through to
/// the strip's face, which must be flat, face the groove, lie under both parts' roots (at both ends
/// too, where a groove face drifts) and be whole under the gap between them all along the joint. The weld stops at the strip's face: it is not fused into it (a
/// shortcut: the strip's fusion zone is not modelled). A depth less than the groove's fills its lowest
/// part, from the strip up ([`lowest`]). Nothing writes to a part or the strip.
///
/// # Errors
/// [`GrooveRefusal::Invalid`] for a second face (the strip lies there), a face the strip does not
/// have, or a T joint (no root on a strip);
/// [`GrooveRefusal::BackingNotUnderRoot`] where a root is off the strip's face, the face is not
/// whole under the gap, faces away from the groove or is not flat; otherwise as [`groove_weld`].
pub fn groove_weld_on_backing(picks: [&GroovePick<'_>; 2], options: &FillOptions, backing: Backing<'_>) -> Result<GrooveWeld> {
    groove_weld_on_backing_with(picks, options, backing, &[])
}

/// [`groove_weld_on_backing`] with the depths `depths` along the joint, as [`groove_weld_to_part_end_with`] takes them.
///
/// # Errors
/// As [`groove_weld_on_backing`]; the errors of the fill at a place.
pub(crate) fn groove_weld_on_backing_with(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    backing: Backing<'_>,
    depths: &[[f64; 2]],
) -> Result<GrooveWeld> {
    let zone = zone_tolerance()?;
    if options.second_face.is_some() {
        return Err(GrooveRefusal::Invalid("a groove on a backing strip is filled from the strip up: no second face"));
    }
    if backing.face >= backing.part.topology().face_count() {
        return Err(GrooveRefusal::Invalid("a backing face the strip does not have"));
    }
    let (picks, parts, through) = stem_first(picks)?;
    if through {
        return Err(GrooveRefusal::Invalid("a backing strip goes under a butt or corner joint's root, not a T joint's"));
    }
    let joint = Joint { depths: depths.to_vec(), ..cut(picks, parts, through, zone)?.ended(false, true, zone) };
    let (over, walls) = joint.held_to(None, zone)?;
    on_backing(picks, &joint, options, backing, (over, walls), zone)
}

/// [`groove_weld_on_backing_with`] over the stretch `over` of the joint only, as [`groove_weld_over`] takes one: `over` and the
/// depths along the whole joint.
///
/// # Errors
/// As those two.
pub(crate) fn groove_weld_on_backing_over(
    picks: [&GroovePick<'_>; 2],
    options: &FillOptions,
    backing: Backing<'_>,
    (over, depths): (Stretch, &[[f64; 2]]),
) -> Result<GrooveWeld> {
    let zone = zone_tolerance()?;
    let (picks, parts, through) = stem_first(picks)?;
    if options.second_face.is_some() || through || backing.face >= backing.part.topology().face_count() {
        return Err(GrooveRefusal::Invalid("a backing strip goes under a butt or corner joint's root, with no second face there"));
    }
    let joint = cut(picks, parts, through, zone)?;
    let joint = Joint { depths: depths.to_vec(), ..joint.ended(false, true, zone) };
    on_backing(picks, &joint, options, backing, joint.held_to(Some(over), zone)?, zone)
}

/// The weld of `joint` on `backing` over its stretch `over` with these walls.
fn on_backing(
    picks: [&GroovePick<'_>; 2],
    joint: &Joint,
    options: &FillOptions,
    backing: Backing<'_>,
    (over, walls): (Stretch, &[Vec<Seg2>; 2]),
    zone: f64,
) -> Result<GrooveWeld> {
    let piece = Piece { frame: &joint.frame, d: joint.d, along: [joint.start + over.from, joint.start + over.to], zone };
    let (Some(left), Some(right)) = (walls[0].last(), walls[1].last()) else {
        return Err(GrooveRefusal::Invalid("no groove face picked"));
    };
    let roots = [ends(left).1, ends(right).1];
    let strip = GroovePick { part: backing.part, faces: &[], outer: backing.face };
    let not_under = GrooveRefusal::BackingNotUnderRoot { face: backing.face };
    // a flat face facing the groove: its normal toward the left toe from the left root
    // (CodeRabbit on #24131: a curved face, or one facing away, is not under the root)
    let Some(n) = backing.part.face_plane_normal(backing.face)? else {
        return Err(not_under);
    };
    let (out, toe) = (piece.in_frame_direction(n.value), walls[0].first().map_or(roots[0], |s| ends(s).0));
    if affine::distance_along([roots[0].x, roots[0].y, 0.0], [out.x, out.y, 0.0], [toe.x, toe.y, 0.0]) <= 0.0 {
        return Err(not_under);
    }
    for root in roots {
        if !on_face_along(&strip, backing.face, root, &piece)? {
            return Err(not_under);
        }
    }
    if !near(roots[0], roots[1], zone * ALLOWANCE) && !whole_under(&strip, backing.face, roots[0], roots[1], &piece)? {
        return Err(not_under);
    }
    // a groove face drifting past [`DRIFT`] is lofted between the walls at the joint's two ends
    // ([`build`]): each end's roots on the face there too (CodeRabbit on #24131). shortcut: the
    // face whole under the gap is checked between the middle's roots only
    if joint.drift.is_some_and(|(_, _, drift)| drift > DRIFT) {
        for u in piece.along {
            let end = Piece { frame: &joint.frame, d: joint.d, along: [u, u], zone };
            let mut why = None;
            let Some([l, r]) = piece_walls(picks, joint.parts, false, &joint.reads, &end, &mut why)? else {
                continue;
            };
            for wall in [&l, &r] {
                if let Some(last) = wall.last()
                    && !on_face(&strip, backing.face, end.at(ends(last).1, u), zone * ALLOWANCE)?
                {
                    return Err(not_under);
                }
            }
        }
    }
    build(picks, joint, over, walls, options, zone, None)
}

/// The picks with a T joint's stem first, their parts as passed, and whether the second is a
/// T joint's through part (its outer face its only groove face).
///
/// # Errors
/// [`GrooveRefusal::Invalid`] when both are.
pub(crate) fn stem_first<'p, 'a>(picks: [&'p GroovePick<'a>; 2]) -> Result<([&'p GroovePick<'a>; 2], [JointPart; 2], bool)> {
    let through = |p: &GroovePick<'_>| !p.faces.is_empty() && p.faces.iter().all(|&f| f == p.outer);
    let [left, right] = picks;
    match (through(left), through(right)) {
        (false, t) => Ok((picks, [JointPart::Left, JointPart::Right], t)),
        (true, false) => Ok(([right, left], [JointPart::Right, JointPart::Left], true)),
        (true, true) => Err(GrooveRefusal::Invalid("both parts' only groove face is their outer face: no groove on either")),
    }
}

/// The joint cut at its groove faces' ends along it.
struct Joint {
    /// The joint's frame, on the left part's first toe edge ([`signed_frame`]): every wall is
    /// read in it.
    frame: Plane,
    /// The joint's direction, the frame's normal.
    d: [f64; 3],
    /// Where the joint starts along the frame's normal, from its origin (mm).
    start: f64,
    /// Where it ends.
    end: f64,
    /// The stretches that keep one section, in order along the joint, each with its two walls.
    stretches: Vec<(Stretch, [Vec<Seg2>; 2])>,
    /// Each part's groove faces read across the joint ([`face_read`]).
    reads: [Vec<FaceRead>; 2],
    /// The parts, as [`stem_first`] gives them.
    parts: [JointPart; 2],
    /// Whether the second part is a T joint's through part.
    through: bool,
    /// The groove face that drifts furthest across the joint (T203): its part, its face, how far.
    drift: Option<(JointPart, usize, f64)>,
    /// Whether its walls end level at the root ([`level_ends`]).
    level: bool,
    /// Whether a depth fills the bottom of the groove, not its top ([`lowest`]).
    lowest: bool,
    /// The depths asked along it ([`groove_weld_to_part_end_with`]); none: the one asked.
    depths: Vec<[f64; 2]>,
}

/// One side of a groove cut from both faces of a plate: the wall that runs on past the other one's
/// root (a square end beside a K or a double J is one face from top to bottom, both sides') ended
/// level with that root. The bead closes there, not aslant through the groove of the other side
/// (B21-2).
pub(crate) fn level_ends(walls: &mut [Vec<Seg2>; 2], tol: f64) {
    let level_of = |wall: &[Seg2]| wall.last().map(|s| ends(s).1.y);
    let (Some(l), Some(r)) = (level_of(&walls[0]), level_of(&walls[1])) else { return };
    // (y is up out of the joint: the higher root is where the bead closes)
    let (long, root) = if l < r { (0, r) } else { (1, l) };
    if let Some(Seg2::Line { a, b }) = walls[long].last_mut() {
        let (from, to) = (a.y, b.y);
        if from - root > tol && root - to > tol {
            *b = lerp([(from, *a), (to, *b)], root);
        }
    }
}

impl Joint {
    /// This joint, with `level` every stretch's walls ended level at the root ([`level_ends`]), and
    /// with `lowest` a depth filled from the bottom up ([`lowest`]).
    fn ended(mut self, level: bool, lowest: bool, zone: f64) -> Self {
        (self.level, self.lowest) = (level, lowest);
        if level {
            self.stretches.iter_mut().for_each(|(_, walls)| level_ends(walls, zone * ALLOWANCE));
        }
        self
    }

    /// The stretch `over` of it that keeps one section, no longer than that, and its walls; `None`: all of the joint.
    fn held_to(&self, over: Option<Stretch>, zone: f64) -> Result<(Stretch, &[Vec<Seg2>; 2])> {
        let Some(over) = over else {
            return match self.stretches.as_slice() {
                [(s, walls)] if s.from <= zone && s.to >= self.end - self.start - zone => Ok((*s, walls)),
                _ => Err(self.refusal()),
            };
        };
        let within = |s: &Stretch| s.from <= over.from + zone && over.to <= s.to + zone;
        let Some((s, walls)) = self.stretches.iter().find(|(s, _)| within(s)) else { return Err(self.refusal()) };
        let held = Stretch { from: over.from.max(s.from), to: over.to.min(s.to) };
        if held.to - held.from > zone { Ok((held, walls)) } else { Err(self.refusal()) }
    }

    /// `options` with the depth asked at `along` (along the frame's normal): the one between the two places
    /// beside it, or the nearest place's.
    fn options_at(&self, along: f64, options: &FillOptions) -> FillOptions {
        let at = along - self.start;
        let between = |pair: &[[f64; 2]]| match *pair {
            [[from, first], [to, last]] if (from..=to).contains(&at) => Some(first + (last - first) * (at - from) / (to - from)),
            _ => None,
        };
        let beside = || if self.depths.first()?[0] > at { self.depths.first() } else { self.depths.last() };
        let depth = self.depths.windows(2).find_map(between).or_else(|| beside().map(|place| place[1]));
        FillOptions { depth: depth.or(options.depth), ..*options }
    }

    /// The refusal that names the joint's stretches.
    fn refusal(&self) -> GrooveRefusal {
        GrooveRefusal::SectionChanges { stretches: self.stretches.iter().map(|(s, _)| *s).collect() }
    }

    /// The stretch both parts' groove faces span, from the joint's start (each part from its
    /// faces' lowest start to their highest end), if they overlap: where the parts run alongside.
    fn shared(&self) -> Option<[f64; 2]> {
        let span = |reads: &[FaceRead]| reads.iter().map(|r| r.span).reduce(|a, b| [a[0].min(b[0]), a[1].max(b[1])]);
        let ([a0, a1], [b0, b1]) = (span(&self.reads[0])?, span(&self.reads[1])?);
        let [lo, hi] = [a0.max(b0) - self.start, a1.min(b1) - self.start];
        (hi > lo).then_some([lo, hi])
    }

    /// Where a part's groove faces start, and where they end, at a rounding of its outline
    /// ([`rounds_outline`]), from the joint's start. None on a T joint's through part, whose outer
    /// face is no groove face.
    fn roundings(&self, picks: [&GroovePick<'_>; 2], tol: f64) -> Result<[Vec<f64>; 2]> {
        let o = point(self.frame.origin);
        let (mut starts, mut stops) = (Vec::new(), Vec::new());
        let grooved = if self.through { 1 } else { 2 };
        for ((pick, reads), part) in picks.into_iter().zip(&self.reads).zip(self.parts).take(grooved) {
            // (a rolled shell's side is round: its normal at the seam)
            let square = side_normal(pick, part)?.value;
            let topology = pick.part.topology();
            for read in reads {
                for e in pick.part.rim_edges(&[read.face])? {
                    if !topology.edge_faces(e).into_iter().any(|g| g != read.face && rounds_outline(pick.part, g, square)) {
                        continue;
                    }
                    let Some([a, b]) = topology.edge_vertices(e) else { continue };
                    let (Some(p), Some(q)) = (pick.part.vertex_point(a as usize), pick.part.vertex_point(b as usize)) else { continue };
                    let (p, q) = (affine::distance_along(o, self.d, point(p)), affine::distance_along(o, self.d, point(q)));
                    if p.max(q) <= read.span[0] + tol {
                        starts.push(read.span[0] - self.start);
                    } else if p.min(q) >= read.span[1] - tol {
                        stops.push(read.span[1] - self.start);
                    }
                }
            }
        }
        Ok([starts, stops])
    }

    /// How far each part reaches along the joint, from the joint's start: from its first vertex
    /// to its last along `d`, over all its faces, picked or not. A part with a vertex whose point
    /// its kernel does not give is left out: it may reach further than the others show.
    fn reach(&self, picks: [&GroovePick<'_>; 2]) -> Vec<[f64; 2]> {
        let o = point(self.frame.origin);
        picks
            .iter()
            .filter_map(|p| {
                let points: Vec<_> = (0..p.part.topology().vertex_count()).map(|v| p.part.vertex_point(v)).collect::<Option<_>>()?;
                points
                    .into_iter()
                    .map(|v| affine::distance_along(o, self.d, point(v)) - self.start)
                    .fold(None, |r: Option<[f64; 2]>, a| Some(r.map_or([a, a], |[lo, hi]| [lo.min(a), hi.max(a)])))
            })
            .collect()
    }
}

/// The joint between the two picks cut where each groove face's whole section starts and ends
/// along it ([`face_read`]), and its stretches that keep one section (see [`groove_weld`]). With
/// `through`, the second part is a T joint's through part: its outer face is read in place of
/// groove faces, and only where it runs alongside the stem. `along`: the direction it runs, else the one
/// its faces run straight along ([`direction`]).
fn cut_along(picks: [&GroovePick<'_>; 2], parts: [JointPart; 2], through: bool, zone: f64, along: Option<[f64; 3]>) -> Result<Joint> {
    let second = if through {
        if picks[1].outer >= picks[1].part.topology().face_count() {
            return Err(GrooveRefusal::Invalid("a groove or outer face the part does not have"));
        }
        vec![picks[1].outer]
    } else {
        picked(picks[1], parts[1])?
    };
    let faces = [picked(picks[0], parts[0])?, second];
    let outer = [side_normal(picks[0], parts[0])?, side_normal(picks[1], parts[1])?];
    let mut all: Vec<(JointPart, &GroovePick<'_>, usize)> = Vec::new();
    for ((pick, part), f) in picks.into_iter().zip(parts).zip(&faces) {
        all.extend(f.iter().chain([&pick.outer]).map(|&f| (part, pick, f)));
    }
    let d = match along {
        Some(d) => d,
        None => direction(&all)?,
    };
    let [left, _] = picks;
    let Some(toe) = toe_edge(left, &faces[0])? else {
        return Err(GrooveRefusal::ArrowFaceNotAtToe { part: parts[0], face: left.outer });
    };
    let (mut frame, mut d) = signed_frame(left, toe, d, outer[0].value)?;
    // a T's through part is found by the ray from the stem's toe ([`through_wall`])
    if !through {
        let right = picks[1];
        let Some(right_toe) = toe_edge(right, &faces[1])? else {
            return Err(GrooveRefusal::ArrowFaceNotAtToe { part: parts[1], face: right.outer });
        };
        same_side(right, parts[1], right_toe, &frame, outer[1].value, side_margin(picks, &outer, zone)?)?;
        if let Some(up) = round_seam(picks)? {
            (frame, d) = signed_frame(left, toe, d, up)?;
        }
    }

    // each groove face's span along the joint and its section, read from its own edges
    let mut reads: [Vec<FaceRead>; 2] = [Vec::new(), Vec::new()];
    for ((((pick, part), f), read), whole) in picks.into_iter().zip(parts).zip(&faces).zip(&mut reads).zip([false, through]) {
        for &face in f {
            let found: Vec<FaceRead> = match face_read(pick, part, face, &frame, d, zone, whole) {
                Err(e @ GrooveRefusal::GrooveFaceInterrupted { .. }) => beside_notches(pick, face, &frame, d, zone)?.ok_or(e)?,
                got => got?.into_iter().collect(),
            };
            // (a corner cut out at the edge's end leaves no length between its runs' ends; of a drifting wall with a notch only the
            // notch's floor may run straight along the joint)
            let unread = |r: &FaceRead| r.span[1] - r.span[0] <= zone || (r.section.is_none() && r.runs.is_none());
            let found = if !whole && !found.is_empty() && found.iter().all(unread) {
                beside_notches(pick, face, &frame, d, zone)?.unwrap_or(found)
            } else {
                found
            };
            if found.is_empty() {
                return Err(GrooveRefusal::GrooveFaceNotStraight { part, face });
            }
            let before = read.len();
            read.extend(found.into_iter().filter(|r| r.span[1] - r.span[0] > zone));
            if read.len() == before {
                return Err(GrooveRefusal::GrooveFaceNeverWhole { part, face });
            }
        }
    }
    if through {
        // a T joint's through part may run on past the stem: only where it runs alongside counts
        let lo = reads[0].iter().map(|r| r.span[0]).fold(f64::INFINITY, f64::min);
        let hi = reads[0].iter().map(|r| r.span[1]).fold(f64::NEG_INFINITY, f64::max);
        for r in &mut reads[1] {
            r.span[0] = r.span[0].max(lo);
            r.span[1] = r.span[1].min(hi).max(r.span[0]);
        }
    }

    // the cuts: every span's ends, those within the zone tolerance of each other as one
    let mut cuts: Vec<f64> = reads.iter().flatten().flat_map(|r| r.span).collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup_by(|later, earlier| *later - *earlier <= zone);
    let (Some(&start), Some(&end)) = (cuts.first(), cuts.last()) else {
        return Err(GrooveRefusal::Invalid("no groove face picked"));
    };
    // each piece between two cuts that keeps one section; neighbours of one section join
    let tol = zone * ALLOWANCE;
    let mut stretches: Vec<(Stretch, [Vec<Seg2>; 2])> = Vec::new();
    let mut joined = false;
    let mut why = None;
    for w in cuts.windows(2) {
        let &[lo, hi] = w else { continue };
        let piece = Piece { frame: &frame, d, along: [lo, hi], zone };
        let Some(walls) = piece_walls(picks, parts, through, &reads, &piece, &mut why)? else {
            joined = false;
            continue;
        };
        let joins = joined && stretches.last().is_some_and(|(_, last)| same_walls(last, &walls, tol));
        joined = true;
        if !joins {
            stretches.push((Stretch { from: lo - start, to: hi - start }, walls));
        } else if let Some((s, _)) = stretches.last_mut() {
            s.to = hi - start;
        }
    }
    // a joint with no stretch says why where a piece's faces were not one chain (brett19's
    // point 5 on #22033 review 5)
    if let (true, Some(why)) = (stretches.is_empty(), why) {
        return Err(why);
    }
    let drift = reads
        .iter()
        .zip(parts)
        .flat_map(|(r, part)| r.iter().map(move |r| (part, r.face, r.drift())))
        .filter(|&(_, _, e)| e > 0.0)
        .max_by(|a, b| a.2.total_cmp(&b.2));
    Ok(Joint { frame, d, start, end, stretches, reads, parts, through, drift, level: false, lowest: false, depths: Vec::new() })
}

/// A piece of the joint: from `along[0]` to `along[1]` along `d`, measured from the frame's
/// origin, every wall read in `frame`.
struct Piece<'f> {
    /// The joint's frame.
    frame: &'f Plane,
    /// The joint's direction, the frame's normal.
    d: [f64; 3],
    /// Where the piece starts and ends along `d`.
    along: [f64; 2],
    /// The kernel's zone tolerance.
    zone: f64,
}

impl Piece<'_> {
    /// The point `p` of the frame's plane (along its `x` and `y`) moved along `d` to the piece's
    /// middle.
    fn in_space(&self, p: Vec2) -> [f64; 3] {
        let [lo, hi] = self.along;
        self.at(p, (lo + hi) / 2.0)
    }

    /// The point `p` of the frame's plane moved `along` along `d` from the frame's origin.
    fn at(&self, p: Vec2, along: f64) -> [f64; 3] {
        let on = affine::parallelogram_point(point(self.frame.origin), self.d, point(self.frame.x), along, p.x);
        affine::parallelogram_point(on, point(self.frame.y), self.d, p.y, 0.0)
    }

    /// The point `p` in the frame's plane: how far it stands from the origin along `x` and `y`.
    fn in_frame(&self, p: [f64; 3]) -> Vec2 {
        let o = point(self.frame.origin);
        Vec2::new(affine::distance_along(o, point(self.frame.x), p), affine::distance_along(o, point(self.frame.y), p))
    }

    /// The direction `v` in the frame's plane: its parts along `x` and `y`.
    fn in_frame_direction(&self, v: [f64; 3]) -> Vec2 {
        let o = [0.0; 3];
        Vec2::new(affine::distance_along(o, point(self.frame.x), v), affine::distance_along(o, point(self.frame.y), v))
    }
}

/// The two walls of `piece`, where it keeps one section (see [`groove_weld`]); `None` where it
/// does not. Where that is because a part's faces in the piece are not one chain from the toe,
/// `why` keeps the first such refusal. With `through`, the second part is a T joint's through
/// part ([`through_wall`]). A wall that runs on past the other's end along a plane ends there
/// ([`ended_at`]).
///
/// # Errors
/// [`GrooveRefusal::StemOffThroughPart`]; the errors of the kernel calls.
fn piece_walls(
    picks: [&GroovePick<'_>; 2],
    parts: [JointPart; 2],
    through: bool,
    reads: &[Vec<FaceRead>; 2],
    piece: &Piece<'_>,
    why: &mut Option<GrooveRefusal>,
) -> Result<Option<[Vec<Seg2>; 2]>> {
    let Some((mut left, left_face)) = part_wall(picks[0], parts[0], &reads[0], piece, why)? else {
        return Ok(None);
    };
    let ([lo, hi], zone) = (piece.along, piece.zone);
    let (mut right, right_face) = if through {
        if !reads[1].iter().any(|r| r.span[0] <= lo + zone && r.span[1] >= hi - zone) {
            return Ok(None);
        }
        match through_wall(picks[1], parts, &left, piece)? {
            Some(wall) => (wall, picks[1].outer),
            None => return Ok(None),
        }
    } else {
        match part_wall(picks[1], parts[1], &reads[1], piece, why)? {
            Some(wall) => wall,
            None => return Ok(None),
        }
    };
    let root = |w: &[Seg2]| w.last().map(|s| ends(s).1);
    if let (Some(l), Some(r)) = (root(&left), root(&right))
        && !near(l, r, zone * ALLOWANCE)
    {
        if let Some(ended) = ended_at(picks[1], right_face, &right, l, piece)? {
            right = ended;
        } else if let Some(ended) = ended_at(picks[0], left_face, &left, r, piece)? {
            left = ended;
        }
    }
    Ok(Some([left, right]))
}

/// One part's wall in `piece`, and its last groove face: its groove faces over the whole piece
/// (from `reads`) as one chain from the toe, every one of them and the outer face straight along
/// the joint, each read as one line or arc ([`wall_of`]); `None` where they are not. Where they
/// are not one chain, `why` keeps the first such refusal.
fn part_wall(
    pick: &GroovePick<'_>,
    part: JointPart,
    reads: &[FaceRead],
    piece: &Piece<'_>,
    why: &mut Option<GrooveRefusal>,
) -> Result<Option<(Vec<Seg2>, usize)>> {
    let ([lo, hi], zone) = (piece.along, piece.zone);
    let faces: Vec<usize> = reads.iter().filter(|r| r.span[0] <= lo + zone && r.span[1] >= hi - zone).map(|r| r.face).collect();
    if faces.is_empty() {
        return Ok(None);
    }
    let links = match chain(&GroovePick { faces: &faces, ..*pick }, part) {
        Ok(links) => links,
        Err(e @ GrooveRefusal::Kernel(_)) => return Err(e),
        Err(e) => {
            why.get_or_insert(e);
            return Ok(None);
        }
    };
    let (Some(&last), Some(&toe)) = (links.faces().last(), links.toe().first()) else {
        return Ok(None);
    };
    for &f in links.faces().iter().chain([&pick.outer]) {
        let drifting = reads.iter().any(|r| r.face == f && r.runs.is_some());
        if !drifting && !straight(pick, f, piece.d, zone)? && !tapered::read_as_it_lies(pick, f, piece.d, zone)? {
            return Ok(None);
        }
    }
    // the toe in the frame, in the piece's middle
    let middle = (lo + hi) / 2.0;
    let Some(toe) = edge_at(pick.part, toe, piece, middle)? else {
        return Ok(None);
    };
    Ok(wall_of(reads, &links, toe, middle, zone).map(|wall| (wall, last)))
}

/// A T joint's through part's wall in `piece`, beside the stem's wall `stem`: along its outer
/// face (straight along the joint) from its toe, where the stem's outer face meets it (the
/// first face a ray from the stem's toe along the frame's `x` meets: the stem's toe moved the
/// hit's distance along `x`; where the stem stands out past the face, the face's own rim, [`rim_before`]), to the stem's root, which must lie on that face or stand over it
/// across a root gap ([`over_gap`]). `None` where the outer face is not straight along the joint.
///
/// The face must be whole under the wall, from the toe to the root, all along the piece
/// ([`whole_under`]): a hole or a notch elsewhere in it does not matter (CodeRabbit on #22504).
///
/// # Errors
/// [`GrooveRefusal::StemOffThroughPart`] naming the stem (the first of `parts`) where the ray
/// meets no face, or only other faces at its nearest hit, or the stem's root is not on the outer
/// face nor over it; [`GrooveRefusal::GrooveFaceInterrupted`] naming the through part (the second) where the
/// face is not whole under the wall; the errors of the kernel calls.
fn through_wall(pick: &GroovePick<'_>, parts: [JointPart; 2], stem: &[Seg2], piece: &Piece<'_>) -> Result<Option<Vec<Seg2>>> {
    let tol = piece.zone * ALLOWANCE;
    let off = GrooveRefusal::StemOffThroughPart { part: parts[0] };
    if !straight(pick, pick.outer, piece.d, piece.zone)? {
        return Ok(None);
    }
    let (Some(first), Some(last)) = (stem.first(), stem.last()) else {
        return Err(off);
    };
    let start = ends(first).0;
    let hits = pick.part.face_hits_by_ray(piece.in_space(start), point(piece.frame.x))?;
    // a ray through an edge meets each face there at one distance, in the record's face order (a
    // chamfer beside the outer face, a face split under the stem): the outer face among the
    // nearest counts (brett19's point 3 on #22504)
    let nearest = hits.first().map_or(0.0, |h| h.distance);
    let hit = hits.iter().take_while(|h| h.distance <= nearest + piece.zone).find(|h| h.face == pick.outer);
    let end = ends(last).1;
    let toe = match hit {
        Some(hit) => Vec2::new(start.x + hit.distance, start.y),
        // a half-open corner: the stem's toe stands out past the face's rim, and the wall starts there
        None => {
            let foot = if on_face_along(pick, pick.outer, end, piece)? { Some(end) } else { ahead(pick, end, piece)?.map(|(_, foot)| foot) };
            foot.map(|foot| rim_before(pick, start, foot, piece)).transpose()?.flatten().ok_or(off.clone())?
        }
    };
    let root = if on_face_along(pick, pick.outer, end, piece)? { Some(end) } else { over_gap(pick, stem, toe, piece)? };
    let Some(root) = root.filter(|&root| !near(toe, root, tol)) else {
        return Err(off);
    };
    if !on_face_along(pick, pick.outer, toe, piece)? || !whole_under(pick, pick.outer, toe, root, piece)? {
        return Err(GrooveRefusal::GrooveFaceInterrupted { part: parts[1], face: pick.outer });
    }
    Ok(Some(vec![Seg2::Line { a: toe, b: root }]))
}

/// Where the through part's outer face ends between the stem's root `end` (where it stands on that face, or the place ahead
/// of it across a root gap, [`ahead`]) and the stem's toe `start`, which stands out past it (a half-open corner joint, H90,
/// H94); `None` where `end` is not on that face, or it does not end there along a line that runs the whole piece.
///
/// # Errors
/// The errors of the kernel calls.
fn rim_before(pick: &GroovePick<'_>, start: Vec2, end: Vec2, piece: &Piece<'_>) -> Result<Option<Vec2>> {
    if !on_face_along(pick, pick.outer, end, piece)? {
        return Ok(None);
    }
    let ([lo, hi], tol) = (piece.along, piece.zone * ALLOWANCE);
    let origin = point(piece.frame.origin);
    // how far from the root towards the toe's side
    let out = |p: Vec2| if start.y < end.y { (end - p).y } else { (p - end).y };
    let mut rim: Option<Vec2> = None;
    for (edge, (faces, _)) in pick.part.edge_faces_and_points().iter().enumerate() {
        if !faces.iter().any(|&f| f as usize == pick.outer) {
            continue;
        }
        let Some([a, b]) = pick.part.topology().edge_vertices(edge) else { continue };
        let (Some(a), Some(b)) = (pick.part.vertex_point(a as usize), pick.part.vertex_point(b as usize)) else { continue };
        let [a, b] = [a, b].map(|p| affine::distance_along(origin, piece.d, point(p)));
        if a.min(b) > lo + piece.zone || a.max(b) < hi - piece.zone {
            continue;
        }
        let Some(p) = edge_at(pick.part, edge, piece, (lo + hi) / 2.0)? else { continue };
        if out(p) > tol && out(p) < out(start) - tol && rim.is_none_or(|nearer| out(p) < out(nearer)) {
            rim = Some(p);
        }
    }
    Ok(rim)
}

/// The through part's outer face straight ahead of the stem's root `end` along the frame's `x`, across a root gap: how far off
/// it is, and where. `None` where another face lies there first, or it lies farther off than a groove weld bridges
/// ([`crate::weld_tolerance::butt_gap_past`]).
///
/// # Errors
/// The errors of the kernel calls.
fn ahead(pick: &GroovePick<'_>, end: Vec2, piece: &Piece<'_>) -> Result<Option<(f64, Vec2)>> {
    let hits = pick.part.face_hits_by_ray(piece.in_space(end), point(piece.frame.x))?;
    let nearest = hits.first().map_or(0.0, |h| h.distance);
    let ahead = hits.iter().take_while(|h| h.distance <= nearest + piece.zone).find(|h| h.face == pick.outer);
    let gap = ahead.map(|h| h.distance).filter(|&g| g <= crate::weld_tolerance::butt_gap_past(f64::MAX));
    Ok(gap.map(|gap| {
        let [x, y, _] = affine::parallelogram_point([end.x, end.y, 0.0], [1.0, 0.0, 0.0], [0.0; 3], gap, 0.0);
        (gap, Vec2::new(x, y))
    }))
}

/// Where a T joint's through part's wall ends under a stem standing off it by a root gap (B21-1):
/// straight ahead of the stem's root along the frame's `x`, so that the bead closes flush with the
/// stem's side there. `toe`: where the wall starts. `None` where the part's outer face is not what
/// lies ahead of the root, or lies farther off than a groove weld bridges
/// ([`crate::weld_tolerance::butt_gap_past`]), or the root is not where the stem comes nearest the
/// face (a K read from side to side ends at the stem's far toe, with its nose between).
///
/// # Errors
/// The errors of the kernel calls.
fn over_gap(pick: &GroovePick<'_>, stem: &[Seg2], toe: Vec2, piece: &Piece<'_>) -> Result<Option<Vec2>> {
    let Some(end) = stem.last().map(|s| ends(s).1) else {
        return Ok(None);
    };
    let Some((gap, root)) = ahead(pick, end, piece)? else {
        return Ok(None);
    };
    let (from, to) = (toe.y, root.y);
    if (from - to).abs() <= piece.zone {
        return Ok(None);
    }
    // how far the stem's wall stands from the face, at each of its corners
    let off = |p: Vec2| {
        let (face, own) = (lerp([(from, toe), (to, root)], p.y).x, p.x);
        face - own
    };
    let least = stem.iter().flat_map(|s| <[Vec2; 2]>::from(ends(s))).map(off).fold(f64::INFINITY, f64::min);
    Ok((gap <= least + piece.zone * ALLOWANCE).then_some(root))
}

/// `wall` ended at `root`, the other wall's end, where its last piece is a line along `face`, a
/// plane, and `root` lies on that face short of the line's end: a plain plate face that runs on
/// past the groove's root, as an upright plate's side does at a corner joint. `None` otherwise.
fn ended_at(pick: &GroovePick<'_>, face: usize, wall: &[Seg2], root: Vec2, piece: &Piece<'_>) -> Result<Option<Vec<Seg2>>> {
    let tol = piece.zone * ALLOWANCE;
    let Some((&Seg2::Line { a, b }, before)) = wall.split_last() else {
        return Ok(None);
    };
    let plane = pick.part.face_plane_normal(face)?.is_some();
    if !plane || near(a, root, tol) || near(b, root, tol) || !on_face(pick, face, piece.in_space(root), tol)? {
        return Ok(None);
    }
    Ok(Some(before.iter().copied().chain([Seg2::Line { a, b: root }]).collect()))
}

/// The fill of a fillet over a T joint's groove, the stem's wall and the through part's wall
/// `walls`: the fillet's wedge from its toes to C filled ([`fill_channel`]), its two legs then
/// replaced by the groove under them, so the region is the whole weld's section. The other
/// fields are the wedge's. With what is told of blended toes ([`toes`]).
///
/// # Errors
/// [`GrooveRefusal::NoGrooveUnderFillet`], [`GrooveRefusal::LegPastFace`],
/// [`GrooveRefusal::Fill`]; [`GrooveRefusal::Invalid`] for walls
/// that are not a groove beside a face, or a wedge whose legs the fill did not keep as given;
/// the errors of the kernel calls.
fn fillet_fill(
    picks: [&GroovePick<'_>; 2],
    parts: [JointPart; 2],
    walls: &[Vec<Seg2>; 2],
    piece: &Piece<'_>,
    options: &FillOptions,
    fillet: TFillet,
) -> Result<(ChannelFill, Option<WeldNote>)> {
    let tol = piece.zone * ALLOWANCE;
    let [stem, through] = walls;
    let (Some(first), Some(&Seg2::Line { a: c, b: root })) = (stem.first(), through.first()) else {
        return Err(GrooveRefusal::Invalid("a T joint's walls that are not a groove beside a face"));
    };
    let toe = ends(first).0;
    // C lies the ray's hit distance from the stem's toe along x ([`through_wall`]); none is no
    // groove under the fillet (brett19's point 4 on #22504)
    let down = (c - toe).x;
    if down.is_nan() || down <= piece.zone {
        return Err(GrooveRefusal::NoGrooveUnderFillet);
    }
    // (a half-open corner: the face ends under the stem, so there is no corner for the fillet)
    if (c - toe).y.abs() > tol {
        return Err(GrooveRefusal::LegPastFace { part: parts[1] });
    }
    // the fillet's toes: up the stem's side (along -x) from C, and along the through part's face
    // away from the root, square to the joint (`x = n × d` of [`affine::frame_axes`] lies in it)
    let [left, right] = fillet_toes(picks[1], parts[1], [c, root], piece, fillet)?;
    if fillet.stem > down && !on_face_along(picks[0], picks[0].outer, left, piece)? {
        return Err(GrooveRefusal::LegPastFace { part: parts[0] });
    }
    // the leg on the through part's face all along the stretch, not only in its middle: a face
    // that narrows or a hole beside the stem leaves it (CodeRabbit on #22504)
    if !on_face_along(picks[1], picks[1].outer, right, piece)? || !whole_under(picks[1], picks[1].outer, c, right, piece)? {
        return Err(GrooveRefusal::LegPastFace { part: parts[1] });
    }
    let (sharp, overlap) = toes::sharp(options, piece.zone);
    let mut fill = wedge_fill(stem, [left, c, right], root, &sharp, tol)?;
    let told = match overlap {
        Some(asked) => {
            let corner = [vec![Seg2::Line { a: left, b: c }], vec![Seg2::Line { a: right, b: c }]];
            toes::run_out(&mut fill, picks, &corner, Some(toe), sharp.face, asked, piece)?
        }
        None => None,
    };
    Ok((fill, told))
}

/// The toes of a fillet over a T's groove, on the stem's side and on the face of the part `on` it stands on, from the corner `c`
/// between them; `root`: where the groove ends on that face.
///
/// # Errors
/// The errors of the kernel calls.
fn fillet_toes(on: &GroovePick<'_>, part: JointPart, [c, root]: [Vec2; 2], piece: &Piece<'_>, fillet: TFillet) -> Result<[Vec2; 2]> {
    let [on_through, _] = affine::frame_axes(piece.d, outer_normal(on, part)?.value)?;
    let u = piece.in_frame_direction(on_through);
    let (c3, u3) = ([c.x, c.y, 0.0], [u.x, u.y, 0.0]);
    let out = if affine::distance_along(c3, u3, [root.x, root.y, 0.0]) > 0.0 { -fillet.through } else { fillet.through };
    let [rx, ry, _] = affine::parallelogram_point(c3, u3, [0.0; 3], out, 0.0);
    Ok([Vec2::new(c.x - fillet.stem, c.y), Vec2::new(rx, ry)])
}

/// The fillet's wedge from its toes `left` (on the stem's side) and `right` (on the through part's
/// face) to the corner `c`, its legs replaced by the groove under them: the stem's wall `stem` down
/// to the through part's face at `root`.
///
/// # Errors
/// [`GrooveRefusal::Fill`]; [`GrooveRefusal::Invalid`] for a wedge whose legs the fill did not keep
/// as given; the errors of the kernel calls.
pub(crate) fn wedge_fill(stem: &[Seg2], [left, c, right]: [Vec2; 3], root: Vec2, options: &FillOptions, tol: f64) -> Result<ChannelFill> {
    let Some(toe) = stem.first().map(|s| ends(s).0) else {
        return Err(GrooveRefusal::Invalid("a T joint's walls that are not a groove beside a face"));
    };
    let mut fill = match fill_channel(&[Seg2::Line { a: left, b: c }], &[Seg2::Line { a: right, b: c }], None, options)? {
        Ok(fill) => fill,
        Err(refusal) => return Err(GrooveRefusal::Fill { why: refusal.why, fit: refusal.fit }),
    };
    // the legs in the fill's loop, in turn: up the stem's leg to C, then out along the face
    let segs = &fill.region.outer.segs;
    let legs = |(s, t): (&Seg2, &Seg2)| match (*s, *t) {
        (Seg2::Line { a, b }, Seg2::Line { a: p, b: q }) => near(a, left, tol) && near(b, c, tol) && near(p, c, tol) && near(q, right, tol),
        _ => false,
    };
    let Some(at) = segs.iter().zip(segs.iter().cycle().skip(1)).position(legs) else {
        return Err(GrooveRefusal::Invalid("a fillet's fill that did not keep its legs as given"));
    };
    let next = (at + 1) % segs.len();
    // in their place: the groove's face flush with the stem's side to the stem's toe (or the stem's
    // side down to it), the stem's wall to the root, across a root gap to the face, and the face
    // from the root to the toe
    let mut groove: Vec<Seg2> = Vec::new();
    if !near(left, toe, tol) {
        groove.push(Seg2::Line { a: left, b: toe });
    }
    groove.extend(stem.iter().copied());
    if let Some(end) = stem.last().map(|s| ends(s).1)
        && !near(end, root, tol)
    {
        groove.push(Seg2::Line { a: end, b: root });
    }
    groove.push(Seg2::Line { a: root, b: right });
    let mut out: Vec<Seg2> = Vec::new();
    for (i, s) in segs.iter().enumerate() {
        if i == at {
            out.extend(groove.iter().copied());
        } else if i != next {
            out.push(*s);
        }
    }
    fill.region.outer.segs = out;
    Ok(fill)
}

/// How far apart `p` and `q` are, by the kernel ([`affine::segment_distance`] from a line of no
/// length); `None` for a point that is no number.
fn span(p: Vec2, q: Vec2) -> Option<f64> {
    affine::segment_distance(&Seg2::Line { a: p, b: p }, q)
}

/// How far off a face a slab ([`slab`]) starts: [`ALLOWANCE`] zone tolerances, so that its side
/// along the face is apart from the face for the kernel, while anything that stands off or sinks
/// into the face by more than that is inside the slab (CodeRabbit on #22504: a quarter of
/// [`MARK_HEIGHT`] did not see a rib or a hole shallower than it).
fn slab_gap(piece: &Piece<'_>) -> f64 {
    piece.zone * ALLOWANCE
}

/// The quadrilateral `corners` (in the frame's plane) swept along `piece`, [`slab_gap`] in from
/// each of its ends, as its side along a face is [`slab_gap`] off it: so it shares no face with a
/// part, and a boolean with one is empty unless something reaches into it by more than the zone
/// allowance, however small (CodeRabbit on #22504: a volume allowed for shared end faces also let
/// a rib that small through).
fn slab(corners: [Vec2; 4], piece: &Piece<'_>) -> Result<Body> {
    let region = Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() };
    let ([lo, hi], gap) = (piece.along, slab_gap(piece));
    Ok(extrude_planar_regions(piece.frame, &[region], lo + gap, hi - gap)?)
}

/// Whether `points` all lie in `part`, told from its faces alone: a part of flat faces whose every
/// corner is behind every one of their planes (within `zone`) is what lies behind them all.
/// `false` for any other part, and where a point is not behind them all.
fn in_convex(part: &Body, points: &[[f64; 3]], zone: f64) -> Result<bool> {
    let corners: Vec<[f64; 3]> = part.edge_faces_and_points().iter().flat_map(|(_, pts)| pts.iter().map(|&p| point(p))).collect();
    if corners.is_empty() {
        return Ok(false);
    }
    for f in 0..part.topology().face_count() {
        let (Some(plane), Some(n)) = (part.planar_face(f), part.face_plane_normal(f)?) else {
            return Ok(false);
        };
        let out = |p: &[f64; 3]| affine::distance_along(point(plane.origin), n.value, *p);
        if corners.iter().any(|p| out(p) > zone) || points.iter().any(|p| out(p) > 0.0) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether face `face` of `pick`'s part, a plane, is whole under the strip from `a` to `b`
/// (points of the face in the frame's plane) all along `piece`: a slab under the strip, from
/// [`slab_gap`] to [`MARK_HEIGHT`] inside the part, lies in its material: cut by the part, nothing
/// is left ([`boolean`]). A hole, a notch, or an edge of the face that crosses the strip, straight
/// or curved, leaves something (CodeRabbit on #22504). `true` for a face that is not a plane. A gap
/// within [`slab_gap`] of the face or of the piece's ends is the zone allowance's.
fn whole_under(pick: &GroovePick<'_>, face: usize, a: Vec2, b: Vec2, piece: &Piece<'_>) -> Result<bool> {
    let Some(n) = pick.part.face_plane_normal(face)? else {
        return Ok(true);
    };
    let out = piece.in_frame_direction(n.value);
    let below = |p: Vec2, depth: f64| {
        let [x, y, _] = affine::parallelogram_point([p.x, p.y, 0.0], [out.x, out.y, 0.0], [0.0; 3], -depth, 0.0);
        Vec2::new(x, y)
    };
    let gap = slab_gap(piece);
    let corners = [below(a, gap), below(b, gap), below(b, MARK_HEIGHT), below(a, MARK_HEIGHT)];
    // a plain plate holds the slab where it holds its eight corners: no slab made, none cut
    let ([lo, hi], held) = (piece.along, |along: f64| corners.map(|p| piece.at(p, along)));
    if hi - lo > 2.0 * gap && in_convex(pick.part, &[held(lo + gap), held(hi - gap)].concat(), piece.zone)? {
        return Ok(true);
    }
    let under = slab(corners, piece)?;
    Ok(boolean(&under, pick.part, BoolOp::Cut)?.is_none())
}

/// Whether the space of the default mark on `seam` (the other side's seam of a joint with no
/// groove) is clear of `pick`'s part all along `piece`: a slab from [`slab_gap`] to
/// [`MARK_HEIGHT`] off the surface, as wide as the mark, meets nothing of the part ([`boolean`]): a
/// rib or anything else below the root within the mark is seen, across its whole width, length and
/// height, however small (CodeRabbit on #22504). A part reaching no further than [`slab_gap`] into
/// the mark, or lying within it of the joint's ends, is within the zone allowance.
fn clear_under(pick: &GroovePick<'_>, seam: &Seam, piece: &Piece<'_>) -> Result<bool> {
    let (half, x, y) = (seam.mark_width() / 2.0, seam.at.x, seam.at.y);
    let gap = slab_gap(piece);
    let (near, far) = if seam.normal.y > 0.0 { (y + gap, y + MARK_HEIGHT) } else { (y - gap, y - MARK_HEIGHT) };
    // a part whose box ends short of the mark's space is clear of it (a plain plate's underside)
    let b = pick.part.exact_bounds()?;
    let mut levels = [b.min.x, b.max.x]
        .into_iter()
        .flat_map(|x| [b.min.y, b.max.y].into_iter().flat_map(move |y| [b.min.z, b.max.z].map(|z| [x, y, z])).map(|p| piece.in_frame(p).y));
    if levels.all(|v| if seam.normal.y > 0.0 { v <= near } else { v >= near }) {
        return Ok(true);
    }
    let probe = slab([Vec2::new(x - half, near), Vec2::new(x + half, near), Vec2::new(x + half, far), Vec2::new(x - half, far)], piece)?;
    Ok(boolean(&probe, pick.part, BoolOp::Intersect)?.is_none())
}

/// Whether the point `p` of the frame's plane lies on record face `face` of `pick`'s part at both
/// ends of `piece` and in its middle, within [`ALLOWANCE`] zone tolerances: a line along the joint
/// that leaves the face only within [`slab_gap`] of an end, where [`whole_under`]'s slab does not
/// reach, is seen there (CodeRabbit on #22504).
fn on_face_along(pick: &GroovePick<'_>, face: usize, p: Vec2, piece: &Piece<'_>) -> Result<bool> {
    let ([lo, hi], tol) = (piece.along, piece.zone * ALLOWANCE);
    for along in [lo, (lo + hi) / 2.0, hi] {
        if !on_face(pick, face, piece.at(p, along), tol)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether point `p` lies on record face `face` of `pick`'s part, within `tol`.
fn on_face(pick: &GroovePick<'_>, face: usize, p: [f64; 3], tol: f64) -> Result<bool> {
    Ok(pick.part.closest_to_point(&[face], &[], p)?.is_some_and(|c| c.distance <= tol))
}

/// The weld over `over`, a stretch (or part of one) whose walls are `walls`, at the root gap
/// `gap_asked` where one is asked ([`groove_weld_to_part_end_at_gap`]).
fn build(
    picks: [&GroovePick<'_>; 2],
    joint: &Joint,
    over: Stretch,
    walls: &[Vec<Seg2>; 2],
    options: &FillOptions,
    zone: f64,
    gap_asked: Option<f64>,
) -> Result<GrooveWeld> {
    let (frame, tol) = (joint.frame, zone * ALLOWANCE);
    let half_way = joint.options_at(joint.start + (over.from + over.to) / 2.0, options);
    let options = &half_way;
    // a butt joint measures the depth from the plates' outer faces, square to the frame's y (only
    // whether the right one is square is read: its level, and so the origin, does not matter)
    let right = picks[1];
    // (or both sides within 45° of it, one of them round: a rolled shell's long seam)
    let level = |pick| tapered::level_across(pick, &frame, joint.d, zone);
    let butt = right.part.face_square_level(right.outer, frame.y, frame.origin)?.is_some()
        || (!joint.through && (round_seam(picks)?.is_some() || level(right)?));
    // (and plates off flat by no more than their weld tolerance, as level ones: W30)
    let butt = butt || (!joint.through && off_flat::as_level(picks)?);
    let depth_normal = butt.then_some(Vec2::new(0.0, 1.0));
    // square ends a little inside each other (B20-8): built as if they touched, in the middle
    let lap = if butt && !joint.through && gap_asked.is_none() { lap(&walls[0], &walls[1], zone) } else { None };
    // the root gap asked: the left wall (lower x) and the right one each moved half the difference
    // across, so the bead is built at that gap; the plates stay where they are
    let mut shifted = 0.0;
    let at_gap = match (gap_asked.or(lap.map(|_| 0.0)), walls[0].last(), walls[1].last()) {
        (None, ..) => None,
        (Some(g), Some(l), Some(r)) if butt && !joint.through => {
            let [l, r] = tapered::at_root(walls).unwrap_or([ends(l).1, ends(r).1]);
            let half = (g - (r - l).x) / 2.0;
            shifted = half.abs();
            let run = Piece { frame: &frame, d: joint.d, along: [joint.start + over.from, joint.start + over.to], zone };
            // (one side of a groove cut from both faces ends at its root: the rest is the other side's)
            let [left, right] = if joint.level { walls.clone() } else { with_root_faces(picks, walls, &run)? };
            let mut moved = [crate::weld_float::moved(&left, Vec2::new(-half, 0.0)), crate::weld_float::moved(&right, Vec2::new(half, 0.0))];
            shut_at_root(&mut moved, tol);
            Some(moved)
        }
        (Some(g), ..) => {
            let run = Piece { frame: &frame, d: joint.d, along: [joint.start + over.from, joint.start + over.to], zone };
            Some(t_or_corner_at_gap(picks, joint, walls, g, &run)?)
        }
    };
    let [left_wall, right_wall] = at_gap.as_ref().unwrap_or(walls);
    // blended toes on a T: the face filled with sharp toes, each then run out over its own part (B21-U6)
    // (a depth filled from the root up ends between the groove's walls: its toes stay sharp, told by [`lowest`])
    let buried = joint.lowest && lowest([left_wall, right_wall], depth_normal, options, tol).is_some();
    let (sharp, overlap) = if joint.through && !buried { toes::sharp(options, zone) } else { (*options, None) };
    let options = &sharp;
    let along = [joint.start + over.from, joint.start + over.to];
    let piece = Piece { frame: &frame, d: joint.d, along, zone };
    // shortcut: no groove only between butt plates; coincident walls elsewhere get the fill's
    // own refusal until a corner or T without a groove is asked for
    let gap = apart(left_wall, right_wall, tol);
    // square ends that touch with a step between them: no groove either (T202)
    // (of plates inside each other the step is read at 0 too: each plate's own thickness is needed)
    let stepped = if butt {
        step(left_wall, right_wall, tol).map(|s| if s.abs() > zone { s } else { 0.0 }).filter(|s| s.abs() > 0.0 || lap.is_some())
    } else {
        None
    };
    if (gap.is_some_and(|g| g <= zone) || stepped.is_some())
        && let (true, Some(first), Some(last)) = (butt, left_wall.first(), left_wall.last())
    {
        let (toe, root) = (ends(first).0, ends(last).1);
        // over a step a wall may end at the other plate's root ([`ended_at`]): each plate's
        // thickness from its own faces, 1 mm in from the seam
        let thickness = match stepped {
            Some(_) => thickness_below(picks[0], Vec2::new(toe.x - 1.0, toe.y), &piece)?.unwrap_or((toe - root).y),
            None => (toe - root).y,
        };
        let right_thickness = match stepped {
            Some(s) => thickness_below(picks[1], Vec2::new(toe.x + 1.0, toe.y + s), &piece)?,
            None => None,
        };
        // the marks are as wide as the thinner plate asks, whichever was clicked first (B9-10; his
        // answer on W118)
        let thinner = right_thickness.map_or(thickness, |t| t.min(thickness));
        // of plates inside each other a step's seam lies at the end of the plate standing proud
        let seam_x = |step: f64| match lap {
            Some(lap) if step > 0.0 => toe.x - lap / 2.0,
            Some(lap) if step < 0.0 => toe.x + lap / 2.0,
            _ => toe.x,
        };
        let step_up = stepped.unwrap_or(0.0);
        let arrow = Seam { at: Vec2::new(seam_x(step_up), toe.y), normal: Vec2::new(0.0, 1.0), thickness: thinner, step: step_up };
        // plates of one thickness offset (linear misalignment): each underside as far under its
        // own outer face, so the other side's seam has the arrow side's step the other way, and
        // its mark follows it (item 24: from 1e-4 mm on that mark was dropped with no word)
        let (left_root, right_root) = match (stepped, right_thickness) {
            (Some(s), Some(t)) if s.abs() > 0.0 && (t - thickness).abs() <= tol => {
                (Vec2::new(root.x, toe.y - thickness), Vec2::new(root.x, toe.y + s - t))
            }
            _ => (root, root),
        };
        let step_down = (left_root - right_root).y;
        let under = Seam { at: Vec2::new(seam_x(step_down), left_root.y), normal: Vec2::new(0.0, -1.0), thickness: thinner, step: step_down };
        // the other side's seam only where both parts' undersides are flat at their roots' level
        // beside it, out to the default mark's edges (brett19's point 1 on #22504), and its mark's
        // space is clear of both parts all over (CodeRabbit on #22504); undersides with another
        // step between them (plates of two thicknesses) get none
        let half = under.mark_width() / 2.0;
        let level = |under: Option<f64>| under.is_some_and(|rise| rise.abs() <= tol);
        let flat = level(flat_under(picks[0], left_root, -half, &piece)?) && level(flat_under(picks[1], right_root, half, &piece)?);
        let clear = flat && clear_under(picks[0], &under, &piece)? && clear_under(picks[1], &Seam { at: right_root, ..under }, &piece)?;
        let other = clear.then_some(under);
        let mut notes = Vec::new();
        let offset = stepped.zip(right_thickness).and_then(|(s, t)| HighLow::of(s.abs(), [thickness, t], tol));
        // (silent up to the accuracy of a built bead, as a fillet's overlap: W129)
        if let Some(lap) = lap.filter(|&d| d > crate::weld_tolerance::ACCURACY + tol) {
            notes.push(WeldNote::plain(format!("the plates run {lap:.2} mm into each other: welded as if their ends touched")));
        }
        return Err(GrooveRefusal::NoGroove(Box::new(NoGroove { frame, along, arrow, other, round: seam_radius(picks, tol)?, notes, offset })));
    }
    if let Some(gap) = gap
        && gap > zone
        && gap <= zone + fill_margin(left_wall, right_wall)?
    {
        // within the zone tolerance plus the fill's depth margin, as the kernel's fill keeps
        // it ([`fill_margin`]; brett19's point 5 on #22504)
        return Err(GrooveRefusal::Sliver { gap });
    }
    // butt plates too far apart at the root to be a groove weld (a plate moved 1 m away): past
    // W30's butt gap band; under it the gap is kept as modelled and filled (the plates' own gap,
    // not one asked)
    // the walls' root opening past what a groove weld can bridge: twice the thinner plate, at
    // most 20 mm, as (opening, limit); refused in the middle, told at a lofted groove's ends
    // below (#35749)
    let past_cap = |opening: f64| -> Option<(f64, f64)> {
        let (lf, ll, rf, rl) = (walls[0].first()?, walls[0].last()?, walls[1].first()?, walls[1].last()?);
        let thinner = (ends(lf).0.y - ends(ll).1.y).abs().min((ends(rf).0.y - ends(rl).1.y).abs());
        let limit = crate::weld_tolerance::butt_gap_past(thinner);
        (opening > limit + tol).then_some((opening, limit))
    };
    if butt
        && !joint.through
        && let Some((opening, limit)) = tapered::root_gap(walls).and_then(past_cap)
    {
        return Err(GrooveRefusal::RootOpeningPastLimit { opening, limit });
    }
    let crossed = butt && !joint.through && left_wall.last().zip(right_wall.last()).is_some_and(|(l, r)| (ends(l).1 - ends(r).1).x > zone);
    let fill = fill_from_root([left_wall, right_wall], depth_normal, options, joint.lowest).map_err(|refused| match refused {
        GrooveRefusal::Kernel(_) if crossed => {
            GrooveRefusal::Invalid("the plates run into each other at the groove's root: move them apart until they touch or leave a root gap")
        }
        refused => refused,
    })?;
    let mut fill = fill;
    let mut own: Vec<WeldNote> = Vec::new();
    // (a T's through part is welded on its outer face, whose holes lie clear of the weld)
    let mut holed = false;
    for pick in picks.iter().take(if joint.through { 1 } else { 2 }) {
        for &face in pick.faces {
            holed = holed || blind_holes(pick.part, face)?.is_some();
        }
    }
    if holed {
        let text = "a plate has a hole in the edge welded: the weld closes its mouth, and the hole behind it stays empty";
        own.push(WeldNote::plain(text));
    }
    if let Some(asked) = overlap {
        let corner = toes::groove_corner(left_wall, right_wall)?;
        own.extend(toes::run_out(&mut fill, picks, &corner, None, options.face, asked, &piece)?);
    }
    let offset = match (left_wall.first(), left_wall.last(), right_wall.first(), right_wall.last()) {
        (Some(lf), Some(ll), Some(rf), Some(rl)) if butt => {
            let ([lt, lr], [rt, rr]) = ([ends(lf).0, ends(ll).1], [ends(rf).0, ends(rl).1]);
            HighLow::of((rt - lt).y.abs(), [(lt - lr).y, (rt - rr).y], tol)
        }
        _ => None,
    };
    // a groove face that moves across the joint: the weld lies on it from end to end (Q215, Q223)
    let drifts = joint.drift.filter(|(_, _, drift)| *drift > zone);
    let (mut followed, mut drifting, mut flat) = (None, Vec::new(), false);
    // (as does a depth that changes along walls that do not)
    let deepens = !joint.depths.is_empty();
    if let Some((part, face, drift)) = drifts.or(deepens.then_some((joint.parts[0], picks[0].outer, 0.0))) {
        // (at a root gap asked, and with blended toes on a T, one section read in the middle up to [`DRIFT`])
        let whole = if let (Some(moved), None) = (&at_gap, drifts) {
            tapered::body(joint, along, &|_| moved.clone(), depth_normal, options, zone, None)
        } else if (gap_asked.is_some() || overlap.is_some()) && drift <= DRIFT && !deepens {
            Err(GrooveRefusal::GrooveFaceNotStraight { part, face })
        } else {
            let blend = overlap.map(|asked| (picks, asked));
            match Stations::of(picks, joint, along, zone) {
                Ok(Some(read)) => {
                    // each side moved half of what the gap there differs from the one asked
                    let apart = |walls: &[Vec<Seg2>; 2]| Some((gap_asked? - tapered::root_gap(walls)?) / 2.0);
                    let seat = at_gap.as_ref().filter(|_| joint.through).and_then(|moved| root_face_end(walls, moved));
                    let walls_at = |at: f64| {
                        let walls = read.walls_at(at);
                        // (as where it keeps one section: a T's stem moves alone, a corner's parts along their outer faces)
                        match gap_asked {
                            Some(gap) if joint.through => return drifting_stem_at_gap(walls, seat, gap, tol),
                            Some(gap) if !butt => return t_or_corner_at_gap(picks, joint, &walls, gap, &piece).unwrap_or(walls),
                            _ => {}
                        }
                        let Some(half) = apart(&walls) else { return walls };
                        let mut moved = [(-half, &walls[0]), (half, &walls[1])].map(|(by, w)| crate::weld_float::moved(w, Vec2::new(by, 0.0)));
                        shut_at_root(&mut moved, tol);
                        moved
                    };
                    // how far a toe lies from its plate's own
                    let off = |at: f64| {
                        let (was, now) = (read.walls_at(at), walls_at(at));
                        let toes = was.iter().zip(&now).filter_map(|(w, n)| span(ends(w.first()?).0, ends(n.first()?).0));
                        toes.fold(0.0, f64::max)
                    };
                    shifted = along.into_iter().map(off).fold(0.0, f64::max);
                    tapered::body(joint, along, &walls_at, depth_normal, options, zone, blend)
                }
                Ok(None) => Err(GrooveRefusal::GrooveFaceNotStraight { part, face }),
                Err(refused) => Err(refused),
            }
        };
        match whole {
            Ok(whole) => {
                if drift > DRIFT {
                    let [from, to] = whole.gaps.map(|gap| format!("{gap:.2}"));
                    let gaps = if from == to { String::new() } else { format!(" (root gap {from} to {to} mm)") };
                    own.push(follows(part, drift, &gaps));
                    if let Some(asked) = gap_asked.filter(|_| !joint.through) {
                        let text = format!(
                            "the root gap of {asked:.2} mm asked is kept from end to end: up to {shifted:.2} mm off each plate, or into it, at the joint's ends"
                        );
                        own.push(WeldNote::plain(text));
                    }
                }
                // an end opening past the cap still builds, as a saved design did, and says so (#35749)
                for (opening, limit) in whole.gaps.into_iter().filter(|_| butt).filter_map(past_cap) {
                    own.push(WeldNote::warning(format!(
                        "an end section opens {opening:.2} mm at the root, past the {limit:.2} mm a groove weld can bridge \
                         (AWS D1.1:2025 7.21.4.2: twice the thinner plate, at most 20 mm)"
                    )));
                }
                followed = Some(whole.body);
                (drifting, flat) = (whole.sections, whole.flat);
            }
            Err(refused) if drift > DRIFT || deepens => return Err(refused),
            // (a gap that closes at one end, say: one section, read in the middle)
            Err(_) => own.extend(laid_straight(part, drift, shifted)),
        }
    }
    let lofted = followed.is_some();
    let body = match followed {
        Some(body) => body,
        None => extrude_planar_regions(&frame, std::slice::from_ref(&fill.region), along[0], along[1])?,
    };
    let root = match (walls[0].first(), walls[0].last(), walls[1].first(), walls[1].last()) {
        (Some(lf), Some(ll), Some(rf), Some(rl)) if butt && !joint.through => {
            let [left, right] = [[lf, ll], [rf, rl]].map(|[first, last]| (ends(first).0 - ends(last).1).y.abs());
            Some(Root { toe: [ends(lf).0, ends(rf).0], at: [ends(ll).1, ends(rl).1], thickness: left.min(right), d: joint.d })
        }
        _ => None,
    };
    let back = drifts.is_none_or(|(_, _, drift)| drift <= DRIFT).then_some(along);
    let near = drifts.filter(|(_, _, drift)| !deepens && !strays(*drift, zone)).map(|_| along);
    if deepens || drifts.is_none() || near.is_some() {
        drifting.clear();
    } else if drifting.is_empty() {
        drifting.push((joint.start + (over.from + over.to) / 2.0, fill.region.clone()));
    }
    let run = along.map(|at| piece.at(Vec2::new(0.0, 0.0), at));
    Ok(GrooveWeld {
        prepared: if back.is_none() { None } else { prepared(picks, walls, [joint.through, butt], &piece) },
        body,
        frame,
        fill,
        zone,
        along: (!lofted).then_some(along),
        drifting,
        flat,
        near,
        back,
        run,
        own,
        root,
        offset,
    })
}

/// The preparation of a groove cut from both faces of its parts, whose picks from the `arrow` side and from the `other`
/// one name the groove faces that open there. `None` where a side keeps no one section along the joint, or a groove face
/// drifts along it by more than [`DRIFT`].
pub(crate) fn prepared_from_both(arrow: [&GroovePick<'_>; 2], other: [&GroovePick<'_>; 2]) -> Option<Prepared> {
    let side = |picks: [&GroovePick<'_>; 2]| {
        let zone = zone_tolerance().ok()?;
        let (picks, parts, through) = stem_first(picks).ok()?;
        let joint = cut(picks, parts, through, zone).ok()?;
        let [(s, walls)] = joint.stretches.as_slice() else { return None };
        if joint.drift.is_some_and(|(_, _, drift)| drift > DRIFT) {
            return None;
        }
        let piece = Piece { frame: &joint.frame, d: joint.d, along: [joint.start + s.from, joint.start + s.to], zone };
        prepared(picks, walls, [through, !through], &piece)
    };
    Some(side(arrow)?.and_other_side(&side(other)?))
}

/// The preparation of the groove whose `walls` are read in `piece` ([`Prepared::read`]).
fn prepared(picks: [&GroovePick<'_>; 2], walls: &[Vec<Seg2>; 2], through_and_butt: [bool; 2], piece: &Piece<'_>) -> Option<Prepared> {
    let down = point(piece.frame.y).map(|v| -v);
    Prepared::read(picks, walls, through_and_butt, &|p| piece.in_space(p), down, piece.zone * ALLOWANCE)
}

/// [`fill_of`] the left and the right one of `walls`; with `from_root` a depth is filled from the bottom
/// up ([`lowest`]).
pub(crate) fn fill_from_root(walls: [&[Seg2]; 2], depth_normal: Option<Vec2>, options: &FillOptions, from_root: bool) -> Result<ChannelFill> {
    let low = if from_root { lowest(walls, depth_normal, options, zone_tolerance()? * ALLOWANCE) } else { None };
    let Some(low) = low else {
        return fill_of(walls[0], walls[1], depth_normal, options);
    };
    let [left, right] = low.walls();
    let mut fill = fill_of(left, right, depth_normal, &low.options)?;
    fill.notes.extend(low.told);
    Ok(fill)
}

/// The lowest part of a groove deeper than the depth asked ([`lowest`]).
pub(crate) struct LowestFill {
    walls: [Vec<Seg2>; 2],
    /// How it is filled: whole, its face sharp at the walls.
    pub(crate) options: FillOptions,
    /// Blended toes asked, which it cannot have.
    pub(crate) told: Option<FillNote>,
}

impl LowestFill {
    /// Its walls, from the level it is filled to down to the root.
    pub(crate) fn walls(&self) -> [&[Seg2]; 2] {
        let [left, right] = &self.walls;
        [left, right]
    }
}

/// A partial penetration weld in a groove cut deeper than its depth: a welder cannot lay it over the
/// open groove, so its lowest part is filled that deep, from the root up, and the rest stays empty
/// (AlexanderMech, 22 Dec 2026). Measured from where the groove closes, or opens on the far side (the higher
/// wall end): along the frame's `y` between butt plates (`depth_normal`), at a T or a corner joint square to
/// the line between the toes, on a T across the stem (ISO 2553:2019 Table 6 No. 1.2). `None` where no depth
/// is asked or it reaches the parts' surface, and with a flat second face asked: a bead in a gap welded from
/// both sides, which lies at its own face and ends flat across the gap at its depth (AlexanderMech, 24 Dec 2026).
pub(crate) fn lowest(walls: [&[Seg2]; 2], depth_normal: Option<Vec2>, options: &FillOptions, tol: f64) -> Option<LowestFill> {
    use cad_geom::prelude::*;
    use cad_geom::profile::Similarity2;
    let depth = options.depth.filter(|_| !matches!(options.second_face, Some(Contour::Flat)))?;
    let [left, right] = walls;
    // no plates level with each other: the walls turned until their toes are, cut there and turned back
    let lean = if depth_normal.is_some() { 0.0 } else { (ends(right.first()?).0 - ends(left.first()?).0).angle() };
    let (level_out, back) = (Similarity2::new(1.0, -lean, Vec2::ZERO)?, Similarity2::new(1.0, lean, Vec2::ZERO)?);
    let turned = |wall: &[Seg2], by: &Similarity2| -> Vec<Seg2> { wall.iter().map(|s| s.similar(by)).collect() };
    let (left, right) = (turned(left, &level_out), turned(right, &level_out));
    let toe = ends(left.first()?).0.y.min(ends(right.first()?).0.y);
    let level = ends(left.last()?).1.y.max(ends(right.last()?).1.y) + depth;
    if level >= toe - tol {
        return None;
    }
    // no plate beside its face for blended toes to run out on
    let (face, told) = match options.face {
        Contour::ConvexBlended { height, overlap } => {
            (Contour::Convex { height }, Some(FillNote::SharpToes { side: FillSide::Face, overlap, asked: height, height }))
        }
        face => (face, None),
    };
    let walls = [turned(&below(&left, level, tol)?, &back), turned(&below(&right, level, tol)?, &back)];
    Some(LowestFill { walls, options: FillOptions { face, depth: None, ..*options }, told })
}

/// `wall`, running down from its toe, from where it last passes `level` to its end; `None` where it does
/// not come down to it.
fn below(wall: &[Seg2], level: f64, tol: f64) -> Option<Vec<Seg2>> {
    let mut kept: Vec<Seg2> = Vec::new();
    for &s in wall.iter().rev() {
        let (a, b) = ends(&s);
        if a.y <= level + tol {
            kept.push(s);
            if a.y >= level - tol {
                break;
            }
            continue;
        }
        if b.y < level - tol {
            kept.push(match s {
                Seg2::Line { .. } => Seg2::Line { a: lerp([(a.y, a), (b.y, b)], level), b },
                Seg2::Arc { center, radius, start, sweep } => {
                    let up = (level - center.y) / radius;
                    let at = up.det_atan2((1.0 - up * up).max(0.0).sqrt());
                    // the last of the two places on the circle at that level that lie on the arc
                    let turn = [at, std::f64::consts::PI - at]
                        .into_iter()
                        .map(|t| ((t - start) * sweep.signum()).rem_euclid(std::f64::consts::TAU))
                        .filter(|&t| t < sweep.abs())
                        .max_by(f64::total_cmp)?
                        .copysign(sweep);
                    Seg2::Arc { center, radius, start: start + turn, sweep: sweep - turn }
                }
                _ => return None,
            });
        }
        break;
    }
    kept.reverse();
    (!kept.is_empty()).then_some(kept)
}

/// `walls` of butt plates that touch at the root, each run on down the root faces that lie against each
/// other, which are read as no groove faces: at a root gap asked they are its two sides (B20-7). As
/// they are where the plates stand apart, or a root face does not go straight down to its plate's
/// underside (nothing under the root, or the other side of a groove cut from both faces).
///
/// # Errors
/// The errors of the kernel calls.
fn with_root_faces(picks: [&GroovePick<'_>; 2], walls: &[Vec<Seg2>; 2], piece: &Piece<'_>) -> Result<[Vec<Seg2>; 2]> {
    let tol = piece.zone * ALLOWANCE;
    let mut whole = walls.clone();
    let [Some(l), Some(r)] = [walls[0].last(), walls[1].last()] else { return Ok(whole) };
    if !near(ends(l).1, ends(r).1, tol) {
        return Ok(whole);
    }
    // (1 mm in from the groove, as [`build`] measures plates that touch)
    for ((pick, wall), aside) in picks.into_iter().zip(&mut whole).zip([-1.0, 1.0]) {
        let (Some(toe), Some(end)) = (wall.first().map(|s| ends(s).0), wall.last().map(|s| ends(s).1)) else { return Ok(walls.clone()) };
        let Some(thickness) = thickness_below(pick, Vec2::new(toe.x + aside, toe.y), piece)? else { return Ok(walls.clone()) };
        let under = Vec2::new(end.x, toe.y - thickness);
        let on = |p: Vec2| pick.part.nearest_face(piece.in_space(p).into()).is_some_and(|(d, _)| d <= tol);
        if (end - under).y <= tol || !on(under) {
            return Ok(walls.clone());
        }
        wall.push(Seg2::Line { a: end, b: under });
    }
    Ok(whole)
}

/// `walls` (left, right) of a joint round an axis, read in the plane `frame` through it, at the root gap `gap` asked, as
/// [`build`] has them between plates: root faces that touch are its sides, and each wall moves half the difference across. On a T
/// (`through`) the stem's, the left one, moves alone ([`stem_at_gap`]). `floor`: the axis, past which none runs.
///
/// # Errors
/// The errors of the kernel calls.
pub(crate) fn walls_at_gap(
    picks: [&GroovePick<'_>; 2],
    frame: &Plane,
    walls: &[Vec<Seg2>; 2],
    (gap, through, floor): (f64, bool, f64),
    zone: f64,
) -> Result<[Vec<Seg2>; 2]> {
    let tol = zone * ALLOWANCE;
    let section = Piece { frame, d: [0.0; 3], along: [0.0; 2], zone };
    let mut whole = if through { with_stem_root_face(picks[0], walls, &section)? } else { with_root_faces(picks, walls, &section)? };
    // (a solid bar's root face ends at the axis)
    for wall in &mut whole {
        if let Some(Seg2::Line { a, b }) = wall.last_mut()
            && a.y >= floor - tol
            && b.y < floor
        {
            b.y = floor;
            if near(*a, *b, tol) && wall.len() > 1 {
                wall.pop();
            }
        }
    }
    if through {
        return Ok(stem_at_gap(whole, gap, tol));
    }
    let [left, right] = &whole;
    let (Some(l), Some(r)) = (left.last(), right.last()) else { return Ok(whole) };
    let half = (gap - cad_geom::section_points::right_of(ends(l).1, ends(r).1)) / 2.0;
    let mut moved = [crate::weld_float::moved(left, Vec2::new(-half, 0.0)), crate::weld_float::moved(right, Vec2::new(half, 0.0))];
    shut_at_root(&mut moved, tol);
    Ok(moved)
}

/// The walls of a T, its stem's moved along the stem until it stands `gap` off the face it stands on, which stays. At a gap
/// of 0 a root face that comes to lie on that face is no side of the groove.
pub(crate) fn stem_at_gap([left, mut right]: [Vec<Seg2>; 2], gap: f64, tol: f64) -> [Vec<Seg2>; 2] {
    let (Some(end), Some(stop)) = (left.last().map(|s| ends(s).1), right.last().map(|s| ends(s).1)) else { return [left, right] };
    // (a gap is measured square to the face, which a leaning stem meets aslant)
    let lean = match right.last() {
        Some(Seg2::Line { a, b }) if cad_geom::section_points::height_between(*a, *b) > tol => {
            span(*a, *b).map_or(1.0, |long| long / cad_geom::section_points::height_between(*a, *b))
        }
        _ => 1.0,
    };
    let mut left = crate::weld_float::moved(&left, Vec2::new(cad_geom::section_points::right_of(end, stop) - gap * lean, 0.0));
    while let ([_, .., Seg2::Line { a: p, b: q }], Some(Seg2::Line { a, b })) = (left.as_slice(), right.last_mut()) {
        let (p, q, line) = (*p, *q, [(a.y, *a), (b.y, *b)]);
        let on = |at: Vec2| near(lerp(line, at.y), at, tol);
        if cad_geom::section_points::height_between(*a, *b) <= tol || near(p, *a, tol) || !on(p) || !on(q) {
            break;
        }
        *b = p;
        left.pop();
    }
    [left, right]
}

/// Where the root face that `moved` has and `walls`, the same T's as they are read, have not ends on the plate it stands on.
fn root_face_end(walls: &[Vec<Seg2>; 2], moved: &[Vec<Seg2>; 2]) -> Option<Vec2> {
    let end = moved[1].last().map(|s| ends(s).1);
    end.filter(|_| moved[0].len() > walls[0].len())
}

/// The walls of a T whose stem's groove face drifts, read at one place along it, at the root gap `gap` ([`stem_at_gap`]);
/// `seat`: where the stem's root face ends on the plate, the same all along it.
fn drifting_stem_at_gap([mut left, mut right]: [Vec<Seg2>; 2], seat: Option<Vec2>, gap: f64, tol: f64) -> [Vec<Seg2>; 2] {
    if let (Some(under), Some(root), Some(Seg2::Line { b, .. })) = (seat, left.last().map(|s| ends(s).1), right.last_mut()) {
        *b = under;
        left.push(Seg2::Line { a: root, b: under });
    }
    stem_at_gap([left, right], gap, tol)
}

/// `walls` of a T or a corner joint at the root gap `gap` asked; the parts stay where they are. A T's stem moves alone
/// ([`stem_at_gap`]). Of a corner's parts each moves along its own outer face, so that the bead's toes stay on them, and as
/// much of the way as that face runs across the gap: half each where both lean alike to it, all of it for a plate whose end
/// stands against the side of the other. Root faces that touch are the gap's sides, as between butt plates.
///
/// # Errors
/// The errors of the kernel calls.
fn t_or_corner_at_gap(picks: [&GroovePick<'_>; 2], joint: &Joint, walls: &[Vec<Seg2>; 2], gap: f64, piece: &Piece<'_>) -> Result<[Vec<Seg2>; 2]> {
    let tol = piece.zone * ALLOWANCE;
    // (one side of a groove cut from both faces ends at its root: the rest is the other side's)
    if joint.through {
        let mut whole = if joint.level { walls.clone() } else { with_stem_root_face(picks[0], walls, piece)? };
        // a plate that ends, or has a hole, under the stem's root face: the bead stops at the groove's root
        if let Some(&Seg2::Line { a, b }) = whole[1].last()
            && !(on_face_along(picks[1], picks[1].outer, b, piece)? && whole_under(picks[1], picks[1].outer, a, b, piece)?)
        {
            whole = walls.clone();
        }
        return Ok(stem_at_gap(whole, gap, tol));
    }
    let mut whole = walls.clone();
    let [Some(l), Some(r)] = [walls[0].last(), walls[1].last()] else { return Ok(whole) };
    let (from, to) = (ends(l).1, ends(r).1);
    let dot = |u: [f64; 3], v: [f64; 3]| affine::distance_along([0.0; 3], u, v);
    // along each outer face, from the left part to the right one
    let mut ways = [[0.0; 3]; 2];
    for ((pick, part), way) in picks.into_iter().zip(joint.parts).zip(&mut ways) {
        let out = piece.in_frame_direction(side_normal(pick, part)?.value);
        *way = [out.y, -out.x, 0.0];
    }
    let on = affine::parallelogram_point([0.0; 3], ways[0], ways[1], 1.0, 1.0);
    // across the gap: from root to root, or square to the root faces that touch, or alike to both parts
    let between = cad_geom::section_points::step_to(from, to);
    let touch = near(from, to, tol);
    let faces = if touch && !joint.level { touching_root_faces(picks, walls, from, piece)? } else { None };
    let across = if !touch {
        between
    } else if let Some((normal, under)) = faces {
        whole.iter_mut().for_each(|wall| wall.push(Seg2::Line { a: from, b: under }));
        normal
    } else {
        on
    };
    let Some(n) = affine::unit_axis_direction(across, tol) else { return Ok(whole) };
    let n = if dot(n, on) < 0.0 { n.map(|v| -v) } else { n };
    let [a, b] = ways.map(|way| dot(way, n));
    let by = (gap - dot(between, n)) / (a * a + b * b);
    let mut moved = whole;
    for ((wall, way), by) in moved.iter_mut().zip(ways).zip([-by * a, by * b]) {
        *wall = crate::weld_float::moved(wall, Vec2::new(way[0] * by, way[1] * by));
    }
    shut_at_root(&mut moved, tol);
    Ok(moved)
}

/// The root faces of a corner joint's parts that lie against each other from the groove's `root` on: the left one's normal and
/// where the shorter of them ends, both in the frame. `None` where the parts touch along the root only.
///
/// # Errors
/// The errors of the kernel calls.
fn touching_root_faces(picks: [&GroovePick<'_>; 2], walls: &[Vec<Seg2>; 2], root: Vec2, piece: &Piece<'_>) -> Result<Option<([f64; 3], Vec2)>> {
    let tol = piece.zone * ALLOWANCE;
    let dot = |u: [f64; 3], v: [f64; 3]| affine::distance_along([0.0; 3], u, v);
    let from_root = |p: Vec2| cad_geom::section_points::step_to(root, p);
    let mut at_root: [Vec<(usize, [f64; 3])>; 2] = [Vec::new(), Vec::new()];
    for (pick, found) in picks.into_iter().zip(&mut at_root) {
        for face in 0..pick.part.face_count() {
            let other = face != pick.outer && !pick.faces.contains(&face) && pick.part.planar_face(face).is_some();
            if other
                && on_face(pick, face, piece.in_space(root), tol)?
                && let Some(n) = pick.part.face_plane_normal(face)?
            {
                let n = piece.in_frame_direction(n.value);
                found.push((face, [n.x, n.y, 0.0]));
            }
        }
    }
    let [left, right] = &at_root;
    for &(f, n) in left {
        for &(g, _) in right.iter().filter(|(_, m)| dot(n, *m) + 1.0 <= tol) {
            // down along both, away from the groove's toes
            let toes: f64 = walls.iter().filter_map(|w| w.first()).map(|s| dot([n[1], -n[0], 0.0], from_root(ends(s).0))).sum();
            let down = if toes > 0.0 { [-n[1], n[0], 0.0] } else { [n[1], -n[0], 0.0] };
            let reach = |pick: &GroovePick<'_>, face: usize| {
                let edges = pick.part.edge_faces_and_points();
                let own = edges.iter().filter(|(of, _)| of.contains(&(face as u32))).flat_map(|(_, points)| points.iter().copied());
                own.map(|p| dot(down, from_root(piece.in_frame(point(p))))).fold(0.0, f64::max)
            };
            let long = reach(picks[0], f).min(reach(picks[1], g));
            let under = Vec2::new(root.x + down[0] * long, root.y + down[1] * long);
            if long <= tol {
                continue;
            }
            let mut whole = true;
            for (pick, face) in picks.into_iter().zip([f, g]) {
                whole = whole && on_face_along(pick, face, under, piece)? && whole_under(pick, face, root, under, piece)?;
            }
            if whole {
                return Ok(Some((n, under)));
            }
        }
    }
    Ok(None)
}

/// [`with_root_faces`] for `walls` of a stem and of the face it stands on: the stem's runs on down its root face where that
/// lies on the face, and the face's as far.
fn with_stem_root_face(stem: &GroovePick<'_>, walls: &[Vec<Seg2>; 2], piece: &Piece<'_>) -> Result<[Vec<Seg2>; 2]> {
    let tol = piece.zone * ALLOWANCE;
    let mut whole = walls.clone();
    let [left, right] = &mut whole;
    if let (Some(toe), Some(end)) = (left.first().map(|s| ends(s).0), left.last().map(|s| ends(s).1))
        && let Some(Seg2::Line { a, b }) = right.first_mut()
        && cad_geom::section_points::height_between(*a, *b) > tol
        && near(lerp([(a.y, *a), (b.y, *b)], end.y), end, tol)
        && let Some(thickness) = thickness_below(stem, Vec2::new(toe.x - 1.0, toe.y), piece)?
    {
        // (a leaning stem's thickness is read further up, clear of its slanting end)
        let aside = 1.0 + thickness * cad_geom::section_points::aside_per_height(*a, *b);
        let further = if aside > 1.0 + tol { thickness_below(stem, Vec2::new(toe.x - aside, toe.y), piece)? } else { None };
        let thickness = further.unwrap_or(thickness);
        let under = lerp([(a.y, *a), (b.y, *b)], toe.y - thickness);
        if cad_geom::section_points::drop_to(end, under) > tol && stem.part.nearest_face(piece.in_space(under).into()).is_some_and(|(d, _)| d <= tol)
        {
            // (a hole in the plate under the root ends its wall already)
            if cad_geom::section_points::height_between(*b, end) <= tol {
                *b = under;
            }
            left.push(Seg2::Line { a: end, b: under });
        }
    }
    Ok(whole)
}

/// The root faces of `walls` brought together by a root gap of 0 asked, left out: the groove is shut above
/// them. Square ends stay as they are: no groove is left between them.
fn shut_at_root(walls: &mut [Vec<Seg2>; 2], tol: f64) {
    let [left, right] = walls;
    if left.first().zip(right.first()).is_none_or(|(l, r)| (ends(l).0 - ends(r).0).x.abs() <= tol) {
        return;
    }
    while let ([_, .., Seg2::Line { a, b }], [_, .., Seg2::Line { a: p, b: q }]) = (left.as_slice(), right.as_slice())
        && near(*a, *p, tol)
        && near(*b, *q, tol)
    {
        left.pop();
        right.pop();
    }
}

/// The section of a run on a groove's back, under undersides level at `y`, from `lo` to `hi`: the flat
/// strip [`MARK_HEIGHT`] high, or with `height` a convex bead that high. `None` for one higher than half a
/// circle.
pub(crate) fn run_section([lo, hi]: [f64; 2], y: f64, height: Option<f64>) -> Option<Region2> {
    let at = |x: f64, down: f64| Vec2::new(x, y - down);
    let outer = match height {
        None => Loop2::polygon(&[at(lo, MARK_HEIGHT), at(hi, MARK_HEIGHT), at(hi, 0.0), at(lo, 0.0)]),
        Some(h) if h <= (hi - lo) / 2.0 => {
            let arc = crate::weld_mitre::arc3([lo, y], [(lo + hi) / 2.0, y - h], [hi, y]);
            Loop2 { segs: vec![arc, Seg2::Line { a: at(hi, 0.0), b: at(lo, 0.0) }] }
        }
        Some(_) => return None,
    };
    Some(Region2 { outer, holes: Vec::new() })
}

/// The channel between `left` and `right` filled as `options` asks ([`fill_channel`]), its
/// refusal in weld words.
fn fill_of(left: &[Seg2], right: &[Seg2], depth_normal: Option<Vec2>, options: &FillOptions) -> Result<ChannelFill> {
    let [left, right] = roots_met(left, right)?;
    match fill_channel(&left, &right, depth_normal, options)? {
        Ok(fill) => Ok(fill),
        Err(refusal) => Err(GrooveRefusal::Fill { why: refusal.why, fit: refusal.fit }),
    }
}

/// Both walls with their roots at one point where they meet within what two reads of it may differ
/// ([`ALLOWANCE`]). The fill took a millionth of a millimetre between the roots of a hopper's corner, off
/// rounded numbers in its sketches, for an opening and closed it with an edge too short to extrude (B33-6).
fn roots_met(left: &[Seg2], right: &[Seg2]) -> Result<[Vec<Seg2>; 2]> {
    let tol = zone_tolerance()? * ALLOWANCE;
    let (mut left, mut right) = (left.to_vec(), right.to_vec());
    if let (Some(l), Some(r)) = (left.last_mut(), right.last_mut()) {
        let (p, q) = (ends(l).1, ends(r).1);
        if near(p, q, tol) {
            if let Seg2::Line { b: root, .. } = l {
                *root = q;
            } else if let Seg2::Line { b: root, .. } = r {
                *root = p;
            }
        }
    }
    Ok([left, right])
}

/// The step between butt plates whose square ends touch with no gap (T202): each wall one line
/// once lines that carry straight on are one ([`merged`]), all four of their ends on one line
/// square to the plates (within `tol` of the left toe along the frame's `x`). The right toe's
/// level less the left one's; `None` for walls of another shape, and for ends on one line that do
/// not overlap or touch within `tol` along it (CodeRabbit on #24129: they are apart, not a step).
/// shortcut: square ends square to the plates only; ends cut at an angle get the fill's refusal
/// until asked for.
fn step(left: &[Seg2], right: &[Seg2], tol: f64) -> Option<f64> {
    let (l, r) = (merged(left, tol)?, merged(right, tol)?);
    let ([Seg2::Line { a, b }], [Seg2::Line { a: p, b: q }]) = (l.as_slice(), r.as_slice()) else {
        return None;
    };
    let touch = a.y.min(b.y).max(p.y.min(q.y)) <= a.y.max(b.y).min(p.y.max(q.y)) + tol;
    ([*b, *p, *q].iter().all(|v| (*v - *a).x.abs() <= tol) && touch).then_some((*p - *a).y)
}

/// How far (mm, past `zone`) the square ends of two butt plates run into each other: each wall one
/// line square to the plates, the right one on the left plate's side of the left one. `None` for
/// any other walls.
fn lap(left: &[Seg2], right: &[Seg2], zone: f64) -> Option<f64> {
    let depth = (ends(left.first()?).0 - ends(right.first()?).0).x;
    let onto = crate::weld_float::moved(right, Vec2::new(depth, 0.0));
    (depth > zone && step(left, &onto, zone * ALLOWANCE).is_some()).then_some(depth)
}

/// How thick `pick`'s part is under the point `at` of its outer face (in the frame's plane): how far
/// apart the first two faces a ray down along `-y` from 1 mm above meets are, the first its outer
/// face. `None` where the ray does not meet the outer face first, or meets no second face.
fn thickness_below(pick: &GroovePick<'_>, at: Vec2, piece: &Piece<'_>) -> Result<Option<f64>> {
    Ok(underside_below(pick, at, piece)?.map(|(thickness, ..)| thickness))
}

/// [`thickness_below`], with the face the second hit is on and the point it is at.
fn underside_below(pick: &GroovePick<'_>, at: Vec2, piece: &Piece<'_>) -> Result<Option<(f64, usize, [f64; 3])>> {
    let down = point(piece.frame.y).map(|v| -v);
    let hits = pick.part.face_hits_by_ray(piece.in_space(Vec2::new(at.x, at.y + 1.0)), down)?;
    Ok(match hits.as_slice() {
        [top, under, ..] if top.face == pick.outer => Some((under.distance - top.distance, under.face, under.point)),
        _ => None,
    })
}

/// How thick `pick`'s part is `into` along the frame's `x` from its groove's `toe`, and the level its underside
/// there has at the root, at `x`: that of a plate a little off flat ([`off_flat`]) leans on the way from the one
/// to the other. `None` as [`thickness_below`].
fn underside_at_root(pick: &GroovePick<'_>, toe: Vec2, into: f64, x: f64, piece: &Piece<'_>) -> Result<Option<(f64, f64)>> {
    let Some((thickness, face, under)) = underside_below(pick, Vec2::new(toe.x + into, toe.y), piece)? else {
        return Ok(None);
    };
    let down = point(piece.frame.y).map(|v| -v);
    let flat = pick.part.face_plane_normal(face)?.filter(|n| solidcraft_kernel::angle_between_deg(n.value, down) <= off_flat::silent(None));
    let above = piece.in_space(Vec2::new(x, toe.y));
    let depth = flat.and_then(|n| solidcraft_kernel::lines::line_plane_crossing(above, down, under, n.value));
    Ok(Some((thickness, toe.y - depth.unwrap_or(thickness))))
}

/// Butt plates of one thickness standing off each other on the arrow side: linear misalignment (ISO
/// 6520-1 no. 507; T202). How much of it is told is the weld tolerance's
/// ([`crate::weld_tolerance`], a butt's misalignment), which the weld's build applies.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HighLow {
    /// How far apart the outer faces are (mm).
    pub by: f64,
    /// The plates' thickness (mm).
    pub thickness: f64,
    /// Whether they are walls of a tube or a hollow section, welded round it (ISO 6520-1 no. 5072).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tube: bool,
}

impl HighLow {
    /// Plates `by` apart, `thickness` thick (left, right); none level within `tol`. Only plates of one
    /// thickness: ISO 5817 measures from the centrelines "unless otherwise specified", and a model of
    /// plates of different thickness specifies where they sit. shortcut: a wall picked short of its
    /// plate's far side reads a thinner plate; read the plate's far face if that comes up.
    fn of(by: f64, [l, r]: [f64; 2], tol: f64) -> Option<Self> {
        ((l - r).abs() <= tol && by > tol).then(|| Self { by, thickness: l.min(r), tube: false })
    }

    /// The same between walls of hollow sections end to end.
    pub(crate) fn round(self) -> Self {
        Self { tube: true, ..self }
    }

    /// Whether the offset and thickness are finite and positive, so they can safely select and
    /// compare against a tolerance band.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.by.is_finite() && self.by > 0.0 && self.thickness.is_finite() && self.thickness > 0.0
    }
}

/// Reads an optional [`HighLow`] from a saved notice, refusing non-finite or non-positive sizes so a
/// malformed cache entry costs only its own weld a rebuild.
fn read_high_low<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<Option<HighLow>, D::Error> {
    let read = <Option<HighLow> as serde::Deserialize>::deserialize(from)?;
    if let Some(hl) = read
        && !hl.is_valid()
    {
        return Err(serde::de::Error::custom("high_low offset and thickness must be finite and positive"));
    }
    Ok(read)
}

/// How far above the root's level `pick`'s part has a flat underside beside `root`, `side` along the
/// frame's `x` (negative for the left part, positive for the right), so that the default mark lies on
/// it there: the first face a ray up along `y` from [`MARK_HEIGHT`] below meets is a plane facing `-y`
/// at the root's level (0), or off level by no more than a butt joint's weld tolerance ([`off_flat`]).
/// `None` for no such underside. shortcut: one point on each side, in the piece's middle; the mark's
/// space all over is [`clear_under`]'s.
fn flat_under(pick: &GroovePick<'_>, root: Vec2, side: f64, piece: &Piece<'_>) -> Result<Option<f64>> {
    let tol = piece.zone * ALLOWANCE;
    let y = point(piece.frame.y);
    let at = Vec2::new(root.x + side, root.y);
    let hits = pick.part.face_hits_by_ray(piece.in_space(Vec2::new(at.x, at.y - MARK_HEIGHT)), y)?;
    let Some(hit) = hits.first() else {
        return Ok(None);
    };
    let rise = hit.distance - MARK_HEIGHT;
    let Some(n) = pick.part.face_plane_normal(hit.face)? else { return Ok(None) };
    let [ax, ay, az] = piece.in_space(at);
    if let Some(l) = pick.part.face_square_level(hit.face, piece.frame.y, Vec3::new(ax, ay, az))? {
        let down = affine::distance_along([0.0; 3], y, n.value) < 0.0;
        return Ok((down && rise.abs() <= tol && l.level.abs() <= tol.max(l.tolerance)).then_some(0.0));
    }
    // (up to half a mark's width beside the root such an underside is off by less than a bead's accuracy)
    let lean = solidcraft_kernel::angle_between_deg(n.value, y.map(|v| -v));
    Ok((lean <= off_flat::silent(None) && rise.abs() <= crate::weld_tolerance::ACCURACY).then_some(rise))
}

/// A joint (or a stretch of one) with no groove modelled ([`GrooveRefusal::NoGroove`]).
#[derive(Debug, Clone, PartialEq)]
pub struct NoGroove {
    /// The joint's frame: the seams lie in its plane.
    pub frame: Plane,
    /// Where the joint (or the stretch) starts and ends along the frame's normal, from its
    /// origin (mm).
    pub along: [f64; 2],
    /// The seam on the arrow side (the outer faces' side).
    pub arrow: Seam,
    /// The seam on the other side, under the groove's root: only where both parts' undersides
    /// there are flat at the root's level, square to the frame's `y`, beside it as far as the
    /// default mark reaches (brett19's point 1 on #22504), and the default mark's space is clear
    /// of both parts over its whole width and length (CodeRabbit on #22504). `None` where it is
    /// not (a thicker plate, an upright plate's side or a rib below the root), so no mark goes
    /// into a part.
    pub other: Option<Seam>,
    /// The radius of the sides at the arrow side's seam where they are round (a rolled shell's), negative
    /// for two bores: the mark lies on them.
    pub round: Option<f64>,
    /// What the weld tool tells the user.
    pub notes: Vec<WeldNote>,
    /// The plates standing off each other (T202).
    pub offset: Option<HighLow>,
}

/// Where the seam runs on one welded side of a joint with no groove: along the joint through
/// `at`, from [`NoGroove::along`]'s start to its end.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seam {
    /// The seam's point in the frame's plane (along its `x` and `y`).
    pub at: Vec2,
    /// The outward normal of that side's surface in the frame's plane: the frame's `y`, or its
    /// opposite on the other side.
    pub normal: Vec2,
    /// The plate's thickness there, from this side's surface to the other's (mm).
    pub thickness: f64,
    /// How far the other plate's surface beside the seam stands above this one's, along the normal
    /// (mm; negative below): butt plates whose square ends touch with a step between them (T202).
    /// 0 on the other side's seam.
    pub step: f64,
}

/// The mark's default height above the surface (mm, Q98).
pub const MARK_HEIGHT: f64 = 0.2;

impl Seam {
    /// The mark's default width (Q98): the plate's thickness, but 5 mm on plates thicker than
    /// 10 mm.
    #[must_use]
    pub fn mark_width(&self) -> f64 {
        if self.thickness > 10.0 { 5.0 } else { self.thickness }
    }
}

impl NoGroove {
    /// The flat mark on `seam`: a strip `width` wide, centred on the seam, standing `height`
    /// off the surface, along the whole joint (or stretch). Defaults: [`Seam::mark_width`],
    /// [`MARK_HEIGHT`]. Over a step ([`Seam::step`], on either side) it lies on each plate's
    /// own surface, climbing the step at 45° from the higher plate's edge, and runs on over the
    /// lower plate `width / 2` from the step, or past the slope's foot by `height` (Q214).
    ///
    /// # Errors
    /// [`GrooveRefusal::Invalid`] for a width or height that is not finite and positive; the
    /// errors of the kernel call.
    pub fn mark(&self, seam: &Seam, width: f64, height: f64) -> Result<Body> {
        if !(width.is_finite() && width > 0.0 && height.is_finite() && height > 0.0) {
            return Err(GrooveRefusal::Invalid("a mark's width and height must be finite and positive"));
        }
        // the seam's normal is the frame's y or its opposite: the strip is square to the frame,
        // worked out with the normal up (the other side's mirrored across the frame's x below)
        let up = if seam.normal.y > 0.0 { 1.0 } else { -1.0 };
        let (x, y, s) = (seam.at.x, seam.at.y * up, seam.step);
        let (lo, hi) = (y, y + height);
        let mut corners = if s.abs() > 0.0 {
            let (half, low) = (width / 2.0, (width / 2.0).max(s.abs() + height));
            let (left, right) = if s < 0.0 { (half, low) } else { (low, half) };
            let r = y + s;
            // the slope's top: from the higher plate's edge, height up, down to the lower plate
            let slope = if s < 0.0 {
                [Vec2::new(x - s, r + height), Vec2::new(x, y + height)]
            } else {
                [Vec2::new(x, r + height), Vec2::new(x - s, y + height)]
            };
            vec![
                Vec2::new(x - left, y),
                Vec2::new(x, y),
                Vec2::new(x, r),
                Vec2::new(x + right, r),
                Vec2::new(x + right, r + height),
                slope[0],
                slope[1],
                Vec2::new(x - left, y + height),
            ]
        } else {
            vec![Vec2::new(x - width / 2.0, lo), Vec2::new(x + width / 2.0, lo), Vec2::new(x + width / 2.0, hi), Vec2::new(x - width / 2.0, hi)]
        };
        if up < 0.0 {
            // mirrored back, its corners turned to run anticlockwise again
            corners = corners.into_iter().rev().map(|p| Vec2::new(p.x, -p.y)).collect();
        }
        // shortcut: over a step between round sides the mark stays flat; upgrade when one is asked for
        let round = self.round.filter(|r| up > 0.0 && s.abs() <= 0.0 && r.abs() > width.max(height));
        let outer = round.map_or_else(|| Loop2::polygon(&corners), |radius| mark_on_round(seam.at, radius, width, height));
        let region = Region2 { outer, holes: Vec::new() };
        Ok(extrude_planar_regions(&self.frame, &[region], self.along[0], self.along[1])?)
    }
}

/// The outline of a mark `width` wide and `height` high on a round side through the seam at `at`, `radius` as
/// [`seam_radius`] gives it: between the side and an arc round the same axis.
fn mark_on_round(at: Vec2, radius: f64, width: f64, height: f64) -> Loop2 {
    let center = Vec2::new(at.x, at.y - radius);
    let half = (width / 2.0 / radius.abs()).det_asin();
    // from left to right along the side, then back over the top
    let (middle, turn) = if radius > 0.0 { (std::f64::consts::FRAC_PI_2, -half) } else { (-std::f64::consts::FRAC_PI_2, half) };
    let arc = |radius: f64, turn: f64| Seg2::Arc { center, radius: radius.abs(), start: middle - turn, sweep: 2.0 * turn };
    let (low, high) = (arc(radius, turn), arc(radius + height, -turn));
    let ((a, b), (c, d)) = (ends(&low), ends(&high));
    Loop2 { segs: vec![low, Seg2::Line { a: b, b: c }, high, Seg2::Line { a: d, b: a }] }
}

/// How far apart two walls are where they are the same number of lines and arcs of the same
/// kinds, in order, once lines that carry straight on are one ([`merged`]: a wall face split into
/// coplanar faces, CodeRabbit on #22504): the largest distance between their ends (and between
/// arcs' centres, and their radii's difference; brett19's point 6 on #22504). Two arcs must also
/// turn the same way: with their ends, centres and radii together, arcs that turn opposite ways
/// are the two halves of one circle around a hole, not one wall (CodeRabbit on #22504). `None`
/// for walls of other shapes. shortcut: ends, not the walls' full distance, and only walls read
/// with the same pieces; enough to tell walls that coincide or nearly do.
pub(crate) fn apart(left: &[Seg2], right: &[Seg2], tol: f64) -> Option<f64> {
    let (left, right) = (merged(left, tol)?, merged(right, tol)?);
    if left.len() != right.len() {
        return None;
    }
    let mut gap: f64 = 0.0;
    for (a, b) in left.iter().zip(&right) {
        let ((a0, a1), (b0, b1)) = (ends(a), ends(b));
        gap = gap.max(span(a0, b0)?).max(span(a1, b1)?);
        match (a, b) {
            (Seg2::Line { .. }, Seg2::Line { .. }) => {}
            (Seg2::Arc { center: c, radius: r, sweep: s, .. }, Seg2::Arc { center: k, radius: q, sweep: t, .. }) => {
                if (*s > 0.0) != (*t > 0.0) {
                    return None;
                }
                gap = gap.max(span(*c, *k)?).max((r - q).abs());
            }
            _ => return None,
        }
    }
    Some(gap)
}

/// `wall` with each line that carries straight on from the one before joined to it: where their
/// shared end lies within `tol` of the line from the first's start to the second's end
/// ([`affine::segment_distance`]). A wall that turns there keeps both. `None` for a point that is
/// no number.
fn merged(wall: &[Seg2], tol: f64) -> Option<Vec<Seg2>> {
    let mut out: Vec<Seg2> = Vec::new();
    for &s in wall {
        if let (Some(Seg2::Line { a, b }), Seg2::Line { b: q, .. }) = (out.last_mut(), s)
            && affine::segment_distance(&Seg2::Line { a: *a, b: q }, *b)? <= tol
        {
            *b = q;
            continue;
        }
        out.push(s);
    }
    Some(out)
}

/// The first edge a groove face of `pick` (in the order of `faces`) shares with its outer face.
fn toe_edge(pick: &GroovePick<'_>, faces: &[usize]) -> Result<Option<usize>> {
    let outer = pick.part.rim_edges(&[pick.outer])?;
    for &f in faces {
        if let Some(&e) = pick.part.rim_edges(&[f])?.iter().find(|e| outer.contains(e)) {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

fn point(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// The middle of edge `edge` of `part` ([`solidcraft_kernel::edge_middle`]).
fn edge_middle(part: &Body, edge: usize) -> Result<[f64; 3]> {
    match solidcraft_kernel::edge_middle(part, edge)? {
        Some(p) => Ok(point(p)),
        None => Err(GrooveRefusal::Invalid("an edge whose middle the kernel cannot find")),
    }
}

/// The kernel's zone tolerance ([`profiles::zone_tolerance`]).
pub(crate) fn zone_tolerance() -> Result<f64> {
    profiles::zone_tolerance().map_err(|e| GrooveRefusal::Kernel(KernelError::Failed(format!("zone tolerance: {e}"))))
}

/// Whether two stretches' walls are the same lines and arcs.
pub(crate) fn same_walls(a: &[Vec<Seg2>; 2], b: &[Vec<Seg2>; 2], tol: f64) -> bool {
    a.iter().zip(b).all(|(p, q)| p.len() == q.len() && p.iter().zip(q).all(|(s, t)| same(s, t, tol)))
}

/// A [`GrooveRefusal::SectionChanges`] in weld words.
fn stretches_text(stretches: &[Stretch]) -> String {
    if stretches.is_empty() {
        return "the groove keeps one section over no stretch of the joint".to_owned();
    }
    // (rounded into the stretch, so that the numbers typed as From/To lie in it)
    let within = |s: &Stretch| format!("{:.2} to {:.2} mm", (s.from * 100.0 - 1e-6).ceil().abs() / 100.0, (s.to * 100.0 + 1e-6).floor() / 100.0);
    let list: Vec<String> = stretches.iter().map(within).collect();
    // what parts two stretches: a notch through a wall, say (W96); not a step, where they meet
    let between: Vec<String> = stretches
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] if b.from - a.to > 0.01 => Some(format!("{:.2} to {:.2} mm", a.to, b.from)),
            _ => None,
        })
        .collect();
    let broken = if between.is_empty() {
        String::new()
    } else {
        format!(" (a groove wall is interrupted, by a notch say, or changes from {})", between.join(", "))
    };
    format!("the groove does not keep one section all along the joint{broken}: weld {} along it on their own", list.join(", "))
}

/// What the weld tool tells the user about a groove weld that built ([`GrooveWeld::notes`]).
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WeldNote {
    /// The note in weld words, sizes in mm.
    pub text: String,
    /// Past what ISO 5817 permits at any quality level (a concave face below a plate's surface all along
    /// the weld: on the weld face an incompletely filled groove, on the root side root concavity, see
    /// [`weld_note`]): the weld's grade is a fault ([`crate::weld_grade::Grade::Fault`]).
    pub warning: bool,
    /// Butt plates or hollow-section walls standing off each other (linear misalignment, ISO 6520-1 no. 507):
    /// carried alongside `text` so grading uses the unrounded model numbers instead of reading them back from `text`.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "read_high_low")]
    pub high_low: Option<HighLow>,
}

impl WeldNote {
    /// A groove note in words alone, with no warning or structured deviation numbers.
    #[must_use]
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }

    /// A groove note that is a fault at any quality level ([`Self::warning`]).
    #[must_use]
    pub fn warning(text: impl Into<String>) -> Self {
        Self { text: text.into(), warning: true, ..Self::default() }
    }

    /// A linear-misalignment groove note carrying the measured offset and thickness beside `text`.
    #[must_use]
    pub fn high_low(text: impl Into<String>, high_low: HighLow) -> Self {
        Self { text: text.into(), high_low: Some(high_low), ..Self::default() }
    }
}

impl GrooveWeld {
    /// The fill's notes in weld words ([`FillNote`] says them in the kernel's).
    #[must_use]
    pub fn notes(&self) -> Vec<WeldNote> {
        self.fill.notes.iter().map(|note| weld_note(note, self.zone)).chain(self.own.iter().cloned()).collect()
    }

    /// The flat backing run on the back of the groove between the butt plates `picks`, along the bead:
    /// the seam's flat mark ([`Seam::mark_width`] of the thinner plate wide, [`MARK_HEIGHT`] high),
    /// centred on the gap at the root and never narrower than it. Between undersides at two levels it
    /// slopes from root to root; where one plate runs on below the root it stops at that plate's side.
    /// With `shut` the plates touch at the root, where the walls may end on root faces lying against each
    /// other: the undersides are read from the plates' thickness beside the groove. `None` where there
    /// is no flat underside beside the root, a plate stands in its way, or the groove drifts past [`DRIFT`].
    /// `height`: a convex run that high in place of the flat one, under level undersides; `None` too where
    /// it is higher than half a circle.
    ///
    /// # Errors
    /// The errors of the kernel calls.
    pub(crate) fn back_run(&self, picks: [&GroovePick<'_>; 2], shut: bool, height: Option<f64>) -> Result<Option<Body>> {
        let (Some(root), Some(along)) = (self.root, self.back) else { return Ok(None) };
        let piece = Piece { frame: &self.frame, d: root.d, along, zone: self.zone };
        let (tol, gap) = (self.zone * ALLOWANCE, slab_gap(&piece));
        let ([mut l, mut r], mut thickness) = (root.at, root.thickness);
        if shut {
            // (1 mm in from the groove, as [`build`] measures plates that touch)
            let [a, b] = root.toe;
            let (Some((left, left_level)), Some((right, right_level))) =
                (underside_at_root(picks[0], a, -1.0, l.x, &piece)?, underside_at_root(picks[1], b, 1.0, r.x, &piece)?)
            else {
                return Ok(None);
            };
            // (the higher underside: a thicker plate runs on below it)
            let under = left_level.max(right_level);
            (l.y, r.y, thickness) = (under, under, left.min(right));
        }
        let half = Seam { at: l, normal: Vec2::new(0.0, -1.0), thickness, step: 0.0 }.mark_width() / 2.0;
        let middle = ((l + r) / 2.0).x;
        let (lo, hi) = ((middle - half).min(l.x), (middle + half).max(r.x));
        let under = |pick, root, side: f64| if side.abs() <= tol { Ok(Some(0.0)) } else { flat_under(pick, root, side, &piece) };
        let rises = [under(picks[0], l, lo - l.x)?, under(picks[1], r, hi - r.x)?];
        let [left, right] = rises.map(|rise| rise.is_some());
        // how far each plate's underside stands off its root's level at the run's end (plates a little off flat)
        let [rise_left, rise_right] = rises.map(|rise| rise.unwrap_or(0.0));
        let level = (l - r).y.abs() <= tol;
        let bent = !level || rise_left.abs().max(rise_right.abs()) > tol;
        let (beside, apart) = (left || right, (r - l).x > tol);
        if !beside || (!level && !apart) {
            return Ok(None);
        }
        let (lo, hi) = (if left { lo } else { l.x }, if right { hi } else { r.x });
        // the strip from `top` below the undersides to its height, its ends moved in by `inset`
        let strip = |top: f64, inset: [f64; 2]| {
            let (a, b) = (lo + inset[0], hi - inset[1]);
            let mut line = vec![Vec2::new(a, l.y + rise_left)];
            // (roots that touch are one point: a line of no length is refused, and the whole weld with it)
            let roots = [Some(l), apart.then_some(r)];
            line.extend(roots.into_iter().flatten().filter(|p| bent && p.x > a + tol && p.x < b - tol));
            line.push(Vec2::new(b, r.y + rise_right));
            let below = |p: &Vec2, by: f64| Vec2::new(p.x, p.y - by);
            let corners: Vec<Vec2> = line.iter().map(|p| below(p, MARK_HEIGHT)).chain(line.iter().rev().map(|p| below(p, top))).collect();
            Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }
        };
        // its space clear of both plates, a hair off the faces it lies on ([`slab`])
        let off = |flat: bool| if flat { 0.0 } else { gap };
        let probe = extrude_planar_regions(&self.frame, &[strip(gap, [off(left), off(right)])], along[0] + gap, along[1] - gap)?;
        for pick in picks {
            if boolean(&probe, pick.part, BoolOp::Intersect)?.is_some() {
                return Ok(None);
            }
        }
        let section = match height {
            Some(_) if !level => None,
            Some(_) => run_section([lo, hi], l.y, height),
            None => Some(strip(0.0, [0.0; 2])),
        };
        let Some(section) = section else { return Ok(None) };
        Ok(Some(extrude_planar_regions(&self.frame, &[section], along[0], along[1])?))
    }

    /// The body as a prism: the fill's region in the frame and where it runs along the frame's
    /// normal (from, to), when it is that region extruded straight.
    #[must_use]
    pub fn prism(&self) -> Option<(&Region2, [f64; 2])> {
        Some((&self.fill.region, self.along?))
    }

    /// The section the passes are laid straight in, and where it runs: [`GrooveWeld::prism`]'s, or the one half way
    /// where the walls drift by no more than a built bead's accuracy.
    pub(crate) fn nearest_prism(&self) -> Option<(&Region2, [f64; 2])> {
        Some((&self.fill.region, self.near.or(self.along)?))
    }

    /// The sections a body on walls that drift goes through ([`GrooveWeld::drifting`]), none for any other, and
    /// whether those walls are flat.
    pub(crate) fn drifting_sections(&self) -> (&[(f64, Region2)], bool) {
        (&self.drifting, self.flat)
    }

    /// The straight run of a body lofted along a groove that drifts, whose edges run apart and do not tell
    /// it; `None` for any other.
    pub(crate) fn drifting_run(&self) -> Option<[[f64; 3]; 2]> {
        self.along.is_none().then_some(self.run)
    }
}

/// A fill face in weld words.
fn face_name(side: FillSide) -> &'static str {
    match side {
        FillSide::Face => "weld face",
        FillSide::Second => "root-side weld face",
    }
}

/// The deepest root concavity ISO 5817:2023 permits all along a weld: Table 1 no. 1.17, level D, 0.1 t + 0.2 mm
/// for t up to 3 mm. On thicker plates every level permits it as short imperfections only.
const ROOT_CONCAVITY_MOST: f64 = 0.5;

/// One fill note in weld words. A concave face below a plate's surface by more than the zone
/// tolerance `zone` (within it, a rounding of the surface's level) is a warning: it dips all along
/// the weld, so it is an incompletely filled groove (ISO 6520-1 no. 511) as a long imperfection,
/// which ISO 5817:2023 permits at no quality level: Table 1, no. 1.14 allows it only as short
/// imperfections (subclauses 3.2 and 3.3: at most 25 mm in any 100 mm of weld, or a quarter of a
/// weld shorter than that), at every level for plates over 3 mm and at D and C only for 0.5 to 3 mm.
/// On the root side the same dip is root concavity (ISO 6520-1 no. 515), which ISO 5817 limits by
/// plate thickness and quality level, all along a weld at some of them: a warning past
/// [`ROOT_CONCAVITY_MOST`] only, not called 511 and not said to fail every level (CodeRabbit on #22033).
pub(crate) fn weld_note(note: &FillNote, zone: f64) -> WeldNote {
    let (text, warning) = match *note {
        FillNote::DeeperThanChannel { asked, channel } => {
            (format!("a depth of {asked:.2} mm is deeper than the groove ({channel:.2} mm): the whole groove is filled"), false)
        }
        FillNote::DeeperThanOpening { asked, opening } => {
            (format!("a depth of {asked:.2} mm is past the root ({opening:.2} mm): full penetration, the groove is filled through"), false)
        }
        FillNote::BuiltFlat { side, asked } => {
            (format!("the {} asked {asked:.2} mm high or deep is within the model tolerance: built flat", face_name(side)), false)
        }
        FillNote::BelowToes { side: FillSide::Second, depth, below: [left, right], .. } if left > zone || right > zone => (
            format!(
                "the concave {} dips {depth:.2} mm below the chord, {left:.2} mm below the left plate's root-side surface and \
                 {right:.2} mm below the right one's, all along the weld: root concavity (ISO 6520-1 no. 515); check its depth \
                 against ISO 5817's limit for the plate thickness and quality level",
                face_name(FillSide::Second)
            ),
            left.max(right) > ROOT_CONCAVITY_MOST,
        ),
        FillNote::BelowToes { side, depth, below: [left, right], .. } if left > zone || right > zone => (
            format!(
                "the concave {} dips {depth:.2} mm below the chord, {left:.2} mm below the left plate's surface and {right:.2} mm \
                 below the right one's, all along the weld: an incompletely filled groove (ISO 6520-1 no. 511) that ISO 5817 \
                 permits at no quality level (Table 1, no. 1.14 allows it only as short imperfections)",
                face_name(side)
            ),
            true,
        ),
        FillNote::BelowToes { side, depth, .. } => {
            (format!("the concave {} dips {depth:.2} mm below the chord, not below either plate's surface", face_name(side)), false)
        }
        FillNote::SharpToes { side, .. } => (
            format!(
                "the {} has sharp toes: beside them is no plate surface for blended toes to run out on, or the overlap asked is within the \
                 model tolerance",
                face_name(side)
            ),
            false,
        ),
        // shortcut: a note the kernel adds later shows in its own words until it gets weld words
        _ => (format!("{note:?}"), false),
    };
    WeldNote { text, warning, ..WeldNote::default() }
}

/// Why a fill is refused, in weld words, with the size that builds where there is one.
fn fill_text(why: &FillFailure, fit: Option<f64>) -> String {
    let text = match *why {
        FillFailure::ConcaveFaceCrossesWall { side, depth } => {
            format!("a concave {} {depth:.2} mm deep reaches the groove's sides", face_name(side))
        }
        FillFailure::ConcaveFaceTooDeep { side, depth } => {
            format!("a concave {} {depth:.2} mm deep dips past half a circle across the groove", face_name(side))
        }
        FillFailure::FaceTooShallow { side, size } => {
            format!("a {} {size:.2} mm high or deep is too small to model as an arc and too large to build flat", face_name(side))
        }
        FillFailure::ConvexFaceTooHigh { side, height } => {
            format!("a convex {} {height:.2} mm high rises past half a circle across the groove", face_name(side))
        }
        FillFailure::BlendedToesOffChord { side } => {
            format!(
                "blended toes on the {} need the plates beside the toes to lie square to the joint's depth (a butt joint, or a straight T), at levels close \
                 enough for this overlap and height",
                face_name(side)
            )
        }
        _ => why.to_string(),
    };
    match fit {
        Some(f) => format!("the groove cannot be filled as asked: {text}; {f:.2} mm builds"),
        None => format!("the groove cannot be filled as asked: {text}"),
    }
}

/// How far apart, in zone tolerances, two reads of one point of a section may lie and be taken for
/// one point ([`wall_of`], [`face_read`], and stretches that join in [`cut`]). Each read (a vertex,
/// a toe edge's middle, an end of a line or arc read from an edge, exact but for rounding,
/// [`planar_edges`]) lies on two faces that each run straight along the joint within the zone
/// ([`Body::face_straying`]). A point within the zone of two planes lies within zone / sin(θ/2)
/// of the line where they meet, θ the angle between them, or zone / cos(θ/2) past 90°: under 3.9
/// zones for faces that meet at 30° to 150° (a 60° V's bevel meets its root face at 30°). Two
/// reads of the point are then under 7.8 zones apart, 8 with their rounding. shortcut: faces that
/// meet at under 30° or over 150° (a groove face nearly in line with its neighbour), or that meet
/// tangentially (a round groove's wall at its root, a J's arc at its bevel), may read further
/// apart and are refused as a section that changes; a bound from their angle or the edges' own
/// tolerance if such a groove is refused. The round groove's build test (brett19's point C on
/// #22033 review 6) shows a swept groove's tangent reads within it: its vertices are exact.
pub(crate) const ALLOWANCE: f64 = 8.0;

/// How far a groove face may drift across the joint from one end of it to the other (a draft, a
/// sloppy model) with no notice (T203, Q135): 2 mm, the weld tolerance table's drift of a butt, AWS D1.1:2025 Figure 7.3's fit-up tolerance on a
/// groove's root opening (±1/16 in [2 mm]). The weld follows it either way (Q223); the run on its back is
/// laid straight up to here, its passes only as far as [`strays`] says: past that they follow the walls (his ruling, 24 Dec 2026). shortcut: per-type values come with the weld tolerance settings (Q190).
pub const DRIFT: f64 = crate::weld_tolerance::AWS_ROOT_OPENING;

/// The note of a weld that follows a face past [`DRIFT`] from end to end; `gaps`: the root gaps there, in words.
fn follows(part: JointPart, drift: f64, gaps: &str) -> WeldNote {
    let text = format!(
        "{part}: one of its faces at the groove drifts {drift:.2} mm across the joint{gaps}, past the {DRIFT:.2} mm of \
         AWS D1.1:2025 Figure 7.3: the weld follows it from end to end"
    );
    WeldNote::plain(text)
}

/// The note of a weld that does not follow the face it drifts along (a root gap asked, a fillet over the groove, a gap that
/// closes): one section all along, read in the middle, stands off that face at the joint's ends, or in the part. `shifted`:
/// how far a root gap asked moves it off there too. None within the accuracy of a built bead.
fn laid_straight(part: JointPart, drift: f64, shifted: f64) -> Option<WeldNote> {
    let off = drift / 2.0 + shifted;
    (off > crate::weld_tolerance::ACCURACY).then(|| {
        WeldNote::plain(format!(
            "{part}: one of its faces at the groove drifts {drift:.2} mm across the joint and the weld is laid straight, as read in the middle: \
             up to {off:.2} mm off that face at the joint's ends"
        ))
    })
}

/// Whether walls that drift by `drift` stray from a straight pass by more than a bead is built to: 0.1 mm
/// ([`crate::weld_tolerance::ACCURACY`]; Q190, ruling of 24 Dec 2026). Passes are laid straight up to there.
fn strays(drift: f64, zone: f64) -> bool {
    drift > crate::weld_tolerance::ACCURACY + zone * ALLOWANCE
}

/// How steeply an edge of a drifting groove face may run across the joint and still be read as
/// running along it ([`face_read`]): a quarter of how far it runs along the joint (14°), far past
/// any drift built and short of a face's end, which runs across the joint.
const DRIFT_SLOPE: f64 = 0.25;

/// One end of an edge, read along the joint: how far along `d` it lies (from the frame's origin)
/// and where it lies in the frame's plane.
type End = (f64, Vec2);

/// A groove face read across the joint ([`face_read`]); one with notches in its long edges has one of these for each
/// stretch it is whole on ([`beside_notches`]).
struct FaceRead {
    /// The record face.
    face: usize,
    /// Where its whole section is present along the joint (mm along `d` from the frame's origin).
    span: [f64; 2],
    /// Its section in the frame, where it reads as one line or arc.
    section: Option<Seg2>,
    /// A plane drawn a little off straight (T203), or on a plate that tapers in thickness: its two runs,
    /// each from its start to its end along the joint; its section anywhere along the joint is the line
    /// between them there ([`FaceRead::section_at`]).
    runs: Option<[[End; 2]; 2]>,
}

impl FaceRead {
    /// Its section at `along` (along `d`, from the frame's origin).
    fn section_at(&self, along: f64) -> Option<Seg2> {
        match self.runs {
            Some([a, b]) => Some(Seg2::Line { a: lerp(a, along), b: lerp(b, along) }),
            None => self.section,
        }
    }

    /// How far its runs move across the joint from end to end: none for a face straight along it.
    fn drift(&self) -> f64 {
        self.runs.map_or(0.0, |runs| runs.iter().filter_map(|&[p, q]| span(p.1, q.1)).fold(0.0, f64::max))
    }
}

/// The point at `along` on the line through an edge's two ends `[p, q]`, `p` first along the joint
/// and apart from `q` along it.
fn lerp([p, q]: [End; 2], along: f64) -> Vec2 {
    let k = (along - p.0) / (q.0 - p.0);
    p.1 + (q.1 - p.1) * k
}

/// The edges of a face (`lines`: each with its two ends, in order along the joint) that run along
/// the joint, gathered into runs, and the rest (its ends), by index. An edge runs along the joint
/// where it reaches further than `tol` along it and its ends lie within `tol`, plus `slope` times
/// that reach, of one point of the frame; it joins a run where its start lies on the line of the
/// run's first edge, within `tol`.
fn runs_of(lines: &[(usize, [End; 2])], tol: f64, slope: f64) -> (Vec<Vec<[End; 2]>>, Vec<usize>) {
    let mut runs: Vec<Vec<[End; 2]>> = Vec::new();
    let mut ends = Vec::new();
    for &(e, [p, q]) in lines {
        let reach = q.0 - p.0;
        if reach <= tol || !near(p.1, q.1, tol + slope * reach) {
            ends.push(e);
            continue;
        }
        match runs.iter_mut().find(|r| r.first().is_some_and(|&first| near(lerp(first, p.0), p.1, tol))) {
            Some(r) => r.push([p, q]),
            None => runs.push(vec![[p, q]]),
        }
    }
    (runs, ends)
}

/// Groove face `face` of `pick` read across the joint from its own edges (their vertices in the
/// part's record; brett19's point 1 on #22033 review 5). Its long edges, those whose two
/// ends lie at one point of `frame` (within [`ALLOWANCE`]) and apart along `d`, run along the
/// joint; edges on one such line are one run. Its span is from the last of the runs' starts to the
/// first of their ends: where its whole section is present, so an end not square to the joint is
/// cut where the face is whole. For a plane with straight end edges (a plate's bevel or wall) that
/// is exact; a J or U face's end cut at an angle may reach past its runs' ends inside the arc
/// (shortcut: read the end edge's own extent along `d` when such ends come up).
///
/// Its section: the one line or arc its other edges (its ends) read across the joint
/// ([`Body::planar_edges`]: its ends square to the joint), all reads the same within their
/// tolerance; else (no end square, or an end read in pieces), for a plane, the line between its
/// two runs. `None` for a face with no long edge.
///
/// With `through`, the face is a T joint's through part's outer face: its span is from the first
/// of its runs' starts to the last of their ends, and a hole or a notch in it is not refused here
/// (it may lie far from the stem): only the face under the weld must be whole, which
/// [`through_wall`] checks ([`whole_under`]; CodeRabbit on #22504). Its section is not used.
///
/// # Errors
/// [`GrooveRefusal::GrooveFaceInterrupted`] for a face with a hole or cut-out inside it (more than
/// one loop; but one with a bottom, [`blind`], is no gap: the bead covers its mouth, W882) or a run with a gap along the joint (a notch in its edge, which [`beside_notches`] reads): the span from its runs
/// would sweep its section across the gap (CodeRabbit on #22033). The errors of the kernel calls.
fn face_read(pick: &GroovePick<'_>, part: JointPart, face: usize, frame: &Plane, d: [f64; 3], zone: f64, through: bool) -> Result<Option<FaceRead>> {
    let tol = zone * ALLOWANCE;
    let edges = if through { Some(pick.part.rim_edges(&[face])?) } else { rim_less_pockets(pick.part, face, frame, d)? };
    let Some(edges) = edges else { return Err(GrooveRefusal::GrooveFaceInterrupted { part, face }) };
    let lines = lines_of(pick.part, &edges, frame, d);
    let (mut runs, mut ends) = runs_of(&lines, tol, 0.0);
    // a plane not both of whose edges run straight along the joint: drawn a little off straight (T203), or
    // on a plate that tapers in thickness (W25); and a bevel whose angle changes along the joint
    let mut drifting = false;
    let flat = pick.part.face_plane_normal(face)?.is_some();
    if runs.len() < 2 && !through && (flat || twists(pick.part, face)?) {
        let (sloping, rest) = runs_of(&lines, tol, DRIFT_SLOPE);
        if runs.is_empty() || sloping.len() == 2 {
            drifting = !sloping.is_empty();
            (runs, ends) = (sloping, rest);
        }
    }
    if runs.is_empty() {
        return Ok(None);
    }
    // each run's edges end to end, its start and its end; a gap between them is a notch in the
    // face's edge
    let mut whole: Vec<[End; 2]> = Vec::new();
    for mut run in runs {
        run.sort_by(|a, b| a[0].0.total_cmp(&b[0].0));
        let Some((&first, rest)) = run.split_first() else { continue };
        let mut joined = first;
        for r in rest {
            if !through && r[0].0 > joined[1].0 + tol {
                return Err(GrooveRefusal::GrooveFaceInterrupted { part, face });
            }
            if r[1].0 > joined[1].0 {
                joined[1] = r[1];
            }
        }
        whole.push(joined);
    }
    let mut span = if through {
        whole.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], &[a, b]| [lo.min(a.0), hi.max(b.0)])
    } else {
        whole.iter().fold([f64::NEG_INFINITY, f64::INFINITY], |[lo, hi], &[a, b]| [lo.max(a.0), hi.min(b.0)])
    };
    if drifting {
        // shortcut: a drifting plane with other than two runs (a notched corner) is not read
        let [a, b] = whole[..] else { return Ok(None) };
        let piece = Piece { frame, d, along: span, zone };
        if !flat && !tapered::lies_between(pick, face, [a, b], span, &piece)? {
            return Ok(None);
        }
        return Ok(Some(FaceRead { face, span, section: None, runs: Some([a, b]) }));
    }
    let agree = pick.part.planar_edges_tolerance().max(zone);
    let segs: Vec<Seg2> = pick.part.planar_edges(frame, &ends).into_iter().flatten().filter_map(|p| one_seg(&p)).collect();
    let from_ends = segs.split_first().and_then(|(a, rest)| rest.iter().all(|b| same(a, b, agree)).then_some(*a));
    // the end face of a bent sheet cut off round its bend, one face, has the next flange's edges too
    if flat
        && !through
        && whole.len() > 2
        && (from_ends.is_none() || span[1] - span[0] <= zone)
        && let Some([a, b]) = up_to_bend(pick.part, (frame, d), &lines, &whole, tol)
    {
        span = [a[0].0.max(b[0].0), a[1].0.min(b[1].0)];
        whole = vec![a, b];
    }
    let section = match (from_ends, whole.as_slice()) {
        (Some(s), _) => Some(s),
        (None, [a, b]) if pick.part.face_plane_normal(face)?.is_some() => Some(Seg2::Line { a: a[0].1, b: b[0].1 }),
        _ => None,
    };
    Ok(Some(FaceRead { face, span, section, runs: None }))
}

/// The edges round face `face` of `part`, those of the holes in it that the bead goes over left out ([`blind_holes`]);
/// `None` where it does not go over one of them.
fn rim_less_pockets(part: &Body, face: usize, frame: &Plane, d: [f64; 3]) -> Result<Option<Vec<usize>>> {
    let mut edges = part.rim_edges(&[face])?;
    if part.topology().face_loops(face).is_some_and(|loops| loops.len() > 1) {
        let Some(holes) = blind_holes(part, face)?.filter(|_| !round_a_bore(part, face, frame, d)) else { return Ok(None) };
        edges.retain(|e| !holes.contains(e));
    }
    Ok(Some(edges))
}

/// The two ends of edge `e` of `part` read in `frame`, how far along `d` each lies with it.
fn ends_along(part: &Body, e: usize, frame: &Plane, d: [f64; 3]) -> Option<[End; 2]> {
    let o = point(frame.origin);
    let [a, b] = part.topology().edge_vertices(e)?;
    let read = |v: u32| {
        let p = point(part.vertex_point(v as usize)?);
        let at = Vec2::new(affine::distance_along(o, point(frame.x), p), affine::distance_along(o, point(frame.y), p));
        Some((affine::distance_along(o, d, p), at))
    };
    Some([read(a)?, read(b)?])
}

/// The two ends of each of `edges` of `part` read in `frame`, in order along `d`. One that bows out of the line between them (the
/// rim of a round notch, both its ends on the wall's edge) runs along nothing: it is given no length along `d`.
fn lines_of(part: &Body, edges: &[usize], frame: &Plane, d: [f64; 3]) -> Vec<(usize, [End; 2])> {
    let o = point(frame.origin);
    let at = |p: [f64; 3]| Vec2::new(affine::distance_along(o, point(frame.x), p), affine::distance_along(o, point(frame.y), p));
    let mut lines: Vec<(usize, [End; 2])> = Vec::new();
    for &e in edges {
        let Some([p, mut q]) = ends_along(part, e, frame, d) else { continue };
        let straight = Vec2::new(f64::midpoint(p.1.x, q.1.x), f64::midpoint(p.1.y, q.1.y));
        let bows = |middle: [f64; 3]| !near(at(middle), straight, crate::weld_build::TOUCH);
        if solidcraft_kernel::datum::point_along_edge(part, e, 0.5).is_ok_and(|middle| bows(middle.0.into())) {
            q.0 = p.0;
        }
        lines.push((e, if p.0 <= q.0 { [p, q] } else { [q, p] }));
    }
    lines
}

/// The reads of the groove face `face` of `pick`, which [`face_read`] finds interrupted or nowhere whole, beside the
/// notches in its long edges, one for each stretch it is whole on (W882b); `None` where no such notch is what interrupts it.
/// A plane may drift across the joint, as there; a round face (a U's, a J's) has the section of an end of it that is whole,
/// and is not read where neither is.
fn beside_notches(pick: &GroovePick<'_>, face: usize, frame: &Plane, d: [f64; 3], zone: f64) -> Result<Option<Vec<FaceRead>>> {
    let tol = zone * ALLOWANCE;
    let flat = pick.part.face_plane_normal(face)?.is_some();
    let Some(edges) = rim_less_pockets(pick.part, face, frame, d)? else { return Ok(None) };
    let lines = lines_of(pick.part, &edges, frame, d);
    // each run in its pieces, a gap between two of them
    let in_pieces = |mut run: Vec<[End; 2]>| {
        run.sort_by(|a, b| a[0].0.total_cmp(&b[0].0));
        let mut pieces: Vec<[End; 2]> = Vec::new();
        for r in run {
            match pieces.last_mut() {
                Some(last) if r[0].0 <= last[1].0 + tol => {
                    if r[1].0 > last[1].0 {
                        last[1] = r[1];
                    }
                }
                _ => pieces.push(r),
            }
        }
        pieces
    };
    let read = |slope: f64| {
        let (runs, across) = runs_of(&lines, tol, slope);
        let runs: Vec<Vec<[End; 2]>> = runs.into_iter().map(in_pieces).collect();
        parted(&runs, tol).map(|(pair, spans)| (pair, spans, across))
    };
    if let Some(([a, b], spans, across)) = read(0.0) {
        let (p, q) = (a[0].1, b[0].1);
        let section = if flat {
            Some(Seg2::Line { a: p, b: q })
        } else {
            let agree = pick.part.planar_edges_tolerance().max(tol);
            let whole = |s: &Seg2| {
                let (from, to) = ends(s);
                (near(from, p, agree) && near(to, q, agree)) || (near(from, q, agree) && near(to, p, agree))
            };
            pick.part.planar_edges(frame, &across).into_iter().flatten().filter_map(|pieces| one_seg(&pieces)).find(whole)
        };
        return Ok(section.map(|section| spans.into_iter().map(|span| FaceRead { face, span, section: Some(section), runs: None }).collect()));
    }
    let drifting = if flat { read(DRIFT_SLOPE) } else { None };
    Ok(drifting.map(|(runs, spans, _)| spans.into_iter().map(|span| FaceRead { face, span, section: None, runs: Some(runs) }).collect()))
}

/// The two runs a face with notches in its long edges reaches between, each from end to end, and the spans along the joint it
/// is whole on. `runs`: its long edges on one line each, a run's pieces in order along the joint. The face reaches between
/// its two runs farthest apart; a notch leaves a gap in one of them, its floor a run of its own beside that gap, or past the
/// run's end: a corner cut out there. `None` where a third run lies beside a whole span, or the gap is in none of these two
/// (a plate thicker over some of the joint: no more of it than the rest, or it is the rest that is cut out).
fn parted(runs: &[Vec<[End; 2]>], tol: f64) -> Option<([[End; 2]; 2], Vec<[f64; 2]>)> {
    let at = |run: &[[End; 2]]| run.first().map(|piece| piece[0].1);
    let mut widest: Option<(f64, usize, usize)> = None;
    for (i, one) in runs.iter().enumerate() {
        for (j, other) in runs.iter().enumerate().skip(i + 1) {
            let apart = span(at(one)?, at(other)?)?;
            if widest.is_none_or(|(most, ..)| apart > most) {
                widest = Some((apart, i, j));
            }
        }
    }
    let (_, i, j) = widest?;
    let (one, other) = (runs.get(i)?, runs.get(j)?);
    let shared = |a: &[End; 2], b: &[End; 2]| [a[0].0.max(b[0].0), a[1].0.min(b[1].0)];
    let mut spans: Vec<[f64; 2]> = one.iter().flat_map(|a| other.iter().map(move |b| shared(a, b))).filter(|s| s[1] - s[0] > tol).collect();
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let beside = |piece: &[End; 2]| spans.iter().any(|s| piece[1].0.min(s[1]) - piece[0].0.max(s[0]) > tol);
    let odd = runs.iter().enumerate().any(|(k, run)| k != i && k != j && run.iter().any(beside));
    let floors: f64 = runs.iter().enumerate().filter(|(k, _)| *k != i && *k != j).flat_map(|(_, run)| run).map(|p| p[1].0 - p[0].0).sum();
    let notched = one.len() > 1 || other.len() > 1 || (floors > 0.0 && floors < spans.iter().map(|s| s[1] - s[0]).sum());
    let whole = |run: &[[End; 2]]| Some([run.first()?[0], run.last()?[1]]);
    (notched && !odd && !spans.is_empty()).then_some(([whole(one)?, whole(other)?], spans))
}

/// Whether a hole in the flat face `face` of `part` is a hollow section's bore, closed farther in by a cap of its own:
/// along the joint it reaches both ends of the face but for twice the wall over it at most, as
/// [`crate::weld_groove_bent::hollow_section`] reads a section's end. A hole or a pocket in a plate's edge leaves more.
fn round_a_bore(part: &Body, face: usize, frame: &Plane, d: [f64; 3]) -> bool {
    let edges = part.edge_faces_and_points();
    let o = point(frame.origin);
    // how far a loop reaches along the joint, and its top
    let reach = |rim: &[(u32, bool)]| {
        let points = rim.iter().filter_map(|&(e, _)| edges.get(e as usize)).flat_map(|(_, points)| points.iter().map(|p| point(*p)));
        points.fold([f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY], |[from, to, top], p| {
            let along = affine::distance_along(o, d, p);
            [from.min(along), to.max(along), top.max(affine::distance_along(o, point(frame.y), p))]
        })
    };
    let loops: Vec<[f64; 3]> = part.topology().face_edge_loops(face).unwrap_or_default().iter().map(|rim| reach(rim)).collect();
    // (the outer loop comes first)
    let Some(([from, to, top], holes)) = loops.split_first() else { return false };
    holes.iter().any(|[a, b, under]| (a - from).max(to - b) <= 2.0 * (top - under))
}

/// The edges of the holes inside the flat face `face` of `part`, where every one of them is [`blind`]; `None`
/// where one is not, or the face is not flat or has none.
fn blind_holes(part: &Body, face: usize) -> Result<Option<Vec<usize>>> {
    let loops = part.topology().face_edge_loops(face).unwrap_or_default();
    let mut edges = Vec::new();
    // (the outer loop comes first)
    for hole in loops.into_iter().skip(1) {
        let hole: Vec<usize> = hole.into_iter().map(|(edge, _)| edge as usize).collect();
        if !blind(part, face, &hole)? {
            return Ok(None);
        }
        edges.extend(hole);
    }
    Ok((!edges.is_empty()).then_some(edges))
}

/// Whether the hole with the rim `hole` in the flat face `face` of `part` is closed inside the part: straight in
/// from its middle lies a face that is none of the walls at its rim. Not a hole right through, nor the bore of a
/// tube whose end the face is.
fn blind(part: &Body, face: usize, hole: &[usize]) -> Result<bool> {
    let (Some(normal), Some(&first)) = (part.face_plane_normal(face)?, hole.first()) else { return Ok(false) };
    let middle = match solidcraft_kernel::edge_circle(part, first) {
        Some(circle) => point(circle.center),
        None => {
            let across = hole.get(hole.len() / 2).copied().unwrap_or(first);
            affine::parallelogram_point([0.0; 3], edge_middle(part, first)?, edge_middle(part, across)?, 0.5, 0.5)
        }
    };
    let hits = part.face_hits_by_ray(middle, normal.value.map(|v| -v))?;
    let topology = part.topology();
    let at_rim = |f: usize| hole.iter().any(|&e| topology.edge_uses(e).is_some_and(|mut uses| uses.any(|u| u.face as usize == f)));
    Ok(hits.first().is_some_and(|hit| !at_rim(hit.face)))
}

/// Of the long edges `runs` of a bent sheet's end face, `lines` all its edges, the two of the flange welded: the one
/// nearest the level of its outer face, and the next under it, both going on round the bend from one place along
/// the joint, about one centre. `None` where no two do: a plate that steps in thickness has as many long edges, and
/// no bend, only a rounding of its own at each step.
fn up_to_bend(part: &Body, (frame, d): (&Plane, [f64; 3]), lines: &[(usize, [End; 2])], runs: &[[End; 2]], tol: f64) -> Option<[[End; 2]; 2]> {
    let round = |e: usize| !matches!(part.edge_curve_kind(e), solidcraft_kernel::EdgeCurveKind::Line);
    // each end of an arc, and the arc's centre
    // (its own ends: `lines` gives an arc no length along the joint)
    let arcs = lines.iter().map(|(e, _)| *e).filter(|e| round(*e));
    let arcs = arcs.filter_map(|e| Some((ends_along(part, e, frame, d)?, point(solidcraft_kernel::edge_circle(part, e)?.center))));
    let bends: Vec<(End, [f64; 3])> = arcs.flat_map(|(ends, centre)| ends.map(|end| (end, centre))).collect();
    let level = |run: &[End; 2]| run[0].1.y;
    let pair = |side: usize| {
        let centre = |run: &[End; 2]| {
            let end = run[side];
            bends.iter().find(|(bend, _)| (bend.0 - end.0).abs() <= tol && near(bend.1, end.1, tol)).map(|(_, centre)| *centre)
        };
        let here = || runs.iter().copied().filter(move |run| centre(run).is_some());
        let outer = here().min_by(|a, b| level(a).abs().total_cmp(&level(b).abs()))?;
        let bend = centre(&outer)?;
        let same_bend = |c: [f64; 3]| c.iter().zip(&bend).all(|(p, q)| (p - q).abs() <= crate::weld_tolerance::ACCURACY);
        let under = here().filter(|run| level(run) < level(&outer) - tol && (run[side].0 - outer[side].0).abs() <= tol);
        let under = under.filter(|run| centre(run).is_some_and(same_bend));
        Some([outer, under.max_by(|a, b| level(a).total_cmp(&level(b)))?])
    };
    [pair(0), pair(1)].into_iter().flatten().min_by(|a, b| level(&a[0]).abs().total_cmp(&level(&b[0]).abs()))
}

/// A part's wall in the joint's frame at `along` (along `d`, from the frame's origin), from its toe
/// `toe` (in the frame) away from the face: each groove face's section there ([`face_read`], from
/// `reads`), each starting where the one before ends. `None` where a face has no section or does
/// not start there.
fn wall_of(reads: &[FaceRead], chain: &Chain, toe: Vec2, along: f64, zone: f64) -> Option<Vec<Seg2>> {
    let tol = zone * ALLOWANCE;
    let mut wall: Vec<Seg2> = Vec::new();
    let mut at = toe;
    for face in &chain.faces {
        let seg = reads.iter().find(|r| r.face == *face)?.section_at(along)?;
        let (a, b) = ends(&seg);
        let seg = if near(a, at, tol) {
            seg
        } else if near(b, at, tol) {
            reversed(&seg)
        } else {
            return None;
        };
        at = ends(&seg).1;
        wall.push(seg);
    }
    Some(wall)
}

/// The point at `along` (along `d`, from the frame's origin) of edge `edge` of `part`, in the frame's
/// plane: its middle for an edge straight along the joint (within [`ALLOWANCE`]), else the line
/// through its two vertices there (a toe drifting across the joint, T203). `None` for an edge
/// with no two vertices.
fn edge_at(part: &Body, edge: usize, piece: &Piece<'_>, along: f64) -> Result<Option<Vec2>> {
    let Some([a, b]) = part.topology().edge_vertices(edge) else { return Ok(None) };
    let (Some(p), Some(q)) = (part.vertex_point(a as usize), part.vertex_point(b as usize)) else { return Ok(None) };
    let (p, q) = (point(p), point(q));
    let o = point(piece.frame.origin);
    let (p, q) = ((affine::distance_along(o, piece.d, p), piece.in_frame(p)), (affine::distance_along(o, piece.d, q), piece.in_frame(q)));
    if near(p.1, q.1, piece.zone * ALLOWANCE) || (q.0 - p.0).abs() <= piece.zone * ALLOWANCE {
        return Ok(Some(piece.in_frame(edge_middle(part, edge)?)));
    }
    Ok(Some(lerp(if p.0 <= q.0 { [p, q] } else { [q, p] }, along)))
}

/// The piece of one edge's read when it is a single line or arc.
fn one_seg(pieces: &[PlanarPiece]) -> Option<Seg2> {
    match pieces {
        [PlanarPiece::Seg(s @ (Seg2::Line { .. } | Seg2::Arc { .. }))] => Some(*s),
        _ => None,
    }
}

/// A line's or an arc's two ends. shortcut: an arc's ends by its angles in plain trigonometry,
/// as the app's sheet-metal code reads them; a kernel call for it if reviewers ask.
pub(crate) fn ends(s: &Seg2) -> (Vec2, Vec2) {
    match *s {
        Seg2::Arc { center, radius, start, sweep } => {
            let at = |t: f64| Vec2::new(center.x + radius * t.det_cos(), center.y + radius * t.det_sin());
            (at(start), at(start + sweep))
        }
        Seg2::Line { a, b } => (a, b),
        _ => (Vec2::new(f64::NAN, f64::NAN), Vec2::new(f64::NAN, f64::NAN)),
    }
}

/// Whether two reads of a face's ends are the same line or arc, either way round.
fn same(a: &Seg2, b: &Seg2, tol: f64) -> bool {
    let ((a0, a1), (b0, b1)) = (ends(a), ends(b));
    let ends_agree = (near(a0, b0, tol) && near(a1, b1, tol)) || (near(a0, b1, tol) && near(a1, b0, tol));
    let kind_agrees = match (a, b) {
        (Seg2::Line { .. }, Seg2::Line { .. }) => true,
        (Seg2::Arc { center: c, radius: r, start: s0, sweep: w0 }, Seg2::Arc { center: k, radius: q, start: s1, sweep: w1 }) => {
            near(*c, *k, tol) && (r - q).abs() <= tol && same_turn((*s0, *w0), (*s1, *w1), tol / r.max(tol))
        }
        _ => false,
    };
    ends_agree && kind_agrees
}

/// Whether two arcs of one circle turn over the same angles, either way round: each one's start
/// and sweep taken counter-clockwise, compared within `eps` radians. Two halves of one circle have
/// the same ends, centre and radius, but not the same start (CodeRabbit on #22033).
fn same_turn((s0, w0): (f64, f64), (s1, w1): (f64, f64), eps: f64) -> bool {
    let ccw = |s: f64, w: f64| if w < 0.0 { (s + w, -w) } else { (s, w) };
    let ((a, u), (b, v)) = (ccw(s0, w0), ccw(s1, w1));
    let off = (a - b).rem_euclid(std::f64::consts::TAU);
    (u - v).abs() <= eps && (off <= eps || off >= std::f64::consts::TAU - eps)
}

/// The same line or arc the other way round.
pub(crate) fn reversed(s: &Seg2) -> Seg2 {
    match *s {
        Seg2::Line { a, b } => Seg2::Line { a: b, b: a },
        Seg2::Arc { center, radius, start, sweep } => Seg2::Arc { center, radius, start: start + sweep, sweep: -sweep },
        other => other,
    }
}

#[cfg(test)]
#[path = "weld_groove_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
