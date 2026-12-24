//! Sheet development for SolidCraft: a sheet metal part's surfaces ([`Sheet`]) laid out flat,
//! folded back, and the motions that place panels, all computed here on plain values
//! (`crate::flat`); curves carried into the flat go through the router's `developables`. This
//! crate words a refusal for the user ([`DevelopError`]).
//!
//! The motions and bends take their maths as methods of extension traits: `use
//! crate::prelude::*` to call `place.region(&r)` or `bend.allowance(t, k)`.
//!
//! [`Query`] answers exact questions of a B-rep record, as reading a sheet off a body asks them
//! (`solidcraft_kernel::query`).
//!
//! [`hermite`] follows a curve carried into the flat by cubic pieces, each proved within a
//! tolerance of it.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

mod blank;

pub use blank::{BlankAxes, BlankBounds, blank_bounds};

pub use crate::data::Anchor;
pub use crate::data::Bead;
pub use crate::data::BeadFace;
pub use crate::data::BeadForm;
pub use crate::data::BeadOutline;
pub use crate::data::BeadPart;
pub use crate::data::BeadSection;
pub use crate::data::Bend;
pub use crate::data::Corner;
pub use crate::data::CornerRelief;
pub use crate::data::Cut;
pub use crate::data::Datum;
pub use crate::data::Development;
pub use crate::data::EdgeFrom;
pub use crate::data::FlatPanel;
pub use crate::data::FormEdge;
pub use crate::data::FormFace;
pub use crate::data::FormSurface;
pub use crate::data::HoleMass;
pub use crate::data::HolePanel;
pub use crate::data::Joint;
pub use crate::data::JointKind;
pub use crate::data::Lap;
pub use crate::data::Mismatch;
pub use crate::data::Panel;
pub use crate::data::Relief;
pub use crate::data::Rigid2;
pub use crate::data::Rigid3;
pub use crate::data::Rip;
pub use crate::data::Sheet;
pub use crate::data::Surface;
pub use crate::data::Tail;
pub use crate::data::Trim;
pub use crate::data::Zone;
pub use crate::data::ZoneEnds;
pub use crate::route::BeadAgainst;
pub use crate::route::BeadRefusal;
pub use crate::route::Bent;
pub use crate::route::ContourRefusal;
pub use crate::route::CornerTailParent;
pub use crate::route::CornerTailRefusal;
pub use crate::route::CornerTailWithHistory;
pub use crate::route::Fold;
pub use crate::route::HoleBend;
pub use crate::route::HoleRefusal;
pub use crate::route::MIN_BEAD_RADIUS;
pub use crate::route::ProfileFrame;
pub use crate::route::anchor_past_outer_sharp;
pub use crate::route::bead_against;
pub use crate::route::bead_flank_angle;
pub use crate::route::bead_footprint;
pub use crate::route::crossings;
pub use crate::route::curve_through;
pub use crate::route::cut_holes;
pub use crate::route::edge_fractions;
pub use crate::route::flat_hole_masses;
pub use crate::route::hermite;
pub use crate::route::hole_masses;
pub use crate::route::join_stretches;
pub use crate::route::offset_contour;
pub use crate::route::overlap_across;
pub use crate::route::profile_frame;
pub use crate::route::profile_tilt;
pub use crate::route::retarget_corner_tail;
pub use crate::route::retarget_corner_tail_with_history;
pub use crate::route::segment_in_region;
pub use crate::route::set_back_past;
pub use crate::route::set_back_past_to_line;
pub use crate::route::set_back_past_to_line_with_history;
pub use crate::route::set_back_past_with_history;
pub use crate::route::shared_edge_ways;
pub use crate::route::shared_sides;
pub use crate::route::shift_along;
pub use crate::route::tear_slit;
pub use crate::route::zone_middle;
pub use crate::route::zones_cross;
pub use solidcraft_kernel::query::Query;

/// The maths of the record's motions, bends and laps (solidcore's), as methods.
pub mod prelude {
    pub use crate::route::BendOps as _;
    pub use crate::route::LapOps as _;
    pub use crate::route::Rigid2Ops as _;
    pub use crate::route::Rigid3Ops as _;
}

pub use crate::route::JointRefusal;
use crate::route::{PanelRefusal, Refusal, RuleRefusal};

/// Why a sheet is not laid out or folded, in SolidCraft's words (solidcore's [`Refusal`]).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DevelopError {
    #[error("the sheet has no panel {0}")]
    NoPanel(usize),
    #[error("panel {0}: {1}")]
    Panel(usize, &'static str),
    /// A joint the layout refused, and why: the caller names the joint's edge in its own terms
    /// (an index means nothing to a user, #33844).
    #[error("joint {0}: {words}", words = joint_words(*.1))]
    Joint(usize, JointRefusal),
    #[error("the sheet exceeds the development's work limit")]
    TooLarge,
    #[error("the sheet's rule: {0}")]
    Rule(&'static str),
    #[error("the fold takes a place in space for each of the flat's {0} pieces")]
    Roots(usize),
}

impl From<Refusal> for DevelopError {
    fn from(r: Refusal) -> DevelopError {
        match r {
            Refusal::NoPanel(i) => DevelopError::NoPanel(i),
            Refusal::Panel { panel, why } => DevelopError::Panel(panel, panel_words(why)),
            Refusal::Joint { joint, why } => DevelopError::Joint(joint, why),
            Refusal::TooLarge => DevelopError::TooLarge,
            Refusal::Rule(RuleRefusal::Thickness) => DevelopError::Rule("the thickness must be more than 0"),
            Refusal::Rule(RuleRefusal::KFactor) => DevelopError::Rule("the K-factor must be between 0 and 1"),
            Refusal::Roots(n) => DevelopError::Roots(n),
        }
    }
}

fn panel_words(why: PanelRefusal) -> &'static str {
    match why {
        PanelRefusal::RollRadius => "a roll's radius must be more than the sheet's thickness",
        PanelRefusal::ConeHalfAngle => "a cone's rulings make more than 0 and less than a quarter turn with its axis",
        PanelRefusal::ConeApex => "the cone's neutral surface would pass its apex inside the panel",
        PanelRefusal::CutUnplaced => "a cut lies on a panel the flat has no place for",
        PanelRefusal::ConeSpiral => "a curve across the cone's panel cannot be followed within the flat's distance",
        PanelRefusal::NotFinite => "a number of the panel is not finite",
        PanelRefusal::ChartRefused => "the panel's surface could not be laid flat",
    }
}

/// Why a joint is refused, in SolidCraft's words.
pub fn joint_words(why: JointRefusal) -> &'static str {
    match why {
        JointRefusal::NoDirection => "an anchor has no direction",
        JointRefusal::NotUnit => "an anchor's direction is not a unit vector",
        JointRefusal::OnePanel => "both anchors are on one panel",
        JointRefusal::BendRange => "a bend turns more than 0 and at most a half turn, round a radius of 0 or more",
        JointRefusal::BendNeutral => "a bend's own K-factor leaves its neutral arc a radius of more than 0",
        JointRefusal::HalfTurnSharp => "a half turn has no virtual sharp: anchor it at its tangent lines",
        JointRefusal::ZoneEnds => "the zone's ends are not numbers",
        JointRefusal::BendOnRoll => "not supported yet: a bend on the edge of a roll",
        JointRefusal::RipPoints => "a rip's edge has two or more points on each panel, and a turn at each",
        JointRefusal::RipNotFinite => "a rip's edge is not numbers",
        JointRefusal::RipLap => "a rip cuts 0 or more from each side",
        JointRefusal::OverlapRange => "an overlap has a gap of more than 0 and covers more than 0 and at most the sheet's thickness",
        JointRefusal::OverlapTurn => "an overlap needs a corner between 0 and 180 degrees",
        JointRefusal::OverlapArcRadius => "a full overlap would collapse or invert a circular edge",
        JointRefusal::RipOffSurface => "a rip's edge leaves its panel's surface",
        JointRefusal::RipOffOutline => "a rip's edge is not on its panel's outline",
        JointRefusal::RipAgainstOutline => "a rip's edge runs against its panel's outline",
        JointRefusal::TornEnd => "a torn end of the zone strays further from the curve it follows than its tolerance",
        JointRefusal::OutlineEnd => {
            "an edge beside the bend's end doesn't run on to the bend line (it turns back, or runs along the bend's edge), so the bend's end can't follow it"
        }
        JointRefusal::OutlineFit => "the bend's end can't follow the curve of an edge beside it through the bend closely enough",
        JointRefusal::CutFit => "a hole or notch a panel has under the bend can't be carried into the bend closely enough",
        JointRefusal::NoFrame => "an anchor has no frame on its panel",
    }
}

#[cfg(feature = "test-support")]
static THE_FLAT_FAILS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Makes [`develop`] fail at every call, for the rest of the process: the test that builds every sheet
/// part without a flat (#6748, check 8 of `docs/design/sheet-kinds.md`) runs in a process of its own.
#[cfg(feature = "test-support")]
pub fn the_flat_fails_from_now_on() {
    THE_FLAT_FAILS.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Lays the sheet out flat (solidcore's `develop`): `anchors` says where some panels' neutral
/// charts lie in the flat frame.
pub fn develop(sheet: &Sheet, anchors: &[(usize, Rigid2)]) -> Result<Development, DevelopError> {
    #[cfg(feature = "test-support")]
    if THE_FLAT_FAILS.load(std::sync::atomic::Ordering::SeqCst) {
        return Err(DevelopError::Rule("this test has switched the flat off"));
    }
    crate::route::develop(sheet, anchors).map_err(DevelopError::from)
}

/// Folds a developed sheet (solidcore's `fold`): `roots` says where the first panel of each of
/// the development's pieces lies in space.
pub fn fold(sheet: &Sheet, dev: &Development, roots: &[Rigid3]) -> Result<Fold, DevelopError> {
    crate::route::fold(sheet, dev, roots).map_err(DevelopError::from)
}

/// Shared compile-time input: `skills/solidcraft-sheetmetal/reference.md`.
pub const SHEETMETAL_REFERENCE: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-sheetmetal/reference.md"));
/// Path for file-based readers of `skills/solidcraft-sheetmetal/reference.md`.
pub const SHEETMETAL_REFERENCE_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../skills/solidcraft-sheetmetal/reference.md");
pub mod data;
pub mod flat;
pub mod ops;
pub mod route;
