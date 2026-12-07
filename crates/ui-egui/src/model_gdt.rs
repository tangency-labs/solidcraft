//! The model's GD&T tools (RFC 0025, S1c): Feature Control Frame and Datum Feature, on the Annotate
//! tab's GD&T group, place frames and datums on the model as the drawing's tools place them on a
//! sheet, with the model's own controls.
//!
//! - Any tool on the Annotate tab enters Annotate mode (`annotation.begin`) on the plane the view
//!   looks at, when the design has it; Finish or Cancel on the tab, or Esc twice, leaves it, and
//!   Finish keeps what was done in it as one undo step, as Finish Sketch does.
//!
//! - Feature is a pick box like any other tool's: a face or an edge, picked in the view (or selected
//!   before the tool started). Esc cancels; Enter or OK adds it.
//! - It goes on an annotation plane, chosen in Plane: the design's planes and the six standard views'
//!   (a view's plane is made with it on OK, one undo step with it). Until it is placed, Plane follows
//!   the screen: the plane the view looks at most squarely, a plane the design has before a new one.
//! - Once Feature is picked, the box follows the pointer on that plane and a click places it; Move
//!   places it again. The fields are the drawing's own editor ([`gdt::fields`]), never a copy.
//! - A click on a placed frame or datum opens the same tool on it: OK runs `annotation.frame.edit` or
//!   `annotation.datum.edit`, and a new pick in Feature changes what it controls.
//! - Dimension: the sketch Dimension command, outside a sketch (its button in Annotate, its key in
//!   the model), runs the same tool on a plane. Pick one or two edges or vertices, click to place the
//!   text, OK: `sketch.dimension` with the plane as the sketch, as a sketch dimension is made. Its
//!   value is then edited, dragged and toleranced as any shown sketch dimension is.

use cad_values::{Plane, Vec2, Vec3};
use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::annotations::AnnotationPlane;
use solidcraft_engine::drawing_scene;
use solidcraft_engine::geom::gdt::{self as rules, Standard, Style};
use solidcraft_engine::geom::prelude::*;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind as DialogKind, tool_body::ToolBody};
use crate::drawing_workspace::gdt::{self, Draft, Given, Kind};
use crate::model_annotations;
use crate::selection::{self, SelInput};
use crate::tool_form::Field;
use crate::viewport::{Hit, Proj};

/// The tools' ids: their ribbon buttons, and the commands a new one runs.
pub(crate) const DATUM: &str = "annotation.datum.add";
pub(crate) const FRAME: &str = "annotation.frame.add";

/// What Feature takes: the face or edge a frame controls, or a datum is.
const FEATURE: selection::Accept = selection::FACES | selection::EDGES;

/// The sketch Dimension command, which outside a sketch dimensions on a plane.
pub(crate) const DIMENSION: &str = "sketch.dimension";

/// What a plane dimension measures: one or two edges or vertices.
const MEASURE: selection::Accept = selection::EDGES | selection::VERTICES;

/// The standard views a new plane can be square to, as `annotation.plane.add {on: {view}}` names them.
const VIEWS: [(&str, &str); 6] = [("front", "Front"), ("top", "Top"), ("right", "Right"), ("back", "Back"), ("bottom", "Bottom"), ("left", "Left")];

/// The root component: the tools annotate the design's own planes.
const COMPONENT: u64 = 0;

/// The plane a frame or datum goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum On {
    /// An annotation plane the design has.
    Plane(u64),
    /// A standard view's plane, made with it on OK.
    View(&'static str),
}

/// What the tool places.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    /// A datum feature or a feature control frame, by the drawing's GD&T fields.
    Gdt,
    /// A plane dimension: its value and tolerance are the sketch dimension's own, edited once it
    /// is placed, so the GD&T fields go unused.
    Dimension,
}

/// One frame or datum being placed, or a placed one being edited; or a plane dimension.
#[derive(Clone, Debug)]
pub struct Tool {
    pub(crate) what: What,
    /// Its fields, as the drawing's editor keeps them.
    pub(crate) fields: Draft,
    /// The placed one being edited.
    pub(crate) editing: Option<u64>,
    /// Its plane: None follows the screen until it is placed.
    pub(crate) on: Option<On>,
    /// Where it goes, in mm on its plane: a frame's lower-left corner, a datum box's lower middle.
    pub(crate) at: Option<[f64; 2]>,
    /// The next click in the view places it again.
    pub(crate) moving: bool,
    /// The point clicked for Feature's pick, with that pick: a face's leader ends there.
    pub(crate) clicked: Option<(Sel, [f64; 3])>,
}

impl Tool {
    fn new(kind: Kind) -> Tool {
        Tool { what: What::Gdt, fields: Draft::new(kind), editing: None, on: None, at: None, moving: false, clicked: None }
    }

    /// The command a new one runs, and the ribbon button that starts the tool.
    fn tool(&self) -> &'static str {
        if self.what == What::Dimension {
            return DIMENSION;
        }
        match self.fields.kind {
            Kind::Frame => FRAME,
            Kind::Datum => DATUM,
        }
    }

    /// The command OK runs, which names the window: the add, or the edit of a placed one.
    pub(crate) fn command(&self) -> &'static str {
        if self.what == What::Dimension {
            return DIMENSION;
        }
        match (self.fields.kind, self.editing.is_some()) {
            (Kind::Frame, false) => FRAME,
            (Kind::Datum, false) => DATUM,
            (Kind::Frame, true) => "annotation.frame.edit",
            (Kind::Datum, true) => "annotation.datum.edit",
        }
    }

    /// The command that names the window and its help: a plane dimension's window has its own
    /// title instead, not the sketch tool's name.
    pub(crate) fn dialog_command(&self) -> Option<&'static str> {
        (self.what == What::Gdt).then(|| self.command())
    }

    /// The window's title.
    pub(crate) fn title(&self) -> &'static str {
        if self.what == What::Dimension {
            return "ui.model_gdt.dimension_title";
        }
        match self.fields.kind {
            Kind::Frame => "ui.drawing_gdt.frame_title",
            Kind::Datum => "ui.drawing_gdt.datum_title",
        }
    }

    /// Whether the next click in the view places it: once what it controls is known, until placed.
    fn placing(&self, inputs: &[SelInput]) -> bool {
        let known = self.editing.is_some() || !selection::items(inputs, 0).is_empty();
        known && (self.moving || self.at.is_none())
    }
}

/// The tools: Feature to pick, then the place, then the fields.
pub fn start(app: &SolveApp, id: &str) -> Option<(DialogKind, Vec<SelInput>)> {
    let kind = match id {
        DATUM => Kind::Datum,
        FRAME => Kind::Frame,
        _ => return None,
    };
    let mut tool = Tool::new(kind);
    tool.on = mode_plane(app);
    if kind == Kind::Datum {
        tool.fields.letters = next_letter(app).unwrap_or_default();
    }
    let feature = SelInput::new("ui.model_gdt.feature", FEATURE, false).tip(match kind {
        Kind::Frame => "ui.model_gdt.feature_frame_tip",
        Kind::Datum => "ui.model_gdt.feature_datum_tip",
    });
    Some((DialogKind::ModelGdt(Box::new(tool)), vec![feature]))
}

/// In Annotate mode, a new one goes on the mode's plane; Plane can still choose another.
fn mode_plane(app: &SolveApp) -> Option<On> {
    app.session.annotation_plane_active().filter(|id| model_annotations::plane_of(app, *id).is_some()).map(On::Plane)
}

/// The Annotate tab's tools, which enter Annotate mode: its GD&T tools wherever they are started
/// from, and any other tool when it is started from the tab.
pub(crate) fn enters_mode(app: &SolveApp, id: &str) -> bool {
    // The 3D Brush draws in its own ink sketch, with its own Finish.
    if id == crate::brush_3d::COMMAND {
        return false;
    }
    matches!(id, DATUM | FRAME)
        || (app.ui.tab == "ANNOTATE"
            && crate::workspace::SECTIONS.iter().any(|s| s.tab == "ANNOTATE" && s.panel != "FINISH ANNOTATE" && s.ids.contains(&id)))
}

/// Starting tool `id`: an Annotate tab tool enters Annotate mode first, on the annotation plane the
/// view looks at when the design has one (none: the tool's Plane picks it).
pub(crate) fn enter_mode_for(app: &mut SolveApp, id: &str) {
    if app.session.annotating() || !enters_mode(app, id) {
        return;
    }
    let offered = planes(app);
    let plane = match facing(app, &offered) {
        Some(On::Plane(plane)) => Some(plane),
        _ => None,
    };
    match app.run("annotation.begin", json!({ "plane": plane })) {
        // The tab shows its Finish and Cancel, as a sketch shows the Sketch tab.
        Ok(_) if crate::workspace::visible_tabs(app).contains(&"ANNOTATE") => app.ui.tab = "ANNOTATE".into(),
        Ok(_) => {}
        Err(why) => app.set_status(why, true),
    }
}

/// Whether the Dimension command dimensions on a plane here: in Annotate mode, or on the Annotate
/// tab, whose tools enter it, with no sketch open, in the model's own view. Anywhere else it is the
/// sketch's Dimension, as before.
pub(crate) fn dimensions_on_a_plane(app: &SolveApp) -> bool {
    (app.session.annotating() || app.ui.tab == "ANNOTATE")
        && crate::workspace::focused_sketch(app).is_none()
        && app.ui.tab != "SKETCH"
        && !crate::drawing_workspace::active(app)
        && !crate::render_workspace::active(app)
}

/// Dimension on a plane: what it measures, then the text's place, then OK.
pub(crate) fn start_dimension(app: &mut SolveApp) {
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
        app.dialog = None;
    }
    app.tool = None;
    let mut tool = Tool::new(Kind::Frame);
    tool.what = What::Dimension;
    tool.on = mode_plane(app);
    let mut measure = SelInput::new("ui.model_gdt.measure", MEASURE, true).tip("ui.model_gdt.measure_tip");
    // Edges or vertices selected before it started are what it measures.
    measure.items = app.session.selection.iter().filter(|s| matches!(s, Sel::Edge { .. } | Sel::Vertex { .. })).take(2).cloned().collect();
    app.dialog = Some(Dialog::new(DialogKind::ModelGdt(Box::new(tool)), vec![measure]));
}

/// Annotate on plane `plane`: Annotate mode, entered on it or with it the active plane now, and
/// the Annotate tab shown.
pub(crate) fn annotate_on(app: &mut SolveApp, plane: u64) {
    match app.run("annotation.begin", json!({ "plane": plane })) {
        Ok(_) if crate::workspace::visible_tabs(app).contains(&"ANNOTATE") => app.ui.tab = "ANNOTATE".into(),
        Ok(_) => {}
        Err(why) => app.set_status(why, true),
    }
}

/// The datum letters the component's datum features have.
fn letters(app: &SolveApp) -> Vec<String> {
    app.session.doc.annotations.planes.iter().filter(|p| p.component == COMPONENT).flat_map(|p| p.datums.iter().map(|d| d.letters.clone())).collect()
}

/// The next datum letter the component has free.
fn next_letter(app: &SolveApp) -> Option<String> {
    let taken = letters(app);
    solidcraft_engine::doc::drawing::gdt::next_letter(taken.iter().map(String::as_str))
}

fn standard(app: &SolveApp) -> Standard {
    app.session.doc.annotations.standard_in_use(COMPONENT, &app.session.doc.units)
}

/// The plane placed frame or datum `id` is on.
fn plane_with(app: &SolveApp, id: u64) -> Option<&AnnotationPlane> {
    app.session.doc.annotations.planes.iter().find(|p| p.frames.iter().any(|f| f.id == id) || p.datums.iter().any(|d| d.id == id))
}

/// Edit placed frame or datum `id` in its tool: its fields, plane and place, and what it controls
/// kept until Feature picks again.
pub(crate) fn edit(app: &mut SolveApp, id: u64) {
    let Some(plane) = plane_with(app, id) else { return };
    let mut tool;
    if let Some(f) = plane.frames.iter().find(|f| f.id == id) {
        tool = Tool::new(Kind::Frame);
        tool.fields.set_frame(f.characteristic, &f.zone, &f.datums);
        tool.at = Some(f.at);
    } else if let Some(d) = plane.datums.iter().find(|d| d.id == id) {
        tool = Tool::new(Kind::Datum);
        tool.fields.letters = d.letters.clone();
        tool.at = Some(d.at);
    } else {
        return;
    }
    tool.editing = Some(id);
    tool.on = Some(On::Plane(plane.id));
    let start = tool.tool();
    if !app.session.selection.is_empty() {
        let _ = app.run("select.clear", json!({}));
    }
    app.start(start);
    if let Some(d) = app.dialog.as_mut().filter(|d| matches!(d.kind, DialogKind::ModelGdt(_))) {
        for input in &mut d.inputs {
            input.items.clear();
        }
        d.kind = DialogKind::ModelGdt(Box::new(tool));
    }
}

/// Delete placed frame or datum `id`, one undo step. A datum's frames stay, and need attention.
pub(crate) fn delete(app: &mut SolveApp, id: u64) {
    let Some(plane) = plane_with(app, id) else { return };
    let (command, key) =
        if plane.frames.iter().any(|f| f.id == id) { ("annotation.frame.delete", "frame") } else { ("annotation.datum.delete", "datum") };
    if editing(app) == Some(id) {
        crate::dialogs::cancel(app);
        app.dialog = None;
    }
    if let Err(why) = app.run(command, json!({ key: id })) {
        app.set_status(why, true);
    }
}

/// The Delete key while the tool edits a placed frame or datum, with no field taking the key:
/// that frame or datum goes, as a selected item does. True when it took the key.
pub(crate) fn delete_editing(app: &mut SolveApp, typing: bool) -> bool {
    match editing(app) {
        Some(id) if !typing => {
            delete(app, id);
            true
        }
        _ => false,
    }
}

/// The placed frame or datum the open tool edits: the view leaves it to the tool's preview.
pub(crate) fn editing(app: &SolveApp) -> Option<u64> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(DialogKind::ModelGdt(k)) => k.editing,
        _ => None,
    }
}

/// Every plane Plane offers: the component's annotation planes, then each standard view's plane the
/// design doesn't have yet. Each with its name.
fn planes(app: &SolveApp) -> Vec<(On, String, Plane)> {
    let mut out: Vec<(On, String, Plane)> = app
        .session
        .doc
        .annotations
        .planes
        .iter()
        .filter(|p| p.component == COMPONENT)
        .filter_map(|p| Some((On::Plane(p.id), p.name.clone(), model_annotations::plane_of(app, p.id)?)))
        .collect();
    for (view, name) in VIEWS {
        let Some(plane) = solidcraft_engine::annotation_view_plane(view) else { continue };
        let same = |o: &Plane| o.origin.dist(plane.origin) < 1e-9 && o.x.dist(plane.x) < 1e-9 && o.y.dist(plane.y) < 1e-9;
        if !out.iter().any(|(_, _, o)| same(o)) {
            let label = solidcraft_ui_text::format("ui.model_gdt.new_plane", &[("name", solidcraft_ui_text::tr_label(name))]);
            out.push((On::View(view), label, plane));
        }
    }
    out
}

/// The plane the view looks at most squarely: a plane the design has, before a new one as square.
fn facing(app: &SolveApp, offered: &[(On, String, Plane)]) -> Option<On> {
    let back = app.cam.back();
    let square = |p: &Plane| solidcraft_kernel::direction_cosine(back.into(), p.normal().into()).map_or(0.0, f64::abs);
    let mut best: Option<(On, f64)> = None;
    for (on, _, plane) in offered {
        let s = square(plane);
        // A plane the design has wins a near tie: the list gives them first.
        if best.is_none_or(|(_, b)| s > b + 1e-6) {
            best = Some((*on, s));
        }
    }
    best.map(|(on, _)| on)
}

/// The plane it goes on now: the one chosen, else the one the view looks at.
fn on(app: &SolveApp, k: &Tool) -> Option<(On, Plane)> {
    match k.on {
        Some(On::Plane(id)) => Some((On::Plane(id), model_annotations::plane_of(app, id)?)),
        Some(On::View(view)) => Some((On::View(view), solidcraft_engine::annotation_view_plane(view)?)),
        None => {
            let offered = planes(app);
            let on = facing(app, &offered)?;
            offered.into_iter().find(|(o, ..)| *o == on).map(|(o, _, p)| (o, p))
        }
    }
}

/// A pick into Feature: a face's leader ends at the point clicked.
pub(crate) fn picked(d: &mut Dialog, hit: &Hit) {
    let first = d.inputs.first().and_then(|i| i.items.first()).cloned();
    if let DialogKind::ModelGdt(k) = &mut d.kind
        && let Some(first) = first
    {
        k.clicked = match hit {
            Hit::Face { point, .. } | Hit::Edge { point, .. } => Some((first, [point.x, point.y, point.z])),
            _ => None,
        };
    }
}

/// Where the leader ends on the model: the point clicked for the pick in Feature, else that pick's
/// own point; a placed one being edited keeps its own until Feature picks again.
fn leader_end(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Option<Vec3> {
    match selection::items(inputs, 0).first() {
        Some(sel) => match (&k.clicked, sel) {
            (Some((clicked, [x, y, z])), _) if clicked == sel => Some(Vec3::new(*x, *y, *z)),
            (_, Sel::Face { point, .. } | Sel::Edge { point, .. }) => Some(*point),
            _ => None,
        },
        None => k.editing.and_then(|id| model_annotations::end_of(app, id)),
    }
}

/// What it controls, as `annotation.*.add` takes it: a face by the point picked on it (where its
/// leader ends), an edge by its own point. None while Feature is empty.
fn controls(k: &Tool, inputs: &[SelInput]) -> Option<Value> {
    let sel = selection::items(inputs, 0).first()?;
    let at = |p: &Vec3| json!([p.x, p.y, p.z]);
    Some(match sel {
        Sel::Face { point, .. } => match &k.clicked {
            Some((clicked, point)) if clicked == sel => json!({"face": point}),
            _ => json!({"face": at(point)}),
        },
        Sel::Edge { point, .. } => json!({"edge": at(point)}),
        _ => return None,
    })
}

/// The tool's panel: Plane, what to do next, Move, then the drawing's GD&T fields.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Tool, inputs: &[SelInput]) -> bool {
    let standard = standard(app);
    // Plane: chosen from the list, or following the screen until it is placed.
    let offered = planes(app);
    let now = on(app, k).map(|(on, _)| on);
    let names: Vec<&str> = offered.iter().map(|(_, name, _)| name.as_str()).collect();
    let before = offered.iter().position(|(o, ..)| Some(*o) == now);
    if k.editing.is_some() {
        let name = before.and_then(|i| names.get(i)).copied().unwrap_or_default();
        host.show([Field::value("model_gdt_plane", "ui.model_gdt.plane", name)]);
    } else if let Some(before) = before {
        let mut chosen = before;
        host.show([Field::choice("model_gdt_plane", "ui.model_gdt.plane", &mut chosen, &names)]);
        if chosen != before
            && let Some((on, ..)) = offered.get(chosen)
        {
            k.on = Some(*on);
        }
    }
    // The step it waits for.
    let hint = if k.what == What::Dimension {
        match (selection::items(inputs, 0).len(), k.placing(inputs)) {
            (0, _) => tr!(app, "ui.model_gdt.pick_dimension"),
            (1, true) => tr!(app, "ui.model_gdt.place_dimension"),
            (_, true) => tr!(app, "ui.model_gdt.place"),
            _ => "",
        }
    } else if k.editing.is_none() && selection::items(inputs, 0).is_empty() {
        match k.fields.kind {
            Kind::Frame => tr!(app, "ui.model_gdt.pick_frame"),
            Kind::Datum => tr!(app, "ui.model_gdt.pick_datum"),
        }
    } else if k.placing(inputs) {
        tr!(app, "ui.model_gdt.place")
    } else {
        ""
    };
    if !hint.is_empty() {
        host.show([Field::hint("model_gdt_step", hint)]);
    }
    if !k.placing(inputs) && k.at.is_some() {
        let mut clicked = false;
        host.show([Field::action("model_gdt_move", "ui.drawing_gdt.move", true, &mut clicked)]);
        if clicked {
            k.moving = true;
        }
    }
    if k.what == What::Dimension {
        return false;
    }
    // The fields: the drawing's own editor.
    let letters = letters(app);
    let own = match (k.fields.kind, k.editing) {
        (Kind::Datum, Some(id)) => plane_with(app, id).and_then(|p| p.datums.iter().find(|d| d.id == id)).map(|d| d.letters.clone()),
        _ => None,
    };
    let naming = own.as_ref().map_or(0, |old| {
        app.session
            .doc
            .annotations
            .planes
            .iter()
            .filter(|p| p.component == COMPONENT)
            .flat_map(|p| &p.frames)
            .filter(|f| f.datums.iter().any(|d| &d.identifier == old))
            .count()
    });
    let given = Given { standard, letters: &letters, own, naming, on_model: true };
    k.fields.refused = None;
    if let Some(chosen) = host.gdt_fields(&mut k.fields, &given)
        && let Err(error) = app.run("annotation.standard", json!({"component": COMPONENT, "standard": chosen}))
    {
        app.set_status(error, true);
    }
    false
}

/// The commands OK runs: the new view plane's `annotation.plane.add` when it goes on one (its
/// plane is then the one that command makes), and the add or the edit.
pub fn commands(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    if k.what == What::Dimension {
        return dimension_commands(app, k, inputs);
    }
    let controls = controls(k, inputs);
    if k.editing.is_none() && controls.is_none() {
        return Err(tr!(app, "ui.model_gdt.pick_first").into());
    }
    let Some(at) = k.at.filter(|_| !k.moving) else { return Err(tr!(app, "ui.model_gdt.place_first").into()) };
    if let Some(problem) = k.fields.problem(standard(app)) {
        return Err(problem);
    }
    let mut set = match k.fields.kind {
        Kind::Frame => gdt::frame_values(&k.fields.frame(standard(app))?),
        Kind::Datum => json!({"letters": k.fields.letters}),
    };
    set["at"] = json!(at);
    if let Some(controls) = controls {
        set["controls"] = controls;
    }
    if let Some(id) = k.editing {
        let (command, key) = match k.fields.kind {
            Kind::Frame => ("annotation.frame.edit", "frame"),
            Kind::Datum => ("annotation.datum.edit", "datum"),
        };
        return Ok(vec![(command.into(), json!({key: id, "set": set}))]);
    }
    // A new frame leaves an unset projected zone out.
    if set["projected_height_mm"] == json!(0.0)
        && let Some(o) = set.as_object_mut()
    {
        o.remove("projected_height_mm");
    }
    let mut out = Vec::new();
    match on(app, k).map(|(on, _)| on) {
        Some(On::Plane(plane)) => set["plane"] = json!(plane),
        Some(On::View(view)) => {
            out.push(("annotation.plane.add".to_string(), json!({"component": COMPONENT, "on": {"view": view}})));
            set["plane"] = Value::Null;
        }
        None => return Err(tr!(app, "ui.model_gdt.place_first").into()),
    }
    out.push((k.tool().to_string(), set));
    Ok(out)
}

/// What OK runs for a plane dimension: `sketch.dimension` on the plane (made first when it is a new
/// view plane), measuring the edges and vertices picked, its text where it was placed.
fn dimension_commands(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let at3 = |p: &Vec3| json!([p.x, p.y, p.z]);
    let entities: Vec<Value> = selection::items(inputs, 0)
        .iter()
        .filter_map(|sel| match sel {
            Sel::Edge { body, point, .. } => Some(json!({"edge": at3(point), "body": body})),
            Sel::Vertex { body, point } => Some(json!({"vertex": at3(point), "body": body})),
            _ => None,
        })
        .collect();
    if entities.is_empty() {
        return Err(tr!(app, "ui.model_gdt.pick_dimension").into());
    }
    let Some(at) = k.at.filter(|_| !k.moving) else { return Err(tr!(app, "ui.model_gdt.place_first").into()) };
    let mut out = Vec::new();
    let sketch = match on(app, k).map(|(on, _)| on) {
        Some(On::Plane(plane)) => json!(plane),
        Some(On::View(view)) => {
            out.push(("annotation.plane.add".to_string(), json!({"component": COMPONENT, "on": {"view": view}})));
            Value::Null
        }
        None => return Err(tr!(app, "ui.model_gdt.place_first").into()),
    };
    out.push((DIMENSION.to_string(), json!({"sketch": sketch, "entities": entities, "text_at": at})));
    Ok(out)
}

/// OK: the commands, one undo step. The add goes on the plane the plane command made; when the
/// add is refused, that plane goes again.
pub(crate) fn run(app: &mut SolveApp, k: &Tool, inputs: &[SelInput]) -> Result<(), String> {
    let commands = commands(app, k, inputs)?;
    let undo = std::mem::take(&mut app.session.undo);
    let mut made = None;
    let mut result = Ok(());
    for (command, mut params) in commands {
        // The plane the plane command made: a frame's or datum's `plane`, a dimension's `sketch`.
        for key in ["plane", "sketch"] {
            if params.get(key).is_some_and(Value::is_null) {
                params[key] = json!(made);
            }
        }
        match app.run(&command, params) {
            Ok(reply) if command == "annotation.plane.add" => made = reply["plane"].as_u64(),
            Ok(_) => {}
            Err(error) => {
                result = Err(error);
                break;
            }
        }
    }
    if result.is_err()
        && let Some(plane) = made
    {
        let _ = app.run("annotation.plane.delete", json!({"plane": plane}));
    }
    let pushed = std::mem::take(&mut app.session.undo);
    app.session.undo = undo;
    if result.is_ok() {
        // The first change's step goes back to the design from before them all.
        app.session.undo.extend(pushed.into_iter().take(1));
        // In Annotate mode, the plane it went on is the active one now.
        let plane = match (made, on(app, k).map(|(on, _)| on)) {
            (Some(plane), _) | (None, Some(On::Plane(plane))) => Some(plane),
            _ => None,
        };
        if app.session.annotating()
            && plane.is_some()
            && plane != app.session.annotation_plane_active()
            && let Err(why) = app.run("annotation.begin", json!({ "plane": plane }))
        {
            app.set_status(why, true);
        }
    }
    result
}

/// A click in the view: places the open tool's box on its plane while it waits for its place, or,
/// with no tool open, opens the tool on the placed frame or datum clicked. True when it took the
/// click.
pub(crate) fn click(app: &mut SolveApp, proj: &Proj, p: Pos2) -> bool {
    match app.dialog.as_ref() {
        Some(d) => {
            let DialogKind::ModelGdt(k) = &d.kind else { return false };
            if !k.placing(&d.inputs) {
                return false;
            }
            // A dimension measures one or two: a click on an edge or vertex is the second pick.
            let second = k.what == What::Dimension
                && !k.moving
                && selection::items(&d.inputs, 0).len() < 2
                && matches!(app.viewport.hover, Some(Hit::Edge { .. } | Hit::Vertex { .. }));
            if second {
                return false;
            }
            let Some((on, plane)) = on(app, k) else { return false };
            let Some(local) = crate::dim_view::on_plane(proj, &plane, p) else { return true };
            if let Some(DialogKind::ModelGdt(k)) = app.dialog.as_mut().map(|d| &mut d.kind) {
                k.at = Some([local.x, local.y]);
                k.on = Some(on);
                k.moving = false;
            }
            true
        }
        None => match model_annotations::hit(app, proj, p) {
            Some((id, _)) => {
                edit(app, id);
                true
            }
            None => false,
        },
    }
}

/// Each frame: the open tool's frame or datum as it will stand, on its plane at the pointer while it
/// waits for its place, else at its place, with its leader to what it controls.
pub(crate) fn show(app: &SolveApp, painter: &egui::Painter, proj: &Proj, pointer: Option<Pos2>) {
    let Some(d) = app.dialog.as_ref() else { return };
    let DialogKind::ModelGdt(k) = &d.kind else { return };
    let Some((_, plane)) = on(app, k) else { return };
    let local = match (k.placing(&d.inputs), pointer, k.at) {
        (true, Some(p), _) => crate::dim_view::on_plane(proj, &plane, p),
        (false, _, Some([x, y])) => Some(Vec2::new(x, y)),
        _ => None,
    };
    let Some(local) = local else { return };
    if k.what == What::Dimension {
        // The text's place, with a line from each thing measured: the dimension itself is drawn
        // by the sketch's own code once it is made.
        let Some(at) = proj.to_screen(plane.to_world(local)) else { return };
        let t = Tokens::get();
        for sel in selection::items(&d.inputs, 0) {
            if let Sel::Edge { point, .. } | Sel::Vertex { point, .. } = sel
                && let Some(from) = proj.to_screen(*point)
            {
                painter.line_segment([from, at], egui::Stroke::new(1.0, t.accent));
                painter.circle_filled(from, 3.0, t.accent);
            }
        }
        painter.circle_stroke(at, 6.0, egui::Stroke::new(1.5, t.accent));
        crate::scenario::publish_rect("viewport:model_gdt_preview", egui::Rect::from_center_size(at, egui::vec2(12.0, 12.0)));
        return;
    }
    let standard = standard(app);
    let style = Style { text_height_mm: drawing_scene::gdt::TEXT_HEIGHT_MM };
    let (layout, kind) = match k.fields.kind {
        Kind::Frame => (k.fields.frame(standard).ok().and_then(|f| drawing_scene::gdt::frame_items(&f).ok()), model_annotations::Kind::Frame),
        Kind::Datum => (rules::DatumIdentifier { standard, letters: k.fields.letters.clone() }.layout(style).ok(), model_annotations::Kind::Datum),
    };
    let Some(layout) = layout else { return };
    let Some(at) = proj.to_screen(plane.to_world(local)) else { return };
    let rect = model_annotations::box_rect(kind, at, layout.size_mm);
    let end = leader_end(app, k, &d.inputs).and_then(|e| proj.to_screen(e));
    model_annotations::paint_box(painter, rect, end, kind, &layout, Tokens::get().accent, 1.0);
    crate::scenario::publish_rect("viewport:model_gdt_preview", rect);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    fn tool(h: &Harness, id: &str) -> (Tool, Vec<SelInput>) {
        let (kind, inputs) = start(&h.app, id).unwrap();
        let DialogKind::ModelGdt(k) = kind else { panic!("the GD&T tool") };
        (*k, inputs)
    }

    fn face(x: f64, y: f64, z: f64) -> Sel {
        Sel::Face { body: "Box".into(), index: 0, point: Vec3::new(x, y, z) }
    }

    /// A new datum: Feature, then its place, then OK, which makes the view's plane with it, one
    /// undo step.
    #[test]
    fn a_new_datum_needs_its_feature_and_place_and_makes_its_view_plane_in_one_step() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let (mut k, mut inputs) = tool(&h, DATUM);
        assert_eq!(k.fields.letters, "A", "the next free letter");
        assert!(commands(&h.app, &k, &inputs).is_err(), "no feature yet");
        inputs[0].items = vec![face(40.0, 0.0, 15.0)];
        assert!(k.placing(&inputs));
        assert!(commands(&h.app, &k, &inputs).is_err(), "not placed yet");
        k.at = Some([40.0, 40.0]);
        k.on = Some(On::View("front"));
        assert!(!k.placing(&inputs));
        let cmds = commands(&h.app, &k, &inputs).unwrap();
        assert_eq!(cmds[0], ("annotation.plane.add".to_string(), json!({"component": 0, "on": {"view": "front"}})));
        assert_eq!(cmds[1].0, DATUM);
        assert_eq!(cmds[1].1["controls"], json!({"face": [40.0, 0.0, 15.0]}));
        let steps = h.app.session.undo.len();
        run(&mut h.app, &k, &inputs).unwrap();
        let planes = &h.app.session.doc.annotations.planes;
        assert_eq!(planes.len(), 1);
        assert_eq!((planes[0].name.as_str(), planes[0].datums.len()), ("Front", 1));
        assert_eq!(planes[0].datums[0].at, [40.0, 40.0]);
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.annotations.planes.is_empty(), "undo takes the plane and the datum");
    }

    /// A placed frame goes with Delete while it is open in its tool, or from its right-click menu,
    /// one undo step each; its datum's frames stay.
    #[test]
    fn delete_takes_a_frame_open_in_its_tool_or_from_its_menu() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
        let datum = h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [0, -10]})).unwrap()["id"]
            .as_u64()
            .unwrap();
        let frame = |h: &mut Harness| {
            h.app
                .run(
                    "annotation.frame.add",
                    json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [90, 20], "characteristic": "perpendicularity", "tolerance_mm": 0.1, "datums": [{"letters": "A"}]}),
                )
                .unwrap()["id"]
                .as_u64()
                .unwrap()
        };
        let first = frame(&mut h);
        edit(&mut h.app, first);
        assert_eq!(editing(&h.app), Some(first));
        let steps = h.app.session.undo.len();
        crate::delete::delete_selection(&mut h.app);
        assert!(h.app.dialog.is_none(), "the tool closes with it");
        assert!(h.app.session.doc.annotations.planes[0].frames.is_empty());
        assert_eq!(h.app.session.undo.len(), steps + 1);
        let second = frame(&mut h);
        let target = crate::context_menu::Target::Annotation { id: second };
        let items = crate::context_menu::items(&h.app, &target);
        let delete = items.iter().find(|i| i.id == "ui.deleteAnnotation").cloned().unwrap();
        crate::context_menu::run_item(&mut h.app, &delete, egui::Pos2::ZERO);
        assert!(h.app.session.doc.annotations.planes[0].frames.is_empty(), "the menu's Delete");
        let target = crate::context_menu::Target::Annotation { id: datum };
        let edit_item = crate::context_menu::items(&h.app, &target).into_iter().find(|i| i.id == "ui.editAnnotation").unwrap();
        crate::context_menu::run_item(&mut h.app, &edit_item, egui::Pos2::ZERO);
        assert_eq!(editing(&h.app), Some(datum), "the menu's Edit opens the tool on it");
    }

    /// In Annotate mode, the Dimension command dimensions on a plane: the edge picked, the text
    /// placed, OK makes the view's plane and the dimension on it, one undo step. Outside the mode
    /// and the Annotate tab it is the sketch's Dimension, as before.
    #[test]
    fn in_annotate_mode_dimension_dimensions_on_a_plane_in_one_step() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let spec = solidcraft_engine::find_command(DIMENSION).unwrap();
        h.app.ui.tab = "MODEL".into();
        assert!(!crate::render_workspace::interactive_command_info(&h.app, spec).enabled, "outside Annotate, the sketch's Dimension");
        h.app.ui.tab = "ANNOTATE".into();
        assert!(crate::render_workspace::interactive_command_info(&h.app, spec).enabled, "its button and key work on the Annotate tab");
        h.app.start(DIMENSION);
        assert!(h.app.session.annotating(), "it enters Annotate mode");
        let Some(DialogKind::ModelGdt(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the plane dimension tool opens") };
        let mut k = (**k).clone();
        assert_eq!(k.what, What::Dimension);
        let mut inputs = h.app.dialog.as_ref().unwrap().inputs.clone();
        assert!(commands(&h.app, &k, &inputs).is_err(), "nothing measured yet");
        inputs[0].items = vec![Sel::Edge { body: "Box".into(), index: 0, point: Vec3::new(40.0, 0.0, 30.0) }];
        k.at = Some([40.0, -10.0]);
        k.on = Some(On::View("top"));
        let cmds = commands(&h.app, &k, &inputs).unwrap();
        assert_eq!(
            cmds[1],
            (DIMENSION.to_string(), json!({"sketch": null, "entities": [{"edge": [40.0, 0.0, 30.0], "body": "Box"}], "text_at": [40.0, -10.0]}))
        );
        let steps = h.app.session.undo.len();
        run(&mut h.app, &k, &inputs).unwrap();
        let planes = &h.app.session.doc.annotations.planes;
        assert_eq!((planes.len(), planes[0].sketch.constraints.len()), (1, 1), "the Top plane, with the dimension");
        assert_eq!(h.app.session.undo.len(), steps + 1);
        h.app.dialog = None;
        h.app.run("annotation.finish", json!({})).unwrap();
        h.app.ui.tab = "MODEL".into();
        h.app.start(DIMENSION);
        assert!(!matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(DialogKind::ModelGdt(_))), "outside the mode, Dimension is the sketch's");
        assert!(!h.app.session.annotating());
    }

    /// A refused add takes the plane it made away again and leaves no undo step.
    #[test]
    fn a_refused_add_leaves_no_plane() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let (mut k, mut inputs) = tool(&h, DATUM);
        inputs[0].items = vec![face(500.0, 500.0, 500.0)];
        k.at = Some([0.0, 0.0]);
        k.on = Some(On::View("front"));
        let steps = h.app.session.undo.len();
        assert!(run(&mut h.app, &k, &inputs).is_err(), "no face there");
        assert!(h.app.session.doc.annotations.planes.is_empty());
        assert_eq!(h.app.session.undo.len(), steps);
    }

    /// A frame on a plane the design has, then edited: OK edits it in place.
    #[test]
    fn a_frame_goes_on_a_plane_the_design_has_and_edits_in_place() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
        h.frames(2);
        let (mut k, mut inputs) = tool(&h, FRAME);
        assert!(planes(&h.app).iter().all(|(on, ..)| *on != On::View("front")), "the design's Front stands for the view's");
        inputs[0].items = vec![face(40.0, 0.0, 15.0)];
        k.on = Some(On::Plane(plane));
        k.at = Some([90.0, 20.0]);
        let cmds = commands(&h.app, &k, &inputs).unwrap();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].1["plane"], json!(plane));
        assert_eq!(cmds[0].1["characteristic"], json!("flatness"));
        run(&mut h.app, &k, &inputs).unwrap();
        let id = h.app.session.doc.annotations.planes[0].frames[0].id;
        edit(&mut h.app, id);
        let Some(DialogKind::ModelGdt(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the tool opens on it") };
        assert_eq!((k.editing, k.at), (Some(id), Some([90.0, 20.0])));
        let mut k = (**k).clone();
        k.at = Some([95.0, 25.0]);
        let inputs = h.app.dialog.as_ref().unwrap().inputs.clone();
        let cmds = commands(&h.app, &k, &inputs).unwrap();
        assert_eq!(cmds[0].0, "annotation.frame.edit");
        assert!(cmds[0].1["set"].get("controls").is_none(), "what it controls stays until picked again");
        run(&mut h.app, &k, &inputs).unwrap();
        assert_eq!(h.app.session.doc.annotations.planes[0].frames[0].at, [95.0, 25.0]);
    }
}
