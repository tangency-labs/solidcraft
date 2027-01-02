//! The model's GD&T tools (RFC 0025, S1c): Feature Control Frame and Datum Feature, on the Annotate
//! tab's GD&T group, place frames and datums on the model as the drawing's tools place them on a
//! sheet, with the model's own controls.
//!
//! - Any tool on the Annotate tab enters Annotate mode (`annotation.begin`) on the plane the view
//!   looks at, when the design has it; Finish or Cancel on the tab, or Esc twice, leaves it, and
//!   Finish keeps what was done in it as one undo step, as Finish Sketch does.
//!
//! - Feature is a pick box like any other tool's: a face or an edge, picked in the view (or selected
//!   before the tool started), or a size dimension on an annotation plane, picked by its value: the
//!   feature of size position, concentricity and symmetry need (#39601). Its plane is then the
//!   dimension's. Esc cancels; Enter or OK adds it.
//! - It goes on an annotation plane, chosen in Plane: the design's planes and the six standard views'
//!   (a view's plane is made with it on OK, one undo step with it). Until it is placed, Plane follows
//!   the screen: the plane the view looks at most squarely, a plane the design has before a new one.
//! - Once Feature is picked, the box follows the pointer on that plane and a click places it; Move
//!   places it again. The fields are the drawing's own editor ([`gdt::fields`]), never a copy.
//! - A click on a placed frame or datum opens the same tool on it: OK runs `annotation.frame.edit` or
//!   `annotation.datum.edit`, and a new pick in Feature changes what it controls. Its own box covers
//!   what is behind it: nothing there is picked through it ([`owns_pointer`]).
//! - Annotation Plane: pick an origin or construction plane or a planar face, or choose a standard
//!   view's plane (or one the design has, which is made active again, never doubled); OK makes
//!   it and makes it the active plane of Annotate mode, whose tools then put annotations on it.
//! - Dimension: the sketch Dimension command, outside a sketch (its button in Annotate, its key in
//!   the model), runs the same tool on a plane. Pick one or two edges or vertices, click to place the
//!   text, OK: `sketch.dimension` with the plane as the sketch, as a sketch dimension is made. Its
//!   value is then edited, dragged and toleranced as any shown sketch dimension is.

mod zone;

use cad_values::{Plane, Vec2, Vec3};
use egui::Pos2;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::annotations::{AnnotationPlane, LeaderEnd, ModelControls, is_size_dimension};
use solidcraft_engine::doc::drawing::dimension::{EdgePick, ModelFace, Reference, ReferenceShape};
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

/// The Annotation Plane tool's id: its ribbon button, and the command it runs for a new plane.
pub(crate) const PLANE: &str = "annotation.plane.add";

/// What Feature takes: the face, edge or size dimension a frame controls, or a datum is.
const FEATURE: selection::Accept = selection::FACES | selection::EDGES | selection::DIMENSIONS;

/// The sketch Dimension command, which outside a sketch dimensions on a plane.
pub(crate) const DIMENSION: &str = "sketch.dimension";

/// What a plane dimension measures: one or two edges or vertices.
const MEASURE: selection::Accept = selection::EDGES | selection::VERTICES;

/// The standard views a new plane can be square to, as `annotation.plane.add {on: {view}}` names them.
const VIEWS: [(&str, &str); 6] = [("front", "Front"), ("top", "Top"), ("right", "Right"), ("back", "Back"), ("bottom", "Bottom"), ("left", "Left")];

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
    /// An annotation plane, made active: nothing is placed, so the GD&T fields go unused.
    Plane,
}

/// One frame or datum being placed, or a placed one being edited; or a plane dimension.
#[derive(Clone, Debug)]
pub struct Tool {
    pub(crate) what: What,
    /// Its fields, as the drawing's editor keeps them.
    pub(crate) fields: Draft,
    /// The placed one being edited.
    pub(crate) editing: Option<u64>,
    zone: zone::Preview,
    /// Its plane: None follows the screen until it is placed.
    pub(crate) on: Option<On>,
    /// Where it goes, in mm on its plane: a frame's lower-left corner, a datum box's lower middle.
    pub(crate) at: Option<[f64; 2]>,
    /// The next click in the view places it again.
    pub(crate) moving: bool,
    /// The point clicked for Feature's pick, with that pick: a face's leader ends there.
    pub(crate) clicked: Option<(Sel, [f64; 3])>,
    /// The component its fields were last set for ([`component`]): a new pick on another
    /// component's face gives a new datum that component's next free letter.
    pub(crate) component: u64,
    face_pick: Option<FacePick>,
}

/// Resolving the leader point searches the model. Keep even an ambiguous result across repaints.
#[derive(Clone, Debug)]
struct FacePick {
    revision: u64,
    selected: Sel,
    at: Vec3,
    shape: Option<ReferenceShape>,
}

impl Tool {
    fn new(kind: Kind) -> Tool {
        Tool {
            what: What::Gdt,
            fields: Draft::new(kind),
            editing: None,
            zone: Default::default(),
            on: None,
            at: None,
            moving: false,
            clicked: None,
            component: 0,
            face_pick: None,
        }
    }

    /// The command a new one runs, and the ribbon button that starts the tool.
    fn tool(&self) -> &'static str {
        match self.what {
            What::Dimension => return DIMENSION,
            What::Plane => return PLANE,
            What::Gdt => {}
        }
        match self.fields.kind {
            Kind::Frame => FRAME,
            Kind::Datum => DATUM,
        }
    }

    /// The command OK runs, which names the window: the add, or the edit of a placed one.
    pub(crate) fn command(&self) -> &'static str {
        if self.what != What::Gdt {
            return self.tool();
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
        (self.what != What::Dimension).then(|| self.command())
    }

    /// The window's title.
    pub(crate) fn title(&self) -> &'static str {
        match self.what {
            What::Dimension => return "ui.model_gdt.dimension_title",
            What::Plane => return "ui.model_gdt.plane_title",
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
}

/// The tools: Feature to pick, then the place, then the fields.
pub fn start(app: &SolveApp, id: &str) -> Option<(DialogKind, Vec<SelInput>)> {
    let kind = match id {
        DATUM => Kind::Datum,
        FRAME => Kind::Frame,
        PLANE => return Some(start_plane(app)),
        _ => return None,
    };
    let mut tool = Tool::new(kind);
    tool.fields = Draft::in_units(kind, &app.session.doc.units);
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

/// Annotation Plane: a plane or planar face picked (one selected before it started is taken), or a
/// view's plane chosen, which follows the screen until chosen.
fn start_plane(app: &SolveApp) -> (DialogKind, Vec<SelInput>) {
    let mut tool = Tool::new(Kind::Frame);
    tool.what = What::Plane;
    tool.component = component(app, &tool, &[]);
    let mut on = SelInput::plane("ui.model_gdt.plane_on").tip("ui.model_gdt.plane_on_tip");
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

/// The annotation plane's dimension `sel` is, when it is one: its plane, and its id on it.
pub(crate) fn plane_dimension(sel: &Sel) -> Option<(u64, &str)> {
    let Sel::SketchConstraint { id } = sel else { return None };
    let (plane, id) = id.split_once(':')?;
    Some((plane.parse().ok()?, id))
}

/// The dimension picked in Feature.
fn picked_dimension(inputs: &[SelInput]) -> Option<(u64, &str)> {
    selection::items(inputs, 0).first().and_then(plane_dimension)
}

/// Whether dimension `id` of annotation plane `plane` is picked in the open tool's Feature: the view
/// draws it as picked.
pub(crate) fn dimension_picked(app: &SolveApp, plane: u64, id: &str) -> bool {
    app.dialog.as_ref().is_some_and(|d| matches!(d.kind, DialogKind::ModelGdt(_)) && picked_dimension(&d.inputs) == Some((plane, id)))
}

/// The annotation plane's dimension under `p` of window `window`, in the view being drawn, that a click
/// there picks into the open tool's Feature: its plane, its id and where its value is.
pub(crate) fn dimension_at(app: &SolveApp, window: egui::ViewportId, p: Pos2) -> Option<(u64, String, egui::Rect)> {
    let d = app.dialog.as_ref()?;
    let DialogKind::ModelGdt(k) = &d.kind else { return None };
    let takes = !k.placing(&d.inputs) && d.active_input().is_some_and(|i| i.accept & selection::DIMENSIONS != 0);
    if takes { crate::dim_view::plane_dimension_in(window, app.viewport.tile, p) } else { None }
}

/// Picks dimension `id` of annotation plane `plane` into the open tool's Feature, or says there why
/// it isn't taken: an angle is no size, and a placed frame or datum stays on its own plane.
fn pick_dimension(app: &mut SolveApp, plane: u64, id: &str) {
    let size = app.session.doc.annotations.plane(plane).is_some_and(|p| is_size_dimension(&p.sketch, id));
    let own = editing(app).and_then(|id| plane_with(app, id).map(|p| p.id));
    let Some(mut d) = app.dialog.take() else { return };
    if !size {
        d.pick_refused = Some("ui.drawing_gdt.not_size");
    } else if own.is_some_and(|own| own != plane) {
        d.pick_refused = Some("ui.model_gdt.other_plane");
    } else {
        let fresh = selection::items(&d.inputs, 0).is_empty();
        d.pick(&app.session, Sel::SketchConstraint { id: format!("{plane}:{id}") });
        if let DialogKind::ModelGdt(k) = &mut d.kind {
            k.clicked = None;
            k.fields.feature = rules::Feature::DerivedFeatureOfSize;
            // A new frame on a size starts as a position, as the drawing's does, unless its type is
            // chosen already.
            if fresh && k.editing.is_none() && k.fields.kind == Kind::Frame && !k.fields.type_chosen {
                k.fields.characteristic = rules::Characteristic::Position;
            }
            // A place on another plane is no place on this one.
            if k.on != Some(On::Plane(plane)) {
                k.at = None;
            }
            k.on = Some(On::Plane(plane));
        }
    }
    app.dialog = Some(d);
}

/// Whether placed frame or datum `id` controls a size dimension.
fn on_size(app: &SolveApp, id: u64) -> bool {
    let annotations = &app.session.doc.annotations;
    let controls = annotations.frame(id).map(|(_, f)| &f.controls).or_else(|| annotations.datum(id).map(|(_, d)| &d.controls));
    matches!(controls, Some(ModelControls::Dimension { .. }))
}

/// What a pick is to the rules, as the annotation commands read it: a size dimension's feature of
/// size (a diameter's too, so runout needs a face or an edge here), or a surface.
fn feature(size: bool) -> rules::Feature {
    if size { rules::Feature::DerivedFeatureOfSize } else { rules::Feature::Surface }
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
        _ => plane_dimension(sel).and_then(|(plane, _)| app.session.doc.annotations.plane(plane)).map(|p| p.component),
    });
    let chosen = match k.on {
        Some(On::Plane(id)) => app.session.doc.annotations.plane(id).map(|p| p.component),
        _ => None,
    };
    picked.or(chosen).unwrap_or(app.session.active_component)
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
        tool.fields = Draft::in_units(Kind::Frame, &app.session.doc.units);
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
    tool.fields.feature = feature(on_size(app, id));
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
/// gives way to that component's. A dimension picked in Feature is on its own plane.
fn on(app: &SolveApp, k: &Tool, inputs: &[SelInput]) -> Option<(On, Plane)> {
    if let Some((plane, _)) = picked_dimension(inputs) {
        return Some((On::Plane(plane), model_annotations::plane_of(app, plane)?));
    }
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
        k.fields.feature = rules::Feature::Surface;
    }
}

/// Where the leader ends on the model: the point clicked for the pick in Feature, else that pick's
/// own point, or the feature a picked dimension sizes.
fn leader_end(app: &SolveApp, k: &Tool, sel: &Sel) -> Option<Vec3> {
    match (&k.clicked, sel) {
        (Some((clicked, [x, y, z])), _) if clicked == sel => Some(Vec3::new(*x, *y, *z)),
        (_, Sel::Face { point, .. } | Sel::Edge { point, .. }) => Some(*point),
        _ => plane_dimension(sel).and_then(|(plane, id)| model_annotations::dimension_end(app, plane, id)),
    }
}

/// The leader's end for `sel`, the pick in Feature, as the placed one will have it: on a face its exact
/// point nearest [`leader_end`], which is on the facets the view draws, with the face's normal there
/// ([`LeaderEnd::on_face`], which asks the kernel only when the pick or its body changed, not at every
/// frame).
fn end_as_placed(app: &SolveApp, k: &Tool, sel: &Sel) -> Option<LeaderEnd> {
    let at = leader_end(app, k, sel)?;
    let Sel::Face { body, index, .. } = sel else { return Some(LeaderEnd { at, normal: None, face: None }) };
    let picked = LeaderEnd { at, normal: None, face: Some(*index) };
    let world = crate::open_meshing::shown_world(app);
    let Some(body) = world.body(body).map(|b| &b.body) else { return Some(picked) };
    Some(LeaderEnd::on_face(body, *index, at).unwrap_or(picked))
}

/// What it controls, as `annotation.*.add` takes it: a face by the point picked on it (where its
/// leader ends), an edge by its own point, a dimension by its id. None while Feature is empty.
fn controls(k: &Tool, inputs: &[SelInput]) -> Option<Value> {
    let sel = selection::items(inputs, 0).first()?;
    let at = |p: &Vec3| json!([p.x, p.y, p.z]);
    Some(match sel {
        Sel::Face { point, .. } => match &k.clicked {
            Some((clicked, point)) if clicked == sel => json!({"face": point}),
            _ => json!({"face": at(point)}),
        },
        Sel::Edge { point, .. } => json!({"edge": at(point)}),
        _ => json!({"dimension": plane_dimension(sel)?.1}),
    })
}

/// The tool's panel: Plane, what to do next, Move, then the drawing's GD&T fields.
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
    // What Feature holds decides which types are open: a size dimension, or a surface.
    k.fields.feature = feature(match selection::items(inputs, 0).first() {
        Some(sel) => plane_dimension(sel).is_some(),
        None => k.editing.is_some_and(|id| on_size(app, id)),
    });
    let standard = standard(app, component);
    // Plane: chosen from the list, or following the screen until it is placed; a placed one's or a
    // picked dimension's stays.
    let offered = planes(app, component);
    let now = on(app, k, inputs).map(|(on, _)| on);
    let names: Vec<&str> = offered.iter().map(|(_, name, _)| name.as_str()).collect();
    let before = offered.iter().position(|(o, ..)| Some(*o) == now);
    if k.editing.is_some() || picked_dimension(inputs).is_some() {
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
    if let Some(hint) = face_hint(app, k, inputs) {
        host.show([Field::hint("model_gdt_face_hint", hint)]);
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
    if let Some(frame) = k.editing
        && k.fields.kind == Kind::Frame
        && selection::items(inputs, 0).is_empty()
    {
        k.zone.rows(app, host, frame);
    } else {
        k.zone = Default::default();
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
    k.fields.set_units(&app.session.doc.units);
    k.fields.refused = None;
    if let Some(chosen) = host.gdt_fields(&mut k.fields, &given)
        && let Err(error) = app.run("annotation.standard", json!({"component": component, "standard": chosen}))
    {
        app.set_status(error, true);
    }
    false
}

/// Only explain the current type. The editor's available types, validation and OK stay as they are.
fn face_hint(app: &SolveApp, k: &mut Tool, inputs: &[SelInput]) -> Option<&'static str> {
    use rules::Characteristic::{Cylindricity, Flatness, Roundness};
    let ty = k.fields.characteristic;
    if k.what != What::Gdt || k.fields.kind != Kind::Frame || !matches!(ty, Flatness | Roundness | Cylindricity) {
        return None;
    }
    let shape = feature_face(app, k, inputs)?;
    if !solidcraft_engine::cmd::annotation_shape_mismatch(standard(app, k.component), ty, shape) {
        return None;
    }
    match (ty, shape) {
        (Flatness, ReferenceShape::CylinderFace(_)) => Some(tr!(app, "ui.model_gdt.flatness_on_cylinder")),
        (Cylindricity, ReferenceShape::FlatFace(_)) => Some(tr!(app, "ui.model_gdt.cylindricity_on_plane")),
        (Roundness, ReferenceShape::FlatFace(_)) => Some(tr!(app, "ui.model_gdt.roundness_on_plane")),
        _ => None,
    }
}

fn feature_face(app: &SolveApp, k: &mut Tool, inputs: &[SelInput]) -> Option<ReferenceShape> {
    use solidcraft_engine::doc::annotations::ModelControls;
    let s = &app.session;
    if s.model.is_stale() {
        k.face_pick = None;
        return None;
    }
    let shape = |face: &ModelFace| s.doc.reference_shape(&s.model, Reference::Face(face)).map(|(_, shape)| shape);
    match selection::items(inputs, 0) {
        [selected @ Sel::Face { body, index, .. }] if body_component(app, body) == Some(k.component) => {
            let at = leader_end(app, k, selected)?;
            if let Some(pick) = &k.face_pick
                && pick.revision == s.revision
                && pick.at == at
                && &pick.selected == selected
            {
                return pick.shape;
            }
            // OK names a face by the leader point. At a shared rim that point may name two
            // faces, or a stale pick may now name a different one. Neither warrants advice.
            let placed = s.placed_document();
            let resolved = placed.face_reference(&s.model, &EdgePick::Point(at), &[]).ok().and_then(|face| {
                let expected = placed.face_reference(&s.model, &EdgePick::Index { body: body.clone(), index: *index }, &[]).ok()?;
                if face != expected {
                    return None;
                }
                shape(&face)
            });
            k.face_pick = Some(FacePick { revision: s.revision, selected: selected.clone(), at, shape: resolved });
            resolved
        }
        [] => {
            // Editing keeps the saved feature until a replacement is picked.
            let id = k.editing?;
            let frame = plane_with(app, id)?.frames.iter().find(|f| f.id == id)?;
            let ModelControls::Face { face, .. } = &frame.controls else { return None };
            shape(face)
        }
        _ => None,
    }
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
        What::Gdt => {}
    }
    let controls = controls(k, inputs);
    if k.editing.is_none() && controls.is_none() {
        return Err(tr!(app, "ui.model_gdt.pick_first").into());
    }
    let Some(at) = k.at.filter(|_| !k.moving) else { return Err(tr!(app, "ui.model_gdt.place_first").into()) };
    let component = component(app, k, inputs);
    let standard = standard(app, component);
    if let Some(problem) = k.fields.problem(standard) {
        return Err(problem);
    }
    let mut set = match k.fields.kind {
        Kind::Frame => gdt::frame_values(&k.fields.frame(standard)?),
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

/// A click in the view: places the open tool's box on its plane while it waits for its place, picks
/// the plane dimension clicked into its Feature, or,
/// with no tool open, opens the tool on the placed frame or datum clicked. True when it took the
/// click. The second click of a double-click (`double`) goes with the first, which opened the tool
/// or placed the box: Feature never picks with it, also where the hand drifted off the box (#44085).
pub(crate) fn click(app: &mut SolveApp, window: egui::ViewportId, proj: &Proj, p: Pos2, double: bool) -> bool {
    match app.dialog.as_ref() {
        Some(d) => {
            let DialogKind::ModelGdt(k) = &d.kind else { return false };
            if !k.placing(&d.inputs) {
                if double && k.what == What::Gdt {
                    return true;
                }
                // The tool's own box covers a plane dimension behind it too.
                if owns_pointer(app, proj, p) {
                    return false;
                }
                let Some((plane, id, _)) = dimension_at(app, window, p) else { return false };
                pick_dimension(app, plane, &id);
                return true;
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

/// Whether the open tool's frame or datum, standing at its place, has its box under `p`: it covers
/// the model there, so nothing behind it lights up or is picked (#44085). While the next click places
/// it, the box follows the pointer and covers nothing.
pub(crate) fn owns_pointer(app: &SolveApp, proj: &Proj, p: Pos2) -> bool {
    let Some(d) = app.dialog.as_ref() else { return false };
    let DialogKind::ModelGdt(k) = &d.kind else { return false };
    if k.what != What::Gdt || k.placing(&d.inputs) {
        return false;
    }
    let Some([x, y]) = k.at else { return false };
    let Some((_, plane)) = on(app, k, &d.inputs) else { return false };
    own_box(app, k, &d.inputs, proj, plane.to_world(Vec2::new(x, y))).is_some_and(|b| b.rect.expand(model_annotations::pad(b.scale)).contains(p))
}

/// The open tool's frame or datum as the view draws it.
struct OwnBox {
    kind: model_annotations::Kind,
    layout: rules::Layout,
    rect: egui::Rect,
    /// Screen points per paper mm.
    scale: f32,
}

/// The open tool's frame or datum with its place at `at` in the design. None while its fields make
/// none.
fn own_box(app: &SolveApp, k: &Tool, inputs: &[SelInput], proj: &Proj, at: Vec3) -> Option<OwnBox> {
    let standard = standard(app, component(app, k, inputs));
    let style = Style { text_height_mm: drawing_scene::gdt::TEXT_HEIGHT_MM };
    let (layout, kind) = match k.fields.kind {
        Kind::Frame => {
            (drawing_scene::gdt::frame_items(&k.fields.frame(standard).ok()?, &app.session.doc.units).ok()?, model_annotations::Kind::Frame)
        }
        Kind::Datum => (rules::DatumIdentifier { standard, letters: k.fields.letters.clone() }.layout(style).ok()?, model_annotations::Kind::Datum),
    };
    let scale = model_annotations::view_pixels_per_mm(app, proj);
    let rect = model_annotations::box_rect(kind, proj.to_screen(at)?, layout.size_mm, scale);
    Some(OwnBox { kind, layout, rect, scale })
}

/// The open tool, while it may show the saved zone of the frame it edits.
fn zone_tool(app: &SolveApp) -> Option<&Tool> {
    let d = app.dialog.as_ref()?;
    let DialogKind::ModelGdt(k) = &d.kind else { return None };
    (k.what == What::Gdt && selection::items(&d.inputs, 0).is_empty()).then_some(k)
}

/// The saved zone's part of the highlight scene's key ([`light_zone`]).
pub(crate) fn zone_key(app: &SolveApp) -> Option<(u64, u64, u32)> {
    zone_tool(app).and_then(|k| k.zone.key(app, k.editing))
}

/// The saved zone's two boundaries, in the highlight scene.
pub(crate) fn light_zone(app: &SolveApp, scene: &mut crate::gpu::GpuScene) {
    if let Some(k) = zone_tool(app) {
        k.zone.light(app, scene, k.editing);
    }
}

/// Each frame: the open tool's frame or datum as it will stand, on its plane at the pointer while it
/// waits for its place, else at its place, with its leader to what it controls.
pub(crate) fn show(app: &SolveApp, painter: &egui::Painter, proj: &Proj, pointer: Option<Pos2>) {
    let Some(d) = app.dialog.as_ref() else { return };
    let DialogKind::ModelGdt(k) = &d.kind else { return };
    // The dimension a click here picks into Feature lights up.
    if let Some(p) = pointer.filter(|p| !owns_pointer(app, proj, *p))
        && let Some((_, _, text)) = dimension_at(app, painter.ctx().viewport_id(), p)
    {
        painter.rect_stroke(text.expand(2.0), 2.0, egui::Stroke::new(1.5, Tokens::get().accent), egui::StrokeKind::Outside);
    }
    if k.what == What::Plane {
        if let Some(plane) = shown_plane(app, k, &d.inputs) {
            paint_plane(painter, proj, &plane);
        }
        return;
    }
    if let Some(k) = zone_tool(app) {
        k.zone.paint(app, painter, proj, k.editing);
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
    let Some(OwnBox { kind, layout, rect, scale }) = own_box(app, k, &d.inputs, proj, plane.to_world(local)) else { return };
    let picked = selection::items(&d.inputs, 0).first();
    let picked_end = picked.and_then(|sel| end_as_placed(app, k, sel));
    // A placed one being edited keeps its own end until Feature picks again.
    let end = match picked {
        Some(sel) => model_annotations::end_on_screen(kind, plane_dimension(sel), picked_end.map(|e| e.at), proj, painter.clip_rect(), rect),
        None => k.editing.and_then(|id| model_annotations::end_of(app, id, proj, painter.clip_rect(), rect)),
    };
    let on_face = match picked {
        Some(_) => picked_end.is_some_and(|e| e.face.is_some() && !model_annotations::seen_edge_on(proj, Some(e.at), e.normal)),
        None => k.editing.is_some_and(|id| model_annotations::on_face_of(app, id, proj)),
    };
    model_annotations::paint_box(painter, rect, end, on_face, kind, &layout, Tokens::get().accent, 1.0, scale);
    crate::scenario::publish_rect("viewport:model_gdt_preview", rect);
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
    use crate::scenario::Harness;

    fn tool(h: &Harness, id: &str) -> (Tool, Vec<SelInput>) {
        let (kind, inputs) = start(&h.app, id).unwrap();
        let DialogKind::ModelGdt(k) = kind else { panic!("the GD&T tool") };
        (*k, inputs)
    }

    fn face(x: f64, y: f64, z: f64) -> Sel {
        Sel::Face { body: "Box".into(), index: 0, point: Vec3::new(x, y, z) }
    }

    #[test]
    fn frame_face_hint_agrees_with_choices_without_changing_the_frame() {
        use rules::Characteristic::{Cylindricity, Flatness, Roundness};
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Box"})).unwrap();
        h.app.run("solid.hole", json!({"position": [10, 10, 20], "diameter": 10, "name": "Bore"})).unwrap();
        let pick = |point| {
            let state = h.app.session.model.state();
            let index = solidcraft_engine::doc::appearance::faces_within(state.body("Box").unwrap(), point, 1e-6)[0];
            Sel::Face { body: "Box".into(), index, point }
        };
        let top = pick(Vec3::new(30.0, 15.0, 20.0));
        let wall = pick(Vec3::new(13.0, 14.0, 10.0));
        let (mut k, mut inputs) = tool(&h, FRAME);
        inputs[0].items = vec![wall.clone()];
        assert_eq!(face_hint(&h.app, &mut k, &inputs), Some(tr!("ui.model_gdt.flatness_on_cylinder")));
        assert!(h.app.session.doc.annotations.planes.is_empty(), "the view plane is made only on OK");
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
        k.on = Some(On::Plane(plane));
        k.at = Some([50.0, 20.0]);
        let before = (h.app.session.doc.annotations.clone(), h.app.session.undo.len());
        for (face, ty, expected) in [
            (&top, Flatness, None),
            (&top, Cylindricity, Some(tr!("ui.model_gdt.cylindricity_on_plane"))),
            (&top, Roundness, Some(tr!("ui.model_gdt.roundness_on_plane"))),
            (&wall, Flatness, Some(tr!("ui.model_gdt.flatness_on_cylinder"))),
            (&wall, Cylindricity, None),
            (&wall, Roundness, None),
        ] {
            inputs[0].items = vec![face.clone()];
            k.fields.characteristic = ty;
            let original = commands(&h.app, &k, &inputs).unwrap();
            let hint = face_hint(&h.app, &mut k, &inputs);
            assert_eq!(hint, expected);
            assert_eq!(commands(&h.app, &k, &inputs).unwrap(), original);
            let p = &original[0].1;
            let query = json!({"plane": plane, "controls": p["controls"], "characteristic": p["characteristic"]});
            let reply = h.app.run("annotation.choices", query).unwrap();
            let row = reply["characteristics"].as_array().unwrap().iter().find(|r| r["name"] == p["characteristic"]).unwrap();
            assert_eq!(hint.is_some(), row["rule"] == "shape_mismatch");
        }
        k.fields.characteristic = Flatness;
        k.clicked = Some((wall.clone(), [13.0, 14.0, 20.0]));
        assert_eq!(face_hint(&h.app, &mut k, &inputs), None, "the rim belongs to two faces");
        inputs[0].items = vec![top, wall];
        assert_eq!(face_hint(&h.app, &mut k, &inputs), None);
        inputs[0].items.clear();
        assert_eq!(face_hint(&h.app, &mut k, &inputs), None);
        assert_eq!((h.app.session.doc.annotations.clone(), h.app.session.undo.len()), before);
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

    #[test]
    fn the_saved_zone_only_widens_in_the_view() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 720}));
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10,"body_name":"Plate"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on":{"view":"front"}})).unwrap()["plane"].as_u64().unwrap();
        let datum =
            h.app.run("annotation.datum.add", json!({"plane":plane,"controls":{"face":[20,10,0]},"at":[0,-10]})).unwrap()["id"].as_u64().unwrap();
        let id = h
            .app
            .run(
                "annotation.frame.add",
                json!({"plane":plane,"controls":{"face":[40,10,5]},"at":[42,15],
            "characteristic":"perpendicularity","tolerance_mm":0.1,"datums":[{"letters":"A"}]}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let command = |h: &mut Harness| h.app.run("annotation.zone", json!({"frame":id})).unwrap();
        let before = command(&mut h);
        let saved = |h: &Harness| (serde_json::to_vec(&*h.app.session.doc).unwrap(), h.app.session.undo.len());
        let original = saved(&h);
        let picture = zone::Picture::read(&h.app, id).unwrap();
        assert_eq!(picture.zone.width_mm, 0.1);
        assert_eq!(picture.offsets(1.0), [Vec3::new(-0.05, 0., 0.), Vec3::new(0.05, 0., 0.)]);
        assert_eq!(picture.offsets(50.0), [Vec3::new(-2.5, 0., 0.), Vec3::new(2.5, 0., 0.)]);
        assert!(picture.rims.iter().flatten().all(|p| (p.x - 40.).abs() < 1e-8));
        h.app.fit_view();
        h.frames(3);
        edit(&mut h.app, id);
        h.frames(4);
        let bounds = || crate::scenario::rect_of("viewport:model_zone");
        assert!(bounds().is_none());
        h.step(&json!({"widget":"Show saved zone"})).unwrap();
        h.frames(4);
        let wide = bounds().expect("two boundaries in the view");
        let enlarged = |h: &Harness| {
            let mut found = false;
            for clipped in &h.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                    found |= matches!(shape, egui::Shape::Text(t) if t.galley.text() == "Zone shown 50× wider");
                });
            }
            found
        };
        assert!(enlarged(&h));
        let Some(DialogKind::ModelGdt(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("editor closed") };
        k.zone.scale = 0;
        h.frames(3);
        let real = bounds().unwrap();
        assert!(wide.width() > real.width() || wide.height() > real.height());
        assert!(!enlarged(&h));
        h.step(&json!({"key":"Escape"})).unwrap();
        h.frames(3);
        assert!(bounds().is_none());
        assert_eq!(command(&mut h), before);
        assert_eq!(saved(&h), original);
        h.app.run("annotation.datum.delete", json!({"datum":datum})).unwrap();
        let lost = command(&mut h);
        assert_eq!(lost["status"], "lost");
        assert_eq!(zone::Picture::read(&h.app, id).unwrap_err(), lost["why"].as_str().unwrap());
    }

    /// A face with many holes has many triangles and rims. They are built into the highlight scene
    /// once: later frames and a turned view build and paint none of them again.
    #[test]
    fn the_zone_of_a_perforated_plate_is_built_once() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.rectangle.two_point", json!({"p0":[0,0],"p1":[70,60]})).unwrap();
        for i in 0..30 {
            h.app.run("sketch.circle.center", json!({"center":[10 + 10 * (i % 6),10 + 10 * (i / 6)],"radius":3})).unwrap();
        }
        let sketch = h.app.session.active_sketch.unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"sketch":sketch,"distance":5,"operation":"new_body"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on":{"view":"front"}})).unwrap()["plane"].as_u64().unwrap();
        let id = h
            .app
            .run(
                "annotation.frame.add",
                json!({"plane":plane,"controls":{"face":[2,2,5]},"at":[75,15],"characteristic":"flatness","tolerance_mm":0.1}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        // In perspective the origin's planes are sized anew as the view turns.
        h.app.set_origin_shown(false);
        let segments = zone::Picture::read(&h.app, id).unwrap().rims.iter().map(|rim| rim.len() - 1).sum::<usize>();
        assert!(segments > 30 * 8, "{segments}");
        h.app.fit_view();
        edit(&mut h.app, id);
        h.frames(4);
        let built = |h: &Harness| {
            let scene = crate::viewport::build_highlight(&h.app);
            (scene.overlay.len() / crate::gpu::LINE_SIZE, scene.xray.len() / crate::gpu::TRI_SIZE)
        };
        let painted = |h: &Harness| {
            let mut lines = 0;
            for clipped in &h.shapes {
                crate::test_support::each_shape(&clipped.shape, &mut |shape| lines += usize::from(matches!(shape, egui::Shape::LineSegment { .. })));
            }
            lines
        };
        let (without, plain) = (built(&h), painted(&h));
        h.step(&json!({"widget":"Show saved zone"})).unwrap();
        h.frames(4);
        assert!(crate::scenario::rect_of("viewport:model_zone").is_some());
        let with = built(&h);
        assert_eq!(with.0 - without.0, 2 * segments, "every rim, once for each boundary");
        assert!(with.1 > without.1);
        assert!(painted(&h) < plain + segments, "the rims are not painted a frame at a time");
        // In its own see-through colours, though the pointer has not moved since it was off.
        let t = Tokens::get();
        let scene = crate::viewport::build_highlight(&h.app);
        for ink in [t.preview_cut, t.accent] {
            let fill = crate::viewport::c4(ink.gamma_multiply(0.13));
            let used = scene.xray.as_chunks::<{ crate::gpu::TRI_SIZE }>().0.iter().filter(|corner| {
                let index = corner.get(24..28).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes);
                index.and_then(|i| scene.palette.get(crate::gpu::PaletteIndex(i))) == Some(fill)
            });
            assert_eq!(used.count(), (with.1 - without.1) / 2, "one boundary's fill in {fill:?}");
        }
        let key = crate::viewport::highlight_key(&h.app);
        h.frames(2);
        assert_eq!(crate::viewport::highlight_key(&h.app), key, "nothing new on a later frame");
        h.app.cam.orbit(25.0, 10.0);
        assert_eq!(crate::viewport::highlight_key(&h.app), key, "nor when the view turns");
        let Some(DialogKind::ModelGdt(k)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("editor closed") };
        k.zone.scale = 0;
        assert_ne!(crate::viewport::highlight_key(&h.app), key, "another width is another picture");
        let filled = |triangles: usize| zone::kept_fill(vec![[Vec3::ZERO; 3]; triangles]).len();
        assert_eq!([filled(zone::MAX_FILL), filled(zone::MAX_FILL + 1)], [zone::MAX_FILL, 0], "a larger face shows its outline only");
    }

    #[test]
    fn the_zone_outline_and_normal_follow_the_picked_occurrence() {
        let mut h = Harness::new();
        let part = h.app.run("component.create", json!({"name":"Plate"})).unwrap()["component"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length":40,"width":20,"height":10,"body_name":"Plate"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"component":part,"on":{"view":"front"}})).unwrap()["plane"].as_u64().unwrap();
        h.app.run("component.activate", json!({"component":0})).unwrap();
        let copy = h.app.run("occurrence.copy", json!({"component":part})).unwrap()["occurrence"].as_u64().unwrap();
        let to = json!({"position":[100,200,30],"axis":[1,1,1],"angle":"120 deg"});
        h.app.run("occurrence.move", json!({"occurrence":copy,"to":to,"capture":true})).unwrap();
        // (x,y,z) becomes (100+z,200+x,30+y). The right face is now at y=240.
        let id = h
            .app
            .run(
                "annotation.frame.add",
                json!({"plane":plane,"at":[42,15],"characteristic":"flatness","tolerance_mm":0.1,
            "controls":{"face":{"point":[105,240,40],"path":[copy]}}}),
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let picture = zone::Picture::read(&h.app, id).unwrap();
        assert_eq!(picture.zone.covers.path, vec![copy]);
        let apart = solidcraft_engine::doc::IDENTITY;
        h.app.session.exploded.insert(copy, apart);
        assert!(!picture.displaced(&h.app));
        let previous = h.app.session.pending_moves.insert(copy, apart);
        assert!(picture.displaced(&h.app));
        h.app.session.exploded.remove(&copy);
        h.app.session.pending_moves.remove(&copy);
        if let Some(placement) = previous {
            h.app.session.pending_moves.insert(copy, placement);
        }
        assert!(!picture.displaced(&h.app));
        let middle = Vec3::from(picture.zone.middle.point);
        assert!(middle.dist(Vec3::new(105., 240., 40.)) < 1e-8);
        for (shift, y) in picture.offsets(1.).into_iter().zip([239.95, 240.05]) {
            assert!((middle + shift).dist(Vec3::new(105., y, 40.)) < 1e-8);
            for p in picture.rims.iter().flatten() {
                assert!(((p.y + shift.y) - y).abs() < 1e-8);
                assert!((p.x - 100.).abs() < 1e-8 || (p.x - 110.).abs() < 1e-8 || (p.z - 30.).abs() < 1e-8 || (p.z - 50.).abs() < 1e-8);
            }
        }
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

    /// A box in a design in inches, with annotation plane Front. The plane's id.
    fn box_in_inches(h: &mut Harness) -> u64 {
        h.app.home.open = false;
        h.call("ui.resize", json!({"width": 1280, "height": 900}));
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "front"}})).unwrap()["plane"].as_u64().unwrap();
        h.app.fit_view();
        h.frames(2);
        plane
    }

    /// The open tool and what it picked.
    fn open_tool(h: &Harness) -> (Tool, Vec<SelInput>) {
        let d = h.app.dialog.as_ref().expect("the tool is open");
        let DialogKind::ModelGdt(k) = &d.kind else { panic!("the GD&T tool") };
        ((**k).clone(), d.inputs.clone())
    }

    /// #46383: in a design in inches a new frame starts with a round number of inches, and a number
    /// typed in Tolerance is inches.
    #[test]
    fn a_frame_in_a_design_in_inches_is_typed_in_inches() {
        let mut h = Harness::new();
        let plane = box_in_inches(&mut h);
        let (mut k, mut inputs) = tool(&h, FRAME);
        inputs[0].items = vec![face(40.0, 0.0, 15.0)];
        (k.on, k.at) = (Some(On::Plane(plane)), Some([0.0, 20.0]));
        run(&mut h.app, &k, &inputs).unwrap();
        let frame = h.app.session.doc.annotations.planes[0].frames[0].clone();
        assert!((frame.zone.value_mm - 0.127).abs() < 1e-12, "it starts with 0.005 in, not {} mm", frame.zone.value_mm);

        edit(&mut h.app, frame.id);
        h.frames(4);
        h.step(&json!({"widget": "Tolerance (in)"})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "0.01"})).unwrap();
        h.frames(2);
        let (k, _) = open_tool(&h);
        let typed = k.fields.frame(standard(&h.app, 0)).unwrap().zone.value_mm;
        assert!((typed - 0.254).abs() < 1e-12, "0.01 in is {typed} mm");
    }

    /// #46383: the tool's preview of a frame reads in the design's unit, as on a sheet, and a placed
    /// frame that is only moved keeps its size to the last digit.
    #[test]
    fn a_placed_frame_is_previewed_in_inches_and_keeps_its_size_when_it_is_moved() {
        use solidcraft_engine::doc::display_units::DecimalMarker;
        let mut h = Harness::new();
        let plane = box_in_inches(&mut h);
        let add = json!({"plane": plane, "controls": {"face": [40, 0, 15]}, "at": [0, 20], "characteristic": "flatness", "tolerance_mm": 0.12345});
        let id = h.app.run("annotation.frame.add", add).unwrap()["id"].as_u64().unwrap();
        edit(&mut h.app, id);
        h.frames(4);
        let (mut k, inputs) = open_tool(&h);
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let preview = own_box(&h.app, &k, &inputs, &proj, Vec3::new(0.0, 0.0, 20.0)).expect("the preview is drawn").layout;
        let frame = h.app.session.doc.annotations.planes[0].frames[0].frame(standard(&h.app, 0));
        assert!(preview == drawing_scene::gdt::frame_items_in(&frame, "in", DecimalMarker::Point).unwrap(), "it reads 0.0049, as on a sheet");
        k.at = Some([5.0, 25.0]);
        run(&mut h.app, &k, &inputs).unwrap();
        let frame = &h.app.session.doc.annotations.planes[0].frames[0];
        assert_eq!((frame.at, frame.zone.value_mm), ([5.0, 25.0], 0.12345));
    }

    /// #39601: a position frame needs a feature of size, a size dimension on an annotation plane.
    /// Feature takes one by a click on its value, though the value lies over a face: the frame goes on
    /// the dimension's plane, and opened again it still controls that size. An angle is refused.
    #[test]
    fn a_position_frame_takes_a_dimension_clicked_in_the_view() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        h.app.run("solid.hole", json!({"position": [20, 15, 30], "diameter": "8 mm", "depth": "30 mm"})).unwrap();
        let add_plane =
            |h: &mut Harness, view: &str| h.app.run("annotation.plane.add", json!({"on": {"view": view}})).unwrap()["plane"].as_u64().unwrap();
        let plane = add_plane(&mut h, "top");
        h.app.run("annotation.datum.add", json!({"plane": plane, "controls": {"face": [5, 5, 0]}, "at": [0, -10]})).unwrap();
        // The hole's rim, then the angle between two square edges of the top.
        let rim = json!([{"edge": [24, 15, 30], "body": "Box"}]);
        h.app.run(DIMENSION, json!({"sketch": plane, "entities": rim, "text_at": [30, 25]})).unwrap();
        let corner = json!([{"edge": [40, 0, 30], "body": "Box"}, {"edge": [80, 20, 30], "body": "Box"}]);
        h.app.run(DIMENSION, json!({"sketch": plane, "entities": corner, "text_at": [65, 10]})).unwrap();
        let ids: Vec<(String, bool)> =
            h.app.session.doc.annotations.planes[0].sketch.constraints.iter().map(|c| (c.id.clone(), c.kind.is_angle())).collect();
        let id_of = |angle: bool| ids.iter().find(|(_, a)| *a == angle).map(|(id, _)| id.clone()).unwrap();
        let (hole, angle) = (id_of(false), id_of(true));
        h.app.start(FRAME);
        h.frames(3);
        let text = |id: &str| crate::dim_view::model_drawn().into_iter().find(|(on, of, _)| *on == plane && of == id).expect("its value is drawn").2;
        let click = |h: &mut Harness, at: Pos2| {
            h.step(&json!({"click": [at.x, at.y]})).unwrap();
            h.frames(2);
        };
        let state = |h: &Harness| {
            let d = h.app.dialog.as_ref().expect("the tool stays open");
            let DialogKind::ModelGdt(k) = &d.kind else { panic!("the GD&T tool") };
            ((**k).clone(), d.inputs.clone(), d.pick_refused)
        };
        let at = text(&angle);
        click(&mut h, at);
        let (_, inputs, refused) = state(&h);
        assert!(inputs[0].items.is_empty(), "neither the angle nor the face under it: {:?}", inputs[0].items);
        assert_eq!(refused, Some("ui.drawing_gdt.not_size"));

        let at = text(&hole);
        click(&mut h, at);
        let (mut k, inputs, refused) = state(&h);
        assert_eq!(inputs[0].items, [Sel::SketchConstraint { id: format!("{plane}:{hole}") }]);
        assert_eq!((refused, k.fields.feature, k.at), (None, rules::Feature::DerivedFeatureOfSize, None), "picked, and not placed yet");
        assert_eq!(k.fields.characteristic, rules::Characteristic::Position, "a frame on a size starts as a position");
        // The hole's axis stands at (20, 15), and the Top plane lies at z = 0.
        let end = leader_end(&h.app, &k, &inputs[0].items[0]).expect("its leader ends at the hole");
        assert!(end.dist(Vec3::new(20.0, 15.0, 0.0)) < 1e-6, "{end:?}");

        let zone = rules::Zone { value_mm: 0.1, shape: rules::ZoneShape::Width, material: None, projected_height_mm: None };
        k.fields.set_frame(rules::Characteristic::Position, &zone, &[rules::DatumReference { identifier: "A".into(), material: None }]);
        k.at = Some([45.0, 20.0]);
        let cmds = commands(&h.app, &k, &inputs).unwrap();
        assert_eq!(cmds.len(), 1, "it goes on the dimension's plane");
        assert_eq!((&cmds[0].1["plane"], &cmds[0].1["controls"]), (&json!(plane), &json!({"dimension": hole})));
        run(&mut h.app, &k, &inputs).unwrap();
        h.app.dialog = None;
        let frame = h.app.session.doc.annotations.planes[0].frames[0].clone();
        assert_eq!(frame.controls, ModelControls::Dimension { constraint: hole.clone() });

        // Opened again, it still controls a size, so OK takes it. A dimension of another plane, whose
        // id can be the same, isn't taken for its own plane's.
        let front = add_plane(&mut h, "front");
        let upright = json!([{"vertex": [0, 0, 0], "body": "Box"}, {"vertex": [0, 0, 30], "body": "Box"}]);
        h.app.run(DIMENSION, json!({"sketch": front, "entities": upright, "type": "vertical", "text_at": [-20, 15]})).unwrap();
        let other = h.app.session.doc.annotations.plane(front).unwrap().sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone();
        edit(&mut h.app, frame.id);
        h.frames(2);
        let (k, inputs, _) = state(&h);
        assert_eq!(commands(&h.app, &k, &inputs).unwrap()[0].0, "annotation.frame.edit");
        pick_dimension(&mut h.app, front, &other);
        let (_, inputs, refused) = state(&h);
        assert!(inputs[0].items.is_empty());
        assert_eq!(refused, Some("ui.model_gdt.other_plane"));
        pick_dimension(&mut h.app, plane, &hole);
        let (k, inputs, _) = state(&h);
        assert_eq!(k.at, Some([45.0, 20.0]), "picked again on its own plane, it stays where it is");
        assert_eq!(commands(&h.app, &k, &inputs).unwrap()[0].1["set"]["controls"], json!({"dimension": hole}));
    }

    /// A box with a hole, its diameter on the Top view's annotation plane: the plane and the
    /// dimension's id.
    fn sized_hole(h: &mut Harness) -> (u64, String) {
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        h.app.run("solid.hole", json!({"position": [20, 15, 30], "diameter": "8 mm", "depth": "30 mm"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "top"}})).unwrap()["plane"].as_u64().unwrap();
        h.app.run(DIMENSION, json!({"sketch": plane, "entities": [{"edge": [24, 15, 30], "body": "Box"}], "text_at": [30, 25]})).unwrap();
        let sketch = &h.app.session.doc.annotations.planes[0].sketch;
        (plane, sketch.constraints.iter().find(|c| c.kind.is_dimension()).unwrap().id.clone())
    }

    /// #39743: a type chosen before the size dimension is picked stays, one a size takes
    /// (perpendicularity) and the one the tool starts with (flatness).
    #[test]
    fn a_type_chosen_before_the_dimension_is_picked_stays() {
        for chosen in [rules::Characteristic::Perpendicularity, rules::Characteristic::Flatness] {
            let mut h = Harness::new();
            let (plane, hole) = sized_hole(&mut h);
            h.app.start(FRAME);
            h.frames(4);
            let word = if chosen == rules::Characteristic::Flatness { "flatness" } else { "perpendicularity" };
            let press = |h: &mut Harness, name: &str| {
                let at = crate::scenario::rect_of(name).unwrap_or_else(|| panic!("missing {name}")).center();
                h.step(&json!({"click": [at.x, at.y]})).unwrap();
                h.frames(4);
            };
            press(&mut h, "drawing:gdt:type");
            h.step(&json!({"text": word})).unwrap();
            h.frames(4);
            press(&mut h, &format!("drawing:gdt:type:{word}"));
            pick_dimension(&mut h.app, plane, &hole);
            h.frames(2);
            let DialogKind::ModelGdt(k) = &h.app.dialog.as_ref().expect("the tool stays open").kind else { panic!("the GD&T tool") };
            assert_eq!((k.fields.characteristic, k.fields.feature), (chosen, rules::Feature::DerivedFeatureOfSize));
        }
    }

    /// #39743: with two Model tiles side by side, a click on the dimension's value picks it in either
    /// tile, though the other tile drew its own values last.
    #[test]
    fn a_dimension_is_picked_in_each_of_two_tiles() {
        let mut h = Harness::new();
        let (plane, hole) = sized_hole(&mut h);
        assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
        h.app.start(FRAME);
        h.frames(10);
        let tiles: Vec<u64> = crate::dim_view::model_text_in_tiles(plane, &hole).into_iter().map(|(tile, _)| tile).collect();
        assert_eq!(tiles.len(), 2, "its value is drawn in each tile");
        for tile in tiles {
            h.app.dialog = None;
            h.app.start(FRAME);
            h.frames(5);
            let drawn = crate::dim_view::model_text_in_tiles(plane, &hole);
            let at = drawn.iter().find(|(of, _)| *of == tile).map(|(_, at)| *at).unwrap();
            assert!(!crate::shell::covered(&h.app, at), "no panel lies over the value in tile {tile}: {at:?}");
            h.step(&json!({"click": [at.x, at.y]})).unwrap();
            h.frames(2);
            let picked = h.app.dialog.as_ref().expect("the tool stays open").inputs[0].items.clone();
            assert_eq!(picked, [Sel::SketchConstraint { id: format!("{plane}:{hole}") }], "tile {tile}");
        }
    }

    /// The Top view's annotation plane with its hole's diameter, seen from the top in two Model tiles
    /// side by side: the plane, the dimension's id, and each tile with where its value is.
    fn hole_in_two_tiles(h: &mut Harness) -> (u64, String, Vec<(u64, Pos2)>) {
        let (plane, hole) = sized_hole(h);
        h.call("ui.view", json!({"view": "top"}));
        h.frames(4);
        assert_eq!(crate::documents::view_layout(&mut h.app, solidcraft_views::Preset::SideBySide), 2);
        h.frames(10);
        let tiles = crate::dim_view::model_text_in_tiles(plane, &hole);
        assert_eq!(tiles.len(), 2, "its value is drawn in each tile");
        (plane, hole, tiles)
    }

    /// #41118: with two Model tiles side by side, a right-click on the dimension's value opens its own
    /// menu in either tile, not that of the face behind it.
    #[test]
    fn a_dimensions_menu_opens_in_each_of_two_tiles() {
        let mut h = Harness::new();
        let (plane, hole, tiles) = hole_in_two_tiles(&mut h);
        for (tile, at) in tiles {
            assert!(!crate::shell::covered(&h.app, at), "no panel lies over the value in tile {tile}: {at:?}");
            h.step(&json!({"click": [at.x, at.y], "button": "right"})).unwrap();
            h.frames(2);
            let own = crate::context_menu::Target::PlaneDimension { plane, id: hole.clone() };
            assert!(h.app.menu.target == own, "tile {tile}");
            h.step(&json!({"key": "Escape"})).unwrap();
            h.app.menu.target = Default::default();
            h.frames(4);
        }
    }

    /// #41118: so does a right-click on a datum's box: neither tile's drawing drops the other's.
    #[test]
    fn a_datums_menu_opens_in_each_of_two_tiles() {
        let mut h = Harness::new();
        let (plane, _, _) = hole_in_two_tiles(&mut h);
        let datum = h.app.run(DATUM, json!({"plane": plane, "controls": {"face": [60, 10, 30]}, "at": [50, 30]})).unwrap()["id"].as_u64().unwrap();
        h.frames(4);
        let boxes = crate::model_annotations::drawn_rects(datum);
        assert_eq!(boxes.len(), 2, "its box is kept for each tile");
        for at in boxes.into_iter().map(|r| r.center()) {
            assert!(!crate::shell::covered(&h.app, at), "no panel lies over the box: {at:?}");
            h.step(&json!({"click": [at.x, at.y], "button": "right"})).unwrap();
            h.frames(2);
            assert!(h.app.menu.target == crate::context_menu::Target::Annotation { id: datum }, "{at:?}");
            h.step(&json!({"key": "Escape"})).unwrap();
            h.app.menu.target = Default::default();
            h.frames(4);
        }
    }

    /// #41118: the value drags in either tile, one undo step a drag.
    #[test]
    fn a_dimensions_value_drags_in_each_of_two_tiles() {
        let mut h = Harness::new();
        let (plane, hole, tiles) = hole_in_two_tiles(&mut h);
        let text = |h: &Harness| {
            let sketch = &h.app.session.doc.annotations.plane(plane).unwrap().sketch;
            sketch.constraints.iter().find(|c| c.id == hole).unwrap().text.unwrap()
        };
        for tile in tiles.into_iter().map(|(tile, _)| tile) {
            let at = crate::dim_view::model_text_in_tiles(plane, &hole).into_iter().find(|(of, _)| *of == tile).unwrap().1;
            assert!(!crate::shell::covered(&h.app, at), "no panel lies over the value in tile {tile}: {at:?}");
            let (before, undo) = (text(&h), h.app.session.undo.len());
            h.step(&json!({"drag": [[at.x, at.y], [at.x + 30.0, at.y - 20.0]], "steps": 6})).unwrap();
            h.frames(4);
            let after = text(&h);
            assert!(after.x > before.x && after.y > before.y, "tile {tile}: {before:?} -> {after:?}");
            assert_eq!(h.app.session.undo.len(), undo + 1, "tile {tile}: one undo step");
        }
    }

    /// #41118: the shown tile draws nothing over the other one. A dimension whose value, seen in the
    /// shown tile, would lie in the middle of the other is painted nowhere there; one whose value lies
    /// in the shown tile is painted where it is looked for.
    #[test]
    fn a_tiles_dimensions_are_not_drawn_over_the_other_tile() {
        let mut h = Harness::new();
        let (plane, hole, _) = hole_in_two_tiles(&mut h);
        let card = h.app.viewport.cards[0].1;
        let shown = h.app.viewport.rect.unwrap();
        // Where the top view has x = 0 and x = 10 on screen: the x that lies in the other tile's middle.
        let points = h.call("ui.worldToScreen", json!({"points": [[0, 20, 0], [10, 20, 0]]}))["result"].clone();
        let x_of = |i: usize| points[i][0].as_f64().unwrap();
        // A dimension of the edge at `edge_x`, its value where screen x is `screen_x`: where that is.
        let mut dimension = |edge_x: f64, screen_x: f32| {
            let x = (f64::from(screen_x) - x_of(0)) / (x_of(1) - x_of(0)) * 10.0;
            let edge = json!([{"edge": [edge_x, 20, 30], "body": "Box"}]);
            h.app.run(DIMENSION, json!({"sketch": plane, "entities": edge, "text_at": [x, 20]})).unwrap();
            h.frames(4);
            let at = h.call("ui.worldToScreen", json!({"points": [[x, 20, 0]]}))["result"][0].clone();
            Pos2::new(at[0].as_f64().unwrap() as f32, at[1].as_f64().unwrap() as f32)
        };
        let inside = dimension(0.0, shown.center().x + shown.width() * 0.25);
        let at = dimension(80.0, card.center().x);
        assert!(shown.shrink(40.0).contains(inside), "it lies in the shown tile: {inside:?}, {shown:?}");
        assert!(card.shrink(40.0).contains(at), "seen in the shown tile, it lies over the other: {at:?}, {card:?}");
        let seen = |value: &str, tile: egui::Rect| {
            let painted = |clip: &egui::Rect, shape: &egui::Shape| {
                matches!(shape, egui::Shape::Text(text) if text.galley.text().contains(value)
                    && clip.intersect(tile).contains(text.pos + text.galley.size() * 0.5))
            };
            h.shapes.iter().filter(|s| painted(&s.clip_rect, &s.shape)).count()
        };
        let round = |at: Pos2| egui::Rect::from_center_size(at, egui::vec2(60.0, 40.0));
        assert_eq!(seen("40.00", round(inside)), 1, "the value in the shown tile shows");
        assert_eq!(seen("40.00", round(at)), 0, "nothing of it over the other tile");
        assert_eq!(seen("8.00", shown), 1, "the hole's own value still shows");
        assert!(crate::dim_view::model_text_in_tiles(plane, &hole).len() == 2, "in both tiles");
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

    /// The planes of a component placed twice stand together at the placement being worked in, also
    /// when all that changed since they stood at the other one is a frame on one of them (#36651).
    #[test]
    fn the_planes_of_a_component_placed_twice_stay_together_when_one_is_edited() {
        let mut h = Harness::new();
        let created = h.app.run("component.create", json!({"name": "Frame", "grounded": false})).unwrap();
        let (component, first) = (created["component"].as_u64().unwrap(), created["occurrence"].as_u64().unwrap());
        h.app.run("solid.box", json!({"length": 100, "width": 20, "height": 30, "body_name": "Bar"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        let copy = h.app.run("occurrence.copy", json!({"component": component, "translate": [0, 70, 0]})).unwrap();
        let second = copy["occurrence"].as_u64().unwrap();
        let mut plane = |view: &str| -> (u64, u64) {
            let plane = json!({"component": component, "on": {"view": view}});
            let plane = h.app.run("annotation.plane.add", plane).unwrap()["plane"].as_u64().unwrap();
            let frame = json!({"plane": plane, "characteristic": "flatness", "tolerance_mm": 0.1, "controls": {"face": [50, 0, 15]}, "at": [0, -10]});
            (plane, h.app.run("annotation.frame.add", frame).unwrap()["id"].as_u64().unwrap())
        };
        let ((front, edited), (top, _)) = (plane("front"), plane("top"));
        // Where both planes stand along Y with a placement of the component active, after an edit of
        // the front plane's frame if there is one.
        let mut stand = |occurrence: u64, tolerance: Option<f64>| {
            h.app.run("component.activate", json!({"component": component, "occurrence": occurrence, "path": [occurrence]})).unwrap();
            if let Some(tolerance) = tolerance {
                h.app.run("annotation.frame.edit", json!({"frame": edited, "set": {"tolerance_mm": tolerance}})).unwrap();
            }
            [front, top].map(|plane| model_annotations::plane_of(&h.app, plane).unwrap().origin.y)
        };
        assert_eq!(stand(first, None), [0.0, 0.0]);
        assert_eq!(stand(second, Some(0.2)), [70.0, 70.0], "the second one active, then one frame edited");
        assert_eq!(stand(first, None), [0.0, 0.0], "the first one active again");
        assert_eq!(stand(first, Some(0.3)), [0.0, 0.0]);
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
