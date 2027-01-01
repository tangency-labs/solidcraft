//! Turn an angular end in its own plane. The third handle changes both angles by
//! the same amount, so the part of a turn between the ends stays the same.
use super::pattern_handles::Field;
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::ui_kit::BackingTooltipExt as _;
use crate::viewport::Proj;
use cad_geom::dimension::screen_distance;
use cad_geom::helix::{HelixAsk, HelixEnd, HelixPlacement, angle_axes, coil_angle_axes, place_helix};
use cad_values::Vec3;
use egui::{Id, Rect, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::{Kind as ValueKind, definition};
use solidcraft_engine::doc::{Mat, apply_point, apply_vector, mat_inverse};
use std::f64::consts::PI;

const START: &str = "helix_start";
const END: &str = "helix_end";
const BOTH: &str = "helix_both";
const COIL: &str = "coil_start";
const PULL: &str = "turn_parameters";

fn text<'a>(d: &'a Dialog, key: &str) -> Option<&'a str> {
    match (&d.kind, key) {
        (Kind::Surface(Surf::Helix(o)), START) if o.start == 0 => Some(&o.start_angle),
        (Kind::Surface(Surf::Helix(o)), END) if o.end == 0 => Some(&o.end_angle),
        (Kind::Primitive { cmd: "solid.coil", .. }, COIL) if !crate::place_gizmo::primitive::coil_with_profile(d) => {
            Some(d.extra.get("start_angle").and_then(Value::as_str).unwrap_or("0 deg"))
        }
        _ => None,
    }
}

fn put(d: &mut Dialog, key: &str, value: String) {
    match (&mut d.kind, key) {
        (Kind::Surface(Surf::Helix(o)), START) => o.start_angle = value,
        (Kind::Surface(Surf::Helix(o)), END) => o.end_angle = value,
        (Kind::Primitive { cmd: "solid.coil", .. }, COIL) => {
            d.extra.insert("start_angle".into(), Value::String(value));
        }
        _ => {}
    }
}

fn field(app: &SolveApp, d: &Dialog, key: &str) -> Option<Field> {
    let doc = &app.session.doc;
    let pulled = d.extra.get(PULL).and_then(|v| v.get(key)).and_then(Value::as_str);
    let field = Field::of(doc, text(d, key)?, ValueKind::Angle, pulled)?;
    if let Field::Parameter { name, .. } = &field {
        let parameter = doc.param(name)?;
        if parameter.model || doc.is_driven_param(name) || !solidcraft_engine::doc::expr::is_literal(&parameter.expr) {
            return None;
        }
        // A shared driver must not also resize the spring as we turn it.
        let uses = |value: &str| {
            let mut queue = solidcraft_engine::doc::expr::references(value);
            let mut seen = std::collections::BTreeSet::new();
            while let Some(reference) = queue.pop() {
                if reference == *name {
                    return true;
                }
                if let Some(p) = doc.param(&reference)
                    && seen.insert(reference)
                {
                    queue.extend(solidcraft_engine::doc::expr::references(&p.expr));
                }
            }
            false
        };
        let uses_point = |point: &Value| match point {
            Value::Array(values) => values.iter().filter_map(Value::as_str).any(uses),
            Value::Object(values) => values.values().filter_map(Value::as_str).any(uses),
            _ => false,
        };
        let drives_size = match &d.kind {
            Kind::Surface(Surf::Helix(o)) => (o.input != 1 && uses(&o.turns)) || (o.input != 0 && uses(&o.pitch)),
            Kind::Primitive { fields, .. } => {
                fields.iter().any(|(_, v)| uses(v))
                    || d.extra.get("coil_height").and_then(Value::as_str).is_some_and(uses)
                    || d.extra.get("base").is_some_and(uses_point)
                    || d.extra
                        .get("axis")
                        .is_some_and(|axis| uses_point(axis) || ["origin", "dir"].iter().filter_map(|k| axis.get(*k)).any(uses_point))
            }
            _ => false,
        };
        if drives_size {
            return None;
        }
    }
    Some(field)
}

fn write(d: &mut Dialog, key: &str, field: &Field, angle: f64) {
    let number = format!("{angle} deg");
    let value = match field {
        Field::Number => number,
        Field::Parameter { name, bare } => {
            let Some(pulls) = d.extra.entry(PULL.to_owned()).or_insert_with(|| json!({})).as_object_mut() else { return };
            pulls.insert(key.to_owned(), json!(name));
            let value = if *bare { angle.to_string() } else { number };
            format!("{name} = {value}")
        }
    };
    put(d, key, value);
}

// A pull is a draft until OK. Coils store the expression. Sketch links store
// degrees, so pass the value there, just as when the name was typed.
fn pending<'a>(d: &'a Dialog, key: &str) -> Option<(&'a str, &'a str)> {
    let (name, value) = definition(text(d, key)?)?;
    (d.extra.get(PULL)?.get(key)?.as_str()? == name).then_some((name, value))
}

pub(crate) fn settle(d: &mut Dialog) {
    if d.extra.contains_key(PULL) {
        for key in [START, END, COIL] {
            if let Some((name, _)) = pending(d, key) {
                let name = name.to_owned();
                put(d, key, name);
            }
        }
        d.extra.remove(PULL);
    }
}

pub(crate) fn changes(d: &Dialog) -> bool {
    d.extra.contains_key(PULL) && [START, END, COIL].iter().any(|&key| pending(d, key).is_some())
}

type Turn = (Dialog, Vec<(String, Value)>);

pub(crate) fn split(app: &SolveApp, d: &Dialog) -> Result<Option<Turn>, String> {
    if !d.extra.contains_key(PULL) {
        return Ok(None);
    }
    let mut own = d.clone();
    own.extra.remove(PULL);
    let mut changes: Vec<(String, String)> = Vec::new();
    for key in [START, END, COIL] {
        if let Some((name, value)) = pending(d, key)
            && let Some(param) = app.session.doc.param(name).filter(|p| !p.model)
        {
            put(&mut own, key, if key == COIL { name } else { value }.to_owned());
            let expression = crate::dim_view::window::in_unit(value, &param.unit);
            if !changes.iter().any(|(n, _)| n == name) {
                changes.push((name.to_owned(), expression));
            }
        }
    }
    // Sketch links store degrees. Resolve the other end against the pulled
    // values, including indirect references, without editing the live document.
    if !changes.is_empty()
        && let Kind::Surface(Surf::Helix(o)) = &mut own.kind
    {
        crate::dialogs_helix::stage_angles(app, o, &changes)?;
    }
    let commands = changes.into_iter().map(|(name, expression)| ("parameters.change".into(), json!({"name":name,"expression":expression}))).collect();
    Ok(Some((own, commands)))
}

#[derive(Clone, Copy)]
struct Ring {
    centre: Vec3,
    x: Vec3,
    y: Vec3,
    radius: f64,
    degrees: f64,
}

impl Ring {
    fn at(self, angle: f64) -> Vec3 {
        cad_geom::torus_view::circle_point(self.centre, self.x, self.y, self.radius, angle)
    }
}

// A turn doesn't change which generator bounds the face. Keep its exact extent
// across frames and during the pull, solving just the angular conditions again.
#[derive(Clone)]
struct Face {
    key: (u64, u64, u64, Mat, Value),
    ask: HelixAsk,
    last: Option<(HelixPlacement, [f64; 2])>,
}

fn helix(app: &SolveApp, ctx: &egui::Context, d: &Dialog) -> Option<(Ring, Ring)> {
    let draft = split(app, d).ok()?.map(|(own, _)| own);
    let d = draft.as_ref().unwrap_or(d);
    let Kind::Surface(Surf::Helix(o)) = &d.kind else { return None };
    let (_, mut params) = crate::dialogs_helix::command(app, o, &d.inputs).ok()?;
    let mut angle = |key: &str| {
        let a = params.get(key)?.get("angle")?.as_f64()?;
        params[key]["angle"] = json!(0);
        Some(a)
    };
    let (start, end) = (angle("start"), angle("end"));
    let s = &app.session;
    let frame = s.helix_frame()?;
    let key = (s.uid, s.revision, d.opened, frame, params);
    let slot = Id::unique("helix_turn_face");
    let mut face = match ctx.data(|m| m.get_temp::<Face>(slot)).filter(|face| face.key == key) {
        Some(face) => face,
        None => Face { ask: s.helix_turns(&key.4)?, key, last: None },
    };
    let mut ask = face.ask;
    if let Some(a) = start {
        ask.start = HelixEnd::Angle(a);
    }
    if let Some(a) = end {
        ask.end = HelixEnd::Angle(a);
    }
    // Follow the pointer during an invalid pull. On release put the grips back
    // where the helix last fitted, without changing the fields, preview or OK.
    let angles = [start.unwrap_or_default(), end.unwrap_or_default()];
    let (placed, [start, end]) = match place_helix(&ask) {
        Ok(placement) => {
            face.last = Some((placement, angles));
            (placement, angles)
        }
        Err(_) => {
            let (placement, last) = face.last?;
            let held = ctx.input(|i| i.pointer.is_decidedly_dragging())
                && [START, END, BOTH].iter().any(|&name| crate::motion::primary_dragging(ctx, Id::unique(("sc_rotator", name))));
            (placement, if held { angles } else { last })
        }
    };
    ctx.data_mut(|m| m.insert_temp(slot, face));
    let [x, y] = angle_axes(ask.surface.axis)?.map(Vec3::from);
    let centre_at = |height| apply_point(&placed.matrix, Vec3::new(0.0, 0.0, height));
    let ring = |centre, radius, degrees| Ring {
        centre: apply_point(&frame, centre),
        x: apply_vector(&frame, x),
        y: apply_vector(&frame, y),
        radius,
        degrees,
    };
    Some((ring(centre_at(0.0), placed.radius_start, start), ring(centre_at(placed.height), placed.radius_end, end)))
}

fn coil(app: &SolveApp, d: &Dialog) -> Option<Ring> {
    let (centre, axis, frame, radius) = crate::place_gizmo::primitive::sizes::coil_start(app, d)?;
    let [x, y] = coil_angle_axes(apply_vector(&mat_inverse(&frame)?, axis))?;
    let raw = text(d, COIL)?;
    let raw = pending(d, COIL).map_or(raw, |(_, v)| v);
    let degrees = crate::length_input::eval(&app.session.doc, raw, ValueKind::Angle).ok()?.to_degrees();
    degrees.is_finite().then(|| Ring { centre, x: apply_vector(&frame, x), y: apply_vector(&frame, y), radius, degrees })
}

struct View<'a> {
    ui: &'a mut egui::Ui,
    painter: &'a egui::Painter,
    proj: &'a Proj,
    taken: Vec<Rect>,
}

impl View<'_> {
    fn turn(&mut self, d: &mut Dialog, key: &str, mut ring: Ring, tip: &str) -> Option<f64> {
        let boundary = (ring.degrees % 360.0).to_radians();
        let actual = self.proj.to_screen(ring.at(boundary))?;
        let centre = self.proj.to_screen(ring.centre)?;
        let screen = |p: egui::Pos2| [f64::from(p.x), f64::from(p.y)];
        let radial = screen_distance(screen(actual), screen(centre)) as f32;
        let id = Id::unique(("sc_rotator", key));
        let ctx = self.ui.ctx().clone();
        let held = crate::motion::primary_dragging(&ctx, id);
        // Coincident ends are common looking down a shaft. Move only the grip
        // along its ray, leaving a leader to the true end. Try inwards too at a window edge.
        let mut at = actual;
        let spacing = 24.0 * super::arrow_scale(&ctx).max(1.0);
        if !radial.is_finite() {
            return None;
        }
        if radial > 0.1 {
            let size = ring.radius;
            let minimum = if key == COIL { spacing } else { 0.0 };
            let steps = ((self.proj.rect.width() + self.proj.rect.height()) / spacing).ceil() as usize;
            let mut found = false;
            for step in 0..=steps {
                let shift = spacing * step as f32;
                let distance = radial.max(minimum);
                let free = [distance + shift, distance - shift].into_iter().find_map(|r| {
                    if r <= 0.0 || r < minimum || (r < radial && r < spacing) {
                        return None;
                    }
                    let trial = Ring { radius: size * f64::from(r) / f64::from(radial), ..ring };
                    let pos = self.proj.to_screen(trial.at(boundary))?;
                    (self.proj.rect.shrink(10.0).contains(pos) && !self.taken.iter().any(|rect| rect.expand(10.0).contains(pos)))
                        .then_some((trial, pos))
                });
                if let Some((trial, pos)) = free {
                    (ring, at, found) = (trial, pos, true);
                    break;
                }
            }
            // On its true end it would lie under a panel or on another grip: the field is left.
            if !found && !held {
                return None;
            }
        }
        if !at.is_finite() || (!held && !self.proj.rect.contains(at)) {
            return None;
        }
        let grip = Rect::from_center_size(at, egui::vec2(20.0, 20.0));
        self.taken.push(grip);
        if ctx.pointer_hover_pos().is_some_and(|p| grip.contains(p)) {
            d.handle_grip = Some(grip);
        }
        let ink = super::size_arrows::first_inks();
        let line = Stroke::new(1.5, ink[0]);
        if screen_distance(screen(at), screen(actual)) > 1.0 {
            self.painter.line_segment([actual, at], line);
        }
        let arc = (-8..=8).filter_map(|i| self.proj.to_screen(ring.at(boundary + f64::from(i) * PI / 72.0))).collect();
        self.painter.add(egui::Shape::line(arc, line));
        let mut value = String::new();
        super::rotation_handle(
            self.ui,
            self.painter,
            self.proj,
            ring.centre,
            ring.x,
            ring.y,
            cad_geom::constraint::frame_normal(ring.x.into(), ring.y.into()).into(),
            ring.radius,
            boundary,
            1.0,
            0.0,
            (boundary - PI, boundary + PI),
            key,
            crate::dialogs_move::Increments::Automatic,
            &mut value,
            ink,
        )?;
        if let Some(response) = ctx.read_response(id) {
            response.backing_on_hover_text(tip);
        }
        if !crate::motion::primary_dragging(&ctx, id) || !ctx.input(|i| i.pointer.is_decidedly_dragging()) {
            return None;
        }
        crate::tool_modifiers::set_manipulator_dragging(true);
        if d.drag_undo.rests() {
            return None;
        }
        let pointed = value.strip_suffix(" deg")?.parse::<f64>().ok()?;
        let degrees = pointed + (ring.degrees / 360.0).trunc() * 360.0;
        if !degrees.is_finite() || degrees.abs() >= 1e9 {
            return None;
        }
        d.drag_undo.pulls();
        Some(degrees)
    }
}

pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, covered: &[Rect]) {
    let mut view = View { ui, painter, proj, taken: covered.to_vec() };
    view.taken.extend(crate::shell::covered_rects(app));
    if matches!(d.kind, Kind::Primitive { cmd: "solid.coil", .. }) {
        if let Some(field) = field(app, d, COIL)
            && let Some(ring) = coil(app, d)
            && let Some(degrees) = view.turn(d, COIL, ring, tr!("ui.helix_start_angle"))
        {
            write(d, COIL, &field, degrees);
        }
        return;
    }
    let Some((start, end)) = helix(app, view.ui.ctx(), d) else { return };
    let a = field(app, d, START);
    let b = field(app, d, END);
    let shared = matches!(
        (&a, &b),
        (Some(Field::Parameter { name: x, .. }), Some(Field::Parameter { name: y, .. })) if x == y
    );
    if !shared {
        for (key, ring, field, tip) in [(START, start, &a, tr!("ui.helix_start_angle")), (END, end, &b, tr!("ui.helix_end_angle"))] {
            if let Some(field) = field
                && let Some(degrees) = view.turn(d, key, ring, tip)
            {
                write(d, key, field, degrees);
            }
        }
    }
    if let (Some(a), Some(b)) = (&a, &b) {
        let both = Ring {
            centre: cad_geom::vector::mean_point([start.centre.into(), end.centre.into()]).into(),
            radius: (start.radius + end.radius) * 0.5,
            ..start
        };
        if let Some(degrees) = view.turn(d, BOTH, both, tr!("ui.helix_turn_both")) {
            let other = end.degrees + (degrees - start.degrees);
            if other.abs() < 1e9 {
                write(d, START, a, degrees);
                write(d, END, b, other);
            }
        }
    }
}
