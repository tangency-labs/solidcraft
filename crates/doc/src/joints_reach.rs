//! Inverse kinematics (`joint.reach`): move the values of the joints on an occurrence's chain so a
//! point of it reaches a target (and an axis of it points a given way), every value within its
//! limits, motion links followed, and the closed loops those values are in kept closed.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::f64::consts::{PI, TAU};

use cad_values::Vec3;
use solidcraft_sketch::linalg;

use super::{
    Assembly, Built, Held, Joint, JointKind, MAX_CLOSING, MAX_LOOP_VALUES, MAX_LOOP_WORK, MAX_LOOPS, SharedLayout, Sloped, Solution, Tree, Values,
    apply_links, bounded_step, build, close_within_by, jacobian, joint_values, largest, limit_bounds, link_chains, loop_groups, loop_scale,
    loose_gap, sloped_jacobian, sloped_values, unknowns,
};
use crate::{Document, ModelState, apply_point, apply_vector, mat_mul};

/// How close counts as reached: mm for the point, degrees for the axis.
pub const REACH_TOL: f64 = 1e-4;

/// What a reach asks.
#[derive(Clone, Debug)]
pub struct Reach {
    /// The occurrence that reaches.
    pub occurrence: u64,
    /// Its point that goes to `to`, in its own (component) coordinates.
    pub point: Vec3,
    /// Where the point goes (world).
    pub to: Vec3,
    /// A unit axis of it (its own coordinates) and the unit world direction it turns to.
    pub axis: Option<(Vec3, Vec3)>,
    /// The joints whose values move toward the target (`None`: every joint on its chain). The
    /// other joints of a closed loop they are in follow.
    pub joints: Option<BTreeSet<u64>>,
    /// The occurrences from the root down to `occurrence`, when it is one of several places its
    /// component shows in: an occurrence inside a linked subassembly is the same in every
    /// occurrence of that subassembly. Empty: the first occurrence of each component above it.
    pub path: Vec<u64>,
    /// Which joints of its chain may move (with `joints`, only those of them given).
    pub scope: ReachScope,
}

/// Which joints of an occurrence's chain a reach moves: `joint.reach`'s `scope`, and what a drag
/// in Assemble mode moves (its Drag choice).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReachScope {
    /// Every joint on its chain.
    #[default]
    Chain,
    /// Only the joints of its chain with both ends inside the sub-assembly it sits in (the
    /// component that places it): the sub-assembly stays where it is in the assembly. An
    /// occurrence at the top of the assembly moves its whole chain.
    Subassembly,
    /// Only its own joint: the nearest joint up its chain that moves (one fixed rigidly to a
    /// moving part moves that part's joint).
    Joint,
}

/// How a reach ended.
#[derive(Clone, Debug, Default)]
pub struct Reached {
    /// The new stored values of the joints that moved (joint id → values).
    pub values: Values,
    /// Short of the target: the values it ended on a limit of, with the target pulling past it
    /// (joint, value index, the upper limit).
    pub limits: Vec<(u64, usize, bool)>,
    /// Short of the target: the closing joint of a loop that stopped it (the chain alone, the
    /// loop left open, gets closer).
    pub stopped_by_loop: Option<u64>,
    /// How many times it placed the chain and its loops to measure the misses: the work it took,
    /// out of the solver's budget for one solve (`MAX_LOOP_WORK`).
    pub work: usize,
}

/// How much a loop's gap (mm) outweighs a miss of the target (mm) in a step: enough to keep the
/// step along the mechanism, so putting it back on the loops moves it little.
const LOOP_WEIGHT: f64 = 1e3;
/// Steps a reach takes at most, each moving no value more than 10° or a tenth of the chain's
/// size (so it follows the mechanism's branch).
const MAX_REACH_STEPS: usize = 200;
const STEP_ANGLE: f64 = 10.0;
const STEP_SHARE: f64 = 0.1;

/// How hard [`approach`] tries for the nearest pose.
#[derive(Clone, Copy)]
struct Effort {
    steps: usize,
    /// Damped tries of a step before it gives up.
    tries: usize,
    /// A step that moves no value by more than this share of its cap ends it (0: none does).
    /// Measured on the values, not on how much closer the step gets: where the target can't be
    /// reached the miss is flat about its least, so a step that still gets a value well short of
    /// where it settles gains next to nothing (a hinge half a degree off, a slider beside one held
    /// at its limit a few hundredths of a mm short).
    settle: f64,
    /// A step that gets nowhere is tried once more, kicked off where it stands.
    kick: bool,
}

/// The nearest pose there is.
const THOROUGH: Effort = Effort { steps: MAX_REACH_STEPS, tries: usize::MAX, settle: 0.0, kick: true };
/// Enough for one frame of a drag, which the next frame goes on from. A loop that has run into a
/// limit can get no closer, and proving that took each frame up to 300 ms (every damped try of a
/// step closes the loops again). The few tries start from the damping the frame before ended with
/// ([`FrameCarry`]): started over at every frame, a pose that needs more damping than three tries
/// reach (a hinge whose pointer is more than twice as far from its axis as the point grabbed)
/// took no step until the part trailed the pointer by a whole capped step.
const FRAME: Effort = Effort { steps: 16, tries: 3, settle: 1e-4, kick: true };

/// The damping a reach starts with.
const START_DAMPING: f64 = 1e-3;
/// The most damping a frame hands on to the next: more, and a frame's few tries could not come
/// back from it.
const MOST_CARRIED_DAMPING: f64 = 1e6;

/// What a drag carries from one frame's reach to the next ([`reach_frame`]): the damping the
/// frame ended with, so the next frame's few tries start where they are likely to step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameCarry {
    damping: f64,
}

impl Default for FrameCarry {
    /// What a drag's first frame starts with: the damping any reach starts with.
    fn default() -> Self {
        FrameCarry { damping: START_DAMPING }
    }
}

/// Move the values of the joints on `r.occurrence`'s chain (those in `r.joints`, when given) so
/// its point gets to `r.to`, or as close as the limits and closed loops let it: the nearest pose,
/// found from where it is (it stays on the mechanism's branch). Values a motion link sets move
/// through the start of their link chain; the other values of the loops they are in follow. An
/// error says why nothing can move.
pub fn reach(doc: &Document, st: &ModelState, r: &Reach) -> Result<Reached, String> {
    reach_with(doc, st, r, None, None)
}

/// [`reach`] on the joint graph `layout` laid out for this step, where it serves the design
/// ([`SharedLayout`]): the same reach, the graph laid out once for the step's solves and reaches.
pub fn reach_on(doc: &Document, st: &ModelState, r: &Reach, layout: &mut SharedLayout) -> Result<Reached, String> {
    reach_with(doc, st, r, None, Some(layout))
}

/// [`reach`] for one frame of a drag: as near as a frame's [`FRAME`] effort gets, without working
/// out what stopped it short (`Reached::limits`, `Reached::stopped_by_loop`). A pointer off a
/// slider's line misses on every frame, and a frame only shows where the part got to. `carry` is
/// the drag's, from frame to frame (a new drag starts with its default).
pub fn reach_frame(doc: &Document, st: &ModelState, r: &Reach, carry: &mut FrameCarry) -> Result<Reached, String> {
    reach_with(doc, st, r, Some(carry), None)
}

/// [`reach_frame`] on the joint graph `layout` laid out for this step, as [`reach_on`].
pub fn reach_frame_on(doc: &Document, st: &ModelState, r: &Reach, carry: &mut FrameCarry, layout: &mut SharedLayout) -> Result<Reached, String> {
    reach_with(doc, st, r, Some(carry), Some(layout))
}

/// [`reach`] (no `frame`: the nearest pose there is, with what stopped it short) or
/// [`reach_frame`] (a frame's effort from what the drag carries, nothing explained); laid out by
/// `layout` where it is given and serves the design.
fn reach_with(
    doc: &Document,
    st: &ModelState,
    r: &Reach,
    frame: Option<&mut FrameCarry>,
    layout: Option<&mut SharedLayout>,
) -> Result<Reached, String> {
    ReachDesign::new(doc, st, r).reaches(layout)?.reach_with(r.joints.as_ref(), frame)
}

/// A design as the solver takes it for reaches of one part's point toward one target, whichever joints
/// each of them may move ([`Reach::joints`] is not read): what [`ReachDesign::reaches`] lays out once
/// for them all.
pub struct ReachDesign<'d> {
    active: Cow<'d, Document>,
    st: &'d ModelState,
    /// The occurrence asked for, before a stand-in takes its place.
    asked: u64,
    r: Reach,
    expanded: Option<super::placed::Expanded>,
    /// The joints with each side on a body that joints carry in another part put on that part.
    carried_sides: Option<Assembly>,
    held_contents: Vec<Joint>,
    collapsed: Option<super::rigid_pairs::Collapsed>,
}

impl<'d> ReachDesign<'d> {
    pub fn new(doc: &'d Document, st: &'d ModelState, r: &Reach) -> Self {
        let active = doc.active_assembly();
        // In a design with linked subassemblies the joints as the solver takes them, and what it
        // moves for an occurrence inside a subassembly: the copy a flexible occurrence's joints
        // move, or the subassembly's occurrence, with the point carried to that one's frame.
        let expanded = super::placed::expand(&active, st);
        let (occurrence, carried) = super::placed::stand_in(&active, expanded.as_ref(), r.occurrence, &r.path);
        let asked = r.occurrence;
        let r = if occurrence == r.occurrence {
            r.clone()
        } else {
            let axis = r.axis.map(|(own, to)| (crate::apply_vector(&carried, own), to));
            Reach { occurrence, point: crate::apply_point(&carried, r.point), axis, path: Vec::new(), ..r.clone() }
        };
        let held_contents = active.held_joints(st);
        let carried_sides = if expanded.is_none() { super::carried::assembly(&active, st) } else { None };
        // As the solve takes them: two occurrences several joints lock together are one rigid joint,
        // which adds no values to the chain or its loops.
        let asm = expanded.as_ref().map(|x| &x.assembly).or(carried_sides.as_ref()).unwrap_or(&active.assembly);
        let collapsed = super::rigid_pairs::collapse(&active, asm, st, &Held::new(), &held_contents);
        ReachDesign { active, st, asked, r, expanded, carried_sides, held_contents, collapsed }
    }

    /// The reaches on it, its joint graph laid out by `layout` where that is given and serves the
    /// design. An error says why nothing can move, whichever joints are given.
    pub fn reaches(&self, layout: Option<&mut SharedLayout>) -> Result<Reaches<'_>, String> {
        let ReachDesign { active, st, r, expanded, carried_sides, held_contents, collapsed, .. } = self;
        let doc = &**active;
        let asm = expanded.as_ref().map(|x| &x.assembly).or(carried_sides.as_ref()).unwrap_or(&doc.assembly);
        let asm = collapsed.as_ref().map_or(asm, |c| &c.assembly);
        let vals = joint_values(asm);
        // A layout is kept for the design's own assembly only: `asm` is that where nothing was
        // expanded, carried or collapsed.
        let own = matches!(active, Cow::Borrowed(_)) && expanded.is_none() && carried_sides.is_none() && collapsed.is_none();
        let built = match layout.filter(|_| own) {
            Some(layout) => layout.built(doc, st, held_contents, &vals, &mut Solution::default()),
            None => {
                let start = expanded.as_ref().map(|x| x.start()).unwrap_or_default();
                build(doc, asm, st, held_contents, &vals, &mut Solution::default(), start)
            }
        };
        let tree = &built.tree;
        if tree.fixed.contains_key(&r.occurrence) {
            return Err("it is fixed in place (grounded, or the part its joints are placed from)".into());
        }
        if !tree.parent.contains_key(&r.occurrence) {
            return Err("no joint places it: it is not connected to anything grounded (ground a part, or join it to a grounded part)".into());
        }
        // The solve places it through a hold of its own joined group, which nothing fixed reaches: a
        // drive of that group moves nothing (#26373), so a drag that would move it says the same.
        if built.afloat.contains(&r.occurrence) {
            return Err("it is not connected to anything grounded (ground a part, or join it to a grounded part)".into());
        }
        let linked: BTreeSet<(u64, usize)> = asm.links.iter().map(|l| (l.b, l.ib)).collect();
        let up = tree.path(r.occurrence).1;
        let within = doc.occurrences.iter().find(|o| o.id == self.asked).map_or(0, |o| o.parent);
        let mut on = Reaches { design: self, asm, built, vals, linked, within, path: BTreeSet::new(), sizes: None };
        on.path = match r.scope {
            ReachScope::Chain => up.iter().map(|(k, _)| *k).collect(),
            // The joints of the chain inside the subassembly. At the top: the whole chain.
            ReachScope::Subassembly => up.iter().map(|(k, _)| *k).filter(|k| on.inside(*k)).collect(),
            ReachScope::Joint => up
                .iter()
                .map(|(k, _)| *k)
                .find(|k| on.built.tree.joints.get(k).is_some_and(|j| (0..j.kind.dofs().len()).any(|i| !on.linked.contains(&(*k, i)))))
                .into_iter()
                .collect(),
        };
        Ok(on)
    }
}

/// Reaches of one part's point toward one target, from where one design has it: they differ in the
/// joints that may move alone, and its joint graph is laid out once for them all
/// ([`ReachDesign::reaches`]).
pub struct Reaches<'r> {
    design: &'r ReachDesign<'r>,
    asm: &'r Assembly,
    built: Built<'r>,
    /// The joints' values it starts from.
    vals: Values,
    /// The values motion links set.
    linked: BTreeSet<(u64, usize)>,
    /// Under `Subassembly`: the component that places what was asked for (before a stand-in took its
    /// place), 0 at the top of the assembly.
    within: u64,
    /// The joints of its chain in the scope asked for.
    path: BTreeSet<u64>,
    /// The sizes last worked out, and the joints around the chain and its loops they are of.
    sizes: Option<(BTreeSet<u64>, Sizes)>,
}

impl Reaches<'_> {
    /// Whether the joint `id` is inside the component that places what was asked for: both its sides
    /// sit in it. A side is on the part its `inside` path ends at, and a side on a copy (in a flexible
    /// linked subassembly) on the design's occurrence the copy stands for.
    fn inside(&self, id: u64) -> bool {
        let (doc, within) = (&*self.design.active, self.within);
        let part_of = |side: &super::JointOrigin| {
            let part = side.part();
            self.design.expanded.as_ref().and_then(|x| x.copied(part)).unwrap_or(part)
        };
        let sits_in = |o: u64| doc.occurrences.iter().any(|x| x.id == o && doc.inside_component(x.parent, within));
        within == 0 || self.asm.joints.iter().find(|j| j.id == id).is_some_and(|j| sits_in(part_of(&j.a)) && sits_in(part_of(&j.b)))
    }

    /// [`reach_on`] with `joints` as those that may move.
    pub fn reach(&mut self, joints: &BTreeSet<u64>) -> Result<Reached, String> {
        self.reach_with(Some(joints), None)
    }

    /// [`reach_frame_on`] with `joints` as those that may move.
    pub fn reach_frame(&mut self, joints: &BTreeSet<u64>, carry: &mut FrameCarry) -> Result<Reached, String> {
        self.reach_with(Some(joints), Some(carry))
    }

    fn reach_with(&mut self, joints: Option<&BTreeSet<u64>>, frame: Option<&mut FrameCarry>) -> Result<Reached, String> {
        let explain = frame.is_none();
        let (r, asm, vals, linked, path) = (&self.design.r, self.asm, &self.vals, &self.linked, &self.path);
        let built = &self.built;
        let tree = &built.tree;
        let allowed = |id: &u64| joints.is_none_or(|js| js.contains(id));
        // The values that move it: those of the joints on its chain (the ones given), a linked one
        // through the start of its link chain (given or not), and the starts given of the chain's
        // other linked values.
        let chosen: BTreeSet<u64> = path.iter().copied().filter(allowed).collect();
        // A motion link can carry a value in from a joint outside the scope (the joint driving it):
        // under a scope only the joints in it move toward the point.
        let in_scope = |id: &u64| match r.scope {
            ReachScope::Chain => true,
            ReachScope::Subassembly => self.inside(*id),
            ReachScope::Joint => path.contains(id),
        };
        let mut drive: Vec<(u64, usize)> = Vec::new();
        for j in chosen.iter().filter_map(|id| tree.joints.get(id)) {
            drive.extend((0..j.kind.dofs().len()).map(|i| (j.id, i)).filter(|v| !linked.contains(v)));
        }
        let starts = link_chains(asm, tree, path, linked).1.into_iter().filter(|v| allowed(&v.0));
        for v in link_chains(asm, tree, &chosen, linked).1.into_iter().chain(starts).filter(|v| in_scope(&v.0)) {
            if !drive.contains(&v) {
                drive.push(v);
            }
        }
        if drive.is_empty() {
            return Err(match (r.scope, joints.is_some()) {
                (ReachScope::Chain, true) => "none of the joints given moves it",
                (ReachScope::Chain, false) => "no joint on its chain moves (rigid, or set by motion links)",
                // The scope has joints that move, but `joints` leaves them all out.
                (_, true) if !path.is_empty() && chosen.is_empty() => "none of the joints given is in the scope asked for",
                (ReachScope::Subassembly, _) => "no joint inside its subassembly moves it",
                (ReachScope::Joint, _) => "its own joint doesn't move (rigid, or set by a motion link)",
            }
            .into());
        }
        // The loops those values are in, and the values of theirs that follow.
        if built.closing.len() > MAX_CLOSING {
            return Err(format!("the design has more than {MAX_CLOSING} closed loops"));
        }
        let groups = loop_groups(tree, &built.closing, asm, linked);
        let (mut vars, mut closers, mut around) = (drive.clone(), Vec::new(), Cow::Borrowed(path));
        let mut taken = BTreeSet::new();
        while vars.len() <= MAX_LOOP_VALUES && closers.len() <= MAX_LOOPS {
            let more: Vec<usize> =
                groups.iter().enumerate().filter(|(g, (_, _, t))| !taken.contains(g) && t.iter().any(|v| vars.contains(v))).map(|(g, _)| g).collect();
            if more.is_empty() {
                break;
            }
            for (c, a, _) in more.iter().filter_map(|g| groups.get(*g)) {
                closers.extend(c.iter().copied());
                around.to_mut().extend(a.iter().copied());
                for v in unknowns(tree, a, asm, linked, &Held::new()) {
                    if !vars.contains(&v) {
                        vars.push(v);
                    }
                }
            }
            taken.extend(more);
        }
        if closers.len() > MAX_LOOPS {
            return Err(format!("its chain and loops have more than {MAX_LOOPS} closed loops"));
        }
        if vars.len() > MAX_LOOP_VALUES {
            return Err(format!("its chain and loops have more than {MAX_LOOP_VALUES} values"));
        }
        // (The chain is the same for them all, so the joints around it say which sizes they are.)
        let known = self.sizes.as_ref().filter(|(of, _)| *of == *around).map(|(_, sizes)| *sizes);
        let sizes = known.unwrap_or_else(|| reach_sizes(tree, r, path, &around, vals));
        let Sizes { scale, point, lever } = sizes;
        let raw_bounds = limit_bounds(tree, &vars);
        let start: Vec<f64> = vars.iter().map(|(id, i)| vals.get(id).and_then(|q| q.get(*i)).copied().unwrap_or(0.0)).collect();
        // A distance steps by a share of the chain's size, of the way to the target or of the point's
        // reach from its joints, whichever is longest (one slider on its own has no size, and a part
        // turning about a joint far from its point moves that far).
        let span = point.map_or(scale, |p| scale.max(p.dist(r.to)).max(lever));
        let cap: Vec<f64> = vars
            .iter()
            .map(|(id, i)| if tree.joints.get(id).is_some_and(|j| j.kind.is_angle(*i)) { STEP_ANGLE.to_radians() } else { STEP_SHARE * span })
            .collect();
        // A ball joint moves by a turn from where it starts (`BallTurn`) unless it is resting on a
        // limit away from pitch 0 / ±π: there its Z-Y-Z angles don't lock and `bounded_step` holds
        // the limit directly without clamping after the step (#25705).
        let mut balls: Vec<BallTurn> = ball_turns(tree, &vars, &start, &raw_bounds).into_iter().filter(|b| !b.on_a_limit()).collect();
        // The values that change on the way: the others are nowhere a step apart.
        let mut moving: Vec<(u64, usize)> = vars.iter().chain(linked).copied().collect();
        moving.sort_unstable();
        let (mut x, mut bounds, paced) = parametrise(tree, &around, &moving, &raw_bounds, span, &start, &balls);
        let tol = (1e-10 * scale).min(1e-7);
        let mt = if r.axis.is_some() { 6 } else { 3 };
        let spent = Cell::new(0usize);
        let mut work = vals.clone();
        // The values `stride` reads at each of its two ends, kept from call to call (`values_at`).
        let stride_work = RefCell::new((vals.clone(), vals.clone()));
        let mut workspace = super::PlacementWorkspace::new(tree);
        let miss = |res: &[f64]| res.iter().take(mt).map(|v| v * v).sum::<f64>().sqrt();
        let initial = misses(&mut workspace, asm, r, scale, &vars, &closers, &apply_balls(&x, &balls), &mut work, &spent, &[], None);
        let pin = initial
            .as_ref()
            .filter(|r| largest(r.get(mt..).unwrap_or_default()) > loose_gap(scale) * LOOP_WEIGHT)
            .and_then(|_| super::closing_pin(tree, asm, &closers, &vars));
        let before = initial.map_or(f64::INFINITY, |r| miss(&r));
        // The Jacobian's columns taken from the joints' motion: not a ball joint's turn (`balls`),
        // nor a value a motion link reads.
        let sloped_for = |balls: &[BallTurn]| {
            let mut sloped = sloped_values(asm, &vars);
            for k in balls.iter().flat_map(|b| b.at..b.at + 3) {
                if let Some(s) = sloped.get_mut(k) {
                    *s = false;
                }
            }
            sloped
        };
        let sloped = sloped_for(&balls);
        let effort = if explain { THOROUGH } else { FRAME };
        let mut damping = frame.as_ref().map_or(START_DAMPING, |carry| carry.damping);
        let mut res = {
            let mut f = |x: &[f64], jac: Option<&mut [f64]>| {
                misses(&mut workspace, asm, r, scale, &vars, &closers, &apply_balls(x, &balls), &mut work, &spent, &sloped, jac)
            };
            approach(
                &mut f,
                sloped.contains(&true),
                &|a, b| stride(asm, vals, &mut stride_work.borrow_mut(), &vars, &paced, &apply_balls(a, &balls), &apply_balls(b, &balls)),
                mt,
                &mut x,
                &bounds,
                &cap,
                tol,
                loose_gap(scale),
                effort,
                &mut damping,
                pin,
            )
        }
        .ok_or("a closed loop on its chain is open and can't close (joint.list shows its conflict)")?;
        // If a ball joint started inside its limits (solved via `BallTurn`) and ran into a limit away
        // from pitch 0 / ±π, finish from there in its Z-Y-Z angles so `bounded_step` slides smoothly
        // along the cone without carrying high clamping damping into the next frame (#25705).
        if !balls.is_empty() && miss(&res) > tol {
            let reached = apply_balls(&x, &balls);
            let next_balls: Vec<BallTurn> = ball_turns(tree, &vars, &reached, &raw_bounds).into_iter().filter(|b| !b.on_a_limit()).collect();
            if balls.iter().any(|b| next_balls.iter().all(|n| n.id != b.id)) {
                let (mut x2, bounds2, paced2) = parametrise(tree, &around, &moving, &raw_bounds, span, &reached, &next_balls);
                let mut damping2 = START_DAMPING;
                let res2 = {
                    let sloped2 = sloped_for(&next_balls);
                    let mut f2 = |x: &[f64], jac: Option<&mut [f64]>| {
                        misses(&mut workspace, asm, r, scale, &vars, &closers, &apply_balls(x, &next_balls), &mut work, &spent, &sloped2, jac)
                    };
                    approach(
                        &mut f2,
                        sloped2.contains(&true),
                        &|a, b| {
                            stride(
                                asm,
                                vals,
                                &mut stride_work.borrow_mut(),
                                &vars,
                                &paced2,
                                &apply_balls(a, &next_balls),
                                &apply_balls(b, &next_balls),
                            )
                        },
                        mt,
                        &mut x2,
                        &bounds2,
                        &cap,
                        tol,
                        loose_gap(scale),
                        effort,
                        &mut damping2,
                        None,
                    )
                };
                if let Some(res2) = res2
                    && miss(&res2) <= miss(&res)
                {
                    (x, bounds, balls, res, damping) = (x2, bounds2, next_balls, res2, damping2);
                }
            }
        }
        if let Some(carry) = frame {
            carry.damping = if damping.is_finite() { damping.clamp(1e-9, MOST_CARRIED_DAMPING) } else { START_DAMPING };
        }
        let mut out = Reached::default();
        let point_miss = res.iter().take(3).map(|v| v * v).sum::<f64>().sqrt();
        let turn_miss = (res.iter().skip(3).take(mt - 3).map(|v| v * v).sum::<f64>().sqrt() / scale).to_degrees();
        let mut f = |x: &[f64]| misses(&mut workspace, asm, r, scale, &vars, &closers, &apply_balls(x, &balls), &mut work, &spent, &[], None);
        if explain && (point_miss > REACH_TOL || turn_miss > REACH_TOL) {
            // The limits it rests on: the target pulls the value past them (−Jᵀr over the target's
            // rows, ignoring pulls at right angles to the miss: under a millionth of the value's own
            // reach times the miss).
            let n = x.len();
            if let Some(jac) = jacobian(&mut f, &x, res.len()) {
                for (k, (((id, i), v), (lo, hi))) in vars.iter().zip(&x).zip(&bounds).enumerate() {
                    let column = |row: usize| jac.get(row * n + k).copied().unwrap_or(0.0);
                    let pull: f64 = -(0..mt).map(|row| column(row) * res.get(row).copied().unwrap_or(0.0)).sum::<f64>();
                    let eps = 1e-6 * (0..mt).map(|row| column(row).det_powi(2)).sum::<f64>().sqrt() * miss(&res);
                    let at = |b: f64| b.is_finite() && (v - b).abs() <= 1e-9 * b.abs().max(1.0);
                    if at(*hi) && pull > eps {
                        out.limits.push((*id, *i, true));
                    } else if at(*lo) && pull < -eps {
                        out.limits.push((*id, *i, false));
                    }
                }
            }
            // A ball joint's value held at its limit (its turn isn't bounded; its values are).
            for b in &balls {
                for (i, (v, (lo, hi))) in b.values(&x).unwrap_or(b.start).iter().zip(b.bounds).enumerate() {
                    let at = |l: f64| l.is_finite() && (v - l).abs() <= 1e-9 * l.abs().max(1.0);
                    if at(hi) {
                        out.limits.push((b.id, i, true));
                    } else if at(lo) {
                        out.limits.push((b.id, i, false));
                    }
                }
            }
            // A value a motion link sets, held at its own limit (the link clamps it there): the
            // target's pull on it as if it were free.
            if f(&x).is_some() {
                for (id, i) in linked.iter().filter(|(id, _)| around.contains(id)) {
                    let (Some(v), Some((lo, hi))) =
                        (work.get(id).and_then(|q| q.get(*i)).copied(), limit_bounds(tree, &[(*id, *i)]).first().copied())
                    else {
                        continue;
                    };
                    let at = |b: f64| b.is_finite() && (v - b).abs() <= 1e-9 * b.abs().max(1.0);
                    if !at(lo) && !at(hi) {
                        continue;
                    }
                    let nudged = |dv: f64| {
                        let mut w = work.clone();
                        if let Some(slot) = w.get_mut(id).and_then(|q| q.get_mut(*i)) {
                            *slot = v + dv;
                        }
                        target(tree, r, scale, &w)
                    };
                    let (Some(up), Some(down)) = (nudged(1e-6), nudged(-1e-6)) else { continue };
                    let pull: f64 = -up.iter().zip(&down).zip(&res).map(|((a, b), r)| (a - b) / 2e-6 * r).sum::<f64>();
                    let eps = 1e-6 * up.iter().zip(&down).map(|(a, b)| ((a - b) / 2e-6).det_powi(2)).sum::<f64>().sqrt() * miss(&res);
                    if at(hi) && pull > eps {
                        out.limits.push((*id, *i, true));
                    } else if at(lo) && pull < -eps {
                        out.limits.push((*id, *i, false));
                    }
                }
            }
            // A loop stopped it when the chain alone gets closer.
            // ponytail: names the first loop of several; trying each one open would name the one that binds.
            if let Some(first) = closers.first() {
                let k = drive.len();
                let mut alone = vals.clone();
                let mut alone_workspace = super::PlacementWorkspace::new(tree);
                let mut g =
                    |x: &[f64], _: Option<&mut [f64]>| misses(&mut alone_workspace, asm, r, scale, &drive, &[], x, &mut alone, &spent, &[], None);
                let (mut xo, bo, co) =
                    (start.get(..k).unwrap_or_default().to_vec(), raw_bounds.get(..k).unwrap_or_default(), cap.get(..k).unwrap_or_default());
                // The loops left open, nothing to pace.
                if let Some(ro) =
                    approach(&mut g, false, &|_, _| 0.0, mt, &mut xo, bo, co, tol, loose_gap(scale), THOROUGH, &mut { START_DAMPING }, None)
                    && miss(&ro) < miss(&res) - REACH_TOL.max(1e-9 * miss(&res))
                {
                    out.stopped_by_loop = Some(*first);
                }
            }
        }
        out.work = spent.get();
        // The stored values that changed, when that got it closer (by more than the solver's noise:
        // a held part doesn't creep).
        let gained = before - miss(&res) > 1e-7;
        for ((id, i), v) in vars.iter().zip(&apply_balls(&x, &balls)).filter(|_| gained) {
            let Some(j) = tree.joints.get(id) else { continue };
            if j.values.get(*i) == Some(v) {
                continue;
            }
            let q = out.values.entry(*id).or_insert_with(|| {
                let mut q = j.values.clone();
                q.resize(j.kind.dofs().len(), 0.0);
                q
            });
            if let Some(slot) = q.get_mut(*i) {
                *slot = *v;
            }
        }
        if known.is_none() {
            self.sizes = Some((around.into_owned(), sizes));
        }
        Ok(out)
    }
}

/// The sizes a reach goes by.
#[derive(Clone, Copy)]
struct Sizes {
    /// The size of its chain and loops ([`loop_scale`]).
    scale: f64,
    /// Where its point starts.
    point: Option<Vec3>,
    /// How far that is from the farthest joint of the chain.
    lever: f64,
}

/// The sizes of the reach `r` over the joints `path` of its chain, those of its loops with them in
/// `around`, at the values `vals` it starts from.
fn reach_sizes(tree: &Tree, r: &Reach, path: &BTreeSet<u64>, around: &BTreeSet<u64>, vals: &Values) -> Sizes {
    let point = tree.world(r.occurrence, vals).map(|t| apply_point(&t, r.point));
    let lever = path
        .iter()
        .filter_map(|id| {
            let (j, frames) = (tree.joints.get(id)?, tree.frames.get(id)?);
            Some(apply_point(&mat_mul(&tree.world(j.a.occurrence, vals)?, &frames.a), Vec3::ZERO).dist(point?))
        })
        .fold(0.0, f64::max);
    Sizes { scale: loop_scale(tree, around, vals), point, lever }
}

/// A unit quaternion (w, x, y, z): a turn that composes without the lock of Euler angles.
#[derive(Clone, Copy, Debug)]
struct Quat([f64; 4]);

impl Quat {
    fn mul(self, o: Quat) -> Quat {
        let ([a1, b1, c1, d1], [a2, b2, c2, d2]) = (self.0, o.0);
        Quat([
            a1 * a2 - b1 * b2 - c1 * c2 - d1 * d2,
            a1 * b2 + b1 * a2 + c1 * d2 - d1 * c2,
            a1 * c2 - b1 * d2 + c1 * a2 + d1 * b2,
            a1 * d2 + b1 * c2 - c1 * b2 + d1 * a2,
        ])
    }

    /// The opposite turn.
    fn conj(self) -> Quat {
        let [w, x, y, z] = self.0;
        Quat([w, -x, -y, -z])
    }

    /// The turn by the rotation vector `w`: |w| radians about its direction.
    fn exp([x, y, z]: [f64; 3]) -> Quat {
        let t = (x * x + y * y + z * z).sqrt();
        let (s, c) = (t / 2.0).det_sin_cos();
        let k = if t < 1e-12 { 0.5 } else { s / t };
        Quat([c, x * k, y * k, z * k])
    }

    /// A ball joint's turn for its (yaw, pitch, roll): about z, then y, then z (`motion`).
    fn zyz([a, b, c]: [f64; 3]) -> Quat {
        let (sa, ca) = (a / 2.0).det_sin_cos();
        let (sb, cb) = (b / 2.0).det_sin_cos();
        let (sc, cc) = (c / 2.0).det_sin_cos();
        Quat([ca, 0.0, 0.0, sa]).mul(Quat([cb, 0.0, sb, 0.0])).mul(Quat([cc, 0.0, 0.0, sc]))
    }

    /// Its (yaw, pitch, roll): of the two sets (at pitch 0 or 180°, the many), the one nearest
    /// `near`, each angle a whole number of turns from where it would wrap.
    fn to_zyz(self, near: [f64; 3]) -> [f64; 3] {
        let [a0, b0, c0] = near;
        let n = self.0.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
        let [w, x, y, z] = self.0.map(|v| v / n);
        let r22 = 1.0 - 2.0 * (x * x + y * y);
        let (r02, r12) = (2.0 * (x * z + w * y), 2.0 * (y * z - w * x));
        let (r20, r21) = (2.0 * (x * z - w * y), 2.0 * (y * z + w * x));
        let (r00, r10) = (1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z));
        // Not acos(r22): that rounds a turn under about 1e-8 to none, and a finite difference
        // there sees nothing tilt.
        let sin_b = r02.det_hypot(r12);
        let b = sin_b.det_atan2(r22);
        if sin_b > 1e-12 {
            let (a, c) = (r12.det_atan2(r02), r21.det_atan2(-r20));
            let one = [wrap(a, a0), wrap(b, b0), wrap(c, c0)];
            let two = [wrap(a + PI, a0), wrap(-b, b0), wrap(c + PI, c0)];
            let off = |v: &[f64; 3]| (v[0] - a0).abs() + (v[1] - b0).abs() + (v[2] - c0).abs();
            if off(&two) < off(&one) { two } else { one }
        } else if r22 > 0.0 {
            // Pitch 0: only yaw + roll is known; yaw stays.
            [a0, wrap(0.0, b0), wrap(r10.det_atan2(r00) - a0, c0)]
        } else {
            // Pitch 180°: only roll − yaw is known; yaw stays.
            [a0, wrap(PI, b0), wrap(a0 + r10.det_atan2(-r00), c0)]
        }
    }
}

/// A ball joint's yaw, pitch and roll (radians) for a rotation vector in A's frame.
/// Choose the equivalent Z-Y-Z branch nearest `near`, preserving its yaw at either Euler
/// singularity. Non-finite inputs or a turn that cannot be represented return `None`.
pub fn ball_values_from_rotation_vector(turn: Vec3, near: [f64; 3]) -> Option<[f64; 3]> {
    if !turn.is_finite() || !near.iter().all(|v| v.is_finite()) {
        return None;
    }
    let values = Quat::exp([turn.x, turn.y, turn.z]).to_zyz(near);
    values.iter().all(|v| v.is_finite()).then_some(values)
}

/// How far (radians) a ball joint turns from the (yaw, pitch, roll) `a` to `b`: near pitch 0 a
/// small turn changes its yaw and roll a lot.
pub(super) fn ball_turn_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    let [w, x, y, z] = Quat::zyz(a).conj().mul(Quat::zyz(b)).0;
    2.0 * (x * x + y * y + z * z).sqrt().det_atan2(w.abs())
}

/// `t` moved by whole turns to lie nearest `near`.
fn wrap(t: f64, near: f64) -> f64 {
    t + TAU * ((near - t) / TAU).round()
}

/// A ball joint whose three values all move in a reach or a loop solve. It is solved over a small
/// turn from where it starts (a rotation vector in its own frame, radians) instead of its Euler
/// angles, which lock at pitch 0: there yaw and roll turn about the same axis, and nothing tilts it
/// the other way (#12873, #14852).
pub(super) struct BallTurn {
    id: u64,
    /// Where its yaw is in the solve's values; pitch and roll follow.
    pub(super) at: usize,
    from: Quat,
    start: [f64; 3],
    bounds: [(f64, f64); 3],
}

impl BallTurn {
    /// Its (yaw, pitch, roll) for the turn in `x`, each held within its limits (pitch is the
    /// angle between the joint's z axes, so its limits hold it in a cone, its yaw still free).
    pub(super) fn values(&self, x: &[f64]) -> Option<[f64; 3]> {
        let w = x.get(self.at..self.at + 3)?;
        let v = self.from.mul(Quat::exp([*w.first()?, *w.get(1)?, *w.get(2)?])).to_zyz(self.start);
        let mut out = [0.0; 3];
        for ((o, v), (lo, hi)) in out.iter_mut().zip(v).zip(self.bounds) {
            *o = v.max(lo).min(hi);
        }
        Some(out)
    }

    /// Whether this ball starts at a limit, far enough from pitch `0` / `±π` that its Z-Y-Z angles
    /// don't lock — solving it directly in Z-Y-Z lets `bounded_step` hold active limits instead of
    /// clamping after a rotation-vector step (#25705).
    fn on_a_limit(&self) -> bool {
        let rem = self.start[1].rem_euclid(std::f64::consts::PI);
        if !(rem > 0.1 && rem < std::f64::consts::PI - 0.1) {
            return false;
        }
        self.start.iter().zip(self.bounds).any(|(v, (lo, hi))| {
            let at = |l: f64| l.is_finite() && (v - l).abs() <= 1e-9 * l.abs().max(1.0);
            at(lo) || at(hi)
        })
    }
}

/// Convert solver state `x` into joint values by applying each `BallTurn`.
fn apply_balls(x: &[f64], balls: &[BallTurn]) -> Vec<f64> {
    let mut v = x.to_vec();
    for b in balls {
        if let (Some(q), Some(slot)) = (b.values(x), v.get_mut(b.at..b.at + 3)) {
            slot.copy_from_slice(&q);
        }
    }
    v
}

/// Initial solver state, bounds, and paced scalar values for `base` given `balls`. `moving`, in order: the
/// values that may change (those solved for, and those motion links set).
fn parametrise(
    tree: &Tree,
    around: &BTreeSet<u64>,
    moving: &[(u64, usize)],
    raw_bounds: &[(f64, f64)],
    span: f64,
    base: &[f64],
    balls: &[BallTurn],
) -> (Vec<f64>, Vec<(f64, f64)>, Vec<((u64, usize), f64)>) {
    let mut x0 = base.to_vec();
    let mut bounds = raw_bounds.to_vec();
    for k in balls.iter().flat_map(|b| b.at..b.at + 3) {
        if let (Some(x), Some(b)) = (x0.get_mut(k), bounds.get_mut(k)) {
            (*x, *b) = (0.0, (f64::NEG_INFINITY, f64::INFINITY));
        }
    }
    // Every value around the chain and its loops, links included, moves at most a step at a time:
    // a value a link sets can turn far more than the one that drives it, and a loop must stay
    // closed on the way, as joint.drive steps its loops. A ball joint in `balls` is paced by its
    // turn (`cap`) instead: near pitch 0 a small turn changes its yaw and roll a lot.
    // One that does not change is no way from where it was, which is the least a stride is.
    let moves = |v: &(u64, usize)| moving.binary_search(v).is_ok();
    #[cfg(test)]
    let moves = |v: &(u64, usize)| tests::PACES_ALL.with(Cell::get) || moves(v);
    let mut paced = Vec::new();
    for j in around.iter().filter_map(|id| tree.joints.get(id)).filter(|j| !balls.iter().any(|b| b.id == j.id)) {
        for i in (0..j.kind.dofs().len()).filter(|i| moves(&(j.id, *i))) {
            paced.push(((j.id, i), if j.kind.is_angle(i) { STEP_ANGLE.to_radians() } else { STEP_SHARE * span }));
        }
    }
    (x0, bounds, paced)
}

/// The ball joints among `vars` with all three values there, in order.
pub(super) fn ball_turns(tree: &Tree, vars: &[(u64, usize)], start: &[f64], bounds: &[(f64, f64)]) -> Vec<BallTurn> {
    vars.windows(3)
        .enumerate()
        .filter_map(|(at, w)| {
            let [(id, 0), (i1, 1), (i2, 2)] = w else { return None };
            (id == i1 && id == i2 && tree.joints.get(id).is_some_and(|j| j.kind == JointKind::Ball)).then_some(())?;
            let s = [*start.get(at)?, *start.get(at + 1)?, *start.get(at + 2)?];
            Some(BallTurn { id: *id, at, from: Quat::zyz(s), start: s, bounds: [*bounds.get(at)?, *bounds.get(at + 1)?, *bounds.get(at + 2)?] })
        })
        .collect()
}

/// The target's misses with the values `vars` at `x`: the point's (mm), then the axis's (as mm
/// across the chain's `scale`), then the gaps of the loops `closers`, weighted.
fn misses(
    workspace: &mut super::PlacementWorkspace,
    asm: &Assembly,
    r: &Reach,
    scale: f64,
    vars: &[(u64, usize)],
    closers: &[u64],
    x: &[f64],
    work: &mut Values,
    spent: &Cell<usize>,
    sloped: &[bool],
    jac: Option<&mut [f64]>,
) -> Option<Vec<f64>> {
    spent.set(spent.get() + 1);
    if spent.get() > MAX_LOOP_WORK {
        return None;
    }
    for ((id, i), v) in vars.iter().zip(x) {
        if let Some(slot) = work.get_mut(id).and_then(|q| q.get_mut(*i)) {
            *slot = *v;
        }
    }
    apply_links(asm, work);
    let tree = workspace.tree;
    // An open chain has only one target placement to read. Loops share their ancestors with
    // that target, but a single placement needs no residual-local map.
    let mut out = if closers.is_empty() {
        target(tree, r, scale, work)?
    } else {
        let mut placed = workspace.at(work);
        let mut out = target_at(&placed.world(r.occurrence)?, r, scale);
        placed.closure_gaps(closers, scale, &mut out)?;
        out
    };
    let n = if r.axis.is_some() { 6 } else { 3 };
    for v in out.iter_mut().skip(n) {
        *v *= LOOP_WEIGHT;
    }
    if let Some(jac) = jac {
        // Columns it can't work out stay NaN, and are taken by differences.
        if slopes(workspace, r, scale, vars, closers, work, sloped, jac).is_none() {
            jac.fill(f64::NAN);
        }
        // The work the central differences of those columns would have spent, so the reach's
        // budget runs out where it did.
        for _ in 1..2 * sloped.iter().filter(|s| **s).count() {
            spent.set(spent.get() + 1);
            if spent.get() > MAX_LOOP_WORK {
                return None;
            }
        }
    }
    out.iter().all(|v| v.is_finite()).then_some(out)
}

/// The Jacobian of `misses` at the values `work` into `jac` (row-major, `vars.len()` columns), in
/// the columns `sloped` marks: a value on the occurrence's chain moves its point (and turns its
/// axis) at its joint's world rate (`Placements::rates`); the loops' rows are their gaps' slopes,
/// weighted as `misses` weighs them.
fn slopes(
    workspace: &mut super::PlacementWorkspace,
    r: &Reach,
    scale: f64,
    vars: &[(u64, usize)],
    closers: &[u64],
    work: &Values,
    sloped: &[bool],
    jac: &mut [f64],
) -> Option<()> {
    #[cfg(test)]
    super::tests::SLOPED_JACOBIANS.with(|n| n.set(n.get() + 1));
    let tree = workspace.tree;
    let n = vars.len();
    let mut placed = workspace.at(work);
    let rates = placed.rates(vars, sloped)?;
    let t = placed.world(r.occurrence)?;
    let point = apply_point(&t, r.point);
    let axis = r.axis.map(|(a, _)| apply_vector(&t, a));
    let chain: BTreeSet<u64> = tree.path(r.occurrence).1.iter().map(|(k, _)| *k).collect();
    for (k, (((id, _), s), rate)) in vars.iter().zip(sloped).zip(&rates).enumerate() {
        if !*s {
            continue;
        }
        let rate = rate.as_ref().filter(|_| chain.contains(id));
        let p = rate.map_or(Vec3::ZERO, |m| apply_point(m, point));
        let mut rows = vec![p.x, p.y, p.z];
        if let Some(a) = axis {
            let w = rate.map_or(Vec3::ZERO, |m| apply_vector(m, a) * scale);
            rows.extend([w.x, w.y, w.z]);
        }
        for (row, v) in rows.into_iter().enumerate() {
            *jac.get_mut(row * n + k)? = v;
        }
    }
    let mt = if r.axis.is_some() { 6 } else { 3 };
    placed.closure_slopes(closers, scale, vars, sloped, &rates, LOOP_WEIGHT, mt, jac)
}

/// The target's misses for these values: the point's (mm), then the axis's (as mm across `scale`).
fn target(tree: &Tree, r: &Reach, scale: f64, vals: &Values) -> Option<Vec<f64>> {
    Some(target_at(&tree.world(r.occurrence, vals)?, r, scale))
}

fn target_at(t: &crate::Mat, r: &Reach, scale: f64) -> Vec<f64> {
    let d = apply_point(t, r.point) - r.to;
    let mut out = vec![d.x, d.y, d.z];
    if let Some((a, z)) = r.axis {
        let w = (apply_vector(t, a) - z) * scale;
        out.extend([w.x, w.y, w.z]);
    }
    out
}

/// How many steps apart the values `vars` at `a` and at `b` put the `paced` values (each with its
/// step), motion links followed. `work`: the values at `a` and at `b`, two copies of `vals` that
/// calls with these `vars` write in turn ([`values_at`]), so that no call copies them.
fn stride(
    asm: &Assembly,
    vals: &Values,
    work: &mut (Values, Values),
    vars: &[(u64, usize)],
    paced: &[((u64, usize), f64)],
    a: &[f64],
    b: &[f64],
) -> f64 {
    let (wa, wb) = work;
    values_at(asm, vals, vars, a, wa);
    values_at(asm, vals, vars, b, wb);
    let get = |w: &Values, id: &u64, i: usize| w.get(id).and_then(|q| q.get(i)).copied().unwrap_or(0.0);
    paced.iter().map(|((id, i), step)| (get(wb, id, *i) - get(wa, id, *i)).abs() / step).fold(0.0, f64::max)
}

/// `vals` with the values `vars` at `x`, motion links followed, written into `w`: a copy of
/// `vals` that earlier calls with these `vars` may have written. Those wrote only the values of
/// `vars` and the values links set (`apply_links` sets nothing else), so these are put back from
/// `vals` first: `w` is then `vals` again, as a fresh copy would be, before `x` goes in.
fn values_at(asm: &Assembly, vals: &Values, vars: &[(u64, usize)], x: &[f64], w: &mut Values) {
    let mut put_back = |id: &u64, i: usize| {
        if let (Some(slot), Some(v)) = (w.get_mut(id).and_then(|q| q.get_mut(i)), vals.get(id).and_then(|q| q.get(i))) {
            *slot = *v;
        }
    };
    for (id, i) in vars {
        put_back(id, *i);
    }
    for l in &asm.links {
        put_back(&l.b, l.ib);
    }
    for ((id, i), v) in vars.iter().zip(x) {
        if let Some(slot) = w.get_mut(id).and_then(|q| q.get_mut(*i)) {
            *slot = *v;
        }
    }
    apply_links(asm, w);
}

/// Levenberg-Marquardt that stays on the loops: move `x` (within `bounds`, at most `cap` per value
/// and a step of every value `stride` measures, links included, a step) to bring the first `mt` values of `f` (the target's misses) toward zero, the rest (the
/// loops' weighted gaps) at zero. Each step is solved over all the rows, values the step would
/// take past a limit held there (`bounded_step`), then put back on the loops (`close_within` on their gaps) and taken
/// when it gets closer. It ends at the target, or as close as the limits and loops let it get.
/// Returns `f` there, or `None` when the loops don't close at the start (within `loose`).
fn approach(
    f: &mut Sloped,
    sloped: bool,
    stride: &dyn Fn(&[f64], &[f64]) -> f64,
    mt: usize,
    x: &mut Vec<f64>,
    bounds: &[(f64, f64)],
    cap: &[f64],
    tol: f64,
    loose: f64,
    effort: Effort,
    damping: &mut f64,
    pin: Option<usize>,
) -> Option<Vec<f64>> {
    let n = x.len();
    let miss = |r: &[f64]| r.iter().take(mt).map(|v| v * v).sum::<f64>();
    // The loops close first, to `tol` or as near as they come within `loose` (`close_within`),
    // and stay that closed, or within `loose` where their gap grows as they move (#6211).
    let loops = f(x, None)?.len() > mt;
    // The loops' rows of `f` alone, and of its Jacobian.
    let loop_rows = |f: &mut Sloped, y: &[f64], jac: Option<&mut [f64]>| -> Option<Vec<f64>> {
        let Some(jac) = jac else { return f(y, None).map(|r| r.get(mt..).unwrap_or_default().to_vec()) };
        let mut whole = vec![f64::NAN; mt * y.len() + jac.len()];
        let r = f(y, Some(&mut whole))?;
        jac.copy_from_slice(whole.get(mt * y.len()..)?);
        Some(r.get(mt..).unwrap_or_default().to_vec())
    };
    let mut loop_tol = tol * LOOP_WEIGHT;
    if loops {
        let mut gaps = |y: &[f64], jac: Option<&mut [f64]>| loop_rows(f, y, jac);
        loop_tol = super::close_at_start(&mut gaps, x, bounds, loop_tol, loose * LOOP_WEIGHT, sloped, pin)?;
    }
    let close = |f: &mut Sloped, x: &mut Vec<f64>| {
        close_within_by(&mut |y, jac| loop_rows(f, y, jac), x, bounds, loop_tol, loose * LOOP_WEIGHT, sloped).is_some()
    };
    let mut r = f(x, None)?;
    // The damping it starts with, and hands back as it ends (a drag's next frame goes on from it).
    let (mut lambda, mut kicked) = (*damping, false);
    for _ in 0..effort.steps {
        if largest(r.get(..mt).unwrap_or_default()) <= tol {
            break;
        }
        let from = x.clone();
        let m = r.len();
        let Some(jac) = sloped_jacobian(f, x, m, sloped) else { break };
        // The normal equations JᵀJ δ = −Jᵀr, and the target rows' share of the diagonal (the
        // damping scales with it, so the loops' weight doesn't slow the step along them).
        let (mut jtj, mut g, mut diag) = (linalg::Mat::zeros(n, n), vec![0.0; n], vec![0.0; n]);
        for (row, ri) in r.iter().enumerate() {
            let a = jac.get(row * n..(row + 1) * n).unwrap_or_default();
            for (p, ap) in a.iter().enumerate().filter(|(_, v)| **v != 0.0) {
                if let Some(gp) = g.get_mut(p) {
                    *gp -= ap * ri;
                }
                if row < mt
                    && let Some(dp) = diag.get_mut(p)
                {
                    *dp += ap * ap;
                }
                for (q, aq) in a.iter().enumerate().skip(p) {
                    jtj.add(p, q, ap * aq);
                }
            }
        }
        for p in 0..n {
            for q in 0..p {
                jtj.set(p, q, jtj.get(q, p));
            }
        }
        let (mut stepped, mut tries) = (false, 0);
        while lambda < 1e12 && !stepped && tries < effort.tries {
            tries += 1;
            // Solved with the values the step would take past their limits held there (and let go
            // where moving back inside does better), as the loops are solved (`bounded_step`).
            let mut a = jtj.clone();
            for p in 0..n {
                a.add(p, p, lambda * (1.0 + diag.get(p).copied().unwrap_or(0.0)));
            }
            if let Some(d) = bounded_step(&a, &g, x, bounds) {
                let full: Vec<f64> = x.iter().zip(&d).map(|(v, dv)| v + dv).collect();
                let over = d.iter().zip(cap).map(|(d, c)| d.abs() / c).fold(1.0f64, f64::max).max(stride(x, &full));
                let mut next: Vec<f64> = x.iter().zip(&d).zip(bounds).map(|((v, dv), (lo, hi))| (v + dv / over).max(*lo).min(*hi)).collect();
                // Checked again once taken: a link held at a limit or the loops closed again may
                // move it further than foreseen (joint.drive halves such steps too).
                if (!loops || close(f, &mut next))
                    && stride(x, &next) <= 2.0
                    && let Some(rn) = f(&next, None)
                    && miss(&rn) < miss(&r)
                {
                    (*x, r) = (next, rn);
                    // A step cut down to the cap (as at a stretched, singular pose) damps the next one
                    // more instead of less, so it doesn't crawl along its longest value.
                    lambda = if over > 1.0 { (lambda * over).min(1e6) } else { (lambda / 3.0).max(1e-9) };
                    stepped = true;
                }
            }
            if !stepped {
                lambda *= 4.0;
            }
        }
        // A small step ends it only once its damping is modest: a step kept small by damping a
        // frame carried from being stuck at a limit is not the frame being close.
        if stepped && lambda < 1.0 && x.iter().zip(&from).zip(cap).all(|((v, w), c)| (v - w).abs() <= effort.settle * c) {
            break;
        }
        if !stepped {
            // Where nothing changes the misses to first order but they aren't least (the target
            // straight across a pivot from the point), a small kick off it gets closer, once.
            if kicked || !effort.kick {
                break;
            }
            kicked = true;
            // Both ways: one may run into a limit.
            for sign in [1.0, -1.0] {
                let mut next: Vec<f64> = x
                    .iter()
                    .zip(cap.iter().zip(bounds))
                    .enumerate()
                    .map(|(k, (v, (c, (lo, hi))))| (v + sign * 1e-3 * c * if k % 2 == 0 { 1.0 } else { -1.0 }).max(*lo).min(*hi))
                    .collect();
                if (!loops || close(f, &mut next))
                    && stride(x, &next) <= 2.0
                    && let Some(rn) = f(&next, None)
                    && miss(&rn) < miss(&r)
                {
                    (*x, r, lambda, stepped) = (next, rn, 1e-3, true);
                    break;
                }
            }
            if !stepped {
                break;
            }
        }
    }
    *damping = lambda;
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{PLACEMENT_INSERTS, PLACEMENT_STEPS, chain, linkage, open_chain, placement_tree, same_reach};
    use super::*;
    use cad_geom::det::DetMath;

    thread_local! {
        /// Whether a stride is measured over the values that do not change too.
        pub(super) static PACES_ALL: Cell<bool> = const { Cell::new(false) };
    }

    /// The reach of the point 5 along x of `occurrence` to `to`.
    fn reach_to(occurrence: u64, to: Vec3) -> Reach {
        Reach { occurrence, point: Vec3::new(5.0, 0.5, 0.0), to, axis: None, joints: None, path: Vec::new(), scope: ReachScope::Chain }
    }

    /// The reaches of one part from one design, each with one joint or two that may move, go as each does on the
    /// design laid out for it alone, whatever the ones before it moved: on open chains, one with limits and
    /// one with a motion link, and round loops, near and far, at a frame's effort and at full. The design is
    /// laid out once for them, the sizes they go by are worked out once on a chain, and what a stride is
    /// measured over does not matter.
    #[test]
    fn reaches_that_differ_in_the_joints_that_move_go_as_each_alone() {
        let st = ModelState::default();
        let mut limited = open_chain(6);
        for j in &mut limited.assembly.joints {
            j.limits = vec![Some((j.values[0] - 0.1, j.values[0] + 0.3))];
        }
        let mut linked = open_chain(6);
        linked.assembly.links = vec![super::super::MotionLink { a: 2, ia: 0, b: 4, ib: 0, ..chain(3, 0.1).links[0].clone() }];
        let mut moved = 0;
        for (what, doc, occurrence, joints) in [
            ("an open chain", open_chain(6), 6, 6),
            ("one with limits", limited, 6, 6),
            ("one with a link", linked, 6, 6),
            ("a linkage", linkage(0), 2, 4),
            ("a linkage on a base", linkage(4), 2, 4),
        ] {
            for to in [Vec3::new(31.0, 22.0, 3.0), Vec3::new(20.0, -40.0, 0.0), Vec3::new(900.0, 900.0, 0.0)] {
                for axis in [None, Some((Vec3::X, Vec3::Y))] {
                    let r = Reach { axis, ..reach_to(occurrence, to) };
                    let mut layout = SharedLayout::new(&st);
                    let _ = reach_on(&doc, &st, &r, &mut layout);
                    let before = layout.counts();
                    let design = ReachDesign::new(&doc, &st, &r);
                    let mut reaches = design.reaches(Some(&mut layout)).unwrap();
                    let one = (1..=joints).map(|j| BTreeSet::from([j]));
                    for of in one.chain((1..joints).map(|j| BTreeSet::from([j, joints]))).chain([BTreeSet::new(), BTreeSet::from([99])]) {
                        let what = format!("{what}, {to:?}, axis {axis:?}, joints {of:?}");
                        let alone = Reach { joints: Some(of.clone()), ..r.clone() };
                        let (mut carry, mut own) = (FrameCarry::default(), FrameCarry::default());
                        same_reach(&reaches.reach_frame(&of, &mut carry), &reach_frame(&doc, &st, &alone, &mut own), &format!("{what}, frame"));
                        assert_eq!(carry, own, "{what}: the damping carried on");
                        let found = reaches.reach(&of);
                        same_reach(&found, &reach(&doc, &st, &alone), &what);
                        PACES_ALL.set(true);
                        same_reach(&found, &reaches.reach(&of), &format!("{what}, all paced"));
                        PACES_ALL.set(false);
                        moved += usize::from(found.is_ok_and(|found| !found.values.is_empty()));
                    }
                    let after = layout.counts();
                    assert_eq!((after.0, after.1), (before.0, before.1 + 1), "{what}: laid out, and served");
                }
            }
        }
        assert!(moved > 50, "{moved} reaches move something");
    }

    /// The stride read through two kept maps is the one worked out on fresh copies of the values,
    /// to the bit, call after call: links down a chain stored from its end, one held at its
    /// limit, a chain that comes back round on itself, a link from a value its joint lacks, and
    /// a value of a joint that is not there.
    #[test]
    fn a_stride_on_kept_values_is_the_one_on_fresh_copies() {
        fn on_copies(asm: &Assembly, vals: &Values, vars: &[(u64, usize)], paced: &[((u64, usize), f64)], a: &[f64], b: &[f64]) -> f64 {
            let at = |x: &[f64]| {
                let mut w = vals.clone();
                for ((id, i), v) in vars.iter().zip(x) {
                    if let Some(slot) = w.get_mut(id).and_then(|q| q.get_mut(*i)) {
                        *slot = *v;
                    }
                }
                apply_links(asm, &mut w);
                w
            };
            let (wa, wb) = (at(a), at(b));
            let get = |w: &Values, id: &u64, i: usize| w.get(id).and_then(|q| q.get(i)).copied().unwrap_or(0.0);
            paced.iter().map(|((id, i), step)| (get(&wb, id, *i) - get(&wa, id, *i)).abs() / step).fold(0.0, f64::max)
        }
        let link = |a: u64, ia: usize, b: u64| super::super::MotionLink {
            a,
            ia,
            b,
            ib: 0,
            ratio: -0.5,
            offset: 1.0,
            offset_expr: None,
            coupling: None,
            lift: Vec::new(),
            carried_cam: false,
        };
        let mut round = chain(6, 5.0);
        round.links.push(link(5, 0, 1));
        let mut lacking = chain(4, 0.0);
        lacking.links.push(link(1, 7, 2));
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 140.0 - 70.0
        };
        let mut calls = 0;
        for asm in [chain(8, 10.0), chain(8, 40.0), round, lacking, chain(3, 0.0)] {
            // The values the links leave, and values off them (a drag's start need not be on them).
            let settled = joint_values(&asm);
            let mut off = settled.clone();
            for q in off.values_mut() {
                for v in q.iter_mut() {
                    *v += next();
                }
            }
            for vals in [settled, off] {
                for vars in [vec![(1, 0)], vec![(3, 0), (1, 0)], vec![(2, 0), (9, 0), (4, 0)], vec![(1, 0), (2, 0), (3, 0)]] {
                    let paced: Vec<((u64, usize), f64)> =
                        asm.joints.iter().map(|j| ((j.id, 0), 0.25 + j.id as f64)).chain([((9, 0), 1.0), ((2, 3), 2.0)]).collect();
                    let mut work = (vals.clone(), vals.clone());
                    for _ in 0..40 {
                        let a: Vec<f64> = vars.iter().map(|_| next()).collect();
                        let b: Vec<f64> = vars.iter().map(|_| next()).collect();
                        let want = on_copies(&asm, &vals, &vars, &paced, &a, &b);
                        let got = stride(&asm, &vals, &mut work, &vars, &paced, &a, &b);
                        assert_eq!(got.to_bits(), want.to_bits(), "{vars:?} {a:?} {b:?}: {got} {want}");
                        calls += 1;
                    }
                }
            }
        }
        assert_eq!(calls, 5 * 2 * 4 * 40);
    }

    /// A ball joint's quaternion is the turn `motion` places it by, and its angles come back
    /// from it: the nearer of the two sets, and at pitch 0 the yaw it had.
    #[test]
    fn a_ball_turn_matches_the_joint_and_comes_back() {
        let rot = |q: Quat, v: Vec3| {
            let [w, x, y, z] = q.0;
            let u = Vec3::new(x, y, z);
            v + u.cross(v) * (2.0 * w) + u.cross(u.cross(v)) * 2.0
        };
        for zyz in [[0.3, 0.4, -1.2], [-2.0, -0.5, 0.7], [1.0, 3.0, 0.2], [0.5, 0.0, 0.25]] {
            let (q, m) = (Quat::zyz(zyz), super::super::motion(JointKind::Ball, &zyz));
            for v in [Vec3::X, Vec3::Y, Vec3::Z] {
                assert!(rot(q, v).dist(apply_vector(&m, v)) < 1e-12, "{zyz:?} {v:?}");
            }
            let back = q.to_zyz(zyz);
            assert!(back.iter().zip(zyz).all(|(a, b)| (a - b).abs() < 1e-9), "{zyz:?} -> {back:?}");
        }
        // Pitch negative, asked near it: the same turn as pitch positive, yaw and roll a half
        // turn round, but given as it was.
        let zyz = [0.2, -0.4, 0.1];
        let back = Quat::zyz(zyz).to_zyz(zyz);
        assert!(back.iter().zip(zyz).all(|(a, b)| (a - b).abs() < 1e-9), "{back:?}");
        // A small turn off pitch 0 tilts it whichever way it points.
        let tilted = Quat::zyz([0.0; 3]).mul(Quat::exp([0.05, 0.0, 0.0])).to_zyz([0.0; 3]);
        assert!((tilted[1].abs() - 0.05).abs() < 1e-9, "{tilted:?}");
        // That tilt is a turn of 0.05, though its yaw and roll moved a quarter turn each; and a
        // turn is as far either way.
        assert!((ball_turn_between([0.0; 3], tilted) - 0.05).abs() < 1e-9, "{tilted:?}");
        assert!((ball_turn_between([0.3, 0.4, -1.2], [-2.0, -0.5, 0.7]) - ball_turn_between([-2.0, -0.5, 0.7], [0.3, 0.4, -1.2])).abs() < 1e-12);
    }

    #[test]
    fn ball_rotation_vectors_keep_the_near_branch_and_refuse_non_finite_values() {
        for degrees in [
            [90.0_f64, 0.0, 0.0],
            [-90.0, 90.0, 90.0],
            [0.0, 90.0, 0.0],
            [20.0, -40.0, 10.0],
            [450.0, 30.0, -390.0],
            [450.0, 0.0, -360.0],
            [35.0, 180.0, -25.0],
        ] {
            let near = degrees.map(f64::to_radians);
            let mut q = Quat::zyz(near).0;
            if q[0] < 0.0 {
                q = q.map(|v| -v);
            }
            let [w, x, y, z] = q;
            let sine = x.det_hypot(y).det_hypot(z);
            let scale = if sine < 1e-12 { 2.0 } else { 2.0 * sine.det_atan2(w) / sine };
            let values = ball_values_from_rotation_vector(Vec3::new(x, y, z) * scale, near).unwrap();
            assert!(values.iter().zip(near).all(|(a, b)| (a - b).abs() < 1e-9), "{degrees:?}: {values:?}");
        }
        for turn in [Vec3::new(f64::NAN, 0.0, 0.0), Vec3::new(0.0, f64::INFINITY, 0.0), Vec3::new(f64::MAX, 0.0, 0.0)] {
            assert!(ball_values_from_rotation_vector(turn, [0.0; 3]).is_none());
        }
        assert!(ball_values_from_rotation_vector(Vec3::ZERO, [f64::NAN, 0.0, 0.0]).is_none());
    }

    /// Exercise the IK callback itself: removing sharing at this call site must fail even if
    /// the reusable placement helper still passes its own tests.
    #[test]
    fn ik_residual_reuses_target_and_loop_ancestors_at_the_call_site() {
        let mut asm = chain(6, 0.2);
        asm.joints[5].a.occurrence = 3;
        asm.joints[5].b.occurrence = 4;
        let tree = placement_tree(&asm);
        let base = joint_values(&asm);
        let mut workspace = super::super::PlacementWorkspace::new(&tree);
        let mut cold = true;
        for axis in [None, Some((Vec3::Y, Vec3::Z))] {
            let r = Reach {
                occurrence: 3,
                point: Vec3::new(1.0, 2.0, 3.0),
                to: Vec3::new(7.0, 11.0, 13.0),
                axis,
                joints: None,
                path: Vec::new(),
                scope: ReachScope::Chain,
            };
            for x in [0.2, 0.2 + 1e-6, 0.2 - 1e-6, 1.3] {
                let mut reference = base.clone();
                reference.get_mut(&1).unwrap()[0] = x;
                apply_links(&asm, &mut reference);
                let mut expected = target(&tree, &r, 37.0, &reference).unwrap();
                let n = expected.len();
                super::super::closure_gaps(&mut super::super::PlacementWorkspace::new(&tree), &[6], &reference, 37.0, &mut expected).unwrap();
                for v in expected.iter_mut().skip(n) {
                    *v *= LOOP_WEIGHT;
                }
                let mut work = base.clone();
                let spent = Cell::new(0);
                PLACEMENT_STEPS.with(|steps| steps.set(0));
                PLACEMENT_INSERTS.with(|inserts| inserts.set(0));
                let actual = misses(&mut workspace, &asm, &r, 37.0, &[(1, 0)], &[6], &[x], &mut work, &spent, &[], None);
                assert_eq!(actual, Some(expected));
                assert_eq!(
                    PLACEMENT_INSERTS.with(|inserts| inserts.get()),
                    if cold { 4 } else { 0 },
                    "IK must retain cache storage across evaluations"
                );
                cold = false;
                assert_eq!(spent.get(), 1, "reuse must not skip a finite-difference evaluation or bypass its work cap");
                assert_eq!(PLACEMENT_STEPS.with(|steps| steps.get()), 5, "four tree placements shared by the target and loop, plus the closing step");
            }
            let mut work = base.clone();
            let spent = Cell::new(MAX_LOOP_WORK);
            PLACEMENT_STEPS.with(|steps| steps.set(0));
            assert!(misses(&mut workspace, &asm, &r, 37.0, &[(1, 0)], &[6], &[0.2], &mut work, &spent, &[], None).is_none());
            assert_eq!(PLACEMENT_STEPS.with(|steps| steps.get()), 0);
        }
    }

    /// The reach's Jacobian from the joints' motion (the target's point and axis rows, then the
    /// loop's weighted gaps) equals the central-difference one, for a chain with a loop and
    /// for the chain alone; and it spends the work the differences would have spent.
    #[test]
    fn a_reachs_jacobian_from_the_joints_motion_matches_central_differences() {
        use JointKind::{Ball, Cylindrical, Planar, Revolute, Slider};
        for kinds in [[Revolute, Slider, Revolute, Slider, Revolute, Slider], [Slider, Cylindrical, Ball, Revolute, Planar, Cylindrical]] {
            let mut asm = chain(6, 0.0);
            asm.links.clear();
            for (j, kind) in asm.joints.iter_mut().zip(kinds) {
                j.kind = kind;
                j.values = (0..kind.dofs().len()).map(|i| 0.3 + 0.2 * i as f64 + 0.1 * j.id as f64).collect();
                j.limits = vec![None; kind.dofs().len()];
                j.flip = j.id % 2 == 1;
            }
            asm.joints[5].a.occurrence = 3;
            asm.joints[5].b.occurrence = 4;
            let tree = placement_tree(&asm);
            let base = joint_values(&asm);
            let vars: Vec<(u64, usize)> = asm.joints.iter().flat_map(|j| (0..j.kind.dofs().len()).map(|i| (j.id, i))).collect();
            let x: Vec<f64> = vars.iter().map(|(id, i)| base[id][*i]).collect();
            let sloped = vec![true; vars.len()];
            for (axis, closers) in [(None, vec![6]), (Some((Vec3::Y, Vec3::Z)), vec![6]), (Some((Vec3::X, Vec3::Y)), vec![])] {
                let r = Reach {
                    occurrence: 3,
                    point: Vec3::new(1.0, 2.0, 3.0),
                    to: Vec3::new(7.0, 11.0, 13.0),
                    axis,
                    joints: None,
                    path: Vec::new(),
                    scope: ReachScope::Chain,
                };
                let mut workspace = super::super::PlacementWorkspace::new(&tree);
                let mut work = base.clone();
                let spent = Cell::new(0);
                let mut f =
                    |y: &[f64], jac: Option<&mut [f64]>| misses(&mut workspace, &asm, &r, 37.0, &vars, &closers, y, &mut work, &spent, &sloped, jac);
                let m = f(&x, None).unwrap().len();
                spent.set(0);
                let from_motion = sloped_jacobian(&mut f, &x, m, true).unwrap();
                assert_eq!(spent.get(), 2 * vars.len(), "{kinds:?}: the work of the differences");
                let by_differences = jacobian(&mut |y| f(y, None), &x, m).unwrap();
                assert!(from_motion.iter().take(3 * vars.len()).any(|v| v.abs() > 1e-3), "{kinds:?}: the point moves");
                super::super::tests::assert_jacobians_agree(
                    &from_motion,
                    &by_differences,
                    &f(&x, None).unwrap(),
                    &format!("{kinds:?}, axis {axis:?}, loops {closers:?}"),
                );
            }
        }
    }
}
