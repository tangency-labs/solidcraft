//! A surface's side made to meet a chain of curves exactly, in position (G0), tangent plane (G1)
//! or normal curvature (G2) with the faces beside the chain: the boundary data along each curve
//! of the chain, and the exact control rows of the strip faces along the side.
//!
//! Not upstream. Built for a T-spline sheet's attached sides; the derivation is in each
//! submodule's header.
//!
//! - [`chain`]: the chain as the side reads it: a circle or ellipse edge as an exact rational
//!   quadratic spline, which way the side runs along the chain, and where its vertices fall on
//!   the side.
//! - [`corner`]: a corner where two attached sides meet: one corner point, both sides'
//!   corner values and slopes from the conditions the two neighbours share there, and C2 fades
//!   of what no surface can hold, with a report of what holds at the corner.
//! - [`field`]: the neighbour's cross-boundary field along one curve, as homogeneous splines,
//!   exact where the neighbour allows it, and the neighbour's quantities a caller decides the
//!   field with (a plane's normal, the way into a face, a cone's apex, a sampled station).
//! - `lean`: how the rows beside a side's free end lean along the edge with the free row, so the
//!   sheet's own side runs on the way its cage does.
//! - [`loops`]: what a filled sheet adds: a closed run's targets round
//!   its loop, its anchor's constant `K` and the wrap pair's scaled column, and the bisector at a
//!   kink of the loop.
//! - [`spacing`]: where the cage beside the side takes its points along an edge, so its rows follow
//!   the edge without turning back.
//! - [`targets`]: the cross-derivative targets `T_0..T_k` of one side, one strip piece per curve
//!   of the chain, with one value at every vertex where two pieces meet and whether a real fade
//!   happened inside the side: planned up to the vertex values, and built once the corners are
//!   solved.
//! - `slopes`: the slopes a side's functions take at a joint of the edge, so that the targets have
//!   one slope along the side there and the strip no crease.
//! - [`strip`]: the strip faces along a side raised, refined and given rows `0..=k` from the
//!   targets, so the side holds them exactly and the far side of each strip is unchanged.
//!
//! **Conventions shared by the submodules.** All curves are the kernel's homogeneous
//! [`Curve`]s. A side runs along `u` of its strip faces, increasing in the side's direction; the
//! cross parameter is `v`, with the side at `v = v_min` and `v` increasing into the sheet. A
//! target `T_j` is the `j`-th homogeneous derivative across, `∂^j S^h / ∂v^j` at `v = v_min`, as
//! a function of `u` in the strip's own parameters.
//!
//! Deviations: none (no upstream counterpart).

use crate::nurbs::crv_basic::Curve;

pub mod chain;
pub mod corner;
pub mod field;
mod lean;
pub mod loops;
mod slopes;
pub mod spacing;
pub mod strip;
pub mod targets;

/// The highest order a side meets its chain with.
pub const MAX_ORDER: usize = 2;

/// How a curve's neighbour field was built: from the neighbour exactly, or fitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// No neighbour: G0 only.
    None,
    /// The curve is an iso line of the neighbour's (NURBS) surface.
    Iso,
    /// The neighbour is a plane: a ruled field across the curve, in the plane.
    Plane,
    /// The neighbour is a cylinder or a cone: its rulings.
    Ruled,
    /// The neighbour is a sphere: rotation about the curve's tangent.
    Sphere,
    /// The neighbour is a surface of revolution: rotation about its axis.
    Revolution,
    /// The neighbour's derivatives sampled at stations and interpolated: not exact between them.
    Sampled,
}

impl FieldKind {
    /// Whether the field is the neighbour's own, so the side holds its order exactly.
    #[must_use]
    pub const fn is_exact(self) -> bool {
        !matches!(self, FieldKind::Sampled)
    }
}

/// The neighbour's field along one curve of the chain: a parametrisation `N(s, u)` of the
/// neighbour near the curve, with `N(s, 0)` the curve and `u` pointing into the neighbour, read
/// as homogeneous splines in the curve's own parameter `s`. Present to the order asked.
#[derive(Clone, Debug)]
pub struct CrossField {
    /// How the field was built.
    pub kind: FieldKind,
    /// `N^h(s, 0)`: the curve, homogeneous. The side's row 0 is this curve exactly.
    pub e: Curve,
    /// `N^h_u(s, 0)`, for G1 and up.
    pub n_u: Option<Curve>,
    /// `N^h_uu(s, 0)`, for G2.
    pub n_uu: Option<Curve>,
    /// `N^h_us(s, 0)`, for G2.
    pub n_us: Option<Curve>,
    /// Whether the neighbour is one analytic surface, whose bend jumps nowhere along the curve. A curve
    /// traced on it lies on it to a tolerance only, so its own second derivative may still jump. False where
    /// the field cannot tell (an iso line, a revolution, a sampled field): the caller, who knows the
    /// surface, may say so.
    pub analytic: bool,
}

/// The targets of one strip piece: the part of a side one curve of the chain covers.
#[derive(Clone, Debug)]
pub struct PieceTargets {
    /// The piece's interval of the side's parameter `u`.
    pub range: [f64; 2],
    /// `T_0..=T_k` on `range`, homogeneous: `T_0` is the curve, reparametrised onto `range`.
    pub rows: Vec<Curve>,
    /// How the piece's field was built.
    pub kind: FieldKind,
}
