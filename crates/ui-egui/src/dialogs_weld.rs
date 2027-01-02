//! Adapter from the local weld editor to saved, undoable weld graphic commands.
use crate::weld_panel::WeldType;
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind},
    weld_panel::{Face, NoticeKind, Picks, SpotRow, WeldNotice, WeldPanelEvent, WeldPanelState, curved},
};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::kernel::Body;
use solidcraft_engine::doc::kernel_stamp::RunsOn;
use solidcraft_engine::doc::weld::{WeldPick, WeldSettings};
use solidcraft_engine::doc::weld_build::{Pressed, WeldEdit, WeldTask};
use solidcraft_engine::doc::{ModelBody, ModelState};
use std::sync::{Arc, Mutex, Weak};

#[path = "dialogs_weld/papers.rs"]
mod papers;

mod limits;

mod members;

mod said;
pub(crate) use said::{by_command, refused};

mod last;
pub mod presets;

#[derive(Clone, Debug, Default)]
pub struct WeldDialog {
    pub panel: WeldPanelState,
    /// The user's own weld papers being read for the panel.
    papers: papers::Reading,
    /// The weld this panel edits (Edit Weld): OK replaces it, keeping its id and number.
    pub editing: Option<u64>,
    /// The type was chosen in the panel (or is the edited weld's): clicks no longer choose it.
    pub type_chosen: bool,
    /// The weld types this panel has shown, each filled in once from the last weld of that type
    /// ([`last::follow_type`]); none: it opened with a weld's own settings, which stay.
    last_for: Option<Vec<WeldType>>,
    /// The fillet sizes filled in that way, as their boxes read: on a sheet they give way to its thickness
    /// ([`last::sheet_size`]).
    last_sizes: Vec<String>,
    /// The type the clicks chose last, to see the panel choose another.
    told_type: Option<WeldType>,
    /// The type the last preview was built as: what it said is not said of another type.
    previewed_type: Option<WeldType>,
    /// Whether the panel differs from the preset chosen, and the settings that was read for
    /// ([`presets::modified`]).
    compared: Option<(String, bool)>,
    /// The picks the type was last told from.
    told_from: String,
    /// Every throat and leg it set itself for picked sheets, the last one too: a row not shown can keep an older one.
    sizes_set: Vec<[String; 2]>,
    /// The picks a partial butt weld's depth was last set for ([`partial_depth`]).
    depth_for: Option<String>,
    /// The parts picked last and the thinnest sheet among them ([`thinnest_sheet`]).
    sheet_seen: Option<(Vec<String>, Option<f64>)>,
    /// The picks (and the row they are of) the sheets under a resistance spot or seam were last
    /// read for ([`read_sheets`]); empty: none.
    sheets_read: String,
    /// The request the preview was last built for.
    previewed: String,
    /// The picks ([`joint_key`]) whose joint was read last, and those whose bead came back last.
    joint_read: String,
    bead_read: String,
    /// The side chosen for these picks was taken back, their joint having no other: why.
    side_lost: Option<&'static str>,
    /// The bead the panel would place, drawn in the view while it is open.
    pub(crate) preview: Preview,
    /// Work on the clicks running off the window thread, so the panel never waits for it.
    jobs: Jobs,
    /// Why the preview has no bead: shown in red at the top of the panel (not as the dialog's
    /// refusal, which scrolls the panel down to itself each time it changes).
    pub(crate) why: Option<String>,
    /// What the user is told about the bead the preview shows (a size made smaller to fit, a
    /// root bead left out), under the place of `why`.
    pub(crate) notes: Vec<String>,
    /// What those of them the panel words in the user's language tell, by the builder's words
    /// ([`solidcraft_engine::doc::weld::WeldSettings::notices_told`]).
    told: Vec<(String, Vec<solidcraft_engine::doc::weld_build::Told>)>,
    /// The welds placed with this panel while it is open (New weld bead), in order: listed in it,
    /// each one opened again by a click.
    made: Vec<u64>,
    /// The welds the last Done or New weld bead saved ([`place`]), whose notices are told.
    placed: Vec<u64>,
    /// Size up to's box is armed: how many picks there were when it was clicked. The pick after
    /// them is what the weld reaches.
    size_from: Option<usize>,
    /// The sketch the last sketch point picked belongs to: the panel offers all its points.
    point_sketch: Option<u64>,
    /// The edited weld's saved `start` picks (where its From/To and intermittent lengths start,
    /// T345): sent back with the picks, never shown as one. Of surfacing rows, the edge they run along ([`rows_edge`]).
    start: Option<Value>,
    /// The edited weld as it was saved, for what the panel has no control for ([`keep_unshown`])
    /// and the groups its picks were in ([`saved_picks`]).
    saved: Option<Box<WeldSettings>>,
    /// One of the view's From/To or intermittent drag arrows is being dragged this frame: the
    /// preview's beads are lit ghostly yellow while it is (W87).
    pub(crate) arrow_dragged: bool,
    /// Where the view drew the From/To arrows' heads on a sketch path that turns, this frame: a
    /// press there is theirs, not a pick of the curve under them.
    pub(crate) extent_grips: Vec<egui::Rect>,
    /// Where the view's size arrows stand on the joint of the weld previewed (W63), and that joint ([`joint_key`]).
    size_arrows: Option<(String, Vec<solidcraft_engine::doc::weld_build::SizeArrow>)>,
    /// The same of the other side's own weld.
    other_arrows: Option<(String, Vec<solidcraft_engine::doc::weld_build::SizeArrow>)>,
    /// The panel's own other side is the fillet behind the stem that Both turned on
    /// ([`fillet_behind`]): it goes with the T it was made for.
    fillet_behind: bool,
    /// The seam's process is the one proposed for a stake weld ([`read_stake`]).
    beam_proposed: bool,
    /// The picks name joints of different types (#24180 W7): the welds one OK makes.
    mixed: Mixed,
    /// The saved weld that the previewed one is alike and runs on into (W125): the panel offers to
    /// fuse them.
    fuse: Option<solidcraft_engine::weld_beads::FuseOffer>,
    /// The request that offer was worked out for.
    offered: Value,
    /// Whether the picks lie on a touching mitre's seam, and the picks and type that was read for.
    mitre_seen: Option<(String, bool)>,
    /// Whether they lie on a hollow section's end, and the picks that was read for.
    hollow_seen: Option<(String, bool)>,
    /// The welds the edited one takes in at Done, each with its picks as chips: one of whose picks is
    /// taken out again stays a weld of its own.
    fused: Vec<(u64, Vec<String>)>,
    /// The parts the previewed bead was found to lie on besides the picked ones (W40).
    found: Option<members::Found>,
}

/// A view selection that names joints of different types (#24180 W7, his choice A): the welds it
/// makes at one OK, each a row of the panel's "Will create" list with its own type's settings.
/// The highlighted row's settings are the panel's; the others are kept here. Empty for picks of
/// one type, which the panel takes as one weld as before.
#[derive(Clone, Debug, Default)]
struct Mixed {
    /// Each weld: the indices of its picks in the view's, and its settings while not shown.
    rows: Vec<(Vec<usize>, WeldPanelState)>,
    /// The row shown in the panel.
    at: usize,
    /// The picks no weld takes, with why.
    left: Vec<(usize, &'static str)>,
    /// The picks the rows were split from.
    from: String,
    items: Vec<Sel>,
    /// The joints with several feet picked: a weld each, or one for a weld that runs on over them ([`follow_feet`]).
    feet: Vec<Feet>,
    /// The types the picks named, as split; none where the type was chosen in the panel.
    told: Vec<(&'static str, Vec<usize>)>,
}

/// A fillet's picks on one joint with several feet, all of them and those of each foot.
type Feet = (Vec<usize>, Vec<Vec<usize>>);

/// A result coming from another thread: empty until it is done.
type Slot<T> = Arc<Mutex<Option<T>>>;

/// The work running for the panel, each with the clicks or request it was started for: the type
/// the clicks mean, and the preview's beads.
#[derive(Clone, Default)]
struct Jobs {
    tell: Option<(String, Slot<Option<&'static str>>)>,
    /// The welds a selection of several types makes ([`start_splitting`]).
    split: Option<(String, Slot<Split>)>,
    /// The sheets under the picks of a resistance spot or seam ([`read_sheets`]).
    sheets: Option<Slot<Option<Pressed>>>,
    /// The thinnest sheet among the parts picked ([`thinnest_sheet`]).
    thickness: Option<(Vec<String>, Slot<Option<f64>>)>,
    build: Option<(String, Slot<Built>)>,
    /// What that build reads of the joint first, long before slow beads are done.
    joint: Option<Slot<Joint>>,
    /// The ghost corners of the preview built last (pg2 W2), started once its beads are shown.
    ghosts: Option<(String, Slot<Vec<solidcraft_engine::weld_beads::CornerGhost>>)>,
    /// The previewed fillet run on round the corners to welds made before it, as it is drawn once placed (W622), with
    /// what is told of them.
    corners: Option<(String, Slot<Option<(Vec<Body>, Vec<String>)>>)>,
    /// A quick stand-in for the preview building, shown until it is done (all around a foot, a
    /// pass layout: [`solidcraft_engine::weld_beads::weld_stand_in`]).
    stand_in: Option<(String, Slot<Option<Vec<Body>>>)>,
    /// The last preview shown and what it was built from: a spot clicked after it builds alone.
    last: Option<Arc<(solidcraft_engine::doc::weld::WeldSettings, Arc<ModelState>, solidcraft_engine::weld_beads::WeldPreview)>>,
    /// What the curved beads of the preview keep between its builds, and the request building now.
    editor: Arc<OpenEditor>,
    /// Since when the preview is being built, until the user is told that it is slow.
    since: Option<web_time::Instant>,
    /// Done places the weld before the preview building is ready: curved beads, or an edit that takes long.
    drafted: bool,
    /// The edited fillet whose preview is building, on its model: Done places it so once it has built [`LONG_EDIT`].
    later: Option<(solidcraft_engine::doc::weld::WeldSettings, Arc<ModelState>)>,
    /// The user was told that Done waits for the preview building.
    told_waiting: bool,
    /// The saved weld the previewed one can be fused with, looked for ([`offer_fuse`]).
    fuse: Option<Slot<Option<solidcraft_engine::weld_beads::FuseOffer>>>,
    /// Whether the previewed weld covers those it takes in, and the request that is asked for ([`check_cover`]); none
    /// once it is told.
    cover: Option<(Value, Option<Slot<Cover>>)>,
    /// The parts the previewed bead lies on, looked for ([`members::look`]).
    found: Option<Slot<members::Found>>,
    /// The sizes of the welds each row not shown makes, by its place, and the rows they are read for ([`count_rows`]); none once told.
    count: Option<(String, Option<Slot<Counts>>)>,
}

/// A row's place in the "Will create" list and the sizes of its welds.
type Counts = Vec<(usize, Vec<String>)>;

/// The check that was made, and the first weld it found not covered.
type Cover = (solidcraft_engine::weld_beads::WeldCover, Option<String>);

/// How long a weld may build before the user is told that it is slow.
const SLOW_WELD: std::time::Duration = std::time::Duration::from_secs(20);

/// How long the bead of an edited fillet may build before Done no longer waits for it (a long chain of straight edges,
/// W122): the panel closes, and the bead is built in the background as a curved one is.
const LONG_EDIT: std::time::Duration = std::time::Duration::from_secs(1);

// Workers own revision tokens, never the dialog lifetime. Closing the
// last copy of the editor stops queued branches at the next boundary.
#[derive(Default)]
struct OpenEditor(WeldEdit);

impl Drop for OpenEditor {
    fn drop(&mut self) {
        self.0.next_task();
    }
}

/// What the parts picked give a weld: what the panel offers of its side, All around, corners and ends.
#[derive(Clone)]
struct Joint {
    /// The picks and type it was read for ([`joint_key`]).
    picks: String,
    /// Whether its run is closed round the joint (a ring round a stud or a tube, a cap round a tab).
    closed: bool,
    /// For a fillet, whether it goes round with no corner on its path.
    round_gap: bool,
    /// Why it has no other side on these parts, if it has none.
    no_other: Option<&'static str>,
    /// The types the other side's own weld can have there, if it has one.
    other_types: Option<Vec<&'static str>>,
    /// For a fillet, whether its other side is inside a tube or a box section.
    other_inside: bool,
    /// For a fillet or an edge weld, whether All around would lay nothing more.
    no_around: bool,
    /// Whether All around is on and the joint has another side without it: the bead goes round the part,
    /// on both its sides already.
    around: bool,
}

impl Joint {
    /// The joint `settings` name on `world`, told in `first` before the beads are built.
    fn read(picks: String, settings: &solidcraft_engine::doc::weld::WeldSettings, world: &ModelState, first: &Slot<Joint>) -> Self {
        use solidcraft_engine::weld_beads as wb;
        let joint = Joint {
            picks,
            // (before the build: with its beads comes what it left out)
            closed: wb::weld_runs_closed(settings, world, &[]),
            round_gap: wb::weld_rings_a_gap(settings, world),
            no_other: wb::weld_no_other_side(settings, world),
            other_types: wb::weld_other_side_types(settings, world),
            other_inside: wb::weld_other_side_inside(settings, world),
            no_around: wb::weld_no_way_around(settings, world),
            around: settings.all_around
                && wb::weld_no_other_side(&solidcraft_engine::doc::weld::WeldSettings { all_around: false, ..settings.clone() }, world).is_none(),
        };
        if let Ok(mut slot) = first.lock() {
            *slot = Some(joint.clone());
        }
        joint
    }
}

/// Whether the groove `name` is a flare: a round beside a flat, or two rounds.
fn flare_named(name: &str) -> bool {
    solidcraft_engine::doc::weld::FLARE_GROOVES.contains(&name)
}

/// The weld type and the picks of the weld shown, which a [`Joint`] is read for.
fn joint_key(state: &WeldDialog, items: &[Sel]) -> String {
    format!("{:?} {:?}", state.panel.weld_type, row_items(state, items))
}

/// Where the size arrows of the side being edited stand on the joint of `items`, the view's picks: none until it is previewed, so none stay
/// on the joint picked before where the new picks are refused (W63).
pub(crate) fn size_arrows(state: &WeldDialog, items: &[Sel]) -> Option<Vec<solidcraft_engine::doc::weld_build::SizeArrow>> {
    let side = if state.panel.edits_other() { &state.other_arrows } else { &state.size_arrows };
    let (joint, arrows) = side.as_ref()?;
    (*joint == joint_key(state, items)).then(|| arrows.clone())
}

/// Take what was read of the joint picked into the panel; `closed` and `no_other` as its bead tells them
/// too, once there is one. Whether a side was chosen that the joint has not: it is back on the arrow
/// side, and the panel says why ([`WeldDialog::side_lost`]).
fn take_joint(state: &mut WeldDialog, joint: &Joint, closed: bool, no_other: Option<&'static str>) -> bool {
    read_closed(state, closed);
    let same = state.joint_read == joint.picks;
    let chosen = state.panel.both_sides || state.panel.side != 0;
    state.panel.round_gap = joint.round_gap;
    state.panel.other_inside = joint.other_inside;
    state.panel.no_way_around = joint.no_around;
    state.panel.no_other_side = no_other;
    state.panel.other_types.clone_from(&joint.other_types);
    // All around only holds the side chosen, and the bead is on both: nothing is lost (B18-U6)
    let around = joint.around && joint.no_other.is_some();
    // (one taken back for the groove read, [`follow_picks`], is still said once it is built so)
    let by_groove = state.side_lost.filter(|why| same && !chosen && state.panel.no_groove_behind() == Some(*why));
    state.side_lost = no_other.filter(|_| !around && (chosen || (same && state.side_lost.is_some()))).or(by_groove);
    if no_other.is_none() {
        state.panel.side_back();
    }
    state.joint_read.clone_from(&joint.picks);
    let lost = chosen && no_other.is_some();
    if lost && around {
        state.panel.side_kept = Some((state.panel.side, state.panel.both_sides));
    }
    if lost {
        (state.panel.side, state.panel.both_sides) = (0, false);
    }
    lost && !around
}

/// Undo or Redo put `state` back in the open panel, in the place of `was`: the ghost bead in the view is still that of
/// the boxes and picks of `was`, and an answer to the work running when `state` was kept may be taken already. So the
/// bead is built again, and what was being read is read again. The build that runs for `was` goes along: the new one
/// waits for it as after any change, so that quick presses start one more build and not one each.
pub(crate) fn values_back(was: &mut WeldDialog, state: &mut WeldDialog) {
    let kept = std::mem::take(&mut state.jobs);
    if kept.split.is_some() {
        state.mixed.from.clear();
    }
    if kept.tell.is_some() {
        state.told_from.clear();
    }
    if kept.sheets.is_some() {
        state.sheets_read.clear();
    }
    state.previewed.clear();
    state.jobs = Jobs { build: was.jobs.build.take(), last: kept.last, editor: kept.editor, ..Jobs::default() };
}

/// Done pressed (`waiting`) before the joint was known not to have the side chosen: the weld on the
/// arrow side is another than the one asked for, so it is not placed until Done is pressed again.
fn hold_done(app: &mut SolveApp, waiting: &mut Option<bool>) {
    if waiting.take().is_some() {
        app.set_status("Not placed: this joint has no other side. The weld is back on the arrow side: press Done to place it there.", false);
    }
}

/// Grey what the joint picked may not have while the work on the picks (`running`) goes on (B16-U1), and
/// hold Done for a side chosen before it is known: curved beads are placed before they are built.
fn hold_unread(d: &mut Dialog, running: bool) {
    let items: Vec<Sel> = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    let Kind::Weld(state) = &mut d.kind else { return };
    let picks = joint_key(state, &items);
    let awaited = running && !items.is_empty() && !state.panel.floating;
    let (joint, bead) = (awaited && state.joint_read != picks, awaited && state.bead_read != picks);
    (state.panel.joint_unread, state.panel.bead_unread) = (joint, bead);
    d.op_auto.pending |= joint && (state.panel.both_sides || state.panel.side != 0);
}

/// A preview worked out off the window thread.
struct Built {
    /// The request it was built for: curved beads stop when a newer one comes.
    task: WeldTask,
    /// Its beads, what the user is told about them and its path's length, or why there are none.
    beads: Result<solidcraft_engine::weld_beads::WeldPreview, String>,
    /// For a butt weld, the shape of the groove the plates are cut to.
    groove: Option<&'static str>,
    /// What the parts give it.
    joint: Joint,
    /// For a seam weld, whether it is a stake weld (into a web standing under the skin).
    stake: bool,
    /// For a stake weld, its width at the faying surface: the size its symbol carries.
    stake_size: Option<f64>,
    /// For a plug weld, whether it only fills its hole shut, no part lying under it.
    hole_shut: bool,
    /// For a plug weld, how wide its hole is where the parts meet, whether it is a slot and how long one is.
    plug_hole: Option<(f64, bool, Option<f64>)>,
    /// For a butt weld, whether it joins a T whose stem is cut from one face only.
    t_one_face: bool,
    /// For a butt weld, whether it can have the level face alone.
    level_only: bool,
    /// For a butt weld, whether a fillet can lie on top of its groove.
    takes_fillet: Option<bool>,
    /// For a fillet, how many times its throat its equal legs are in its corner, on the arrow side and on
    /// the other.
    legs_per_throat: [Option<f64>; 2],
    /// What its size arrows stand on.
    size_arrows: Option<solidcraft_engine::doc::weld_build::SizesShown>,
    /// The same for the other side's own weld, with that weld alone.
    other_arrows: Option<(solidcraft_engine::doc::weld_build::SizesShown, solidcraft_engine::doc::weld::WeldSettings)>,
    /// What it was built from: the weld and the model.
    from: (solidcraft_engine::doc::weld::WeldSettings, Arc<ModelState>),
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Jobs")
    }
}

/// `work` on its own thread (in place where there are none: the web build, tests), on the design's
/// kernel (`Document::runs_on`) as a command is: OK places the beads made here.
fn off_thread<T: Send + 'static, F: FnOnce() -> T + Send + 'static>(runs_on: RunsOn, work: F) -> Slot<T> {
    let slot: Slot<T> = Arc::new(Mutex::new(None));
    let held = Arc::new(Mutex::new(Some(work)));
    let run = move |held: &Mutex<Option<F>>, slot: &Mutex<Option<T>>| {
        let work = held.lock().ok().and_then(|mut w| w.take());
        if let Some(work) = work {
            let out = runs_on.run(work);
            if let Ok(mut s) = slot.lock() {
                *s = Some(out);
            }
        }
    };
    #[cfg(not(test))]
    {
        let (h, s, run) = (held.clone(), slot.clone(), run.clone());
        if solidcraft_engine::kernel::kernel_thread("weld-preview").spawn(move || run(&h, &s)).is_ok() {
            return slot;
        }
    }
    run(&held, &slot);
    slot
}

/// The result in `slot`, once there.
fn take<T>(slot: &Slot<T>) -> Option<T> {
    slot.lock().ok().and_then(|mut s| s.take())
}

/// The beads of the weld the panel would place, shared with the view.
#[derive(Clone, Default)]
pub(crate) struct Preview(Arc<Mutex<PreviewBeads>>);

/// How the previewed beads look: the colour chosen for them (W68; none: ghost white) and their
/// process's texture (W73), with the colour of their own again, which the texture tints.
type Style = (Option<[u8; 3]>, Option<(solidcraft_engine::doc::weld_process::Look, Option<[u8; 3]>)>);

fn style_of(p: &WeldPanelState) -> Style {
    let colour = crate::weld_panel::symbol::bead_colour(p).unwrap_or(None).or(p.standard_bead);
    let kind = p.weld_type.info().label.strip_prefix("ui.weld.type.").unwrap_or_default();
    let look = (!p.plain_texture).then(|| solidcraft_engine::doc::weld_process::look_for(kind, &p.process)).flatten();
    (colour, look.map(|look| (look, colour)))
}

/// `bead` in the colour a preview in `style` has.
fn preview_coloured(bead: Body, style: &Style) -> Body {
    bead.with_color(Some(style.0.map_or(PREVIEW_WHITE, |c| c.map(|v| f32::from(v) / 255.0))))
}

/// Give the beads already previewed the look the panel has now: no weld is built again for it.
fn restyle(state: &mut WeldDialog) {
    let style = style_of(&state.panel);
    if let Ok(mut held) = state.preview.0.lock()
        && held.style != style
    {
        for bead in &mut held.beads {
            bead.body = preview_coloured(bead.body.clone(), &style);
        }
        held.style = style;
        held.generation = held.generation.wrapping_add(1);
        held.shown = None;
    }
}

/// The texture of the open Weld panel's preview bead `name`, and the colour of its own it has; none for any other body.
pub(crate) fn preview_look(app: &SolveApp, name: &str) -> Option<(solidcraft_engine::doc::weld_process::Look, Option<[u8; 3]>)> {
    if !name.contains(" preview ") {
        return None;
    }
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return None };
    state.preview.0.lock().ok()?.style.1
}

/// The path the texture of the open Weld panel's preview bead `name` runs along
/// ([`solidcraft_engine::Session::weld_course`]).
pub(crate) fn preview_course(app: &SolveApp, name: &str) -> Option<Arc<solidcraft_engine::weld_beads::Course>> {
    if !name.contains(" preview ") {
        return None;
    }
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return None };
    state.preview.0.lock().ok()?.course.clone()
}

#[derive(Default)]
struct PreviewBeads {
    beads: Vec<ModelBody>,
    /// How they look.
    style: Style,
    /// The path their texture runs along, for a seam's several bodies.
    course: Option<Arc<solidcraft_engine::weld_beads::Course>>,
    /// The ghost corners (pg2 W2): the bead a click on each corner would give there, drawn see
    /// through with its edges dashed, and those edges.
    ghosts: Vec<(ModelBody, Vec<Vec<[f64; 3]>>)>,
    /// A spot not clicked yet, under the pointer, and the hover it was worked out for.
    spot: Option<Spot>,
    spot_at: String,
    /// Counts the changes of `beads`.
    generation: u64,
    /// The world last drawn with them: the world, the generation, the world with the beads.
    shown: Option<(Weak<ModelState>, u64, Arc<ModelState>)>,
}

/// A spot weld under the pointer before it is clicked: a disc `across` wide lying on the face at
/// `at`, where the face looks along `normal`. The view paints it over the model
/// (`viewport::paint_weld_spot`); no body is made for it, so the model is not drawn again each
/// time the pointer moves.
#[derive(Clone, Copy)]
pub(crate) struct Spot {
    pub(crate) at: [f64; 3],
    pub(crate) normal: [f64; 3],
    pub(crate) across: f64,
}

/// The spot under the pointer while the Weld panel places spot welds.
pub(crate) fn hover_spot(app: &SolveApp) -> Option<Spot> {
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return None };
    let held = state.preview.0.lock().ok()?;
    held.spot
}

impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Preview")
    }
}

/// The preview's colour: ghost white with a tint of weld blue (placed beads are weld blue).
const PREVIEW_WHITE: [f32; 3] = [0.72, 0.83, 1.0];

/// How much of the preview bead the view draws: a see-through ghost.
pub(crate) const PREVIEW_OPACITY: f64 = 0.5;

/// A ghost corner's colour (pg2 W2): white, the other shape a click there gives.
const GHOST_WHITE: [f32; 3] = [1.0, 1.0, 1.0];

/// How much of a ghost corner the view draws: fainter than the preview it lies on.
pub(crate) const GHOST_OPACITY: f64 = 0.3;

/// Whether `name` is a ghost corner of the open Weld panel's preview ("W1 preview ghost 1").
pub(crate) fn is_ghost(app: &SolveApp, name: &str) -> bool {
    name.contains(" preview ghost ") && is_preview(app, name)
}

/// The edges of the Weld panel's ghost corners, as lines the view draws dashed.
pub(crate) fn ghost_edges(state: &WeldDialog) -> Vec<Vec<[f64; 3]>> {
    let Ok(held) = state.preview.0.lock() else { return Vec::new() };
    held.ghosts.iter().flat_map(|(_, edges)| edges.iter().cloned()).collect()
}

/// Whether the panel's preview is being built: its card then shows the spinner of every tool's preview.
pub(crate) fn building(d: &Dialog) -> bool {
    matches!(&d.kind, Kind::Weld(state) if state.jobs.build.is_some())
}

/// Whether the Weld panel is open: its preview and the placed beads are then drawn but never
/// picked ([`crate::viewport::weld_ghost`]), so every click goes to the part under them.
pub(crate) fn is_open(app: &SolveApp) -> bool {
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Weld(_)))
}

/// The open Weld panel's preview beads by name while one of its drag arrows is being dragged
/// (W87): the view lights them ghostly yellow, as a weld under the pointer.
pub(crate) fn dragged_preview(app: &SolveApp) -> Vec<String> {
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return Vec::new() };
    if !state.arrow_dragged {
        return Vec::new();
    }
    state.preview.0.lock().map(|held| held.beads.iter().map(|b| b.name.clone()).collect()).unwrap_or_default()
}

/// Whether `name` is a bead of the open Weld panel's preview ("W1 preview 1").
pub(crate) fn is_preview(app: &SolveApp, name: &str) -> bool {
    name.contains(" preview ") && matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Weld(_)))
}

/// `world` with the bead the open Weld panel would place, if it has one, in the place of the beads
/// the weld it edits has now.
pub(crate) fn with_preview(app: &SolveApp, world: Arc<ModelState>) -> Arc<ModelState> {
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return world };
    let Ok(mut held) = state.preview.0.lock() else { return world };
    if held.beads.is_empty() {
        return world;
    }
    if let Some((w, generation, shown)) = &held.shown
        && *generation == held.generation
        && w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &world))
    {
        return shown.clone();
    }
    let mut st = (*world).clone();
    if let Some(id) = state.editing {
        let placed = app.session.weld_bead_names(&[id]);
        st.bodies.retain(|b| !placed.contains(&b.name));
    }
    st.bodies.extend(held.beads.iter().cloned());
    st.bodies.extend(held.ghosts.iter().map(|(ghost, _)| ghost.clone()));
    let shown = Arc::new(st);
    held.shown = Some((Arc::downgrade(&world), held.generation, shown.clone()));
    shown
}

/// Whether the clicks `items` lie on a hollow section's end ([`solidcraft_engine::doc::weld_build::on_hollow`]).
fn on_hollow(world: &ModelState, items: &[Sel]) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_engine::doc::weld_build::on_hollow(&parts, &face_and_edge_picks(items))
}

/// The faces and edges among the clicks `items`: the part, the index, whether an edge, the point.
fn face_and_edge_picks(items: &[Sel]) -> Vec<(&str, usize, bool, [f64; 3])> {
    items
        .iter()
        .filter_map(|sel| match sel {
            Sel::Face { body, index, point } => Some((body.as_str(), *index, false, [point.x, point.y, point.z])),
            Sel::Edge { body, index, point } => Some((body.as_str(), *index, true, [point.x, point.y, point.z])),
            _ => None,
        })
        .collect()
}

/// Whether the clicks `items` lie on a touching mitre's seam ([`solidcraft_engine::doc::weld_build::on_mitre`]).
fn on_mitre(world: &ModelState, items: &[Sel], butt: bool) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_engine::doc::weld_build::on_mitre(&parts, &face_and_edge_picks(items), butt)
}

/// The weld type a name in weld.create stands for.
fn type_named(name: &str) -> Option<WeldType> {
    crate::weld_panel::TYPES.iter().find(|t| t.label.strip_prefix("ui.weld.type.") == Some(name)).map(|t| t.weld_type)
}

/// `world` with the bodies the view shows and those picked in `items`: a hidden one names no joint.
fn as_shown(app: &SolveApp, world: Arc<ModelState>, items: &[Sel]) -> Arc<ModelState> {
    let picked = |name: &str| items.iter().any(|sel| matches!(sel, Sel::Face { body, .. } | Sel::Edge { body, .. } if body == name));
    let counts = |name: &str| app.body_visible(name) || picked(name);
    if world.bodies.iter().all(|b| counts(&b.name)) {
        return world;
    }
    let mut shown = ModelState::clone(&world);
    shown.bodies.retain(|b| counts(&b.name));
    Arc::new(shown)
}

/// The weld type the clicks mean, told on another thread from the model `world`
/// ([`solidcraft_engine::doc::weld_build::weld_type_for`]): the joint the clicked faces or edges
/// name, a fillet round a rod, a plug from a hole's wall. Only points clicked: a spot weld.
fn start_telling(runs_on: &RunsOn, world: Arc<ModelState>, items: &[Sel]) -> Option<Slot<Option<&'static str>>> {
    let picks: Vec<(String, usize, bool, [f64; 3])> = items
        .iter()
        .filter_map(|sel| match sel {
            Sel::Face { body, index, point } => Some((body.clone(), *index, false, [point.x, point.y, point.z])),
            Sel::Edge { body, index, point } => Some((body.clone(), *index, true, [point.x, point.y, point.z])),
            _ => None,
        })
        .collect();
    if picks.is_empty() {
        let points = items.iter().any(|s| matches!(s, Sel::Vertex { .. }));
        return points.then(|| Arc::new(Mutex::new(Some(Some("spot")))));
    }
    Some(off_thread(runs_on.clone(), move || {
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let picks: Vec<(&str, usize, bool, [f64; 3])> = picks.iter().map(|(n, i, e, p)| (n.as_str(), *i, *e, *p)).collect();
        let started = web_time::Instant::now();
        let told = solidcraft_engine::doc::weld_build::weld_type_for(&parts, &picks);
        if std::env::var_os("PG_FRAME_TRACE").is_some() {
            solidcraft_engine::note!("APP weld type told in {:.2} s", started.elapsed().as_secs_f64());
        }
        told
    }))
}

/// The welds a selection makes ([`solidcraft_engine::doc::weld_build::welds_for`]): each a type
/// and its picks' indices in the view's, the feet of one joint a weld each, the picks left out with why, and
/// [`Mixed::feet`].
type Split = (Vec<(&'static str, Vec<usize>)>, Vec<(usize, &'static str)>, Vec<Feet>);

/// Whether `p` is a fillet that runs on over the openings of its joint: all around, with a From/To or in
/// lengths (w305). Then two feet of one joint are one weld.
fn runs_over_openings(p: &WeldPanelState) -> bool {
    let other = p.both_sides && p.other.as_deref().is_some_and(|other| other.extent);
    p.weld_type == WeldType::Fillet && (p.all_around || p.extent || other || p.in_rows(false) || p.in_rows(true))
}

/// The welds the clicks make, split on another thread from the model `world` (#24180 W7): only
/// for two picks or more, which may name joints of different types. With the type `chosen` in the
/// panel they are all of that type.
fn start_splitting(runs_on: &RunsOn, world: Arc<ModelState>, items: &[Sel], chosen: Option<&'static str>) -> Option<Slot<Split>> {
    // (a pick weld.create does not take is in no weld and never left out)
    let picks: Vec<(usize, String, usize, bool, [f64; 3])> = items
        .iter()
        .enumerate()
        .filter_map(|(k, sel)| match sel {
            Sel::Face { body, index, point } => Some((k, body.clone(), *index, false, [point.x, point.y, point.z])),
            Sel::Edge { body, index, point } => Some((k, body.clone(), *index, true, [point.x, point.y, point.z])),
            Sel::Vertex { point, .. } => Some((k, String::new(), 0, false, [point.x, point.y, point.z])),
            _ => None,
        })
        .collect();
    (picks.len() >= 2).then(|| {
        off_thread(runs_on.clone(), move || {
            let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
            let named: Vec<(&str, usize, bool, [f64; 3])> = picks.iter().map(|(_, n, i, e, p)| (n.as_str(), *i, *e, *p)).collect();
            let (welds, left) = match chosen {
                Some(kind) => (solidcraft_engine::doc::weld_build::welds_of_type(&parts, &named, kind), Vec::new()),
                None => solidcraft_engine::doc::weld_build::welds_for(&parts, &named),
            };
            let item = |i: usize| picks[i].0;
            let together = solidcraft_engine::doc::weld_build::feet_together(&parts, &named, &welds).unwrap_or_default();
            let mut feet: Vec<Feet> = Vec::new();
            for (_, all) in together.iter().filter(|(kind, _)| *kind == "fillet") {
                let of_joint = welds.iter().filter(|(kind, taken)| *kind == "fillet" && taken.iter().all(|i| all.contains(i)));
                let each: Vec<Vec<usize>> = of_joint.map(|(_, taken)| taken.iter().map(|&i| item(i)).collect()).collect();
                if each.len() > 1 {
                    feet.push((all.iter().map(|&i| item(i)).collect(), each));
                }
            }
            let welds = welds.into_iter().map(|(kind, taken)| (kind, taken.into_iter().map(item).collect())).collect();
            (welds, left.into_iter().map(|(i, why)| (item(i), why)).collect(), feet)
        })
    })
}

/// The welds a selection of sketch curves and contours makes, one per connected run
/// ([`solidcraft_engine::doc::weld_path::connected_runs`]), told on another thread from the model
/// `world`: all of the type the panel shows, as a sketch names none. None where they are one weld as
/// picked: a layer, which fills every outline, and tacks at points picked too.
fn start_splitting_sketched(runs_on: &RunsOn, world: Arc<ModelState>, items: &[Sel], shown: WeldType) -> Option<Slot<Split>> {
    use solidcraft_engine::doc::weld_path::{PathPick, connected_runs};
    let kind = shown.info().label.strip_prefix("ui.weld.type.").filter(|_| shown != WeldType::Surfacing && items.len() >= 2)?;
    let picks: Vec<(u64, PathPick)> = items
        .iter()
        .map(|sel| match sel {
            Sel::Profile { sketch, index } => Some((*sketch, PathPick::Contour(*index))),
            _ => sketch_curve(sel).map(|(sketch, id)| (sketch, PathPick::Curve(id.to_owned()))),
        })
        .collect::<Option<_>>()?;
    Some(off_thread(runs_on.clone(), move || {
        (connected_runs(&world, &picks).into_iter().map(|taken| (kind, taken)).collect(), Vec::new(), Vec::new())
    }))
}

/// The picks of the weld the panel shows: of a selection of several types, the highlighted
/// row's only.
fn row_items(state: &WeldDialog, items: &[Sel]) -> Vec<Sel> {
    match state.mixed.rows.get(state.mixed.at) {
        Some((taken, _)) => taken.iter().filter_map(|&i| items.get(i).cloned()).collect(),
        None => items.to_vec(),
    }
}

/// Row `k` of the "Will create" list shown in the panel: the settings shown so far kept with
/// their row, row `k`'s put in the panel.
fn show_row(state: &mut WeldDialog, k: usize) {
    let mixed = &mut state.mixed;
    if k == mixed.at || k >= mixed.rows.len() {
        return;
    }
    if let Some(row) = mixed.rows.get_mut(mixed.at) {
        row.1 = state.panel.clone();
    }
    mixed.at = k;
    state.panel = mixed.rows[k].1.clone();
    // (its sheet is read again: its corner's throat goes by it)
    if let Some((key, _)) = &mut state.panel.auto_size {
        key.clear();
    }
    state.told_type = Some(state.panel.weld_type);
}

/// The type chosen in the panel that all the clicks are of; none where they tell it.
fn chosen_type(state: &WeldDialog) -> Option<&'static str> {
    // (a type changed in one row of several types is that row's alone)
    let (at, shown) = (state.mixed.at, state.panel.weld_type);
    let one_type = state.mixed.rows.iter().enumerate().all(|(k, row)| k == at || row.1.weld_type == shown);
    if state.type_chosen && one_type { state.panel.weld_type.info().label.strip_prefix("ui.weld.type.") } else { None }
}

/// The split of the clicks `items` taken: picks of several types become the rows of the "Will create"
/// list, a row that was there before, its picks the same or one more or fewer, with its own settings, any other
/// starting from the panel's with its own type picked; picks of one type (or none) are one weld, as before.
/// The row shown stays shown. Gives the old rows that a pick made one weld and whose settings that weld does not
/// have, each after the row whose it has.
fn take_split(state: &mut WeldDialog, (welds, left, feet): Split, items: &[Sel]) -> Vec<[usize; 2]> {
    let chosen = chosen_type(state).is_some();
    let old = std::mem::take(&mut state.mixed);
    let picked = |all: &[Sel], row: &[usize]| row.iter().filter_map(|&i| all.get(i).cloned()).collect::<Vec<Sel>>();
    let within = |a: &[Sel], b: &[Sel]| !a.is_empty() && a.iter().all(|sel| b.contains(sel));
    let before: Vec<Vec<Sel>> = old.rows.iter().map(|row| picked(&old.items, &row.0)).collect();
    // the old row of the picks `taken`, true where it had just these; with none, a row that picks were added to or
    // taken out of, the one shown first
    let row_of = |taken: &[usize]| -> Option<(usize, bool)> {
        let own = picked(items, taken);
        if let Some(same) = before.iter().position(|row| *row == own) {
            return Some((same, true));
        }
        let on = |k: &usize| before.get(*k).is_some_and(|row| within(row, &own) || within(&own, row));
        std::iter::once(old.at).chain(0..before.len()).find(on).map(|k| (k, false))
    };
    // (the row shown has its settings in the panel)
    let set = |k: usize| if k == old.at { state.panel.clone() } else { old.rows[k].1.clone() };
    let kept = |kind: &str, taken: &[usize]| {
        let (k, same) = row_of(taken)?;
        let mut panel = set(k);
        // (a type the picks named follows what they name now; one set by hand stays)
        let told = old.told.iter().find(|(_, row)| *row == old.rows[k].0).and_then(|(kind, _)| type_named(kind));
        if !same && !chosen && told == Some(panel.weld_type) {
            panel.pick_type(type_named(kind)?);
        }
        Some(panel)
    };
    let fresh = |kind: &str| {
        let mut panel = state.panel.clone();
        panel.pick_type(type_named(kind)?);
        // (the row shown read its own plates, not these)
        panel.both_sides &= !panel.both_by_groove;
        (panel.groove_read, panel.read_groove, panel.both_by_groove) = (false, None, false);
        Some(panel)
    };
    let mut rows: Vec<(Vec<usize>, WeldPanelState)> =
        welds.iter().filter_map(|(kind, taken)| Some((taken.clone(), kept(kind, taken).or_else(|| fresh(kind))?))).collect();
    // (a foot clicked beside one that has its row is set as that one is, not as the row shown)
    for joint in &feet {
        let (all, each) = joint;
        let own = kept("fillet", all).or_else(|| each.iter().find_map(|foot| kept("fillet", foot)));
        let Some(panel) = own.or_else(|| rows.iter().find(|row| each.contains(&row.0)).map(|row| row.1.clone())) else { continue };
        // (a foot set to another type by hand stays a weld of its own)
        let fillets = rows.iter().filter(|row| each.contains(&row.0)).all(|row| row.1.weld_type == WeldType::Fillet);
        if runs_over_openings(&panel) && fillets {
            feet_as_one(&mut rows, joint, panel);
        } else {
            rows.iter_mut().filter(|row| each.contains(&row.0) && row_of(&row.0).is_none()).for_each(|row| row.1 = panel.clone());
        }
    }
    let at = rows.iter().position(|row| row_of(&row.0).is_some_and(|(k, _)| k == old.at)).unwrap_or(0);
    let one = match welds.as_slice() {
        // (one pick left is not split: it keeps the settings of its row)
        [] => row_of(&(0..items.len()).collect::<Vec<_>>()).filter(|&(_, same)| same).map(|(k, _)| set(k)),
        // (points alone name a spot weld, which the type told goes by faces for: a face picked with them may name none)
        [(kind, taken)] => kept(kind, taken).or_else(|| fresh(kind).filter(|_| *kind == "spot")),
        _ => rows.get(at).map(|row| row.1.clone()),
    };
    // (a row that another weld goes on from is not gone)
    let goes_on = |k: usize| welds.iter().any(|(_, taken)| row_of(taken).is_some_and(|(row, _)| row == k));
    let taken_in = |taken: &[usize]| {
        let (own, kept) = (picked(items, taken), row_of(taken).map(|(k, _)| k));
        let gone = |&k: &usize| !goes_on(k) && within(&before[k], &own);
        let differs = |k: usize| kept.filter(|&kept| panel_params(&set(k)) != panel_params(&set(kept))).map(|kept| [kept, k]);
        (0..before.len()).filter(gone).filter_map(differs).collect::<Vec<_>>()
    };
    let joined: Vec<[usize; 2]> = welds.iter().flat_map(|(_, taken)| taken_in(taken)).collect();
    // (whether its path closes is read for each row of other picks anew, and the welds it makes)
    for (_, panel) in rows.iter_mut().filter(|(taken, _)| !row_of(taken).is_some_and(|(_, same)| same)) {
        path_ring(panel, false, true);
        panel.steps.clear();
    }
    let mut at = at;
    if rows.len() < 2 {
        rows.clear();
        at = 0;
    }
    if let Some(panel) = one {
        state.panel = panel;
        state.told_type = Some(state.panel.weld_type);
    }
    let told = if chosen { Vec::new() } else { welds };
    state.mixed = Mixed { rows, at, left, from: old.from, items: items.to_vec(), feet, told };
    joined
}

/// Told in the panel, until the picks change again: whose settings went where a pick made several rows one weld
/// (`joined`, as [`take_split`] gives them).
fn tell_joined(app: &SolveApp, state: &mut WeldDialog, joined: &[[usize; 2]]) {
    const JOINED: &str = "ui.weld.notice.rows_joined";
    let rows = state.mixed.rows.iter_mut().map(|row| &mut row.1);
    rows.chain([&mut state.panel]).for_each(|panel| panel.notices.retain(|notice| notice.message != JOINED));
    for &[kept, gone] in joined {
        let text = tr!("ui.weld.notice.rows_joined", kept = &nth_number(app, kept), gone = &nth_number(app, gone)).to_string();
        state.panel.notices.push(WeldNotice { kind: NoticeKind::Warn, message: JOINED, text: Some(text), action: None });
    }
}

/// The rows of the feet `each` of one joint made one, of all its picks and with the settings `panel`, in the
/// place of the first; that place.
fn feet_as_one(rows: &mut Vec<(Vec<usize>, WeldPanelState)>, (all, each): &Feet, panel: WeldPanelState) -> usize {
    let at = rows.iter().position(|row| each.contains(&row.0)).unwrap_or(rows.len());
    rows.retain(|row| !each.contains(&row.0));
    rows.insert(at, (all.clone(), panel));
    at
}

/// Whether a size typed for the row `gone` is not the row `kept`'s. One the panel `set` itself is no loss.
fn size_lost(set: &[[String; 2]], gone: &WeldPanelState, kept: &WeldPanelState) -> bool {
    // (of throat and leg the one the weld is sized by: the other follows it)
    let same = |a: &str, z: &str| if gone.size_by_leg { z == gone.size.z } else { a == gone.size.a };
    let own = same(&gone.opening.a, &gone.opening.z) || set.iter().any(|[a, z]| same(a, z));
    let sizes = |p: &WeldPanelState| panel_params(p).ok().and_then(|sent| sent["size"].as_object().cloned()).unwrap_or_default();
    let kept = sizes(kept);
    sizes(gone).iter().any(|(key, typed)| kept.get(key) != Some(typed) && !(own && matches!(key.as_str(), "a" | "z")))
}

/// The feet of the joint the panel's row is on made one weld as All around, From/To or lengths go on in the panel,
/// and a weld each, all set as the panel shows, as they go off. Every other row stays as it is. Where the rows
/// changed, gives the shown row with each one whose typed size it has not, for [`tell_joined`].
fn follow_feet(state: &mut WeldDialog) -> Option<Vec<[usize; 2]>> {
    if state.panel.weld_type != WeldType::Fillet || state.mixed.feet.is_empty() {
        return None;
    }
    let (whole, mixed) = (runs_over_openings(&state.panel), &mut state.mixed);
    let shown = mixed.rows.get(mixed.at).map(|row| row.0.clone());
    // (no rows: the picks are one weld, all on that joint)
    let on = |(all, each): &&Feet| shown.as_ref().map_or(!whole, |row| if whole { each.contains(row) } else { row == all });
    let joint = mixed.feet.iter().find(on).cloned()?;
    let mut joined = Vec::new();
    if whole {
        // (a foot changed to another type by hand stays a weld of its own)
        let fillet = |foot: &Vec<usize>| {
            let row = mixed.rows.iter().position(|row| row.0 == *foot);
            row.is_some_and(|k| k == mixed.at || mixed.rows[k].1.weld_type == WeldType::Fillet)
        };
        if !joint.1.iter().all(fillet) {
            return None;
        }
        let lost = |k: &usize| {
            let (picks, gone) = &mixed.rows[*k];
            *k != mixed.at && joint.1.contains(picks) && size_lost(&state.sizes_set, gone, &state.panel)
        };
        joined.extend((0..mixed.rows.len()).filter(lost).map(|k| [mixed.at, k]));
        mixed.at = feet_as_one(&mut mixed.rows, &joint, state.panel.clone());
        if mixed.rows.len() < 2 {
            mixed.rows.clear();
            mixed.at = 0;
        }
    } else {
        let mut panel = state.panel.clone();
        panel.steps.clear();
        let feet = joint.1.into_iter().map(|foot| (foot, panel.clone()));
        if mixed.rows.is_empty() {
            mixed.rows = feet.collect();
        } else {
            mixed.rows.splice(mixed.at..=mixed.at, feet);
        }
    }
    Some(joined)
}

/// What the type told for `items` goes by ([`start_telling`]): the faces and edges picked, the
/// point of the first, and whether points are picked. Another spot clicked on a face already
/// picked tells nothing new, so the preview does not wait for the type again (150–440 ms a click
/// on lapped sheets); a click on another face, of any part, is told afresh (an inside corner).
/// shortcut: the later points on a face picked before are not read, though a face looking across
/// a gap is read at every point; read them if one face is ever both a lap and a groove wall.
fn tell_key(items: &[Sel]) -> String {
    let mut picked: Vec<(&str, usize, bool)> = Vec::new();
    let mut first = None;
    for sel in items {
        let (body, index, edge, point) = match sel {
            Sel::Face { body, index, point } => (body, *index, false, point),
            Sel::Edge { body, index, point } => (body, *index, true, point),
            _ => continue,
        };
        first.get_or_insert(point);
        if !picked.contains(&(body.as_str(), index, edge)) {
            picked.push((body.as_str(), index, edge));
        }
    }
    let points = items.iter().any(|s| matches!(s, Sel::Vertex { .. }));
    format!("{picked:?} {first:?} {points}")
}

/// `text` with its whole millimetres written as the panel's boxes write them: 120 mm, not 120.0 mm.
fn whole_mm(text: &str) -> String {
    text.replace(".00 mm", " mm").replace(".0 mm", " mm")
}

/// Show `built` as the preview: its beads ghost white in the view, or why the weld cannot be
/// placed in red under the panel.
fn show_preview(state: &mut WeldDialog, built: Result<solidcraft_engine::weld_beads::WeldPreview, String>) {
    // the builder's words in the design's unit (item 18)
    let (unit, scale) = (state.panel.unit.0.clone(), state.panel.unit.1);
    let worded = |text: &str| whole_mm(&solidcraft_engine::weld_beads::in_unit(text, &unit, scale));
    let (beads, course) = match built {
        Ok(built) => {
            state.why = None;
            state.notes = built.notes.iter().map(|n| worded(n)).collect();
            state.panel.steps = built.steps.iter().map(|one| worded(&one.size)).collect();
            // (lengths that could not be laid tell no path: the one they were counted along is kept, or
            // it would be asked for again by turns with them)
            let laid_whole = built.path_length.is_none()
                && !built.beads.is_empty()
                && (state.panel.in_rows(false) || state.panel.in_rows(true) || state.panel.extent);
            if !laid_whole {
                state.panel.path_told(built.path_length);
                let new = state.editing.is_none();
                path_ring(&mut state.panel, built.path_closes, new);
            }
            // (no length told is no sign of it: lengths that could not be laid tell none either, and
            // From/To dropped for that came back with the next preview, for ever)
            state.panel.no_path = built.notices.contains(&solidcraft_engine::doc::weld_build::WeldNotice::NoPath);
            state.panel.depth_may_change = built.notices.contains(&solidcraft_engine::doc::weld_build::WeldNotice::DepthMayChange);
            state.panel.keep_what_a_fill_has();
            state.panel.built = built.notices;
            state.panel.limits_told();
            state.panel.layers_told();
            state.panel.path_run = built.path_run;
            state.panel.fit_typed_count();
            // (the other side's own lengths are counted along the same path)
            state.panel.other_in_step();
            if let Some(other) = state.panel.other.as_deref_mut() {
                other.fit_typed_count();
            }
            state.panel.path_course = built.path_course;
            state.panel.no_hollow = state.panel.built.iter().find_map(|n| match n {
                solidcraft_engine::doc::weld_build::WeldNotice::NoHollow { why } => Some(*why),
                _ => None,
            });
            state.panel.joint_paths = built.joint_paths;
            state.panel.section_runs = built.sections;
            state.panel.no_corners = !built.beads.is_empty() && built.corners.is_empty();
            state.panel.preview_corners = built.corners;
            (built.beads, built.course)
        }
        Err(why) => {
            state.why = Some(worded(&why));
            state.notes.clear();
            state.panel.steps.clear();
            state.panel.built = std::sync::Arc::from([]);
            // (the path's length is kept: how many lengths fit is worked out from it, and with
            // none no other number typed could be tried)
            // (a relief is filled or not a relief's weld: every setting is back for these picks)
            state.panel.no_path = false;
            state.panel.path_run = None;
            state.panel.path_course.clear();
            state.panel.section_runs.clear();
            // (whether the joint has corners is kept as last read: a refusal tells nothing of it)
            state.panel.preview_corners.clear();
            (Vec::new(), None)
        }
    };
    show_beads(state, beads, course);
}

/// `beads` as the preview drawn in the view, in the look the panel has ([`style_of`]), their
/// texture along `course` for a seam's several bodies.
fn show_beads(state: &WeldDialog, beads: Vec<Body>, course: Option<Arc<solidcraft_engine::weld_beads::Course>>) {
    let style = style_of(&state.panel);
    if let Ok(mut held) = state.preview.0.lock() {
        // the ghosts were of the corners before: those of these come with their own build
        held.ghosts.clear();
        held.beads = beads
            .into_iter()
            .enumerate()
            .map(|(k, bead)| ModelBody::new(format!("{} preview {}", state.panel.number, k + 1), preview_coloured(bead, &style), 0))
            .collect();
        held.style = style;
        held.course = course;
        held.generation = held.generation.wrapping_add(1);
        held.shown = None;
    }
}

/// Tell the panel whether the path its weld runs along `closes`. A `new` fillet, butt or edge weld along a sketch path is all
/// around where that ends where it starts (ISO 2553:2019 4.5.2), as one by weld.create is; its mark set by hand otherwise is kept.
fn path_ring(p: &mut WeldPanelState, closes: bool, new: bool) {
    let follows = new && p.floating && p.all_around == p.path_closes && matches!(p.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge);
    p.path_closes = closes;
    if follows {
        p.all_around = closes;
    }
}

/// Tell the panel whether the fillet previewed runs closed round its joint (a ring round a stud
/// or a tube): such a weld is all around, with no ends and no other side to choose. The all
/// around mark follows the read when it changes, so a mark set by hand after that is kept; an
/// edited weld keeps the mark it was saved with. (Not an edge weld whose loop is opened: with the mark,
/// the edge taken off it would be welded all the same.)
fn read_closed(state: &mut WeldDialog, closed: bool) {
    if closed != state.panel.closed_run {
        state.panel.closed_run = closed;
        if state.editing.is_none() || (state.panel.weld_type == WeldType::Edge && !closed) {
            state.panel.all_around = closed;
        }
    }
}

/// Whether a groove `read` is cut from both faces of the plates.
fn from_both_faces(read: Option<&str>) -> bool {
    matches!(read, Some("x" | "k" | "uu" | "jj"))
}

/// The groove `read` from the plates taken into the panel. True where the side chosen cannot be welded with it and is back on
/// the arrow side.
fn take_groove(state: &mut WeldDialog, read: Option<&str>) -> bool {
    let Some(groove) = read.and_then(|g| solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|x| *x == g)) else { return false };
    state.panel.groove = groove;
    // an X, a K, a double U or J is cut from both faces to be welded from both (ISO
    // 9692-1:2003 Table 2 No. 2.5, 2.7, 2.9, 2.11): both sides, as read, until set by hand.
    // A side or Both chosen before the plates were read stays as chosen
    let both = state.panel.both_sides && !state.panel.both_by_groove;
    state.panel.both_by_groove = from_both_faces(read) && !both && state.panel.side == 0;
    state.panel.both_sides = both || state.panel.both_by_groove;
    // (but a single groove does not build from its other side alone, W97: said)
    let lost = if state.panel.side != 0 && !both { state.panel.no_groove_behind() } else { None };
    let back = lost.is_some();
    if back {
        (state.panel.side, state.side_lost) = (0, lost);
    }
    back
}

/// Whether the run is closed, for [`read_closed`], where there is no bead of these picks to tell it: `read` from the
/// parts. That a mitre's seam is a ring only the bead tells, so an edited edge weld's run stays as it was until then:
/// its All around, once taken off, does not come back.
fn closed_so_far(state: &WeldDialog, read: bool) -> bool {
    read || (state.panel.closed_run && state.editing.is_some() && state.panel.weld_type == WeldType::Edge)
}

/// A fillet on sheet metal opens at the sheet's thickness, not at a3 (W111, AlexanderMech 19 Dec):
/// the leg is the thinnest picked sheet's thickness, so the throat is that over root 2 (an equal-leg
/// fillet on a square joint; [`sheet_leg_in_corner`] on another). Set only while the size is still the one the panel set itself (its
/// default, or the last picks' sheet), each time the picks change; picks on no sheet keep it.
/// True while the parts picked are still being read.
fn sheet_fillet_size(app: &SolveApp, state: &mut WeldDialog, items: &[Sel]) -> bool {
    // both boxes, so switching between throat and leg keeps the sheet's size (W391)
    let shown = |p: &WeldPanelState| format!("{} {}", p.size.a, p.size.z);
    let key = format!("{items:?}");
    let size = shown(&state.panel);
    let (last_key, last) = state.panel.auto_size.get_or_insert_with(|| (String::new(), size.clone())).clone();
    if key == last_key || size != last {
        return false;
    }
    let Some(thickness) = thinnest_sheet(app, state, items) else { return true };
    // (the new picks' corner is read with their first beads: [`sheet_leg_in_corner`])
    state.panel.leg_per_throat = std::f64::consts::SQRT_2;
    open_at_sheet(&mut state.panel, thickness);
    state.panel.auto_size = Some((key, shown(&state.panel)));
    state.sizes_set.push([state.panel.size.a.clone(), state.panel.size.z.clone()]);
    false
}

/// [`sheet_fillet_size`] of every fillet row not shown, by its own picks: it may be made without ever being shown.
fn size_rows(app: &SolveApp, state: &mut WeldDialog, items: &[Sel]) -> bool {
    // (the sheet seen stays the shown row's: [`sheet_leg_in_corner`])
    let (at, seen, set) = (state.mixed.at, state.sheet_seen.clone(), state.sizes_set.len());
    let mut reading = false;
    for k in 0..state.mixed.rows.len() {
        let Some((taken, row)) = state.mixed.rows.get_mut(k).filter(|row| k != at && row.1.weld_type == WeldType::Fillet) else { continue };
        let own: Vec<Sel> = taken.iter().filter_map(|&i| items.get(i).cloned()).collect();
        std::mem::swap(&mut state.panel, row);
        reading = sheet_fillet_size(app, state, &own);
        if let Some((_, row)) = state.mixed.rows.get_mut(k) {
            std::mem::swap(&mut state.panel, row);
        }
        if reading {
            break;
        }
    }
    state.sheet_seen = seen;
    // (how many welds each row makes goes by its size)
    if state.sizes_set.len() != set {
        state.jobs.count = None;
    }
    reading
}

/// The size a fillet opened with on a sheet ([`sheet_fillet_size`]) in the corner its beads were built in,
/// now read: the leg stays the sheet's thickness, its throat follows the corner's angle (W479). Only while
/// the size is still the one the panel set. True where the throat changed.
fn sheet_leg_in_corner(state: &mut WeldDialog) -> bool {
    let shown = |p: &WeldPanelState| format!("{} {}", p.size.a, p.size.z);
    let sheet = state.sheet_seen.as_ref().and_then(|(_, thickness)| *thickness);
    let before = shown(&state.panel);
    let ours = state.panel.auto_size.as_ref().is_some_and(|(_, last)| *last == before);
    if sheet.is_none() || !ours || state.editing.is_some() || state.panel.weld_type != WeldType::Fillet {
        return false;
    }
    open_at_sheet(&mut state.panel, sheet);
    let now = shown(&state.panel);
    let changed = now != before;
    if let Some((_, last)) = &mut state.panel.auto_size {
        *last = now;
    }
    if changed {
        state.sizes_set.push([state.panel.size.a.clone(), state.panel.size.z.clone()]);
    }
    changed
}

/// Partial on a butt weld opens at its basic depth, shown in its box, and on sheet no thicker than that
/// half-way through the sheet: as deep as the sheet it was the full weld (B20-U5, B31-U10, B7-U6). Set
/// once for the picks, a depth typed stays. True while the parts picked are still being read.
fn partial_depth(app: &SolveApp, state: &mut WeldDialog, items: &[Sel]) -> bool {
    let key = format!("{items:?}");
    if state.depth_for.as_ref() == Some(&key) {
        return false;
    }
    let Some(sheet) = thinnest_sheet(app, state, items) else { return true };
    let (panel, basic) = (&mut state.panel, crate::weld_panel::PARTIAL_DEPTH);
    let ours = panel.size.s.trim().is_empty() || panel.size.s == panel.shown(panel.depth_opens);
    panel.depth_opens = sheet.filter(|t| *t <= basic).map_or(basic, |t| t / 2.0);
    if ours {
        panel.size.s = panel.shown(panel.depth_opens);
    }
    state.depth_for = Some(key);
    false
}

/// A fillet's size boxes set to a sheet of `thickness`; as they are where there is none.
fn open_at_sheet(p: &mut WeldPanelState, thickness: Option<f64>) {
    let Some(t) = thickness else { return };
    let places = if p.unit.1 > 1.0 { 4 } else { 2 };
    let text = |mm: f64| format!("{:.places$}", mm / p.unit.1).trim_end_matches('0').trim_end_matches('.').to_owned();
    let (a, z) = (text(t / p.leg_per_throat), text(t));
    (p.size.a, p.size.z) = (a, z);
}

/// The thickness of the thinnest sheet among the parts of the picks `items`: a sheet metal part's own,
/// or a solid's that reads as sheet ([`solidcraft_engine::weld_beads::sheet_solid`]), which is read off the window thread, once for
/// the same parts. The outer `None` while it is being read, the inner one where no part is sheet.
fn thinnest_sheet(app: &SolveApp, state: &mut WeldDialog, items: &[Sel]) -> Option<Option<f64>> {
    let mut picked: Vec<String> = items
        .iter()
        .filter_map(|s| match s {
            Sel::Face { body, .. } | Sel::Edge { body, .. } => Some(body.clone()),
            _ => None,
        })
        .collect();
    picked.sort();
    picked.dedup();
    if let Some((_, read)) = state.sheet_seen.as_ref().filter(|(parts, _)| *parts == picked) {
        return Some(*read);
    }
    if state.jobs.thickness.as_ref().is_none_or(|(parts, _)| *parts != picked) {
        let world = crate::open_meshing::session_world(&app.session);
        let model = app.session.model.state();
        let (mut known, mut solids) = (None::<f64>, Vec::new());
        for b in picked.iter().filter_map(|name| world.body(name)) {
            let name = b.source_name.as_deref().unwrap_or(&b.name);
            match model.surface_sheets.iter().find(|s| s.body == name).map(|s| s.sheet.thickness) {
                Some(t) if t.is_finite() && t > 0.0 => known = Some(known.map_or(t, |k| k.min(t))),
                Some(_) => {}
                None => solids.push(b.name.clone()),
            }
        }
        if solids.is_empty() {
            state.jobs.thickness = None;
            state.sheet_seen = Some((picked, known));
            return Some(known);
        }
        let legs = state.panel.mm(&state.panel.opening.a).unwrap_or(0.0) * std::f64::consts::SQRT_2;
        let solid = move |name: &String| solidcraft_engine::weld_beads::sheet_solid(world.body(name)?, legs);
        let read = move || solids.iter().filter_map(solid).chain(known).reduce(f64::min);
        state.jobs.thickness = Some((picked.clone(), off_thread(app.session.doc.runs_on.clone(), read)));
    }
    let read = state.jobs.thickness.as_ref().and_then(|(_, slot)| take(slot))?;
    state.jobs.thickness = None;
    state.sheet_seen = Some((picked, read));
    Some(read)
}

/// The sheets under the picks `items` of a resistance spot or seam, read off the window thread
/// each time the picks change: what the panel proposes a spot's size and offers the looks by.
/// True while they are being read.
fn read_sheets(app: &SolveApp, d: &mut Dialog, items: &[Sel]) -> bool {
    let Kind::Weld(state) = &d.kind else { return false };
    let key = if state.panel.presses_sheets() || state.panel.projects() {
        // (the size proposed for projections goes by their shape too)
        let shape = if state.panel.projects() { state.panel.projection.shape + 1 } else { 0 };
        format!("{:?} {} {shape} {items:?}", state.panel.weld_type, state.mixed.at)
    } else {
        String::new()
    };
    if key != state.sheets_read {
        let asked = if key.is_empty() { None } else { request(d).ok().map(WeldPanelState::for_sheets) };
        let plan = asked.and_then(|p| app.session.weld_preview_plan(&p).ok().flatten());
        let Kind::Weld(state) = &mut d.kind else { return false };
        state.sheets_read = key;
        state.jobs.sheets = plan.map(|(settings, world)| {
            off_thread(app.session.doc.runs_on.clone(), move || solidcraft_engine::weld_beads::weld_pressed_sheets(&settings, &world))
        });
        if state.jobs.sheets.is_none() {
            take_sheets(state, None);
        }
    }
    let Kind::Weld(state) = &mut d.kind else { return false };
    let Some(slot) = &state.jobs.sheets else { return false };
    let Some(read) = take(slot) else { return true };
    state.jobs.sheets = None;
    take_sheets(state, read);
    false
}

/// The sheets read under the picks, taken into the panel: a new spot opens at 5 root t of the
/// thinnest (B25-U4), as a fillet opens at its sheet's thickness, while its size is still one the
/// panel set itself; where no sheets are read, at the size every spot opens with.
fn take_sheets(state: &mut WeldDialog, read: Option<Pressed>) {
    let p = &mut state.panel;
    p.stack_sheets = read.map(|sheets| sheets.sheets);
    p.nugget_unbuilt = read.is_some_and(|sheets| !sheets.nugget);
    p.spot_held = read.and_then(|sheets| sheets.held);
    p.row_unbuilt = read.is_some_and(|sheets| !sheets.row);
    let parts = if p.unit.1 > 1.0 { 10_000.0 } else { 100.0 };
    // (a pitch typed, or saved with the weld, stays)
    if p.weld_type == WeldType::Seam && p.seam_pitch == p.seam_pitch_proposed {
        let pitch = read.and_then(|sheets| sheets.pitch).map(|e| solidcraft_engine::doc::weld_spot::cut_down(e / p.unit.1, parts));
        p.seam_pitch = pitch.map(|e| e.to_string()).unwrap_or_default();
        p.seam_pitch_proposed.clone_from(&p.seam_pitch);
    }
    let own = p.spot_proposed.as_ref().unwrap_or(&p.opening.d);
    if p.weld_type != WeldType::Spot || state.editing.is_some() || p.size.d != *own {
        return;
    }
    let proposed = read.and_then(|sheets| sheets.diameter).map(|d| solidcraft_engine::doc::weld_spot::cut_down(d / p.unit.1, parts));
    let text = proposed.filter(|d| *d > 0.0).map_or_else(|| p.opening.d.clone(), |d| d.to_string());
    p.size.d.clone_from(&text);
    p.spot_proposed = Some(text);
}

/// Both on a T cut from one face (W62, AlexanderMech 21 Dec): the groove in the cut, and behind the stem a
/// fillet of its own, the size a fillet opens with on these parts. Each is then set on its own. True
/// while the parts are still being read.
fn fillet_behind(app: &SolveApp, state: &mut WeldDialog, items: &[Sel]) -> bool {
    let p = &state.panel;
    if !(p.weld_type == WeldType::Butt && p.t_one_face && p.both_sides && p.other.is_none()) {
        return false;
    }
    let mut own = p.clone();
    own.pick_type(WeldType::Fillet);
    own.different_halves = false;
    let Some(thickness) = thinnest_sheet(app, state, items) else { return true };
    open_at_sheet(&mut own, thickness);
    state.panel.other = Some(Box::new(own));
    state.fillet_behind = true;
    false
}

/// Whether the seam picked is a stake weld, as read from the parts. A stake weld is a beam's (ISO 2553:2019
/// 3.23): where the picks turn out to be one, the resistance process a seam opens with becomes a laser's,
/// and that one goes back with other picks (B26-U4). True where the process changed. One set while the
/// picks stand stays, as does an edited weld's.
fn read_stake(state: &mut WeldDialog, stake: bool) -> bool {
    let p = &mut state.panel;
    if std::mem::replace(&mut p.stake, stake) == stake || state.editing.is_some() || p.weld_type != WeldType::Seam {
        return false;
    }
    let (from, to) = if stake { ("22", "52") } else { ("52", "22") };
    if p.process != from || !(stake || state.beam_proposed) {
        return false;
    }
    p.process = to.into();
    state.beam_proposed = stake;
    true
}

/// As the picks change: the type they mean, unless one was chosen in the panel (before or after
/// the clicks); then the bead the panel would place, drawn as its preview, or why it cannot be
/// placed, shown in red. Both are worked out off the window thread; true while they still run.
fn follow_picks(app: &mut SolveApp, d: &mut Dialog) -> bool {
    let items: Vec<Sel> = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    let Kind::Weld(state) = &mut d.kind else { return false };
    state.panel.standard_bead = app.preferences.weld_bead_colour;
    // All around taken off: the side it held is previewed and placed again
    if !state.panel.all_around {
        state.panel.side_back();
    }
    // (Both taken off and chosen again is chosen)
    state.panel.both_by_groove &= state.panel.both_sides;
    // what it says stands under its boxes: the bead stays as last drawn until they are right
    if state.panel.no_gap_left() {
        return false;
    }
    if state.editing.is_some() {
        state.type_chosen = true;
    }
    if state.told_type.is_some_and(|t| t != state.panel.weld_type) {
        state.type_chosen = true;
    }
    // (Stud chosen, or left for another type, reads the same clicks afresh, W37)
    let from = if state.panel.weld_type == WeldType::Stud { format!("stud {items:?}") } else { format!("{items:?}") };
    // picks of several types: the welds one OK makes, a row each (#24180 W7); an edited weld is
    // one weld
    if state.editing.is_none() && from != state.mixed.from {
        state.mixed.from = from.clone();
        let world = app.session.world_state().ok().map(|world| as_shown(app, world, &items));
        let (chosen, runs_on) = (chosen_type(state), &app.session.doc.runs_on);
        let (shown, on_sketch) = (state.panel.weld_type, items.iter().any(|sel| sketched(sel).is_some()));
        // (Stud is only ever chosen in the panel: its clicks are all that one weld's, W37)
        state.jobs.split = world
            .filter(|_| state.panel.weld_type != WeldType::Stud)
            .and_then(|world| {
                if on_sketch { start_splitting_sketched(runs_on, world, &items, shown) } else { start_splitting(runs_on, world, &items, chosen) }
            })
            .map(|slot| (from.clone(), slot));
        if state.jobs.split.is_none() {
            let joined = take_split(state, Split::default(), &items);
            tell_joined(app, state, &joined);
        }
    }
    let split = state.jobs.split.as_ref().and_then(|(key, slot)| take(slot).map(|s| (key.clone(), s)));
    if let Some((key, split)) = split {
        state.jobs.split = None;
        if key == state.mixed.from {
            let joined = take_split(state, split, &items);
            tell_joined(app, state, &joined);
        }
    }
    // (while a split runs the rows are those of the picks before)
    if state.jobs.split.is_none()
        && let Some(joined) = follow_feet(state)
    {
        tell_joined(app, state, &joined);
    }
    let from = tell_key(&items);
    if !state.type_chosen && from != state.told_from {
        state.told_from = from.clone();
        state.jobs.tell = app
            .session
            .world_state()
            .ok()
            .and_then(|world| start_telling(&app.session.doc.runs_on, as_shown(app, world, &items), &items))
            .map(|slot| (from, slot));
    }
    let told = state.jobs.tell.as_ref().and_then(|(key, slot)| take(slot).map(|t| (key.clone(), t)));
    if let Some((key, told)) = told {
        state.jobs.tell = None;
        if key == state.told_from
            && !state.type_chosen
            && state.mixed.rows.is_empty()
            && let Some(kind) = told.and_then(type_named)
        {
            state.panel.pick_type(kind);
            state.told_type = Some(kind);
        }
    }
    last::follow_type(app, state);
    if last::sheet_size(app, state, &items) {
        // the preview and OK wait for the parts to be read
        d.op_auto.pending = true;
        return true;
    }
    // (by the sheets of the shown row's own picks, not of the other welds')
    let own: Vec<Sel> = match state.mixed.rows.get(state.mixed.at) {
        Some(row) => row.0.iter().filter_map(|&i| items.get(i).cloned()).collect(),
        None => items.clone(),
    };
    let new = state.editing.is_none() && state.jobs.split.is_none();
    let sizing = new && state.panel.weld_type == WeldType::Fillet && sheet_fillet_size(app, state, &own);
    let deepening = new && state.panel.weld_type == WeldType::Butt && state.panel.partial_penetration && partial_depth(app, state, &own);
    // (one after the other: the parts of one row are read at a time)
    let sizing = sizing || deepening || (new && size_rows(app, state, &items));
    if sizing || state.jobs.tell.is_some() || state.jobs.split.is_some() {
        // the preview waits for the type, the size, and for the welds the picks make; OK waits with it
        d.op_auto.pending = true;
        return true;
    }
    if fillet_behind(app, state, &own) {
        d.op_auto.pending = true;
        return true;
    }
    if read_sheets(app, d, &items) {
        // the preview waits for a spot's size
        d.op_auto.pending = true;
        return true;
    }
    // lengths with no count typed are counted along the path: the weld whole is built first, which
    // tells it (B27-U11)
    let counting = matches!(&d.kind, Kind::Weld(state) if state.panel.path_awaited());
    let asked = if counting { whole_request(d) } else { request(d) };
    let Ok(p) = asked else { return false };
    let shown = items.clone();
    // a spot follows the pointer before it is clicked: a disc of its diameter on the face under
    // the pointer, painted over the view (no weld is built and no body made for it, so it never
    // lags and the model is not drawn again); the spots already clicked are the built preview
    let hover = match (&d.kind, &app.viewport.hover) {
        // (a stud placed by a click too, not one picked by its own part)
        (Kind::Weld(state), Some(crate::viewport::Hit::Face { body, index, point }))
            if (state.panel.weld_type == WeldType::Spot && state.panel.spot_row.is_none())
                || (state.panel.weld_type == WeldType::Stud && !state.panel.stud_picked) =>
        {
            let snap = |v: f64| (v * 4.0).round() / 4.0;
            let across = state.panel.mm(&state.panel.size.d).filter(|v| *v > 0.0).unwrap_or(5.0);
            // the snapped point only says when to redraw: the disc sits at the point on the face
            Some((body.clone(), *index, [snap(point.x), snap(point.y), snap(point.z)], across, [point.x, point.y, point.z]))
        }
        _ => None,
    };
    let hover_at = hover.as_ref().map(|(body, index, at, across, _)| format!("{body} {index} {at:?} {across}")).unwrap_or_default();
    if let Kind::Weld(state) = &d.kind
        && let Ok(mut held) = state.preview.0.lock()
        && held.spot_at != hover_at
    {
        held.spot = hover.and_then(|(body, index, _, across, at)| {
            let world = app.session.world_state().ok()?;
            let part = world.body(&body)?;
            let normal = part.body.face_normal_at(index, at.into()).ok().flatten()?;
            Some(Spot { at, normal: [normal.x, normal.y, normal.z], across })
        });
        held.spot_at = hover_at;
    }
    // the groove's name builds nothing (the bead follows the plates as they are cut), but for a flare's,
    // which has a builder of its own (B19-U5, B21-U5: the V's refusal stayed on show); so naming
    // another groove does not build the same bead again; nor does the symbol drawn for the weld
    // (it follows the groove read from the plates, which would build every butt weld twice)
    let key = {
        let mut asked = p.clone();
        if let Some(fields) = asked.as_object_mut() {
            // (on a sketch the groove is what is built)
            let builds = |state: &WeldDialog| state.panel.floating || flare_named(state.panel.groove_name());
            if !matches!(&d.kind, Kind::Weld(state) if builds(state)) {
                fields.remove("groove");
            }
            // (nor its treatment, which is kept with the weld)
            fields.remove("treatment");
            // (nor how its face is finished, a letter on the symbol)
            fields.remove("finishing");
            // (nor the texts its symbol starts with)
            fields.remove("joint_standard");
            fields.remove("weld_code");
            // (nor its colour or texture: the beads previewed take those as they are; nor what only
            // the symbol, its tail or the lists say, W120)
            // (nor the order of a groove and its backing run, which the symbol alone shows, W51)
            fields.remove("back_run_after");
            for look in
                ["symbol", "bead_colour", "plain_texture", "three_sides", "symbol_look", "field_weld", "tail_text", "wps", "filler", "ndt", "density"]
            {
                fields.remove(look);
            }
        }
        // (but what the build reads of it: Done would build the weld again for it, on the window thread, W70)
        if let Some(read) = read_on_symbol(&p) {
            asked["symbol"] = read;
        }
        // (built for its path, which a weld opened as it stands does not tell)
        if counting { format!("path {asked}") } else { asked.to_string() }
    };
    let Kind::Weld(state) = &mut d.kind else { return false };
    if state.previewed_type != Some(state.panel.weld_type) {
        state.why = None;
        state.notes.clear();
        state.panel.built = std::sync::Arc::from([]);
        state.panel.layers_matter = false;
    }
    restyle(state);
    // one preview is worked out at a time: a newer one starts when the one running is done, but
    // Done does not wait for one no longer asked for: it ends by itself, its beads dropped (W122)
    if key != state.previewed && d.op_auto.ok_waiting.is_some() && state.jobs.build.take().is_some() {
        state.jobs.stand_in = None;
    }
    let waiting = key != state.previewed && state.jobs.build.is_some();
    if waiting {
        // (curved beads stop where they next ask; every other build runs to its end)
        state.jobs.editor.0.next_task();
    }
    if key != state.previewed && state.jobs.build.is_none() {
        state.previewed = key.clone();
        state.previewed_type = Some(state.panel.weld_type);
        state.jobs.since = None;
        app.session.drop_weld_draft();
        let plan = if shown.is_empty() { Ok(None) } else { app.session.weld_preview_plan(&p) };
        match plan {
            Ok(Some((mut settings, world))) => {
                let task = state.jobs.editor.0.next_task();
                let runs_on = &app.session.doc.runs_on;
                // an edited weld's own beads, while nothing but its look changed: not built again,
                // and Done has nothing to wait for (W120, W122)
                let standing = state.editing.filter(|_| !counting).and_then(|id| app.session.standing_weld_preview(id, &settings, &world));
                // (lengths choose their start with the beads, which is saved with the weld: those are waited for)
                let may = standing.is_none()
                    && settings.weld_type == "fillet"
                    && settings.path.is_none()
                    && settings.extent.is_none()
                    && settings.limits.is_none()
                    && settings.spans.is_none()
                    && !counting;
                // curved beads take seconds: Done need not wait for them
                let slow = may && solidcraft_engine::weld_beads::weld_goes_curved(&settings, &world);
                state.jobs.drafted = slow || standing.is_some();
                state.jobs.later = (may && !slow && state.editing.is_some()).then(|| (settings.clone(), world.clone()));
                if slow {
                    app.session.keep_weld_draft(settings.clone(), &world, Vec::new());
                }
                state.jobs.since = standing.is_none().then(web_time::Instant::now);
                // a weld whose exact build takes seconds shows a quick stand-in first
                let (quick, on, asked) = (settings.clone(), world.clone(), task.clone());
                state.jobs.stand_in = standing.is_none().then(|| {
                    (key.clone(), off_thread(runs_on.clone(), move || solidcraft_engine::weld_beads::weld_stand_in_for(&asked, &quick, &on)))
                });
                let last = state.jobs.last.clone();
                // (the panel takes a groove read anew, but a saved weld opens with its own)
                let (known, opens) = (state.panel.read_groove, state.editing.is_some() && state.panel.read_groove.is_none());
                let (picks, first) = (joint_key(state, &items), Slot::<Joint>::default());
                state.jobs.joint = Some(first.clone());
                state.jobs.build = Some((
                    key,
                    off_thread(runs_on.clone(), move || {
                        let model = world.clone();
                        solidcraft_engine::weld_beads::asked_once(&model, || {
                            let mut built = Built {
                                // (what is told of the joint is told of the groove the panel takes)
                                groove: {
                                    let read = solidcraft_engine::weld_beads::weld_groove_shape(&settings, &world);
                                    if let Some(groove) = read.filter(|groove| !opens && read != known && !flare_named(groove)) {
                                        settings.groove = groove.to_owned();
                                    }
                                    read
                                },
                                joint: Joint::read(picks, &settings, &world, &first),
                                legs_per_throat: solidcraft_engine::weld_beads::weld_legs_per_throat(&settings, &world),
                                size_arrows: solidcraft_engine::weld_beads::weld_size_arrows(&settings, &world),
                                other_arrows: settings.sides_apart().and_then(|(_, other)| {
                                    Some((solidcraft_engine::weld_beads::weld_size_arrows(&other, &world)?.one_of_two(), other))
                                }),
                                stake: solidcraft_engine::weld_beads::weld_is_stake(&settings, &world),
                                stake_size: solidcraft_engine::weld_beads::weld_stake_size(&settings, &world),
                                hole_shut: solidcraft_engine::weld_beads::weld_hole_shut(&settings, &world),
                                plug_hole: solidcraft_engine::weld_beads::weld_plug_hole(&settings, &world),
                                t_one_face: solidcraft_engine::weld_beads::weld_t_cut_one_face(&settings, &world),
                                takes_fillet: (settings.weld_type == "butt")
                                    .then(|| solidcraft_engine::weld_beads::weld_takes_fillet(&settings, &world)),
                                level_only: solidcraft_engine::weld_beads::weld_face_level_only(&settings, &world),
                                // (the start its From/To or intermittent lengths chose afresh is saved in
                                // the settings kept with the preview, for OK to place)
                                beads: standing.map_or_else(
                                    || {
                                        if no_tack_point(&settings) {
                                            return Err(NO_TACK_POINT.into());
                                        }
                                        solidcraft_engine::weld_beads::build_weld_preview_for(&task, &mut settings, &world, last.as_deref())
                                    },
                                    Ok,
                                ),
                                task,
                                from: (settings, world),
                            };
                            // (read with what the build left out: a side with no bead is not all around)
                            let notices = built.beads.as_ref().map_or(&[][..], |preview| &preview.notices);
                            built.joint.closed = solidcraft_engine::weld_beads::weld_runs_closed(&built.from.0, &built.from.1, notices);
                            built
                        })
                    }),
                ));
            }
            Ok(None) => {
                show_preview(state, Ok(Default::default()));
                // (with nothing picked no edge is left out of the weld: an edited one keeps its All around)
                let around = state.panel.all_around;
                read_closed(state, false);
                if state.editing.is_some() {
                    state.panel.all_around = around;
                }
                state.panel.round_gap = false;
                (state.panel.leg_per_throat, state.panel.other_leg_per_throat) = (std::f64::consts::SQRT_2, std::f64::consts::SQRT_2);
                state.panel.no_other_side = None;
                state.panel.other_types = None;
                state.panel.no_way_around = false;
                state.panel.other_inside = false;
                state.side_lost = None;
                state.joint_read.clear();
                state.bead_read.clear();
                state.panel.t_one_face = false;
                state.panel.takes_fillet = None;
                state.panel.level_only = false;
                state.panel.hole_shut = false;
                state.panel.plug_hole = None;
            }
            Err(why) => show_preview(state, Err(why)),
        }
    }
    // An edit that builds for long: Done places it now, with the bead shown last until the new one is there. (What its
    // joint has was read first: it may change the side.)
    if state.jobs.later.is_some()
        && state.jobs.joint.is_none()
        && state.jobs.build.as_ref().is_some_and(|(key, _)| *key == state.previewed)
        && state.jobs.since.is_none_or(|since| since.elapsed() >= LONG_EDIT)
        && let Some((settings, world)) = state.jobs.later.take()
    {
        let shown = state.jobs.last.as_ref().map_or_else(Vec::new, |last| last.2.beads.clone());
        app.session.keep_weld_draft(settings, &world, shown);
        state.jobs.drafted = true;
    }
    // A slow preview says so, as any notice, and keeps building: nothing stops it.
    if state.jobs.since.is_some_and(|since| since.elapsed() >= SLOW_WELD) {
        state.jobs.since = None;
        if state.jobs.drafted {
            app.set_status("This weld takes a while. Press Done to carry on: it finishes in the background.", false);
        } else {
            // (Done waits for this one)
            app.set_localized_status(tr!("ui.plugin_preview_working").to_owned(), false);
        }
    }
    let quick = state.jobs.stand_in.as_ref().and_then(|(key, slot)| take(slot).map(|b| (key.clone(), b)));
    if let Some((key, quick)) = quick {
        state.jobs.stand_in = None;
        // only while the exact build it stands in for still runs
        if key == state.previewed
            && state.jobs.build.as_ref().is_some_and(|(building, _)| *building == key)
            && let Some(beads) = quick
        {
            app.session.show_weld_draft(&beads);
            show_beads(state, beads, None);
        }
    }
    // what the joint has, as soon as it is read for new picks (later builds tell it with their beads)
    if let Some(joint) = state.jobs.joint.as_ref().and_then(take) {
        state.jobs.joint = None;
        let closed = closed_so_far(state, joint.closed);
        if joint.picks == joint_key(state, &items) && joint.picks != state.joint_read && take_joint(state, &joint, closed, joint.no_other) {
            hold_done(app, &mut d.op_auto.ok_waiting);
        }
    }
    // (read before the result: a thread that has ended leaves its slot to this panel alone)
    let ended = state.jobs.build.as_ref().is_some_and(|(_, slot)| Arc::strong_count(slot) == 1);
    let built = state.jobs.build.as_ref().and_then(|(key, slot)| take(slot).map(|b| (key.clone(), b)));
    if ended && built.is_none() {
        // the build broke off with no answer: said, and the next change is previewed again
        state.jobs.build = None;
        state.jobs.since = None;
        app.session.drop_weld_draft();
        show_preview(state, Err("the weld could not be built: change a setting to try again".into()));
    }
    let landed = built.is_some();
    if let Some((key, built)) = built {
        state.jobs.build = None;
        state.jobs.stand_in = None;
        if key == state.previewed && built.beads.is_err() && !built.task.current() {
            // (stopped for a change that was taken back since: asked for again, OK waiting for it)
            state.previewed.clear();
            d.op_auto.pending = true;
            return true;
        }
        if key == state.previewed {
            // (no toe angle is told in a design with an execution class: W69)
            let mut built = built;
            if let Ok(preview) = &mut built.beads {
                let class = app.session.doc.weld_execution_class;
                preview.notes = solidcraft_feature_weld::weld_grade::words_that_count(std::mem::take(&mut preview.notes), &preview.notices, class);
            }
            // (told of a weld that does not build too: a size dragged too far can be dragged back)
            let (told, beads) = built.beads.as_ref().map_or((&[][..], &[][..]), |preview| (&preview.notices[..], &preview.beads[..]));
            state.jobs.found = members::look(&app.session.doc.runs_on, &built);
            state.size_arrows = built.size_arrows.map(|on| (built.joint.picks.clone(), on.laid(&built.from.0, told, beads)));
            state.other_arrows = built.other_arrows.map(|(on, other)| (built.joint.picks.clone(), on.laid(&other, told, beads)));
            // the corners that turn either way get a ghost of the shape a click gives (pg2 W2):
            // built once more after the beads are shown, so the preview never waits for it
            let flare = state.panel.weld_type == WeldType::Fillet && built.from.0.weld_type == "butt";
            let between_bars = built.from.0.groove == "flare_v";
            let turned: Vec<([f64; 3], &'static str)> = built.beads.as_ref().map_or(Vec::new(), |preview| {
                preview.corners.iter().filter(|c| c.2).map(|&(at, now, _, rounds)| (at, state.panel.corner_next(now, rounds))).collect()
            });
            state.jobs.ghosts = (!turned.is_empty()).then(|| {
                let (settings, world) = (built.from.0.clone(), built.from.1.clone());
                (
                    key.clone(),
                    off_thread(app.session.doc.runs_on.clone(), move || {
                        solidcraft_engine::weld_beads::weld_corner_ghosts(&settings, &world, &turned)
                    }),
                )
            });
            // (and the corners it turns to other welds, which are no part of the beads Done places)
            state.jobs.corners = built.beads.as_ref().ok().and_then(|preview| {
                let (settings, world, beads) = (built.from.0.clone(), built.from.1.clone(), preview.beads.clone());
                let among = app.session.corner_neighbours(&settings, state.editing, &world);
                let any = !among.is_empty();
                let turn = move || solidcraft_engine::weld_beads::preview_corners(&settings, &beads, &among, &world);
                any.then(|| (key.clone(), off_thread(app.session.doc.runs_on.clone(), turn)))
            });
            // OK places these beads as they are: the weld is not built a second time, which
            // would hold the window for as long as the preview took
            state.told = built.beads.as_ref().map_or_else(|_| Vec::new(), |preview| built.from.0.notices_told(&preview.notices));
            state.jobs.last = built.beads.as_ref().ok().map(|preview| Arc::new((built.from.0.clone(), built.from.1.clone(), preview.clone())));
            state.jobs.since = None;
            match &built.beads {
                Ok(preview) => {
                    app.session.keep_weld_preview(built.from.0, &built.from.1, preview.beads.clone(), preview.notices.clone());
                    app.session.keep_weld_steps(preview.steps.clone(), &built.from.1);
                }
                // Done on it is refused with these words, not built again to find them (F9)
                Err(why) => app.session.keep_weld_refusal(built.from.0, &built.from.1, why.clone()),
            }
            // edges picked all round the plates close an edge weld's loop: all around as well
            let loop_closed = built.beads.as_ref().is_ok_and(|preview| {
                solidcraft_engine::doc::weld_build::WeldNotice::AllAround.text().is_some_and(|all| preview.notes.contains(&all))
            });
            // read as a flare while another groove was asked for: the panel takes the flare just below and
            // builds that next, so a refusal of the other groove is not shown (B19-U2, B21-U4)
            let rereads = built.groove.is_some_and(|g| flare_named(g) && g != state.panel.groove_name())
                && built.groove != state.panel.read_groove
                && !(state.editing.is_some() && state.panel.read_groove.is_none());
            // (what the sheets are made of is the design's: the rules between spots go by it, W47)
            let beads = built.beads.map(|preview| app.session.preview_by_metal(preview, &built.from.1));
            show_preview(state, if rereads { beads.or_else(|_| Ok(Default::default())) } else { beads });
            // (the other welds' spots are the session's: the builder knows of this weld alone, W47)
            let near = state.jobs.last.as_ref().and_then(|last| app.session.spots_beside_told(state.editing, &last.0, &last.2.notices, &last.1));
            state.notes.extend(near.map(|near| whole_mm(&app.session.weld_text(&near))));
            // no other side on these parts: the arrow side, said where another was chosen (pg2 W2, B16-U1)
            // (picks changed since: theirs is still to be read, and a side chosen for them is kept)
            if built.joint.picks == joint_key(state, &items) {
                state.bead_read.clone_from(&built.joint.picks);
                let no_other = built.joint.no_other.or(state.panel.fill_is_flush());
                let closed = built.joint.closed || loop_closed;
                // (refused: there is no bead to tell it)
                let closed = if state.why.is_some() { closed_so_far(state, closed) } else { closed };
                if take_joint(state, &built.joint, closed, no_other) {
                    hold_done(app, &mut d.op_auto.ok_waiting);
                }
            }
            [state.panel.leg_per_throat, state.panel.other_leg_per_throat] = built.legs_per_throat.map(|k| k.unwrap_or(std::f64::consts::SQRT_2));
            if sheet_leg_in_corner(state) {
                // (built again at the sheet's leg, OK waiting for it)
                d.op_auto.pending = true;
            }
            if read_stake(state, built.stake) {
                // (built again as the beam weld it now is, OK waiting for it)
                d.op_auto.pending = true;
                return true;
            }
            state.panel.stake_size = built.stake_size;
            state.panel.hole_shut = built.hole_shut;
            state.panel.plug_hole = built.plug_hole;
            // a T cut from one face: its side offered
            state.panel.t_one_face = built.t_one_face;
            state.panel.takes_fillet = built.takes_fillet;
            if state.panel.add_fillet && built.takes_fillet == Some(false) {
                // (other parts than those it was ticked on: built again without it, OK waiting for it)
                state.panel.add_fillet = false;
                d.op_auto.pending = true;
            }
            state.panel.level_only = built.level_only;
            // (other plates than that T's: the fillet Both laid behind its stem goes, Both stays as chosen)
            if state.fillet_behind && !built.t_one_face {
                (state.fillet_behind, state.panel.other) = (false, None);
            }
            // the figure shows the groove the plates are cut to: set when the plates read as
            // another groove than before, so a groove named by hand after that is kept
            // a fillet on two round bars side by side is made as a flare weld: the panel shows that
            // type, and says so (B19-10, AlexanderMech 22 Dec)
            if flare {
                state.panel.pick_type(WeldType::Butt);
                state.told_type = Some(WeldType::Butt);
                if between_bars {
                    app.set_status("Two round bars side by side: switched to a butt weld with a flare-V groove.", false);
                } else {
                    app.set_status(tr!(app, "ui.weld.switched_through_gap").to_string(), false);
                }
            }
            let read = built.groove;
            state.panel.groove_read = read.is_some();
            // (an edited weld's plates taken out on the way to others: still the groove read before them)
            if read != state.panel.read_groove && (read.is_some() || state.editing.is_none()) {
                // an edited weld opens with the groove it was saved with
                let saved = state.editing.is_some() && state.panel.read_groove.is_none();
                state.panel.read_groove = read;
                if saved {
                    // (it does not say who chose Both: on plates cut from both faces, the groove)
                    state.panel.both_by_groove = from_both_faces(read) && state.panel.both_sides && state.panel.other.is_none();
                }
                if !saved && take_groove(state, read) {
                    hold_done(app, &mut d.op_auto.ok_waiting);
                }
            }
        }
    }
    let ghosts = state.jobs.ghosts.as_ref().and_then(|(key, slot)| take(slot).map(|g| (key.clone(), g)));
    if let Some((key, ghosts)) = ghosts {
        state.jobs.ghosts = None;
        if key == state.previewed
            && let Ok(mut held) = state.preview.0.lock()
        {
            let number = &state.panel.number;
            held.ghosts = ghosts
                .into_iter()
                .enumerate()
                .map(|(k, g)| (ModelBody::new(format!("{number} preview ghost {}", k + 1), g.body.with_color(Some(GHOST_WHITE)), 0), g.edges))
                .collect();
            held.generation = held.generation.wrapping_add(1);
            held.shown = None;
        }
    }
    let ended = state.jobs.corners.as_ref().is_some_and(|(_, slot)| Arc::strong_count(slot) == 1);
    let corners = state.jobs.corners.as_ref().and_then(|(key, slot)| take(slot).map(|c| (key.clone(), c)));
    if ended || corners.is_some() {
        state.jobs.corners = None;
    }
    if let Some((key, Some((beads, told)))) = corners
        && key == state.previewed
    {
        let (unit, scale) = (state.panel.unit.0.clone(), state.panel.unit.1);
        state.notes.extend(told.iter().map(|text| whole_mm(&solidcraft_engine::weld_beads::in_unit(text, &unit, scale))));
        if let Ok(mut held) = state.preview.0.lock()
            && held.beads.len() == beads.len()
        {
            let style = style_of(&state.panel);
            for (shown, bead) in held.beads.iter_mut().zip(beads) {
                *shown = ModelBody::new(shown.name.clone(), preview_coloured(bead, &style), 0);
            }
            held.generation = held.generation.wrapping_add(1);
            held.shown = None;
        }
    }
    // OK waits (op_auto's hold) for the preview built off the window thread and, when it was
    // waiting, one frame after it lands (the panel may read it into its settings), so it places
    // those beads instead of building them again on the window thread (F9); drafted curved beads
    // never hold it (Done places them before they are ready)
    // (nor for beads being measured, a long chain's: placing them would measure them here, W121)
    let measuring = app.session.weld_preview_measuring();
    let hold = waiting || measuring || ((state.jobs.build.is_some() || (landed && d.op_auto.ok_waiting.is_some())) && !state.jobs.drafted);
    d.op_auto.pending |= hold;
    let told_before = state.jobs.told_waiting;
    let told = hold && d.op_auto.ok_waiting.is_some();
    if told && !state.jobs.told_waiting {
        app.set_status("Placing the weld once its bead is ready...", false);
    }
    state.jobs.told_waiting = told;
    let ready = state.why.is_none() && state.mixed.rows.is_empty() && !items.is_empty() && state.jobs.build.is_none() && !waiting && !counting;
    let checking = check_cover(app, state, &p, ready);
    // (Done asks for that answer: it waits for it as it does for the bead)
    d.op_auto.pending |= checking;
    let told = checking && d.op_auto.ok_waiting.is_some();
    if told && !told_before {
        app.set_localized_status(tr!("ui.weld.fuse_checked").to_owned(), false);
    }
    state.jobs.told_waiting |= told;
    let offering = offer_fuse(app, state, p, ready) | members::looking(state) | checking;
    // (landed: the lengths are counted again along the path it told, in the next frame)
    offering || hold || landed || state.jobs.build.is_some() || waiting || state.jobs.ghosts.is_some() || state.jobs.corners.is_some()
}

/// Measures the box of every body in the background: the first weld after a design is opened looks for the parts beside
/// it among all of them, which took it a second in one of a thousand bodies. Each box is kept with its body, and a
/// click meanwhile waits for no more than the ones it asks for.
fn measure_ahead(app: &SolveApp) {
    let Ok(world) = app.session.world_state() else { return };
    // (none where there are no threads: the web build measures as it needs them)
    let workers = std::thread::available_parallelism().map_or(0, |n| (n.get() / 2).clamp(1, 8));
    let next = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    for _ in 0..workers {
        let (world, next) = (world.clone(), next.clone());
        let _ = off_thread(app.session.doc.runs_on.clone(), move || {
            while let Some(part) = world.bodies.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                let _ = part.body.exact_bounds();
            }
        });
    }
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<crate::selection::SelInput>)> {
    (id == "weld.create").then(|| {
        measure_ahead(app);
        let mut state = WeldDialog::default();
        state.panel.number = next_number(app);
        state.last_for = Some(Vec::new());
        // an inch design's panel shows inches, its starting sizes round numbers of them (item 18)
        let doc = &app.session.doc;
        state.panel.design_tail_lines = design_tail_lines(doc);
        state.panel.testing.class = doc.weld_execution_class;
        state.panel.design_look = doc.weld_symbol_look.clone().unwrap_or_default();
        let unit = crate::length_input::unit(doc).to_owned();
        state.panel.in_unit(unit_of(doc), |mm| crate::length_input::default(doc, mm).trim_end_matches(unit.as_str()).trim().to_owned());
        state.panel.symbol_standard = if let Some(standard) = &app.session.doc.weld_standard {
            standard.clone()
        } else if solidcraft_engine::doc::weld::SYMBOL_STANDARDS.contains(&app.preferences.weld_symbol_standard.as_str()) {
            app.preferences.weld_symbol_standard.clone()
        } else {
            "iso2553_2019_a".into()
        };
        // the type the panel opens with counts as told: choosing another before clicking keeps it
        state.told_type = Some(state.panel.weld_type);
        // The faces, edges, vertices and sketch points picked in the view are the weld's picks.
        // What a second click on a picked face means goes by the weld type ([`collect_for_type`]).
        use crate::selection::{EDGES, FACES, POINTS, SelInput, VERTICES};
        let mut picks = SelInput::new("Weld picks", FACES | EDGES | VERTICES | POINTS, true);
        picks.places = takes_places(state.panel.weld_type);
        (Kind::Weld(Box::new(state)), vec![picks])
    })
}

/// The lengths set on their own as weld.create reads them: their starts and lengths are mm, and
/// a bare number there is the design's unit, so outside a mm design they go with "mm" written. The
/// ones of a side now continuous are kept in the panel, unsent.
fn sections_sent(p: &WeldPanelState) -> Value {
    let laid: Vec<_> = p.sections.iter().filter(|section| p.instances_built() || p.in_rows(section.other_side)).collect();
    let mut sent = json!(laid);
    if p.unit.0 != "mm"
        && let Some(list) = sent.as_array_mut()
    {
        for section in list {
            for key in ["start", "length"] {
                if let Some(mm) = section.get(key).and_then(Value::as_f64) {
                    section[key] = json!(format!("{mm} mm"));
                }
            }
        }
    }
    sent
}

/// Whether the design's own look puts the items of a weld symbol's tail below one another (W550).
fn design_tail_lines(doc: &solidcraft_engine::doc::Document) -> bool {
    doc.weld_symbol_look.as_ref().is_some_and(|look| look.tail_lines == Some(true))
}

/// The design's length unit: its name and its length in mm.
fn unit_of(doc: &solidcraft_engine::doc::Document) -> (String, f64) {
    let unit = crate::length_input::unit(doc);
    (unit.to_owned(), solidcraft_engine::doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale))
}

/// `text`, a sentence of the weld commands, in `language` ([`said`]); as it is where there are no words for it.
pub(crate) fn in_words_of(text: &str, language: solidcraft_ui_text::Locale) -> String {
    said::told(text, language)
}

/// Tell the user what became of welds placed while they were still being worked out, as any
/// notice is told.
pub(crate) fn tell_news(app: &mut SolveApp) {
    use solidcraft_engine::weld_beads::WeldNews;
    let mut kept: Vec<(String, String)> = Vec::new();
    let mut again: Vec<String> = Vec::new();
    for news in app.session.take_weld_news() {
        match news {
            WeldNews::AsSaved(weld, why) => kept.push((weld, why)),
            WeldNews::BuiltAgain(weld, why) => again.push(tr!("ui.weld.news_built_again", weld = &weld, why = &why).to_string()),
            WeldNews::Placed(weld) => app.set_localized_status(tr!("ui.weld.news_placed", weld = &weld).to_string(), false),
            WeldNews::Ready(weld) => app.set_localized_status(tr!("ui.weld.news_ready", weld = &weld).to_string(), false),
            WeldNews::Hidden(weld, why) => {
                let why = said::told(why.trim_end_matches('.'), solidcraft_ui_text::locale());
                app.set_localized_status_sticky(format!("{weld}: {why}."))
            }
            WeldNews::NotCopied(weld, why, more) => {
                let why = said::told(why.trim_end_matches('.'), solidcraft_ui_text::locale());
                let mut told = tr!("ui.weld.copy_left", weld = &weld, why = &why).to_string();
                match more {
                    0 => {}
                    1 => told = format!("{told} {}", tr!("ui.weld.copy_left_one")),
                    _ => told = format!("{told} {}", tr!("ui.weld.copy_left_more", more = &more.to_string())),
                }
                app.set_localized_status_sticky(told);
            }
            WeldNews::Failed(weld, why) => {
                let why = said::told(why.trim_end_matches('.'), solidcraft_ui_text::locale());
                app.set_localized_status_sticky(tr!("ui.weld.news_failed", weld = &weld, why = &why).to_string())
            }
        }
    }
    if !again.is_empty() {
        app.set_localized_status_sticky(again.join(" "));
    }
    // (last, all in one: the status line shows one message, with the button for the welds it names)
    if !kept.is_empty() {
        let mut said: Vec<String> = kept.iter().map(|(weld, why)| tr!("ui.weld.news_as_saved", weld = weld, why = why).to_string()).collect();
        said.extend(again);
        app.set_localized_status_sticky(said.join(" "));
        app.status_rebuilt_bodies = kept.into_iter().map(|(weld, _)| weld).collect();
        app.status_use_rebuilt = true;
    }
}

/// An edge just picked for a weld by the click `hit` keeps the point clicked: every other tool takes
/// an edge by its middle, which on a long edge can lie off the part it is welded to (W435).
pub(crate) fn picked_where(d: &mut Dialog, hit: &crate::viewport::Hit) {
    let (Kind::Weld(_), crate::viewport::Hit::Edge { body, index, point: at, .. }) = (&d.kind, hit) else { return };
    for sel in d.inputs.iter_mut().flat_map(|input| &mut input.items) {
        if let Sel::Edge { body: on, index: edge, point } = sel
            && (&*on, &*edge) == (body, index)
        {
            *point = *at;
        }
    }
}

/// Whether each click on a face is a place of its own for this weld type: the spots on one
/// sheet, a stud placed by a click on a flat face, a seam's start and its end on the top sheet. For
/// every other type a face is one pick.
fn takes_places(kind: WeldType) -> bool {
    matches!(kind, WeldType::Spot | WeldType::Stud | WeldType::Seam)
}

/// The picks `items` of an open Weld panel's fillet after a click `picked` on a face picked already: another
/// foot of the joint is a pick more, the same foot is taken out (W501). A click on the floor picked beside
/// another face chooses no foot: it takes the floor out. None for any other click, which the input takes as usual.
pub(crate) fn foot_clicked(s: &solidcraft_engine::Session, kind: &Kind, items: &[Sel], picked: &[Sel]) -> Option<Vec<Sel>> {
    let (Kind::Weld(state), [Sel::Face { body, index, point }]) = (kind, picked) else { return None };
    if state.panel.weld_type != WeldType::Fillet || state.size_from.is_some() {
        return None;
    }
    let on_face = |sel: &Sel| match sel {
        Sel::Face { body: on, index: face, point } if (on, face) == (body, index) => Some([point.x, point.y, point.z]),
        _ => None,
    };
    if !items.iter().any(|sel| on_face(sel).is_some()) {
        return None;
    }
    let world = s.world_state().ok()?;
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let click = [point.x, point.y, point.z];
    let alone = items.iter().all(|sel| on_face(sel).is_some());
    let same = |at: [f64; 3]| solidcraft_engine::doc::weld_build::one_foot_clicked(&parts, body, *index, [at, click], alone);
    let mut left: Vec<Sel> =
        solidcraft_engine::doc::weld_build::asked_once(&parts, || items.iter().filter(|sel| !on_face(sel).is_some_and(same)).cloned().collect());
    if left.len() == items.len() {
        left.extend(picked.iter().cloned());
    }
    Some(left)
}

/// Whether the view's clicks tick the open Weld panel's Instances to skip: a click beside a box is
/// then no pick (it took the joint out of the weld).
pub(crate) fn ticking(app: &SolveApp) -> bool {
    let Some(Kind::Weld(state)) = app.dialog.as_ref().map(|d| &d.kind) else { return false };
    // (the click after Size up to is that box's)
    state.panel.skipping && !state.panel.section_runs.is_empty() && state.size_from.is_none()
}

/// Said of tacks at points while no point is picked.
const NO_TACK_POINT: &str = "click the corners or sketch points where the tacks go";

/// Whether `s` is a tack weld at points on parts with no point picked yet.
fn no_tack_point(s: &solidcraft_engine::doc::weld::WeldSettings) -> bool {
    s.weld_type == "tack" && s.tack_mode == "points" && s.path.is_none() && s.picks.get("point").is_none_or(|points| points.is_empty())
}

/// How the view's clicks are collected for the weld type the panel shows now: places on a face
/// ([`takes_places`]), or picks that a second click on the same face or edge takes out again
/// ([`crate::selection::SelInput::toggle`]). Run each time the panel is drawn, so the input never
/// stays in the mode of the type before; places picked on one face for that type are then one
/// pick of the face, its first. A fillet's clicks on two feet under one face stay ([`foot_clicked`]).
fn collect_for_type(d: &mut Dialog) {
    let Kind::Weld(state) = &d.kind else { return };
    let places = takes_places(state.panel.weld_type);
    let on_faces = d.inputs.first().is_some_and(|i| !i.items.is_empty() && i.items.iter().all(|sel| matches!(sel, Sel::Face { .. })));
    // what a click may take for this type: a face is never lost to an edge or a corner near the
    // pointer where the type has no use for one (a surfacing weld's face); a plug weld takes
    // the hole's rim too
    let accept = {
        use crate::selection::{Accept, EDGES, FACES, POINTS, PROFILES, SKETCH_LINES, VERTICES};
        const SKETCHED: Accept = SKETCH_LINES | PROFILES;
        let accept = match state.panel.weld_type {
            // sketch curves and closed contours too where the type floats: a weld along them with
            // no part (T79)
            WeldType::Surfacing => FACES | SKETCHED,
            WeldType::Interface => FACES,
            WeldType::Plug => FACES | EDGES,
            // (a saved row's edge)
            WeldType::Spot if state.panel.spot_row.is_some() => FACES | EDGES | VERTICES | POINTS,
            WeldType::Spot => FACES | VERTICES | POINTS,
            WeldType::Stud => FACES | EDGES | VERTICES | POINTS,
            WeldType::Tack if state.panel.tack_mode == 2 => FACES | EDGES | VERTICES | POINTS | SKETCHED,
            WeldType::Fillet | WeldType::Butt | WeldType::Edge | WeldType::Tack => FACES | EDGES | SKETCHED,
            // (a seam's end is clicked near the sheet's edge: a place on the face, not that edge; one only
            // proposed for a click on a skin may still turn out a fillet, by its foot edge)
            WeldType::Seam if on_faces && state.type_chosen => FACES,
            WeldType::Seam => FACES | EDGES,
        };
        // (Angle from armed: a plane or an axis too)
        let from = state.size_from.is_some() && state.panel.angle_from_offered();
        let accept = if from { accept | crate::selection::PLANES | crate::selection::AXES } else { accept };
        // Size up to armed: the weld may reach an edge, a face or a corner
        // (From or To armed: a face, a corner or a plane, W32)
        if state.panel.limits.active.is_some() {
            accept | FACES | VERTICES | crate::selection::PLANES
        } else if state.size_from.is_some() {
            accept | EDGES | FACES | VERTICES | POINTS
        } else {
            accept
        }
    };
    let Some(input) = d.inputs.first_mut() else { return };
    let feet = state.panel.weld_type == WeldType::Fillet && !input.places;
    input.places = places;
    input.accept = accept;
    // (with several welds listed, a pick the type shown has no use for is another row's; and new picks not
    // told yet may be a weld of their own or name the type, as points picked before the panel opened do)
    let listed = !state.mixed.rows.is_empty();
    let told = state.jobs.split.is_none() && state.jobs.tell.is_none() && input.items == state.mixed.items;
    let chosen = state.type_chosen || state.told_type != Some(state.panel.weld_type);
    input.items.retain(|sel| listed || (!told && !chosen) || crate::dialogs::fits(accept, sel));
    if !places && !feet && !listed {
        let mut faces = crate::selection::ItemSet::default();
        input.items.retain(|sel| !matches!(sel, Sel::Face { .. }) || faces.insert(sel));
    }
    // (a contour beside a surfacing layer's face says which part of the face it covers: the layer does not float, W873)
    let on_a_face = state.panel.weld_type == WeldType::Surfacing && input.items.iter().any(|sel| matches!(sel, Sel::Face { .. }));
    let floating = !on_a_face && input.items.iter().any(|sel| sketched(sel).is_some());
    let Kind::Weld(state) = &d.kind else { return };
    let on_points = points_sketch(state, &input.items).is_some();
    // Tangent Chain, offered for a sketch's curves and on from the first one picked; for a fillet's
    // edges too, off until ticked (a cope's foot on a tube is many edges)
    let was_floating = state.panel.floating;
    let on_edges = !floating && state.panel.weld_type == WeldType::Fillet;
    if floating {
        if !was_floating || input.chain.is_none() {
            input.chain = Some(true);
        }
    } else if on_edges && !was_floating {
        input.chain = input.chain.or(Some(false));
    } else {
        input.chain = on_edges.then_some(false);
        input.chain_seeds.clear();
        input.chain_written.clear();
    }
    let tangent_chain = on_edges && input.chain == Some(true);
    let chain = input.chain.filter(|_| input.items.iter().any(|sel| sketch_curve(sel).is_some()));
    let none = input.items.is_empty();
    if let Kind::Weld(state) = &mut d.kind {
        let p = &mut state.panel;
        (p.floating, p.sketch_chain) = (floating || on_points, if on_edges { Some(tangent_chain) } else { chain });
        p.tangent_chain = tangent_chain;
        // what was read of plates no longer picked
        if none || floating {
            p.groove_read = false;
        }
        if floating {
            // no joint to go round and no far side of a part: neither is offered (15 Dec)
            (p.both_sides, p.closed_run, p.round_gap) = (false, false, false);
            // (set on a weld already on its sketch it is the circle on its symbol, kept: Edit Weld took it off)
            p.all_around &= was_floating;
            p.path_closes &= was_floating;
        } else if was_floating && state.editing.is_none() && p.all_around == p.path_closes {
            // (the sketch's circle is not the joint's)
            (p.all_around, p.path_closes) = (false, false);
        }
    }
}

/// `sel`, and where it is a sketch's curve every curve that carries it on smoothly (Tangent Chain,
/// [`solidcraft_engine::doc::sketch::Sketch::tangent_chain`]; a 3D curve's,
/// [`solidcraft_engine::doc::weld_path::wire_tangent_chain`]); a part's edge brings the edges it runs
/// on into, but for those under another part or on no joint ([`solidcraft_engine::doc::weld_path::fillet_chain`]).
pub(crate) fn tangent_curves(s: &solidcraft_engine::Session, sel: &Sel) -> Vec<Sel> {
    if let Sel::Edge { body, index, .. } = sel {
        let chain = solidcraft_engine::doc::weld_path::fillet_chain(&crate::open_meshing::session_world(s), body, *index);
        let mut edges = crate::dialogs::curve_edges(s, sel).into_iter();
        let clicked = edges.next();
        let on = edges.filter_map(|mut edge| {
            let Sel::Edge { index, point, .. } = &mut edge else { return None };
            let (_, open) = chain.iter().find(|(i, _)| i == index)?;
            *point = open.map_or(*point, Into::into);
            Some(edge)
        });
        return clicked.into_iter().chain(on).collect();
    }
    let alone = vec![sel.clone()];
    let Some((sketch, id)) = sketch_curve(sel) else { return alone };
    let state = s.model.state();
    let Some(solved) = state.sketch(sketch) else { return alone };
    let sk = &solved.sketch;
    let tolerance = solidcraft_engine::geom::TANGENT_CHAIN;
    let chain: Vec<String> = match sk.curve_index(id) {
        Some(start) => sk.tangent_chain(start, tolerance).into_iter().filter_map(|c| sk.curves.get(c)).map(|c| c.id.clone()).collect(),
        None => solidcraft_engine::doc::weld_path::wire_tangent_chain(sk, id, tolerance),
    };
    alone.into_iter().chain(chain.into_iter().skip(1).map(|id| Sel::ExternalSketchCurve { sketch, id })).collect()
}

/// The sketch tacks at points float on where nothing but its points is picked (W89): with a part's
/// face or edge picked too, the points are places on that joint.
fn points_sketch(state: &WeldDialog, items: &[Sel]) -> Option<u64> {
    let at_points = state.panel.weld_type == WeldType::Tack && state.panel.tack_mode == 2;
    let alone = !items.is_empty() && items.iter().all(|sel| matches!(sel, Sel::Vertex { body, .. } if body.is_empty()));
    state.point_sketch.filter(|_| at_points && alone)
}

/// The sketch a pick of a floating weld's path is in: a curve of it, or a closed contour.
fn sketched(sel: &Sel) -> Option<u64> {
    match sel {
        Sel::Profile { sketch, .. } => Some(*sketch),
        _ => sketch_curve(sel).map(|(sketch, _)| sketch),
    }
}

/// A sketch curve picked, by its kind, number and sketch as Select Other names it ("Line 3 · Sketch1"),
/// not by its id. `None` for any other pick, or a curve that is gone.
/// A point is named by its place in the design's unit, where that is not mm ([`chip`] has it in mm).
fn curve_name(app: &SolveApp, sel: &Sel) -> Option<String> {
    if let Sel::Vertex { point, .. } = sel {
        let (unit, mm) = unit_of(&app.session.doc);
        let at: [f64; 3] = (*point).into();
        return (unit != "mm").then(|| format!("{} {unit}", at.map(|v| format!("{:.3}", v / mm)).join(", ")));
    }
    let (sketch, id) = sketch_curve(sel)?;
    let world = crate::open_meshing::session_world(&app.session);
    let curve = crate::select_other::curve_label(&world.sketch(sketch)?.sketch, id);
    Some(format!("{curve} · {}", app.session.doc.feature(sketch)?.name))
}

/// A sketch curve picked in the view, with its sketch: a floating weld's path (T79).
fn sketch_curve(sel: &Sel) -> Option<(u64, &str)> {
    match sel {
        Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { id, sketch: Some(sketch) } => Some((*sketch, id.as_str())),
        _ => None,
    }
}

/// Takes the last pick out of `input` where another is left: with Tangent Chain on, the edge
/// clicked last with the edges it brought.
fn take_last_pick(input: &mut crate::selection::SelInput) -> Option<Sel> {
    if input.chain != Some(true) {
        return if input.items.len() >= 2 { input.items.pop() } else { None };
    }
    if input.chain_seeds.len() < 2 {
        return None;
    }
    let (pick, _) = input.chain_seeds.pop()?;
    let left = crate::selection::ItemSet::of(input.chain_seeds.iter().filter_map(|(_, chain)| chain.as_ref()).flatten());
    input.items.retain(|sel| left.contains(sel));
    input.chain_written = input.items.clone();
    Some(pick)
}

fn next_number(app: &SolveApp) -> String {
    nth_number(app, 0)
}

/// The number the `k`-th weld placed after now gets (0: the next).
fn nth_number(app: &SolveApp, k: usize) -> String {
    let last = app.session.doc.welds.iter().map(|w| w.number).max().unwrap_or(0);
    format!("W{}", last.saturating_add(1).saturating_add(k.try_into().unwrap_or(u32::MAX)))
}

/// The weld's settings without its picks: chip strings are display labels, never references
/// ([`request`] adds the picks from the dialog's selection).
pub fn params(state: &WeldDialog) -> Result<Value, String> {
    panel_params(&state.panel)
}

/// The settings of the weld the panel `p` describes, without its picks.
fn panel_params(p: &WeldPanelState) -> Result<Value, String> {
    let weld_type = p.weld_type.info().label.strip_prefix("ui.weld.type.").ok_or_else(|| tr!("ui.weld.create.invalid_type").to_string())?;
    let mut size = serde_json::Map::new();
    for (key, value) in [
        ("a", &p.size.a),
        ("z", &p.size.z),
        ("z1", &p.size.z1),
        ("z2", &p.size.z2),
        ("h", &p.size.h),
        ("s", p.depth_text()),
        ("d", &p.size.d),
        ("n", &p.size.n),
        ("l", &p.size.l),
        ("e", &p.size.e),
        ("t", &p.size.t),
        ("w", &p.size.w),
        ("o", &p.size.o),
    ] {
        use crate::weld_panel::WeldType;
        let visible = match p.weld_type {
            WeldType::Fillet => {
                // sized by its two legs: a leg left empty takes the equal size, so a or z goes
                // along only while one is empty
                let legs = p.legs_unequal();
                let both = legs && !p.size.z1.trim().is_empty() && !p.size.z2.trim().is_empty();
                match key {
                    "a" => !p.size_by_leg && !both,
                    "z" => p.size_by_leg && !both,
                    "z1" | "z2" => legs,
                    "s" => true,
                    "h" => curved(p.face),
                    _ => false,
                }
            }
            // t: a floating groove's plate thickness (T79)
            WeldType::Butt => match key {
                "s" => p.partial_penetration,
                "t" => p.floating && !p.partial_penetration,
                // w: a touching mitre's toes (B18)
                "w" => p.mitre_joint,
                // a, z: the added fillet's throat or legs (BT08), only with it
                "a" => p.fillet_on_top() && !p.size_by_leg,
                "z" => p.fillet_on_top() && p.size_by_leg,
                _ => true,
            },
            WeldType::Tack => key == "l" || (key == "e" && p.tack_mode == 0) || (key == "n" && p.tack_mode == 1),
            // a row along an edge has its inset, and its pitch or its count
            WeldType::Spot => match p.spot_row {
                Some(SpotRow::Count) => key != "e",
                Some(SpotRow::Pitch) => key != "n",
                None => !matches!(key, "n" | "o"),
            },
            // one smooth layer has no row width
            WeldType::Surfacing => key != "w" || p.surfacing_rows,
            WeldType::Interface => false,
            WeldType::Plug => match key {
                "h" => curved(p.face),
                "s" => p.partial_penetration,
                _ => true,
            },
            WeldType::Seam | WeldType::Stud | WeldType::Edge => true,
        };
        // a row's inset goes along also when it is empty, which the weld refuses: without it the row
        // would be laid as single spots
        if visible && solidcraft_engine::doc::weld::size_keys(weld_type).contains(&key) && (key == "o" || !value.trim().is_empty()) {
            size.insert(key.into(), json!(value));
        }
    }
    // each half's height and the second half's face (W23): only while the switch is on, on a
    // fillet, and a height only for a half that is not flat (a flat half's draft is kept, unsent)
    let halves = p.different_halves && p.weld_type == WeldType::Fillet;
    if halves {
        // an empty box's height is mm, whatever the design's unit (item 18); one typed is not
        let height = |text: &str, typed: bool| if typed || p.unit.0 == "mm" { text.to_owned() } else { format!("{text} mm") };
        if curved(p.face) {
            size.insert("h".into(), json!(height(p.first_height(), !p.size.h1.trim().is_empty())));
        }
        if curved(p.face2) {
            size.insert("h2".into(), json!(height(p.second_height(), !p.size.h2.trim().is_empty() || p.second_follows_first())));
        }
    }
    use crate::weld_panel::symbol::face_name;
    // end shapes and a root finish only on the types that build them: one left from another type
    // shown before is not sent (weld.create refuses it)
    let shaped = matches!(p.weld_type, WeldType::Fillet | WeldType::Edge);
    let ends = ["square", "tapered", "rounded"].get(p.ends).copied().filter(|_| shaped).or(Some("square"));
    // the last end's shape saved only where it differs from the start's (6c)
    let last_end = ["square", "tapered", "rounded"].get(p.last_end).copied().filter(|_| shaped && p.last_end != p.ends);
    let mut spot_look = ["marks", "ball", "marks_ball", "marks_pin", "pin", "dent"].get(p.spot_look).copied();
    // sheets under a resistance seam that cannot take its nugget: not offered, so not asked for
    if p.weld_type == WeldType::Seam && p.presses_sheets() && !p.nugget_offered() {
        spot_look = Some("marks");
    }
    let root = solidcraft_engine::doc::weld::ROOTS.get(p.root).copied().filter(|_| p.weld_type == WeldType::Butt).unwrap_or("as_welded");
    let tack_mode = ["pitch", "count", "points"].get(p.tack_mode).copied().unwrap_or("pitch");
    // blended toes (a groove weld's cap or a fillet's face) with an overlap of 0 are the plain
    // convex face; between a surfacing layer's rows 0 is a size: they only touch
    let no_overlap = p.weld_type != WeldType::Surfacing && crate::ui_kit::parse_number(&p.overlap).is_some_and(|v| v <= 0.0);
    let blended = p.blend_toes && p.blends();
    let face = if blended && no_overlap { Face::Convex } else { p.face };
    // the overlap is a blended cap's over the plates, or a surfacing layer's between its rows
    // (one overlap for both sides, whichever of them is blended)
    let other_blended = p.both_sides && p.other.as_deref().is_some_and(|o| o.blend_toes && o.blends());
    let overlapped = blended || other_blended || (p.weld_type == WeldType::Surfacing && p.surfacing_rows);
    // a weld on both sides is kept as the arrow side with `both_sides`; only a fillet and a
    // groove weld are built on both
    let both_sides = p.both_sides && matches!(p.weld_type, WeldType::Fillet | WeldType::Butt | WeldType::Edge);
    // intermittent lengths on the types that lay them (6b), as many as fit when no count is typed
    let spans = if p.spans && p.spans_built() {
        let count = p.span_count_value().ok_or_else(|| tr!("ui.weld.create.invalid_spans").to_string())?;
        json!({"count":count,"length_mm":p.sent(&p.span_length),"pitch_mm":p.span_pitch_text()})
    } else {
        Value::Null
    };
    // the other side's own weld, as its panel gives it
    let other_side = match p.other.as_deref().filter(|_| both_sides) {
        Some(other) => {
            let o = panel_params(other)?;
            let mut size = o["size"].as_object().cloned().unwrap_or_default();
            fill_basic(other, &mut size);
            // no size given: the type's basic sizes
            let size = (!size.is_empty()).then_some(size);
            let mut own = json!({"weld_type":o["weld_type"],"groove":o["groove"],"penetration":o["penetration"],"face":o["face"],"size_by_leg":o["size_by_leg"],"blend_toes":o["blend_toes"],"size":size});
            // its lengths where they are not the arrow side's: null is a continuous side
            if other.extent_built() && o["spans"] != spans {
                own["spans"] = o["spans"].clone();
            }
            // (said only while its halves are set on their own)
            if let Some(face2) = o.get("face2") {
                own["face2"] = face2.clone();
            }
            Some(own)
        }
        None => None,
    };
    let mut result = json!({
        "other_side":other_side,
        "weld_type":weld_type, "picks":{}, "size":size,
        "symbol_standard":p.symbol_standard,
        "groove":p.groove_name(),
        "penetration":if p.partial_penetration {"partial"} else {"full"},
        "root":root,
        "tack_mode":tack_mode,
        "root_gap":(!p.root_gap.trim().is_empty()).then_some(&p.root_gap),
        "add_fillet":p.fillet_on_top(),
        "face":face_name(face),
        "size_by_leg":p.size_by_leg,
        "blend_toes":blended && !no_overlap,
        "sheet_picked":p.sheet_picked,
        "tangent_chain":p.tangent_chain,
        "spans":spans,
        // From/To: on the types that build it, and what it runs from and to (W32)
        "extent":p.extent_sent(),
        "from":p.limit_sent(false),
        "to":p.limit_sent(true),
        // the row's lengths set on their own (6d), with the row they belong to; the tacks or
        // spots left out (pg2-4)
        "sections":((p.in_rows(false) || p.in_rows(true) || p.instances_built()) && !p.sections.is_empty()).then(|| sections_sent(p)),
        "both_sides":both_sides,
        // staggered: a fillet's, an edge or a butt weld's intermittent lengths on both sides only (6b)
        "staggered":p.staggered_shown() && p.staggered,
        "sharp_mitre":p.sharp_mitre,
        // the choice of the weld type shown (an edge weld's, a fillet's): no other weld takes it
        // from a hidden panel; a fillet wrapped as it is by default
        "corners":match p.weld_type {
            crate::weld_panel::WeldType::Edge => solidcraft_engine::doc::weld::CORNERS.get(p.corners).copied(),
            crate::weld_panel::WeldType::Fillet if p.fillet_corners == 1 => Some("mitred"),
            _ => None,
        },
        // the corners clicked in the preview (pg2 W2), on the types whose corners turn
        "corners_at":(matches!(p.weld_type, WeldType::Fillet | WeldType::Edge) && !p.corners_at.is_empty()).then_some(&p.corners_at),
        "merge_crossing":p.merge_crossing,
        "field_weld":p.field_weld,
        "all_around":p.all_around,
        "passes_shown":p.passes_shown,
        "passes":passes(p)?,
        // how the passes are laid: fillet and butt welds only (the section shows for those)
        // (beside passes set by their number its box is not shown: a text that is no height is left out, not refused)
        "pass_height":(p.passes_shown_for() && !p.pass_height.trim().is_empty() && (!p.passes_shown || p.mm(&p.pass_height).is_some_and(|h| h > 0.0)))
            .then_some(&p.pass_height),
        "passes_vertical":(p.passes_shown_for() && p.passes_vertical == 1).then_some(true),
        "penetration_shown":p.penetration_shown,
        "side":if p.side == 1 && !both_sides {"other"} else {"arrow"},
        "ends":ends,
        "last_end":last_end,
        "process":p.process,
        "spot_look":spot_look,
        "spots_grouped":p.spots_grouped && matches!(p.weld_type, WeldType::Spot | WeldType::Stud | WeldType::Plug),
    });
    // past serde_json's macro recursion limit for one json!: the rest is added key by key
    if let Some(object) = result.as_object_mut() {
        // a colour still being typed does not stop the preview: Done refuses it
        object.insert("symbol_look".into(), json!(crate::weld_panel::symbol::look(p).unwrap_or_else(|_| p.symbol_look.clone())));
        object.insert("reference_plane".into(), json!("sketch"));
        object.insert("back_run_after".into(), json!((root == "backing_run" && p.back_run_after == 1).then_some(true)));
        // (left unsaid while no nugget is drawn: an edited weld keeps its saved one)
        if p.nugget_drawn() {
            let depth = p.nugget_fraction().ok_or("Nugget depth: type a percentage over 0 and under 100")?;
            object.insert("nugget_depth".into(), json!(depth));
        }
        if p.melts_sheets() {
            let shape = [None, Some("straight"), Some("tapered")].get(p.fusion_shape).copied().flatten();
            object.insert("fusion_shape".into(), json!(shape));
        }
        if p.fusion_depth_offered() {
            let depth = p.fusion_fraction().ok_or_else(|| tr!("ui.weld.fusion_depth.bad").to_string())?;
            object.insert("fusion_depth".into(), json!(depth));
        }
        // (how high the root bead is, asked beside a melt-through alone)
        let root_height = (root == "melt_through" && !p.root_height.trim().is_empty()).then_some(&p.root_height);
        object.insert("root_height".into(), json!(root_height));
        let edges = p.smooth_edges.filter(|_| p.weld_type == WeldType::Surfacing && !p.surfacing_rows);
        object.insert("smooth_edges".into(), json!(edges.and_then(|i| solidcraft_engine::doc::weld::LAYER_EDGES.get(i))));
        if p.depths_shown() && !p.depths.is_empty() {
            let place = |[at, depth]: &[String; 2]| json!({"at": if at.trim().is_empty() { "0" } else { at.as_str() }, "depth": depth});
            object.insert("depths".into(), p.depths.iter().map(place).collect());
        }
        object.insert("different_halves".into(), json!(p.different_halves));
        object.insert("face2".into(), json!(halves.then(|| face_name(p.face2))));
        object.insert("density".into(), json!((!p.density.trim().is_empty()).then_some(&p.density)));
        object.insert("overlap".into(), json!((overlapped && !p.overlap.trim().is_empty() && !no_overlap).then_some(&p.overlap)));
        // (what is set on the symbol alone, else the weld's own — unless an edited weld's symbol
        // carries a groove depth, which `weld.create` keeps on the rebuilt symbol or refuses to lose)
        let set = crate::weld_panel::symbol::by_hand_sent(p);
        let given_depth = p.groove_depths.iter().any(Option::is_some);
        let symbol =
            if !set.is_empty() { json!({"by_hand": set}) } else { json!(crate::weld_panel::symbol::record(p).ok().filter(|_| !given_depth)) };
        object.insert("symbol".into(), symbol);
    }
    // a text of the symbol's tail: one trimmed line, left out when empty
    fn line(text: &str) -> Option<String> {
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
    if let Some(object) = result.as_object_mut() {
        // the beads' look; a colour still being typed does not stop the preview: Done refuses it
        object.insert("bead_colour".into(), json!(crate::weld_panel::symbol::bead_colour(p).unwrap_or(None)));
        object.insert("plain_texture".into(), json!(p.plain_texture));
        object.insert("three_sides".into(), json!(p.three_sides && crate::weld_panel::symbol::along_a_joint(p)));
        object.insert("finishing".into(), json!(crate::weld_panel::symbol::finishing(p)));
        // (none on a saved weld: its own tolerance values are taken off, W645)
        if p.editing || !p.tolerances.is_empty() {
            object.insert("tolerances".into(), json!(p.tolerances_sent()));
        }
        for (key, text) in [("position", &p.position), ("quality", &p.quality), ("wps", &p.wps), ("tail_text", &p.tail_text), ("filler", &p.filler)] {
            if let Some(text) = line(text) {
                object.insert(key.into(), json!(text));
            }
        }
        for (key, text) in [("joint_standard", &p.joint_standard), ("weld_code", &p.weld_code)] {
            if let Some(text) = line(text) {
                object.insert(key.into(), json!(text));
            }
        }
        // the testing planned: a weld edited with none left has none
        let note = line(&p.ndt_note);
        if !p.ndt_methods.is_empty() || note.is_some() {
            object.insert("ndt".into(), json!({"methods":p.ndt_methods,"note":note}));
        }
        // a floating weld's angle and side of the sketch (T79); an angle that is no number goes
        // as typed, for weld.create to refuse
        if p.floating && p.weld_type.floats() {
            object.insert("flip_up".into(), json!(p.flip_up));
            if let Some(text) = line(&p.float_angle).filter(|_| matches!(p.weld_type, WeldType::Fillet | WeldType::Butt)) {
                object.insert("angle".into(), crate::ui_kit::parse_number(&text).map_or_else(|| json!(text), |v| json!(v)));
            }
            // a groove's root face and radius, where it has them; a square or a flare groove none
            if p.weld_type == WeldType::Butt && p.groove_dims().is_none_or(|d| d.angle.is_some()) {
                for (key, text) in [("root_face", &p.root_face), ("root_radius", &p.root_radius)] {
                    if let Some(text) = line(text) {
                        object.insert(key.into(), json!(text));
                    }
                }
            }
        }
        object.retain(|key, value| key == "symbol" || !value.is_null());
        // (round is said too: left out, an edited weld would keep the shape it had)
        if p.projects() {
            object.insert("projection".into(), p.projection_sent());
        }
        // (by process is said too: left out, an edited weld would keep the shape it had)
        if p.editing && p.melts_sheets() && p.fusion_shape == 0 {
            object.insert("fusion_shape".into(), Value::Null);
        }
        // (an emptied box too: no height is asked any more)
        if p.editing && root == "melt_through" && p.root_height.trim().is_empty() {
            object.insert("root_height".into(), Value::Null);
        }
    }
    // a resistance seam's row of spots: none on a saved seam is said too, or it would keep its pitch. An empty box
    // is no row yet until the sheets are read, which propose one
    if p.weld_type == WeldType::Seam {
        let row = p.row_offered() && p.seam_row == 1 && !(p.seam_pitch.trim().is_empty() && p.stack_sheets.is_none());
        if row && (p.seam_pitch.trim().is_empty() || p.mm(&p.seam_pitch).is_some_and(|e| e <= 0.0)) {
            return Err(tr!("ui.weld.seam_pitch.bad").to_string());
        }
        if let Some(object) = result.as_object_mut().filter(|_| row || p.editing) {
            object.insert("seam_pitch".into(), json!(row.then_some(&p.seam_pitch)));
        }
    }
    // (said where the row is shown, as null where it is off: left out, an edited weld would keep its own)
    if let Some(object) = result.as_object_mut().filter(|_| p.root_insert_offered().is_some()) {
        let insert = p.root_insert();
        if p.editing || insert.is_some() {
            let note = insert.and_then(|_| line(&p.root_insert_note));
            object.insert("root_insert".into(), json!(insert));
            object.insert("root_insert_note".into(), json!(note));
        }
    }
    // (left as it was opened it is unsaid, and an edited weld keeps its own; null takes that off)
    let treatment = p.treatment();
    let said = if p.editing { treatment != p.treatment_saved } else { treatment.is_some() };
    if let Some(object) = result.as_object_mut().filter(|_| said) {
        object.insert("treatment".into(), json!(treatment));
    }
    Ok(result)
}

/// The pass layout as typed, root first: one number is that many layers of one pass each,
/// stacked up through the groove ("3"); a list is the passes in each layer ("1, 2, 3"), one layer of
/// three a list of one ("3,"). Empty:
/// none given (one pass).
fn passes(p: &WeldPanelState) -> Result<Option<Vec<u32>>, String> {
    if !p.passes_shown || p.passes_layout.trim().is_empty() {
        return Ok(None);
    }
    let typed = p
        .passes_layout
        .split([',', ' ', ';'])
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<u32>().ok().filter(|&n| n > 0))
        .collect::<Option<Vec<u32>>>()
        .ok_or_else(|| tr!("ui.weld.passes_layout.invalid").to_string())?;
    let layers = if let [layers] = typed[..] { (!p.passes_layout.contains(',')).then_some(layers) } else { None };
    Ok(Some(match layers {
        Some(layers) => vec![1; layers.min(20) as usize],
        None => typed,
    }))
}

/// The group of weld.create's picks a weld type reads.
fn group_of(state: &WeldDialog) -> &'static str {
    use crate::weld_panel::{WeldType, WhereKind};
    if state.panel.weld_type == WeldType::Butt {
        return "groove";
    }
    match state.panel.weld_type.info().kind {
        WhereKind::Line => "line",
        WhereKind::Point => "point",
        WhereKind::Hole => "hole",
        WhereKind::Ring => "ring",
        WhereKind::Area => "area",
    }
}

/// A pick as weld.create takes it: an edge or face with its body, record index and the point
/// clicked; a vertex as a fixed point.
fn pick_of(sel: &Sel) -> Option<Value> {
    match sel {
        Sel::Edge { body, index, point } => Some(json!({"edge": [point.x, point.y, point.z], "body": body, "index": index})),
        Sel::Face { body, index, point } => Some(json!({"face": [point.x, point.y, point.z], "body": body, "index": index})),
        Sel::Vertex { point, .. } => Some(json!({"point": [point.x, point.y, point.z]})),
        _ => None,
    }
}

/// The picks in the view, each in the group the weld's builder reads it from: a vertex is a fixed
/// point; a stud's first pick is its stud (`ring`), later picks the face it stands on (`area`).
fn grouped(state: &WeldDialog, items: &[Sel]) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for ((sel, group), saved) in items.iter().zip(groups(state, items)).zip(saved_picks(state, items)) {
        let (Some(mut pick), Some(group)) = (pick_of(sel), group) else { continue };
        // the id a spot has in the system it came from stays with it
        if let Some(source) = saved.and_then(|(_, saved)| saved.source.as_ref()) {
            pick["source"] = json!(source);
        }
        if let Some(list) = out.entry(group).or_insert_with(|| json!([])).as_array_mut() {
            list.push(pick);
        }
    }
    out
}

/// The group of each pick, as [`grouped`] puts it (none for what weld.create does not take).
fn groups(state: &WeldDialog, items: &[Sel]) -> Vec<Option<&'static str>> {
    use crate::weld_panel::WeldType;
    let mut ring_taken = false;
    items
        .iter()
        .zip(saved_picks(state, items))
        .map(|(sel, saved)| {
            pick_of(sel)?;
            // a pick the edited weld was saved with stays what it was saved as
            if let Some((group, _)) = saved {
                ring_taken |= group == "ring";
                return Some(group);
            }
            let body = match sel {
                Sel::Face { body, .. } | Sel::Edge { body, .. } => Some(body.as_str()),
                _ => None,
            };
            Some(match (state.panel.weld_type, body) {
                (_, None) => "point",
                // the edge a row of spots is laid along
                (WeldType::Spot, Some(_)) if matches!(sel, Sel::Edge { .. }) => "line",
                (WeldType::Stud, Some(_)) if ring_taken => "area",
                (WeldType::Stud, Some(_)) => {
                    ring_taken = true;
                    "ring"
                }
                // (a backing strip is no longer offered, 8a: a third part stays in the groove)
                (WeldType::Butt, Some(_)) => "groove",
                _ => group_of(state),
            })
        })
        .collect()
}

/// For each of `items`, the pick the edited weld was saved with that it is, and its group: none for
/// a pick made since, or once the panel shows another weld type. A backing strip's is left out: it
/// is no longer offered (8a).
fn saved_picks<'a>(state: &'a WeldDialog, items: &[Sel]) -> Vec<Option<(&'static str, &'a WeldPick)>> {
    use solidcraft_engine::doc::weld::PICK_KINDS;
    let saved = state.saved.as_ref().filter(|s| type_named(&s.weld_type) == Some(state.panel.weld_type));
    // each one once, so two spots at one point keep their own ids
    let mut left: Vec<(Sel, &'static str, &WeldPick)> = saved
        .into_iter()
        .flat_map(|s| s.picks.iter())
        .filter_map(|(group, picks)| Some((PICK_KINDS.iter().copied().find(|k| *k == group.as_str() && !matches!(*k, "start" | "backing"))?, picks)))
        .flat_map(|(group, picks)| picks.iter().filter_map(move |pick| Some((sel_of(pick)?, group, pick))))
        .collect();
    items
        .iter()
        .map(|sel| {
            let at = left.iter().position(|(saved, ..)| saved == sel)?;
            let (_, group, pick) = left.remove(at);
            Some((group, pick))
        })
        .collect()
}

/// A saved pick as the view picks it.
fn sel_of(pick: &WeldPick) -> Option<Sel> {
    match (pick.edge, pick.face, pick.point, pick.body.clone(), pick.index) {
        (Some(at), _, _, Some(body), Some(index)) => Some(Sel::Edge { body, index, point: at.into() }),
        (_, Some(at), _, Some(body), Some(index)) => Some(Sel::Face { body, index, point: at.into() }),
        (_, _, Some(at), ..) => Some(Sel::Vertex { body: String::new(), point: at.into() }),
        _ => None,
    }
}

/// The panel's box a pick of `group` is listed in: the plate a stud stands on has its own (1);
/// everything else is the joint's (0), a surfacing weld's faces (also `area`) included.
fn role_of(state: &WeldDialog, group: Option<&str>) -> usize {
    usize::from(state.panel.weld_type == WeldType::Stud && group == Some("area"))
}

/// The picks of the open Weld panel drawn in a colour of their own in the view, with that
/// colour: those of a box other than the joint's (whose picks keep the selection colours).
pub(crate) fn coloured_picks(app: &SolveApp) -> Vec<(Sel, egui::Color32)> {
    let Some(d) = app.dialog.as_ref() else { return Vec::new() };
    let (Kind::Weld(state), Some(input)) = (&d.kind, d.inputs.first()) else { return Vec::new() };
    input
        .items
        .iter()
        .zip(groups(state, &input.items))
        .filter_map(|(sel, group)| {
            let role = role_of(state, group);
            (role > 0).then(|| (sel.clone(), crate::weld_panel::pick_colour(role)))
        })
        .collect()
}

/// [`request`] without From/To and intermittent lengths: the weld whole, whose preview tells the path
/// they are laid along. Of two welds apart the arrow side's: together, whole, they tell none.
// shortcut: another side's own lengths are first counted along the arrow side's path, until their own
// preview tells theirs; ask for that side alone when the two differ much
fn whole_request(d: &mut Dialog) -> Result<Value, String> {
    let Kind::Weld(state) = &mut d.kind else { return Err(tr!("ui.weld.create.invalid_type").into()) };
    let p = &mut state.panel;
    let had = (p.spans, p.extent, p.both_sides, p.other.take());
    (p.spans, p.extent, p.both_sides) = (false, false, p.both_sides && had.3.is_none());
    let whole = request(d);
    if let Kind::Weld(state) = &mut d.kind {
        let p = &mut state.panel;
        (p.spans, p.extent, p.both_sides, p.other) = had;
    }
    whole
}

/// Puts into `size` what weld.create needs and the panel `p` has no size for: what its empty boxes show
/// ([`WeldPanelState::basic_size`]), as weld.create does for a weld with no sizes at all, so a weld builds
/// before any size is typed. With the mm written in a design of another unit, where a bare number is read
/// in that unit (3 was sent for an empty depth in inches: 76.2 mm).
fn fill_basic(p: &WeldPanelState, size: &mut serde_json::Map<String, Value>) {
    let has = |key: &str| size.contains_key(key);
    let needed: &[&str] = match p.weld_type {
        // (one of two legs typed: a or z is the other)
        WeldType::Fillet if has("a") || has("z") || (has("z1") && has("z2")) => &[],
        WeldType::Fillet => &["a"],
        WeldType::Butt if p.partial_penetration => &["h", "s"],
        // a floating groove has no plates to read its thickness from
        WeldType::Butt if p.floating => &["h", "t"],
        WeldType::Butt => &["h"],
        // (an edge weld with no width typed melts each plate edge at most 2 mm, EDGE_MELT)
        WeldType::Plug if p.partial_penetration => &["s"],
        WeldType::Edge | WeldType::Plug | WeldType::Interface => &[],
        WeldType::Seam => &["w"],
        WeldType::Spot | WeldType::Stud => &["d"],
        WeldType::Surfacing if p.surfacing_rows => &["t", "w"],
        WeldType::Surfacing => &["t"],
        WeldType::Tack => match p.tack_mode {
            1 => &["l", "n"],
            2 => &["l"],
            _ => &["l", "e"],
        },
    };
    let on_top: &[&str] = if p.fillet_on_top() && !has("a") && !has("z") { &["a"] } else { &[] };
    for key in needed.iter().chain(on_top) {
        if !size.contains_key(*key)
            && let Some(basic) = p.basic_size(key)
        {
            let bare = *key == "n" || p.unit.0 == "mm";
            size.insert((*key).to_owned(), if bare { json!(basic) } else { json!(format!("{basic} mm")) });
        }
    }
}

/// Of the request `p`: the gap and the angle set on the symbol alone of an AWS butt weld, which what is told of its groove
/// reads (`WeldSettings::groove_asked_on_symbol`); none for another weld, or with none set.
fn read_on_symbol(p: &Value) -> Option<Value> {
    use solidcraft_feature_weld::weld_tolerance::Family;
    let aws = p.get("weld_type")?.as_str()? == "butt" && Family::of(p.get("symbol_standard")?.as_str()?) == Family::Aws;
    let set = p.get("symbol")?.get("by_hand").filter(|_| aws)?;
    let read = ["arrow_side", "other_side"].map(|side| ["gap_mm", "angle_deg"].map(|key| set[side][key].clone()));
    read.iter().flatten().any(|v| !v.is_null()).then(|| json!(read))
}

/// The weld.create request the panel stands for: its settings, the picks in the view in the
/// groups its type reads, and the weld it replaces when editing.
pub(crate) fn request(d: &Dialog) -> Result<Value, String> {
    let Kind::Weld(state) = &d.kind else { return Err(tr!("ui.weld.create.invalid_type").into()) };
    if let Some(unknown) = state.panel.count_unknown() {
        // (a weld that is refused has no path: its refusal says what is wrong, B32-U4)
        return Err(state.why.clone().filter(|_| state.panel.path_awaited()).unwrap_or_else(|| unknown.to_owned()));
    }
    let mut p = params(state)?;
    keep_unshown(&mut p, state);
    // the weld's own symbol is weld.create's to make, from the sizes it works out: only what is set on
    // the symbol alone is sent
    if p["symbol"].get("by_hand").is_none() {
        p["symbol"] = Value::Null;
    }
    if let Some(size) = p.get_mut("size").and_then(Value::as_object_mut) {
        fill_basic(&state.panel, size);
    }
    // sketch curves and contours picked: a floating weld along them (T79), all of one sketch, in
    // pick order
    let items = d.inputs.first().map(|i| row_items(state, &i.items)).unwrap_or_default();
    if let Some(sketch) = items.iter().find_map(sketched) {
        if items.iter().filter_map(sketched).any(|other| other != sketch) {
            return Err(tr!("ui.weld.path.one_sketch").into());
        }
        let curves: Vec<&str> = items.iter().filter_map(sketch_curve).map(|(_, id)| id).collect();
        let profiles: Vec<usize> = items.iter().filter_map(|sel| if let Sel::Profile { index, .. } = sel { Some(*index) } else { None }).collect();
        p["path"] = json!({"sketch": sketch, "curves": curves, "profiles": profiles});
    } else if let Some(sketch) = points_sketch(state, &items) {
        p["path"] = json!({"sketch": sketch});
    }
    // (a path not read here yet, a row never shown: weld.create sees whether it closes)
    if state.editing.is_none() && state.panel.floating && !state.panel.all_around && !state.panel.path_closes {
        p["all_around"] = Value::Null;
    }
    let mut picks = d.inputs.first().map(|i| grouped(state, &row_items(state, &i.items))).unwrap_or_default();
    // an edited weld keeps its saved start; one no longer at the joint's end is chosen afresh
    // (a face; for surfacing rows the edge they run along, which no other weld takes)
    if let Some(start) = &state.start
        && !picks.is_empty()
        && rows_edge(state).is_some() == (state.panel.rows_separate() && state.panel.rows_on_flat)
    {
        picks.insert("start".into(), start.clone());
    }
    if !picks.is_empty() {
        p["picks"] = Value::Object(picks);
    }
    if let Some(id) = state.editing {
        p["replace"] = json!(id);
        let here: Vec<String> = items.iter().filter_map(chip).collect();
        let fuse: Vec<u64> = state.fused.iter().filter(|(_, picks)| picks.iter().all(|c| here.contains(c))).map(|f| f.0).collect();
        if !fuse.is_empty() {
            p["fuse"] = json!(fuse);
        }
        // what the panel has no box for is left unsaid: weld.create keeps it as saved
        if let Some(said) = p.as_object_mut() {
            // (nor has it one for the fillet on top until its joint is read)
            let (on_parts, unread) = (!state.panel.floating, state.panel.takes_fillet.is_none());
            said.retain(|key, _| {
                !matches!(key.as_str(), "merge_crossing" | "penetration_shown")
                    && !(on_parts && key == "root_gap")
                    && !(unread && key == "add_fillet")
            });
        }
    }
    Ok(p)
}

/// What the edited weld was saved with and the panel has no control for, put into the request `p`
/// as it was saved: an edit changes what the panel shows and nothing else. What belongs to the
/// weld's type goes when another type is chosen.
fn keep_unshown(p: &mut Value, state: &WeldDialog) {
    let Some(s) = state.saved.as_deref() else { return };
    // (saved lengths are mm, whatever the design's unit)
    let mm = |v: f64| json!(format!("{v} mm"));
    p["merge_crossing"] = json!(s.merge_crossing);
    p["sheet_picked"] = json!(s.sheet_picked);
    if type_named(&s.weld_type) != Some(state.panel.weld_type) {
        return;
    }
    match state.panel.weld_type {
        WeldType::Butt => {
            p["penetration_shown"] = json!(s.penetration_shown);
            // (a floating groove's gap has its box)
            if let Some(gap) = s.root_gap.filter(|_| !state.panel.floating && p["root_gap"].is_null()) {
                p["root_gap"] = mm(gap);
            }
        }
        // drawn only where the weld still has its depth
        WeldType::Fillet => p["penetration_shown"] = json!(s.penetration_shown && p["size"].get("s").is_some()),
        WeldType::Edge => {
            p["penetration_shown"] = json!(s.penetration_shown && p["size"].get("s").is_some());
            if let Some(value) = s.size.get("c") {
                p["size"]["c"] = mm(*value);
            }
        }
        _ => {}
    }
}

/// A pick as its chip in the panel.
fn chip(sel: &Sel) -> Option<String> {
    match sel {
        Sel::Face { body, index, .. } => Some(tr!("ui.weld.pick.face", body = body, index = &index.to_string()).to_string()),
        Sel::Edge { body, index, .. } => Some(tr!("ui.weld.pick.edge", body = body, index = &index.to_string()).to_string()),
        Sel::Vertex { point, .. } => Some(format!("{:.1}, {:.1}, {:.1}", point.x, point.y, point.z)),
        Sel::SketchCurve { id, .. } | Sel::ExternalSketchCurve { id, .. } => Some(id.clone()),
        Sel::Profile { index, .. } => Some(tr!("ui.weld.pick.contour", index = &(index + 1).to_string()).to_string()),
        _ => None,
    }
}

/// Show the dialog's picks as the panel's chips, in pick order, in the list the weld type shows;
/// `removed`: a chip was removed in the panel (its row is empty), so its pick is dropped.
fn chips(d: &mut Dialog, removed: bool) {
    let Kind::Weld(state) = &mut d.kind else { return };
    let Some(input) = d.inputs.first_mut() else { return };
    if removed {
        // (by row, not by label: two spots on one face read alike)
        let mut kept = state.panel.pick_list().iter().map(|row| !row.is_empty());
        input.items.retain(|sel| chip(sel).is_some() && kept.next() == Some(true));
    }
    let groups = groups(state, &input.items);
    // where the spots are, for the panel's symbol of a row of them (d ○ n (e)): read from the picks as the
    // weld saves them, so that the panel and the weld saved say the same
    let spot_points = if state.panel.weld_type == WeldType::Spot {
        let picks = serde_json::from_value(Value::Object(grouped(state, &input.items))).unwrap_or_default();
        let weld = solidcraft_engine::doc::weld::WeldSettings { weld_type: "spot".into(), picks, ..Default::default() };
        solidcraft_engine::doc::weld_symbol_place::spot_points(&weld)
    } else {
        Vec::new()
    };
    let (shown, roles): (Vec<String>, Vec<usize>) =
        input.items.iter().zip(groups).filter_map(|(sel, group)| Some((chip(sel)?, role_of(state, group)))).unzip();
    state.panel.picks = Picks::default();
    *state.panel.pick_list() = shown;
    state.panel.pick_roles = roles;
    state.panel.spot_points = spot_points;
}

/// Edit Weld: the Weld panel opened on weld `id` with its type, sizes, face, groove, side and
/// process, and its picks picked. OK replaces the weld (same id and number).
pub(crate) fn edit(app: &mut SolveApp, id: u64) {
    if !app.session.doc.welds.iter().any(|w| w.id == id) {
        return;
    }
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    if let Some(mut d) = opened_on(app, id) {
        let_go_of_gone(app, &mut d, id);
        app.dialog = Some(d);
        // the click that opened it selected the weld, which would stay lit after Done or Cancel
        crate::browser::let_go_of_welds(app);
    }
}

/// Weld Like This (#24180 W61): the Weld panel opened for a new weld with weld `id`'s settings, its
/// joint still to be picked. What says where weld `id` lies on its own joint is left behind, as
/// `weld.like` leaves it.
pub(crate) fn like(app: &mut SolveApp, id: u64) {
    if !app.session.doc.welds.iter().any(|w| w.id == id) {
        return;
    }
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    let Some(mut d) = opened_on(app, id) else { return };
    for input in &mut d.inputs {
        input.items.clear();
        input.chain = None;
        input.chain_seeds.clear();
        input.chain_written.clear();
    }
    if let Kind::Weld(state) = &mut d.kind {
        (state.editing, state.start) = (None, None);
        // its type and size are chosen: the clicks set neither (a size box never reads "copied",
        // so a sheet's thickness does not replace the size, W111)
        state.type_chosen = true;
        state.panel.auto_size = Some((String::new(), "copied".into()));
        state.panel.spot_proposed = Some("copied".into());
        let p = &mut state.panel;
        p.number = next_number(app);
        p.extent = false;
        p.clear_by_hand();
        p.sections.clear();
        p.depths.clear();
        p.corners_at.clear();
        p.limits = Default::default();
    }
    chips(&mut d, false);
    app.dialog = Some(d);
    crate::browser::let_go_of_welds(app);
}

/// Takes the picks of weld `id` whose edge or face is no longer where it was picked, on a part that is
/// still there, out of the panel `d` opened on it, and says which: `weld.create` refuses such a pick,
/// so Done was refused after the joint was picked again too. (A pick on a part that is gone stays, W40.)
fn let_go_of_gone(app: &SolveApp, d: &mut Dialog, id: u64) {
    let Some((now, picks)) = app.session.weld_to_edit(id) else { return };
    // a saved start that is gone: the weld chooses one afresh, as where it is no longer at the end
    if let Kind::Weld(state) = &mut d.kind
        && now.picks.get("start").is_some_and(|start| start.iter().any(|pick| picks.contains(pick)))
    {
        state.start = None;
    }
    let gone: Vec<(&str, usize, [f64; 3])> =
        picks.iter().filter_map(|pick| Some((pick.body.as_deref()?, pick.index?, pick.edge.or(pick.face)?))).collect();
    let mut named = Vec::new();
    if let Some(input) = d.inputs.first_mut() {
        input.items.retain(|sel| {
            let (Sel::Edge { body, index, point } | Sel::Face { body, index, point }) = sel else { return true };
            let lost = gone.contains(&(body.as_str(), *index, [point.x, point.y, point.z]));
            if lost {
                named.extend(chip(sel));
            }
            !lost
        });
    }
    if named.is_empty() {
        return;
    }
    chips(d, false);
    if let Kind::Weld(state) = &mut d.kind {
        let text = tr!(app, "ui.weld.notice.picks_gone", picks = &named.join(", "));
        state.panel.notices.push(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.picks_gone", text: Some(text), action: None });
    }
}

/// Puts the expressions of the settings `saved` in the panel's boxes in place of the numbers they gave (W35): Done
/// sent the number back otherwise, and the weld no longer followed its parameters. Read by their saved name, so
/// settings without any stay as they are.
fn expressions_from(p: &mut WeldPanelState, saved: &Value) {
    let Some(kept) = saved.get("expressions").and_then(Value::as_object) else { return };
    for (field, text) in kept {
        let Some(text) = text.as_str() else { continue };
        let (side, field) = match field.strip_prefix("other_side.") {
            None => (&mut *p, field.as_str()),
            Some(field) => match p.other.as_deref_mut() {
                Some(other) => (other, field),
                None => continue,
            },
        };
        let halves = side.different_halves;
        let boxed = match field {
            "size.h" if halves => &mut side.size.h1,
            "size.h2" if halves => &mut side.size.h2,
            "size.a" => &mut side.size.a,
            "size.z" => &mut side.size.z,
            "size.z1" => &mut side.size.z1,
            "size.z2" => &mut side.size.z2,
            "size.h" => &mut side.size.h,
            "size.s" => &mut side.size.s,
            "size.d" => &mut side.size.d,
            "size.n" => &mut side.size.n,
            "size.l" => &mut side.size.l,
            "size.e" => &mut side.size.e,
            "size.t" => &mut side.size.t,
            "size.w" => &mut side.size.w,
            "spans.length_mm" => &mut side.span_length,
            "spans.pitch_mm" => &mut side.span_pitch,
            "density" => &mut side.density,
            "overlap" => &mut side.overlap,
            "root_gap" => &mut side.root_gap,
            "root_face" => &mut side.root_face,
            "root_radius" => &mut side.root_radius,
            "root_height" => &mut side.root_height,
            "pass_height" => &mut side.pass_height,
            _ => continue,
        };
        text.clone_into(boxed);
    }
}

/// The panel's intermittent lengths as saved: count, length and pitch (6b); none: continuous.
fn lengths_from(p: &mut WeldPanelState, saved: Option<&solidcraft_engine::doc::weld::WeldSpans>) {
    p.spans = saved.is_some();
    if let Some(r) = saved {
        (p.span_count, p.span_length, p.span_pitch, p.span_by_gap) = (r.count.to_string(), p.shown(r.length_mm), p.shown(r.pitch_mm), 1);
        p.respaced();
    }
}

/// A face set on each half (W23), as `s` has it; the switch saved alone builds the one arc, so it opens off.
fn halves_from(p: &mut WeldPanelState, s: &solidcraft_engine::doc::weld::WeldSettings) {
    let h2 = s.size.get("h2");
    p.different_halves = s.different_halves && (s.face2.is_some() || h2.is_some());
    if p.different_halves {
        p.face2 = s.face2.as_deref().map_or(if curved(p.face) { p.face } else { Face::Flat }, face_named);
        p.size.h1 = s.size.get("h").map(|&h| p.shown(h)).unwrap_or_default();
        p.size.h2 = h2.map(|&h| p.shown(h)).unwrap_or_default();
    }
}

/// A Weld panel opened on weld `id`, as Edit Weld opens it.
fn opened_on(app: &SolveApp, id: u64) -> Option<Dialog> {
    let mut w = app.session.doc.welds.iter().find(|w| w.id == id).cloned()?;
    // its picks where a changed parameter took them: Done was refused on the old points (B38-U1)
    if let Some((now, _)) = app.session.weld_to_edit(id) {
        w.settings = now;
    }
    let mut d = opened_with(app, &w.settings)?;
    if let Kind::Weld(state) = &mut d.kind {
        (state.panel.number, state.editing) = (w.name(), Some(id));
        state.panel.groove_depths = w.symbol.as_ref().map(|symbol| symbol.groove_depths()).unwrap_or_default();
        state.saved = Some(Box::new(w.settings.clone()));
    }
    Some(d)
}

/// A Weld panel opened for a new weld with the settings and the picks of `s`.
fn opened_with(app: &SolveApp, s: &solidcraft_engine::doc::weld::WeldSettings) -> Option<Dialog> {
    let mut d = Dialog::for_command(app, "weld.create")?;
    let Kind::Weld(state) = &mut d.kind else { return None };
    state.last_for = None;
    let p = &mut state.panel;
    // saved lengths are mm; the panel shows them in the design's unit (item 18)
    p.unit = unit_of(&app.session.doc);
    p.design_tail_lines = design_tail_lines(&app.session.doc);
    shape_from(p, s);
    if let Some(overlap) = s.overlap {
        p.overlap = p.shown(overlap);
    }
    // not in the panel (the weld table's): kept as saved when the weld is edited
    p.density = s.density.map(|density| density.to_string()).unwrap_or_default();
    // a backing strip is no longer offered (8a): a weld saved on one opens as welded
    p.root = if solidcraft_engine::doc::weld::BACKING_ROOTS.contains(&s.root.as_str()) {
        0
    } else {
        solidcraft_engine::doc::weld::ROOTS.iter().position(|r| *r == s.root).unwrap_or(p.root)
    };
    p.back_run_after = usize::from(s.back_run_after);
    p.root_height = s.root_height.map(|h| p.shown(h)).unwrap_or_default();
    p.root_insert = s.root_insert.clone().unwrap_or_default();
    p.root_insert_note = s.root_insert_note.clone().unwrap_or_default();
    // a weld on both sides is the arrow side with the flag: the panel's third side choice
    p.both_sides = s.both_sides;
    p.side = if s.both_sides { 0 } else { usize::from(s.side == "other") };
    p.spots_grouped = s.spots_grouped;
    p.load_projection(s.projection);
    // (a tack weld laid by count or points, or a spot's look, was opened as the first choice)
    p.tack_mode = ["pitch", "count", "points"].iter().position(|m| *m == s.tack_mode).unwrap_or(0);
    p.spot_look = ["marks", "ball", "marks_ball", "marks_pin", "pin", "dent"].iter().position(|l| *l == s.spot_look).unwrap_or(0);
    if let Some(depth) = s.nugget_depth {
        p.nugget_depth = format!("{}", (depth * 1e8).round() / 1e6);
    }
    if let Some(depth) = s.fusion_depth {
        p.fusion_depth = format!("{}", (depth * 1e8).round() / 1e6);
    }
    p.fusion_shape = s.fusion_shape.as_deref().map_or(0, |shape| if shape == "straight" { 1 } else { 2 });
    if let Some(pitch) = s.seam_pitch {
        (p.seam_row, p.seam_pitch) = (1, p.shown(pitch));
    }
    p.spot_look = ["marks", "ball", "marks_ball", "marks_pin", "pin", "dent"].iter().position(|l| *l == s.spot_look).unwrap_or(p.spot_look);
    p.tack_mode = ["pitch", "count", "points"].iter().position(|m| *m == s.tack_mode).unwrap_or(p.tack_mode);
    let look = s.symbol_look.clone().unwrap_or_default();
    p.symbol_colour = look.colour.map(crate::weld_panel::symbol::hex).unwrap_or_default();
    p.symbol_look = solidcraft_engine::doc::weld_symbol_place::Look { colour: None, ..look };
    p.bead_colour = s.bead_colour.map(crate::weld_panel::symbol::hex).unwrap_or_default();
    p.plain_texture = s.plain_texture;
    p.finishing = s.finishing.clone().unwrap_or_default();
    // the other side's own weld, in a panel of its own
    p.other = s.sides_apart().map(|(_, other)| {
        let mut panel = (*p).clone();
        shape_from(&mut panel, &other);
        // a size it was not saved with is not the arrow side's, nor a box's first value
        let size = &mut panel.size;
        for (key, text) in [("s", &mut size.s), ("h", &mut size.h), ("w", &mut size.w), ("z1", &mut size.z1), ("z2", &mut size.z2)] {
            if !other.size.contains_key(key) {
                text.clear();
            }
        }
        halves_from(&mut panel, &other);
        Box::new(panel)
    });
    halves_from(p, s);
    // corners as saved; older designs by their wrap box (wrapped, else mitred)
    let corners = solidcraft_engine::doc::weld::CORNERS;
    p.corners = corners.iter().position(|c| *c == s.corners).unwrap_or(if s.wrap_corners { 2 } else { 0 });
    p.fillet_corners = usize::from(s.corners == "mitred");
    // the corners clicked one by one, kept through the edit (pg2 W2)
    p.corners_at = s.corners_at.clone();
    p.ends = ["square", "tapered", "rounded"].iter().position(|e| *e == s.ends).unwrap_or(p.ends);
    p.last_end = ["square", "tapered", "rounded"].iter().position(|e| *e == s.last_end.as_deref().unwrap_or(&s.ends)).unwrap_or(p.ends);
    p.sections = s.sections.clone();
    p.depths = s.depths.iter().map(|d| [d.at, d.depth].map(|mm| p.shown(mm))).collect();
    if let Some(process) = &s.process {
        p.process = process.clone();
    }
    p.of_weld_on_part = s.on_part.is_some();
    // the Multiple passes section as saved (pg2 group 5b)
    p.passes_shown = s.passes_shown;
    p.passes_layout = s.passes.iter().map(u32::to_string).collect::<Vec<_>>().join(", ");
    // one layer of several passes: "3" alone is three layers of one ([`passes`])
    if matches!(s.passes[..], [n] if n > 1) {
        p.passes_layout.push(',');
    }
    p.pass_height = s.pass_height.map(|h| p.shown(h)).unwrap_or_default();
    p.passes_vertical = usize::from(s.passes_vertical);
    // the weld's own tolerance values (W645)
    let tilt = solidcraft_engine::doc::weld_tolerance::Deviation::Tilt.key();
    p.tolerances = s.tolerances.iter().map(|(key, v)| (key.clone(), if key == tilt { v.to_string() } else { p.shown(*v) })).collect();
    // what the Symbol section edits
    p.symbol_standard = s.symbol_standard.clone();
    p.by_hand = s.symbol_by_hand.clone().unwrap_or_default();
    p.by_hand_drafts.clear();
    p.by_hand_open = !p.by_hand.is_empty();
    p.field_weld = s.field_weld;
    p.three_sides = s.three_sides;
    p.all_around = s.all_around;
    p.quality = s.quality.clone().unwrap_or_default();
    p.position = s.position.clone().unwrap_or_default();
    p.filler = s.filler.clone().unwrap_or_default();
    p.wps = s.wps.clone().unwrap_or_default();
    p.tail_text = s.tail_text.clone().unwrap_or_default();
    p.joint_standard = s.joint_standard.clone().unwrap_or_default();
    p.weld_code = s.weld_code.clone().unwrap_or_default();
    if let Some(ndt) = &s.ndt {
        p.ndt_note = ndt.note.clone().unwrap_or_default();
        p.ndt_methods = ndt.methods.clone();
    }
    p.set_treatment(s.treatment.as_ref());
    p.extent = s.extent.is_some();
    if let Some([from, length]) = s.extent {
        (p.extent_start, p.extent_length) = (p.shown(from), p.shown(length));
    }
    limits::load(app, p, s);
    lengths_from(p, s.spans.as_ref());
    if let Some(other) = p.other.as_deref_mut() {
        lengths_from(other, s.spans_of(true));
    }
    p.staggered = s.staggered;
    // the expressions the weld follows, in the boxes they were typed in (W35)
    if let Ok(saved) = serde_json::to_value(s) {
        expressions_from(p, &saved);
    }
    // the saved start is kept apart: it is no pick of the user's
    state.start = s.picks.get("start").and_then(|start| serde_json::to_value(start).ok());
    // the groups in the order the builder reads them, so a stud's stud and a butt's plates come first
    let order = ["ring", "groove", "line", "hole", "point", "area", "backing"];
    let mut groups: Vec<_> = s.picks.iter().filter(|(g, _)| g.as_str() != "start").collect();
    groups.sort_by_key(|(g, _)| order.iter().position(|o| *o == g.as_str()).unwrap_or(order.len()));
    let mut items: Vec<Sel> = groups.into_iter().flat_map(|(_, list)| list).filter_map(sel_of).collect();
    // a floating weld (T79): its sketch curves and contours, its preparation and its side of the
    // sketch
    if let Some(path) = &s.path {
        items.extend(path.curves.iter().map(|id| Sel::ExternalSketchCurve { sketch: path.sketch, id: id.clone() }));
        if let Some(solved) = app.session.model.state().sketch(path.sketch) {
            let found = path.contours.iter().filter_map(|ids| solidcraft_engine::doc::sketch::profile_by_curves(&solved.profiles, ids).ok());
            items.extend(found.map(|index| Sel::Profile { sketch: path.sketch, index }));
        }
        let text = |v: Option<f64>| v.map(|v| p.shown(v)).unwrap_or_default();
        let lengths = (text(s.root_gap), text(s.root_face), text(s.root_radius));
        p.floating = true;
        p.float_angle = s.angle.map(|v| v.to_string()).unwrap_or_default();
        (p.root_gap, p.root_face, p.root_radius) = lengths;
        p.flip_up = s.flip_up;
        // the sketch its tacks at points stand on (W89)
        state.point_sketch = s.picks.contains_key("point").then_some(path.sketch);
    }
    if let Some(input) = d.inputs.first_mut() {
        // Tangent Chain on, as for a new weld, with the curves saved as they are: only a curve
        // picked from now on brings its chain
        if s.path.is_some() {
            input.chain = Some(true);
            input.chain_seeds = items.iter().map(|x| (x.clone(), Some(vec![x.clone()]))).collect();
            input.chain_written = items.clone();
        }
        input.items = items;
    }
    chips(&mut d, false);
    Some(d)
}

/// The face saved as `name` ([`crate::weld_panel::symbol::face_name`]).
fn face_named(name: &str) -> Face {
    match name {
        "standard" => Face::Standard,
        "flat" => Face::Flat,
        "concave" => Face::Concave,
        _ => Face::Convex,
    }
}

/// The weld's type, sizes, face and groove from its settings `s` into the panel `p`.
fn shape_from(p: &mut WeldPanelState, s: &solidcraft_engine::doc::weld::WeldSettings) {
    use crate::weld_panel::TYPES;
    if let Some(info) = TYPES.iter().find(|t| t.label.strip_prefix("ui.weld.type.") == Some(s.weld_type.as_str())) {
        p.pick_type(info.weld_type);
    }
    for (key, value) in &s.size {
        let field = match key.as_str() {
            "a" => &mut p.size.a,
            "z" => &mut p.size.z,
            "z1" => &mut p.size.z1,
            "z2" => &mut p.size.z2,
            "h" => &mut p.size.h,
            "s" => &mut p.size.s,
            "d" => &mut p.size.d,
            "n" => &mut p.size.n,
            "l" => &mut p.size.l,
            "e" => &mut p.size.e,
            "t" => &mut p.size.t,
            "w" => &mut p.size.w,
            "o" => &mut p.size.o,
            _ => continue,
        };
        // a count stays a count; the lengths in the panel's unit (item 18)
        *field = if key == "n" { value.to_string() } else { format!("{}", (value / p.unit.1 * 1e6).round() / 1e6) };
    }
    p.add_fillet = s.add_fillet;
    // where only the leg or only the throat is saved, the weld is built by that one whatever the
    // flag says (`fillet_size`): the other's box holds what the panel opens with, not a size of
    // this weld (#37345)
    p.size_by_leg = match (s.size.contains_key("z"), s.size.contains_key("a")) {
        (true, false) => true,
        (false, true) => false,
        // (a fillet on top is sized by the size it was given)
        _ => s.size_by_leg || (s.weld_type == "butt" && s.size.contains_key("z")),
    };
    // a leg of its own opens a fillet sized by its legs; a row width opens a surfacing layer as
    // separate rows
    p.unequal_legs = s.size.contains_key("z1") || s.size.contains_key("z2");
    p.surfacing_rows = s.size.contains_key("w");
    p.smooth_edges = s.smooth_edges.as_deref().and_then(|edges| solidcraft_engine::doc::weld::LAYER_EDGES.iter().position(|e| *e == edges));
    // an inset opens a spot weld as a row along its edge
    p.spot_row = (s.weld_type == "spot" && s.size.contains_key("o")).then(|| if s.size.contains_key("n") { SpotRow::Count } else { SpotRow::Pitch });
    p.face = face_named(&s.face);
    p.blend_toes = s.blend_toes;
    p.groove = solidcraft_engine::doc::weld::ALL_GROOVES.iter().position(|g| *g == s.groove).unwrap_or(p.groove);
    // (a plug made by a command may have its depth of filling alone)
    p.partial_penetration = s.penetration == "partial" || (s.weld_type == "plug" && s.size.contains_key("s"));
}

/// A weld of the list of welds made with this panel, opened in it to be edited: the weld being
/// set up and not placed yet is dropped; the list stays.
fn edit_made(app: &SolveApp, d: &mut Dialog, id: u64) {
    let Kind::Weld(state) = &d.kind else { return };
    let made = state.made.clone();
    let Some(mut opened) = opened_on(app, id) else { return };
    let_go_of_gone(app, &mut opened, id);
    if let Kind::Weld(state) = &mut opened.kind {
        state.made = made;
    }
    // Still the same window: it stays where it was scrolled to.
    opened.reset_scroll = d.reset_scroll;
    *d = opened;
}

/// Have it told whether the weld previewed for the request `p` covers all of those it takes in (W125), once its beads are
/// `ready`: off the window thread, as each of them may have to be built for it. True while it is worked out.
fn check_cover(app: &SolveApp, state: &mut WeldDialog, p: &Value, ready: bool) -> bool {
    let taken: Vec<u64> = p["fuse"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    if !ready || taken.is_empty() {
        state.jobs.cover = None;
        return false;
    }
    if state.jobs.cover.as_ref().is_none_or(|(of, _)| of != p) {
        let check = app.session.weld_cover(p, &taken);
        let told = check.map(|check| {
            off_thread(app.session.doc.runs_on.clone(), move || {
                let missed = check.missed();
                (check, missed)
            })
        });
        state.jobs.cover = Some((p.clone(), told));
    }
    let Some((_, told)) = &mut state.jobs.cover else { return false };
    // (read before the result: a thread that has ended leaves its slot to this panel alone)
    let ended = told.as_ref().is_some_and(|slot| Arc::strong_count(slot) == 1);
    let found = told.as_ref().and_then(take);
    if ended || found.is_some() {
        *told = None;
    }
    if let Some((check, missed)) = found {
        app.session.keep_weld_cover(&check, missed);
    }
    told.is_some()
}

/// Look for a saved weld that the one previewed for the request `p` is alike and runs on into (W125),
/// once its beads are `ready`: off the window thread, the offer gone with the next change. True
/// while it is looked for.
fn offer_fuse(app: &SolveApp, state: &mut WeldDialog, p: Value, ready: bool) -> bool {
    if !ready {
        (state.fuse, state.jobs.fuse, state.offered) = (None, None, Value::Null);
        return false;
    }
    if state.offered != p {
        (state.fuse, state.jobs.fuse) = (None, None);
        if let (Some(last), Ok(mut settings)) = (state.jobs.last.clone(), app.session.weld_settings(&p)) {
            settings.over.clone_from(&last.0.over);
            let editing = state.editing;
            let besides: Vec<u64> = editing.into_iter().chain(state.fused.iter().map(|f| f.0)).collect();
            let among = app.session.weld_fuse_candidates(&settings, editing, &besides);
            let look = move || solidcraft_engine::weld_beads::weld_to_fuse(&settings, &last.2, editing, &among, &last.1);
            state.jobs.fuse = Some(off_thread(app.session.doc.runs_on.clone(), look));
        }
        state.offered = p;
    }
    // (read before the result: a thread that has ended leaves its slot to this panel alone)
    let ended = state.jobs.fuse.as_ref().is_some_and(|slot| Arc::strong_count(slot) == 1);
    let found = state.jobs.fuse.as_ref().and_then(take);
    if ended || found.is_some() {
        (state.fuse, state.jobs.fuse) = (found.flatten(), None);
    }
    state.jobs.fuse.is_some()
}

/// What Fuse makes of two From/Tos on one joint: the weld that stays, and from where to where it then runs.
fn one_from_to_told(state: &WeldDialog) -> Option<String> {
    let offer = state.fuse.as_ref()?;
    let [from, length] = offer.extent?;
    let shown = |mm: f64| format!("{} {}", state.panel.shown(mm), state.panel.unit.0);
    let weld = if offer.stays { &offer.name } else { &state.panel.number };
    let (from, to) = (shown(from), shown(from + length));
    Some(tr!("ui.weld.fuse_from_to", weld = weld, from = &from, to = &to).to_string())
}

/// What is lost of the weld that goes, the panel's or the saved one it is offered to be fused with ([`offer_fuse`]): the
/// name it was given, where its symbol was put, and its symbol or that one's look where the weld that stays has another.
/// (All else is alike, or there is no offer.)
fn not_kept(app: &SolveApp, state: &WeldDialog) -> Option<String> {
    let offer = state.fuse.as_ref()?;
    let welds = &app.session.doc.welds;
    let theirs = welds.iter().find(|w| w.id == offer.id)?;
    // (a new weld has no name and no place yet)
    let own = welds.iter().find(|w| Some(w.id) == state.editing);
    let number = &state.panel.number;
    let (stays, goes) = if offer.stays { (&offer.name, number) } else { (number, &offer.name) };
    let (kept, gone) = if offer.stays { (Some(theirs), own) } else { (own, Some(theirs)) };
    let without_symbol = |w: Option<&solidcraft_engine::doc::weld::WeldRecord>| w.is_some_and(|w| w.symbol_deleted);
    let look = theirs.settings.symbol_look.clone().unwrap_or_default();
    let what: Vec<&str> = [
        (gone.is_some_and(|w| w.label.is_some()), "its name"),
        (gone.is_some_and(|w| w.symbol_place.is_some()), "where its symbol was put"),
        (gone.is_some_and(|w| !w.tests.is_empty()), "its test results"),
        (without_symbol(kept) && !without_symbol(gone), "its symbol"),
        (!without_symbol(kept) && crate::weld_panel::symbol::look(&state.panel).is_ok_and(|own| own != look), "how its symbol looks"),
    ]
    .into_iter()
    .filter_map(|(lost, what)| lost.then_some(what))
    .collect();
    (!what.is_empty()).then(|| format!("Fused, the weld stays {stays}. Not kept of {goes}: {}.", what.join(" and ")))
}

/// The offer taken (W125): a weld not made yet goes into the saved one, which is opened to be edited
/// with the picks of both, and so does an edited one made after it; one made before it takes the picks of
/// the other. Two From/Tos on one joint become one over both. The weld that goes is gone once Done saves
/// the one that stays: until then nothing of the design changes.
fn fuse_touching(app: &SolveApp, d: &mut Dialog) {
    fn items(d: &Dialog) -> Vec<Sel> {
        d.inputs.first().map(|input| input.items.clone()).unwrap_or_default()
    }
    let (now, mine) = (request(d).ok(), items(d));
    let Kind::Weld(state) = &mut d.kind else { return };
    // (an offer worked out before the panel's last change is not taken)
    let Some(offer) = state.fuse.take().filter(|_| now.as_ref() == Some(&state.offered)) else { return };
    let Some(mut other) = opened_on(app, offer.id) else { return };
    let named = |picks: &[Sel]| -> Vec<String> { picks.iter().filter_map(chip).collect() };
    let added = if offer.stays {
        if let Kind::Weld(opened) = &mut other.kind {
            opened.made = state.made.clone();
            // (an edited weld goes along, with those it takes in itself)
            opened.fused = state.fused.clone();
            opened.fused.extend(state.editing.map(|id| (id, named(&mine))));
        }
        *d = other;
        mine
    } else {
        let theirs = items(&other);
        state.fused.push((offer.id, named(&theirs)));
        theirs
    };
    if let (Some([from, length]), Kind::Weld(state)) = (offer.extent, &mut d.kind) {
        let p = &mut state.panel;
        (p.extent_start, p.extent_length) = (p.shown(from), p.shown(length));
    }
    if let Some(input) = d.inputs.first_mut() {
        // (two welds on one joint may name it by the same picks)
        let here = named(&input.items);
        input.items.extend(added.into_iter().filter(|sel| chip(sel).is_none_or(|c| !here.contains(&c))));
    }
    chips(d, false);
}

/// The welds made with this panel, for its list: each one's name and type, and whether it is the
/// one edited now. A weld deleted since (an undo) leaves the list.
/// The weld edited, and one offered to be fused with, are called by the names they have now: one may be renamed meanwhile.
fn list_made(app: &SolveApp, state: &mut WeldDialog) {
    let welds = &app.session.doc.welds;
    let called = |id: u64| welds.iter().find(|w| w.id == id).map(|w| w.name());
    if let Some(name) = state.editing.and_then(called) {
        state.panel.number = name;
    }
    if let Some(offer) = state.fuse.as_mut()
        && let Some(name) = called(offer.id)
    {
        offer.name = name;
    }
    state.panel.editing = state.editing.is_some();
    let edited = state.editing.and_then(|id| welds.iter().find(|w| w.id == id));
    state.panel.testing.follow(edited.map(|w| (w.id, w.tests.as_slice())));
    state.made.retain(|id| welds.iter().any(|w| w.id == *id));
    state.panel.made = state
        .made
        .iter()
        .filter_map(|id| welds.iter().find(|w| w.id == *id))
        .map(|w| {
            let kind = type_named(&w.settings.weld_type).map_or(w.settings.weld_type.as_str(), |t| solidcraft_ui_text::tr_by_id(t.info().label));
            (w.id, format!("{} {kind}", w.name()), state.editing == Some(w.id))
        })
        .collect();
}

/// Reads how many welds each fillet row not shown makes beside a plate that steps back, for [`lines`]: off the window thread, no bead
/// built, once for the rows as they stand. The row shown has it from its preview. True while it is read.
fn count_rows(app: &SolveApp, d: &mut Dialog) -> bool {
    let Kind::Weld(state) = &mut d.kind else { return false };
    if state.mixed.rows.is_empty() || state.jobs.split.is_some() {
        state.jobs.count = None;
        return false;
    }
    let at = state.mixed.at;
    let picks: Vec<&Vec<usize>> = state.mixed.rows.iter().map(|row| &row.0).collect();
    let key = format!("{} {at} {} {picks:?}", app.session.revision, state.mixed.from);
    if state.jobs.count.as_ref().is_none_or(|(of, _)| *of != key) {
        let shown = state.panel.clone();
        let others = state.mixed.rows.iter().enumerate().filter(|(k, row)| *k != at && row.1.weld_type == WeldType::Fillet);
        let others: Vec<(usize, WeldPanelState)> = others.map(|(k, row)| (k, row.1.clone())).collect();
        let mut welds = Vec::new();
        for (k, panel) in others {
            if let Kind::Weld(state) = &mut d.kind {
                (state.mixed.at, state.panel) = (k, panel);
            }
            welds.extend(request(d).and_then(|p| app.session.weld_settings(&p)).ok().map(|weld| (k, weld)));
        }
        let Kind::Weld(state) = &mut d.kind else { return false };
        (state.mixed.at, state.panel) = (at, shown);
        // (one refused as the design is now has no count, not that of the design before)
        let refused = |k: usize| k != at && !welds.iter().any(|(on, _)| *on == k);
        state.mixed.rows.iter_mut().enumerate().filter(|(k, _)| refused(*k)).for_each(|(_, row)| row.1.steps.clear());
        let count = app.session.world_state().ok().map(|world| {
            off_thread(app.session.doc.runs_on.clone(), move || {
                welds.iter().map(|(k, weld)| (*k, solidcraft_engine::weld_beads::weld_step_sizes(weld, &world))).collect()
            })
        });
        state.jobs.count = Some((key, count));
    }
    let Kind::Weld(state) = &mut d.kind else { return false };
    let Some((_, slot)) = &mut state.jobs.count else { return false };
    // (read before the result: a thread that has ended leaves its slot to this panel alone)
    let ended = slot.as_ref().is_some_and(|slot| Arc::strong_count(slot) == 1);
    let read = slot.as_ref().and_then(take);
    if ended || read.is_some() {
        *slot = None;
    }
    let running = slot.is_some();
    let (unit, scale) = (state.panel.unit.0.clone(), state.panel.unit.1);
    for (k, sizes) in read.into_iter().flatten() {
        if let Some(row) = state.mixed.rows.get_mut(k) {
            row.1.steps = sizes.iter().map(|size| whole_mm(&solidcraft_engine::weld_beads::in_unit(size, &unit, scale))).collect();
        }
    }
    running
}

/// The lines of the "Will create" list: the row of [`Mixed`] each is of, one line for each weld it makes, with that weld's
/// size where they are several (beside a plate that steps back).
fn lines(state: &WeldDialog) -> Vec<(usize, Option<&str>)> {
    let mut lines = Vec::new();
    for (k, (_, panel)) in state.mixed.rows.iter().enumerate() {
        // (the row shown has its settings in the panel)
        let steps = if k == state.mixed.at { &state.panel.steps } else { &panel.steps };
        if steps.is_empty() {
            lines.push((k, None));
        }
        lines.extend(steps.iter().map(|size| (k, Some(size.as_str()))));
    }
    lines
}

/// The number the first weld of row `k` gets.
fn row_number(app: &SolveApp, state: &WeldDialog, k: usize) -> String {
    nth_number(app, lines(state).iter().position(|line| line.0 == k).unwrap_or(0))
}

/// The "Will create" list of picks of several types (#24180 W7): each weld's number, type and
/// picks, and whether it is the one the panel shows; then each pick left out with why. For the welds of one joint
/// beside a plate that steps back each one's size, the panel's settings being those of all.
fn list_rows(app: &SolveApp, state: &mut WeldDialog, items: &[Sel]) {
    // (the pick list too: [`chips`], which writes it, has no sketches to look in)
    for (row, sel) in state.panel.pick_list().iter_mut().zip(items.iter().filter(|sel| chip(sel).is_some())) {
        if let Some(name) = curve_name(app, sel) {
            *row = name;
        }
    }
    let name = |sel: &Sel| curve_name(app, sel).or_else(|| chip(sel));
    let named = |taken: &[usize]| taken.iter().filter_map(|&i| items.get(i).and_then(name)).collect::<Vec<_>>().join(", ");
    let mut rows: Vec<(String, bool)> = lines(state)
        .into_iter()
        .enumerate()
        .map(|(n, (k, size))| {
            let (taken, panel) = &state.mixed.rows[k];
            // (the row shown has its settings in the panel)
            let shown = if k == state.mixed.at { state.panel.weld_type } else { panel.weld_type };
            let kind = solidcraft_ui_text::tr_by_id(shown.info().label);
            let size = size.map(|size| format!("{size}, ")).unwrap_or_default();
            (format!("{} {kind} · {size}{}", nth_number(app, n), named(taken)), k == state.mixed.at)
        })
        .collect();
    if rows.is_empty() {
        let kind = solidcraft_ui_text::tr_by_id(state.panel.weld_type.info().label);
        // (an edited weld is the first of them)
        let number = |k: usize| match state.editing {
            Some(_) if k == 0 => state.panel.number.clone(),
            Some(_) => nth_number(app, k.saturating_sub(1)),
            None => nth_number(app, k),
        };
        rows = state.panel.steps.iter().enumerate().map(|(k, size)| (format!("{} {kind} · {size}", number(k)), true)).collect();
    }
    state.panel.will_create = rows;
    // (one weld takes every pick)
    let left = state.mixed.left.iter().filter(|_| !state.mixed.rows.is_empty());
    state.panel.left_out = left.map(|&(i, why)| format!("{}: {why}", named(&[i]))).collect();
}

/// The edge picked for a surfacing layer's rows to run along, where [`WeldDialog::start`] is one.
fn rows_edge(state: &WeldDialog) -> Option<&Value> {
    state.start.as_ref()?.get(0).filter(|pick| pick["edge"].is_array())
}

/// The pick made since the box Rows along was clicked: a straight edge is the one the rows run along, anything else is
/// refused. Either way it is no pick of the weld's place.
fn rows_run_along(app: &SolveApp, d: &mut Dialog, target: &Sel) {
    let world = app.session.world_state().unwrap_or_default();
    let straight = |body: &str, index: usize| {
        world.body(body).is_some_and(|part| solidcraft_feature_weld::weld_surfacing::straight_edge(&part.body, index).is_some())
    };
    let along = match target {
        Sel::Edge { body, index, .. } if straight(body, *index) => pick_of(target),
        _ => None,
    };
    let Some(pick) = along else {
        d.refuse(app, tr!("ui.weld.rows_along.straight").into());
        return;
    };
    if let Kind::Weld(state) = &mut d.kind {
        state.start = Some(json!([pick]));
    }
}

/// Takes the plane or the direction clicked for a floating weld's angle out of `input`: what is no curve or contour of the
/// sketch the weld runs in, with the edges it brought by Tangent Chain. None: a curve more for the weld.
fn take_reference(input: &mut crate::selection::SelInput) -> Option<Sel> {
    let sketch = input.items.first().and_then(sketched)?;
    let own = |sel: &Sel| sketched(sel) == Some(sketch);
    // (the seeds are what was clicked)
    let clicked = input.chain_seeds.iter().map(|(sel, _)| sel).rev().chain(input.items.iter().rev()).find(|sel| !own(sel)).cloned()?;
    input.items.retain(own);
    input.chain_seeds.retain(|(sel, _)| own(sel));
    input.chain_written = input.items.clone();
    Some(clicked)
}

/// The pick made since the box Angle from was clicked: the angle weld.create reads from it (`angle_from`) goes in the
/// angle's box, once; the pick is none of the weld's. What gives no angle is refused, and the angle stays.
fn read_angle(app: &SolveApp, d: &mut Dialog) {
    if let Kind::Weld(state) = &mut d.kind {
        (state.size_from, state.panel.size_target_active) = (None, false);
    }
    let Some(clicked) = d.inputs.first_mut().and_then(take_reference) else { return };
    let from = match &clicked {
        Sel::Face { .. } | Sel::Plane { .. } => crate::dialogs::plane_value(&app.session, Some(&clicked)).map(|plane| json!({ "plane": plane })),
        _ => crate::dialogs::axis_param(app, &clicked).ok().and_then(|axis| match axis.get("dir") {
            Some(dir) => Some(json!({"direction": {"vector": dir}})),
            None => axis.is_string().then(|| json!({ "direction": axis })),
        }),
    };
    let read = from.ok_or_else(|| tr!("ui.weld.angle_from.refused").to_string()).and_then(|from| {
        let mut weld = request(d)?;
        if let Some(raw) = weld.as_object_mut() {
            for key in ["replace", "fuse", "symbol", "angle"] {
                raw.remove(key);
            }
            raw.insert("angle_from".into(), from);
        }
        app.session.weld_settings(&weld)
    });
    match read {
        Ok(settings) => {
            if let (Kind::Weld(state), Some(angle)) = (&mut d.kind, settings.angle) {
                state.panel.float_angle = angle.to_string();
            }
            d.error = None;
        }
        Err(why) => d.refuse(app, why),
    }
    chips(d, false);
}

/// Size up to's box clicked: the next pick in the view is what the weld reaches (a click on the
/// box again lets go). The joint must be picked first.
fn arm_size_up_to(app: &mut SolveApp, d: &mut Dialog) {
    let count = d.inputs.first().map_or(0, |input| input.items.len());
    let Kind::Weld(state) = &mut d.kind else { return };
    if state.size_from.take().is_some() {
        state.panel.size_target_active = false;
        return;
    }
    if count == 0 {
        d.refuse(app, "Size up to: pick the joint first, then click this box and pick the edge, face or corner the weld should reach.".into());
        return;
    }
    state.size_from = Some(count);
    state.panel.size_target_active = true;
    if state.panel.angle_from_offered() {
        app.set_status(tr!(app, "ui.weld.angle_from.pick").to_string(), false);
        return;
    }
    if state.panel.rows_separate() {
        app.set_status(tr!(app, "ui.weld.rows_along.pick").to_string(), false);
        return;
    }
    app.set_status(tr!(app, "ui.weld.size_up_to.pick").to_string(), false);
}

/// The fillet's size measured once (T355) up to the pick made since Size up to's box was
/// clicked (an edge, a face or a corner the weld should reach): the picks before it name the
/// joint, the number goes into the size box and that pick is taken out of the weld's picks
/// again, measured or not. A refusal is shown in the builder's words. Nothing is measured when
/// the box was not armed or a pick was taken out instead: the box just lets go.
fn size_up_to(app: &mut SolveApp, d: &mut Dialog) {
    if matches!(&d.kind, Kind::Weld(state) if state.size_from.is_some() && state.panel.angle_from_offered()) {
        read_angle(app, d);
        return;
    }
    let Kind::Weld(state) = &mut d.kind else { return };
    state.panel.size_target_active = false;
    let armed = state.size_from.take();
    let target =
        d.inputs.first_mut().and_then(|input| if armed.is_some_and(|n| input.items.len() > n.max(1)) { take_last_pick(input) } else { None });
    let Some(target) = target else { return };
    if matches!(&d.kind, Kind::Weld(state) if state.panel.rows_separate()) {
        rows_run_along(app, d, &target);
        return;
    }
    // the side whose size box is shown (W477)
    let Kind::Weld(state) = &d.kind else { return };
    let (own, side) = (state.panel.edits_other(), state.panel.side_edited());
    let mut key = if side.legs_unequal() || side.unequal_legs {
        "z1"
    } else if side.size_by_leg {
        "z"
    } else {
        "a"
    };
    let measured = request(d).and_then(|mut weld| {
        if let Some(raw) = weld.as_object_mut() {
            // (the welds it takes in are weld.create's to read alone)
            raw.remove("fuse");
            // (a joint gone with its part has nothing to measure)
            let world = app.session.world_state().unwrap_or_default();
            for group in raw.get_mut("picks").and_then(Value::as_object_mut).into_iter().flat_map(|groups| groups.values_mut()) {
                if let Some(picks) = group.as_array_mut() {
                    picks.retain(|pick| pick["body"].as_str().is_none_or(|body| world.body(body).is_some()));
                }
            }
            for key in ["replace", "symbol"] {
                raw.remove(key);
            }
        }
        let pick = pick_of(&target).ok_or_else(|| "Size up to: pick an edge, a face or a corner.".to_owned())?;
        let mut up_to = |key: &str| app.run("weld.size_up_to", json!({"weld": weld, "size": key, "target": pick, "other_side": own}));
        let first = up_to(key);
        // two legs: the pick sizes the one it would size were they equal (`z`), the second as well
        if key == "z1"
            && let Ok(told) = up_to("z")
            && !first.as_ref().is_ok_and(|first| first["value_mm"] == told["value_mm"])
            && let Ok(second) = up_to("z2")
            && second["value_mm"] == told["value_mm"]
        {
            key = "z2";
            return Ok(second);
        }
        first
    });
    let value = measured.as_ref().ok().and_then(|v| v.get("value_mm")).and_then(Value::as_f64);
    match value {
        Some(value) => {
            if let Kind::Weld(state) = &mut d.kind {
                // measured in mm, shown in the panel's unit: to a hundredth of a mm (a ten-thousandth
                // of an inch, a hundred-thousandth of a foot or a metre)
                let places = if state.panel.unit.1 > 100.0 {
                    5
                } else if state.panel.unit.1 > 1.0 {
                    4
                } else {
                    2
                };
                let text = format!("{:.places$}", value / state.panel.unit.1);
                let text = text.trim_end_matches('0').trim_end_matches('.').to_owned();
                let size = match state.panel.other.as_deref_mut().filter(|_| own) {
                    Some(other) => &mut other.size,
                    None => &mut state.panel.size,
                };
                match key {
                    "z1" => size.z1 = text,
                    "z2" => size.z2 = text,
                    "z" => size.z = text,
                    _ => size.a = text,
                }
            }
            d.error = None;
        }
        None => d.refuse(app, measured.err().unwrap_or_else(|| "Size up to: no size was measured.".to_owned())),
    }
    chips(d, false);
}

/// "All points of this sketch" (pg2 task 8): every lone point of the sketch a point was picked
/// from, where its sketch puts it now, added as a place of its own (each a chip that can be
/// taken out again); the ones picked already are kept once. Where it adds none, why is shown.
fn all_sketch_points(app: &SolveApp, d: &mut Dialog) {
    let Kind::Weld(state) = &d.kind else { return };
    let Some(sketch) = state.point_sketch else { return };
    let points: Vec<_> = crate::viewport::standalone_sketch_points(app).into_iter().filter(|(s, _)| *s == sketch).map(|(_, p)| p).collect();
    let Some(input) = d.inputs.first_mut() else { return };
    let (none, before) = (points.is_empty(), input.items.len());
    for point in points {
        let same = |q: &cad_values::Vec3| {
            let d = *q - point;
            d.x * d.x + d.y * d.y + d.z * d.z <= 1e-18
        };
        let picked = input.items.iter().any(|sel| matches!(sel, Sel::Vertex { point: q, .. } if same(q)));
        if !picked {
            input.items.push(Sel::Vertex { body: String::new(), point });
        }
    }
    if input.items.len() > before {
        d.error = None;
    } else if none {
        d.refuse(app, tr!(app, "ui.weld.all_points.none").to_owned());
    } else {
        d.refuse(app, tr!(app, "ui.weld.all_points.picked").to_owned());
    }
    chips(d, false);
}

/// The ids of all the welds made, from weld.create's reply `created`.
fn every_id(created: &Value) -> Vec<u64> {
    match created.get("all").and_then(Value::as_array) {
        Some(all) => all.iter().filter_map(Value::as_u64).collect(),
        None => created.get("id").and_then(Value::as_u64).into_iter().collect(),
    }
}

/// OK on picks of several types (#24180 W7): every weld of the "Will create" list made through
/// weld.create, each with its row's settings and picks, and all of them taken back by one undo.
/// All or none: where one cannot be made, those made before it are taken back, every pick and row stays as it
/// was, and the panel shows that weld's row and says which it is and why.
/// `keep_open`: New weld bead, the panel stays open for the next welds. False: the panel closes.
fn make_all(app: &mut SolveApp, d: &mut Dialog, keep_open: bool) -> bool {
    let Kind::Weld(state) = &mut d.kind else { return false };
    if let Some(row) = state.mixed.rows.get_mut(state.mixed.at) {
        row.1 = state.panel.clone();
    }
    let (rows, at) = (state.mixed.rows.clone(), state.mixed.at);
    let (start_doc, start) = (app.session.doc.clone(), crate::undo_merge::UndoMark::of(&app.session.undo));
    // (the first weld of each row, and all of them: beside a plate that steps back a row makes several)
    let (mut made, mut listed) = (Vec::new(), Vec::new());
    let mut failed = None;
    for (k, row) in rows.iter().enumerate() {
        if let Kind::Weld(state) = &mut d.kind {
            state.mixed.at = k;
            state.panel = row.1.clone();
            // (shown by this, not chosen by hand: the next clicks tell their type again)
            state.told_type = Some(row.1.weld_type);
        }
        // (a butt weld whose row was never shown: no preview has read the groove of its plates)
        let unread = row.1.weld_type == WeldType::Butt && !row.1.floating && !row.1.groove_read;
        if unread
            && let Ok(p) = request(d)
            && let Ok(Some((settings, world))) = app.session.weld_preview_plan(&p)
            && let Kind::Weld(state) = &mut d.kind
        {
            take_groove(state, solidcraft_engine::weld_beads::weld_groove_shape(&settings, &world));
        }
        // (a fillet not shown, sized to its sheet: the leg is the sheet's in its own corner too, W479)
        let of_sheet = row.1.auto_size.as_ref().is_some_and(|(_, last)| *last == last::throat_and_leg(&row.1)) && row.1.size.z != row.1.opening.z;
        if k != at
            && row.1.weld_type == WeldType::Fillet
            && of_sheet
            && let Ok(p) = request(d)
            && let Ok(Some((settings, world))) = app.session.weld_preview_plan(&p)
            && let Kind::Weld(state) = &mut d.kind
        {
            let [legs, _] = solidcraft_engine::weld_beads::weld_legs_per_throat(&settings, &world);
            state.panel.leg_per_throat = legs.unwrap_or(std::f64::consts::SQRT_2);
            let leg = state.panel.mm(&state.panel.size.z);
            open_at_sheet(&mut state.panel, leg);
        }
        let read = crate::weld_panel::symbol::by_hand_read(&row.1);
        match read.and_then(|()| request(d)).and_then(|p| papers::run(app, d, "weld.create", p)) {
            Ok(created) => {
                made.extend(created.get("id").and_then(Value::as_u64));
                listed.extend(every_id(&created));
            }
            Err(why) => {
                failed = Some((k, why));
                break;
            }
        }
    }
    let mut steps = made.len();
    if made.len() > 1 {
        let label = app.session.undo.last().map(|s| s.label.clone()).unwrap_or_default();
        if crate::undo_merge::merge_undo(&mut app.session.undo, &start_doc, &start, &label) > 0 {
            steps = 1;
        }
    }
    // (taken back for good: Redo would bring back a part of them)
    if failed.is_some() && (0..steps).all(|_| app.run("edit.undo", json!({})).is_ok() && app.session.redo.pop().is_some()) {
        made.clear();
        listed.clear();
    }
    let Kind::Weld(state) = &mut d.kind else { return false };
    state.placed = made.clone();
    for id in &listed {
        if !state.made.contains(id) {
            state.made.push(*id);
        }
    }
    let rest: Option<Vec<usize>> = match &failed {
        None if !keep_open => return false,
        None => Some(Vec::new()),
        Some((k, _)) => (!made.is_empty()).then(|| rows[*k..].iter().flat_map(|row| row.0.iter().copied()).collect()),
    };
    if let Some(rest) = rest {
        state.mixed = Mixed::default();
        applied_again(app, state);
        if let Some(input) = d.inputs.first_mut() {
            let kept = input.items.iter().enumerate().filter(|(i, _)| rest.contains(i)).map(|(_, sel)| sel.clone()).collect();
            input.items = kept;
        }
    }
    match failed {
        Some((k, why)) => {
            let kind = rows.get(k).map_or("", |row| solidcraft_ui_text::tr_by_id(row.1.weld_type.info().label));
            let which = row_number(app, state, k);
            d.refuse(app, format!("{which} {kind}: {why}"));
        }
        None => d.error = None,
    }
    true
}

/// Handle the same events for the live host and headless lifecycle tests.
pub(crate) fn event(app: &mut SolveApp, d: &mut Dialog, event: WeldPanelEvent) -> bool {
    match event {
        WeldPanelEvent::Cancel => return false,
        WeldPanelEvent::Done | WeldPanelEvent::NewBead if matches!(&d.kind, Kind::Weld(state) if !state.mixed.rows.is_empty()) => {
            let open = make_all(app, d, event == WeldPanelEvent::NewBead);
            applied(app, d, open);
            return open;
        }
        WeldPanelEvent::EditRow(k) => {
            if let Kind::Weld(state) = &mut d.kind {
                let row = lines(state).get(k).map(|line| line.0);
                show_row(state, row.unwrap_or(k));
            }
        }
        WeldPanelEvent::Done | WeldPanelEvent::NewBead => {
            let result = request(d).and_then(|p| {
                if let Kind::Weld(state) = &d.kind {
                    crate::weld_panel::symbol::look(&state.panel)?;
                    crate::weld_panel::symbol::bead_colour(&state.panel)?;
                    crate::weld_panel::symbol::by_hand_read(&state.panel)?;
                }
                papers::run(app, d, "weld.create", p)
            });
            match result {
                Ok(created) => {
                    // what the builder said of the weld just made, from the beads the evaluation
                    // laid: shown in the panel kept open, or on the status line when it closes
                    let told = built_notices(app, created["id"].as_u64());
                    if event == WeldPanelEvent::Done {
                        tell_on_status(app, &told);
                        return false;
                    }
                    if let Kind::Weld(state) = &mut d.kind {
                        let new = every_id(&created).into_iter().filter(|id| !state.made.contains(id)).collect::<Vec<_>>();
                        state.made.extend(new);
                        applied_again(app, state);
                        state.panel.notices = told;
                    }
                    if let Some(input) = d.inputs.first_mut() {
                        input.items.clear();
                    }
                    d.error = None;
                }
                Err(error) => d.refuse(app, error),
            }
        }
        WeldPanelEvent::DefineSymbol => d.refuse(app, tr!(app, "ui.weld.create.symbol_unavailable").into()),
        WeldPanelEvent::Pick(_) | WeldPanelEvent::PickAgain(_) => app.set_status(tr!(app, "ui.weld.pick_in_view").to_string(), false),
        WeldPanelEvent::PicksChanged => chips(d, true),
        WeldPanelEvent::SketchChain(on) => {
            d.set_input_chain(&app.session, 0, on);
            chips(d, false);
        }
        WeldPanelEvent::SizeUpTo => arm_size_up_to(app, d),
        WeldPanelEvent::RowsAlongOff => {
            if let Kind::Weld(state) = &mut d.kind {
                (state.start, state.panel.rows_along) = (None, None);
            }
        }
        WeldPanelEvent::AllSketchPoints => all_sketch_points(app, d),
        WeldPanelEvent::EditMade(id) => edit_made(app, d, id),
        // one undo step of its own; a weld with a look of its own keeps it
        WeldPanelEvent::SymbolLookAll => {
            let Kind::Weld(state) = &d.kind else { return true };
            let Some(look) = crate::weld_panel::symbol::look_for_all(&state.panel) else { return true };
            match app.run("weld.symbol.look", json!({ "look": look })) {
                Ok(_) => {
                    d.error = None;
                    if let Kind::Weld(state) = &mut d.kind {
                        state.panel.design_tail_lines = design_tail_lines(&app.session.doc);
                        state.panel.design_look = app.session.doc.weld_symbol_look.clone().unwrap_or_default();
                    }
                }
                Err(error) => d.refuse(app, error),
            }
        }
        // W17: the edited weld's 3D symbol back to its default place, one undo step (a weld not
        // made yet has none to reset)
        WeldPanelEvent::SymbolPlaceReset => {
            let Kind::Weld(state) = &d.kind else { return true };
            if let Some(id) = state.editing {
                match app.run("weld.symbol.place", json!({ "id": id, "reset": true })) {
                    Ok(_) => d.error = None,
                    Err(error) => d.refuse(app, error),
                }
            }
        }
        _ => {}
    }
    true
}

/// The shared tool host's Done and New weld bead: saves the panel's weld, or every weld of its
/// "Will create" list, and keeps the ids of those saved for [`applied`].
pub(crate) fn place(app: &mut SolveApp, d: &mut Dialog) -> Result<(), String> {
    if matches!(&d.kind, Kind::Weld(state) if !state.mixed.rows.is_empty()) {
        if make_all(app, d, false) {
            // refused at one of them: none is made
            applied(app, d, true);
            return Err(d.error.clone().unwrap_or_default());
        }
        if let Kind::Weld(state) = &d.kind {
            last::remember(app, state);
        }
        return Ok(());
    }
    // (not in [`request`]: the preview goes on while a box is being typed in)
    if let Kind::Weld(state) = &d.kind {
        crate::weld_panel::symbol::by_hand_read(&state.panel)?;
        state.panel.testing.check()?;
    }
    let (start_doc, start) = (app.session.doc.clone(), crate::agent_chat::UndoMark::of(&app.session.undo));
    // (the welds the panel's settings are of, and all that were made: beside a plate that steps back one makes several)
    let (mut saved, mut made) = (Vec::new(), Vec::new());
    for (command, p) in crate::dialogs::apply_commands(app, d)? {
        let created = papers::run(app, d, &command, p)?;
        saved.extend(created.get("id").and_then(Value::as_u64));
        made.extend(every_id(&created));
    }
    if let Kind::Weld(state) = &mut d.kind {
        // (the results entered of the edited weld's tests, in the edit's undo step; the edit itself is made already)
        let steps = state.panel.testing.steps();
        if !steps.is_empty() {
            // (an edit that changed nothing else may have made no step)
            let made = app.session.undo.last().filter(|_| !Arc::ptr_eq(&app.session.doc, &start_doc)).map(|step| step.label.clone());
            let label = made.unwrap_or_else(|| tr!("cmd.weld.inspection").to_owned());
            match steps.into_iter().try_for_each(|p| app.run("weld.inspection", p).map(|_| ())) {
                Ok(()) => state.panel.testing.let_go(),
                Err(why) => app.set_status(why, true),
            }
            crate::undo_merge::merge_undo(&mut app.session.undo, &start_doc, &start, &label);
        }
        // (the "Welds made" list, as [`make_all`] fills it)
        let new: Vec<u64> = made.into_iter().filter(|id| !state.made.contains(id)).collect();
        state.made.extend(new);
        state.placed = saved;
        last::remember(app, state);
    }
    Ok(())
}

/// After the shared tool host applied the dialog's weld (the production path, whose panel body
/// emits no Done or New Bead): what the builder said of the welds [`place`] just saved,
/// from the beads the evaluation laid. Kept open for the next bead (`again`), the panel shows
/// every notice; closing, the status line tells them all.
pub(crate) fn applied(app: &mut SolveApp, d: &mut Dialog, again: bool) {
    let Kind::Weld(state) = &mut d.kind else { return };
    // by id: an edited weld keeps its place in the list, so the last one may be another
    let told: Vec<WeldNotice> = state.placed.iter().flat_map(|&id| built_notices(app, Some(id))).collect();
    if again {
        state.panel.notices = told;
    } else {
        tell_on_status(app, &told);
    }
}

/// Every notice of `told` on the status line, in the builder's order (a gap and a hole under the
/// toe both); nothing when there is none.
fn tell_on_status(app: &mut SolveApp, told: &[WeldNotice]) {
    // (two joints told the same: once)
    let mut texts: Vec<&str> = Vec::new();
    for text in told.iter().filter_map(|n| n.text.as_deref()) {
        if !texts.contains(&text) {
            texts.push(text);
        }
    }
    let text = texts.join(" ");
    if !text.is_empty() {
        app.set_localized_status(text, false);
    }
}

/// Weld-on Parts with the place clicked, where a new stud weld has nothing picked but one flat face of a plate or one
/// sketch point: this panel would draw a collar there with no stud in it, that tool places the stud together with its weld.
/// A stud's own flat end, round all the way, is not such a place: its weld is at the other end.
pub(crate) fn weld_on_instead(app: &SolveApp, d: &Dialog) -> Option<Dialog> {
    use solidcraft_engine::kernel::{edge_circle, face_edge_indices};
    let Kind::Weld(state) = &d.kind else { return None };
    if state.panel.weld_type != WeldType::Stud || state.editing.is_some() {
        return None;
    }
    let [place] = d.inputs.first()?.items.as_slice() else { return None };
    match place {
        Sel::Face { body, index, .. } => {
            let world = app.session.world_state().ok()?;
            let plate = &world.body(body)?.body;
            plate.planar_face(*index)?;
            if face_edge_indices(plate, *index).into_iter().all(|edge| edge_circle(plate, edge).is_some()) {
                return None;
            }
        }
        // (a sketch point as it is clicked, or as the rows of another type have made it a fixed place)
        Sel::SketchPoint { .. } => {}
        Sel::Vertex { body, .. } if body.is_empty() => {}
        _ => return None,
    }
    let (Kind::WeldPart(mut parts), mut inputs) = crate::dialogs_weld_part::start(app, "weld.part.place")? else { return None };
    parts.weld = Some(state.clone());
    inputs.first_mut()?.items.push(place.clone());
    Some(Dialog::new(Kind::WeldPart(parts), inputs))
}

/// The other way about: Weld-on Parts took over at a click on the plate, and now a stud that stands there already is
/// clicked, by its side or its foot edge. Its weld is this panel's: it comes back as it was, with the stud and the places
/// clicked before it. The rim and the wall of a hole are places for a part and stay there.
pub(crate) fn weld_instead(app: &SolveApp, d: &Dialog) -> Option<Dialog> {
    use solidcraft_engine::kernel::{edge_circle, exact_cylinder_face};
    let Kind::WeldPart(parts) = &d.kind else { return None };
    let state = parts.weld.as_ref()?;
    let (stud, places) = d.inputs.first()?.items.split_last()?;
    let (Sel::Face { body, .. } | Sel::Edge { body, .. }) = stud else { return None };
    let on_it = |place: &Sel| matches!(place, Sel::Face { body: b, .. } | Sel::Edge { body: b, .. } if b == body);
    if places.iter().any(on_it) {
        return None;
    }
    let world = app.session.world_state().ok()?;
    let part = &world.body(body)?.body;
    let round = |face: usize| exact_cylinder_face(part, face).is_some_and(|side| !side.internal);
    let of_stud = match stud {
        Sel::Face { index, .. } => round(*index),
        Sel::Edge { index, .. } => edge_circle(part, *index).is_none() || part.topology().edge_faces(*index).into_iter().any(round),
        _ => false,
    };
    if !of_stud {
        return None;
    }
    let mut weld = Dialog::for_command(app, "weld.create")?;
    weld.kind = Kind::Weld(state.clone());
    // (the stud first: that is how the weld tells it from the plate)
    weld.inputs.first_mut()?.items = std::iter::once(stud).chain(places).cloned().collect();
    Some(weld)
}

/// Whether `d` is the Weld panel while it takes points: those of 3D curves too (W89).
pub(crate) fn takes_points(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Weld(_)) && d.active_input().is_some_and(|input| input.accept & crate::selection::POINTS != 0)
}

/// The shared tool host owns placement, keyboard routing, validation and actions.
pub(crate) fn rows(app: &mut SolveApp, d: &mut Dialog, host: &mut impl crate::dialogs::tool_body::ToolBody) {
    // a face or edge clicked again is taken out, except where the type takes places on one face
    collect_for_type(d);
    // A bead is drawn like a body but is none: a pick on a bead is dropped.
    let world = app.session.world_state().unwrap_or_default();
    // An edited weld's own pick, or one of a weld it takes in, stays though its part is gone: only
    // the user takes it out.
    let edited: Vec<u64> = match &d.kind {
        Kind::Weld(state) => state.editing.into_iter().chain(state.fused.iter().map(|f| f.0)).collect(),
        _ => Vec::new(),
    };
    let saved = |body: &String| {
        let mut welds = app.session.doc.welds.iter().filter(|w| edited.contains(&w.id));
        welds.any(|w| w.settings.picks.values().flatten().any(|pick| pick.body.as_ref() == Some(body)))
    };
    if let Some(input) = d.inputs.first_mut() {
        input.items.retain(|sel| match sel {
            Sel::Face { body, .. } | Sel::Edge { body, .. } => world.body(body).is_some() || saved(body),
            _ => true,
        });
        // a sketch point picked is a fixed point where its sketch puts it now
        let mut sketch_picked = None;
        for sel in &mut input.items {
            let Sel::SketchPoint { id } = sel else { continue };
            let at = id.split_once(':').and_then(|(sketch, point)| {
                let sketch = sketch.parse::<u64>().ok()?;
                sketch_picked = Some(sketch);
                // (else a point of a 3D curve, `curve:index`)
                crate::primitive_placement::world_point(&app.session, &Sel::ExternalSketchPoint { sketch, id: point.to_string() })
                    .or_else(|| solidcraft_engine::doc::construct::sketch_point_position(&world, sketch, point))
            });
            if let Some(point) = at {
                *sel = Sel::Vertex { body: String::new(), point };
            }
        }
        let none_left = input.items.is_empty();
        // (pg2 task 8) all points of that sketch are offered until the picks are cleared
        if let Kind::Weld(state) = &mut d.kind {
            if none_left {
                state.point_sketch = None;
            } else if sketch_picked.is_some() {
                state.point_sketch = sketch_picked;
            }
            state.panel.sketch_points = state.point_sketch.is_some();
        }
    }
    // rows run along an edge on a flat face alone: round a round one they are rings
    if let (Kind::Weld(state), Some(input)) = (&mut d.kind, d.inputs.first()) {
        let flat = |sel: &Sel| match sel {
            Sel::Face { body, index, .. } => world.body(body).is_none_or(|part| part.body.planar_face(*index).is_some()),
            _ => false,
        };
        state.panel.rows_on_flat = input.items.iter().any(flat);
    }
    // From's or To's box clicked, or the pick made since (W32)
    limits::follow(app, d);
    // Size up to's box armed: only a fillet has it, surfacing rows their edge's and a floating weld its angle's; a pick made
    // since is what the weld reaches
    if let Kind::Weld(state) = &mut d.kind
        && state.panel.side_edited().weld_type != WeldType::Fillet
        && !(state.panel.rows_separate() && state.panel.rows_on_flat)
        && !state.panel.angle_from_offered()
        && state.panel.limits.active.is_none()
    {
        state.size_from = None;
        state.panel.size_target_active = false;
    }
    let reached = match (&d.kind, d.inputs.first()) {
        (Kind::Weld(state), Some(input)) => state.size_from.is_some_and(|n| n != input.items.len()),
        _ => false,
    };
    if reached {
        size_up_to(app, d);
    }
    if let Kind::Weld(state) = &mut d.kind {
        let named = rows_edge(state).and_then(|pick| Some((pick["body"].as_str()?, pick["index"].as_u64()?)));
        state.panel.rows_along = named.map(|(body, index)| tr!("ui.weld.pick.edge", body = body, index = &index.to_string()).to_string());
    }
    chips(d, false);
    // a stud picked by its own part (its foot edge or its side) takes its size from that part
    let stud_picked =
        d.inputs.first().and_then(|input| input.items.iter().find(|sel| matches!(sel, Sel::Face { .. } | Sel::Edge { .. }))).is_some_and(|sel| {
            match sel {
                Sel::Edge { .. } => true,
                Sel::Face { body, index, .. } => world.body(body).is_some_and(|part| part.body.planar_face(*index).is_none()),
                _ => false,
            }
        });
    // more places clicked than there are such studs: each one over is a stud of the size typed
    let stud_places = d.inputs.first().is_some_and(|input| {
        let of_stud = |sel: &Sel| match sel {
            Sel::Edge { .. } => true,
            Sel::Face { body, index, .. } => world.body(body).is_some_and(|part| part.body.planar_face(*index).is_none()),
            _ => false,
        };
        let part = |sel: &Sel| match sel {
            Sel::Edge { body, .. } | Sel::Face { body, .. } | Sel::Vertex { body, .. } => body.clone(),
            _ => String::new(),
        };
        let clicked: Vec<String> = input.items.iter().filter(|sel| !of_stud(sel)).map(part).collect();
        // (a straight edge of the plate clicked too names the plate, no stud)
        let studs: std::collections::BTreeSet<String> =
            input.items.iter().filter(|sel| of_stud(sel)).map(part).filter(|body| !clicked.contains(body)).collect();
        clicked.len() > studs.len()
    });
    // a butt or edge weld on a touching mitre (B18, B23-U5): toe width asked for, no concave face
    // (read once for the picks, not every frame)
    let mitre_joint = match (&mut d.kind, d.inputs.first()) {
        (Kind::Weld(state), Some(input)) if matches!(state.panel.weld_type, WeldType::Butt | WeldType::Edge) => {
            let butt = state.panel.weld_type == WeldType::Butt;
            let read_for = format!("{butt} {:?}", input.items);
            match &state.mitre_seen {
                Some((seen, on)) if *seen == read_for => *on,
                _ => {
                    let on = on_mitre(&world, &input.items, butt);
                    // its cut faces are a square groove: shown at once, not the V a new weld starts
                    // with until the preview has read the plates (B4-U8)
                    if on && butt && state.editing.is_none() && !state.panel.groove_read {
                        (state.panel.groove, state.panel.read_groove) = (0, None);
                    }
                    state.mitre_seen = Some((read_for, on));
                    on
                }
            }
        }
        _ => false,
    };
    // a butt weld on a box section's end can run all around it (B17-U1; read once for the picks)
    if let (Kind::Weld(state), Some(input)) = (&mut d.kind, d.inputs.first()) {
        let butt = state.panel.weld_type == WeldType::Butt;
        let read_for = format!("{:?}", input.items);
        if butt && state.hollow_seen.as_ref().is_none_or(|(seen, _)| *seen != read_for) {
            state.hollow_seen = Some((read_for, on_hollow(&world, &input.items)));
        }
        state.panel.hollow_joint = butt && state.hollow_seen.as_ref().is_some_and(|(_, on)| *on);
    }
    if let Kind::Weld(state) = &mut d.kind {
        state.panel.stud_picked = stud_picked;
        state.panel.mitre_joint = mitre_joint;
        state.panel.stud_places = stud_places;
        // (the other side's own weld lies on the same mitre)
        if let Some(other) = state.panel.other.as_deref_mut() {
            other.mitre_joint = mitre_joint;
        }
    }
    let running = follow_picks(app, d);
    hold_unread(d, running);
    if running | count_rows(app, d) | papers::read(app, d) {
        // look again for the type or the preview's beads worked out off the window thread
        // (soon: a preview is often ready within a few milliseconds)
        host.request_frame_after(std::time::Duration::from_millis(5));
    }
    chips(d, false);
    if let (Kind::Weld(state), Some(input)) = (&mut d.kind, d.inputs.first()) {
        list_rows(app, state, &input.items);
        members::show(state, &input.items, &world);
    }
    if let Kind::Weld(state) = &mut d.kind {
        if state.editing.is_none() {
            state.panel.number = row_number(app, state, state.mixed.at);
        }
        list_made(app, state);
        // why the weld cannot be placed yet, in red above the fields (never scrolls the panel)
        if let Some(why) = &state.why {
            let why = said::told(why, solidcraft_ui_text::locale());
            host.show([crate::tool_form::Field::warning("weld_why", &why)]);
        }
        // what the user is told about the bead drawn: a size made smaller to fit, say
        for (k, note) in notes(state).iter().enumerate() {
            let id = format!("weld_note_{k}");
            host.show([crate::tool_form::Field::hint(&id, note)]);
        }
        if let Some(held) = state.panel.held_spot() {
            let (unit, scale) = (&state.panel.unit.0, state.panel.unit.1);
            let parts = if scale > 1.0 { 10_000.0 } else { 100.0 };
            let shown = |mm: f64| format!("{} {unit}", solidcraft_engine::doc::weld_spot::cut_down(mm / scale, parts));
            let (spot, off, fits, proposed) = (held.spot.to_string(), shown(held.room), shown(2.0 * held.room), shown(held.proposed));
            let line = tr!("ui.weld.size.held", spot = &spot, off = &off, fits = &fits, proposed = &proposed);
            host.show([crate::tool_form::Field::hint("weld_spot_held", &line)]);
        }
        if let Some(why) = state.side_lost {
            let text = format!("Side is back on the arrow side: {why}");
            host.show([crate::tool_form::Field::warning("weld_side_lost", &text)]);
        }
        state.panel.differs_row(&mut |fields| host.show(fields), "weld_differs");
        let mut fuse = false;
        if let Some(offer) = &state.fuse {
            let line = tr!("ui.weld.fuse_offer", weld = &offer.name);
            host.show([crate::tool_form::Field::labeled_action("weld_fuse", &line, tr!("ui.weld.fuse"), true, &mut fuse)]);
            if let Some(lost) = not_kept(app, state) {
                host.show([crate::tool_form::Field::hint("weld_fuse_lost", &lost)]);
            }
        }
        if let Some(told) = one_from_to_told(state) {
            host.show([crate::tool_form::Field::hint("weld_fuse_from_to", &told)]);
        }
        let requested = crate::weld_panel::show_body(host, &mut state.panel);
        event(app, d, requested);
        if fuse {
            fuse_touching(app, d);
        }
    }
    // the pick whose row is under the pointer is lit in the view, as other tools' lists light theirs
    let hovered = match (&d.kind, d.inputs.first()) {
        (Kind::Weld(state), Some(input)) => {
            state.panel.pick_hovered.and_then(|i| input.items.iter().filter(|sel| chip(sel).is_some()).nth(i)).cloned()
        }
        _ => None,
    };
    let hovered = hovered.map(|sel| (0, sel));
    if d.list_hover != hovered {
        d.list_hover = hovered;
        host.request_frame_after(std::time::Duration::ZERO);
    }
    // the type the clicks or the panel chose in this frame takes the next click its own way
    collect_for_type(d);
}

/// `note`, one of the builder's as [`notes`] tells it, in `language`: as it is where the panel has no words of its own for
/// it, and in English, which is the builder's. One without a code of its own is found by its words ([`said`]).
fn in_language(state: &WeldDialog, note: String, language: solidcraft_ui_text::Locale) -> String {
    if language.catalog().id.starts_with("en") {
        return note;
    }
    let set = crate::weld_panel::symbol::by_hand_sent(&state.panel);
    let (unit, scale) = (&state.panel.unit.0, state.panel.unit.1);
    let in_unit = |text: &str| whole_mm(&solidcraft_engine::weld_beads::in_unit(text, unit, scale));
    let Some((_, told)) = state.told.iter().find(|(text, _)| set.note(&in_unit(text)) == note) else { return said::told(&note, language) };
    let sentence = |told: &solidcraft_engine::doc::weld_build::Told| {
        let code = match told.code {
            // (the symbol as it is now: the weld is not built again for it)
            "symbol_shows_drawn" | "symbol_keeps_by_hand" if set.sets_size() => "symbol_keeps_by_hand",
            "symbol_shows_drawn" | "symbol_keeps_by_hand" => "symbol_shows_drawn",
            code => code,
        };
        let words: Vec<(&str, String)> = told.words.iter().map(|(name, word)| (*name, said::told(&in_unit(word), language))).collect();
        let words: Vec<(&str, &str)> = words.iter().map(|(name, word)| (*name, word.as_str())).collect();
        in_unit(&language.format(&format!("ui.weld.notice.{code}"), &words))
    };
    told.iter().map(sentence).collect::<Vec<_>>().join(" ")
}

/// What the user is told about the bead previewed, with what it says of the symbol as the symbol is now
/// ([`solidcraft_feature_weld::weld_symbol_by_hand::SymbolByHand::note`]).
fn notes(state: &WeldDialog) -> Vec<String> {
    let set = crate::weld_panel::symbol::by_hand_sent(&state.panel);
    let twice = told_as_held(&state.panel);
    state
        .notes
        .iter()
        .filter(|note| twice.as_ref() != Some(*note))
        .map(|note| in_language(state, set.note(note), solidcraft_ui_text::locale()))
        .collect()
}

/// The builder's notice that a spot lies too near an edge (W47), where the panel's line on the size that spot
/// holds ([`WeldPanelState::held_spot`]) says how near already.
fn told_as_held(panel: &WeldPanelState) -> Option<String> {
    use solidcraft_engine::doc::weld_build::WeldNotice as Built;
    let spot = u32::try_from(panel.held_spot()?.spot).ok()?;
    let told = panel.built.iter().find(|n| matches!(n, Built::SpotRule(rule) if rule.near_edge() == Some(spot)))?;
    Some(solidcraft_engine::weld_beads::in_unit(&told.text()?, &panel.unit.0, panel.unit.1))
}

/// The weld symbol's editor, in its own window while it is open.
pub(crate) fn symbol_window(app: &mut SolveApp, d: &mut Dialog, ctx: &egui::Context) {
    let Kind::Weld(state) = &mut d.kind else { return };
    // what the parts cannot build, as the preview found it
    let found: Vec<String> = state.why.iter().map(|why| said::told(why, solidcraft_ui_text::locale())).chain(notes(state)).collect();
    let unread = crate::weld_panel::symbol::by_hand_read(&state.panel).is_err();
    let requested = crate::weld_panel::symbol_window(ctx, &mut state.panel, &found);
    // OK's refusal of a box goes once the box can be read: emptied, it changes nothing that is sent
    if unread && crate::weld_panel::symbol::by_hand_read(&state.panel).is_ok() {
        d.error = None;
    }
    if requested != crate::weld_panel::WeldPanelEvent::None {
        event(app, d, requested);
    }
}

/// The notices the weld panel words of weld `id`, as its beads were last built (the session's
/// `weld_notices`, #24180 W19): none when it is not built.
/// With where its symbol says something else than the weld, by what is set on the symbol alone.
pub(crate) fn built_notices(app: &SolveApp, id: Option<u64>) -> Vec<WeldNotice> {
    let unknown = id.and_then(|id| app.session.weld_standard_unknown(id)).map(|name| {
        let text = tr!(app, "ui.weld.notice.standard_unknown", name = &name);
        WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.standard_unknown", text: Some(text), action: None }
    });
    let symbol = id.and_then(|id| app.session.weld_symbol_told(id)).map(|what| {
        let text = tr!(app, "ui.weld.notice.symbol_only", what = &what);
        WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.symbol_only", text: Some(text), action: None }
    });
    let standard = id.map_or_else(Vec::new, |id| app.session.weld_standard_told(id)).into_iter().map(|what| {
        let text = tr!(app, "ui.weld.notice.standard", what = &what);
        WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.standard", text: Some(text), action: None }
    });
    let symbol = symbol.into_iter().chain(standard);
    builder_notices(app, id).into_iter().chain(unknown).chain(symbol).chain(level_notice(app, id)).chain(length_notices(app, id)).collect()
}

/// The text of a fillet angle outside its band (the window's `angle_outside_standard`): under the band, one more sentence says how
/// the two editions of EN 1993-1-8 differ (W230). At the band's edges and over it, the sentence is not added.
fn angle_outside_text(app: &SolveApp, degrees: f64, least: f64, most: f64, source: &str) -> String {
    let under = degrees < least;
    let [degrees, least, most] = [degrees, least, most].map(|v| format!("{v:.0}"));
    let text = tr!(app, "ui.weld.notice.angle_outside_standard", degrees = &degrees, least = &least, most = &most, source = source);
    if under { format!("{text} {}", tr!(app, "ui.weld.notice.angle_under_editions")) } else { text }
}

/// What the weld check says of the lengths weld `id` is laid in: gaps too wide, lengths too short (T253), none at an end (T332).
fn length_notices(app: &SolveApp, id: Option<u64>) -> Vec<WeldNotice> {
    let told = id.map_or_else(Vec::new, |id| app.session.weld_lengths_told(id));
    let size = |mm: f64| crate::length_input::default(&app.session.doc, &format!("{mm:.2}"));
    let worded = told.into_iter().filter_map(|row| {
        let (value, limit, source) = (size(row.value?), size(row.limit?), row.source?);
        let (message, text) = match row.rule {
            "intermittent_ends" => ("ui.weld.notice.lengths_ends", tr!(app, "ui.weld.notice.lengths_ends", gap = &value, source = source)),
            "member_ends" => {
                ("ui.weld.notice.lengths_member", tr!(app, "ui.weld.notice.lengths_member", length = &value, limit = &limit, source = source))
            }
            "intermittent_gap" => {
                ("ui.weld.notice.lengths_gap", tr!(app, "ui.weld.notice.lengths_gap", gap = &value, limit = &limit, source = source))
            }
            "fillet_length" => {
                ("ui.weld.notice.lengths_short", tr!(app, "ui.weld.notice.lengths_short", length = &value, limit = &limit, source = source))
            }
            _ => return None,
        };
        Some(WeldNotice { kind: NoticeKind::Warn, message, text: Some(text), action: None })
    });
    worded.collect()
}

/// That weld `id`'s quality level is lower than the design's execution class asks for (W69).
fn level_notice(app: &SolveApp, id: Option<u64>) -> Option<WeldNotice> {
    let doc = &app.session.doc;
    let weld = doc.welds.iter().find(|w| Some(w.id) == id)?;
    let below = solidcraft_feature_weld::weld_grade::below_class(&weld.settings, doc.weld_execution_class?)?;
    let source = "BS EN 1090-2:2008+A1:2011 7.6";
    let text = tr!(app, "ui.weld.notice.level_below_class", has = below.has, asked = below.asked, class = below.class, source = source);
    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.level_below_class", text: Some(text), action: None })
}

/// [`built_notices`], the builder's own alone.
fn builder_notices(app: &SolveApp, id: Option<u64>) -> Vec<WeldNotice> {
    let Some(notices) = id.and_then(|id| app.session.weld_notices(id)) else {
        return Vec::new();
    };
    notices
        .iter()
        .filter_map(|n| n.told())
        .filter_map(|told| {
            let value = |name: &str| told.values.iter().find(|(n, _)| *n == name).map(|&(_, v)| v);
            match told.code {
                "stops_at_gap" => {
                    let (stretches, length) = (value("stretches")?, value("length")?);
                    let (stretches, length) = (format!("{stretches:.0}"), format!("{length:.1}"));
                    let text = tr!(app, "ui.weld.notice.stops_at_gap", stretches = &stretches, length = &length);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.stops_at_gap", text: Some(text), action: None })
                }
                "stops_past_fillet_angle" => {
                    let source = told.words.iter().find(|(n, _)| *n == "source").map(|(_, w)| w.as_str())?;
                    let degrees = format!("{:.0}", value("degrees")?);
                    let text = tr!(app, "ui.weld.notice.stops_past_fillet_angle", degrees = &degrees, source = source);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.stops_past_fillet_angle", text: Some(text), action: None })
                }
                "stops_where_leg_leaves_face" => {
                    let degrees = format!("{:.0}", value("degrees")?);
                    let text = tr!(app, "ui.weld.notice.stops_where_leg_leaves_face", degrees = &degrees);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.stops_where_leg_leaves_face", text: Some(text), action: None })
                }
                "hole_under_toe" => {
                    let part = told.words.iter().find(|(n, _)| *n == "part").map(|(_, w)| w.as_str())?;
                    let text = tr!(app, "ui.weld.notice.hole_under_toe", part = part);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.hole_under_toe", text: Some(text), action: None })
                }
                "clash" => {
                    let part = told.words.iter().find(|(n, _)| *n == "part").map(|(_, w)| w.as_str())?;
                    let text = tr!(app, "ui.weld.notice.clash_part", part = part);
                    Some(WeldNotice { kind: NoticeKind::Clash, message: "ui.weld.notice.clash_part", text: Some(text), action: None })
                }
                code @ ("row_end_gap" | "row_inset" | "row_spacing") => {
                    let source = told.words.iter().find(|(n, _)| *n == "source").map(|(_, w)| w.as_str())?;
                    let (value, passes) = (format!("{:.1}", value("value")?), format!("{:.1}", value("passes")?));
                    let (message, text) = match code {
                        "row_end_gap" => {
                            ("ui.weld.notice.row_end_gap", tr!(app, "ui.weld.notice.row_end_gap", value = &value, passes = &passes, source = source))
                        }
                        "row_inset" => {
                            ("ui.weld.notice.row_inset", tr!(app, "ui.weld.notice.row_inset", value = &value, passes = &passes, source = source))
                        }
                        _ => {
                            ("ui.weld.notice.row_spacing", tr!(app, "ui.weld.notice.row_spacing", value = &value, passes = &passes, source = source))
                        }
                    };
                    Some(WeldNotice { kind: NoticeKind::Warn, message, text: Some(text), action: None })
                }
                "joints_lost" => {
                    let why = told.words.iter().find(|(n, _)| *n == "why").map(|(_, w)| w.as_str())?;
                    let count = format!("{:.0}", value("count")?);
                    let text = if count == "1" {
                        tr!(app, "ui.weld.notice.joints_lost_one", why = why)
                    } else {
                        tr!(app, "ui.weld.notice.joints_lost", count = &count, why = why)
                    };
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.joints_lost", text: Some(text), action: None })
                }
                "click_cut_off" => {
                    let count = format!("{:.0}", value("count")?);
                    let text = tr!(app, "ui.weld.notice.click_cut_off", count = &count);
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.click_cut_off", text: Some(text), action: None })
                }
                "concavity_past_standard" => {
                    let source = told.words.iter().find(|(n, _)| *n == "source").map(|(_, w)| w.as_str())?;
                    let (throat, size) = (format!("{:.1}", value("throat")?), format!("{:.1}", value("size")?));
                    let text = tr!(app, "ui.weld.notice.concavity_past_standard", throat = &throat, size = &size, source = source);
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.concavity_past_standard", text: Some(text), action: None })
                }
                "stack_differs" => {
                    let word = |name: &str| told.words.iter().find(|(n, _)| *n == name).map(|(_, w)| w.as_str());
                    let (sheets, first) = (word("sheets")?, word("first")?);
                    let number = |name: &str| value(name).map(|v| format!("{v:.0}"));
                    let (spot, count) = (number("spot")?, number("count")?);
                    let (first_spot, first_count) = (number("first_spot")?, number("first_count")?);
                    let text = tr!(
                        app,
                        "ui.weld.notice.stack_differs",
                        spot = &spot,
                        sheets = sheets,
                        count = &count,
                        first_spot = &first_spot,
                        first = first,
                        first_count = &first_count
                    );
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.stack_differs", text: Some(text), action: None })
                }
                "angle_outside_standard" => {
                    let source = told.words.iter().find(|(n, _)| *n == "source").map(|(_, w)| w.as_str())?;
                    let text = angle_outside_text(app, value("degrees")?, value("least")?, value("most")?, source);
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.angle_outside_standard", text: Some(text), action: None })
                }
                "angle_outside_preparation" => {
                    let source = told.words.iter().find(|(n, _)| *n == "source").map(|(_, w)| w.as_str())?;
                    let [degrees, least, most] = [value("degrees")?, value("least")?, value("most")?].map(|v| format!("{v:.0}"));
                    let text =
                        tr!(app, "ui.weld.notice.angle_outside_preparation", degrees = &degrees, least = &least, most = &most, source = source);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.angle_outside_preparation", text: Some(text), action: None })
                }
                "row_past_joint" => {
                    let [built, saved] = [value("built")?, value("saved")?].map(|v| format!("{v:.0}"));
                    let length = format!("{:.1}", value("length")?);
                    let joint = format!("{:.0}", value("joint")?);
                    let text = tr!(app, "ui.weld.notice.row_past_joint", built = &built, saved = &saved, joint = &joint, length = &length);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.row_past_joint", text: Some(text), action: None })
                }
                "limit_lost" => {
                    let why = told.words.iter().find(|(n, _)| *n == "why").map(|(_, w)| w.as_str())?;
                    let text = tr!(app, "ui.weld.notice.limit_lost", why = why);
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.limit_lost", text: Some(text), action: None })
                }
                "limits_not_laid" => {
                    let text = tr!(app, "ui.weld.notice.limits_not_laid").to_owned();
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.limits_not_laid", text: Some(text), action: None })
                }
                "extent_past_end" => {
                    let length = format!("{:.1}", value("length")?);
                    let text = tr!(app, "ui.weld.notice.extent_past_end", length = &length);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.extent_past_end", text: Some(text), action: None })
                }
                "around_ends_flush" => {
                    let text = tr!(app, "ui.weld.notice.around_ends_flush").to_owned();
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.around_ends_flush", text: Some(text), action: None })
                }
                "around_sides_flush" => {
                    let sides = format!("{:.0}", value("sides")?);
                    let text = tr!(app, "ui.weld.notice.around_sides_flush", sides = &sides);
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.around_sides_flush", text: Some(text), action: None })
                }
                "around_not_built" => {
                    let why = told.words.iter().find(|(n, _)| *n == "why").map(|(_, w)| w.as_str())?;
                    let text = tr!(app, "ui.weld.notice.around_not_built", why = why);
                    Some(WeldNotice { kind: NoticeKind::Warn, message: "ui.weld.notice.around_not_built", text: Some(text), action: None })
                }
                "convex_built_flat" => {
                    let text = tr!(app, "ui.weld.notice.convex_built_flat").to_owned();
                    Some(WeldNotice { kind: NoticeKind::Info, message: "ui.weld.notice.convex_built_flat", text: Some(text), action: None })
                }
                _ => None,
            }
        })
        // their lengths in the design's unit (item 18)
        .map(|n| WeldNotice { text: n.text.map(|t| whole_mm(&app.session.weld_text(&t))), ..n })
        .collect()
}

pub(crate) fn applied_again(app: &SolveApp, state: &mut WeldDialog) {
    // the next weld is a new one: nothing the edited one was saved with goes along unseen
    if state.editing.is_some() {
        if !state.panel.floating {
            state.panel.root_gap.clear();
        }
        state.panel.add_fillet &= state.panel.takes_fillet.is_some();
    }
    (state.editing, state.saved, state.start) = (None, None, None);
    state.panel.groove_depths = [None; 2];
    state.panel.spot_row = None;
    // the next bead is a weld of its own: it replaces none and takes none in
    (state.editing, state.start, state.fuse, state.offered) = (None, None, None, Value::Null);
    state.fused.clear();
    state.panel.picks = Picks::default();
    state.panel.notices.clear();
    // (set on the symbol of the weld just made)
    state.panel.clear_by_hand();
    state.panel.built = std::sync::Arc::from([]);
    state.panel.layers_matter = false;
    state.panel.number = next_number(app);
}

#[test]
fn weld_editor_closure_retires_background_work() {
    let jobs = Jobs::default();
    let copy = jobs.clone();
    let task = jobs.editor.0.next_task();
    drop(jobs);
    assert!(task.current());
    drop(copy);
    assert!(!task.current());
}

#[cfg(test)]
#[path = "dialogs_weld_tests.rs"]
pub(crate) mod tests;
