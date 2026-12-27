//! Rotate Member (`frame.rotate_member`): one frame member turned about its own line. The Angle
//! starts at the picked member's current turn; picking Parallel To works it out from the line with
//! a dry run of the command, and it stays editable. Line 1 and Line 2 work out how far the turned member is
//! moved to touch them, which stays editable too. The view's dial drags the Angle (`canvas`).
use crate::dialogs::tool_body::ToolBody;
use crate::{
    SolveApp,
    dialogs::{Kind, shown_expr},
    selection::{AXES, CURVES, EDGES, PLANAR_FACES, SelInput, items},
    tool_form::Field,
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    Sel, Session,
    doc::{
        FeatureKind, apply_point, apply_vector,
        end_cap::{Member, member_axis, member_pivot, member_profile_x},
        expr::{Expr, Kind as ValueKind, references},
        frame::{member_line_ids, member_moves, member_turns},
    },
    geom::prelude::*,
};
use solidcraft_values::Vec3;

const COMMAND: &str = "frame.rotate_member";

#[derive(Clone, Debug)]
pub struct RotateMember {
    pub angle: String,
    /// How far the member is moved along its profile's x and y.
    pub moves: [String; 2],
    /// The member the Angle was filled in for: picking another shows that one's current turn.
    pub member: Option<Member>,
    /// The last Parallel To dry run: the command's face and line, and the Angle it gave (None:
    /// refused, and OK sends the line so the command says why).
    pub parallel: Option<(Value, Option<String>)>,
    /// The lines the moves were last worked out from.
    pub touching: Option<Touching>,
    /// Editing: the step's id, which the dry run and the member's side leave out as
    /// `timeline.redefine` does.
    pub step: Option<u64>,
}

/// Picked lines to touch and what they put in the move boxes.
#[derive(Clone, Debug)]
pub struct Touching {
    /// The member and its lines ([`touch_key`]).
    key: Value,
    /// The lines in the member's frame ([`touch_lines`]). None: one of them can't be found.
    lines: Option<Vec<(Vec3, Vec3)>>,
    /// The Angle the moves are for.
    angle: String,
    /// Whether the lines gave a move. If not, OK sends them so the command says why.
    gave: bool,
    /// The boxes as they were left: other text in them was typed since, and wins until another line is picked.
    left: [String; 2],
}

impl Default for RotateMember {
    fn default() -> Self {
        Self { angle: "0 deg".into(), moves: unmoved(), member: None, parallel: None, touching: None, step: None }
    }
}

fn unmoved() -> [String; 2] {
    ["0 mm".into(), "0 mm".into()]
}

pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == COMMAND).then(|| {
        let inputs = vec![
            SelInput::new("ui.rotate_member.member", PLANAR_FACES, false),
            // What Plane Through Axis and Point takes as its axis.
            SelInput::new("ui.rotate_member.parallel_to", EDGES | AXES | CURVES, false),
            SelInput::new("ui.rotate_member.line_1", EDGES | AXES | CURVES, false),
            SelInput::new("ui.rotate_member.line_2", EDGES | AXES | CURVES, false),
        ];
        (Kind::RotateMember(RotateMember::default()), inputs)
    })
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, c: &mut RotateMember, inputs: &mut [SelInput]) -> bool {
    sync(app, c, inputs);
    let [across, up] = &mut c.moves;
    host.show([
        Field::expr("angle", tr!(app, "ui.rotate_member.angle"), &mut c.angle, ""),
        Field::expr("move_across", tr!(app, "ui.rotate_member.move_across"), across, ""),
        Field::expr("move_up", tr!(app, "ui.rotate_member.move_up"), up, ""),
    ])
}

/// Brings the Angle up to date with the picks: a newly picked member's current turn, and a newly
/// picked Parallel To line's angle. The moves follow the lines to touch and the Angle, until one is typed over.
/// Editing, the step keeps its member: a pick on another member, or a cleared pick, goes back to a side of the step's.
pub fn sync(app: &SolveApp, c: &mut RotateMember, inputs: &mut [SelInput]) {
    let mut member = picked_body(inputs).and_then(|body| member_of(app, body));
    if c.step.is_some()
        && member != c.member
        && let (Some(m), Some(input)) = (&c.member, inputs.first_mut())
    {
        input.items = side_pick(app, c.step, m).into_iter().collect();
        member = c.member.clone();
    }
    if member != c.member {
        if let Some(m) = &member {
            c.angle = current(app, m).map_or_else(|| "0 deg".into(), |(e, _)| e);
            c.moves = current_moves(app, m).0;
        }
        c.member = member;
        c.parallel = None;
        c.touching = None;
    }
    if let Some(key) = parallel_args(app, inputs)
        && c.parallel.as_ref().is_none_or(|(k, _)| *k != key)
    {
        let angle = worked_out(app, c.step, &key);
        if let Some(a) = &angle {
            c.angle = a.clone();
        }
        c.parallel = Some((key, angle));
    }
    let Some(key) = touch_key(app, c, inputs) else {
        // Lines cleared again: back to where the member stood before they were picked.
        if c.touching.take().is_some() {
            c.moves = own_moves(app, c);
        }
        return;
    };
    let known = c.touching.take().filter(|t| t.key == key);
    if let Some(t) = &known
        && (t.left != c.moves || t.angle == c.angle)
    {
        c.touching = known;
        return;
    }
    let lines = match known {
        Some(t) => t.lines,
        None => touch_lines(app, c, &key),
    };
    let moves = lines.as_ref().and_then(|lines| touching(app, c, lines));
    let gave = moves.is_some();
    if let Some(m) = moves {
        c.moves = m;
    }
    c.touching = Some(Touching { key, lines, angle: c.angle.clone(), gave, left: c.moves.clone() });
}

pub fn commands(
    app: &SolveApp,
    c: &RotateMember,
    inputs: &[SelInput],
    extra: &Map<String, Value>,
    editing: bool,
) -> Result<Vec<(String, Value)>, String> {
    let face = face_arg(inputs).ok_or_else(|| tr!(app, "Select a face of a frame member").to_string())?;
    let mut args = json!({"face": face, "angle": c.angle});
    // The line goes with the angle it gave; an Angle edited since wins. Not worked out yet (or
    // refused): the command works it out, or says why not.
    let mut worked = true;
    // A line picked that names no one line says why, rather than being left out.
    for i in 1..=3 {
        if let Some(line) = items(inputs, i).first() {
            crate::dialogs::construct_ref(app, line)?;
        }
    }
    if let Some(key) = parallel_args(app, inputs) {
        let given = c.parallel.as_ref().filter(|(k, _)| *k == key).and_then(|(_, a)| a.as_ref());
        worked = given.is_some();
        if given.is_none_or(|a| *a == c.angle) {
            args["parallel_to"] = key["parallel_to"].clone();
        }
    }
    // The lines go with the moves they gave; a move edited since wins.
    let lines = touch_key(app, c, inputs);
    let known = c.touching.as_ref().filter(|t| lines.as_ref() == Some(&t.key));
    let typed = known.is_some_and(|t| t.left != c.moves);
    worked &= lines.is_none() || typed || known.is_some_and(|t| t.gave && t.angle == c.angle);
    match lines.filter(|_| !typed) {
        Some(key) => {
            for line in ["line_1", "line_2"] {
                if let Some(v) = key.get(line).filter(|v| !v.is_null()) {
                    args[line] = v.clone();
                }
            }
        }
        None => {
            for (name, text) in ["move_across", "move_up"].into_iter().zip(&c.moves) {
                if *text != "0 mm" {
                    args[name] = json!(text);
                }
            }
        }
    }
    // A new step to the member's current turn changes nothing: OK just closes. An edit always
    // runs, so an edit back to the current turn sticks.
    if !editing && worked && unchanged(app, c, inputs) {
        return Ok(Vec::new());
    }
    if let Value::Object(args) = &mut args {
        for (k, v) in extra {
            args.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![(COMMAND.into(), args)])
}

/// The dialog editing the step `id` of kind `kind`.
pub fn for_feature(app: &SolveApp, id: u64, kind: &FeatureKind) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::FrameMemberTurn { member, angle, move_across, move_up } = kind else { return None };
    let (_, mut inputs) = start(app, COMMAND)?;
    let step = Some(id);
    if let Some(input) = inputs.first_mut() {
        input.items = side_pick(app, step, member).into_iter().collect();
    }
    let c = RotateMember {
        angle: shown_expr(angle, ValueKind::Angle),
        moves: [move_across, move_up].map(|e| shown_move(e.as_ref())),
        member: Some(member.clone()),
        step,
        ..RotateMember::default()
    };
    Some((Kind::RotateMember(c), inputs, Map::new()))
}

/// The dial: the point the picked member turns about, halfway along it, and its line's direction
/// (start to end), in the world the view draws.
pub(crate) fn dial(app: &SolveApp, inputs: &[SelInput]) -> Option<(Vec3, Vec3)> {
    let member = member_of(app, picked_body(inputs)?)?;
    let doc = &app.session.doc;
    let component = doc.feature(member.feature.0)?.component;
    // The command refuses a member inside a component (not supported yet): no dial for it.
    if component != 0 {
        return None;
    }
    let state = app.session.model.state();
    // Both come in the member's component frame; its placement carries them into the world.
    let frame = crate::dialogs::feature_frame(&app.session, component);
    let centre = apply_point(&frame, member_pivot(doc, &state, &member).ok()?);
    let axis = apply_vector(&frame, member_axis(doc, &state, &member).ok()?).normalized()?;
    Some((centre, axis))
}

fn picked_body(inputs: &[SelInput]) -> Option<&str> {
    match items(inputs, 0).first() {
        Some(Sel::Face { body, .. }) => Some(body),
        _ => None,
    }
}

fn face_arg(inputs: &[SelInput]) -> Option<Value> {
    match items(inputs, 0).first() {
        Some(Sel::Face { body, index, point }) => Some(json!({"face": point, "body": body, "index": index})),
        _ => None,
    }
}

/// The dry run's arguments: the picked face and Parallel To line.
fn parallel_args(app: &SolveApp, inputs: &[SelInput]) -> Option<Value> {
    let line = crate::dialogs::construct_ref(app, items(inputs, 1).first()?).ok()?;
    Some(json!({"face": face_arg(inputs)?, "parallel_to": line}))
}

/// The member and the picked lines to touch, Parallel To standing in for the second when only one is picked. None: no
/// line to touch.
fn touch_key(app: &SolveApp, c: &RotateMember, inputs: &[SelInput]) -> Option<Value> {
    let line = |i: usize| items(inputs, i).first().and_then(|s| crate::dialogs::construct_ref(app, s).ok());
    let (one, two) = match (line(2), line(3)) {
        (None, None) => return None,
        (Some(one), Some(two)) => (one, Some(two)),
        (Some(one), None) | (None, Some(one)) => (one, line(1)),
    };
    let member = c.member.as_ref()?;
    Some(json!({"member": [member.feature.0, member.line], "line_1": one, "line_2": two}))
}

/// The lines of `key` ([`touch_key`]) in the member's frame, found where the command finds them: for an edited step, in
/// the design as it was there.
fn touch_lines(app: &SolveApp, c: &RotateMember, key: &Value) -> Option<Vec<(Vec3, Vec3)>> {
    let lines: Vec<Value> = ["line_1", "line_2"].iter().filter_map(|l| key.get(*l).filter(|v| !v.is_null()).cloned()).collect();
    let member = c.member.as_ref()?;
    match c.step {
        Some(_) => solidcraft_engine::cmd::lines_to_touch(&design(app, c.step), member, &lines),
        None => solidcraft_engine::cmd::lines_to_touch(&app.session, member, &lines),
    }
    .ok()
}

/// The moves that lay the member against `lines` ([`touch_lines`]), worked out without rebuilding the design, so they
/// follow the dial.
fn touching(app: &SolveApp, c: &RotateMember, lines: &[(Vec3, Vec3)]) -> Option<[String; 2]> {
    let angle = crate::length_input::eval(&app.session.doc, &c.angle, ValueKind::Angle).ok()?;
    let by = solidcraft_engine::cmd::member_touching(&app.session, c.step, c.member.as_ref()?, angle, lines).ok()?;
    Some(by.map(|v| shown_expr(&Expr::new(format!("{v} mm")), ValueKind::Length)))
}

/// The angle `frame.rotate_member` works out for `args`, run on a copy of the design.
fn worked_out(app: &SolveApp, step: Option<u64>, args: &Value) -> Option<String> {
    let mut s = design(app, step);
    let id = s.execute(COMMAND, args).ok()?.get("feature")?.as_u64()?;
    let FeatureKind::FrameMemberTurn { angle, .. } = &s.doc.feature(id)?.kind else { return None };
    Some(shown_expr(angle, ValueKind::Angle))
}

/// Whether the Angle and the moves are the picked member's current ones: the same text, or the same value with
/// no parameter on either side (a parameter at the current value may change later).
fn unchanged(app: &SolveApp, c: &RotateMember, inputs: &[SelInput]) -> bool {
    let Some(member) = picked_body(inputs).and_then(|body| member_of(app, body)) else { return false };
    let (text, now) = current(app, &member).unwrap_or_else(|| ("0 deg".into(), 0.0));
    let same = |shown: &str, text: &str, kind: ValueKind, now: f64| {
        shown == text
            || references(shown).is_empty()
                && references(text).is_empty()
                && crate::length_input::eval(&app.session.doc, shown, kind).is_ok_and(|a| (a - now).abs() < 1e-9)
    };
    let (moved, at) = current_moves(app, &member);
    same(&c.angle, &text, ValueKind::Angle, now)
        && c.moves.iter().zip(&moved).zip(at).all(|((shown, text), now)| same(shown, text, ValueKind::Length, now))
}

/// The member's current turn, as the Angle shows it and in radians; None: never turned.
fn current(app: &SolveApp, m: &Member) -> Option<(String, f64)> {
    let doc = &app.session.doc;
    let (e, radians) = member_turns(doc, &doc.evaluation_values(), m.feature).remove(&m.line)?;
    Some((shown_expr(&e, ValueKind::Angle), radians))
}

/// How far the member stands moved, as the dialog shows it and in mm; never moved: 0.
fn current_moves(app: &SolveApp, m: &Member) -> ([String; 2], [f64; 2]) {
    let doc = &app.session.doc;
    member_moves(doc, &doc.evaluation_values(), m.feature)
        .remove(&m.line)
        .map_or_else(|| (unmoved(), [0.0; 2]), |(e, at)| (e.map(|e| shown_move(e.as_ref())), at))
}

/// The moves without any line: the edited step's own, else how far the member stands moved.
fn own_moves(app: &SolveApp, c: &RotateMember) -> [String; 2] {
    if let Some(FeatureKind::FrameMemberTurn { move_across, move_up, .. }) = c.step.and_then(|id| app.session.doc.feature(id)).map(|f| &f.kind) {
        return [move_across, move_up].map(|e| shown_move(e.as_ref()));
    }
    c.member.as_ref().map_or_else(unmoved, |m| current_moves(app, m).0)
}

fn shown_move(e: Option<&Expr>) -> String {
    e.map_or_else(|| "0 mm".into(), |e| shown_expr(e, ValueKind::Length))
}

/// The member a body is: the Frame Member feature that made it, and its line. Its bodies are made
/// one per line, in line order.
fn member_of(app: &SolveApp, body: &str) -> Option<Member> {
    let feature = app.session.model.state().body(body)?.feature;
    let kind = &app.session.doc.feature(feature)?.kind;
    let made = &app.session.model.result(feature)?.state;
    let lines = member_line_ids(made, kind).ok()?;
    let i = made.bodies.iter().filter(|b| b.feature == feature).position(|b| b.name == body)?;
    Some(Member { feature: feature.into(), line: lines.get(i)?.clone() })
}

/// The design the command runs in: the session's or, for an edited step, the design as
/// `timeline.redefine` runs it, with the step turned off and the marker just past it.
fn design(app: &SolveApp, step: Option<u64>) -> Session {
    let mut s = app.session.scratch();
    if let Some(id) = step
        && let Some(at) = s.doc.feature_index(id)
    {
        if let Some(f) = s.doc_mut().feature_mut(id) {
            f.suppressed = true;
        }
        // In the step's component, as `timeline.redefine`'s trial runs it.
        if let Some(component) = s.doc.feature(id).map(|f| f.component) {
            s.active_component = component;
        }
        s.doc_mut().marker = Some(at.saturating_add(1));
        s.refresh();
    }
    s
}

/// A side of the member's body, picked as the view would (a planar face along its line), in the
/// design the edited `step` runs in.
fn side_pick(app: &SolveApp, step: Option<u64>, member: &Member) -> Option<Sel> {
    let s = design(app, step);
    let made = &s.model.result(member.feature.0)?.state;
    let lines = member_line_ids(made, &s.doc.feature(member.feature.0)?.kind).ok()?;
    let i = lines.iter().position(|l| *l == member.line)?;
    let name = made.bodies.iter().filter(|b| b.feature == member.feature.0).nth(i)?.name.clone();
    let state = s.model.state();
    let body = state.body(&name)?;
    let axis = member_axis(&s.doc, &state, member).ok()?;
    // The side facing the profile's own x (outermost first): a choice made by the member's
    // geometry, not by which side the kernel lists or meshes first (sc-911 G5 [200]).
    let x = member_profile_x(&s.doc, &state, member).ok()?;
    let side = (0..body.body.face_count())
        .filter_map(|i| body.body.planar_face(i).filter(|pl| pl.normal().dot(axis).abs() < 1e-6).map(|pl| (i, pl.normal().dot(x), pl.origin.dot(x))))
        .max_by(|a, b| a.1.total_cmp(&b.1).then(a.2.total_cmp(&b.2)).then(b.0.cmp(&a.0)))?
        .0;
    let mesh = body.mesh();
    mesh.triangles.iter().zip(&mesh.tri_face).filter(|(_, f)| **f as usize == side).find_map(|(tri, _)| {
        let [a, b, c] = mesh.tri(tri)?;
        Some(Sel::Face { body: name.clone(), index: side, point: (a + b + c) / 3. })
    })
}
