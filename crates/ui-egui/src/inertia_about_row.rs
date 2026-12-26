//! The About row of the Properties window (#10998): its moment of inertia is about the centre of
//! mass, or about an edge, an axis or a point picked in the view. The picking goes through a
//! [`crate::dialogs::Kind::InertiaAbout`] dialog, so it is the picking of every other field,
//! while this row draws the field. The pick is measured by the command the window asked
//! (`about` in `component.properties` and `occurrence.properties`), highlighted in the view, and
//! kept while the window is open: nothing of it is saved in the design.

use std::sync::Arc;

use cad_values::Vec3;
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::doc::construct::{self, GeoRef};
use solidcraft_engine::doc::{Document, naming};
use solidcraft_engine::geom::Vec3Geom as _;
use solidcraft_engine::{Sel, Session};
use solidcraft_ui_intent::form::{GeometryPick, PickOutcome};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::selection::{AXIS_PICKS, CONSTRUCTION_POINTS, ORIGIN, SelInput, VERTICES};
use crate::tool_form::{Accessory, Field, render_region};
use crate::ui_kit::{self, BackingTooltipExt as _};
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
    /// `source` is the body's own name in the design `named_in`.
    Body { geometry: GeoRef, source: String, named_in: Arc<Document>, path: Vec<u64>, body: String },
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
            Sel::Vertex { point, .. } => construct::measured_vertex_pick(definition, own(*point)?),
            _ => return None,
        };
        Some(Pick::Body { geometry, source, named_in: s.doc.clone(), path, body })
    }

    /// The commands' `about` for the design as it is now; `None` once the placement or the
    /// feature picked is gone.
    fn about(&mut self, s: &Session) -> Option<Value> {
        match self {
            Pick::Named { about, feature, .. } => feature.is_none_or(|id| s.doc.feature(id).is_some()).then(|| about.clone()),
            Pick::Body { geometry, source, named_in, path, body } => {
                // The body renamed since, or that undone: it is the same body.
                if let Some(name) = named_in.body_renames_to(&s.doc).remove(source.as_str()) {
                    *source = name;
                }
                *named_in = s.doc.clone();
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
                // The name can have been another placement's. A body of the design itself is in none.
                if !path.is_empty() {
                    picked["path"] = json!(path);
                }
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

/// Escape in the view: whether it ended the picking.
pub(crate) fn escape(app: &mut SolveApp) -> bool {
    let was = picking(app);
    stop_picking(app);
    was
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
    about.refused = Some(if reason.contains("picked is no longer there") { tr!("ui.properties.about_gone").to_string() } else { reason.to_string() });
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
    ui_kit::row(ui, &label, |ui| ui_kit::dropdown(ui, "sc_props_inertia_about", &mut chosen, &[&options[0], &options[1]]))
        .backing_on_hover_text(&tip);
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
            let mut picker =
                Dialog::new(Kind::InertiaAbout, vec![SelInput::new("ui.properties.about", accept, false).tip("ui.properties.about_tip")]);
            picker.awaiting_pick = true;
            app.dialog = Some(picker);
        }
    }
}

/// A frame of the picking, whose dialog `d` was taken out of the app: it ends with a pick, with
/// Escape, or with the window. The window is drawn later in the frame and closes on Escape too,
/// so the key that ends the picking goes no further.
pub(crate) fn picking_frame(app: &mut SolveApp, ctx: &egui::Context, d: Dialog, escape: bool) {
    if escape {
        app.esc_handled = true;
        ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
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
        (tr!(app, "ui.properties.about_axis").to_string(), format!("{} g·{unit}²", crate::design_properties::number_text(app, moment * k * k))),
        (tr!(app, "ui.properties.radius_of_gyration").to_string(), format!("{} {unit}", crate::design_properties::number_text(app, radius * k))),
    ]))
}

/// Where the view marks what the shown values are about.
#[derive(Clone, Copy, Debug)]
enum Mark {
    Point(egui::Pos2),
    Line([egui::Pos2; 2]),
}

/// The line the shown values are about, across the model and as far as the view reaches, or the
/// point; `None` for the centre of mass and for a pick that gives no value.
fn mark(app: &SolveApp, proj: &Proj) -> Option<Mark> {
    app.menu.props_about.pick.as_ref()?;
    let (_, reply) = app.menu.props.as_ref()?;
    let about = &reply["total"]["inertia_about"];
    let read = crate::design_properties::point;
    if let Some(at) = read(&about["point"]) {
        return proj.to_screen(at).map(Mark::Point);
    }
    let (origin, direction) = read(&about["axis"]["origin"]).zip(read(&about["axis"]["direction"]))?;
    let (a, b) = crate::viewport::axis_span(app, &crate::viewport::view_bounds(app), origin, direction);
    let (from, to) = crate::viewport::line_in_view(&proj.vp, a, b - a)?;
    let (from, to) = (from.max(0.0), to.min(1.0));
    if from >= to {
        return None;
    }
    Some(Mark::Line([proj.to_screen(a.lerp(b, from))?, proj.to_screen(a.lerp(b, to))?]))
}

/// Draws [`mark`] in the selection's colour, over the model.
pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let t = solidcraft_theme::Tokens::view();
    match mark(app, proj) {
        Some(Mark::Point(at)) => {
            painter.circle(at, 5.0, t.sel_edge, Stroke::new(1.6, t.panel));
        }
        Some(Mark::Line(ends)) => {
            painter.line_segment(ends, Stroke::new(2.4, t.sel_edge));
        }
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use solidcraft_engine::Sel;

    use super::{Asked, Mark};
    use crate::scenario::Harness;

    /// #10998's block: 40 × 20 × 10 mm, a corner at the origin, 10.32 g; its component and
    /// placement, with the Properties window open on it.
    fn block() -> (Harness, u64, u64) {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "long", "expression": "40 mm"})).unwrap();
        let made = h.app.run("component.create", json!({"name": "Block", "grounded": false})).unwrap();
        h.app.run("solid.box", json!({"length": "long", "width": 20, "height": 10, "body_name": "Block"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        let (component, occurrence) = (made["component"].as_u64().unwrap(), made["occurrence"].as_u64().unwrap());
        open(&mut h, component);
        (h, component, occurrence)
    }

    fn open(h: &mut Harness, component: u64) {
        crate::design_properties::open_object(&mut h.app, "component.properties", &json!({"component": component}), String::new());
        h.frames(2);
    }

    /// The edge of `body` through `at`, as the view picks it.
    fn edge(h: &Harness, body: &str, at: [f64; 3]) -> Sel {
        let at = cad_values::Vec3::from(at);
        let world = h.app.session.world_state().unwrap();
        let (index, _) = world.body(body).unwrap().body.nearest_edge(at, 0.01).unwrap().unwrap();
        Sel::Edge { body: body.into(), index, point: at }
    }

    /// Pick `sel` through the row's field.
    fn pick(h: &mut Harness, sel: Sel) {
        super::act(&mut h.app, Asked::Pick);
        let mut picker = h.app.dialog.take().unwrap();
        picker.pick(&h.app.session, sel);
        h.app.dialog = Some(picker);
        h.frames(3);
        assert!(h.app.dialog.is_none(), "one pick ends the picking");
    }

    fn about(h: &Harness) -> Value {
        h.app.menu.props.as_ref().unwrap().1["total"]["inertia_about"].clone()
    }

    fn near(value: &Value, want: f64) {
        assert!((value.as_f64().unwrap() - want).abs() < 1e-6 * want, "{value} != {want}");
    }

    /// Whether the window shows the centre of mass's values.
    fn shows_centre(h: &Harness) -> bool {
        h.widget("Principal moments").is_some()
    }

    fn shows_value(h: &Harness, value: f64, unit: &str) -> bool {
        h.widget(&format!("{} {unit}", crate::design_properties::number_text(&h.app, value))).is_some()
    }

    /// #10998: from the dropdown to a click on the bottom edge in the view: its moment (1720 g·mm²)
    /// and radius of gyration in place of the centre of mass's values, the edge's line marked in
    /// the view, and nothing changed in the design. The ✕ and Escape go back.
    #[test]
    fn an_edge_clicked_in_the_view_gives_its_moment_and_radius_of_gyration() {
        let (mut h, ..) = block();
        assert!(shows_centre(&h) && h.widget("About").is_some());
        let undo = h.app.session.undo.len();
        let choose = |h: &mut Harness| {
            let at = h.widget_near("Center of mass", "About").unwrap();
            h.step(&json!({"click": at})).unwrap();
            h.step(&json!({"widget": "Edge, axis or point"})).unwrap();
            h.frames(2);
        };
        choose(&mut h);
        assert!(super::picking(&h.app) && h.widget("click an edge, a round face, an axis or a point").is_some());
        assert!(shows_centre(&h), "until something is picked");
        h.step(&json!({"key": "Escape"})).unwrap();
        assert!(!super::picking(&h.app), "Escape ends the picking");
        assert!(h.app.menu.props.is_some() && shows_centre(&h), "and not the window");

        // The window opened over the block: with the view moved, the edge is free beside it.
        let (right, ..) = h.app.cam.basis();
        h.app.cam.target = cad_values::Vec3::new(20.0, 0.0, 0.0) - right * (h.app.cam.half_height() * 0.8);
        h.frames(2);
        let [x, y] = h.at(&json!({"world": [20, 0, 0]})).unwrap();
        let (at, window) = (egui::pos2(x as f32, y as f32), crate::scenario::rect_of("dialog:window").unwrap());
        let view = h.ctx.layer_id_at(at).is_none_or(|layer| layer.order == egui::Order::Background);
        assert!(view && !window.contains(at), "{at:?} is free of {window:?}");

        choose(&mut h);
        assert!(super::picking(&h.app));
        h.step(&json!({"click": {"world": [20, 0, 0]}})).unwrap();
        h.frames(3);
        let d = h.app.dialog.as_ref().map(|d| (d.awaiting_pick, d.pick_refused, d.inputs[0].items.clone()));
        assert!(d.is_none(), "the click is the pick: {d:?}, {:?}, {:?}", h.app.session.selection, h.app.status);
        near(&about(&h)["moment_g_mm2"], 1720.0);
        for label in ["Picked: Edge of Block", "About this axis", "Radius of gyration"] {
            assert!(h.widget(label).is_some(), "{label}");
        }
        assert!(shows_value(&h, 1720.0, "g·mm²") && shows_value(&h, (500.0f64 / 3.0).sqrt(), "mm"));
        assert!(!shows_centre(&h) && h.widget("Ixx, Ixy, Ixz").is_none());
        assert!(h.app.session.selection.is_empty() && h.app.session.undo.len() == undo);

        let rect = h.app.viewport.rect.unwrap();
        let proj = crate::viewport::projection(&h.app, rect);
        let Some(Mark::Line([p, q])) = super::mark(&h.app, &proj) else { panic!("the edge's line is marked") };
        for end in [0.0, 40.0] {
            let at = proj.to_screen(cad_values::Vec3::new(end, 0.0, 0.0)).unwrap();
            let off = (p.distance(at) + at.distance(q) - p.distance(q)).abs();
            assert!(off < 0.1, "x = {end} lies on the marked line: {off}");
        }

        h.step(&json!({"click": {"handle": "dialog:clear:"}})).unwrap();
        h.frames(2);
        assert!(shows_centre(&h) && about(&h).is_null() && super::mark(&h.app, &proj).is_none());
    }

    /// #10998: a construction axis along the diagonal of the bottom face: 894.4 g·mm².
    #[test]
    fn a_construction_axis_and_an_origin_axis_give_their_moments() {
        let (mut h, ..) = block();
        let made = json!({"a": {"point": [0, 0, 0]}, "b": {"point": [40, 20, 0]}, "name": "Diagonal"});
        let feature = h.app.run("construct.axis.two_points", made).unwrap()["feature"].as_u64();
        pick(&mut h, Sel::Axis { name: "Diagonal".into(), feature });
        near(&about(&h)["moment_g_mm2"], 894.4);
        assert!(h.widget("Picked: Diagonal").is_some());
        assert!(shows_value(&h, 894.4, "g·mm²") && shows_value(&h, (894.4f64 / 10.32).sqrt(), "mm"));
        pick(&mut h, Sel::Axis { name: "Z".into(), feature: None });
        near(&about(&h)["moment_g_mm2"], 1720.0 + 10.32 * 500.0);
        assert!(h.widget("Picked: Z axis").is_some());
    }

    /// #10998: a vertex gives the tensor about that point, with its own note and Copy matrix.
    #[test]
    fn a_vertex_gives_the_tensor_about_it() {
        let (mut h, ..) = block();
        pick(&mut h, Sel::Vertex { body: "Block".into(), point: cad_values::Vec3::new(40.0, 20.0, 10.0) });
        near(&about(&h)["inertia_g_mm2"][0][0], 1720.0);
        for label in ["Picked: Vertex of Block", "About the picked point, in world axes (g·mm²)", "Ixx, Ixy, Ixz", "Copy matrix"] {
            assert!(h.widget(label).is_some(), "{label}");
        }
        assert!(!shows_centre(&h));
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        assert!(matches!(super::mark(&h.app, &proj), Some(Mark::Point(_))));
    }

    /// #10998: a corner of a thin bar is that corner, however near the next three are: 0.3225 g about
    /// it, m (0.5² + 0.5²) / 3 about X. It stays the bar's end corner when the bar gets longer.
    #[test]
    fn a_corner_of_a_thin_part_is_kept_by_its_own_edges() {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "long", "expression": "1000 mm"})).unwrap();
        h.app.run("solid.box", json!({"length": "long", "width": 0.5, "height": 0.5, "body_name": "Bar"})).unwrap();
        open(&mut h, 0);
        pick(&mut h, Sel::Vertex { body: "Bar".into(), point: cad_values::Vec3::new(1000.0, 0.5, 0.0) });
        for (long, mass) in [(1000.0, 0.3225), (1200.0, 0.387)] {
            if long > 1000.0 {
                h.app.run("parameters.change", json!({"name": "long", "expression": format!("{long} mm")})).unwrap();
                h.frames(3);
            }
            assert!(h.app.menu.props_about.refused.is_none(), "{long}: {:?}", h.app.menu.props_about.refused);
            near(&about(&h)["point"][0], long);
            near(&about(&h)["inertia_g_mm2"][0][0], mass * 0.5 / 3.0);
        }
    }

    /// #10998: an edge picked on the second of two placements stays that placement's edge as
    /// either is moved, and as the part changes size.
    #[test]
    fn a_pick_follows_the_placement_it_was_made_on() {
        let (mut h, component, first) = block();
        let second = h.app.run("occurrence.copy", json!({"component": component, "translate": [100, 0, 0]})).unwrap()["occurrence"].clone();
        let copy = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|name| name != "Block").unwrap();
        crate::design_properties::open_object(&mut h.app, "occurrence.properties", &json!({"occurrence": first}), String::new());
        h.frames(2);
        // Along Y at x = 100: 80 mm from the first one's centre, then 180 mm.
        let sel = edge(&h, &copy, [100.0, 10.0, 0.0]);
        pick(&mut h, sel);
        assert!(h.widget(&format!("Picked: Edge of {copy}")).is_some(), "{copy}");
        near(&about(&h)["moment_g_mm2"], 1462.0 + 10.32 * (80.0 * 80.0 + 25.0));
        h.app.run("occurrence.move", json!({"occurrence": second, "translate": [100, 0, 0]})).unwrap();
        h.frames(3);
        near(&about(&h)["moment_g_mm2"], 1462.0 + 10.32 * (180.0 * 180.0 + 25.0));

        // The far edge along Y, once the block is 60 mm long: at x = 260 of a part of 15.48 g.
        let sel = edge(&h, &copy, [240.0, 10.0, 0.0]);
        pick(&mut h, sel);
        h.app.run("parameters.change", json!({"name": "long", "expression": "60 mm"})).unwrap();
        h.frames(3);
        near(&about(&h)["axis"]["origin"][0], 260.0);
        near(&about(&h)["moment_g_mm2"], 15.48 * ((60.0 * 60.0 + 100.0) / 12.0 + 230.0 * 230.0 + 25.0));

        // Without the second placement there is no such edge, whatever the first one has.
        h.app.run("selection.delete", json!({"occurrences": [second]})).unwrap();
        h.frames(3);
        assert!(h.widget("The picked geometry is no longer there: pick it again").is_some() && about(&h).is_null());
        assert!(!shows_centre(&h) && h.widget("About this axis").is_none());
    }

    /// #10998: with the first placement deleted the second one's bodies get the part's own names. A pick made
    /// on the second one is still its own then, and follows a change of the part's size. A copy made after the
    /// second one was deleted too, which gets its number, is not taken for it.
    #[test]
    fn a_pick_stays_on_its_placement_when_the_names_pass_on() {
        let (mut h, component, first) = block();
        let copy = |h: &mut Harness, x: f64| {
            h.app.run("occurrence.copy", json!({"component": component, "translate": [x, 0, 0]})).unwrap()["occurrence"].clone()
        };
        let second = copy(&mut h, 100.0);
        let body = h.app.session.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).find(|name| name != "Block").unwrap();
        crate::design_properties::open_object(&mut h.app, "component.properties", &json!({"component": 0}), String::new());
        h.frames(2);
        let end = [edge(&h, &body, [140.0, 10.0, 0.0]), Sel::Vertex { body, point: cad_values::Vec3::new(140.0, 0.0, 0.0) }];
        for sel in end {
            pick(&mut h, sel);
            let at = |h: &Harness| if about(h)["point"].is_array() { about(h)["point"][0].clone() } else { about(h)["axis"]["origin"][0].clone() };
            near(&at(&h), 140.0);
            h.app.run("selection.delete", json!({"occurrences": [first]})).unwrap();
            h.app.run("parameters.change", json!({"name": "long", "expression": "60 mm"})).unwrap();
            h.frames(3);
            assert!(h.app.menu.props_about.refused.is_none(), "{:?}", h.app.menu.props_about.refused);
            near(&at(&h), 160.0);
            for _ in 0..2 {
                h.app.run("edit.undo", json!({})).unwrap();
            }
            h.frames(3);
        }

        h.app.run("selection.delete", json!({"occurrences": [second]})).unwrap();
        copy(&mut h, 300.0);
        h.frames(3);
        assert!(h.widget("The picked geometry is no longer there: pick it again").is_some() && about(&h).is_null());
    }

    /// #10998: the pick stays when its body is renamed, and when that is undone.
    #[test]
    fn a_pick_stays_on_its_body_when_the_body_is_renamed() {
        let (mut h, ..) = block();
        let sel = edge(&h, "Block", [20.0, 0.0, 0.0]);
        pick(&mut h, sel);
        for (command, params, name) in [("body.rename", json!({"body": "Block", "name": "Lid"}), "Lid"), ("edit.undo", json!({}), "Block")] {
            h.app.run(command, params).unwrap();
            h.frames(3);
            assert!(h.widget(&format!("Picked: Edge of {name}")).is_some(), "{command}: {:?}", h.app.menu.props_about.refused);
            near(&about(&h)["moment_g_mm2"], 1720.0);
        }
    }

    /// #10998: a pick that is gone after an edit, or that has no axis, says so in the row, which
    /// then shows no value, not even the centre of mass's. Undo brings the edge back.
    #[test]
    fn a_pick_without_a_line_gives_the_reason_and_no_value() {
        let (mut h, component, _) = block();
        let sel = edge(&h, "Block", [20.0, 0.0, 0.0]);
        pick(&mut h, sel);
        h.app.run("component.activate", json!({"component": component})).unwrap();
        h.app.run("solid.fillet", json!({"edges": [[20, 0, 0]], "radius": 2})).unwrap();
        h.frames(3);
        let none = |h: &Harness| {
            assert!(!shows_centre(h) && h.widget("About this axis").is_none() && h.widget("Ixx, Ixy, Ixz").is_none());
            assert!(about(h).is_null(), "{}", about(h));
        };
        none(&h);
        assert!(h.widget("Picked: Edge of Block").is_some(), "the row keeps saying what was picked");
        assert!(h.widget("The picked geometry is no longer there: pick it again").is_some());
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        near(&about(&h)["moment_g_mm2"], 1720.0);

        for (command, params) in [
            ("sketch.create", json!({"plane": "XY", "name": "Oval"})),
            ("sketch.ellipse", json!({"center": [100, 0], "major": [110, 0], "minor_radius": 5})),
            ("sketch.finish", json!({})),
            ("solid.extrude", json!({"sketch": "Oval", "distance": 10, "body_name": "Oval", "operation": "new_body"})),
        ] {
            h.app.run(command, params).unwrap();
        }
        let sel = edge(&h, "Oval", [100.0, 5.0, 10.0]);
        pick(&mut h, sel);
        none(&h);
        assert!(h.app.menu.props_about.refused.as_ref().is_some_and(|reason| !reason.is_empty() && h.widget(reason).is_some()));
    }

    /// #10998: a flat face has no axis, so the field does not take it; a round one is its axis.
    #[test]
    fn the_field_takes_a_round_face_and_not_a_flat_one() {
        let mut h = Harness::new();
        h.app.run("solid.cylinder", json!({"radius": 8, "height": 10, "body_name": "Pin"})).unwrap();
        open(&mut h, 0);
        super::act(&mut h.app, Asked::Pick);
        let picker = h.app.dialog.take().unwrap();
        let faces: Vec<Sel> = (0..3)
            .filter_map(|index| {
                let hit = crate::viewport::Hit::Face { body: "Pin".into(), index, point: cad_values::Vec3::new(8.0, 0.0, 5.0) };
                picker.candidate(&h.app.session, &hit)
            })
            .collect();
        let [face] = faces.as_slice() else { panic!("the wall alone: {faces:?}") };
        pick(&mut h, face.clone());
        near(&about(&h)["radius_of_gyration_mm"], 32.0f64.sqrt());
        assert!(h.widget("Picked: Round face of Pin").is_some());
    }

    /// #10998: a body whose inertia is unknown leaves the value about the pick unknown too, and
    /// is named, as for the centre of mass.
    #[test]
    fn a_body_of_unknown_inertia_is_named_and_leaves_no_value() {
        let (mut h, ..) = block();
        pick(&mut h, Sel::Axis { name: "X".into(), feature: None });
        let (_, reply) = h.app.menu.props.as_mut().unwrap();
        reply["total"]["inertia_g_mm2"] = Value::Null;
        reply["total"]["inertia_omitted_bodies"] = json!(["Shell"]);
        reply["total"]["inertia_about"]["moment_g_mm2"] = Value::Null;
        reply["total"]["inertia_about"]["radius_of_gyration_mm"] = Value::Null;
        h.frames(2);
        assert!(h.widget("Bodies whose mesh does not close: Shell").is_some() && h.widget("Picked: X axis").is_some());
        assert!(h.widget("About this axis").is_none() && !shows_centre(&h));
    }

    /// #10998: the window starts with the centre of mass each time it is opened, keeps the pick
    /// while it stays open and follows the selection, and picks nothing while a tool is open.
    #[test]
    fn the_window_starts_with_the_centre_of_mass_each_time() {
        let (mut h, component, first) = block();
        let second = h.app.run("occurrence.copy", json!({"component": component, "translate": [100, 0, 0]})).unwrap()["occurrence"].clone();
        pick(&mut h, Sel::Axis { name: "Z".into(), feature: None });
        h.app.session.selection = vec![Sel::Occurrence { path: vec![second.as_u64().unwrap()] }];
        h.frames(3);
        near(&about(&h)["moment_g_mm2"], 1720.0 + 10.32 * (120.0 * 120.0 + 100.0));
        open(&mut h, component);
        assert!(shows_centre(&h) && about(&h).is_null());

        // Closing the window ends the picking with it.
        super::act(&mut h.app, Asked::Pick);
        h.frames(2);
        crate::design_properties::close_object(&mut h.app);
        assert!(h.app.dialog.is_none());
        h.app.start("solid.fillet");
        crate::design_properties::open_object(&mut h.app, "occurrence.properties", &json!({"occurrence": first}), String::new());
        super::act(&mut h.app, Asked::Pick);
        assert!(!super::picking(&h.app) && h.app.status.as_ref().is_some_and(|(text, ..)| text == "Finish or cancel what is open first"));
    }
}
