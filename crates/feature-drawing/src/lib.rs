//! SolidCraft drawing paper maths: section reach, paper gaps, stroke runs, the centre mark, how far a round reaches, whether arcs span a circle and the window a detail view cuts its pictures to.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod arc_span;
pub mod detail_window;
pub mod drawing_centre_mark;
pub mod gdt_leader;
pub mod leader;
pub mod line_intersection;
pub mod ops;
pub mod paper_gaps;
pub mod polyline_thin;
pub mod round_axes;
pub mod round_gap;
pub mod round_reach;
pub mod section_reach;
pub mod stroke_runs;
pub mod view_break;
pub mod view_orientation;

/// Why a drawing helper refuses its input: the helper and the reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{operation}: {reason}")]
pub struct Refused {
    /// The helper that refuses.
    pub operation: &'static str,
    /// Why.
    pub reason: &'static str,
}

/// A drawing helper's answer.
pub type Result<T> = std::result::Result<T, Refused>;
