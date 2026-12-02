//! The frame-member trim workflow: a straight frame member laid out along its line, where its ends cross
//! its middle line, the range its section is extruded over, and which end each trim target moves
//! and where it is cut.
//!
//! Each is a recipe of `crate::prism_member` calls: they compute the middle line, the crossings
//! (where lines meet is the kernel's), the butt joints, the cuts against planes and the extrusion
//! range; this layer converts the record's planes and vectors, takes the targets in turn,
//! keeps the end each one moves, and refuses two targets that move the same end or none that
//! meets the member. It computes no geometric quantity.

use crate::prism_member as km;
use crate::vec::{Frame, record_v3, v2, v3};
use solidcraft_kernel_api::{Lines, Plane, Vec2, Vec3};

pub use crate::prism_member::{MAX_REACH, Refusal};
pub use solidcraft_kernel_api::record::frame::{Axis, Cut, End, Extent, MemberData, Side};

/// A frame member laid out: its section's plane at the line's start (the profile's own origin
/// at the plane's origin, its normal along the line), its line and its section's box.
#[derive(Clone, Debug, PartialEq)]
pub struct Member(km::Member);

impl Member {
    /// The member along the line from `start` to `end` with its section in `section`, the
    /// section's box `lo`..`hi` in the plane's coordinates.
    ///
    /// # Errors
    /// [`Refusal::Degenerate`] when the line has no length, the box is empty, a number is not
    /// finite or the plane's axes are not unit and square (`crate::prism_member::Member::along`).
    pub fn along(section: &Plane, start: Vec3, end: Vec3, lo: Vec2, hi: Vec2) -> Result<Self, Refusal> {
        km::Member::along(Frame::of(section), v3(start), v3(end), v2(lo), v2(hi)).map(Self)
    }

    /// Its frame, direction, length and section box, field for field.
    #[must_use]
    pub fn data(&self) -> MemberData {
        crate::convert::record_member(&self.0)
    }

    /// The member whose data is `data`, checked as the kernel checks its own members
    /// (`crate::prism_member::Member::from_parts`): every member's own [`Member::data`]
    /// makes that member again, field for field.
    ///
    /// # Errors
    /// [`Refusal::Degenerate`] for data [`Member::along`] never gives: a number not finite, a
    /// plane or direction not unit and square, a length not above zero or an empty box.
    pub fn from_data(data: &MemberData) -> Result<Self, Refusal> {
        km::Member::from_parts(Frame::of(&data.frame), v3(data.dir), data.length, v2(data.lo), v2(data.hi)).map(Self)
    }

    /// The line's unit direction.
    #[must_use]
    pub fn dir(&self) -> Vec3 {
        record_v3(self.0.dir)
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

/// Why a trim of one member can't be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrimRefusal {
    /// The kernel's refusal, for the member (`target` none) or for target `target`.
    Member {
        /// The target, by index, it is about; none: the trimmed member.
        target: Option<usize>,
        /// The kernel's reason.
        why: Refusal,
    },
    /// Targets `first` and `second` (by index) both move end `end` (0 the start, 1 the end).
    SameEnd {
        /// The first target that moves it.
        first: usize,
        /// The second.
        second: usize,
        /// The end.
        end: usize,
    },
    /// None of the targets meets the member.
    MeetsNone,
}

/// The record's ends (start, end) as the kernel's frames.
fn frames(ends: &[Option<Plane>; 2]) -> [Option<Frame>; 2] {
    ends.each_ref().map(|e| e.as_ref().map(Frame::of))
}

/// The middle line of `m` and where its `ends` (start, end: the plane each is cut in, or square
/// at the line's end) cross it.
///
/// # Errors
/// [`Refusal::RunsAlong`] when an end's plane runs along the member.
pub fn axis<K: Lines>(kernel: &K, m: &Member, ends: &[Option<Plane>; 2]) -> Result<Axis, Refusal> {
    km::axis(kernel, &m.0, &frames(ends)).map(|a| crate::convert::record_axis(&a))
}

/// The range `m`'s section is extruded over for its `ends`, and which ends are then cut at a
/// slant in their planes.
///
/// # Errors
/// The kernel's refusal: an end facing the wrong way, too far, or ends that cross.
pub fn extent<K: Lines>(kernel: &K, m: &Member, ends: &[Option<Plane>; 2]) -> Result<Extent, Refusal> {
    km::extent(kernel, &m.0, &frames(ends)).map(|e| crate::convert::record_extent(&e))
}

/// Where the ends (start, end) of `m`, now as `ends`, are cut after trimming it to `targets`: each
/// end a target moves where the kernel cuts it (`gap` short of the target), none for an end no
/// target moves. `end` chooses which end each target moves.
///
/// # Errors
/// A [`TrimRefusal`]: the kernel's for the member or a target, two targets moving one end, or
/// none meeting the member.
pub fn trim<K: Lines>(
    kernel: &K,
    m: &Member,
    ends: &[Option<Plane>; 2],
    end: End,
    targets: &[Target<'_>],
    gap: f64,
) -> Result<[Option<Cut>; 2], TrimRefusal> {
    let axis = km::axis(kernel, &m.0, &frames(ends)).map_err(|why| TrimRefusal::Member { target: None, why })?;
    let mut out: [Option<Cut>; 2] = [None, None];
    let mut by: [Option<usize>; 2] = [None, None];
    for (k, target) in targets.iter().enumerate() {
        let refused = |why| TrimRefusal::Member { target: Some(k), why };
        let cut = match target {
            Target::Member { member, ends: target_ends, side } => {
                let target_axis = km::axis(kernel, &member.0, &frames(target_ends)).map_err(refused)?;
                km::butt(kernel, &m.0, &axis, crate::convert::end(end), &member.0, &target_axis, side.map(crate::convert::side), gap)
                    .map_err(refused)?
            }
            Target::Plane(plane) => km::to_plane(kernel, &m.0, &axis, crate::convert::end(end), &Frame::of(plane), gap),
            Target::Point(at) => km::to_point(kernel, &m.0, &axis, crate::convert::end(end), v3(*at), gap),
            Target::Line { at, along } => km::to_line(kernel, &m.0, &axis, crate::convert::end(end), v3(*at), v3(*along), gap).map_err(refused)?,
        };
        let Some((which, cut)) = cut else { continue };
        if let Some(first) = by.get(which).copied().flatten() {
            return Err(TrimRefusal::SameEnd { first, second: k, end: which });
        }
        if let (Some(slot), Some(e)) = (by.get_mut(which), out.get_mut(which)) {
            *slot = Some(k);
            *e = Some(crate::convert::record_cut(&cut));
        }
    }
    if by.iter().all(Option::is_none) {
        return Err(TrimRefusal::MeetsNone);
    }
    Ok(out)
}

/// Where a member is run on to be coped to a body ([`run_on`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RunOn {
    /// The end (0 the start, 1 the end) run on.
    pub which: usize,
    /// Its square cut past the body's box, its normal out of the member.
    pub cut: Cut,
    /// A point of the member's material to keep: the piece holding it is the member coped.
    pub keep: Vec3,
    /// A point of the run-on material past the box: a cope that left it in the kept piece did
    /// not cut across the member.
    pub past: Vec3,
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
pub fn run_on<K: Lines>(kernel: &K, m: &Member, ends: &[Option<Plane>; 2], end: End, lo: Vec3, hi: Vec3, inside: Vec2) -> Result<RunOn, Refusal> {
    let axis = km::axis(kernel, &m.0, &frames(ends))?;
    let r = km::run_on(&m.0, &axis, crate::convert::end(end), v3(lo), v3(hi), v2(inside));
    Ok(RunOn { which: r.which, cut: crate::convert::record_cut(&r.cut), keep: record_v3(r.keep), past: record_v3(r.past) })
}
