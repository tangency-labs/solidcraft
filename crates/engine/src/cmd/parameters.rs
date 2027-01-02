//! Parameters: Change Parameters (add, edit, rename, delete) and the `parameters.*` commands
//! behind the parameters dialog — list, add, rename, favourite, comment, users, dependency
//! graph, CSV/JSON import and export, expression evaluation and autocomplete.

use std::collections::HashMap;

use serde_json::{Value, json};
use solidcraft_doc::FeatureKind;
use solidcraft_doc::expr::{self, Kind};
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{
    Analysis, ConstraintKind, CurveKind, Hold, Sketch, angle_labels, joints_doubled_back, keep_angle_labels, keep_point_order, keep_sides_at_zero,
    solve_with, turns_a_corner,
};

use super::{CommandSpec, sketch_store};
use crate::params::{bad, bool_, str_};
use crate::schema::parameters::{
    AddedValue, Completion, CompletionKind, DrivenFeature, EvalKind, ExprCompleteParams, ExprCompletions, ExprEvaluateParams, ExprEvaluated,
    ExprEvaluatedBody, FailedFeature, ParamAddParams, ParamAdded, ParamChangeParams, ParamChanged, ParamChangedBody, ParamChangedOne,
    ParamCommentParams, ParamCommented, ParamDeleted, ParamDrivenNamed, ParamExportParams, ParamExportResult, ParamFavoriteParams, ParamFavorited,
    ParamGraphParams, ParamGraphResult, ParamGroupAssign, ParamGroupAssigned, ParamGroupCreate, ParamGroupDelete, ParamGroupDeleted,
    ParamGroupRename, ParamGroupSaved, ParamImportParams, ParamImportResult, ParamJointValueNamed, ParamListParams, ParamListResult, ParamMoveParams,
    ParamMoved, ParamNameDrivenParams, ParamNameJointValueParams, ParamNameParams, ParamRename, ParamRenameParams, ParamRenamed, ParamUsersParams,
    ParamUsersResult, ParameterGroup, ParameterRow, ParameterUser, SwitchedFeature, WarnedFeature,
};
use crate::schema::sketch_modify::LostWithCopy;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ADD_CONTRACT: TypedContract<ParamAddParams> = TypedContract::new();
const RENAME_CONTRACT: TypedContract<ParamRenameParams> = TypedContract::new();
const NAME_CONTRACT: TypedContract<ParamNameParams> = TypedContract::new();
const COMMENT_CONTRACT: TypedContract<ParamCommentParams> = TypedContract::new();
const NAME_DRIVEN_CONTRACT: TypedContract<ParamNameDrivenParams> = TypedContract::new();
const NAME_JOINT_VALUE_CONTRACT: TypedContract<ParamNameJointValueParams> = TypedContract::new();
const FAVORITE_CONTRACT: TypedContract<ParamFavoriteParams> = TypedContract::new();
const MOVE_CONTRACT: TypedContract<ParamMoveParams> = TypedContract::new();
const CHANGE_CONTRACT: TypedContract<ParamChangeParams> = TypedContract::new();
const LIST_CONTRACT: TypedContract<ParamListParams> = TypedContract::new();
const USERS_CONTRACT: TypedContract<ParamUsersParams> = TypedContract::new();
const GRAPH_CONTRACT: TypedContract<ParamGraphParams> = TypedContract::new();
const EXPORT_CONTRACT: TypedContract<ParamExportParams> = TypedContract::new();
const IMPORT_CONTRACT: TypedContract<ParamImportParams> = TypedContract::new();
const EVALUATE_CONTRACT: TypedContract<ExprEvaluateParams> = TypedContract::new();
const COMPLETE_CONTRACT: TypedContract<ExprCompleteParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("parameters.change", "Change Parameters", crate::checked!("parameters.change", change_param))
        .at("SOLID", "MODIFY")
        .icon("params")
        .contract(&CHANGE_CONTRACT)
        .output(output_schema_for::<ParamChanged>)
        .params(
        "name, expression (number or text, including a signed diameter taper ratio such as -1:10 for a two-line sketch angle), value?: another name for expression (read when expression is not given as a number or text), \
         unit?: a unit expressions know (mm, in, deg, kg, mm³, m²…; every one is listed in \
         docs/book/src/guide/parameters.md), \"\" or text (new parameters default to their value's kind's unit, a length the design's units; a \
         sketch dimension keeps the one given, as a user parameter does; for a feature's size it goes with a plain number, and is refused \
         where it would change another expression; a text \
         parameter's expression is its text, quotes round it optional, or a words expression it is built from, which it follows: \
         'STRIP-' + number(k, 0); sketch texts' words are built from it), comment?, \
             favorite?: bool, new_name?: rename (references follow; an expression `new = value` renames to `new` and sets value, \
         or sets `new` when the expression is just `new`); or delete: name; or changes: {name: expression, …} (existing \
         parameters, checked together and rebuilt once, all or nothing) → changed?: {name: value} (with changes), recomputed: features rebuilt, \
         restored: features whose earlier result for the same inputs was reused (e.g. a value set back), warnings?: [{feature, warning}] (the \
         features whose warning the change gave, changed or ended: the warning now, null when it ended), switched?: [{feature, name, suppressed}] \
         (the configuration rules that switch a feature's suppression and read a parameter whose value changed run in their order, as on \
         activation; driven parameters and restrictions wait for a configuration edit or activation), mate_warnings?: [one line for each assembly joint that held before and no longer does after the value changed: its name, the occurrences it joins and how far off it is, in the design's length unit; the change is kept; left out when every joint holds], lost_with_copies?: [{sketch, constraint, type}] (the sketch constraints and dimensions that were on copies a sketch pattern no longer makes: they went with the copies)",
    ),
    CommandSpec::new("parameters.list", "List Parameters", crate::checked!("parameters.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&LIST_CONTRACT)
        .output(output_schema_for::<ParamListResult>)
        .params(
        "include_user_groups?: bool, favorites?: bool (only favourites), filter?: all|user|sketch|driven|feature|model|favorites → parameters (name, expression, unit, value (mm/deg in every \
         reply), display_value (in its own unit), source, feature/input, comment, favorite, uses, used_by, read_only, error) and cycles",
    ),
    CommandSpec::new("parameters.add", "Add User Parameter", crate::checked!("parameters.add", add))
        .icon("new")
        .contract(&ADD_CONTRACT)
        .output(output_schema_for::<ParamAdded>)
        .params(
            "name, expression, value?: another name for expression (read when expression is not given as a number or text), unit?: as \
             parameters.change (text: a text parameter, its expression the text), comment?, favorite?: bool",
        ),
    CommandSpec::new("parameters.rename", "Rename Parameter", crate::checked!("parameters.rename", rename))
        .icon("rename")
        .contract(&RENAME_CONTRACT)
        .output(output_schema_for::<ParamRenamed>)
        .params("name, new_name (expressions, feature inputs and dimensions that use it follow)"),
    CommandSpec::new("parameters.delete", "Delete Parameter", crate::checked!("parameters.delete", delete))
        .icon("delete")
        .contract(&NAME_CONTRACT)
        .output(output_schema_for::<ParamDeleted>)
        .params("name (refused while something uses it; the error lists the users)"),
    CommandSpec::new("parameters.favorite", "Favorite Parameter", crate::checked!("parameters.favorite", favorite))
        .icon("star")
        .contract(&FAVORITE_CONTRACT)
        .output(output_schema_for::<ParamFavorited>)
        .params("name, favorite?: bool (default true)"),
    CommandSpec::new("parameters.move", "Move Parameter", crate::checked!("parameters.move", move_param))
        .icon("reorder")
        .contract(&MOVE_CONTRACT)
        .output(output_schema_for::<ParamMoved>)
        .params("name, before | after: another user parameter; the user parameter is listed just before or after it"),
    CommandSpec::new("parameters.comment", "Comment Parameter", crate::checked!("parameters.comment", comment))
        .icon("text")
        .contract(&COMMENT_CONTRACT)
        .output(output_schema_for::<ParamCommented>)
        .params("name, comment"),
    CommandSpec::new("parameters.group.create", "New Parameter Group", crate::checked!("parameters.group.create", create_group))
        .icon("folder")
        .doc_only()
        .contract(&TypedContract::<ParamGroupCreate>::new())
        .output(output_schema_for::<ParamGroupSaved>)
        .params("name, optional parent group id, namespace: true for a new root namespace"),
    CommandSpec::new("parameters.group.rename", "Rename Parameter Group", crate::checked!("parameters.group.rename", rename_group))
        .icon("rename")
        .doc_only()
        .contract(&TypedContract::<ParamGroupRename>::new())
        .output(output_schema_for::<ParamGroupSaved>)
        .params("group: id, name: new name, optional parent id or null for the root"),
    CommandSpec::new("parameters.group.delete", "Delete Parameter Group", crate::checked!("parameters.group.delete", delete_group))
        .icon("delete")
        .doc_only()
        .contract(&TypedContract::<ParamGroupDelete>::new())
        .output(output_schema_for::<ParamGroupDeleted>)
        .params("group: id (its parameters stay in the design)"),
    CommandSpec::new("parameters.group.assign", "Assign Parameter to Group", crate::checked!("parameters.group.assign", assign_group))
        .icon("folder")
        .doc_only()
        .contract(&TypedContract::<ParamGroupAssign>::new())
        .output(output_schema_for::<ParamGroupAssigned>)
        .params("name: a user parameter, group: id or null to unassign"),
    CommandSpec::new("parameters.name_driven", "Name Driven Dimension", crate::checked!("parameters.name_driven", name_driven))
        .icon("dimension")
        .contract(&NAME_DRIVEN_CONTRACT)
        .output(output_schema_for::<ParamDrivenNamed>)
        .params("sketch: the sketch feature's id, constraint: a driven dimension's id that has no name, name: the parameter name to give it. The dimension then shows in Parameters, read-only, and other dimensions of its sketch can use it; use parameters.rename to change a name later"),
    CommandSpec::new("parameters.name_joint_value", "Name Joint Value", crate::checked!("parameters.name_joint_value", name_joint_value))
        .icon("joint")
        .contract(&NAME_JOINT_VALUE_CONTRACT)
        .output(output_schema_for::<ParamJointValueNamed>)
        .params("joint: id or name, value?: the value's name on the joint (distance, angle) or its index (default: the first), name: the parameter name to give it, or null to clear it (refused while something uses it) → joint, index, name, unit, value (mm or deg), param_warnings. The value then shows in Parameters, read-only, and expressions, features, sketch dimensions and other joints' expressions can use it; driving the joint rebuilds what reads it. A name that would make a joint's value depend on itself, or that a Component Pattern would read, is refused; use parameters.rename to change a name later. joint.motion_link is better for a plain ratio between two joints"),
    CommandSpec::new("parameters.users", "Parameter Users", crate::checked!("parameters.users", users))
        .icon("graph")
        .noundo()
        .contract(&USERS_CONTRACT)
        .output(output_schema_for::<ParamUsersResult>)
        .params("name → users (parameters, feature inputs, dimensions, sketches on drawing sheets) and the features it drives"),
    CommandSpec::new("parameters.graph", "Parameter Graph", crate::checked!("parameters.graph", graph))
        .icon("graph")
        .noundo()
        .contract(&GRAPH_CONTRACT)
        .output(output_schema_for::<ParamGraphResult>)
        .params("→ nodes, edges [user, used] (users include Feature:<name> and Drawing:<name>), cycles, errors"),
    CommandSpec::new("parameters.export", "Export Parameters", crate::checked!("parameters.export", export))
        .icon("export")
        .noundo()
        .contract(&EXPORT_CONTRACT)
        .output(output_schema_for::<ParamExportResult>)
        .params(
            "format?: csv|json (default csv, or from the path), path?: write to a file, include_model?: bool (default false: user parameters only; \
             true: also report sketch dimensions, named driven dimensions and feature inputs, with source, owner and input) → text, \
             not_exported (dimension parameters left out), note (when nothing was written)",
        ),
    CommandSpec::new("parameters.import", "Import Parameters", crate::checked!("parameters.import", import))
        .icon("import")
        .contract(&IMPORT_CONTRACT)
        .output(output_schema_for::<ParamImportResult>)
        .params(
            "text: CSV (header with name, expression, unit?, comment?) or JSON [{name, expression, unit?, comment?}] | path; all or nothing \
             → imported: [name], errors, switched?: [{feature, name, suppressed}] (the configuration rules run, and their limits marked \
             enforce_on_edit hold, as for parameters.change), mate_warnings?: [one line for each assembly joint that held before and no longer \
             does after the import: its name, the occurrences it joins and how far off it is, in the design's length unit; the import is kept; \
             left out when every joint holds]",
        ),
    CommandSpec::new("expr.evaluate", "Evaluate Expression", crate::checked!("expr.evaluate", evaluate))
        .icon("params")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&EVALUATE_CONTRACT)
        .output(output_schema_for::<ExprEvaluated>)
        .params(
            "expression, kind?: length|angle|mass|volume|area|unitless (or unit?: mm|in|deg|kg…; text: the text a text \
             parameter would hold, a words expression evaluated, as `text`) → ok, value (mm/rad/g/mm³/mm²), kind, \
             display_value (in the unit, else the kind's: deg, kg…), references, error",
        ),
    CommandSpec::new("parameters.complete", "Complete Expression", crate::checked!("parameters.complete", complete))
        .icon("params")
        .noundo()
        .doc_only()
        .contract(&COMPLETE_CONTRACT)
        .output(output_schema_for::<ExprCompletions>)
        .params("prefix?: the text before the cursor → word, suggestions [{text, kind: parameter|function|unit|constant, detail}]"),
];

fn expr_arg(p: &Value, k: &str) -> Option<String> {
    match p.get(k)? {
        Value::String(x) => Some(x.clone()),
        Value::Number(n) => n.as_f64().filter(|v| v.is_finite()).map(|v| format!("{v}")),
        _ => None,
    }
}

fn param_name<'a>(cmd: &str, p: &'a Value) -> Result<&'a str> {
    str_(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "`name` is required"))
}

/// Features that fail (name and error).
fn failing(s: &Session) -> Vec<FailedFeature> {
    FailedFeature::of(&s.model.results)
}

pub(super) fn known(s: &Session, name: &str) -> bool {
    s.doc.param(name).is_some()
        || s.doc.text_param(name).is_some()
        || s.doc.is_driven_param(name)
        || s.doc.is_joint_value_param(name)
        || s.doc.features.iter().any(|f| f.param_names.iter().any(|n| n == name))
}

/// The text that text parameter `name` reads now (`None` for a number parameter). A text built
/// from parameters that doesn't come to a text (an unknown name, a circle) is refused, so the
/// command changes nothing (#26038).
fn text_now(s: &Session, cmd: &str, name: &str, vals: &std::collections::BTreeMap<String, expr::Value>) -> Result<Option<String>> {
    if s.doc.text_param(name).is_none() {
        return Ok(None);
    }
    s.doc.text_value(name, vals).map(Some).map_err(|e| bad(cmd, format!("`{name}`: {}", e.to_string().trim_start_matches("expression: "))))
}

/// Whether `name` is (or, with this unit, becomes) a text parameter, whose expression is text.
fn is_text(s: &Session, name: &str, unit: Option<&str>) -> bool {
    s.doc.text_param(name).is_some() || unit.is_some_and(solidcraft_doc::text_params::is_text_unit)
}

fn pending_move_users(s: &Session, name: &str) -> Vec<solidcraft_doc::ParamUser> {
    let uses = |e: &str| expr::references(e).iter().any(|r| r == name);
    let mut by_occ: std::collections::BTreeMap<u64, std::collections::BTreeSet<&'static str>> = std::collections::BTreeMap::new();
    for r in &s.pending_move_records {
        let inputs = by_occ.entry(r.occurrence).or_default();
        for (label, e) in ["translate x", "translate y", "translate z"].into_iter().zip(&r.step.translate) {
            if uses(e) {
                inputs.insert(label);
            }
        }
        if let Some(origin) = &r.step.origin {
            for (label, e) in ["origin x", "origin y", "origin z"].into_iter().zip(origin) {
                if uses(e) {
                    inputs.insert(label);
                }
            }
        }
        if let Some(angle) = &r.step.angle
            && uses(angle)
        {
            inputs.insert("angle");
        }
    }
    by_occ
        .into_iter()
        .flat_map(|(id, inputs)| {
            let occ_name = s.doc.occurrences.iter().find(|o| o.id == id).map(|o| o.name.clone()).unwrap_or_else(|| id.to_string());
            inputs.into_iter().map(move |input| solidcraft_doc::ParamUser::Occurrence {
                occurrence: id,
                name: occ_name.clone(),
                input: input.to_string(),
            })
        })
        .collect()
}

fn pending_joint_base_users(s: &Session, name: &str) -> Vec<solidcraft_doc::ParamUser> {
    let uses = |e: &str| expr::references(e).iter().any(|r| r == name);
    let mut out = Vec::new();
    for (&jid, (_, exprs)) in &s.pending_joint_bases {
        let joint = s.doc.assembly.joints.iter().find(|j| j.id == jid);
        let jname = joint.map(|j| j.name.clone()).unwrap_or_else(|| jid.to_string());
        let dofs = joint.map(|j| j.kind.dofs()).unwrap_or(&[]);
        for (i, e) in exprs.iter().enumerate() {
            if let Some(e) = e.as_deref()
                && joint.is_none_or(|j| j.exprs.value(i) != Some(e))
                && uses(e)
            {
                let dof = dofs.get(i).copied().unwrap_or("value");
                out.push(solidcraft_doc::ParamUser::Joint { joint: jid, name: jname.clone(), input: format!("{dof} (before capture)") });
            }
        }
    }
    out
}

fn check_pending_move_delete(s: &Session, name: &str, cmd: &str) -> Result<()> {
    let mut users = pending_move_users(s, name);
    users.extend(pending_joint_base_users(s, name));
    let mut list: Vec<String> = users.iter().map(solidcraft_doc::ParamUser::describe).collect();
    if s.forms_prototype.as_ref().is_some_and(|form| form.driven_uses(name)) {
        list.push("the open Edit Face".into());
    }
    if !list.is_empty() {
        return Err(bad(cmd, format!("`{name}` is used by {}", list.join(", "))));
    }
    Ok(())
}

// These edits participate in Session::execute's snapshot alongside the document.
// Returning an error here restores all pending steps, joint bases and the name tree.
pub(super) fn rename_pending<'a>(s: &mut Session, lookup: &dyn Fn(&str) -> Option<&'a str>) -> Result<usize> {
    let mut n = 0;
    let mut rewrite = |input: &str| -> Result<Option<String>> {
        let updated = expr::rename_references(input, lookup);
        if updated == input {
            return Ok(None);
        }
        if updated.len() > 4096 {
            return Err(EngineError::Other("renaming would make a pending move or joint expression longer than 4096 bytes".into()));
        }
        n += 1;
        Ok(Some(updated))
    };
    for (_, exprs) in s.pending_joint_bases.values_mut() {
        for slot in exprs.iter_mut().flatten() {
            if let Some(updated) = rewrite(slot)? {
                *slot = updated;
            }
        }
    }
    for r in &mut s.pending_move_records {
        for slot in r.step.translate.iter_mut().chain(r.step.origin.iter_mut().flatten()).chain(&mut r.step.angle) {
            if let Some(updated) = rewrite(slot)? {
                *slot = updated.into();
            }
        }
    }
    if let Some(form) = s.forms_prototype.as_deref_mut() {
        n += form.rename_driven(lookup)?;
    }
    // What Cancel puts back of the sheet sketch being edited: the drawing's own is counted already.
    if let Some(entry) = &mut s.active_sheet_sketch {
        super::edit::entry_params_renamed(entry, lookup)?;
    }
    Ok(n)
}

/// Whether the design has driven dimension parameters whose values come from `s.model`, or named
/// joint values, which the solve after the rebuild gives.
/// When true, `parameters.change` rebuilds immediately so evaluated values are never stale.
fn has_driven_params(s: &Session) -> bool {
    !s.model.state().driven_params().is_empty() || !s.doc.driven_params().is_empty() || s.doc.has_joint_value_params()
}

/// Whether changing any parameter in `names` leaves work for [`Session::settle_value_edit`]
/// (rewriting thin-wall curves, component patterns, sketch solve history, or linked/projected
/// sketch points): when true, `parameters.change` evaluates and settles immediately instead of
/// deferring across a batch run.
fn param_change_needs_settle(s: &Session, names: &[&str]) -> bool {
    // A sketch an earlier edit moved and nothing stored yet: settling stores it, whatever changes now.
    if s.model.edited_sketches(&s.doc).next().is_some() {
        return true;
    }
    let doc = &s.doc;
    let has_linked_sketch = doc.features.iter().any(|f| {
        matches!(
            &f.kind,
            FeatureKind::Sketch { sketch, .. }
                if !sketch.links.is_empty() || sketch.points.iter().any(|p| p.link.is_some())
        )
    });
    if has_linked_sketch {
        return true;
    }
    // So does one that reads an input of a feature edited earlier in the run.
    let edited = s.deferred_edits.iter().filter_map(|id| doc.feature(*id)).flat_map(|f| f.param_names.iter().map(String::as_str));
    names.iter().copied().chain(edited).any(|name| {
        doc.features_using_param(name).into_iter().any(|fid| {
            doc.feature(fid).is_some_and(|f| {
                matches!(
                    f.kind,
                    FeatureKind::Sketch { .. }
                        | FeatureKind::Pattern { .. }
                        | FeatureKind::Mirror { .. }
                        | FeatureKind::Move { .. }
                        | FeatureKind::CapturePosition { .. }
                )
            })
        })
    })
}

/// A ratio can replace an existing sketch angle as well as edit a taper. An ordinary
/// angle may have its rays in either order, depending on where the user put the text.
fn taper_inputs<'a>(s: &mut Session, changes: impl Iterator<Item = (&'a str, &'a mut String)>) -> Result<()> {
    // A batch can edit both the angle and its named source. Decide the display once,
    // using the final reference, independently of which entry comes first.
    let mut pending = HashMap::new();
    let mut ratios = HashMap::new();
    for (name, input) in changes {
        if s.doc.param(name).is_some_and(|p| p.kind() == Kind::Angle) {
            if let Some(expression) = expr::diametral_taper_expression(input) {
                ratios.insert(name, expression);
            }
            pending.insert(name, input);
        }
    }
    if pending.is_empty() {
        return Ok(());
    }
    let mut updates = Vec::new();
    let mut used = std::collections::HashSet::new();
    for feature in &s.doc.features {
        let FeatureKind::Sketch { sketch, .. } = &feature.kind else { continue };
        if ratios.is_empty() && sketch.diametral_tapers.is_empty() {
            continue;
        }
        let mut updated = None;
        for (i, c) in sketch.constraints.iter().enumerate() {
            let ConstraintKind::Angle { a, b, .. } = c.kind else { continue };
            let Some(param) = c.param.as_deref().filter(|_| !c.driven) else { continue };
            let Some(old) = s.doc.param(param) else { continue };
            let original = expr::without_formula_marker(&old.expr).trim();
            let source = pending.get(param).map_or(original, |input| expr::without_formula_marker(input).trim());
            // An inline name can still receive a ratio in the batch that detaches it.
            for key in [param, original, source] {
                if let Some((&name, _)) = ratios.get_key_value(key) {
                    used.insert(name);
                }
            }
            if !pending.contains_key(param) && !pending.contains_key(source) {
                continue;
            }
            // Resubmitting the same name (with or without '=') leaves its display alone.
            // A literal angle formula, even the one used to store a ratio, is still an angle.
            if source == original && !pending.contains_key(source) && s.doc.param(source).is_some() {
                continue;
            }
            let taper = ratios.contains_key(param) || ratios.contains_key(source);
            // A shared parameter can change while a closed group keeps its original sector.
            if taper == sketch.diametral_tapers.contains(&c.id) || sketch.is_held(&c.id) {
                continue;
            }
            let sk = updated.get_or_insert_with(|| sketch.clone());
            if taper {
                let target = sk.constraints.get_mut(i).ok_or_else(|| bad("parameters.change", "missing taper dimension"))?;
                target.kind = super::sketch::taper_angle(sketch, a, b)?.0;
                sk.diametral_tapers.insert(c.id.clone());
            } else {
                sk.diametral_tapers.remove(&c.id);
            }
        }
        if let Some(sk) = updated {
            updates.push((feature.id, sk));
        }
    }
    for (id, sk) in updates {
        sketch_store::write(s.doc_mut(), id, sk)?;
    }
    for (name, input) in pending {
        if used.contains(name)
            && let Some(expression) = ratios.remove(name)
        {
            *input = expression;
        }
    }
    Ok(())
}

/// Whether a sketch dimension displays its driving parameter as a diameter ratio.
pub fn is_taper_dimension(doc: &solidcraft_doc::Document, name: &str) -> bool {
    doc.features.iter().any(|feature| {
        let FeatureKind::Sketch { sketch, .. } = &feature.kind else { return false };
        !sketch.diametral_tapers.is_empty()
            && sketch.constraints.iter().any(|c| c.param.as_deref() == Some(name) && sketch.diametral_tapers.contains(&c.id))
    })
}

fn change_param(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.change";
    // The joints as they were before the deferred edits this one evaluates too.
    let issues_before = s.joint_issues_before_a_change();
    let driven = has_driven_params(s);
    if driven || !s.doc.welds.is_empty() {
        s.flush_deferred_edits_checked()?;
    }
    let defer = s.defers_change_refresh() && !driven;
    let solved = s.solved_sketches();
    if let Some(changes) = p.get("changes") {
        return change_many(s, changes, &solved, &issues_before, defer);
    }
    if let Some(n) = str_(p, "delete") {
        check_pending_move_delete(s, n.trim(), cmd)?;
        s.doc_mut().remove_param(n.trim())?;
        s.finish_deferred_edits(Some(&solved))?;
        let mate_warnings = broken_mates(s, &issues_before);
        return reply(
            cmd,
            ParamChanged {
                body: ParamChangedBody::Deleted { deleted: n.trim().to_string() },
                param_warnings: Vec::new(),
                mate_warnings,
                lost_with_copies: Vec::new(),
            },
        );
    }
    let mut name = param_name(cmd, p)?.to_string();
    let warned = WarnedFeature::before(&s.model.results);
    let mut renamed: Option<ParamRename> = None;
    let mut changed_through: Option<String> = None;
    if let Some(new) = str_(p, "new_name") {
        let mut n = s.doc_mut().rename_param(&name, new)?;
        n += rename_pending(s, &|key| (key == name).then_some(new.trim()))?;
        renamed = Some(ParamRename { from: name, to: new.trim().to_string(), references_updated: n });
        name = new.trim().to_string();
    }
    let has_expr = p.get("expression").is_some() || p.get("value").is_some();
    if (has_expr || str_(p, "unit").is_some()) && s.doc.is_driven_param(&name) {
        return Err(bad(cmd, format!("`{name}` is a read-only driven dimension parameter and cannot be edited")));
    }
    if (has_expr || str_(p, "unit").is_some())
        && let Some(why) = s.doc.joint_value_edit_refusal(&name)
    {
        return Err(bad(cmd, why));
    }
    let mut e = if has_expr {
        Some(expr_arg(p, "expression").or_else(|| expr_arg(p, "value")).ok_or_else(|| bad(cmd, "`expression` must be a number or text"))?)
    } else if renamed.is_some() || p.get("favorite").is_some() || p.get("comment").is_some() {
        None
    } else {
        return Err(bad(cmd, "`expression` must be a number or text"));
    };
    if let Some(e) = e.as_deref().filter(|_| !is_text(s, &name, str_(p, "unit"))) {
        crate::cmd::features::typed(e).map_err(|why| bad(cmd, why.to_string()))?;
    }
    // `name = expression` names the value being changed (#4071): the parameter (a dimension's
    // `d7`, a feature input's) is renamed, references following, and takes the expression. A
    // text parameter's text is only text.
    if let Some((new, rhs)) = e.as_deref().filter(|_| !is_text(s, &name, str_(p, "unit"))).and_then(expr::definition) {
        if renamed.is_some() {
            return Err(bad(cmd, format!("`{new} = …` renames `{name}` already: give `new_name` or `name = expression`, not both")));
        }
        if rhs.is_empty() {
            return Err(bad(cmd, format!("`{new} =` needs a value after the `=`")));
        }
        let (new, rhs) = (new.to_string(), rhs.to_string());
        // A value that is just a parameter's name changes that parameter: a dimension made as
        // `w = 20` shows `w`, and `w = 30` typed over it sets `w`.
        let refers_to = s.doc.all_param_exprs().into_iter().find(|(n, _, _)| *n == name).map(|(_, e, _)| e);
        // The taper editor shows `=slope` as `slope = 1:10`. Editing the right side
        // changes slope even when the replacement is an ordinary angle.
        let through = refers_to.as_deref().is_some_and(|text| {
            text.trim() == new
                || (expr::without_formula_marker(text).trim() == new
                    && (expr::diametral_taper_expression(&rhs).is_some() || is_taper_dimension(&s.doc, &name)))
        });
        if through && s.doc.param(&new).is_some() {
            changed_through = Some(name);
            name = new.clone();
        }
        if new != name {
            if known(s, &new) {
                return Err(bad(cmd, format!("there is already a parameter `{new}`: type `{new}` to use it, or change it in Parameters")));
            }
            let mut n = s.doc_mut().rename_param(&name, &new)?;
            n += rename_pending(s, &|key| (key == name).then_some(new.trim()))?;
            renamed = Some(ParamRename { from: name, to: new.clone(), references_updated: n });
            name = new;
        }
        e = Some(rhs);
    }
    if let Some(input) = &mut e {
        taper_inputs(s, std::iter::once((name.as_str(), input)))?;
    }
    let (unit, comment) = (str_(p, "unit"), str_(p, "comment"));
    let patterned = patterned_sketches(s);
    let live_before = s.model.state().driven_params();
    let before = s.doc.param_values_with(Some(&live_before)).0;
    if e.is_some() {
        super::sketch_group::refuse_held_parameters(&s.doc, &[name.as_str()], cmd)?;
    }
    match &e {
        Some(e) => s.doc_mut().change_param(&name, e, unit, comment)?,
        None => {
            if !known(s, &name) {
                return Err(bad(cmd, format!("no parameter `{name}`")));
            }
            if let Some(c) = comment {
                s.doc_mut().set_param_comment(&name, c)?;
            }
        }
    }
    if let Some(f) = bool_(p, "favorite") {
        s.doc_mut().set_favorite(&name, f)?;
    }
    let switched = switch_by_rules(s, &before);
    s.doc.check_edit_limits()?;
    if let Some(expr) = e.as_deref()
        && let Some(flipped) = normalize_negative_dimension(s, &name, expr)
    {
        e = Some(flipped);
    }
    if e.is_some() {
        keep_dimension_start(s, &name);
        keep_lines_at_rounds(s);
    }
    let plain_value = e.is_some() && renamed.is_none() && unit.is_none() && comment.is_none() && bool_(p, "favorite").is_none();
    if defer && plain_value && switched.is_empty() && !param_change_needs_settle(s, &[name.as_str()]) {
        let (vals, _) = s.doc.param_values();
        let text = match text_now(s, cmd, &name, &vals) {
            Err(why) if e.is_some() => return Err(why),
            r => r.ok().flatten().or_else(|| s.doc.text_param(&name).map(|t| t.text.clone())),
        };
        s.defer_param_edit();
        let one = ParamChangedOne {
            renamed,
            changed_through,
            switched,
            text,
            value: vals.get(&name).map(|v| expr::round_reported(expr::reported_value(*v))),
            display_value: s.doc.param_display_value(&vals, &name).map(expr::round_reported),
            recomputed: 0,
            restored: 0,
            errors: Vec::new(),
            warnings: Vec::new(),
            name,
            expression: e,
        };
        return reply(
            cmd,
            ParamChanged {
                body: ParamChangedBody::One(Box::new(one)),
                param_warnings: Vec::new(),
                mate_warnings: Vec::new(),
                lost_with_copies: Vec::new(),
            },
        );
    }
    s.finish_deferred_edits(Some(&solved))?;
    let live_driven = s.model.state().driven_params();
    let (vals, _) = s.doc.param_values_with(Some(&live_driven));
    // Only a new expression is refused for a text it can't make; a comment or a rename alone
    // keeps working, showing the expression.
    let text = match text_now(s, cmd, &name, &vals) {
        Err(why) if e.is_some() => return Err(why),
        r => r.ok().flatten().or_else(|| s.doc.text_param(&name).map(|t| t.text.clone())),
    };
    let one = ParamChangedOne {
        renamed,
        changed_through,
        switched,
        text,
        value: vals.get(&name).map(|v| expr::round_reported(expr::reported_value(*v))),
        display_value: s.doc.param_display_value(&vals, &name).map(expr::round_reported),
        recomputed: s.model.last_recomputed,
        restored: s.model.last_restored,
        errors: failing(s),
        warnings: WarnedFeature::changed(&warned, &s.model.results),
        name,
        expression: e,
    };
    let mate_warnings = broken_mates(s, &issues_before);
    let lost_with_copies = lost_with_pattern_copies(s, &patterned);
    reply(cmd, ParamChanged { body: ParamChangedBody::One(Box::new(one)), param_warnings: Vec::new(), mate_warnings, lost_with_copies })
}

/// A negative value on a sided distance dimension flips the free side to the opposite side of its
/// reference and stores the positive magnitude (or `-(expr)` for parametric expressions), matching
/// `sketch.dimension`.
fn normalize_negative_dimension(s: &mut Session, name: &str, expr_text: &str) -> Option<String> {
    let (vals, _) = s.doc.param_values();
    let w = vals.get(name)?.to_kind(expr::Kind::Length).ok()?;
    if w >= 0.0 {
        return None;
    }
    let targets: Vec<(u64, Vec<ConstraintKind>)> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } => {
                let matched: Vec<ConstraintKind> = sketch
                    .constraints
                    .iter()
                    .filter(|c| !c.driven && c.param.as_deref() == Some(name) && !c.kind.is_angle())
                    .map(|c| c.kind.clone())
                    .collect();
                (!matched.is_empty()).then_some((f.id, matched))
            }
            _ => None,
        })
        .collect();
    if targets.is_empty() {
        return None;
    }
    let mut updated = Vec::with_capacity(targets.len());
    for (id, kinds) in targets {
        let Ok(stored) = sketch_store::read(&s.doc, id) else { return None };
        let mut sk = stored.clone();
        let mut has_offset = false;
        for kind in &kinds {
            if !sk.flip_for_negative_dimension(kind, -w) {
                return None;
            }
            if matches!(kind, ConstraintKind::OffsetDistance { .. }) {
                has_offset = true;
            }
        }
        if has_offset {
            let _ = sk.refresh_offsets();
            sk.drop_offset_leftovers();
        }
        updated.push((id, sk));
    }
    for (id, sk) in updated {
        if sketch_store::write(s.doc_mut(), id, sk).is_err() {
            return None;
        }
    }
    let flipped_expr =
        if expr::references(expr_text).is_empty() { s.doc.design_length(-w).1 } else { format!("-({})", expr::without_formula_marker(expr_text)) };
    if s.doc_mut().change_param(name, &flipped_expr, None, None).is_ok() { Some(flipped_expr) } else { None }
}

/// Points a driving dimension keeps when its own parameter changes. A length keeps the first
/// point it measures from (a line's start, #6070). A point-to-line distance is a construction
/// offset measured from the reference line, so that line stays and the offset point moves. An angle
/// is measured from its first line, so that one stays and the second one turns (#40734).
fn dimension_held_points(sk: &Sketch, kind: &ConstraintKind) -> Vec<usize> {
    match kind {
        ConstraintKind::Distance { p, .. } | ConstraintKind::DistanceX { p, .. } | ConstraintKind::DistanceY { p, .. } => vec![*p],
        ConstraintKind::Length { l, .. } => match sk.curves.get(*l).map(|c| &c.kind) {
            Some(CurveKind::Line { a, .. }) => vec![*a],
            _ => Vec::new(),
        },
        ConstraintKind::PointLineDistance { l, .. } | ConstraintKind::Angle { a: l, .. } => reference_line_ends(sk, *l),
        _ => Vec::new(),
    }
}

fn reference_line_ends(sk: &Sketch, line: usize) -> Vec<usize> {
    match sk.curves.get(line).map(|c| &c.kind) {
        Some(CurveKind::Line { a, b }) => vec![*a, *b],
        _ => Vec::new(),
    }
}

/// Held points for a construction offset whose expression mentions `name`, not for an ordinary
/// dimension that happens to reference it. A parallel offset holds the reference line. A
/// horizontal or vertical offset is a distance from the sketch origin, and holds that origin.
fn construction_offset_hold(sk: &Sketch, kind: &ConstraintKind) -> Vec<usize> {
    match kind {
        ConstraintKind::PointLineDistance { l, .. } => reference_line_ends(sk, *l),
        ConstraintKind::DistanceX { p, .. } | ConstraintKind::DistanceY { p, .. } if sk.point_index("origin") == Some(*p) => vec![*p],
        _ => Vec::new(),
    }
}

/// Each parameter's expression by name, read once per change instead of a `Document::param` scan
/// per dimension (#28857). The first parameter of a name wins, as in `Document::param`.
fn param_exprs(doc: &solidcraft_doc::Document) -> HashMap<&str, &str> {
    let mut exprs = HashMap::new();
    for p in &doc.params {
        #[cfg(test)]
        tests::count_param_row();
        exprs.entry(p.name.as_str()).or_insert(p.expr.as_str());
    }
    exprs
}

/// The points to hold while `name` changes. The first dimension whose parameter is `name` wins,
/// as it did before, including when that dimension holds nothing. An earlier dimension that only
/// mentions `name` in its expression is skipped when it holds no points, so it cannot hide that
/// direct dimension. A construction offset is the expression match that does hold its reference.
fn held_for_parameter(sketch: &Sketch, exprs: &HashMap<&str, &str>, name: &str) -> Option<Vec<usize>> {
    let mut offset = None;
    for c in sketch.constraints.iter().filter(|c| !c.driven) {
        let Some(param) = c.param.as_deref() else { continue };
        if param == name {
            let points = dimension_held_points(sketch, &c.kind);
            return (!points.is_empty()).then_some(points);
        }
        let mentions = exprs.get(param).is_some_and(|e| expr::references(e).iter().any(|r| r == name));
        if !mentions {
            continue;
        }
        let points = construction_offset_hold(sketch, &c.kind);
        if points.is_empty() || offset.is_some() {
            continue;
        }
        offset = Some(points);
    }
    offset
}

/// A length dimension driven by `name` keeps its first point where it is when the value
/// changes, so a rectangle's side grows from its first corner, not from both ends (#6070). A
/// construction offset whose expression mentions `name` keeps its reference instead. An ordinary
/// dimension that merely references `name` (a length of `width * 2`) is left to the normal
/// solve, so both ends can still move. The sketch is solved here with those points held, before
/// the design evaluates from its stored positions. Where holding them can't solve (a symmetry
/// moves both ends), evaluation solves as before. Where it folds a curve back over the one it
/// runs smoothly into (#39654), the full solve, which goes there in steps, runs with the points
/// pinned. A sketch that already has offset curves pins
/// that dimension's first point and runs the full solve, so a tangent cap does not jump to
/// another branch (#4823).
fn keep_dimension_start(s: &mut Session, name: &str) {
    let exprs = param_exprs(&s.doc);
    let targets: Vec<(u64, Vec<usize>)> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. } => held_for_parameter(sketch, &exprs, name).map(|points| (f.id, points)),
            _ => None,
        })
        .collect();
    if targets.is_empty() {
        return;
    }
    let vals = s.doc.evaluation_values();
    for (id, points) in targets {
        let Ok(stored) = sketch_store::read(&s.doc, id) else { continue };
        let mut trial = stored.clone();
        if s.doc.apply_dimension_values(&vals, &mut trial).is_err() {
            continue;
        }
        // The solve holds every curve a released offset follows; the one this dimension names is
        // not enough (#10658).
        if trial.moves_released_offsets_only(&stored.driving_values()) {
            continue;
        }
        let reference: Vec<_> = stored.points.iter().map(|p| p.pos).collect();
        let offsets = !(trial.offsets.is_empty() && trial.freeform_offsets.is_empty() && trial.freeform_chain_offsets.is_empty());
        let hold = Hold { points, radii: Vec::new() };
        let mut solved = !offsets && solve_with(&mut trial, &hold, Some(&reference), Analysis::StatusOnly, None).keeps_orientation();
        if offsets || (solved && !joints_doubled_back(stored, &trial).is_empty()) {
            // A solve against stale offset points can stretch an attached cap into a different
            // tangency branch. Keep the start through the complete solve/refresh sequence.
            trial = stored.clone();
            for &start in hold.points.iter().take(if offsets { 1 } else { hold.points.len() }) {
                if let Some(p) = trial.points.get_mut(start) {
                    p.fixed = true;
                }
            }
            solved = s
                .doc
                .solve_sketch_with_analysis(&vals, &mut trial, &stored.driving_values(), Some(stored), Analysis::StatusOnly)
                .is_ok_and(|report| report.keeps_orientation());
        }
        if !solved {
            continue;
        }
        // One jump can turn a corner over (a bevel beside the line, #41635): solved as an evaluation
        // does, which walks to the new value, with the same points held.
        if turns_a_corner(&trial, &reference) {
            let mut walked = stored.clone();
            for &i in &hold.points {
                if let Some(p) = walked.points.get_mut(i) {
                    p.fixed = true;
                }
            }
            let keeps = s
                .doc
                .solve_sketch_with_analysis(&vals, &mut walked, &stored.driving_values(), Some(stored), Analysis::StatusOnly)
                .is_ok_and(|report| report.keeps_orientation());
            if keeps && !turns_a_corner(&walked, &reference) {
                trial = walked;
            }
        }
        if stored.points.len() == trial.points.len() {
            // Only the points move: the stored dimensions keep their own values, and the order of
            // the points of one this edit drives to zero, which keeps their sides (#15766).
            keep_sides_at_zero(&mut trial, &reference);
            let mut kept = stored.clone();
            for (p, q) in kept.points.iter_mut().zip(&trial.points) {
                p.pos = q.pos;
            }
            keep_angle_labels(&mut kept, &angle_labels(stored));
            for (c, t) in kept.constraints.iter_mut().zip(&trial.constraints) {
                keep_point_order(&mut c.kind, &t.kind);
            }
            let _ = sketch_store::write(s.doc_mut(), id, kept);
        }
    }
}

/// A rounded corner whose radius changes keeps the two lines beside it where they are: the arc and
/// the line ends at it move, and nothing else (#40731). The solve alone shares the change out over
/// every free point, which moves the lines, or turns them. The new places are stored here, before
/// the design evaluates from them, and only where they solve the sketch as they are; otherwise (a
/// dimension on a shortened line, no room for the arc) evaluation solves as before. A sketch with
/// offset curves is left to that solve too, which moves the offsets with their sources.
fn keep_lines_at_rounds(s: &mut Session) {
    let sized: Vec<(u64, Vec<(String, f64)>)> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::Sketch { sketch, .. }
                if sketch.offsets.is_empty() && sketch.freeform_offsets.is_empty() && sketch.freeform_chain_offsets.is_empty() =>
            {
                Some((f.id, arc_radii(sketch)))
            }
            _ => None,
        })
        .filter(|(_, radii)| !radii.is_empty())
        .collect();
    if sized.is_empty() {
        return;
    }
    let vals = s.doc.evaluation_values();
    let differs = |(param, now): &(String, f64)| vals.get(param).and_then(|v| v.to_kind(Kind::Length).ok()).is_some_and(|v| (v - now).abs() > 1e-9);
    for (id, _) in sized.iter().filter(|(_, radii)| radii.iter().any(differs)) {
        let Ok(stored) = sketch_store::read(&s.doc, *id) else { continue };
        let mut fitted = stored.clone();
        if s.doc.apply_dimension_values(&vals, &mut fitted).is_err() {
            continue;
        }
        // The same edit may take copies out of a pattern, or add some to another: the places then
        // belong to other points than the stored ones at their positions in the list.
        let same = stored.points.len() == fitted.points.len() && stored.points.iter().zip(&fitted.points).all(|(p, q)| p.id == q.id);
        if !same || !fitted.fit_rounds_to_radii() {
            continue;
        }
        let places: Vec<_> = fitted.points.iter().map(|p| p.pos).collect();
        let solved = solve_with(&mut fitted, &Hold::default(), Some(&places), Analysis::StatusOnly, None).keeps_orientation();
        if !solved || fitted.points.iter().zip(&places).any(|(p, at)| p.pos.dist(*at) > 1e-6) {
            continue;
        }
        let mut kept = stored.clone();
        for (p, at) in kept.points.iter_mut().zip(places) {
            p.pos = at;
        }
        keep_angle_labels(&mut kept, &angle_labels(stored));
        let _ = sketch_store::write(s.doc_mut(), *id, kept);
    }
}

/// The parameter of each driving radius or diameter of an arc or a curvature-continuous round, or
/// of a curve one may take its radius from through Equal, and the value that curve has now.
fn arc_radii(sketch: &Sketch) -> Vec<(String, f64)> {
    let equal: std::collections::BTreeSet<usize> = sketch
        .constraints
        .iter()
        .filter_map(|c| if let (ConstraintKind::Equal { a, b }, false) = (&c.kind, c.driven) { Some([*a, *b]) } else { None })
        .flatten()
        .collect();
    let dimensions = sketch.constraints.iter().filter(|c| !c.driven);
    dimensions
        .filter_map(|c| {
            let (curve, times) = match c.kind {
                ConstraintKind::Radius { c, .. } => (c, 1.0),
                ConstraintKind::Diameter { c, .. } => (c, 2.0),
                _ => return None,
            };
            let kind = &sketch.curves.get(curve)?.kind;
            let round = equal.contains(&curve) || matches!(kind, CurveKind::Arc { .. }) || kind.lead_in().is_some();
            round.then(|| Some((c.param.clone()?, times * sketch.round_radius(curve)?)))?
        })
        .collect()
}

/// `parameters.change {changes}`: several existing parameters set at once, so a design is
/// rebuilt once for all of them instead of once per parameter.
fn change_many(s: &mut Session, changes: &Value, solved: &crate::SketchValues, issues_before: &crate::JointIssues, defer: bool) -> Result<Value> {
    let cmd = "parameters.change";
    let Some(map) = changes.as_object() else { return Err(bad(cmd, "`changes` must be an object of name: expression")) };
    if map.is_empty() {
        return Err(bad(cmd, "`changes` is empty"));
    }
    let mut list = Vec::with_capacity(map.len());
    for (name, e) in map {
        let e = expr_arg(&json!({"e": e}), "e").ok_or_else(|| bad(cmd, format!("`changes.{name}` must be a number or text")))?;
        // Renaming is one parameter at a time (#4071).
        if let Some((new, _)) = expr::definition(&e).filter(|_| !is_text(s, name.trim(), None)) {
            return Err(bad(cmd, format!("`changes.{name}`: `{new} = …` would rename `{name}`; change it on its own to rename it")));
        }
        if !is_text(s, name.trim(), None) {
            crate::cmd::features::typed(&e).map_err(|why| bad(cmd, format!("`changes.{name}`: {why}")))?;
        }
        list.push((name.trim().to_string(), e));
    }
    taper_inputs(s, list.iter_mut().map(|(name, input)| (name.as_str(), input)))?;
    let names: Vec<&str> = list.iter().map(|(n, _)| n.as_str()).collect();
    super::sketch_group::refuse_held_parameters(&s.doc, &names, cmd)?;
    let warned = WarnedFeature::before(&s.model.results);
    let patterned = patterned_sketches(s);
    let live_before = s.model.state().driven_params();
    let before = s.doc.param_values_with(Some(&live_before)).0;
    s.doc_mut().change_params_atomic(&list)?;
    let switched = switch_by_rules(s, &before);
    s.doc.check_edit_limits()?;
    for (name, expr) in &list {
        normalize_negative_dimension(s, name, expr);
        keep_dimension_start(s, name);
    }
    keep_lines_at_rounds(s);
    if defer && switched.is_empty() && !param_change_needs_settle(s, &names) {
        let (vals, _) = s.doc.param_values();
        let changed = list.iter().map(|(n, _)| (n.clone(), vals.get(n).map(|v| expr::round_reported(expr::reported_value(*v))))).collect();
        s.defer_param_edit();
        let body = ParamChangedBody::Many { changed, recomputed: 0, restored: 0, errors: Vec::new(), warnings: Vec::new(), switched };
        return reply(cmd, ParamChanged { body, param_warnings: Vec::new(), mate_warnings: Vec::new(), lost_with_copies: Vec::new() });
    }
    s.finish_deferred_edits(Some(solved))?;
    let live_driven = s.model.state().driven_params();
    let (vals, _) = s.doc.param_values_with(Some(&live_driven));
    let changed = list.iter().map(|(n, _)| (n.clone(), vals.get(n).map(|v| expr::round_reported(expr::reported_value(*v))))).collect();
    let warnings = WarnedFeature::changed(&warned, &s.model.results);
    let body = ParamChangedBody::Many {
        changed,
        recomputed: s.model.last_recomputed,
        restored: s.model.last_restored,
        errors: failing(s),
        warnings,
        switched,
    };
    let mate_warnings = broken_mates(s, issues_before);
    let lost_with_copies = lost_with_pattern_copies(s, &patterned);
    reply(cmd, ParamChanged { body, param_warnings: Vec::new(), mate_warnings, lost_with_copies })
}

/// A line for each joint that held before the value edit and does not now: one the solve now
/// leaves out in error or finds in conflict, that was in neither list before. The edit is kept
/// (it is what was asked for); the line names the joint, the occurrences it joins and why it
/// does not hold, a conflict's gap in the design's length unit. Nothing for a joint that still
/// holds, or that was already broken, for whatever reason.
fn broken_mates(s: &Session, before: &crate::JointIssues) -> Vec<String> {
    let name_of = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).map_or_else(|| id.to_string(), |o| o.name.clone());
    let now = s.joint_issues();
    let errors = now.errors.iter().map(|issue| (issue, "error"));
    let conflicts = now.conflicts.iter().map(|issue| (issue, "conflict"));
    let mut out = Vec::new();
    for ((id, why), kind) in errors.chain(conflicts) {
        if before.errors.contains_key(id) || before.conflicts.contains_key(id) {
            continue;
        }
        let Some(joint) = s.doc.assembly.joints.iter().find(|j| j.id == *id) else { continue };
        let between = format!("{} and {}", name_of(joint.a.occurrence), name_of(joint.b.occurrence));
        out.push(format!(
            "Mate {} (between {between}) no longer holds: {}. The change was kept; joint.list shows the {kind}",
            joint.name,
            gap_in_design_unit(why, &s.doc.units)
        ));
    }
    out
}

/// The sketches with a pattern, as they are before a value edit.
fn patterned_sketches(s: &Session) -> Vec<(u64, solidcraft_sketch::Sketch)> {
    let sketch = |f: &solidcraft_doc::Feature| match &f.kind {
        FeatureKind::Sketch { sketch, .. } if !sketch.patterns.is_empty() => Some((f.id, sketch.clone())),
        _ => None,
    };
    s.doc.features.iter().filter_map(sketch).collect()
}

/// What was on the copies that the patterns of `before` no longer make, sketch by sketch (#39672).
fn lost_with_pattern_copies(s: &Session, before: &[(u64, solidcraft_sketch::Sketch)]) -> Vec<LostWithCopy> {
    let mut lost = Vec::new();
    for (id, old) in before {
        let Some(feature) = s.doc.feature(*id) else { continue };
        let FeatureKind::Sketch { sketch, .. } = &feature.kind else { continue };
        lost.extend(sketch.lost_with_pattern_copies(old).into_iter().map(|(constraint, kind)| LostWithCopy {
            sketch: Some(feature.name.clone()),
            constraint,
            kind: kind.to_string(),
        }));
    }
    lost
}

/// A conflict's "off by 6.0000 mm and 0.000° from ..." with its length in the design's unit.
fn gap_in_design_unit(why: &str, units: &str) -> String {
    let Some((mm, rest)) = why.strip_prefix("off by ").and_then(|r| r.split_once(" mm")) else { return why.to_string() };
    let Ok(mm) = mm.trim().parse::<f64>() else { return why.to_string() };
    format!("off by {}{rest}", solidcraft_doc::display_units::format_length(mm, units, 4))
}

/// The configuration rules that switch a feature's suppression and read a parameter this edit
/// changed (`Document::apply_suppression_rules`), applied before the design is rebuilt, so that
/// one rebuild has them: `[{feature, name, suppressed}]` for each feature they switched.
fn switch_by_rules(s: &mut Session, before: &std::collections::BTreeMap<String, expr::Value>) -> Vec<SwitchedFeature> {
    if s.doc.configs.rules.is_empty() {
        return Vec::new();
    }
    let switched = s.doc_mut().apply_suppression_rules(before);
    switched
        .into_iter()
        .map(|(id, suppressed)| {
            let name = s.doc.features.iter().find(|f| f.id == id).map(|f| f.name.clone());
            SwitchedFeature { feature: id, name, suppressed }
        })
        .collect()
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.list";
    let filter = match (bool_(p, "favorites"), str_(p, "filter")) {
        (Some(true), _) => "favorites".to_string(),
        (_, Some(f)) => f.to_ascii_lowercase(),
        _ => "all".to_string(),
    };
    let live_driven = s.model.state().driven_params();
    let mut rows: Vec<solidcraft_doc::ParamRow> = s
        .doc
        .param_rows_with(Some(&live_driven))
        .into_iter()
        .filter(|r| match filter.as_str() {
            "favorites" | "favourites" | "favorite" => r.favorite,
            "user" | "sketch" | "driven" | "joint" | "feature" => r.source == filter,
            "model" => r.source != "user",
            _ => true,
        })
        .collect();
    // Favourites first; otherwise the table order (user, sketch, feature).
    rows.sort_by_key(|r| !r.favorite);
    let cycles = solidcraft_doc::cycles(&s.doc.all_param_exprs());
    let count = rows.len();
    let include_groups = bool_(p, "include_user_groups") == Some(true);
    let groups = &s.doc.user_parameter_groups;
    let parameters = rows
        .into_iter()
        .map(|row| {
            let mut row = ParameterRow::from(row);
            if include_groups && row.source == "user" {
                row.user_group = groups.membership(&row.name);
            }
            row
        })
        .collect();
    let user_groups = include_groups.then(|| groups.groups().iter().map(ParameterGroup::from).collect());
    reply(cmd, ParamListResult { parameters, user_groups, count, cycles: cycles.into_iter().collect(), param_warnings: Vec::new() })
}

fn group_input<T: serde::de::DeserializeOwned>(cmd: &str, p: &Value) -> Result<T> {
    crate::schema::read(cmd, p)
}

fn create_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.group.create";
    let input: ParamGroupCreate = group_input(cmd, p)?;
    let inherited = input.parent.map(|id| s.doc.user_parameter_groups.group(id)).transpose()?.is_some_and(|g| g.namespace);
    let group = s.doc_mut().create_parameter_group_with_id(&input.name, input.parent, input.namespace.unwrap_or(inherited), input.id)?;
    reply(cmd, ParamGroupSaved { group: ParameterGroup::from(&group) })
}

fn rename_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.group.rename";
    let input: ParamGroupRename = group_input(cmd, p)?;
    let old = s.doc.user_parameter_groups.group(input.group)?;
    let parent = input.parent.unwrap_or(old.parent);
    if old.name != input.name.trim() || old.parent != parent {
        let edits = s.doc_mut().edit_parameter_group(input.group, &input.name, parent)?;
        if !edits.is_empty() {
            let mapping: HashMap<_, _> = edits.into_iter().collect();
            rename_pending(s, &|key| mapping.get(key).map(String::as_str))?;
        }
    }
    let group = ParameterGroup::from(s.doc.user_parameter_groups.group(input.group)?);
    reply(cmd, ParamGroupSaved { group })
}

fn delete_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.group.delete";
    let input: ParamGroupDelete = group_input(cmd, p)?;
    let unassigned = s.doc_mut().delete_user_parameter_group(input.group)?;
    reply(cmd, ParamGroupDeleted { group: input.group, unassigned })
}

fn assign_group(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.group.assign";
    let input: ParamGroupAssign = group_input(cmd, p)?;
    let name = input.name.trim();
    if s.doc.user_parameter_groups.membership(name) == input.group {
        s.doc.check_user_parameter_group_assignment(name, input.group)?;
    } else {
        s.doc_mut().assign_user_parameter_group(name, input.group)?;
    }
    reply(cmd, ParamGroupAssigned { name: name.to_string(), group: input.group })
}

fn add(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.add";
    let name = param_name(cmd, p)?.to_string();
    let e = expr_arg(p, "expression").or_else(|| expr_arg(p, "value")).ok_or_else(|| bad(cmd, "`expression` must be a number or text"))?;
    if !str_(p, "unit").is_some_and(solidcraft_doc::text_params::is_text_unit) {
        crate::cmd::features::typed(&e).map_err(|why| bad(cmd, why.to_string()))?;
    }
    let solved = s.solved_sketches();
    s.doc_mut().add_user_param(&name, &e, str_(p, "unit"), str_(p, "comment"))?;
    s.settle_value_edit(&solved)?;
    if let Some(f) = bool_(p, "favorite") {
        s.doc_mut().set_favorite(&name, f)?;
    }
    let live_driven = s.model.state().driven_params();
    // A text parameter's text may read any number; a number's reply reads its own value only.
    let vals = if s.doc.text_param(&name).is_some() {
        s.doc.param_values_with(Some(&live_driven)).0
    } else {
        s.doc.param_values_for(&name, Some(&live_driven))
    };
    let value = match text_now(s, cmd, &name, &vals)? {
        Some(text) => AddedValue::Text { unit: solidcraft_doc::text_params::TEXT_UNIT.into(), text, value: None },
        None => AddedValue::Number {
            unit: s.doc.param(&name).map(|x| x.unit.clone()),
            value: vals.get(&name).map(|v| expr::round_reported(expr::reported_value(*v))),
            display_value: s.doc.param_display_value(&vals, &name).map(expr::round_reported),
        },
    };
    reply(cmd, ParamAdded { name, value, param_warnings: Vec::new() })
}

/// A reply as JSON: these commands build their replies from the types their output schemas
/// describe, so the two can't drift apart.
fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.rename";
    let name = param_name(cmd, p)?.to_string();
    let new = str_(p, "new_name").ok_or_else(|| bad(cmd, "`new_name` is required"))?;
    let mut references_updated = s.doc_mut().rename_param(&name, new)?;
    references_updated += rename_pending(s, &|key| (key == name).then_some(new.trim()))?;
    reply(cmd, ParamRenamed { from: name, to: new.trim().to_string(), references_updated, param_warnings: Vec::new() })
}

fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.delete";
    let name = param_name(cmd, p)?.to_string();
    let solved = s.solved_sketches();
    check_pending_move_delete(s, &name, cmd)?;
    s.doc_mut().remove_param(&name)?;
    s.settle_value_edit(&solved)?;
    reply(cmd, ParamDeleted { deleted: name, param_warnings: Vec::new() })
}

fn favorite(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.favorite";
    let name = param_name(cmd, p)?.to_string();
    let favorite = bool_(p, "favorite").unwrap_or(true);
    s.doc_mut().set_favorite(&name, favorite)?;
    reply(cmd, ParamFavorited { name, favorite, param_warnings: Vec::new() })
}

fn move_param(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.move";
    let name = param_name(cmd, p)?.to_string();
    let (target, after) = match (str_(p, "before"), str_(p, "after")) {
        (Some(t), None) => (t.to_string(), false),
        (None, Some(t)) => (t.to_string(), true),
        _ => return Err(bad(cmd, "give one of `before` or `after`: another user parameter")),
    };
    s.doc_mut().move_user_param(&name, &target, after)?;
    let order = s.doc.params.iter().filter(|q| !q.model).map(|q| q.name.clone()).collect();
    reply(cmd, ParamMoved { name, order, param_warnings: Vec::new() })
}

fn comment(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.comment";
    let name = param_name(cmd, p)?.to_string();
    let c = str_(p, "comment").ok_or_else(|| bad(cmd, "`comment` must be text"))?;
    s.doc_mut().set_param_comment(&name, c)?;
    reply(cmd, ParamCommented { name, comment: c.to_string(), param_warnings: Vec::new() })
}

fn name_driven(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.name_driven";
    let sketch = p.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`sketch` must be a sketch feature id"))?;
    let constraint =
        str_(p, "constraint").filter(|c| !c.is_empty()).ok_or_else(|| bad(cmd, "`constraint` must be a driven dimension id"))?.to_string();
    let name = param_name(cmd, p)?.to_string();
    let named = super::sketch_store::read(&s.doc, sketch)?
        .driven_dimensions()
        .into_iter()
        .find(|(id, ..)| *id == constraint)
        .map(|(_, existing, ..)| existing.to_string());
    if let Some(existing) = named {
        return Err(bad(cmd, format!("`{constraint}` is already named `{existing}`; use parameters.rename to change it")));
    }
    s.doc_mut().set_driven_dimension_param(sketch, &constraint, Some(&name))?;
    reply(cmd, ParamDrivenNamed { sketch, constraint, name, param_warnings: Vec::new() })
}

fn name_joint_value(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.name_joint_value";
    let id = super::joints::joint_id(s, p.get("joint"), cmd)?;
    let j = s.doc.assembly.joints.iter().find(|j| j.id == id).ok_or_else(|| bad(cmd, "joint"))?;
    let dofs = j.kind.dofs();
    let index = match p.get("value") {
        None | Some(Value::Null) => 0,
        Some(Value::Number(n)) => {
            n.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "`value` must be a name or a whole number, 0 or more"))?
        }
        Some(Value::String(t)) => dofs
            .iter()
            .position(|d| d.eq_ignore_ascii_case(t.trim()))
            .or_else(|| t.trim().parse().ok())
            .ok_or_else(|| bad(cmd, format!("joint `{}` has no value `{t}`; its values are {}", j.name, dofs.join(", "))))?,
        Some(_) => return Err(bad(cmd, "`value` must be a name or a whole number, 0 or more")),
    };
    if dofs.get(index).is_none() {
        return Err(bad(cmd, format!("joint `{}` has no value {index}; its values are {}", j.name, dofs.join(", "))));
    }
    let name = match p.get("name") {
        None => return Err(bad(cmd, "`name` is required: the parameter name, or null to clear it")),
        Some(Value::Null) => None,
        Some(Value::String(t)) if !t.trim().is_empty() => Some(t.trim().to_string()),
        Some(_) => return Err(bad(cmd, "`name` must be text, or null to clear it")),
    };
    if let (Some(new), Some(existing)) = (&name, j.value_param(index))
        && new != existing
    {
        return Err(bad(cmd, format!("value {index} of joint `{}` is already named `{existing}`; use parameters.rename to change it", j.name)));
    }
    let is_angle = j.kind.is_angle(index);
    // A move that is not captured yet can read the name too: the design's own check does not
    // see it.
    if name.is_none()
        && let Some(old) = j.value_param(index).map(str::to_string)
    {
        check_pending_move_delete(s, &old, cmd)?;
    }
    s.doc_mut().set_joint_value_param(id, index, name.as_deref())?;
    // Millimetres or degrees, as `parameters.list` gives values, whatever the design's unit.
    let unit = if is_angle { "deg" } else { "mm" }.to_string();
    let value = solidcraft_doc::joints::joint_values(&s.doc.assembly)
        .get(&id)
        .and_then(|q| q.get(index))
        .copied()
        .map(|v| expr::value_in_unit(if is_angle { expr::Value::angle(v) } else { expr::Value::length(v) }, &unit))
        .map(expr::round_reported)
        .unwrap_or_default();
    reply(cmd, ParamJointValueNamed { joint: id, index, name, unit, value, param_warnings: Vec::new() })
}

fn users(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.users";
    let name = param_name(cmd, p)?;
    if !known(s, name) {
        return Err(bad(cmd, format!("no parameter `{name}`")));
    }
    let mut users = s.doc.param_users(name);
    users.extend(pending_move_users(s, name));
    users.extend(pending_joint_base_users(s, name));
    let users = users.into_iter().map(ParameterUser::from).collect();
    let drives = s
        .doc
        .features_using_param(name)
        .iter()
        .filter_map(|id| s.doc.feature(*id))
        .map(|f| DrivenFeature { id: f.id, name: f.name.clone() })
        .collect();
    reply(cmd, ParamUsersResult { name: name.to_string(), users, drives, param_warnings: Vec::new() })
}

fn graph(s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "parameters.graph";
    let live_driven = s.model.state().driven_params();
    let (_, errs) = s.doc.param_values_with(Some(&live_driven));
    let mut nodes: Vec<String> = s.doc.param_defs().into_iter().map(|d| d.name).collect();
    nodes.extend(s.doc.driven_params().into_iter().map(|d| d.name));
    nodes.extend(s.doc.joint_value_params().into_iter().map(|p| p.name));
    let edges: Vec<[String; 2]> = s.doc.param_graph().into_iter().map(|(a, b)| [a, b]).collect();
    let cycles = solidcraft_doc::cycles(&s.doc.all_param_exprs());
    reply(cmd, ParamGraphResult { nodes, edges, cycles: cycles.into_iter().collect(), errors: errs, param_warnings: Vec::new() })
}

/// The report needs the live driven values, as completions do. Feature inputs and driven
/// dimensions already carry their owner. The sketch that binds a driving dimension owns it.
fn export_rows(s: &Session, include_model: bool) -> Vec<solidcraft_doc::ParamRow> {
    let mut rows = if include_model {
        let mut owners = HashMap::new();
        for f in &s.doc.features {
            if let FeatureKind::Sketch { sketch, .. } = &f.kind {
                for name in sketch.dimension_params() {
                    owners.entry(name.as_str()).or_insert(f.name.as_str());
                }
            }
        }
        let mut rows = completion_rows(s);
        for row in &mut rows {
            if row.source == "sketch" {
                row.feature = owners.get(row.name.as_str()).copied().map(str::to_string);
            }
        }
        rows
    } else {
        s.doc.param_rows().into_iter().filter(|r| r.source == "user").collect()
    };
    // A text that reads like one built from parameters is written so an import gives it back (#26038).
    for row in &mut rows {
        if row.text.is_some()
            && let Some(p) = s.doc.text_param(&row.name)
        {
            row.expression = solidcraft_doc::text_params::exported(&p.text, p.built);
        }
    }
    rows
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.export";
    let path = str_(p, "path");
    let format = str_(p, "format").map(str::to_ascii_lowercase).unwrap_or_else(|| match path {
        Some(x) if x.to_ascii_lowercase().ends_with(".json") => "json".into(),
        _ => "csv".into(),
    });
    let include_model = match p.get("include_model") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`include_model` must be true or false")),
    };
    // Without `include_model` the feature inputs and sketch dimensions, driven ones included, are left out; the reply
    // counts them, and says why when nothing was written (#28815).
    let (users, not_exported) = if include_model {
        (None, 0)
    } else {
        let listed = s.doc.param_rows();
        (
            Some(listed.iter().filter(|r| r.source == "user").count()),
            listed.iter().filter(|r| matches!(r.source, "feature" | "sketch" | "driven")).count(),
        )
    };
    // In both formats `value` is in the parameter's own unit, rounded for reading (#10747).
    let text = match format.as_str() {
        "csv" if !include_model => s.doc.params_csv(),
        "csv" => {
            let q = solidcraft_doc::csv::field;
            let mut out = String::from("name,unit,expression,value,comment,favorite,source,owner,input\n");
            for r in export_rows(s, true) {
                out += &format!(
                    "{},{},{},{},{},{},{},{},{}\n",
                    q(&r.name),
                    q(&r.unit),
                    q(&r.expression),
                    r.display_value.or(r.value).map(|v| v.to_string()).unwrap_or_default(),
                    q(&r.comment),
                    r.favorite,
                    q(r.source),
                    q(r.feature.as_deref().unwrap_or_default()),
                    q(r.input.unwrap_or_default())
                );
            }
            out
        }
        "json" => {
            let rows: Vec<Value> = export_rows(s, include_model)
                .into_iter()
                .map(|r| {
                    let mut row = json!({"name": r.name, "expression": r.expression, "unit": r.unit, "value": r.display_value.or(r.value),
                        "comment": r.comment, "favorite": r.favorite});
                    if include_model {
                        row["source"] = json!(r.source);
                        row["owner"] = json!(r.feature);
                        row["input"] = json!(r.input);
                    }
                    row
                })
                .collect();
            serde_json::to_string_pretty(&rows).map_err(|e| bad(cmd, e.to_string()))?
        }
        other => return Err(bad(cmd, format!("unknown format `{other}` (csv or json)"))),
    };
    if let Some(path) = path {
        solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    }
    let note = (users == Some(0) && not_exported > 0).then(|| export_note(not_exported));
    reply(cmd, ParamExportResult { format, path: path.map(str::to_string), text, not_exported, note, param_warnings: Vec::new() })
}

/// Why an export wrote no parameter although the design has `n` dimension parameters, and what
/// to do (#28815).
fn export_note(n: usize) -> String {
    let what = if n == 1 { "1 dimension parameter".to_string() } else { format!("{n} dimension parameters") };
    format!(
        "No user parameters to export. This design has {what} (feature or sketch), which export writes only with \
         `include_model` (a report, not for import); add user parameters in the Parameters window to export them."
    )
}

/// Largest parameter table we read from a file.
const MAX_PARAMETER_BYTES: usize = 16 << 20;

fn import(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parameters.import";
    let text = match (str_(p, "text"), str_(p, "path")) {
        (Some(t), _) => t.to_string(),
        (None, Some(path)) => {
            solidcraft_io::vfs::read_to_string(path, MAX_PARAMETER_BYTES).map_err(|e| EngineError::Other(format!("{path}: {e}")))?
        }
        _ => return Err(bad(cmd, "give `text` or `path`")),
    };
    let solved = s.solved_sketches();
    let issues_before = s.joint_issues_before_a_change();
    let live_before = s.model.state().driven_params();
    let before = s.doc.param_values_with(Some(&live_before)).0;
    let names = s.doc_mut().import_params(&text)?;
    // The configuration rules apply to imported values as they do to `parameters.change`.
    let switched = switch_by_rules(s, &before);
    s.doc.check_edit_limits()?;
    move_sketches_as_a_change(s, &names, &before);
    s.settle_value_edit(&solved)?;
    let mate_warnings = broken_mates(s, &issues_before);
    reply(cmd, ParamImportResult { imported: names, errors: failing(s), switched, param_warnings: Vec::new(), mate_warnings })
}

/// Two sketch steps `parameters.change` takes before the rebuild, for the imported parameters
/// whose value differs from `before`: a negative distance flips its side, and rounded corners
/// keep their sides. A new parameter drives nothing yet.
fn move_sketches_as_a_change(s: &mut Session, names: &[String], before: &std::collections::BTreeMap<String, expr::Value>) {
    let after = s.doc.param_values().0;
    let changed: std::collections::BTreeSet<&str> =
        names.iter().map(String::as_str).filter(|n| before.get(*n).is_some_and(|old| after.get(*n) != Some(old))).collect();
    if changed.is_empty() {
        return;
    }
    for name in changed {
        if let Some(expr) = s.doc.param(name).map(|p| p.expr.clone()) {
            normalize_negative_dimension(s, name, &expr);
        }
    }
    keep_lines_at_rounds(s);
}

fn evaluate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "expr.evaluate";
    let e = expr_arg(p, "expression").ok_or_else(|| bad(cmd, "`expression` must be text or a number"))?;
    let unit = str_(p, "unit");
    // A text parameter's expression is its text, or a words expression it is built from (#26038).
    if unit.is_some_and(solidcraft_doc::text_params::is_text_unit) {
        let body = if s.doc.builds_text(&e) {
            let references = solidcraft_doc::text_params::references(&e);
            let live_driven = s.model.state().driven_params();
            let (vals, _) = s.doc.param_values_with(Some(&live_driven));
            match s.doc.eval_words(e.trim(), &vals) {
                Ok(text) => ExprEvaluatedBody::Text { ok: true, kind: "text".into(), text, references },
                Err(err) => {
                    let error = err.to_string().trim_start_matches("expression: ").to_string();
                    ExprEvaluatedBody::Failed { ok: false, error, references, defines: None }
                }
            }
        } else {
            ExprEvaluatedBody::Text { ok: true, kind: "text".into(), text: solidcraft_doc::text_params::unquote(&e), references: Vec::new() }
        };
        return reply(cmd, ExprEvaluated { body, param_warnings: Vec::new() });
    }
    if let Some(why) = unit.and_then(expr::unit_problem) {
        return Err(bad(cmd, why));
    }
    // A kind by the name `Kind` has for itself (`length`, `mass`…), or `number` for a unit-less one.
    let kind = match (str_(p, "kind"), unit) {
        (Some("number"), _) => Some(Kind::Unitless),
        (Some(name), _) => Some(serde_json::from_value::<Kind>(json!(name)).map_err(|_| {
            let names: Vec<String> = Kind::ALL.iter().filter_map(|k| json!(k).as_str().map(str::to_string)).collect();
            bad(cmd, format!("unknown kind `{name}` ({} or number)", names.join(", ")))
        })?),
        (None, Some(u)) => Some(Kind::from_unit(u)),
        (None, None) => None,
    };
    let live_driven = s.model.state().driven_params();
    let (vals, _) = s.doc.param_values_with(Some(&live_driven));
    // Bare numbers follow the asked-for unit when given, else the design's length unit (#9015).
    let doc_len = expr::unit_info(s.doc.units.trim()).filter(|(k, _)| *k == Kind::Length).map(|(_, s)| s).unwrap_or(1.0);
    let defaults = expr::Defaults::for_unit(unit.unwrap_or(""), doc_len);
    let refs = expr::references(&e);
    let lookup = |n: &str| vals.get(n).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{n}`")));
    let r = crate::cmd::features::typed(&e).and_then(|()| expr::eval_with_defaults(&e, &lookup, defaults)).and_then(|v| match kind {
        Some(k) => v.to_kind_in(k, defaults).map(|x| (x, k)),
        None => v.kind().map(|k| (v.v, k)).ok_or_else(|| solidcraft_doc::DocError::Expr(format!("the result is {}", v.describe()))),
    });
    // `name = expression` is worth its expression, and names what it would define (#4071).
    let defines = expr::definition(&e).map(|(n, _)| n);
    let body = match r {
        Ok((v, k)) => {
            // Shown in the unit asked for, else in its kind's (degrees, kilograms…).
            let shown = expr::value_in_unit(expr::Value::of_kind(k, v), unit.unwrap_or(k.default_unit()));
            ExprEvaluatedBody::Value {
                ok: true,
                value: expr::round_reported(v),
                kind: EvalKind::from(k),
                display_value: expr::round_reported(shown),
                references: refs,
                defines: defines.map(str::to_string),
            }
        }
        Err(err) => ExprEvaluatedBody::Failed {
            ok: false,
            error: err.to_string().trim_start_matches("expression: ").to_string(),
            references: refs,
            defines: defines.map(str::to_string),
        },
    };
    reply(cmd, ExprEvaluated { body, param_warnings: Vec::new() })
}

fn complete(s: &mut Session, p: &Value) -> Result<Value> {
    let prefix = str_(p, "prefix").unwrap_or("");
    let rows = completion_rows(s);
    let result =
        if bool_(p, "include_groups") == Some(true) { matching(&rows, prefix, &namespace_prefixes(s), false) } else { completions(&rows, prefix) };
    reply("parameters.complete", result)
}

/// Batch equivalent of the legacy command, listing the parameters only once.
pub fn parameter_completions(s: &Session, prefixes: &[String]) -> Vec<Value> {
    let rows = completion_rows(s);
    prefixes.iter().filter_map(|prefix| reply("parameters.complete", completions(&rows, prefix)).ok()).collect()
}

/// The design's parameters as [`completions`] reads them, with the sketches' driven values.
fn completion_rows(s: &Session) -> Vec<solidcraft_doc::ParamRow> {
    let live_driven = s.model.state().driven_params();
    s.doc.param_completion_rows_with(Some(&live_driven))
}

/// What `parameters.complete` answers for `text` (the text before the cursor).
fn completions(all: &[solidcraft_doc::ParamRow], text: &str) -> ExprCompletions {
    matching(all, text, &[], false)
}

/// Only expression namespaces have insertable prefixes. Each includes its final dot.
fn namespace_prefixes(s: &Session) -> Vec<String> {
    s.doc
        .user_parameter_groups
        .tree()
        .unwrap_or_default()
        .into_iter()
        .filter(|(group, ..)| group.namespace)
        .map(|(_, path, _)| format!("{path}."))
        .collect()
}

/// Cache the full catalogue once per document revision. The public command's
/// 200-row limit must not prevent typing a more specific prefix in a large design. With it come
/// the parameters it was made from, for their values.
pub fn completion_catalog(s: &Session) -> (Vec<Completion>, Vec<solidcraft_doc::ParamRow>) {
    let rows = completion_rows(s);
    (matching(&rows, "", &namespace_prefixes(s), true).suggestions, rows)
}

/// Trailing expression token before the caret, measured in the original text.
pub fn completion_word(text: &str) -> &str {
    text.rsplit(|c: char| !c.is_alphanumeric() && !matches!(c, '_' | '.')).next().unwrap_or_default()
}

/// A scoped query only visits immediate children. At the root a partial
/// name also searches across namespaces. Prefer prefixes, then substrings,
/// then the starts of successive words (#11978).
pub fn completion_rank(name: &str, word: &str) -> Option<u8> {
    let name = name.strip_suffix('.').unwrap_or(name);
    let (candidate, query) = if let Some((parent, query)) = word.rsplit_once('.') {
        let (scope, leaf) = name.rsplit_once('.')?;
        if scope != parent || parent.is_empty() {
            return None;
        }
        (leaf, query)
    } else {
        (name, word)
    };
    if query.is_empty() {
        return Some(0);
    }
    let lower = query.to_ascii_lowercase();
    let candidate_lower = candidate.to_ascii_lowercase();
    if candidate_lower.starts_with(&lower) {
        Some(0)
    } else if candidate_lower.contains(&lower) {
        Some(1)
    } else {
        solidcraft_doc::name_words_match(candidate, query).then_some(2)
    }
}

fn matching(all: &[solidcraft_doc::ParamRow], text: &str, groups: &[String], catalog: bool) -> ExprCompletions {
    let word = completion_word(text).to_owned();
    let lower = word.to_ascii_lowercase();
    let starts = |n: &str| word.is_empty() || n.to_ascii_lowercase().starts_with(&lower);
    let mut out = Vec::new();
    for path in groups.iter().filter(|p| completion_rank(p, &word).is_some()) {
        out.push(Completion { text: path.clone(), kind: CompletionKind::Group, detail: String::new() });
    }
    let mut rows: Vec<_> = all.iter().filter_map(|r| completion_rank(&r.name, &word).map(|rank| (rank, r))).collect();
    rows.sort_by_key(|(rank, r)| (*rank, !r.favorite, r.source != "user"));
    for (_, r) in rows.into_iter().take(if catalog { usize::MAX } else { 200 }) {
        // The completion shows the parameter's own unit, so it reads `display_value`; a text
        // parameter shows its words, quoted (#29737), not a number it has none of.
        let v = match &r.text {
            Some(t) if r.error.is_none() => format!("'{t}'"),
            Some(_) => "error".into(),
            None => r.display_value.or(r.value).map(|v| format!("{v:.4} {}", r.unit).trim().to_string()).unwrap_or_else(|| "error".into()),
        };
        let mut detail = format!("{} = {v}", r.expression);
        if let (Some(f), Some(i)) = (&r.feature, r.input) {
            detail.push_str(&format!(" ({f} {i})"));
        }
        if !r.comment.is_empty() {
            detail.push_str(&format!(" — {}", r.comment));
        }
        out.push(Completion { text: r.name.clone(), kind: CompletionKind::Parameter, detail });
    }
    for (f, sig) in expr::FUNCTIONS {
        if starts(f) {
            out.push(Completion { text: format!("{f}("), kind: CompletionKind::Function, detail: sig.to_string() });
        }
    }
    if starts("pi") {
        out.push(Completion { text: "pi".into(), kind: CompletionKind::Constant, detail: "3.14159…".into() });
    }
    for (u, k, _) in expr::UNITS {
        if (catalog || !word.is_empty()) && starts(u) {
            out.push(Completion { text: u.to_string(), kind: CompletionKind::Unit, detail: EvalKind::from(*k).word().to_string() });
        }
    }
    ExprCompletions { word, suggestions: out, param_warnings: Vec::new() }
}

#[cfg(test)]
#[path = "parameters_tests.rs"]
mod tests;
