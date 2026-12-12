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
//!   them all; they stay out of the way while a sketch is edited.

use std::cell::RefCell;
use std::sync::Arc;

use cad_values::Vec3;
use egui::{FontId, Stroke, vec2};
use solidcraft_engine::doc::weld::WeldRecord;
use solidcraft_engine::doc::weld_symbol_place::{Resolved, spot_ties, weld_tie};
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
    /// A spot weld's spots, each where its own symbol stands (empty for another type).
    spots: Vec<Resolved>,
}

thread_local! {
    /// The welds as last worked out, keyed by the design and the model they were worked out on.
    static WORKED: RefCell<Option<(usize, usize, Arc<Vec<Shown>>)>> = const { RefCell::new(None) };
    /// Where each symbol was drawn last (screen): its id and the ink's box, for tests and scripts.
    static DRAWN: RefCell<Vec<(u64, egui::Rect)>> = const { RefCell::new(Vec::new()) };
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

/// The welds with a symbol, each where it stands with the model now.
pub(crate) fn worked(app: &SolveApp) -> Arc<Vec<Shown>> {
    let doc = &app.session.doc;
    let state = app.session.model.state();
    let key = (Arc::as_ptr(doc) as usize, Arc::as_ptr(&state) as usize);
    if let Some(hit) = WORKED.with(|c| c.borrow().as_ref().filter(|(d, s, _)| (*d, *s) == key).map(|(_, _, w)| w.clone())) {
        return hit;
    }
    let shown: Vec<Shown> = doc
        .welds
        .iter()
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
            let placement = record.symbol_place.unwrap_or_default();
            let place = weld_tie(&record.settings, &parts).ok().flatten().map(|tie| tie.resolve(&placement));
            let spots = spot_ties(&record.settings).iter().map(|tie| tie.resolve(&placement)).collect();
            let name = record.label.clone().unwrap_or_else(|| format!("W{}", record.number));
            Some(Shown { id: record.id, name, symbol, convention: convention(record), place, spots })
        })
        .collect();
    let shown = Arc::new(shown);
    WORKED.with(|c| *c.borrow_mut() = Some((key.0, key.1, shown.clone())));
    shown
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
    if app.session.doc.welds.is_empty() || crate::sketch_view::active_sketch(app).is_some() || !shown(app) {
        return;
    }
    let t = Tokens::get();
    let pixels_per_mm = PIXELS_PER_UNIT;
    let height = f64::from(t.font_body).clamp(1.0, 20.0);
    let style = weld::Style { height_mm: height, width_mm: (height / 10.0).clamp(0.01, height / 4.0) };
    let ink = t.text;
    // the weld the open panel edits shows the panel's symbol as it stands, not the saved one
    // (W3: Both redrew the panel's symbol, and this one only after Done)
    let live = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Weld(state)) => state
            .editing
            .zip(crate::weld_panel::symbol::record(&state.panel).ok())
            .map(|(id, symbol)| (id, symbol, crate::weld_panel::symbol::convention(&state.panel))),
        _ => None,
    };
    for w in worked(app).iter() {
        let (symbol, convention) = match &live {
            Some((id, symbol, convention)) if *id == w.id => (symbol, *convention),
            _ => (&w.symbol, w.convention),
        };
        // each spot its own symbol, unless the weld labels its row once (its spot sides counted)
        let grouped = [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().any(|s| s.kind.is_spot() && s.intermittent.is_some());
        let places: Vec<Resolved> = if w.spots.len() > 1 && !grouped { w.spots.clone() } else { w.place.into_iter().collect() };
        let measure = |text: &str, height: f64| f64::from(painter.layout_no_wrap(text.into(), FontId::proportional(height as f32), ink).size().x);
        let Ok(drawing) = symbol.draw(convention, style, format_number, measure) else { continue };
        let mut all = egui::Rect::NOTHING;
        for place in places {
            let Some(arrow) = proj.to_screen(Vec3::from(place.arrow)) else { continue };
            // The elbow where its saved place puts it, else up and to the right of the arrow.
            let elbow = match place.elbow {
                Some(e) => proj.to_screen(Vec3::from(e)),
                None => Some(arrow + vec2(ELBOW_OUT, -ELBOW_UP)),
            };
            let Some(elbow) = elbow else { continue };
            // The leader, with its arrowhead on the joint.
            painter.arrow(elbow, arrow - elbow, Stroke::new(1.2, ink));
            let ink_box = crate::weld_symbol_paint::paint(
                &drawing,
                |p| elbow + vec2(p[0] as f32, -p[1] as f32) * pixels_per_mm,
                pixels_per_mm,
                ink,
                1.0,
                painter,
            );
            let rect = ink_box.union(egui::Rect::from_two_pos(elbow, arrow));
            DRAWN.with(|d| d.borrow_mut().push((w.id, rect)));
            all = all.union(rect);
        }
        if all.is_positive() {
            crate::scenario::publish_target(&format!("weld_symbol:{}", w.id), all);
        }
    }
}

/// How many symbols weld `id` drew last (one per spot, or one).
#[cfg(test)]
pub(crate) fn drawn_count(id: u64) -> usize {
    DRAWN.with(|d| d.borrow().iter().filter(|(drawn, _)| *drawn == id).count())
}

/// A dimension's text as the weld panel writes it: trailing zeros left out.
fn format_number(value: f64) -> weld::Result<(String, f64)> {
    use solidcraft_engine::doc::display_units::{NumberFormat, format_number};
    let shown =
        format_number(value, 6, &NumberFormat { trailing_zeros: false, ..Default::default() }).map_err(|_| weld::Invalid("invalid dimension"))?;
    Ok((shown.text, shown.value))
}
