//! Weld symbols on the model (RFC 0025 §4.6, S1W): each weld's symbol drawn in the model view at
//! its joint, from the weld's own record. Nothing here is saved: the symbol is the weld record's
//! (`WeldRecord.symbol`, else what its settings give), where it stands is
//! [`solidcraft_engine::doc::weld_symbol_place::weld_tie`] with the place the user chose
//! (`WeldRecord.symbol_place`, `weld.symbol.place`), and the drawing is the weld panel's own
//! (`symbol_drawing::Weld::draw`, painted by [`crate::weld_symbol_paint`]).
//!
//! - The arrow touches the joint where a bead lies (at its middle or the bead nearest it, W555, or where
//!   `along` puts it); the leader runs from the
//!   symbol's elbow, which sits where the saved offset puts it, else up and to the right of the
//!   arrow.
//! - The symbol faces the screen and keeps its size at any zoom, as notes and frames do.
//! - One at its default place that would lie over another weld's symbol moves up or down clear of
//!   it, once the view stands still (W532): while it moves, each keeps its place by its arrow. One
//!   at a place the user chose never moves.
//! - A click on a symbol selects its weld (as its Welds row does), a double-click opens it in the
//!   Weld panel (W17).
//! - Dragging a symbol moves its elbow (`weld.symbol.place {offset}`), on the plane of the joint's
//!   frame that faces the screen most, so the place saved stays in the joint's frame and the symbol
//!   moves and turns with the parts; one undo step for the whole drag (#28067).
//! - Dragging the leader's arrowhead slides it along the joint (`weld.symbol.place {along}`), its
//!   ends the run's ends (#28080); where the joint turns, along all of it (W625).
//! - The Annotations folder's Weld Symbols kind (its menu, and the group's eye) shows or hides
//!   them all, and each weld's row has its own eye (W18, the design's
//!   `visibility.hidden_weld_symbols`); they stay out of the way while a sketch is edited.

use cad_geom::det::DetMath;
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use cad_values::Vec3;
use egui::{FontFamily, FontId, Pos2, Shape, Stroke, vec2};
use solidcraft_engine::doc::weld::{WeldRecord, WeldSettings};
use solidcraft_engine::doc::weld_build::{SymbolCourse, WeldNotice};
use solidcraft_engine::doc::weld_path::float_tie;
use solidcraft_engine::doc::weld_symbol_place::{Font, Look, Resolved, Tie, spot_ties, weld_course, weld_tie};
use solidcraft_engine::doc::{Document, ModelBody, ModelState};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::Body;
use solidcraft_feature_weld::symbol_drawing as weld;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// The type filter's kind for weld symbols, beside dimensions, frames, datums and notes.
pub(crate) const WELDS: &str = "welds";

/// The symbol is laid out in screen points, as the weld panel's is: its lettering is the body font,
/// one paper unit a point, so the text is shaped at the size it is shown.
const PIXELS_PER_UNIT: f32 = 1.0;

/// Where the elbow sits from the arrow by default, screen points: right, then up.
const ELBOW_OUT: f32 = 36.0;
const ELBOW_UP: f32 = 28.0;

/// The gap left between two welds' symbols, screen points (as between the measured distances' labels).
const CLEAR: f32 = 4.0;
/// How many places are tried each way for a symbol to be clear of the others: five symbols at one
/// place are told apart. With more (a design zoomed far out) it stays where it is.
const CLEAR_TRIES: usize = 3;

/// How far one view's symbols were moved clear of each other when it last stood still.
#[derive(Default)]
pub(crate) struct Aside {
    rest: crate::viewport::CameraRest,
    /// Screen points down (below 0: up), by weld id and which of its symbols; none for one not
    /// moved. None: nothing drawn in this view yet, so its first frame does not wait.
    moved: Option<BTreeMap<(u64, usize), f32>>,
}

/// A lit symbol's glow (selected, dragged or open in the panel): its leader and its lines this
/// many times as wide, in the selection blue at this opacity, under the ink.
const GLOW_WIDTH: f64 = 3.5;
const GLOW_OPACITY: f32 = 0.275;

/// One weld as the view draws its symbol.
#[derive(Clone)]
pub(crate) struct Shown {
    pub(crate) id: u64,
    /// W<number>, or the weld's label.
    pub(crate) name: String,
    /// As it is built and as its convention and the design's unit write it ([`weld::Weld::shown`]).
    symbol: weld::Weld,
    /// The sign of what lies in its root (W878).
    root: Option<weld::RootSign>,
    /// Its tail's items, for a look that puts them below one another (W550).
    tail: Vec<String>,
    convention: weld::Convention,
    /// Its backing run is welded after the groove (W51: AWS draws a line for each).
    back_run_after: bool,
    /// Where it stands now; None: its joint is no longer found between its parts.
    place: Option<Stand>,
    /// The weld's type, or its weld-on part (`ui.weld.type.<this>` names it).
    weld_type: String,
    /// How its face is finished after welding, by its saved name.
    finishing: Option<String>,
    /// Its weld is suppressed (W87): listed, not drawn.
    pub(crate) suppressed: bool,
    /// A spot weld's spots, each where its own symbol stands (empty for another type).
    spots: Vec<Stand>,
    /// The runs of a weld of several sizes, each with its own symbol and that one's tail (empty for a weld of one).
    runs: Vec<(Stand, weld::Weld, Vec<String>)>,
    /// The offset saved on the weld, in its joint's frame; None: the default place.
    offset: Option<[f64; 3]>,
    /// Its own look (W79); what it leaves unset comes from the design's.
    look: Look,
    /// The weld whose symbol its arrow starts from (`Placement::with`).
    with: Option<u64>,
}

impl Shown {
    /// Whether its arrow starts from `host`'s symbol (W51): asked for, and still the same symbol as both are built now
    /// (ISO 2553:2019 4.6.2: identical welds only).
    fn joins(&self, host: &Self) -> bool {
        self.with == Some(host.id)
            && self.id != host.id
            && host.with.is_none_or(|with| with == host.id)
            && self.runs.is_empty()
            && host.runs.is_empty()
            && self.symbol == host.symbol
            && self.root == host.root
            && self.tail == host.tail
            && self.convention == host.convention
            && self.look == host.look
    }
}

/// One place a symbol stands: its arrow and elbow, and the joint they are tied to.
#[derive(Clone, Copy)]
struct Stand {
    at: Resolved,
    tie: Tie,
}

thread_local! {
    /// The welds as last worked out, keyed by the design and the model they were worked out on
    /// (held weakly so that no other takes their place in memory), and by the beads told of then and whether parts were
    /// being dragged.
    static WORKED: RefCell<Option<(Weak<Document>, Weak<ModelState>, (u64, bool), Arc<Vec<Shown>>)>> = const { RefCell::new(None) };
    /// What the plug welds' holes make of their symbols, as last read.
    static HOLES: RefCell<Holes> = const { RefCell::new((Vec::new(), BTreeMap::new())) };
    /// How many times a plug weld's hole was read from the parts, for tests.
    #[cfg(test)]
    static HOLE_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The corners of each weld whose sign needs them as last read, by weld id.
    static CORNERS: RefCell<BTreeMap<u64, Corners>> = const { RefCell::new(BTreeMap::new()) };
    /// Each weld's picks where its parts have them, as last read, by weld id.
    static FOLLOWED: RefCell<BTreeMap<u64, Followed>> = const { RefCell::new(BTreeMap::new()) };
    /// Each weld's tie as last found, by weld id, with what it was found from.
    static TIES: RefCell<BTreeMap<u64, Tied>> = const { RefCell::new(BTreeMap::new()) };
    /// The course of each weld whose arrow was slid or pressed as last read, by weld id.
    static COURSES: RefCell<BTreeMap<u64, Coursed>> = const { RefCell::new(BTreeMap::new()) };
    /// How many times the kernel was asked for a tie, for tests.
    #[cfg(test)]
    static TIE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Where each symbol was drawn last (screen), what a press picks.
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
    /// `DRAWN` of the other views ([`crate::per_view`]).
    static DRAWN_KEPT: RefCell<crate::per_view::Kept<Drawn>> = const { RefCell::new(crate::per_view::Kept::new()) };
}

/// One symbol as it was drawn last (screen).
#[derive(Clone, Copy)]
struct Drawn {
    id: u64,
    /// The symbol's own ink, what a press picks (nothing for a further arrow of one symbol).
    ink: egui::Rect,
    elbow: Pos2,
    /// Where the leader's arrowhead touches the joint.
    arrow: Pos2,
    /// Where the leader bends, if it does (read only by the tests, through `drawn_bend`).
    #[cfg_attr(not(test), allow(dead_code))]
    bend: Option<Pos2>,
    stand: Stand,
    offset: Option<[f64; 3]>,
    /// Whether it was drawn with its glow (read only by the tests, through `drawn_glow`).
    #[cfg_attr(not(test), allow(dead_code))]
    glow: bool,
}

/// A weld's settings with its picks where its parts have them, after the settings as saved and the parts both name
/// (held as [`Tied`]'s are).
type Followed = (WeldSettings, Vec<(String, Body)>, WeldSettings);

/// Whether parts are moved frame by frame now, by a drag or a study played.
fn dragged(app: &SolveApp) -> bool {
    crate::occurrence_drag::active(app)
        || crate::occurrence_rotate::active(app)
        || crate::joint_drag::active(app)
        || crate::joint_handles::active(app)
        || crate::viewport::joint_motions::playing_preview(app)
}

/// The model the welds lie on, as their beads are built: its parts where their components have them, or where a drag
/// whose frames are only shown began. (An exploded view shows no weld: its parts are read as the design has them.)
fn model_now(app: &SolveApp) -> Arc<ModelState> {
    let s = &app.session;
    if s.doc.welds.is_empty() || s.shown_apart() {
        return s.model.state();
    }
    let world = crate::viewport::joint_motions::began_world(app).or_else(|| s.world_state().ok());
    world.unwrap_or_else(|| s.model.state())
}

/// The design's welds with a symbol, each with its picks where its parts have them on `state`, found by their names as
/// its beads are (W661). A pick is saved with the place clicked, where the part stood then: read there, the symbol of a
/// weld tied to that place stayed behind when the part moved. Read again only when the weld or a part of it changed.
fn welds_now(app: &SolveApp, state: &ModelState) -> Vec<WeldRecord> {
    use solidcraft_engine::doc::weld_follow::{on_sketches, picks_to_edit, weld_workers};
    // (its points at a sketch's points first, where the sketch has them: W89)
    fn on_sketch<'a>(record: &'a WeldRecord, state: &ModelState) -> Cow<'a, WeldRecord> {
        match on_sketches(&record.settings, state) {
            Cow::Borrowed(_) => Cow::Borrowed(record),
            Cow::Owned(settings) => Cow::Owned(WeldRecord { settings, ..record.clone() }),
        }
    }
    let welds: Vec<Cow<'_, WeldRecord>> = app.session.doc.welds.iter().filter(|r| !r.symbol_deleted).map(|r| on_sketch(r, state)).collect();
    let by_name = state.bodies_by_name();
    let on = |saved: &WeldSettings, now: &WeldSettings| -> Vec<&ModelBody> {
        // (cut in two since, a part's picks lie on the piece named anew as well)
        let picks = || [saved, now].into_iter().flat_map(|s| s.picks.values().flatten());
        // (and the parts a fixed point or a corner goes with, and the one an edge or face is welded to: W728)
        let with = picks().filter_map(|p| p.from_edges.as_ref()).chain([saved, now].into_iter().flat_map(|s| &s.corners_from));
        let with = with.flat_map(|from| [from.part.as_deref(), from.beside.as_deref()]).flatten();
        let named: BTreeSet<&str> = picks().filter_map(|p| p.body.as_deref()).chain(with).collect();
        named.into_iter().filter_map(|name| by_name.get(name).copied()).collect()
    };
    let mut kept = FOLLOWED.take();
    kept.retain(|id, (saved, held, now)| {
        let parts = on(saved, now);
        welds.iter().any(|r| r.id == *id && r.settings == *saved)
            && held.len() == parts.len()
            && held.iter().zip(&parts).all(|((name, body), b)| *name == b.name && body.solid_id() == b.body.solid_id())
    });
    let missing: Vec<&WeldRecord> = welds.iter().map(|r| &**r).filter(|r| !kept.contains_key(&r.id)).collect();
    let bodies: Vec<&ModelBody> = state.bodies.iter().collect();
    let found = solidcraft_engine::kernel::map_on_threads(&missing, weld_workers(), |r| picks_to_edit(&r.settings, &bodies).0);
    for (record, now) in missing.iter().zip(found) {
        let now = now.unwrap_or_else(|| record.settings.clone());
        let held = on(&record.settings, &now).into_iter().map(|b| (b.name.clone(), b.body.clone())).collect();
        kept.insert(record.id, (record.settings.clone(), held, now));
    }
    let placed = |record: &Cow<'_, WeldRecord>| {
        let mut record = WeldRecord::clone(record);
        if let Some((_, _, now)) = kept.get(&record.id) {
            record.settings = now.clone();
        }
        record
    };
    let placed = welds.iter().map(placed).collect();
    FOLLOWED.set(kept);
    placed
}

/// A weld's tie and what it was found from: its settings and its parts by name. The parts are held
/// so that their `solid_id`s (addresses) stay theirs.
struct Tied {
    settings: WeldSettings,
    parts: Vec<(String, Body)>,
    tie: Option<Tie>,
}

/// The tie kept for `record`, where its settings and the parts it reads are as they were found.
fn kept_tie(record: &WeldRecord, parts: &[(&str, &Body)]) -> Option<Option<Tie>> {
    let same = |t: &Tied| {
        t.settings == record.settings
            && t.parts.len() == parts.len()
            && t.parts.iter().zip(parts).all(|((name, body), (n, b))| name == n && body.solid_id() == b.solid_id())
    };
    TIES.with(|c| c.borrow().get(&record.id).filter(|t| same(t)).map(|t| t.tie))
}

/// The parts weld `record`'s tie is found from, of `all` the model's: the ones its picks name, so a
/// change to any other leaves it; where they name fewer than two, every part: a groove picked on one
/// plate finds the plate beside it among them (its broken arrow line).
fn tie_parts<'a>(record: &WeldRecord, all: &[(&'a str, &'a Body)]) -> Vec<(&'a str, &'a Body)> {
    let named: BTreeSet<&str> = record.settings.picks.values().flatten().filter_map(|pick| pick.body.as_deref()).collect();
    all.iter().filter(|(n, _)| named.len() < 2 || named.contains(n)).copied().collect()
}

/// Find the ties of `welds` that are not kept, several at a time: a design just opened has all
/// of them to find, on the window thread. (One alone, and one the kernel fails on, is [`tie_of`]'s.)
fn find_ties(welds: &[WeldRecord], all: &[(&str, &Body)]) {
    let drawn = |r: &&WeldRecord| !r.symbol_deleted && (r.symbol.is_some() || r.settings.symbol().is_ok());
    let missing: Vec<_> = welds.iter().filter(drawn).map(|r| (r, tie_parts(r, all))).filter(|(r, parts)| kept_tie(r, parts).is_none()).collect();
    if missing.len() < 2 {
        return;
    }
    let workers = solidcraft_engine::doc::weld_follow::weld_workers();
    let found = solidcraft_engine::kernel::map_on_threads(&missing, workers, |(r, parts)| weld_tie(&r.settings, parts));
    for ((record, parts), tie) in missing.iter().zip(found) {
        if let Some(Ok(tie)) = tie {
            #[cfg(test)]
            TIE_CALLS.with(|c| c.set(c.get() + 1));
            keep_tie(record, parts, tie);
        }
    }
}

/// Keep `tie`, found for `record` between `parts`.
fn keep_tie(record: &WeldRecord, parts: &[(&str, &Body)], tie: Option<Tie>) {
    let parts = parts.iter().map(|(n, b)| ((*n).to_owned(), (*b).clone())).collect();
    TIES.with(|c| c.borrow_mut().insert(record.id, Tied { settings: record.settings.clone(), parts, tie }));
}

/// Where `record`'s joint is now between `parts`. Found again only when its settings or the parts
/// it reads changed: each look copies a whole part in the kernel. A failure of the kernel is not
/// kept: the next pass asks again.
fn tie_of(record: &WeldRecord, parts: &[(&str, &Body)]) -> Option<Tie> {
    if let Some(tie) = kept_tie(record, parts) {
        return tie;
    }
    #[cfg(test)]
    TIE_CALLS.with(|c| c.set(c.get() + 1));
    let Ok(tie) = weld_tie(&record.settings, parts) else { return None };
    keep_tie(record, parts, tie);
    tie
}

/// The course a weld's arrow slides along where its joint turns, after the settings and the parts it was read from
/// (held as [`Tied`]'s are).
type Coursed = (WeldSettings, Vec<(String, Body)>, Option<Arc<SymbolCourse>>);

/// The course kept for `record`, where its settings and the parts it reads are as it was read from.
fn kept_course(record: &WeldRecord, parts: &[(&str, &Body)]) -> Option<Option<Arc<SymbolCourse>>> {
    let same = |(settings, held, _): &Coursed| {
        *settings == record.settings
            && held.len() == parts.len()
            && held.iter().zip(parts).all(|((name, body), (n, b))| name == n && body.solid_id() == b.solid_id())
    };
    COURSES.with(|c| c.borrow().get(&record.id).filter(|c| same(c)).map(|c| c.2.clone()))
}

/// Keep `course`, read for `record` between `parts`.
fn keep_course(record: &WeldRecord, parts: &[(&str, &Body)], course: Option<Arc<SymbolCourse>>) {
    let held = parts.iter().map(|(n, b)| ((*n).to_owned(), (*b).clone())).collect();
    COURSES.with(|c| c.borrow_mut().insert(record.id, (record.settings.clone(), held, course)));
}

/// Read the courses of the welds whose arrow the user slid that are not kept, several at a time, as [`find_ties`] does.
fn find_courses(welds: &[WeldRecord], all: &[(&str, &Body)]) {
    let slid = |r: &&WeldRecord| r.symbol_place.is_some_and(|place| place.along.is_some());
    let missing: Vec<_> = welds.iter().filter(slid).map(|r| (r, tie_parts(r, all))).filter(|(r, parts)| kept_course(r, parts).is_none()).collect();
    if missing.len() < 2 {
        return;
    }
    let workers = solidcraft_engine::doc::weld_follow::weld_workers();
    let found = solidcraft_engine::kernel::map_on_threads(&missing, workers, |(r, parts)| weld_course(&r.settings, parts));
    for ((record, parts), course) in missing.iter().zip(found) {
        if let Some(course) = course {
            keep_course(record, parts, course.map(Arc::new));
        }
    }
}

/// The course the arrow of `record`'s symbol slides along where its joint turns (W625). Asked for only when the user
/// has slid that arrow or presses it, and read again only when the settings or the parts it reads changed.
fn course_of(record: &WeldRecord, all: &[(&str, &Body)]) -> Option<Arc<SymbolCourse>> {
    let parts = tie_parts(record, all);
    if let Some(course) = kept_course(record, &parts) {
        return course;
    }
    let course = weld_course(&record.settings, &parts).map(Arc::new);
    keep_course(record, &parts, course.clone());
    course
}

/// What a plug weld's hole makes of its symbol, in a design whose length unit is so many mm: the hole's size
/// ([`weld::Weld::with_hole`]), or no plug's sign where the weld only fills it shut ([`weld::Weld::as_hole_shut`]).
type HoleSign = std::rc::Rc<dyn Fn(weld::Weld, f64) -> weld::Weld>;

/// The parts every plug weld's hole was read from (held as [`Tied`]'s are), and by weld id the settings it was
/// read for and what was read.
type Holes = (Vec<(String, Body)>, BTreeMap<u64, (WeldSettings, HoleSign)>);

/// How many times its throat a fillet's legs are on the arrow side and on the other, after the settings and
/// the parts it was read from (held as [`Tied`]'s are).
type Corners = (WeldSettings, Vec<(String, Body)>, [Option<f64>; 2]);

/// The corners `record`'s fillets lie in, for a sign that gives a throat as a leg (W479). Read again only
/// when the settings or the parts it reads changed, as its tie is.
fn corners_of(record: &WeldRecord, all: &[(&str, &Body)]) -> [Option<f64>; 2] {
    let parts = tie_parts(record, all);
    let same = |(settings, held, _): &Corners| {
        *settings == record.settings
            && held.len() == parts.len()
            && held.iter().zip(&parts).all(|((name, body), (n, b))| name == n && body.solid_id() == b.solid_id())
    };
    if let Some(read) = CORNERS.with(|c| c.borrow().get(&record.id).filter(|c| same(c)).map(|c| c.2)) {
        return read;
    }
    let read = solidcraft_engine::doc::weld_build::fillet_legs_per_throat(&record.settings, &parts);
    let held = parts.iter().map(|(n, b)| ((*n).to_owned(), (*b).clone())).collect();
    CORNERS.with(|c| c.borrow_mut().insert(record.id, (record.settings.clone(), held, read)));
    read
}

/// What the hole of each plug weld of `welds` makes of its symbol, by weld id. Every part of the model `all` counts,
/// as one moved in under the hole makes it a plug again (W135), but not beads made bodies, which fill the hole.
/// Read again only when a part or the weld's settings changed (W628): the kernel is asked for every hole of the
/// plate, which all its plugs share.
fn read_holes(app: &SolveApp, welds: &[WeldRecord], all: &[(&str, &Body)]) -> BTreeMap<u64, HoleSign> {
    use solidcraft_engine::doc::weld_build::{asked_once, plug_parts};
    let (mut held, mut kept) = HOLES.take();
    let plugs: Vec<&WeldRecord> = welds.iter().filter(|r| r.settings.weld_type == "plug").collect();
    if plugs.is_empty() {
        return BTreeMap::new();
    }
    let beads: BTreeSet<&str> = all.iter().map(|(n, _)| *n).filter(|n| app.session.weld_copied_in(n).is_some()).collect();
    let parts: Vec<(&str, &Body)> = all.iter().copied().filter(|(n, _)| !beads.contains(n)).collect();
    let same = held.len() == parts.len() && held.iter().zip(&parts).all(|((name, body), (n, b))| name == n && body.solid_id() == b.solid_id());
    // (while parts are dragged what was read stays, a frame of it changes them: read again once they are let go)
    if !same && (kept.is_empty() || !dragged(app)) {
        held = parts.iter().map(|(n, b)| ((*n).to_owned(), (*b).clone())).collect();
        kept.clear();
    }
    let (mut signs, mut live) = (BTreeMap::new(), BTreeMap::new());
    asked_once(&parts, || {
        for record in plugs {
            let s = &record.settings;
            let own = plug_parts(s, all, |n| beads.contains(n));
            // (one picked on a bead made a body reads a part that is not among those held: never kept)
            let keeps = own.len() == parts.len();
            let sign = match kept.remove(&record.id) {
                Some((settings, sign)) if keeps && settings == *s => sign,
                _ => asked_once(&own, || hole_sign(s, &own)),
            };
            if keeps {
                live.insert(record.id, (s.clone(), sign.clone()));
            }
            signs.insert(record.id, sign);
        }
    });
    HOLES.set((held, live));
    signs
}

/// What the hole of a plug weld of `settings` makes of its symbol, read from `parts`.
fn hole_sign(settings: &WeldSettings, parts: &[(&str, &Body)]) -> HoleSign {
    use solidcraft_engine::doc::weld_build::{hole_shut, plug_hole};
    #[cfg(test)]
    HOLE_READS.with(|c| c.set(c.get() + 1));
    let (hole, shut) = (plug_hole(settings, parts), hole_shut(settings, parts));
    std::rc::Rc::new(move |symbol: weld::Weld, unit: f64| {
        let symbol = symbol.with_hole(hole, unit);
        if shut { symbol.as_hole_shut() } else { symbol }
    })
}

/// The welds with a symbol, each where it stands with the model now.
pub(crate) fn worked(app: &SolveApp) -> Arc<Vec<Shown>> {
    let doc = &app.session.doc;
    let state = model_now(app);
    let key = (Arc::downgrade(doc), Arc::downgrade(&state), (app.session.weld_beads_told(), dragged(app)));
    if let Some(hit) =
        WORKED.with(|c| c.borrow().as_ref().filter(|(d, s, told, _)| d.ptr_eq(&key.0) && s.ptr_eq(&key.1) && *told == key.2).map(|(.., w)| w.clone()))
    {
        return hit;
    }
    // The parts as they are placed now, every one as the bead build takes them.
    let parts: Vec<(&str, &Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    // (without the welds whose symbol is deleted from the model, which have no row and are not drawn: W87)
    let welds = welds_now(app, &state);
    find_ties(&welds, &parts);
    let holes = read_holes(app, &welds, &parts);
    find_courses(&welds, &parts);
    let unit = {
        use solidcraft_engine::doc::expr::{length_unit_or_mm, unit_info};
        unit_info(length_unit_or_mm(&doc.units)).map_or(1.0, |(_, mm)| mm)
    };
    let shown: Vec<Shown> = welds
        .iter()
        .filter_map(|record| {
            let convention = record.settings.convention().ok()?;
            // what is built, not what was asked (B29-4 to 7): its beads not built yet tell nothing
            let told = app.session.weld_notices(record.id);
            let told = told.as_deref().unwrap_or_default();
            let symbol = record.settings.symbol_in_view(record.symbol.as_ref(), told, || corners_of(record, &parts), unit)?;
            // a seam on a skin over a web is a stake weld: its own symbol, sized at the faying
            // surface as the parts stand now
            let symbol = if solidcraft_engine::doc::weld_build::seam_is_stake(&record.settings, &parts) {
                symbol.as_stake(solidcraft_engine::doc::weld_build::stake_size(&record.settings, &parts), unit)
            } else {
                symbol
            };
            // a plug's hole, as the parts stand now
            let symbol = match holes.get(&record.id) {
                Some(sign) => sign(symbol, unit),
                None => symbol,
            };
            // (what is set on the symbol alone comes last)
            let by_hand = record.settings.by_hand_in_corners(|| corners_of(record, &parts), unit);
            let symbol = by_hand.symbol_set_by_hand(symbol).shown(convention, unit);
            // (none where its standard cannot write it: the weld's notices say why)
            let symbol = by_hand.written(symbol, told, unit).ok()?;
            let placement = record.symbol_place.unwrap_or_default();
            let stand = |tie: Tie| Stand { at: tie.resolve(&placement), tie };
            // a floating weld (T79) is drawn on its sketch path
            let tie = tie_of(record, &tie_parts(record, &parts)).or_else(|| float_tie(&record.settings, &state));
            let course = placement.along.and_then(|_| course_of(record, &parts));
            let on_bead = tie.map(|tie| tie.on_beads(&record.settings, told));
            let place = on_bead.map(|tie| Stand { at: tie.resolve_on(&placement, course.as_deref()), tie });
            // (a spot left out has no symbol, and the weld's one symbol does not stand on it)
            let spots: Vec<Stand> = spot_ties(&record.settings.as_built(told, unit)).into_iter().map(stand).collect();
            let place = if spots.len() < spot_ties(&record.settings).len() { spots.first().copied() } else { place };
            let name = record.label.clone().unwrap_or_else(|| format!("W{}", record.number));
            let look = record.settings.symbol_look.clone().unwrap_or_default();
            let tail = symbol.tail.as_deref().map(|tail| record.settings.tail_items(tail)).unwrap_or_default();
            // (each its own arrow, at its run's middle)
            // shortcut: its joint found again whenever the welds are worked out; upgrade to kept ties when such welds are many
            let mut on_run = placement;
            on_run.along = None;
            let run_sign = |(run, told): &(WeldSettings, Vec<WeldNotice>)| {
                let tie = weld_tie(run, &parts).ok().flatten()?;
                let symbol = run.symbol_in_view(None, told, || corners_of(record, &parts), unit)?;
                let symbol = run.symbol_set_by_hand(symbol).shown(convention, unit);
                let symbol = run.written(symbol, told, unit).ok()?;
                let tail = symbol.tail.as_deref().map(|tail| run.tail_items(tail)).unwrap_or_default();
                Some((Stand { at: tie.resolve(&on_run), tie }, symbol, tail))
            };
            let runs = record.settings.runs_of_sizes(record.symbol.as_ref(), told);
            let runs = runs.iter().map(run_sign).collect::<Option<Vec<_>>>().unwrap_or_default();
            Some(Shown {
                id: record.id,
                name,
                symbol,
                root: record.settings.root_sign(),
                tail,
                convention,
                back_run_after: record.settings.back_run_after,
                place,
                weld_type: record.settings.kind_id().to_owned(),
                finishing: record.settings.finishing.clone(),
                suppressed: record.suppressed,
                spots,
                runs,
                offset: placement.offset,
                look,
                with: placement.with,
            })
        })
        .collect();
    // Only the welds still there with a symbol keep their tie.
    let live: BTreeSet<u64> = shown.iter().map(|w| w.id).collect();
    TIES.with(|c| c.borrow_mut().retain(|id, _| live.contains(id)));
    CORNERS.with(|c| c.borrow_mut().retain(|id, _| live.contains(id)));
    COURSES.with(|c| c.borrow_mut().retain(|id, _| live.contains(id)));
    let shown = Arc::new(shown);
    WORKED.with(|c| *c.borrow_mut() = Some((key.0, key.1, key.2, shown.clone())));
    shown
}

#[cfg(test)]
impl Shown {
    /// Where it stands now.
    pub(crate) fn place(&self) -> Option<Resolved> {
        self.place.map(|stand| stand.at)
    }
}

/// How many times the kernel was asked for a tie so far on this thread.
#[cfg(test)]
pub(crate) fn tie_calls() -> usize {
    TIE_CALLS.with(std::cell::Cell::get)
}

/// How many times a plug weld's hole was read from the parts so far on this thread.
#[cfg(test)]
pub(crate) fn hole_reads() -> usize {
    HOLE_READS.with(std::cell::Cell::get)
}

/// The ids of the welds whose tie is kept.
#[cfg(test)]
pub(crate) fn kept_ties() -> Vec<u64> {
    TIES.with(|c| c.borrow().keys().copied().collect())
}

/// Forgets every tie and lets go of the parts it was found from: the next pass finds them all again.
pub(crate) fn forget_ties() {
    TIES.with(|c| c.borrow_mut().clear());
    COURSES.with(|c| c.borrow_mut().clear());
    FOLLOWED.with(|c| c.borrow_mut().clear());
    HOLES.set(Holes::default());
}

/// Whether the view draws weld symbols: the root's Annotations folder and its Weld Symbols kind are
/// shown.
pub(crate) fn shown(app: &SolveApp) -> bool {
    use crate::model_annotations::{folder_key, kind_key};
    !app.session.folder_hidden(&folder_key(0)) && !app.session.folder_hidden(&kind_key(0, WELDS))
}

/// The sign the row writes for a symbol's elementary shape (W87), where one reads plainly as text.
fn sign(kind: weld::Kind) -> Option<&'static str> {
    use weld::Kind as K;
    Some(match kind {
        K::Fillet => "⊿",
        K::SquareButt => "‖",
        K::SingleVButt => "V",
        K::SingleBevelButt | K::BevelBroadRootButt => "∠",
        K::VBroadRootButt => "Y",
        K::SingleUButt => "U",
        K::SingleJButt => "J",
        K::Plug => "⊓",
        K::Spot | K::ResistanceSpot => "○",
        K::Seam | K::ResistanceSeam => "⊖",
        K::Stake => "▽",
        K::Stud => "⊗",
        K::Edge | K::Surfacing | K::BackingRun | K::BackingStrip | K::MeltThrough | K::FlareVButt | K::FlareBevelButt => return None,
    })
}

/// What weld symbol `w`'s row says after its weld's name (W87): each side's size, its shape's sign
/// and its length (count×length (pitch)) as the symbol writes them, then the tail: "a3 ⊿ 5×10 (30)
/// 135". A sign the font cannot draw (`draws`) is written as the weld type's name. A weld whose runs are of several sizes
/// names each once, "a1.4 ⊿ + a3 ⊿", as its symbols do. A standard that writes a text has it as it is, its leg's sign as
/// the font has one.
pub(crate) fn caption(w: &Shown, draws: impl Fn(&str) -> bool) -> String {
    // the texts the symbol places, at a size only their order is read from
    let symbols: Vec<&weld::Weld> = if w.runs.is_empty() { vec![&w.symbol] } else { w.runs.iter().map(|(_, symbol, _)| symbol).collect() };
    let (mut said, mut tail): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for symbol in symbols {
        if let Ok(text) = symbol.shelf_text(w.convention, format_number) {
            let leg = weld::LEG_SIGN.to_string();
            let text = if draws(&leg) { text } else { text.replace(&leg, "⊿") };
            if !said.contains(&text) {
                said.push(text);
            }
            continue;
        }
        let style = weld::Style { height_mm: 3.5, width_mm: 0.35 };
        let Ok(drawing) = symbol.draw(w.convention, style, format_number, |text, h| text.chars().count() as f64 * h * 0.6) else {
            return w.name.clone();
        };
        let texts = |role: weld::TextRole| drawing.text.iter().filter(move |t| t.role == role).map(|t| t.text.as_str());
        let mut sides: Vec<String> = Vec::new();
        for (side, shape) in [(weld::Side::Arrow, &symbol.arrow_side), (weld::Side::Other, &symbol.other_side)] {
            let Some(shape) = shape else { continue };
            let mut words: Vec<String> = texts(weld::TextRole::Size(side)).map(str::to_owned).collect();
            words.push(match (w.convention.standard().sign)(shape.kind).ok().and_then(sign).filter(|s| draws(s)) {
                Some(s) => s.to_owned(),
                None => crate::i18n::tr_dyn(&format!("ui.weld.type.{}", w.weld_type)),
            });
            if shape.fillet.is_some() {
                words.extend(texts(weld::TextRole::Fillet(side)).map(str::to_owned));
                words.extend(sign(weld::Kind::Fillet).filter(|s| draws(s)).map(str::to_owned));
            }
            words.extend(texts(weld::TextRole::Length(side)).map(str::to_owned));
            sides.push(words.join(" "));
        }
        let sides = sides.join(" ");
        if !sides.is_empty() && !said.contains(&sides) {
            said.push(sides);
        }
        tail = texts(weld::TextRole::Tail).map(str::to_owned).collect();
    }
    let sizes = (!said.is_empty()).then(|| said.join(" + "));
    std::iter::once(w.name.clone()).chain(sizes).chain(tail).collect::<Vec<_>>().join(" ")
}

/// Where weld `id`'s symbol's own ink was drawn last (screen).
#[cfg(test)]
pub(crate) fn drawn_rect(id: u64) -> Option<egui::Rect> {
    DRAWN.with(|d| d.borrow().iter().find(|drawn| drawn.id == id).map(|drawn| drawn.ink))
}

/// Where weld `id`'s leader's arrowhead was drawn last (screen).
#[cfg(test)]
pub(crate) fn drawn_arrow(id: u64) -> Option<Pos2> {
    DRAWN.with(|d| d.borrow().iter().find(|drawn| drawn.id == id).map(|drawn| drawn.arrow))
}

/// Where weld `id`'s leader bent as it was drawn last (screen).
#[cfg(test)]
pub(crate) fn drawn_bend(id: u64) -> Option<Pos2> {
    DRAWN.with(|d| d.borrow().iter().find(|drawn| drawn.id == id).and_then(|drawn| drawn.bend))
}

/// How many symbols were drawn last, however many arrows each has.
#[cfg(test)]
pub(crate) fn drawn_signs() -> usize {
    DRAWN.with(|d| d.borrow().iter().filter(|drawn| drawn.ink.is_positive()).count())
}

/// Where weld `id`'s symbol's elbow was drawn last (screen).
#[cfg(test)]
pub(crate) fn drawn_elbow(id: u64) -> Option<Pos2> {
    DRAWN.with(|d| d.borrow().iter().find(|drawn| drawn.id == id).map(|drawn| drawn.elbow))
}

/// Whether weld `id`'s symbol was drawn last with its glow.
#[cfg(test)]
pub(crate) fn drawn_glow(id: u64) -> bool {
    DRAWN.with(|d| d.borrow().iter().any(|drawn| drawn.id == id && drawn.glow))
}

/// The symbols are those view `to` drew ([`crate::per_view`]).
pub(crate) fn turn_view(from: crate::per_view::View, to: crate::per_view::View) {
    crate::per_view::turn(&DRAWN, &DRAWN_KEPT, from, to);
}

/// The symbol drawn last under `at` (screen), the top one where symbols overlap.
fn symbol_at(at: Pos2) -> Option<Drawn> {
    DRAWN.with(|d| d.borrow().iter().rev().find(|drawn| drawn.ink.expand(3.0).contains(at)).copied())
}

/// The symbol whose leader's arrowhead was drawn last under `at` (screen), within a few points.
fn arrow_at(at: Pos2) -> Option<Drawn> {
    DRAWN.with(|d| d.borrow().iter().rev().find(|drawn| egui::Rect::from_center_size(drawn.arrow, vec2(12.0, 12.0)).contains(at)).copied())
}

/// The symbol that `drawn`, a further arrow of it, starts from; `drawn` itself where it has its own.
fn symbol_of(drawn: Drawn) -> Drawn {
    if drawn.ink.is_positive() {
        return drawn;
    }
    DRAWN.with(|d| d.borrow().iter().find(|sign| sign.ink.is_positive() && sign.elbow == drawn.elbow).copied()).unwrap_or(drawn)
}

/// The weld whose symbol or arrowhead was drawn last under `at` (screen).
pub(crate) fn hit(at: Pos2) -> Option<u64> {
    arrow_at(at).or_else(|| symbol_at(at)).map(|drawn| drawn.id)
}

/// A click in the view with no tool or panel open: on a weld's symbol it selects the weld, as its
/// row in the Welds folder does, and a double-click opens it in the Weld panel (W17). True when the
/// click was on a symbol.
pub(crate) fn click(app: &mut SolveApp, at: Pos2, double: bool) -> bool {
    let Some(id) = hit(at) else { return false };
    if double {
        crate::dialogs_weld::edit(app, id);
    } else {
        crate::browser::select_weld(app, id);
        app.tree.weld_symbol_picked = true;
        let name = app.session.doc.welds.iter().find(|w| w.id == id).map(|w| w.name()).unwrap_or_default();
        app.set_status(format!("{name} selected: drag its symbol to move it, its arrowhead to slide it, double-click to edit it"), false);
    }
    true
}

/// How much the joint's axis `axis` (unit, model) faces the screen: 0 edge-on, 1 face-on.
fn facing(proj: &Proj, axis: [f64; 3]) -> f64 {
    solidcraft_kernel::direction_cosine(proj.cam.back().into(), axis).map_or(0.0, f64::abs)
}

/// Places along a course the pointer is followed by, a segment between each two.
const COURSE_STEPS: u32 = 200;

/// The axes of the joint's `frame` that face the screen most, as a plane's x and y, then the one across it.
fn facing_axes(proj: &Proj, frame: [[f64; 3]; 3]) -> Option<[usize; 3]> {
    let across = (0..3).max_by(|&a, &b| facing(proj, frame[a]).total_cmp(&facing(proj, frame[b])))?;
    Some(match across {
        0 => [1, 2, 0],
        1 => [0, 2, 1],
        _ => [0, 1, 2],
    })
}

/// What a press on a weld symbol's arrowhead at `at` slides along a joint that turns (W625), and where the arrow is
/// now on the drag's plane, which goes through it. None off an arrowhead, and on a straight joint ([`arrow_drag`]).
pub(crate) fn course_drag(app: &SolveApp, proj: &Proj, at: Pos2) -> Option<(crate::dim_view::Dragged, cad_values::Vec2)> {
    let drawn = arrow_at(at)?;
    let state = model_now(app);
    let welds = welds_now(app, &state);
    let record = welds.iter().find(|w| w.id == drawn.id)?;
    let parts: Vec<(&str, &Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let course = course_of(record, &parts)?;
    let frame = drawn.stand.tie.frame();
    let [x, y, _] = facing_axes(proj, frame)?;
    let arrow = Vec3::from(drawn.stand.at.arrow);
    let plane = cad_values::Plane { origin: arrow, x: Vec3::from(frame[x]), y: Vec3::from(frame[y]) };
    let shown = |p: [f64; 3]| {
        let on = crate::dim_view::on_plane(proj, &plane, proj.to_screen(Vec3::from(p))?)?;
        Some(Pos2::new(on.x as f32, on.y as f32))
    };
    let rounds = if course.closes() { -1..=1 } else { 0..=0 };
    let mut places = Vec::new();
    for round in rounds {
        // (a round starts where the one before it ends)
        for step in u32::from(!places.is_empty())..=COURSE_STEPS {
            let t = f64::from(step) / f64::from(COURSE_STEPS);
            places.push((f64::from(round) + t, shown(course.at(t))));
        }
    }
    let pressed = course.nearest(drawn.stand.at.arrow);
    let (id, offset) = (drawn.id, drawn.offset_from_arrow());
    let slid = crate::dim_view::Dragged::WeldArrow { id, plane, length: 1.0, offset, course: Some((pressed, places.into())) };
    Some((slid, plane.to_local(arrow)))
}

impl Drawn {
    /// The symbol's saved offset counted from the arrow, where it is counted from the run's middle.
    fn offset_from_arrow(&self) -> Option<[f64; 3]> {
        let ahead = self.stand.at.ahead;
        self.offset.filter(|_| ahead != 0.0).map(|[along, side, across]| [along - ahead, side, across])
    }
}

/// What a press on a weld symbol's arrowhead at `at` slides: the weld, the plane through the run's
/// start spanned by the run (its x) and whichever of the joint's other two axes faces the screen
/// more, where the arrow is now in it, and the run's length; and the symbol's offset from the arrow where
/// the one saved is from the run's middle, so that the slide starts with the symbol where it stands. None off
/// an arrowhead, and for a weld at a point, whose arrow has nowhere to slide.
pub(crate) fn arrow_drag(proj: &Proj, at: Pos2) -> Option<(u64, cad_values::Plane, cad_values::Vec2, f64, Option<[f64; 3]>)> {
    let drawn = arrow_at(at)?;
    let run = drawn.stand.tie.run;
    let length = solidcraft_feature_weld::symbol_place::length([0, 1, 2].map(|i| run[1][i] - run[0][i]));
    if length.is_nan() || length <= 1e-9 {
        return None;
    }
    let frame = drawn.stand.tie.frame();
    let y = if facing(proj, frame[2]) >= facing(proj, frame[1]) { 1 } else { 2 };
    let plane = cad_values::Plane { origin: Vec3::from(run[0]), x: Vec3::from(frame[0]), y: Vec3::from(frame[y]) };
    Some((drawn.id, plane, plane.to_local(Vec3::from(drawn.stand.at.arrow)), length, drawn.offset_from_arrow()))
}

/// What a press on a weld symbol at `at` (or on the arrowhead of one that cannot slide) moves: the
/// weld, the plane through its elbow spanned by
/// the two axes of the joint's frame that face the screen most, those axes' indices (the plane's
/// x, its y, then the one across it), where the elbow is now in the plane, and its offset along the
/// third axis, which the drag keeps.
pub(crate) fn symbol_drag(proj: &Proj, at: Pos2) -> Option<(u64, cad_values::Plane, [usize; 3], cad_values::Vec2, f64)> {
    // an arrowhead with nowhere to slide (a weld at a point) moves its symbol: the press must
    // never fall through to the part under it, which would move the plate (14 Dec)
    let drawn = symbol_at(at).or_else(|| arrow_at(at).map(symbol_of))?;
    let frame = drawn.stand.tie.frame();
    let axis = |i: usize| Vec3::from(frame[i]);
    let axes = facing_axes(proj, frame)?;
    let across = axes[2];
    // (measured from where the saved offset is, which may not be the arrow)
    let ahead = drawn.stand.at.ahead;
    let offset = drawn.offset.unwrap_or([ahead, 0.0, 0.0]);
    let from = Vec3::from(drawn.stand.at.arrow) - axis(0) * ahead;
    let plane = cad_values::Plane { origin: from + axis(across) * offset[across], x: axis(axes[0]), y: axis(axes[1]) };
    let from = match drawn.offset {
        Some(o) => cad_values::Vec2::new(o[axes[0]], o[axes[1]]),
        // The default elbow is a place on the screen: where it meets the plane.
        None => {
            let (o, d) = proj.ray(drawn.elbow);
            plane.to_local(plane.intersect_ray(o, d)?)
        }
    };
    Some((drawn.id, plane, axes, from, offset[across]))
}

/// How far down (below 0: up) a symbol drawn at `ink` moves to lie clear of the symbols `taken`: the
/// shorter way, up where they are about as long, so that two at one place do not swap as the view
/// turns. 0 where it is clear, and where no way is found.
pub(crate) fn clear_of(ink: egui::Rect, taken: &[egui::Rect]) -> f32 {
    let way = |up: bool| {
        let mut by: f32 = 0.0;
        for _ in 0..CLEAR_TRIES {
            let at = ink.translate(vec2(0.0, by));
            let Some(hit) = taken.iter().find(|r| r.intersects(at)) else { return Some(by) };
            by = if up { hit.top() - CLEAR - ink.bottom() } else { hit.bottom() + CLEAR - ink.top() };
        }
        None
    };
    match (way(true), way(false)) {
        (Some(up), Some(down)) if down + CLEAR < -up => down,
        (Some(by), _) | (None, Some(by)) => by,
        (None, None) => 0.0,
    }
}

/// Each weld's symbol at its joint: the leader from the elbow to the arrow on the joint, and the
/// weld panel's drawing of the symbol from the elbow along the screen's x.
pub(crate) fn draw(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    DRAWN.with(|d| d.borrow_mut().clear());
    if app.session.doc.welds.is_empty() {
        // `worked` may not run for a design with no weld: the parts held for the last ones go here.
        forget_ties();
        return;
    }
    // (nor in an exploded view, which shows no welds: Q201)
    if crate::sketch_view::active_sketch(app).is_some() || !shown(app) || app.session.shown_apart() {
        return;
    }
    let t = Tokens::get();
    // the symbol is laid out at the body font's height and scaled to its look's font size
    let base = f64::from(t.font_body).clamp(1.0, 20.0);
    let design = app.session.doc.weld_symbol_look.clone().unwrap_or_default();
    // the weld the open panel edits shows the panel's symbol as it stands, not the saved one
    // (W3: Both redrew the panel's symbol, and this one only after Done)
    let live = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Weld(state)) => state.editing.zip(crate::weld_panel::symbol::drawn(&state.panel).ok()).and_then(|(id, symbol)| {
            // a colour still being typed shows the saved one
            let look = crate::weld_panel::symbol::look(&state.panel).unwrap_or_else(|_| state.panel.symbol_look.clone());
            let convention = crate::weld_panel::symbol::convention(&state.panel).ok()?;
            let tail = crate::weld_panel::symbol::tail_items(&state.panel, &symbol);
            let shown = crate::weld_panel::symbol::written(&state.panel, symbol.shown(convention, state.panel.unit.1)).ok()?;
            Some((id, shown, convention, look, tail, state.panel.back_run_after == 1))
        }),
        _ => None,
    };
    // hidden from its row's eye (W18): the ids into a set once per frame, so the check stays flat
    let hidden: std::collections::HashSet<u64> = app.session.visibility.hidden_weld_symbols.iter().copied().collect();
    let aside = app.session.welds_put_aside();
    // hidden with all its parts (#46200), but for the weld the panel has open
    let gone = crate::hidden_welds::with_their_parts(&app.session);
    let edits = live.as_ref().map(|(id, ..)| *id);
    // while the view moves, each symbol keeps its place by its arrow
    let mut kept = app.viewport.weld_symbols.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let ctx = painter.ctx();
    let wait = kept.rest.wait(crate::sketch_display::projection_key(proj, ctx.pixels_per_point()), ctx.input(|i| i.time) * 1000.0);
    let moving = wait > 0.0 && kept.moved.is_some();
    if moving {
        ctx.request_repaint_after(std::time::Duration::from_millis(wait as u64 + 5));
    }
    let mut moved = BTreeMap::new();
    let cuts = crate::viewport::section_planes(app);
    // the ink of the symbols drawn so far this frame
    let mut taken: Vec<egui::Rect> = Vec::new();
    let welds = worked(app);
    // a suppressed weld's symbol, one hidden on its own (W18) or with its parts, and one put aside with its part, is not drawn
    let away = |w: &Shown| w.suppressed || hidden.contains(&w.id) || aside.contains(&w.id) || (gone.contains(&w.id) && edits != Some(w.id));
    // the welds whose arrows start from another's symbol (W51), after that one's id; while the panel edits one of the
    // two, each has its own
    let mut joined: Vec<(u64, &Shown)> = Vec::new();
    for w in welds.iter().filter(|w| w.with.is_some() && !away(w) && edits != Some(w.id)) {
        if let Some(host) = welds.iter().find(|host| w.joins(host) && !away(host) && edits != Some(host.id)) {
            joined.push((host.id, w));
        }
    }
    for w in welds.iter() {
        if away(w) || joined.iter().any(|(_, other)| other.id == w.id) {
            continue;
        }
        let (symbol, convention, look, tail, after) = match &live {
            Some((id, symbol, convention, look, tail, after)) if *id == w.id => (symbol, *convention, look.clone().or(design.clone()), tail, *after),
            _ => (&w.symbol, w.convention, w.look.clone().or(design.clone()), &w.tail, w.back_run_after),
        };
        let tail: &[String] = if look.tail_lines == Some(true) { tail } else { &[] };
        // W79: the font size scales the whole symbol; one line width for the arrow line, the
        // reference line and the symbol (ISO 2553:2019 4.1), else a tenth of the lettering height
        // (ISO 3098-2 lettering B), within what the drawing takes (a quarter of it)
        let scale = look.font_size.map_or(1.0, |h| h / base);
        let width = look.line_width.map_or(base / 10.0, |d| d / scale).clamp(0.01, base / 4.0);
        let pixels_per_mm = PIXELS_PER_UNIT * scale as f32;
        let ink = look.colour.map_or(t.text, crate::theme::model_color);
        let family = match &look.font {
            Some(Font::Monospace) => FontFamily::Monospace,
            // an installed font, the view's own until it is read or where this computer has none
            Some(Font::Named(name)) => crate::fonts::installed_family(painter.ctx(), name).unwrap_or(FontFamily::Proportional),
            Some(Font::Proportional) | None => FontFamily::Proportional,
        };
        // each spot its own symbol, unless the weld labels its row once (its spot sides counted)
        let grouped = [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().any(|s| s.kind.is_spot() && s.intermittent.is_some());
        let places_of = |w: &Shown| -> Vec<Stand> { if w.spots.len() > 1 && !grouped { w.spots.clone() } else { w.place.into_iter().collect() } };
        let mut places = places_of(w);
        // one symbol with an arrow to each (W51): to its own spots, and to the welds joined to it
        let others: Vec<&Shown> = joined.iter().filter(|(id, _)| *id == w.id).map(|(_, other)| *other).collect();
        let mut arrows: Vec<(u64, Stand, Option<[f64; 3]>)> = Vec::new();
        if !others.is_empty() || w.with == Some(w.id) {
            let own = places.split_off(places.len().min(1));
            arrows.extend(own.into_iter().map(|stand| (w.id, stand, w.offset)));
            arrows.extend(others.iter().flat_map(|other| places_of(other).into_iter().map(|stand| (other.id, stand, other.offset))));
        }
        let measure =
            |text: &str, height: f64| f64::from(painter.layout_no_wrap(text.into(), FontId::new(height as f32, family.clone()), ink).size().x);
        // (the open panel's, on the weld it edits)
        let root = match app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::Weld(state)) if state.editing == Some(w.id) => crate::weld_panel::symbol::root_sign(&state.panel),
            _ => w.root,
        };
        // (the open panel's, on the weld it edits)
        let finishing = match app.dialog.as_ref().map(|d| &d.kind) {
            Some(crate::dialogs::Kind::Weld(state)) if state.editing == Some(w.id) => crate::weld_panel::symbol::finishing(&state.panel),
            _ => w.finishing.as_deref(),
        };
        // several lines stand along the way the arrow line comes to the elbow (W51)
        let draw_on = |lines: &[weld::Weld], tail: &[String], away: egui::Vec2| {
            let (style, away) = (weld::Style { height_mm: base, width_mm: width }, cad_values::Vec2::new(f64::from(away.x), -f64::from(away.y)));
            // (a weld of two operations has a back run in its root: no spacer, no insert)
            let mut drawing = match lines {
                [line] => line.draw_with_root(root, convention, style, tail, format_number, &measure)?,
                lines => weld::draw_operations(lines, convention, style, tail, away, format_number, &measure)?,
            };
            drawing.finish(finishing, &measure)?;
            weld::Result::Ok(drawing)
        };
        let drawn = |symbol: &weld::Weld, tail: &[String]| {
            let lines = symbol.operations(convention, after);
            let drawing = draw_on(&lines, tail, vec2(ELBOW_OUT, -ELBOW_UP)).ok()?;
            Some((lines, tail.to_vec(), drawing))
        };
        // (runs of several sizes: a symbol each, but while the panel shows its own)
        let edited = live.as_ref().is_some_and(|(id, ..)| *id == w.id);
        let signs: Vec<_> = if w.runs.is_empty() || edited {
            let Some(drawing) = drawn(symbol, tail) else { continue };
            places.into_iter().map(|stand| (stand, drawing.clone())).collect()
        } else {
            let lines = |own: &[String]| if look.tail_lines == Some(true) { own.to_vec() } else { Vec::new() };
            w.runs.iter().filter_map(|(stand, symbol, tail)| Some((*stand, drawn(symbol, &lines(tail))?))).collect()
        };
        let glow = lit(app, w.id) || others.iter().any(|other| lit(app, other.id));
        let mut all = egui::Rect::NOTHING;
        // (a spot weld's own symbols keep the pattern of its spots)
        let others = taken.len();
        for (nth, (stand, (lines, tail, drawing))) in signs.into_iter().enumerate() {
            // what an arrow points at is cut away; on the cut itself it is still there. The symbol stands by the first
            // of its arrows that is left
            let mut arrows = std::iter::once((w.id, stand, w.offset))
                .chain(arrows.iter().copied())
                .filter(|(_, stand, _)| crate::view_pick::section_keeps(&cuts, Vec3::from(stand.at.arrow)));
            let Some((id, stand, offset)) = arrows.next() else { continue };
            let place = stand.at;
            let Some(arrow) = proj.to_screen(Vec3::from(place.arrow)) else { continue };
            // The elbow where its saved place puts it, else up and to the right of the arrow.
            let elbow = match place.elbow {
                Some(e) => proj.to_screen(Vec3::from(e)),
                None => Some(arrow + vec2(ELBOW_OUT, -ELBOW_UP) * scale as f32),
            };
            let Some(elbow) = elbow else { continue };
            let stacked = (lines.len() > 1).then(|| draw_on(&lines, &tail, elbow - arrow));
            let drawing = if let Some(Ok(stacked)) = &stacked { stacked } else { &drawing };
            let (head, half) = (base as f32 * pixels_per_mm, convention.standard().layout.half_arrow());
            let from = move |elbow: Pos2| move |p: [f64; 2]| elbow + vec2(p[0] as f32, -p[1] as f32) * pixels_per_mm;
            let laid = crate::weld_symbol_paint::laid(drawing, from(elbow), pixels_per_mm, ink, 1.0, &family, painter);
            let (mut shapes, mut ink_box) = laid.unwrap_or((Vec::new(), egui::Rect::NOTHING));
            let down = match place.elbow {
                Some(_) => 0.0,
                None if moving => kept.moved.as_ref().and_then(|m| m.get(&(w.id, nth)).copied()).unwrap_or(0.0),
                None => clear_of(ink_box, taken.get(..others).unwrap_or_default()),
            };
            let aside = vec2(0.0, down);
            if down != 0.0 {
                moved.insert((w.id, nth), down);
                shapes.iter_mut().for_each(|shape| shape.translate(aside));
                ink_box = ink_box.translate(aside);
            }
            let elbow = elbow + aside;
            // (moved clear of another symbol, several lines run on the way the arrow line comes now: down
            // where the elbow is below the arrow, else the last operation would stand nearest it)
            let again = (down != 0.0 && lines.len() > 1).then(|| draw_on(&lines, &tail, elbow - arrow));
            let drawing = if let Some(Ok(again)) = &again { again } else { drawing };
            if again.is_some()
                && let Some(laid) = crate::weld_symbol_paint::laid(drawing, from(elbow), pixels_per_mm, ink, 1.0, &family, painter)
            {
                (shapes, ink_box) = laid;
            }
            let bend = if look.jogged == Some(true) { bend_of(proj, symbol, &place, elbow, arrow) } else { None };
            // selected, dragged or open in the panel: a faint selection-blue glow along the leader
            // and the symbol's own lines, under the ink (no box behind it, 14 Dec)
            if glow {
                let blue = t.sel_edge.gamma_multiply(GLOW_OPACITY);
                let line = (width * GLOW_WIDTH) as f32 * pixels_per_mm;
                leader(painter, elbow, bend, arrow, head + line, half, Stroke::new(line, blue));
                let wider = line - width as f32 * pixels_per_mm;
                crate::weld_symbol_paint::paint_glow(drawing, from(elbow), pixels_per_mm, blue, wider, &family, painter);
            }
            // (thinner than the signs, where the standard has it so)
            let width = width * convention.standard().rules.drawn.line_width;
            // ISO 2553:2019 4.6.3: the arrow line need not be broken where the prepared member is
            // obvious, as the bevel is on the model; a straight one reads better there (14 Dec), so
            // it bends only where the look asks for it
            leader(painter, elbow, bend, arrow, head, half, Stroke::new(width as f32 * pixels_per_mm, ink));
            painter.extend(shapes);
            taken.push(ink_box);
            DRAWN.with(|d| d.borrow_mut().push(Drawn { id, ink: ink_box, elbow, arrow, bend, stand, offset, glow }));
            // (its further arrows, all from the one reference line: AWS A2.4:2012 6.9.2)
            for (id, stand, offset) in arrows {
                let Some(arrow) = proj.to_screen(Vec3::from(stand.at.arrow)) else { continue };
                let bend = if look.jogged == Some(true) { bend_of(proj, symbol, &stand.at, elbow, arrow) } else { None };
                if glow {
                    let line = (width * GLOW_WIDTH) as f32 * pixels_per_mm;
                    leader(painter, elbow, bend, arrow, head + line, half, Stroke::new(line, t.sel_edge.gamma_multiply(GLOW_OPACITY)));
                }
                leader(painter, elbow, bend, arrow, head, half, Stroke::new(width as f32 * pixels_per_mm, ink));
                DRAWN.with(|d| d.borrow_mut().push(Drawn { id, ink: egui::Rect::NOTHING, elbow, arrow, bend, stand, offset, glow }));
            }
            all = all.union(ink_box);
        }
        // its handle is the symbol itself, what a press picks
        if all.is_positive() {
            crate::scenario::publish_target(&format!("weld_symbol:{}", w.id), all);
        }
    }
    if !moving {
        kept.moved = Some(moved);
    }
}

/// Whether weld `id`'s symbol glows: its weld is selected, its symbol or arrowhead is being
/// dragged, or the weld is open in the Weld panel.
fn lit(app: &SolveApp, id: u64) -> bool {
    let dragged = matches!(
        crate::dim_view::dragged(),
        Some(crate::dim_view::Dragged::Weld { id: d, .. } | crate::dim_view::Dragged::WeldArrow { id: d, .. }) if d == id
    );
    let editing = matches!(app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::Weld(state)) if state.editing == Some(id));
    dragged || editing || crate::browser::selected_weld(app) == Some(id)
}

/// Where the arrow line of `symbol` from `elbow` to `arrow` bends (screen), its look asking for a bend. On a groove the
/// bend has a meaning: its last piece points at the member prepared alone (ISO 2553:2019 4.6.3; AWS A2.4:2012 6.4.1,
/// which forbids it where either may be prepared), so None on any other groove, and in a view along that direction.
fn bend_of(proj: &Proj, symbol: &weld::Weld, place: &Resolved, elbow: Pos2, arrow: Pos2) -> Option<Pos2> {
    let groove = [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().any(|side| side.kind.is_butt());
    let toward = match place.prepared {
        Some(prepared) => {
            let tip = proj.to_screen(Vec3::from(place.arrow) + Vec3::from(prepared) * PREPARED_LOOK_MM)?;
            let way = tip - arrow;
            if way.length() < 0.5 {
                return None;
            }
            Some([f64::from(way.x), f64::from(way.y)])
        }
        None if groove => return None,
        None => None,
    };
    let at = |p: Pos2| [f64::from(p.x), f64::from(p.y)];
    let [x, y] = cad_geom::leader_bend::leader_bend(at(elbow), at(arrow), toward)?;
    Some(Pos2::new(x as f32, y as f32))
}

/// How far (mm) toward the prepared member its direction on the screen is read.
const PREPARED_LOOK_MM: f64 = 10.0;

/// The arrow line from the elbow to the joint, by its bend where it has one, completed with a closed filled arrowhead
/// (ISO 2553:2019 4.6.1): 30° included angle, as long as the lettering is high (ISO 129-1:2018
/// Annex A, Figure A.1 a). A line shorter than its head is drawn as the line alone. `half`: the head on one
/// side of the line only, for a standard that draws it so.
fn leader(painter: &egui::Painter, elbow: Pos2, bend: Option<Pos2>, arrow: Pos2, head: f32, half: bool, stroke: Stroke) {
    let elbow = match bend {
        Some(bend) => {
            painter.line_segment([elbow, bend], stroke);
            bend
        }
        None => elbow,
    };
    let along = arrow - elbow;
    let length = along.length();
    if !length.is_finite() || length <= head || head <= 0.0 {
        painter.line_segment([elbow, arrow], stroke);
        return;
    }
    let direction = along / length;
    let back = arrow - direction * head;
    let out = direction.rot90() * head * 15f32.to_radians().det_tan();
    painter.line_segment([elbow, back], stroke);
    let behind = if half { egui::Vec2::ZERO } else { out };
    painter.add(Shape::convex_polygon(vec![arrow, back + out, back - behind], stroke.color, Stroke::NONE));
}

/// How many symbols weld `id` drew last (one per spot, or one).
#[cfg(test)]
pub(crate) fn drawn_count(id: u64) -> usize {
    DRAWN.with(|d| d.borrow().iter().filter(|drawn| drawn.id == id).count())
}

/// A dimension's text as the weld panel writes it: trailing zeros left out.
fn format_number(value: f64) -> weld::Result<(String, f64)> {
    use solidcraft_engine::doc::display_units::{NumberFormat, format_number};
    let shown =
        format_number(value, 6, &NumberFormat { trailing_zeros: false, ..Default::default() }).map_err(|_| weld::Invalid("invalid dimension"))?;
    Ok((shown.text, shown.value))
}
