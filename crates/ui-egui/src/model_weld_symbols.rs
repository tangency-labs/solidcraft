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
//! - The Annotations folder's Weld Symbols kind (its menu, and the group's eye) shows or hides
//!   them all, and each weld's row has its own eye (W18, the design's
//!   `visibility.hidden_weld_symbols`); they stay out of the way while a sketch is edited.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use cad_values::Vec3;
use egui::{FontId, Stroke, vec2};
use solidcraft_engine::doc::weld::{WeldRecord, WeldSettings};
use solidcraft_engine::doc::weld_symbol_place::{Resolved, Tie, weld_tie};
use solidcraft_engine::doc::{Document, ModelState};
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

/// One weld as the view draws its symbol.
#[derive(Clone)]
pub(crate) struct Shown {
    pub(crate) id: u64,
    /// W<number>, or the weld's label.
    pub(crate) name: String,
    symbol: weld::Weld,
    convention: weld::Convention,
    /// Where it stands now; None: its joint is no longer found between its parts.
    place: Option<Resolved>,
}

thread_local! {
    /// The welds as last worked out, keyed by the design and the model they were worked out on
    /// (held weakly so that no other takes their place in memory).
    static WORKED: RefCell<Option<(Weak<Document>, Weak<ModelState>, Arc<Vec<Shown>>)>> = const { RefCell::new(None) };
    /// Each weld's tie as last found, by weld id, with what it was found from.
    static TIES: RefCell<BTreeMap<u64, Tied>> = const { RefCell::new(BTreeMap::new()) };
    /// How many times the kernel was asked for a tie, for tests.
    #[cfg(test)]
    static TIE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Where each symbol was drawn last (screen): its id and the ink's box, for tests and scripts.
    static DRAWN: RefCell<Vec<(u64, egui::Rect)>> = const { RefCell::new(Vec::new()) };
}

/// A weld's tie and what it was found from: its settings and its parts by name. The parts are held
/// so that their `solid_id`s (addresses) stay theirs.
struct Tied {
    settings: WeldSettings,
    parts: Vec<(String, Body)>,
    tie: Option<Tie>,
}

/// Where `record`'s joint is now between `parts`. Found again only when its settings or the parts
/// it reads changed: each look copies a whole part in the kernel. A failure of the kernel is not
/// kept: the next pass asks again.
fn tie_of(record: &WeldRecord, parts: &[(&str, &Body)]) -> Option<Tie> {
    let same = |t: &Tied| {
        t.settings == record.settings
            && t.parts.len() == parts.len()
            && t.parts.iter().zip(parts).all(|((name, body), (n, b))| name == n && body.solid_id() == b.solid_id())
    };
    if let Some(tie) = TIES.with(|c| c.borrow().get(&record.id).filter(|t| same(t)).map(|t| t.tie)) {
        return tie;
    }
    #[cfg(test)]
    TIE_CALLS.with(|c| c.set(c.get() + 1));
    let Ok(tie) = weld_tie(&record.settings, parts) else { return None };
    let parts = parts.iter().map(|(n, b)| ((*n).to_owned(), (*b).clone())).collect();
    TIES.with(|c| c.borrow_mut().insert(record.id, Tied { settings: record.settings.clone(), parts, tie }));
    tie
}

/// The convention a weld's settings name, with ISO 2553 A's identification line below for a weld on
/// the other side, as the weld panel draws it.
fn convention(record: &WeldRecord) -> weld::Convention {
    match record.settings.symbol_standard.as_str() {
        "iso2553_2019_b" => weld::Convention::Iso2553_2019B,
        "aws_a2_4_2020" => weld::Convention::AwsA2_4_2020,
        _ => weld::Convention::Iso2553_2019A {
            identification: if record.settings.side == "other" { weld::IdentificationLine::Below } else { weld::IdentificationLine::Above },
        },
    }
}

/// The welds with a symbol, each where it stands with the model now; a suppressed weld has none.
pub(crate) fn worked(app: &SolveApp) -> Arc<Vec<Shown>> {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    let key = (Arc::downgrade(doc), Arc::downgrade(&state));
    if let Some(hit) = WORKED.with(|c| c.borrow().as_ref().filter(|(d, s, _)| d.ptr_eq(&key.0) && s.ptr_eq(&key.1)).map(|(_, _, w)| w.clone())) {
        return hit;
    }
    let shown: Vec<Shown> = doc
        .welds
        .iter()
        // A suppressed weld calls for no bead, so it shows no symbol either (#24180 W36).
        .filter(|record| !doc.suppressed_welds.contains(&record.id))
        .filter_map(|record| {
            let symbol = record.symbol.clone().or_else(|| record.settings.symbol().ok())?;
            // The parts its picks name, as they are placed now.
            let parts: Vec<(&str, &solidcraft_engine::kernel::Body)> = record
                .settings
                .picks
                .values()
                .flatten()
                .filter_map(|pick| pick.body.as_deref())
                .filter_map(|name| state.body(name).map(|b| (name, &b.body)))
                .collect();
            let place = tie_of(record, &parts).map(|tie| tie.resolve(&record.symbol_place.unwrap_or_default()));
            let name = record.label.clone().unwrap_or_else(|| format!("W{}", record.number));
            Some(Shown { id: record.id, name, symbol, convention: convention(record), place })
        })
        .collect();
    // Only the welds still there with a symbol keep their tie.
    let live: BTreeSet<u64> = shown.iter().map(|w| w.id).collect();
    TIES.with(|c| c.borrow_mut().retain(|id, _| live.contains(id)));
    let shown = Arc::new(shown);
    WORKED.with(|c| *c.borrow_mut() = Some((key.0, key.1, shown.clone())));
    shown
}

#[cfg(test)]
impl Shown {
    /// Where it stands now.
    pub(crate) fn place(&self) -> Option<Resolved> {
        self.place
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

/// Where weld `id`'s symbol was drawn last (screen).
#[cfg(test)]
pub(crate) fn drawn_rect(id: u64) -> Option<egui::Rect> {
    DRAWN.with(|d| d.borrow().iter().find(|(drawn, _)| *drawn == id).map(|(_, rect)| *rect))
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
    let pixels_per_mm = PIXELS_PER_UNIT;
    let height = f64::from(t.font_body).clamp(1.0, 20.0);
    let style = weld::Style { height_mm: height, width_mm: (height / 10.0).clamp(0.01, height / 4.0) };
    let ink = t.text;
    // Whether a symbol draws is read live: hiding one changes only the drawing, not the welds.
    // The hidden ids go into a set once per frame, so the check stays flat for many hidden symbols.
    let hidden: std::collections::HashSet<u64> = app.session.visibility.hidden_weld_symbols.iter().copied().collect();
    for w in worked(app).iter().filter(|w| !hidden.contains(&w.id)) {
        let Some(place) = w.place else { continue };
        let Some(arrow) = proj.to_screen(Vec3::from(place.arrow)) else { continue };
        // The elbow where its saved place puts it, else up and to the right of the arrow.
        let elbow = match place.elbow {
            Some(e) => proj.to_screen(Vec3::from(e)),
            None => Some(arrow + vec2(ELBOW_OUT, -ELBOW_UP)),
        };
        let Some(elbow) = elbow else { continue };
        let measure = |text: &str, height: f64| f64::from(painter.layout_no_wrap(text.into(), FontId::proportional(height as f32), ink).size().x);
        let Ok(drawing) = w.symbol.draw(w.convention, style, format_number, measure) else { continue };
        // The leader, with its arrowhead on the joint.
        painter.arrow(elbow, arrow - elbow, Stroke::new(1.2, ink));
        let ink_box =
            crate::weld_symbol_paint::paint(&drawing, |p| elbow + vec2(p[0] as f32, -p[1] as f32) * pixels_per_mm, pixels_per_mm, ink, 1.0, painter);
        let rect = ink_box.union(egui::Rect::from_two_pos(elbow, arrow));
        DRAWN.with(|d| d.borrow_mut().push((w.id, rect)));
        crate::scenario::publish_target(&format!("weld_symbol:{}", w.id), rect);
    }
}

/// A dimension's text as the weld panel writes it: trailing zeros left out.
fn format_number(value: f64) -> weld::Result<(String, f64)> {
    use solidcraft_engine::doc::display_units::{NumberFormat, format_number};
    let shown =
        format_number(value, 6, &NumberFormat { trailing_zeros: false, ..Default::default() }).map_err(|_| weld::Invalid("invalid dimension"))?;
    Ok((shown.text, shown.value))
}
