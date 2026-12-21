//! The retained piece of a Split Body is chosen from the evaluated plane partition.
use super::tool_body::{ToolBody, render};
use super::{Dialog, Kind, plane_sel, plane_value, sels};
use crate::SolveApp;
use crate::selection::{AXES, BODIES, CURVES, FACES, FEATURES, PLANES, SelInput};
use crate::tool_form::Field;
use serde_json::{Value, json};
use solidcraft_engine::doc::{PlaneRef, PlaneTrim, PlaneTrimPiece};
use solidcraft_engine::{Sel, Session};

pub(super) const SPLITTING_TOOL: &str = "Splitting tool";
const PLANES_LABEL: &str = "ui.split_body.trim.planes";

#[derive(Clone, Debug, Default)]
pub(super) struct Draft {
    source: Option<(u64, Value)>,
    choices: Vec<(String, PlaneTrimPiece)>,
    choice: Option<PlaneTrimPiece>,
    saved_planes: Vec<(Sel, usize)>,
    original_order: Vec<Sel>,
}

/// Outside trim mode a whole surface body is a tool too, picked in the browser or with the body filter.
pub(super) fn plane_input(trim: bool) -> SelInput {
    if trim {
        SelInput::new(PLANES_LABEL, PLANES, true)
    } else {
        SelInput::new(SPLITTING_TOOL, PLANES | FACES | BODIES | AXES | CURVES | FEATURES, false)
    }
}

/// The picks that cut together in one feature: planes, or curves of one sketch (#28993).
pub(super) fn cuts_with(tool: &Sel, sel: &Sel) -> bool {
    match (tool, sel) {
        (Sel::Plane { .. }, Sel::Plane { .. }) => true,
        (Sel::SketchCurve { sketch: a, .. }, Sel::SketchCurve { sketch: b, .. }) => a == b,
        _ => false,
    }
}

/// The pick a box is for: a sketch curve, which a box around it finds after the faces of the body,
/// and one that joins the curves already in, when adding; else the first.
pub(super) fn boxed_tool(input: Option<&SelInput>, sels: &[Sel], add: bool) -> Option<Sel> {
    let held = input.and_then(|input| input.items.first()).filter(|_| add);
    let curves = || sels.iter().filter(|sel| matches!(sel, Sel::SketchCurve { .. }));
    held.and_then(|tool| curves().find(|sel| cuts_with(tool, sel))).or_else(|| curves().next()).or(sels.first()).cloned()
}

/// Preselection and the add modifier can turn one plane or curve into a list.
pub(super) fn adds_tool(kind: &Kind, input: &SelInput, sel: &Sel) -> bool {
    matches!(kind, Kind::Split { trim: false, .. }) && input.label == SPLITTING_TOOL && input.items.first().is_some_and(|tool| cuts_with(tool, sel))
}

/// A plain pick replaces a single tool. Once a list of planes is open, only plane picks join it.
/// Curves of one sketch add up from the first, as in Split Face's tool.
pub(super) fn prepare_tool_pick(d: &mut Dialog, sel: &Sel) {
    if d.active != 1 || !matches!(d.kind, Kind::Split { trim: false, .. }) {
        return;
    }
    if let Some(input) = d.inputs.get_mut(1) {
        let list = input.multi && !input.items.is_empty() || matches!(sel, Sel::SketchCurve { .. });
        input.multi = list && input.items.iter().all(|tool| cuts_with(tool, sel));
    }
    d.extra.remove("split_tool_mode");
}

/// Keep a saved plane partition when editing its plane list, including if just one plane remains.
pub(super) fn uses_partition(d: &Dialog) -> bool {
    let tools = sels(d, 1);
    !tools.is_empty() && tools.iter().all(|tool| matches!(tool, Sel::Plane { .. })) && (tools.len() > 1 || !d.split_trim.original_order.is_empty())
}

pub(super) fn setup(s: &Session, d: &Dialog) -> Result<Value, String> {
    let Some(Sel::Body { name: body }) = sels(d, 0).first() else { return Err(tr!("ui.split_body.trim.body_required").to_string()) };
    // Output names follow split order. Re-adding the same cuts must not swap the bodies
    // referenced by later features. Keep One Piece has its own ordered side selector.
    let picks = sels(d, 1);
    let original = &d.split_trim.original_order;
    let unchanged = matches!(d.kind, Kind::Split { trim: false, .. })
        && picks.len() == original.len()
        && original.iter().all(|old| picks.iter().filter(|p| *p == old).count() == original.iter().filter(|p| *p == old).count());
    let ordered = if unchanged { original.as_slice() } else { picks };
    let planes: Vec<_> = ordered
        .iter()
        .map(|sel| match d.split_trim.saved_planes.iter().find(|(pick, _)| pick == sel) {
            Some((_, index)) => Some(json!({"saved_plane": index})),
            None => plane_value(s, Some(sel)),
        })
        .collect::<Option<_>>()
        .ok_or_else(|| tr!("ui.split_body.trim.planes_required").to_string())?;
    if planes.is_empty() || matches!(d.kind, Kind::Split { trim: true, .. }) && d.inputs.get(1).is_none_or(|input| input.label != PLANES_LABEL) {
        return Err(tr!("ui.split_body.trim.planes_required").to_string());
    }
    Ok(json!({ "body": body, "trim_planes": planes }))
}

pub(super) fn params(s: &Session, d: &Dialog, preview: bool) -> Result<Value, String> {
    let mut args = setup(s, d)?;
    let same_setup = d.split_trim.source.as_ref().is_some_and(|(revision, source)| *revision == s.revision && source == &args);
    // Keep One Piece replaces the old name selector, including while previewing its candidates.
    args["keep_name_at"] = Value::Null;
    if same_setup
        && (!preview || !d.split_trim.choices.is_empty())
        && let Some(piece) = &d.split_trim.choice
    {
        args["trim_piece"] = json!(piece);
    } else if !preview {
        return Err(tr!("ui.split_body.trim.piece_required").to_string());
    }
    Ok(args)
}

/// Render this before the picks because the mode changes the second pick's role.
pub(super) fn mode(host: &mut impl ToolBody, d: &mut Dialog) {
    let Kind::Split { trim, .. } = &mut d.kind else { return };
    let mut selected = usize::from(*trim);
    let options = [tr!("ui.split_body.trim.keep_all"), tr!("ui.split_body.trim.keep_one")];
    render(host, [Field::choice("split_body_result", tr!("ui.split_body.trim.result"), &mut selected, &options)]);
    if selected == usize::from(*trim) {
        return;
    }
    *trim = selected == 1;
    if let Some(input) = d.inputs.get_mut(1) {
        let next = plane_input(*trim);
        d.mode_drafts.replace_pick(input, next.label, next.accept);
        input.multi = *trim || input.items.len() > 1;
    }
    if !*trim {
        d.split_trim.source = None;
        d.split_trim.choices.clear();
        d.split_trim.choice = None;
    }
    d.error = None;
}

fn synchronize(app: &SolveApp, d: &mut Dialog) -> bool {
    let source = setup(&app.session, d).ok().map(|args| (app.session.revision, args));
    if source != d.split_trim.source {
        d.split_trim.source = source;
        d.split_trim.choices.clear();
        d.split_trim.choice = None;
    }
    if d.split_trim.source.is_none() {
        return false;
    }
    if d.split_trim.choices.is_empty()
        && let Ok(commands) = super::preview_commands(app, d)
        && let Some(pieces) = app.preview.trim_pieces_for(&commands, app.session.revision)
    {
        d.split_trim.choices = pieces.iter().map(|piece| (piece.name.clone(), piece.piece.clone())).collect();
    }
    true
}

pub(super) fn piece_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if !matches!(d.kind, Kind::Split { trim: true, .. }) || !synchronize(app, d) || d.split_trim.choices.is_empty() {
        return;
    }
    let draft = &mut d.split_trim;
    let mut selected = draft
        .choice
        .as_ref()
        .and_then(|piece| {
            draft
                .choices
                .iter()
                .position(|(_, p)| p == piece)
                .or_else(|| draft.choices.iter().position(|(_, p)| p.sides == piece.sides && p.at.is_none()))
        })
        .map_or(0, |index| index + 1);
    let previous = selected;
    let options: Vec<&str> =
        std::iter::once(tr!("ui.split_body.trim.pick_piece")).chain(draft.choices.iter().map(|(name, _)| name.as_str())).collect();
    render(
        host,
        [Field::choice("split_body_piece", tr!("ui.split_body.trim.piece"), &mut selected, &options).with_help(tr!("ui.split_body.trim.piece_help"))],
    );
    if selected != previous {
        draft.choice = selected.checked_sub(1).and_then(|i| draft.choices.get(i)).map(|(_, piece)| piece.clone());
        d.error = None;
    }
}

/// The exact piece corresponding to a world body of this dialog's current split-all preview.
pub(crate) fn preview_piece<'a>(app: &'a SolveApp, name: &str) -> Option<&'a PlaneTrimPiece> {
    let d = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Split { trim: true, .. }))?;
    if app.applying.is_some() || d.awaiting_pick || d.split_trim.choice.is_some() {
        return None;
    }
    let commands = super::preview_commands(app, d).ok()?;
    app.preview.trim_piece_at_body(&commands, app.session.revision, name)
}

pub(crate) fn pick_piece(app: &mut SolveApp, name: &str) -> bool {
    let Some(choice) = preview_piece(app, name).cloned() else { return false };
    let Some(mut d) = app.dialog.take() else { return false };
    synchronize(app, &mut d);
    d.split_trim.choice = Some(choice);
    d.error = None;
    app.dialog = Some(d);
    true
}

pub(super) fn restore(s: &Session, d: &mut Dialog, trim: &PlaneTrim) {
    let keep_one = trim.keep_piece.is_some();
    d.kind = Kind::Split { sheet: 0, trim: keep_one };
    let mut input = plane_input(keep_one);
    for (index, plane) in trim.planes.iter().enumerate() {
        let pick = match plane {
            PlaneRef::Datum { datum } => Some(Sel::Plane { name: datum.key(), feature: None }),
            PlaneRef::Origin { .. } | PlaneRef::Construction { placement: None, .. } => plane_sel(s, plane),
            _ => None,
        };
        // Keep the original index with the row, even if an earlier row is removed.
        input.items.push(pick.unwrap_or_else(|| {
            let row = Sel::Plane { name: tr!("ui.split_body.trim.fixed_plane", number = &(index + 1).to_string()), feature: None };
            d.split_trim.saved_planes.push((row.clone(), index));
            row
        }));
    }
    d.split_trim.original_order.clone_from(&input.items);
    input.multi = keep_one || input.items.len() > 1;
    if let Some(tool) = d.inputs.get_mut(1) {
        d.mode_drafts.replace_pick(tool, input.label, input.accept);
        *tool = input;
    }
    if sels(d, 1).len() == trim.planes.len() {
        d.split_trim.source = setup(s, d).ok().map(|args| (s.revision, args));
        d.split_trim.choice = trim.keep_piece.clone();
    }
}
