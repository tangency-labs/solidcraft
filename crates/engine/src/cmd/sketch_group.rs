//! Sketch groups (#4069): sets of sketch curves that keep their shape while the set moves, turns
//! and, with scale free, scales as one. See `solidcraft_sketch::SketchGroup`.

use serde_json::{Value, json};
use solidcraft_sketch::{GroupMade, GroupScale};

use super::sketch::edit;
use super::{CommandSpec, in_sketch};
use crate::params::{bad, string_list};
use crate::schema::sketch_group::{
    GroupCloseParams, GroupCloseResult, GroupOpenParams, GroupOpenResult, GroupParams, GroupPropertiesParams, GroupResult, SCALE_MESSAGE,
    UngroupParams, UngroupResult, scale_of,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session};

const GROUP_CONTRACT: TypedContract<GroupParams> = TypedContract::new();
const UNGROUP_CONTRACT: TypedContract<UngroupParams> = TypedContract::new();
const EDIT_CONTRACT: TypedContract<GroupPropertiesParams> = TypedContract::new();
const OPEN_CONTRACT: TypedContract<GroupOpenParams> = TypedContract::new();
const CLOSE_CONTRACT: TypedContract<GroupCloseParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sketch.group.make", "Make Group", crate::checked!("sketch.group.make", make_group))
        .in_sketch_part()
        .at("SKETCH", "MODIFY")
        .icon("c_group")
        .enabled(in_sketch)
        .from_selection(from_selection)
        .contract(&GROUP_CONTRACT)
        .output(output_schema_for::<GroupResult>)
        .params(concat!(
            "curves: [ids] (from the selection: its curves, and a selected point as the origin; naming any curve of a text or sketch pattern includes the whole text or pattern); scale?: fixed|free (default fixed: the group keeps its size, 3 degrees of freedom; free: its proportions, one length dimension sets its size, 4); origin?: point id the group origin goes on (default the curves' bounding-box centre); name? (at most 200 characters); show_constraints?: bool (default false: while the group is closed, the constraints and dimensions it holds are hidden). The curves keep their shape relative to each other and move as one; a construction line is added as the group's axis, from its origin along sketch +X: place the group with a coincident on the origin and turn it with parallel or an angle on the axis. Nothing moves. The constraints wholly inside the curves are held (kept, not solved) until Ungroup. Refused: curves in another group, projected curves, text on a path without its path, offset outputs. Returns group, axis, origin, held, dof",
            sketch_target_doc!(),
        )),
    CommandSpec::new("sketch.group.ungroup", "Ungroup", crate::checked!("sketch.group.ungroup", ungroup))
        .in_sketch_part()
        .icon("c_group")
        .enabled(in_sketch)
        .contract(&UNGROUP_CONTRACT)
        .output(output_schema_for::<UngroupResult>)
        .params(concat!("group: id. Turns the group back into plain geometry, its axis staying as a plain construction line. Its held constraints that hold where the geometry is now drive again (a free group's dimensions that are plain numbers scale with it first); the others (a turned group's horizontals, a resized group's dimensions driven by parameters) are removed. Returns curves (the former members), restored and dropped (constraint ids)", sketch_target_doc!())),
    CommandSpec::new("sketch.group.properties", "Group Properties", crate::checked!("sketch.group.properties", edit_group))
        .in_sketch_part()
        .icon("c_group")
        .enabled(in_sketch)
        .contract(&EDIT_CONTRACT)
        .output(output_schema_for::<GroupResult>)
        .params(concat!("group: id; scale?: fixed|free; name? (empty removes it); add?: [curve ids]; remove?: [member ids]; show_constraints?: bool (draw the constraints and dimensions the group holds while it is closed, faded; default as it is, and hidden on a new group). Captures the group's shape again from where its curves are now; held constraints no longer inside it are released as Ungroup releases them (`dropped` lists those removed). Refused while the group is open (sketch.group.open), except show_constraints given alone, which changes nothing else. Returns as sketch.group.make", sketch_target_doc!())),
    CommandSpec::new("sketch.group.open", "Edit Group Contents", crate::checked!("sketch.group.open", open_group))
        .in_sketch_part()
        .icon("c_group")
        .enabled(in_sketch)
        .contract(&OPEN_CONTRACT)
        .output(output_schema_for::<GroupOpenResult>)
        .params("group: id. Opens the group to edit its curves in place, without ungrouping it: the group stays where it is (its axis, and everything outside the group, is held where it is while it is open), the constraints it held drive again (those that no longer hold where the geometry is, as after a turn or a resize, are removed: `dropped`), and its curves can be trimmed, filleted, dimensioned, dragged one by one, deleted, and drawn to. One group is open at a time: another open group is closed first (`closed`). Finishing the sketch closes it. Returns group, restored, dropped, closed?; sketch?: id or name (default: the sketch being edited). A group stays open only while its sketch is edited, so `sketch` must be the sketch being edited: edit that sketch first"),
    CommandSpec::new("sketch.group.close", "Close Group", crate::checked!("sketch.group.close", close_group))
        .in_sketch_part()
        .icon("c_group")
        .enabled(in_sketch)
        .contract(&CLOSE_CONTRACT)
        .output(output_schema_for::<GroupCloseResult>)
        .params(concat!("group?: id (default the sketch's open group). Captures the open group's new shape into the same group, relative to its axis, which did not move: the curves drawn while it was open join it (`added`; projected curves, offset outputs, patterns spanning outside the group and text on a path outside the group stay outside: `left_out`), and the constraints wholly inside it are held again. Constraints from outside onto its axis or its points stay as they are. A group left with no curve goes with its axis (`removed`). Returns group, held, added, left_out?, removed?, dof", sketch_target_doc!())),
];

/// Make Group's parameters from the session's selection: its sketch curves (including curves of
/// selected active-sketch profiles, such as text letters), and a selected point as the origin.
fn from_selection(s: &Session) -> Option<Value> {
    let receiver = if s.sheet_sketching() { s.active_sheet_sketch.as_ref().map(|entry| entry.sketch) } else { super::sketch_store::active(s) };
    let receiver_id = receiver?;
    let (mut curves, mut origin) = (Vec::new(), None);
    for sel in &s.selection {
        match sel {
            Sel::SketchCurve { id, sketch } if sketch.is_none() || *sketch == receiver => {
                if !curves.contains(id) {
                    curves.push(id.clone());
                }
            }
            Sel::Profile { sketch, index } if !s.sheet_sketching() && *sketch == receiver_id => {
                let ids = s.model.state().sketch(*sketch)?.profiles.get(*index)?.curve_ids();
                for id in ids {
                    if !curves.contains(&id) {
                        curves.push(id);
                    }
                }
            }
            Sel::SketchPoint { id } if origin.is_none() => origin = Some(id.clone()),
            _ => return None,
        }
    }
    if curves.is_empty() {
        return None;
    }
    Some(match origin {
        Some(o) => json!({"curves": curves, "origin": o}),
        None => json!({"curves": curves}),
    })
}

fn scale_param(cmd: &str, p: &Value) -> Result<Option<GroupScale>> {
    match p.get("scale") {
        None | Some(Value::Null) => Ok(None),
        Some(v) => scale_of(v).map(Some).ok_or_else(|| bad(cmd, format!("`scale` {SCALE_MESSAGE}"))),
    }
}

/// `show_constraints`, refused when it is not true or false.
fn show_param(cmd: &str, p: &Value) -> Result<Option<bool>> {
    match p.get("show_constraints") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(cmd, "`show_constraints` must be true or false")),
    }
}

/// An optional text parameter, refused when it is not text.
fn text_param<'a>(cmd: &str, p: &'a Value, key: &str) -> Result<Option<&'a str>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) => Ok(Some(t)),
        Some(_) => Err(bad(cmd, format!("`{key}` must be text"))),
    }
}

fn group_id<'a>(cmd: &str, p: &'a Value) -> Result<&'a str> {
    text_param(cmd, p, "group")?.ok_or_else(|| bad(cmd, "`group` is required"))
}

fn reply(cmd: &str, value: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| bad(cmd, e.to_string()))
}

fn group_reply(cmd: &str, made: GroupMade, dropped: Vec<String>, info: Value) -> Result<Value> {
    let dof = info.get("dof").and_then(Value::as_u64).map_or(0, |d| d as usize);
    reply(
        cmd,
        GroupResult {
            group: made.group,
            axis: made.axis,
            origin: made.origin,
            held: made.held,
            dropped,
            dof,
            sketch: info,
            param_warnings: Vec::new(),
        },
    )
}

fn make_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.group.make";
    let curves = string_list(cmd, p, "curves")?;
    if curves.is_empty() {
        return Err(bad(cmd, "`curves` must name the curves of the group"));
    }
    let scale = scale_param(cmd, p)?.unwrap_or_default();
    let origin = text_param(cmd, p, "origin")?;
    let name = text_param(cmd, p, "name")?.map(str::to_string);
    let show = show_param(cmd, p)?.unwrap_or(false);
    let (made, info) = edit(s, p, cmd, true, |sk, _| {
        let at = origin.map(|o| sk.resolve_point(o).ok_or_else(|| bad(cmd, format!("unknown point `{o}`")))).transpose()?;
        let made = sk.make_group(&curves, scale, at, name).map_err(|e| bad(cmd, e.to_string()))?;
        if show {
            sk.set_group_show_held(&made.group, true).map_err(|e| bad(cmd, e.to_string()))?;
        }
        Ok(made)
    })?;
    group_reply(cmd, made, Vec::new(), info)
}

fn ungroup(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.group.ungroup";
    let group = group_id(cmd, p)?;
    let model_edit = !s.sheet_sketching();
    let ((curves, released), info) = edit(s, p, cmd, true, |sk, doc| {
        if !sk.groups.iter().any(|b| b.id == group) {
            return Err(bad(cmd, format!("unknown sketch group `{group}`")));
        }
        let out = sk.ungroup(group).map_err(|e| bad(cmd, e.to_string()))?;
        if model_edit {
            doc.prune_model_params();
        }
        Ok(out)
    })?;
    if model_edit {
        s.doc_mut().prune_model_params();
    }
    reply(cmd, UngroupResult { curves, restored: released.restored, dropped: released.dropped, sketch: info, param_warnings: Vec::new() })
}

fn edit_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.group.properties";
    let group = group_id(cmd, p)?;
    let scale = scale_param(cmd, p)?;
    let name = text_param(cmd, p, "name")?.map(|n| Some(n.to_string()));
    let add = string_list(cmd, p, "add")?;
    let remove = string_list(cmd, p, "remove")?;
    let show = show_param(cmd, p)?;
    let only_show = show.is_some() && scale.is_none() && name.is_none() && add.is_empty() && remove.is_empty();
    let model_edit = !s.sheet_sketching();
    let ((made, released), info) = edit(s, p, cmd, true, |sk, doc| {
        if !sk.groups.iter().any(|b| b.id == group) {
            return Err(bad(cmd, format!("unknown sketch group `{group}`")));
        }
        let out = match show {
            Some(show) if only_show => (sk.set_group_show_held(group, show).map_err(|e| bad(cmd, e.to_string()))?, Default::default()),
            _ => {
                let out = sk.edit_group(group, scale, name, &add, &remove).map_err(|e| bad(cmd, e.to_string()))?;
                if let Some(show) = show {
                    sk.set_group_show_held(group, show).map_err(|e| bad(cmd, e.to_string()))?;
                }
                out
            }
        };
        if model_edit {
            doc.prune_model_params();
        }
        Ok(out)
    })?;
    if model_edit {
        s.doc_mut().prune_model_params();
    }
    group_reply(cmd, made, released.dropped, info)
}

fn open_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.group.open";
    let group = group_id(cmd, p)?;
    let model_edit = !s.sheet_sketching();
    // A group stays open only while its sketch is edited.
    if model_edit && super::sketch_store::active(s) != Some(super::sketch_store::target(s, p, cmd)?) {
        return Err(bad(cmd, "Edit Group Contents opens a group of the sketch being edited: edit that sketch first"));
    }
    let ((released, closed), info) = edit(s, p, cmd, true, |sk, doc| {
        if !sk.groups.iter().any(|b| b.id == group) {
            return Err(bad(cmd, format!("unknown sketch group `{group}`")));
        }
        let out = sk.open_group(group).map_err(|e| bad(cmd, e.to_string()))?;
        if model_edit {
            doc.prune_model_params();
        }
        Ok(out)
    })?;
    if model_edit {
        s.doc_mut().prune_model_params();
    }
    reply(
        cmd,
        GroupOpenResult {
            group: group.to_string(),
            restored: released.restored,
            dropped: released.dropped,
            closed,
            sketch: info,
            param_warnings: Vec::new(),
        },
    )
}

fn close_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.group.close";
    let given = text_param(cmd, p, "group")?.map(str::to_string);
    let model_edit = !s.sheet_sketching();
    let ((group, closed), info) = edit(s, p, cmd, false, |sk, doc| {
        let group = match given {
            Some(b) if sk.groups.iter().any(|k| k.id == b) => b,
            Some(b) => return Err(bad(cmd, format!("unknown sketch group `{b}`"))),
            None => sk.open_group_now().map(|b| b.id.clone()).ok_or_else(|| bad(cmd, "no group of the sketch is open"))?,
        };
        let closed = sk.close_group(&group).map_err(|e| bad(cmd, e.to_string()))?;
        if model_edit {
            doc.prune_model_params();
        }
        Ok((group, closed))
    })?;
    if model_edit {
        s.doc_mut().prune_model_params();
    }
    let dof = info.get("dof").and_then(Value::as_u64).map_or(0, |d| d as usize);
    reply(
        cmd,
        GroupCloseResult {
            group,
            removed: closed.made.is_none(),
            held: closed.made.map(|m| m.held).unwrap_or_default(),
            added: closed.added,
            left_out: closed.left_out,
            dof,
            sketch: info,
            param_warnings: Vec::new(),
        },
    )
}

/// Close open groups in every model sketch of `doc`, returning `false` without mutating any
/// sketch if an open patterned seed group fails to close and propagate its copies. Used when
/// normalizing retained redo snapshots on Finish Sketch so an unpropagatable redo step cannot
/// be rewritten into a detached seed.
pub(crate) fn try_close_open_groups(doc: &mut solidcraft_doc::Document) -> bool {
    let ids: Vec<u64> = doc
        .features
        .iter()
        .filter(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Sketch { sketch, .. } if sketch.open_group_now().is_some()))
        .map(|f| f.id)
        .collect();
    if ids.is_empty() {
        return true;
    }
    let mut staged = Vec::with_capacity(ids.len());
    for id in ids {
        let Ok(sk) = super::sketch_store::read(doc, id) else { continue };
        let mut next = sk.clone();
        if let Some(open) = next.open_group_now()
            && !next.patterns_of_seed_group(&open.id).is_empty()
        {
            let gid = open.id.clone();
            if next.close_group(&gid).is_err() {
                return false;
            }
        }
        next.close_open_groups();
        staged.push((id, next));
    }
    for (id, sk) in staged {
        let _ = super::sketch_store::write(doc, id, sk);
    }
    true
}

/// Close every group open in the design's model sketches, in place (not an undo step of its
/// own): leaving a sketch closes its open group.
pub(crate) fn close_open_groups(doc: &mut solidcraft_doc::Document) {
    let open: Vec<u64> = doc
        .features
        .iter()
        .filter(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Sketch { sketch, .. } if sketch.open_group_now().is_some()))
        .map(|f| f.id)
        .collect();
    for id in open {
        close_in(doc, id);
    }
}

/// Close the open group of the sketch being edited, as leaving the sketch does. When the open
/// group is a seed of a sketch pattern, propagate any close/copy-sync error so Finish Sketch
/// (and Finish with AutoConstrain) leaves the sketch open for retry instead of silently dropping
/// the seed group.
pub(crate) fn close_on_leaving_checked(s: &mut Session, cmd: &str) -> Result<()> {
    if s.sheet_sketching() {
        let entry = super::sketch_store::sheet_target(s, &Value::Null, cmd)?;
        let Some((gid, label)) = s.drawing(cmd).ok().and_then(|d| d.sheet_sketch(entry.sketch)).and_then(|r| {
            let open = r.sketch.open_group_now()?;
            (!r.sketch.patterns_of_seed_group(&open.id).is_empty()).then(|| (open.id.clone(), open.label().to_string()))
        }) else {
            return Ok(());
        };
        return s.edit_drawing(cmd, |drawing| {
            let Some(record) = drawing.sketches.iter_mut().find(|r| r.id == entry.sketch) else { return Ok(()) };
            let mut sk = record.sketch.clone();
            sk.close_group(&gid).map_err(|e| bad(cmd, format!("cannot close group {label}: {e}")))?;
            std::sync::Arc::make_mut(record).sketch = sk;
            Ok(())
        });
    }
    let Some(id) = super::sketch_store::active(s) else { return Ok(()) };
    let Ok(current) = super::sketch_store::read(&s.doc, id) else { return Ok(()) };
    let Some(open) = current.open_group_now() else { return Ok(()) };
    if !current.patterns_of_seed_group(&open.id).is_empty() {
        let gid = open.id.clone();
        let mut sk = current.clone();
        sk.close_group(&gid).map_err(|e| bad(cmd, format!("cannot close group {}: {e}", open.label())))?;
        let mut doc = (*s.doc).clone();
        super::sketch_store::write(&mut doc, id, sk)?;
        s.set_doc(doc);
        return Ok(());
    }
    close_on_leaving(s);
    Ok(())
}

/// Close the open group of the sketch being edited, as leaving the sketch does.
pub(crate) fn close_on_leaving(s: &mut Session) {
    let Some(id) = super::sketch_store::active(s) else { return };
    if !super::sketch_store::read(&s.doc, id).is_ok_and(|sk| sk.open_group_now().is_some()) {
        return;
    }
    let mut doc = (*s.doc).clone();
    if close_in(&mut doc, id) {
        s.set_doc(doc);
    }
}

/// Close the open groups of model sketch `id` in `doc`; false when there is no such sketch.
fn close_in(doc: &mut solidcraft_doc::Document, id: u64) -> bool {
    let Ok(sk) = super::sketch_store::read(doc, id) else { return false };
    let mut sk = sk.clone();
    sk.close_open_groups();
    super::sketch_store::write(doc, id, sk).is_ok()
}

/// What an edit of a sketch with groups must not do, checked from the sketch as it was before the
/// edit: add (or make driving) a constraint wholly inside a closed group, and, while a group is
/// open, change anything outside it.
pub(super) struct GroupGuard {
    pre: std::collections::HashSet<String>,
    was_driven: std::collections::HashSet<String>,
    /// The sketch before the edit, while a group is open in it.
    open: Option<solidcraft_sketch::Sketch>,
}

impl GroupGuard {
    /// The guard for an edit of `sk`; none when it has no group.
    pub(super) fn new(sk: &solidcraft_sketch::Sketch) -> Option<GroupGuard> {
        if sk.groups.is_empty() {
            return None;
        }
        Some(GroupGuard {
            pre: sk.constraints.iter().map(|c| c.id.clone()).collect(),
            was_driven: sk.constraints.iter().filter(|c| c.driven).map(|c| c.id.clone()).collect(),
            open: sk.open_group_now().is_some().then(|| sk.clone()),
        })
    }

    /// Refuse what the edit that made `sk` did against its groups.
    pub(super) fn check(&self, sk: &solidcraft_sketch::Sketch, cmd: &str) -> Result<()> {
        if let Some(before) = &self.open
            && let Some(id) = sk.outside_change(before)
        {
            let group = before.open_group_now().map(|b| b.label().to_string()).unwrap_or_default();
            return Err(bad(cmd, format!("`{id}` is outside group {group}, which is open for editing its contents: close the group first")));
        }
        let changed: Vec<&solidcraft_sketch::Constraint> =
            sk.constraints.iter().filter(|c| !c.driven && (!self.pre.contains(&c.id) || self.was_driven.contains(&c.id))).collect();
        if changed.is_empty() {
            return Ok(());
        }
        match sk.loose_inside_closed(changed) {
            Some((c, group)) => Err(bad(
                cmd,
                format!(
                    "`{c}` would lie wholly inside group {group}, which keeps its shape: open the group with Edit Group Contents to change its shape"
                ),
            )),
            None => Ok(()),
        }
    }
}

/// Refuse a delete that would take the axis of the open group: it holds the group where it is.
pub(super) fn refuse_open_axis(sk: &solidcraft_sketch::Sketch, curves: &[usize], points: &[usize], cmd: &str) -> Result<()> {
    let Some(b) = sk.open_group_now() else { return Ok(()) };
    let axis = sk.curve_index(&b.axis);
    let ends = axis.and_then(|a| sk.curves.get(a)).and_then(|c| c.kind.ends());
    if axis.is_some_and(|a| curves.contains(&a)) || ends.is_some_and(|(o, x)| points.contains(&o) || points.contains(&x)) {
        return Err(bad(
            cmd,
            format!("`{}` is the axis of group {}, which is open for editing its contents: close the group first", b.axis, b.label()),
        ));
    }
    Ok(())
}

/// Close every group left open in a sketch nobody is editing, in place, as part of the command
/// that ran: a sketch's open group lasts only while the sketch is edited, whichever way the edit
/// ended (Finish, Finish with AutoConstrain, a sheet sketch's finish, an undo or redo that left
/// the sketch).
pub(crate) fn close_unedited(s: &mut Session) {
    let active = s.active_sketch;
    let sheet = s.active_sheet_sketch.as_ref().map(|e| (e.drawing, e.sketch));
    let model: Vec<u64> = s
        .doc
        .features
        .iter()
        .filter(|f| {
            Some(f.id) != active && matches!(&f.kind, solidcraft_doc::FeatureKind::Sketch { sketch, .. } if sketch.open_group_now().is_some())
        })
        .map(|f| f.id)
        .collect();
    let drawn = s.doc.drawings.iter().any(|d| d.sketches.iter().any(|r| sheet != Some((d.id, r.id)) && r.sketch.open_group_now().is_some()));
    if model.is_empty() && !drawn {
        return;
    }
    let doc = s.doc_mut();
    for id in model {
        close_in(doc, id);
    }
    if drawn {
        for d in &mut doc.drawings {
            let id = d.id;
            if !d.sketches.iter().any(|r| sheet != Some((id, r.id)) && r.sketch.open_group_now().is_some()) {
                continue;
            }
            for r in &mut std::sync::Arc::make_mut(d).sketches {
                if sheet != Some((id, r.id)) && r.sketch.open_group_now().is_some() {
                    std::sync::Arc::make_mut(r).sketch.close_open_groups();
                }
            }
        }
    }
}

/// Refuse `curves` (ids) that are group members, for a command that changes curves one by one.
pub(super) fn refuse_members(sk: &solidcraft_sketch::Sketch, curves: &[String], cmd: &str) -> Result<()> {
    match curves.iter().find_map(|c| sk.group_refusal(c)) {
        Some(why) => Err(EngineError::BadParams { cmd: cmd.to_string(), msg: why }),
        None => Ok(()),
    }
}

/// Refuse a change to the constraint `id` that a group holds: it does not drive while the group
/// exists.
pub(super) fn refuse_held(sk: &solidcraft_sketch::Sketch, id: &str, cmd: &str) -> Result<()> {
    match sk.holding_group(id) {
        Some(b) => Err(bad(cmd, format!("`{id}` is held by group {}: open the group with Edit Group Contents to change it", b.label()))),
        None => Ok(()),
    }
}

/// Refuse a change to the parameters `names` when one of them drives only dimensions or pattern
/// expressions that groups hold, directly, and nothing else names it: the change would do nothing
/// until the groups are opened with Edit Group Contents or ungrouped.
pub(crate) fn refuse_held_parameters(doc: &solidcraft_doc::Document, names: &[&str], cmd: &str) -> Result<()> {
    for name in names {
        let mut users = doc.features.iter().filter_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Sketch { sketch, .. } => Some(sketch),
            _ => None,
        });
        let names_param = |e: &str| solidcraft_doc::expr::references(e).iter().any(|r| r == name);
        let (mut held, mut free) = (None, false);
        for sk in &mut users {
            for c in sk.constraints.iter().filter(|c| c.param.as_deref() == Some(*name)) {
                match sk.holding_group(&c.id) {
                    Some(b) => held = held.or_else(|| Some((c.id.clone(), b.label().to_string()))),
                    None => free = true,
                }
            }
            for pat in &sk.patterns {
                let reads = pat.count_expression.as_deref().is_some_and(names_param)
                    || pat.expressions.values().any(|e| names_param(e))
                    || pat.kind.row_expressions().any(|e| names_param(e));
                if reads {
                    match sk.group_carrying_pattern(&pat.id) {
                        Some(b) => held = held.or_else(|| Some((pat.id.clone(), b.label().to_string()))),
                        None => free = true,
                    }
                }
            }
            // Active, unheld sketch point expressions, live text expressions, equation curves,
            // and 3D wire dimensions/coordinates also read parameters directly (outside
            // `doc.all_param_exprs()`).
            if !free {
                let held_pts: std::collections::HashSet<&str> =
                    sk.groups.iter().filter(|b| !b.is_open()).flat_map(|b| b.points.iter().map(|(pid, _)| pid.as_str())).collect();
                let held_texts: std::collections::HashSet<&str> =
                    sk.groups.iter().filter(|b| !b.is_open()).flat_map(|b| b.texts.iter().map(|t| t.link.as_str())).collect();
                let free_point = sk.points.iter().any(|p| {
                    !held_pts.contains(p.id.as_str())
                        && p.exprs.as_deref().is_some_and(|e| e.x.as_deref().is_some_and(names_param) || e.y.as_deref().is_some_and(names_param))
                });
                let free_text = sk.links.iter().any(|l| {
                    let solidcraft_sketch::LinkSource::Text { exprs, .. } = &l.source else { return false };
                    let live_words =
                        exprs.text.as_deref().is_some_and(|t| names_param(t) || solidcraft_doc::text_params::references(t).iter().any(|r| r == name))
                            || exprs.line_spacing.as_deref().is_some_and(names_param);
                    let live_pose = !held_texts.contains(l.id.as_str())
                        && [&exprs.x, &exprs.y, &exprs.height, &exprs.angle, &exprs.letter_spacing].into_iter().flatten().any(|e| names_param(e));
                    live_words || live_pose
                });
                let free_eq = sk.equations.iter().any(|eq| eq.list().into_iter().any(|(_, e)| names_param(e)));
                let free_wire = sk.wire_constraints.iter().any(|c| c.param.as_deref() == Some(*name))
                    || sk.wire_point_exprs().into_iter().any(|(_, e)| names_param(e));
                if free_point || free_text || free_eq || free_wire {
                    free = true;
                }
            }
        }
        // A sheet dimension or any non-sketch document user (other parameters, non-sketch
        // features, sketch plane placements, rules, joints, canvases, mirrors, welds, BOM
        // quantities, part numbers, occurrences, configuration expressions or motion studies) is a free reader.
        let on_a_sheet = doc
            .drawings
            .iter()
            .flat_map(|d| &d.sketches)
            .any(|r| r.sketch.constraints.iter().any(|c| c.param.as_deref().is_some_and(names_param) && !r.sketch.is_held(&c.id)));
        let sketch_ids: std::collections::HashSet<u64> =
            doc.features.iter().filter_map(|f| matches!(&f.kind, solidcraft_doc::FeatureKind::Sketch { .. }).then_some(f.id)).collect();
        let used_outside_sketch = doc.param_readers(name).into_iter().any(|u| match u {
            solidcraft_doc::ParamUser::Dimension { .. } => false,
            solidcraft_doc::ParamUser::Feature { feature, input, .. } => !sketch_ids.contains(&feature) || input == "Position" || input == "Axis",
            _ => true,
        });
        let named_elsewhere = on_a_sheet || used_outside_sketch;
        if let (Some((id, group)), false, false) = (held, free, named_elsewhere) {
            return Err(bad(
                cmd,
                format!("`{name}` drives only `{id}`, which group {group} holds: open the group with Edit Group Contents to change it"),
            ));
        }
    }
    Ok(())
}
