//! Commands for a view's saved automatic centre-mark rule and exclusions.

use std::sync::Arc;

use super::CommandSpec;
use super::drawing_dimension::status_words;
use crate::drawing_scene::MAX_AUTO_MARK_BAND_MM;
use crate::params::bad;
use crate::schema::drawing_auto_mark::{
    BoltCircleResult, DefaultsParams, DefaultsResult, ExcludeParams, ExclusionResult, GridLineResult, HideParams, IncludeParams, KindsParams,
    NoBoltCircleResult, RuleResult, SetParams, ViewParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use serde_json::Value;
use solidcraft_doc::drawing::auto_marks::{AutoCentres, AutoKinds, bolt_circles, grid_lines, resolve_exclusions};
use solidcraft_doc::drawing::dimension::ModelEdge;
use solidcraft_doc::drawing::view::AutoMarks;
use solidcraft_doc::ids;
use solidcraft_geom::PlaneGeom;

const SET: &str = "drawing.auto_center_mark.set";
const INSPECT: &str = "drawing.auto_center_mark.inspect";
const EXCLUDE: &str = "drawing.auto_center_mark.exclude";
const INCLUDE: &str = "drawing.auto_center_mark.include";
const DEFAULTS: &str = "drawing.auto_center_mark.defaults";
const HIDE: &str = "drawing.auto_center_mark.hide";
const SET_CONTRACT: TypedContract<SetParams> = TypedContract::new();
const VIEW_CONTRACT: TypedContract<ViewParams> = TypedContract::new();
const EXCLUDE_CONTRACT: TypedContract<ExcludeParams> = TypedContract::new();
const INCLUDE_CONTRACT: TypedContract<IncludeParams> = TypedContract::new();
const DEFAULTS_CONTRACT: TypedContract<DefaultsParams> = TypedContract::new();
const HIDE_CONTRACT: TypedContract<HideParams> = TypedContract::new();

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
            "over a stepped shaft or a counterbored hole), the drawing's centre style's extension past each end (2 mm unless ",
            "drawing.center_style.set sets another), which a rim's exclusion drops; and a chain-dashed bolt circle ",
            "through each body's holes that lie evenly round one circle (three to 64 of them, of any sizes); it stays while any of its holes' marks isn't hidden. ",
            "kinds?: {holes?, rounds?, axes?, bolt_circles?, patterns? (off unless set: a chain-dashed centre line through each row and column of a ",
            "body's holes laid out as a full rectangular grid, or along a row of three or more evenly spaced, drawn while any of its holes' marks ",
            "isn't hidden): bool; min_radius_mm?, max_radius_mm? (0: no upper limit): model mm; min_arc_deg? (360: ",
            "whole circles only; less also marks the centres of arcs that aren't a hole's, a fillet's quarter at 90)}: the view's own kinds, those left out ",
            "kept from what it follows now; inherit?: true drops them, so it follows its nearest parent's, then the drawing's ",
            "(drawing.auto_center_mark.defaults). Both need enabled true and aren't given together. The answer is inspect's."
        )),
    CommandSpec::new(DEFAULTS, "Set Automatic Center Mark Defaults", crate::checked!("drawing.auto_center_mark.defaults", defaults))
        .icon("edit")
        .in_drawing()
        .doc_only()
        .contract(&DEFAULTS_CONTRACT)
        .output(output_schema_for::<DefaultsResult>)
        .params(concat!(
            "new_views?: bool, whether new views start with automatic centre marks (a base view on, a view made from another as its parent has them); ",
            "kinds?: as drawing.auto_center_mark.set's, the kinds a view follows when neither it nor a parent sets its own. Those left out keep their ",
            "values → {new_views, kinds, own, changed}. One undo step; back at the default the drawing saves no rule."
        )),
    CommandSpec::new(HIDE, "Hide Automatic Center Mark", crate::checked!("drawing.auto_center_mark.hide", hide))
        .icon("delete")
        .in_drawing()
        .doc_only()
        .contract(&HIDE_CONTRACT)
        .output(output_schema_for::<RuleResult>)
        .params(concat!(
            "view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); at: [x, y] on its sheet, paper mm from the lower-left corner; band_mm?: 0 to 50, 1 when left out. Hides the automatic centre mark ",
            "or line of the view drawn nearest the point, within the band, by excluding its first rim (as drawing.auto_center_mark.exclude does), so it ",
            "stays hidden when the view's kinds change. A bolt circle or a hole grid's centre line goes when its holes' marks are hidden. One undo step. ",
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
            "view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority) → {view, enabled, exclusions: [{reference, status, why?, exact, candidates?}], changed, reason?, kinds?, own_kinds?, ",
            "grid_lines?: [{ends, marks}], bolt_circles?: [{centre, diameter, ",
            "marks}], no_bolt_circle?: [{body?, path?, holes, why}]}: the saved exclusions and their reference statuses, and, when automatic marks are ",
            "on, why the current model cannot be scanned for them, the bolt circles the view's holes make (model millimetres; read before exclusions, ",
            "each drawn while any of its marks is) and, for each placed body with none, why (fewer than three hole centres, not on one circle, not ",
            "evenly round it, or more than 64), and the centre lines through the rows and columns of its hole grids while its kinds draw them ",
            "(model millimetres, read before exclusions). All are read from the model and ",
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
            "view: id or unambiguous saved Browser name, printed label text, or structural label (trimmed, case-sensitive; ids take priority); edge: model edge pick with optional occurrence path: a rim of a centre mark (an arc's too, whatever the view's kinds draw now), ",
            "or of a round feature whose centre line it drops; ",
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
    if request.kinds.is_some() && request.inherit {
        return Err(bad(SET, "give kinds or inherit, not both"));
    }
    if !request.enabled && (request.kinds.is_some() || request.inherit) {
        return Err(bad(SET, "kinds belong to automatic marks that are on: give them with enabled true"));
    }
    let id = request.view.resolve(s, SET)?;
    let changed = s.edit_drawing(SET, |d| {
        let i = d.view_index(id).ok_or_else(|| bad(SET, "the drawing has no such view"))?;
        let before = d.views.get(i).ok_or_else(|| bad(SET, "the view no longer exists"))?.centre_marks.clone();
        // Disabling always cleans up; enabling needs a view that draws the design as assembled.
        if request.enabled && before.is_none() {
            crate::drawing_view::check_centre_view(d, id, "automatic centre marks", SET)?;
        }
        // Kinds given become the view's own, from those it follows now; the rest are kept.
        let kinds = match &request.kinds {
            Some(given) => Some(checked_kinds(SET, with_kinds(d.auto_kinds(id), given))?),
            None if request.inherit => None,
            None => before.as_ref().and_then(|rule| rule.kinds),
        };
        let exclude = before.as_ref().map(|rule| rule.exclude.clone()).unwrap_or_default();
        let after = request.enabled.then_some(AutoMarks { exclude, kinds });
        if after == before {
            return Ok(false);
        }
        let view = d.views.get_mut(i).map(Arc::make_mut).ok_or_else(|| bad(SET, "the view no longer exists"))?;
        view.centre_marks = after;
        Ok(true)
    })?;
    answer(s, SET, id, changed)
}

/// `from` with the kinds `given` names in their place; a largest radius of 0 is no upper limit.
fn with_kinds(from: AutoKinds, given: &KindsParams) -> AutoKinds {
    AutoKinds {
        holes: given.holes.unwrap_or(from.holes),
        rounds: given.rounds.unwrap_or(from.rounds),
        axes: given.axes.unwrap_or(from.axes),
        bolt_circles: given.bolt_circles.unwrap_or(from.bolt_circles),
        patterns: given.patterns.unwrap_or(from.patterns),
        min_radius_mm: given.min_radius_mm.unwrap_or(from.min_radius_mm),
        max_radius_mm: given.max_radius_mm.map_or(from.max_radius_mm, |max| (max != 0.0).then_some(max)),
        min_arc_deg: given.min_arc_deg.unwrap_or(from.min_arc_deg),
    }
}

/// `kinds`, refused as `cmd` when a limit is out of range ([`AutoKinds::check`]).
fn checked_kinds(cmd: &str, kinds: AutoKinds) -> Result<AutoKinds> {
    kinds.check().map(|()| kinds).map_err(|e| bad(cmd, e.to_string()))
}

/// The names of the kinds that differ between `before` and `after`, in [`KindsParams`] order.
fn kinds_changed(before: &AutoKinds, after: &AutoKinds) -> Vec<String> {
    [
        ("holes", before.holes != after.holes),
        ("rounds", before.rounds != after.rounds),
        ("axes", before.axes != after.axes),
        ("bolt_circles", before.bolt_circles != after.bolt_circles),
        ("patterns", before.patterns != after.patterns),
        ("min_radius_mm", before.min_radius_mm != after.min_radius_mm),
        ("max_radius_mm", before.max_radius_mm != after.max_radius_mm),
        ("min_arc_deg", before.min_arc_deg != after.min_arc_deg),
    ]
    .into_iter()
    .filter(|(_, changed)| *changed)
    .map(|(name, _)| name.to_owned())
    .collect()
}

/// `drawing.auto_center_mark.defaults`: what is given replaces the drawing's rule, the rest stays.
/// A rule back at the default is kept as none, so the drawing saves as before
/// ([`Drawing::set_auto_centres`]). One undo step, none when nothing changes.
///
/// [`Drawing::set_auto_centres`]: solidcraft_doc::drawing::Drawing::set_auto_centres
fn defaults(s: &mut Session, p: &Value) -> Result<Value> {
    let request: DefaultsParams = crate::schema::read(DEFAULTS, p)?;
    let before = s.drawing(DEFAULTS)?.auto_centres();
    let kinds = match &request.kinds {
        Some(given) => checked_kinds(DEFAULTS, with_kinds(before.kinds, given))?,
        None => before.kinds,
    };
    let after = AutoCentres { new_views: request.new_views.unwrap_or(before.new_views), kinds };
    s.edit_drawing(DEFAULTS, |d| {
        d.set_auto_centres(after);
        Ok(())
    })?;
    let mut changed = Vec::new();
    if before.new_views != after.new_views {
        changed.push("new_views".to_owned());
    }
    changed.extend(kinds_changed(&before.kinds, &after.kinds));
    let own = s.drawing(DEFAULTS)?.auto_centres.is_some();
    let kinds = serde_json::to_value(after.kinds).map_err(EngineError::from)?;
    serde_json::to_value(DefaultsResult { new_views: after.new_views, kinds, own, changed, param_warnings: Vec::new() }).map_err(EngineError::from)
}

/// `drawing.auto_center_mark.hide`: the automatic mark or centre line of the view drawn at a point
/// of its sheet is hidden, by excluding the first of its rims; one undo step.
fn hide(s: &mut Session, p: &Value) -> Result<Value> {
    let request: HideParams = crate::schema::read(HIDE, p)?;
    let id = request.view.resolve(s, HIDE)?;
    let band = request.band_mm.unwrap_or(1.0);
    if !(band.is_finite() && (0.0..=MAX_AUTO_MARK_BAND_MM).contains(&band)) {
        return Err(bad(HIDE, format!("band_mm is 0 to {MAX_AUTO_MARK_BAND_MM} mm")));
    }
    let view = s.drawing(HIDE)?.view(id).ok_or_else(|| bad(HIDE, "the drawing has no such view"))?;
    if view.centre_marks.is_none() {
        return Err(bad(HIDE, "automatic centre marks are disabled on this view"));
    }
    crate::drawing_view::check_centre_view(s.drawing(HIDE)?, id, "an automatic centre mark exclusion", HIDE)?;
    check_hides_one(view, HIDE)?;
    let at = cad_values::Vec2::new(request.at[0], request.at[1]);
    let found = crate::drawing_scene::automatic_mark_at(s, id, at, band).map_err(|e| bad(HIDE, e.to_string()))?;
    let edge = found.map(|mark| mark.reference).ok_or_else(|| bad(HIDE, "no automatic centre mark or line of the view is drawn there"))?;
    let changed = s.edit_drawing(HIDE, |d| {
        let i = d.view_index(id).ok_or_else(|| bad(HIDE, "the drawing has no such view"))?;
        let view = d.views.get_mut(i).map(Arc::make_mut).ok_or_else(|| bad(HIDE, "the view no longer exists"))?;
        let rule = view.centre_marks.as_mut().ok_or_else(|| bad(HIDE, "automatic centre marks are disabled on this view"))?;
        if rule.exclude.contains(&edge) {
            return Ok(false);
        }
        rule.exclude.push(edge);
        Ok(true)
    })?;
    answer(s, HIDE, id, changed)
}

/// The automatic marks each of `views`, just made, starts with ([`Drawing::auto_marks_for_new`]),
/// in the order given, so a view made from another reads its parent's first. A view whose marks
/// can't be read (another design or configuration, a broken view, one that can't be resolved), or that
/// draws a flat pattern, starts without them. Called inside the edit that adds the views, so it is one undo step.
///
/// [`Drawing::auto_marks_for_new`]: solidcraft_doc::drawing::Drawing::auto_marks_for_new
pub(crate) fn start_new_views(d: &mut solidcraft_doc::drawing::Drawing, views: &[u64]) {
    for &id in views {
        let Some(view) = d.view(id) else { continue };
        let readable = view.breaks.is_none()
            && crate::drawing_view::no_model_edges(view).is_none()
            && d.resolve_view(id).is_ok()
            && crate::drawing_view::unsupported_centre_view(d, id).is_none();
        let Some(marks) = d.auto_marks_for_new(id).filter(|_| readable) else { continue };
        if let Some(view) = d.view_index(id).and_then(|i| d.views.get_mut(i)) {
            Arc::make_mut(view).centre_marks = Some(marks);
        }
    }
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ViewParams = crate::schema::read(INSPECT, p)?;
    let id = request.view.resolve(s, INSPECT)?;
    answer(s, INSPECT, id, false)
}

/// Refuses hiding one automatic mark of a flat pattern view: its marks name no edge of the model, which
/// is what an exclusion keeps.
fn check_hides_one(view: &solidcraft_doc::drawing::view::View, cmd: &str) -> Result<()> {
    if crate::drawing_view::no_model_edges(view).is_none() {
        return Ok(());
    }
    Err(bad(cmd, "not supported yet: hiding one automatic centre mark of a flat pattern view: turn the rule off and mark the holes you want"))
}

fn exclude(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ExcludeParams = crate::schema::read(EXCLUDE, p)?;
    let id = request.view.resolve(s, EXCLUDE)?;
    let view = s.drawing(EXCLUDE)?.view(id).ok_or_else(|| bad(EXCLUDE, "the drawing has no such view"))?;
    if view.centre_marks.is_none() {
        return Err(bad(EXCLUDE, "automatic centre marks are disabled on this view"));
    }
    crate::drawing_view::check_centre_view(s.drawing(EXCLUDE)?, id, "an automatic centre mark exclusion", EXCLUDE)?;
    check_hides_one(view, EXCLUDE)?;
    let edge: ModelEdge = match (request.edge, request.reference) {
        (Some(edge), None) => s.doc.edge_reference(&s.model, &edge.pick, &edge.path).map_err(|e| bad(EXCLUDE, e.to_string()))?,
        (None, Some(reference)) => serde_json::from_value(reference).map_err(|e| bad(EXCLUDE, format!("`reference`: {e}")))?,
        _ => return Err(bad(EXCLUDE, "give `edge` or `reference`, not both")),
    };
    let sources = crate::drawing_scene::excludable_automatic_marks(s, id).map_err(|e| bad(EXCLUDE, e.to_string()))?;
    if !sources.iter().any(|sources| sources.contains(&edge)) {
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
    let (mut circles, mut absent, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    let kinds = d.auto_kinds(id);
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
                bolt_circles(&candidates, &basis).map(|found| (found, basis, candidates)).map_err(|e| bad(cmd, e.to_string()))
            });
            match found {
                // Bolt circles and hole grids' lines are listed only while the view's kinds draw them.
                Ok((found, basis, candidates)) => {
                    if kinds.patterns {
                        let world = |p: cad_values::Vec2| -> [f64; 3] { basis.to_world(p).into() };
                        lines = grid_lines(&candidates, &basis)
                            .iter()
                            .map(|line| GridLineResult { ends: line.ends.map(world), marks: line.holes.len() })
                            .collect();
                    }
                    let found = if kinds.bolt_circles { found } else { Default::default() };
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
        kinds: view.centre_marks.as_ref().map(|_| serde_json::to_value(kinds)).transpose().map_err(EngineError::from)?,
        own_kinds: view.centre_marks.as_ref().is_some_and(|rule| rule.kinds.is_some()),
        bolt_circles: circles,
        no_bolt_circle: absent,
        grid_lines: lines,
        param_warnings: Vec::new(),
    })
    .map_err(|e| EngineError::Other(e.to_string()))
}
