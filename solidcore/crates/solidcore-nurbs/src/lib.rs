//! The B-spline basis a kernel and the applications built on it share (docs/design/kernel-layer.md
//! §3, "plain-value maths the kernel needs too goes in the neutral crate"): the knot span used at
//! a parameter, the basis functions alive on it and their derivatives (Piegl & Tiller, *The NURBS
//! Book*, A2.1-A2.3, eq. 2.5, 2.7 and 2.9), on knot vectors given as plain numbers. One
//! implementation: solidcore's plan evaluator (`solidcore::eval::plan`), `solidcore-tess` and
//! `solidcore-ops` re-export these under their own paths, so an application that reaches its kernel
//! through an interface takes the same functions from here with no kernel crate.
//!
//! Unlike `cad-values` and `cad-mesh`, this crate computes: it IS the shared maths, so the
//! no-geometry ban of the neutral value crates does not apply. It takes no kernel type and names
//! no kernel crate. The text is solidcore's plan evaluator's, moved here unchanged (the functions
//! the plan's inner loops call gained `#[inline]`, as they were inlined in one crate before).
#![forbid(unsafe_code)]
// The plan evaluator's text, moved as it is, keeps the lint allowances it had there.
#![allow(
    missing_docs,
    clippy::neg_cmp_op_on_partial_ord,
    clippy::assigning_clones,
    clippy::doc_markdown,
    clippy::return_self_not_must_use,
    clippy::if_not_else,
    clippy::map_unwrap_or,
    clippy::cast_lossless,
    clippy::must_use_candidate,
    clippy::unreadable_literal,
    clippy::many_single_char_names
)]

// Moved from the plan evaluator unchanged; rustfmt skips them there (`eval::plan`) and here.
#[rustfmt::skip]
pub mod basis;
pub mod carry;
#[rustfmt::skip]
mod span;

pub use span::{basis_ders, basis_ders_into, basis_ders_upto, basis_funs, span_of};

mod knot_span;
pub use knot_span::{find_span, reversed_metadata, DOMAIN_ROUNDING};

pub mod bernstein;
pub mod clamped;
pub mod form_fill;
pub mod interpolation;
pub mod knot_cut;
pub mod layout;
pub mod loop_bulge;
pub mod loop_dome;
pub mod net;
pub mod ordered_solve;
pub mod parameter_line;
// solidcore's plan evaluator (`solidcore::eval::plan` re-exports it), on the plain value vector;
// rustfmt skips it, as it did in the kernel.
#[rustfmt::skip]
pub mod plan;
pub mod rim_coincidence;
// solidcraft-geom's spline types and value grid, moved here unchanged (geom re-exports them);
// rustfmt skips them, as their app-workspace width and style came with them.
#[rustfmt::skip]
pub mod grid;
pub use grid::Grid;
#[rustfmt::skip]
pub mod spline;
// solidcraft-geom's one-surface fill of a closed loop, on those spline types, moved the same way.
#[rustfmt::skip]
pub mod fill;
#[rustfmt::skip]
pub mod fill_general;
pub mod fill_mirror;
pub mod spline_space;
pub mod tensor;
pub mod tspline;
pub mod variational_fit;

/// The highest spline degree the evaluator takes.
pub const MAX_SPLINE_DEGREE: usize = 16;
/// Most knots in one evaluable knot vector (bounds the shader's span search). A record spline
/// of `131_072` controls has at most degree 16, so at most `131_089` knots; `262_144` covers that.
pub const MAX_EVAL_KNOTS: usize = 1 << 18;
/// Most control points in one evaluable surface: as many homogeneous `[f64; 4]` points as one
/// allocation can address (`isize::MAX` bytes), so `nu * nv` and every index into the net stay
/// exact. It is not a size policy: a net is as big as its file or construction makes it (an
/// imported aircraft loft of 869 × 515 points, or the net certified for an offset, about twice
/// as dense each way), and a net too big for memory is refused when its storage is reserved,
/// not by a count.
pub const MAX_EVAL_POINTS: usize = isize::MAX.unsigned_abs() / size_of::<[f64; 4]>();
/// Basis slots for the highest evaluable degree.
pub const W: usize = MAX_SPLINE_DEGREE + 1;

/// The one-ulp steps and `powi` (`solidcore-numerics`), re-exported so `solidcore_nurbs::next_up`
/// and `solidcore_nurbs::powi` keep naming the one copy.
pub use solidcore_numerics::{next_down, next_up, powi};
