//! Complete tool bodies. A host supplies geometry picks and presents the borrowed field tree.
//! Controllers bind the draft and consume intent. Only the desktop adapter has a widget context.

use super::{Dialog, Kind, Sel, SelInput, Session, tool_definitions};
use crate::SolveApp;
use crate::dialogs_sheet::{self, Sm};
use solidcraft_panel_layout::form::Field;

pub trait ToolBody {
    fn picks(&mut self, picks: Picks<'_>);
    fn fields(&mut self, fields: Vec<Field<'_>>);
}

/// The command's geometry roles and current selections. Picks pass through the same controller
/// used for viewport input, so hosts share its validation and selection transitions.
pub struct Picks<'a> {
    pub(super) dialog: &'a mut Dialog,
    pub(super) session: &'a Session,
}

impl Picks<'_> {
    pub fn inputs(&self) -> &[SelInput] {
        &self.dialog.inputs
    }

    /// Offer a selection to a role. Returns false if the role is absent or rejects that kind.
    pub fn choose(&mut self, role: usize, selection: Sel) -> bool {
        if self.inputs().get(role).is_none_or(|input| input.rejects(&selection)) {
            return false;
        }
        self.dialog.active = role;
        self.dialog.pick(self.session, selection);
        true
    }

    /// Clear a role and make it wait for its next pick.
    pub fn clear(&mut self, role: usize) -> bool {
        if role >= self.inputs().len() {
            return false;
        }
        super::clear_input(self.dialog, role);
        true
    }

    /// Move a selected reference while retaining the identity and drafts attached to it.
    pub fn reorder(&mut self, role: usize, from: usize, to: usize) -> bool {
        let Some(input) = self.dialog.inputs.get_mut(role).filter(|input| input.multi) else { return false };
        if from >= input.items.len() || to >= input.items.len() {
            return false;
        }
        let selection = input.items.remove(from);
        input.items.insert(to, selection);
        true
    }
}

/// Describe one supported command body in its entirety. Picks come first because they determine
/// the draft fields for this pass. Each tool presents its fields in a single tree.
pub fn describe(app: &mut SolveApp, d: &mut Dialog, host: &mut impl ToolBody) -> bool {
    if !matches!(
        d.kind,
        Kind::Dome { .. } | Kind::Pipe { .. } | Kind::Scale { .. } | Kind::CapturePosition(_) | Kind::Part(_) | Kind::Sheet(Sm::Flange { .. })
    ) {
        return false;
    }
    host.picks(Picks { dialog: d, session: &app.session });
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
        _ => {
            let Some(fields) = tool_definitions::fields(d) else { return false };
            host.fields(fields);
        }
    }
    true
}
