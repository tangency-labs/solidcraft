//! Dragging a part that joints place moves it as far as its joints allow: the point grabbed goes
//! as near the pointer on the screen as they let it, also where they move it at an angle to the
//! view (#31869, `joint.reach`'s `along`); what they leave free along the view stays in the plane
//! through the point that faces the view. Each frame solves the reach on
//! the drag's own copy of the design and only shows it (`Session::drag_preview`); the release
//! applies the last frame as one `joint.reach`, the drag's one undo step, and Escape leaves the
//! design as it was (#6325). Where the parts' new places make slow features compute again (a cut
//! across the assembly), the release computes off the window thread, as undo does (`deferred`):
//! the view goes on showing the last frame until it lands ([`Released`]).
//!
//! With contact sets on, a drag stops where two parts of a set touch (#14682). Only `joint.reach`
//! itself checks that, so such a drag runs the command at each frame, on its own copy of the
//! design (`ComputedCommands::execute_step`): the frames are shown as the others are, the parts
//! moved on the GPU, and the release takes the copy's design as the drag's one undo step, so the
//! design and the view's scene are not rebuilt at each pointer move. Escape leaves the design as
//! it was. Tests can run such a drag's frames on the design instead, through the thread-local
//! `ON_THE_DESIGN`, to compare the two ways. A drag runs its frames on the design, as every drag
//! did before #6325, when it begins while moves are shown but not captured (a free move, or an
//! exploded view that leaves the grabbed part in place), whose shown frames would start from where
//! the design has the parts, in a design with more joints than the release's `from` takes, and with
//! the assembly's Move handles open or a component active in its place: its first frame that moves
//! adds the undo step, the later frames keep that one, and Escape ends it where it is, as letting
//! go does. With contact sets on, a frame checks at most [`FRAME_CHECKS`] positions for contact:
//! where the pointer is further ahead, the part goes part of the way and trails it, and the next
//! frames, run at once with the pointer still, go on until it catches up. Letting go leaves it
//! where the last frame put it.
//! A part a shown exploded view moves apart still drags where it is drawn: the grabbed point is
//! taken with the shown placement, and the reach asks for the pointer's point less the shift the
//! view adds (#25873).
//!
//! A part that can only turn about a point (a ball joint to a part fixed in place) turns like a
//! trackball instead (#13262): each frame asks for the smallest turn about the pivot that moves
//! the grabbed point along with the pointer, the part's axis turned with it, measured on a sphere
//! at least the part's size. The point alone leaves the part free to spin about the line through
//! the pivot and the point, and a grab near the pivot would turn it far for a small move.

use cad_geom::det::DetMath;
use cad_geom::sight_line::Sight;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cad_values::Vec3;
use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::doc::joints::JointKind;
use solidcraft_engine::doc::{Document, Mat, ModelState, apply_point, apply_vector, joints, mat_inverse, mat_mul};
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::schema::joints::ExpressionStop;
use solidcraft_engine::{ComputedCommands, DragPreview};

use crate::SolveApp;
use crate::viewport::Proj;

/// A drag under way.
#[derive(Debug)]
pub struct Drag {
    occurrence: u64,
    /// The placement grabbed, when the occurrence is inside a linked subassembly: the
    /// occurrences from the top of the assembly down to it. Empty for any other occurrence.
    path: Vec<u64>,
    /// The placement path shown for the dragged occurrence (including when dragging a non-first
    /// copy of an ordinary sub-assembly, whose reach solves in the first copy's frame).
    shown_path: Vec<u64>,
    /// The point grabbed, in the occurrence's own coordinates.
    local: Vec3,
    /// The plane the pointer moves the point in: through where it was grabbed, facing the view.
    origin: Vec3,
    normal: Vec3,
    /// The pivot it turns about, when it only turns about one (and the preference is on).
    pivot: Option<Pivot>,
    /// Where the pointer was in the plane last frame.
    pointer: Vec3,
    /// For a part turning about its pivot, the turn the last frame reached for and stopped short
    /// of on its contact checks ([`FRAME_CHECKS`]): the next frames reach for it, and the pointer's
    /// moves turn on from it.
    ahead: Option<Aim>,
    /// How its frames reach the design.
    frames: Frames,
    /// Which joints of its chain move (the Navigation Bar's Drag, as the drag began).
    scope: joints::ReachScope,
    /// The only joints it moves: those inside the active component, with Drag set to Active
    /// component's parts. `None`: whichever `scope` names.
    joints: Option<BTreeSet<u64>>,
    /// The status line has said which expression keeps a joint of it where it is: once a drag.
    told: bool,
}

/// How a drag's frames reach the design.
#[derive(Debug)]
enum Frames {
    /// Each frame is solved on the drag's own copy of the design and shown; the release applies
    /// the last one (#6325).
    Shown(Box<Shown>),
    /// With contact sets on: each frame runs `joint.reach` on the drag's own copy of the design,
    /// which checks contact, and is shown; the release takes the copy's design.
    Checked(Box<Checked>),
    /// Each frame runs `joint.reach` on the design, as before #6325 ([`on_the_design`]).
    /// `step`: the drag's undo step, once the first frame that moved put it on top of the history,
    /// as the history's length then and the design the step goes back to. Each later frame takes
    /// the step off and puts it back, so while it is the drag's it stays on top: when it no longer
    /// is (an undo took it back), the drag ends. The length tells it from an earlier step that goes
    /// back to the same design: hiding or showing something leaves the design as it was.
    /// `behind`: the last frame moved the part but ran out of its contact checks short of the
    /// pointer ([`FRAME_CHECKS`]), or of the intersections or work its drive may make: the next frame
    /// goes on without waiting for the pointer.
    Applied { step: Option<(usize, Arc<Document>)>, behind: bool },
}

/// A drag whose frames are shown before the release applies the last.
#[derive(Clone, Debug)]
struct Shown {
    /// The design the drag began on. A change to it from elsewhere (undo pressed mid-drag) ends
    /// the drag without applying it.
    design: Arc<Document>,
    /// Public provenance of the solve baseline, frozen for this gesture.
    document_id: String,
    revision: u64,
    /// The world shown when the drag began and the moves not captured then: the viewport draws
    /// the drag's frames from it, the moving parts moved on the GPU
    /// (`viewport_joint_motions.rs`).
    world: Arc<ModelState>,
    pending: BTreeMap<u64, Mat>,
    /// The design with the joint values and placements the last frame reached: where the next
    /// frame starts from, and what the view shows.
    pose: Document,
    /// The last frame's start (every joint's values) and what it reached for. The release asks
    /// for the pose that frame showed instead (`end`).
    last: Option<(BTreeMap<u64, Vec<f64>>, Aim)>,
    /// What one frame's reach hands to the next (`joints::reach_frame`).
    carry: joints::FrameCarry,
    /// Keep membership through a failed frame and a return to the starting pose.
    reported: BTreeSet<u64>,
    observed: Option<crate::preview::JointPose>,
    error: Option<String>,
}

/// A drag with contact sets on whose frames run `joint.reach` on a copy of the design and are
/// shown, as [`Shown`] frames are.
struct Checked {
    /// The design the drag began on, its provenance, and the world and moves not captured shown
    /// then, as in [`Shown`].
    design: Arc<Document>,
    document_id: String,
    revision: u64,
    world: Arc<ModelState>,
    pending: BTreeMap<u64, Mat>,
    /// The frames so far, run on a copy of the session as it was when the drag began: their
    /// design is where the next frame starts from and what the view shows, and the release
    /// accepts it as one undo step.
    frames: ComputedCommands,
    /// The last frame moved the part and stopped short of the pointer on its contact checks
    /// ([`FRAME_CHECKS`]) or on the intersections or work its drive may make: the next frame goes
    /// on without waiting for the pointer.
    behind: bool,
    reported: BTreeSet<u64>,
    observed: Option<crate::preview::JointPose>,
    error: Option<String>,
}

impl std::fmt::Debug for Checked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Checked").field("revision", &self.revision).field("behind", &self.behind).field("error", &self.error).finish_non_exhaustive()
    }
}

/// What a frame reaches for: where the grabbed point goes (world) and, for a part turning about
/// a pivot, the unit direction (world) its own Z axis then points.
#[derive(Clone, Copy, Debug)]
struct Aim {
    to: Vec3,
    z: Option<Vec3>,
    /// The way the view looks through the pointer (world): the part follows the pointer on the
    /// screen, however far it goes along this (#31869). `None` for a part turning about a pivot,
    /// and for the release, which asks for the very point the last frame showed.
    along: Option<Sight>,
}

/// The point a part turns about, in the world, and the least radius a pointer's move turns it
/// on: the distance from the pivot to the far side of the part's box.
#[derive(Clone, Copy, Debug)]
struct Pivot {
    at: Vec3,
    radius: f64,
}

/// The pivot of a part held by a ball joint to a part fixed in place: nothing else can move that
/// point of it, so it only turns about it.
fn pivot(app: &SolveApp, occurrence: u64, fixed: &[u64]) -> Option<Pivot> {
    let s = &app.session;
    let st = s.model.state();
    let own = s.doc.assembly.joints.iter().filter(|j| !j.suppressed && j.kind == JointKind::Ball).find_map(|j| {
        let (own, other) = if j.a.occurrence == occurrence { (&j.a, &j.b) } else { (&j.b, &j.a) };
        (own.occurrence == occurrence && fixed.contains(&other.occurrence)).then_some(own)
    })?;
    let at = apply_point(&s.doc.origin_world(&st, own).ok()?, Vec3::ZERO);
    let world = joints::occurrence_world(&s.doc, occurrence);
    let comp = s.doc.occurrences.iter().find(|o| o.id == occurrence).map(|o| o.component)?;
    let bounds = st.bodies.iter().filter(|b| s.doc.model_body_component(b) == comp).fold(Aabb3::EMPTY, |bb, b| bb.union(&b.mesh().bounds()));
    let (lo, hi) = (bounds.min, bounds.max);
    let radius = [lo.x, hi.x]
        .into_iter()
        .flat_map(|x| [lo.y, hi.y].into_iter().flat_map(move |y| [lo.z, hi.z].into_iter().map(move |z| Vec3::new(x, y, z))))
        .map(|c| apply_point(&world, c).dist(at))
        .filter(|d| d.is_finite())
        .fold(0.0, f64::max);
    at.is_finite().then_some(Pivot { at, radius })
}

/// `v` turned by `angle` (radians) about the unit axis `k`.
fn turned(v: Vec3, k: Vec3, angle: f64) -> Vec3 {
    let (sin, cos) = angle.det_sin_cos();
    v * cos + k.cross(v) * sin + k * (k.dot(v) * (1.0 - cos))
}

#[cfg(test)]
thread_local! {
    /// Whether drags with contact sets on run their frames on the design, rather than on a copy of
    /// it, on this test's thread: off unless a test turns it on, to compare the two ways.
    pub(crate) static ON_THE_DESIGN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether a drag's frames run on the design, as every drag's did before #6325, rather than
/// being shown and applied on release:
/// - in tests only, with contact sets on, which stop a drag where parts touch, when the test's
///   thread asks for it (`ON_THE_DESIGN`); otherwise such a drag runs the command on a copy of the
///   design ([`Checked`]);
/// - while moves are shown but not captured (a free move, an exploded view that leaves the part
///   where it is): shown frames would solve from the design's placements, not the ones shown;
/// - in a design with more joints that can move than the release's `from` takes, which could not
///   say where the last frame started. `from` lists only joints whose values the drag changed, so
///   rigid joints, which have none, never count: an imported assembly holds its parts with
///   thousands of them, and running its frames on the design redrew all of it at each one;
/// - with the assembly's Move handles open, or a component active in its place in the assembly:
///   the handles, and the sketches of the active component, are placed from the design.
fn on_the_design(app: &SolveApp) -> bool {
    let s = &app.session;
    #[cfg(test)]
    if s.doc.assembly.contact_enabled && ON_THE_DESIGN.with(std::cell::Cell::get) {
        return true;
    }
    cannot_be_shown(app) || app.viewport.joint_handles.is_some() || (s.active_component != 0 && s.active_occurrence_path.is_some())
}

/// Whether a drag's frames cannot be shown at all, only run: the others are run for what they show meanwhile, and are
/// shown where running them would build a weld's bead first ([`crate::weld_drag`]).
fn cannot_be_shown(app: &SolveApp) -> bool {
    let s = &app.session;
    !s.pending_moves.is_empty()
        || s.doc.assembly.joints.iter().filter(|j| !j.kind.dofs().is_empty()).count() > solidcraft_engine::cmd::MAX_REACH_JOINTS
}

/// Begin a drag on the part under `p` when joints place it and leave it free to move (it is
/// neither grounded nor fixed to what is). True when the press is on such a part. This works in and
/// out of Assemble mode: only loose moves (`occurrence_drag`) wait for the mode (#28099), and a
/// part its joints hold moves only as far as they allow, so it never leaves its place by accident.
pub fn start(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    // Drag set to Nothing (the Navigation Bar): the press is left to the selection box.
    if !crate::drag_scope::moves_parts(app) {
        return false;
    }
    let Some((body, at)) = crate::occurrence_drag::grabbed_face(app, proj, p) else { return false };
    let s = &app.session;
    let Some(mut path) = crate::dialogs_assembly::placement_of_body(s, &body) else { return false };
    // Drag set to Active component's parts: the joints of the placement directly inside the
    // active one move it, not those further in; a part outside the active component stays, and so
    // does the active component itself (`bound`).
    let mut bound = None;
    if crate::drag_scope::follows_active(app) {
        let Some(within) = crate::occurrence_drag::within_active(app, &path) else { return false };
        // A grounded part does not drag the group around it, as with the other choices. What a
        // linked design grounds inside itself is that design's own.
        let grounded = |o: &u64| s.doc.occurrences.iter().any(|x| x.id == *o && x.grounded) && s.doc.link_keeping_occurrence(*o).is_none();
        if path.get(within.len()..).unwrap_or_default().iter().any(grounded) {
            return false;
        }
        bound = crate::drag_scope::active_bound(app);
        path = within;
    }
    let Some(&occurrence) = path.last().filter(|o| **o != 0) else { return false };
    // A part inside a linked subassembly has no joint of its own: the joints its subassembly's
    // occurrence has move it, the copy grabbed and no other. It is asked for by its placement.
    if s.doc.link_keeping_occurrence(occurrence).is_some() {
        let st = s.model.state();
        if joints::motion_axes(&s.doc, &st, occurrence, &path).is_empty() {
            return false;
        }
        if crate::weld_drag::begin(app, "joint.reach", false) == crate::weld_drag::Begin::Refused {
            return true;
        }
        // The point grabbed with the placement shown, moves not captured included, so a part an
        // exploded view shows apart is taken where it is drawn (#25873).
        let placed = app.session.placed_document();
        let Some(local) = placed.path_placement(&path).and_then(|(_, world)| mat_inverse(&world)).map(|inv| apply_point(&inv, at)) else {
            return false;
        };
        // The joints of a linked subassembly's copies are not the design's, so the active
        // component is kept by the scope: the part's own subassembly is inside it.
        let scope = if bound.is_some() { joints::ReachScope::Subassembly } else { crate::drag_scope::reach_scope(app) };
        let probe = joints::Reach { occurrence, path: path.clone(), point: local, to: at, axis: None, joints: None, scope, along: None };
        if bound.is_some() && !can_reach(app, &probe) {
            return false;
        }
        let normal = proj.ray(p).1;
        // The face under the pointer is not lit from here on (#5137): gone now rather than when
        // the frame gets to it, so the drag's first frame is already drawn by moving the part.
        app.viewport.hover = None;
        app.viewport.joint_drag = Some(Drag {
            occurrence,
            shown_path: path.clone(),
            path,
            local,
            origin: at,
            normal,
            pivot: None,
            pointer: at,
            ahead: None,
            frames: Frames::Applied { step: None, behind: false },
            scope,
            joints: None,
            told: false,
        });
        return true;
    }
    // The part clicked, or else the nearest sub-assembly it sits in that joints leave free to move
    // (#28787): a sub-assembly on a slider joint whose parts are held by a rigid group has no part
    // with a joint of its own, so dragging any of its parts drags the sub-assembly. An explicitly
    // grounded occurrence or a zero-DOF jointed occurrence along the path stops the search so a
    // fixed child cannot drag a movable ancestor.
    let jointed = |o: u64| s.doc.assembly.joints.iter().any(|j| !j.suppressed && (j.a.occurrence == o || j.b.occurrence == o));
    if !path.iter().any(|o| *o != 0 && jointed(*o)) {
        return false;
    }
    let sol = joints::solve(&s.doc, &s.model.state());
    let mut chosen = None;
    let floor = bound.as_ref().map_or(0, |b| b.depth);
    for (i, &o) in path.iter().enumerate().skip(floor).rev() {
        if o == 0 {
            continue;
        }
        if s.doc.occurrences.iter().any(|occ| occ.id == o && occ.grounded) {
            return false;
        }
        if jointed(o) {
            if sol.world.contains_key(&o) && sol.dof.get(&o).is_some_and(|d| *d > 0) {
                chosen = Some((i, o));
                break;
            }
            return false;
        }
    }
    let Some((chosen_idx, occurrence)) = chosen else {
        return false;
    };
    // Drag set to Subassembly: a part with no joint of its own moves only with the subassembly
    // around it, and every joint that would move that is outside the part's subassembly. Nothing
    // moves; the status line says why, and the press draws no selection box.
    if chosen_idx + 1 < path.len() && crate::drag_scope::reach_scope(app) == joints::ReachScope::Subassembly {
        let picked = path.last().and_then(|o| s.doc.occurrences.iter().find(|x| x.id == *o)).map(|o| o.name.clone()).unwrap_or_default();
        let text = tr!(app, "ui.drag_scope_subassembly_stays", name = &picked);
        app.set_localized_status(text, false);
        app.viewport.refused_press = true;
        return true;
    }
    let can_show = !cannot_be_shown(app) && crate::weld_drag::joints_only(app);
    let begin = crate::weld_drag::begin(app, "joint.reach", can_show);
    if begin == crate::weld_drag::Begin::Refused {
        return true;
    }
    // (dropped before and still waiting: the drag goes on from there)
    let dropped = crate::weld_drag::pose(app);
    let s = &app.session;
    let shown_path = path.get(..=chosen_idx).map(<[u64]>::to_vec).unwrap_or_default();
    // The point grabbed with the placement shown, moves not captured included, so a part an
    // exploded view shows apart or a non-first copy of an ordinary sub-assembly is taken where it
    // is drawn (#25873).
    let placed = dropped.as_ref().map_or_else(|| app.session.placed_document(), std::borrow::Cow::Borrowed);
    let Some(local) = mat_inverse(&world_of(&placed, occurrence, &shown_path)).map(|inv| apply_point(&inv, at)) else { return false };
    let pointer = match shown_to_solve(dropped.as_ref().unwrap_or(&*s.doc), occurrence, &[], &shown_path) {
        Some(to_solve) => apply_point(&to_solve, at),
        None => at,
    };
    let scope = crate::drag_scope::reach_scope(app);
    let bound = bound.map(|b| b.joints);
    // Where no joint inside the active component moves the part, no drag begins: the status line
    // says what holds it (`occurrence_drag::refuse`).
    let probe = joints::Reach { occurrence, path: Vec::new(), point: local, to: pointer, axis: None, joints: bound.clone(), scope, along: None };
    if bound.is_some() && !can_reach(app, &probe) {
        return false;
    }
    let normal = proj.ray(p).1;
    let pivot = if app.preferences.joint_drag_trackball { pivot(app, occurrence, &sol.fixed) } else { None };
    let revision = app.session.design_revision();
    let s = &app.session;
    let frames = if on_the_design(app) && begin != crate::weld_drag::Begin::Shown {
        Frames::Applied { step: None, behind: false }
    } else if s.doc.assembly.contact_enabled {
        // The frames run on a copy of the session as it is now; should it take no commands, on
        // the design, as before.
        match s.scratch().compute_commands(&[], None) {
            Ok(frames) => Frames::Checked(Box::new(Checked {
                design: s.doc.clone(),
                document_id: s.document_id.clone(),
                revision,
                world: crate::open_meshing::session_world(s),
                pending: s.pending_moves.clone(),
                frames,
                behind: false,
                reported: BTreeSet::new(),
                observed: None,
                error: None,
            })),
            Err(_) => Frames::Applied { step: None, behind: false },
        }
    } else {
        Frames::Shown(Box::new(Shown {
            design: s.doc.clone(),
            document_id: s.document_id.clone(),
            revision,
            world: crate::weld_drag::world(app).unwrap_or_else(|| crate::open_meshing::session_world(s)),
            pending: s.pending_moves.clone(),
            pose: dropped.unwrap_or_else(|| (*s.doc).clone()),
            last: None,
            carry: joints::FrameCarry::default(),
            reported: BTreeSet::new(),
            observed: None,
            error: None,
        }))
    };
    // The face under the pointer is not lit from here on (#5137): gone now rather than when the
    // frame gets to it, so the drag's first frame is already drawn by moving the bodies.
    app.viewport.hover = None;
    app.viewport.joint_drag = Some(Drag {
        occurrence,
        path: Vec::new(),
        shown_path,
        local,
        origin: at,
        normal,
        pivot,
        pointer,
        ahead: None,
        frames,
        scope,
        joints: bound,
        told: false,
    });
    true
}

/// Whether any joint `reach` may move moves its part.
fn can_reach(app: &SolveApp, reach: &joints::Reach) -> bool {
    joints::reach_frame(&app.session.doc, &app.session.model.state(), reach, &mut joints::FrameCarry::default()).is_ok()
}

/// Whether a part is being dragged along its joints.
pub fn active(app: &SolveApp) -> bool {
    app.viewport.joint_drag.is_some()
}

/// The completed CPU pose of the active scratch drag, only for its original public baseline.
/// Applied drags already edit the design; they have no scratch pose to report.
pub(crate) fn pose_snapshot(app: &SolveApp, revision: u64) -> Option<(Option<&crate::preview::JointPose>, Option<&str>)> {
    let (design, document_id, began, observed, error) = match &app.viewport.joint_drag.as_ref()?.frames {
        Frames::Shown(sh) => (&sh.design, &sh.document_id, sh.revision, &sh.observed, &sh.error),
        Frames::Checked(ch) => (&ch.design, &ch.document_id, ch.revision, &ch.observed, &ch.error),
        Frames::Applied { .. } => return None,
    };
    if *document_id != app.session.document_id
        || began != revision
        || !Arc::ptr_eq(design, &app.session.doc)
        || !app.session.drag_preview.as_ref().is_some_and(|preview| Arc::ptr_eq(&preview.design, design))
    {
        return None;
    }
    Some((observed.as_ref(), error.as_deref()))
}

/// The design, world and uncaptured moves the drag under way began on, when its frames are shown
/// rather than run on the design.
pub(crate) fn began_on(app: &SolveApp) -> Option<(&Arc<Document>, &Arc<ModelState>, &BTreeMap<u64, Mat>)> {
    shown_base(&app.viewport.joint_drag.as_ref()?.frames)
}

/// Every joint's values in `doc`.
fn values(doc: &Document) -> BTreeMap<u64, Vec<f64>> {
    doc.assembly.joints.iter().map(|j| (j.id, j.values.clone())).collect()
}

/// The occurrences `pose` places otherwise than `design`, and where (in their parents).
fn moves(design: &Document, pose: &Document) -> BTreeMap<u64, Mat> {
    let mine: BTreeMap<u64, &Mat> = design.occurrences.iter().map(|o| (o.id, &o.transform)).collect();
    pose.occurrences.iter().filter(|o| mine.get(&o.id).is_some_and(|m| **m != o.transform)).map(|o| (o.id, o.transform)).collect()
}

/// What a frame reaches for with the pointer at `target` in the drag's plane, the part placed by
/// `world` now: the point under the pointer, or, for a part that only turns about a pivot, the
/// pointer's move across the line from the pivot as a turn on a sphere about it, on from the turn
/// the last frame stopped short of ([`Drag::ahead`]) if it did. `None` when the pointer's move
/// turns nothing and no turn is left to reach.
fn aim(d: &Drag, world: &Mat, target: Vec3, along: Option<Sight>) -> Option<Aim> {
    let Some(pv) = d.pivot else { return Some(Aim { to: target, z: None, along }) };
    let (grabbed, axis) = match d.ahead {
        Some(Aim { to, z: Some(z), .. }) => (to, z),
        _ => (apply_point(world, d.local), apply_vector(world, Vec3::Z)),
    };
    let turn = || {
        let arm = grabbed - pv.at;
        let out = arm.normalized()?;
        let moved = target - d.pointer;
        let across = moved - out * moved.dot(out);
        let angle = across.len() / arm.len().max(pv.radius);
        let k = out.cross(across).normalized().filter(|_| angle.is_finite() && angle > 0.0)?;
        let z = turned(axis, k, angle).normalized()?;
        Some(Aim { to: pv.at + turned(arm, k, angle), z: Some(z), along: None })
    };
    turn().or(d.ahead)
}

/// The most positions a frame of a drag with contact sets on checks for contact (`joint.reach`'s
/// `frame_checks`): what keeps a frame short where the pointer is far ahead of the part. A reach
/// seldom needs as many, so most frames end where they would without it; it bounds the frame of a
/// move that needs hundreds.
pub(crate) const FRAME_CHECKS: usize = 32;

#[cfg(test)]
thread_local! {
    /// [`FRAME_CHECKS`] for this test's thread, unless a test sets fewer.
    static CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(FRAME_CHECKS) };
}

/// [`FRAME_CHECKS`], or what a test set.
fn frame_checks() -> usize {
    #[cfg(test)]
    let checks = CHECKS.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let checks = FRAME_CHECKS;
    checks
}

/// `joint.reach`'s parameters for a frame of a drag: the occurrence's point now at `at` (world)
/// goes where `aim` says. `path` names the copy of it, when it is inside a linked subassembly.
/// `scope`, and the joints it moves if not all of those.
fn reach_params(occurrence: u64, path: &[u64], at: Vec3, aim: Aim, (scope, only): (joints::ReachScope, Option<&BTreeSet<u64>>)) -> Value {
    let mut params =
        json!({"occurrence": occurrence, "at": [at.x, at.y, at.z], "point": [aim.to.x, aim.to.y, aim.to.z], "quiet": true, "continuous": true});
    if scope != joints::ReachScope::Chain {
        params["scope"] = json!(crate::drag_scope::reach_scope_name(scope));
    }
    if let Some(only) = only {
        params["joints"] = json!(only);
    }
    if !path.is_empty() {
        params["path"] = json!(path);
    }
    if let Some(z) = aim.z {
        params["z"] = json!([z.x, z.y, z.z]);
    }
    if let Some(v) = aim.along {
        params["along"] = json!([v.dir.x, v.dir.y, v.dir.z]);
        if let Some(eye) = v.eye {
            params["eye_distance"] = json!(eye);
            params["view_axis"] = json!([v.axis.x, v.axis.y, v.axis.z]);
        }
    }
    params
}

/// Where the drag's occurrence is shown in `doc`: its placement, when it is inside a linked
/// subassembly, or the occurrence's own transform.
fn world_of(doc: &Document, occurrence: u64, path: &[u64]) -> Mat {
    if path.is_empty() {
        joints::occurrence_world(doc, occurrence)
    } else {
        doc.path_placement(path).map_or_else(|| joints::occurrence_world(doc, occurrence), |(_, world)| world)
    }
}

/// Rigid transform from the grabbed placement's world frame (`shown_path`) into the solver's
/// world frame (`solve_path`) when dragging a non-first copy of an ordinary sub-assembly.
fn shown_to_solve(doc: &Document, occurrence: u64, solve_path: &[u64], shown_path: &[u64]) -> Option<Mat> {
    if solve_path == shown_path {
        return None;
    }
    let solve = world_of(doc, occurrence, solve_path);
    let shown = world_of(doc, occurrence, shown_path);
    if solve == shown {
        return None;
    }
    mat_inverse(&shown).map(|inv| mat_mul(&solve, &inv))
}

/// Reach for the point under `p`: solved on the drag's copy of the design and shown, or, with
/// contact sets on or moves shown but not captured, run on the design.
pub fn to(app: &mut SolveApp, proj: &Proj, p: Pos2) {
    let Some(mut d) = app.viewport.joint_drag.take() else { return };
    // Shown frames stand for the design the drag began on: changed from elsewhere, the drag ends.
    if let Some((design, ..)) = shown_base(&d.frames)
        && !Arc::ptr_eq(design, &app.session.doc)
    {
        app.session.drag_preview = None;
        return;
    }
    // Frames run on the design keep the drag's one undo step on top of the history. Once it is no
    // longer on top (an undo took it back), the drag ends where the design is: its next frame
    // would take the step on top, an earlier edit's, for its own and fold the drag into it.
    if let Frames::Applied { step: Some((len, doc)), .. } = &d.frames
        && !(app.session.undo.len() == *len && app.session.undo.last().is_some_and(|s| Arc::ptr_eq(&s.doc, doc)))
    {
        return;
    }
    let (o, dir) = proj.ray(p);
    let facing = dir.dot(d.normal);
    let target = o + dir * ((d.origin - o).dot(d.normal) / facing);
    if facing.abs() >= 1e-9 && target.is_finite() {
        let frame_doc: &Document = match &d.frames {
            Frames::Shown(sh) => &sh.pose,
            Frames::Checked(ch) => ch.frames.computed_doc(),
            Frames::Applied { .. } => &app.session.doc,
        };
        let world = world_of(frame_doc, d.occurrence, &d.path);
        // A part shown apart by a move not captured is dragged where it is drawn: the reach asks
        // for the pointer's point less the shift between the design's placement and the shown one
        // (#25873). A part that only turns about a pivot aims in the design's own space already,
        // its pointer's move a difference the shift leaves alone.
        let (mut reach, mut along) = (target, Sight::from_eye(o, dir, -proj.cam.back(), target, proj.cam.fov > 0.0));
        if d.pivot.is_none() && matches!(d.frames, Frames::Applied { .. }) && !app.session.pending_moves.is_empty() {
            let shown = world_of(&app.session.placed_document(), d.occurrence, &d.shown_path);
            let design_shown = world_of(frame_doc, d.occurrence, &d.shown_path);
            reach -= apply_point(&shown, d.local) - apply_point(&design_shown, d.local);
        }
        if let Some(to_solve) = shown_to_solve(frame_doc, d.occurrence, &d.path, &d.shown_path) {
            reach = apply_point(&to_solve, reach);
            along = along.and_then(|v| v.turned(|u| apply_vector(&to_solve, u)));
        }
        let aimed = aim(&d, &world, reach, along);
        if d.pivot.is_some() {
            d.pointer = reach;
        }
        if let Some(aimed) = aimed {
            let mut kept = Vec::new();
            if let Frames::Shown(sh) = &mut d.frames {
                kept = show(app, d.occurrence, &d.path, d.local, (d.scope, d.joints.as_ref()), sh, aimed);
            } else if let Frames::Checked(ch) = &mut d.frames {
                let mut params = reach_params(d.occurrence, &d.path, apply_point(&world, d.local), aimed, (d.scope, d.joints.as_ref()));
                params["frame_checks"] = json!(frame_checks());
                (ch.behind, kept) = check(app, ch, &params);
                // A turn about the pivot stopped short on its checks: the next frames reach for the
                // rest of it, with the pointer still too.
                d.ahead = (ch.behind && d.pivot.is_some()).then_some(aimed);
            } else if let Frames::Applied { step, behind } = &mut d.frames {
                let mut params = reach_params(d.occurrence, &d.path, apply_point(&world, d.local), aimed, (d.scope, d.joints.as_ref()));
                if app.session.doc.assembly.contact_enabled {
                    params["frame_checks"] = json!(frame_checks());
                }
                let (pushed, short);
                (pushed, short, kept) = apply(app, params, step.is_some());
                *behind = short;
                // The step the first frame that moved put on top; later frames put that one back.
                let undo = &app.session.undo;
                *step = if pushed { step.take().or_else(|| undo.last().map(|s| (undo.len(), s.doc.clone()))) } else { None };
                // A turn about the pivot stopped short on its checks: the next frames reach for the
                // rest of it, with the pointer still too.
                d.ahead = (*behind && d.pivot.is_some()).then_some(aimed);
            }
            if let Some(stop) = kept.first().filter(|_| !d.told) {
                d.told = true;
                let text = tr!(app, "ui.joint_drag_kept_by_expression", joint = &stop.joint, expression = &stop.expression);
                app.set_localized_status(text, false);
            }
        } else if let Frames::Applied { behind, .. } = &mut d.frames {
            // No frame runs, so none is left to go on with.
            *behind = false;
        } else if let Frames::Checked(ch) = &mut d.frames {
            ch.behind = false;
        }
    } else {
        // A view edge-on to the drag's plane runs no frame either: none is left to go on with
        // until the pointer can aim at the plane again.
        match &mut d.frames {
            Frames::Applied { behind, .. } => *behind = false,
            Frames::Checked(ch) => ch.behind = false,
            Frames::Shown(_) => {}
        }
    }
    app.viewport.joint_drag = Some(d);
}

/// The design a drag whose frames are shown began on, its world and its moves not captured.
fn shown_base(frames: &Frames) -> Option<(&Arc<Document>, &Arc<ModelState>, &BTreeMap<u64, Mat>)> {
    match frames {
        Frames::Shown(sh) => Some((&sh.design, &sh.world, &sh.pending)),
        Frames::Checked(ch) => Some((&ch.design, &ch.world, &ch.pending)),
        Frames::Applied { .. } => None,
    }
}

/// Run one frame of a drag with contact sets on, `joint.reach` with `params`, on the drag's copy
/// of the design and show it. Returns whether the frame moved the part and stopped short, so that
/// the next goes on from there, and the values expressions kept it from moving ([`apply`]).
fn check(app: &mut SolveApp, ch: &mut Checked, params: &Value) -> (bool, Vec<ExpressionStop>) {
    let before = ch.frames.computed_doc().clone();
    let reply = ch.frames.execute_step("joint.reach", params).map_err(|e| e.to_string());
    let after = ch.frames.computed_doc().clone();
    let moved = reply.is_ok() && !Arc::ptr_eq(&before, &after);
    let behind = moved && reply.as_ref().is_ok_and(|r| r["moved"] == true && stopped_short(r));
    let kept = reply.as_ref().map(kept_in).unwrap_or_default();
    app.session.drag_preview = Some(DragPreview { design: ch.design.clone(), moves: moves(&ch.design, &after) });
    ch.observed = None;
    ch.error = None;
    // As for a shown frame: a pose of newer inputs is not this one.
    if ch.document_id != app.session.document_id || ch.revision != app.session.design_revision() {
        return (behind, kept);
    }
    match reply {
        Ok(_) => {
            let joints = solidcraft_engine::cmd::posed_joints(&ch.design, &after, ch.reported.iter().copied());
            ch.reported.extend(joints.iter().map(|joint| joint.joint));
            ch.observed = app.preview.completed_joint_pose(Some("joint.reach"), joints);
        }
        Err(error) => ch.error = Some(error),
    }
    (behind, kept)
}

/// The values a `joint.reach` reply says expressions kept from moving.
fn kept_in(reply: &Value) -> Vec<ExpressionStop> {
    reply.get("stopped_by_expression").and_then(|kept| serde_json::from_value(kept.clone()).ok()).unwrap_or_default()
}

/// Solve one frame on the drag's copy of the design and show it. Returns the values it would have
/// moved that expressions set.
fn show(
    app: &mut SolveApp,
    occurrence: u64,
    path: &[u64],
    local: Vec3,
    (scope, only): (joints::ReachScope, Option<&BTreeSet<u64>>),
    sh: &mut Shown,
    aim: Aim,
) -> Vec<ExpressionStop> {
    let start = values(&sh.pose);
    let reach = joints::Reach {
        occurrence,
        path: path.to_vec(),
        point: local,
        to: aim.to,
        axis: aim.z.map(|z| (Vec3::Z, z)),
        joints: only.cloned(),
        scope,
        along: aim.along,
    };
    // A reach that can't move (a limit, a loop) leaves the pose where it was.
    let reached = solidcraft_engine::cmd::reach_preview(&mut sh.pose, &app.session.model.state(), &reach, &mut sh.carry);
    let kept = reached.as_ref().map(|r| solidcraft_engine::cmd::kept_by_expressions(&sh.pose, r)).unwrap_or_default();
    sh.last = Some((start, aim));
    app.session.drag_preview = Some(DragPreview { design: sh.design.clone(), moves: moves(&sh.design, &sh.pose) });
    sh.observed = None;
    sh.error = None;
    // Visibility and uncaptured moves can change the public baseline without replacing doc.
    // Never relabel a continuing drag's old solve as a pose of those newer inputs.
    if sh.document_id != app.session.document_id || sh.revision != app.session.design_revision() {
        return kept;
    }
    match reached {
        Ok(reached) => {
            sh.reported.extend(reached.values.keys().copied());
            let joints = solidcraft_engine::cmd::posed_joints(&sh.design, &sh.pose, sh.reported.iter().copied());
            sh.reported.extend(joints.iter().map(|joint| joint.joint));
            sh.observed = app.preview.completed_joint_pose(Some("joint.reach"), joints);
        }
        // A failed reach can still replace placements. Its old report is not that shown pose.
        Err(error) => sh.error = Some(error),
    }
    kept
}

/// Run one frame on the design: `joint.reach` with `params`. One undo step for the whole drag:
/// the first frame's, kept on top while the others run (not truncated by depth, which a full
/// history would make lose its oldest steps frame by frame). `pushed`: that step is on top
/// already; returns whether it is now, and whether the frame moved the part and stopped short on
/// its `frame_checks` or on the intersections or work one drive may make ([`stopped_short`]), so
/// that the next goes on from there; and the values expressions kept it from moving.
fn apply(app: &mut SolveApp, params: Value, pushed: bool) -> (bool, bool, Vec<ExpressionStop>) {
    let own = if pushed { app.session.undo.pop() } else { None };
    // A frame that changes the design adds an undo step (a full history drops its oldest for it,
    // so its length says nothing).
    let before = app.session.doc.clone();
    let reply = app.run_now("joint.reach", params);
    let moved = reply.is_ok() && !Arc::ptr_eq(&before, &app.session.doc);
    let behind = moved && reply.as_ref().is_ok_and(|r| r["moved"] == true && stopped_short(r));
    let pushed = match own {
        Some(step) => {
            if moved {
                app.session.undo.pop();
            }
            app.session.undo.push(step);
            true
        }
        None => moved,
    };
    let kept = reply.as_ref().map(kept_in).unwrap_or_default();
    (pushed, behind, kept)
}

/// Whether a frame's `joint.reach` reply stopped short on its contact checks, or on the
/// intersections or work one drive may make. A frame that moved nothing would do the same again.
/// One that ran out of intersections or work goes on only where its drive got past its start, at
/// least one of the positions it spaces evenly: each such frame takes the part that much nearer
/// where it is going.
fn stopped_short(reply: &Value) -> bool {
    let budget = &reply["stopped_by_budget"];
    budget["budget"] == solidcraft_engine::cmd::FRAME_BUDGET
        || ((budget["budget"] == "intersections" || budget["budget"] == "work") && budget["fraction"].as_f64().is_some_and(|f| f > 0.0))
}

/// Whether the drag's part trails the pointer: its last frame stopped short on its contact checks
/// ([`FRAME_CHECKS`]), intersections or work. The view then draws again at once, and that frame goes
/// on with the pointer where it is.
pub fn behind(app: &SolveApp) -> bool {
    app.viewport.joint_drag.as_ref().is_some_and(|d| match &d.frames {
        Frames::Applied { behind, .. } => *behind,
        Frames::Checked(ch) => ch.behind,
        Frames::Shown(_) => false,
    })
}

/// Let go: one `joint.reach` puts the design where the last frame showed it. It starts `from` the
/// joint values that frame showed and reaches for where that frame had the grabbed point (and the
/// part's axis), which it is at already: nothing is solved again. Doing the last frame's reach
/// again at the command's full effort ended elsewhere wherever the pointer was out of reach: on a
/// ball joint's cone it slid on along the edge, 10 degrees past what the view showed. A drag
/// with contact sets on takes the design its frames reached on its copy ([`accept`]); one whose
/// frames ran on the design has it there already.
pub fn end(app: &mut SolveApp) {
    let Some(d) = app.viewport.joint_drag.take() else { return };
    let shown_frame = app.session.drag_preview.take();
    let at = apply_point(&world_of(&app.session.doc, d.occurrence, &d.path), d.local);
    let sh = match d.frames {
        Frames::Shown(sh) if sh.last.is_some() && Arc::ptr_eq(&sh.design, &app.session.doc) => sh,
        frames => {
            app.viewport.joint_motions = None;
            if let Frames::Checked(ch) = frames {
                accept(app, *ch);
            }
            return;
        }
    };
    let Some((_, aim)) = sh.last else { return };
    let shown = world_of(&sh.pose, d.occurrence, &d.path);
    let there = Aim { to: apply_point(&shown, d.local), z: aim.z.and_then(|_| apply_vector(&shown, Vec3::Z).normalized()), along: None };
    let mut params = reach_params(d.occurrence, &d.path, at, there, (d.scope, d.joints.as_ref()));
    let from = solidcraft_engine::cmd::reach_from(&sh.design, &values(&sh.pose));
    if from.as_array().is_some_and(|f| !f.is_empty()) {
        params["from"] = from;
    }
    let began = (sh.design, sh.world, sh.pending);
    // (behind the beads: it starts from the design and says where every joint moved so far stood, so the reaches
    // dropped before are in it)
    if app.weld_ahead.dragging() {
        behind_beads(app, "joint.reach", params, &began.0, sh.pose);
        return;
    }
    app.session.drag_preview = shown_frame;
    release(app, "joint.reach", params, began);
}

/// The one command a drag's release applies, still computing off the window thread. The view
/// shows the drag's last frame until it lands, so the part does not go back and come again.
pub(crate) struct Released {
    /// Its operation ([`SolveApp::run_heavy_as`]).
    serial: u64,
    command: &'static str,
    params: Value,
    /// The design `params` takes hold of the part in ([`Released::regrab`]).
    grabbed_in: Arc<Document>,
    /// What the frame still shown is drawn over ([`began_on`]).
    design: Arc<Document>,
    world: Arc<ModelState>,
    pending: BTreeMap<u64, Mat>,
}

impl Released {
    /// Whether it computes as the operation `serial`.
    pub(crate) fn is(&self, serial: u64) -> bool {
        self.serial == serial
    }

    /// Take hold of the part where `doc`, the design as it now is, has it: `at` and `axis` are
    /// where the drag held it in the world, and a part moved meanwhile would be held elsewhere.
    fn regrab(&mut self, doc: &Arc<Document>) {
        if Arc::ptr_eq(&self.grabbed_in, doc) {
            return;
        }
        let before = std::mem::replace(&mut self.grabbed_in, doc.clone());
        let Some(occurrence) = self.params["occurrence"].as_u64() else { return };
        let path: Vec<u64> = self.params["path"].as_array().map(|path| path.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        let Some(back) = mat_inverse(&world_of(&before, occurrence, &path)) else { return };
        let moved = mat_mul(&world_of(doc, occurrence, &path), &back);
        for (key, to) in [("at", apply_point as fn(&Mat, Vec3) -> Vec3), ("axis", apply_vector)] {
            let Some(held) = self.params.get(key).and_then(crate::dialogs::vec3_of) else { continue };
            let v = to(&moved, held);
            self.params[key] = json!([v.x, v.y, v.z]);
        }
    }

    /// Run it on `session`, its design, without the window: for a design behind another tab, or
    /// as the app closes.
    pub(crate) fn run_on(mut self, session: &mut solidcraft_engine::Session) -> Result<(), String> {
        self.regrab(&session.doc);
        session.drag_preview.take_if(|p| Arc::ptr_eq(&p.design, &self.design));
        session.execute(self.command, &self.params).map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Apply the release of a drag whose last frame is still shown (`Session::drag_preview`), which
/// began on `began`: at once when it computes within the app's wait, else off the window thread.
pub(crate) fn release(app: &mut SolveApp, command: &'static str, params: Value, began: (Arc<Document>, Arc<ModelState>, BTreeMap<u64, Mat>)) {
    let frame = app.session.drag_preview.take();
    let motions = app.viewport.joint_motions.take();
    // Behind another command computing it would run on the design that one leaves, not the one
    // dragged: it runs now, and that one computes again.
    let result = if app.deferred.is_some() {
        app.run(command, params.clone())
    } else {
        let serial = crate::operations::serial();
        let result = app.run_heavy_as(command, params.clone(), serial);
        if app.heavy_waiting(serial) {
            app.session.drag_preview = frame;
            app.viewport.joint_motions = motions;
            let (design, world, pending) = began;
            let grabbed_in = app.session.doc.clone();
            app.released = Some(Released { serial, command, params, grabbed_in, design, world, pending });
            return;
        }
        result
    };
    landed(app, command, &params, &result);
}

/// The release of a drag whose frames were only shown because a weld's bead is still being built
/// ([`crate::weld_drag`]): its command waits in the queue, its parts shown where `pose` has them.
pub(crate) fn behind_beads(app: &mut SolveApp, command: &'static str, params: Value, design: &Arc<Document>, pose: Document) {
    if command == "joint.reach" {
        crate::weld_drag::take_back_all(app);
    }
    let result = app.run(command, params.clone());
    let moved = moves(design, &pose);
    crate::weld_drag::keep(app, &result, moved, Some(pose));
    landed(app, command, &params, &result);
}

/// A release's command ran, at once or once its evaluation was in.
fn landed(app: &mut SolveApp, command: &str, params: &Value, result: &Result<Value, String>) {
    if command == "joint.reach" {
        // The reach is `continuous` like the frames, which the journal skips: the release is the
        // drag's one command, so it is written down.
        crate::issue_report::ticket::record_released(app, command, params, result);
    }
    crate::joint_handles::driven(app, result);
}

/// The parameters to run the operation `serial` with on the design as it now is: `params`, but for
/// a release, which takes hold of its part again ([`Released::regrab`]).
pub(crate) fn params_now(app: &mut SolveApp, serial: u64, params: Value) -> Value {
    let SolveApp { session, released, .. } = app;
    let Some(r) = released.as_mut().filter(|r| r.is(serial)) else { return params };
    r.regrab(&session.doc);
    r.params.clone()
}

/// The outcome of the operation `serial`, run once its evaluation came in: a release computing as
/// it has landed, or was refused and its part goes back.
pub(crate) fn heavy_finished(app: &mut SolveApp, serial: u64, result: &Result<Value, String>) {
    if let Some(r) = app.released.take_if(|r| r.serial == serial) {
        landed(app, r.command, &r.params, result);
        if result.is_err() {
            drop_waiting_undo(app);
        }
    }
}

/// An Undo waiting to take back a release that was refused or cancelled has nothing to take back:
/// it would undo the edit before the drag.
fn drop_waiting_undo(app: &mut SolveApp) {
    if app.deferred_queue.first().is_some_and(|(id, _, _)| id == "edit.undo") {
        let (_, _, undo) = app.deferred_queue.remove(0);
        crate::operations::ended(app, &format!("history:{undo}"), crate::operations::Outcome::Cancelled);
    }
}

/// A release whose computation was dropped (Cancel on the Computing toast or in the operations
/// panel): its part goes back where it was.
pub(crate) fn forget_dropped(app: &mut SolveApp) {
    if let Some(r) = app.released.take() {
        let waiting = app.heavy_waiting(r.serial);
        app.released = Some(r);
        if !waiting {
            hide_released(app);
            app.released = None;
            drop_waiting_undo(app);
        }
    }
    follow_design(app);
}

/// The design changed while a release computes: the frame it keeps is shown over the design as it
/// now is, where the release computes again, so the part does not go back meanwhile.
fn follow_design(app: &mut SolveApp) {
    let SolveApp { session, released: Some(r), .. } = app else { return };
    if Arc::ptr_eq(&r.design, &session.doc) && r.pending == session.pending_moves {
        return;
    }
    // Out of the session meanwhile, whose world would have the frame's moves in it.
    let Some(mut shown) = session.drag_preview.take_if(|p| Arc::ptr_eq(&p.design, &r.design)) else { return };
    shown.design = session.doc.clone();
    shown.moves.retain(|id, _| session.doc.occurrences.iter().any(|o| o.id == *id));
    r.design = session.doc.clone();
    r.pending = session.pending_moves.clone();
    r.world = crate::open_meshing::session_world(session);
    session.drag_preview = Some(shown);
}

/// Stop showing the frame a release computing kept: its command is about to run, or never will.
pub(crate) fn hide_released(app: &mut SolveApp) {
    let Some(r) = &app.released else { return };
    if app.session.drag_preview.as_ref().is_some_and(|p| Arc::ptr_eq(&p.design, &r.design)) {
        app.session.drag_preview = None;
        app.viewport.joint_motions = None;
    }
}

/// Land the release still computing, if any, waiting for the rest of its evaluation: what comes
/// next (a save, another tab) takes the design as it is, and the part is where the view shows it.
/// During a file operation, which refuses commands, it stays computing and lands after. So do the
/// values changed on the model or in Change Parameters.
pub(crate) fn land(app: &mut SolveApp) {
    app.land_changes();
    if let Some(serial) = app.released.as_ref().map(|r| r.serial) {
        app.finish_heavy(serial);
    }
}

/// Land the release still computing for the design in `slot`, behind another tab: one let go in a
/// window of its own.
pub(crate) fn land_behind(slot: &mut crate::documents::DocSlot) -> Result<(), String> {
    slot.jobs.take_release().map_or(Ok(()), |r| r.run_on(&mut slot.session))
}

/// The design, world and uncaptured moves the frame a release computing still shows began on.
pub(crate) fn released_on(app: &SolveApp) -> Option<(&Arc<Document>, &Arc<ModelState>, &BTreeMap<u64, Mat>)> {
    let shown = app.session.drag_preview.as_ref()?;
    app.released.as_ref().filter(|r| Arc::ptr_eq(&r.design, &shown.design)).map(|r| (&r.design, &r.world, &r.pending))
}

/// While a release computes, a press on a part starts no other drag: it would
/// go from where the design still has the parts. The status line says to wait, and the press draws
/// no selection box.
pub(crate) fn refuse(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    if app.released.is_none() || crate::occurrence_drag::grabbed(app, proj, p).is_none() {
        return false;
    }
    app.set_status(crate::tr!(app, "ui.edit_in_place_wait").to_owned(), false);
    app.viewport.refused_press = true;
    true
}

/// Let go of a drag with contact sets on: the design its frames reached on the copy becomes the
/// design, in one undo step, as the command's own on the design would. A design changed from
/// elsewhere meanwhile (undo) keeps that change; a result that no longer fits the session (the
/// selection, the sketch, drawing or component being edited, or moves not captured changed under
/// it) is not taken, and the status line says so. One where only what is shown changed is taken,
/// and its undo step keeps what is shown now.
fn accept(app: &mut SolveApp, ch: Checked) {
    if !Arc::ptr_eq(&ch.design, &app.session.doc) || !ch.frames.changes_document() {
        return;
    }
    let revision = app.session.revision;
    let selected = app.session.selection.clone();
    match app.session.accept_commands(ch.frames) {
        Ok(replies) => {
            if let Some((id, reply)) = replies.into_iter().next() {
                let _ = app.after_command(&id, &Value::Null, revision, selected, Ok(reply));
            }
        }
        Err(error) => app.set_status(error.to_string(), true),
    }
}

/// Whether Escape cancels the drag under way: one whose frames are shown, with contact sets on
/// too. A drag whose frames run on the design ends where it is under Escape, as before (egui
/// stops the pointer's drag, which the viewport takes as the release).
pub(crate) fn cancellable(app: &SolveApp) -> bool {
    began_on(app).is_some()
}

/// Escape: a drag whose frames are shown ends, its part back where it was, and leaves no undo
/// step. True when a drag was cancelled.
pub fn cancel(app: &mut SolveApp) -> bool {
    if !cancellable(app) {
        return false;
    }
    app.viewport.joint_drag = None;
    app.session.drag_preview = None;
    app.viewport.joint_motions = None;
    crate::weld_drag::cancel(app);
    true
}

/// The design leaves the view (another tab comes in): no drag goes on to the next one. A shown
/// drag is cancelled, its frame not left with the design; one whose frames ran on the design
/// has it where its last frame put it and only ends. A release still computing lands first, so
/// a tab in the background has its parts where they were left; one a file operation holds back
/// goes with its design and lands when that is shown again.
pub(crate) fn leave(app: &mut SolveApp) {
    land(app);
    hide_released(app);
    if !cancel(app) {
        app.viewport.joint_drag = None;
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use cad_values::Vec3;
    use serde_json::{Value, json};
    use solidcraft_engine::Sel;
    use solidcraft_engine::doc::{apply_point, joints};
    use solidcraft_engine::geom::prelude::*;

    use crate::scenario::Harness;
    use crate::test_support::play;

    fn run(h: &mut Harness, id: &str, p: Value) -> Value {
        crate::test_support::run_around_assemble(&mut h.app, id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn screen(h: &mut Harness, p: Vec3) -> egui::Pos2 {
        let [x, y] = h.at(&json!({"world": [p.x, p.y, p.z]})).expect("on screen");
        egui::pos2(x as f32, y as f32)
    }

    /// Where the arm's point `local` (its own coordinates) is.
    fn arm_at(h: &Harness, local: Vec3) -> Vec3 {
        let s = &h.app.session;
        let c = s.doc.find_component("Arm").unwrap_or(0);
        let o = s.doc.occurrence_of(c).map(|o| o.id).unwrap_or(0);
        apply_point(&joints::occurrence_world(&s.doc, o), local)
    }

    /// An arm hinged about +Z on a grounded base (seen from the top): its far end, and the screen
    /// points of that end and of the end turned a quarter round.
    fn hinged_arm() -> (Harness, Vec3, egui::Pos2, egui::Pos2) {
        let mut h = Harness::new();
        h.app.home.open = false;
        for (name, corner, size) in [("Base", [-5, -5, 0], [10, 10, 5]), ("Arm", [-3, -3, 5], [63, 6, 5])] {
            run(&mut h, "component.activate", json!({"component": "root"}));
            run(&mut h, "component.create", json!({"name": name}));
            run(&mut h, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
        }
        run(&mut h, "component.activate", json!({"component": "root"}));
        let base = h.app.session.doc.find_component("Base").and_then(|c| h.app.session.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
        run(&mut h, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
        let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 5], "z": [0, 0, 1]});
        run(&mut h, "joint.create", json!({"type": "revolute", "a": at("Base"), "b": at("Arm"), "flip": true, "name": "Hinge"}));
        // Parts move by dragging in Assemble mode (#28099).
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.distance = 200.0;
        h.frames(3);
        let end = Vec3::new(55.0, 0.0, 10.0);
        let (a, b) = (screen(&mut h, end), screen(&mut h, Vec3::new(0.0, 55.0, 10.0)));
        (h, end, a, b)
    }

    /// Outside Assemble mode a drag on the hinged arm still turns it about its hinge, in one undo
    /// step: only loose moves wait for the mode (#28099).
    #[test]
    fn outside_assemble_mode_a_jointed_part_turns_about_its_joint() {
        let (mut h, end, a, b) = hinged_arm();
        run(&mut h, "assemble.finish", json!({}));
        assert!(!h.app.session.assembling());
        let undo = h.app.session.undo.len();
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some(), "a joint drag");
        release(&mut h, b);
        let moved = arm_at(&h, end);
        assert!(moved.dist(Vec3::new(0.0, 55.0, 10.0)) < 1.0, "{moved:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1);
    }

    /// With Drag set to Nothing (`assembly.drag_scope`, on the Navigation Bar and the Assemble Mode
    /// tab), a drag on the hinged arm moves nothing and draws a selection box, as a drag from empty
    /// space does, in Assemble mode and out of it; the bar's slot and the tab's button show the
    /// choice's icon and the menu marks it. Set back
    /// to Whole assembly, the arm drags again; on Local joint the drag's reach asks for its own
    /// joint alone.
    #[test]
    fn with_drag_set_to_nothing_a_drag_on_a_part_draws_a_selection_box() {
        use solidcraft_engine::schema::drag_scope::DragScope;
        let (mut h, end, a, b) = hinged_arm();
        assert_eq!(h.app.ui.drag_scope, DragScope::Assembly, "Whole assembly is the default");
        run(&mut h, "assembly.drag_scope", json!({"scope": "none"}));
        assert_eq!(h.app.ui.drag_scope, DragScope::Nothing);
        let slot = crate::navigation_bar::find(crate::navigation_slots::DRAG_SCOPE).expect("the Drag slot");
        assert_eq!(slot.current_icon(crate::navigation_slots::value(&h.app.ui, slot)), "drag_none");
        // The Assemble Mode tab's Drag button shows it too.
        let tab = crate::workspace::ASSEMBLE_MODE_TAB;
        assert!(
            crate::workspace::SECTIONS.iter().any(|s| s.tab == tab && s.ids.contains(&"assembly.drag_scope")),
            "Drag is on the Assemble Mode tab"
        );
        let spec = solidcraft_engine::find_command("assembly.drag_scope").expect("the command");
        assert_eq!(crate::render_workspace::interactive_command_info(&h.app, spec).icon, "drag_scope_none");
        let rows = crate::context_menu::items(&h.app, &crate::context_menu::Target::DragScope);
        let checked: Vec<_> = rows.iter().filter(|row| row.checked == Some(true)).map(|row| row.label.as_str()).collect();
        assert_eq!((rows.len(), checked), (5, vec!["Nothing (selection box)"]));
        for assembling in [true, false] {
            if !assembling {
                run(&mut h, "assemble.finish", json!({}));
            }
            let undo = h.app.session.undo.len();
            press_and_move(&mut h, a, b);
            assert!(h.app.viewport.joint_drag.is_none() && h.app.viewport.occurrence_drag.is_none(), "no part drags ({assembling})");
            assert!(h.app.viewport.boxsel.is_some(), "the drag draws a selection box ({assembling})");
            assert!(!crate::drag_extrude::started(&h.app), "no face is pulled ({assembling})");
            release(&mut h, b);
            assert!(arm_at(&h, end).dist(end) < 1e-9, "the arm stays ({assembling})");
            assert_eq!(h.app.session.undo.len(), undo);
        }
        // Alt + drag on a part, which turns a free part in Assemble mode, is a selection box too.
        run(&mut h, "assemble.begin", json!({}));
        press_and_move_with(&mut h, a, b, egui::Modifiers::ALT);
        assert!(h.app.viewport.boxsel.is_some() && h.app.viewport.occurrence_turn.is_none(), "an Alt-drag draws a selection box");
        release(&mut h, b);
        h.app.synthetic.push(egui::Event::ModifiersChanged(Default::default()));
        run(&mut h, "assemble.finish", json!({}));
        run(&mut h, "assembly.drag_scope", json!({"scope": "assembly"}));
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some(), "the arm drags again");
        release(&mut h, b);
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "{:?}", arm_at(&h, end));
        // Local joint, outside Assemble mode too: the hinge is the arm's own joint, so it turns back.
        run(&mut h, "assembly.drag_scope", json!({"scope": "joint"}));
        press_and_move(&mut h, b, a);
        assert_eq!(h.app.viewport.joint_drag.as_ref().map(|d| d.scope), Some(joints::ReachScope::Joint));
        release(&mut h, a);
        assert!(arm_at(&h, end).dist(end) < 0.5, "{:?}", arm_at(&h, end));
    }

    /// Press at `a` and move to `b` in 12 frames, holding the button there.
    fn press_and_move(h: &mut Harness, a: egui::Pos2, b: egui::Pos2) {
        press_and_move_with(h, a, b, Default::default());
    }

    /// [`press_and_move`] with `modifiers` held from the press.
    fn press_and_move_with(h: &mut Harness, a: egui::Pos2, b: egui::Pos2, modifiers: egui::Modifiers) {
        h.app.synthetic.push(egui::Event::ModifiersChanged(modifiers));
        h.app.synthetic.push(egui::Event::PointerMoved(a));
        h.app.synthetic.push(egui::Event::PointerButton { pos: a, button: egui::PointerButton::Primary, pressed: true, modifiers });
        h.app.synthetic.extend((1..=12).map(|k| egui::Event::PointerMoved(a + (b - a) * (k as f32 / 12.0))));
        play(h);
    }

    /// A frame that ran out of its contact checks goes on with the pointer still, and so does one
    /// that ran out of the intersections or the work one drive may make once it got past its start;
    /// one that got nowhere, or stopped for anything else, waits for the pointer.
    #[test]
    fn a_frame_out_of_intersections_or_work_past_its_start_goes_on_with_the_pointer_still() {
        let reply = |budget: &str, fraction: f64| json!({"moved": true, "stopped_by_budget": {"budget": budget, "fraction": fraction}});
        for budget in [solidcraft_engine::cmd::FRAME_BUDGET, "intersections", "work"] {
            assert!(super::stopped_short(&reply(budget, 0.4)), "{budget}");
        }
        for budget in ["intersections", "work"] {
            assert!(!super::stopped_short(&reply(budget, 0.0)), "{budget}");
        }
        assert!(!super::stopped_short(&reply("samples", 0.4)));
        assert!(!super::stopped_short(&json!({"moved": true})));
    }

    fn release(h: &mut Harness, b: egui::Pos2) {
        h.app.synthetic.push(egui::Event::PointerButton {
            pos: b,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        });
        play(h);
    }

    /// Where the glyph of joint `name` belongs on the screen for the placements shown now.
    fn glyph_due(h: &Harness, name: &str) -> egui::Pos2 {
        let s = &h.app.session;
        let id = s.doc.assembly.joints.iter().find(|j| j.name == name).expect("the joint").id;
        let (_, frame) = crate::dialogs_assembly::joint_frames_world(s).into_iter().find(|(j, _)| *j == id).expect("its frame");
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("laid out"));
        proj.to_screen(apply_point(&frame, Vec3::ZERO)).expect("on screen")
    }

    /// #32129: a joint's mark on a dragged part is drawn where the frame draws the part. The view
    /// paints the model, then the pointer moves the part on, then the marks are painted: they were
    /// painted where the part goes next, a frame ahead of it. The arm turned about its hinge, with
    /// contact sets off and on, and a loose arm slid along.
    #[test]
    fn a_dragged_parts_joint_marks_stay_on_it() {
        for (contact, loose) in [(false, false), (true, false), (false, true)] {
            let (mut h, _, a, b) = hinged_arm();
            if loose {
                run(&mut h, "joint.delete", json!({"joint": "Hinge"}));
            }
            run(&mut h, "component.create", json!({"name": "Tip"}));
            run(&mut h, "solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, -2, 10]}));
            run(&mut h, "component.activate", json!({"component": "root"}));
            let at = |o: &str| json!({"occurrence": o, "point": [42, 0, 10], "z": [0, 0, 1]});
            run(&mut h, "joint.create", json!({"type": "rigid", "a": at("Arm"), "b": at("Tip"), "flip": true, "name": "Cap"}));
            run(&mut h, "contact.enable_sets", json!({"enabled": contact}));
            h.frames(3);
            let case = format!("contact sets {contact}, loose {loose}");
            let button =
                |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            h.frame_with(vec![egui::Event::PointerMoved(a)]);
            h.frame_with(vec![button(a, true)]);
            let start = glyph_due(&h, "Cap");
            let mut moved = 0;
            for k in 1..=12 {
                let painted = glyph_due(&h, "Cap");
                h.frame_with(vec![egui::Event::PointerMoved(a + (b - a) * (k as f32 / 12.0))]);
                let mark = crate::scenario::handle_at("joint-glyph:Cap").expect("the glyph is drawn");
                assert!(mark.distance(painted) < 0.01, "{case}, step {k}: the mark is at {mark:?}, the part's joint is drawn at {painted:?}");
                if glyph_due(&h, "Cap").distance(painted) > 1.0 {
                    moved += 1;
                }
            }
            assert!(moved > 6, "{case}: the part moved in only {moved} of 12 frames");
            // The pointer still, the next frame draws both where the drag took them.
            h.frame();
            let (mark, due) = (crate::scenario::handle_at("joint-glyph:Cap").expect("drawn"), glyph_due(&h, "Cap"));
            assert!(mark.distance(due) < 0.01 && due.distance(start) > 50.0, "{case}: {mark:?}, {due:?}, from {start:?}");
            release(&mut h, b);
        }
    }

    /// #38737: a joint whose value an expression sets stays under a drag, and the status line names
    /// the joint and the expression, once a drag, with contact sets on too.
    #[test]
    fn dragging_a_part_an_expression_holds_says_which() {
        for contact in [false, true] {
            let (mut h, end, a, b) = hinged_arm();
            run(&mut h, "contact.enable_sets", json!({"enabled": contact}));
            run(&mut h, "parameters.add", json!({"name": "open", "expression": "0 deg"}));
            run(&mut h, "joint.delete", json!({"joint": "Hinge"}));
            let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 5], "z": [0, 0, 1]});
            run(
                &mut h,
                "joint.create",
                json!({"type": "revolute", "a": at("Base"), "b": at("Arm"), "flip": true, "name": "Hinge", "values": ["open"]}),
            );
            press_and_move(&mut h, a, b);
            let frames = &h.app.viewport.joint_drag.as_ref().expect("a joint drag").frames;
            assert_eq!(matches!(frames, super::Frames::Checked(_)), contact);
            let said = |h: &Harness| h.app.status.as_ref().map(|(text, ..)| text.clone()).unwrap_or_default();
            assert!(said(&h).contains("Hinge") && said(&h).contains("open"), "{:?}", said(&h));
            // A later frame of the same drag doesn't say it again.
            let revision = h.app.notice_frame.status_revision;
            h.app.synthetic.push(egui::Event::PointerMoved(a + (b - a) * 0.5));
            play(&mut h);
            assert_eq!(h.app.notice_frame.status_revision, revision, "said once: {:?}", said(&h));
            release(&mut h, b);
            assert!(arm_at(&h, end).dist(end) < 1e-9, "{:?}", arm_at(&h, end));
            assert!(said(&h).contains("Hinge"), "still there after the release: {:?}", said(&h));
        }
    }

    /// W588c: the arm is dragged a quarter round while a weld's bead is being built (held here): it turns under the
    /// pointer and stays shown there, the design as it was. Dragged back and round again it is still one move. The bead
    /// ready, the move is done by itself in one undo step.
    #[test]
    fn a_jointed_part_is_dragged_while_a_bead_is_built_w588c() {
        let (mut h, end, a, b) = hinged_arm();
        let undo = h.app.session.undo.len();
        h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
        let held = crate::weld_wait::hold();
        for (from, to) in [(a, b), (b, a), (a, b)] {
            press_and_move(&mut h, from, to);
            assert!(super::began_on(&h.app).is_some(), "its frames are shown");
            release(&mut h, to);
            assert!(arm_at(&h, end).dist(end) < 1e-9 && h.app.deferred_queue.len() == 1, "{:?}", h.app.deferred_queue);
            assert!(!h.app.session.drag_moves().is_empty() || to == a, "shown where it was dropped");
        }
        drop(held);
        h.frames(4);
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 1.0, "{:?}", arm_at(&h, end));
        assert_eq!((h.app.session.undo.len(), h.app.session.drag_moves().len()), (undo + 1, 0));
    }

    /// W979p: the arm dropped a quarter round while a bead is being built (held here): Undo takes the waiting move away, Redo
    /// brings it back, shown where it was dropped, the design as it was. The bead ready, it is done in one undo step.
    #[test]
    fn redo_brings_a_waiting_joint_drag_back_w979p() {
        let (mut h, end, a, b) = hinged_arm();
        let undo = h.app.session.undo.len();
        h.app.apply_off_thread = Some(std::time::Duration::from_secs(3600));
        let held = crate::weld_wait::hold();
        press_and_move(&mut h, a, b);
        release(&mut h, b);
        for (id, moves) in [("edit.undo", 0), ("edit.redo", 1)] {
            h.app.run(id, json!({})).unwrap();
            h.frames(1);
            assert_eq!((h.app.deferred_queue.len(), h.app.session.drag_moves().is_empty()), (moves, moves == 0), "{id}");
            assert!(arm_at(&h, end).dist(end) < 1e-9 && h.app.session.undo.len() == undo, "{id}: the design is as it was");
        }
        drop(held);
        h.frames(4);
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 1.0, "{:?}", arm_at(&h, end));
        assert_eq!((h.app.session.undo.len(), h.app.session.drag_moves().len()), (undo + 1, 0));
    }

    /// Dragged by its far end a quarter turn round, the arm turns there in one undo step, and undo
    /// turns it back.
    #[test]
    fn dragging_a_jointed_part_turns_it_about_its_hinge() {
        let (mut h, end, a, b) = hinged_arm();
        let undo = h.app.session.undo.len();
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some() && h.app.viewport.boxsel.is_none(), "the drag moves the arm, not a selection box");
        release(&mut h, b);
        assert!(h.app.viewport.joint_drag.is_none());
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "{:?}", arm_at(&h, end));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        assert!(!h.app.session.log.iter().any(|l| l.contains("Reach")), "frames are not echoed: {:?}", h.app.session.log);
        run(&mut h, "edit.undo", json!({}));
        assert!(arm_at(&h, end).dist(end) < 1e-9, "{:?}", arm_at(&h, end));
    }

    /// #31869: in perspective a part goes where its rail shows nearest to the pointer. This rail rises
    /// toward the eye and shows as a level line from the top, so a pointer that moves straight up from
    /// the part leaves it where it is. By the distance from the pointer's line in space, which shrinks
    /// toward the eye, the part slid 12 mm up its rail.
    #[test]
    fn a_part_in_perspective_goes_where_its_rail_shows_nearest_the_pointer() {
        let grabbed = Vec3::new(0.0, 0.0, 15.0);
        let mut h = Harness::new();
        h.app.home.open = false;
        for (name, corner, size) in [("Base", [-60, -60, 0], [120, 120, 5]), ("Arm", [-5, -5, 5], [10, 10, 10])] {
            run(&mut h, "component.activate", json!({"component": "root"}));
            run(&mut h, "component.create", json!({"name": name}));
            run(&mut h, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
        }
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
        let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 5], "z": [1, 0, 1]});
        run(&mut h, "joint.create", json!({"type": "slider", "a": at("Base"), "b": at("Arm"), "flip": true, "name": "Rail"}));
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.distance = 300.0;
        h.app.cam.target = Vec3::ZERO;
        (h.app.ui.auto_ortho_faces, h.app.ui.perspective) = (false, true);
        h.frames(3);
        assert!(h.app.view_fov() > 0.0, "the view is in perspective");
        let (from, up) = (screen(&mut h, grabbed), screen(&mut h, Vec3::new(0.0, 60.0, 15.0)));
        press_and_move(&mut h, from, up);
        assert!(h.app.viewport.joint_drag.is_some(), "a joint drag");
        release(&mut h, up);
        assert!(arm_at(&h, grabbed).dist(grabbed) < 0.5, "straight up: {:?}", arm_at(&h, grabbed));
        // Along the rail it follows, larger as it comes nearer.
        let there = grabbed + Vec3::new(20.0, 0.0, 20.0);
        let (from, to) = (screen(&mut h, grabbed), screen(&mut h, there));
        press_and_move(&mut h, from, to);
        release(&mut h, to);
        assert!(arm_at(&h, grabbed).dist(there) < 0.5, "along the rail: {:?}", arm_at(&h, grabbed));
    }

    /// Away from the middle of a wide view a part goes where its rail shows nearest to the pointer as well. The
    /// view looks straight down, so a rail along X shows as a level line, and the nearest place on it is the one
    /// right above or below the pointer. Measured square to the pointer's own line, the part stopped over 10 mm
    /// short of that (#45464 review).
    #[test]
    fn a_part_away_from_the_middle_of_the_view_goes_where_it_shows_nearest_the_pointer() {
        let grabbed = Vec3::new(0.0, 0.0, 15.0);
        let mut h = Harness::new();
        h.app.home.open = false;
        for (name, corner, size) in [("Base", [-60, -60, 0], [120, 120, 5]), ("Arm", [-5, -5, 5], [10, 10, 10])] {
            run(&mut h, "component.activate", json!({"component": "root"}));
            run(&mut h, "component.create", json!({"name": name}));
            run(&mut h, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
        }
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
        let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 5], "z": [1, 0, 0]});
        run(&mut h, "joint.create", json!({"type": "slider", "a": at("Base"), "b": at("Arm"), "flip": true, "name": "Rail"}));
        run(&mut h, "assemble.begin", json!({}));
        h.app.preferences.perspective_fov = 85_f64.to_radians();
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.distance = 150.0;
        h.app.cam.target = Vec3::new(80.0, 60.0, 0.0);
        (h.app.ui.auto_ortho_faces, h.app.ui.perspective) = (false, true);
        h.frames(3);
        assert!(h.app.view_fov() > 1.4, "a wide perspective view");
        let (from, to) = (screen(&mut h, grabbed), screen(&mut h, Vec3::new(-20.0, -45.0, 15.0)));
        press_and_move(&mut h, from, to);
        assert!(h.app.viewport.joint_drag.is_some(), "a joint drag");
        release(&mut h, to);
        let there = Vec3::new(-20.0, 0.0, 15.0);
        assert!(arm_at(&h, grabbed).dist(there) < 0.5, "{:?}", arm_at(&h, grabbed));
    }

    /// #31869: seen at an angle, a part dragged along its joint stays under the pointer wherever the
    /// joint lets it go, with contact sets on too. A block on a plate slides in the plate's plane: the
    /// point grabbed is where the pointer is, at each stop. On a rail it is where the rail comes
    /// nearest the pointer on the screen; it stops at the rail's end, and is under the pointer again
    /// as soon as that comes back. Going toward the pointer in the plane that faces the view instead,
    /// the block was left behind by a third of the pointer's way and more.
    #[test]
    fn a_part_seen_at_an_angle_stays_under_the_pointer_as_far_as_its_joint_goes() {
        let grabbed = Vec3::new(0.0, 0.0, 15.0);
        for (kind, z) in [("planar", [0, 0, 1]), ("slider", [1, 0, 0])] {
            for contact in [false, true] {
                let mut h = Harness::new();
                h.app.home.open = false;
                for (name, corner, size) in [("Base", [-60, -60, 0], [120, 120, 5]), ("Arm", [-5, -5, 5], [10, 10, 10])] {
                    run(&mut h, "component.activate", json!({"component": "root"}));
                    run(&mut h, "component.create", json!({"name": name}));
                    run(&mut h, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
                }
                run(&mut h, "component.activate", json!({"component": "root"}));
                run(&mut h, "occurrence.ground", json!({"occurrence": "Base:1", "grounded": true}));
                let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 5], "z": z});
                run(&mut h, "joint.create", json!({"type": kind, "a": at("Base"), "b": at("Arm"), "flip": true, "name": "Rail"}));
                if kind == "slider" {
                    run(&mut h, "joint.limits", json!({"joint": "Rail", "index": 0, "min": -40, "max": 40}));
                }
                run(&mut h, "contact.enable_sets", json!({"enabled": contact}));
                run(&mut h, "assemble.begin", json!({}));
                h.call("ui.view", json!({"view": "iso"}));
                h.app.cam.distance = 300.0;
                h.frames(3);
                let from = screen(&mut h, grabbed);
                // The pointer's stops, as places on the plate's plane, and where the part then is.
                let stops: &[(Vec3, Vec3)] = if kind == "planar" {
                    &[
                        (Vec3::new(30.0, 0.0, 15.0), Vec3::new(30.0, 0.0, 15.0)),
                        (Vec3::new(30.0, 35.0, 15.0), Vec3::new(30.0, 35.0, 15.0)),
                        (Vec3::new(-35.0, -20.0, 15.0), Vec3::new(-35.0, -20.0, 15.0)),
                    ]
                } else {
                    &[
                        (Vec3::new(25.0, 0.0, 15.0), Vec3::new(25.0, 0.0, 15.0)),
                        (Vec3::new(58.0, 0.0, 15.0), Vec3::new(40.0, 0.0, 15.0)),
                        (Vec3::new(38.0, 0.0, 15.0), Vec3::new(38.0, 0.0, 15.0)),
                        (Vec3::new(-20.0, 0.0, 15.0), Vec3::new(-20.0, 0.0, 15.0)),
                    ]
                };
                let mut p = from;
                for (i, (over, want)) in stops.iter().enumerate() {
                    let to = screen(&mut h, *over);
                    if i == 0 {
                        press_and_move(&mut h, p, to);
                    } else {
                        h.app.synthetic.extend((1..=8).map(|k| egui::Event::PointerMoved(p + (to - p) * (k as f32 / 8.0))));
                        play(&mut h);
                    }
                    p = to;
                    assert!(h.app.viewport.joint_drag.is_some(), "{kind}: a joint drag");
                    let now = match shown(&h) {
                        Some(sh) => {
                            let o = sh.pose.find_component("Arm").and_then(|c| sh.pose.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
                            apply_point(&joints::occurrence_world(&sh.pose, o), grabbed)
                        }
                        None => posed_at(&h, "Arm", grabbed),
                    };
                    assert!(now.dist(*want) < 0.3, "{kind}, contact {contact}, stop {i}: {now:?}, want {want:?}");
                }
                release(&mut h, p);
                let last = stops[stops.len() - 1].1;
                assert!(arm_at(&h, grabbed).dist(last) < 0.3, "{kind}, contact {contact}, let go: {:?}", arm_at(&h, grabbed));
            }
        }
    }

    /// A study step previewed through the control channel (`motion.play` with `preview`) is shown
    /// as a drag's frame and changes nothing in the design. An exploded view shown afterwards
    /// changes the moves the preview was shown over, without changing the design: the preview
    /// ends with its frame, so the frame doesn't draw over the exploded parts.
    #[test]
    fn a_play_preview_ends_when_the_moves_it_was_shown_over_change() {
        let (mut h, end, ..) = hinged_arm();
        run(&mut h, "motion.study", json!({"name": "Swing", "steps": 10, "keys": [{"joint": "Hinge", "points": [[0, 0], [10, 90]]}]}));
        run(&mut h, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": "Arm", "translate": [0, 0, 20]}]}));
        let (design, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        let r = h.call("engine.execute", json!({"command": "motion.play", "params": {"study": "Swing", "step": 10, "preview": true}}));
        assert_eq!(r["ok"], true, "{r}");
        h.frames(2);
        assert!(std::sync::Arc::ptr_eq(&design, &h.app.session.doc) && h.app.session.undo.len() == undo, "a preview changes nothing");
        assert!(h.app.session.play_preview.is_some() && !h.app.session.drag_moves().is_empty(), "the step is shown");
        assert!(arm_at(&h, end).dist(end) < 1e-9, "the design keeps the arm where it was");
        run(&mut h, "explode.show", json!({"view": "Apart"}));
        h.frames(2);
        assert!(std::sync::Arc::ptr_eq(&design, &h.app.session.doc), "showing the view changes the moves only");
        assert!(h.app.session.play_preview.is_none() && h.app.session.drag_preview.is_none(), "the preview ends with the moves it was shown over");
    }

    /// A drag that began on the canvas keeps turning the arm while the pointer is over a floating
    /// panel (the Bill of Materials), and the release there points the arm at the pointer (#25872).
    /// In Assemble mode the snap options take the top of the right bar and the Bill of Materials
    /// floats beside them, over the arm's far end, so the arm is grabbed on its centreline 35 mm
    /// from the hinge, still on the canvas.
    #[test]
    fn a_jointed_part_keeps_turning_with_the_pointer_over_a_floating_panel() {
        let (mut h, end, ..) = hinged_arm();
        h.call("ui.start", json!({"command": "assembly.bom"}));
        h.frames(3);
        assert!(h.app.session.assembling(), "opening the Bill of Materials keeps Assemble mode");
        let a = screen(&mut h, Vec3::new(35.0, 0.0, 10.0));
        assert!(!crate::shell::covered(&h.app, a), "the drag starts on the canvas");
        let hinge = screen(&mut h, Vec3::new(0.0, 0.0, 10.0));
        let panel = crate::shell::covered_rects(&h.app)
            .into_iter()
            .filter(|r| r.min.x > a.x && r.contains(egui::pos2(r.center().x, a.y)))
            .min_by(|p, q| p.min.x.total_cmp(&q.min.x))
            .expect("the Bill of Materials floats beside the arm's end");
        let b = egui::pos2(panel.min.x + (panel.width() * 0.6).min(200.0), (a.y - 150.0).max(panel.min.y + 10.0));
        assert!(crate::shell::covered(&h.app, b), "the drag ends over the panel");
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some());
        release(&mut h, b);
        // Seen from the top, screen y runs along world -Y.
        let want = (-(b.y - hinge.y) as f64).det_atan2((b.x - hinge.x) as f64);
        let got = arm_at(&h, end);
        assert!((got.y.det_atan2(got.x) - want).abs() < 0.02, "arm end {got:?}, want angle {want}");
    }

    /// #15648: a grounded cover over the arm's far end hides that end from above. With nothing
    /// selected, a drag there grabs the cover, which stays and says it is grounded; with the arm
    /// selected in the Browser, the same drag turns the arm.
    #[test]
    fn a_selected_jointed_part_turns_where_a_grounded_part_is_in_front() {
        let (mut h, end, a, b) = hinged_arm();
        let cover = run(&mut h, "component.create", json!({"name": "Cover"}))["occurrence"].as_u64().expect("occurrence");
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 15, "corner": [50, -5, 0]}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "occurrence.ground", json!({"occurrence": cover, "grounded": true}));
        run(&mut h, "select.set", json!({"items": []}));
        h.frames(2);
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_none() && h.app.viewport.boxsel.is_none(), "with nothing selected, the cover in front takes the drag");
        let status = h.app.status.as_ref().map(|s| s.0.clone()).unwrap_or_default();
        assert!(status.contains("grounded"), "{status:?}");
        release(&mut h, b);
        assert!(arm_at(&h, end).dist(end) < 1e-9, "{:?}", arm_at(&h, end));
        let arm = h.app.session.doc.find_component("Arm").and_then(|c| h.app.session.doc.occurrence_of(c)).map(|o| o.id).expect("the arm");
        run(&mut h, "select.set", json!({"items": [Sel::Occurrence { path: vec![arm] }]}));
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some() && h.app.viewport.boxsel.is_none(), "the drag turns the selected arm");
        release(&mut h, b);
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "{:?}", arm_at(&h, end));
    }

    /// #5137: while a part is dragged along its joint, nothing under the pointer highlights; hover
    /// comes back once the drag ends.
    #[test]
    fn dragging_a_jointed_part_highlights_nothing_under_the_pointer() {
        let (mut h, _, a, b) = hinged_arm();
        h.app.synthetic.push(egui::Event::PointerMoved(a));
        play(&mut h);
        assert!(h.app.viewport.hover.is_some(), "the arm under the pointer must highlight before the drag");
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some(), "the drag must move the arm");
        assert!(h.app.viewport.hover.is_none(), "dragging a part must not highlight what is under the pointer");
        h.frames(2);
        assert!(h.app.viewport.hover.is_none(), "a drag held still must not highlight either");
        release(&mut h, b);
        h.frames(2);
        assert!(h.app.viewport.hover.is_some(), "hover must return after the drag");
    }

    /// A ball (a 20 mm cube) on a ball joint at the origin, pitch limited to ±28°, on a grounded
    /// socket, seen from the front.
    fn ball_on_socket(trackball: bool) -> Harness {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.joint_drag_trackball = trackball;
        for (name, corner, size) in [("Socket", [-5, -5, -10], [10, 10, 10]), ("Ball", [-10, -10, 0], [20, 20, 20])] {
            run(&mut h, "component.activate", json!({"component": "root"}));
            run(&mut h, "component.create", json!({"name": name}));
            run(&mut h, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
        }
        run(&mut h, "component.activate", json!({"component": "root"}));
        let socket = h.app.session.doc.find_component("Socket").and_then(|c| h.app.session.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
        run(&mut h, "occurrence.ground", json!({"occurrence": socket, "grounded": true}));
        let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
        run(&mut h, "joint.create", json!({"type": "ball", "a": at("Socket"), "b": at("Ball"), "flip": true, "name": "Ball joint"}));
        run(&mut h, "joint.limits", json!({"joint": "Ball joint", "index": 1, "min": -28, "max": 28}));
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "front"}));
        h.app.cam.distance = 150.0;
        h.frames(3);
        h
    }

    /// The ball's axes in the world: where a drag under way shows it, else where the design has it.
    fn ball_axes(h: &Harness) -> [Vec3; 3] {
        let doc = shown(h).map_or(&*h.app.session.doc, |sh| &sh.pose);
        let o = doc.find_component("Ball").and_then(|c| doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
        let m = joints::occurrence_world(doc, o);
        [Vec3::X, Vec3::Y, Vec3::Z].map(|v| solidcraft_engine::doc::apply_vector(&m, v))
    }

    /// The largest turn of the ball in one frame (degrees), and its whole turn, dragged from the
    /// point `grab` (world) by `by` on screen in 40 frames. The release must leave it where the
    /// last frame showed it.
    fn drag_ball(h: &mut Harness, grab: Vec3, by: egui::Vec2) -> (f64, f64) {
        let start = ball_axes(h);
        let a = screen(h, grab);
        h.app.synthetic.push(egui::Event::PointerMoved(a));
        h.app.synthetic.push(egui::Event::PointerButton {
            pos: a,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        });
        // A few pixels, as egui needs to start a drag.
        h.app.synthetic.extend((1..=4).map(|k| egui::Event::PointerMoved(a + by * (k as f32 / 160.0))));
        play(h);
        let turn = |p: &[Vec3; 3], q: &[Vec3; 3]| {
            let trace: f64 = p.iter().zip(q).map(|(u, v)| u.dot(*v)).sum();
            ((trace - 1.0) / 2.0).clamp(-1.0, 1.0).det_acos().to_degrees()
        };
        let mut worst = 0.0f64;
        for k in 2..=40 {
            let before = ball_axes(h);
            h.app.synthetic.push(egui::Event::PointerMoved(a + by * (k as f32 / 40.0)));
            play(h);
            worst = worst.max(turn(&before, &ball_axes(h)));
        }
        assert!(h.app.viewport.joint_drag.is_some(), "the drag must move the ball");
        let last = ball_axes(h);
        release(h, a + by);
        // The release asks for the pose the last frame showed, on the cone's edge too.
        let off = turn(&last, &ball_axes(h));
        assert!(off < 1e-3, "the release leaves the ball where the last frame showed it: {off}° off");
        (worst, turn(&start, &ball_axes(h)))
    }

    /// #13262: dragged by its side near the joint, a part on a ball joint turns smoothly, frame by
    /// frame, and still turns as far as the pointer leads it. With the preference off it is the
    /// drag from before, which twists the part far in a single frame.
    #[test]
    fn a_part_on_a_ball_joint_turns_smoothly_when_dragged_near_the_joint() {
        // Beside the origin's Z axis, which a click on it would pick.
        let grab = Vec3::new(-4.0, -10.0, 3.0);
        let mut smooth = ball_on_socket(true);
        let (worst, whole) = drag_ball(&mut smooth, grab, egui::vec2(120.0, -120.0));
        // About 1.2° a frame, up to 2.9° along the cone's edge.
        assert!(worst < 4.0, "the largest turn in a frame: {worst}°");
        assert!(whole > 20.0, "the ball turned only {whole}°");
        let mut before = ball_on_socket(false);
        let (worst, _) = drag_ball(&mut before, grab, egui::vec2(120.0, -120.0));
        // 3.3° to 7.2° a frame for the same moves: it spins about the grabbed point as well.
        assert!(worst > 6.0, "with the preference off the drag is as before: {worst}°");
    }

    /// The drag under way, when its frames are shown rather than run on the design.
    fn shown(h: &Harness) -> Option<&super::Shown> {
        match &h.app.viewport.joint_drag.as_ref()?.frames {
            super::Frames::Shown(sh) => Some(sh),
            super::Frames::Checked(_) | super::Frames::Applied { .. } => None,
        }
    }

    /// The drag under way, when its frames run `joint.reach` on its copy of the design (contact
    /// sets on).
    fn checked(h: &Harness) -> Option<&super::Checked> {
        match &h.app.viewport.joint_drag.as_ref()?.frames {
            super::Frames::Checked(ch) => Some(ch),
            super::Frames::Shown(_) | super::Frames::Applied { .. } => None,
        }
    }

    /// Drags with contact sets on run their frames on the design on this test's thread
    /// ([`super::ON_THE_DESIGN`]).
    fn contact_drags_on_the_design() {
        super::ON_THE_DESIGN.with(|c| c.set(true));
    }

    /// Where the point `local` (its own coordinates) of the part `name` is in the pose the view
    /// shows while a drag with contact sets on runs on its copy, and in the design otherwise.
    fn posed_at(h: &Harness, name: &str, local: Vec3) -> Vec3 {
        let doc = checked(h).map_or(&h.app.session.doc, |ch| ch.frames.computed_doc());
        let o = doc.find_component(name).and_then(|c| doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
        apply_point(&joints::occurrence_world(doc, o), local)
    }

    /// Press and release Escape.
    fn escape(h: &mut Harness) {
        for pressed in [true, false] {
            h.app.synthetic.push(egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Default::default(),
            });
        }
        play(h);
    }

    /// A read alone, without advancing the pointer or running another UI frame.
    fn read_pose(h: &mut Harness) -> Value {
        let (req, _) = crate::control::ControlRequest::new("control.joint_pose", json!({}));
        match crate::control::handle(&mut h.app, &h.ctx, &req) {
            crate::control::Outcome::Done(reply) => {
                assert_eq!(reply["ok"], true, "{reply}");
                reply["result"].clone()
            }
            _ => panic!("a joint-pose read does not capture a screenshot"),
        }
    }

    fn observed_angle(reply: &Value, joint: u64) -> f64 {
        let row = reply["pose"]["joints"].as_array().and_then(|rows| rows.iter().find(|row| row["joint"] == joint)).expect("the posed joint");
        assert_eq!(row["values"][0]["unit"], "deg", "{reply}");
        row["values"][0]["value"].as_f64().expect("an angle")
    }

    /// #20458: a reader follows the solved, limited hinge and its linked follower while the
    /// design stays still. Returning to the starting pose still reports both joints at zero.
    #[test]
    fn a_control_reader_follows_a_drag_without_changing_the_design() {
        let (mut h, end, _, _) = hinged_arm();
        let hinge = h.app.session.doc.assembly.joints.iter().find(|joint| joint.name == "Hinge").unwrap().id;
        run(&mut h, "joint.limits", json!({"joint": hinge, "min": 0, "max": 30}));
        run(&mut h, "component.create", json!({"name": "Follower"}));
        run(&mut h, "solid.box", json!({"length": 30, "width": 6, "height": 5, "corner": [-75, -3, 5]}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        let at = |occurrence: &str| json!({"occurrence": occurrence, "point": [-75, 0, 5], "z": [0, 0, 1]});
        let follower = run(
            &mut h,
            "joint.create",
            json!({"type": "revolute", "a": at("Base"), "b": at("Follower"), "flip": true, "name": "Follower hinge"}),
        )["joint"]
            .as_u64()
            .expect("the follower joint");
        run(&mut h, "joint.motion_link", json!({"a": hinge, "b": follower, "ratio": 0.5}));
        h.frames(3);
        let (a, b) = (screen(&mut h, end), screen(&mut h, Vec3::new(0.0, 55.0, 10.0)));
        let before = read_pose(&mut h);
        assert!(before["pose"].is_null());
        let (doc, undo, redo, revision) = (h.app.session.doc.clone(), h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.revision);
        press_and_move(&mut h, a, b);

        let reached = read_pose(&mut h);
        assert_eq!(reached["pose"]["source"], "joint.reach", "{reached}");
        assert_eq!(reached["document_id"], before["document_id"]);
        assert_eq!(reached["revision"], before["revision"]);
        assert_eq!(reached["busy"], false);
        assert!(reached["error"].is_null());
        assert!((observed_angle(&reached, hinge) - 30.0).abs() < 1e-6, "{reached}");
        assert!((observed_angle(&reached, follower) - 15.0).abs() < 1e-6, "{reached}");
        let row = reached["pose"]["joints"].as_array().unwrap().iter().find(|row| row["joint"] == hinge).unwrap();
        assert_eq!(row["name"], "Hinge");
        assert_eq!(row["values"][0]["limits"], json!([0.0, 30.0]));
        let generation = reached["pose"]["generation"].as_u64().expect("a completed generation");
        assert_eq!(read_pose(&mut h), reached, "reading alone creates no new pose");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!((h.app.session.undo.len(), h.app.session.redo.len(), h.app.session.revision), (undo, redo, revision));
        assert!(arm_at(&h, end).dist(end) < 1e-9, "the committed arm has not moved");

        // Pull past the lower stop so both stored values return exactly to their baseline.
        let below = screen(&mut h, Vec3::new(0.0, -55.0, 10.0));
        h.app.synthetic.push(egui::Event::PointerMoved(below));
        play(&mut h);
        let returned = read_pose(&mut h);
        assert!(observed_angle(&returned, hinge).abs() < 1e-6, "{returned}");
        assert!(observed_angle(&returned, follower).abs() < 1e-6, "{returned}");
        let returned_generation = returned["pose"]["generation"].as_u64().unwrap();
        assert!(returned_generation > generation);
        escape(&mut h);
        release(&mut h, a);
        assert!(read_pose(&mut h)["pose"].is_null());
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        assert_eq!(h.app.session.undo.len(), undo);

        press_and_move(&mut h, a, b);
        let again = read_pose(&mut h);
        assert!(again["pose"]["generation"].as_u64().unwrap() > returned_generation);
        release(&mut h, b);
        assert!(read_pose(&mut h)["pose"].is_null());
        assert_eq!(h.app.session.undo.len(), undo + 1, "the release keeps one undo step");
        let angle = h.app.session.doc.assembly.joints.iter().find(|joint| joint.id == hinge).unwrap().values[0].to_degrees();
        assert!((angle - 30.0).abs() < 1e-6, "{angle}");
        run(&mut h, "edit.undo", json!({}));
        assert!(arm_at(&h, end).dist(end) < 1e-9);
    }

    /// A visibility or uncaptured-placement edit changes the public revision without replacing
    /// the design Arc. Later drag frames must not adopt that revision for their older baseline.
    #[test]
    fn a_drag_pose_does_not_adopt_changed_visibility_or_pending_moves() {
        for pending in [false, true] {
            let (mut h, _, a, b) = hinged_arm();
            press_and_move(&mut h, a, b);
            let before = read_pose(&mut h);
            assert!(before["pose"].is_object(), "{before}");
            let design = h.app.session.doc.clone();
            if pending {
                let occurrence = design.find_component("Arm").and_then(|id| design.occurrence_of(id)).unwrap().id;
                let mut placement = joints::occurrence_world(&design, occurrence);
                placement[3][0] += 2.0;
                h.app.session.pending_moves.insert(occurrence, placement);
            } else {
                let body = h.app.session.model.state().bodies.first().unwrap().name.clone();
                h.app.session.visibility.hidden_bodies.push(body);
            }
            let changed = read_pose(&mut h);
            assert!(changed["revision"].as_u64().unwrap() > before["revision"].as_u64().unwrap());
            assert!(changed["pose"].is_null(), "{changed}");
            assert!(std::sync::Arc::ptr_eq(&design, &h.app.session.doc));
            h.app.synthetic.push(egui::Event::PointerMoved(b + egui::vec2(2.0, 0.0)));
            play(&mut h);
            assert!(super::active(&h.app), "the existing drag still has its original baseline");
            assert!(read_pose(&mut h)["pose"].is_null(), "a later frame does not relabel the old solve");
            escape(&mut h);
            release(&mut h, b);
        }
    }

    /// The reach can fail after a successful frame. The reader drops that frame's report,
    /// reports the error, and allocates the next generation only for a successful completion.
    #[test]
    fn a_failed_drag_frame_has_no_pose_and_consumes_no_generation() {
        let (mut h, _, a, b) = hinged_arm();
        let hinge = h.app.session.doc.assembly.joints.iter().find(|joint| joint.name == "Hinge").unwrap().id;
        press_and_move(&mut h, a, b);
        let before = read_pose(&mut h);
        let generation = before["pose"]["generation"].as_u64().unwrap();
        let mut drag = h.app.viewport.joint_drag.take().unwrap();
        let local = drag.local;
        let super::Frames::Shown(sh) = &mut drag.frames else { panic!("a scratch drag") };
        super::show(&mut h.app, 0, &[], local, (joints::ReachScope::Chain, None), sh, super::Aim { to: Vec3::ZERO, z: None, along: None });
        h.app.viewport.joint_drag = Some(drag);
        let failed = read_pose(&mut h);
        assert!(failed["pose"].is_null(), "{failed}");
        assert!(failed["error"].as_str().is_some_and(|error| !error.is_empty()), "{failed}");

        let mut drag = h.app.viewport.joint_drag.take().unwrap();
        let (occurrence, local) = (drag.occurrence, drag.local);
        let super::Frames::Shown(sh) = &mut drag.frames else { panic!("a scratch drag") };
        let there = apply_point(&joints::occurrence_world(&sh.pose, occurrence), local);
        super::show(&mut h.app, occurrence, &[], local, (joints::ReachScope::Chain, None), sh, super::Aim { to: there, z: None, along: None });
        h.app.viewport.joint_drag = Some(drag);
        let recovered = read_pose(&mut h);
        assert!(recovered["error"].is_null(), "{recovered}");
        assert_eq!(recovered["pose"]["generation"].as_u64().unwrap(), generation + 1);
        assert!((observed_angle(&recovered, hinge) - observed_angle(&before, hinge)).abs() < 1e-6);
        escape(&mut h);
        release(&mut h, b);
    }

    /// Native, dialog and connection-owned previews count completed poses in one sequence.
    #[test]
    fn a_drag_shares_completed_generations_with_the_other_joint_sources() {
        let (mut h, end, a, b) = hinged_arm();
        let hinge = h.app.session.doc.assembly.joints.iter().find(|joint| joint.name == "Hinge").unwrap().id;
        press_and_move(&mut h, a, b);
        let first = read_pose(&mut h)["pose"]["generation"].as_u64().unwrap();
        escape(&mut h);
        release(&mut h, b);

        h.call("ui.start", json!({"command": "joint.drive", "params": {"joint": hinge, "values": [20]}}));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        let dialog = loop {
            let reply = read_pose(&mut h);
            if reply["pose"]["source"] == "joint.drive" && reply["busy"] == false {
                break reply["pose"]["generation"].as_u64().unwrap();
            }
            assert!(std::time::Instant::now() < deadline, "the joint dialog preview did not complete");
            std::thread::sleep(std::time::Duration::from_millis(1));
            h.frame();
        };
        assert!(dialog > first);
        h.call("ui.key", json!({"key": "Escape"}));
        assert!(read_pose(&mut h)["pose"].is_null());

        let fixed = [0.0_f32, -20.0, 12.0];
        run(
            &mut h,
            "route.create",
            json!({"anchors": [
                {"occurrence": "Base", "point": fixed},
                {"occurrence": "Arm", "point": [end.x, end.y, end.z]}
            ]}),
        );
        let client = std::sync::Arc::new(());
        let drive = |h: &mut Harness, params: Value| {
            let (mut request, reply) = crate::control::ControlRequest::new("control.joint_drive", params);
            request.connection = Some(std::sync::Arc::downgrade(&client));
            assert!(request.ticket.take());
            h.app.run_control(&h.ctx, request);
            let reply = reply.try_recv().expect("the synchronous control drive reply");
            assert_eq!(reply["ok"], true, "{reply}");
            reply["result"].clone()
        };
        let document_id = h.app.session.document_id.clone();
        let movement = drive(&mut h, json!({"action": "begin", "document_id": document_id, "joint": hinge}))["movement"].as_u64().unwrap();
        drive(&mut h, json!({"action": "update", "movement": movement, "value": 20}));
        let controlled = read_pose(&mut h);
        assert_eq!(controlled["pose"]["source"], "control.joint_drive");
        let control_generation = controlled["pose"]["generation"].as_u64().unwrap();
        assert!(control_generation > dialog);
        let drawn_end = |h: &Harness| {
            let scene = crate::viewport::build_highlight(&h.app);
            scene
                .overlay
                .as_chunks::<{ crate::gpu::LINE_SIZE }>()
                .0
                .iter()
                .find_map(|line| {
                    let read = |i: usize| f32::from_le_bytes(line[4 * i..4 * i + 4].try_into().unwrap());
                    ([read(0), read(1), read(2)] == fixed).then(|| Vec3::new(read(3).into(), read(4).into(), read(5).into()))
                })
                .expect("the viewport draws the route")
        };
        let (sin, cos) = 20.0_f64.to_radians().det_sin_cos();
        assert!(drawn_end(&h).dist(Vec3::new(end.x * cos, end.x * sin, end.z)) < 1e-4);
        assert!(arm_at(&h, end).dist(end) < 1e-9, "a control preview has not moved the saved arm");
        drive(&mut h, json!({"action": "cancel", "movement": movement}));
        assert!(read_pose(&mut h)["pose"].is_null());
        assert!(drawn_end(&h).dist(end) < 1e-6, "the cable returns with the arm");

        let (a, b) = (screen(&mut h, end), screen(&mut h, Vec3::new(0.0, 55.0, 10.0)));
        press_and_move(&mut h, a, b);
        let native = read_pose(&mut h);
        assert_eq!(native["pose"]["source"], "joint.reach");
        assert!(native["pose"]["generation"].as_u64().unwrap() > control_generation);
        escape(&mut h);
        release(&mut h, b);
    }

    /// The far end of the arm's body where the world state (the view) shows it.
    fn shown_arm_reach(h: &Harness) -> f64 {
        let s = &h.app.session;
        let c = s.doc.find_component("Arm").unwrap_or(0);
        let w = s.world_state().unwrap();
        w.bodies.iter().filter(|b| b.component == c).map(|b| b.mesh().bounds().max.y).fold(f64::NEG_INFINITY, f64::max)
    }

    /// #6325: the frames of a drag only show the arm moving: the design, its history and its
    /// evaluation stay as they were until the release applies the last frame in one `joint.reach`,
    /// which leaves the arm where that frame showed it and where a fresh reach puts it.
    #[test]
    fn a_drag_shows_its_frames_and_applies_only_the_last() {
        let (mut h, end, a, b) = hinged_arm();
        let (doc, undo, revision) = (h.app.session.doc.clone(), h.app.session.undo.len(), h.app.session.revision);
        press_and_move(&mut h, a, b);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "a drag frame changes no design");
        assert_eq!((h.app.session.undo.len(), h.app.session.revision), (undo, revision), "nor the history");
        assert!(arm_at(&h, end).dist(end) < 1e-9, "the design keeps the arm where it was");
        let shown_y = shown_arm_reach(&h);
        assert!((shown_y - 60.0).abs() < 0.5, "the view shows the arm turned a quarter round: {shown_y}");
        let target = shown(&h).and_then(|sh| sh.last.as_ref().map(|l| l.1.to)).expect("a frame");
        let reaches = |h: &Harness| h.app.issue_report.steps.iter().filter(|s| s["command"] == "joint.reach").count();
        assert_eq!(reaches(&h), 0, "the frames of a drag are not steps");
        release(&mut h, b);
        assert_eq!(reaches(&h), 1, "the release is written down once, as the drag's one command");
        assert!(h.app.session.drag_preview.is_none());
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        assert!((shown_arm_reach(&h) - shown_y).abs() < 1e-6, "the design ends where the last frame showed it");
        let applied = arm_at(&h, end);
        run(&mut h, "edit.undo", json!({}));
        let at = arm_at(&h, end);
        let fresh = run(&mut h, "joint.reach", json!({"occurrence": "Arm", "at": [at.x, at.y, at.z], "point": [target.x, target.y, target.z]}));
        assert!(arm_at(&h, end).dist(applied) < 1e-6, "{:?} vs {applied:?} ({fresh})", arm_at(&h, end));
    }

    /// The release of a drag of the hinged arm, its `joint.reach` computing off the window thread
    /// until the returned gate is let go: the harness, the arm's end, where the drag ended on
    /// screen, and how far along Y the last frame showed the arm.
    fn computing_release() -> (Harness, Vec3, egui::Pos2, f64, std::sync::mpsc::Sender<()>) {
        computing_release_of(hinged_arm())
    }

    fn computing_release_of(
        (mut h, end, a, b): (Harness, Vec3, egui::Pos2, egui::Pos2),
    ) -> (Harness, Vec3, egui::Pos2, f64, std::sync::mpsc::Sender<()>) {
        press_and_move(&mut h, a, b);
        let shown_y = shown_arm_reach(&h);
        let (gate, held) = std::sync::mpsc::channel();
        h.app.apply_gate = Some(std::sync::Arc::new(std::sync::Mutex::new(held)));
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        release(&mut h, b);
        assert!(h.app.released.is_some() && h.app.deferred.is_some(), "the release computes off the window thread");
        (h, end, b, shown_y, gate)
    }

    /// Frames until the release has landed or been dropped.
    fn settle(h: &mut Harness) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while h.app.released.is_some() {
            assert!(std::time::Instant::now() < deadline, "the release did not land");
            std::thread::sleep(std::time::Duration::from_millis(1));
            h.frame();
        }
    }

    /// A release whose parts take long to compute again leaves the window going: the view keeps
    /// the last frame, a press on the part waits, and the release lands as the drag's one undo
    /// step and one step of the journal.
    #[test]
    fn a_slow_release_computes_off_the_window_thread_and_keeps_its_last_frame() {
        let (mut h, end, b, shown_y, gate) = computing_release();
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        let reaches = |h: &Harness| h.app.issue_report.steps.iter().filter(|s| s["command"] == "joint.reach").count();
        h.frames(3);
        assert!(arm_at(&h, end).dist(end) < 1e-9, "the design has not moved yet");
        assert!((shown_arm_reach(&h) - shown_y).abs() < 1e-9, "the view keeps the last frame");
        assert_eq!(reaches(&h), 0);
        press_and_move(&mut h, b, b + egui::vec2(40.0, 0.0));
        assert!(!super::active(&h.app) && h.app.viewport.boxsel.is_none(), "a press on the part waits");
        release(&mut h, b + egui::vec2(40.0, 0.0));
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc));
        gate.send(()).unwrap();
        settle(&mut h);
        assert!(h.app.session.drag_preview.is_none() && h.app.viewport.joint_motions.is_none());
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        assert_eq!(reaches(&h), 1, "written down once");
        assert!((shown_arm_reach(&h) - shown_y).abs() < 1e-6, "the design ends where the last frame showed it");
        run(&mut h, "edit.undo", json!({}));
        assert!(arm_at(&h, end).dist(end) < 1e-9);
    }

    /// Undo while a release computes, by its keys or its button, waits its turn: it takes back
    /// that move, not the step before it.
    #[test]
    fn undo_during_a_slow_release_takes_that_move_back() {
        for by_key in [true, false] {
            let (mut h, end, _, _, gate) = computing_release();
            let undo = h.app.session.undo.len();
            assert!(undo > 0, "a step before the drag");
            if by_key {
                let modifiers = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
                let key = |pressed| egui::Event::Key { key: egui::Key::Z, physical_key: None, pressed, repeat: false, modifiers };
                h.app.synthetic.extend([egui::Event::ModifiersChanged(modifiers), key(true), key(false)]);
                h.frame();
                h.app.synthetic.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
            } else {
                crate::toolbar::FileAction::Undo.run(&mut h.app);
            }
            h.frames(2);
            assert_eq!(h.app.session.undo.len(), undo, "by key {by_key}: the step before the drag stays");
            assert_eq!(h.app.deferred_queue.len(), 1, "by key {by_key}: the undo waits");
            // The move's evaluation, then the undo's.
            for _ in 0..2 {
                gate.send(()).unwrap();
            }
            settle(&mut h);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while h.app.deferred.is_some() || !h.app.deferred_queue.is_empty() {
                assert!(std::time::Instant::now() < deadline, "the undo did not run");
                std::thread::sleep(std::time::Duration::from_millis(1));
                h.frame();
            }
            assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), (undo, 1), "by key {by_key}");
            assert!(arm_at(&h, end).dist(end) < 1e-9, "by key {by_key}: the arm is back where it was");
        }
    }

    /// Cancel on the Computing toast drops a release computing: the part goes back.
    #[test]
    fn cancelling_a_slow_release_puts_the_part_back() {
        let (mut h, end, _, shown_y, _gate) = computing_release();
        let undo = h.app.session.undo.len();
        h.app.cancel_computing();
        settle(&mut h);
        assert!(h.app.session.drag_preview.is_none() && h.app.viewport.joint_motions.is_none());
        assert!((shown_arm_reach(&h) - shown_y).abs() > 1.0, "the view shows the arm where the design has it");
        assert!(arm_at(&h, end).dist(end) < 1e-9);
        assert_eq!(h.app.session.undo.len(), undo);
    }

    /// The design changed while a release computes: it computes again, and moves the part in the
    /// design as it now is.
    #[test]
    fn a_slow_release_lands_on_a_design_changed_meanwhile() {
        let (mut h, end, _, shown_y, gate) = computing_release();
        run(&mut h, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
        gate.send(()).unwrap();
        gate.send(()).unwrap();
        settle(&mut h);
        assert!(h.app.session.doc.params.iter().any(|p| p.name == "width"));
        assert!((shown_arm_reach(&h) - shown_y).abs() < 1e-6);
        run(&mut h, "edit.undo", json!({}));
        assert!(arm_at(&h, end).dist(end) < 1e-9 && h.app.session.doc.params.iter().any(|p| p.name == "width"), "the release is its own step");
    }

    /// The dragged part itself moved while its release computes (an agent drives its joint): the
    /// release still takes hold of it where the drag did, and it ends where the view shows it,
    /// computed again, waited for, or run behind another tab.
    #[test]
    fn a_slow_release_ends_as_shown_on_a_part_moved_meanwhile() {
        for how in ["frames", "waited for", "behind"] {
            let (mut h, end, _, shown_y, gate) = computing_release();
            run(&mut h, "joint.drive", json!({"joint": "Hinge", "value": 30}));
            for _ in 0..2 {
                gate.send(()).unwrap();
            }
            match how {
                "frames" => settle(&mut h),
                "waited for" => super::land(&mut h.app),
                _ => {
                    let released = h.app.take_release().expect("the release");
                    released.run_on(&mut h.app.session).unwrap();
                }
            }
            assert!(h.app.released.is_none());
            let at = arm_at(&h, end);
            assert!((shown_arm_reach(&h) - shown_y).abs() < 1e-6, "{how}: {} for {shown_y}, the arm's end at {at:?}", shown_arm_reach(&h));
        }
    }

    /// A turn's release holds a direction of its part too, which turns with a part moved meanwhile.
    #[test]
    fn a_slow_turn_takes_hold_of_its_direction_again() {
        let (mut h, end, _, _, _gate) = computing_release();
        let r = h.app.released.as_mut().unwrap();
        r.params["axis"] = json!([1, 0, 0]);
        let serial = r.serial;
        run(&mut h, "joint.drive", json!({"joint": "Hinge", "value": 30}));
        let params = super::params_now(&mut h.app, serial, Value::Null);
        let axis = crate::dialogs::vec3_of(&params["axis"]).unwrap();
        let turned = arm_at(&h, end) - arm_at(&h, end - Vec3::new(1.0, 0.0, 0.0));
        assert!(axis.dist(turned) < 1e-9 && axis.y.abs() > 0.4, "{axis:?} for {turned:?}");
    }

    /// A save, another tab and the question before closing all take the part where the view shows
    /// it, though its release is still computing.
    #[test]
    fn a_save_or_another_tab_lands_a_slow_release_first() {
        let (mut h, end, _, _, gate) = computing_release();
        gate.send(()).unwrap();
        let dir = std::env::temp_dir().join(format!("solidcraft-release-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("arm.solidcraft");
        run(&mut h, "file.save", json!({"path": path.to_string_lossy()}));
        assert!(h.app.released.is_none() && !h.app.session.is_dirty());
        let moved = arm_at(&h, end);
        assert!(moved.dist(end) > 1.0);
        let mut saved = solidcraft_engine::Session::default();
        saved.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(
            joints::joint_values(&saved.doc.assembly),
            joints::joint_values(&h.app.session.doc.assembly),
            "the file has the part where it was let go"
        );
        std::fs::remove_dir_all(&dir).unwrap();

        let (mut h, end, _, _, gate) = computing_release();
        h.app.session.mark_saved();
        assert!(crate::documents::any_dirty(&h.app), "closing asks about a release still computing");
        gate.send(()).unwrap();
        super::leave(&mut h.app);
        assert!(h.app.released.is_none() && arm_at(&h, end).dist(end) > 1.0);
    }

    /// Frames until the worker is done with the release, which has not landed.
    fn computed(h: &mut Harness) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !h.app.deferred.as_mut().expect("the release waits").finished() {
            assert!(std::time::Instant::now() < deadline, "the release did not compute");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        h.frames(5);
    }

    /// A Save As dialog open while a release finishes computing holds it: the file chosen has the
    /// part where it was let go, and after Cancel the release lands by itself.
    #[test]
    fn a_save_dialog_holds_a_slow_release_and_the_file_has_the_part() {
        let dir = std::env::temp_dir().join(format!("solidcraft-release-dialog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("arm.sc");
        for chosen in [Some(path.to_string_lossy().into_owned()), None] {
            let (mut h, end, _, shown_y, gate) = computing_release();
            let undo = h.app.session.undo.len();
            let answer = std::rc::Rc::new(std::cell::RefCell::new(None::<Option<String>>));
            let asked = answer.clone();
            h.app.services.pick_save = Some(Box::new(move |_, _| {
                let asked = asked.clone();
                Box::pin(std::future::poll_fn(move |cx| match asked.borrow_mut().take() {
                    Some(path) => std::task::Poll::Ready(path),
                    None => {
                        cx.waker().wake_by_ref();
                        std::task::Poll::Pending
                    }
                }))
            }));
            h.app.pick_save("arm.sc", &["sc"], |app, path| {
                if let Some(path) = path {
                    crate::save_job::start(app, "file.save_as", json!({"path": path}));
                }
            });
            assert!(h.app.file_picker_busy(), "the dialog is open");
            gate.send(()).unwrap();
            computed(&mut h);
            assert!(h.app.released.is_some() && h.app.file_picker_busy(), "the release waits for the dialog");
            assert!((shown_arm_reach(&h) - shown_y).abs() < 1e-9, "the view keeps the last frame");
            *answer.borrow_mut() = Some(chosen.clone());
            settle(&mut h);
            assert!(arm_at(&h, end).dist(end) > 1.0 && (shown_arm_reach(&h) - shown_y).abs() < 1e-6);
            assert_eq!(h.app.session.undo.len(), undo + 1);
            if chosen.is_some() {
                crate::save_job::tick(&mut h.app, true);
                let mut saved = solidcraft_engine::Session::default();
                saved.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
                assert_eq!(joints::joint_values(&saved.doc.assembly), joints::joint_values(&h.app.session.doc.assembly));
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Save As and a modeling tool ask Capture Position about a move still computing, as about one
    /// that landed: a file can't hold it uncaptured.
    #[test]
    fn a_slow_release_is_asked_about_before_a_save_or_a_tool() {
        for save in [true, false] {
            let (mut h, end, _, _, gate) = computing_release();
            assert!(!h.app.session.has_uncaptured_positions());
            gate.send(()).unwrap();
            if save {
                crate::toolbar::save_as(&mut h.app);
            } else {
                h.app.start("sketch.create");
            }
            assert!(h.app.released.is_none() && h.app.tree.capture_prompt.is_some());
            assert!(!h.app.file_picker_busy() && h.app.dialog.is_none());
            assert!(arm_at(&h, end).dist(end) > 1.0);
        }
    }

    /// The last frame stays over a design changed meanwhile, until the release computed again for
    /// it lands.
    #[test]
    fn a_slow_release_computed_again_keeps_its_last_frame() {
        let (mut h, end, _, shown_y, gate) = computing_release();
        run(&mut h, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
        h.frames(2);
        assert!((shown_arm_reach(&h) - shown_y).abs() < 1e-9, "over the changed design");
        let first = h.app.deferred.as_ref().unwrap().started;
        gate.send(()).unwrap();
        computed(&mut h);
        assert!(h.app.released.is_some() && h.app.deferred.as_ref().unwrap().started >= first, "it computes again");
        assert!((shown_arm_reach(&h) - shown_y).abs() < 1e-9, "while it computes again");
        gate.send(()).unwrap();
        settle(&mut h);
        assert!(arm_at(&h, end).dist(end) > 1.0 && (shown_arm_reach(&h) - shown_y).abs() < 1e-6);
    }

    /// So it does where the frame is drawn by moving the part on the GPU: over the part where the
    /// changed design has it, not moved twice.
    #[test]
    fn a_slow_release_computed_again_moves_its_part_on_the_gpu_once() {
        let mut arm = hinged_arm();
        arm.0.app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        arm.0.app.viewport.suspend_refinement = true;
        let (mut h, _, b, shown_y, _gate) = computing_release_of(arm);
        // Off the part: one lit under the pointer is drawn from the world.
        h.app.synthetic.push(egui::Event::PointerMoved(b + egui::vec2(150.0, 0.0)));
        h.frames(3);
        assert!(crate::viewport::joint_motions::ground(&h.app).is_some(), "moved on the GPU");
        let extent = |h: &Harness| crate::viewport::model_bounds(&h.app).max;
        let before = extent(&h);
        assert!((before.y - shown_y).abs() < 0.5, "{before:?} for {shown_y}");
        run(&mut h, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
        h.frames(2);
        assert!(h.app.released.is_some());
        assert!(extent(&h).dist(before) < 1e-3, "{:?} vs {before:?}", extent(&h));
        assert!(crate::viewport::joint_motions::ground(&h.app).is_some(), "still moved on the GPU");
    }

    /// Put the design shown behind a new one, its release still computing: one let go in a window
    /// of its own.
    fn put_behind(h: &mut Harness) {
        let released = h.app.released.take();
        let deferred = h.app.deferred.take();
        crate::documents::new_design(&mut h.app);
        let slot = h.app.docs.background_mut().next().expect("the arm's design behind the new one");
        slot.jobs.put_release(released, deferred);
    }

    /// A design let go in a window of its own computes its release behind the shown tab: closing
    /// asks about it, and Save All and the recovery copies take the part where it was let go.
    #[test]
    fn a_release_behind_another_tab_is_unsaved_work_and_is_saved() {
        let dir = std::env::temp_dir().join(format!("solidcraft-release-behind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("arm.sc");
        for save_all in [true, false] {
            let (mut h, end, _, _, _gate) = computing_release();
            let arm = occurrence(&h, "Arm");
            h.app.session.path = Some(path.to_string_lossy().into_owned());
            h.app.session.mark_saved();
            put_behind(&mut h);
            assert!(crate::documents::any_dirty(&h.app), "closing asks about it");
            if save_all {
                h.app.run("file.save_all", json!({})).unwrap();
                let mut saved = solidcraft_engine::Session::default();
                saved.execute("doc.open", &json!({"path": path.to_string_lossy()})).unwrap();
                let slot = h.app.docs.background_mut().next().unwrap();
                assert_eq!(joints::joint_values(&saved.doc.assembly), joints::joint_values(&slot.session.doc.assembly));
            } else {
                crate::recovery_ui::close(&mut h.app);
            }
            let slot = h.app.docs.background_mut().next().unwrap();
            assert!(!slot.jobs.has_release());
            assert!(apply_point(&joints::occurrence_world(&slot.session.doc, arm), end).dist(end) > 1.0);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// An agent's export of a design behind the shown tab has the part where it was let go, though
    /// its release is still computing; one refused for its folder leaves the release computing.
    #[test]
    fn an_export_behind_another_tab_has_a_slow_release() {
        let (mut h, _, _, shown_y, _gate) = computing_release();
        let document = h.app.session.document_id.clone();
        put_behind(&mut h);
        h.app.preferences.agent_off_thread = true;
        let path = h.dir.join("arm.stl").to_string_lossy().into_owned();
        let mut export = json!({"document": document, "command": "file.export_stl", "params": {"path": path}, "allow_paths": 5});
        let refused = h.call_queued("engine.execute", export.clone()).0;
        assert_eq!(refused["ok"], false, "{refused}");
        assert!(h.app.docs.background_mut().next().unwrap().jobs.has_release(), "a refused request lands nothing");
        export.as_object_mut().unwrap().remove("allow_paths");
        let reply = h.call_queued("engine.execute", export).0;
        assert_eq!(reply["ok"], true, "{reply}");
        let mut read = solidcraft_engine::Session::default();
        read.execute("doc.open", &json!({"path": path})).unwrap();
        let top = read.world_state().unwrap().bodies.iter().map(|b| b.mesh().bounds().max.y).fold(f64::NEG_INFINITY, f64::max);
        assert!((top - shown_y).abs() < 1e-3, "{top} for {shown_y}");
    }

    /// A background sketch batch computed off the window thread lands a slow drag release first so
    /// the worker builds on the landed part position, not the pre-drag design (#40974).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_background_sketch_batch_lands_a_slow_release_first() {
        let (mut h, end, _, shown_y, _gate) = computing_release();
        let arm = occurrence(&h, "Arm");
        put_behind(&mut h);
        h.app.apply_off_thread = Some(std::time::Duration::ZERO);
        h.app.preferences.agent_off_thread = true;
        let bg_tab = h.app.docs.background_mut().next().expect("background slot").tab;
        let payload = json!({
            "commands": [
                {"command": "sketch.create", "params": {"plane": "XY", "name": "AfterLand"}},
                {"command": "sketch.line", "params": {"points": [[0, 0], [10, 0]], "infer": false}},
                {"command": "sketch.finish", "params": {}}
            ]
        });
        let (req, reply) = crate::control::ControlRequest::new("engine.batch", payload);
        h.app.docs.slot_for_tab_mut(bg_tab).unwrap().jobs.chat_jobs.held.push_back(req);
        h.app.drain_background_chat_jobs(&h.ctx);
        assert!(!h.app.docs.slot_for_tab(bg_tab).unwrap().jobs.has_release(), "slow release landed before offloading the sketch batch");
        if let Some(job) = h.app.docs.slot_for_tab_mut(bg_tab).and_then(|s| s.jobs.chat_jobs.job.as_mut()) {
            let res = job.done.recv().expect("worker finished");
            let (tx, done) = std::sync::mpsc::channel();
            tx.send(res).unwrap();
            job.done = done;
        }
        h.app.poll_control_jobs(&h.ctx);
        let got = reply.try_recv().expect("background sketch batch finished");
        assert_eq!(got["ok"], true, "{got}");
        assert!(got["result"]["failed"].is_null(), "{got}");
        let slot = h.app.docs.slot_for_tab(bg_tab).unwrap();
        assert!(slot.session.doc.features.iter().any(|f| f.name == "AfterLand"), "sketch created");
        let top = slot.session.world_state().unwrap().bodies.iter().map(|b| b.mesh().bounds().max.y).fold(f64::NEG_INFINITY, f64::max);
        assert!((top - shown_y).abs() < 1e-3, "{top} for {shown_y}");
        assert!(apply_point(&joints::occurrence_world(&slot.session.doc, arm), end).dist(end) > 1.0);
    }

    /// What an agent or a host takes of the shown design has the part where it was let go too: an
    /// export computed off the window thread, and the design's own text.
    #[test]
    fn an_export_of_the_shown_design_has_a_slow_release() {
        for off_thread in [true, false] {
            let (mut h, _, _, shown_y, gate) = computing_release();
            gate.send(()).unwrap();
            h.app.preferences.agent_off_thread = off_thread;
            let path = h.dir.join("arm.stl").to_string_lossy().into_owned();
            let export = json!({"command": "file.export_stl", "params": {"path": path}, "animate": false});
            let reply = h.call_queued("engine.execute", export).0;
            assert_eq!(reply["ok"], true, "{reply}");
            let mut read = solidcraft_engine::Session::default();
            read.execute("doc.open", &json!({"path": path})).unwrap();
            let top = read.world_state().unwrap().bodies.iter().map(|b| b.mesh().bounds().max.y).fold(f64::NEG_INFINITY, f64::max);
            assert!((top - shown_y).abs() < 1e-3, "off the window thread {off_thread}: {top} for {shown_y}");
        }
        let (mut h, end, _, _, gate) = computing_release();
        gate.send(()).unwrap();
        let arm = occurrence(&h, "Arm");
        let reply = h.call_queued("document.export", json!({})).0;
        let design = solidcraft_engine::io::read_design(reply["result"]["text"].as_str().unwrap().as_bytes()).unwrap();
        assert!(apply_point(&joints::occurrence_world(&design, arm), end).dist(end) > 1.0, "the design's text");
    }

    /// An export its caller may not write lands nothing, on the shown design or behind another tab,
    /// and neither does Propagate Changes, which reads the designs as they are on disk.
    #[test]
    fn a_refused_export_or_a_propagation_leaves_a_slow_release_computing() {
        for (off_thread, behind) in [(true, false), (false, false), (true, true), (false, true)] {
            let (mut h, _, _, _, gate) = computing_release();
            // Landing it would wait for its computation: let go in the end, so that this fails then.
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(60));
                drop(gate);
            });
            h.app.preferences.agent_off_thread = off_thread;
            let document = h.app.session.document_id.clone();
            let inside = h.dir.join("inside");
            std::fs::create_dir_all(&inside).unwrap();
            if behind {
                put_behind(&mut h);
            }
            let computing =
                |h: &mut Harness| if behind { h.app.docs.background_mut().next().unwrap().jobs.has_release() } else { h.app.released.is_some() };
            let path = h.dir.join("arm.stl").to_string_lossy().into_owned();
            let call =
                json!({"document": document, "command": "file.export_stl", "params": {"path": path}, "allow_paths": [inside], "animate": false});
            let request = |params: Value| crate::ControlRequest::new("engine.execute", params);
            // Sent without waiting: on the window thread it is held until the release is in.
            let (tx, rx) = std::sync::mpsc::channel();
            h.app.control_rx = Some(rx);
            let (req, reply) = request(call);
            tx.send(req).unwrap();
            let case = format!("off the window thread {off_thread}, behind {behind}");
            let answer = (0..300).find_map(|_| {
                h.frame();
                std::thread::sleep(std::time::Duration::from_millis(1));
                reply.try_recv().ok()
            });
            if let Some(answer) = answer {
                assert_eq!(answer["ok"], false, "{case}: {answer}");
            }
            assert!(computing(&mut h), "{case}: a refused export");
            if off_thread {
                let part = inside.join("part.sc").to_string_lossy().into_owned();
                let call = json!({"document": document, "command": "assembly.propagate", "params": {"path": part, "root": inside}, "animate": false});
                let (req, reply) = request(call);
                tx.send(req).unwrap();
                assert!((0..3000).any(|_| {
                    h.frame();
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    reply.try_recv().is_ok()
                }));
                assert!(computing(&mut h), "{case}: a propagation");
            }
        }
    }

    /// The design's text asked for while a file dialog holds the release waits for both.
    #[test]
    fn the_designs_text_waits_for_a_slow_release_a_file_dialog_holds() {
        let (mut h, end, _, _, gate) = computing_release();
        gate.send(()).unwrap();
        let mut left = 50;
        h.app.services.pick_save = Some(Box::new(move |_, _| {
            Box::pin(std::future::poll_fn(move |cx| {
                left -= 1;
                if left <= 0 {
                    return std::task::Poll::Ready(None);
                }
                cx.waker().wake_by_ref();
                std::task::Poll::Pending
            }))
        }));
        h.app.pick_save("arm.sc", &["sc"], |_, _| {});
        assert!(h.app.file_picker_busy(), "the dialog is open");
        let arm = occurrence(&h, "Arm");
        let reply = h.call_queued("document.export", json!({})).0;
        let design = solidcraft_engine::io::read_design(reply["result"]["text"].as_str().unwrap().as_bytes()).unwrap();
        assert!(apply_point(&joints::occurrence_world(&design, arm), end).dist(end) > 1.0);
    }

    /// An Undo waiting to take back a release that is then refused or cancelled has nothing to take
    /// back: the edit before it stays.
    #[test]
    fn undo_of_a_slow_release_that_never_lands_leaves_the_edit_before_it() {
        for cancelled in [false, true] {
            let (mut h, end, _, _, gate) = computing_release();
            // The design changed meanwhile, so the release runs again, with the parameters below.
            run(&mut h, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
            let undo = h.app.session.undo.len();
            crate::toolbar::FileAction::Undo.run(&mut h.app);
            assert_eq!(h.app.deferred_queue.len(), 1, "the undo waits");
            if cancelled {
                // In the operations panel, which cancels that row alone.
                let release = h.app.released.as_ref().unwrap().serial;
                crate::operations::cancel(&mut h.app, &format!("history:{release}")).unwrap();
            } else {
                h.app.released.as_mut().unwrap().params = json!({"occurrence": u64::MAX});
            }
            for _ in 0..3 {
                // Nobody may be waiting any more.
                let _ = gate.send(());
            }
            settle(&mut h);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while h.app.deferred.is_some() || !h.app.deferred_queue.is_empty() {
                assert!(std::time::Instant::now() < deadline, "the undo did not end");
                std::thread::sleep(std::time::Duration::from_millis(1));
                h.frame();
            }
            assert!(arm_at(&h, end).dist(end) < 1e-9, "cancelled {cancelled}: the arm went back");
            assert_eq!((h.app.session.undo.len(), h.app.session.redo.len()), (undo, 0), "cancelled {cancelled}");
            assert!(h.app.session.doc.params.iter().any(|p| p.name == "width"), "cancelled {cancelled}");
        }
    }

    /// Save All says that a release behind another tab was refused, after what it saved.
    #[test]
    fn a_save_all_says_a_slow_release_behind_was_refused() {
        for by_command in [false, true] {
            let (mut h, _, _, _, _gate) = computing_release();
            let path = h.dir.join("arm.sc");
            h.app.session.path = Some(path.to_string_lossy().into_owned());
            h.app.released.as_mut().unwrap().params = json!({"occurrence": u64::MAX});
            put_behind(&mut h);
            if by_command {
                h.app.run("file.save_all", json!({})).unwrap();
            } else {
                assert!(crate::save_job::start_all(&mut h.app), "a save is under way");
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
                while h.app.saving.is_some() {
                    assert!(std::time::Instant::now() < deadline, "the save did not end");
                    std::thread::sleep(std::time::Duration::from_millis(1));
                    h.frame();
                }
            }
            assert!(path.exists(), "by command {by_command}: the design is saved");
            let (said, _, error) = h.app.status.clone().unwrap();
            assert!(error, "by command {by_command}: {said}");
        }
    }

    /// An agent's Save All leaves a design outside its folders alone: its release goes on
    /// computing, and can still be cancelled.
    #[test]
    fn a_save_all_leaves_a_slow_release_outside_its_folders_computing() {
        let (mut h, _, _, _, _gate) = computing_release();
        let outside = h.dir.join("outside");
        let inside = h.dir.join("inside");
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::create_dir_all(&inside).unwrap();
        h.app.session.path = Some(outside.join("arm.sc").to_string_lossy().into_owned());
        h.app.session.mark_saved();
        put_behind(&mut h);
        let mut save = json!({"command": "file.save_all", "params": {}, "allow_paths": [inside]});
        let reply = h.call_queued("engine.execute", save.clone()).0;
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(h.app.docs.background_mut().next().unwrap().jobs.has_release(), "left computing");
        save["allow_paths"] = json!([outside]);
        let reply = h.call_queued("engine.execute", save).0;
        assert_eq!(reply["result"]["saved_count"], 1, "{reply}");
        assert!(!h.app.docs.background_mut().next().unwrap().jobs.has_release());
    }

    /// The copy kept when no file dialog can be made has the part where it was let go, for the
    /// design shown and one behind it, and so does the copy left by Don't Save.
    #[test]
    fn the_copy_kept_without_a_dialog_has_a_slow_release() {
        for (behind, later) in [(false, false), (true, false), (false, true)] {
            let name = format!("behind {behind}, let go after the dialog failed {later}");
            let arm = hinged_arm();
            let recovery = arm.0.dir.join("kept");
            let (mut h, end, _, _, gate) = if later {
                let mut arm = arm;
                crate::recovery_ui::start(&mut arm.0.app, &recovery, std::time::Duration::ZERO);
                fail_to_save(&mut arm.0);
                computing_release_of(arm)
            } else {
                let mut release = computing_release_of(arm);
                crate::recovery_ui::start(&mut release.0.app, &recovery, std::time::Duration::ZERO);
                release
            };
            gate.send(()).unwrap();
            if behind {
                put_behind(&mut h);
            }
            if later {
                let uid = h.app.session.uid;
                assert!(crate::recovery_ui::settle_kept_copy(&mut h.app, uid));
            } else {
                fail_to_save(&mut h);
            }
            let arms: Vec<_> = crate::recovery_ui::kept_copies(&h.app)
                .into_iter()
                .filter_map(|doc| {
                    let arm = doc.find_component("Arm").and_then(|c| doc.occurrence_of(c)).map(|o| o.id)?;
                    Some(apply_point(&joints::occurrence_world(&doc, arm), end))
                })
                .collect();
            assert_eq!(arms.len(), 1, "{name}");
            assert!(arms[0].dist(end) > 1.0, "{name}: the arm's end at {:?}", arms[0]);
        }
    }

    /// Save As where the system can't make its dialog.
    fn fail_to_save(h: &mut Harness) {
        h.app.services.pick_save = Some(Box::new(|_, _| panic!("unexpected NULL returned from +[NSSavePanel savePanel]")));
        h.app.pick_save("arm.sc", &["sc"], |_, path| assert!(path.is_none()));
    }

    /// A release still computing marks the design unsaved in its window's title, as in its tab.
    #[test]
    fn a_slow_release_marks_the_window_title_unsaved() {
        let (mut h, _, _, _, _gate) = computing_release();
        h.app.session.mark_saved();
        assert!(crate::documents::tabs_info(&h.app)[0].1);
        h.app.window_title = Default::default();
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| crate::documents::sync_window_title(&mut h.app, ui.ctx()));
        output.textures_delta.clear();
        let titled =
            output.viewport_output.values().flat_map(|v| &v.commands).any(|c| matches!(c, egui::ViewportCommand::Title(t) if t.contains(" *")));
        assert!(titled, "{:?}", output.viewport_output.values().map(|v| &v.commands).collect::<Vec<_>>());
    }

    /// Drag modes which commit each frame have no scratch pose. A caller follows the committed
    /// state there, and the existing drag still keeps one Undo step. (Contact sets on, and
    /// this test's thread runs their drags on the design.)
    #[test]
    fn a_committed_drag_reports_no_scratch_joint_pose() {
        contact_drags_on_the_design();
        let (mut h, end, a, b) = hinged_arm();
        run(&mut h, "contact.enable_sets", json!({}));
        let before = read_pose(&mut h);
        let design = h.app.session.doc.clone();
        let undo = h.app.session.undo.len();
        press_and_move(&mut h, a, b);
        let current = read_pose(&mut h);
        assert!(current["pose"].is_null(), "{current}");
        assert_eq!(current["busy"], false);
        assert!(current["revision"].as_u64().unwrap() > before["revision"].as_u64().unwrap());
        assert!(!std::sync::Arc::ptr_eq(&design, &h.app.session.doc));
        assert!(arm_at(&h, end).dist(end) > 1.0, "the design already holds the moved arm");
        assert_eq!(h.app.session.undo.len(), undo + 1);
        release(&mut h, b);
        assert!(read_pose(&mut h)["pose"].is_null());
        assert_eq!(h.app.session.undo.len(), undo + 1);
        run(&mut h, "edit.undo", json!({}));
        assert!(arm_at(&h, end).dist(end) < 1e-9);
    }

    #[test]
    fn saved_route_follows_uncommitted_joint_drag_frames() {
        let (mut h, end, a, b) = hinged_arm();
        let fixed = [0.0_f32, -20.0, 12.0];
        run(
            &mut h,
            "route.create",
            json!({"anchors": [
                {"occurrence": "Base", "point": fixed},
                {"occurrence": "Arm", "point": [end.x, end.y, end.z]}
            ]}),
        );
        let drawn_end = |h: &Harness| {
            let scene = crate::viewport::build_highlight(&h.app);
            scene
                .overlay
                .as_chunks::<{ crate::gpu::LINE_SIZE }>()
                .0
                .iter()
                .find_map(|line| {
                    let read = |i: usize| f32::from_le_bytes(line[4 * i..4 * i + 4].try_into().unwrap());
                    ([read(0), read(1), read(2)] == fixed).then(|| Vec3::new(read(3).into(), read(4).into(), read(5).into()))
                })
                .expect("the viewport draws the cable from its fixed anchor")
        };
        assert!(drawn_end(&h).dist(end) < 1e-6);
        let key = crate::viewport::highlight_key(&h.app);
        let doc = h.app.session.doc.clone();
        press_and_move(&mut h, a, b);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the frame is shown, not installed in the document");
        assert!(drawn_end(&h).dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5);
        assert_ne!(crate::viewport::highlight_key(&h.app), key, "the viewport must not reuse the old line");
        escape(&mut h);
        assert!(drawn_end(&h).dist(end) < 1e-6, "cancelling the drag restores the line too");
        release(&mut h, b);
    }

    /// #6325: Escape in a drag leaves the design as it was, with no undo step.
    #[test]
    fn escape_cancels_a_joint_drag() {
        let (mut h, end, a, b) = hinged_arm();
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        let before = shown_arm_reach(&h);
        press_and_move(&mut h, a, b);
        assert!((shown_arm_reach(&h) - before).abs() > 10.0, "the arm is shown turned while dragged");
        escape(&mut h);
        assert!(h.app.viewport.joint_drag.is_none() && h.app.session.drag_preview.is_none());
        assert!((shown_arm_reach(&h) - before).abs() < 1e-9, "the view shows the arm back where it was");
        release(&mut h, b);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the release after Escape changes nothing");
        assert_eq!(h.app.session.undo.len(), undo);
        assert!(arm_at(&h, end).dist(end) < 1e-9);
    }

    /// #6325: a change to the design from elsewhere mid-drag (undo) ends the drag: its frame is no
    /// longer shown, and the release applies nothing.
    #[test]
    fn a_design_changed_mid_drag_ends_the_drag() {
        let (mut h, end, a, b) = hinged_arm();
        press_and_move(&mut h, a, b);
        run(&mut h, "edit.undo", json!({}));
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        assert!(h.app.session.drag_moves().is_empty(), "the frame is for the design before the undo");
        h.app.synthetic.push(egui::Event::PointerMoved(a));
        play(&mut h);
        assert!(h.app.viewport.joint_drag.is_none());
        release(&mut h, b);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc) && h.app.session.undo.len() == undo, "the release applies nothing");
        assert!(arm_at(&h, end).dist(end) < 1e-9);
    }

    /// Undo during a drag whose frames run on the design (contact sets on, with
    /// [`super::ON_THE_DESIGN`] set) takes the drag back and ends it. Each frame of such a drag
    /// takes its own undo step off the top of the history and puts it back; after the undo the step
    /// on top is the edit made before the drag, and the next frame used to fold the drag into it,
    /// so one more undo took back that edit and the drag together. Now the drag ends, and that edit
    /// keeps its own undo step. The edit before the drag is a new parameter, or hiding the hinge,
    /// which leaves the design as it was: its undo step goes back to the same design as the drag's.
    #[test]
    fn undo_during_a_drag_on_the_design_leaves_the_edit_before_it_alone() {
        for hide in [false, true] {
            undo_during_a_drag_on_the_design_after(hide);
        }
    }

    fn undo_during_a_drag_on_the_design_after(hide: bool) {
        contact_drags_on_the_design();
        let (mut h, end, a, b) = hinged_arm();
        run(&mut h, "contact.enable_sets", json!({"enabled": true}));
        let (design, shown_before) = (h.app.session.doc.clone(), h.app.session.visibility.clone());
        if hide {
            run(&mut h, "browser.visibility", json!({"items": ["Hinge"], "visible": false}));
            assert!(std::sync::Arc::ptr_eq(&design, &h.app.session.doc), "hiding leaves the design as it was");
            assert_ne!(h.app.session.visibility, shown_before, "the hinge is hidden");
        } else {
            run(&mut h, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
        }
        h.frames(2);
        let (before, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        press_and_move(&mut h, a, b);
        assert!(shown(&h).is_none() && h.app.viewport.joint_drag.is_some(), "the drag's frames run on the design");
        assert!(arm_at(&h, end).dist(end) > 10.0, "the arm turned: {:?}", arm_at(&h, end));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        run(&mut h, "edit.undo", json!({}));
        assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc), "the undo took the drag back");
        // The pointer goes on moving, the button still held, and is let go halfway back.
        let halfway = b + (a - b) * 0.5;
        h.app.synthetic.extend((1..=6).map(|k| egui::Event::PointerMoved(b + (a - b) * (k as f32 / 12.0))));
        play(&mut h);
        release(&mut h, halfway);
        assert_eq!(h.app.session.undo.len(), undo, "no undo step was added after the undo");
        // A drag going on after the undo moved the arm inside the earlier edit's undo step.
        assert!(arm_at(&h, end).dist(end) < 1e-9, "nothing moved the arm after the undo ({hide}): {:?}", arm_at(&h, end));
        assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc), "nor changed the design");
        assert!(h.app.viewport.joint_drag.is_none(), "the undo ended the drag");
        run(&mut h, "edit.undo", json!({}));
        assert!(!h.app.session.doc.params.iter().any(|p| p.name == "width"), "the next undo takes back that edit ({hide})");
        assert_eq!(h.app.session.visibility, shown_before, "the next undo takes back that edit ({hide})");
        assert!(arm_at(&h, end).dist(end) < 1e-9, "and only that edit ({hide}): {:?}", arm_at(&h, end));
    }

    /// The slot of body `name` in the motion table (0: none).
    fn slot_of(h: &Harness, name: &str) -> u32 {
        h.app.viewport.palette.lock().unwrap().slots(name).map_or(0, |s| s.motion)
    }

    /// W73: a weld bead on a dragged part keeps its texture. The frames of the drag move the arm's
    /// bodies on the GPU without building the scene again, so each triangle of the bead's picture
    /// names the bead's own slot in the motion table, which the drag moves.
    #[test]
    fn a_drag_moves_a_weld_bead_s_texture_with_its_part() {
        let (mut h, _, a, b) = hinged_arm();
        run(&mut h, "assemble.finish", json!({}));
        let arm = h.app.session.doc.find_component("Arm").expect("the arm");
        run(&mut h, "component.activate", json!({"component": arm}));
        run(&mut h, "solid.box", json!({"length": 30, "width": 2, "height": 10, "corner": [10, -1, 10], "operation": "new", "body_name": "Rib"}));
        let state = h.app.session.world_state().unwrap();
        // The arm's top and the rib's side: the fillet weld lies between them.
        let face = |n: [f64; 3], p: [f64; 3]| {
            let mut faces = state.bodies.iter().flat_map(|b| (0..b.body.face_count()).map(move |f| (b, f)));
            let (body, index) = faces
                .find(|(b, f)| b.body.face_square_level(*f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
                .expect("the face");
            json!({"face": p, "body": body.name, "index": index})
        };
        let line = [face([0.0, 0.0, 1.0], [25.0, -2.0, 10.0]), face([0.0, -1.0, 0.0], [25.0, -1.0, 15.0])];
        run(&mut h, "weld.create", json!({"weld_type": "fillet", "process": "135", "size": {"a": 1}, "picks": {"line": line}}));
        // As a body, the bead can be one of the arm's.
        let made = run(&mut h, "weld.to_bodies", json!({}));
        let bead = made["converted"][0]["body"].as_str().expect("the bead's body").to_string();
        run(&mut h, "component.move_bodies", json!({"bodies": [bead], "component": arm}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "assemble.begin", json!({}));
        h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        h.app.viewport.suspend_refinement = true;
        h.frames(2);
        let slots = |h: &Harness| -> Vec<u32> {
            crate::viewport::build_scene(&h.app).images.iter().filter(|i| i.tiled).flat_map(|i| i.moved_by.clone()).collect()
        };
        let slot = slot_of(&h, &bead);
        assert_ne!(slot, 0, "the bead has a slot in the motion table");
        let named = slots(&h);
        assert!(!named.is_empty() && named.iter().all(|s| *s == slot), "every triangle of its picture names it: {named:?}, not {slot}");
        press_and_move(&mut h, a, b);
        h.frames(1);
        let motions = crate::viewport::joint_motions::motions(&h.app);
        assert_eq!(motions.len(), 3, "the arm, the rib and the bead move on the GPU");
        assert_ne!(motions.of(slot), solidcraft_viewport_gpu::view::UNMOVED, "the bead, and its picture with it");
        release(&mut h, b);
    }

    /// A part moved on the GPU by a joint drag is not drawn from a plan that is fine in one box alone
    /// (#42225 review): the view looks at it where the drag began, and the motion brings the rest of it
    /// into the picture. Before the drag the same view keeps the plan, whose box holds all it shows.
    #[test]
    fn a_part_moved_by_its_joint_is_drawn_at_the_chosen_level() {
        let (mut h, _, a, b) = hinged_arm();
        h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        h.app.viewport.suspend_refinement = true;
        h.frames(2);
        let q = solidcraft_engine::doc::display_quality::DisplayQuality::Fine;
        let world = crate::open_meshing::shown_world(&h.app);
        let arm = world.bodies.iter().find(|b| b.mesh_bounds().max.x > 50.0).expect("the arm");
        h.app.viewport.lod.lock().unwrap().force_part(arm, &arm.mesh_bounds());
        let rect = h.app.viewport.rect.expect("a view");
        let left = |h: &mut Harness| {
            // Close up, so that the view shows a part of the arm.
            let distance = std::mem::replace(&mut h.app.cam.distance, 20.0);
            let proj = crate::viewport::projection(&h.app, rect);
            crate::viewport::leave_coarser_rests(&mut h.app, &proj, rect, q);
            h.app.cam.distance = distance;
            h.app.viewport.lod.lock().unwrap().coarser_rests(q).len()
        };
        assert_eq!(left(&mut h), 1, "nothing moves: its box holds all that is seen");
        press_and_move(&mut h, a, b);
        h.frames(1);
        assert_eq!(crate::viewport::joint_motions::moved_bodies(&h.app).len(), 1, "the arm is moved on the GPU");
        assert_eq!(left(&mut h), 0, "moved off the box");
    }

    /// #6325: on a GPU viewport the frames of a drag move the arm on the GPU. The world shown
    /// stays the one the drag began on (nothing is placed again, and no scene is built again),
    /// the arm's motion puts it where the frame's solve has it, the view's extent follows it, and
    /// the release draws the design as it then is. A whole part selected still moves that way:
    /// its highlight is the model's own triangles drawn again, which move with it. A face lit
    /// on the moving part, and Wireframe, draw the frame from the world.
    #[test]
    fn a_drag_moves_its_part_on_the_gpu() {
        let (mut h, end, a, b) = hinged_arm();
        h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        // Refinement follows the wall clock: once the camera has rested, a finer step can be
        // swapped in at any frame, a slow machine's drag frames too. That changes the scene's key
        // without the drag building anything, so it is held: this checks what the drag builds.
        h.app.viewport.suspend_refinement = true;
        h.frames(2);
        let before = crate::open_meshing::shown_world(&h.app);
        let arm = before.bodies.iter().find(|b| b.mesh().bounds().max.x > 50.0).map(|b| b.name.clone()).expect("the arm's body");
        let slot = slot_of(&h, &arm);
        assert_ne!(slot, 0, "the arm's body has a slot in the motion table");
        let scene = h.app.viewport.key;
        press_and_move(&mut h, a, b);
        h.frames(1);
        let shown = crate::open_meshing::shown_world(&h.app);
        assert!(std::sync::Arc::ptr_eq(&before, &shown), "the world shown is the one the drag began on");
        assert_eq!(h.app.viewport.key, scene, "and its model scene is not built again");
        // Nothing in the frame placed the design at the drag's frame: the sketch tracking guides
        // asked for the world every frame, outside a sketch too (#6325).
        h.frames(1);
        assert!(h.app.session.cached_world_state().is_none(), "a frame drawn by moving the bodies places nothing");
        let moved_to = |h: &Harness| {
            let motions = crate::viewport::joint_motions::motions(&h.app);
            (motions.len() == 1).then(|| {
                let m = motions.of(slot);
                let p = [end.x as f32, end.y as f32, end.z as f32];
                let at = [0, 1, 2].map(|r| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2] * p[2] + m[r][3]);
                Vec3::new(f64::from(at[0]), f64::from(at[1]), f64::from(at[2]))
            })
        };
        let at = moved_to(&h).expect("the arm's body alone is moved");
        assert!(at.dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "its motion puts the arm's end where the frame's solve has it: {at:?}");
        let bounds = crate::viewport::model_bounds(&h.app);
        assert!(bounds.max.y > 55.0 && bounds.max.x < 10.0, "the extent follows the arm: {bounds:?}");
        assert!(crate::viewport::joint_motions::ground(&h.app).is_some(), "and the ground under it");
        // The arm selected, as a body and as its part in the Browser: lit by its own triangles
        // drawn again, it is still moved on the GPU.
        let doc = h.app.session.doc.clone();
        let part = doc.find_component("Arm").and_then(|c| doc.occurrence_of(c)).map(|o| o.id).expect("the arm placed");
        for selected in [solidcraft_engine::Sel::Body { name: arm.clone() }, solidcraft_engine::Sel::Occurrence { path: vec![part] }] {
            h.app.session.selection = vec![selected.clone()];
            h.frames(1);
            assert!(moved_to(&h).is_some(), "{selected:?} selected: the arm is still moved on the GPU");
            assert!(std::sync::Arc::ptr_eq(&before, &crate::open_meshing::shown_world(&h.app)), "{selected:?}: nothing placed again");
        }
        // A face lit on the base, which stays, is where the world the drag began on has it: the
        // arm is still moved on the GPU, and the pick places nothing (the timeline asks at every
        // frame which feature made a picked face).
        let base = before.bodies.iter().find(|b| b.name != arm).map(|b| b.name.clone()).expect("the base's body");
        h.app.session.selection = vec![solidcraft_engine::Sel::Face { body: base, index: 0, point: end }];
        h.frames(2);
        assert!(moved_to(&h).is_some(), "a face lit on a body that stays leaves the arm moved on the GPU");
        assert!(h.app.session.cached_world_state().is_none(), "and places nothing");
        // A face lit on the moving arm is geometry of its own, built where the world has it: the
        // frame is drawn from the world.
        h.app.session.selection = vec![solidcraft_engine::Sel::Face { body: arm.clone(), index: 0, point: end }];
        h.frames(1);
        assert!(crate::viewport::joint_motions::motions(&h.app).is_empty(), "a face lit on the moving part draws the frame from the world");
        assert!(!std::sync::Arc::ptr_eq(&before, &crate::open_meshing::shown_world(&h.app)));
        h.app.session.selection.clear();
        h.frames(1);
        assert!(moved_to(&h).is_some(), "and moved on the GPU again without it");
        // Wireframe's outlines on curved surfaces are worked out from the world shown: so is the frame.
        let style = std::mem::replace(&mut h.app.ui.visual_style, 2);
        h.frames(1);
        assert!(crate::viewport::joint_motions::motions(&h.app).is_empty(), "Wireframe draws the frame from the world");
        h.app.ui.visual_style = style;
        h.frames(1);
        assert!(moved_to(&h).is_some(), "and the style it had moves the arm on the GPU again");
        release(&mut h, b);
        h.frames(1);
        assert!(
            h.app.viewport.joint_motions.is_none() && crate::viewport::joint_motions::motions(&h.app).is_empty(),
            "the release moves nothing on the GPU"
        );
    }

    /// #6325: on a device that sorts see-through surfaces on the CPU, a moving part with a face
    /// painted in an opaque colour of its own is still moved on the GPU (it is drawn as the body
    /// is); a face made see-through draws the frame from the world, sorted back to front.
    #[test]
    fn a_painted_face_moves_on_the_gpu_unless_it_is_see_through() {
        for (opacity, on_the_gpu) in [(1.0, true), (0.5, false)] {
            let (mut h, _, a, b) = hinged_arm();
            let arm = crate::open_meshing::shown_world(&h.app)
                .bodies
                .iter()
                .find(|b| b.mesh().bounds().max.x > 50.0)
                .map(|b| b.name.clone())
                .expect("the arm's body");
            run(&mut h, "appearance.assign", json!({"body": arm, "faces": [[30, 0, 10]], "color": "#cc2222", "opacity": opacity}));
            h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
                format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
                depth: None,
                samples: 1,
                tess: false,
                oit: false,
                edges: false,
            });
            h.frames(2);
            press_and_move(&mut h, a, b);
            h.frames(1);
            let moved = !crate::viewport::joint_motions::motions(&h.app).is_empty();
            assert_eq!(moved, on_the_gpu, "a face at opacity {opacity}: moved on the GPU {moved}");
            release(&mut h, b);
        }
    }

    /// A moving body in Wireframe by a style of its own draws the frame from the world, as the
    /// whole view's Wireframe does: its outlines are worked out where the world has it. With the
    /// bodies' styles switched off in the view it moves on the GPU again.
    #[test]
    fn a_moving_body_in_wireframe_alone_draws_the_frame_from_the_world() {
        for (use_styles, on_the_gpu) in [(true, false), (false, true)] {
            let (mut h, _, a, b) = hinged_arm();
            let arm = crate::open_meshing::shown_world(&h.app)
                .bodies
                .iter()
                .find(|b| b.mesh().bounds().max.x > 50.0)
                .map(|b| b.name.clone())
                .expect("the arm's body");
            run(&mut h, "body.visual_style", json!({"body": arm, "style": "wireframe"}));
            h.app.ui.use_body_styles = use_styles;
            h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
                format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
                depth: None,
                samples: 1,
                tess: false,
                oit: false,
                edges: false,
            });
            h.frames(2);
            press_and_move(&mut h, a, b);
            h.frames(1);
            let moved = !crate::viewport::joint_motions::motions(&h.app).is_empty();
            assert_eq!(moved, on_the_gpu, "the bodies' own styles used {use_styles}: moved on the GPU {moved}");
            release(&mut h, b);
        }
    }

    /// #6325: every part a frame moves is moved on the GPU, each by its own move, however many
    /// ways they move in: a frame that moves more occurrences moves their bodies too.
    #[test]
    fn every_part_a_frame_moves_is_moved_on_the_gpu() {
        let (mut h, _, a, b) = hinged_arm();
        let mut parts = Vec::new();
        for k in 0..6 {
            run(&mut h, "component.activate", json!({"component": "root"}));
            let o = run(&mut h, "component.create", json!({"name": format!("Bit {k}")}))["occurrence"].as_u64().expect("occurrence");
            run(&mut h, "solid.box", json!({"length": 1, "width": 1, "height": 1, "corner": [100 + 2 * k, 100, 0]}));
            parts.push(o);
        }
        // A part with no body: moved, it moves nothing on the GPU.
        run(&mut h, "component.activate", json!({"component": "root"}));
        parts.push(run(&mut h, "component.create", json!({"name": "Tag"}))["occurrence"].as_u64().expect("occurrence"));
        run(&mut h, "component.activate", json!({"component": "root"}));
        h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        h.frames(2);
        press_and_move(&mut h, a, b);
        h.frames(1);
        assert_eq!(crate::viewport::joint_motions::motions(&h.app).len(), 1, "the arm alone moves");
        // The frame moves each bit its own way too.
        let placed: Vec<_> = h.app.session.doc.occurrences.iter().filter(|o| parts.contains(&o.id)).map(|o| (o.id, o.transform)).collect();
        assert_eq!(placed.len(), 7);
        let frame = h.app.session.drag_preview.as_mut().expect("a frame");
        for (k, (id, mut moved)) in placed.into_iter().enumerate() {
            moved[3][2] += 1.0 + k as f64;
            frame.moves.insert(id, moved);
        }
        // Followed as the view follows a frame (a whole frame would solve the drag again, and
        // its frame moves the arm alone).
        crate::viewport::joint_motions::follow(&mut h.app);
        let motions = crate::viewport::joint_motions::motions(&h.app);
        assert_eq!(motions.len(), 7, "the arm and the six bits, each moved; the part without a body moves nothing");
        assert!(crate::viewport::joint_motions::world(&h.app).is_some(), "the world shown is the one the drag began on");
        release(&mut h, b);
    }

    /// The arm of [`hinged_arm`] with a grounded blocker in its way an eighth of a turn round.
    fn blocked_arm() -> (Harness, Vec3, egui::Pos2, egui::Pos2) {
        let (mut h, end, a, b) = hinged_arm();
        let blocker = run(&mut h, "component.create", json!({"name": "Blocker"}))["occurrence"].as_u64().expect("occurrence");
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [25, 25, 5]}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "occurrence.ground", json!({"occurrence": blocker, "grounded": true}));
        h.app.viewport.gpu = Some(crate::gpu::GpuTarget {
            format: egui_wgpu::wgpu::TextureFormat::Rgba8Unorm,
            depth: None,
            samples: 1,
            tess: false,
            oit: false,
            edges: false,
        });
        h.frames(2);
        (h, end, a, b)
    }

    /// A drag of the arm from `a` to `b` whose frames must run on the design, as every drag did
    /// before #6325: nothing is shown ahead of the design or moved on the GPU, each frame moves
    /// the design, the whole drag is one undo step, and Escape ends it where it is, as letting go
    /// does. Returns where the arm's end is after the release.
    fn drag_on_the_design(h: &mut Harness, end: Vec3, a: egui::Pos2, b: egui::Pos2) -> Vec3 {
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        press_and_move(h, a, b);
        assert!(h.app.viewport.joint_drag.is_some(), "the drag moves the arm");
        assert!(shown(h).is_none() && h.app.session.drag_preview.is_none(), "its frames are not shown ahead of the design");
        assert!(super::began_on(&h.app).is_none() && crate::viewport::joint_motions::motions(&h.app).is_empty(), "nor moved on the GPU");
        assert!(!std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "each frame moves the design");
        let dragged = arm_at(h, end);
        assert!(dragged.dist(end) > 10.0, "the arm turned: {dragged:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step while it is dragged");
        escape(h);
        assert!(h.app.viewport.joint_drag.is_none(), "Escape ends such a drag, as it did before");
        assert!(arm_at(h, end).dist(dragged) < 1e-9, "and leaves the arm where the drag has it");
        assert_eq!(h.app.session.undo.len(), undo + 1, "with its one undo step");
        release(h, b);
        assert!(arm_at(h, end).dist(dragged) < 1e-9, "the release after it changes nothing");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        arm_at(h, end)
    }

    /// #14682 with #6325: with contact sets on, only `joint.reach` itself stops a drag where two
    /// parts touch; with [`super::ON_THE_DESIGN`] set each frame of such a drag runs it on the
    /// design, and the arm stops at the blocker in its way. Without the contact set the same drag
    /// is shown in frames and takes the arm past the blocker.
    #[test]
    fn a_drag_with_contact_sets_on_runs_its_frames_on_the_design() {
        contact_drags_on_the_design();
        let (mut h, end, a, b) = blocked_arm();
        press_and_move(&mut h, a, b);
        assert!(shown(&h).is_some(), "without contact sets the drag's frames are shown");
        release(&mut h, b);
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "and nothing stops the arm: {:?}", arm_at(&h, end));
        run(&mut h, "edit.undo", json!({}));
        run(&mut h, "contact.create", json!({"occurrences": ["Arm", "Blocker"]}));
        run(&mut h, "contact.enable_sets", json!({"enabled": true}));
        h.frames(2);
        let stopped = drag_on_the_design(&mut h, end, a, b);
        assert!(stopped.y > 10.0 && stopped.y < 40.0, "the arm turned up to the blocker, not through it: {stopped:?}");
    }

    /// The arm of [`blocked_arm`] in a contact set with the blocker, contact sets on.
    fn blocked_arm_in_contact() -> (Harness, Vec3, egui::Pos2, egui::Pos2) {
        let (mut h, end, a, b) = blocked_arm();
        run(&mut h, "contact.create", json!({"occurrences": ["Arm", "Blocker"]}));
        run(&mut h, "contact.enable_sets", json!({"enabled": true}));
        h.app.viewport.suspend_refinement = true;
        h.frames(2);
        (h, end, a, b)
    }

    /// With contact sets on, each frame of a drag runs `joint.reach` on the drag's own copy of the
    /// design, which stops the arm at the blocker, and is shown as the frames of a drag without
    /// them are: the design, its history and the model scene stay as they were, and the arm is
    /// moved on the GPU. The release takes the copy's design in one undo step, with the arm where
    /// the last frame showed it, and undo takes it back.
    #[test]
    fn a_drag_with_contact_sets_on_runs_its_frames_on_a_copy_and_moves_its_part_on_the_gpu() {
        let (mut h, end, a, b) = blocked_arm_in_contact();
        let (doc, undo, revision) = (h.app.session.doc.clone(), h.app.session.undo.len(), h.app.session.revision);
        let (scene, built) = (h.app.viewport.key, h.app.viewport.scenes_built);
        press_and_move(&mut h, a, b);
        assert!(checked(&h).is_some() && shown(&h).is_none(), "the frames run on the drag's copy");
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "a drag frame changes no design");
        assert_eq!((h.app.session.undo.len(), h.app.session.revision), (undo, revision), "nor the history");
        assert!(arm_at(&h, end).dist(end) < 1e-9, "the design keeps the arm where it was");
        let posed = posed_at(&h, "Arm", end);
        assert!(posed.y > 10.0 && posed.y < 40.0, "the frames turn the arm up to the blocker, not through it: {posed:?}");
        h.frames(1);
        assert_eq!(crate::viewport::joint_motions::motions(&h.app).len(), 1, "the arm is moved on the GPU");
        assert_eq!((h.app.viewport.key, h.app.viewport.scenes_built), (scene, built), "and no model scene is built again");
        release(&mut h, b);
        assert!(h.app.viewport.joint_drag.is_none() && h.app.session.drag_preview.is_none());
        assert!(arm_at(&h, end).dist(posed) < 1e-9, "the release leaves the arm where the last frame showed it: {:?}", arm_at(&h, end));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        assert!(!h.app.session.log.iter().any(|l| l.contains("Reach")), "frames are not echoed: {:?}", h.app.session.log);
        run(&mut h, "edit.undo", json!({}));
        assert!(arm_at(&h, end).dist(end) < 1e-9, "undo takes the drag back: {:?}", arm_at(&h, end));
    }

    /// With contact sets on, Escape cancels a drag as it does one without them: the design stays as
    /// it was, with no undo step.
    #[test]
    fn escape_cancels_a_drag_with_contact_sets_on() {
        let (mut h, end, a, b) = blocked_arm_in_contact();
        let (doc, undo) = (h.app.session.doc.clone(), h.app.session.undo.len());
        press_and_move(&mut h, a, b);
        assert!(posed_at(&h, "Arm", end).dist(end) > 10.0, "the arm is shown turned while dragged");
        escape(&mut h);
        assert!(h.app.viewport.joint_drag.is_none() && h.app.session.drag_preview.is_none());
        release(&mut h, b);
        assert!(std::sync::Arc::ptr_eq(&doc, &h.app.session.doc), "the release after Escape changes nothing");
        assert_eq!(h.app.session.undo.len(), undo);
        assert!(arm_at(&h, end).dist(end) < 1e-9);
    }

    /// With contact sets on, undo during a drag takes back the edit made before it, as it does for
    /// a drag without them, and ends the drag: the release applies nothing.
    #[test]
    fn undo_during_a_drag_with_contact_sets_on_takes_back_the_edit_before_it_and_ends_the_drag() {
        let (mut h, end, a, b) = hinged_arm();
        run(&mut h, "contact.enable_sets", json!({"enabled": true}));
        let before = h.app.session.doc.clone();
        run(&mut h, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
        h.frames(2);
        let undo = h.app.session.undo.len();
        press_and_move(&mut h, a, b);
        assert!(checked(&h).is_some(), "the frames run on the drag's copy");
        run(&mut h, "edit.undo", json!({}));
        assert!(!h.app.session.doc.params.iter().any(|p| p.name == "width"), "the undo takes back the edit before the drag");
        assert!(h.app.session.drag_moves().is_empty(), "the frame is for the design before the undo");
        h.app.synthetic.extend((1..=6).map(|k| egui::Event::PointerMoved(b + (a - b) * (k as f32 / 12.0))));
        play(&mut h);
        assert!(h.app.viewport.joint_drag.is_none(), "the undo ended the drag");
        release(&mut h, b);
        assert_eq!(h.app.session.undo.len(), undo - 1, "the release adds no undo step");
        assert!(std::sync::Arc::ptr_eq(&before, &h.app.session.doc), "nor changes the design");
        assert!(arm_at(&h, end).dist(end) < 1e-9);
    }

    /// A control client follows a drag with contact sets on as it follows one without them: the
    /// pose its copy reached, at the design's own revision, which the drag leaves as it is.
    #[test]
    fn a_control_reader_follows_a_drag_with_contact_sets_on() {
        let (mut h, end, a, b) = blocked_arm_in_contact();
        let hinge = h.app.session.doc.assembly.joints.iter().find(|joint| joint.name == "Hinge").map(|j| j.id).expect("the hinge");
        let before = read_pose(&mut h);
        assert!(before["pose"].is_null());
        press_and_move(&mut h, a, b);
        let reached = read_pose(&mut h);
        assert_eq!(reached["pose"]["source"], "joint.reach", "{reached}");
        assert_eq!(reached["revision"], before["revision"]);
        assert!(reached["error"].is_null());
        let angle = checked(&h).and_then(|ch| ch.frames.computed_doc().assembly.joints.iter().find(|j| j.id == hinge).map(|j| j.values[0]));
        let angle = angle.expect("the copy's hinge").to_degrees();
        assert!(angle.abs() > 10.0 && (observed_angle(&reached, hinge) - angle).abs() < 1e-6, "{reached} vs {angle}");
        release(&mut h, b);
        assert!(read_pose(&mut h)["pose"].is_null());
        assert!(arm_at(&h, end).dist(end) > 10.0, "the release moved the arm");
    }

    /// The same pointer moves end a drag with contact sets on in the same pose whether its frames
    /// run on the design ([`super::ON_THE_DESIGN`] set) or on the drag's copy, which runs the same
    /// command from the same design: the arm up to the blocker and back off it, the ball up to its
    /// block, and each with one contact check a frame, catching up with the pointer.
    #[test]
    fn a_drag_with_contact_sets_on_ends_where_it_does_on_the_design() {
        type Pose = (Vec<(u64, Vec<f64>)>, Vec<(u64, solidcraft_engine::doc::Mat)>);
        let pose = |h: &Harness| -> Pose {
            let doc = &h.app.session.doc;
            (doc.assembly.joints.iter().map(|j| (j.id, j.values.clone())).collect(), doc.occurrences.iter().map(|o| (o.id, o.transform)).collect())
        };
        let drag = |on_the_design: bool, ball: bool, checks: usize| -> Pose {
            super::ON_THE_DESIGN.with(|c| c.set(on_the_design));
            let (mut h, a, b) = if ball {
                let (h, _, a, b) = ball_beside_a_block();
                (h, a, b)
            } else {
                let (h, _, a, b) = blocked_arm_in_contact();
                (h, a, b)
            };
            super::CHECKS.with(|c| c.set(checks));
            let undo = h.app.session.undo.len();
            press_and_move(&mut h, a, b);
            assert_eq!(checked(&h).is_none(), on_the_design);
            // Back part of the way and on to the end again, in a few long moves.
            h.app.synthetic.extend([0.5_f32, 0.25, 0.75, 1.0].map(|k| egui::Event::PointerMoved(b + (a - b) * (1.0 - k) * 0.5)));
            while !h.app.synthetic.is_empty() || super::behind(&h.app) {
                h.frame();
            }
            release(&mut h, b);
            super::CHECKS.with(|c| c.set(super::FRAME_CHECKS));
            assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step ({on_the_design}, {ball}, {checks})");
            pose(&h)
        };
        for ball in [false, true] {
            for checks in [super::FRAME_CHECKS, 1] {
                let (old, new) = (drag(true, ball, checks), drag(false, ball, checks));
                assert_eq!(old, new, "the same end pose on the design and on the copy (ball {ball}, {checks} checks a frame)");
            }
        }
        super::ON_THE_DESIGN.with(|c| c.set(false));
    }

    /// An imported assembly holds its parts with thousands of rigid joints. They have no values
    /// for the release's `from`, so they leave a drag's frames shown: a gantry held by 2,332 of
    /// them ran each frame on the design and redrew every part, at four frames a second. More
    /// joints that can move than `from` takes still run the frames on the design.
    #[test]
    fn rigid_joints_past_the_reach_limit_leave_a_drags_frames_shown() {
        let (mut h, ..) = hinged_arm();
        let hinge = h.app.session.doc.assembly.joints[0].clone();
        let hinge = &hinge;
        let copies = |kind: joints::JointKind, from: u64| {
            (0..=solidcraft_engine::cmd::MAX_REACH_JOINTS as u64).map(move |i| joints::Joint {
                id: from + i,
                name: format!("Copy {i}"),
                kind,
                values: if kind == joints::JointKind::Rigid { Vec::new() } else { hinge.values.clone() },
                ..hinge.clone()
            })
        };
        let first = h.app.session.doc.assembly.joints.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        h.app.session.doc_mut().assembly.joints.extend(copies(joints::JointKind::Rigid, first));
        assert!(!super::on_the_design(&h.app), "rigid joints past the limit leave the frames shown");
        let next = first + solidcraft_engine::cmd::MAX_REACH_JOINTS as u64 + 1;
        h.app.session.doc_mut().assembly.joints.extend(copies(joints::JointKind::Revolute, next));
        assert!(super::on_the_design(&h.app), "joints that can move past the limit run the frames on the design");
    }

    /// With contact sets on, a frame checks a few positions for contact at most ([`super::FRAME_CHECKS`],
    /// one here): a pointer that jumps far ahead in one move takes the arm on over several frames
    /// with the pointer still, each asking to be drawn at once, until it stops at the blocker where a
    /// drag in small moves stops it, in one undo step that undo takes back. Here the frames run on
    /// the design ([`super::ON_THE_DESIGN`]).
    #[test]
    fn a_pointer_far_ahead_brings_the_arm_on_frame_by_frame_with_the_pointer_still() {
        contact_drags_on_the_design();
        pointer_far_ahead_brings_the_arm_on(true);
    }

    /// [`a_pointer_far_ahead_brings_the_arm_on_frame_by_frame_with_the_pointer_still`] with the
    /// frames run on the drag's copy of the design, as they are by default: the design stays as
    /// it was until the release, which takes the last frame's pose in one undo step.
    #[test]
    fn a_pointer_far_ahead_brings_the_arm_on_frame_by_frame_on_the_drags_copy() {
        pointer_far_ahead_brings_the_arm_on(false);
    }

    fn pointer_far_ahead_brings_the_arm_on(on_the_design: bool) {
        let (mut g, end, a, b) = blocked_arm();
        let start = arm_at(&g, end);
        run(&mut g, "contact.create", json!({"occurrences": ["Arm", "Blocker"]}));
        run(&mut g, "contact.enable_sets", json!({"enabled": true}));
        g.frames(2);
        let stopped = if on_the_design {
            drag_on_the_design(&mut g, end, a, b)
        } else {
            press_and_move(&mut g, a, b);
            assert!(checked(&g).is_some(), "the frames run on the drag's copy");
            release(&mut g, b);
            arm_at(&g, end)
        };
        let (mut h, ..) = blocked_arm();
        run(&mut h, "contact.create", json!({"occurrences": ["Arm", "Blocker"]}));
        run(&mut h, "contact.enable_sets", json!({"enabled": true}));
        h.frames(2);
        let undo = h.app.session.undo.len();
        super::CHECKS.with(|c| c.set(1));
        h.app.synthetic.push(egui::Event::PointerMoved(a));
        h.app.synthetic.push(egui::Event::PointerButton {
            pos: a,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        });
        h.app.synthetic.push(egui::Event::PointerMoved(b));
        while !h.app.synthetic.is_empty() {
            h.frame();
        }
        assert_eq!(checked(&h).is_none(), on_the_design, "the frames run on the design: {on_the_design}");
        let first = posed_at(&h, "Arm", end);
        assert!(super::behind(&h.app), "one check does not take the arm all the way: {first:?}");
        assert!(first.dist(start) > 1e-3 && first.dist(stopped) > 1.0, "the first frame goes part of the way: {first:?}");
        let mut frames = 1;
        while super::behind(&h.app) {
            h.frame();
            frames += 1;
            assert!(frames < 200, "the arm still trails the pointer after {frames} frames: {:?}", posed_at(&h, "Arm", end));
        }
        super::CHECKS.with(|c| c.set(super::FRAME_CHECKS));
        let there = posed_at(&h, "Arm", end);
        assert!(frames >= 3 && there.dist(stopped) < 1e-3, "after {frames} frames at {there:?}, a drag in small moves at {stopped:?}");
        if on_the_design {
            assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for its frames");
        } else {
            assert_eq!(h.app.session.undo.len(), undo, "its frames change no design");
            assert!(arm_at(&h, end).dist(start) < 1e-9, "the design keeps the arm where it was");
        }
        release(&mut h, b);
        assert!(arm_at(&h, end).dist(there) < 1e-9, "the release leaves the arm where the last frame put it");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        run(&mut h, "edit.undo", json!({}));
        assert!(arm_at(&h, end).dist(start) < 1e-9, "undo takes the whole drag back: {:?}", arm_at(&h, end));
    }

    /// A drag whose part trails the pointer goes on with the pointer still only while frames run: a
    /// view turned edge-on to the drag's plane runs none, so it stops asking to be drawn at once and
    /// leaves the arm where it is. Facing the plane again, the drag takes the arm on. So it is with
    /// the frames run on the design ([`super::ON_THE_DESIGN`] set) and on the drag's copy.
    #[test]
    fn a_drag_whose_plane_turns_edge_on_to_the_view_stops_asking_for_frames() {
        for on_the_design in [true, false] {
            super::ON_THE_DESIGN.with(|c| c.set(on_the_design));
            let way = if on_the_design { "on the design" } else { "on the copy" };
            let (mut h, end, a, b) = blocked_arm_in_contact();
            let start = arm_at(&h, end);
            super::CHECKS.with(|c| c.set(1));
            h.app.synthetic.push(egui::Event::PointerMoved(a));
            h.app.synthetic.push(egui::Event::PointerButton {
                pos: a,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            });
            h.app.synthetic.push(egui::Event::PointerMoved(b));
            while !h.app.synthetic.is_empty() {
                h.frame();
            }
            assert_eq!(checked(&h).is_none(), on_the_design);
            let first = posed_at(&h, "Arm", end);
            assert!(first.dist(start) > 1e-3, "the first frame moves the arm, {way}: {first:?}");
            assert!(super::behind(&h.app), "one check does not take the arm all the way, {way}: {first:?}");
            // The view turned a quarter turn down: its rays lie in the drag's plane, square to the
            // view the drag began in.
            let mut side = crate::viewport::projection(&h.app, h.app.viewport.rect.expect("a viewport"));
            side.cam.pitch -= std::f64::consts::FRAC_PI_2;
            let normal = h.app.viewport.joint_drag.as_ref().expect("the drag").normal;
            assert!(side.ray(b).1.dot(normal).abs() < 1e-9, "the turned view is edge-on to the drag's plane");
            super::to(&mut h.app, &side, b);
            assert!(!super::behind(&h.app), "a frame that cannot aim at the plane does not ask for another, {way}");
            let left = posed_at(&h, "Arm", end);
            assert!(left.dist(first) < 1e-9, "and leaves the arm where it was, {way}: {left:?}");
            h.frame();
            super::CHECKS.with(|c| c.set(super::FRAME_CHECKS));
            let on = posed_at(&h, "Arm", end);
            assert!(on.dist(first) > 1e-3, "facing the plane again, the drag takes the arm on, {way}: {on:?}");
            release(&mut h, b);
        }
        super::ON_THE_DESIGN.with(|c| c.set(false));
    }

    /// The ball of [`ball_on_socket`] (turned about its pivot, no limits) in a contact set with a
    /// grounded block beside it, seen from the top. Dragged by its top face along Y, it turns about
    /// the world's X axis, which is its joint's pitch alone, and its top edge meets the block some
    /// 15° round; the grab and the screen points of it and of 17 mm further along Y, some 40° round.
    fn ball_beside_a_block() -> (Harness, Vec3, egui::Pos2, egui::Pos2) {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.preferences.joint_drag_trackball = true;
        for (name, corner, size) in
            [("Socket", [-5, -5, -10], [10, 10, 10]), ("Ball", [-10, -10, 0], [20, 20, 20]), ("Block", [-10, 15, 10], [10, 5, 10])]
        {
            run(&mut h, "component.activate", json!({"component": "root"}));
            run(&mut h, "component.create", json!({"name": name}));
            run(&mut h, "solid.box", json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner}));
        }
        run(&mut h, "component.activate", json!({"component": "root"}));
        for name in ["Socket", "Block"] {
            let o = h.app.session.doc.find_component(name).and_then(|c| h.app.session.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
            run(&mut h, "occurrence.ground", json!({"occurrence": o, "grounded": true}));
        }
        let at = |o: &str| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
        run(&mut h, "joint.create", json!({"type": "ball", "a": at("Socket"), "b": at("Ball"), "flip": true, "name": "Ball joint"}));
        run(&mut h, "contact.create", json!({"occurrences": ["Ball", "Block"]}));
        run(&mut h, "contact.enable_sets", json!({"enabled": true}));
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.distance = 150.0;
        h.frames(3);
        let grab = Vec3::new(0.0, 8.0, 20.0);
        let (a, b) = (screen(&mut h, grab), screen(&mut h, grab + Vec3::new(0.0, 17.0, 0.0)));
        (h, grab, a, b)
    }

    /// Where the ball's point `local` (its own coordinates) is in the design.
    fn ball_at(h: &Harness, local: Vec3) -> Vec3 {
        let doc = &h.app.session.doc;
        let o = doc.find_component("Ball").and_then(|c| doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
        apply_point(&joints::occurrence_world(doc, o), local)
    }

    /// A part on a ball joint turns about its pivot by the pointer's move since the last frame.
    /// With contact sets on and one check a frame, a pointer that jumps far ahead in one move and
    /// is then held still turns the part on over several frames, each asking to be drawn at once,
    /// until it stops at the block where a drag in small moves stops it: the turn the first frame
    /// did not reach is not dropped, and the frames end. Here the frames run on the design
    /// ([`super::ON_THE_DESIGN`]).
    #[test]
    fn a_pointer_far_ahead_turns_a_part_on_a_ball_joint_on_frame_by_frame_with_the_pointer_still() {
        contact_drags_on_the_design();
        pointer_far_ahead_turns_the_ball_on(true);
    }

    /// The same with the frames run on the drag's copy of the design, as they are by default.
    #[test]
    fn a_pointer_far_ahead_turns_a_part_on_a_ball_joint_on_frame_by_frame_on_the_drags_copy() {
        pointer_far_ahead_turns_the_ball_on(false);
    }

    fn pointer_far_ahead_turns_the_ball_on(on_the_design: bool) {
        let corner = Vec3::new(10.0, 10.0, 20.0);
        let (mut g, grab, a, b) = ball_beside_a_block();
        press_and_move(&mut g, a, b);
        assert!(g.app.viewport.joint_drag.as_ref().is_some_and(|d| d.pivot.is_some()), "the ball turns about its pivot");
        assert_eq!(checked(&g).is_none(), on_the_design, "the frames run on the design: {on_the_design}");
        release(&mut g, b);
        let stopped = (ball_at(&g, grab), ball_at(&g, corner));
        assert!(stopped.1.y > 13.0 && stopped.1.y < 15.0 + 1e-6, "a drag in small moves turns the ball up to the block: {stopped:?}");
        let (mut h, ..) = ball_beside_a_block();
        super::CHECKS.with(|c| c.set(1));
        h.app.synthetic.push(egui::Event::PointerMoved(a));
        h.app.synthetic.push(egui::Event::PointerButton {
            pos: a,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        });
        h.app.synthetic.push(egui::Event::PointerMoved(b));
        while !h.app.synthetic.is_empty() {
            h.frame();
        }
        let first = posed_at(&h, "Ball", corner);
        assert!(super::behind(&h.app), "one check does not take the ball all the way: {first:?}");
        assert!(first.dist(corner) > 1e-3 && first.dist(stopped.1) > 0.5, "the first frame goes part of the way: {first:?}");
        let mut frames = 1;
        while super::behind(&h.app) {
            h.frame();
            frames += 1;
            assert!(frames < 200, "the ball still trails the pointer after {frames} frames: {:?}", posed_at(&h, "Ball", corner));
        }
        super::CHECKS.with(|c| c.set(super::FRAME_CHECKS));
        let there = (posed_at(&h, "Ball", grab), posed_at(&h, "Ball", corner));
        assert!(
            frames >= 3 && there.0.dist(stopped.0) < 1e-3 && there.1.dist(stopped.1) < 1e-3,
            "after {frames} frames at {there:?}, a drag in small moves at {stopped:?}"
        );
        release(&mut h, b);
        assert!(ball_at(&h, corner).dist(there.1) < 1e-9, "the release leaves the ball where the last frame put it");
    }

    /// While the view shows a move not captured yet (`occurrence.move` with `capture: false`, an
    /// exploded view that leaves the dragged part in place), shown frames would solve from where
    /// the design has the parts, not where the view shows them. A drag begun then runs its frames
    /// on the design, as it did before #6325, and the move shown stays.
    #[test]
    fn a_drag_over_a_move_not_captured_runs_its_frames_on_the_design() {
        let (mut h, end, a, b) = blocked_arm();
        let doc = &h.app.session.doc;
        let blocker = doc.find_component("Blocker").and_then(|c| doc.occurrence_of(c)).map(|o| o.id).expect("the blocker");
        run(&mut h, "occurrence.ground", json!({"occurrence": blocker, "grounded": false}));
        run(&mut h, "occurrence.move", json!({"occurrence": blocker, "translate": [0, 0, 20], "capture": false}));
        let pending = h.app.session.pending_moves.clone();
        assert!(!pending.is_empty(), "the move is shown, not captured");
        h.frames(2);
        let turned = drag_on_the_design(&mut h, end, a, b);
        assert!(turned.dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "the arm turned a quarter round: {turned:?}");
        assert_eq!(h.app.session.pending_moves, pending, "the move shown stays");
    }

    /// The occurrence of the component `name`.
    fn occurrence(h: &Harness, name: &str) -> u64 {
        let doc = &h.app.session.doc;
        doc.find_component(name).and_then(|c| doc.occurrence_of(c)).map(|o| o.id).expect("the occurrence")
    }

    /// #25873: the arm shown 30 mm apart by an exploded view, dragged by its tip as shown a
    /// quarter round: the hinge turns the quarter it turns without the view, the design follows,
    /// and the shown placement follows the part, so the arm stays shown apart where the joints
    /// have it.
    #[test]
    fn a_part_an_exploded_view_shows_apart_drags_where_it_is_drawn() {
        let (mut h, end, _, _) = hinged_arm();
        let arm = occurrence(&h, "Arm");
        run(&mut h, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": arm, "translate": [30, 0, 0]}]}));
        run(&mut h, "explode.show", json!({"view": "Apart"}));
        h.frames(3);
        let (a, b) = (screen(&mut h, end + Vec3::new(30.0, 0.0, 0.0)), screen(&mut h, Vec3::new(30.0, 55.0, 10.0)));
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some() && super::began_on(&h.app).is_none(), "the arm drags, its frames on the design");
        release(&mut h, b);
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "the arm turned a quarter round: {:?}", arm_at(&h, end));
        let shown = h.app.session.pending_moves.get(&arm).copied().expect("the arm's shown move");
        let tip = apply_point(&shown, end);
        assert!(tip.dist(Vec3::new(30.0, 55.0, 10.0)) < 0.5, "the arm stays shown apart where the joints have it: {tip:?}");
        assert_eq!(h.app.session.exploded.get(&arm), Some(&shown), "the shown move still reads as the view's");
    }

    /// A part the exploded view leaves in place drags on its joints as before: here the view moves
    /// only the grounded base, and its entry for the arm moves it by nothing, so the arm turns a
    /// quarter round.
    #[test]
    fn a_part_an_exploded_view_leaves_in_place_still_drags() {
        let (mut h, end, a, b) = hinged_arm();
        let (base, arm) = (occurrence(&h, "Base"), occurrence(&h, "Arm"));
        let moves = json!([{"occurrence": base, "translate": [0, 0, -30]}, {"occurrence": arm, "translate": [0, 0, 0]}]);
        run(&mut h, "explode.create", json!({"name": "Down", "moves": moves}));
        run(&mut h, "explode.show", json!({"view": "Down"}));
        h.frames(3);
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some() && super::began_on(&h.app).is_none(), "the arm drags, its frames on the design");
        release(&mut h, b);
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "{:?}", arm_at(&h, end));
    }

    /// The view moves the group the arm sits in, not the arm's own placement: the arm drags where
    /// it is drawn all the same, turns the quarter round, and stays shown apart by the group's
    /// offset from where the joints have it.
    #[test]
    fn a_part_whose_group_an_exploded_view_moves_drags_too() {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "component.create", json!({"name": "Base"}));
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-5, -5, 0]}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "component.create", json!({"name": "Group"}));
        run(&mut h, "component.create", json!({"name": "Arm"}));
        run(&mut h, "solid.box", json!({"length": 63, "width": 6, "height": 5, "corner": [-3, -3, 5]}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        let (base, group, arm) = (occurrence(&h, "Base"), occurrence(&h, "Group"), occurrence(&h, "Arm"));
        run(&mut h, "occurrence.ground", json!({"occurrence": base, "grounded": true}));
        let at = |o: u64| json!({"occurrence": o, "point": [0, 0, 5], "z": [0, 0, 1]});
        run(&mut h, "joint.create", json!({"type": "revolute", "a": at(base), "b": at(arm), "flip": true, "name": "Hinge"}));
        run(&mut h, "explode.create", json!({"name": "Apart", "moves": [{"occurrence": group, "translate": [30, 0, 0]}]}));
        run(&mut h, "explode.show", json!({"view": "Apart"}));
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.distance = 200.0;
        h.frames(3);
        let (a, b) = (screen(&mut h, Vec3::new(85.0, 0.0, 10.0)), screen(&mut h, Vec3::new(30.0, 55.0, 10.0)));
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_some() && h.app.session.drag_preview.is_none(), "the arm drags, its frames on the design");
        release(&mut h, b);
        let end = Vec3::new(55.0, 0.0, 10.0);
        assert!(arm_at(&h, end).dist(Vec3::new(0.0, 55.0, 10.0)) < 0.5, "the arm turned a quarter round: {:?}", arm_at(&h, end));
        let path = h.app.session.doc.occurrence_path(arm).expect("the arm's path");
        let shown = h.app.session.shown_occurrence_placement(&path).expect("the shown placement");
        let tip = apply_point(&shown.world, end);
        assert!(tip.dist(Vec3::new(30.0, 55.0, 10.0)) < 0.5, "the arm stays shown apart by the group's offset: {tip:?}");
        assert_eq!(h.app.session.pending_moves.get(&group), h.app.session.exploded.get(&group), "the group's shown move still reads as the view's");
    }

    /// A design changed for another under a drag (a tab opened or switched to) ends the drag: the
    /// frame it showed does not stay with the design it left, which is shown as it is when its tab
    /// comes back.
    #[test]
    fn another_design_shown_mid_drag_ends_the_drag_and_its_frame() {
        let (mut h, end, a, b) = hinged_arm();
        let before = shown_arm_reach(&h);
        press_and_move(&mut h, a, b);
        assert!(h.app.session.drag_preview.is_some(), "a frame is shown");
        crate::documents::new_tab(&mut h.app);
        assert!(h.app.viewport.joint_drag.is_none(), "the drag ends with its design's tab");
        crate::documents::switch(&mut h.app, 0);
        assert!(h.app.session.drag_preview.is_none(), "the design left behind keeps no frame of the drag");
        assert!((shown_arm_reach(&h) - before).abs() < 1e-9, "and is shown as it is");
        release(&mut h, b);
        assert!(arm_at(&h, end).dist(end) < 1e-9, "the release applies nothing");
    }

    /// With the undo history full, a drag still adds one step: it drops the oldest once, not one
    /// per frame.
    #[test]
    fn a_drag_on_a_full_undo_history_drops_one_step() {
        let (mut h, _, a, b) = hinged_arm();
        let step = h.app.session.undo.last().cloned().expect("an undo step");
        while h.app.session.undo.len() < 200 {
            let mut older = step.clone();
            older.label = format!("step {}", h.app.session.undo.len());
            h.app.session.undo.insert(0, older);
        }
        let second = h.app.session.undo.get(1).map(|s| s.label.clone());
        press_and_move(&mut h, a, b);
        release(&mut h, b);
        assert_eq!(h.app.session.undo.len(), 200);
        assert_eq!(h.app.session.undo.first().map(|s| s.label.clone()), second, "only the oldest step went");
        assert_eq!(h.app.session.undo.last().map(|s| s.label.as_str()), Some("Reach Point"), "the drag's step is on top");
    }

    /// A grounded `Rail` and a `Carriage` sub-assembly holding `Block` and `Cap` in a rigid group,
    /// placed on `Rail` by a slider joint along +X (#28787).
    fn slider_carriage() -> (Harness, u64, egui::Pos2, egui::Pos2) {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "component.create", json!({"name": "Rail"}));
        run(&mut h, "solid.box", json!({"length": 300, "width": 30, "height": 10, "corner": [0, 0, -10], "body_name": "Rail"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "component.create", json!({"name": "Carriage"}));
        run(&mut h, "component.create", json!({"name": "Block"}));
        run(&mut h, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "body_name": "Block"}));
        run(&mut h, "component.activate", json!({"component": "Carriage"}));
        run(&mut h, "component.create", json!({"name": "Cap"}));
        run(&mut h, "solid.box", json!({"length": 40, "width": 30, "height": 5, "corner": [0, 0, 20], "body_name": "Cap"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        let (rail, carriage, block, cap) = (occurrence(&h, "Rail"), occurrence(&h, "Carriage"), occurrence(&h, "Block"), occurrence(&h, "Cap"));
        let carriage_comp = h.app.session.doc.find_component("Carriage").expect("Carriage component");
        h.app.session.doc_mut().assembly.rigid_groups.push(solidcraft_engine::doc::joints::RigidGroup {
            id: 1,
            name: "Carriage".into(),
            component: carriage_comp,
            members: vec![block, cap],
        });
        run(&mut h, "occurrence.ground", json!({"occurrence": rail, "grounded": true}));
        let at = |o: u64| json!({"occurrence": o, "point": [0, 15, 0], "z": [1, 0, 0]});
        run(&mut h, "joint.create", json!({"type": "slider", "a": at(rail), "b": at(carriage), "flip": true, "name": "Carriage slide"}));
        let top = Vec3::new(20.0, 15.0, 25.0);
        assert!(apply_point(&joints::occurrence_world(&h.app.session.doc, carriage), top).dist(top) < 1e-6, "Carriage stays in place");
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.target = Vec3::new(60.0, 15.0, 10.0);
        h.app.cam.distance = 250.0;
        h.frames(3);
        let (a, b) = (screen(&mut h, top), screen(&mut h, Vec3::new(80.0, 15.0, 25.0)));
        (h, carriage, a, b)
    }

    /// With Drag set to Subassembly, a press on Cap, which has no joint of its own (the Carriage
    /// subassembly's slider moves it), moves nothing: that slider is outside Cap's subassembly.
    /// The press draws no selection box and adds no undo step.
    #[test]
    fn on_subassembly_a_part_only_its_subassembly_moves_stays() {
        let (mut h, carriage, a, b) = slider_carriage();
        run(&mut h, "assembly.drag_scope", json!({"scope": "subassembly"}));
        let (before, undo) = (joints::occurrence_world(&h.app.session.doc, carriage), h.app.session.undo.len());
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_none() && h.app.viewport.boxsel.is_none(), "no drag, no selection box");
        release(&mut h, b);
        assert_eq!(joints::occurrence_world(&h.app.session.doc, carriage), before, "the carriage stays");
        assert_eq!(h.app.session.undo.len(), undo);
    }

    /// #28787: dragging a part inside a rigid-grouped sub-assembly on a slider joint moves the
    /// sub-assembly along its slider in one undo step, and undo puts it back.
    #[test]
    fn dragging_a_part_in_a_jointed_subassembly_moves_the_subassembly_along_its_slider() {
        let (mut h, carriage, a, b) = slider_carriage();
        let block = occurrence(&h, "Block");
        let block_path = h.app.session.doc.occurrence_path(block).expect("Block path");
        assert!(h.app.session.drag_group(&block_path).is_err(), "plain part drag refuses a rigid-group member");
        let origin = Vec3::new(20.0, 15.0, 25.0);
        let undo = h.app.session.undo.len();
        press_and_move(&mut h, a, b);
        assert_eq!(h.app.viewport.joint_drag.as_ref().map(|d| d.occurrence), Some(carriage), "the drag targets Carriage");
        assert!(h.app.viewport.boxsel.is_none(), "not a selection box");
        release(&mut h, b);
        assert!(h.app.viewport.joint_drag.is_none());
        let moved = apply_point(&joints::occurrence_world(&h.app.session.doc, carriage), origin);
        assert!(moved.dist(Vec3::new(80.0, 15.0, 25.0)) < 0.5, "Carriage slid along +X: {moved:?}");
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step for the drag");
        run(&mut h, "edit.undo", json!({}));
        let back = apply_point(&joints::occurrence_world(&h.app.session.doc, carriage), origin);
        assert!(back.dist(origin) < 1e-9, "undo restored Carriage: {back:?}");
    }

    /// With Drag set to Active component's parts and Carriage active, a press on Cap, which only
    /// Carriage's own slider would move, moves nothing (#30824). With the design active, Carriage
    /// slides, but not by a part of it that is grounded.
    #[test]
    fn on_active_component_the_active_component_stays_on_its_own_joint() {
        let (mut h, carriage, a, b) = slider_carriage();
        run(&mut h, "assembly.drag_scope", json!({"scope": "active"}));
        run(&mut h, "component.activate", json!({"component": "Carriage"}));
        h.frames(3);
        let (before, undo) = (joints::occurrence_world(&h.app.session.doc, carriage), h.app.session.undo.len());
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_none() && h.app.viewport.boxsel.is_none(), "no drag, no selection box");
        release(&mut h, b);
        assert_eq!((joints::occurrence_world(&h.app.session.doc, carriage), h.app.session.undo.len()), (before, undo), "the carriage stays");

        run(&mut h, "component.activate", json!({"component": "root"}));
        let cap = occurrence(&h, "Cap");
        if let Some(group) = h.app.session.doc_mut().assembly.rigid_groups.first_mut() {
            // Out of the rigid group, so that grounding Cap does not lock Carriage itself.
            group.members.retain(|&m| m != cap);
        }
        for grounded in [true, false] {
            run(&mut h, "occurrence.ground", json!({"occurrence": cap, "grounded": grounded}));
            h.frames(3);
            press_and_move(&mut h, a, b);
            let dragged = h.app.viewport.joint_drag.as_ref().map(|d| d.occurrence);
            assert_eq!(dragged, (!grounded).then_some(carriage), "Cap grounded: {grounded}");
            release(&mut h, b);
            let by = apply_point(&joints::occurrence_world(&h.app.session.doc, carriage), Vec3::ZERO) - apply_point(&before, Vec3::ZERO);
            assert!(by.dist(Vec3::new(if grounded { 0.0 } else { 60.0 }, 0.0, 0.0)) < 0.5, "Cap grounded: {grounded}, moved {by:?}");
        }
    }

    /// With Drag set to Active component's parts, a part inside the active component moves by the
    /// joints in there alone (#30824): Tool slides along Y on Carriage, Carriage along X on a
    /// rail. Dragged diagonally with Carriage active, Tool goes along Y and Carriage stays; on
    /// Whole assembly both joints take part.
    #[test]
    fn on_active_component_a_jointed_part_does_not_move_the_active_component() {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "component.create", json!({"name": "Rail"}));
        run(&mut h, "solid.box", json!({"length": 300, "width": 30, "height": 10, "corner": [0, 0, -10], "body_name": "Rail"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "component.create", json!({"name": "Carriage"}));
        run(&mut h, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
        run(&mut h, "component.create", json!({"name": "Tool"}));
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [15, 10, 10], "body_name": "Tool"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        let (rail, carriage, tool) = (occurrence(&h, "Rail"), occurrence(&h, "Carriage"), occurrence(&h, "Tool"));
        run(&mut h, "occurrence.ground", json!({"occurrence": rail, "grounded": true}));
        let along_x = |o: u64| json!({"occurrence": o, "point": [0, 15, 0], "z": [1, 0, 0]});
        run(&mut h, "joint.create", json!({"type": "slider", "a": along_x(rail), "b": along_x(carriage), "flip": true, "name": "X"}));
        let along_y = |o: u64| json!({"occurrence": o, "point": [20, 15, 10], "z": [0, 1, 0]});
        run(&mut h, "joint.create", json!({"type": "slider", "a": along_y(carriage), "b": along_y(tool), "flip": true, "name": "Y"}));
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.target = Vec3::new(40.0, 20.0, 15.0);
        h.app.cam.distance = 220.0;
        run(&mut h, "component.activate", json!({"component": "Carriage"}));
        h.frames(3);
        let place = |h: &Harness, o: u64| apply_point(&joints::occurrence_world(&h.app.session.doc, o), Vec3::ZERO);
        let before = (place(&h, carriage), place(&h, tool));
        let (a, b) = (screen(&mut h, Vec3::new(20.0, 15.0, 15.0)), screen(&mut h, Vec3::new(50.0, 40.0, 15.0)));
        // Where the drag goes, and how far Carriage goes with it: 30 along X on Whole assembly.
        for (scope, along) in [("active", 0.0), ("assembly", 30.0)] {
            run(&mut h, "assembly.drag_scope", json!({ "scope": scope }));
            press_and_move(&mut h, a, b);
            assert_eq!(h.app.viewport.joint_drag.as_ref().map(|d| d.occurrence), Some(tool), "{scope}");
            release(&mut h, b);
            let by = (place(&h, carriage) - before.0, place(&h, tool) - before.1);
            assert!(by.0.dist(Vec3::new(along, 0.0, 0.0)) < 0.5, "{scope}: Carriage moved {:?}", by.0);
            assert!(by.1.dist(Vec3::new(along, 25.0, 0.0)) < 0.5, "{scope}: Tool moved {:?}", by.1);
            run(&mut h, "edit.undo", json!({}));
        }
    }

    /// #28787: when the jointed sub-assembly itself is grounded (zero DOF), dragging one of its
    /// parts does not begin a joint drag or move the sub-assembly.
    #[test]
    fn dragging_a_part_in_a_grounded_jointed_subassembly_does_not_move_it() {
        let (mut h, carriage, a, b) = slider_carriage();
        run(&mut h, "occurrence.ground", json!({"occurrence": carriage, "grounded": true}));
        h.frames(2);
        let before = joints::occurrence_world(&h.app.session.doc, carriage);
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_none(), "a grounded sub-assembly has no free DOF to drag");
        release(&mut h, b);
        assert_eq!(joints::occurrence_world(&h.app.session.doc, carriage), before);
    }

    /// #28787: when a part inside a jointed sub-assembly has its own free joint, dragging that
    /// part still drags the part's own occurrence (nearest free jointed ancestor wins).
    #[test]
    fn dragging_a_part_with_its_own_free_joint_inside_a_jointed_subassembly_drags_the_part_first() {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "component.create", json!({"name": "Rail"}));
        run(&mut h, "solid.box", json!({"length": 300, "width": 30, "height": 10, "corner": [0, 0, -10], "body_name": "Rail"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        run(&mut h, "component.create", json!({"name": "Carriage"}));
        run(&mut h, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
        run(&mut h, "component.create", json!({"name": "Arm"}));
        run(&mut h, "solid.box", json!({"length": 60, "width": 6, "height": 5, "corner": [17, 12, 10], "body_name": "Arm"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        let (rail, carriage, arm) = (occurrence(&h, "Rail"), occurrence(&h, "Carriage"), occurrence(&h, "Arm"));
        run(&mut h, "occurrence.ground", json!({"occurrence": rail, "grounded": true}));
        let slide_at = |o: u64| json!({"occurrence": o, "point": [0, 15, 0], "z": [1, 0, 0]});
        run(&mut h, "joint.create", json!({"type": "slider", "a": slide_at(rail), "b": slide_at(carriage), "flip": true, "name": "Slide"}));
        let hinge_at = |o: u64| json!({"occurrence": o, "point": [20, 15, 10], "z": [0, 0, 1]});
        run(&mut h, "joint.create", json!({"type": "revolute", "a": hinge_at(carriage), "b": hinge_at(arm), "flip": true, "name": "Hinge"}));
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.target = Vec3::new(40.0, 20.0, 15.0);
        h.app.cam.distance = 220.0;
        h.frames(3);
        let (a, b) = (screen(&mut h, Vec3::new(70.0, 15.0, 15.0)), screen(&mut h, Vec3::new(20.0, 65.0, 15.0)));
        press_and_move(&mut h, a, b);
        assert_eq!(h.app.viewport.joint_drag.as_ref().map(|d| d.occurrence), Some(arm), "Arm's own free joint wins over Carriage's");
        release(&mut h, b);
    }

    /// #28787: explicitly grounding a child part inside a movable jointed sub-assembly prevents
    /// dragging that grounded child from moving the sub-assembly, while an ungrounded sibling
    /// still drags the sub-assembly.
    #[test]
    fn dragging_a_grounded_part_inside_a_jointed_subassembly_does_not_move_it() {
        let (mut h, carriage, a, b) = slider_carriage();
        run(&mut h, "component.activate", json!({"component": "Carriage"}));
        run(&mut h, "component.create", json!({"name": "Lug"}));
        run(&mut h, "solid.box", json!({"length": 25, "width": 30, "height": 20, "corner": [45, 0, 0], "body_name": "Lug"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        let (cap, lug) = (occurrence(&h, "Cap"), occurrence(&h, "Lug"));
        if let Some(group) = h.app.session.doc_mut().assembly.rigid_groups.first_mut() {
            // Keep Cap out of Carriage's rigid group so grounding Cap does not lock Carriage itself.
            group.members.retain(|&m| m != cap);
            group.members.push(lug);
        }
        run(&mut h, "occurrence.ground", json!({"occurrence": cap, "grounded": true}));
        run(&mut h, "assemble.begin", json!({}));
        h.frames(3);
        let before = joints::occurrence_world(&h.app.session.doc, carriage);
        press_and_move(&mut h, a, b);
        assert!(h.app.viewport.joint_drag.is_none(), "a grounded child must not fall back to its movable parent");
        release(&mut h, b);
        assert_eq!(joints::occurrence_world(&h.app.session.doc, carriage), before);

        // Grabbing the ungrounded sibling Lug (exposed beside Cap in the same top view) still drags Carriage.
        run(&mut h, "select.clear", json!({}));
        h.frames(2);
        let lug_pt = Vec3::new(55.0, 15.0, 20.0);
        let (la, lb) = (screen(&mut h, lug_pt), screen(&mut h, Vec3::new(115.0, 15.0, 20.0)));
        press_and_move(&mut h, la, lb);
        assert_eq!(h.app.viewport.joint_drag.as_ref().map(|d| d.occurrence), Some(carriage), "ungrounded sibling still drags Carriage");
        release(&mut h, lb);
        let moved = apply_point(&joints::occurrence_world(&h.app.session.doc, carriage), lug_pt);
        assert!(moved.dist(Vec3::new(115.0, 15.0, 20.0)) < 0.5, "Carriage slid along +X: {moved:?}");
    }

    /// #28787: dragging an unjointed child inside a second placement of an ordinary sub-assembly
    /// computes the local grab point and reach target in that copy's frame, so a quarter-turn
    /// gesture about the second copy's hinge turns the joint by 90 degrees.
    #[test]
    fn dragging_a_part_in_a_second_copy_of_a_jointed_subassembly_turns_about_its_own_pivot() {
        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "component.create", json!({"name": "Sub"}));
        run(&mut h, "component.create", json!({"name": "Hub"}));
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, -5, -10], "body_name": "Hub"}));
        run(&mut h, "component.activate", json!({"component": "Sub"}));
        run(&mut h, "component.create", json!({"name": "Arm"}));
        run(&mut h, "component.create", json!({"name": "Tip"}));
        run(&mut h, "solid.box", json!({"length": 20, "width": 6, "height": 6, "corner": [0, -3, 0], "body_name": "Tip"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        let (hub, arm, tip) = (occurrence(&h, "Hub"), occurrence(&h, "Arm"), occurrence(&h, "Tip"));
        let arm_comp = h.app.session.doc.find_component("Arm").expect("Arm component");
        h.app.session.doc_mut().assembly.rigid_groups.push(solidcraft_engine::doc::joints::RigidGroup {
            id: 1,
            name: "Arm".into(),
            component: arm_comp,
            members: vec![tip],
        });
        run(&mut h, "occurrence.ground", json!({"occurrence": hub, "grounded": true}));
        let hinge = |o: u64| json!({"occurrence": o, "point": [0, 0, 0], "z": [0, 0, 1]});
        run(&mut h, "joint.create", json!({"type": "revolute", "a": hinge(hub), "b": hinge(arm), "flip": true, "name": "SubHinge"}));
        // Place a second copy of Sub shifted +100 mm along Y, and ground both Sub placements so
        // dragging Tip turns Arm on its hinge instead of free-dragging the whole Sub copy.
        let sub = occurrence(&h, "Sub");
        run(&mut h, "occurrence.ground", json!({"occurrence": sub, "grounded": true}));
        let copy = run(&mut h, "occurrence.copy", json!({"component": "Sub", "translate": [0, 100, 0]}))["occurrence"].as_u64().unwrap();
        run(&mut h, "occurrence.ground", json!({"occurrence": copy, "grounded": true}));
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.target = Vec3::new(0.0, 100.0, 3.0);
        h.app.cam.distance = 120.0;
        h.frames(3);
        let start_pt = Vec3::new(15.0, 100.0, 6.0);
        let end_pt = Vec3::new(0.0, 115.0, 6.0);
        let (a, b) = (screen(&mut h, start_pt), screen(&mut h, end_pt));
        press_and_move(&mut h, a, b);
        let drag = h.app.viewport.joint_drag.as_ref().expect("joint drag started on second copy");
        assert_eq!(drag.occurrence, arm);
        assert_eq!(drag.shown_path, vec![copy, arm]);
        assert!(drag.local.dist(Vec3::new(15.0, 0.0, 6.0)) < 0.5, "local grab point is in the second copy's frame: {:?}", drag.local);
        release(&mut h, b);
        let (_, world) = h.app.session.doc.path_placement(&[copy, arm]).expect("second copy placement");
        let moved = apply_point(&world, Vec3::new(15.0, 0.0, 6.0));
        assert!(moved.dist(end_pt) < 0.5, "second copy rotated 90 deg to follow pointer: {moved:?}");
    }

    /// `count` copies of a linked, flexible hinge 60 mm apart along Y, none of them grounded or
    /// joined to anything, next to a grounded wall; from the top, with Drag on Local joint.
    fn linked_hinges(name: &str, count: usize) -> (Harness, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("solidcraft-arm-drag-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (base, arm, hinge) = (dir.join("base.sc"), dir.join("arm.sc"), dir.join("hinge.sc"));
        for (path, corner, size) in [(&base, [-5, -5, 0], [10, 10, 5]), (&arm, [-3, -3, 5], [63, 6, 5])] {
            let mut s = solidcraft_engine_app::session();
            s.execute("solid.box", &json!({"length": size[0], "width": size[1], "height": size[2], "corner": corner})).unwrap();
            s.execute("file.save", &json!({"path": path})).unwrap();
        }
        let mut s = solidcraft_engine_app::session();
        s.execute("component.insert_design", &json!({"path": base, "structure": true})).unwrap();
        s.execute("component.insert_design", &json!({"path": arm, "structure": true})).unwrap();
        let at = |part: &str| json!({"occurrence": part, "point": [0, 0, 5], "z": [0, 0, 1]});
        s.execute("joint.create", &json!({"type": "revolute", "name": "Pivot", "a": at("base"), "b": at("arm"), "flip": true})).unwrap();
        s.execute("file.save", &json!({"path": hinge})).unwrap();

        let mut h = Harness::new();
        h.app.home.open = false;
        run(&mut h, "component.create", json!({"name": "Wall", "grounded": true}));
        run(&mut h, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [-60, 0, 0]}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        for i in 0..count {
            run(
                &mut h,
                "component.insert_design",
                json!({"path": hinge, "name": "Hinge", "structure": true, "flexible": true, "translate": [0, 60 * i, 0]}),
            );
        }
        run(&mut h, "assembly.drag_scope", json!({"scope": "joint"}));
        run(&mut h, "assemble.begin", json!({}));
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.target = Vec3::new(0.0, 30.0, 5.0);
        h.app.cam.distance = 300.0;
        h.frames(3);
        (h, dir)
    }

    /// The angle, in degrees, of each joint named with "Pivot".
    fn pivots(h: &Harness) -> Vec<f64> {
        let joints = &h.app.session.doc.assembly.joints;
        joints.iter().filter(|j| j.name.contains("Pivot")).map(|j| j.values.first().copied().unwrap_or(f64::NAN).to_degrees()).collect()
    }

    /// The design's top placements.
    fn tops(h: &Harness) -> Vec<(u64, solidcraft_engine::doc::Mat)> {
        h.app.session.doc.occurrences.iter().filter(|o| o.parent == 0).map(|o| (o.id, o.transform)).collect()
    }

    /// Drag the arm of the hinge at `y` a quarter round.
    fn turn_arm(h: &mut Harness, y: f64) {
        let (a, b) = (screen(h, Vec3::new(50.0, y, 10.0)), screen(h, Vec3::new(0.0, y + 50.0, 10.0)));
        press_and_move(h, a, b);
        release(h, b);
    }

    /// #36275: on Local joint, the arm of a flexible linked subassembly that nothing holds turns
    /// about its hinge, in every copy of the subassembly and not in the first one alone. The
    /// other copy's arm and the subassemblies themselves stay.
    #[test]
    fn the_arm_of_every_loose_flexible_subassembly_turns_about_its_joint() {
        let (mut h, dir) = linked_hinges("copies", 2);
        let placed = tops(&h);
        assert_eq!(pivots(&h), [0.0, 0.0]);
        turn_arm(&mut h, 60.0);
        let now = pivots(&h);
        assert!(now[0].abs() < 1e-9 && (now[1].abs() - 90.0).abs() < 1.0, "the second copy's arm alone: {now:?}");
        turn_arm(&mut h, 0.0);
        let now = pivots(&h);
        assert!((now[0].abs() - 90.0).abs() < 1.0 && (now[1].abs() - 90.0).abs() < 1.0, "then the first copy's: {now:?}");
        assert_eq!(tops(&h), placed, "the subassemblies stay");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #36275: a joint that lost its origin between two other parts does not hold the arm of a
    /// flexible linked subassembly.
    #[test]
    fn a_broken_joint_elsewhere_does_not_hold_the_arm_of_a_flexible_subassembly() {
        let (mut h, dir) = linked_hinges("broken", 1);
        run(&mut h, "assemble.finish", json!({}));
        run(&mut h, "component.create", json!({"name": "Loose", "grounded": false}));
        run(&mut h, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-60, 40, 0]}));
        run(&mut h, "solid.cylinder", json!({"base": [-55, 45, 5], "diameter": 4, "height": 5, "operation": "join", "name": "Peg"}));
        run(&mut h, "component.activate", json!({"component": "root"}));
        let lost = json!({"occurrence": "Loose:1", "circle": [-55, 47, 10]});
        run(&mut h, "joint.create", json!({"type": "rigid", "name": "Lost", "a": {"occurrence": "Wall:1", "point": [-55, 45, 10]}, "b": lost}));
        run(&mut h, "timeline.delete", json!({"feature": "Peg"}));
        let listed = run(&mut h, "joint.list", json!({}));
        assert_eq!(listed["errors"].as_array().map(Vec::len), Some(1), "the joint is broken: {listed}");
        run(&mut h, "assemble.begin", json!({}));
        h.frames(3);
        turn_arm(&mut h, 0.0);
        let now = pivots(&h);
        assert!((now[0].abs() - 90.0).abs() < 1.0, "{now:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
