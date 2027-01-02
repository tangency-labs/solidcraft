//! The Endplate Connector editor: the type's properties (the prototype's property column) and
//! the member ends it is on, picked in the view. A new type runs `frame.end_plate`; an edited one
//! `timeline.redefine`, so picking ends while it is open is how a type goes on more ends. The
//! preview also inspects the type, for its mark, variant and checks.
use crate::{
    SolveApp,
    dialogs::{Kind, tool_body::ToolBody},
    selection::{PLANAR_FACES, SelInput},
    tool_form::{Content, Field},
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{Sel, doc::FeatureKind};

#[derive(Clone, Debug)]
pub struct EndPlate {
    /// The feature being edited; none while the type is new.
    pub feature: Option<u64>,
    /// The `frame.end_plate` parameters being edited. `faces` holds the saved ends with their
    /// numbers, and the ends turned here: a pick of the same face keeps its number and turn.
    pub params: Value,
    /// Editing the face plate (else the end plate).
    pub face: bool,
    /// Editing the Mating Surface (else the end plate). Never with `face`.
    pub mating: bool,
    /// The kind of mating face shown: its place in the inspect reply's `mating`.
    pub mating_kind: usize,
    /// The last preview's `frame.end_plate.inspect` reply.
    pub inspect: Option<Value>,
    /// Why the last preview left picked ends out.
    pub left_out: Vec<String>,
    /// Editing: the numbers of the saved ends no face could be found for. The picks start empty
    /// then, as End Cap's do, so OK never drops those ends unasked.
    pub unresolved: Vec<u64>,
    /// The user chose to save the ends picked without the `unresolved` ones; until then OK keeps
    /// the saved list.
    pub leave_out_unresolved: bool,
    /// The plate sides a new type's section gave it ([`fill_plate`]): a first end of another
    /// section moves those the user hasn't changed.
    pub generated: Option<Value>,
    /// The sketch canvas's own state (`end_plate_canvas`).
    pub canvas: crate::end_plate_canvas::Canvas,
    /// The Plates row shows every plate's name (else the first and last).
    pub plates_open: bool,
    /// The material of every end plate and face plate.
    pub material: crate::material_picker::Setting,
}

impl Default for EndPlate {
    fn default() -> Self {
        Self {
            feature: None,
            params: json!({}),
            face: false,
            mating: false,
            mating_kind: 0,
            inspect: None,
            left_out: Vec::new(),
            unresolved: Vec::new(),
            leave_out_unresolved: false,
            generated: None,
            canvas: Default::default(),
            plates_open: false,
            material: crate::material_picker::Setting::saved(crate::material_picker::Choice::Member),
        }
    }
}

/// The bolt sizes offered.
const BOLTS: [u32; 10] = [4, 5, 6, 8, 10, 12, 16, 20, 24, 30];
/// The fields under `chamfer` in a plate block.
const CHAMFERS: [&str; 5] = ["corner", "top", "bottom", "hole_top", "hole_bottom"];
/// Checks shown per plate.
const MAX_CHECKS: usize = 10;

pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "frame.end_plate").then(|| (Kind::EndPlate(EndPlate::default()), vec![SelInput::new("ui.end_plate.ends", PLANAR_FACES, true)]))
}

/// `v`'s object member `key`, made an object when it is missing or not one.
fn object<'a>(v: &'a mut Value, key: &str) -> Option<&'a mut Map<String, Value>> {
    let m = v.as_object_mut()?;
    let slot = m.entry(key.to_string()).or_insert_with(|| json!({}));
    if !slot.is_object() {
        *slot = json!({});
    }
    slot.as_object_mut()
}

/// Apply one property edit to the params. The active plate (`face`) takes the thickness, the
/// chamfers, `hole`, `edge_limit` and `slot`; `bolt` is the type's; `vertical` turns every hole's
/// slot. An empty text takes the field out (its default).
pub fn set_field(params: &mut Value, face: bool, field: &str, value: Value) {
    let clear = value.as_str().is_some_and(|s| s.trim().is_empty());
    let put = |m: &mut Map<String, Value>| {
        if clear {
            m.remove(field);
        } else {
            m.insert(field.to_string(), value.clone());
        }
    };
    match field {
        "vertical" => {
            for hole in params.get_mut("holes").and_then(Value::as_array_mut).into_iter().flatten() {
                if let Some(h) = hole.as_object_mut() {
                    h.insert("vertical".into(), value.clone());
                }
            }
        }
        "bolt" => {
            if let Some(m) = params.as_object_mut() {
                put(m);
            }
        }
        "slot" if !face => {
            if let Some(m) = params.as_object_mut() {
                put(m);
            }
        }
        _ => {
            let plate = object(params, if face { "face_plate" } else { "plate" });
            if CHAMFERS.contains(&field) {
                if let Some(m) = plate.and_then(|p| {
                    let c = p.entry("chamfer").or_insert_with(|| json!({}));
                    c.as_object_mut()
                }) {
                    put(m);
                }
            } else if let Some(m) = plate {
                put(m);
            }
        }
    }
}

/// The text of one property of the active plate, as [`set_field`] writes it.
fn field(params: &Value, face: bool, field: &str) -> String {
    let plate = if face { "face_plate" } else { "plate" };
    let v = match field {
        "bolt" => params.get("bolt"),
        "slot" if !face => params.get("slot"),
        f if CHAMFERS.contains(&f) => params.get(plate).and_then(|p| p.get("chamfer")).and_then(|c| c.get(f)),
        f => params.get(plate).and_then(|p| p.get(f)),
    };
    text(v)
}

/// A field's value as its row shows it.
fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The end plate's hole size: its own, else its bolt's clearance. None for a bolt that names a
/// parameter (no size here): the engine then makes the end plate's.
fn end_hole(m: &Map<String, Value>) -> Option<Value> {
    if let Some(hole) = m.get("plate").and_then(|p| p.get("hole")) {
        return Some(hole.clone());
    }
    let bolt = m.get("bolt").map_or(Some(16.0), |b| crate::end_plate_geom::num(Some(b), &Default::default()))?;
    Some(json!(mm(solidcraft_engine::doc::end_plate::clearance(bolt))))
}

/// Tick (`on`): the face plate starts as a copy of the end plate, with the end plate's hole size
/// (its bolt's clearance unless it has its own) and slot fixed as its own, and unticks the Mating
/// Surface. Untick: no face plate.
pub fn set_face_plate(params: &mut Value, on: bool) {
    let Some(m) = params.as_object_mut() else { return };
    if !on {
        m.remove("face_plate");
        return;
    }
    let Some(mut fp) = m.get("plate").and_then(Value::as_object).cloned() else { return };
    if let Some(hole) = end_hole(m) {
        fp.insert("hole".into(), hole);
    }
    fp.insert("slot".into(), m.get("slot").cloned().unwrap_or_else(|| json!("0 mm")));
    m.insert("face_plate".into(), Value::Object(fp));
    // A face plate takes the Mating Surface off: null, as left out a redefine would keep it.
    m.insert("mating".into(), Value::Null);
}

/// Whether the Mating Surface is ticked.
pub fn mating_on(params: &Value) -> bool {
    params.get("mating").is_some_and(Value::is_object)
}

/// Tick (`on`): the Mating Surface's holes start as the end plate's (its hole size and slot fixed
/// as their own, no chamfers), and the face plate goes. Untick: `null`, which takes an edited
/// type's off (left out, a redefine keeps it).
pub fn set_mating(params: &mut Value, on: bool) {
    let Some(m) = params.as_object_mut() else { return };
    if !on {
        m.insert("mating".into(), Value::Null);
        return;
    }
    let mut mating = json!({"slot": m.get("slot").cloned().unwrap_or_else(|| json!("0 mm")), "hole_top": "0 mm", "hole_bottom": "0 mm"});
    if let Some(hole) = end_hole(m) {
        mating["hole"] = hole;
    }
    m.remove("face_plate");
    m.insert("mating".into(), mating);
}

/// One Mating Surface field (`hole`, `slot`, `hole_top`, `hole_bottom`) set; an empty text takes
/// it out (its default).
fn set_mating_field(params: &mut Value, key: &str, value: Value) {
    let Some(m) = params.get_mut("mating").and_then(Value::as_object_mut) else { return };
    if value.as_str().is_some_and(|s| s.trim().is_empty()) {
        m.remove(key);
    } else {
        m.insert(key.into(), value);
    }
}

/// `x` mm as the engine writes it.
pub(crate) fn mm(x: f64) -> String {
    format!("{} mm", (x * 1e4).round() / 1e4 + 0.0)
}

/// A new type has no plate block until the preview has the section: then it gets the engine's
/// defaults (the section's bounding box and 20 mm all round, 10 mm thick, no chamfers, an M16
/// bolt, round holes), shown as an edited type shows them. The preview does not change. The sides
/// it gave are kept in `generated`: a first end of another section moves each one still as it
/// gave it. An edited type's plate (none `generated`) is its own.
fn fill_plate(params: &mut Value, inspect: &Value, generated: &mut Option<Value>) {
    if params.get("plate").is_some() && generated.is_none() {
        return;
    }
    // Turning the first end turns the plate, never fits it to the section as the turned plate sees it.
    if generated.is_some() && inspect.pointer("/ends/0/turn").and_then(Value::as_f64).is_some_and(|t| t != 0.0) {
        return;
    }
    let outline = inspect.pointer("/section/0").and_then(Value::as_array).into_iter().flatten();
    let points = outline.filter_map(|q| Some([q.get(0)?.as_f64()?, q.get(1)?.as_f64()?]));
    let (lo, hi) = points
        .fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])]));
    if !lo.iter().chain(&hi).all(|v| v.is_finite()) {
        return;
    }
    let sides = json!({"x0": mm(lo[0] - 20.0), "x1": mm(hi[0] + 20.0), "y0": mm(lo[1] - 20.0), "y1": mm(hi[1] + 20.0)});
    let old = generated.replace(sides.clone());
    if let Some(plate) = params.get_mut("plate").and_then(Value::as_object_mut) {
        for key in ["x0", "x1", "y0", "y1"] {
            if plate.get(key) == old.as_ref().and_then(|o| o.get(key)) {
                plate.insert(key.into(), sides[key].clone());
            }
        }
    } else if let Some(m) = params.as_object_mut() {
        let chamfer: Map<String, Value> = CHAMFERS.iter().map(|k| ((*k).to_string(), json!("0 mm"))).collect();
        let mut plate = sides;
        if let Some(p) = plate.as_object_mut() {
            p.insert("thickness".into(), json!("10 mm"));
            p.insert("chamfer".into(), Value::Object(chamfer));
        }
        m.insert("plate".into(), plate);
        m.entry("bolt").or_insert_with(|| json!("16 mm"));
        m.entry("slot").or_insert_with(|| json!("0 mm"));
    }
}

/// The inspect reply's checks to show, as (level, text): the Mating Surface's lines (first) about
/// the kind of mating face shown (`kind`) or about no one kind, at most [`MAX_CHECKS`] of them, and
/// after them how many other kinds are in conflict; at most MAX_CHECKS lines each for the end plate
/// and the face plate (whose start "Face plate: "), the final line (the placeholder note) always
/// kept and counted with the end plate's.
fn shown_checks(inspect: &Value, kind: usize) -> Vec<(String, String)> {
    let shown = |c: &&Value| c["mating"] != true || c.get("kind").and_then(Value::as_u64).is_none_or(|k| k == kind as u64);
    let all: Vec<(String, String, bool)> = inspect
        .get("checks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(shown)
        .map(|c| (c["level"].as_str().unwrap_or("info").to_string(), c["text"].as_str().unwrap_or("").to_string(), c["mating"] == true))
        .collect();
    let Some((last, rest)) = all.split_last() else { return Vec::new() };
    // The end plate's, the face plate's and the Mating Surface's.
    let mut counts = [1, 0, 0];
    let mut out: Vec<(String, String)> = rest
        .iter()
        .filter(|(_, text, mating)| {
            let bucket = if *mating { 2 } else { usize::from(text.starts_with("Face plate: ")) };
            counts.get_mut(bucket).is_some_and(|n| {
                *n += 1;
                *n <= MAX_CHECKS
            })
        })
        .map(|(level, text, _)| (level.clone(), text.clone()))
        .collect();
    if let Some(others) = crate::end_plate_canvas::others_in_conflict(Some(inspect), kind) {
        let at = counts.get(2).map_or(0, |n| (*n).min(MAX_CHECKS)).min(out.len());
        out.insert(at, ("warn".into(), others));
    }
    out.push((last.0.clone(), last.1.clone()));
    out
}

/// The type's plates, as (name, built): an end's plate body, or `<mark>.<number>` while that
/// end is skipped.
fn placed(inspect: &Value) -> Vec<(String, bool)> {
    inspect.get("ends").and_then(Value::as_array).into_iter().flatten().map(|e| end_plate_name(inspect, e)).collect()
}

/// One end's plate in an inspect reply, as [`placed`] names it.
fn end_plate_name(inspect: &Value, end: &Value) -> (String, bool) {
    match end["body"].as_str() {
        Some(body) => (body.to_string(), true),
        None => (format!("{}.{}", inspect["mark"].as_str().unwrap_or(""), end["number"].as_u64().unwrap_or(0)), false),
    }
}

/// A Member Ends row's text: its end plate's name, then the `member` face's own label. That label
/// alone for an end left out, and while no preview has named the plates of these picks.
pub(crate) fn row_label(k: &EndPlate, picked: &[Sel], item: &Sel, member: String) -> String {
    let name = k.inspect.as_ref().and_then(|i| Some(end_plate_name(i, end_of(i, picked, item)?).0));
    match name {
        Some(name) => format!("{name} · {member}"),
        None => member,
    }
}

/// Why a pick into Member Ends is refused: an end the type can't take, by the engine's rules
/// ([`solidcraft_engine::cmd::end_plate_refusal`]). A face already picked goes through: the pick
/// takes it out.
pub(crate) fn refused_end(s: &solidcraft_engine::Session, k: &EndPlate, inputs: &[SelInput], sel: &Sel) -> Option<String> {
    let Sel::Face { body, index, point } = sel else { return None };
    let picked = crate::selection::items(inputs, 0);
    if picked.iter().any(|p| is_face(p, body, *index)) {
        return None;
    }
    let picks: Vec<Value> = picked.iter().filter_map(face_pick).collect();
    let why = solidcraft_engine::cmd::end_plate_refusal(s, k.feature, &picks, &json!({"face": point, "body": body, "index": index}))?;
    Some(tr!("ui.end_plate.pick_refused", reason = &why).to_string())
}

/// A face pick as `frame.end_plate`'s `faces` take one; none for any other pick.
fn face_pick(sel: &Sel) -> Option<Value> {
    let Sel::Face { body, index, point } = sel else { return None };
    Some(json!({"face": point, "body": body, "index": index}))
}

/// Whether `end`, one of the params' `faces`, is the pick `sel`.
fn is_end(end: &Value, sel: &Sel) -> bool {
    matches!(sel, Sel::Face { body, index, .. } if end["body"] == json!(body) && end["index"] == json!(index))
}

/// How far the plates of the picked end `sel` are turned, in degrees (0: not); none for a pick
/// that is no face.
pub(crate) fn end_turn(k: &EndPlate, sel: &Sel) -> Option<f64> {
    face_pick(sel)?;
    let ends = k.params.get("faces").and_then(Value::as_array).into_iter().flatten();
    Some(ends.filter(|e| is_end(e, sel)).find_map(|e| e.get("turn")?.as_f64()).unwrap_or(0.0))
}

/// Turns the plates of the picked end `sel` to `degrees`, kept within one turn as the command
/// takes it: 400 typed is 40, and a whole turn none.
pub(crate) fn set_end_turn(k: &mut EndPlate, sel: &Sel, degrees: f64) {
    let (Some(pick), Some(params)) = (face_pick(sel), k.params.as_object_mut()) else { return };
    let turn = degrees.rem_euclid(360.0) % 360.0;
    let Some(ends) = params.entry("faces").or_insert_with(|| json!([])).as_array_mut() else { return };
    if !ends.iter().any(|e| is_end(e, sel)) {
        ends.push(pick);
    }
    if let Some(end) = ends.iter_mut().find(|e| is_end(e, sel)).and_then(Value::as_object_mut) {
        if turn == 0.0 {
            end.remove("turn");
        } else {
            end.insert("turn".into(), json!(turn));
        }
    }
}

/// Whether `sel` is the face `body`'s face `index` (wherever on it the pick landed).
fn is_face(sel: &Sel, body: &str, index: usize) -> bool {
    matches!(sel, Sel::Face { body: b, index: i, .. } if b == body && *i == index)
}

/// An end the view lights: its body, its face's index as the preview built the design, and a
/// point on that face.
pub(crate) type LitEnd = (String, usize, [f64; 3]);

/// The faces of an inspect reply's `fitting` ends that aren't picked: what the view lights. The
/// picks are numbered as the design numbers them, and the preview can give a free end of a member
/// it rebuilt the number of the picked one: that end stays.
fn fitting_faces(app: &SolveApp, inspect: &Value, picked: &[Sel]) -> Vec<LitEnd> {
    let fitting = inspect.get("fitting").and_then(Value::as_array).into_iter().flatten();
    fitting
        .filter_map(|f| {
            let point = [f["point"].get(0)?.as_f64()?, f["point"].get(1)?.as_f64()?, f["point"].get(2)?.as_f64()?];
            Some((f["body"].as_str()?.to_string(), usize::try_from(f["index"].as_u64()?).ok()?, point))
        })
        .filter(|(body, index, at)| {
            !picked.iter().any(|s| is_face(s, body, *index)) || design_face(app, body, *index, (*at).into()).is_some_and(|i| i != *index)
        })
        .collect()
}

/// The member ends the open Endplate Connector editor would fit and has not picked: the view
/// lights them (`viewport::build_highlight`).
pub(crate) fn lit_ends(app: &SolveApp) -> Vec<LitEnd> {
    match app.dialog.as_ref().map(|d| (&d.kind, &d.inputs)) {
        Some((Kind::EndPlate(EndPlate { inspect: Some(inspect), .. }), inputs)) => fitting_faces(app, inspect, crate::selection::items(inputs, 0)),
        _ => Vec::new(),
    }
}

/// The plate of the Member Ends row under the pointer, by its body's name: the face plate's on
/// the Face Plate tab. The view lights it (`viewport::build_highlight`), as the plate covers the
/// end face the row lights; so is the plate of the row a click marked. None for an end left out
/// or skipped (its end face stays lit), and while the reply is from before the last pick.
pub(crate) fn hovered_plate(app: &SolveApp) -> Option<&str> {
    let d = app.dialog.as_ref()?;
    let (Kind::EndPlate(EndPlate { inspect: Some(inspect), face, .. }), Some((0, hovered))) = (&d.kind, d.list_hover.as_ref().or(d.marked.as_ref()))
    else {
        return None;
    };
    plate_of(inspect, crate::selection::items(&d.inputs, 0), hovered, *face)
}

/// The Member Ends pick whose end has the plate `body` (its end plate or face plate): the row lit
/// when the pointer is on that plate in the view.
pub(crate) fn row_of_plate(app: &SolveApp, body: &str) -> Option<Sel> {
    let d = app.dialog.as_ref()?;
    let Kind::EndPlate(EndPlate { inspect: Some(inspect), .. }) = &d.kind else { return None };
    let picked = crate::selection::items(&d.inputs, 0);
    picked.iter().find(|s| [false, true].into_iter().any(|face| plate_of(inspect, picked, s, face) == Some(body))).cloned()
}

/// The plate of the pick `hovered` in an inspect reply.
fn plate_of<'a>(inspect: &'a Value, picked: &[Sel], hovered: &Sel, face: bool) -> Option<&'a str> {
    end_of(inspect, picked, hovered)?.get(if face { "face_body" } else { "body" })?.as_str()
}

/// The end of the pick `item` in an inspect reply: the picks the feature left out have no end, so
/// pick i is end i less those left out before it.
fn end_of<'a>(inspect: &'a Value, picked: &[Sel], item: &Sel) -> Option<&'a Value> {
    let i = picked.iter().position(|s| s == item)?;
    let left_out: Vec<usize> = inspect
        .get("left_out")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| usize::try_from(l.get("index")?.as_u64()?).ok())
        .collect();
    let ends = inspect.get("ends").and_then(Value::as_array)?;
    if left_out.contains(&i) || ends.len().saturating_add(left_out.len()) != picked.len() {
        return None;
    }
    ends.get(i.checked_sub(left_out.iter().filter(|&&l| l < i).count())?)
}

/// The face of `body` through `point` on the design as it is: the lit ends are numbered as the
/// preview built the design, which rebuilds a member whose other end has a plate (as
/// `viewport::build_highlight` finds them again).
fn design_face(app: &SolveApp, body: &str, index: usize, point: solidcraft_kernel::api::Vec3) -> Option<usize> {
    use solidcraft_engine::geom::prelude::*;
    let st = app.session.model.state();
    let b = st.body(body)?;
    let on = |i: usize| {
        b.body
            .planar_face(i)
            .is_some_and(|pl| solidcraft_kernel::affine::distance_along(pl.origin.into(), pl.normal().into(), point.into()).abs() < 1e-6)
    };
    if on(index) { Some(index) } else { (0..b.body.face_count()).find(|&i| on(i)) }
}

/// Apply to N | Remove from N: Apply puts every lit end into Member Ends, as picks one by one would
/// (one Undo step); Remove takes out all but the first end, the one that set the type. Each is
/// disabled with nothing to do.
fn ends_buttons(app: &SolveApp, host: &mut impl ToolBody, k: &EndPlate, inputs: &mut [SelInput], undo: &mut crate::dialog_drag_undo::DragUndo) {
    let picked = crate::selection::items(inputs, 0);
    let room = solidcraft_engine::doc::end_plate::MAX_ENDS.saturating_sub(picked.len());
    // Numbered as the design numbers them; while the reply is from before the last pick, an end
    // picked since can still be lit under the preview's number, so picked ends are dropped here.
    let lit: Vec<Sel> = k
        .inspect
        .as_ref()
        .map(|i| fitting_faces(app, i, picked))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(body, index, [x, y, z])| {
            let point = solidcraft_kernel::api::Vec3::new(x, y, z);
            Some(Sel::Face { index: design_face(app, &body, index, point)?, body, point })
        })
        .filter(|sel| !matches!(sel, Sel::Face { body, index, .. } if picked.iter().any(|p| is_face(p, body, *index))))
        .take(room)
        .collect();
    let counts = [lit.len(), picked.len().saturating_sub(1)];
    let apply = tr!(app, "ui.end_plate.apply_to", n = &counts[0].to_string()).to_string();
    let remove = tr!(app, "ui.end_plate.remove_from", n = &counts[1].to_string()).to_string();
    let clicked = host.end_plate_ends([&apply, &remove], counts.map(|n| n > 0));
    if clicked[0] {
        // One pass by the engine's rules, each end that fits counted picked for the next.
        let picks: Vec<Value> = picked.iter().filter_map(face_pick).collect();
        let tried: Vec<Value> = lit.iter().filter_map(face_pick).collect();
        let refusals = solidcraft_engine::cmd::end_plate_refusals(&app.session, k.feature, &picks, &tried);
        if let Some(input) = inputs.first_mut() {
            for (sel, why) in lit.iter().zip(refusals) {
                if why.is_some() {
                    continue;
                }
                // Only ever added: an end already in stays (a toggle would take it out).
                for p in crate::viewport::picked_selection(&app.session, sel) {
                    let Sel::Face { body, index, .. } = &p else { continue };
                    if !input.items.iter().any(|x| is_face(x, body, *index)) {
                        input.items.push(p);
                    }
                }
            }
        }
        undo.picked();
    }
    if clicked[1]
        && let Some(input) = inputs.first_mut()
    {
        input.items.truncate(1);
        undo.picked();
    }
}

/// One property of the active plate as an expression row: Enter in it.
fn edit(host: &mut impl ToolBody, params: &mut Value, face: bool, label: &str, key: &str) -> bool {
    let mut text = field(params, face, key);
    let before = text.clone();
    let id = format!("end_plate_{key}");
    let enter = host.show([Field::expr(&id, label, &mut text, "")]);
    if text != before {
        set_field(params, face, key, json!(text));
    }
    enter
}

/// A hole field (`hole`, `slot`, `hole_top`, `hole_bottom`) of the plate edited, or of the Mating
/// Surface (`mating`).
fn edit_hole(host: &mut impl ToolBody, params: &mut Value, face: bool, mating: bool, label: &str, key: &str) -> bool {
    if !mating {
        return edit(host, params, face, label, key);
    }
    let mut typed = text(params.get("mating").and_then(|m| m.get(key)));
    let before = typed.clone();
    let enter = host.show([Field::expr(&format!("end_plate_{key}"), label, &mut typed, "")]);
    if typed != before {
        set_mating_field(params, key, json!(typed));
    }
    enter
}

/// The inspect reply's Mating Faces line: its kinds of mating face, their ends and the kinds with
/// conflicts (when any kind has one), and whether any kind has one. None before the reply has them.
fn mating_faces(app: &SolveApp, inspect: &Value) -> Option<(String, bool)> {
    let kinds = inspect.get("mating")?.as_array()?;
    let ends: usize = kinds.iter().map(|k| k["ends"].as_array().map_or(0, Vec::len)).sum();
    let conflicts = kinds.iter().filter(|k| k["conflicts"].as_u64().is_some_and(|c| c > 0)).count();
    let kinds = match kinds.len() {
        1 => tr!(app, "ui.end_plate.mating_kinds_one").to_string(),
        n => tr!(app, "ui.end_plate.mating_kinds_other", n = &n.to_string()).to_string(),
    };
    let ends = match ends {
        1 => tr!(app, "ui.end_plate.mating_ends_one").to_string(),
        n => tr!(app, "ui.end_plate.mating_ends_other", n = &n.to_string()).to_string(),
    };
    let line = match conflicts {
        0 => tr!(app, "ui.end_plate.mating_faces_clear", kinds = &kinds, ends = &ends).to_string(),
        n => tr!(app, "ui.end_plate.mating_faces", kinds = &kinds, ends = &ends, conflicts = &n.to_string()).to_string(),
    };
    Some((line, conflicts > 0))
}

/// The kind of mating face shown, as (Showing, Thickness): its ends and label, and its wall (both
/// walls of a tube).
fn mating_shown(app: &SolveApp, inspect: &Value, kind: usize) -> Option<(String, String)> {
    let k = inspect.get("mating")?.get(kind)?;
    let mark = inspect["mark"].as_str().unwrap_or("");
    let ends = k["ends"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(|n| format!("{mark}.{n}")).collect::<Vec<_>>();
    let showing = format!("{} · {}", ends.join(", "), k["label"].as_str().unwrap_or(""));
    let t = mm(k["thickness"].as_f64().filter(|t| t.is_finite())?);
    let t = if k["tube"].as_bool() == Some(true) { tr!(app, "ui.end_plate.two_walls", t = &t).to_string() } else { t };
    Some((showing, tr!(app, "ui.end_plate.thickness_from_member", t = &t).to_string()))
}

pub(crate) fn rows(
    app: &mut SolveApp,
    host: &mut impl ToolBody,
    k: &mut EndPlate,
    inputs: &mut [SelInput],
    extra: &mut Map<String, Value>,
    undo: &mut crate::dialog_drag_undo::DragUndo,
) -> bool {
    let mut enter = crate::dialogs::name_row(host, extra);
    // The preview's reply: the last good one stays while the next computes.
    if let Some(report) = app.preview.report.as_ref().filter(|r| r.get("mark").is_some()) {
        k.left_out = report
            .get("left_out")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|l| {
                let n = l["index"].as_u64().unwrap_or(0) + 1;
                tr!(app, "ui.end_plate.left_out", n = &n.to_string(), reason = l["reason"].as_str().unwrap_or("")).to_string()
            })
            .collect();
        fill_plate(&mut k.params, report, &mut k.generated);
        // A kind no longer in the reply (a split, an end taken out): back to the first.
        if report.get("mating").and_then(Value::as_array).is_none_or(|m| k.mating_kind >= m.len()) {
            k.mating_kind = 0;
        }
        k.inspect = Some(report.clone());
    }
    ends_buttons(app, host, k, inputs, undo);
    // Until the user decides, OK keeps the saved ends: picks alone never drop one not found.
    if !k.unresolved.is_empty() {
        host.show([Field::hint("end_plate_unresolved", &unresolved(app, k))]);
        let label = tr!(app, "ui.end_plate.leave_out_unresolved");
        host.show([Field::toggle("end_plate_leave_out_unresolved", label, &mut k.leave_out_unresolved)]);
    }
    let ty = k.inspect.as_ref().map_or_else(
        || tr!(app, "ui.end_plate.new_type").to_string(),
        |i| format!("{} · {}", i["mark"].as_str().unwrap_or(""), i["variant"].as_str().unwrap_or("")),
    );
    host.show([Field::value("end_plate_type", tr!(app, "ui.end_plate.type"), &ty)]);
    if let Some(inspect) = &k.inspect {
        let names: Vec<String> = placed(inspect)
            .into_iter()
            .map(|(name, built)| if built { name } else { tr!(app, "ui.end_plate.skipped", name = &name).to_string() })
            .collect();
        host.end_plate_plates(tr!(app, "ui.end_plate.placed"), &names, &mut k.plates_open);
    }
    let members = crate::material_picker::members(&app.session, crate::selection::items(inputs, 0));
    crate::material_picker::row(&app.session, host, "end_plate_material", &mut k.material, Some(&members));
    for (i, line) in k.left_out.iter().enumerate() {
        host.show([Field::warning(&format!("end_plate_left_out_{i}"), line)]);
    }
    if k.params.get("plate").is_none() {
        host.show([Field::status("end_plate_pick_first", tr!(app, "ui.end_plate.pick_first"))]);
        return enter;
    }
    // Face Plate and Mating Surface: ticking one unticks the other; both may be off.
    let was = [k.params.get("face_plate").is_some(), mating_on(&k.params)];
    let mut on = was;
    host.show([Field::toggle("end_plate_face_plate", tr!(app, "ui.end_plate.face_plate"), &mut on[0])]);
    host.show([Field::toggle("end_plate_mating", tr!(app, "ui.end_plate.mating_surface"), &mut on[1])]);
    if on[0] != was[0] {
        set_face_plate(&mut k.params, on[0]);
        k.face = on[0];
    } else if on[1] != was[1] {
        set_mating(&mut k.params, on[1]);
        k.mating = on[1];
    }
    let on = [k.params.get("face_plate").is_some(), mating_on(&k.params)];
    k.face &= on[0];
    k.mating &= on[1];
    if on[0] || on[1] {
        let other = if on[0] { "ui.end_plate.face_plate" } else { "ui.end_plate.mating_surface" };
        let mut second = k.face || k.mating;
        // The field's own id scopes its segments: the sketch's Select | Hole sits in this panel too.
        host.show([Field::binary("end_plate_which", "", &mut second, ["ui.end_plate.end_plate", other])]);
        (k.face, k.mating) = (second && on[0], second && on[1]);
    } else {
        host.show([Field::content("end_plate_heading", Content::Heading("ui.end_plate.end_plate"))]);
    }
    host.end_plate_preview(app, k);
    let (face, mating) = (k.face, k.mating);
    if mating {
        // The member's face, as the preview found it: read, not edited.
        if let Some((line, conflicts)) = k.inspect.as_ref().and_then(|i| mating_faces(app, i)) {
            let label = tr!(app, "ui.end_plate.mating_faces_strip");
            if conflicts {
                // In the warning colour: a row's value can't take one.
                host.show([Field::warning("end_plate_mating_faces", &tr!(app, "ui.end_plate.labelled", label = label, value = &line))]);
            } else {
                host.show([Field::value("end_plate_mating_faces", label, &line)]);
            }
        }
        if let Some((showing, thickness)) = k.inspect.as_ref().and_then(|i| mating_shown(app, i, k.mating_kind)) {
            host.show([Field::value("end_plate_showing", tr!(app, "ui.end_plate.showing"), &showing)]);
            host.show([Field::value("end_plate_mating_thickness", tr!(app, "ui.thickness"), &thickness)]);
        }
    } else {
        enter |= edit(host, &mut k.params, face, tr!(app, "ui.thickness"), "thickness");
        enter |= edit(host, &mut k.params, face, tr!(app, "ui.end_plate.corners"), "corner");
        // Top Chamfer first: Top is the member side (the stored `bottom`, z = 0); Bottom Chamfer is the
        // stored `top` (z = t). The stored names stay as they are for files.
        enter |= edit(host, &mut k.params, face, tr!(app, "ui.end_plate.edge_top"), "bottom");
        enter |= edit(host, &mut k.params, face, tr!(app, "ui.end_plate.edge_bottom"), "top");
    }
    host.show([Field::content("end_plate_holes", Content::Heading("ui.end_plate.holes"))]);
    if face || mating {
        enter |= edit_hole(host, &mut k.params, face, mating, tr!(app, "ui.end_plate.hole"), "hole");
    } else {
        // The bolt from the offered sizes; another (an expression, a size typed in a script) is
        // edited as typed.
        let bolt = field(&k.params, false, "bolt");
        let size = if bolt.is_empty() { Some(16) } else { bolt.trim_end_matches("mm").trim().parse::<u32>().ok() };
        match size.and_then(|b| BOLTS.iter().position(|&x| x == b)) {
            Some(mut i) => {
                let labels: Vec<String> = BOLTS.iter().map(|b| format!("M{b}")).collect();
                let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                host.show([Field::choice("end_plate_bolt", tr!(app, "ui.end_plate.bolts"), &mut i, &labels)]);
                if let Some(b) = BOLTS.get(i).filter(|&&b| Some(b) != size) {
                    set_field(&mut k.params, false, "bolt", json!(format!("{b} mm")));
                }
            }
            None => enter |= edit(host, &mut k.params, false, tr!(app, "ui.end_plate.bolts"), "bolt"),
        }
    }
    // The plate's own, under its hole size: the least a hole's edge keeps from the plate's edge.
    if !mating {
        enter |= edit(host, &mut k.params, face, tr!(app, "ui.end_plate.edge_limit"), "edge_limit");
    }
    enter |= edit_hole(host, &mut k.params, face, mating, tr!(app, "ui.end_plate.slot"), "slot");
    // With no holes yet, the direction new holes will take.
    let vertical = crate::end_plate_canvas::vertical(&k.params, k.canvas.vertical);
    let mut dir = usize::from(vertical);
    host.show([Field::choice(
        "end_plate_slot_direction",
        tr!(app, "ui.end_plate.slot_direction"),
        &mut dir,
        &[tr!(app, "ui.end_plate.horizontal"), tr!(app, "ui.end_plate.vertical")],
    )]);
    if (dir == 1) != vertical {
        k.canvas.vertical = dir == 1;
        set_field(&mut k.params, face, "vertical", json!(dir == 1));
    }
    // The holes the same way: Hole Top Chamfer (member side) is the stored `hole_bottom`. The
    // Mating Surface's own hole chamfers keep theirs: its top is on the mating face.
    let (first, second) = if mating { ("hole_top", "hole_bottom") } else { ("hole_bottom", "hole_top") };
    enter |= edit_hole(host, &mut k.params, face, mating, tr!(app, "ui.end_plate.hole_top"), first);
    enter |= edit_hole(host, &mut k.params, face, mating, tr!(app, "ui.end_plate.hole_bottom"), second);
    if let Some(inspect) = &k.inspect {
        host.show([Field::content("end_plate_checks", Content::Heading("ui.end_plate.checks"))]);
        for (i, (level, text)) in shown_checks(inspect, k.mating_kind).iter().enumerate() {
            let id = format!("end_plate_check_{i}");
            host.show([match level.as_str() {
                "err" => Field::error_status(&id, text),
                "warn" => Field::warning(&id, text),
                _ => Field::status(&id, text),
            }]);
        }
    }
    enter
}

pub fn commands(app: &SolveApp, k: &EndPlate, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let saved = k.params.get("faces").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let faces: Vec<Value> = crate::selection::items(inputs, 0)
        .iter()
        .filter_map(|s| {
            let mut f = face_pick(s)?;
            // A saved end picked again keeps its number in the plate names, and its turn.
            let end = saved.iter().find(|e| is_end(e, s));
            for key in ["number", "turn"] {
                if let Some(v) = end.and_then(|e| e.get(key)) {
                    f[key] = v.clone();
                }
            }
            Some(f)
        })
        .collect();
    if !k.unresolved.is_empty() && !k.leave_out_unresolved {
        return Err(unresolved(app, k));
    }
    if faces.is_empty() {
        return Err(tr!(app, "error.end_plate_faces").into());
    }
    let mut args = k.params.clone();
    if let Value::Object(args) = &mut args {
        args.insert("faces".into(), Value::Array(faces));
        for (key, v) in extra {
            args.entry(key.clone()).or_insert_with(|| v.clone());
        }
    }
    k.material.send(&mut args);
    Ok(vec![("frame.end_plate".into(), args)])
}

/// The preview also inspects the type it builds, for the panel: the edited feature, or the one
/// the new type becomes (the design's next id, which `frame.end_plate` takes).
pub fn preview(app: &SolveApp, k: &EndPlate, cmds: &mut Vec<(String, Value)>) {
    let feature = k.feature.unwrap_or_else(|| app.session.doc.next_id.max(1));
    let mut inspect = json!({ "feature": feature });
    // Only while the Edit Plate window shows the Mating Surface: the kind shown, whose scan lines
    // inspect then asks the kernel for (stepping to another kind asks again).
    if k.canvas.window && crate::end_plate_canvas::mating_view(k) {
        inspect["mating_kind"] = json!(crate::end_plate_canvas::shown_kind(k));
    }
    cmds.push(("frame.end_plate.inspect".into(), inspect));
}

pub fn for_feature(app: &SolveApp, id: u64, kind: &FeatureKind) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::FrameEndPlate { ends, plate, holes, bolt, slot, face, mating, direction, .. } = kind else { return None };
    let (_, mut inputs) = start(app, "frame.end_plate")?;
    // No mark: a redefine keeps the type's own.
    let mut params = json!({
        "plate": serde_json::to_value(plate).ok()?,
        "holes": serde_json::to_value(holes).ok()?,
        "bolt": bolt.to_string(),
        "slot": slot.to_string(),
        "direction": serde_json::to_value(direction).ok()?,
    });
    if let Some(fc) = face {
        let mut fp = serde_json::to_value(&fc.plate).ok()?;
        if let Some(m) = fp.as_object_mut() {
            m.insert("slot".into(), json!(fc.slot.to_string()));
        }
        params["face_plate"] = fp;
    }
    if let Some(m) = mating {
        params["mating"] = serde_json::to_value(m).ok()?;
    }
    let material = app.session.doc.feature(id).map(crate::material_picker::Choice::of).map(crate::material_picker::Setting::saved);
    let mut k = EndPlate { feature: Some(id), material: material.unwrap_or_default(), ..EndPlate::default() };
    let state = app.session.model.state();
    let world = app.session.world_state().ok();
    let mut items = Vec::new();
    let mut faces = Vec::new();
    for end in ends {
        match crate::dialogs_end_cap::face_pick(app, &state, world.as_deref(), &end.plane) {
            Some(sel @ Sel::Face { .. }) => {
                if let Sel::Face { body, index, point } = &sel {
                    let mut face = json!({"face": point, "body": body, "index": index, "number": end.number});
                    if end.turn != 0.0 {
                        face["turn"] = json!(end.turn);
                    }
                    faces.push(face);
                }
                items.push(sel);
            }
            _ => k.unresolved.push(u64::from(end.number)),
        }
    }
    params["faces"] = Value::Array(faces);
    k.params = params;
    // An end not found: the user picks the ends again rather than confirming a shorter list.
    if k.unresolved.is_empty()
        && let Some(input) = inputs.first_mut()
    {
        input.items = items;
    }
    Some((Kind::EndPlate(k), inputs, Map::new()))
}

/// Which saved ends could not be found, and what to do about it.
fn unresolved(app: &SolveApp, k: &EndPlate) -> String {
    let ends = k.unresolved.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    tr!(app, "error.end_plate_unresolved", ends = &ends)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Value {
        json!({
            "plate": {"x0": "-40 mm", "x1": "40 mm", "y0": "-40 mm", "y1": "40 mm", "thickness": "10 mm", "chamfer": {"corner": "0 mm"}},
            "holes": [{"x": "-25 mm", "y": "0 mm"}, {"x": "25 mm", "y": "0 mm", "vertical": false}],
            "bolt": "16 mm",
            "slot": "6 mm",
        })
    }

    #[test]
    fn set_field_writes_thickness_to_the_active_plate() {
        let mut p = params();
        set_face_plate(&mut p, true);
        set_field(&mut p, false, "thickness", json!("12 mm"));
        assert_eq!(p["plate"]["thickness"], "12 mm");
        assert_eq!(p["face_plate"]["thickness"], "10 mm");
        set_field(&mut p, true, "thickness", json!("8 mm"));
        assert_eq!(p["face_plate"]["thickness"], "8 mm");
        assert_eq!(p["plate"]["thickness"], "12 mm");
        // Chamfers go under the active plate's `chamfer`; the slot is the active plate's.
        set_field(&mut p, true, "hole_top", json!("1 mm"));
        assert_eq!(p["face_plate"]["chamfer"]["hole_top"], "1 mm");
        assert!(p["plate"]["chamfer"].get("hole_top").is_none());
        set_field(&mut p, true, "slot", json!("0 mm"));
        assert_eq!((p["face_plate"]["slot"].as_str(), p["slot"].as_str()), (Some("0 mm"), Some("6 mm")));
        assert_eq!(field(&p, true, "slot"), "0 mm");
        assert_eq!(field(&p, false, "slot"), "6 mm");
        // An emptied field goes back to its default.
        set_field(&mut p, false, "corner", json!(" "));
        assert!(p["plate"]["chamfer"].get("corner").is_none());
    }

    #[test]
    fn ticking_face_plate_copies_the_end_plate() {
        let mut p = params();
        set_face_plate(&mut p, true);
        let fp = &p["face_plate"];
        for key in ["x0", "x1", "y0", "y1", "thickness", "chamfer"] {
            assert_eq!(fp[key], p["plate"][key], "{key}");
        }
        // The end plate's hole (the bolt's clearance) and slot, as the face plate's own.
        assert_eq!(fp["hole"], "18 mm");
        assert_eq!(fp["slot"], "6 mm");
        // An end plate hole given explicitly is copied as it is.
        p["plate"]["hole"] = json!("20 mm");
        set_face_plate(&mut p, true);
        assert_eq!(p["face_plate"]["hole"], "20 mm");
        set_face_plate(&mut p, false);
        assert!(p.get("face_plate").is_none());
    }

    #[test]
    fn slot_direction_turns_every_hole() {
        let mut p = params();
        set_field(&mut p, false, "vertical", json!(true));
        assert!(p["holes"].as_array().unwrap().iter().all(|h| h["vertical"] == true));
        set_field(&mut p, true, "vertical", json!(false));
        assert!(p["holes"].as_array().unwrap().iter().all(|h| h["vertical"] == false));
    }

    #[test]
    fn end_plate_checks_show_ten_lines_per_plate_and_the_last() {
        let mut checks: Vec<Value> = (0..14).map(|i| json!({"level": "warn", "text": format!("Hole {i}")})).collect();
        checks.extend((0..12).map(|i| json!({"level": "warn", "text": format!("Face plate: Hole {i}")})));
        checks.push(json!({"level": "info", "text": "These checks are placeholders; the standards rules come later"}));
        let shown = shown_checks(&json!({ "checks": checks }), 0);
        assert_eq!(shown.iter().filter(|(_, t)| t.starts_with("Hole")).count(), 9);
        assert_eq!(shown.iter().filter(|(_, t)| t.starts_with("Face plate: ")).count(), 10);
        assert!(shown.last().is_some_and(|(l, t)| l == "info" && t.starts_with("These checks are placeholders")));
    }

    /// The Mating Surface's lines are a bucket of their own, ahead of the plate's, which they never
    /// crowd out: the shown kind's and those about no one kind, then the other kinds in conflict.
    #[test]
    fn end_plate_mating_checks_show_the_kind_shown_in_their_own_bucket() {
        crate::i18n::install();
        let line = |text: String, kind: Option<u64>| json!({"level": "warn", "text": text, "mating": true, "kind": kind});
        let mut checks: Vec<Value> = (0..12).map(|i| line(format!("EP-1.1: hole {i} sits on the root radius"), Some(0))).collect();
        checks.extend((0..3).map(|i| line(format!("EP-1.2: hole {i} sits off the member"), Some(1))));
        checks.push(line("EP-1.3: couldn't check the mating face".into(), None));
        checks.extend((0..9).map(|i| json!({"level": "warn", "text": format!("Hole {i}")})));
        checks.push(json!({"level": "info", "text": "These checks are placeholders"}));
        let kind = |conflicts: u64| json!({"label": "", "ends": [1], "conflicts": conflicts});
        let inspect = json!({"checks": checks, "mating": [kind(12), kind(3), kind(0)]});
        let texts = |kind: usize| shown_checks(&inspect, kind).into_iter().map(|(_, t)| t).collect::<Vec<_>>();
        // Ten of the shown kind's twelve, then the other kind in conflict; the plate's own all stay.
        let shown = texts(0);
        assert_eq!(shown.iter().filter(|t| t.starts_with("EP-1.1:")).count(), 10, "{shown:?}");
        assert!(!shown.iter().any(|t| t.starts_with("EP-1.2:")), "{shown:?}");
        assert_eq!(shown.get(10).map(String::as_str), Some("1 other mating face in conflict"), "{shown:?}");
        assert_eq!(shown.iter().filter(|t| t.starts_with("Hole")).count(), 9, "{shown:?}");
        // The other kind: its three and the line about no one kind.
        let shown = texts(1);
        assert_eq!(
            shown.iter().take(4).cloned().collect::<Vec<_>>(),
            [
                "EP-1.2: hole 0 sits off the member",
                "EP-1.2: hole 1 sits off the member",
                "EP-1.2: hole 2 sits off the member",
                "EP-1.3: couldn't check the mating face",
            ]
        );
        assert_eq!(shown.get(4).map(String::as_str), Some("1 other mating face in conflict"), "{shown:?}");
        // A kind with no conflicts: both others.
        assert!(texts(2).contains(&"2 other mating faces in conflict".to_string()), "{:?}", texts(2));
    }

    #[test]
    fn end_plate_lights_the_fitting_ends_not_picked_and_lists_its_plates() {
        let inspect = json!({
            "mark": "EP-1",
            "ends": [{"number": 1, "body": "EP-1.1"}, {"number": 3, "body": null}],
            "fitting": [{"body": "Post", "index": 1, "point": [0, 0, 0]}, {"body": "Post2", "index": 4, "point": [200, 0, 0]}],
        });
        let picked = [Sel::Face { body: "Post2".into(), index: 4, point: solidcraft_kernel::api::Vec3::new(200.0, 0.0, 0.0) }];
        let h = crate::scenario::Harness::new();
        assert_eq!(fitting_faces(&h.app, &inspect, &picked), vec![("Post".to_string(), 1, [0.0, 0.0, 0.0])]);
        assert_eq!(fitting_faces(&h.app, &json!({}), &[]), vec![]);
        assert_eq!(placed(&inspect), vec![("EP-1.1".to_string(), true), ("EP-1.3".to_string(), false)]);
    }

    #[test]
    fn a_hovered_pick_maps_to_its_ends_plate_past_the_picks_left_out() {
        let pick = |i: usize| Sel::Face { body: "Post".into(), index: i, point: solidcraft_kernel::api::Vec3::new(0.0, 0.0, 0.0) };
        let picked = [pick(0), pick(1), pick(2)];
        let inspect = json!({
            "ends": [{"number": 1, "body": "EP-1.1", "face_body": "EP-1.1 FP"}, {"number": 2, "body": null, "face_body": null}],
            "left_out": [{"index": 0, "reason": "another profile"}],
        });
        assert_eq!(plate_of(&inspect, &picked, &picked[0], false), None, "left out: no plate");
        assert_eq!(plate_of(&inspect, &picked, &picked[1], false), Some("EP-1.1"));
        assert_eq!(plate_of(&inspect, &picked, &picked[1], true), Some("EP-1.1 FP"));
        assert_eq!(plate_of(&inspect, &picked, &picked[2], false), None, "skipped: no plate");
        assert_eq!(plate_of(&inspect, &picked[..2], &picked[1], false), None, "a reply from other picks lights nothing");
    }

    #[test]
    fn a_new_end_plate_gets_the_default_plate_from_the_section() {
        let mut p = json!({});
        fill_plate(&mut p, &json!({"section": [[[-20.0, -30.0], [20.0, -30.0], [20.0, 30.0], [-20.0, 30.0]]]}), &mut None);
        assert_eq!(
            (&p["plate"]["x0"], &p["plate"]["x1"], &p["plate"]["y0"], &p["plate"]["y1"]),
            (&json!("-40 mm"), &json!("40 mm"), &json!("-50 mm"), &json!("50 mm"))
        );
        assert_eq!(
            (field(&p, false, "thickness"), field(&p, false, "corner"), field(&p, false, "hole_bottom")),
            ("10 mm".into(), "0 mm".into(), "0 mm".into())
        );
        assert_eq!((field(&p, false, "bolt"), field(&p, false, "slot")), ("16 mm".into(), "0 mm".into()));
        // A bolt already chosen stays.
        let mut p = json!({"bolt": "20 mm"});
        fill_plate(&mut p, &json!({"section": [[[-20.0, -30.0], [20.0, 30.0]]]}), &mut None);
        assert_eq!(p["bolt"], "20 mm");
    }

    /// Ends of the same profile are told apart by their plates' names; a skipped end has its number,
    /// one left out only its member.
    #[test]
    fn a_member_ends_row_starts_with_its_plates_name() {
        let picks: Vec<Sel> = (0..3).map(|index| Sel::Face { body: "Tube".into(), index, point: Default::default() }).collect();
        let mut k = EndPlate::default();
        let rows = |k: &EndPlate| picks.iter().map(|p| row_label(k, &picks, p, "Tube".into())).collect::<Vec<_>>();
        assert_eq!(rows(&k), ["Tube", "Tube", "Tube"], "no preview yet");
        k.inspect = Some(json!({"mark": "EP-4", "left_out": [{"index": 1}], "ends": [{"number": 2, "body": "EP-4.2"}, {"number": 5, "body": null}]}));
        assert_eq!(rows(&k), ["EP-4.2 · Tube", "Tube", "EP-4.5 · Tube"]);
    }

    /// A turned first end turns its plate: the section its plate sees moves none of the sides.
    #[test]
    fn turning_the_first_end_of_a_new_type_keeps_its_plate() {
        let mut p = json!({});
        let mut generated = None;
        fill_plate(&mut p, &json!({"section": [[[-20.0, -50.0], [20.0, 50.0]]], "ends": [{"turn": 0.0}]}), &mut generated);
        let was = p.clone();
        fill_plate(&mut p, &json!({"section": [[[-50.0, -20.0], [50.0, 20.0]]], "ends": [{"turn": 90.0}]}), &mut generated);
        assert_eq!(p, was);
    }

    #[test]
    fn a_new_end_plates_first_end_of_another_section_moves_the_sides_not_edited() {
        // A 40 tube first, then a 50 × 100 beam in its place; the user had typed the left side.
        let (mut p, mut generated) = (json!({}), None);
        fill_plate(&mut p, &json!({"section": [[[-20.0, -20.0], [20.0, 20.0]]]}), &mut generated);
        set_field(&mut p, false, "x0", json!("-45 mm"));
        set_field(&mut p, false, "thickness", json!("12 mm"));
        fill_plate(&mut p, &json!({"section": [[[-25.0, -50.0], [25.0, 50.0]]]}), &mut generated);
        let sides = ["x0", "x1", "y0", "y1"].map(|k| field(&p, false, k));
        assert_eq!(sides, ["-45 mm", "45 mm", "-70 mm", "70 mm"].map(String::from));
        assert_eq!(field(&p, false, "thickness"), "12 mm");
        // An edited type's plate is its own: nothing generated, nothing moved.
        let mut p = params();
        let before = p.clone();
        fill_plate(&mut p, &json!({"section": [[[-25.0, -50.0], [25.0, 50.0]]]}), &mut None);
        assert_eq!(p, before);
    }

    #[test]
    fn an_edit_keeps_a_saved_end_not_found_until_the_user_leaves_it_out() {
        let h = crate::scenario::Harness::new();
        let (_, mut inputs) = start(&h.app, "frame.end_plate").unwrap();
        inputs[0].items.push(Sel::Face { body: "Post".into(), index: 1, point: solidcraft_kernel::api::Vec3::new(0.0, 0.0, 300.0) });
        let mut k = EndPlate { feature: Some(1), unresolved: vec![2], params: params(), ..EndPlate::default() };
        // One end picked again: OK still refuses rather than dropping end 2.
        assert_eq!(commands(&h.app, &k, &inputs, &Map::new()), Err(unresolved(&h.app, &k)));
        k.leave_out_unresolved = true;
        let cmds = commands(&h.app, &k, &inputs, &Map::new()).unwrap();
        assert_eq!(cmds[0].1["faces"].as_array().map(Vec::len), Some(1));
    }

    /// Two posts' tops on a new type: the ⇅ button of a Member Ends row flips that end's plates and
    /// flips them back, the box takes any angle, and both come back when the type is edited.
    #[test]
    fn an_end_rows_flip_button_and_box_turn_its_plates() {
        let mut h = crate::scenario::Harness::new();
        let mut picks = Vec::new();
        for (name, x) in [("Post", 0.0), ("Brace", 200.0)] {
            for (c, p) in [
                ("sketch.create", json!({"plane": "XY", "name": format!("{name} path")})),
                ("sketch.options", json!({"sketch_3d": true})),
                ("sketch.line3d", json!({"points": [[x, 0, 0], [x, 0, 300]]})),
                ("sketch.finish", json!({})),
                (
                    "frame.member",
                    json!({"sketch": format!("{name} path"), "body_name": name, "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}}),
                ),
            ] {
                h.app.run(c, p).unwrap();
            }
            let point = solidcraft_kernel::api::Vec3::new(x + 18.5, 0.0, 300.0);
            let st = h.app.session.model.state();
            let index = solidcraft_engine::doc::appearance::faces_within(st.body(name).unwrap(), point, 1e-6)[0];
            picks.push(Sel::Face { body: name.into(), index, point });
        }
        h.app.session.selection.clear();
        h.step(&json!({"call": "ui.start", "params": {"command": "frame.end_plate"}})).unwrap();
        h.frames(3);
        let d = h.app.dialog.as_mut().unwrap();
        d.preview_enabled = false;
        d.inputs[0].items = picks;
        h.frames(2);
        let click = |h: &mut crate::scenario::Harness, handle: &str| {
            h.step(&json!({"click": {"handle": handle}})).unwrap_or_else(|e| panic!("{handle}: {e}"));
            h.frames(2);
        };
        let turns = |h: &crate::scenario::Harness| -> Vec<Value> {
            let c = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
            c[0].1["faces"].as_array().unwrap().iter().map(|f| f["turn"].clone()).collect()
        };
        let row = |i: usize, what: &str| format!("dialog:list:ui.end_plate.ends:{i}:{what}");
        if crate::scenario::handle_at(&row(1, "turn")).is_none() {
            click(&mut h, "dialog:list_toggle:ui.end_plate.ends");
        }
        assert_eq!(turns(&h), [Value::Null, Value::Null], "no turn: none sent");
        click(&mut h, &row(1, "turn"));
        assert_eq!(turns(&h), [Value::Null, json!(180.0)]);
        click(&mut h, &row(1, "turn"));
        assert_eq!(turns(&h), [Value::Null, Value::Null], "flipped back");
        click(&mut h, &row(1, "turn"));
        click(&mut h, &row(0, "turn_box"));
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "405"})).unwrap();
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(2);
        assert_eq!(turns(&h), [json!(45.0), json!(180.0)], "405 is 45");
        for (id, p) in crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap() {
            h.app.run(&id, p).unwrap();
        }
        let f = h.app.session.doc.features.last().unwrap().clone();
        let FeatureKind::FrameEndPlate { ends, .. } = &f.kind else { panic!("{}", f.name) };
        assert_eq!(ends.iter().map(|e| e.turn).collect::<Vec<_>>(), [45.0, 180.0]);
        // Edit Feature shows them again.
        h.app.dialog = None;
        h.step(&json!({"call": "ui.editFeature", "params": {"feature": f.name}})).unwrap();
        h.frames(3);
        let d = h.app.dialog.as_ref().unwrap();
        let Kind::EndPlate(k) = &d.kind else { panic!("no editor for {}", f.name) };
        assert_eq!(d.inputs[0].items.iter().map(|sel| end_turn(k, sel)).collect::<Vec<_>>(), [Some(45.0), Some(180.0)]);
        let args = commands(&h.app, k, &d.inputs, &Map::new()).unwrap().remove(0).1;
        let ends: Vec<_> = args["faces"].as_array().unwrap().iter().map(|f| (f["number"].clone(), f["turn"].clone())).collect();
        assert_eq!(ends, [(json!(1), json!(45.0)), (json!(2), json!(180.0))]);
    }

    /// Editing a type sends no mark, so a type whose mark a pasted copy also had can still be
    /// redefined: the redefine keeps its own.
    #[test]
    fn editing_an_end_plate_keeps_its_own_mark() {
        let mut h = crate::scenario::Harness::new();
        for (c, p) in [
            ("sketch.create", json!({"plane": "XY", "name": "Post path"})),
            ("sketch.options", json!({"sketch_3d": true})),
            ("sketch.line3d", json!({"points": [[0, 0, 0], [0, 0, 300]]})),
            ("sketch.finish", json!({})),
            (
                "frame.member",
                json!({"sketch": "Post path", "body_name": "Post", "profile": {"kind": "rect_tube", "width": 40, "height": 40, "wall": 3}}),
            ),
        ] {
            let r = h.call("engine.execute", json!({"command": c, "params": p}));
            assert_eq!(r["ok"], true, "{c}: {r}");
        }
        let st = h.app.session.model.state();
        let post = st.body("Post").unwrap();
        let top = solidcraft_engine::doc::appearance::faces_within(post, solidcraft_kernel::api::Vec3::new(18.5, 0.0, 300.0), 1e-6)[0];
        let pick = json!({"face": [18.5, 0, 300], "body": "Post", "index": top});
        let r = h.call("engine.execute", json!({"command": "frame.end_plate", "params": {"faces": [pick]}}));
        assert_eq!(r["ok"], true, "{r}");
        let f = h.app.session.doc.features.last().unwrap().clone();
        let Some((Kind::EndPlate(k), ..)) = for_feature(&h.app, f.id, &f.kind) else { panic!("no editor for {}", f.name) };
        assert!(k.params.get("mark").is_none(), "{}", k.params);
    }
}
