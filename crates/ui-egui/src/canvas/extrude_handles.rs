//! Extrude's handles beside its distance arrows (#41270), for a new extrude and in Edit Feature:
//! an arrow from the profile plane (or the From Object) to where the body starts, an arrow across
//! a thin wall, and the taper rings, one a side with Two Sides. A handle and its field are one
//! value: a pull writes the field, and typing moves the handle.
//!
//! The value pulled last shows in the canvas value box, beside its handle ([`Boxed`]); the
//! distance arrow takes the box back.
//!
//! A field that holds a parameter's name has its handle too, which changes the parameter: the
//! field reads `name = value`, and OK and the preview set the parameter first
//! ([`parameter_changes`]). A formula is never replaced by a pull: its field has no handle. One
//! Side's taper is left as it was before the others came: its ring writes over any text.
//!
//! Esc takes back the pull of a handle this file added and leaves the window open
//! (`dialog_drag_undo::cancel_pull`).

use std::sync::{Arc, Weak};

use cad_values::{Plane, Region2, Vec3};
use egui::{Id, Pos2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::{Kind as ValueKind, definition, is_literal};
use solidcraft_engine::doc::{Document, ModelState};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::ThinWallGuide;
use solidcraft_theme::Tokens;

use super::{ArrowLine, ArrowLook};
use crate::SolveApp;
use crate::dialogs::{Dialog, FROM_OBJECT, Kind, TO_OBJECT2, extrude_taper_shown, object_on, two_sided};
use crate::viewport::Proj;

/// How far beside the distance arrow the taper rings and the start's arrow stand (logical points).
const BESIDE: f64 = 40.0;
/// An arrow shorter than this on screen (logical points) points at the viewer, or nearly.
const SHORTEST: f32 = 10.0;
/// How far apart along the wall's curve two arrows stand, and an arrow from the distance arrow
/// (logical points).
const APART: f64 = 40.0;
/// Where the distance arrow starts nearer than this to a wall arrow (logical points), the wall
/// arrow makes room.
const NEAR: f32 = 30.0;

/// A value of the Extrude window that one of these handles pulls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Start,
    Wall,
    Wall2,
    Taper,
    Taper2,
}

const FIELDS: [Field; 5] = [Field::Start, Field::Wall, Field::Wall2, Field::Taper, Field::Taper2];

impl Field {
    pub(super) fn text(self, kind: &Kind) -> Option<&String> {
        let Kind::Extrude { start, wall, wall2, taper, taper2, .. } = kind else { return None };
        Some(match self {
            Field::Start => start,
            Field::Wall => wall,
            Field::Wall2 => wall2,
            Field::Taper => taper,
            Field::Taper2 => taper2,
        })
    }

    /// Put `text` in the field, as typed there.
    pub(super) fn set(self, kind: &mut Kind, text: String) {
        let Kind::Extrude { start, wall, wall2, taper, taper2, taper_present, .. } = kind else { return };
        *match self {
            Field::Start => start,
            Field::Wall => wall,
            Field::Wall2 => wall2,
            Field::Taper => {
                *taper_present = true;
                taper
            }
            Field::Taper2 => taper2,
        } = text;
    }

    /// The field's label in the window, for the value box.
    pub(super) fn label(self) -> &'static str {
        match self {
            Field::Start => "ui.offset",
            Field::Wall => "Wall Thickness",
            Field::Wall2 => "Thickness Outside",
            Field::Taper => "Taper Angle",
            Field::Taper2 => "ui.taper_angle_2",
        }
    }

    fn unit(self) -> ValueKind {
        if matches!(self, Field::Taper | Field::Taper2) { ValueKind::Angle } else { ValueKind::Length }
    }

    fn id(self) -> Id {
        Id::unique(match self {
            Field::Start => "sc_extrude_start",
            Field::Wall => "sc_extrude_wall",
            Field::Wall2 => "sc_extrude_wall2",
            Field::Taper => "sc_taper",
            Field::Taper2 => "sc_taper2",
        })
    }

    /// The name the handle is published under for scenarios and the control channel.
    fn handle(self) -> &'static str {
        match self {
            Field::Start => "start_offset",
            Field::Wall => "wall",
            Field::Wall2 => "wall2",
            Field::Taper => "taper",
            Field::Taper2 => "taper2",
        }
    }

    /// Whether the window offers the field, and the build takes the value.
    fn offered(self, d: &Dialog) -> bool {
        let Kind::Extrude { direction, thin, wall_side, offset_start, symmetric_offset, all2, .. } = &d.kind else { return false };
        // A second side Through All or To Object takes no taper, nor does the first beside it.
        let second_to_distance = !*all2 && !object_on(&d.inputs, TO_OBJECT2);
        let tapers = extrude_taper_shown(*direction, *thin, *offset_start && *symmetric_offset);
        match self {
            Field::Start => *offset_start || object_on(&d.inputs, FROM_OBJECT),
            Field::Wall => *thin,
            Field::Wall2 => *thin && *wall_side == 3,
            Field::Taper => tapers && (!two_sided(*direction) || second_to_distance),
            Field::Taper2 => tapers && two_sided(*direction) && second_to_distance,
        }
    }
}

/// The name an arrow of these is published under, by its id.
pub(super) fn handle_of(id: Id) -> Option<&'static str> {
    FIELDS.into_iter().find(|field| field.id() == id).map(Field::handle)
}

/// The field the view's value box shows in place of Distance: the one whose handle was grabbed
/// last (#31135), and where its handle's end is, for the box to stand beside. One Side's taper
/// has none: its box stays at the distance arrow.
#[derive(Clone, Copy, Debug)]
pub(super) struct Boxed {
    pub field: Field,
    pub tip: Option<Pos2>,
}

fn boxed_id(opened: u64) -> Id {
    Id::unique("sc_extrude_field_in_box").with(opened)
}

pub(super) fn boxed(ctx: &egui::Context, d: &Dialog) -> Option<Boxed> {
    ctx.data(|m| m.get_temp::<Boxed>(boxed_id(d.opened))).filter(|b| b.field.offered(d))
}

/// The distance arrow was grabbed or moved: the box goes back to Distance.
pub(super) fn unbox(ctx: &egui::Context, opened: u64) {
    ctx.data_mut(|m| m.remove::<Boxed>(boxed_id(opened)));
}

/// How a pull writes its field.
enum Writes {
    /// The value alone, in place of the number there.
    Number,
    /// `name = value`: the parameter the field names, or defines.
    Parameter {
        name: String,
        /// The parameter has no unit, so its value is written without one.
        bare: bool,
    },
}

impl Writes {
    /// How a pull writes the field that reads `text`; `None` for one it must leave alone, a formula
    /// or the name of a parameter that is itself worked out from others. `pulled`: the parameters
    /// these handles pulled before.
    fn of(doc: &Document, pulled: &[String], text: &str, unit: ValueKind) -> Option<Writes> {
        let text = text.trim();
        if text.is_empty() || is_literal(text) {
            return Some(Writes::Number);
        }
        let (name, value) = match definition(text) {
            Some((name, value)) => (name, Some(value)),
            None => (text.strip_prefix('#').unwrap_or(text), None),
        };
        let param = doc.param(name);
        let own = match (param, value) {
            // A parameter this field makes, or one a handle pulled before.
            (None, Some(value)) => value,
            (Some(_), Some(value)) if pulled.iter().any(|p| p == name) => value,
            (Some(param), None) if !param.model => param.expr.trim(),
            _ => return None,
        };
        if !is_literal(own) {
            return None;
        }
        let bare = param.is_some_and(|param| param.kind() == ValueKind::Unitless);
        // A number without a unit has to mean the same in the field as in the parameter.
        let same = |a: &str, b: &str| {
            let read = |text| crate::length_input::eval(doc, text, unit).ok();
            read(a).zip(read(b)).is_some_and(|(a, b)| (a - b).abs() <= 1e-9 * a.abs().max(1.0))
        };
        let fits = match param {
            Some(param) if bare => same(name, param.expr.trim()),
            Some(param) => param.kind() == unit,
            None => true,
        };
        fits.then(|| Writes::Parameter { name: name.to_owned(), bare })
    }

    /// Write `value`, a number with its unit, in `field`.
    fn write(&self, doc: &Document, kind: &mut Kind, field: Field, value: String) {
        let Writes::Parameter { name, bare } = self else { return field.set(kind, value) };
        // One field gives the parameter its value; another that did so names it from now on.
        for other in FIELDS.into_iter().filter(|other| *other != field) {
            if other.text(kind).is_some_and(|text| definition(text).is_some_and(|(given, _)| given == name)) {
                other.set(kind, name.clone());
            }
        }
        let number = value.trim_end_matches(|c: char| !c.is_ascii_digit());
        field.set(kind, format!("{name} = {}", if *bare { number } else { &value }));
        if let Kind::Extrude { smart, .. } = kind
            && doc.param(name).is_some()
            && !smart.pulled.contains(name)
        {
            smart.pulled.push(name.clone());
        }
    }
}

/// The parameters these handles pulled in this window.
fn pulled(kind: &Kind) -> &[String] {
    if let Kind::Extrude { smart, .. } = kind { &smart.pulled } else { &[] }
}

/// The parameter a handle pulled and the value `field` gives it, while the field still reads so.
fn pulled_value(app: &SolveApp, kind: &Kind, field: Field) -> Option<(String, String)> {
    let (name, value) = definition(field.text(kind)?)?;
    let known = app.session.doc.param(name).is_some_and(|param| !param.model);
    (known && !value.is_empty() && pulled(kind).iter().any(|p| p == name)).then(|| (name.to_owned(), value.to_owned()))
}

/// Pulls that set parameters, as commands: the dialog with the parameters' names in its fields, and
/// the commands that give the parameters their values, to run first. `None` when none was pulled.
pub(crate) fn parameter_changes(app: &SolveApp, d: &Dialog) -> Option<(Dialog, Vec<(String, Value)>)> {
    if pulled(&d.kind).is_empty() {
        return None;
    }
    let mut named = d.clone();
    let mut changes = Vec::new();
    for field in FIELDS {
        let Some((name, value)) = pulled_value(app, &d.kind, field) else { continue };
        // A field the window hides again gives its parameter nothing.
        if field.offered(d)
            && let Some(param) = app.session.doc.param(&name)
        {
            let expression = crate::dim_view::window::in_unit(&value, &param.unit);
            changes.push(("parameters.change".to_owned(), json!({"name": name, "expression": expression})));
        }
        field.set(&mut named.kind, name);
    }
    if let Kind::Extrude { smart, taper_present, .. } = &mut named.kind {
        smart.pulled.clear();
        if let Kind::Extrude { taper_present: was, .. } = &d.kind {
            *taper_present = *was;
        }
    }
    Some((named, changes))
}

/// The value of `field` in mm or radians; an empty one is 0. A parameter pulled in another field
/// has the value it was pulled to.
fn value(doc: &Document, kind: &Kind, field: Field) -> Option<f64> {
    let text = field.text(kind)?.trim();
    if text.is_empty() {
        return Some(0.0);
    }
    let name = text.strip_prefix('#').unwrap_or(text);
    let given = pulled(kind)
        .iter()
        .any(|p| p == name)
        .then(|| FIELDS.into_iter().find_map(|other| definition(other.text(kind)?).filter(|(given, _)| *given == name).map(|(_, value)| value)))
        .flatten();
    crate::length_input::eval(doc, given.unwrap_or(text), field.unit()).ok().filter(|v| v.is_finite())
}

/// Where the extrude stands in this frame.
pub(super) struct Stand {
    /// Where it starts, in the middle of its profiles: in the model and on the screen.
    pub base: Vec3,
    pub bs: Pos2,
    /// The profile plane's normal.
    pub n: Vec3,
    /// From the start to the first side's end (with Symmetric, each side's), and to the second's.
    pub first: Option<Vec3>,
    pub second: Option<Vec3>,
    pub grid_ctx: solidcraft_engine::view::GridDrawContext,
}

/// Where the thin wall runs: its sketch's plane, and the piece its arrows stand on.
#[derive(Clone, Debug)]
struct Wall {
    plane: Plane,
    guide: ThinWallGuide,
}

struct KeptWall {
    model: Weak<ModelState>,
    picks: Vec<Sel>,
    wall: Option<Wall>,
}

thread_local! {
    /// The wall last worked out. Finding where its inside closes is a grid search, too slow for
    /// every frame of a pull; the thickness does not change it.
    static WALL: std::cell::RefCell<Option<KeptWall>> = const { std::cell::RefCell::new(None) };
}

fn wall(app: &SolveApp, d: &Dialog) -> Option<Wall> {
    let st = crate::open_meshing::session_world(&app.session);
    let picks = &d.inputs.first()?.items;
    let known = WALL.with(|kept| {
        let kept = kept.borrow();
        let kept = kept.as_ref()?;
        (kept.picks == *picks && kept.model.upgrade().is_some_and(|m| Arc::ptr_eq(&m, &st))).then(|| kept.wall.clone())
    });
    known.unwrap_or_else(|| {
        let wall = find_wall(&st, picks);
        WALL.with(|kept| *kept.borrow_mut() = Some(KeptWall { model: Arc::downgrade(&st), picks: picks.clone(), wall: wall.clone() }));
        wall
    })
}

/// The wall along `picks`, as the window sends them: areas of one sketch by their outline, other
/// picks by their curves.
fn find_wall(st: &ModelState, picks: &[Sel]) -> Option<Wall> {
    let ss = match picks.first()? {
        Sel::Profile { sketch, .. } | Sel::SketchCurve { sketch: Some(sketch), .. } => st.sketch(*sketch)?,
        Sel::SketchCurve { id, sketch: None } => st.sketches.iter().rev().find(|ss| ss.sketch.curve_index(id).is_some())?,
        _ => return None,
    };
    let area = |pick: &Sel| match pick {
        Sel::Profile { sketch, index } if *sketch == ss.feature => ss.profiles.get(*index),
        _ => None,
    };
    let curves = if let Some(areas) = picks.iter().map(|pick| area(pick).map(|p| p.region.clone())).collect::<Option<Vec<Region2>>>() {
        solidcraft_engine::sketch::merge_regions(&areas).iter().flat_map(|r| r.loops().map(|l| l.segs.clone())).collect::<Vec<_>>()
    } else {
        let mut ids: Vec<String> = Vec::new();
        for pick in picks {
            let more = match pick {
                Sel::SketchCurve { id, .. } => vec![id.clone()],
                pick => area(pick)?.curve_ids(),
            };
            ids.extend(more);
        }
        let mut seen = std::collections::BTreeSet::new();
        ids.retain(|id| seen.insert(id.clone()));
        ids.iter()
            .map(|id| ss.sketch.curve_index(id).map(|ci| ss.sketch.exact_segs(ci).unwrap_or_else(|| ss.sketch.segs(ci))))
            .collect::<Option<Vec<_>>>()?
    };
    Some(Wall { plane: ss.plane, guide: solidcraft_engine::sketch::thin_wall_guide(&curves)? })
}

/// The most a pull may make a wall that fills an area at `closes`: just short of it, as a
/// taper's pull stops (`taper_limits`), on a hundredth of a millimetre where there is room for one.
fn most_inside(closes: f64) -> f64 {
    let most = 0.99 * closes;
    let round = (most * 100.0).floor() / 100.0;
    if round > 0.0 { round } else { most }
}

/// What the handles need of the frame they are drawn in.
struct Frame<'a> {
    app: &'a SolveApp,
    painter: &'a egui::Painter,
    proj: &'a Proj,
    stand: &'a Stand,
    half_height: f64,
}

impl Frame<'_> {
    /// `points` logical points, in the model at the view's middle.
    fn length(&self, points: f64) -> f64 {
        points * 2.0 * self.half_height / f64::from(self.proj.rect.height().max(1.0))
    }

    /// The way to the right on screen, square to the extrude.
    fn right(&self) -> Option<Vec3> {
        let arr = |v: Vec3| [v.x, v.y, v.z];
        let [x, y, z] = cad_geom::dimension::outward([0.0; 3], arr(self.app.cam.basis().0), arr(self.stand.n))?;
        Some(Vec3::new(x, y, z))
    }
}

/// An arrow of these: from `foot` the way `n`, to `share` of the field's value.
struct Pull {
    field: Field,
    foot: Vec3,
    n: Vec3,
    share: f64,
    signed: bool,
    /// The most a pull may reach along the arrow.
    max: Option<f64>,
    ink: [egui::Color32; 2],
}

/// Draw the handles of the fields the window offers, and take their pulls. Whether one is held.
pub(super) fn show(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    stand: &Stand,
    handles: &mut Vec<egui::Rect>,
) -> bool {
    let f = Frame { app, painter, proj, stand, half_height: app.cam.half_height() };
    let mut shown: Vec<(Field, Option<Pos2>, bool)> = Vec::new();
    let mut pulls = Vec::new();
    if Field::Start.offered(d)
        && let Some(right) = f.right()
        && let Some(offset) = value(&app.session.doc, &d.kind, Field::Start)
    {
        // The body starts `offset` past the profile plane or the From Object: the arrow runs from there.
        let foot = stand.base - stand.n * offset + right * f.length(BESIDE);
        pulls.push(Pull { field: Field::Start, foot, n: stand.n, share: 1.0, signed: true, max: None, ink: super::second_inks() });
    }
    pulls.extend(wall_pulls(&f, d));
    for pull in pulls {
        if let Some((tip, held)) = arrow(&f, ui, d, &pull, handles) {
            shown.push((pull.field, Some(tip), held));
        }
    }
    let one_side = matches!(d.kind, Kind::Extrude { direction: 0 | 1, .. });
    for (field, span) in [(Field::Taper, stand.first), (Field::Taper2, stand.second)] {
        if let Some(span) = span.filter(|_| field.offered(d))
            && let Some((tip, held)) = ring(&f, ui, d, field, span, one_side, handles)
        {
            shown.push((field, tip.filter(|_| !one_side), held));
        }
    }
    let held = shown.iter().find(|(_, _, held)| *held).copied();
    let kept = || boxed(ui.ctx(), d).and_then(|b| shown.iter().find(|(field, _, _)| *field == b.field)).copied();
    if let Some((field, tip, _)) = held.or_else(kept) {
        ui.ctx().data_mut(|m| m.insert_temp(boxed_id(d.opened), Boxed { field, tip }));
    }
    held.is_some()
}

/// The arrows across the wall, where the body starts, by the middle of its longest curve.
fn wall_pulls(f: &Frame<'_>, d: &Dialog) -> Vec<Pull> {
    let Kind::Extrude { wall_side, .. } = &d.kind else { return Vec::new() };
    let Some(Wall { plane, guide }) = Some(d).filter(|d| Field::Wall.offered(d)).and_then(|d| wall(f.app, d)) else { return Vec::new() };
    let height = plane.height(f.stand.base);
    let stand = |place: f64| {
        let (at, left) = cad_geom::wall_stand::beside_middle(&guide.longest, f.length(APART) * place)?;
        Some((plane.to_world(at) + plane.normal() * height, plane.dir_to_world(left)))
    };
    // The distance arrow of a picked line starts at the line's middle too.
    let meets = stand(0.0).and_then(|(at, _)| f.proj.to_screen(at)).is_some_and(|at| (at - f.stand.bs).length() < NEAR);
    let first = if meets { 1.0 } else { 0.0 };
    let t = Tokens::get();
    let ([inside, outside], ink) = (guide.closes, [t.manipulator, t.accent]);
    let pull = |field, place, way: f64, share, closes: f64, ink| {
        let (foot, left) = stand(place)?;
        Some(Pull { field, foot, n: left * way, share, signed: false, max: Some(most_inside(closes)), ink })
    };
    match wall_side {
        // Half the wall lies each way.
        0 => vec![pull(Field::Wall, first, 1.0, 0.5, inside.min(outside), ink)],
        1 => vec![pull(Field::Wall, first, 1.0, 1.0, inside, ink)],
        2 => vec![pull(Field::Wall, first, -1.0, 1.0, outside, ink)],
        // One each side of the middle, so neither lies on the other nor on the distance arrow.
        _ => vec![pull(Field::Wall, 1.0, 1.0, 1.0, inside, ink), pull(Field::Wall2, -1.0, -1.0, 1.0, outside, super::second_inks())],
    }
    .into_iter()
    .flatten()
    .collect()
}

/// One arrow: its head is where the value is, and a pull writes the field. Its tip on screen and
/// whether it is held; `None` for a field that holds a formula, or an arrow that points at the
/// viewer.
fn arrow(f: &Frame<'_>, ui: &mut egui::Ui, d: &mut Dialog, pull: &Pull, handles: &mut Vec<egui::Rect>) -> Option<(Pos2, bool)> {
    let doc = &f.app.session.doc;
    let Pull { field, foot, n, share, signed, max, ink } = *pull;
    let writes = Writes::of(doc, self::pulled(&d.kind), field.text(&d.kind)?, field.unit())?;
    let reach = value(doc, &d.kind, field)? * share;
    let (id, least) = (field.id(), f.length(40.0));
    let held = crate::motion::primary_dragging(ui.ctx(), id);
    let (tail, head) = super::arrow_ends(foot, n, reach, least, true);
    let (ts, hs) = (f.proj.to_screen(tail)?, f.proj.to_screen(head)?);
    // Measured on the shortest arrow: a value of 0 has one too.
    let seen = (f.proj.to_screen(foot + n * least)? - f.proj.to_screen(foot)?).length();
    if seen < SHORTEST && !held {
        return None;
    }
    if share < 1.0
        && let Some(other) = f.proj.to_screen(super::arrow_ends(foot, -n, reach, least, false).1)
    {
        super::arrow(f.painter, f.proj.to_screen(foot)?, other, super::behind_ink(ink[0]));
        handles.push(super::arrow_grab(hs, other));
    }
    if held && d.drag_undo.rests() {
        // Esc took the pull back: the arrow keeps the press until the button comes up.
        let area = egui::Rect::from_center_size(hs, egui::vec2(super::ARROW_TIP, super::ARROW_TIP));
        crate::motion::handle(ui, area, id, egui::Sense::DRAG);
        crate::tool_modifiers::set_manipulator_dragging(true);
        super::arrow(f.painter, ts, hs, ink[0]);
        crate::scenario::publish_handle(field.handle(), hs);
        handles.push(super::arrow_grab(ts, hs));
        return Some((hs, true));
    }
    let line = ArrowLine {
        base: foot,
        bs: f.proj.to_screen(foot)?,
        n,
        l: reach,
        signed,
        clear_px: 0.0,
        keep_clear: false,
        look: ArrowLook::Plain,
        max,
        head_on_value: true,
        give_way: None,
        base_dot: false,
    };
    let (grid_ctx, decimals) = (f.stand.grid_ctx, f.app.preferences.length_decimals);
    let before = super::format_len(doc, reach);
    let mut now = before.clone();
    let (tip, ..) = super::drag_arrow_to(doc, ui, f.painter, f.proj, line, id, f.half_height, grid_ctx, &[], decimals, &mut now, ink)?;
    if now != before {
        // The arrow shows a share of the value; and a pull to zero from below reads 0, not -0.
        let pulled = crate::length_input::eval(doc, &now, ValueKind::Length).ok()?;
        if share != 1.0 || pulled == 0.0 {
            let value = pulled / share + 0.0;
            // What the arrow left unrounded stays so: where the pull stops, a rounded value can be past it.
            let stopped = max.is_some_and(|most| pulled >= most * (1.0 - 1e-9));
            now = if stopped || crate::tool_modifiers::manipulator_free() {
                super::format_len(doc, value)
            } else {
                super::format_len_drag(doc, value, super::snap_step(f.half_height, grid_ctx), decimals)
            };
        }
        writes.write(doc, &mut d.kind, field, now);
    }
    let held = crate::motion::primary_dragging(ui.ctx(), id);
    // Only once it moves: a press alone changes nothing that Esc could take back.
    if held && ui.data(|m| m.get_temp::<bool>(id.with("stem moved"))).unwrap_or(false) {
        d.drag_undo.pulls();
    }
    handles.push(super::arrow_grab(ts, tip));
    Some((tip, held))
}

/// A taper ring at the end of `span`, beside the distance arrow. Where it is on screen and whether
/// it is held.
fn ring(
    f: &Frame<'_>,
    ui: &mut egui::Ui,
    d: &mut Dialog,
    field: Field,
    span: Vec3,
    one_side: bool,
    handles: &mut Vec<egui::Rect>,
) -> Option<(Option<Pos2>, bool)> {
    let doc = &f.app.session.doc;
    let height = span.len();
    let right = f.right().filter(|_| height > 1e-9)?;
    // An empty Taper Angle 2 follows the first.
    let follows = field == Field::Taper2 && field.text(&d.kind)?.trim().is_empty();
    let angle = value(doc, &d.kind, if follows { Field::Taper } else { field });
    let (writes, angle) = if one_side {
        (Writes::Number, angle.unwrap_or(0.0))
    } else {
        (Writes::of(doc, pulled(&d.kind), field.text(&d.kind)?, field.unit())?, angle?)
    };
    let limits = super::taper_limits(radii(f.app, d), height);
    let before = field.text(&d.kind)?.clone();
    let mut now = before.clone();
    let foot = f.stand.base - right * f.length(BESIDE);
    let first = handles.len();
    let ring = (field.id(), field.handle());
    let held = super::taper_handle(ui, f.painter, f.proj, ring, foot, span, -right, angle, limits, &mut now, handles);
    if now != before && !d.drag_undo.rests() {
        writes.write(doc, &mut d.kind, field, now);
        if !one_side {
            d.drag_undo.pulls();
        }
    }
    Some((handles.get(first).map(|rect| rect.center()), held))
}

/// The profiles' radii a taper's limits follow from (`taper_radii`).
fn radii(app: &SolveApp, d: &mut Dialog) -> (f64, f64) {
    let st = crate::open_meshing::session_world(&app.session);
    let picks = d.inputs.first().map(|i| &i.items[..]).unwrap_or(&[]);
    let regions: Vec<&Region2> = picks
        .iter()
        .filter_map(|x| match x {
            Sel::Profile { sketch, index } => st.sketch(*sketch).and_then(|ss| ss.profiles.get(*index)).map(|pr| &pr.region),
            _ => None,
        })
        .collect();
    let Kind::Extrude { smart, .. } = &mut d.kind else { return (f64::INFINITY, f64::INFINITY) };
    super::taper_radii_kept(&mut smart.taper_radii, &regions)
}
