//! Extremum (SOLID ▸ CONSTRUCT, #32752): a construction point where a body, or some of its faces
//! and edges, is highest along a direction (Linear), or farthest from or nearest to an axis
//! (Cylindrical) or a point (Spherical). The Type row changes the method, keeping the picks; the
//! picks never choose it, since a line serves as a direction and as an axis alike. The form reads
//! from the top: the Type, the element searched, the direction, axis or point, then two optional
//! directions that narrow a tie, each with its Min and Max. A distance can need a third, so one
//! shows where the two leave a tie. A tie that is left is the preview's error: OK waits.

use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;

use crate::SolveApp;
use crate::dialogs::tool_body::{PickLayout, ToolBody, picks_range, render};
use crate::dialogs::{Dialog, Kind};
use crate::selection::{
    AXES, Accept, BODIES, CONSTRUCTION_POINTS, CURVES, EDGES, FACES, PLANAR_FACES, PLANES, POINTS, SNAP_POINTS, SelInput, VERTICES,
};
use crate::tool_form::Field;

/// The tool, and its methods in the Type row's order.
pub const TOOL: &str = "construct.extremum";
pub const METHODS: [&str; 3] = ["construct.extremum.linear", "construct.extremum.cylindrical", "construct.extremum.spherical"];

/// What an extremum searches.
const OF: Accept = BODIES | FACES | EDGES;
/// A direction: a plane's or a flat face's normal, or a line.
const DIRECTION: Accept = PLANES | PLANAR_FACES | EDGES | AXES | CURVES;
/// An axis: a line, or a round edge's or face's own.
const AXIS: Accept = EDGES | AXES | FACES | CURVES;
/// A point.
const POINT: Accept = VERTICES | POINTS | CONSTRUCTION_POINTS | SNAP_POINTS;

/// A design as it was when something was worked out from it ([`crate::dialogs::measured_design`]).
type Design = (String, usize, u64);

/// The form's own state: the method, and which end of each measure it takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Extremum {
    /// The method, an index into [`METHODS`].
    pub method: usize,
    /// The first measure takes its least: the bottom along the direction, the nearest.
    pub min: bool,
    /// Each Then row takes the least along its direction.
    pub then_min: [bool; 3],
    /// The tie the form's parameters leave, and the parameters and the design it was found for:
    /// worked out again only when they change.
    pub(crate) tie: Option<((Value, Design), Option<solidcraft_engine::cmd::ExtremumTie>)>,
    /// The third direction of a distance showed in the last frame.
    third: bool,
}

impl Extremum {
    fn new(method: usize) -> Self {
        Self { method, min: false, then_min: [false; 3], tie: None, third: false }
    }

    /// The command the form runs.
    pub fn command(&self) -> &'static str {
        METHODS.get(self.method).copied().unwrap_or(METHODS[0])
    }

    /// The measure's parameter: `direction`, `axis` or `centre`.
    fn measure_key(&self) -> &'static str {
        match self.method {
            1 => "axis",
            2 => "centre",
            _ => "direction",
        }
    }

    /// How many Then rows the method takes: a linear extremum's own direction is the first of
    /// three.
    fn most_then(&self) -> usize {
        if self.method == 0 { 2 } else { 3 }
    }

    /// Whether the picks last drawn leave a tie.
    fn is_tied(&self) -> bool {
        matches!(self.tie, Some((_, Some(_))))
    }
}

/// The key a Then row's saved reference is kept under in an edit.
fn then_key(row: usize) -> String {
    format!("then.{row}")
}

/// The key the pick a saved reference was shown as is kept under.
fn shown_key(key: &str) -> String {
    format!("{key}:shown")
}

/// The form's inputs for `e`: what is searched, the measure's reference, then the Then rows.
fn inputs(e: &Extremum) -> Vec<SelInput> {
    let measure = match e.method {
        1 => SelInput::new("Axis", AXIS, false),
        2 => SelInput::new("Center", POINT, false),
        _ => SelInput::new("Direction", DIRECTION, false),
    };
    let mut out = vec![SelInput::new("Element", OF, true), measure];
    // A linear extremum's own direction is its first.
    let labels = if e.method == 0 { ["Direction 2", "Direction 3", ""] } else { ["Direction 1", "Direction 2", "Direction 3"] };
    out.extend(labels.iter().take(e.most_then()).map(|label| SelInput::new(label, DIRECTION, false)));
    out
}

/// The tool, or one of its methods, opens on that method: Linear for the tool.
pub fn start(_app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    let method = if id == TOOL { 0 } else { METHODS.iter().position(|m| *m == id)? };
    let e = Extremum::new(method);
    let inputs = inputs(&e);
    Some((Kind::Extremum(e), inputs))
}

/// Change the method, keeping what is searched and the directions picked, each with its Min or
/// Max: a linear extremum's direction is a distance's first Then row and back; an axis or a
/// centre goes, and its end with it.
pub fn set_method(d: &mut Dialog, method: usize) {
    let Kind::Extremum(e) = &mut d.kind else { return };
    if e.method == method || method >= METHODS.len() {
        return;
    }
    let was_linear = e.method == 0;
    e.method = method;
    let mut ends: Vec<bool> = e.then_min.to_vec();
    if was_linear {
        ends.insert(0, std::mem::take(&mut e.min));
    } else if method == 0 {
        e.min = ends.remove(0);
    }
    ends.resize(e.then_min.len(), false);
    for (flag, end) in e.then_min.iter_mut().zip(ends) {
        *flag = end;
    }
    let e = e.clone();
    let was = std::mem::replace(&mut d.inputs, inputs(&e));
    let items = |i: usize| was.get(i).map(|input| input.items.clone()).unwrap_or_default();
    // Every direction picked, in order: a linear extremum's own first.
    let mut directions: Vec<Vec<Sel>> = Vec::new();
    if was_linear {
        directions.push(items(1));
    }
    directions.extend((2..was.len()).map(items));
    let measure = if method == 0 {
        if directions.is_empty() { Vec::new() } else { directions.remove(0) }
    } else if was_linear {
        Vec::new()
    } else {
        let accept = d.inputs.get(1).map_or(0, |i| i.accept);
        items(1).into_iter().filter(|s| fits(accept, s)).collect()
    };
    if let Some(input) = d.inputs.get_mut(1) {
        input.items = measure;
    }
    for (input, picked) in d.inputs.iter_mut().skip(2).zip(directions) {
        input.items = picked;
    }
    if let Some(input) = d.inputs.first_mut() {
        input.items = items(0);
    }
    // An edit's saved references were the old rows': the picks stand for themselves now.
    d.extra.retain(|k, _| k == "of" || k == &shown_key("of"));
    d.active = 0;
}

/// Whether `accept` takes `sel`.
fn fits(accept: Accept, sel: &Sel) -> bool {
    crate::dialogs::fits(accept, sel)
}

/// The input of the third direction of a distance.
const THIRD: usize = 4;

/// Whether the input is the third direction of a distance while nothing asks for it: it shows
/// once the two before it are filled and still leave a tie, and stays while it holds a pick.
pub(crate) fn hidden_input(d: &Dialog, index: usize) -> bool {
    let Kind::Extremum(e) = &d.kind else { return false };
    if index != THIRD {
        return false;
    }
    let filled = |i: usize| d.inputs.get(i).is_some_and(|input| !input.items.is_empty());
    let held = filled(THIRD) || d.extra.contains_key(&then_key(2));
    !held && !(e.is_tied() && filled(2) && filled(3))
}

/// What an empty direction row says: Optional, or nothing of its own (so Select) where a tie
/// asks for this one next.
pub(crate) fn empty_prompt(d: &Dialog, inp: &SelInput) -> Option<&'static str> {
    let Kind::Extremum(e) = &d.kind else { return None };
    let rows = d.inputs.get(2..)?;
    let row = rows.iter().position(|i| i.label == inp.label)?;
    let next = rows.iter().position(|i| i.items.is_empty());
    (!e.is_tied() || next != Some(row)).then(|| tr!("ui.extremum.optional"))
}

/// The form from the top: the Type, the element searched, the direction, axis or point, then the
/// directions that narrow a tie, each pick with its Min and Max under it.
pub fn body_rows(d: &mut Dialog, host: &mut impl ToolBody, s: &solidcraft_engine::Session) {
    let Kind::Extremum(e) = &d.kind else { return };
    let mut method = e.method;
    let labels: Vec<&str> =
        METHODS.iter().map(|id| solidcraft_engine::find_command(id).map_or(*id, |c| solidcraft_ui_text::tr_command(c.id, c.label))).collect();
    render(host, [Field::choice("extremum_method", "Type", &mut method, &labels)]);
    set_method(d, method);
    picks_range(host, d, s, 0..1, PickLayout::Inline);
    picks_range(host, d, s, 1..2, PickLayout::Inline);
    if let Kind::Extremum(e) = &mut d.kind {
        end_row(host, "extremum_end", &mut e.min);
    }
    // A third direction that a tie brings up is the next to pick.
    let third = d.inputs.len() > THIRD && !hidden_input(d, THIRD);
    if let Kind::Extremum(e) = &mut d.kind
        && std::mem::replace(&mut e.third, third) != third
        && third
        && d.inputs.get(THIRD).is_some_and(|i| i.items.is_empty())
    {
        d.active = THIRD;
    }
    for (row, id) in ["extremum_then_end_1", "extremum_then_end_2", "extremum_then_end_3"].into_iter().enumerate() {
        let input = 2 + row;
        if input >= d.inputs.len() || hidden_input(d, input) {
            break;
        }
        picks_range(host, d, s, input..input + 1, PickLayout::Inline);
        if let Kind::Extremum(e) = &mut d.kind
            && let Some(min) = e.then_min.get_mut(row)
        {
            end_row(host, id, min);
        }
    }
}

/// The Min and Max under a pick: which end of its measure is taken.
fn end_row(host: &mut impl ToolBody, id: &str, min: &mut bool) {
    let mut max = !*min;
    render(host, [Field::binary(id, "Extreme", &mut max, ["Min", "Max"]).with_help(tr!("ui.extremum.end_tip"))]);
    *min = !max;
}

/// A row's reference: the saved one while the row still shows the pick it was saved with (or
/// is empty and the saved one could not be shown), else the pick's own.
fn reference(app: &SolveApp, extra: &Map<String, Value>, key: &str, sel: Option<&Sel>) -> Result<Option<Value>, String> {
    let saved = extra.get(key);
    let shown = extra.get(&shown_key(key)).and_then(|v| serde_json::from_value::<Sel>(v.clone()).ok());
    match (sel, saved) {
        (Some(sel), Some(saved)) if shown.as_ref() == Some(sel) => Ok(Some(saved.clone())),
        (Some(sel), _) => crate::dialogs::construct_ref(app, sel).map(Some),
        (None, Some(saved)) if shown.is_none() => Ok(Some(saved.clone())),
        (None, _) => Ok(None),
    }
}

/// What is searched, as the commands take it: a body by name, a face or an edge.
fn part(app: &SolveApp, sel: &Sel) -> Result<Value, String> {
    match sel {
        Sel::Body { name } => Ok(json!({"body": name})),
        other => crate::dialogs::construct_ref(app, other),
    }
}

/// The command the form runs, and its parameters.
pub fn commands(app: &SolveApp, d: &Dialog) -> Result<Vec<(String, Value)>, String> {
    let Kind::Extremum(e) = &d.kind else { return Ok(Vec::new()) };
    let picked = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
    if picked.is_empty() && !d.extra.contains_key("of") {
        return Err(tr!("ui.extremum.pick_of").to_string());
    }
    // An edited list keeps its saved parts while its picks are those it was shown with.
    let shown: Vec<Sel> = d.extra.get(&shown_key("of")).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
    let of = match d.extra.get("of") {
        Some(saved) if picked == shown.as_slice() => saved.clone(),
        _ => Value::Array(picked.iter().map(|sel| part(app, sel)).collect::<Result<Vec<_>, _>>()?),
    };
    let key = e.measure_key();
    let measure = reference(app, &d.extra, key, d.inputs.get(1).and_then(|i| i.items.first()))?.ok_or_else(|| {
        match e.method {
            1 => tr!("ui.extremum.pick_axis"),
            2 => tr!("ui.extremum.pick_centre"),
            _ => tr!("ui.extremum.pick_direction"),
        }
        .to_string()
    })?;
    let mut p = Map::new();
    p.insert("of".into(), of);
    p.insert(key.into(), measure);
    if e.min {
        p.insert("end".into(), json!("min"));
    }
    let mut then = Vec::new();
    for row in 0..e.most_then() {
        let Some(dir) = reference(app, &d.extra, &then_key(row), d.inputs.get(2 + row).and_then(|i| i.items.first()))? else { continue };
        let end = if e.then_min.get(row).copied().unwrap_or(false) { "min" } else { "max" };
        then.push(json!({"dir": dir, "end": end}));
    }
    if !then.is_empty() {
        p.insert("then".into(), Value::Array(then));
    }
    Ok(vec![(e.command().to_string(), Value::Object(p))])
}

/// An extremum point's Edit Feature form: its method, ends and picks as saved, each saved
/// reference kept while its row shows the pick it was shown with.
pub fn for_edit(s: &solidcraft_engine::Session, def: &solidcraft_engine::doc::construct::PointDef) -> Option<Dialog> {
    use solidcraft_engine::doc::construct::{End, Extremum as Measure, GeoRef, PointDef};
    let PointDef::Extremum { of, measure, then } = def else { return None };
    let (method, reference, end) = match measure {
        Measure::Along { dir, end, .. } => (0, dir, end),
        Measure::FromAxis { axis, end } => (1, axis, end),
        Measure::FromPoint { centre, end } => (2, centre, end),
    };
    let mut e = Extremum::new(method);
    e.min = *end == End::Min;
    for (flag, t) in e.then_min.iter_mut().zip(then) {
        *flag = t.end == End::Min;
    }
    let mut d = Dialog::new(Kind::Extremum(e.clone()), inputs(&e));
    let shown = |g: &GeoRef| match g {
        GeoRef::Body { body } => Some(Sel::Body { name: body.0.clone() }),
        other => crate::dialogs::saved_pick(s, other),
    };
    let keep = |d: &mut Dialog, key: &str, input: usize, g: &GeoRef| {
        let Ok(saved) = serde_json::to_value(g) else { return };
        if let Some(sel) = shown(g) {
            if let Ok(v) = serde_json::to_value(&sel) {
                d.extra.insert(shown_key(key), v);
            }
            if let Some(i) = d.inputs.get_mut(input) {
                i.items = vec![sel];
            }
        }
        d.extra.insert(key.to_string(), saved);
    };
    keep(&mut d, e.measure_key(), 1, reference);
    for (row, t) in then.iter().enumerate().take(e.most_then()) {
        keep(&mut d, &then_key(row), 2 + row, &t.dir);
    }
    // What is searched: the parts still there. The whole saved list is kept until they are picked
    // anew, so one that is gone is never dropped unasked: the point keeps failing for it.
    let parts: Vec<Sel> = of.iter().filter_map(shown).collect();
    if let (Ok(saved), Ok(v)) = (serde_json::to_value(of), serde_json::to_value(&parts)) {
        d.extra.insert("of".into(), saved);
        d.extra.insert(shown_key("of"), v);
    }
    if let Some(input) = d.inputs.first_mut() {
        input.items = parts;
    }
    Some(d)
}

/// The places that tie, over the model: each point a ring, each edge, face outline or circle a
/// line, so the next direction can be chosen to tell them apart.
pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj, d: &mut Dialog) {
    let Ok(cmds) = commands(app, d) else { return };
    let Some((cmd, params)) = cmds.into_iter().next() else { return };
    let editing = d.editing.as_ref().map(|(id, _)| *id);
    let Kind::Extremum(e) = &mut d.kind else { return };
    let asked = (params, crate::dialogs::measured_design(&app.session));
    if e.tie.as_ref().is_none_or(|(of, _)| *of != asked) {
        let tie = solidcraft_engine::cmd::extremum_tie(&app.session, &cmd, &asked.0, editing);
        e.tie = Some((asked, tie));
    }
    let Some((_, Some(tie))) = &e.tie else { return };
    let t = solidcraft_theme::Tokens::get();
    let line = egui::Stroke::new(2.5, t.warning);
    for poly in &tie.lines {
        let screen: Vec<egui::Pos2> = poly.iter().filter_map(|p| proj.to_screen(*p)).collect();
        for pair in screen.windows(2) {
            if let [a, b] = pair {
                painter.line_segment([*a, *b], line);
            }
        }
    }
    for p in &tie.points {
        if let Some(at) = proj.to_screen(*p) {
            painter.circle_filled(at, 4.0, t.warning);
            painter.circle_stroke(at, 6.0, egui::Stroke::new(1.5, t.warning));
        }
    }
}

/// Whether `error` says that several places tie: one more direction is wanted, and nothing failed,
/// so the form shows it as a hint with nothing to report.
pub(crate) fn tied(error: &str) -> bool {
    error.contains(solidcraft_engine::doc::construct::NOT_ONE_POINT)
}
