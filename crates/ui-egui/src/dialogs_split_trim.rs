//! The retained piece of a Split Body is chosen from the evaluated plane partition.
use super::tool_body::{ToolBody, render};
use super::{Dialog, Kind, plane_sel, plane_value, sels};
use crate::SolveApp;
use crate::selection::{AXES, BODIES, CURVES, FACES, FEATURES, PLANES, SelInput, SelectionExt};
use crate::tool_form::Field;
use serde_json::{Value, json};
use solidcraft_engine::doc::{FeatureKind, ModelState, PlaneRef, PlaneTrim, PlaneTrimPiece};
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

/// Preselection and the add modifier can turn one plane into a list.
pub(super) fn adds_plane(kind: &Kind, input: &SelInput, sel: &Sel) -> bool {
    matches!(kind, Kind::Split { trim: false, .. })
        && input.label == SPLITTING_TOOL
        && matches!(sel, Sel::Plane { .. })
        && matches!(input.items.first(), Some(Sel::Plane { .. }))
}

/// The body to split. One pick, and the window goes on to the tool; the add key or a box makes it
/// a list, whose bodies the same tool splits (#6422).
pub(super) fn body_input() -> SelInput {
    SelInput::new("Body to split", BODIES, false).tip("ui.split_body.bodies_tip")
}

/// Whether the add key may add `sel` to the bodies to split. A saved split is one body's, and so
/// is Keep One Piece.
pub(super) fn adds_body(d: &Dialog, sel: &Sel) -> bool {
    d.active == 0 && d.editing.is_none() && matches!(d.kind, Kind::Split { trim: false, .. }) && matches!(sel, Sel::Body { .. })
}

/// A box over several bodies picks them all, as the add key does one by one.
pub(super) fn prepare_body_box(d: &mut Dialog, sels: &[Sel], add: bool) {
    let bodies = sels.iter().filter(|sel| adds_body(d, sel)).count();
    if let Some(input) = d.inputs.first_mut()
        && (bodies > 1 || (add && bodies > 0))
    {
        input.multi = true;
    }
}

/// The bodies picked past the first go with the command as `more_bodies`.
pub(super) fn name_more_bodies(d: &Dialog, params: &mut Value) -> Result<(), String> {
    let more: Vec<String> = sels(d, 0).body_names().into_iter().skip(1).collect();
    if more.is_empty() {
        return Ok(());
    }
    if matches!(d.kind, Kind::Split { trim: true, .. }) {
        return Err(tr!("ui.split_body.trim.one_body").to_string());
    }
    params["more_bodies"] = json!(more);
    Ok(())
}

/// A plain pick replaces a single tool. Once a list is open, only plane picks join it.
pub(super) fn prepare_tool_pick(d: &mut Dialog, sel: &Sel) {
    if d.active != 1 || !matches!(d.kind, Kind::Split { trim: false, .. }) {
        return;
    }
    if let Some(input) = d.inputs.get_mut(1) {
        input.multi &= matches!(sel, Sel::Plane { .. });
    }
    d.extra.remove("split_tool_mode");
    d.extra.remove(super::SPLIT_SAVED_PLANE);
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
    let mut params = json!({ "body": body, "trim_planes": planes });
    name_more_bodies(d, &mut params)?;
    Ok(params)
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
    let Kind::Split { trim, .. } = d.kind else { return };
    let mut selected = usize::from(trim);
    let options = [tr!("ui.split_body.trim.keep_all"), tr!("ui.split_body.trim.keep_one")];
    render(host, [Field::choice("split_body_result", tr!("ui.split_body.trim.result"), &mut selected, &options)]);
    if selected != usize::from(trim) {
        set_trim(d, selected == 1);
    }
}

/// Switch between Keep All Pieces and Keep One Piece, each with its own tools. Keep One Piece is
/// about one body: the first of several stays.
pub(crate) fn set_trim(d: &mut Dialog, on: bool) {
    let Kind::Split { trim, .. } = &mut d.kind else { return };
    *trim = on;
    if on && let Some(input) = d.inputs.first_mut() {
        input.items.truncate(1);
        input.multi = false;
    }
    if let Some(input) = d.inputs.get_mut(1) {
        let next = plane_input(on);
        d.mode_drafts.replace_pick(input, next.label, next.accept);
        input.multi = on || input.items.len() > 1;
    }
    if !on {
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
        && let Some(pieces) = app.preview.trim_pieces_for(&commands, app.session.revision).filter(|pieces| !pieces.is_empty())
    {
        let draft = &mut d.split_trim;
        draft.choices = pieces.iter().map(|piece| (piece.name.clone(), piece.piece.clone())).collect();
        // A choice made before there are pieces is the one of the saved split. Its row is the piece the split
        // keeps, and stands for what is saved. If it keeps none of them now, one is to be picked.
        let row = pieces.iter().position(|piece| piece.kept).and_then(|at| draft.choices.get_mut(at));
        draft.choice = draft.choice.take().zip(row).map(|(saved, (_, piece))| {
            piece.clone_from(&saved);
            saved
        });
    }
    true
}

/// The pieces to offer from `all`, the model of the preview `commands` with every piece of split `id`, and the
/// place of the one that an edited split keeps if its choice is left as it is. The saved point can be in another
/// piece by now, so that one is asked for as OK would, with the saved choice sent again.
pub(crate) fn offered(s: &Session, commands: &[(String, Value)], all: &ModelState, id: u64) -> (Vec<(String, PlaneTrimPiece)>, Option<usize>) {
    let listed = all.plane_trim_pieces.get(&id).cloned().unwrap_or_default();
    let Some(FeatureKind::Split { plane_trim: Some(PlaneTrim { keep_piece: Some(saved), .. }), .. }) = s.doc.feature(id).map(|f| &f.kind) else {
        return (listed, None);
    };
    if saved.at.is_none() {
        let place = listed.iter().position(|(_, piece)| piece == saved);
        return (listed, place);
    }
    let mut again = commands.to_vec();
    for params in again.iter_mut().filter_map(|(_, edit)| edit.get_mut("params")?.as_object_mut()) {
        params.insert("trim_piece".into(), json!(saved));
    }
    let made = s.preview(&again).ok();
    let kept = made.as_ref().and_then(|made| match &made.doc.feature(id)?.kind {
        FeatureKind::Split { body, .. } => made.model.result(id).filter(|split| split.error.is_none())?.state.body(body),
        _ => None,
    });
    all.edited_trim_pieces(id, saved, kept).unwrap_or((listed, None))
}

pub(super) fn piece_row(app: &SolveApp, d: &mut Dialog, host: &mut impl ToolBody) {
    if !matches!(d.kind, Kind::Split { trim: true, .. }) || !synchronize(app, d) || d.split_trim.choices.is_empty() {
        return;
    }
    let draft = &mut d.split_trim;
    let mut selected = draft.choice.as_ref().and_then(|piece| draft.choices.iter().position(|(_, p)| p == piece)).map_or(0, |index| index + 1);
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
pub(crate) fn preview_piece<'a>(app: &'a SolveApp, name: &str) -> Option<&'a crate::preview::TrimPiece> {
    let d = app.dialog.as_ref().filter(|d| matches!(d.kind, Kind::Split { trim: true, .. }))?;
    if app.applying.is_some() || d.awaiting_pick || d.split_trim.choice.is_some() {
        return None;
    }
    let commands = super::preview_commands(app, d).ok()?;
    app.preview.trim_piece_at_body(&commands, app.session.revision, name)
}

pub(crate) fn pick_piece(app: &mut SolveApp, name: &str) -> bool {
    let Some(picked) = preview_piece(app, name).map(|piece| piece.name.clone()) else { return false };
    let Some(mut d) = app.dialog.take() else { return false };
    synchronize(app, &mut d);
    let choice = d.split_trim.choices.iter().find(|(name, _)| *name == picked).map(|(_, piece)| piece.clone());
    let found = choice.is_some();
    if found {
        d.split_trim.choice = choice;
        d.error = None;
    }
    app.dialog = Some(d);
    found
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
