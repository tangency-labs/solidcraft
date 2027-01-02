//! The Weld panel's size arrows in the view (W63): one for each size a weld is set by.

use super::{ArrowLine, ArrowLook, drag_arrow_to, format_len, grid_draw_context, second_inks};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::viewport::Proj;
use cad_values::Vec3;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_theme::Tokens;

/// An arrow for each size of the previewed weld that has a box in the panel now and a place in the view: a fillet's
/// throat, its leg, or its two legs, the second in the second arrow colour; a face's height, a depth, a stud's diameter.
/// Each stands where the size is measured from with its head where it ends, so a small one is not drawn past the
/// bead. A drag writes the box, as typing in it does, and only where the size really changes: the preview is built
/// again for a new size alone. While the other side's own weld is edited they are that weld's, on its side.
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog) {
    let Kind::Weld(state) = &mut d.kind else { return };
    let picks = d.inputs.first().map_or(&[][..], |input| &input.items[..]);
    let Some(arrows) = crate::dialogs_weld::size_arrows(state, picks) else { return };
    let point = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let doc = &app.session.doc;
    let (half_height, decimals, grid_ctx) = (app.cam.half_height(), app.preferences.length_decimals, grid_draw_context(app, proj));
    let t = Tokens::get();
    let length_of = |text: &str| crate::length_input::eval(doc, text, ValueKind::Length).ok().filter(|v| v.is_finite() && *v > 0.0);
    for (letter, text) in state.panel.side_edited().arrow_sizes() {
        let Some(arrow) = arrows.iter().find(|arrow| arrow.letter == letter) else { continue };
        let Some(size) = length_of(&text).map(|size| size * arrow.per_size) else { continue };
        let base = point(arrow.base);
        let Some(bs) = proj.to_screen(base) else { continue };
        let name = match letter {
            "a" => "sc_weld_size_a",
            "z1" => "sc_weld_size_z1",
            "z2" => "sc_weld_size_z2",
            "h" => "sc_weld_size_h",
            "s" => "sc_weld_size_s",
            "d" => "sc_weld_size_d",
            _ => "sc_weld_size_z",
        };
        let id = egui::Id::unique(name);
        let line = ArrowLine {
            base,
            bs,
            n: point(arrow.way),
            l: size,
            signed: false,
            clear_px: 0.0,
            keep_clear: false,
            look: ArrowLook::Plain,
            max: None,
            head_on_value: true,
            give_way: None,
            base_dot: false,
            rests: false,
            wall: None,
            step: None,
        };
        let ink = if letter == "z2" { second_inks() } else { [t.manipulator, t.accent] };
        let mut dragged = format_len(doc, size);
        let shown = dragged.clone();
        drag_arrow_to(doc, ui, painter, proj, line, id, half_height, grid_ctx, &[], decimals, &mut dragged, ink);
        if dragged != shown
            && let Some(to) = length_of(&dragged).filter(|to| *to != size)
        {
            let own = state.panel.edits_other();
            let side = if own { state.panel.other.as_deref_mut() } else { Some(&mut state.panel) };
            if let Some(side) = side {
                side.size_dragged(letter, to / arrow.per_size);
            }
        }
        // held: the preview is lit, as for the From/To arrows (W87)
        state.arrow_dragged |= ui.ctx().is_being_dragged(id);
    }
}
