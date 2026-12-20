//! Contour edits past the end of a shared flange corner.

use super::refusal::CornerTailRefusal;
use cad_values::Vec2;
use cad_values::{Loop2, Region2, Seg2};
use solidcraft_math::prelude::*;

/// One original outer segment consumed by a contour edit. `whole` is false when
/// the complete input is not certified retained. These are construction indices, not matches.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CornerTailParent {
    /// Index in the original input contour's outer loop.
    pub segment: usize,
    /// Whether this output certifies that the complete original parent remains.
    pub whole: bool,
}

/// Geometry and optional complete parent sets for its actual outer segments.
/// The current construction consumes at most three original contour segments when
/// removing a previous step; splitting that result adds no parents. New bridges
/// and any set that cannot fit those three slots are explicitly unknown.
#[derive(Clone, Debug)]
pub struct CornerTailWithHistory {
    /// The same edited geometry returned by the geometry-only entrypoint.
    pub region: Region2,
    /// Complete original-input parents per output segment; missing or None is unknown.
    pub outer: Vec<Option<[Option<CornerTailParent>; 3]>>,
}

fn identity(segment: usize) -> [Option<CornerTailParent>; 3] {
    [Some(CornerTailParent { segment, whole: true }), None, None]
}

fn compose(input: &[Option<[Option<CornerTailParent>; 3]>], parents: Option<[Option<CornerTailParent>; 3]>) -> Option<[Option<CornerTailParent>; 3]> {
    let mut result: [Option<CornerTailParent>; 3] = [None; 3];
    for parent in parents?.into_iter().flatten() {
        for mut source in input.get(parent.segment).copied().flatten()?.into_iter().flatten() {
            source.whole &= parent.whole;
            if let Some(existing) = result.iter_mut().flatten().find(|p| p.segment == source.segment) {
                existing.whole &= source.whole;
            } else {
                *result.iter_mut().find(|p| p.is_none())? = Some(source);
            }
        }
    }
    Some(result)
}

/// Sets a straight side back, preserving holes in `region`.
///
/// `from` is the side's base in the panel chart, `m` its unit direction,
/// and `rise` its original length. `h` is the distance from `from` where the
/// setback begins; `into` is the unit direction into the panel and `by` is
/// the setback distance.
///
/// Returns `None` if the straight side or its straight successor cannot be
/// found, or the step cannot meet that successor without reversing it.
pub fn set_back_past(region: &Region2, from: Vec2, m: Vec2, rise: f64, h: f64, into: Vec2, by: f64) -> Option<Region2> {
    set_back_past_impl(region, from, m, rise, h, into, by, None, None, false).map(|out| out.region)
}

/// Like [`set_back_past`], using `past_line` as the continuation line when the corner step
/// collapsed the adjacent edge.
///
/// With `run`, the setback lasts only as far along the side past `h` as [`SideRun`] says.
pub fn set_back_past_to_line(
    region: &Region2,
    from: Vec2,
    m: Vec2,
    rise: f64,
    h: f64,
    into: Vec2,
    by: f64,
    past_line: Option<[Vec2; 2]>,
    run: Option<SideRun>,
) -> Option<Region2> {
    set_back_past_impl(region, from, m, rise, h, into, by, past_line, run, false).map(|out| out.region)
}

/// A setback that lasts only `run` along the side past its start: the side then steps back out
/// along `way` (square to itself with none) and keeps its line to its top. A run that would reach
/// the top sets the whole side back, as with no run. `own`, the ends of the straight edge the
/// side was before it was moved onto its line (from the corner), has the step run to that edge
/// instead, on either side of the line, and the side follow it, the edge past the side running to
/// that edge's end again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideRun {
    pub run: f64,
    pub way: Option<Vec2>,
    pub own: Option<[Vec2; 2]>,
}

/// How far past the shared side a corner's setback lasted (`old`) and is to last (`new`), along
/// the side's line, where the side may be one set back only for a run (see [`SideRun`]), and the
/// unit `way` its step out runs (square to the side with none). `old` is the most the old run can
/// have been (the side shows where it stopped short of that); `rests` says it may have been none
/// at all, the side then stepping from the shared side's end straight to an edge of its own
/// inside its line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideRuns {
    pub old: f64,
    pub new: f64,
    pub way: Option<Vec2>,
    pub rests: bool,
}

/// The same contour edit with complete construction parents for its outer segments.
pub fn set_back_past_with_history(region: &Region2, from: Vec2, m: Vec2, rise: f64, h: f64, into: Vec2, by: f64) -> Option<CornerTailWithHistory> {
    set_back_past_impl(region, from, m, rise, h, into, by, None, None, true)
}

/// Like [`set_back_past_with_history`], using `past_line` as the continuation line when the
/// corner step collapsed the adjacent edge.
pub fn set_back_past_to_line_with_history(
    region: &Region2,
    from: Vec2,
    m: Vec2,
    rise: f64,
    h: f64,
    into: Vec2,
    by: f64,
    past_line: Option<[Vec2; 2]>,
    run: Option<SideRun>,
) -> Option<CornerTailWithHistory> {
    set_back_past_impl(region, from, m, rise, h, into, by, past_line, run, true)
}

fn set_back_past_impl(
    region: &Region2,
    from: Vec2,
    m: Vec2,
    rise: f64,
    h: f64,
    into: Vec2,
    by: f64,
    past_line: Option<[Vec2; 2]>,
    run: Option<SideRun>,
    trace: bool,
) -> Option<CornerTailWithHistory> {
    let segs = &region.outer.segs;
    let n = segs.len();
    let top = from + m * rise;
    let tol = rise.max(1.0) * 1e-9;
    let same = |p: Vec2, q: Vec2| p.dist(q) <= tol;
    let (k, side) = segs
        .iter()
        .enumerate()
        .find(|(_, g)| matches!(**g, Seg2::Line { a, b } if (same(a, from) && same(b, top)) || (same(a, top) && same(b, from))))?;
    let up = matches!(*side, Seg2::Line { a, .. } if same(a, from));
    if let Some(SideRun { run, way, own }) = run.filter(|side| side.run > tol && h + side.run < rise - tol) {
        // The side split where the setback ends, and its lower part set back to that line.
        let stop = from + m * (h + run);
        let halves = if up {
            [Seg2::Line { a: from, b: stop }, Seg2::Line { a: stop, b: top }]
        } else {
            [Seg2::Line { a: top, b: stop }, Seg2::Line { a: stop, b: from }]
        };
        let mut split = region.clone();
        split.outer.segs.splice(k..=k, halves);
        // A step that does not fit below the side's top (a slanted one that runs on past it)
        // leaves the whole side set back, as a run that reaches the top does.
        if let Some(mut out) = set_back_past_impl(&split, from, m, h + run, h, into, by, Some([stop + way.unwrap_or(into), stop]), None, trace) {
            if trace {
                let part = Some([Some(CornerTailParent { segment: k, whole: false }), None, None]);
                let sources: Vec<_> =
                    (0..=n).map(|i| if i == k || i == k + 1 { part } else { Some(identity(if i < k { i } else { i - 1 })) }).collect();
                out.outer = out.outer.into_iter().map(|parents| compose(&sources, parents)).collect();
            }
            let stepped = own.and_then(|own| out_to_own_edge(&out, stop, top, own, tol, trace));
            return Some(stepped.unwrap_or(out));
        }
    }
    let past_at = if past_line.is_none() {
        Some(if up { k.checked_add(1).filter(|next| *next < n).unwrap_or(0) } else { previous(k, n).unwrap_or(0) })
    } else {
        None
    };
    let (pa, pb) = if let Some([a, b]) = past_line {
        (a, b)
    } else {
        let idx = past_at?;
        let Seg2::Line { a, b } = *segs.get(idx)? else {
            return None;
        };
        (a, b)
    };
    let (p, q) = (from + m * h, from + m * h + into * by);
    let w = pb - pa;
    let cross = m.cross(w);
    if cross.abs() <= 1e-12 {
        return None;
    }
    let ahead = (pa - q).cross(w) / cross;
    let mut pts = if ahead > 0.0 {
        vec![from, p, q, q + m * ahead]
    } else {
        let across = into.cross(w);
        if across.abs() <= 1e-12 {
            return None;
        }
        vec![from, p, p + into * ((pa - p).cross(w) / across)]
    };
    let end = *pts.last()?;
    // A step that ends on the far end of the edge past the side (a setback already cut from the
    // side's other end, as deep) takes that whole edge.
    let takes_past = past_at.is_some() && same(end, if up { pb } else { pa });
    if past_at.is_some() {
        let kept = if up { pb - end } else { end - pa };
        if !takes_past && !(kept.dot(w) > 0.0) {
            return None;
        }
    } else if end.dist(top) > tol {
        pts.push(top);
    } else if let Some(last) = pts.last_mut() {
        *last = top;
    }
    if !up {
        pts.reverse();
    }
    let side: Vec<Seg2> = pts
        .windows(2)
        .filter_map(|pair| {
            let [a, b] = pair else { return None };
            Some(Seg2::Line { a: *a, b: *b })
        })
        .collect();
    let mut parents = if trace { (0..n).map(|segment| Some(identity(segment))).collect::<Vec<_>>() } else { Vec::new() };
    if trace
        && let Some(idx) = past_at
        && let Some(source) = parents.get_mut(idx)
    {
        *source = Some([Some(CornerTailParent { segment: idx, whole: false }), None, None]);
    }
    let mut side_parents = if trace { vec![None; side.len()] } else { Vec::new() };
    if let Some(first) = side_parents.first_mut() {
        *first = Some([Some(CornerTailParent { segment: k, whole: false }), None, None]);
    }
    if ahead > 0.0
        && let Some(relocated) = side_parents.get_mut(2)
    {
        *relocated = Some([Some(CornerTailParent { segment: k, whole: false }), None, None]);
    }
    if !up {
        side_parents.reverse();
    }
    let mut out = segs.clone();
    if let Some(idx) = past_at.filter(|_| !takes_past) {
        *out.get_mut(idx)? = if up { Seg2::Line { a: end, b: pb } } else { Seg2::Line { a: pa, b: end } };
    }
    let pieces = side.len();
    out.splice(k..=k, side);
    if trace {
        parents.splice(k..=k, side_parents);
    }
    if let Some(idx) = past_at.filter(|_| takes_past) {
        let idx = if idx > k { idx.checked_add(pieces)?.checked_sub(1)? } else { idx };
        if idx >= out.len() {
            return None;
        }
        out.remove(idx);
        if trace {
            parents.remove(idx);
        }
    }
    let outer = Loop2 { segs: out };
    if past_line.is_some() && solidcraft_kernel::affine::loop_crosses_itself(&outer, tol) == Some(true) {
        return None;
    }
    Some(CornerTailWithHistory { region: Region2 { outer, holes: region.holes.clone() }, outer: parents })
}

/// `notched`, a side set back for a run whose step ends at `stop` on its line and which then
/// runs to `top`, stepped instead to the straight edge `own` (from the corner end) the side was
/// before it was moved onto that line: the step runs along its own line to that edge, out past
/// the side's line or short of it, the side follows the edge to its end, and the edge past the
/// side runs to that end too (one that only joined the side's top to that end is dropped). `None`
/// where the step's line misses the edge, the edge past the side is no line through the edge's
/// end, or the outline would cross itself.
fn out_to_own_edge(
    notched: &CornerTailWithHistory,
    stop: Vec2,
    top: Vec2,
    [near, far]: [Vec2; 2],
    tol: f64,
    trace: bool,
) -> Option<CornerTailWithHistory> {
    let same = |p: Vec2, q: Vec2| p.dist(q) <= tol;
    // `q` on the stretch from `p` to `r`.
    let between = |p: Vec2, q: Vec2, r: Vec2| (p.dist(q) + q.dist(r) - p.dist(r)).abs() <= tol;
    let segs = &notched.region.outer.segs;
    let joins = |g: &Seg2, p: Vec2, q: Vec2| matches!(*g, Seg2::Line { a, b } if (same(a, p) && same(b, q)) || (same(a, q) && same(b, p)));
    let side = segs.iter().position(|g| joins(g, stop, top))?;
    let step = segs.iter().enumerate().position(|(i, g)| i != side && matches!(*g, Seg2::Line { a, b } if same(a, stop) || same(b, stop)))?;
    let floor = match *segs.get(step)? {
        Seg2::Line { a, b } if same(a, stop) => b,
        Seg2::Line { a, .. } => a,
        _ => return None,
    };
    let out = cad_geom::plate_layout::lines_meet(stop, stop - floor, near, far - near)?;
    if same(out, stop) || !between(near, out, far) || same(out, far) {
        return None;
    }
    // An edge as deep as the setback leaves no step: the set-back side runs straight on along it.
    let flush = same(out, floor);
    let past = segs.iter().enumerate().position(|(i, g)| i != side && matches!(*g, Seg2::Line { a, b } if same(a, top) || same(b, top)))?;
    let Seg2::Line { a, b } = *segs.get(past)? else { return None };
    let on = if same(a, top) { b } else { a };
    // An edge that only joins the side's top to the own edge's end (a side whose line met no
    // edge past it) goes with the top.
    let joined = same(far, on);
    if !joined && !(between(top, far, on) || between(far, top, on)) {
        return None;
    }
    let moved = |g: &Seg2, was: Vec2, to: Vec2| match *g {
        Seg2::Line { a, b } if same(a, was) => Seg2::Line { a: to, b },
        Seg2::Line { a, .. } => Seg2::Line { a, b: to },
        other => other,
    };
    let mut result = notched.clone();
    let segs = &mut result.region.outer.segs;
    *segs.get_mut(step)? = moved(segs.get(step)?, stop, out);
    *segs.get_mut(side)? = moved(&moved(segs.get(side)?, stop, out), top, far);
    if !joined {
        *segs.get_mut(past)? = moved(segs.get(past)?, top, far);
    }
    let mut gone: Vec<usize> = [(flush, step), (joined, past)].into_iter().filter_map(|(goes, index)| goes.then_some(index)).collect();
    gone.sort_unstable();
    for index in gone.into_iter().rev() {
        if index >= segs.len() {
            return None;
        }
        segs.remove(index);
        if index < result.outer.len() {
            result.outer.remove(index);
        }
    }
    let past = if flush && step < past { past.checked_sub(1)? } else { past };
    if solidcraft_kernel::affine::loop_crosses_itself(&result.region.outer, tol) == Some(true) {
        return None;
    }
    if trace
        && !joined
        && let Some(Some(parents)) = result.outer.get_mut(past)
    {
        for parent in parents.iter_mut().flatten() {
            parent.whole = false;
        }
    }
    Some(result)
}

fn previous(index: usize, count: usize) -> Option<usize> {
    index.checked_sub(1).or_else(|| count.checked_sub(1))
}

/// Restores a previous corner setback and applies the new setback to the same side.
///
/// `region` is the panel outline and `edge` gives the shared side's endpoints
/// in its chart, from the corner. `anchor_origin` and unit `anchor_direction` define a bend
/// edge of the panel from its start, along the one at the corner, and `bend_length` is the
/// bend's length along that edge. `old_cut` and `new_cut` are the previous and desired setback
/// distances.
///
/// `runs` gives how far past the shared side the previous setback lasted and the new one is to
/// last, where the side may be one set back only for a run (see [`set_back_past_to_line`]): such
/// a side keeps the edge it steps to, out past its line or short of it, and the step moves to the
/// new run's end, along its own way. A run of 0 leaves the side on its own edge from the shared
/// side's end. Without `runs`, and on a side set back to its top, the setback runs to the top as
/// before.
///
/// # Errors
/// The contour cannot be edited unambiguously or with straight edges.
pub fn retarget_corner_tail(
    region: &Region2,
    edge: [Vec2; 2],
    anchor_origin: Vec2,
    anchor_direction: Vec2,
    bend_length: f64,
    old_cut: f64,
    new_cut: f64,
    runs: Option<SideRuns>,
) -> Result<Region2, CornerTailRefusal> {
    retarget_corner_tail_impl(region, edge, anchor_origin, anchor_direction, bend_length, old_cut, new_cut, runs, false).map(|out| out.region)
}

/// The same contour edit with complete construction parents for its outer segments.
pub fn retarget_corner_tail_with_history(
    region: &Region2,
    edge: [Vec2; 2],
    anchor_origin: Vec2,
    anchor_direction: Vec2,
    bend_length: f64,
    old_cut: f64,
    new_cut: f64,
    runs: Option<SideRuns>,
) -> Result<CornerTailWithHistory, CornerTailRefusal> {
    retarget_corner_tail_impl(region, edge, anchor_origin, anchor_direction, bend_length, old_cut, new_cut, runs, true)
}

fn retarget_corner_tail_impl(
    region: &Region2,
    edge: [Vec2; 2],
    anchor_origin: Vec2,
    anchor_direction: Vec2,
    bend_length: f64,
    old_cut: f64,
    new_cut: f64,
    runs: Option<SideRuns>,
    trace: bool,
) -> Result<CornerTailWithHistory, CornerTailRefusal> {
    let [from, end] = edge;
    let direction = (end - from).normalized().ok_or(CornerTailRefusal::NoLength)?;
    let along = if (from - anchor_origin).dot(anchor_direction) < bend_length / 2.0 { anchor_direction } else { -anchor_direction };
    let into = (along - direction * along.dot(direction)).normalized().ok_or(CornerTailRefusal::AlongBend)?;
    let rise_axis = if along.perp().dot(direction) > 0.0 { along.perp() } else { -along.perp() };
    replace_setback(region, from, end, into, rise_axis, old_cut, new_cut, runs, trace)
}

/// The lower end of the straight side through `from` along `direction`: `from`, or the end behind
/// it of the one outline segment that runs on through it (a side that starts back past the corner,
/// beside its bend's end). `into` is the unit direction square to the side.
fn side_foot(region: &Region2, from: Vec2, direction: Vec2, into: Vec2, tolerance: f64) -> Vec2 {
    use cad_geom::circle_points::off_line;
    let turn = off_line(from, into, from + direction);
    let ahead = |p: Vec2| off_line(from, into, p) * turn;
    let on_line = |p: Vec2| off_line(from, direction, p).abs() <= tolerance;
    let mut feet = region.outer.segs.iter().filter_map(|segment| {
        let Seg2::Line { a, b } = *segment else { return None };
        let (low, high) = if ahead(a) < ahead(b) { (a, b) } else { (b, a) };
        (on_line(low) && on_line(high) && ahead(low) < -tolerance && ahead(high) > tolerance).then_some(low)
    });
    match (feet.next(), feet.next()) {
        (Some(foot), None) => foot,
        _ => from,
    }
}

/// A side set back only for a run past the shared side (see [`set_back_past_to_line`]), cut again
/// for `new_cut` and `new_run`. `outline` is the panel's outer loop and its parents with the step
/// of the old setback taken out: the side runs from `from` to where it leaves its line, `old_run`
/// past `end`. That place moves to the new run's end, along the edge the side steps out to where
/// it has one, and the new setback is cut up to there. A run of 0 leaves the side whole from
/// `end`; one that reaches the top of the side, or the end of the edge it steps out to, sets the
/// side back to its top. `None` where the outline is not such a side.
///
/// `inside` says a side that stands with no run may step in to an edge inside its line from
/// `end`: its last setback can have left it so, and it is no notch of the panel's own. A step that
/// cannot be cut where the new run ends sets the side back to its top, as a run that reaches the
/// top does.
fn restep(
    outline: (Vec<Seg2>, Vec<Option<[Option<CornerTailParent>; 3]>>),
    holes: &[Loop2],
    ends: [Vec2; 2],
    ways: [Vec2; 3],
    new_cut: f64,
    [old_run, new_run]: [f64; 2],
    inside: bool,
    trace: bool,
    tolerance: f64,
) -> Result<Option<CornerTailWithHistory>, CornerTailRefusal> {
    // Past any top the side can have.
    let whole = 1e6 * (ends[0].dist(ends[1]) + old_run + 1.0);
    match restep_once(outline.clone(), holes, ends, ways, new_cut, [old_run, new_run], inside, trace, tolerance) {
        Err(CornerTailRefusal::CannotSetBack) if new_run > tolerance && new_run < whole => {
            restep_once(outline, holes, ends, ways, new_cut, [old_run, whole], inside, trace, tolerance)
        }
        other => other,
    }
}

fn restep_once(
    (mut segs, mut origins): (Vec<Seg2>, Vec<Option<[Option<CornerTailParent>; 3]>>),
    holes: &[Loop2],
    [from, end]: [Vec2; 2],
    [direction, into, way]: [Vec2; 3],
    new_cut: f64,
    [old_run, new_run]: [f64; 2],
    inside: bool,
    trace: bool,
    tolerance: f64,
) -> Result<Option<CornerTailWithHistory>, CornerTailRefusal> {
    use cad_geom::circle_points::off_line;
    let same = |p: Vec2, q: Vec2| p.dist(q) <= tolerance;
    // How far `p` lies past `a` along the side, and into the panel from it.
    let turn = off_line(from, into, from + direction);
    let ahead = |a: Vec2, p: Vec2| off_line(a, into, p) * turn;
    let inward = |a: Vec2, p: Vec2| -off_line(a, direction, p) * turn;
    let height = from.dist(end);
    let stop = end + direction * old_run;
    let joins = |g: &Seg2, p: Vec2, q: Vec2| matches!(*g, Seg2::Line { a, b } if (same(a, p) && same(b, q)) || (same(a, q) && same(b, p)));
    let count = segs.len();
    let Some(side) = segs.iter().position(|g| joins(g, from, stop)) else { return Ok(None) };
    let forward = matches!(segs.get(side), Some(Seg2::Line { a, .. }) if same(*a, from));
    // The segments after the side, going away from `from`.
    let after = |steps: usize| if forward { (side + steps) % count } else { (side + count - steps % count) % count };
    let far_end = |segs: &[Seg2], index: usize, near: Vec2| match segs.get(index) {
        Some(Seg2::Line { a, b }) if same(*a, near) => Some(*b),
        Some(Seg2::Line { a, b }) if same(*b, near) => Some(*a),
        _ => None,
    };
    let Some(on) = far_end(&segs, after(1), stop) else { return Ok(None) };
    let (along, across) = (ahead(stop, on), inward(stop, on));
    let new_stop = end + direction * new_run;
    let mut place = |segs: &mut Vec<Seg2>, index: usize, was: Vec2, to: Vec2, known: bool| -> Result<(), CornerTailRefusal> {
        let segment = match segs.get(index).copied() {
            Some(Seg2::Line { a, b }) if same(a, was) => Seg2::Line { a: to, b },
            Some(Seg2::Line { a, b }) if same(b, was) => Seg2::Line { a, b: to },
            _ => return Err(CornerTailRefusal::CannotSetBack),
        };
        *segs.get_mut(index).ok_or(CornerTailRefusal::CannotSetBack)? = segment;
        if let Some(source) = origins.get_mut(index) {
            if known {
                for parent in source.iter_mut().flatten().flatten() {
                    parent.whole = false;
                }
            } else {
                *source = None;
            }
        }
        Ok(())
    };
    let mut gone = Vec::new();
    // Where a side's step runs in to its own edge no deeper than the new cut reaches.
    let mut shallow = None;
    // Where the side now leaves its line, and that line where the side then runs on along it.
    let (top, past) = if across.abs() <= tolerance && along > tolerance {
        if ahead(new_stop, on) > tolerance {
            place(&mut segs, side, stop, new_stop, true)?;
            place(&mut segs, after(1), stop, new_stop, true)?;
            (new_stop, Some([new_stop + way, new_stop]))
        } else {
            place(&mut segs, side, stop, on, false)?;
            gone.push(after(1));
            (on, None)
        }
    } else if across.abs() > tolerance && (across < 0.0 || inside || old_run > tolerance) && off_line(stop, way, on).abs() <= tolerance {
        // The side steps to the edge it had before the corner was closed, which rises on from
        // there (a shorter flange's top, were its way the same, falls away instead).
        let Some(far) = far_end(&segs, after(2), on) else { return Ok(None) };
        if ahead(on, far) <= tolerance {
            return Ok(None);
        }
        let out = cad_geom::plate_layout::lines_meet(new_stop, way, on, far - on).ok_or(CornerTailRefusal::CannotSetBack)?;
        if ahead(out, far) > tolerance {
            // The step stays on the side of the line it was on.
            if inward(new_stop, out) * across <= tolerance * tolerance {
                return Err(CornerTailRefusal::CannotSetBack);
            }
            place(&mut segs, side, stop, new_stop, true)?;
            place(&mut segs, after(1), stop, new_stop, true)?;
            place(&mut segs, after(1), on, out, true)?;
            place(&mut segs, after(2), on, out, true)?;
            if across > 0.0 && new_cut >= inward(new_stop, out) - tolerance {
                shallow = Some(out);
            }
            (new_stop, None)
        } else {
            let beyond = far_end(&segs, after(3), far).ok_or(CornerTailRefusal::CannotSetBack)?;
            let top = cad_geom::plate_layout::lines_meet(from, direction, far, beyond - far).ok_or(CornerTailRefusal::ParallelEdgePastTrim)?;
            if ahead(end, top) <= tolerance {
                return Err(CornerTailRefusal::ShortTrim);
            }
            // An edge that would turn round to end there is not the one the side ran up to: the
            // side keeps the run it had.
            if !same(top, beyond) && !cad_geom::corner_step::same_way([far, beyond], [top, beyond], tolerance) {
                return Ok(None);
            }
            place(&mut segs, side, stop, top, false)?;
            gone.extend([after(1), after(2)]);
            if same(top, beyond) {
                // That edge came back to the side's line, which runs on from there.
                gone.push(after(3));
                (top, Some([top + into, top]))
            } else {
                place(&mut segs, after(3), far, top, true)?;
                (top, None)
            }
        }
    } else {
        return Ok(None);
    };
    gone.sort_unstable();
    for index in gone.into_iter().rev() {
        if index >= segs.len() {
            return Err(CornerTailRefusal::CannotSetBack);
        }
        segs.remove(index);
        if trace && index < origins.len() {
            origins.remove(index);
        }
    }
    let base = CornerTailWithHistory { region: Region2 { outer: Loop2 { segs }, holes: holes.to_vec() }, outer: origins };
    let stepped = same(top, new_stop);
    let result = if new_cut.abs() <= 1e-12 || (stepped && new_run <= tolerance) {
        base
    } else if let Some(out) = shallow {
        cut_to_step(base, [from, end, new_stop, out], [direction, into, way], new_cut, tolerance).ok_or(CornerTailRefusal::CannotSetBack)?
    } else {
        let Some(mut cut) = set_back_past_impl(&base.region, from, direction, from.dist(top), height, into, new_cut, past, None, trace) else {
            // A side taken back to its top that cannot be cut there keeps its old run.
            return if stepped { Err(CornerTailRefusal::CannotSetBack) } else { Ok(None) };
        };
        if trace {
            cut.outer = cut.outer.into_iter().map(|parents| compose(&base.outer, parents)).collect();
        }
        cut
    };
    if solidcraft_kernel::affine::loop_crosses_itself(&result.region.outer, tolerance) == Some(true) {
        return Err(CornerTailRefusal::CannotSetBack);
    }
    Ok(Some(result))
}

/// `base`, whose side runs from `from` up its line to `stop` and steps there along `way` in to
/// `out` on its own edge, set back by `cut` from `end`, where the cut reaches as deep as `out`
/// lies or deeper: the set-back side runs to the step's line and the step from there out to the
/// edge (a step's line that meets the cut at `end` before the set-back side leaves that side
/// out). `None` where the outline is not such a side.
fn cut_to_step(
    base: CornerTailWithHistory,
    [from, end, stop, out]: [Vec2; 4],
    [direction, into, way]: [Vec2; 3],
    cut: f64,
    tolerance: f64,
) -> Option<CornerTailWithHistory> {
    let same = |p: Vec2, q: Vec2| p.dist(q) <= tolerance;
    let joins = |g: &Seg2, p: Vec2, q: Vec2| matches!(*g, Seg2::Line { a, b } if (same(a, p) && same(b, q)) || (same(a, q) && same(b, p)));
    let CornerTailWithHistory { region: Region2 { outer: Loop2 { mut segs }, holes }, outer: mut origins } = base;
    let side = segs.iter().position(|g| joins(g, from, stop))?;
    let step = segs.iter().position(|g| joins(g, stop, out))?;
    let forward = matches!(segs.get(side), Some(Seg2::Line { a, .. }) if same(*a, from));
    let floor = end + into * cut;
    let reached = cad_geom::plate_layout::lines_meet(floor, direction, stop, way)?;
    let short = cad_geom::corner_step::foot(floor, direction, reached).0 <= tolerance;
    let met = if short { cad_geom::plate_layout::lines_meet(end, into, stop, way)? } else { reached };
    if short && cad_geom::corner_step::foot(end, into, met).0 * cut <= tolerance * tolerance {
        return None;
    }
    let part = |index: usize| {
        origins.get(index).copied().flatten().map(|mut parents| {
            for parent in parents.iter_mut().flatten() {
                parent.whole = false;
            }
            parents
        })
    };
    let (of_side, of_step) = (part(side), part(step));
    let mut points =
        if short { vec![(from, of_side), (end, None), (met, of_step)] } else { vec![(from, of_side), (end, None), (floor, of_side), (met, of_step)] };
    if same(met, out) {
        points.pop();
    }
    let mut pieces: Vec<_> = points
        .iter()
        .zip(points.iter().skip(1).map(|(p, _)| *p).chain([out]))
        .map(|((a, parents), b)| (if forward { Seg2::Line { a: *a, b } } else { Seg2::Line { a: b, b: *a } }, *parents))
        .collect();
    if !forward {
        pieces.reverse();
    }
    let (low, high) = (side.min(step), side.max(step));
    let traced = origins.len() == segs.len();
    segs.remove(high);
    segs.remove(low);
    if traced {
        origins.remove(high);
        origins.remove(low);
    }
    // The two are neighbours: side by side, or the outline's last and first.
    let at = if high == low + 1 { low } else { segs.len() };
    segs.splice(at..at, pieces.iter().map(|(segment, _)| *segment));
    if traced {
        origins.splice(at..at, pieces.iter().map(|(_, parents)| *parents));
    }
    Some(CornerTailWithHistory { region: Region2 { outer: Loop2 { segs }, holes }, outer: origins })
}

fn replace_setback(
    region: &Region2,
    from: Vec2,
    end: Vec2,
    into: Vec2,
    rise_axis: Vec2,
    old_cut: f64,
    new_cut: f64,
    runs: Option<SideRuns>,
    trace: bool,
) -> Result<CornerTailWithHistory, CornerTailRefusal> {
    let direction = (end - from).normalized().ok_or(CornerTailRefusal::NoLength)?;
    let from = side_foot(region, from, direction, into, from.dist(end).max(1.0) * 1e-9);
    let height = from.dist(end);
    let tolerance = height.max(1.0) * 1e-9;
    let same = |first: Vec2, second: Vec2| first.dist(second) <= tolerance;
    let way = runs.and_then(|runs| runs.way).unwrap_or(into);
    let rests = runs.is_some_and(|runs| runs.rests);
    let runs = runs.map(|runs| [runs.old.max(0.0), runs.new.max(0.0)]);
    // A side whose last setback had no run was left as it stood, split at the shared side's end.
    if let Some(runs) = runs.filter(|[old_run, _]| *old_run <= tolerance) {
        let outline = (
            region.outer.segs.clone(),
            if trace { (0..region.outer.segs.len()).map(|segment| Some(identity(segment))).collect() } else { Vec::new() },
        );
        if let Some(stepped) = restep(outline, &region.holes, [from, end], [direction, into, way], new_cut, runs, true, trace, tolerance)? {
            return Ok(stepped);
        }
    }
    let old_end = end + into * old_cut;
    let mut restored = region.clone();
    let mut origins = if trace { (0..region.outer.segs.len()).map(|segment| Some(identity(segment))).collect::<Vec<_>>() } else { Vec::new() };
    let mut collapsed_past = None;
    if old_cut.abs() > 1e-12 {
        // The step at the shared side's end: as deep as the old cut, with the set-back side
        // running on from it, or shallower where the side's step out past the other flange's top
        // met it first (a setback with a run too short to leave a set-back side).
        let depth = |tip: Vec2| cad_geom::corner_step::foot(end, into, tip).0;
        let stepped = |tip: Vec2| {
            let deep = depth(tip);
            cad_geom::circle_points::off_line(end, into, tip).abs() <= tolerance
                && deep * old_cut > 0.0
                && deep.abs() <= old_cut.abs() + tolerance
                // Only a side said to have a run has a step cut short by it.
                && (runs.is_some() || same(tip, old_end))
        };
        // A step cut short is followed by the side's step out, along its way.
        let count = region.outer.segs.len();
        let steps_out = |index: usize, forward: bool, tip: Vec2| {
            let next = if forward { (index + 1) % count.max(1) } else { (index + count.max(1) - 1) % count.max(1) };
            let on = match region.outer.segs.get(next) {
                Some(Seg2::Line { b, .. }) if forward => *b,
                Some(Seg2::Line { a, .. }) => *a,
                _ => return false,
            };
            !same(tip, on) && cad_geom::circle_points::off_line(tip, way, on).abs() <= tolerance
        };
        let mut steps = region.outer.segs.iter().enumerate().filter_map(|(index, segment)| match *segment {
            Seg2::Line { a, b } if same(a, end) && stepped(b) && (same(b, old_end) || steps_out(index, true, b)) => {
                Some((index, true, same(b, old_end)))
            }
            Seg2::Line { a, b } if same(b, end) && stepped(a) && (same(a, old_end) || steps_out(index, false, a)) => {
                Some((index, false, same(a, old_end)))
            }
            _ => None,
        });
        if let Some((step, forward, full)) = steps.next() {
            if steps.next().is_some() || region.outer.segs.len() < 4 {
                return Err(CornerTailRefusal::AmbiguousTrim);
            }
            let count = region.outer.segs.len();
            // The side, its step and (a full step's) set-back side, in the outline's order.
            let taken = if full { 3 } else { 2 };
            let start = if forward || full { previous(step, count).ok_or(CornerTailRefusal::MissingContour)? } else { step };
            let mut segments: Vec<_> = region.outer.segs.iter().cycle().skip(start).take(count).copied().collect();
            let (Some(Seg2::Line { a: first_start, b: first_end }), Some(Seg2::Line { a: last_start, b: last_end })) =
                (segments.first().copied(), segments.get(taken - 1).copied())
            else {
                return Err(CornerTailRefusal::ModifiedTrim);
            };
            let (top, connected) = if forward {
                (last_end, same(first_start, from) && same(first_end, end) && (!full || same(last_start, old_end)))
            } else {
                (first_start, (!full || same(first_end, old_end)) && same(last_start, end) && same(last_end, from))
            };
            let past = if forward { taken } else { count - 1 };
            let Some(Seg2::Line { a: past_start, b: past_end }) = segments.get(past).copied() else {
                return Err(CornerTailRefusal::CurvedEdgePastTrim);
            };
            if !connected
                || !same(if forward { past_start } else { past_end }, top)
                || (full && (direction.cross(top - old_end).abs() > tolerance || (top - old_end).dot(direction) <= tolerance))
            {
                return Err(CornerTailRefusal::ModifiedTrim);
            }
            let past_dir = past_end - past_start;
            let cross = direction.cross(past_dir);
            // A set-back side that runs straight on into the edge past it stepped to that edge
            // where it lay as deep as the cut: its step out has no length, and left the side's
            // line along the step's way from there.
            // Only as far up as the run can have been, and not where the edge then comes back
            // to the side's line (another corner's setback, run into this one's).
            let returns = match segments.get(if forward { taken + 1 } else { count.saturating_sub(2) }) {
                Some(Seg2::Line { a, b }) => cad_geom::circle_points::off_line(from, direction, if forward { *b } else { *a }).abs() <= tolerance,
                _ => true,
            };
            let flush = if full && !returns && cross.abs() <= 1e-12 { cad_geom::plate_layout::lines_meet(top, way, from, direction) } else { None };
            let flush = flush.filter(|left| {
                let up = cad_geom::corner_step::foot(end, direction, *left).0;
                runs.is_some_and(|[old_run, _]| up > tolerance && up <= old_run + tolerance)
            });
            let original_top = match flush {
                Some(left) => left,
                None => (cross.abs() > 1e-12)
                    .then(|| from + direction * ((past_start - from).cross(past_dir) / cross))
                    .ok_or(CornerTailRefusal::ParallelEdgePastTrim)?,
            };
            if (original_top - from).dot(direction) <= height + tolerance {
                return Err(CornerTailRefusal::ShortTrim);
            }
            if trace {
                origins = origins.iter().cycle().skip(start).take(count).copied().collect();
            }
            let past_far = if forward { past_end } else { past_start };
            if flush.is_some() {
                // The edge past the side is whole from the step's end.
            } else if same(original_top, past_far) {
                if count < 6 {
                    return Err(CornerTailRefusal::ModifiedTrim);
                }
                collapsed_past = Some([past_start, past_end]);
                segments.remove(past);
                if trace {
                    origins.remove(past);
                }
            } else {
                if let Some(segment) = segments.get_mut(past) {
                    *segment = if forward { Seg2::Line { a: original_top, b: past_end } } else { Seg2::Line { a: past_start, b: original_top } };
                }
                if trace && let Some(source) = origins.get_mut(past) {
                    *source = source.map(|mut ps| {
                        for p in ps.iter_mut().flatten() {
                            p.whole = false;
                        }
                        ps
                    });
                }
            }
            let side = if forward { Seg2::Line { a: from, b: original_top } } else { Seg2::Line { a: original_top, b: from } };
            let bridge = flush.map(|_| if forward { Seg2::Line { a: original_top, b: top } } else { Seg2::Line { a: top, b: original_top } });
            segments.splice(0..taken, if forward { [Some(side), bridge] } else { [bridge, Some(side)] }.into_iter().flatten());
            if trace {
                // The bridge is removed and the displaced side is replaced.
                // Only the side already on the restored line survives whole.
                let consumed = Some(if full {
                    [
                        Some(CornerTailParent { segment: 0, whole: forward }),
                        Some(CornerTailParent { segment: 1, whole: false }),
                        Some(CornerTailParent { segment: 2, whole: !forward }),
                    ]
                } else {
                    [Some(CornerTailParent { segment: 0, whole: forward }), Some(CornerTailParent { segment: 1, whole: !forward }), None]
                });
                let replacement = compose(&origins, consumed);
                let step_out = flush.map(|_| None);
                origins.splice(0..taken, if forward { [Some(replacement), step_out] } else { [step_out, Some(replacement)] }.into_iter().flatten());
            }
            restored.outer.segs = segments;
        }
    }
    // A side that kept a shorter run than its join's own, or none, is taken up from where it
    // stands.
    let stands = restored
        .outer
        .segs
        .iter()
        .filter_map(|segment| match *segment {
            Seg2::Line { a, b } if same(a, from) => Some(b),
            Seg2::Line { a, b } if same(b, from) => Some(a),
            _ => None,
        })
        .find(|top| cad_geom::circle_points::off_line(from, direction, *top).abs() <= tolerance && from.dist(*top) > end.dist(*top))
        .map(|top| (from.dist(top) - height).max(0.0));
    let runs = runs.map(|[old_run, new_run]| [stands.filter(|run| *run < old_run).unwrap_or(old_run), new_run]);
    if let Some(runs) = runs
        && let Some(stepped) = restep(
            (restored.outer.segs.clone(), origins.clone()),
            &region.holes,
            [from, end],
            [direction, into, way],
            new_cut,
            runs,
            rests,
            trace,
            tolerance,
        )?
    {
        return Ok(stepped);
    }
    let mut sides = restored.outer.segs.iter().filter_map(|segment| {
        let Seg2::Line { a, b } = *segment else {
            return None;
        };
        let top = if same(a, from) {
            b
        } else if same(b, from) {
            a
        } else {
            return None;
        };
        let rise = (top - from).dot(direction);
        (rise > height + tolerance && direction.cross(top - from).abs() <= tolerance).then_some(rise)
    });
    let Some(rise) = sides.next() else {
        if restored.outer.segs.iter().any(|segment| {
            let start = segment.start();
            let finish = segment.end();
            [end, old_end].into_iter().any(|tip| {
                (same(start, tip) && (finish - tip).dot(rise_axis) > tolerance) || (same(finish, tip) && (start - tip).dot(rise_axis) > tolerance)
            })
        }) {
            return Err(CornerTailRefusal::ModifiedSide);
        }
        return Ok(CornerTailWithHistory { region: restored, outer: origins });
    };
    if sides.next().is_some() {
        return Err(CornerTailRefusal::AmbiguousSide);
    }
    // With no run a panel is not cut past the shared side, set back to its top before or not.
    if new_cut.abs() <= 1e-12 || runs.is_some_and(|[_, new_run]| new_run <= tolerance) {
        return Ok(CornerTailWithHistory { region: restored, outer: origins });
    }
    // A side whose setback was taken out is still split where it ended, its own line running on
    // past the split: the new setback ends there too.
    let top = from + direction * rise;
    let runs_on = restored.outer.segs.iter().any(|segment| {
        let Seg2::Line { a, b } = *segment else { return false };
        let far = if same(a, top) {
            b
        } else if same(b, top) {
            a
        } else {
            return false;
        };
        cad_geom::circle_points::off_line(from, direction, far).abs() <= tolerance && from.dist(far) > rise + tolerance
    });
    let past = collapsed_past.or(runs_on.then_some([top + into, top]));
    let mut result =
        set_back_past_impl(&restored, from, direction, rise, height, into, new_cut, past, None, trace).ok_or(CornerTailRefusal::CannotSetBack)?;
    if trace {
        result.outer = result.outer.into_iter().map(|p| compose(&origins, p)).collect();
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(points: &[[f64; 2]]) -> Region2 {
        let segs = points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .map(|(&[ax, ay], &[bx, by])| Seg2::Line { a: Vec2::new(ax, ay), b: Vec2::new(bx, by) })
            .collect();
        Region2 { outer: Loop2 { segs }, holes: Vec::new() }
    }

    #[test]
    fn corner_tail_ignores_unrelated_high_material_but_refuses_a_modified_continuation() {
        let from = Vec2::new(0.0, 0.0);
        let end = Vec2::new(0.0, 2.0);
        let run = |region: &Region2| retarget_corner_tail(region, [from, end], from, Vec2::new(1.0, 0.0), 10.0, 0.5, 1.0, None);
        for (points, refused) in [
            ([[0.0, 0.0], [0.0, 2.0], [3.0, 2.0], [3.0, 4.0], [6.0, 0.0]], false),
            ([[0.0, 0.0], [0.0, 2.0], [0.5, 2.25], [0.5, 4.0], [6.0, 0.0]], true),
        ] {
            let mut panel = region(&points);
            assert_eq!(run(&panel).err(), refused.then_some(CornerTailRefusal::ModifiedSide));
            panel.outer = panel.outer.reversed();
            assert_eq!(run(&panel).err(), refused.then_some(CornerTailRefusal::ModifiedSide));
        }
    }
    #[test]
    fn a_corner_setback_reports_retained_trimmed_and_new_boundary_runs() {
        let input = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        let out = set_back_past_with_history(&input, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 10.0, 4.0, Vec2::new(1.0, 0.0), 1.0).unwrap();
        let child = |segment| Some([Some(CornerTailParent { segment, whole: false }), None, None]);
        assert_eq!(out.outer, vec![Some(identity(0)), Some(identity(1)), child(2), child(3), None, child(3)]);
        assert_eq!(out.region.outer.segs.len(), 6);
        assert_eq!(out.region.holes, input.holes);
    }

    #[test]
    fn restoring_a_corner_step_records_every_consumed_original_boundary() {
        let input = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        let stepped = set_back_past(&input, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 10.0, 4.0, Vec2::new(1.0, 0.0), 1.0).unwrap();
        let out = retarget_corner_tail_with_history(
            &stepped,
            [Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0)],
            Vec2::new(0.0, 0.0),
            Vec2::new(1.0, 0.0),
            10.0,
            1.0,
            0.0,
            None,
        )
        .unwrap();
        assert_eq!(
            out.outer[0],
            Some([
                Some(CornerTailParent { segment: 3, whole: false }),
                Some(CornerTailParent { segment: 4, whole: false }),
                Some(CornerTailParent { segment: 5, whole: true }),
            ])
        );
        assert_eq!(out.outer[1], Some(identity(0)));
        assert_eq!(out.outer[2], Some(identity(1)));
        assert_eq!(out.outer[3], Some([Some(CornerTailParent { segment: 2, whole: false }), None, None]));
        assert_eq!(out.region.outer.segs.len(), 4);
    }
    #[test]
    fn a_three_point_setback_reverses_the_new_bridge_parent_slot_with_its_contour() {
        let input = region(&[[0.0, 0.0], [0.0, 10.0], [10.0, 0.0]]);
        let child = |segment| Some([Some(CornerTailParent { segment, whole: false }), None, None]);
        let edit = |input: &Region2| {
            set_back_past_with_history(input, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 10.0, 4.0, Vec2::new(1.0, 0.0), 8.0).unwrap()
        };
        let forward = edit(&input);
        assert_eq!(forward.outer, vec![child(0), None, child(1), Some(identity(2))]);
        let mut reversed = input;
        reversed.outer = reversed.outer.reversed();
        let reverse = edit(&reversed);
        assert_eq!(reverse.outer, vec![Some(identity(0)), child(1), None, child(2)]);
    }

    #[test]
    fn restored_parent_extent_flags_follow_both_contour_directions() {
        let input = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        let stepped = set_back_past(&input, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 10.0, 4.0, Vec2::new(1.0, 0.0), 1.0).unwrap();
        for (reverse, indices, whole) in [(false, [3, 4, 5], [false, false, true]), (true, [0, 1, 2], [true, false, false])] {
            let source = if reverse { Region2 { outer: stepped.outer.reversed(), holes: stepped.holes.clone() } } else { stepped.clone() };
            let out = retarget_corner_tail_with_history(
                &source,
                [Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0)],
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                10.0,
                1.0,
                0.0,
                None,
            )
            .unwrap();
            let ordinary = retarget_corner_tail(
                &source,
                [Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0)],
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                10.0,
                1.0,
                0.0,
                None,
            )
            .unwrap();
            assert_eq!(out.region, ordinary);
            let parents = out.outer.iter().flatten().find(|parents| parents.iter().flatten().count() == 3).unwrap();
            assert_eq!(*parents, std::array::from_fn(|i| Some(CornerTailParent { segment: indices[i], whole: whole[i] })));
            let retained = if reverse { 0 } else { 5 };
            let original_side = source.outer.segs[retained];
            assert!(
                original_side == Seg2::Line { a: Vec2::new(0.0, 4.0), b: Vec2::new(0.0, 0.0) }
                    || original_side == Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, 4.0) }
            );
        }
    }

    #[test]
    fn set_back_past_to_line_uses_collapsed_continuation_line_for_both_orientations() {
        let input = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0]]);
        let past_line = Some([Vec2::new(1.0, 6.0), Vec2::new(0.0, 6.0)]);
        let child = |segment| Some([Some(CornerTailParent { segment, whole: false }), None, None]);
        for reverse in [false, true] {
            let source = if reverse { Region2 { outer: input.outer.reversed(), holes: Vec::new() } } else { input.clone() };
            let out = set_back_past_to_line_with_history(
                &source,
                Vec2::new(0.0, 0.0),
                Vec2::new(0.0, 1.0),
                6.0,
                4.0,
                Vec2::new(1.0, 0.0),
                1.0,
                past_line,
                None,
            )
            .unwrap();
            let plain = set_back_past_to_line(&source, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 6.0, 4.0, Vec2::new(1.0, 0.0), 1.0, past_line, None)
                .unwrap();
            assert_eq!(out.region, plain);
            assert!(set_back_past(&source, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 6.0, 4.0, Vec2::new(1.0, 0.0), 1.0).is_none());
            if reverse {
                assert_eq!(
                    out.outer,
                    vec![child(0), None, child(0), None, Some(identity(1)), Some(identity(2)), Some(identity(3)), Some(identity(4))]
                );
                assert_eq!(out.region, region(&[[0.0, 0.0], [0.0, 4.0], [1.0, 4.0], [1.0, 6.0], [0.0, 6.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]]));
            } else {
                assert_eq!(
                    out.outer,
                    vec![Some(identity(0)), Some(identity(1)), Some(identity(2)), Some(identity(3)), None, child(4), None, child(4)]
                );
                assert_eq!(out.region, region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0], [1.0, 6.0], [1.0, 4.0], [0.0, 4.0]]));
            }
        }
    }

    #[test]
    fn a_setback_with_a_run_ends_there_and_leaves_the_rest_of_the_side_on_its_line() {
        let input = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        let (from, up, into) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0));
        let notched = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0], [1.0, 6.0], [1.0, 4.0], [0.0, 4.0]]);
        let child = |segment| Some([Some(CornerTailParent { segment, whole: false }), None, None]);
        for reverse in [false, true] {
            let turned = |r: &Region2| if reverse { Region2 { outer: r.outer.reversed(), holes: Vec::new() } } else { r.clone() };
            let source = turned(&input);
            let out =
                set_back_past_to_line_with_history(&source, from, up, 10.0, 4.0, into, 1.0, None, Some(SideRun { run: 2.0, way: None, own: None }))
                    .unwrap();
            assert_eq!(out.region, turned(&notched));
            assert_eq!(
                set_back_past_to_line(&source, from, up, 10.0, 4.0, into, 1.0, None, Some(SideRun { run: 2.0, way: None, own: None })).unwrap(),
                out.region
            );
            let side = if reverse { 0 } else { 3 };
            let mut parents = vec![child(side), None, child(side), None, child(side)];
            let kept = |i| Some(identity(i));
            if reverse {
                parents.extend([kept(1), kept(2), kept(3)]);
            } else {
                parents.splice(0..0, [kept(0), kept(1), kept(2)]);
            }
            assert_eq!(out.outer, parents);
            // A run that reaches the side's top sets all of it back, as no run does.
            for run in [6.0, 7.0] {
                assert_eq!(
                    set_back_past_to_line(&source, from, up, 10.0, 4.0, into, 1.0, None, Some(SideRun { run, way: None, own: None })),
                    set_back_past(&source, from, up, 10.0, 4.0, into, 1.0)
                );
            }
            // A side that was the edge x = -1 before it was moved onto x = 0 steps out to that edge.
            let moved = turned(&region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]));
            let own = Some([Vec2::new(-1.0, 0.0), Vec2::new(-1.0, 10.0)]);
            let widened =
                set_back_past_to_line_with_history(&moved, from, up, 10.0, 4.0, into, 1.0, None, Some(SideRun { run: 2.0, way: None, own })).unwrap();
            assert_eq!(
                widened.region,
                turned(&region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [-1.0, 10.0], [-1.0, 6.0], [1.0, 6.0], [1.0, 4.0], [0.0, 4.0]]))
            );
            assert_eq!(widened.outer[if reverse { 5 } else { 2 }], child(if reverse { 1 } else { 2 }));
            // From the side's other end, a setback as deep whose run reaches the first joins it.
            let both = set_back_past_to_line(
                &out.region,
                Vec2::new(0.0, 10.0),
                -up,
                4.0,
                2.0,
                into,
                1.0,
                None,
                Some(SideRun { run: 3.0, way: None, own: None }),
            )
            .unwrap();
            assert_eq!(
                both,
                turned(&region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 8.0], [1.0, 8.0], [1.0, 6.0], [1.0, 4.0], [0.0, 4.0]]))
            );
            // Taken out and put back deeper, the setback ends where it did.
            let edge = [from, Vec2::new(0.0, 4.0)];
            let plain = retarget_corner_tail(&out.region, edge, from, into, 10.0, 1.0, 0.0, None).unwrap();
            assert_eq!(plain.outer.segs.len(), 5);
            let again = retarget_corner_tail(&plain, edge, from, into, 10.0, 0.0, 2.0, None).unwrap();
            let want = turned(&region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0], [2.0, 6.0], [2.0, 4.0], [0.0, 4.0]]));
            let cycle = |a: &Loop2, b: &Loop2| {
                a.segs.len() == b.segs.len()
                    && (0..a.segs.len()).any(|shift| (0..a.segs.len()).all(|i| a.segs[i] == b.segs[(i + shift) % a.segs.len()]))
            };
            assert!(cycle(&again.outer, &want.outer), "{again:?}");
        }
    }

    /// A side on x = 0, 10 long, that was the edge x = -1 before it was moved there, set back 1
    /// from 4 up it. Its step out runs at 45 degrees (the top of a leaning flange beside it): from
    /// where the setback stops on the side's line, both ways along that slant, to the set-back
    /// side and to the edge the side had.
    #[test]
    fn a_setback_steps_out_along_a_slanted_way_and_is_cut_again_along_it() {
        use std::f64::consts::FRAC_1_SQRT_2;

        let moved = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        let (from, up, into) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0));
        let own = Some([Vec2::new(-1.0, 0.0), Vec2::new(-1.0, 10.0)]);
        let edge = [from, Vec2::new(0.0, 4.0)];
        let cycle = |a: &Region2, b: &Region2| {
            let (a, b) = (&a.outer.segs, &b.outer.segs);
            a.len() == b.len() && (0..a.len()).any(|shift| (0..a.len()).all(|i| a[i].start().dist(b[(i + shift) % a.len()].start()) < 1e-12))
        };
        // Rising into the side: the setback stops 2 past, at (0, 6); the slant through there
        // meets the set-back side x = 1 at (1, 7) and the edge x = -1 at (-1, 5).
        let rising = Vec2::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2);
        let out = set_back_past_to_line(&moved, from, up, 10.0, 4.0, into, 1.0, None, Some(SideRun { run: 2.0, way: Some(rising), own })).unwrap();
        let made = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [-1.0, 10.0], [-1.0, 5.0], [1.0, 7.0], [1.0, 4.0], [0.0, 4.0]]);
        assert!(cycle(&out, &made), "{out:?}");
        // Cut again 2 deep for 3 past: through (0, 7), to (2, 9) and (-1, 6); and back.
        let runs = |old: f64, new: f64, way: Vec2| Some(SideRuns { old, new, way: Some(way), rests: false });
        let deeper = retarget_corner_tail(&out, edge, from, into, 10.0, 1.0, 2.0, runs(2.0, 3.0, rising)).unwrap();
        let want = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [-1.0, 10.0], [-1.0, 6.0], [2.0, 9.0], [2.0, 4.0], [0.0, 4.0]]);
        assert!(cycle(&deeper, &want), "{deeper:?}");
        assert!(cycle(&retarget_corner_tail(&deeper, edge, from, into, 10.0, 2.0, 1.0, runs(3.0, 2.0, rising)).unwrap(), &made));
        // Falling into the side, 0.5 past: the slant through (0, 4.5) meets the step at the
        // side's end at (0.5, 4) before the set-back side, which is left out, and the edge at
        // (-1, 5.5).
        let falling = Vec2::new(FRAC_1_SQRT_2, -FRAC_1_SQRT_2);
        let short = set_back_past_to_line(&moved, from, up, 10.0, 4.0, into, 1.0, None, Some(SideRun { run: 0.5, way: Some(falling), own })).unwrap();
        let made = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [-1.0, 10.0], [-1.0, 5.5], [0.5, 4.0], [0.0, 4.0]]);
        assert!(cycle(&short, &made), "{short:?}");
        // Cut again for 1.5 past, through (0, 5.5): the set-back side is back, to (1, 4.5), and
        // the edge is met at (-1, 6.5). The old run named too long is read from the side.
        let longer = retarget_corner_tail(&short, edge, from, into, 10.0, 1.0, 1.0, runs(0.8, 1.5, falling)).unwrap();
        let want = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [-1.0, 10.0], [-1.0, 6.5], [1.0, 4.5], [1.0, 4.0], [0.0, 4.0]]);
        assert!(cycle(&longer, &want), "{longer:?}");
        assert!(cycle(&retarget_corner_tail(&longer, edge, from, into, 10.0, 1.0, 1.0, runs(1.5, 0.5, falling)).unwrap(), &made));
        // A step whose slant would carry the set-back side past the side's top (5.5 past, the
        // slant through (0, 9.5) meets x = 1 at 10.5) leaves the whole side set back, made so
        // and cut again so.
        let whole = set_back_past(&moved, from, up, 10.0, 4.0, into, 1.0).unwrap();
        let over = SideRun { run: 5.5, way: Some(rising), own: None };
        assert_eq!(set_back_past_to_line(&moved, from, up, 10.0, 4.0, into, 1.0, None, Some(over)).unwrap(), whole);
        let stepped =
            set_back_past_to_line(&moved, from, up, 10.0, 4.0, into, 1.0, None, Some(SideRun { run: 2.0, way: Some(rising), own: None })).unwrap();
        assert!(
            cycle(&stepped, &region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0], [1.0, 7.0], [1.0, 4.0], [0.0, 4.0]])),
            "{stepped:?}"
        );
        let over = retarget_corner_tail(&stepped, edge, from, into, 10.0, 1.0, 1.0, runs(2.0, 5.5, rising)).unwrap();
        assert!(cycle(&over, &whole), "{over:?}");
        // The same with the outline running the other way round.
        let turned = |r: &Region2| Region2 { outer: r.outer.reversed(), holes: Vec::new() };
        let longer = retarget_corner_tail(&turned(&short), edge, from, into, 10.0, 1.0, 1.0, runs(0.8, 1.5, falling)).unwrap();
        assert!(cycle(&turned(&longer), &want), "{longer:?}");
    }

    /// A side on x = 0 that was the edge x = 0.5, inside it, before it was moved there: set back 1
    /// from 4 up it for 2, it steps back out from x = 1 to that edge. Cut again deeper than the
    /// edge lies, the set-back side still ends on the step's line and the step runs out to the
    /// edge; cut shallower, the step runs on in to it.
    #[test]
    fn a_side_whose_own_edge_lies_inside_its_line_is_cut_again_deeper_than_that_edge() {
        let moved = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
        let (from, up, into) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0));
        let own = Some([Vec2::new(0.5, 0.0), Vec2::new(0.5, 10.0)]);
        let edge = [from, Vec2::new(0.0, 4.0)];
        let cycle = |a: &Region2, b: &Region2| {
            let (a, b) = (&a.outer.segs, &b.outer.segs);
            a.len() == b.len() && (0..a.len()).any(|shift| (0..a.len()).all(|i| a[i].start().dist(b[(i + shift) % a.len()].start()) < 1e-12))
        };
        let shape = |cut: f64, run: f64| {
            let mut points = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.5, 10.0], [0.5, 4.0 + run]];
            if cut != 0.5 {
                points.push([cut, 4.0 + run]);
            }
            points.extend([[cut, 4.0], [0.0, 4.0]]);
            region(&points)
        };
        let runs = |old: f64, new: f64| Some(SideRuns { old, new, way: None, rests: false });
        for reverse in [false, true] {
            let turned = |r: &Region2| if reverse { Region2 { outer: r.outer.reversed(), holes: Vec::new() } } else { r.clone() };
            let made =
                set_back_past_to_line(&turned(&moved), from, up, 10.0, 4.0, into, 1.0, None, Some(SideRun { run: 2.0, way: None, own })).unwrap();
            assert!(cycle(&made, &turned(&shape(1.0, 2.0))), "{made:?}");
            // Set back as deep as the edge lies, the side runs straight on along it.
            let level =
                set_back_past_to_line_with_history(&turned(&moved), from, up, 10.0, 4.0, into, 0.5, None, Some(SideRun { run: 2.0, way: None, own }))
                    .unwrap();
            assert_eq!(level.outer.len(), level.region.outer.segs.len());
            assert!(cycle(&level.region, &turned(&shape(0.5, 2.0))), "{level:?}");
            let mut region = made;
            for (old, new) in [((1.0, 2.0), (2.0, 3.0)), ((2.0, 3.0), (0.25, 1.0)), ((0.25, 1.0), (0.5, 2.5)), ((0.5, 2.5), (1.0, 2.0))] {
                let out = retarget_corner_tail_with_history(&region, edge, from, into, 10.0, old.0, new.0, runs(old.1, new.1))
                    .unwrap_or_else(|reason| panic!("{old:?} to {new:?}, reversed {reverse}: {reason:?}"));
                assert_eq!(out.outer.len(), out.region.outer.segs.len());
                assert!(cycle(&out.region, &turned(&shape(new.0, new.1))), "{old:?} to {new:?}, reversed {reverse}: {:?}", out.region);
                assert!(cycle(&retarget_corner_tail(&region, edge, from, into, 10.0, old.0, new.0, runs(old.1, new.1)).unwrap(), &out.region));
                region = out.region;
            }
        }
    }

    /// A side whose line could end on no edge past it (that edge another corner's step, from
    /// (-1, 8) to (-3, 10)) leaves the line at the foot of its own far end and joins that end:
    /// stepped back to its own edge x = -1, the join is gone and the edge past it as it was.
    #[test]
    fn a_side_that_only_joins_its_own_far_end_keeps_the_edge_past_it() {
        let moved = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [-3.0, 10.0], [-1.0, 8.0], [0.0, 8.0]]);
        let (from, up, into) = (Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), Vec2::new(1.0, 0.0));
        let own = Some([Vec2::new(-1.0, 0.0), Vec2::new(-1.0, 8.0)]);
        for trace in [false, true] {
            let run = Some(SideRun { run: 2.0, way: None, own });
            let out = if trace {
                let out = set_back_past_to_line_with_history(&moved, from, up, 8.0, 4.0, into, 1.0, None, run).unwrap();
                assert_eq!(out.outer.len(), out.region.outer.segs.len());
                out.region
            } else {
                set_back_past_to_line(&moved, from, up, 8.0, 4.0, into, 1.0, None, run).unwrap()
            };
            let want = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [-3.0, 10.0], [-1.0, 8.0], [-1.0, 6.0], [1.0, 6.0], [1.0, 4.0], [0.0, 4.0]]);
            assert_eq!(out, want);
            // Cut again for a run past its own edge's end, the side is set back as far as the
            // edge past that end, which runs on down to it; that edge does not turn round.
            let edge = [from, Vec2::new(0.0, 4.0)];
            let whole = retarget_corner_tail(&out, edge, from, into, 10.0, 1.0, 1.0, Some(SideRuns { old: 2.0, new: 10.0, way: None, rests: false }))
                .unwrap();
            let want = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [-3.0, 10.0], [1.0, 6.0], [1.0, 4.0], [0.0, 4.0]]);
            assert_eq!(whole.outer.segs.len(), want.outer.segs.len(), "{whole:?}");
            assert!(want.outer.segs.iter().all(|w| whole.outer.segs.iter().any(|g| g.start().dist(w.start()) < 1e-12)), "{whole:?}");
        }
    }

    /// A web 50 wide and 59 long with a return's corner at each end of one side (#34161). The side
    /// lies on x = 1 beside each return, for 9 from y = 0 and for 9 up from the far wall's bend at
    /// y = -58 (it starts a thickness behind that bend, at -59), and on x = 0, the edge it had,
    /// between them. A mitre at gap 1 set it back c = 1/√2 for c past each return. Each corner is
    /// cut again from its own end, whichever bend the caller names: a butt at gap 2 sets the side
    /// back √2 for √2 past the return; a covered side at gap 1 is set back 1 for 1; a covering one
    /// is not cut past the return at all; and the first mitre again is the outline as it was.
    #[test]
    fn a_side_set_back_for_a_run_is_cut_again_at_either_end_and_keeps_its_own_edge() {
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let outline = |near: &[(f64, f64)], far: &[(f64, f64)]| {
            let mut points = vec![(1.0, 0.0)];
            points.extend_from_slice(near);
            points.extend_from_slice(far);
            points.extend([(1.0, -59.0), (50.0, -59.0), (50.0, 0.0)]);
            Region2 { outer: Loop2::polygon(&points.into_iter().map(|(x, y)| Vec2::new(x, y)).collect::<Vec<_>>()), holes: Vec::new() }
        };
        let near = |cut: f64, run: f64| {
            if run == 0.0 { vec![(1.0, -9.0), (0.0, -9.0)] } else { vec![(1.0, -9.0), (1.0 + cut, -9.0), (1.0 + cut, -9.0 - run), (0.0, -9.0 - run)] }
        };
        let far = |cut: f64, run: f64| {
            if run == 0.0 {
                vec![(0.0, -49.0), (1.0, -49.0)]
            } else {
                vec![(0.0, -49.0 + run), (1.0 + cut, -49.0 + run), (1.0 + cut, -49.0), (1.0, -49.0)]
            }
        };
        let same = |got: &Region2, want: &Region2, what: &str| {
            let points = |region: &Region2| region.outer.segs.iter().map(Seg2::start).collect::<Vec<_>>();
            let (got, want) = (points(got), points(want));
            assert!(got.len() == want.len() && want.iter().all(|p| got.iter().any(|q| p.dist(*q) < 1e-9)), "{what}: {got:?}, not {want:?}");
        };
        // The bend that made the web, along y = 0: the far corner's own bend is the one at y = -58.
        let (origin, along) = (Vec2::new(1.0, 0.0), Vec2::new(1.0, 0.0));
        let edges = [[Vec2::new(1.0, 0.0), Vec2::new(1.0, -9.0)], [Vec2::new(1.0, -58.0), Vec2::new(1.0, -49.0)]];
        let made = outline(&near(c, c), &far(c, c));
        for (cut, run) in [(2.0_f64.sqrt(), 2.0_f64.sqrt()), (1.0, 1.0), (-1.0, 0.0), (0.5, 0.0)] {
            for first in [0, 1] {
                let what = format!("cut {cut} for {run}, corner {first} first");
                let mut region = made.clone();
                let mut cuts = [(c, c), (c, c)];
                for corner in [first, 1 - first] {
                    let out = retarget_corner_tail_with_history(
                        &region,
                        edges[corner],
                        origin,
                        along,
                        49.0,
                        c,
                        cut,
                        Some(SideRuns { old: c, new: run, way: None, rests: false }),
                    )
                    .unwrap();
                    assert_eq!(out.outer.len(), out.region.outer.segs.len(), "{what}");
                    same(
                        &retarget_corner_tail(
                            &region,
                            edges[corner],
                            origin,
                            along,
                            49.0,
                            c,
                            cut,
                            Some(SideRuns { old: c, new: run, way: None, rests: false }),
                        )
                        .unwrap(),
                        &out.region,
                        &what,
                    );
                    region = out.region;
                    cuts[corner] = (cut, run);
                    same(&region, &outline(&near(cuts[0].0, cuts[0].1), &far(cuts[1].0, cuts[1].1)), &what);
                }
                for corner in [first, 1 - first] {
                    region = retarget_corner_tail(
                        &region,
                        edges[corner],
                        origin,
                        along,
                        49.0,
                        cut,
                        c,
                        Some(SideRuns { old: run, new: c, way: None, rests: false }),
                    )
                    .unwrap();
                }
                same(&region, &made, &format!("{what}, and back"));
            }
        }
        // A run that reaches the other corner's setback takes the side back to its top, as a
        // setback made with such a run does; a cut deeper than that corner's does not fit there,
        // and the side is cut for the run it had.
        let long = retarget_corner_tail(&made, edges[0], origin, along, 49.0, c, 1.0, Some(SideRuns { old: c, new: 45.0, way: None, rests: false }))
            .unwrap();
        same(&long, &outline(&near(1.0, c), &far(c, c)), "a run past the other corner's setback");
        // The next join is told that join's run, not the one the side kept.
        let covering =
            retarget_corner_tail(&long, edges[0], origin, along, 49.0, 1.0, -1.0, Some(SideRuns { old: 45.0, new: 0.0, way: None, rests: false }))
                .unwrap();
        same(&covering, &outline(&near(-1.0, 0.0), &far(c, c)), "covering after a run that was not taken");
        let mitred =
            retarget_corner_tail(&long, edges[0], origin, along, 49.0, 1.0, c, Some(SideRuns { old: 45.0, new: c, way: None, rests: false }))
                .unwrap();
        same(&mitred, &made, "mitred after a run that was not taken");
        // A side set back to its top (a wall that ended short of the meeting line) and then made
        // the covering one is back on its line whole, not moved out past it: cut again for a
        // mitre it is set back to its top as before, not read as a side on an edge of its own.
        let plain = Region2 {
            outer: Loop2::polygon(&[(1.0, 0.0), (1.0, -59.0), (50.0, -59.0), (50.0, 0.0)].map(|(x, y)| Vec2::new(x, y))),
            holes: Vec::new(),
        };
        let whole = set_back_past(&plain, Vec2::new(1.0, 0.0), Vec2::new(0.0, -1.0), 59.0, 9.0, Vec2::new(1.0, 0.0), c).unwrap();
        let covering =
            retarget_corner_tail(&whole, edges[0], origin, along, 49.0, c, -1.0, Some(SideRuns { old: c, new: 0.0, way: None, rests: false }))
                .unwrap();
        same(&covering, &plain, "a side set back to its top, covering");
        let again =
            retarget_corner_tail(&covering, edges[0], origin, along, 49.0, -1.0, c, Some(SideRuns { old: 0.0, new: c, way: None, rests: false }))
                .unwrap();
        same(&again, &whole, "a side set back to its top, mitred again");
        // A covering side moved out past its line only over the mitre's run is put back on its
        // line and cut there.
        let ends = [(1.0, -59.0), (50.0, -59.0), (50.0, 0.0)];
        let saved = |points: &[(f64, f64)]| Region2 {
            outer: Loop2::polygon(&points.iter().chain(&ends).map(|&(x, y)| Vec2::new(x, y)).collect::<Vec<_>>()),
            holes: Vec::new(),
        };
        let tab = saved(&[(1.0, 0.0), (1.0, -9.0), (0.0, -9.0), (0.0, -9.0 - c), (1.0, -9.0 - c)]);
        let mitred =
            retarget_corner_tail(&tab, edges[0], origin, along, 49.0, -1.0, c, Some(SideRuns { old: 0.0, new: c, way: None, rests: false })).unwrap();
        same(
            &mitred,
            &saved(&[(1.0, 0.0), (1.0, -9.0), (1.0 + c, -9.0), (1.0 + c, -9.0 - c), (1.0, -9.0 - c)]),
            "a side moved out for a run, mitred",
        );
    }

    /// A panel's own notch at the end of the shared side is no step this corner made, whatever
    /// runs the caller names: deeper than the old cut (3 against 0.5), or shallower with the
    /// outline running straight up from it (0.5 against 1). The outline is left as it is.
    #[test]
    fn a_panels_own_notch_at_the_shared_sides_end_is_not_cut_again_as_a_step() {
        let (from, into) = (Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0));
        let edge = [from, Vec2::new(0.0, 4.0)];
        for (deep, old_cut, new_cut, old, new) in [(3.0, 0.5, 1.0, 0.4, 2.0), (0.5, 1.0, 2.0, 2.0, 3.0)] {
            let notched = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [deep, 10.0], [deep, 4.0], [0.0, 4.0]]);
            for reverse in [false, true] {
                let input = if reverse { Region2 { outer: notched.outer.reversed(), holes: Vec::new() } } else { notched.clone() };
                let out =
                    retarget_corner_tail(&input, edge, from, into, 10.0, old_cut, new_cut, Some(SideRuns { old, new, way: None, rests: false }));
                assert_eq!(out, Ok(input), "a notch {deep} deep, reversed {reverse}");
            }
        }
    }

    #[test]
    fn set_back_past_to_line_rejects_bridge_crossing_retained_outline() {
        let notched = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 3.0], [0.5, 3.0], [0.5, 5.0], [10.0, 5.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0]]);
        let past_line = Some([Vec2::new(1.0, 6.0), Vec2::new(0.0, 6.0)]);
        for reverse in [false, true] {
            let source = if reverse { Region2 { outer: notched.outer.reversed(), holes: Vec::new() } } else { notched.clone() };
            assert!(
                set_back_past_to_line(&source, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 6.0, 4.0, Vec2::new(1.0, 0.0), 1.0, past_line, None)
                    .is_none()
            );
            assert!(
                set_back_past_to_line_with_history(
                    &source,
                    Vec2::new(0.0, 0.0),
                    Vec2::new(0.0, 1.0),
                    6.0,
                    4.0,
                    Vec2::new(1.0, 0.0),
                    1.0,
                    past_line,
                    None
                )
                .is_none()
            );
        }
    }

    #[test]
    fn retarget_corner_tail_handles_collapsed_continuation_for_zero_and_nonzero_cut() {
        let same_cycle = |a: &Loop2, b: &Loop2| {
            a.segs.len() == b.segs.len() && (0..a.segs.len()).any(|shift| (0..a.segs.len()).all(|i| a.segs[i] == b.segs[(i + shift) % a.segs.len()]))
        };
        let input = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0]]);
        let past_line = Some([Vec2::new(1.0, 6.0), Vec2::new(0.0, 6.0)]);
        let expected_widened = region(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 6.0], [2.0, 6.0], [2.0, 4.0], [0.0, 4.0]]);
        for reverse in [false, true] {
            let source = if reverse { Region2 { outer: input.outer.reversed(), holes: Vec::new() } } else { input.clone() };
            let widened_want =
                if reverse { Region2 { outer: expected_widened.outer.reversed(), holes: Vec::new() } } else { expected_widened.clone() };
            let stepped =
                set_back_past_to_line(&source, Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), 6.0, 4.0, Vec2::new(1.0, 0.0), 1.0, past_line, None)
                    .unwrap();

            let zero = retarget_corner_tail_with_history(
                &stepped,
                [Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0)],
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                10.0,
                1.0,
                0.0,
                None,
            )
            .unwrap();
            let zero_plain = retarget_corner_tail(
                &stepped,
                [Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0)],
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                10.0,
                1.0,
                0.0,
                None,
            )
            .unwrap();
            assert_eq!(zero.region, zero_plain);
            assert_eq!(zero.outer.len(), 5);
            assert!(zero.region.outer.segs.iter().all(|s| s.start().dist(s.end()) > 1e-12));
            assert!(same_cycle(&zero.region.outer, &source.outer));

            let widened = retarget_corner_tail_with_history(
                &stepped,
                [Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0)],
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                10.0,
                1.0,
                2.0,
                None,
            )
            .unwrap();
            let widened_plain = retarget_corner_tail(
                &stepped,
                [Vec2::new(0.0, 0.0), Vec2::new(0.0, 4.0)],
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                10.0,
                1.0,
                2.0,
                None,
            )
            .unwrap();
            assert_eq!(widened.region, widened_plain);
            assert_eq!(widened.outer.len(), 8);
            assert!(same_cycle(&widened.region.outer, &widened_want.outer));
        }
    }
}
