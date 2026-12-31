//! Frames: frame-stock paths of lines and arcs (their pieces, traversal, section
//! planes and bend clearance), straight members trimmed to planes and to each other, and gusset
//! plates between two support faces. Their values are the record's
//! (`crate::frame_data`); the refusals are mirrored here, so the application reads why
//! without holding a kernel's types.

use crate::frame_data::{Cut, MemberData, Side};
use cad_values::{Plane, Vec3};

/// Why a frame-stock path or its section can't be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PathRefusal {
    /// A line has no finite direction or has coordinates outside the model's range.
    #[error("the line has no length or has invalid coordinates")]
    Line,
    /// The circle data do not define one finite open arc.
    #[error("the arc needs a finite, open circular path")]
    Arc,
    /// No finite plane can be laid square to the starting tangent.
    #[error("no plane square to the member")]
    Frame,
    /// Two consecutive curves do not meet; the index names the later curve.
    #[error("curve {0} is not connected end to end in path order; pick the curves in order along the path")]
    Connection(usize),
    /// Two consecutive curves do not have the same tangent; the index names the later curve.
    #[error("curve {0} is not tangent to the previous curve; draw a bend arc")]
    Tangency(usize),
    /// The path has no two distinct ends.
    #[error("not supported yet: a continuous member must have two open ends")]
    Closed,
    /// The section reaches the bend axis; the index names that arc.
    #[error("arc {0}: the bend radius is too small for the anchored profile")]
    Bend(usize),
    /// The section has no finite certified bound for bend clearance.
    #[error("not supported yet: the profile has no certified bound for bend clearance")]
    Profile,
    /// The path is empty or longer than the kernel takes.
    #[error("a member path needs 1 to 1000 curves")]
    Count,
}

/// A frame-stock path refused, or a kernel call that failed, in the kernel's words.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum PathFailure {
    /// The kernel refuses the path or its section.
    #[error("{words}")]
    Refused {
        /// Why.
        why: PathRefusal,
        /// The kernel's words for it.
        words: String,
    },
    /// The kernel call itself failed, in its words.
    #[error("{0}")]
    Failed(String),
}

/// Why a straight member, or an end of it, can't be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberRefusal {
    /// The line has no length, or the section box is empty.
    Degenerate,
    /// An end's plane runs along the member.
    RunsAlong,
    /// An end's plane isn't finite, runs along the member, or faces into it.
    WrongWay,
    /// An end would reach farther from the line's start than the kernel takes
    /// (`crate::frames_route::FRAME_MAX_REACH`).
    TooFar,
    /// The ends cross inside the section: nothing of the member is left.
    EndsCross,
    /// The side asked for of the target member faces away from the member butted against it.
    FacesAway,
}

/// Why a trim of one member can't be made (`crate::frames_route::trim_member`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrimRefusal {
    /// The kernel's refusal, for the member (`target` none) or for target `target`.
    Member {
        /// The target, by index, it is about; none: the trimmed member.
        target: Option<usize>,
        /// The kernel's reason.
        why: MemberRefusal,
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

/// What a member is trimmed to (`crate::frames_route::trim_member`).
#[derive(Clone, Copy, Debug)]
pub enum TrimTarget<'a> {
    /// A side of another member, with its ends as they are now (start, end: the plane each is cut
    /// in, or square at the line's end): the side asked for, or the side the trimmed member meets.
    Member {
        /// The target member.
        member: &'a MemberData,
        /// Its ends.
        ends: &'a [Option<Plane>; 2],
        /// The side asked for.
        side: Option<Side>,
    },
    /// A plane.
    Plane(&'a Plane),
    /// A point: the end cut square to the member through it.
    Point(Vec3),
    /// A line through `at` along `along`: the end cut in the plane through it nearest square to
    /// the member ([`MemberRefusal::RunsAlong`] when it runs along the member).
    Line {
        /// A point on the line.
        at: Vec3,
        /// Its direction (any length).
        along: Vec3,
    },
}

/// Where a member is run on to be coped to a body (`crate::frames_route::member_run_on`).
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

/// A gusset's support or plate refused with the kernel's reason, or the kernel's own error.
#[derive(Clone, Debug, PartialEq)]
pub enum GussetFailure<E> {
    /// Refused, with why in the kernel's words: a support off the first face's plane, open or
    /// over-budget loops, no material, a contact that doesn't fit.
    Refused(String),
    /// The kernel's own error.
    Kernel(E),
}

/// A joint plate's joint or layout refused with the kernel's reason, or the kernel's own error.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum JointPlateFailure<E> {
    /// The members' lines don't meet at one point, or one doesn't reach it, in the kernel's words:
    /// after a frame edit, the joint is gone.
    #[error("{0}")]
    Unmet(String),
    /// Refused, with why in the kernel's words.
    #[error("{0}")]
    Refused(String),
    /// The kernel's own error.
    #[error("{0}")]
    Kernel(E),
}
