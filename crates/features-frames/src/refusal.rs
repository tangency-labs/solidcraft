//! A frame member's refusals: why an exact stock path or its section can't be used. The words are
//! the ones users have always read; a refusal is the guarded call's failure (`FrameMember`).

/// Why an exact stock path or its section cannot be used.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// A line has no finite direction or has coordinates outside the model's range.
    #[error("the line has no length or has invalid coordinates")]
    Line,
    /// The circle data do not define one finite open arc.
    #[error("the arc needs a finite, open circular path")]
    Arc,
    /// No finite frame can be laid square to the starting tangent.
    #[error("no plane square to the member")]
    Frame,
    /// Two consecutive curves do not meet; the index names the later curve.
    #[error(
        "curve {0} is not connected end to end in path order; pick the curves in order along the path"
    )]
    Connection(usize),
    /// Two consecutive curves do not have the same tangent; the index names the later curve.
    #[error("curve {0} is not tangent to the previous curve; draw a bend arc")]
    Tangency(usize),
    /// Stock must have two distinct ends.
    #[error("not supported yet: a continuous member must have two open ends")]
    Closed,
    /// The section reaches the bend axis; the index names that arc.
    #[error("arc {0}: the bend radius is too small for the anchored profile")]
    Bend(usize),
    /// The section has no finite certified directional enclosure.
    #[error("not supported yet: the profile has no certified bound for bend clearance")]
    Profile,
    /// The path is empty or exceeds the command's bound.
    #[error("a member path needs 1 to 1000 curves")]
    Count,
}
