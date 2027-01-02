//! A certified enclosure `[lo, hi]` of a closed body's volume, and the volume's sign
//! decided from it (not upstream).
//!
//! The volume is the flux of `F = (0, 0, z - z0)` (`div F = 1`) out of the body, face by
//! face, as [`super::integrator::properties`] integrates it: on a face with surface `S` the
//! integral of `g = (S_z - z0) (S_u x S_v)_z` over its trimmed domain is, by Green's
//! theorem, `-oint G du` round its trims, `G(u, v)` the integral of `g` along v from a base
//! `vb`. The estimate integrates that with an adaptive quadrature whose error it estimates;
//! here every part is enclosed instead:
//!
//! - **Cells.** Each trim piece (a polynomial piece of a pcurve, or a straight uv segment
//!   closing a loop between two of them) is swept down to the base piecewise between the
//!   surface's v knots, `phi(t, sigma) = (u(t), a + sigma b(t))`, `sigma` in `[0, 1]`: a
//!   whole v span (`a` a knot, `b` its length) or the part up to the trim
//!   (`b(t) = v(t) - a`). On a cell of `(t, sigma)` the integrand `-(S_z - z0) (S_u x S_v)_z u'(t) b(t)` at
//!   `phi(t, sigma)` (`u' b` the Jacobian of `phi`; in this factored form no product cancels
//!   another, which an interval could not follow) is a Taylor model [1, 2]: its Taylor
//!   polynomial of degree `ORDER - 1` at the cell's middle, every coefficient enclosed at
//!   that point and the polynomial integrated exactly, and the Lagrange remainder from the
//!   coefficients of degree `ORDER` enclosed over the whole cell (rounded interval
//!   arithmetic, [`Ivl`]; the surface's partials over a box,
//!   [`nurbs_partials_within_span_centred`]: its rational quotient taken about the box's
//!   middle point, so a face's distance from the origin does not widen them).
//!   A cell is first evaluated at the low degree [`FIRST_ORDER`] and at `ORDER` only once it
//!   is the widest. The expansion holds where the cell's image lies on one polynomial piece
//!   of the surface; a cell whose image may cross a knot line is enclosed by the integrand's
//!   range over it times its area [3, ch. 9], which holds whatever the continuity there.
//! - **Gaps.** Two faces' trimmed boundaries along an edge need not meet: their curves
//!   `X_1(t)`, `X_2(t)` (one edge parameter) are joined by the ruled strip
//!   `X_1 + s (X_2 - X_1)`, whose flux is at most `max |z - z0|` times its area, at most
//!   `int |D| (|X_1'| + |D'|) dt` with `D = X_2 - X_1`, enclosed by the same Taylor models.
//!   An edge's tolerance is not used: it is measured from samples
//!   (`docs/validity-and-tolerances.md` §5.2), not a bound. What is left open at the
//!   vertices (the strips' ends, the loops' closing segments) is a set of closed curves of
//!   total length `L` at most, capped by cones of area at most `L^2 / 4`.
//!
//! The faces, strips and caps are a closed surface, and its flux is the volume it bounds,
//! each point counted by its winding number: for a closed body whose faces meet, the body's
//! volume. A face is integrated on its surface as stored: a definition's net, which a
//! certified face holds within its bound of the definition (that bound is not added here),
//! except a round between NURBS faces, its section circular with a constant or linear
//! radius, or G^n with constant radius and a fixed or the equal area thumbweight
//! ([`section_enclosable`]), whose map
//! takes its net onto its leader's knots ([`on_the_leader`]), whose feet stay on its supports'
//! domains ([`feet_on_supports`]) and whose trims lie on its net's domain along s
//! ([`FaceGeo::trims_on_domain`]), which is integrated on its
//! definition, read by the rows of its arc or the jets of its form ([`rows_partials`]), so its
//! enclosure holds the defined body whatever its net's control points (its knots at the
//! round's stations, the station invariant the rows' held pieces take). Such a round whose
//! definition is not enclosed where a point or a trim must be proved is read on its net, as
//! every face is otherwise ([`by_definitions`], counted in [`EnclosureCounts::on_net`]); the
//! sign ([`volume_sign`]) reads every face on its net first and the rounds' definitions only
//! where the nets leave it undecided.
//! The enclosure refines the cell of widest enclosure, one bisection at a time,
//! until it is as narrow as asked ([`enclose_volume`]) or decides the sign
//! ([`volume_sign`]), or until [`CELL_BUDGET`] refinement cells are spent or no cell is left to cut
//! ([`EnclosureStop`]); it answers the intersection of every enclosure it summed.
//!
//! **Moments and area** ([`enclose_quantity`], [`enclose_mass_properties`],
//! [`enclose_face_area`] for some of the faces). The same cells
//! enclose `int X^a Y^b Z^c dV` (`X = x - x0`, and so on, about the bounding box's middle
//! `(x0, y0, z0)`, `a + b + c <= 2`): the flux of `F = (0, 0, Phi)` with
//! `Phi = X^a Y^b Z^(c+1) / (c+1)` (`dPhi/dz` the weight), so the integrand is
//! `-Phi(S) (S_u x S_v)_z u' b` and a strip's or cap's flux is at most `max |Phi|` over it
//! times its area; the volume is `a = b = c = 0`. A face's area is `int |S_u x S_v|` over its
//! trimmed domain: the same sweep cells with the integrand `-|S_u x S_v| u' b`, its square
//! root a series `sqrt(f0) sum binom(1/2, k) h^k`, `h = (f - f0) / f0` (exact in degree for
//! a series with no constant term), where `f0` is proved positive over the cell, else the
//! cell's range. A face's cells sum to its area times the winding of its loops as walked
//! (+1 or -1 throughout), so each face's sum enters by its magnitude. The area of a face on a
//! plane is that inside its edges: how far the area inside its trims, which the cells sum, can
//! be from it is bounded ([`flat_edges`]) and enters as a fixed term, as a volume's caps do. On
//! any other surface, and where an edge's curve has no NURBS data, the area is that inside the
//! trims, and the gaps to the edges do not enter ([`EnclosureCounts::over_trims`]).
//!
//! References: [1] G. F. Corliss, L. B. Rall, Adaptive, self-validating numerical
//! quadrature, *SIAM J. Sci. Stat. Comput.* 8(5) (1987); [2] K. Makino, M. Berz, Taylor
//! models and other validated functional inclusion methods, *Int. J. Pure Appl. Math.* 4
//! (2003); [3] R. E. Moore, R. B. Kearfott, M. J. Cloud, *Introduction to Interval
//! Analysis*, SIAM (2009).
//!
//! Deviations: none (not upstream). Bounded work: at most [`CELL_BUDGET`] refinement cells
//! (on top of the starting cells) and [`MAX_DEPTH`] bisections of one cell, no recursion (a work
//! list ordered by width, then by insertion), the kernel's cancel token polled every 64 cells.

// Bounded fixed-size stack-array polynomial evaluators in the hot volume_sign path.
#![allow(
    clippy::needless_range_loop,
    clippy::manual_memcpy,
    clippy::type_complexity,
    clippy::items_after_statements,
    clippy::if_not_else,
    clippy::single_match_else
)]

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

use crate::blend::fillet_section::certificate::{
    curve_derivs_over, nurbs_partials_within_span_centred, partials_hull, NurbsCurve,
};
use crate::blend::fillet_section::definition_box::rows::{
    feet_on_supports, leader_cuts, on_the_leader, rows_partials, RowFace,
};
use crate::blend::fillet_section::definition_box::{gn_section_face_of, section_enclosable};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::{v_hull, V3, VZ};
use crate::blend::fillet_section::station::{
    as_b_spline, ders_basis_into, knot, sided_span, span, Nurbs, Partials, MAX_STACK_DEG,
};
use crate::error::mass::MassFailure;
use crate::error::{Failure, SM_ERR_NULL_POINTER};
use crate::geom::nurbs_enclosure::{is_span_non_rational, middle_derivatives_into, pw_at};
use crate::kernel::Kernel;
use crate::mass::integrator::properties::region_material;
use crate::math::Point3;
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::{self as qbrep, BoundingBoxOptions};
use crate::topology::face::p2 as face2;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId};
use crate::{Result, SolidError};

mod flat_edges;

const OP: &str = "mass::enclosure";

/// A defect ([`MassFailure::Defect`]) with the status `SM_ERR` of the `SE(SM_ERR)` it
/// replaces.
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    Failure::new(OP, MassFailure::Defect { why }).into_error()
}

/// A defect ([`MassFailure::Defect`]) with the status `SM_ERR_NULL_POINTER` of the `NER` it
/// replaces.
#[track_caller]
fn null_defect(why: &'static str) -> SolidError {
    Failure::new(OP, MassFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// Why an index into the enclosure's own tables (faces, strips, their sides, pieces,
/// levels) is out of range.
const NO_ENTRY: &str = "an index into the enclosure's own tables is out of range, though \
                        each index it holds was taken from its table when the entry was added";
/// Why a pcurve's enclosed evaluation has no point or derivative.
const NO_DERIVATIVE: &str = "the pcurve's enclosed evaluation returned fewer values than asked \
                             for, though it returns the point and each derivative asked for";

/// The degree of a cell's remainder coefficients: its Taylor polynomial has degree
/// `ORDER - 1`, and the remainder shrinks with the cell's size to the power `ORDER + 1`.
pub const ORDER: usize = 8;

/// The remainder degree a cell is first evaluated at: low, so a body that decides at once
/// (most do) costs little; a cell is evaluated again at [`ORDER`] when it is the widest,
/// before it is cut.
pub const FIRST_ORDER: usize = 3;

/// Starting remainder order for sweep cells: `0` (range times area first), promoted on demand
/// in [`Work::refine`] to [`FIRST_ORDER`] and then [`ORDER`].
const SWEEP_START_ORDER: usize = 0;

/// Starting remainder order for strip cells: `1` (centred first-order bound), promoted on
/// demand in [`Work::refine`] to [`ORDER`].
const STRIP_START_ORDER: usize = 1;

/// Whether per-span surface Taylor polynomials are cached across cells on the same span.
const USE_SPAN_CACHE: bool = true;

/// Whether an order-0 cell promotes to [`FIRST_ORDER`] before promoting to [`ORDER`].
const PROMOTE_STEP: bool = true;

/// The base refinement cells past which an enclosure is no longer refined (the last
/// bisection's two come on top). A small or medium body (up to
/// `CELL_BUDGET / CELL_BUDGET_PER_START` starting cells) stays bounded at starting cells +
/// [`CELL_BUDGET`] + 1; a larger body scales up to [`CELL_BUDGET_PER_START`] refinement
/// cells per starting cell, capped at [`MAX_CELL_BUDGET`].
pub const CELL_BUDGET: usize = 1 << 17;

/// Refinement cells allowed per starting cell once a body's starting cells exceed
/// `CELL_BUDGET / CELL_BUDGET_PER_START` (8,192): each wide starting cell may need
/// promotion from [`FIRST_ORDER`] to [`ORDER`] plus a few bisections, so work scales
/// linearly with trim/knot complexity up to [`MAX_CELL_BUDGET`].
pub const CELL_BUDGET_PER_START: usize = 16;

/// Hard upper bound on refinement cells regardless of starting cell count, keeping work
/// and memory strictly bounded even on adversarial inputs.
pub const MAX_CELL_BUDGET: usize = 1 << 22;

/// Default refinement budget for a body with `start` starting cells: [`CELL_BUDGET`] for
/// small and medium bodies, scaling linearly at [`CELL_BUDGET_PER_START`] refinement cells
/// per starting cell up to [`MAX_CELL_BUDGET`].
fn default_refinement_budget(start: usize) -> usize {
    start
        .saturating_mul(CELL_BUDGET_PER_START)
        .clamp(CELL_BUDGET, MAX_CELL_BUDGET)
}

/// The most bisections from a starting cell to one of its cells: past it a cell is kept
/// as it is (its parameters are then within a few roundings of each other).
pub const MAX_DEPTH: u32 = 60;

/// A cell's series are needed one order past `ORDER`: the integrand is built from `X_t` and
/// `X_sigma`, each one order below `X`.
const XORD: usize = ORDER + 1;
/// The coefficients of a series in two variables of total degree at most `XORD`.
const LEN: usize = (XORD + 1) * (XORD + 2) / 2;

/// The enclosure of a quantity nothing is known of yet.
const WHOLE: Ivl = Ivl::new(f64::NEG_INFINITY, f64::INFINITY);
const IZ: Ivl = Ivl::new(0.0, 0.0);

/// What an enclosure cost, machine independent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EnclosureCounts {
    /// Cells evaluated, strips included (the strips beside a flat face's edges, which an area
    /// carries as a fixed term, are not counted).
    pub cells: usize,
    /// Cells enclosed by their Taylor model.
    pub taylor: usize,
    /// Cells enclosed by their integrand's range (their image may cross a knot line).
    pub ranged: usize,
    /// Strip cells (the gaps between faces).
    pub strips: usize,
    /// Rounds read on their nets, as every face is on main, because their definitions were
    /// not enclosed where a point or a trim must be proved ([`DEFINITION_REFUSALS`]).
    pub on_net: usize,
    /// Faces of an area enclosed inside their trims, not up to their edges: those whose net is
    /// not a plane's, and flat ones with an edge that cannot be read ([`Quantity::Area`]).
    pub over_trims: usize,
}

/// Why refinement ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnclosureStop {
    /// The enclosure is as narrow as asked ([`enclose_volume`]) or decides the sign
    /// ([`volume_sign`]).
    Reached,
    /// The sign is not decided, and the settled cells and fixed terms already hold 0
    /// whatever the rest becomes ([`volume_sign`] only).
    Settled,
    /// The width asked is below what any refinement can give ([`VolumeEnclosure::least`]),
    /// and the enclosure is within the width asked of that least width: no refinement could
    /// narrow it by more than the width asked. A looser width can therefore be answered
    /// narrower, by at most the width asked ([`enclose_volume`]).
    Floor,
    /// [`CELL_BUDGET`] refinement cells are spent.
    Budget,
    /// No cell is left that a cut narrows: every cell is settled, cut [`MAX_DEPTH`] times,
    /// or of single parameters.
    Exhausted,
}

/// A certified enclosure of a body's volume: the volume is in `[lo, hi]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VolumeEnclosure {
    /// The lower end.
    pub lo: f64,
    /// The upper end.
    pub hi: f64,
    /// The width of the part of the last enclosure summed that no cut narrows (the settled
    /// strip cells and the fixed terms), rounded up: refining does not take that one
    /// enclosure below it. The result can still be narrower, since it intersects the
    /// earlier enclosures too, and can then end at [`EnclosureStop::Reached`] for a width
    /// below the floor; otherwise a width asked below it ends at [`EnclosureStop::Floor`],
    /// [`EnclosureStop::Budget`] or [`EnclosureStop::Exhausted`].
    pub floor: f64,
    /// A lower bound, rounded down, of the width of every enclosure refining can still give (the
    /// fixed terms and each strip cell's least width however it is cut): no width below it is
    /// reached, and the result is at least this wide. Asked a width below it, refining ends at
    /// [`EnclosureStop::Floor`] at the first check where the enclosure is at most this (as it is
    /// then) plus the width asked.
    pub least: f64,
    /// Why refinement ended.
    pub stop: EnclosureStop,
    /// What it cost.
    pub counts: EnclosureCounts,
}

impl VolumeEnclosure {
    /// `hi - lo`.
    #[must_use]
    pub fn width(&self) -> f64 {
        self.hi - self.lo
    }
}

/// The sign of a body's volume, decided from its enclosure.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VolumeSign {
    /// `lo > 0`: the volume is positive.
    Positive(VolumeEnclosure),
    /// `hi < 0`: the volume is negative (the body is inside out).
    Negative(VolumeEnclosure),
    /// The enclosure still holds 0 when refinement ends: the cells that no cut narrows (gaps
    /// between faces) already hold it whatever the rest becomes, [`CELL_BUDGET`] refinement
    /// cells are spent, or every cell is cut [`MAX_DEPTH`] times.
    Undecided(VolumeEnclosure),
}

/// An enclosure of the volume of the closed body `b` at most `width` wide
/// ([`EnclosureStop::Reached`]), or else the narrowest refinement gives within [`CELL_BUDGET`]
/// refinement cells ([`EnclosureStop::Budget`]) or once no cut narrows a cell
/// ([`EnclosureStop::Exhausted`]). A width below the enclosure's [`VolumeEnclosure::least`] is not
/// reached: refining ends at [`EnclosureStop::Floor`] at the first check where the enclosure is
/// at most that least width plus `width`, so no refinement could narrow it by more than `width` (the answer is as
/// close to the narrowest any refinement gives as `width` asks of the volume). A width below the
/// [`VolumeEnclosure::floor`] alone is still refined toward. The result is the intersection of
/// every enclosure summed along the way (each holds the volume), so within one call further
/// refinement never widens it.
///
/// Across calls a [`EnclosureStop::Floor`] answer can be wider than the answer to a looser
/// `width`, but by at most its own `width`. The cells are cut in the same order whatever is
/// asked (only when the enclosure is summed and checked depends on `width`), so the answer to
/// any `width` is the intersection of some of the enclosures of one sequence, and
/// every enclosure of that sequence, before or after the Floor stop, is at least the Floor
/// answer's [`VolumeEnclosure::least`] wide. A looser `width` between that least width and the
/// Floor answer may be reached further on, and the answer is not monotone in `width` there. No
/// rule closes that gap and still stops early: telling whether a looser `width` is reached
/// takes refining until it is, so it would have to refine every width below the least that far
/// (on to the cell budget, the cost the Floor stop saves), or end the looser widths at the same
/// point as unreached although refinement reaches them.
///
/// Missing UV trim curves are made on `b`, as
/// [`super::integrator::properties::brep_volume_default`] makes them.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a `width` that is not positive, a face whose sides are
/// not one material region and one void, an edge whose face sides do not pair in opposite
/// senses, two pcurves of an edge that share no parameters, or a loop's end that is not
/// finite; [`SolidError::Unsupported`] for a surface or pcurve with no NURBS form, a face
/// without trim loops, weights not proved positive at a point or along a trim, or a
/// parameter box that is not finite; [`SolidError::UnsureRegion`];
/// [`SolidError::Cancelled`]; those of the evaluations.
pub fn enclose_volume(k: &Kernel, b: &mut Brep, width: f64) -> Result<VolumeEnclosure> {
    if width.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "width not positive"));
    }
    by_definitions(k, b, VOLUME, None, usize::MAX, |w| {
        w.refine(|e| e.hi - e.lo <= width, |_, _| false, absolute(width))
    })
}

/// [`enclose_volume`] with every face read on its net, as main reads it: a test's comparison
/// for a round read on its net ([`refusing_point_reads`]).
///
/// # Errors
///
/// Those of [`enclose_volume`].
#[cfg(any(test, feature = "test-support"))]
pub fn enclose_volume_on_nets(k: &Kernel, b: &mut Brep, width: f64) -> Result<VolumeEnclosure> {
    if width.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "width not positive"));
    }
    let mut w = Work::over_within(k, b, VOLUME, None, usize::MAX, Nets::Every, None)?;
    w.refine(|e| e.hi - e.lo <= width, |_, _| false, absolute(width))
}

/// The volume, the moment of order zero.
const VOLUME: Quantity = Quantity::Moment { x: 0, y: 0, z: 0 };

/// `run` on the work for `quantity` over `b`'s faces (or `only`), within `cap` cells
/// ([`Work::over_within`]), its rounds read by their definitions where they can be
/// ([`Work::defs`]). A round whose definition is refused where a point or a trim must be
/// proved ([`DEFINITION_REFUSALS`]) is read on its net instead, as main reads every face, and
/// the work begins again, at most once a face; [`EnclosureCounts::on_net`] counts them. So a
/// body is never refused for its definitions where its nets are read.
fn by_definitions<T>(
    k: &Kernel,
    b: &mut Brep,
    quantity: Quantity,
    only: Option<&[FaceId]>,
    cap: usize,
    mut run: impl FnMut(&mut Work<'_>) -> Result<T>,
) -> Result<T> {
    let refused = core::cell::Cell::new(None);
    let mut on_net: Vec<FaceId> = Vec::new();
    loop {
        refused.set(None);
        let got = Work::over_within(
            k,
            &mut *b,
            quantity,
            only,
            cap,
            Nets::Besides(&on_net),
            Some(&refused),
        )
        .and_then(|mut w| {
            w.counts.on_net = on_net.len();
            run(&mut w)
        });
        match (got, refused.get()) {
            (Err(SolidError::Unsupported { reason, .. }), Some(f))
                if DEFINITION_REFUSALS.contains(&reason) && !on_net.contains(&f) =>
            {
                on_net.push(f);
            }
            (got, _) => return got,
        }
    }
}

/// What [`enclose_quantity`] encloses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    /// `int X^x Y^y Z^z dV` over the body, `X = x - x0` and so on about the middle
    /// `(x0, y0, z0)` of its bounding box ([`moment_centre`]), of total degree at most 2:
    /// `(0, 0, 0)` is the volume.
    Moment {
        /// The power of `X`.
        x: u8,
        /// The power of `Y`.
        y: u8,
        /// The power of `Z`.
        z: u8,
    },
    /// The total area of the body's faces: of one whose net is a plane's (bilinear) the area
    /// inside its edges, of any other, or with an edge whose curve has no NURBS data, the area
    /// inside its trims ([`EnclosureCounts::over_trims`] counts these).
    Area,
}

/// The point [`Quantity::Moment`] is taken about: the middle of the body's bounding box (as
/// [`super::integrator::properties::brep_mass_properties`] integrates about it).
///
/// # Errors
///
/// Those of the bounding box.
pub fn moment_centre(k: &Kernel, b: &mut Brep) -> Result<Point3> {
    Ok(qbrep::calculate_bounding_box(k, b, BoundingBoxOptions::default())?.mid())
}

/// An enclosure of `quantity` of the closed body `b` at most `width` wide, as
/// [`enclose_volume`] refines it (the [`VolumeEnclosure`] then holds that quantity, not
/// the volume, unless it is the volume). [`Quantity::Area`] also takes a sheet body: a
/// face void on both sides has an area, though it bounds no volume or moment.
///
/// # Errors
///
/// Those of [`enclose_volume`]; [`SolidError::InvalidInput`] for a moment of total degree
/// above 2.
pub fn enclose_quantity(
    k: &Kernel,
    b: &mut Brep,
    quantity: Quantity,
    width: f64,
) -> Result<VolumeEnclosure> {
    if width.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "width not positive"));
    }
    if let Quantity::Moment { x, y, z } = quantity {
        if u16::from(x) + u16::from(y) + u16::from(z) > 2 {
            return Err(SolidError::invalid_input(OP, "a moment above degree 2"));
        }
    }
    by_definitions(k, b, quantity, None, usize::MAX, |w| {
        w.refine(|e| e.hi - e.lo <= width, |_, _| false, absolute(width))
    })
}

/// An enclosure of the total area of the faces `faces` of `b` at most `width` wide, as
/// [`enclose_quantity`] refines [`Quantity::Area`] (an area is its faces' alone, so any set
/// of faces has one; a face listed twice counts twice). A sheet's face, void on both sides,
/// is measured from its upward use; its area, like any face's, is positive whichever of its
/// uses is upward.
///
/// The area of a face on a plane is that inside its edges. Its trims run beside them within the
/// edges' tolerances, so the enclosure is never narrower than twice the bound on the area
/// between the two ([`VolumeEnclosure::least`]): a width below it is not reached
/// ([`EnclosureStop::Floor`]). A face on any other surface, one on a net that is not
/// bilinear and one with an edge whose curve has no NURBS data are measured inside their trims,
/// and counted ([`EnclosureCounts::over_trims`]).
///
/// # Errors
///
/// Those of [`enclose_quantity`]; [`SolidError::InvalidInput`] for an empty `faces`.
pub fn enclose_face_area(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    width: f64,
) -> Result<VolumeEnclosure> {
    if width.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "width not positive"));
    }
    if faces.is_empty() {
        return Err(SolidError::invalid_input(OP, "no faces"));
    }
    by_definitions(k, b, Quantity::Area, Some(faces), usize::MAX, |w| {
        w.refine(|e| e.hi - e.lo <= width, |_, _| false, absolute(width))
    })
}

/// An enclosure of the total area of the faces `faces` of `b` at most `rel` of its own magnitude
/// wide ([`EnclosureStop::Reached`]), or else the narrowest one refinement gives within
/// [`CELL_BUDGET`] refinement cells ([`EnclosureStop::Budget`], [`EnclosureStop::Exhausted`]) or
/// within the width asked of the least width any refinement gives ([`EnclosureStop::Floor`]), as
/// [`enclose_face_area`] refines it. The width asked follows the enclosure as it narrows, in one
/// refinement: no rough first enclosure is needed to size it, and no restart re-evaluates an
/// earlier run's cells. An unbounded enclosure never counts as reached.
///
/// # Errors
///
/// Those of [`enclose_face_area`]; [`SolidError::InvalidInput`] for a `rel` that is not
/// positive.
pub fn enclose_face_area_relative(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    rel: f64,
) -> Result<VolumeEnclosure> {
    if rel.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "rel not positive"));
    }
    if faces.is_empty() {
        return Err(SolidError::invalid_input(OP, "no faces"));
    }
    by_definitions(k, b, Quantity::Area, Some(faces), usize::MAX, |w| {
        w.refine(within(rel), |_, _| false, relative(rel))
    })
}

/// Whether an enclosure is finite and at most `rel` of its own magnitude wide (false for
/// infinite or NaN ends: `inf <= rel * inf` would hold, so an unbounded enclosure would
/// count as reached before any cell is cut; refinement goes on instead, to its budget of
/// [`CELL_BUDGET`] refinement cells).
fn within(rel: f64) -> impl Fn(Ivl) -> bool {
    move |e: Ivl| {
        let width = e.hi - e.lo;
        width.is_finite() && width <= rel * e.mag()
    }
}

/// The widths an absolute `width` asks of any enclosure: the `asked` of [`Work::refine`]
/// (`done` compares each enclosure's `hi - lo`, rounded to nearest, with it).
fn absolute(width: f64) -> impl Fn(Ivl) -> Option<Ivl> {
    move |_: Ivl| Some(Ivl::from(width))
}

/// The widths [`within`] `rel` asks of the enclosures inside `best`: at least `rel` times
/// `best`'s least magnitude, rounded down, and at most `rel * best.mag()` as [`within`]
/// rounds it (each enclosure's magnitude is at most `best`'s, and rounding is monotone).
fn relative(rel: f64) -> impl Fn(Ivl) -> Option<Ivl> {
    move |best: Ivl| {
        Some(Ivl::new(
            (Ivl::from(rel) * Ivl::from(best.mig())).lo,
            rel * best.mag(),
        ))
    }
}

/// A certified enclosure `[lo, hi]` of one mass property.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// The lower end.
    pub lo: f64,
    /// The upper end.
    pub hi: f64,
}

impl Bounds {
    fn of(x: Ivl) -> Self {
        Self { lo: x.lo, hi: x.hi }
    }

    /// Whether `x` lies in it.
    #[must_use]
    pub fn contains(&self, x: f64) -> bool {
        self.lo <= x && x <= self.hi
    }

    /// `hi - lo`.
    #[must_use]
    pub fn width(&self) -> f64 {
        self.hi - self.lo
    }
}

/// Certified enclosures of the mass properties
/// [`super::integrator::properties::brep_mass_properties`] estimates, at density 1 and
/// about the world origin: each value is in its bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct MassEnclosure {
    /// The total area of the faces.
    pub area: Bounds,
    /// The volume (the mass at density 1).
    pub volume: Bounds,
    /// The centre of mass.
    pub centroid: [Bounds; 3],
    /// The axial inertias `int (y^2 + z^2)`, `int (z^2 + x^2)`, `int (x^2 + y^2)` about the
    /// origin.
    pub inertia: [Bounds; 3],
    /// The products `int yz`, `int zx`, `int xy` about the origin.
    pub products: [Bounds; 3],
    /// The point the moments were enclosed about ([`moment_centre`]).
    pub centre: Point3,
    /// The first enclosure that did not reach its width (its quantity and why), if any: the
    /// bounds still hold, wider than asked.
    pub short: Option<(Quantity, EnclosureStop)>,
    /// Cells evaluated over every quantity.
    pub cells: usize,
}

/// [`MassEnclosure`] of the closed body `b`: the area, the volume and each moment about
/// [`moment_centre`] enclosed ([`enclose_quantity`]) at most `rel` of its scale wide (the
/// area's, the volume's, and the volume times the box's half diagonal to the moment's
/// degree), then shifted to the origin in interval arithmetic. The area stage takes a
/// sheet's faces too ([`enclose_quantity`]); the volume stage still refuses them.
///
/// # Errors
///
/// Those of [`enclose_quantity`]; [`SolidError::InvalidInput`] for a `rel` that is not
/// positive, or a volume not proved positive.
pub fn enclose_mass_properties(k: &Kernel, b: &mut Brep, rel: f64) -> Result<MassEnclosure> {
    if rel.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(OP, "rel not positive"));
    }
    let bbox = qbrep::calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;
    let c = bbox.mid();
    let half = 0.5 * bbox.size().length();
    let mut short = None;
    let mut cells = 0;
    // `width`: an absolute width; `None`: `rel` of the quantity's own magnitude, the width
    // asked following the enclosure as it narrows in one refinement (no rough first
    // enclosure sizes it, and no restart re-evaluates an earlier run's cells)
    let mut run = |b: &mut Brep, q: Quantity, width: Option<f64>| -> Result<(Ivl, EnclosureStop)> {
        let e = match width {
            Some(width) => enclose_quantity(k, b, q, width)?,
            None => by_definitions(k, b, q, None, usize::MAX, |w| {
                w.refine(within(rel), |_, _| false, relative(rel))
            })?,
        };
        cells += e.counts.cells;
        Ok((Ivl::new(e.lo, e.hi), e.stop))
    };
    let mut note = |q: Quantity, stop: EnclosureStop| {
        if stop != EnclosureStop::Reached && short.is_none() {
            short = Some((q, stop));
        }
    };
    let (area, stop) = run(b, Quantity::Area, None)?;
    note(Quantity::Area, stop);
    let vol_q = Quantity::Moment { x: 0, y: 0, z: 0 };
    let (volume, stop) = run(b, vol_q, None)?;
    note(vol_q, stop);
    if volume.lo.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
        return Err(SolidError::invalid_input(
            OP,
            "a volume not proved positive",
        ));
    }
    let scale = |d: usize| {
        let mut s = volume.hi;
        for _ in 0..d {
            s *= half;
        }
        rel * s
    };
    // the powers of X, Y, Z of a moment of the coordinates `axes`
    let powers = |axes: &[usize]| {
        let count = |a: usize| axes.iter().filter(|&&x| x == a).count() as u8;
        Quantity::Moment {
            x: count(0),
            y: count(1),
            z: count(2),
        }
    };
    let mut first = [IZ; 3];
    for (i, m) in first.iter_mut().enumerate() {
        let q = powers(&[i]);
        let (e, stop) = run(b, q, Some(scale(1)))?;
        note(q, stop);
        *m = e;
    }
    // second moments: xx, yy, zz, yz, zx, xy
    let mut second = [[IZ; 3]; 3];
    for (i, j) in [(0, 0), (1, 1), (2, 2), (1, 2), (2, 0), (0, 1)] {
        let q = powers(&[i, j]);
        let (e, stop) = run(b, q, Some(scale(2)))?;
        note(q, stop);
        set2(&mut second, i, j, e);
        set2(&mut second, j, i, e);
    }
    let cv = [Ivl::from(c.x), Ivl::from(c.y), Ivl::from(c.z)];
    let at = |v: &[Ivl; 3], i: usize| v.get(i).copied().unwrap_or(Ivl::whole());
    let at2 = |i: usize, j: usize| {
        second
            .get(i)
            .and_then(|r| r.get(j))
            .copied()
            .unwrap_or(Ivl::whole())
    };
    // about the origin: int x_i x_j = int X_i X_j + c_i int X_j + c_j int X_i + c_i c_j V
    let raw = |i: usize, j: usize| {
        at2(i, j)
            + at(&cv, i) * at(&first, j)
            + at(&cv, j) * at(&first, i)
            + at(&cv, i) * at(&cv, j) * volume
    };
    let centroid = [0, 1, 2].map(|i| Bounds::of(at(&cv, i) + at(&first, i) / volume));
    let inertia = [
        raw(1, 1) + raw(2, 2),
        raw(2, 2) + raw(0, 0),
        raw(0, 0) + raw(1, 1),
    ]
    .map(Bounds::of);
    let products = [raw(1, 2), raw(2, 0), raw(0, 1)].map(Bounds::of);
    Ok(MassEnclosure {
        area: Bounds::of(area),
        volume: Bounds::of(volume),
        centroid,
        inertia,
        products,
        centre: c,
        short,
        cells,
    })
}

/// Sets `m[i][j]` where it exists.
fn set2(m: &mut [[Ivl; 3]; 3], i: usize, j: usize, x: Ivl) {
    if let Some(v) = m.get_mut(i).and_then(|r| r.get_mut(j)) {
        *v = x;
    }
}

/// The sign of the volume of the closed body `b`, from its enclosure refined until it
/// decides; [`VolumeSign::Undecided`] only when the enclosure still holds 0 when
/// refinement ends ([`VolumeSign::Undecided`] says when).
///
/// The first pass reads the faces' stored nets for the sign. An undecided body with
/// an eligible round ([`section_enclosable`]) gets a pass on the rounds' definitions
/// ([`by_definitions`]). If that pass is refused, the sign remains undecided.
///
/// # Errors
///
/// Those of [`enclose_volume`] on the nets.
pub fn volume_sign(k: &Kernel, b: &mut Brep) -> Result<VolumeSign> {
    // each decision a call of this scope (feature `profile`; nothing without it)
    crate::profile::profile_scope!(k, "mass::enclosure::volume_sign");
    k.work_counters.add_volume_sign_decision();
    sign_of(k, b, None, usize::MAX, None)
}

/// The sign of the volume the closed set of faces `faces` of `b` bounds (a closed shell),
/// each face counted from its material side as [`volume_sign`] counts it: the part of the
/// body's volume the faces add. A closed shell bounding its material region from outside adds
/// the volume it encloses; one bounding a void inside the region takes the void's off, so its
/// sign is negative unless its faces' sides are swapped. Decided as [`volume_sign`] decides a
/// body's (the bounding box, and so the moments' centre, is the whole body's).
///
/// # Errors
///
/// Those of [`volume_sign`], for the faces given: [`SolidError::InvalidInput`] where they are
/// not closed (an edge whose face sides do not pair in opposite senses) or a face's sides are
/// not one material region and one void.
pub fn faces_volume_sign(k: &Kernel, b: &mut Brep, faces: &[FaceId]) -> Result<VolumeSign> {
    crate::profile::profile_scope!(k, "mass::enclosure::faces_volume_sign");
    k.work_counters.add_volume_sign_decision();
    sign_of(k, b, Some(faces), usize::MAX, None)
}

/// [`faces_volume_sign`] evaluating at most `cells` cells, as [`volume_sign_within_cells`] does
/// for a whole body.
///
/// # Errors
///
/// Those of [`faces_volume_sign`]; [`SolidError::Unsupported`] once the faces' starting cells
/// pass `cells`.
pub fn faces_volume_sign_within_cells(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    cells: usize,
) -> Result<VolumeSign> {
    crate::profile::profile_scope!(k, "mass::enclosure::faces_volume_sign");
    k.work_counters.add_volume_sign_decision();
    sign_of(k, b, Some(faces), cells, None)
}

/// [`volume_sign`] evaluating at most `cells` cells, its starting cells and its refinement
/// together, so that its work is bounded whatever the body: [`VolumeSign::Undecided`] (stopped
/// at [`EnclosureStop::Budget`]) when refinement spends what the starting cells leave. A body
/// of fewer starting cells than `cells` is decided as [`volume_sign`] decides it, up to the
/// smaller of the two budgets.
///
/// # Errors
///
/// Those of [`volume_sign`]; [`SolidError::Unsupported`] ("an enclosure past the cells it may
/// evaluate") once the body's starting cells pass `cells`, before the rest are evaluated.
pub fn volume_sign_within_cells(k: &Kernel, b: &mut Brep, cells: usize) -> Result<VolumeSign> {
    crate::profile::profile_scope!(k, "mass::enclosure::volume_sign");
    k.work_counters.add_volume_sign_decision();
    sign_of(k, b, None, cells, None)
}

/// [`volume_sign`] within `budget` refinement cells.
#[cfg(test)]
fn volume_sign_within(k: &Kernel, b: &mut Brep, budget: usize) -> Result<VolumeSign> {
    sign_of(k, b, None, usize::MAX, Some(budget))
}

/// [`volume_sign`] of `b`'s faces (or `only`) within `cap` cells and, where given, `budget`
/// refinement cells. An undecided sign on the nets can take another pass with eligible rounds
/// read by their definitions.
fn sign_of(
    k: &Kernel,
    b: &mut Brep,
    only: Option<&[FaceId]>,
    cap: usize,
    budget: Option<usize>,
) -> Result<VolumeSign> {
    let sign = |w: &mut Work<'_>| {
        if let Some(budget) = budget {
            w.budget = budget;
        }
        volume_sign_work(w)
    };
    let (on_nets, enclosable) = {
        let mut w = Work::over_within(k, &mut *b, VOLUME, only, cap, Nets::Every, None)?;
        (sign(&mut w)?, w.enclosable)
    };
    if !matches!(on_nets, VolumeSign::Undecided(_)) || !enclosable {
        return Ok(on_nets);
    }
    match by_definitions(k, b, VOLUME, only, cap, sign) {
        Ok(by_definitions) => Ok(by_definitions),
        Err(e) if e.is_defect() || e.is_cancelled() => Err(e),
        Err(_) => Ok(on_nets),
    }
}

/// Refines `w` until its volume sign is decided or its stop condition ends refinement.
fn volume_sign_work(w: &mut Work<'_>) -> Result<VolumeSign> {
    // the settled cells and the fixed terms are symmetric about 0: once their half width is
    // at least the magnitude of everything else, 0 stays inside however the rest is refined
    let e = w.refine(
        |e| e.lo > 0.0 || e.hi < 0.0,
        |rest, still| still >= rest.mag(),
        |_| None,
    )?;
    Ok(if e.lo > 0.0 {
        VolumeSign::Positive(e)
    } else if e.hi < 0.0 {
        VolumeSign::Negative(e)
    } else {
        VolumeSign::Undecided(e)
    })
}

// ---- series in two variables ----------------------------------------------------------

/// The index of `x^i y^j` in a [`Bs`].
const fn ix(i: usize, j: usize) -> usize {
    let d = i + j;
    d * (d + 1) / 2 + j
}

/// Number of coefficients in a 2D series of total degree `n`.
const fn terms(n: usize) -> usize {
    (n + 1) * (n + 2) / 2
}

/// Falling factorials `FALLING[i][a] = i! / (i - a)!` for `0 <= a <= i <= MAX_STACK_DEG`.
#[allow(clippy::indexing_slicing)]
const FALLING: [[f64; MAX_STACK_DEG + 1]; MAX_STACK_DEG + 1] = {
    let mut t = [[0.0; MAX_STACK_DEG + 1]; MAX_STACK_DEG + 1];
    let mut i = 0;
    while i <= MAX_STACK_DEG {
        let mut a = 0;
        let mut v = 1.0;
        while a <= i {
            t[i][a] = v;
            v *= (i - a) as f64;
            a += 1;
        }
        i += 1;
    }
    t
};

/// Binomial coefficients `BINOM[n][k]` for `0 <= k <= n <= XORD` (`XORD = 9`).
const BINOM: [[f64; XORD + 1]; XORD + 1] = [
    [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 3.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 4.0, 6.0, 4.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 5.0, 10.0, 10.0, 5.0, 1.0, 0.0, 0.0, 0.0, 0.0],
    [1.0, 6.0, 15.0, 20.0, 15.0, 6.0, 1.0, 0.0, 0.0, 0.0],
    [1.0, 7.0, 21.0, 35.0, 35.0, 21.0, 7.0, 1.0, 0.0, 0.0],
    [1.0, 8.0, 28.0, 56.0, 70.0, 56.0, 28.0, 8.0, 1.0, 0.0],
    [1.0, 9.0, 36.0, 84.0, 126.0, 126.0, 84.0, 36.0, 9.0, 1.0],
];

/// The point interval 0 (an exact zero coefficient, skipped by the products).
#[inline]
fn is_zero(a: Ivl) -> bool {
    a.lo == 0.0 && a.hi == 0.0
}

/// Adds `b` to `a`, avoiding `1e-300` widening when either operand is exact zero.
#[inline]
fn add_nz(a: Ivl, b: Ivl) -> Ivl {
    if is_zero(b) {
        a
    } else if is_zero(a) {
        b
    } else {
        a + b
    }
}

/// Subtracts `b` from `a`, avoiding `1e-300` widening when either operand is exact zero.
#[inline]
fn sub_nz(a: Ivl, b: Ivl) -> Ivl {
    if is_zero(b) {
        a
    } else if is_zero(a) && b.lo <= b.hi {
        Ivl::new(-b.hi, -b.lo)
    } else {
        a - b
    }
}

/// Multiplies `a` and `b`, returning exact zero when either operand is exact zero and the
/// other is finite.
#[inline]
fn mul_nz(a: Ivl, b: Ivl) -> Ivl {
    if (is_zero(a) && b.is_finite()) || (is_zero(b) && a.is_finite()) {
        IZ
    } else {
        a * b
    }
}

/// Multiplies `a` by an exact scalar `s`, returning `a` unwidened when `s == 1.0`.
#[inline]
fn scale_exact_f64(a: Ivl, s: f64) -> Ivl {
    if s == 1.0 {
        a
    } else {
        a.mul_f64(s)
    }
}

/// Multiplies `a` by `inv_pos` (an enclosure of `1 / w` for strictly positive finite `w`),
/// returning exact zero when `a` is exact zero and `inv_pos` is finite.
#[inline]
fn div_by_inv_pos(a: Ivl, inv_pos: Ivl) -> Ivl {
    if is_zero(a) && inv_pos.is_finite() {
        IZ
    } else {
        a * inv_pos
    }
}

/// Adds back the per-cell and per-span origin shifts `delta_o` and `o_span` to a shifted
/// `P[0][0]` coordinate, skipping exact zero shifts without widening.
#[inline]
fn add_origin_shift(v: Ivl, delta_o: f64, o_span: f64) -> Ivl {
    let v = if delta_o != 0.0 {
        add_nz(v, Ivl::from(delta_o))
    } else {
        v
    };
    if o_span != 0.0 {
        add_nz(v, Ivl::from(o_span))
    } else {
        v
    }
}

/// Enclosed `1 / k!` for `0 <= k < 16`, rounded outward with the same `2.3e-16 |q| + 1e-300`
/// margin as [`Ivl::checked`] (exact for `k <= 2` where `1 / k!` is dyadic).
#[allow(clippy::indexing_slicing)]
const INV_FACTORIAL: [Ivl; 16] = {
    let mut out = [IZ; 16];
    let mut f = 1.0_f64;
    let mut k = 0;
    while k < 16 {
        if k >= 2 {
            f *= k as f64; // exact in f64 through 18!
        }
        out[k] = if k <= 1 {
            Ivl::new(1.0, 1.0)
        } else if k == 2 {
            Ivl::new(0.5, 0.5)
        } else {
            let q = 1.0 / f;
            let w = q * 2.3e-16 + 1.0e-300;
            Ivl::new(q - w, q + w)
        };
        k += 1;
    }
    out
};

/// `1 / n!` enclosed, from a compile-time constant table for `n < 16`.
#[inline]
fn inverse_factorial(n: usize) -> Ivl {
    if let Some(&v) = INV_FACTORIAL.get(n) {
        return v;
    }
    let mut r = Ivl::from(1.0);
    for i in 2..=n {
        r = r / Ivl::from(i as f64);
    }
    r
}

/// A truncated power series in `x` (along `t`) and `y` (along `sigma`) with enclosed
/// coefficients, of total degree at most `XORD`.
#[derive(Clone, Copy, Debug)]
struct Bs {
    c: [Ivl; LEN],
}

impl Bs {
    const fn zero() -> Self {
        Self { c: [IZ; LEN] }
    }

    fn constant(a: Ivl) -> Self {
        let mut s = Self::zero();
        s.set(0, 0, a);
        s
    }

    #[inline]
    fn at(&self, i: usize, j: usize) -> Ivl {
        if i + j > XORD {
            return IZ;
        }
        self.c.get(ix(i, j)).copied().unwrap_or(IZ)
    }

    #[inline]
    fn set(&mut self, i: usize, j: usize, v: Ivl) {
        if i + j > XORD {
            return;
        }
        if let Some(c) = self.c.get_mut(ix(i, j)) {
            *c = v;
        }
    }

    fn add_n(&self, o: &Self, n: usize) -> Self {
        let mut r = Self::zero();
        let len = terms(n).min(LEN);
        for k in 0..len {
            let a = self.c.get(k).copied().unwrap_or(IZ);
            let b = o.c.get(k).copied().unwrap_or(IZ);
            if let Some(dst) = r.c.get_mut(k) {
                *dst = add_nz(a, b);
            }
        }
        r
    }

    fn sub_n(&self, o: &Self, n: usize) -> Self {
        let mut r = Self::zero();
        let len = terms(n).min(LEN);
        for k in 0..len {
            let a = self.c.get(k).copied().unwrap_or(IZ);
            let b = o.c.get(k).copied().unwrap_or(IZ);
            if let Some(dst) = r.c.get_mut(k) {
                *dst = if is_zero(b) { a } else { a - b };
            }
        }
        r
    }

    fn scale_n(&self, s: Ivl, n: usize) -> Self {
        let mut r = Self::zero();
        let len = terms(n).min(LEN);
        for k in 0..len {
            let a = self.c.get(k).copied().unwrap_or(IZ);
            if !is_zero(a) {
                if let Some(dst) = r.c.get_mut(k) {
                    *dst = a * s;
                }
            }
        }
        r
    }

    fn add_scaled_in_place(&mut self, o: &Self, s: Ivl, n: usize) {
        let len = terms(n).min(LEN);
        for k in 0..len {
            let b = o.c.get(k).copied().unwrap_or(IZ);
            if !is_zero(b) {
                if let Some(a) = self.c.get_mut(k) {
                    *a = add_nz(*a, b * s);
                }
            }
        }
    }

    fn add_mul_in_place(&mut self, p: &Self, q: &Self, n: usize) {
        for d1 in 0..=n {
            for j1 in 0..=d1 {
                let a = p.at(d1 - j1, j1);
                if is_zero(a) {
                    continue;
                }
                for d2 in 0..=(n - d1) {
                    for j2 in 0..=d2 {
                        let b = q.at(d2 - j2, j2);
                        if is_zero(b) {
                            continue;
                        }
                        let idx = ix(d1 - j1 + d2 - j2, j1 + j2);
                        if let Some(slot) = self.c.get_mut(idx) {
                            *slot = add_nz(*slot, a * b);
                        }
                    }
                }
            }
        }
    }

    /// The product, truncated at total degree `n`.
    fn mul(&self, o: &Self, n: usize) -> Self {
        let mut r = Self::zero();
        r.add_mul_in_place(self, o, n);
        r
    }

    /// `d/dx`, of total degree `n - 1` for a series of degree `n`.
    fn dx(&self, n: usize) -> Self {
        let mut r = Self::zero();
        for d in 1..=n {
            for j in 0..d {
                let i = d - j;
                let a = self.at(i, j);
                if !is_zero(a) {
                    r.set(i - 1, j, a.mul_f64(i as f64));
                }
            }
        }
        r
    }
}

/// Stack-allocated triangular table of surface partial derivatives `P[a][b]` (`a + b <= order`,
/// `order <= XORD`). Avoids per-cell heap allocation of [`Partials`].
#[derive(Clone, Copy)]
struct SmallPartials {
    order: usize,
    p: [V3<Ivl>; LEN],
}

impl SmallPartials {
    fn zero(order: usize) -> Self {
        Self {
            order,
            p: [VZ; LEN],
        }
    }

    fn from_partials(src: &Partials<Ivl>, order: usize) -> Self {
        let mut out = Self::zero(order);
        for a in 0..=order {
            for b in 0..=(order - a) {
                out.set(a, b, src.at(a, b));
            }
        }
        out
    }

    #[inline]
    fn at(&self, a: usize, b: usize) -> V3<Ivl> {
        let d = a + b;
        if d > self.order || d > XORD {
            return VZ;
        }
        self.p.get(ix(a, b)).copied().unwrap_or(VZ)
    }

    #[inline]
    fn set(&mut self, a: usize, b: usize, v: V3<Ivl>) {
        if a + b <= XORD {
            if let Some(slot) = self.p.get_mut(ix(a, b)) {
                *slot = v;
            }
        }
    }

    fn hull_with(&mut self, other: &Self, lk: usize) {
        let len = terms(lk).min(LEN);
        for k in 0..len {
            if let (Some(a), Some(&b)) = (self.p.get_mut(k), other.p.get(k)) {
                *a = v_hull(*a, b);
            }
        }
    }
}

/// Cached Taylor polynomial coefficients of one surface knot span `(ku, kv)` about its span
/// midpoint `(u_mid, v_mid)`.
enum SpanCoeffs {
    /// Non-rational span (`W(u, v) == 1` identically): Taylor coefficients `C[i][j]` of
    /// `(S_x, S_y, S_z)`.
    NonRational(Box<[[Ivl; 3]]>),
    /// Rational span: homogeneous Taylor coefficients `C[i][j]` of `(A - o_span * W, W)`
    /// about `(u_mid, v_mid)`, the subtracted span origin `o_span`, the convex-hull range of
    /// the span's control weights `weight_hull`, and the span's homogeneous coordinate scale
    /// `coord_scale` (used to detect shift cancellation and fall back to [`piece_partials`]).
    Rational {
        coeffs: Box<[[Ivl; 4]]>,
        o_span: [f64; 3],
        weight_hull: Ivl,
        coord_scale: f64,
    },
}

/// Cached Taylor polynomial of one surface knot span `(ku, kv)` about its span midpoint
/// `(u_mid, v_mid)`: `S(u_mid + dx, v_mid + dy) = sum C[i][j] dx^i dy^j` for non-rational spans,
/// or homogeneous `(A - o_span * W, W)` shifted in interval arithmetic to each cell's middle
/// before the rational quotient (`Shift::Middle` semantics) for rational spans.
struct SpanPoly {
    u_lo: f64,
    u_hi: f64,
    v_lo: f64,
    v_hi: f64,
    u_mid: f64,
    v_mid: f64,
    p: usize,
    q: usize,
    data: SpanCoeffs,
}

impl SpanPoly {
    fn build(cn: &Nurbs, ku: usize, kv: usize) -> Option<Self> {
        const MAX_DIM: usize = MAX_STACK_DEG + 1;
        let (p, q) = (cn.p, cn.q);
        if p > MAX_STACK_DEG || q > MAX_STACK_DEG {
            return None;
        }
        if ku < p || ku >= cn.nu || kv < q || kv >= cn.nv {
            return None;
        }
        let (u_lo, u_hi) = (knot(&cn.u, ku as isize), knot(&cn.u, ku as isize + 1));
        let (v_lo, v_hi) = (knot(&cn.v, kv as isize), knot(&cn.v, kv as isize + 1));
        if !(u_lo.is_finite()
            && u_hi.is_finite()
            && v_lo.is_finite()
            && v_hi.is_finite()
            && u_lo < u_hi
            && v_lo < v_hi)
        {
            return None;
        }
        let (u_mid, v_mid) = (0.5 * (u_lo + u_hi), 0.5 * (v_lo + v_hi));
        let cols = q + 1;
        let total = (p + 1) * cols;

        if is_span_non_rational(cn, ku, kv) {
            let mut hm = [[IZ; 4]; MAX_DIM * MAX_DIM];
            let hm_slice = hm.get_mut(..total)?;
            let basis_ok = middle_derivatives_into(cn, ku, kv, u_mid, v_mid, None, true, hm_slice);
            if !basis_ok {
                return None;
            }
            let mut coeffs = vec![[IZ; 3]; total];
            for i in 0..=p {
                let fi = inverse_factorial(i);
                for j in 0..=q {
                    let f = fi * inverse_factorial(j);
                    let idx = i * cols + j;
                    if let (Some(src), Some(dst)) = (hm.get(idx), coeffs.get_mut(idx)) {
                        for (d, &s) in dst.iter_mut().zip(src.iter()) {
                            if !is_zero(s) {
                                *d = s * f;
                            }
                        }
                    }
                }
            }
            return Some(Self {
                u_lo,
                u_hi,
                v_lo,
                v_hi,
                u_mid,
                v_mid,
                p,
                q,
                data: SpanCoeffs::NonRational(coeffs.into_boxed_slice()),
            });
        }

        // Rational span: gather control-weight convex hull and coordinate scale over the active
        // `(p + 1) * (q + 1)` control points.
        let mut w_lo = f64::INFINITY;
        let mut w_hi = f64::NEG_INFINITY;
        let mut coord_scale = 0.0_f64;
        for i in 0..=p {
            let row = (ku + i - p) * cn.nv;
            for j in 0..=q {
                let li = 4 * (row + (kv + j - q));
                let w = pw_at(&cn.pw, li + 3);
                if !(w > 0.0 && w.is_finite()) {
                    return None;
                }
                w_lo = w_lo.min(w);
                w_hi = w_hi.max(w);
                for e in 0..3 {
                    let v = pw_at(&cn.pw, li + e);
                    if !v.is_finite() {
                        return None;
                    }
                    coord_scale = coord_scale.max(v.abs());
                }
            }
        }

        // Subtract a span origin `o_span` (center control point in Cartesian coordinates) from
        // the homogeneous control points before forming the Taylor polynomial so `A - o_span * W`
        // stays of the span's diameter (not its distance from the origin) through every cell shift.
        let ci = ku - p / 2;
        let cj = kv - q / 2;
        let cli = 4 * (ci * cn.nv + cj);
        let cw = pw_at(&cn.pw, cli + 3);
        let cand = [
            pw_at(&cn.pw, cli) / cw,
            pw_at(&cn.pw, cli + 1) / cw,
            pw_at(&cn.pw, cli + 2) / cw,
        ];
        let o_span = if cand.iter().all(|x| x.is_finite()) {
            cand
        } else {
            [0.0; 3]
        };

        let nu_cols = p + 1;
        let nv_cols = q + 1;
        let mut nu = [IZ; MAX_DIM * MAX_DIM];
        let mut nv = [IZ; MAX_DIM * MAX_DIM];
        let nu_slice = nu.get_mut(..nu_cols * nu_cols)?;
        let nv_slice = nv.get_mut(..nv_cols * nv_cols)?;
        ders_basis_into(&cn.u, ku, p, Ivl::from(u_mid), p, nu_slice);
        ders_basis_into(&cn.v, kv, q, Ivl::from(v_mid), q, nv_slice);
        let basis_ok = nu
            .get(..nu_cols)
            .is_some_and(|r| r.iter().all(|x| x.is_finite()))
            && nv
                .get(..nv_cols)
                .is_some_and(|r| r.iter().all(|x| x.is_finite()));
        if !basis_ok {
            return None;
        }

        // Separable homogeneous derivatives of `(A - o_span * W, W)` at `(u_mid, v_mid)`.
        let mut tmp = [[IZ; 4]; MAX_DIM * MAX_DIM];
        for i in 0..=p {
            let base_row = (ku + i - p) * cn.nv;
            for b in 0..=q {
                let mut h = [IZ; 4];
                let nv_row = b * nv_cols;
                for j in 0..=q {
                    let c = nv.get(nv_row + j).copied().unwrap_or(IZ);
                    if is_zero(c) {
                        continue;
                    }
                    let li = 4 * (base_row + (kv + j - q));
                    let w = pw_at(&cn.pw, li + 3);
                    for (e, (he, &oe)) in h.iter_mut().zip(&o_span).enumerate() {
                        let v = pw_at(&cn.pw, li + e);
                        let shifted = if oe == 0.0 {
                            Ivl::from(v)
                        } else if w == 1.0 {
                            if v == oe {
                                IZ
                            } else {
                                Ivl::from(v) - Ivl::from(oe)
                            }
                        } else {
                            Ivl::from(v) - Ivl::from(oe).mul_f64(w)
                        };
                        if !is_zero(shifted) {
                            *he = add_nz(*he, c * shifted);
                        }
                    }
                    h[3] = add_nz(h[3], c.mul_f64(w));
                }
                if let Some(slot) = tmp.get_mut(i * nv_cols + b) {
                    *slot = h;
                }
            }
        }

        let mut coeffs = vec![[IZ; 4]; total];
        for a in 0..=p {
            let fa = inverse_factorial(a);
            let nu_row = a * nu_cols;
            for b in 0..=q {
                let mut h = [IZ; 4];
                for i in 0..=p {
                    let c = nu.get(nu_row + i).copied().unwrap_or(IZ);
                    if is_zero(c) {
                        continue;
                    }
                    let tib = tmp.get(i * nv_cols + b).copied().unwrap_or([IZ; 4]);
                    for (he, &t) in h.iter_mut().zip(&tib) {
                        if !is_zero(t) {
                            *he = add_nz(*he, c * t);
                        }
                    }
                }
                let trivial_scale = a <= 1 && b <= 1;
                let f = if b <= 1 {
                    fa
                } else if a <= 1 {
                    inverse_factorial(b)
                } else {
                    fa * inverse_factorial(b)
                };
                if let Some(dst) = coeffs.get_mut(a * cols + b) {
                    for (d, &s) in dst.iter_mut().zip(&h) {
                        if !s.is_finite() {
                            return None;
                        }
                        if !is_zero(s) {
                            *d = if trivial_scale { s } else { s * f };
                        }
                    }
                }
            }
        }

        Some(Self {
            u_lo,
            u_hi,
            v_lo,
            v_hi,
            u_mid,
            v_mid,
            p,
            q,
            data: SpanCoeffs::Rational {
                coeffs: coeffs.into_boxed_slice(),
                o_span,
                weight_hull: Ivl::new(w_lo, w_hi),
                coord_scale,
            },
        })
    }

    fn contains(&self, u: Ivl, v: Ivl) -> bool {
        u.lo >= self.u_lo && u.hi <= self.u_hi && v.lo >= self.v_lo && v.hi <= self.v_hi
    }

    /// Fast first-order (`[S, S_u, S_v]`) box evaluation and optional 0th-order (`S`) midpoint
    /// evaluation for `p <= 3, q <= 3`: uses 16-entry stack tables and returns 192 bytes instead
    /// of zeroing 16 KB of 81-entry tables and returning 2.6 KB [`SmallPartials`].
    #[allow(clippy::indexing_slicing)]
    fn eval_lk1(
        &self,
        u_box: Ivl,
        v_box: Ivl,
        mid: Option<(Ivl, Ivl)>,
    ) -> Option<([V3<Ivl>; 3], Option<V3<Ivl>>)> {
        let (p, q) = (self.p, self.q);
        match &self.data {
            SpanCoeffs::NonRational(coeffs) => {
                // Planar / bilinear non-rational ultra-fast path.
                if p == 1 && q == 1 {
                    let c00 = coeffs.first().copied().unwrap_or([IZ; 3]);
                    let c01 = coeffs.get(1).copied().unwrap_or([IZ; 3]);
                    let c10 = coeffs.get(2).copied().unwrap_or([IZ; 3]);
                    let c11 = coeffs.get(3).copied().unwrap_or([IZ; 3]);
                    if is_zero(c11[0]) && is_zero(c11[1]) && is_zero(c11[2]) {
                        let du = u_box - Ivl::from(self.u_mid);
                        let dv = v_box - Ivl::from(self.v_mid);
                        let s = V3 {
                            x: add_nz(add_nz(c00[0], c10[0] * du), c01[0] * dv),
                            y: add_nz(add_nz(c00[1], c10[1] * du), c01[1] * dv),
                            z: add_nz(add_nz(c00[2], c10[2] * du), c01[2] * dv),
                        };
                        let su = V3 {
                            x: c10[0],
                            y: c10[1],
                            z: c10[2],
                        };
                        let sv = V3 {
                            x: c01[0],
                            y: c01[1],
                            z: c01[2],
                        };
                        let sm = mid.map(|(u_m, v_m)| {
                            let dum = u_m - Ivl::from(self.u_mid);
                            let dvm = v_m - Ivl::from(self.v_mid);
                            V3 {
                                x: add_nz(add_nz(c00[0], c10[0] * dum), c01[0] * dvm),
                                y: add_nz(add_nz(c00[1], c10[1] * dum), c01[1] * dvm),
                                z: add_nz(add_nz(c00[2], c10[2] * dum), c01[2] * dvm),
                            }
                        });
                        return Some(([s, su, sv], sm));
                    }
                    let (um, vm) = match mid {
                        Some((u_m, v_m)) => (u_m.mid(), v_m.mid()),
                        None => (u_box.mid(), v_box.mid()),
                    };
                    let dx = Ivl::from(um) - Ivl::from(self.u_mid);
                    let dy = Ivl::from(vm) - Ivl::from(self.v_mid);
                    let mut d00 = [IZ; 3];
                    let mut d10 = [IZ; 3];
                    let mut d01 = [IZ; 3];
                    for e in 0..3 {
                        let a = add_nz(c00[e], c01[e] * dy);
                        let b = add_nz(c10[e], c11[e] * dy);
                        d00[e] = add_nz(a, b * dx);
                        d10[e] = b;
                        d01[e] = add_nz(c01[e], c11[e] * dx);
                    }
                    let eval_pt = |du: Ivl, dv: Ivl| -> V3<Ivl> {
                        let duv = du * dv;
                        V3 {
                            x: add_nz(
                                add_nz(add_nz(d00[0], d10[0] * du), d01[0] * dv),
                                c11[0] * duv,
                            ),
                            y: add_nz(
                                add_nz(add_nz(d00[1], d10[1] * du), d01[1] * dv),
                                c11[1] * duv,
                            ),
                            z: add_nz(
                                add_nz(add_nz(d00[2], d10[2] * du), d01[2] * dv),
                                c11[2] * duv,
                            ),
                        }
                    };
                    let sm =
                        mid.map(|(u_m, v_m)| eval_pt(u_m - Ivl::from(um), v_m - Ivl::from(vm)));
                    let du = u_box - Ivl::from(um);
                    let dv = v_box - Ivl::from(vm);
                    let s = eval_pt(du, dv);
                    let su = V3 {
                        x: add_nz(d10[0], c11[0] * dv),
                        y: add_nz(d10[1], c11[1] * dv),
                        z: add_nz(d10[2], c11[2] * dv),
                    };
                    let sv = V3 {
                        x: add_nz(d01[0], c11[0] * du),
                        y: add_nz(d01[1], c11[1] * du),
                        z: add_nz(d01[2], c11[2] * du),
                    };
                    return Some(([s, su, sv], sm));
                }

                if p > 3 || q > 3 {
                    let (pr, pm) =
                        self.eval_pair(u_box, v_box, 1, mid.map(|(u_m, v_m)| (u_m, v_m, 0)))?;
                    return Some((
                        [pr.at(0, 0), pr.at(1, 0), pr.at(0, 1)],
                        pm.map(|m| m.at(0, 0)),
                    ));
                }

                // Degree <= 3 fast path: 16-entry `d` table, no 81-entry temporaries, no `SmallPartials`.
                let cols = q + 1;
                let total = (p + 1) * cols;
                let (um, vm) = match mid {
                    Some((u_m, v_m)) => (u_m.mid(), v_m.mid()),
                    None => (u_box.mid(), v_box.mid()),
                };
                let mut d = [[IZ; 3]; 16];
                for (dst, &src) in d.iter_mut().zip(coeffs.iter()).take(total) {
                    *dst = src;
                }
                if vm != self.v_mid && q > 0 {
                    let dy = Ivl::from(vm) - Ivl::from(self.v_mid);
                    for i in 0..=p {
                        let row = i * cols;
                        for k in 0..q {
                            for j in (k..q).rev() {
                                let next = d[row + j + 1];
                                let cur = &mut d[row + j];
                                for e in 0..3 {
                                    if !is_zero(next[e]) {
                                        cur[e] = add_nz(cur[e], dy * next[e]);
                                    }
                                }
                            }
                        }
                    }
                }
                if um != self.u_mid && p > 0 {
                    let dx = Ivl::from(um) - Ivl::from(self.u_mid);
                    for j in 0..=q {
                        for k in 0..p {
                            for i in (k..p).rev() {
                                let next = d[(i + 1) * cols + j];
                                let cur = &mut d[i * cols + j];
                                for e in 0..3 {
                                    if !is_zero(next[e]) {
                                        cur[e] = add_nz(cur[e], dx * next[e]);
                                    }
                                }
                            }
                        }
                    }
                }

                // Optional 0th-order midpoint evaluation via separable Horner (no `SmallPartials`).
                let s_mid = mid.map(|(u_m, v_m)| {
                    let hm = if u_m.lo == u_m.hi && v_m.lo == v_m.hi && u_m.lo == um && v_m.lo == vm
                    {
                        d[0]
                    } else {
                        let dum = u_m - Ivl::from(um);
                        let dvm = v_m - Ivl::from(vm);
                        let mut tmp = [[IZ; 3]; 4];
                        for i in 0..=p {
                            let row = i * cols;
                            let mut h = d[row + q];
                            for j in (0..q).rev() {
                                let dj = d[row + j];
                                for e in 0..3 {
                                    h[e] = add_nz(dj[e], dvm * h[e]);
                                }
                            }
                            tmp[i] = h;
                        }
                        let mut h = tmp[p];
                        for i in (0..p).rev() {
                            let ti = tmp[i];
                            for e in 0..3 {
                                h[e] = add_nz(ti[e], dum * h[e]);
                            }
                        }
                        h
                    };
                    V3 {
                        x: hm[0],
                        y: hm[1],
                        z: hm[2],
                    }
                });

                // Evaluate `(0,0), (1,0), (0,1)` over `u_box x v_box`.
                let (h00, h10, h01) = if u_box.lo == u_box.hi
                    && v_box.lo == v_box.hi
                    && u_box.lo == um
                    && v_box.lo == vm
                {
                    (
                        d[0],
                        if p > 0 { d[cols] } else { [IZ; 3] },
                        if q > 0 { d[1] } else { [IZ; 3] },
                    )
                } else {
                    let du = u_box - Ivl::from(um);
                    let dv = v_box - Ivl::from(vm);
                    let mut pu = [IZ; 4];
                    let mut pv = [IZ; 4];
                    pu[0] = Ivl::from(1.0);
                    pv[0] = Ivl::from(1.0);
                    for i in 1..=p {
                        pu[i] = pu[i - 1] * du;
                    }
                    for j in 1..=q {
                        pv[j] = pv[j - 1] * dv;
                    }
                    let mut t0 = [[IZ; 3]; 4];
                    let mut t1 = [[IZ; 3]; 4];
                    for i in 0..=p {
                        let row = i * cols;
                        let mut s0 = d[row];
                        for j in 1..=q {
                            let c = pv[j];
                            if is_zero(c) {
                                continue;
                            }
                            let dij = d[row + j];
                            for e in 0..3 {
                                if !is_zero(dij[e]) {
                                    s0[e] = add_nz(s0[e], dij[e] * c);
                                }
                            }
                        }
                        t0[i] = s0;
                        let mut s1 = if q > 0 { d[row + 1] } else { [IZ; 3] };
                        for j in 2..=q {
                            let c = pv[j - 1].mul_f64(j as f64);
                            if is_zero(c) {
                                continue;
                            }
                            let dij = d[row + j];
                            for e in 0..3 {
                                if !is_zero(dij[e]) {
                                    s1[e] = add_nz(s1[e], dij[e] * c);
                                }
                            }
                        }
                        t1[i] = s1;
                    }
                    let mut a00 = t0[0];
                    let mut a10 = if p > 0 { t0[1] } else { [IZ; 3] };
                    let mut a01 = t1[0];
                    for i in 1..=p {
                        let c0 = pu[i];
                        if !is_zero(c0) {
                            for e in 0..3 {
                                if !is_zero(t0[i][e]) {
                                    a00[e] = add_nz(a00[e], t0[i][e] * c0);
                                }
                                if !is_zero(t1[i][e]) {
                                    a01[e] = add_nz(a01[e], t1[i][e] * c0);
                                }
                            }
                        }
                        if i >= 2 {
                            let c1 = pu[i - 1].mul_f64(i as f64);
                            if !is_zero(c1) {
                                for e in 0..3 {
                                    if !is_zero(t0[i][e]) {
                                        a10[e] = add_nz(a10[e], t0[i][e] * c1);
                                    }
                                }
                            }
                        }
                    }
                    (a00, a10, a01)
                };

                Some((
                    [
                        V3 {
                            x: h00[0],
                            y: h00[1],
                            z: h00[2],
                        },
                        V3 {
                            x: h10[0],
                            y: h10[1],
                            z: h10[2],
                        },
                        V3 {
                            x: h01[0],
                            y: h01[1],
                            z: h01[2],
                        },
                    ],
                    s_mid,
                ))
            }
            SpanCoeffs::Rational {
                coeffs,
                o_span,
                weight_hull,
                coord_scale,
            } => {
                if p > 3 || q > 3 {
                    let (pr, pm) =
                        self.eval_pair(u_box, v_box, 1, mid.map(|(u_m, v_m)| (u_m, v_m, 0)))?;
                    return Some((
                        [pr.at(0, 0), pr.at(1, 0), pr.at(0, 1)],
                        pm.map(|m| m.at(0, 0)),
                    ));
                }
                let u_len = self.u_hi - self.u_lo;
                let v_len = self.v_hi - self.v_lo;
                let mut d = [[IZ; 4]; 16];
                let (um_b, vm_b) = (u_box.mid(), v_box.mid());
                if let Some((u_m, v_m)) = mid {
                    let (um_m, vm_m) = (u_m.mid(), v_m.mid());
                    let share = (um_m - um_b).abs() <= 0.1 * (u_box.hi - u_box.lo)
                        && (vm_m - vm_b).abs() <= 0.1 * (v_box.hi - v_box.lo);
                    shift_rational_coeffs(coeffs, p, q, self.u_mid, self.v_mid, um_m, vm_m, &mut d);
                    let delta_o_m = centre_and_check_shifted_rational(
                        &mut d,
                        p,
                        q,
                        u_len,
                        v_len,
                        *coord_scale,
                    )?;
                    let s_mid = eval_rational_lk0_mid(
                        &d,
                        p,
                        q,
                        um_m,
                        vm_m,
                        u_m,
                        v_m,
                        *weight_hull,
                        delta_o_m,
                        *o_span,
                    )?;
                    let box_v = if share {
                        eval_rational_lk1_box(
                            &d,
                            p,
                            q,
                            um_m,
                            vm_m,
                            u_box,
                            v_box,
                            *weight_hull,
                            delta_o_m,
                            *o_span,
                        )?
                    } else {
                        shift_rational_coeffs(
                            coeffs, p, q, self.u_mid, self.v_mid, um_b, vm_b, &mut d,
                        );
                        let delta_o_b = centre_and_check_shifted_rational(
                            &mut d,
                            p,
                            q,
                            u_len,
                            v_len,
                            *coord_scale,
                        )?;
                        eval_rational_lk1_box(
                            &d,
                            p,
                            q,
                            um_b,
                            vm_b,
                            u_box,
                            v_box,
                            *weight_hull,
                            delta_o_b,
                            *o_span,
                        )?
                    };
                    Some((box_v, Some(s_mid)))
                } else {
                    shift_rational_coeffs(coeffs, p, q, self.u_mid, self.v_mid, um_b, vm_b, &mut d);
                    let delta_o_b = centre_and_check_shifted_rational(
                        &mut d,
                        p,
                        q,
                        u_len,
                        v_len,
                        *coord_scale,
                    )?;
                    let box_v = eval_rational_lk1_box(
                        &d,
                        p,
                        q,
                        um_b,
                        vm_b,
                        u_box,
                        v_box,
                        *weight_hull,
                        delta_o_b,
                        *o_span,
                    )?;
                    Some((box_v, None))
                }
            }
        }
    }

    /// Evaluates partials over `(u_box, v_box)` (up to `lk_box`) and optionally over a nested
    /// midpoint box `(u_mid, v_mid)` (up to `lk_mid`) from the span's cached polynomial.
    fn eval_pair(
        &self,
        u_box: Ivl,
        v_box: Ivl,
        lk_box: usize,
        mid: Option<(Ivl, Ivl, usize)>,
    ) -> Option<(SmallPartials, Option<SmallPartials>)> {
        if lk_box > XORD || mid.is_some_and(|(_, _, lk_m)| lk_m > XORD) {
            return None;
        }
        const MAX_DIM: usize = MAX_STACK_DEG + 1;
        let (p, q) = (self.p, self.q);
        match &self.data {
            SpanCoeffs::NonRational(coeffs) => {
                let cols = q + 1;
                let total = (p + 1) * cols;
                let (um, vm) = match mid {
                    Some((u_m, v_m, _)) => (u_m.mid(), v_m.mid()),
                    None => (u_box.mid(), v_box.mid()),
                };

                let mut d = [[IZ; 3]; MAX_DIM * MAX_DIM];
                for (dst, &src) in d.iter_mut().zip(coeffs.iter()).take(total) {
                    *dst = src;
                }

                // Separable Ruffini-Horner shift from (self.u_mid, self.v_mid) to (um, vm).
                if vm != self.v_mid && q > 0 {
                    let dy = Ivl::from(vm) - Ivl::from(self.v_mid);
                    for i in 0..=p {
                        let row = i * cols;
                        for k in 0..q {
                            for j in (k..q).rev() {
                                let next = d.get(row + j + 1).copied().unwrap_or([IZ; 3]);
                                if let Some(cur) = d.get_mut(row + j) {
                                    for (ce, &ne) in cur.iter_mut().zip(&next) {
                                        if !is_zero(ne) {
                                            *ce = add_nz(*ce, dy * ne);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if um != self.u_mid && p > 0 {
                    let dx = Ivl::from(um) - Ivl::from(self.u_mid);
                    for j in 0..=q {
                        for k in 0..p {
                            for i in (k..p).rev() {
                                let next = d.get((i + 1) * cols + j).copied().unwrap_or([IZ; 3]);
                                if let Some(cur) = d.get_mut(i * cols + j) {
                                    for (ce, &ne) in cur.iter_mut().zip(&next) {
                                        if !is_zero(ne) {
                                            *ce = add_nz(*ce, dx * ne);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                let pm = mid
                    .map(|(u_m, v_m, lk_m)| eval_shifted_taylor(&d, p, q, um, vm, u_m, v_m, lk_m));
                let pr = eval_shifted_taylor(&d, p, q, um, vm, u_box, v_box, lk_box);
                Some((pr, pm))
            }
            SpanCoeffs::Rational {
                coeffs,
                o_span,
                weight_hull,
                coord_scale,
            } => {
                let u_len = self.u_hi - self.u_lo;
                let v_len = self.v_hi - self.v_lo;
                let mut d = [[IZ; 4]; MAX_DIM * MAX_DIM];
                let (um_b, vm_b) = (u_box.mid(), v_box.mid());
                if let Some((u_m, v_m, lk_m)) = mid {
                    let (um_m, vm_m) = (u_m.mid(), v_m.mid());
                    let share = (um_m - um_b).abs() <= 0.1 * (u_box.hi - u_box.lo)
                        && (vm_m - vm_b).abs() <= 0.1 * (v_box.hi - v_box.lo);
                    shift_rational_coeffs(coeffs, p, q, self.u_mid, self.v_mid, um_m, vm_m, &mut d);
                    let delta_o_m = centre_and_check_shifted_rational(
                        &mut d,
                        p,
                        q,
                        u_len,
                        v_len,
                        *coord_scale,
                    )?;
                    let pm = eval_shifted_rational(
                        &d,
                        p,
                        q,
                        um_m,
                        vm_m,
                        u_m,
                        v_m,
                        lk_m,
                        *weight_hull,
                        delta_o_m,
                        *o_span,
                    )?;
                    let pr = if share {
                        eval_shifted_rational(
                            &d,
                            p,
                            q,
                            um_m,
                            vm_m,
                            u_box,
                            v_box,
                            lk_box,
                            *weight_hull,
                            delta_o_m,
                            *o_span,
                        )?
                    } else {
                        shift_rational_coeffs(
                            coeffs, p, q, self.u_mid, self.v_mid, um_b, vm_b, &mut d,
                        );
                        let delta_o_b = centre_and_check_shifted_rational(
                            &mut d,
                            p,
                            q,
                            u_len,
                            v_len,
                            *coord_scale,
                        )?;
                        eval_shifted_rational(
                            &d,
                            p,
                            q,
                            um_b,
                            vm_b,
                            u_box,
                            v_box,
                            lk_box,
                            *weight_hull,
                            delta_o_b,
                            *o_span,
                        )?
                    };
                    Some((pr, Some(pm)))
                } else {
                    shift_rational_coeffs(coeffs, p, q, self.u_mid, self.v_mid, um_b, vm_b, &mut d);
                    let delta_o_b = centre_and_check_shifted_rational(
                        &mut d,
                        p,
                        q,
                        u_len,
                        v_len,
                        *coord_scale,
                    )?;
                    let pr = eval_shifted_rational(
                        &d,
                        p,
                        q,
                        um_b,
                        vm_b,
                        u_box,
                        v_box,
                        lk_box,
                        *weight_hull,
                        delta_o_b,
                        *o_span,
                    )?;
                    Some((pr, None))
                }
            }
        }
    }
}

/// Separable Ruffini-Horner Taylor shift of 4-component homogeneous coefficients from
/// `(u_mid, v_mid)` to `(um, vm)`.
#[allow(clippy::too_many_arguments)]
fn shift_rational_coeffs(
    coeffs: &[[Ivl; 4]],
    p: usize,
    q: usize,
    u_mid: f64,
    v_mid: f64,
    um: f64,
    vm: f64,
    d: &mut [[Ivl; 4]],
) {
    let cols = q + 1;
    let total = (p + 1) * cols;
    for (dst, &src) in d.iter_mut().zip(coeffs.iter()).take(total) {
        *dst = src;
    }
    if vm != v_mid && q > 0 {
        let dy = Ivl::from(vm) - Ivl::from(v_mid);
        for i in 0..=p {
            let row = i * cols;
            for k in 0..q {
                for j in (k..q).rev() {
                    let next = d.get(row + j + 1).copied().unwrap_or([IZ; 4]);
                    if let Some(cur) = d.get_mut(row + j) {
                        for (ce, &ne) in cur.iter_mut().zip(&next) {
                            if !is_zero(ne) {
                                *ce = add_nz(*ce, dy * ne);
                            }
                        }
                    }
                }
            }
        }
    }
    if um != u_mid && p > 0 {
        let dx = Ivl::from(um) - Ivl::from(u_mid);
        for j in 0..=q {
            for k in 0..p {
                for i in (k..p).rev() {
                    let next = d.get((i + 1) * cols + j).copied().unwrap_or([IZ; 4]);
                    if let Some(cur) = d.get_mut(i * cols + j) {
                        for (ce, &ne) in cur.iter_mut().zip(&next) {
                            if !is_zero(ne) {
                                *ce = add_nz(*ce, dx * ne);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Validates shifted homogeneous Taylor coefficients `d` at `(um, vm)` against cancellation or
/// Horner shift widening, computes the cell-middle shift `delta_o`, and subtracts `delta_o * W`
/// from `d[..total][0..3]` in place (`Shift::Middle` semantics). Returns `None` when the shifted
/// coefficients are not finite, weights are not proved positive at the middle, or the shift lost
/// precision relative to the span's scale (caller falls back to [`piece_partials`]).
fn centre_and_check_shifted_rational(
    d: &mut [[Ivl; 4]],
    p: usize,
    q: usize,
    u_len: f64,
    v_len: f64,
    coord_scale: f64,
) -> Option<[f64; 3]> {
    let cols = q + 1;
    let total = (p + 1) * cols;
    if !d
        .iter()
        .take(total)
        .all(|h| h.iter().all(|c| c.is_finite()))
    {
        return None;
    }
    let d0 = d.first().copied()?;
    let wm = d0[3];
    if !(wm.lo > 0.0 && wm.hi.is_finite()) {
        return None;
    }
    // Detect weight or coordinate cancellation during the Horner shift from the span's middle.
    if wm.hi - wm.lo > 1e-11 * wm.lo {
        return None;
    }
    let coord_tol = 1e-11 * coord_scale;
    for &c in d0.iter().take(3) {
        if c.hi - c.lo > coord_tol {
            return None;
        }
    }
    if p > 0 {
        let d10 = d.get(cols).copied().unwrap_or([IZ; 4]);
        if (d10[3].hi - d10[3].lo) * u_len > 1e-10 * wm.lo {
            return None;
        }
        let d10_tol = 1e-10 * coord_scale;
        for &c in d10.iter().take(3) {
            if (c.hi - c.lo) * u_len > d10_tol {
                return None;
            }
        }
    }
    if q > 0 {
        let d01 = d.get(1).copied().unwrap_or([IZ; 4]);
        if (d01[3].hi - d01[3].lo) * v_len > 1e-10 * wm.lo {
            return None;
        }
        let d01_tol = 1e-10 * coord_scale;
        for &c in d01.iter().take(3) {
            if (c.hi - c.lo) * v_len > d01_tol {
                return None;
            }
        }
    }
    let w_mid = wm.mid();
    let delta_o = [
        d0[0].mid() / w_mid,
        d0[1].mid() / w_mid,
        d0[2].mid() / w_mid,
    ];
    if !delta_o.iter().all(|x| x.is_finite()) {
        return None;
    }
    for h in d.iter_mut().take(total) {
        let w = h[3];
        if is_zero(w) {
            continue;
        }
        for (he, &oe) in h.iter_mut().zip(&delta_o) {
            if oe != 0.0 {
                *he = sub_nz(*he, w.mul_f64(oe));
            }
        }
    }
    Some(delta_o)
}

/// Evaluates `S` (0th order) over `u_m x v_m` via separable Horner from shifted, cell-centred
/// 4-component rational Taylor coefficients `d` (`p <= 3, q <= 3`).
#[allow(clippy::too_many_arguments)]
fn eval_rational_lk0_mid(
    d: &[[Ivl; 4]; 16],
    p: usize,
    q: usize,
    um: f64,
    vm: f64,
    u_m: Ivl,
    v_m: Ivl,
    weight_hull: Ivl,
    delta_o: [f64; 3],
    o_span: [f64; 3],
) -> Option<V3<Ivl>> {
    let cols = q + 1;
    let hm = if u_m.lo == u_m.hi && v_m.lo == v_m.hi && u_m.lo == um && v_m.lo == vm {
        d[0]
    } else {
        let dum = u_m - Ivl::from(um);
        let dvm = v_m - Ivl::from(vm);
        let mut tmp = [[IZ; 4]; 4];
        for i in 0..=p {
            let row = i * cols;
            let mut h = d.get(row + q).copied().unwrap_or([IZ; 4]);
            for j in (0..q).rev() {
                let dj = d.get(row + j).copied().unwrap_or([IZ; 4]);
                for (he, &dje) in h.iter_mut().zip(&dj) {
                    *he = add_nz(dje, mul_nz(dvm, *he));
                }
            }
            if let Some(slot) = tmp.get_mut(i) {
                *slot = h;
            }
        }
        let mut h = tmp.get(p).copied().unwrap_or([IZ; 4]);
        for i in (0..p).rev() {
            let ti = tmp.get(i).copied().unwrap_or([IZ; 4]);
            for (he, &tie) in h.iter_mut().zip(&ti) {
                *he = add_nz(tie, mul_nz(dum, *he));
            }
        }
        h
    };
    let w_raw = hm[3];
    if w_raw.lo.is_nan() || w_raw.hi.is_nan() {
        return None;
    }
    let w00 = Ivl::new(w_raw.lo.max(weight_hull.lo), w_raw.hi.min(weight_hull.hi));
    if !(w00.lo > 0.0 && w00.lo <= w00.hi && w00.hi.is_finite()) {
        return None;
    }
    let inv_w00 = Ivl::checked(1.0 / w00.hi, 1.0 / w00.lo);
    Some(V3 {
        x: add_origin_shift(div_by_inv_pos(hm[0], inv_w00), delta_o[0], o_span[0]),
        y: add_origin_shift(div_by_inv_pos(hm[1], inv_w00), delta_o[1], o_span[1]),
        z: add_origin_shift(div_by_inv_pos(hm[2], inv_w00), delta_o[2], o_span[2]),
    })
}

/// Evaluates `[S, S_u, S_v]` over `u_box x v_box` from shifted, cell-centred 4-component
/// rational Taylor coefficients `d` (`p <= 3, q <= 3`), proving weights positive via
/// `weight_hull` before taking the rational quotient and adding back `delta_o + o_span`.
#[allow(clippy::too_many_arguments)]
fn eval_rational_lk1_box(
    d: &[[Ivl; 4]; 16],
    p: usize,
    q: usize,
    um: f64,
    vm: f64,
    u_box: Ivl,
    v_box: Ivl,
    weight_hull: Ivl,
    delta_o: [f64; 3],
    o_span: [f64; 3],
) -> Option<[V3<Ivl>; 3]> {
    let cols = q + 1;
    let (h00, h10, h01) =
        if u_box.lo == u_box.hi && v_box.lo == v_box.hi && u_box.lo == um && v_box.lo == vm {
            (
                d[0],
                if p > 0 {
                    d.get(cols).copied().unwrap_or([IZ; 4])
                } else {
                    [IZ; 4]
                },
                if q > 0 {
                    d.get(1).copied().unwrap_or([IZ; 4])
                } else {
                    [IZ; 4]
                },
            )
        } else {
            let du = u_box - Ivl::from(um);
            let dv = v_box - Ivl::from(vm);
            let mut pu = [IZ; 4];
            let mut pv = [IZ; 4];
            pu[0] = Ivl::from(1.0);
            pv[0] = Ivl::from(1.0);
            for i in 1..=p {
                let prev = pu.get(i - 1).copied().unwrap_or(IZ);
                if let Some(slot) = pu.get_mut(i) {
                    *slot = prev * du;
                }
            }
            for j in 1..=q {
                let prev = pv.get(j - 1).copied().unwrap_or(IZ);
                if let Some(slot) = pv.get_mut(j) {
                    *slot = prev * dv;
                }
            }
            let mut t0 = [[IZ; 4]; 4];
            let mut t1 = [[IZ; 4]; 4];
            for i in 0..=p {
                let row = i * cols;
                let mut s0 = d.get(row).copied().unwrap_or([IZ; 4]);
                for j in 1..=q {
                    let c = pv.get(j).copied().unwrap_or(IZ);
                    if is_zero(c) {
                        continue;
                    }
                    let dij = d.get(row + j).copied().unwrap_or([IZ; 4]);
                    for (se, &de) in s0.iter_mut().zip(&dij) {
                        if !is_zero(de) {
                            *se = add_nz(*se, de * c);
                        }
                    }
                }
                if let Some(slot) = t0.get_mut(i) {
                    *slot = s0;
                }
                let mut s1 = if q > 0 {
                    d.get(row + 1).copied().unwrap_or([IZ; 4])
                } else {
                    [IZ; 4]
                };
                for j in 2..=q {
                    let c = pv.get(j - 1).copied().unwrap_or(IZ).mul_f64(j as f64);
                    if is_zero(c) {
                        continue;
                    }
                    let dij = d.get(row + j).copied().unwrap_or([IZ; 4]);
                    for (se, &de) in s1.iter_mut().zip(&dij) {
                        if !is_zero(de) {
                            *se = add_nz(*se, de * c);
                        }
                    }
                }
                if let Some(slot) = t1.get_mut(i) {
                    *slot = s1;
                }
            }
            let mut a00 = t0[0];
            let mut a10 = if p > 0 { t0[1] } else { [IZ; 4] };
            let mut a01 = t1[0];
            for i in 1..=p {
                let t0i = t0.get(i).copied().unwrap_or([IZ; 4]);
                let t1i = t1.get(i).copied().unwrap_or([IZ; 4]);
                let c0 = pu.get(i).copied().unwrap_or(IZ);
                if !is_zero(c0) {
                    for (ae, &te) in a00.iter_mut().zip(&t0i) {
                        if !is_zero(te) {
                            *ae = add_nz(*ae, te * c0);
                        }
                    }
                    for (ae, &te) in a01.iter_mut().zip(&t1i) {
                        if !is_zero(te) {
                            *ae = add_nz(*ae, te * c0);
                        }
                    }
                }
                if i >= 2 {
                    let c1 = pu.get(i - 1).copied().unwrap_or(IZ).mul_f64(i as f64);
                    if !is_zero(c1) {
                        for (ae, &te) in a10.iter_mut().zip(&t0i) {
                            if !is_zero(te) {
                                *ae = add_nz(*ae, te * c1);
                            }
                        }
                    }
                }
            }
            (a00, a10, a01)
        };

    let w_raw = h00[3];
    if w_raw.lo.is_nan() || w_raw.hi.is_nan() {
        return None;
    }
    let w00 = Ivl::new(w_raw.lo.max(weight_hull.lo), w_raw.hi.min(weight_hull.hi));
    if !(w00.lo > 0.0 && w00.lo <= w00.hi && w00.hi.is_finite()) {
        return None;
    }
    let inv_w00 = Ivl::checked(1.0 / w00.hi, 1.0 / w00.lo);
    let q00 = [
        div_by_inv_pos(h00[0], inv_w00),
        div_by_inv_pos(h00[1], inv_w00),
        div_by_inv_pos(h00[2], inv_w00),
    ];
    let quot1 = |a_d: [Ivl; 4], w_d: Ivl| -> V3<Ivl> {
        if is_zero(w_d) {
            V3 {
                x: div_by_inv_pos(a_d[0], inv_w00),
                y: div_by_inv_pos(a_d[1], inv_w00),
                z: div_by_inv_pos(a_d[2], inv_w00),
            }
        } else {
            V3 {
                x: div_by_inv_pos(sub_nz(a_d[0], mul_nz(w_d, q00[0])), inv_w00),
                y: div_by_inv_pos(sub_nz(a_d[1], mul_nz(w_d, q00[1])), inv_w00),
                z: div_by_inv_pos(sub_nz(a_d[2], mul_nz(w_d, q00[2])), inv_w00),
            }
        }
    };
    let p00 = V3 {
        x: add_origin_shift(q00[0], delta_o[0], o_span[0]),
        y: add_origin_shift(q00[1], delta_o[1], o_span[1]),
        z: add_origin_shift(q00[2], delta_o[2], o_span[2]),
    };
    Some([p00, quot1(h10, h10[3]), quot1(h01, h01[3])])
}

/// Evaluates partial derivatives up to `lk` over `u_ivl x v_ivl` from shifted, cell-centred
/// rational Taylor coefficients `d[i][j]` (`(A - (o_span + delta_o) * W, W)`) at `(um, vm)`.
#[allow(clippy::too_many_arguments)]
fn eval_shifted_rational(
    d: &[[Ivl; 4]],
    p: usize,
    q: usize,
    um: f64,
    vm: f64,
    u_ivl: Ivl,
    v_ivl: Ivl,
    lk: usize,
    weight_hull: Ivl,
    delta_o: [f64; 3],
    o_span: [f64; 3],
) -> Option<SmallPartials> {
    const MAX_DIM: usize = MAX_STACK_DEG + 1;
    let cols = q + 1;
    let mut av = [VZ; LEN];
    let mut wv = [IZ; LEN];

    if u_ivl.lo == u_ivl.hi && v_ivl.lo == v_ivl.hi && u_ivl.lo == um && v_ivl.lo == vm {
        for a in 0..=lk.min(p) {
            let fa = FALLING
                .get(a)
                .and_then(|r| r.get(a))
                .copied()
                .unwrap_or(0.0);
            for b in 0..=(lk - a).min(q) {
                let fb = FALLING
                    .get(b)
                    .and_then(|r| r.get(b))
                    .copied()
                    .unwrap_or(0.0);
                let scale = fa * fb;
                let hij = d.get(a * cols + b).copied().unwrap_or([IZ; 4]);
                let idx = ix(a, b);
                if let Some(aslot) = av.get_mut(idx) {
                    *aslot = V3 {
                        x: scale_exact_f64(hij[0], scale),
                        y: scale_exact_f64(hij[1], scale),
                        z: scale_exact_f64(hij[2], scale),
                    };
                }
                if let Some(wslot) = wv.get_mut(idx) {
                    *wslot = scale_exact_f64(hij[3], scale);
                }
            }
        }
    } else {
        let du = u_ivl - Ivl::from(um);
        let dv = v_ivl - Ivl::from(vm);
        let mut pu = [IZ; MAX_DIM];
        let mut pv = [IZ; MAX_DIM];
        pu[0] = Ivl::from(1.0);
        pv[0] = Ivl::from(1.0);
        for i in 1..=p {
            let prev = pu.get(i - 1).copied().unwrap_or(IZ);
            if let Some(slot) = pu.get_mut(i) {
                *slot = prev * du;
            }
        }
        for j in 1..=q {
            let prev = pv.get(j - 1).copied().unwrap_or(IZ);
            if let Some(slot) = pv.get_mut(j) {
                *slot = prev * dv;
            }
        }
        let b_max = q.min(lk);
        let a_max = p.min(lk);
        let mut pv_sc = [[IZ; MAX_DIM]; MAX_DIM];
        for b in 0..=b_max {
            for j in b..=q {
                let p_jb = pv.get(j - b).copied().unwrap_or(IZ);
                if !is_zero(p_jb) {
                    let f = FALLING
                        .get(j)
                        .and_then(|r| r.get(b))
                        .copied()
                        .unwrap_or(0.0);
                    if let Some(slot) = pv_sc.get_mut(b).and_then(|r| r.get_mut(j)) {
                        *slot = scale_exact_f64(p_jb, f);
                    }
                }
            }
        }
        let mut pu_sc = [[IZ; MAX_DIM]; MAX_DIM];
        for a in 0..=a_max {
            for i in a..=p {
                let p_ia = pu.get(i - a).copied().unwrap_or(IZ);
                if !is_zero(p_ia) {
                    let f = FALLING
                        .get(i)
                        .and_then(|r| r.get(a))
                        .copied()
                        .unwrap_or(0.0);
                    if let Some(slot) = pu_sc.get_mut(a).and_then(|r| r.get_mut(i)) {
                        *slot = scale_exact_f64(p_ia, f);
                    }
                }
            }
        }
        let t_cols = b_max + 1;
        let mut tmp = [[IZ; 4]; MAX_DIM * MAX_DIM];
        for i in 0..=p {
            let row = i * cols;
            for b in 0..=b_max {
                let mut h = [IZ; 4];
                for j in b..=q {
                    let c = pv_sc.get(b).and_then(|r| r.get(j)).copied().unwrap_or(IZ);
                    if is_zero(c) {
                        continue;
                    }
                    let dij = d.get(row + j).copied().unwrap_or([IZ; 4]);
                    for (he, &x) in h.iter_mut().zip(&dij) {
                        if !is_zero(x) {
                            *he = add_nz(*he, x * c);
                        }
                    }
                }
                if let Some(slot) = tmp.get_mut(i * t_cols + b) {
                    *slot = h;
                }
            }
        }
        for a in 0..=a_max {
            for b in 0..=(lk - a).min(q) {
                let mut h = [IZ; 4];
                for i in a..=p {
                    let c = pu_sc.get(a).and_then(|r| r.get(i)).copied().unwrap_or(IZ);
                    if is_zero(c) {
                        continue;
                    }
                    let tib = tmp.get(i * t_cols + b).copied().unwrap_or([IZ; 4]);
                    for (he, &x) in h.iter_mut().zip(&tib) {
                        if !is_zero(x) {
                            *he = add_nz(*he, x * c);
                        }
                    }
                }
                let idx = ix(a, b);
                if let Some(aslot) = av.get_mut(idx) {
                    *aslot = V3 {
                        x: h[0],
                        y: h[1],
                        z: h[2],
                    };
                }
                if let Some(wslot) = wv.get_mut(idx) {
                    *wslot = h[3];
                }
            }
        }
    }

    // Prove weights positive over the box (intersected with the span's control-weight convex
    // hull) before the rational quotient.
    let w_raw = wv[0];
    if w_raw.lo.is_nan() || w_raw.hi.is_nan() {
        return None;
    }
    let w00 = Ivl::new(w_raw.lo.max(weight_hull.lo), w_raw.hi.min(weight_hull.hi));
    if !(w00.lo > 0.0 && w00.lo <= w00.hi && w00.hi.is_finite()) {
        return None;
    }
    let inv_w00 = Ivl::checked(1.0 / w00.hi, 1.0 / w00.lo);

    // NURBS Book A4.4 rational quotient about `o_span + delta_o`.
    let mut out = SmallPartials::zero(lk);
    for a in 0..=lk {
        let i_max = a.min(p);
        for b in 0..=(lk - a) {
            let j_max = b.min(q);
            let mut v3 = if a <= p && b <= q {
                av.get(ix(a, b)).copied().unwrap_or(VZ)
            } else {
                VZ
            };
            for i in 0..=i_max {
                let ca = BINOM.get(a).and_then(|r| r.get(i)).copied().unwrap_or(0.0);
                for j in 0..=j_max {
                    if i == 0 && j == 0 {
                        continue;
                    }
                    let wij = wv.get(ix(i, j)).copied().unwrap_or(IZ);
                    if is_zero(wij) {
                        continue;
                    }
                    let cb = BINOM.get(b).and_then(|r| r.get(j)).copied().unwrap_or(0.0);
                    let c = scale_exact_f64(wij, ca * cb);
                    let pij = out.at(a - i, b - j);
                    if !is_zero(pij.x) || !c.is_finite() {
                        v3.x = sub_nz(v3.x, c * pij.x);
                    }
                    if !is_zero(pij.y) || !c.is_finite() {
                        v3.y = sub_nz(v3.y, c * pij.y);
                    }
                    if !is_zero(pij.z) || !c.is_finite() {
                        v3.z = sub_nz(v3.z, c * pij.z);
                    }
                }
            }
            out.set(
                a,
                b,
                V3 {
                    x: div_by_inv_pos(v3.x, inv_w00),
                    y: div_by_inv_pos(v3.y, inv_w00),
                    z: div_by_inv_pos(v3.z, inv_w00),
                },
            );
        }
    }

    let mut p00 = out.at(0, 0);
    p00.x = add_origin_shift(p00.x, delta_o[0], o_span[0]);
    p00.y = add_origin_shift(p00.y, delta_o[1], o_span[1]);
    p00.z = add_origin_shift(p00.z, delta_o[2], o_span[2]);
    out.set(0, 0, p00);
    Some(out)
}

/// Evaluates partial derivatives up to `lk` over `u_ivl x v_ivl` from shifted non-rational
/// Taylor coefficients `d[i][j]` at `(um, vm)`.
#[allow(clippy::too_many_arguments, clippy::indexing_slicing)]
fn eval_shifted_taylor(
    d: &[[Ivl; 3]],
    p: usize,
    q: usize,
    um: f64,
    vm: f64,
    u_ivl: Ivl,
    v_ivl: Ivl,
    lk: usize,
) -> SmallPartials {
    const MAX_DIM: usize = MAX_STACK_DEG + 1;
    let cols = q + 1;
    let mut av = [VZ; LEN];

    if u_ivl.lo == u_ivl.hi && v_ivl.lo == v_ivl.hi && u_ivl.lo == um && v_ivl.lo == vm {
        for a in 0..=lk.min(p) {
            let fa = FALLING[a][a];
            for b in 0..=(lk - a).min(q) {
                let scale = fa * FALLING[b][b];
                let hij = d.get(a * cols + b).copied().unwrap_or([IZ; 3]);
                if let Some(aslot) = av.get_mut(ix(a, b)) {
                    *aslot = V3 {
                        x: hij[0].mul_f64(scale),
                        y: hij[1].mul_f64(scale),
                        z: hij[2].mul_f64(scale),
                    };
                }
            }
        }
    } else {
        let du = u_ivl - Ivl::from(um);
        let dv = v_ivl - Ivl::from(vm);
        let mut pu = [IZ; MAX_DIM];
        let mut pv = [IZ; MAX_DIM];
        pu[0] = Ivl::from(1.0);
        pv[0] = Ivl::from(1.0);
        for i in 1..=p {
            pu[i] = pu[i - 1] * du;
        }
        for j in 1..=q {
            pv[j] = pv[j - 1] * dv;
        }
        let b_max = q.min(lk);
        let a_max = p.min(lk);
        let mut pv_sc = [[IZ; MAX_DIM]; MAX_DIM];
        for b in 0..=b_max {
            for j in b..=q {
                let p_jb = pv[j - b];
                pv_sc[b][j] = if is_zero(p_jb) {
                    IZ
                } else {
                    p_jb.mul_f64(FALLING[j][b])
                };
            }
        }
        let mut pu_sc = [[IZ; MAX_DIM]; MAX_DIM];
        for a in 0..=a_max {
            for i in a..=p {
                let p_ia = pu[i - a];
                pu_sc[a][i] = if is_zero(p_ia) {
                    IZ
                } else {
                    p_ia.mul_f64(FALLING[i][a])
                };
            }
        }
        let t_cols = b_max + 1;
        let mut tmp = [[IZ; 3]; MAX_DIM * MAX_DIM];
        for i in 0..=p {
            let row = i * cols;
            for b in 0..=b_max {
                let mut h = [IZ; 3];
                for j in b..=q {
                    let c = pv_sc[b][j];
                    if is_zero(c) {
                        continue;
                    }
                    let dij = d.get(row + j).copied().unwrap_or([IZ; 3]);
                    for (he, &x) in h.iter_mut().zip(&dij) {
                        if !is_zero(x) {
                            *he = add_nz(*he, x * c);
                        }
                    }
                }
                if let Some(slot) = tmp.get_mut(i * t_cols + b) {
                    *slot = h;
                }
            }
        }
        for a in 0..=a_max {
            for b in 0..=(lk - a).min(q) {
                let mut h = [IZ; 3];
                for i in a..=p {
                    let c = pu_sc[a][i];
                    if is_zero(c) {
                        continue;
                    }
                    let tib = tmp.get(i * t_cols + b).copied().unwrap_or([IZ; 3]);
                    for (he, &x) in h.iter_mut().zip(&tib) {
                        if !is_zero(x) {
                            *he = add_nz(*he, x * c);
                        }
                    }
                }
                if let Some(aslot) = av.get_mut(ix(a, b)) {
                    let [x, y, z] = h;
                    *aslot = V3 { x, y, z };
                }
            }
        }
    }

    SmallPartials { order: lk, p: av }
}

/// Fast scalar `(u, v)` evaluation on polynomial span `sp` (for non-certified root search and
/// level selection; never used for certified bounds).
fn curve_eval_f64(cn: &NurbsCurve, sp: usize, t: f64) -> Option<(f64, f64)> {
    let p = cn.p;
    if p > MAX_STACK_DEG {
        return None;
    }
    let (k0, k1) = (knot(&cn.u, sp as isize), knot(&cn.u, sp as isize + 1));
    if k0.partial_cmp(&k1) != Some(core::cmp::Ordering::Less) {
        return None;
    }
    if p == 1 {
        let i0 = 4 * (sp - 1);
        let i1 = 4 * sp;
        let (w0, w1) = (pw_at(&cn.pw, i0 + 3), pw_at(&cn.pw, i1 + 3));
        let s = (t - k0) / (k1 - k0);
        let r = 1.0 - s;
        let x = r * pw_at(&cn.pw, i0) + s * pw_at(&cn.pw, i1);
        let y = r * pw_at(&cn.pw, i0 + 1) + s * pw_at(&cn.pw, i1 + 1);
        let w = r * w0 + s * w1;
        return Some((x / w, y / w));
    }
    let mut nb = [0.0_f64; MAX_STACK_DEG + 1];
    ders_basis_into(&cn.u, sp, p, t, 0, &mut nb);
    let (mut x, mut y, mut w) = (0.0, 0.0, 0.0);
    for (j, &nj) in nb.iter().enumerate().take(p + 1) {
        let li = 4 * (sp + j - p);
        x += nj * pw_at(&cn.pw, li);
        y += nj * pw_at(&cn.pw, li + 1);
        w += nj * pw_at(&cn.pw, li + 3);
    }
    Some((x / w, y / w))
}

/// Fast small-buffer (`p <= 3`) first-order curve derivative enclosure over `[t0, t1]`
/// (`[C(box), C'(box)]`) and optional midpoint value `C(tc)`: avoids zeroing 81-entry basis
/// tables and 10-entry `V3` arrays on cubic and lower-degree pcurves.
#[allow(clippy::indexing_slicing)]
fn curve_derivs_span_lk1(
    cn: &NurbsCurve,
    sp: usize,
    t0: f64,
    t1: f64,
    need_mid: bool,
) -> Result<([V3<Ivl>; 2], V3<Ivl>)> {
    let p = cn.p;
    let (k0, k1) = (knot(&cn.u, sp as isize), knot(&cn.u, sp as isize + 1));
    if p > 3 || k0.partial_cmp(&k1) != Some(core::cmp::Ordering::Less) {
        let (b, m) = curve_derivs_span_pair(cn, sp, t0, t1, 1, need_mid.then_some(0))?;
        return Ok(([b[0], b[1]], m[0]));
    }
    let mut non_rat_2d = true;
    for j in 0..=p {
        let li = 4 * (sp + j - p);
        if pw_at(&cn.pw, li + 3) != 1.0 || pw_at(&cn.pw, li + 2) != 0.0 {
            non_rat_2d = false;
            break;
        }
    }
    if !non_rat_2d {
        let (b, m) = curve_derivs_span_pair(cn, sp, t0, t1, 1, need_mid.then_some(0))?;
        return Ok(([b[0], b[1]], m[0]));
    }
    let tc = 0.5 * (t0 + t1);
    if p == 1 {
        let i0 = 4 * (sp - 1);
        let i1 = 4 * sp;
        let inv_h = Ivl::from(1.0) / (Ivl::from(k1) - Ivl::from(k0));
        let u0 = Ivl::from(pw_at(&cn.pw, i0));
        let v0 = Ivl::from(pw_at(&cn.pw, i0 + 1));
        let du_span = Ivl::from(pw_at(&cn.pw, i1)) - u0;
        let dv_span = Ivl::from(pw_at(&cn.pw, i1 + 1)) - v0;
        let du_dt = du_span * inv_h;
        let dv_dt = dv_span * inv_h;
        let s_box = (Ivl::new(t0, t1) - Ivl::from(k0)) * inv_h;
        let b0 = V3 {
            x: u0 + s_box * du_span,
            y: v0 + s_box * dv_span,
            z: IZ,
        };
        let b1 = V3 {
            x: du_dt,
            y: dv_dt,
            z: IZ,
        };
        let m0 = if need_mid {
            let s_mid = (Ivl::from(tc) - Ivl::from(k0)) * inv_h;
            V3 {
                x: u0 + s_mid * du_span,
                y: v0 + s_mid * dv_span,
                z: IZ,
            }
        } else {
            VZ
        };
        return Ok(([b0, b1], m0));
    }
    let stride = p + 1;
    let mut nb = [IZ; 16];
    ders_basis_into(&cn.u, sp, p, Ivl::from(tc), p, &mut nb);
    let mut am = [[IZ; 2]; 4];
    for d in 0..=p {
        let (mut x, mut y) = (IZ, IZ);
        let row = d * stride;
        for j in 0..=p {
            let nj = nb[row + j];
            if is_zero(nj) {
                continue;
            }
            let li = 4 * (sp + j - p);
            x = add_nz(x, nj.mul_f64(pw_at(&cn.pw, li)));
            y = add_nz(y, nj.mul_f64(pw_at(&cn.pw, li + 1)));
        }
        am[d] = [x, y];
    }
    let m0 = V3 {
        x: am[0][0],
        y: am[0][1],
        z: IZ,
    };
    if t0 == t1 {
        let b1 = V3 {
            x: am[1][0],
            y: am[1][1],
            z: IZ,
        };
        return Ok(([m0, b1], m0));
    }
    let dt = Ivl::new(t0, t1) - Ivl::from(tc);
    let mut dt_pow = [IZ; 4];
    dt_pow[0] = Ivl::from(1.0);
    let mut pwr = Ivl::from(1.0);
    for k in 1..=p {
        pwr = pwr * dt;
        dt_pow[k] = pwr * inverse_factorial(k);
    }
    let (mut x0, mut y0) = (am[0][0], am[0][1]);
    for j in 1..=p {
        let c = dt_pow[j];
        if !is_zero(am[j][0]) {
            x0 = add_nz(x0, am[j][0] * c);
        }
        if !is_zero(am[j][1]) {
            y0 = add_nz(y0, am[j][1] * c);
        }
    }
    let (mut x1, mut y1) = (am[1][0], am[1][1]);
    for j in 2..=p {
        let c = dt_pow[j - 1];
        if !is_zero(am[j][0]) {
            x1 = add_nz(x1, am[j][0] * c);
        }
        if !is_zero(am[j][1]) {
            y1 = add_nz(y1, am[j][1] * c);
        }
    }
    Ok((
        [
            V3 {
                x: x0,
                y: y0,
                z: IZ,
            },
            V3 {
                x: x1,
                y: y1,
                z: IZ,
            },
        ],
        m0,
    ))
}

/// Fast stack-allocated curve derivative enclosure on one polynomial piece `sp` over `[t0, t1]`
/// (up to `ld_box`) and optionally at its midpoint `tc = 0.5 * (t0 + t1)` (up to `ld_mid`),
/// sharing the basis and homogeneous derivatives at `tc`.
#[allow(clippy::indexing_slicing)]
fn curve_derivs_span_pair(
    cn: &NurbsCurve,
    sp: usize,
    t0: f64,
    t1: f64,
    ld_box: usize,
    ld_mid: Option<usize>,
) -> Result<([V3<Ivl>; XORD + 1], [V3<Ivl>; XORD + 1])> {
    let p = cn.p;
    let mut out_box = [VZ; XORD + 1];
    let mut out_mid = [VZ; XORD + 1];
    let (k0, k1) = (knot(&cn.u, sp as isize), knot(&cn.u, sp as isize + 1));
    if p > MAX_STACK_DEG || ld_box > XORD || k0.partial_cmp(&k1) != Some(core::cmp::Ordering::Less)
    {
        let b = curve_derivs_over(cn, Ivl::new(t0, t1), ld_box, Some(sp))?;
        for (dst, &src) in out_box.iter_mut().zip(&b) {
            *dst = src;
        }
        if let Some(lm) = ld_mid {
            let m = curve_derivs_over(cn, Ivl::from(0.5 * (t0 + t1)), lm, Some(sp))?;
            for (dst, &src) in out_mid.iter_mut().zip(&m) {
                *dst = src;
            }
        }
        return Ok((out_box, out_mid));
    }

    // Check if the piece is non-rational 2D (all weights == 1.0 and z == 0.0).
    let mut non_rat_2d = true;
    for j in 0..=p {
        let li = 4 * (sp + j - p);
        if pw_at(&cn.pw, li + 3) != 1.0 || pw_at(&cn.pw, li + 2) != 0.0 {
            non_rat_2d = false;
            break;
        }
    }

    let tc = 0.5 * (t0 + t1);
    // Degree-1 non-rational 2D fast path: exact linear interpolation, no basis table.
    if p == 1 && non_rat_2d {
        let i0 = 4 * (sp - 1);
        let i1 = 4 * sp;
        let inv_h = Ivl::from(1.0) / (Ivl::from(k1) - Ivl::from(k0));
        let u0 = Ivl::from(pw_at(&cn.pw, i0));
        let v0 = Ivl::from(pw_at(&cn.pw, i0 + 1));
        let du_span = Ivl::from(pw_at(&cn.pw, i1)) - u0;
        let dv_span = Ivl::from(pw_at(&cn.pw, i1 + 1)) - v0;
        let du_dt = du_span * inv_h;
        let dv_dt = dv_span * inv_h;
        let s_box = (Ivl::new(t0, t1) - Ivl::from(k0)) * inv_h;
        out_box[0] = V3 {
            x: u0 + s_box * du_span,
            y: v0 + s_box * dv_span,
            z: IZ,
        };
        if ld_box >= 1 {
            out_box[1] = V3 {
                x: du_dt,
                y: dv_dt,
                z: IZ,
            };
        }
        if let Some(lm) = ld_mid {
            let s_mid = (Ivl::from(tc) - Ivl::from(k0)) * inv_h;
            out_mid[0] = V3 {
                x: u0 + s_mid * du_span,
                y: v0 + s_mid * dv_span,
                z: IZ,
            };
            if lm >= 1 {
                out_mid[1] = V3 {
                    x: du_dt,
                    y: dv_dt,
                    z: IZ,
                };
            }
        }
        return Ok((out_box, out_mid));
    }

    const MAX_DIM: usize = MAX_STACK_DEG + 1;
    let stride = p + 1;
    let mut nb = [IZ; MAX_DIM * MAX_DIM];
    ders_basis_into(&cn.u, sp, p, Ivl::from(tc), p, &mut nb);
    let mut am = [VZ; MAX_DIM];
    let mut wm = [IZ; MAX_DIM];
    if non_rat_2d {
        for d in 0..=p {
            let (mut x, mut y) = (IZ, IZ);
            let row = d * stride;
            for j in 0..=p {
                let nj = nb.get(row + j).copied().unwrap_or(IZ);
                if is_zero(nj) {
                    continue;
                }
                let li = 4 * (sp + j - p);
                x = add_nz(x, nj.mul_f64(pw_at(&cn.pw, li)));
                y = add_nz(y, nj.mul_f64(pw_at(&cn.pw, li + 1)));
            }
            am[d] = V3 { x, y, z: IZ };
        }
        if let Some(lm) = ld_mid {
            for d in 0..=lm.min(p) {
                out_mid[d] = am[d];
            }
        }
        if t0 == t1 {
            for d in 0..=ld_box.min(p) {
                out_box[d] = am[d];
            }
        } else {
            let dt = Ivl::new(t0, t1) - Ivl::from(tc);
            let mut dt_pow = [IZ; MAX_DIM];
            dt_pow[0] = Ivl::from(1.0);
            let mut pwr = Ivl::from(1.0);
            for k in 1..=p {
                pwr = pwr * dt;
                dt_pow[k] = pwr * inverse_factorial(k);
            }
            for d in 0..=ld_box.min(p) {
                let (mut x, mut y) = (IZ, IZ);
                for j in d..=p {
                    let c = dt_pow[j - d];
                    let aj = am[j];
                    if !is_zero(aj.x) {
                        x = add_nz(x, aj.x * c);
                    }
                    if !is_zero(aj.y) {
                        y = add_nz(y, aj.y * c);
                    }
                }
                out_box[d] = V3 { x, y, z: IZ };
            }
        }
        return Ok((out_box, out_mid));
    }

    // Rational curve (or non-zero z): share `nb`, `am`, `wm` between mid and box.
    for d in 0..=p {
        let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
        let row = d * stride;
        for j in 0..=p {
            let nj = nb.get(row + j).copied().unwrap_or(IZ);
            if is_zero(nj) {
                continue;
            }
            let li = 4 * (sp + j - p);
            x = add_nz(x, nj.mul_f64(pw_at(&cn.pw, li)));
            y = add_nz(y, nj.mul_f64(pw_at(&cn.pw, li + 1)));
            z = add_nz(z, nj.mul_f64(pw_at(&cn.pw, li + 2)));
            w = add_nz(w, nj.mul_f64(pw_at(&cn.pw, li + 3)));
        }
        am[d] = V3 { x, y, z };
        wm[d] = w;
    }

    let quotient = |av: &[V3<Ivl>], wv: &[Ivl], ld: usize, dst: &mut [V3<Ivl>; XORD + 1]| {
        let w0 = wv.first().copied().unwrap_or(IZ);
        for d in 0..=ld {
            let mut v = av.get(d).copied().unwrap_or(VZ);
            let mut c = 1.0_f64;
            for i in 1..=d {
                c = c * (d - i + 1) as f64 / i as f64;
                let wi = wv.get(i).copied().unwrap_or(IZ);
                if is_zero(wi) {
                    continue;
                }
                let ci = wi.mul_f64(c);
                let cdi = dst[d - i];
                v.x = v.x - ci * cdi.x;
                v.y = v.y - ci * cdi.y;
                v.z = v.z - ci * cdi.z;
            }
            dst[d] = V3 {
                x: v.x / w0,
                y: v.y / w0,
                z: v.z / w0,
            };
        }
    };

    if let Some(lm) = ld_mid {
        quotient(&am, &wm, lm, &mut out_mid);
    }
    if t0 == t1 {
        quotient(&am, &wm, ld_box, &mut out_box);
    } else {
        let dt = Ivl::new(t0, t1) - Ivl::from(tc);
        let mut dt_pow = [IZ; MAX_DIM];
        dt_pow[0] = Ivl::from(1.0);
        let mut pwr = Ivl::from(1.0);
        for k in 1..=p {
            pwr = pwr * dt;
            dt_pow[k] = pwr * inverse_factorial(k);
        }
        let mut av = [VZ; XORD + 1];
        let mut wv = [IZ; XORD + 1];
        for d in 0..=ld_box {
            let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
            for j in d..=p {
                let c = dt_pow[j - d];
                let aj = am[j];
                x = add_nz(x, aj.x * c);
                y = add_nz(y, aj.y * c);
                z = add_nz(z, aj.z * c);
                w = add_nz(w, wm[j] * c);
            }
            av[d] = V3 { x, y, z };
            wv[d] = w;
        }
        quotient(&av, &wv, ld_box, &mut out_box);
    }
    Ok((out_box, out_mid))
}

/// Composes a single scalar partial component `(da, db, comp)` using precomputed `dv_pow`
/// (reused across all partials of an integrand evaluation).
fn compose_component(
    p: &SmallPartials,
    (da, db): (usize, usize),
    comp: usize,
    du: &Bs,
    dv_pow: &[Bs; ORDER + 1],
    n: usize,
) -> Bs {
    let pick = |v: V3<Ivl>| match comp {
        0 => v.x,
        1 => v.y,
        _ => v.z,
    };
    let mut out = Bs::zero();
    let mut du_pow = Bs::constant(Ivl::from(1.0));
    for a in 0..=n {
        let fa = inverse_factorial(a);
        let mut inner = Bs::zero();
        for (b, q) in dv_pow.iter().enumerate().take(n - a + 1) {
            let c = pick(p.at(a + da, b + db));
            if !is_zero(c) {
                let f = fa * inverse_factorial(b);
                inner.add_scaled_in_place(q, c * f, n);
            }
        }
        if a == 0 {
            out = inner;
        } else {
            out.add_mul_in_place(&du_pow, &inner, n);
        }
        if a < n {
            du_pow = du_pow.mul(du, n);
        }
    }
    out
}

/// Precomputes `dv^0 ..= dv^n` on the stack for [`compose_component`].
#[allow(clippy::indexing_slicing)]
fn precompute_dv_pow(dv: &Bs, n: usize) -> [Bs; ORDER + 1] {
    let mut dv_pow = [Bs::zero(); ORDER + 1];
    dv_pow[0] = Bs::constant(Ivl::from(1.0));
    for b in 1..=n {
        dv_pow[b] = dv_pow[b - 1].mul(dv, n);
    }
    dv_pow
}

/// 1D polynomial product truncated at degree `n`.
#[allow(clippy::indexing_slicing)]
fn mul_1d(a: &[Ivl; XORD + 1], b: &[Ivl; XORD + 1], n: usize) -> [Ivl; XORD + 1] {
    let mut r = [IZ; XORD + 1];
    for i in 0..=n {
        let ai = a[i];
        if is_zero(ai) {
            continue;
        }
        for j in 0..=(n - i) {
            let bj = b[j];
            if !is_zero(bj) {
                r[i + j] = add_nz(r[i + j], ai * bj);
            }
        }
    }
    r
}

/// 1D composition `X(x) = sum P_ab / (a! b!) du(x)^a dv(x)^b` for `a + b <= n`, used by
/// [`Work::strip_cell_eval`] (where curves depend only on `x`, not `y`).
#[allow(clippy::indexing_slicing)]
fn compose_1d(
    p: &SmallPartials,
    du: &[Ivl; XORD + 1],
    dv: &[Ivl; XORD + 1],
    n: usize,
) -> [[Ivl; XORD + 1]; 3] {
    let mut out = [[IZ; XORD + 1]; 3];
    let p00 = p.at(0, 0);
    out[0][0] = p00.x;
    out[1][0] = p00.y;
    out[2][0] = p00.z;
    if n == 0 {
        return out;
    }
    if n == 1 {
        let p10 = p.at(1, 0);
        let p01 = p.at(0, 1);
        let (u1, v1) = (du[1], dv[1]);
        out[0][1] = add_nz(p10.x * u1, p01.x * v1);
        out[1][1] = add_nz(p10.y * u1, p01.y * v1);
        out[2][1] = add_nz(p10.z * u1, p01.z * v1);
        return out;
    }
    let mut dv_pow = [[IZ; XORD + 1]; ORDER + 1];
    dv_pow[0][0] = Ivl::from(1.0);
    for b in 1..=n {
        dv_pow[b] = mul_1d(&dv_pow[b - 1], dv, n);
    }
    let mut du_pow = [IZ; XORD + 1];
    du_pow[0] = Ivl::from(1.0);
    out = [[IZ; XORD + 1]; 3];
    for a in 0..=n {
        let fa = inverse_factorial(a);
        let mut inner = [[IZ; XORD + 1]; 3];
        for (b, q) in dv_pow.iter().enumerate().take(n - a + 1) {
            let f = fa * inverse_factorial(b);
            let pab = p.at(a, b);
            for (acc, c) in inner.iter_mut().zip([pab.x, pab.y, pab.z]) {
                if !is_zero(c) {
                    let cf = c * f;
                    for k in 0..=n {
                        if !is_zero(q[k]) {
                            acc[k] = add_nz(acc[k], q[k] * cf);
                        }
                    }
                }
            }
        }
        if a == 0 {
            out = inner;
        } else {
            for (oc, ic) in out.iter_mut().zip(&inner) {
                let prod = mul_1d(&du_pow, ic, n);
                for k in 0..=n {
                    oc[k] = add_nz(oc[k], prod[k]);
                }
            }
        }
        if a < n {
            du_pow = mul_1d(&du_pow, du, n);
        }
    }
    out
}

// ---- what is integrated ----------------------------------------------------------------

/// The quantity and the point its moments are about.
#[derive(Clone, Copy, Debug)]
struct Weight {
    quantity: Quantity,
    centre: [f64; 3],
    /// Coordinate axis along which the flux field points (`0`: x, `1`: y, `2`: z).
    /// Always `2` for area and higher moments; for pure volume (`(0, 0, 0)`), may be `0` or
    /// `1` when the body's bounding box is much shorter along that axis than along z, since
    /// `div ((x_k - c_k) e_k) = 1` for every axis `k`.
    axis: usize,
}

impl Weight {
    /// The factors of `Phi = X^a Y^b Z^(c+1) / (c+1)` (or `X_axis` for pure volume): each
    /// coordinate's power, and the divisor.
    fn powers(&self) -> ([u8; 3], u8) {
        match self.quantity {
            Quantity::Moment { x: 0, y: 0, z: 0 } => match self.axis {
                0 => ([1, 0, 0], 1),
                1 => ([0, 1, 0], 1),
                _ => ([0, 0, 1], 1),
            },
            Quantity::Moment { x, y, z } => ([x, y, z.saturating_add(1)], z.saturating_add(1)),
            Quantity::Area => ([0, 0, 1], 1),
        }
    }

    fn is_area(&self) -> bool {
        self.quantity == Quantity::Area
    }

    /// `Phi` of the centred coordinates `c`: the product of the factors in the order X, Y,
    /// Z (the volume's `Z` alone, unscaled), then divided by `c + 1` where that is not 1.
    fn phi(&self, c: [Ivl; 3]) -> Ivl {
        let (p, div) = self.powers();
        let mut out: Option<Ivl> = None;
        for (x, n) in c.into_iter().zip(p) {
            for _ in 0..n {
                out = Some(out.map_or(x, |o| o * x));
            }
        }
        let out = out.unwrap_or_else(|| Ivl::from(1.0));
        if div > 1 {
            out / Ivl::from(f64::from(div))
        } else {
            out
        }
    }

    /// [`Weight::phi`] of series (truncated at degree `n`).
    fn phi_series(&self, c: [&Bs; 3], n: usize) -> Bs {
        let (p, div) = self.powers();
        let mut out: Option<Bs> = None;
        for (x, k) in c.into_iter().zip(p) {
            for _ in 0..k {
                out = Some(out.map_or(*x, |o| o.mul(x, n)));
            }
        }
        let out = out.unwrap_or_else(|| Bs::constant(Ivl::from(1.0)));
        if div > 1 {
            out.scale_n(Ivl::from(1.0) / Ivl::from(f64::from(div)), n)
        } else {
            out
        }
    }

    /// The coordinates of a point less the centre, enclosed.
    fn centred(&self, s: V3<Ivl>) -> [Ivl; 3] {
        let [x0, y0, z0] = self.centre;
        [
            s.x - Ivl::from(x0),
            s.y - Ivl::from(y0),
            s.z - Ivl::from(z0),
        ]
    }

    /// The integrand `g` at partials `p` (order 1): `Phi(S) (S_u x S_v)_axis` of a moment,
    /// `|S_u x S_v|` of the area.
    fn density_small(&self, p: &SmallPartials) -> Ivl {
        self.density_v3(p.at(0, 0), p.at(1, 0), p.at(0, 1))
    }

    fn density_v3(&self, s: V3<Ivl>, su: V3<Ivl>, sv: V3<Ivl>) -> Ivl {
        if self.is_area() {
            let nx = su.y * sv.z - su.z * sv.y;
            let ny = su.z * sv.x - su.x * sv.z;
            let nz = su.x * sv.y - su.y * sv.x;
            (sq(nx) + sq(ny) + sq(nz)).sqrt()
        } else {
            let n_axis = match self.axis {
                0 => su.y * sv.z - su.z * sv.y,
                1 => su.z * sv.x - su.x * sv.z,
                _ => su.x * sv.y - su.y * sv.x,
            };
            self.phi(self.centred(s)) * n_axis
        }
    }
}

/// `x^2` over the interval `x`: from its least magnitude's square to its greatest's (a
/// product `x x` takes the ends apart, below 0 where `x` holds 0).
fn sq(x: Ivl) -> Ivl {
    if !x.is_finite() {
        return x * x;
    }
    let (lo, hi) = (Ivl::from(x.mig()), Ivl::from(x.mag()));
    Ivl::new((lo * lo).lo, (hi * hi).hi)
}

/// `sqrt(f)` as a series of degree `n`: `sqrt(f0)` for `n = 0` (of the non-negative part:
/// the root is of a sum of squares); else `sqrt(f0) sum binom(1/2, k) h^k`,
/// `h = (f - f0) / f0`, where `f0` is proved positive (`None` otherwise).
fn sqrt_series(f: &Bs, n: usize) -> Option<Bs> {
    let f0 = f.at(0, 0);
    if n == 0 {
        return (f0.hi >= 0.0).then(|| Bs::constant(f0.sqrt()));
    }
    if f0.lo.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) || !f0.is_finite() {
        return None;
    }
    let mut h = f
        .sub_n(&Bs::constant(f0), n)
        .scale_n(Ivl::from(1.0) / f0, n);
    h.set(0, 0, IZ);
    let mut sum = Bs::constant(Ivl::from(1.0));
    let mut hk = Bs::constant(Ivl::from(1.0));
    let mut c = Ivl::from(1.0);
    for k in 1..=n {
        // binom(1/2, k) = binom(1/2, k - 1) (1/2 - (k - 1)) / k
        c = c * (Ivl::from(0.5) - Ivl::from((k - 1) as f64)) / Ivl::from(k as f64);
        hk = hk.mul(&h, n);
        sum.add_scaled_in_place(&hk, c, n);
    }
    Some(sum.scale_n(f0.sqrt(), n))
}

// ---- the body's parts ------------------------------------------------------------------

/// A face's surface and the levels its trims are swept down to.
pub struct FaceGeo {
    /// The face.
    id: FaceId,
    /// The face's surface (a definition's net).
    pub cn: Nurbs,
    /// Unique ascending u knots of `cn` (for binary-searched knot-line crossing cuts).
    lines_u: Vec<f64>,
    /// The base `vb` (at most every trim's lowest v), then the surface's v knots above it
    /// and below the trims' highest v, ascending.
    levels: Vec<f64>,
    /// -1 where the face's material side is its upward face use's (`Same`), as the
    /// integrator signs it ([`super::integrator::properties::boundary_properties`]).
    sign: f64,
    /// Whether the control points of the face's trims lie on `cn`'s domain in u and in v:
    /// then every point of its trims, cells, closing segments and strips does in that
    /// parameter (a curve lies in the hull of its control points, its weights positive), and
    /// a box past the domain there by its roundings stands for no point past it
    /// ([`Work::definition_partials`]). A round needs it only along its s, where its rows end
    /// at the leader's ends; along its arc's t they read `A / W` past `[0, 1]` as the net's
    /// end spans read the net (a trim's end 1e-16 below `t = 0`).
    trims_on_domain: [bool; 2],
}

/// A pcurve piece of one face's loop, integrated from `t.0` to `t.1` along its parameter
/// and counted `dir` times (-1: the edge use runs against its curve).
struct Piece {
    face: usize,
    curve: usize,
    span: usize,
    dir: f64,
    hull_u: Ivl,
    hull_v: Ivl,
}

/// An edge's two boundary curves on its faces, over their common parameters.
struct StripGeo {
    /// `(face_idx, curve_idx)` for each side of the strip.
    sides: [(usize, usize); 2],
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    /// A sweep of piece `piece` over the v span from `levels[j]` (the whole span when
    /// `whole`, else up to the trim).
    Sweep { piece: usize, j: usize, whole: bool },
    /// The gap strip of strip `strip`, on the polynomial pieces `spans` of its curves.
    Strip { strip: usize, spans: [usize; 2] },
}

#[derive(Clone, Copy, Debug)]
struct Item {
    kind: Kind,
    t: (f64, f64),
    s: (f64, f64),
    depth: u32,
    /// The remainder degree it is evaluated at ([`FIRST_ORDER`], then [`ORDER`]).
    order: usize,
    /// Evaluated again at [`ORDER`] before it is cut (a starting cell).
    promote: bool,
    /// The order its halves are evaluated at once it is cut: [`ORDER`] where the full order
    /// narrowed it at least as much as a cut would, else [`FIRST_ORDER`] (a rational piece
    /// whose high derivatives' enclosures are wider than the cell's whole range).
    child_order: usize,
    /// An enclosure of this same cell's integral already proved (by its lower-order model),
    /// intersected with the one it is evaluated to: [`WHOLE`] for a new cell.
    prior: Ivl,
    /// A strip cell whose width is mostly a gap no cut removes ([`Work::strip_cell`]): kept
    /// as it is.
    settled: bool,
    /// A lower bound of the width of this cell's part of every enclosure summed from now on,
    /// however it is cut ([`Work::strip_cell`]; 0 for a sweep cell, whose enclosure narrows
    /// toward a point).
    least: f64,
    enc: Ivl,
    split_t: bool,
}

/// A face's loops as the integrator walks them: each edge use's edge, pcurve and direction.
type Loops = Vec<Vec<(EdgeId, NurbsCurve, f64)>>;

/// A round read by its definition not enclosed over a point's box (a trim's end, a strip's).
const DEFINITION_AT_A_POINT: &str = "a definition not enclosed over a point's box";
/// A round read by its definition not enclosed along a loop's closing segment.
const DEFINITION_ALONG_A_SEGMENT: &str = "a definition not enclosed along a closing segment";
/// A round read by its definition not enclosed along a trim, up to its base.
const DEFINITION_ALONG_A_TRIM: &str = "a definition not enclosed along a trim";
/// The refusals of a round read by its definition where a point or a trim must be proved:
/// [`by_definitions`] reads the round on its net instead.
pub const DEFINITION_REFUSALS: [&str; 3] = [
    DEFINITION_AT_A_POINT,
    DEFINITION_ALONG_A_SEGMENT,
    DEFINITION_ALONG_A_TRIM,
];

/// Which faces an enclosure reads on their nets.
#[derive(Clone, Copy, Debug)]
enum Nets<'f> {
    /// Every face, as stored: the sign's first reading ([`volume_sign`]).
    Every,
    /// Every face but a round read by its definition ([`Work::defs`]), and those listed,
    /// whose definitions were refused ([`by_definitions`]).
    Besides(&'f [FaceId]),
}

impl Nets<'_> {
    /// Whether face `f` may be read by its definition.
    fn by_definition(self, f: FaceId) -> bool {
        match self {
            Self::Every => false,
            Self::Besides(listed) => !listed.contains(&f),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
std::thread_local! {
    /// Whether a round read by its definition is refused at every point's box: a test's way
    /// to a round whose definition is not enclosed at a trim's end ([`refusing_point_reads`]).
    static REFUSE_POINT_READS: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// Runs `f` with every round read by its definition refused at its trims' ends (a point's
/// box) on this thread, as where its definition is not enclosed there: a test's way to
/// [`by_definitions`]'s reading on the net, which no body the tests build reaches otherwise.
#[cfg(any(test, feature = "test-support"))]
pub fn refusing_point_reads<T>(f: impl FnOnce() -> T) -> T {
    REFUSE_POINT_READS.with(|r| r.set(true));
    let out = f();
    REFUSE_POINT_READS.with(|r| r.set(false));
    out
}

/// Whether [`refusing_point_reads`] runs on this thread.
fn point_reads_refused() -> bool {
    #[cfg(any(test, feature = "test-support"))]
    {
        REFUSE_POINT_READS.with(core::cell::Cell::get)
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        false
    }
}

struct DefinitionRows<'a> {
    rows: core::cell::RefCell<RowFace<'a>>,
    max_order: usize,
}

/// The enclosure under construction.
pub struct Work<'a> {
    k: &'a Kernel,
    z0: f64,
    /// What is integrated.
    weight: Weight,
    /// The faces' surfaces and trim levels.
    pub faces: Vec<FaceGeo>,
    /// By face, the definition it is read by where its net stands for one the enclosure
    /// encloses (a round between NURBS faces, [`section_enclosable`], whose
    /// map takes its net onto its leader's knots, [`on_the_leader`]): the
    /// cells, strips and gaps then take their partials from it, not from the net.
    defs: Vec<Option<DefinitionRows<'a>>>,
    /// Whether a face is a round between NURBS faces
    /// ([`section_enclosable`]), which a reading by definitions may read on its definition.
    enclosable: bool,
    /// Where a face read by its definition is refused (not enclosed over a point's or a
    /// trim's box), the face, for [`by_definitions`] to read it on its net.
    refused: Option<&'a core::cell::Cell<Option<FaceId>>>,
    /// Owned pcurves and closing/run segments, indexed by [`Piece::curve`] and [`StripGeo::sides`].
    curves: Vec<NurbsCurve>,
    pieces: Vec<Piece>,
    strips: Vec<StripGeo>,
    /// Per-span cached surface polynomials keyed by `(face_idx, ku, kv)`.
    span_cache: core::cell::RefCell<HashMap<(usize, usize, usize), Option<SpanPoly>>>,
    items: Vec<Item>,
    alive: Vec<bool>,
    heap: BinaryHeap<(u64, Reverse<usize>)>,
    /// The caps' and the loops' rounding terms, `[-w, w]`.
    fixed: Ivl,
    /// The refinement cells past which it is no longer refined ([`CELL_BUDGET`]).
    budget: usize,
    /// The most cells, starting cells and refinement together, it may evaluate
    /// ([`volume_sign_within_cells`]; `usize::MAX`: no bound beyond [`Work::budget`]).
    cap: usize,
    counts: EnclosureCounts,
}

/// The polynomial pieces of a curve: `(span, start, end)` for every non-empty knot span.
fn curve_spans(cn: &NurbsCurve) -> Vec<(usize, f64, f64)> {
    let mut out = Vec::new();
    for k in cn.p..cn.n {
        let (a, b) = (knot(&cn.u, k as isize), knot(&cn.u, k as isize + 1));
        if a < b {
            out.push((k, a, b));
        }
    }
    out
}

/// The control points' range in u and v of the curve's polynomial piece `span` (where the
/// piece lies: its weights are positive).
fn piece_hull(cn: &NurbsCurve, span: usize) -> (Ivl, Ivl) {
    let mut u = Ivl::new(f64::INFINITY, f64::NEG_INFINITY);
    let mut v = u;
    for i in (span + 1).saturating_sub(cn.p + 1)..=span {
        let at = |c: usize| cn.pw.get(4 * i + c).copied().unwrap_or(f64::NAN);
        let w = at(3);
        // a point x w / w, widened by its rounding where the weight is not 1
        let point = |x: f64| {
            if w == 1.0 {
                Ivl::from(x)
            } else {
                Ivl::from(x) / Ivl::from(w)
            }
        };
        let (p, q) = (point(at(0)), point(at(1)));
        u = u.hull(p);
        v = v.hull(q);
    }
    (u, v)
}

/// Whether `u` is constant on the curve's polynomial piece `span`, exactly: the control points
/// that define it have one weight `w` and one `u w`, so on it `u = (u w) / w` everywhere (the
/// basis functions sum to 1). Such a piece (a seam's trim, a closing segment along v) has
/// `u' = 0`, and each of its cells' integrand carries the factor `u'(t)`: its flux is exactly 0.
fn constant_u(cn: &NurbsCurve, span: usize) -> bool {
    let point = |i: usize| {
        let at = |c: usize| cn.pw.get(4 * i + c).map(|x| x.to_bits());
        (at(0), at(3))
    };
    let first = point((span + 1).saturating_sub(cn.p + 1));
    first.0.is_some()
        && first.1.is_some()
        && ((span + 1).saturating_sub(cn.p + 1)..=span).all(|i| point(i) == first)
}

/// Whether `v` is identically `level` on the curve's polynomial piece `span`, exactly: every
/// control point defining it has weight `1.0` and `v == level`, so `b(t) = v(t) - level = 0`
/// everywhere (the basis functions sum to 1), and its non-whole sweep cell carries `b = 0`.
fn constant_v_at(cn: &NurbsCurve, span: usize, level: f64) -> bool {
    let start = (span + 1).saturating_sub(cn.p + 1);
    (start..=span).all(|i| {
        cn.pw.get(4 * i + 1).is_some_and(|&v| v == level)
            && cn.pw.get(4 * i + 3).is_some_and(|&w| w == 1.0)
    })
}

/// Strictly ascending unique knot values extracted from a non-decreasing knot vector.
fn sorted_unique_knots(knots: &[f64]) -> Vec<f64> {
    let mut out = Vec::new();
    for &x in knots {
        if out.last() != Some(&x) {
            out.push(x);
        }
    }
    out
}

/// Tightens a curve's `(u, v)` parameter box over `tt` via the Mean Value Theorem when a
/// coordinate's first derivative over `tt` does not change sign: a monotone coordinate lies
/// between its point enclosures at `tt.lo` and `tt.hi`, removing the Taylor evaluation's
/// `O(h^2)` wrapping that can otherwise push the box across a surface knot line.
fn tighten_monotone(
    cn: &NurbsCurve,
    sp: usize,
    tt: Ivl,
    du_slope: Ivl,
    dv_slope: Ivl,
    u: Ivl,
    v: Ivl,
) -> Result<(Ivl, Ivl)> {
    if tt.lo.partial_cmp(&tt.hi) != Some(core::cmp::Ordering::Less) {
        return Ok((u, v));
    }
    let mono_u = du_slope.lo >= 0.0 || du_slope.hi <= 0.0;
    let mono_v = dv_slope.lo >= 0.0 || dv_slope.hi <= 0.0;
    if !mono_u && !mono_v {
        return Ok((u, v));
    }
    let ([a, _], _) = curve_derivs_span_lk1(cn, sp, tt.lo, tt.lo, false)?;
    let ([b, _], _) = curve_derivs_span_lk1(cn, sp, tt.hi, tt.hi, false)?;
    let clamp = |cur: Ivl, ea: Ivl, eb: Ivl| {
        let h = ea.hull(eb);
        let lo = cur.lo.max(h.lo);
        let hi = cur.hi.min(h.hi);
        if lo <= hi {
            Ivl::new(lo, hi)
        } else {
            cur
        }
    };
    let u = if mono_u { clamp(u, a.x, b.x) } else { u };
    let v = if mono_v { clamp(v, a.y, b.y) } else { v };
    Ok((u, v))
}

/// The closed parameter range of span `k` of `knots` (degree `p`, `n` control points), the
/// end spans continued without end.
fn span_range(knots: &[f64], p: usize, n: usize, k: usize) -> (f64, f64) {
    let lo = if k <= p {
        f64::NEG_INFINITY
    } else {
        knot(knots, k as isize)
    };
    let hi = if k + 1 >= n {
        f64::INFINITY
    } else {
        knot(knots, k as isize + 1)
    };
    (lo, hi)
}

/// The surface's piece `(ku, kv)` whose closed span holds the box, if one does.
fn piece_of(cn: &Nurbs, u: Ivl, v: Ivl) -> Option<(usize, usize)> {
    let ku = span(&cn.u, cn.p, cn.nu, u.mid());
    let kv = span(&cn.v, cn.q, cn.nv, v.mid());
    let (ua, ub) = span_range(&cn.u, cn.p, cn.nu, ku);
    let (va, vb) = span_range(&cn.v, cn.q, cn.nv, kv);
    let inside = u.lo >= ua && u.hi <= ub && v.lo >= va && v.hi <= vb;
    inside.then_some((ku, kv))
}

/// Whether an interior knot of `degree + 1` or more repeats (where the surface may not be
/// continuous) lies in `x`, its ends included.
fn breaks_within(knots: &[f64], degree: usize, x: Ivl) -> bool {
    let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
        return false;
    };
    knots.chunk_by(|a, b| a == b).any(|run| {
        run.len() > degree
            && run
                .first()
                .is_some_and(|&k| first < k && k < last && x.lo <= k && k <= x.hi)
    })
}

/// The partials of piece `(ku, kv)` over the box ([`nurbs_partials_within_span_centred`]:
/// the quotient taken about the box's middle point, not the origin, so on a rational face
/// far from the origin they are of the box's size), or `None` where its weights are not
/// proved positive over it (its one failure: a box too large for the interval evaluation,
/// which a smaller one proves; a cell answers it by refining).
pub fn piece_partials(
    cn: &Nurbs,
    (ku, kv): (usize, usize),
    u: Ivl,
    v: Ivl,
    lk: usize,
) -> Option<Partials<Ivl>> {
    nurbs_partials_within_span_centred(cn, ku, kv, u.lo, u.hi, v.lo, v.hi, lk).ok()
}

/// The surface's partials up to order `lk` at every point of the box, from every piece it
/// meets, hulled; `None` where a piece's weights are not proved positive over it
/// ([`piece_partials`]).
pub fn partials_over(cn: &Nurbs, u: Ivl, v: Ivl, lk: usize) -> Result<Option<Partials<Ivl>>> {
    let bad = || SolidError::Unsupported {
        operation: OP,
        reason: "a parameter box that is not finite",
    };
    if !(u.lo.is_finite() && u.hi.is_finite() && v.lo.is_finite() && v.hi.is_finite()) {
        return Err(bad());
    }
    let (ku0, ku1) = (
        span(&cn.u, cn.p, cn.nu, u.lo),
        span(&cn.u, cn.p, cn.nu, u.hi),
    );
    let (kv0, kv1) = (
        span(&cn.v, cn.q, cn.nv, v.lo),
        span(&cn.v, cn.q, cn.nv, v.hi),
    );
    let mut out: Option<Partials<Ivl>> = None;
    for ku in ku0..=ku1 {
        let (ua, ub) = span_range(&cn.u, cn.p, cn.nu, ku);
        let (a0, a1) = (u.lo.max(ua), u.hi.min(ub));
        if a0
            .partial_cmp(&a1)
            .is_none_or(|o| o == core::cmp::Ordering::Greater)
            || (ku > cn.p
                && ku + 1 < cn.nu
                && ua.partial_cmp(&ub) != Some(core::cmp::Ordering::Less))
        {
            continue;
        }
        for kv in kv0..=kv1 {
            let (va, vb) = span_range(&cn.v, cn.q, cn.nv, kv);
            let (b0, b1) = (v.lo.max(va), v.hi.min(vb));
            if b0
                .partial_cmp(&b1)
                .is_none_or(|o| o == core::cmp::Ordering::Greater)
                || (kv > cn.q
                    && kv + 1 < cn.nv
                    && va.partial_cmp(&vb) != Some(core::cmp::Ordering::Less))
            {
                continue;
            }
            let Some(p) = piece_partials(cn, (ku, kv), Ivl::new(a0, a1), Ivl::new(b0, b1), lk)
            else {
                return Ok(None);
            };
            out = Some(match out {
                None => p,
                Some(h) => partials_hull(h, &p, lk),
            });
        }
    }
    out.map(Some).ok_or_else(bad)
}

/// [`partials_over`] where a point's box must be proved: the box is a point's enclosure,
/// within a few roundings of it.
fn partials_at(cn: &Nurbs, u: Ivl, v: Ivl, lk: usize) -> Result<Partials<Ivl>> {
    partials_over(cn, u, v, lk)?.ok_or(SolidError::Unsupported {
        operation: OP,
        reason: "a surface whose weights are not proved positive at a point",
    })
}

/// The largest magnitude of a vector enclosure's length, bounded by its components' sum.
fn mag3(v: [Ivl; 3]) -> f64 {
    v.iter()
        .fold(Ivl::from(0.0), |sum, c| sum + Ivl::from(c.mag()))
        .hi
}

/// `hi - lo` of an interval, rounded up: a bound on its width.
fn width(x: Ivl) -> f64 {
    (Ivl::from(x.hi) - Ivl::from(x.lo)).hi
}

/// `int |x|^i` over `[xl, xh]` (`xl <= 0 <= xh`), enclosed: also `int x^i` for even `i`.
fn abs_moment(xl: Ivl, xh: Ivl, i: usize) -> Ivl {
    let mut a = Ivl::from(1.0);
    let mut b = Ivl::from(1.0);
    let nl = Ivl::from(0.0) - xl;
    for _ in 0..=i {
        a = a * xh;
        b = b * nl;
    }
    (a + b) / Ivl::from((i + 1) as f64)
}

/// `int x^i` over `[xl, xh]`, enclosed.
fn moment(xl: Ivl, xh: Ivl, i: usize) -> Ivl {
    let mut a = Ivl::from(1.0);
    let mut b = Ivl::from(1.0);
    for _ in 0..=i {
        a = a * xh;
        b = b * xl;
    }
    (a - b) / Ivl::from((i + 1) as f64)
}

/// The series of a curve's parameter `c` (0: u, 1: v) about a point (`over` false, the
/// coefficients at `t`) or every point of `t` (`over` true), from its derivatives, without
/// its constant term (returned apart).
#[cfg(test)]
fn curve_series(d: &[V3<Ivl>], c: usize, n: usize) -> (Ivl, Bs) {
    let pick = |v: &V3<Ivl>| if c == 0 { v.x } else { v.y };
    let mut s = Bs::zero();
    for kk in 1..=n {
        if let Some(v) = d.get(kk) {
            s.set(kk, 0, pick(v) * inverse_factorial(kk));
        }
    }
    (d.first().map_or(Ivl::whole(), pick), s)
}

impl<'a> Work<'a> {
    /// The enclosure of `b`'s volume (the moment of order zero), its rounds read by their
    /// definitions where they can be ([`Work::defs`]).
    pub fn new(k: &'a Kernel, b: &'a mut Brep) -> Result<Self> {
        Self::over_within(
            k,
            b,
            Quantity::Moment { x: 0, y: 0, z: 0 },
            None,
            usize::MAX,
            Nets::Besides(&[]),
            None,
        )
    }

    /// The work for `quantity` over every face of `b`, or over `only` (an area's faces;
    /// the caller checks the quantity is an area), evaluating at most `cap` cells: refused
    /// ([`SolidError::Unsupported`]) once its starting cells pass `cap`, and its refinement
    /// budget cut to the cells left. `nets` says which faces are read on their nets, and
    /// `refused` takes a face whose definition is refused ([`Work::refused`]).
    fn over_within(
        k: &'a Kernel,
        b: &'a mut Brep,
        quantity: Quantity,
        only: Option<&[FaceId]>,
        cap: usize,
        nets: Nets<'_>,
        refused: Option<&'a core::cell::Cell<Option<FaceId>>>,
    ) -> Result<Self> {
        let bbox = qbrep::calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;
        let mid = bbox.mid();
        let z0 = mid.z;
        let size = bbox.size();
        // For pure volume, any coordinate axis `k` gives `div ((x_k - c_k) e_k) = 1`. When the
        // body is elongated along z (such as a long lead screw or shaft), integrating the flux
        // along a much shorter transverse axis avoids catastrophic cancellation and shrinks
        // strip and cap bounds proportionally.
        let axis = if quantity == (Quantity::Moment { x: 0, y: 0, z: 0 })
            && size.x.is_finite()
            && size.y.is_finite()
            && size.z.is_finite()
        {
            let (sx, sy, sz) = (size.x.abs(), size.y.abs(), size.z.abs());
            if sx.min(sy) < 0.5 * sz {
                usize::from(sy < sx)
            } else {
                2
            }
        } else {
            2
        };
        let weight = Weight {
            quantity,
            centre: [mid.x, mid.y, mid.z],
            axis,
        };
        let mut w = Self {
            k,
            z0,
            weight,
            faces: Vec::new(),
            defs: Vec::new(),
            enclosable: false,
            refused,
            curves: Vec::new(),
            pieces: Vec::new(),
            strips: Vec::new(),
            span_cache: core::cell::RefCell::new(HashMap::new()),
            items: Vec::new(),
            alive: Vec::new(),
            heap: BinaryHeap::new(),
            fixed: IZ,
            budget: CELL_BUDGET,
            cap,
            counts: EnclosureCounts::default(),
        };
        let mut sides: BTreeMap<EdgeId, Vec<(usize, usize, bool)>> = BTreeMap::new();
        // the closing pieces' and rounding gaps' lengths in 3D, and the greatest distance
        // of each coordinate from the centre's near them
        let mut open_length = Ivl::from(0.0);
        let mut zcap = [0.0_f64; 3];
        let faces = match only {
            Some(only) => only.to_vec(),
            None => crate::topology::brep::p1::faces(b, None)?,
        };
        // every face's surface and loops first, while the body is borrowed to read its
        // pcurves; then the definitions, which borrow its surfaces; then the cells
        let mut loops = Vec::new();
        for f in faces {
            k.check_cancelled(OP)?;
            loops.push(w.gather_face(k, &mut *b, f, nets.by_definition(f))?);
        }
        let b: &'a Brep = b;
        w.defs = w
            .faces
            .iter()
            .map(|fg| match face2::surface(b, fg.id)? {
                Some(s) if nets.by_definition(fg.id) && section_enclosable(s) => {
                    let d = gn_section_face_of(k, s)?;
                    let [on_u, on_v] = fg.trims_on_domain;
                    let along_s = if d.swapped { on_v } else { on_u };
                    let read = along_s && on_the_leader(&d, &fg.cn) && feet_on_supports(&d);
                    Ok(read.then(|| {
                        let rows = RowFace::new(d);
                        DefinitionRows {
                            max_order: rows.max_partials_order(),
                            rows: core::cell::RefCell::new(rows),
                        }
                    }))
                }
                _ => Ok(None),
            })
            .collect::<Result<_>>()?;
        for (face, lps) in loops.into_iter().enumerate() {
            w.add_loops(face, lps, &mut sides, &mut open_length, &mut zcap)?;
        }
        if w.weight.is_area() {
            // an area is the faces' alone: no strips or caps close a surface, but a flat
            // face's edges are where it ends, and its trims run beside them
            for face in &w.faces {
                match flat_edges::area_gap(k, b, face.id, &face.cn)? {
                    Some(gap) => w.fixed = w.fixed + Ivl::new(-gap, gap),
                    None => w.counts.over_trims += 1,
                }
            }
            w.budget = w.refinement_budget();
            return Ok(w);
        }
        // each edge's face sides in pairs of opposite sense along it, a strip for each pair
        // (two sides at a manifold edge; four where solids touch along it)
        for (_, s) in sides {
            let (forward, backward): (Vec<_>, Vec<_>) = s.into_iter().partition(|x| x.2);
            if forward.len() != backward.len() || forward.is_empty() {
                return Err(SolidError::invalid_input(
                    OP,
                    "an edge whose face sides do not pair in opposite senses",
                ));
            }
            for (a, c) in forward.into_iter().zip(backward) {
                w.add_strip((a.0, a.1), (c.0, c.1), &mut open_length, &mut zcap)?;
            }
        }
        // the caps: closed curves of total length L, each within L of the points near it
        // (each coordinate within its greatest distance plus L of the centre's: `|Phi|` at
        // most its magnitude over that box; the volume's `|x_axis - c_axis| + L`)
        let l = open_length.hi;
        let reach = zcap.map(|c| {
            let r = (Ivl::from(c) + Ivl::from(l)).hi;
            Ivl::new(-r, r)
        });
        let phi = w.weight.phi(reach).mag();
        let cap = Ivl::from(phi) * Ivl::from(l) * Ivl::from(l) / Ivl::from(4.0);
        w.fixed = w.fixed + Ivl::new(-cap.hi, cap.hi);
        w.budget = w.refinement_budget();
        Ok(w)
    }

    /// The refinement budget for the starting cells evaluated ([`default_refinement_budget`]),
    /// cut to the cells [`Work::cap`] leaves.
    fn refinement_budget(&self) -> usize {
        default_refinement_budget(self.counts.cells).min(self.cap.saturating_sub(self.counts.cells))
    }

    /// Face `f`'s surface and levels (a [`FaceGeo`]), and its loops as the integrator walks
    /// them, for [`Work::add_loops`]; cut about its leader's knots too where it is a round
    /// read `by_definition` ([`leader_cuts`]).
    fn gather_face(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        f: FaceId,
        by_definition: bool,
    ) -> Result<Loops> {
        use crate::topology::edgeuse::p1 as eu1;
        // the caller's body: its links are public, and `enclose_volume` does not validate it
        let up = crate::topology::face::p2::upward_faceuse(b, f)?
            .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceWithoutFaceuse))?;
        let mate = b
            .faceuse(up)?
            .mate
            .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceuseWithoutMate))?;
        let material = |fu| -> Result<bool> {
            match eu1::faceuse_region(b, fu)? {
                Some(r) => region_material(b, r),
                None => Ok(false),
            }
        };
        let (mu, mm) = (material(up)?, material(mate)?);
        // a sheet's face (void on both sides) has an area but bounds no material: its
        // area is measured from its upward use (the integrand `|S_u x S_v|`, with the
        // loops walked as that use's orientation gives, is positive either way)
        let sheet_area = self.weight.is_area() && !mu && !mm;
        if mu == mm && !sheet_area {
            return Err(SolidError::invalid_input(
                OP,
                "a face whose sides are not one material region and one void",
            ));
        }
        let fu = if mu || sheet_area { up } else { mate };
        let sign = if b.faceuse(fu)?.orientation == OrientType::Same {
            -1.0
        } else {
            1.0
        };
        let surface = b
            .face(f)?
            .surface
            .as_ref()
            .ok_or_else(|| SolidError::mass(OP, MassFailure::FaceWithoutSurface))?;
        let cn = match as_b_spline(k, surface)? {
            Some(bs) => Nurbs::of(&bs)?,
            None => {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "a surface with no NURBS form",
                })
            }
        };
        // (only on a round read by its rows, [`on_the_leader`])
        let enclosable = section_enclosable(surface);
        self.enclosable |= enclosable;
        let def = if by_definition && enclosable {
            Some(gn_section_face_of(k, surface)?)
        } else {
            None
        };
        let cuts = match def {
            Some(d) if on_the_leader(&d, &cn) && feet_on_supports(&d) => leader_cuts(&d),
            _ => (false, Vec::new()),
        };
        // the loops in the order and direction the integrator walks them
        // (`create_oriented_trim_boundary`): the upward use's loops, each edge use's
        // pcurve forward where it is `Same`, backward where `Opposite`
        let mut loops: Loops = Vec::new();
        for lu in eu1::faceuse_loopuses(b, up, false, None)? {
            if crate::topology::loopuse::is_vertex_loopuse(b, lu)? {
                continue;
            }
            let mut lp = Vec::new();
            for eu in eu1::loopuse_edgeuses(b, lu)? {
                let dir = if eu1::orientation(b, eu)? == OrientType::Same {
                    1.0
                } else {
                    -1.0
                };
                let e = b
                    .edgeuse(eu)?
                    .edge
                    .ok_or_else(|| SolidError::mass(OP, MassFailure::EdgeuseWithoutEdge))?;
                lp.push((e, pcurve(k, b, eu)?, dir));
            }
            loops.push(lp);
        }
        // the levels: the base below every trim, then the v knots between
        let (mut ulo, mut uhi) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut vlo, mut vhi) = (f64::INFINITY, f64::NEG_INFINITY);
        for (_, c, _) in loops.iter().flatten() {
            for (s, _, _) in curve_spans(c) {
                let (u, v) = piece_hull(c, s);
                ulo = ulo.min(u.lo);
                uhi = uhi.max(u.hi);
                vlo = vlo.min(v.lo);
                vhi = vhi.max(v.hi);
            }
        }
        let trims_on_domain = [
            ulo >= knot(&cn.u, cn.p as isize) && uhi <= knot(&cn.u, cn.nu as isize),
            vlo >= knot(&cn.v, cn.q as isize) && vhi <= knot(&cn.v, cn.nv as isize),
        ];
        if vlo
            .partial_cmp(&vhi)
            .is_none_or(|o| o == core::cmp::Ordering::Greater)
        {
            // a face with no trim loops is its whole surface (a closed one), which the
            // sweep down to a base does not cover
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "a face without trim loops",
            });
        }
        // a round read by its definition is cut about its leader's knots as well, where it
        // is not smooth ([`leader_cuts`]); one whose trims leave its net's domain along s is
        // read on its net ([`FaceGeo::trims_on_domain`])
        let [on_u, on_v] = trims_on_domain;
        let along_s = if cuts.0 { on_v } else { on_u };
        let (cuts_v, cuts) = if along_s { cuts } else { (false, Vec::new()) };
        let mut levels = vec![vlo];
        let mut lines_v: Vec<f64> = cn.v.clone();
        if cuts_v {
            lines_v.extend(&cuts);
            lines_v.sort_by(f64::total_cmp);
        }
        for &x in &lines_v {
            if x > vlo && x < vhi && levels.last().is_some_and(|&l| x > l) {
                levels.push(x);
            }
        }
        let mut lines_u = sorted_unique_knots(&cn.u);
        if !cuts_v && !cuts.is_empty() {
            lines_u.extend(&cuts);
            lines_u.sort_by(f64::total_cmp);
            lines_u.dedup();
        }
        self.faces.push(FaceGeo {
            id: f,
            cn,
            lines_u,
            levels,
            sign,
            trims_on_domain,
        });
        Ok(loops)
    }

    /// The cells of face `face`'s loops, their closing segments and rounding gaps, and their
    /// edges' sides for the strips.
    fn add_loops(
        &mut self,
        face: usize,
        loops: Loops,
        sides: &mut BTreeMap<EdgeId, Vec<(usize, usize, bool)>>,
        open_length: &mut Ivl,
        zcap: &mut [f64; 3],
    ) -> Result<()> {
        let sign = self.faces.get(face).ok_or_else(|| defect(NO_ENTRY))?.sign;
        for lp in loops {
            // each curve's start and end point (as walked), enclosed
            let mut ends = Vec::new();
            for (_, c, dir) in &lp {
                let (t0, t1) = (knot(&c.u, c.p as isize), knot(&c.u, c.n as isize));
                let (a, z) = if *dir > 0.0 { (t0, t1) } else { (t1, t0) };
                let pa = curve_derivs_over(c, Ivl::from(a), 0, None)?;
                let pz = curve_derivs_over(c, Ivl::from(z), 0, None)?;
                let first = |d: &[V3<Ivl>]| d.first().copied().ok_or_else(|| defect(NO_DERIVATIVE));
                ends.push((first(&pa)?, first(&pz)?));
            }
            let count = lp.len();
            for (i, (e, c, dir)) in lp.into_iter().enumerate() {
                // the segment from the previous curve's end to this one's start
                let before = if i == 0 {
                    count.saturating_sub(1)
                } else {
                    i - 1
                };
                let prev = ends.get(before).map(|x| x.1);
                let this = ends.get(i).map(|x| x.0);
                let mut closing_seg = None;
                if let (Some(p), Some(q)) = (prev, this) {
                    let (a, z) = ([p.x.mid(), p.y.mid()], [q.x.mid(), q.y.mid()]);
                    // the rounding gaps between the exact ends and the segment's ends
                    for end in [p, q] {
                        self.rounding_gap(face, end, open_length, zcap)?;
                    }
                    if a != z {
                        let seg = segment(a, z)?;
                        let len = self.segment_length(face, &seg, a, z)?;
                        *open_length = *open_length + len;
                        closing_seg = Some(seg);
                    }
                }
                if let Some(seg) = closing_seg {
                    let seg_idx = self.curves.len();
                    self.curves.push(seg);
                    self.add_piece_curve(face, seg_idx, 1.0)?;
                }
                let curve_idx = self.curves.len();
                self.curves.push(c);
                self.add_piece_curve(face, curve_idx, dir)?;
                // the side's sense along the edge's curve on the closed surface: its walk
                // times the face's sign
                let forward = dir * sign > 0.0;
                sides.entry(e).or_default().push((face, curve_idx, forward));
            }
        }
        Ok(())
    }

    /// The gap between a curve's exact end (in the box `end`) and the closing segment's end
    /// (its middle): its Green term is at most its extent in u times `int |g| dv` up from
    /// the base, its 3D length at most `|S_u| du + |S_v| dv`, both over the box.
    fn rounding_gap(
        &mut self,
        face: usize,
        end: V3<Ivl>,
        open_length: &mut Ivl,
        zcap: &mut [f64; 3],
    ) -> Result<()> {
        let ([s, su, sv], base) = {
            let point = if point_reads_refused() && self.definition(face).is_some() {
                None
            } else {
                self.partials_over_lk1(face, end.x, end.y)?
            };
            let [s, su, sv] = point.ok_or_else(|| {
                if self.definition(face).is_some() {
                    self.definition_refused(face, DEFINITION_AT_A_POINT)
                } else {
                    SolidError::Unsupported {
                        operation: OP,
                        reason: "a surface whose weights are not proved positive at a point",
                    }
                }
            })?;
            let fg = self.faces.get(face).ok_or_else(|| defect(NO_ENTRY))?;
            let base = fg.levels.first().copied().unwrap_or(end.y.lo);
            ([s, su, sv], base)
        };
        let (du, dv) = (width(end.x), width(end.y));
        for (c, x) in zcap.iter_mut().zip(self.weight.centred(s)) {
            *c = c.max(x.mag());
        }
        *open_length = *open_length
            + Ivl::from(mag3([su.x, su.y, su.z])) * Ivl::from(du)
            + Ivl::from(mag3([sv.x, sv.y, sv.z])) * Ivl::from(dv);
        let g = self.g_integral_cached(face, end.x, base, end.y.hi)?;
        let green = Ivl::from(du) * Ivl::from(g);
        self.fixed = self.fixed + Ivl::new(-green.hi, green.hi);
        Ok(())
    }

    /// A bound on the 3D length of a closing segment on face `face`: along a side of the net
    /// whose control points are nearly one point (a pole), from their spread
    /// ([`side_length`]); else from the partials over its box. On a face read by its
    /// definition the segment `a` to `z` is taken from the definition's partials over its
    /// box, cut where they are not enclosed over it ([`Work::cut_sum`]).
    fn segment_length(
        &self,
        face: usize,
        seg: &NurbsCurve,
        a: [f64; 2],
        z: [f64; 2],
    ) -> Result<Ivl> {
        let fg = self.faces.get(face).ok_or_else(|| defect(NO_ENTRY))?;
        if self.definition(face).is_some() {
            // one coordinate of the segment over `[l0, l1]` of its `[0, 1]`, from `a0` to `z0`
            let over = |l0: f64, l1: f64, a0: f64, z0: f64| {
                let at = |l: f64| Ivl::from(a0) + Ivl::from(l) * (Ivl::from(z0) - Ivl::from(a0));
                let (p, q) = (at(l0), at(l1));
                Ivl::new(p.lo.min(q.lo), p.hi.max(q.hi))
            };
            let ([au, av], [zu, zv]) = (a, z);
            return self
                .cut_sum(0.0, 1.0, |l0, l1| {
                    let (u, v) = (over(l0, l1, au, zu), over(l0, l1, av, zv));
                    Ok(self.partials_over_lk1(face, u, v)?.map(|[_, su, sv]| {
                        Ivl::from(mag3([su.x, su.y, su.z])) * Ivl::from(width(u))
                            + Ivl::from(mag3([sv.x, sv.y, sv.z])) * Ivl::from(width(v))
                    }))
                })?
                .ok_or_else(|| self.definition_refused(face, DEFINITION_ALONG_A_SEGMENT));
        }
        let (u, v) = piece_hull(seg, seg.p);
        if let Some(len) = side_length(&fg.cn, u, v) {
            return Ok(len);
        }
        let p = partials_at(&fg.cn, u, v, 1)?;
        let (su, sv) = (p.at(1, 0), p.at(0, 1));
        Ok(Ivl::from(mag3([su.x, su.y, su.z])) * Ivl::from(width(u))
            + Ivl::from(mag3([sv.x, sv.y, sv.z])) * Ivl::from(width(v)))
    }

    /// Adds the cells of one pcurve on face `face` (test wrapper storing `cn` in `self.curves`).
    #[cfg(test)]
    fn add_piece(&mut self, face: usize, cn: &NurbsCurve, dir: f64) -> Result<()> {
        let idx = self.curves.len();
        self.curves.push(cn.clone());
        self.add_piece_curve(face, idx, dir)
    }

    /// Adds the cells of one pcurve `self.curves[curve]` on face `face`: each polynomial piece,
    /// cut where it may cross a knot line of the surface, swept down to the base.
    ///
    /// Below the level its trim is in, a cell's integral is `int H_j(u(t)) u'(t) dt` with
    /// `H_j(u) = int g dv` over the whole level `j`: it depends on `u(t)` alone, so the
    /// whole-level cells of consecutive pieces sum to `K_j(u(t_e)) - K_j(u(t_s))` (`K_j' =
    /// H_j`) over the run of pieces above that level, whatever the trim does in between
    /// ([`Work::add_run`]). Only the cell of the level each piece lies in follows the trim.
    fn add_piece_curve(&mut self, face: usize, curve: usize, dir: f64) -> Result<()> {
        let fg = self.faces.get(face).ok_or_else(|| defect(NO_ENTRY))?;
        let lines_u = fg.lines_u.clone();
        let levels = fg.levels.clone();
        let lines_v = levels.get(1..).unwrap_or(&[]);
        let spans = {
            let cn = self.curves.get(curve).ok_or_else(|| defect(NO_ENTRY))?;
            curve_spans(cn)
        };
        // for each level, where the run of pieces above it began
        let mut runs: Vec<Option<f64>> = vec![None; levels.len()];
        let mut last = None;
        let mut cuts = Vec::with_capacity(8);
        for (s, a, z) in spans {
            let (jump, is_const_u, hull_u, hull_v) = {
                let cn = self.curves.get(curve).ok_or_else(|| defect(NO_ENTRY))?;
                // `cn.u` is non-decreasing and `cn.u[s] == a < z == cn.u[s + 1]`, so all
                // repetitions of `a` lie at or before `s`: O(p) instead of O(N).
                let mut mult = 0usize;
                let mut ii = s;
                while cn.u.get(ii).is_some_and(|&k| k == a) {
                    mult += 1;
                    if ii == 0 {
                        break;
                    }
                    ii -= 1;
                }
                let jump = mult > cn.p;
                let is_const_u = constant_u(cn, s);
                let (hu, hv) = if is_const_u {
                    (IZ, IZ)
                } else {
                    piece_hull(cn, s)
                };
                (jump, is_const_u, hu, hv)
            };
            if let (true, Some(end)) = (jump, last) {
                for (j, run) in runs.iter_mut().enumerate() {
                    if let Some(start) = run.take() {
                        self.add_run(face, curve, dir, j, start, end)?;
                    }
                }
            }
            // a piece of constant u has no flux (its cells' integrand carries u' = 0): no
            // cells, and the enclosure is that of the other pieces; nor does it end a run,
            // whose ends' u it leaves as they are
            if is_const_u {
                continue;
            }
            cuts.clear();
            cuts.push(a);
            cuts.push(z);
            {
                let cn = self.curves.get(curve).ok_or_else(|| defect(NO_ENTRY))?;
                add_knot_crossings_with_hull(
                    cn, s, a, z, hull_u, hull_v, &lines_u, lines_v, &mut cuts,
                )?;
            }
            if cuts.len() > 2 {
                cuts.sort_by(f64::total_cmp);
                cuts.dedup();
            }
            let piece = self.pieces.len();
            self.pieces.push(Piece {
                face,
                curve,
                span: s,
                dir,
                hull_u,
                hull_v,
            });
            // Precompute level range for `hull_v` so spans lying within one level skip curve eval.
            let single_level = if levels.len() <= 1 {
                Some(0usize)
            } else {
                let lo_j = levels
                    .partition_point(|&l| l <= hull_v.lo)
                    .saturating_sub(1);
                let hi_j = levels
                    .partition_point(|&l| l <= hull_v.hi)
                    .saturating_sub(1);
                (lo_j == hi_j).then_some(lo_j)
            };
            for idx in 0..cuts.len().saturating_sub(1) {
                let t0 = cuts.get(idx).copied().unwrap_or(a);
                let t1 = cuts.get(idx + 1).copied().unwrap_or(z);
                // the level the trim is in, by where its middle lies
                let j_top = if let Some(j) = single_level {
                    j
                } else {
                    let cn = self.curves.get(curve).ok_or_else(|| defect(NO_ENTRY))?;
                    let tm = 0.5 * (t0 + t1);
                    let vc = if let Some((_, v)) = curve_eval_f64(cn, s, tm) {
                        v
                    } else {
                        let mid = curve_derivs_over(cn, Ivl::from(tm), 0, Some(s))?;
                        mid.first().map_or(f64::NAN, |p| p.y.mid())
                    };
                    levels.partition_point(|&l| l <= vc).saturating_sub(1)
                };
                for (j, run) in runs.iter_mut().enumerate() {
                    if j < j_top {
                        run.get_or_insert(t0);
                    } else if let Some(start) = run.take() {
                        self.add_run(face, curve, dir, j, start, last.unwrap_or(t0))?;
                    }
                }
                last = Some(t1);
                let skip_v = {
                    let cn = self.curves.get(curve).ok_or_else(|| defect(NO_ENTRY))?;
                    levels.get(j_top).is_some_and(|&l| constant_v_at(cn, s, l))
                };
                if skip_v {
                    continue;
                }
                self.push(Item {
                    kind: Kind::Sweep {
                        piece,
                        j: j_top,
                        whole: false,
                    },
                    t: (t0, t1),
                    s: (0.0, 1.0),
                    depth: 0,
                    order: SWEEP_START_ORDER,
                    promote: true,
                    child_order: ORDER,
                    prior: WHOLE,
                    settled: false,
                    least: 0.0,
                    enc: IZ,
                    split_t: true,
                })?;
            }
        }
        if let Some(end) = last {
            for (j, run) in runs.into_iter().enumerate() {
                if let Some(start) = run {
                    self.add_run(face, curve, dir, j, start, end)?;
                }
            }
        }
        Ok(())
    }

    /// The whole-level cells of level `j` under the run of pcurve `self.curves[curve]` from
    /// `ts` to `te`: `K_j(u(te)) - K_j(u(ts))`, as the flux of straight pieces along the level
    /// from `u(ts)` to `u(te)`, one for each knot span of the surface they cross (so each is
    /// one polynomial piece of it). The ends' u are enclosures, and the pieces end at their
    /// middles: each end's error is at most its width times `int |g| dv` over the level there,
    /// added to the fixed terms, as [`Work::rounding_gap`] bounds a loop's.
    fn add_run(
        &mut self,
        face: usize,
        curve: usize,
        dir: f64,
        j: usize,
        ts: f64,
        te: f64,
    ) -> Result<()> {
        let (a, top) = {
            let fg = self.faces.get(face).ok_or_else(|| defect(NO_ENTRY))?;
            let (Some(&a), Some(&top)) = (fg.levels.get(j), fg.levels.get(j + 1)) else {
                return Err(defect(
                    "a run of whole cells has no level above it, though a cell is whole only \
                     below the top level its trim reaches",
                ));
            };
            (a, top)
        };
        let mut ends = [0.0; 2];
        for (slot, (t, side)) in ends.iter_mut().zip([(ts, 1), (te, -1)]) {
            let u = {
                let cn = self.curves.get(curve).ok_or_else(|| defect(NO_ENTRY))?;
                let sp = sided_span(&cn.u, cn.p, cn.n, t, side);
                let ([d0, _], _) = curve_derivs_span_lk1(cn, sp, t, t, false)?;
                d0.x
            };
            let g = self.g_integral_cached(face, u, a, top)?;
            let gap = Ivl::from(width(u)) * Ivl::from(g);
            self.fixed = self.fixed + Ivl::new(-gap.hi, gap.hi);
            *slot = u.mid();
        }
        let [us, ue] = ends;
        if us == ue {
            return Ok(());
        }
        // the surface's knot lines strictly between the ends, in the run's direction
        let (lo, hi) = (us.min(ue), us.max(ue));
        let mut stops: Vec<f64> = {
            let fg = self.faces.get(face).ok_or_else(|| defect(NO_ENTRY))?;
            let lo_idx = fg.lines_u.partition_point(|&k| k <= lo);
            let hi_idx = fg.lines_u.partition_point(|&k| k < hi);
            fg.lines_u
                .get(lo_idx..hi_idx)
                .map_or_else(Vec::new, <[f64]>::to_vec)
        };
        if ue < us {
            stops.reverse();
        }
        let mut at = us;
        for next in stops.into_iter().chain([ue]) {
            let seg = segment([at, top], [next, top])?;
            let (hull_u, hull_v) = (Ivl::new(at.min(next), at.max(next)), Ivl::from(top));
            let seg_curve = self.curves.len();
            self.curves.push(seg);
            let piece = self.pieces.len();
            self.pieces.push(Piece {
                face,
                curve: seg_curve,
                span: 1,
                dir,
                hull_u,
                hull_v,
            });
            self.push(Item {
                kind: Kind::Sweep {
                    piece,
                    j,
                    whole: true,
                },
                t: (0.0, 1.0),
                s: (0.0, 1.0),
                depth: 0,
                order: SWEEP_START_ORDER,
                promote: true,
                child_order: ORDER,
                prior: WHOLE,
                settled: false,
                least: 0.0,
                enc: IZ,
                split_t: true,
            })?;
            at = next;
        }
        Ok(())
    }

    fn add_strip(
        &mut self,
        a: (usize, usize),
        c: (usize, usize),
        open_length: &mut Ivl,
        zcap: &mut [f64; 3],
    ) -> Result<()> {
        let (ra, rc) = {
            let range = |cn: &NurbsCurve| (knot(&cn.u, cn.p as isize), knot(&cn.u, cn.n as isize));
            let ca = self.curves.get(a.1).ok_or_else(|| defect(NO_ENTRY))?;
            let cc = self.curves.get(c.1).ok_or_else(|| defect(NO_ENTRY))?;
            (range(ca), range(cc))
        };
        let (t0, t1) = (ra.0.max(rc.0), ra.1.min(rc.1));
        if t0.partial_cmp(&t1) != Some(core::cmp::Ordering::Less) {
            return Err(SolidError::invalid_input(
                OP,
                "an edge whose two pcurves share no parameters",
            ));
        }
        let strip = self.strips.len();
        let sides = [a, c];
        self.strips.push(StripGeo { sides });
        // the parts of either curve past the common parameters, and the strip's two ends
        for side in 0..2 {
            let (lo, hi) = if side == 0 { ra } else { rc };
            for (x0, x1) in [(lo, t0), (t1, hi)] {
                if x0 < x1 {
                    let len = self.curve_length(strip, side, x0, x1)?;
                    *open_length = *open_length + len;
                }
            }
        }
        for t in [t0, t1] {
            let (x, y) = (self.point(strip, 0, t)?, self.point(strip, 1, t)?);
            let d = [y[0] - x[0], y[1] - x[1], y[2] - x[2]];
            *open_length = *open_length + Ivl::from(mag3(d));
            for ((c, xi), ci) in zcap.iter_mut().zip(x).zip(self.weight.centre) {
                *c = c.max((xi - Ivl::from(ci)).mag());
            }
        }
        // cut at both curves' knots, then where either side crosses its surface's knot lines
        let mut cuts = vec![t0, t1];
        {
            for &(_, curve_idx) in &sides {
                let cn = self.curves.get(curve_idx).ok_or_else(|| defect(NO_ENTRY))?;
                for &x in &cn.u {
                    if x > t0 && x < t1 {
                        cuts.push(x);
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            cuts.dedup();
            let mut extra = Vec::new();
            for pair in cuts.windows(2) {
                if let &[x0, x1] = pair {
                    let tm = 0.5 * (x0 + x1);
                    for &(face_idx, curve_idx) in &sides {
                        let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
                        let cn = self.curves.get(curve_idx).ok_or_else(|| defect(NO_ENTRY))?;
                        let sp = span(&cn.u, cn.p, cn.n, tm);
                        let lines_v = fg.levels.get(1..).unwrap_or(&[]);
                        add_knot_crossings(cn, sp, x0, x1, &fg.lines_u, lines_v, &mut extra)?;
                    }
                }
            }
            if !extra.is_empty() {
                cuts.extend(extra);
                cuts.sort_by(f64::total_cmp);
                cuts.dedup();
            }
        }
        for pair in cuts.windows(2) {
            if let &[x0, x1] = pair {
                let tm = 0.5 * (x0 + x1);
                let spans = {
                    let c0 = self
                        .curves
                        .get(sides[0].1)
                        .ok_or_else(|| defect(NO_ENTRY))?;
                    let c1 = self
                        .curves
                        .get(sides[1].1)
                        .ok_or_else(|| defect(NO_ENTRY))?;
                    [span(&c0.u, c0.p, c0.n, tm), span(&c1.u, c1.p, c1.n, tm)]
                };
                self.push(Item {
                    kind: Kind::Strip { strip, spans },
                    t: (x0, x1),
                    s: (0.0, 1.0),
                    depth: 0,
                    order: STRIP_START_ORDER,
                    promote: true,
                    child_order: ORDER,
                    prior: WHOLE,
                    settled: false,
                    least: 0.0,
                    enc: IZ,
                    split_t: true,
                })?;
            }
        }
        Ok(())
    }

    /// The 3D point of a strip's side `side` at `t`, enclosed.
    fn point(&self, strip: usize, side: usize, t: f64) -> Result<[Ivl; 3]> {
        let (face, cn) = self.strip_side(strip, side)?;
        let d = curve_derivs_over(cn, Ivl::from(t), 0, None)?;
        let p = d.first().copied().ok_or_else(|| defect(NO_DERIVATIVE))?;
        let s = match self.strip_face_definition(strip, side)? {
            Some(f) => self.definition_lk1(f, p.x, p.y)?[0],
            None => partials_at(&face.cn, p.x, p.y, 0)?.at(0, 0),
        };
        Ok([s.x, s.y, s.z])
    }

    /// A bound on the 3D length of a strip side's curve over `[t0, t1]`.
    fn curve_length(&self, strip: usize, side: usize, t0: f64, t1: f64) -> Result<Ivl> {
        let (face, cn) = self.strip_side(strip, side)?;
        let d = curve_derivs_over(cn, Ivl::new(t0, t1), 1, None)?;
        let (p, dp) = (
            d.first().copied().ok_or_else(|| defect(NO_DERIVATIVE))?,
            d.get(1).copied().ok_or_else(|| defect(NO_DERIVATIVE))?,
        );
        let (su, sv) = match self.strip_face_definition(strip, side)? {
            Some(f) => {
                let [_, su, sv] = self.definition_lk1(f, p.x, p.y)?;
                (su, sv)
            }
            None => {
                let s = partials_at(&face.cn, p.x, p.y, 1)?;
                (s.at(1, 0), s.at(0, 1))
            }
        };
        let speed = Ivl::from(mag3([su.x, su.y, su.z])) * Ivl::from(dp.x.mag())
            + Ivl::from(mag3([sv.x, sv.y, sv.z])) * Ivl::from(dp.y.mag());
        Ok(speed * (Ivl::from(t1) - Ivl::from(t0)))
    }

    /// The face of a strip side, where it is read by its definition.
    fn strip_face_definition(&self, strip: usize, side: usize) -> Result<Option<usize>> {
        let &(face, _) = self
            .strips
            .get(strip)
            .and_then(|s| s.sides.get(side))
            .ok_or_else(|| defect(NO_ENTRY))?;
        Ok(self.definition(face).map(|_| face))
    }

    /// `[S, S_u, S_v]` of face `face_idx`'s definition over `u x v`, hulled over the pieces
    /// it meets ([`Work::partials_over_lk1`]): where a point's box must be proved.
    fn definition_lk1(&self, face_idx: usize, u: Ivl, v: Ivl) -> Result<[V3<Ivl>; 3]> {
        self.partials_over_lk1(face_idx, u, v)?
            .ok_or_else(|| self.definition_refused(face_idx, DEFINITION_AT_A_POINT))
    }

    /// Face `face_idx`'s definition, where it is read by one ([`Work::defs`]).
    fn definition(&self, face_idx: usize) -> Option<&DefinitionRows<'a>> {
        self.defs.get(face_idx)?.as_ref()
    }

    /// The refusal of face `face_idx`'s definition where a point or a trim must be proved
    /// (`reason`, one of [`DEFINITION_REFUSALS`]), the face kept in [`Work::refused`].
    fn definition_refused(&self, face_idx: usize, reason: &'static str) -> SolidError {
        if let (Some(cell), Some(fg)) = (self.refused, self.faces.get(face_idx)) {
            cell.set(Some(fg.id));
        }
        SolidError::Unsupported {
            operation: OP,
            reason,
        }
    }

    /// The highest remainder degree a cell on face `face_idx` is evaluated at: [`ORDER`] on
    /// a net, one less than the available partials order on a definition.
    fn order_cap(&self, face_idx: usize) -> usize {
        self.definition(face_idx).map_or(ORDER, |d| d.max_order - 1)
    }

    /// Face `face_idx`'s definition's partials to order `lk` over the box `u x v` of its
    /// net's piece `(ku, kv)` ([`rows_partials`]): where `smooth`, only where the definition
    /// is smooth over the box (`None` across a leader's knot, or on a part whose rows are not
    /// enclosed), else the hull over the box's parts. `None` too where the definition is not
    /// enclosed over the box, as for a net whose weights are not proved positive over it.
    ///
    /// The box is met with the net's domain along s first. A face read by its definition has
    /// its trims on that domain along s ([`FaceGeo::trims_on_domain`]), so every point a box
    /// stands for lies on it there, while the box may reach past it by its roundings (a
    /// trim's end at the domain's corner `(0, 0)` is enclosed as `[-9e-300, 9e-300]` in
    /// both): the net is continued there ([`span_range`]), the definition is not, and its
    /// leaves and the direct enclosure refuse a box past the leader's knots. Along t the
    /// rows read the arc past its ends, and the box is kept.
    ///
    /// # Errors
    ///
    /// A defect of the definition's enclosure, or a caller's stop (cancel or fuel).
    #[allow(clippy::too_many_arguments)]
    fn definition_partials(
        &self,
        def: &DefinitionRows<'a>,
        face_idx: usize,
        (ku, kv): (usize, usize),
        u: Ivl,
        v: Ivl,
        lk: usize,
        smooth: bool,
    ) -> Result<Option<Partials<Ivl>>> {
        let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
        let cn = &fg.cn;
        let mut d = def
            .rows
            .try_borrow_mut()
            .map_err(|_| defect("a definition read while it is read"))?;
        let on_domain = |x: Ivl, knots: &[f64], p: usize, n: usize| {
            let (lo, hi) = (
                x.lo.max(knot(knots, p as isize)),
                x.hi.min(knot(knots, n as isize)),
            );
            (lo <= hi).then(|| Ivl::new(lo, hi))
        };
        let (u, v) = if d.swapped() {
            (Some(u), on_domain(v, &cn.v, cn.q, cn.nv))
        } else {
            (on_domain(u, &cn.u, cn.p, cn.nu), Some(v))
        };
        let (Some(u), Some(v)) = (u, v) else {
            return Ok(None);
        };
        match rows_partials(self.k, &mut d, &fg.cn, (ku, kv), u, v, lk, smooth) {
            Ok(p) => Ok(p),
            Err(e) if e.is_defect() || e.is_cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    }

    fn strip_side(&self, strip: usize, side: usize) -> Result<(&FaceGeo, &NurbsCurve)> {
        let &(face, curve) = self
            .strips
            .get(strip)
            .and_then(|s| s.sides.get(side))
            .ok_or_else(|| defect(NO_ENTRY))?;
        let fg = self.faces.get(face).ok_or_else(|| defect(NO_ENTRY))?;
        let cn = self.curves.get(curve).ok_or_else(|| defect(NO_ENTRY))?;
        Ok((fg, cn))
    }

    /// Fast first-order (`[S, S_u, S_v]`) box and optional 0th-order (`S`) midpoint partials on
    /// face `face_idx`, span `(ku, kv)`, using [`SpanPoly::eval_lk1`].
    fn piece_partials_lk1(
        &self,
        face_idx: usize,
        (ku, kv): (usize, usize),
        u_box: Ivl,
        v_box: Ivl,
        mid: Option<(Ivl, Ivl)>,
    ) -> Result<Option<([V3<Ivl>; 3], Option<V3<Ivl>>)>> {
        if let Some(def) = self.definition(face_idx) {
            let Some(pr) =
                self.definition_partials(def, face_idx, (ku, kv), u_box, v_box, 1, false)?
            else {
                return Ok(None);
            };
            let mid_v = match mid {
                Some((um, vm)) => {
                    match self.definition_partials(def, face_idx, (ku, kv), um, vm, 0, false)? {
                        Some(p) => Some(p.at(0, 0)),
                        None => return Ok(None),
                    }
                }
                None => None,
            };
            return Ok(Some(([pr.at(0, 0), pr.at(1, 0), pr.at(0, 1)], mid_v)));
        }
        let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
        Ok(self.net_partials_lk1(fg, face_idx, (ku, kv), u_box, v_box, mid))
    }

    /// [`Work::piece_partials_lk1`] on a face's net.
    fn net_partials_lk1(
        &self,
        fg: &FaceGeo,
        face_idx: usize,
        (ku, kv): (usize, usize),
        u_box: Ivl,
        v_box: Ivl,
        mid: Option<(Ivl, Ivl)>,
    ) -> Option<([V3<Ivl>; 3], Option<V3<Ivl>>)> {
        if USE_SPAN_CACHE {
            let key = (face_idx, ku, kv);
            let mut cache = self.span_cache.borrow_mut();
            let entry = cache
                .entry(key)
                .or_insert_with(|| SpanPoly::build(&fg.cn, ku, kv));
            if let Some(sp) = entry.as_ref() {
                let mid_in = mid.is_none_or(|(um, vm)| sp.contains(um, vm));
                if sp.contains(u_box, v_box) && mid_in {
                    if let Some(res) = sp.eval_lk1(u_box, v_box, mid) {
                        return Some(res);
                    }
                }
            }
        }
        let pr = piece_partials(&fg.cn, (ku, kv), u_box, v_box, 1)?;
        let box_v = [pr.at(0, 0), pr.at(1, 0), pr.at(0, 1)];
        let mid_v = match mid {
            Some((um, vm)) => Some(piece_partials(&fg.cn, (ku, kv), um, vm, 0)?.at(0, 0)),
            None => None,
        };
        Some((box_v, mid_v))
    }

    /// Cached first-order (`[S, S_u, S_v]`) partials hulled over all spans intersecting `u x v`.
    fn partials_over_lk1(&self, face_idx: usize, u: Ivl, v: Ivl) -> Result<Option<[V3<Ivl>; 3]>> {
        let bad = || SolidError::Unsupported {
            operation: OP,
            reason: "a parameter box that is not finite",
        };
        if !(u.lo.is_finite() && u.hi.is_finite() && v.lo.is_finite() && v.hi.is_finite()) {
            return Err(bad());
        }
        let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
        let cn = &fg.cn;
        let (ku0, ku1) = (
            span(&cn.u, cn.p, cn.nu, u.lo),
            span(&cn.u, cn.p, cn.nu, u.hi),
        );
        let (kv0, kv1) = (
            span(&cn.v, cn.q, cn.nv, v.lo),
            span(&cn.v, cn.q, cn.nv, v.hi),
        );
        let mut out: Option<[V3<Ivl>; 3]> = None;
        for ku in ku0..=ku1 {
            self.k.check_cancelled(OP)?;
            let (ua, ub) = span_range(&cn.u, cn.p, cn.nu, ku);
            let (a0, a1) = (u.lo.max(ua), u.hi.min(ub));
            if a0
                .partial_cmp(&a1)
                .is_none_or(|o| o == core::cmp::Ordering::Greater)
                || (ku > cn.p
                    && ku + 1 < cn.nu
                    && ua.partial_cmp(&ub) != Some(core::cmp::Ordering::Less))
            {
                continue;
            }
            for kv in kv0..=kv1 {
                let (va, vb) = span_range(&cn.v, cn.q, cn.nv, kv);
                let (b0, b1) = (v.lo.max(va), v.hi.min(vb));
                if b0
                    .partial_cmp(&b1)
                    .is_none_or(|o| o == core::cmp::Ordering::Greater)
                    || (kv > cn.q
                        && kv + 1 < cn.nv
                        && va.partial_cmp(&vb) != Some(core::cmp::Ordering::Less))
                {
                    continue;
                }
                let Some((p, _)) = self.piece_partials_lk1(
                    face_idx,
                    (ku, kv),
                    Ivl::new(a0, a1),
                    Ivl::new(b0, b1),
                    None,
                )?
                else {
                    return Ok(None);
                };
                match &mut out {
                    None => out = Some(p),
                    Some(h) => {
                        h[0] = v_hull(h[0], p[0]);
                        h[1] = v_hull(h[1], p[1]);
                        h[2] = v_hull(h[2], p[2]);
                    }
                }
            }
        }
        out.map(Some).ok_or_else(bad)
    }

    /// A bound on `int |g(u, s)| ds` over `[s0, s1]` for every `u` in `u` from the partials
    /// over the box: `None` where they are not enclosed over it.
    fn g_part(&self, face_idx: usize, u: Ivl, s0: f64, s1: f64) -> Result<Option<Ivl>> {
        Ok(self
            .partials_over_lk1(face_idx, u, Ivl::new(s0, s1))?
            .map(|[s, su, sv]| {
                let g = self.weight.density_v3(s, su, sv);
                Ivl::from(g.mag()) * (Ivl::from(s1) - Ivl::from(s0))
            }))
    }

    /// Cached bound on `int |g(u, s)| ds` from `a` to `b` for every `u` in `u`.
    fn g_integral_cached(&self, face_idx: usize, u: Ivl, a: f64, b: f64) -> Result<f64> {
        let (a, b) = (a.min(b), a.max(b));
        self.cut_sum(a, b, |s0, s1| self.g_part(face_idx, u, s0, s1))?
            .map(|sum| sum.hi)
            .ok_or_else(|| {
                if self.definition(face_idx).is_some() {
                    self.definition_refused(face_idx, DEFINITION_ALONG_A_TRIM)
                } else {
                    SolidError::Unsupported {
                        operation: OP,
                        reason: "a surface whose weights are not proved positive along a trim",
                    }
                }
            })
    }

    /// The sum of `part` over `[a, b]`, a part cut in halves where `part` is `None` (not
    /// enclosed over it); `None` where a part is not enclosed after 16 cuts. Every use
    /// multiplies the sum by a few roundings' width (a point's enclosure, a closing
    /// segment between two enclosed ends), so a part is not cut to narrow its bound.
    fn cut_sum(
        &self,
        a: f64,
        b: f64,
        part: impl Fn(f64, f64) -> Result<Option<Ivl>>,
    ) -> Result<Option<Ivl>> {
        let mut sum = Ivl::from(0.0);
        let mut stack = vec![(a, b, 0u32)];
        while let Some((s0, s1, depth)) = stack.pop() {
            self.k.check_cancelled(OP)?;
            if let Some(x) = part(s0, s1)? {
                sum = sum + x;
                continue;
            }
            let m = 0.5 * (s0 + s1);
            if depth >= 16 || !(s0 < m && m < s1) {
                return Ok(None);
            }
            stack.push((m, s1, depth + 1));
            stack.push((s0, m, depth + 1));
        }
        Ok(Some(sum))
    }

    /// Evaluates surface partials on face `face_idx`, span `(ku, kv)` over `(u_box, v_box)`
    /// (up to `lk_box`) and optionally over midpoint `(u_m, v_m)` (up to `lk_mid`), using the
    /// per-span polynomial cache when valid.
    #[allow(clippy::too_many_arguments)]
    fn piece_partials_pair(
        &self,
        face_idx: usize,
        (ku, kv): (usize, usize),
        u_box: Ivl,
        v_box: Ivl,
        lk_box: usize,
        mid: Option<(Ivl, Ivl, usize)>,
    ) -> Result<Option<(SmallPartials, Option<SmallPartials>)>> {
        if let Some(def) = self.definition(face_idx) {
            let Some(pr) =
                self.definition_partials(def, face_idx, (ku, kv), u_box, v_box, lk_box, true)?
            else {
                return Ok(None);
            };
            let pm = match mid {
                Some((um, vm, lk_m)) => {
                    match self.definition_partials(def, face_idx, (ku, kv), um, vm, lk_m, true)? {
                        Some(p) => Some(SmallPartials::from_partials(&p, lk_m)),
                        None => return Ok(None),
                    }
                }
                None => None,
            };
            return Ok(Some((SmallPartials::from_partials(&pr, lk_box), pm)));
        }
        let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
        Ok(self.net_partials_pair(fg, face_idx, (ku, kv), u_box, v_box, lk_box, mid))
    }

    /// [`Work::piece_partials_pair`] on a face's net.
    #[allow(clippy::too_many_arguments)]
    fn net_partials_pair(
        &self,
        fg: &FaceGeo,
        face_idx: usize,
        (ku, kv): (usize, usize),
        u_box: Ivl,
        v_box: Ivl,
        lk_box: usize,
        mid: Option<(Ivl, Ivl, usize)>,
    ) -> Option<(SmallPartials, Option<SmallPartials>)> {
        if USE_SPAN_CACHE && lk_box <= XORD {
            let key = (face_idx, ku, kv);
            let mut cache = self.span_cache.borrow_mut();
            let entry = cache
                .entry(key)
                .or_insert_with(|| SpanPoly::build(&fg.cn, ku, kv));
            if let Some(sp) = entry.as_ref() {
                let mid_in = mid.is_none_or(|(um, vm, _)| sp.contains(um, vm));
                if sp.contains(u_box, v_box) && mid_in {
                    if let Some(res) = sp.eval_pair(u_box, v_box, lk_box, mid) {
                        return Some(res);
                    }
                }
            }
        }
        let pr = piece_partials(&fg.cn, (ku, kv), u_box, v_box, lk_box)?;
        let pr_s = SmallPartials::from_partials(&pr, lk_box);
        let pm_s = match mid {
            Some((um, vm, lk_m)) => {
                let pm = piece_partials(&fg.cn, (ku, kv), um, vm, lk_m)?;
                Some(SmallPartials::from_partials(&pm, lk_m))
            }
            None => None,
        };
        Some((pr_s, pm_s))
    }

    /// Cached stack-allocated equivalent of [`partials_over`] for face `face_idx`.
    fn partials_over_small(
        &self,
        face_idx: usize,
        u: Ivl,
        v: Ivl,
        lk: usize,
    ) -> Result<Option<SmallPartials>> {
        let bad = || SolidError::Unsupported {
            operation: OP,
            reason: "a parameter box that is not finite",
        };
        if !(u.lo.is_finite() && u.hi.is_finite() && v.lo.is_finite() && v.hi.is_finite()) {
            return Err(bad());
        }
        let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
        let cn = &fg.cn;
        let (ku0, ku1) = (
            span(&cn.u, cn.p, cn.nu, u.lo),
            span(&cn.u, cn.p, cn.nu, u.hi),
        );
        let (kv0, kv1) = (
            span(&cn.v, cn.q, cn.nv, v.lo),
            span(&cn.v, cn.q, cn.nv, v.hi),
        );
        let mut out: Option<SmallPartials> = None;
        for ku in ku0..=ku1 {
            let (ua, ub) = span_range(&cn.u, cn.p, cn.nu, ku);
            let (a0, a1) = (u.lo.max(ua), u.hi.min(ub));
            if a0
                .partial_cmp(&a1)
                .is_none_or(|o| o == core::cmp::Ordering::Greater)
                || (ku > cn.p
                    && ku + 1 < cn.nu
                    && ua.partial_cmp(&ub) != Some(core::cmp::Ordering::Less))
            {
                continue;
            }
            for kv in kv0..=kv1 {
                let (va, vb) = span_range(&cn.v, cn.q, cn.nv, kv);
                let (b0, b1) = (v.lo.max(va), v.hi.min(vb));
                if b0
                    .partial_cmp(&b1)
                    .is_none_or(|o| o == core::cmp::Ordering::Greater)
                    || (kv > cn.q
                        && kv + 1 < cn.nv
                        && va.partial_cmp(&vb) != Some(core::cmp::Ordering::Less))
                {
                    continue;
                }
                let Some((p, _)) = self.piece_partials_pair(
                    face_idx,
                    (ku, kv),
                    Ivl::new(a0, a1),
                    Ivl::new(b0, b1),
                    lk,
                    None,
                )?
                else {
                    return Ok(None);
                };
                match &mut out {
                    None => out = Some(p),
                    Some(h) => h.hull_with(&p, lk),
                }
            }
        }
        out.map(Some).ok_or_else(bad)
    }

    /// Evaluates an item and puts it on the work list.
    fn push(&mut self, mut it: Item) -> Result<()> {
        if self.counts.cells >= self.cap {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "an enclosure past the cells it may evaluate",
            });
        }
        self.counts.cells += 1;
        if self.counts.cells % 64 == 0 {
            self.k.check_cancelled(OP)?;
        }
        let (enc, split_t, taylor_used) = match it.kind {
            Kind::Sweep { piece, j, whole } => {
                self.sweep_cell(piece, j, whole, it.t, it.s, it.order)?
            }
            Kind::Strip { strip, spans } => {
                self.counts.strips += 1;
                let (enc, settled, least, taylor) =
                    self.strip_cell_eval(strip, spans, it.t, it.order)?;
                it.settled = settled;
                it.least = least;
                (enc, true, taylor)
            }
        };
        // Raising `order` from FIRST_ORDER to ORDER cannot narrow a ranged, non-Taylor, or
        // unbounded cell: mark it at ORDER so refinement bisects it directly instead of
        // wasting a redundant re-evaluation.
        if !taylor_used {
            it.order = ORDER;
        }
        // the lower order's enclosure of the same integral holds too: a model wider than the
        // cell's earlier one never widens it
        it.enc = intersect(enc, it.prior)?;
        it.split_t = split_t;
        let index = self.items.len();
        let width = it.enc.hi - it.enc.lo;
        let key = if width >= 0.0 { width } else { f64::INFINITY };
        self.items.push(it);
        self.alive.push(true);
        self.heap.push((key.to_bits(), Reverse(index)));
        Ok(())
    }

    /// A sweep cell's enclosure, signed, whether it is to be cut along `t`, and whether it
    /// used its Taylor model (or can be promoted from order 0).
    #[allow(clippy::indexing_slicing)]
    fn sweep_cell(
        &mut self,
        piece: usize,
        j: usize,
        whole: bool,
        t: (f64, f64),
        s: (f64, f64),
        ord: usize,
    ) -> Result<(Ivl, bool, bool)> {
        let (face_idx, curve_idx, sp, dir, hull_u, hull_v) = {
            let p = self.pieces.get(piece).ok_or_else(|| defect(NO_ENTRY))?;
            (p.face, p.curve, p.span, p.dir, p.hull_u, p.hull_v)
        };
        let ord = ord.min(self.order_cap(face_idx));
        let (fg_sign, a, next) = {
            let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
            let a = fg.levels.get(j).copied().ok_or_else(|| defect(NO_ENTRY))?;
            let next = fg.levels.get(j + 1).copied();
            (fg.sign, a, next)
        };
        if whole && next.is_none() {
            return Err(defect(
                "a whole cell has no level above it, though a cell is whole only \
                 below the top level its trim reaches",
            ));
        }
        let sign = Ivl::from(fg_sign * dir);
        let (tc, sc) = (0.5 * (t.0 + t.1), 0.5 * (s.0 + s.1));
        let (xl, xh) = (
            Ivl::from(t.0) - Ivl::from(tc),
            Ivl::from(t.1) - Ivl::from(tc),
        );
        let (yl, yh) = (
            Ivl::from(s.0) - Ivl::from(sc),
            Ivl::from(s.1) - Ivl::from(sc),
        );
        let tcell = Ivl::new(t.0, t.1);
        let scell = Ivl::new(s.0, s.1);
        let weight = self.weight;
        let true_v = match (whole, next) {
            (true, Some(top)) => Ivl::new(a, top),
            _ => Ivl::new(a.min(hull_v.lo), a.max(hull_v.hi)),
        };

        let ranged_from_lk1 = |this: &Self,
                               u_c: Ivl,
                               v_c: Ivl,
                               u_slope: Ivl,
                               b0_c: Ivl,
                               dv_10_c: Ivl,
                               pr_opt: Option<[V3<Ivl>; 3]>|
         -> Result<(Ivl, bool)> {
            let Some([s0, su, sv]) = pr_opt else {
                return Ok((Ivl::whole(), true));
            };
            let g0 = weight.density_v3(s0, su, sv);
            let f = (g0 * u_slope * b0_c) * Ivl::from(-1.0);
            let area = (xh - xl) * (yh - yl);
            let xt_x = add_nz(su.x * u_slope, sv.x * dv_10_c);
            let xt_y = add_nz(su.y * u_slope, sv.y * dv_10_c);
            let xs_x = sv.x * b0_c;
            let xs_y = sv.y * b0_c;
            let wt = (xh - xl).mag() * mag3([xt_x, xt_y, IZ]);
            let ws = (yh - yl).mag() * mag3([xs_x, xs_y, IZ]);
            let fg = this.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
            let crosses_u = piece_of(&fg.cn, u_c, Ivl::from(v_c.mid())).is_none();
            Ok((sign * f * area, crosses_u || wt >= ws))
        };

        // Fast order-0 starting cell: uses compact `lk1` curve and surface evaluators
        // (zero 81-entry stack arrays, zero 2.6 KB `SmallPartials`).
        if ord == 0 {
            let [d0, d1] = {
                let cn = self.curves.get(curve_idx).ok_or_else(|| defect(NO_ENTRY))?;
                if whole
                    && cn.p == 1
                    && sp == 1
                    && cn.u == [0.0, 0.0, 1.0, 1.0]
                    && pw_at(&cn.pw, 3) == 1.0
                    && pw_at(&cn.pw, 7) == 1.0
                {
                    let u0 = Ivl::from(pw_at(&cn.pw, 0));
                    let du_dt = Ivl::from(pw_at(&cn.pw, 4)) - u0;
                    let v0 = Ivl::from(pw_at(&cn.pw, 1));
                    [
                        V3 {
                            x: u0 + tcell * du_dt,
                            y: v0,
                            z: IZ,
                        },
                        V3 {
                            x: du_dt,
                            y: IZ,
                            z: IZ,
                        },
                    ]
                } else {
                    let (b, _) = curve_derivs_span_lk1(cn, sp, t.0, t.1, false)?;
                    b
                }
            };
            let u_slope = d1.x;
            let v_slope = d1.y;
            let b0_c = match (whole, next) {
                (true, Some(top)) => Ivl::from(top) - Ivl::from(a),
                _ => d0.y - Ivl::from(a),
            };
            let dv_10_c = if whole { IZ } else { v_slope * scell };
            let mut u_c = Ivl::new(d0.x.lo.max(hull_u.lo), d0.x.hi.min(hull_u.hi));
            let vb_c = Ivl::from(a) + scell * b0_c;
            let mut v_c = Ivl::new(vb_c.lo.max(true_v.lo), vb_c.hi.min(true_v.hi));
            let mut taylor = {
                let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
                piece_of(&fg.cn, u_c, v_c)
            };
            if taylor.is_none() {
                let cn = self.curves.get(curve_idx).ok_or_else(|| defect(NO_ENTRY))?;
                let (u_tight, v_tight_raw) =
                    tighten_monotone(cn, sp, tcell, u_slope, v_slope, u_c, hull_v)?;
                u_c = u_tight;
                if !whole {
                    let vb = Ivl::from(a) + scell * (v_tight_raw - Ivl::from(a));
                    let lo = v_c.lo.max(vb.lo);
                    let hi = v_c.hi.min(vb.hi);
                    if lo <= hi {
                        v_c = Ivl::new(lo, hi);
                    }
                }
                let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
                taylor = piece_of(&fg.cn, u_c, v_c);
            }
            let pr_opt = if let Some(kk) = taylor {
                self.piece_partials_lk1(face_idx, kk, u_c, v_c, None)?
                    .map(|(p, _)| p)
            } else {
                self.partials_over_lk1(face_idx, u_c, v_c)?
            };
            let (enc, split) = ranged_from_lk1(self, u_c, v_c, u_slope, b0_c, dv_10_c, pr_opt)?;
            let on_piece = taylor.is_some() && enc.is_finite();
            if on_piece {
                self.counts.taylor += 1;
            } else {
                self.counts.ranged += 1;
            }
            return Ok((enc, split, on_piece));
        }

        // Curve derivatives over `[t.0, t.1]` (up to `ord + 1`) and at `tc` (up to `ord`).
        let ld_box = ord + 1;
        let ld_mid = Some(ord);
        let (d_box, d_mid) = {
            let cn = self.curves.get(curve_idx).ok_or_else(|| defect(NO_ENTRY))?;
            // Whole cells use straight segments `[at, top] -> [next, top]` on `[0, 1]`.
            if whole
                && cn.p == 1
                && sp == 1
                && cn.u == [0.0, 0.0, 1.0, 1.0]
                && pw_at(&cn.pw, 3) == 1.0
                && pw_at(&cn.pw, 7) == 1.0
            {
                let u0 = Ivl::from(pw_at(&cn.pw, 0));
                let du_dt = Ivl::from(pw_at(&cn.pw, 4)) - u0;
                let v0 = Ivl::from(pw_at(&cn.pw, 1));
                let mut db = [VZ; XORD + 1];
                let mut dm = [VZ; XORD + 1];
                db[0] = V3 {
                    x: u0 + tcell * du_dt,
                    y: v0,
                    z: IZ,
                };
                db[1] = V3 {
                    x: du_dt,
                    y: IZ,
                    z: IZ,
                };
                dm[0] = V3 {
                    x: u0 + Ivl::from(tc) * du_dt,
                    y: v0,
                    z: IZ,
                };
                dm[1] = db[1];
                (db, dm)
            } else {
                curve_derivs_span_pair(cn, sp, t.0, t.1, ld_box, ld_mid)?
            }
        };

        let u_slope = d_box[1].x;
        let v_slope = d_box[1].y;
        let b0_c = match (whole, next) {
            (true, Some(top)) => Ivl::from(top) - Ivl::from(a),
            _ => d_box[0].y - Ivl::from(a),
        };
        let dv_10_c = if whole { IZ } else { v_slope * scell };
        let mut u_c = Ivl::new(d_box[0].x.lo.max(hull_u.lo), d_box[0].x.hi.min(hull_u.hi));
        let vb_c = Ivl::from(a) + scell * b0_c;
        let mut v_c = Ivl::new(vb_c.lo.max(true_v.lo), vb_c.hi.min(true_v.hi));

        let mut taylor = {
            let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
            piece_of(&fg.cn, u_c, v_c)
        };
        if taylor.is_none() {
            let cn = self.curves.get(curve_idx).ok_or_else(|| defect(NO_ENTRY))?;
            let (u_tight, v_tight_raw) =
                tighten_monotone(cn, sp, tcell, u_slope, v_slope, u_c, hull_v)?;
            u_c = u_tight;
            if !whole {
                let vb = Ivl::from(a) + scell * (v_tight_raw - Ivl::from(a));
                let lo = v_c.lo.max(vb.lo);
                let hi = v_c.hi.min(vb.hi);
                if lo <= hi {
                    v_c = Ivl::new(lo, hi);
                }
            }
            let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
            taylor = piece_of(&fg.cn, u_c, v_c);
        }

        let Some((ku, kv)) = taylor else {
            self.counts.ranged += 1;
            let pr_opt = self.partials_over_lk1(face_idx, u_c, v_c)?;
            let (enc, split) = ranged_from_lk1(self, u_c, v_c, u_slope, b0_c, dv_10_c, pr_opt)?;
            return Ok((enc, split, false));
        };

        // Midpoint box `(u_m, v_m)`.
        let b0_m = match (whole, next) {
            (true, Some(top)) => Ivl::from(top) - Ivl::from(a),
            _ => d_mid[0].y - Ivl::from(a),
        };
        let u_m = Ivl::new(d_mid[0].x.lo.max(hull_u.lo), d_mid[0].x.hi.min(hull_u.hi));
        let vb_m = Ivl::from(a) + Ivl::from(sc) * b0_m;
        let v_m = Ivl::new(vb_m.lo.max(true_v.lo), vb_m.hi.min(true_v.hi));

        // Shared surface partial evaluation for box (order `ord + 1`) and midpoint (order `ord`).
        let Some((pr, Some(pm))) =
            self.piece_partials_pair(face_idx, (ku, kv), u_c, v_c, ord + 1, Some((u_m, v_m, ord)))?
        else {
            if self.definition(face_idx).is_some() {
                // a definition not smooth or not proved over the cell's box (a leader's
                // knot, a part whose rows are not enclosed): its range, which holds across
                // them
                self.counts.ranged += 1;
                let pr_opt = self.partials_over_lk1(face_idx, u_c, v_c)?;
                let (enc, split) = ranged_from_lk1(self, u_c, v_c, u_slope, b0_c, dv_10_c, pr_opt)?;
                return Ok((enc, split, false));
            }
            self.counts.taylor += 1;
            return Ok((Ivl::whole(), true, false));
        };

        // Dedicated scalar/linear fast path for `ord == 1` pure volume (zero `Bs` copies).
        if ord == 1 && weight.quantity == (Quantity::Moment { x: 0, y: 0, z: 0 }) {
            let u_m_slope = d_mid[1].x;
            let fm0 = (weight.density_small(&pm) * u_m_slope * b0_m) * Ivl::from(-1.0);
            let axis = weight.axis;
            let c_axis = Ivl::from(match axis {
                0 => weight.centre[0],
                1 => weight.centre[1],
                _ => weight.centre[2],
            });
            let (ca, cb) = match axis {
                0 => (1usize, 2usize),
                1 => (2, 0),
                _ => (0, 1),
            };
            let pick = |v: V3<Ivl>, c: usize| match c {
                0 => v.x,
                1 => v.y,
                _ => v.z,
            };
            let lin = |da: usize, db: usize, comp: usize| -> (Ivl, Ivl, Ivl) {
                let p0 = pick(pr.at(da, db), comp);
                let pu = pick(pr.at(da + 1, db), comp);
                let pv = pick(pr.at(da, db + 1), comp);
                let cx = add_nz(pu * u_slope, pv * dv_10_c);
                let cy = pv * b0_c;
                (p0, cx, cy)
            };
            let lmul = |a: (Ivl, Ivl, Ivl), b: (Ivl, Ivl, Ivl)| -> (Ivl, Ivl, Ivl) {
                (
                    a.0 * b.0,
                    add_nz(a.0 * b.1, a.1 * b.0),
                    add_nz(a.0 * b.2, a.2 * b.0),
                )
            };
            let lsub = |a: (Ivl, Ivl, Ivl), b: (Ivl, Ivl, Ivl)| -> (Ivl, Ivl, Ivl) {
                (a.0 - b.0, a.1 - b.1, a.2 - b.2)
            };
            let s_ax = lin(0, 0, axis);
            let s_c = (s_ax.0 - c_axis, s_ax.1, s_ax.2);
            let sua = lin(1, 0, ca);
            let sub_ = lin(1, 0, cb);
            let sva = lin(0, 1, ca);
            let svb = lin(0, 1, cb);
            let normal = lsub(lmul(sua, svb), lmul(sub_, sva));
            let g = lmul(s_c, normal);
            let u_p1 = d_box[2].x;
            let b_1 = if whole { IZ } else { v_slope };
            let ub0 = u_slope * b0_c;
            let ub1 = add_nz(u_slope * b_1, u_p1 * b0_c);
            let fr_x = add_nz(g.0 * ub1, g.1 * ub0);
            let fr_y = g.2 * ub0;
            let ax0 = abs_moment(xl, xh, 0);
            let ax1 = abs_moment(xl, xh, 1);
            let ay0 = abs_moment(yl, yh, 0);
            let ay1 = abs_moment(yl, yh, 1);
            let rx = Ivl::new(-fr_x.mag(), fr_x.mag()) * (ax1 * ay0);
            let ry = Ivl::new(-fr_y.mag(), fr_y.mag()) * (ax0 * ay1);
            let wt = rx.hi - rx.lo;
            let ws = ry.hi - ry.lo;
            let sum = fm0 * (xh - xl) * (yh - yl) + rx + ry;
            self.counts.taylor += 1;
            return Ok((sign * sum, wt >= ws, true));
        }

        // General degree `ord` Taylor model path.
        let build_du_dv = |d: &[V3<Ivl>; XORD + 1], sg: Ivl, b0: Ivl, n: usize| -> (Bs, Bs) {
            let mut du = Bs::zero();
            for kk in 1..=n {
                let c = d[kk].x;
                if !is_zero(c) {
                    du.set(kk, 0, c * inverse_factorial(kk));
                }
            }
            let mut dv = Bs::zero();
            dv.set(0, 1, b0);
            if !whole {
                for kk in 1..=n {
                    let c = d[kk].y;
                    if !is_zero(c) {
                        let bk = c * inverse_factorial(kk);
                        dv.set(kk, 0, bk * sg);
                        if kk < n {
                            dv.set(kk, 1, bk);
                        }
                    }
                }
            }
            (du, dv)
        };

        let [x0, y0, z0] = weight.centre;
        let integrand = |p: &SmallPartials, du: &Bs, dv: &Bs, n: usize| -> Option<Bs> {
            let dv_pow = precompute_dv_pow(dv, n);
            let g = if weight.is_area() {
                let sux = compose_component(p, (1, 0), 0, du, &dv_pow, n);
                let suy = compose_component(p, (1, 0), 1, du, &dv_pow, n);
                let suz = compose_component(p, (1, 0), 2, du, &dv_pow, n);
                let svx = compose_component(p, (0, 1), 0, du, &dv_pow, n);
                let svy = compose_component(p, (0, 1), 1, du, &dv_pow, n);
                let svz = compose_component(p, (0, 1), 2, du, &dv_pow, n);
                let nx = suy.mul(&svz, n).sub_n(&suz.mul(&svy, n), n);
                let ny = suz.mul(&svx, n).sub_n(&sux.mul(&svz, n), n);
                let nz = sux.mul(&svy, n).sub_n(&suy.mul(&svx, n), n);
                let mut nn = nx
                    .mul(&nx, n)
                    .add_n(&ny.mul(&ny, n), n)
                    .add_n(&nz.mul(&nz, n), n);
                // the value is a sum of squares: each square enclosed as one (`sq`), not as
                // a product, so a component crossing 0 over the cell adds no negative part
                nn.set(0, 0, sq(nx.at(0, 0)) + sq(ny.at(0, 0)) + sq(nz.at(0, 0)));
                sqrt_series(&nn, n)?
            } else if weight.quantity == (Quantity::Moment { x: 0, y: 0, z: 0 }) {
                // Pure volume only needs the flux axis coordinate and its two normal components
                // (5 compositions instead of 9).
                let (ca, cb, c0) = match weight.axis {
                    0 => (1usize, 2usize, x0),
                    1 => (2, 0, y0),
                    _ => (0, 1, z0),
                };
                let mut s_ax = compose_component(p, (0, 0), weight.axis, du, &dv_pow, n);
                s_ax.set(0, 0, s_ax.at(0, 0) - Ivl::from(c0));
                let sua = compose_component(p, (1, 0), ca, du, &dv_pow, n);
                let sub_ = compose_component(p, (1, 0), cb, du, &dv_pow, n);
                let sva = compose_component(p, (0, 1), ca, du, &dv_pow, n);
                let svb = compose_component(p, (0, 1), cb, du, &dv_pow, n);
                let normal = sua.mul(&svb, n).sub_n(&sub_.mul(&sva, n), n);
                s_ax.mul(&normal, n)
            } else {
                let mut cx = compose_component(p, (0, 0), 0, du, &dv_pow, n);
                let mut cy = compose_component(p, (0, 0), 1, du, &dv_pow, n);
                let mut cz = compose_component(p, (0, 0), 2, du, &dv_pow, n);
                cx.set(0, 0, cx.at(0, 0) - Ivl::from(x0));
                cy.set(0, 0, cy.at(0, 0) - Ivl::from(y0));
                cz.set(0, 0, cz.at(0, 0) - Ivl::from(z0));
                let (ca, cb) = match weight.axis {
                    0 => (1usize, 2usize),
                    1 => (2, 0),
                    _ => (0, 1),
                };
                let sua = compose_component(p, (1, 0), ca, du, &dv_pow, n);
                let sub_ = compose_component(p, (1, 0), cb, du, &dv_pow, n);
                let sva = compose_component(p, (0, 1), ca, du, &dv_pow, n);
                let svb = compose_component(p, (0, 1), cb, du, &dv_pow, n);
                let normal = sua.mul(&svb, n).sub_n(&sub_.mul(&sva, n), n);
                weight.phi_series([&cx, &cy, &cz], n).mul(&normal, n)
            };
            let mut b = Bs::zero();
            for kk in 0..=n {
                b.set(kk, 0, dv.at(kk, 1));
            }
            Some(
                g.mul(&du.dx(n + 1), n)
                    .mul(&b, n)
                    .scale_n(Ivl::from(-1.0), n),
            )
        };

        let (du_c, dv_c) = build_du_dv(&d_box, scell, b0_c, ord + 1);
        let (du_m, dv_m) = build_du_dv(&d_mid, Ivl::from(sc), b0_m, ord);
        let (Some(fr), Some(fm)) = (
            integrand(&pr, &du_c, &dv_c, ord),
            integrand(&pm, &du_m, &dv_m, ord - 1),
        ) else {
            // an area's root not proved analytic over the cell
            self.counts.ranged += 1;
            let pr_opt = self.partials_over_lk1(face_idx, u_c, v_c)?;
            let (enc, split) = ranged_from_lk1(self, u_c, v_c, u_slope, b0_c, dv_10_c, pr_opt)?;
            return Ok((enc, split, false));
        };
        self.counts.taylor += 1;
        let mut mx = [IZ; XORD + 1];
        let mut my = [IZ; XORD + 1];
        let mut ax = [IZ; XORD + 1];
        let mut ay = [IZ; XORD + 1];
        for i in 0..=ord {
            mx[i] = moment(xl, xh, i);
            my[i] = moment(yl, yh, i);
            ax[i] = abs_moment(xl, xh, i);
            ay[i] = abs_moment(yl, yh, i);
        }
        let mut sum = Ivl::from(0.0);
        for d in 0..ord {
            for jj in 0..=d {
                let c = fm.at(d - jj, jj);
                if !is_zero(c) {
                    sum = sum + c * mx[d - jj] * my[jj];
                }
            }
        }
        let (mut wt, mut ws) = (0.0_f64, 0.0_f64);
        for jj in 0..=ord {
            let i = ord - jj;
            let c = fr.at(i, jj);
            if is_zero(c) {
                continue;
            }
            let m = ax[i] * ay[jj];
            // x^i y^j keeps its sign over the cell where both powers are even
            let r = if i % 2 == 0 && jj % 2 == 0 {
                c * m
            } else {
                Ivl::new(-c.mag(), c.mag()) * m
            };
            if i > jj {
                wt += r.hi - r.lo;
            } else if jj > i {
                ws += r.hi - r.lo;
            }
            sum = sum + r;
        }
        let taylor_cell = (sign * sum, wt >= ws);
        if !weight.is_area() {
            return Ok((taylor_cell.0, taylor_cell.1, true));
        }
        // an area's cell near a pole: intersect with the range enclosure
        let pr_range = self.partials_over_lk1(face_idx, u_c, v_c)?;
        let (by_range, range_split) =
            ranged_from_lk1(self, u_c, v_c, u_slope, b0_c, dv_10_c, pr_range)?;
        let (t_cell, _) = taylor_cell;
        let (lo, hi) = (t_cell.lo.max(by_range.lo), t_cell.hi.min(by_range.hi));
        if lo > hi || lo.is_nan() || hi.is_nan() {
            return Ok((t_cell.hull(by_range), taylor_cell.1, true));
        }
        let split = if by_range.hi - by_range.lo < t_cell.hi - t_cell.lo {
            range_split
        } else {
            taylor_cell.1
        };
        Ok((Ivl::new(lo, hi), split, true))
    }

    /// A strip cell's enclosure, `[-w, w]` with `w` its flux's bound, and whether it is
    /// settled: at least half of `int |D|` is the gap's least size over the cell (at its
    /// middle, less the slope's bound times the half length) times its length, which every
    /// cut of it keeps, so cutting it can at most halve that factor. A
    /// real gap between two faces' boundaries (not their rounding) is such a cell: refining
    /// it would spend the budget without deciding. Third, a lower bound of the sum of the
    /// widths of any cut of it into strip cells, `2 |Phi|_least speed_least kept`: each
    /// part's `|Phi|` and speed bounds are at least these least values over this cell, and
    /// its `int |D|` bound at least its own share of `kept` ([`Work::least`]).
    #[cfg(test)]
    fn strip_cell(
        &self,
        strip: usize,
        spans: [usize; 2],
        t: (f64, f64),
        ord: usize,
    ) -> Result<(Ivl, bool, f64)> {
        let (enc, settled, least, _) = self.strip_cell_eval(strip, spans, t, ord)?;
        Ok((enc, settled, least))
    }

    #[allow(clippy::indexing_slicing)]
    fn strip_cell_eval(
        &self,
        strip: usize,
        spans: [usize; 2],
        t: (f64, f64),
        ord: usize,
    ) -> Result<(Ivl, bool, f64, bool)> {
        let tc = 0.5 * (t.0 + t.1);
        let (xl, xh) = (
            Ivl::from(t.0) - Ivl::from(tc),
            Ivl::from(t.1) - Ivl::from(tc),
        );
        let sg_sides = self
            .strips
            .get(strip)
            .ok_or_else(|| defect(NO_ENTRY))?
            .sides;
        let ord = sg_sides
            .iter()
            .fold(ord, |o, &(face, _)| o.min(self.order_cap(face)));

        let build_1d = |d: &[V3<Ivl>; XORD + 1], n: usize| -> ([Ivl; XORD + 1], [Ivl; XORD + 1]) {
            let mut du = [IZ; XORD + 1];
            let mut dv = [IZ; XORD + 1];
            for kk in 1..=n {
                let f = inverse_factorial(kk);
                if !is_zero(d[kk].x) {
                    du[kk] = d[kk].x * f;
                }
                if !is_zero(d[kk].y) {
                    dv[kk] = d[kk].y * f;
                }
            }
            (du, dv)
        };

        let mut over = [[[IZ; XORD + 1]; 3]; 2];
        let mut mid = [[[IZ; XORD + 1]; 3]; 2];
        let mut side_box_uv = [(IZ, IZ); 2];
        let mut side_mid_uv = [(IZ, IZ); 2];
        let mut taylor = ord > 0;
        let mut both_on_piece = true;
        let ld_box = ord.max(1);
        let ld_mid = (ord > 0).then(|| ord - 1);

        if ord <= 1 {
            // Fast compact path for `ord == 0` and `ord == 1` strip cells: uses `lk1` curve
            // and surface evaluators (zero 81-entry stack arrays, zero 2.6 KB `SmallPartials`).
            for (side, &sp) in spans.iter().enumerate() {
                let (face_idx, curve_idx) = sg_sides[side];
                let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
                let cn = self.curves.get(curve_idx).ok_or_else(|| defect(NO_ENTRY))?;
                let (hu, hv) = piece_hull(cn, sp);
                let ([d0, d1], m0) = curve_derivs_span_lk1(cn, sp, t.0, t.1, ord == 1)?;
                let mut u = Ivl::new(d0.x.lo.max(hu.lo), d0.x.hi.min(hu.hi));
                let mut v = Ivl::new(d0.y.lo.max(hv.lo), d0.y.hi.min(hv.hi));
                let um = Ivl::new(m0.x.lo.max(hu.lo), m0.x.hi.min(hu.hi));
                let vm = Ivl::new(m0.y.lo.max(hv.lo), m0.y.hi.min(hv.hi));
                let mut kk = piece_of(&fg.cn, u, v);
                if kk.is_none() {
                    (u, v) = tighten_monotone(cn, sp, Ivl::new(t.0, t.1), d1.x, d1.y, u, v)?;
                    kk = piece_of(&fg.cn, u, v);
                }
                side_box_uv[side] = (u, v);
                side_mid_uv[side] = (um, vm);
                let want_mid = taylor.then_some((um, vm));
                let eval = if let Some(k) = kk {
                    self.piece_partials_lk1(face_idx, k, u, v, want_mid)?
                } else {
                    both_on_piece = false;
                    taylor = false;
                    self.partials_over_lk1(face_idx, u, v)?.map(|p| (p, None))
                };
                let Some(([p00, p10, p01], sm_opt)) = eval else {
                    return Ok((Ivl::whole(), false, 0.0, false));
                };
                over[side][0][0] = p00.x;
                over[side][1][0] = p00.y;
                over[side][2][0] = p00.z;
                over[side][0][1] = add_nz(p10.x * d1.x, p01.x * d1.y);
                over[side][1][1] = add_nz(p10.y * d1.x, p01.y * d1.y);
                over[side][2][1] = add_nz(p10.z * d1.x, p01.z * d1.y);
                if let Some(sm) = sm_opt {
                    mid[side][0][0] = sm.x;
                    mid[side][1][0] = sm.y;
                    mid[side][2][0] = sm.z;
                } else {
                    taylor = false;
                }
            }
        } else {
            for (side, &sp) in spans.iter().enumerate() {
                let (face_idx, curve_idx) = sg_sides[side];
                let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
                let cn = self.curves.get(curve_idx).ok_or_else(|| defect(NO_ENTRY))?;
                let (hu, hv) = piece_hull(cn, sp);
                let (d_box, d_mid) = curve_derivs_span_pair(cn, sp, t.0, t.1, ld_box, ld_mid)?;
                let mut u = Ivl::new(d_box[0].x.lo.max(hu.lo), d_box[0].x.hi.min(hu.hi));
                let mut v = Ivl::new(d_box[0].y.lo.max(hv.lo), d_box[0].y.hi.min(hv.hi));
                let um = Ivl::new(d_mid[0].x.lo.max(hu.lo), d_mid[0].x.hi.min(hu.hi));
                let vm = Ivl::new(d_mid[0].y.lo.max(hv.lo), d_mid[0].y.hi.min(hv.hi));
                let mut kk = piece_of(&fg.cn, u, v);
                if kk.is_none() {
                    (u, v) =
                        tighten_monotone(cn, sp, Ivl::new(t.0, t.1), d_box[1].x, d_box[1].y, u, v)?;
                    kk = piece_of(&fg.cn, u, v);
                }
                side_box_uv[side] = (u, v);
                side_mid_uv[side] = (um, vm);
                let pieces = match kk.filter(|_| taylor) {
                    Some(k) => {
                        match self.piece_partials_pair(
                            face_idx,
                            k,
                            u,
                            v,
                            ord,
                            Some((um, vm, ord - 1)),
                        )? {
                            Some((po, Some(pm))) => Some((po, pm)),
                            _ => None,
                        }
                    }
                    None => None,
                };
                match pieces {
                    Some((po, pm)) => {
                        let (du, dv) = build_1d(&d_box, ord);
                        let (dum, dvm) = build_1d(&d_mid, ord - 1);
                        over[side] = compose_1d(&po, &du, &dv, ord);
                        mid[side] = compose_1d(&pm, &dum, &dvm, ord - 1);
                    }
                    None => {
                        taylor = false;
                        both_on_piece = false;
                        let Some([p00, p10, p01]) = self.partials_over_lk1(face_idx, u, v)? else {
                            return Ok((Ivl::whole(), false, 0.0, false));
                        };
                        over[side][0][0] = p00.x;
                        over[side][1][0] = p00.y;
                        over[side][2][0] = p00.z;
                        over[side][0][1] = add_nz(p10.x * d_box[1].x, p01.x * d_box[1].y);
                        over[side][1][1] = add_nz(p10.y * d_box[1].x, p01.y * d_box[1].y);
                        over[side][2][1] = add_nz(p10.z * d_box[1].x, p01.z * d_box[1].y);
                    }
                }
            }
        }

        let o1 = &over[0];
        let o2 = &over[1];
        let comp = |s: &[[Ivl; XORD + 1]; 3], i: usize| [s[0][i], s[1][i], s[2][i]];
        let diff = |a: [Ivl; 3], b: [Ivl; 3]| [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        // |X_1'| + |D'| and max |x_axis - c_axis| over the cell
        let speed = mag3([
            Ivl::from(mag3(comp(o1, 1))),
            Ivl::from(mag3(diff(comp(o1, 1), comp(o2, 1)))),
            IZ,
        ]);
        // `|Phi|` over the strip: each point of it lies between its sides' points, in the
        // hull of their ranges (the volume's `max |x_axis - c_axis|`)
        let hull = |i: usize| {
            let c = self.weight.centre.get(i).copied();
            let side = |o: &[[Ivl; XORD + 1]; 3]| match (o.get(i), c) {
                (Some(s), Some(c)) => s[0] - Ivl::from(c),
                _ => Ivl::whole(),
            };
            side(o1).hull(side(o2))
        };
        let axis = self.weight.axis;
        let pick_at0 = |s: &[[Ivl; XORD + 1]; 3]| match axis {
            0 => s[0][0],
            1 => s[1][0],
            _ => s[2][0],
        };
        let c_axis = Ivl::from(match axis {
            0 => self.weight.centre[0],
            1 => self.weight.centre[1],
            _ => self.z0,
        });
        let zmax = if self.weight.quantity == (Quantity::Moment { x: 0, y: 0, z: 0 }) {
            (pick_at0(o1) - c_axis)
                .mag()
                .max((pick_at0(o2) - c_axis).mag())
        } else {
            self.weight.phi([hull(0), hull(1), hull(2)]).mag()
        };

        // Centred mean-value fallback when `ord > 0` and a side crossed a knot line.
        let centred = if taylor || ord == 0 {
            None
        } else {
            let mut middle = [[IZ; 3]; 2];
            let mut ok = true;
            for side in 0..2 {
                let (face_idx, _) = sg_sides[side];
                let fg = self.faces.get(face_idx).ok_or_else(|| defect(NO_ENTRY))?;
                let (uc, vc) = side_box_uv[side];
                if breaks_within(&fg.cn.u, fg.cn.p, uc) || breaks_within(&fg.cn.v, fg.cn.q, vc) {
                    ok = false;
                    break;
                }
                let (um, vm) = side_mid_uv[side];
                let Some(p) = self.partials_over_small(face_idx, um, vm, 0)? else {
                    ok = false;
                    break;
                };
                let p0 = p.at(0, 0);
                middle[side] = [p0.x, p0.y, p0.z];
            }
            ok.then(|| diff(middle[0], middle[1]))
        };
        let slope = mag3(diff(comp(o1, 1), comp(o2, 1)));
        // int |D| over the cell
        let gap = if taylor {
            let (m1, m2) = (&mid[0], &mid[1]);
            let mut g = Ivl::from(0.0);
            for i in 0..ord {
                let d = mag3(diff(comp(m1, i), comp(m2, i)));
                g = g + Ivl::from(d) * abs_moment(xl, xh, i);
            }
            let d = mag3(diff(comp(o1, ord), comp(o2, ord)));
            g + Ivl::from(d) * abs_moment(xl, xh, ord)
        } else {
            let range = Ivl::from(mag3(diff(comp(o1, 0), comp(o2, 0)))) * (xh - xl);
            match centred {
                Some(dm) => {
                    let mean =
                        Ivl::from(mag3(dm)) * (xh - xl) + Ivl::from(slope) * abs_moment(xl, xh, 1);
                    if mean.hi < range.hi {
                        mean
                    } else {
                        range
                    }
                }
                None => range,
            }
        };
        let w = Ivl::from(zmax) * Ivl::from(speed) * gap;
        let least_sum = |d: [Ivl; 3]| {
            d.iter()
                .fold(Ivl::from(0.0), |sum, c| sum + Ivl::from(c.mig()))
                .lo
        };
        let half = xl.mag().max(xh.mag());
        let at_middle = |d: [Ivl; 3]| {
            (Ivl::from(least_sum(d)) - Ivl::from(slope) * Ivl::from(half))
                .lo
                .max(0.0)
        };
        let least = if taylor {
            at_middle(diff(comp(&mid[0], 0), comp(&mid[1], 0)))
        } else {
            let range = least_sum(diff(comp(o1, 0), comp(o2, 0)));
            centred.map_or(range, |dm| range.max(at_middle(dm)))
        };
        let kept = (Ivl::from(least) * (xh - xl)).lo;
        let settled = kept + kept >= gap.hi;
        let phi_least = if self.weight.quantity == (Quantity::Moment { x: 0, y: 0, z: 0 }) {
            (pick_at0(o1) - c_axis)
                .mig()
                .max((pick_at0(o2) - c_axis).mig())
        } else {
            self.weight.phi([hull(0), hull(1), hull(2)]).mig()
        };
        let speed_least = least_sum(comp(o1, 1));
        let at_least = Ivl::from(2.0)
            * Ivl::from(phi_least)
            * Ivl::from(speed_least)
            * Ivl::from(kept.max(0.0));
        let at_least = if at_least.lo.is_finite() {
            at_least.lo.max(0.0)
        } else {
            0.0
        };
        let can_promote = if ord == 0 {
            both_on_piece && w.hi.is_finite()
        } else {
            taylor
        };
        Ok((Ivl::new(-w.hi, w.hi), settled, at_least, can_promote))
    }

    /// The enclosure: the cells' sum and the fixed terms, in insertion order.
    fn total(&self) -> Ivl {
        if self.weight.is_area() {
            return self.fixed + self.area_cells();
        }
        let mut sum = self.fixed;
        for (it, alive) in self.items.iter().zip(&self.alive) {
            if *alive {
                sum = sum + it.enc;
            }
        }
        sum
    }

    /// The area's cells: each face's sum (its area times the winding of its loops, +1 or
    /// -1), by its magnitude, summed in face order.
    fn area_cells(&self) -> Ivl {
        let mut per_face = vec![Ivl::from(0.0); self.faces.len()];
        for (it, alive) in self.items.iter().zip(&self.alive) {
            if !*alive {
                continue;
            }
            let Kind::Sweep { piece, .. } = it.kind else {
                continue;
            };
            let face = self.pieces.get(piece).map(|p| p.face);
            match face.and_then(|f| per_face.get_mut(f)) {
                Some(s) => *s = *s + it.enc,
                None => return Ivl::whole(),
            }
        }
        per_face
            .into_iter()
            .fold(Ivl::from(0.0), |sum, s| sum + abs_ivl(s))
    }

    /// The enclosure in two parts: the sum of the cells still refined, and the half width
    /// of the rest (the settled strip cells and the fixed terms, each `[-w, w]`), rounded
    /// up.
    fn parts(&self) -> (Ivl, f64) {
        if self.weight.is_area() {
            // no strip cells: every cell is still refined
            return (self.area_cells(), Ivl::from(self.fixed.hi).hi);
        }
        let mut rest = Ivl::from(0.0);
        let mut still = Ivl::from(self.fixed.hi);
        for (it, alive) in self.items.iter().zip(&self.alive) {
            if !*alive {
                continue;
            }
            if it.settled {
                still = still + Ivl::from(it.enc.hi);
            } else {
                rest = rest + it.enc;
            }
        }
        (rest, still.hi)
    }

    /// A lower bound, rounded down, of the width of every enclosure summed from now on: the
    /// fixed terms' width and each live cell's least width however it is cut ([`Item`]'s
    /// `least`). Each enclosure summed, now or earlier, is a sum whose strip cells and fixed
    /// terms are symmetric about 0 and hold this much width between them (a cut cell's bound
    /// is at least its parts' least widths: its `|Phi|`, speed and `int |D|` bounds are at
    /// least theirs), and the rest of it holds the volume less the strips' true sum, the same
    /// for each: so the intersection of them all is at least this wide too.
    fn least(&self) -> f64 {
        let mut sum = Ivl::from(self.fixed.hi) - Ivl::from(self.fixed.lo);
        for (it, alive) in self.items.iter().zip(&self.alive) {
            if *alive {
                sum = sum + Ivl::from(it.least);
            }
        }
        if sum.lo.is_finite() {
            sum.lo.max(0.0)
        } else {
            0.0
        }
    }

    /// Refines the widest cell, one bisection at a time, until `done` holds of the
    /// enclosure ([`EnclosureStop::Reached`]), `hopeless` of its parts ([`Work::parts`]: no
    /// refining can make `done` hold; [`EnclosureStop::Settled`]), the least width
    /// ([`Work::least`]) is past every width `asked` of an enclosure inside the enclosure
    /// (`None`: `done` is not a width) while the enclosure is at most that least width plus
    /// the least width asked ([`EnclosureStop::Floor`]), the refinement budget is spent, or
    /// no cell is left to cut. The result is the
    /// intersection of every enclosure summed (each holds the volume): rounding that grows
    /// faster than the cells shrink does not widen it. Two enclosures that do not overlap mean
    /// one of them is not sound, which no cell's construction allows: a defect
    /// ([`MassFailure::Defect`]) then, not an enclosure (no input is known to reach it).
    fn refine(
        &mut self,
        done: impl Fn(Ivl) -> bool,
        hopeless: impl Fn(Ivl, f64) -> bool,
        asked: impl Fn(Ivl) -> Option<Ivl>,
    ) -> Result<VolumeEnclosure> {
        let out = |w: &Self, best: Ivl, stop: EnclosureStop| -> Result<VolumeEnclosure> {
            let e = intersect(w.total(), best)?;
            let (_, still) = w.parts();
            Ok(VolumeEnclosure {
                lo: e.lo,
                hi: e.hi,
                floor: (Ivl::from(still) + Ivl::from(still)).hi,
                least: w.least(),
                stop,
                counts: w.counts,
            })
        };
        let start = self.counts.cells;
        let limit = start.saturating_add(self.budget);
        // running sums in f64 say when to sum the enclosure in intervals again: when they
        // look done, or every quarter of the work list's length. For non-area enclosures we
        // track infinite cells apart from `(lo, hi)` so replacing an unbounded cell never
        // leaves `(lo, hi)` as `NaN` for a quarter of the work list.
        let total = self.total();
        let is_area = self.weight.is_area();
        let (mut lo, mut hi, mut inf_count) = if is_area {
            (total.lo, total.hi, 0usize)
        } else {
            let mut f_lo = self.fixed.lo;
            let mut f_hi = self.fixed.hi;
            let mut inf = usize::from(!(f_lo.is_finite() && f_hi.is_finite()));
            if inf > 0 {
                f_lo = 0.0;
                f_hi = 0.0;
            }
            for (it, alive) in self.items.iter().zip(&self.alive) {
                if *alive {
                    if it.enc.lo.is_finite() && it.enc.hi.is_finite() {
                        f_lo += it.enc.lo;
                        f_hi += it.enc.hi;
                    } else {
                        inf += 1;
                    }
                }
            }
            (f_lo, f_hi, inf)
        };
        // the intersection of the enclosures summed so far
        let mut best = total;
        let mut checked = self.counts.cells;
        let mut next_check = 0usize;
        loop {
            let looks_done = if is_area {
                done(Ivl::new(lo, hi))
            } else {
                inf_count == 0 && done(Ivl::new(lo, hi))
            };
            let due = self.counts.cells >= next_check
                || (looks_done && self.counts.cells >= checked + 16);
            if due {
                let total = self.total();
                best = intersect(total, best)?;
                if done(best) {
                    return out(self, best, EnclosureStop::Reached);
                }
                let (rest, still) = self.parts();
                if hopeless(rest, still) {
                    return out(self, best, EnclosureStop::Settled);
                }
                // every enclosure from now on is inside `best` and at least `least` wide: past
                // every width asked, `done` holds of none of them, and once `best` is within
                // the width asked of `least` no refinement can narrow it by more than that
                let least = self.least();
                if let Some(a) = asked(best) {
                    if least > a.hi && (Ivl::from(width(best)) - Ivl::from(least)).hi <= a.lo {
                        return out(self, best, EnclosureStop::Floor);
                    }
                }
                if is_area || inf_count == 0 {
                    (lo, hi) = (total.lo, total.hi);
                }
                checked = self.counts.cells;
                next_check = self.counts.cells + (self.items.len() / 4).max(64);
            }
            if self.counts.cells >= limit {
                return out(self, best, EnclosureStop::Budget);
            }
            let Some((_, Reverse(i))) = self.heap.pop() else {
                return out(self, best, EnclosureStop::Exhausted);
            };
            let Some(it) = self.items.get(i).copied() else {
                continue;
            };
            if it.settled {
                continue; // a gap no cut narrows: kept as it is
            }
            if it.promote && it.order < ORDER {
                // evaluated again at a higher order before it is cut
                if let Some(a) = self.alive.get_mut(i) {
                    *a = false;
                }
                if is_area || (it.enc.lo.is_finite() && it.enc.hi.is_finite()) {
                    lo -= it.enc.lo;
                    hi -= it.enc.hi;
                } else {
                    inf_count = inf_count.saturating_sub(1);
                }
                let next_order = if it.order == 0 && PROMOTE_STEP {
                    FIRST_ORDER
                } else {
                    ORDER
                };
                let keep_promote = next_order < ORDER;
                self.push(Item {
                    order: next_order,
                    promote: keep_promote,
                    prior: it.enc,
                    ..it
                })?;
                if !keep_promote {
                    if let Some(n) = self.items.last_mut() {
                        // a cut halves the cell, so the full order pays for its halves only where it
                        // narrowed this cell at least as much
                        let paid = width(n.enc).partial_cmp(&(0.5 * width(it.enc)))
                            != Some(core::cmp::Ordering::Greater);
                        n.child_order = if paid { ORDER } else { FIRST_ORDER };
                    }
                }
                if let Some(n) = self.items.last() {
                    if is_area || (n.enc.lo.is_finite() && n.enc.hi.is_finite()) {
                        lo += n.enc.lo;
                        hi += n.enc.hi;
                    } else {
                        inf_count += 1;
                    }
                }
                continue;
            }
            if it.depth >= MAX_DEPTH {
                continue; // kept as it is
            }
            let tm = 0.5 * (it.t.0 + it.t.1);
            let sm = 0.5 * (it.s.0 + it.s.1);
            let can_t = it.t.0 < tm && tm < it.t.1;
            let can_s = it.s.0 < sm && sm < it.s.1 && matches!(it.kind, Kind::Sweep { .. });
            // an unbounded cell (weights not proved positive over its box) is cut along t
            // and sigma in turn: its box shrinks in both, whichever its size depends on
            let split_t = if (it.enc.hi - it.enc.lo).is_finite() {
                it.split_t
            } else {
                it.depth % 2 == 0
            };
            let child_promote = it.child_order < ORDER;
            let children = if can_t && (split_t || !can_s) {
                [(it.t.0, tm), (tm, it.t.1)].map(|t| Item {
                    t,
                    depth: it.depth + 1,
                    order: it.child_order,
                    promote: child_promote,
                    prior: WHOLE,
                    ..it
                })
            } else if can_s {
                [(it.s.0, sm), (sm, it.s.1)].map(|s| Item {
                    s,
                    depth: it.depth + 1,
                    order: it.child_order,
                    promote: child_promote,
                    prior: WHOLE,
                    ..it
                })
            } else {
                continue; // a cell of single parameters: kept as it is
            };
            // both children need an evaluation; with one left, stop at the budget
            if self.counts.cells.saturating_add(2) > self.cap {
                return out(self, best, EnclosureStop::Budget);
            }
            if let Some(a) = self.alive.get_mut(i) {
                *a = false;
            }
            if is_area || (it.enc.lo.is_finite() && it.enc.hi.is_finite()) {
                lo -= it.enc.lo;
                hi -= it.enc.hi;
            } else {
                inf_count = inf_count.saturating_sub(1);
            }
            for c in children {
                self.push(c)?;
                if let Some(n) = self.items.last() {
                    if is_area || (n.enc.lo.is_finite() && n.enc.hi.is_finite()) {
                        lo += n.enc.lo;
                        hi += n.enc.hi;
                    } else {
                        inf_count += 1;
                    }
                }
            }
        }
    }
}

/// `{|x| : x in a}`.
fn abs_ivl(a: Ivl) -> Ivl {
    if a.lo >= 0.0 {
        a
    } else if a.hi <= 0.0 {
        Ivl::new(-a.hi, -a.lo)
    } else {
        Ivl::new(0.0, a.mag())
    }
}

/// The intersection of two enclosures of the volume; a defect
/// ([`MassFailure::Defect`]) where they do not overlap (one of them is not sound).
fn intersect(a: Ivl, b: Ivl) -> Result<Ivl> {
    let (lo, hi) = (a.lo.max(b.lo), a.hi.min(b.hi));
    if lo <= hi {
        Ok(Ivl::new(lo, hi))
    } else {
        Err(defect(
            "two enclosures of the volume do not overlap, though each is proved to hold it, \
             so one of them is not sound",
        ))
    }
}

/// The evenly spaced points [`crossings`] samples a curve's coordinates at over `(a, z)`.
const CROSSING_SAMPLES: usize = 16;

/// Appends all crossings of curve `cn` (on span `s` over `(a, z)`) with the strictly
/// ascending surface knot lines `lines_u` and `lines_v`, binary-searching to visit only
/// knots strictly inside the curve span's control-point hull.
///
/// The curve is evaluated at its [`CROSSING_SAMPLES`] `+ 1` sample points once, for every
/// line (#22808): the samples depend on `(a, z)` alone, not on the line, and a strip's cut
/// `(a, z)` is a part of its span, whose hull can hold every knot line of the surface (a
/// rail's straight pcurve along a round's whole length crosses all of them, one in each
/// cut). A line no two samples lie strictly on either side of has no sign change between
/// them, which is all [`crossings`] looks for, so only the lines strictly between the
/// samples' least and greatest coordinate are visited; the crossings are those of every
/// line in the hull.
fn add_knot_crossings(
    cn: &NurbsCurve,
    s: usize,
    a: f64,
    z: f64,
    lines_u: &[f64],
    lines_v: &[f64],
    out: &mut Vec<f64>,
) -> Result<()> {
    let (hull_u, hull_v) = piece_hull(cn, s);
    add_knot_crossings_with_hull(cn, s, a, z, hull_u, hull_v, lines_u, lines_v, out)
}

#[allow(clippy::too_many_arguments)]
fn add_knot_crossings_with_hull(
    cn: &NurbsCurve,
    s: usize,
    a: f64,
    z: f64,
    hull_u: Ivl,
    hull_v: Ivl,
    lines_u: &[f64],
    lines_v: &[f64],
    out: &mut Vec<f64>,
) -> Result<()> {
    // Check the piece's control hull against the surface knot lines FIRST: spans that do not
    // touch any interior surface knot line skip curve evaluation completely.
    let any_u = hull_u.lo < hull_u.hi
        && lines_u.partition_point(|&x| x <= hull_u.lo)
            < lines_u.partition_point(|&x| x < hull_u.hi);
    let any_v = hull_v.lo < hull_v.hi
        && lines_v.partition_point(|&x| x <= hull_v.lo)
            < lines_v.partition_point(|&x| x < hull_v.hi);
    if !any_u && !any_v {
        return Ok(());
    }
    // Only when the piece hull spans a surface knot line do we enclose `[a, z]` to tighten it.
    let ([p, _], _) = curve_derivs_span_lk1(cn, s, a, z, false)?;
    let within = |h: Ivl, e: Ivl| Ivl::new(h.lo.max(e.lo), h.hi.min(e.hi));
    let (hu, hv) = (within(hull_u, p.x), within(hull_v, p.y));
    let mut samples: Option<Vec<(f64, [f64; 2])>> = None;
    for (c, lines, h, active) in [(0usize, lines_u, hu, any_u), (1, lines_v, hv, any_v)] {
        if !active || h.lo.partial_cmp(&h.hi) != Some(core::cmp::Ordering::Less) {
            continue;
        }
        let lo_idx = lines.partition_point(|&x| x <= h.lo);
        let hi_idx = lines.partition_point(|&x| x < h.hi);
        let Some(slice) = lines.get(lo_idx..hi_idx) else {
            continue;
        };
        if slice.is_empty() {
            continue;
        }
        let taken = match samples.take() {
            Some(x) => x,
            None => crossing_samples(cn, s, a, z)?,
        };
        for &line in lines_between(slice, &taken, c) {
            crossings(cn, s, a, z, c, line, &taken, out)?;
        }
        samples = Some(taken);
    }
    Ok(())
}

/// The lines of the ascending `lines` strictly between the least and the greatest of the
/// samples' coordinate `c` (every line where a sample's is not finite: no line is then known
/// to lie on one side of them all). A line at or past every sample's coordinate has no
/// strict sign change between two samples, all [`crossings`] looks for.
fn lines_between<'l>(lines: &'l [f64], samples: &[(f64, [f64; 2])], c: usize) -> &'l [f64] {
    let at = |x: &(f64, [f64; 2])| x.1.get(c).copied().unwrap_or(f64::NAN);
    if !samples.iter().all(|x| at(x).is_finite()) {
        return lines;
    }
    let least = samples.iter().map(at).fold(f64::INFINITY, f64::min);
    let most = samples.iter().map(at).fold(f64::NEG_INFINITY, f64::max);
    let lo = lines.partition_point(|&x| x <= least);
    let hi = lines.partition_point(|&x| x < most);
    lines.get(lo..hi).unwrap_or(&[])
}

/// The curve's sample parameters over `(a, z)` for [`crossings`], each with the middles
/// of its point's enclosed coordinates `(u, v)`.
fn crossing_samples(cn: &NurbsCurve, s: usize, a: f64, z: f64) -> Result<Vec<(f64, [f64; 2])>> {
    let mut out = Vec::new();
    for i in 0..=CROSSING_SAMPLES {
        let t = if i == 0 {
            a
        } else if i == CROSSING_SAMPLES {
            z
        } else {
            a + (z - a) * (i as f64) / (CROSSING_SAMPLES as f64)
        };
        if let Some((u, v)) = curve_eval_f64(cn, s, t) {
            out.push((t, [u, v]));
        } else {
            let ([p, _], _) = curve_derivs_span_lk1(cn, s, t, t, false)?;
            out.push((t, [p.x.mid(), p.y.mid()]));
        }
    }
    Ok(out)
}

/// The parameters in `(a, z)` where the curve's coordinate `c` (0: u, 1: v) on span `s`
/// crosses `line`, located by sign changes between the evenly spaced `samples`
/// ([`crossing_samples`]) and bisection.
/// Each crossing is bracketed by two cuts `(tl, tr)` whose certified point enclosures lie
/// on opposite sides of `line`, leaving only a machine-epsilon cell straddling the knot
/// line while both adjacent cells stay inside one surface piece and take Taylor models at
/// once.
#[allow(clippy::too_many_arguments)]
fn crossings(
    cn: &NurbsCurve,
    s: usize,
    a: f64,
    z: f64,
    c: usize,
    line: f64,
    samples: &[(f64, [f64; 2])],
    out: &mut Vec<f64>,
) -> Result<()> {
    let (hu, hv) = piece_hull(cn, s);
    let h = if c == 0 { hu } else { hv };
    if !(h.lo < line && line < h.hi) {
        return Ok(());
    }
    let eval = |t: f64| -> Result<Ivl> {
        let ([p, _], _) = curve_derivs_span_lk1(cn, s, t, t, false)?;
        Ok(if c == 0 { p.x } else { p.y })
    };
    // Root search uses fast scalar evaluation; the bracket endpoints `(tl, tr)` below are
    // still verified with certified interval enclosures `eval(tl)` / `eval(tr)`.
    let at = |t: f64| -> Result<f64> {
        if let Some((u, v)) = curve_eval_f64(cn, s, t) {
            return Ok((if c == 0 { u } else { v }) - line);
        }
        Ok(eval(t)?.mid() - line)
    };
    let sampled = |x: &(f64, [f64; 2])| (x.0, x.1.get(c).copied().unwrap_or(f64::NAN) - line);
    let mut points = samples.iter().map(sampled);
    let Some((mut t0, mut f0)) = points.next() else {
        return Ok(());
    };
    for (t1, f1) in points {
        if f0 * f1 < 0.0 {
            let (mut lo, mut hi, mut flo) = (t0, t1, f0);
            for _ in 0..64 {
                let m = 0.5 * (lo + hi);
                if !(lo < m && m < hi) {
                    break;
                }
                let fm = at(m)?;
                if fm * flo <= 0.0 {
                    hi = m;
                } else {
                    lo = m;
                    flo = fm;
                }
            }
            let on_side = |v: Ivl, below: bool| if below { v.hi <= line } else { v.lo >= line };
            let below_left = flo < 0.0;
            let mut tl = lo;
            let mut step = (hi - lo).max(f64::EPSILON * (1.0 + lo.abs()));
            for _ in 0..16 {
                if on_side(eval(tl)?, below_left) {
                    break;
                }
                let cand = tl - step;
                if !(a < cand && cand < tl) {
                    tl = lo;
                    break;
                }
                tl = cand;
                step *= 2.0;
            }
            let mut tr = hi;
            let mut step = (hi - lo).max(f64::EPSILON * (1.0 + hi.abs()));
            for _ in 0..16 {
                if on_side(eval(tr)?, !below_left) {
                    break;
                }
                let cand = tr + step;
                if !(tr < cand && cand < z) {
                    tr = hi;
                    break;
                }
                tr = cand;
                step *= 2.0;
            }
            if a < tl && tl < z {
                out.push(tl);
            }
            if a < tr && tr < z && tr != tl {
                out.push(tr);
            }
        }
        if f1 != 0.0 || f0 == 0.0 {
            t0 = t1;
            f0 = f1;
        }
    }
    Ok(())
}

/// A bound on the 3D length of the uv box where it lies on the net's first or last knot in
/// one direction (`None` elsewhere). On that side the surface is the rational curve of the
/// side's control points `P_i` supported on the intersected spans: with them in a box of
/// diameter `delta`, its derivative
/// `sum (N_i w_i)' (P_i - C) / W` is at most `sum |N_i'| max w delta / min w`, and
/// `sum |N_i'| <= 2 p / h` on a knot span of length `h` (each `N_i'` is two terms of
/// `p / (u_(i+p) - u_i)` times a basis function of degree `p - 1`). At a pole, where the
/// points are one point to rounding, the bound is of the order of rounding. A box off the
/// side by rounding (a trim's end a few units in the last place from the knot) adds its
/// distance times the mixed partial over the box between.
fn side_length(cn: &Nurbs, u: Ivl, v: Ivl) -> Option<Ivl> {
    let (u, v, across) = on_side(cn, u, v)?;
    let along = side_speed_bound(cn, u, v)?;
    // off the side by `d` (rounding): the speed along it grows by at most `d` times the
    // mixed partial over the box between
    let between = |x: Ivl, k: f64| Ivl::new(x.lo.min(k), x.hi.max(k));
    let (bu, bv, off, extent) = match across {
        Across::V(k) => (u, between(v, k), (v, k), width(u)),
        Across::U(k) => (between(u, k), v, (u, k), width(v)),
    };
    let d = (off.0.lo - off.1).abs().max((off.0.hi - off.1).abs());
    let mixed = if d > 0.0 {
        // (`None` for a box past the finite numbers or weights not proved positive: the
        // caller then bounds the length by the partials over the box)
        let p = partials_over(cn, bu, bv, 2).ok()??.at(1, 1);
        Ivl::from(mag3([p.x, p.y, p.z])) * Ivl::from(d) * Ivl::from(extent)
    } else {
        Ivl::from(0.0)
    };
    Some(along + mixed)
}

/// Which side of the net a box lies on to within rounding (`1e-12` of the knot's size):
/// the box, and the side's knot in the direction across it.
fn on_side(cn: &Nurbs, u: Ivl, v: Ivl) -> Option<(Ivl, Ivl, Across)> {
    let near = |x: Ivl, k: f64| {
        let tol = 1e-12 * (1.0 + k.abs());
        (x.lo - k).abs() <= tol && (x.hi - k).abs() <= tol
    };
    let (v0, v1) = (knot(&cn.v, cn.q as isize), knot(&cn.v, cn.nv as isize));
    let (u0, u1) = (knot(&cn.u, cn.p as isize), knot(&cn.u, cn.nu as isize));
    let side = [(v, v0, true), (v, v1, true), (u, u0, false), (u, u1, false)]
        .into_iter()
        .find(|&(x, k, _)| near(x, k))?;
    Some((
        u,
        v,
        if side.2 {
            Across::V(side.1)
        } else {
            Across::U(side.1)
        },
    ))
}

/// The direction across a side of the net, with the side's knot.
#[derive(Clone, Copy)]
enum Across {
    /// The side is the u line at this v knot.
    V(f64),
    /// The side is the v line at this u knot.
    U(f64),
}

/// The bound of [`side_length`] on the side itself.
fn side_speed_bound(cn: &Nurbs, u: Ivl, v: Ivl) -> Option<Ivl> {
    let point = |i: usize, j: usize| -> Option<([Ivl; 3], f64)> {
        let at = |c: usize| cn.pw.get(4 * (i * cn.nv + j) + c).copied();
        let w = at(3)?;
        let d = |c: usize| at(c).map(|x| Ivl::from(x) / Ivl::from(w));
        Some(([d(0)?, d(1)?, d(2)?], w))
    };
    let (_, _, across) = on_side(cn, u, v)?;
    let (v0, v1) = (knot(&cn.v, cn.q as isize), knot(&cn.v, cn.nv as isize));
    let (u0, u1) = (knot(&cn.u, cn.p as isize), knot(&cn.u, cn.nu as isize));
    // the side's control points, and the direction along it: its knots, degree, count and
    // the box's range
    let on = |k: f64| match across {
        Across::V(x) | Across::U(x) => x == k,
    };
    let (pts, knots, p, n, along): (Vec<_>, &[f64], usize, usize, Ivl) =
        if matches!(across, Across::V(_)) && on(v0) {
            (
                (0..cn.nu).map(|i| point(i, 0)).collect(),
                &cn.u,
                cn.p,
                cn.nu,
                u,
            )
        } else if matches!(across, Across::V(_)) && on(v1) {
            (
                (0..cn.nu)
                    .map(|i| point(i, cn.nv.saturating_sub(1)))
                    .collect(),
                &cn.u,
                cn.p,
                cn.nu,
                u,
            )
        } else if matches!(across, Across::U(_)) && on(u0) {
            (
                (0..cn.nv).map(|j| point(0, j)).collect(),
                &cn.v,
                cn.q,
                cn.nv,
                v,
            )
        } else if matches!(across, Across::U(_)) && on(u1) {
            (
                (0..cn.nv)
                    .map(|j| point(cn.nu.saturating_sub(1), j))
                    .collect(),
                &cn.v,
                cn.q,
                cn.nv,
                v,
            )
        } else {
            return None;
        };
    // Only the control points of basis functions supported on the
    // intersected knot spans can contribute to this part of the side.
    // Their convex hull and weight extrema suffice for the derivative
    // bound. Outside the knot domain the convex hull argument does not
    // apply; leave that case to the partial-derivative enclosure.
    if !(along.lo.is_finite()
        && along.hi.is_finite()
        && along.lo >= knot(knots, p as isize)
        && along.hi <= knot(knots, n as isize)
        && along.lo <= along.hi)
    {
        return None;
    }
    let first_span = span(knots, p, n, along.lo);
    let last_span = span(knots, p, n, along.hi);
    let first_point = first_span.checked_sub(p)?;
    let count = last_span.checked_sub(first_point)?.checked_add(1)?;
    let mut hull: Option<[Ivl; 3]> = None;
    let (mut wmin, mut wmax) = (f64::INFINITY, 0.0_f64);
    for q in pts.into_iter().skip(first_point).take(count) {
        let (x, w) = q?;
        hull = Some(match hull {
            None => x,
            Some(h) => [h[0].hull(x[0]), h[1].hull(x[1]), h[2].hull(x[2])],
        });
        wmin = wmin.min(w);
        wmax = wmax.max(w);
    }
    let h = hull?;
    let delta = mag3([
        Ivl::from(width(h[0])),
        Ivl::from(width(h[1])),
        Ivl::from(width(h[2])),
    ]);
    // the shortest knot span the range meets
    let mut shortest = f64::INFINITY;
    for k in first_span..=last_span {
        let len = knot(knots, k as isize + 1) - knot(knots, k as isize);
        if len > 0.0 {
            shortest = shortest.min(len);
        }
    }
    let ok = wmin > 0.0 && shortest.is_finite() && delta.is_finite();
    if !ok {
        return None;
    }
    let speed = Ivl::from(2.0 * p as f64) / Ivl::from(shortest) * Ivl::from(wmax) / Ivl::from(wmin)
        * Ivl::from(delta);
    Some(speed * Ivl::from(width(along)))
}

/// The straight uv segment from `a` to `z` as a degree 1 curve on `[0, 1]`.
fn segment(a: [f64; 2], z: [f64; 2]) -> Result<NurbsCurve> {
    let ok = a.iter().chain(&z).all(|x| x.is_finite());
    if !ok {
        return Err(SolidError::invalid_input(
            OP,
            "a loop's end that is not finite",
        ));
    }
    Ok(NurbsCurve {
        p: 1,
        n: 2,
        u: vec![0.0, 0.0, 1.0, 1.0],
        pw: vec![a[0], a[1], 0.0, 1.0, z[0], z[1], 0.0, 1.0],
    })
}

/// An edge use's pcurve as NURBS data, made first where it is missing (as the integrator's
/// trim boundary makes it).
fn pcurve(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<NurbsCurve> {
    let fetch =
        crate::topology::edgeuse::p3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?;
    fetch.status?;
    let c = crate::topology::edgeuse::p1::uv_trim_curve(b, eu)?
        .0
        .ok_or_else(|| {
            null_defect("the edge use has no pcurve just after it was made where it was missing")
        })?;
    let bs: &BSplineCurve = c.b_spline_base().ok_or(SolidError::Unsupported {
        operation: OP,
        reason: "a pcurve with no NURBS form",
    })?;
    NurbsCurve::of(bs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_side_length_uses_only_active_control_points() {
        // A short linear span followed by a long one. The far control
        // point must not enter the length bound on the first span.
        for (w1, w2) in [(1.0, 1.0), (2.0, 0.001)] {
            let xs = [0.0, 1e-6, 400.0];
            let ws = [1.0, w1, w2];
            let net = Nurbs {
                p: 1,
                q: 1,
                nu: 3,
                nv: 2,
                u: vec![0.0, 0.0, 1e-6, 1.0, 1.0],
                v: vec![0.0, 0.0, 1.0, 1.0],
                pw: xs
                    .iter()
                    .zip(ws)
                    .flat_map(|(&x, w)| [x * w, 0.0, 0.0, w, x * w, w, 0.0, w])
                    .collect(),
            };
            let u = Ivl::new(0.25e-6, 0.75e-6);
            let position = |t: f64| 1e-6 * t * w1 / (1.0 - t + t * w1);
            let exact = position(0.75) - position(0.25);
            for side in [0.0, 1.0] {
                let bound = side_length(&net, u, Ivl::from(side)).unwrap();
                assert!(
                    bound.hi >= exact && bound.hi <= 3e-6,
                    "{bound:?}, exact={exact}"
                );
            }
            let crossed = side_length(&net, Ivl::new(0.5e-6, 0.5), Ivl::from(0.0)).unwrap();
            let t = (0.5 - 1e-6) / (1.0 - 1e-6);
            let x = (1e-6 * w1 * (1.0 - t) + 400.0 * w2 * t) / (w1 * (1.0 - t) + w2 * t);
            assert!(crossed.hi >= x - position(0.5), "{crossed:?}");
            assert!(side_speed_bound(&net, Ivl::new(-0.1, 0.5), Ivl::from(0.0)).is_none());
        }
    }

    /// The relative stop test holds only of a finite enclosure within `rel` of its
    /// magnitude: an unbounded one (a cell enclosed to the whole line, where `inf <= inf`)
    /// or one with a NaN end never counts as reached.
    #[test]
    fn the_relative_stop_needs_a_finite_enclosure() {
        let done = within(1e-2);
        assert!(done(Ivl::new(99.5, 100.0)));
        assert!(!done(Ivl::new(98.0, 100.0)));
        assert!(!done(Ivl::whole()));
        assert!(!done(Ivl::new(1.0, f64::INFINITY)));
        assert!(!done(Ivl::new(f64::NEG_INFINITY, -1.0)));
        assert!(!done(Ivl::new(f64::NAN, 1.0)));
    }

    /// A sheet's faces, void on both sides, have area enclosures, positive whichever use
    /// of each face is upward, face by face and over the whole sheet, though they bound no
    /// volume: the volume is still refused.
    #[test]
    fn a_sheet_face_has_an_area_enclosure() {
        use crate::primitive::api_curves::create_line_segment;
        let mut k = Kernel::default();
        // a 3 x 3 square and, apart from it, a 2 x 2 one: areas 9 and 4
        let squares = [(0.0, 3.0), (4.0, 2.0)];
        let mut curves: Vec<crate::curve::curve::Curve> = Vec::new();
        for (x0, s) in squares {
            let pts = [[x0, 0.0], [x0 + s, 0.0], [x0 + s, s], [x0, s]];
            for i in 0..4 {
                let (a, c) = (pts[i], pts[(i + 1) % 4]);
                curves.push(
                    create_line_segment(Point3::new(a[0], a[1], 0.0), Point3::new(c[0], c[1], 0.0))
                        .unwrap()
                        .into(),
                );
            }
        }
        let mut b = crate::primitive::api_trim_ops::create_planar_faces(&mut k, &curves).unwrap();
        let faces = crate::topology::brep::p1::faces(&b, None).unwrap();
        assert_eq!(faces.len(), 2);
        let holds = |e: &VolumeEnclosure, a: f64| {
            assert!(
                e.lo > 0.0 && e.lo <= a && a <= e.hi,
                "[{}, {}] for {a}",
                e.lo,
                e.hi
            );
            assert!(e.hi - e.lo <= 1e-8 * a, "[{}, {}] for {a}", e.lo, e.hi);
        };
        for flip in [None, Some(0), Some(1)] {
            if let Some(i) = flip {
                crate::topology::face::p1::flip_face_orientation(&mut b, faces[i]).unwrap();
            }
            let mut areas = [0.0; 2];
            for (i, &f) in faces.iter().enumerate() {
                let e = enclose_face_area_relative(&k, &mut b, &[f], 1e-9).unwrap();
                areas[i] = (e.lo + e.hi) / 2.0;
                let a = if (areas[i] - 9.0).abs() < 1.0 {
                    9.0
                } else {
                    4.0
                };
                holds(&e, a);
            }
            assert!((areas[0] - areas[1]).abs() > 1.0, "{areas:?}");
            let whole = enclose_quantity(&k, &mut b, Quantity::Area, 1e-8).unwrap();
            holds(&whole, 13.0);
        }
        assert!(enclose_volume(&k, &mut b, 1e-6).is_err());
    }

    /// The cylinder r 2, h 5, its side moved along x by `shift`.
    fn cylinder_side_moved(k: &mut Kernel, shift: f64) -> Brep {
        let mut b = crate::primitive::api_primitives::create_cylinder(
            k,
            Point3::new(0.0, 0.0, 0.0),
            2.0,
            5.0,
        )
        .unwrap();
        let side = crate::topology::brep::p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                let face = b.face(f).unwrap();
                let s = face.surface.as_ref().unwrap();
                s.evaluate_point(k, face.uv_domain.mid())
                    .is_ok_and(|p| (p.x * p.x + p.y * p.y - 4.0).abs() < 1e-9)
            })
            .unwrap();
        let mut by = crate::geom::axis2_placement::Axis2Placement::default();
        by.translate(crate::math::Vec3::new(shift, 0.0, 0.0));
        b.face_mut(side)
            .unwrap()
            .surface
            .as_mut()
            .unwrap()
            .transform(k, &by, None)
            .unwrap();
        b
    }

    /// Whether either side's box over the cell crosses or touches a knot line of its surface
    /// (the cell is then enclosed by its range).
    fn on_knot_line(w: &Work, strip: usize, spans: [usize; 2], t: (f64, f64)) -> bool {
        (0..2).any(|side| {
            let (face, cn) = w.strip_side(strip, side).unwrap();
            let d = curve_derivs_over(cn, Ivl::new(t.0, t.1), 0, Some(spans[side])).unwrap();
            let (u, _) = curve_series(&d, 0, 0);
            let (v, _) = curve_series(&d, 1, 0);
            piece_of(&face.cn, u, v).is_none()
        })
    }

    /// The strip cells ending on each strip's pieces' ends, `h` long.
    fn end_cells(w: &Work, h: f64) -> Vec<(usize, [usize; 2], (f64, f64))> {
        w.items
            .iter()
            .filter_map(|it| match it.kind {
                Kind::Strip { strip, spans } => Some((strip, spans, (it.t.1 - h, it.t.1))),
                Kind::Sweep { .. } => None,
            })
            .collect()
    }

    /// Where a strip's two sides meet, its cells' enclosures shrink with the cube of their
    /// length, on a knot line of a side's surface too. The cylinder's side meets its caps
    /// along circles whose pieces end on the side's knot lines (every quarter turn): a cell
    /// ending there is enclosed by its range, not its Taylor model. That range's gap
    /// (`X_2` less `X_1`, each bounded alone) shrinks only with the cell's length, so its
    /// enclosure with the square: at 0.1 long it was 8.2e-2 (`4 h^3` is 4e-3), where the
    /// Taylor cells are within 1e-12.
    #[test]
    fn strips_that_meet_shrink_with_the_cube_on_knot_lines() {
        let mut k = Kernel::default();
        let mut b = cylinder_side_moved(&mut k, 0.0);
        let w = Work::new(&k, &mut b).unwrap();
        let mut on_knots = 0;
        for h in [0.1, 0.05, 0.025] {
            for (strip, spans, t) in end_cells(&w, h) {
                let (e, _, _) = w.strip_cell(strip, spans, t, ORDER).unwrap();
                assert!(e.hi <= 4.0 * h * h * h, "{strip} {t:?}: {e:?}");
                on_knots += usize::from(on_knot_line(&w, strip, spans, t));
            }
        }
        assert!(on_knots >= 9, "{on_knots}");
    }

    /// Where the sides do not meet, a strip cell's enclosure still holds the strip: the side
    /// moved along x by `d` leaves at each cap a flat strip between a circle's arc and the
    /// same arc moved by `d`, whose flux of `(0, 0, z - z0)` is `(z - z0) d dy` in closed
    /// form (the sheared area `d dy` at the cap's height). Every cell ending on a piece's
    /// end, on a knot line or not, at lengths 0.4 to 1/40, encloses that.
    #[test]
    fn strips_apart_on_knot_lines_hold_their_closed_form() {
        let d = 1e-3;
        let mut k = Kernel::default();
        let mut b = cylinder_side_moved(&mut k, d);
        let w = Work::new(&k, &mut b).unwrap();
        let (mut checked, mut on_knots, mut positive) = (0, 0, 0);
        for h in [0.4, 0.1, 0.025] {
            for (strip, spans, t) in end_cells(&w, h) {
                let p = |side, at| w.point(strip, side, at).unwrap().map(Ivl::mid);
                let (a0, a1, b0) = (p(0, t.0), p(0, t.1), p(1, t.0));
                let flat = (a0[2] - a1[2]).abs() < 1e-12;
                let moved = (b0[0] - a0[0]).abs() - d;
                if !flat || moved.abs() > 1e-9 || (b0[1] - a0[1]).abs() > 1e-9 {
                    continue; // the seam: both sides on the moved face, which meet
                }
                let flux = ((a0[2] - w.z0) * d * (a1[1] - a0[1])).abs();
                let (e, _, least) = w.strip_cell(strip, spans, t, ORDER).unwrap();
                assert!(e.hi >= flux, "{strip} {t:?}: {e:?} < {flux}");
                // #18671: its least width bounds the widths of any cut of it, down to
                // eighths, from below (`Work::least`); the gap apart makes it positive
                // wherever the cap is off `z0`
                let mut cuts = vec![t];
                for _ in 0..3 {
                    cuts = cuts
                        .iter()
                        .flat_map(|&(a, b)| [(a, 0.5 * (a + b)), (0.5 * (a + b), b)])
                        .collect();
                    let sum: f64 = cuts
                        .iter()
                        .map(|&c| {
                            let (e, ..) = w.strip_cell(strip, spans, c, ORDER).unwrap();
                            e.hi - e.lo
                        })
                        .sum();
                    assert!(
                        sum >= least,
                        "{strip} {t:?} in {}: {sum} < {least}",
                        cuts.len()
                    );
                }
                // and the other way, as `Work::least` needs of the enclosures summed earlier:
                // a coarser cell's width bounds its cuts' least widths summed
                let parts: f64 = [(t.0, 0.5 * (t.0 + t.1)), (0.5 * (t.0 + t.1), t.1)]
                    .iter()
                    .map(|&c| w.strip_cell(strip, spans, c, ORDER).unwrap().2)
                    .sum();
                assert!(parts <= e.hi - e.lo, "{strip} {t:?}: {e:?} < {parts}");
                assert!(least <= e.hi - e.lo, "{strip} {t:?}: {e:?} {least}");
                positive += usize::from(least > 0.0);
                checked += 1;
                on_knots += usize::from(on_knot_line(&w, strip, spans, t));
            }
        }
        assert!(checked >= 18 && on_knots >= 6, "{checked} {on_knots}");
        assert!(positive >= 1, "{positive} of {checked}");
    }

    /// A knot of full multiplicity inside the vector breaks continuity; one at the ends, or
    /// one of the degree's multiplicity, does not.
    #[test]
    fn breaks_are_interior_knots_of_full_multiplicity() {
        let k = [0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0];
        assert!(breaks_within(&k, 2, Ivl::new(0.4, 0.5)));
        assert!(!breaks_within(&k, 2, Ivl::new(0.0, 0.4)));
        assert!(!breaks_within(&k, 3, Ivl::new(0.0, 1.0)));
        let c0 = [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        assert!(!breaks_within(&c0, 2, Ivl::new(0.0, 1.0)));
    }

    /// A product of series is the product of the polynomials, truncated.
    #[test]
    fn series_multiply_and_differentiate_as_polynomials() {
        // (1 + x + y)^2 = 1 + 2x + 2y + x^2 + 2xy + y^2
        let mut a = Bs::constant(Ivl::from(1.0));
        a.set(1, 0, Ivl::from(1.0));
        a.set(0, 1, Ivl::from(1.0));
        let s = a.mul(&a, XORD);
        for (i, j, c) in [
            (0, 0, 1.0),
            (1, 0, 2.0),
            (0, 1, 2.0),
            (2, 0, 1.0),
            (1, 1, 2.0),
            (0, 2, 1.0),
        ] {
            let v = s.at(i, j);
            assert!(v.lo <= c && c <= v.hi, "{i} {j}: {v:?}");
        }
        assert!(is_zero(s.at(3, 0)));
        let d = s.dx(2);
        assert!(d.at(0, 0).lo <= 2.0 && 2.0 <= d.at(0, 0).hi);
        assert!(d.at(0, 1).lo <= 2.0 && 2.0 <= d.at(0, 1).hi);
    }

    /// The bounds' sums and widths round up: 1 + 1e-16 is not a double, and rounded to the
    /// nearest it is 1, below the true sum.
    #[test]
    fn bounds_round_up() {
        assert!(mag3([Ivl::from(1.0), Ivl::from(1e-16), IZ]) > 1.0);
        assert!(width(Ivl::new(-1e-16, 1.0)) > 1.0);
    }

    /// A refinement budget too small to decide leaves the sign undecided, its enclosure
    /// holding the volume (the quarter shell R 1e4, t 1e-3, V 157.08, needs some 150
    /// refinement cells to decide).
    #[test]
    fn a_spent_budget_leaves_the_sign_undecided() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylindrical_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            1e4,
            1e4 + 1e-3,
            0.0,
            90.0,
        )
        .unwrap();
        let v = 157.0796;
        match volume_sign_within(&k, &mut b, 16).unwrap() {
            VolumeSign::Undecided(e) => {
                assert_eq!(e.stop, EnclosureStop::Budget);
                assert!(e.lo < v && v < e.hi, "{e:?}");
            }
            other => panic!("{other:?}"),
        }
    }

    /// A budget of 0 refines nothing: refinement stops immediately at `EnclosureStop::Budget`
    /// with exactly the starting cells, leaving an undecided body undecided.
    #[test]
    fn a_budget_of_zero_refines_nothing() -> Result<()> {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylindrical_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            1e4,
            1e4 + 1e-3,
            0.0,
            90.0,
        )?;
        let w = Work::new(&k, &mut b)?;
        let start = w.counts.cells;
        match volume_sign_within(&k, &mut b, 0)? {
            VolumeSign::Undecided(e) => {
                assert_eq!(e.stop, EnclosureStop::Budget);
                assert_eq!(e.counts.cells, start);
            }
            other => panic!("{other:?}"),
        }
        Ok(())
    }

    /// `volume_sign_within_cells` bounds all the cells evaluated: fewer than the starting cells
    /// refuses before the rest are evaluated; the starting cells and a few more leave the
    /// quarter shell (which needs some 150 refinement cells) undecided at the budget; ample
    /// cells decide it as `volume_sign` does, on the same cells.
    #[test]
    fn a_cell_cap_bounds_the_starting_cells_and_the_refinement() -> Result<()> {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylindrical_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            1e4,
            1e4 + 1e-3,
            0.0,
            90.0,
        )?;
        let start = Work::new(&k, &mut b)?.counts.cells;
        assert!(start > 1);
        let refused = volume_sign_within_cells(&k, &mut b, start - 1);
        assert!(
            matches!(refused, Err(SolidError::Unsupported { reason, .. }) if reason.contains("past the cells")),
            "{refused:?}"
        );
        match volume_sign_within_cells(&k, &mut b, start + 16)? {
            VolumeSign::Undecided(e) => {
                assert_eq!(e.stop, EnclosureStop::Budget);
                assert!(e.counts.cells <= start + 16, "{e:?}");
            }
            other => panic!("{other:?}"),
        }
        let (VolumeSign::Positive(full), VolumeSign::Positive(capped)) = (
            volume_sign(&k, &mut b)?,
            volume_sign_within_cells(&k, &mut b, start + 4096)?,
        ) else {
            panic!("the quarter shell is not decided positive with and without the cap");
        };
        assert_eq!(full, capped);
        Ok(())
    }

    /// A body with trims that needs refinement: reading starting cells S and calling
    /// `volume_sign_within(.., budget)` decides `Positive`. Without the fix, comparing total
    /// cells against the budget stops at the budget immediately when budget <= S with 0 refinement cuts,
    /// leaving the sign `Undecided`.
    #[test]
    fn a_body_with_many_trims_refines_within_half_its_starting_cells() -> Result<()> {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylindrical_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            1e4,
            1e4 + 1e-3,
            0.0,
            90.0,
        )?;
        let s = Work::new(&k, &mut b)?.counts.cells;
        // The quarter shell needs ~150 refinement cells to decide Positive.
        // Providing 200 refinement cells allows it to reach Positive.
        // Without the fix, a budget of 200 would compare total cells >= 200.
        // If s >= 200, it would halt immediately at step 0 as Undecided.
        let full = volume_sign(&k, &mut b)?;
        let needed = match full {
            VolumeSign::Positive(ref e) => e.counts.cells - s,
            other => panic!("expected Positive, got {other:?}"),
        };
        let sign = volume_sign_within(&k, &mut b, needed + 10)?;
        match sign {
            VolumeSign::Positive(e) => {
                assert_eq!(e.stop, EnclosureStop::Reached);
                assert!(
                    e.counts.cells > s,
                    "refinement occurred: {} > {s}",
                    e.counts.cells
                );
                assert!(
                    e.counts.cells <= s + needed + 10,
                    "bounded: {} <= {}",
                    e.counts.cells,
                    s + needed + 10
                );
            }
            other => {
                panic!("expected Positive within refinement budget {needed} + 10, got {other:?}")
            }
        }
        Ok(())
    }

    /// Enclosures intersect to their common part, and two that do not overlap (one of them
    /// unsound) are a mass failure, not an enclosure.
    #[test]
    fn enclosures_that_do_not_overlap_are_a_failure() {
        let e = intersect(Ivl::new(1.0, 3.0), Ivl::new(2.0, 4.0)).unwrap();
        assert_eq!((e.lo, e.hi), (2.0, 3.0));
        let r = intersect(Ivl::new(1.0, 2.0), Ivl::new(2.5, 4.0));
        assert!(
            matches!(
                r.as_ref().map_err(SolidError::mass_failure),
                Err(Some(MassFailure::Defect { .. }))
            ),
            "{r:?}"
        );
    }

    /// A body whose face use has no mate (the B-rep's links are public, and the enclosure
    /// does not validate the body) is the caller's: a named invalid-input cause with
    /// `SM_ERR_NULL_POINTER`, not a defect.
    #[test]
    fn a_face_use_without_its_mate_is_refused_by_name() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        let f = b.faces().ids().next().unwrap();
        let fu = b.face(f).unwrap().faceuse.unwrap();
        b.faceuse_mut(fu).unwrap().mate = None;
        let err = enclose_volume(&k, &mut b, 1e-6).unwrap_err();
        assert_eq!(
            err.mass_failure(),
            Some(&MassFailure::FaceuseWithoutMate),
            "{err}"
        );
        assert_eq!(err.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert!(!err.is_defect(), "{err}");
    }

    /// The moments hold the closed forms.
    #[test]
    fn moments_hold_their_closed_forms() {
        let (xl, xh) = (Ivl::from(-0.5), Ivl::from(1.5));
        // int x^3 over [-0.5, 1.5] = (1.5^4 - 0.5^4) / 4 = 1.25
        let m = moment(xl, xh, 3);
        assert!(m.lo <= 1.25 && 1.25 <= m.hi && m.hi - m.lo < 1e-14);
        // int |x|^3 = (1.5^4 + 0.5^4) / 4 = 1.28125
        let a = abs_moment(xl, xh, 3);
        assert!(a.lo <= 1.28125 && 1.28125 <= a.hi);
    }

    /// Constant u is decided exactly, on the control points that define the piece: a segment
    /// along v (one u, weight 1) is constant, one along u is not, and one whose two weights or
    /// two `u w` differ in the last bit is not.
    #[test]
    fn constant_u_is_exact_on_the_piece_control_points() {
        assert!(constant_u(&segment([0.25, 0.0], [0.25, 1.0]).unwrap(), 1));
        assert!(!constant_u(&segment([0.0, 0.5], [1.0, 0.5]).unwrap(), 1));
        let mut seg = segment([0.25, 0.0], [0.25, 1.0]).unwrap();
        seg.pw[4] = f64::from_bits(0.25_f64.to_bits() + 1);
        assert!(!constant_u(&seg, 1));
        let mut seg = segment([0.25, 0.0], [0.25, 1.0]).unwrap();
        seg.pw[7] = 2.0;
        assert!(!constant_u(&seg, 1));
    }

    /// A piece of constant u adds no cell and leaves the enclosure as it was, bit for bit; a
    /// piece across u on the same face adds cells. A cylinder's seam is swept by no cell.
    #[test]
    fn a_piece_of_constant_u_adds_no_cell() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            2.0,
            5.0,
        )
        .unwrap();
        let mut w = Work::new(&k, &mut b).unwrap();
        // every piece Work made sweeps cells: a constant-u one was left out
        assert!(w
            .pieces
            .iter()
            .all(|p| !constant_u(&w.curves[p.curve], p.span)));
        // the curved face, and its parameter box
        let (face, (u0, u1), (v0, v1)) = w
            .faces
            .iter()
            .enumerate()
            .find(|(_, f)| f.cn.p > 1 || f.cn.q > 1)
            .map(|(i, f)| {
                let ends = |k: &[f64]| (*k.first().unwrap(), *k.last().unwrap());
                (i, ends(&f.cn.u), ends(&f.cn.v))
            })
            .unwrap();
        let um = 0.5 * (u0 + u1);
        let before = (w.pieces.len(), w.items.len(), w.total());
        w.add_piece(face, &segment([um, v0], [um, v1]).unwrap(), 1.0)
            .unwrap();
        let after = (w.pieces.len(), w.items.len(), w.total());
        assert_eq!((before.0, before.1), (after.0, after.1));
        assert_eq!(
            (before.2.lo.to_bits(), before.2.hi.to_bits()),
            (after.2.lo.to_bits(), after.2.hi.to_bits())
        );
        w.add_piece(face, &segment([u0, v1], [u1, v1]).unwrap(), 1.0)
            .unwrap();
        assert!(w.items.len() > before.1);
    }

    #[test]
    fn default_refinement_budget_scales_with_starting_cells() {
        assert_eq!(default_refinement_budget(0), CELL_BUDGET);
        assert_eq!(
            default_refinement_budget(CELL_BUDGET / CELL_BUDGET_PER_START),
            CELL_BUDGET
        );
        assert_eq!(
            default_refinement_budget(50_000),
            50_000 * CELL_BUDGET_PER_START
        );
        assert_eq!(default_refinement_budget(usize::MAX), MAX_CELL_BUDGET);
    }

    #[test]
    fn constant_v_at_is_exact_on_the_piece_control_points() {
        assert!(constant_v_at(
            &segment([0.0, 0.5], [1.0, 0.5]).unwrap(),
            1,
            0.5
        ));
        assert!(!constant_v_at(
            &segment([0.0, 0.5], [1.0, 0.5]).unwrap(),
            1,
            0.25
        ));
        assert!(!constant_v_at(
            &segment([0.0, 0.0], [1.0, 1.0]).unwrap(),
            1,
            0.0
        ));
        let mut seg = segment([0.0, 0.5], [1.0, 0.5]).unwrap();
        seg.pw[7] = 2.0;
        assert!(!constant_v_at(&seg, 1, 0.5));
    }

    #[test]
    fn elongated_z_body_uses_transverse_flux_axis_and_holds_volume() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            2.0,
            400.0,
        )
        .unwrap();
        let w = Work::new(&k, &mut b).unwrap();
        assert_ne!(w.weight.axis, 2);
        let exact = std::f64::consts::PI * 4.0 * 400.0;
        let e = enclose_volume(&k, &mut b, 1e-6 * exact).unwrap();
        assert_eq!(e.stop, EnclosureStop::Reached, "{e:?}");
        assert!(e.lo <= exact && exact <= e.hi, "{e:?} misses {exact}");
        match volume_sign(&k, &mut b).unwrap() {
            VolumeSign::Positive(v) => {
                assert!(v.lo <= exact && exact <= v.hi, "{v:?} misses {exact}");
            }
            other => panic!("expected Positive, got {other:?}"),
        }
    }

    /// #22808: a strip's cut is a small part of a pcurve's span, and a rail's straight
    /// pcurve along a round runs across all the round's knot lines in one span, so every
    /// line lies in the span's hull. The cut `(0.301, 0.309)` of the pcurve `u = t`,
    /// `v = 1/4` crosses the four lines `0.302 ... 0.308` of the 499 lines `i / 500`: only
    /// those four are visited, and the cuts are those of every line visited one by one,
    /// two about each crossing, at `t = u`.
    #[test]
    fn a_cut_of_a_straight_pcurve_visits_only_the_knot_lines_it_crosses() -> Result<()> {
        let cn = NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![0.0, 0.25, 0.0, 1.0, 1.0, 0.25, 0.0, 1.0],
        };
        let lines_u: Vec<f64> = (1..500).map(|i| f64::from(i) / 500.0).collect();
        let (a, z) = (0.301, 0.309);
        let samples = crossing_samples(&cn, 1, a, z)?;
        let visited = lines_between(&lines_u, &samples, 0);
        assert_eq!(visited, &[0.302, 0.304, 0.306, 0.308]);

        let mut cuts = Vec::new();
        add_knot_crossings(&cn, 1, a, z, &lines_u, &[], &mut cuts)?;
        let mut every = Vec::new();
        for &line in &lines_u {
            crossings(&cn, 1, a, z, 0, line, &samples, &mut every)?;
        }
        assert_eq!(cuts, every);
        assert_eq!(cuts.len(), 8, "{cuts:?}");
        for (pair, line) in cuts.chunks(2).zip(visited) {
            assert!(
                pair.iter().all(|&t| (t - line).abs() < 1e-12),
                "{pair:?} about {line}"
            );
        }
        Ok(())
    }

    /// Cached rational `SpanPoly` preserves both soundness (enclosing exact point partials across
    /// a grid) and per-cell `Shift::Middle` narrowness on a far-rational cylindrical face, at the
    /// span's middle, off-center near the span edge, at high quotient order past `(p, q)`, and
    /// with both shared and non-shared midpoints.
    #[test]
    fn rational_span_poly_matches_far_rational_narrowness_and_encloses_grid() {
        use crate::blend::fillet_section::certificate::nurbs_partials_within_span;
        use crate::blend::fillet_section::station::nurbs_partials;
        const NARROWER: f64 = 6.0;

        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(25.0, 30.0, 20.0),
            3.0,
            20.0,
        )
        .unwrap();
        let w = Work::new(&k, &mut b).unwrap();
        let weight = |cn: &Nurbs, i: usize, j: usize| cn.pw[4 * (i * cn.nv + j) + 3];
        let varies = |cn: &Nurbs| {
            let along_u =
                (0..cn.nv).any(|j| (1..cn.nu).any(|i| weight(cn, i, j) != weight(cn, 0, j)));
            let along_v =
                (0..cn.nu).any(|i| (1..cn.nv).any(|j| weight(cn, i, j) != weight(cn, i, 0)));
            (along_u || along_v).then_some(along_u)
        };
        let (cn, along_u) = w
            .faces
            .iter()
            .find_map(|f| varies(&f.cn).map(|d| (&f.cn, d)))
            .unwrap();
        let mid_k = |kv: &[f64]| 0.5 * (kv.first().unwrap() + kv.last().unwrap());
        let (ku, kv) = (
            span(&cn.u, cn.p, cn.nu, mid_k(&cn.u)),
            span(&cn.v, cn.q, cn.nv, mid_k(&cn.v)),
        );
        let sp = SpanPoly::build(cn, ku, kv).unwrap();
        assert!(matches!(sp.data, SpanCoeffs::Rational { .. }));

        let (u0, u1) = (knot(&cn.u, ku as isize), knot(&cn.u, ku as isize + 1));
        let (v0, v1) = (knot(&cn.v, kv as isize), knot(&cn.v, kv as isize + 1));
        let (um_span, vm_span) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let (hu, hv) = ((u1 - u0) / 32.0, (v1 - v0) / 32.0);
        // Cell 1: the 1/16th cell centered at the span middle (same cell as
        // `a_far_rational_cells_partials_are_taken_about_the_cell`).
        // Cell 2: a 1/16th cell shifted near the corner of the span to exercise Ruffini-Horner.
        let cells = [
            (
                Ivl::new(um_span - hu, um_span + hu),
                Ivl::new(vm_span - hv, vm_span + hv),
                true,
            ),
            (
                Ivl::new(u0 + 0.05 * (u1 - u0), u0 + 0.1125 * (u1 - u0)),
                Ivl::new(v1 - 0.1125 * (v1 - v0), v1 - 0.05 * (v1 - v0)),
                false,
            ),
        ];

        let comps = |p: V3<Ivl>| [p.x, p.y, p.z];
        let overlaps = |a: Ivl, b: Ivl| a.lo <= b.hi && b.lo <= a.hi;
        let grid = |a: f64, b: f64, n: i32| {
            if n == 4 {
                b
            } else {
                a + (b - a) * f64::from(n) / 4.0
            }
        };

        for &(u_box, v_box, check_origin_ratio) in &cells {
            let u_m = Ivl::from(u_box.mid());
            let v_m = Ivl::from(v_box.mid());
            // Also test a deliberately off-center midpoint (30% off box center) to exercise the
            // separate-shift (`!share`) branch of `eval_lk1` and `eval_pair`.
            let u_m_off = Ivl::from(u_box.lo + 0.8 * (u_box.hi - u_box.lo));
            let v_m_off = Ivl::from(v_box.lo + 0.2 * (v_box.hi - v_box.lo));

            for &(um_t, vm_t) in &[(u_m, v_m), (u_m_off, v_m_off)] {
                let ([s1, su1, sv1], sm1) = sp.eval_lk1(u_box, v_box, Some((um_t, vm_t))).unwrap();
                let sm1 = sm1.unwrap();
                let lk = 4;
                let (pr, pm) = sp
                    .eval_pair(u_box, v_box, lk, Some((um_t, vm_t, lk - 1)))
                    .unwrap();
                let pm = pm.unwrap();

                let at_mid = nurbs_partials(cn, ku, kv, um_t, vm_t, lk - 1);
                for (xe, ee) in comps(at_mid.at(0, 0)).iter().zip(comps(sm1)) {
                    assert!(ee.is_finite() && overlaps(*xe, ee));
                }
                for a in 0..lk {
                    for c in 0..(lk - a) {
                        for (xe, ee) in comps(at_mid.at(a, c)).iter().zip(comps(pm.at(a, c))) {
                            assert!(
                                ee.is_finite() && overlaps(*xe, ee),
                                "pm P[{a}][{c}]: {xe:?} vs {ee:?}"
                            );
                        }
                    }
                }

                for i in 0..=4 {
                    for j in 0..=4 {
                        let u = grid(u_box.lo, u_box.hi, i);
                        let v = grid(v_box.lo, v_box.hi, j);
                        let at = nurbs_partials(cn, ku, kv, Ivl::from(u), Ivl::from(v), lk);
                        for (pa, pb, v_lk1) in [(0, 0, s1), (1, 0, su1), (0, 1, sv1)] {
                            for (xe, ee) in comps(at.at(pa, pb)).iter().zip(comps(v_lk1)) {
                                assert!(
                                    ee.is_finite() && overlaps(*xe, ee),
                                    "lk1 P[{pa}][{pb}] at ({u},{v}): {xe:?} vs {ee:?}"
                                );
                            }
                        }
                        for a in 0..=lk {
                            for c in 0..=(lk - a) {
                                for (xe, ee) in comps(at.at(a, c)).iter().zip(comps(pr.at(a, c))) {
                                    assert!(
                                        ee.is_finite() && overlaps(*xe, ee),
                                        "pair P[{a}][{c}] at ({u},{v}): {xe:?} vs {ee:?}"
                                    );
                                }
                            }
                        }
                    }
                }
            }

            // Compare narrowness against `piece_partials` (and against origin-centred for Cell 1).
            let (pr2, _) = sp.eval_pair(u_box, v_box, 2, None).unwrap();
            let direct = piece_partials(cn, (ku, kv), u_box, v_box, 2).unwrap();
            let w_ivl = |i: Ivl| i.hi - i.lo;
            for a in 0..=2 {
                for c in 0..=(2 - a) {
                    for (cached, dir_v) in comps(pr2.at(a, c)).iter().zip(comps(direct.at(a, c))) {
                        assert!(
                            w_ivl(*cached) <= 1.5 * w_ivl(dir_v) + 1e-12,
                            "P[{a}][{c}] widened: {cached:?} vs {dir_v:?}"
                        );
                    }
                }
            }
            if check_origin_ratio {
                let old = nurbs_partials_within_span(
                    cn, ku, kv, u_box.lo, u_box.hi, v_box.lo, v_box.hi, 2,
                )
                .unwrap();
                let (a, c) = if along_u { (1, 0) } else { (0, 1) };
                for (n, o) in comps(pr2.at(a, c)).into_iter().zip(comps(old.at(a, c))) {
                    assert!(
                        NARROWER * w_ivl(n) <= w_ivl(o),
                        "cached P[{a}][{c}]: {n:?} against origin {o:?}"
                    );
                }
            }
        }
    }

    /// Higher-degree (`p = 4, q = 4`) rational `SpanPoly` works through `eval_lk1` and `eval_pair`
    /// past its polynomial degree; extreme weight-ratio shift cancellation returns `None` so callers
    /// fall back to `piece_partials`; non-positive control weights are not cached.
    #[test]
    fn rational_span_poly_high_degree_and_fallback() {
        use crate::blend::fillet_section::station::nurbs_partials;

        // Degree (4, 4) rational patch far from the origin.
        let (p, q, nu, nv) = (4, 4, 5, 5);
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let v = vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let mut pw = Vec::new();
        for i in 0..nu {
            for j in 0..nv {
                let w = 1.0 + 0.15 * ((i * 3 + j * 5) % 4) as f64;
                let x = 500.0 + i as f64 * 0.8;
                let y = -300.0 + j as f64 * 0.6;
                let z = 200.0 + ((i + j) % 3) as f64 * 0.25;
                pw.extend([x * w, y * w, z * w, w]);
            }
        }
        let net = Nurbs {
            p,
            q,
            nu,
            nv,
            u,
            v,
            pw,
        };
        let sp = SpanPoly::build(&net, 4, 4).unwrap();
        assert!(matches!(sp.data, SpanCoeffs::Rational { .. }));
        let u_box = Ivl::new(0.7, 0.85);
        let v_box = Ivl::new(0.1, 0.25);
        let u_m = Ivl::from(u_box.mid());
        let v_m = Ivl::from(v_box.mid());
        let ([s1, su1, sv1], sm1) = sp.eval_lk1(u_box, v_box, Some((u_m, v_m))).unwrap();
        assert!(sm1.is_some());
        let lk = 5;
        let (pr, pm) = sp
            .eval_pair(u_box, v_box, lk, Some((u_m, v_m, lk - 1)))
            .unwrap();
        assert!(pm.is_some());

        let comps = |v: V3<Ivl>| [v.x, v.y, v.z];
        let overlaps = |a: Ivl, b: Ivl| a.lo <= b.hi && b.lo <= a.hi;
        for i in 0..=4 {
            for j in 0..=4 {
                let uu = if i == 4 {
                    u_box.hi
                } else {
                    u_box.lo + (u_box.hi - u_box.lo) * f64::from(i) / 4.0
                };
                let vv = if j == 4 {
                    v_box.hi
                } else {
                    v_box.lo + (v_box.hi - v_box.lo) * f64::from(j) / 4.0
                };
                let at = nurbs_partials(&net, 4, 4, Ivl::from(uu), Ivl::from(vv), lk);
                for (pa, pb, v_lk1) in [(0, 0, s1), (1, 0, su1), (0, 1, sv1)] {
                    for (xe, ee) in comps(at.at(pa, pb)).iter().zip(comps(v_lk1)) {
                        assert!(ee.is_finite() && overlaps(*xe, ee));
                    }
                }
                for a in 0..=lk {
                    for c in 0..=(lk - a) {
                        for (xe, ee) in comps(at.at(a, c)).iter().zip(comps(pr.at(a, c))) {
                            assert!(ee.is_finite() && overlaps(*xe, ee));
                        }
                    }
                }
            }
        }

        // Extreme weight ratio: `w[0,0] = 1e14`, rest `1.0`. Near `(0.999, 0.999)` the true
        // weight is ~1.0 while shifting from `(0.5, 0.5)` where `W ~ 1.5e12` loses precision, so
        // `SpanPoly` must return `None` to trigger the `piece_partials` fallback.
        let mut pw_ext = Vec::new();
        for i in 0_u32..4 {
            for j in 0_u32..4 {
                let w = if i == 0 && j == 0 { 1e14 } else { 1.0 };
                pw_ext.extend([f64::from(i) * w, f64::from(j) * w, 0.0, w]);
            }
        }
        let ext = Nurbs {
            p: 3,
            q: 3,
            nu: 4,
            nv: 4,
            u: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            pw: pw_ext,
        };
        let sp_ext = SpanPoly::build(&ext, 3, 3).unwrap();
        let corner_u = Ivl::new(0.999, 0.999);
        let corner_v = Ivl::new(0.999, 0.999);
        assert!(sp_ext.eval_lk1(corner_u, corner_v, None).is_none());
        assert!(sp_ext.eval_pair(corner_u, corner_v, 2, None).is_none());
        assert!(piece_partials(&ext, (3, 3), corner_u, corner_v, 2).is_some());

        // Non-positive control weight is refused by `SpanPoly::build`.
        let mut bad = ext;
        bad.pw[3] = -1.0;
        assert!(SpanPoly::build(&bad, 3, 3).is_none());
    }

    /// Closed-form containment oracle for cached rational `SpanPoly` derivatives, including
    /// orders strictly above the polynomial degree (`p = q = 1`, verified through `lk = 4`).
    #[test]
    fn rational_span_poly_closed_form_derivative_containment() {
        // Bilinear rational patch on [0, 1]^2 with W(u, v) = (1 + u)(1 + v):
        //   x(u, v) = 100 + 1 / (1 + u)
        //   y(u, v) = -50 + 1 / (1 + v)
        //   z(u, v) = 200 + 1 / ((1 + u)(1 + v))
        // Homogeneous control points P_h[i, j] = (x*w, y*w, z*w, w):
        //   (0,0): w=1, (101, -49, 201, 1)
        //   (0,1): w=2, (202, -99, 401, 2)
        //   (1,0): w=2, (201, -98, 401, 2)
        //   (1,1): w=4, (402, -198, 801, 4)
        let net = Nurbs {
            p: 1,
            q: 1,
            nu: 2,
            nv: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![
                101.0, -49.0, 201.0, 1.0, 202.0, -99.0, 401.0, 2.0, 201.0, -98.0, 401.0, 2.0,
                402.0, -198.0, 801.0, 4.0,
            ],
        };
        let sp = SpanPoly::build(&net, 1, 1).unwrap();
        assert!(matches!(sp.data, SpanCoeffs::Rational { .. }));

        let fact = |k: usize| (1..=k).fold(1.0_f64, |acc, m| acc * m as f64);
        let pow = |base: f64, exp: usize| (0..exp).fold(1.0_f64, |acc, _| acc * base);
        let exact_deriv = |u: f64, v: f64, a: usize, c: usize| -> [f64; 3] {
            let sign_a = if a % 2 == 0 { 1.0 } else { -1.0 };
            let sign_c = if c % 2 == 0 { 1.0 } else { -1.0 };
            let du = pow(1.0 + u, a + 1);
            let dv = pow(1.0 + v, c + 1);
            let x = if c > 0 {
                0.0
            } else if a == 0 {
                100.0 + 1.0 / (1.0 + u)
            } else {
                sign_a * fact(a) / du
            };
            let y = if a > 0 {
                0.0
            } else if c == 0 {
                -50.0 + 1.0 / (1.0 + v)
            } else {
                sign_c * fact(c) / dv
            };
            let z = if a == 0 && c == 0 {
                200.0 + 1.0 / ((1.0 + u) * (1.0 + v))
            } else {
                sign_a * sign_c * fact(a) * fact(c) / (du * dv)
            };
            [x, y, z]
        };

        let u_box = Ivl::new(0.25, 0.375);
        let v_box = Ivl::new(0.5, 0.625);
        let lk = 4; // strictly exceeds polynomial degree p = q = 1
        let ([s1, su1, sv1], _) = sp.eval_lk1(u_box, v_box, None).unwrap();
        let (pr, _) = sp.eval_pair(u_box, v_box, lk, None).unwrap();

        let comps = |p: V3<Ivl>| [p.x, p.y, p.z];
        for i in 0..=4 {
            let u = u_box.lo + (u_box.hi - u_box.lo) * f64::from(i) / 4.0;
            for j in 0..=4 {
                let v = v_box.lo + (v_box.hi - v_box.lo) * f64::from(j) / 4.0;
                for (pa, pb, v_lk1) in [(0, 0, s1), (1, 0, su1), (0, 1, sv1)] {
                    let ex = exact_deriv(u, v, pa, pb);
                    for (val, ivl) in ex.into_iter().zip(comps(v_lk1)) {
                        assert!(
                            ivl.lo <= val && val <= ivl.hi,
                            "lk1 P[{pa}][{pb}] at ({u},{v}): {val} not in {ivl:?}"
                        );
                    }
                }
                for a in 0..=lk {
                    for c in 0..=(lk - a) {
                        let ex = exact_deriv(u, v, a, c);
                        for (val, ivl) in ex.into_iter().zip(comps(pr.at(a, c))) {
                            assert!(
                                ivl.lo <= val && val <= ivl.hi,
                                "pair P[{a}][{c}] at ({u},{v}): {val} not in {ivl:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
