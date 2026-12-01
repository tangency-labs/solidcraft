//! Sheet development for SolidCraft: solidcore's, re-exported with SolidCraft's wording of its
//! refusals. A sheet metal part's surfaces are the record's
//! (`solidcraft_kernel::api::record::develop`, as the saved model keeps them); laying them out flat, folding the
//! flat back and the motions that place panels are solidcore's (`solidcraft_kernel::develop`, the
//! kernel interface's `Develop` family). Nothing here computes: this crate only names the calls for the
//! sheet features and words a refusal for the user.
//!
//! The record's motions and bends take their maths as methods of extension traits: `use
//! solidcraft_develop::prelude::*` to call `place.region(&r)` or `bend.allowance(t, k)`.
//!
//! [`Query`] answers exact questions of a B-rep record, as reading a sheet off a body asks them:
//! where a point lies on the record's faces and which way they face there, how far it is from an
//! edge, and which faces a ray meets (solidcore's, `solidcraft_kernel::query`).
//!
//! [`hermite`] follows a curve carried into the flat by cubic pieces, each proved within a
//! tolerance of it from bounds on the curve's derivatives and the map's (solidcore's,
//! `solidcraft_kernel::develop::hermite`).

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub use solidcraft_kernel::api::record::develop::Anchor;
pub use solidcraft_kernel::api::record::develop::Bead;
pub use solidcraft_kernel::api::record::develop::BeadFace;
pub use solidcraft_kernel::api::record::develop::BeadForm;
pub use solidcraft_kernel::api::record::develop::BeadOutline;
pub use solidcraft_kernel::api::record::develop::BeadPart;
pub use solidcraft_kernel::api::record::develop::BeadSection;
pub use solidcraft_kernel::api::record::develop::Bend;
pub use solidcraft_kernel::api::record::develop::Corner;
pub use solidcraft_kernel::api::record::develop::CornerRelief;
pub use solidcraft_kernel::api::record::develop::Cut;
pub use solidcraft_kernel::api::record::develop::Datum;
pub use solidcraft_kernel::api::record::develop::Development;
pub use solidcraft_kernel::api::record::develop::EdgeFrom;
pub use solidcraft_kernel::api::record::develop::FlatPanel;
pub use solidcraft_kernel::api::record::develop::FormEdge;
pub use solidcraft_kernel::api::record::develop::FormFace;
pub use solidcraft_kernel::api::record::develop::FormSurface;
pub use solidcraft_kernel::api::record::develop::HoleMass;
pub use solidcraft_kernel::api::record::develop::HolePanel;
pub use solidcraft_kernel::api::record::develop::Joint;
pub use solidcraft_kernel::api::record::develop::JointKind;
pub use solidcraft_kernel::api::record::develop::Lap;
pub use solidcraft_kernel::api::record::develop::Mismatch;
pub use solidcraft_kernel::api::record::develop::Panel;
pub use solidcraft_kernel::api::record::develop::Relief;
pub use solidcraft_kernel::api::record::develop::Rigid2;
pub use solidcraft_kernel::api::record::develop::Rigid3;
pub use solidcraft_kernel::api::record::develop::Rip;
pub use solidcraft_kernel::api::record::develop::Sheet;
pub use solidcraft_kernel::api::record::develop::Surface;
pub use solidcraft_kernel::api::record::develop::Tail;
pub use solidcraft_kernel::api::record::develop::Trim;
pub use solidcraft_kernel::api::record::develop::Zone;
pub use solidcraft_kernel::api::record::develop::ZoneEnds;
pub use solidcraft_kernel::develop::BeadAgainst;
pub use solidcraft_kernel::develop::BeadRefusal;
pub use solidcraft_kernel::develop::Bent;
pub use solidcraft_kernel::develop::BlankAxes;
pub use solidcraft_kernel::develop::BlankBounds;
pub use solidcraft_kernel::develop::ContourRefusal;
pub use solidcraft_kernel::develop::CornerTailParent;
pub use solidcraft_kernel::develop::CornerTailRefusal;
pub use solidcraft_kernel::develop::CornerTailWithHistory;
pub use solidcraft_kernel::develop::Fold;
pub use solidcraft_kernel::develop::HoleBend;
pub use solidcraft_kernel::develop::HoleRefusal;
pub use solidcraft_kernel::develop::MIN_BEAD_RADIUS;
pub use solidcraft_kernel::develop::bead_against;
pub use solidcraft_kernel::develop::bead_flank_angle;
pub use solidcraft_kernel::develop::bead_footprint;
pub use solidcraft_kernel::develop::blank_bounds;
pub use solidcraft_kernel::develop::crossings;
pub use solidcraft_kernel::develop::curve_through;
pub use solidcraft_kernel::develop::cut_holes;
pub use solidcraft_kernel::develop::flat_hole_masses;
pub use solidcraft_kernel::develop::hermite;
pub use solidcraft_kernel::develop::hole_masses;
pub use solidcraft_kernel::develop::offset_contour;
pub use solidcraft_kernel::develop::overlap_across;
pub use solidcraft_kernel::develop::retarget_corner_tail;
pub use solidcraft_kernel::develop::retarget_corner_tail_with_history;
pub use solidcraft_kernel::develop::segment_in_region;
pub use solidcraft_kernel::develop::set_back_past;
pub use solidcraft_kernel::develop::set_back_past_with_history;
pub use solidcraft_kernel::develop::shared_edge_ways;
pub use solidcraft_kernel::develop::tear_slit;
pub use solidcraft_kernel::develop::zone_middle;
pub use solidcraft_kernel::develop::zones_cross;
pub use solidcraft_kernel::query::Query;

/// The maths of the record's motions, bends and laps (solidcore's), as methods.
pub mod prelude {
    pub use solidcraft_kernel::develop::BendOps as _;
    pub use solidcraft_kernel::develop::LapOps as _;
    pub use solidcraft_kernel::develop::Rigid2Ops as _;
    pub use solidcraft_kernel::develop::Rigid3Ops as _;
}

use solidcraft_kernel::develop::{JointRefusal, PanelRefusal, Refusal, RuleRefusal};

/// Why a sheet is not laid out or folded, in SolidCraft's words (solidcore's [`Refusal`]).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DevelopError {
    #[error("the sheet has no panel {0}")]
    NoPanel(usize),
    #[error("panel {0}: {1}")]
    Panel(usize, &'static str),
    #[error("joint {0}: {1}")]
    Joint(usize, &'static str),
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
            Refusal::Joint { joint, why } => DevelopError::Joint(joint, joint_words(why)),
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
        PanelRefusal::ConeSpiral => "a line across the cone's panel needs more pieces than a flat takes to follow",
    }
}

fn joint_words(why: JointRefusal) -> &'static str {
    match why {
        JointRefusal::NoDirection => "an anchor has no direction",
        JointRefusal::NotUnit => "an anchor's direction is not a unit vector",
        JointRefusal::OnePanel => "both anchors are on one panel",
        JointRefusal::BendRange => "a bend turns more than 0 and at most a half turn, round a radius of 0 or more",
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
        JointRefusal::NoFrame => "an anchor has no frame on its panel",
    }
}

/// Lays the sheet out flat (solidcore's `develop`): `anchors` says where some panels' neutral
/// charts lie in the flat frame.
pub fn develop(sheet: &Sheet, anchors: &[(usize, Rigid2)]) -> Result<Development, DevelopError> {
    solidcraft_kernel::develop::develop(sheet, anchors).map_err(DevelopError::from)
}

/// Folds a developed sheet (solidcore's `fold`): `roots` says where the first panel of each of
/// the development's pieces lies in space.
pub fn fold(sheet: &Sheet, dev: &Development, roots: &[Rigid3]) -> Result<Fold, DevelopError> {
    solidcraft_kernel::develop::fold(sheet, dev, roots).map_err(DevelopError::from)
}

/// Shared compile-time input: `skills/solidcraft-sheetmetal/reference.md`.
pub const SHEETMETAL_REFERENCE: &str = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/skills/solidcraft-sheetmetal/reference.md"));
/// Path for file-based readers of `skills/solidcraft-sheetmetal/reference.md`.
pub const SHEETMETAL_REFERENCE_PATH: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../skills/solidcraft-sheetmetal/reference.md");
