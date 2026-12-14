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
use solidcraft_engine::doc::weld_symbol_place::{Resolved, weld_tie};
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
    /// The weld's type (`ui.weld.type.<type>` names it).
    weld_type: String,
    /// Its weld is suppressed (W87): listed, not drawn.
    pub(crate) suppressed: bool,
}

thread_local! {
    /// The welds as last worked out, keyed by the design and the model they were worked out on.
    static WORKED: RefCell<Option<(usize, usize, Arc<Vec<Shown>>)>> = const { RefCell::new(None) };
    /// Where each symbol was drawn last (screen): its id and the ink's box, for tests and scripts.
    static DRAWN: RefCell<Vec<(u64, egui::Rect)>> = const { RefCell::new(Vec::new()) };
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
        // a symbol deleted from the model has no row and is not drawn (W87)
        .filter(|record| !record.symbol_deleted)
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
            let place = weld_tie(&record.settings, &parts).ok().flatten().map(|tie| tie.resolve(&record.symbol_place.unwrap_or_default()));
            let name = record.label.clone().unwrap_or_else(|| format!("W{}", record.number));
            Some(Shown {
                id: record.id,
                name,
                symbol,
                convention: convention(record),
                place,
                weld_type: record.settings.weld_type.clone(),
                suppressed: record.suppressed,
            })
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
        K::Stud => "⊗",
        K::Edge | K::Surfacing | K::BackingRun | K::BackingStrip => return None,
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
    for w in worked(app).iter() {
        // a suppressed weld's symbol, and one hidden from its row (W87), is not drawn
        if w.suppressed || app.session.folder_hidden(&hide_key(w.id)) {
            continue;
        }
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
