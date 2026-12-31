//! Budgeted iterative merge sort and X-monotone sweep-line topology validation.
//!
//! Replaces `O(sum m_i^2)` self-intersection, `O(H^2 m^2)` loop separation, and
//! `O(H^2 m)` hole-containment checks with a single `O(E log E)` sweep using the
//! exact `orient` and `intersect` predicates from `super`.
//!
//! All algorithms are strictly iterative (no input-dependent recursion, keeping
//! `wasm32` stack usage O(1)) and charge every comparison and tree step to `Budget`.

use std::cmp::Ordering;

use super::arc::{self, ArcEdge};
use super::circle::{self, Circle};
use super::{
    in_box, intersect, orient, point_strictly_inside_prims, push, Bound, Budget, Invalid, LineEdge,
    Result, Vec2, UNCERTAIN,
};

/// Upper bound on AVL tree walk depth. An AVL tree of up to `MAX_INPUT_PIECES`
/// (8,192) edges has height at most 18; 64 guards against corrupted invariants
/// without ever triggering on valid trees.
const MAX_TREE_STEPS: usize = 64;

/// Stable, strictly iterative bottom-up merge sort charging every comparison and
/// element move to `budget`.
///
/// `strictly_before(a, b)` must return `Ok(true)` iff `a` strictly precedes `b`.
/// Propagates any `Err` (including `UNCERTAIN` or budget exhaustion) immediately.
pub(super) fn merge_sort<T: Copy>(
    items: &mut [T],
    budget: &mut Budget,
    mut strictly_before: impl FnMut(T, T) -> Result<bool>,
) -> Result<()> {
    let n = items.len();
    if n <= 1 {
        return Ok(());
    }
    let mut scratch = Vec::new();
    scratch
        .try_reserve_exact(n)
        .map_err(|_| Invalid("clipping allocation failed"))?;
    scratch.extend_from_slice(items);
    let mut width = 1usize;
    while width < n {
        let mut start = 0usize;
        while start < n {
            let mid = start.saturating_add(width).min(n);
            let end = mid.saturating_add(width).min(n);
            let mut left = start;
            let mut right = mid;
            let mut out = start;
            while left < mid && right < end {
                budget.work(1)?;
                let l = *items.get(left).ok_or(UNCERTAIN)?;
                let r = *items.get(right).ok_or(UNCERTAIN)?;
                if strictly_before(r, l)? {
                    *scratch.get_mut(out).ok_or(UNCERTAIN)? = r;
                    right += 1;
                } else {
                    *scratch.get_mut(out).ok_or(UNCERTAIN)? = l;
                    left += 1;
                }
                out += 1;
            }
            while left < mid {
                budget.work(1)?;
                let l = *items.get(left).ok_or(UNCERTAIN)?;
                *scratch.get_mut(out).ok_or(UNCERTAIN)? = l;
                left += 1;
                out += 1;
            }
            while right < end {
                budget.work(1)?;
                let r = *items.get(right).ok_or(UNCERTAIN)?;
                *scratch.get_mut(out).ok_or(UNCERTAIN)? = r;
                right += 1;
                out += 1;
            }
            start = end;
        }
        for (dst, &src) in items.iter_mut().zip(&scratch) {
            *dst = src;
        }
        width = width.saturating_mul(2);
    }
    Ok(())
}

/// Directed polygon edge oriented canonically for the X-monotone sweep.
#[derive(Clone, Copy)]
struct SweepEdge {
    loop_idx: usize,
    edge_idx: usize,
    loop_len: usize,
    /// Original directed start vertex (used for orientation/interior-side tests).
    a: Vec2,
    /// Original directed end vertex.
    b: Vec2,
    /// Left endpoint (or bottom endpoint when `vertical` is true).
    lo: Vec2,
    /// Right endpoint (or top endpoint when vertical).
    hi: Vec2,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum EventKind {
    Start = 0,
    Vertical = 1,
    End = 2,
}

#[derive(Clone, Copy)]
struct SweepEvent {
    x: f64,
    y: f64,
    kind: EventKind,
    edge_id: usize,
}

#[derive(Clone, Copy)]
struct HoleQuery {
    point: Vec2,
    loop_idx: usize,
}

/// Node in the arena-backed iterative AVL tree of active non-vertical edges.
#[derive(Clone, Copy)]
struct Node {
    edge_id: usize,
    left: Option<usize>,
    right: Option<usize>,
    parent: Option<usize>,
    height: u8,
}

/// Arena-backed iterative AVL tree supporting fallible, budgeted comparisons and
/// O(log E) deletion by direct node handle (no search required on removal).
struct ActiveTree {
    nodes: Vec<Node>,
    root: Option<usize>,
}

impl ActiveTree {
    fn new() -> Self {
        Self {
            nodes: Vec::new(),
            root: None,
        }
    }

    fn height(&self, idx: Option<usize>) -> u8 {
        idx.and_then(|i| self.nodes.get(i)).map_or(0, |n| n.height)
    }

    fn update_height(&mut self, idx: usize) -> Result<()> {
        let (left, right) = {
            let node = self.nodes.get(idx).ok_or(UNCERTAIN)?;
            (node.left, node.right)
        };
        let hl = self.height(left);
        let hr = self.height(right);
        let next_h = hl.max(hr).checked_add(1).ok_or(UNCERTAIN)?;
        self.nodes.get_mut(idx).ok_or(UNCERTAIN)?.height = next_h;
        Ok(())
    }

    fn balance_factor(&self, idx: usize) -> Result<i16> {
        let node = self.nodes.get(idx).ok_or(UNCERTAIN)?;
        Ok(i16::from(self.height(node.left)) - i16::from(self.height(node.right)))
    }

    fn replace_child(
        &mut self,
        parent: Option<usize>,
        old_child: usize,
        new_child: Option<usize>,
    ) -> Result<()> {
        match parent {
            None => self.root = new_child,
            Some(p) => {
                let pnode = self.nodes.get_mut(p).ok_or(UNCERTAIN)?;
                if pnode.left == Some(old_child) {
                    pnode.left = new_child;
                } else if pnode.right == Some(old_child) {
                    pnode.right = new_child;
                } else {
                    return Err(UNCERTAIN);
                }
            }
        }
        if let Some(c) = new_child {
            self.nodes.get_mut(c).ok_or(UNCERTAIN)?.parent = parent;
        }
        Ok(())
    }

    fn rotate_left(&mut self, x: usize) -> Result<usize> {
        let (y, x_parent) = {
            let xn = self.nodes.get(x).ok_or(UNCERTAIN)?;
            (xn.right.ok_or(UNCERTAIN)?, xn.parent)
        };
        let y_left = self.nodes.get(y).ok_or(UNCERTAIN)?.left;
        self.nodes.get_mut(x).ok_or(UNCERTAIN)?.right = y_left;
        if let Some(b) = y_left {
            self.nodes.get_mut(b).ok_or(UNCERTAIN)?.parent = Some(x);
        }
        self.replace_child(x_parent, x, Some(y))?;
        self.nodes.get_mut(y).ok_or(UNCERTAIN)?.left = Some(x);
        self.nodes.get_mut(x).ok_or(UNCERTAIN)?.parent = Some(y);
        self.update_height(x)?;
        self.update_height(y)?;
        Ok(y)
    }

    fn rotate_right(&mut self, y: usize) -> Result<usize> {
        let (x, y_parent) = {
            let yn = self.nodes.get(y).ok_or(UNCERTAIN)?;
            (yn.left.ok_or(UNCERTAIN)?, yn.parent)
        };
        let x_right = self.nodes.get(x).ok_or(UNCERTAIN)?.right;
        self.nodes.get_mut(y).ok_or(UNCERTAIN)?.left = x_right;
        if let Some(b) = x_right {
            self.nodes.get_mut(b).ok_or(UNCERTAIN)?.parent = Some(y);
        }
        self.replace_child(y_parent, y, Some(x))?;
        self.nodes.get_mut(x).ok_or(UNCERTAIN)?.right = Some(y);
        self.nodes.get_mut(y).ok_or(UNCERTAIN)?.parent = Some(x);
        self.update_height(y)?;
        self.update_height(x)?;
        Ok(x)
    }

    fn rebalance_up(&mut self, mut cur: Option<usize>, budget: &mut Budget) -> Result<()> {
        for _ in 0..MAX_TREE_STEPS {
            let Some(idx) = cur else {
                return Ok(());
            };
            budget.work(1)?;
            self.update_height(idx)?;
            let bf = self.balance_factor(idx)?;
            let next_top = if bf > 1 {
                let left = self
                    .nodes
                    .get(idx)
                    .ok_or(UNCERTAIN)?
                    .left
                    .ok_or(UNCERTAIN)?;
                if self.balance_factor(left)? < 0 {
                    self.rotate_left(left)?;
                }
                self.rotate_right(idx)?
            } else if bf < -1 {
                let right = self
                    .nodes
                    .get(idx)
                    .ok_or(UNCERTAIN)?
                    .right
                    .ok_or(UNCERTAIN)?;
                if self.balance_factor(right)? > 0 {
                    self.rotate_right(right)?;
                }
                self.rotate_left(idx)?
            } else {
                idx
            };
            cur = self.nodes.get(next_top).ok_or(UNCERTAIN)?.parent;
        }
        Err(UNCERTAIN)
    }

    /// Returns the in-order predecessor node of `idx`, if any.
    fn predecessor_node(&self, idx: usize, budget: &mut Budget) -> Result<Option<usize>> {
        let left = self.nodes.get(idx).ok_or(UNCERTAIN)?.left;
        if let Some(mut cur) = left {
            for _ in 0..MAX_TREE_STEPS {
                budget.work(1)?;
                let right = self.nodes.get(cur).ok_or(UNCERTAIN)?.right;
                match right {
                    Some(r) => cur = r,
                    None => return Ok(Some(cur)),
                }
            }
            return Err(UNCERTAIN);
        }
        let mut cur = idx;
        for _ in 0..MAX_TREE_STEPS {
            budget.work(1)?;
            let Some(p) = self.nodes.get(cur).ok_or(UNCERTAIN)?.parent else {
                return Ok(None);
            };
            if self.nodes.get(p).ok_or(UNCERTAIN)?.right == Some(cur) {
                return Ok(Some(p));
            }
            cur = p;
        }
        Err(UNCERTAIN)
    }

    /// Returns the in-order successor node of `idx`, if any.
    fn successor_node(&self, idx: usize, budget: &mut Budget) -> Result<Option<usize>> {
        let right = self.nodes.get(idx).ok_or(UNCERTAIN)?.right;
        if let Some(mut cur) = right {
            for _ in 0..MAX_TREE_STEPS {
                budget.work(1)?;
                let left = self.nodes.get(cur).ok_or(UNCERTAIN)?.left;
                match left {
                    Some(l) => cur = l,
                    None => return Ok(Some(cur)),
                }
            }
            return Err(UNCERTAIN);
        }
        let mut cur = idx;
        for _ in 0..MAX_TREE_STEPS {
            budget.work(1)?;
            let Some(p) = self.nodes.get(cur).ok_or(UNCERTAIN)?.parent else {
                return Ok(None);
            };
            if self.nodes.get(p).ok_or(UNCERTAIN)?.left == Some(cur) {
                return Ok(Some(p));
            }
            cur = p;
        }
        Err(UNCERTAIN)
    }

    fn edge_of(&self, idx: usize) -> Result<usize> {
        Ok(self.nodes.get(idx).ok_or(UNCERTAIN)?.edge_id)
    }

    /// Inserts `edge_id` using `cmp(other_edge_id)` (returning `Ordering` of
    /// `edge_id` relative to `other_edge_id`), returning `(node_idx, pred_edge, succ_edge)`.
    fn insert(
        &mut self,
        edge_id: usize,
        budget: &mut Budget,
        mut cmp: impl FnMut(usize) -> Result<Ordering>,
    ) -> Result<(usize, Option<usize>, Option<usize>)> {
        let mut parent = None;
        let mut go_left = false;
        let mut cur = self.root;
        for _ in 0..MAX_TREE_STEPS {
            let Some(idx) = cur else {
                break;
            };
            budget.work(1)?;
            let other = self.edge_of(idx)?;
            parent = Some(idx);
            match cmp(other)? {
                Ordering::Less => {
                    go_left = true;
                    cur = self.nodes.get(idx).ok_or(UNCERTAIN)?.left;
                }
                Ordering::Greater => {
                    go_left = false;
                    cur = self.nodes.get(idx).ok_or(UNCERTAIN)?.right;
                }
                Ordering::Equal => return Err(UNCERTAIN),
            }
        }
        if cur.is_some() {
            return Err(UNCERTAIN);
        }
        let new_idx = self.nodes.len();
        push(
            &mut self.nodes,
            Node {
                edge_id,
                left: None,
                right: None,
                parent,
                height: 1,
            },
        )?;
        match parent {
            None => self.root = Some(new_idx),
            Some(p) => {
                let pnode = self.nodes.get_mut(p).ok_or(UNCERTAIN)?;
                if go_left {
                    pnode.left = Some(new_idx);
                } else {
                    pnode.right = Some(new_idx);
                }
            }
        }
        self.rebalance_up(parent, budget)?;
        let pred = self
            .predecessor_node(new_idx, budget)?
            .map(|n| self.edge_of(n))
            .transpose()?;
        let succ = self
            .successor_node(new_idx, budget)?
            .map(|n| self.edge_of(n))
            .transpose()?;
        Ok((new_idx, pred, succ))
    }

    /// Removes `node_idx` directly without invoking a comparator, updating
    /// `node_of_edge` for any swapped successor, and returning `(pred_edge, succ_edge)`.
    fn remove(
        &mut self,
        node_idx: usize,
        node_of_edge: &mut [Option<usize>],
        budget: &mut Budget,
    ) -> Result<(Option<usize>, Option<usize>)> {
        let pred = self
            .predecessor_node(node_idx, budget)?
            .map(|n| self.edge_of(n))
            .transpose()?;
        let succ = self
            .successor_node(node_idx, budget)?
            .map(|n| self.edge_of(n))
            .transpose()?;
        let removed_edge = self.edge_of(node_idx)?;
        let (left, right) = {
            let n = self.nodes.get(node_idx).ok_or(UNCERTAIN)?;
            (n.left, n.right)
        };
        let target = if left.is_some() && right.is_some() {
            let mut s = right.ok_or(UNCERTAIN)?;
            for _ in 0..MAX_TREE_STEPS {
                budget.work(1)?;
                match self.nodes.get(s).ok_or(UNCERTAIN)?.left {
                    Some(l) => s = l,
                    None => break,
                }
            }
            if self.nodes.get(s).ok_or(UNCERTAIN)?.left.is_some() {
                return Err(UNCERTAIN);
            }
            let succ_edge = self.edge_of(s)?;
            self.nodes.get_mut(node_idx).ok_or(UNCERTAIN)?.edge_id = succ_edge;
            self.nodes.get_mut(s).ok_or(UNCERTAIN)?.edge_id = removed_edge;
            *node_of_edge.get_mut(succ_edge).ok_or(UNCERTAIN)? = Some(node_idx);
            s
        } else {
            node_idx
        };
        *node_of_edge.get_mut(removed_edge).ok_or(UNCERTAIN)? = None;
        let (t_parent, t_child) = {
            let tn = self.nodes.get(target).ok_or(UNCERTAIN)?;
            (tn.parent, tn.left.or(tn.right))
        };
        self.replace_child(t_parent, target, t_child)?;
        self.rebalance_up(t_parent, budget)?;
        Ok((pred, succ))
    }

    /// Returns the first (lowest) node whose edge is at or above `point`
    /// (`orient(edge.lo, edge.hi, point) <= 0`), for vertical-edge range walks.
    fn lower_bound_at(
        &self,
        point: Vec2,
        edges: &[SweepEdge],
        budget: &mut Budget,
    ) -> Result<Option<usize>> {
        let mut cur = self.root;
        let mut best = None;
        for _ in 0..MAX_TREE_STEPS {
            let Some(idx) = cur else {
                return Ok(best);
            };
            budget.work(1)?;
            let e = edges.get(self.edge_of(idx)?).ok_or(UNCERTAIN)?;
            let side = orient(e.lo, e.hi, point)?;
            if side <= 0 {
                // `point` is on or below `e`, so `e` is at or above `point`.
                best = Some(idx);
                cur = self.nodes.get(idx).ok_or(UNCERTAIN)?.left;
            } else {
                // `point` is strictly above `e`.
                cur = self.nodes.get(idx).ok_or(UNCERTAIN)?.right;
            }
        }
        Err(UNCERTAIN)
    }

    /// Returns the highest active edge strictly below `point`
    /// (`orient(edge.lo, edge.hi, point) > 0`), used for hole containment.
    fn strict_predecessor_at(
        &self,
        point: Vec2,
        edges: &[SweepEdge],
        budget: &mut Budget,
    ) -> Result<Option<usize>> {
        let mut cur = self.root;
        let mut best = None;
        for _ in 0..MAX_TREE_STEPS {
            let Some(idx) = cur else {
                return Ok(best);
            };
            budget.work(1)?;
            let edge_id = self.edge_of(idx)?;
            let e = edges.get(edge_id).ok_or(UNCERTAIN)?;
            let side = orient(e.lo, e.hi, point)?;
            if side > 0 {
                // `point` is strictly above `e`, so `e` is strictly below `point`.
                best = Some(edge_id);
                cur = self.nodes.get(idx).ok_or(UNCERTAIN)?.right;
            } else {
                cur = self.nodes.get(idx).ok_or(UNCERTAIN)?.left;
            }
        }
        Err(UNCERTAIN)
    }
}

/// Returns `true` when two edges are consecutive around the same polygon loop.
fn adjacent(a: SweepEdge, b: SweepEdge) -> bool {
    if a.loop_idx != b.loop_idx {
        return false;
    }
    let next_a = if a.edge_idx + 1 == a.loop_len {
        0
    } else {
        a.edge_idx + 1
    };
    let next_b = if b.edge_idx + 1 == b.loop_len {
        0
    } else {
        b.edge_idx + 1
    };
    next_a == b.edge_idx || next_b == a.edge_idx
}

fn collision_error(a: SweepEdge, b: SweepEdge) -> Invalid {
    if a.loop_idx == b.loop_idx {
        Invalid("boundary is not a simple loop")
    } else {
        Invalid("region boundaries touch or intersect")
    }
}

/// Checks a pair of non-adjacent edges for exact intersection or touch.
fn check_pair(a: SweepEdge, b: SweepEdge, budget: &mut Budget) -> Result<()> {
    budget.work(1)?;
    if adjacent(a, b) {
        return Ok(());
    }
    if intersect(a.a, a.b, b.a, b.b)? {
        return Err(collision_error(a, b));
    }
    Ok(())
}

/// Lexicographic point comparison: smaller `x`, tie-break smaller `y`.
/// Uses `partial_cmp` so `-0.0` and `+0.0` compare equal (matching geometric `==`)
/// and `NaN` fails with `UNCERTAIN`.
fn lex_less(a: Vec2, b: Vec2) -> Result<bool> {
    match a.x.partial_cmp(&b.x).ok_or(UNCERTAIN)? {
        Ordering::Less => Ok(true),
        Ordering::Greater => Ok(false),
        Ordering::Equal => Ok(a.y.partial_cmp(&b.y).ok_or(UNCERTAIN)?.is_lt()),
    }
}

/// Compares a newly starting non-vertical edge `new_edge` against an active
/// non-vertical edge `other` at `x = new_edge.lo.x`.
fn compare_at_start(
    new_edge: SweepEdge,
    new_id: usize,
    other: SweepEdge,
    other_id: usize,
) -> Result<Ordering> {
    let side = orient(other.lo, other.hi, new_edge.lo)?;
    if side > 0 {
        return Ok(Ordering::Greater);
    }
    if side < 0 {
        return Ok(Ordering::Less);
    }
    // `new_edge.lo` lies on `other`: only valid if they are adjacent edges sharing that vertex.
    if !adjacent(new_edge, other) {
        return Err(collision_error(new_edge, other));
    }
    if other.lo == new_edge.lo {
        // Both edges start at the same leftmost vertex; order by slope to the right.
        let slope = orient(other.lo, other.hi, new_edge.hi)?;
        match slope.cmp(&0) {
            Ordering::Greater => Ok(Ordering::Greater),
            Ordering::Less => Ok(Ordering::Less),
            Ordering::Equal => Err(Invalid("overlapping adjacent boundary edges")),
        }
    } else {
        // `other` ends at `new_edge.lo` and will be removed at this same `x`.
        // Any third edge strictly above/below `new_edge.lo` orders identically
        // against both, so a deterministic id tie-break is sound.
        Ok(new_id.cmp(&other_id))
    }
}

/// Validates that all polygon loops and circular holes are simple, mutually
/// disjoint, and that every hole lies strictly inside `loops[0]` without nesting
/// inside any other hole.
pub(super) fn validate_loops(
    loops: &[Vec<Vec2>],
    circles: &[Circle],
    budget: &mut Budget,
) -> Result<()> {
    let mut loop_ccw = Vec::new();
    let mut edges = Vec::new();
    let mut events = Vec::new();
    let mut hole_queries = Vec::new();
    let mut poly_hole_mins = Vec::new();

    for (loop_idx, points) in loops.iter().enumerate() {
        let len = points.len();
        if len < 3 {
            return Err(Invalid("a polygon loop needs at least three edges"));
        }
        // Check adjacent fold-backs and locate the lexicographically smallest vertex.
        let mut min_idx = 0usize;
        let mut min_pt = *points.first().ok_or(Invalid("invalid prepared edge"))?;
        for i in 0..len {
            budget.work(1)?;
            let prev_idx = if i == 0 { len - 1 } else { i - 1 };
            let next_idx = if i + 1 == len { 0 } else { i + 1 };
            let prev = *points
                .get(prev_idx)
                .ok_or(Invalid("invalid prepared edge"))?;
            let curr = *points.get(i).ok_or(Invalid("invalid prepared edge"))?;
            let next = *points
                .get(next_idx)
                .ok_or(Invalid("invalid prepared edge"))?;
            if orient(prev, curr, next)? == 0 && !in_box(curr, prev, next) {
                return Err(Invalid("overlapping adjacent boundary edges"));
            }
            if lex_less(curr, min_pt)? {
                min_pt = curr;
                min_idx = i;
            }
            let edge_id = edges.len();
            let vertical = curr.x == next.x;
            let (lo, hi) = if vertical {
                if curr.y < next.y {
                    (curr, next)
                } else {
                    (next, curr)
                }
            } else if curr.x < next.x {
                (curr, next)
            } else {
                (next, curr)
            };
            push(
                &mut edges,
                SweepEdge {
                    loop_idx,
                    edge_idx: i,
                    loop_len: len,
                    a: curr,
                    b: next,
                    lo,
                    hi,
                },
            )?;
            if vertical {
                push(
                    &mut events,
                    SweepEvent {
                        x: lo.x,
                        y: lo.y,
                        kind: EventKind::Vertical,
                        edge_id,
                    },
                )?;
            } else {
                push(
                    &mut events,
                    SweepEvent {
                        x: lo.x,
                        y: lo.y,
                        kind: EventKind::Start,
                        edge_id,
                    },
                )?;
                push(
                    &mut events,
                    SweepEvent {
                        x: hi.x,
                        y: hi.y,
                        kind: EventKind::End,
                        edge_id,
                    },
                )?;
            }
        }
        // At a simple polygon's lexicographically extreme vertex, the turn sign
        // directly certifies CCW (> 0) vs CW (< 0) without area summation.
        let prev_idx = if min_idx == 0 { len - 1 } else { min_idx - 1 };
        let next_idx = if min_idx + 1 == len { 0 } else { min_idx + 1 };
        let prev = *points
            .get(prev_idx)
            .ok_or(Invalid("invalid prepared edge"))?;
        let next = *points
            .get(next_idx)
            .ok_or(Invalid("invalid prepared edge"))?;
        let turn = orient(prev, min_pt, next)?;
        if turn == 0 {
            return Err(Invalid("boundary is not a simple loop"));
        }
        push(&mut loop_ccw, turn > 0)?;
        if loop_idx > 0 {
            push(
                &mut hole_queries,
                HoleQuery {
                    point: min_pt,
                    loop_idx,
                },
            )?;
            push(&mut poly_hole_mins, min_pt)?;
        }
    }
    for (ci, circle) in circles.iter().enumerate() {
        budget.work(1)?;
        let hole_id = loops.len().checked_add(ci).ok_or(UNCERTAIN)?;
        push(
            &mut hole_queries,
            HoleQuery {
                point: circle.center,
                loop_idx: hole_id,
            },
        )?;
    }

    // Sort events by (x, kind: Start < Vertical < End, y, edge_id).
    // `partial_cmp` treats `-0.0` and `+0.0` as equal so sorting matches `ev.x != sweep_x`.
    merge_sort(&mut events, budget, |a, b| {
        let ord =
            a.x.partial_cmp(&b.x)
                .ok_or(UNCERTAIN)?
                .then_with(|| a.kind.cmp(&b.kind));
        let ord = if ord == Ordering::Equal {
            a.y.partial_cmp(&b.y)
                .ok_or(UNCERTAIN)?
                .then_with(|| a.edge_id.cmp(&b.edge_id))
        } else {
            ord
        };
        Ok(ord.is_lt())
    })?;

    // Sort hole containment queries by (x, y, loop_idx).
    merge_sort(&mut hole_queries, budget, |a, b| {
        let ord = a.point.x.partial_cmp(&b.point.x).ok_or(UNCERTAIN)?;
        let ord = if ord == Ordering::Equal {
            a.point
                .y
                .partial_cmp(&b.point.y)
                .ok_or(UNCERTAIN)?
                .then_with(|| a.loop_idx.cmp(&b.loop_idx))
        } else {
            ord
        };
        Ok(ord.is_lt())
    })?;

    let mut tree = ActiveTree::new();
    let mut node_of_edge = Vec::new();
    node_of_edge
        .try_reserve_exact(edges.len())
        .map_err(|_| Invalid("clipping allocation failed"))?;
    node_of_edge.resize(edges.len(), None);

    let mut ev_idx = 0usize;
    let mut hq_idx = 0usize;
    while ev_idx < events.len() {
        let sweep_x = events.get(ev_idx).ok_or(UNCERTAIN)?.x;
        let mut prev_vertical: Option<SweepEdge> = None;

        // Resolve any hole queries (such as circle centers) strictly between the
        // previous sweep x and `sweep_x`, where `tree` holds the exact active set.
        while let Some(&query) = hole_queries.get(hq_idx) {
            if query.point.x >= sweep_x {
                break;
            }
            hq_idx += 1;
            check_hole_query(&tree, &edges, &loop_ccw, query, budget)?;
        }

        // Process all Start, Vertical, then End events at `sweep_x`.
        while let Some(&ev) = events.get(ev_idx) {
            if ev.x != sweep_x {
                break;
            }
            ev_idx += 1;
            budget.work(1)?;
            let edge = *edges.get(ev.edge_id).ok_or(UNCERTAIN)?;
            match ev.kind {
                EventKind::Start => {
                    let (node_idx, pred, succ) = tree.insert(ev.edge_id, budget, |other_id| {
                        let other = *edges.get(other_id).ok_or(UNCERTAIN)?;
                        compare_at_start(edge, ev.edge_id, other, other_id)
                    })?;
                    *node_of_edge.get_mut(ev.edge_id).ok_or(UNCERTAIN)? = Some(node_idx);
                    if let Some(p) = pred {
                        let pe = *edges.get(p).ok_or(UNCERTAIN)?;
                        check_pair(edge, pe, budget)?;
                    }
                    if let Some(s) = succ {
                        let se = *edges.get(s).ok_or(UNCERTAIN)?;
                        check_pair(edge, se, budget)?;
                    }
                }
                EventKind::Vertical => {
                    // Check overlap with previous vertical edge(s) at `sweep_x`.
                    if let Some(prev_v) = prev_vertical {
                        if prev_v.hi.y >= edge.lo.y {
                            check_pair(edge, prev_v, budget)?;
                        }
                        if edge.hi.y > prev_v.hi.y {
                            prev_vertical = Some(edge);
                        }
                    } else {
                        prev_vertical = Some(edge);
                    }
                    // Walk active non-vertical edges whose y at `sweep_x` lies in `[lo.y, hi.y]`.
                    let mut cur = tree.lower_bound_at(edge.lo, &edges, budget)?;
                    while let Some(node_idx) = cur {
                        let active_id = tree.edge_of(node_idx)?;
                        let active_edge = *edges.get(active_id).ok_or(UNCERTAIN)?;
                        if orient(active_edge.lo, active_edge.hi, edge.hi)? < 0 {
                            // `edge.hi` is strictly below `active_edge`, so no higher edge can hit.
                            break;
                        }
                        check_pair(edge, active_edge, budget)?;
                        cur = tree.successor_node(node_idx, budget)?;
                    }
                }
                EventKind::End => {
                    let node_idx = node_of_edge
                        .get(ev.edge_id)
                        .copied()
                        .flatten()
                        .ok_or(UNCERTAIN)?;
                    let (pred, succ) = tree.remove(node_idx, &mut node_of_edge, budget)?;
                    if let (Some(p), Some(s)) = (pred, succ) {
                        let pe = *edges.get(p).ok_or(UNCERTAIN)?;
                        let se = *edges.get(s).ok_or(UNCERTAIN)?;
                        check_pair(pe, se, budget)?;
                    }
                }
            }
        }

        // At this point all edges ending at `sweep_x` are removed and all edges
        // starting at `sweep_x` are active: the tree holds the exact active set
        // at `sweep_x + eps`. Resolve every hole whose query point is at `sweep_x`.
        while let Some(&query) = hole_queries.get(hq_idx) {
            if query.point.x != sweep_x {
                break;
            }
            hq_idx += 1;
            check_hole_query(&tree, &edges, &loop_ccw, query, budget)?;
        }
    }

    if hq_idx != hole_queries.len() {
        return Err(Invalid("hole is not strictly inside outer boundary"));
    }

    if !circles.is_empty() {
        validate_circles(&edges, &poly_hole_mins, circles, budget)?;
    }
    Ok(())
}

/// Verifies that `query.point` lies strictly inside `outer` and strictly outside
/// every polygonal hole using the immediate lower active edge in `tree`.
fn check_hole_query(
    tree: &ActiveTree,
    edges: &[SweepEdge],
    loop_ccw: &[bool],
    query: HoleQuery,
    budget: &mut Budget,
) -> Result<()> {
    budget.work(1)?;
    let Some(pred_id) = tree.strict_predecessor_at(query.point, edges, budget)? else {
        return Err(Invalid("hole is not strictly inside outer boundary"));
    };
    let pred = *edges.get(pred_id).ok_or(UNCERTAIN)?;
    let pred_ccw = *loop_ccw.get(pred.loop_idx).ok_or(UNCERTAIN)?;
    // For a CCW loop, interior lies to the left of directed edge `a -> b`,
    // which is above a non-vertical edge iff `a.x < b.x`.
    let interior_above = (pred.a.x < pred.b.x) == pred_ccw;
    if pred.loop_idx == 0 {
        if !interior_above {
            return Err(Invalid("hole is not strictly inside outer boundary"));
        }
    } else if interior_above {
        return Err(Invalid("holes must not overlap or nest"));
    }
    Ok(())
}

/// Conservative bounding box of one circular hole, computed with certified `Bound`
/// arithmetic so no near-touching pair is ever pruned.
#[derive(Clone, Copy)]
struct CircleBox {
    idx: usize,
    x_lo: f64,
    x_hi: f64,
    y_lo: f64,
    y_hi: f64,
}

/// Validates pairwise circle-circle disjointness for `circles` via sweep-and-prune
/// along the wider center-coordinate spread axis.
pub(super) fn validate_circle_pairs(circles: &[Circle], budget: &mut Budget) -> Result<()> {
    if circles.len() <= 1 {
        return Ok(());
    }
    let (mut boxes, sweep_y) = build_circle_boxes(circles, budget)?;
    check_circle_pairs(&mut boxes, circles, sweep_y, budget)
}

fn build_circle_boxes(circles: &[Circle], budget: &mut Budget) -> Result<(Vec<CircleBox>, bool)> {
    let mut boxes = Vec::new();
    let mut min_cx = f64::INFINITY;
    let mut max_cx = f64::NEG_INFINITY;
    let mut min_cy = f64::INFINITY;
    let mut max_cy = f64::NEG_INFINITY;
    for (idx, &c) in circles.iter().enumerate() {
        budget.work(1)?;
        let cx = Bound::point(c.center.x)?;
        let cy = Bound::point(c.center.y)?;
        let r = Bound::point(c.radius)?;
        min_cx = min_cx.min(c.center.x);
        max_cx = max_cx.max(c.center.x);
        min_cy = min_cy.min(c.center.y);
        max_cy = max_cy.max(c.center.y);
        push(
            &mut boxes,
            CircleBox {
                idx,
                x_lo: cx.sub(r)?.lo,
                x_hi: cx.add(r)?.hi,
                y_lo: cy.sub(r)?.lo,
                y_hi: cy.add(r)?.hi,
            },
        )?;
    }
    Ok((boxes, (max_cy - min_cy) > (max_cx - min_cx)))
}

fn check_circle_pairs(
    boxes: &mut [CircleBox],
    circles: &[Circle],
    sweep_y: bool,
    budget: &mut Budget,
) -> Result<()> {
    merge_sort(boxes, budget, |a, b| {
        let (a_lo, b_lo) = if sweep_y {
            (a.y_lo, b.y_lo)
        } else {
            (a.x_lo, b.x_lo)
        };
        let ord = a_lo.partial_cmp(&b_lo).ok_or(UNCERTAIN)?;
        Ok(ord.then_with(|| a.idx.cmp(&b.idx)).is_lt())
    })?;
    for i in 0..boxes.len() {
        let bi = *boxes.get(i).ok_or(UNCERTAIN)?;
        let ci = *circles.get(bi.idx).ok_or(UNCERTAIN)?;
        let i_hi = if sweep_y { bi.y_hi } else { bi.x_hi };
        for j in (i + 1)..boxes.len() {
            let bj = *boxes.get(j).ok_or(UNCERTAIN)?;
            let j_lo = if sweep_y { bj.y_lo } else { bj.x_lo };
            if j_lo > i_hi {
                break;
            }
            budget.work(1)?;
            let ortho_overlap = if sweep_y {
                bj.x_lo <= bi.x_hi && bj.x_hi >= bi.x_lo
            } else {
                bj.y_lo <= bi.y_hi && bj.y_hi >= bi.y_lo
            };
            if ortho_overlap {
                let cj = *circles.get(bj.idx).ok_or(UNCERTAIN)?;
                circle::disjoint_circles(ci, cj, budget)?;
            }
        }
    }
    Ok(())
}

/// Validates pairwise circle-circle disjointness, circle-polygon edge disjointness,
/// and non-nesting of polygonal holes inside circular holes via sweep-and-prune.
fn validate_circles(
    edges: &[SweepEdge],
    poly_hole_mins: &[Vec2],
    circles: &[Circle],
    budget: &mut Budget,
) -> Result<()> {
    let (mut boxes, sweep_y) = build_circle_boxes(circles, budget)?;

    // 1. Pairwise circle-circle disjointness along the wider spread axis.
    check_circle_pairs(&mut boxes, circles, sweep_y, budget)?;

    // 2. Circle vs. polygon edge disjointness via X-interval sweep.
    if sweep_y {
        merge_sort(&mut boxes, budget, |a, b| {
            let ord = a.x_lo.partial_cmp(&b.x_lo).ok_or(UNCERTAIN)?;
            Ok(ord.then_with(|| a.idx.cmp(&b.idx)).is_lt())
        })?;
    }
    let mut edge_boxes = Vec::new();
    for (idx, e) in edges.iter().enumerate() {
        budget.work(1)?;
        push(
            &mut edge_boxes,
            (
                idx,
                e.a.x.min(e.b.x),
                e.a.x.max(e.b.x),
                e.a.y.min(e.b.y),
                e.a.y.max(e.b.y),
            ),
        )?;
    }
    merge_sort(&mut edge_boxes, budget, |a, b| {
        let ord = a.1.partial_cmp(&b.1).ok_or(UNCERTAIN)?;
        Ok(ord.then_with(|| a.0.cmp(&b.0)).is_lt())
    })?;
    let mut active_edges: Vec<usize> = Vec::new();
    let mut next_edge = 0usize;
    for cb in &boxes {
        while let Some(&eb) = edge_boxes.get(next_edge) {
            if eb.1 > cb.x_hi {
                break;
            }
            budget.work(1)?;
            push(&mut active_edges, next_edge)?;
            next_edge = next_edge.checked_add(1).ok_or(UNCERTAIN)?;
        }
        let c = *circles.get(cb.idx).ok_or(UNCERTAIN)?;
        let mut write = 0usize;
        for read in 0..active_edges.len() {
            budget.work(1)?;
            let eb_idx = *active_edges.get(read).ok_or(UNCERTAIN)?;
            let eb = *edge_boxes.get(eb_idx).ok_or(UNCERTAIN)?;
            if eb.2 < cb.x_lo {
                continue;
            }
            *active_edges.get_mut(write).ok_or(UNCERTAIN)? = eb_idx;
            write += 1;
            if eb.3 <= cb.y_hi && eb.4 >= cb.y_lo {
                let e = *edges.get(eb.0).ok_or(UNCERTAIN)?;
                circle::disjoint_circle_segment(c, e.a, e.b, budget)?;
            }
        }
        active_edges.truncate(write);
    }

    // 3. Ensure no polygonal hole is nested inside any circular hole.
    if !poly_hole_mins.is_empty() {
        let mut pts = Vec::new();
        for &p in poly_hole_mins {
            push(&mut pts, p)?;
        }
        merge_sort(&mut pts, budget, lex_less)?;
        let mut active_circles: Vec<usize> = Vec::new();
        let mut next_circle = 0usize;
        for p in pts {
            while let Some(&cb) = boxes.get(next_circle) {
                if cb.x_lo > p.x {
                    break;
                }
                budget.work(1)?;
                push(&mut active_circles, next_circle)?;
                next_circle = next_circle.checked_add(1).ok_or(UNCERTAIN)?;
            }
            let mut write = 0usize;
            for read in 0..active_circles.len() {
                budget.work(1)?;
                let cb_idx = *active_circles.get(read).ok_or(UNCERTAIN)?;
                let cb = *boxes.get(cb_idx).ok_or(UNCERTAIN)?;
                if cb.x_hi < p.x {
                    continue;
                }
                *active_circles.get_mut(write).ok_or(UNCERTAIN)? = cb_idx;
                write += 1;
                if p.y >= cb.y_lo && p.y <= cb.y_hi {
                    let c = *circles.get(cb.idx).ok_or(UNCERTAIN)?;
                    if !circle::point_strictly_outside(p, c, budget)? {
                        return Err(Invalid("holes must not overlap or nest"));
                    }
                }
            }
            active_circles.truncate(write);
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum MixedPrim {
    Line(usize),
    Arc(usize),
    Circle(usize),
}

#[derive(Clone, Copy)]
struct MixedBox {
    prim: MixedPrim,
    loop_idx: usize,
    x_lo: f64,
    x_hi: f64,
    y_lo: f64,
    y_hi: f64,
}

#[derive(Clone, Copy)]
struct HoleBox {
    loop_idx: usize,
    x_lo: f64,
    x_hi: f64,
    y_lo: f64,
    y_hi: f64,
}

/// Compact CSR index mapping each `loop_idx` in `0..loop_count` to its exact slice of
/// primitives, so point-in-loop tests never scan unrelated loops.
struct LoopPrims {
    offsets: Vec<usize>,
    prims: Vec<MixedPrim>,
}

impl LoopPrims {
    fn build(boxes: &[MixedBox], loop_count: usize, budget: &mut Budget) -> Result<Self> {
        let mut counts = Vec::new();
        counts
            .try_reserve_exact(loop_count)
            .map_err(|_| Invalid("clipping allocation failed"))?;
        counts.resize(loop_count, 0usize);
        for b in boxes {
            budget.work(1)?;
            let slot = counts.get_mut(b.loop_idx).ok_or(UNCERTAIN)?;
            *slot = slot.checked_add(1).ok_or(UNCERTAIN)?;
        }
        let mut offsets = Vec::new();
        offsets
            .try_reserve_exact(loop_count.checked_add(1).ok_or(UNCERTAIN)?)
            .map_err(|_| Invalid("clipping allocation failed"))?;
        let mut total = 0usize;
        offsets.push(0);
        for &c in &counts {
            budget.work(1)?;
            total = total.checked_add(c).ok_or(UNCERTAIN)?;
            offsets.push(total);
        }
        let mut cursor = Vec::new();
        cursor
            .try_reserve_exact(loop_count)
            .map_err(|_| Invalid("clipping allocation failed"))?;
        for i in 0..loop_count {
            cursor.push(*offsets.get(i).ok_or(UNCERTAIN)?);
        }
        let mut prims = Vec::new();
        prims
            .try_reserve_exact(total)
            .map_err(|_| Invalid("clipping allocation failed"))?;
        prims.resize(total, MixedPrim::Line(0));
        for b in boxes {
            budget.work(1)?;
            let pos = cursor.get_mut(b.loop_idx).ok_or(UNCERTAIN)?;
            *prims.get_mut(*pos).ok_or(UNCERTAIN)? = b.prim;
            *pos = pos.checked_add(1).ok_or(UNCERTAIN)?;
        }
        Ok(Self { offsets, prims })
    }

    fn of(&self, loop_idx: usize) -> Result<&[MixedPrim]> {
        let start = *self.offsets.get(loop_idx).ok_or(UNCERTAIN)?;
        let end = *self
            .offsets
            .get(loop_idx.checked_add(1).ok_or(UNCERTAIN)?)
            .ok_or(UNCERTAIN)?;
        self.prims.get(start..end).ok_or(UNCERTAIN)
    }
}

/// Validates a mixed region containing straight edges, minor circular arcs, and/or
/// full circles via budgeted certified-AABB sweep-and-prune and swept exact horizontal
/// ray-cast hole containment.
pub(super) fn validate_mixed_loops(
    lines: &[LineEdge],
    arcs: &[ArcEdge],
    circles: &[(usize, Circle)],
    loop_reps: &[Vec2],
    budget: &mut Budget,
) -> Result<()> {
    let loop_count = loop_reps.len();
    let mut boxes = Vec::new();
    let mut loop_boxes = Vec::new();
    loop_boxes
        .try_reserve_exact(loop_count)
        .map_err(|_| Invalid("clipping allocation failed"))?;
    loop_boxes.resize(
        loop_count,
        [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ],
    );

    let mut min_mx = f64::INFINITY;
    let mut max_mx = f64::NEG_INFINITY;
    let mut min_my = f64::INFINITY;
    let mut max_my = f64::NEG_INFINITY;

    let mut record_box = |prim: MixedPrim, loop_idx: usize, b: [f64; 4]| -> Result<()> {
        let lb = loop_boxes.get_mut(loop_idx).ok_or(UNCERTAIN)?;
        lb[0] = lb[0].min(b[0]);
        lb[1] = lb[1].max(b[1]);
        lb[2] = lb[2].min(b[2]);
        lb[3] = lb[3].max(b[3]);
        let mx = 0.5 * (b[0] + b[1]);
        let my = 0.5 * (b[2] + b[3]);
        min_mx = min_mx.min(mx);
        max_mx = max_mx.max(mx);
        min_my = min_my.min(my);
        max_my = max_my.max(my);
        push(
            &mut boxes,
            MixedBox {
                prim,
                loop_idx,
                x_lo: b[0],
                x_hi: b[1],
                y_lo: b[2],
                y_hi: b[3],
            },
        )
    };

    for (idx, line) in lines.iter().enumerate() {
        budget.work(1)?;
        let b = [
            line.a.x.min(line.b.x),
            line.a.x.max(line.b.x),
            line.a.y.min(line.b.y),
            line.a.y.max(line.b.y),
        ];
        record_box(MixedPrim::Line(idx), line.loop_idx, b)?;
    }
    for (idx, a) in arcs.iter().enumerate() {
        let b = a.xy_bounds(budget)?;
        record_box(MixedPrim::Arc(idx), a.loop_idx, b)?;
    }
    for (idx, &(loop_idx, c)) in circles.iter().enumerate() {
        budget.work(1)?;
        let cx = Bound::point(c.center.x)?;
        let cy = Bound::point(c.center.y)?;
        let r = Bound::point(c.radius)?;
        let b = [cx.sub(r)?.lo, cx.add(r)?.hi, cy.sub(r)?.lo, cy.add(r)?.hi];
        record_box(MixedPrim::Circle(idx), loop_idx, b)?;
    }

    let loop_prims = LoopPrims::build(&boxes, loop_count, budget)?;

    // 1. Sweep-and-prune over all primitive AABBs along the wider spread axis to prove
    // simplicity and pairwise disjointness. Every candidate pair inspected is budgeted.
    let sweep_y = (max_my - min_my) > (max_mx - min_mx);
    merge_sort(&mut boxes, budget, |a, b| {
        let (a_lo, b_lo) = if sweep_y {
            (a.y_lo, b.y_lo)
        } else {
            (a.x_lo, b.x_lo)
        };
        let ord = a_lo.partial_cmp(&b_lo).ok_or(UNCERTAIN)?;
        Ok(ord.then_with(|| a.loop_idx.cmp(&b.loop_idx)).is_lt())
    })?;
    for i in 0..boxes.len() {
        let bi = *boxes.get(i).ok_or(UNCERTAIN)?;
        let i_hi = if sweep_y { bi.y_hi } else { bi.x_hi };
        for j in (i + 1)..boxes.len() {
            let bj = *boxes.get(j).ok_or(UNCERTAIN)?;
            let j_lo = if sweep_y { bj.y_lo } else { bj.x_lo };
            if j_lo > i_hi {
                break;
            }
            budget.work(1)?;
            let ortho_overlap = if sweep_y {
                bj.x_lo <= bi.x_hi && bj.x_hi >= bi.x_lo
            } else {
                bj.y_lo <= bi.y_hi && bj.y_hi >= bi.y_lo
            };
            if ortho_overlap {
                check_mixed_pair(bi.prim, bj.prim, lines, arcs, circles, budget)?;
            }
        }
    }

    // 2. Hole containment in the outer boundary and outer non-nesting inside holes.
    if loop_count > 1 {
        let outer_prims = loop_prims.of(0)?;
        if let [MixedPrim::Circle(ci)] = *outer_prims {
            let &(_, outer_circle) = circles.get(ci).ok_or(UNCERTAIN)?;
            for h in 1..loop_count {
                budget.work(1)?;
                let rep = *loop_reps.get(h).ok_or(UNCERTAIN)?;
                if !circle::point_strictly_inside(rep, outer_circle, budget)? {
                    return Err(Invalid("hole is not strictly inside outer boundary"));
                }
            }
        } else {
            // Sweep hole representative points in Y against Y-sorted outer primitive boxes
            // so each hole ray-cast only inspects outer primitives straddling `rep.y`.
            let mut outer_boxes = Vec::new();
            for &b in &boxes {
                if b.loop_idx == 0 {
                    budget.work(1)?;
                    push(&mut outer_boxes, b)?;
                }
            }
            merge_sort(&mut outer_boxes, budget, |a, b| {
                let ord = a.y_lo.partial_cmp(&b.y_lo).ok_or(UNCERTAIN)?;
                Ok(ord.is_lt())
            })?;
            let mut hole_y_queries = Vec::new();
            for h in 1..loop_count {
                budget.work(1)?;
                let rep = *loop_reps.get(h).ok_or(UNCERTAIN)?;
                push(&mut hole_y_queries, (h, rep))?;
            }
            merge_sort(&mut hole_y_queries, budget, |a, b| {
                let ord = a.1.y.partial_cmp(&b.1.y).ok_or(UNCERTAIN)?;
                Ok(ord.then_with(|| a.0.cmp(&b.0)).is_lt())
            })?;
            let mut active_outer: Vec<usize> = Vec::new();
            let mut active_prims: Vec<MixedPrim> = Vec::new();
            let mut next_outer = 0usize;
            for &(_, rep) in &hole_y_queries {
                while let Some(&ob) = outer_boxes.get(next_outer) {
                    if ob.y_lo > rep.y {
                        break;
                    }
                    budget.work(1)?;
                    push(&mut active_outer, next_outer)?;
                    next_outer = next_outer.checked_add(1).ok_or(UNCERTAIN)?;
                }
                active_prims.clear();
                let mut write = 0usize;
                for read in 0..active_outer.len() {
                    budget.work(1)?;
                    let ob_idx = *active_outer.get(read).ok_or(UNCERTAIN)?;
                    let ob = *outer_boxes.get(ob_idx).ok_or(UNCERTAIN)?;
                    if ob.y_hi < rep.y {
                        continue;
                    }
                    *active_outer.get_mut(write).ok_or(UNCERTAIN)? = ob_idx;
                    write += 1;
                    push(&mut active_prims, ob.prim)?;
                }
                active_outer.truncate(write);
                if !point_strictly_inside_prims(rep, &active_prims, lines, arcs, circles, budget)? {
                    return Err(Invalid("hole is not strictly inside outer boundary"));
                }
            }
        }

        // Ensure the outer loop is not nested inside any hole.
        let outer_rep = *loop_reps.first().ok_or(UNCERTAIN)?;
        for h in 1..loop_count {
            budget.work(1)?;
            let h_box = *loop_boxes.get(h).ok_or(UNCERTAIN)?;
            if outer_rep.x >= h_box[0]
                && outer_rep.x <= h_box[1]
                && outer_rep.y >= h_box[2]
                && outer_rep.y <= h_box[3]
                && point_strictly_inside_prims(
                    outer_rep,
                    loop_prims.of(h)?,
                    lines,
                    arcs,
                    circles,
                    budget,
                )?
            {
                return Err(Invalid("hole is not strictly inside outer boundary"));
            }
        }

        // 3. Ensure no hole is nested inside another hole via sweep-and-prune along the
        // wider hole-center spread axis.
        if loop_count > 2 {
            let mut hole_boxes = Vec::new();
            let mut hole_queries = Vec::new();
            let mut h_min_x = f64::INFINITY;
            let mut h_max_x = f64::NEG_INFINITY;
            let mut h_min_y = f64::INFINITY;
            let mut h_max_y = f64::NEG_INFINITY;
            for h in 1..loop_count {
                budget.work(1)?;
                let lb = *loop_boxes.get(h).ok_or(UNCERTAIN)?;
                let mx = 0.5 * (lb[0] + lb[1]);
                let my = 0.5 * (lb[2] + lb[3]);
                h_min_x = h_min_x.min(mx);
                h_max_x = h_max_x.max(mx);
                h_min_y = h_min_y.min(my);
                h_max_y = h_max_y.max(my);
                push(
                    &mut hole_boxes,
                    HoleBox {
                        loop_idx: h,
                        x_lo: lb[0],
                        x_hi: lb[1],
                        y_lo: lb[2],
                        y_hi: lb[3],
                    },
                )?;
                let rep = *loop_reps.get(h).ok_or(UNCERTAIN)?;
                push(&mut hole_queries, (h, rep))?;
            }
            let hole_sweep_y = (h_max_y - h_min_y) > (h_max_x - h_min_x);
            merge_sort(&mut hole_boxes, budget, |a, b| {
                let (a_lo, b_lo) = if hole_sweep_y {
                    (a.y_lo, b.y_lo)
                } else {
                    (a.x_lo, b.x_lo)
                };
                let ord = a_lo.partial_cmp(&b_lo).ok_or(UNCERTAIN)?;
                Ok(ord.then_with(|| a.loop_idx.cmp(&b.loop_idx)).is_lt())
            })?;
            merge_sort(&mut hole_queries, budget, |a, b| {
                let (a_c, b_c) = if hole_sweep_y {
                    (a.1.y, b.1.y)
                } else {
                    (a.1.x, b.1.x)
                };
                let ord = a_c.partial_cmp(&b_c).ok_or(UNCERTAIN)?;
                Ok(ord.then_with(|| a.0.cmp(&b.0)).is_lt())
            })?;
            let mut active_holes: Vec<usize> = Vec::new();
            let mut next_hole = 0usize;
            for &(h, rep) in &hole_queries {
                let (q_primary, q_ortho) = if hole_sweep_y {
                    (rep.y, rep.x)
                } else {
                    (rep.x, rep.y)
                };
                while let Some(&hb) = hole_boxes.get(next_hole) {
                    let hb_lo = if hole_sweep_y { hb.y_lo } else { hb.x_lo };
                    if hb_lo > q_primary {
                        break;
                    }
                    budget.work(1)?;
                    push(&mut active_holes, next_hole)?;
                    next_hole = next_hole.checked_add(1).ok_or(UNCERTAIN)?;
                }
                let mut write = 0usize;
                for read in 0..active_holes.len() {
                    budget.work(1)?;
                    let hb_idx = *active_holes.get(read).ok_or(UNCERTAIN)?;
                    let hb = *hole_boxes.get(hb_idx).ok_or(UNCERTAIN)?;
                    let hb_hi = if hole_sweep_y { hb.y_hi } else { hb.x_hi };
                    if hb_hi < q_primary {
                        continue;
                    }
                    *active_holes.get_mut(write).ok_or(UNCERTAIN)? = hb_idx;
                    write += 1;
                    if hb.loop_idx == h {
                        continue;
                    }
                    let (hb_ortho_lo, hb_ortho_hi) = if hole_sweep_y {
                        (hb.x_lo, hb.x_hi)
                    } else {
                        (hb.y_lo, hb.y_hi)
                    };
                    if q_ortho >= hb_ortho_lo
                        && q_ortho <= hb_ortho_hi
                        && point_strictly_inside_prims(
                            rep,
                            loop_prims.of(hb.loop_idx)?,
                            lines,
                            arcs,
                            circles,
                            budget,
                        )?
                    {
                        return Err(Invalid("holes must not overlap or nest"));
                    }
                }
                active_holes.truncate(write);
            }
        }
    }
    Ok(())
}

fn check_mixed_pair(
    p1: MixedPrim,
    p2: MixedPrim,
    lines: &[LineEdge],
    arcs: &[ArcEdge],
    circles: &[(usize, Circle)],
    budget: &mut Budget,
) -> Result<()> {
    match (p1, p2) {
        (MixedPrim::Line(i), MixedPrim::Line(j)) => {
            let l1 = *lines.get(i).ok_or(UNCERTAIN)?;
            let l2 = *lines.get(j).ok_or(UNCERTAIN)?;
            if l1.loop_idx == l2.loop_idx
                && (l1.a_key == l2.b_key
                    || l1.b_key == l2.a_key
                    || l1.a_key == l2.a_key
                    || l1.b_key == l2.b_key)
            {
                let (shared, other1, other2) = if l1.b_key == l2.a_key {
                    (l1.b, l1.a, l2.b)
                } else if l1.a_key == l2.b_key {
                    (l1.a, l1.b, l2.a)
                } else if l1.a_key == l2.a_key {
                    (l1.a, l1.b, l2.b)
                } else {
                    (l1.b, l1.a, l2.a)
                };
                if orient(other1, shared, other2)? == 0
                    && (in_box(other2, other1, shared) || in_box(other1, shared, other2))
                {
                    return Err(Invalid("self-intersecting or overlapping hatch boundary"));
                }
                return Ok(());
            }
            if intersect(l1.a, l1.b, l2.a, l2.b)? {
                return Err(if l1.loop_idx == l2.loop_idx {
                    Invalid("self-intersecting or overlapping hatch boundary")
                } else {
                    Invalid("region boundaries touch or intersect")
                });
            }
            Ok(())
        }
        (MixedPrim::Arc(i), MixedPrim::Line(j)) | (MixedPrim::Line(j), MixedPrim::Arc(i)) => {
            let a = *arcs.get(i).ok_or(UNCERTAIN)?;
            let l = *lines.get(j).ok_or(UNCERTAIN)?;
            let share_a = a.loop_idx == l.loop_idx && (l.a_key == a.a_key || l.a_key == a.b_key);
            let share_b = a.loop_idx == l.loop_idx && (l.b_key == a.a_key || l.b_key == a.b_key);
            arc::disjoint_arc_segment(&a, l.a, l.b, share_a, share_b, budget)
        }
        (MixedPrim::Arc(i), MixedPrim::Arc(j)) => {
            let a1 = *arcs.get(i).ok_or(UNCERTAIN)?;
            let a2 = *arcs.get(j).ok_or(UNCERTAIN)?;
            let mut shared = Vec::new();
            if a1.loop_idx == a2.loop_idx {
                if a1.a_key == a2.a_key || a1.a_key == a2.b_key {
                    push(&mut shared, a1.a)?;
                }
                if a1.b_key == a2.a_key || a1.b_key == a2.b_key {
                    push(&mut shared, a1.b)?;
                }
            }
            arc::disjoint_arc_arc(&a1, &a2, &shared, budget)
        }
        (MixedPrim::Circle(i), MixedPrim::Circle(j)) => {
            let (l1, c1) = *circles.get(i).ok_or(UNCERTAIN)?;
            let (l2, c2) = *circles.get(j).ok_or(UNCERTAIN)?;
            if l1 == 0 || l2 == 0 {
                let (outer, hole) = if l1 == 0 { (c1, c2) } else { (c2, c1) };
                if hole.radius < outer.radius
                    && circle::dist_sq_minus_sq_sign(
                        hole.center,
                        outer.center,
                        outer.radius,
                        -hole.radius,
                        budget,
                    )? < 0
                {
                    return Ok(());
                }
                return Err(Invalid(
                    "circular hatch hole must be strictly inside outer circle",
                ));
            }
            circle::disjoint_circles(c1, c2, budget)
        }
        (MixedPrim::Circle(i), MixedPrim::Line(j)) | (MixedPrim::Line(j), MixedPrim::Circle(i)) => {
            let (c_loop, c) = *circles.get(i).ok_or(UNCERTAIN)?;
            let l = *lines.get(j).ok_or(UNCERTAIN)?;
            // A segment strictly inside a circular outer (by convexity of the disk) never
            // touches or crosses the circle boundary.
            if c_loop == 0
                && circle::point_strictly_inside(l.a, c, budget)?
                && circle::point_strictly_inside(l.b, c, budget)?
            {
                return Ok(());
            }
            circle::disjoint_circle_segment(c, l.a, l.b, budget)
        }
        (MixedPrim::Circle(i), MixedPrim::Arc(j)) | (MixedPrim::Arc(j), MixedPrim::Circle(i)) => {
            let (_, c) = *circles.get(i).ok_or(UNCERTAIN)?;
            let a = *arcs.get(j).ok_or(UNCERTAIN)?;
            arc::disjoint_arc_circle(&a, c, budget)
        }
    }
}
