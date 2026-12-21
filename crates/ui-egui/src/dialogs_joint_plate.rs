//! Joint Plate (`frame.joint_plate`, #21885): plates over frame members meeting at joints. Picking
//! a face lists the joints in its plane (`frame.joint_plate.joints`), the nearest ticked; joints of
//! picked members are added by hand. The preview's checks (`dialogs_frame::joint_plate_checks`)
//! show under the settings.
use crate::{
    SolveApp,
    dialogs::{Dialog, Kind, shown_expr, tool_body::ToolBody},
    selection::{BODIES, PLANAR_FACES, SelInput, items},
    tool_form::{Content, Control, Field},
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{
    Sel,
    doc::{
        Expr, FeatureKind, Mat, PlaneRef, apply_point,
        expr::Kind as ValueKind,
        face_anchor,
        joint_plate::{self, Edges, Level, Lines, MAX_JOINTS, MAX_MEMBERS, Pattern, Sides},
    },
};
use solidcraft_ui_intent::form::{CardDelete, ResultSeverity};

const COMMAND: &str = "frame.joint_plate";
const EDGES: [&str; 2] = ["straight", "arc"];
const SIDES: [&str; 2] = ["one", "both"];
const LINES: [&str; 3] = ["none", "one", "two"];
const PATTERNS: [&str; 2] = ["opposite", "staggered"];

#[derive(Clone, Debug)]
pub struct JointPlate {
    pub joints: Vec<JointRow>,
    /// The face pick the joints were last found for.
    pub found_for: Option<Value>,
    /// Why finding the joints failed.
    pub find_error: Option<String>,
    /// Finding the joints listed none.
    pub found_none: bool,
    /// The last Add Joint refusal.
    pub note: Option<String>,
    /// The stored joints past [`MAX_JOINTS`] an edit couldn't list: OK refuses rather than drop them.
    pub dropped: usize,
    pub reach: String,
    pub fit: bool,
    pub fit_holes: String,
    pub edges: usize,
    pub thickness: String,
    pub sides: usize,
    pub cutback: String,
    pub setback: String,
    pub lines: usize,
    pub pattern: usize,
    pub hole_diameter: String,
    pub edge_distance: String,
    pub pitch: String,
    pub gauge: String,
    pub end_clearance: String,
    /// Editing: the step's id, which finding the joints leaves out as `timeline.redefine` does.
    pub step: Option<u64>,
    /// The values of the rows that can be hidden as the dialog opened with them: an edited plate's
    /// saved ones, a new plate's defaults. A hidden row sends this, so an edit keeps what was saved
    /// there (its expression too) and a draft typed into a row now hidden is neither checked nor kept.
    pub opened: Hidden,
}

/// The rows of a [`JointPlate`] that can be hidden: the reach (while fitted), the hole sizes
/// (without hole lines) and the gauge (without two lines).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hidden {
    pub reach: String,
    pub hole_diameter: String,
    pub edge_distance: String,
    pub pitch: String,
    pub gauge: String,
    pub end_clearance: String,
}

impl Hidden {
    fn of(k: &JointPlate) -> Self {
        Hidden {
            reach: k.reach.clone(),
            hole_diameter: k.hole_diameter.clone(),
            edge_distance: k.edge_distance.clone(),
            pitch: k.pitch.clone(),
            gauge: k.gauge.clone(),
            end_clearance: k.end_clearance.clone(),
        }
    }
}

/// One joint in the list.
#[derive(Clone, Debug, PartialEq)]
pub struct JointRow {
    /// The `{face, body, index, path?}` pick the command takes; null when an edit lost it.
    pub face: Value,
    pub members: Vec<String>,
    /// Each member's own reach; empty means the shared one.
    pub reach: Vec<String>,
    pub on: bool,
    /// Found by the last face pick: replaced by the next one unless ticked, then kept on its face.
    pub found: bool,
    /// Member lines an edit couldn't find.
    pub missing: Vec<String>,
}

impl Default for JointPlate {
    fn default() -> Self {
        let mut k = Self {
            joints: Vec::new(),
            found_for: None,
            find_error: None,
            found_none: false,
            note: None,
            dropped: 0,
            reach: "150 mm".into(),
            fit: false,
            fit_holes: "2".into(),
            edges: 0,
            thickness: "10 mm".into(),
            sides: 0,
            cutback: "0 mm".into(),
            setback: "0 mm".into(),
            // A joint plate is usually bolted; None is one click away.
            lines: 1,
            pattern: 0,
            hole_diameter: "22 mm".into(),
            edge_distance: "30 mm".into(),
            pitch: "60 mm".into(),
            gauge: "55 mm".into(),
            end_clearance: "30 mm".into(),
            step: None,
            opened: Hidden::default(),
        };
        k.opened = Hidden::of(&k);
        k
    }
}

pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == COMMAND).then(|| {
        let inputs = vec![SelInput::new("ui.joint_plate.face", PLANAR_FACES, false), SelInput::new("ui.joint_plate.members", BODIES, true)];
        (Kind::JointPlate(JointPlate::default()), inputs)
    })
}

/// The edit form of step `id`: the stored settings as shown, and each stored joint a ticked row
/// on its own face, a member whose body is gone kept by its line id in `missing`. Members and faces
/// are looked up in the state the step is built in, as its evaluation and `timeline.redefine` do.
/// The face input starts with the first joint's face, already found for, so opening doesn't
/// search again.
pub fn for_feature(app: &SolveApp, id: u64, kind: &FeatureKind, component: u64, frame: &Mat) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::FrameJointPlate {
        joints,
        reach,
        fit_holes,
        edges,
        thickness,
        sides,
        cutback,
        setback,
        lines,
        pattern,
        hole_diameter,
        edge_distance,
        pitch,
        gauge,
        end_clearance,
    } = kind
    else {
        return None;
    };
    let (_, mut inputs) = start(app, COMMAND)?;
    let length = |e: &Expr| shown_expr(e, ValueKind::Length);
    let doc = &app.session.doc;
    let state = app.session.model.state_before(id);
    // The pick on the stored plane, as Gusset's edit maps a support back.
    let face = |plane: &PlaneRef| {
        let PlaneRef::Face { at, .. } = plane else { return None };
        let anchor = face_anchor::plane_face_anchor(plane)?;
        let body = state.body(&anchor.target.body)?;
        let on = doc.resolve_face_anchor(anchor, component, &state).ok()?;
        let pick = solidcraft_feature_frames::frames_route::gusset_support_pick(&on, *at);
        // A face split since: the piece the plate was picked on, as its evaluation resolves it.
        let indices = doc.configuration_face_indices(body, &anchor.target).ok()?;
        let index = body.body.face_at(pick, 1e-3).filter(|i| indices.contains(i)).or_else(|| indices.first().copied())?;
        let point = apply_point(frame, pick);
        Some(Sel::Face { body: doc.world_body_name(&state, &body.name, anchor.component, &anchor.path), index, point })
    };
    let mut rows = Vec::new();
    let mut first = None;
    for joint in joints.iter().take(MAX_JOINTS) {
        let pick = face(&joint.plane);
        let face = pick.as_ref().and_then(face_json);
        if rows.is_empty() {
            first = pick;
        }
        let (mut members, mut missing) = (Vec::new(), Vec::new());
        // A design file's list is hostile: one past the most a joint takes makes OK refuse it.
        for m in joint.members.iter().take(MAX_MEMBERS + 1) {
            // By the body's own name, as `frame.joint_plate.joints` lists it.
            match joint_plate::line_body(&state, m.member.feature.0, &m.member.line) {
                Some(body) => members.push(body.name.clone()),
                None => {
                    members.push(m.member.line.clone());
                    missing.push(m.member.line.clone());
                }
            }
        }
        let reach = joint.members.iter().take(MAX_MEMBERS + 1).map(|m| m.reach.as_ref().map(length).unwrap_or_default()).collect();
        rows.push(JointRow { face: face.unwrap_or(Value::Null), members, reach, on: true, found: false, missing });
    }
    if let Some(input) = inputs.first_mut() {
        input.items = first.into_iter().collect();
    }
    let dropped = joints.len().saturating_sub(MAX_JOINTS);
    let mut k = JointPlate {
        joints: rows,
        note: (dropped > 0).then(|| too_many(joints.len())),
        dropped,
        found_for: face_pick(&inputs),
        reach: length(reach),
        fit: fit_holes.is_some(),
        fit_holes: fit_holes.map_or_else(|| JointPlate::default().fit_holes, |n| n.to_string()),
        edges: usize::from(*edges == Edges::Arc),
        thickness: length(thickness),
        sides: usize::from(*sides == Sides::Both),
        cutback: length(cutback),
        setback: length(setback),
        lines: match lines {
            Lines::None => 0,
            Lines::One => 1,
            Lines::Two => 2,
        },
        pattern: usize::from(*pattern == Pattern::Staggered),
        hole_diameter: length(hole_diameter),
        edge_distance: length(edge_distance),
        pitch: length(pitch),
        gauge: length(gauge),
        end_clearance: length(end_clearance),
        step: Some(id),
        ..JointPlate::default()
    };
    k.opened = Hidden::of(&k);
    Some((Kind::JointPlate(k), inputs, Map::new()))
}

/// The form: the joints found on the picked face, then the outline, holes and the preview's
/// checks. True when Enter was pressed in a field.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, d: &mut Dialog) -> bool {
    let Kind::JointPlate(k) = &mut d.kind else { return false };
    sync(app, k, &d.inputs);
    let mut enter = joint_rows(app, host, k, &mut d.inputs);
    enter |= outline_rows(app, host, k);
    enter |= hole_rows(app, host, k);
    let checks = check_lines(app);
    let ids: Vec<String> = (0..checks.len()).map(|i| format!("check:{i}")).collect();
    let lines = ids.iter().zip(&checks).map(|(id, (text, tone))| status(id, text, *tone)).collect();
    enter | host.show([Field::section("joint_plate_checks", "ui.joint_plate.checks", true, lines)])
}

/// A line of text in `severity`'s colour.
fn status<'a>(id: &'a str, text: &'a str, severity: ResultSeverity) -> Field<'a> {
    match severity {
        ResultSeverity::Normal => Field::status(id, text),
        ResultSeverity::Warning => Field::warning(id, text),
        ResultSeverity::Error => Field::error_status(id, text),
    }
}

/// The plate's outline, reach, thickness and sides.
fn outline_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut JointPlate) -> bool {
    let edges = [tr!(app, "ui.joint_plate.straight"), tr!(app, "ui.joint_plate.arc")];
    let reach_by = [tr!(app, "ui.joint_plate.typed"), tr!(app, "ui.joint_plate.fit")];
    let sides = [tr!(app, "ui.joint_plate.one_side"), tr!(app, "ui.joint_plate.both_sides")];
    let count = |text: &str| text.trim().parse::<f64>().ok();
    let fit = fitting(k);
    let mut by = usize::from(k.fit);
    let mut fields = vec![Field::choice("joint_plate_edges", tr!(app, "ui.joint_plate.edges"), &mut k.edges, &edges)];
    // Reaches are fitted to holes only when there are hole lines; the choice is kept for them.
    if k.lines != 0 {
        fields.push(Field::choice("joint_plate_reach_by", tr!(app, "ui.joint_plate.reach_by"), &mut by, &reach_by));
    }
    fields.push(if fit {
        let range = 1..=i64::from(joint_plate::MAX_HOLES_PER_RUN);
        let control = Control::Count { label: tr!(app, "ui.joint_plate.fit_holes"), value: &mut k.fit_holes, range, evaluate: &count };
        Field::control("joint_plate_fit_holes", control)
    } else {
        Field::expr("joint_plate_reach", tr!(app, "ui.joint_plate.reach"), &mut k.reach, "")
    });
    fields.extend([
        Field::expr("joint_plate_thickness", tr!(app, "ui.thickness"), &mut k.thickness, ""),
        Field::choice("joint_plate_sides", tr!(app, "ui.joint_plate.sides"), &mut k.sides, &sides),
        Field::expr("joint_plate_cutback", tr!(app, "ui.joint_plate.cutback"), &mut k.cutback, ""),
        Field::expr("joint_plate_setback", tr!(app, "ui.joint_plate.setback"), &mut k.setback, ""),
    ]);
    let enter = host.show([Field::section("joint_plate_outline", "ui.joint_plate.outline", true, fields)]);
    k.fit = by == 1;
    enter
}

/// The hole lines and, with some, their sizes and spacings.
fn hole_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut JointPlate) -> bool {
    let lines = [tr!(app, "ui.joint_plate.no_lines"), tr!(app, "ui.joint_plate.one_line"), tr!(app, "ui.joint_plate.two_lines")];
    let patterns = [tr!(app, "ui.joint_plate.opposite"), tr!(app, "ui.joint_plate.staggered")];
    let shown = k.lines;
    let mut fields = vec![Field::choice("joint_plate_lines", tr!(app, "ui.joint_plate.lines"), &mut k.lines, &lines)];
    if shown != 0 {
        fields.extend([
            Field::expr("joint_plate_hole_diameter", tr!(app, "ui.joint_plate.hole_diameter"), &mut k.hole_diameter, ""),
            Field::expr("joint_plate_edge_distance", tr!(app, "ui.joint_plate.edge_distance"), &mut k.edge_distance, ""),
            Field::expr("joint_plate_pitch", tr!(app, "ui.joint_plate.pitch"), &mut k.pitch, ""),
            Field::expr("joint_plate_end_clearance", tr!(app, "ui.joint_plate.end_clearance"), &mut k.end_clearance, ""),
        ]);
    }
    if shown == 2 {
        fields.extend([
            Field::choice("joint_plate_pattern", tr!(app, "ui.joint_plate.pattern"), &mut k.pattern, &patterns),
            Field::expr("joint_plate_gauge", tr!(app, "ui.joint_plate.gauge"), &mut k.gauge, ""),
        ]);
    }
    host.show([Field::section("joint_plate_holes", "ui.joint_plate.holes", true, fields)])
}

/// The Checks section: the previewed plate's checks or the preview's error; "…" while the preview
/// computes (what it shows is for other inputs) or before it has made a plate.
pub(crate) fn check_lines(app: &SolveApp) -> Vec<(String, ResultSeverity)> {
    if app.preview.busy {
        return vec![("…".into(), ResultSeverity::Normal)];
    }
    if let Some(checks) = app.preview.joint_plate_checks.as_deref().filter(|c| !c.is_empty()) {
        let tone = |l: Level| match l {
            Level::Info => ResultSeverity::Normal,
            Level::Warn => ResultSeverity::Warning,
            Level::Error => ResultSeverity::Error,
        };
        return checks.iter().map(|c| (c.text.clone(), tone(c.level))).collect();
    }
    if let Some(error) = &app.preview.error {
        return vec![(error.clone(), ResultSeverity::Error)];
    }
    let made = app.preview.active && app.preview.joint_plate_checks.is_some();
    vec![(if made { tr!(app, "ui.joint_plate.no_checks").to_string() } else { "…".into() }, ResultSeverity::Normal)]
}

/// The joints found and added, a card each: whether it gets a plate, its members' own reaches and
/// what is wrong with it. Add Joint under them.
fn joint_rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut JointPlate, inputs: &mut [SelInput]) -> bool {
    host.show([Field::content("joint_plate_joints", Content::Heading(tr!(app, "ui.joint_plate.joint_section")))]);
    if let Some((text, tone)) = find_status(app, k) {
        host.show([status("joint_plate_found", &text, tone)]);
    }
    let typed = !fitting(k);
    let (mut enter, mut remove) = (false, None);
    for (i, j) in k.joints.iter_mut().enumerate() {
        let id = format!("joint_plate_joint:{i}");
        let title = j.members.join(", ");
        let target = format!("dialog:button:{title}:×");
        let problem = row_error(j);
        let own_reach = j.on && typed;
        let mut gone = false;
        let mut fields = vec![Field::toggle("on", tr!(app, "ui.joint_plate.include"), &mut j.on)];
        if let Some(problem) = &problem {
            fields.push(Field::error_status("problem", problem));
        }
        j.reach.resize(j.members.len(), String::new());
        let ids: Vec<String> = (0..j.members.len()).map(|m| format!("reach:{m}")).collect();
        if own_reach {
            let reaches = ids.iter().zip(&j.members).zip(&mut j.reach).map(|((id, member), reach)| Field::expr(id, member, reach, &k.reach));
            fields.push(Field::section("reach", "ui.joint_plate.reach_section", false, reaches.collect()));
        }
        let delete = CardDelete { tooltip: tr!(app, "ui.joint_plate.remove_joint"), target: &target, clicked: &mut gone };
        enter |= host.show([Field::reference_card(&id, &title, "joint_plate", true, fields).with_card_delete(delete)]);
        if gone {
            remove = Some(i);
        }
    }
    if let Some(i) = remove.filter(|i| *i < k.joints.len()) {
        k.joints.remove(i);
    }
    let mut add = false;
    host.show([Field::action("joint_plate_add", tr!(app, "ui.joint_plate.add_joint"), true, &mut add)]);
    if add {
        add_joint(app, k, inputs);
    }
    if let Some(note) = &k.note {
        host.show([Field::warning("joint_plate_note", note)]);
    }
    enter
}

/// What finding the joints said: why it failed, or that the face's plane has none.
pub(crate) fn find_status(app: &SolveApp, k: &JointPlate) -> Option<(String, ResultSeverity)> {
    if let Some(e) = &k.find_error {
        return Some((e.clone(), ResultSeverity::Error));
    }
    k.found_none.then(|| (tr!(app, "ui.joint_plate.no_joints").to_string(), ResultSeverity::Normal))
}

/// Finds the joints in the picked face's plane when the pick changed: they replace the unticked
/// joints found before (keeping the tick and reaches of the same joint); only the nearest new one
/// is ticked. Every ticked joint and every joint added from members or by an edit stays, on its
/// own face; a joint found again among them isn't listed twice.
pub fn sync(app: &SolveApp, k: &mut JointPlate, inputs: &[SelInput]) {
    let face = face_pick(inputs);
    if face == k.found_for {
        return;
    }
    k.found_for = face.clone();
    k.find_error = None;
    k.found_none = false;
    let Some(face) = face else {
        // No face, no joints found on it: only the ticked and added ones stay.
        k.joints.retain(|j| !j.found || j.on);
        return;
    };
    let mut s = crate::dialogs_rotate_member::design(app, k.step);
    let found: Vec<Vec<String>> = match s.execute("frame.joint_plate.joints", &json!({ "face": face })) {
        Ok(r) => {
            let names = |j: &Value| j["members"].as_array().map(|m| m.iter().filter_map(Value::as_str).map(str::to_string).collect());
            r["joints"].as_array().map(|js| js.iter().filter_map(names).collect()).unwrap_or_default()
        }
        Err(e) => {
            k.find_error = Some(e.to_string());
            Vec::new()
        }
    };
    k.found_none = k.find_error.is_none() && found.is_empty();
    // Unticked found joints go; the rest stay as they are, no longer replaced by the next search.
    let (before, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut k.joints).into_iter().partition(|j| j.found && !j.on);
    let kept: Vec<JointRow> = kept.into_iter().map(|j| JointRow { found: false, ..j }).collect();
    let mut joints = Vec::new();
    for (i, members) in found.into_iter().take(MAX_JOINTS).enumerate() {
        if kept.iter().any(|j| same_members(&j.members, &members)) {
            continue;
        }
        let old = before.iter().find(|j| same_members(&j.members, &members));
        let reach = |old: &JointRow| {
            let own = |m: &String| old.members.iter().position(|o| o == m).and_then(|p| old.reach.get(p)).cloned().unwrap_or_default();
            members.iter().map(own).collect()
        };
        let (on, reach) = old.map_or_else(|| (i == 0, vec![String::new(); members.len()]), |o| (o.on, reach(o)));
        joints.push(JointRow { face: face.clone(), members, reach, on, found: true, missing: Vec::new() });
    }
    // The joints kept win over the farthest found ones.
    joints.truncate(MAX_JOINTS.saturating_sub(kept.len()));
    joints.extend(kept);
    joints.truncate(MAX_JOINTS);
    k.joints = joints;
}

/// Add Joint: the picked members, on the picked face, as a new ticked joint; the members pick is
/// cleared for the next. Refused into `note` with the reason.
pub fn add_joint(app: &SolveApp, k: &mut JointPlate, inputs: &mut [SelInput]) {
    let members: Vec<String> = items(inputs, 1)
        .iter()
        .filter_map(|s| match s {
            Sel::Body { name } => Some(name.clone()),
            _ => None,
        })
        .collect();
    let refusal = match face_pick(inputs) {
        None => Some("error.joint_plate_face"),
        Some(_) if !(2..=MAX_MEMBERS).contains(&members.len()) => Some("error.joint_plate_members"),
        Some(_) if k.joints.iter().any(|j| same_members(&j.members, &members)) => Some("error.joint_plate_listed"),
        Some(_) if k.joints.len() >= MAX_JOINTS => Some("error.joint_plate_full"),
        Some(_) => None,
    };
    k.note = refusal.map(|key| app.tr(key).to_string());
    if refusal.is_some() {
        return;
    }
    let face = face_pick(inputs).unwrap_or_default();
    k.joints.push(JointRow { face, reach: vec![String::new(); members.len()], members, on: true, found: false, missing: Vec::new() });
    if let Some(input) = inputs.get_mut(1) {
        input.items.clear();
    }
}

/// Why a joint can't be sent: a member an edit couldn't find, or its face lost.
fn row_error(j: &JointRow) -> Option<String> {
    let joint = j.members.join(", ");
    if !j.missing.is_empty() {
        return Some(solidcraft_ui_text::format("error.joint_plate_missing", &[("joint", &joint), ("missing", &j.missing.join(", "))]));
    }
    j.face.is_null().then(|| solidcraft_ui_text::format("error.joint_plate_no_face", &[("joint", &joint)]))
}

/// Whether the reaches are fitted to the holes: asked for, with hole lines to fit.
fn fitting(k: &JointPlate) -> bool {
    k.fit && k.lines != 0
}

/// Why an edit of a plate with `count` joints, more than the dialog lists, can't be sent.
fn too_many(count: usize) -> String {
    solidcraft_ui_text::format("error.joint_plate_too_many", &[("count", &count.to_string()), ("max", &MAX_JOINTS.to_string())])
}

/// `frame.joint_plate` with the ticked joints, in list order, and the values as typed. A value
/// whose row is hidden (the reach when fitted, the gauge without two lines, the hole sizes without
/// lines) goes as the dialog opened with it ([`JointPlate::opened`]): an edited plate's saved value,
/// a new plate's default. A draft left in it is neither checked nor kept.
pub fn commands(app: &SolveApp, k: &JointPlate, _inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    if k.dropped > 0 {
        return Err(too_many(k.joints.len().saturating_add(k.dropped)));
    }
    let mut joints = Vec::new();
    for j in k.joints.iter().filter(|j| j.on) {
        if let Some(e) = row_error(j) {
            return Err(e);
        }
        let member = |(i, body): (usize, &String)| {
            let mut m = json!({ "body": body });
            // Kept while fitted: the fit wins, and the member's own reach is there for typed again.
            if let Some(reach) = j.reach.get(i).filter(|r| !r.trim().is_empty()) {
                m["reach"] = json!(reach);
            }
            m
        };
        joints.push(json!({"face": j.face, "members": j.members.iter().enumerate().map(member).collect::<Vec<_>>()}));
    }
    if joints.is_empty() {
        return Err(tr!(app, "error.joint_plate_none").into());
    }
    let word = |words: &[&'static str], i: usize| words.get(i).or(words.first()).copied().unwrap_or_default();
    let opened = &k.opened;
    let shown = |on: bool, typed: &String, opened: &String| if on { typed.clone() } else { opened.clone() };
    let holes = k.lines != 0;
    let mut args = json!({
        "joints": joints,
        "reach": shown(!fitting(k), &k.reach, &opened.reach),
        "edges": word(&EDGES, k.edges),
        "thickness": k.thickness,
        "sides": word(&SIDES, k.sides),
        "cutback": k.cutback,
        "setback": k.setback,
        "lines": word(&LINES, k.lines),
        "pattern": word(&PATTERNS, k.pattern),
        "hole_diameter": shown(holes, &k.hole_diameter, &opened.hole_diameter),
        "edge_distance": shown(holes, &k.edge_distance, &opened.edge_distance),
        "pitch": shown(holes, &k.pitch, &opened.pitch),
        "gauge": shown(k.lines == 2, &k.gauge, &opened.gauge),
        "end_clearance": shown(holes, &k.end_clearance, &opened.end_clearance),
    });
    if fitting(k) {
        // A whole number as the count field steps it ("2" or "2.0"), within the counts fitted.
        let n = k.fit_holes.trim().parse::<f64>().ok().filter(|n| n.fract() == 0.0 && (1.0..=f64::from(joint_plate::MAX_HOLES_PER_RUN)).contains(n));
        let n = n.ok_or_else(|| tr!(app, "error.joint_plate_fit_holes").to_string())?;
        args["fit_holes"] = json!(n as u32);
    }
    if let Value::Object(args) = &mut args {
        for (key, v) in extra {
            args.entry(key.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![(COMMAND.into(), args)])
}

/// The face picked, as the command takes it.
pub(crate) fn face_pick(inputs: &[SelInput]) -> Option<Value> {
    match items(inputs, 0) {
        [face] => face_json(face),
        _ => None,
    }
}

fn face_json(sel: &Sel) -> Option<Value> {
    match sel {
        Sel::Face { body, index, point } => Some(json!({"face": point, "body": body, "index": index})),
        _ => None,
    }
}

/// Whether two joints have the same members, in any order.
fn same_members(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|m| b.contains(m))
}
