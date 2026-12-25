//! Commands for a view's saved automatic centre-mark rule and exclusions.

use std::sync::Arc;

use super::CommandSpec;
use super::drawing_dimension::status_words;
use crate::params::bad;
use crate::schema::drawing_auto_mark::{
    BoltCircleResult, ExcludeParams, ExclusionResult, IncludeParams, NoBoltCircleResult, RuleResult, SetParams, ViewParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::drawing::auto_marks::{bolt_circles, resolve_exclusions};
use solidcraft_doc::drawing::dimension::ModelEdge;
use solidcraft_doc::drawing::view::AutoMarks;
use solidcraft_doc::ids;
use solidcraft_geom::PlaneGeom;

const SET: &str = "drawing.auto_center_mark.set";
const INSPECT: &str = "drawing.auto_center_mark.inspect";
const EXCLUDE: &str = "drawing.auto_center_mark.exclude";
const INCLUDE: &str = "drawing.auto_center_mark.include";
const SET_CONTRACT: TypedContract<SetParams> = TypedContract::new();
const VIEW_CONTRACT: TypedContract<ViewParams> = TypedContract::new();
const EXCLUDE_CONTRACT: TypedContract<ExcludeParams> = TypedContract::new();
const INCLUDE_CONTRACT: TypedContract<IncludeParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(SET, "Set Automatic Center Marks", crate::checked!("drawing.auto_center_mark.set", set))
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&SET_CONTRACT)
        .output(output_schema_for::<RuleResult>)
        .params(concat!(
            "view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); enabled: bool. Disabling removes the rule and its exclusions; one undo step. Enabling is refused on a view that draws another ",
            "configuration or position (not supported yet); disabling is always allowed. On a flat pattern view the rule marks each round cut-out of the ",
            "flat, and draws no centre lines or bolt circles. On any other view it also draws a chain-dashed centre line along ",
            "the axis of each round feature it sees from the side (a body's cylinder and cone faces on one axis, more than half a turn round it: one line ",
            "over a stepped shaft or a counterbored hole), 2 mm past each end, which a rim's exclusion drops; and a chain-dashed bolt circle ",
            "through each body's holes that lie evenly round one circle (three to 64 of them, of any sizes); it stays while any of its holes keeps its mark. ",
            "The answer is inspect's."
        )),
    CommandSpec::new(INSPECT, "Inspect Automatic Center Marks", crate::checked!("drawing.auto_center_mark.inspect", inspect))
        .icon("inspect")
        .in_drawing()
        .noundo()
        .doc_only()
        .contract(&VIEW_CONTRACT)
        .output(output_schema_for::<RuleResult>)
        .params(concat!(
            "view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority) → {view, enabled, exclusions: [{reference, status, why?, exact, candidates?}], changed, reason?, bolt_circles?: [{centre, diameter, ",
            "marks}], no_bolt_circle?: [{body?, path?, holes, why}]}: the saved exclusions and their reference statuses, and, when automatic marks are ",
            "on, why the current model cannot be scanned for them, the bolt circles the view's holes make (model millimetres; read before exclusions, ",
            "each drawn while any of its marks is) and, for each placed body with none, why (fewer than three hole centres, not on one circle, not ",
            "evenly round it, or more than 64). All are read from the model and ",
            "the view's settings as they are now. A deferred drawing's sheet keeps showing the marks and failures it last drew until drawing.update, and ",
            "drawing.scene lists that view in out_of_date meanwhile."
        )),
    CommandSpec::new(EXCLUDE, "Exclude Automatic Center Mark", crate::checked!("drawing.auto_center_mark.exclude", exclude))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&EXCLUDE_CONTRACT)
        .output(output_schema_for::<RuleResult>)
        .params(concat!(
            "view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); edge: model edge pick with optional occurrence path: a rim of a centre mark, or of a round feature whose centre line it drops; ",
            "or reference: that rim as drawing.scene's auto_marks or inspect name it, instead of edge. ",
            "Refused on a view that draws another configuration or position. One undo step."
        )),
    CommandSpec::new(INCLUDE, "Include Automatic Center Mark", crate::checked!("drawing.auto_center_mark.include", include))
        .icon("new")
        .in_drawing()
        .doc_only()
        .contract(&INCLUDE_CONTRACT)
        .output(output_schema_for::<RuleResult>)
        .params("view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); reference: saved exclusion as returned by inspect, even when lost, or all: true for every one of the view's; allowed on a view that draws another configuration or position, to clean up a saved rule. One undo step."),
];

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SetParams = crate::schema::read(SET, p)?;
    let id = request.view.resolve(s, SET)?;
    let changed = s.edit_drawing(SET, |d| {
        let i = d.view_index(id).ok_or_else(|| bad(SET, "the drawing has no such view"))?;
        let enabled = d.views.get(i).ok_or_else(|| bad(SET, "the view no longer exists"))?.centre_marks.is_some();
        if enabled == request.enabled {
            return Ok(false);
        }
        // Disabling always cleans up; enabling needs a view that draws the design as assembled.
        if request.enabled {
            crate::drawing_view::check_centre_view(d, id, "automatic centre marks", SET)?;
        }
        let view = d.views.get_mut(i).map(Arc::make_mut).ok_or_else(|| bad(SET, "the view no longer exists"))?;
        view.centre_marks = request.enabled.then(AutoMarks::default);
        Ok(true)
    })?;
    answer(s, SET, id, changed)
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ViewParams = crate::schema::read(INSPECT, p)?;
    let id = request.view.resolve(s, INSPECT)?;
    answer(s, INSPECT, id, false)
}

fn exclude(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ExcludeParams = crate::schema::read(EXCLUDE, p)?;
    let id = request.view.resolve(s, EXCLUDE)?;
    let view = s.drawing(EXCLUDE)?.view(id).ok_or_else(|| bad(EXCLUDE, "the drawing has no such view"))?;
    if view.centre_marks.is_none() {
        return Err(bad(EXCLUDE, "automatic centre marks are disabled on this view"));
    }
    crate::drawing_view::check_centre_view(s.drawing(EXCLUDE)?, id, "an automatic centre mark exclusion", EXCLUDE)?;
    if crate::drawing_view::no_model_edges(view).is_some() {
        return Err(bad(
            EXCLUDE,
            "not supported yet: hiding one automatic centre mark of a flat pattern view: turn the rule off and mark the holes you want",
        ));
    }
    let edge: ModelEdge = match (request.edge, request.reference) {
        (Some(edge), None) => s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map_err(|e| bad(EXCLUDE, e.to_string()))?,
        (None, Some(reference)) => serde_json::from_value(reference).map_err(|e| bad(EXCLUDE, format!("`reference`: {e}")))?,
        _ => return Err(bad(EXCLUDE, "give `edge` or `reference`, not both")),
    };
    let (marks, lines) = crate::drawing_scene::automatic_mark_candidates(s, id).map_err(|e| bad(EXCLUDE, e.to_string()))?;
    let sources = marks.iter().map(|mark| &mark.sources).chain(lines.iter().map(|line| &line.sources));
    if !sources.into_iter().any(|sources| sources.contains(&edge)) {
        return Err(bad(EXCLUDE, "the edge is not part of an eligible automatic centre mark or line"));
    }
    let changed = s.edit_drawing(EXCLUDE, |d| {
        let i = d.view_index(id).ok_or_else(|| bad(EXCLUDE, "the drawing has no such view"))?;
        let view = d.views.get_mut(i).map(Arc::make_mut).ok_or_else(|| bad(EXCLUDE, "the view no longer exists"))?;
        let rule = view.centre_marks.as_mut().ok_or_else(|| bad(EXCLUDE, "automatic centre marks are disabled on this view"))?;
        if rule.exclude.contains(&edge) {
            return Ok(false);
        }
        rule.exclude.push(edge);
        Ok(true)
    })?;
    answer(s, EXCLUDE, id, changed)
}

fn include(s: &mut Session, p: &Value) -> Result<Value> {
    let request: IncludeParams = crate::schema::read(INCLUDE, p)?;
    let id = request.view.resolve(s, INCLUDE)?;
    let reference: Option<ModelEdge> = match (request.reference, request.all) {
        (Some(reference), false) => Some(serde_json::from_value(reference).map_err(|e| bad(INCLUDE, e.to_string()))?),
        (None, true) => None,
        _ => return Err(bad(INCLUDE, "give `reference` or `all: true`, not both")),
    };
    let changed = s.edit_drawing(INCLUDE, |d| {
        let i = d.view_index(id).ok_or_else(|| bad(INCLUDE, "the drawing has no such view"))?;
        let view = d.views.get_mut(i).map(Arc::make_mut).ok_or_else(|| bad(INCLUDE, "the view no longer exists"))?;
        let rule = view.centre_marks.as_mut().ok_or_else(|| bad(INCLUDE, "automatic centre marks are disabled on this view"))?;
        let Some(reference) = reference else {
            let any = !rule.exclude.is_empty();
            rule.exclude.clear();
            return Ok(any);
        };
        let Some(index) = rule.exclude.iter().position(|item| *item == reference) else { return Ok(false) };
        rule.exclude.remove(index);
        Ok(true)
    })?;
    answer(s, INCLUDE, id, changed)
}

fn answer(s: &Session, cmd: &str, id: u64, changed: bool) -> Result<Value> {
    let d = s.drawing(cmd)?;
    let view = d.view(id).ok_or_else(|| bad(cmd, "the drawing has no such view"))?;
    let mut exclusions = Vec::new();
    let mut reason = None;
    let (mut circles, mut absent) = (Vec::new(), Vec::new());
    if let Some(rule) = &view.centre_marks {
        if crate::drawing_view::centre_on_another_design(d, id) {
            // Saved references belong to the host design. Keep them available for cleanup, but
            // never resolve them against host geometry when this view names another design.
            let why = "not supported yet: automatic centre marks on a view of another design".to_string();
            for edge in &rule.exclude {
                exclusions.push(ExclusionResult {
                    reference: serde_json::to_value(edge).map_err(|e| EngineError::Other(e.to_string()))?,
                    status: "unmeasurable".into(),
                    why: Some(why.clone()),
                    exact: false,
                    candidates: Vec::new(),
                });
            }
            reason = Some(why);
        } else {
            let resolved = resolve_exclusions(&s.doc, &s.model, &rule.exclude).map_err(|e| bad(cmd, e.to_string()))?;
            for (edge, r) in rule.exclude.iter().zip(resolved) {
                let (status, why, candidates) = status_words(r.status);
                exclusions.push(ExclusionResult {
                    reference: serde_json::to_value(edge).map_err(|e| EngineError::Other(e.to_string()))?,
                    status: status.into(),
                    why,
                    exact: r.exact,
                    candidates,
                });
            }
            let found = crate::drawing_scene::automatic_mark_candidates(s, id).and_then(|(candidates, _)| {
                let basis = d.resolve_view(id).map_err(|e| bad(cmd, e.to_string()))?.basis;
                bolt_circles(&candidates, &basis).map(|found| (found, basis)).map_err(|e| bad(cmd, e.to_string()))
            });
            match found {
                Ok((found, basis)) => {
                    circles = found
                        .circles
                        .iter()
                        .map(|c| BoltCircleResult { centre: basis.to_world(c.center).into(), diameter: c.diameter, marks: c.holes.len() })
                        .collect();
                    absent = found
                        .absent
                        .into_iter()
                        .map(|a| {
                            let (body, path) =
                                a.body.map_or((None, Vec::new()), |(name, path)| (Some(name), path.into_iter().map(ids::encode).collect()));
                            NoBoltCircleResult { body, path, holes: a.holes, why: a.why.into() }
                        })
                        .collect();
                }
                Err(e) => {
                    let msg = match &e {
                        EngineError::BadParams { msg, .. } => msg.clone(),
                        _ => e.to_string(),
                    };
                    reason = Some(msg);
                }
            }
        }
    }
    serde_json::to_value(RuleResult {
        view: ids::encode(id),
        enabled: view.centre_marks.is_some(),
        exclusions,
        changed,
        reason,
        bolt_circles: circles,
        no_bolt_circle: absent,
        param_warnings: Vec::new(),
    })
    .map_err(|e| EngineError::Other(e.to_string()))
}
