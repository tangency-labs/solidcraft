//! Edge indications on a sheet (#37705): each one of the views drawn, in view-local paper
//! millimetres as the centre marks are ([`super::marks`]), so the sheet moves them with their view.
//! The symbol is [`Indication::draw`]'s in the drawing's lettering and number format; its leader and
//! filled arrowhead are the paper leader's ([`Leader`]), in the symbol's line width, to the edge as a
//! GD&T frame's goes to it ([`super::gdt::leader_end`]). A lost edge loses only the leader. A symbol
//! the drawing can't write (a limit its number format rounds away) has no group and says why, and
//! neither has one on a view that shows another state of the model ([`unsupported_view`]).

use std::collections::BTreeMap;

use solidcraft_doc::display_units::{NumberFormat, format_number, unit_scale};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::edge_indication::EdgeIndication;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::edge_indication::{Indication, Invalid, Symbol};
use solidcraft_geom::paper::annotate::{ArrowShape, Leader, Terminator};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_kernel::api::record::Vec2;

use super::marks::Mark;
use super::symbol_text::{Measuring, text_height_mm};
use crate::Session;

/// Its arrowhead: 3 mm long, its sides 20° apart, as a frame's.
const ARROW_MM: f64 = 3.0;
const ARROW_ANGLE: f64 = 20.0 * std::f64::consts::PI / 180.0;
/// The most decimals a limit is written with, as a GD&T frame's tolerance: no trailing zeros.
const DECIMALS: u8 = 4;

/// Why `view` of `drawing` takes no edge indications, if it takes none. Their edges are read on the
/// open design as it is now, so on a view of another design, configuration or position, or on an
/// exploded one, the leader would end where the edge is not. The rule is the centre annotations'.
pub fn unsupported_view(drawing: &Drawing, view: u64) -> Option<String> {
    crate::drawing_view::unsupported_centre_view(drawing, view).map(|view| format!("edge indications on {view} are not supported yet"))
}

/// Every edge indication in the views of `frames`, in the drawing's order.
pub(super) fn groups(s: &Session, drawing: &Drawing, frames: &BTreeMap<u64, (ViewFrame, Vec2)>, wait: bool) -> Vec<Mark> {
    drawing.edge_indications.iter().filter_map(|e| Some(draw(s, drawing, e, frames.get(&e.view)?, wait))).collect()
}

/// An edge indication's strokes and texts with the corner of its legs at the origin, the fonts of
/// the texts, and the symbol they were laid out as.
#[derive(Debug)]
pub(crate) struct Drawn {
    items: Vec<Item>,
    fonts: Vec<Font>,
    symbol: Symbol,
}

/// `indication` as `drawing` draws it, its leader to leave for `target` (from its corner; none for
/// one without a leader); or `(why, pending)` when it is refused or still waits on a font.
pub(crate) fn draw_symbol(
    s: &Session,
    drawing: &Drawing,
    indication: &Indication,
    target: Option<Vec2>,
    wait: bool,
) -> std::result::Result<Drawn, (String, bool)> {
    let units = s.doc.drawing_units(drawing);
    let number = NumberFormat { trailing_zeros: false, ..drawing.dimension_number_format(units) };
    let (per_mm, _) = unit_scale(units);
    let format = |mm: f64| {
        let written = format_number(mm * per_mm, DECIMALS, &number).map_err(|_| Invalid("a limit can't be written as a number"))?;
        Ok((written.text, written.value / per_mm))
    };
    let mut text = Measuring::new(drawing, wait);
    let symbol =
        indication.draw(text_height_mm(drawing), target, format, |line, height| text.width(line, height)).map_err(|e| (e.0.to_owned(), false))?;
    let measured = text.finish()?;
    let (mut items, mut fonts) = (symbol.items.clone(), Vec::new());
    for text in &symbol.texts {
        measured.place(&text.text, text.height_mm, text.baseline_mm, &mut items, &mut fonts);
    }
    Ok(Drawn { items, fonts, symbol })
}

/// `record` as the sheet will draw it once it is in the open drawing, alone on a scene of its
/// sheet's size: what the Edge Indication tool shows under the pointer. None while its view isn't
/// drawn or a text waits for a font to fall back to; or why it isn't drawn.
pub fn preview_scene(s: &Session, record: &EdgeIndication) -> std::result::Result<Option<Scene>, String> {
    let said = |e: &dyn std::fmt::Display| e.to_string();
    let drawing = s.drawing("drawing.edge_indication.add").map_err(|e| said(&e))?;
    let centre = drawing.view_centre(record.view).map_err(|e| said(&e))?;
    let sheet = drawing.view(record.view).map(|view| view.sheet).unwrap_or_default();
    let size = super::sheet_of(drawing, sheet).map_err(|e| said(&e))?.sheet.size_mm().map_err(|e| said(&e))?;
    let Some(frame) = s.drawing_scenes.views.get(&record.view).and_then(|entry| entry.drawn.frame) else { return Ok(None) };
    let mark = draw(s, drawing, record, &(frame, centre), false);
    if let Some(why) = mark.why {
        return Err(why);
    }
    Ok(mark.group.map(|group| {
        let mut scene = Scene::new(size, vec![group]);
        scene.add_fonts(mark.fonts);
        scene
    }))
}

fn draw(s: &Session, drawing: &Drawing, record: &EdgeIndication, &(frame, centre): &(ViewFrame, Vec2), wait: bool) -> Mark {
    let (object, kind) = (record.id, ObjectKind::EdgeIndication);
    let mark = |group, why, fonts, pending| Mark { object, view: record.view, kind, group, why, fonts, pending, rim: None };
    if let Some(why) = unsupported_view(drawing, record.view) {
        return mark(None, Some(why), Vec::new(), false);
    }
    let corner = Vec2::new(record.at[0], record.at[1]);
    let found = matches!(s.doc.resolve_edge_indication(&s.model, record).0, Status::Ok | Status::Overridden);
    let end = found.then(|| super::gdt::leader_end(s, drawing, &frame, &record.controls(), corner, None)).flatten();
    let drawn = match draw_symbol(s, drawing, &record.indication, end.map(|end| end - corner), wait) {
        Ok(drawn) => drawn,
        Err((why, pending)) => return mark(None, (!pending).then_some(why), Vec::new(), pending),
    };
    let mut items = drawn.items;
    if let Some(end) = end {
        let terminator = Terminator::Arrow { shape: ArrowShape::Filled, length_mm: ARROW_MM, angle: ARROW_ANGLE };
        let points = vec![end - corner, drawn.symbol.leader_start];
        // A symbol on top of its edge takes no leader: one shorter than its arrowhead is refused.
        if let Ok(leader) = (Leader { points, landing_mm: None, terminator, width_mm: drawn.symbol.width_mm }).items() {
            items.extend(leader);
        }
    }
    mark(Some(super::moved(&Group { object, kind, items }, corner + centre)), None, drawn.fonts, false)
}
