//! Paste and Place: copied components follow the pointer in the view, and a click pastes them
//! there (#41678). Paste puts a copy exactly where its original is, where nothing shows that there
//! are two and the copy has to be moved in a second step. Paste itself stays as it was.
//!
//! The copies slide in the plane through the middle of what was copied that faces the view most
//! (world XY, YZ or ZX), so seen from the top they keep their height. They are drawn by the same
//! preview as Move/Copy's ([`crate::move_preview`]) and nothing is in the design until the click;
//! Esc leaves it as it was.

use cad_values::Vec3;
use egui::{Key, PointerButton, Response, Ui};
use serde_json::{Value, json};
use solidcraft_engine::geom::MeshGeom as _;

use crate::SolveApp;
use crate::ui_kit::Item;
use crate::viewport::Proj;

/// The menu item that pastes new instances with a click, and the one that pastes independent copies.
pub(crate) const PLACE: &str = "ui.pastePlace";
pub(crate) const PLACE_NEW: &str = "ui.pasteNewPlace";

/// Copied components in hand, until a click puts them down.
pub(crate) struct Placing {
    /// The placements copied, when the paste began.
    copied: Vec<Vec<u64>>,
    /// Independent copies rather than new instances.
    new_copy: bool,
    /// The component pasted into, and the placement of it.
    into: (u64, Vec<u64>),
    /// The middle of what was copied: the pointer holds the copies there.
    middle: Vec3,
    /// How far the copies are moved from the originals. None until the pointer is in the view.
    by: Option<Vec3>,
    /// The design they were copied in. Another one may be painted meanwhile, in a window of its own.
    design: u64,
    /// The revision of that design: once it changes, what is in hand may be gone.
    revision: u64,
}

/// Paste and Place, and Paste New and Place, for a menu whose Paste goes into `into`. Nothing
/// where what was copied is no component of this design.
pub(crate) fn menu_items(app: &SolveApp, into: Option<&Value>, enabled: bool) -> Vec<Item> {
    if !crate::edit_clipboard::placeable(app) {
        return Vec::new();
    }
    [(PLACE, tr!(app, "ui.paste_and_place")), (PLACE_NEW, tr!(app, "ui.paste_new_and_place"))]
        .map(|(id, label)| {
            let item = crate::context_menu::act(id, label, "paste").on(enabled && free(app));
            match into {
                Some(into) => item.with(into.clone()),
                None => item,
            }
        })
        .into()
}

/// Whether copies can be taken in hand: an open tool or dialog has the clicks in the view, and an
/// exploded view shows the parts where they are not, so a copy would not come where it was put.
fn free(app: &SolveApp) -> bool {
    app.dialog.is_none() && app.tool.is_none() && app.session.exploded.is_empty()
}

/// Take the copied components in hand, to paste into `into` (the active component when none is
/// given). Without a body to show they are pasted where the originals are, as Paste does. Nothing
/// happens while a tool or a dialog is open.
pub(crate) fn begin(app: &mut SolveApp, new_copy: bool, into: Option<(u64, Vec<u64>)>) -> bool {
    app.placing_paste = None;
    if !crate::edit_clipboard::placeable(app) || !free(app) {
        return false;
    }
    let into = into.unwrap_or_else(|| crate::edit_clipboard::active_target(app));
    let copied = app.copied_placements.clone();
    let middle = {
        let world = crate::open_meshing::session_world(&app.session);
        let names = copied.iter().filter_map(|path| app.session.occurrence_bodies(path, true).ok()).flatten();
        names.filter_map(|name| world.body(&name)).fold(solidcraft_engine::geom::Aabb3::EMPTY, |all, body| all.union(&body.mesh().bounds()))
    };
    if middle.is_empty() {
        return crate::edit_clipboard::paste_into(app, None, new_copy, Some(into));
    }
    let (middle, design, revision) = (middle.center(), app.session.uid, app.session.revision);
    app.placing_paste = Some(Placing { copied, new_copy, into, middle, by: None, design, revision });
    app.set_status(tr!(app, "clipboard.place_hint").to_string(), false);
    true
}

/// Put down what is in hand without pasting it (Esc). False when nothing is.
pub(crate) fn cancel(app: &mut SolveApp) -> bool {
    app.placing_paste.take().is_some()
}

/// Whether copies of the design being drawn are in hand.
pub(crate) fn in_hand(app: &SolveApp) -> bool {
    app.placing_paste.as_ref().is_some_and(|placing| placing.design == app.session.uid)
}

/// The copies as the preview draws them, once the pointer is in the view.
pub(crate) fn preview(app: &SolveApp) -> Option<Vec<(String, Value)>> {
    let placing = app.placing_paste.as_ref()?;
    let by = placing.by?;
    Some(vec![("solid.move".into(), json!({ "occurrences": placing.copied, "translate": [by.x, by.y, by.z], "copy": true }))])
}

/// Follow the pointer, and paste where it clicks. True while the copies are in hand: the click and
/// what is under the pointer are not the selection's then.
pub(crate) fn input(app: &mut SolveApp, ui: &Ui, proj: &Proj, response: &Response, available: bool) -> bool {
    // Another design drawn meanwhile has its own pointer, and says nothing about this one.
    let Some(placing) = app.placing_paste.as_ref().filter(|_| in_hand(app)) else { return false };
    // Another command, or a change of the design (Undo), ends it.
    if !free(app) || app.session.active_sketch.is_some() || placing.revision != app.session.revision {
        app.placing_paste = None;
        return false;
    }
    let middle = placing.middle;
    if !available {
        return true;
    }
    if let Some(pointer) = ui.input(|i| i.pointer.latest_pos()).filter(|p| response.contains_pointer() && proj.rect.contains(*p)) {
        let (origin, direction) = proj.ray(pointer);
        let by = cad_geom::view_plane::moved_on_facing_plane(origin, direction, middle, proj.cam.back());
        // None where the pointer is over no point of that plane: nothing is shown, and a click pastes
        // nothing.
        if let Some(placing) = app.placing_paste.as_mut()
            && placing.by != by
        {
            placing.by = by;
            ui.ctx().request_repaint();
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    if response.clicked_by(PointerButton::Primary)
        && !ui.input(|i| i.key_down(Key::Escape))
        && app.placing_paste.as_ref().is_some_and(|placing| placing.by.is_some())
        && let Some(placing) = app.placing_paste.take()
    {
        crate::edit_clipboard::paste_moved(app, placing.copied, placing.new_copy, placing.into, placing.by.unwrap_or(Vec3::ZERO));
    }
    true
}

#[cfg(test)]
#[path = "paste_place_tests.rs"]
mod tests;
