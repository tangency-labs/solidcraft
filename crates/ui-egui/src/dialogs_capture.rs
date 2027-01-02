//! Edit dialog for captured occurrence positions and joints (`FeatureKind::CapturePosition`).
use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind, shown_expr},
    gizmo::{self, Change, Drag, Triad},
    selection::SelInput,
};
use cad_values::Vec3;
use serde_json::{Map, Value, json};
use solidcraft_engine::doc::{
    CapturedJoint, CapturedOccurrenceMove, Document, Expr, Mat, MoveSpace, apply_point, apply_vector, expr::Kind as ValueKind, joints::JointKind,
    mat_inverse, mat_mul, rigid,
};
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::geom::prelude::*;
use solidcraft_ui_intent::form::Quantity;
use solidcraft_ui_text::tr_by_id;
use std::collections::BTreeMap;

/// Editable draft for one [`CapturedOccurrenceMove`] inside a `CapturePosition` timeline feature.
#[derive(Clone, Debug)]
pub struct CaptureMoveDraft {
    card: String,
    pub occurrence: u64,
    pub label: String,
    /// `0` = Local, `1` = World.
    pub space: usize,
    pub x: String,
    pub y: String,
    pub z: String,
    pub has_origin: bool,
    pub ox: String,
    pub oy: String,
    pub oz: String,
    pub rotate_axis: Option<[f64; 3]>,
    pub angle: Option<String>,
    /// Preserved verbatim for moves captured from `matrix`, `to`, `to_matrix`, `align`, or `drag`.
    pub rotation: Option<Mat>,
    /// Preserved verbatim for nested occurrences moved in `MoveSpace::World`.
    pub path: Option<Vec<u64>>,
}

/// Editable draft for one [`CapturedJoint`] inside a `CapturePosition` timeline feature.
#[derive(Clone, Debug)]
pub struct CaptureJointDraft {
    card: String,
    pub joint: u64,
    pub name: String,
    pub kind: JointKind,
    pub is_angle: Vec<bool>,
    pub dof_labels: Vec<&'static str>,
    pub dofs: Vec<String>,
    pub initial_dofs: Vec<String>,
    pub raw_values: Vec<f64>,
    pub raw_exprs: Vec<Option<String>>,
}

/// Dialog state for editing a `FeatureKind::CapturePosition` feature (`Kind::CapturePosition`).
#[derive(Clone, Debug)]
pub struct CapturePosition {
    pub moves: Vec<CaptureMoveDraft>,
    pub joints: Vec<CaptureJointDraft>,
    /// Which of `moves` the handles in the view drag.
    pub handles: usize,
    /// The move as it was when the handle drag in progress began.
    drag: Option<DragStart>,
}

/// What a handle drag is measured from.
#[derive(Clone, Debug)]
struct DragStart {
    index: usize,
    draft: CaptureMoveDraft,
    frame: Mat,
    /// The point a ring turns the part about.
    pivot: Vec3,
}

/// The egui id of the handles' drag.
pub(crate) const TRIAD_ID: &str = "sc_capture_triad";

fn dof_label(name: &str) -> &'static str {
    match name {
        "angle" => "ui.angle",
        "distance" => "ui.distance",
        "slide" => "ui.capture_position.slide",
        "x" => "X",
        "y" => "Y",
        "z" => "Z",
        "yaw" => "ui.view_angles_yaw",
        "pitch" => "ui.view_angles_pitch",
        "roll" => "ui.view_angles_roll",
        "turn" => "ui.capture_position.turn",
        "spin" => "ui.capture_position.spin",
        _ => "Value",
    }
}

/// A capture may contain successive moves of the same occurrence. Only repeated references
/// need an occurrence number within their own identity, irrespective of other moves' positions.
fn capture_card(base: String, seen: &mut BTreeMap<String, usize>) -> String {
    let count = seen.entry(base.clone()).or_default();
    *count += 1;
    if *count == 1 { base } else { format!("{base}#{}", *count) }
}

/// Build the edit dialog state for a `CapturePosition` feature, or `None` if nothing is editable.
pub fn for_feature(doc: &Document, moves: &[CapturedOccurrenceMove], joints: &[CapturedJoint]) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let base_names: Vec<String> = moves
        .iter()
        .map(|m| doc.occurrences.iter().find(|o| o.id == m.occurrence).map_or_else(|| format!("Occurrence {}", m.occurrence), |o| o.name.clone()))
        .collect();
    let mut name_counts: BTreeMap<&str, usize> = BTreeMap::new();
    for name in &base_names {
        *name_counts.entry(name.as_str()).or_insert(0) += 1;
    }
    let mut name_seen: BTreeMap<&str, usize> = BTreeMap::new();
    let mut seen = BTreeMap::new();
    let mut move_drafts = Vec::with_capacity(moves.len());
    for (m, base_name) in moves.iter().zip(&base_names) {
        let label = if name_counts.get(base_name.as_str()).copied().unwrap_or(1) > 1 {
            let idx = name_seen.entry(base_name.as_str()).or_insert(0);
            *idx += 1;
            format!("{base_name} #{idx}")
        } else {
            base_name.clone()
        };
        let x = shown_expr(&m.translate[0], ValueKind::Length);
        let y = shown_expr(&m.translate[1], ValueKind::Length);
        let z = shown_expr(&m.translate[2], ValueKind::Length);
        let (has_origin, ox, oy, oz, rotate_axis, angle, rotation) = if m.rotation.is_some() {
            (false, String::new(), String::new(), String::new(), None, None, m.rotation)
        } else {
            let (has_origin, ox, oy, oz) = match &m.origin {
                Some(o) => (true, shown_expr(&o[0], ValueKind::Length), shown_expr(&o[1], ValueKind::Length), shown_expr(&o[2], ValueKind::Length)),
                None => (false, "0 mm".into(), "0 mm".into(), "0 mm".into()),
            };
            (has_origin, ox, oy, oz, m.rotate_axis, m.angle.as_ref().map(|a| shown_expr(a, ValueKind::Angle)), None)
        };
        let base = match &m.path {
            Some(path) => format!("occurrence:{}:{path:?}", m.occurrence),
            None => format!("occurrence:{}", m.occurrence),
        };
        move_drafts.push(CaptureMoveDraft {
            card: capture_card(base, &mut seen),
            occurrence: m.occurrence,
            label,
            space: usize::from(m.space == MoveSpace::World),
            x,
            y,
            z,
            has_origin,
            ox,
            oy,
            oz,
            rotate_axis,
            angle,
            rotation,
            path: m.path.clone(),
        });
    }

    let mut joint_drafts = Vec::with_capacity(joints.len());
    for cj in joints {
        let Some(dj) = doc.assembly.joints.iter().find(|j| j.id == cj.joint && j.kind != JointKind::Rigid) else {
            continue;
        };
        let dof_names = dj.kind.dofs();
        let dof_count = dof_names.len().max(cj.values.len()).max(cj.exprs.len()).min(64);
        let mut is_angle = Vec::with_capacity(dof_count);
        let mut dof_labels = Vec::with_capacity(dof_count);
        let mut dofs = Vec::with_capacity(dof_count);
        for i in 0..dof_count {
            let angle = dj.kind.is_angle(i);
            is_angle.push(angle);
            dof_labels.push(dof_label(dof_names.get(i).copied().unwrap_or("value")));
            let shown = if let Some(expr) = cj.exprs.get(i).and_then(|e| e.as_deref()) {
                shown_expr(expr, if angle { ValueKind::Angle } else { ValueKind::Length })
            } else {
                let v = cj.values.get(i).copied().unwrap_or(0.0);
                if angle { crate::dialogs_assembly::num(v.to_degrees(), "deg") } else { crate::length_input::model(doc, v) }
            };
            dofs.push(shown);
        }
        joint_drafts.push(CaptureJointDraft {
            joint: cj.joint,
            name: dj.name.clone(),
            kind: dj.kind,
            card: capture_card(format!("joint:{}", cj.joint), &mut seen),
            is_angle,
            dof_labels,
            initial_dofs: dofs.clone(),
            dofs,
            raw_values: cj.values.clone(),
            raw_exprs: cj.exprs.clone(),
        });
    }

    if move_drafts.is_empty() && joint_drafts.is_empty() {
        return None;
    }
    Some((Kind::CapturePosition(CapturePosition { moves: move_drafts, joints: joint_drafts, handles: 0, drag: None }), Vec::new(), Map::new()))
}

/// Submit occurrence moves and joint degrees of freedom together, including collapsed cards.
pub(crate) fn fields(c: &mut CapturePosition, body: &mut impl ToolBody) {
    let axes: Vec<_> = c.moves.iter().map(|m| m.rotate_axis.map(|[x, y, z]| format!("{x:.4}, {y:.4}, {z:.4}"))).collect();
    let titles: Vec<_> = c.joints.iter().map(|j| crate::dialogs_assembly::joint_choice(&j.name, j.kind)).collect();
    let ids: Vec<_> = (0..c.joints.iter().map(|j| j.dofs.len()).max().unwrap_or_default()).map(|i| format!("dof:{i}")).collect();
    let labels: Vec<String> = c.moves.iter().map(|m| m.label.clone()).collect();
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let mut cards = Vec::with_capacity(c.moves.len() + 2);
    if labels.len() > 1 {
        cards.push(Field::choice("capture_handles", tr!("ui.capture_position.handles_on"), &mut c.handles, &labels));
    }
    let has_move_angle = c.moves.iter().any(|m| m.angle.is_some() && m.rotation.is_none());
    let only_joints = c.moves.is_empty();
    for (index, (m, axis)) in c.moves.iter_mut().zip(&axes).enumerate() {
        let mut fields = vec![
            Field::choice(
                "capture_move_space",
                tr!("ui.capture_position.space"),
                &mut m.space,
                &["ui.capture_position.local", "ui.capture_position.world"],
            ),
            Field::expr("m_x", tr!("ui.x_distance"), &mut m.x, "").with_quantity(Quantity::Length),
            Field::expr("m_y", tr!("ui.y_distance"), &mut m.y, "").with_quantity(Quantity::Length),
            Field::expr("m_z", tr_by_id("Z Distance"), &mut m.z, "").with_quantity(Quantity::Length),
        ];
        if m.rotation.is_some() {
            fields.push(Field::hint("capture_rot", tr!("ui.capture_position.rotation_preserved")));
        } else {
            if let Some(angle) = &mut m.angle {
                fields.push(Field::expr("angle", tr!("ui.angle"), angle, "").with_quantity(Quantity::Angle));
            }
            if m.has_origin {
                fields.push(Field::section(
                    "capture_origin",
                    tr!("ui.origin"),
                    false,
                    vec![
                        Field::expr("m_ox", tr!("ui.capture_position.origin_x"), &mut m.ox, "").with_quantity(Quantity::Length),
                        Field::expr("m_oy", tr!("ui.capture_position.origin_y"), &mut m.oy, "").with_quantity(Quantity::Length),
                        Field::expr("m_oz", tr!("ui.capture_position.origin_z"), &mut m.oz, "").with_quantity(Quantity::Length),
                    ],
                ));
            }
            if let Some(axis) = axis {
                fields.push(Field::value("axis", tr!("ui.axis"), axis));
            }
        }
        cards.push(Field::reference_card(&m.card, &m.label, "component", index == 0, fields));
    }
    if !c.joints.is_empty() {
        let mut joints = Vec::with_capacity(c.joints.len());
        for (index, (j, title)) in c.joints.iter_mut().zip(&titles).enumerate() {
            let fields = j
                .dofs
                .iter_mut()
                .zip(&ids)
                .enumerate()
                .map(|(i, (value, id))| {
                    let key = j.dof_labels.get(i).copied().unwrap_or("Value");
                    let dimension = if j.is_angle.get(i) == Some(&true) { Quantity::Angle } else { Quantity::Length };
                    let field = Field::expr(id, tr_by_id(key), value, "").with_quantity(dimension);
                    if has_move_angle && key == "ui.angle" { field.target("dialog:joint:Angle") } else { field }
                })
                .collect();
            joints.push(Field::reference_card(&j.card, title, "joint", index == 0, fields));
        }
        cards.push(Field::section("capture_joints", tr!("ui.joints"), only_joints, joints));
    }
    body.fields(cards);
}

/// The move as numbers, as its fields read now. `None` when a field does not evaluate.
fn evaluated(app: &SolveApp, m: &CaptureMoveDraft) -> Option<CapturedOccurrenceMove> {
    let value = |text: &str, kind: ValueKind| crate::length_input::eval_or_zero(&app.session.doc, text, kind).ok().filter(|v: &f64| v.is_finite());
    let point = |x: &str, y: &str, z: &str| -> Option<[Expr; 3]> {
        let mm = |text: &str| Some(Expr::new(format!("{} mm", value(text, ValueKind::Length)?)));
        Some([mm(x)?, mm(y)?, mm(z)?])
    };
    Some(CapturedOccurrenceMove {
        occurrence: m.occurrence,
        space: if m.space == 1 { MoveSpace::World } else { MoveSpace::Local },
        translate: point(&m.x, &m.y, &m.z)?,
        origin: if m.has_origin { Some(point(&m.ox, &m.oy, &m.oz)?) } else { None },
        rotate_axis: m.rotate_axis,
        angle: match &m.angle {
            Some(angle) => Some(Expr::new(format!("{} deg", value(angle, ValueKind::Angle)?.to_degrees()))),
            None => None,
        },
        rotation: m.rotation,
        path: m.path.clone(),
    })
}

/// Where the handles go for a captured move.
struct Placed {
    index: usize,
    /// The frame the move acts in.
    frame: Mat,
    /// The part's centre where the feature puts it.
    center: Vec3,
    /// The point a ring turns the part about, in the world before any later world move of a part
    /// inside that `frame` leaves out. The part's centre when there is none.
    pivot: Vec3,
}

/// The frame the move with the handles acts in, and its part's centre where the feature puts it.
/// `None` when its part has no bodies, or joints or a rigid group hold it: they place it, not
/// the captured move.
fn placed(app: &SolveApp, d: &Dialog) -> Option<Placed> {
    let (Kind::CapturePosition(c), Some((feature, _))) = (&d.kind, d.editing) else { return None };
    let index = c.handles;
    let m = c.moves.get(index)?;
    let path = m.path.clone().unwrap_or_else(|| crate::dialogs_move::first_path(app, m.occurrence));
    if path.is_empty() || !matches!(crate::dialogs_move::constraint_of(app, vec![path.clone()]), crate::dialogs_move::MoveConstraint::Free) {
        return None;
    }
    let moves: Vec<CapturedOccurrenceMove> = c.moves.iter().map(|m| evaluated(app, m)).collect::<Option<_>>()?;
    let doc = &app.session.doc;
    // The fields are numbers by now, so no parameters are needed to read them.
    let step = doc.captured_move_frame(&BTreeMap::new(), &moves, index).ok()??;
    // This runs every frame: place the box rather than every body of the earlier model.
    let st = app.session.model.state_before(feature);
    let mut bodies = Vec::new();
    for (_, source, _, at, m) in doc.body_frames_with_source(&st) {
        if !at.starts_with(&path) {
            continue;
        }
        let Some(b) = st.body(&source).map(|b| b.mesh().bounds()) else { continue };
        // Along the body's own path: the step can move a part inside this one too.
        bodies.push((b, mat_mul(&step.carried(&at)?, &m), step.frame_at(&at)?));
    }
    // A later world move of a part inside changes the frame for its bodies. When all of the bodies
    // have one frame the handles take it; otherwise they take the move's own.
    let (_, _, first) = bodies.first()?;
    let same = |f: &Mat| f.iter().flatten().zip(first.iter().flatten()).all(|(a, b)| (a - b).abs() <= 1e-6);
    let frame = if bodies.iter().all(|(_, _, f)| same(f)) { *first } else { step.frame };
    let mut bounds = Aabb3::EMPTY;
    let mut turned = Aabb3::EMPTY;
    for (b, m, own) in &bodies {
        // Where the body is for a turn in `frame`: a later world move that `frame` leaves out is
        // added to the turn afterwards.
        let for_turn = mat_mul(&mat_mul(&frame, &mat_inverse(own)?), m);
        for x in [b.min.x, b.max.x] {
            for y in [b.min.y, b.max.y] {
                for z in [b.min.z, b.max.z] {
                    let corner = Vec3::new(x, y, z);
                    bounds.add(apply_point(m, corner));
                    turned.add(apply_point(&for_turn, corner));
                }
            }
        }
    }
    (!bounds.is_empty()).then(|| Placed { index, frame, center: bounds.center(), pivot: turned.center() })
}

/// Move/Copy's handles for the captured move chosen in the form, on its part where the feature
/// puts it. They lie along the axes the move's X, Y and Z distances are measured on.
pub(crate) fn triad(app: &SolveApp, d: &Dialog) -> Option<Triad> {
    let Placed { frame, center, .. } = placed(app, d)?;
    // The frame is made of placements, which only turn and shift: its axes are unit length.
    Some(Triad { frame: [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| apply_vector(&frame, axis)), ..Triad::world(center, true, true) })
}

/// Write a handle drag into the move's fields. Everything is worked out from the move as it was
/// when the drag began, so a drag back to its start leaves the fields as they were.
pub(crate) fn drag(app: &SolveApp, d: &mut Dialog, g: Drag, grid_ctx: solidcraft_engine::view::GridDrawContext) {
    let start = if g.started { placed(app, d) } else { None };
    let Kind::CapturePosition(c) = &mut d.kind else { return };
    // With no start, this is the rest of a drag that began in an editor since closed.
    if g.started {
        c.drag = start.and_then(|p| Some(DragStart { index: p.index, draft: c.moves.get(p.index)?.clone(), frame: p.frame, pivot: p.pivot }));
    }
    let Some(start) = &c.drag else { return };
    let edited = match g.change {
        Change::Translate(by) => translated(app, start, g.handle, by, grid_ctx),
        Change::Rotate { axis, angle } => turned(app, start, axis.min(2), angle),
    };
    if let (Some(edited), Some(slot)) = (edited, c.moves.get_mut(start.index)) {
        *slot = edited;
    }
    if g.done {
        c.drag = None;
    }
}

/// End the drag in progress where it is: the handles are gone, so its release never comes.
pub(crate) fn end_drag(d: &mut Dialog) {
    if let Kind::CapturePosition(c) = &mut d.kind {
        c.drag = None;
    }
}

/// The move at the start of a drag, taken `by` further in the world. An axis the handle does not
/// move keeps its text, expressions included.
fn translated(
    app: &SolveApp,
    start: &DragStart,
    handle: gizmo::Handle,
    by: Vec3,
    grid_ctx: solidcraft_engine::view::GridDrawContext,
) -> Option<CaptureMoveDraft> {
    let doc = &app.session.doc;
    let by = apply_vector(&mat_inverse(&start.frame)?, by);
    let mut m = start.draft.clone();
    for (i, (text, by)) in [&mut m.x, &mut m.y, &mut m.z].into_iter().zip([by.x, by.y, by.z]).enumerate() {
        if !crate::canvas::handle_moves_axis(handle, i) || by.abs() < 1e-9 {
            continue;
        }
        let to = crate::length_input::eval_or_zero(doc, text, ValueKind::Length).ok()? + by;
        *text = if crate::tool_modifiers::manipulator_free() {
            crate::length_input::model(doc, to)
        } else {
            crate::canvas::format_len_triad_drag(doc, to, crate::canvas::snap_step(app.cam.half_height(), grid_ctx), app.preferences.length_decimals)
        };
    }
    Some(m)
}

/// The move at the start of a drag, with its part turned `by` more about its centre and the ring's
/// axis. A move that did not turn starts turning about that centre. One that turns about the same
/// axis adds to its angle; about another axis, its axis and angle become the two turns' together.
fn turned(app: &SolveApp, start: &DragStart, ring: usize, by: f64) -> Option<CaptureMoveDraft> {
    let mut m = start.draft.clone();
    if by == 0.0 {
        return Some(m);
    }
    let doc = &app.session.doc;
    let from = evaluated(app, &m)?.eval_delta(&BTreeMap::new()).ok()?;
    let center = apply_point(&mat_inverse(&start.frame)?, start.pivot);
    let about = [Vec3::X, Vec3::Y, Vec3::Z].get(ring).copied()?;
    let after = |by: f64| mat_mul(&rigid(Vec3::ZERO, center, about, by), &from);
    let length = |text: &str| crate::length_input::eval_or_zero(doc, text, ValueKind::Length).ok();
    let distances = Vec3::new(length(&m.x)?, length(&m.y)?, length(&m.z)?);

    let (to, origin) = if m.rotation.is_some() {
        // A turn kept as a matrix has no angle to show: it turns about the frame's origin.
        let to = after(by);
        let mut turn = to;
        turn[3] = [0.0, 0.0, 0.0, 1.0];
        m.rotation = Some(turn);
        (to, Vec3::ZERO)
    } else {
        let angle = match &m.angle {
            Some(text) => crate::length_input::eval_or_zero(doc, text, ValueKind::Angle).ok()?,
            None => 0.0,
        };
        // The saved axis may be any length: it is the ring's when it has nothing across it.
        let axis = m.rotate_axis.unwrap_or([0.0, 0.0, 1.0]);
        let along = axis.get(ring).copied()?;
        let same_axis = axis.iter().enumerate().all(|(i, v)| i == ring || v.abs() <= 1e-12 * along.abs());
        if angle == 0.0 || same_axis {
            let sign = if angle != 0.0 && along < 0.0 { -1.0 } else { 1.0 };
            // The angle as the field shows it, and the part turned by just that.
            let text = crate::dialogs_move::deg(gizmo::within_turn(angle + sign * by));
            let shown = crate::length_input::eval_or_zero(doc, &text, ValueKind::Angle).ok()?;
            m.angle = Some(text);
            let origin = if angle == 0.0 {
                let origin = center - distances;
                m.rotate_axis = Some(about.into());
                m.has_origin = true;
                [m.ox, m.oy, m.oz] = [origin.x, origin.y, origin.z].map(|v| crate::length_input::model(doc, v));
                origin
            } else {
                saved_origin(&m, length)?
            };
            (after(sign * (shown - angle)), origin)
        } else {
            let to = after(by);
            let (axis, angle) = gizmo::axis_angle(&crate::dialogs_move::rows_of(&to));
            m.rotate_axis = Some(axis.into());
            m.angle = Some(crate::dialogs_move::saved_deg(angle));
            (to, saved_origin(&m, length)?)
        }
    };
    // The distances are how far the point turned about goes.
    let moved = apply_point(&to, origin) - origin;
    for (text, (now, was)) in [&mut m.x, &mut m.y, &mut m.z].into_iter().zip([(moved.x, distances.x), (moved.y, distances.y), (moved.z, distances.z)])
    {
        if (now - was).abs() > 1e-9 {
            *text = crate::length_input::model(doc, now);
        }
    }
    Some(m)
}

/// The point a move turns about: its Origin, or its frame's.
fn saved_origin(m: &CaptureMoveDraft, length: impl Fn(&str) -> Option<f64>) -> Option<Vec3> {
    if m.has_origin { Some(Vec3::new(length(&m.ox)?, length(&m.oy)?, length(&m.oz)?)) } else { Some(Vec3::ZERO) }
}

/// Build the `component.capture_position` command parameters (wrapped in `timeline.redefine` by
/// `dialogs::apply_commands`).
pub fn commands(app: &SolveApp, c: &CapturePosition) -> Result<Vec<(String, Value)>, String> {
    let mut moves = Vec::with_capacity(c.moves.len());
    for m in &c.moves {
        let (x, y, z) = (m.x.trim(), m.y.trim(), m.z.trim());
        if x.is_empty() || y.is_empty() || z.is_empty() {
            return Err("enter X, Y and Z distances".into());
        }
        let mut obj = Map::new();
        obj.insert("occurrence".into(), json!(m.occurrence));
        obj.insert("space".into(), json!(if m.space == 1 { "world" } else { "local" }));
        obj.insert("translate".into(), json!([x, y, z]));
        if let Some(rot) = m.rotation {
            obj.insert("rotation".into(), json!(rot));
        } else {
            if m.has_origin {
                let (ox, oy, oz) = (m.ox.trim(), m.oy.trim(), m.oz.trim());
                if ox.is_empty() || oy.is_empty() || oz.is_empty() {
                    return Err("enter origin X, Y and Z".into());
                }
                obj.insert("origin".into(), json!([ox, oy, oz]));
            }
            if let Some(axis) = m.rotate_axis {
                obj.insert("rotate_axis".into(), json!(axis));
            }
            if let Some(angle) = &m.angle {
                let angle = angle.trim();
                if angle.is_empty() {
                    return Err("enter an angle".into());
                }
                obj.insert("angle".into(), json!(angle));
            }
        }
        if let Some(path) = &m.path {
            obj.insert("path".into(), json!(path));
        }
        moves.push(Value::Object(obj));
    }

    let mut joints = Vec::with_capacity(c.joints.len());
    for j in &c.joints {
        let mut values = Vec::with_capacity(j.dofs.len());
        let mut exprs: Vec<Option<String>> = Vec::with_capacity(j.dofs.len());
        for (i, dof) in j.dofs.iter().enumerate() {
            if j.initial_dofs.get(i).is_some_and(|init| init == dof) {
                values.push(j.raw_values.get(i).copied().unwrap_or(0.0));
                exprs.push(j.raw_exprs.get(i).cloned().flatten());
            } else {
                let text = dof.trim();
                if text.is_empty() {
                    return Err("enter a joint value".into());
                }
                let label = tr_by_id(j.dof_labels.get(i).copied().unwrap_or("Value"));
                crate::length_input::no_definition(text, label)?;
                let kind = if j.is_angle.get(i).copied().unwrap_or(false) { ValueKind::Angle } else { ValueKind::Length };
                let v = app.session.doc.eval(text, kind).map_err(|e| e.to_string())?;
                values.push(v);
                exprs.push(Some(text.to_string()));
            }
        }
        while exprs.last().is_some_and(Option::is_none) {
            exprs.pop();
        }
        joints.push(json!({
            "joint": j.joint,
            "values": values,
            "exprs": exprs,
        }));
    }

    if moves.is_empty() && joints.is_empty() {
        return Err("nothing to capture".into());
    }
    let mut params = Map::new();
    if !moves.is_empty() {
        params.insert("moves".into(), Value::Array(moves));
    }
    if !joints.is_empty() {
        params.insert("joints".into(), Value::Array(joints));
    }
    Ok(vec![("component.capture_position".into(), Value::Object(params))])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;
    use cad_geom::det::DetMath;
    use solidcraft_engine::doc::FeatureKind;

    fn two_part_harness() -> (Harness, u64, u64) {
        let mut h = Harness::new();
        h.app.run("parameters.add", json!({"name": "dx", "expression": "10 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "dy", "expression": "5 mm"})).unwrap();
        let o1 = h.app.run("component.create", json!({"name": "PartA", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BoxA"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let o2 = h.app.run("component.create", json!({"name": "PartB", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BoxB"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        (h, o1, o2)
    }

    fn apply(h: &mut Harness, d: &crate::dialogs::Dialog) {
        for (cmd, params) in crate::dialogs::apply_commands(&h.app, d).unwrap() {
            h.app.run(&cmd, params).unwrap();
        }
    }

    #[test]
    fn single_move_translation_expression_round_trip_preserves_dn_and_rebuilds() {
        let (mut h, o1, _) = two_part_harness();
        h.app.run("occurrence.move", json!({"occurrence": o1, "translate": ["dx", "0", "0"], "capture": false})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();
        let dn_before: Vec<_> = h.app.session.doc.params.iter().filter(|p| p.model).map(|p| p.name.clone()).collect();

        let mut d = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        assert!(format!("{d:?}").contains("CapturePosition"));
        if let Kind::CapturePosition(c) = &mut d.kind {
            assert_eq!(c.moves[0].x, "dx");
            c.moves[0].x = "dx * 2".into();
            c.moves[0].y = "dy".into();
        } else {
            panic!("expected Kind::CapturePosition");
        }
        apply(&mut h, &d);

        let FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert_eq!(moves[0].translate, ["dx * 2", "dy", "0 mm"]);
        assert!(moves[0].angle.is_none(), "pure translation edit must not invent angle");
        let dn_after: Vec<_> = h.app.session.doc.params.iter().filter(|p| p.model).map(|p| p.name.clone()).collect();
        assert_eq!(dn_after, dn_before, "dN parameter names must stay stable");

        h.app.run("parameters.change", json!({"name": "dx", "expression": "15 mm"})).unwrap();
        let b = h.app.session.world_state().unwrap().body("BoxA").unwrap().mesh().bounds();
        assert!((b.min.x - 30.0).abs() < 1e-5 && (b.min.y - 5.0).abs() < 1e-5, "{b:?}");
    }

    #[test]
    fn multi_occurrence_edit_preserves_other_moves() {
        let (mut h, o1, o2) = two_part_harness();
        h.app.run("occurrence.move", json!({"occurrence": o1, "translate": ["dx", "0", "0"], "capture": false})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": o2, "translate": ["0", "dy", "0"], "capture": false})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        let mut d = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        if let Kind::CapturePosition(c) = &mut d.kind {
            assert_eq!(c.moves.len(), 2);
            c.moves[0].x = "25 mm".into();
        } else {
            panic!("expected Kind::CapturePosition");
        }
        apply(&mut h, &d);

        let FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert_eq!(moves.len(), 2);
        assert_eq!(moves[0].translate[0], "25 mm");
        assert_eq!(moves[1].translate[1], "dy");
        let b2 = h.app.session.world_state().unwrap().body("BoxB").unwrap().mesh().bounds();
        assert!((b2.min.y - 5.0).abs() < 1e-5, "{b2:?}");
    }

    #[test]
    fn axis_angle_preserves_origin_and_rotate_axis() {
        let (mut h, o1, _) = two_part_harness();
        h.app.run("parameters.add", json!({"name": "ox", "expression": "5 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "theta", "expression": "90 deg"})).unwrap();
        h.app
            .run(
                "occurrence.move",
                json!({"occurrence": o1, "origin": ["ox", "0 mm", "0 mm"], "axis": [0, 0, 1], "angle": "theta", "capture": false}),
            )
            .unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        let mut d = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        if let Kind::CapturePosition(c) = &mut d.kind {
            assert!(c.moves[0].has_origin);
            assert_eq!(c.moves[0].ox, "ox");
            assert_eq!(c.moves[0].angle.as_deref(), Some("theta"));
            assert_eq!(c.moves[0].rotate_axis, Some([0.0, 0.0, 1.0]));
            c.moves[0].angle = Some("theta * 2".into());
        } else {
            panic!("expected Kind::CapturePosition");
        }
        apply(&mut h, &d);

        let FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert_eq!(moves[0].origin.as_ref().map(|o| o[0].as_str()), Some("ox"));
        assert_eq!(moves[0].rotate_axis, Some([0.0, 0.0, 1.0]));
        assert_eq!(moves[0].angle.as_deref(), Some("theta * 2"));
    }

    #[test]
    fn fallback_rotation_matrix_is_preserved_verbatim() {
        let (mut h, o1, _) = two_part_harness();
        // 90 deg rotation about Z with translation [10, 0, 0] via matrix -> sets rotation: Some(Mat).
        h.app
            .run(
                "occurrence.move",
                json!({"occurrence": o1, "matrix": [[0.0, -1.0, 0.0, 10.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], "capture": false}),
            )
            .unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        let mut d = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        let original_rot = match &mut d.kind {
            Kind::CapturePosition(c) => {
                assert!(c.moves[0].rotation.is_some());
                assert!(!c.moves[0].has_origin && c.moves[0].angle.is_none());
                c.moves[0].x = "20 mm".into();
                c.moves[0].rotation
            }
            _ => panic!("expected Kind::CapturePosition"),
        };
        apply(&mut h, &d);

        let FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert_eq!(moves[0].rotation, original_rot);
        let b = h.app.session.world_state().unwrap().body("BoxA").unwrap().mesh().bounds();
        assert!((b.min.x - 10.0).abs() < 1e-5 && (b.max.x - 20.0).abs() < 1e-5 && (b.max.y - 10.0).abs() < 1e-5, "{b:?}");
    }

    #[test]
    fn captured_joints_preserve_untouched_and_edit_expressions() {
        let (mut h, o1, o2) = two_part_harness();
        h.app.run("parameters.add", json!({"name": "theta", "expression": "90 deg"})).unwrap();
        h.app.run("occurrence.ground", json!({"occurrence": o1, "grounded": true})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": o2, "translate": [20, 0, 0]})).unwrap();
        h.app
            .run(
                "joint.create",
                json!({
                    "type": "revolute",
                    "name": "Hinge",
                    "a": {"face": [10, 5, 5]},
                    "b": {"face": [20, 5, 5]}
                }),
            )
            .unwrap();
        h.app.run("joint.drive", json!({"joint": "Hinge", "value": 45.0})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        let mut d = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        if let Kind::CapturePosition(c) = &mut d.kind {
            assert_eq!(c.joints.len(), 1);
            assert_eq!(c.joints[0].dofs[0], "45 deg");
            // Edit joint DOF to parameter expression.
            c.joints[0].dofs[0] = "theta".into();
        } else {
            panic!("expected Kind::CapturePosition");
        }
        apply(&mut h, &d);

        let FeatureKind::CapturePosition { joints, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert_eq!(joints[0].exprs, vec![Some("theta".into())]);
        assert!((joints[0].values[0] - 90_f64.to_radians()).abs() < 1e-6);

        // Changing theta updates joint pose.
        h.app.run("parameters.change", json!({"name": "theta", "expression": "180 deg"})).unwrap();
        let j = h.app.session.doc.assembly.joints.iter().find(|j| j.name == "Hinge").unwrap();
        assert!((j.values[0] - 180_f64.to_radians()).abs() < 1e-6);
    }

    #[test]
    fn inch_design_preserves_unchanged_mm_and_converts_edited_bare_number() {
        let (mut h, o1, _) = two_part_harness();
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": o1, "translate": ["25.4", "0", "0"], "capture": false})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        let mut d = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        apply(&mut h, &d);
        let b1 = h.app.session.world_state().unwrap().body("BoxA").unwrap().mesh().bounds();
        assert!((b1.min.x - 25.4).abs() < 1e-4 && b1.min.y.abs() < 1e-4, "{b1:?}");

        if let Kind::CapturePosition(c) = &mut d.kind {
            c.moves[0].y = "2".into();
        }
        apply(&mut h, &d);
        let b2 = h.app.session.world_state().unwrap().body("BoxA").unwrap().mesh().bounds();
        assert!((b2.min.x - 25.4).abs() < 1e-4 && (b2.min.y - 50.8).abs() < 1e-4, "{b2:?}");
    }

    #[test]
    fn cancel_restores_marker_and_empty_capture_returns_none() {
        let (mut h, o1, _) = two_part_harness();
        assert!(for_feature(&h.app.session.doc, &[], &[]).is_none());

        h.app.run("occurrence.move", json!({"occurrence": o1, "translate": ["10", "0", "0"], "capture": false})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        assert!(h.app.session.doc.marker.is_none());

        h.app.edit_feature(cp_id);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::CapturePosition(_))));
        assert!(h.app.session.doc.marker.is_some());
        crate::dialogs::cancel(&mut h.app);
        assert!(h.app.dialog.is_none());
        assert!(h.app.session.doc.marker.is_none());
    }

    #[test]
    fn capture_position_renders_rows_via_ui_kit_without_panics() {
        let (mut h, o1, o2) = two_part_harness();
        h.app
            .run("occurrence.move", json!({"occurrence": o1, "origin": ["1", "2", "3"], "axis": [0, 0, 1], "angle": "15 deg", "capture": false}))
            .unwrap();
        h.app
            .run(
                "occurrence.move",
                json!({"occurrence": o2, "matrix": [[0.0, -1.0, 0.0, 5.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]], "capture": false}),
            )
            .unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        h.app.edit_feature(cp_id);
        h.frames(3);
        assert!(crate::scenario::handle_at("dialog:X Distance").is_some());
        assert!(crate::scenario::handle_at("dialog:Y Distance").is_some());
        assert!(crate::scenario::handle_at("dialog:Z Distance").is_some());
        assert!(crate::scenario::handle_at("dialog:Angle").is_some());
        let Kind::CapturePosition(c) = &h.app.dialog.as_ref().unwrap().kind else { panic!() };
        let [(first_id, first_label), (second_id, second_label)]: [(String, String); 2] =
            c.moves.iter().map(|m| (m.card.clone(), m.label.clone())).collect::<Vec<_>>().try_into().unwrap();
        h.call("ui.resize", json!({"width":1600,"height":1200}));
        h.step(&json!({"click":{"handle":format!("dialog:card_header:{second_label}")}})).unwrap();
        h.frames(2);
        for (id, value) in [(&first_id, "11 mm"), (&second_id, "22 mm")] {
            h.step(&json!({"click":{"handle":format!("dialog:reference:{id}/m_x")}})).unwrap();
            h.step(&json!({"key":"A","cmd":true})).unwrap();
            h.step(&json!({"text":value})).unwrap();
        }
        let Kind::CapturePosition(c) = &h.app.dialog.as_ref().unwrap().kind else { panic!() };
        assert_eq!((c.moves[0].x.as_str(), c.moves[1].x.as_str()), ("11 mm", "22 mm"));
        if let Some(path) = std::env::var_os("SOLIDCRAFT_CAPTURE_POSITION_CARDS_EVIDENCE") {
            crate::test_support::capture_tool_panel_with_card(&mut h.app, path, Some(&second_label));
            h.frames(2);
        }
        h.step(&json!({"click":{"handle":format!("dialog:card_header:{first_label}")}})).unwrap();
        h.frames(1);
        assert!(crate::scenario::handle_at(&format!("dialog:reference:{first_id}/m_x")).is_none());
        assert!(crate::scenario::handle_at(&format!("dialog:reference:{second_id}/m_x")).is_some());
    }

    #[test]
    fn duplicate_occurrence_names_across_distinct_ids_are_disambiguated() {
        let (mut h, o1, o2) = two_part_harness();
        for o in &mut h.app.session.doc_mut().occurrences {
            if o.id == o1 || o.id == o2 {
                o.name = "Bracket:1".into();
            }
        }
        let moves = vec![
            CapturedOccurrenceMove {
                occurrence: o1,
                space: MoveSpace::Local,
                translate: ["10 mm".into(), "0 mm".into(), "0 mm".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: None,
                path: None,
            },
            CapturedOccurrenceMove {
                occurrence: o2,
                space: MoveSpace::Local,
                translate: ["20 mm".into(), "0 mm".into(), "0 mm".into()],
                origin: None,
                rotate_axis: None,
                angle: None,
                rotation: None,
                path: None,
            },
        ];
        let (kind, _, _) = for_feature(&h.app.session.doc, &moves, &[]).unwrap();
        let Kind::CapturePosition(c) = kind else { panic!("expected Kind::CapturePosition") };
        assert_eq!(c.moves[0].label, "Bracket:1 #1");
        assert_eq!(c.moves[1].label, "Bracket:1 #2");
    }

    fn mixed_capture() -> (Harness, u64) {
        let (mut h, o1, o2) = two_part_harness();
        h.app.run("occurrence.ground", json!({"occurrence": o1, "grounded": true})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": o2, "translate": [20, 0, 0]})).unwrap();
        h.app
            .run(
                "joint.create",
                json!({
                    "type": "revolute",
                    "name": "Hinge",
                    "a": {"face": [10, 5, 5]},
                    "b": {"face": [20, 5, 5]}
                }),
            )
            .unwrap();
        let o3 = h.app.run("component.create", json!({"name": "PartC", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BoxC"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();

        h.app.run("document.units", json!({"units": "in"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": o3, "translate": [25.4, 0, 0], "capture": false})).unwrap();
        h.app.run("joint.drive", json!({"joint": "Hinge", "value": 45.0})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        (h, cp_id)
    }

    #[test]
    fn complete_body_edits_only_the_chosen_reference_in_a_mixed_capture() {
        use crate::dialogs::tool_body::{Picks, describe};
        use solidcraft_ui_intent::form::Element;

        struct EditJoint {
            visits: usize,
            name: bool,
        }
        impl ToolBody for EditJoint {
            fn picks(&mut self, picks: Picks<'_>) {
                assert!(picks.inputs().is_empty());
            }
            fn fields(&mut self, mut fields: Vec<Field<'_>>) {
                solidcraft_ui_intent::form::validate(&fields).unwrap();
                if let [field] = fields.as_slice() {
                    assert_eq!(field.id, "name");
                    self.name = true;
                    return;
                }
                self.visits += 1;
                let [movement, joints] = fields.as_mut_slice() else { panic!("expected move and joints") };
                assert!(movement.id.starts_with("occurrence:"));
                let x = movement.children().iter().find(|f| f.id == "m_x").unwrap();
                assert!(matches!(x.element, Element::Expression { quantity: Some(Quantity::Length), .. }));
                assert_eq!(joints.id, "capture_joints");
                let Element::Section { expanded: false, children, .. } = &mut joints.element else { panic!("expected folded joint section") };
                let [joint] = children.as_mut_slice() else { panic!("expected one joint") };
                assert!(joint.id.starts_with("joint:"));
                let Element::Reference { children, .. } = &mut joint.element else { panic!("expected settings for a reference") };
                let [dof] = children.as_mut_slice() else { panic!("expected one DOF") };
                assert_eq!(dof.id, "dof:0");
                let Element::Expression { value, quantity: Some(Quantity::Angle), .. } = &mut dof.element else { panic!("expected angle") };
                **value = "60 deg".into();
            }
        }
        let (mut h, feature) = mixed_capture();
        let mut dialog = crate::dialogs::for_feature(&h.app, feature, None).unwrap();
        let params = |dialog: &crate::dialogs::Dialog, app: &SolveApp| {
            let Kind::CapturePosition(c) = &dialog.kind else { panic!("expected Capture Position") };
            commands(app, c).unwrap().remove(0).1
        };
        let before = params(&dialog, &h.app);
        let mut edit = EditJoint { visits: 0, name: false };
        describe(&mut h.app, &mut dialog, &mut edit);
        assert_eq!(edit.visits, 1);
        assert!(edit.name);
        let after = params(&dialog, &h.app);
        assert_eq!(after["moves"], before["moves"]);
        assert_eq!(after["joints"][0]["exprs"][0], "60 deg");
        if let Some(path) = std::env::var_os("SOLIDCRAFT_REVIEW_CAPTURE_POSITION") {
            h.app.home.open = false;
            h.app.dialog = Some(dialog);
            crate::test_support::capture_tool_panel(&mut h.app, path);
        }
    }

    #[test]
    fn inline_param_definition_in_capture_move_creates_param_while_joint_dof_refuses() {
        let (mut h, cp_id) = mixed_capture();
        // 1. Move expression field supports inline definition via timeline.redefine -> Document::define_inline.
        let mut d = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        if let Kind::CapturePosition(c) = &mut d.kind {
            c.moves[0].x = "new_gap = 2".into();
        } else {
            panic!("expected Kind::CapturePosition");
        }
        apply(&mut h, &d);
        let param = h.app.session.doc.param("new_gap").expect("CapturePosition move inline definition creates user parameter");
        assert_eq!((param.expr.as_str(), param.unit.as_str()), ("2 in", "in"));
        let FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert_eq!(moves[0].translate[0], "new_gap");
        let b1 = h.app.session.world_state().unwrap().body("BoxC").unwrap().mesh().bounds();
        assert!((b1.min.x - 50.8).abs() < 1e-4, "{b1:?}");
        h.app.run("parameters.change", json!({"name": "new_gap", "expression": "3 in"})).unwrap();
        let b2 = h.app.session.world_state().unwrap().body("BoxC").unwrap().mesh().bounds();
        assert!((b2.min.x - 76.2).abs() < 1e-4, "{b2:?}");

        // 2. Joint DOF refuses inline definition cleanly because CapturedJoint is not scanned by define_inline.
        let mut d2 = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        if let Kind::CapturePosition(c) = &mut d2.kind {
            c.joints[0].dofs[0] = "j_ang = 30 deg".into();
        }
        let err = crate::dialogs::apply_commands(&h.app, &d2).unwrap_err();
        assert!(err.contains("Parameters") && err.contains("j_ang"), "{err}");
        assert!(h.app.session.doc.param("j_ang").is_none());
    }

    #[test]
    fn real_ui_combos_sections_autocomplete_errors_inline_defs_and_ja_labels() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("parameters.add", json!({"name": "dx_param", "expression": "10 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "ox", "expression": "4 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name": "theta", "expression": "45 deg"})).unwrap();

        let (p_comp, p_occ1) = {
            let c = h.app.run("component.create", json!({"name": "Parent", "grounded": true})).unwrap();
            (c["component"].as_u64().unwrap(), c["occurrence"].as_u64().unwrap())
        };
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BaseBox"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": p_occ1, "axis": [0, 0, 1], "angle": "90 deg", "move_grounded": true})).unwrap();
        let c_occ =
            h.app.run("component.create", json!({"name": "Child", "parent": p_comp, "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4, "body_name": "ChildBox"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let p_occ2 = h.app.run("occurrence.copy", json!({"component": p_comp, "translate": [0, 40, 0]})).unwrap()["occurrence"].as_u64().unwrap();

        let o_free = h.app.run("component.create", json!({"name": "Free", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [20, 0, 0], "body_name": "FreeBox"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();

        let o_cyl = h.app.run("component.create", json!({"name": "CylPart", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 4, "width": 4, "height": 4, "corner": [40, 0, 0], "body_name": "CylBox"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("joint.create", json!({"type": "cylindrical", "name": "CylJoint", "a": {"face": [10, 5, 5]}, "b": {"face": [40, 2, 2]}})).unwrap();
        let _ = (p_occ2, o_cyl);

        // Drive Cylindrical joint and move Child (via Move UI on rotated multi-instance parent) + Free (with origin & angle).
        crate::dialogs_move::open_on_occurrence(&mut h.app, vec![p_occ1, c_occ], false);
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Capture All Positions"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:X Distance"}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "dx_param"})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
        h.frames(2);

        h.app
            .run(
                "occurrence.move",
                json!({"occurrence": o_free, "origin": ["ox", 0, 0], "axis": [0, 0, 1], "angle": "theta", "translate": [0, 0, 0], "capture": false}),
            )
            .unwrap();
        h.app.run("joint.drive", json!({"joint": "CylJoint", "values": [30, 12]})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        // Open CapturePosition dialog and test handles, combos, sections, autocomplete, error banner, and space switch.
        h.app.edit_feature(cp_id);
        h.frames(3);
        assert!(crate::scenario::handle_at("dialog:X Distance").is_some());
        h.call("ui.resize", json!({"width":1600,"height":3200}));
        h.step(&json!({"click":{"handle":"dialog:card_header:Child:1"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:card_header:Free:1"}})).unwrap();
        h.frames(2);
        // Open Origin and Joints sections; verify disambiguated Angle vs joint:Angle handles and Cylindrical Distance handle.
        h.step(&json!({"click": {"handle": "dialog:section:Origin"}})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:section:Joints"}})).unwrap();
        h.frames(2);
        assert!(crate::scenario::handle_at("dialog:Origin X").is_some());
        assert!(crate::scenario::handle_at("dialog:Origin Y").is_some());
        assert!(crate::scenario::handle_at("dialog:Origin Z").is_some());
        assert!(crate::scenario::handle_at("dialog:Angle").is_some());
        assert!(crate::scenario::handle_at("dialog:joint:Angle").is_some());
        assert!(crate::scenario::handle_at("dialog:Distance").is_some());

        // Edit Joint Angle via disambiguated handle without touching Move Angle.
        h.step(&json!({"click": {"handle": "dialog:joint:Angle"}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "60 deg"})).unwrap();
        // Edit Origin X with inline definition + Angle with inline definition.
        h.step(&json!({"click": {"handle": "dialog:Origin X"}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "ox_inline = 12"})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:Angle"}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "ang_inline = 60 deg"})).unwrap();

        // Test error banner on invalid expression, then fix with autocomplete Tab on Child:1 X Distance.
        h.step(&json!({"click":{"handle":"dialog:card_header:Free:1"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:card_header:Child:1"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Space"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:Space:ui.capture_position.local"}})).unwrap();
        h.frames(2);

        h.step(&json!({"click": {"handle": "dialog:X Distance"}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "no_such_param"})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_some(), "invalid expr keeps CapturePosition dialog open with error banner");

        h.step(&json!({"click": {"handle": "dialog:X Distance"}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "dx_"})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("dialog:suggestions").is_some(), "autocomplete popup shown for dx_");
        h.step(&json!({"key": "Tab"})).unwrap();
        h.step(&json!({"click": {"handle": "dialog:OK"}})).unwrap();
        h.frames(2);
        assert!(h.app.dialog.is_none());
        let FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert_eq!(moves[0].space, MoveSpace::Local, "switching Space in UI must persist Local on CapturePosition");
        assert!(h.app.session.doc.param("ox_inline").is_some());
        assert!(h.app.session.doc.param("ang_inline").is_some());

        // Rename parameters referenced by Origin and Angle, verify references update.
        let r1 = h.app.run("parameters.rename", json!({"name": "ox_inline", "new_name": "ox2"})).unwrap();
        let r2 = h.app.run("parameters.rename", json!({"name": "ang_inline", "new_name": "ang2"})).unwrap();
        assert!(r1["references_updated"].as_u64().unwrap() >= 1);
        assert!(r2["references_updated"].as_u64().unwrap() >= 1);

        // Inch-unit joint edit via UI dialog.
        h.app.run("document.units", json!({"units": "in"})).unwrap();
        let mut d_in = crate::dialogs::for_feature(&h.app, cp_id, None).unwrap();
        if let Kind::CapturePosition(c) = &mut d_in.kind {
            c.joints[0].dofs[1] = "2".into();
        }
        apply(&mut h, &d_in);
        let FeatureKind::CapturePosition { joints, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert!((joints[0].values[1] - 50.8).abs() < 1e-4, "{:?}", joints[0].values);

        // Japanese UI label verification (Bug 5): verify translated Origin X/Y/Z, Origin, Axis, Joints, Joint, Angle, Distance, Slide, Turn.
        h.app.preferences.language = "ja".into();
        h.app.edit_feature(cp_id);
        h.frames(3);
        let ja_loc = solidcraft_ui_text::Locale::for_language("ja");
        let origin_section_ja = format!("dialog:section:{}", ja_loc.text("ui.origin"));
        let joints_section_ja = format!("dialog:section:{}", ja_loc.text("ui.joints"));
        if crate::scenario::handle_at("dialog:Angle").is_none() {
            h.step(&json!({"click":{"handle":"dialog:card_header:Free:1"}})).unwrap();
            h.frames(2);
        }
        if crate::scenario::handle_at(&format!("dialog:{}", ja_loc.text("ui.capture_position.origin_x"))).is_none()
            && crate::scenario::handle_at(&origin_section_ja).is_some()
        {
            h.step(&json!({"click": {"handle": origin_section_ja}})).unwrap();
        }
        if crate::scenario::handle_at("dialog:joint:Angle").is_none() && crate::scenario::handle_at(&joints_section_ja).is_some() {
            h.step(&json!({"click": {"handle": joints_section_ja}})).unwrap();
        }
        h.frames(2);
        let output = egui::FullOutput { shapes: h.shapes.clone(), ..Default::default() };
        let texts: Vec<String> = crate::test_support::text_shapes(&output).map(|t| t.galley.text().to_string()).collect();
        for key in [
            "ui.capture_position.origin_x",
            "ui.capture_position.origin_y",
            "ui.capture_position.origin_z",
            "ui.origin",
            "ui.axis",
            "ui.joints",
            "ui.angle",
            "ui.distance",
        ] {
            let expected = ja_loc.text(key);
            assert!(texts.iter().any(|t| t.contains(expected)), "ja UI missing `{key}` ({expected}): {texts:?}");
        }
        for literal in ["Origin X", "Origin Y", "Origin Z", "Origin", "Axis", "Joints", "Joint", "Component"] {
            assert!(!texts.iter().any(|t| t == literal), "untranslated English `{literal}` rendered in ja UI: {texts:?}");
        }
        assert_eq!(ja_loc.text("ui.capture_position.slide"), "スライド");
        assert_eq!(ja_loc.text("ui.capture_position.turn"), "回転");
    }

    #[test]
    fn non_english_angle_ball_dof_and_joint_choice_labels() {
        let (mut h, o1, o2) = two_part_harness();
        h.call("ui.resize", json!({"width":1600,"height":3200}));
        h.app.home.open = false;
        h.app.run("occurrence.ground", json!({"occurrence": o1, "grounded": true})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": o2, "translate": [20, 0, 0]})).unwrap();
        let o3 = h.app.run("component.create", json!({"name": "PartC", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [40, 0, 0], "body_name": "BoxC"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let _ = o3;

        h.app.run("joint.create", json!({"type": "angle", "name": "AngJ", "a": {"face": [10, 5, 5]}, "b": {"face": [20, 5, 5]}})).unwrap();
        h.app.run("joint.create", json!({"type": "ball", "name": "BallJ", "a": {"face": [10, 5, 5]}, "b": {"face": [40, 5, 5]}})).unwrap();
        h.app.run("joint.drive", json!({"joint": "AngJ", "values": [1, 2, 3, 15, 30]})).unwrap();
        h.app.run("joint.drive", json!({"joint": "BallJ", "values": [10, 20, 30]})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();

        for lang in ["ja", "de", "zh"] {
            h.app.preferences.language = lang.into();
            h.frames(1);
            let loc = solidcraft_ui_text::Locale::for_language(lang);
            let ang_choice = format!("AngJ ({})", loc.label("Angle"));
            let ball_choice = format!("BallJ ({})", loc.label("Ball"));

            h.app.edit_feature(cp_id);
            h.frames(3);
            let output_ang = egui::FullOutput { shapes: h.shapes.clone(), ..Default::default() };
            let texts_ang: Vec<String> = crate::test_support::text_shapes(&output_ang).map(|t| t.galley.text().to_string()).collect();

            assert!(texts_ang.iter().any(|t| t == &ang_choice), "{lang} missing localized `{ang_choice}`: {texts_ang:?}");
            assert!(!texts_ang.iter().any(|t| t == "AngJ (Angle)"), "{lang} leaked untranslated `AngJ (Angle)`: {texts_ang:?}");
            assert!(texts_ang.iter().any(|t| t == loc.text("ui.capture_position.spin")), "{lang} missing ui.capture_position.spin: {texts_ang:?}");
            assert!(
                !texts_ang.iter().any(|t| t == loc.text("navbar.spin")),
                "{lang} leaked camera Continuous Orbit navbar.spin ({}) for joint spin: {texts_ang:?}",
                loc.text("navbar.spin")
            );

            if !texts_ang.iter().any(|text| text == loc.text("ui.view_angles_pitch")) {
                h.step(&json!({"click":{"handle":format!("dialog:card_header:{ball_choice}")}})).unwrap();
                h.frames(2);
            }
            let output_ball = egui::FullOutput { shapes: h.shapes.clone(), ..Default::default() };
            let texts_ball: Vec<String> = crate::test_support::text_shapes(&output_ball).map(|t| t.galley.text().to_string()).collect();

            assert!(texts_ball.iter().any(|t| t == &ball_choice), "{lang} missing localized `{ball_choice}`: {texts_ball:?}");
            assert!(!texts_ball.iter().any(|t| t == "BallJ (Ball)"), "{lang} leaked untranslated `BallJ (Ball)`: {texts_ball:?}");
            assert!(texts_ball.iter().any(|t| t == loc.text("ui.view_angles_pitch")), "{lang} missing ui.view_angles_pitch: {texts_ball:?}");
            if loc.text("Pitch") != loc.text("ui.view_angles_pitch") {
                assert!(
                    !texts_ball.iter().any(|t| t == loc.text("Pitch")),
                    "{lang} leaked screw thread pitch ({}) for Ball pitch DOF: {texts_ball:?}",
                    loc.text("Pitch")
                );
            }

            crate::dialogs::cancel(&mut h.app);
            h.frames(1);
        }
    }

    /// #28548: editing a Capture Position rolls the design back to before it, where the part
    /// still sits at its old place. The editor's preview draws the part where the feature puts
    /// it, follows a distance typed before OK, and OK keeps that distance.
    #[test]
    fn editing_previews_the_part_where_the_capture_puts_it() {
        let mut h = Harness::new();
        h.app.home.open = false;
        let o1 = h.app.run("component.create", json!({"name": "PartA", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "BoxA"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": o1, "translate": [30, 0, 0], "capture": false})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();
        h.frames(2);

        h.app.edit_feature(cp_id);
        h.frames_after_preview(3);
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(Kind::CapturePosition(_))));
        assert!(h.app.preview.active && h.app.preview.error.is_none(), "{:?}", h.app.preview.error);
        let b = h.app.preview.bounds;
        assert!((b.min.x - 30.0).abs() < 1e-6 && (b.max.x - 40.0).abs() < 1e-6, "drawn where the capture puts it: {b:?}");

        if let Some(Kind::CapturePosition(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            c.moves[0].x = "50 mm".into();
        }
        h.frames_after_preview(3);
        let b = h.app.preview.bounds;
        assert!((b.min.x - 50.0).abs() < 1e-6 && (b.max.x - 60.0).abs() < 1e-6, "follows the typed distance: {b:?}");

        // Renamed as well: still drawn as a placement on the model the view shows, where hidden
        // parts stay hidden, though nothing is placed in the rolled-back design.
        if let Some(d) = h.app.dialog.as_mut() {
            d.extra.insert("feature_edit_name".into(), json!("Shelf placed"));
        }
        let cmds = crate::dialogs::preview_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert!(cmds.iter().any(|(c, _)| c == "timeline.rename"), "{cmds:?}");
        let shown = crate::dialogs_assembly::world_preview(&h.app.session, &cmds, crate::preview::colors(&h.app));
        assert!(shown.is_some_and(|built| built.is_ok()), "a renamed capture is previewed on the placed model");

        h.frames(2);
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        let FeatureKind::CapturePosition { moves, .. } = &h.app.session.doc.feature(cp_id).unwrap().kind else {
            panic!("expected CapturePosition");
        };
        assert_eq!(moves[0].translate[0], "50 mm");
        let b = h.app.session.world_state().unwrap().body("BoxA").unwrap().mesh().bounds();
        assert!((b.min.x - 50.0).abs() < 1e-5, "{b:?}");
    }

    /// Drags a handle of the triad last drawn, from its grip `from` to `to`.
    fn pull(h: &mut Harness, from: Vec3, to: Vec3) {
        h.step(&json!({"drag": [{"world": [from.x, from.y, from.z]}, {"world": [to.x, to.y, to.z]}], "steps": 12})).unwrap();
        h.frames_after_preview(3);
    }

    fn draft(h: &Harness, i: usize) -> CaptureMoveDraft {
        let Some(Kind::CapturePosition(c)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("no Capture Position open") };
        c.moves[i].clone()
    }

    fn shown_triad(h: &Harness) -> Option<Triad> {
        triad(&h.app, h.app.dialog.as_ref().unwrap())
    }

    fn look_at(h: &mut Harness, target: Vec3) {
        h.app.home.open = false;
        h.app.cam = h.app.cam.looking_from(Vec3::new(1.0, 0.8, 0.6));
        h.app.cam.target = target;
        h.app.cam.distance = 200.0;
    }

    fn turn_ring(h: &mut Harness, ring: usize, by: f64) {
        let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
        let grip = gizmo::ring_grip(&proj, &shown_triad(h).unwrap(), ring).unwrap();
        let name = ["rx", "ry", "rz"][ring];
        let [a, b] = [grip, grip + by].map(|a| gizmo::handle_point(name, Vec3::ZERO, a).unwrap());
        pull(h, a, b);
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        (a - b).len() < 1e-4
    }

    #[test]
    fn editing_shows_move_handles_on_the_placed_part_that_drag_and_turn_it() {
        let (mut h, o1, _) = two_part_harness();
        h.app.run("occurrence.move", json!({"occurrence": o1, "translate": ["dx * 3", "dy", "0"], "capture": false})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();
        look_at(&mut h, Vec3::new(35.0, 10.0, 5.0));
        h.frames(2);
        h.app.edit_feature(cp_id);
        h.frames_after_preview(3);
        let t = shown_triad(&h).expect("handles as Move/Copy shows");
        assert!(t.translate && t.rotate);
        assert!(close(t.center, Vec3::new(35.0, 10.0, 5.0)), "on the part where the capture puts it: {:?}", t.center);

        // The Y arrow changes Y alone: X keeps its expression.
        let from = gizmo::handle_point("y", Vec3::ZERO, 0.0).unwrap();
        pull(&mut h, from, from + Vec3::Y * 12.0);
        let m = draft(&h, 0);
        assert_eq!((m.x.as_str(), m.angle.is_none()), ("dx * 3", true));
        let y = h.app.session.doc.eval(&m.y, ValueKind::Length).unwrap();
        assert!((y - 17.0).abs() < 2.0, "the arrow followed the pointer: {}", m.y);
        assert!(close(shown_triad(&h).unwrap().center, Vec3::new(35.0, y + 5.0, 5.0)));
        assert!((h.app.preview.bounds.max.y - y - 10.0).abs() < 1e-5, "the preview follows: {:?}", h.app.preview.bounds);

        // A ring turns the part about its centre: the centre and the distances stay.
        turn_ring(&mut h, 2, 30.0);
        let m = draft(&h, 0);
        assert_eq!((m.x.as_str(), m.rotate_axis), ("dx * 3", Some([0.0, 0.0, 1.0])));
        let angle = h.app.session.doc.eval(m.angle.as_deref().unwrap(), ValueKind::Angle).unwrap().to_degrees();
        assert!((angle - 30.0).abs() < 6.0, "{angle}");
        assert!(close(shown_triad(&h).unwrap().center, Vec3::new(35.0, y + 5.0, 5.0)));

        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let b = h.app.session.world_state().unwrap().body("BoxA").unwrap().mesh().bounds();
        assert!(close(b.center(), Vec3::new(35.0, y + 5.0, 5.0)), "OK keeps what the handles showed: {b:?}");
        let half = 5.0 * (angle.to_radians().det_cos() + angle.to_radians().det_sin());
        assert!((b.max.x - b.min.x - 2.0 * half).abs() < 1e-4, "turned {angle}: {b:?}");
    }

    /// Rings on a move that already turns: about its own axis, another one, and a kept matrix.
    #[test]
    fn a_ring_turns_an_already_turned_capture_about_the_parts_centre() {
        let (mut h, o1, _) = two_part_harness();
        let matrix = rigid(Vec3::new(20.0, 0.0, 0.0), Vec3::ZERO, Vec3::X, 0.5);
        let mut turn = matrix;
        turn[3] = [0.0, 0.0, 0.0, 1.0];
        for (start, rows) in [
            (json!({"occurrence": o1, "translate": [20, 0, 0], "origin": [0, 0, 0], "rotate_axis": [0, 0, -1], "angle": "40 deg"}), "angle"),
            (json!({"occurrence": o1, "translate": [20, 0, 0], "origin": [3, 0, 0], "rotate_axis": [0, 1, 0], "angle": "40 deg"}), "angle"),
            (json!({"occurrence": o1, "translate": [20, 0, 0], "rotation": turn}), "matrix"),
        ] {
            let cp_id = h.app.run("component.capture_position", json!({"moves": [start]})).unwrap()["feature"].as_u64().unwrap();
            h.app.edit_feature(cp_id);
            let d = h.app.dialog.take().unwrap();
            let Kind::CapturePosition(c) = &d.kind else { panic!("expected Kind::CapturePosition") };
            let Placed { index, frame, center, pivot } = placed(&h.app, &d).unwrap();
            let start = DragStart { index, draft: c.moves[0].clone(), frame, pivot };
            let was = evaluated(&h.app, &start.draft).unwrap().eval_delta(&BTreeMap::new()).unwrap();
            assert_eq!(format!("{:?}", turned(&h.app, &start, 2, 0.0).unwrap()), format!("{:?}", start.draft), "a click changes nothing");
            let by = 25f64.to_radians();
            let m = turned(&h.app, &start, 2, by).unwrap();
            assert_eq!(m.rotation.is_some(), rows == "matrix");
            let got = evaluated(&h.app, &m).unwrap().eval_delta(&BTreeMap::new()).unwrap();
            let want = mat_mul(&rigid(Vec3::ZERO, center, Vec3::Z, by), &was);
            for (a, b) in got.iter().flatten().zip(want.iter().flatten()) {
                assert!((a - b).abs() < 1e-6, "{got:?} != {want:?}");
            }
            h.app.run("edit.undo", json!({})).unwrap();
        }
    }

    /// Two parts captured in one feature: the handles go to the one chosen in the form.
    #[test]
    fn the_form_chooses_which_captured_part_has_the_handles() {
        let (mut h, o1, o2) = two_part_harness();
        h.app.run("occurrence.move", json!({"occurrence": o1, "translate": [30, 0, 0], "capture": false})).unwrap();
        h.app.run("occurrence.move", json!({"occurrence": o2, "translate": [0, 40, 0], "capture": false})).unwrap();
        let cp_id = h.app.run("component.capture_position", json!({})).unwrap()["feature"].as_u64().unwrap();
        look_at(&mut h, Vec3::new(5.0, 45.0, 5.0));
        h.app.edit_feature(cp_id);
        h.frames_after_preview(3);
        assert!(close(shown_triad(&h).unwrap().center, Vec3::new(35.0, 5.0, 5.0)));
        if let Some(Kind::CapturePosition(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            c.handles = 1;
        }
        h.frames_after_preview(3);
        assert!(close(shown_triad(&h).unwrap().center, Vec3::new(5.0, 45.0, 5.0)));
        let from = gizmo::handle_point("x", Vec3::ZERO, 0.0).unwrap();
        pull(&mut h, from, from + Vec3::X * 12.0);
        assert_ne!(draft(&h, 1).x, "0 mm");
        assert!(draft(&h, 0).x.starts_with("30"), "the other part stays: {}", draft(&h, 0).x);
    }

    /// A joint places the part it holds, so a captured move of it has no handles to drag.
    #[test]
    fn a_part_held_by_a_joint_has_no_handles() {
        let (mut h, o1, _) = two_part_harness();
        let cp_id = h.app.run("component.capture_position", json!({"moves": [{"occurrence": o1, "translate": [30, 0, 0]}]})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        h.app.edit_feature(cp_id);
        assert!(shown_triad(&h).is_some());
        h.app.dialog = None;
        h.app.run("timeline.roll_to", json!({"position": "end"})).unwrap();
        h.app
            .run("joint.create", json!({"type": "rigid", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": o1, "point": [0, 0, 0]}}))
            .unwrap();
        h.app.edit_feature(cp_id);
        assert!(shown_triad(&h).is_none());
    }

    /// A drag cut short, by a field that hides the handles, by the dialog closing or by OK computing,
    /// ends there: the handles that come back leave the fields alone until they are pressed again.
    #[test]
    fn a_drag_cut_short_leaves_later_edits_alone() {
        for (closes, computes) in [(false, false), (true, false), (false, true)] {
            let (mut h, o1, _) = two_part_harness();
            let cp_id = h.app.run("component.capture_position", json!({"moves": [{"occurrence": o1, "translate": [30, 0, 0]}]})).unwrap()["feature"]
                .as_u64()
                .unwrap();
            look_at(&mut h, Vec3::new(35.0, 5.0, 5.0));
            h.app.edit_feature(cp_id);
            h.frames_after_preview(3);
            let proj = crate::viewport::projection(&h.app, h.app.viewport.rect.unwrap());
            let grip = gizmo::handle_point("y", Vec3::ZERO, 0.0).unwrap();
            let [from, to] = [0.0, 12.0].map(|by| proj.to_screen(grip + Vec3::Y * by).unwrap());
            let button = |pressed: bool| egui::Event::PointerButton {
                pos: if pressed { from } else { to },
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            h.frame_with(vec![egui::Event::PointerMoved(from)]);
            h.frame_with(vec![button(true)]);
            for i in 1..=6 {
                h.frame_with(vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 6.0))]);
            }
            assert_ne!(draft(&h, 0).y, "0 mm", "the drag is under way");
            let computing = computes.then(|| crate::apply_off_thread_tests::hold_result(&mut h, false));
            if closes {
                h.app.dialog = None;
                h.app.run("timeline.roll_to", json!({"position": "end"})).unwrap();
            } else if !computes && let Some(Kind::CapturePosition(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                c.moves[0].y = "?".into();
            }
            h.frame_with(vec![]);
            h.frame_with(vec![button(false)]);
            // OK that ends with no result fails, and its dialog comes back.
            drop(computing);
            if closes {
                h.app.edit_feature(cp_id);
            }
            if let Some(Kind::CapturePosition(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                c.moves[0].y = "3 mm".into();
            }
            h.frame_with(vec![egui::Event::PointerMoved(to + egui::vec2(9.0, 9.0))]);
            h.frames_after_preview(3);
            assert!(shown_triad(&h).is_some());
            assert_eq!(draft(&h, 0).y, "3 mm", "closes: {closes}, computes: {computes}");
        }
    }

    /// The handles sit on what the step places, with a part inside moved by the same step.
    #[test]
    fn handles_follow_parts_inside_that_the_same_capture_moves() {
        let mut h = Harness::new();
        let outer = h.app.run("component.create", json!({"name": "Outer", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        let inner = h.app.run("component.create", json!({"name": "Inner", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        assert_ne!(h.app.session.doc.occurrences.iter().find(|o| o.id == inner).unwrap().parent, 0, "Inner is in Outer");
        let moves = json!([{"occurrence": outer, "translate": [10, 0, 0]}, {"occurrence": inner, "translate": [100, 0, 0]}]);
        let cp_id = h.app.run("component.capture_position", json!({"moves": moves})).unwrap()["feature"].as_u64().unwrap();
        let placed_at = h.app.session.world_state().unwrap().body("Box").unwrap().mesh().bounds().center();
        assert!(close(placed_at, Vec3::new(115.0, 5.0, 5.0)), "{placed_at:?}");
        h.app.edit_feature(cp_id);
        for handles in [0, 1] {
            if let Some(Kind::CapturePosition(c)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
                c.handles = handles;
            }
            let center = shown_triad(&h).unwrap().center;
            assert!(close(center, placed_at), "move {handles}: {center:?}");
        }
    }

    /// The outer part's handles drag and turn what they are shown on when a part inside is moved in
    /// world space later in the same step, which replays that move on top of the outer one.
    #[test]
    fn handles_move_the_part_inside_that_a_later_world_move_places() {
        for inner_move in [json!({"translate": [100, 0, 0]}), json!({"translate": [40, 0, 0], "rotate_axis": [1, 0, 0], "angle": "90 deg"})] {
            let mut h = Harness::new();
            let outer = h.app.run("component.create", json!({"name": "Outer", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
            let inner = h.app.run("component.create", json!({"name": "Inner", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
            h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"})).unwrap();
            h.app.run("component.activate", json!({"component": "root"})).unwrap();
            let mut later = inner_move.clone();
            later["occurrence"] = json!(inner);
            later["space"] = json!("world");
            let moves = json!([{"occurrence": outer, "translate": [10, 0, 0]}, later]);
            let cp_id = h.app.run("component.capture_position", json!({"moves": moves})).unwrap()["feature"].as_u64().unwrap();
            let center = |h: &Harness| h.app.session.world_state().unwrap().body("Box").unwrap().mesh().bounds().center();
            let placed_at = center(&h);
            look_at(&mut h, placed_at);
            h.app.edit_feature(cp_id);
            h.frames_after_preview(3);
            assert!(close(shown_triad(&h).unwrap().center, placed_at), "{inner_move}");
            turn_ring(&mut h, 2, 30.0);
            assert!(draft(&h, 0).angle.is_some(), "the ring turned the outer part");
            let t = shown_triad(&h).unwrap();
            assert!(close(t.center, placed_at), "{inner_move}: turned about its centre, not to {:?}", t.center);
            let along = t.frame[1];
            let from = gizmo::handle_point("y", Vec3::ZERO, 0.0).unwrap();
            pull(&mut h, from, from + along * 12.0);
            let by = shown_triad(&h).unwrap().center - placed_at;
            assert!(by.len() > 10.0 && close(by, along * by.dot(along)), "{inner_move}: {by:?} along the arrow {along:?}");
            h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
            h.settle();
            assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            assert!(close(center(&h), placed_at + by), "OK keeps what the handles showed");
        }
    }

    /// One part of several is moved in world space later in the step: a ring still turns them all with
    /// the handles staying where they are.
    #[test]
    fn a_ring_keeps_its_centre_when_a_later_world_move_places_one_of_two_bodies() {
        let mut h = Harness::new();
        let cube = |name: &str| json!({"length": 10, "width": 10, "height": 10, "body_name": name});
        let outer = h.app.run("component.create", json!({"name": "Outer", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", cube("OuterBox")).unwrap();
        let inner = h.app.run("component.create", json!({"name": "Inner", "grounded": false})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", cube("InnerBox")).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let moves = json!([{"occurrence": outer, "translate": [10, 0, 0]}, {"occurrence": inner, "space": "world", "translate": [40, 0, 0]}]);
        let cp_id = h.app.run("component.capture_position", json!({"moves": moves})).unwrap()["feature"].as_u64().unwrap();
        let center = Vec3::new(35.0, 5.0, 5.0);
        look_at(&mut h, center);
        h.app.edit_feature(cp_id);
        h.frames_after_preview(3);
        assert!(close(shown_triad(&h).unwrap().center, center), "between the two boxes");
        turn_ring(&mut h, 2, 30.0);
        assert!(draft(&h, 0).angle.is_some(), "the ring turned the outer part");
        let now = shown_triad(&h).unwrap().center;
        assert!(close(now, center), "{now:?}");
    }

    /// Nothing moves a grounded part for its joints, so the captured move places it and has handles.
    #[test]
    fn a_grounded_part_with_a_joint_goes_where_its_handles_put_it() {
        let (mut h, o1, _) = two_part_harness();
        h.app.run("occurrence.ground", json!({"occurrence": o1, "grounded": true})).unwrap();
        h.app
            .run("joint.create", json!({"type": "rigid", "a": {"occurrence": 0, "point": [0, 0, 0]}, "b": {"occurrence": o1, "point": [0, 0, 0]}}))
            .unwrap();
        let cp_id = h.app.run("component.capture_position", json!({"moves": [{"occurrence": o1, "translate": [30, 0, 0]}]})).unwrap()["feature"]
            .as_u64()
            .unwrap();
        look_at(&mut h, Vec3::new(35.0, 5.0, 5.0));
        h.app.edit_feature(cp_id);
        h.frames_after_preview(3);
        let from = gizmo::handle_point("y", Vec3::ZERO, 0.0).unwrap();
        pull(&mut h, from, from + Vec3::Y * 12.0);
        let center = shown_triad(&h).unwrap().center;
        assert!(center.y > 10.0, "{center:?}");
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let b = h.app.session.world_state().unwrap().body("BoxA").unwrap().mesh().bounds();
        assert!(close(b.center(), center), "OK keeps what the handles showed: {b:?} {center:?}");
    }
}
