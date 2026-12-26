//! Developing a sheet metal part from its surfaces into its flat pattern, and folding the flat
//! back onto the part.
//!
//! The older builder makes the solid from what [`fold`] gives, which #6748 rules out. Step 59 of
//! `docs/design/sheet-kinds.md` ends that, and [`fold`] then only links the two views. A panel with no
//! exact flat is a panel all the same: it is this module that can't take it, not the sheet.
//!
//! A [`Sheet`] is a sheet metal part's surfaces, kept as the master: its panels, each drawn in its
//! own chart (a map of the panel's surface onto the plane that keeps lengths and angles), and the
//! joints where panels meet. A bend joint is anchored where the two panels' surfaces would meet
//! (the virtual sharp), so a bend's radius, the thickness and the K-factor stay values of the
//! bend: nothing in the panels depends on them. A hem, which has no sharp, is anchored at its
//! tangent lines. A roll is a panel of its own, on a cylinder or a cone, whose radius is its
//! geometry; a seam joins it to its neighbours, and a rip cuts panels apart. Every panel lies on a
//! plane, a right circular cylinder or a right circular cone, whose flat has a closed form
//! (ε = 0); a free-form surface's has none, and is no panel's: [`Surface`] cannot name one.
//!
//! [`develop`] lays the sheet out flat. Each panel goes onto its neutral surface first (for a
//! planar panel, its own shape; for a roll, longer or shorter round it). One panel's chart is
//! the flat frame; every panel a chain of bends and seams reaches from it is turned and shifted
//! so that each bend's zone, as wide as its neutral arc is long (`θ (R + K T)`), fits between its
//! two panels and each seam's panels meet edge to edge. A rigid motion maps every kind of profile
//! segment to one of its own kind, so lines, arcs, conics and splines come out as the panels have
//! them. The pieces (each panel less its trims, and the zones) are joined by the caller's planar
//! booleans.
//!
//! [`fold`] puts the developed sheet back in space: each piece where the caller says it lies, and
//! each of its panels where its bends and seams put it, so that every point of the flat pattern,
//! at any depth through the sheet, has its place on the folded sheet.
//!
//! What is exact and what is not:
//! - A panel's flat is the kernel's chart of its surface at the neutral depth
//!   (`solidcraft_kernel::developables`). A plane's flat is its own chart, a cylinder's a linear
//!   map of its chart (a line stays a line, an arc becomes exact elliptical conics, every Bézier
//!   and conic keeps its kind), a cone's polar: a ruling stays a line and a circle round the axis
//!   becomes an arc about the apex. A bend's zone is its neutral arc's length wide, and its fold
//!   and unfold are inverses ([`Bent::point`], [`Bent::unwrapped`]). A surface's first fundamental
//!   form is its closed form.
//! - Proved within the chart's follow tolerance (`FOLLOW_TOL`, 1e-4 mm), not exactly: any other
//!   curve on a cone (a line across both its parameters is a spiral in the flat), by the kernel's
//!   cubic Hermite spans, each with a bound proved by interval enclosures of its derivatives.
//! - Followed within a stated distance, not exactly: a rip's edge given only as points by a cubic
//!   spline through them; a torn end of a zone by a cubic spline checked against its curve at
//!   samples. Neither is a certificate.
//! - Proved within a tolerance, not exactly: a curve carried into the flat by a map of closed
//!   form (a cut's outline read off its walls, in the application), by cubic pieces each proved
//!   within the tolerance of it from bounds on the curve's derivatives and the map's, every bound
//!   rounded outward ([`hermite`]).
//!
//! The data has a record twin (`solidcore-record`'s `develop`), copied field by field by
//! `solidcore-convert`; `solidcore-ops`' `develop` is the call applications make.
//!
//! Not upstream: SolidCraft's sheet development (`crates/feature-sheet-metal`, MIT OR Apache-2.0), moved into
//! the kernel so that the application computes no geometry (docs/layers.md §1).
//!
//! | Rust                         | SolidCraft (`crates/feature-sheet-metal`)        |
//! |------------------------------|--------------------------------------|
//! | [`develop`]                  | `develop::develop`                   |
//! | [`fold`]                     | `fold::fold`                         |
//! | [`crossings`]                | `develop::crossings`                 |
//! | [`curve_through`]            | `develop::curve_through`             |
//! | [`Refusal`]                  | `DevelopError` (typed: no strings)   |
//! | [`tear_slit`]                | `crates/doc`'s `tear_slits`          |
//! | [`inside_corner_slit`]       | `crates/doc`'s `slit_inside_corners` |
//! | [`inside_corner_depth`]      | `crates/doc`'s `sheet_eval`          |
//! | [`corner_spread`]            | `crates/doc`'s `sheet_eval`          |
//! | [`stretch_through`]          | `crates/doc`'s `slit_edge`           |
//! | [`opening_corner_slit`]      | `crates/doc`'s `cut_opening_corners` |
//! | [`opening_corner_apart`]     | `crates/doc`'s `cut_opening_corners` |
//! | [`wall_to_corner`]           | `crates/doc`'s `cut_opening_corners` |
//! | [`slit_side_across`]         | `crates/doc`'s `cut_opening_corners` |
//! | [`wall_beyond_slit`]         | `crates/doc`'s `cut_opening_corners` |
//! | [`hole_masses`]              | `crates/doc`'s `hole_masses`         |
//! | [`cut_holes`]                | none (`cut: model`, #732)            |
//! | [`overlap_across`]           | `crates/doc`'s `meeting`             |
//! | [`shared_edge_ways`]         | `crates/doc`'s `meeting`             |
//! | [`shared_sides`]             | `crates/doc`'s `refuse_overlaps`     |
//! | [`join_stretches`]           | `crates/doc`'s `refuse_overlaps`     |
//! | [`zone_middle`]              | `crates/doc`'s `refuse_overlaps`     |
//! | [`zones_cross`]              | `crates/doc`'s `refuse_overlaps`     |
//!
//! A profile flange's frame and where its profile lands on its edge ([`profile_frame`],
//! [`edge_fractions`] and the rest of `flange_profile`) are `crates/doc`'s
//! `sheet_surface_profile`, moved here too.
//!
//! Deviations: none (no upstream counterpart). No recursion: layouts and folds walk the joints
//! breadth first, each joint once; root isolation, span crossings and refinements run on explicit
//! stacks with fixed budgets. Work limits: [`MAX_PANELS`], [`MAX_JOINTS`].

// A comparison that is not true takes the refusing branch, so a NaN is refused too.
#![allow(clippy::neg_cmp_op_on_partial_ord)]

mod bead;
mod chart;
mod contour;
mod corner_tail;
mod flange_profile;
#[allow(clippy::module_inception, reason = "the kernel's `develop::flat`, moved with its parent, which is `flat` here")]
mod flat;
mod fold;
mod holes;
mod layout;
mod meet;
mod perforation;
mod prune;
pub(crate) mod refusal;
mod sheet;
mod slit;

pub use bead::{
    BeadAgainst, BeadRefusal, CREASE_TOL, MIN_BEAD_RADIUS, MIN_BEND_RISE, bead_against, bead_flank_angle, bead_footprint, bead_form, bead_note,
    bead_outline, line_in_chart, segment_in_region,
};
pub use contour::{ContourRefusal, offset_closed_contour, offset_contour};
pub use corner_tail::{
    CornerTailParent, CornerTailWithHistory, retarget_corner_tail, retarget_corner_tail_with_history, set_back_past, set_back_past_to_line,
    set_back_past_to_line_with_history, set_back_past_with_history,
};

pub use flange_profile::{ProfileFrame, anchor_past_outer_sharp, edge_fractions, profile_frame, profile_tilt, shift_along};
pub use fold::{Bent, Fold, fold, round_axis, same_axis};
pub use holes::{Circle, note_beside, same_circle};
pub use layout::{crossings, curve_through, develop};
#[cfg(feature = "test-support")]
pub use layout::{folds_so_far, the_flat_fails_from_now_on};
pub use meet::{join_stretches, overlap_across, rip_gap_limit, shared_edge_ways, shared_sides, zone_middle, zones_cross};
pub use perforation::{HoleBend, HoleRefusal, cut_holes, flat_hole_masses, hole_masses};
pub use refusal::{CornerTailRefusal, JointRefusal, PanelRefusal, Refusal, RuleRefusal};
pub use solidcraft_math::{Rigid2, Rigid3};

pub use slit::{
    ApartCorner, corner_spread, inside_corner_depth, inside_corner_slit, opening_corner_apart, opening_corner_slit, slit_side_across,
    stretch_through, tear_slit, wall_beyond_slit, wall_to_corner,
};

/// The most panels one development takes: a work limit, never a truncation.
pub const MAX_PANELS: usize = 10_000;
/// The most joints one development takes: a work limit, never a truncation.
pub const MAX_JOINTS: usize = 20_000;

#[cfg(test)]
mod tests;
pub use crate::data::{
    Anchor, Bead, BeadFace, BeadForm, BeadOutline, BeadPart, BeadSection, Bend, Corner, CornerRelief, Cut, Datum, Development, EdgeFrom, FlatPanel,
    FormEdge, FormFace, FormSurface, HoleMass, HolePanel, Joint, JointKind, Lap, Mismatch, Panel, Relief, Rip, Sheet, Surface, Tail, Trim, Zone,
    ZoneEnds,
};
