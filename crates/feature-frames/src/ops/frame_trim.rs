//! The frame-member trim workflow: a straight frame member laid out along its line, where its ends cross
//! its middle line, the range its section is extruded over, and which end each trim target moves
//! and where it is cut.
//!
//! Each is a recipe of `crate::prism_member`'s calls, which compute the middle line, the
//! crossings, the butt joints, the cuts against planes and the extrusion range; this takes the
//! flat targets in turn, keeps the end each one moves, and refuses two that move the same end
//! or none that meets the member. It computes no geometric quantity.

use solidcraft_values::{Plane, Vec2, Vec3};

use crate::prism_member as km;

pub use crate::frame_data::{Axis, Cut, End, Extent, MemberData, Side};
pub use crate::frames_api::{RunOn, TrimRefusal};
pub use crate::prism_member::{MAX_REACH, Refusal};

/// A frame member laid out: its section's plane at the line's start (the profile's own origin
/// at the plane's origin, its normal along the line), its line and its section's box.
#[derive(Clone, Debug, PartialEq)]
pub struct Member(MemberData);

impl Member {
    /// The member along the line from `start` to `end` with its section in `section`, the
    /// section's box `lo`..`hi` in the plane's coordinates.
    ///
    /// # Errors
    /// [`Refusal::Degenerate`] when the line has no length, the box is empty, a number is not
    /// finite or the plane's axes are not unit and square (`crate::prism_member::Member::along`).
    pub fn along(section: &Plane, start: Vec3, end: Vec3, lo: Vec2, hi: Vec2) -> Result<Self, Refusal> {
        km::Member::along(*section, start, end, lo, hi).map(Self)
    }

    /// Its frame, direction, length and section box, field for field.
    #[must_use]
    pub fn data(&self) -> MemberData {
        self.0
    }

    /// The member whose data is `data`, checked as the kernel checks its own members
    /// (`crate::prism_member::Member::from_parts`): every member's own [`Member::data`]
    /// makes that member again, field for field.
    ///
    /// # Errors
    /// [`Refusal::Degenerate`] for data [`Member::along`] never gives: a number not finite, a
    /// plane or direction not unit and square, a length not above zero or an empty box.
    pub fn from_data(data: &MemberData) -> Result<Self, Refusal> {
        km::Member::from_parts(data.frame, data.dir, data.length, data.lo, data.hi).map(Self)
    }

    /// The line's unit direction.
    #[must_use]
    pub fn dir(&self) -> Vec3 {
        self.0.dir
    }

    /// The line's length.
    #[must_use]
    pub fn length(&self) -> f64 {
        self.0.length
    }
}

/// What a member is trimmed to.
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    /// A side of another member, with its ends as they are now: the side asked for, or the side
    /// the trimmed member meets.
    Member {
        /// The target member.
        member: &'a Member,
        /// Its ends (start, end).
        ends: &'a [Option<Plane>; 2],
        /// The side asked for.
        side: Option<Side>,
    },
    /// A plane.
    Plane(&'a Plane),
    /// A point: the end cut square to the member through it.
    Point(Vec3),
    /// A line through `at` along `along`: the end cut in the plane through it nearest square to
    /// the member (refused as [`Refusal::RunsAlong`] when it runs along the member).
    Line {
        /// A point on the line.
        at: Vec3,
        /// Its direction (any length).
        along: Vec3,
    },
}

/// The middle line of `m` and where its `ends` (start, end: the plane each is cut in, or square
/// at the line's end) cross it.
///
/// # Errors
/// [`Refusal::RunsAlong`] when an end's plane runs along the member.
pub fn axis(m: &Member, ends: &[Option<Plane>; 2]) -> Result<Axis, Refusal> {
    km::axis(&m.0, ends)
}

/// The range `m`'s section is extruded over for its `ends`, and which ends are then cut at a
/// slant in their planes.
///
/// # Errors
/// The kernel's refusal: an end facing the wrong way, too far, or ends that cross.
pub fn extent(m: &Member, ends: &[Option<Plane>; 2]) -> Result<Extent, Refusal> {
    km::extent(&m.0, ends)
}

/// Where the ends (start, end) of `m`, now as `ends`, are cut after trimming it to `targets`: each
/// end a target moves where the kernel cuts it (`gap` short of the target), none for an end no
/// target moves. `end` chooses which end each target moves.
///
/// # Errors
/// A [`TrimRefusal`]: the kernel's for the member or a target, two targets moving one end, or
/// none meeting the member.
pub fn trim(m: &Member, ends: &[Option<Plane>; 2], end: End, targets: &[Target<'_>], gap: f64) -> Result<[Option<Cut>; 2], TrimRefusal> {
    trim_indexed(m, ends, end, targets, gap).map(|hits| hits.map(|hit| hit.map(|(_, cut)| cut)))
}

/// A flat cut and the target that supplied it, for each end. Keep the indices
/// so a batch can report targets that none of its members used.
pub fn trim_indexed(
    m: &Member,
    ends: &[Option<Plane>; 2],
    end: End,
    targets: &[Target<'_>],
    gap: f64,
) -> Result<[Option<(usize, Cut)>; 2], TrimRefusal> {
    let axis = km::axis(&m.0, ends).map_err(|why| TrimRefusal::Member { target: None, why })?;
    let mut out = [None, None];
    for (k, target) in targets.iter().enumerate() {
        let refused = |why| TrimRefusal::Member { target: Some(k), why };
        let cut = match target {
            Target::Member { member, ends: target_ends, side } => {
                let target_axis = km::axis(&member.0, target_ends).map_err(refused)?;
                km::butt(&m.0, &axis, end, &member.0, &target_axis, *side, gap).map_err(refused)?
            }
            Target::Plane(plane) => km::to_plane(&m.0, &axis, end, plane, gap),
            Target::Point(at) => km::to_point(&m.0, &axis, end, *at, gap),
            Target::Line { at, along } => km::to_line(&m.0, &axis, end, *at, *along, gap).map_err(refused)?,
        };
        let Some((which, cut)) = cut else { continue };
        if let Some((first, _)) = out.get(which).copied().flatten() {
            return Err(TrimRefusal::SameEnd { first, second: k, end: which });
        }
        if let Some(slot) = out.get_mut(which) {
            *slot = Some((k, cut));
        }
    }
    if out.iter().all(Option::is_none) {
        return Err(TrimRefusal::MeetsNone);
    }
    Ok(out)
}

/// How far to move copies of a coping target to stand `gap` off its flat faces (unit outward
/// `normals`) and the corners between them ([`km::gap_moves`]).
#[must_use]
pub fn gap_moves(normals: &[[f64; 3]], gap: f64) -> Vec<[f64; 3]> {
    km::gap_moves(normals, gap)
}

/// The end of `m` (now cut at `ends`) run on past a body whose box runs `lo` to `hi`, to be
/// coped to it: the end nearer the box's middle, or the one `end` asks for, a section's reach
/// past the box's far corners, never shortened. `inside` is a point of the section's material,
/// in its own coordinates.
///
/// # Errors
/// The kernel's refusal of `m`'s ends.
pub fn run_on(m: &Member, ends: &[Option<Plane>; 2], end: End, lo: Vec3, hi: Vec3, inside: Vec2) -> Result<RunOn, Refusal> {
    let axis = km::axis(&m.0, ends)?;
    Ok(km::run_on(&m.0, &axis, end, lo, hi, inside))
}
