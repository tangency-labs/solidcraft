//! The retained piece of a Split Body is chosen from the evaluated plane partition.
use super::tool_body::{ToolBody, render};
use super::{Dialog, Kind, plane_sel, plane_value, pt, sels};
use crate::SolveApp;
use crate::selection::{AXES, CURVES, FACES, PLANES, SelInput};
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
    fixed_planes: Vec<(Sel, Value)>,
}

fn plane_input(trim: bool) -> SelInput {
    if trim { SelInput::new(PLANES_LABEL, PLANES, true) } else { SelInput::new(SPLITTING_TOOL, PLANES | FACES | AXES | CURVES, false) }
}

fn setup(s: &Session, d: &Dialog) -> Result<Value, String> {
    let Some(Sel::Body { name: body }) = sels(d, 0).first() else { return Err(tr!("ui.split_body.trim.body_required").to_string()) };
    let planes: Vec<_> = sels(d, 1)
        .iter()
        .map(|sel| d.split_trim.fixed_planes.iter().find(|(pick, _)| pick == sel).map(|(_, p)| p.clone()).or_else(|| plane_value(s, Some(sel))))
        .collect::<Option<_>>()
        .ok_or_else(|| tr!("ui.split_body.trim.planes_required").to_string())?;
    if planes.is_empty() || d.inputs.get(1).is_none_or(|input| input.label != PLANES_LABEL) {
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
        input.multi = next.multi;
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

pub(super) fn restore(s: &Session, d: &mut Dialog, component: u64, trim: &PlaneTrim) {
    d.kind = Kind::Split { sheet: 0, trim: true };
    let mut input = plane_input(true);
    let frame = super::feature_frame(s, component);
    for (index, plane) in trim.planes.iter().enumerate() {
        let fixed = match plane {
            PlaneRef::Custom { plane } => Some(json!({
                "origin": pt(solidcraft_engine::doc::apply_point(&frame, plane.origin)),
                "x_dir": pt(solidcraft_engine::doc::apply_vector(&frame, plane.x)),
                "y_dir": pt(solidcraft_engine::doc::apply_vector(&frame, plane.y))
            })),
            PlaneRef::Placed { origin, x_dir, y_dir } => {
                let mut origin = origin.clone();
                if !solidcraft_engine::doc::is_identity(&frame) {
                    solidcraft_engine::doc::map_point_expr(&frame, &mut origin);
                }
                Some(json!({
                    "origin": origin,
                    "x_dir": pt(solidcraft_engine::doc::apply_vector(&frame, *x_dir)),
                    "y_dir": pt(solidcraft_engine::doc::apply_vector(&frame, *y_dir))
                }))
            }
            _ => None,
        };
        let pick = match plane {
            PlaneRef::Datum { datum } => Some(Sel::Plane { name: datum.key(), feature: None }),
            _ if fixed.is_some() => {
                Some(Sel::Plane { name: tr!("ui.split_body.trim.fixed_plane", number = &(index + 1).to_string()), feature: None })
            }
            _ => plane_sel(s, plane),
        };
        if let Some(pick) = pick {
            if let Some(value) = fixed {
                d.split_trim.fixed_planes.push((pick.clone(), value));
            }
            input.items.push(pick);
        }
    }
    if let Some(tool) = d.inputs.get_mut(1) {
        d.mode_drafts.replace_pick(tool, input.label, input.accept);
        *tool = input;
    }
    if sels(d, 1).len() == trim.planes.len() {
        d.split_trim.source = setup(s, d).ok().map(|args| (s.revision, args));
        d.split_trim.choice = trim.keep_piece.clone();
    }
}
