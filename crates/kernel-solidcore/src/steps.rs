//! Cuts and joins that do not touch each other, made in one operation: the body, its order and
//! its history are those of making them one after the other, for the cost of one ([`steps_together`]).
//!
//! A boolean reads and writes its whole body, so a part built by a thousand cuts pays for the
//! whole part a thousand times (#17793).

use cad_geom::axis_geom::span_along_axis;
use cad_geom::cylinder::{RadiusBand, box_axis_distances};
use cad_geom::plane_geom::PlaneGeom;
use solidcore_record::brep::{Brep, Curve, Loop, Region, Shell};
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::Aabb3;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use crate::api::body_values::Members;
use crate::body::{FaceSources, RecordCell};
use crate::history::{EdgeOrigin, FaceOrigin, History, history_failed};
use crate::{Body, BoolOp, Result};

/// What `base` is after `steps`, each a tool and whether it is cut from the body or joined to it,
/// made in one cut and one join. The result is the one the steps give in turn: the same record,
/// faces and edges in the same order, and the exact history over `[base, tools…]` that composing
/// the steps' own histories gives.
///
/// `None` where that is not shown; the caller then makes the steps in turn. It is shown where
/// - no two tools meet: their exact boxes, grown by the tolerances as [`crate::apart`] grows
///   them, are apart;
/// - each tool leaves faces of its own on the body and none of `base`'s edges is cut, moved or
///   lost, so each tool met `base` inside its faces only;
/// - `base` and the result are each one shell: a step that parts the body, or leaves a cavity in
///   it, is made and worded on its own.
///
/// # Errors
/// A cancellation. Any other failure of the operation gives `None`: the steps made in turn say
/// which of them fails.
pub fn steps_together(base: &Body, steps: &[(&Body, BoolOp)]) -> Result<Option<Body>> {
    let plain = |b: &Body| !b.is_mesh() && b.split_lines().is_none() && !b.is_surface();
    if steps.len() < 2
        || !plain(base)
        || base.shell_count() != 1
        || steps.iter().any(|(tool, op)| !plain(tool) || !matches!(op, BoolOp::Cut | BoolOp::Union))
    {
        return Ok(None);
    }
    let Some(groups) = groups_apart(steps)? else { return Ok(None) };
    match made(base, steps, &groups) {
        Ok(body) => Ok(body),
        Err(e) if crate::watch::cancelled() => Err(e),
        Err(e) => {
            log::debug!("steps not made together: {e}");
            Ok(None)
        }
    }
}

/// Steps made together ([`steps_together`]), with the body each of them left. Only the last is
/// made at once; one before it is made, as `steps_together` of the steps up to it, when something
/// first reads it.
#[derive(Clone, Debug)]
pub struct StepsAhead {
    run: Arc<Run>,
    /// What each step left, in order: the last as made, the ones before it lazily.
    bodies: Vec<Body>,
}

/// The base and the steps of a [`StepsAhead`].
#[derive(Debug)]
struct Run {
    base: Body,
    steps: Vec<(Body, BoolOp)>,
    rigor: crate::rigor::Rigor,
    /// A step could not be made when its body was read ([`StepsAhead::lost_a_step`]).
    lost: AtomicBool,
}

/// The record some of a run's steps leave, made when first read.
#[derive(Debug)]
pub(crate) struct LazyStep {
    run: Arc<Run>,
    /// How many of the steps.
    count: usize,
    made: OnceLock<MadeStep>,
}

#[derive(Debug)]
struct MadeStep {
    record: Arc<Brep>,
    history: Option<Arc<History>>,
    /// What its faces stand for. Not what the last body's say: a step may take a face's meaning
    /// away, where its tool has a face on the same plane.
    sources: Option<FaceSources>,
}

impl LazyStep {
    /// The record, where it was made already.
    pub(crate) fn made(&self) -> Option<&Arc<Brep>> {
        self.made.get().map(|made| &made.record)
    }

    pub(crate) fn record(&self) -> &Arc<Brep> {
        &self.get().record
    }

    /// The body's face sources.
    pub(crate) fn sources(&self) -> Option<&FaceSources> {
        self.get().sources.as_ref()
    }

    fn get(&self) -> &MadeStep {
        self.made.get_or_init(|| {
            let body = apart_from_the_caller(|| self.run.work(|| self.run.after(self.count)));
            MadeStep { record: body.record.arc().clone(), history: body.history, sources: body.face_sources }
        })
    }
}

/// Runs `f` where nothing the caller's work is under reaches it: what it makes is kept, so a
/// cancellation of the work that happened to ask first may not stop it.
fn apart_from_the_caller<R: Send>(f: impl Fn() -> R + Sync) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(made) =
        std::thread::scope(|scope| crate::par::kernel_thread("solidcraft-step").spawn_scoped(scope, &f).ok().and_then(|thread| thread.join().ok()))
    {
        return made;
    }
    here_apart(f)
}

/// [`apart_from_the_caller`] on the caller's own thread: under neither its watch nor its stop.
fn here_apart<R>(f: impl FnOnce() -> R) -> R {
    crate::watch::scoped(None, || solidcraft_smlib::stop::scoped(None, f))
}

impl Run {
    /// Runs `f` at the rigor the steps were made with. They were checked when they were made, so
    /// what they leave is not checked again.
    fn work<R>(&self, f: impl FnOnce() -> R) -> R {
        crate::with_rigor(self.rigor, || crate::validating(crate::Validation::Off, f).0)
    }

    /// The body after the first `count` steps. They were all made together, and any of them are
    /// too; should that fail after all, they are made in turn, and one that fails there leaves the
    /// body as it was, which the run then says ([`StepsAhead::lost_a_step`]).
    fn after(&self, count: usize) -> Body {
        let steps: Vec<(&Body, BoolOp)> = self.steps.iter().take(count).map(|(tool, op)| (tool, *op)).collect();
        if let Ok(Some(body)) = steps_together(&self.base, &steps) {
            return body;
        }
        let mut body = self.base.clone();
        let mut history = None;
        for (k, (tool, op)) in steps.iter().enumerate() {
            match crate::boolean(&body, tool, *op) {
                Ok(Some(next)) => {
                    history = composed(history, &next, k);
                    body = next;
                }
                _ => {
                    log::error!("a step made together with others could not be made on its own");
                    self.lost.store(true, Ordering::Release);
                }
            }
        }
        body.history = history.filter(|h: &History| h.operands == count + 1).map(Arc::new);
        body
    }
}

/// The history over `[base, tools…]` of `next`, step `k`'s result on a body whose own is `before`.
fn composed(before: Option<History>, next: &Body, k: usize) -> Option<History> {
    let mut step = next.history()?.clone();
    if k > 0 {
        step.substitute(0, &before?).ok()?;
    }
    Some(step)
}

impl StepsAhead {
    /// What each step left, in order.
    pub fn bodies(&self) -> &[Body] {
        &self.bodies
    }

    /// Whether a step made together with the others could not be made when its body was read, so
    /// that a body here lacks it. The steps are then to be made in turn, which says which of them
    /// fails and why.
    pub fn lost_a_step(&self) -> bool {
        self.run.lost.load(Ordering::Acquire)
    }

    /// The exact history of what the first `count` steps left over `[base, tools…]`, those steps'
    /// tools in order. It makes that body.
    pub fn history(&self, count: usize) -> Option<Arc<History>> {
        let body = self.bodies.get(count.checked_sub(1)?)?;
        match &body.record {
            RecordCell::Step(step) => step.get().history.clone(),
            _ => body.history.clone(),
        }
    }

    /// The history of step `k` (from 0) alone, over the body it found and its tool, as the step
    /// made on its own gives it: it is made for that.
    pub fn step_history(&self, k: usize) -> Option<Arc<History>> {
        let (tool, op) = self.run.steps.get(k)?;
        let before = match k.checked_sub(1) {
            Some(before) => self.bodies.get(before)?,
            None => &self.run.base,
        };
        let made = apart_from_the_caller(|| self.run.work(|| crate::boolean(before, tool, *op)));
        made.ok()??.history
    }
}

/// [`steps_together`] with the body each step left ([`StepsAhead`]).
///
/// # Errors
/// As [`steps_together`].
pub fn steps_ahead(base: &Body, steps: Vec<(Body, BoolOp)>) -> Result<Option<StepsAhead>> {
    let by_ref: Vec<(&Body, BoolOp)> = steps.iter().map(|(tool, op)| (tool, *op)).collect();
    let Some(last) = steps_together(base, &by_ref)? else { return Ok(None) };
    let (Some(history), RecordCell::Ready(record)) = (last.history.clone(), &last.record) else { return Ok(None) };
    if last.regularization_protected || !last.unchecked_faces().is_empty() || !base.unchecked_faces().is_empty() {
        return Ok(None);
    }
    // Faces and edges of the last body that a step before it had: those that come from no later step.
    let Some(of) = (0..record.faces.len()).map(|f| operand_of(&history, f)).collect::<Option<Vec<_>>>() else { return Ok(None) };
    let mut reach = vec![Aabb3::EMPTY; steps.len() + 1];
    for edge in &record.edges {
        let step = edge.uses.iter().filter_map(|u| of.get(u.face as usize)).max().copied().unwrap_or(0);
        if let Some(slot) = reach.get_mut(step) {
            crate::body::add_edge(slot, edge);
            for v in edge.vertices {
                if let Some(v) = record.vertices.get(v as usize) {
                    slot.add(crate::body::v3(v.point));
                }
            }
        }
    }
    let run = Arc::new(Run { base: base.clone(), steps, rigor: crate::rigor::rigor(), lost: AtomicBool::new(false) });
    let mut bodies = Vec::new();
    let mut bounds = Aabb3::EMPTY;
    for (count, of_step) in reach.iter().enumerate().take(run.steps.len()) {
        if !of_step.is_empty() {
            bounds.add(of_step.min);
            bounds.add(of_step.max);
        }
        if count == 0 {
            continue;
        }
        bodies.push(unmade(&run, count, crate::body::span_across(&bounds)));
    }
    bodies.push(last);
    Ok(Some(StepsAhead { run, bodies }))
}

/// [`steps_ahead`] of steps that it made before, each body `sizes` across ([`Body::size`]), as a
/// saved model has them. None is made or checked now; each is when something first reads it.
pub fn steps_left(base: &Body, steps: Vec<(Body, BoolOp)>, sizes: &[f64]) -> StepsAhead {
    let run = Arc::new(Run { base: base.clone(), steps, rigor: crate::rigor::rigor(), lost: AtomicBool::new(false) });
    let bodies = (1..=run.steps.len()).zip(sizes).map(|(count, size)| unmade(&run, count, *size)).collect();
    StepsAhead { run, bodies }
}

/// The box a step's tool needs for itself to be made together with others: none of theirs may
/// meet it.
///
/// # Errors
/// As [`Body::exact_bounds`].
pub fn room_of(tool: &Body) -> Result<Aabb3> {
    Ok(tool.exact_bounds()?.inflated(2.0 * tool.tolerance()))
}

/// Which of `tools`, boxes and rods, are to be cut from or joined to `base` on their own: those
/// that reach one of its edges, and those clear of its box. One of them among others has
/// [`steps_together`] refuse them all, and only once it has made their whole cut; this is known
/// from the tools before anything is cut. It only chooses what to try together: what a try makes
/// is looked at all the same.
///
/// # Errors
/// A cancellation, or a body whose bounds can't be measured.
pub fn steps_alone(base: &Body, tools: &[&Body]) -> Result<Vec<bool>> {
    let (whole, record) = (room_of(base)?, base.record());
    // Each edge's box, and points it lies within: a line's ends, the box's corners for others.
    let edges: Vec<(usize, Option<Aabb3>, Vec<Vec3>)> = (record.edges.iter().enumerate())
        .map(|(e, edge)| {
            let bounds = crate::intersection::edge_box(edge);
            let ends = || edge.vertices.iter().filter_map(|&v| record.vertices.get(v as usize)).map(|v| crate::body::v3(v.point)).collect();
            let corners = |b: Aabb3| (0..8).map(|c| b.point_at_fractions(Vec3::from([c & 1, c >> 1 & 1, c >> 2].map(f64::from)))).collect();
            let within = if matches!(edge.curve, Curve::Line { .. }) { ends() } else { bounds.map_or_else(Vec::new, corners) };
            (e, bounds, within)
        })
        .collect();
    let reaches_an_edge = |tool: &Body| -> Result<bool> {
        let (room, near) = (room_of(tool)?, 2.0 * tool.tolerance() + base.tolerance());
        if !room.meets(&whole) {
            return Ok(true);
        }
        let faces: Vec<usize> = (0..tool.face_count()).collect();
        let planes: Vec<Plane> = faces.iter().filter_map(|&f| tool.planar_face(f)).collect();
        let walls: Vec<RadiusBand> =
            tool.ops_body().map_or_else(Vec::new, |form| faces.iter().filter_map(|&f| form.0.face_cylinder_band(&form.1, f, near).ok()?).collect());
        for (edge, bounds, within) in &edges {
            // Off the tool where a plane of one of its faces, or its round wall, has it outside.
            let outside = bounds.is_some_and(|b| {
                !b.inflated(base.tolerance()).meets(&room)
                    || walls.iter().any(|w| box_axis_distances(w.origin, w.axis, b.min.into(), b.max.into()).is_some_and(|d| d.lo > w.range.hi))
            }) || planes.iter().any(|p| span_along_axis(within, p.origin, p.normal()).is_some_and(|[low, _]| low > near));
            if outside {
                continue;
            }
            let gap = match within[..] {
                [from, to] => crate::distance::segment_closest(from, to, tool, Members::Faces(&faces))?,
                _ => crate::distance::edges_closest(base, &[*edge], tool, Members::Faces(&faces))?,
            };
            // An edge off its faces is outside the tool, or whole inside it.
            if gap.is_none_or(|gap| gap.distance - gap.unproved <= near || tool.contains(gap.from)) {
                return Ok(true);
            }
        }
        Ok(false)
    };
    let mut alone = Vec::with_capacity(tools.len());
    for tool in tools {
        alone.push(match reaches_an_edge(tool) {
            Err(e) if crate::watch::cancelled() => return Err(e),
            // (what can't be measured is not worth a try with the others)
            answer => answer.unwrap_or(true),
        });
    }
    Ok(alone)
}

/// The body after the first `count` steps of `run`, not made yet.
fn unmade(run: &Arc<Run>, count: usize, size: f64) -> Body {
    let mut body = Body::bare(crate::body::empty_record(), None);
    body.record = RecordCell::Step(Arc::new(LazyStep { run: run.clone(), count, made: OnceLock::new() }));
    body.size = size;
    body
}

/// The steps by number in groups that are each made in one operation: cuts apart from joins, and
/// tools near each other in different groups, or `None` where two tools meet.
///
/// A union shows its bodies apart by boxes that stand off a round body by up to 41% of its
/// radius, and works out intersections where those meet; so round tools nearer than half their
/// size go in different groups. That only chooses how the result is made.
fn groups_apart(steps: &[(&Body, BoolOp)]) -> Result<Option<Vec<Vec<usize>>>> {
    struct Placed {
        step: usize,
        exact: Aabb3,
        loose: Aabb3,
        group: usize,
    }
    let mut boxes = Vec::new();
    for (step, (tool, _)) in steps.iter().enumerate() {
        let b = tool.exact_bounds()?;
        let size = b.size();
        let exact = room_of(tool)?;
        let round = (0..tool.face_count()).any(|f| tool.planar_face(f).is_none());
        let loose = if round { b.inflated(0.25 * size.x.max(size.y).max(size.z)) } else { exact };
        boxes.push(Placed { step, exact, loose, group: 0 });
    }
    boxes.sort_by(|a, b| a.loose.min.x.total_cmp(&b.loose.min.x).then(a.step.cmp(&b.step)));
    let mut open: Vec<Placed> = Vec::new();
    let mut done: Vec<(usize, usize)> = Vec::new();
    for mut tool in boxes {
        let (still, past): (Vec<Placed>, Vec<Placed>) = open.into_iter().partition(|o| o.loose.max.x >= tool.loose.min.x);
        done.extend(past.into_iter().map(|p| (p.group, p.step)));
        open = still;
        let mut taken = std::collections::BTreeSet::new();
        for o in &open {
            if o.exact.meets(&tool.exact) {
                return Ok(None);
            }
            if o.loose.meets(&tool.loose) {
                taken.insert(o.group);
            }
        }
        tool.group = (0..=taken.len()).find(|g| !taken.contains(g)).unwrap_or(taken.len());
        open.push(tool);
    }
    done.extend(open.into_iter().map(|p| (p.group, p.step)));
    let mut groups: std::collections::BTreeMap<(bool, usize), Vec<usize>> = std::collections::BTreeMap::new();
    for (group, step) in done {
        if let Some((_, op)) = steps.get(step) {
            groups.entry((*op == BoolOp::Union, group)).or_default().push(step);
        }
    }
    Ok(Some(
        groups
            .into_values()
            .map(|mut g| {
                g.sort_unstable();
                g
            })
            .collect(),
    ))
}

/// [`steps_together`]'s body, each of `groups` united and then cut from or joined to the body.
fn made(base: &Body, steps: &[(&Body, BoolOp)], groups: &[Vec<usize>]) -> Result<Option<Body>> {
    let mut body = base.clone();
    let mut history: Option<History> = None;
    // operand 0 is `base`; then the tools in the order the groups take them
    let mut operands = vec![Some(0)];
    for group in groups {
        let of_group: Vec<&(&Body, BoolOp)> = group.iter().filter_map(|&i| steps.get(i)).collect();
        let Some((first, op)) = of_group.first() else { continue };
        let united;
        let tool: &Body = if of_group.len() == 1 {
            first
        } else {
            united = crate::union_all(&of_group.iter().map(|(tool, _)| *tool).collect::<Vec<_>>())?;
            &united
        };
        let Some(next) = crate::boolean(&body, tool, *op)? else { return Ok(None) };
        let Some(mut step) = next.history().cloned() else { return Ok(None) };
        if of_group.len() > 1 {
            let Some(parts) = tool.history() else { return Ok(None) };
            step.substitute(1, parts).map_err(history_failed)?;
        }
        if let Some(before) = &history {
            step.substitute(0, before).map_err(history_failed)?;
        }
        history = Some(step);
        operands.extend(group.iter().map(|&i| Some(i + 1)));
        body = next;
    }
    let Some(history) = history else { return Ok(None) };
    let history = history.renumbered(&operands, steps.len() + 1).map_err(history_failed)?;
    if body.shell_count() != 1 || !meets_faces_only(base.record(), body.record(), &history) {
        return Ok(None);
    }
    let Some(Ordered { record, history, faces }) = in_step_order(body.record(), &history) else { return Ok(None) };
    // what each face stands for goes with it
    let sources = body.face_sources().map(|s| faces.iter().map(|&f| s.get(f).cloned().flatten()).collect::<Vec<_>>());
    let counts: Vec<(usize, usize)> =
        std::iter::once(base).chain(steps.iter().map(|(tool, _)| *tool)).map(|b| (b.face_count(), b.edge_count())).collect();
    let mut whole = Body::from_record(record)?.with_history_counts(history, &counts)?;
    if let Some(sources) = sources {
        whole = whole.with_face_sources(Some(Arc::new(sources)));
    }
    Ok(Some(whole.inherit_regularization_protection(&body)))
}

/// A body's record in the order of its steps ([`in_step_order`]).
struct Ordered {
    record: Brep,
    history: History,
    /// The old index of each face.
    faces: Vec<usize>,
}

/// The operand face `f` came from: the lowest it names, so a face of the base merged with a
/// tool's stays the base's.
fn operand_of(history: &History, f: usize) -> Option<usize> {
    history
        .faces
        .get(f)?
        .origins
        .iter()
        .map(|o| match *o {
            FaceOrigin::Face { operand, .. } | FaceOrigin::Edge { operand, .. } | FaceOrigin::Offset { operand, .. } => Some(operand),
            _ => None,
        })
        .try_fold(usize::MAX, |least, o| o.map(|o| least.min(o)))
        .filter(|&o| o != usize::MAX)
}

/// Whether every tool left faces on the body and every edge of the base is in it as it was.
fn meets_faces_only(base: &Brep, body: &Brep, history: &History) -> bool {
    let mut left = vec![false; history.operands];
    for f in 0..body.faces.len() {
        match operand_of(history, f).and_then(|o| left.get_mut(o)) {
            Some(slot) => *slot = true,
            None => return false,
        }
    }
    let mut kept = vec![false; base.edges.len()];
    for (edge, prov) in body.edges.iter().zip(&history.edges) {
        for origin in &prov.origins {
            let EdgeOrigin::Edge { operand: 0, edge: old } = *origin else { continue };
            let Some(was) = base.edges.get(old) else { return false };
            let same = was.curve == edge.curve && was.nurbs == edge.nurbs && was.interval == edge.interval && was.tolerance == edge.tolerance;
            match kept.get_mut(old) {
                Some(slot) if same && !*slot => *slot = true,
                _ => return false,
            }
        }
    }
    left.iter().all(|&l| l) && kept.iter().all(|&k| k)
}

/// `body` listed as its steps made in turn list it: the base's faces in their order, then each
/// step's in theirs; a base's face its own loops, then each step's; and the edges and vertices
/// numbered as the faces come to them. `None` for a record that does not hold together.
fn in_step_order(body: &Brep, history: &History) -> Option<Ordered> {
    let of: Vec<usize> = (0..body.faces.len()).map(|f| operand_of(history, f)).collect::<Option<_>>()?;
    let mut faces: Vec<usize> = (0..of.len()).collect();
    faces.sort_by_key(|&f| of.get(f).copied());
    let new_face = places(&faces);
    // Each face's loops in their new order: a loop round a step's faces goes with that step.
    let mut loops: Vec<Vec<usize>> = Vec::new();
    for (f, face) in body.faces.iter().enumerate() {
        let mut order: Vec<(usize, usize)> = Vec::new();
        for (l, lp) in face.loops.iter().enumerate() {
            let step = match lp {
                Loop::Edges { edges } if of.get(f) == Some(&0) => {
                    let mut step = usize::MAX;
                    for used in edges {
                        for across in &body.edges.get(used.edge as usize)?.uses {
                            if across.face as usize != f {
                                step = step.min(*of.get(across.face as usize)?);
                            }
                        }
                    }
                    if step == usize::MAX { 0 } else { step }
                }
                _ => 0,
            };
            order.push((step, l));
        }
        order.sort_unstable();
        loops.push(order.into_iter().map(|(_, l)| l).collect());
    }
    let new_loop: Vec<Vec<u32>> = loops.iter().map(|order| places(order)).collect();
    let loop_place = |face: u32, l: u32| new_loop.get(face as usize)?.get(l as usize).copied();
    // An edge is numbered with the first loop that uses it; within one, in the order it has.
    let mut edges: Vec<(u32, u32, usize)> = Vec::new();
    for (e, edge) in body.edges.iter().enumerate() {
        let first = edge
            .uses
            .iter()
            .map(|u| Some((*new_face.get(u.face as usize)?, loop_place(u.face, u.r#loop)?)))
            .collect::<Option<Vec<_>>>()?
            .into_iter()
            .min()?;
        edges.push((first.0, first.1, e));
    }
    edges.sort_unstable();
    let edges: Vec<usize> = edges.into_iter().map(|(_, _, e)| e).collect();
    let new_edge = places(&edges);

    let mut out = Brep { faces: Vec::new(), edges: Vec::new(), vertices: Vec::new(), ..body.clone() };
    for &f in &faces {
        let old = body.faces.get(f)?;
        let mut face = old.clone();
        face.loops = loops.get(f)?.iter().map(|&l| old.loops.get(l).cloned()).collect::<Option<_>>()?;
        for lp in &mut face.loops {
            if let Loop::Edges { edges } = lp {
                for used in edges {
                    used.edge = *new_edge.get(used.edge as usize)?;
                }
            }
        }
        out.faces.push(face);
    }
    let mut new_vertex: Vec<Option<u32>> = vec![None; body.vertices.len()];
    for &e in &edges {
        let mut edge = body.edges.get(e)?.clone();
        for v in &mut edge.vertices {
            let slot = new_vertex.get_mut(*v as usize)?;
            *v = match *slot {
                Some(n) => n,
                None => {
                    let n = u32::try_from(out.vertices.len()).ok()?;
                    out.vertices.push(body.vertices.get(*v as usize)?.clone());
                    *slot = Some(n);
                    n
                }
            };
        }
        for u in &mut edge.uses {
            u.r#loop = loop_place(u.face, u.r#loop)?;
            u.face = *new_face.get(u.face as usize)?;
        }
        edge.uses.sort_by_key(|u| u.face);
        out.edges.push(edge);
    }
    if out.vertices.len() != body.vertices.len() {
        return None;
    }
    // (one shell of faces: the caller checked it)
    for shell in &mut out.shells {
        let Shell::Faces { faces, wires } = shell else { return None };
        if !wires.is_empty() {
            return None;
        }
        for f in faces.iter_mut() {
            f.face = *new_face.get(f.face as usize)?;
        }
        faces.sort_by_key(|f| f.face);
    }
    if out.regions.iter().any(|r: &Region| r.shells != [0]) {
        return None;
    }
    let mut ordered = History { operands: history.operands, faces: Vec::new(), edges: Vec::new() };
    for &f in &faces {
        ordered.faces.push(history.faces.get(f)?.clone());
    }
    for &e in &edges {
        let mut prov = history.edges.get(e)?.clone();
        for f in &mut prov.faces {
            *f = *new_face.get(*f)? as usize;
        }
        ordered.edges.push(prov);
    }
    Some(Ordered { record: out, history: ordered, faces })
}

/// The new place of each old index, `order` listing the old indices in their new order.
fn places(order: &[usize]) -> Vec<u32> {
    let mut to = vec![0; order.len()];
    for (new, &old) in (0u32..).zip(order) {
        if let Some(slot) = to.get_mut(old) {
            *slot = new;
        }
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;
    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn rod(x: f64, y: f64, z: f64, radius: f64, height: f64) -> Body {
        crate::cylinder(v(x, y, z), v(0.0, 0.0, 1.0), radius, height).unwrap()
    }

    fn block(corner: Vec3, size: Vec3) -> Body {
        crate::box_solid(corner, corner + size).unwrap()
    }

    /// The steps made in turn, with the history over `[base, tools…]` composed as they go.
    fn in_turn(base: &Body, steps: &[(&Body, BoolOp)]) -> (Body, History) {
        let mut body = base.clone();
        let mut history: Option<History> = None;
        for (tool, op) in steps {
            let next = crate::boolean(&body, tool, *op).unwrap().unwrap();
            let mut step = next.history().unwrap().clone();
            if let Some(before) = &history {
                step.substitute(0, before).unwrap();
            }
            history = Some(step);
            body = next;
        }
        (body, history.unwrap())
    }

    /// Made together, the steps give the body, history and face sources they give in turn.
    #[track_caller]
    fn same_as_in_turn(base: &Body, steps: &[(&Body, BoolOp)]) {
        let together = steps_together(base, steps).unwrap().expect("made together");
        let (body, history) = in_turn(base, steps);
        assert!(together.record() == body.record(), "the record differs");
        assert!(together.history() == Some(&history), "the history differs");
        assert_eq!(together.face_sources(), body.face_sources());
    }

    #[test]
    fn holes_pockets_and_studs_made_together_are_those_made_in_turn() {
        let plate = block(v(0.0, 0.0, 0.0), v(60.0, 40.0, 5.0));
        let (cut, join) = (BoolOp::Cut, BoolOp::Union);
        // through holes of two radii near each other, a blind one, one from below and a slot
        let holes = [rod(5.0, 5.0, 0.0, 2.0, 5.0), rod(10.0, 5.0, 0.0, 0.8, 5.0), rod(15.0, 5.0, -1.0, 2.0, 7.0), rod(20.0, 5.0, 2.0, 1.5, 3.0)];
        let below = rod(26.0, 5.0, -1.0, 1.5, 3.0);
        let slot = block(v(32.0, 3.0, -1.0), v(1.0, 9.0, 7.0));
        let pocket = block(v(36.0, 3.0, 3.0), v(5.0, 2.0, 4.0));
        let stud = block(v(5.0, 20.0, 5.0), v(2.0, 2.0, 3.0));
        let pin = rod(12.0, 21.0, 5.0, 1.0, 6.0);
        // sunk into the plate, and one on its underside
        let sunk = rod(20.0, 21.0, 3.0, 1.0, 6.0);
        let under = block(v(25.0, 20.0, -2.0), v(3.0, 2.0, 2.0));
        let steps = [
            (&stud, join),
            (&holes[0], cut),
            (&slot, cut),
            (&pin, join),
            (&holes[3], cut),
            (&holes[1], cut),
            (&under, join),
            (&pocket, cut),
            (&holes[2], cut),
            (&sunk, join),
            (&below, cut),
        ];
        same_as_in_turn(&plate, &steps);
        // on a part that already has holes, and on a round one
        let (drilled, _) = in_turn(&plate, &[(&rod(50.0, 30.0, 0.0, 4.0, 5.0), cut)]);
        same_as_in_turn(&drilled, &steps);
        let disc = rod(0.0, 0.0, 0.0, 30.0, 4.0);
        let around = [rod(10.0, 0.0, 0.0, 1.0, 4.0), rod(-10.0, 3.0, 0.0, 1.0, 4.0), rod(0.0, 12.0, 1.0, 2.0, 3.0)];
        same_as_in_turn(&disc, &around.each_ref().map(|t| (t, cut)));
    }

    #[test]
    fn a_step_made_together_with_others_is_read_as_if_made_in_turn() {
        let plate = block(v(0.0, 0.0, 0.0), v(60.0, 40.0, 5.0));
        let tools = [
            (rod(5.0, 5.0, 0.0, 2.0, 5.0), BoolOp::Cut),
            (rod(20.0, 5.0, 5.0, 1.5, 9.0), BoolOp::Union),
            (block(v(30.0, 3.0, 3.0), v(5.0, 2.0, 4.0)), BoolOp::Cut),
            (rod(45.0, 5.0, 5.0, 1.5, 3.0), BoolOp::Union),
        ];
        let ahead = steps_ahead(&plate, tools.to_vec()).unwrap().expect("made together");
        let left = ahead.bodies();
        assert_eq!(left.len(), tools.len());
        let unread = |b: &Body| matches!(&b.record, RecordCell::Step(s) if s.made().is_none());
        assert!(left.iter().rev().skip(1).all(unread));
        let mut body = plate.clone();
        for (k, (tool, op)) in tools.iter().enumerate() {
            let next = crate::boolean(&body, tool, *op).unwrap().unwrap();
            assert_eq!(left[k].size().to_bits(), next.size().to_bits(), "step {k}");
            assert!(left[k].retained_bytes() > 0 && (k + 1 == tools.len() || unread(&left[k])), "nothing above reads it");
            assert_eq!(left[k].face_sources(), next.face_sources());
            assert!(ahead.step_history(k).as_deref() == next.history(), "step {k}");
            assert!(left[k].record() == next.record(), "step {k}");
            assert_eq!(ahead.history(k + 1).unwrap().operands, k + 2);
            body = next;
        }
        // a stopped caller still gets the step
        let again = steps_ahead(&plate, tools.to_vec()).unwrap().unwrap();
        #[derive(Debug)]
        struct Stopped;
        impl crate::watch::Watch for Stopped {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }
        crate::watch::watching(Arc::new(Stopped), || assert!(again.bodies()[1].record() == left[1].record()));
        // also where there is no thread for it, under a stopped job's watch and stop
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let on_this_thread = || here_apart(|| (crate::watch::stopped(), again.run.after(1)));
        let (stopped, body) = crate::watch::watching(Arc::new(Stopped), || stop.within(on_this_thread));
        assert!(!stopped && body.record() == left[0].record());
        // as a saved model has them: nothing is made until it is read
        let sizes: Vec<f64> = left.iter().map(Body::size).collect();
        let saved = steps_left(&plate, tools.to_vec(), &sizes);
        assert!(saved.bodies().iter().all(unread) && saved.bodies().len() == tools.len());
        for (a, b) in saved.bodies().iter().zip(left) {
            assert!(a.record() == b.record() && a.size() == b.size() && a.face_sources() == b.face_sources());
        }
        assert!(!saved.lost_a_step() && !ahead.lost_a_step());
        // one that can't be made after all is said to be missing, by the run
        let mut broken = tools.to_vec();
        broken[1].1 = BoolOp::Intersect;
        let broken = steps_left(&plate, broken, &sizes);
        assert!(broken.bodies()[0].record() == left[0].record() && !broken.lost_a_step());
        assert!(broken.bodies()[2].face_count() > 0 && broken.lost_a_step());
        // the same step read twice is one body; another step is another
        assert!(left[0].same_shape(&left[0].clone()) && !left[0].same_shape(&left[1]) && !left[0].same_shape(&again.bodies()[0]));
    }

    #[test]
    fn steps_that_may_differ_together_are_left_to_be_made_in_turn() {
        let plate = block(v(0.0, 0.0, 0.0), v(60.0, 40.0, 5.0));
        let hole = rod(5.0, 5.0, 0.0, 2.0, 5.0);
        let left = |other: &Body, op: BoolOp| {
            assert!(steps_together(&plate, &[(&hole, BoolOp::Cut), (other, op)]).unwrap().is_none());
        };
        left(&rod(7.0, 5.0, 0.0, 2.0, 5.0), BoolOp::Cut); // overlaps the hole
        left(&rod(9.0, 5.0, 0.0, 2.0, 5.0), BoolOp::Cut); // touches it
        left(&rod(60.0, 20.0, 0.0, 2.0, 5.0), BoolOp::Cut); // crosses the outline
        left(&rod(30.0, 20.0, 8.0, 2.0, 5.0), BoolOp::Cut); // misses the plate
        left(&rod(30.0, 20.0, 8.0, 2.0, 5.0), BoolOp::Union); // joined apart from it
        left(&rod(30.0, 20.0, 1.0, 2.0, 3.0), BoolOp::Union); // inside it: adds nothing
        left(&crate::sphere(v(30.0, 20.0, 2.5), 1.0).unwrap(), BoolOp::Cut); // a cavity
        left(&rod(30.0, 20.0, 0.0, 2.0, 5.0), BoolOp::Intersect);
        left(&block(v(20.0, -1.0, -1.0), v(2.0, 42.0, 7.0)), BoolOp::Cut); // parts the plate
        // where a tool reaches an edge or misses the box is known before anything is cut
        let (drilled, _) = in_turn(&plate, &[(&hole, BoolOp::Cut)]);
        let tools = [
            (rod(30.0, 20.0, 0.0, 2.0, 5.0), false),
            (rod(57.9, 20.0, 0.0, 2.0, 5.0), false), // 0.1 mm inside the outline
            (rod(58.1, 20.0, 0.0, 2.0, 5.0), true),
            (rod(62.0, 20.0, 0.0, 2.0, 5.0), true), // touches the outline
            (rod(30.0, 20.0, 9.0, 2.0, 5.0), true), // misses the plate
            (rod(9.1, 5.0, 0.0, 2.0, 5.0), false),  // 0.1 mm beside the hole there is
            (rod(8.9, 5.0, 0.0, 2.0, 5.0), true),
            (rod(5.0, 5.0, 3.0, 3.0, 5.0), true),                 // round the hole's rim
            (block(v(1.0, 1.0, 3.0), v(8.0, 8.0, 5.0)), true),    // the same with a box
            (block(v(7.5, 1.0, 3.0), v(8.0, 8.0, 5.0)), false),   // beside the hole
            (block(v(20.0, 30.0, 3.0), v(8.0, 9.9, 5.0)), false), // just inside the outline
            (block(v(20.0, 30.0, 3.0), v(8.0, 10.1, 5.0)), true), // just over it
        ];
        let (s, c) = cad_geom::det::sin_cos(0.3);
        let about_x = [[1.0, 0.0, 0.0, 0.0], [0.0, c, -s, 0.0], [0.0, s, c, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let about_z = [[c, -s, 0.0, 0.0], [s, c, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let turned = |b: &Body| crate::transform_matrix(&crate::transform_matrix(b, about_x).unwrap(), about_z).unwrap();
        let (body, moved): (Body, Vec<Body>) = (turned(&drilled), tools.iter().map(|(t, _)| turned(t)).collect());
        let want: Vec<bool> = tools.iter().map(|(_, alone)| *alone).collect();
        assert_eq!(steps_alone(&drilled, &tools.iter().map(|(t, _)| t).collect::<Vec<_>>()).unwrap(), want);
        // (turned, the plate's box has the one that misses it inside)
        let want: Vec<bool> = want.into_iter().enumerate().map(|(k, alone)| alone && k != 4).collect();
        assert_eq!(steps_alone(&body, &moved.iter().collect::<Vec<_>>()).unwrap(), want, "turned");
        // one step is not made any other way
        assert!(steps_together(&plate, &[(&hole, BoolOp::Cut)]).unwrap().is_none());
    }
}
