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
use egui::{Color32, FontFamily, FontId, Pos2, Shape, Stroke, vec2};
use solidcraft_engine::doc::weld::WeldRecord;
use solidcraft_engine::doc::weld_symbol_place::{Font, Look, Resolved, spot_ties, weld_tie};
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
    /// Its own look (W79); what it leaves unset comes from the design's.
    look: Look,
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
            // The parts as they are placed now, every one as the bead build takes them: a groove
            // picked on one plate finds the plate beside it among them (its broken arrow line).
            let parts: Vec<(&str, &solidcraft_engine::kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
            let placement = record.symbol_place.unwrap_or_default();
            let place = weld_tie(&record.settings, &parts).ok().flatten().map(|tie| tie.resolve(&placement));
            let spots = spot_ties(&record.settings).iter().map(|tie| tie.resolve(&placement)).collect();
            let name = record.label.clone().unwrap_or_else(|| format!("W{}", record.number));
            let look = record.settings.symbol_look.unwrap_or_default();
            Some(Shown { id: record.id, name, symbol, convention: convention(record), place, spots, look })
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
    // the symbol is laid out at the body font's height and scaled to its look's font size
    let base = f64::from(t.font_body).clamp(1.0, 20.0);
    let design = app.session.doc.weld_symbol_look.unwrap_or_default();
    // the weld the open panel edits shows the panel's symbol as it stands, not the saved one
    // (W3: Both redrew the panel's symbol, and this one only after Done)
    let live = match app.dialog.as_ref().map(|d| &d.kind) {
        Some(crate::dialogs::Kind::Weld(state)) => state.editing.zip(crate::weld_panel::symbol::record(&state.panel).ok()).map(|(id, symbol)| {
            // a colour still being typed shows the saved one
            let look = crate::weld_panel::symbol::look(&state.panel).unwrap_or(state.panel.symbol_look);
            (id, symbol, crate::weld_panel::symbol::convention(&state.panel), look)
        }),
        _ => None,
    };
    for w in worked(app).iter() {
        let (symbol, convention, look) = match &live {
            Some((id, symbol, convention, look)) if *id == w.id => (symbol, *convention, look.or(design)),
            _ => (&w.symbol, w.convention, w.look.or(design)),
        };
        // W79: the font size scales the whole symbol; one line width for the arrow line, the
        // reference line and the symbol (ISO 2553:2019 4.1), else a tenth of the lettering height
        // (ISO 3098-2 lettering B), within what the drawing takes (a quarter of it)
        let scale = look.font_size.map_or(1.0, |h| h / base);
        let width = look.line_width.map_or(base / 10.0, |d| d / scale).clamp(0.01, base / 4.0);
        let style = weld::Style { height_mm: base, width_mm: width };
        let pixels_per_mm = PIXELS_PER_UNIT * scale as f32;
        let ink = look.colour.map_or(t.text, |[r, g, b]| Color32::from_rgb(r, g, b));
        let family = if look.font == Some(Font::Monospace) { FontFamily::Monospace } else { FontFamily::Proportional };
        // each spot its own symbol, unless the weld labels its row once (its spot sides counted)
        let grouped = [&symbol.arrow_side, &symbol.other_side].into_iter().flatten().any(|s| s.kind.is_spot() && s.intermittent.is_some());
        let places: Vec<Resolved> = if w.spots.len() > 1 && !grouped { w.spots.clone() } else { w.place.into_iter().collect() };
        let measure =
            |text: &str, height: f64| f64::from(painter.layout_no_wrap(text.into(), FontId::new(height as f32, family.clone()), ink).size().x);
        let Ok(drawing) = symbol.draw(convention, style, format_number, measure) else { continue };
        let mut all = egui::Rect::NOTHING;
        for place in places {
            let Some(arrow) = proj.to_screen(Vec3::from(place.arrow)) else { continue };
            // The elbow where its saved place puts it, else up and to the right of the arrow.
            let elbow = match place.elbow {
                Some(e) => proj.to_screen(Vec3::from(e)),
                None => Some(arrow + vec2(ELBOW_OUT, -ELBOW_UP) * scale as f32),
            };
            let Some(elbow) = elbow else { continue };
            let head = base as f32 * pixels_per_mm;
            let knee = place.prepared.and_then(|toward| knee(proj, &place, elbow, arrow, toward, head));
            leader(painter, elbow, knee, arrow, head, Stroke::new(width as f32 * pixels_per_mm, ink));
            let ink_box = crate::weld_symbol_paint::paint_in(
                &drawing,
                |p| elbow + vec2(p[0] as f32, -p[1] as f32) * pixels_per_mm,
                pixels_per_mm,
                ink,
                1.0,
                &family,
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

/// Where a broken arrow line bends (ISO 2553:2019 4.6.3): its last leg comes off the leader's side
/// and leans toward the member prepared alone, `toward` (unit, model), so it points at that member;
/// two arrowheads long. None where the view looks along the joint's side or across it.
fn knee(proj: &Proj, place: &Resolved, elbow: Pos2, arrow: Pos2, toward: [f64; 3], head: f32) -> Option<Pos2> {
    // a step on the model long enough to show a direction on the screen at any zoom a symbol is read at
    const STEP: f64 = 10.0;
    let on_screen = |d: [f64; 3]| {
        let at = place.arrow;
        let v = proj.to_screen(Vec3::from([at[0] + STEP * d[0], at[1] + STEP * d[1], at[2] + STEP * d[2]]))? - arrow;
        (v.length() > 1e-3).then(|| v.normalized())
    };
    let into = last_leg(elbow, arrow, on_screen(place.side)?, on_screen(toward)?)?;
    Some(arrow - into * 2.0 * head)
}

/// The broken arrow line's last leg (unit, screen, toward the arrow): it runs toward the prepared
/// member `over` and visibly off the straight line from `elbow`, `up` the joint's side on the
/// screen. A leg leaning only into the joint lay within a few degrees of the default leader where
/// the member is on the leader's far side, and the break did not show.
pub(crate) fn last_leg(elbow: Pos2, arrow: Pos2, up: egui::Vec2, over: egui::Vec2) -> Option<egui::Vec2> {
    // the turn a reader sees as a break, from the leader's own line
    const BEND: f32 = 30.0;
    let straight = arrow - elbow;
    // looking along one of them leaves the other two the same line on the screen
    if up.dot(over).abs() > 0.95 || straight.length() < 1e-3 {
        return None;
    }
    let straight = straight.normalized();
    if straight.dot(over) <= 0.0 {
        // the leader runs away from the member: the last leg turns back into the joint toward it
        return Some((over - up).normalized());
    }
    // the leader already runs toward the member: turn it further that way
    let turn = BEND.to_radians().copysign(straight.x * over.y - straight.y * over.x);
    let (sin, cos) = turn.sin_cos();
    Some(vec2(straight.x * cos - straight.y * sin, straight.x * sin + straight.y * cos))
}

/// The arrow line from the elbow to the joint, through `knee` where it breaks, completed with a
/// closed filled arrowhead (ISO 2553:2019 4.6.1): 30° included angle, as long as the lettering is
/// high (ISO 129-1:2018 Annex A, Figure A.1 a). A last leg shorter than its head is drawn as the
/// line alone.
fn leader(painter: &egui::Painter, elbow: Pos2, knee: Option<Pos2>, arrow: Pos2, head: f32, stroke: Stroke) {
    let from = knee.unwrap_or(elbow);
    if let Some(knee) = knee {
        painter.line_segment([elbow, knee], stroke);
    }
    let along = arrow - from;
    let length = along.length();
    if !length.is_finite() || length <= head || head <= 0.0 {
        painter.line_segment([from, arrow], stroke);
        return;
    }
    let direction = along / length;
    let back = arrow - direction * head;
    let half = direction.rot90() * head * 15f32.to_radians().tan();
    painter.line_segment([from, back], stroke);
    painter.add(Shape::convex_polygon(vec![arrow, back + half, back - half], stroke.color, Stroke::NONE));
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
