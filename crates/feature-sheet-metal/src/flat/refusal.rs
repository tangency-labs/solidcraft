//! Why a sheet is not laid out or folded, as data: the panel or joint it is about and the cause.
//! An application words these for its users.
//!
//! Not upstream (SolidCraft's sheet development, moved into the kernel, docs/layers.md §1).
//!
//! Deviations: none (no upstream counterpart). No recursion.

/// Why a sheet is not laid out ([`super::develop`]) or folded ([`super::fold`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// An anchor, a cut or the call names a panel the sheet does not have.
    NoPanel(usize),
    /// A panel the development cannot lay out, and why.
    Panel {
        /// The panel.
        panel: usize,
        /// Why.
        why: PanelRefusal,
    },
    /// A joint the development cannot lay out, and why.
    Joint {
        /// The joint.
        joint: usize,
        /// Why.
        why: JointRefusal,
    },
    /// More panels or joints than one development takes ([`super::MAX_PANELS`],
    /// [`super::MAX_JOINTS`]): a work limit, never a truncation.
    TooLarge,
    /// The sheet's thickness or K-factor, and which.
    Rule(RuleRefusal),
    /// The fold takes one place in space for each of the flat's pieces: how many it has.
    Roots(usize),
    /// A test has switched the flat off ([`super::the_flat_fails_from_now_on`]).
    #[cfg(feature = "test-support")]
    SwitchedOff,
}

/// Why a panel is not laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelRefusal {
    /// A roll whose radius is 0 or less, or whose neutral surface would be (the material
    /// inward, the sheet thicker than the roll's radius allows).
    RollRadius,
    /// A cone whose rulings make 0 or less, or a quarter turn or more, with its axis.
    ConeHalfAngle,
    /// A cone whose neutral surface would pass its apex inside the panel.
    ConeApex,
    /// A cut drawn on a panel the flat has no place for.
    CutUnplaced,
    /// A curve on a cone, other than a ruling or a circle round its axis, that no pieces the flat
    /// takes are proved to follow within its distance (a panel far past any sheet's size):
    /// refused rather than followed less closely.
    ConeSpiral,
    /// A number of the panel (its radius, its half angle, a point of its region) that is not
    /// finite.
    NotFinite,
    /// A panel the kernel's chart refuses for a reason none of the others names: a segment of its
    /// region the chart cannot read (an arc past two turns, a Bézier of no degree, a weight not
    /// above 0), or a refusal no plane, roll or cone should meet, reported rather than laid
    /// wrong.
    ChartRefused,
}

/// Why a joint is not laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JointRefusal {
    /// An anchor's direction has no length where the layout reads it.
    NoDirection,
    /// An anchor's origin is not finite, or its direction is not a unit vector.
    NotUnit,
    /// A bend or a seam with both anchors on one panel (a rip may part a panel from itself).
    OnePanel,
    /// A bend that turns 0 or less, or more than a half turn, or round a radius below 0 or not
    /// finite.
    BendRange,
    /// A bend whose own K-factor is not finite, or puts its neutral arc at a radius of 0 or less:
    /// nothing to lay flat.
    BendNeutral,
    /// A half turn anchored at its virtual sharp, which it has none of.
    HalfTurnSharp,
    /// A bend zone whose ends are not finite.
    ZoneEnds,
    /// A bend on the edge of a roll: not laid out yet.
    BendOnRoll,
    /// A rip without two or more points of its edge on each panel and a turn at each.
    RipPoints,
    /// A rip whose points, turns or curves are not finite.
    RipNotFinite,
    /// A rip that cuts less than 0, or a number that is not finite, from a side.
    RipLap,
    /// An overlap whose gap is 0 or less, or that covers 0 or less, more than the sheet's
    /// thickness, or a number that is not finite.
    OverlapRange,
    /// An overlap where the sheet runs straight on or turns a half turn: it has no corner for
    /// one panel to cover the other at.
    OverlapTurn,
    /// A planar full overlap would collapse or invert a circular edge.
    OverlapArcRadius,
    /// A rip's edge that leaves its panel's surface where it is cut back.
    RipOffSurface,
    /// A rip's edge that is not on its panel's outline.
    RipOffOutline,
    /// A rip's edge that runs against its panel's outline.
    RipAgainstOutline,
    /// A torn end of the zone that no spline of the most spans keeps within its tolerance of
    /// the curve it follows.
    TornEnd,
    /// A zone's end that follows its panels' outlines (`Relief::Outline`) where an outline runs
    /// along its tangent line at the end, or meets it again before it reaches the sharp.
    OutlineEnd,
    /// A zone's end that follows its panels' outlines where no cubic pieces are proved to follow
    /// an outline's image in the zone within the tolerance.
    OutlineFit,
    /// What a panel's outline leaves out under a bend (a hole there, or a notch in from the
    /// sharp) where no cubic pieces are proved to follow its image in the zone within the
    /// tolerance.
    CutFit,
    /// An anchor with no frame on its panel's surface.
    NoFrame,
}

/// Why the previous setback of a flange side could not be replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CornerTailRefusal {
    /// The shared side has no length.
    NoLength,
    /// The side runs along the bend instead of away from it.
    AlongBend,
    /// The contour contains multiple candidate trims or too few edges to restore one.
    AmbiguousTrim,
    /// The trim has no surrounding outline.
    MissingContour,
    /// The old trim no longer matches the outline beside it.
    ModifiedTrim,
    /// The edge beyond the old trim is not a line.
    CurvedEdgePastTrim,
    /// The edge beyond the old trim runs parallel to the side.
    ParallelEdgePastTrim,
    /// The restored side would not reach beyond the other flange.
    ShortTrim,
    /// The continuation beyond the shared corner has been changed.
    ModifiedSide,
    /// Multiple outline edges could be the taller side.
    AmbiguousSide,
    /// The new setback cannot meet the next straight edge without reversing it.
    CannotSetBack,
}

/// Which of the sheet's rule values is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleRefusal {
    /// The thickness: not more than 0, or not finite.
    Thickness,
    /// The K-factor: not from 0 to 1.
    KFactor,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::NoPanel(i) => write!(f, "no panel {i}"),
            Refusal::Panel { panel, why } => write!(f, "panel {panel}: {why:?}"),
            Refusal::Joint { joint, why } => write!(f, "joint {joint}: {why:?}"),
            Refusal::TooLarge => write!(f, "past the development's work limit"),
            Refusal::Rule(why) => write!(f, "rule: {why:?}"),
            Refusal::Roots(n) => write!(f, "{n} pieces need {n} roots"),
            #[cfg(feature = "test-support")]
            Refusal::SwitchedOff => write!(f, "a test has switched the flat off"),
        }
    }
}

impl std::error::Error for Refusal {}
