//! Extremum (SOLID ▸ CONSTRUCT, #32752): a construction point where a body, or some of its faces
//! and edges, is highest along a direction (Linear), or farthest from or nearest to an axis
//! (Cylindrical) or a point (Spherical). The Type row changes the method, keeping the picks; the
//! picks never choose it, since a line serves as a direction and as an axis alike. The form reads
//! from the top: the Type, the element searched, the direction, axis or point, then two optional
//! directions that narrow a tie, each with its Min and Max. A distance can need a third, so one
//! shows where the two leave a tie. A tie that is left is the preview's error: OK waits.

use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::cmd::ExtremumTie;
use solidcraft_engine::doc::construct::GeoRef;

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

/// What a tie is worked out from: the form's parameters, the design
/// ([`crate::dialogs::measured_design`]) and the extremum edited.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Asked {
    params: Value,
    design: (String, usize, u64),
    editing: Option<u64>,
}

/// The form's own state: the method, and which end of each measure it takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Extremum {
    /// The method, an index into [`METHODS`].
    pub method: usize,
    /// The first measure takes its least: the bottom along the direction, the nearest.
    pub min: bool,
    /// Each Then row takes the least along its direction.
    pub then_min: [bool; 3],
    /// The tie the form's parameters leave, and what it was found for: worked out again only
    /// when that changes.
    pub(crate) tie: Option<(Asked, Option<ExtremumTie>)>,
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
fn then_key(row: usize) -> &'static str {
    ["then.0", "then.1", "then.2"].get(row).copied().unwrap_or("then")
}

/// The key input `index`'s saved reference is kept under in an edit: the direction, axis or
/// centre's, or a Then row's. What is searched is a list of its own ([`searched`]).
pub(crate) fn reference_key(e: &Extremum, index: usize) -> Option<&'static str> {
    match index {
        0 => None,
        1 => Some(e.measure_key()),
        _ => (index - 2 < e.most_then()).then(|| then_key(index - 2)),
    }
}

/// Whether input `index` holds a pick, or an edit's saved reference that no pick can show.
fn filled(d: &Dialog, e: &Extremum, index: usize) -> bool {
    d.inputs.get(index).is_some_and(|i| !i.items.is_empty()) || reference_key(e, index).is_some_and(|key| d.extra.contains_key(key))
}

/// The next direction a tie asks for: the first that is empty. `None` while nothing ties.
fn next_direction(d: &Dialog, e: &Extremum) -> Option<usize> {
    (2..d.inputs.len()).find(|i| e.is_tied() && !filled(d, e, *i))
}

/// Whether input `index` still asks for a pick: what is searched and the direction, axis or
/// centre do while empty, and a direction that narrows a tie only where a tie asks for it.
pub(crate) fn needs_pick(d: &Dialog, e: &Extremum, index: usize) -> bool {
    if index < 2 { !filled(d, e, index) } else { next_direction(d, e) == Some(index) }
}

/// The key the pick a saved reference was shown as is kept under.
fn shown_key(key: &str) -> String {
    format!("{key}:shown")
}

/// The keys the saved parts of the Element row that can no longer be shown are kept under: all of
/// them, and those whose red rows are left, in the rows' order.
const GONE: &str = "of:gone";
const LEFT: &str = "of:left";

/// The saved reference's own point: where a face or an edge was picked.
fn picked_at(g: &GeoRef) -> Option<Vec3> {
    match g {
        GeoRef::Face { at, .. } | GeoRef::Edge { at, .. } => Some(*at),
        _ => None,
    }
}

/// The red row `row` of the Element list is removed: its saved part goes with it.
pub(crate) fn part_removed(extra: &mut Map<String, Value>, row: usize) {
    if let Some(Value::Array(left)) = extra.get_mut(LEFT)
        && row < left.len()
    {
        left.remove(row);
    }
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

/// A direction row as it moves to another method: its pick, its Min or Max, and an edit's saved
/// reference with the pick that was shown for it.
struct Direction {
    items: Vec<Sel>,
    min: bool,
    saved: Option<Value>,
    shown: Option<Value>,
}

/// The directions of a method, in order: each one's input and the key of its saved reference. A
/// linear extremum's own direction is its first.
fn direction_rows(e: &Extremum) -> Vec<(usize, &'static str)> {
    let own = (e.method == 0).then(|| (1, e.measure_key()));
    own.into_iter().chain((0..e.most_then()).map(|row| (2 + row, then_key(row)))).collect()
}

/// Change the method, keeping what is searched and the directions picked, each with its Min or
/// Max and an edit's saved reference: a linear extremum's direction is a distance's first Then
/// row and back; an axis or a centre goes, and its end with it.
pub fn set_method(d: &mut Dialog, method: usize) {
    let Kind::Extremum(e) = &mut d.kind else { return };
    if e.method == method || method >= METHODS.len() {
        return;
    }
    let end = |e: &Extremum, input: usize| if input == 1 { e.min } else { e.then_min.get(input - 2).copied().unwrap_or(false) };
    let directions: Vec<Direction> = direction_rows(e)
        .into_iter()
        .map(|(input, key)| Direction {
            items: d.inputs.get(input).map(|i| i.items.clone()).unwrap_or_default(),
            min: end(e, input),
            saved: d.extra.remove(key),
            shown: d.extra.remove(&shown_key(key)),
        })
        .collect();
    // An edit keeps what is searched; the axis or centre that goes takes its saved reference.
    d.extra.retain(|k, _| k == "of" || k == GONE || k == LEFT || k == &shown_key("of"));
    e.method = method;
    (e.min, e.then_min) = (false, [false; 3]);
    let searched = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    d.inputs = inputs(e);
    if let Some(input) = d.inputs.first_mut() {
        input.items = searched;
    }
    for ((input, key), direction) in direction_rows(e).into_iter().zip(directions) {
        if input == 1 {
            e.min = direction.min;
        } else if let Some(min) = e.then_min.get_mut(input - 2) {
            *min = direction.min;
        }
        if let Some(i) = d.inputs.get_mut(input) {
            i.items = direction.items;
        }
        if let Some(saved) = direction.saved {
            d.extra.insert(key.to_string(), saved);
        }
        if let Some(shown) = direction.shown {
            d.extra.insert(shown_key(key), shown);
        }
    }
    d.active = 0;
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
    !filled(d, e, THIRD) && next_direction(d, e) != Some(THIRD)
}

/// What an empty direction row says: Optional, or nothing of its own (so Select) where a tie
/// asks for this one next.
pub(crate) fn empty_prompt(d: &Dialog, inp: &SelInput) -> Option<&'static str> {
    let Kind::Extremum(e) = &d.kind else { return None };
    let rows = d.inputs.get(2..)?;
    let row = rows.iter().position(|i| i.label == inp.label)?;
    (next_direction(d, e) != Some(2 + row)).then(|| tr!("ui.extremum.optional"))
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
    // While it is hidden a click in the view is no pick for it, nor for the rows above.
    if !third && d.active == THIRD {
        d.active = d.inputs.len();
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

/// What the Element row searches. An edit keeps the saved reference of each pick it was shown
/// with, and every saved part that is gone until its red row is removed, so none is dropped
/// unasked and the point keeps failing for it; a new pick joins them.
fn searched(app: &SolveApp, d: &Dialog, picked: &[Sel]) -> Result<Value, String> {
    fn kept<T: serde::de::DeserializeOwned>(d: &Dialog, key: &str) -> Vec<T> {
        d.extra.get(key).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
    }
    let gone: Vec<GeoRef> = kept(d, GONE);
    // Clearing the list takes every row.
    let left: Vec<GeoRef> = if d.missing_edges.is_empty() { Vec::new() } else { kept(d, LEFT) };
    let shown: Vec<Sel> = kept(d, &shown_key("of"));
    let saved: Vec<GeoRef> = kept(d, "of");
    // Nothing changed: the list as it was saved, in its order.
    if !saved.is_empty() && picked == shown.as_slice() && left.len() == gone.len() {
        return serde_json::to_value(&saved).map_err(|e| e.to_string());
    }
    let there: Vec<&GeoRef> = saved.iter().filter(|g| !gone.contains(g)).collect();
    let mut of = picked
        .iter()
        .map(|sel| match shown.iter().position(|s| s == sel).and_then(|i| there.get(i)) {
            Some(g) => serde_json::to_value(g).map_err(|e| e.to_string()),
            None => part(app, sel),
        })
        .collect::<Result<Vec<_>, _>>()?;
    for g in &left {
        of.push(serde_json::to_value(g).map_err(|e| e.to_string())?);
    }
    if of.is_empty() {
        return Err(tr!("ui.extremum.pick_of").to_string());
    }
    Ok(Value::Array(of))
}

/// The command the form runs, and its parameters.
pub fn commands(app: &SolveApp, d: &Dialog) -> Result<Vec<(String, Value)>, String> {
    let Kind::Extremum(e) = &d.kind else { return Ok(Vec::new()) };
    let picked = d.inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
    let of = searched(app, d, picked)?;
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
        let Some(dir) = reference(app, &d.extra, then_key(row), d.inputs.get(2 + row).and_then(|i| i.items.first()))? else { continue };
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
    use solidcraft_engine::doc::construct::{End, Extremum as Measure, PointDef};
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
        keep(&mut d, then_key(row), 2 + row, &t.dir);
    }
    // What is searched: the parts still there as picks, and those that are gone as red rows of
    // the open list, each to be removed by hand ([`searched`]).
    let (mut parts, mut gone) = (Vec::new(), Vec::new());
    for g in of {
        match shown(g) {
            Some(sel) => parts.push(sel),
            None => gone.push(g),
        }
    }
    d.missing_edges = gone.iter().map(|g| picked_at(g).unwrap_or_default()).collect();
    if !gone.is_empty() {
        d.listed = Some(0);
    }
    if let (Ok(saved), Ok(v), Ok(gone)) = (serde_json::to_value(of), serde_json::to_value(&parts), serde_json::to_value(&gone)) {
        d.extra.insert("of".into(), saved);
        d.extra.insert(shown_key("of"), v);
        d.extra.insert(LEFT.into(), gone.clone());
        d.extra.insert(GONE.into(), gone);
    }
    if let Some(input) = d.inputs.first_mut() {
        input.items = parts;
    }
    Some(d)
}

/// A tie being worked out beside the window, and what it was asked for.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Asking {
    asked: Asked,
    worker: crate::starting::Worker<Option<ExtremumTie>>,
}

#[cfg(test)]
impl Asking {
    /// A thread that has finished, for picks no form asks about any more.
    pub(crate) fn finished(ctx: &egui::Context) -> Self {
        let worker = crate::starting::Worker::spawn("extremum-tie", ctx.clone(), || None).unwrap();
        assert!(worker.wait(std::time::Duration::from_secs(60)));
        Asking { asked: Asked { params: Value::Null, design: Default::default(), editing: None }, worker }
    }

    /// A thread that works until the sender is dropped.
    pub(crate) fn busy(ctx: &egui::Context) -> (Self, std::sync::mpsc::Sender<()>) {
        let (stop, stopped) = std::sync::mpsc::channel::<()>();
        let worker = crate::starting::Worker::spawn("extremum-tie", ctx.clone(), move || stopped.recv().ok().and(None)).unwrap();
        (Asking { asked: Asked { params: Value::Null, design: Default::default(), editing: None }, worker }, stop)
    }
}

/// Whether an Extremum form is still working out what ties.
pub(crate) fn asking(app: &SolveApp) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    let running = app.extremum_asking.is_some();
    #[cfg(target_arch = "wasm32")]
    let running = false;
    running && matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Extremum(_)))
}

/// The answer a thread has finished with, and what it was asked for: taken whatever the form asks
/// now, so a finished thread is never left waited for.
#[cfg(not(target_arch = "wasm32"))]
fn answered(app: &mut SolveApp) -> Option<(Asked, Option<ExtremumTie>)> {
    use crate::starting::Poll;
    let asking = app.extremum_asking.take()?;
    match asking.worker.poll() {
        Poll::Running => {
            app.extremum_asking = Some(asking);
            None
        }
        Poll::Done(tie) => Some((asking.asked, tie)),
        Poll::Failed => Some((asking.asked, None)),
    }
}

/// The tie `asked` for, if it is known this frame. A curved part can take long to search, so it is
/// worked out on a thread of its own, one at a time, and a later frame takes it: the window waits
/// only for a quick answer, which most are, so the form does not change twice for one pick.
#[cfg(not(target_arch = "wasm32"))]
fn work_out(app: &mut SolveApp, ctx: &egui::Context, cmd: &str, asked: &Asked) -> Option<Option<ExtremumTie>> {
    use crate::starting::{Poll, Worker};
    const QUICK: std::time::Duration = std::time::Duration::from_millis(20);
    if app.extremum_asking.is_some() {
        return None;
    }
    let Some(question) = solidcraft_engine::cmd::extremum_question(&app.session, cmd, &asked.params, asked.editing) else { return Some(None) };
    let job = question.clone();
    let Ok(worker) = Worker::spawn("extremum-tie", ctx.clone(), move || job.tie()) else { return Some(question.tie()) };
    match worker.wait_for(QUICK) {
        Poll::Done(tie) => Some(tie),
        Poll::Failed => Some(None),
        Poll::Running => {
            app.extremum_asking = Some(Asking { asked: asked.clone(), worker });
            None
        }
    }
}

/// The tie `asked` for: the browser has no thread to work it out on.
#[cfg(target_arch = "wasm32")]
fn work_out(app: &mut SolveApp, _ctx: &egui::Context, cmd: &str, asked: &Asked) -> Option<Option<ExtremumTie>> {
    Some(solidcraft_engine::cmd::extremum_question(&app.session, cmd, &asked.params, asked.editing).and_then(|q| q.tie()))
}

/// The places that tie, over the model: each point a ring, each edge, face outline or circle a
/// line, so the next direction can be chosen to tell them apart.
pub(crate) fn overlay(app: &mut SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj, d: &mut Dialog) {
    let command = commands(app, d).ok().and_then(|c| c.into_iter().next());
    let editing = d.editing.as_ref().map(|(id, _)| *id);
    let Kind::Extremum(e) = &mut d.kind else { return };
    #[cfg(not(target_arch = "wasm32"))]
    let answer = answered(app);
    #[cfg(target_arch = "wasm32")]
    let answer: Option<(Asked, Option<ExtremumTie>)> = None;
    // A pick that is missing asks nothing, so nothing ties.
    let Some((cmd, params)) = command else {
        e.tie = None;
        return;
    };
    let asked = Asked { params, design: crate::dialogs::measured_design(&app.session), editing };
    if e.tie.as_ref().is_none_or(|(of, _)| *of != asked) {
        // An answer for picks that have changed since is dropped.
        let tie = match answer.filter(|(of, _)| *of == asked) {
            Some((_, tie)) => tie,
            None => {
                // Until it is known, the tie of the picks before asks for nothing.
                e.tie = None;
                let Some(tie) = work_out(app, painter.ctx(), &cmd, &asked) else { return };
                tie
            }
        };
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
