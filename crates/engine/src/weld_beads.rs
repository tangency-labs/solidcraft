//! Weld beads in the view: each saved weld's bead bodies, built from its record on the model as
//! it is now (so they follow moved parts), weld blue. Display only: no timeline feature, no body
//! of the design. A save keeps the finished beads beside the model, so opening the design builds
//! none again ([`Session::beads_to_save`]). One weld hidden (its eye) is saved by its
//! key ([`Session::weld_bead_key`]); the whole Welds folder hidden is not.
//! A weld converted to bodies (`weld.to_bodies`) draws none: its bodies are copies, saved as any.
use crate::Session;
use crate::cmd::open_saved_model::difference;
use cad_geom::det::DetMath;
use solidcraft_doc::kernel::Body;
use solidcraft_doc::weld::{WeldPick, WeldSettings};
use solidcraft_doc::weld_beads::SavedBeads;
use solidcraft_doc::weld_build::{BuiltWeld, WeldBuildRefusal, WeldNotice, WeldTask};
use solidcraft_doc::{Document, Mat, ModelBody, ModelState, apply_point};
use solidcraft_geom::Aabb3;
use solidcraft_kernel::api::record::Vec3;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

mod spots_between;

pub use cad_geom::strip::{Strips, dome, strips};

mod check;
pub(crate) mod rows;
mod vents;

mod places_told;
mod shared;
pub use shared::{CornerNeighbour, preview_corners};

/// What a bead's own mesh does not tell of how its process's texture lies on it ([`along`]).
pub struct Course {
    /// The path the texture runs along, where the bead's faces do not tell it ([`run_of`]).
    run: Option<cad_geom::strip::Course>,
    /// Whether it is a surfacing layer, whose bead rows all run one way ([`cad_geom::strip::rows`]).
    rows: bool,
    /// The parts a deep fillet's root is fused into, each with its box ([`fused_into`]).
    parts: Vec<(Aabb3, Body)>,
}

/// Where the texture of the bead drawn as `mesh` lies, with its `course`. The faces of a root fused
/// into the parts, the curved ones that lie for the most part in them, get none (W137): no process
/// marks the metal in there, and the face over them is laid out as if they were not there.
pub fn along(mesh: &solidcraft_geom::Mesh, course: &Course) -> Strips {
    if let Some(run) = &course.run {
        return cad_geom::strip::along(mesh, run);
    }
    if course.rows
        && let Some(rows) = cad_geom::strip::rows(mesh)
    {
        return rows;
    }
    let in_a_part = |p: Vec3| {
        course.parts.iter().any(|(bounds, part)| {
            !apart(bounds, &Aabb3 { min: p, max: p }, 0.0) && part.classify_point(p).is_ok_and(|c| c != solidcraft_kernel::PointClass::Outside)
        })
    };
    cad_geom::strip::strips_without(mesh, |points| 2 * points.iter().filter(|p| in_a_part(**p)).count() > points.len())
}

/// The colour the beads of `settings` are shown in ([`solidcraft_doc::weld_process::bead_colour`]):
/// the weld's own (W68), else the `standard` one, weld blue where none is set.
fn shown_colour(settings: &WeldSettings, standard: Option<[u8; 3]>) -> Option<[f32; 3]> {
    Some(solidcraft_doc::weld_process::bead_colour(settings, standard).map(|c| f32::from(c) / 255.0))
}

/// Give `beads` the colour a weld of `settings` is shown in.
fn paint(beads: &mut Result<Vec<ModelBody>, String>, settings: &WeldSettings, standard: Option<[u8; 3]>) {
    let colour = shown_colour(settings, standard);
    for bead in beads.iter_mut().flatten() {
        bead.body = bead.body.clone().with_color(colour);
    }
}

/// `settings` without what no builder reads: how the beads look (their colour, their texture on or
/// off), the symbol's look and what only its tail or the lists say (W120). Two welds alike in the
/// rest have the same beads, recoloured and not built again.
fn shape_of(settings: &WeldSettings) -> WeldSettings {
    WeldSettings {
        bead_colour: None,
        plain_texture: false,
        back_run_after: false,
        symbol_look: None,
        // (an AWS groove's gap and angle asked there are read: its notices change with them, W70)
        symbol_by_hand: settings.groove_asked_on_symbol(),
        field_weld: false,
        three_sides: false,
        joint_standard: None,
        weld_code: None,
        tail_text: None,
        wps: None,
        finishing: None,
        filler: None,
        ndt: None,
        treatment: None,
        density: None,
        // (what its limits measured last is no setting: they measure it again, W32)
        extent: settings.extent_typed(),
        limits: settings.limits.clone().map(|limits| solidcraft_doc::weld_limits::WeldLimits { last: None, ..limits }),
        ..settings.clone()
    }
}

/// The settings of a weld that stands while its look is edited ([`Session::weld_stands`]): `saved`,
/// whose beads it keeps, with the look `asked` for ([`shape_of`]'s fields). The saved numbers stay,
/// so many edits each too small to build again do not add up to a size its beads do not have. A
/// pick keeps its saved name and takes the source asked for with it.
pub(crate) fn look_of(saved: &WeldSettings, asked: &WeldSettings) -> WeldSettings {
    let mut kept = WeldSettings {
        bead_colour: asked.bead_colour,
        plain_texture: asked.plain_texture,
        symbol_look: asked.symbol_look.clone(),
        field_weld: asked.field_weld,
        back_run_after: asked.back_run_after,
        symbol_by_hand: asked.symbol_by_hand.clone(),
        three_sides: asked.three_sides,
        joint_standard: asked.joint_standard.clone(),
        weld_code: asked.weld_code.clone(),
        tail_text: asked.tail_text.clone(),
        wps: asked.wps.clone(),
        finishing: asked.finishing.clone(),
        filler: asked.filler.clone(),
        ndt: asked.ndt.clone(),
        treatment: asked.treatment.clone(),
        density: asked.density,
        tangent_chain: asked.tangent_chain,
        ..saved.clone()
    };
    for (group, picks) in &mut kept.picks {
        for (pick, asked) in picks.iter_mut().zip(asked.picks.get(group).into_iter().flatten()) {
            if asked.source.is_some() {
                pick.source = asked.source.clone();
            }
        }
    }
    kept
}

/// `settings` as the metal they deposit: a fillet or an edge weld without its penetration (`s`), on either side.
/// What is fused past the corner, or under the plates' ends, is the parts' own metal, not the weld's, and drawn as
/// one with the bead it leaves the bead no edge at the corner to read its length by.
pub(crate) fn deposited_only(settings: &WeldSettings) -> Cow<'_, WeldSettings> {
    let mut bare = Cow::Borrowed(settings);
    let melts = |kind: &str| matches!(kind, "fillet" | "edge");
    if melts(&settings.weld_type) && settings.size.contains_key("s") {
        bare.to_mut().size.remove("s");
    }
    if settings.other_side.as_ref().is_some_and(|o| melts(&o.weld_type) && o.size.contains_key("s"))
        && let Some(other) = &mut bare.to_mut().other_side
    {
        other.size.remove("s");
    }
    bare
}

/// Whether `asked`, an edited weld's settings as the Weld panel sends them, are those of `saved` but
/// for its look ([`shape_of`]): the picks' saved names, which the panel does not send, are not
/// compared, and a length only to what its text in the panel rounds away.
fn same_weld(saved: &WeldSettings, asked: &WeldSettings) -> bool {
    use serde_json::Value;
    fn alike(a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Number(x), Value::Number(y)) => x.as_f64().zip(y.as_f64()).is_some_and(|(x, y)| (x - y).abs() <= 1e-4),
            (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| alike(x, y)),
            (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, x)| y.get(k).is_some_and(|y| alike(x, y))),
            _ => a == b,
        }
    }
    let plain = |s: &WeldSettings| {
        let mut s = shape_of(s);
        // (a part's edges are picked with their chain already; a sketch's curves are not)
        s.tangent_chain &= s.path.is_some();
        for pick in s.picks.values_mut().flatten() {
            (pick.name, pick.from_edges, pick.source) = (None, None, None);
        }
        s.limits = s.limits.map(|limits| limits.unnamed());
        s.corners_from.clear();
        serde_json::to_value(s).ok()
    };
    // (the panel sends no source ids and the saved ones stay; ids sent by a command are an edit)
    let sources = asked.sources().next().is_none() || asked.sources().eq(saved.sources());
    sources && plain(saved).zip(plain(asked)).is_some_and(|(a, b)| alike(&a, &b))
}

/// Whether `a` and `b` are alike in every setting but their picks (W125), the look and the tail's
/// texts included. (The groove counts on butt welds alone: another type keeps the one last read in the panel.)
fn same_but_place(a: &WeldSettings, b: &WeldSettings) -> bool {
    if a.finishing != b.finishing || a.three_sides != b.three_sides {
        return false;
    }
    let bare = |s: &WeldSettings| WeldSettings { picks: BTreeMap::new(), groove: String::new(), ..s.clone() };
    let told = |s: &WeldSettings| {
        (
            s.bead_colour,
            s.plain_texture,
            s.back_run_after,
            s.field_weld,
            s.density,
            s.tail_text.clone(),
            s.wps.clone(),
            s.filler.clone(),
            s.ndt.clone(),
            s.symbol_by_hand.clone(),
        )
    };
    let grooves = a.weld_type != "butt" || a.groove == b.groove;
    // (the sides of its corners go with the picks)
    let bare = |s: &WeldSettings| WeldSettings { corner_sides: Vec::new(), ..bare(s) };
    let same_joint = (&a.joint_standard, &a.weld_code) == (&b.joint_standard, &b.weld_code);
    same_joint && a.weld_type == b.weld_type && grooves && told(a) == told(b) && a.treatment == b.treatment && same_weld(&bare(a), &bare(b))
}

/// A saved weld another may be fused with (W125): its id, its name, its settings and its beads.
pub type FuseCandidate = (u64, String, WeldSettings, BuiltWeld);

/// A saved weld that the one in the Weld panel can be one with (W125).
#[derive(Clone, Debug)]
pub struct FuseOffer {
    /// Its id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// It is the one that stays, with its number: the panel's weld goes into it. Else the panel's takes it in.
    pub stays: bool,
    /// Two From/Tos on one joint: the start and the length (mm) of the one the weld that stays then has.
    pub extent: Option<[f64; 2]>,
}

/// Whether the From/To of a weld covers all of those it takes in (W125), still to be told ([`Session::weld_cover`]): it
/// may build each of them, so the Weld panel has it told on a thread of its own.
pub struct WeldCover {
    asked: WeldSettings,
    world: Arc<ModelState>,
    /// Its beads as previewed, with the start they were laid from. None for a row, whose gaps leave nothing out.
    shown: Option<(BuiltWeld, Option<Vec<WeldPick>>)>,
    taken: Vec<TakenIn>,
}

fn copy_of(built: &BuiltWeld) -> BuiltWeld {
    BuiltWeld { bodies: built.bodies.clone(), notices: built.notices.clone() }
}

/// A weld another one takes in.
struct TakenIn {
    id: u64,
    name: String,
    saved: WeldSettings,
    /// Its picks where they are now.
    now: WeldSettings,
    /// Its beads as they are held.
    laid: Option<BuiltWeld>,
    /// What they are built from where none are, and the features of its bodies, no parts of it.
    from: WeldSettings,
    own: BTreeSet<u64>,
}

impl WeldCover {
    /// The first of the welds taken in that is not covered, by its name.
    pub fn missed(&self) -> Option<String> {
        use solidcraft_doc::weld_build::laid_runs;
        let mut asked = self.asked.clone();
        let beads = if let Some((beads, start)) = &self.shown {
            if let Some(start) = start {
                asked.picks.entry("start".into()).or_insert_with(|| start.clone());
            }
            copy_of(beads)
        } else {
            (asked.spans, asked.staggered) = (None, false);
            asked.sections.clear();
            if let Some(other) = &mut asked.other_side {
                other.spans = None;
            }
            // (one that does not build is refused for that)
            let (bodies, _, notices) = build_saving_start(&mut asked, &self.world).ok()?;
            BuiltWeld { bodies, notices: notices.to_vec() }
        };
        let parts: Vec<(&str, &Body)> = self.world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let asked = laid_runs(&asked, &parts, beads);
        let built = |weld: &TakenIn| {
            let mut on = Cow::Borrowed(&*self.world);
            if !weld.own.is_empty() {
                on.to_mut().bodies.retain(|b| !weld.own.contains(&b.feature));
            }
            build(&weld.from, &on).ok().map(|(bodies, notices)| BuiltWeld { bodies, notices: notices.to_vec() })
        };
        let short = |weld: &&TakenIn| {
            let there = weld.laid.as_ref().map(copy_of).or_else(|| built(weld));
            there.is_some_and(|there| !asked.covers(&laid_runs(&weld.now, &parts, there)))
        };
        self.taken.iter().find(short).map(|weld| weld.name.clone())
    }
}

/// The first weld of `among` that the weld `settings`, previewed as `shown` on `world`, is alike and
/// runs on into ([`solidcraft_doc::weld_build::run_on`]): the Weld panel offers to fuse them. Two From/Tos
/// on one joint need not be alike in that ([`solidcraft_doc::weld_build::one_from_to`]). The weld made first
/// stays (AlexanderMech, 24 Dec 2026). `editing`: the saved weld that `settings` is an edit of. For a thread of
/// its own, like the preview.
pub fn weld_to_fuse(
    settings: &WeldSettings,
    shown: &WeldPreview,
    editing: Option<u64>,
    among: &[FuseCandidate],
    world: &ModelState,
) -> Option<FuseOffer> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let built = BuiltWeld { bodies: shown.beads.clone(), notices: shown.notices.to_vec() };
    let models: Vec<&ModelBody> = world.bodies.iter().collect();
    let offer = |(id, name, theirs, beads): &FuseCandidate| {
        let from_to = theirs.extent.is_some() && settings.extent.is_some();
        let asked = WeldSettings { extent: if from_to { theirs.extent } else { settings.extent }, ..settings.clone() };
        if !same_but_place(theirs, &asked) {
            return None;
        }
        // (two in one corner, from both skins of its sheet: one weld there has one side)
        if !theirs.corner_sides.is_empty() && solidcraft_doc::weld_build::corners_meet(theirs, settings, &parts).is_some() {
            return None;
        }
        // (a joint of theirs gone with its part has no bead: it goes along as saved, W40)
        let mut left = theirs.clone();
        solidcraft_doc::weld_follow::set_lost_aside(&mut left, theirs, &models);
        let stays = editing.is_none_or(|own| *id < own);
        let offer = |extent: Option<[f64; 2]>| FuseOffer { id: *id, name: name.clone(), stays, extent };
        if from_to {
            // (built with what the preview was: a saved weld does not hold the seams it runs on over)
            left.over.clone_from(&settings.over);
            let (saved, own) = ((&left, beads), (settings, &built));
            let (first, second) = if stays { (saved, own) } else { (own, saved) };
            return solidcraft_doc::weld_build::one_from_to(first, second, &parts).map(|extent| offer(Some(extent)));
        }
        solidcraft_doc::weld_build::run_on((&left, beads), (settings, &built), &parts).then(|| offer(None))
    };
    among.iter().find_map(offer)
}

/// The beads of the welds, kept while the model and the welds stay as they were.
#[derive(Default)]
pub struct WeldBeads {
    /// The Weld Check view ([`check`]).
    check: check::Check,
    /// The butt and edge welds the fillets in `built` were last found current beside ([`Built::over`]).
    seams: Vec<WeldSettings>,
    /// The colour of beads without one of their own ([`Session::set_standard_bead_colour`]).
    standard: Option<[u8; 3]>,
    /// Per weld: what its beads were built from, and the beads or why there are none.
    built: BTreeMap<u64, Built>,
    /// The last world shown with beads: the world, the welds drawn, and the result (the same Arc
    /// while nothing changes, so the view's caches see the same state).
    shown: Option<(Weak<ModelState>, Vec<u64>, Arc<ModelState>)>,
    /// Beads are being built on a thread of their own ([`Session::with_weld_beads_soon`]), or for a
    /// command that waits for them.
    building: bool,
    /// The world a view last asked beads for that it does not wait for: none until a view draws them.
    asked: Option<Weak<ModelState>>,
    /// Beads taken from the design's file whose display meshes are not made yet, and whether they are
    /// being made off the window thread ([`mesh_ahead`]).
    from_file: Vec<ModelBody>,
    meshing: bool,
    /// Their welds are being looked at off the window thread ([`look_elsewhere`]).
    looking: bool,
    /// The beads the weld tool last previewed: the model and the weld they were built from.
    /// Placing exactly that weld on that model takes them as they are ([`Session::keep_weld_preview`]).
    previewed: Kept,
    /// What the builder told of the previewed beads, kept with them when they are placed.
    previewed_notices: Arc<[WeldNotice]>,
    /// The same of each weld that preview makes ([`Session::keep_weld_steps`]).
    previewed_steps: Vec<(Kept, Arc<[WeldNotice]>)>,
    /// The previewed beads being measured off the window thread ([`Session::keep_weld_preview`]),
    /// by their solids.
    measuring: Option<Vec<usize>>,
    /// The beads last measured so, by their solids: their [`region`] and what they touch.
    measured: Option<(Vec<usize>, Reach)>,
    /// The weld the weld tool is still working out, and what can be shown of it so far
    /// ([`Session::keep_weld_draft`]).
    drafted: Kept,
    /// The weld the weld tool last previewed that was refused, on that model, and why
    /// ([`Session::keep_weld_refusal`]).
    refused: Kept,
    refused_why: String,
    /// Whether the weld the weld tool previewed covers those it takes in ([`Session::keep_weld_cover`]).
    covered: Covered,
    /// Welds placed before their beads were worked out.
    early: BTreeSet<u64>,
    /// The beads welds had before the ones in `built`, the newest last, at most one per weld: an
    /// undo takes them back with no build.
    before: Vec<(u64, Built)>,
    /// The beads of welds with penetration as `weld.export` weighs them, without it ([`deposited_only`]), the newest last,
    /// at most one per weld: never drawn, nor taken for the weld's own (W921).
    bare: Vec<(u64, Built)>,
    /// The parts the beads of a weld that does not build now touched when it last built: what it
    /// stood on ([`on_flat`]).
    stood_on: BTreeMap<u64, BTreeSet<String>>,
    /// Per weld that did not build when it was last tried ([`Tried`]).
    left_out: BTreeMap<u64, (u64, Option<String>)>,
    /// What the user is still to be told of those.
    news: Vec<WeldNews>,
    /// Welds whose beads were placed since the build off the window thread started: what it still
    /// builds of them is of the weld as it was, and never takes their place.
    newer: BTreeSet<u64>,
    /// The last world shown ahead of the design with beads ([`Session::with_weld_beads_ahead`]), and `told` then.
    ahead: Option<(Weak<ModelState>, u64, Arc<ModelState>)>,
    /// Goes up when a weld's beads, and what its builder told of them, are kept anew
    /// ([`Session::weld_beads_told`]).
    told: u64,
    /// Welds sized by expressions that cannot take their parameters' values now, each with why
    /// ([`Session::weld_not_following`]).
    not_following: BTreeMap<u64, String>,
    /// What the beads in `built`, each weld's whole as if it were alone, leave each other ([`shared`]).
    shared: shared::Shared,
}

/// How many welds' beads are kept for an undo ([`WeldBeads::before`]), and without their penetration
/// ([`WeldBeads::bare`]).
const EARLIER: usize = 256;

/// `built` as the newest of `kept`, in place of the one kept of weld `id`; the oldest goes where they are too many.
fn keep_newest(kept: &mut Vec<(u64, Built)>, id: u64, built: Built) {
    kept.retain(|(of, _)| *of != id);
    if kept.len() >= EARLIER {
        kept.remove(0);
    }
    kept.push((id, built));
}

impl WeldBeads {
    /// Keep `built` as the beads of weld `id`, and the ones it had for an undo.
    fn keep(&mut self, id: u64, built: Built) {
        self.told = self.told.wrapping_add(1);
        self.left_out.remove(&id);
        if let Some(old) = self.built.insert(id, built) {
            self.set_aside(id, old);
        }
    }

    /// Keep `old`, beads weld `id` had, for an undo. (Not an early weld's stand-in, nor the last good
    /// beads of one that does not build.)
    fn set_aside(&mut self, id: u64, old: Built) {
        if old.failed.is_some() || old.region.is_none() || old.beads.is_err() {
            return;
        }
        keep_newest(&mut self.before, id, old);
    }

    /// Why weld `id`, or some of its spots, is put aside with a part, if it is.
    fn aside(&self, id: u64) -> Option<&String> {
        self.left_out.get(&id)?.1.as_ref()
    }

    /// Why weld `id` is put aside with its part, all of it ([`Session::weld_put_aside`]).
    fn put_aside(&self, id: u64) -> Option<&String> {
        self.aside(id).filter(|_| !self.built.get(&id).is_some_and(Built::partly))
    }

    /// The beads of weld `id` the view draws: none while it is put aside with its part, nor the marks of its spots
    /// that are.
    /// The metal a weld made before it lays there too is that one's ([`shared`]).
    fn drawn(&self, id: u64) -> Cow<'_, [ModelBody]> {
        let Some(built) = self.built.get(&id) else { return Cow::Borrowed(&[]) };
        if self.aside(id).is_some() {
            return Cow::Borrowed(built.good());
        }
        let whole = built.beads.as_deref().unwrap_or_default();
        self.shared.left_of(id, whole).map_or(Cow::Borrowed(whole), Cow::Owned)
    }

    /// Let go of the kernel forms of every bead held here (CodeRabbit on #29046: a tab sent to the
    /// background lets go of its beads' forms with its parts'; they come back when used again).
    /// The model's state holds no bead, so the model's own release does not reach them.
    pub(crate) fn take_kernel_forms(&self, out: &mut Vec<solidcraft_kernel::LetGoForm>) {
        for built in self.built.values().chain(self.before.iter().chain(&self.bare).map(|(_, built)| built)) {
            for bead in built.beads.iter().flatten() {
                bead.body.take_kernel_form(out);
            }
        }
        self.shared.take_kernel_forms(out);
        if let Some((_, _, shown)) = &self.shown {
            for b in &shown.bodies {
                b.body.take_kernel_form(out);
            }
        }
        let steps = self.previewed_steps.iter().map(|(kept, _)| kept);
        for (_, _, beads) in [&self.previewed, &self.drafted, &self.refused].into_iter().chain(steps).flatten() {
            for bead in beads {
                bead.take_kernel_form(out);
            }
        }
    }
}

/// What became of a weld placed before its beads were worked out, by its name.
#[derive(Clone, Debug, PartialEq)]
pub enum WeldNews {
    Placed(String),
    Ready(String),
    /// Why it has no bead.
    Failed(String, String),
    /// Why it is not shown now though it was saved: its sheet is unfolded flat.
    Hidden(String, String),
    /// Why it was not made again on copies of its parts, and how many more were not after it.
    NotCopied(String, String, usize),
    /// Its bead is shown as it was saved: how the one this version builds differs.
    AsSaved(String, String),
    /// A bead another version saved is this one's now, as something at the weld changed: how it differs from the saved one.
    BuiltAgain(String, String),
}

/// A weld's boxes ([`region`]) and the parts its beads touch ([`touched`]).
type Reach = (Option<Vec<Aabb3>>, BTreeSet<String>);

/// How many edges previewed beads may have and still be measured as they are placed: more are
/// measured off the window thread, before (W121: Done on one long chain held the window).
const MANY_EDGES: usize = 64;

/// Says the previewed beads are measured when their thread ends, however it ends.
struct Measuring(Arc<Mutex<WeldBeads>>, Vec<usize>);

impl Drop for Measuring {
    fn drop(&mut self) {
        if let Ok(mut held) = self.0.lock()
            && held.measuring.as_ref() == Some(&self.1)
        {
            held.measuring = None;
        }
    }
}

/// The solids of `beads`: the same for beads placed as they were previewed.
fn solids(beads: &[Body]) -> Vec<usize> {
    beads.iter().map(Body::solid_id).collect()
}

/// Beads the weld tool made, with the model and the weld they were made from.
type Kept = Option<(Weak<ModelState>, WeldSettings, Vec<Body>)>;

/// What a [`WeldCover`] came to: the weld it was asked for (no beads), those taken in as they are saved, and its answer.
#[derive(Default)]
struct Covered {
    of: Kept,
    taken: Vec<(u64, WeldSettings)>,
    missed: Option<String>,
}

/// The beads `kept` holds, when they were made for `settings` on `world`, and the `start` picks
/// they were made with. The groove counts (a butt's gap limit is the groove's: a square on a 6 mm
/// gap builds where a V is refused); a start the preview chose afresh does not, which the weld
/// asked for has not got yet.
fn made_for(kept: &Kept, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<(Vec<Body>, Option<Vec<WeldPick>>)> {
    let (built_on, built_from, beads) = kept.as_ref()?;
    let start = built_from.picks.get("start").cloned();
    let same = {
        let mut built_from = shape_of(built_from);
        if !settings.picks.contains_key("start") {
            built_from.picks.remove("start");
        }
        built_from == shape_of(settings)
    };
    // a world placed or evaluated again with every part the very same shape builds the same beads:
    // taken by shape, not only by identity, or Done built them again on the window thread (F9)
    let on_world = |w: Arc<ModelState>| {
        Arc::ptr_eq(&w, world) || (changed(&w, world).is_empty() && solidcraft_doc::weld_path::same_float_path(settings, &w, world))
    };
    (same && built_on.upgrade().is_some_and(on_world)).then(|| (beads.clone(), start))
}

#[derive(Clone)]
struct Built {
    /// The world the beads were built on or carried to (held: a later world is compared with it).
    model: Arc<ModelState>,
    settings: WeldSettings,
    /// The welds beside it that it was built over ([`Session::seams_beside`]).
    over: Vec<WeldSettings>,
    /// Whether it was built for a design in inches ([`WeldSettings::inches`]).
    inches: bool,
    name: String,
    beads: Result<Vec<ModelBody>, String>,
    /// Why the weld does not build on `model` when `beads` are its last good ones, kept to draw
    /// it (Q24): none when they were built there. Such beads are never converted to bodies.
    failed: Option<String>,
    /// What the builder told of the beads ([`Session::weld_notices`]): the playground lays no
    /// beads on the model, so the model keeps none of them.
    notices: Arc<[WeldNotice]>,
    /// The path its beads' texture runs along ([`course`]).
    course: Option<Arc<Course>>,
    /// The boxes of the weld's parts, its fixed points and its beads on `model` ([`region`]),
    /// measured as the beads are kept, off the window thread when they were built there; `None`:
    /// any change builds the weld again.
    region: Option<Vec<Aabb3>>,
    /// Later worlds already found [`untouched`] for these beads: the view draws an opened
    /// design's own picture, never the world they were built on, and comparing every body of it
    /// for every weld at every frame held the window thread (pg-merge, 17 Dec).
    seen: Vec<Weak<ModelState>>,
    /// The parts of `model` the beads touch besides the picked ones ([`touched`]); the design ties
    /// them ([`solidcraft_doc::Document::weld_touches`]).
    touches: BTreeSet<String>,
    /// Whether it lies on another part than with the features back that the design left out then
    /// ([`Session::weld_elsewhere`]); none where that was not looked at.
    elsewhere: Tried,
    /// Another build made its beads ([`AsSaved`]).
    as_saved: Option<AsSaved>,
}

/// Of beads another build made, as the design's file keeps them: what tells whether they stay ([`kept_as_saved`]).
#[derive(Clone)]
struct AsSaved {
    /// The parts as the design was opened with them: only on those is a rebuild compared with the beads.
    on: Arc<ModelState>,
    /// The boxes of the weld's parts, its fixed points and its beads there.
    region: Vec<Aabb3>,
    /// How the beads this build makes differ from them; none while that is not known.
    why: Option<String>,
}

impl AsSaved {
    /// Whether the weld's parts in `now` are those the design was opened with: a part near it that is another solid
    /// (this build made it again) is compared with the check of the saved bodies.
    fn same_parts(&self, now: &ModelState) -> bool {
        changed(&self.on, now).iter().all(|part| {
            clear(&part.body, &self.region)
                || self.on.body(&part.name).is_some_and(|was| now.body(&part.name).is_some() && difference(was, now.body(&part.name)).is_none())
        })
    }
}

/// How far the boxes of two beads that count as the same may lie apart on any side, in mm: far more than [`difference`]
/// lets a corner slide.
const ONE_PLACE_MM: f64 = 0.1;

/// How `built`, a weld's beads as this build makes them, differ from its `saved` ones; none where they are the same,
/// in whatever order.
fn beads_differ(saved: &[ModelBody], built: &Result<Vec<ModelBody>, String>) -> Option<String> {
    match built {
        Err(why) => Some(format!("it is no longer built: {}", why.trim_end_matches('.'))),
        Ok(built) if built.len() != saved.len() => Some(format!("beads: {} saved, {} rebuilt", saved.len(), built.len())),
        Ok(built) => {
            let boxed = |b: &ModelBody| b.body.exact_bounds().ok();
            // (beads with no box read are compared as if they lay together)
            let off = |a: &Option<Aabb3>, b: &Option<Aabb3>| match (a, b) {
                (Some(a), Some(b)) => [(a.min, b.min), (a.max, b.max)]
                    .into_iter()
                    .flat_map(|(a, b)| [a.x - b.x, a.y - b.y, a.z - b.z])
                    .fold(0.0, |most: f64, by| most.max(by.abs())),
                _ => 0.0,
            };
            // each saved one takes one rebuilt one that is the same; only those in one place are compared
            let mut left: Vec<(&ModelBody, Option<Aabb3>)> = built.iter().map(|b| (b, boxed(b))).collect();
            let mut lost = Vec::new();
            for saved in saved {
                let at = boxed(saved);
                let same = left.iter().position(|(built, its)| off(&at, its) <= ONE_PLACE_MM && difference(saved, Some(built)).is_none());
                match same {
                    Some(k) => drop(left.remove(k)),
                    None => lost.push((saved, at)),
                }
            }
            // what is left over is told against the nearest
            lost.into_iter().find_map(|(saved, at)| {
                let (k, _) = left.iter().enumerate().min_by(|(_, (_, a)), (_, (_, b))| off(&at, a).total_cmp(&off(&at, b)))?;
                let (built, _) = left.remove(k);
                difference(saved, Some(built))
            })
        }
    }
}

/// The beads of `weld` as its file keeps them, where this build makes others (`built`) on the same parts (`now`): they
/// stay, as a body that came out differently does ([`crate::cmd::open_saved_model`]). Where its parts are others now, or one
/// came near it, this build's take their place, which is told. Compared without the lock.
fn kept_as_saved(shared: &Mutex<WeldBeads>, weld: &Stale, built: &Result<Vec<ModelBody>, String>, now: &ModelState) -> Option<Saved> {
    let held = shared.lock().ok()?.built.get(&weld.id).filter(|b| b.as_saved.is_some() && b.settings == weld.settings).cloned()?;
    let saved = held.as_saved.clone()?;
    if weld.as_rebuilt || cut_short() {
        return None;
    }
    let same_parts = saved.same_parts(now);
    // (only shown elsewhere the saved ones come back with the parts; one that does not build now is told as such)
    if !same_parts && (weld.shown_elsewhere || built.is_err()) {
        return None;
    }
    let why = beads_differ(held.beads.as_deref().ok()?, built)?;
    Some(if same_parts { Saved::Stays(Box::new(Built { as_saved: Some(AsSaved { why: Some(why), ..saved }), ..held })) } else { Saved::Goes(why) })
}

/// What becomes of beads kept as another build saved them ([`kept_as_saved`]).
enum Saved {
    /// They stay, with how this build's differ.
    Stays(Box<Built>),
    /// This build's take their place: how those differ.
    Goes(String),
}

impl Built {
    /// Whether what [`Built::elsewhere`] tells still holds with the features left out that `key` stands for.
    fn told_still(&self, key: u64) -> bool {
        self.elsewhere.as_ref().is_none_or(|(then, told)| told.is_none() || *then == key)
    }

    /// How many of its beads, the last ones, join nothing: all of them where the weld does not build now and they are
    /// its last good ones, else the marks of its spots with no sheet under them.
    fn lost(&self) -> usize {
        let laid = self.beads.as_ref().map_or(0, Vec::len);
        if self.failed.is_some() { laid } else { spots_alone(&self.notices).min(laid) }
    }

    /// Whether some of its spots find no sheet and the others join theirs.
    fn partly(&self) -> bool {
        self.lost() > 0 && !self.good().is_empty()
    }

    /// Its beads without the [`Built::lost`] ones.
    fn good(&self) -> &[ModelBody] {
        let beads = self.beads.as_deref().unwrap_or_default();
        beads.get(..beads.len().saturating_sub(self.lost())).unwrap_or_default()
    }

    /// Why the weld does not build where it was last tried: the builder's refusal, or that spots of it find no
    /// sheet: each is drawn as its mark, and a weld with no other spot counts as not built (WW3).
    fn refused(&self) -> Option<String> {
        let alone = || self.notices.iter().find(|n| matches!(n, WeldNotice::SpotJoinsNothing { .. })).and_then(WeldNotice::text);
        self.failed.clone().or_else(|| self.beads.as_ref().err().cloned()).or_else(alone)
    }
}

/// How many spots of the weld its builder told `notices` of find no sheet under them: its last beads are their marks.
fn spots_alone(notices: &[WeldNotice]) -> usize {
    notices.iter().map(|n| if let WeldNotice::SpotJoinsNothing { count } = n { *count } else { 0 }).sum()
}

/// `notices`, told of a weld laid as `beads`, with its spots that find no sheet left out for `why`, each by its number:
/// they are hidden, and the weld's symbols and its count of spots are of the others.
fn spots_left_out(beads: &[&Body], notices: &[WeldNotice], why: &str) -> Vec<WeldNotice> {
    let marks = beads.get(beads.len().saturating_sub(spots_alone(notices))..).unwrap_or_default();
    let hidden = solidcraft_doc::weld_build::spots_marked(marks, notices).into_iter();
    let told = notices.iter().filter(|n| !matches!(n, WeldNotice::SpotJoinsNothing { .. })).cloned();
    told.chain(hidden.map(|spot| WeldNotice::SpotLeftOut { spot, why: why.to_owned() })).collect()
}

/// That `count` spots of a weld are hidden, the others not, and `why` ([`Session::weld_put_aside`]'s words).
pub(crate) fn spots_hidden(count: usize, why: &str) -> String {
    format!("{count} spot(s) are hidden: {why}")
}

/// Of a weld that did not build when it was tried: the features the design left out then
/// ([`solidcraft_doc::weld_follow::left_out_key`]), and why it is put aside with one of them, if it is.
/// Of one that did ([`Built::elsewhere`]): the same, and that it lies on another part for one of them, if it does.
type Tried = Option<(u64, Option<String>)>;

/// What tells a weld put aside with a part whose feature is suppressed or rolled back from one whose joint is gone,
/// as `weld.status` tells them: the design, and its world with those features back in it, worked out once and only
/// where a weld that does not build has lost no pick.
struct LeftOut {
    key: u64,
    doc: Arc<Document>,
    flat: BTreeMap<String, String>,
    moves: BTreeMap<u64, Mat>,
    /// Taken when `whole` is worked out; none where nothing is left out.
    model: Mutex<Option<solidcraft_doc::Model>>,
    whole: std::sync::OnceLock<Option<ModelState>>,
}

impl LeftOut {
    fn of(s: &Session, key: u64) -> Self {
        Self {
            key,
            doc: s.doc.clone(),
            flat: s.flat_sheets(),
            moves: s.uncaptured_moves().into_owned(),
            model: Mutex::new((key != 0).then(|| s.model.clone())),
            whole: std::sync::OnceLock::new(),
        }
    }

    /// The weld of `settings`, just built on `now` as `beads`, which touch the parts `touches`: why it is put aside,
    /// and whether it lies on another part.
    fn tried(
        &self,
        settings: &WeldSettings,
        beads: &(Result<Vec<ModelBody>, String>, Arc<[WeldNotice]>),
        touches: &BTreeSet<String>,
        now: &ModelState,
    ) -> [Tried; 2] {
        if beads.0.is_err() || spots_alone(&beads.1) > 0 {
            return [Some((self.key, self.why(settings, now))), None];
        }
        if self.key == 0 || touches.is_empty() || !names_one_part(settings) {
            return [None, None];
        }
        let told = self.whole().and_then(|whole| on_another(&self.doc, settings, touches, now, whole));
        [None, Some((self.key, told))]
    }

    /// The design's world with the left out features back in it.
    fn whole(&self) -> Option<&ModelState> {
        let whole = self.whole.get_or_init(|| {
            let model = self.model.lock().ok()?.take()?;
            world_with_left_out(&self.doc, model, &self.moves)
        });
        whole.as_ref()
    }

    fn why(&self, settings: &WeldSettings, now: &ModelState) -> Option<String> {
        if self.key == 0 {
            return None;
        }
        if let Err(why) = solidcraft_doc::weld_follow::picks_found(&self.doc, settings, now) {
            return why;
        }
        weld_left_out(&self.doc, &self.flat, settings, now, self.whole()?)
    }
}

/// Whether the picks of a weld name one part, so that it finds the other by contact.
pub(crate) fn names_one_part(settings: &WeldSettings) -> bool {
    let named: BTreeSet<&str> = settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
    named.len() == 1
}

/// [`Session::weld_on_another`] in `doc`, of a weld whose beads touch the parts `here` on `now`.
fn on_another(doc: &Document, settings: &WeldSettings, here: &BTreeSet<String>, now: &ModelState, whole: &ModelState) -> Option<String> {
    let there = touched(settings, whole, &Ok(named("", settings, build(settings, whole).ok()?.0)));
    let part = here.difference(&there).next()?;
    let gone: BTreeSet<String> = there.iter().filter(|name| now.body(name).is_none()).cloned().collect();
    let why = solidcraft_doc::weld_follow::left_out_contact(doc, now, parts_of(whole, &gone))?;
    Some(format!("it lies on part `{part}` now, and on another one with every feature back: {why}"))
}

/// [`Session::world_with_left_out`] of `doc`, evaluated on `model`, with `moves` not captured yet.
fn world_with_left_out(doc: &Document, mut model: solidcraft_doc::Model, moves: &BTreeMap<u64, Mat>) -> Option<ModelState> {
    let mut doc = doc.clone();
    doc.marker = None;
    for f in &mut doc.features {
        f.suppressed = false;
    }
    model.evaluate(&doc);
    let state = model.state();
    let flat = solidcraft_doc::weld_follow::flat_sheets(&doc.features, None, &state);
    if !flat.is_empty() {
        for sheet in flat.keys() {
            let component = state.body(sheet).map_or(0, |b| doc.model_body_component(b));
            let refold = solidcraft_doc::FeatureKind::SheetUnfold { body: Some(sheet.into()), refold: true, fixed: None };
            doc.add_feature_in(refold, None, component).ok()?;
        }
        model.evaluate(&doc);
    }
    // (a left out Capture Position puts its parts where it has them: the design holds them where they are now)
    for o in &mut doc.occurrences {
        if let Some(there) = model.resolved_occurrences().get(&o.id) {
            o.transform = *there;
        }
    }
    let mut placed = solidcraft_doc::PlacedBodies::default();
    solidcraft_doc::world_state_moved_reusing_keeping_forms(&doc, &model.state(), moves, &mut placed).ok()
}

/// [`Session::weld_left_out`] in `doc`, its sheets `flat` unfolded.
fn weld_left_out(doc: &Document, flat: &BTreeMap<String, String>, settings: &WeldSettings, now: &ModelState, whole: &ModelState) -> Option<String> {
    use solidcraft_doc::weld_follow::{flat_part, left_out_contact, left_out_move};
    let (beads, told) = build(settings, whole).ok()?;
    // (a spot that finds no sheet there either has really lost it)
    if spots_alone(&told) > 0 {
        return None;
    }
    let mut on = touched(settings, whole, &Ok(named("", settings, beads)));
    let by_contact = on.iter().find_map(|part| flat_part(part, flat, whole)).or_else(|| left_out_contact(doc, now, parts_of(whole, &on)));
    by_contact.or_else(|| {
        // every part and face of it is there, but apart. (Built without the welds beside it, as it was on `whole`:
        // one that only those keep from building is no matter of a left out feature.)
        if build(settings, now).is_ok_and(|(_, told)| spots_alone(&told) == 0) {
            return None;
        }
        on.extend(settings.picks.values().flatten().filter_map(|p| p.body.clone()));
        left_out_move(doc, parts_of(whole, &on))
    })
}

/// The bodies of `model` named in `on`.
fn parts_of<'a>(model: &'a ModelState, on: &'a BTreeSet<String>) -> impl Iterator<Item = &'a ModelBody> {
    model.bodies.iter().filter(move |b| on.contains(&b.name))
}

/// Those of `points` still to be asked about at `part`, once the ones near a place well off it are told by that one: with
/// no face within `d` of a place, all within `d` of it lie on the same side of the part's skin. `None` where one lies in
/// the part or within `reach` of its faces. (A slanting tube's box holds a whole frame: 15 s for the bead round another
/// tube's foot, each place asked of the kernel.)
fn left_to_ask(part: &Body, mut points: Vec<Vec3>, reach: f64) -> Option<Vec<Vec3>> {
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel::PointClass;
    // (a bead of few edges is asked about in one call sooner; one close along a part is, after so many places)
    const MANY: usize = 100;
    const PLACES: usize = 8;
    for _ in 0..PLACES {
        if points.len() < MANY {
            break;
        }
        let Some((p, (d, _))) = points.first().and_then(|p| Some((*p, part.nearest_face(*p)?))) else { break };
        if d <= reach {
            return None;
        }
        match part.classify_point(p) {
            Ok(PointClass::Inside) => return None,
            Ok(PointClass::Outside) => points.retain(|q| (*q - p).len() >= d - reach),
            _ => break,
        }
    }
    Some(points)
}

/// The parts of `model` that the beads of a weld touch, by name, besides the parts its picks name:
/// every weld ties every part its beads touch (18 Dec), a spot picked on its top sheet the sheet
/// under it, a fillet the third part its bead runs onto. A part touches where a point along a
/// bead's edges lies within a built bead's accuracy of its faces or inside it: exact faces, no
/// meshes.
fn touched(settings: &WeldSettings, model: &ModelState, beads: &Result<Vec<ModelBody>, String>) -> BTreeSet<String> {
    let picked: BTreeSet<&str> = settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
    let Ok(beads) = beads else { return BTreeSet::new() };
    let reach = solidcraft_doc::weld_tolerance::ACCURACY;
    let mut out = BTreeSet::new();
    for bead in beads {
        let Ok(around) = bead.body.exact_bounds() else { continue };
        let points: Vec<Vec3> = (0..bead.body.edge_count())
            .filter_map(|e| bead.body.edge_curve(e))
            .flat_map(|c| {
                let span = c.interval();
                let (a, b) = (span[0], span[1]);
                [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().filter_map(move |s| c.point(a + s * (b - a)))
            })
            .collect();
        for part in &model.bodies {
            if out.contains(&part.name) || picked.contains(part.name.as_str()) || part.body.exact_bounds().is_ok_and(|b| apart(&b, &around, reach)) {
                continue;
            }
            // (a place outside a part's box is on no face of it nor in it; the kernel reads the part once for all the others)
            let room = part.body.exact_bounds().ok().map(|b| b.inflated(2.0 * reach));
            let near: Vec<Vec3> = points.iter().copied().filter(|p| room.is_none_or(|b| b.contains(*p))).collect();
            let Some(near) = left_to_ask(&part.body, near, reach) else {
                out.insert(part.name.clone());
                continue;
            };
            if near.is_empty() {
                continue;
            }
            let on_a_face = part
                .body
                .points_within_faces(&near, reach)
                .map_or_else(|_| near.iter().any(|p| part.body.face_and_dist_at(*p, reach).is_some()), |on| on.contains(&true));
            let inside = |class: &solidcraft_kernel::PointClass| *class == solidcraft_kernel::PointClass::Inside;
            // (one place that cannot be told fails them all: then each by itself)
            let in_it = || match part.body.classify_points(&near) {
                Ok(classes) => classes.iter().any(inside),
                Err(_) => near.iter().any(|p| part.body.classify_point(*p).is_ok_and(|class| inside(&class))),
            };
            if on_a_face || in_it() {
                out.insert(part.name.clone());
            }
        }
    }
    out
}

/// The parts of `world` the weld of `settings` joins, each with whether it was found, not picked (W40): the
/// picked ones first, then the ones its beads touch (`touches`, [`touched`]). The point a From/To starts
/// at picks no part.
fn members(settings: &WeldSettings, touches: &BTreeSet<String>, world: &ModelState) -> Vec<(String, bool)> {
    let on = |start: bool| {
        let groups = settings.picks.iter().filter(move |(group, _)| (group.as_str() == "start") == start);
        groups.flat_map(|(_, picks)| picks).filter_map(|pick| pick.body.as_ref())
    };
    let mut out: Vec<(String, bool)> = Vec::new();
    for (part, found) in on(false).map(|part| (part, false)).chain(on(true).chain(touches).map(|part| (part, true))) {
        if world.body(part).is_some() && !out.iter().any(|(name, _)| name == part) {
            out.push((part.clone(), found));
        }
    }
    out
}

/// The parts of `world` the `beads` of a weld of `settings` lie on that it is not picked on: the Weld
/// panel tells them as found (W40). For a thread of its own, like the preview.
pub fn weld_found_parts(settings: &WeldSettings, beads: &[Body], world: &ModelState) -> Vec<String> {
    let touches = touched(settings, world, &Ok(named("", settings, beads.to_vec())));
    members(settings, &touches, world).into_iter().filter(|(_, found)| *found).map(|(part, _)| part).collect()
}

/// How many later worlds a weld's beads remember as untouched ([`Built::seen`]).
const SEEN_WORLDS: usize = 4;

/// How far clear of a weld, its parts and its beads a changed part must stay for the weld to be
/// kept as built: twice the reach joints are found within, room for every part a builder looks
/// at beside its picks.
const CLEAR_MM: f64 = 2.0 * solidcraft_doc::weld_joints::DEFAULT_REACH_MM;

/// An edit that did not wait for the welds' beads ([`Session::weld_ties_can_wait`]).
#[derive(Default)]
pub(crate) struct LateTies {
    /// The model from before it, to tie the welds to if its joints move a part.
    pub(crate) from: Option<Arc<ModelState>>,
    /// The commands running, one inside the other.
    pub(crate) running: u32,
    /// A copy that only finds out whether its edits need the beads ([`Session::edits_wait_for_weld_beads`]): it builds
    /// none, and says so in `wanted`, as do the copies made of it.
    pub(crate) probe: bool,
    wanted: Arc<std::sync::atomic::AtomicBool>,
}

impl LateTies {
    pub(crate) fn want(&self) {
        self.wanted.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    fn wanted(&self) -> bool {
        self.wanted.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn probe() -> Self {
        Self { probe: true, ..Self::default() }
    }

    /// Those of a copy: one of a copy that builds no bead builds none either.
    pub(crate) fn of_copy(&self) -> Self {
        if self.probe { Self { wanted: self.wanted.clone(), ..Self::probe() } } else { Self::default() }
    }
}

/// Whether `built` still holds the beads of its weld on the model `now`: built on it, or on one
/// where every part that changed since (moved, edited, added, removed) stands more than
/// [`CLEAR_MM`] clear of the weld's parts, its fixed points and its beads. Moving one part then
/// builds again only the welds near it (weld playground 4d: a move built every weld again).
fn untouched(built: &Built, now: &Arc<ModelState>) -> bool {
    if Arc::ptr_eq(&built.model, now) {
        return true;
    }
    if !solidcraft_doc::weld_path::same_float_path(&built.settings, &built.model, now) {
        return false;
    }
    let changed = changed(&built.model, now);
    if changed.is_empty() {
        return true;
    }
    let Some(region) = &built.region else { return false };
    changed.iter().all(|c| clear(&c.body, region))
}

/// The bodies that changed from `before` to `now` (moved, edited, added, removed): each as it is
/// now, or as it was where it is gone.
fn changed<'a>(before: &'a ModelState, now: &'a ModelState) -> Vec<&'a ModelBody> {
    // (by name once: asked for every weld after every change)
    let (was, is) = (before.bodies_by_name(), now.bodies_by_name());
    now.bodies
        .iter()
        .filter(|b| was.get(b.name.as_str()).is_none_or(|old| !old.body.same_shape(&b.body)))
        .chain(before.bodies.iter().filter(|b| is.get(b.name.as_str()).is_none_or(|new| !new.body.same_shape(&b.body))))
        .collect()
}

/// Whether `body` stands more than [`CLEAR_MM`] clear of every box of `region`.
fn clear(body: &Body, region: &[Aabb3]) -> bool {
    body.exact_bounds().ok().is_some_and(|c| region.iter().all(|r| apart(r, &c, CLEAR_MM)))
}

/// `built` carried to `now` (#24180, a weldment moved as one): where every part its weld names
/// moved by one rigid motion ([`solidcraft_doc::weld_beads::carried_motion`]) and every other part
/// that changed stands clear of the weld both where it stood and where it goes, its beads moved
/// by that motion, with no build. `None`: build it.
fn carry(built: &Built, now: &Arc<ModelState>, standard: Option<[u8; 3]>) -> Option<Built> {
    let m = solidcraft_doc::weld_beads::carried_motion(&built.settings, &built.model, now)?;
    let (Some(was), Ok(beads)) = (&built.region, &built.beads) else { return None };
    let region: Vec<Aabb3> = was.iter().map(|r| moved_box(r, &m)).collect();
    let parts: BTreeSet<&str> = built.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
    let others = changed(&built.model, now);
    if !others.iter().filter(|b| !parts.contains(b.name.as_str())).all(|b| clear(&b.body, was) && clear(&b.body, &region)) {
        return None;
    }
    // a part the beads lay on that no pick names and the move left standing (SY20: the plate
    // under a moved web, the pick an edge of the web): the beads no longer meet it, built again
    let changed_names: BTreeSet<&str> = others.iter().map(|b| b.name.as_str()).collect();
    let bead_boxes: Vec<Aabb3> = beads.iter().filter_map(|b| b.body.exact_bounds().ok()).collect();
    let left_standing = |b: &&ModelBody| !parts.contains(b.name.as_str()) && !changed_names.contains(b.name.as_str());
    // nor may one stand where the beads go: a build says that they run into it (#24180 W60)
    let bead_boxes: Vec<Aabb3> = bead_boxes.iter().flat_map(|b| [*b, moved_box(b, &m)]).collect();
    if now.bodies.iter().filter(left_standing).any(|b| b.body.exact_bounds().ok().is_none_or(|c| bead_boxes.iter().any(|r| !apart(r, &c, 0.0)))) {
        return None;
    }
    // (one that did not build may fit again where it goes: built there, not carried on as refused)
    if built.failed.is_some() && now.bodies.iter().filter(left_standing).any(|b| !clear(&b.body, &region)) {
        return None;
    }
    let moved = |b: &ModelBody| {
        solidcraft_kernel::place_matrix(&b.body, m)
            .ok()
            .map(|body| ModelBody::new(b.name.clone(), body.with_color(shown_colour(&built.settings, standard)), 0).drawn_from(b, &m))
    };
    let beads = beads.iter().map(moved).collect::<Option<Vec<_>>>()?;
    let course = built.course.as_ref().map(|c| {
        let run = c.run.as_ref().map(|run| {
            let up = apply_point(&m, run.up) - apply_point(&m, Vec3::ZERO);
            cad_geom::strip::Course { path: run.path.iter().map(|p| apply_point(&m, *p)).collect(), up, half: run.half }
        });
        Arc::new(Course { run, rows: c.rows, parts: fused_into(&built.settings, now) })
    });
    let mut carried = Built {
        model: now.clone(),
        settings: built.settings.clone(),
        over: built.over.clone(),
        inches: built.inches,
        name: built.name.clone(),
        beads: Ok(beads),
        notices: spots_between::carried(&built.notices, &m),
        failed: built.failed.clone(),
        course,
        as_saved: built.as_saved.as_ref().map(|saved| AsSaved { on: now.clone(), region: region.clone(), why: saved.why.clone() }),
        region: Some(region),
        seen: Vec::new(),
        touches: built.touches.clone(),
        elsewhere: built.elsewhere.clone(),
    };
    carried.notices = carried.notices.iter().map(|told| places_told::moved(told, &m)).collect();
    Some(carried)
}

/// The path a weld's texture runs along, for a weld whose bead is several bodies and lengths of one
/// run, a seam's, and for the fill of a box corner's relief, whose faces have no long sides. None
/// for the others, whose beads tell it themselves ([`strips`]).
fn run_of(settings: &WeldSettings, model: &ModelState) -> Option<cad_geom::strip::Course> {
    let parts: Vec<(&str, &Body)> = model.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let (path, up, half) = if settings.weld_type == "seam" {
        let (path, up) = solidcraft_doc::weld_build::seam_run(settings, &parts)?;
        (path, up, settings.size.get("w")? / 2.0)
    } else {
        solidcraft_doc::weld_build::relief_run(settings, &parts)?
    };
    Some(cad_geom::strip::Course { path: path.into_iter().map(Vec3::from).collect(), up: up.into(), half })
}

/// The [`Course`] of the weld `settings` on `model`; none where its beads tell all of it themselves.
fn course(settings: &WeldSettings, model: &ModelState) -> Option<Arc<Course>> {
    let (run, parts) = (run_of(settings, model), fused_into(settings, model));
    let rows = settings.weld_type == "surfacing";
    (run.is_some() || rows || !parts.is_empty()).then(|| Arc::new(Course { run, rows, parts }))
}

/// The parts of `model` the root of the fillet `settings` may lie in, each with its box: those at
/// its picks and beside them. Empty for a weld with no penetration given (s).
fn fused_into(settings: &WeldSettings, model: &ModelState) -> Vec<(Aabb3, Body)> {
    if settings.weld_type != "fillet" || !settings.size.contains_key("s") {
        return Vec::new();
    }
    let picked: BTreeSet<&str> = settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
    let boxed: Vec<(&ModelBody, Aabb3)> = model.bodies.iter().filter_map(|b| Some((b, b.body.exact_bounds().ok()?))).collect();
    let own: Vec<Aabb3> = boxed.iter().filter(|(b, _)| picked.contains(b.name.as_str())).map(|(_, bounds)| *bounds).collect();
    boxed.into_iter().filter(|(_, bounds)| own.iter().any(|o| !apart(o, bounds, CLEAR_MM))).map(|(b, bounds)| (bounds, b.body.clone())).collect()
}

/// The thickness of a solid that reads as sheet (read from STEP, or modelled), as Recognize measures it:
/// one thickness all over, and either bent out of a flat sheet, or thinner than the `legs` every fillet
/// opens with, which no part needs longer than it is thick. A thick plate, a tube of thick wall and a
/// machined part are no sheet.
pub fn sheet_solid(b: &ModelBody, legs: f64) -> Option<f64> {
    // (a thick plate is told by its faces: measuring it is a kernel boolean or two a face)
    if b.is_surface() || solidcraft_doc::flat_and_thick(b, legs) {
        return None;
    }
    let read = solidcraft_doc::measure_sheet_body(b, None, &[], &solidcraft_doc::IDENTITY).ok()?;
    (read.folded || read.thickness < legs).then_some(read.thickness)
}

/// The bodies of `model` that do not stand clear of every box of `region`, by name.
fn near<'a>(model: &'a ModelState, region: &[Aabb3]) -> BTreeSet<&'a str> {
    model.bodies.iter().filter(|b| !clear(&b.body, region)).map(|b| b.name.as_str()).collect()
}

/// The box round box `b` moved by `m`.
fn moved_box(b: &Aabb3, m: &Mat) -> Aabb3 {
    let mut out = Aabb3::EMPTY;
    for x in [b.min.x, b.max.x] {
        for y in [b.min.y, b.max.y] {
            for z in [b.min.z, b.max.z] {
                out.add(apply_point(m, Vec3::new(x, y, z)));
            }
        }
    }
    out
}

/// The boxes a weld of `settings` with `beads` takes on `model`: each picked part's, each fixed
/// point, each bead's. `None` when one cannot be measured, or there is none. Measured once per
/// build: asked on every change, the beads' exact boxes held the window thread (weld playground
/// 4d: 560 boxes, 771 ms, after one part moved).
fn region(settings: &WeldSettings, model: &ModelState, beads: &Result<Vec<ModelBody>, String>) -> Option<Vec<Aabb3>> {
    let bounds = |b: &Body| b.exact_bounds().ok();
    let mut region = Vec::new();
    for pick in settings.picks.values().flatten() {
        match (&pick.body, pick.point) {
            (Some(name), _) => region.push(model.body(name).and_then(|b| bounds(&b.body))?),
            (None, Some(p)) => region.push(Aabb3 { min: p.into(), max: p.into() }),
            (None, None) => return None,
        }
    }
    // the parts it runs from and to (W32); one that is gone may come back anywhere
    let anywhere = Aabb3 { min: Vec3::new(-1e9, -1e9, -1e9), max: Vec3::new(1e9, 1e9, 1e9) };
    for name in settings.limits.iter().flat_map(|limits| limits.bodies()) {
        region.push(model.body(name).map_or(Some(anywhere), |b| bounds(&b.body))?);
    }
    for bead in beads.iter().flatten() {
        region.push(bounds(&bead.body)?);
    }
    (!region.is_empty()).then_some(region)
}

/// Whether a weld of `settings` runs along a joint of parts: a spot, a plug, a stud or a weld along a sketch does not, and
/// is never found on another's joint ([`solidcraft_doc::weld_build::laid_runs`]).
fn runs_on_parts(settings: &WeldSettings) -> bool {
    settings.path.is_none() && matches!(settings.weld_type.as_str(), "fillet" | "butt" | "edge" | "seam")
}

/// Whether a weld of `settings` on `world` may lie along the same joint as beads with these `boxes`, whichever edge or
/// faces of it either was picked by: a part it is picked on stands at them. (Yes where a part of it is gone: it may
/// build on the others.)
fn may_share_run(settings: &WeldSettings, boxes: &[Aabb3], world: &ModelState) -> bool {
    let at_them = |part: &Aabb3| boxes.iter().any(|b| !apart(part, b, CLEAR_MM));
    runs_on_parts(settings) && region(settings, world, &Ok(Vec::new())).is_none_or(|parts| parts.iter().any(at_them))
}

/// Whether `region`, read from a file nothing vouches for, can be what [`region`] measured: the corners of each part
/// the weld of `settings` is picked on, and of each of its `beads`, lie in one box of it. One that says
/// less would keep the beads as good with their part moved away. (By the corners: measuring the exact boxes again
/// would hold the window thread.)
fn covers(region: &[Aabb3], settings: &WeldSettings, model: &ModelState, beads: &[ModelBody]) -> bool {
    let picked = settings.picks.values().flatten().filter_map(|pick| pick.body.as_deref());
    let mut picked = picked.chain(settings.limits.iter().flat_map(|limits| limits.bodies()).filter(|name| model.body(name).is_some()));
    let in_one = |body: &Body| {
        let corners: Vec<Vec3> = (0..body.vertex_count()).filter_map(|i| body.vertex_point(i)).collect();
        let reach = solidcraft_doc::weld_tolerance::ACCURACY;
        region.iter().any(|r| corners.iter().all(|&p| !apart(r, &Aabb3 { min: p, max: p }, reach)))
    };
    picked.all(|name| model.body(name).is_some_and(|part| in_one(&part.body))) && beads.iter().all(|bead| in_one(&bead.body))
}

/// Whether a stud of the one of two stud `welds`, its beads in `boxes`, may stand over one of the other, whose beads are `there`:
/// what is melted under a nut does not reach its sides, but lies within its foot.
fn feet_near(boxes: &[Aabb3], there: &[Body], welds: [&WeldSettings; 2]) -> bool {
    let reach = welds.iter().filter_map(|s| s.size.get("d")).sum::<f64>() / 2.0;
    there.iter().filter_map(|bead| bead.exact_bounds().ok()).any(|c| boxes.iter().any(|b| !apart(b, &c, reach)))
}

/// Whether boxes `a` and `b` stand more than `gap` apart along some axis (false for a box that is
/// not finite).
fn apart(a: &Aabb3, b: &Aabb3, gap: f64) -> bool {
    a.min.x > b.max.x + gap
        || b.min.x > a.max.x + gap
        || a.min.y > b.max.y + gap
        || b.min.y > a.max.y + gap
        || a.min.z > b.max.z + gap
        || b.min.z > a.max.z + gap
}

/// How many bead points on a part left standing a carried weld watches, about: enough to see a gap
/// open anywhere along a run, few enough to measure at every step of a drag.
const TOES: usize = 32;

/// How far a point lies from a part's display mesh (`Mesh::nearest`, held without naming the
/// kernel's type: app crates add no path into solidcore).
type Distance = Box<dyn Fn(Vec3) -> f64 + Send + Sync>;

/// A shown weld that a move of some of its parts carries along (weld playground 4f): its beads as
/// last built, drawn moved with the parts, and what tells whether they still meet the parts the
/// move leaves standing.
pub struct CarriedWeld {
    pub beads: Vec<ModelBody>,
    /// Per part left standing: how far points lie from it, and the bead points on it with how far
    /// each lies from it before the move.
    standing: Vec<(Distance, Vec<(Vec3, f64)>)>,
    /// How much further from a part left standing a bead point may go: the weld's gap tolerance.
    gap: f64,
}

impl CarriedWeld {
    /// Whether the beads moved by `motion` still meet the parts left standing: no bead point on
    /// one of them goes more than the weld's gap tolerance further from it (or into it).
    /// Measured on the display meshes: a preview's colour, never the weld's build.
    pub fn fits(&self, motion: &Mat) -> bool {
        self.standing.iter().all(|(part, toes)| toes.iter().all(|(p, rest)| part(apply_point(motion, *p)) - rest <= self.gap))
    }
}

/// The gap past which a weld of `settings` joining `parts` is outside its tolerance: the silent
/// band of its standard (Q135, Q190), or the user's own; infinite where none applies.
fn gap_tolerance(settings: &WeldSettings, parts: &[&ModelBody]) -> f64 {
    use solidcraft_doc::weld_tolerance::{Deviation, Joint, Sizes};
    // (a weld over a contact area is built where its parts touch, as its builder reads that)
    if settings.weld_type == "interface" {
        return solidcraft_doc::weld_build::TOUCH;
    }
    // shortcut: a tack takes a fillet's band and a laser or beam process (ISO 4063 51, 52) a
    // fusion weld's, whatever joint the builder finds; read the builder's joint when it reports one
    let beam = settings.process.as_deref().is_some_and(|p| p.starts_with("51") || p.starts_with("52"));
    let joint = match settings.weld_type.as_str() {
        "fillet" | "tack" => Joint::Fillet,
        "butt" => Joint::Butt,
        "edge" => Joint::Edge,
        "plug" => Joint::Plug,
        "spot" | "seam" if beam => Joint::Fusion,
        "spot" | "seam" => Joint::Resistance,
        "stud" => Joint::Stud,
        _ => Joint::Surfacing,
    };
    // shortcut: t is the thinnest part's thinnest box side, not its measured wall (a tube's
    // diameter); read the builder's thickness when the bead build reports it
    let t = parts
        .iter()
        .map(|b| {
            let bb = b.mesh_bounds();
            (bb.max.x - bb.min.x).min(bb.max.y - bb.min.y).min(bb.max.z - bb.min.z)
        })
        .fold(f64::INFINITY, f64::min);
    let a = solidcraft_doc::weld_build::fillet_throat(settings);
    let sizes = Sizes { t: if t.is_finite() { t } else { 0.0 }, a, ..Sizes::default() };
    let level = solidcraft_doc::weld_build::level(settings);
    settings.tolerance(joint, Deviation::Gap, sizes, level).map_or(f64::INFINITY, |band| band.silent)
}

/// `text`, a weld builder's message with its lengths in mm ("legs of 12.50 mm"), with each length
/// in `unit`, of `mm_per_unit` mm, rounded to as many more places as the unit is larger (item 18,
/// 18 Dec: messages in the design's unit). Unchanged in mm; areas and rates ("mm²", "mm/s") are
/// left as they are. Two lengths told with one unit ("1.00 to 2.00 mm") both turn, when written to
/// as many places.
pub fn in_unit(text: &str, unit: &str, mm_per_unit: f64) -> String {
    if unit == "mm" || !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return text.to_owned();
    }
    // one more place per tenfold (an inch's 25.4 mm: one)
    let more = [1.0, 2.0, 3.0, 4.0].iter().filter(|&&p| mm_per_unit >= 10f64.det_powf(p - 0.5)).count();
    let places = |number: &str| number.split_once('.').map_or(0, |(_, f)| f.len());
    let turned = |number: &str, mm: f64| format!("{:.*}", places(number) + more, mm / mm_per_unit);
    // the number `text` ends with: where it begins, and its mm
    let last = |text: &str| -> Option<(usize, f64)> {
        let (i, _) = text.char_indices().rev().take_while(|(_, c)| c.is_ascii_digit() || *c == '.').last()?;
        text[i..].parse().ok().map(|mm| (i, mm))
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(" mm") {
        let (before, after) = rest.split_at(at);
        let tail = &after[" mm".len()..];
        let length = last(before);
        let alone = tail.chars().next().is_none_or(|c| !c.is_alphanumeric() && !matches!(c, '²' | '³' | '/'));
        match length.filter(|_| alone) {
            Some((i, mm)) => {
                let (head, number) = before.split_at(i);
                // (the first of two lengths, which has no unit of its own)
                let first = [" to ", " and ", " and z2 "].iter().find_map(|join| {
                    let (start, own) = head.strip_suffix(join).and_then(last)?;
                    let end = head.len() - join.len();
                    (places(&head[start..end]) == places(number)).then_some((start, end, own))
                });
                match first {
                    Some((start, end, own)) => {
                        out.push_str(&head[..start]);
                        out.push_str(&turned(&head[start..end], own));
                        out.push_str(&head[end..]);
                    }
                    None => out.push_str(head),
                }
                out.push_str(&format!("{} {unit}", turned(number, mm)));
            }
            None => {
                out.push_str(before);
                out.push_str(" mm");
            }
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// Whether `doc` is in inches or feet ([`WeldSettings::inches`]).
pub(crate) fn in_inches(doc: &Document) -> bool {
    let unit = solidcraft_doc::expr::unit_info(solidcraft_doc::expr::length_unit_or_mm(&doc.units));
    unit.is_some_and(|(_, mm)| solidcraft_doc::weld_tolerance::in_inches(mm))
}

/// The bead bodies of `settings` among the bodies of `world` (by name), a floating weld's along
/// its sketch there, with what the builder told of them, or why none.
fn build(settings: &WeldSettings, world: &ModelState) -> Result<(Vec<Body>, Arc<[WeldNotice]>), String> {
    if settings.path.is_some() {
        return built(settings, world).map(|built| (built.bodies, built.notices.into())).map_err(|e| e.to_string());
    }
    // a placed weld is found again by its picks' names, as weld.status finds it, so the beads
    // drawn and converted are those of the parts as they are now (SY20, SY21)
    use solidcraft_doc::weld_follow::{WeldStatus, follow_weld, on_sketches};
    let settings = &*on_sketches(settings, world);
    let parts: Vec<&ModelBody> = world.bodies.iter().collect();
    let followed = follow_weld(&solidcraft_doc::weld_follow::with_planes(settings, world), &parts);
    match (followed.status, followed.built) {
        (WeldStatus::Built, Some(built)) => Ok((built.bodies, built.notices.into())),
        (WeldStatus::Lost(why) | WeldStatus::Failed(why) | WeldStatus::Suppressed(why), _) => Err(why),
        (WeldStatus::NoLongerFits { why, .. } | WeldStatus::Ambiguous { why, .. }, _) => Err(why),
        (WeldStatus::Built, None) => Err("it has no bead".into()),
    }
}

/// [`build`] as the view keeps it: the beads named after weld `name`, and the builder's notices
/// (none when it does not build).
fn build_named(settings: &WeldSettings, world: &ModelState, name: &str) -> (Result<Vec<ModelBody>, String>, Arc<[WeldNotice]>) {
    match build(settings, world) {
        Ok((beads, notices)) => (Ok(named(name, settings, beads)), notices),
        Err(why) => (Err(why), Arc::from([])),
    }
}

/// The weld `settings` describe built on `world`: a floating weld along its sketch path there
/// (T79), any other among its bodies.
fn built(settings: &WeldSettings, world: &ModelState) -> Result<BuiltWeld, WeldBuildRefusal> {
    if settings.path.is_some() {
        return solidcraft_doc::weld_path::build_floating(settings, world);
    }
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    if settings.limits.is_none() {
        return solidcraft_doc::weld_build::build_weld(settings, &parts);
    }
    solidcraft_doc::weld_follow::with_limits(&mut settings.clone(), world, |s| solidcraft_doc::weld_build::build_weld(s, &parts))
}

/// The beads of `settings` on the model `world` (the slow half of [`Session::weld_preview`], which
/// may run off the window thread).
pub fn build_weld_preview(settings: &WeldSettings, world: &ModelState) -> Result<Vec<Body>, String> {
    build_weld_preview_noted(settings, world).map(|(beads, _)| beads)
}

/// [`build_weld_preview`] with what the weld tool tells the user about the weld that built (a
/// size that did not fit and was made smaller, say), in words.
pub fn build_weld_preview_noted(settings: &WeldSettings, world: &ModelState) -> Result<(Vec<Body>, Vec<String>), String> {
    built(settings, world)
        .map(|built| {
            let notes = settings.notices_in_words(&built.notices);
            (built.bodies, notes)
        })
        .map_err(|e| e.to_string())
}

/// `built` with the display mesh of each bead made here, off the window thread, and kept with the
/// solid: the preview, the placed bead and each recolouring are drawn from it, where each made its
/// own on the window thread. The beads stay the solids they are.
fn drawn_ahead(mut built: BuiltWeld) -> BuiltWeld {
    for bead in &mut built.bodies {
        *bead = bead.keeping_meshes();
        ModelBody::new(String::new(), bead.clone(), 0).make_drawn();
    }
    built
}

/// One of the welds a preview shows where a plate steps back ([`WeldPreview::steps`]).
#[derive(Clone)]
pub struct WeldStep {
    /// Its size, in words.
    pub size: String,
    settings: WeldSettings,
    beads: Vec<Body>,
    notices: Arc<[WeldNotice]>,
}

/// A weld's preview ([`build_weld_preview_saving`]).
#[derive(Clone, Default)]
pub struct WeldPreview {
    pub beads: Vec<Body>,
    /// The path their texture runs along, for a weld of several bodies ([`Session::weld_course`]).
    pub course: Option<Arc<Course>>,
    /// The builder's notices, as text.
    pub notes: Vec<String>,
    /// The builder's notices themselves, kept with the beads when they are placed
    /// ([`Session::keep_weld_preview`]).
    pub notices: Arc<[WeldNotice]>,
    /// The length of the weld's path where its builder tells it (6a, the panel's Length section).
    pub path_length: Option<f64>,
    /// Whether that path runs closed (a ring): the panel counts intermittent lengths round it.
    pub path_closes: bool,
    /// The lengths of each side's paths, the arrow side's first: one, or where its joints do not meet
    /// several in the order lengths are laid on them, each measured and counted anew (`path_length` is
    /// the longest). One list alone is both sides'.
    pub joint_paths: Vec<Vec<f64>>,
    /// The straight run a From/To is laid along, from the end its start is measured from (6a,
    /// the From/To drag arrows).
    pub path_run: Option<[[f64; 3]; 2]>,
    /// The same for a floating weld's path that turns: points along it, each with how far along it
    /// is (mm); empty for the others.
    pub path_course: Vec<(f64, [f64; 3])>,
    /// The lengths of an intermittent row in space, one entry per side built, with the run they
    /// are laid along from the end they are measured from (6d, picked and dragged in the view).
    pub sections: Vec<([[f64; 3]; 2], Vec<solidcraft_doc::weld_fillet::PlacedSection>)>,
    /// The path's corners the Weld panel draws to be clicked (pg2 W2): each one's point, how it
    /// turns (one of [`solidcraft_doc::weld::CORNERS`]), whether it can turn another way, and
    /// whether rounded is one of its ways (W128).
    pub corners: Vec<([f64; 3], &'static str, bool, bool)>,
    /// The welds it makes where a plate steps back at an end of the joint; none where it is one weld.
    pub steps: Vec<WeldStep>,
}

/// [`build_weld_preview_noted`], saving in `settings` the start its From/To or intermittent
/// lengths chose afresh (a `start` pick, T345), for OK to place with the weld; with what the
/// builder tells of the weld's path.
pub fn build_weld_preview_saving(settings: &mut WeldSettings, world: &ModelState) -> Result<WeldPreview, String> {
    let built = built_saving_start(settings, world);
    preview_of(built.map(drawn_ahead), settings, world)
}

/// [`build_weld_preview_adding`] for the request `task` of the open Weld panel: a newer request
/// stops a fillet's curved beads, and they are cut from the ones [`weld_stand_in_for`] sewed. A weld
/// along a path is kept whole between requests, so that a dragged From/To arrow only cuts it (W126).
pub fn build_weld_preview_for(
    task: &WeldTask,
    settings: &mut WeldSettings,
    world: &Arc<ModelState>,
    last: Option<&(WeldSettings, Arc<ModelState>, WeldPreview)>,
) -> Result<WeldPreview, String> {
    if !matches!(settings.weld_type.as_str(), "fillet" | "butt" | "edge" | "seam") || settings.path.is_some() {
        return build_weld_preview_adding(settings, world, last);
    }
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let built = solidcraft_doc::weld_follow::with_limits(settings, world, |s| task.build_saving_start(s, &parts));
    preview_of(built.map(drawn_ahead), settings, world).map(|shown| shown_at_steps(shown, settings, world))
}

/// The welds `settings` makes on `world` where a plate steps back at an end of its joint
/// ([`solidcraft_doc::weld_build::at_steps`]), each from and to corners of that plate; none where it is one weld, and where a
/// corner has no name to find it again by.
pub(crate) fn weld_at_steps(settings: &WeldSettings, world: &ModelState) -> Vec<WeldSettings> {
    if settings.weld_type != "fillet" {
        return Vec::new();
    }
    // (with the picks Tangent Chain brings, which the preview has already: one weld in both or several in both)
    let mut chained = settings.clone();
    solidcraft_doc::weld_path::chain_edge_picks(&mut chained, world);
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let mut welds = solidcraft_doc::weld_build::at_steps(&chained, &parts);
    let named = welds.iter_mut().all(|one| solidcraft_doc::weld_follow::take_limits(one, None, world).is_ok());
    if named { welds } else { Vec::new() }
}

/// The sizes, in words, of the welds `settings` makes on `world` where a plate steps back; none where it is one weld. No bead is built.
pub fn weld_step_sizes(settings: &WeldSettings, world: &ModelState) -> Vec<String> {
    solidcraft_doc::weld_build::step_sizes(&weld_at_steps(settings, world))
}

/// `shown`, the preview of `settings` as one weld, with the beads of the welds it makes in its place ([`weld_at_steps`]) and what is
/// told of them; as it is where it stays one, or one of them does not build.
fn shown_at_steps(mut shown: WeldPreview, settings: &WeldSettings, world: &ModelState) -> WeldPreview {
    let welds = weld_at_steps(settings, world);
    let each = welds.iter().map(|one| built(one, world).map(drawn_ahead)).collect::<Result<Vec<BuiltWeld>, _>>();
    let Some(each) = each.ok().filter(|each| !each.is_empty()) else { return shown };
    shown.notes = vec![solidcraft_doc::weld_build::steps_told(&welds)];
    for (one, built) in welds.iter().zip(&each) {
        for note in one.notices_in_words(&built.notices) {
            if !shown.notes.contains(&note) {
                shown.notes.push(note);
            }
        }
    }
    let sizes = solidcraft_doc::weld_build::step_sizes(&welds);
    let step = |((settings, built), size): ((WeldSettings, BuiltWeld), String)| WeldStep {
        size,
        settings,
        beads: built.bodies,
        notices: built.notices.into(),
    };
    shown.steps = welds.into_iter().zip(each).zip(sizes).map(step).collect();
    shown.beads = shown.steps.iter().flat_map(|one| one.beads.iter().cloned()).collect();
    shown
}

/// [`WeldPreview::joint_paths`] as `notices` tell them: a side of one path tells its length alone.
fn joint_paths(notices: &[WeldNotice]) -> Vec<Vec<f64>> {
    let mut sides: Vec<Vec<f64>> = Vec::new();
    for notice in notices {
        match notice {
            WeldNotice::PathLength { length } => sides.push(vec![*length]),
            WeldNotice::JointPaths { lengths, .. } => {
                // (in place of their sum, told just before)
                sides.pop();
                sides.push(lengths.clone());
            }
            _ => {}
        }
    }
    sides
}

/// What the Weld panel shows of `built`, the weld `settings` on the model `world`.
fn preview_of(built: Result<BuiltWeld, WeldBuildRefusal>, settings: &WeldSettings, world: &ModelState) -> Result<WeldPreview, String> {
    built
        .map(|built| WeldPreview {
            course: course(settings, world),
            notes: settings.notices_in_words(&built.notices),
            // (of a sketch's contours the first, whose lengths are the ones told)
            path_length: if settings.path.is_some() {
                built.notices.iter().find_map(|n| if let WeldNotice::PathLength { length } = n { Some(*length) } else { None })
            } else {
                solidcraft_doc::weld_build::longest_path(&built.notices)
            },
            path_closes: solidcraft_doc::weld_build::path_closes(&built.notices),
            joint_paths: joint_paths(&built.notices),
            path_run: built.notices.iter().find_map(|n| match n {
                WeldNotice::PathRun { ends } => Some(*ends),
                _ => None,
            }),
            // (the longer side's: the From/To arrows reach the end of the path told)
            path_course: built
                .notices
                .iter()
                .filter_map(|n| if let WeldNotice::PathCourse { points } = n { Some(points) } else { None })
                .reduce(|a, b| if b.last().map(|p| p.0) > a.last().map(|p| p.0) { b } else { a })
                .cloned()
                .unwrap_or_default(),
            sections: built
                .notices
                .iter()
                .filter_map(|n| match n {
                    WeldNotice::Sections { run, sections } => Some((*run, sections.clone())),
                    _ => None,
                })
                .collect(),
            corners: built
                .notices
                .iter()
                .filter_map(|n| match *n {
                    WeldNotice::Corner { at, corners, swaps, rounds } => Some((at, corners, swaps, rounds)),
                    _ => None,
                })
                .collect(),
            steps: Vec::new(),
            beads: built.bodies,
            notices: built.notices.into(),
        })
        .map_err(|e| e.to_string())
}

/// A ghost corner of the Weld panel's preview (pg2 W2): the corner's point, the piece of bead a
/// click there would give, and that piece's edges as lines, which the view draws dashed.
pub struct CornerGhost {
    pub at: [f64; 3],
    pub body: Body,
    pub edges: Vec<Vec<[f64; 3]>>,
}

/// How far (mm) a ghost corner's edge lines may stray from its edges.
const GHOST_EDGE_TOLERANCE: f64 = 0.05;

/// The ghost of each corner `(at, turns to)` of the weld `settings` on the model `world`
/// ([`solidcraft_doc::weld_build::corner_ghosts`]). Slow like the preview: for a thread of its own.
pub fn weld_corner_ghosts(settings: &WeldSettings, world: &ModelState, turned: &[([f64; 3], &str)]) -> Vec<CornerGhost> {
    solidcraft_doc::weld_build::corner_ghosts(settings, turned, |other| built(other, world))
        .into_iter()
        .map(|(at, body)| {
            let lines = body.edge_polylines(GHOST_EDGE_TOLERANCE).unwrap_or_default();
            let edges = lines.into_iter().map(|line| line.into_iter().map(|p| [p.x, p.y, p.z]).collect()).collect();
            CornerGhost { at, body, edges }
        })
        .collect()
}

/// [`build_weld_preview_saving`], where `last` (a preview, the weld and the model it was built
/// from) is this spot weld with fewer spots on this model: its beads as they are and only the
/// spots `settings` adds built ([`solidcraft_doc::weld_build::spots_added`]), so a click builds
/// one spot, not all of them again. A note the added spots repeat is told once. Where one of them does
/// not build, the whole weld is built: that one is left out there, told by its number among all.
pub fn build_weld_preview_adding(
    settings: &mut WeldSettings,
    world: &Arc<ModelState>,
    last: Option<&(WeldSettings, Arc<ModelState>, WeldPreview)>,
) -> Result<WeldPreview, String> {
    let reuse = last
        // (the marks of spots that join nothing are the last beads: with one shown, the whole weld is built)
        .filter(|(_, model, shown)| Arc::ptr_eq(model, world) && spots_alone(&shown.notices) == 0)
        .and_then(|(before, _, shown)| Some((solidcraft_doc::weld_build::spots_added(before, settings)?, shown)));
    let Some((mut alone, shown)) = reuse else {
        return build_weld_preview_saving(settings, world);
    };
    let left_out = |added: &WeldPreview| added.notices.iter().any(|n| matches!(n, WeldNotice::SpotLeftOut { .. }));
    let Some(added) = build_weld_preview_saving(&mut alone, world).ok().filter(|added| !left_out(added)) else {
        return build_weld_preview_saving(settings, world);
    };
    let mut notes = shown.notes.clone();
    notes.extend(added.notes.into_iter().filter(|n| !shown.notes.contains(n)));
    // the added spots numbered on after the ones shown, for the panel's Instances (pg2-4)
    let mut sections = shown.sections.clone();
    for (run, more) in added.sections {
        match sections.first_mut() {
            Some((shown_run, spots)) => {
                let count = u32::try_from(spots.len()).unwrap_or(u32::MAX);
                shown_run[1] = run[1];
                spots.extend(more.into_iter().map(|s| solidcraft_doc::weld_fillet::PlacedSection { number: s.number.saturating_add(count), ..s }));
            }
            None => sections.push((run, more)),
        }
    }
    // the rules between spots (W47) told anew over all of them
    let before = last.and_then(|(before, ..)| before.picks.get("point")).map_or(0, Vec::len);
    let notices = solidcraft_doc::weld_build::spots_told_together(&shown.notices, &added.notices, before);
    let rules = spots_between::rules;
    let apart = [rules(&shown.notices), rules(&added.notices)].concat();
    notes.retain(|n| !apart.contains(n));
    notes.extend(rules(&notices));
    let notices = notices.into();
    Ok(WeldPreview { beads: shown.beads.iter().cloned().chain(added.beads).collect(), notes, notices, sections, ..WeldPreview::default() })
}

/// [`build`], saving in `settings` the start it chose afresh ([`build_weld_preview_saving`]), with
/// the builder's notices in words, as the Weld panel's preview tells them, and as they are.
pub(crate) fn build_saving_start(settings: &mut WeldSettings, world: &ModelState) -> Result<(Vec<Body>, Vec<String>, Arc<[WeldNotice]>), String> {
    built_saving_start(settings, world)
        .map(|built| {
            let notes = settings.notices_in_words(&built.notices);
            (built.bodies, notes, built.notices.into())
        })
        .map_err(|e| e.to_string())
}

/// [`built`], saving in `settings` the start it chose afresh; a floating weld has none to choose.
fn built_saving_start(settings: &mut WeldSettings, world: &ModelState) -> Result<BuiltWeld, WeldBuildRefusal> {
    if settings.path.is_some() {
        return solidcraft_doc::weld_path::build_floating(settings, world);
    }
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_follow::with_limits(settings, world, |s| solidcraft_doc::weld_build::build_saving_start(s, &parts))
}

/// The shape of the groove a butt weld of `settings` lies in, as the two plates are cut on the
/// model `world` (one of [`solidcraft_doc::weld::GROOVES`]); `None` for another weld type or
/// picks that name no pair of plates. Slow like the preview: for a thread of its own.
pub fn weld_groove_shape(settings: &WeldSettings, world: &ModelState) -> Option<&'static str> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::groove_shape_of(settings, &parts)
}

/// A quick stand-in for the beads of `settings` on the model `world`, shown while their exact
/// build runs ([`solidcraft_doc::weld_build::stand_in`]); `None` for a weld that builds quickly.
pub fn weld_stand_in(settings: &WeldSettings, world: &ModelState) -> Option<Vec<Body>> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::stand_in(settings, &parts)
}

/// [`weld_stand_in`] for the request `task` of the open Weld panel: a fillet's curved beads as sewn,
/// not yet cut off at the other parts, where the curved builder takes it.
pub fn weld_stand_in_for(task: &WeldTask, settings: &WeldSettings, world: &ModelState) -> Option<Vec<Body>> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    task.draft_beads(settings, &parts).map(|(beads, _)| beads).or_else(|| weld_stand_in(settings, world))
}

/// `ask`, the Weld panel's questions about one weld on the model `world` and its build, with what
/// they read of the parts kept between them ([`solidcraft_doc::weld_build::asked_once`]).
pub fn asked_once<R>(world: &ModelState, ask: impl FnOnce() -> R) -> R {
    measure_boxes(world);
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::asked_once(&parts, ask)
}

/// Measures side by side the box of each part of `world` that has none yet: a weld asks each part's in turn whether it is
/// near, a second in a design of a thousand just opened. The kernel keeps it with the body.
fn measure_boxes(world: &ModelState) {
    let unread: Vec<&Body> = world.bodies.iter().map(|b| &b.body).filter(|b| !b.is_mesh() && b.cached_measure_bits().1.is_none()).collect();
    solidcraft_kernel::map_on_threads(&unread, 16, |body| body.exact_bounds().is_ok());
}

/// Whether a fillet weld of `settings` goes round with no corner on its path (a ring, a round part
/// standing 0.5 mm off its plate, a cone's foot): laid whole it has no ends, and it has no corners to
/// choose. For a thread of its own, like the preview.
pub fn weld_rings_a_gap(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::fillet_turns_no_corner(settings, &parts)
}

/// Whether a fillet weld of `settings` runs closed round its joint on the model `world` (a ring
/// round a stud, a rod or a tube, or edges picked all the way round, W127): all around by itself,
/// with no ends; or an edge weld's cap closes a loop (B7-U7), or a butt weld goes round a tab in its slot (W570), a pipe
/// or a disc (W948). `notices` are what its builder tells of it: edges picked all the way round are not
/// all around where one of them has no bead. For a thread of its own, like the preview.
pub fn weld_runs_closed(settings: &WeldSettings, world: &ModelState, notices: &[WeldNotice]) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::fillet_runs_closed(settings, &parts)
        || (!solidcraft_doc::weld_build::sides_left_out(notices) && solidcraft_doc::weld_build::fillet_picks_closed(settings, &parts))
        || solidcraft_doc::weld_build::crossing_runs_closed(settings, &parts)
        || solidcraft_doc::weld_build::edge_runs_closed(settings, &parts)
        || solidcraft_doc::weld_build::butt_runs_closed(settings, &parts)
}

/// Whether the other side of a fillet of `settings` lies inside a tube or a box section on the model
/// `world` ([`solidcraft_doc::weld_build::other_side_inside`]). For a thread of its own, like the preview.
pub fn weld_other_side_inside(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::other_side_inside(settings, &parts)
}

/// How many times a fillet's throat its equal legs are in its corner on the model `world`, the arrow
/// side's and the other side's ([`solidcraft_doc::weld_build::fillet_legs_per_throat`]); `None` where no
/// corner of flat faces is read.
pub fn weld_legs_per_throat(settings: &WeldSettings, world: &ModelState) -> [Option<f64>; 2] {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::fillet_legs_per_throat(settings, &parts)
}

/// What the size arrows of a weld of `settings` stand on in the model `world`
/// ([`solidcraft_doc::weld_build::sizes_shown`], on a sketch [`solidcraft_doc::weld_build::sizes_on_path`]). For a thread of
/// its own, like the preview.
pub fn weld_size_arrows(settings: &WeldSettings, world: &ModelState) -> Option<solidcraft_doc::weld_build::SizesShown> {
    if let Some(path) = solidcraft_doc::weld_path::float_path(settings, world) {
        return solidcraft_doc::weld_build::sizes_on_path(settings, &path.ok()?);
    }
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::sizes_shown(settings, &parts)
}

/// Whether the picks of `settings` name a curved joint on the model `world`, one the curved bead
/// builder takes ([`solidcraft_doc::weld_build::curved::by_picks`]): quick enough for the window
/// thread.
pub fn weld_goes_curved(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::curved::by_picks(settings, &parts)
}

/// The sheets a resistance spot or seam of `settings` presses on the model `world`, for the size the
/// Weld panel proposes and the looks it offers ([`solidcraft_doc::weld_build::pressed_sheets`]). For a
/// thread of its own, like the preview.
pub fn weld_pressed_sheets(settings: &WeldSettings, world: &ModelState) -> Option<solidcraft_doc::weld_build::Pressed> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::pressed_sheets(settings, &parts)
}

/// Why a weld of `settings` has no other side on the model `world`, for the Weld panel to grey
/// Other side and Both with ([`solidcraft_doc::weld_build::no_other_side`]); `None` where it has
/// one. For a thread of its own, like the preview.
pub fn weld_no_other_side(settings: &WeldSettings, world: &ModelState) -> Option<&'static str> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::no_other_side(settings, &parts)
}

/// The types the other side's own weld of `settings` can have on the model `world`
/// ([`solidcraft_doc::weld_build::other_side_types`]): the Weld panel offers these. For a thread of its
/// own, like the preview.
pub fn weld_other_side_types(settings: &WeldSettings, world: &ModelState) -> Option<Vec<&'static str>> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::other_side_types(settings, &parts)
}

/// Whether All around would give a fillet of `settings` nothing more on the model `world`
/// ([`solidcraft_doc::weld_build::no_way_around`]): the Weld panel does not offer it (W116). For a
/// thread of its own, like the preview.
pub fn weld_no_way_around(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::no_way_around(settings, &parts)
}

/// Whether a butt weld of `settings` can have the level face alone on the model `world`
/// ([`solidcraft_doc::weld_build::butt_face_level_only`]). For a thread of its own, like the preview.
pub fn weld_face_level_only(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::butt_face_level_only(settings, &parts)
}

/// Whether a fillet can lie on top of the groove of a butt weld of `settings` on the model `world`
/// ([`solidcraft_doc::weld_build::takes_fillet`]). For a thread of its own, like the preview.
pub fn weld_takes_fillet(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::takes_fillet(settings, &parts)
}

/// Whether a butt weld of `settings` joins a T whose stem is cut from one face only on the model
/// `world` ([`solidcraft_doc::weld_build::t_cut_one_face`]): its side is offered, and
/// Both is the groove and a fillet behind the stem.
/// For a thread of its own, like the preview.
pub fn weld_t_cut_one_face(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::t_cut_one_face(settings, &parts)
}

/// Whether a seam weld of `settings` is a stake weld on the model `world`: its pick on a skin
/// with a web standing under it ([`solidcraft_doc::weld_build::seam_is_stake`]). False for
/// another weld type. For a thread of its own, like the preview.
pub fn weld_is_stake(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::seam_is_stake(settings, &parts)
}

/// The size a stake weld's symbol carries on the model `world`: its width at the faying surface
/// ([`solidcraft_doc::weld_build::stake_size`]). None for another weld, or a stake weld with no
/// width yet. For a thread of its own, like the preview.
pub fn weld_stake_size(settings: &WeldSettings, world: &ModelState) -> Option<f64> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::stake_size(settings, &parts)
}

/// Whether a plug weld of `settings` only fills its hole shut on the model `world`, no part lying
/// under it ([`solidcraft_doc::weld_build::hole_shut`]): its symbol is then no plug's (W135). False
/// for another weld type. For a thread of its own, like the preview.
pub fn weld_hole_shut(settings: &WeldSettings, world: &ModelState) -> bool {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::hole_shut(settings, &parts)
}

/// The hole a plug weld's symbol gives on the model `world`, how wide, whether a slot and how long one is
/// ([`solidcraft_doc::weld_build::plug_hole`]). For a thread of its own, like the preview.
pub fn weld_plug_hole(settings: &WeldSettings, world: &ModelState) -> Option<(f64, bool, Option<f64>)> {
    let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    solidcraft_doc::weld_build::plug_hole(settings, &parts)
}

/// `beads` as the view's bodies of the weld named `name`, in its colour: "W1 fillet 1".
fn named(name: &str, settings: &WeldSettings, beads: Vec<Body>) -> Vec<ModelBody> {
    // (the standard colour is given as they are kept, [`paint`])
    let (kind, colour) = (&settings.weld_type, shown_colour(settings, None));
    beads.into_iter().enumerate().map(|(k, bead)| ModelBody::new(format!("{name} {kind} {}", k + 1), bead.with_color(colour), 0)).collect()
}

/// A weld whose beads have to be built again: on another model, or with other settings.
#[derive(Clone)]
struct Stale {
    id: u64,
    settings: WeldSettings,
    /// The welds beside it ([`Session::seams_beside`]).
    over: Vec<WeldSettings>,
    /// The design is in inches ([`in_inches`]).
    inches: bool,
    name: String,
    /// What its limits measured when it was last built ([`last_measured`]).
    measured: Option<[[f64; 2]; 2]>,
    /// Its beads are to be this build's, whatever its file keeps ([`Document::beads_rebuilt`]).
    as_rebuilt: bool,
    /// Its parts are only shown where they stand now ([`Session::shows_parts_elsewhere`]).
    shown_elsewhere: bool,
}

impl Stale {
    /// The weld as its builder is asked for it.
    fn asked(&self) -> WeldSettings {
        let mut asked = WeldSettings { over: self.over.clone(), inches: self.inches, ..self.settings.clone() };
        asked.keep_measured(self.measured);
        asked
    }
}

/// The From/To the limits of `weld` measured on each side when its beads were last built (W32): newer than the
/// one saved, which only making or editing the weld writes, and what the weld keeps once a limit is gone.
fn last_measured(held: &WeldBeads, weld: &solidcraft_doc::weld::WeldRecord) -> Option<[[f64; 2]; 2]> {
    weld.settings.limits.as_ref()?;
    let kept = held.built.get(&weld.id).filter(|b| shape_of(&b.settings) == shape_of(&weld.settings))?;
    solidcraft_doc::weld_build::sides_measured(&kept.notices)
}

/// The last good beads held for `weld`, kept to draw it where it does not build now (Q24). (What an
/// early weld shows so far is no bead to fall back on.)
fn last_good<'a>(held: &'a WeldBeads, weld: &Stale) -> Option<&'a Built> {
    held.built.get(&weld.id).filter(|kept| {
        !held.early.contains(&weld.id) && kept.settings == weld.settings && kept.name == weld.name && kept.beads.as_ref().is_ok_and(|v| !v.is_empty())
    })
}

/// Keep `beads`, built for `weld` on the model `model`, or its last good ones ([`last_good`]) where
/// they cannot be rebuilt, with the parts those touch there ([`touched`]) and what [`LeftOut`] tells of it (both
/// worked out before the lock is taken). `saved`: its beads as its file keeps them, which stay ([`kept_as_saved`]).
fn keep_rebuilt(
    held: &mut WeldBeads,
    weld: Stale,
    (mut beads, mut notices): (Result<Vec<ModelBody>, String>, Arc<[WeldNotice]>),
    mut touches: BTreeSet<String>,
    [mut tried, elsewhere]: [Tried; 2],
    saved: Option<Saved>,
    model: &Arc<ModelState>,
) {
    let mut failed = None;
    let mut as_saved = None;
    if let Some(Saved::Goes(why)) = &saved {
        held.news.push(WeldNews::BuiltAgain(weld.name.clone(), why.clone()));
    }
    if let Some(Saved::Stays(saved)) = saved {
        let told = held.built.get(&weld.id).and_then(|b| b.as_saved.as_ref()).is_some_and(|s| s.why.is_some());
        if let Some(why) = saved.as_saved.as_ref().and_then(|s| s.why.clone()).filter(|_| !told) {
            held.news.push(WeldNews::AsSaved(weld.name.clone(), why));
        }
        (beads, notices, touches, as_saved, tried) = (saved.beads, saved.notices, saved.touches, saved.as_saved, None);
    }
    let falls_back = beads.is_err() && last_good(held, &weld).is_some();
    let early = held.early.remove(&weld.id);
    if early {
        held.news.push(match &beads {
            Ok(_) => WeldNews::Ready(weld.name.clone()),
            Err(why) => WeldNews::Failed(weld.name.clone(), why.clone()),
        });
    }
    if falls_back && let Some(kept) = held.built.remove(&weld.id) {
        failed = beads.err();
        if kept.failed.is_none() {
            // (an undo of what broke the joint takes the beads back with no build)
            held.set_aside(weld.id, kept.clone());
            held.stood_on.insert(weld.id, kept.touches);
        }
        (beads, notices) = (kept.beads, kept.notices);
    }
    if held.standard.is_some() {
        paint(&mut beads, &weld.settings, held.standard);
    }
    let region = region(&weld.settings, model, &beads);
    let course = course(&weld.settings, model);
    held.keep(
        weld.id,
        Built {
            model: model.clone(),
            settings: weld.settings,
            over: weld.over,
            inches: weld.inches,
            name: weld.name,
            beads,
            notices,
            course,
            region,
            failed,
            seen: Vec::new(),
            touches,
            elsewhere,
            as_saved,
        },
    );
    if let Some(tried) = tried {
        held.left_out.insert(weld.id, tried);
    }
}

/// Why `weld` is hidden though no pick names a flat sheet (B39-5: a rib picked by its edge): its beads
/// touch one of the sheets `flat` of `world`, or did when they last built, before the sheet went
/// flat under them.
fn on_flat(held: &WeldBeads, weld: &solidcraft_doc::weld::WeldRecord, flat: &BTreeMap<String, String>, world: &ModelState) -> Option<String> {
    let built = held.built.get(&weld.id).filter(|b| b.settings == weld.settings)?;
    let stood_on = held.stood_on.get(&weld.id).filter(|_| built.failed.is_some());
    built.touches.iter().chain(stood_on.into_iter().flatten()).find_map(|part| solidcraft_doc::weld_follow::flat_part(part, flat, world))
}

/// Whether the work of this thread was told to stop (a computation cancelled): a weld that does not
/// build then may only have been cut short, and is no answer to keep.
fn cut_short() -> bool {
    solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled())
        || solidcraft_kernel::watch::cancelled()
        || solidcraft_doc::progress::cancelled()
}

/// Whether the beads of `weld` were built on this very `world` by another build meanwhile, with the
/// features left out that are now (`key`, [`Tried`]).
/// The ones its file keeps are not, once the rebuilt ones are asked for.
fn built_meanwhile(held: &WeldBeads, weld: &Stale, world: &Arc<ModelState>, key: u64) -> bool {
    let alike = |b: &&Built| {
        Arc::ptr_eq(&b.model, world)
            && b.settings == weld.settings
            && b.over == weld.over
            && b.inches == weld.inches
            && b.name == weld.name
            && !(weld.as_rebuilt && b.as_saved.is_some())
    };
    !held.early.contains(&weld.id)
        && held.built.get(&weld.id).filter(alike).is_some_and(|b| match held.left_out.get(&weld.id) {
            Some((then, _)) => *then == key,
            None => key == 0 || spots_alone(&b.notices) == 0,
        })
}

/// Says the build off the window thread is over when its thread ends, however it ends.
struct Building(Arc<Mutex<WeldBeads>>);

impl Drop for Building {
    fn drop(&mut self) {
        if let Ok(mut held) = self.0.lock() {
            held.building = false;
            held.meshing = false;
            held.shared.cutting = false;
            held.shown = None;
        }
    }
}

/// Build the beads of `stale` on `world` (the session's model `model` as the view draws it) on a
/// thread of their own, each kept in `shared` as it is ready. False where no thread can be
/// started (the web build): the caller then builds them in place.
fn start_building(
    shared: &Arc<Mutex<WeldBeads>>,
    left_out: &Arc<LeftOut>,
    world: &Arc<ModelState>,
    model: &Arc<ModelState>,
    stale: &[Stale],
) -> bool {
    let (shared, left_out, world, model) = (shared.clone(), left_out.clone(), world.clone(), model.clone());
    let stale = stale.to_vec();
    let all = move || {
        let done = Building(shared);
        // (as many turns as welds: one whose build breaks off takes no thread from the others)
        let turns: Vec<usize> = (0..stale.len()).collect();
        let next = Mutex::new(stale.into_iter());
        let work = |_: &usize| {
            for weld in std::iter::from_fn(|| next.lock().ok()?.next()) {
                // (its design closed: nobody is left to draw it)
                if Arc::strong_count(&done.0) == 1 {
                    return;
                }
                if let Ok(held) = done.0.lock() {
                    // (the model changed since: the rest is built on it as it is now, not here first)
                    if held.asked.as_ref().is_some_and(|now| !now.ptr_eq(&Arc::downgrade(&world))) {
                        return;
                    }
                    if held.newer.contains(&weld.id) {
                        continue;
                    }
                }
                let beads = build_named(&weld.asked(), &world, &weld.name);
                // the beads' boxes measured here, kept in the bodies, not under the lock the window
                // thread waits on ([`region`])
                for bead in beads.0.iter().flatten() {
                    let _ = bead.body.exact_bounds();
                    // (and the mesh they are drawn from, which the window thread made)
                    bead.make_drawn();
                }
                // (nor the parts they touch: a long chain's edges against every part near it, W121)
                let last = match &beads.0 {
                    Ok(_) => None,
                    Err(_) => done.0.lock().ok().and_then(|held| last_good(&held, &weld).map(|b| b.beads.clone())),
                };
                let touches = touched(&weld.settings, &model, last.as_ref().unwrap_or(&beads.0));
                let tried = left_out.tried(&weld.settings, &beads, &touches, &world);
                let saved = kept_as_saved(&done.0, &weld, &beads.0, &model);
                let Ok(mut held) = done.0.lock() else { return };
                if !held.newer.contains(&weld.id) {
                    keep_rebuilt(&mut held, weld, beads, touches, tried, saved, &model);
                }
                held.shown = None;
            }
        };
        solidcraft_kernel::for_each_on_threads(&turns, solidcraft_doc::weld_follow::weld_workers(), work);
    };
    solidcraft_kernel::kernel_thread("weld-beads").spawn(solidcraft_kernel::held_kernel::carrying(all)).is_ok()
}

/// Says that [`look_elsewhere`] looks, until it is over, however it ends ([`Session::welds_looked_over`]).
struct Looking<'a>(&'a Mutex<WeldBeads>);

impl<'a> Looking<'a> {
    fn begin(shared: &'a Mutex<WeldBeads>) -> Self {
        if let Ok(mut held) = shared.lock() {
            held.looking = true;
        }
        Self(shared)
    }
}

impl Drop for Looking<'_> {
    fn drop(&mut self) {
        if let Ok(mut held) = self.0.lock() {
            held.looking = false;
        }
    }
}

/// Make the display meshes of `beads`, taken from the design's file, off the window thread, which
/// made them all as it first drew them; then see which of their welds lie on another part, with the features of
/// `left_out` left out ([`look_elsewhere`]). False where no thread can be started (the web build).
fn mesh_ahead(shared: &Arc<Mutex<WeldBeads>>, beads: Vec<ModelBody>, left_out: LeftOut) -> bool {
    let shared = shared.clone();
    let all = move || {
        let done = Building(shared.clone());
        solidcraft_kernel::for_each_on_threads(&beads, solidcraft_doc::weld_follow::weld_workers(), ModelBody::make_drawn);
        // (they are drawn from here on, and no command waits for the look; the window goes on drawing for it)
        let _looking = (left_out.key != 0).then(|| Looking::begin(&shared));
        drop(done);
        look_elsewhere(&shared, &left_out);
    };
    solidcraft_kernel::kernel_thread("weld-beads").spawn(solidcraft_kernel::held_kernel::carrying(all)).is_ok()
}

/// Look whether the welds whose beads came from the design's file lie on another part than with the features of
/// `left_out` back ([`Built::elsewhere`]), which the file does not say (H71). No bead is built again for it.
fn look_elsewhere(shared: &Arc<Mutex<WeldBeads>>, left_out: &LeftOut) {
    if left_out.key == 0 {
        return;
    }
    let asked = |b: &Built| b.failed.is_none() && b.region.is_some() && b.elsewhere.is_none() && !b.touches.is_empty() && names_one_part(&b.settings);
    let ids: Vec<u64> = match shared.lock() {
        Ok(held) => held.built.iter().filter(|(_, b)| asked(b)).map(|(id, _)| *id).collect(),
        Err(_) => return,
    };
    let Some(whole) = (!ids.is_empty()).then(|| left_out.whole()).flatten() else { return };
    for id in ids {
        // (its design closed)
        if Arc::strong_count(shared) == 1 {
            return;
        }
        let there = shared.lock().ok().and_then(|held| {
            let built = held.built.get(&id).filter(|b| asked(b))?;
            Some((built.settings.clone(), built.touches.clone(), built.model.clone()))
        });
        let Some((settings, touches, now)) = there else { continue };
        let told = on_another(&left_out.doc, &settings, &touches, &now, whole);
        // (not where it was edited or built again meanwhile)
        if let Ok(mut held) = shared.lock()
            && let Some(built) = held.built.get_mut(&id).filter(|b| asked(b) && Arc::ptr_eq(&b.model, &now) && b.settings == settings)
        {
            built.elsewhere = Some((left_out.key, told));
        }
    }
}

impl Session {
    /// Whether parts are only shown elsewhere than the design has them: a move not captured, a motion, a drag, an
    /// exploded view.
    fn shows_parts_elsewhere(&self) -> bool {
        !self.pending_moves.is_empty() || self.pending_poses.is_some() || !self.drag_moves().is_empty()
    }

    /// The finished beads a save keeps with the model (W206): those that stand on the design's parts
    /// as they are now. Nothing is placed or built for a save, but while the parts are only shown elsewhere
    /// ([`Session::beads_where_designed`]).
    pub(crate) fn beads_to_save(&self) -> Vec<SavedBeads> {
        if self.doc.welds.is_empty() {
            return Vec::new();
        }
        if self.shows_parts_elsewhere() {
            return self.beads_where_designed().unwrap_or_default();
        }
        let converted = self.converted_welds();
        let Some(world) = self.cached_world_state() else { return Vec::new() };
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        let finished = |weld: &solidcraft_doc::weld::WeldRecord| {
            if weld.suppressed || converted.contains(&weld.id) || held.early.contains(&weld.id) {
                return None;
            }
            let built = held.built.get(&weld.id).filter(|b| b.failed.is_none() && b.settings == weld.settings)?;
            let beads = built.beads.as_ref().ok()?;
            if built.as_saved.is_some() && self.doc.beads_rebuilt.contains(&weld.id) {
                return None;
            }
            // (another build's, not built here yet: they stay in the file, to be compared when it opens next)
            let (stands, region) = match built.as_saved.as_ref().filter(|s| s.why.is_none()) {
                Some(saved) => (saved.same_parts(&world), saved.region.clone()),
                None => (self.stands_as_built(built, &world), built.region.clone()?),
            };
            stands.then(|| SavedBeads {
                weld: weld.id,
                bodies: beads.iter().map(|b| b.body.clone()).collect(),
                notices: built.notices.to_vec(),
                region,
                touches: built.touches.clone(),
                as_saved: built.as_saved.is_some(),
            })
        };
        self.doc.welds.iter().filter_map(finished).collect()
    }

    /// [`Session::beads_to_save`] while parts are only shown elsewhere: the beads each weld has, or had before, that stand
    /// on the parts where the design has them, which are placed there for it. (Without them the next opening would build
    /// all anew, and not see that one came out differently.)
    fn beads_where_designed(&self) -> Option<Vec<SavedBeads>> {
        let moves = Default::default();
        let state = self.model.state();
        let placed = solidcraft_doc::world_state_moved_reusing_keeping_forms(&self.doc, &state, &moves, &mut Default::default()).ok()?;
        let world = Arc::new(self.authored_sketches_with(placed, &moves).ok()?);
        let converted = self.converted_welds();
        let held = self.weld_beads.lock().ok()?;
        let of = |weld: &solidcraft_doc::weld::WeldRecord| {
            if weld.suppressed || converted.contains(&weld.id) || held.early.contains(&weld.id) {
                return None;
            }
            let earlier = held.before.iter().rev().filter(|(id, _)| *id == weld.id).map(|(_, b)| b);
            let mut all =
                held.built.get(&weld.id).into_iter().chain(earlier).filter(|b| {
                    b.failed.is_none() && b.settings == weld.settings && b.beads.is_ok() && self.in_its_unit(b) && self.shows(b, weld.id)
                });
            all.find_map(|b| {
                let uncompared = b.as_saved.as_ref().filter(|s| s.why.is_none());
                let on = match (uncompared, &b.region) {
                    (Some(saved), _) => saved.clone(),
                    (None, Some(region)) => AsSaved { on: b.model.clone(), region: region.clone(), why: None },
                    (None, None) => return None,
                };
                let there = solidcraft_doc::weld_path::same_float_path(&b.settings, &on.on, &world) && on.same_parts(&world);
                // (moved along whole with its parts: back with them)
                let back = if there { b.clone() } else { carry(b, &world, held.standard)? };
                let region = if there { on.region } else { back.region.clone()? };
                let over = self.seams_beside(&weld.settings, None, &world);
                let alike = back.over.len() == over.len() && back.over.iter().zip(&over).all(|(a, b)| same_but_place(a, b));
                (back.over == over || (alike && !there) || uncompared.is_some()).then(|| SavedBeads {
                    weld: weld.id,
                    bodies: back.beads.iter().flatten().map(|bead| bead.body.clone()).collect(),
                    notices: back.notices.to_vec(),
                    region,
                    touches: back.touches.clone(),
                    as_saved: back.as_saved.is_some(),
                })
            })
        };
        Some(self.doc.welds.iter().filter_map(of).collect())
    }

    /// Take the finished beads kept with `saved`, the model this design was just opened with (W206).
    /// `current`: they stand as if built here. Otherwise another build's builder made them, or part of the
    /// model was evaluated again: they are drawn until they are built here, and stay where those built here
    /// differ ([`kept_as_saved`]).
    pub(crate) fn take_saved_beads(&self, saved: &solidcraft_doc::SavedModel, current: bool) {
        let kept = if self.doc.welds.is_empty() { Vec::new() } else { saved.weld_beads() };
        if kept.is_empty() {
            return;
        }
        let Ok(world) = self.world_state() else { return };
        for SavedBeads { weld, bodies, notices, region, touches, as_saved } in kept {
            let Some(weld) = self.doc.welds.iter().find(|w| w.id == weld) else { continue };
            let (over, course) = (self.seams_beside(&weld.settings, None, &world), course(&weld.settings, &world));
            let name = weld.name();
            // (each keeps its display mesh with its solid, made once however often it is recoloured)
            let beads = named(&name, &weld.settings, bodies.iter().map(Body::keeping_meshes).collect());
            // (on an empty model, with no region: stale, so the view builds it, as an early weld)
            let covered = covers(&region, &weld.settings, &world, &beads);
            // (a picture of the design is only looked at: nothing is built for it)
            let stands = current && covered && (!as_saved || self.provisional);
            let as_saved = (covered && !stands).then(|| AsSaved { on: world.clone(), region: region.clone(), why: None });
            let (model, region) = if stands { (world.clone(), Some(region)) } else { (Arc::default(), None) };
            let Ok(mut held) = self.weld_beads.lock() else { return };
            held.from_file.extend(beads.iter().cloned());
            held.keep(
                weld.id,
                Built {
                    model,
                    settings: weld.settings.clone(),
                    over,
                    inches: in_inches(&self.doc),
                    name,
                    beads: Ok(beads),
                    notices: notices.into(),
                    course,
                    region,
                    failed: None,
                    seen: Vec::new(),
                    touches,
                    elsewhere: None,
                    as_saved,
                },
            );
        }
    }

    /// Keep `beads`, built on `world` as weld `id` was placed, as its beads in the view: they are
    /// drawn as they are, and stay when a later rebuild on the view's model fails (weld playground:
    /// the bead seen at OK is the bead drawn).
    pub(crate) fn keep_weld_beads(&self, id: u64, world: &Arc<ModelState>, beads: Vec<Body>, notices: Arc<[WeldNotice]>) {
        let Some(weld) = self.doc.welds.iter().find(|w| w.id == id) else { return };
        let name = weld.name();
        let placed = solids(&beads);
        let mut beads = Ok(named(&name, &weld.settings, beads));
        let model = world.clone();
        let measured = self.weld_beads.lock().ok().and_then(|mut held| held.measured.take_if(|(of, _)| *of == placed));
        let (region, touches) = match measured {
            Some((_, reach)) => reach,
            None => (region(&weld.settings, &model, &beads), touched(&weld.settings, &model, &beads)),
        };
        let course = course(&weld.settings, &model);
        let (over, inches) = (self.seams_beside(&weld.settings, None, world), in_inches(&self.doc));
        if let Ok(mut held) = self.weld_beads.lock() {
            if held.standard.is_some() {
                paint(&mut beads, &weld.settings, held.standard);
            }
            held.keep(
                id,
                Built {
                    model,
                    settings: weld.settings.clone(),
                    over,
                    inches,
                    name,
                    beads,
                    notices,
                    course,
                    region,
                    failed: None,
                    seen: Vec::new(),
                    touches,
                    elsewhere: None,
                    as_saved: None,
                },
            );
            held.newer.insert(id);
            // (placed early before, still being built in the background: here are its beads)
            if held.early.remove(&id) {
                held.news.push(WeldNews::Ready(weld.name()));
            }
            held.shown = None;
        }
    }

    /// `text`, a weld builder's message, in the design's unit ([`in_unit`]).
    pub fn weld_text(&self, text: &str) -> String {
        let unit = solidcraft_doc::expr::length_unit_or_mm(&self.doc.units);
        in_unit(text, unit, solidcraft_doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale))
    }

    /// A number that changes when [`Session::weld_notices`] may: beads built off the window thread
    /// change neither the design nor its model.
    pub fn weld_beads_told(&self) -> u64 {
        self.weld_beads.lock().map_or(0, |held| held.told)
    }

    /// What weld `id`'s builder told of it when its beads were last built or placed in this
    /// session (#24180 W19: the notices the Weld panel words, the passes `weld.export` reads).
    /// `None` when it has no beads built from its settings as they are.
    pub fn weld_notices(&self, id: u64) -> Option<Arc<[WeldNotice]>> {
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        let held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&id).filter(|b| b.beads.is_ok() && shape_of(&b.settings) == shape_of(&weld.settings))?;
        // a weld placed before its beads were worked out tells nothing until they are
        if held.early.contains(&id) {
            return None;
        }
        Some(match held.aside(id).filter(|_| built.partly()) {
            Some(why) => {
                let beads: Vec<&Body> = built.beads.iter().flatten().map(|b| &b.body).collect();
                spots_left_out(&beads, &built.notices, why).into()
            }
            // (where it could not be cut at an earlier weld it meets, [`shared`])
            // (or turns a corner to one of another size)
            None => match held.shared.told(id, built.beads.as_deref().unwrap_or_default()) {
                more if more.is_empty() => built.notices.clone(),
                more => built.notices.iter().cloned().chain(more).collect(),
            },
        })
    }

    /// Weld `id`'s settings at the sizes that fit, where its builder told that it made one smaller, left a joint out for
    /// it or laid its face lower ([`Session::weld_notices`]). `None` where there is nothing to take over.
    pub fn weld_at_fits(&self, id: u64) -> Option<WeldSettings> {
        let settings = &self.doc.welds.iter().find(|w| w.id == id)?.settings;
        let fits: Vec<_> = settings.sizes_that_fit(&self.weld_notices(id)?).into_iter().map(|(_, fit)| fit).collect();
        if fits.is_empty() {
            return None;
        }
        let world = self.world_state().ok()?;
        let legs = weld_legs_per_throat(settings, &world).map(|k| k.unwrap_or(std::f64::consts::SQRT_2));
        let unit = solidcraft_doc::expr::length_unit_or_mm(&self.doc.units);
        settings.at_fits(&fits, legs, solidcraft_doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale))
    }

    /// The symbol standard weld `id` names where this version does not know it, as it is shown
    /// ([`WeldSettings::unknown_standard`]): the weld has no symbol and is held to ISO limits.
    pub fn weld_standard_unknown(&self, id: u64) -> Option<String> {
        self.doc.welds.iter().find(|w| w.id == id)?.settings.unknown_standard()
    }

    /// Where weld `id`'s symbol says something else than the weld as it is built, by the values set on
    /// the symbol alone ([`WeldSettings::symbol_told`]): "arrow side size a5 (the weld: a3.8)". None
    /// where it says what is built, or has no symbol.
    pub fn weld_symbol_told(&self, id: u64) -> Option<String> {
        self.doc.welds.iter().find(|w| w.id == id)?.settings.symbol_by_hand.as_ref()?;
        let (s, built, unit) = self.weld_symbol_built(id)?;
        s.symbol_told(&built, unit)
    }

    /// What the standard of weld `id`'s symbol has no sign for, or asks beside it
    /// ([`WeldSettings::standard_told`]); nothing where it has no symbol.
    pub fn weld_standard_told(&self, id: u64) -> Vec<String> {
        if !self.doc.welds.iter().any(|w| w.id == id && w.settings.standard_tells()) {
            return Vec::new();
        }
        let Some((s, built, unit)) = self.weld_symbol_built(id) else { return Vec::new() };
        let symbol = s.symbol_set_by_hand(built);
        s.standard_told(&symbol, unit)
    }

    /// The text weld `id`'s symbol is written as, in plain characters, where its standard writes one
    /// ([`solidcraft_feature_weld::symbol_standard::Layout::Text`]): the same as the view draws. None where its standard
    /// draws signs, and for a weld with no symbol: [`Self::weld_standard_told`] says why it has none.
    pub fn weld_symbol_text(&self, id: u64) -> Option<String> {
        use solidcraft_doc::display_units::{NumberFormat, format_number};
        use solidcraft_feature_weld::symbol_drawing::Invalid;
        let convention = self.doc.welds.iter().find(|w| w.id == id)?.settings.convention().ok()?;
        if !convention.standard().layout.writes_text() {
            return None;
        }
        let (s, built, unit) = self.weld_symbol_built(id)?;
        let told = self.weld_notices(id);
        let number = |v: f64| {
            let format = NumberFormat { trailing_zeros: false, ..Default::default() };
            let shown = format_number(v, 6, &format).map_err(|_| Invalid("invalid dimension"))?;
            Ok::<_, Invalid>((shown.text, shown.value))
        };
        let shown = s.symbol_set_by_hand(built).shown(convention, unit);
        s.written(shown, told.as_deref().unwrap_or_default(), unit).ok()?.shelf_text(convention, number).ok()
    }

    /// Weld `id`'s settings, what is set on its symbol by hand read in its corners; its symbol as the view
    /// draws it before that; and the design's length unit in mm. None where it has no symbol.
    fn weld_symbol_built(&self, id: u64) -> Option<(WeldSettings, solidcraft_feature_weld::symbol_drawing::Weld, f64)> {
        use solidcraft_doc::weld_build::{fillet_legs_per_throat, hole_shut, plug_hole, plug_parts, seam_is_stake, stake_size};
        let weld = self.doc.welds.iter().find(|w| w.id == id && !w.suppressed && !w.symbol_deleted)?;
        let told = self.weld_notices(id);
        // (the parts, and the picks on them, where they are now: as the view draws the symbol)
        let world = if self.shown_apart() { None } else { self.world_state().ok() };
        let state = world.unwrap_or_else(|| self.model.state());
        let on_sketches = solidcraft_doc::weld_follow::on_sketches(&weld.settings, &state);
        let (s, _) = solidcraft_doc::weld_follow::picks_to_edit(&on_sketches, &state.bodies.iter().collect::<Vec<_>>());
        let s = &s;
        let parts: Vec<(&str, &Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let unit = solidcraft_doc::expr::unit_info(solidcraft_doc::expr::length_unit_or_mm(&self.doc.units)).map_or(1.0, |(_, mm)| mm);
        // the symbol as the view draws it, before what is set by hand
        let mut built = s.symbol_in_view(None, told.as_deref().unwrap_or_default(), || fillet_legs_per_throat(s, &parts), unit)?;
        if seam_is_stake(s, &parts) {
            built = built.as_stake(stake_size(s, &parts), unit);
        }
        if s.weld_type == "plug" {
            let parts = plug_parts(s, &parts, |name| self.weld_copied_in(name).is_some());
            built = built.with_hole(plug_hole(s, &parts), unit);
            if hole_shut(s, &parts) {
                built = built.as_hole_shut();
            }
        }
        Some((s.by_hand_in_corners(|| fillet_legs_per_throat(s, &parts), unit), built, unit))
    }

    /// What weld `id`'s builder told of it, where this session holds beads that built from its
    /// settings as they are, on `world` or one [`untouched`] since: `weld.status` reads the weld
    /// from them instead of building it again (item 20: a second status took as long as the
    /// first). Beads it had before that stand there again (its body deleted, an undo) are its beads
    /// from here on, as the view takes them back. `None` otherwise, and where those beads did not build.
    pub(crate) fn weld_built_on(&self, id: u64, world: &Arc<ModelState>) -> Option<Arc<[WeldNotice]>> {
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        let mut guard = self.weld_beads.lock().ok()?;
        let held = &mut *guard;
        if held.early.contains(&id) {
            return None;
        }
        let stands = |b: &Built| b.settings == weld.settings && self.shows(b, id) && self.stands_as_built(b, world);
        if let Some(built) = held.built.get(&id).filter(|b| stands(b)) {
            return (built.beads.is_ok() && built.failed.is_none()).then(|| built.notices.clone());
        }
        let name = weld.name();
        let k = held.before.iter().position(|(of, b)| *of == id && b.name == name && stands(b))?;
        let (_, mut old) = held.before.remove(k);
        paint(&mut old.beads, &old.settings, held.standard);
        let notices = old.notices.clone();
        held.keep(id, old);
        held.newer.insert(id);
        held.shown = None;
        Some(notices)
    }

    /// The parts `weld`, which builds on `world`, joins there ([`members`]): read from its beads held here,
    /// else from `laid`, just built.
    pub(crate) fn weld_members(&self, weld: &solidcraft_doc::weld::WeldRecord, laid: &[Body], world: &Arc<ModelState>) -> Vec<(String, bool)> {
        let held = self.weld_beads.lock().ok().and_then(|held| {
            let built = held.built.get(&weld.id).filter(|b| b.failed.is_none() && b.settings == weld.settings && !held.early.contains(&weld.id))?;
            self.stands_as_built(built, world).then(|| built.touches.clone())
        });
        let touches = held.unwrap_or_else(|| touched(&weld.settings, world, &Ok(named("", &weld.settings, laid.to_vec()))));
        members(&weld.settings, &touches, world)
    }

    /// The sheets unfolded flat now, each with the Unfold that did it.
    pub(crate) fn flat_sheets(&self) -> BTreeMap<String, String> {
        solidcraft_doc::weld_follow::flat_sheets(&self.doc.features, self.doc.marker, &self.model.state())
    }

    /// Why `weld` is hidden, one of the sheets `flat` ([`Session::flat_sheets`]) of `world` being a
    /// part it is picked on, or one its beads touch: `laid`, just built there, or the ones held here.
    pub(crate) fn weld_in_flat(
        &self,
        weld: &solidcraft_doc::weld::WeldRecord,
        laid: &[Body],
        flat: &BTreeMap<String, String>,
        world: &ModelState,
    ) -> Option<String> {
        use solidcraft_doc::weld_follow::{flat_part, hidden_in_flat};
        if flat.is_empty() {
            return None;
        }
        hidden_in_flat(&weld.settings, flat, world)
            .or_else(|| {
                let on = touched(&weld.settings, world, &Ok(named("", &weld.settings, laid.to_vec())));
                on.iter().find_map(|part| flat_part(part, flat, world))
            })
            .or_else(|| {
                let held = self.weld_beads.lock().ok()?;
                on_flat(&held, weld, flat, world)
            })
    }

    /// The settings of weld `id` to edit it from, its picks where they are on the model now, and the
    /// picks that are gone ([`solidcraft_doc::weld_follow::picks_to_edit`]). On a sheet unfolded flat
    /// all as saved and none gone: they are right again once it is refolded (WS1).
    pub fn weld_to_edit(&self, id: u64) -> Option<(WeldSettings, Vec<WeldPick>)> {
        use solidcraft_doc::weld_follow::{hidden_in_flat, on_sketches, picks_to_edit};
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        let settings = &weld.settings;
        let world = self.world_state().ok().filter(|world| hidden_in_flat(settings, &self.flat_sheets(), world).is_none());
        let moved = world.as_ref().map(|world| on_sketches(settings, world));
        let settings = moved.as_deref().unwrap_or(settings);
        let (mut now, gone) = match world {
            Some(world) => picks_to_edit(settings, &world.bodies.iter().collect::<Vec<_>>()),
            None => (settings.clone(), Vec::new()),
        };
        now.keep_measured(self.last_measured(weld));
        Some((now, gone))
    }

    /// What the limits of `weld` measured last ([`last_measured`]), else what it was saved with.
    pub(crate) fn last_measured(&self, weld: &solidcraft_doc::weld::WeldRecord) -> Option<[[f64; 2]; 2]> {
        let last = self.weld_beads.lock().ok().and_then(|held| last_measured(&held, weld));
        last.or(weld.settings.extent.map(|extent| [extent; 2]))
    }

    /// Why an edited weld of `settings` cannot be built on `world`: a pick of it is not where it was
    /// because its sheet is unfolded flat (B39-U7: "not on face 6", "the parts are 8 mm apart").
    pub(crate) fn edited_in_flat(&self, settings: &WeldSettings, world: &ModelState) -> Option<String> {
        use solidcraft_doc::weld_follow::{flat_part, saved_point_on};
        let flat = self.flat_sheets();
        settings.picks.values().flatten().filter(|pick| pick.edge.is_some() || pick.face.is_some()).find_map(|pick| {
            let name = pick.body.as_deref()?;
            let why = flat_part(name, &flat, world)?;
            let part = world.body(name)?;
            let on = pick.index.is_some_and(|index| saved_point_on(part, pick, index));
            (!on).then(|| format!("{why}; refold it to change the weld"))
        })
    }

    /// Say that weld `id`, just saved, is not shown on `world`, its sheet being unfolded flat
    /// (B39-U6), and why.
    pub(crate) fn tell_hidden_weld(&self, id: u64, world: &ModelState) -> Option<String> {
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        let why = self.weld_in_flat(weld, &[], &self.flat_sheets(), world)?;
        self.weld_beads.lock().ok()?.news.push(WeldNews::Hidden(weld.name(), why.clone()));
        Some(why)
    }

    /// The world with every suppressed or rolled back feature of the design back in it (W99) and
    /// every flat sheet folded, evaluated on a copy that is dropped. `None` where the design leaves
    /// no feature out and no sheet is flat.
    pub(crate) fn world_with_left_out(&self) -> Option<ModelState> {
        if self.doc.marker.is_none() && !self.doc.features.iter().any(|f| f.suppressed) && self.flat_sheets().is_empty() {
            return None;
        }
        world_with_left_out(&self.doc, self.model.clone(), &self.uncaptured_moves())
    }

    /// `world`, the design as it is shown, with its parts where the design has them where an exploded view shows
    /// them apart: a weld stands on its joint there.
    pub(crate) fn assembled(&self, world: Arc<ModelState>) -> Arc<ModelState> {
        if !self.shown_apart() {
            return world;
        }
        let mut placed = solidcraft_doc::PlacedBodies::default();
        let (state, moves) = (self.model.state(), self.uncaptured_moves());
        solidcraft_doc::world_state_moved_reusing_keeping_forms(&self.doc, &state, &moves, &mut placed).map_or(world, Arc::new)
    }

    /// Why the weld of `settings`, which does not build on `now`, is left out with a part it finds
    /// by contact (W99): it builds on `whole` ([`Session::world_with_left_out`]), where its beads
    /// touch a part no pick names that a left out feature makes, or a sheet that is flat now. The weld
    /// saves no name of that part, so it is read from the beads, whatever the weld's type.
    pub(crate) fn weld_left_out(&self, settings: &WeldSettings, now: &ModelState, whole: &ModelState) -> Option<String> {
        weld_left_out(&self.doc, &self.flat_sheets(), settings, now, whole)
    }

    /// That the weld `id` of `settings`, which builds on `now` as `laid`, lies on another part there than on `whole`
    /// ([`Session::world_with_left_out`]), the one it finds by contact there being left out (W932). Only of a weld
    /// whose picks name one part: one that names both finds none by contact. It may have been laid with that part left
    /// out already, which no weld saves: told, not refused.
    pub(crate) fn weld_on_another(
        &self,
        id: u64,
        settings: &WeldSettings,
        laid: &[Body],
        now: &Arc<ModelState>,
        whole: &ModelState,
    ) -> Option<String> {
        let laid = if laid.is_empty() { self.held_weld(id, now)?.bodies } else { laid.to_vec() };
        let here = touched(settings, now, &Ok(named("", settings, laid)));
        let told = if here.is_empty() { None } else { on_another(&self.doc, settings, &here, now, whole) };
        // (kept with its beads: the next status and the Welds folder take it from there)
        let saved = self.doc.welds.iter().find(|w| w.id == id).map(|w| &w.settings);
        if let Ok(mut held) = self.weld_beads.lock()
            && let Some(built) = held.built.get_mut(&id).filter(|b| b.failed.is_none() && Some(&b.settings) == saved && untouched(b, now))
        {
            built.elsewhere = Some((solidcraft_doc::weld_follow::left_out_key(&self.doc), told.clone()));
        }
        told
    }

    /// What [`Session::weld_on_another`] tells of the weld `id` on `now`, where that was looked at when its beads were
    /// built with the same features left out; none where it was not.
    pub(crate) fn on_another_known(&self, id: u64, now: &Arc<ModelState>) -> Option<Option<String>> {
        let saved = &self.doc.welds.iter().find(|w| w.id == id)?.settings;
        let held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&id).filter(|b| b.failed.is_none() && b.settings == *saved && !held.early.contains(&id))?;
        let (then, told) = built.elsewhere.as_ref()?;
        (*then == solidcraft_doc::weld_follow::left_out_key(&self.doc) && untouched(built, now)).then(|| told.clone())
    }

    /// That weld `id`, as last built, lies on another part than it would with every feature back: the one it finds by
    /// contact is suppressed or rolled back (H28).
    pub fn weld_elsewhere(&self, id: u64) -> Option<String> {
        self.weld_beads.lock().ok()?.built.get(&id)?.elsewhere.as_ref()?.1.clone()
    }

    /// The weld that already lies on the joint and side of `settings`, laid on `world` as `laid`,
    /// however either was picked: its name. (The same picks: [`solidcraft_doc::weld::place_taken`].)
    pub(crate) fn weld_on_same_joint(&self, settings: &WeldSettings, laid: BuiltWeld, world: &Arc<ModelState>) -> Option<String> {
        use solidcraft_doc::weld_build::laid_runs;
        let bodies: Vec<&ModelBody> = world.bodies.iter().collect();
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let boxes: Vec<Aabb3> = laid.bodies.iter().filter_map(|b| b.exact_bounds().ok()).collect();
        // (a stud weld runs along no joint: it is compared by its studs' feet, with stud welds alone, w831)
        let stud = settings.weld_type == "stud";
        if boxes.is_empty() || !(stud || runs_on_parts(settings)) {
            return None;
        }
        let near = |bead: &Body| bead.exact_bounds().is_ok_and(|c| boxes.iter().any(|b| !apart(b, &c, 0.0)));
        // (read only once a weld lies beside it)
        let mine = std::cell::LazyCell::new(|| laid_runs(settings, &parts, laid));
        let same = |weld: &&solidcraft_doc::weld::WeldRecord| {
            if stud != (weld.settings.weld_type == "stud") {
                return false;
            }
            // no beads kept (a design just opened, a model just changed): built, if a part of it stands
            // here. (Done in the window has waited for those the view builds, [`Session::weld_to_compare`])
            // (a stud is laid at once, and may name its stud alone, not the plate: always looked at)
            let build = || (stud || may_share_run(&weld.settings, &boxes, world)).then(|| self.weld_laid_on(weld.id, world)).flatten();
            let Some(there) = self.held_weld(weld.id, world).or_else(build) else { return false };
            if !there.bodies.iter().any(near) {
                return false;
            }
            let there_now = solidcraft_doc::weld_follow::on_sketches(&weld.settings, world);
            let now = solidcraft_doc::weld_follow::follow_picks(&there_now, &bodies).unwrap_or_else(|_| there_now.into_owned());
            mine.on_same_joint(&laid_runs(&now, &parts, there))
        };
        self.doc.welds.iter().find(same).map(solidcraft_doc::weld::WeldRecord::name)
    }

    /// The name of a weld the view is still building that the one `params` asks for may lie on: only its bead tells
    /// ([`Session::weld_on_same_joint`]), so Done in the window waits for it. `None` for an edited weld, and for one
    /// with no bead of its own to compare yet.
    pub fn weld_to_compare(&self, params: &serde_json::Value) -> Option<String> {
        if params.get("replace").is_some() || !self.weld_beads_building() {
            return None;
        }
        let (settings, world) = self.weld_preview_plan(params).ok()??;
        if !runs_on_parts(&settings) {
            return None;
        }
        let shown = self.previewed_weld_beads(&settings, &world).map(|(beads, ..)| beads);
        let beads = shown.or_else(|| self.drafted_weld_beads(&settings, &world))?;
        let boxes: Vec<Aabb3> = beads.iter().filter_map(|b| b.exact_bounds().ok()).collect();
        let converted = self.converted_welds();
        let held = self.weld_beads.lock().ok()?;
        // (one that did not build on this model has been tried: nothing of it is on the way)
        let known = |weld: &solidcraft_doc::weld::WeldRecord| {
            held.built.get(&weld.id).is_some_and(|b| {
                if held.early.contains(&weld.id) {
                    b.beads.as_ref().is_ok_and(|beads| !beads.is_empty())
                } else {
                    shape_of(&b.settings) == shape_of(&weld.settings) && untouched(b, &world)
                }
            })
        };
        let awaited = |weld: &&solidcraft_doc::weld::WeldRecord| {
            !weld.suppressed && !converted.contains(&weld.id) && !known(weld) && may_share_run(&weld.settings, &boxes, &world)
        };
        self.doc.welds.iter().find(awaited).map(solidcraft_doc::weld::WeldRecord::name)
    }

    /// The stud weld `settings`, laid on `world` as `laid`, without the clicks on its studs that stand over a stud
    /// of another weld (w831), and what is told of each. `None` where there are none, or no others.
    pub(crate) fn studs_left(&self, settings: &WeldSettings, laid: BuiltWeld, world: &Arc<ModelState>) -> Option<(WeldSettings, Vec<WeldNotice>)> {
        use solidcraft_doc::weld_build::laid_runs;
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let boxes: Vec<Aabb3> = laid.bodies.iter().filter_map(|b| b.exact_bounds().ok()).collect();
        let count = laid.bodies.len();
        let mine = laid_runs(settings, &parts, laid);
        let mut over: BTreeMap<u32, String> = BTreeMap::new();
        for weld in self.doc.welds.iter().filter(|w| w.settings.weld_type == "stud") {
            let Some(there) = self.held_weld(weld.id, world).or_else(|| self.weld_laid_on(weld.id, world)) else { continue };
            if !feet_near(&boxes, &there.bodies, [settings, &weld.settings]) {
                continue;
            }
            for (stud, other, by) in mine.studs_over(&laid_runs(&weld.settings, &parts, there)) {
                let why = || format!("stud {other} of weld {} is already here, and their feet would overlap by {by:.2} mm", weld.name());
                over.entry(stud).or_insert_with(why);
            }
        }
        let gone: Vec<u32> = over.keys().copied().collect();
        let left = (!gone.is_empty() && gone.len() < count).then(|| mine.without_studs(settings, &gone))?;
        Some((left, over.into_iter().map(|(stud, why)| WeldNotice::StudLeftOut { stud, why }).collect()))
    }

    /// What to say of the studs of the edited weld `id`, `settings` laid on `world` as `laid`, that stand over a stud of
    /// another weld: a bigger foot, a click added. The edit stands, as nothing the user has is to go without a word.
    pub(crate) fn studs_over_others(&self, id: u64, settings: &WeldSettings, laid: BuiltWeld, world: &Arc<ModelState>) -> Vec<String> {
        use solidcraft_doc::weld_build::laid_runs;
        if settings.weld_type != "stud" {
            return Vec::new();
        }
        let parts: Vec<(&str, &Body)> = world.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let boxes: Vec<Aabb3> = laid.bodies.iter().filter_map(|b| b.exact_bounds().ok()).collect();
        let mine = laid_runs(settings, &parts, laid);
        let mut told = Vec::new();
        for weld in self.doc.welds.iter().filter(|w| w.id != id && !w.suppressed && w.settings.weld_type == "stud") {
            let Some(there) = self.held_weld(weld.id, world).or_else(|| self.weld_laid_on(weld.id, world)) else { continue };
            if !feet_near(&boxes, &there.bodies, [settings, &weld.settings]) {
                continue;
            }
            for (stud, other, by) in mine.studs_over(&laid_runs(&weld.settings, &parts, there)) {
                told.push(format!(
                    "Stud {stud} stands over stud {other} of weld {}: their feet overlap by {by:.2} mm. Move one of them, or take it out.",
                    weld.name()
                ));
            }
        }
        told
    }

    /// The stud welds told anew of studs that stand over one another, as the parts stand on `world`: a part was moved, and no weld
    /// edited. What they told of one that is out of the way now goes. Gives what none of them told before, each pair once.
    pub(crate) fn studs_told_anew(&self, world: &Arc<ModelState>) -> Vec<String> {
        let over = |n: &WeldNotice| match n {
            WeldNotice::Curved(text) if text.starts_with("Stud ") && text.contains(" stands over stud ") => Some(text.clone()),
            _ => None,
        };
        let studs: Vec<_> = self.doc.welds.iter().filter(|w| !w.suppressed && w.settings.weld_type == "stud").collect();
        // (all of it first: a weld is built again as soon as another is compared with it)
        let was: Vec<Vec<String>> =
            studs.iter().map(|w| self.weld_notices(w.id).iter().flat_map(|told| told.iter()).filter_map(over).collect()).collect();
        let of = |name: &str| format!(" of weld {name}:");
        let mut news: Vec<String> = Vec::new();
        for (n, weld) in studs.iter().enumerate() {
            let Some(laid) = self.held_weld(weld.id, world).or_else(|| self.weld_laid_on(weld.id, world)) else { continue };
            let told = self.studs_over_others(weld.id, &weld.settings, laid, world);
            let name = of(&weld.name());
            for text in &told {
                let pair = studs.iter().position(|other| text.contains(&of(&other.name())));
                // (the other one told of this pair before, or tells of it now)
                let known = was[n].contains(text) || pair.is_some_and(|other| other < n || was[other].iter().any(|t| t.contains(&name)));
                if !known {
                    news.push(text.clone());
                }
            }
            if let Ok(mut held) = self.weld_beads.lock()
                && let Some(built) = held.built.get_mut(&weld.id)
            {
                let rest = built.notices.iter().filter(|n| over(n).is_none()).cloned();
                let now: Vec<WeldNotice> = rest.chain(told.into_iter().map(WeldNotice::Curved)).collect();
                if built.notices[..] != now[..] {
                    built.notices = now.into();
                    held.told += 1;
                }
            }
        }
        news
    }

    /// Weld `id`'s beads as this session holds them for `world`, a draft's too: nothing is built. `None` where there is
    /// none to show of it yet.
    fn held_weld(&self, id: u64, world: &Arc<ModelState>) -> Option<BuiltWeld> {
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        let held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&id).filter(|b| b.failed.is_none() && shape_of(&b.settings) == shape_of(&weld.settings))?;
        if !held.early.contains(&id) && !untouched(built, world) {
            return None;
        }
        let beads = built.beads.as_ref().ok().filter(|beads| !beads.is_empty())?;
        Some(BuiltWeld { bodies: beads.iter().map(|b| b.body.clone()).collect(), notices: built.notices.to_vec() })
    }

    /// Weld `id` laid on `world`, for `weld.export`: its beads as this session holds them, else
    /// built here and kept for the view, as weld.status keeps what it builds. A weld that draws no
    /// beads (suppressed, or bodies now: `weld.to_bodies`) is laid without those bodies among its
    /// parts, and kept as beads it had before ([`WeldBeads::before`]), which the next call takes, as it
    /// takes those it was converted from. A fillet with penetration is laid without it
    /// ([`deposited_only`]), and kept so beside its own beads ([`WeldBeads::bare`]). `None` where the weld as it is saved does
    /// not build.
    /// Its spots put aside with their sheet are left out ([`spots_left_out`]); `None` where all of them are.
    pub(crate) fn weld_laid_on(&self, id: u64, world: &Arc<ModelState>) -> Option<BuiltWeld> {
        let built = self.laid_on(id, world)?;
        let (alone, key) = (spots_alone(&built.notices), solidcraft_doc::weld_follow::left_out_key(&self.doc));
        if alone == 0 || key == 0 {
            return Some(built);
        }
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        // (told already where the view tried it; not of one built just now)
        let tried = self.weld_beads.lock().ok()?.left_out.get(&id).filter(|(then, _)| *then == key).cloned();
        let why = tried.map_or_else(|| LeftOut::of(self, key).why(&weld.settings, world), |(_, why)| why);
        let Some(why) = why else { return Some(built) };
        let BuiltWeld { mut bodies, notices } = built;
        let notices = spots_left_out(&bodies.iter().collect::<Vec<_>>(), &notices, &why);
        bodies.truncate(bodies.len().saturating_sub(alone));
        (!bodies.is_empty()).then_some(BuiltWeld { bodies, notices })
    }

    /// `world` without the bodies weld `id` was made into: the parts it is laid on.
    pub(crate) fn without_its_bodies<'a>(&self, id: u64, world: &'a Arc<ModelState>) -> Cow<'a, Arc<ModelState>> {
        let own: BTreeSet<u64> = self.doc.weld_bodies.iter().filter(|b| b.weld == id).map(|b| b.feature).collect();
        let mut parts = Cow::Borrowed(world);
        if !own.is_empty() {
            Arc::make_mut(parts.to_mut()).bodies.retain(|b| !own.contains(&b.feature));
        }
        parts
    }

    /// [`Session::weld_laid_on`], the mark of every spot with no sheet among its beads.
    fn laid_on(&self, id: u64, world: &Arc<ModelState>) -> Option<BuiltWeld> {
        let weld = self.doc.welds.iter().find(|w| w.id == id)?;
        self.settle_saved_beads(world);
        let mut asked = self.with_seams(&weld.settings, None, world);
        asked.keep_measured(self.last_measured(weld));
        let settings = deposited_only(&asked);
        let fused = matches!(settings, Cow::Owned(_));
        let parts = self.without_its_bodies(id, world);
        let (early, stands) = {
            let held = self.weld_beads.lock().ok()?;
            let (early, mut stands) = (held.early.contains(&id), false);
            let same = |b: &&Built| shape_of(&b.settings) == shape_of(&weld.settings) && self.shows(b, id) && self.stands_as_built(b, &parts);
            let before = held.before.iter().filter(|(of, _)| *of == id).map(|(_, b)| b);
            if !early && let Some(built) = held.built.get(&id).into_iter().chain(before).find(same) {
                // (beads kept from before the weld stopped building are not laid here)
                let beads = built.beads.as_ref().ok().filter(|_| built.failed.is_none())?;
                if !fused {
                    return Some(BuiltWeld { bodies: beads.iter().map(|b| b.body.clone()).collect(), notices: built.notices.to_vec() });
                }
                stands = true;
            }
            (early, stands)
        };
        // (as it is saved first, with its penetration: without it another builder may take the joint
        // of a weld that does not build, which has no length and no mass)
        if !stands {
            let (bodies, notices) = build(&asked, &parts).ok()?;
            if !early && !bodies.is_empty() {
                if matches!(parts, Cow::Borrowed(_)) && !weld.suppressed {
                    self.keep_weld_beads(id, world, bodies.clone(), notices.clone());
                } else {
                    let built = self.built_apart(weld, weld.settings.clone(), &parts, bodies.clone(), notices.clone());
                    if let Ok(mut held) = self.weld_beads.lock() {
                        held.set_aside(id, built);
                    }
                }
            }
            if !fused {
                return Some(BuiltWeld { bodies, notices: notices.to_vec() });
            }
        }
        let bare = deposited_only(&weld.settings);
        let kept = self.weld_beads.lock().ok().and_then(|held| {
            let same = |b: &&Built| shape_of(&b.settings) == shape_of(&bare) && self.stands_as_built(b, &parts);
            let built = held.bare.iter().filter(|(of, _)| *of == id).map(|(_, b)| b).find(same)?;
            let beads = built.beads.as_ref().ok()?;
            Some(BuiltWeld { bodies: beads.iter().map(|b| b.body.clone()).collect(), notices: built.notices.to_vec() })
        });
        if kept.is_some() {
            return kept;
        }
        let (bodies, notices) = build(&settings, &parts).ok()?;
        if !bodies.is_empty() {
            let built = self.built_apart(weld, bare.into_owned(), &parts, bodies.clone(), notices.clone());
            if let Ok(mut held) = self.weld_beads.lock() {
                keep_newest(&mut held.bare, id, built);
            }
        }
        Some(BuiltWeld { bodies, notices: notices.to_vec() })
    }

    /// `beads`, laid on `world` as `settings` for `weld` and not drawn, to be kept apart: an opened design has none of a
    /// converted weld, and no design those of a weld without its penetration, and each `weld.export` built them again
    /// (W892, W921).
    fn built_apart(
        &self,
        weld: &solidcraft_doc::weld::WeldRecord,
        settings: WeldSettings,
        world: &Arc<ModelState>,
        beads: Vec<Body>,
        notices: Arc<[WeldNotice]>,
    ) -> Built {
        let name = weld.name();
        let beads = Ok(named(&name, &settings, beads));
        let (region, touches) = (region(&settings, world, &beads), touched(&settings, world, &beads));
        let (over, course) = (self.seams_beside(&settings, None, world), course(&settings, world));
        let (failed, seen, elsewhere) = (None, Vec::new(), None);
        Built {
            model: world.clone(),
            settings,
            over,
            inches: in_inches(&self.doc),
            name,
            beads,
            notices,
            course,
            region,
            failed,
            seen,
            touches,
            elsewhere,
            as_saved: None,
        }
    }

    /// Keep `beads`, built off the window thread as the preview of `settings` on `world`, with
    /// what its builder told of them: placing exactly that weld on that model (OK in the weld
    /// tool) then takes them as they are, and the bead is not built a second time on the window
    /// thread.
    pub fn keep_weld_preview(&self, settings: WeldSettings, world: &Arc<ModelState>, beads: Vec<Body>, notices: Arc<[WeldNotice]>) {
        let many = beads.iter().map(Body::edge_count).sum::<usize>() > MANY_EDGES;
        let of = solids(&beads);
        let mut long = many.then(|| (settings.clone(), beads.clone()));
        if let Ok(mut held) = self.weld_beads.lock() {
            // (solids are told apart by their addresses: a measure goes with the beads it was of)
            // An edited weld's own beads, shown as they are (W120), were measured when they were placed.
            let same = |b: &&Built| b.beads.as_ref().is_ok_and(|beads| beads.iter().map(|b| b.body.solid_id()).eq(of.iter().copied()));
            // (known by their solids' addresses, which a later bead may be given again: what was measured before goes)
            let known = held.built.values().find(same).map(|b| (of.clone(), (b.region.clone(), b.touches.clone())));
            held.measured = known.filter(|_| many);
            if held.measured.is_some() {
                long = None;
            }
            held.previewed = Some((Arc::downgrade(world), settings, beads));
            held.previewed_notices = notices;
            held.drafted = None;
            held.refused = None;
            held.measuring = long.as_ref().map(|_| of.clone());
        }
        let Some((settings, beads)) = long else { return };
        // (with no thread to be had, the guard dropped with the closure says it is over)
        let (done, world) = (Measuring(self.weld_beads.clone(), of), world.clone());
        let _ = solidcraft_kernel::kernel_thread("weld-reach").spawn(solidcraft_kernel::held_kernel::carrying(move || {
            let beads = Ok(named("", &settings, beads));
            let reach = (region(&settings, &world, &beads), touched(&settings, &world, &beads));
            if let Ok(mut held) = done.0.lock()
                && held.measuring.as_ref() == Some(&done.1)
            {
                held.measured = Some((done.1.clone(), reach));
            }
        }));
    }

    /// Keep the `steps` of the preview just kept ([`Session::keep_weld_preview`]): each of these welds too is placed as it is.
    pub fn keep_weld_steps(&self, steps: Vec<WeldStep>, world: &Arc<ModelState>) {
        if let Ok(mut held) = self.weld_beads.lock() {
            let kept = |one: WeldStep| (Some((Arc::downgrade(world), one.settings, one.beads)), one.notices);
            held.previewed_steps = steps.into_iter().map(kept).collect();
        }
    }

    /// Whether the previewed beads are still being measured ([`Session::keep_weld_preview`]):
    /// placing them now would measure them on the window thread.
    pub fn weld_preview_measuring(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.measuring.is_some())
    }

    /// Whether weld `id` is `settings` as it stands but for its look ([`same_weld`]), its beads
    /// built from it and current on `world`: nothing of it is to be built (W120).
    pub(crate) fn weld_stands(&self, id: u64, settings: &WeldSettings, world: &Arc<ModelState>) -> bool {
        self.standing_beads(id, settings, world).is_some()
    }

    fn standing_beads(&self, id: u64, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<BuiltWeld> {
        let weld = self.doc.welds.iter().find(|w| w.id == id).filter(|w| same_weld(&w.settings, settings))?;
        // (the pick of an edge cut since stands for all its pieces: the one piece left of them, though
        // it is the pick saved, is another weld)
        let count = |s: &WeldSettings| s.picks.values().map(Vec::len).sum::<usize>();
        if self.weld_to_edit(id).is_some_and(|(now, _)| count(&now) != count(settings)) {
            return None;
        }
        let held = self.weld_beads.lock().ok()?;
        if held.early.contains(&id) {
            return None;
        }
        let built = held.built.get(&id).filter(|b| b.failed.is_none() && shape_of(&b.settings) == shape_of(&weld.settings))?;
        let beads = built.beads.as_ref().ok().filter(|beads| !beads.is_empty() && self.stands_as_built(built, world))?;
        Some(BuiltWeld { bodies: beads.iter().map(|b| b.body.clone()).collect(), notices: built.notices.to_vec() })
    }

    /// The preview of weld `id` opened to be edited, while the panel changes only its look: the
    /// beads it has ([`Session::weld_stands`]). `None` where it has to be built.
    pub fn standing_weld_preview(&self, id: u64, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<WeldPreview> {
        preview_of(Ok(self.standing_beads(id, settings, world)?), settings, world).ok()
    }

    /// Weld `id`, edited in its look only, keeps its beads in the look it has now.
    pub(crate) fn restyle_weld(&self, id: u64) {
        let Some(weld) = self.doc.welds.iter().find(|w| w.id == id) else { return };
        let Ok(mut held) = self.weld_beads.lock() else { return };
        let held = &mut *held;
        if let Some(built) = held.built.get_mut(&id) {
            built.settings = weld.settings.clone();
            paint(&mut built.beads, &built.settings, held.standard);
            held.shown = None;
        }
    }

    /// The first of the welds `taken` that the weld `p` (weld.create's) asks for takes in without covering all
    /// of it, by its name (W125): its From/To ends before that weld does. The gaps of a row of lengths leave
    /// nothing out. The Weld panel's answer where it has one ([`Session::keep_weld_cover`]), else worked out here.
    pub(crate) fn weld_not_covered(&self, p: &serde_json::Value, taken: &[u64]) -> Option<String> {
        self.cover(p, taken)?.map_or_else(|known| known, |check| check.missed())
    }

    /// What tells whether the weld `p` asks for covers all of the welds `taken` in, nothing built yet: for a thread of
    /// its own ([`WeldCover::missed`]), its answer to be kept. `None` where there is nothing to tell, or it is kept.
    pub fn weld_cover(&self, p: &serde_json::Value, taken: &[u64]) -> Option<WeldCover> {
        self.cover(p, taken)?.ok()
    }

    /// Keep what `check` told: Done on just that weld then builds nothing for it on the window thread.
    pub fn keep_weld_cover(&self, check: &WeldCover, missed: Option<String>) {
        if let Ok(mut held) = self.weld_beads.lock() {
            let of = Some((Arc::downgrade(&check.world), check.asked.clone(), Vec::new()));
            held.covered = Covered { of, taken: check.taken.iter().map(|weld| (weld.id, weld.saved.clone())).collect(), missed };
        }
    }

    /// [`Session::weld_cover`], the answer kept as the error.
    fn cover(&self, p: &serde_json::Value, taken: &[u64]) -> Option<Result<WeldCover, Option<String>>> {
        let (asked, world) = self.weld_preview_plan(p).ok()??;
        asked.extent?;
        // (refused in the preview: Done is refused with its words, nothing is built for it, F9)
        if self.refused_weld(&asked, &world).is_some() {
            return None;
        }
        let welds: Vec<_> = self.doc.welds.iter().filter(|w| taken.contains(&w.id)).collect();
        if let Ok(held) = self.weld_beads.lock()
            && made_for(&held.covered.of, &asked, &world).is_some()
            && held.covered.taken.iter().map(|(id, saved)| (*id, saved)).eq(welds.iter().map(|w| (w.id, &w.settings)))
        {
            return Some(Err(held.covered.missed.clone()));
        }
        let whole = asked.spans_of(false).is_none() && asked.spans_of(true).is_none();
        let shown = self.previewed_weld_beads(&asked, &world).filter(|_| whole);
        let shown = shown.map(|(bodies, start, notices)| (BuiltWeld { bodies, notices: notices.to_vec() }, start));
        let early = self.weld_beads.lock().map(|held| held.early.clone()).unwrap_or_default();
        let bodies: Vec<&ModelBody> = world.bodies.iter().collect();
        let taken_in = |w: &&solidcraft_doc::weld::WeldRecord| {
            let beside = self.with_seams(&w.settings, None, &world);
            let from = deposited_only(&beside);
            // (a bead drawn as one with what it is fused into has no edge at the corner to read its run by)
            let held = matches!(from, Cow::Borrowed(_)) && !early.contains(&w.id);
            TakenIn {
                id: w.id,
                name: w.name(),
                saved: w.settings.clone(),
                now: solidcraft_doc::weld_follow::follow_picks(&solidcraft_doc::weld_follow::on_sketches(&w.settings, &world), &bodies)
                    .unwrap_or_else(|_| w.settings.clone()),
                laid: if held { self.held_weld(w.id, &world) } else { None },
                from: from.into_owned(),
                own: self.doc.weld_bodies.iter().filter(|b| b.weld == w.id).map(|b| b.feature).collect(),
            }
        };
        let taken = welds.iter().map(taken_in).collect();
        Some(Ok(WeldCover { asked, world, shown, taken }))
    }

    /// The saved welds that the weld `settings`, an edit of `editing` if any, may be fused with, but for
    /// those of `besides`: the ones whose own beads this session holds. Which of them it is alike and runs
    /// on into is [`weld_to_fuse`]'s to tell, off the window thread.
    pub fn weld_fuse_candidates(&self, settings: &WeldSettings, editing: Option<u64>, besides: &[u64]) -> Vec<FuseCandidate> {
        let converted = self.converted_welds();
        // (an edited weld whose joint was picked anew goes into no weld made before it: weld.create takes a
        // weld in with the picks it was saved with)
        let own = self.doc.welds.iter().find(|w| Some(w.id) == editing);
        let moved = own.filter(|w| !crate::cmd::weld::has_picks_of(self, settings, w)).map(|w| w.id);
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        let mut out = Vec::new();
        for w in self.doc.welds.iter().filter(|w| w.settings.weld_type == settings.weld_type && !w.suppressed) {
            if moved.is_some_and(|own| w.id < own) || besides.contains(&w.id) || converted.contains(&w.id) || held.early.contains(&w.id) {
                continue;
            }
            let built = held.built.get(&w.id).filter(|b| b.failed.is_none() && shape_of(&b.settings) == shape_of(&w.settings));
            if let Some((built, Ok(beads))) = built.map(|b| (b, &b.beads))
                && !beads.is_empty()
            {
                let bodies = beads.iter().map(|b| b.body.clone()).collect();
                out.push((w.id, w.name(), w.settings.clone(), BuiltWeld { bodies, notices: built.notices.to_vec() }));
            }
        }
        out
    }

    /// Say that the weld `settings` on `world` is being worked out off the window thread, with
    /// `beads` to show until then: placing it meanwhile does not wait, and the view builds its
    /// beads in the background ([`Session::take_weld_news`]).
    pub fn keep_weld_draft(&self, settings: WeldSettings, world: &Arc<ModelState>, beads: Vec<Body>) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.drafted = Some((Arc::downgrade(world), settings, beads));
        }
    }

    /// What can be shown by now of the weld being worked out ([`Session::keep_weld_draft`]).
    pub fn show_weld_draft(&self, beads: &[Body]) {
        if let Ok(mut held) = self.weld_beads.lock()
            && let Some((.., shown)) = &mut held.drafted
        {
            *shown = beads.to_vec();
        }
    }

    /// No weld is being worked out any more.
    pub fn drop_weld_draft(&self) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.drafted = None;
            // nor are the beads previewed before, where they are still being measured: Done on what
            // is asked now does not wait for that (W122)
            if held.measuring.take().is_some() {
                held.previewed = None;
            }
        }
    }

    /// What [`Session::keep_weld_draft`] kept, when it is for `settings` on `world`.
    pub(crate) fn drafted_weld_beads(&self, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<Vec<Body>> {
        made_for(&self.weld_beads.lock().ok()?.drafted, settings, world).map(|(beads, _)| beads)
    }

    /// Keep why the preview of `settings` on `world` was refused: placing exactly that weld on
    /// that model is refused with it, not built again on the window thread (F9: Done held the
    /// window 6-21 s only to be refused).
    pub fn keep_weld_refusal(&self, settings: WeldSettings, world: &Arc<ModelState>, why: String) {
        if let Ok(mut held) = self.weld_beads.lock() {
            (held.refused, held.refused_why) = (Some((Arc::downgrade(world), settings, Vec::new())), why);
            (held.previewed, held.drafted) = (None, None);
            (held.measuring, held.measured) = (None, None);
        }
    }

    /// Why [`Session::keep_weld_refusal`] kept the weld `settings` on `world` refused.
    pub(crate) fn refused_weld(&self, settings: &WeldSettings, world: &Arc<ModelState>) -> Option<String> {
        let held = self.weld_beads.lock().ok()?;
        made_for(&held.refused, settings, world).map(|_| held.refused_why.clone())
    }

    /// Whether command `spec` needs the welds tied to the model first ([`Session::tie_welds_to_model`]):
    /// the moves, and in an assembly any edit, since an edit solves its joints again. Where a view builds
    /// the beads beside the window (W121) an edit that they change nothing of does not wait for them:
    /// only joints and moves read what a bead touches.
    pub(crate) fn needs_weld_ties(&self, spec: &crate::CommandSpec) -> bool {
        // (hiding or showing leaves the document alone: no joint is solved again)
        // (W966: nor do these, which only list what there is)
        let lists = ["assembly.bom", "assembly.intended_contact.list", "motion.list", "occurrence.properties"];
        if self.doc.welds.is_empty() || spec.id == "browser.visibility" || lists.contains(&spec.id) {
            return false;
        }
        let of = |families: &[&str]| families.iter().any(|p| spec.id.starts_with(p));
        if of(&["joint.", "occurrence.", "assembly.", "motion."]) || ["solid.move", "solid.align"].contains(&spec.id) {
            return true;
        }
        if !spec.undoable || self.doc.occurrences.is_empty() {
            return false;
        }
        let converted = self.converted_welds();
        let Ok(held) = self.weld_beads.lock() else { return true };
        if held.asked.is_none() {
            return true;
        }
        // (with what the beads finished since the last picture touch)
        self.share_touches(&held);
        if self.doc.assembly.joints.is_empty() {
            // no joint, no solve; but these may bring joints along, or run a move again
            let brings = of(&["component.", "parts."]) && !["component.create", "component.activate"].contains(&spec.id);
            return brings || spec.id == "timeline.redefine";
        }
        // a weld command changes no part: solved again, the joints find every part where it is, unless
        // one of them could not hold before. A design just opened was not solved, so that is not known
        // yet: a weld without a bead since may be what holds a part against such a joint.
        let unknown = |w: &solidcraft_doc::weld::WeldRecord| !w.suppressed && !converted.contains(&w.id) && !held.built.contains_key(&w.id);
        // (the beads themselves are made bodies: needed all the same)
        let bodies = spec.id == "weld.to_bodies";
        !spec.id.starts_with("weld.") || bodies || !self.joint_issues.is_empty() || self.doc.welds.iter().any(unknown)
    }

    /// Whether `spec`, which needs the welds tied ([`Session::needs_weld_ties`]), can run before their beads are built
    /// (W121): only its joint solve reads what they touch, so they are tied when that would move a part
    /// ([`Session::tie_welds_late`]). Not a move, which takes the welded parts along itself, nor a configuration, which
    /// compares two solves of its own, nor a program's edit, with no view to build the beads.
    pub(crate) fn weld_ties_can_wait(&self, spec: &crate::CommandSpec) -> bool {
        let reads = ["joint.", "occurrence.", "assembly.", "motion.", "weld.", "config."].iter().any(|p| spec.id.starts_with(p))
            || ["solid.move", "solid.align", "timeline.redefine"].contains(&spec.id);
        // (of the weld commands those that place no weld, so that the welds tied after them are those tied before)
        let places_none = spec.id.starts_with("weld.symbol.")
            || ["weld.delete", "weld.execution_class", "weld.procedure.set", "weld.rename", "weld.renumber"].contains(&spec.id);
        // (nor these, which note something down and move no part: only the solve after them may, W966)
        let notes = ["assembly.bom.", "assembly.intended_contact."].iter().any(|p| spec.id.starts_with(p))
            || ["motion.delete", "motion.study", "occurrence.bom_type"].contains(&spec.id);
        let reads = reads && !places_none && !notes;
        !reads && self.weld_beads.lock().is_ok_and(|held| held.asked.is_some())
    }

    /// The model as it is, where a weld has no beads built on it yet: what it ties is not known.
    pub(crate) fn world_without_weld_ties(&self) -> Option<Arc<ModelState>> {
        let world = self.world_state().ok()?;
        let converted = self.converted_welds();
        let held = self.weld_beads.lock().ok()?;
        let here = Arc::downgrade(&world);
        let known = |w: &solidcraft_doc::weld::WeldRecord| {
            let built = held.built.get(&w.id).filter(|b| b.settings == w.settings);
            built.is_some_and(|b| b.seen.iter().any(|seen| seen.ptr_eq(&here)) || self.stands_as_built(b, &world))
        };
        let all = self.doc.welds.iter().filter(|w| !w.suppressed && !converted.contains(&w.id)).all(known);
        (!all).then(|| world.clone())
    }

    /// Tie the welds to the model from before the edit that runs now, if it did not wait for their beads and `solved`,
    /// the joints solved without them, moves a part or finds other joints in error or conflict than there were. True:
    /// solve again.
    pub(crate) fn tie_welds_late(&mut self, solved: &solidcraft_doc::joints::Solution) -> bool {
        if self.late_ties.from.is_none() {
            return false;
        }
        let next = self.doc.with_joint_solution(solved);
        let moves = next.is_some_and(|next| crate::joint_solve_moved(&self.doc.occurrences, &next.occurrences));
        if !moves && *self.joint_issues == crate::JointIssues::of(solved) {
            return false;
        }
        let Some(world) = self.late_ties.from.take() else { return false };
        if self.late_ties.probe {
            self.late_ties.want();
            return false;
        }
        self.weld_beads_on(world, false, false);
        true
    }

    /// Whether the edits `commands`, run here now, would build beads first: one is still to be built, and one of them
    /// reads what it touches, or the joints solved after it move a part or hold otherwise ([`Session::tie_welds_late`]).
    /// Found by running them on a copy that builds none; what they evaluate stays in the cache for the run itself. For a
    /// window that has them wait until the beads are ready (W121). False for a command given a file, which a copy would
    /// write or read as well, and for the frame of a drag.
    pub fn edits_wait_for_weld_beads(&self, commands: &[(String, serde_json::Value)]) -> bool {
        // (those that write part files: a copy would write them, and the run itself then finds them there. They move no part,
        // so the joints solved after them do what they do after any edit: a parameter added stands in)
        let writes = |id: &str| ["component.extract", "component.save_part", "component.split_all"].contains(&id);
        if commands.iter().any(|(id, _)| writes(id)) {
            let stand_in = serde_json::json!({"name": "solved_after", "expression": "1 mm"});
            let others = commands.iter().filter(|(id, _)| !writes(id)).cloned();
            let instead: Vec<_> = others.chain([("parameters.add".to_owned(), stand_in)]).collect();
            return self.edits_wait_for_weld_beads(&instead);
        }
        let once = |params: &serde_json::Value| {
            let file = ["path", "folder"].iter().any(|key| params.get(key).is_some_and(serde_json::Value::is_string));
            file || params.get("live").and_then(serde_json::Value::as_bool) == Some(true)
        };
        let ties = |id: &str| crate::find_command(id).is_some_and(|spec| spec.undoable && self.needs_weld_ties(spec));
        if commands.iter().any(|(_, params)| once(params)) || !commands.iter().any(|(id, _)| ties(id)) {
            return false;
        }
        if !self.weld_beads.lock().is_ok_and(|held| held.asked.is_some()) || self.world_without_weld_ties().is_none() {
            return false;
        }
        let waits_anyway = |id: &str| crate::find_command(id).is_some_and(|spec| ties(id) && !self.weld_ties_can_wait(spec));
        if commands.iter().any(|(id, _)| waits_anyway(id)) {
            return true;
        }
        let mut copy = self.scratch();
        copy.late_ties = LateTies::probe();
        for (id, params) in commands {
            // (refused: the run itself says why)
            if copy.execute(id, params).is_err() || copy.late_ties.wanted() {
                break;
            }
        }
        copy.late_ties.wanted()
    }

    /// The thickness of the thinnest sheet among the parts `settings` is picked on, to 0.01 mm: a sheet metal part's own,
    /// or a solid's that reads as sheet ([`sheet_solid`]). None on no sheet.
    pub(crate) fn picked_sheet(&self, settings: &WeldSettings) -> Option<f64> {
        let (world, model) = (self.world_state().ok()?, self.model.state());
        let picked: BTreeSet<&str> = settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
        let thick = |b: &ModelBody| {
            let name = b.source_name.as_deref().unwrap_or(&b.name);
            match model.surface_sheets.iter().find(|s| s.body == name) {
                Some(s) => Some(s.sheet.thickness).filter(|t| t.is_finite() && *t > 0.0),
                None => sheet_solid(b, 3.0 * std::f64::consts::SQRT_2),
            }
        };
        let thinnest = picked.into_iter().filter_map(|name| thick(world.body(name)?)).reduce(f64::min)?;
        Some((thinnest * 100.0).round() / 100.0).filter(|t| *t > 0.0)
    }

    /// [`Session::scratch`] that builds no bead: its joints hold what the beads there are touch. For a picture the
    /// window works out itself while it draws (W966).
    pub fn scratch_building_no_beads(&self) -> Session {
        let mut copy = self.scratch();
        copy.late_ties = LateTies::probe();
        copy
    }

    /// [`Session::scratch`] with beads and ties of its own, for a thread to build on: what the design's view draws and what
    /// its welds hold stay as they are, and nothing here waits for it (H15).
    pub fn scratch_with_own_beads(&self) -> Session {
        let mut copy = self.scratch();
        let mut own = WeldBeads::default();
        if let Ok(held) = self.weld_beads.lock() {
            own.standard = held.standard;
            own.built.clone_from(&held.built);
        }
        copy.weld_beads = Arc::new(Mutex::new(own));
        let ties = self.doc.weld_touches.lock().map(|ties| ties.clone()).unwrap_or_default();
        copy.doc_mut().weld_touches = Arc::new(Mutex::new(ties));
        copy.late_ties = LateTies::default();
        copy
    }

    /// Put this copy, which samples a study, on beads and ties of its own, made once and kept in `own` from one model of
    /// the study to the next: a configuration's beads are built there, and the design's own stay (H40).
    pub(crate) fn on_own_beads(&mut self, own: &mut Option<Box<Session>>) {
        if self.doc.welds.is_empty() || self.late_ties.probe {
            return;
        }
        let own = own.get_or_insert_with(|| Box::new(self.scratch_with_own_beads()));
        self.weld_beads = own.weld_beads.clone();
        self.doc_mut().weld_touches = own.doc.weld_touches.clone();
    }

    /// Whether a copy that builds no bead ([`Session::scratch_building_no_beads`]) missed one that its joints read.
    pub fn lacks_weld_beads(&self) -> bool {
        self.late_ties.wanted()
    }

    /// Tie the welds to the model a step of a motion study has just put on, another configuration's or that of other
    /// parameters: there a weld holds what its beads touch there (H15).
    pub(crate) fn tie_welds_to_step(&mut self) {
        if self.doc.welds.is_empty() {
            return;
        }
        if self.late_ties.probe {
            if self.world_without_weld_ties().is_some() {
                self.late_ties.want();
            }
        } else {
            self.tie_welds_to_model();
        }
    }

    /// Bring every weld's beads up to the model as it is now (built where never built, the CLI
    /// draws none, or built again where the model changed under them), so the parts each weld's
    /// beads touch, which it ties ([`touched`]), are those of this model before a command moves
    /// or solves parts: a spot picked on its top sheet holds the sheet under it, and lets it go
    /// once an edit moved it away, the same in the app and the CLI. Beads current for this model
    /// (the view's) are taken as they are.
    pub(crate) fn tie_welds_to_model(&self) {
        if let Ok(world) = self.world_state() {
            // (nothing is cut for it: what a bead touches is read from the whole one)
            self.weld_beads_on(world, false, false);
        }
    }

    /// What each converted weld ties ([`Session::converted_welds`]): its bodies, and the parts its
    /// beads touched when they were made.
    fn converted_ties(&self) -> BTreeMap<u64, BTreeSet<String>> {
        let mut ties: BTreeMap<u64, BTreeSet<String>> = BTreeMap::new();
        let converted = self.converted_welds();
        if converted.is_empty() {
            return ties;
        }
        let mut made = BTreeMap::new();
        for b in self.doc.weld_bodies.iter().filter(|b| converted.contains(&b.weld)) {
            made.insert(b.feature, b.weld);
            ties.entry(b.weld).or_default().extend(b.touched.iter().cloned());
        }
        for body in &self.model.state().bodies {
            if let Some(weld) = made.get(&body.feature) {
                ties.entry(*weld).or_default().insert(body.name.clone());
            }
        }
        ties
    }

    /// Give the design the parts each weld's kept beads touch, which it ties ([`touched`]), and
    /// what the converted ones tie.
    fn share_touches(&self, held: &WeldBeads) {
        let converted = self.converted_ties();
        let mut all: BTreeMap<u64, &BTreeSet<String>> = held.built.iter().map(|(id, b)| (*id, &b.touches)).collect();
        all.extend(converted.iter().map(|(id, parts)| (*id, parts)));
        let touches = || all.iter().map(|(id, parts)| (id, *parts)).filter(|(_, parts)| !parts.is_empty());
        // (looked at several times a frame: copied only when they changed)
        if let Ok(mut ties) = self.doc.weld_touches.lock()
            && !ties.iter().eq(touches())
        {
            *ties = touches().map(|(id, parts)| (*id, parts.clone())).collect();
        }
    }

    /// Weld `id` was placed before its beads were worked out: show `beads` until they are.
    pub(crate) fn keep_early_weld(&self, id: u64, beads: Vec<Body>) {
        let Some(weld) = self.doc.welds.iter().find(|w| w.id == id) else { return };
        let name = weld.name();
        let mut beads = Ok(named(&name, &weld.settings, beads));
        if let Ok(mut held) = self.weld_beads.lock() {
            if held.standard.is_some() {
                paint(&mut beads, &weld.settings, held.standard);
            }
            held.early.insert(id);
            held.newer.insert(id);
            held.news.push(WeldNews::Placed(name.clone()));
            // (built on an empty model, with no region: stale, so the view builds it)
            let model = Arc::new(ModelState::default());
            let touches = BTreeSet::new();
            let notices = Arc::from([]);
            held.keep(
                id,
                Built {
                    model,
                    settings: weld.settings.clone(),
                    over: Vec::new(),
                    inches: in_inches(&self.doc),
                    name,
                    beads,
                    notices,
                    course: None,
                    region: None,
                    failed: None,
                    seen: Vec::new(),
                    touches,
                    elsewhere: None,
                    as_saved: None,
                },
            );
            held.shown = None;
        }
    }

    /// Say that weld `name` was not made again on copies of its parts, and why; of several in a row the first is
    /// named and the others counted, as the status line shows one message (W59).
    pub(crate) fn tell_not_copied(&self, name: String, why: String) {
        let Ok(mut held) = self.weld_beads.lock() else { return };
        if let Some(WeldNews::NotCopied(.., more)) = held.news.last_mut() {
            *more += 1;
        } else {
            held.news.push(WeldNews::NotCopied(name, why, 0));
        }
    }

    /// The parts weld `id` is picked on and those its beads touch besides; none where it has no beads now.
    pub(crate) fn weld_touches(&self, id: u64) -> Option<BTreeSet<String>> {
        let held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&id)?;
        let picked = built.settings.picks.values().flatten().filter_map(|pick| pick.body.clone());
        Some(picked.chain(built.touches.iter().cloned()).collect())
    }

    /// The parts of `world` that stand near weld `of`, and those near where `by` moves it, as [`Session::lend_weld_beads`]
    /// counts them; none where its beads are not those it has on `world`.
    pub(crate) fn weld_beside<'a>(&self, of: u64, by: &Mat, world: &'a Arc<ModelState>) -> Option<[BTreeSet<&'a str>; 2]> {
        let held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&of).filter(|_| !held.early.contains(&of))?;
        if built.failed.is_some() || !self.stands_as_built(built, world) {
            return None;
        }
        let was = built.region.as_ref()?;
        let there: Vec<Aabb3> = was.iter().map(|r| moved_box(r, by)).collect();
        Some([near(world, was), near(world, &there)])
    }

    /// Give the weld.create that follows the beads of the weld `settings`, which is weld `of` moved by `by`, and not
    /// turned, onto copies of its parts on `world`: the original's beads moved, taken as a preview's are, so that a
    /// pattern of many copies builds none (W59). `twins`: the parts moved by `by`, each with its copy. Nothing is
    /// given, and the weld is built there, where a part near the original has no copy there or something else stands
    /// near the copy, where a weld beside it shapes it, and where its builder told of a part by name.
    pub(crate) fn lend_weld_beads(&self, of: u64, settings: &WeldSettings, by: &Mat, twins: &BTreeMap<&str, &str>, world: &Arc<ModelState>) -> bool {
        self.lent_beads(of, settings, by, twins, world).is_some()
    }

    fn lent_beads(&self, of: u64, settings: &WeldSettings, by: &Mat, twins: &BTreeMap<&str, &str>, world: &Arc<ModelState>) -> Option<()> {
        let weld = self.doc.welds.iter().find(|w| w.id == of)?;
        if !self.seams_beside(settings, None, world).is_empty() {
            return None;
        }
        let mut held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&of).filter(|b| b.failed.is_none() && b.lost() == 0 && b.over.is_empty())?;
        if held.early.contains(&of) || shape_of(&built.settings) != shape_of(&weld.settings) || !self.stands_as_built(built, world) {
            return None;
        }
        let was = built.region.as_ref()?;
        let region: Vec<Aabb3> = was.iter().map(|r| moved_box(r, by)).collect();
        let twin = |name: &str| twins.get(name).copied();
        let copies = near(world, was).into_iter().map(twin).collect::<Option<BTreeSet<&str>>>()?;
        if copies != near(world, &region) {
            return None;
        }
        let told = serde_json::to_string(&*built.notices).ok()?;
        if twins.keys().any(|name| told.contains(*name)) {
            return None;
        }
        let moved = |b: &ModelBody| solidcraft_kernel::place_matrix(&b.body, *by).ok();
        let beads = built.beads.as_ref().ok()?.iter().map(moved).collect::<Option<Vec<Body>>>().filter(|beads| !beads.is_empty())?;
        let notices: Arc<[WeldNotice]> = built.notices.iter().map(|told| places_told::moved(told, by)).collect();
        let touches = built.touches.iter().map(|name| twin(name).map(String::from)).collect::<Option<BTreeSet<String>>>()?;
        // (measured with the original: its boxes moved, and the copies of the parts it touches)
        held.measured = Some((solids(&beads), (Some(region), touches)));
        (held.measuring, held.drafted, held.refused) = (None, None, None);
        held.previewed_notices = notices;
        held.previewed = Some((Arc::downgrade(world), settings.clone(), beads));
        Some(())
    }

    /// What to tell the user of welds placed before their beads were worked out, each once.
    pub fn take_weld_news(&self) -> Vec<WeldNews> {
        let mut news = self.weld_beads.lock().map(|mut held| std::mem::take(&mut held.news)).unwrap_or_default();
        // (nothing of a weld undone or deleted while its beads were worked out)
        news.retain(|news| {
            let (WeldNews::Placed(name)
            | WeldNews::Ready(name)
            | WeldNews::Failed(name, _)
            | WeldNews::Hidden(name, _)
            | WeldNews::AsSaved(name, _)
            | WeldNews::BuiltAgain(name, _)
            | WeldNews::NotCopied(name, ..)) = news;
            self.doc.welds.iter().any(|w| w.name() == *name)
        });
        news
    }

    /// The beads kept by [`Session::keep_weld_preview`], when they are the beads of `settings`
    /// on `world`, the `start` picks the preview saved (T345), for the weld to keep, and what its
    /// builder told of them.
    pub(crate) fn previewed_weld_beads(
        &self,
        settings: &WeldSettings,
        world: &Arc<ModelState>,
    ) -> Option<(Vec<Body>, Option<Vec<WeldPick>>, Arc<[WeldNotice]>)> {
        let held = self.weld_beads.lock().ok()?;
        let steps = held.previewed_steps.iter().map(|(kept, notices)| (kept, notices));
        let mut kept = std::iter::once((&held.previewed, &held.previewed_notices)).chain(steps);
        kept.find_map(|(kept, notices)| made_for(kept, settings, world).map(|(beads, start)| (beads, start, notices.clone())))
    }

    /// The beads `weld.create` with `params` would place on the model as it is now (the Weld
    /// panel's preview while it is filled in), or why it would place none. No picks: no beads.
    pub fn weld_preview(&self, params: &serde_json::Value) -> Result<Vec<Body>, String> {
        match self.weld_preview_plan(params)? {
            Some((settings, world)) => build_weld_preview(&settings, &world),
            None => Ok(Vec::new()),
        }
    }

    /// The settings `weld.create` with `params` saves (sizes evaluated, checked), or why they are
    /// refused; nothing built or saved.
    pub fn weld_settings(&self, params: &serde_json::Value) -> Result<WeldSettings, String> {
        crate::cmd::weld::settings_of(self, params).map_err(|e| e.to_string())
    }

    /// What [`Session::weld_preview`] builds, read quickly: the weld's settings and the model, or
    /// None when it has no picks; why not when `params` are not a weld.
    pub fn weld_preview_plan(&self, params: &serde_json::Value) -> Result<Option<(WeldSettings, Arc<ModelState>)>, String> {
        let mut settings = self.weld_settings(params)?;
        if !crate::cmd::weld::has_place(&settings) {
            return Ok(None);
        }
        let world = self.world_state().map_err(|e| e.to_string())?;
        if params.get("replace").is_some()
            && let Some(why) = self.edited_in_flat(&settings, &world)
        {
            return Err(why);
        }
        // the picks weld.create adds, added here as well: a preview without them was never the weld
        // Done places, which was built again on the window thread (W121)
        solidcraft_doc::weld_path::chain_edge_picks(&mut settings, &world);
        solidcraft_doc::weld_path::seam_clicks_on_sketch(&mut settings, &world);
        let replaced = params.get("replace").and_then(serde_json::Value::as_u64);
        settings.over = self.seams_beside(&settings, replaced, &world);
        settings.inches = in_inches(&self.doc);
        settings.halves = self.halves_kept(&settings, replaced, &world);
        Ok(Some((settings, world)))
    }

    /// The halves of its parts, cut in two since, that the weld `replaced`, edited to `settings`, goes on over on `world`
    /// ([`WeldSettings::halves`]): told by the names its picks are saved with, which the panel sends none of. None for a
    /// new weld, which is on the parts as they are.
    pub(crate) fn halves_kept(&self, settings: &WeldSettings, replaced: Option<u64>, world: &ModelState) -> Vec<Vec<String>> {
        let Some((now, _)) = replaced.and_then(|id| self.weld_to_edit(id)) else { return Vec::new() };
        let mut named = settings.clone();
        for (group, picks) in &mut named.picks {
            for pick in picks.iter_mut().filter(|p| p.name.is_none()) {
                let same = |p: &&WeldPick| (&p.body, p.index, p.edge, p.face) == (&pick.body, pick.index, pick.edge, pick.face);
                let name = now.picks.get(group).and_then(|was| was.iter().find(same)).and_then(|p| p.name.clone());
                pick.name = name;
            }
        }
        solidcraft_doc::weld_follow::halves(&named, &world.bodies.iter().collect::<Vec<_>>())
    }

    /// The design's butt and edge welds that are drawn, but for `besides` and those of `converted`, bodies now
    /// ([`Session::converted_welds`]).
    fn seams<'a>(&'a self, besides: Option<u64>, converted: &'a BTreeSet<u64>) -> impl Iterator<Item = &'a WeldSettings> {
        let drawn = move |w: &&solidcraft_doc::weld::WeldRecord| !w.suppressed && Some(w.id) != besides && !converted.contains(&w.id);
        let settings = self.doc.welds.iter().filter(drawn).map(|w| &w.settings);
        settings.filter(|s| matches!(s.weld_type.as_str(), "butt" | "edge") && s.path.is_none())
    }

    /// The butt and edge welds a fillet of `settings` may run on over on `world` ([`WeldSettings::over`]), as
    /// they are there: those whose parts all stand at one of its own (B42-1). Not the weld `besides`, which
    /// the fillet takes the place of. None for another weld.
    pub(crate) fn seams_beside(&self, settings: &WeldSettings, besides: Option<u64>, world: &ModelState) -> Vec<WeldSettings> {
        if settings.weld_type != "fillet" || settings.path.is_some() {
            return Vec::new();
        }
        let converted = self.converted_welds();
        let mut seams = self.seams(besides, &converted).peekable();
        if seams.peek().is_none() {
            return Vec::new();
        }
        let bounds = |pick: &WeldPick| world.body(pick.body.as_deref()?)?.body.exact_bounds().ok();
        let own: Vec<Aabb3> = settings.picks.values().flatten().filter_map(bounds).collect();
        let parts: Vec<&ModelBody> = world.bodies.iter().collect();
        let beside = |seam: &&WeldSettings| {
            let on: Vec<Aabb3> = ["groove", "line"].into_iter().filter_map(|group| seam.picks.get(group)).flatten().filter_map(bounds).collect();
            !on.is_empty() && own.iter().any(|o| on.iter().all(|b| !apart(o, b, CLEAR_MM)))
        };
        // (their look, which no builder reads, is no reason to build the fillet again)
        let there = |seam: &WeldSettings| {
            let now = shape_of(&solidcraft_doc::weld_follow::follow_picks(seam, &parts).ok()?);
            // shortcut: a weld between limits is as long here as it was saved; take what they last measured when a
            // fillet over one turns up
            Some(WeldSettings { extent: seam.extent, limits: None, ..now })
        };
        seams.filter(beside).filter_map(there).collect()
    }

    /// `settings` with the welds beside them ([`Session::seams_beside`]), as their builder is asked for them.
    pub(crate) fn with_seams(&self, settings: &WeldSettings, besides: Option<u64>, world: &ModelState) -> WeldSettings {
        WeldSettings { over: self.seams_beside(settings, besides, world), inches: in_inches(&self.doc), ..settings.clone() }
    }

    /// Whether `built` still holds the beads of its weld on `world` ([`untouched`]), the welds beside it as
    /// they were too.
    fn stands_as_built(&self, built: &Built, world: &Arc<ModelState>) -> bool {
        self.in_its_unit(built) && untouched(built, world) && built.over == self.seams_beside(&built.settings, None, world)
    }

    /// Whether `built` may be shown as weld `id`'s beads: not another build's once the rebuilt ones are asked for.
    fn shows(&self, built: &Built, id: u64) -> bool {
        built.as_saved.is_none() || !self.doc.beads_rebuilt.contains(&id)
    }

    /// The welds whose beads are shown as they were saved because this build makes others, by id and name.
    pub fn beads_as_saved(&self) -> Vec<(u64, String)> {
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        let kept = |id: &u64| held.built.get(id).is_some_and(|b| self.shows(b, *id) && b.as_saved.as_ref().is_some_and(|s| s.why.is_some()));
        self.doc.welds.iter().filter(|w| !w.suppressed && kept(&w.id)).map(|w| (w.id, w.name())).collect()
    }

    /// How the bead this build makes of weld `id` differs from the saved one it shows; none where it shows its own.
    pub(crate) fn bead_as_saved(&self, id: u64) -> Option<String> {
        let held = self.weld_beads.lock().ok()?;
        held.built.get(&id).filter(|b| self.shows(b, id))?.as_saved.as_ref()?.why.clone()
    }

    /// Build the beads another build saved here now, on `world`, and compare them ([`kept_as_saved`]), and take back
    /// those an undo shows again: for a command that reads beads before a view has.
    pub(crate) fn settle_saved_beads(&self, world: &Arc<ModelState>) {
        let waits = |held: &WeldBeads| {
            held.built.values().any(|b| b.as_saved.as_ref().is_some_and(|s| s.why.is_none()))
                || held.before.iter().any(|(id, b)| b.as_saved.is_some() && self.shows(b, *id))
        };
        if self.weld_beads.lock().is_ok_and(|held| waits(&held)) {
            let _ = self.with_weld_beads(world.clone());
        }
    }

    /// Whether `built` holds in the design's unit as it is now: an AWS weld's limits are those of the unit it was built in,
    /// as is what was found of another one's joint where that hangs on the unit ([`WeldNotice::InspectedIn`]).
    fn in_its_unit(&self, built: &Built) -> bool {
        use solidcraft_doc::weld_tolerance::Family;
        let hangs = || built.notices.iter().any(|n| matches!(n, WeldNotice::InspectedIn { .. }));
        built.inches == in_inches(&self.doc) || (Family::of(&built.settings.symbol_standard) != Family::Aws && !hangs())
    }

    /// `world` with the beads of the shown welds added, weld blue, each named after its weld
    /// ("W1 fillet 1"). A weld that cannot be built adds nothing ([`Session::weld_problem`]).
    pub fn with_weld_beads(&self, world: Arc<ModelState>) -> Arc<ModelState> {
        self.weld_beads_on(world, false, true)
    }

    /// [`Session::with_weld_beads`] for the window thread: beads that have to be built again (the
    /// model changed under them, a design with welds was opened) are built on a thread of their
    /// own, and until they are ready each weld is drawn with the beads it had.
    /// [`Session::weld_beads_building`] says when to look again. Where no thread can be started
    /// (the web build) they are built in place.
    pub fn with_weld_beads_soon(&self, world: Arc<ModelState>) -> Arc<ModelState> {
        self.weld_beads_on(world, true, true)
    }

    /// Whether command `id` has to wait for beads still to be built ([`Session::needs_weld_ties`]), for a window that
    /// runs it once they are ready: run now it builds them first, where it runs. Beads out of date that nothing builds
    /// (no view draws them, a drawing is shown) are started here.
    pub fn waits_for_weld_beads(&self, id: &str) -> bool {
        self.waits_for_weld_beads_on(id, None)
    }

    /// [`Session::waits_for_weld_beads`] on `design`, the design's own world, while a frame of a drag is shown ahead of it.
    pub fn waits_for_weld_beads_on(&self, id: &str, design: Option<Arc<ModelState>>) -> bool {
        if !crate::find_command(id).is_some_and(|spec| self.needs_weld_ties(spec)) {
            return false;
        }
        // (no cut is waited for: what a bead touches is read from the whole one, [`shared`])
        if self.weld_beads.lock().is_ok_and(|held| held.building && !held.shared.cutting) {
            return true;
        }
        let Ok(world) = self.world_state() else { return false };
        let world = design.unwrap_or(world);
        // (on the very world the view draws where it is this one, an opened design's own picture: asked for two
        // worlds in turn, the build for one would stop for the other)
        let drawn = self.weld_beads.lock().ok().and_then(|held| held.asked.as_ref().and_then(Weak::upgrade));
        let this_one = |drawn: &Arc<ModelState>| {
            let same_path = |w: &solidcraft_doc::weld::WeldRecord| solidcraft_doc::weld_path::same_float_path(&w.settings, drawn, &world);
            changed(drawn, &world).is_empty() && self.doc.welds.iter().all(same_path)
        };
        let drawn = drawn.filter(this_one).unwrap_or_else(|| world.clone());
        let _ = self.with_weld_beads_soon(drawn);
        self.weld_beads.lock().is_ok_and(|held| held.building && (!held.shared.cutting || held.shared.behind))
    }

    /// `world`, parts of it shown where a drag brought them ahead of the design, with the beads as they were drawn last:
    /// nothing is built for it, and the build under way goes on. A weld with a part that is elsewhere there is left out.
    pub fn with_weld_beads_ahead(&self, world: Arc<ModelState>) -> Arc<ModelState> {
        let Ok(mut held) = self.weld_beads.lock() else { return world };
        if let Some((of, told, shown)) = &held.ahead
            && *told == held.told
            && of.ptr_eq(&Arc::downgrade(&world))
        {
            return shown.clone();
        }
        let Some(drawn) = held.asked.as_ref().and_then(Weak::upgrade).filter(|_| !self.welds_folder_hidden()) else { return world };
        let moved: BTreeSet<&str> = changed(&drawn, &world).iter().map(|b| b.name.as_str()).collect();
        let flat = self.flat_sheets();
        let mut shown = (*world).clone();
        for weld in self.doc.welds.iter().filter(|w| !w.suppressed && !self.weld_hidden(w.id) && held.put_aside(w.id).is_none()) {
            let Some(built) = held.built.get(&weld.id) else { continue };
            let picked = weld.settings.picks.values().flatten().filter_map(|p| p.body.as_deref());
            let left = picked.chain(built.touches.iter().map(String::as_str)).any(|part| moved.contains(part));
            if !left && solidcraft_doc::weld_follow::hidden_in_flat(&weld.settings, &flat, &drawn).is_none() {
                shown.bodies.extend(held.drawn(weld.id).iter().cloned());
            }
        }
        let shown = Arc::new(shown);
        let told = held.told;
        held.ahead = Some((Arc::downgrade(&world), told, shown.clone()));
        shown
    }

    /// The name of the first weld whose bead is still to be built on the model the view draws: what a waiting command
    /// waits for. (Asked every frame: no part is compared.)
    pub fn weld_awaited(&self) -> Option<String> {
        let converted = self.converted_welds();
        let held = self.weld_beads.lock().ok()?;
        let drawn = held.asked.as_ref()?;
        let there = |b: &Built| b.seen.iter().any(|w| w.ptr_eq(drawn)) || drawn.ptr_eq(&Arc::downgrade(&b.model));
        let built = |w: &solidcraft_doc::weld::WeldRecord| held.built.get(&w.id).is_some_and(|b| b.settings == w.settings && there(b));
        self.doc.welds.iter().find(|w| !w.suppressed && !converted.contains(&w.id) && !built(w)).map(solidcraft_doc::weld::WeldRecord::name)
    }

    /// Whether it is still being found out, off the window thread, which welds of a design just opened lie on another part
    /// ([`Session::weld_elsewhere`]): the window draws again soon, to show it.
    pub fn welds_looked_over(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.looking)
    }

    /// Whether beads are being built off the window thread ([`Session::with_weld_beads_soon`]).
    pub fn weld_beads_building(&self) -> bool {
        self.weld_beads.lock().is_ok_and(|held| held.building)
    }

    /// `parted`: each weld without the metal an earlier one lays there too ([`shared`]).
    fn weld_beads_on(&self, world: Arc<ModelState>, soon: bool, parted: bool) -> Arc<ModelState> {
        // (an exploded view shows no welds, Q201: its parts are only drawn apart, no joint is broken)
        if self.doc.welds.is_empty() || self.shown_apart() {
            return world;
        }
        let converted = self.converted_welds();
        let Ok(mut guard) = self.weld_beads.lock() else { return world };
        let mut held = &mut *guard;
        if soon {
            held.asked = Some(Arc::downgrade(&world));
        }
        let standard = held.standard;
        // the beads of a design just opened are drawn once their meshes are made
        if soon && !held.building && !held.from_file.is_empty() {
            let left_out = LeftOut::of(self, solidcraft_doc::weld_follow::left_out_key(&self.doc));
            let beads = std::mem::take(&mut held.from_file);
            held.meshing = self.doc.runs_on.run(|| mesh_ahead(&self.weld_beads, beads, left_out));
            held.building = held.meshing;
        }
        if soon && held.meshing {
            return world;
        }
        let gone = |id: &u64| converted.contains(id) || !self.doc.welds.iter().any(|w| w.id == *id);
        let gone: Vec<u64> = held.built.keys().copied().filter(gone).collect();
        for id in gone {
            if let Some(old) = held.built.remove(&id) {
                held.set_aside(id, old);
            }
        }
        // beads are current while the world they were built on is unchanged where they are (the
        // view may draw a copy of it, an opened design's picture: no reason to build them again);
        // the world, not the model, since a weld reads its parts where they are placed
        let model = world.clone();
        // (a butt weld made, edited or gone: the fillets beside it are looked at again)
        if !held.seams.iter().eq(self.seams(None, &converted)) {
            held.seams = self.seams(None, &converted).cloned().collect();
            for built in held.built.values_mut() {
                built.seen.clear();
            }
        }
        let left_out = solidcraft_doc::weld_follow::left_out_key(&self.doc);
        let mut rebuilt = false;
        // only its name or number changed: the same beads under the new one (Renumber built every weld again). A
        // suppressed weld's too, or two welds hold beads of one name
        for weld in &self.doc.welds {
            let name = weld.name();
            let Some(b) = held.built.get_mut(&weld.id).filter(|b| b.name != name) else { continue };
            for bead in b.beads.iter_mut().flatten() {
                if let Some(rest) = bead.name.strip_prefix(b.name.as_str()) {
                    bead.name = format!("{name}{rest}");
                }
            }
            b.name = name;
            rebuilt = true;
        }
        let stale: Vec<Stale> = self
            .doc
            .welds
            .iter()
            // a suppressed weld is neither built nor drawn (W87), nor one that is bodies now (W78)
            .filter(|weld| !weld.suppressed && !converted.contains(&weld.id))
            .filter_map(|weld| {
                let name = weld.name();
                // only its colour or texture changed (W68): the same beads, in the new colour
                if let Some(b) = held.built.get_mut(&weld.id)
                    && b.settings != weld.settings
                    && b.name == name
                    && shape_of(&b.settings) == shape_of(&weld.settings)
                {
                    b.settings = weld.settings.clone();
                    for bead in b.beads.iter_mut().flatten() {
                        bead.body = bead.body.clone().with_color(shown_colour(&weld.settings, standard));
                    }
                    rebuilt = true;
                }
                // one that did not build is tried again once other features are left out: its part may be back,
                // or gone for good
                let same_out = match held.left_out.get(&weld.id) {
                    Some((then, _)) => *then == left_out,
                    None => left_out == 0 || !held.built.get(&weld.id).is_some_and(|b| spots_alone(&b.notices) > 0),
                };
                // (nor is one told to lie on another part for one of them, H28)
                let same_out = same_out && held.built.get(&weld.id).is_none_or(|b| b.told_still(left_out));
                let current = held
                    .built
                    .get_mut(&weld.id)
                    .filter(|b| same_out && b.settings == weld.settings && b.name == name && self.shows(b, weld.id))
                    .is_some_and(|b| {
                        if self.in_its_unit(b) && b.seen.iter().any(|w| w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &model))) {
                            return true;
                        }
                        let now = self.stands_as_built(b, &model);
                        if now {
                            // the few worlds the view draws in turn; a dropped one is let go
                            b.seen.retain(|w| w.strong_count() > 0);
                            if b.seen.len() >= SEEN_WORLDS {
                                b.seen.remove(0);
                            }
                            b.seen.push(Arc::downgrade(&model));
                        }
                        now
                    });
                // undone to the weld as it was, or its parts to where they were: the beads it had
                // (not with a spot that has no sheet: whether that is put aside with one is to be found again)
                let had = |(id, b): &(u64, Built)| {
                    *id == weld.id
                        && b.settings == weld.settings
                        && b.name == name
                        && (left_out == 0 || spots_alone(&b.notices) == 0)
                        && b.told_still(left_out)
                        && self.shows(b, weld.id)
                        && self.stands_as_built(b, &model)
                };
                // (Use Rebuilt Body undone: the saved ones, though those built here stand as well)
                let own = held.built.get(&weld.id).is_some_and(|b| b.as_saved.is_none());
                let back = |kept: &(u64, Built)| (!current || (own && kept.1.as_saved.is_some())) && had(kept);
                if let Some(k) = held.before.iter().position(back) {
                    let (id, mut old) = held.before.remove(k);
                    paint(&mut old.beads, &old.settings, standard);
                    held.early.remove(&id);
                    held.keep(id, old);
                    rebuilt = true;
                    return None;
                }
                let kept = held.built.get(&weld.id).filter(|b| same_out && b.settings == weld.settings && b.name == name && self.shows(b, weld.id));
                // a weldment moved as one carries its beads, built again only when a part changed
                // (with the welds beside it, moved along: only their picks lie elsewhere)
                let over = if current { Vec::new() } else { self.seams_beside(&weld.settings, None, &model) };
                let along = |b: &&Built| {
                    let alike = b.over.len() == over.len() && b.over.iter().zip(&over).all(|(a, b)| same_but_place(a, b));
                    self.in_its_unit(b) && (b.over == over || (alike && !untouched(b, &model)))
                };
                if !current && let Some(mut carried) = kept.filter(along).and_then(|b| carry(b, &model, standard)) {
                    carried.over = over;
                    held.built.insert(weld.id, carried);
                    rebuilt = true;
                    return None;
                }
                let measured = last_measured(held, weld);
                let as_rebuilt = self.doc.beads_rebuilt.contains(&weld.id);
                (!current).then(|| Stale {
                    id: weld.id,
                    settings: weld.settings.clone(),
                    over,
                    inches: in_inches(&self.doc),
                    name,
                    measured,
                    as_rebuilt,
                    shown_elsewhere: self.shows_parts_elsewhere(),
                })
            })
            .collect();
        // one build runs off the window thread at a time: until it is done the welds are drawn as
        // they are, and what is stale when it ends is built after it
        let waits = soon && held.building;
        held.shared.behind = waits && !stale.is_empty();
        if !stale.is_empty() && !waits {
            // on the design's kernel, there too
            let runs_on = &self.doc.runs_on;
            let left_out = Arc::new(LeftOut::of(self, left_out));
            if soon && runs_on.run(|| start_building(&self.weld_beads, &left_out, &world, &model, &stale)) {
                held.building = true;
                held.newer.clear();
            } else {
                rebuilt = true;
                // the lock is let go while they build: a command computed beside the window builds here
                // too, and the window draws the welds as they are meanwhile and starts no second build
                // (W121: it stood still until they were done)
                let before: Vec<Option<WeldSettings>> = stale.iter().map(|w| held.built.get(&w.id).map(|b| b.settings.clone())).collect();
                let drawn = held.asked.is_some();
                let alone = !std::mem::replace(&mut held.building, true);
                drop(guard);
                let shared = &self.weld_beads;
                let building = alone.then(|| Building(shared.clone()));
                let with_ties = |weld: &Stale, beads: (Result<Vec<ModelBody>, String>, Arc<[WeldNotice]>)| {
                    // (measured and meshed here, not under the lock and in the window, as in the background)
                    for bead in beads.0.iter().flatten() {
                        let _ = bead.body.exact_bounds();
                        if drawn {
                            bead.make_drawn();
                        }
                    }
                    let last = match &beads.0 {
                        Ok(_) => None,
                        Err(_) => shared.lock().ok().and_then(|held| last_good(&held, weld).map(|b| b.beads.clone())),
                    };
                    let touches = touched(&weld.settings, &model, last.as_ref().unwrap_or(&beads.0));
                    let tried = left_out.tried(&weld.settings, &beads, &touches, &world);
                    let saved = kept_as_saved(shared, weld, &beads.0, &model);
                    (beads, touches, tried, saved)
                };
                // (none for one another build finished on this world meanwhile: its beads are taken)
                let build = |weld: &Stale| {
                    let there = shared.lock().is_ok_and(|held| built_meanwhile(&held, weld, &world, left_out.key));
                    (!there).then(|| with_ties(weld, build_named(&weld.asked(), &world, &weld.name)))
                };
                let built = runs_on.run(|| solidcraft_kernel::map_on_threads(&stale, solidcraft_doc::weld_follow::weld_workers(), build));
                // (cut short: built again when they are asked for next)
                let built: Vec<_> = if cut_short() {
                    Vec::new()
                } else {
                    let broke_off = |weld: &Stale| with_ties(weld, (Err("its build broke off".into()), Arc::from([])));
                    runs_on.run(|| stale.iter().zip(built).map(|(weld, built)| built.unwrap_or_else(|| Some(broke_off(weld)))).collect())
                };
                drop(building);
                let Ok(again) = shared.lock() else { return world };
                guard = again;
                held = &mut *guard;
                for ((weld, before), built) in stale.into_iter().zip(before).zip(built) {
                    let Some((beads, touches, tried, saved)) = built else { continue };
                    // (edited meanwhile: the beads placed since stay)
                    let now = held.built.get(&weld.id).map(|b| &b.settings);
                    if now != before.as_ref() && now != Some(&weld.settings) {
                        continue;
                    }
                    held.newer.insert(weld.id);
                    keep_rebuilt(held, weld, beads, touches, tried, saved, &model);
                }
            }
        }
        if parted && !(soon && held.building) {
            let live = |w: &&solidcraft_doc::weld::WeldRecord| !w.suppressed && !converted.contains(&w.id);
            let last = self.doc.welds.iter().filter(live).map(|w| w.id).max().unwrap_or(0);
            let bodies = self.converted_beads(last, &world);
            let mut made: Vec<u64> = self.doc.welds.iter().filter(|w| live(w) || bodies.contains_key(&w.id)).map(|w| w.id).collect();
            made.sort_unstable();
            rebuilt |= held.share_metal(&made, &bodies, &self.doc.welds);
            if let Some(due) = held.shared.due(&world) {
                if soon && self.doc.runs_on.run(|| shared::cut_soon(&self.weld_beads, due.clone())) {
                    (held.building, held.shared.cutting) = (true, true);
                } else {
                    // (the lock let go meanwhile, as for a build)
                    drop(guard);
                    let left = self.doc.runs_on.run(|| shared::cut_now(&due));
                    let Ok(again) = self.weld_beads.lock() else { return world };
                    guard = again;
                    held = &mut *guard;
                    if let Some(left) = left {
                        held.keep_cuts(due, left);
                        rebuilt = true;
                    }
                }
            }
        }
        let flat = self.flat_sheets();
        self.share_touches(held);
        let live: Vec<u64> = self
            .doc
            .welds
            .iter()
            .filter(|weld| !weld.suppressed && !converted.contains(&weld.id))
            // (a weld on a sheet unfolded flat is hidden until it is refolded, WS1)
            .filter(|weld| {
                flat.is_empty()
                    || (solidcraft_doc::weld_follow::hidden_in_flat(&weld.settings, &flat, &world).is_none()
                        && on_flat(held, weld, &flat, &world).is_none())
            })
            // (nor one put aside with its part, until the part is back)
            .filter(|weld| held.put_aside(weld.id).is_none())
            .map(|weld| weld.id)
            .filter(|id| {
                !self.weld_hidden(*id)
                    && !self.welds_folder_hidden()
                    && held.built.get(id).is_some_and(|b| b.beads.as_ref().is_ok_and(|v| !v.is_empty()))
            })
            .collect();
        if live.is_empty() {
            return world;
        }
        if let Some((w, drawn, shown)) = &held.shown
            && !rebuilt
            && w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &world))
            && *drawn == live
        {
            return shown.clone();
        }
        let mut st = (*world).clone();
        for id in &live {
            // each bead carries its weld's id as its feature (no timeline feature has it): how
            // the view knows a bead, which a click and a marquee go through
            st.bodies.extend(held.drawn(*id).iter().cloned().map(|mut bead| {
                bead.feature = *id;
                bead
            }));
        }
        let shown = Arc::new(st);
        held.shown = Some((Arc::downgrade(&world), live, shown.clone()));
        shown
    }

    /// The shown welds with a picked part among `moved` (bodies of `world`, the model as the view
    /// draws it), as a move of those bodies carries them (weld playground 4f). The parts left
    /// standing are the weld's other picked parts; a weld that names one part only (a spot picked
    /// on its top sheet) takes the parts its beads' box touches.
    pub fn welds_carried_by(&self, world: &ModelState, moved: &[String]) -> Vec<CarriedWeld> {
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        if self.welds_folder_hidden() {
            return Vec::new();
        }
        let is_moved = |name: &str| moved.iter().any(|m| m == name);
        let mut carried = Vec::new();
        for weld in self.doc.welds.iter().filter(|w| !self.weld_hidden(w.id) && !w.suppressed) {
            let beads = held.drawn(weld.id);
            let picked: BTreeSet<&str> = weld.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect();
            if beads.is_empty() || !picked.iter().any(|b| is_moved(b)) {
                continue;
            }
            let mut standing: Vec<&ModelBody> = picked.iter().filter(|b| !is_moved(b)).filter_map(|b| world.body(b)).collect();
            if picked.len() == 1 {
                let mut around = Aabb3::EMPTY;
                for bb in beads.iter().map(ModelBody::mesh_bounds).filter(|bb| !bb.is_empty()) {
                    around.add(bb.min);
                    around.add(bb.max);
                }
                standing = world
                    .bodies
                    .iter()
                    .filter(|b| !is_moved(&b.name) && !apart(&b.mesh_bounds(), &around, solidcraft_doc::weld_tolerance::ACCURACY))
                    .collect();
            }
            let parts: Vec<&ModelBody> = picked.iter().filter_map(|b| world.body(b)).collect();
            let gap = gap_tolerance(&WeldSettings { inches: in_inches(&self.doc), ..weld.settings.clone() }, &parts);
            let points: Vec<Vec3> = beads.iter().flat_map(|b| b.mesh().positions.clone()).collect();
            let standing = standing
                .into_iter()
                .map(|part| {
                    let nearest = cad_geom::simplify::MeshDistance::new(&part.mesh());
                    let distance: Distance = Box::new(move |p| nearest.measure(p));
                    let rest: Vec<(Vec3, f64)> = points.iter().map(|p| (*p, distance(*p))).collect();
                    // the points on the part (within a built bead's accuracy of the closest), spread
                    // along the run: a turn opens the gap at one end
                    let closest = rest.iter().map(|t| t.1).fold(f64::INFINITY, f64::min);
                    let on: Vec<(Vec3, f64)> = rest.into_iter().filter(|t| t.1 <= closest + solidcraft_doc::weld_tolerance::ACCURACY).collect();
                    let step = on.len().div_ceil(TOES).max(1);
                    (distance, on.into_iter().step_by(step).collect())
                })
                .collect();
            carried.push(CarriedWeld { beads: beads.to_vec(), standing, gap });
        }
        carried
    }

    /// Why weld `id`, its joint gone or no longer fitting, does not build on the model as last drawn, or some of its
    /// spots do not. `None` for one hidden with its part: put aside with it ([`Session::weld_put_aside`],
    /// [`Session::weld_spots_aside`]), or its sheet unfolded flat (WS1). Else why
    /// it stands at its last numbers ([`Session::weld_not_following`]).
    pub fn weld_problem(&self, id: u64) -> Option<String> {
        self.refused_as_drawn(id).or_else(|| self.weld_not_following(id))
    }

    /// Why weld `id`, sized by expressions, cannot take its parameters' values as they are now and
    /// keeps its last numbers (#24180 W35); none for a weld that follows them.
    pub fn weld_not_following(&self, id: u64) -> Option<String> {
        self.weld_beads.lock().ok()?.not_following.get(&id).cloned()
    }

    /// Keep the welds that cannot take their parameters' values, each with why.
    pub(crate) fn keep_welds_not_following(&self, welds: BTreeMap<u64, String>) {
        if let Ok(mut held) = self.weld_beads.lock() {
            held.not_following = welds;
        }
    }

    /// [`Session::weld_problem`] but for its numbers.
    fn refused_as_drawn(&self, id: u64) -> Option<String> {
        let held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&id).filter(|_| held.aside(id).is_none())?;
        let why = built.refused()?;
        let (weld, flat) = (self.doc.welds.iter().find(|w| w.id == id)?, self.flat_sheets());
        let hidden =
            solidcraft_doc::weld_follow::hidden_in_flat(&weld.settings, &flat, &built.model).or_else(|| on_flat(&held, weld, &flat, &built.model));
        hidden.is_none().then_some(why)
    }

    /// Why weld `id` is put aside, its bead and symbol hidden until the part is back (AlexanderMech, 24 Dec): a part of its
    /// joint is suppressed or rolled back, whether it was picked there or finds it by contact.
    pub fn weld_put_aside(&self, id: u64) -> Option<String> {
        self.weld_beads.lock().ok()?.put_aside(id).cloned()
    }

    /// All the welds put aside so.
    pub fn welds_put_aside(&self) -> BTreeSet<u64> {
        let Ok(held) = self.weld_beads.lock() else { return BTreeSet::new() };
        held.left_out.keys().copied().filter(|id| held.put_aside(*id).is_some()).collect()
    }

    /// That spots of weld `id` are put aside so, alone: their marks are hidden and its other spots stay.
    pub fn weld_spots_aside(&self, id: u64) -> Option<String> {
        let held = self.weld_beads.lock().ok()?;
        let built = held.built.get(&id).filter(|b| b.partly())?;
        Some(spots_hidden(built.lost(), held.aside(id)?))
    }

    /// How many spots of weld `id`, `built` now (its bodies left out where they are the ones held here), find no
    /// sheet under them where others do: 0 where all or none do.
    pub(crate) fn weld_spots_alone(&self, id: u64, built: &BuiltWeld) -> usize {
        let alone = spots_alone(&built.notices);
        let held = || self.weld_beads.lock().ok()?.built.get(&id)?.beads.as_ref().ok().map(Vec::len);
        let laid = if alone > 0 && built.bodies.is_empty() { held().unwrap_or(0) } else { built.bodies.len() };
        if alone < laid { alone } else { 0 }
    }

    /// The weld whose bead the view drew as body `name`.
    pub fn weld_of_body(&self, name: &str) -> Option<u64> {
        let held = self.weld_beads.lock().ok()?;
        held.built.iter().find(|(_, b)| b.beads.as_ref().is_ok_and(|v| v.iter().any(|bead| bead.name == name))).map(|(id, _)| *id)
    }

    /// The process look of each bead the view draws (W73), by its body's name, with the colour of
    /// its own its weld has; none for a weld whose texture is off or whose process has no
    /// look, nor for beads in the error colour ([`Session::weld_beads_in_error`]).
    pub fn weld_bead_looks(&self) -> std::collections::HashMap<String, (solidcraft_doc::weld_process::Look, Option<[u8; 3]>)> {
        if self.doc.welds.is_empty() {
            return Default::default();
        }
        let Ok(held) = self.weld_beads.lock() else { return Default::default() };
        let mut looks: std::collections::HashMap<_, _> = held
            .built
            .values()
            .filter_map(|b| Some((solidcraft_doc::weld_process::look_of(&b.settings)?, b.settings.bead_colour.or(held.standard), b.good())))
            .flat_map(|(look, own, beads)| beads.iter().map(move |bead| (bead.name.clone(), (look, own))))
            .collect();
        // a weld's beads converted to bodies keep its look until something changes their shape
        if !self.doc.weld_bodies.is_empty() {
            for body in &self.model.state().bodies {
                if let Some(weld) = self.weld_copied_in(&body.name)
                    && let Some(look) = solidcraft_doc::weld_process::look_of(&weld.settings)
                {
                    looks.insert(body.name.clone(), (look, weld.settings.bead_colour.or(held.standard)));
                }
            }
        }
        looks
    }

    /// The welds that are bodies of the model now (`weld.to_bodies`, #24180 W78): a feature made
    /// from them builds, and its body was not deleted since. Their own beads are not drawn.
    pub fn converted_welds(&self) -> BTreeSet<u64> {
        if self.doc.weld_bodies.is_empty() {
            return BTreeSet::new();
        }
        let built = |id: u64| self.model.result(id).filter(|r| !r.skipped && r.error.is_none());
        // read every time the view looks at the world, several times a frame: the features walked
        // once (it was once per bead, each feature's result looked up again: the window crawled
        // after a frame's welds were converted, 19 Dec). Where each feature is, and the bodies each
        // Remove that builds deletes: deleting a body adds a Remove after the one that made it.
        let mut at = std::collections::HashMap::new();
        let mut removes: Vec<(usize, &str)> = Vec::new();
        for (i, f) in self.doc.features.iter().enumerate() {
            at.insert(f.id, i);
            if let solidcraft_doc::FeatureKind::Remove { bodies, .. } = &f.kind
                && built(f.id).is_some()
            {
                removes.extend(bodies.iter().map(|b| (i, b.0.as_str())));
            }
        }
        let stands = |feature: u64| {
            let Some(made) = built(feature) else { return false };
            let from = at.get(&feature).copied().unwrap_or(usize::MAX);
            made.state.bodies.iter().any(|b| b.feature == feature && !removes.iter().any(|&(i, name)| i > from && name == b.name))
        };
        self.doc.weld_bodies.iter().filter(|b| stands(b.feature)).map(|b| b.weld).collect()
    }

    /// The weld whose bead body `name` of the model is, converted (`weld.to_bodies`), while the
    /// body is as it was made, or that moved: none once a feature changed its shape.
    pub fn weld_copied_in(&self, name: &str) -> Option<&solidcraft_doc::weld::WeldRecord> {
        if self.doc.weld_bodies.is_empty() {
            return None;
        }
        let state = self.model.state();
        let body = state.body(name)?;
        let made = self.doc.weld_bodies.iter().find(|b| b.feature == body.feature)?;
        let as_made = self.model.result(made.feature)?;
        as_made
            .state
            .bodies
            .iter()
            .any(|b| b.feature == made.feature && b.body.solid_id() == body.body.solid_id())
            .then_some(())
            .or_else(|| self.only_moved_since(made.feature, body))?;
        self.doc.welds.iter().find(|w| w.id == made.weld)
    }

    /// Whether `body`, made by feature `made`, was changed by nothing but moves since: a
    /// moved body is another solid to the kernel ([`solidcraft_kernel::Body::solid_id`]).
    fn only_moved_since(&self, made: u64, body: &ModelBody) -> Option<()> {
        use solidcraft_doc::FeatureKind::{Align, BodyTransfer, Move};
        let mut results = self.model.results.iter().skip_while(|r| r.id != made);
        let first = &results.next()?.state.bodies;
        let mut at = first.iter().position(|b| b.feature == made)?;
        let mut solid = first.get(at)?.body.solid_id();
        for r in results {
            let bodies = &r.state.bodies;
            // (nearly always in the same place of the list: read for every bead in every frame)
            if bodies.get(at).is_none_or(|b| b.name != body.name) {
                at = bodies.iter().position(|b| b.name == body.name)?;
            }
            let now = bodies.get(at)?.body.solid_id();
            if now != solid {
                if !matches!(self.doc.feature(r.id)?.kind, Move { copy: false, .. } | Align { .. } | BodyTransfer { .. }) {
                    return None;
                }
                solid = now;
            }
        }
        (solid == body.body.solid_id()).then_some(())
    }

    /// Whether weld `id` does not build now and the beads drawn for it are its last good shape
    /// (#24180 W67, Q24), drawn in the theme's error colour rather than as a built bead.
    pub fn weld_shows_last_good(&self, id: u64) -> bool {
        let last_good = |b: &Built| b.failed.is_some() && b.beads.as_ref().is_ok_and(|beads| !beads.is_empty());
        self.weld_beads.lock().is_ok_and(|held| held.put_aside(id).is_none() && held.built.get(&id).is_some_and(last_good))
    }

    /// The names of the beads the view draws in the theme's error colour: the last good ones of a weld that does not
    /// build now ([`Session::weld_shows_last_good`]), and the marks of the spots that join nothing.
    pub fn weld_beads_in_error(&self) -> BTreeSet<String> {
        let Ok(held) = self.weld_beads.lock() else { return BTreeSet::new() };
        let shown = held.built.iter().filter(|(id, _)| held.aside(**id).is_none());
        shown.flat_map(|(_, b)| b.beads.iter().flatten().rev().take(b.lost())).map(|bead| bead.name.clone()).collect()
    }

    /// The beads of weld `id` as last built ([`Session::with_weld_beads`]), or why it has none.
    pub(crate) fn built_weld_beads(&self, id: u64) -> Result<Vec<ModelBody>, String> {
        let held = self.weld_beads.lock().map_err(|_| "its beads cannot be read".to_string())?;
        // the last good beads of a weld that does not build now are no bead of it (SY20, SY21)
        if let Some(why) = held.built.get(&id).and_then(|b| b.failed.as_ref()) {
            return Err(why.clone());
        }
        match held.built.get(&id).map(|b| &b.beads) {
            // (not the marks of spots put aside with their sheet)
            Some(Ok(_)) if !held.drawn(id).is_empty() => Ok(held.drawn(id).to_vec()),
            Some(Err(why)) => Err(why.clone()),
            _ => Err("it has no bead".into()),
        }
    }

    /// The path the texture of the bead drawn as body `name` runs along, where its weld is several
    /// bodies and lengths of one run (a seam) or fills a relief corner; none for any other bead.
    pub fn weld_course(&self, name: &str) -> Option<Arc<Course>> {
        // (a bead that is a body now: its weld's path on the parts as they are)
        if let Some(weld) = self.weld_copied_in(name) {
            // (converted beads are no parts a root is fused into, least of all this one's own body)
            let mut parts = (*self.world_state().ok()?).clone();
            parts.bodies.retain(|b| self.weld_copied_in(&b.name).is_none());
            return course(&weld.settings, &parts);
        }
        let held = self.weld_beads.lock().ok()?;
        held.built.values().find(|b| b.beads.as_ref().is_ok_and(|v| v.iter().any(|bead| bead.name == name)))?.course.clone()
    }

    /// The names of the beads the view draws for welds `ids` (W87: a lit weld's beads).
    pub fn weld_bead_names(&self, ids: &[u64]) -> Vec<String> {
        let Ok(held) = self.weld_beads.lock() else { return Vec::new() };
        ids.iter()
            .filter_map(|id| held.built.get(id))
            .filter_map(|b| b.beads.as_ref().ok())
            .flat_map(|beads| beads.iter().map(|bead| bead.name.clone()))
            .collect()
    }

    /// The colour of the beads of welds without one of their own (the app's Settings): `None` for
    /// weld blue. The beads already built are recoloured, not built again.
    pub fn set_standard_bead_colour(&self, colour: Option<[u8; 3]>) {
        let Ok(mut held) = self.weld_beads.lock() else { return };
        let held = &mut *held;
        if held.standard == colour {
            return;
        }
        held.standard = colour;
        for built in held.built.values_mut() {
            paint(&mut built.beads, &built.settings, colour);
        }
        held.shown = None;
    }

    /// The key `browser.visibility` (`tree_folders`) hides weld `id`'s beads by: its row in the
    /// Welds folder.
    pub fn weld_bead_key(id: u64) -> String {
        format!("c0/welds/{id}")
    }

    /// Whether weld `id`'s beads are hidden (its own eye).
    pub fn weld_hidden(&self, id: u64) -> bool {
        self.folder_hidden(&Session::weld_bead_key(id))
    }

    /// The key `browser.visibility` (`tree_folders`) hides every weld's beads by: the Welds folder. Each weld's own eye
    /// stays as it is.
    pub const WELDS_FOLDER: &str = "c0/welds";

    /// Whether the Welds folder's eye is closed.
    pub fn welds_folder_hidden(&self) -> bool {
        self.folder_hidden(Session::WELDS_FOLDER)
    }

    /// Hide or show every weld's beads as a part of another change (the folder's eye itself is a command, one undo step).
    pub fn set_welds_folder_hidden(&mut self, hidden: bool) {
        self.visibility.hidden_folders.retain(|k| k != Session::WELDS_FOLDER);
        if hidden {
            self.visibility.hidden_folders.push(Session::WELDS_FOLDER.into());
        }
    }
}

/// A stem standing on a plate, a 4 mm fillet along its foot: the session, the weld's id, the model.
#[cfg(test)]
fn stem_welded() -> (Session, u64, Arc<ModelState>) {
    use serde_json::json;
    let mut s = Session::default();
    for (name, size, corner) in [("Plate", [200, 60, 8], [-100, -30, -8]), ("Stem", [100, 8, 40], [-50, -4, 0])] {
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    let edge = s.world_state().unwrap().body("Stem").unwrap().body.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap().0;
    let picks = json!({"line":[{"body":"Stem","index":edge,"edge":[0,-4,0]}]});
    s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":picks})).unwrap();
    let (id, world) = (s.doc.welds[0].id, s.world_state().unwrap());
    (s, id, world)
}

/// Places in a part's box: those far off it are told by one, those close along it are left to ask, and none that
/// lies in it or on it is let go.
#[test]
fn places_off_a_part_are_told_by_the_nearest_face_w849b() {
    let rod = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::Z, 10.0, 50.0).unwrap();
    let row = |x: f64, y: f64| -> Vec<Vec3> { (0..200).map(|k| Vec3::new(x, y, 0.25 * f64::from(k))).collect() };
    // 60 mm off the rod, 50 mm long: one place tells them all
    assert_eq!(left_to_ask(&rod, row(70.0, 0.0), 0.01).map(|left| left.len()), Some(0));
    // in the corner of its box, 2.73 mm off: only places off it are let go, the rest is asked as before
    let left = left_to_ask(&rod, row(9.0, 9.0), 0.01).unwrap();
    assert!(!left.is_empty() && left.len() < 200, "{}", left.len());
    // in it, on it, and one in it at the end of a row beside it
    assert!(left_to_ask(&rod, row(5.0, 0.0), 0.01).is_none() && left_to_ask(&rod, row(10.0, 0.0), 0.01).is_none());
    let inside = Vec3::new(5.0, 5.0, 25.0);
    let mixed: Vec<Vec3> = row(9.0, 9.0).into_iter().chain([inside]).collect();
    assert!(left_to_ask(&rod, mixed, 0.01).is_none_or(|left| left.contains(&inside)));
    // few places are left to the one call
    assert_eq!(left_to_ask(&rod, vec![inside], 0.01).map(|left| left.len()), Some(1));
}

/// Each side's paths stand at its own place, one or several, whichever side has several: 200 on the one,
/// 110 and 100 (their sum told first) on the other.
#[test]
fn each_side_tells_its_own_paths_w490() {
    let one = [WeldNotice::PathLength { length: 200.0 }];
    let two = [WeldNotice::PathLength { length: 210.0 }, WeldNotice::JointPaths { lengths: vec![110.0, 100.0], closed: false }];
    assert_eq!(joint_paths(&[&one[..], &two[..]].concat()), [vec![200.0], vec![110.0, 100.0]]);
    assert_eq!(joint_paths(&[&two[..], &one[..]].concat()), [vec![110.0, 100.0], vec![200.0]]);
}

/// B42-1: a fillet along a web over two plates 1 mm apart, their butt weld filled flush. Legs 7.0711 (a 5) are
/// 25 mm2: over the butt one bead of 120 mm, 3000 mm3; with the butt gone two, of 59.5 mm each, 2975 mm3; and
/// undone the one again.
#[test]
fn a_fillet_over_a_butt_weld_follows_it_b42_1() {
    use serde_json::json;
    let mut s = Session::default();
    let boxes = [
        ("PlateA", [59.5, 90.0, 10.0], [0.0, 0.0, 0.0]),
        ("PlateB", [59.5, 90.0, 10.0], [60.5, 0.0, 0.0]),
        ("Web", [120.0, 10.0, 50.0], [0.0, 40.0, 10.0]),
    ];
    for (name, size, corner) in boxes {
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    let world = s.world_state().unwrap();
    let pick = |name: &str, at: [f64; 3]| {
        let index = world.body(name).unwrap().body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0;
        json!({"body":name,"index":index,"edge":at})
    };
    let groove = json!({"groove":[pick("PlateA", [59.5, 20.0, 10.0]), pick("PlateB", [60.5, 20.0, 10.0])]});
    s.execute("weld.create", &json!({"weld_type":"butt","groove":"square","face":"flat","size":{"h":1},"picks":groove})).unwrap();
    let line = json!({"line":[pick("Web", [30.0, 40.0, 10.0])]});
    s.execute("weld.create", &json!({"weld_type":"fillet","face":"flat","size":{"a":5},"picks":line})).unwrap();
    let (butt, fillet) = (s.doc.welds[0].id, s.doc.welds[1].id);
    assert!(s.doc.welds[1].settings.over.is_empty(), "nothing of the butt weld is saved with the fillet");
    let laid = |s: &Session| {
        s.with_weld_beads(s.world_state().unwrap());
        let held = s.weld_beads.lock().unwrap();
        let beads = held.built[&fillet].beads.as_ref().unwrap();
        (beads.len(), beads.iter().map(|b| b.body.volume_at(1e-9).unwrap()).sum::<f64>())
    };
    let is = |(count, volume): (usize, f64), want: (usize, f64)| {
        assert!(count == want.0 && (volume - want.1).abs() < 0.01, "{count}, {volume}: {want:?}");
    };
    is(laid(&s), (1, 3000.0));
    s.execute("weld.delete", &json!({"id":butt})).unwrap();
    is(laid(&s), (2, 2975.0));
    s.execute("edit.undo", &json!({})).unwrap();
    is(laid(&s), (1, 3000.0));
}

/// W562: a slot 30 x 10 through 6 over two plates side by side, its wall clicked: the weld is tied to both plates, and
/// its mass is that of the whole slot, 1800 mm3 of 7850 kg/m3.
#[test]
fn a_slot_weld_over_two_plates_is_tied_to_both_w562() {
    use serde_json::json;
    let mut s = Session::default();
    for (name, size, corner) in [("Left", [40, 60, 8], [-40, -30, -8]), ("Right", [40, 60, 8], [0, -30, -8]), ("Top", [80, 60, 6], [-40, -30, 0])] {
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    s.execute("solid.box", &json!({"length":30,"width":10,"height":8,"corner":[-15,-5,-1],"operation":"cut","targets":["Top"]})).unwrap();
    let world = s.world_state().unwrap();
    let wall = world.body("Top").unwrap().body.face_hits_by_ray([3.0, 0.0, 3.0], [0.0, 1.0, 0.0]).unwrap().remove(0);
    let picks = json!({"hole":[{"body":"Top","index":wall.face,"face":wall.point}]});
    s.execute("weld.create", &json!({"weld_type":"plug","face":"flat","density":7850,"picks":picks})).unwrap();
    let id = s.doc.welds[0].id;
    s.with_weld_beads(s.world_state().unwrap());
    let ties: Vec<String> = s.weld_beads.lock().unwrap().built[&id].touches.iter().cloned().collect();
    assert_eq!(ties, ["Left", "Right"], "besides the part picked");
    let list = s.execute("weld.export", &json!({})).unwrap();
    let list: serde_json::Value = serde_json::from_str(list["text"].as_str().unwrap()).unwrap();
    let mass = list["welds"][0]["mass_kg"].as_f64().unwrap();
    assert!((mass - 0.01413).abs() < 1e-8, "{mass}");
}

/// W206: a saved design opens with the bead it was saved with, taken from its file and not built: throat 3
/// along a web 40 long, flat, is 3 x 3 x 40 = 360 mm3 and five faces. An edit builds it anew: throat 5,
/// 1000 mm3. Another build's bead is drawn, and then built here.
#[test]
fn a_saved_design_opens_with_its_beads_w520() {
    use serde_json::json;
    let mut s = Session::default();
    let mut weld = crate::tests::tee_weld(&mut s, 0, json!({"face":"flat","size":{"a":3}}));
    s.execute("weld.create", &weld).unwrap();
    let _ = s.weld_beads();
    let id = s.doc.welds[0].id;
    let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
    let (doc, model) = solidcraft_io::read_design_with_model(&bytes).unwrap();
    let model = model.unwrap();
    // the solid held for the weld, nothing asked to draw or build it
    let held = |s: &Session, volume: f64| {
        let held = s.weld_beads.lock().unwrap();
        let bead = &held.built[&id].beads.as_ref().unwrap()[0].body;
        let is = bead.volume_at(1e-9).unwrap();
        assert!((is - volume).abs() < 1e-3 && bead.face_count() == 5 && !bead.is_mesh(), "{is}, not {volume}");
        bead.solid_id()
    };
    let told = |s: &Session| s.weld_built_on(id, &s.world_state().unwrap());
    let mut opened = Session::opened(doc.clone(), Some(&model));
    let solid = held(&opened, 360.0);
    assert!(told(&opened).is_some() && told(&opened) == told(&s), "told what its builder told");
    let _ = opened.weld_beads();
    assert_eq!(held(&opened, 360.0), solid, "drawn as it was saved");
    (weld["size"], weld["replace"]) = (json!({"a":5}), json!(id));
    opened.execute("weld.create", &weld).unwrap();
    let _ = opened.weld_beads();
    held(&opened, 1000.0);

    let other = Session::opened(doc, None);
    other.take_saved_beads(&model, false);
    let theirs = held(&other, 360.0);
    assert!(told(&other).is_none(), "no build of ours yet");
    let _ = other.weld_beads();
    assert!(told(&other).is_some() && held(&other, 360.0) != theirs, "built here");
}

/// A bead kept as another version saved it (throat 4, this version's is 3), the design saved again while an exploded view shows
/// the stem 50 mm up: the file has that bead where the design has the parts, and opened again it is still told as the saved one.
#[test]
fn a_bead_kept_as_saved_is_kept_by_a_save_in_an_exploded_view() {
    use serde_json::json;
    let welded = |throat: u32| {
        let mut s = Session::default();
        for (name, size, corner) in [("Plate", [200, 60, 8], [-100, -30, -8]), ("Stem", [100, 8, 40], [-50, -4, 0])] {
            s.execute("component.create", &json!({"name":name,"activate":true})).unwrap();
            let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new"});
            s.execute("solid.box", &p).unwrap();
            s.execute("component.activate", &json!({"component":0})).unwrap();
        }
        let world = s.world_state().unwrap();
        let stem = world.bodies.iter().find(|b| b.body.exact_bounds().unwrap().max.z > 30.0).unwrap();
        let (edge, _) = stem.body.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap();
        let picks = json!({"line":[{"body":stem.name,"index":edge,"edge":[0,-4,0]}]});
        s.execute("weld.create", &json!({"weld_type":"fillet","face":"flat","size":{"a":throat},"picks":picks})).unwrap();
        assert_eq!(s.weld_beads().len(), 1);
        s
    };
    let open = |of: &Session, beads: Vec<SavedBeads>, current: bool| {
        let file = of.model.saved_if_checked(&of.doc).unwrap().with_weld_beads(beads);
        let opened = Session::opened((*of.doc).clone(), None);
        opened.take_saved_beads(&file, current);
        opened
    };
    let volume = |beads: &[SavedBeads]| beads[0].bodies[0].volume_at(1e-9).unwrap();
    let (s, older) = (welded(3), welded(4));
    let mut theirs = older.beads_to_save();
    theirs[0].weld = s.doc.welds[0].id;
    let wanted = volume(&theirs);
    assert!(wanted > volume(&s.beads_to_save()) + 1.0);

    let mut opened = open(&s, theirs, false);
    let _ = opened.weld_beads();
    let lifted = opened.doc.occurrences.last().unwrap().id;
    opened.execute("explode.create", &json!({"name":"Apart","moves":[{"occurrence":lifted,"translate":[0,0,50]}]})).unwrap();
    opened.execute("explode.show", &json!({"view":"Apart"})).unwrap();
    assert!(!opened.exploded.is_empty() && opened.weld_beads().is_empty());
    let kept = opened.beads_to_save();
    assert!(kept.len() == 1 && kept[0].as_saved && (volume(&kept) - wanted).abs() < 1e-6);
    assert!(kept[0].bodies[0].exact_bounds().unwrap().max.z < 10.0);

    let mut again = open(&opened, kept, true);
    let _ = again.weld_beads();
    assert!((volume(&again.beads_to_save()) - wanted).abs() < 1e-6);
    let told = again.execute("weld.status", &json!({})).unwrap().to_string();
    assert!(told.contains("came out differently"), "{told}");
}

/// A plate 240 x 240 x 10 under z 0 ("Base") and `ribs` on it, 40 high: each a name, its outline and the ribs cut from it.
#[cfg(test)]
fn ribs_on_a_plate(s: &mut Session, ribs: &[(&str, [[f64; 2]; 4], &[&str])]) {
    use serde_json::json;
    let plate = json!({"corner":[-120,-120,-10],"length":240,"width":240,"height":10,"operation":"new","body_name":"Base"});
    s.execute("solid.box", &plate).unwrap();
    for (name, outline, cuts) in ribs {
        let sketch = format!("S{name}");
        let plane = json!({"origin":[0,0,0],"x_dir":[1,0,0],"y_dir":[0,1,0]});
        s.execute("sketch.create", &json!({"plane":plane,"name":sketch})).unwrap();
        s.execute("sketch.line", &json!({"points":outline,"closed":true})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"sketch":sketch,"distance":40,"operation":"new","body_name":name})).unwrap();
        for tool in *cuts {
            let cut = json!({"target":name,"tools":[tool],"operation":"cut","keep_tools":true});
            s.execute("solid.combine", &cut).unwrap();
        }
    }
}

/// The ribs' foot edges at `feet`, as a weld's picks.
#[cfg(test)]
fn foot_picks(s: &Session, feet: &[[f64; 2]]) -> Vec<serde_json::Value> {
    let world = s.world_state().unwrap();
    let pick = |&[x, y]: &[f64; 2]| {
        let on = world.bodies.iter().filter(|b| b.name != "Base").filter_map(|b| {
            let (edge, off) = b.body.nearest_edge([x, y, 0.0].into(), 1e-3).unwrap()?;
            Some((off, edge, &b.name))
        });
        let (off, edge, name) = on.min_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        assert!(off < 1e-3, "no edge at {x}, {y}: {off}");
        serde_json::json!({"body":name,"index":edge,"edge":[x,y,0]})
    };
    feet.iter().map(pick).collect()
}

/// #46272: three ribs through one point, the second cut in two by the first and the third by both, all ten foot edges in one
/// weld: a bead in each of the six corners, and the metal of ten welds, one on each edge, united (15473.265 mm3). The two beads
/// between the halves of the cut ribs reach a little way into the first rib's: united with it, they went with what is cut off
/// there as a crumb, and 12929.66 mm3 in five bodies was left.
#[test]
fn three_ribs_through_a_point_keep_the_bead_in_every_corner() {
    use serde_json::json;
    let mut s = Session::default();
    ribs_on_a_plate(
        &mut s,
        &[
            ("R1", [[-64.1221, -50.31592], [68.93424, 43.49031], [64.1221, 50.31592], [-68.93424, -43.49031]], &[]),
            ("R2", [[17.59299, -79.58532], [-9.35683, 80.96781], [-17.59299, 79.58532], [9.35683, -80.96781]], &["R1"]),
            ("R3", [[75.63592, -30.37341], [-72.13083, 37.95365], [-75.63592, 30.37341], [72.13083, -37.95365]], &["R1", "R2"]),
        ],
    );
    let feet = [
        [14.89801, -63.53001],
        [-55.6286, -34.10969],
        [-57.35416, 31.12094],
        [57.35416, -31.12094],
        [-14.89801, 63.53001],
        [-6.66185, 64.9125],
        [-60.85925, 23.5407],
        [6.66185, -64.9125],
        [-50.81647, -40.9353],
        [60.85925, -23.5407],
    ];
    let line = foot_picks(&s, &feet);
    let weld = json!({"weld_type":"fillet","face":"concave","size":{"a":3.99768},"picks":{"line":line}});
    s.execute("weld.create", &weld).unwrap();
    let _ = s.weld_beads();
    let held = s.weld_beads.lock().unwrap();
    let beads = held.built[&s.doc.welds[0].id].beads.as_ref().unwrap();
    let volume: f64 = beads.iter().map(|b| b.body.volume_at(1e-9).unwrap()).sum();
    assert!((volume - 15473.265).abs() < 0.01 && beads.len() == 6, "{volume} in {}", beads.len());
}

/// #46272: two ribs end to end and a third across them, cut by both, all eight foot edges in one weld: a bead in each of the
/// four corners, mitred there. As bodies they join with the plate and the ribs into one, whichever bead comes first; they only
/// touch these and each other, so it has the metal of all of them.
#[test]
fn beads_at_a_third_rib_across_two_end_to_end_join_their_parts() {
    use serde_json::json;
    let mut s = Session::default();
    ribs_on_a_plate(
        &mut s,
        &[
            ("R1", [[83.1924, -12.53136], [0.61151, 3.20836], [-0.61151, -3.20836], [81.96939, -18.94807]], &[]),
            ("R2", [[0.61151, 3.20836], [-81.96939, 18.94807], [-83.1924, 12.53136], [-0.61151, -3.20836]], &[]),
            ("R3", [[8.95728, 83.87361], [-22.52215, -81.28818], [-8.95728, -83.87361], [22.52215, 81.28818]], &["R2", "R1"]),
        ],
    );
    let feet = [
        [19.37421, 64.772],
        [-8.86959, -1.63439],
        [73.7113, -17.3741],
        [5.80933, 67.35743],
        [74.93431, -10.95739],
        [-19.37421, -64.772],
        [-7.64658, 4.78233],
        [-5.80933, -67.35743],
    ];
    let line = foot_picks(&s, &feet);
    s.execute("weld.create", &json!({"weld_type":"fillet","face":"concave","size":{"a":5.50619},"picks":{"line":line}})).unwrap();
    s.execute("weld.to_bodies", &json!({})).unwrap();
    let whole = |s: &Session| -> f64 { s.world_state().unwrap().bodies.iter().map(|b| b.body.volume_at(1e-9).unwrap()).sum() };
    let (names, metal) = (s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>(), whole(&s));
    let (beads, ribs): (Vec<_>, Vec<_>) = names.iter().filter(|n| *n != "Base").partition(|n| n.starts_with("W1"));
    assert_eq!((beads.len(), ribs.len()), (4, 4), "{names:?}");
    for first in 0..beads.len() {
        let tools: Vec<_> = ribs.iter().chain(&beads[first..]).chain(&beads[..first]).collect();
        s.execute("solid.combine", &json!({"target":"Base","tools":tools,"operation":"join"})).unwrap();
        let joined = whole(&s);
        let count = s.world_state().unwrap().bodies.len();
        assert!(count == 1 && (joined - metal).abs() < 0.1, "bead {first} first: {joined} in {count}, not {metal}");
        s.execute("edit.undo", &json!({})).unwrap();
    }
}

/// A bead another version saved that this one builds differently goes through the check of the saved bodies: it stays as
/// it was saved, which is said, and Use Rebuilt Body shows the rebuilt one. Along a web 40 long a flat fillet of throat 3
/// is 3 x 3 x 40 = 360 mm3; the file holds one of throat 4, 640 mm3. Saved before or after the two are compared, the
/// design opens so again.
#[test]
fn a_bead_that_comes_out_differently_stays_as_it_was_saved() {
    use serde_json::json;
    let welded = |throat: u32| {
        let mut s = Session::default();
        let weld = crate::tests::tee_weld(&mut s, 0, json!({"face":"flat","size":{"a":throat}}));
        s.execute("weld.create", &weld).unwrap();
        let _ = s.weld_beads();
        (s, weld)
    };
    let ((s, mut weld), (older, _)) = (welded(3), welded(4));
    let id = s.doc.welds[0].id;
    let file = |beads: Vec<SavedBeads>| s.model.saved_if_checked(&s.doc).unwrap().with_weld_beads(beads);
    let open = |file: &solidcraft_doc::SavedModel, current: bool| {
        let opened = Session::opened((*s.doc).clone(), None);
        opened.take_saved_beads(file, current);
        opened
    };
    let volume = |s: &Session| {
        let held = s.weld_beads.lock().unwrap();
        held.built[&id].beads.as_ref().unwrap()[0].body.volume_at(1e-9).unwrap()
    };
    let holds = |s: &Session, wanted: f64, when: &str| {
        let _ = s.weld_beads();
        assert!((volume(s) - wanted).abs() < 1e-3, "{when}: {}, not {wanted}", volume(s));
    };
    let mut theirs = older.beads_to_save();
    theirs[0].weld = id;
    let theirs = file(theirs);

    // saved again before anything is built: still another version's
    let early = open(&theirs, false).beads_to_save();
    assert!(early[0].as_saved && early[0].bodies.len() == 1);

    let first = open(&theirs, false);
    holds(&first, 640.0, "opened");
    let news = first.take_weld_news();
    assert!(matches!(&news[..], [WeldNews::AsSaved(name, _)] if name == "W1"), "{news:?}");
    // (this version's own file, the bead in it another's: as when it was first opened)
    let again = file(first.beads_to_save());
    for mut opened in [first, open(&file(early), true), open(&again, true)] {
        // the status compares them where no view has drawn them yet
        let told = opened.execute("weld.status", &json!({})).unwrap().to_string();
        assert!(told.contains("came out differently") && told.contains("Use Rebuilt Body"), "{told}");
        holds(&opened, 640.0, "in the status");
        assert_eq!(opened.rebuilt_to_use(), ["W1"]);
        let used = opened.execute("timeline.use_rebuilt", &json!({"bodies": ["W1"]})).unwrap();
        assert_eq!(used["bodies"], json!(["W1"]));
        holds(&opened, 360.0, "the rebuilt one used");
        assert!(opened.rebuilt_to_use().is_empty() && !opened.beads_to_save()[0].as_saved);
        let told = opened.execute("weld.status", &json!({})).unwrap().to_string();
        assert!(!told.contains("came out differently"), "{told}");
        opened.execute("edit.undo", &json!({})).unwrap();
        holds(&opened, 640.0, "undone");
        assert_eq!(opened.rebuilt_to_use(), ["W1"]);
        opened.execute("edit.redo", &json!({})).unwrap();
        holds(&opened, 360.0, "redone");
    }

    // a part put on the end of the base (at x 12), clear of the bead (to x 8): this version's bead takes its place,
    // which is said
    let mut beside = open(&theirs, false);
    holds(&beside, 640.0, "before a part is put beside it");
    beside.take_weld_news();
    let near = json!({"length":4,"width":10,"height":4,"corner":[12,-5,2],"operation":"new","body_name":"Near"});
    beside.execute("solid.box", &near).unwrap();
    holds(&beside, 360.0, "a part put beside it");
    let news = beside.take_weld_news();
    assert!(matches!(&news[..], [WeldNews::BuiltAgain(name, _)] if name == "W1"), "{news:?}");

    // an edit of the weld builds it here: throat 5, 5 x 5 x 40
    let mut edited = open(&theirs, false);
    holds(&edited, 640.0, "before the edit");
    (weld["size"], weld["replace"]) = (json!({"a":5}), json!(id));
    edited.execute("weld.create", &weld).unwrap();
    holds(&edited, 1000.0, "edited");
    assert!(edited.rebuilt_to_use().is_empty());

    let saved = s.weld_beads.lock().unwrap().built[&id].beads.clone().unwrap();
    assert_eq!(beads_differ(&saved, &Ok(saved.clone())), None);
    // the same beads in another order are the same weld; one of them twice is not
    let (three, four) = (saved[0].clone(), older.weld_beads.lock().unwrap().built[&older.doc.welds[0].id].beads.clone().unwrap().remove(0));
    let both = [three.clone(), four.clone()];
    assert_eq!(beads_differ(&both, &Ok(vec![four, three.clone()])), None);
    assert!(beads_differ(&both, &Ok(vec![three.clone(), three.clone()])).is_some());
    // where one differs, it is the one told of, not the one that now has its place in the list
    let five = edited.weld_beads.lock().unwrap().built[&id].beads.clone().unwrap().remove(0);
    let told = beads_differ(&both, &Ok(vec![both[1].clone(), five])).unwrap();
    assert!(told.contains("360.000 mm³ saved, 1000.000 mm³ rebuilt"), "{told}");
    assert_eq!(beads_differ(&saved, &Err("no joint.".into())).as_deref(), Some("it is no longer built: no joint"));
    assert_eq!(beads_differ(&saved, &Ok(Vec::new())).as_deref(), Some("beads: 1 saved, 0 rebuilt"));
}

/// W125: butt welds in other grooves are not alike; the groove a fillet still holds from the panel says nothing.
#[test]
fn butt_welds_in_other_grooves_are_not_alike_w596b() {
    let weld = |kind: &str, groove: &str| WeldSettings { weld_type: kind.into(), groove: groove.into(), ..WeldSettings::default() };
    assert!(same_but_place(&weld("butt", "v"), &weld("butt", "v")));
    assert!(!same_but_place(&weld("butt", "v"), &weld("butt", "square")));
    assert!(same_but_place(&weld("fillet", "v"), &weld("fillet", "square")));
}

/// W688: a treatment builds no bead again, and two welds that differ in it are not fused into one, which would lose it.
#[test]
fn a_treatment_is_no_part_of_the_bead_but_of_the_weld_w688() {
    let treatment = Some(solidcraft_doc::weld::WeldTreatment { preheat: Some("min 100 °C".into()), ..Default::default() });
    let (plain, treated) = (WeldSettings::default(), WeldSettings { treatment, ..WeldSettings::default() });
    assert!(shape_of(&plain) == shape_of(&treated) && same_weld(&plain, &treated));
    assert!(same_but_place(&treated, &treated) && !same_but_place(&plain, &treated));
}

/// W575: welds saved, opened and saved again are the same welds with the same beads, in a mm and in an inch design; so they
/// are after an edit is undone and done again; a file without its beads builds the same ones.
#[test]
fn welds_saved_opened_and_saved_again_stay_the_same_w575() {
    use serde_json::json;
    let sets = [
        json!({"size":{"a":3},"face":"flat","process":"135","wps":"12"}),
        json!({"size":{"a":3},"both_sides":true,"other_side":{"weld_type":"fillet","size":{"z":4}},"bead_colour":[0,128,255],"density":7850}),
        json!({"size":{"a":3},"spans":{"count":2,"length_mm":10,"pitch_mm":20},"treatment":{"low_hydrogen":true}}),
        json!({"size":{"a":3},"extent":["5 mm","20 mm"],"symbol_look":{"font_size":20},
            "symbol":{"by_hand":{"arrow_side":{"size":{"kind":"throat","mm":7}}}}}),
    ];
    let saved = |s: &Session, beads: bool| {
        let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, beads).unwrap();
        solidcraft_io::read_design_with_model(&bytes).unwrap()
    };
    let beads = |s: &Session| -> Vec<(String, f64)> { s.weld_beads().iter().map(|b| (b.name.clone(), b.body.volume_at(1e-6).unwrap())).collect() };
    let alike = |a: &[(String, f64)], b: &[(String, f64)]| {
        a.len() == b.len() && a.iter().zip(b).all(|((name, v), (other, w))| name == other && (v - w).abs() <= 1e-4 * v)
    };
    let mut wrong: Vec<String> = Vec::new();
    for unit in ["mm", "in"] {
        let mut s = Session::default();
        let mut first = serde_json::Value::Null;
        for (n, set) in (0_u32..).zip(&sets) {
            let weld = crate::tests::tee_weld(&mut s, n, set.clone());
            s.execute("weld.create", &weld).unwrap_or_else(|e| panic!("{set}: {e}"));
            if n == 0 {
                first = weld;
            }
        }
        s.execute("document.units", &json!({"units": unit})).unwrap();
        let mut check = |s: &Session, when: &str, with_beads: bool| {
            let when = format!("{unit}, {when}, {} its beads", if with_beads { "with" } else { "without" });
            let was = beads(s);
            let (doc, model) = saved(s, with_beads);
            if doc.welds != s.doc.welds || doc.units != unit {
                wrong.push(format!("{when}: the file holds other welds, or another unit ({})", doc.units));
            }
            let kept = |model: &Option<solidcraft_doc::SavedModel>| -> Vec<_> {
                model.iter().flat_map(solidcraft_doc::SavedModel::weld_beads).map(|b| (b.weld, b.bodies.len(), b.notices)).collect()
            };
            let there = if with_beads { s.doc.welds.len() } else { 0 };
            if kept(&model).len() != there {
                wrong.push(format!("{when}: the file holds the beads of {} welds", kept(&model).len()));
            }
            let opened = Session::opened(doc, model.as_ref());
            let now = beads(&opened);
            if !alike(&was, &now) {
                wrong.push(format!("{when}: beads {now:?}, not {was:?}"));
            }
            let (again, model_again) = saved(&opened, with_beads);
            if serde_json::to_string(&again.welds).unwrap() != serde_json::to_string(&s.doc.welds).unwrap() || again.units != unit {
                wrong.push(format!("{when}: saved again, other welds"));
            }
            if kept(&model_again) != kept(&model) {
                wrong.push(format!("{when}: saved again, other beads"));
            }
        };
        check(&s, "as made", true);
        check(&s, "as made", false);
        let as_made = s.doc.welds.clone();
        // the throat of 3 mm made 5
        (first["size"], first["replace"]) = (json!({"a": "5 mm"}), json!(as_made[0].id));
        s.execute("weld.create", &first).unwrap();
        let edited = s.doc.welds.clone();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.welds, as_made, "{unit}: undone");
        check(&s, "undone", true);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.welds, edited, "{unit}: done again");
        assert!((edited[0].settings.size["a"] - 5.0).abs() < 1e-9, "{:?}", edited[0].settings.size);
        check(&s, "done again", true);
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// W206: a bead that cannot be stored exactly costs its own weld a build, not the other weld's beads.
#[test]
fn a_bead_that_cannot_be_stored_costs_its_own_weld_alone_w520() {
    let mut s = Session::default();
    for n in 0..2 {
        let weld = crate::tests::tee_weld(&mut s, n, serde_json::json!({"face":"flat","size":{"a":3}}));
        s.execute("weld.create", &weld).unwrap();
    }
    let _ = s.weld_beads();
    let model = s.model.saved_if_checked(&s.doc).unwrap();
    let parts = model.bodies.len();
    let saved = model.with_weld_beads(s.beads_to_save());
    assert_eq!(saved.bodies.len(), parts + 2);
    let mut unusable = vec![false; parts + 2];
    assert!(saved.without_weld_beads(&unusable).is_none());
    unusable[parts] = true;
    let (rest, kept) = saved.without_weld_beads(&unusable).unwrap();
    assert_eq!(rest.weld_beads().iter().map(|b| b.weld).collect::<Vec<_>>(), [s.doc.welds[1].id]);
    assert_eq!(rest.bodies.len(), parts + 1);
    assert!(kept.into_iter().eq((0..parts).chain([parts + 1])), "the parts and the second bead");
}

/// W206: a design file is hostile input. Of two welds' beads the first record is written by hand: a solid
/// repeated or not there, or counts that overflow the sum or the "+ 1" they are told with, cost that weld
/// its saved bead and nothing else. Another build's beads do not come with the features taken from it.
#[test]
fn hostile_bead_records_are_refused_w558() {
    use serde_json::json;
    let mut s = Session::default();
    for n in 0..2 {
        let weld = crate::tests::tee_weld(&mut s, n, json!({"face":"flat","size":{"a":3}}));
        s.execute("weld.create", &weld).unwrap();
    }
    let _ = s.weld_beads();
    let ids = [s.doc.welds[0].id, s.doc.welds[1].id];
    let saved = || s.model.saved_if_checked(&s.doc).unwrap().with_weld_beads(s.beads_to_save());
    let parts = saved().bodies.len() - 2;
    let read = |key: &str, value: serde_json::Value| {
        let mut file = saved();
        file.records["weld_beads"][0][key] = value;
        file.weld_beads()
    };
    let welds = |key: &str, value: serde_json::Value| read(key, value).iter().map(|b| b.weld).collect::<Vec<_>>();
    assert_eq!(welds("bodies", json!([parts])), ids, "as it was saved");
    for bodies in [json!([parts, parts]), json!([parts + 2]), json!(vec![parts; 100_000])] {
        assert_eq!(welds("bodies", bodies), [ids[1]]);
    }
    assert_eq!(welds("bodies", json!([parts + 1])), [ids[0]], "the second weld's solid is taken");

    // passes 2 + 3 are 5
    let passes = |layout: [u32; 2]| json!([{"OtherSidePasses":{"layout":layout,"limit":[6.0,"a table"]}}]);
    let told = read("notices", passes([2, 3]))[0].notices[0].text().unwrap();
    assert!(told.contains("5 passes"), "{told}");
    let tack = json!([{"Tack":{"Overlap":{"tack":u64::MAX}}}]);
    let tacks = json!([{"TacksLaid":{"asked":[1,1],"there":[u64::MAX,1]}}]);
    for notices in [passes([u32::MAX, 1]), tack, tacks] {
        assert_eq!(welds("notices", notices), [ids[1]]);
    }

    assert!(saved().up_to_first_changed(&s.doc).unwrap().weld_beads().is_empty());
}

/// W206: the boxes a file says a bead's parts and beads take are not believed: with none, with the bead's alone, or
/// without it the bead would stay as good when its plate is moved away. It is built again, as one saved with no region.
/// (The web's box ends at x = 4, the plate's at z = 8; the bead, on the web's face, lies outside both.)
#[test]
fn a_saved_bead_whose_region_covers_nothing_is_built_again_w558() {
    let mut s = Session::default();
    let weld = crate::tests::tee_weld(&mut s, 0, serde_json::json!({"face":"flat","size":{"a":3}}));
    s.execute("weld.create", &weld).unwrap();
    let _ = s.weld_beads();
    let id = s.doc.welds[0].id;
    let file = s.model.saved_if_checked(&s.doc).unwrap().with_weld_beads(s.beads_to_save());
    let honest = file.records["weld_beads"][0]["region"].as_array().unwrap().clone();
    let stands = |region: &[serde_json::Value]| {
        let mut file = solidcraft_doc::SavedModel { records: file.records.clone(), bodies: file.bodies.clone() };
        file.records["weld_beads"][0]["region"] = region.to_vec().into();
        s.take_saved_beads(&file, true);
        s.weld_beads.lock().unwrap().built[&id].region.is_some()
    };
    assert!(stands(&honest), "as it was saved");
    let (bead, parts) = honest.split_last().unwrap();
    for forged in [&honest[..0], std::slice::from_ref(bead), parts] {
        assert!(!stands(forged), "{forged:?}");
    }
}

/// W121: a weld edited again while its beads as they were before are still built in the background
/// keeps the ones placed since (size a 4, not the 3 being built); and once undone, nothing more is
/// told of it.
#[test]
fn beads_placed_while_older_ones_build_stay() {
    let (mut s, id, world) = stem_welded();
    let mut older = Stale {
        id,
        settings: s.doc.welds[0].settings.clone(),
        over: Vec::new(),
        inches: false,
        name: s.doc.welds[0].name(),
        measured: None,
        as_rebuilt: false,
        shown_elsewhere: false,
    };
    older.settings.size.insert("a".into(), 3.0);
    let built_size = |s: &Session| {
        s.weld_beads.lock().unwrap().building = true;
        assert!(start_building(&s.weld_beads, &Arc::new(LeftOut::of(s, 0)), &world, &world, std::slice::from_ref(&older)));
        for _ in 0..12_000 {
            if !s.weld_beads_building() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let held = s.weld_beads.lock().unwrap();
        assert!(!held.building && held.built[&id].beads.is_ok());
        held.built[&id].settings.size["a"]
    };
    assert_eq!(built_size(&s), 4.0, "placed since that build started");
    // (none placed since: what is built is kept)
    s.weld_beads.lock().unwrap().newer.clear();
    assert_eq!(built_size(&s), 3.0);

    s.keep_early_weld(id, Vec::new());
    assert_eq!(s.take_weld_news(), [WeldNews::Placed(older.name.clone())]);
    s.weld_beads.lock().unwrap().news.push(WeldNews::Ready(older.name.clone()));
    s.execute("edit.undo", &serde_json::json!({})).unwrap();
    assert!(s.doc.welds.is_empty() && s.take_weld_news().is_empty(), "the weld is gone");
}

/// W588b: a part of an assembly hidden while a weld on it is still to be built: nothing is built for that. (A
/// parameter, added by a program, does build it.)
#[test]
fn hiding_a_part_builds_no_bead_w588b() {
    use serde_json::json;
    let mut s = Session::default();
    for (name, size, corner) in [("Plate", [200, 60, 8], [-100, -30, -8]), ("Stem", [100, 8, 40], [-50, -4, 0])] {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":name,"grounded":false})).unwrap();
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    let edge = s.world_state().unwrap().body("Stem").unwrap().body.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap().0;
    let picks = json!({"line":[{"body":"Stem","index":edge,"edge":[0,-4,0]}]});
    s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":picks})).unwrap();
    let id = s.doc.welds[0].id;
    let unfinished = |s: &Session| s.weld_beads.lock().unwrap().early.contains(&id);
    s.keep_early_weld(id, Vec::new());
    s.execute("browser.visibility", &json!({"items":["Stem"],"visible":false})).unwrap();
    assert!(unfinished(&s) && !s.body_visible("Stem"));
    s.execute("parameters.add", &json!({"name":"gap","expression":"1 mm"})).unwrap();
    assert!(!unfinished(&s));
}

/// W588c: the stem shown 10 above its plate by a drag not let go yet, its weld still to be built. A command that ties the
/// welds builds the bead where the design has the stem, not where it is shown (there it finds no joint), and the frame
/// stays shown. The view, asked for that frame, builds nothing and leaves the bead of the dragged part out.
#[test]
fn a_frame_shown_ahead_ties_no_weld_w588c() {
    use serde_json::json;
    let mut s = Session::default();
    for (name, size, corner) in [("Plate", [200, 60, 8], [-100, -30, -8]), ("Stem", [100, 8, 40], [-50, -4, 0])] {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":name,"grounded":false})).unwrap();
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    let edge = s.world_state().unwrap().body("Stem").unwrap().body.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap().0;
    let picks = json!({"line":[{"body":"Stem","index":edge,"edge":[0,-4,0]}]});
    s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":picks})).unwrap();
    let (id, world) = (s.doc.welds[0].id, s.world_state().unwrap());
    let _ = s.with_weld_beads_soon(world);
    s.keep_early_weld(id, Vec::new());

    let stem = s.doc.occurrences[1].clone();
    let params = json!({"path":[stem.id],"at":[0,0,0],"point":[0,0,10]});
    let moves = s.drag_frame(&params, &BTreeMap::new()).unwrap();
    assert!((moves[&stem.id][3][2] - stem.transform[3][2] - 10.0).abs() < 1e-9, "{moves:?}");
    s.drag_preview = Some(crate::DragPreview { design: s.doc.clone(), moves });
    let ahead = s.world_state().unwrap();
    let told = s.weld_beads_told();
    let shown = s.with_weld_beads_ahead(ahead.clone());
    assert!(shown.bodies.len() == ahead.bodies.len() && s.weld_beads_told() == told && !s.weld_beads_building());
    assert!(Arc::ptr_eq(&shown, &s.with_weld_beads_ahead(ahead)), "the same picture while nothing changes");

    s.execute("joint.solve", &json!({})).unwrap();
    assert!(s.drag_preview.is_some());
    assert!(s.weld_beads.lock().unwrap().built[&id].beads.as_ref().is_ok_and(|beads| !beads.is_empty()), "built on the plate");
}

/// While a weld along the stem's foot edge is still being built, the same joint is asked for by the stem's side and the
/// plate's top: the window is told to wait for it, a program is refused. The bead there, nothing is waited for; nor is
/// it for a weld on parts 440 mm away. The foot's other side is welded.
#[test]
fn a_joint_is_not_welded_twice_while_its_weld_is_rebuilt_w623() {
    use serde_json::json;
    let (mut s, id, _) = stem_welded();
    for (name, size, corner) in [("Far plate", [200, 60, 8], [-100, 470, -8]), ("Far stem", [100, 8, 40], [-50, 496, 0])] {
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"operation":"new","body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    let _ = s.weld_beads();
    let world = s.world_state().unwrap();
    let faces = |stem: &str, plate: &str, y: f64, out: f64| {
        let pick = |name: &str, p: [f64; 3]| {
            let (_, index) = world.body(name).unwrap().body.nearest_face(p.into()).unwrap();
            json!({"body":name,"index":index,"face":p})
        };
        json!({"weld_type":"fillet","size":{"a":4},"picks":{"line":[pick(stem, [0.0, y, 20.0]), pick(plate, [0.0, y + out, 0.0])]}})
    };
    let preview = |s: &Session, asked: &serde_json::Value| {
        let (settings, on) = s.weld_preview_plan(asked).unwrap().unwrap();
        let shown = build_weld_preview(&settings, &on).unwrap();
        s.keep_weld_preview(settings, &on, shown, Arc::from([]));
    };
    let building = |s: &Session, on: bool| s.weld_beads.lock().unwrap().building = on;
    let (again, far) = (faces("Stem", "Plate", -4.0, -16.0), faces("Far stem", "Far plate", 496.0, -16.0));

    preview(&s, &again);
    building(&s, true);
    assert_eq!(s.weld_to_compare(&again), None, "its bead is there");
    s.keep_early_weld(id, Vec::new());
    assert_eq!(s.weld_to_compare(&again), Some(s.doc.welds[0].name()));
    let mut edited = again.clone();
    edited["replace"] = json!(id);
    assert_eq!(s.weld_to_compare(&edited), None, "it takes the weld's place");
    preview(&s, &far);
    assert_eq!(s.weld_to_compare(&far), None, "far from it");
    preview(&s, &again);
    building(&s, false);
    assert_eq!(s.weld_to_compare(&again), None, "nothing is on the way");

    building(&s, true);
    let before = s.doc.clone();
    let refused = s.execute("weld.create", &again).unwrap_err().to_string();
    assert!(refused.contains("weld W1 is already here, on the same side"), "{refused}");
    assert_eq!(s.doc, before);
    s.execute("weld.create", &faces("Stem", "Plate", 4.0, 16.0)).unwrap();
    assert_eq!(s.doc.welds.len(), 2);
}

/// A weld converted to a body is built for no status, its body on the joint or moved 500 mm off it; what lays it
/// takes the very bead it was converted from, and so does the status after an undo.
#[test]
fn a_weld_that_is_a_body_is_not_built_again_w850() {
    use serde_json::json;
    let (mut s, id, world) = stem_welded();
    let _ = s.with_weld_beads(world);
    let held = |s: &Session| s.weld_beads.lock().unwrap().built.get(&id).map(|b| b.beads.as_ref().unwrap()[0].body.solid_id());
    let bead = held(&s);
    assert!(bead.is_some());
    let status = |s: &mut Session| s.execute("weld.status", &json!({})).unwrap()["welds"][0]["status"].as_str().unwrap().to_owned();

    let made = s.execute("weld.to_bodies", &json!({})).unwrap();
    let body = made["converted"][0]["body"].clone();
    let _ = s.with_weld_beads(s.world_state().unwrap());
    assert_eq!(held(&s), None, "the view draws none beside the body");
    let laid = s.weld_laid_on(id, &s.world_state().unwrap()).unwrap();
    assert_eq!(laid.bodies.first().map(Body::solid_id), bead, "laid again for the list");
    // (beads built for a status are kept, which `told` counts)
    let told = s.weld_beads_told();
    assert_eq!((status(&mut s).as_str(), s.weld_beads_told()), ("converted", told));
    s.execute("solid.move", &json!({"bodies":[body],"translate":[0,0,500]})).unwrap();
    let told = s.weld_beads_told();
    assert_eq!((status(&mut s).as_str(), s.weld_beads_told()), ("converted", told), "its body moved off");

    for _ in 0..2 {
        s.execute("edit.undo", &json!({})).unwrap();
    }
    assert_eq!(status(&mut s), "built");
    assert_eq!(held(&s), bead, "the bead it had");
}

/// W862: a weld renamed, renumbered or brought back by undo keeps the bead it has: it is not built again, only called
/// by the new name.
#[test]
fn a_renamed_weld_keeps_its_bead_w862() {
    use serde_json::json;
    let (mut s, id, world) = stem_welded();
    let _ = s.with_weld_beads(world);
    let held = |s: &Session| {
        let _ = s.with_weld_beads(s.world_state().unwrap());
        let held = s.weld_beads.lock().unwrap();
        let bead = &held.built[&id].beads.as_ref().unwrap()[0];
        (bead.name.clone(), bead.body.solid_id())
    };
    let (first, bead) = held(&s);
    assert!(first.starts_with("W1 "), "{first}");
    let kind = first.strip_prefix("W1 ").unwrap().to_owned();
    for (name, shown) in [("W12", "W12"), ("Rib", "Rib")] {
        s.execute("weld.rename", &json!({"id": id, "name": name})).unwrap();
        assert_eq!(held(&s), (format!("{shown} {kind}"), bead), "{name}");
        assert_eq!(s.weld_of_body(&format!("{shown} {kind}")), Some(id));
    }
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(held(&s), (format!("W12 {kind}"), bead), "undone");
    s.execute("weld.renumber", &json!({})).unwrap();
    assert_eq!(held(&s), (first, bead), "renumbered");
}

/// W892: a design saved with its weld converted to a body, and opened again, has no bead of that weld: the first
/// list lays it, the next ones take that bead, and the view still draws none. With its plate 1 mm thicker below it is laid anew.
#[test]
fn a_converted_weld_of_an_opened_design_is_laid_once_w892() {
    use serde_json::json;
    let (mut s, id, world) = stem_welded();
    let _ = s.with_weld_beads(world);
    s.execute("weld.to_bodies", &json!({})).unwrap();
    let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
    let (doc, model) = solidcraft_io::read_design_with_model(&bytes).unwrap();
    let mut opened = Session::opened(doc, model.as_ref());
    let kept = |s: &Session| -> Vec<usize> {
        let held = s.weld_beads.lock().unwrap();
        assert!(!held.built.contains_key(&id), "none for the view");
        let of = held.before.iter().filter(|(of, _)| *of == id);
        of.map(|(_, b)| b.beads.as_ref().unwrap()[0].body.solid_id()).collect()
    };
    assert!(kept(&opened).is_empty(), "none in the file");
    // (held to the end: a solid is told by its address)
    let first = opened.weld_laid_on(id, &opened.world_state().unwrap()).unwrap();
    let solid = first.bodies[0].solid_id();
    assert_eq!(kept(&opened), [solid]);
    opened.execute("weld.export", &json!({})).unwrap();
    let _ = opened.with_weld_beads(opened.world_state().unwrap());
    assert_eq!(kept(&opened), [solid], "taken, not laid again");

    let more = json!({"length":200,"width":60,"height":1,"corner":[-100,-30,-9],"operation":"join","targets":["Plate"]});
    opened.execute("solid.box", &more).unwrap();
    let again = opened.weld_laid_on(id, &opened.world_state().unwrap()).unwrap();
    assert!(again.bodies[0].solid_id() != solid, "its plate changed");
    assert_eq!(kept(&opened), [again.bodies[0].solid_id()]);
}

/// W979p: a suppressed weld of an opened design is laid once for the lists too, as a converted one is (W892): the next list
/// takes that bead, and no weld is drawn.
#[test]
fn a_suppressed_weld_of_an_opened_design_is_laid_once_w979p() {
    use serde_json::json;
    let (mut s, id, _) = stem_welded();
    s.doc_mut().welds[0].suppressed = true;
    let bytes = s.design_container(solidcraft_io::DesignCompression::Fast, false, true).unwrap();
    let (doc, model) = solidcraft_io::read_design_with_model(&bytes).unwrap();
    let mut opened = Session::opened(doc, model.as_ref());
    let laid = |s: &Session| s.weld_laid_on(id, &s.world_state().unwrap()).unwrap().bodies.remove(0);
    // (held to the end: a solid is told by its address)
    let first = laid(&opened);
    opened.execute("weld.export", &json!({})).unwrap();
    assert_eq!(laid(&opened).solid_id(), first.solid_id(), "taken, not laid again");
    assert!(opened.weld_beads().is_empty(), "none drawn");
}

/// W921: a fillet with penetration is laid once without it for the lists: the next list takes that bead, the view keeps the
/// one with its root. With its throat changed, or its plate 1 mm thicker below, it is laid anew.
#[test]
fn a_penetrated_weld_is_laid_once_without_its_root_for_the_lists_w921() {
    use serde_json::json;
    let (mut s, id, _) = stem_welded();
    s.doc_mut().welds[0].settings.size.insert("s".into(), 5.0);
    let _ = s.with_weld_beads(s.world_state().unwrap());
    let drawn = |s: &Session| s.weld_beads.lock().unwrap().built[&id].beads.as_ref().unwrap()[0].body.clone();
    let laid = |s: &Session| s.weld_laid_on(id, &s.world_state().unwrap()).unwrap().bodies.remove(0);
    let volume = |b: &Body| b.volume_at(1e-6).unwrap();
    let (root, first) = (drawn(&s), laid(&s));
    assert!(volume(&first) < volume(&root) - 1.0, "without its root: {} of {}", volume(&first), volume(&root));
    s.execute("weld.export", &json!({})).unwrap();
    assert_eq!(laid(&s).solid_id(), first.solid_id(), "taken, not laid again");
    assert_eq!(drawn(&s).solid_id(), root.solid_id(), "the view keeps its own");
    assert_eq!(s.weld_beads.lock().unwrap().bare.len(), 1);

    s.doc_mut().welds[0].settings.size.insert("a".into(), 3.0);
    let thinner = laid(&s);
    assert!(volume(&thinner) < volume(&first), "a 3 is laid anew");
    let more = json!({"length":200,"width":60,"height":1,"corner":[-100,-30,-9],"operation":"join","targets":["Plate"]});
    s.execute("solid.box", &more).unwrap();
    assert!(laid(&s).solid_id() != thinner.solid_id(), "its plate changed");
    assert_eq!(s.weld_beads.lock().unwrap().bare.len(), 1, "one kept of a weld");
}

/// W588: a move is told to wait while a bead is built, and not once it is there: then it builds none itself. Asked
/// with no build under way, the build is started.
#[test]
fn a_move_waits_until_the_beads_are_built_w588() {
    let (s, id, world) = stem_welded();
    let _ = s.with_weld_beads(world.clone());
    assert!(!s.waits_for_weld_beads("solid.move"), "the bead is there");
    s.weld_beads.lock().unwrap().building = true;
    assert!(s.waits_for_weld_beads("solid.move") && !s.waits_for_weld_beads("parameters.add"));
    s.weld_beads.lock().unwrap().building = false;

    assert_eq!(s.weld_awaited(), None);
    s.keep_early_weld(id, Vec::new());
    assert_eq!(s.weld_awaited(), Some(s.doc.welds[0].name()));
    s.weld_beads.lock().unwrap().before.clear();
    // (each turn finds the build it started under way, or over)
    while s.waits_for_weld_beads("solid.move") {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(s.weld_beads.lock().unwrap().built[&id].beads.as_ref().is_ok_and(|beads| !beads.is_empty()));
    let told = s.weld_beads_told();
    s.tie_welds_to_model();
    assert_eq!(s.weld_beads_told(), told, "nothing left for the move to build");
}

/// W121: two parts of an assembly, the web's weld still being worked out. The window's next edit, which no
/// joint solves, builds no bead (a program's does, as does the window's command that solves parts). With a
/// joint an edit needs what the beads tie again (when it asks for that: W863 below); the next weld does not.
#[test]
fn an_edit_a_bead_changes_nothing_of_builds_none_w563() {
    use serde_json::json;
    let mut s = Session::default();
    for (name, size, corner) in [("Plate", [200, 60, 8], [-100, -30, -8]), ("Stem", [100, 8, 40], [-50, -4, 0])] {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":name,"grounded":false})).unwrap();
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    let edge = s.world_state().unwrap().body("Stem").unwrap().body.nearest_edge([0.0, -4.0, 0.0].into(), 1e-6).unwrap().unwrap().0;
    let picks = json!({"line":[{"body":"Stem","index":edge,"edge":[0,-4,0]}]});
    s.execute("weld.create", &json!({"weld_type":"fillet","size":{"a":4},"picks":picks})).unwrap();
    let id = s.doc.welds[0].id;
    let unfinished = |s: &Session| s.weld_beads.lock().unwrap().early.contains(&id);
    let holds_plate = |s: &Session| s.doc.weld_touches.lock().unwrap().get(&id).is_some_and(|parts| parts.contains("Plate"));

    s.keep_early_weld(id, Vec::new());
    s.execute("parameters.add", &json!({"name":"gap","expression":"1 mm"})).unwrap();
    assert!(!unfinished(&s) && holds_plate(&s), "no view: built for a program");

    let _ = s.with_weld_beads_soon(s.world_state().unwrap());
    assert!(!s.weld_beads_building(), "the view draws the bead there is");
    s.keep_early_weld(id, Vec::new());
    let told = s.weld_beads_told();
    s.execute("parameters.add", &json!({"name":"lap","expression":"1 mm"})).unwrap();
    assert!(unfinished(&s) && s.weld_beads_told() == told, "built for an edit that reads nothing of it");
    s.execute("joint.solve", &json!({})).unwrap();
    assert!(!unfinished(&s) && holds_plate(&s), "built before parts are solved");

    let joint = s.doc.weld_joints(&s.model.state(), &[]).remove(0);
    s.doc_mut().assembly.joints.push(joint);
    let needs = |s: &Session, id: &str| s.needs_weld_ties(crate::find_command(id).unwrap());
    assert!(needs(&s, "parameters.add") && !needs(&s, "weld.create"));
    assert!(!needs(&s, "assembly.bom") && needs(&s, "joint.solve"), "the parts list solves nothing (W966)");
    s.weld_beads.lock().unwrap().asked = None;
    assert!(needs(&s, "weld.create"));
}

/// H15: a spot picked on Top holds Under, the sheet below it, but not in the configuration that has Under 5 mm lower. A
/// study's step there lets go of it; the copy for a picture says that it lacks the bead; the design keeps its own.
#[test]
fn a_study_holds_by_the_beads_of_the_configuration_shown_w966() {
    use serde_json::json;
    let mut s = Session::default();
    s.execute("parameters.add", &json!({"name":"gap","expression":"0 mm"})).unwrap();
    for (name, height, z) in [("Under", 1.5, "-1.5 mm - gap"), ("Top", 1.0, "0 mm")] {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":name,"grounded":false})).unwrap();
        s.execute("solid.box", &json!({"length":60,"width":40,"height":height,"corner":[-30, -20, z],"body_name":name})).unwrap();
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    s.execute("config.configure", &json!({"params":["gap"]})).unwrap();
    for (row, gap) in [("Far", "5 mm"), ("Near", "0 mm")] {
        s.execute("config.row", &json!({"name":row,"values":{"param:gap":gap}})).unwrap();
    }
    s.execute("config.activate", &json!({"row":"Near"})).unwrap();
    let (_, face) = s.world_state().unwrap().body("Top").unwrap().body.nearest_face([0.0, 0.0, 1.0].into()).unwrap();
    let picks = json!({"point":[{"body":"Top","index":face,"face":[0.0,0.0,1.0]}]});
    s.execute("weld.create", &json!({"weld_type":"spot","size":{"d":5},"picks":picks})).unwrap();
    let id = s.doc.welds[0].id;
    let _ = s.with_weld_beads(s.world_state().unwrap());
    let holds_under = |s: &Session| s.doc.weld_touches.lock().unwrap().get(&id).is_some_and(|parts| parts.contains("Under"));
    assert!(holds_under(&s));

    let told = s.weld_beads_told();
    let study = json!({"name":"Apart","steps":10,"configs":[{"step":0,"config":"Far"}]});
    let play = |s: &mut Session| {
        let made = s.execute("motion.study", &study).unwrap()["study"].clone();
        s.execute("motion.play", &json!({"study":made,"step":0})).unwrap();
    };
    let mut picture = s.scratch_building_no_beads();
    play(&mut picture);
    assert!(picture.lacks_weld_beads());
    let mut own = s.scratch_with_own_beads();
    play(&mut own);
    assert!(!holds_under(&own), "5 mm below it");
    assert!(holds_under(&s) && s.weld_beads_told() == told, "the design's own beads and ties stay");

    // H40: so do the plot, the exports, the trace and the collision check, which all put a step's model on through this
    let mut made = s.scratch();
    made.execute("motion.study", &study).unwrap();
    let raw = made.doc.assembly.studies[0].clone();
    let mut sampled = made.scratch();
    let mut applier = crate::cmd::motion::StudyModelApplier::new(&sampled);
    assert!(applier.apply(&mut sampled, &raw, 0.0, "motion.plot").unwrap());
    assert!(!holds_under(&sampled), "5 mm below it");
    assert!(holds_under(&made) && holds_under(&s) && s.weld_beads_told() == told, "the design's own beads and ties stay");
    // the copy for a picture: the one the command makes of it builds none either, and the picture knows
    let mut picture = s.scratch_building_no_beads();
    let id = picture.execute("motion.study", &study).unwrap()["study"].clone();
    assert!(!picture.lacks_weld_beads());
    picture.execute("motion.export", &json!({"study":id,"samples":2})).unwrap();
    assert!(picture.lacks_weld_beads() && !s.lacks_weld_beads() && s.weld_beads_told() == told);
}

/// W863: Top is fixed to the grounded Base, and a spot picked on Top alone, its bead still being worked out, holds Under,
/// the sheet below it. An edit that moves no part builds no bead. One after which the joint lifts Top by 5 mm has the bead
/// built first, on the parts as they were: Under goes along. Without the tie it stayed at -1.5.
#[test]
fn an_edit_builds_beads_only_where_the_joints_move_a_part_w863() {
    use serde_json::json;
    let mut s = Session::default();
    let parts = [
        ("Base", [60.0, 40.0, 1.5], [70.0, -20.0, -1.5]),
        ("Under", [60.0, 40.0, 1.5], [-30.0, -20.0, -1.5]),
        ("Top", [60.0, 40.0, 1.0], [-30.0, -20.0, 0.0]),
    ];
    for (name, size, corner) in parts {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":name,"grounded":name == "Base"})).unwrap();
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    let (_, face) = s.world_state().unwrap().body("Top").unwrap().body.nearest_face([0.0, 0.0, 1.0].into()).unwrap();
    let picks = json!({"point":[{"body":"Top","index":face,"face":[0.0,0.0,1.0]}]});
    s.execute("weld.create", &json!({"weld_type":"spot","size":{"d":5},"picks":picks})).unwrap();
    let id = s.doc.welds[0].id;
    let _ = s.weld_beads();

    let mut joint = s.doc.weld_joints(&s.model.state(), &[]).remove(0);
    let at: Vec<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
    (joint.id, joint.name) = (9001, "Lift".into());
    (joint.a.occurrence, joint.b.occurrence) = (at[0], at[2]);
    s.doc_mut().assembly.joints.push(joint);
    s.execute("joint.solve", &json!({})).unwrap();
    let _ = s.with_weld_beads_soon(s.world_state().unwrap());
    assert!(!s.weld_beads_building(), "the view draws the bead there is");
    let unfinished = |s: &Session| s.weld_beads.lock().unwrap().early.contains(&id);
    let z = |s: &Session, name: &str| s.world_state().unwrap().body(name).unwrap().body.exact_bounds().unwrap().min.z;

    s.keep_early_weld(id, Vec::new());
    let told = s.weld_beads_told();
    s.execute("parameters.add", &json!({"name":"gap","expression":"1 mm"})).unwrap();
    assert!(unfinished(&s) && s.weld_beads_told() == told, "built for an edit that moves nothing");
    assert!(z(&s, "Top").abs() < 1e-6 && (z(&s, "Under") + 1.5).abs() < 1e-6);
    assert!(s.late_ties.from.is_none(), "nothing kept past the edit");

    // (W897: the window asks first, which builds nothing and changes nothing)
    let edit = |id: &str, params| [(id.to_owned(), params)];
    let lap = edit("parameters.add", json!({"name":"lap","expression":"1 mm"}));
    assert!(!s.edits_wait_for_weld_beads(&lap), "moves nothing");
    // (W960: asked without writing a file)
    let split = edit("component.split_all", json!({}));
    let part = edit("component.save_part", json!({"path": "never-written.scprt"}));
    assert!(!s.edits_wait_for_weld_beads(&split) && !s.edits_wait_for_weld_beads(&part), "moves nothing");
    assert!(s.edits_wait_for_weld_beads(&edit("config.row", json!({"name":"Long"}))), "reads what the bead touches");
    // (W966: a study is only noted down, a copied part brings its welds along; a copy for a picture builds nothing)
    let study = json!({"name":"Swing","steps":10});
    assert!(!s.edits_wait_for_weld_beads(&edit("motion.study", study.clone())), "moves nothing");
    assert!(s.edits_wait_for_weld_beads(&edit("occurrence.copy", json!({"occurrence":at[2]}))), "reads it");
    let told = s.weld_beads_told();
    let mut picture = s.scratch_building_no_beads();
    picture.execute("motion.study", &study).unwrap();
    picture.execute("joint.solve", &json!({})).unwrap();
    assert!(unfinished(&s) && s.weld_beads_told() == told, "built for a picture");
    s.doc_mut().assembly.joints[0].offset = 5.0;
    let (steps, told) = (s.undo.len(), s.weld_beads_told());
    assert!(s.edits_wait_for_weld_beads(&lap), "Top would move");
    assert!(s.edits_wait_for_weld_beads(&split) && s.edits_wait_for_weld_beads(&part), "Top would move after these too");
    assert!(s.edits_wait_for_weld_beads(&edit("weld.to_bodies", json!({"ids":[id]}))), "reads it too");
    assert!(unfinished(&s) && s.weld_beads_told() == told && s.undo.len() == steps && z(&s, "Top").abs() < 1e-6);
    s.execute("parameters.add", &json!({"name":"lap","expression":"1 mm"})).unwrap();
    assert!(!s.edits_wait_for_weld_beads(&edit("parameters.delete", json!({"name":"lap"}))), "nothing left to move");
    let (top, under) = (z(&s, "Top"), z(&s, "Under"));
    assert!((top.abs() - 5.0).abs() < 1e-6, "the joint moves Top: {top}");
    assert!((under - (top - 1.5)).abs() < 1e-6, "Under stayed behind: {under}, Top at {top}");
    assert!(!unfinished(&s), "tied by its bead");
}

/// W121: a design with a joint that cannot hold is opened, which solves nothing, from a file without beads.
/// Side is fixed to the grounded Plate and Top to Side, 5 mm off; a spot picked on Top alone holds it on the
/// Plate. The next weld's Done, the spot still being built, leaves Top there: without the spot it went 5 mm up
/// or down.
#[test]
fn a_weld_not_built_since_opening_still_holds_its_part_w563() {
    use serde_json::json;
    let mut s = Session::default();
    let parts = [
        ("Plate", [160.0, 40.0, 1.5], [-30.0, -20.0, -1.5]),
        ("Top", [60.0, 40.0, 1.0], [-30.0, -20.0, 0.0]),
        ("Side", [60.0, 40.0, 1.0], [70.0, -20.0, 0.0]),
    ];
    for (name, size, corner) in parts {
        s.execute("component.activate", &json!({"component":"root"})).unwrap();
        s.execute("component.create", &json!({"name":name,"grounded":name == "Plate"})).unwrap();
        let p = json!({"length":size[0],"width":size[1],"height":size[2],"corner":corner,"body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    s.execute("component.activate", &json!({"component":"root"})).unwrap();
    let spot = |s: &mut Session, name: &str, x: f64| {
        let (_, face) = s.world_state().unwrap().body(name).unwrap().body.nearest_face([x, 0.0, 1.0].into()).unwrap();
        let picks = json!({"point":[{"body":name,"index":face,"face":[x,0.0,1.0]}]});
        s.execute("weld.create", &json!({"weld_type":"spot","size":{"d":5},"picks":picks})).unwrap();
    };
    spot(&mut s, "Top", 0.0);
    let _ = s.weld_beads();

    let rigid = s.doc.weld_joints(&s.model.state(), &[]).remove(0);
    let at: Vec<u64> = s.doc.occurrences.iter().map(|o| o.id).collect();
    let joint = |id: u64, a: u64, b: u64, offset: f64| {
        let mut j = rigid.clone();
        (j.id, j.name, j.offset) = (id, format!("J{id}"), offset);
        (j.a.occurrence, j.b.occurrence) = (a, b);
        j
    };
    let mut doc = (*s.doc).clone();
    doc.assembly.joints = vec![joint(9001, at[0], at[2], 0.0), joint(9002, at[2], at[1], 5.0)];
    doc.weld_touches = Default::default();
    let mut opened = Session::opened(doc, None);
    assert!(opened.joint_issues().is_empty(), "nothing solved yet");
    let _ = opened.with_weld_beads_soon(opened.world_state().unwrap());
    spot(&mut opened, "Side", 100.0);
    let z = opened.world_state().unwrap().body("Top").unwrap().body.exact_bounds().unwrap().min.z;
    assert!(z.abs() < 1e-6, "Top went to {z}");
    assert!(opened.joint_issues().conflicts.contains_key(&9002), "{:?}", opened.joint_issues());
}

/// W121: beads built for a command that waits for them do not hold up the window, which looks at them (the
/// other thread here) and finds them being built. One cut short is not kept as a weld that does not build.
/// Beads still to be built for a model that is no longer drawn are left to the next build.
#[test]
fn beads_built_for_a_command_hold_up_no_view_w563() {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    let (s, id, world) = stem_welded();
    let forget = || {
        let mut held = s.weld_beads.lock().unwrap();
        held.built.clear();
        held.before.clear();
    };
    let has_bead = || s.weld_beads.lock().unwrap().built.get(&id).is_some_and(|b| b.beads.is_ok());
    let (seen, done, shared) = (AtomicBool::new(false), AtomicBool::new(false), s.weld_beads.clone());
    std::thread::scope(|threads| {
        threads.spawn(|| {
            while !done.load(SeqCst) && !seen.load(SeqCst) {
                if shared.try_lock().is_ok_and(|held| held.building) {
                    seen.store(true, SeqCst);
                }
                std::thread::yield_now();
            }
        });
        for _ in 0..100 {
            if seen.load(SeqCst) {
                break;
            }
            forget();
            let _ = s.with_weld_beads(world.clone());
        }
        done.store(true, SeqCst);
    });
    assert!(seen.load(SeqCst), "the view was locked out until the beads were built");
    assert!(!s.weld_beads_building() && has_bead());
    {
        let (held, weld) = (s.weld_beads.lock().unwrap(), &s.doc.welds[0]);
        let mut stale = Stale {
            id,
            settings: weld.settings.clone(),
            over: Vec::new(),
            inches: false,
            name: weld.name(),
            measured: None,
            as_rebuilt: false,
            shown_elsewhere: false,
        };
        assert!(built_meanwhile(&held, &stale, &world, 0), "a second build takes it");
        assert!(!built_meanwhile(&held, &stale, &Arc::new((*world).clone()), 0), "built on another world");
        stale.inches = true;
        assert!(!built_meanwhile(&held, &stale, &world, 0), "built in the other unit");
        stale.inches = false;
        stale.settings.size.insert("a".into(), 3.0);
        assert!(!built_meanwhile(&held, &stale, &world, 0), "another weld");
    }

    forget();
    let cancelled = Arc::new(solidcraft_doc::progress::Progress::default());
    cancelled.cancel();
    let _ = solidcraft_doc::progress::watch(cancelled, || s.with_weld_beads(world.clone()));
    assert!(!s.weld_beads.lock().unwrap().built.contains_key(&id) && !s.weld_beads_building());
    let _ = s.with_weld_beads(world.clone());
    assert!(has_bead(), "built when asked again");

    forget();
    {
        let mut held = s.weld_beads.lock().unwrap();
        (held.building, held.asked) = (true, Some(Arc::downgrade(&Arc::new(ModelState::default()))));
        held.newer.clear();
    }
    let weld = &s.doc.welds[0];
    let stale = Stale {
        id,
        settings: weld.settings.clone(),
        over: Vec::new(),
        inches: false,
        name: weld.name(),
        measured: None,
        as_rebuilt: false,
        shown_elsewhere: false,
    };
    assert!(start_building(&s.weld_beads, &Arc::new(LeftOut::of(&s, 0)), &world, &world, &[stale]));
    for _ in 0..12_000 {
        if !s.weld_beads_building() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!s.weld_beads_building() && !has_bead());
}

/// W74: a picture asked for while the window has the beads built waits for them and leaves the window
/// what it asks for; a command, which may run on the window's thread, takes the beads as they are drawn
/// then, here none.
#[test]
fn a_picture_waits_for_beads_being_built_and_a_command_does_not_w74() {
    use crate::product_scene::{ShownBeads, extract, extract_with};
    let (s, _, world) = stem_welded();
    let parts = world.bodies.len();
    let shown = extract(&s).unwrap().meshes.len();
    assert!(shown > parts, "the bead is in the scene");
    {
        let mut held = s.weld_beads.lock().unwrap();
        *held = Default::default();
        held.building = true;
    }
    assert_eq!(extract(&s).unwrap().meshes.len(), parts);
    let copy = s.scratch();
    let picture =
        solidcraft_kernel::kernel_thread("picture").spawn(move || extract_with(&copy, &ShownBeads::of(&copy, world)).unwrap().meshes.len()).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(s.weld_beads_building() && !picture.is_finished(), "it waits, and holds nothing");
    s.weld_beads.lock().unwrap().building = false;
    assert_eq!(picture.join().unwrap(), shown);
}

/// W120, W122: Done waits for no measuring of the beads an edited weld has already, nor of a preview
/// no longer asked for.
#[test]
fn done_waits_for_no_beads_measured_before_or_no_longer_asked_for() {
    let (s, id, world) = stem_welded();
    let settings = s.doc.welds[0].settings.clone();
    // a long chain's: the one bead, of more edges than one, as often as there may be edges
    let beads = {
        let mut held = s.weld_beads.lock().unwrap();
        let built = held.built.get_mut(&id).unwrap();
        let one = built.beads.clone().unwrap().remove(0);
        built.beads = Ok(vec![one.clone(); MANY_EDGES]);
        vec![one.body; MANY_EDGES]
    };
    s.keep_weld_preview(settings.clone(), &world, beads, Arc::from([]));
    assert!(!s.weld_preview_measuring() && s.weld_beads.lock().unwrap().measured.is_some());
    assert!(s.previewed_weld_beads(&settings, &world).is_some());
    s.weld_beads.lock().unwrap().measuring = Some(vec![0]);
    s.drop_weld_draft();
    assert!(!s.weld_preview_measuring() && s.previewed_weld_beads(&settings, &world).is_none());
}

/// A command that gives a spot another source id edits the weld; the panel, which sends none, does not.
#[test]
fn a_spot_s_new_source_id_is_an_edit() {
    let spot = |source: serde_json::Value| -> WeldSettings {
        serde_json::from_value(serde_json::json!({"weld_type":"spot","picks":{"point":[{"point":[1.0,2.0,3.0],"source":source}]}})).unwrap()
    };
    let saved = spot(serde_json::json!({"id":"S1"}));
    assert!(same_weld(&saved, &saved) && same_weld(&saved, &spot(serde_json::Value::Null)));
    assert!(!same_weld(&saved, &spot(serde_json::json!({"id":"S2"}))));
}

/// W30: past a gap of 1/16 in [2 mm] AWS D1.1:2025 7.21.1 grows a fillet's legs by it. A web 1.8 off its plate, z6 along
/// 40: in a design in mm as asked, 36 / 2 x 40 = 720 mm3, in inches legs of 7.8, 1216.8. A change of the design's unit
/// builds the weld again; nothing of the unit is saved with it.
#[test]
fn an_aws_weld_follows_the_design_s_unit_w30() {
    use serde_json::json;
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":100,"width":40,"height":8,"corner":[-50,-20,0],"operation":"new","body_name":"Base"})).unwrap();
    s.execute("solid.box", &json!({"length":8,"width":40,"height":32,"corner":[-4,-20,9.8],"operation":"new","body_name":"Web"})).unwrap();
    let state = s.model.state();
    let hit = |name: &str, from: [f64; 3], dir: [f64; 3]| state.body(name).unwrap().body.face_hits_by_ray(from, dir).unwrap()[0];
    let (side, top) = (hit("Web", [20.0, 0.0, 20.0], [-1.0, 0.0, 0.0]), hit("Base", [20.0, 0.0, 50.0], [0.0, 0.0, -1.0]));
    let weld = json!({"weld_type":"fillet","symbol_standard":"aws_a2_4_2020","face":"flat","size":{"z":6},"picks":{"line":[
        {"face":side.point,"body":"Web","index":side.face},
        {"face":top.point,"body":"Base","index":top.face}
    ]}});
    let id = s.execute("weld.create", &weld).unwrap()["id"].as_u64().unwrap();
    for (unit, want) in [("mm", 720.0), ("in", 1216.8), ("mm", 720.0)] {
        s.execute("document.units", &json!({"units": unit})).unwrap();
        let world = s.world_state().unwrap();
        let laid = s.weld_laid_on(id, &world).unwrap_or_else(|| panic!("{unit}: not built"));
        let volume: f64 = laid.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
        assert!((volume - want).abs() < 1e-3 * want, "{unit}: {volume}, not {want}");
        assert!(!s.doc.welds[0].settings.inches);
    }
}

/// W70: the gap and the angle asked on an AWS groove's symbol are read by what is told of the weld, so it is
/// built again with them; an ISO document's are not read, nor what else is set on the symbol.
#[test]
fn a_groove_asked_on_an_aws_symbol_is_read_w70() {
    let butt = |standard: &str, angle: Option<f64>| -> WeldSettings {
        let mut s: WeldSettings = serde_json::from_value(serde_json::json!({"weld_type":"butt","symbol_standard":standard})).unwrap();
        s.symbol_by_hand = angle.map(|a| serde_json::from_value(serde_json::json!({"arrow_side":{"angle_deg":a}})).unwrap());
        s
    };
    let (asked, plain) = (butt("aws_a2_4_2020", Some(60.0)), butt("aws_a2_4_2020", None));
    assert!(shape_of(&asked) != shape_of(&plain) && !same_weld(&plain, &asked) && same_weld(&asked, &asked));
    let (asked, plain) = (butt("iso2553_2019_a", Some(60.0)), butt("iso2553_2019_a", None));
    assert!(shape_of(&asked) == shape_of(&plain) && same_weld(&plain, &asked));
}

/// W70: two plates 10 thick stand 1 mm apart, an AWS butt weld in the gap. A gap of 6 set on its symbol alone is told once the
/// weld is edited so (D1.1:2025 Figure 7.3 (A) takes 4 to 8), and no more once it is taken off; the bead stays 1 x 10 x 90.
#[test]
fn a_gap_set_on_an_aws_symbol_is_told_after_the_edit_w70() {
    use serde_json::json;
    let mut s = Session::default();
    for (name, x) in [("PlateA", 0.0), ("PlateB", 60.0)] {
        let p = json!({"length":59.0,"width":90.0,"height":10.0,"corner":[x, 0.0, 0.0],"operation":"new","body_name":name});
        s.execute("solid.box", &p).unwrap();
    }
    let world = s.world_state().unwrap();
    let pick = |name: &str, at: [f64; 3]| {
        let index = world.body(name).unwrap().body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0;
        json!({"body":name,"index":index,"edge":at})
    };
    let picks = json!({"groove":[pick("PlateA", [59.0, 45.0, 10.0]), pick("PlateB", [60.0, 45.0, 10.0])]});
    let mut weld = json!({"weld_type":"butt","symbol_standard":"aws_a2_4_2020","groove":"square","face":"flat","size":{"h":1},"picks":picks});
    let mut laid = |s: &mut Session, symbol: serde_json::Value| {
        weld["symbol"] = symbol;
        let placed = s.execute("weld.create", &weld).unwrap();
        weld["replace"] = placed["id"].clone();
        s.with_weld_beads(s.world_state().unwrap());
        let held = s.weld_beads.lock().unwrap();
        let built = &held.built[&s.doc.welds[0].id];
        let volume = built.beads.as_ref().unwrap().iter().map(|b| b.body.volume_at(1e-9).unwrap()).sum::<f64>();
        assert!((volume - 900.0).abs() < 0.01, "{volume}");
        built.notices.iter().any(|n| matches!(n, WeldNotice::Inspected(_)))
    };
    assert!(!laid(&mut s, json!(null)));
    assert!(laid(&mut s, json!({"by_hand":{"arrow_side":{"gap_mm":6.0}}})));
    assert!(!laid(&mut s, json!(null)));
}

/// W70: a design in inches or feet takes a standard's inch values, one in mm or cm its metric ones.
#[test]
fn a_design_s_unit_picks_a_standard_s_own_values_w70() {
    let inches = |units: &str| in_inches(&Document { units: units.into(), ..Document::default() });
    assert_eq!(["in", "ft", "mm", "cm"].map(inches), [true, true, false, false]);
}

#[test]
fn builder_words_turn_to_the_design_unit() {
    let words = "Legs of 12.70 mm run past the edge: 2 stretches, 30.0 mm in all; 4 mm² and 5 mm/s stay";
    assert_eq!(in_unit(words, "mm", 1.0), words);
    assert_eq!(in_unit(words, "in", 25.4), "Legs of 0.500 in run past the edge: 2 stretches, 1.18 in in all; 4 mm² and 5 mm/s stay");
    assert_eq!(in_unit("size z 10 mm does not fit", "cm", 10.0), "size z 1.0 cm does not fit");
    // H74: both numbers of a range. 1 / 25.4 = 0.0394, 2 / 25.4 = 0.0787, 5 / 25.4 = 0.1969, 6 / 25.4 = 0.2362
    let range = "The parts stand 1.00 to 2.00 mm apart: both legs grow, from 5.00 to 6.00 mm.";
    assert_eq!(in_unit(range, "in", 25.4), "The parts stand 0.039 to 0.079 in apart: both legs grow, from 0.197 to 0.236 in.");
    assert_eq!(in_unit("z1 5.00 and z2 6.00 mm, 1.00 and 2.00 mm off", "in", 25.4), "z1 0.197 and z2 0.236 in, 0.039 and 0.079 in off");
    // (a count before a length is none, nor is a length that has its unit)
    assert_eq!(in_unit("spots 2 and 5.0 mm, 1.0 mm to 2.0 mm", "in", 25.4), "spots 2 and 0.20 in, 0.04 in to 0.08 in");
    // a place, each of its three numbers with its unit (W586: x and y stayed in mm beside z in inches)
    assert_eq!(in_unit("Look at x 60.5 mm, y -35.8 mm, z 0.0 mm.", "in", 25.4), "Look at x 2.38 in, y -1.41 in, z 0.00 in.");
}
