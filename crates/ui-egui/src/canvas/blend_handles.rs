//! The handles of a blend with more than one size (#41264), for a new feature and in Edit Feature:
//! a variable fillet's start, middle and end radius, a fillet's two distances, a chamfer's distance
//! and angle, a vertex chamfer's distances, and the sizes of a Surface Fillet or Surface Chamfer. A
//! fillet or chamfer of one size, a chamfer of two distances and a radius spline have theirs in
//! [`super`].
//!
//! Each handle stands where its value is on the first picked edge or corner, and changes that value
//! alone. A diamond behind a middle radius slides it along the edge, between its neighbours. The
//! value box is beside the handle pulled last, and each other handle shows its value with its name.
//!
//! A handle and its field are one value: a pull writes the field, and typing moves the handle. A
//! field that holds a parameter's name has its handle too, which changes the parameter: the field
//! reads `name = value`, and OK and the preview set the parameter first ([`parameter_change`]). A
//! formula is never replaced by a pull: its field has no handle, only its value.

use std::collections::BTreeSet;
use std::sync::{Arc, Weak};

use cad_geom::blend_handle::{AngleFrame, BlendLine, angle_frame, behind, halfway, slide_range, stands_apart, towards};
use cad_values::Vec3;
use egui::{Id, Pos2, Stroke, vec2};
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::{Kind as ValueKind, definition, is_literal};
use solidcraft_engine::doc::{Document, IDENTITY, Mat, ModelBody, ModelState, ParamUser, SurfaceFilletType, apply_point, mat_inverse};
use solidcraft_engine::geom::prelude::*;
use solidcraft_theme::Tokens;

use super::{ArrowLine, ArrowLook, BoxPlace};
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind, mid_points};
use crate::dialogs_surface::{FILLET_HOLD, SURFACE_FILLET_TYPES, Surf};
use crate::viewport::Proj;

/// The steps a pulled angle goes in, which is also the least it leaves, and the least it leaves
/// while the handles run free (degrees). At 0 the chamfer would run along the first face.
const ANGLE_STEP: f64 = 5.0;
const LEAST_FREE_ANGLE: f64 = 0.1;

/// The step a middle radius slides in along the edge, and the least it stays from its neighbours
/// and the ends (the Position row's own step and range).
const PLACE_STEP: f64 = 0.01;

/// How near two middle radii, or one and an end, may stand on screen (points) before the middle one
/// shows no handles: they would lie on one another, and the ends keep theirs.
const LEAST_APART: f32 = 26.0;

/// How far behind an arrow's tail its diamond stands, and the square a press takes it in (points).
const PLACE_BEHIND: f32 = 16.0;
const PLACE_GRIP: f32 = 18.0;

/// The square a press takes the angle's grip in, how far beside a handle its value stands, clear of
/// that square, and how far above or below it, the nearest with room (points).
const TURN_GRIP: f32 = 28.0;
const TAG_ASIDE: f32 = 20.0;
const TAG_OFF: [f32; 3] = [8.0, 28.0, 48.0];

/// How many straight pieces the edge's line on screen has, which a diamond slides along.
const LINE_PIECES: u32 = 96;

/// How many straight pieces a chamfer angle's arc is drawn in.
const ARC_PIECES: u32 = 32;

/// A value of the window that one of these handles pulls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    /// The first: a start radius, a first distance.
    Size,
    /// The second: an end radius, a second distance.
    Size2,
    Size3,
    /// A variable fillet's middle radius, by its place in the window's list.
    Mid(usize),
    Angle,
}

impl Field {
    fn kind(self) -> ValueKind {
        if self == Field::Angle { ValueKind::Angle } else { ValueKind::Length }
    }

    /// The id of the field's arrow: the ones the window's one or two arrows always had.
    fn id(self) -> Id {
        match self {
            Field::Size => Id::unique("sc_manipulator"),
            Field::Size2 => Id::unique("sc_manipulator2"),
            Field::Size3 => Id::unique("sc_manipulator3"),
            Field::Mid(k) => Id::unique(("sc_blend_mid", k)),
            // `rotation_handle`'s own id for its name.
            Field::Angle => Id::unique(("sc_rotator", ANGLE)),
        }
    }

    /// The name the handle is published under for scenarios and the control channel.
    fn name(self) -> String {
        match self {
            Field::Size => "arrow".into(),
            Field::Size2 => "arrow2".into(),
            Field::Size3 => "arrow3".into(),
            Field::Mid(k) => format!("blend_mid{k}"),
            Field::Angle => ANGLE.into(),
        }
    }
}

const ANGLE: &str = "blend_angle";

/// What a window's blend is, as far as its handles go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Blend {
    /// A fillet whose radius varies along the edge.
    Variable,
    /// A fillet of two distances, or a chamfer of a distance and an angle: across the edge.
    TwoDistances,
    DistanceAngle,
    Vertex,
    /// A Surface Fillet, or a Surface Chamfer of one or two distances or a distance and an angle.
    SurfaceFillet,
    SurfaceChamfer {
        ctype: usize,
    },
}

fn blend(d: &Dialog) -> Option<Blend> {
    match &d.kind {
        Kind::Fillet { chamfer: true, ctype: 2, .. } => Some(Blend::DistanceAngle),
        // Between faces the round is on an edge the window doesn't know.
        Kind::Fillet { chamfer: false, .. } if !d.extra.contains_key("between_faces") => match d.extra.get("type").and_then(Value::as_str) {
            Some("variable") => Some(Blend::Variable),
            Some("two_distance") => Some(Blend::TwoDistances),
            _ => None,
        },
        Kind::VertexChamfer { .. } => Some(Blend::Vertex),
        // A hold line takes the radius's place.
        Kind::Surface(Surf::Fillet { .. }) if d.inputs.get(FILLET_HOLD).is_none_or(|hold| hold.items.is_empty()) => Some(Blend::SurfaceFillet),
        Kind::Surface(Surf::Chamfer { ctype, .. }) => Some(Blend::SurfaceChamfer { ctype: *ctype }),
        _ => None,
    }
}

/// The values of the window's blend, in the window's order.
fn fields(d: &Dialog) -> Vec<Field> {
    match blend(d) {
        Some(Blend::Variable) => {
            let mids = (0..mid_points(&d.extra).len()).map(Field::Mid);
            [Field::Size].into_iter().chain(mids).chain([Field::Size2]).collect()
        }
        Some(Blend::SurfaceFillet | Blend::SurfaceChamfer { ctype: 0 }) => vec![Field::Size],
        Some(Blend::TwoDistances | Blend::SurfaceChamfer { ctype: 1 }) => vec![Field::Size, Field::Size2],
        Some(Blend::DistanceAngle | Blend::SurfaceChamfer { .. }) => vec![Field::Size, Field::Angle],
        Some(Blend::Vertex) => vec![Field::Size, Field::Size2, Field::Size3],
        None => Vec::new(),
    }
}

fn text(d: &Dialog, field: Field) -> Option<String> {
    match (&d.kind, field) {
        (Kind::Fillet { radius, .. }, Field::Size) => Some(radius.clone()),
        (Kind::Fillet { angle, .. }, Field::Angle) => Some(angle.clone()),
        (Kind::Fillet { .. }, Field::Mid(k)) => mid_points(&d.extra).into_iter().nth(k).map(|(_, radius)| radius),
        (Kind::Fillet { .. }, Field::Size2) if blend(d) == Some(Blend::Variable) => d.extra.get("radius2")?.as_str().map(str::to_owned),
        (Kind::Fillet { distance2, .. }, Field::Size2) => Some(distance2.clone()),
        (Kind::Surface(Surf::Fillet { radius: size, .. } | Surf::Chamfer { distance: size, .. }), Field::Size)
        | (Kind::Surface(Surf::Chamfer { distance2: size, .. }), Field::Size2)
        | (Kind::Surface(Surf::Chamfer { angle: size, .. }), Field::Angle) => Some(size.clone()),
        (Kind::VertexChamfer { distance, .. }, Field::Size) => Some(distance.clone()),
        (Kind::VertexChamfer { distance2, .. }, Field::Size2) => Some(distance2.clone()),
        (Kind::VertexChamfer { distance3, .. }, Field::Size3) => Some(distance3.clone()),
        _ => None,
    }
}

fn set_text(d: &mut Dialog, field: Field, text: String) {
    let variable = blend(d) == Some(Blend::Variable);
    match (&mut d.kind, field) {
        (Kind::Fillet { .. }, Field::Mid(k)) => set_mid(d, k, 1, json!(text)),
        (Kind::Fillet { .. }, Field::Size2) if variable => {
            d.extra.insert("radius2".into(), json!(text));
        }
        (Kind::Fillet { radius: slot, .. } | Kind::VertexChamfer { distance: slot, .. }, Field::Size)
        | (Kind::Fillet { angle: slot, .. }, Field::Angle)
        | (Kind::Fillet { distance2: slot, .. } | Kind::VertexChamfer { distance2: slot, .. }, Field::Size2)
        | (Kind::VertexChamfer { distance3: slot, .. }, Field::Size3)
        | (Kind::Surface(Surf::Fillet { radius: slot, .. } | Surf::Chamfer { distance: slot, .. }), Field::Size)
        | (Kind::Surface(Surf::Chamfer { distance2: slot, .. }), Field::Size2)
        | (Kind::Surface(Surf::Chamfer { angle: slot, .. }), Field::Angle) => *slot = text,
        _ => {}
    }
}

/// Write part `part` of middle radius `k`: 0 its position along the edge, 1 its radius.
fn set_mid(d: &mut Dialog, k: usize, part: usize, value: Value) {
    let mid = d.extra.get_mut("mid").and_then(|mids| mids.get_mut(k)).and_then(|mid| mid.get_mut(part));
    if let Some(slot) = mid {
        *slot = value;
    }
}

/// How a pull writes its field.
enum Rule {
    /// The value alone, in place of the number there.
    Number,
    /// `name = value`: the parameter the field names, or defines.
    Parameter {
        name: String,
        /// The parameter has no unit, so its value is written without one.
        bare: bool,
    },
}

impl Rule {
    /// How a pull writes the field that reads `text`; `None` for one it must leave alone, a formula
    /// or the name of a parameter that is itself worked out from others. `pulled` are the parameters
    /// the window's handles have set.
    fn of(doc: &Document, text: &str, kind: ValueKind, pulled: &BTreeSet<String>) -> Option<Rule> {
        let text = text.trim();
        if is_literal(text) {
            return Some(Rule::Number);
        }
        let (name, value) = match definition(text) {
            Some((name, value)) => (name, Some(value)),
            None => (text.strip_prefix('#').unwrap_or(text), None),
        };
        let param = doc.param(name);
        let own = match (param, value) {
            // A parameter this field makes, or one a handle pulled before.
            (None, Some(value)) => value,
            (Some(_), Some(value)) if pulled.contains(name) => value,
            (Some(param), None) if !param.model => param.expr.trim(),
            _ => return None,
        };
        if !is_literal(own) {
            return None;
        }
        let bare = param.is_some_and(|param| param.kind() == ValueKind::Unitless);
        // A number without a unit has to mean the same in the field as in the parameter.
        let same = |a: &str, b: &str| {
            let read = |text| crate::length_input::eval(doc, text, kind).ok();
            read(a).zip(read(b)).is_some_and(|(a, b)| (a - b).abs() <= 1e-9 * a.abs().max(1.0))
        };
        let fits = match param {
            Some(param) if bare => same(name, param.expr.trim()),
            Some(param) => param.kind() == kind,
            None => true,
        };
        fits.then(|| Rule::Parameter { name: name.to_owned(), bare })
    }

    /// Write `value`, a number with its unit, to `field`. The window's other fields that name the
    /// same parameter follow it.
    fn write(&self, doc: &Document, d: &mut Dialog, field: Field, value: String) {
        let Rule::Parameter { name, bare } = self else { return set_text(d, field, value) };
        let number = value.split_once(' ').map_or(value.as_str(), |(number, _)| number);
        let text = format!("{name} = {}", if *bare { number } else { &value });
        if doc.param(name).is_some() {
            d.pulled_parameters.insert(name.clone());
        }
        for other in fields(d) {
            if other == field || self::text(d, other).is_some_and(|text| named(&text) == Some(name)) {
                set_text(d, other, text.clone());
            }
        }
    }
}

/// The parameter a field that reads `text` stands for: its name alone, or `name = value`.
fn named(text: &str) -> Option<&str> {
    let text = text.trim();
    match definition(text) {
        Some((name, _)) => Some(name),
        None => Some(text.strip_prefix('#').unwrap_or(text)),
    }
}

/// The value of a field that reads `text`. A parameter pulled counts with the value the field gives
/// it, which the design has only after OK.
fn value(doc: &Document, text: &str, kind: ValueKind) -> Option<f64> {
    let own = definition(text).map_or(text, |(_, own)| own);
    crate::length_input::eval(doc, own, kind).ok().filter(|v| v.is_finite())
}

/// The pulls that set parameters, as commands: the dialog with the parameters' names in its fields,
/// and the commands that give each its value, to run first. `None` where no field sets one, and
/// where two fields give one parameter different values, which the blend's own command refuses with
/// the reason.
pub(crate) fn parameter_changes(app: &SolveApp, d: &Dialog) -> Option<(Dialog, Vec<(String, Value)>)> {
    if d.pulled_parameters.is_empty() {
        return None;
    }
    let mut values: Vec<(String, String)> = Vec::new();
    let mut named = d.clone();
    named.pulled_parameters.clear();
    for field in fields(d) {
        let text = text(d, field)?;
        let Some((name, value)) = definition(&text).filter(|(name, value)| d.pulled_parameters.contains(*name) && !value.is_empty()) else {
            continue;
        };
        match values.iter().find(|(set, _)| set == name) {
            Some((_, set)) if set != value => return None,
            Some(_) => {}
            None => values.push((name.to_owned(), value.to_owned())),
        }
        set_text(&mut named, field, name.to_owned());
    }
    let change = |(name, value): (String, String)| {
        let param = app.session.doc.param(&name).filter(|param| !param.model)?;
        let expression = crate::dim_view::window::in_unit(&value, &param.unit);
        Some(("parameters.change".to_owned(), json!({"name": name, "expression": expression})))
    };
    let changes = values.into_iter().map(change).collect::<Option<Vec<_>>>()?;
    (!changes.is_empty()).then_some((named, changes))
}

/// Where a handle stands and how it is pulled.
enum Shape {
    /// An arrow from `base` along `dir`, its head at the value; a pull stops at `most`.
    Arrow { base: Vec3, dir: Vec3, most: Option<f64> },
    /// A grip turned about a chamfer's point on its first face.
    Turn(AngleFrame),
}

struct Handle {
    field: Field,
    label: &'static str,
    shape: Shape,
}

/// The window's handles, and for a variable fillet the line its middle radii slide along.
struct Set {
    handles: Vec<Handle>,
    line: Option<BlendLine>,
}

/// The edge the handles stand on: the one the window's arrow would, the first picked one, or with
/// faces alone the first edge the first face rounds. With a point on it.
fn edge(app: &SolveApp, st: &ModelState, d: &Dialog) -> Option<(String, usize, Vec3)> {
    let picks = d.inputs.first()?.items.as_slice();
    let of = |s: &Sel| match s {
        Sel::Edge { body, index, point } => Some((body.clone(), *index, *point)),
        _ => None,
    };
    super::anchor_item(app, d).as_ref().and_then(of).or_else(|| picks.iter().find_map(of)).or_else(|| {
        picks.iter().find_map(|s| {
            let Sel::Face { body, index, .. } = s else { return None };
            let b = st.body(body)?;
            let edge = crate::dialogs::face_round_edges(b, *index).into_iter().next()?;
            Some((body.clone(), edge, crate::selection::polyline_mid(b.mesh().edges.get(edge)?)))
        })
    })
}

/// How a blend lies across an edge at a point: the way its size grows, and the directions into the
/// face that faces up most and into the other.
#[derive(Clone, Copy, Debug, Default)]
struct Across {
    grows: Option<Vec3>,
    faces: Option<(Vec3, Vec3)>,
}

struct KeptAcross {
    model: Weak<ModelState>,
    body: String,
    edge: usize,
    at: Vec3,
    across: Across,
}

/// How many are kept: every handle of a window with some middle radii, for the frames that draw
/// them again.
const ACROSS_KEPT: usize = 32;

thread_local! {
    static ACROSS: std::cell::RefCell<Vec<KeptAcross>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// [`Across`] edge `edge` of `body` at `at`. It looks at every triangle of the body, so it is kept
/// until the model changes.
fn across(st: &Arc<ModelState>, body: &str, edge: usize, at: Vec3) -> Across {
    let model = Arc::downgrade(st);
    ACROSS.with(|kept| {
        let mut kept = kept.borrow_mut();
        kept.retain(|k| Weak::ptr_eq(&k.model, &model));
        if let Some(k) = kept.iter().find(|k| k.edge == edge && k.at == at && k.body == body) {
            return k.across;
        }
        let across = st.body(body).map_or_else(Across::default, |b| {
            let mesh = b.mesh();
            Across { grows: super::blend_grow_dir(&mesh, edge, at), faces: super::up_first_face_dirs(&mesh, edge, at) }
        });
        kept.insert(0, KeptAcross { model, body: body.to_owned(), edge, at, across });
        kept.truncate(ACROSS_KEPT);
        across
    })
}

/// The line a variable fillet's radius runs along from its start, with the body's edge each piece
/// of it is: the picked edge, and with Tangent Chain the open chain it is on, as the fillet builds.
fn radius_line(st: &ModelState, d: &Dialog, (body, edge, at): &(String, usize, Vec3)) -> Option<(BlendLine, Vec<usize>)> {
    let b = st.body(body)?;
    let mesh = b.mesh();
    let points = |i: &usize| mesh.edges.get(*i).map(Vec::as_slice);
    let own = points(edge)?;
    let start = crate::dialogs::fillet_start(
        d,
        crate::dialogs::first_edge_ends(st, &d.inputs.first()?.items).or(own.first().copied().zip(own.last().copied())),
    )?;
    let reach = b.body.size() * 1e-6 + 1e-6;
    let Kind::Fillet { chain, .. } = &d.kind else { return None };
    if d.extra.get("tangent_chain").and_then(Value::as_bool).unwrap_or(*chain) {
        let chain = b.blend_chain(*edge, *at);
        let lines: Option<Vec<_>> = chain.iter().map(points).collect();
        if let Some(line) = lines.filter(|lines| lines.len() > 1).and_then(|lines| BlendLine::new(&lines, start, reach)) {
            return Some((line, chain));
        }
    }
    Some((BlendLine::new(&[own], start, reach)?, vec![*edge]))
}

/// The most a fillet's or chamfer's size may be pulled to: the largest that fits, once a preview of
/// the same picks and options was refused with it, as [`super::blend_drag_cap`].
fn largest_fit(app: &SolveApp) -> Option<f64> {
    app.preview.largest_fit().and_then(solidcraft_engine::kernel::BlendFit::length_mm)
}

/// The window's handles; `None` where it has none of these, or its picks give them no place yet.
fn set(app: &SolveApp, d: &Dialog) -> Option<Set> {
    let blend = blend(d)?;
    let st = crate::open_meshing::session_world(&app.session);
    if blend == Blend::Vertex {
        return Some(Set { handles: vertex_handles(app, &st, d)?, line: None });
    }
    let most = largest_fit(app);
    if let Blend::SurfaceFillet | Blend::SurfaceChamfer { .. } = blend {
        return Some(Set { handles: surface_handles(app, d, most)?, line: None });
    }
    let edge = edge(app, &st, d)?;
    if blend == Blend::Variable {
        let (line, pieces) = radius_line(&st, d, &edge)?;
        let mids = mid_points(&d.extra).into_iter().enumerate().map(|(k, (t, _))| (Field::Mid(k), "Mid Radius", t));
        let stations = [(Field::Size, "Radius", 0.0)].into_iter().chain(mids).chain([(Field::Size2, "End Radius", 1.0)]);
        let handles = stations.filter_map(|(field, label, t)| {
            let (piece, base) = line.at(t)?;
            let dir = across(&st, &edge.0, *pieces.get(piece)?, base).grows?;
            Some(Handle { field, label, shape: Shape::Arrow { base, dir, most } })
        });
        return Some(Set { handles: handles.collect(), line: Some(line) });
    }
    let (body, index, base) = &edge;
    let (up, other) = across(&st, body, *index, *base).faces?;
    let Kind::Fillet { flip, .. } = &d.kind else { return None };
    let (first, second_way) = if *flip { (other, up) } else { (up, other) };
    let second = if blend == Blend::TwoDistances { Second::Distance } else { Second::Angle };
    Some(Set { handles: across_handles(app, d, *base, (first, second_way), second, most)?, line: None })
}

/// What a blend across an edge has besides its first distance.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Second {
    Nothing,
    Distance,
    Angle,
}

/// The handles of a blend's distances from `base` along its two faces, or of a distance and an
/// angle.
fn across_handles(app: &SolveApp, d: &Dialog, base: Vec3, (first, second): (Vec3, Vec3), has: Second, most: Option<f64>) -> Option<Vec<Handle>> {
    let arrow = |field, label, dir| Handle { field, label, shape: Shape::Arrow { base, dir, most } };
    let label = if has == Second::Nothing { "Distance" } else { "ui.distance_1" };
    let mut handles = vec![arrow(Field::Size, label, first)];
    if has == Second::Distance {
        handles.push(arrow(Field::Size2, "ui.distance_2", second));
    } else if has == Second::Angle
        && let Some(frame) = value(&app.session.doc, &text(d, Field::Size)?, ValueKind::Length).and_then(|l| angle_frame(base, first, second, l))
    {
        handles.push(Handle { field: Field::Angle, label: "ui.angle", shape: Shape::Turn(frame) });
    }
    Some(handles)
}

/// Whether parameter `name` is read by anything the window's blend is made on, not by the blend
/// alone or by what comes after it.
fn moves_surfaces(app: &SolveApp, d: &Dialog, name: &str) -> bool {
    let doc = &app.session.doc;
    let place = |id: u64| doc.features.iter().position(|f| f.id == id);
    let blend = d.editing.as_ref().and_then(|(id, _)| place(*id));
    doc.param_readers(name).iter().any(|reader| match reader {
        ParamUser::Feature { feature, .. } | ParamUser::Dimension { feature, .. } => {
            blend.is_none_or(|blend| place(*feature).is_none_or(|at| at < blend))
        }
        _ => true,
    })
}

/// A Surface Fillet's or Surface Chamfer's handles, at the middle of the seam its two surfaces are
/// blended along. It is known once a preview built.
fn surface_handles(app: &SolveApp, d: &Dialog, most: Option<f64>) -> Option<Vec<Handle>> {
    // The handle pulled stays where it is until it is let go: the pull is measured from there.
    let seam = app.preview.blended_seam(|name| !d.drag_undo.pulling() && moves_surfaces(app, d, name))?;
    let [first, second] = seam.into;
    match &d.kind {
        Kind::Surface(Surf::Fillet { ftype, .. }) => {
            let label = if SURFACE_FILLET_TYPES.get(*ftype).is_some_and(|(_, t)| *t == SurfaceFilletType::Chord) { "Chord length" } else { "Radius" };
            let shape = Shape::Arrow { base: seam.at, dir: halfway(first, second)?, most };
            Some(vec![Handle { field: Field::Size, label, shape }])
        }
        Kind::Surface(Surf::Chamfer { ctype, .. }) => {
            let has = match ctype {
                0 => Second::Nothing,
                1 => Second::Distance,
                _ => Second::Angle,
            };
            across_handles(app, d, seam.at, (first, second), has, most)
        }
        _ => None,
    }
}

struct KeptFrame {
    world: Weak<ModelState>,
    body: String,
    frame: Mat,
}

thread_local! {
    static FRAME: std::cell::RefCell<Option<KeptFrame>> = const { std::cell::RefCell::new(None) };
}

/// Where the design places the body that `world` shows as `body`. It goes over every body, so the
/// last is kept until the model or a placement changes.
fn placed_at(app: &SolveApp, world: &Arc<ModelState>, body: &str) -> Option<Mat> {
    if app.session.doc.occurrences.is_empty() {
        return Some(IDENTITY);
    }
    let of = Arc::downgrade(world);
    let kept = FRAME.with(|kept| kept.borrow().as_ref().filter(|k| k.body == body && Weak::ptr_eq(&k.world, &of)).map(|k| k.frame));
    kept.or_else(|| {
        let frame = crate::preview::world_frame(&app.session.placed_document(), &app.session.model.state(), body)?;
        FRAME.with(|kept| *kept.borrow_mut() = Some(KeptFrame { world: of, body: body.to_owned(), frame }));
        Some(frame)
    })
}

/// The corner of `body`, one of `world`'s, nearest `point`, and the far ends of its three edges in the
/// order the cut takes them: the cut is made in the body's own coordinates, which a placed component
/// turns, so they are read there.
fn corner_edges(app: &SolveApp, world: &Arc<ModelState>, body: &ModelBody, point: Vec3) -> Option<(Vec3, [Vec3; 3])> {
    let frame = placed_at(app, world, &body.name)?;
    let own = app.session.model.state();
    let own = own.body(body.definition_name())?;
    let (at, ends) = solidcraft_engine::doc::kernel::vertex_edges(&own.body, apply_point(&mat_inverse(&frame)?, point)).ok()?;
    Some((apply_point(&frame, at), ends.map(|end| apply_point(&frame, end))))
}

/// A vertex chamfer's arrows, along the first picked corner's edges in the order the cut takes its
/// distances ([`solidcraft_engine::doc::kernel::vertex_edges`]). A distance left empty has none:
/// the first one's arrow moves it too. No arrow goes past the end of an edge its distance is on.
fn vertex_handles(app: &SolveApp, st: &Arc<ModelState>, d: &Dialog) -> Option<Vec<Handle>> {
    let corners: Vec<(Vec3, [Vec3; 3])> = d
        .inputs
        .first()?
        .items
        .iter()
        .filter_map(|s| {
            let Sel::Vertex { body, point } = s else { return None };
            // Edit Feature leaves a corner kept without its body's name to the body that has it.
            st.bodies
                .iter()
                .filter(|b| body.is_empty() || b.name == *body || b.definition_name() == body)
                .filter_map(|b| corner_edges(app, st, b, *point))
                .min_by(|(a, _), (b, _)| a.dist(*point).total_cmp(&b.dist(*point)))
        })
        .collect();
    let (base, ends) = *corners.first()?;
    let typed = |field| text(d, field).filter(|text| !text.trim().is_empty());
    let all = [(Field::Size, "Distance"), (Field::Size2, "Distance 2"), (Field::Size3, "Distance 3")];
    let mut handles = Vec::new();
    for (k, ((field, label), end)) in all.into_iter().zip(ends).enumerate() {
        if typed(field).is_none() {
            continue;
        }
        let Some(dir) = towards(base, end) else { continue };
        let on = |edge: usize| edge == k || (k == 0 && all.get(edge).is_some_and(|(field, _)| typed(*field).is_none()));
        let reach = corners.iter().flat_map(|(at, ends)| ends.iter().enumerate().filter(|(edge, _)| on(*edge)).map(|(_, end)| at.dist(*end)));
        let most = reach.min_by(f64::total_cmp);
        handles.push(Handle { field, label, shape: Shape::Arrow { base, dir, most } });
    }
    Some(handles)
}

/// Where the window opened as `opened` keeps the value its box shows: the one a handle pulled last.
fn editing_id(opened: u64) -> Id {
    Id::unique("sc_blend_editing").with(opened)
}

/// Where a drawn handle is on screen: the rectangle a press takes it in, and the point its value
/// goes beside.
struct Drawn {
    field: Field,
    label: &'static str,
    at: Pos2,
}

/// Draw the window's handles, and its value box. False for a window without any: its values are
/// drawn as every other command's.
pub(super) fn draw(app: &SolveApp, ui: &mut egui::Ui, painter: &egui::Painter, proj: &Proj, d: &mut Dialog, focus: bool) -> bool {
    if blend(d).is_none() {
        return false;
    }
    let stop = stop_at_fit(app, ui.ctx(), d);
    let Some(set) = set(app, d) else {
        settle_unseen(app, ui.ctx(), d);
        return false;
    };
    let doc = &app.session.doc;
    let mut obstacles = crate::place_gizmo::value_box_obstacles(app, d);
    let editing: Option<Field> = ui.ctx().data(|m| m.get_temp(editing_id(d.opened)));
    let mut editing = editing.filter(|field| set.handles.iter().any(|h| h.field == *field));
    let mut drawn = Vec::new();
    let mut pulled = false;
    let rests = d.drag_undo.rests();
    let shown = stations_shown(ui.ctx(), proj, &set.handles, editing);
    for handle in set.handles.iter().filter(|h| shown.contains(&h.field)) {
        let field = handle.field;
        let Some(text) = text(d, field) else { continue };
        let Some(now) = value(doc, &text, field.kind()) else {
            // Half typed: no handle, but the box stays, so the typing can be finished there.
            drawn.extend(place_of(proj, &handle.shape).map(|at| Drawn { field, label: handle.label, at }));
            continue;
        };
        let rule = Rule::of(doc, &text, field.kind(), &d.pulled_parameters);
        let mut written = text.clone();
        let look = match editing {
            None => ArrowLook::Plain,
            Some(active) if active == field => ArrowLook::Active,
            Some(_) => ArrowLook::Dimmed,
        };
        let at = match &handle.shape {
            Shape::Arrow { base, dir, most } => {
                let Some(foot) = proj.to_screen(*base) else { continue };
                super::measure_end(painter, foot);
                let most = most.or(stop.filter(|(stopped, _)| *stopped == field).map(|(_, most)| most));
                if rule.is_some() {
                    arrow(app, ui, painter, proj, d, (*base, foot, *dir), (field, now, most, look), &mut written, &mut obstacles)
                } else {
                    proj.to_screen(*base + *dir * now)
                }
            }
            Shape::Turn(frame) => turn(ui, painter, proj, frame, now, rule.is_some(), rests, &mut written, &mut obstacles),
        };
        if crate::motion::primary_dragging(ui.ctx(), field.id()) && !rests {
            d.drag_undo.pulls();
            editing = Some(field);
            pulled = true;
        }
        if written != text
            && let Some(rule) = &rule
        {
            rule.write(doc, d, field, written);
        }
        drawn.extend(at.map(|at| Drawn { field, label: handle.label, at }));
    }
    if let Some(line) = &set.line
        && let Some(k) = slide_places(app, ui, painter, proj, d, line, &set.handles, &shown, &mut obstacles)
    {
        editing = Some(Field::Mid(k));
        pulled = true;
    }
    if let Some(editing) = editing {
        ui.ctx().data_mut(|m| m.insert_temp(editing_id(d.opened), editing));
    }
    note_pull(app, ui.ctx(), d);
    values(app, ui, painter, proj, d, &drawn, editing, &obstacles, focus || pulled);
    if pulled && super::boxes_shown(ui.ctx()) && super::TOOL_WINDOW.get() {
        // The press queued giving the keyboard back to the form's field; the box has it now.
        d.restore_value_focus = false;
    }
    true
}

/// How near the largest size that builds is looked for, as a part of it.
const FIT_WITHIN: f64 = 0.01;

/// The largest size a pull may leave a field at, where the preview's refusals name none (a variable
/// fillet, one of two distances): between the largest that built and the least refused.
#[derive(Clone, Debug)]
struct Fit {
    field: Field,
    /// What else the blend is made from: with another pick, option or size another size fits.
    around: Around,
    /// The value the pull, or the search after it, left in the field.
    left: f64,
    built: Option<f64>,
    refused: Option<f64>,
    /// The window the arrow was pulled in, whose preview answers. Another window that shows the
    /// design draws the arrow too, but has a preview of its own.
    window: egui::ViewportId,
}

/// The preview's setup, and the other sizes and the middle radii's places.
type Around = (u64, Vec<Option<String>>, Vec<f64>);

/// The sizes of a window's blend as its fields read, and the middle radii's places.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Sizes(Vec<Option<String>>, Vec<f64>);

pub(crate) fn sizes(d: &Dialog) -> Sizes {
    Sizes(fields(d).into_iter().map(|field| text(d, field)).collect(), mid_points(&d.extra).into_iter().map(|(place, _)| place).collect())
}

impl Fit {
    /// Note what the preview of `size` came to.
    fn note(&mut self, size: f64, builds: bool) {
        if builds {
            self.built = Some(self.built.map_or(size, |built| built.max(size)));
            self.refused = self.refused.filter(|refused| *refused >= size);
        } else if self.built.is_none_or(|built| built < size) {
            self.refused = Some(self.refused.map_or(size, |refused| refused.min(size)));
        }
    }

    /// The largest size that builds, once it is known near enough.
    fn found(&self) -> Option<f64> {
        let (built, refused) = self.built.zip(self.refused)?;
        (refused - built <= FIT_WITHIN * built).then_some(built)
    }
}

fn fit_id(opened: u64) -> Id {
    Id::unique("sc_blend_fit").with(opened)
}

fn around(app: &SolveApp, d: &Dialog, field: Field) -> Option<Around> {
    let others = fields(d).into_iter().filter(|other| *other != field).map(|other| text(d, other)).collect();
    Some((app.preview.setup()?, others, mid_points(&d.extra).into_iter().map(|(place, _)| place).collect()))
}

/// The arrow being pulled.
fn pulled_arrow(ctx: &egui::Context, d: &Dialog) -> Option<Field> {
    fields(d).into_iter().find(|field| *field != Field::Angle && crate::motion::primary_dragging(ctx, field.id())).filter(|_| !d.drag_undo.rests())
}

/// A pull that ended at a size the preview refuses comes back to the largest that builds. Where the
/// refusal names that size, [`super::settle_dragged_blend`] writes it. Where it names none, previews
/// of sizes between the largest that built and the least refused find it. The field and its stop once
/// that is known, for the next pull. A value typed since is left alone.
fn stop_at_fit(app: &SolveApp, ctx: &egui::Context, d: &mut Dialog) -> Option<(Field, f64)> {
    let doc = &app.session.doc;
    let id = fit_id(d.opened);
    if d.drag_undo.rests() {
        // Esc gave the pull's value back: nothing is left to look for.
        ctx.data_mut(|m| m.remove::<Fit>(id));
        return None;
    }
    let held = pulled_arrow(ctx, d);
    let kept: Option<Fit> = ctx.data(|m| m.get_temp(id));
    if held.is_none() && kept.as_ref().is_some_and(|kept| kept.window != ctx.viewport_id()) {
        // The other window's preview answers, and this one's knows nothing of the pull.
        return None;
    }
    let kept = kept.filter(|kept| held.is_none_or(|field| field == kept.field) && around(app, d, kept.field).as_ref() == Some(&kept.around));
    let fit = kept.or_else(|| {
        let field = held?;
        Some(Fit { field, around: around(app, d, field)?, left: f64::NAN, built: None, refused: None, window: ctx.viewport_id() })
    });
    let Some(mut fit) = fit else {
        ctx.data_mut(|m| m.remove::<Fit>(id));
        return None;
    };
    fit.window = ctx.viewport_id();
    let read = text(d, fit.field)?;
    let now = value(doc, &read, ValueKind::Length)?;
    // A value pulled or typed since the preview looked (in another view, drawn before this one in the same
    // frame) has no answer yet.
    let asked = app.preview.asked_sizes() == Some(&sizes(d));
    let answer = app.preview.answer().filter(|_| asked).map(|built| built.is_ok());
    if let Some(builds) = answer {
        fit.note(now, builds);
    }
    let stop = fit.found().map(|most| (fit.field, most));
    if held.is_none()
        && now == fit.left
        && answer.is_some()
        && stop.is_none_or(|(_, most)| most != now)
        && largest_fit(app).is_none()
        && let Some((built, refused)) = fit.built.zip(fit.refused)
        && let Some(rule) = Rule::of(doc, &read, ValueKind::Length, &d.pulled_parameters)
    {
        let read_back = |d: &Dialog| text(d, fit.field).and_then(|text| value(doc, &text, ValueKind::Length));
        let next = stop.map_or(0.5 * (built + refused), |(_, most)| most);
        rule.write(doc, d, fit.field, super::format_len(doc, next));
        let mut left = read_back(d)?;
        if left == refused || left == built {
            // The field's own digits have no size left between the two.
            rule.write(doc, d, fit.field, super::format_len(doc, built));
            left = read_back(d)?;
            fit.refused = Some(built);
        }
        fit.left = left;
        ctx.request_repaint();
    }
    ctx.data_mut(|m| m.insert_temp(id, fit));
    stop
}

/// Note where the pull of this frame left its field.
fn note_pull(app: &SolveApp, ctx: &egui::Context, d: &Dialog) {
    let Some(field) = pulled_arrow(ctx, d) else { return };
    let Some(left) = text(d, field).and_then(|text| value(&app.session.doc, &text, ValueKind::Length)) else { return };
    let id = fit_id(d.opened);
    if let Some(fit) = ctx.data(|m| m.get_temp::<Fit>(id)).filter(|fit| fit.field == field) {
        ctx.data_mut(|m| m.insert_temp(id, Fit { left, ..fit }));
    }
}

/// Where a handle without a value to stand at is.
fn place_of(proj: &Proj, shape: &Shape) -> Option<Pos2> {
    proj.to_screen(match shape {
        Shape::Arrow { base, .. } => *base,
        Shape::Turn(frame) => frame.centre,
    })
}

/// The values whose handles are drawn: all, but for a middle radius that stands so near an end or
/// another one on screen that they would lie on one another. The one being pulled or edited stays.
fn stations_shown(ctx: &egui::Context, proj: &Proj, handles: &[Handle], editing: Option<Field>) -> Vec<Field> {
    let at = |h: &Handle| place_of(proj, &h.shape);
    let ends = handles.iter().filter(|h| !matches!(h.field, Field::Mid(_)));
    let mut kept: Vec<[f32; 2]> = ends.filter_map(at).map(Pos2::into).collect();
    let mut shown = Vec::new();
    for h in handles {
        if let Field::Mid(k) = h.field {
            let Some(p) = at(h) else { continue };
            let held = editing == Some(h.field) || ctx.is_being_dragged(h.field.id()) || ctx.is_being_dragged(place_id(k));
            if !held && !stands_apart(p.into(), &kept, LEAST_APART) {
                continue;
            }
            kept.push(p.into());
        }
        shown.push(h.field);
    }
    shown
}

/// A pull let go past the largest size that fits comes back to it ([`super::settle_dragged_blend`])
/// also where the refusal took the arrow away ([`surface_handles`]).
fn settle_unseen(app: &SolveApp, ctx: &egui::Context, d: &mut Dialog) {
    let doc = &app.session.doc;
    let Some(most) = largest_fit(app) else { return };
    for field in fields(d).into_iter().filter(|field| *field != Field::Angle) {
        let Some(before) = text(d, field) else { continue };
        let Some(rule) = Rule::of(doc, &before, field.kind(), &d.pulled_parameters) else { continue };
        let mut now = before.clone();
        super::settle_dragged_blend(ctx, doc, left_by_drag(d, field), field.id(), d.drag_undo.rests(), Some(most), &mut now);
        if now != before {
            rule.write(doc, d, field, now);
        }
    }
}

/// Where the arrow of `field` notes the value a pull leaves ([`super::settle_dragged_blend`]).
fn left_by_drag(d: &Dialog, field: Field) -> Id {
    field.id().with(("left by drag", d.opened))
}

/// One arrow, its head at the value. Where its value goes beside.
#[allow(clippy::too_many_arguments)]
fn arrow(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &Dialog,
    (base, bs, n): (Vec3, Pos2, Vec3),
    (field, l, max, look): (Field, f64, Option<f64>, ArrowLook),
    text: &mut String,
    obstacles: &mut Vec<egui::Rect>,
) -> Option<Pos2> {
    let t = Tokens::get();
    let doc = &app.session.doc;
    let half_height = app.cam.half_height();
    let id = field.id();
    let name = field.name();
    let line = ArrowLine {
        base,
        bs,
        n,
        l,
        signed: false,
        clear_px: 0.0,
        keep_clear: false,
        look,
        max,
        head_on_value: true,
        give_way: None,
        base_dot: false,
        rests: d.drag_undo.rests(),
        name: Some(&name),
    };
    let ink = [t.manipulator, t.accent];
    let grid = super::grid_draw_context(app, proj);
    let (tip, ..) = super::drag_arrow_to(doc, ui, painter, proj, line, id, half_height, grid, &[], app.preferences.length_decimals, text, ink)?;
    super::settle_dragged_blend(ui.ctx(), doc, left_by_drag(d, field), id, d.drag_undo.rests(), max, text);
    obstacles.push(super::arrow_grab(bs, tip));
    Some(tip)
}

/// A chamfer's angle: its arc from the first face to the cut, the cut, and the grip on it that
/// turns the angle. Where its value goes beside.
#[allow(clippy::too_many_arguments)]
fn turn(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    frame: &AngleFrame,
    angle: f64,
    pulls: bool,
    rests: bool,
    text: &mut String,
    obstacles: &mut Vec<egui::Rect>,
) -> Option<Pos2> {
    let radius = crate::gizmo::ring_radius(proj, frame.centre)?;
    let at = |angle: f64| proj.to_screen(frame.point(radius, angle));
    let ink = Tokens::get().manipulator;
    let arc: Vec<Pos2> = (0..=ARC_PIECES).filter_map(|i| at(angle * f64::from(i) / f64::from(ARC_PIECES))).collect();
    painter.add(egui::Shape::line(arc, Stroke::new(1.5, ink)));
    let (centre, end) = (proj.to_screen(frame.centre)?, at(angle)?);
    painter.extend(crate::ui_kit::dashed_line(&[centre, end], painter.clip_rect(), Stroke::new(1.2, ink), 5.0, 3.0));
    if !pulls {
        return Some(end);
    }
    let free = crate::tool_modifiers::manipulator_free();
    let step = if free { LEAST_FREE_ANGLE } else { ANGLE_STEP };
    // The last step short of where the chamfer would run along the second face.
    let most = ((frame.limit.to_degrees() / step).ceil() - 1.0) * step;
    let mut turned = text.clone();
    let grip = super::rotation_handle(
        ui,
        painter,
        proj,
        frame.centre,
        frame.zero,
        frame.side,
        frame.axis,
        radius,
        angle,
        1.0,
        0.0,
        (step.to_radians(), most.max(step).to_radians()),
        ANGLE,
        crate::dialogs_move::Increments::Automatic,
        &mut turned,
    )?;
    obstacles.push(egui::Rect::from_center_size(grip, egui::Vec2::splat(TURN_GRIP)));
    // A press that has not moved keeps the angle typed, though it is no whole step.
    let moved = ui.input(|i| i.pointer.total_drag_delta()).is_some_and(|by| by != egui::Vec2::ZERO);
    if crate::motion::primary_dragging(ui.ctx(), Field::Angle.id()) && moved && !rests {
        crate::tool_modifiers::set_manipulator_dragging(true);
        *text = turned;
        // The arc and the box follow in the same frame as the arrows do.
        ui.ctx().request_repaint();
    }
    Some(grip)
}

fn place_id(k: usize) -> Id {
    Id::unique(("sc_blend_place", k))
}

/// The diamonds behind the middle radii's arrows, which slide them along the edge between their
/// neighbours. The one pulled, if any.
#[allow(clippy::too_many_arguments)]
fn slide_places(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    line: &BlendLine,
    handles: &[Handle],
    shown: &[Field],
    obstacles: &mut Vec<egui::Rect>,
) -> Option<usize> {
    let t = Tokens::get();
    let places: Vec<f64> = mid_points(&d.extra).into_iter().map(|(t, _)| t).collect();
    let mut screen: Option<Vec<(f64, Option<Pos2>)>> = None;
    let mut slid = None;
    for handle in handles.iter().filter(|h| shown.contains(&h.field)) {
        let (Field::Mid(k), Shape::Arrow { base, dir, .. }) = (handle.field, &handle.shape) else { continue };
        let now = text(d, handle.field).and_then(|text| value(&app.session.doc, &text, ValueKind::Length)).unwrap_or(0.0);
        let least = super::least_arrow(proj, app.cam.half_height(), 0.0);
        let (tail, head) = super::arrow_ends(*base, *dir, now, least, true);
        let (Some(foot), Some(tail), Some(head)) = (proj.to_screen(*base), proj.to_screen(tail), proj.to_screen(head)) else { continue };
        let mut at = Pos2::from(behind(tail.into(), head.into(), PLACE_BEHIND));
        let id = place_id(k);
        let r = crate::motion::handle(ui, egui::Rect::from_center_size(at, vec2(PLACE_GRIP, PLACE_GRIP)), id, egui::Sense::DRAG);
        let grab = id.with("grab");
        if r.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin()).or(r.interact_pointer_pos())
        {
            ui.data_mut(|m| m.insert_temp(grab, press - foot));
        }
        if r.dragged() && !d.drag_undo.rests() {
            slid = Some(k);
            d.drag_undo.pulls();
            crate::tool_modifiers::set_manipulator_dragging(true);
            let moved = ui.input(|i| i.pointer.total_drag_delta()).is_some_and(|by| by != egui::Vec2::ZERO);
            let held: egui::Vec2 = ui.data(|m| m.get_temp(grab)).unwrap_or_default();
            let screen = screen.get_or_insert_with(|| {
                let at = |i: u32| f64::from(i) / f64::from(LINE_PIECES);
                (0..=LINE_PIECES).map(|i| (at(i), line.at(at(i)).and_then(|(_, p)| proj.to_screen(p)))).collect()
            });
            if moved
                && let Some(pointer) = r.interact_pointer_pos()
                && let Some(to) = super::path_position_near(screen, pointer - held)
                && let Some((least, most)) = slide_range(&places, k, PLACE_STEP)
            {
                let step = if crate::tool_modifiers::manipulator_free() { 1e-5 } else { PLACE_STEP };
                let to = ((to / step).round() * step).clamp(least, most);
                // Rounded again: the steps and the neighbours are sums of hundredths.
                let to = (to * 1e6).round() / 1e6;
                set_mid(d, k, 0, json!(to));
                if let Some(moved) = line.at(to).and_then(|(_, p)| proj.to_screen(p)) {
                    at += moved - foot;
                }
            }
        }
        crate::scenario::publish_handle(&format!("blend_place{k}"), at);
        let hot = r.hovered() || r.dragged();
        let ink = if hot { t.accent } else { t.manipulator };
        let half = if hot { 7.0 } else { 5.5 };
        let corners = [vec2(0.0, -half), vec2(half, 0.0), vec2(0.0, half), vec2(-half, 0.0)].map(|by| at + by);
        painter.add(egui::Shape::convex_polygon(corners.to_vec(), t.overlay, Stroke::new(2.0, ink)));
        obstacles.push(egui::Rect::from_center_size(at, vec2(PLACE_GRIP, PLACE_GRIP)));
        if hot {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            let place = mid_points(&d.extra).get(k).map(|(t, _)| format!("{t:.5}")).unwrap_or_default();
            let place = place.trim_end_matches('0').trim_end_matches('.');
            let tag = tag(painter, "Position", place);
            let area = egui::Rect::from_min_size(at + vec2(-0.5 * tag.size().x, 12.0), tag.size());
            paint_tag(painter, area, tag);
            obstacles.push(area);
        }
    }
    slid
}

fn tag(painter: &egui::Painter, label: &str, value: &str) -> Arc<egui::Galley> {
    let t = Tokens::get();
    let text = format!("{} {value}", solidcraft_ui_text::tr_label(label));
    painter.layout_no_wrap(text, egui::FontId::proportional(t.font_caption), t.text)
}

fn paint_tag(painter: &egui::Painter, at: egui::Rect, tag: Arc<egui::Galley>) {
    let t = Tokens::get();
    painter.rect_filled(at.expand2(vec2(4.0, 2.0)), 3.0, t.panel);
    painter.galley(at.min, tag, t.text);
}

/// The value box beside the handle pulled last (the first one until then), and beside each other
/// handle its value with its name, where there is room that covers no handle.
#[allow(clippy::too_many_arguments)]
fn values(
    app: &SolveApp,
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    proj: &Proj,
    d: &mut Dialog,
    drawn: &[Drawn],
    editing: Option<Field>,
    obstacles: &[egui::Rect],
    select_all: bool,
) {
    let Some(main) = drawn.iter().find(|h| Some(h.field) == editing).or(drawn.first()) else { return };
    let Some(mut shown) = text(d, main.field) else { return };
    let before = shown.clone();
    let place = BoxPlace { handle_obstacles: obstacles, ..super::box_place(app, proj) };
    let area = Id::unique("sc_canvas_area");
    let size = super::box_size(ui, area, main.label, None);
    let beside = |at: Pos2| if proj.rect.contains(at) { at + vec2(14.0, -12.0) } else { proj.rect.center() };
    let rect = super::clear_of_dialog(super::rect_at(beside(main.at), egui::Align2::LEFT_TOP, size), place);
    let at = crate::place_gizmo::yield_box(ui, main.at, rect.min);
    super::value_box_noted(ui, main.label, &mut shown, at, select_all, "", None, BoxPlace { dialog: None, ..place });
    if shown != before {
        set_text(d, main.field, shown);
    }
    if !super::boxes_shown(ui.ctx()) || !super::TOOL_WINDOW.get() {
        return;
    }
    let mut taken = obstacles.to_vec();
    taken.push(ui.ctx().memory(|m| m.area_rect(area)).unwrap_or(rect));
    taken.extend(app.viewport.dialog_rect);
    for other in drawn.iter().filter(|h| h.field != main.field) {
        let Some(text) = text(d, other.field) else { continue };
        let tag = tag(painter, other.label, text.trim());
        let size = tag.size();
        // Right above, right below, left above, left below; then the same further off.
        let sides = TAG_OFF.into_iter().flat_map(|off| {
            [vec2(TAG_ASIDE, -off - size.y), vec2(TAG_ASIDE, off), vec2(-TAG_ASIDE - size.x, -off - size.y), vec2(-TAG_ASIDE - size.x, off)]
        });
        let mut sides = sides.map(|by| egui::Rect::from_min_size(other.at + by, size).expand(4.0));
        let spot = sides.find(|spot| proj.rect.contains_rect(*spot) && !taken.iter().any(|t| t.intersects(*spot)));
        if let Some(spot) = spot {
            taken.push(spot);
            paint_tag(painter, spot.shrink(4.0), tag);
        }
    }
}
