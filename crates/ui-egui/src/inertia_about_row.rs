//! The About row of the Properties window (#10998): its moment of inertia is about the centre of
//! mass, or about an edge, an axis or a point picked in the view. The picking goes through a
//! [`crate::dialogs::Kind::InertiaAbout`] dialog, so it is the picking of every other field,
//! while this row draws the field. The pick is measured by the command the window asked
//! (`about` in `component.properties` and `occurrence.properties`), highlighted in the view, and
//! kept while the window is open: nothing of it is saved in the design.

use cad_values::Vec3;
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::doc::construct::GeoRef;
use solidcraft_engine::doc::{ModelState, naming};
use solidcraft_engine::{Sel, Session};
use solidcraft_ui_intent::form::{GeometryPick, PickOutcome};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::selection::{AXIS_PICKS, CONSTRUCTION_POINTS, ORIGIN, SelInput, VERTICES};
use crate::tool_form::{Accessory, Field, render_region};
use crate::ui_kit;
use crate::viewport::Proj;

/// What the window's moment of inertia is about: the centre of mass, until something is picked.
#[derive(Default)]
pub struct About {
    pick: Option<Pick>,
    /// Why the pick gives no line or point in the design as it was last measured.
    refused: Option<String>,
}

impl About {
    /// The next measurement asks about the pick again: the design or the object changed.
    pub(crate) fn retry(&mut self) {
        self.refused = None;
    }
}

enum Pick {
    /// An edge, face or vertex of one placement of a body, in the body's own coordinates: it
    /// goes where that placement goes, and other placements of the part are never taken for it.
    Body { geometry: GeoRef, source: String, path: Vec<u64>, body: String },
    /// An origin axis or point, construction geometry or a sketch line, as the commands take it.
    Named { about: Value, feature: Option<u64>, name: String },
}

impl Pick {
    fn new(app: &SolveApp, sel: &Sel) -> Option<Pick> {
        let named = |about: Value, feature: Option<u64>, name: String| Some(Pick::Named { about, feature, name });
        match sel {
            Sel::Edge { body, .. } | Sel::Face { body, .. } => Pick::on_body(&app.session, sel, body),
            Sel::Vertex { body, .. } if !body.is_empty() => Pick::on_body(&app.session, sel, body),
            Sel::Vertex { .. } => named(json!({"point": {"type": "origin"}}), None, tr!(app, "ui.origin").to_string()),
            Sel::Axis { name, feature } => named(json!({"axis": Sel::pick_key(name, *feature)}), *feature, geometry_name(app, sel, name)),
            Sel::ConstructionPoint { name, feature } => {
                named(json!({"point": {"construct_point": Sel::pick_key(name, *feature)}}), *feature, geometry_name(app, sel, name))
            }
            Sel::SketchCurve { id, .. } => {
                let sketch = crate::dialogs::picks_sketch(app, std::slice::from_ref(sel), None)?;
                let name = tr!("ui.properties.about_sketch_line", sketch = &app.session.doc.feature_label(sketch));
                named(json!({"axis": {"sketch": sketch, "curve": id}}), Some(sketch), name)
            }
            _ => None,
        }
    }

    fn on_body(s: &Session, sel: &Sel, picked: &str) -> Option<Pick> {
        let state = s.model.state();
        let (body, source, _, path, frame) =
            s.placed_document().body_frames_with_source(&state).into_iter().find(|(body, ..)| body.as_str() == picked)?;
        let definition = state.body(&source)?;
        let own = |at: Vec3| {
            let into = solidcraft_kernel::affine::inverse(&frame).ok()?;
            Some(solidcraft_engine::doc::apply_point(&into, at))
        };
        let name = |names: &[String], index: usize| names.get(index).filter(|name| !name.is_empty()).cloned();
        let geometry = match sel {
            Sel::Edge { index, point, .. } => GeoRef::Edge { at: own(*point)?, name: name(&naming::edge_names(definition), *index) },
            Sel::Face { index, point, .. } => GeoRef::Face { at: own(*point)?, name: name(&naming::face_names(definition), *index), body: None },
            Sel::Vertex { point, .. } => {
                let mut vertex = GeoRef::Vertex { at: own(*point)?, edges: None };
                vertex.name_picks_on(&ModelState { bodies: vec![definition.clone()], ..ModelState::default() }, None);
                vertex
            }
            _ => return None,
        };
        Some(Pick::Body { geometry, source, path, body })
    }

    /// The commands' `about` for the design as it is now; `None` once the placement or the
    /// feature picked is gone.
    fn about(&mut self, s: &Session) -> Option<Value> {
        match self {
            Pick::Named { about, feature, .. } => feature.is_none_or(|id| s.doc.feature(id).is_some()).then(|| about.clone()),
            Pick::Body { geometry, source, path, body } => {
                let state = s.model.state();
                let placed = s.design_document().body_frames_with_source(&state);
                let (now, .., frame) = placed.into_iter().find(|(_, of, _, at, _)| of == source && at == path)?;
                let mut geometry = geometry.clone();
                let key = match &mut geometry {
                    GeoRef::Edge { at, .. } | GeoRef::Face { at, .. } => {
                        *at = solidcraft_engine::doc::apply_point(&frame, *at);
                        "axis"
                    }
                    GeoRef::Vertex { at, .. } => {
                        *at = solidcraft_engine::doc::apply_point(&frame, *at);
                        "point"
                    }
                    _ => return None,
                };
                let mut picked = serde_json::to_value(&geometry).ok()?;
                picked["body"] = json!(now);
                *body = now;
                Some(json!({ key: picked }))
            }
        }
    }

    /// What was picked, as the field says it: "Edge of Block".
    fn label(&self) -> String {
        match self {
            Pick::Named { name, .. } => name.clone(),
            Pick::Body { geometry, body, .. } => match geometry {
                GeoRef::Edge { .. } => tr!("ui.properties.about_edge", body = body),
                GeoRef::Face { .. } => tr!("ui.properties.about_face", body = body),
                _ => tr!("ui.properties.about_vertex", body = body),
            },
        }
    }
}

/// An axis or construction point by its name; a component's origin by its placement's.
fn geometry_name(app: &SolveApp, sel: &Sel, name: &str) -> String {
    match sel {
        Sel::Axis { name, feature: None } if matches!(name.as_str(), "X" | "Y" | "Z") => tr!("ui.properties.about_world_axis", axis = name),
        _ => crate::dialogs::component_origin_label(&app.session, app.preferences.origin_plane_names, name).unwrap_or_else(|| name.to_string()),
    }
}

/// Whether the field takes this pick. A flat face has no axis; a curved edge is taken, and one
/// without an axis says so in the row.
pub(crate) fn takes(s: &Session, sel: &Sel) -> bool {
    !matches!(sel, Sel::Face { .. }) || crate::dialogs::round_axis(s, sel).is_some()
}

fn picking(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::InertiaAbout))
}

fn stop_picking(app: &mut SolveApp) {
    if picking(app) {
        app.dialog = None;
    }
}

/// The window closed or opened on something else: it starts with the centre of mass each time.
pub(crate) fn reset(app: &mut SolveApp) {
    app.menu.props_about = About::default();
    stop_picking(app);
}

/// `params` of `command` with the pick as its `about`. A pick that is gone is left out, and the
/// row says so.
pub(crate) fn with_about(app: &mut SolveApp, command: &str, params: &Value) -> Value {
    let mut params = params.clone();
    let about = &mut app.menu.props_about;
    if !matches!(command, "component.properties" | "occurrence.properties") || about.refused.is_some() {
        return params;
    }
    let Some(pick) = &mut about.pick else { return params };
    match pick.about(&app.session) {
        Some(value) => params["about"] = value,
        None => about.refused = Some(tr!("ui.properties.about_gone").to_string()),
    }
    params
}

/// The command refused what it was asked. True when that was with the pick in it: the row shows
/// the reason, and the window measures again without it.
pub(crate) fn refused(app: &mut SolveApp, error: &str) -> bool {
    let about = &mut app.menu.props_about;
    if about.pick.is_none() || about.refused.is_some() {
        return false;
    }
    let reason = crate::i18n::tr_engine_error(error);
    let reason = reason.strip_prefix("`about`: ").unwrap_or(&reason);
    about.refused =
        Some(if reason.contains("picked is no longer there") { tr!("ui.properties.about_gone").to_string() } else { reason.to_string() });
    true
}

/// What the user asked of the row.
pub(crate) enum Asked {
    Pick,
    CentreOfMass,
}

/// The About row: the centre of mass or a pick, and the field with the pick.
pub(crate) fn show(app: &SolveApp, ui: &mut egui::Ui) -> Option<Asked> {
    let about = &app.menu.props_about;
    let active = picking(app);
    let label = tr!(app, "ui.properties.about").to_string();
    let options = [solidcraft_ui_text::tr_label("Center of mass").to_string(), tr!(app, "ui.properties.about_picks").to_string()];
    let shown = usize::from(active || about.pick.is_some());
    let mut chosen = shown;
    let tip = tr!(app, "ui.properties.about_tip").to_string();
    ui_kit::row(ui, &label, |ui| ui_kit::dropdown(ui, "sc_props_inertia_about", &mut chosen, &[&options[0], &options[1]])).on_hover_text(&tip);
    if chosen != shown {
        return Some(if chosen == 0 { Asked::CentreOfMass } else { Asked::Pick });
    }
    if shown == 0 {
        return None;
    }
    let prompt = match &about.pick {
        Some(pick) => tr!("ui.properties.about_picked", item = &pick.label()),
        None => tr!(app, "ui.properties.about_prompt").to_string(),
    };
    let pick = GeometryPick {
        label: "",
        prompt: &prompt,
        help: &tip,
        active,
        filled: about.pick.is_some(),
        available: true,
        clearable: about.pick.is_some(),
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    };
    let mut outcome = PickOutcome::default();
    render_region(ui, [Field::accessory("inertia_about", Accessory::GeometryPick(&pick, &mut outcome)).target("properties:about_pick")]);
    if let Some(reason) = &about.refused {
        ui_kit::text(ui, reason, ui_kit::Text::Report("inertia_about", true));
    }
    if outcome.clear {
        return Some(Asked::CentreOfMass);
    }
    outcome.activate.then_some(Asked::Pick)
}

/// Do what the row was asked, once the window is drawn.
pub(crate) fn act(app: &mut SolveApp, asked: Asked) {
    match asked {
        Asked::CentreOfMass => {
            let measured = app.menu.props_about.pick.is_some();
            reset(app);
            if measured {
                crate::design_properties::measure_again(app);
            }
        }
        Asked::Pick if picking(app) => stop_picking(app),
        Asked::Pick if app.tool.is_some() || app.dialog.is_some() || app.applying.is_some() => {
            app.set_status(tr!(app, "ui.edit_in_place_busy").to_string(), true);
        }
        Asked::Pick => {
            let accept = AXIS_PICKS | VERTICES | CONSTRUCTION_POINTS | ORIGIN;
            let mut picker = Dialog::new(Kind::InertiaAbout, vec![SelInput::new("ui.properties.about", accept, false).tip("ui.properties.about_tip")]);
            picker.awaiting_pick = true;
            app.dialog = Some(picker);
        }
    }
}

/// A frame of the picking, whose dialog `d` was taken out of the app: it ends with a pick, with
/// Escape, or with the window.
pub(crate) fn picking_frame(app: &mut SolveApp, d: Dialog, escape: bool) {
    if escape {
        app.esc_handled = true;
        return;
    }
    if app.menu.props.is_none() && app.menu.props_measuring.is_none() {
        return;
    }
    let Some(sel) = d.inputs.first().and_then(|input| input.items.first()).cloned() else {
        app.dialog = Some(d);
        return;
    };
    let Some(pick) = Pick::new(app, &sel) else {
        app.set_status(tr!(app, "ui.properties.about_tip").to_string(), true);
        return;
    };
    app.menu.props_about = About { pick: Some(pick), refused: None };
    crate::design_properties::measure_again(app);
}

/// What the window shows in place of the centre of mass's values while something is picked.
pub(crate) enum Reading {
    /// About a line: the moment and the radius of gyration.
    Line(Vec<(String, String)>),
    /// About a point: the tensor, as `component.properties` gives one, and what it is about.
    Point { total: Value, note: String },
    /// The pick gives no value; the row says why.
    Nothing,
}

/// `None` for the centre of mass.
pub(crate) fn reading(app: &SolveApp, total: &Value) -> Option<Reading> {
    let about = &app.menu.props_about;
    about.pick.as_ref()?;
    let measured = &total["inertia_about"];
    if about.refused.is_some() {
        return Some(Reading::Nothing);
    }
    let (k, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    if measured["point"].is_array() {
        let note = tr!("ui.properties.about_point_note", unit = unit);
        return Some(Reading::Point { total: json!({"inertia_g_mm2": measured["inertia_g_mm2"]}), note });
    }
    let (Some(moment), Some(radius)) = (measured["moment_g_mm2"].as_f64(), measured["radius_of_gyration_mm"].as_f64()) else {
        return Some(Reading::Nothing);
    };
    Some(Reading::Line(vec![
        (
            tr!(app, "ui.properties.about_axis").to_string(),
            format!("{} g·{unit}²", crate::design_properties::number_text(app, moment * k * k)),
        ),
        (tr!(app, "ui.properties.radius_of_gyration").to_string(), format!("{} {unit}", crate::design_properties::number_text(app, radius * k))),
    ]))
}

/// The line or point the shown values are about, in the selection's colour over the model.
pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    if app.menu.props_about.pick.is_none() {
        return;
    }
    let Some((_, reply)) = &app.menu.props else { return };
    let about = &reply["total"]["inertia_about"];
    let read = crate::design_properties::point;
    let t = solidcraft_theme::Tokens::view();
    if let Some(at) = read(&about["point"]).and_then(|p| proj.to_screen(p)) {
        painter.circle(at, 5.0, t.sel_edge, Stroke::new(1.6, t.panel));
    }
    let Some((origin, direction)) = read(&about["axis"]["origin"]).zip(read(&about["axis"]["direction"])) else { return };
    let (a, b) = crate::viewport::axis_span(app, &crate::viewport::view_bounds(app), origin, direction);
    let Some((from, to)) = crate::viewport::line_in_view(&proj.vp, a, b - a) else { return };
    let ends = (proj.to_screen(a.lerp(b, from.max(0.0))), proj.to_screen(a.lerp(b, to.min(1.0))));
    if let (Some(p), Some(q)) = ends
        && from < 1.0
        && to > 0.0
    {
        painter.line_segment([p, q], Stroke::new(2.4, t.sel_edge));
    }
}
