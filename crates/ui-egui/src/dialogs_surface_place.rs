//! Place Surface on Part (`render.surface.place`, #45633): where the pattern of a saved surface
//! starts, what it runs along, how far it is turned, how large one repeat is and whether it is
//! mirrored, picked on the model in the Render workspace.
//!
//! Nothing is saved until OK: the form's values are worked out by the engine's own preview
//! ([`solidcraft_engine::preview_surface_place`]), which the live picture, the outline of one
//! repeat and the handles all show. The handles are the shared ones: the marker and ring of
//! `place_gizmo` move and turn it, the size arrows pull its two repeats.

use std::hash::{Hash, Hasher};

use cad_values::Vec3;
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::render_surface::{FrameSpace, RenderBodyTarget, SavedSurface, SurfaceFrame, SurfaceSource};
use solidcraft_engine::schema::render_bindings::SurfacePlaced;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::form::registration::{Input, Mode, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome, Quantity};
use solidcraft_ui_intent::{NodeId, form::Field};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::selection::{AXES, EDGES, FACES, SelInput, VERTICES};
use crate::viewport::{Hit, Proj};

pub(crate) const COMMAND: &str = "render.surface.place";
/// The two repeats' fields, which the size arrows write too.
pub(crate) const REPEAT_U: &str = "repeat_u";
pub(crate) const REPEAT_V: &str = "repeat_v";
/// The inputs, in the order of the window.
const ORIGIN_INPUT: usize = 0;
const ALONG_INPUT: usize = 1;
const PLANE_INPUT: usize = 2;

type Solved = Result<(SurfacePlaced, SavedSurface), String>;

/// What the window has open.
#[derive(Clone, Debug)]
pub struct SurfacePlaceForm {
    setup: String,
    target: RenderBodyTarget,
    /// The body and the surface, for the line that says what OK changes.
    body: String,
    surface: String,
    pub(crate) repeat: [String; 2],
    /// How far U is turned from Align U with, or from where it runs now.
    pub(crate) turn: String,
    mirrored: bool,
    stays: bool,
    /// Keep the two repeats in proportion; `held` is what they were last (mm).
    locked: bool,
    held: [f64; 2],
    /// V's repeat for each mm of U's, as it was when Keep proportions was ticked.
    share: f64,
    cached: Option<(u64, Solved)>,
}

impl SurfacePlaceForm {
    /// Where the pattern would go, as worked out last.
    pub(crate) fn solved(&self) -> Option<&(SurfacePlaced, SavedSurface)> {
        self.cached.as_ref()?.1.as_ref().ok()
    }

    /// Why the values give no placement.
    fn refused(&self) -> Option<&str> {
        self.cached.as_ref()?.1.as_ref().err().map(String::as_str)
    }

    #[cfg(test)]
    pub(crate) fn refusal(&self) -> Option<&str> {
        self.refused()
    }
}

/// The form of `d`, when it is this window.
pub(crate) fn form(d: &Dialog) -> Option<&SurfacePlaceForm> {
    match &d.kind {
        Kind::SurfacePlace(form) => Some(form),
        _ => None,
    }
}

/// Whether this window is open: the Render workspace then also offers edges and corners to pick.
pub(crate) fn open(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| form(d).is_some())
}

fn bindings(app: &SolveApp) -> impl Iterator<Item = &SavedSurface> {
    app.session.doc.render.setups.get(&app.render_workspace.view.name).into_iter().flat_map(|setup| setup.surfaces.iter())
}

/// Whether the open shot has a surface saved on `target`, so it can be placed.
pub(crate) fn saved(app: &SolveApp, target: &RenderBodyTarget) -> bool {
    bindings(app).any(|b| &b.target == target)
}

/// Opens the window for the surface saved on `target` in the open shot, or else the one of the
/// selected body, or the shot's only one. An axis or a plane selected before is used.
pub(crate) fn start(app: &SolveApp, target: Option<&RenderBodyTarget>) -> Result<Dialog, String> {
    let picked = app.session.selection.iter().find_map(|sel| match sel {
        Sel::Body { name } | Sel::Face { body: name, .. } => solidcraft_engine::render_body_target(&app.session, name),
        _ => None,
    });
    let found = match target.cloned().or(picked) {
        Some(target) => bindings(app).find(|b| b.target == target),
        None => {
            let mut all = bindings(app);
            all.next().filter(|_| all.next().is_none())
        }
    };
    let binding = found.ok_or_else(|| tr!(app, "render.surface_place.none").to_string())?;
    let setup = app.render_workspace.view.name.clone();
    let asked = json!({"name": setup, "target": binding.target});
    let (placed, surface) = solidcraft_engine::preview_surface_place(&app.session, &asked).map_err(|e| e.to_string())?;
    let doc = &app.session.doc;
    let form = SurfacePlaceForm {
        setup,
        target: binding.target.clone(),
        body: solidcraft_engine::render_target_body(&app.session, &binding.target).unwrap_or_else(|| binding.target.definition.clone()),
        surface: match &binding.source {
            SurfaceSource::Builtin(source) => source.id.to_string(),
            SurfaceSource::Embedded(_) => tr!(app, "render.surface_import.embedded").to_string(),
        },
        repeat: placed.frame.repeat_mm.map(|mm| crate::length_input::shown(doc, mm)),
        turn: String::new(),
        mirrored: placed.frame.mirrored,
        stays: surface.local_frame.space == FrameSpace::Design,
        locked: false,
        held: placed.frame.repeat_mm,
        share: 1.0,
        cached: None,
    };
    let inputs = vec![
        SelInput::new("render.surface_place.origin", VERTICES | EDGES | FACES, false).tip("render.surface_place.origin_tip"),
        SelInput { accept: EDGES | AXES | VERTICES, multi: true, ..SelInput::direction("render.surface_place.along") }
            .tip("render.surface_place.along_tip"),
        SelInput::plane("render.surface_place.plane").tip("render.surface_place.plane_tip"),
    ];
    let mut d = Dialog::new(Kind::SurfacePlace(Box::new(form)), inputs);
    d.active = ORIGIN_INPUT;
    // The Render workspace has no Browser to pick an axis or a plane from: one selected before
    // goes into its field.
    for sel in app.session.selection.iter() {
        let field = match sel {
            Sel::Axis { .. } => ALONG_INPUT,
            Sel::Plane { .. } => PLANE_INPUT,
            _ => continue,
        };
        if let Some(input) = d.inputs.get_mut(field) {
            input.items = vec![sel.clone()];
        }
    }
    Ok(d)
}

fn point(p: &Vec3) -> Value {
    json!([p.x, p.y, p.z])
}

/// What the window asks of `render.surface.place`. What is left as it was is left out, so the
/// saved numbers stay.
fn params(app: &SolveApp, d: &Dialog, form: &SurfacePlaceForm) -> Result<Value, String> {
    let doc = &app.session.doc;
    let items = |i: usize| d.inputs.get(i).map_or(&[][..], |input| input.items.as_slice());
    let mut p = json!({"name": form.setup, "target": form.target, "mirrored": form.mirrored, "space": if form.stays { "design" } else { "part" }});
    if let Some(sel) = items(ORIGIN_INPUT).first() {
        p["origin"] = match sel {
            Sel::Vertex { point: at, .. } => json!({"vertex": point(at)}),
            Sel::Edge { point: at, .. } => json!({"edge": point(at)}),
            Sel::Face { point: at, .. } => json!({"face": point(at)}),
            _ => return Err(tr!("render.surface_place.origin_tip").to_string()),
        };
    }
    match items(ALONG_INPUT) {
        [] => {}
        [Sel::Edge { point: at, .. }] => p["direction"] = json!({"edge": point(at)}),
        [Sel::Axis { name, feature }] => p["direction"] = json!(Sel::pick_key(name, *feature)),
        [Sel::Vertex { point: from, .. }, Sel::Vertex { point: to, .. }] => p["direction"] = json!({"from": point(from), "to": point(to)}),
        _ => return Err(tr!("render.surface_place.second_point").to_string()),
    }
    match items(PLANE_INPUT).first() {
        None => {}
        Some(Sel::Face { point: at, .. }) => p["plane"] = json!({"face": point(at)}),
        Some(Sel::Plane { name, feature }) => p["plane"] = json!(Sel::pick_key(name, *feature)),
        Some(_) => return Err(tr!("render.surface_place.plane_tip").to_string()),
    }
    let turn = crate::length_input::eval_or_zero(doc, &form.turn, ValueKind::Angle).map_err(|e| e.to_string())?;
    if turn != 0.0 {
        p["turn_rad"] = json!(turn);
    }
    let start = started(app, form);
    let asked = repeats(app, form)?;
    // A field shows a millionth of a unit; one that was not touched asks for nothing.
    if start.is_none_or(|start| form.repeat != start.map(|mm| crate::length_input::shown(doc, mm))) {
        p["repeat_mm"] = json!(asked);
    }
    Ok(p)
}

/// The two repeats as the fields say them (mm).
fn repeats(app: &SolveApp, form: &SurfacePlaceForm) -> Result<[f64; 2], String> {
    let read = |text: &str| crate::length_input::eval(&app.session.doc, text, ValueKind::Length).map_err(|e| e.to_string());
    Ok([read(&form.repeat[0])?, read(&form.repeat[1])?])
}

/// The repeats of the surface as it is saved.
fn started(app: &SolveApp, form: &SurfacePlaceForm) -> Option<[f64; 2]> {
    bindings(app).find(|b| b.target == form.target).map(|b| b.local_frame.texture().repeat())
}

pub(crate) fn command(app: &SolveApp, d: &Dialog, form: &SurfacePlaceForm) -> Result<(&'static str, Value), String> {
    Ok((COMMAND, params(app, d, form)?))
}

/// Where the window's values would put the pattern.
fn solve(app: &SolveApp, d: &Dialog, form: &SurfacePlaceForm) -> Solved {
    let asked = params(app, d, form)?;
    solidcraft_engine::preview_surface_place(&app.session, &asked).map_err(|e| e.to_string())
}

/// Keeps what the window shows up with its values: a pick of the wrong number of points, the
/// repeats held in proportion, and the placement worked out once for them.
pub(crate) fn sync(app: &SolveApp, d: &mut Dialog) {
    if let Some(along) = d.inputs.get_mut(ALONG_INPUT) {
        // An edge or an axis is a direction by itself; of corners the last two count.
        let keep = if matches!(along.items.last(), Some(Sel::Vertex { .. })) {
            along.items.iter().rev().take(2).take_while(|sel| matches!(sel, Sel::Vertex { .. })).count()
        } else {
            1
        };
        let extra = along.items.len().saturating_sub(keep);
        along.items.drain(..extra);
    }
    let Kind::SurfacePlace(form) = &mut d.kind else { return };
    if let Ok(now) = repeats(app, form) {
        if !form.locked {
            form.share = now[1] / now[0];
        } else if now != form.held {
            let (other, mm) = if now[0] != form.held[0] { (1, now[0] * form.share) } else { (0, now[1] / form.share) };
            if mm.is_finite() && mm > 0.0 {
                form.repeat[other] = crate::length_input::shown(&app.session.doc, mm);
            }
        }
        // (read back, as the field has it: what it rounds is no change of its own)
        form.held = repeats(app, form).unwrap_or(now);
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    app.session.revision.hash(&mut h);
    (&form.repeat, &form.turn, form.mirrored, form.stays).hash(&mut h);
    for input in &d.inputs {
        format!("{:?}", input.items).hash(&mut h);
    }
    let key = h.finish();
    if form.cached.as_ref().is_some_and(|(had, _)| *had == key) {
        return;
    }
    let snapshot = form.clone();
    let solved = solve(app, d, &snapshot);
    if let Kind::SurfacePlace(form) = &mut d.kind {
        form.cached = Some((key, solved));
    }
}

pub(crate) fn fields(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog) {
    {
        let Kind::SurfacePlace(form) = &mut d.kind else { return };
        let scope = tr!("render.surface_place.scope", surface = &form.surface, body = &form.body, shot = &form.setup);
        host.show([Field::hint("surface_place_scope", &scope)]);
        host.show(rows(form));
    }
    sync(app, d);
    if let Kind::SurfacePlace(form) = &d.kind
        && let Some(why) = form.refused()
    {
        host.show([Field::warning("surface_place_error", why)]);
    }
}

fn rows(form: &mut SurfacePlaceForm) -> Vec<Field<'_>> {
    let [repeat_u, repeat_v] = &mut form.repeat;
    vec![
        Field::positive("surface_place_repeat_u", "render.surface_place.repeat_u", repeat_u, "").with_quantity(Quantity::Length),
        Field::positive("surface_place_repeat_v", "render.surface_place.repeat_v", repeat_v, "").with_quantity(Quantity::Length),
        Field::toggle("surface_place_locked", "render.surface_place.locked", &mut form.locked).with_help("render.surface_place.locked_tip"),
        Field::expr("surface_place_turn", "render.surface_place.turn", &mut form.turn, "0 deg")
            .with_quantity(Quantity::Angle)
            .with_help("render.surface_place.turn_tip"),
        Field::toggle("surface_place_mirrored", "render.surface_place.mirrored", &mut form.mirrored).with_help("render.surface_place.mirrored_tip"),
        Field::toggle("surface_place_stays", "render.surface_place.stays", &mut form.stays).with_help("render.surface_place.stays_tip"),
    ]
}

/// The text of the repeat `key`, for a pull or the value box to write.
pub(crate) fn repeat_mut<'a>(kind: &'a mut Kind, key: &str) -> Option<&'a mut String> {
    let Kind::SurfacePlace(form) = kind else { return None };
    match key {
        REPEAT_U => form.repeat.get_mut(0),
        REPEAT_V => form.repeat.get_mut(1),
        _ => None,
    }
}

/// The two repeats' fields, each with its text.
pub(crate) fn repeat_texts(form: &SurfacePlaceForm) -> [(&'static str, &str); 2] {
    [(REPEAT_U, form.repeat[0].as_str()), (REPEAT_V, form.repeat[1].as_str())]
}

/// Whether the pick `hit` gives the active input nothing: a straight edge has no centre to start
/// the pattern at, and a curved one no direction. What lies behind it is then offered.
pub(crate) fn skips(s: &Session, d: &Dialog, hit: &Hit) -> bool {
    let (Some(_), Hit::Edge { body, index, .. }) = (form(d), hit) else { return false };
    let Ok(world) = s.world_state() else { return false };
    let Some(body) = world.body(body) else { return false };
    match d.active {
        ORIGIN_INPUT => solidcraft_engine::kernel::datum::edge_circle(&body.body, *index).is_err(),
        ALONG_INPUT => solidcraft_engine::kernel::datum::edge_line(&body.body, *index).is_err(),
        _ => false,
    }
}

/// The marker's drag: the origin goes where a click on the Origin input would put it. Of what lies
/// under the pointer, the first that gives a place counts.
pub(crate) fn move_origin(app: &SolveApp, d: &mut Dialog, hits: &[Hit]) -> bool {
    let active = std::mem::replace(&mut d.active, ORIGIN_INPUT);
    let found = hits.iter().filter(|hit| !skips(&app.session, d, hit)).find_map(|hit| d.candidate_on(&app.session, hit, None));
    d.active = active;
    let (Some(sel), Some(input)) = (found, d.inputs.get_mut(ORIGIN_INPUT)) else { return false };
    input.items = vec![sel];
    d.error = None;
    sync(app, d);
    true
}

/// How far beside the middle of its side a side's letter stands (pixels, each way).
const LABEL_OFF: f32 = 9.0;

/// One repeat of the pattern as it would be saved, outlined on the part with its U and V.
pub(crate) fn overlay(painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let Some((placed, _)) = form(d).and_then(SurfacePlaceForm::solved) else { return };
    let t = Tokens::get();
    let frame = design_frame(placed);
    let corners = frame.texture().corners().map(|p| proj.to_screen(p));
    for i in 0..4 {
        if let (Some(a), Some(b)) = (corners[i], corners[(i + 1) % 4]) {
            painter.line_segment([a, b], Stroke::new(3.5, t.panel));
            painter.line_segment([a, b], Stroke::new(1.5, t.accent));
        }
    }
    for (label, side, colour) in [("U", corners[1], t.axis_x), ("V", corners[3], t.axis_y)] {
        let (Some(from), Some(to)) = (corners[0], side) else { continue };
        painter.line_segment([from, to], Stroke::new(2.5, colour));
        let at = from.lerp(to, 0.5) + egui::vec2(LABEL_OFF, LABEL_OFF);
        painter.text(at, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(t.font_label), colour);
    }
}

fn design_frame(placed: &SurfacePlaced) -> SurfaceFrame {
    let f = &placed.frame;
    SurfaceFrame { origin: f.origin, u: f.u, v: f.v, mirrored: f.mirrored, space: FrameSpace::Design }
}

/// Where the pattern would start, its U and V (one repeat each) and the side it is laid on.
pub(crate) fn shown(d: &Dialog) -> Option<(Vec3, Vec3, Vec3, Vec3)> {
    let (placed, _) = form(d)?.solved()?;
    let frame = design_frame(placed).texture();
    Some((frame.origin, frame.u, frame.v, frame.normal()?))
}

/// The sides the two repeats move.
pub(crate) fn repeat_walls(d: &Dialog) -> Option<[cad_geom::size_walls::SizeWall; 2]> {
    design_frame(&form(d)?.solved()?.0).texture().repeat_walls()
}

/// How far the form turns the pattern (radians); `None` for a turn that can't be read.
pub(crate) fn turned(app: &SolveApp, d: &Dialog) -> Option<f64> {
    crate::length_input::eval_or_zero(&app.session.doc, &form(d)?.turn, ValueKind::Angle).ok()
}

/// Keep proportions ticked and `text` typed as the repeat along U.
#[cfg(test)]
pub(crate) fn type_repeat(d: &mut Dialog, text: &str) {
    if let Kind::SurfacePlace(form) = &mut d.kind {
        form.locked = true;
        form.repeat[0] = text.into();
    }
}

/// What the window takes from the user, for the registry test of the commands that open a tool.
pub(crate) fn definition() -> Result<(NodeId, Vec<Mode>), String> {
    const PANEL: &str = "surface_place";
    let id = |path: &str| NodeId::new(path).map_err(|e| format!("{path}: {e}"));
    let at = |field: &str| id(&format!("{PANEL}/{field}"));
    let mut form = SurfacePlaceForm {
        setup: String::new(),
        target: RenderBodyTarget { definition: String::new(), feature: 0, component: 0, occurrence_path: Vec::new() },
        body: String::new(),
        surface: String::new(),
        repeat: Default::default(),
        turn: String::new(),
        mirrored: false,
        stays: false,
        locked: false,
        held: [1.0; 2],
        share: 1.0,
        cached: None,
    };
    let fields = rows(&mut form);
    let picks = ["origin", "along", "plane"];
    let mut visit = Visit::new(id(PANEL)?).batch(&fields)?;
    for name in picks {
        let pick = GeometryPick {
            label: name,
            prompt: "",
            help: "",
            active: false,
            filled: false,
            available: true,
            clearable: true,
            expanded: None,
            chain: None,
            listed: None,
            colour: None,
        };
        visit = visit.resolved_pick(at(name)?, &Field::accessory(name, Accessory::GeometryPick(&pick, &mut PickOutcome::default())))?;
    }
    const REVIEWER: &str = "app review, #45633";
    let typed = |parameter: Option<&'static str>, field: &str, reason: &'static str| -> Result<Input<'static>, String> {
        Ok(Input { parameter, route: Route::PanelOnly { field: at(field)?, reason, reviewer: REVIEWER } })
    };
    let group = |field: &str, parameters: &'static [&'static str]| -> Result<Input<'static>, String> {
        Ok(Input { parameter: None, route: Route::PickGroup { field: at(field)?, role: id(field)?, parameters } })
    };
    let inputs = vec![
        Input { parameter: Some("name"), route: Route::System { reason: "the shot open in the Render workspace" } },
        Input { parameter: Some("preview"), route: Route::System { reason: "the window previews without the command" } },
        Input { parameter: Some("target.definition"), route: Route::System { reason: "the body whose surface was opened" } },
        Input { parameter: Some("target.feature"), route: Route::System { reason: "the body whose surface was opened" } },
        Input { parameter: Some("target.component"), route: Route::System { reason: "the body whose surface was opened" } },
        Input { parameter: Some("target.occurrence_path[]"), route: Route::System { reason: "the body whose surface was opened" } },
        group("origin", &["origin[]", "origin.vertex[]", "origin.edge[]", "origin.face[]"])?,
        group("along", &["direction", "direction.edge[]", "direction.vector[]", "direction.from[]", "direction.to[]"])?,
        group("plane", &["plane", "plane.face[]"])?,
        typed(Some("repeat_mm[]"), "surface_place_repeat_u", "an arrow at the end of U pulls it too")?,
        typed(None, "surface_place_repeat_v", "an arrow at the end of V pulls it too")?,
        typed(Some("turn_rad"), "surface_place_turn", "the ring about the origin turns it too")?,
        Input { parameter: None, route: Route::Panel(at("surface_place_locked")?) },
        Input { parameter: Some("mirrored"), route: Route::Panel(at("surface_place_mirrored")?) },
        Input { parameter: Some("space"), route: Route::Panel(at("surface_place_stays")?) },
    ];
    Ok((id(PANEL)?, vec![visit.finish(id("place")?, &inputs, None)?]))
}
