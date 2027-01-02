//! A placed symbol on paper (#13063): its strokes and fills, from its definition's insertion point,
//! scaled by the placement's `scale` and turned by its `angle` about that point, then put at the
//! placement's `at`. A stroke keeps the width and dashes its line kind has in the line group
//! given: a scale changes where the pieces are, never how thick they are drawn. A text piece is set
//! as a note's text is ([`text_group`]), its capitals scaled with the symbol and its box turned
//! about the insertion point. A placement anchored to an edge or a corner is drawn from its view's
//! centre like a view's, with no leader to what it points at.

use cad_geom::det::DetMath;
use cad_values::{Loop2, Region2, Vec2};
use solidcraft_geom::cell::HAlign;
use solidcraft_sketch::{PaperFonts, TextAlign, TextStyle};

use crate::drawing_dimension_paper::{Layout, OnPaper, TEXT_MM, Text, placed as set_runs, text_box};
use solidcraft_doc::drawing::symbol::{Piece, PlacedSymbol, Symbol};
use solidcraft_geom::Similarity2;
use solidcraft_geom::paper::line::LineGroup;
use solidcraft_geom::paper::{Dashes, Group, Item, ObjectKind};
use solidcraft_geom::prelude::*;

/// What `placed` of `symbol` draws, its insertion point at `at` plus `origin` (the centre of the
/// view it is anchored to, or zero on a sheet), in `line_group`'s lines. Why not, when its scale,
/// turn or place can't be a paper similarity.
pub fn paper_group(placed: &PlacedSymbol, symbol: &Symbol, line_group: LineGroup, origin: Vec2) -> Result<Group, String> {
    let at = Vec2::new(placed.at[0], placed.at[1]) + origin;
    let map = Similarity2::new(placed.scale, placed.angle, at).ok_or_else(|| "its place, scale or angle isn't a finite number".to_string())?;
    let mut items = Vec::with_capacity(symbol.pieces.len());
    for piece in &symbol.pieces {
        match piece {
            Piece::Stroke { path, closed, line } => {
                let pattern = line.dashes_mm(line_group).map(|d| Dashes { lengths_mm: d.to_vec(), phase_mm: 0.0 });
                items.push(Item::Stroke {
                    path: path.iter().map(|seg| seg.similar(&map)).collect(),
                    closed: *closed,
                    width_mm: line.width_mm(line_group),
                    pattern,
                    layer: None,
                });
            }
            Piece::Fill { path } => {
                let outer = Loop2 { segs: path.iter().map(|seg| seg.similar(&map)).collect() };
                items.push(Item::Fill { region: Region2 { outer, holes: Vec::new() } });
            }
            Piece::Text { .. } => {}
        }
    }
    Ok(Group { object: placed.id, kind: ObjectKind::PlacedSymbol, items })
}

/// `placed`'s text pieces of `symbol` set in `lettering`, `texts` reading each in piece order (its
/// fields read and its prompts answered), about the insertion point at `at` without the view's
/// centre, which the scene adds as it does for the strokes. Each piece's capitals are `cap_mm` (a
/// note's height when it sets none) times the placement's scale; its box starts at the piece's place
/// by its alignment, level with it, as a note's does, then turns with the symbol.
pub fn text_group(placed: &PlacedSymbol, symbol: &Symbol, texts: &[String], lettering: &PaperFonts) -> OnPaper {
    let empty = |why| OnPaper {
        group: Group { object: placed.id, kind: ObjectKind::PlacedSymbol, items: Vec::new() },
        fonts: Vec::new(),
        why,
        pending: false,
        layout: Default::default(),
    };
    let Some(map) = Similarity2::new(placed.scale, placed.angle, Vec2::new(placed.at[0], placed.at[1])) else {
        return empty(Some("its place, scale or angle isn't a finite number".to_string()));
    };
    let dir = Vec2::new(placed.angle.det_cos(), placed.angle.det_sin());
    let (mut items, mut fonts, mut why, mut pending) = (Vec::new(), Vec::new(), None, false);
    let mut layout = Layout::default();
    let mut read = texts.iter();
    for piece in &symbol.pieces {
        let Piece::Text { at, cap_mm, align, .. } = piece else { continue };
        let Some(text) = read.next() else { break };
        let cap_mm = cap_mm.unwrap_or(TEXT_MM) * placed.scale;
        let style = TextStyle {
            align: match align {
                HAlign::Centre => TextAlign::Center,
                HAlign::Right => TextAlign::Right,
                HAlign::Left => TextAlign::Left,
            },
            ..TextStyle::default()
        };
        let set = Text::set(Some(text), cap_mm, lettering, &style);
        pending |= set.pending;
        why = why.or(set.why);
        let reach = match align {
            HAlign::Left => set.half.x,
            HAlign::Centre => 0.0,
            HAlign::Right => -set.half.x,
        };
        let place = map.apply(Vec2::new(at[0], at[1]));
        let centre = place + dir * reach;
        if !set.runs.is_empty() {
            layout.text_boxes.push(text_box(centre, dir, set.half));
        }
        items.extend(set_runs(set.runs, set.half, cap_mm, centre, dir));
        for font in set.fonts {
            if !fonts.contains(&font) {
                fonts.push(font);
            }
        }
    }
    OnPaper { group: Group { object: placed.id, kind: ObjectKind::PlacedSymbol, items }, fonts, why, pending, layout }
}
