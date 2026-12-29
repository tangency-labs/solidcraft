//! The side view of the weld-on part in its panel, on a piece of plate with its weld and its dimensions. What it looks like and
//! which dimensions it has comes from the engine ([`weld_part_outline`]); here it gets its texts, in the design's unit.

use solidcraft_engine::cmd::{WeldPartAsked, WeldPartInk, WeldPartOutline, weld_part_outline};
use solidcraft_engine::doc::Document;
use solidcraft_ui_intent::form::{Drawing, DrawingDimension, DrawingInk, DrawingOutline};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs_weld_part::WeldPart;
use crate::length_input;
use crate::tool_form::{Accessory, Field};

/// The part the panel's rows describe, not yet set out in a layout.
pub(crate) fn asked(app: &SolveApp, k: &WeldPart) -> WeldPartAsked {
    WeldPartAsked {
        kind: k.kind_id().to_owned(),
        size: k.size_name().map(str::to_owned),
        typed: k.typed_mm(app),
        thread_name: k.typed_thread().map(str::to_owned),
        length: k.length_mm(app),
        layout: None,
    }
}

/// The sketch of the part `asked`; none while its dimensions make no part.
pub(crate) fn show(app: &SolveApp, host: &mut impl ToolBody, asked: &WeldPartAsked) {
    if let Some(outline) = weld_part_outline(asked) {
        let drawing = drawing(&app.session.doc, &outline);
        render(host, [Field::accessory("weld_part_sketch", Accessory::Drawing(&drawing))]);
    }
}

/// A convex piece as the engine gives it.
type Piece = (WeldPartInk, Vec<[f64; 2]>);

fn outlines(pieces: &[Piece], lines: &[[[f64; 2]; 2]], hidden: &[[[f64; 2]; 2]]) -> Vec<DrawingOutline> {
    let pieces = pieces.iter().map(|(ink, points)| {
        let ink = match ink {
            WeldPartInk::Part => DrawingInk::Part,
            WeldPartInk::Plate => DrawingInk::Base,
            WeldPartInk::Weld => DrawingInk::Weld,
        };
        DrawingOutline { points: points.clone(), closed: true, ink }
    });
    let line = |ink: DrawingInk| move |ends: &[[f64; 2]; 2]| DrawingOutline { points: ends.to_vec(), closed: false, ink };
    pieces.chain(lines.iter().map(line(DrawingInk::Part))).chain(hidden.iter().map(line(DrawingInk::Hidden))).collect()
}

pub(crate) fn drawing(doc: &Document, outline: &WeldPartOutline) -> Drawing {
    let dimensions = outline.dims.iter().map(|dim| {
        let value = || format!("{}{}", if dim.round { "Ø" } else { "" }, length_input::shown(doc, dim.mm));
        DrawingDimension { from: dim.from, to: dim.to, offset: f64::from(dim.lane), text: dim.thread.clone().unwrap_or_else(value) }
    });
    Drawing { outlines: outlines(&outline.pieces, &outline.lines, &outline.hidden), dimensions: dimensions.collect() }
}

#[cfg(test)]
mod tests {
    use solidcraft_engine::Session;

    use super::*;

    /// A PT stud M8x20 is told in the design's unit: 20 mm is 0.787402 in; its thread goes by its name.
    #[test]
    fn weld_part_sketch_tells_its_sizes_in_the_designs_unit() {
        let asked = WeldPartAsked { kind: "stud_pt".into(), size: Some("M8".into()), length: Some(20.0), ..Default::default() };
        let outline = weld_part_outline(&asked).unwrap();
        for (units, length, flange) in [("mm", "20 mm", "Ø9 mm"), ("in", "0.787402 in", "Ø0.354331 in")] {
            let mut s = Session::default();
            s.doc_mut().units = units.into();
            let texts: Vec<String> = drawing(&s.doc, &outline).dimensions.into_iter().map(|dim| dim.text).collect();
            assert!(texts.iter().any(|t| t == length) && texts.iter().any(|t| t == flange), "{texts:?}");
            assert!(texts.iter().any(|t| t.starts_with("M8")), "{texts:?}");
        }
    }
}
