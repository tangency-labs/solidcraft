//! Weld symbols on the model (RFC 0025 §4.6, S1W): each weld's symbol drawn in the model view at
//! its joint, from the weld's own record. Nothing here is saved: the symbol is the weld record's
//! (`WeldRecord.symbol`, else what its settings give), where it stands is
//! [`solidcraft_engine::doc::weld_symbol_place::weld_tie`] with the place the user chose
//! (`WeldRecord.symbol_place`, `weld.symbol.place`), and the drawing is the weld panel's own
//! (`symbol_drawing::Weld::draw`, painted by [`crate::weld_symbol_paint`]).
//!
//! - The arrow touches the joint (its middle, or where `along` puts it); the leader runs from the
//!   symbol's elbow, which sits where the saved offset puts it, else up and to the right of the
//!   arrow.
//! - The symbol faces the screen and keeps its size at any zoom, as notes and frames do.
//! - A click on a symbol selects its weld (as its Welds row does), a double-click opens it in the
//!   Weld panel (W17).
//! - Dragging a symbol moves its elbow (`weld.symbol.place {offset}`), on the plane of the joint's
//!   frame that faces the screen most, so the place saved stays in the joint's frame and the symbol
//!   moves and turns with the parts; one undo step for the whole drag (#28067).
//! - Dragging the leader's arrowhead slides it along the joint (`weld.symbol.place {along}`), its
//!   ends the run's ends (#28080).
//! - The Annotations folder's Weld Symbols kind (its menu, and the group's eye) shows or hides
//!   them all, and each weld's row has its own eye (W18, the design's
//!   `visibility.hidden_weld_symbols`); they stay out of the way while a sketch is edited.
//! - A fillet's, butt's, edge's or tack's symbol goes with its parts where components place
//!   them. One found between two faces goes with a drag or a previewed motion too; where the two
//!   parts move differently there, with the arrow-side part (the one the joint's first pick
//!   names). One at a picked point (picked another way) is found again once the drag is over.
//!   Spot, plug, stud, surfacing and seam symbols stay at their saved points.

use cad_geom::det::DetMath;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use cad_values::Vec3;
use egui::{FontFamily, FontId, Pos2, Shape, Stroke, vec2};
use solidcraft_engine::doc::weld::{WeldRecord, WeldSettings};
use solidcraft_engine::doc::weld_build::groove_other_plate;
use solidcraft_engine::doc::weld_follow::follow_picks;
use solidcraft_engine::doc::weld_joints::joint_group;
use solidcraft_engine::doc::weld_path::float_tie;
use solidcraft_engine::doc::weld_symbol_place::{Font, Look, Resolved, Tie, spot_ties, weld_tie};
use solidcraft_engine::doc::{Document, IDENTITY, Mat, ModelBody, ModelState, apply_point, apply_vector};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::Body;
use solidcraft_feature_weld::symbol_drawing as weld;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::{Proj, joint_motions};

/// The type filter's kind for weld symbols, beside dimensions, frames, datums and notes.
pub(crate) const WELDS: &str = "welds";

/// The symbol is laid out in screen points, as the weld panel's is: its lettering is the body font,
/// one paper unit a point, so the text is shaped at the size it is shown.
const PIXELS_PER_UNIT: f32 = 1.0;

/// Where the elbow sits from the arrow by default, screen points: right, then up.
const ELBOW_OUT: f32 = 36.0;
const ELBOW_UP: f32 = 28.0;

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
    symbol: weld::Weld,
    convention: weld::Convention,
    /// Where it stands now; None: its joint is no longer found between its parts.
    place: Option<Stand>,
    /// The weld's type (`ui.weld.type.<type>` names it).
    weld_type: String,
    /// Its weld is suppressed (W87): listed, not drawn.
    pub(crate) suppressed: bool,
    /// A spot weld's spots, each where its own symbol stands (empty for another type).
    spots: Vec<Stand>,
    /// The offset saved on the weld, in its joint's frame; None: the default place.
    offset: Option<[f64; 3]>,
    /// Its own look (W79); what it leaves unset comes from the design's.
    look: Look,
    /// The arrow-side part's place among the world's bodies, whose motion on the graphics card
    /// the symbol is drawn with ([`joint_motions::moved_by`]); None: it is drawn where it is.
    carrier: Option<usize>,
}

/// One place a symbol stands: its arrow and elbow, and the joint they are tied to.
#[derive(Clone, Copy)]
struct Stand {
    at: Resolved,
    tie: Tie,
}

impl Stand {
    /// This place moved by `m`, a rigid motion.
    fn moved(self, m: &Mat) -> Stand {
        let at = Resolved {
            arrow: point_moved(m, self.at.arrow),
            elbow: self.at.elbow.map(|e| point_moved(m, e)),
            side: direction_moved(m, self.at.side),
            prepared: self.at.prepared.map(|d| direction_moved(m, d)),
        };
        Stand { at, tie: tie_moved(&self.tie, m) }
    }
}

fn point_moved(m: &Mat, p: [f64; 3]) -> [f64; 3] {
    let q = apply_point(m, Vec3::from(p));
    [q.x, q.y, q.z]
}

fn direction_moved(m: &Mat, d: [f64; 3]) -> [f64; 3] {
    let q = apply_vector(m, Vec3::from(d));
    [q.x, q.y, q.z]
}

fn tie_moved(tie: &Tie, m: &Mat) -> Tie {
    Tie { run: tie.run.map(|p| point_moved(m, p)), side: direction_moved(m, tie.side), prepared: tie.prepared.map(|d| direction_moved(m, d)) }
}

/// Whether `tie` is a joint found along a run, not a saved point.
fn has_run(tie: &Tie) -> bool {
    tie.run[0] != tie.run[1]
}

/// The arrow-side part of a weld made along a joint: the one the joint's first pick names. Its
/// symbol goes with this part where the weld's parts move differently.
fn arrow_part(settings: &WeldSettings) -> Option<&str> {
    let (group, _) = joint_group(&settings.weld_type)?;
    settings.picks.get(group)?.first()?.body.as_deref()
}

/// The welds as worked out, with the design, the model and the placed world they were worked out
/// on (held weakly so that no other takes their place in memory).
type Worked = (Weak<Document>, Weak<ModelState>, Weak<ModelState>, Arc<Vec<Shown>>);

thread_local! {
    /// The welds as last worked out.
    static WORKED: RefCell<Option<Worked>> = const { RefCell::new(None) };
    /// Each weld's tie as last found, by weld id, with what it was found from.
    static TIES: RefCell<BTreeMap<u64, Tied>> = const { RefCell::new(BTreeMap::new()) };
    /// How many times the kernel was asked for a tie, for tests.
    #[cfg(test)]
    static TIE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Where each symbol was drawn last (screen), what a press picks.
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
}

/// One symbol as it was drawn last (screen).
#[derive(Clone, Copy)]
struct Drawn {
    id: u64,
    /// The symbol's own ink, what a press picks.
    ink: egui::Rect,
    elbow: Pos2,
    /// Where the leader's arrowhead touches the joint.
    arrow: Pos2,
    stand: Stand,
    offset: Option<[f64; 3]>,
    /// Whether it was drawn with its glow (read only by the tests, through `drawn_glow`).
    #[cfg_attr(not(test), allow(dead_code))]
    glow: bool,
}

/// A weld's tie and what it was found from: its settings and its parts. The parts are held so
/// that their `solid_id`s (addresses) stay theirs.
struct Tied {
    settings: WeldSettings,
    parts: Vec<ModelBody>,
    /// Which of `parts` the tie's place depends on: all of them, or for a groove picked with one
    /// click the picked plate and the one found across from it.
    used: Vec<usize>,
    tie: Option<Tie>,
}

impl Tied {
    /// The tie between `parts` as this one tells it, without asking the kernel; None: ask. It is
    /// kept while every part is the same solid and those it depends on are where they were. While
    /// a drag is shown (`dragged`) it goes with the arrow-side part, a saved point waiting for the
    /// drop. Otherwise a joint goes with parts that all moved alike, a butt's only where they slid
    /// without turning and both its plates were picked; else, and for a saved point, it is found
    /// again, as reopening the design finds it.
    fn now(&self, settings: &WeldSettings, parts: &[&ModelBody], dragged: bool) -> Option<Option<Tie>> {
        if self.settings != *settings || self.parts.len() != parts.len() {
            return None;
        }
        // how each part moved since, none where one is no longer the same solid
        let moves = self.parts.iter().zip(parts).map(|(was, now)| {
            if was.name == now.name && was.body.solid_id() == now.body.solid_id() { Some(IDENTITY) } else { now.display_moved_from(was) }
        });
        let moves: Vec<Mat> = moves.collect::<Option<_>>()?;
        if self.used.iter().all(|&i| moves.get(i) == Some(&IDENTITY)) {
            return Some(self.tie);
        }
        if self.tie.is_some_and(|tie| !has_run(&tie)) {
            return dragged.then_some(self.tie);
        }
        let lead = arrow_part(settings).and_then(|name| parts.iter().position(|b| b.name == name)).and_then(|i| moves.get(i))?;
        let alike = |m: &Mat| m.iter().flatten().zip(lead.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-6);
        // a butt's tie can be read off the design's axes (a square gap's arrow side is its upper
        // one), which a slide leaves as they were; and a one-click groove's other plate is looked
        // for from a pick that may now be elsewhere on its face. `lead` is the whole move since the
        // tie was found, so small turns add up; its first three columns are the turn.
        let slid = lead.iter().take(3).zip(&IDENTITY).all(|(a, b)| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-6));
        let kept_way = settings.weld_type != "butt" || (slid && !one_click_groove(settings));
        let carried = dragged || (kept_way && self.used.iter().all(|&i| moves.get(i).is_some_and(alike)));
        carried.then(|| self.tie.map(|tie| tie_moved(&tie, lead)))
    }
}

/// Whether `settings` are a butt weld picked with one click, on one plate's face.
fn one_click_groove(settings: &WeldSettings) -> bool {
    settings.weld_type == "butt" && matches!(settings.picks.get("groove").map(Vec::as_slice), Some([a]) if a.face.is_some())
}

/// Where `record`'s joint is now between `parts`. Found again only when [`Tied::now`] cannot tell:
/// each look copies a whole part in the kernel. A failure of the kernel is not kept: the next pass
/// asks again.
fn tie_of(record: &WeldRecord, parts: &[&ModelBody], dragged: bool) -> Option<Tie> {
    if let Some(tie) = TIES.with(|c| c.borrow().get(&record.id).and_then(|t| t.now(&record.settings, parts, dragged))) {
        return tie;
    }
    #[cfg(test)]
    TIE_CALLS.with(|c| c.set(c.get() + 1));
    // The saved points stay where the picks were made: they are moved onto the faces and edges
    // their names find on the parts now, as the bead build does; where one is lost they are read
    // as saved. A seam reads unplaced parts and its saved points.
    let followed = (record.settings.weld_type != "seam").then(|| follow_picks(&record.settings, parts).ok()).flatten();
    let settings = followed.as_ref().unwrap_or(&record.settings);
    let named: Vec<(&str, &Body)> = parts.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let Ok(tie) = weld_tie(settings, &named) else { return None };
    let found = if one_click_groove(settings) { groove_other_plate(settings, &named).ok().flatten() } else { None };
    // shortcut: a third plate moved nearer a one-click groove's picked plate than the one found is
    // not noticed until the design is edited or reopened, though its bead goes to it at once; look
    // again when any part moves if plates are slid into a groove's gap
    let used: Vec<usize> = match found {
        Some((other, _)) => {
            let picked = arrow_part(settings).and_then(|name| parts.iter().position(|b| b.name == name));
            picked.into_iter().chain([other]).collect()
        }
        None => (0..parts.len()).collect(),
    };
    let parts = parts.iter().map(|b| (*b).clone()).collect();
    TIES.with(|c| c.borrow_mut().insert(record.id, Tied { settings: record.settings.clone(), parts, used, tie }));
    tie
}

/// The convention a weld's settings name, as the weld panel draws it: ISO 2553:2019 4.7.1 A's
/// dashed identification line below the continuous line whichever side is welded, the side
/// shown by the line the symbol sits on (Table 5, note 1).
pub(crate) fn convention(record: &WeldRecord) -> weld::Convention {
    match record.settings.symbol_standard.as_str() {
        "iso2553_2019_b" => weld::Convention::Iso2553_2019B,
        "aws_a2_4_2020" => weld::Convention::AwsA2_4_2020,
        _ => weld::Convention::Iso2553_2019A { identification: weld::IdentificationLine::Below },
    }
}

/// The welds with a symbol for a list of them, which reads no place: as last worked out for this
/// design and model, wherever the parts stood. The Browser is drawn before the view follows a
/// drag's frame, so asking where they stand now would place every body for it.
pub(crate) fn listed(app: &SolveApp) -> Arc<Vec<Shown>> {
    let doc = Arc::downgrade(&app.session.doc);
    let state = Arc::downgrade(&app.session.model.state());
    let last = WORKED.with(|c| c.borrow().as_ref().filter(|(d, s, _, _)| d.ptr_eq(&doc) && s.ptr_eq(&state)).map(|(_, _, _, w)| w.clone()));
    last.unwrap_or_else(|| worked(app))
}

/// The welds with a symbol, each where it stands on the parts as they are placed now. While a drag
/// or a previewed motion is drawn by moving its bodies on the graphics card, that is where they
/// stood when it began: [`draw`] moves the symbols with them.
pub(crate) fn worked(app: &SolveApp) -> Arc<Vec<Shown>> {
    let doc = &app.session.doc;
    if doc.welds.is_empty() {
        // no world is asked for, which would place a drag's frame for nothing
        forget_ties();
        return Arc::default();
    }
    let state = app.session.model.state();
    // as the view draws it (`open_meshing::shown_world`): a study previewing configuration or
    // parameter keys has a world of its own
    let world = joint_motions::world(app)
        .or_else(|| crate::dialogs_motion::preview_world(app))
        .unwrap_or_else(|| crate::open_meshing::session_world(&app.session));
    let key = (Arc::downgrade(doc), Arc::downgrade(&state), Arc::downgrade(&world));
    let last = WORKED
        .with(|c| c.borrow().as_ref().filter(|(d, s, p, _)| d.ptr_eq(&key.0) && s.ptr_eq(&key.1) && p.ptr_eq(&key.2)).map(|(_, _, _, w)| w.clone()));
    if let Some(hit) = last {
        return hit;
    }
    let dragged = !app.session.drag_moves().is_empty();
    // A seam's symbol reads only the design and the unplaced model, so it is kept while they are:
    // a drag that places the world anew each frame does not ask the kernel again whether it is a
    // stake.
    let same_model = WORKED.with(|c| c.borrow().as_ref().filter(|(d, s, _, _)| d.ptr_eq(&key.0) && s.ptr_eq(&key.1)).map(|(_, _, _, w)| w.clone()));
    let shown: Vec<Shown> = doc
        .welds
        .iter()
        // a symbol deleted from the model has no row and is not drawn (W87)
        .filter(|record| !record.symbol_deleted)
        .filter_map(|record| {
            let seam = record.settings.weld_type == "seam" && record.settings.path.is_none();
            if seam && let Some(kept) = same_model.iter().flat_map(|w| w.iter()).find(|w| w.id == record.id) {
                return Some(kept.clone());
            }
            let symbol = record.symbol.clone().or_else(|| record.settings.symbol().ok())?;
            // The parts as they are placed now, every one as the bead build takes them. A seam is
            // read from the points saved with its picks, which do not move with a component: it
            // reads the parts unplaced.
            let source: &ModelState = if seam { &state } else { &world };
            let parts: Vec<(&str, &Body)> = source.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
            // a seam on a skin over a web is a stake weld: its own symbol, sized at the faying
            // surface as the parts stand now
            let symbol = if solidcraft_engine::doc::weld_build::seam_is_stake(&record.settings, &parts) {
                symbol.as_stake(solidcraft_engine::doc::weld_build::stake_size(&record.settings, &parts))
            } else {
                symbol
            };
            let placement = record.symbol_place.unwrap_or_default();
            let stand = |tie: Tie| Stand { at: tie.resolve(&placement), tie };
            // The tie is found from the parts its picks name, so a change to any other leaves it;
            // a groove picked on one plate that names fewer than two finds the plate beside it
            // among every part. A sketch path's weld, and one of a type not made along a joint,
            // is placed from its settings alone (a seam apart).
            let named: BTreeSet<&str> = record.settings.picks.values().flatten().filter_map(|pick| pick.body.as_deref()).collect();
            let settings_alone =
                record.settings.path.is_some() || (record.settings.weld_type != "seam" && joint_group(&record.settings.weld_type).is_none());
            let every = named.len() < 2 && one_click_groove(&record.settings);
            let read: Vec<&ModelBody> = source.bodies.iter().filter(|b| !settings_alone && (every || named.contains(b.name.as_str()))).collect();
            // a floating weld (T79) is drawn on its sketch path, where the world has the sketch
            let place = tie_of(record, &read, dragged).or_else(|| float_tie(&record.settings, &world)).map(stand);
            let carrier = arrow_part(&record.settings).and_then(|name| world.bodies.iter().position(|b| b.name == name));
            let spots = spot_ties(&record.settings).into_iter().map(stand).collect();
            let name = record.label.clone().unwrap_or_else(|| format!("W{}", record.number));
            let look = record.settings.symbol_look.clone().unwrap_or_default();
            Some(Shown {
                id: record.id,
                name,
                symbol,
                convention: convention(record),
                place,
                weld_type: record.settings.weld_type.clone(),
                suppressed: record.suppressed,
                spots,
                offset: placement.offset,
                look,
                carrier,
            })
        })
        .collect();
    // Only the welds still there with a symbol keep their tie.
    let live: BTreeSet<u64> = shown.iter().map(|w| w.id).collect();
    TIES.with(|c| c.borrow_mut().retain(|id, _| live.contains(id)));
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

/// The ids of the welds whose tie is kept.
#[cfg(test)]
pub(crate) fn kept_ties() -> Vec<u64> {
    TIES.with(|c| c.borrow().keys().copied().collect())
}

/// Forgets every tie and lets go of the parts it was found from: the next pass finds them all again.
pub(crate) fn forget_ties() {
    TIES.with(|c| c.borrow_mut().clear());
}

/// Whether the view draws weld symbols: the root's Annotations folder and its Weld Symbols kind are
/// shown.
pub(crate) fn shown(app: &SolveApp) -> bool {
    use crate::model_annotations::{folder_key, kind_key};
    !app.session.folder_hidden(&folder_key(0)) && !app.session.folder_hidden(&kind_key(0, WELDS))
}

/// The key `browser.visibility` hides weld `id`'s symbol alone by (W18, W87), inside the Weld
/// Symbols kind's.
pub(crate) fn hide_key(id: u64) -> String {
    format!("{}/{id}", crate::model_annotations::kind_key(0, WELDS))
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
        K::Edge | K::Surfacing | K::BackingRun | K::BackingStrip | K::FlareVButt | K::FlareBevelButt => return None,
    })
}

/// What weld symbol `w`'s row says after its weld's name (W87): each side's size, its shape's sign
/// and its length (count×length (pitch)) as the symbol writes them, then the tail: "a3 ⊿ 5×10 (30)
/// 135". A sign the font cannot draw (`draws`) is written as the weld type's name.
pub(crate) fn caption(w: &Shown, draws: impl Fn(&str) -> bool) -> String {
    // the texts the symbol places, at a size only their order is read from
    let style = weld::Style { height_mm: 3.5, width_mm: 0.35 };
    let Ok(drawing) = w.symbol.draw(w.convention, style, format_number, |text, h| text.chars().count() as f64 * h * 0.6) else {
        return w.name.clone();
    };
    let texts = |role: weld::TextRole| drawing.text.iter().filter(move |t| t.role == role).map(|t| t.text.as_str());
    let mut parts: Vec<String> = vec![w.name.clone()];
    for (side, shape) in [(weld::Side::Arrow, &w.symbol.arrow_side), (weld::Side::Other, &w.symbol.other_side)] {
        let Some(shape) = shape else { continue };
        let mut words: Vec<String> = texts(weld::TextRole::Size(side)).map(str::to_owned).collect();
        words.push(match sign(shape.kind).filter(|s| draws(s)) {
            Some(s) => s.to_owned(),
            None => crate::i18n::tr_dyn(&format!("ui.weld.type.{}", w.weld_type)),
        });
        words.extend(texts(weld::TextRole::Length(side)).map(str::to_owned));
        parts.push(words.join(" "));
    }
    parts.extend(texts(weld::TextRole::Tail).map(str::to_owned));
    parts.join(" ")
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

/// Whether weld `id`'s symbol was drawn last with its glow.
#[cfg(test)]
pub(crate) fn drawn_glow(id: u64) -> bool {
    DRAWN.with(|d| d.borrow().iter().any(|drawn| drawn.id == id && drawn.glow))
}

/// The symbol drawn last under `at` (screen), the top one where symbols overlap.
fn symbol_at(at: Pos2) -> Option<Drawn> {
    DRAWN.with(|d| d.borrow().iter().rev().find(|drawn| drawn.ink.expand(3.0).contains(at)).copied())
}

/// The symbol whose leader's arrowhead was drawn last under `at` (screen), within a few points.
fn arrow_at(at: Pos2) -> Option<Drawn> {
    DRAWN.with(|d| d.borrow().iter().rev().find(|drawn| egui::Rect::from_center_size(drawn.arrow, vec2(12.0, 12.0)).contains(at)).copied())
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
        let name = app.session.doc.welds.iter().find(|w| w.id == id).map(|w| w.name()).unwrap_or_default();
        app.set_status(format!("{name} selected: drag its symbol to move it, its arrowhead to slide it, double-click to edit it"), false);
    }
    true
}

/// How much the joint's axis `axis` (unit, model) faces the screen: 0 edge-on, 1 face-on.
fn facing(proj: &Proj, axis: [f64; 3]) -> f64 {
    solidcraft_kernel::direction_cosine(proj.cam.back().into(), axis).map_or(0.0, f64::abs)
}

/// What a press on a weld symbol's arrowhead at `at` slides: the weld, the plane through the run's
/// start spanned by the run (its x) and whichever of the joint's other two axes faces the screen
/// more, where the arrow is now in it, and the run's length. None off an arrowhead, and for a weld
/// at a point, whose arrow has nowhere to slide.
pub(crate) fn arrow_drag(proj: &Proj, at: Pos2) -> Option<(u64, cad_values::Plane, cad_values::Vec2, f64)> {
    let drawn = arrow_at(at)?;
    let run = drawn.stand.tie.run;
    let length = solidcraft_feature_weld::symbol_place::length([0, 1, 2].map(|i| run[1][i] - run[0][i]));
    if length.is_nan() || length <= 1e-9 {
        return None;
    }
    let frame = drawn.stand.tie.frame();
    let y = if facing(proj, frame[2]) >= facing(proj, frame[1]) { 1 } else { 2 };
    let plane = cad_values::Plane { origin: Vec3::from(run[0]), x: Vec3::from(frame[0]), y: Vec3::from(frame[y]) };
    Some((drawn.id, plane, plane.to_local(Vec3::from(drawn.stand.at.arrow)), length))
}

/// What a press on a weld symbol at `at` (or on the arrowhead of one that cannot slide) moves: the
/// weld, the plane through its elbow spanned by
/// the two axes of the joint's frame that face the screen most, those axes' indices (the plane's
/// x, its y, then the one across it), where the elbow is now in the plane, and its offset along the
/// third axis, which the drag keeps.
pub(crate) fn symbol_drag(proj: &Proj, at: Pos2) -> Option<(u64, cad_values::Plane, [usize; 3], cad_values::Vec2, f64)> {
    // an arrowhead with nowhere to slide (a weld at a point) moves its symbol: the press must
    // never fall through to the part under it, which would move the plate (14 Dec)
    let drawn = symbol_at(at).or_else(|| arrow_at(at))?;
    let frame = drawn.stand.tie.frame();
    let axis = |i: usize| Vec3::from(frame[i]);
    let across = (0..3).max_by(|&a, &b| facing(proj, frame[a]).total_cmp(&facing(proj, frame[b])))?;
    let axes = match across {
        0 => [1, 2, 0],
        1 => [0, 2, 1],
        _ => [0, 1, 2],
    };
    let offset = drawn.offset.unwrap_or_default();
    let plane = cad_values::Plane { origin: Vec3::from(drawn.stand.at.arrow) + axis(across) * offset[across], x: axis(axes[0]), y: axis(axes[1]) };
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

/// Each weld's symbol at its joint: the leader from the elbow to the arrow on the joint, and the
/// weld panel's drawing of the symbol from the elbow along the screen's x.
pub(crate) fn draw(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    DRAWN.with(|d| d.borrow_mut().clear());
    if app.session.doc.welds.is_empty() {
        // `worked` may not run for a design with no weld: the parts held for the last ones go here.
        forget_ties();
        return;
    }
    if crate::sketch_view::active_sketch(app).is_some() || !shown(app) {
        return;
    }
    let t = Tokens::get();
    // the symbol is laid out at the body font's height and scaled to its look's font size
    let base = f64::from(t.font_body).clamp(1.0, 20.0);
    let design = app.session.doc.weld_symbol_look.clone().unwrap_or_default();
    // the weld the open panel edits shows the panel's symbol as it stands, not the saved one
    // (W3: Both redrew the panel's symbol, and this one only after Done)
    let live = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Weld(state)) => state.editing.zip(crate::weld_panel::symbol::record(&state.panel).ok()).map(|(id, symbol)| {
            // a colour still being typed shows the saved one
            let look = crate::weld_panel::symbol::look(&state.panel).unwrap_or_else(|_| state.panel.symbol_look.clone());
            (id, symbol, crate::weld_panel::symbol::convention(&state.panel), look)
        }),
        _ => None,
    };
    // hidden from its row's eye (W18): the ids into a set once per frame, so the check stays flat
    let hidden: std::collections::HashSet<u64> = app.session.visibility.hidden_weld_symbols.iter().copied().collect();
    for w in worked(app).iter() {
        // a suppressed weld's symbol, and one hidden from its row (W18) or the tree (W87), is not drawn
        if w.suppressed || hidden.contains(&w.id) || app.session.folder_hidden(&hide_key(w.id)) {
            continue;
        }
        let (symbol, convention, look) = match &live {
            Some((id, symbol, convention, look)) if *id == w.id => (symbol, *convention, look.clone().or(design.clone())),
            _ => (&w.symbol, w.convention, w.look.clone().or(design.clone())),
        };
        // W79: the font size scales the whole symbol; one line width for the arrow line, the
        // reference line and the symbol (ISO 2553:2019 4.1), else a tenth of the lettering height
        // (ISO 3098-2 lettering B), within what the drawing takes (a quarter of it)
        let scale = look.font_size.map_or(1.0, |h| h / base);
        let width = look.line_width.map_or(base / 10.0, |d| d / scale).clamp(0.01, base / 4.0);
        let style = weld::Style { height_mm: base, width_mm: width };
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
        let places: Vec<Stand> = if w.spots.len() > 1 && !grouped { w.spots.clone() } else { w.place.into_iter().collect() };
        let measure =
            |text: &str, height: f64| f64::from(painter.layout_no_wrap(text.into(), FontId::new(height as f32, family.clone()), ink).size().x);
        let Ok(drawing) = symbol.draw(convention, style, format_number, measure) else { continue };
        let glow = lit(app, w.id);
        let mut all = egui::Rect::NOTHING;
        // the move the graphics card draws its arrow-side part by, during a drag or a preview
        let motion = w.carrier.and_then(|i| joint_motions::moved_by(app, i));
        for stand in places {
            // moved here, so the press that picks it and the drag that follows read where it is
            let stand = match &motion {
                Some(m) if has_run(&stand.tie) => stand.moved(m),
                _ => stand,
            };
            let place = stand.at;
            let Some(arrow) = proj.to_screen(Vec3::from(place.arrow)) else { continue };
            // The elbow where its saved place puts it, else up and to the right of the arrow.
            let elbow = match place.elbow {
                Some(e) => proj.to_screen(Vec3::from(e)),
                None => Some(arrow + vec2(ELBOW_OUT, -ELBOW_UP) * scale as f32),
            };
            let Some(elbow) = elbow else { continue };
            let head = base as f32 * pixels_per_mm;
            let to_screen = |p: [f64; 2]| elbow + vec2(p[0] as f32, -p[1] as f32) * pixels_per_mm;
            // selected, dragged or open in the panel: a faint selection-blue glow along the leader
            // and the symbol's own lines, under the ink (no box behind it, 14 Dec)
            if glow {
                let blue = t.sel_edge.gamma_multiply(GLOW_OPACITY);
                let line = (width * GLOW_WIDTH) as f32 * pixels_per_mm;
                leader(painter, elbow, arrow, head + line, Stroke::new(line, blue));
                let wider = line - width as f32 * pixels_per_mm;
                crate::weld_symbol_paint::paint_glow(&drawing, to_screen, pixels_per_mm, blue, wider, &family, painter);
            }
            // ISO 2553:2019 4.6.3: the arrow line need not be broken where the prepared member is
            // obvious, as the bevel is on the model; a straight one reads better there (14 Dec)
            leader(painter, elbow, arrow, head, Stroke::new(width as f32 * pixels_per_mm, ink));
            let ink_box = crate::weld_symbol_paint::paint_in(&drawing, to_screen, pixels_per_mm, ink, 1.0, &family, painter);
            DRAWN.with(|d| d.borrow_mut().push(Drawn { id: w.id, ink: ink_box, elbow, arrow, stand, offset: w.offset, glow }));
            all = all.union(ink_box);
        }
        // its handle is the symbol itself, what a press picks
        if all.is_positive() {
            crate::scenario::publish_target(&format!("weld_symbol:{}", w.id), all);
        }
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

/// The arrow line from the elbow to the joint, completed with a closed filled arrowhead
/// (ISO 2553:2019 4.6.1): 30° included angle, as long as the lettering is high (ISO 129-1:2018
/// Annex A, Figure A.1 a). A line shorter than its head is drawn as the line alone.
fn leader(painter: &egui::Painter, elbow: Pos2, arrow: Pos2, head: f32, stroke: Stroke) {
    let along = arrow - elbow;
    let length = along.length();
    if !length.is_finite() || length <= head || head <= 0.0 {
        painter.line_segment([elbow, arrow], stroke);
        return;
    }
    let direction = along / length;
    let back = arrow - direction * head;
    let half = direction.rot90() * head * 15f32.to_radians().det_tan();
    painter.line_segment([elbow, back], stroke);
    painter.add(Shape::convex_polygon(vec![arrow, back + half, back - half], stroke.color, Stroke::NONE));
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
