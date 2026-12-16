//! The constraint solver.
//!
//! Unknowns are the coordinates of every non-fixed point and the radius of every circle. Each
//! constraint contributes residuals (zero when satisfied, in millimetres so that all rows have a
//! comparable scale). The system is split into connected components and each is solved with a
//! damped Gauss–Newton (Levenberg–Marquardt) iteration on a dense Jacobian built from local
//! central differences. Small steps from the current positions are preferred, so
//! under-constrained sketches move as little as possible. Afterwards the rank of the Jacobian
//! gives the remaining degrees of freedom and which points are fully determined.
//!
//! Unknowns the constraints pin down one after another from the constants (a point at the
//! crossing of two loci on known points, see [`pinned`]) are eliminated exactly, without
//! the dense matrices: values the constructive seed placed stay constants for LM, and the rank
//! analysis runs only on what remains.

use cad_geom::det::DetMath;
use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::curves::{CurveAt, CurveOrder};

use crate::decompose::Budget;
use crate::dims::LinearAxis;
use crate::linalg::{Mat, Reduced, solve as lin_solve, solve_unless};
use crate::model::{ConstraintKind, CurveKind, Sketch, TwoCircles};
#[cfg(feature = "solver-profiling")]
use crate::profiling::{self, Decision, Phase, StopReason};
use crate::sparse::{Normal, Pattern};
use crate::symmetry_seed::{line_on_support, mirror_target};
use crate::union_find::{find, union};

#[path = "carried.rs"]
mod carried;
#[cfg(test)]
pub(crate) use carried::switch as carried_switch;
#[path = "cursor.rs"]
mod cursor;
pub use cursor::{move_line_towards, move_point_towards};

#[path = "lm_memo.rs"]
mod lm_memo;

#[path = "redundancy.rs"]
mod redundancy;
pub use redundancy::{CONSISTENT, constraint_residual, determined_by, kind_residual};

const MAX_ITERS: usize = 500;
/// Components of at least this many unknowns solve LM's steps with the sparse factorisation
/// ([`Pattern`]); smaller ones with the dense elimination, which costs little at their size.
const SPARSE_MIN_VARS: usize = 64;
/// Variables in one connected component. Each component is solved as a dense system: an n by n
/// matrix for the Levenberg-Marquardt step, rows by n for the Jacobian. 4,000 variables is a
/// 128 MB matrix; past that the request grows to gigabytes and an allocation failure aborts the
/// process, which no panic guard can intercept. A component this size is reported as failed and
/// its geometry left alone.
pub const MAX_COMPONENT_VARS: usize = 4_000;
/// Converged when every residual is below this (mm).
const TOL: f64 = 1e-9;
/// A solution is accepted when every residual is below this (mm).
const ACCEPT: f64 = 1e-6;
/// A solve that only asks whether it succeeds ([`Analysis::StatusOnly`], the held solves of a
/// drag) gives up on a component once LM has stalled far from a solution: over the last
/// `STALL_ITERS` iterations the sum of squared residuals fell by at most `STALL_DECREASE` of
/// itself, and the largest residual is still above `STALL_RESIDUAL` (mm). Such a run sits in a
/// least-squares valley of constraints that conflict, crawling until `MAX_ITERS`, and a held
/// solve runs LM up to three times (#6606). Measured on about 62,000 LM runs that succeeded
/// (the sketch and engine tests and 120 generated sketch scripts with 2,900 drags), the slowest
/// still fell by 1.4e-3 of itself over any 20 iterations while it was that far off: some cross
/// a plateau for dozens of iterations and then converge, so the threshold stays a hundred times
/// below that. Other solves keep iterating: their report names what a failure leaves violated.
const STALL_ITERS: usize = 20;
const STALL_DECREASE: f64 = 1e-5;
const STALL_RESIDUAL: f64 = 1e-4;
/// How much less it costs a solve to move a point held on a curve than any other point: such a
/// point is placed relative to the curve, so it follows the curve rather than the curve it.
const SLIDE_WEIGHT: f64 = 0.01;
/// A point that is an end of a mirror axis resists moving: damping it heavily keeps the axis
/// put when the geometry it mirrors is edited.
const MIRROR_AXIS_WEIGHT: f64 = 1e8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SolveStatus {
    /// All constraints satisfied.
    Solved,
    /// The constraints conflict (or the solver could not satisfy them); geometry was left as it
    /// was before solving.
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SolveReport {
    pub status: SolveStatus,
    /// Remaining degrees of freedom as the rank of the constraints counts them: with each
    /// infinite line's defining points free to slide along it ([`SolveReport::shown_dof`] and
    /// [`SolveReport::fully_constrained`] leave those out).
    pub dof: usize,
    /// Of `dof`, the defining points of infinite lines that slide along their line moving nothing
    /// (#28843): an infinite line has no ends, so where they sit is no freedom of the drawing.
    /// [`SolveReport::shown_dof`] leaves them out; `dof` keeps them, so a constraint that ties
    /// such a point still counts as removing a freedom.
    #[serde(default)]
    pub sliding: usize,
    pub iterations: usize,
    pub max_residual: f64,
    /// Constraints still violated after a failed solve, and the ones in `folded`.
    pub failing: Vec<String>,
    /// Constraints whose orientation (a triangle's turn, an offset's side) the solve for edited
    /// driving values flipped relative to the stored solved state, where continuation could
    /// not keep it. The solve keeps that best result (an evaluation shows it with a warning);
    /// a command that changes values refuses it.
    #[serde(default)]
    pub folded: Vec<String>,
    /// Components this solve stepped from the stored solved state to the edited values.
    #[serde(default)]
    pub continuations: usize,
    /// Warnings of a value edit that turned a line round (a line that shrank through zero and
    /// grew the other way): each names the line and asks for a check. They do not refuse the edit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turned: Vec<String>,
    /// The curves `turned` names, by id alone: the lines that came out turned round, or were taken
    /// through zero length on the way.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turned_lines: Vec<String>,
    /// The edit is solved only because the walk that follows the lines arrived: the way it was
    /// solved before the walk (one jump, then stepping the values) leaves it unsolved or with an
    /// orientation flipped. A command that changes values asks what the picks of the sketch make of
    /// the turned lines before it keeps such an edit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub walk_saved: bool,
    /// Per point: fully determined by constraints (fixed points count as determined).
    pub point_determined: Vec<bool>,
    /// Per curve: all of its defining values determined.
    pub curve_determined: Vec<bool>,
    /// Constraints that remove no degree of freedom: everything they ask for is already implied
    /// by the constraints before them (a second "vertical" on a side two rectangles share).
    /// They hold, so they are not a conflict; they are shown as redundant. Only from a full
    /// analysis, and only for components of at most a few hundred variables.
    #[serde(default)]
    pub redundant: Vec<String>,
    /// The unknowns of the largest connected group too large to solve ([`MAX_COMPONENT_VARS`]):
    /// the solve fails without a conflicting constraint to name (#5280).
    #[serde(default)]
    pub oversized: Option<usize>,
    /// A component too large to solve holds a sketch group: a sketch group joins to its axis every member
    /// point another constraint also reads.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oversized_group: bool,
    /// The solve of the 3D constraints among drawn 3D curves (#10608), for a sketch that has
    /// drawn 3D curves. Its freedoms are not in `dof` nor its failures in `status`: those are
    /// the planar sketch's, which planar edits measure themselves by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wires: Option<crate::WireReport>,
}

impl SolveReport {
    /// The warning that names a line the edit turned round, as [`SolveReport::turned`] holds it.
    pub fn turned_warning(line: &str) -> String {
        format!("{line} turned round; check the sketch")
    }

    pub fn ok(&self) -> bool {
        self.status == SolveStatus::Solved
    }
    /// No freedom left in the planar sketch, its infinite lines' points sliding along them aside
    /// (#28843).
    pub fn fully_constrained(&self) -> bool {
        self.dof.saturating_sub(self.sliding) == 0
    }
    /// The freedoms left to show: the planar sketch's, less its infinite lines' points sliding
    /// along them, and its 3D curves'.
    pub fn shown_dof(&self) -> usize {
        self.dof.saturating_sub(self.sliding).saturating_add(self.wires.as_ref().map_or(0, |w| w.dof))
    }
    /// The 3D constraints hold (or there are none).
    pub fn wires_ok(&self) -> bool {
        self.wires.as_ref().is_none_or(|w| w.ok)
    }
    /// What to show: solved, planar and 3D, and no freedom left in either.
    pub fn shown_ok(&self) -> bool {
        self.ok() && self.wires_ok()
    }
    /// Solved, and no orientation of the stored state flipped: what a value edit accepts.
    pub fn keeps_orientation(&self) -> bool {
        self.ok() && self.folded.is_empty()
    }
    /// Why a solve failed or turned over: the constraints whose orientation the edit flips,
    /// or else `conflict` of the constraints still violated (listed, comma-separated).
    pub fn failure(&self, conflict: impl FnOnce(&str) -> String) -> String {
        if let Some(n) = self.oversized {
            if self.oversized_group {
                return format!(
                    "the sketch joins {n} unknowns (point coordinates and radii) in one connected group, more than the {MAX_COMPONENT_VARS} the solver takes at once; a sketch group joins to its axis every point of it that another constraint also holds: constrain fewer of its points, fix both ends of its axis, or ungroup it"
                );
            }
            return format!(
                "the sketch joins {n} unknowns (point coordinates and radii) in one connected group, more than the {MAX_COMPONENT_VARS} the solver takes at once; a pattern joins all its copies: make fewer copies, or split them over several patterns or sketches"
            );
        }
        if self.folded.is_empty() {
            conflict(&self.failing.join(", "))
        } else {
            format!("the new values would flip the sketch over ({} would change orientation)", self.folded.join(", "))
        }
    }
}

/// Variable layout: point → (x var, y var), circle → radius var. The point coordinates come
/// first, in pairs (variables `0..points`), then the radii.
struct Layout {
    pvar: Vec<Option<usize>>,
    rvar: Vec<Option<usize>>,
    n: usize,
    /// The point coordinates' variables: `0..points`.
    points: usize,
    /// Per variable: a coordinate of a point held on a curve (point on curve, midpoint), which
    /// a solve slides along it before moving the curve (see [`SLIDE_WEIGHT`]).
    slide: Vec<bool>,
    /// Per variable: a coordinate of a point that is an end of a line used as a mirror axis
    /// (a symmetry constraint's axis). Such a line is a reference for the mirrored geometry
    /// and must not drift to satisfy an edit made to that geometry: it is made expensive to move.
    heavy: Vec<bool>,
}

impl Layout {
    /// The variable is a point coordinate.
    fn is_point(&self, v: usize) -> bool {
        v < self.points
    }
    /// The first variable of the unknown `v` belongs to: its point's x, or the radius itself.
    fn unit(&self, v: usize) -> usize {
        if self.is_point(v) { v & !1 } else { v }
    }
    /// The variables of the unknown starting at `first`.
    fn width(&self, first: usize) -> usize {
        if self.is_point(first) { 2 } else { 1 }
    }
}

/// Geometry held in place for one solve: point indices and curves whose radius is held.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hold {
    pub points: Vec<usize>,
    pub radii: Vec<usize>,
}

/// Per point: a constant for this solve (locked — fixed, fixed by a constraint, a point of a
/// fixed curve, linked — or held).
pub(crate) fn held_points(sk: &Sketch, hold: &Hold) -> Vec<bool> {
    let mut fixed = sk.locked_points();
    for p in &hold.points {
        if let Some(f) = fixed.get_mut(*p) {
            *f = true;
        }
    }
    fixed
}

fn layout(sk: &Sketch, hold: &Hold) -> Layout {
    let mut n = 0;
    let pvar: Vec<Option<usize>> = held_points(sk, hold)
        .iter()
        .map(|f| {
            if *f {
                None
            } else {
                n += 2;
                Some(n - 2)
            }
        })
        .collect();
    let points = n;
    // While a group is open, the radii outside its contents stay as they are, as the points do.
    let open = sk.open_contents().map(|(_, curves)| curves);
    let rvar = sk
        .curves
        .iter()
        .enumerate()
        .map(|(i, c)| match c.kind {
            CurveKind::Circle { .. } | CurveKind::Ellipse { .. }
                if c.link.is_none()
                    && !c.fixed
                    && !hold.radii.contains(&i)
                    && !sk.offset_circle_follows_source(i)
                    && open.as_ref().is_none_or(|inside| inside.get(i).copied().unwrap_or(false)) =>
            {
                n += 1;
                Some(n - 1)
            }
            _ => None,
        })
        .collect();
    let mut slide = vec![false; n];
    for c in &sk.constraints {
        if let ConstraintKind::PointOnCurve { p, .. } | ConstraintKind::PointAlong { p, .. } | ConstraintKind::Midpoint { p, .. } = c.kind
            && let Some(Some(v)) = pvar.get(p)
        {
            for k in [*v, *v + 1] {
                if let Some(s) = slide.get_mut(k) {
                    *s = true;
                }
            }
        }
    }
    let mut heavy = vec![false; n];
    // Mirror axes are expensive to move, so they stay put when the mirrored geometry is edited.
    for c in &sk.constraints {
        if let ConstraintKind::Symmetric { l, .. } | ConstraintKind::SymmetricLines { l, .. } = c.kind
            && let Some(CurveKind::Line { a, b }) = sk.curves.get(l).map(|cc| &cc.kind)
        {
            for pt in [*a, *b] {
                if let Some(Some(v)) = pvar.get(pt) {
                    for k in [*v, *v + 1] {
                        if let Some(h) = heavy.get_mut(k) {
                            *h = true;
                        }
                    }
                }
            }
        }
    }
    Layout { pvar, rvar, n, points, slide, heavy }
}

/// Spline shapes (pieces, polylines, rational records) built within one evaluation of a system:
/// its residuals, or its Jacobian's central differences. They are looked up by the sketch, the
/// curve and the exact bits of the point values the shape reads, and the same values build the
/// same shape, so a shape taken again is the one building it would give. A difference step on a
/// variable that is not one of a spline's leaves its shape as it was, and the blocks on one
/// spline step its variables alike, so most of those shapes repeat (#28655).
mod spline_memo {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use cad_values::{Seg2, Vec2};

    /// The sketch (its address), the curve, and the bits of its points' values.
    pub(super) type Key = (usize, usize, Vec<u64>);

    /// Values held at most, the keys' and the shapes' (a few MB); past that, new shapes are not
    /// kept.
    const MAX_VALUES: usize = 1 << 17;

    #[derive(Default)]
    pub(super) struct Memo {
        pub(super) segs: HashMap<Key, Vec<Seg2>>,
        pub(super) poly: HashMap<Key, Vec<Vec2>>,
        pub(super) records: HashMap<Key, Option<Record>>,
        held: usize,
    }

    type Record = solidcraft_kernel::api::record::brep::Curve;

    /// What a rational record holds, its knots and homogeneous coordinates, counted against the
    /// memo's room as a shape's pieces or points are.
    pub(super) fn record_size(record: &Option<Record>) -> usize {
        match record {
            Some(Record::RationalSpline { knots, homogeneous }) => knots.len().saturating_add(homogeneous.len().saturating_mul(4)),
            _ => 0,
        }
    }

    thread_local! {
        static MEMO: RefCell<Option<Memo>> = const { RefCell::new(None) };
    }

    /// The memo is open until this is dropped (also on a panic), when this opened it: an
    /// evaluation inside another shares the outer one's.
    pub(super) struct Open(bool);

    impl Drop for Open {
        fn drop(&mut self) {
            if self.0 {
                MEMO.with(|m| *m.borrow_mut() = None);
            }
        }
    }

    pub(super) fn open() -> Open {
        #[cfg(test)]
        if tests::UNMEMOIZED.with(std::cell::Cell::get) {
            return Open(false);
        }
        MEMO.with(|m| {
            let mut m = m.borrow_mut();
            if m.is_some() {
                return Open(false);
            }
            *m = Some(Memo::default());
            Open(true)
        })
    }

    pub(super) fn active() -> bool {
        MEMO.with(|m| m.borrow().is_some())
    }

    /// The shape under `key` in `map`, else the one `build` makes, kept while there is room.
    pub(super) fn shape<T: Clone>(
        key: Key,
        map: impl Fn(&mut Memo) -> &mut HashMap<Key, T>,
        size: impl FnOnce(&T) -> usize,
        build: impl FnOnce() -> T,
    ) -> T {
        if let Some(hit) = MEMO.with(|m| m.borrow_mut().as_mut().and_then(|memo| map(memo).get(&key).cloned())) {
            return hit;
        }
        let shape = build();
        MEMO.with(|m| {
            if let Some(memo) = m.borrow_mut().as_mut() {
                let held = memo.held.saturating_add(key.2.len()).saturating_add(size(&shape));
                if held <= MAX_VALUES {
                    memo.held = held;
                    map(memo).insert(key, shape.clone());
                }
            }
        });
        shape
    }

    #[cfg(test)]
    pub(super) mod tests {
        use std::cell::Cell;

        thread_local! {
            pub(super) static UNMEMOIZED: Cell<bool> = const { Cell::new(false) };
            static BUILT: Cell<usize> = const { Cell::new(0) };
        }

        pub(in super::super) fn built() {
            BUILT.with(|b| b.set(b.get() + 1));
        }

        /// The spline shapes built since the last call.
        pub(in super::super) fn take() -> usize {
            BUILT.with(|b| b.replace(0))
        }

        /// Run `f` building every spline shape afresh, as before the memo.
        pub(in super::super) fn unmemoized<R>(f: impl FnOnce() -> R) -> R {
            UNMEMOIZED.with(|u| u.set(true));
            let r = f();
            UNMEMOIZED.with(|u| u.set(false));
            r
        }
    }
}

/// Read-only view of the sketch with variable values substituted.
struct State<'a> {
    sk: &'a Sketch,
    lay: &'a Layout,
    x: &'a [f64],
}

impl State<'_> {
    fn p(&self, i: usize) -> Vec2 {
        match self.lay.pvar.get(i).copied().flatten() {
            Some(v) => Vec2::new(self.x.get(v).copied().unwrap_or(0.0), self.x.get(v + 1).copied().unwrap_or(0.0)),
            None => self.sk.points.get(i).map(|p| p.pos).unwrap_or_default(),
        }
    }
    fn line(&self, l: usize) -> (Vec2, Vec2) {
        match self.sk.curves.get(l).map(|c| &c.kind) {
            Some(CurveKind::Line { a, b }) => (self.p(*a), self.p(*b)),
            _ => (Vec2::ZERO, Vec2::X),
        }
    }
    /// Centre and radius of a circle or arc.
    fn round(&self, c: usize) -> (Vec2, f64) {
        match self.sk.curves.get(c).map(|c| &c.kind) {
            Some(CurveKind::Circle { c: ci, r }) => {
                let r = match self.lay.rvar.get(c).copied().flatten() {
                    Some(v) => self.x.get(v).copied().unwrap_or(*r),
                    None => *r,
                };
                (self.p(*ci), r)
            }
            Some(CurveKind::Arc { c: ci, a, .. }) => {
                let cc = self.p(*ci);
                (cc, cc.dist(self.p(*a)))
            }
            _ => (Vec2::ZERO, 0.0),
        }
    }
    fn is_line(&self, c: usize) -> bool {
        matches!(self.sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Line { .. }))
    }
    /// An ellipse's major and minor half-axes with trial values (#24228).
    fn ellipse_axes(&self, c: usize) -> Option<(f64, f64)> {
        match self.sk.curves.get(c).map(|x| &x.kind) {
            Some(CurveKind::Ellipse { c: ci, m, .. }) => Some((self.p(*ci).dist(self.p(*m)), self.radius_of(c))),
            _ => None,
        }
    }
    fn is_freeform(&self, c: usize) -> bool {
        self.sk.curves.get(c).is_some_and(|c| c.kind.is_freeform())
    }
    /// What `build` makes of curve `c` with trial values: for a spline, through [`spline_memo`]
    /// while one is open.
    fn memoized<T: Clone>(
        &self,
        c: usize,
        map: impl Fn(&mut spline_memo::Memo) -> &mut std::collections::HashMap<spline_memo::Key, T>,
        size: impl FnOnce(&T) -> usize,
        build: impl FnOnce() -> T,
    ) -> T {
        let Some(CurveKind::Spline { pts, handles, .. }) = self.sk.curves.get(c).map(|c| &c.kind) else { return build() };
        #[cfg(test)]
        let build = || {
            spline_memo::tests::built();
            build()
        };
        if !spline_memo::active() {
            return build();
        }
        let bits = pts
            .iter()
            .chain(handles)
            .flat_map(|i| {
                let q = self.p(*i);
                [q.x.to_bits(), q.y.to_bits()]
            })
            .collect();
        spline_memo::shape((std::ptr::from_ref(self.sk).addr(), c, bits), map, size, build)
    }
    /// Polyline of a free-form curve with trial values.
    fn poly(&self, c: usize) -> Vec<Vec2> {
        self.memoized(c, |m| &mut m.poly, Vec::len, || self.built_poly(c))
    }
    fn built_poly(&self, c: usize) -> Vec<Vec2> {
        match self.sk.curves.get(c).map(|c| &c.kind) {
            Some(CurveKind::Ellipse { c: ci, m, r }) => {
                let r = match self.lay.rvar.get(c).copied().flatten() {
                    Some(v) => self.x.get(v).copied().unwrap_or(*r),
                    None => *r,
                };
                crate::curves::ellipse_polyline(self.p(*ci), self.p(*m), r)
            }
            Some(CurveKind::Spline { pts, control, degree, periodic, nurbs, handles }) => {
                let p = self.spline_points(pts, *periodic && !*control);
                if handles.is_empty() || *control {
                    crate::curves::spline_polyline_mode(&p, *control, *degree, *periodic, nurbs.as_ref())
                } else {
                    let handles: Vec<Vec2> = handles.iter().map(|point| self.p(*point)).collect();
                    crate::curves::spline_polyline_with_handles(&p, &handles, *periodic)
                }
            }
            Some(CurveKind::Conic { a, b, apex, rho }) => crate::curves::conic_polyline(self.p(*a), self.p(*apex), self.p(*b), *rho),
            _ => Vec::new(),
        }
    }
    /// Point-on-curve constraints use the exact shape. A polyline residual would move an
    /// exact crossing onto its chord, changing geometry merely by splitting it.
    /// The spline's points as its shape reads them: a fit spline closed by `closes` (its last
    /// point is its first); a closed control spline keeps its own distinct control points.
    fn spline_points(&self, pts: &[usize], closes: bool) -> Vec<Vec2> {
        let mut points: Vec<Vec2> = pts.iter().map(|i| self.p(*i)).collect();
        if closes
            && let Some(first) = points.first().copied()
            && let Some(last) = points.last_mut()
        {
            *last = first;
        }
        points
    }
    fn freeform_dist(&self, c: usize, q: Vec2) -> f64 {
        let segs: Vec<Seg2> = match self.sk.curves.get(c).map(|c| &c.kind) {
            Some(CurveKind::Ellipse { c: ci, m, .. }) => {
                let center = self.p(*ci);
                let u = self.p(*m) - center;
                let a = u.len();
                let r = self.radius_of(c);
                if a <= 1e-12 || r <= 1e-12 {
                    return q.dist(center);
                }
                let delta = q - center;
                let x = delta.dot(u) / (a * a);
                let y = delta.cross(u) / (a * r);
                return (x.det_hypot(y) - 1.0) * a.min(r);
            }
            Some(CurveKind::Spline { pts, control, periodic, degree, nurbs, .. }) => {
                let p = self.spline_points(pts, *periodic && !*control);
                if p.len() < 2 {
                    return q.dist(p.first().copied().unwrap_or_default());
                }
                // A general weighted spline has no Seg2 form. Its display chords pull an
                // on-curve point off the spline, including points used as Break/Trim boundaries.
                if let Some(record) =
                    nurbs.as_ref().and_then(|n| self.memoized(c, |m| &mut m.records, spline_memo::record_size, || n.rational_record(&p, *degree)))
                {
                    let Some(hit) = solidcraft_kernel::curves::closest_point(&record, [q.x, q.y, 0.0], 1e-9).ok().flatten() else {
                        return f64::INFINITY;
                    };
                    let Some(CurveAt::Velocity { first: tangent, .. }) =
                        solidcraft_kernel::curves::curve_at(&record, hit.parameter, CurveOrder::Velocity).ok().flatten()
                    else {
                        return f64::INFINITY;
                    };
                    let delta = q - Vec2::new(hit.point[0], hit.point[1]);
                    return delta.len().copysign(Vec2::new(tangent.x, tangent.y).cross(delta));
                }
                if *control
                    && let Some(hit) = solidcraft_kernel::curves::bspline_closest(
                        &p,
                        *degree,
                        *periodic,
                        nurbs.as_ref().map(|n| n.knots.as_slice()),
                        nurbs.as_ref().map(|n| n.weights.as_slice()),
                        q,
                    )
                {
                    return hit.signed_dist;
                }
                self.segs(c)
            }
            Some(CurveKind::Conic { .. }) => self.segs(c),
            _ => Vec::new(),
        };
        if segs.is_empty() {
            return crate::curves::polyline_signed_dist(&self.poly(c), q);
        }
        let mut order: Vec<(f64, usize)> =
            segs.iter().enumerate().map(|(i, seg)| (solidcraft_kernel::curves::seg_ctrl_aabb_dist2(seg, q), i)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let mut best_d = f64::INFINITY;
        let mut best_signed = f64::INFINITY;
        let mut best_idx = usize::MAX;
        for (lb2, idx) in order {
            if best_d.is_finite() {
                let tol = best_d + 1e-12 * (1.0 + best_d);
                if lb2 > tol * tol {
                    break;
                }
            }
            let Some(seg) = segs.get(idx) else { continue };
            let t = seg.closest_param(q);
            let delta = q - seg.point_at(t);
            let d = delta.len();
            let signed = if seg.derivative(t).cross(delta) >= 0.0 { d } else { -d };
            if d < best_d || (d == best_d && idx < best_idx) {
                best_d = d;
                best_signed = signed;
                best_idx = idx;
            }
        }
        if best_d.is_finite() { best_signed } else { crate::curves::polyline_signed_dist(&self.poly(c), q) }
    }
    /// The exact pieces of any curve with trial values, from its start: a circle from sketch +X
    /// and an ellipse from its major-axis end, both counter-clockwise, an ellipse as four exact
    /// conic quarters.
    fn segs(&self, c: usize) -> Vec<Seg2> {
        self.memoized(c, |m| &mut m.segs, Vec::len, || self.built_segs(c))
    }
    fn built_segs(&self, c: usize) -> Vec<Seg2> {
        match self.sk.curves.get(c).map(|c| &c.kind) {
            Some(CurveKind::Line { a, b }) => vec![Seg2::Line { a: self.p(*a), b: self.p(*b) }],
            Some(CurveKind::Circle { .. }) => {
                let (center, radius) = self.round(c);
                vec![Seg2::Arc { center, radius, start: 0.0, sweep: std::f64::consts::TAU }]
            }
            Some(CurveKind::Arc { c: ci, a, .. }) => {
                let (center, radius) = self.round(c);
                let start = (self.p(*a) - self.p(*ci)).angle();
                let mut sweep = self.arc_sweep(c).abs();
                if sweep <= 1e-12 {
                    sweep = std::f64::consts::TAU;
                }
                vec![Seg2::Arc { center, radius, start, sweep }]
            }
            Some(CurveKind::Ellipse { c: ci, m, .. }) => {
                let center = self.p(*ci);
                let u = self.p(*m) - center;
                let v = u.perp().normalized().unwrap_or(Vec2::ZERO) * self.radius_of(c);
                let corner = [u, v, -u, -v, u];
                corner
                    .windows(2)
                    .filter_map(|w| match w {
                        [x, y] => Some(Seg2::Conic { a: center + *x, apex: center + *x + *y, b: center + *y, w: std::f64::consts::FRAC_1_SQRT_2 }),
                        _ => None,
                    })
                    .collect()
            }
            Some(CurveKind::Spline { pts, control, degree, periodic, nurbs, handles }) => {
                let p = self.spline_points(pts, *periodic && !*control);
                if p.len() < 2 {
                    return Vec::new();
                }
                if let Some(nurbs) = nurbs {
                    nurbs.segs(&p, *degree).unwrap_or_default()
                } else if *control && *periodic {
                    let pieces = crate::nurbs::closed_control_beziers(&p, *degree).unwrap_or_default();
                    pieces.iter().filter_map(|span| solidcraft_geom::bezier(span)).collect()
                } else if *control {
                    let k = (*degree as usize).min(cad_values::MAX_BEZIER_DEGREE).min(p.len().saturating_sub(1)).max(1);
                    crate::curves::bspline_beziers(&p, k).iter().filter_map(|span| solidcraft_geom::bezier(span)).collect()
                } else if !handles.is_empty() {
                    let handles: Vec<Vec2> = handles.iter().map(|point| self.p(*point)).collect();
                    crate::curves::fit_beziers_with_handles(&p, &handles, *periodic)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 })
                        .collect()
                } else {
                    crate::curves::fit_beziers_mode(&p, *periodic)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 })
                        .collect()
                }
            }
            Some(CurveKind::Conic { a, b, apex, rho }) => {
                vec![Seg2::Conic { a: self.p(*a), b: self.p(*b), apex: self.p(*apex), w: rho / (1.0 - rho).max(1e-9) }]
            }
            None => Vec::new(),
        }
    }
    /// Where a point at share `at` of curve `c`'s length lies, with trial values.
    fn along(&self, c: usize, at: f64) -> Vec2 {
        crate::curves::point_along(&self.segs(c), at).unwrap_or_default()
    }
    /// Radius of a circle or arc; an ellipse's minor radius.
    fn radius_of(&self, c: usize) -> f64 {
        match self.sk.curves.get(c).map(|x| &x.kind) {
            Some(CurveKind::Ellipse { r, .. }) => match self.lay.rvar.get(c).copied().flatten() {
                Some(v) => self.x.get(v).copied().unwrap_or(*r),
                None => *r,
            },
            _ => self.round(c).1,
        }
    }
    /// Length along an arc (counter-clockwise from its start).
    fn arc_length(&self, c: usize) -> f64 {
        match self.sk.curves.get(c).map(|c| &c.kind) {
            Some(CurveKind::Arc { c: ci, a, b }) => {
                let (cc, pa, pb) = (self.p(*ci), self.p(*a), self.p(*b));
                let mut sw = (pb - cc).angle() - (pa - cc).angle();
                while sw <= 1e-12 {
                    sw += std::f64::consts::TAU;
                }
                cc.dist(pa) * sw
            }
            _ => 0.0,
        }
    }
    fn arc_sweep(&self, c: usize) -> f64 {
        let Some(curve) = self.sk.curves.get(c) else { return 0.0 };
        let CurveKind::Arc { c: cp, a, b } = curve.kind else { return 0.0 };
        let sweep = ((self.p(b) - self.p(cp)).angle() - (self.p(a) - self.p(cp)).angle()).rem_euclid(std::f64::consts::TAU);
        if curve.reversed { -sweep } else { sweep }
    }
    /// What a line-to-circle distance measures: the gap from line `l` to the edge of circle or
    /// arc `c`, or (`inside`) how far the edge reaches past the line, or (`far`) the distance
    /// to the far edge of the circle.
    fn line_circle_gap(&self, l: usize, c: usize, inside: bool, far: bool) -> f64 {
        let (a, b) = self.line(l);
        let (cc, r) = self.round(c);
        let d = line_dist(cc, a, b).abs();
        if far {
            d + r
        } else if inside {
            r - d
        } else {
            d - r
        }
    }
    /// What a point-to-circle distance measures: the gap from point `p` to the edge of circle
    /// or arc `c`, or (`inside`) how far within the edge the point lies, or (`far`) the distance
    /// to the far edge, across the centre; along `axis`.
    fn point_circle_gap(&self, p: usize, c: usize, inside: bool, far: bool, axis: LinearAxis) -> f64 {
        let (cc, r) = self.round(c);
        cad_geom::sketch::circle_edge_gap(cad_geom::sketch::apart_along(cc, self.p(p), axis.dir()).0, r, inside, far)
    }
    /// What a distance between two circles or arcs measures, as they lie (`circles`), along
    /// `axis`.
    fn circle_circle_gap(&self, a: usize, b: usize, circles: TwoCircles, axis: LinearAxis) -> f64 {
        let (ca, ra) = self.round(a);
        let (cb, rb) = self.round(b);
        circles.gap(cad_geom::sketch::apart_along(ca, cb, axis.dir()).0, ra, rb)
    }
    /// What a distance between two circles or arcs reads, as they lie: the gap, kept a distance
    /// when a far edge has since moved inside the other circle ([`TwoCircles::measured`]).
    fn circle_circle_measured(&self, a: usize, b: usize, circles: TwoCircles, axis: LinearAxis) -> f64 {
        let (ca, ra) = self.round(a);
        let (cb, rb) = self.round(b);
        circles.measured(cad_geom::sketch::apart_along(ca, cb, axis.dir()).0, ra, rb)
    }
    fn slot_length(&self, a: usize, b: usize) -> f64 {
        let (ca, ra) = self.round(a);
        let (cb, rb) = self.round(b);
        ca.dist(cb) + ra + rb
    }
    /// Curvature vector of a curve at its point `p` (towards the centre of curvature).
    fn curvature_at(&self, c: usize, p: usize) -> Vec2 {
        let Some(kind) = self.sk.curves.get(c).map(|c| &c.kind) else { return Vec2::ZERO };
        match kind {
            CurveKind::Line { .. } | CurveKind::Ellipse { .. } => Vec2::ZERO,
            CurveKind::Circle { .. } | CurveKind::Arc { .. } => {
                let (cc, r) = self.round(c);
                (cc - self.p(p)) / (r * r).max(1e-24)
            }
            CurveKind::Spline { pts, control, degree, periodic, nurbs, handles } => {
                let q = self.spline_points(pts, *periodic && !*control);
                let at_end = pts.last() == Some(&p) && pts.first() != Some(&p);
                if handles.is_empty() || *control {
                    crate::curves::end_curvature(&|t| crate::curves::spline_point_mode(&q, *control, *degree, *periodic, nurbs.as_ref(), t), at_end)
                } else {
                    let handles: Vec<Vec2> = handles.iter().map(|point| self.p(*point)).collect();
                    crate::curves::end_curvature(&|t| crate::curves::spline_point_with_handles(&q, &handles, *periodic, t), at_end)
                }
            }
            CurveKind::Conic { a, b, apex, rho } => {
                let (pa, pb, px) = (self.p(*a), self.p(*b), self.p(*apex));
                crate::curves::end_curvature(&|t| crate::curves::conic_point(pa, px, pb, *rho, t), p == *b)
            }
        }
    }
    /// Direction of curve `c` where it passes nearest `q` (not of unit length), read from its
    /// exact pieces, or for a general weighted spline (no `Seg2` form) from its rational curve,
    /// as [`State::freeform_dist`] reads it.
    fn direction_nearest(&self, c: usize, q: Vec2) -> Option<Vec2> {
        if let Some(CurveKind::Spline { pts, control, periodic, degree, nurbs: Some(n), .. }) = self.sk.curves.get(c).map(|c| &c.kind) {
            let p = self.spline_points(pts, *periodic && !*control);
            if let Some(record) = self.memoized(c, |m| &mut m.records, spline_memo::record_size, || n.rational_record(&p, *degree)) {
                let hit = solidcraft_kernel::curves::closest_point(&record, [q.x, q.y, 0.0], 1e-9).ok().flatten()?;
                let Some(CurveAt::Velocity { first, .. }) =
                    solidcraft_kernel::curves::curve_at(&record, hit.parameter, CurveOrder::Velocity).ok().flatten()
                else {
                    return None;
                };
                return Some(Vec2::new(first.x, first.y));
            }
        }
        let mut best: Option<(f64, Vec2)> = None;
        for seg in self.segs(c) {
            let t = seg.closest_param(q);
            let d = q.dist(seg.point_at(t));
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, seg.derivative(t)));
            }
        }
        best.map(|(_, d)| d)
    }
    /// Unit tangent of any curve at point `p`: at its own end for an open free-form curve, else
    /// where its exact pieces pass nearest `p` (a point held on it, or the end of another curve
    /// joined to it by Coincident).
    fn tangent_at(&self, c: usize, p: usize) -> Option<Vec2> {
        match self.sk.curves.get(c).map(|c| &c.kind)? {
            CurveKind::Line { a, b } => cad_geom::sketch::line_direction(self.p(*a), self.p(*b)),
            CurveKind::Circle { .. } | CurveKind::Arc { .. } => (self.p(p) - self.round(c).0).perp().normalized(),
            // Not at its own end: a point held on the curve, or another curve's end joined to it.
            // An ellipse has no end.
            kind @ (CurveKind::Spline { .. } | CurveKind::Conic { .. }) if kind.ends().is_none_or(|(s, e)| p != s && p != e) => {
                self.direction_nearest(c, self.p(p))?.normalized()
            }
            CurveKind::Ellipse { .. } => self.direction_nearest(c, self.p(p))?.normalized(),
            CurveKind::Spline { pts, control, periodic, handles, .. } => {
                let q = self.spline_points(pts, *periodic && !*control);
                if handles.is_empty() {
                    crate::curves::spline_end_tangent_mode(&q, *control, *periodic, pts.last() == Some(&p) && pts.first() != Some(&p))
                } else {
                    let handles: Vec<Vec2> = handles.iter().map(|point| self.p(*point)).collect();
                    crate::curves::spline_end_tangent_with_handles(&q, &handles, *periodic, pts.last() == Some(&p) && pts.first() != Some(&p))
                }
            }
            CurveKind::Conic { a, b, apex, .. } => {
                if p == *a {
                    (self.p(*apex) - self.p(*a)).normalized()
                } else {
                    (self.p(*b) - self.p(*apex)).normalized()
                }
            }
        }
    }
}

fn wrap_angle(a: f64) -> f64 {
    let t = std::f64::consts::TAU;
    let mut a = a % t;
    if a > std::f64::consts::PI {
        a -= t;
    } else if a <= -std::f64::consts::PI {
        a += t;
    }
    a
}

/// Put every pierced point where the curve of the other sketch crosses this sketch's plane
/// (#3599). The point is held there (it is locked), so the solve keeps it: the crossing is a
/// fact about the two sketches, not something the iteration works out.
fn place_pierced_points(sk: &mut Sketch) {
    let places: Vec<(usize, Vec2)> = sk
        .constraints
        .iter()
        .filter_map(|c| match &c.kind {
            ConstraintKind::Pierce { p, plane, world, .. } => crate::pierce::pierce_point_world(plane, world).map(|at| (*p, at)),
            _ => None,
        })
        .collect();
    for (p, at) in places {
        if let Some(point) = sk.points.get_mut(p) {
            point.pos = at;
        }
    }
}

/// Distance from `p` to the infinite line through `a`, `b` (signed by side).
/// What a tangent to a free-form curve has to bring to zero, from the signed gaps of the curve's
/// samples to the other curve (`closed`: the samples run round): the extremum of the gap nearest
/// zero, refined between the samples by the parabola through its neighbours. Curves that cross
/// have a zero gap too, but no extremum there, so a crossing is not taken for a touch (#11535).
/// An open curve's ends count as extrema too: a touch at its end, or a monotone gap (an open
/// curve running away from the other), takes the gap nearest zero.
fn touch_gap(gaps: &[f64], closed: bool) -> f64 {
    let n = gaps.len();
    let at = |i: usize, back: bool| -> Option<f64> {
        let j = match (back, closed) {
            (true, true) => (i + n - 1) % n,
            (false, true) => (i + 1) % n,
            (true, false) => i.checked_sub(1)?,
            (false, false) => i + 1,
        };
        gaps.get(j).copied()
    };
    let mut best: Option<f64> = None;
    for (i, &g) in gaps.iter().enumerate() {
        let (Some(p), Some(q)) = (at(i, true), at(i, false)) else { continue };
        if !((g >= p && g >= q) || (g <= p && g <= q)) {
            continue;
        }
        let bend = p - 2.0 * g + q;
        let v = if bend.abs() > 1e-15 { g - (q - p) * (q - p) / (8.0 * bend) } else { g };
        let v = if v.is_finite() { v } else { g };
        if best.is_none_or(|b| v.abs() < b.abs()) {
            best = Some(v);
        }
    }
    // An open curve's ends are extrema of its gap too (a touch at its end, or a gap that is
    // monotone and has no other extremum).
    if !closed && let (Some(&first), Some(&last)) = (gaps.first(), gaps.last()) {
        for end in [first, last] {
            if best.is_none_or(|b| end.abs() < b.abs()) {
                best = Some(end);
            }
        }
    }
    best.unwrap_or(0.0)
}

fn line_dist(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let d = b - a;
    let l = d.len().max(1e-12);
    d.cross(p - a) / l
}

/// Residual rows of one constraint.
fn residuals(s: &State, k: &ConstraintKind, out: &mut Vec<f64>) {
    use ConstraintKind::*;
    match *k {
        PatternPoint { p, q, center, angle, mut offset, directions } => {
            for (l, distance) in directions.into_iter().flatten() {
                let (a, b) = s.line(l);
                let u = (b - a).normalized().unwrap_or(Vec2::ZERO);
                offset += u * distance.x + u.perp() * distance.y;
            }
            let c = center.map(|c| s.p(c)).unwrap_or(Vec2::ZERO);
            let d = s.p(p) - c;
            let (sin, cos) = angle.det_sin_cos();
            let delta = s.p(q) - c - Vec2::new(d.x * cos - d.y * sin, d.x * sin + d.y * cos) - offset;
            out.extend([delta.x, delta.y]);
        }
        PatternRadius { a, b } => out.push(s.radius_of(a) - s.radius_of(b)),
        // Offset distances drive derived geometry in refresh_offsets, never source DOFs. A
        // pattern's spacing drives its relations, or, driven, its block.
        OffsetDistance { .. } | PatternSpacing { .. } => {}
        Coincident { p, q } => {
            let d = s.p(p) - s.p(q);
            out.extend([d.x, d.y]);
        }
        PointAlong { p, c, at } => {
            let d = s.p(p) - s.along(c, at);
            out.extend([d.x, d.y]);
        }
        PointOnCurve { p, c } => {
            let pp = s.p(p);
            if s.is_freeform(c) {
                out.push(s.freeform_dist(c, pp));
            } else if s.is_line(c) {
                let (a, b) = s.line(c);
                out.push(line_dist(pp, a, b));
            } else {
                let (cc, r) = s.round(c);
                out.push(pp.dist(cc) - r);
            }
        }
        Horizontal { l } => {
            let (a, b) = s.line(l);
            let scale = if s.sk.curves.get(l).is_some_and(|c| c.infinite) { (b - a).len().max(1e-12) } else { 1.0 };
            // An infinite line's defining points may be very close together. Its visible
            // direction must remain horizontal even when their separation is below the
            // distance tolerance, so measure direction rather than endpoint distance.
            out.push((b.y - a.y) / scale);
        }
        Vertical { l } => {
            let (a, b) = s.line(l);
            let scale = if s.sk.curves.get(l).is_some_and(|c| c.infinite) { (b - a).len().max(1e-12) } else { 1.0 };
            out.push((b.x - a.x) / scale);
        }
        HorizontalPoints { p, q } => out.push(s.p(q).y - s.p(p).y),
        VerticalPoints { p, q } => out.push(s.p(q).x - s.p(p).x),
        // A line normal to a circle or arc (#29416): its line runs through the centre.
        Perpendicular { a, b } if !(s.is_line(a) && s.is_line(b)) => {
            let (l, c) = if s.is_line(a) { (a, b) } else { (b, a) };
            let (p0, p1) = s.line(l);
            out.push(line_dist(s.round(c).0, p0, p1));
        }
        Parallel { a, b } | Perpendicular { a, b } => {
            let (a0, a1) = s.line(a);
            let (b0, b1) = s.line(b);
            let (da, db) = (a1 - a0, b1 - b0);
            // The sine (parallel) or cosine (perpendicular) of the angle between the lines:
            // independent of their lengths, so the solver can't satisfy it by shrinking a line
            // to nothing (scaling by the summed lengths did, collapsing dragged rectangles).
            let scale = (da.len() * db.len()).max(1e-12);
            let v = if matches!(k, Parallel { .. }) { da.cross(db) } else { da.dot(db) };
            out.push(v / scale);
        }
        Collinear { a, b } => {
            let (a0, a1) = s.line(a);
            let (b0, b1) = s.line(b);
            out.push(line_dist(b0, a0, a1));
            out.push(line_dist(b1, a0, a1));
        }
        Tangent { a, b } => {
            let (la, lb) = (s.is_line(a), s.is_line(b));
            if s.is_freeform(a) || s.is_freeform(b) {
                // Without a shared end point: the curves touch (an extremum of the gap is zero).
                let (f, o) = if s.is_freeform(a) { (a, b) } else { (b, a) };
                let mut poly = s.poly(f);
                // A closed curve's polyline ends where it starts: its samples run round.
                let closed = poly.len() > 2 && poly.first().zip(poly.last()).is_some_and(|(p, q)| p.dist(*q) < 1e-9);
                if closed {
                    poly.pop();
                }
                // Signed gaps (smooth through zero, unlike their sizes).
                let gaps: Vec<f64> = if s.is_line(o) {
                    let (p0, p1) = s.line(o);
                    poly.iter().map(|q| line_dist(*q, p0, p1)).collect()
                } else if s.is_freeform(o) {
                    let other = s.poly(o);
                    poly.iter().map(|q| crate::curves::polyline_signed_dist(&other, *q)).collect()
                } else {
                    let (cc, r) = s.round(o);
                    poly.iter().map(|q| q.dist(cc) - r).collect()
                };
                let d = touch_gap(&gaps, closed);
                out.push(if d.is_finite() { d } else { 0.0 });
            } else if la || lb {
                let (l, c) = if la { (a, b) } else { (b, a) };
                let (p0, p1) = s.line(l);
                let (cc, r) = s.round(c);
                out.push(line_dist(cc, p0, p1).abs() - r);
            } else {
                let (c1, r1) = s.round(a);
                let (c2, r2) = s.round(b);
                let d = c1.dist(c2);
                let ext = d - (r1 + r2);
                let int = d - (r1 - r2).abs();
                out.push(if ext.abs() <= int.abs() { ext } else { int });
            }
        }
        Equal { a, b } => {
            if s.is_line(a) {
                let (a0, a1) = s.line(a);
                let (b0, b1) = s.line(b);
                out.push(a0.dist(a1) - b0.dist(b1));
            } else if let (Some((major_a, minor_a)), Some((major_b, minor_b))) = (s.ellipse_axes(a), s.ellipse_axes(b)) {
                // Two ellipses of one size: both half-axes alike (#24228).
                out.extend([major_a - major_b, minor_a - minor_b]);
            } else {
                out.push(s.round(a).1 - s.round(b).1);
            }
        }
        Concentric { a, b } => {
            let d = s.round(a).0 - s.round(b).0;
            out.extend([d.x, d.y]);
        }
        Midpoint { p, l } => {
            // A line's middle is its ends' mean; an arc's is the point halfway along it, which
            // is not the middle of its chord.
            let middle = if matches!(s.sk.curves.get(l).map(|c| &c.kind), Some(CurveKind::Arc { .. })) {
                s.along(l, 0.5)
            } else {
                let (a, b) = s.line(l);
                (a + b) * 0.5
            };
            let d = s.p(p) - middle;
            out.extend([d.x, d.y]);
        }
        Symmetric { p, q, l } => {
            let (a, b) = s.line(l);
            let (pp, qq) = (s.p(p), s.p(q));
            let dir = b - a;
            let len = dir.len().max(1e-12);
            out.push(line_dist((pp + qq) * 0.5, a, b));
            out.push((qq - pp).dot(dir) / len);
        }
        SymmetricLines { a, b, l } => {
            let (o, e) = s.line(l);
            let (a0, a1) = s.line(a);
            let (b0, b1) = s.line(b);
            if let (Some(axis), Some(dir), Some(_)) = ((e - o).normalized(), (a1 - a0).normalized(), (b1 - b0).normalized())
                && s.is_line(a)
                && s.is_line(b)
                && s.is_line(l)
            {
                let reflect = |v: Vec2| axis * (2.0 * v.dot(axis)) - v;
                let anchor = reflect(a0 - o);
                let direction = reflect(dir);
                // Each end of b lies on the reflected infinite line. Neither row sets an
                // endpoint's position along that line or depends on the ordering of b's ends.
                out.extend([direction.cross(b0 - o - anchor), direction.cross(b1 - o - anchor)]);
            } else {
                // A line without a direction cannot satisfy line symmetry.
                out.extend([1.0, 1.0]);
            }
        }
        Fix { .. } => {}
        // A pierce holds its point where the other sketch's curve crosses this sketch's
        // plane: the point is placed there before the solve and kept there (it is
        // locked), so the constraint adds no rows of its own.
        Pierce { .. } => {}
        // A distance within convergence tolerance of zero means coincidence: two
        // component rows keep both directions constrained even when the points meet.
        Distance { p, q, value } if value.abs() <= TOL => {
            let d = s.p(p) - s.p(q);
            out.extend([d.x, d.y]);
        }
        Distance { p, q, value } => out.push(s.p(p).dist(s.p(q)) - value),
        // At zero the signed component has the same solutions as its magnitude, but keeps
        // a nonzero derivative when the points line up for freedom and redundancy analysis.
        DistanceX { p, q, value: 0.0 } => out.push(s.p(q).x - s.p(p).x),
        DistanceY { p, q, value: 0.0 } => out.push(s.p(q).y - s.p(p).y),
        DistanceX { p, q, value } => out.push((s.p(q).x - s.p(p).x).abs() - value),
        DistanceY { p, q, value } => out.push((s.p(q).y - s.p(p).y).abs() - value),
        PointLineDistance { p, l, value } => {
            let (a, b) = s.line(l);
            let d = line_dist(s.p(p), a, b);
            // At zero this is point-on-line; the signed distance retains its slope.
            out.push(if value.abs() <= TOL { d } else { d.abs() - value });
        }
        LineCircleDistance { l, c, value, inside, far } => out.push(s.line_circle_gap(l, c, inside, far) - value),
        PointCircleDistance { p, c, value, inside, far, axis } => out.push(s.point_circle_gap(p, c, inside, far, axis) - value),
        CircleCircleDistance { a, b, value, circles, axis } => out.push(s.circle_circle_gap(a, b, circles, axis) - value),
        // A length within convergence tolerance of zero means the line's two ends meet:
        // the component rows keep both directions constrained even when they do, the way a
        // coincidence does (the same treatment a distance of zero gets above).
        Length { l, value } if value.abs() <= TOL => {
            let (a, b) = s.line(l);
            out.extend([b.x - a.x, b.y - a.y]);
        }
        Length { l, value } => {
            let (a, b) = s.line(l);
            out.push(a.dist(b) - value);
        }
        LineAngle { l, value } => {
            let (a, b) = s.line(l);
            // A dimension with no typed length must not satisfy its angle by collapsing
            // the line. Scale with the original geometry, independently of the unknowns.
            let scale = match s.sk.curves.get(l).map(|c| &c.kind) {
                Some(CurveKind::Line { a, b }) => s.sk.point(*a).zip(s.sk.point(*b)).map(|(a, b)| a.dist(b)).unwrap_or(1.0),
                _ => 1.0,
            };
            out.push(wrap_angle((b - a).angle() - value) * scale.max(1.0));
        }
        ArcSweep { c, value } => out.push((s.arc_sweep(c) - value) * s.sk.radius(c).unwrap_or(1.0).max(1.0)),
        SlotOverallLength { a, b, value } => out.push(s.slot_length(a, b) - value),
        Radius { c, value } => out.push(s.radius_of(c) - value),
        Diameter { c, value } => out.push(2.0 * s.round(c).1 - value),
        Angle { a, b, value, flip } => {
            let (a0, a1) = s.line(a);
            let (b0, b1) = s.line(b);
            let (da, db) = (a1 - a0, b1 - b0);
            let ang = da.cross(db).det_atan2(da.dot(db));
            let scale = 0.5 * (da.len() + db.len());
            let target = if flip { value + std::f64::consts::PI } else { value };
            out.push(wrap_angle(ang - target) * scale.max(1e-6));
        }
        Smooth { a, b } => {
            let Some((pa, pb)) = s.sk.smooth_ends(a, b) else {
                out.extend([0.0, 0.0]);
                return;
            };
            let (u, v) = (s.tangent_at(a, pa), s.tangent_at(b, pb));
            // The curvature vectors of two curves tangent at their joint both lie across the
            // tangent, so only their difference across it is asked for: their difference along
            // it is zero once the tangent holds. Asked for as well, it is not quite zero (each
            // curvature is measured with a finite step), so the three rows had no common zero,
            // and a tightly curved pair stopped short of the acceptance and was refused as
            // over-constrained. Neither curve has a tangent there when both end legs have no
            // length: then there is no direction to measure across, and both components are
            // asked for, so the curvatures still have to match.
            let k = s.curvature_at(a, pa) - s.curvature_at(b, pb);
            match u.or(v) {
                Some(t) => {
                    out.push(u.zip(v).map_or(0.0, |(u, v)| u.cross(v) * 10.0));
                    out.push(k.dot(t.perp()) * 100.0);
                }
                None => out.extend([k.x * 100.0, k.y * 100.0]),
            }
        }
        ArcLength { c, value } => out.push(s.arc_length(c) - value),
        LinearDiameter { p, l, value } => {
            let (a, b) = s.line(l);
            out.push(2.0 * line_dist(s.p(p), a, b).abs() - value);
        }
    }
}

/// Measured value of a dimension (for driven dimensions).
fn measure(s: &State, k: &ConstraintKind) -> Option<f64> {
    use ConstraintKind::*;
    Some(match *k {
        Distance { p, q, .. } => s.p(p).dist(s.p(q)),
        DistanceX { p, q, .. } => (s.p(q).x - s.p(p).x).abs(),
        DistanceY { p, q, .. } => (s.p(q).y - s.p(p).y).abs(),
        PointLineDistance { p, l, .. } => {
            let (a, b) = s.line(l);
            line_dist(s.p(p), a, b).abs()
        }
        LineCircleDistance { l, c, inside, far, .. } => s.line_circle_gap(l, c, inside, far),
        // A reference dimension whose point has since crossed the edge still reads a distance.
        PointCircleDistance { p, c, inside, far, axis, .. } => s.point_circle_gap(p, c, inside, far, axis).abs(),
        CircleCircleDistance { a, b, circles, axis, .. } => s.circle_circle_measured(a, b, circles, axis),
        Length { l, .. } => {
            let (a, b) = s.line(l);
            a.dist(b)
        }
        LineAngle { l, value } => {
            let (a, b) = s.line(l);
            value + wrap_angle((b - a).angle() - value)
        }
        ArcSweep { c, .. } => s.arc_sweep(c),
        SlotOverallLength { a, b, .. } => s.slot_length(a, b),
        Radius { c, .. } => s.radius_of(c),
        Diameter { c, .. } => 2.0 * s.round(c).1,
        Angle { a, b, flip, .. } => {
            let (a0, a1) = s.line(a);
            let (b0, b1) = s.line(b);
            let (da, db) = (a1 - a0, b1 - b0);
            let ang = da.cross(db).det_atan2(da.dot(db)) - if flip { std::f64::consts::PI } else { 0.0 };
            ang.rem_euclid(std::f64::consts::TAU)
        }
        ArcLength { c, .. } => s.arc_length(c),
        LinearDiameter { p, l, .. } => {
            let (a, b) = s.line(l);
            2.0 * line_dist(s.p(p), a, b).abs()
        }
        OffsetDistance { ref output, reverse, .. } => {
            let index = s.sk.offsets.iter().position(|o| o.owns_output(output))?;
            let d = s.sk.driven_offset(index)?.distance(&|p| s.p(p), &|c| s.round(c))?;
            if reverse { -d } else { d }
        }
        PatternSpacing { ref pattern, second, .. } => s.sk.measured_spacing(pattern, second, &|i| s.p(i), &|l| s.line(l))?,
        _ => return None,
    })
}

/// What a dimension measures on the sketch as it stands (mm, radians for angles); `None` for a
/// constraint that is not a dimension.
pub fn measure_dimension(sk: &Sketch, k: &ConstraintKind) -> Option<f64> {
    let lay = Layout { pvar: vec![None; sk.points.len()], rvar: vec![None; sk.curves.len()], n: 0, points: 0, slide: Vec::new(), heavy: Vec::new() };
    measure(&State { sk, lay: &lay, x: &[] }, k).filter(|v| v.is_finite())
}

/// Where the point at share `at` (0 to 1) of curve `c`'s length lies on the sketch as it stands,
/// measured from the curve's start as [`ConstraintKind::PointAlong`] measures it; `None` for an
/// unknown curve, a share out of range or a curve with no length to share.
pub fn point_along(sk: &Sketch, c: usize, at: f64) -> Option<Vec2> {
    if !(at.is_finite() && (0.0..=1.0).contains(&at)) {
        return None;
    }
    let lay = Layout { pvar: vec![None; sk.points.len()], rvar: vec![None; sk.curves.len()], n: 0, points: 0, slide: Vec::new(), heavy: Vec::new() };
    crate::curves::point_along(&State { sk, lay: &lay, x: &[] }.segs(c), at).filter(|p| p.x.is_finite() && p.y.is_finite())
}

/// One residual block: implicit arc radius equality, a user constraint, or a tangency at a known
/// touch point (better conditioned than the distance form when an end point is on the curve).
#[derive(Debug)]
enum Block<'a> {
    Closure {
        a: usize,
        b: usize,
    },
    Arc {
        c: usize,
        a: usize,
        b: usize,
    },
    /// A sketch group's member point `p` at its place (u, v) in the frame of the group's axis
    /// from `o` to `x`: `p = o + u·d + v·perp(d)`, `d = x − o`. `f`: the group, by its index
    /// in [`Sketch::frame_rows`].
    Frame {
        p: usize,
        o: usize,
        x: usize,
        u: f64,
        v: f64,
        f: usize,
    },
    /// A sketch group of fixed scale keeps its axis from `o` to `x` at length `l0`.
    FrameLength {
        o: usize,
        x: usize,
        l0: f64,
    },
    /// A sketch group member's radius (curve `r`) at `k` times the group's length: `l0` for a
    /// group of fixed scale, else the length of its axis from `o` to `x`.
    FrameRadius {
        r: usize,
        o: usize,
        x: usize,
        k: f64,
        l0: Option<f64>,
        f: usize,
    },
    /// The members of a sketch group that the solve leaves out (see [`carried`]): no rows, and
    /// moving the group's axis from `o` to `x` costs LM's damping what moving them would.
    Carried(carried::Moments),
    /// An offset whose dimension is driven: its curves stay one offset of their sources, at a
    /// distance the solve finds.
    Offset(std::rc::Rc<crate::offset::DrivenOffset>),
    /// A rectangular pattern with a driven spacing: its copies, at a spacing the solve finds.
    Pattern(std::rc::Rc<crate::pattern::DrivenPattern>),
    User(usize, &'a ConstraintKind),
    TangentAt(usize, &'a ConstraintKind, usize),
}

fn copy_block<'a>(b: &Block<'a>) -> Block<'a> {
    match b {
        Block::Closure { a, b } => Block::Closure { a: *a, b: *b },
        Block::Arc { c, a, b } => Block::Arc { c: *c, a: *a, b: *b },
        Block::Frame { p, o, x, u, v, f } => Block::Frame { p: *p, o: *o, x: *x, u: *u, v: *v, f: *f },
        Block::FrameLength { o, x, l0 } => Block::FrameLength { o: *o, x: *x, l0: *l0 },
        Block::FrameRadius { r, o, x, k, l0, f } => Block::FrameRadius { r: *r, o: *o, x: *x, k: *k, l0: *l0, f: *f },
        Block::Carried(m) => Block::Carried(*m),
        Block::Offset(o) => Block::Offset(o.clone()),
        Block::Pattern(p) => Block::Pattern(p.clone()),
        Block::User(i, k) => Block::User(*i, k),
        Block::TangentAt(i, k, p) => Block::TangentAt(*i, k, *p),
    }
}

fn block_residuals(s: &State, b: &Block, out: &mut Vec<f64>) {
    #[cfg(feature = "solver-profiling")]
    profiling::count(|c| c.residual_block_evaluations = c.residual_block_evaluations.saturating_add(1));
    match b {
        Block::Closure { a, b } => {
            let d = s.p(*a) - s.p(*b);
            out.extend([d.x, d.y]);
        }
        Block::Arc { c, a, b } => {
            let cc = s.p(*c);
            out.push(cc.dist(s.p(*b)) - cc.dist(s.p(*a)));
        }
        Block::Frame { p, o, x, u, v, .. } => {
            let origin = s.p(*o);
            let d = s.p(*x) - origin;
            let q = s.p(*p) - origin - d * *u - d.perp() * *v;
            out.extend([q.x, q.y]);
        }
        Block::FrameLength { o, x, l0 } => out.push(s.p(*o).dist(s.p(*x)) - l0),
        Block::FrameRadius { r, o, x, k, l0, .. } => {
            let l = l0.unwrap_or_else(|| s.p(*o).dist(s.p(*x)));
            out.push(s.radius_of(*r) - k * l);
        }
        Block::Carried(_) => {}
        Block::Offset(o) => o.rows(&|p| s.p(p), &|c| s.round(c), out),
        Block::Pattern(p) => p.rows(&|i| s.p(i), &|l| s.line(l), out),
        Block::User(_, k) => residuals(s, k, out),
        Block::TangentAt(_, k, p) => {
            let ConstraintKind::Tangent { a, b } = **k else { return };
            let pt = s.p(*p);
            if s.is_freeform(a) || s.is_freeform(b) {
                // Directions at the shared end parallel.
                match (s.tangent_at(a, *p), s.tangent_at(b, *p)) {
                    (Some(u), Some(v)) => out.push(u.cross(v) * 10.0),
                    _ => out.push(0.0),
                }
            } else if s.is_line(a) || s.is_line(b) {
                let (l, c) = if s.is_line(a) { (a, b) } else { (b, a) };
                let (p0, p1) = s.line(l);
                let (cc, _) = s.round(c);
                let d = p1 - p0;
                // The radius to the touch point is perpendicular to the line.
                out.push((pt - cc).dot(d) / d.len().max(1e-12));
            } else {
                let (c1, _) = s.round(a);
                let (c2, _) = s.round(b);
                let (u, v) = (pt - c1, pt - c2);
                // Both centres on one line through the touch point.
                out.push(u.cross(v) / (u.len() + v.len()).max(1e-12));
            }
        }
    }
}

/// Every (point, curve) pair of a point-on-curve constraint, sorted (for [`touch_point`]).
pub(crate) fn points_on_curves(sk: &Sketch) -> Vec<(usize, usize)> {
    let mut on: Vec<(usize, usize)> = sk
        .constraints
        .iter()
        .filter_map(|c| match c.kind {
            ConstraintKind::PointOnCurve { p, c } => Some((p, c)),
            _ => None,
        })
        .collect();
    on.sort_unstable();
    on
}

/// Precomputed lookup structures shared across repeated [`touch_point`] calls on one sketch,
/// built lazily on the first tangency that falls through to [`contact_through_coincident`].
pub(crate) struct TouchIndex {
    /// Compressed `Coincident` union-find root for each point index `< sk.points.len()`.
    roots: Vec<usize>,
    /// Points from `on_curve` (`PointOnCurve`) with `p < sk.points.len()`, grouped by curve
    /// index in exact `on_curve` order.
    on_curve_by_curve: std::collections::HashMap<usize, Vec<usize>>,
    /// Non-driven `Midpoint` points with `p < sk.points.len()`, grouped by line index in exact
    /// constraint order.
    midpoints_by_line: std::collections::HashMap<usize, Vec<usize>>,
}

impl TouchIndex {
    fn build(sk: &Sketch, on_curve: &[(usize, usize)]) -> Self {
        let n = sk.points.len();
        let mut parent: Vec<usize> = (0..n).collect();
        let mut midpoints_by_line: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
        for c in sk.constraints.iter().filter(|c| !c.driven) {
            match c.kind {
                ConstraintKind::Coincident { p, q } if p != q && p < n && q < n => {
                    union(&mut parent, p, q);
                }
                ConstraintKind::Midpoint { p, l } if p < n => {
                    midpoints_by_line.entry(l).or_default().push(p);
                }
                _ => {}
            }
        }
        for i in 0..n {
            let r = find(&mut parent, i);
            if let Some(slot) = parent.get_mut(i) {
                *slot = r;
            }
        }
        let mut on_curve_by_curve: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
        for &(p, c) in on_curve {
            if p < n {
                on_curve_by_curve.entry(c).or_default().push(p);
            }
        }
        Self { roots: parent, on_curve_by_curve, midpoints_by_line }
    }

    fn root(&self, p: usize) -> usize {
        self.roots.get(p).copied().unwrap_or(p)
    }

    fn on_curve(&self, c: usize) -> &[usize] {
        self.on_curve_by_curve.get(&c).map_or(&[], Vec::as_slice)
    }

    fn midpoints(&self, c: usize) -> &[usize] {
        self.midpoints_by_line.get(&c).map_or(&[], Vec::as_slice)
    }
}

/// A point where a tangency must happen: an end point shared by the two curves, or a line end
/// point constrained onto the round curve (`on_curve` from [`points_on_curves`]).
pub(crate) fn touch_point(sk: &Sketch, k: &ConstraintKind, on_curve: &[(usize, usize)], index: &mut Option<TouchIndex>) -> Option<usize> {
    let ConstraintKind::Tangent { a, b } = *k else { return None };
    let ends = |c: usize| sk.curves.get(c).and_then(|c| c.kind.ends()).map(|(p, q)| [p, q]);
    let (ea_arr, eb_arr) = (ends(a), ends(b));
    let ea: &[usize] = ea_arr.as_ref().map_or(&[], <[usize; 2]>::as_slice);
    let eb: &[usize] = eb_arr.as_ref().map_or(&[], <[usize; 2]>::as_slice);
    if let Some(p) = ea.iter().find(|p| eb.contains(p)) {
        return Some(*p);
    }
    let on = |p: usize, c: usize| on_curve.binary_search(&(p, c)).is_ok();
    if let Some(p) = ea.iter().find(|p| on(**p, b)).or_else(|| eb.iter().find(|p| on(**p, a))) {
        return Some(*p);
    }
    let index = index.get_or_insert_with(|| TouchIndex::build(sk, on_curve));
    contact_through_coincident(sk, a, b, ea, eb, index)
}

/// Whether curve `c` is a straight line.
fn is_straight(sk: &Sketch, c: usize) -> bool {
    matches!(sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Line { .. }))
}

/// A touch point the two curves reach through `Coincident` constraints, when they share no point
/// and no end of one is a point-on-curve of the other: a point lying on `a` (an end of it, or a
/// point-on-curve of it) tied by a chain of `Coincident` constraints to a point lying on `b`
/// (the chain may be empty: a free point on both curves). That covers two ends tied together, a
/// line end tied to a free point that is on the circle, and a free point on both curves.
/// Free-form curves count only their ends. Without this the tangency falls back to the
/// touch-free form (distance from the centre equals the radius), whose Jacobian is
/// rank-deficient at the solution: the touch point is a double root of it, so it converges to
/// only sqrt(residual) of tangent and drops rank (see the `coincident_tangent_*` tests). The
/// point returned is the one lying on the round curve (for a free-form curve, its end), so the
/// radius to it is read from the curve it belongs to.
fn contact_through_coincident(sk: &Sketch, a: usize, b: usize, ea: &[usize], eb: &[usize], index: &TouchIndex) -> Option<usize> {
    let n = sk.points.len();
    let free = |c: usize| sk.curves.get(c).is_some_and(|c| c.kind.is_freeform());
    let (free_a, free_b) = (free(a), free(b));
    let (on_a_pts, mid_a_pts) = if free_a { (&[][..], &[][..]) } else { (index.on_curve(a), index.midpoints(a)) };
    let (on_b_pts, mid_b_pts) = if free_b { (&[][..], &[][..]) } else { (index.on_curve(b), index.midpoints(b)) };
    let len_a = ea.iter().filter(|&&p| p < n).count() + on_a_pts.len() + mid_a_pts.len();
    let len_b = eb.iter().filter(|&&p| p < n).count() + on_b_pts.len() + mid_b_pts.len();
    if len_a == 0 || len_b == 0 {
        return None;
    }
    // Points lying on a curve: its ends, and (unless free-form) the points constrained onto it
    // (including line midpoints), in exact original order.
    let lying_a = ea.iter().copied().filter(|&p| p < n).chain(on_a_pts.iter().copied()).chain(mid_a_pts.iter().copied());
    let lying_b = eb.iter().copied().filter(|&p| p < n).chain(on_b_pts.iter().copied()).chain(mid_b_pts.iter().copied());
    let pick = |p: usize, q: usize| {
        if free_a {
            p
        } else if free_b || is_straight(sk, a) {
            q
        } else {
            p
        }
    };
    if len_a > 16 && len_b > 16 {
        let mut first_b: std::collections::HashMap<usize, usize> = std::collections::HashMap::with_capacity(len_b);
        for q in lying_b {
            first_b.entry(index.root(q)).or_insert(q);
        }
        for p in lying_a {
            if let Some(&q) = first_b.get(&index.root(p)) {
                return Some(pick(p, q));
            }
        }
        return None;
    }
    for p in lying_a {
        let root = index.root(p);
        if let Some(q) = lying_b.clone().find(|&q| index.root(q) == root) {
            return Some(pick(p, q));
        }
    }
    None
}

/// Variables a block depends on, and whether it reads a point that is a constant of the solve.
fn block_vars(sk: &Sketch, lay: &Layout, b: &Block) -> (Vec<usize>, bool) {
    let mut v = Vec::new();
    let mut constant = false;
    // Adds a point's variables; true when it is a constant.
    let pt = |v: &mut Vec<usize>, p: usize| match lay.pvar.get(p).copied().flatten() {
        Some(x) => {
            v.extend([x, x + 1]);
            false
        }
        None => true,
    };
    for r in block_refs(sk, b) {
        let (c, fits): (usize, fn(&CurveKind) -> bool) = match r {
            Ref::Point(p) => {
                constant |= pt(&mut v, p);
                continue;
            }
            Ref::Curve(c) => (c, |_| true),
            Ref::Line(c) => (c, |k| matches!(k, CurveKind::Line { .. })),
            Ref::Round(c) => (c, |k| matches!(k, CurveKind::Circle { .. } | CurveKind::Arc { .. })),
        };
        // A curve of another kind reads as a constant (see `State::line`, `State::round`).
        let Some(k) = sk.curves.get(c).map(|c| &c.kind).filter(|k| fits(k)) else {
            constant = true;
            continue;
        };
        for q in k.point_ids() {
            constant |= pt(&mut v, q);
        }
        v.extend(lay.rvar.get(c).copied().flatten());
    }
    v.sort_unstable();
    v.dedup();
    (v, constant)
}

/// What a block reads: a point, or a curve (its points and its radius), of any kind or read
/// as a line or as a circle or arc (the residual reads another kind as a constant).
#[derive(Clone, Copy)]
enum Ref {
    Point(usize),
    Curve(usize),
    Line(usize),
    Round(usize),
}

/// What a block reads.
fn block_refs(sk: &Sketch, b: &Block) -> Vec<Ref> {
    use ConstraintKind::*;
    use Ref::{Curve as C, Line as L, Point as P, Round as R};
    let is = |c: usize, f: fn(&CurveKind) -> bool| sk.curves.get(c).is_some_and(|x| f(&x.kind));
    let line = |c: usize| is(c, |k| matches!(k, CurveKind::Line { .. }));
    let arc = |c: usize| is(c, |k| matches!(k, CurveKind::Arc { .. }));
    let ellipse = |c: usize| is(c, |k| matches!(k, CurveKind::Ellipse { .. }));
    let freeform = |c: usize| is(c, CurveKind::is_freeform);
    // A tangency reads a free-form curve as such, else a line and a round, or two rounds.
    let tangent = |a: usize, b: usize| {
        if freeform(a) || freeform(b) {
            [C(a), C(b)]
        } else if line(a) {
            [L(a), R(b)]
        } else if line(b) {
            [R(a), L(b)]
        } else {
            [R(a), R(b)]
        }
    };
    match b {
        Block::Closure { a, b } => vec![P(*a), P(*b)],
        Block::Arc { c, a, b } => vec![P(*c), P(*a), P(*b)],
        Block::Frame { p, o, x, .. } => vec![P(*p), P(*o), P(*x)],
        Block::FrameLength { o, x, .. } => vec![P(*o), P(*x)],
        Block::FrameRadius { r, l0: Some(_), .. } => vec![C(*r)],
        Block::FrameRadius { r, o, x, l0: None, .. } => vec![C(*r), P(*o), P(*x)],
        Block::Carried(m) => vec![P(m.o), P(m.x)],
        Block::Offset(o) => {
            let (points, curves) = o.reads();
            points.into_iter().map(P).chain(curves.into_iter().map(C)).collect()
        }
        Block::Pattern(p) => {
            let (points, lines) = p.reads();
            points.into_iter().map(P).chain(lines.into_iter().map(L)).collect()
        }
        Block::User(_, k) => match **k {
            PatternPoint { p, q, center, directions, .. } => {
                vec![P(p), P(q)].into_iter().chain(center.map(P)).chain(directions.into_iter().flatten().map(|(l, _)| L(l))).collect()
            }
            PatternRadius { a, b } => vec![C(a), C(b)],
            Coincident { p, q }
            | HorizontalPoints { p, q }
            | VerticalPoints { p, q }
            | Distance { p, q, .. }
            | DistanceX { p, q, .. }
            | DistanceY { p, q, .. } => vec![P(p), P(q)],
            PointOnCurve { p, c } | PointAlong { p, c, .. } => vec![P(p), C(c)],
            // The middle of an arc depends on its centre and both ends, as a point along it does.
            Midpoint { p, l } if arc(l) => vec![P(p), C(l)],
            Midpoint { p, l } | PointLineDistance { p, l, .. } | LinearDiameter { p, l, .. } => vec![P(p), L(l)],
            LineCircleDistance { l, c, .. } => vec![L(l), R(c)],
            PointCircleDistance { p, c, .. } => vec![P(p), R(c)],
            CircleCircleDistance { a, b, .. } => vec![R(a), R(b)],
            Horizontal { l } | Vertical { l } | Length { l, .. } | LineAngle { l, .. } => vec![L(l)],
            // Another kind reads a constant value, whatever its points: as good as any.
            ArcSweep { c, .. } | Radius { c, .. } | Diameter { c, .. } | ArcLength { c, .. } => vec![C(c)],
            Perpendicular { a, b } if !(line(a) && line(b)) => {
                let (l, c) = if line(a) { (a, b) } else { (b, a) };
                vec![L(l), R(c)]
            }
            Parallel { a, b } | Perpendicular { a, b } | Collinear { a, b } | Angle { a, b, .. } => vec![L(a), L(b)],
            Equal { a, b } if line(a) => vec![L(a), L(b)],
            // Two ellipses compare their centres, major-axis ends and minor radii.
            Equal { a, b } if ellipse(a) => vec![C(a), C(b)],
            Equal { a, b } | Concentric { a, b } | SlotOverallLength { a, b, .. } => vec![R(a), R(b)],
            Tangent { a, b } => tangent(a, b).to_vec(),
            Smooth { a, b } => vec![C(a), C(b)],
            Symmetric { p, q, l } => vec![P(p), P(q), L(l)],
            SymmetricLines { a, b, l } => vec![L(a), L(b), L(l)],
            Fix { .. } | OffsetDistance { .. } | PatternSpacing { .. } | Pierce { .. } => vec![],
        },
        Block::TangentAt(_, k, p) => match **k {
            ConstraintKind::Tangent { a, b } if freeform(a) || freeform(b) => vec![P(*p), C(a), C(b)],
            ConstraintKind::Tangent { a, b } => [P(*p)].into_iter().chain(tangent(a, b)).collect(),
            _ => vec![P(*p)],
        },
    }
}

/// A positive distance edited from zero needs an opening direction: central differences
/// of its magnitude cancel at coincidence. Use a unit radial subgradient there, or the
/// signed line normal. Once separated, ordinary central differences apply again.
fn distance_opening_slope(s: &State, b: &Block, v: usize) -> Option<f64> {
    let point = |p: usize, gradient: Vec2| match s.lay.pvar.get(p).copied().flatten() {
        Some(first) if v == first => gradient.x,
        Some(first) if v == first + 1 => gradient.y,
        _ => 0.0,
    };
    match b {
        // A line's length is the distance between its two ends.
        Block::User(_, k) if matches!(**k, ConstraintKind::Distance { value, .. } | ConstraintKind::Length { value, .. } if value > TOL) => {
            let (p, q) = match **k {
                ConstraintKind::Distance { p, q, .. } => (p, q),
                ConstraintKind::Length { l, .. } => match s.sk.curves.get(l).map(|c| &c.kind) {
                    Some(CurveKind::Line { a, b }) => (*a, *b),
                    _ => return None,
                },
                _ => return None,
            };
            let d = s.p(q) - s.p(p);
            if d.len() > TOL {
                return None;
            }
            // Unequal nonzero components avoid symmetry with axes and 45-degree guides.
            let direction = d.normalized().unwrap_or(Vec2::new(0.6, 0.8));
            Some(point(q, direction) - point(p, direction))
        }
        // The same for a horizontal or vertical distance: the magnitude has no slope where the
        // two points line up, so open towards `q` being past `p` along the axis.
        Block::User(_, ConstraintKind::DistanceX { p, q, value }) if *value > TOL && (s.p(*q).x - s.p(*p).x).abs() <= TOL => {
            let axis = Vec2::new(1.0, 0.0);
            Some(point(*q, axis) - point(*p, axis))
        }
        Block::User(_, ConstraintKind::DistanceY { p, q, value }) if *value > TOL && (s.p(*q).y - s.p(*p).y).abs() <= TOL => {
            let axis = Vec2::new(0.0, 1.0);
            Some(point(*q, axis) - point(*p, axis))
        }
        // Two circles measured along x or y: where their centres line up across the axis, open
        // towards the second centre being past the first along it, as for two points. The gap
        // between crossing or nested circles shrinks as their centres move apart, so its slope
        // that way is negative. Only the centres need this: a radius keeps its own slope.
        Block::User(_, ConstraintKind::CircleCircleDistance { a, b, value, circles, axis }) => {
            let dir = axis.dir()?;
            let centre = |c: usize| match s.sk.curves.get(c).map(|x| &x.kind) {
                Some(CurveKind::Circle { c: centre, .. } | CurveKind::Arc { c: centre, .. }) => Some(*centre),
                _ => None,
            };
            let (p, q) = (centre(*a)?, centre(*b)?);
            let apart = circles.centres_apart(*value, s.round(*a).1, s.round(*b).1);
            let moves = |c: usize| matches!(s.lay.pvar.get(c).copied().flatten(), Some(first) if v == first || v == first + 1);
            if apart <= TOL || !(moves(p) || moves(q)) || cad_geom::sketch::apart_along(s.p(p), s.p(q), Some(dir)).0 > TOL {
                return None;
            }
            let shrinks = matches!(circles, TwoCircles::Crossing | TwoCircles::Nested);
            Some(if shrinks { -1.0 } else { 1.0 } * (point(q, dir) - point(p, dir)))
        }
        // The same from a point to the edge of a circle, where the point lies at the centre, or
        // level with it across the axis. Along an axis a zero offset needs the slope too: there
        // the dimension holds the point level with the centre. An arc's radius follows its centre
        // and start.
        Block::User(_, ConstraintKind::PointCircleDistance { p, c, value, inside, far, axis }) => {
            let (centre, start) = match s.sk.curves.get(*c).map(|x| &x.kind) {
                Some(CurveKind::Circle { c: centre, .. }) => (*centre, None),
                Some(CurveKind::Arc { c: centre, a, .. }) => (*centre, Some(*a)),
                _ => return None,
            };
            let moves = |q: usize| matches!(s.lay.pvar.get(q).copied().flatten(), Some(first) if v == first || v == first + 1);
            let apart = cad_geom::sketch::apart_for_circle_edge_gap(*value, s.round(*c).1, *inside, *far);
            if !(moves(centre) || moves(*p))
                || (axis.is_aligned() && apart <= TOL)
                || cad_geom::sketch::apart_along(s.p(centre), s.p(*p), axis.dir()).0 > TOL
            {
                return None;
            }
            let dir = axis.dir().unwrap_or(Vec2::new(0.6, 0.8));
            let (of_point, of_start) = cad_geom::sketch::circle_edge_gap_opening(s.p(centre), start.map(|a| s.p(a)), dir, *inside, *far);
            Some(point(*p, of_point) + start.map_or(0.0, |a| point(a, of_start)) - point(centre, of_point + of_start))
        }
        Block::User(_, ConstraintKind::PointLineDistance { p, l, value }) if *value > TOL => {
            let (a, b) = s.line(*l);
            let signed = line_dist(s.p(*p), a, b);
            if signed.abs() > TOL {
                return None;
            }
            let Some(CurveKind::Line { a: ai, b: bi }) = s.sk.curves.get(*l).map(|c| &c.kind) else { return None };
            let d = b - a;
            let length = d.len();
            if length <= 1e-12 {
                return None;
            }
            let normal = d.perp() * (if signed < 0.0 { -1.0 } else { 1.0 } / length);
            let along = (s.p(*p) - a).dot(d) / (length * length);
            Some(point(*p, normal) + point(*ai, normal * (along - 1.0)) - point(*bi, normal * along))
        }
        _ => None,
    }
}

/// Analytic envelope-theorem residual and gradient `(var, derivative)` for a `PointOnCurve`
/// constraint on a non-rational control B-spline, when the closest point is interior,
/// non-degenerate, and unambiguous. Returns `None` at open endpoints, near branch ties, or for
/// other curve types so callers fall back to central finite differences.
fn point_on_bspline_gradient(s: &State<'_>, b: &Block<'_>) -> Option<(f64, Vec<(usize, f64)>)> {
    let Block::User(_, ConstraintKind::PointOnCurve { p, c }) = b else { return None };
    let CurveKind::Spline { pts, control: true, periodic, degree, nurbs, .. } = &s.sk.curves.get(*c)?.kind else {
        return None;
    };
    let ctrl = s.spline_points(pts, false);
    let hit = solidcraft_kernel::curves::bspline_closest(
        &ctrl,
        *degree,
        *periodic,
        nurbs.as_ref().map(|n| n.knots.as_slice()),
        nurbs.as_ref().map(|n| n.weights.as_slice()),
        s.p(*p),
    )?;
    if !hit.analytic_grad_ok {
        return None;
    }
    let mut grad: Vec<(usize, f64)> = Vec::with_capacity(2 * (hit.degree + 2));
    let mut add = |var: usize, val: f64| {
        if val == 0.0 {
            return;
        }
        if let Some((_, existing)) = grad.iter_mut().find(|(v, _)| *v == var) {
            *existing += val;
        } else {
            grad.push((var, val));
        }
    };
    if let Some(vx) = s.lay.pvar.get(*p).copied().flatten() {
        add(vx, hit.normal.x);
        add(vx + 1, hit.normal.y);
    }
    for r in 0..=hit.degree {
        let &cp_local = hit.cp_indices.get(r)?;
        let &pt_idx = pts.get(cp_local)?;
        let &weight = hit.basis.get(r)?;
        if let Some(vx) = s.lay.pvar.get(pt_idx).copied().flatten() {
            add(vx, -weight * hit.normal.x);
            add(vx + 1, -weight * hit.normal.y);
        }
    }
    Some((hit.signed_dist, grad))
}

/// Residual vector and Jacobian (rows × all n vars) for the given blocks.
fn system(sk: &Sketch, lay: &Layout, blocks: &[(Block, Vec<usize>)], x: &mut [f64], with_j: bool) -> (Vec<f64>, Option<Mat>, Vec<usize>) {
    #[cfg(feature = "solver-profiling")]
    let _timer = profiling::timer(Phase::ResidualSystem);
    #[cfg(feature = "solver-profiling")]
    profiling::count(|c| {
        c.residual_system_evaluations = c.residual_system_evaluations.saturating_add(1);
        if with_j {
            c.jacobian_evaluations = c.jacobian_evaluations.saturating_add(1);
        }
    });
    let _memo = spline_memo::open();
    let mut r = Vec::new();
    let mut owner = Vec::new();
    for (bi, (b, _)) in blocks.iter().enumerate() {
        let before = r.len();
        block_residuals(&State { sk, lay, x }, b, &mut r);
        owner.extend(std::iter::repeat_n(bi, r.len() - before));
    }
    if !with_j {
        return (r, None, owner);
    }
    #[cfg(feature = "solver-profiling")]
    let _jacobian_timer = profiling::timer(Phase::Jacobian);
    let mut j = Mat::zeros(r.len(), lay.n);
    let mut row = 0;
    let mut plus = Vec::new();
    let mut minus = Vec::new();
    for (b, vars) in blocks {
        if let Some((_, grad)) = point_on_bspline_gradient(&State { sk, lay, x }, b) {
            for (v, d) in grad {
                if vars.contains(&v) {
                    j.set(row, v, d);
                }
            }
            row += 1;
            continue;
        }
        plus.clear();
        block_residuals(&State { sk, lay, x }, b, &mut plus);
        let rows = plus.len();
        for &v in vars {
            let Some(x0) = x.get(v).copied() else { continue };
            let opening = distance_opening_slope(&State { sk, lay, x }, b, v);
            let h = direction_difference_step(&State { sk, lay, x }, b, v, x0);
            if let Some(xv) = x.get_mut(v) {
                *xv = x0 + h;
            }
            plus.clear();
            block_residuals(&State { sk, lay, x }, b, &mut plus);
            if let Some(xv) = x.get_mut(v) {
                *xv = x0 - h;
            }
            minus.clear();
            block_residuals(&State { sk, lay, x }, b, &mut minus);
            if let Some(xv) = x.get_mut(v) {
                *xv = x0;
            }
            for k in 0..rows {
                let d = (plus.get(k).copied().unwrap_or(0.0) - minus.get(k).copied().unwrap_or(0.0)) / (2.0 * h);
                j.set(row + k, v, if k == 0 { opening.unwrap_or(d) } else { d });
            }
        }
        row += rows;
    }
    (r, Some(j), owner)
}

/// Residuals and the Jacobian restricted to `vars` (columns in that order; `col` maps a global
/// variable to its column, usize::MAX elsewhere). Blocks only touch their component's variables,
/// so a component's Jacobian is small even in a huge sketch.
fn local_system(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    x: &mut [f64],
    col: &[usize],
    ncols: usize,
) -> (Vec<f64>, Mat, Vec<usize>) {
    #[cfg(feature = "solver-profiling")]
    let _timer = profiling::timer(Phase::Jacobian);
    #[cfg(feature = "solver-profiling")]
    profiling::count(|c| c.jacobian_evaluations = c.jacobian_evaluations.saturating_add(1));
    let _memo = spline_memo::open();
    let (r, _, owner) = system(sk, lay, blocks, x, false);
    let mut j = Mat::zeros(r.len(), ncols);
    let mut row = 0;
    let mut plus = Vec::new();
    let mut minus = Vec::new();
    for (b, vars) in blocks {
        if let Some((_, grad)) = point_on_bspline_gradient(&State { sk, lay, x }, b) {
            for (v, d) in grad {
                if let Some(c) = col.get(v).copied().filter(|c| *c < ncols) {
                    j.set(row, c, d);
                }
            }
            row += 1;
            continue;
        }
        plus.clear();
        block_residuals(&State { sk, lay, x }, b, &mut plus);
        let rows = plus.len();
        for &v in vars {
            let Some(c) = col.get(v).copied().filter(|c| *c < ncols) else { continue };
            let Some(x0) = x.get(v).copied() else { continue };
            let opening = distance_opening_slope(&State { sk, lay, x }, b, v);
            let h = direction_difference_step(&State { sk, lay, x }, b, v, x0);
            if let Some(xv) = x.get_mut(v) {
                *xv = x0 + h;
            }
            plus.clear();
            block_residuals(&State { sk, lay, x }, b, &mut plus);
            if let Some(xv) = x.get_mut(v) {
                *xv = x0 - h;
            }
            minus.clear();
            block_residuals(&State { sk, lay, x }, b, &mut minus);
            if let Some(xv) = x.get_mut(v) {
                *xv = x0;
            }
            for k in 0..rows {
                let d = (plus.get(k).copied().unwrap_or(0.0) - minus.get(k).copied().unwrap_or(0.0)) / (2.0 * h);
                j.set(row + k, c, if k == 0 { opening.unwrap_or(d) } else { d });
            }
        }
        row += rows;
    }
    (r, j, owner)
}

/// A large component's normal equations kept sparse ([`Normal`]), with what fills them each
/// iteration: per block, the component's columns it reads (each once, in the order of its
/// variables) and the slot of each pair of them in the matrix.
struct SparseSystem {
    pattern: Pattern,
    normal: Normal,
    slots: crate::sparse::Slots,
    blocks: Vec<BlockColumns>,
    /// A block's small Jacobian, rows by its columns, reused.
    jac: Vec<f64>,
}

struct BlockColumns {
    /// The variable of each column, and the column.
    vars: Vec<(usize, usize)>,
    /// Per pair of columns `(i, j)`, at `i * m + j`: its slot in the normal matrix.
    pairs: Vec<Option<usize>>,
}

impl SparseSystem {
    fn new(blocks: &[(Block, Vec<usize>)], col: &[usize], n: usize) -> SparseSystem {
        let groups: Vec<Vec<usize>> =
            blocks.iter().map(|(_, bv)| bv.iter().filter_map(|v| col.get(*v).copied().filter(|c| *c < n)).collect()).collect();
        let pattern = Pattern::new(n, &groups);
        let normal = Normal::new(n, &groups);
        let slots = pattern.bind(&normal);
        let blocks = blocks
            .iter()
            .map(|(_, bv)| {
                let mut vars: Vec<(usize, usize)> = Vec::new();
                for &v in bv {
                    if let Some(c) = col.get(v).copied().filter(|c| *c < n)
                        && !vars.iter().any(|(_, seen)| *seen == c)
                    {
                        vars.push((v, c));
                    }
                }
                let pairs = vars.iter().flat_map(|&(_, ci)| vars.iter().map(move |&(_, cj)| (ci, cj))).map(|(ci, cj)| normal.slot(ci, cj)).collect();
                BlockColumns { vars, pairs }
            })
            .collect();
        SparseSystem { pattern, normal, slots, blocks, jac: Vec::new() }
    }

    /// Fill the normal matrix and `g` (`Jᵀr`) for the residuals `r` at `x`: the Jacobian
    /// [`local_system`] would build, block by block, each entry summed over the rows in order
    /// as there. False when an entry falls outside the structure (never, for the blocks it was
    /// made for): the caller builds the matrix densely instead.
    fn fill(&mut self, sk: &Sketch, lay: &Layout, blocks: &[(Block, Vec<usize>)], x: &mut [f64], r: &[f64], g: &mut [f64]) -> bool {
        let _memo = spline_memo::open();
        self.normal.clear();
        let mut plus = Vec::new();
        let mut minus = Vec::new();
        let mut row = 0;
        let mut whole = true;
        for ((b, _), cols) in blocks.iter().zip(&self.blocks) {
            let m = cols.vars.len();
            let rows = if let Some((_, grad)) = point_on_bspline_gradient(&State { sk, lay, x }, b) {
                self.jac.clear();
                self.jac.resize(m, 0.0);
                for (gv, d) in grad {
                    if let Some(i) = cols.vars.iter().position(|&(v, _)| v == gv)
                        && let Some(slot) = self.jac.get_mut(i)
                    {
                        *slot = d;
                    }
                }
                1
            } else {
                plus.clear();
                block_residuals(&State { sk, lay, x }, b, &mut plus);
                let rows = plus.len();
                self.jac.clear();
                self.jac.resize(rows * m, 0.0);
                for (i, &(v, _)) in cols.vars.iter().enumerate() {
                    let Some(x0) = x.get(v).copied() else { continue };
                    let opening = distance_opening_slope(&State { sk, lay, x }, b, v);
                    let h = direction_difference_step(&State { sk, lay, x }, b, v, x0);
                    if let Some(xv) = x.get_mut(v) {
                        *xv = x0 + h;
                    }
                    plus.clear();
                    block_residuals(&State { sk, lay, x }, b, &mut plus);
                    if let Some(xv) = x.get_mut(v) {
                        *xv = x0 - h;
                    }
                    minus.clear();
                    block_residuals(&State { sk, lay, x }, b, &mut minus);
                    if let Some(xv) = x.get_mut(v) {
                        *xv = x0;
                    }
                    for k in 0..rows {
                        let d = (plus.get(k).copied().unwrap_or(0.0) - minus.get(k).copied().unwrap_or(0.0)) / (2.0 * h);
                        if let Some(slot) = self.jac.get_mut(k * m + i) {
                            *slot = if k == 0 { opening.unwrap_or(d) } else { d };
                        }
                    }
                }
                rows
            };
            for k in 0..rows {
                let ri = r.get(row + k).copied().unwrap_or(0.0);
                let Some(jrow) = self.jac.get(k * m..(k + 1) * m) else { continue };
                for (i, &di) in jrow.iter().enumerate() {
                    if di == 0.0 {
                        continue;
                    }
                    if let Some(gi) = cols.vars.get(i).and_then(|(_, c)| g.get_mut(*c)) {
                        *gi += di * ri;
                    }
                    for (j, &dj) in jrow.iter().enumerate() {
                        if dj == 0.0 {
                            continue;
                        }
                        match cols.pairs.get(i * m + j).copied().flatten().and_then(|s| self.normal.vals.get_mut(s)) {
                            Some(a) => *a += di * dj,
                            None => whole = false,
                        }
                    }
                }
            }
            row += rows;
        }
        whole
    }
}

/// An infinite line's direction derivative must be sampled within its defining span. The
/// usual coordinate-sized step can cross its other end and measure a half-turn instead
/// of the local slope when the saved defining points are very close (#11001).
fn direction_difference_step(s: &State<'_>, block: &Block<'_>, variable: usize, value: f64) -> f64 {
    let mut step = 1e-7 * value.abs().max(1.0);
    let Block::User(_, kind) = block else { return step };
    let lines = match **kind {
        ConstraintKind::Angle { a, b, .. } => [Some(a), Some(b)],
        ConstraintKind::LineAngle { l, .. } => [Some(l), None],
        ConstraintKind::Horizontal { l } | ConstraintKind::Vertical { l } if s.sk.curves.get(l).is_some_and(|c| c.infinite) => [Some(l), None],
        _ => return step,
    };
    for l in lines.into_iter().flatten() {
        let Some(CurveKind::Line { a, b }) = s.sk.curves.get(l).filter(|c| c.infinite).map(|c| &c.kind) else { continue };
        let depends = [a, b].into_iter().any(|&p| s.lay.pvar.get(p).copied().flatten().is_some_and(|v| variable == v || variable == v + 1));
        if depends {
            let length = (s.p(*b) - s.p(*a)).len();
            if length > 0.0 {
                step = step.min(length * 1e-3);
            }
        }
    }
    // Keep both samples representable when the sketch is far from its origin.
    step.max(value.abs() * f64::EPSILON * 8.0)
}

fn max_abs(v: &[f64]) -> f64 {
    v.iter().fold(0.0_f64, |m, x| if x.is_finite() { m.max(x.abs()) } else { f64::INFINITY })
}
fn norm2(v: &[f64]) -> f64 {
    v.iter().map(|x| x * x).sum()
}

/// Levenberg–Marquardt on one component (variables `vars`, blocks `blocks`). Returns the
/// iterations and the largest residual left. Its work counts against a live drag frame's
/// numerical allowance when `budget` has one ([`Budget::frame`]); the solve itself runs as it
/// would without it. `give_up`: stop once
/// stalled (see [`STALL_ITERS`]); not in a live frame, whose allowance is measured in the work
/// the full iteration does.
fn lm_in(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    col: &[usize],
    budget: &mut Budget,
    give_up: bool,
) -> (usize, f64) {
    if !budget.counts_numeric() {
        return lm_run(sk, lay, blocks, vars, x, col, MAX_ITERS, None, give_up).unwrap_or((0, f64::INFINITY));
    }
    let mut meter = Budget::new(if budget.numeric_stops() { budget.numeric_left().unwrap_or(0) } else { usize::MAX });
    // A value edit's run is taken again like an unbudgeted one: a remembered run costs no work.
    let memo = budget.numeric_stops();
    let out = lm_run_with(sk, lay, blocks, vars, x, col, MAX_ITERS, Some(&mut meter), false, memo).unwrap_or((0, f64::INFINITY));
    budget.charge_numeric(if meter.exhausted() { usize::MAX } else { meter.spent() });
    out
}

/// [`lm`] with at most `max_iters` iterations.
fn lm_capped(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    col: &[usize],
    max_iters: usize,
) -> (usize, f64) {
    // Without a work budget the initial residual is always evaluated.
    lm_capped_with_budget(sk, lay, blocks, vars, x, col, max_iters, None).unwrap_or((0, f64::INFINITY))
}

/// Deterministic work units, shared with the frame's decomposition budget. Estimates bound
/// dense arithmetic; they are not a wall-clock deadline. None means no residual was evaluated.
fn lm_capped_with_budget(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    col: &[usize],
    max_iters: usize,
    budget: Option<&mut Budget>,
) -> Option<(usize, f64)> {
    lm_run(sk, lay, blocks, vars, x, col, max_iters, budget, false)
}

/// [`lm_capped_with_budget`], giving up once stalled when `give_up` (see [`STALL_ITERS`]). A run
/// of a large component made before in the same edit's solve is taken again ([`lm_memo`]).
fn lm_run(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    col: &[usize],
    max_iters: usize,
    budget: Option<&mut Budget>,
    give_up: bool,
) -> Option<(usize, f64)> {
    lm_run_with(sk, lay, blocks, vars, x, col, max_iters, budget, give_up, false)
}

/// [`lm_run`]; with `memo_budgeted`, a run with a work budget is also taken again and remembered
/// unless its budget cut it short (a value edit's, #17905). Other budgeted runs (a live drag
/// frame's) charge their work to it: always made.
fn lm_run_with(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    col: &[usize],
    max_iters: usize,
    mut budget: Option<&mut Budget>,
    give_up: bool,
    memo_budgeted: bool,
) -> Option<(usize, f64)> {
    let key = ((budget.is_none() || memo_budgeted) && lm_memo::remembers(vars.len()) && lm_memo::active())
        .then(|| run_key(sk, lay, blocks, vars, x, col, max_iters, give_up));
    if let Some(key) = &key
        && let Some((values, out)) = lm_memo::get(key)
    {
        #[cfg(test)]
        lm_vars::add(vars.len());
        for (&v, value) in vars.iter().zip(values) {
            if let Some(slot) = x.get_mut(v) {
                *slot = value;
            }
        }
        return out;
    }
    let out = lm_compute(sk, lay, blocks, vars, x, col, max_iters, budget.as_deref_mut(), give_up, TOL);
    // A cancelled run, or one its budget cut, stopped part way: not its result.
    if let Some(key) = key
        && !cancelled()
        && !budget.is_some_and(|b| b.exhausted())
    {
        lm_memo::put(key, lm_memo::Entry { values: vars.iter().map(|v| x.get(*v).copied().unwrap_or(f64::NAN)).collect(), out });
    }
    out
}

/// Everything an LM run reads, hashed ([`lm_memo`]): the sketch (its constants and curves; its
/// constraints it reads through the blocks), the layout, the blocks with their values, the
/// variables and their columns, the whole starting point bit for bit, the iteration cap and
/// whether it gives up when stalled.
fn run_key(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &[f64],
    col: &[usize],
    max_iters: usize,
    give_up: bool,
) -> [u64; 2] {
    let mut key = lm_memo::Key::new();
    key.usize(max_iters);
    key.usize(usize::from(give_up));
    key.bytes(sk.solve_fingerprint().as_bytes());
    key.usize(lay.n);
    key.usize(lay.points);
    for v in lay.pvar.iter().chain(&lay.rvar) {
        key.usize(v.unwrap_or(usize::MAX));
    }
    for (slide, heavy) in lay.slide.iter().zip(&lay.heavy) {
        key.usize(usize::from(*slide) + 2 * usize::from(*heavy));
    }
    key.usize(blocks.len());
    for (b, bv) in blocks {
        key.bytes(format!("{b:?}").as_bytes());
        key.usize(bv.len());
        for v in bv {
            key.usize(*v);
        }
    }
    key.usize(vars.len());
    for v in vars {
        key.usize(*v);
        key.usize(col.get(*v).copied().unwrap_or(usize::MAX));
    }
    key.usize(x.len());
    for v in x {
        key.f64(*v);
    }
    key.finish()
}

/// Iterations [`polish`] takes at most.
const POLISH_ITERS: usize = 3;
/// Below this share of the largest coordinate solved a residual is rounding: what [`polish`]
/// asks (64 units in the last place).
const POLISH_RESOLUTION: f64 = 64.0 * f64::EPSILON;

/// A few more iterations on what LM solved, down to the rounding of its coordinates. LM stops
/// once every residual is below [`TOL`], which leaves errors that grow away from where they are
/// measured: a direction row (parallel, perpendicular, horizontal, vertical) has no length in
/// it, so a residual left there is an angle (a line held perpendicular to an exact one stayed
/// 1e-10 rad off), and a group member left out of the solve ([`carried`]) is off by its axis'
/// error times how far it reaches. Its work counts against `budget` as LM's does. Returns the
/// largest residual left.
fn polish(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    col: &[usize],
    residual: f64,
    budget: &mut Budget,
) -> f64 {
    let size = vars.iter().filter_map(|v| x.get(*v)).fold(1.0_f64, |s, v| s.max(v.abs()));
    let tol = size * POLISH_RESOLUTION;
    if !(residual >= tol) {
        return residual;
    }
    // The variables LM was given are counted once, at the solve this one finishes.
    #[cfg(test)]
    let _quiet = lm_vars::Quiet::new();
    if !budget.counts_numeric() {
        return lm_compute(sk, lay, blocks, vars, x, col, POLISH_ITERS, None, false, tol).map_or(residual, |(_, r)| r);
    }
    let mut meter = Budget::new(if budget.numeric_stops() { budget.numeric_left().unwrap_or(0) } else { usize::MAX });
    let out = lm_compute(sk, lay, blocks, vars, x, col, POLISH_ITERS, Some(&mut meter), false, tol);
    budget.charge_numeric(meter.spent());
    out.map_or(residual, |(_, r)| r)
}

/// [`lm_run`]'s iteration, until every residual is below `tol`.
fn lm_compute(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    col: &[usize],
    max_iters: usize,
    mut budget: Option<&mut Budget>,
    give_up: bool,
    tol: f64,
) -> Option<(usize, f64)> {
    #[cfg(feature = "solver-profiling")]
    let _timer = profiling::timer(Phase::Lm);
    let evaluation_work = if budget.is_some() { residual_work(lay, blocks) } else { 0 };
    if !within_budget(&mut budget, evaluation_work) {
        return None;
    }
    let n = vars.len();
    #[cfg(test)]
    lm_vars::add(n);
    // A large component's steps are solved on the sparse structure of its normal equations
    // (see `sparse`): the unknowns each block reads are where the matrix can have entries.
    let mut sparse = (n >= SPARSE_MIN_VARS).then(|| SparseSystem::new(blocks, col, n));
    let mut lambda = 1e-3;
    let (mut r, _, _) = system(sk, lay, blocks, x, false);
    let mut f = norm2(&r);
    #[cfg(feature = "solver-profiling")]
    let run = profiling::start_run(n, r.len(), max_iters, f);
    // The sum of squares at the start of each iteration, while giving up is allowed.
    let mut costs = Vec::new();
    // Damping by distance moved, not by JᵀJ's diagonal (Marquardt): of the steps that fit the
    // residuals equally well it takes the shortest, so what the constraints leave free moves
    // as little as it can. (Scaled by the diagonal, a variable the residuals see weakly is
    // cheap to move: a point held on a line made the line's far end swing round instead of
    // the point sliding along it.) A point held on a curve is cheaper still, so it slides
    // rather than the curve's ends moving.
    let weight: Vec<f64> = vars
        .iter()
        .map(|&v| {
            if lay.heavy.get(v).copied().unwrap_or(false) {
                MIRROR_AXIS_WEIGHT
            } else if lay.slide.get(v).copied().unwrap_or(false) {
                SLIDE_WEIGHT
            } else {
                1.0
            }
        })
        .collect();
    // Scratch every attempt refills: the damping, the right-hand side, and the component's
    // values a trial step moves (put back when the step is rejected).
    let (mut shift, mut rhs, mut saved) = (Vec::new(), Vec::new(), Vec::new());
    for it in 0..max_iters {
        if cancelled() {
            #[cfg(feature = "solver-profiling")]
            profiling::finish_run(run, StopReason::Cancelled, max_abs(&r));
            return Some((it, max_abs(&r)));
        }
        if max_abs(&r) < tol {
            #[cfg(feature = "solver-profiling")]
            profiling::finish_run(run, StopReason::ResidualTolerance, max_abs(&r));
            return Some((it, max_abs(&r)));
        }
        if give_up {
            if let Some(&earlier) = it.checked_sub(STALL_ITERS).and_then(|k| costs.get(k))
                && max_abs(&r) > STALL_RESIDUAL
                && earlier - f <= STALL_DECREASE * earlier
            {
                #[cfg(feature = "solver-profiling")]
                profiling::finish_run(run, StopReason::Stalled, max_abs(&r));
                return Some((it, max_abs(&r)));
            }
            costs.push(f);
        }
        let normal_work =
            n.saturating_mul(n).saturating_mul(r.len()).saturating_add(evaluation_work.saturating_mul(n.saturating_mul(2).saturating_add(1)));
        if !within_budget(&mut budget, normal_work) {
            #[cfg(feature = "solver-profiling")]
            profiling::finish_run(run, StopReason::WorkBudget, max_abs(&r));
            return Some((it, max_abs(&r)));
        }
        #[cfg(feature = "solver-profiling")]
        profiling::count(|c| c.outer_iterations = c.outer_iterations.saturating_add(1));
        #[cfg(test)]
        lm_work::add(n);
        #[cfg(feature = "solver-profiling")]
        let (_, j, _) = local_system(sk, lay, blocks, x, col, n);
        // Normal equations of this component.
        #[cfg(feature = "solver-profiling")]
        let normal_timer = profiling::timer(Phase::NormalEquations);
        let mut g = vec![0.0; n];
        // A large component's matrix is kept sparse (its Jacobian read block by block, each
        // entry summed over the rows in the same order as the dense matrix's): the same entries,
        // without clearing and scanning a dense n by n matrix every iteration.
        let mut dense_a = None;
        let filled = sparse.as_mut().is_some_and(|sys| sys.fill(sk, lay, blocks, x, &r, &mut g));
        if !filled {
            g.fill(0.0);
            dense_a = Some(normal_equations(&local_system(sk, lay, blocks, x, col, n).1, &r, n, &mut g));
        }
        #[cfg(feature = "solver-profiling")]
        drop(normal_timer);
        let mut improved = false;
        // Group members left out of the solve weigh on their axis as they did when in it.
        let carried = carried::damping(sk, lay, blocks, x, col, n);
        rhs.clear();
        rhs.extend(g.iter().map(|v| -v));
        // The sparse matrix made dense for the fallback below: the same in every attempt.
        let mut normal_dense = None;
        for _attempt in 0..30 {
            let linear_work = n.saturating_mul(n).saturating_mul(n).saturating_add(evaluation_work);
            if !within_budget(&mut budget, linear_work) {
                #[cfg(feature = "solver-profiling")]
                profiling::finish_run(run, StopReason::WorkBudget, max_abs(&r));
                return Some((it, max_abs(&r)));
            }
            shift.clear();
            shift.extend(weight.iter().map(|w| lambda * w + 1e-12));
            // A member kept in the solve took `1/(1 + λ)` of its axis' move in a step and left
            // the rest to its rows: its damping weighed `λ/(1 + λ)` of that move.
            let carried_lambda = lambda / (1.0 + lambda);
            #[cfg(feature = "solver-profiling")]
            let linear_timer = profiling::timer(Phase::LinearSolve);
            let dense = |a: &Mat| {
                let mut m = a.clone();
                for (i, s) in shift.iter().enumerate() {
                    m.add(i, i, *s);
                }
                for &(i, k, w) in &carried {
                    m.add(i, k, carried_lambda * w);
                }
                solve_unless(m, rhs.clone(), &mut 0.0, &cancelled)
            };
            // The normal matrix with the left-out members' damping, where it has any.
            let damped = |sys: &SparseSystem| -> Option<crate::sparse::Normal> {
                let mut normal = sys.normal.clone();
                for &(i, k, w) in &carried {
                    let slot = normal.slot(i, k)?;
                    *normal.vals.get_mut(slot)? += carried_lambda * w;
                }
                Some(normal)
            };
            // A pivot the sparse factorisation cannot trust (a system on the edge of singular)
            // is left to the dense elimination, as every step was before.
            let step = match (&dense_a, &sparse) {
                (Some(a), _) => dense(a),
                (None, Some(sys)) if carried.is_empty() => sys
                    .pattern
                    .solve_bound(&sys.normal, &sys.slots, &shift, &rhs, &cancelled)
                    .or_else(|| if cancelled() { None } else { dense(normal_dense.get_or_insert_with(|| sys.normal.dense())) }),
                (None, Some(sys)) => damped(sys)
                    .and_then(|normal| sys.pattern.solve_bound(&normal, &sys.slots, &shift, &rhs, &cancelled))
                    .or_else(|| if cancelled() { None } else { dense(normal_dense.get_or_insert_with(|| sys.normal.dense())) }),
                (None, None) => None,
            };
            #[cfg(feature = "solver-profiling")]
            drop(linear_timer);
            if cancelled() {
                #[cfg(feature = "solver-profiling")]
                profiling::finish_run(run, StopReason::Cancelled, max_abs(&r));
                return Some((it, max_abs(&r)));
            }
            let Some(step) = step else {
                #[cfg(feature = "solver-profiling")]
                profiling::record_trial(run, it, _attempt, lambda, f, None, &g, &j, None, Decision::LinearFailure);
                lambda *= 10.0;
                continue;
            };
            // The step is tried in place: only the component's values move (a copy of every
            // value in the sketch per attempt made a small component's solve cost the sketch's size).
            take_step(x, vars, &step, &mut saved);
            let (rt, _, _) = system(sk, lay, blocks, x, false);
            let ft = norm2(&rt);
            #[cfg(feature = "solver-profiling")]
            profiling::record_trial(
                run,
                it,
                _attempt,
                lambda,
                f,
                Some(ft),
                &g,
                &j,
                Some(&step),
                if ft.is_finite() && ft < f { Decision::Accepted } else { Decision::Rejected },
            );
            if ft.is_finite() && ft < f {
                r = rt;
                f = ft;
                lambda = (lambda / 3.0).max(1e-12);
                improved = true;
                break;
            }
            put_back(x, vars, &saved);
            lambda *= 4.0;
            if lambda > 1e12 {
                break;
            }
        }
        if !improved {
            #[cfg(feature = "solver-profiling")]
            profiling::finish_run(run, StopReason::NoImprovement, max_abs(&r));
            return Some((it, max_abs(&r)));
        }
    }
    #[cfg(feature = "solver-profiling")]
    profiling::finish_run(run, StopReason::IterationLimit, max_abs(&r));
    Some((max_iters, max_abs(&r)))
}

/// Whether the work this solve runs for was cancelled ([`crate::cancel`]).
fn cancelled() -> bool {
    crate::cancel::is_cancelled()
}

/// Moves `x` by `step` at the component's variables `vars` (`step[k]` at `vars[k]`), keeping
/// their values before it in `saved` for [`put_back`].
fn take_step(x: &mut [f64], vars: &[usize], step: &[f64], saved: &mut Vec<f64>) {
    saved.clear();
    saved.extend(vars.iter().map(|&v| x.get(v).copied().unwrap_or(0.0)));
    #[cfg(test)]
    lm_trial_copies::add(saved.len(), x.len());
    for (li, &v) in vars.iter().enumerate() {
        if let (Some(t), Some(s)) = (x.get_mut(v), step.get(li)) {
            *t += s;
        }
    }
}

/// Undoes [`take_step`]: every value saved before the step (all of them saved before any moved,
/// so a variable listed twice gets its value from before the step back).
fn put_back(x: &mut [f64], vars: &[usize], saved: &[f64]) {
    for (&v, s) in vars.iter().zip(saved) {
        if let Some(t) = x.get_mut(v) {
            *t = *s;
        }
    }
}

/// The dense normal matrix `JᵀJ` of a component's Jacobian `j` (`n` columns), adding `Jᵀr` to
/// `g`.
fn normal_equations(j: &Mat, r: &[f64], n: usize, g: &mut [f64]) -> Mat {
    let mut a = Mat::zeros(n, n);
    let mut nz = Vec::new();
    for row in 0..j.rows {
        let ri = r.get(row).copied().unwrap_or(0.0);
        nz.clear();
        nz.extend((0..n).map(|li| (li, j.get(row, li))).filter(|(_, d)| *d != 0.0));
        for &(li, di) in &nz {
            if let Some(gi) = g.get_mut(li) {
                *gi += di * ri;
            }
            for &(lk, dk) in &nz {
                a.add(li, lk, di * dk);
            }
        }
    }
    a
}

fn within_budget(budget: &mut Option<&mut Budget>, work: usize) -> bool {
    budget.as_deref_mut().is_none_or(|b| b.try_charge(work))
}

fn residual_work(lay: &Layout, blocks: &[(Block, Vec<usize>)]) -> usize {
    blocks.iter().fold(lay.n.max(1), |work, (_, vars)| work.saturating_add(vars.len().max(1)))
}

/// The variables LM was given and its runs on this thread, for tests that count what the
/// construction leaves to it.
#[cfg(test)]
pub(crate) mod lm_vars {
    use std::cell::Cell;

    thread_local! {
        static VARS: Cell<usize> = const { Cell::new(0) };
        static RUNS: Cell<usize> = const { Cell::new(0) };
        static QUIET: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn add(n: usize) {
        if QUIET.with(Cell::get) {
            return;
        }
        VARS.with(|c| c.set(c.get() + n));
        RUNS.with(|c| c.set(c.get() + 1));
    }

    /// While one lives, runs are not counted: [`super::polish`] finishes a counted solve.
    pub(super) struct Quiet(bool);

    impl Quiet {
        pub(super) fn new() -> Self {
            Quiet(QUIET.with(|c| c.replace(true)))
        }
    }

    impl Drop for Quiet {
        fn drop(&mut self) {
            QUIET.with(|c| c.set(self.0));
        }
    }

    /// The variables since the last call.
    pub(crate) fn take() -> usize {
        VARS.with(|c| c.replace(0))
    }

    /// The LM runs since the last call.
    pub(crate) fn runs() -> usize {
        RUNS.with(|c| c.replace(0))
    }
}

/// The variables LM worked on, summed over its outer iterations on this thread, for tests that
/// measure the work one solve spends.
#[cfg(test)]
pub(crate) mod lm_work {
    use std::cell::Cell;

    thread_local! {
        static WORK: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn add(n: usize) {
        WORK.with(|c| c.set(c.get() + n));
    }

    /// The work since the last call.
    pub(crate) fn take() -> usize {
        WORK.with(|c| c.replace(0))
    }
}

/// The values LM's trial steps saved on this thread, and the values of the whole sketch at
/// those steps (what a copy of them per trial took, #28656).
#[cfg(test)]
pub(crate) mod lm_trial_copies {
    use std::cell::Cell;

    thread_local! {
        static SAVED: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    pub(super) fn add(saved: usize, whole: usize) {
        SAVED.with(|c| c.set((c.get().0 + saved, c.get().1 + whole)));
    }

    /// The values saved and the whole sketch's values, since the last call.
    pub(crate) fn take() -> (usize, usize) {
        SAVED.with(|c| c.replace((0, 0)))
    }
}

/// A test's override of the iterations the walk that follows the lines may spend (so that it
/// can be made to run out before it arrives). Never set outside tests.
#[cfg(test)]
pub(crate) mod follow_override {
    use std::cell::Cell;

    thread_local! {
        static LIMIT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    pub(crate) fn set(limit: Option<usize>) {
        LIMIT.with(|c| c.set(limit));
    }

    pub(super) fn get() -> Option<usize> {
        LIMIT.with(|c| c.get())
    }

    thread_local! {
        static FALLBACKS: Cell<Vec<(Option<usize>, Option<usize>)>> = const { Cell::new(Vec::new()) };
    }

    /// A walk that did not arrive: the numerical allowance before it, and the one the way
    /// before it starts with.
    pub(super) fn note_fallback(before: Option<usize>, start: Option<usize>) {
        FALLBACKS.with(|c| {
            let mut all = c.take();
            all.push((before, start));
            c.set(all);
        });
    }

    /// The fallbacks since the last call.
    pub(crate) fn take_fallbacks() -> Vec<(Option<usize>, Option<usize>)> {
        FALLBACKS.with(|c| c.take())
    }

    /// One walk that follows the lines: whether the one-jump result held, whether it arrived, the
    /// numerical allowance of the edit before and after it, and the work it spent of its own.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct Walked {
        pub(crate) held: bool,
        pub(crate) arrived: bool,
        pub(crate) edit_before: Option<usize>,
        pub(crate) edit_after: Option<usize>,
        pub(crate) spent: usize,
    }

    thread_local! {
        static WALKS: Cell<Vec<Walked>> = const { Cell::new(Vec::new()) };
    }

    pub(super) fn note_walk(w: Walked) {
        WALKS.with(|c| {
            let mut all = c.take();
            all.push(w);
            c.set(all);
        });
    }

    /// The walks since the last call.
    pub(crate) fn take_walks() -> Vec<Walked> {
        WALKS.with(|c| c.take())
    }

    thread_local! {
        static PROOF: Cell<Option<usize>> = const { Cell::new(None) };
        static PROOFS: Cell<Vec<usize>> = const { Cell::new(Vec::new()) };
        static SCANS: Cell<usize> = const { Cell::new(0) };
    }

    /// Sets the iterations the proof (the reach tests and the halving through zero) of one walk
    /// may spend.
    pub(crate) fn set_proof(limit: Option<usize>) {
        PROOF.with(|c| c.set(limit));
    }

    pub(super) fn proof() -> Option<usize> {
        PROOF.with(|c| c.get())
    }

    /// What the proof of a walk spent, as the walk ended.
    pub(super) fn note_proof(spent: usize) {
        PROOFS.with(|c| {
            let mut all = c.take();
            all.push(spent);
            c.set(all);
        });
    }

    /// The proofs of the walks since the last call.
    pub(crate) fn take_proofs() -> Vec<usize> {
        PROOFS.with(|c| c.take())
    }

    /// One look at a pair of conditions while the sides were listed.
    pub(super) fn note_scan() {
        SCANS.with(|c| c.set(c.get() + 1));
    }

    /// The looks since the last call.
    pub(crate) fn take_scans() -> usize {
        SCANS.with(|c| c.take())
    }
}

/// What the proof of one walk may spend: [`CONTINUATION_ITERS`], or a test's override of it.
fn proof_cap() -> usize {
    #[cfg(test)]
    if let Some(n) = follow_override::proof() {
        return n;
    }
    CONTINUATION_ITERS
}

/// [`FOLLOW_ITERS`], or a test's override of it.
fn follow_iters() -> usize {
    #[cfg(test)]
    if let Some(n) = follow_override::get() {
        return n;
    }
    FOLLOW_ITERS
}

/// A test's override of the value edit's dense LM work allowance (#17905).
#[cfg(test)]
pub(crate) mod edit_work_override {
    use std::cell::Cell;

    thread_local! {
        static OVERRIDE: Cell<Option<usize>> = const { Cell::new(None) };
    }

    pub(crate) fn set(work: Option<usize>) {
        OVERRIDE.with(|c| c.set(work));
    }

    pub(super) fn get() -> Option<usize> {
        OVERRIDE.with(|c| c.get())
    }
}

/// The pinned analysis is exact (see [`pinned`]); in this crate's tests every analysis is
/// checked against the dense analysis of the whole component wherever that one is reliable:
/// its Jacobian finite, and its answer the same from a thousandth to a thousand times its
/// tolerance. (Where it is not, the Jacobian is nearly singular and the two analyses may
/// decide its rank differently: the dense one on the whole matrix, the pinned one on the
/// remainder after eliminating what the constraints pin down, and which pivots fall under the
/// tolerance depends on that order.)
#[cfg(test)]
fn assert_dense_agrees(j: &Mat, rank: usize, determined: &[bool]) {
    let at = |tol: f64| if j.rows > 0 { crate::linalg::determined_vars(j, tol) } else { (vec![false; j.cols], 0) };
    let dense = at(1e-7);
    if j.data.iter().any(|v| !v.is_finite()) || at(1e-10) != dense || at(1e-4) != dense {
        return;
    }
    assert_eq!((rank, determined), (dense.1, dense.0.as_slice()), "the pinned rank analysis disagrees with the dense one");
}

/// Least squared singular value the rows pinning an unknown must have on its own columns
/// (a singular value of 1e-4, a thousand times the rank analysis' pivot tolerance)…
const PIN_RANK: f64 = 1e-8;
/// …and the least ratio of its squared singular values (a condition number of at most 1e4), so
/// that the 2 × 2 test is decided well clear of rounding.
const PIN_CONDITION: f64 = 1e-8;

/// What [`pinned`] works for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pin {
    /// The solve: the candidates are where the seed constructed them, and every row that pins
    /// one must hold there (below `TOL`), as LM will not move it.
    Verified,
    /// The rank analysis of a component some block ties to a constant.
    Anchored,
    /// The rank analysis of a component no block ties to a constant: the point whose first
    /// variable this is counts as a constant (it takes out the translation, see `pinned`).
    Floating(usize),
}

impl Pin {
    /// The first variable of the point taken as a constant.
    fn anchor(self) -> Option<usize> {
        match self {
            Pin::Floating(a) => Some(a),
            Pin::Verified | Pin::Anchored => None,
        }
    }
}

/// Map `keep` to columns `0..` and the other variables of `all` to none.
fn columns(col: &mut [usize], keep: &[usize], all: &[usize]) {
    for v in all {
        if let Some(c) = col.get_mut(*v) {
            *c = usize::MAX;
        }
    }
    for (k, v) in keep.iter().enumerate() {
        if let Some(c) = col.get_mut(*v) {
            *c = k;
        }
    }
}

/// The variables of `vars` neither pinned nor of the point at `anchor` (sorted, as `vars`).
fn unpinned(vars: &[usize], pin: &[bool], anchor: Option<usize>) -> Vec<usize> {
    let anchored = |v: usize| anchor.is_some_and(|a| v == a || v == a + 1);
    vars.iter().zip(pin).filter(|(v, p)| !**p && !anchored(**v)).map(|(v, _)| *v).collect()
}

/// The blocks that read one of `vars` (sorted).
fn blocks_reading<'a>(blocks: &[(Block<'a>, Vec<usize>)], vars: &[usize]) -> Vec<(Block<'a>, Vec<usize>)> {
    blocks.iter().filter(|(_, bv)| bv.iter().any(|v| vars.binary_search(v).is_ok())).map(|(b, v)| (copy_block(b), v.clone())).collect()
}

/// Which variables of one component (`vars`, sorted; `blocks` its blocks) the constraints pin
/// down one unknown after another: an unknown is pinned when the rows of the blocks that read
/// nothing else but constants and unknowns pinned before it have full column rank on its own
/// columns (well conditioned: `PIN_RANK`, `PIN_CONDITION`). Only `candidate` unknowns are
/// pinned; for [`Pin::Verified`] also only where those rows hold.
///
/// Why this is exact. Order the pinned unknowns as they were pinned, P, and call the rest R.
/// Each pinned unknown has its rows S_u, which read nothing after it in P and nothing in R, so
/// the rows S = ∪ S_u of the Jacobian restricted to the columns of P form a block lower
/// triangular matrix whose diagonal blocks have full column rank, and they are zero on R. For
/// any vector (p, r) in the null space of J, S gives p = 0, so the null space is
/// {(0, r) : J_R r = 0}, where J_R is J's columns of R (every row, those of S included, are zero
/// there). Hence:
/// - rank J = |P| + rank J_R: the analysis eliminates P by construction and runs the dense rank
///   analysis on J_R only;
/// - every pinned variable is determined (zero in every null vector), and a variable of R is
///   determined in J exactly when it is in J_R.
///
/// For the solve, the same structure means the pinned values are the only ones near them that
/// satisfy S, given the constants: freezing them at verified values and solving R with LM finds
/// a solution of the whole system whenever one exists with P where the seed put it. (When LM
/// cannot solve R that way, the component is solved whole, as without pinning.)
///
/// A component no block ties to a constant ([`Pin::Floating`]) is invariant under
/// translation: every residual depends only on differences of its points (and radii, which a
/// translation leaves alone), so the translations t_x, t_y are null vectors of J. Removing one
/// point a's two columns then keeps the rank, as any null vector of J is a null vector of J
/// without a (all of whose entries on a are zero) plus a translation: rank J = rank J_{-a}, and
/// J_{-a} is analysed as above with a as a constant. The translations move every point, so no
/// point coordinate of such a component is determined; a radius is determined when it is in
/// J_{-a} (the translations leave it alone).
fn pinned(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    candidate: &dyn Fn(usize) -> bool,
    pin: Pin,
) -> Vec<bool> {
    let nv = vars.len();
    let local = |v: usize| vars.binary_search(&v).ok();
    // Per local unknown (by its first variable's index): pinned, or the anchor.
    let mut done = vec![false; nv];
    if let Some(a) = pin.anchor().and_then(local).and_then(|a| done.get_mut(a)) {
        *a = true;
    }
    let block_units: Vec<Vec<usize>> = blocks
        .iter()
        .map(|(_, bv)| {
            let mut u: Vec<usize> = bv.iter().filter_map(|v| local(lay.unit(*v))).collect();
            u.dedup();
            u
        })
        .collect();
    let mut of_unit: Vec<Vec<usize>> = vec![Vec::new(); nv];
    for (bi, us) in block_units.iter().enumerate() {
        for u in us {
            if let Some(list) = of_unit.get_mut(*u) {
                list.push(bi);
            }
        }
    }
    let open = |done: &[bool], u: &usize| !done.get(*u).copied().unwrap_or(true);
    // Per block: its unknowns not pinned yet. A block is ready for its last one.
    let mut pending: Vec<usize> = block_units.iter().map(|us| us.iter().filter(|u| open(&done, u)).count()).collect();
    let mut ready: Vec<usize> = (0..blocks.len()).filter(|bi| pending.get(*bi) == Some(&1)).rev().collect();
    let mut gram = vec![[0.0_f64; 3]; nv];
    let mut bad = vec![false; nv];
    let mut queue = Vec::new();
    let mut out = vec![false; nv];
    loop {
        while let Some(bi) = ready.pop() {
            let (Some(us), Some((block, _))) = (block_units.get(bi), blocks.get(bi)) else { continue };
            let Some(&u) = us.iter().find(|u| open(&done, u)) else { continue };
            let Some(&first) = vars.get(u) else { continue };
            if bad.get(u).copied().unwrap_or(true) || !candidate(first) {
                continue;
            }
            let Some(g) = gram.get_mut(u) else { continue };
            let residual = accumulate(sk, lay, block, &[first, first + 1][..lay.width(first)], x, g);
            if pin == Pin::Verified
                && !(residual < TOL)
                && let Some(b) = bad.get_mut(u)
            {
                *b = true;
                continue;
            }
            queue.push(u);
        }
        let Some(u) = queue.pop() else { break };
        let (Some(&first), Some(&g)) = (vars.get(u), gram.get(u)) else { continue };
        let w = lay.width(first);
        if !open(&done, &u) || bad.get(u).copied().unwrap_or(true) || !full_rank(g, w) {
            continue;
        }
        for k in u..u + w {
            if let (Some(d), Some(o)) = (done.get_mut(k), out.get_mut(k)) {
                (*d, *o) = (true, true);
            }
        }
        for &bi in of_unit.get(u).into_iter().flatten() {
            if let Some(p) = pending.get_mut(bi) {
                *p = p.saturating_sub(1);
                if *p == 1 {
                    ready.push(bi);
                }
            }
        }
    }
    out
}

/// Add the rows of block `b`, restricted to the columns of `unit` (one or two variables), to
/// `gram` (their AᵀA: [a00, a01, a11]), with the same differences as [`local_system`]; returns
/// the block's largest residual.
fn accumulate(sk: &Sketch, lay: &Layout, b: &Block, unit: &[usize], x: &mut [f64], gram: &mut [f64; 3]) -> f64 {
    let _memo = spline_memo::open();
    if let Some((res, grad)) = point_on_bspline_gradient(&State { sk, lay, x }, b) {
        let at = |v: usize| grad.iter().find(|(gv, _)| *gv == v).map_or(0.0, |(_, d)| *d);
        let a = unit.first().copied().map_or(0.0, at);
        let b_val = unit.get(1).copied().map_or(0.0, at);
        gram[0] += a * a;
        gram[1] += a * b_val;
        gram[2] += b_val * b_val;
        return res.abs();
    }
    let mut r = Vec::new();
    block_residuals(&State { sk, lay, x }, b, &mut r);
    let mut d = [Vec::new(), Vec::new()];
    let (mut plus, mut minus) = (Vec::new(), Vec::new());
    for (&v, dk) in unit.iter().zip(&mut d) {
        let Some(x0) = x.get(v).copied() else { continue };
        let h = direction_difference_step(&State { sk, lay, x }, b, v, x0);
        for (at, out) in [(x0 + h, &mut plus), (x0 - h, &mut minus)] {
            if let Some(xv) = x.get_mut(v) {
                *xv = at;
            }
            out.clear();
            block_residuals(&State { sk, lay, x }, b, out);
        }
        if let Some(xv) = x.get_mut(v) {
            *xv = x0;
        }
        *dk = plus.iter().zip(&minus).map(|(p, m)| (p - m) / (2.0 * h)).collect();
    }
    let [d0, d1] = &d;
    for k in 0..r.len() {
        let (a, b) = (d0.get(k).copied().unwrap_or(0.0), d1.get(k).copied().unwrap_or(0.0));
        gram[0] += a * a;
        gram[1] += a * b;
        gram[2] += b * b;
    }
    max_abs(&r)
}

/// The rows behind `gram` (see [`accumulate`]) have full, well-conditioned column rank on a
/// unit of `width` variables.
fn full_rank(gram: [f64; 3], width: usize) -> bool {
    let [a, b, c] = gram;
    let (min, max) = if width == 1 {
        (a, a)
    } else {
        let max = 0.5 * (a + c + ((a - c).det_powi(2) + 4.0 * b * b).sqrt());
        (if max > 0.0 { (a * c - b * b) / max } else { 0.0 }, max)
    };
    min.is_finite() && max.is_finite() && min >= PIN_RANK && min >= PIN_CONDITION * max
}

/// How far [`Nearby`] steps off the pose, as a fraction of the largest coordinate it moves
/// (at least 1 mm).
const NEARBY_STEP: f64 = 1e-4;
/// Gauss-Newton steps [`Nearby`] takes to solve the stepped pose.
const NEARBY_ITERS: usize = 8;

/// A solved pose a short step along the freedoms: which unpinned unknowns are determined there,
/// the Jacobian there and the values.
struct NearPose {
    determined: Vec<bool>,
    reduced: Reduced,
    x: Vec<f64>,
}

/// The rank analysis of the unpinned unknowns at a solved pose a short step away along their
/// freedoms (see [`Nearby::determined`]).
struct Nearby<'s, 'a> {
    /// The blocks that read `rest`.
    blocks: &'s [(Block<'a>, Vec<usize>)],
    /// The unpinned unknowns (sorted).
    rest: &'s [usize],
    /// The column of each variable of `rest` (see [`columns`]).
    col: &'s [usize],
}

impl Nearby<'_, '_> {
    /// Which of `rest` are still determined a short step along their freedoms, back on the
    /// constraints. The rank analysis reads the Jacobian at one pose. Where a constraint is at
    /// a turning point along a freedom, that freedom leaves it unchanged to first order, and
    /// what it does move looks fixed. A point on a line held at a distance from a point off the
    /// line is the case: square across, at its longest, the point slides along the line while
    /// the line stays put to first order, but the line moves in as the point slides. The count
    /// of freedoms is the same, only which unknowns they move differs; a step along them
    /// leaves the turning point and shows it. `j`, `det` and `rank`: the analysis at `x`.
    /// `None` when there is nothing to check (no freedom, or nothing determined unless
    /// `anyway`), the component is too large, or the step does not solve back to the same rank.
    fn determined(&self, sk: &Sketch, lay: &Layout, x: &[f64], j: &Mat, det: &[bool], rank: usize, anyway: bool) -> Option<NearPose> {
        let m = self.rest.len();
        if m > redundancy::MAX_REDUNDANCY_VARS || rank >= m || !(anyway || det.iter().any(|d| *d)) {
            return None;
        }
        // Weights no simple relation ties together, so the step mixes every freedom.
        let (dir, _) = crate::linalg::null_mix(j, 1e-7, |k| 1.0 + 0.5 * ((k as f64 + 1.0) * 0.618_033_988_749_895).fract());
        let peak = max_abs(&dir);
        if !(peak > 0.0) {
            return None;
        }
        let size = self.rest.iter().filter_map(|v| x.get(*v)).fold(1.0_f64, |s, v| s.max(v.abs()));
        let step = NEARBY_STEP * size / peak;
        let mut y = x.to_vec();
        for (v, d) in self.rest.iter().zip(&dir) {
            if let Some(yv) = y.get_mut(*v) {
                *yv += step * d;
            }
        }
        for _ in 0..NEARBY_ITERS {
            let (r, jy, _) = local_system(sk, lay, self.blocks, &mut y, self.col, m);
            if !r.iter().all(|v| v.is_finite()) {
                return None;
            }
            if max_abs(&r) < TOL {
                let reduced = Reduced::of(&jy, 1e-7);
                let (near, near_rank) = reduced.determined();
                return (near_rank == rank).then_some(NearPose { determined: near, reduced, x: y });
            }
            // A least-squares step, damped only enough to keep the normal equations regular.
            let mut a = Mat::zeros(m, m);
            let mut g = vec![0.0; m];
            for (row, rv) in r.iter().enumerate() {
                for c1 in 0..m {
                    let v1 = jy.get(row, c1);
                    if v1 == 0.0 {
                        continue;
                    }
                    if let Some(gc) = g.get_mut(c1) {
                        *gc -= v1 * rv;
                    }
                    for c2 in 0..m {
                        a.add(c1, c2, v1 * jy.get(row, c2));
                    }
                }
            }
            let diag = (0..m).map(|c| a.get(c, c)).fold(0.0_f64, f64::max);
            for c in 0..m {
                a.add(c, c, 1e-12 * diag.max(1e-12));
            }
            let d = lin_solve(a, g)?;
            for (v, dv) in self.rest.iter().zip(&d) {
                if let Some(yv) = y.get_mut(*v) {
                    *yv += dv;
                }
            }
        }
        None
    }
}

/// Solve the sketch in place. On failure the geometry is restored and the report lists the
/// violated constraints.
pub fn solve(sk: &mut Sketch) -> SolveReport {
    solve_with(sk, &Hold::default(), None, Analysis::Full, None)
}

/// Solve with some geometry held as if it were fixed (for this solve only): applying a
/// constraint between two entities holds the first so only the second moves. Everything else
/// moves as little as it can. On failure the geometry is restored.
pub fn solve_holding(sk: &mut Sketch, hold: &Hold) -> SolveReport {
    solve_with(sk, hold, None, Analysis::Full, None)
}

/// What a solve works out besides placing the geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Analysis {
    /// Freedom analysis plus redundant constraint IDs. This is the complete diagnostic report
    /// used by the public solve helpers and final sketch evaluation.
    Full,
    /// Degrees of freedom and which geometry the constraints determine, with the same rank
    /// analysis as `Full`, but no redundant constraint search (`redundant` is empty).
    Freedom,
    /// Only whether it solved: the report's `dof` is 0 and its determined flags are empty. For
    /// solves whose report is only checked with [`SolveReport::ok`] (the frames of a drag).
    StatusOnly,
}

/// [`solve`] with some geometry held as if it were fixed (for this solve only): applying a
/// constraint between two entities holds the first so only the second moves; a drag holds what
/// it drags. Everything else moves as little as it can. On failure the geometry is restored.
///
/// `reference`, after an interactive move: the points' positions from before it. Points the
/// constraints pin down keep the orientation they had there rather than the one the move left
/// them in. Points appended after the reference was taken use their current positions; a
/// reference longer than the point list is ignored.
///
/// `budget`: the work the seed's cluster decomposition may do, shared with other solves (the
/// steps of a live drag frame, [`Budget::frame`]); [`Budget::full`] for this solve alone when
/// `None`.
pub fn solve_with(sk: &mut Sketch, hold: &Hold, reference: Option<&[Vec2]>, analysis: Analysis, budget: Option<&mut Budget>) -> SolveReport {
    let mut own = Budget::full();
    solve_from(sk, hold, reference, analysis, None, budget.unwrap_or(&mut own))
}

/// Driving values by constraint id (see [`Sketch::driving_values`]).
pub type DrivingValues = std::collections::BTreeMap<String, f64>;

/// [`solve`] after driving values changed: the sketch's geometry is its stored solved state,
/// solved for `old` (by constraint id; constraints added since have none). A component the
/// construction leaves to the iteration (a triconnected one) can fail to converge, or fold a
/// constrained triangle over, when solved for the new values in one jump; it is then solved
/// again by stepping its changed values from old to new (see `continue_values`). Where no
/// value changed a solve behaves as [`solve`].
pub fn solve_after_value_edit(sk: &mut Sketch, old: &DrivingValues) -> SolveReport {
    solve_after_edit(sk, old, None)
}

/// [`solve_after_value_edit`] of a sketch whose linked geometry may have moved as well: once
/// its links are refreshed ([`Sketch::update_link`]), the linked points are where their sources
/// are now and everything else is still the stored solved state. `stored` has every point's
/// position in that state ([`Sketch::positions_in`]; `None` when no link moved), and the sides
/// and turns the solve keeps are read there, as [`solve_with`] reads them from the positions
/// before an interactive move. Read where the links are now, a point dimensioned from a
/// projected line is on the far side of it as soon as the source moves the line past the point.
pub fn solve_after_edit(sk: &mut Sketch, old: &DrivingValues, stored: Option<&[Vec2]>) -> SolveReport {
    solve_after_edit_with_analysis(sk, old, stored, Analysis::Full)
}

/// [`solve_after_edit`] with only the requested diagnostics. Continuation, branch checks and
/// geometry restoration are identical at every analysis level.
pub fn solve_after_edit_with_analysis(sk: &mut Sketch, old: &DrivingValues, stored: Option<&[Vec2]>, analysis: Analysis) -> SolveReport {
    // Its continuation and step tries repeat runs of one another ([`lm_memo`]).
    lm_memo::scope(|| solve_after_edit_now(sk, old, stored, analysis))
}

/// [`solve_after_edit_with_analysis`] remembering nothing, and the same remembering runs of
/// components of any size with the runs it took again: for tests that the two are the same.
#[cfg(test)]
pub(crate) fn solve_after_value_edit_both(sk: &Sketch, old: &DrivingValues) -> ((Sketch, SolveReport), (Sketch, SolveReport), usize) {
    let mut plain = sk.clone();
    let plain_report = solve_after_edit_now(&mut plain, old, None, Analysis::Full);
    let mut remembered = sk.clone();
    let (report, hits) = lm_memo::tests::any_size(|| solve_after_edit_with_analysis(&mut remembered, old, None, Analysis::Full));
    ((plain, plain_report), (remembered, report), hits)
}

fn solve_after_edit_now(sk: &mut Sketch, old: &DrivingValues, stored: Option<&[Vec2]>, analysis: Analysis) -> SolveReport {
    let drawn: Vec<Vec2> = stored.map_or_else(|| sk.points.iter().map(|p| p.pos).collect(), <[Vec2]>::to_vec);
    // A constraint added since `old` has no value there. Measure what it reads on the drawn
    // geometry and use that as the value it was edited from: otherwise neither the value's
    // continuation nor the storage-side checks see the edit, and a sketch can turn over (a
    // circle tangent to two lines jumping from inside their angle to outside it, #18364).
    let mut old = old.clone();
    if sk.constraints.iter().any(|c| !old.contains_key(&c.id)) {
        let mut at_drawn = sk.clone();
        for (p, pos) in at_drawn.points.iter_mut().zip(&drawn) {
            p.pos = *pos;
        }
        for c in &sk.constraints {
            if !old.contains_key(&c.id)
                && let Some(value) = measure_dimension(&at_drawn, &c.kind)
            {
                old.insert(c.id.clone(), value);
            }
        }
    }
    let old_values: Vec<Option<f64>> = sk.constraints.iter().map(|c| old.get(&c.id).copied()).collect();
    let before = stored.is_none().then(|| sk.clone());
    let mut budget = Budget::full().for_edit(edit_work());
    let report = solve_from(sk, &Hold::default(), stored, analysis, Some(&old_values), &mut budget);
    let report = if report.keeps_orientation() {
        report
    } else {
        match before.and_then(|before| solve_in_steps(&before, &old, analysis, &mut budget)) {
            Some((stepped, stepped_report)) => {
                *sk = stepped;
                stepped_report
            }
            None => report,
        }
    };
    keep_sides_at_zero(sk, &drawn);
    report
}

/// A horizontal or vertical distance at zero has its two points level, so the solved geometry
/// no longer says which side of `p` the point `q` was on, and a later edit away from zero opens
/// towards `q` past `p` ([`distance_opening_slope`]): a point drawn on the negative side would
/// come back mirrored, reported solved (#15766). The distance is unsigned, so where `sk` has
/// such a distance at zero whose `q` was behind its `p` in `before` (the positions it was
/// solved from), its points are swapped: the side lives on in their order. Call it wherever a
/// solved state replaces the positions a sketch is stored with.
pub fn keep_sides_at_zero(sk: &mut Sketch, before: &[Vec2]) {
    let (points, constraints) = (&sk.points, &mut sk.constraints);
    let now = |p: usize| points.get(p).map(|x| x.pos);
    let was = |p: usize| before.get(p).copied();
    // Pairs of points held level (`HorizontalPoints`) or plumb (`VerticalPoints`): a plain
    // distance between two of them is a distance along that axis, and has a side all the same.
    let aligned: Vec<(usize, usize, bool)> = constraints
        .iter()
        .filter(|c| !c.driven)
        .filter_map(|c| match c.kind {
            ConstraintKind::HorizontalPoints { p, q } => Some((p, q, true)),
            ConstraintKind::VerticalPoints { p, q } => Some((p, q, false)),
            _ => None,
        })
        .collect();
    for c in constraints.iter_mut() {
        if let ConstraintKind::Distance { p, q, value } = c.kind
            && value.abs() <= TOL
            && !c.driven
            && now(p).zip(now(q)).is_some_and(|(a, b)| a.dist(b) <= TOL)
        {
            let behind = aligned
                .iter()
                .filter(|&&(a, b, _)| (a, b) == (p, q) || (a, b) == (q, p))
                .any(|&(_, _, level)| was(p).zip(was(q)).is_some_and(|(a, b)| if level { b.x < a.x - TOL } else { b.y < a.y - TOL }));
            if behind && let ConstraintKind::Distance { p, q, .. } = &mut c.kind {
                std::mem::swap(p, q);
            }
            continue;
        }
        let behind = match c.kind {
            ConstraintKind::DistanceX { p, q, value } if value.abs() <= TOL => {
                now(p).zip(now(q)).is_some_and(|(a, b)| (b.x - a.x).abs() <= TOL) && was(p).zip(was(q)).is_some_and(|(a, b)| b.x < a.x - TOL)
            }
            ConstraintKind::DistanceY { p, q, value } if value.abs() <= TOL => {
                now(p).zip(now(q)).is_some_and(|(a, b)| (b.y - a.y).abs() <= TOL) && was(p).zip(was(q)).is_some_and(|(a, b)| b.y < a.y - TOL)
            }
            _ => false,
        };
        if let (true, ConstraintKind::DistanceX { p, q, .. } | ConstraintKind::DistanceY { p, q, .. }) = (behind, &mut c.kind) {
            std::mem::swap(p, q);
        }
    }
}

/// A horizontal or vertical distance takes the order of its points from `solved`, the same
/// constraint solved: where [`keep_sides_at_zero`] swapped them, the stored sketch keeps that
/// order with the solved positions.
pub fn keep_point_order(stored: &mut ConstraintKind, solved: &ConstraintKind) {
    use ConstraintKind::{Distance, DistanceX, DistanceY};
    if let (DistanceX { p, q, .. }, DistanceX { p: sp, q: sq, .. })
    | (DistanceY { p, q, .. }, DistanceY { p: sp, q: sq, .. })
    | (Distance { p, q, .. }, Distance { p: sp, q: sq, .. }) = (stored, solved)
    {
        (*p, *q) = (*sp, *sq);
    }
}

/// A value edit solved in [`EDIT_STEPS`] steps (each a few times more of them than the last
/// try), the whole sketch at a time, each step a full solve (seed and iteration) from the last
/// step's solution. Continuation follows one solution branch by the iteration alone, from
/// sub-step to sub-step; that branch can end before the new values where a solve from the
/// values a step before still reaches them keeping every turn (the linkage family in
/// `continuation_tests`). `None` when no try reaches the new values keeping every orientation,
/// when nothing that can be stepped changed, or when the sketch is not solved for the old values.
fn solve_in_steps(start: &Sketch, old: &DrivingValues, analysis: Analysis, budget: &mut Budget) -> Option<(Sketch, SolveReport)> {
    let changed: Vec<(usize, f64, f64)> = start
        .constraints
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let new = c.kind.value()?;
            let was = *old.get(&c.id)?;
            (was != new && was.is_finite() && new.is_finite()).then_some((i, was, new))
        })
        .collect();
    let steppable = |&(i, was, new): &(usize, f64, f64)| start.constraints.get(i).is_some_and(|c| steppable(&c.kind, was, new));
    if changed.is_empty() || !changed.iter().all(steppable) || !solved_for(start, old) {
        return None;
    }
    'tries: for steps in EDIT_STEPS {
        if budget.numeric_exhausted() {
            return None;
        }
        let mut at = start.clone();
        let mut values = old.clone();
        let mut last = None;
        for k in 1..=steps {
            if budget.numeric_exhausted() {
                return None;
            }
            let t = k as f64 / steps as f64;
            for &(i, was, new) in &changed {
                if let Some(c) = at.constraints.get_mut(i) {
                    c.kind.set_value(if k == steps { new } else { was + (new - was) * t });
                }
            }
            let from: Vec<Option<f64>> = at.constraints.iter().map(|c| values.get(&c.id).copied()).collect();
            let step_analysis = if k == steps { analysis } else { Analysis::StatusOnly };
            let left_before = budget.numeric_left().unwrap_or(0);
            let mut step = Budget::full().for_edit(left_before);
            let report = solve_from(&mut at, &Hold::default(), None, step_analysis, Some(&from), &mut step);
            budget.charge_numeric(left_before - step.numeric_left().unwrap_or(0));
            if !report.keeps_orientation() {
                continue 'tries;
            }
            values = at.driving_values();
            last = Some(report);
        }
        return last.map(|report| (at, report));
    }
    None
}

/// How many steps [`solve_in_steps`] tries a value edit in, fewest first.
const EDIT_STEPS: [usize; 4] = [2, 4, 8, 16];

/// The sketch's geometry is a solved state for the driving values `old`: there is a state to
/// step from and orientations to keep, as `ValueEdit::starts_solved` decides it per component
/// (a sketch stored unsolved has neither, and its one-jump result stands).
fn solved_for(sk: &Sketch, old: &DrivingValues) -> bool {
    let mut was = sk.clone();
    for c in &mut was.constraints {
        if let (Some(_), Some(v)) = (c.kind.value(), old.get(&c.id)) {
            c.kind.set_value(*v);
        }
    }
    let lay = layout(&was, &Hold::default());
    let mut x = initial_x(&was, &lay);
    let (blocks, _) = build_blocks(&was, &lay, &points_on_curves(&was));
    max_abs(&system(&was, &lay, &blocks, &mut x, false).0) < ACCEPT
}

/// The orientations of `stored` that `solved` (the same sketch, its links moved and solved
/// again) turned over, by constraint id: the sides of unsigned offsets, the turns of distance
/// triangles and which way lines held parallel or square to each other point, each read where
/// `stored` has its points and where `solved` has them. A solve after its links moved checks
/// none of these when no value changed, so a jump can land on the mirror image of a part of the
/// sketch (or turn it half round a point) and still report it solved. Empty when the two
/// sketches are not the same entities (a link was rebuilt).
pub fn flips_from_stored(solved: &Sketch, stored: &Sketch) -> Vec<String> {
    flips(solved, stored, Turned::Both, 0.0)
}

/// [`flips_from_stored`] without the senses of parallel and perpendicular lines: the turns a
/// solve after a link move must not make. A turned sense only asks for the walk
/// ([`solve_after_link_move`]): where the walk cannot keep it either, the links may run the line
/// through zero length, which turns it end for end as the only solution.
pub fn side_flips_from_stored(solved: &Sketch, stored: &Sketch) -> Vec<String> {
    flips(solved, stored, Turned::Sides, 0.0)
}

/// Which orientations [`flips`] compares.
#[derive(Clone, Copy, PartialEq)]
enum Turned {
    /// The sides and turns a value edit keeps too ([`orients`]).
    Sides,
    /// The senses of parallel and perpendicular lines ([`senses`]).
    Senses,
    Both,
}

/// [`flips_from_stored`] of the orientations `which` names; a sense is no reference for a line
/// no longer than `reach` (see [`senses`]).
fn flips(solved: &Sketch, stored: &Sketch, which: Turned, reach: f64) -> Vec<String> {
    let aligned = solved.points.len() == stored.points.len()
        && solved.curves.len() == stored.curves.len()
        && solved.constraints.len() == stored.constraints.len()
        && solved.points.iter().zip(&stored.points).all(|(p, q)| p.id == q.id)
        && solved.constraints.iter().zip(&stored.constraints).all(|(c, d)| c.id == d.id);
    if !aligned {
        return Vec::new();
    }
    let hold = Hold::default();
    let (lay_before, lay_now) = (layout(stored, &hold), layout(solved, &hold));
    let (x_before, x_now) = (initial_x(stored, &lay_before), initial_x(solved, &lay_now));
    let before = State { sk: stored, lay: &lay_before, x: &x_before };
    let now = State { sk: solved, lay: &lay_now, x: &x_now };
    let (blocks, _) = build_blocks(stored, &lay_before, &points_on_curves(stored));
    let mut checked = Vec::new();
    if which != Turned::Senses {
        checked = orients(&before, &blocks);
    }
    if which != Turned::Sides {
        checked.extend(senses(&before, &now, &blocks, reach));
    }
    let mut out: Vec<String> = Vec::new();
    for (o, cs) in checked {
        if reference_orientation(&before, o).zip(orientation(&now, o)).is_some_and(|(b, n)| b != n) {
            for ci in cs {
                if let Some(c) = stored.constraints.get(ci)
                    && !out.contains(&c.id)
                {
                    out.push(c.id.clone());
                }
            }
        }
    }
    out
}

/// The finest steps a link move is split into: a walk that needs smaller ones gives up.
const LINK_STEPS: usize = 4096;
/// The walk's first step (in [`LINK_STEPS`]), small enough to stay on the stored solution's
/// branch; the secant of it predicts the next.
const LINK_FIRST_STEP: usize = 4;
/// Most solves one [`solve_after_link_move`] may spend.
const LINK_STEP_SOLVES: usize = 400;
/// In a finest step of the walk, a sense is no reference for a line no longer than this many
/// times the farthest a linked point moves in the step: the links may run such a line through
/// zero length within the step, which turns it end for end as the only solution.
const THROUGH_ZERO: f64 = 4.0;

/// [`solve_after_edit`] for a sketch whose linked (or fixed) points moved far from where
/// `stored` has them, when that solve fails or turns the sketch over (also as
/// [`flips_from_stored`] tells): one jump can take a
/// sketch of many constraints to a solution it cannot reach (the iteration fails) or to
/// another one (a dimension's side flips), although the sketch solves where the links are now
/// when it is drawn there. The changed values are solved first with the links where they were
/// stored; then the moved points are walked from there to where they are now, in steps that
/// halve where a step fails or turns a constraint over and grow again where they solve, each
/// solved from the last two solutions carried on along their secant. `sk` is the stored sketch with its links refreshed and
/// its new values applied (what [`solve_after_edit`] takes), `old` the values `stored` is
/// solved for. `None` (and `sk` left as it was) when nothing moved, the point lists differ (a
/// link was rebuilt), or the walk does not reach the end.
pub fn solve_after_link_move(sk: &mut Sketch, stored: &Sketch, old: &DrivingValues, analysis: Analysis) -> Option<SolveReport> {
    let aligned = sk.points.len() == stored.points.len() && sk.points.iter().zip(&stored.points).all(|(p, q)| p.id == q.id);
    if !aligned || sk.curves.len() != stored.curves.len() {
        return None;
    }
    let to: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    let from: Vec<Vec2> = stored.points.iter().map(|p| p.pos).collect();
    let moving: Vec<usize> =
        sk.points.iter().enumerate().filter(|(i, p)| (p.fixed || p.link.is_some()) && from.get(*i) != to.get(*i)).map(|(i, _)| i).collect();
    // Linked circles keep their radius as a constant: it is walked with the points.
    let radius = |c: &crate::model::Curve| match c.kind {
        CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } if c.link.is_some() => Some(r),
        _ => None,
    };
    let radii: Vec<(usize, f64, f64)> = sk
        .curves
        .iter()
        .zip(&stored.curves)
        .enumerate()
        .filter_map(|(i, (c, s))| Some((i, radius(s)?, radius(c)?)))
        .filter(|(_, a, b)| a != b)
        .collect();
    if moving.is_empty() && radii.is_empty() {
        return None;
    }
    // The farthest a linked point (or radius) moves over the whole walk.
    let span = moving
        .iter()
        .filter_map(|&i| Some(from.get(i)?.dist(*to.get(i)?)))
        .chain(radii.iter().map(|(_, a, b)| (b - a).abs()))
        .fold(0.0_f64, f64::max);
    let target = sk.clone();
    // The walk's sketch at `t` of the way: the moved points and linked radii there, every other
    // point and every other circle's radius where the last solved step left them (a circle held
    // a distance from a linked circle that grows past it follows it, rather than starting each
    // step from where it was stored, on the other side or right on it).
    let at = |t: f64, solved: &Walked| -> Sketch {
        let mut step = target.clone();
        for (p, s) in step.points.iter_mut().zip(&solved.0) {
            p.pos = *s;
        }
        for (c, r) in step.curves.iter_mut().zip(&solved.1) {
            if let (CurveKind::Circle { r: radius, .. } | CurveKind::Ellipse { r: radius, .. }, Some(r)) = (&mut c.kind, r) {
                *radius = *r;
            }
        }
        for &i in &moving {
            if let (Some(p), Some(a), Some(b)) = (step.points.get_mut(i), from.get(i), to.get(i)) {
                p.pos = *a + (*b - *a) * t;
            }
        }
        for &(i, a, b) in &radii {
            if let Some(crate::model::Curve { kind: CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. }, .. }) = step.curves.get_mut(i) {
                *r = a + (b - a) * t;
            }
        }
        step
    };
    // The new values where the links were stored (a value edit, continued as `solve_after_edit` does).
    let mut first = at(0.0, &walked(stored));
    if !solve_after_edit_with_analysis(&mut first, old, None, Analysis::StatusOnly).keeps_orientation() {
        return None;
    }
    let mut solved = walked(&first);
    let values = target.driving_values();
    // Predictor and corrector: each step starts from the last two solutions carried on along
    // their secant (a tangent to a moving circle moves with it instead of hopping to the
    // circle's other side) and is solved from there. A tiny first step gives the secant; a
    // step grows while it solves, and stays below one that failed (a failed solve costs the
    // iteration's whole budget) until a run of solved steps lets it grow again.
    let mut prev: Option<(usize, Walked)> = None;
    let (mut t, mut h, mut cap, mut run, mut spent) = (0usize, LINK_FIRST_STEP, LINK_STEPS, 0usize, 0usize);
    while t < LINK_STEPS {
        if spent >= LINK_STEP_SOLVES {
            return None;
        }
        spent += 1;
        let next = (t + h).min(LINK_STEPS);
        let start: Walked = match &prev {
            Some((tp, pp)) if *tp < t => {
                let k = (next - t) as f64 / (t - tp) as f64;
                (
                    solved.0.iter().zip(&pp.0).map(|(s, p)| *s + (*s - *p) * k).collect(),
                    solved.1.iter().zip(&pp.1).map(|(s, p)| s.zip(*p).map(|(s, p)| s + (s - p) * k).or(*s)).collect(),
                )
            }
            _ => solved.clone(),
        };
        let mut step = at(next as f64 / LINK_STEPS as f64, &start);
        let last = at(t as f64 / LINK_STEPS as f64, &solved);
        let before = step.positions_in(&last);
        // A sense that turns in a larger step halves it; in a finest one, a line the links move
        // across zero length may come out end for end.
        let reach = if h == 1 { THROUGH_ZERO * span * (next - t) as f64 / LINK_STEPS as f64 } else { 0.0 };
        if solve_after_edit_with_analysis(&mut step, &values, before.as_deref(), Analysis::StatusOnly).keeps_orientation()
            && flips(&step, &last, Turned::Both, reach).is_empty()
        {
            prev = Some((t, std::mem::replace(&mut solved, walked(&step))));
            t = next;
            run += 1;
            if run >= 3 {
                (cap, run) = ((2 * cap).min(LINK_STEPS), 0);
            }
            h = (2 * h).min(cap).max(1);
        } else if h > 1 {
            (cap, run) = ((h / 2).max(1), 0);
            h /= 2;
        } else {
            return None;
        }
    }
    let mut done = at(1.0, &solved);
    let end = done.clone();
    let report = solve_with(&mut done, &Hold::default(), Some(&solved.0), analysis, None);
    // Sides and turns are the stored sketch's (the value edit kept them); the senses of parallel
    // and perpendicular lines are the walk's end's: each step kept the last one's, from the
    // value edit's (which keeps none) on, except where the links ran a line through zero length.
    (report.keeps_orientation() && flips(&done, stored, Turned::Sides, 0.0).is_empty() && flips(&done, &end, Turned::Senses, 0.0).is_empty()).then(
        || {
            *sk = done;
            report
        },
    )
}

/// Where a walk ([`solve_after_link_move`]) has a sketch: its points, and each circle's and
/// ellipse's radius (`None` for other curves).
type Walked = (Vec<Vec2>, Vec<Option<f64>>);

fn walked(sk: &Sketch) -> Walked {
    let radius = |c: &crate::model::Curve| match c.kind {
        CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. } => Some(r),
        _ => None,
    };
    (sk.points.iter().map(|p| p.pos).collect(), sk.curves.iter().map(radius).collect())
}

impl Sketch {
    /// Each dimension's driving value by constraint id, as [`solve_after_value_edit`] takes
    /// them.
    pub fn driving_values(&self) -> DrivingValues {
        self.constraints.iter().filter_map(|c| Some((c.id.clone(), c.kind.value()?))).collect()
    }

    /// Whether the line `line` is swung from the direction it has here to the one it has in
    /// `after`, the same sketch with other driving values: the values are stepped from these to
    /// `after`'s, each step solved from the one before, and the line is never taken to nothing
    /// nor turned a quarter round or more between two steps (a size that makes its ends pass
    /// through each other does both). `Some(false)` where it is, or where the last step does not
    /// end where `after` has the line; `None` where a step does not solve. A diameter of a
    /// circle has no point off it to say which half it takes: the way it went says.
    pub fn line_swings_to(&self, after: &Sketch, line: &str) -> Option<bool> {
        /// Steps from the old values to the new ones: a half turn is under three degrees a step.
        const STEPS: u32 = 64;
        let direction = |sk: &Sketch| match sk.curves.iter().find(|c| c.id == line)?.kind {
            CurveKind::Line { a, b } => (sk.point(b)? - sk.point(a)?).normalized(),
            _ => None,
        };
        let (from, to) = (self.driving_values(), after.driving_values());
        let mut sk = self.clone();
        let mut was = direction(&sk)?;
        let mut old = from.clone();
        for i in 1..=STEPS {
            let t = f64::from(i) / f64::from(STEPS);
            let now: DrivingValues = from.iter().map(|(id, v)| (id.clone(), to.get(id).map_or(*v, |w| v + (w - v) * t))).collect();
            for c in sk.constraints.iter_mut().filter(|c| !c.driven) {
                if let Some(v) = now.get(&c.id) {
                    c.kind.set_value(*v);
                }
            }
            if !solve_after_value_edit(&mut sk, &old).ok() {
                return None;
            }
            old = now;
            let Some(now) = direction(&sk) else { return Some(false) };
            if was.dot(now) <= 0.0 {
                return Some(false);
            }
            was = now;
        }
        Some(direction(after).is_some_and(|end| end.dot(was) > 0.5))
    }
}

/// The variables' values where the sketch is now.
fn initial_x(sk: &Sketch, lay: &Layout) -> Vec<f64> {
    let mut x = vec![0.0; lay.n];
    for (i, p) in sk.points.iter().enumerate() {
        if let Some(v) = lay.pvar.get(i).copied().flatten() {
            set_point(&mut x, v, p.pos);
        }
    }
    for (i, c) in sk.curves.iter().enumerate() {
        if let (CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. }, Some(v)) = (&c.kind, lay.rvar.get(i).copied().flatten())
            && let Some(s) = x.get_mut(v)
        {
            *s = *r;
        }
    }
    x
}

/// The solve's blocks in order (the curves' own relations, then the sketch groups' frames, then
/// the driving constraints not held by a sketch group, in constraint order) with the variables each reads, and per block whether it reads a constant
/// point.
fn build_blocks<'a>(sk: &'a Sketch, lay: &Layout, on_curve: &[(usize, usize)]) -> (Vec<(Block<'a>, Vec<usize>)>, Vec<bool>) {
    let mut raw = Vec::new();
    for (k, c) in sk.curves.iter().enumerate() {
        if let CurveKind::Spline { pts, periodic: true, control: false, .. } = &c.kind
            && let (Some(a), Some(b)) = (pts.first(), pts.last())
            && a != b
        {
            raw.push(Block::Closure { a: *a, b: *b });
        }
        if let CurveKind::Arc { c, a, b } = c.kind
            && !sk.offset_arc_follows_source(k)
        {
            raw.push(Block::Arc { c, a, b });
        }
    }
    for (_, offset) in sk.driven_offsets() {
        raw.push(Block::Offset(std::rc::Rc::new(offset)));
    }
    for (fi, f) in sk.frame_rows().into_iter().enumerate() {
        let (o, x) = (f.o, f.x);
        for (p, [u, v]) in f.points {
            raw.push(Block::Frame { p, o, x, u, v, f: fi });
        }
        let l0 = (f.scale == crate::group::GroupScale::Fixed).then_some(f.length);
        if let Some(l0) = l0 {
            raw.push(Block::FrameLength { o, x, l0 });
        }
        for (r, k) in f.radii {
            raw.push(Block::FrameRadius { r, o, x, k, l0, f: fi });
        }
    }
    let mut copied = std::collections::HashSet::new();
    for (pattern, relations) in sk.driven_patterns() {
        copied.extend(relations);
        raw.push(Block::Pattern(std::rc::Rc::new(pattern)));
    }
    let held = sk.held_mask();
    let mut touch_index = None;
    for (i, c) in sk.constraints.iter().enumerate() {
        if c.driven
            || copied.contains(&i)
            || matches!(c.kind, ConstraintKind::OffsetDistance { .. } | ConstraintKind::PatternSpacing { .. })
            || sk.follows_its_source(&c.kind)
            || held.as_ref().is_some_and(|h| h.get(i).copied().unwrap_or(false))
        {
            continue;
        }
        raw.push(match touch_point(sk, &c.kind, on_curve, &mut touch_index) {
            Some(p) => Block::TangentAt(i, &c.kind, p),
            None => Block::User(i, &c.kind),
        });
    }
    let mut blocks: Vec<(Block, Vec<usize>)> = Vec::with_capacity(raw.len());
    let mut reads_constant = Vec::with_capacity(raw.len());
    for bl in raw {
        let (vars, constant) = block_vars(sk, lay, &bl);
        blocks.push((bl, vars));
        reads_constant.push(constant);
    }

    (blocks, reads_constant)
}

#[cfg(not(test))]
fn solve_from(
    sk: &mut Sketch,
    hold: &Hold,
    reference: Option<&[Vec2]>,
    analysis: Analysis,
    old_values: Option<&[Option<f64>]>,
    budget: &mut Budget,
) -> SolveReport {
    solve_sensed(sk, hold, reference, analysis, old_values, budget)
}

/// In this crate's tests every solve is repeated without the constructive seed: the seed only
/// chooses where the iteration starts, so status, degrees of freedom and determined flags must
/// not depend on it, nor the (empty) failing list of a solved sketch. The one difference
/// allowed is the seed's purpose: the iteration from the plain start fails where the seeded
/// one solves. Which constraints a failed solve leaves violated depends on where the iteration
/// stopped; the seed may only narrow it.
#[cfg(test)]
fn solve_from(
    sk: &mut Sketch,
    hold: &Hold,
    reference: Option<&[Vec2]>,
    analysis: Analysis,
    old_values: Option<&[Option<f64>]>,
    budget: &mut Budget,
) -> SolveReport {
    use crate::construct::switch;
    let whole = carried_differential(sk).then(|| {
        let mut whole = sk.clone();
        let report = carried::switch::without(|| solve_sensed(&mut whole, hold, reference, analysis, old_values, &mut Budget::full()));
        (whole, report)
    });
    if !(switch::seed_on() && switch::differential_on()) {
        let with = solve_sensed(sk, hold, reference, analysis, old_values, budget);
        if let Some((whole, without)) = whole {
            assert_same_as_whole(sk, hold, &with, &whole, &without);
        }
        return with;
    }
    let mut plain = sk.clone();
    let without = switch::without_seed(|| solve_sensed(&mut plain, hold, reference, analysis, old_values, &mut Budget::full()));
    let with = solve_sensed(sk, hold, reference, analysis, old_values, budget);
    assert_same_outcome(&with, &without);
    if let Some((whole, without)) = whole {
        assert_same_as_whole(sk, hold, &with, &whole, &without);
    }
    with
}

/// The points a plain solve of `sk` leaves out of the solve ([`carried`]), ascending.
#[cfg(test)]
pub(crate) fn left_out_points(sk: &Sketch) -> Vec<usize> {
    let lay = layout(sk, &Hold::default());
    let (blocks, constant) = build_blocks(sk, &lay, &points_on_curves(sk));
    carried::carry(sk, &lay, blocks, constant).2.points()
}

/// In this crate's tests a solve of a sketch with groups small enough to solve whole is repeated
/// with every group member kept in the solve ([`carried`]): leaving them out must not change
/// the outcome.
#[cfg(test)]
fn carried_differential(sk: &Sketch) -> bool {
    !sk.groups.is_empty() && carried::switch::on() && sk.points.len() <= 1_000
}

/// The outcome leaving group members out of the solve must not change (see
/// [`carried_differential`]): status and, for a solved sketch, freedoms, and, where everything
/// is determined, every position (to well within what the iteration solves to: the solve that
/// keeps them holds their frame rows only to its tolerance). What is determined and redundant is
/// compared where the solve that keeps them analysed it: a group of more than
/// `MAX_REDUNDANCY_VARS` unknowns skips the redundancy check and the check a short way off the
/// pose (`Nearby`), which the smaller group the members leave behind gets. The solve that keeps
/// them may fail where the other solves (it is the larger problem for LM). A failed solve names
/// the same conflicts and turned-over constraints.
#[cfg(test)]
fn assert_same_as_whole(sk: &Sketch, hold: &Hold, with: &SolveReport, whole: &Sketch, without: &SolveReport) {
    if with.ok() && !without.ok() || without.oversized.is_some() {
        return;
    }
    let names = |r: &SolveReport| {
        let mut failing = r.failing.clone();
        failing.sort_unstable();
        let mut folded = r.folded.clone();
        folded.sort_unstable();
        (r.status, failing, folded)
    };
    assert_eq!(names(with), names(without), "leaving group members out changed the solve's outcome");
    if !without.ok() {
        return;
    }
    assert_eq!(with.dof, without.dof, "leaving group members out changed the freedoms");
    if !kept_in_skips_checks(sk, hold) {
        assert_eq!(
            (&with.point_determined, &with.curve_determined, &with.redundant),
            (&without.point_determined, &without.curve_determined, &without.redundant),
            "leaving group members out changed the analysis"
        );
    }
    if with.ok() && with.dof == 0 && !with.point_determined.is_empty() {
        for (a, b) in sk.points.iter().zip(&whole.points) {
            assert!(a.pos.dist(b.pos) < 1e-7, "left out {:?}, kept {:?}", a.pos, b.pos);
        }
    }
}

/// Whether the solve that keeps every group member in reads a component too large for the
/// redundancy check and `Nearby` (more than `MAX_REDUNDANCY_VARS` unknowns).
#[cfg(test)]
pub(crate) fn kept_in_skips_checks(sk: &Sketch, hold: &Hold) -> bool {
    let lay = layout(sk, hold);
    let (blocks, _) = build_blocks(sk, &lay, &points_on_curves(sk));
    let mut parent: Vec<usize> = (0..lay.n).collect();
    for (_, vars) in &blocks {
        if let Some(&first) = vars.first() {
            for &v in vars.iter().skip(1) {
                union(&mut parent, first, v);
            }
        }
    }
    let mut size = vec![0_usize; lay.n];
    for v in 0..lay.n {
        let r = find(&mut parent, v);
        if let Some(s) = size.get_mut(r) {
            *s += 1;
        }
    }
    size.iter().any(|s| *s > redundancy::MAX_REDUNDANCY_VARS)
}

/// The outcome the constructive seed must not change (see `solve_from`).
#[cfg(test)]
fn assert_same_outcome(with: &SolveReport, without: &SolveReport) {
    if with.ok() && !without.ok() {
        return;
    }
    assert_eq!(
        (with.status, with.dof, &with.point_determined, &with.curve_determined),
        (without.status, without.dof, &without.point_determined, &without.curve_determined),
        "the constructive seed changed the solve's outcome"
    );
    // Turned-over orientations depend on where the iteration went; only conflicts count.
    let conflicts = |r: &SolveReport| r.failing.iter().filter(|c| !r.folded.contains(c)).cloned().collect::<Vec<_>>();
    if with.ok() {
        assert_eq!(conflicts(with), conflicts(without));
    } else {
        assert!(conflicts(with).iter().all(|c| without.failing.contains(c)), "seeded {with:?}, unseeded {without:?}");
    }
}

/// Write a point's position into its two variables starting at `v`.
/// An arc's ends follow its centre: when the seed moved the centre and did not construct an end,
/// that end starts carried by the centre's displacement (the arc translates, keeping its radius).
/// Left behind, the ends of an arc whose centre is put on the origin are turned by LM instead of
/// following it (reference test 20-slot-constrained). A point held on a circle or an arc
/// follows its centre the same way.
fn carry_with_seeded(
    x: &mut [f64],
    x0: &[f64],
    constructed: &[bool],
    blocks: &[(Block, Vec<usize>)],
    lay: &Layout,
    sk: &Sketch,
    on_curve: &[(usize, usize)],
) {
    let var = |p: usize| lay.pvar.get(p).copied().flatten();
    let built = |v: usize| constructed.get(v).copied().unwrap_or(false);
    // How far the seed moved the centre `c`, when it constructed it and moved it at all.
    let moved = |c: usize| {
        let vc = var(c).filter(|v| built(*v))?;
        let (now, was) = (x.get(vc..vc + 2)?, x0.get(vc..vc + 2)?);
        let d = Vec2::new(now[0] - was[0], now[1] - was[1]);
        (d.x != 0.0 || d.y != 0.0).then_some(d)
    };
    let mut carried: Vec<(usize, Vec2)> = Vec::new();
    for (block, _) in blocks {
        let Block::Arc { c, a, b } = *block else { continue };
        let Some(d) = moved(c) else { continue };
        carried.extend([a, b].into_iter().filter_map(var).filter(|v| !built(*v)).map(|v| (v, d)));
    }
    // So does a point held on a circle or an arc: left behind, the points of a polygon on a
    // circle whose centre the seed moved further than the radius are pulled into one by LM, the
    // polygon's sides squeezed to points (#19301).
    for &(p, curve) in on_curve {
        let (Some(CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. }), Some(v)) = (sk.curves.get(curve).map(|k| &k.kind), var(p)) else {
            continue;
        };
        let Some(d) = moved(*c) else { continue };
        if !built(v) && !carried.iter().any(|(w, _)| *w == v) {
            carried.push((v, d));
        }
    }
    for (v, d) in carried {
        if let Some([px, py]) = x.get_mut(v..v + 2) {
            *px += d.x;
            *py += d.y;
        }
    }
}

fn set_point(x: &mut [f64], v: usize, at: Vec2) {
    if let Some([sx, sy]) = x.get_mut(v..v.saturating_add(2)) {
        *sx = at.x;
        *sy = at.y;
    }
}

/// Exactly opposite directions sit on the wrapped angle's derivative discontinuity: nudge one
/// free endpoint of each such line into a continuous branch before Newton iterations.
fn nudge_line_angles(sk: &Sketch, lay: &Layout, x: &mut [f64]) {
    for constraint in &sk.constraints {
        if constraint.driven {
            continue;
        }
        let ConstraintKind::LineAngle { l, value } = constraint.kind else { continue };
        let Some(CurveKind::Line { a, b }) = sk.curves.get(l).map(|c| &c.kind) else { continue };
        let state = State { sk, lay, x };
        let (pa, pb) = (state.p(*a), state.p(*b));
        let delta = wrap_angle((pb - pa).angle() - value);
        if delta.abs() < std::f64::consts::PI - 1e-5 || !delta.is_finite() {
            continue;
        }
        let d = Vec2::from_angle((pb - pa).angle() - delta.signum() * 0.01) * pa.dist(pb);
        let (point, at) = if lay.pvar.get(*b).copied().flatten().is_some() { (*b, pa + d) } else { (*a, pb - d) };
        if let Some(index) = lay.pvar.get(point).copied().flatten() {
            set_point(x, index, at);
        }
    }
}

/// How close to its chord an arc's centre must lie for the arc to count as an exact half circle:
/// the radius of such an arc is at a turning point, where it does not change, to first order,
/// when the centre moves off the chord.
const CHORD_TOL: f64 = 1e-9;
/// The fraction of its radius an arc's centre is moved off its chord to lift that turning point:
/// big enough for the row a radius dimension adds to be clear of the rank analysis' tolerance,
/// small enough that the pose it reads is the sketch's own.
const ARC_LIFT: f64 = 1e-3;

/// An arc whose centre lies on the chord of its ends: an exact half circle.
struct ChordArc {
    /// The arc's index.
    arc: usize,
    /// The centre's point.
    centre: usize,
    /// The centre's position.
    at: Vec2,
    /// The arc's radius.
    radius: f64,
    /// The unit vector off the chord, towards the side the arc's material is not on.
    off: Vec2,
}

impl ChordArc {
    /// Whether a driving radius or diameter dimension asks the arc for a radius other than the
    /// one it measures now: the solver has to move the centre off the chord to reach it, and it
    /// has no direction to do it where the centre lies on the chord.
    fn wants_another_radius(&self, sk: &Sketch) -> bool {
        sk.constraints.iter().filter(|k| !k.driven).any(|k| {
            let want = match k.kind {
                ConstraintKind::Radius { c, value } if c == self.arc => value,
                ConstraintKind::Diameter { c, value } if c == self.arc => value / 2.0,
                _ => return false,
            };
            // A dimension's value is rounded to six decimals: a difference under a millionth of
            // the radius is the same radius, not another one.
            (want - self.radius).abs() > 1e-6 * self.radius.max(1.0)
        })
    }
}

/// The arcs whose centre lies on the chord of their ends and that a driving radius or diameter
/// sizes.
///
/// The radius of such an arc is at a turning point: it does not change, to first order, when the
/// centre moves off the chord. A radius dimension on it adds no rank there, and the solver has
/// no direction to move the centre in.
///
/// The way off the chord is towards the side the arc's material is not on, so that the arc
/// stays a cap over its chord when its radius grows.
fn chord_arcs(sk: &Sketch, lay: &Layout, x: &[f64]) -> Vec<ChordArc> {
    let state = State { sk, lay, x };
    // The arcs a driving radius or diameter sizes, in one pass over the constraints: the scan
    // runs on every solve, and a sketch may hold tens of thousands of curves and constraints.
    let mut sized: Vec<usize> = Vec::new();
    for k in sk.constraints.iter().filter(|k| !k.driven) {
        match k.kind {
            ConstraintKind::Radius { c, .. } | ConstraintKind::Diameter { c, .. } => sized.push(c),
            _ => {}
        }
    }
    sized.sort_unstable();
    sized.dedup();
    let mut out = Vec::new();
    for (arc, curve) in sk.curves.iter().enumerate() {
        if sized.binary_search(&arc).is_err() {
            continue;
        }
        let CurveKind::Arc { c, a, b } = curve.kind else { continue };
        let (centre, radius) = state.round(arc);
        let (pa, pb) = (state.p(a), state.p(b));
        let Some(chord) = (pb - pa).normalized() else { continue };
        // The centre on the chord: between its ends, and no distance from its line.
        let along = (centre - pa).dot(chord);
        if !(along > 0.0 && along < (pb - pa).len()) || (centre - pa).cross(chord).abs() > radius * CHORD_TOL {
            continue;
        }
        // The arc's material: the middle of its sweep.
        let sweep = ((pb - centre).angle() - (pa - centre).angle()).rem_euclid(std::f64::consts::TAU);
        let middle = centre + Vec2::from_angle((pa - centre).angle() + sweep / 2.0) * radius;
        let side = if chord.cross(middle - pa) >= 0.0 { -chord.perp() } else { chord.perp() };
        out.push(ChordArc { arc, centre: c, at: centre, radius, off: side });
    }
    out
}

/// The fraction of an arc's own lift that a moved centre has to leave on every chord it lies on.
///
/// The row a radius dimension adds is the chord's direction while the centre is on the chord, and
/// the arc's own row and the chord's length row span that direction: the dimension is then called
/// redundant. Off the chord the row has across the chord a component of this size, and the
/// analysis' tolerance (a millionth of the row) is clear of it.
const LIFT_MIN: f64 = 1e-2;

/// A centre that several arcs use: their lifts add up, and the centre has to leave every chord
/// they lie on.
///
/// The sum of the lifts can be parallel to one of the chords: the lifts of two arcs whose
/// normals are opposite cancel along their chords, and the centre would stay on one of them,
/// where the radius of the arc over it is at a turning point again.
struct SharedCentre {
    /// The centre's variable.
    v: usize,
    /// Where the centre is now.
    at: Vec2,
    /// The arcs that use it, in the order they were found: the unit normal of their chord and the
    /// size of their lift.
    arcs: Vec<(Vec2, f64)>,
}

impl SharedCentre {
    /// The lift of the centre: the sum of the lifts of the arcs that use it, when that sum leaves
    /// every chord they lie on; the lift that leaves them all best otherwise.
    fn lift(&self) -> Vec2 {
        // The sum of the lifts, in the order the arcs were found.
        let mut sum = Vec2::ZERO;
        for (off, m) in &self.arcs {
            sum += *off * *m;
        }
        if self.arcs.len() == 1 || leaves_all(&self.arcs, sum) {
            return sum;
        }
        // The lift of one of the arcs, the first one winning a tie: the lifts of two arcs whose
        // chords are the same line cancel each other, and the first one is kept then, so that the
        // centre still leaves that line.
        let mut best = Vec2::ZERO;
        let mut best_dist = -1.0_f64;
        for (off, m) in &self.arcs {
            let d = *off * *m;
            let dist = leaves(&self.arcs, d);
            if dist > best_dist {
                best = d;
                best_dist = dist;
            }
        }
        if best_dist >= LIFT_MIN {
            return best;
        }
        // No single lift leaves every chord: the direction that leaves them all best, at the size
        // of the largest lift.
        let u = best_direction(&self.arcs);
        u * self.arcs.iter().map(|(_, m)| *m).fold(0.0_f64, f64::max)
    }
}

/// How far a candidate leaves every chord of a centre, relative to the lift the arc over that
/// chord makes on its own: the smallest of the distances. Zero when the centre stays on one of
/// the chords.
fn leaves(arcs: &[(Vec2, f64)], d: Vec2) -> f64 {
    arcs.iter().map(|(off, m)| d.dot(*off).abs() / m.max(f64::MIN_POSITIVE)).fold(f64::INFINITY, f64::min)
}

/// Whether the candidate leaves every chord of the centre by at least [`LIFT_MIN`] of the lift the
/// arc over that chord makes on its own.
fn leaves_all(arcs: &[(Vec2, f64)], d: Vec2) -> bool {
    leaves(arcs, d) >= LIFT_MIN
}

/// The direction that leaves every chord of a centre as far as possible: the unit vector that
/// maximises the smallest of its distances to the chords, relative to the lift each of them
/// would make on its own.
///
/// That maximum is where two of those distances are equal (the direction is perpendicular to the
/// sum or to the difference of their normals) or where one of them is at its largest (the
/// direction is that normal).
fn best_direction(arcs: &[(Vec2, f64)]) -> Vec2 {
    let mut best = Vec2::ZERO;
    let mut best_dist = -1.0_f64;
    let mut consider = |u: Vec2| {
        let Some(u) = u.normalized() else { return };
        let dist = leaves(arcs, u);
        if dist > best_dist {
            best = u;
            best_dist = dist;
        }
    };
    // The normal of a chord, where its own distance is at its largest.
    for (off, _) in arcs {
        consider(*off);
    }
    // Where two of the distances are equal.
    for (i, (off, m)) in arcs.iter().enumerate() {
        let a = *off / *m;
        for (other, other_m) in &arcs[i + 1..] {
            let b = *other / *other_m;
            consider((a - b).perp());
            consider((a + b).perp());
        }
    }
    // The side of the first arc's material that the centre stays away from.
    if let Some((off, _)) = arcs.first()
        && best.dot(*off) < 0.0
    {
        best = -best;
    }
    best
}

/// Move the centres of the arcs a little off their chord: their radius is at a turning point
/// there, and a radius dimension on them has no direction to work with.
///
/// The arcs that share a centre lift it together: the lift of a centre is the sum of the lifts
/// of the arcs that use it, so that it leaves every chord it lies on. The sum can be parallel to
/// one of the chords, and the centre would stay on it, where the radius of the arc over it is at
/// a turning point again; the lift that leaves every chord best is used then.
fn lift_arc_centres(lay: &Layout, x: &mut [f64], arcs: &[ChordArc]) {
    // The centres that share a lift, in the order they were found, and the index of each of them
    // in that vector: the lookup is a map, so the scan stays linear in the number of arcs.
    let mut lifts: Vec<SharedCentre> = Vec::new();
    let mut index: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for a in arcs {
        let Some(v) = lay.pvar.get(a.centre).copied().flatten() else { continue };
        let m = a.radius * ARC_LIFT;
        match index.get(&v) {
            Some(&i) => lifts[i].arcs.push((a.off, m)),
            None => {
                index.insert(v, lifts.len());
                lifts.push(SharedCentre { v, at: a.at, arcs: vec![(a.off, m)] });
            }
        }
    }
    for c in lifts {
        set_point(x, c.v, c.at + c.lift());
    }
}

/// The pose a little off the sketch's own, where the arcs that lie on their chord have their
/// centres off them: `None` when the sketch has no such arc.
///
/// The radius of an arc that lies on its chord is at a turning point, so a dimension on it adds
/// no rank there. The pose is the one the analysis reads; the geometry the sketch keeps is the
/// one the solve left.
fn lifted_pose(sk: &Sketch, lay: &Layout, x: &[f64]) -> Option<Vec<f64>> {
    let arcs = chord_arcs(sk, lay, x);
    if arcs.is_empty() {
        return None;
    }
    let mut y = x.to_vec();
    lift_arc_centres(lay, &mut y, &arcs);
    Some(y)
}

/// The pose the solver starts from for the arcs a dimension asks for another radius: the centre
/// of an arc that lies on its chord has no direction to move off it (the radius is at a turning
/// point there), so it is moved a little off the chord before the iteration.
fn nudge_arc_centres(sk: &Sketch, lay: &Layout, x: &mut [f64]) {
    let arcs: Vec<ChordArc> = chord_arcs(sk, lay, x).into_iter().filter(|a| a.wants_another_radius(sk)).collect();
    if arcs.is_empty() {
        return;
    }
    lift_arc_centres(lay, x, &arcs);
}

/// Continuation steps an edit in sixty-fourths of it: the smallest sub-step is one of them.
const SUBSTEPS: usize = 64;
/// The dense LM work one value edit may spend over all its solves (#17905).
const EDIT_WORK: usize = if 256_000_000_000u64 > usize::MAX as u64 { usize::MAX } else { 256_000_000_000u64 as usize };
/// [`EDIT_WORK`], or a test's override of it.
fn edit_work() -> usize {
    #[cfg(test)]
    if let Some(w) = edit_work_override::get() {
        return w;
    }
    EDIT_WORK
}
/// LM iterations one continuation may spend over all its sub-steps (taken and halved).
const CONTINUATION_ITERS: usize = 4 * MAX_ITERS;
/// Those the walk that follows the lines may spend.
const FOLLOW_ITERS: usize = 12 * MAX_ITERS;

/// The walk that follows the lines steps down to this many parts of an edit.
const FOLLOW_STEPS: usize = 1024;
/// Triangles of distance dimensions whose turn one component's fold check reads.
const MAX_TRIPLES: usize = 1024;
/// Neighbour visits while finding those triangles.
const MAX_TRIPLE_WORK: usize = 100_000;

/// An orientation the constraints leave open, which an edit of their values must keep: the
/// mirror image is "the other solution" (Owen 1991 §5: whether three dimensioned points occur
/// clockwise or counter-clockwise; an unsigned offset's side).
#[derive(Clone, Copy, Debug)]
enum Orient {
    /// The turn of three points pairwise joined by distances (coincident corners merged).
    Turn([usize; 3]),
    /// Which side of `p` the point `q` is along x (`DistanceX` of the given size).
    SideX(usize, usize, f64),
    /// The same along y (`DistanceY`).
    SideY(usize, usize, f64),
    /// Which side of line `l` the point `p` is on (`PointLineDistance`, `LinearDiameter`, a
    /// circle's centre for `LineCircleDistance`).
    OfLine(usize, usize, f64),
    /// Which of two nested circles or arcs encloses the other.
    RadiusOrder(usize, usize),
    /// Which way along line `l` the point `q` is from `p`: a `Distance` between two points that
    /// both lie on `l` (its ends, points on it, or points coincident with either; one of them may
    /// lie on it by what else holds it).
    Along(usize, usize, usize, f64),
    /// Which way line `a` points along line `b` (`Parallel`), or across it (`Perpendicular`,
    /// `true`): either line turned end for end holds the constraint as well (a line from a
    /// circle's centre to it reaches either end of a diameter). Only the solve after a link move
    /// keeps it ([`flips_from_stored`]), not a value edit, and a turned sense only asks for the
    /// walk: one the walk cannot keep either is not reported ([`side_flips_from_stored`]).
    Sense(usize, usize, bool),
}

/// An orientation's signed offset in a state (a corner's distance from the opposite side, an
/// offset along its axis or from its line), the size it is measured against and how far the
/// coordinates are from the origin.
fn offset(s: &State, o: Orient) -> Option<(f64, f64, f64)> {
    let coords = |ps: &[Vec2]| ps.iter().fold(0.0_f64, |m, p| m.max(crate::loci::mag(*p)));
    Some(match o {
        Orient::Turn([a, b, c]) => {
            let (pa, pb, pc) = (s.p(a), s.p(b), s.p(c));
            let size = pa.dist(pb).max(pa.dist(pc)).max(pb.dist(pc));
            ((pb - pa).normalized()?.cross(pc - pa), size, coords(&[pa, pb, pc]))
        }
        Orient::SideX(p, q, size) => {
            let (pp, pq) = (s.p(p), s.p(q));
            (pq.x - pp.x, size, coords(&[pp, pq]))
        }
        Orient::SideY(p, q, size) => {
            let (pp, pq) = (s.p(p), s.p(q));
            (pq.y - pp.y, size, coords(&[pp, pq]))
        }
        Orient::OfLine(p, l, size) => {
            let (a, b) = s.line(l);
            let pp = s.p(p);
            ((b - a).normalized()?.cross(pp - a), size, coords(&[pp, a, b]))
        }
        Orient::RadiusOrder(a, b) => {
            let (ca, ra) = s.round(a);
            let (cb, rb) = s.round(b);
            // Even a thin wall has an inside and an outside. Use the radius difference as
            // its size; rounding still accounts for the radii and the arc coordinates.
            (ra - rb, (ra - rb).abs(), ra.max(rb).max(coords(&[ca, cb])))
        }
        Orient::Along(p, q, l, size) => {
            let (a, b) = s.line(l);
            let (pp, pq) = (s.p(p), s.p(q));
            ((b - a).normalized()?.dot(pq - pp), size, coords(&[pp, pq, a, b]))
        }
        // The cosine (sine) of the angle between the lines, scaled to the shorter one: as the
        // other offsets, it is no reference below `loci::side`'s tolerance, a line shorter than
        // about 1e-9 mm (plus the rounding of its coordinates).
        Orient::Sense(a, b, square) => {
            let ((a0, a1), (b0, b1)) = (s.line(a), s.line(b));
            let (da, db) = (a1 - a0, b1 - b0);
            let (ua, ub) = (da.normalized()?, db.normalized()?);
            let size = da.len().min(db.len());
            ((if square { ua.cross(ub) } else { ua.dot(ub) }) * size, size, coords(&[a0, a1, b0, b1]))
        }
    })
}

/// The sign of an orientation in a state; `None` when too close to zero to tell. It is the
/// constructive seed's side test (`loci::side`, the rounding of the coordinates and a tiny
/// share of the size), so the seed and the fold check agree on which way a triangle turns.
/// Belongs in `loci` beside `side` (moved there once the lines-and-rounds work is merged).
fn orientation(s: &State, o: Orient) -> Option<f64> {
    offset(s, o).and_then(|(delta, size, coords)| crate::loci::side(delta, size, coords))
}

/// A reference orientation must be clear: an offset of at least this share of its size (for a
/// triangle, a height of 1/1000 of its longest side, about 0.06°). Nearer degenerate, solver
/// noise decides the sign, and no edit is refused for turning it over.
const ORIENTED: f64 = 1e-3;

/// A given line whose direction has come this close to the opposite one (one plus the cosine of
/// its turn, about 2.6°) was turned end for end by its source: the senses of lines held parallel
/// or square to it are no reference. Turned less, it is a rotation the walk follows.
const END_FOR_END: f64 = 1e-3;

/// The orientation of the stored state that an edit must keep: its sign where it is clear
/// (see [`ORIENTED`]), else `None`.
fn reference_orientation(s: &State, o: Orient) -> Option<f64> {
    offset(s, o).filter(|(delta, size, _)| delta.abs() > ORIENTED * size).and_then(|(delta, size, coords)| crate::loci::side(delta, size, coords))
}

/// A driving value `t` of the way from `old` to `new`: angles of a line or between two lines
/// turn the short way round.
fn value_at(kind: &ConstraintKind, old: f64, new: f64, t: f64) -> f64 {
    if t >= 1.0 {
        return new;
    }
    match kind {
        ConstraintKind::LineAngle { .. } | ConstraintKind::Angle { .. } => old + wrap_angle(new - old) * t,
        _ => old + (new - old) * t,
    }
}

/// Whether a value can be stepped from `old` to `new`: not a signed arc sweep that changes
/// sign (the arc's end points swap; there is no path of arcs between the two).
fn steppable(kind: &ConstraintKind, old: f64, new: f64) -> bool {
    !(matches!(kind, ConstraintKind::ArcSweep { .. }) && old * new <= 0.0)
}

/// The line an orientation's sign is measured along.
fn base_line(o: Orient) -> Option<usize> {
    match o {
        Orient::OfLine(_, l, _) | Orient::Along(_, _, l, _) => Some(l),
        _ => None,
    }
}

/// The two-way choices main records no side for: which way along its line a point lies from the
/// centre it has a distance to (a line's end or a point at an offset from the line, on a circle
/// or at a distance from a point), and the turn of a point at two distances from two points that
/// have no distance between them. They count only in the walk that follows the lines and in
/// the decision to ask for it: a change of one never refuses an edit by itself. A line of a given
/// length held level or plumb adds the way it runs along x or y, so a line that passes through zero
/// length in a small step is seen to turn.
fn soft_sides(s: &State, sub: &[(Block, Vec<usize>)]) -> Vec<(Orient, Vec<usize>)> {
    const CAP: usize = 256;
    // The looks the lists may take over all their scans, whatever is recorded.
    const LOOKS: usize = 8 * CAP;
    let mut on: Vec<(usize, usize, f64)> = Vec::new();
    let mut dists: Vec<(usize, usize, f64)> = Vec::new();
    let mut offsets: Vec<(usize, usize)> = Vec::new();
    let mut edges: Vec<(usize, usize)> = Vec::new();
    // The ends of a line of a given length, the way along x or y it runs when it is held level or
    // plumb (the end it runs to is on one side of the other).
    let (mut level, mut plumb): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
    let mut lengths: Vec<(usize, usize, usize, f64)> = Vec::new();
    // Points held on a level or a plumb line through another: where a round meets such a line
    // there are two places, one each side of the round's centre along the line.
    let (mut on_level, mut on_plumb): (std::collections::BTreeSet<usize>, std::collections::BTreeSet<usize>) = Default::default();
    for (b, _) in sub {
        let (Block::User(_, kind) | Block::TangentAt(_, kind, _)) = b else { continue };
        match **kind {
            ConstraintKind::HorizontalPoints { p, q } | ConstraintKind::DistanceY { p, q, .. } => {
                on_level.extend([p, q]);
            }
            ConstraintKind::VerticalPoints { p, q } | ConstraintKind::DistanceX { p, q, .. } => {
                on_plumb.extend([p, q]);
            }
            ConstraintKind::Horizontal { l } => level.push(l),
            ConstraintKind::Vertical { l } => plumb.push(l),
            ConstraintKind::PointOnCurve { p, c } => {
                match s.sk.curves.get(c).map(|x| &x.kind) {
                    Some(CurveKind::Circle { c: centre, .. } | CurveKind::Arc { c: centre, .. }) => on.push((p, *centre, s.round(c).1)),
                    // A point on a line is an offset of none: its place along the line is a choice too.
                    Some(CurveKind::Line { .. }) => offsets.push((p, c)),
                    _ => {}
                }
            }
            ConstraintKind::Distance { p, q, value } => {
                dists.push((p, q, value));
                dists.push((q, p, value));
                edges.push((p, q));
            }
            ConstraintKind::Length { l, value } => {
                if let Some(CurveKind::Line { a, b }) = s.sk.curves.get(l).map(|x| &x.kind) {
                    edges.push((*a, *b));
                    lengths.push((l, *a, *b, value));
                }
            }
            ConstraintKind::PointLineDistance { p, l, .. } => offsets.push((p, l)),
            _ => {}
        }
    }
    // Looked up by point (and offsets by line), and left as soon as the list is full: the scan is
    // bounded by what it may record, not by the pairs the constraints make.
    // Each pair of points once: the same two points given a pile of dimensions make one pair, not
    // a pile of them.
    let mut on_at: std::collections::BTreeMap<usize, Vec<(usize, f64)>> = std::collections::BTreeMap::new();
    let mut once = std::collections::BTreeSet::new();
    for &(p, centre, r) in &on {
        if once.insert((p, centre)) {
            on_at.entry(p).or_default().push((centre, r));
        }
    }
    let mut dists_at: std::collections::BTreeMap<usize, Vec<(usize, f64)>> = std::collections::BTreeMap::new();
    let mut once = std::collections::BTreeSet::new();
    for &(p, other, v) in &dists {
        if once.insert((p, other)) {
            dists_at.entry(p).or_default().push((other, v));
        }
    }
    // Pairs of conditions looked at, over all the scans below: a list that is cut short here
    // records fewer sides, so fewer points are followed, and a point not followed keeps today's
    // result (what is not recorded is never relied on).
    let mut looks = 0usize;
    let mut offsets_on: std::collections::BTreeMap<usize, Vec<usize>> = std::collections::BTreeMap::new();
    for &(p, l) in &offsets {
        offsets_on.entry(l).or_default().push(p);
    }
    let mut out: Vec<(Orient, Vec<usize>)> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    'lines: for (l, c) in s.sk.curves.iter().enumerate() {
        let CurveKind::Line { a, b } = c.kind else { continue };
        let points = [a, b].into_iter().chain(offsets_on.get(&l).into_iter().flatten().copied());
        for p in points {
            // A line's own end has no way along its line from the line's other end; a point off it
            // has one from either end.
            let own = p == a || p == b;
            let centres = on_at.get(&p).into_iter().flatten().filter(|(centre, _)| !own || (*centre != a && *centre != b));
            let others = dists_at.get(&p).into_iter().flatten().filter(|(other, _)| !own || (*other != a && *other != b));
            for &(centre, size) in centres.chain(others) {
                #[cfg(test)]
                follow_override::note_scan();
                looks += 1;
                if out.len() >= CAP || looks > LOOKS {
                    break 'lines;
                }
                if seen.insert((centre, p, l)) {
                    out.push((Orient::Along(centre, p, l, size), Vec::new()));
                }
            }
        }
    }
    for &(l, a, b, value) in &lengths {
        if out.len() >= CAP {
            break;
        }
        if level.contains(&l) {
            out.push((Orient::SideX(a, b, value), Vec::new()));
        } else if plumb.contains(&l) {
            out.push((Orient::SideY(a, b, value), Vec::new()));
        }
    }
    // A round met by a level line: which side of its centre along x; by a plumb one, along y.
    let mut met = std::collections::BTreeSet::new();
    'met: for &(p, centre, size) in on.iter().chain(&dists) {
        for (set, plumb) in [(&on_level, false), (&on_plumb, true)] {
            if set.contains(&p) && centre != p && met.insert((centre, p, plumb)) {
                if out.len() >= CAP {
                    break 'met;
                }
                out.push((if plumb { Orient::SideY(centre, p, size) } else { Orient::SideX(centre, p, size) }, Vec::new()));
            }
        }
    }
    // A point at two distances from two points that have none between them.
    let edges: std::collections::BTreeSet<(usize, usize)> = edges.iter().flat_map(|&(x, y)| [(x, y), (y, x)]).collect();
    'turns: for (p, centres) in &dists_at {
        for (i, &(a, _)) in centres.iter().enumerate() {
            for &(b, _) in centres.iter().skip(i + 1) {
                #[cfg(test)]
                follow_override::note_scan();
                looks += 1;
                if out.len() >= CAP || looks > LOOKS {
                    break 'turns;
                }
                if a != b && !edges.contains(&(a, b)) {
                    out.push((Orient::Turn([a, b, *p]), Vec::new()));
                }
            }
        }
    }
    out
}

/// Signs with those of the lines in `turned` the other way.
fn carried(signs: &[Option<f64>], turned: &[bool]) -> Vec<Option<f64>> {
    signs.iter().zip(turned).map(|(s, t)| if *t { s.map(|s| -s) } else { *s }).collect()
}

fn turned_lines(from: &[Option<Vec2>], to: &[Option<Vec2>]) -> Vec<bool> {
    from.iter().zip(to).map(|(a, b)| a.zip(*b).is_some_and(|(a, b)| a.dot(b) < -0.5)).collect()
}

/// One component's driving values changed by an edit, and the orientations of the stored
/// state.
struct ValueEdit {
    /// Block index, constraint index, the constraint (with its new value) and its old value.
    changed: Vec<(usize, usize, ConstraintKind, f64)>,
    /// Orientations with the constraints that set them and their sign in the stored state.
    orients: Vec<(Orient, Vec<usize>, Option<f64>)>,
    /// How many of `orients` an edit must keep; those after it only ask for the walk: which of
    /// the two crossings of a line with a round the line's end is on.
    hard: usize,
    /// Per orientation: the walk took its line through zero length (or turned it between two
    /// of its steps), whatever its first and last directions are. Filled by `continue_values`.
    passed: Vec<bool>,
}

impl ValueEdit {
    /// The values of `sub` changed against `old` (per constraint), `before` being the stored
    /// state; `None` when nothing changed.
    fn of(before: &State, sub: &[(Block, Vec<usize>)], old: &[Option<f64>]) -> Option<Self> {
        let changed: Vec<_> = sub
            .iter()
            .enumerate()
            .filter_map(|(k, (b, _))| {
                let Block::User(ci, kind) = b else { return None };
                let (o, n) = (old.get(*ci).copied().flatten()?, kind.value()?);
                (o.is_finite() && n.is_finite() && o != n).then(|| (k, *ci, (*kind).clone(), o))
            })
            .collect();
        if changed.is_empty() {
            return None;
        }
        let mut all = orients(before, sub);
        let hard = all.len();
        all.extend(soft_sides(before, sub));
        let orients: Vec<_> = all.into_iter().map(|(o, cs)| (o, cs, reference_orientation(before, o))).collect();
        let passed = vec![false; orients.len()];
        Some(ValueEdit { changed, orients, hard, passed })
    }

    /// The stored state is solved for the old values: there is a solved state to continue
    /// from and orientations to keep (a sketch stored unsolved has neither).
    fn starts_solved(&self, before: &State, sub: &[(Block, Vec<usize>)]) -> bool {
        let olds = self.kinds_at(0);
        let mut blocks: Vec<(Block, Vec<usize>)> = sub.iter().map(|(b, v)| (copy_block(b), v.clone())).collect();
        self.point_at(&mut blocks, &olds);
        max_abs(&system(before.sk, before.lay, &blocks, &mut before.x.to_vec(), false).0) < ACCEPT
    }

    /// The values can be stepped (see [`steppable`]).
    fn continuable(&self) -> bool {
        self.changed.iter().all(|(_, _, k, o)| k.value().is_some_and(|n| steppable(k, *o, n)))
    }

    /// The changed constraints `j` sixty-fourths of the way from their old values to the new.
    fn kinds_at(&self, j: usize) -> Vec<ConstraintKind> {
        self.kinds_frac(j as f64 / SUBSTEPS as f64)
    }

    fn kinds_frac(&self, t: f64) -> Vec<ConstraintKind> {
        self.changed
            .iter()
            .map(|(_, _, kind, o)| {
                let mut k = kind.clone();
                if let Some(n) = kind.value() {
                    k.set_value(value_at(kind, *o, n, t));
                }
                k
            })
            .collect()
    }

    /// Point the changed constraints' blocks at `kinds` (as [`ValueEdit::kinds_at`] gives them).
    fn point_at<'a>(&self, blocks: &mut [(Block<'a>, Vec<usize>)], kinds: &'a [ConstraintKind]) {
        for ((k, ci, ..), kind) in self.changed.iter().zip(kinds) {
            if let Some(slot) = blocks.get_mut(*k) {
                slot.0 = Block::User(*ci, kind);
            }
        }
    }

    /// The constraints setting an orientation of the stored state that `now` turns the other way.
    fn flipped<'a>(&'a self, now: &'a State) -> impl Iterator<Item = &'a usize> + 'a {
        self.orients
            .iter()
            .take(self.hard)
            .filter(|(o, _, before)| before.zip(orientation(now, *o)).is_some_and(|(b, n)| b != n))
            .flat_map(|(_, cs, _)| cs)
    }

    /// The direction each orientation's line has in `now` (`None`: no line, or no length).
    fn dirs(&self, now: &State) -> Vec<Option<Vec2>> {
        self.orients
            .iter()
            .map(|(o, ..)| {
                base_line(*o).and_then(|l| {
                    let (a, b) = now.line(l);
                    (b - a).normalized()
                })
            })
            .collect()
    }

    fn lens(&self, now: &State) -> Vec<f64> {
        self.orients
            .iter()
            .map(|(o, ..)| {
                base_line(*o).map_or(f64::INFINITY, |l| {
                    let (a, b) = now.line(l);
                    a.dist(b)
                })
            })
            .collect()
    }

    /// How near each line passes to zero length between two states: the least length of the
    /// vector from its start to its end on the straight way from one to the other.
    fn misses(&self, from: &State, to: &State) -> Vec<f64> {
        let along = |now: &State, l: usize| {
            let (a, b) = now.line(l);
            b - a
        };
        self.orients
            .iter()
            .map(|(o, ..)| {
                base_line(*o).map_or(0.0, |l| {
                    let (u, w) = (along(from, l), along(to, l));
                    let d = w - u;
                    let t = if d.len2() > 0.0 { (-u.dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
                    (u + d * t).dist(Vec2::ZERO)
                })
            })
            .collect()
    }

    fn signs(&self) -> Vec<Option<f64>> {
        self.orients.iter().map(|(_, _, s)| *s).collect()
    }

    /// The distinct lines the orientations are measured along.
    fn lines(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self.orients.iter().filter_map(|(o, ..)| base_line(*o)).collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    fn has_lines(&self) -> bool {
        self.orients.iter().any(|(o, ..)| base_line(*o).is_some())
    }

    fn keeps_signs(&self, signs: &[Option<f64>], now: &State) -> bool {
        self.orients.iter().zip(signs).all(|((o, ..), s)| s.zip(orientation(now, *o)).is_none_or(|(b, n)| b == n))
    }

    /// The signed lengths whose sign differs in `now`: for each orientation, whether its line
    /// turned round since `dirs`, or (those that only ask for the walk) its crossing changed;
    /// and the signs to keep from there on. `None` when a side that must hold does not.
    #[allow(clippy::type_complexity)]
    fn since(&self, signs: &[Option<f64>], dirs: &[Option<Vec2>], now: &State) -> Option<(Vec<bool>, Vec<bool>, Vec<Option<f64>>)> {
        let turned = turned_lines(dirs, &self.dirs(now));
        let mut signs = carried(signs, &turned);
        let mut crossed = vec![false; signs.len()];
        for (i, ((o, ..), s)) in self.orients.iter().zip(signs.iter_mut()).enumerate() {
            if s.zip(orientation(now, *o)).is_none_or(|(b, n)| b == n) {
                continue;
            }
            if i < self.hard {
                return None;
            }
            *s = s.map(|s| -s);
            if let Some(c) = crossed.get_mut(i) {
                *c = true;
            }
        }
        Some((turned, crossed, signs))
    }

    /// How far each crossing is from where its line would only touch the round.
    fn halves(&self, now: &State) -> Vec<f64> {
        self.orients
            .iter()
            .enumerate()
            .map(|(i, (o, ..))| if i < self.hard { 0.0 } else { offset(now, *o).map_or(0.0, |(delta, ..)| delta.abs()) })
            .collect()
    }

    /// Solved, keeping every orientation of the stored state.
    fn holds(&self, residual: f64, now: &State) -> bool {
        residual < ACCEPT && self.flipped(now).next().is_none()
    }
}

/// The orientations the driving constraints of `sub` leave open: triangles of distances and
/// line lengths (coincident points count as one, the corners of a triangle of lines), and the
/// sides of unsigned offsets. Each with the constraints that set it; capped.
fn orients(s: &State, sub: &[(Block, Vec<usize>)]) -> Vec<(Orient, Vec<usize>)> {
    use std::collections::{BTreeMap, BTreeSet};
    let free = |p: usize| s.lay.pvar.get(p).copied().flatten().is_some();
    let line = |l: usize| match s.sk.curves.get(l).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Some((*a, *b)),
        _ => None,
    };
    let mut out = Vec::new();
    let mut joins = Vec::new();
    let mut edges = Vec::new();
    let mut spans: Vec<(usize, usize, f64, usize)> = Vec::new();
    for (b, _) in sub {
        // A tangency at a point the two curves share (or a line's end held on the round) is a
        // block of its own; its round keeps its side of the line all the same.
        let (Block::User(ci, kind) | Block::TangentAt(ci, kind, _)) = b else { continue };
        match **kind {
            ConstraintKind::Coincident { p, q } => joins.push((p, q)),
            ConstraintKind::Distance { p, q, value } => {
                edges.push((p, q, *ci));
                spans.push((p, q, value, *ci));
            }
            ConstraintKind::Length { l, .. } => edges.extend(line(l).map(|(p, q)| (p, q, *ci))),
            ConstraintKind::DistanceX { p, q, value } if free(p) || free(q) => out.push((Orient::SideX(p, q, value), vec![*ci])),
            ConstraintKind::DistanceY { p, q, value } if free(p) || free(q) => out.push((Orient::SideY(p, q, value), vec![*ci])),
            ConstraintKind::PointLineDistance { p, l, value } => out.push((Orient::OfLine(p, l, value), vec![*ci])),
            ConstraintKind::LinearDiameter { p, l, value } => out.push((Orient::OfLine(p, l, value / 2.0), vec![*ci])),
            // The unsigned gap has two solutions: a large diameter edit can otherwise
            // exchange the inner and outer circle and turn an extruded tube into a disc.
            ConstraintKind::CircleCircleDistance { a, b, circles: TwoCircles::Nested, .. } => {
                out.push((Orient::RadiusOrder(a, b), vec![*ci]));
            }
            // Measured along x or y, the circles keep their sides along it, as the points of a
            // horizontal or vertical distance do.
            ConstraintKind::CircleCircleDistance { a, b, value, circles, axis } if !axis.is_aligned() => {
                let centre = |c: usize| match s.sk.curves.get(c).map(|x| &x.kind) {
                    Some(CurveKind::Circle { c: centre, .. } | CurveKind::Arc { c: centre, .. }) => Some(*centre),
                    _ => None,
                };
                if let (Some(p), Some(q)) = (centre(a), centre(b))
                    && (free(p) || free(q))
                {
                    let apart = circles.centres_apart(value, s.round(a).1, s.round(b).1);
                    let side = if axis == LinearAxis::Horizontal { Orient::SideX(p, q, apart) } else { Orient::SideY(p, q, apart) };
                    out.push((side, vec![*ci]));
                }
            }
            // Measured along x or y, the point keeps its side of the circle's centre too.
            ConstraintKind::PointCircleDistance { p, c, value, inside, far, axis } if !axis.is_aligned() => {
                if let Some(CurveKind::Circle { c: centre, .. } | CurveKind::Arc { c: centre, .. }) = s.sk.curves.get(c).map(|x| &x.kind)
                    && (free(p) || free(*centre))
                {
                    let apart = cad_geom::sketch::apart_for_circle_edge_gap(value, s.round(c).1, inside, far);
                    let side = if axis == LinearAxis::Horizontal { Orient::SideX(*centre, p, apart) } else { Orient::SideY(*centre, p, apart) };
                    out.push((side, vec![*ci]));
                }
            }
            // The circle stays on its side of the line: the distance is unsigned.
            ConstraintKind::LineCircleDistance { l, c, value, far, .. } => {
                if let Some(CurveKind::Circle { c: centre, .. } | CurveKind::Arc { c: centre, .. }) = s.sk.curves.get(c).map(|x| &x.kind) {
                    let r = s.round(c).1;
                    out.push((Orient::OfLine(*centre, l, if far { value - r } else { value + r }), vec![*ci]));
                }
            }
            // A line tangent to a circle: the circle stays on its side (away from their ends, the
            // other tangent of that direction is a diameter away; at an end they share, the other
            // tangent from the line's far end is its mirror image).
            ConstraintKind::Tangent { a, b } => {
                let (l, c) = if s.is_line(a) { (a, b) } else { (b, a) };
                if s.is_line(l)
                    && let Some(CurveKind::Circle { c: centre, .. } | CurveKind::Arc { c: centre, .. }) = s.sk.curves.get(c).map(|x| &x.kind)
                {
                    out.push((Orient::OfLine(*centre, l, s.round(c).1), vec![*ci]));
                }
            }
            _ => {}
        }
    }
    // A distance between two points on one line leaves which way along it open: the other
    // solution is the same distance back past `p`. A point is on a line as one of its ends, as a
    // point held on it, or coincident with either, read from the whole sketch (the line may be
    // fixed, solved apart from these points).
    let ends = |l: usize| line(l).map(|(a, b)| [a, b]).unwrap_or([usize::MAX; 2]);
    let mut lines_at: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut together: Vec<(usize, usize)> = Vec::new();
    if !spans.is_empty() {
        for (l, c) in s.sk.curves.iter().enumerate() {
            if let CurveKind::Line { a, b } = c.kind {
                lines_at.entry(a).or_default().push(l);
                lines_at.entry(b).or_default().push(l);
            }
        }
        for c in &s.sk.constraints {
            match c.kind {
                ConstraintKind::PointOnCurve { p, c } if line(c).is_some() => lines_at.entry(p).or_default().push(c),
                ConstraintKind::Coincident { p, q } => together.push((p, q)),
                _ => {}
            }
        }
    }
    let lines_of = |p: usize| -> Vec<usize> {
        let joined = together.iter().filter_map(|&(x, y)| {
            if x == p {
                Some(y)
            } else if y == p {
                Some(x)
            } else {
                None
            }
        });
        std::iter::once(p).chain(joined).flat_map(|x| lines_at.get(&x).into_iter().flatten().copied()).collect()
    };
    // One of the two may lie on the line by what else holds it (the mirror image of a point on
    // it, across a line square to it): where it is now, as exactly as a solve puts it.
    let lies_on = |x: usize, l: usize| {
        let ((a, b), px) = (s.line(l), s.p(x));
        let reach = 1e-7 * crate::loci::mag(a).max(crate::loci::mag(b)).max(crate::loci::mag(px)).max(1.0);
        (b - a).normalized().is_some_and(|d| d.cross(px - a).abs() <= reach)
    };
    for &(p, q, value, ci) in &spans {
        if !(free(p) || free(q)) {
            continue;
        }
        let (lp, lq) = (lines_of(p), lines_of(q));
        let both = |l: &usize| (lp.contains(l) || lies_on(p, *l)) && (lq.contains(l) || lies_on(q, *l));
        if let Some(l) = lp.iter().chain(&lq).copied().find(|l| both(l) && !(ends(*l).contains(&p) && ends(*l).contains(&q))) {
            out.push((Orient::Along(p, q, l, value), vec![ci]));
        }
    }
    // Union-find over the points these constraints name (not the whole sketch).
    let mut local: BTreeMap<usize, usize> = BTreeMap::new();
    for (p, q) in joins.iter().copied().chain(edges.iter().map(|&(p, q, _)| (p, q))) {
        for i in [p, q] {
            let n = local.len();
            local.entry(i).or_insert(n);
        }
    }
    let mut parent: Vec<usize> = (0..local.len()).collect();
    let at = |i: usize| local.get(&i).copied().unwrap_or(0);
    for &(p, q) in &joins {
        union(&mut parent, at(p), at(q));
    }
    // Each group stands for the first of its points met; it is free when any of them is.
    let mut rep: BTreeMap<usize, usize> = BTreeMap::new();
    let mut free_groups: BTreeSet<usize> = BTreeSet::new();
    let mut adj: BTreeMap<usize, BTreeMap<usize, usize>> = BTreeMap::new();
    for &(p, q, ci) in &edges {
        let [a, b] = [p, q].map(|i| {
            let r = *rep.entry(find(&mut parent, at(i))).or_insert(i);
            if free(i) {
                free_groups.insert(r);
            }
            r
        });
        if a != b {
            adj.entry(a).or_default().entry(b).or_insert(ci);
            adj.entry(b).or_default().entry(a).or_insert(ci);
        }
    }
    let mut work = 0usize;
    let mut triangles = 0usize;
    for (&a, na) in &adj {
        for (&b, &ab) in na.range(a + 1..) {
            let Some(nb) = adj.get(&b) else { continue };
            for (&c, &ac) in na.range(b + 1..) {
                work += 1;
                if work > MAX_TRIPLE_WORK || triangles >= MAX_TRIPLES {
                    return out;
                }
                if let Some(&bc) = nb.get(&c)
                    && [a, b, c].iter().any(|p| free_groups.contains(p))
                {
                    triangles += 1;
                    out.push((Orient::Turn([a, b, c]), vec![ab, bc, ac]));
                }
            }
        }
    }
    out
}

/// The senses of the lines the driving constraints of `sub` hold parallel or square to each other
/// ([`Orient::Sense`]), each with its constraint, where `before` is the reference state and `now`
/// the solved one. A pair the solve cannot turn (both lines given: their ends fixed, linked or
/// coincident with such a point) has none, nor one whose given line has come end for end since
/// ([`END_FOR_END`]): a source walked the other way (projected points that come back swapped)
/// turns its line so, which is not a flip of the solve. Nor has a pair with a line no longer
/// than `reach` in either state (a step of the walk the links may have run it through zero
/// length in).
fn senses(before: &State, now: &State, sub: &[(Block, Vec<usize>)], reach: f64) -> Vec<(Orient, Vec<usize>)> {
    let sk = before.sk;
    let ends = |l: usize| match sk.curves.get(l).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Some([*a, *b]),
        _ => None,
    };
    let pairs: Vec<(usize, usize, bool, usize)> = sub
        .iter()
        .filter_map(|(b, _)| {
            let (Block::User(ci, kind) | Block::TangentAt(ci, kind, _)) = b else { return None };
            let (l, m, square) = match **kind {
                ConstraintKind::Parallel { a, b } => (a, b, false),
                ConstraintKind::Perpendicular { a, b } => (a, b, true),
                _ => return None,
            };
            (ends(l).is_some() && ends(m).is_some()).then_some((l, m, square, *ci))
        })
        .collect();
    if pairs.is_empty() {
        return Vec::new();
    }
    let given = given_points(sk);
    let is_given = |l: usize| ends(l).is_some_and(|e| e.iter().all(|p| given.get(*p).copied().unwrap_or(false)));
    let turned = |l: usize| {
        let ((a0, a1), (b0, b1)) = (before.line(l), now.line(l));
        (a1 - a0).normalized().zip((b1 - b0).normalized()).is_none_or(|(u, v)| u.dot(v) < END_FOR_END - 1.0)
    };
    let short = |l: usize| {
        let ((a0, a1), (b0, b1)) = (before.line(l), now.line(l));
        a0.dist(a1).min(b0.dist(b1)) <= reach
    };
    pairs
        .into_iter()
        .filter(|&(l, m, ..)| !(is_given(l) && is_given(m)) && ![l, m].into_iter().any(|x| (is_given(x) && turned(x)) || short(x)))
        .map(|(l, m, square, ci)| (Orient::Sense(l, m, square), vec![ci]))
        .collect()
}

/// Points no solve moves: fixed or linked ones, and those coincident with one.
fn given_points(sk: &Sketch) -> Vec<bool> {
    let n = sk.points.len();
    let mut parent: Vec<usize> = (0..n).collect();
    for c in &sk.constraints {
        if let ConstraintKind::Coincident { p, q } = c.kind
            && p < n
            && q < n
        {
            union(&mut parent, p, q);
        }
    }
    let mut held = vec![false; n];
    for (i, locked) in sk.locked_points().into_iter().enumerate() {
        if locked {
            let r = find(&mut parent, i);
            if let Some(h) = held.get_mut(r) {
                *h = true;
            }
        }
    }
    (0..n).map(|i| held.get(find(&mut parent, i)).copied().unwrap_or(false)).collect()
}

/// Dimension continuation: solve the component `sub` from `x` (its previous solved state) for
/// its changed values stepped from old to new, each sub-step from the previous solution. A
/// sub-step that fails or flips an orientation of the previous state is halved; the step
/// doubles again after one that holds. Gives up below one [`SUBSTEPS`]th of the edit or after
/// [`CONTINUATION_ITERS`] iterations. Returns the iterations and whether the new values were
/// reached; `x` holds the last sub-step's solution either way.
fn continue_values(
    sk: &Sketch,
    lay: &Layout,
    sub: &[(Block, Vec<usize>)],
    vars: &[usize],
    col: &[usize],
    x: &mut [f64],
    edit: &mut ValueEdit,
    budget: &mut Budget,
    follow: bool,
) -> (usize, bool) {
    let mut signs = edit.signs();
    let mut dirs = edit.dirs(&State { sk, lay, x });
    if follow {
        edit.passed.iter_mut().for_each(|p| *p = false);
    }
    let mut last: Option<(Vec<f64>, usize)> = None;
    let mut proof = 0;
    let limit = if follow { follow_iters() } else { CONTINUATION_ITERS };
    #[cfg(feature = "solver-profiling")]
    profiling::count(|c| c.continuation_runs = c.continuation_runs.saturating_add(1));
    // Every sub-step lands on a sixty-fourth: the changed constraints at each, built once.
    let steps = if follow { FOLLOW_STEPS } else { SUBSTEPS };
    let arena: Vec<Vec<ConstraintKind>> = (0..=steps).map(|j| edit.kinds_frac(j as f64 / steps as f64)).collect();
    let mut blocks: Vec<(Block, Vec<usize>)> = sub.iter().map(|(b, v)| (copy_block(b), v.clone())).collect();
    let (mut t, mut h, mut spent) = (0, steps / 2, 0);
    let lines = follow && edit.has_lines();
    let mut over = false;
    let mut trial = x.to_vec();
    let stops = budget.numeric_stops();
    while t < steps && spent < limit && proof < proof_cap() && !(stops && budget.numeric_exhausted()) {
        // The signs this step would carry on with: kept only if the step is.
        let mut carry: Option<Vec<Option<f64>>> = None;
        let next = (t + h).min(steps);
        if let Some(kinds) = arena.get(next) {
            edit.point_at(&mut blocks, kinds);
        }
        trial.copy_from_slice(x);
        let cap = MAX_ITERS.min(limit.saturating_sub(spent));
        let (its, mut residual) = if stops {
            let mut meter = Budget::new(budget.numeric_left().unwrap_or(0));
            let out = lm_run_with(sk, lay, &blocks, vars, &mut trial, col, cap, Some(&mut meter), false, true).unwrap_or((0, f64::INFINITY));
            budget.charge_numeric(if meter.exhausted() { usize::MAX } else { meter.spent() });
            out
        } else {
            lm_capped(sk, lay, &blocks, vars, &mut trial, col, cap)
        };
        spent += its.max(1);
        // Past zero length the last state is a bad start: go on along the last step instead.
        let fits = {
            let now = State { sk, lay, x: &trial };
            residual < ACCEPT && edit.keeps_signs(&signs, &now) && !turned_lines(&dirs, &edit.dirs(&now)).contains(&true)
        };
        if follow
            && !fits
            && let Some((before, at)) = &last
        {
            let share = (next - t) as f64 / (t - at) as f64;
            let ahead: Vec<f64> = x.iter().zip(before).map(|(now, then)| now + share * (now - then)).collect();
            let mut try_ahead = ahead;
            let (more, r) = lm_capped(sk, lay, &blocks, vars, &mut try_ahead, col, 100.min(limit.saturating_sub(spent)));
            spent += more.max(1);
            if r < ACCEPT || residual >= ACCEPT {
                trial = try_ahead;
                residual = r;
            }
        }
        let now = State { sk, lay, x: &trial };
        let seen = edit.dirs(&now);
        let since = edit.since(&signs, &dirs, &now).filter(|_| residual < ACCEPT);
        let plain = since.as_ref().is_some_and(|(t, c, _)| !t.contains(&true) && !c.contains(&true));
        let mut ok = if follow { plain } else { edit.holds(residual, &now) };
        // The lines this step took through zero or turned on the way: named if the step is kept.
        let mut through = vec![false; edit.orients.len()];
        if lines && ok {
            // A step on which no line turned must have reached its middle: see `reach_ok`.
            ok = reach_ok(sk, lay, sub, vars, col, edit, (x, t as f64 / steps as f64), (&trial, next as f64 / steps as f64), &signs, &mut proof);
        }
        if follow
            && !ok
            && let Some((_, _, after)) = since
        {
            // Through zero, or jumped? Halve until what changed sign is short.
            let ends = (t as f64 / steps as f64, next as f64 / steps as f64);
            let from = State { sk, lay, x };
            let first: Vec<(f64, f64)> = edit
                .lens(&from)
                .iter()
                .zip(edit.lens(&now))
                .map(|(a, b)| a + b)
                .zip(edit.halves(&from).iter().zip(edit.halves(&now)).map(|(a, b)| a + b))
                .collect();
            // The halves must find the turn themselves: a line the halves turned an odd number of
            // times is one the whole step turned, and the other way round.
            let whole = turned_lines(&dirs, &seen);
            let counts = through_zero(sk, lay, sub, vars, col, edit, (x, &signs, &dirs, ends.0), (&trial.clone(), ends.1), &first, 0, &mut proof);
            ok = counts.as_ref().is_some_and(|counts| counts.iter().zip(&whole).all(|(c, w)| (c % 2 == 1) == *w));
            for (t, c) in through.iter_mut().zip(counts.iter().flatten()) {
                *t = *c > 0;
            }
            if ok {
                carry = Some(after);
            }
        }
        // A finished line of no length is no line; a step on the way is taken beside it.
        let short = follow && ok && edit.lens(&now).iter().zip(edit.lens(&State { sk, lay, x })).any(|(l, was)| *l < TOO_SHORT && was >= TOO_SHORT);
        if short && next == steps {
            break;
        }
        if short && h == 1 && !over {
            over = true;
            h = 2;
            continue;
        }
        ok &= !short;
        if ok {
            for (p, t) in edit.passed.iter_mut().zip(&through) {
                *p |= *t;
            }
            over = false;
            if let Some(after) = carry.take() {
                signs = after;
            }
            dirs = seen.iter().zip(&dirs).map(|(n, d)| n.or(*d)).collect();
            last = Some((x.to_vec(), t));
            x.copy_from_slice(&trial);
            t = next;
            h = (2 * h).min(if follow { (steps - t).max(1) } else { SUBSTEPS });
        } else if h > 1 {
            h /= 2;
        } else {
            break;
        }
    }
    if follow && t >= steps {
        for ((_, _, s), now) in edit.orients.iter_mut().zip(signs) {
            *s = now;
        }
    }
    #[cfg(test)]
    if follow {
        follow_override::note_proof(proof);
    }
    (spent + proof, t >= steps)
}

/// The reach test: whether the lines go from their vectors at `from` to those at `to` by the
/// straight way. The middle is solved for the values halfway between, starting halfway between
/// the two ends; for each line it may lie off the straight way from start to end by at most a
/// quarter of the shortest length on the way from the start to the middle and from the middle to
/// the end. A line of no length at one of the three has no way to test. A middle that does not
/// solve fails the test, and so does one the walk's proof has no allowance left for (`runs` is
/// what the proof has spent: [`proof_cap`]).
#[allow(clippy::too_many_arguments)]
fn reach_ok(
    sk: &Sketch,
    lay: &Layout,
    sub: &[(Block, Vec<usize>)],
    vars: &[usize],
    col: &[usize],
    edit: &ValueEdit,
    from: (&[f64], f64),
    to: (&[f64], f64),
    signs: &[Option<f64>],
    runs: &mut usize,
) -> bool {
    let lines = edit.lines();
    if lines.is_empty() {
        return true;
    }
    let kinds = edit.kinds_frac((from.1 + to.1) / 2.0);
    let mut blocks: Vec<(Block, Vec<usize>)> = sub.iter().map(|(b, v)| (copy_block(b), v.clone())).collect();
    edit.point_at(&mut blocks, &kinds);
    let mut mid: Vec<f64> = from.0.iter().zip(to.0).map(|(a, b)| (a + b) / 2.0).collect();
    let left = proof_cap().saturating_sub(*runs);
    if left == 0 || cancelled() {
        return false;
    }
    let (its, residual) = lm_capped(sk, lay, &blocks, vars, &mut mid, col, MAX_ITERS.min(left));
    *runs += its.max(1);
    // The middle keeps every side the walk records, as the two ends do: a line that kept its way
    // at both ends but went round the other way between them is not reached by the straight way.
    if residual >= ACCEPT || !edit.keeps_signs(signs, &State { sk, lay, x: &mid }) {
        return false;
    }
    let vector = |x: &[f64], l: usize| {
        let (a, b) = State { sk, lay, x }.line(l);
        b - a
    };
    // The shortest length of the vector on the straight way from `u` to `w`.
    let nearest = |u: Vec2, w: Vec2| {
        let d = w - u;
        let t = if d.len2() > 0.0 { (-u.dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
        (u + d * t).dist(Vec2::ZERO)
    };
    lines.iter().all(|&l| {
        let (u, m, w) = (vector(from.0, l), vector(&mid, l), vector(to.0, l));
        if u.len2().min(m.len2()).min(w.len2()) < TOO_SHORT * TOO_SHORT {
            return true;
        }
        let d = w - u;
        let t = if d.len2() > 0.0 { ((m - u).dot(d) / d.len2()).clamp(0.0, 1.0) } else { 0.0 };
        (m - (u + d * t)).dist(Vec2::ZERO) <= 0.25 * nearest(u, m).min(nearest(m, w))
    })
}

fn root_of(root: &[usize], mut i: usize) -> usize {
    for _ in 0..root.len() {
        match root.get(i) {
            Some(&r) if r != i => i = r,
            _ => break,
        }
    }
    i
}

/// The two-way choices [`soft_sides`] lists for `sk` as it stands, for tests of how far it looks.
#[cfg(test)]
pub(crate) fn soft_sides_of(sk: &Sketch) -> usize {
    let lay = layout(sk, &Hold::default());
    let x = initial_x(sk, &lay);
    let state = State { sk, lay: &lay, x: &x };
    let sub: Vec<(Block, Vec<usize>)> =
        sk.constraints.iter().enumerate().filter(|(_, c)| !c.driven).map(|(i, c)| (Block::User(i, &c.kind), Vec::new())).collect();
    soft_sides(&state, &sub).len()
}

/// Whether the reach test passes for the edit from `before` (solved for the old values) to
/// `after` (the same sketch with new values, solved), with the signs the edit records (`flip`:
/// each turned over), for tests of what the middle must keep.
#[cfg(test)]
pub(crate) fn reach_probe(before: &Sketch, after: &Sketch, flip: bool) -> Option<bool> {
    let lay = layout(after, &Hold::default());
    let (x0, x1) = (initial_x(before, &lay), initial_x(after, &lay));
    let (sub, _) = build_blocks(after, &lay, &points_on_curves(after));
    let was = before.driving_values();
    let old: Vec<Option<f64>> = after.constraints.iter().map(|c| was.get(&c.id).copied()).collect();
    let edit = ValueEdit::of(&State { sk: after, lay: &lay, x: &x0 }, &sub, &old)?;
    let signs: Vec<Option<f64>> = edit.signs().into_iter().map(|s| if flip { s.map(|s| -s) } else { s }).collect();
    let mut vars: Vec<usize> = sub.iter().flat_map(|(_, v)| v.iter().copied()).collect();
    vars.sort_unstable();
    vars.dedup();
    let mut col = vec![usize::MAX; lay.n];
    columns(&mut col, &vars, &vars);
    let mut runs = 0;
    Some(reach_ok(after, &lay, &sub, &vars, &col, &edit, (&x0, 0.0), (&x1, 1.0), &signs, &mut runs))
}

/// The points the walk would follow in `sk` as it stands (those `covered_points` finds, with the
/// sides the two kinds of orientation record), for tests of what coverage requires.
#[cfg(test)]
pub(crate) fn followed_points(sk: &Sketch) -> Vec<bool> {
    let lay = layout(sk, &Hold::default());
    let x = initial_x(sk, &lay);
    let state = State { sk, lay: &lay, x: &x };
    let sub: Vec<(Block, Vec<usize>)> =
        sk.constraints.iter().enumerate().filter(|(_, c)| !c.driven).map(|(i, c)| (Block::User(i, &c.kind), Vec::new())).collect();
    let mut all = orients(&state, &sub);
    all.extend(soft_sides(&state, &sub));
    let orients: Vec<_> = all.into_iter().map(|(o, cs)| (o, cs, reference_orientation(&state, o))).collect();
    covered_points(&state, &sub, &orients)
}

/// One condition on a point that [`covered_points`] reads, once what it is measured from is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Cond {
    /// On a line (`true`: at an offset from it, which has a side of its own).
    Line(usize, bool),
    /// On a level (`true`) or plumb line through a known point.
    Axis(bool),
    /// At a distance from this point (the root of a round's centre).
    Round(usize),
}

/// How many conditions of one point [`covered_points`] pairs up (the first of them, sorted).
const CONDS_LOOKED_AT: usize = 64;

/// The sides recorded with a clear reference, by the points and lines they are between (roots of
/// coincident points).
#[derive(Default)]
struct Recorded {
    turns: std::collections::BTreeSet<[usize; 3]>,
    /// Which way along a line one point is from another: (from, to, line).
    along: std::collections::BTreeSet<(usize, usize, usize)>,
    of_line: std::collections::BTreeSet<(usize, usize)>,
    /// Which side of a point another is along x (`level`) or y (`plumb`).
    level: std::collections::BTreeSet<(usize, usize)>,
    plumb: std::collections::BTreeSet<(usize, usize)>,
}

impl Recorded {
    /// Whether two conditions on the point `r` place it (one place, or two with the choice
    /// between them recorded): two straight conditions that cross, or two rounds with the turn of
    /// their centres, or a round and a straight condition with the side along it.
    fn locates(&self, s: &State, r: usize, a: &Cond, b: &Cond) -> bool {
        let direction = |c: &Cond| match *c {
            Cond::Line(l, _) => {
                let (u, v) = s.line(l);
                (v - u).normalized()
            }
            Cond::Axis(level) => Some(if level { Vec2::X } else { Vec2::Y }),
            Cond::Round(_) => None,
        };
        let with_round = |c: usize, straight: &Cond| -> bool {
            let Some(d) = direction(straight) else { return false };
            let offset = matches!(straight, Cond::Line(_, true));
            let along = matches!(*straight, Cond::Line(l, _) if self.along.contains(&(c, r, l)));
            let axis = (d.y.abs() < ORIENTED && self.level.contains(&(c, r))) || (d.x.abs() < ORIENTED && self.plumb.contains(&(c, r)));
            let side = matches!(*straight, Cond::Line(l, true) if self.of_line.contains(&(r, l)));
            (along || axis) && (!offset || side)
        };
        match (a, b) {
            (Cond::Round(x), Cond::Round(y)) => {
                let mut t = [*x, *y, r];
                t.sort_unstable();
                x != y && self.turns.contains(&t)
            }
            (Cond::Round(c), straight) | (straight, Cond::Round(c)) => with_round(*c, straight),
            _ => direction(a).zip(direction(b)).is_some_and(|(u, v)| u.cross(v).abs() > ORIENTED),
        }
    }
}

/// The points an edit moves that are reached from fixed things one by one: by two straight
/// conditions, or two conditions of line, circle or distance kind. A line is known through two
/// known points, by its direction and one known point, or by a tangent to or offset from a
/// known round. A point held by a spline, an ellipse or a chain solved all at once is not
/// reached, and neither is one at a corner whose side is under 0.0001 mm at the start.
fn covered_points(s: &State, sub: &[(Block, Vec<usize>)], orients: &[(Orient, Vec<usize>, Option<f64>)]) -> Vec<bool> {
    let sk = s.sk;
    let n = sk.points.len();
    let cons: Vec<&ConstraintKind> = sub
        .iter()
        .filter_map(|(b, _)| match b {
            Block::User(ci, _) => sk.constraints.get(*ci).filter(|c| !c.driven).map(|c| &c.kind),
            _ => None,
        })
        .collect();
    let mut pt = sk.locked_points();
    pt.resize(n, false);
    let nc = sk.curves.len();
    let (mut dir, mut lin, mut rnd) = (vec![false; nc], vec![false; nc], vec![false; nc]);
    let mut radius = vec![false; nc];
    for (i, c) in sk.curves.iter().enumerate() {
        if c.fixed || c.link.is_some() {
            (dir[i], lin[i], rnd[i], radius[i]) = (true, true, true, true);
        }
    }
    let mut thin = vec![false; n];
    for (o, _, _) in orients {
        let p = match *o {
            Orient::Turn([_, _, p]) | Orient::OfLine(p, ..) | Orient::Along(_, p, ..) | Orient::SideX(_, p, _) | Orient::SideY(_, p, _) => p,
            _ => continue,
        };
        if offset(s, *o).is_some_and(|(delta, ..)| delta.abs() < ZERO_MISS)
            && let Some(t) = thin.get_mut(p)
        {
            *t = true;
        }
    }
    for k in &cons {
        match **k {
            ConstraintKind::Radius { c, .. } | ConstraintKind::Diameter { c, .. } => {
                if let Some(r) = radius.get_mut(c) {
                    *r = true;
                }
            }
            _ => {}
        }
    }
    let ends = |l: usize| match sk.curves.get(l).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => Some((*a, *b)),
        _ => None,
    };
    let centre = |c: usize| match sk.curves.get(c).map(|c| &c.kind) {
        Some(CurveKind::Circle { c, .. } | CurveKind::Arc { c, .. }) => Some(*c),
        _ => None,
    };
    let known = |v: &[bool], i: usize| v.get(i).copied().unwrap_or(false);
    // Coincident points are one: their conditions count together.
    let mut root: Vec<usize> = (0..n).collect();
    for k in &cons {
        if let ConstraintKind::Coincident { p, q } = **k
            && p < n
            && q < n
        {
            let (rp, rq) = (root_of(&root, p), root_of(&root, q));
            if let Some(r) = root.get_mut(rp.max(rq)) {
                *r = rp.min(rq);
            }
        }
    }
    let mut recorded = Recorded::default();
    for (o, _, reference) in orients {
        if reference.is_none() {
            continue;
        }
        let r = |p: usize| root_of(&root, p);
        match *o {
            Orient::Turn([a, b, c]) => {
                let mut t = [r(a), r(b), r(c)];
                t.sort_unstable();
                recorded.turns.insert(t);
            }
            Orient::Along(c, p, l, _) => {
                recorded.along.insert((r(c), r(p), l));
                recorded.along.insert((r(p), r(c), l));
            }
            Orient::OfLine(p, l, _) => {
                recorded.of_line.insert((r(p), l));
            }
            Orient::SideX(p, q, _) => {
                recorded.level.insert((r(p), r(q)));
                recorded.level.insert((r(q), r(p)));
            }
            Orient::SideY(p, q, _) => {
                recorded.plumb.insert((r(p), r(q)));
                recorded.plumb.insert((r(q), r(p)));
            }
            Orient::RadiusOrder(..) | Orient::Sense(..) => {}
        }
    }
    for _ in 0..64 {
        let mut changed = false;
        let mut conds: Vec<Vec<Cond>> = vec![Vec::new(); n];
        let add = |conds: &mut [Vec<Cond>], i: usize, c: Cond| {
            if let Some(x) = conds.get_mut(i) {
                x.push(c);
            }
        };
        let round_of = |m: usize| Cond::Round(root_of(&root, m));
        let mut set = |v: &mut [bool], i: usize| {
            if let Some(x) = v.get_mut(i)
                && !*x
            {
                *x = true;
                changed = true;
            }
        };
        for k in &cons {
            match **k {
                ConstraintKind::Coincident { p, q } => {
                    if known(&pt, p) {
                        set(&mut pt, q);
                    }
                    if known(&pt, q) {
                        set(&mut pt, p);
                    }
                }
                ConstraintKind::Horizontal { l } | ConstraintKind::Vertical { l } | ConstraintKind::LineAngle { l, .. } => set(&mut dir, l),
                ConstraintKind::Parallel { a, b } | ConstraintKind::Perpendicular { a, b } | ConstraintKind::Angle { a, b, .. } => {
                    if known(&dir, a) {
                        set(&mut dir, b);
                    }
                    if known(&dir, b) {
                        set(&mut dir, a);
                    }
                }
                ConstraintKind::Collinear { a, b } => {
                    if known(&lin, a) {
                        set(&mut lin, b);
                    }
                    if known(&lin, b) {
                        set(&mut lin, a);
                    }
                }
                ConstraintKind::Tangent { a, b } => {
                    for (r, l) in [(a, b), (b, a)] {
                        if known(&rnd, r) && known(&dir, l) && ends(l).is_some() {
                            set(&mut lin, l);
                        }
                    }
                }
                ConstraintKind::LineCircleDistance { l, c, .. } => {
                    if known(&rnd, c) && known(&dir, l) {
                        set(&mut lin, l);
                    }
                }
                ConstraintKind::PointOnCurve { p, c } => {
                    if known(&pt, p) && known(&dir, c) && ends(c).is_some() {
                        set(&mut lin, c);
                    }
                    if known(&lin, c) {
                        add(&mut conds, p, Cond::Line(c, false));
                    }
                    if known(&rnd, c)
                        && let Some(m) = centre(c)
                    {
                        add(&mut conds, p, round_of(m));
                    }
                }
                ConstraintKind::PointLineDistance { p, l, .. } => {
                    if known(&pt, p) && known(&dir, l) {
                        set(&mut lin, l);
                    }
                    if known(&lin, l) {
                        add(&mut conds, p, Cond::Line(l, true));
                    }
                }
                ConstraintKind::PointCircleDistance { p, c, .. } => {
                    if known(&rnd, c)
                        && let Some(m) = centre(c)
                    {
                        add(&mut conds, p, round_of(m));
                    }
                }
                ConstraintKind::Distance { p, q, .. } => {
                    if known(&pt, q) {
                        add(&mut conds, p, round_of(q));
                    }
                    if known(&pt, p) {
                        add(&mut conds, q, round_of(p));
                    }
                }
                ConstraintKind::Length { l, .. } => {
                    if let Some((a, b)) = ends(l) {
                        if known(&pt, b) {
                            add(&mut conds, a, round_of(b));
                        }
                        if known(&pt, a) {
                            add(&mut conds, b, round_of(a));
                        }
                    }
                }
                // On a level line through the other point (or a plumb one).
                ConstraintKind::HorizontalPoints { p, q }
                | ConstraintKind::VerticalPoints { p, q }
                | ConstraintKind::DistanceX { p, q, .. }
                | ConstraintKind::DistanceY { p, q, .. } => {
                    let level = matches!(**k, ConstraintKind::HorizontalPoints { .. } | ConstraintKind::DistanceY { .. });
                    if known(&pt, q) {
                        add(&mut conds, p, Cond::Axis(level));
                    }
                    if known(&pt, p) {
                        add(&mut conds, q, Cond::Axis(level));
                    }
                }
                ConstraintKind::Midpoint { p, l } => {
                    if let Some((a, b)) = ends(l) {
                        if known(&pt, a) && known(&pt, b) {
                            set(&mut pt, p);
                        }
                        if known(&pt, p) && known(&pt, a) {
                            set(&mut pt, b);
                        }
                        if known(&pt, p) && known(&pt, b) {
                            set(&mut pt, a);
                        }
                    }
                }
                _ => {}
            }
        }
        for (l, c) in sk.curves.iter().enumerate() {
            match c.kind {
                CurveKind::Line { a, b } => {
                    if known(&pt, a) && known(&pt, b) {
                        set(&mut dir, l);
                        set(&mut lin, l);
                    }
                    if known(&dir, l) && (known(&pt, a) || known(&pt, b)) {
                        set(&mut lin, l);
                    }
                    if known(&lin, l) {
                        add(&mut conds, a, Cond::Line(l, false));
                        add(&mut conds, b, Cond::Line(l, false));
                    }
                }
                CurveKind::Circle { c: m, .. } => {
                    if known(&pt, m) && known(&radius, l) {
                        set(&mut rnd, l);
                    }
                }
                CurveKind::Arc { c: m, a, b } => {
                    if known(&pt, m) && (known(&radius, l) || known(&pt, a) || known(&pt, b)) {
                        set(&mut rnd, l);
                    }
                    if known(&rnd, l) {
                        add(&mut conds, a, round_of(m));
                        add(&mut conds, b, round_of(m));
                    }
                }
                _ => {}
            }
        }
        // A circle through a point on it: its radius is that point's distance.
        for k in &cons {
            if let ConstraintKind::PointOnCurve { p, c } = **k
                && known(&pt, p)
                && centre(c).is_some_and(|m| known(&pt, m))
            {
                set(&mut radius, c);
            }
        }
        // The conditions of coincident points count together, each once.
        let mut at: Vec<Vec<Cond>> = vec![Vec::new(); n];
        for (i, v) in conds.into_iter().enumerate() {
            if let Some(x) = at.get_mut(root_of(&root, i)) {
                x.extend(v);
            }
        }
        for v in &mut at {
            v.sort_unstable();
            v.dedup();
            v.truncate(CONDS_LOOKED_AT);
        }
        let mut placed: Vec<Option<bool>> = vec![None; n];
        for i in 0..n {
            let r = root_of(&root, i);
            if known(&pt, i) || known(&thin, i) {
                continue;
            }
            let cs = at.get(r).map_or(&[][..], |v| v.as_slice());
            let ok = match placed.get(r).copied().flatten() {
                Some(ok) => ok,
                None => {
                    let ok = cs.iter().enumerate().any(|(j, a)| cs.iter().skip(j + 1).any(|b| recorded.locates(s, r, a, b)));
                    if let Some(x) = placed.get_mut(r) {
                        *x = Some(ok);
                    }
                    ok
                }
            };
            if ok {
                set(&mut pt, i);
            }
        }
        if !changed {
            break;
        }
    }
    pt
}

/// A line that turns round passes through zero length only when it comes this near to it (mm). One
/// that stays longer swings half round, and its sides hold through the swing.
const ZERO_MISS: f64 = 1e-4;

/// A line shorter than this (mm) has no direction the solver can tell: never a finished line, and
/// a step on the way that lands on one is halved or stepped over.
const TOO_SHORT: f64 = 1e-4;

/// Whether every line that points the other way at `hi` than at `lo` got there by shrinking
/// through zero length: the step is halved until each is short where it turns.
/// `runs` is what the proof of the walk has spent; with none left of [`proof_cap`] (or when the
/// work is cancelled) there is no answer.
#[allow(clippy::too_many_arguments)]
fn through_zero(
    sk: &Sketch,
    lay: &Layout,
    sub: &[(Block, Vec<usize>)],
    vars: &[usize],
    col: &[usize],
    edit: &ValueEdit,
    lo: (&[f64], &[Option<f64>], &[Option<Vec2>], f64),
    hi: (&[f64], f64),
    first: &[(f64, f64)],
    depth: usize,
    runs: &mut usize,
) -> Option<Vec<u32>> {
    let (from, to) = (State { sk, lay, x: lo.0 }, State { sk, lay, x: hi.0 });
    let (turned, crossed, _) = edit.since(lo.1, lo.2, &to)?;
    let sum = |a: Vec<f64>, b: Vec<f64>| a.iter().zip(&b).map(|(a, b)| a + b).collect::<Vec<f64>>();
    let (lens, halves) = (sum(edit.lens(&from), edit.lens(&to)), sum(edit.halves(&from), edit.halves(&to)));
    // The line passes zero within ZERO_MISS, and that shortest length is also at most 1/16 of the
    // lengths before and after (for lines of a few thousandths of a millimetre the first alone
    // proves nothing).
    let near = turned.iter().zip(edit.misses(&from, &to)).zip(&lens).all(|((t, miss), l)| !*t || (miss <= ZERO_MISS && miss <= l / 16.0));
    if near
        && turned
            .iter()
            .zip(&crossed)
            .zip(lens.iter().zip(&halves))
            .zip(first)
            .all(|(((t, c), (l, h)), (fl, fh))| (!*t || *l <= (fl / 16.0).max(10.0 * TOO_SHORT)) && (!*c || *h <= (fh / 16.0).max(10.0 * TOO_SHORT)))
    {
        return Some(turned.iter().map(|t| u32::from(*t)).collect());
    }
    if depth >= 16 {
        return None;
    }
    // A middle that lands on zero length itself has no direction: try beside it. Start halfway
    // between the solved ends, where a line that shrinks keeps its direction.
    let mut found = None;
    'at: for share in [0.5, 0.375, 0.625] {
        let t = lo.3 + share * (hi.1 - lo.3);
        let kinds = edit.kinds_frac(t);
        let mut blocks: Vec<(Block, Vec<usize>)> = sub.iter().map(|(b, v)| (copy_block(b), v.clone())).collect();
        edit.point_at(&mut blocks, &kinds);
        for between in [true, false] {
            let mut x: Vec<f64> = if between { lo.0.iter().zip(hi.0).map(|(a, b)| a + share * (b - a)).collect() } else { lo.0.to_vec() };
            let left = proof_cap().saturating_sub(*runs);
            if left == 0 || cancelled() {
                return None;
            }
            let (its, residual) = lm_capped(sk, lay, &blocks, vars, &mut x, col, 40.min(left));
            *runs += its.max(1);
            if residual < ACCEPT && !edit.lens(&State { sk, lay, x: &x }).iter().any(|l| *l < TOO_SHORT) {
                found = Some((x, t));
                break 'at;
            }
        }
    }
    let (x, t) = found?;
    let mid = State { sk, lay, x: &x };
    let seen = edit.dirs(&mid);
    let (_, _, signs) = edit.since(lo.1, lo.2, &mid)?;
    let dirs: Vec<Option<Vec2>> = seen.iter().zip(lo.2).map(|(n, d)| n.or(*d)).collect();
    let before = through_zero(sk, lay, sub, vars, col, edit, lo, (&x, t), first, depth + 1, runs)?;
    let after = through_zero(sk, lay, sub, vars, col, edit, (&x, &signs, &dirs, t), hi, first, depth + 1, runs)?;
    Some(before.iter().zip(&after).map(|(a, b)| a + b).collect())
}

/// A line tangent to an arc at the arc's end `p` continues the arc's travel there, as a
/// fillet's line leaves its arc: `Some(1.0)`; turned back onto the arc, `Some(-1.0)`; `None`
/// when too short to tell. The travel runs counter-clockwise from the arc's `a` to its `b`.
fn tangent_sense(sk: &Sketch, pos: &dyn Fn(usize) -> Vec2, arc: usize, line: usize, p: usize) -> Option<f64> {
    let CurveKind::Arc { c, a, b } = sk.curves.get(arc)?.kind else { return None };
    let CurveKind::Line { a: la, b: lb } = sk.curves.get(line)?.kind else { return None };
    let far = if la == p {
        lb
    } else if lb == p {
        la
    } else {
        return None;
    };
    let outward = if p == b {
        1.0
    } else if p == a {
        -1.0
    } else {
        return None;
    };
    let along = (pos(p) - pos(c)).perp();
    let leaving = pos(far) - pos(p);
    let d = along.dot(leaving) * outward;
    (d.abs() > 1e-9 * along.len() * leaving.len()).then(|| d.signum())
}

/// An arc with lines tangent at its ends, as a solve started or left it: its sweep (counter-
/// clockwise from `a` to `b`) and each line's sense.
struct ArcSense {
    arc: usize,
    sweep: f64,
    /// (line, touch point, tangent constraint index, sense)
    lines: Vec<(usize, usize, usize, Option<f64>)>,
}

/// The arcs a solve may turn over (no arc sweep dimension of their own, not fixed, not
/// linked) with the lines tangent at their ends, read at `pos`.
fn arc_senses(sk: &Sketch, pos: &dyn Fn(usize) -> Vec2) -> Vec<ArcSense> {
    let swept: std::collections::BTreeSet<usize> = sk
        .constraints
        .iter()
        .filter(|c| !c.driven)
        .filter_map(|c| match c.kind {
            ConstraintKind::ArcSweep { c, .. } => Some(c),
            _ => None,
        })
        .collect();
    let arc =
        |i: usize| sk.curves.get(i).is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }) && !c.fixed && c.link.is_none() && !swept.contains(&i));
    let line = |i: usize| sk.curves.get(i).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. }));
    let mut on_curve: Option<Vec<(usize, usize)>> = None;
    let mut touch_index: Option<TouchIndex> = None;
    let mut out: Vec<ArcSense> = Vec::new();
    let mut out_index: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (ci, c) in sk.constraints.iter().enumerate().filter(|(_, c)| !c.driven) {
        let ConstraintKind::Tangent { a, b } = c.kind else { continue };
        let (arc, line) = if arc(a) && line(b) {
            (a, b)
        } else if arc(b) && line(a) {
            (b, a)
        } else {
            continue;
        };
        let on_curve = on_curve.get_or_insert_with(|| points_on_curves(sk));
        let Some(p) = touch_point(sk, &c.kind, on_curve, &mut touch_index) else { continue };
        let sense = tangent_sense(sk, pos, arc, line, p);
        let entry = match out_index.entry(arc) {
            std::collections::hash_map::Entry::Occupied(e) => *e.get(),
            std::collections::hash_map::Entry::Vacant(e) => {
                let CurveKind::Arc { c, a, b } = sk.curves[arc].kind else { continue };
                let sweep = ((pos(b) - pos(c)).angle() - (pos(a) - pos(c)).angle()).rem_euclid(std::f64::consts::TAU);
                let k = out.len();
                out.push(ArcSense { arc, sweep, lines: Vec::new() });
                *e.insert(k)
            }
        };
        if let Some(e) = out.get_mut(entry) {
            e.lines.push((line, p, ci, sense));
        }
    }
    out
}

/// What a solve did to a filleted arc, against how it started.
enum Turn {
    /// Still the same arc between its lines.
    Kept,
    /// It ran round the other way with its lines following: the corner it rounds mirrored. Its
    /// ends swapped, it is that corner's short arc again.
    Swap,
    /// One of its two lines cut back through it: the corner mirrored, the arc did not. The
    /// arc reflected across the line that stayed (`across`) with that line's touch point
    /// (`p`) is the start to solve again from.
    Mirror { p: usize, across: usize },
    /// It looped the other way round, or a line folded back onto it: no arc of a corner.
    Over(Vec<usize>),
}

fn turn(before: &ArcSense, after: &ArcSense) -> Turn {
    let turned = (after.sweep - before.sweep).abs();
    let jump = turned > std::f64::consts::PI;
    // A sweep that changed by half a turn is the same arc stored the other way round: its ends
    // swapped. Comparing with `>` alone misses it, as the difference rounds just under pi.
    let flip = (turned - std::f64::consts::PI).abs() <= 1e-9;
    // A line whose sense was clear and no longer is collapsed onto the arc: turned too.
    let lines: Vec<(&(usize, usize, usize, Option<f64>), bool)> = before
        .lines
        .iter()
        .filter_map(|l @ (line, p, _, was)| {
            let was = (*was)?;
            let is = after.lines.iter().find(|(m, q, ..)| (m, q) == (line, p)).map(|(.., is)| *is)?;
            Some((l, is != Some(was)))
        })
        .collect();
    let (all, any) = (lines.iter().all(|(_, f)| *f), lines.iter().any(|(_, f)| *f));
    match (jump, any, all) {
        (false, false, _) if flip => Turn::Swap,
        (false, false, _) => Turn::Kept,
        (true, _, true) => Turn::Swap,
        (false, true, false) if lines.len() == 2 => {
            let Some(turned) = lines.iter().find(|(_, f)| *f).map(|(l, _)| l) else { return Turn::Kept };
            let Some(stayed) = lines.iter().find(|(_, f)| !*f).map(|(l, _)| l) else { return Turn::Kept };
            Turn::Mirror { p: turned.1, across: stayed.0 }
        }
        _ => Turn::Over(lines.iter().map(|(l, _)| l.2).collect()),
    }
}

/// The arc's ends swapped: the same circle run the other way round from the same points, so the
/// stored counter-clockwise arc is the one on the other side of its chord. `reversed` keeps the
/// as-drawn start and end.
fn swap_arc_ends(sk: &mut Sketch, arc: usize) {
    if let Some(curve) = sk.curves.get_mut(arc)
        && let CurveKind::Arc { a, b, .. } = &mut curve.kind
    {
        std::mem::swap(a, b);
        curve.reversed = !curve.reversed;
    }
}

/// The arc's centre and the touch point `p` reflected across line `across`, and its ends
/// swapped: the corner's fillet on the mirrored side.
fn mirror_arc(sk: &mut Sketch, arc: usize, p: usize, across: usize) {
    let Some(CurveKind::Arc { c, .. }) = sk.curves.get(arc).map(|c| c.kind.clone()) else { return };
    let Some(CurveKind::Line { a: la, b: lb }) = sk.curves.get(across).map(|c| c.kind.clone()) else { return };
    let (Some(pa), Some(pb)) = (sk.point(la), sk.point(lb)) else { return };
    let Some(d) = (pb - pa).normalized() else { return };
    let reflect = |q: Vec2| pa + d * (q - pa).dot(d) * 2.0 - (q - pa);
    for i in [c, p] {
        if let Some(q) = sk.point(i)
            && let Some(point) = sk.points.get_mut(i)
            && !point.fixed
        {
            point.pos = reflect(q);
        }
    }
    swap_arc_ends(sk, arc);
}

/// Every fillet of `before` is still an arc of its corner in `after` (the same sketch moved: its
/// lines keep their sense at the arc and the arc its side of its chord): what a feasible move
/// of the cursor may keep. See [`solve_sensed`].
pub fn fillets_kept(before: &Sketch, after: &Sketch) -> bool {
    let was = arc_senses(before, &|i| before.points.get(i).map(|p| p.pos).unwrap_or_default());
    let now = arc_senses(after, &|i| after.points.get(i).map(|p| p.pos).unwrap_or_default());
    was.iter().all(|b| now.iter().find(|a| a.arc == b.arc).is_none_or(|a| matches!(turn(b, a), Turn::Kept)))
}

/// The turns of every filleted arc from `before` to where `sk` is now, applying the swaps.
/// `restore` swaps even an arc whose lines all leave it: after a mirror, the ends the mirror
/// swapped are put back however the solve left them.
fn settle(sk: &mut Sketch, before: &[ArcSense], restore: bool) -> Vec<(usize, Turn)> {
    let after = arc_senses(sk, &|i| sk.points.get(i).map(|p| p.pos).unwrap_or_default());
    // A swap gives the corner its arc back when its lines cut back through it. An arc whose lines
    // all leave it already rounds its corner, whatever the reference it is judged against (a
    // mirrored start) showed: swapping that one would make the fillet its complement.
    let turns: Vec<(usize, Turn)> = before
        .iter()
        .filter_map(|b| {
            after.iter().find(|a| a.arc == b.arc).map(|a| {
                let leave = !a.lines.is_empty() && a.lines.iter().all(|l| l.3 == Some(1.0));
                (b.arc, turn(b, a), leave)
            })
        })
        .filter_map(|(arc, t, leave)| match t {
            Turn::Kept => None,
            Turn::Swap if leave && !restore => None,
            t => Some((arc, t)),
        })
        .collect();
    for (arc, t) in &turns {
        if matches!(t, Turn::Swap) {
            swap_arc_ends(sk, *arc);
        }
    }
    turns
}

/// [`solve_inner`], keeping each fillet an arc of its corner: a line tangent at an arc's end
/// keeps its sense there (it leaves the arc, as it did), and the arc stays on its side of its
/// chord. Positions are compared with `reference` (an interactive move's start) or the
/// stored ones. A corner that mirrored gets its arc on the mirrored side (its ends swapped, or
/// the arc reflected across the line that stayed and solved again). A solve that would loop
/// the arc round the other way, or fold a line back onto it, is refused as a fold is: the
/// geometry stays and the tangent constraints are reported as `folded`.
fn solve_sensed(
    sk: &mut Sketch,
    hold: &Hold,
    reference: Option<&[Vec2]>,
    analysis: Analysis,
    old_values: Option<&[Option<f64>]>,
    budget: &mut Budget,
) -> SolveReport {
    let stored: Vec<Vec2> = sk.points.iter().map(|p| p.pos).collect();
    let pos = |i: usize| reference.and_then(|r| r.get(i)).or_else(|| stored.get(i)).copied().unwrap_or_default();
    let before = arc_senses(sk, &pos);
    if before.is_empty() {
        return solve_inner(sk, hold, reference, analysis, old_values, budget);
    }
    let start = sk.clone();
    let mut report = solve_inner(sk, hold, reference, analysis, old_values, budget);
    if !report.ok() {
        return report;
    }
    let mut turns = settle(sk, &before, false);
    let mirrors: Vec<(usize, usize, usize)> =
        turns.iter().filter_map(|(arc, t)| if let Turn::Mirror { p, across } = t { Some((*arc, *p, *across)) } else { None }).collect();
    if !mirrors.is_empty() {
        let solved = sk.clone();
        for (arc, p, across) in &mirrors {
            mirror_arc(sk, *arc, *p, *across);
        }
        let again = solve_inner(sk, hold, reference, analysis, old_values, budget);
        let again_turns = if again.ok() { settle(sk, &before, true) } else { Vec::new() };
        if again.ok() && again_turns.iter().all(|(_, t)| matches!(t, Turn::Swap)) {
            return again;
        }
        *sk = solved;
    }
    let over: Vec<usize> = turns
        .iter_mut()
        .flat_map(|(_, t)| match t {
            Turn::Over(cs) => std::mem::take(cs),
            Turn::Mirror { .. } => Vec::new(),
            _ => Vec::new(),
        })
        .collect();
    let mirrored_still: Vec<usize> = turns
        .iter()
        .filter(|(_, t)| matches!(t, Turn::Mirror { .. }))
        .flat_map(|(arc, _)| before.iter().find(|b| b.arc == *arc).map(|b| b.lines.iter().map(|l| l.2).collect::<Vec<_>>()).unwrap_or_default())
        .collect();
    let mut folded: Vec<String> = over.into_iter().chain(mirrored_still).filter_map(|ci| sk.constraints.get(ci).map(|c| c.id.clone())).collect();
    // A swap puts the arc on the other side of its chord: a point held at its middle would now sit
    // at the opposite end of the circle while the solve reported success. Read it again.
    for (arc, t) in &turns {
        if !matches!(t, Turn::Swap) {
            continue;
        }
        for (ci, c) in sk.constraints.iter().enumerate() {
            if matches!(c.kind, ConstraintKind::Midpoint { l, .. } if l == *arc)
                && constraint_residual(sk, ci).is_some_and(|r| r > 1e-6)
                && !folded.contains(&c.id)
            {
                folded.push(c.id.clone());
            }
        }
    }
    if folded.is_empty() {
        return report;
    }
    *sk = start;
    report.status = SolveStatus::Failed;
    for id in folded {
        if !report.failing.contains(&id) {
            report.failing.push(id.clone());
        }
        if !report.folded.contains(&id) {
            report.folded.push(id);
        }
    }
    report
}

/// The state the way before the walk ends in, which the symmetry lengths are then kept from: its
/// own result where it arrived, else the one-jump state, as the real path keeps it (the failed
/// continuation's last state is not what that path goes on from).
fn old_way_end(arrived: bool, own: Vec<f64>, one_jump: &[f64]) -> Vec<f64> {
    if arrived { own } else { one_jump.to_vec() }
}

/// A line symmetry sets only where each of its lines lies: the infinite line through it. Its
/// rows hold the ends of one line on the mirror of the other's support, so the smallest step of
/// a solve slides those ends across by projection, and a line whose support turns comes out
/// shortened to its length times the cosine of the turn. Each line's length is its own: after a
/// component is solved, every line of a symmetry whose support turned and whose length changed
/// is put on its new support with the length it had (its old midpoint projected onto the
/// support, or about an end that cannot move), and the component is solved again from there
/// with those lengths held. That solution replaces the first when it solves and turns over no
/// orientation of `edit` that the first kept; where another constraint sets the length the
/// lengths cannot be held and the first stands. Returns the iterations, and the residual of the
/// solution that replaced the component's variables in `x`.
fn keep_symmetry_lengths(
    sk: &Sketch,
    lay: &Layout,
    sub: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    x0: &[f64],
    col: &[usize],
    edit: Option<&ValueEdit>,
    budget: &mut Budget,
    give_up: bool,
) -> (usize, Option<f64>) {
    // Each line of the component's symmetries, with the line it mirrors and the axis.
    let mut lines: Vec<(usize, usize, usize)> = Vec::new();
    for (block, _) in sub {
        if let Block::User(_, ConstraintKind::SymmetricLines { a, b, l }) = block {
            lines.extend([(*a, *b, *l), (*b, *a, *l)]);
        }
    }
    if lines.is_empty() {
        return (0, None);
    }
    lines.sort_by_key(|(line, ..)| *line);
    lines.dedup_by_key(|(line, ..)| *line);
    let is_line = |c: usize| matches!(sk.curves.get(c).map(|c| &c.kind), Some(CurveKind::Line { .. }));
    // A point's variables when they are this component's.
    let free = |p: usize| lay.pvar.get(p).copied().flatten().filter(|v| col.get(*v).is_some_and(|c| *c != usize::MAX));
    let mut moves: Vec<(usize, Vec2)> = Vec::new();
    let mut held: Vec<ConstraintKind> = Vec::new();
    {
        let (before, now) = (State { sk, lay, x: x0 }, State { sk, lay, x });
        for (line, other, axis) in lines {
            let Some(&CurveKind::Line { a: p, b: q }) = sk.curves.get(line).map(|c| &c.kind) else { continue };
            if !(is_line(other) && is_line(axis)) {
                continue;
            }
            let (s0, s1) = before.line(line);
            let (n0, n1) = now.line(line);
            let len = s0.dist(s1);
            if !(len.is_finite() && len > 0.0) {
                continue;
            }
            if (n0.dist(n1) - len).abs() <= 1e-12 * len {
                continue;
            }
            // The support: the mirror of the other line, or the line's own where that has no
            // direction. A line shortened to almost nothing keeps no direction of its support.
            let ((m0, m1), (o, e)) = (now.line(other), now.line(axis));
            let support = mirror_target(m0, m1, o, e).map(|t| (t.anchor, t.direction)).or_else(|| (n1 - n0).normalized().map(|d| (n0, d)));
            let Some((anchor, direction)) = support else { continue };
            // A support that only moved across keeps the line's length by itself.
            if direction.cross((s1 - s0) * (1.0 / len)).abs() <= 1e-12 {
                continue;
            }
            let (vp, vq) = (free(p), free(q));
            let Some((np, nq)) = line_on_support(s0, s1, (vp.is_some(), vq.is_some()), anchor, direction) else { continue };
            moves.extend(vp.zip(np));
            moves.extend(vq.zip(nq));
            held.push(ConstraintKind::Length { l: line, value: len });
        }
    }
    if held.is_empty() {
        return (0, None);
    }
    let first: Vec<f64> = vars.iter().map(|v| x.get(*v).copied().unwrap_or(f64::NAN)).collect();
    let kept_flips: Vec<usize> = edit.map(|e| e.flipped(&State { sk, lay, x }).copied().collect()).unwrap_or_default();
    for (v, at) in moves {
        set_point(x, v, at);
    }
    // The held lengths read only this component's points: their blocks are not constraints of
    // the sketch, so they take an index past its constraints.
    let mut blocks: Vec<(Block, Vec<usize>)> = sub.iter().map(|(b, v)| (copy_block(b), v.clone())).collect();
    for kind in &held {
        let block = Block::User(sk.constraints.len(), kind);
        let (bv, _) = block_vars(sk, lay, &block);
        blocks.push((block, bv));
    }
    let (its, r) = lm_in(sk, lay, &blocks, vars, x, col, budget, give_up);
    let keeps = |e: &ValueEdit| e.flipped(&State { sk, lay, x }).all(|ci| kept_flips.contains(ci));
    if r < ACCEPT && edit.is_none_or(keeps) {
        return (its, Some(r));
    }
    for (v, s) in vars.iter().zip(first) {
        if let Some(slot) = x.get_mut(*v) {
            *slot = s;
        }
    }
    (its, None)
}

/// The points that may slide along an infinite line moving nothing (#28843), each with its line:
/// a defining point of an infinite line that is a variable, used by no other curve, and not
/// carried with a group. Whether its slide really moves nothing is up to the rows that read it.
fn slide_candidates(sk: &Sketch, lay: &Layout, left_out: &[bool]) -> Vec<(usize, usize)> {
    // How many curves use each point, in one pass over the curves.
    let mut uses = vec![0_usize; sk.points.len()];
    for c in &sk.curves {
        for p in c.kind.point_ids() {
            if let Some(n) = uses.get_mut(p) {
                *n = n.saturating_add(1);
            }
        }
    }
    let mut out = Vec::new();
    for (l, curve) in sk.curves.iter().enumerate() {
        let CurveKind::Line { a, b } = curve.kind else { continue };
        if !curve.infinite || a == b {
            continue;
        }
        for p in [a, b] {
            let variable = lay.pvar.get(p).copied().flatten().is_some();
            let carried = left_out.get(p).copied().unwrap_or(false);
            if variable && !carried && uses.get(p).copied() == Some(1) {
                out.push((p, l));
            }
        }
    }
    out
}

/// Whether sliding the points on the column pairs `points` together along the unit direction
/// `d` moves none of the rows of `j` (to first order, as the rank analysis reads them, and to
/// its pivot tolerance: the rows are central differences).
fn slide_moves_no_row(j: &Mat, points: &[(usize, usize)], d: Vec2) -> bool {
    (0..j.rows).all(|r| {
        let (mut value, mut size) = (0.0_f64, 0.0_f64);
        for &(cx, cy) in points {
            let (x, y) = (j.get(r, cx), j.get(r, cy));
            value += cad_geom::sketch::along(Vec2::new(x, y), d);
            size += x.abs() + y.abs();
        }
        value.abs() <= 1e-7 * (1.0 + size)
    })
}

/// Whether the rows behind `reduced` fix the functional `Σ coefficient · δ(column)`: it is zero
/// on every null vector. With no columns (all pinned) it is fixed.
fn functional_fixed(reduced: &Reduced, terms: &[(usize, f64)]) -> bool {
    let cols: Vec<usize> = terms.iter().map(|(c, _)| *c).collect();
    reduced.null_on(&cols).iter().all(|v| {
        let value: f64 = v.iter().zip(terms).map(|(x, (_, k))| x * k).sum();
        let size: f64 = v.iter().map(|x| x.abs()).sum();
        value.abs() <= 1e-7 * (1.0 + size)
    })
}

fn solve_inner(
    sk: &mut Sketch,
    hold: &Hold,
    reference: Option<&[Vec2]>,
    analysis: Analysis,
    old_values: Option<&[Option<f64>]>,
    budget: &mut Budget,
) -> SolveReport {
    #[cfg(feature = "solver-profiling")]
    let _timer = profiling::timer(Phase::Solve);
    #[cfg(feature = "solver-profiling")]
    profiling::count(|c| c.solve_calls = c.solve_calls.saturating_add(1));
    // What the walks that follow the lines may spend, over all the components of this solve: as
    // much as the edit has left now, and taken from nothing of it, so what the walks spend, they
    // spend whether or not they arrive, and no component after them is short of work for it.
    let mut walk_allowance = *budget;
    // Cancelled: the work this solve was for is no longer wanted. Nothing is solved, and the
    // geometry stays as it was. (An edit's continuation and its retries each solve again, and
    // each would otherwise still construct its start.)
    if cancelled() {
        return SolveReport {
            status: SolveStatus::Failed,
            dof: 0,
            sliding: 0,
            iterations: 0,
            max_residual: f64::MAX,
            failing: Vec::new(),
            folded: Vec::new(),
            continuations: 0,
            turned: Vec::new(),
            turned_lines: Vec::new(),
            walk_saved: false,
            point_determined: Vec::new(),
            curve_determined: Vec::new(),
            redundant: Vec::new(),
            oversized: None,
            oversized_group: false,
            wires: None,
        };
    }
    sk.prune_patterns();
    sk.prune_groups();
    sk.refresh_pattern_shapes();
    place_pierced_points(sk);
    let mut orientation_before = Vec::new();
    for constraint in &sk.constraints {
        if !constraint.driven
            && let ConstraintKind::ArcSweep { c, value } = constraint.kind
            && value.is_finite()
            && let Some(curve) = sk.curves.get_mut(c)
            && let CurveKind::Arc { a, b, .. } = &mut curve.kind
            && curve.reversed != (value < 0.0)
        {
            orientation_before.push((c, *a, *b, curve.reversed));
            std::mem::swap(a, b);
            curve.reversed = value < 0.0;
        }
    }
    let lay = layout(sk, hold);
    let mut x = initial_x(sk, &lay);
    let x0 = x.clone();
    let on_curve = points_on_curves(sk);
    // The blocks, and per block whether it reads a constant point. Group members nothing else
    // reads follow their group's axis: left out of the solve (and of the seed), placed after it.
    let (blocks, reads_constant) = build_blocks(sk, &lay, &on_curve);
    let (blocks, reads_constant, left_out) = carried::carry(sk, &lay, blocks, reads_constant);
    // Infinite lines' points that may slide along them moving nothing (#28843). One no row reads
    // slides freely; the others are decided with their component's rows below.
    let candidates = if analysis == Analysis::StatusOnly { Vec::new() } else { slide_candidates(sk, &lay, &left_out.point_mask(sk.points.len())) };
    let mut slides = vec![false; sk.points.len()];
    let mut offset_fixed = vec![false; sk.points.len()];
    // Per variable: some block reads it (in one pass over the blocks); the candidate whose point
    // it is the first variable of, so each component finds its own among its variables; and
    // whether it is a point's first variable.
    let mut read_var = vec![false; if candidates.is_empty() { 0 } else { lay.n }];
    let mut candidate_at: Vec<Option<(usize, usize)>> = vec![None; read_var.len()];
    let mut point_start = vec![false; read_var.len()];
    if !candidates.is_empty() {
        for v in blocks.iter().flat_map(|(_, bv)| bv) {
            if let Some(slot) = read_var.get_mut(*v) {
                *slot = true;
            }
        }
        for v in lay.pvar.iter().flatten() {
            if let Some(slot) = point_start.get_mut(*v) {
                *slot = true;
            }
        }
    }
    let is_read = |v: usize| read_var.get(v).copied().unwrap_or(false);
    for &(p, l) in &candidates {
        let Some(v) = lay.pvar.get(p).copied().flatten() else { continue };
        if let Some(slot) = candidate_at.get_mut(v) {
            *slot = Some((p, l));
        }
        if !is_read(v)
            && !is_read(v + 1)
            && let Some(slot) = slides.get_mut(p)
        {
            *slot = true;
        }
    }
    // Start from the constructed positions of the points the constraints pin down (see
    // `construct`); LM still verifies every constraint from there. A touching placement does
    // not pin a point down well and is left where it is (`Placement::anchors`). `unseeded`
    // keeps the start the solve would have without the seed, for the variables the seed moved:
    // a component the seeded start cannot solve is solved again from there, and only if the
    // seed moved its start.
    let mut unseeded = None;
    // Per variable: the seed constructed it (a candidate to stay where it was put, see `pinned`).
    let mut constructed = vec![false; lay.n];
    if crate::construct::switch::seed_on() {
        let given: Vec<bool> = lay.pvar.iter().map(Option::is_none).collect();
        // A drag step solves against its reference and moves only held points. Any other solve
        // applies edits: also the one after linked geometry moved, whose reference is the
        // stored state.
        let edits = reference.is_none() || old_values.is_some();
        #[cfg(feature = "solver-profiling")]
        let seed_timer = profiling::timer(Phase::Seed);
        let seeded = crate::construct::seed_leaving_out(sk, &given, reference, edits, &on_curve, &left_out.point_mask(sk.points.len()), budget);
        #[cfg(feature = "solver-profiling")]
        drop(seed_timer);
        for (i, (at, how)) in seeded.pos.iter().zip(&seeded.placed_by).enumerate() {
            if let (Some(at), Some(how), Some(v)) = (at, how, lay.pvar.get(i).copied().flatten())
                && how.anchors()
            {
                set_point(&mut x, v, *at);
                // A floated cluster's pose is a guess at freedom the constraints leave: LM's
                // start, never pinned.
                if how.builds()
                    && let Some(c) = constructed.get_mut(v..v + 2)
                {
                    c.fill(true);
                }
            }
        }
        for (r, v) in seeded.radius.iter().zip(&lay.rvar) {
            if let (Some(r), Some(v)) = (r, v)
                && let Some(slot) = x.get_mut(*v)
            {
                *slot = *r;
                if let Some(c) = constructed.get_mut(*v) {
                    *c = true;
                }
            }
        }
        if x != x0 {
            let mut plain = x0.clone();
            nudge_line_angles(sk, &lay, &mut plain);
            nudge_arc_centres(sk, &lay, &mut plain);
            unseeded = Some(plain);
        }
    }
    nudge_line_angles(sk, &lay, &mut x);
    nudge_arc_centres(sk, &lay, &mut x);

    carry_with_seeded(&mut x, &x0, &constructed, &blocks, &lay, sk, &on_curve);
    // The plain start, for the variables whose start the seed (or carrying along it) moved.
    let unseeded = unseeded.map(|plain: Vec<f64>| plain.into_iter().zip(&x).map(|(p, s)| (p != *s).then_some(p)).collect::<Vec<_>>());

    // Connected components over variables.
    let mut parent: Vec<usize> = (0..lay.n).collect();
    for (_, vars) in &blocks {
        if let Some(&first) = vars.first() {
            for &v in vars.iter().skip(1) {
                union(&mut parent, first, v);
            }
        }
    }
    let mut comps: Vec<(usize, Vec<usize>, Vec<usize>)> = Vec::new(); // (root, vars, block idx)
    let mut comp_of: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for v in 0..lay.n {
        let r = find(&mut parent, v);
        match comp_of.get(&r) {
            Some(&k) => {
                if let Some(c) = comps.get_mut(k) {
                    c.1.push(v);
                }
            }
            None => {
                comp_of.insert(r, comps.len());
                comps.push((r, vec![v], Vec::new()));
            }
        }
    }
    let mut constant_blocks = Vec::new();
    for (bi, (_, vars)) in blocks.iter().enumerate() {
        match vars.first() {
            Some(&v) => {
                let r = find(&mut parent, v);
                if let Some(c) = comp_of.get(&r).and_then(|k| comps.get_mut(*k)) {
                    c.2.push(bi);
                }
            }
            None => constant_blocks.push(bi),
        }
    }
    // Column of each variable in the system being solved or analysed (usize::MAX outside it).
    let mut col = vec![usize::MAX; lay.n];
    // Only success matters to a status-only solve: a component LM cannot solve is left as soon
    // as the iteration stalls (see `STALL_ITERS`). It fails either way, and a failed solve
    // leaves the geometry as it was.
    let give_up = analysis == Analysis::StatusOnly;

    let mut iterations = 0;
    let mut continuations = 0;
    let mut folded: Vec<String> = Vec::new();
    let mut turned: Vec<String> = Vec::new();
    let mut turned_ids: Vec<String> = Vec::new();
    let mut walk_saved = false;
    let all_blocks = blocks;
    let oversized = |vars: &[usize]| vars.len() > MAX_COMPONENT_VARS;
    #[cfg(feature = "solver-profiling")]
    profiling::count(|c| {
        c.components = c.components.saturating_add(comps.len() as u64);
        c.oversized_components = c.oversized_components.saturating_add(comps.iter().filter(|(_, v, b)| !b.is_empty() && oversized(v)).count() as u64);
        c.constructed_variables = c.constructed_variables.saturating_add(constructed.iter().filter(|v| **v).count() as u64);
    });
    let blocks_of = |bis: &mut dyn Iterator<Item = usize>| -> Vec<(Block, Vec<usize>)> {
        bis.filter_map(|bi| all_blocks.get(bi).map(|(b, v)| (copy_block(b), v.clone()))).collect()
    };
    for (_, vars, bis) in &comps {
        if bis.is_empty() || oversized(vars) {
            continue;
        }
        let sub = blocks_of(&mut bis.iter().copied());
        let start: Vec<f64> = vars.iter().filter_map(|v| x.get(*v).copied()).collect();
        let mut residual = max_abs(&system(sk, &lay, &sub, &mut x, false).0);
        // Already solved (by the seed, or before): nothing to iterate.
        if !(residual < TOL) {
            columns(&mut col, vars, vars);
            // What the seed constructed and the constraints pin down stays where the seed put it
            // (see `pinned`); LM solves the rest with those values as constants.
            let (mut pinned_failed, mut solved) = (false, false);
            if vars.iter().any(|v| constructed.get(*v).copied().unwrap_or(false)) {
                let candidate = |v: usize| constructed.get(v).copied().unwrap_or(false);
                let pin = pinned(sk, &lay, &sub, vars, &mut x, &candidate, Pin::Verified);
                if pin.contains(&true) {
                    let rest = unpinned(vars, &pin, None);
                    let rest_blocks = blocks_reading(&sub, &rest);
                    columns(&mut col, &rest, vars);
                    let (its, r) = if rest.is_empty() { (0, 0.0) } else { lm_in(sk, &lay, &rest_blocks, &rest, &mut x, &col, budget, give_up) };
                    iterations += its;
                    residual = r;
                    solved = residual < ACCEPT;
                    if solved && !rest.is_empty() {
                        residual = residual.min(polish(sk, &lay, &rest_blocks, &rest, &mut x, &col, residual, budget));
                    }
                    if !solved {
                        // The rest cannot be solved with the pinned values: the whole component is.
                        for (&v, s0) in vars.iter().zip(&start) {
                            if let Some(s) = x.get_mut(v) {
                                *s = *s0;
                            }
                        }
                        columns(&mut col, vars, vars);
                        pinned_failed = true;
                    }
                }
            }
            // A seeded start can leave LM stuck where the plain start solves (a partly
            // constructed component): the seeded solution is kept whenever it solves, otherwise a
            // component the seed touched is solved again from where it would have started without
            // the seed. After a failed pinned solve, the whole component goes straight to that
            // start (the seeded one is where the pinned solve failed), or to its own start when
            // the seed did not move it.
            let reseeded = unseeded.as_ref().filter(|plain| vars.iter().any(|v| plain.get(*v).is_some_and(Option::is_some)));
            if !(solved || pinned_failed && reseeded.is_some()) {
                let (its, r) = lm_in(sk, &lay, &sub, vars, &mut x, &col, budget, give_up);
                iterations += its;
                residual = r;
            }
            if !(residual < ACCEPT)
                && let Some(plain) = reseeded
            {
                #[cfg(feature = "solver-profiling")]
                profiling::count(|c| c.plain_start_retries = c.plain_start_retries.saturating_add(1));
                for (&v, s0) in vars.iter().zip(&start) {
                    if let Some(s) = x.get_mut(v) {
                        *s = plain.get(v).copied().flatten().unwrap_or(*s0);
                    }
                }
                let (its, r) = lm_in(sk, &lay, &sub, vars, &mut x, &col, budget, give_up);
                iterations += its;
                residual = r;
            }
            // A status-only solve is polished too: it places the geometry as a full one (a drag
            // keeps what it places). A pinned solve that succeeded was polished above, with its
            // pins.
            if residual < ACCEPT && !solved {
                columns(&mut col, vars, vars);
                residual = residual.min(polish(sk, &lay, &sub, vars, &mut x, &col, residual, budget));
            }
        }
        // Continuation (below) solves the whole component: the pinned values belong to the new
        // values, not to the ones it steps through.
        columns(&mut col, vars, vars);
        // After an edit of driving values from a solved state, a component the one-jump solve
        // left unsolved, or turned over (an orientation of that state flipped), is solved by
        // continuation from there. Its result replaces the one-jump result only when it solves
        // and keeps every orientation; a solved result that still flips one is refused.
        let mut edit = old_values.and_then(|old| ValueEdit::of(&State { sk, lay: &lay, x: &x0 }, &sub, old));
        let mut report_flips = false;
        // A line that came out the other way round may hide a side that changed: both signs
        // turned, so nothing shows. Only the walk can tell.
        let reversed = |edit: &ValueEdit, from: &[f64], to: &[f64]| {
            turned_lines(&edit.dirs(&State { sk, lay: &lay, x: from }), &edit.dirs(&State { sk, lay: &lay, x: to })).contains(&true)
        };
        let held = edit.as_ref().is_some_and(|edit| edit.holds(residual, &State { sk, lay: &lay, x: &x }));
        // The one-jump result of an edit with lines must also reach its values by the straight
        // way (the reach test), which asks one more solve: only when nothing else asks for the walk.
        let plainly =
            edit.as_ref().is_some_and(|edit| held && !reversed(edit, &x0, &x) && edit.keeps_signs(&edit.signs(), &State { sk, lay: &lay, x: &x }));
        let reached = !plainly
            || edit.as_ref().is_none_or(|edit| {
                let mut runs = 0;
                !edit.has_lines()
                    || !edit.continuable()
                    || reach_ok(sk, &lay, &sub, vars, &col, edit, (&x0, 0.0), (&x, 1.0), &edit.signs(), &mut runs)
            });
        let asked = edit.is_some() && (!plainly || !reached);
        let mut walked: Option<bool> = None;
        if let Some(edit) = &mut edit
            && asked
            && edit.starts_solved(&State { sk, lay: &lay, x: &x0 }, &sub)
        {
            if edit.continuable() {
                continuations += 1;
                // This component's variables restart from the previous state; the components
                // solved before it keep their solutions (LM here touches only `vars`).
                let mut start = x.clone();
                for &v in vars {
                    if let (Some(s), Some(s0)) = (start.get_mut(v), x0.get(v)) {
                        *s = *s0;
                    }
                }
                // The walk that follows each line first; where it does not arrive, as before it.
                let mut from = start.clone();
                // Only points reached from fixed things one by one are followed: with another
                // moved point, today's result stays.
                let covered = covered_points(&State { sk, lay: &lay, x: &x0 }, &sub, &edit.orients);
                let moved_free = (0..sk.points.len()).any(|i| {
                    let (a, b) = (State { sk, lay: &lay, x: &x0 }.p(i), State { sk, lay: &lay, x: &x }.p(i));
                    lay.pvar.get(i).copied().flatten().is_some_and(|v| vars.contains(&v))
                        && a.dist(b) > 1e-6
                        && !covered.get(i).copied().unwrap_or(false)
                });
                // The walk that follows the lines spends an allowance of its own, whether it
                // arrives or not: the edit's allowance is as it was, for the way before it and for
                // the components after it.
                let edit_before = budget.numeric_left();
                if let (Some(cap), Some(own)) = (edit_before, walk_allowance.numeric_left())
                    && own > cap
                {
                    walk_allowance = walk_allowance.with_numeric(cap);
                }
                #[cfg(test)]
                let before_walk = walk_allowance;
                let (its, mut done) =
                    if moved_free { (0, false) } else { continue_values(sk, &lay, &sub, vars, &col, &mut from, edit, &mut walk_allowance, true) };
                iterations += its;
                walked = Some(done);
                #[cfg(test)]
                follow_override::note_walk(follow_override::Walked {
                    held,
                    arrived: done,
                    edit_before,
                    edit_after: budget.numeric_left(),
                    spent: before_walk.numeric_left().unwrap_or(0).saturating_sub(walk_allowance.numeric_left().unwrap_or(0)),
                });
                // The walk arrived where the one jump did not hold: would the way before the walk have
                // solved it, with every orientation kept? Asked of a copy of the allowance.
                if done && !held {
                    let passed = edit.passed.clone();
                    let mut probe = start.clone();
                    let mut spare = *budget;
                    let (_, mut old) = continue_values(sk, &lay, &sub, vars, &col, &mut probe, edit, &mut spare, false);
                    if !old {
                        let (_, r) = lm_in(sk, &lay, &sub, vars, &mut probe, &col, &mut spare, false);
                        old = edit.holds(r, &State { sk, lay: &lay, x: &probe });
                    }
                    let mut kept = old && edit.flipped(&State { sk, lay: &lay, x: &probe }).next().is_none();
                    if !kept {
                        // The way before the walk ends as the walk's does: with the symmetry lengths
                        // kept, which can solve what it left or turn back what it had turned.
                        let mut ends = old_way_end(old, probe, &x);
                        let (_, again) = keep_symmetry_lengths(sk, &lay, &sub, vars, &mut ends, &x0, &col, Some(&*edit), &mut spare, give_up);
                        kept = again.is_some() && edit.flipped(&State { sk, lay: &lay, x: &ends }).next().is_none();
                    }
                    edit.passed = passed;
                    walk_saved |= !kept;
                }
                if !done && !held {
                    #[cfg(test)]
                    follow_override::note_fallback(edit_before, budget.numeric_left());
                    from = start;
                    let (its, d) = continue_values(sk, &lay, &sub, vars, &col, &mut from, edit, budget, false);
                    iterations += its;
                    done = d;
                    if !done {
                        // The last sub-step's solution, solved for the new values in one jump.
                        let (its, r) = lm_in(sk, &lay, &sub, vars, &mut from, &col, budget, false);
                        iterations += its;
                        done = edit.holds(r, &State { sk, lay: &lay, x: &from });
                    }
                }
                if done {
                    x = from;
                    residual = 0.0;
                }
            }
            report_flips = true;
        }
        let (its, kept) = keep_symmetry_lengths(sk, &lay, &sub, vars, &mut x, &x0, &col, edit.as_ref(), budget, give_up);
        iterations += its;
        if let Some(r) = kept {
            residual = r;
        }
        // After the symmetry lengths are kept, so what is named is the state that is returned:
        // a line that came out turned round (kept from the one-jump solve, or turned by the walk),
        // and the line that came nearest to zero where the walk was asked for and did not arrive,
        // are named: the edit is not refused, but the sketch should be looked at.
        if let Some(edit) = &edit
            && residual < ACCEPT
            && edit.has_lines()
        {
            let now = State { sk, lay: &lay, x: &x };
            let was = State { sk, lay: &lay, x: &x0 };
            let names = |ls: Vec<usize>| ls.into_iter().filter_map(|l| sk.curves.get(l).map(|c| c.id.clone())).collect::<Vec<_>>();
            // Turned at the end, or turned or taken through zero on the way (whatever its first
            // and last directions), and, where the walk was asked for and did not arrive, every
            // line it was asked about.
            let at_end = turned_lines(&edit.dirs(&was), &edit.dirs(&now));
            let on_the_way = |i: usize| walked == Some(true) && edit.passed.get(i).copied().unwrap_or(false);
            let unfinished = walked == Some(false);
            let mut lines: Vec<usize> = edit
                .orients
                .iter()
                .enumerate()
                .zip(at_end)
                .filter_map(|((i, (o, ..)), t)| base_line(*o).filter(|_| t || on_the_way(i) || unfinished))
                .collect();
            lines.sort_unstable();
            lines.dedup();
            for name in names(lines) {
                let text = SolveReport::turned_warning(&name);
                if !turned.contains(&text) {
                    turned.push(text);
                }
                if !turned_ids.contains(&name) {
                    turned_ids.push(name);
                }
            }
        }
        if report_flips
            && residual < ACCEPT
            && let Some(edit) = &edit
        {
            let now = State { sk, lay: &lay, x: &x };
            for ci in edit.flipped(&now) {
                if let Some(c) = sk.constraints.get(*ci)
                    && !folded.contains(&c.id)
                {
                    folded.push(c.id.clone());
                }
            }
        }
    }

    left_out.place(sk, &lay, &mut x);
    // A cancelled solve's report is not shown: it only says whether it solved.
    let analysis = if cancelled() { Analysis::StatusOnly } else { analysis };
    // Final residuals and analysis, component by component (the Jacobian is block diagonal:
    // its rank is the sum of the components' ranks).
    #[cfg(feature = "solver-profiling")]
    let _analysis_timer = profiling::timer(Phase::Analysis);
    let mut max_residual = left_out.implied_residual(sk, &lay, &mut x);
    let mut failing: Vec<String> = Vec::new();
    let mut det = vec![false; lay.n];
    let mut rank = if analysis == Analysis::StatusOnly { 0 } else { left_out.settle_constant(&lay, &mut det) };
    let mut redundant: Vec<String> = Vec::new();
    let mut degenerate = false;
    // Tangents whose touch-free form is violated (or whose round curve collapsed): named in
    // `failing` only when the sketch failed anyway, so a sketch inside the acceptance tolerance
    // is never `Solved` with a constraint in `failing`.
    let mut named: Vec<String> = Vec::new();
    // A component too large to solve is a failure, not an allocation.
    // The largest such component: the report gives its size, and the group advice only when it
    // holds a group.
    let largest = comps.iter().filter(|(_, vars, bis)| !bis.is_empty() && oversized(vars)).max_by_key(|(_, vars, _)| vars.len());
    let too_large = largest.map(|(_, vars, _)| vars.len());
    if too_large.is_some() {
        max_residual = f64::MAX;
    }
    let oversized_group = largest.is_some_and(|(_, _, bis)| {
        bis.iter().any(|bi| {
            matches!(all_blocks.get(*bi), Some((Block::Frame { .. } | Block::FrameLength { .. } | Block::FrameRadius { .. } | Block::Carried(_), _)))
        })
    });
    let mut check = |r: &[f64], owner: &[usize], blocks: &[(Block, Vec<usize>)], failing: &mut Vec<String>| {
        max_residual = max_residual.max(max_abs(r));
        for (row, v) in r.iter().enumerate() {
            if !(v.abs() < ACCEPT)
                && let Some((Block::User(ci, _) | Block::TangentAt(ci, _, _), _)) = owner.get(row).and_then(|bi| blocks.get(*bi))
                && let Some(c) = sk.constraints.get(*ci)
                && !failing.contains(&c.id)
            {
                failing.push(c.id.clone());
            }
        }
    };
    // The pose the analysis reads: the sketch's own, with the centres of the arcs that lie on
    // their chord a little off them. The radius of such an arc is at a turning point, where it
    // does not change, to first order, when the centre moves off the chord: a dimension on it
    // adds no rank there.
    let mut lifted = lifted_pose(sk, &lay, &x);
    for (_, vars, bis) in &comps {
        if oversized(vars) {
            continue;
        }
        let sub = blocks_of(&mut bis.iter().copied());
        if sub.is_empty() {
            continue;
        }
        let (r, _, owner) = system(sk, &lay, &sub, &mut x, false);
        check(&r, &owner, &sub, &mut failing);
        // A tangency read at its touch point can hold there while the curves are not tangent (the
        // touch point is not on the line, or not on the round curve): that failure is named by the
        // constraint that ties the point, and the tangent is named as well when the touch-free
        // form (distance from the centre equals the radius) is violated. A tangent whose round
        // curve has collapsed to a point holds trivially and is a degenerate answer: it fails.
        let now = State { sk, lay: &lay, x: &x };
        for (b, _) in &sub {
            let (Block::User(ci, k) | Block::TangentAt(ci, k, _)) = b else { continue };
            // An angle requires two directions. A nearly collapsed line can satisfy its
            // horizontal/vertical residual within tolerance while pointing anywhere, so
            // the angle alone must not turn that degenerate pose into a solved sketch.
            // Compare against the input length, so an already short reference still solves.
            let angular_lines = match **k {
                ConstraintKind::Angle { a, b, .. } => Some([a, b]),
                ConstraintKind::LineAngle { l, .. } => Some([l, l]),
                _ => None,
            };
            if angular_lines.is_some_and(|lines| {
                lines.iter().any(|&l| {
                    let (a, b) = now.line(l);
                    let original = match sk.curves.get(l).map(|c| &c.kind) {
                        Some(CurveKind::Line { a, b }) => sk.point(*a).zip(sk.point(*b)).map_or(1.0, |(a, b)| a.dist(b)),
                        _ => 1.0,
                    };
                    a.dist(b) < ACCEPT * original
                })
            }) {
                if let Some(c) = sk.constraints.get(*ci)
                    && !failing.contains(&c.id)
                {
                    failing.push(c.id.clone());
                }
                degenerate = true;
            }
            let ConstraintKind::Tangent { a: ta, b: tb } = **k else { continue };
            let Some(c) = sk.constraints.get(*ci) else { continue };
            let mut touch_free = Vec::new();
            if matches!(b, Block::TangentAt(..)) {
                residuals(&now, k, &mut touch_free);
            }
            let collapsed = [ta, tb].iter().any(|&cv| !now.is_line(cv) && !now.is_freeform(cv) && now.radius_of(cv) < ACCEPT);
            if (collapsed || touch_free.iter().any(|v| !(v.abs() < ACCEPT))) && !named.contains(&c.id) {
                named.push(c.id.clone());
            }
            degenerate |= collapsed;
        }
        if analysis == Analysis::StatusOnly {
            continue;
        }
        // The rank analysis runs on what `pinned` leaves: see there for why that is exact.
        let floating = bis.iter().all(|bi| !reads_constant.get(*bi).copied().unwrap_or(true));
        let pin = match vars.iter().copied().find(|v| lay.is_point(*v)) {
            Some(anchor) if floating => Pin::Floating(anchor),
            _ => Pin::Anchored,
        };
        let pose: &mut [f64] = match lifted.as_mut() {
            Some(v) => v,
            None => &mut x,
        };
        let pin_flags = pinned(sk, &lay, &sub, vars, &mut *pose, &|_| true, pin);
        let rest = unpinned(vars, &pin_flags, pin.anchor());
        columns(&mut col, &rest, vars);
        let reading = blocks_reading(&sub, &rest);
        let (_, j, _) = local_system(sk, &lay, &reading, &mut *pose, &col, rest.len());
        let reduced = Reduced::of(&j, 1e-7);
        let (rest_det, rest_rank) = if j.rows > 0 { reduced.determined() } else { (vec![false; rest.len()], 0) };
        let near = Nearby { blocks: &reading, rest: &rest, col: &col };
        let mut nearby = near.determined(sk, &lay, lifted.as_deref().unwrap_or(&x), &j, &rest_det, rest_rank, false);
        let comp_rank = pin_flags.iter().filter(|p| **p).count() + rest_rank;
        rank += comp_rank;
        // More rows than rank: some constraint may be implied by the others.
        if analysis == Analysis::Full && r.len() > comp_rank && vars.len() <= redundancy::MAX_REDUNDANCY_VARS {
            let (dependent, _) = redundancy::dependent_blocks(sk, &lay, &sub, vars, &mut x, lifted.as_deref_mut(), None);
            for ((b, _), d) in sub.iter().zip(dependent) {
                if d && let Some(c) = redundancy::block_constraint(b).and_then(|ci| sk.constraints.get(ci))
                    && !redundant.contains(&c.id)
                {
                    redundant.push(c.id.clone());
                }
            }
        }
        for (&v, pinned) in vars.iter().zip(&pin_flags) {
            let flag = match rest.binary_search(&v) {
                Ok(k) => rest_det.get(k).copied().unwrap_or(false),
                Err(_) => *pinned,
            };
            // A floating component's translation moves every point.
            let moves = matches!(pin, Pin::Floating(_)) && lay.is_point(v);
            if let Some(slot) = det.get_mut(v) {
                *slot = flag && !moves;
            }
        }
        // The group members left out that follow this component's axes: determined where its
        // freedoms leave them, here and (as below) a short way off this pose.
        let frames = left_out.in_component(&lay, vars);
        if !frames.is_empty() {
            let floating = matches!(pin, Pin::Floating(_));
            let (added, still_while_turning) = left_out.settle(
                &lay,
                &frames,
                floating,
                &carried::Pose { sk, reduced: &reduced, x: lifted.as_deref().unwrap_or(&x) },
                &col,
                rest.len(),
                &mut det,
            );
            rank += added;
            if nearby.is_none() && still_while_turning {
                nearby = near.determined(sk, &lay, lifted.as_deref().unwrap_or(&x), &j, &rest_det, rest_rank, true);
            }
            if let Some(n) = &nearby {
                left_out.unsettle(&lay, &frames, &carried::Pose { sk, reduced: &n.reduced, x: &n.x }, &col, rest.len(), &mut det);
            }
        }
        // This component's infinite-line points (#28843): one slides moving nothing when no row
        // reads its slide, here and a short way off this pose (along every freedom, so a row that
        // reads it only to second order is caught), and its line's offset there is fixed when
        // every freedom, here and there, leaves it. A floating component has no columns for its
        // anchor, whose slide is the translation along the line (no row reads that) less the
        // other points' slides: it slides moving nothing when theirs together move no row. Its
        // translation moves the line, so no offset of it is fixed.
        let here: Vec<(usize, usize, usize)> = vars.iter().filter_map(|&v| candidate_at.get(v).copied().flatten().map(|(p, l)| (p, l, v))).collect();
        if !here.is_empty() {
            let floating = matches!(pin, Pin::Floating(_));
            let base: &[f64] = lifted.as_deref().unwrap_or(&x);
            let in_rest = |var: usize| col.get(var).copied().filter(|c| *c < rest.len());
            // A pose a short way off this one, whether or not the rank analysis took one: a row
            // that reads a slide only to second order holds it there.
            let near_slide = if nearby.is_none() { near.determined(sk, &lay, base, &j, &rest_det, rest_rank, true) } else { None };
            let near_pose = nearby.as_ref().or(near_slide.as_ref());
            let near_rows = near_pose.map(|n| {
                let mut y = n.x.clone();
                let rows = local_system(sk, &lay, &reading, &mut y, &col, rest.len()).1;
                (rows, n.x.clone())
            });
            let mut poses: Vec<(&Mat, &[f64])> = vec![(&j, base)];
            if let Some((rows, at)) = &near_rows {
                poses.push((rows, at.as_slice()));
            }
            // The point's slide, and the line's direction at each pose. A slide some row reads is
            // only judged with a pose a short way off to hold it to second order; without one
            // (a component too large to step, say) it stays a freedom.
            // The residuals here, for a read slide's step below.
            let scale = vars.iter().filter_map(|v| base.get(*v)).fold(0.0_f64, |m, x| m.max(x.abs()));
            let mut at_base = base.to_vec();
            let here_residuals = system(sk, &lay, &reading, &mut at_base, false).0;
            let slides_at = |moved: &[usize], l: usize| {
                let cols: Vec<(usize, usize)> = moved.iter().filter_map(|&w| in_rest(w).zip(in_rest(w + 1))).collect();
                if cols.len() != moved.len() {
                    return false;
                }
                let read = cols.iter().any(|&(cx, cy)| (0..j.rows).any(|r| j.get(r, cx) != 0.0 || j.get(r, cy) != 0.0));
                if read && near_rows.is_none() {
                    return false;
                }
                let first_order = poses.iter().all(|(m, at)| {
                    let (a, b) = State { sk, lay: &lay, x: at }.line(l);
                    cad_geom::sketch::line_direction(a, b).is_some_and(|d| slide_moves_no_row(m, &cols, d))
                });
                // A row may read the slide at second order so weakly that the pose a short way
                // off barely sees it (a distance to a point far off, square across the line). The
                // points slid a real step along the line, half the gap between its own points,
                // leave every row's residual where it was only when no row reads the slide.
                first_order
                    && (!read || {
                        let (a, b) = State { sk, lay: &lay, x: base }.line(l);
                        let mut y = base.to_vec();
                        let slid = moved.iter().all(|&w| {
                            let p = Vec2::new(base.get(w).copied().unwrap_or(f64::NAN), base.get(w + 1).copied().unwrap_or(f64::NAN));
                            let Some(to) = cad_geom::sketch::slid_along(a, b, p) else { return false };
                            for (k, value) in [(w, to.x), (w + 1, to.y)] {
                                match y.get_mut(k) {
                                    Some(slot) => *slot = value,
                                    None => return false,
                                }
                            }
                            true
                        });
                        slid && {
                            let there = system(sk, &lay, &reading, &mut y, false).0;
                            there.len() == here_residuals.len()
                                && there.iter().zip(&here_residuals).all(|(r1, r0)| (r1 - r0).abs() <= 1e-9 * (1.0 + scale))
                        }
                    })
            };
            for &(p, l, v) in &here {
                let slide = if pin.anchor() == Some(v) {
                    // The other points of the component, each slid along the line.
                    let others: Vec<usize> = vars.iter().copied().filter(|w| *w != v && point_start.get(*w).copied().unwrap_or(false)).collect();
                    let points = vars.iter().filter(|w| lay.is_point(**w)).count();
                    (others.len() + 1) * 2 == points && slides_at(&others, l)
                } else {
                    slides_at(&[v], l)
                };
                if let Some(slot) = slides.get_mut(p) {
                    *slot = slide;
                }
                if !floating {
                    let (a, b) = State { sk, lay: &lay, x: base }.line(l);
                    let Some(d) = cad_geom::sketch::line_direction(a, b) else { continue };
                    let terms: Vec<(usize, f64)> =
                        [(in_rest(v), -d.y), (in_rest(v + 1), d.x)].into_iter().filter_map(|(c, k)| c.map(|c| (c, k))).collect();
                    let fixed = functional_fixed(&reduced, &terms) && near_pose.is_none_or(|n| functional_fixed(&n.reduced, &terms));
                    if let Some(slot) = offset_fixed.get_mut(p) {
                        *slot = fixed;
                    }
                }
            }
        }
        #[cfg(test)]
        {
            columns(&mut col, vars, vars);
            let (_, j, _) = local_system(sk, &lay, &sub, &mut x, &col, vars.len());
            let reduced: Vec<bool> = vars.iter().map(|v| det.get(*v).copied().unwrap_or(false)).collect();
            assert_dense_agrees(&j, comp_rank, &reduced);
        }
        // What the freedoms move a short way off this pose is not determined either.
        for (v, near) in rest.iter().zip(nearby.iter().flat_map(|n| &n.determined)) {
            if !near && let Some(slot) = det.get_mut(*v) {
                *slot = false;
            }
        }
    }
    let consts = blocks_of(&mut constant_blocks.iter().copied());
    if !consts.is_empty() {
        let (r, _, owner) = system(sk, &lay, &consts, &mut x, false);
        check(&r, &owner, &consts, &mut failing);
    }
    if degenerate {
        max_residual = max_residual.max(1.0);
    }
    // Weld the whole connected closure graph, preserving every immutable node.
    // Validate the actual prospective geometry before accepting a numerical solve.
    let has_periodic = sk.curves.iter().any(|c| matches!(c.kind, CurveKind::Spline { periodic: true, control: false, .. }));
    let periodic_positions = if has_periodic {
        let state = State { sk, lay: &lay, x: &x };
        let mut positions = (0..sk.points.len()).map(|i| state.p(i)).collect::<Vec<_>>();
        let mut parent = (0..positions.len()).collect::<Vec<_>>();
        for curve in &sk.curves {
            if let CurveKind::Spline { pts, periodic: true, control: false, .. } = &curve.kind
                && let (Some(a), Some(b)) = (pts.first(), pts.last())
                && *a < parent.len()
                && *b < parent.len()
            {
                union(&mut parent, *b, *a);
            }
        }
        let mut representatives = std::collections::BTreeMap::new();
        let mut valid = true;
        for i in 0..positions.len() {
            let root = find(&mut parent, i);
            if let Some(previous) = representatives.get(&root).copied() {
                let fixed = |p| lay.pvar.get(p).is_some_and(Option::is_none);
                if fixed(i) && fixed(previous) && positions[i] != positions[previous] {
                    valid = false;
                }
                if fixed(i) && !fixed(previous) {
                    representatives.insert(root, i);
                }
            } else {
                representatives.insert(root, i);
            }
        }
        for (i, position) in positions.iter_mut().enumerate() {
            if let Some(index) = representatives.get(&find(&mut parent, i)) {
                *position = state.p(*index);
            }
        }
        for curve in &sk.curves {
            if let CurveKind::Spline { pts, degree, periodic: true, control: false, .. } = &curve.kind {
                let points = pts.iter().map(|i| positions.get(*i).copied()).collect::<Option<Vec<_>>>();
                if *degree != 3 || points.as_ref().is_none_or(|p| crate::periodic::validate_periodic_points(p).is_err()) {
                    valid = false;
                }
            }
        }
        if !valid {
            max_residual = max_residual.max(1.0);
            None
        } else {
            Some(positions)
        }
    } else {
        None
    };
    let status = if max_residual < ACCEPT { SolveStatus::Solved } else { SolveStatus::Failed };
    if status == SolveStatus::Failed {
        for id in named {
            if !failing.contains(&id) {
                failing.push(id);
            }
        }
    }
    for id in &folded {
        if !failing.contains(id) {
            failing.push(id.clone());
        }
    }
    let use_x = if status == SolveStatus::Solved { &x } else { &x0 };
    // Write back.
    for (i, p) in sk.points.iter_mut().enumerate() {
        if let Some(v) = lay.pvar.get(i).copied().flatten() {
            p.pos = Vec2::new(use_x.get(v).copied().unwrap_or(p.pos.x), use_x.get(v + 1).copied().unwrap_or(p.pos.y));
        }
    }
    for (i, c) in sk.curves.iter_mut().enumerate() {
        if let (CurveKind::Circle { r, .. } | CurveKind::Ellipse { r, .. }, Some(v)) = (&mut c.kind, lay.rvar.get(i).copied().flatten()) {
            *r = use_x.get(v).copied().unwrap_or(*r).abs().max(1e-9);
        }
    }
    if status == SolveStatus::Solved
        && let Some(positions) = periodic_positions
    {
        for (point, position) in sk.points.iter_mut().zip(positions) {
            point.pos = position;
        }
    }
    if status == SolveStatus::Failed {
        for (ci, a_before, b_before, reversed) in orientation_before.into_iter().rev() {
            if let Some(curve) = sk.curves.get_mut(ci)
                && let CurveKind::Arc { a, b, .. } = &mut curve.kind
            {
                *a = a_before;
                *b = b_before;
                curve.reversed = reversed;
            }
        }
    }
    let vdet = |v: Option<usize>| v.is_none_or(|v| det.get(v).copied().unwrap_or(false));
    let pdet = |p: usize| match lay.pvar.get(p).copied().flatten() {
        Some(v) => vdet(Some(v)) && vdet(Some(v + 1)),
        None => true,
    };
    refresh_driven_dimensions(sk);
    // An infinite line is determined when, at each of its points, the point is or its line's
    // offset there is (#28843): where a point sliding moving nothing sits is no freedom.
    let line_point_det = |p: usize| pdet(p) || (slides.get(p).copied().unwrap_or(false) && offset_fixed.get(p).copied().unwrap_or(false));
    let (dof, point_determined, curve_determined) = match analysis {
        Analysis::Full | Analysis::Freedom => (
            lay.n.saturating_sub(rank),
            (0..sk.points.len()).map(pdet).collect(),
            sk.curves
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let infinite_line = c.infinite && matches!(c.kind, CurveKind::Line { .. });
                    let point = |p: usize| if infinite_line { line_point_det(p) } else { pdet(p) };
                    c.kind.point_ids().into_iter().all(point) && vdet(lay.rvar.get(i).copied().flatten())
                })
                .collect(),
        ),
        Analysis::StatusOnly => (0, Vec::new(), Vec::new()),
    };
    // Only a solved pose's rows hold the slides still (an angle, for one, does so at its value).
    let slid = slides.iter().filter(|s| **s).count();
    let sliding = if status == SolveStatus::Solved { slid.min(dof) } else { 0 };
    SolveReport {
        status,
        dof,
        sliding,
        iterations,
        max_residual: if max_residual.is_finite() { max_residual } else { f64::MAX },
        failing,
        folded,
        continuations,
        // A failed solve names no turn: its warning is its failure.
        turned: if status == SolveStatus::Solved { turned } else { Vec::new() },
        turned_lines: if status == SolveStatus::Solved { turned_ids } else { Vec::new() },
        walk_saved: status == SolveStatus::Solved && walk_saved,
        point_determined,
        curve_determined,
        redundant,
        oversized: too_large,
        oversized_group,
        wires: None,
    }
}

/// Geometry can also be finalized by feasible cursor motion, without another solve.
/// Both paths must measure reference dimensions from the pose they publish.
fn refresh_driven_dimensions(sk: &mut Sketch) {
    let fixed_lay =
        Layout { pvar: vec![None; sk.points.len()], rvar: vec![None; sk.curves.len()], n: 0, points: 0, slide: Vec::new(), heavy: Vec::new() };
    let measured: Vec<Option<f64>> =
        sk.constraints.iter().map(|c| if c.driven { measure(&State { sk, lay: &fixed_lay, x: &[] }, &c.kind) } else { None }).collect();
    for (c, m) in sk.constraints.iter_mut().zip(measured) {
        if let Some(v) = m
            && v.is_finite()
        {
            c.kind.set_value(v);
        }
    }
    // A driven offset's next refresh starts from the distance it was solved for.
    for c in &sk.constraints {
        if let ConstraintKind::OffsetDistance { output, value, reverse } = &c.kind
            && c.driven
            && value.is_finite()
            && value.abs() > 1e-9
            && let Some(offset) = sk.offsets.iter_mut().find(|o| o.owns_output(output))
        {
            offset.distance = if *reverse { -*value } else { *value };
        }
    }
    sk.keep_driven_spacings();
}

#[cfg(test)]
mod continuation_unit_tests {
    use super::*;

    #[test]
    fn angles_step_the_short_way_round() {
        let line = ConstraintKind::LineAngle { l: 0, value: 0.0 };
        let (old, new) = (179f64.to_radians(), (-179f64).to_radians());
        let half = value_at(&line, old, new, 0.5);
        assert!((half - 180f64.to_radians()).abs() < 1e-12, "{}", half.to_degrees());
        let first = value_at(&line, old, new, 1.0 / SUBSTEPS as f64);
        assert!((first - old).abs() < 2f64.to_radians() / 32.0, "a sixty-fourth of 2°, not of 358°");
        assert_eq!(value_at(&line, old, new, 1.0), new);
        let distance = ConstraintKind::Distance { p: 0, q: 1, value: 0.0 };
        assert_eq!(value_at(&distance, 10.0, 20.0, 0.5), 15.0);
    }

    #[test]
    fn a_sweep_changing_sign_is_not_stepped() {
        let sweep = ConstraintKind::ArcSweep { c: 0, value: 0.0 };
        assert!(!steppable(&sweep, 1.0, -1.0));
        assert!(steppable(&sweep, 1.0, 2.0));
        assert!(steppable(&ConstraintKind::LineAngle { l: 0, value: 0.0 }, 3.0, -3.0));
    }

    #[test]
    fn only_clear_orientations_are_kept() {
        // A triangle flat to solver noise has a side by the seed's test but none to keep.
        let mut sk = Sketch::new();
        let a = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(40.0, 0.0), None).unwrap();
        let c = sk.add_point(Vec2::new(20.0, 1e-6), None).unwrap();
        let lay =
            Layout { pvar: vec![None; sk.points.len()], rvar: vec![None; sk.curves.len()], n: 0, points: 0, slide: Vec::new(), heavy: Vec::new() };
        let turn = Orient::Turn([a, b, c]);
        let state =
            |sk: &Sketch| (orientation(&State { sk, lay: &lay, x: &[] }, turn), reference_orientation(&State { sk, lay: &lay, x: &[] }, turn));
        assert_eq!(state(&sk), (Some(1.0), None));
        sk.points[c].pos = Vec2::new(20.0, 0.1);
        assert_eq!(state(&sk), (Some(1.0), Some(1.0)));
        // A side offset well below its dimension's size is no reference either.
        let side = Orient::SideX(a, c, 20.0);
        sk.points[c].pos = Vec2::new(1e-6, 5.0);
        assert_eq!(reference_orientation(&State { sk: &sk, lay: &lay, x: &[] }, side), None);
    }

    #[test]
    fn offsets_have_a_side() {
        let mut sk = Sketch::new();
        let p = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let q = sk.add_point(Vec2::new(10.0, 5.0), None).unwrap();
        let r = sk.add_point(Vec2::new(0.0, 10.0), None).unwrap();
        let l = sk.add_line(Vec2::new(-5.0, -5.0), Vec2::new(5.0, -5.0), None, None, None).unwrap();
        let lay =
            Layout { pvar: vec![None; sk.points.len()], rvar: vec![None; sk.curves.len()], n: 0, points: 0, slide: Vec::new(), heavy: Vec::new() };
        let sign = |sk: &Sketch, o: Orient| orientation(&State { sk, lay: &lay, x: &[] }, o);
        let checks = [Orient::SideX(p, q, 10.0), Orient::SideY(p, q, 5.0), Orient::OfLine(q, l, 10.0), Orient::Turn([p, q, r])];
        let before: Vec<_> = checks.iter().map(|o| sign(&sk, *o)).collect();
        assert!(before.iter().all(Option::is_some), "{before:?}");
        // q mirrored through p and below the line: every side and the turn flip.
        sk.points[q].pos = Vec2::new(-10.0, -15.0);
        let after: Vec<_> = checks.iter().map(|o| sign(&sk, *o)).collect();
        for (b, a) in before.iter().zip(&after) {
            assert_eq!(b.zip(*a).map(|(b, a)| b == a), Some(false), "{before:?} {after:?}");
        }
        // On the line: no side to tell.
        sk.points[q].pos = Vec2::new(0.0, -5.0);
        assert_eq!(sign(&sk, Orient::OfLine(q, l, 10.0)), None);
    }
}

#[cfg(test)]
mod typed_dimension_tests {
    use super::*;
    use cad_geom::det::DetMath;

    #[test]
    fn failed_signed_sweep_restores_arc_orientation_and_coordinates() {
        let mut sk = Sketch::new();
        let c = sk.add_arc(Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), [Some(0), None, None], None).unwrap();
        let id = sk.add_constraint(ConstraintKind::ArcSweep { c, value: std::f64::consts::FRAC_PI_2 }, None).unwrap();
        sk.curves[c].fixed = true;
        assert!(solve(&mut sk).ok());
        let before = sk.curves.clone();
        let points = sk.points.clone();
        sk.constraints.iter_mut().find(|constraint| constraint.id == id).unwrap().kind.set_value(-std::f64::consts::FRAC_PI_2);
        assert!(!solve(&mut sk).ok());
        assert_eq!(sk.curves, before);
        assert_eq!(sk.points, points);
    }

    /// A constraint read on a curve of the wrong kind (a midpoint of a circle, pushed past
    /// validation) reads constants for it: its component is tied to them, not floating, and the
    /// pinned analysis agrees with the dense one (checked in every test solve).
    #[test]
    fn a_curve_read_as_another_kind_ties_its_component() {
        let mut sk = Sketch::new();
        let circle = sk.add_circle(Vec2::new(5.0, 5.0), 10.0, None, None).unwrap();
        let p = sk.add_point(Vec2::new(3.0, 1.0), None).unwrap();
        sk.constraints.push(crate::model::Constraint {
            id: "m".into(),
            kind: ConstraintKind::Midpoint { p, l: circle },
            param: None,
            driven: false,
            driven_param: None,
            text: None,
            tolerance: None,
            role: Default::default(),
            count: None,
        });
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        assert!(rep.point_determined[p], "the midpoint of the constant line: {rep:?}");
        assert_eq!(rep.dof, 3, "the circle's centre and radius: {rep:?}");
    }

    /// The middle of an arc is halfway along it, not the middle of its chord, for a short arc and
    /// for one of more than half a turn.
    #[test]
    fn a_point_at_the_middle_of_an_arc_sits_halfway_along_it() {
        let r = 10.0;
        for (end, middle_angle) in [(Vec2::new(0.0, 10.0), 45.0_f64), (Vec2::new(0.0, -10.0), 135.0)] {
            let mut sk = Sketch::new();
            let arc = sk.add_arc(Vec2::ZERO, Vec2::new(10.0, 0.0), end, [None, None, None], None).unwrap();
            sk.curves[arc].fixed = true;
            let p = sk.add_point(Vec2::new(3.0, 1.0), None).unwrap();
            sk.add_constraint(ConstraintKind::Midpoint { p, l: arc }, None).unwrap();
            let rep = solve(&mut sk);
            assert!(rep.ok(), "{rep:?}");
            let want = Vec2::new(r * middle_angle.to_radians().det_cos(), r * middle_angle.to_radians().det_sin());
            assert!(sk.points[p].pos.dist(want) < 1e-6, "{:?} should be {want:?}", sk.points[p].pos);
            assert!(rep.point_determined[p], "{rep:?}");
            assert_eq!(rep.dof, 0, "{rep:?}");
        }
    }

    /// The point keeps the middle when the arc changes: its radius is dimensioned afterwards.
    #[test]
    fn a_point_at_the_middle_of_an_arc_follows_its_radius() {
        let mut sk = Sketch::new();
        let arc = sk.add_arc(Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), [None, None, None], None).unwrap();
        let p = sk.add_point(Vec2::new(7.0, 7.0), None).unwrap();
        sk.add_constraint(ConstraintKind::Midpoint { p, l: arc }, None).unwrap();
        sk.curves[arc].fixed = false;
        sk.add_constraint(ConstraintKind::Radius { c: arc, value: 20.0 }, None).unwrap();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        let CurveKind::Arc { c, a, b } = sk.curves[arc].kind else { panic!("the curve is an arc") };
        let (centre, start, end) = (sk.points[c].pos, sk.points[a].pos, sk.points[b].pos);
        assert!((centre.dist(start) - 20.0).abs() < 1e-6, "radius 20: {}", centre.dist(start));
        let mut sweep = (end - centre).angle() - (start - centre).angle();
        while sweep <= 0.0 {
            sweep += std::f64::consts::TAU;
        }
        let half = (start - centre).angle() + sweep / 2.0;
        let want = centre + Vec2::new(20.0 * half.det_cos(), 20.0 * half.det_sin());
        assert!(sk.points[p].pos.dist(want) < 1e-5, "{:?} should be {want:?}", sk.points[p].pos);
    }

    #[test]
    fn a_status_only_solve_places_the_geometry_as_a_full_one() {
        let mut sk = Sketch::new();
        let l = sk.add_line(Vec2::ZERO, Vec2::new(10.0, 3.0), Some(0), None, None).unwrap();
        sk.add_constraint(ConstraintKind::LineAngle { l, value: 0.5 }, None).unwrap();
        let mut quick = sk.clone();
        let full = solve(&mut sk);
        let status = solve_with(&mut quick, &Hold::default(), None, Analysis::StatusOnly, None);
        assert!(full.ok() && status.ok());
        assert_eq!(quick, sk);
        assert_eq!(full.dof, 1, "the end slides along the line");
        assert_eq!((status.dof, status.point_determined.len(), status.curve_determined.len()), (0, 0, 0));
    }

    #[test]
    fn signed_dimensions_validate_kinds_values_and_survive_curve_removal() {
        let mut sk = Sketch::new();
        let l = sk.add_line(Vec2::ZERO, Vec2::new(10.0, 10.0), Some(0), None, None).unwrap();
        assert!(sk.add_constraint(ConstraintKind::ArcSweep { c: l, value: 1.0 }, None).is_err());
        assert!(sk.add_constraint(ConstraintKind::LineAngle { l, value: f64::NAN }, None).is_err());
        sk.add_constraint(ConstraintKind::LineAngle { l, value: -std::f64::consts::FRAC_PI_4 }, None).unwrap();
        assert!(solve(&mut sk).ok());
        let CurveKind::Line { a, b } = sk.curves[l].kind else { panic!("line") };
        let direction = sk.points[b].pos - sk.points[a].pos;
        assert!((direction.angle() + std::f64::consts::FRAC_PI_4).abs() < 1e-7);
        sk.remove_curves(&[l]);
        assert!(sk.constraints.is_empty());
    }

    /// One connected component is solved as a dense system, so its variable count sets the
    /// allocation: 10,000 chained points are 20,000 variables and a 3.2 GB matrix. The solve
    /// has to report failure instead of asking for the memory, because an allocation failure
    /// aborts the process where a failed solve does not.
    #[test]
    fn components_too_large_to_solve_fail_instead_of_allocating() {
        let mut sk = Sketch::new();
        let mut previous = 0;
        for i in 1..10_000 {
            let p = sk.add_point(Vec2::new(0.001 * i as f64, 0.0), None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: previous, q: p }, None).unwrap();
            previous = p;
        }
        let before = sk.points.clone();
        let t = std::time::Instant::now();
        let report = solve(&mut sk);
        assert_eq!(report.status, SolveStatus::Failed);
        // Geometry is left as it was.
        assert_eq!(sk.points, before);
        assert!(t.elapsed() < std::time::Duration::from_secs(10), "took {:?}", t.elapsed());
    }

    /// A sketch whose components each stay under the cap still solves.
    #[test]
    fn many_small_components_still_solve() {
        let mut sk = Sketch::new();
        for i in 0..200 {
            let a = sk.add_point(Vec2::new(i as f64, 0.0), None).unwrap();
            let b = sk.add_point(Vec2::new(i as f64, 5.0), None).unwrap();
            let l = sk.add_line_pts(a, b, None).unwrap();
            sk.add_constraint(ConstraintKind::Vertical { l }, None).unwrap();
        }
        assert!(solve(&mut sk).ok());
    }
}

#[cfg(test)]
mod touch_gap_tests {
    use super::touch_gap;
    use cad_geom::det::DetMath;

    /// #11535: an open curve that touches the other at its end (the gap y = 9t^2 - 8t^3 starts at
    /// zero with zero slope, and has its interior maximum 1.63 further on) has residual zero.
    #[test]
    fn an_open_curve_touching_at_its_end_has_no_residual() {
        let gaps: Vec<f64> = (0..=100).map(|i| f64::from(i) / 100.0).map(|t| 9.0 * t * t - 8.0 * t * t * t).collect();
        assert!(touch_gap(&gaps, false).abs() < 1e-12);
    }

    /// A crossing's zero, with a bigger extremum beside it, is not a touch.
    #[test]
    fn a_crossing_is_not_a_touch() {
        let gaps: Vec<f64> = (0..=100).map(|i| (f64::from(i) / 100.0 - 0.5) * 4.0 + 0.2 * (f64::from(i) / 8.0).det_sin()).collect();
        assert!(touch_gap(&gaps, false).abs() > 0.5);
    }
}

#[cfg(test)]
mod lift_unit_tests {
    use super::*;

    /// The fraction of an arc's own lift that the moved centre has to leave on every chord it
    /// lies on. The test states it here, and not with the solver's own constant, so that a
    /// change of that constant shows up here.
    const LEAVES: f64 = 1e-2;

    /// #21119: the lift of a centre that several arcs share has to leave every chord the centre
    /// lies on. The sum of the lifts can be parallel to one of the chords: the lifts of two arcs
    /// whose normals are opposite cancel along their chords, and the centre would stay on one of
    /// them, where the radius of the arc over it is at a turning point again.
    #[test]
    fn the_lift_of_a_shared_centre_leaves_every_chord() {
        // The centre at the origin: the first chord along the x axis (the radius 8), the second
        // from (-8, 6) to (8, -6) (the radius 10). The two chords are not perpendicular.
        let mut sk = Sketch::new();
        let centre = sk.add_point(Vec2::ZERO, None).unwrap();
        let a1 = sk.add_point(Vec2::new(8.0, 0.0), None).unwrap();
        let b1 = sk.add_point(Vec2::new(-8.0, 0.0), None).unwrap();
        let arc1 = sk.add_arc(Vec2::ZERO, Vec2::new(8.0, 0.0), Vec2::new(-8.0, 0.0), [Some(centre), Some(a1), Some(b1)], None).unwrap();
        let a2 = sk.add_point(Vec2::new(-8.0, 6.0), None).unwrap();
        let b2 = sk.add_point(Vec2::new(8.0, -6.0), None).unwrap();
        let arc2 = sk.add_arc(Vec2::ZERO, Vec2::new(-8.0, 6.0), Vec2::new(8.0, -6.0), [Some(centre), Some(a2), Some(b2)], None).unwrap();
        // Both arcs are sized, so both of them are lifted.
        sk.add_constraint(ConstraintKind::Radius { c: arc1, value: 8.0 }, None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c: arc2, value: 10.0 }, None).unwrap();
        let lay = layout(&sk, &Hold::default());
        let x = initial_x(&sk, &lay);
        let arcs = chord_arcs(&sk, &lay, &x);
        assert_eq!(arcs.len(), 2, "both arcs lie on their chord");
        let mut y = x.clone();
        lift_arc_centres(&lay, &mut y, &arcs);
        // The centre is off every chord it lies on.
        for a in &arcs {
            let v = lay.pvar.get(a.centre).copied().flatten().expect("the centre is a variable");
            let moved = Vec2::new(y[v], y[v + 1]);
            let distance = (moved - a.at).dot(a.off).abs();
            let want = LEAVES * a.radius * ARC_LIFT;
            assert!(distance >= want, "the centre is {distance} off the chord of the arc {}, not {want}", a.arc);
        }
    }

    /// Two arcs of one circle: the same chord line, on both sides of it. Their lifts cancel, and
    /// the first one is kept, so that the centre still leaves that line.
    #[test]
    fn the_lift_of_two_arcs_of_one_circle_keeps_the_first_one() {
        let mut sk = Sketch::new();
        let centre = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
        let a = sk.add_point(Vec2::new(20.0, 0.0), None).unwrap();
        let b = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
        let arc1 = sk.add_arc(Vec2::new(10.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(0.0, 0.0), [Some(centre), Some(a), Some(b)], None).unwrap();
        // The other half of the same circle: the same two ends, the other way round.
        let arc2 = sk.add_arc(Vec2::new(10.0, 0.0), Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), [Some(centre), Some(b), Some(a)], None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c: arc1, value: 10.0 }, None).unwrap();
        sk.add_constraint(ConstraintKind::Radius { c: arc2, value: 10.0 }, None).unwrap();
        let lay = layout(&sk, &Hold::default());
        let x = initial_x(&sk, &lay);
        let arcs = chord_arcs(&sk, &lay, &x);
        assert_eq!(arcs.len(), 2, "both arcs lie on their chord");
        let mut y = x.clone();
        lift_arc_centres(&lay, &mut y, &arcs);
        let v = lay.pvar.get(centre).copied().flatten().expect("the centre is a variable");
        let moved = Vec2::new(y[v], y[v + 1]);
        // The centre moved the way the first arc's lift moves it: off the chord, to the side the
        // first arc's material is not on.
        let first = &arcs[0];
        let want = first.at + first.off * (first.radius * ARC_LIFT);
        assert!((moved - want).len() < 1e-12, "the centre is at {moved:?}, not at {want:?}");
    }
}

#[cfg(test)]
mod touch_index_tests {
    use super::*;

    /// Exact pre-optimization `touch_point` + `contact_through_coincident` reference logic.
    fn touch_point_reference(sk: &Sketch, k: &ConstraintKind, on_curve: &[(usize, usize)]) -> Option<usize> {
        let ConstraintKind::Tangent { a, b } = *k else { return None };
        let ends = |c: usize| -> Vec<usize> {
            match sk.curves.get(c).map(|c| &c.kind) {
                Some(k) => k.ends().map(|(a, b)| vec![a, b]).unwrap_or_default(),
                None => Vec::new(),
            }
        };
        let (ea, eb) = (ends(a), ends(b));
        if let Some(p) = ea.iter().find(|p| eb.contains(p)) {
            return Some(*p);
        }
        let on = |p: usize, c: usize| on_curve.binary_search(&(p, c)).is_ok();
        if let Some(p) = ea.iter().find(|p| on(**p, b)).or_else(|| eb.iter().find(|p| on(**p, a))) {
            return Some(*p);
        }
        let n = sk.points.len();
        let free = |c: usize| sk.curves.get(c).is_some_and(|c| c.kind.is_freeform());
        let lying = |c: usize, ends: &[usize]| -> Vec<usize> {
            let mut v: Vec<usize> = ends.to_vec();
            if !free(c) {
                v.extend(on_curve.iter().filter(|(_, cc)| *cc == c).map(|(p, _)| *p));
                v.extend(sk.constraints.iter().filter(|k| !k.driven).filter_map(|k| match k.kind {
                    ConstraintKind::Midpoint { p, l } if l == c => Some(p),
                    _ => None,
                }));
            }
            v.retain(|p| *p < n);
            v
        };
        let (on_a, on_b) = (lying(a, &ea), lying(b, &eb));
        if on_a.is_empty() || on_b.is_empty() {
            return None;
        }
        let mut parent: Vec<usize> = (0..n).collect();
        for c in sk.constraints.iter().filter(|c| !c.driven) {
            if let ConstraintKind::Coincident { p, q } = c.kind
                && p != q
                && p < n
                && q < n
            {
                union(&mut parent, p, q);
            }
        }
        for &p in &on_a {
            let root = find(&mut parent, p);
            if let Some(&q) = on_b.iter().find(|q| find(&mut parent, **q) == root) {
                return Some(if free(a) {
                    p
                } else if free(b) || is_straight(sk, a) {
                    q
                } else {
                    p
                });
            }
        }
        None
    }

    /// Exact pre-optimization `arc_senses` reference logic.
    fn arc_senses_reference(sk: &Sketch, pos: &dyn Fn(usize) -> Vec2) -> Vec<ArcSense> {
        let swept: std::collections::BTreeSet<usize> = sk
            .constraints
            .iter()
            .filter(|c| !c.driven)
            .filter_map(|c| match c.kind {
                ConstraintKind::ArcSweep { c, .. } => Some(c),
                _ => None,
            })
            .collect();
        let arc = |i: usize| {
            sk.curves.get(i).is_some_and(|c| matches!(c.kind, CurveKind::Arc { .. }) && !c.fixed && c.link.is_none() && !swept.contains(&i))
        };
        let line = |i: usize| sk.curves.get(i).is_some_and(|c| matches!(c.kind, CurveKind::Line { .. }));
        let on_curve = points_on_curves(sk);
        let mut out: Vec<ArcSense> = Vec::new();
        for (ci, c) in sk.constraints.iter().enumerate().filter(|(_, c)| !c.driven) {
            let ConstraintKind::Tangent { a, b } = c.kind else { continue };
            let Some(p) = touch_point_reference(sk, &c.kind, &on_curve) else { continue };
            let (arc, line) = if arc(a) && line(b) {
                (a, b)
            } else if arc(b) && line(a) {
                (b, a)
            } else {
                continue;
            };
            let sense = tangent_sense(sk, pos, arc, line, p);
            let entry = match out.iter().position(|e| e.arc == arc) {
                Some(k) => k,
                None => {
                    let CurveKind::Arc { c, a, b } = sk.curves[arc].kind else { continue };
                    let sweep = ((pos(b) - pos(c)).angle() - (pos(a) - pos(c)).angle()).rem_euclid(std::f64::consts::TAU);
                    out.push(ArcSense { arc, sweep, lines: Vec::new() });
                    out.len() - 1
                }
            };
            if let Some(e) = out.get_mut(entry) {
                e.lines.push((line, p, ci, sense));
            }
        }
        out
    }

    fn arc_sense_bits(senses: &[ArcSense]) -> Vec<(usize, u64, Vec<(usize, usize, usize, Option<u64>)>)> {
        senses.iter().map(|e| (e.arc, e.sweep.to_bits(), e.lines.iter().map(|&(l, p, ci, s)| (l, p, ci, s.map(f64::to_bits))).collect())).collect()
    }

    #[test]
    fn touch_index_matches_reference_and_preserves_solve() {
        // 1. Laziness: when every tangency resolves by shared endpoint or end-on-curve, `TouchIndex` is never built.
        {
            let mut sk = Sketch::new();
            let p0 = sk.add_point(Vec2::new(0.0, 0.0), None).unwrap();
            let p1 = sk.add_point(Vec2::new(10.0, 0.0), None).unwrap();
            let p2 = sk.add_point(Vec2::new(15.0, 5.0), None).unwrap();
            let pc = sk.add_point(Vec2::new(10.0, 5.0), None).unwrap();
            let l_shared = sk.add_line(Vec2::ZERO, Vec2::new(10.0, 0.0), Some(p0), Some(p1), None).unwrap();
            let a_shared =
                sk.add_arc(Vec2::new(10.0, 5.0), Vec2::new(10.0, 0.0), Vec2::new(15.0, 5.0), [Some(pc), Some(p1), Some(p2)], None).unwrap();
            let c_end = sk.add_circle(Vec2::new(20.0, 5.0), 5.0, None, None).unwrap();
            let l_end = sk.add_line(Vec2::new(10.0, 10.0), Vec2::new(20.0, 10.0), None, None, None).unwrap();
            let CurveKind::Line { b: l_end_b, .. } = sk.curves[l_end].kind else { panic!("line") };
            sk.add_constraint(ConstraintKind::Tangent { a: l_shared, b: a_shared }, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: l_end_b, c: c_end }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l_end, b: c_end }, None).unwrap();
            let on_curve = points_on_curves(&sk);
            let mut index = None;
            for c in &sk.constraints {
                let got = touch_point(&sk, &c.kind, &on_curve, &mut index);
                let want = touch_point_reference(&sk, &c.kind, &on_curve);
                assert_eq!(got, want);
            }
            assert!(index.is_none(), "TouchIndex must stay unbuilt when no tangency needs contact_through_coincident");
        }

        // 2. Differential parity across circle-line, circle-circle, Coincident chains, Midpoint (active & driven),
        //    freeform Conic, large-fanout (>16 lying points on both curves), and multi-Arc `arc_senses`.
        {
            let mut sk = Sketch::new();

            // Circle-line touch-free (no contact point).
            let l_free = sk.add_line(Vec2::new(-5.0, 5.0), Vec2::new(5.0, 5.0), None, None, None).unwrap();
            let c_free = sk.add_circle(Vec2::new(0.0, 0.0), 5.0, None, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l_free, b: c_free }, None).unwrap();

            // Circle-line via Coincident chain (3-hop) + free point on circle.
            let l_chain = sk.add_line(Vec2::new(20.0, 5.0), Vec2::new(28.0, 5.0), None, None, None).unwrap();
            let CurveKind::Line { b: l_chain_b, .. } = sk.curves[l_chain].kind else { panic!("line") };
            let c_chain = sk.add_circle(Vec2::new(28.0, 0.0), 5.0, None, None).unwrap();
            let hop1 = sk.add_point(Vec2::new(28.0, 5.0), None).unwrap();
            let hop2 = sk.add_point(Vec2::new(28.0, 5.0), None).unwrap();
            let tp_chain = sk.add_point(Vec2::new(28.0, 5.0), None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: l_chain_b, q: hop1 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: hop1, q: hop2 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: hop2, q: tp_chain }, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: tp_chain, c: c_chain }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l_chain, b: c_chain }, None).unwrap();

            // Circle-circle via Coincident chain.
            let c_a = sk.add_circle(Vec2::new(50.0, 0.0), 5.0, None, None).unwrap();
            let c_b = sk.add_circle(Vec2::new(60.0, 0.0), 5.0, None, None).unwrap();
            let pa = sk.add_point(Vec2::new(55.0, 0.0), None).unwrap();
            let pm = sk.add_point(Vec2::new(55.0, 0.0), None).unwrap();
            let pb = sk.add_point(Vec2::new(55.0, 0.0), None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: pa, c: c_a }, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: pb, c: c_b }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: pa, q: pm }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: pm, q: pb }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: c_a, b: c_b }, None).unwrap();

            // Midpoint tangency (active) vs driven Midpoint & driven Coincident (must be ignored).
            let l_mid = sk.add_line(Vec2::new(80.0, 5.0), Vec2::new(96.0, 5.0), None, None, None).unwrap();
            let c_mid = sk.add_circle(Vec2::new(88.0, 0.0), 5.0, None, None).unwrap();
            let m_pt = sk.add_point(Vec2::new(88.0, 5.0), None).unwrap();
            sk.add_constraint(ConstraintKind::Midpoint { p: m_pt, l: l_mid }, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: m_pt, c: c_mid }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l_mid, b: c_mid }, None).unwrap();

            let l_drv = sk.add_line(Vec2::new(110.0, 5.0), Vec2::new(126.0, 5.0), None, None, None).unwrap();
            let c_drv = sk.add_circle(Vec2::new(118.0, 0.0), 5.0, None, None).unwrap();
            let m_drv = sk.add_point(Vec2::new(118.0, 5.0), None).unwrap();
            let m_drv_c = sk.add_point(Vec2::new(118.0, 5.0), None).unwrap();
            sk.add_constraint(ConstraintKind::Midpoint { p: m_drv, l: l_drv }, None).unwrap();
            sk.constraints.last_mut().unwrap().driven = true;
            sk.add_constraint(ConstraintKind::Coincident { p: m_drv, q: m_drv_c }, None).unwrap();
            sk.constraints.last_mut().unwrap().driven = true;
            sk.add_constraint(ConstraintKind::PointOnCurve { p: m_drv_c, c: c_drv }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l_drv, b: c_drv }, None).unwrap();

            // Freeform Conic: PointOnCurve on conic is ignored; endpoint tied by Coincident is found.
            let ca = sk.add_point(Vec2::new(140.0, 0.0), None).unwrap();
            let cb = sk.add_point(Vec2::new(150.0, 10.0), None).unwrap();
            let capex = sk.add_point(Vec2::new(145.0, 2.0), None).unwrap();
            let conic = sk.add_curve(CurveKind::Conic { a: ca, b: cb, apex: capex, rho: 0.5 }, None).unwrap();
            let l_conic = sk.add_line(Vec2::new(130.0, 0.0), Vec2::new(140.0, 0.0), None, None, None).unwrap();
            let CurveKind::Line { b: l_conic_b, .. } = sk.curves[l_conic].kind else { panic!("line") };
            let conic_mid = sk.add_point(Vec2::new(145.0, 4.0), None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: conic_mid, c: conic }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: l_conic_b, q: ca }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: conic, b: l_conic }, None).unwrap();

            // Large fanout (>16 points on both line and circle) exercising the HashMap fast-path + exact tie-breaking.
            let l_big = sk.add_line(Vec2::new(170.0, 5.0), Vec2::new(190.0, 5.0), None, None, None).unwrap();
            let c_big = sk.add_circle(Vec2::new(180.0, 0.0), 5.0, None, None).unwrap();
            let mut pts_l = Vec::new();
            let mut pts_c = Vec::new();
            for i in 0..20 {
                let pl = sk.add_point(Vec2::new(170.0 + f64::from(i), 5.0), None).unwrap();
                let pc = sk.add_point(Vec2::new(180.0 + f64::from(i) * 0.1, 5.0), None).unwrap();
                sk.add_constraint(ConstraintKind::PointOnCurve { p: pl, c: l_big }, None).unwrap();
                sk.add_constraint(ConstraintKind::PointOnCurve { p: pc, c: c_big }, None).unwrap();
                pts_l.push(pl);
                pts_c.push(pc);
            }
            // Tie two pairs so first-in-`on_a` and first-in-`on_b` tie-breaking is tested.
            sk.add_constraint(ConstraintKind::Coincident { p: pts_l[15], q: pts_c[17] }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: pts_l[5], q: pts_c[12] }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: pts_c[12], q: pts_c[3] }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l_big, b: c_big }, None).unwrap();

            // Multiple Arc-Line tangencies (shared end + Coincident chain + two lines on one arc).
            let a1 = sk.add_arc(Vec2::new(210.0, 5.0), Vec2::new(210.0, 0.0), Vec2::new(215.0, 5.0), [None, None, None], None).unwrap();
            let CurveKind::Arc { a: a1_s, b: a1_e, .. } = sk.curves[a1].kind else { panic!("arc") };
            let la1 = sk.add_line(Vec2::new(200.0, 0.0), Vec2::new(210.0, 0.0), None, Some(a1_s), None).unwrap();
            let la2 = sk.add_line(Vec2::new(215.0, 5.0), Vec2::new(215.0, 15.0), None, None, None).unwrap();
            let CurveKind::Line { a: la2_a, .. } = sk.curves[la2].kind else { panic!("line") };
            let a1_hop = sk.add_point(Vec2::new(215.0, 5.0), None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: a1_e, q: a1_hop }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: a1_hop, q: la2_a }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: la1, b: a1 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: a1, b: la2 }, None).unwrap();

            let a2 = sk.add_arc(Vec2::new(240.0, 5.0), Vec2::new(240.0, 0.0), Vec2::new(245.0, 5.0), [None, None, None], None).unwrap();
            let CurveKind::Arc { a: a2_s, .. } = sk.curves[a2].kind else { panic!("arc") };
            let lb1 = sk.add_line(Vec2::new(230.0, 0.0), Vec2::new(240.0, 0.0), None, Some(a2_s), None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: a2, b: lb1 }, None).unwrap();

            let on_curve = points_on_curves(&sk);
            let mut index = None;
            for c in &sk.constraints {
                let got = touch_point(&sk, &c.kind, &on_curve, &mut index);
                let want = touch_point_reference(&sk, &c.kind, &on_curve);
                assert_eq!(got, want, "touch_point mismatch on {:?}", c.kind);
                if let ConstraintKind::Tangent { a, b } = c.kind {
                    let rev = ConstraintKind::Tangent { a: b, b: a };
                    assert_eq!(
                        touch_point(&sk, &rev, &on_curve, &mut index),
                        touch_point_reference(&sk, &rev, &on_curve),
                        "touch_point mismatch on reversed {rev:?}"
                    );
                }
            }
            assert!(index.is_some(), "TouchIndex should be populated after coincident tangencies");
            assert_eq!(touch_point(&sk, &ConstraintKind::Tangent { a: l_drv, b: c_drv }, &on_curve, &mut index), None);
            assert_eq!(touch_point(&sk, &ConstraintKind::Tangent { a: l_big, b: c_big }, &on_curve, &mut index), Some(pts_c[3]));
            assert_eq!(touch_point(&sk, &ConstraintKind::Tangent { a: c_big, b: l_big }, &on_curve, &mut index), Some(pts_c[3]));
            assert_eq!(touch_point(&sk, &ConstraintKind::Tangent { a: conic, b: l_conic }, &on_curve, &mut index), Some(ca));
            assert_eq!(touch_point(&sk, &ConstraintKind::Tangent { a: l_conic, b: conic }, &on_curve, &mut index), Some(ca));

            let pos = |i: usize| sk.points.get(i).map(|p| p.pos).unwrap_or_default();
            let got_senses = arc_senses(&sk, &pos);
            let want_senses = arc_senses_reference(&sk, &pos);
            assert_eq!(got_senses.len(), 2);
            assert_eq!(got_senses[0].lines.len(), 2);
            assert_eq!(arc_sense_bits(&got_senses), arc_sense_bits(&want_senses));
        }

        // 3. End-to-end solve of all four tangency families together (DOF = 0, tight residuals).
        {
            let mut sk = Sketch::new();

            // (a) Circle-line via 2-hop Coincident chain.
            let l1 = sk.add_line(Vec2::new(0.0, 5.0), Vec2::new(8.02, 5.03), None, None, None).unwrap();
            let CurveKind::Line { a: l1a, b: l1b } = sk.curves[l1].kind else { panic!("line") };
            sk.points[l1a].fixed = true;
            sk.add_constraint(ConstraintKind::Horizontal { l: l1 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Length { l: l1, value: 8.0 }, None).unwrap();
            let m1 = sk.add_point(Vec2::new(8.01, 5.01), None).unwrap();
            let tp1 = sk.add_point(Vec2::new(7.99, 4.98), None).unwrap();
            let c1 = sk.add_circle(Vec2::new(8.03, -0.02), 5.0, None, None).unwrap();
            sk.add_constraint(ConstraintKind::Radius { c: c1, value: 5.0 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: l1b, q: m1 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: m1, q: tp1 }, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: tp1, c: c1 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l1, b: c1 }, None).unwrap();

            // (b) Circle-circle via 2-hop Coincident chain.
            let c2a = sk.add_circle(Vec2::new(30.0, 0.0), 5.0, None, None).unwrap();
            let CurveKind::Circle { c: cc2a, .. } = sk.curves[c2a].kind else { panic!("circle") };
            sk.points[cc2a].fixed = true;
            sk.add_constraint(ConstraintKind::Radius { c: c2a, value: 5.0 }, None).unwrap();
            let p2a = sk.add_point(Vec2::new(35.02, 0.01), None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: p2a, c: c2a }, None).unwrap();
            sk.add_constraint(ConstraintKind::HorizontalPoints { p: cc2a, q: p2a }, None).unwrap();
            let br2 = sk.add_point(Vec2::new(34.99, -0.02), None).unwrap();
            let p2b = sk.add_point(Vec2::new(35.01, 0.02), None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: p2a, q: br2 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: br2, q: p2b }, None).unwrap();
            let c2b = sk.add_circle(Vec2::new(40.03, -0.02), 5.0, None, None).unwrap();
            sk.add_constraint(ConstraintKind::Radius { c: c2b, value: 5.0 }, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: p2b, c: c2b }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: c2a, b: c2b }, None).unwrap();

            // (c) Midpoint tangency.
            let l3 = sk.add_line(Vec2::new(60.0, 5.0), Vec2::new(76.02, 5.03), None, None, None).unwrap();
            let CurveKind::Line { a: l3a, .. } = sk.curves[l3].kind else { panic!("line") };
            sk.points[l3a].fixed = true;
            sk.add_constraint(ConstraintKind::Horizontal { l: l3 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Length { l: l3, value: 16.0 }, None).unwrap();
            let mid3 = sk.add_point(Vec2::new(68.01, 5.02), None).unwrap();
            sk.add_constraint(ConstraintKind::Midpoint { p: mid3, l: l3 }, None).unwrap();
            let c3 = sk.add_circle(Vec2::new(68.03, -0.02), 5.0, None, None).unwrap();
            sk.add_constraint(ConstraintKind::Radius { c: c3, value: 5.0 }, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p: mid3, c: c3 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l3, b: c3 }, None).unwrap();

            // (d) Arc-Line tangent corner with Coincident contacts.
            let l4 = sk.add_line(Vec2::new(90.0, 0.0), Vec2::new(100.02, 0.01), None, None, None).unwrap();
            let CurveKind::Line { a: l4a, b: l4b } = sk.curves[l4].kind else { panic!("line") };
            sk.points[l4a].fixed = true;
            sk.add_constraint(ConstraintKind::Horizontal { l: l4 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Length { l: l4, value: 10.0 }, None).unwrap();
            let l5 = sk.add_line(Vec2::new(105.01, 5.02), Vec2::new(105.0, 15.0), None, None, None).unwrap();
            let CurveKind::Line { a: l5a, b: l5b } = sk.curves[l5].kind else { panic!("line") };
            sk.points[l5b].fixed = true;
            sk.add_constraint(ConstraintKind::Vertical { l: l5 }, None).unwrap();
            let a4 = sk.add_arc(Vec2::new(100.02, 5.01), Vec2::new(100.01, 0.02), Vec2::new(104.99, 5.01), [None, None, None], None).unwrap();
            let CurveKind::Arc { c: a4_c, a: a4_s, b: a4_e } = sk.curves[a4].kind else { panic!("arc") };
            sk.add_constraint(ConstraintKind::Coincident { p: l4b, q: a4_s }, None).unwrap();
            sk.add_constraint(ConstraintKind::Coincident { p: a4_e, q: l5a }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l4, b: a4 }, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: a4, b: l5 }, None).unwrap();

            let rep = solve(&mut sk);
            assert!(rep.ok(), "{rep:?}");
            assert_eq!(rep.dof, 0, "{rep:?}");
            assert!(rep.redundant.is_empty(), "{rep:?}");
            assert!(rep.failing.is_empty(), "{rep:?}");
            assert!(sk.center(c1).unwrap().dist(Vec2::new(8.0, 0.0)) < 1e-8);
            assert!(sk.center(c2b).unwrap().dist(Vec2::new(40.0, 0.0)) < 1e-8);
            assert!(sk.center(c3).unwrap().dist(Vec2::new(68.0, 0.0)) < 1e-8);
            assert!(sk.points[a4_c].pos.dist(Vec2::new(100.0, 5.0)) < 1e-8);
        }
    }

    #[test]
    #[ignore = "benchmark: run explicitly with -- --ignored --nocapture"]
    fn bench_sketch_solver_touch_point_scaling() {
        use std::time::Instant;

        let mut base = Sketch::new();
        let mut first_fixed = 0usize;

        // 250 circle-line tangency units with 2-hop Coincident chains (250 circles, 250 lines).
        for i in 0..250usize {
            let ox = (i % 25) as f64 * 40.0;
            let oy = (i / 25) as f64 * 40.0;
            let l = base.add_line(Vec2::new(ox - 8.0, oy + 5.0), Vec2::new(ox + 0.02, oy + 5.03), None, None, None).unwrap();
            let CurveKind::Line { a: la, b: lb } = base.curves[l].kind else { panic!("line") };
            base.points[la].fixed = true;
            if i == 0 {
                first_fixed = la;
            }
            base.add_constraint(ConstraintKind::Horizontal { l }, None).unwrap();
            base.add_constraint(ConstraintKind::Length { l, value: 8.0 }, None).unwrap();
            let mid = base.add_point(Vec2::new(ox + 0.01, oy + 5.02), None).unwrap();
            let tp = base.add_point(Vec2::new(ox - 0.01, oy + 4.98), None).unwrap();
            let c = base.add_circle(Vec2::new(ox + 0.03, oy - 0.02), 5.0, None, None).unwrap();
            base.add_constraint(ConstraintKind::Radius { c, value: 5.0 }, None).unwrap();
            base.add_constraint(ConstraintKind::Coincident { p: lb, q: mid }, None).unwrap();
            base.add_constraint(ConstraintKind::Coincident { p: mid, q: tp }, None).unwrap();
            base.add_constraint(ConstraintKind::PointOnCurve { p: tp, c }, None).unwrap();
            base.add_constraint(ConstraintKind::Tangent { a: l, b: c }, None).unwrap();
        }

        // 250 circle-circle tangency units with 2-hop Coincident chains (500 circles, 250 tangencies).
        for i in 0..250usize {
            let ox = (i % 25) as f64 * 40.0;
            let oy = ((i / 25) + 12) as f64 * 40.0;
            let c1 = base.add_circle(Vec2::new(ox, oy), 5.0, None, None).unwrap();
            let CurveKind::Circle { c: cc1, .. } = base.curves[c1].kind else { panic!("circle") };
            base.points[cc1].fixed = true;
            base.add_constraint(ConstraintKind::Radius { c: c1, value: 5.0 }, None).unwrap();
            let p1 = base.add_point(Vec2::new(ox + 5.02, oy + 0.01), None).unwrap();
            base.add_constraint(ConstraintKind::PointOnCurve { p: p1, c: c1 }, None).unwrap();
            base.add_constraint(ConstraintKind::HorizontalPoints { p: cc1, q: p1 }, None).unwrap();
            let bridge = base.add_point(Vec2::new(ox + 4.99, oy - 0.02), None).unwrap();
            let p2 = base.add_point(Vec2::new(ox + 5.01, oy + 0.02), None).unwrap();
            base.add_constraint(ConstraintKind::Coincident { p: p1, q: bridge }, None).unwrap();
            base.add_constraint(ConstraintKind::Coincident { p: bridge, q: p2 }, None).unwrap();
            let c2 = base.add_circle(Vec2::new(ox + 10.03, oy - 0.02), 5.0, None, None).unwrap();
            base.add_constraint(ConstraintKind::Radius { c: c2, value: 5.0 }, None).unwrap();
            base.add_constraint(ConstraintKind::PointOnCurve { p: p2, c: c2 }, None).unwrap();
            base.add_constraint(ConstraintKind::Tangent { a: c1, b: c2 }, None).unwrap();
        }

        let hold = Hold { points: vec![first_fixed], radii: Vec::new() };
        let iters = 10usize;
        let mut checksum = 0.0_f64;
        let t0 = Instant::now();
        for iter in 0..iters {
            let mut work = base.clone();
            let rep = if iter.is_multiple_of(2) { solve(&mut work) } else { solve_holding(&mut work, &hold) };
            assert!(rep.ok(), "iter {iter}: {rep:?}");
            assert_eq!(rep.dof, 0, "iter {iter}: {rep:?}");
            for p in &work.points {
                checksum += p.pos.x + p.pos.y;
            }
            for cv in &work.curves {
                if let CurveKind::Circle { r, .. } = cv.kind {
                    checksum += r;
                }
            }
        }
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1_000.0;
        println!(
            "bench_sketch_solver_touch_point_scaling: points={} curves={} constraints={} iters={} total_ms={:.3} per_solve_ms={:.3} checksum={:.9}",
            base.points.len(),
            base.curves.len(),
            base.constraints.len(),
            iters,
            elapsed_ms,
            elapsed_ms / iters as f64,
            checksum
        );
    }
}

#[cfg(test)]
mod spline_memo_tests {
    use super::*;

    /// From `seed`: a fit spline through 8 points with 12 points held on it and one at a share of
    /// its length, and a weighted control spline (a rational record) with 3 points held on it.
    fn splines(seed: u64) -> Sketch {
        let mut state = seed;
        let mut jitter = move || {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            ((state >> 11) as f64 / (1u64 << 53) as f64 - 0.5) * 0.02
        };
        let mut sk = Sketch::new();
        let fit =
            (0..8).map(|i| sk.add_point(Vec2::new(10.0 * f64::from(i), 6.0 * (0.6 * f64::from(i)).det_sin() + jitter()), None).unwrap()).collect();
        let s =
            sk.add_curve(CurveKind::Spline { pts: fit, control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
        for k in 0..12 {
            let at = point_along(&sk, s, (f64::from(k) + 0.5) / 12.0).unwrap();
            let p = sk.add_point(at + Vec2::new(jitter(), jitter()), None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p, c: s }, None).unwrap();
        }
        let p = sk.add_point(point_along(&sk, s, 0.3).unwrap(), None).unwrap();
        sk.add_constraint(ConstraintKind::PointAlong { p, c: s, at: 0.3 }, None).unwrap();
        let ctrl: Vec<Vec2> = (0..6).map(|i| Vec2::new(10.0 * f64::from(i), 30.0 + 5.0 * f64::from(i % 2) + jitter())).collect();
        let nurbs = crate::Nurbs { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 3.0, 3.0, 3.0], weights: vec![1.0, 2.0, 0.5, 1.5, 1.0, 1.0] };
        let on: Vec<Vec2> = [0.2, 0.5, 0.8].iter().map(|t| nurbs.point(&ctrl, 3, *t).unwrap()).collect();
        let pts = ctrl.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
        let w = sk
            .add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs), handles: Vec::new() }, None)
            .unwrap();
        for q in on {
            let p = sk.add_point(q + Vec2::new(jitter(), jitter()), None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p, c: w }, None).unwrap();
        }
        sk
    }

    fn bits(v: impl IntoIterator<Item = f64>) -> Vec<u64> {
        v.into_iter().map(f64::to_bits).collect()
    }

    /// #28655: every Jacobian (dense, local, sparse normal equations, a unit's gram) is the same
    /// bits as building every spline shape afresh, the code before the memo, on random poses and
    /// on one with a NaN, and the dense one builds far fewer shapes.
    #[test]
    fn jacobians_are_the_same_bits_building_far_fewer_spline_shapes() {
        for seed in 1..=3 {
            let mut sk = splines(seed);
            // A line tangent to the fit spline with no point shared reads the spline's polyline;
            // another to a control spline on the same points reads that one's, from the same values.
            let l = sk.add_line(Vec2::new(5.0, 7.0), Vec2::new(25.0, 7.0), None, None, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l, b: 0 }, None).unwrap();
            let pts = sk.curves[0].kind.point_ids();
            let c =
                sk.add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() }, None).unwrap();
            let l = sk.add_line(Vec2::new(5.0, -7.0), Vec2::new(25.0, -7.0), None, None, None).unwrap();
            sk.add_constraint(ConstraintKind::Tangent { a: l, b: c }, None).unwrap();
            let lay = layout(&sk, &Hold::default());
            let (blocks, _) = build_blocks(&sk, &lay, &points_on_curves(&sk));
            let col: Vec<usize> = (0..lay.n).collect();
            let assemble = |x: &[f64]| {
                let mut x = x.to_vec();
                spline_memo::tests::take();
                let (r, j, _) = system(&sk, &lay, &blocks, &mut x, true);
                let built = spline_memo::tests::take();
                let (lr, lj, _) = local_system(&sk, &lay, &blocks, &mut x, &col, lay.n);
                let mut sparse = SparseSystem::new(&blocks, &col, lay.n);
                let mut g = vec![0.0; lay.n];
                let whole = sparse.fill(&sk, &lay, &blocks, &mut x, &r, &mut g);
                let mut out = bits(r.iter().chain(&j.map(|j| j.data).unwrap_or_default()).chain(&lr).chain(&lj.data).copied());
                out.extend(bits(sparse.normal.vals.iter().chain(&g).copied()));
                out.push(u64::from(whole));
                for (b, vars) in &blocks {
                    for v in vars {
                        let mut gram = [0.0; 3];
                        let largest = accumulate(&sk, &lay, b, &[*v], &mut x, &mut gram);
                        out.extend(bits([largest, gram[0], gram[1], gram[2]]));
                    }
                }
                (out, built)
            };
            let start = initial_x(&sk, &lay);
            let mut nan = start.clone();
            nan[3] = f64::NAN;
            for x in [start, nan] {
                let (before, built_before) = spline_memo::tests::unmemoized(|| assemble(x.as_slice()));
                let (after, built_after) = assemble(x.as_slice());
                assert_eq!(before, after, "seed {seed}");
                println!("seed {seed}: a dense Jacobian built {built_after} spline shapes, {built_before} before");
                assert!(built_after * 4 <= built_before, "seed {seed}: {built_after} spline shapes built, {built_before} before");
            }
        }
    }

    /// #28655: a solve takes the same steps with the memo: the same points, bit for bit, and the
    /// same report.
    #[test]
    fn a_solve_on_splines_is_the_same_bits_with_the_memo() {
        for seed in 1..=3 {
            let base = splines(seed);
            let solved = || {
                let mut sk = base.clone();
                let report = solve(&mut sk);
                (bits(sk.points.iter().flat_map(|p| [p.pos.x, p.pos.y])), format!("{report:?}"))
            };
            spline_memo::tests::take();
            let before = spline_memo::tests::unmemoized(solved);
            let built_before = spline_memo::tests::take();
            let after = solved();
            let built_after = spline_memo::tests::take();
            assert_eq!(before, after, "seed {seed}");
            println!("seed {seed}: a solve built {built_after} spline shapes, {built_before} before");
            assert!(built_after < built_before, "seed {seed}: {built_after} spline shapes built, {built_before} before");
        }
    }

    /// Past its room the memo keeps no new shape (it is built each time) and still gives back the
    /// ones it kept.
    #[test]
    fn a_full_memo_builds_again_what_it_could_not_keep() {
        let _open = spline_memo::open();
        let builds = std::cell::Cell::new(0);
        let get = |i: u64| {
            spline_memo::shape(
                (0, 0, vec![i; 1 << 16]),
                |m| &mut m.poly,
                Vec::len,
                || {
                    builds.set(builds.get() + 1);
                    vec![Vec2::new(i as f64, 0.0)]
                },
            )
        };
        // Each key takes half the room: the first is kept, the second is not.
        for (i, built) in [(1, 1), (1, 1), (2, 2), (2, 3), (1, 3)] {
            assert_eq!(get(i), vec![Vec2::new(i as f64, 0.0)]);
            assert_eq!(builds.get(), built, "shape {i}");
        }
    }

    /// #28952 review: a rational record's knots and coordinates count against the memo's room,
    /// not only its key. On a weighted cubic of 100 controls, the keys of the 401 records one
    /// Jacobian builds fit in it and their payloads do not: with two points on the spline, the
    /// second point's block builds again the records the memo had no room for, with the same bits.
    #[test]
    fn rational_records_count_their_payload_against_the_room() {
        let n = 100;
        let ctrl: Vec<Vec2> = (0..n).map(|i| Vec2::new(f64::from(i), 3.0 * (0.3 * f64::from(i)).det_sin())).collect();
        let knots = (0..n + 4).map(|i| f64::from(i.clamp(3, n) - 3)).collect();
        let weights = (0..n).map(|i| if i % 2 == 0 { 1.0 } else { 1.5 }).collect();
        let nurbs = crate::Nurbs { knots, weights };
        let on: Vec<Vec2> = [0.3, 0.7].iter().map(|t| nurbs.point(&ctrl, 3, *t).unwrap()).collect();
        let mut sk = Sketch::new();
        let pts = ctrl.iter().map(|q| sk.add_point(*q, None).unwrap()).collect();
        let c = sk
            .add_curve(CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: Some(nurbs), handles: Vec::new() }, None)
            .unwrap();
        for q in on {
            let p = sk.add_point(q, None).unwrap();
            sk.add_constraint(ConstraintKind::PointOnCurve { p, c }, None).unwrap();
        }
        let lay = layout(&sk, &Hold::default());
        let (blocks, _) = build_blocks(&sk, &lay, &points_on_curves(&sk));
        let x = initial_x(&sk, &lay);
        let assemble = || {
            let (r, j, _) = system(&sk, &lay, &blocks, &mut x.clone(), true);
            bits(r.into_iter().chain(j.map(|j| j.data).unwrap_or_default()))
        };
        spline_memo::tests::take();
        let before = spline_memo::tests::unmemoized(assemble);
        let built_before = spline_memo::tests::take();
        let after = assemble();
        let built_after = spline_memo::tests::take();
        assert_eq!(before, after);
        // One record at the pose and two per control coordinate; the memo keeps only some.
        let records = 1 + 4 * 100;
        assert!(records < built_after && built_after < built_before, "{built_after} records built, {built_before} before, {records} distinct");
    }
}

/// #28656: LM tries each step in place on the component's own values, not on a copy of the
/// whole sketch's, and reuses its scratch from one attempt and one row to the next.
#[cfg(test)]
mod lm_buffer_tests {
    use super::*;

    /// A fixed-seed generator (xorshift64*).
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next_u64() % n as u64) as usize
        }

        /// A value in [-10, 10), now and then zero, non-finite or huge.
        fn value(&mut self) -> f64 {
            match self.below(12) {
                0..=2 => 0.0,
                3 => f64::NAN,
                4 => f64::INFINITY,
                5 => -1e300,
                _ => (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64 * 20.0 - 10.0,
            }
        }
    }

    fn bits(v: &[f64]) -> Vec<u64> {
        v.iter().map(|x| x.to_bits()).collect()
    }

    /// The old normal equations, which made a vector of each row's entries.
    fn normal_equations_before(j: &Mat, r: &[f64], n: usize, g: &mut [f64]) -> Mat {
        let mut a = Mat::zeros(n, n);
        for row in 0..j.rows {
            let ri = r.get(row).copied().unwrap_or(0.0);
            let nz: Vec<(usize, f64)> = (0..n).map(|li| (li, j.get(row, li))).filter(|(_, d)| *d != 0.0).collect();
            for &(li, di) in &nz {
                if let Some(gi) = g.get_mut(li) {
                    *gi += di * ri;
                }
                for &(lk, dk) in &nz {
                    a.add(li, lk, di * dk);
                }
            }
        }
        a
    }

    /// The old trial: a copy of every value, moved at the component's variables.
    fn trial_before(x: &[f64], vars: &[usize], step: &[f64]) -> Vec<f64> {
        let mut trial = x.to_vec();
        for (li, &v) in vars.iter().enumerate() {
            if let (Some(t), Some(s)) = (trial.get_mut(v), step.get(li)) {
                *t += s;
            }
        }
        trial
    }

    /// Zeros, NaN, infinities and a residual vector shorter than the rows: the same matrix and
    /// gradient bit for bit.
    #[test]
    fn normal_equations_match_the_old_ones_bit_for_bit() {
        let mut rng = Rng(0x2865_6001);
        for _ in 0..300 {
            let (rows, n) = (rng.below(9), 1 + rng.below(8));
            let mut j = Mat::zeros(rows, n);
            for d in &mut j.data {
                *d = rng.value();
            }
            let r: Vec<f64> = (0..rows.saturating_sub(rng.below(2))).map(|_| rng.value()).collect();
            let (mut g, mut g_before) = (vec![0.0; n], vec![0.0; n]);
            let a = normal_equations(&j, &r, n, &mut g);
            let before = normal_equations_before(&j, &r, n, &mut g_before);
            assert_eq!(bits(&a.data), bits(&before.data));
            assert_eq!(bits(&g), bits(&g_before));
        }
    }

    /// A step taken in place gives the old trial's values bit for bit and [`put_back`] the values
    /// before it: variables listed twice or past the end, steps shorter than the variables,
    /// non-finite values.
    #[test]
    fn a_step_in_place_is_the_old_trial_and_is_put_back_exactly() {
        let mut rng = Rng(0x2865_6002);
        let mut saved = Vec::new();
        for _ in 0..500 {
            let len = 1 + rng.below(40);
            let start: Vec<f64> = (0..len).map(|_| rng.value()).collect();
            let vars: Vec<usize> = (0..rng.below(12)).map(|_| rng.below(len + 3)).collect();
            let step: Vec<f64> = (0..vars.len().saturating_sub(rng.below(3))).map(|_| rng.value()).collect();
            let mut x = start.clone();
            take_step(&mut x, &vars, &step, &mut saved);
            assert_eq!(bits(&x), bits(&trial_before(&start, &vars, &step)));
            put_back(&mut x, &vars, &saved);
            assert_eq!(bits(&x), bits(&start));
        }
    }

    /// 300 separate corners of two lines, each held at 75° where it was drawn at 60°: LM solves
    /// each corner and its trials save the corner's 6 values, where a copy of the sketch's 1800
    /// values was made before.
    #[test]
    fn a_small_component_saves_its_own_values_not_the_sketch() {
        let mut sk = Sketch::new();
        for k in 0..300 {
            let (ox, oy) = (f64::from(k % 20) * 30.0, f64::from(k / 20) * 30.0);
            let a = sk.add_point(Vec2::new(ox, oy), None).unwrap();
            let b = sk.add_point(Vec2::new(ox + 10.0, oy), None).unwrap();
            let c = sk.add_point(Vec2::new(ox + 15.0, oy + 8.66), None).unwrap();
            let (l1, l2) = (sk.add_line_pts(a, b, None).unwrap(), sk.add_line_pts(b, c, None).unwrap());
            sk.add_constraint(ConstraintKind::Angle { a: l1, b: l2, value: 75f64.to_radians(), flip: false }, None).unwrap();
        }
        lm_trial_copies::take();
        let rep = solve(&mut sk);
        assert!(rep.ok(), "{rep:?}");
        let (saved, whole) = lm_trial_copies::take();
        assert!(saved >= 300 * 6, "every corner went to LM: saved {saved}");
        assert!(saved * 100 <= whole, "saved {saved}, whole sketch {whole}");
    }

    /// The probe of the walk keeps the symmetry lengths from the state the real path goes on from:
    /// the way before the walk's own result where it arrived, else the one-jump state, never the
    /// last state of a continuation that failed.
    #[test]
    fn the_way_before_the_walk_keeps_symmetry_lengths_from_the_state_the_real_path_uses() {
        use ConstraintKind::*;
        let mut sk = Sketch::new();
        let axis = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), None, None, None).unwrap();
        let (a0, a1) = sk.curves[axis].kind.ends().unwrap();
        sk.add_constraint(Fix { p: a0 }, None).unwrap();
        sk.add_constraint(Fix { p: a1 }, None).unwrap();
        let a = sk.add_line(Vec2::new(-3.0, 0.0), Vec2::new(-3.0, 10.0), None, None, None).unwrap();
        let b = sk.add_line(Vec2::new(3.0, 0.0), Vec2::new(3.0, 10.0), None, None, None).unwrap();
        let (start, _) = sk.curves[a].kind.ends().unwrap();
        sk.add_constraint(Fix { p: start }, None).unwrap();
        sk.add_constraint(Length { l: a, value: 10.0 }, None).unwrap();
        let angle = sk.constraints.len();
        sk.add_constraint(LineAngle { l: a, value: std::f64::consts::FRAC_PI_2 }, None).unwrap();
        sk.add_constraint(SymmetricLines { a, b, l: axis }, None).unwrap();
        assert!(solve(&mut sk).ok());
        let old = sk.driving_values();
        let lay = layout(&sk, &Hold::default());
        let x0 = initial_x(&sk, &lay);
        let turn = |sk: &mut Sketch| sk.constraints[angle].kind.set_value(60f64.to_radians());
        // Solved for the edit the mirrored line keeps its length; a state of the same turn where
        // the minimal step slid its ends across (the support turned, the line came out shorter).
        let mut whole = sk.clone();
        turn(&mut whole);
        assert!(solve_after_value_edit(&mut whole, &old).ok());
        let mut short = whole.clone();
        let (p, q) = short.curves[b].kind.ends().unwrap();
        let (from, to) = (short.points[p].pos, short.points[q].pos);
        short.points[q].pos = from + (to - from) * 0.8;
        let length = |sk: &Sketch| {
            let (p, q) = sk.curves[b].kind.ends().unwrap();
            sk.points[p].pos.dist(sk.points[q].pos)
        };
        assert!((length(&short) - 8.0).abs() < 1e-6 && (length(&whole) - 10.0).abs() < 1e-6, "{} {}", length(&short), length(&whole));
        let (short_x, whole_x) = (initial_x(&short, &lay), initial_x(&whole, &lay));
        // Where the way arrived the symmetry lengths are kept from its own result, else from the one-jump state.
        assert_eq!(old_way_end(true, short_x.clone(), &whole_x), short_x);
        assert_eq!(old_way_end(false, short_x.clone(), &whole_x), whole_x);
        let sub: Vec<(Block, Vec<usize>)> =
            whole.constraints.iter().enumerate().filter(|(_, c)| !c.driven).map(|(i, c)| (Block::User(i, &c.kind), Vec::new())).collect();
        let vars: Vec<usize> = (0..lay.n).collect();
        let col = vars.clone();
        let kept_from = |mut x: Vec<f64>| {
            let (_, r) = keep_symmetry_lengths(&whole, &lay, &sub, &vars, &mut x, &x0, &col, None, &mut Budget::full(), false);
            r
        };
        // From the shortened state the lengths are put back and the solve holds; from the one with
        // its lengths kept there is nothing to put back.
        assert!(kept_from(short_x.clone()).is_some(), "the shortened line's length is kept");
        assert!(kept_from(whole_x.clone()).is_none(), "nothing is shortened to keep");
        // So the two states differ in what the way before the walk accepts, and the choice decides.
        let chosen = |arrived: bool| kept_from(old_way_end(arrived, short_x.clone(), &whole_x)).is_some();
        assert!(chosen(true) && !chosen(false));
    }
}
