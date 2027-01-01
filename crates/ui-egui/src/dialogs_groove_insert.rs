//! Check Groove Insert: whether a square-ended insert goes into the groove picked on a shaft
//! (`inspect.groove_insert`, #45010). The check runs as the values change, on a copy of the design
//! off the window thread where there are threads, else in the frame. The rows show its numbers; the
//! viewport shows both shoulders and the space the tool takes as the shaft turns, with the part of
//! it that is in the shaft. Nothing is added to the design.

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::selection::{SelInput, items as sel_items, point_value as pt};
use crate::tool_form::Field;
use crate::viewport::Proj;
use cad_geom::about_line;
use cad_values::Vec3;
use egui::{Color32, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as ExprKind;
use solidcraft_engine::doc::joints::PlacedPose;
use solidcraft_engine::doc::{Mat, ModelState};
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::kernel;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

const CMD: &str = "inspect.groove_insert";

/// The parameters each pick gives, in any of their forms.
const GROOVE: &[&str] = &["groove[]", "groove.x", "groove.y", "groove.z", "body"];
const AXIS: &[&str] = &[
    "axis",
    "axis.type",
    "axis.sketch",
    "axis.curve",
    "axis.edge[]",
    "axis.edge.x",
    "axis.edge.y",
    "axis.edge.z",
    "axis.face[]",
    "axis.face.x",
    "axis.face.y",
    "axis.face.z",
    "axis.origin[]",
    "axis.origin.x",
    "axis.origin.y",
    "axis.origin.z",
    "axis.dir[]",
    "axis.dir.x",
    "axis.dir.y",
    "axis.dir.z",
];

/// How long until a frame looks again for a check under way.
const POLL: Duration = Duration::from_millis(30);

/// How long (ms) a check runs before the result of the values before it goes: a quick one replaces
/// it in place.
const QUICK: f64 = 300.0;

/// A shoulder as the viewport marks it.
#[derive(Clone, Debug)]
pub struct Shoulder {
    /// Its faces.
    pub faces: Vec<Mesh>,
    /// The edges round them.
    pub edges: Vec<Vec<Vec3>>,
    /// Where its number stands.
    at: Vec3,
    /// Whether the insert cuts into it.
    pub conflict: bool,
}

/// A check's answer: the command's reply, and what the viewport draws of it.
#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub reply: Value,
    /// Both shoulders, in order along the axis.
    pub shoulders: Vec<Shoulder>,
    /// The space the insert, then the shank, takes as the shaft turns.
    pub swept: Vec<Mesh>,
    /// The parts of that space in the shaft.
    pub overlaps: Vec<Mesh>,
}

/// A check started: what it is for, when it started and its answer once in. Dropped (the dialog
/// closed), it stops.
#[derive(Debug)]
struct Checking {
    key: String,
    started: f64,
    answer: Arc<OnceLock<Result<Answer, String>>>,
    stop: kernel::Stop,
}

impl Drop for Checking {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

#[derive(Clone, Debug)]
pub struct GrooveInsertForm {
    pub width: String,
    /// Check the holder too.
    pub holder: bool,
    pub shank_width: String,
    pub setback: String,
    /// The check shown: what it is for, and its answer or why there is none.
    pub shown: Option<(String, Result<Answer, String>)>,
    /// The last check started: it replaces `shown` once it is in.
    checking: Option<Arc<Checking>>,
    /// Where the parts show that both are for, and how often that changed.
    shown_at: Option<ShownAt>,
    moved: u64,
}

#[cfg(test)]
impl GrooveInsertForm {
    /// The answer of the last check started, once in.
    pub fn started(&self) -> Option<Arc<OnceLock<Result<Answer, String>>>> {
        self.checking.as_ref().map(|c| c.answer.clone())
    }
}

pub fn start(s: &Session) -> (GrooveInsertForm, Vec<SelInput>) {
    let form = GrooveInsertForm {
        width: crate::length_input::model(&s.doc, 3.0),
        holder: false,
        shank_width: String::new(),
        setback: String::new(),
        shown: None,
        checking: None,
        shown_at: None,
        moved: 0,
    };
    (form, vec![SelInput::new("Groove", crate::selection::FACES, false), SelInput::axis("Shaft axis (optional)")])
}

/// The values below the picks.
fn fields<'a>(width: &'a mut String, holder: &'a mut bool, shank: [&'a mut String; 2]) -> Vec<Field<'a>> {
    let held = *holder;
    let mut fields = vec![Field::expr("insert_width", "Insert width", width, ""), Field::toggle("holder", "Check holder", holder)];
    if held {
        let [shank_width, setback] = shank;
        fields.push(Field::expr("shank_width", "Shank width", shank_width, "").with_help(tr!("dialog.groove_insert_shank_help")));
        fields.push(Field::expr("setback", "Shank setback", setback, "").with_help(tr!("dialog.groove_insert_setback_help")));
    }
    fields
}

/// The dialog's definition for the viewport registry: its picks and values, without a holder and
/// with one.
pub(crate) fn registration() -> Result<Registration, String> {
    let id = |s: &str| NodeId::new(s).map_err(|e| format!("{s}: {e}"));
    let boundary = id("tool")?;
    let (groove, axis) = (id("tool/pick_0")?, id("tool/pick_1")?);
    let sheet = "the shop's own tool, off its data sheet: nothing in the model to drag";
    let mut modes = Vec::new();
    for (key, mut holder) in [("no_holder", false), ("holder", true)] {
        let (mut width, mut shank_width, mut setback) = (String::new(), String::new(), String::new());
        let mut picked = [PickOutcome::default(), PickOutcome::default()];
        let pick = |label| GeometryPick {
            label,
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
        let picks = [pick("Groove"), pick("Shaft axis (optional)")];
        let mut shown: Vec<Field<'_>> = (["pick_0", "pick_1"].into_iter().zip(&picks).zip(&mut picked))
            .map(|((id, pick), outcome)| Field::accessory(id, Accessory::GeometryPick(pick, outcome)))
            .collect();
        shown.extend(fields(&mut width, &mut holder, [&mut shank_width, &mut setback]));
        let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
        let mut inputs = vec![
            Input { parameter: None, route: Route::PickGroup { field: groove.clone(), role: id("groove")?, parameters: GROOVE } },
            Input { parameter: None, route: Route::PickGroup { field: axis.clone(), role: id("axis")?, parameters: AXIS } },
            Input { parameter: Some("insert_width"), route: Route::NonSpatial { field: id("tool/insert_width")?, reason: sheet } },
            Input { parameter: None, route: Route::Panel(id("tool/holder")?) },
            system("offset", "the dialog checks the insert in the middle of the groove and says how far it can move"),
        ];
        for (parameter, field) in [("holder.shank_width", "tool/shank_width"), ("holder.setback", "tool/setback")] {
            inputs.push(match key {
                "holder" => Input { parameter: Some(parameter), route: Route::NonSpatial { field: id(field)?, reason: sheet } },
                _ => system(parameter, "no holder given: its clearance is reported as unchecked"),
            });
        }
        modes.push(Mode::bind(id(key)?, &boundary, &shown, &inputs, None)?);
    }
    Ok(Registration::Interactive { command: CMD, boundary, modes, inventory: None })
}

/// `inspect.groove_insert`'s parameters; `None` before a groove is picked.
fn params(app: &SolveApp, f: &GrooveInsertForm, inputs: &[SelInput]) -> Option<Result<Value, String>> {
    let Some(Sel::Face { body, point, .. }) = sel_items(inputs, 0).first() else { return None };
    let doc = &app.session.doc;
    let length = |text: &str, label: &str, takes: fn(f64) -> bool, why: &'static str| -> Result<f64, String> {
        crate::length_input::no_definition(text, solidcraft_ui_text::tr_label(label))?;
        match crate::length_input::eval_optional(doc, text, ExprKind::Length) {
            Some(Ok(mm)) if takes(mm) => Ok(mm),
            Some(Err(e)) => Err(e.to_string()),
            _ => Err(solidcraft_ui_text::tr_by_id(why).to_string()),
        }
    };
    let ask = || {
        let mut p = json!({"groove": pt(*point), "body": body});
        p["insert_width"] = json!(length(&f.width, "Insert width", |mm| mm > 0.0, "dialog.groove_insert_width")?);
        if let Some(axis) = sel_items(inputs, 1).first() {
            p["axis"] = crate::dialogs::axis_param(app, axis)?;
        }
        if f.holder {
            let shank_width = length(&f.shank_width, "Shank width", |mm| mm > 0.0, "dialog.groove_insert_shank")?;
            let setback = length(&f.setback, "Shank setback", |mm| mm >= 0.0, "dialog.groove_insert_shank")?;
            p["holder"] = json!({"shank_width": shank_width, "setback": setback});
        }
        Ok(p)
    };
    Some(ask())
}

/// `inspect.groove_insert` with `p` on a copy of the session, with the shapes shown for it.
fn check_now(mut scratch: Session, world: &ModelState, p: &Value) -> Result<Answer, String> {
    let reply = scratch.execute(CMD, p).map_err(|e| e.to_string())?;
    Ok(drawn(world, &reply).unwrap_or(Answer { reply, ..Default::default() }))
}

fn point(v: &Value) -> Option<Vec3> {
    let a = v.as_array()?;
    Some(Vec3::new(a.first()?.as_f64()?, a.get(1)?.as_f64()?, a.get(2)?.as_f64()?))
}

/// What the viewport shows of `reply`: for display only, the numbers are the command's.
fn drawn(world: &ModelState, reply: &Value) -> Option<Answer> {
    let shaft = &world.body(reply["body"].as_str()?)?.body;
    let chord = |b: &kernel::Body| kernel::MeshTolerance::chord((b.size() * 1e-3).max(1e-3));
    let whole = shaft.mesh(&chord(shaft)).ok()?;
    let mut shoulders = Vec::new();
    let mut outer = 0.0_f64;
    for side in reply["groove"]["shoulders"].as_array()? {
        let faces: Vec<u32> = side["faces"].as_array()?.iter().filter_map(|f| f.as_u64()?.try_into().ok()).collect();
        shoulders.push(Shoulder {
            faces: faces.iter().map(|f| whole.only_face(*f)).collect(),
            edges: faces.iter().flat_map(|f| whole.face_edges(*f)).filter_map(|e| whole.edges.get(e).cloned()).collect(),
            at: point(&side["point"])?,
            conflict: side["conflict"].as_bool()?,
        });
        outer = outer.max(side["outer_radius_mm"].as_f64()?);
    }
    let (axis, insert, holder) = (point(&reply["axis"]["direction"])?, &reply["insert"], &reply["holder"]);
    let (root, depth) = (reply["groove"]["root_radius_mm"].as_f64()?, reply["groove"]["radial_depth_mm"].as_f64()?);
    let center = point(&insert["center"])?;
    // Each tool as far out as it is drawn: past the shoulders, or to where the shank starts.
    let behind = holder["setback_mm"].as_f64().map(|setback| root + setback);
    let past = behind.unwrap_or(root).max(outer) + depth;
    let mut tools = vec![(insert, root, behind.unwrap_or(past))];
    if let Some(front) = behind {
        tools.push((holder, front, past));
    }
    let (mut swept, mut overlaps) = (Vec::new(), Vec::new());
    for (tool, from, to) in tools {
        let Some(width) = tool["width_mm"].as_f64().or_else(|| tool["shank_width_mm"].as_f64()) else { continue };
        let Some(ring) = ring(about_line::start_of(center, axis, width), axis, [from, to], width) else { continue };
        swept.extend(ring.mesh(&chord(&ring)).ok());
        if tool["clearance"] == "blocked"
            && let Ok(Some(inside)) = kernel::boolean(&ring, shaft, kernel::BoolOp::Intersect)
        {
            overlaps.extend(inside.mesh(&chord(&inside)).ok());
        }
    }
    Some(Answer { reply: reply.clone(), shoulders, swept, overlaps })
}

/// The space between two radii, `width` along `axis` from `base`; none where it is empty.
fn ring(base: Vec3, axis: Vec3, radii: [f64; 2], width: f64) -> Option<kernel::Body> {
    let [inner, outer] = radii.map(|radius| kernel::cylinder(base, axis, radius, width));
    kernel::boolean(&outer.ok()?, &inner.ok()?, kernel::BoolOp::Cut).ok()?
}

/// Start the check `p`, off the window thread where the app computes there, else at once.
fn begin(app: &SolveApp, p: &Value, key: &str) -> Checking {
    let checking = Checking { key: key.to_string(), started: crate::now_ms(), answer: Default::default(), stop: Default::default() };
    let world = crate::open_meshing::session_world(&app.session);
    let runs_on = app.session.doc.runs_on.clone();
    let scratch = || shown_copy(&app.session, checking.stop.clone());
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let (scratch, p, answer) = (scratch(), p.clone(), checking.answer.clone());
        let (world, its_kernel) = (world.clone(), runs_on.clone());
        #[cfg(test)]
        let gate = app.apply_gate.clone();
        let spawned = kernel::kernel_thread("groove insert").spawn(move || {
            let check = || {
                // Tests hold the check until let go (`apply_gate`).
                #[cfg(test)]
                if let Some(gate) = gate {
                    let _ = gate.lock().unwrap().recv();
                }
                // The kernel stops for the token over it, not for the session's: a check no longer
                // wanted ends at the kernel's next look.
                scratch.stop_token().within(|| its_kernel.run(|| check_now(scratch, &world, &p)))
            };
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(check));
            let _ = answer.set(r.unwrap_or_else(|_| Err(tr!("dialog.groove_insert_failed").to_string())));
        });
        if spawned.is_ok() {
            return checking;
        }
    }
    let _ = checking.answer.set(runs_on.run(|| check_now(scratch(), &world, p)));
    checking
}

/// A copy of `session` to check on until `stop`, with the parts where they show: the groove was
/// picked there.
fn shown_copy(session: &Session, stop: kernel::Stop) -> Session {
    let mut copy = session.scratch_until(stop);
    copy.pending_poses.clone_from(&session.pending_poses);
    copy.drag_preview.clone_from(&session.drag_preview);
    copy
}

/// Where the parts show: the moves not captured, a drag's frame over them and a previewed motion's
/// poses. A check holds while this and the design stay the same.
#[derive(Clone, Debug)]
struct ShownAt {
    moves: [BTreeMap<u64, Mat>; 2],
    poses: Option<Vec<PlacedPose>>,
}

impl ShownAt {
    fn of(s: &Session) -> ShownAt {
        ShownAt { moves: [s.pending_moves.clone(), s.drag_moves().clone()], poses: s.pending_poses.clone() }
    }

    /// Whether `s` still shows them there.
    fn holds(&self, s: &Session) -> bool {
        let [moved, dragged] = &self.moves;
        *moved == s.pending_moves && dragged == s.drag_moves() && self.poses == s.pending_poses
    }
}

/// Show the check `p` (the one `key` names) once it is in. One runs at a time: one no longer
/// wanted is stopped, and the last one wanted starts when it has ended.
fn update(app: &SolveApp, f: &mut GrooveInsertForm, p: Result<Value, String>, key: &str) {
    if let Some(c) = f.checking.as_ref().filter(|c| c.key != key) {
        c.stop.stop();
    }
    if f.shown.as_ref().is_some_and(|(k, _)| k == key) {
        return;
    }
    let answer = match p {
        Ok(p) => {
            f.checking.take_if(|c| c.stop.is_stopped() && c.answer.get().is_some());
            let c = f.checking.get_or_insert_with(|| Arc::new(begin(app, &p, key)));
            let answer = c.answer.get().filter(|_| !c.stop.is_stopped()).cloned();
            if answer.is_none() {
                // Why the values before had no answer is not why there is none yet.
                let slow = crate::now_ms() - c.started > QUICK;
                f.shown.take_if(|(_, shown)| slow || shown.is_err());
            }
            answer
        }
        Err(e) => Some(Err(e)),
    };
    if let Some(answer) = answer {
        f.shown = Some((key.to_string(), answer));
    }
}

/// The dialog's rows; true when Enter was pressed in a value.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, f: &mut GrooveInsertForm, inputs: &[SelInput]) -> bool {
    let enter = host.show(fields(&mut f.width, &mut f.holder, [&mut f.shank_width, &mut f.setback]));
    let Some(p) = params(app, f, inputs) else {
        (f.shown, f.checking) = (None, None);
        host.show([Field::hint("groove_insert_pick", tr!("dialog.groove_insert_pick"))]);
        return enter;
    };
    // Not `revision`: selecting or hiding an item moves it too.
    if !f.shown_at.as_ref().is_some_and(|at| at.holds(&app.session)) {
        (f.shown_at, f.moved) = (Some(ShownAt::of(&app.session)), f.moved.wrapping_add(1));
    }
    let design = format!("{:?}:{}:{}:", app.session.design_token(), app.session.model_revision(), f.moved);
    let key = format!("{design}{p:?}");
    // The design changed, or a part moved: the check shown is not its.
    f.shown.take_if(|(k, _)| !k.starts_with(&design));
    let is_in = |f: &GrooveInsertForm| f.shown.as_ref().is_some_and(|(k, _)| *k == key);
    let was_in = is_in(f);
    update(app, f, p, &key);
    if !is_in(f) {
        host.request_frame_after(POLL);
    } else if !was_in {
        // New: the viewport draws it in the next frame.
        host.request_repaint();
    }
    match &f.shown {
        Some((_, Ok(answer))) => result(app, host, &answer.reply),
        Some((_, Err(why))) => {
            host.show([Field::error_status("groove_insert_error", solidcraft_ui_text::tr_label(why))]);
        }
        None => {
            let seconds = f.checking.as_ref().map_or(0.0, |c| ((crate::now_ms() - c.started) / 1000.0).floor().max(0.0));
            host.show([Field::hint("groove_insert_running", &tr!("dialog.computing", seconds = &format!("{seconds:.0}")))]);
        }
    }
    enter
}

/// The groove's sizes, the insert's room at each shoulder, and the holder's.
fn result(app: &SolveApp, host: &mut impl ToolBody, r: &Value) {
    let number = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
    // As exact as they are computed: an insert's clearance can be a few micrometres.
    let mm = |v: f64| crate::length_input::shown(&app.session.doc, v);
    let (groove, insert, holder) = (&r["groove"], &r["insert"], &r["holder"]);
    let room = |room: f64| match room < 0.0 {
        true => tr!("dialog.groove_insert_overlap", depth = &mm(-room)),
        false => tr!("dialog.groove_insert_clear", room = &mm(room)),
    };
    // What it comes to stands first, in sight in a small window too; the numbers are below it.
    let (text, why) = match holder["clearance"].as_str() {
        Some("clear") => (room(number(&holder["clearance_mm"])), None),
        Some("blocked") => {
            let (depth, clearance) = (number(&holder["depth_reached_mm"]), number(&holder["clearance_mm"]));
            (room(clearance), Some(tr!("dialog.groove_insert_held", depth = &mm(depth), short = &mm(-clearance))))
        }
        _ => {
            let why = if holder["shank_width_mm"].is_null() { None } else { holder["reason"].as_str().map(str::to_string) };
            (tr!("dialog.groove_insert_no_holder").to_string(), why)
        }
    };
    if let Some(why) = why {
        host.show([Field::warning("groove_insert_held", &why)]);
    }
    if insert["clearance"] == "unchecked" {
        host.show([Field::warning("groove_insert_unchecked", insert["reason"].as_str().unwrap_or_default())]);
    } else if insert["clearance"] == "blocked" {
        let why = if insert["material_radius_mm"].is_null() { tr!("dialog.groove_insert_blocked") } else { tr!("dialog.groove_insert_material") };
        host.show([Field::warning("groove_insert_blocked", why)]);
    } else if insert["width_fit"] == "narrower" && number(&insert["travel_mm"]) > 0.0 {
        // The whole floor is promised only where nothing stands in the way of the insert or of its
        // shank. A shank that is stopped where it stands has said so above.
        let held = holder["clearance"] == "blocked";
        let way = |clearance: &str| insert["travel_clearance"] == clearance || (!held && holder["travel_clearance"] == clearance);
        if way("blocked") {
            host.show([Field::warning("groove_insert_way", tr!("dialog.groove_insert_way_blocked"))]);
        } else if way("unchecked") {
            host.show([Field::warning("groove_insert_way", tr!("dialog.groove_insert_way_unchecked"))]);
        } else {
            let travel = mm(number(&insert["travel_mm"]));
            host.show([Field::hint("groove_insert_narrow", &tr!("dialog.groove_insert_narrower", travel = &travel))]);
        }
    } else {
        host.show([Field::hint("groove_insert_same", tr!("dialog.groove_insert_same"))]);
    }
    host.show([
        Field::value("groove_insert_width", "Groove width", &mm(number(&groove["width_mm"]))),
        Field::value("groove_insert_depth", "Radial depth", &mm(number(&groove["radial_depth_mm"]))),
    ]);
    for (i, label) in ["Shoulder 1", "Shoulder 2"].into_iter().enumerate() {
        let side = &groove["shoulders"][i];
        let (beside, root) = (number(&side["clearance_mm"]), number(&side["root_clearance_mm"]));
        // The corner at the root alone in the way: it says so, beside the room at the shoulder.
        let text = match beside >= 0.0 && root < 0.0 {
            true => tr!("dialog.groove_insert_root", room = &mm(beside), depth = &mm(-root)),
            false => room(beside),
        };
        host.show([Field::value(&format!("groove_insert_side_{i}"), label, &text)]);
    }
    host.show([Field::value("groove_insert_holder", "Holder clearance", &text)]);
}

/// What the viewport fills, in the order drawn: both shoulders, the space the tool takes and the
/// part of it in the shaft, each with its colour and opacity.
pub fn filled(f: &GrooveInsertForm) -> Vec<(&Mesh, Color32, u8)> {
    let Some((_, Ok(answer))) = &f.shown else { return Vec::new() };
    let t = Tokens::get();
    let shoulders = answer.shoulders.iter().flat_map(|s| s.faces.iter().map(|m| (m, colour(s), 210)));
    let swept = answer.swept.iter().map(|m| (m, t.accent, 70));
    shoulders.chain(swept).chain(answer.overlaps.iter().map(|m| (m, t.interference, 210))).collect()
}

fn colour(s: &Shoulder) -> Color32 {
    if s.conflict { Tokens::get().interference } else { Tokens::get().accent }
}

/// The edges of both shoulders, and "1" and "2" beside them as the rows name them.
pub fn overlay(painter: &egui::Painter, proj: &Proj, f: &GrooveInsertForm) {
    let Some((_, Ok(answer))) = &f.shown else { return };
    for s in &answer.shoulders {
        for edge in &s.edges {
            painter.add(egui::Shape::line(edge.iter().filter_map(|p| proj.to_screen(*p)).collect(), Stroke::new(2.0, colour(s))));
        }
    }
    if let [a, b] = &answer.shoulders[..]
        && let (Some(a), Some(b)) = (proj.to_screen(a.at), proj.to_screen(b.at))
    {
        crate::canvas::pick_numbers(painter, a, b, egui::Rect::NOTHING, "groove_insert:shoulder");
    }
}
