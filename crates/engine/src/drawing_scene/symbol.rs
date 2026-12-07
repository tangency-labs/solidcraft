//! A placed symbol on paper (#13063): its strokes and fills, from its definition's insertion point,
//! scaled by the placement's `scale` and turned by its `angle` about that point, then put at the
//! placement's `at`. A stroke keeps the width and dashes its line kind has in the line group
//! given: a scale changes where the pieces are, never how thick they are drawn. A text piece is
//! not drawn here yet.

use cad_values::{Loop2, Region2, Vec2};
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
