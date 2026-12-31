//! Manual weld symbols on a sheet (#33763): each weld annotation of the views drawn, in view-local
//! paper millimetres as the centre marks are ([`super::marks`]), so the sheet moves them with
//! their view. The symbol's strokes, fills and lettering are [`Weld::draw`]'s, in the convention
//! the drawing's drafting profile draws it in now ([`drawn_convention`]); its leader and filled
//! arrowhead are the paper leader's ([`Leader`]), from the elbow to what it welds as a GD&T
//! frame's is ([`super::gdt::leader_end`]). A lost reference loses only the leader: the symbol
//! stays where it is. A symbol whose lettering can't be set, or whose drawn convention refuses
//! its fields, has no group and says why.

use std::collections::BTreeMap;

use solidcraft_doc::display_units::{format_number, unit_scale};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::drawing::weld::{WeldAnnotation, drawn_convention};
use solidcraft_feature_weld::symbol_drawing as weld;
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::annotate::{ArrowShape, Leader, Terminator};
use solidcraft_geom::paper::text::Font;
use solidcraft_geom::paper::{Group, Item, ObjectKind};
use solidcraft_kernel::api::record::Vec2;

use super::marks::Mark;
use super::symbol_text::{Measuring, SymbolText, text_height_mm};
use crate::Session;
use crate::drawing_dimension_paper::text_box;

/// A weld leader's line width: thin (ISO 128 line group 0.5), as a frame's.
const LEADER_MM: f64 = 0.25;
/// Its arrowhead: 3 mm long, its sides 20° apart.
const ARROW_MM: f64 = 3.0;
const ARROW_ANGLE: f64 = 20.0 * std::f64::consts::PI / 180.0;

/// Every weld annotation in the views of `frames`, in the drawing's order.
pub(super) fn groups(s: &Session, drawing: &Drawing, frames: &BTreeMap<u64, (ViewFrame, Vec2)>, wait: bool) -> Vec<Mark> {
    drawing
        .weld_annotations
        .iter()
        .filter(|weld| frames.contains_key(&weld.view))
        .filter_map(|annotation| Some(draw(s, drawing, annotation, frames.get(&annotation.view)?, wait)))
        .collect()
}

/// The box of each text the weld symbols and edge indications among `marks` draw, where it is drawn,
/// with its kind, as [`super::gdt::text_boxes`] has the frames'. Their strokes and leaders are left out, and so is a symbol
/// not drawn: one refused, or one whose font is still looked for.
pub(super) fn text_boxes(marks: &[Mark]) -> impl Iterator<Item = (ObjectKind, [Vec2; 4])> + '_ {
    marks.iter().filter(|mark| matches!(mark.kind, ObjectKind::WeldAnnotation | ObjectKind::EdgeIndication)).flat_map(|mark| {
        let texts = mark.group.iter().flat_map(|group| &group.items).filter(|item| matches!(item, Item::Text(_)));
        let inked = texts.map(|item| super::item_bounds(item, &mark.fonts)).filter(|bounds| !bounds.is_empty());
        inked.map(|bounds| (mark.kind, text_box((bounds.min + bounds.max) * 0.5, Vec2::X, (bounds.max - bounds.min) * 0.5)))
    })
}

/// Draw a weld symbol with the drawing's lettering height, units and font settings.
/// Returns the drawn strokes/fills and measured text runs, or `(why, pending)` when refused or
/// still waiting on a font.
pub(crate) fn draw_symbol(
    s: &Session,
    drawing: &Drawing,
    weld_spec: &weld::Weld,
    convention: weld::Convention,
    wait: bool,
) -> Result<(weld::Drawing, SymbolText), (String, bool)> {
    let h = text_height_mm(drawing);
    let style = weld::Style { height_mm: h, width_mm: h / 10.0 };
    let units = s.doc.drawing_units(drawing);
    let number = drawing.dimension_number_format(units);
    let decimals = drawing.drafting_profile().length_decimals;
    let (per_mm, _) = unit_scale(units);
    let format = |value_mm: f64| -> weld::Result<(String, f64)> {
        let written =
            format_number(value_mm * per_mm, decimals, &number).map_err(|_| weld::Invalid("a weld dimension can't be written as a number"))?;
        Ok((written.text, written.value / per_mm))
    };
    let mut text = Measuring::new(drawing, wait);
    let drawn = weld_spec.draw(convention, style, format, |line, height| text.width(line, height)).map_err(|e| (e.0.to_owned(), false))?;
    Ok((drawn, text.finish()?))
}

fn draw(s: &Session, drawing: &Drawing, annotation: &WeldAnnotation, &(frame, at): &(ViewFrame, Vec2), wait: bool) -> Mark {
    let (object, kind) = (annotation.id, ObjectKind::WeldAnnotation);
    let failed = |why: String, pending: bool| Mark {
        object,
        view: annotation.view,
        kind,
        group: None,
        why: (!pending).then_some(why),
        fonts: Vec::new(),
        pending,
        rim: None,
    };
    if crate::drawing_view::centre_on_another_design(drawing, annotation.view) {
        return failed("weld annotations on a view of another design are not supported yet".to_owned(), false);
    }
    let convention = drawn_convention(drawing.drafting_profile(), annotation.system_b);
    let (drawn, measured) = match draw_symbol(s, drawing, &annotation.weld, convention, wait) {
        Ok(ok) => ok,
        Err((why, pending)) => return failed(why, pending),
    };
    let elbow = Vec2::new(annotation.at[0], annotation.at[1]);
    let mut items = super::moved(&Group { object, kind, items: drawn.items }, elbow + at).items;
    let mut used: Vec<Font> = Vec::new();
    for text in &drawn.text {
        measured.place(&text.text, text.height_mm, elbow + at + text.baseline, &mut items, &mut used);
    }
    let (status, _) = s.doc.resolve_weld(&s.model, drawing, annotation);
    if matches!(status, Status::Ok | Status::Overridden)
        && let Some(end) = super::gdt::leader_end(s, drawing, &frame, &annotation.controls, elbow, None)
    {
        let terminator = Terminator::Arrow { shape: ArrowShape::Filled, length_mm: ARROW_MM, angle: ARROW_ANGLE };
        let leader = Leader { points: vec![end + at, elbow + at], landing_mm: None, terminator, width_mm: LEADER_MM };
        if let Ok(leader) = leader.items() {
            items.extend(leader);
        }
    }
    Mark { object, view: annotation.view, kind, group: Some(Group { object, kind, items }), why: None, fonts: used, pending: false, rim: None }
}
