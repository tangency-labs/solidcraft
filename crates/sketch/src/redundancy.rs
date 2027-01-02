//! Redundant constraints: ones whose equations are already implied by the others where the
//! sketch is now (two rectangles sharing a side both say the side is vertical; a coincidence
//! between two corners that equal sizes already put together). They remove no degree of freedom
//! but they do not conflict either: the solver satisfies them along with the rest.
//!
//! The test is the Jacobian's: walking the rows in order (the curves' own relations, then the
//! constraints in the order they were added), a row that adds no rank to the rows before it is
//! dependent on them. A constraint none of whose rows add rank is redundant. Whether a
//! redundant constraint is consistent is a question of its residual (see
//! [`constraint_residual`]): zero where the other constraints hold means it is implied, not in
//! conflict.

use cad_geom::isolated::{Blocks, DEPENDENT, Direction, Isolated, Solution, dot, isolated};

use super::{ACCEPT, Block, Hold, Layout, State, block_residuals, build_blocks, columns, initial_x, layout, local_system, max_abs, points_on_curves};
use crate::linalg::{Mat, Reduced, solve as lin_solve};
use crate::model::Sketch;
#[cfg(feature = "solver-profiling")]
use crate::profiling::{self, Phase};
use crate::union_find::{find, union};

#[cfg(test)]
#[path = "redundancy_tests.rs"]
mod tests;

/// Variables in one component past which its constraints are not checked for redundancy: the
/// worst case is still dense, rows × rank × variables.
pub(super) const MAX_REDUNDANCY_VARS: usize = cad_geom::isolated::MAX_UNKNOWNS;
/// A constraint's residual (mm, or radians for angles) below which it holds.
pub const CONSISTENT: f64 = 1e-6;

/// The constraint a block stands for.
pub(super) fn block_constraint(b: &Block) -> Option<usize> {
    match b {
        Block::User(ci, _) | Block::TangentAt(ci, _, _) => Some(*ci),
        Block::Closure { .. }
        | Block::Arc { .. }
        | Block::EllipticalArc { .. }
        | Block::LeadIn(_)
        | Block::Frame { .. }
        | Block::FrameLength { .. }
        | Block::FrameRadius { .. }
        | Block::Carried(_)
        | Block::Offset(_)
        | Block::Pattern(_) => None,
    }
}

/// The blocks of one component as equations of its unknowns `vars`, for
/// [`cad_geom::isolated::isolated`]. `x` is the sketch's whole pose, the unknowns moved in it.
struct Equations<'s, 'a> {
    sk: &'s Sketch,
    lay: &'s Layout,
    blocks: &'s [(Block<'a>, Vec<usize>)],
    vars: &'s [usize],
    col: &'s [usize],
    x: Vec<f64>,
}

impl Blocks for Equations<'_, '_> {
    fn columns(&self, block: usize) -> Vec<usize> {
        self.blocks.get(block).iter().flat_map(|(_, vars)| vars).filter_map(|v| self.col.get(*v).copied()).collect()
    }

    fn residuals(&mut self, x: &[f64], blocks: &[usize]) -> Vec<Vec<f64>> {
        for (v, at) in self.vars.iter().zip(x) {
            if let Some(slot) = self.x.get_mut(*v) {
                *slot = *at;
            }
        }
        let state = State { sk: self.sk, lay: self.lay, x: &self.x };
        blocks
            .iter()
            .map(|b| {
                let mut out = Vec::new();
                if let Some((block, _)) = self.blocks.get(*b) {
                    block_residuals(&state, block, &mut out);
                }
                out
            })
            .collect()
    }
}

/// What the second derivatives close of the freedoms a solved component's Jacobian `j`
/// (`j.rows × vars.len()`) leaves, where a constraint is at a turning point: a point constrained to
/// a circle where it meets a line tangentially ([`cad_geom::isolated`]).
#[allow(clippy::too_many_arguments)]
pub(super) fn second_order_locks(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    col: &[usize],
    x: &[f64],
    r_here: &[f64],
    j: &Mat,
    owner: &[usize],
    reduced: &Reduced,
) -> Isolated {
    let at: Vec<f64> = vars.iter().map(|v| x.get(*v).copied().unwrap_or(0.0)).collect();
    let solution = Solution { x: &at, jacobian: &j.data, residuals: r_here, owner, accept: ACCEPT };
    isolated(&solution, &reduced.null_basis(), &mut Equations { sk, lay, blocks, vars, col, x: x.to_vec() })
}

/// Per block of `blocks` (in order, over the variables `vars`): whether every one of its rows
/// is a combination of the rows before it. With `support`, also for the block at that index
/// (when redundant) the earlier blocks its rows combine.
///
/// The blocks are judged in ONE basis, at ONE pose: the lifted one (see
/// [`super::lifted_pose`]) where the sketch has it, because there the geometry is well posed.
/// The radius of an arc that lies on its chord is at a turning point there and nowhere else, so
/// a dimension on it is judged against a row that says something.
///
/// One pose, one basis: each block is judged against the rows of the blocks before it, so two
/// poses would answer two different questions. The own pose and the lifted one disagree about
/// an arc that lies on its chord: at the own pose its radius row is empty, and the block after
/// it takes the rank the radius leaves; at the lifted one the radius takes that rank itself.
/// Intersecting the two answers marks neither block redundant, and the constraint the radius
/// and the arc's own geometry already imply (the centre on the chord) is not reported any
/// more.
pub(super) fn dependent_blocks(
    sk: &Sketch,
    lay: &Layout,
    blocks: &[(Block, Vec<usize>)],
    vars: &[usize],
    x: &mut [f64],
    lifted: Option<&mut [f64]>,
    support: Option<usize>,
) -> (Vec<bool>, Vec<usize>) {
    #[cfg(feature = "solver-profiling")]
    let _timer = {
        profiling::count(|c| c.redundancy_checks += 1);
        profiling::timer(Phase::Redundancy)
    };
    let mut col = vec![usize::MAX; lay.n];
    columns(&mut col, vars, vars);
    // The lifted pose: the arcs that lie on their chord have their centres off them there, so
    // their radius rows are rows, and the dimension on such an arc drives the sketch.
    let (r, j, owner, pose) = match lifted {
        None => {
            let (r, j, owner) = {
                #[cfg(feature = "solver-profiling")]
                let _timer = profiling::timer(Phase::RedundancyJacobian);
                local_system(sk, lay, blocks, x, &col, vars.len())
            };
            (r, j, owner, &*x)
        }
        Some(lifted) => {
            let (r, j, owner) = {
                #[cfg(feature = "solver-profiling")]
                let _timer = profiling::timer(Phase::RedundancyJacobian);
                local_system(sk, lay, blocks, lifted, &col, vars.len())
            };
            (r, j, owner, &*lifted)
        }
    };
    let (mut dependent, mut by) = classify_rows(&j, &owner, blocks.len(), support);
    if dependent.iter().any(|d| *d) && vars.len() <= MAX_REDUNDANCY_VARS {
        let reduced = Reduced::of(&j, 1e-7);
        let (_, first_order_rank) = reduced.determined();
        if first_order_rank < vars.len() && j.rows > first_order_rank {
            let locks = second_order_locks(sk, lay, blocks, vars, &col, pose, &r, &j, &owner, &reduced);
            for bi in locks.blocks {
                if let Some(slot) = dependent.get_mut(bi) {
                    *slot = false;
                }
            }
            if support.is_some_and(|t| !dependent.get(t).copied().unwrap_or(false)) {
                by.clear();
            }
        }
    }
    (dependent, by)
}

fn classify_rows(j: &Mat, owner: &[usize], block_count: usize, support: Option<usize>) -> (Vec<bool>, Vec<usize>) {
    #[cfg(feature = "solver-profiling")]
    let classification_timer = profiling::timer(Phase::RedundancyClassification);
    let n = j.cols;
    let row = |k: usize| -> &[f64] { j.data.get(k * n..(k + 1) * n).unwrap_or_default() };
    // Orthonormal directions of the independent rows so far, and those rows with their block.
    let mut q: Vec<Direction> = Vec::new();
    let mut basis: Vec<(Vec<f64>, usize)> = Vec::new();
    let mut has_rows = vec![false; block_count];
    let mut adds_rank = vec![false; block_count];
    let mut target_rows: Vec<Vec<f64>> = Vec::new();
    for k in 0..j.rows {
        let Some(&b) = owner.get(k) else { continue };
        let v = row(k);
        let norm = dot(v, v).sqrt();
        let mut w = v.to_vec();
        // A non-finite or zero norm cannot add rank, regardless of its projections. Skipping
        // those rows also keeps non-finite inputs out of the exact-zero sparse fast path.
        if norm.is_finite() && norm > 0.0 {
            // Twice, for the orthogonality lost to rounding. Preserve row/direction order.
            for _ in 0..2 {
                for qi in &q {
                    qi.remove_from(&mut w);
                }
            }
        }
        let left = dot(&w, &w).sqrt();
        if let Some(h) = has_rows.get_mut(b) {
            *h = true;
        }
        if norm.is_finite() && left.is_finite() && norm > 0.0 && left > DEPENDENT * norm {
            q.push(Direction::new(&w, left));
            // Original rows are used only by explanation queries, never ordinary reports.
            if support.is_some() {
                basis.push((v.to_vec(), b));
            }
            if let Some(a) = adds_rank.get_mut(b) {
                *a = true;
            }
        } else if Some(b) == support {
            target_rows.push(v.to_vec());
        }
    }
    let dependent: Vec<bool> = has_rows.iter().zip(&adds_rank).map(|(h, a)| *h && !*a).collect();
    #[cfg(feature = "solver-profiling")]
    drop(classification_timer);
    #[cfg(feature = "solver-profiling")]
    let _support_timer = profiling::timer(Phase::RedundancySupport);
    let mut by = Vec::new();
    if let Some(t) = support
        && dependent.get(t).copied().unwrap_or(false)
        && !basis.is_empty()
    {
        // The combination of the independent rows that gives each of the target's rows: the
        // least-squares solution of Bᵀ a = v, from (B Bᵀ) a = B v (B has full row rank).
        let m = basis.len();
        let mut g = Mat::zeros(m, m);
        for (r, (br, _)) in basis.iter().enumerate() {
            for (c, (bc, _)) in basis.iter().enumerate() {
                g.set(r, c, dot(br, bc));
            }
        }
        for v in &target_rows {
            let rhs: Vec<f64> = basis.iter().map(|(b, _)| dot(b, v)).collect();
            let Some(a) = lin_solve(g.clone(), rhs) else { continue };
            let big = a.iter().fold(0.0_f64, |m, x| m.max(x.abs()));
            for (ak, (_, b)) in a.iter().zip(&basis) {
                if ak.abs() > 1e-6 * big && !by.contains(b) {
                    by.push(*b);
                }
            }
        }
        by.sort_unstable();
    }
    (dependent, by)
}

/// How far the constraint at index `ci` is from holding where the sketch is now: its largest
/// residual (mm, or radians for angles). Zero for a constraint that holds, so a constraint that
/// removes no degree of freedom but holds is redundant, not conflicting. `None` for a driven
/// dimension (it constrains nothing) or an unknown index.
pub fn constraint_residual(sk: &Sketch, ci: usize) -> Option<f64> {
    let c = sk.constraints.get(ci).filter(|c| !c.driven)?;
    Some(kind_residual(sk, &c.kind))
}

/// [`constraint_residual`] of a constraint of kind `k` on the sketch's entities, whether or not
/// the sketch holds it.
pub fn kind_residual(sk: &Sketch, k: &crate::ConstraintKind) -> f64 {
    let ci = usize::MAX;
    let fixed =
        Layout { pvar: vec![None; sk.points.len()], rvar: vec![None; sk.curves.len()], n: 0, points: 0, slide: Vec::new(), heavy: Vec::new() };
    let on_curve = points_on_curves(sk);
    let b = match super::touch_point(sk, k, &on_curve, &mut None) {
        Some(p) => Block::TangentAt(ci, k, p),
        None => Block::User(ci, k),
    };
    let state = State { sk, lay: &fixed, x: &[] };
    let mut r = Vec::new();
    block_residuals(&state, &b, &mut r);
    // A tangency read at its touch point holds there when the curves only touch at a point that
    // is not on both: the touch-free form (distance from the centre equals the radius) shows a
    // violated tying constraint as well, so the larger of the two is the constraint's distance.
    if matches!(b, Block::TangentAt(..)) {
        super::residuals(&state, k, &mut r);
    }
    max_abs(&r)
}

/// The constraints (indices) that already determine what the constraint at index `ci` asks
/// for, where the sketch is now: the ones whose equations its own are a combination of. Empty
/// when it is not redundant (it removes a degree of freedom), or when its component is too
/// large to check.
pub fn determined_by(sk: &Sketch, ci: usize) -> Vec<usize> {
    let lay = layout(sk, &Hold::default());
    let mut x = initial_x(sk, &lay);
    let on_curve = points_on_curves(sk);
    let (blocks, constant) = build_blocks(sk, &lay, &on_curve);
    // The rows the solve reads: without the group members it leaves out, as it judged redundancy.
    let (blocks, _, _) = super::carried::carry(sk, &lay, blocks, constant);
    let Some(t) = blocks.iter().position(|(b, _)| block_constraint(b) == Some(ci)) else { return Vec::new() };
    let mut parent: Vec<usize> = (0..lay.n).collect();
    for (_, vars) in &blocks {
        if let Some(&first) = vars.first() {
            for &v in vars.iter().skip(1) {
                union(&mut parent, first, v);
            }
        }
    }
    let Some(root) = blocks.get(t).and_then(|(_, v)| v.first().copied()).map(|v| find(&mut parent, v)) else { return Vec::new() };
    let vars: Vec<usize> = (0..lay.n).filter(|v| find(&mut parent, *v) == root).collect();
    if vars.len() > MAX_REDUNDANCY_VARS {
        return Vec::new();
    }
    // The component's other blocks in order, then the constraint asked about.
    let mut order: Vec<usize> = (0..blocks.len())
        .filter(|bi| *bi != t && blocks.get(*bi).and_then(|(_, v)| v.first()).is_some_and(|v| find(&mut parent, *v) == root))
        .collect();
    order.push(t);
    let sub: Vec<(Block, Vec<usize>)> = order.iter().filter_map(|bi| blocks.get(*bi).map(|(b, v)| (super::copy_block(b), v.clone()))).collect();
    let mut lifted = super::lifted_pose(sk, &lay, &x);
    let (_, by) = dependent_blocks(sk, &lay, &sub, &vars, &mut x, lifted.as_deref_mut(), Some(sub.len().saturating_sub(1)));
    let mut out: Vec<usize> = by.iter().filter_map(|k| sub.get(*k).and_then(|(b, _)| block_constraint(b))).collect();
    out.sort_unstable();
    out.dedup();
    out
}
