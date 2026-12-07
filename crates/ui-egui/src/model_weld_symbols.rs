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
//! - Dragging a symbol moves its elbow (`weld.symbol.place {offset}`), on the plane of the joint's
//!   frame that faces the screen most, so the place saved stays in the joint's frame and the symbol
//!   moves and turns with the parts; one undo step for the whole drag.
//! - Dragging the leader's arrowhead slides it along the joint (`weld.symbol.place {along}`), its
//!   ends the run's ends.
//! - The Annotations folder's Weld Symbols kind (its menu, and the group's eye) shows or hides
//!   them all; they stay out of the way while a sketch is edited.

use std::cell::RefCell;
use std::sync::Arc;

use cad_values::Vec3;
use egui::{FontId, Stroke, vec2};
use solidcraft_engine::doc::weld::WeldRecord;
use solidcraft_engine::doc::weld_symbol_place::{Resolved, weld_tie};
use solidcraft_engine::geom::prelude::*;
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
    /// Where it stands now, and the joint's frame there (along the run, toward the leader's side,
    /// across both); None: its joint is no longer found between its parts.
    place: Option<(Resolved, [[f64; 3]; 3])>,
    /// The joint's run now: its start and end.
    run: [[f64; 3]; 2],
    /// The offset saved on the weld, in that frame; None: the default place.
    offset: Option<[f64; 3]>,
}

thread_local! {
    /// The welds as last worked out, keyed by the design and the model they were worked out on.
    static WORKED: RefCell<Option<(usize, usize, Arc<Vec<Shown>>)>> = const { RefCell::new(None) };
    /// Where each symbol was drawn last (screen): its id, the symbol's own ink and where its elbow
    /// sat.
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
}

/// One symbol as it was drawn last (screen).
struct Drawn {
    id: u64,
    /// The symbol's own ink, what a press picks.
    ink: egui::Rect,
    elbow: egui::Pos2,
    /// Where the leader's arrowhead touches the joint.
    arrow: egui::Pos2,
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
            let saved = record.symbol_place.unwrap_or_default();
            let tie = weld_tie(&record.settings, &parts).ok().flatten();
            let place = tie.map(|tie| (tie.resolve(&saved), tie.frame()));
            let run = tie.map_or([[0.0; 3]; 2], |tie| tie.run);
            let name = record.label.clone().unwrap_or_else(|| format!("W{}", record.number));
            Some(Shown { id: record.id, name, symbol, convention: convention(record), place, run, offset: saved.offset })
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

/// Where weld `id`'s symbol's own ink was drawn last (screen).
#[cfg(test)]
pub(crate) fn drawn_rect(id: u64) -> Option<egui::Rect> {
    DRAWN.with(|d| d.borrow().iter().find(|drawn| drawn.id == id).map(|drawn| drawn.ink))
}

/// The weld whose symbol was drawn last under `at` (screen), the top one where symbols overlap.
pub(crate) fn hit(at: egui::Pos2) -> Option<u64> {
    DRAWN.with(|d| d.borrow().iter().rev().find(|drawn| drawn.ink.expand(3.0).contains(at)).map(|drawn| drawn.id))
}

/// Where weld `id`'s leader's arrowhead was drawn last (screen).
#[cfg(test)]
pub(crate) fn drawn_arrow(id: u64) -> Option<egui::Pos2> {
    DRAWN.with(|d| d.borrow().iter().find(|drawn| drawn.id == id).map(|drawn| drawn.arrow))
}

/// The weld whose leader's arrowhead was drawn last under `at` (screen), within a few points.
pub(crate) fn arrow_hit(at: egui::Pos2) -> Option<u64> {
    DRAWN.with(|d| {
        d.borrow().iter().rev().find(|drawn| egui::Rect::from_center_size(drawn.arrow, egui::vec2(12.0, 12.0)).contains(at)).map(|drawn| drawn.id)
    })
}

/// What dragging weld `id`'s arrowhead slides on: the plane through the run's start spanned by
/// the run (its x) and whichever of the joint's other two axes faces the screen more, where the
/// arrow is now in it, and the run's length. None for a weld at a point, whose arrow has nowhere
/// to slide.
pub(crate) fn arrow_plane(app: &SolveApp, proj: &Proj, id: u64) -> Option<(cad_values::Plane, cad_values::Vec2, f64)> {
    let shown = worked(app);
    let w = shown.iter().find(|w| w.id == id)?;
    let (place, frame) = w.place?;
    let length = solidcraft_feature_weld::symbol_place::length([0, 1, 2].map(|i| w.run[1][i] - w.run[0][i]));
    if length.is_nan() || length <= 1e-9 {
        return None;
    }
    let facing = |i: usize| solidcraft_kernel::direction_cosine(proj.cam.back().into(), frame[i]).map_or(0.0, f64::abs);
    let y = if facing(2) >= facing(1) { 1 } else { 2 };
    let plane = cad_values::Plane { origin: Vec3::from(w.run[0]), x: Vec3::from(frame[0]), y: Vec3::from(frame[y]) };
    Some((plane, plane.to_local(Vec3::from(place.arrow)), length))
}

/// What dragging weld `id`'s symbol moves on: the plane through its elbow spanned by the two axes
/// of the joint's frame that face the screen most, those axes' indices (the plane's x, its y, then
/// the one across it), where the elbow is now in the plane's coordinates, and its offset along the
/// third axis, which the drag keeps.
pub(crate) fn drag_plane(app: &SolveApp, proj: &Proj, id: u64) -> Option<(cad_values::Plane, [usize; 3], cad_values::Vec2, f64)> {
    let shown = worked(app);
    let w = shown.iter().find(|w| w.id == id)?;
    let (place, frame) = w.place?;
    let axis = |i: usize| Vec3::from(frame[i]);
    let facing = |i: usize| solidcraft_kernel::direction_cosine(proj.cam.back().into(), frame[i]).map_or(0.0, f64::abs);
    let across = (0..3).max_by(|&a, &b| facing(a).total_cmp(&facing(b)))?;
    let axes = match across {
        0 => [1, 2, 0],
        1 => [0, 2, 1],
        _ => [0, 1, 2],
    };
    let offset = w.offset.unwrap_or_default();
    let plane = cad_values::Plane { origin: Vec3::from(place.arrow) + axis(across) * offset[across], x: axis(axes[0]), y: axis(axes[1]) };
    let from = match w.offset {
        Some(o) => cad_values::Vec2::new(o[axes[0]], o[axes[1]]),
        // The default elbow is a place on the screen: where it meets the plane.
        None => {
            let elbow = DRAWN.with(|d| d.borrow().iter().find(|drawn| drawn.id == id).map(|drawn| drawn.elbow))?;
            let (o, d) = proj.ray(elbow);
            plane.to_local(plane.intersect_ray(o, d)?)
        }
    };
    Some((plane, axes, from, offset[across]))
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
        let Some((place, _)) = w.place else { continue };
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
        DRAWN.with(|d| d.borrow_mut().push(Drawn { id: w.id, ink: ink_box, elbow, arrow }));
        // Its handle is the symbol itself, what a press picks.
        crate::scenario::publish_target(&format!("weld_symbol:{}", w.id), ink_box);
    }
}

/// A dimension's text as the weld panel writes it: trailing zeros left out.
fn format_number(value: f64) -> weld::Result<(String, f64)> {
    use solidcraft_engine::doc::display_units::{NumberFormat, format_number};
    let shown =
        format_number(value, 6, &NumberFormat { trailing_zeros: false, ..Default::default() }).map_err(|_| weld::Invalid("invalid dimension"))?;
    Ok((shown.text, shown.value))
}
