//! Placing a table on a sheet (#32740): the outline of the parts list or revision table to come
//! follows the pointer, hung from it by its corner toward the nearest corner of the drawing border's
//! inside (its top left in the upper left of the sheet), and snaps by the rule a dragged table snaps by,
//! to the same lines ([`crate::drawing_sheet_page::table_snap_lines`]). A click adds the table there,
//! one `drawing.table.add` and so one undo step; Esc adds nothing. Flush in a corner of the drawing
//! border's inside, it is anchored to that corner, so it stays there as it grows.
//!
//! **Cost:** the table's size and the lines are worked out once, when the tool starts on a sheet
//! ([`Placing::new`]), never per pointer move; each move is then [`cad_geom::EdgeSnap::snap`]'s four
//! comparisons per target box.
use cad_geom::EdgeSnap;
use serde_json::json;
use solidcraft_engine::{
    doc::{
        drawing::{
            Drawing,
            table::{Corner, Place},
        },
        ids,
    },
    drawing_scene::SheetObject,
    geom::Aabb2,
};
use solidcraft_kernel::api::record::Vec2;
use solidcraft_theme::Tokens;

use super::close_panel;
use crate::{SolveApp, drawing_sheet_page::OnScreen};

/// What placing a table works from, made once for the sheet it starts on.
pub(crate) struct Placing {
    sheet: u64,
    parts_list: bool,
    /// The new table's size, from the engine's own layout of it.
    size: Vec2,
    /// The drawing border's inside, which anchors a table flush in one of its corners.
    space: Option<Aabb2>,
    lines: EdgeSnap,
}

#[cfg(test)]
thread_local! {
    /// How many [`Placing`]s were made: a test counts the work a placing does.
    pub(crate) static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Placing {
    /// None while the table's words wait for a font, or when the drawing refuses the table (a click
    /// then says why, as `drawing.table.add` does).
    fn new(app: &SolveApp, drawing: &Drawing, sheet: u64, objects: &[SheetObject], parts_list: bool) -> Option<Placing> {
        let size = solidcraft_engine::cmd::drawing_table_new_size(&app.session, sheet, parts_list).ok().flatten()?;
        #[cfg(test)]
        MADE.with(|made| made.set(made.get() + 1));
        let space = drawing.sheets.iter().find(|record| record.id == sheet).and_then(|record| record.drawing_space().ok());
        let lines = crate::drawing_sheet_page::table_snap_lines(drawing, sheet, objects, None);
        Some(Placing { sheet, parts_list, size, space, lines })
    }

    /// The table's outline hung from `point`, moved onto the lines within `band`, and where it is
    /// saved: anchored when it is flush in a corner of the border's inside. It hangs by its corner
    /// toward the nearest corner of the border's inside, so it grows into the sheet from there.
    fn snapped(&self, point: Vec2, band: f64) -> (Aabb2, Place, bool) {
        // With no border it hangs by its top left.
        let middle = self.space.map_or(Vec2::new(f64::INFINITY, f64::NEG_INFINITY), |space| (space.min + space.max) * 0.5);
        let left = if point.x > middle.x { point.x - self.size.x } else { point.x };
        let top = if point.y < middle.y { point.y + self.size.y } else { point.y };
        let ghost = Aabb2 { min: Vec2::new(left, top - self.size.y), max: Vec2::new(left + self.size.x, top) };
        let snap = self.lines.snap(ghost, Vec2::ZERO, band);
        let placed = Aabb2 { min: ghost.min + snap.by, max: ghost.max + snap.by };
        let corner = self.space.and_then(|space| {
            // A side lies on a line only when it snapped to it, and the lines are the space's own numbers.
            let left = snap.lines[0] == Some(space.min.x);
            let right = snap.lines[0] == Some(space.max.x);
            let top = snap.lines[1] == Some(space.max.y);
            let bottom = snap.lines[1] == Some(space.min.y);
            match (left, right, top, bottom) {
                (true, _, true, _) => Some(Corner::TopLeft),
                (_, true, true, _) => Some(Corner::TopRight),
                (true, _, _, true) => Some(Corner::BottomLeft),
                (_, true, _, true) => Some(Corner::BottomRight),
                _ => None,
            }
        });
        let place = match corner {
            Some(corner) => Place::Anchor { corner, offset_mm: [0.0, 0.0] },
            None => Place::At([placed.min.x, placed.max.y]),
        };
        (placed, place, snap.lines.iter().any(Option::is_some))
    }
}

/// The table placing tool at paper point `point` of `sheet`: the outline where the table would go,
/// and on a click the table added there. A parts list opens its panel once placed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_sheet(
    app: &mut SolveApp,
    painter: &egui::Painter,
    at: OnScreen,
    drawing: &Drawing,
    objects: &[SheetObject],
    sheet: u64,
    point: Vec2,
    band: f64,
    clicked: bool,
    parts_list: bool,
) {
    let current = app.drawing_workspace.table_placing.as_ref().is_some_and(|p| p.sheet == sheet && p.parts_list == parts_list);
    if !current {
        app.drawing_workspace.table_placing = Placing::new(app, drawing, sheet, objects, parts_list);
    }
    let shown = app.drawing_workspace.table_placing.as_ref().map(|placing| placing.snapped(point, band));
    if let Some((outline, place, snapped)) = shown {
        let corner = match place {
            Place::Anchor { corner, .. } => Some(corner),
            Place::At(_) => None,
        };
        paint_outline(painter, at, outline, snapped, corner);
    }
    if !clicked {
        return;
    }
    let kind = if parts_list { "parts_list" } else { "revision" };
    let place = shown.map_or(Place::At([point.x, point.y]), |(_, place, _)| place);
    match app.run("drawing.table.add", json!({"sheet": ids::encode(sheet), "kind": kind, "set": {"place": place}})) {
        Ok(reply) => match reply["table"].as_str().and_then(ids::decode) {
            Some(id) if parts_list => super::edit_object(app, "parts_list", id),
            _ => {
                close_panel(app);
            }
        },
        Err(error) => app.set_status(error, true),
    }
}

/// The table to come as its outline: thicker once it snapped, with a dot in the corner it is
/// anchored to.
fn paint_outline(painter: &egui::Painter, at: OnScreen, outline: Aabb2, snapped: bool, anchored: Option<Corner>) {
    let t = Tokens::get();
    let rect = egui::Rect::from_two_pos(at.screen(outline.min), at.screen(outline.max));
    let stroke = egui::Stroke::new(if snapped { t.space_2 } else { 1.0 }, t.accent);
    painter.rect_stroke(rect, 0.0, stroke, egui::StrokeKind::Middle);
    // Screen y grows down: the paper's top is the rectangle's top.
    let dot = anchored.map(|corner| match corner {
        Corner::TopLeft => rect.left_top(),
        Corner::TopRight => rect.right_top(),
        Corner::BottomLeft => rect.left_bottom(),
        Corner::BottomRight => rect.right_bottom(),
    });
    if let Some(dot) = dot {
        painter.circle_filled(dot, t.space_4, t.accent);
    }
}
