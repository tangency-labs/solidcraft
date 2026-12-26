//! The model's GD&T tools (RFC 0025, S1c): Feature Control Frame, Datum Feature and Surface Texture,
//! on the Annotate tab's GD&T group, place frames, datums and surface textures on the model as the
//! drawing's tools place them on a sheet, with the model's own controls.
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
//! - Surface Texture (#36560) takes a face, in Face, and shows the texture's own fields
//!   ([`crate::surface_texture::fields`]); its place is its symbol's tip. All else is as a frame's.
//! - A click on a placed frame, datum or surface texture opens the same tool on it: OK runs `annotation.frame.edit`,
//!   `annotation.datum.edit` or `annotation.texture.edit`, and a new pick in Feature changes what it controls.
//! - Annotation Plane: pick an origin or construction plane or a planar face, or choose a standard
//!   view's plane (or one the design has, which is made active again, never doubled); OK makes
//!   it and makes it the active plane of Annotate mode, whose tools then put annotations on it.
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
use crate::model_annotations::{self, Layout};
use crate::selection::{self, SelInput};
use crate::surface_texture;
use crate::tool_form::Field;
use crate::viewport::{Hit, Proj};

/// The tools' ids: their ribbon buttons, and the commands a new one runs.
pub(crate) const DATUM: &str = "annotation.datum.add";
pub(crate) const FRAME: &str = "annotation.frame.add";
pub(crate) const TEXTURE: &str = "annotation.texture.add";

/// The Annotation Plane tool's id: its ribbon button, and the command it runs for a new plane.
pub(crate) const PLANE: &str = "annotation.plane.add";

/// What the Annotation Plane tool takes: a plane or a planar face, as Create Sketch does.
const ON: selection::Accept = selection::PLANES | selection::PLANAR_FACES;

/// What Feature takes: the face or edge a frame controls, or a datum is.
const FEATURE: selection::Accept = selection::FACES | selection::EDGES;

/// The sketch Dimension command, which outside a sketch dimensions on a plane.
pub(crate) const DIMENSION: &str = "sketch.dimension";

/// What a plane dimension measures: one or two edges or vertices.
const MEASURE: selection::Accept = selection::EDGES | selection::VERTICES;

/// The standard views a new plane can be square to, as `annotation.plane.add {on: {view}}` names them.
const VIEWS: [(&str, &str); 6] = [("front", "Front"), ("top", "Top"), ("right", "Right"), ("back", "Back"), ("bottom", "Bottom"), ("left", "Left")];

/// The plane an annotation goes on.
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
    /// A surface texture, by its own fields: the GD&T fields go unused.
    Texture,
    /// A plane dimension: its value and tolerance are the sketch dimension's own, edited once it
    /// is placed, so the GD&T fields go unused.
    Dimension,
    /// An annotation plane, made active: nothing is placed, so the GD&T fields go unused.
    Plane,
}

/// One frame, datum or surface texture being placed, or a placed one being edited; or a plane
/// dimension.
#[derive(Clone, Debug)]
pub struct Tool {
    pub(crate) what: What,
    /// Its fields, as the drawing's editor keeps them.
    pub(crate) fields: Draft,
    /// A surface texture's fields.
    pub(crate) texture: Option<surface_texture::Draft>,
    /// The placed one being edited.
    pub(crate) editing: Option<u64>,
    /// Its plane: None follows the screen until it is placed.
    pub(crate) on: Option<On>,
    /// Where it goes, in mm on its plane: a frame's lower-left corner, a datum box's lower middle,
    /// a surface texture's tip.
    pub(crate) at: Option<[f64; 2]>,
    /// The next click in the view places it again.
    pub(crate) moving: bool,
    /// The point clicked for Feature's pick, with that pick: a face's leader ends there.
    pub(crate) clicked: Option<(Sel, [f64; 3])>,
    /// The component its fields were last set for ([`component`]): a new pick on another
    /// component's face gives a new datum that component's next free letter.
    pub(crate) component: u64,
}

impl Tool {
    fn new(kind: Kind) -> Tool {
        Tool {
            what: What::Gdt,
            fields: Draft::new(kind),
            texture: None,
            editing: None,
            on: None,
            at: None,
            moving: false,
            clicked: None,
            component: 0,
        }
    }

    fn texture(draft: surface_texture::Draft) -> Tool {
        Tool { what: What::Texture, texture: Some(draft), ..Tool::new(Kind::Frame) }
    }

    /// The command a new one runs, and the ribbon button that starts the tool.
    fn tool(&self) -> &'static str {
        match self.what {
            What::Dimension => return DIMENSION,
            What::Plane => return PLANE,
            What::Texture => return TEXTURE,
            What::Gdt => {}
        }
        match self.fields.kind {
            Kind::Frame => FRAME,
            Kind::Datum => DATUM,
        }
    }

    /// What it places, as the view draws it: nothing for a plane or a plane dimension.
    fn placed(&self) -> Option<model_annotations::Kind> {
        match (self.what, self.fields.kind) {
            (What::Gdt, Kind::Frame) => Some(model_annotations::Kind::Frame),
            (What::Gdt, Kind::Datum) => Some(model_annotations::Kind::Datum),
            (What::Texture, _) => Some(model_annotations::Kind::Texture),
            (What::Dimension | What::Plane, _) => None,
        }
    }

    /// The command OK runs, which names the window: the add, or the edit of a placed one.
    pub(crate) fn command(&self) -> &'static str {
        match self.placed().filter(|_| self.editing.is_some()) {
            Some(kind) => kind.edit().0,
            None => self.tool(),
        }
    }

    /// The command that names the window and its help: a plane dimension's window has its own
    /// title instead, not the sketch tool's name.
    pub(crate) fn dialog_command(&self) -> Option<&'static str> {
        (self.what != What::Dimension).then(|| self.command())
    }

    /// The window's title.
    pub(crate) fn title(&self) -> &'static str {
        match self.what {
            What::Dimension => return "ui.model_gdt.dimension_title",
            What::Plane => return "ui.model_gdt.plane_title",
            What::Texture => return "cmd.drawing.surface_texture",
            What::Gdt => {}
        }
        match self.fields.kind {
            Kind::Frame => "ui.drawing_gdt.frame_title",
            Kind::Datum => "ui.drawing_gdt.datum_title",
        }
    }

    /// Whether the next click in the view places it: once what it controls is known, until placed.
    pub(crate) fn placing(&self, inputs: &[SelInput]) -> bool {
        if self.what == What::Plane {
            return false;
        }
        let known = self.editing.is_some() || !selection::items(inputs, 0).is_empty();
        known && (self.moving || self.at.is_none())
    }

    /// Whether OK waits: for its place, or for a surface texture's limit or acceptance rule, which
    /// the panel asks for.
    pub(crate) fn waiting(&self, inputs: &[SelInput]) -> bool {
        self.placing(inputs) || self.texture.as_ref().is_some_and(|t| t.indication().is_err_and(|problem| problem.missing))
    }
}

/// The tools: Feature to pick, then the place, then the fields.
pub fn start(app: &SolveApp, id: &str) -> Option<(DialogKind, Vec<SelInput>)> {
    let kind = match id {
        DATUM => Kind::Datum,
        FRAME => Kind::Frame,
        PLANE => return Some(start_plane(app)),
        TEXTURE => return Some(start_texture(app)),
        _ => return None,
    };
    let mut tool = Tool::new(kind);
    tool.on = mode_plane(app);
    tool.component = component(app, &tool, &[]);
    if kind == Kind::Datum {
        tool.fields.letters = next_letter(app, tool.component).unwrap_or_default();
    }
    let feature = SelInput::new("ui.model_gdt.feature", FEATURE, false).tip(match kind {
        Kind::Frame => "ui.model_gdt.feature_frame_tip",
        Kind::Datum => "ui.model_gdt.feature_datum_tip",
    });
    Some((DialogKind::ModelGdt(Box::new(tool)), vec![feature]))
}

/// Surface Texture: the face it is on, one selected before it started when it is the only one.
fn start_texture(app: &SolveApp) -> (DialogKind, Vec<SelInput>) {
    let units = &app.session.doc.units;
    let mut tool = Tool::texture(surface_texture::Draft::new(standard(app, app.session.active_component), units));
    tool.on = mode_plane(app);
    tool.component = component(app, &tool, &[]);
    let face = SelInput::new("Face", selection::FACES, false).tip("ui.surface_texture.face_tip");
    (DialogKind::ModelGdt(Box::new(tool)), vec![face])
}

/// Annotation Plane: a plane or planar face picked (one selected before it started is taken), or a
/// view's plane chosen, which follows the screen until chosen.
fn start_plane(app: &SolveApp) -> (DialogKind, Vec<SelInput>) {
    let mut tool = Tool::new(Kind::Frame);
    tool.what = What::Plane;
    tool.component = component(app, &tool, &[]);
    let mut on = SelInput::new("ui.model_gdt.plane_on", ON, false).tip("ui.model_gdt.plane_on_tip");
    on.items = app.session.selection.iter().filter(|s| matches!(s, Sel::Plane { .. } | Sel::Face { .. })).take(1).cloned().collect();
    (DialogKind::ModelGdt(Box::new(tool)), vec![on])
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
    matches!(id, DATUM | FRAME | TEXTURE)
        || (app.ui.tab == "ANNOTATE"
            && crate::workspace::SECTIONS.iter().any(|s| s.tab == "ANNOTATE" && s.panel != "FINISH ANNOTATE" && s.ids.contains(&id)))
}

/// Starting tool `id`: an Annotate tab tool enters Annotate mode first, on the annotation plane the
/// view looks at when the design has one (none: the tool's Plane picks it).
pub(crate) fn enter_mode_for(app: &mut SolveApp, id: &str) {
    if app.session.annotating() || !enters_mode(app, id) {
        return;
    }
    let offered = planes(app, app.session.active_component);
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
    tool.component = component(app, &tool, &[]);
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

/// The datum letters component `component`'s datum features have.
fn letters(app: &SolveApp, component: u64) -> Vec<String> {
    app.session.doc.annotations.datums_of(component).map(|d| d.letters.clone()).collect()
}

/// The next datum letter component `component` has free.
fn next_letter(app: &SolveApp, component: u64) -> Option<String> {
    app.session.doc.annotations.next_datum_letter(component)
}

/// The GD&T standard component `component`'s annotations read in.
fn standard(app: &SolveApp, component: u64) -> Standard {
    app.session.doc.annotations.standard_in_use(component, &app.session.doc.units)
}

/// The component body `body` belongs to now.
fn body_component(app: &SolveApp, body: &str) -> Option<u64> {
    let state = app.session.model.state();
    state.body(body).map(|b| app.session.doc.model_body_component(b))
}

/// The component the tool annotates, whose planes, datum letters and standard it uses, as each
/// component has its own: a placed one's plane's; else the component of the body picked (an
/// annotation on a sub-component's face or edge is that component's); else the chosen plane's;
/// else the active component's.
fn component(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> u64 {
    if let Some(plane) = k.editing.and_then(|id| plane_with(app, id)) {
        return plane.component;
    }
    let picked = selection::items(inputs, 0).iter().find_map(|sel| match sel {
        Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => body_component(app, body),
        _ => None,
    });
    let chosen = match k.on {
        Some(On::Plane(id)) => app.session.doc.annotations.plane(id).map(|p| p.component),
        _ => None,
    };
    picked.or(chosen).unwrap_or(app.session.active_component)
}

/// The plane placed annotation `id` is on.
fn plane_with(app: &SolveApp, id: u64) -> Option<&AnnotationPlane> {
    app.session.doc.annotations.planes.iter().find(|p| model_annotations::kind_on(p, id).is_some())
}

/// Edit placed annotation `id` in its tool: its fields, plane and place, and what it controls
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
    } else if let Some(t) = plane.textures.iter().find(|t| t.id == id) {
        tool = Tool::texture(surface_texture::Draft::of(&t.indication, &app.session.doc.units));
        tool.at = Some(t.at);
    } else {
        return;
    }
    tool.editing = Some(id);
    tool.on = Some(On::Plane(plane.id));
    tool.component = plane.component;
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

/// Delete placed annotation `id`, one undo step. A datum's frames stay, and need attention.
pub(crate) fn delete(app: &mut SolveApp, id: u64) {
    let Some(kind) = plane_with(app, id).and_then(|plane| model_annotations::kind_on(plane, id)) else { return };
    if editing(app) == Some(id) {
        crate::dialogs::cancel(app);
        app.dialog = None;
    }
    if let Err(why) = app.run(kind.delete(), json!({ (kind.edit().1): id })) {
        app.set_status(why, true);
    }
}

/// The Delete key while the tool edits a placed annotation, with no field taking the key: that
/// annotation goes, as a selected item does. True when it took the key.
pub(crate) fn delete_editing(app: &mut SolveApp, typing: bool) -> bool {
    match editing(app) {
        Some(id) if !typing => {
            delete(app, id);
            true
        }
        _ => false,
    }
}

/// The placed annotation the open tool edits: the view leaves it to the tool's preview.
pub(crate) fn editing(app: &SolveApp) -> Option<u64> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(DialogKind::ModelGdt(k)) => k.editing,
        _ => None,
    }
}

/// Every plane Plane offers: component `component`'s annotation planes, then each standard view's
/// plane it doesn't have yet. Each with its name.
fn planes(app: &SolveApp, component: u64) -> Vec<(On, String, Plane)> {
    let mut out: Vec<(On, String, Plane)> = app
        .session
        .doc
        .annotations
        .planes
        .iter()
        .filter(|p| p.component == component)
        .filter_map(|p| Some((On::Plane(p.id), p.name.clone(), model_annotations::plane_of(app, p.id)?)))
        .collect();
    for (view, name) in VIEWS {
        let Some(plane) = solidcraft_engine::annotation_view_plane(view).map(|p| model_annotations::placed_frame(app, component, p)) else {
            continue;
        };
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

/// The plane it goes on now: the one chosen, else the one the view looks at; always one of its
/// component's ([`component`]), so a plane chosen before a pick on another component's face
/// gives way to that component's.
fn on(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Option<(On, Plane)> {
    let component = component(app, k, inputs);
    let chosen = k.on.filter(|on| match on {
        On::Plane(id) => app.session.doc.annotations.plane(*id).is_some_and(|p| p.component == component),
        On::View(_) => true,
    });
    match chosen {
        Some(On::Plane(id)) => Some((On::Plane(id), model_annotations::plane_of(app, id)?)),
        // A new view plane stands where it will once made: at its component's place (#33815).
        Some(On::View(view)) => {
            Some((On::View(view), model_annotations::placed_frame(app, component, solidcraft_engine::annotation_view_plane(view)?)))
        }
        None => {
            let offered = planes(app, component);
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

/// The tool's panel: Plane, what to do next, Move, then the drawing's GD&T fields, or a surface
/// texture's.
pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, k: &mut Tool, inputs: &[SelInput]) -> bool {
    // A pick on another component's face or edge: a new one is that component's, on its plane,
    // with its next free datum letter.
    let component = component(app, k, inputs);
    if k.component != component && k.editing.is_none() {
        k.component = component;
        if let Some(On::Plane(id)) = k.on
            && app.session.doc.annotations.plane(id).is_none_or(|p| p.component != component)
        {
            k.on = None;
        }
        if k.what == What::Gdt && k.fields.kind == Kind::Datum {
            k.fields.letters = next_letter(app, component).unwrap_or_default();
        }
    }
    if k.what == What::Plane {
        plane_rows(app, host, k, inputs, component);
        return false;
    }
    let standard = standard(app, component);
    // Plane: chosen from the list, or following the screen until it is placed.
    let offered = planes(app, component);
    let now = on(app, k, inputs).map(|(on, _)| on);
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
        match (k.what, k.fields.kind) {
            (What::Texture, _) => tr!(app, "ui.surface_texture.pick_face"),
            (_, Kind::Frame) => tr!(app, "ui.model_gdt.pick_frame"),
            (_, Kind::Datum) => tr!(app, "ui.model_gdt.pick_datum"),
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
    if let Some(draft) = k.texture.as_mut() {
        return surface_texture::fields(host, draft, surface_texture::language(app));
    }
    // The fields: the drawing's own editor.
    let letters = letters(app, component);
    let own = match (k.fields.kind, k.editing) {
        (Kind::Datum, Some(id)) => plane_with(app, id).and_then(|p| p.datums.iter().find(|d| d.id == id)).map(|d| d.letters.clone()),
        _ => None,
    };
    let naming = own
        .as_ref()
        .map_or(0, |old| app.session.doc.annotations.frames_of(component).filter(|f| f.datums.iter().any(|d| &d.identifier == old)).count());
    let given = Given { standard, letters: &letters, own, naming, on_model: true, old_zones: false };
    k.fields.refused = None;
    if let Some(chosen) = host.gdt_fields(&mut k.fields, &given)
        && let Err(error) = app.run("annotation.standard", json!({"component": component, "standard": chosen}))
    {
        app.set_status(error, true);
    }
    false
}

/// Annotation Plane's panel: with nothing picked, Plane, chosen from the component's planes and
/// the views' new ones (following the screen until chosen), and what to do.
fn plane_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Tool, inputs: &[SelInput], component: u64) {
    if !selection::items(inputs, 0).is_empty() {
        return;
    }
    let offered = planes(app, component);
    let names: Vec<&str> = offered.iter().map(|(_, name, _)| name.as_str()).collect();
    let now = on(app, k, inputs).map(|(on, _)| on);
    if let Some(before) = offered.iter().position(|(o, ..)| Some(*o) == now) {
        let mut chosen = before;
        host.show([Field::choice("model_gdt_plane", "ui.model_gdt.plane", &mut chosen, &names)]);
        if chosen != before
            && let Some((on, ..)) = offered.get(chosen)
        {
            k.on = Some(*on);
        }
    }
    host.show([Field::hint("model_gdt_step", tr!(app, "ui.model_gdt.pick_plane"))]);
}

/// What OK runs for Annotation Plane: `annotation.plane.add` on what was picked or the view's plane
/// chosen, for the component; nothing for a plane the component has, which OK makes active.
fn plane_commands(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let picked = selection::items(inputs, 0).first();
    let source = match picked {
        Some(Sel::Plane { name, feature }) => json!({"plane": Sel::pick_key(name, *feature)}),
        Some(Sel::Face { point, .. }) => json!({"face": [point.x, point.y, point.z]}),
        Some(_) => return Err(tr!(app, "ui.model_gdt.pick_plane").into()),
        None => match on(app, k, inputs).map(|(on, _)| on) {
            Some(On::Plane(_)) => return Ok(Vec::new()),
            Some(On::View(view)) => json!({"view": view}),
            None => return Err(tr!(app, "ui.model_gdt.pick_plane").into()),
        },
    };
    let mut params = json!({"component": component(app, k, inputs), "on": source});
    // A construction plane picked by its id names the annotation plane as before: by its name.
    if let Some(Sel::Plane { name, feature: Some(_) }) = picked {
        params["name"] = json!(name);
    }
    Ok(vec![(PLANE.to_string(), params)])
}

/// The commands OK runs: the new view plane's `annotation.plane.add` when it goes on one (its
/// plane is then the one that command makes), and the add or the edit.
pub fn commands(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    match k.what {
        What::Dimension => return dimension_commands(app, k, inputs),
        What::Plane => return plane_commands(app, k, inputs),
        What::Gdt | What::Texture => {}
    }
    let controls = controls(k, inputs);
    if k.editing.is_none() && controls.is_none() {
        let first = if k.what == What::Texture { tr!(app, "ui.surface_texture.pick_first") } else { tr!(app, "ui.model_gdt.pick_first") };
        return Err(first.into());
    }
    let Some(at) = k.at.filter(|_| !k.moving) else { return Err(tr!(app, "ui.model_gdt.place_first").into()) };
    let component = component(app, k, inputs);
    let mut set = match &k.texture {
        Some(draft) => json!({"indication": draft.indication().map_err(|problem| problem.text)?}),
        None => gdt_values(&k.fields, standard(app, component))?,
    };
    set["at"] = json!(at);
    if let Some(controls) = controls {
        set["controls"] = controls;
    }
    if let Some((id, kind)) = k.editing.zip(k.placed()) {
        let (command, key) = kind.edit();
        return Ok(vec![(command.into(), json!({key: id, "set": set}))]);
    }
    // A new frame leaves an unset projected zone out.
    if set["projected_height_mm"] == json!(0.0)
        && let Some(o) = set.as_object_mut()
    {
        o.remove("projected_height_mm");
    }
    let mut out = Vec::new();
    match on(app, k, inputs).map(|(on, _)| on) {
        Some(On::Plane(plane)) => set["plane"] = json!(plane),
        Some(On::View(view)) => {
            out.push(("annotation.plane.add".to_string(), json!({"component": component, "on": {"view": view}})));
            set["plane"] = Value::Null;
        }
        None => return Err(tr!(app, "ui.model_gdt.place_first").into()),
    }
    out.push((k.tool().to_string(), set));
    Ok(out)
}

/// A frame's or a datum's fields, as its command takes them; why not, when they make none.
fn gdt_values(fields: &Draft, standard: Standard) -> Result<Value, String> {
    if let Some(problem) = fields.problem(standard) {
        return Err(problem);
    }
    Ok(match fields.kind {
        Kind::Frame => gdt::frame_values(&fields.frame(standard)?),
        Kind::Datum => json!({"letters": fields.letters}),
    })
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
    let sketch = match on(app, k, inputs).map(|(on, _)| on) {
        Some(On::Plane(plane)) => json!(plane),
        Some(On::View(view)) => {
            out.push(("annotation.plane.add".to_string(), json!({"component": component(app, k, inputs), "on": {"view": view}})));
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
        // The plane the plane command made: an annotation's `plane`, a dimension's `sketch`.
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
        // In Annotate mode, the plane it went on is the active one now; Annotation Plane enters
        // the mode on its plane.
        let plane = match (made, on(app, k, inputs).map(|(on, _)| on)) {
            (Some(plane), _) | (None, Some(On::Plane(plane))) => Some(plane),
            _ => None,
        };
        if (app.session.annotating() || k.what == What::Plane)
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
/// with no tool open, opens the tool on the placed annotation clicked. True when it took the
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
            let Some((on, plane)) = on(app, k, &d.inputs) else { return false };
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

/// Each frame: the open tool's annotation as it will stand, on its plane at the pointer while it
/// waits for its place, else at its place, with its leader to what it controls.
pub(crate) fn show(app: &SolveApp, painter: &egui::Painter, proj: &Proj, pointer: Option<Pos2>) {
    let Some(d) = app.dialog.as_ref() else { return };
    let DialogKind::ModelGdt(k) = &d.kind else { return };
    if k.what == What::Plane {
        if let Some(plane) = shown_plane(app, k, &d.inputs) {
            paint_plane(painter, proj, &plane);
        }
        return;
    }
    // Asked for here, whether or not the symbol has a place yet: the panel says when no font has its
    // letters.
    if k.texture.as_ref().and_then(|draft| draft.symbol(surface_texture::language(app))).is_some_and(|symbol| symbol.pending) {
        surface_texture::ask_again(painter.ctx());
    }
    let Some((_, plane)) = on(app, k, &d.inputs) else { return };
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
    let Some((layout, kind)) = layout(app, k, &d.inputs).zip(k.placed()) else { return };
    let Some(at) = proj.to_screen(plane.to_world(local)) else { return };
    let scale = model_annotations::view_pixels_per_mm(app, proj);
    let rect = model_annotations::box_rect(kind, at, layout.size_mm(), scale);
    let end = leader_end(app, k, &d.inputs).and_then(|e| proj.to_screen(e));
    let on_face = match selection::items(&d.inputs, 0).first() {
        Some(sel) => matches!(sel, Sel::Face { .. }),
        None => k.editing.is_some_and(|id| model_annotations::on_face_of(app, id)),
    };
    model_annotations::paint_box(painter, rect, end, on_face, kind, &layout, Tokens::get().accent, 1.0, scale);
    crate::scenario::publish_rect("viewport:model_gdt_preview", rect);
}

/// The open tool's box as its fields make it, at its paper size: none while they make none.
fn layout(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Option<Layout> {
    if let Some(draft) = &k.texture {
        return draft.symbol(surface_texture::language(app)).map(Layout::Texture);
    }
    let standard = standard(app, component(app, k, inputs));
    let style = Style { text_height_mm: drawing_scene::gdt::TEXT_HEIGHT_MM };
    let layout = match k.fields.kind {
        Kind::Frame => drawing_scene::gdt::frame_items(&k.fields.frame(standard).ok()?).ok()?,
        Kind::Datum => rules::DatumIdentifier { standard, letters: k.fields.letters.clone() }.layout(style).ok()?,
    };
    Some(Layout::Gdt(layout))
}

/// The plane Annotation Plane makes or makes active, as it lies now: a picked origin or
/// construction plane's, else the one chosen. A picked face shows itself picked.
fn shown_plane(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Option<Plane> {
    match selection::items(inputs, 0).first() {
        Some(Sel::Plane { name, feature }) => crate::dialogs::plane_of_pick(&app.session, name, *feature),
        Some(_) => None,
        None => on(app, k, inputs).map(|(_, plane)| plane),
    }
}

/// A plane as Annotation Plane shows it: a dashed outline round the model as the plane sees it,
/// faded as it turns edge-on, as the annotations on it are.
fn paint_plane(painter: &egui::Painter, proj: &Proj, plane: &Plane) {
    let Some(b) = proj.bounds.filter(|b| !b.is_empty()) else { return };
    let (mut lo, mut hi) = (Vec2::new(f64::MAX, f64::MAX), Vec2::new(f64::MIN, f64::MIN));
    for i in 0..8 {
        let pick = |bit: usize, min: f64, max: f64| if i & bit == 0 { min } else { max };
        let local = plane.to_local(Vec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z)));
        lo = Vec2::new(lo.x.min(local.x), lo.y.min(local.y));
        hi = Vec2::new(hi.x.max(local.x), hi.y.max(local.y));
    }
    let pad = 0.15 * (hi.x - lo.x).max(hi.y - lo.y).max(1.0);
    let corners = [(lo.x - pad, lo.y - pad), (hi.x + pad, lo.y - pad), (hi.x + pad, hi.y + pad), (lo.x - pad, hi.y + pad)];
    let Some(points) = corners.iter().map(|&(x, y)| proj.to_screen(plane.to_world(Vec2::new(x, y)))).collect::<Option<Vec<Pos2>>>() else {
        return;
    };
    let fade = model_annotations::edge_on_fade(proj, plane);
    if fade <= 0.0 {
        return;
    }
    let ink = Tokens::get().accent;
    painter.add(egui::Shape::convex_polygon(points.clone(), ink.gamma_multiply(0.08 * fade), egui::Stroke::NONE));
    for i in 0..4 {
        painter.extend(egui::Shape::dashed_line(&[points[i], points[(i + 1) % 4]], egui::Stroke::new(1.5, ink.gamma_multiply(fade)), 6.0, 4.0));
    }
    crate::scenario::publish_rect("viewport:model_gdt_preview", egui::Rect::from_points(&points));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{self, Harness};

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

    /// #39530: before the text is placed OK waits, and neither it nor Enter reports a failure.
    #[test]
    fn ok_waits_for_the_place_without_an_error() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        h.app.ui.tab = "ANNOTATE".into();
        h.app.start(DIMENSION);
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![Sel::Edge { body: "Box".into(), index: 0, point: Vec3::new(40.0, 0.0, 30.0) }];
        h.frames(2);
        crate::dialogs::confirm(&mut h.app);
        h.frames(3);
        let d = h.app.dialog.as_ref().expect("the tool stays open");
        assert!(d.error.is_none(), "{:?}", d.error);
        assert!(!h.app.viewport.corner_ok, "OK is greyed out");
        if let Some(DialogKind::ModelGdt(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            k.at = Some([40.0, -10.0]);
            k.on = Some(On::View("top"));
        }
        h.frames(2);
        assert!(h.app.viewport.corner_ok, "placed: OK is offered");
    }

    /// An annotation plane on a picked construction plane is named after it, as before the pick
    /// carried the plane's feature id (#28984); the id finds the plane.
    #[test]
    fn an_annotation_plane_on_a_picked_construction_plane_takes_its_name() {
        let mut h = Harness::new();
        let shelf = h.app.run("construct.plane.offset", json!({"base": "XY", "offset": 12, "name": "Shelf"})).unwrap()["feature"].as_u64().unwrap();
        let (k, mut inputs) = tool(&h, PLANE);
        inputs[0].items = vec![Sel::Plane { name: "Shelf".into(), feature: Some(shelf) }];
        let cmds = commands(&h.app, &k, &inputs).unwrap();
        assert_eq!(cmds[0].1, json!({"component": 0, "on": {"plane": shelf.to_string()}, "name": "Shelf"}));
        run(&mut h.app, &k, &inputs).unwrap();
        assert_eq!(h.app.session.doc.annotations.planes[0].name, "Shelf");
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
        let title = crate::dialogs::report_title(h.app.dialog.as_ref().unwrap());
        assert_eq!(title, "Dimension", "an issue report names the tool in words, not by its message id (#35651)");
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

    /// The Annotate tab shows Finish and Cancel only while Annotate mode is open (#28812).
    #[test]
    fn the_annotate_tab_shows_finish_and_cancel_only_in_annotate_mode() {
        let finish_shown = |h: &Harness| crate::toolbar::ribbon_panels(&h.app, "ANNOTATE").iter().any(|(panel, _, _)| *panel == "FINISH ANNOTATE");
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        h.app.ui.tab = "ANNOTATE".into();
        h.frames(3);
        assert!(!h.app.session.annotating());
        assert!(!finish_shown(&h), "no command runs: nothing to finish");
        assert!(crate::scenario::rect_of("panel:ANNOTATE:FINISH ANNOTATE").is_none());
        assert!(crate::toolbar::ribbon_panels(&h.app, "ANNOTATE").iter().any(|(panel, _, _)| *panel == "NOTES"), "the tab's tools stay");
        h.app.run("annotation.begin", json!({"plane": null})).unwrap();
        h.frames(3);
        assert!(h.app.session.annotating());
        assert!(finish_shown(&h), "in the mode, Finish and Cancel show");
        // The ribbon as drawn, not only its list: the cached tab follows the mode.
        assert!(crate::scenario::rect_of("panel:ANNOTATE:FINISH ANNOTATE").is_some(), "the drawn ribbon shows them");
        h.app.run("annotation.cancel", json!({})).unwrap();
        h.frames(3);
        assert!(!finish_shown(&h));
        assert!(crate::scenario::rect_of("panel:ANNOTATE:FINISH ANNOTATE").is_none(), "and drops them again");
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
        assert!(planes(&h.app, 0).iter().all(|(on, ..)| *on != On::View("front")), "the design's Front stands for the view's");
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

    /// The open tool's surface texture fields.
    fn texture(h: &Harness) -> surface_texture::Draft {
        match h.app.dialog.as_ref().map(|d| &d.kind) {
            Some(DialogKind::ModelGdt(k)) => k.texture.clone().expect("a surface texture's tool"),
            _ => panic!("no tool open"),
        }
    }

    /// Types `text` in the open tool's field `handle`, in place of what is there.
    fn fill(h: &mut Harness, handle: &str, text: &str) {
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": text})).unwrap();
        h.frames(2);
    }

    /// Chooses `option` in the list `handle`, whose row is `row`, both as the form names them.
    fn choose(h: &mut Harness, handle: &str, row: &str, option: &str) {
        h.step(&json!({"click": {"handle": handle}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": format!("dialog:{row}:{option}")}})).unwrap();
        h.frames(2);
    }

    /// #36560: Surface Texture, from the Annotate tab to the symbol on the face. The record saves a
    /// limit and an acceptance rule and has no default for either: OK waits for both, without an
    /// error, and the symbol being placed never shows a limit nobody gave. Placed, it is one undo step
    /// inside the mode.
    #[test]
    fn a_surface_texture_waits_for_its_limit_and_its_rule_then_goes_on_its_face() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        h.app.ui.tab = "ANNOTATE".into();
        h.app.start(TEXTURE);
        assert!(h.app.session.annotating(), "it enters Annotate mode");
        let d = h.app.dialog.as_mut().unwrap();
        d.inputs[0].items = vec![face(40.0, 0.0, 15.0)];
        let DialogKind::ModelGdt(k) = &mut d.kind else { panic!("the tool opens") };
        k.at = Some([90.0, 40.0]);
        k.on = Some(On::View("front"));
        h.frames(3);
        let missing = |h: &Harness| texture(h).indication().unwrap_err();
        assert_eq!(missing(&h).text, "Type the limit for Ra.");
        // What is missing is said right under its own field, not at the end of a form that scrolls.
        let said_under = |field: &str| {
            let (field, said) = (scenario::rect_of(field).unwrap(), scenario::rect_of("dialog:hint:texture_missing_0").unwrap());
            said.top() >= field.bottom() && said.top() - field.bottom() < field.height()
        };
        assert!(said_under("texture:limit:0"));
        fill(&mut h, "texture:limit:0", "0,8");
        assert_eq!((missing(&h).text.as_str(), missing(&h).missing), ("Choose the acceptance rule for Ra.", true));
        assert!(said_under("texture:rule:0"));
        crate::dialogs::confirm(&mut h.app);
        h.frames(2);
        assert!(h.app.dialog.as_ref().is_some_and(|d| d.error.is_none()) && !h.app.viewport.corner_ok, "OK waits for the rule");
        assert!(texture(&h).symbol("en").is_some(), "the symbol can be placed before it is complete");
        choose(&mut h, "texture:rule:0", "ui.surface_texture.rule", "ui.surface_texture.rule_maximum");
        choose(&mut h, "texture:removal", "ui.surface_texture.removal", "ui.surface_texture.removal_required");
        assert!(h.app.viewport.corner_ok, "nothing is missing: {:?}", texture(&h).indication());
        assert!(scenario::rect_of("dialog:hint:texture_missing_0").is_none());
        let steps = h.app.session.undo.len();
        crate::dialogs::confirm(&mut h.app);
        h.frames(3);
        let [plane] = &h.app.session.doc.annotations.planes[..] else { panic!("the front view's plane") };
        let [placed] = &plane.textures[..] else { panic!("one surface texture") };
        assert_eq!((plane.name.as_str(), placed.at), ("Front", [90.0, 40.0]));
        assert_eq!(placed.indication.text().unwrap(), {
            let line = json!({"parameter": "Ra", "tolerance": "upper", "limit_um": 0.8, "acceptance": "maximum"});
            let same = json!({"specification": {"standard": "iso_21920_1_2021", "lines": [line]}, "kind": "removal_required", "all_round": false});
            serde_json::from_value::<solidcraft_engine::geom::surface_texture::Indication>(same).unwrap().text().unwrap()
        });
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
    }

    /// #36560: no value changes its meaning in the panel. A placed texture opens with all its record
    /// holds and gives the same record back, in millimetres and in inches; another standard starts
    /// with its own empty parameter, and back in the first the values are as they were. What the
    /// record refuses is said in the panel, not dropped.
    #[test]
    fn a_surface_textures_fields_keep_the_record_and_each_standards_own_values() {
        use solidcraft_engine::geom::surface_texture::Indication;
        let iso = json!({"specification": {"standard": "iso_21920_1_2021", "lines": [
            {"parameter": "Ra", "tolerance": "upper", "limit_um": 3.2, "acceptance": "sixteen_percent"},
            {"parameter": "Ra", "tolerance": "lower", "limit_um": 1.6, "acceptance": "sixteen_percent"},
            {"parameter": "Pt", "tolerance": "upper", "limit_um": 0.0000001, "acceptance": "median"}]},
            "kind": "removal_prohibited", "lay": "radial", "process": "cast", "all_round": true});
        let asme = json!({"specification": {"standard": "asme_y14_36_2018", "unit": "microinch", "lines": [
            {"parameter": "Ra", "maximum": 32, "minimum": 16}, {"parameter": "Rz", "maximum": 125}]}, "kind": "any_process", "all_round": false});
        let record = |v: &Value| serde_json::from_value::<Indication>(v.clone()).unwrap();
        for units in ["mm", "in"] {
            for v in [&iso, &asme] {
                assert_eq!(surface_texture::Draft::of(&record(v), units).indication(), Ok(record(v)), "{units}");
            }
        }
        assert_eq!(surface_texture::label(&record(&asme)), "Ra 16-32 / Rz 125 µin");
        assert_eq!(surface_texture::label(&record(&iso)), "U Ra 3.2 µm T16% / L Ra 1.6 µm T16% / Pt 0.0000001 µm Tmed, cast");
        // The least limits the record takes are longer than a symbol's number: written as it writes them.
        let mut small = [iso.clone(), asme.clone()];
        small[0]["specification"]["lines"] = json!([{"parameter": "Ra", "tolerance": "upper", "limit_um": 1e-130, "acceptance": "maximum"}]);
        small[1]["specification"]["lines"] = json!([{"parameter": "Ra", "maximum": 1e-130}]);
        assert_eq!(small.map(|v| surface_texture::label(&record(&v))), ["Ra 1e-130 µm, cast", "Ra 1e-130 µin"]);

        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].clone();
        let params = json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [90, 40], "indication": asme});
        let id = h.app.run(TEXTURE, params).unwrap()["id"].as_u64().unwrap();
        edit(&mut h.app, id);
        h.frames(3);
        choose(&mut h, "texture:standard", "ui.drawing_gdt.standard", "ISO 21920-1:2021");
        assert!(texture(&h).indication().is_err_and(|p| p.missing), "no ASME value is read as an ISO one");
        choose(&mut h, "texture:standard", "ui.drawing_gdt.standard", "ASME Y14.36-2018");
        assert_eq!(texture(&h).indication(), Ok(record(&asme)));
        fill(&mut h, "texture:minimum:0", "40");
        let problem = texture(&h).indication().unwrap_err();
        assert_eq!((problem.text.as_str(), problem.missing), ("The lower limit is above the upper one.", false));
        fill(&mut h, "texture:minimum:0", "20");
        h.step(&json!({"click": {"handle": "texture:delete:1"}})).unwrap();
        h.frames(2);
        crate::dialogs::confirm(&mut h.app);
        h.frames(2);
        let mut edited = asme.clone();
        edited["specification"]["lines"] = json!([{"parameter": "Ra", "maximum": 32, "minimum": 20}]);
        let placed = &h.app.session.doc.annotations.planes[0].textures[0];
        assert_eq!((placed.id, &placed.indication, placed.at), (id, &record(&edited), [90.0, 40.0]), "edited in place");
    }

    /// #36560: while a symbol waits for the search for its font, the open tool asks for the next frame,
    /// so its letters come without a move of the mouse. The search answers on its own thread, so the
    /// first question for a letter always waits: this one is asked for in no other test.
    #[test]
    fn a_surface_texture_being_filled_in_asks_again_for_the_font_it_waits_for() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.start(TEXTURE);
        h.frames(2);
        let ctx = egui::Context::default();
        let next_frame = |h: &mut Harness, process: &str| {
            let line = json!({"parameter": "Ra", "tolerance": "upper", "limit_um": 0.8, "acceptance": "maximum"});
            let v = json!({"specification": {"standard": "iso_21920_1_2021", "lines": [line]}, "kind": "any_process", "process": process, "all_round": false});
            let Some(DialogKind::ModelGdt(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("the tool is open") };
            k.texture = Some(surface_texture::Draft::of(&serde_json::from_value(v).unwrap(), "mm"));
            let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
            let proj = crate::viewport::projection(&h.app, rect);
            let output = ctx.run_ui(egui::RawInput { screen_rect: Some(rect), ..Default::default() }, |ui| show(&h.app, ui.painter(), &proj, None));
            output.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        for _ in 0..3 {
            next_frame(&mut h, "ground");
        }
        assert_eq!(next_frame(&mut h, "ground"), std::time::Duration::MAX, "nothing to wait for");
        assert!(next_frame(&mut h, "\u{2a6a5}") <= std::time::Duration::from_millis(16), "the symbol waits for its font");
    }

    /// A dimension on the annotation plane of a component placed away from the origin is drawn on
    /// the edges it measures, where the component is, not at the component's own coordinates
    /// (#33815).
    #[test]
    fn a_dimension_on_a_placed_components_plane_stands_on_the_edges_it_measures() {
        let mut h = Harness::new();
        let created = h.app.run("component.create", json!({"name": "Frame", "grounded": false})).unwrap();
        let (frame, occurrence) = (created["component"].as_u64().unwrap(), created["occurrence"].as_u64().unwrap());
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 20, "height": 30, "body_name": "Bar"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": occurrence, "translate": [60, 0, 190]})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"component": frame, "on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
        // The bar's two upright front edges, picked where the placed bar has them: x = 60 and 160.
        let edges = json!([{"body": "Bar", "edge": [60, 0, 205]}, {"body": "Bar", "edge": [160, 0, 205]}]);
        h.app.run("sketch.dimension", json!({"sketch": plane, "entities": edges, "text_at": [50, 50]})).unwrap();
        h.frames(2);
        let on = model_annotations::plane_of(&h.app, plane).expect("the plane is worked out");
        let now = solidcraft_engine::annotation_plane_now(&h.app.session, h.app.session.doc.annotations.plane(plane).unwrap());
        let xs: Vec<f64> = (0..now.sketch.points.len()).filter_map(|i| now.sketch.point(i)).map(|p| on.to_world(p).x).collect();
        let (low, high) = xs.iter().fold((f64::MAX, f64::MIN), |(l, h), x| (l.min(*x), h.max(*x)));
        assert!((low - 60.0).abs() < 1e-6 && (high - 160.0).abs() < 1e-6, "drawn on the edges, not 60 mm to their left: {xs:?}");
        let o = on.origin;
        assert!((o.x - 60.0).abs() < 1e-9 && o.y.abs() < 1e-9 && (o.z - 190.0).abs() < 1e-9, "the plane stands at the component's origin: {o:?}");
    }

    /// In an assembly, an annotation on a sub-component's face is that component's, not the root's:
    /// it goes on that component's plane, takes that component's next datum letter and standard,
    /// and its editor sets that component's standard.
    #[test]
    fn an_annotation_on_a_sub_components_face_keeps_its_component() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let plate = h.app.run("component.create", json!({"name": "Plate"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("solid.box", json!({"corner": [100, 0, 0], "length": 40, "width": 20, "height": 10, "body_name": "Plate"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        assert_ne!(plate, 0);
        // The root has datum A on its Front plane and reads ASME; the plate reads ISO.
        let root_plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
        h.app.run("annotation.datum.add", json!({"plane": root_plane, "controls": {"face": [40, 0, 15]}, "at": [0, -10]})).unwrap();
        h.app.run("annotation.standard", json!({"component": 0, "standard": "asme"})).unwrap();
        h.app.run("annotation.standard", json!({"component": plate, "standard": "iso"})).unwrap();
        // A new datum, started on the root's plane: the root's next letter.
        h.app.start(DATUM);
        let plate_face = Sel::Face { body: "Plate".into(), index: 0, point: Vec3::new(120.0, 0.0, 5.0) };
        let Some(DialogKind::ModelGdt(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the datum tool opens") };
        assert_eq!((k.component, k.fields.letters.as_str()), (0, "B"));
        // Its Feature picks the plate's face: the datum is the plate's, with the plate's first letter.
        h.app.dialog.as_mut().unwrap().inputs[0].items = vec![plate_face];
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        let DialogKind::ModelGdt(k) = &d.kind else { panic!("the datum tool stays open") };
        let (mut k, inputs) = ((**k).clone(), d.inputs.clone());
        assert_eq!(component(&h.app, &k, &inputs), plate);
        assert_eq!((k.component, k.fields.letters.as_str()), (plate, "A"), "the root's A is the root's");
        assert_eq!(standard(&h.app, k.component), Standard::Iso1101_2017Iso5459_2024, "the plate's standard, not the root's");
        assert!(planes(&h.app, plate).iter().all(|(on, ..)| *on != On::Plane(root_plane)), "the root's planes aren't offered");
        assert_ne!(on(&h.app, &k, &inputs).map(|(on, _)| on), Some(On::Plane(root_plane)), "nor used");
        k.on = Some(On::Plane(root_plane));
        assert_ne!(on(&h.app, &k, &inputs).map(|(on, _)| on), Some(On::Plane(root_plane)), "even when chosen before the pick");
        // OK makes the plate's own Front plane, with the datum on it.
        k.on = Some(On::View("front"));
        k.at = Some([120.0, -10.0]);
        let cmds = commands(&h.app, &k, &inputs).unwrap();
        assert_eq!(cmds[0], ("annotation.plane.add".to_string(), json!({"component": plate, "on": {"view": "front"}})));
        run(&mut h.app, &k, &inputs).unwrap();
        h.app.dialog = None;
        let annotations = &h.app.session.doc.annotations;
        let theirs = annotations.planes.iter().find(|p| p.component == plate).expect("the plate's own plane");
        assert_eq!(theirs.datums.iter().map(|d| d.letters.as_str()).collect::<Vec<_>>(), ["A"]);
        let id = theirs.datums[0].id;
        assert_eq!(annotations.datums_of(0).count(), 1, "the root keeps only its own A");
        // Its editor reads the plate's standard and keeps its component.
        edit(&mut h.app, id);
        let d = h.app.dialog.as_ref().unwrap();
        let DialogKind::ModelGdt(k) = &d.kind else { panic!("the tool opens on it") };
        assert_eq!((k.component, component(&h.app, k, &d.inputs)), (plate, plate));
        h.frames(2);
        assert_eq!(h.app.session.doc.annotations.standard_in_use(0, "mm"), Standard::AsmeY14_5_2018, "the root's standard is untouched");
    }
    /// Annotation Plane: a view's plane chosen is made and annotated on, one undo step; a plane the
    /// component has is made active again, never doubled; a planar face picked makes a plane that
    /// follows the face.
    #[test]
    fn annotation_plane_makes_a_plane_and_annotates_on_it() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let (mut k, inputs) = tool(&h, PLANE);
        assert_eq!((k.what, k.command(), k.title()), (What::Plane, PLANE, "ui.model_gdt.plane_title"));
        k.on = Some(On::View("top"));
        assert_eq!(commands(&h.app, &k, &inputs).unwrap(), [(PLANE.to_string(), json!({"component": 0, "on": {"view": "top"}}))]);
        let steps = h.app.session.undo.len();
        run(&mut h.app, &k, &inputs).unwrap();
        let top = h.app.session.doc.annotations.planes[0].id;
        assert_eq!(h.app.session.doc.annotations.planes[0].name, "Top");
        assert_eq!(h.app.session.annotation_plane_active(), Some(top), "Annotate mode, on the new plane");
        assert_eq!(h.app.session.undo.len(), steps + 1, "one undo step");
        // Another plane active, then Top chosen again: OK makes the design's Top active.
        let front = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
        h.app.run("annotation.begin", json!({"plane": front})).unwrap();
        let (mut k, inputs) = tool(&h, PLANE);
        assert!(planes(&h.app, 0).iter().all(|(on, ..)| *on != On::View("top")), "the design's Top stands for the view's");
        k.on = Some(On::Plane(top));
        assert!(commands(&h.app, &k, &inputs).unwrap().is_empty(), "nothing to make");
        run(&mut h.app, &k, &inputs).unwrap();
        assert_eq!(h.app.session.annotation_plane_active(), Some(top));
        assert_eq!(h.app.session.doc.annotations.planes.len(), 2);
        // A planar face picked: the plane lies on it.
        let (k, mut inputs) = tool(&h, PLANE);
        inputs[0].items = vec![face(40.0, 0.0, 15.0)];
        assert_eq!(commands(&h.app, &k, &inputs).unwrap()[0].1["on"], json!({"face": [40.0, 0.0, 15.0]}));
        run(&mut h.app, &k, &inputs).unwrap();
        let made = h.app.session.doc.annotations.planes.last().unwrap();
        assert!(matches!(made.on, solidcraft_engine::doc::annotations::PlaneSource::Face { .. }), "it follows the face");
        assert_eq!(h.app.session.annotation_plane_active(), Some(made.id));
    }
}
