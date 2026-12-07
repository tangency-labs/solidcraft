//! The size that builds, where a refusal computed one: [`Fit`], what it sizes ([`FitMeasure`]),
//! which way a size must move to reach it ([`Bound`]), and the blend's own measure of it
//! ([`FitKind`]).
//!
//! Upstream: the fork's `NoteFitRadius`, `GetFitRadius`, `GetFitEdge` and `GetFitKind`
//! (`SM_FIT_RADIUS`, `SM_FIT_SCALE`, `SM_FIT_CHORD`) for [`FitKind`]; the rest is solidcore's own.
//!
//! | Rust | Upstream |
//! |---|---|
//! | [`FitKind`] | the fork's `SM_FIT_RADIUS`, `SM_FIT_SCALE`, `SM_FIT_CHORD` |
//! | [`Fit`], [`FitMeasure`], [`Bound`] | none: solidcore's own |

/// Which way a size must move from the asked one to meet the refusing check: down to a
/// [`Fit`]'s size at most, or up to it at least. It says nothing of sizes the other checks of
/// the operation refuse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bound {
    /// The check is met at most at the fit's size (a radius, a wall, a leg, a depth).
    AtMost,
    /// The check is met at least at the fit's size (a setback, a face's height above the
    /// smallest arc).
    AtLeast,
}

/// What a failure's [`Fit`] sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FitMeasure {
    /// A round's radius, or an equal chamfer's offset.
    Radius,
    /// A factor on a chamfer's two offsets.
    Scale,
    /// A chord round's width.
    Chord,
    /// A corner's setback.
    Setback,
    /// An offset's wall (its distance).
    Wall,
    /// A distance (an extension's, a chamfer's).
    Distance,
    /// A weld bead's leg: from the joint line to the toe, straight.
    Leg,
    /// A weld bead's sagitta: how far the arc's middle may stand off the chord.
    Sagitta,
}

impl FitMeasure {
    /// The measure's name, as a message words it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Radius => "radius",
            Self::Scale => "scale",
            Self::Chord => "chord",
            Self::Setback => "setback",
            Self::Wall => "wall",
            Self::Distance => "distance",
            Self::Leg => "leg",
            Self::Sagitta => "sagitta",
        }
    }
}

/// What a refused blend's fit sizes, in the blend's own terms (the fork's `SM_FIT_RADIUS`,
/// `SM_FIT_SCALE`, `SM_FIT_CHORD`, whose numbers it keeps).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FitKind {
    /// `SM_FIT_CHORD`: a chord width.
    Chord = 2,
    /// `SM_FIT_RADIUS`: a constant ball's radius (a round's radius, an equal chamfer's
    /// solver radius).
    #[default]
    Radius = 0,
    /// `SM_FIT_SCALE`: the factor on two unequal offsets (a chamfer of two distances).
    Scale = 1,
}

impl From<FitKind> for FitMeasure {
    fn from(kind: FitKind) -> Self {
        match kind {
            FitKind::Radius => Self::Radius,
            FitKind::Scale => Self::Scale,
            FitKind::Chord => Self::Chord,
        }
    }
}

/// The size that builds where a refusal computed one, for the edge `E` of the caller's body
/// whose blend it sizes. The kernel names that edge by its own type (`solidcore::error::Fit` is
/// this with the kernel's `TargetEdge`); this crate names no topology.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct Fit<E> {
    /// The size: `> 0`, or `0` when no size builds (then `bound` and `inclusive` say nothing).
    pub size: f64,
    /// What it sizes.
    pub measure: FitMeasure,
    /// Which way a size must move from it: the sizes that build lie at most, or at least, `size`.
    pub bound: Bound,
    /// `true` when the refusing check passes at `size` itself (a closed bound, so a retry at
    /// `size` meets this check); `false` when it passes only short of `size` (an open bound).
    pub inclusive: bool,
    /// The edge of the caller's body whose blend it sizes, when it is one's.
    pub edge: Option<E>,
}

impl<E> Fit<E> {
    /// A closed fit: `size`, measured as `measure`, bounding the sizes that build from `bound`'s
    /// side, and met by a request at `size` itself; for the blend of `edge` when there is one.
    #[must_use]
    pub const fn closed(size: f64, measure: FitMeasure, bound: Bound, edge: Option<E>) -> Self {
        Self {
            size,
            measure,
            bound,
            inclusive: true,
            edge,
        }
    }

    /// An open fit: as [`Fit::closed`], but the refusing check passes only short of `size`.
    #[must_use]
    pub const fn open(size: f64, measure: FitMeasure, bound: Bound, edge: Option<E>) -> Self {
        Self {
            size,
            measure,
            bound,
            inclusive: false,
            edge,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A closed fit is met at its size and an open one is not; both keep size, measure, bound
    /// and edge as given.
    #[test]
    fn a_fit_keeps_its_bound_and_whether_its_size_builds() {
        for bound in [Bound::AtMost, Bound::AtLeast] {
            let closed = Fit::closed(2.5, FitMeasure::Leg, bound, Some(7_u32));
            let open = Fit::open(2.5, FitMeasure::Leg, bound, Some(7_u32));
            for (fit, inclusive) in [(closed, true), (open, false)] {
                assert_eq!(fit.size, 2.5);
                assert_eq!(fit.measure, FitMeasure::Leg);
                assert_eq!(fit.bound, bound);
                assert_eq!(fit.inclusive, inclusive);
                assert_eq!(fit.edge, Some(7));
            }
            assert_ne!(closed, open);
        }
    }

    /// The blend's kinds keep the fork's numbers, and each is the measure of the same name.
    #[test]
    fn a_blend_fit_kind_keeps_the_forks_number_and_its_measure() {
        for (kind, number, measure) in [
            (FitKind::Radius, 0, FitMeasure::Radius),
            (FitKind::Scale, 1, FitMeasure::Scale),
            (FitKind::Chord, 2, FitMeasure::Chord),
        ] {
            assert_eq!(kind as i32, number);
            assert_eq!(FitMeasure::from(kind), measure);
            assert_eq!(
                FitMeasure::from(kind).name(),
                format!("{kind:?}").to_lowercase()
            );
        }
        assert_eq!(FitKind::default(), FitKind::Radius);
    }
}
