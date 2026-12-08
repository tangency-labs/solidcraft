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
#[rustfmt::skip]
mod span;

pub use span::{basis_ders, basis_ders_into, basis_funs, span_of};

mod knot_span;
pub use knot_span::{find_span, reversed_metadata, DOMAIN_ROUNDING};

pub mod clamped;
pub mod form_fill;
pub mod interpolation;
pub mod knot_cut;
pub mod ordered_solve;
pub mod parameter_line;
pub mod rim_coincidence;
pub mod spline_space;
pub mod tensor;

/// The highest spline degree the evaluator takes.
pub const MAX_SPLINE_DEGREE: usize = 16;
/// Most knots in one evaluable knot vector (bounds the shader's span search). A record spline
/// of `131_072` controls has at most degree 16, so at most `131_089` knots; `262_144` covers that.
pub const MAX_EVAL_KNOTS: usize = 1 << 18;
/// Most control points in one evaluable surface.
pub const MAX_EVAL_POINTS: usize = 1 << 18;
/// Basis slots for the highest evaluable degree.
pub const W: usize = MAX_SPLINE_DEGREE + 1;

/// The one-ulp steps (`solidcore-numerics`), re-exported so `cad_nurbs::next_up` keeps naming
/// the one copy.
pub use solidcore_numerics::{next_down, next_up};

/// `x^n` for an integer `n`, the same bits on every target: binary exponentiation from the
/// low bit of `|n|`, then one reciprocal for a negative `n`. These are the products, in the
/// order, of `__powidf2` (compiler-builtins, libgcc), which `f64::powi` calls on Linux and
/// macOS when `n` is not a constant, and of LLVM's expansion of a constant `powi`; on
/// `*-pc-windows-msvc` `f64::powi` calls the C runtime's `pow(x, n as f64)` instead, which
/// rounds differently. The kernel takes it as `det::powi`.
#[must_use]
#[inline]
pub fn powi(x: f64, n: i32) -> f64 {
    let mut base = x;
    let mut e = n.unsigned_abs();
    let mut acc = 1.0_f64;
    loop {
        if e & 1 != 0 {
            acc *= base;
        }
        e >>= 1;
        if e == 0 {
            break;
        }
        base *= base;
    }
    if n < 0 {
        1.0 / acc
    } else {
        acc
    }
}
