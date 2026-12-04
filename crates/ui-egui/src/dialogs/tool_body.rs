//! Complete tool bodies. A host supplies geometry picks and presents the borrowed field tree.
//! Controllers bind the draft and consume intent. Only the desktop adapter has a widget context.

pub(super) mod desktop;
pub(crate) use desktop::{DesktopToolBody, desktop_fields};

use super::{Dialog, Kind, Sel, SelInput, Session};
use crate::SolveApp;
use crate::dialogs_sheet::{self, Sm};
use solidcraft_panel_layout::form::Field;
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

pub(crate) type FieldsSink<'h> = dyn for<'f> FnMut(Vec<Field<'f>>) -> bool + 'h;

pub trait ToolBody {
    fn picks(&mut self, picks: Picks<'_>);
    fn fields(&mut self, fields: Vec<Field<'_>>);

    /// Present a group of bound fields and report its keyboard commit intent.
    fn show<'a>(&mut self, fields: impl IntoIterator<Item = Field<'a>>) -> bool {
        self.fields(fields.into_iter().collect());
        false
    }

    /// Present a disclosure before generating its potentially expensive contents.
    fn expanded(&mut self, id: &str, label: &str, default_open: bool) -> bool {
        let mut expanded = true;
        self.show([Field::content(id, solidcraft_panel_layout::form::Content::Disclosure { label, default_open, expanded: &mut expanded })]);
        expanded
    }

    fn request_repaint(&self) {
        self.request_frame_after(Duration::ZERO);
    }

    fn request_frame_after(&self, _delay: Duration) {}
    fn time_seconds(&self) -> f64 {
        0.0
    }

    fn frame_delta_seconds(&self) -> f64 {
        0.0
    }

    fn font_families(&self) -> Option<Arc<Vec<String>>> {
        None
    }

    fn advance_focus(&mut self, _dialog: &Dialog) {}
    fn clear_focus(&mut self) {}
    fn value_has_focus(&self) -> bool {
        false
    }

    /// The named expression currently owns an uncommitted editing session.
    fn editing_value(&self, _id: &str) -> bool {
        false
    }

    fn focus_last_value_if_no_canvas_boxes(&mut self, _dialog: &mut Dialog) -> bool {
        false
    }

    fn fillet_setback_limit(&self, _session: &Session, _items: &[Sel], _corners: &[super::Vec3], _radius: f64) -> Option<f64> {
        None
    }

    fn separator(&mut self) {}
    fn highlighted<'a>(&mut self, _name: &str, _lit: bool, fields: impl IntoIterator<Item = Field<'a>>) -> bool {
        self.show(fields)
    }

    fn shaft_figure(
        &mut self,
        _target: &str,
        _preview: Option<&solidcraft_engine::cmd::SplinePreview>,
        _view: crate::tool_form::shaft_figure::View,
        _look: &crate::tool_form::shaft_figure::Look<'_>,
    ) {
    }

    /// The Endplate Connector's Apply to N | Remove from N pair: which was clicked.
    fn end_plate_ends(&mut self, labels: [&str; 2], enabled: [bool; 2]) -> [bool; 2] {
        let (mut apply, mut remove) = (false, false);
        let buttons = vec![("end_plate_apply", labels[0], enabled[0], &mut apply), ("end_plate_remove", labels[1], enabled[1], &mut remove)];
        self.show([Field::control("end_plate_ends", solidcraft_panel_layout::form::Control::Actions { buttons })]);
        [apply, remove]
    }

    /// The Endplate Connector's Plates line, folded to `first … last (n)` unless `open`.
    fn end_plate_plates(&mut self, label: &str, names: &[String], _open: &mut bool) {
        self.show([Field::value("end_plate_plates", label, &names.join(", "))]);
    }

    /// The Endplate Connector's Edit Plate… button and plate preview.
    fn end_plate_preview(&mut self, _app: &mut SolveApp, _k: &mut crate::dialogs_end_plate::EndPlate) {}

    fn popup_visible(&mut self, _id: &'static str) {}
    fn start_drag<T: Send + Sync + 'static>(&mut self, _value: T) {}
    fn take_drop<T: Send + Sync + 'static>(&mut self) -> Option<Arc<T>> {
        None
    }

    fn block(&mut self, key: &str, title: &str, _first: bool, body: impl FnOnce(&mut FieldsSink<'_>)) {
        self.show([Field::content(key, solidcraft_panel_layout::form::Content::Caption(title))]);
        body(&mut |fields| self.show(fields));
    }
}

pub(crate) fn render<'a>(host: &mut impl ToolBody, fields: impl IntoIterator<Item = Field<'a>>) -> bool {
    host.show(fields)
}

/// The command's geometry roles and current selections. Picks pass through the same controller
/// used for viewport input, so hosts share its validation and selection transitions.
pub struct Picks<'a> {
    pub(super) dialog: &'a mut Dialog,
    pub(super) session: &'a Session,
    pub(super) range: Range<usize>,
    pub(super) layout: PickLayout,
}

#[derive(Clone, Copy)]
pub(crate) enum PickLayout {
    Inline,
    Group,
    Scroll { visible_rows: f32 },
    Highlighted(&'static str),
}

impl Picks<'_> {
    pub fn roles(&self) -> Range<usize> {
        let end = self.range.end.min(self.dialog.inputs.len());
        self.range.start.min(end)..end
    }

    pub fn inputs(&self) -> &[SelInput] {
        &self.dialog.inputs[self.roles()]
    }

    /// Offer a selection to a role. Returns false if the role is absent or rejects that kind.
    pub fn choose(&mut self, role: usize, selection: Sel) -> bool {
        if !self.roles().contains(&role) || self.dialog.inputs.get(role).is_none_or(|input| input.rejects(&selection)) {
            return false;
        }
        self.dialog.active = role;
        self.dialog.pick(self.session, selection);
        true
    }

    /// Clear a role and make it wait for its next pick.
    pub fn clear(&mut self, role: usize) -> bool {
        if !self.roles().contains(&role) {
            return false;
        }
        super::clear_input(self.dialog, role);
        true
    }

    /// Move a selected reference while retaining the identity and drafts attached to it.
    pub fn reorder(&mut self, role: usize, from: usize, to: usize) -> bool {
        if !self.roles().contains(&role) {
            return false;
        }
        let Some(input) = self.dialog.inputs.get_mut(role).filter(|input| input.multi) else { return false };
        if from >= input.items.len() || to >= input.items.len() {
            return false;
        }
        let selection = input.items.remove(from);
        input.items.insert(to, selection);
        true
    }
}

pub(crate) fn picks_range(host: &mut impl ToolBody, dialog: &mut Dialog, session: &Session, range: Range<usize>, layout: PickLayout) {
    // Target Bodies stays last, and a window other than Extrude draws it under its Operation
    // ([`target_bodies_row`]), never among its own picks.
    let own = if super::targets::row_apart(&dialog.kind) { super::targets::own_inputs_end(&dialog.inputs) } else { dialog.inputs.len() };
    let end = range.end.min(own);
    let start = range.start.min(end);
    host.picks(Picks { dialog, session, range: start..end, layout });
}

/// The Target Bodies row of a window other than Extrude, drawn under its Operation: after the
/// window's own rows, or among them where rows follow Operation (Loft, Sweep). Extrude shows it
/// among its picks.
pub(crate) fn target_bodies_row(host: &mut impl ToolBody, dialog: &mut Dialog, session: &Session) {
    if !super::targets::row_apart(&dialog.kind) {
        return;
    }
    if let Some(at) = dialog.inputs.iter().position(|i| i.label == super::targets::TARGETS) {
        host.picks(Picks { dialog, session, range: at..at + 1, layout: PickLayout::Inline });
    }
}

/// Present an active command's complete body. A producer may emit dependent groups in sequence
/// so today's input event can update the valid choices and the command in the same frame.
pub fn describe(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    crate::hole_presets::rows(host, d, &mut app.preferences.hole_presets, &app.session.doc);
    let can_export = !app.preferences.personal_sheet_rules.is_empty();
    crate::sheet_rule_library::rows(host, d, &app.session.doc, can_export);
    crate::personal_sheet_rules::rows(host, d, &mut app.preferences.personal_sheet_rules, &app.session.doc);
    if matches!(d.kind, Kind::Weld(_)) {
        crate::dialogs_weld::rows(app, d, host);
        return false;
    }
    if !matches!(d.kind, Kind::CapturePosition(_) | Kind::Part(_) | Kind::Sheet(Sm::Flange { .. })) {
        return super::dense::describe(app, d, host);
    }
    let range = 0..d.inputs.len();
    picks_range(host, d, &app.session, range, PickLayout::Group);
    host.advance_focus(d);
    match &mut d.kind {
        Kind::CapturePosition(capture) => crate::dialogs_capture::fields(capture, host),
        Kind::Part(part) => crate::dialogs_parts::fields(app, part, &d.inputs, host),
        Kind::Sheet(Sm::Flange { .. }) => {
            dialogs_sheet::discover_flange_corners(app, d);
            if let Kind::Sheet(sheet) = &mut d.kind {
                dialogs_sheet::flange_fields(app, sheet, &d.inputs, host);
                if let Some(edge) = dialogs_sheet::hovered_edge(sheet) {
                    d.list_hover = Some((0, edge.clone()));
                }
            }
        }
        _ => {}
    }
    super::dense::edit_name_row(d, host)
}
