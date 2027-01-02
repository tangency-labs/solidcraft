//! The Wrap to Face window: `sketch.wrap_to_face` from the SKETCH tab's REFERENCE panel while a
//! sketch is being edited. Picks: a curve of the sketch to wrap (another, earlier one), the
//! cylindrical, conical or spline face, and the corner, edge or sketch point the wrapped sketch's origin is
//! placed by (left empty: it lies on the side the sketch faces, level with its origin; a spline face needs it, and the command says so). Values: the whole sketch or only the picked curves, and Flip. A line says
//! which sketch is wrapped and which gets the 3D curves. They are previewed live; the command's
//! refusals, and its notes on curves that can lie over each other or run past the edge of the face,
//! show in the window.
//!
//! A wrap is a link of its sketch, not a feature of its own: Edit Wrap to Face (the context menu of
//! its 3D curves) reopens the window with the link's stored values, and OK changes that link in
//! place (`sketch.wrap_to_face`'s `link`). The picks show where the link finds them now, by name; one
//! left alone goes back as it is stored, and one that is gone is shown empty and said to be. What the window has no row for, the wrapped sketch's own
//! point (`from`) and its turn (`angle`), goes back as it was stored.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::sketch::LinkSource;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{Accessory, GeometryPick, PickOutcome};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::selection::{EDGES, EXTERNAL_POINTS, FACES, SKETCH_LINES, SelInput, VERTICES};
use crate::tool_form::Field;

/// The command the window runs.
pub const COMMAND: &str = "sketch.wrap_to_face";

/// What is wrapped, in the order of [`WrapOpts::picked_only`].
const WHAT: [&str; 2] = ["ui.wrap_whole_sketch", "ui.wrap_picked_curves"];

/// The pick of the sketch to wrap, by its curves.
const CURVES: &str = "ui.wrap_curves";
/// The face pick.
const FACE: &str = "ui.wrap_face";
/// The pick the place on the face follows.
const ANCHOR: &str = "ui.wrap_anchor";

/// What the command takes of it, each in the form of the pick.
const ANCHOR_PARAMETERS: &[&str] = &[
    "anchor.vertex[]",
    "anchor.vertex.x",
    "anchor.vertex.y",
    "anchor.vertex.z",
    "anchor.edge[]",
    "anchor.edge.x",
    "anchor.edge.y",
    "anchor.edge.z",
    "anchor.body",
    "anchor.sketch",
    "anchor.point",
    "anchor[]",
    "anchor.x",
    "anchor.y",
    "anchor.z",
];

/// The window's values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WrapOpts {
    /// 0 the whole sketch, also what is drawn in it later; 1 only the picked curves.
    pub picked_only: usize,
    /// Read from behind the face.
    pub flip: bool,
    /// The wrap being edited; `None` adds one.
    pub edited: Option<Edited>,
}

/// What an edited wrap has stored that the window shows in part or not at all.
#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    /// The link changed on OK.
    pub link: String,
    /// The point of the wrapped sketch that lies at the anchor.
    pub from: [f64; 2],
    /// The turn of the wrapped sketch, degrees.
    pub angle: f64,
    /// The stored face point where the model is shown, and the pick the face is shown as: sent as it
    /// is while that pick stands.
    pub face: ([f64; 3], Option<Sel>),
    /// The stored anchor as the command takes it, and the pick it is shown as, likewise.
    pub anchor: (Value, Option<Sel>),
    /// What it was placed by is gone from the model.
    pub anchor_lost: bool,
}

/// The picks: the curves, the face and the place on it.
pub fn inputs() -> Vec<SelInput> {
    vec![
        SelInput::new(CURVES, SKETCH_LINES, false).other_sketches().tip("ui.wrap_curves_tip"),
        SelInput::new(FACE, FACES, false).tip("ui.wrap_face_tip"),
        SelInput::new(ANCHOR, VERTICES | EDGES | EXTERNAL_POINTS, false).other_sketches().tip("ui.wrap_anchor_tip"),
    ]
}

/// Whether the pick `input` can stay empty: what the place on the face follows, which is then the
/// wrapped sketch itself.
pub(crate) fn optional(input: &SelInput) -> bool {
    input.label == ANCHOR
}

/// The picked items of the input `label`.
fn picked<'a>(inputs: &'a [SelInput], label: &str) -> &'a [Sel] {
    inputs.iter().find(|i| i.label == label).map_or(&[], |i| i.items.as_slice())
}

/// The sketch the picked curves are of, and their ids.
fn curves(app: &SolveApp, inputs: &[SelInput]) -> Result<(u64, Vec<String>), String> {
    let mut of = None;
    let mut ids = Vec::new();
    for item in picked(inputs, CURVES) {
        let (Sel::ExternalSketchCurve { sketch, id } | Sel::SketchCurve { sketch: Some(sketch), id }) = item else {
            return Err(tr!("ui.wrap_other_sketch").to_string());
        };
        if app.session.active_sketch == Some(*sketch) {
            return Err(tr!("ui.wrap_other_sketch").to_string());
        }
        if *of.get_or_insert(*sketch) != *sketch {
            return Err(tr!("ui.wrap_one_sketch").to_string());
        }
        ids.push(id.clone());
    }
    of.map(|sketch| (sketch, ids)).ok_or_else(|| tr!("ui.wrap_pick_curves").to_string())
}

/// The name of the sketch `id`.
fn name(app: &SolveApp, id: Option<u64>) -> String {
    id.and_then(|id| app.session.doc.feature(id)).map(|f| crate::i18n::tr_design_name(&f.name)).unwrap_or_default()
}

/// The rows after the picks, and the lines that say which sketch goes where, that an edited wrap is
/// turned, and what the command says of the curves previewed.
pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody, o: &mut WrapOpts, inputs: &mut [SelInput]) {
    let into = name(app, app.session.active_sketch);
    let which = match curves(app, inputs) {
        Ok((sketch, _)) => tr!("ui.wrap_from_into", from = &name(app, Some(sketch)), into = &into),
        Err(_) => tr!("ui.wrap_into", into = &into),
    };
    let turned = o.edited.as_ref().filter(|e| e.angle != 0.0).map(|e| tr!("ui.wrap_turned", angle = &format!("{}", e.angle)));
    // Nothing is wrapped while the command refuses.
    let which = app.preview.error.is_none().then_some(which);
    let unplaced = o.edited.as_ref().is_some_and(|e| e.anchor_lost) && picked(inputs, ANCHOR).is_empty();
    let unplaced = unplaced.then(|| tr!("ui.wrap_anchor_lost"));
    let past = app.preview.wrap_past_face.then(|| tr!("ui.wrap_past_face"));
    let said = app.preview.warning.as_deref().map(crate::i18n::tr_diagnostic);
    render(host, fields(o));
    render(host, which.iter().map(|text| Field::hint("wrap_which", text)));
    render(host, turned.iter().map(|text| Field::hint("wrap_turned", text)));
    render(host, unplaced.iter().map(|text| Field::warning("wrap_anchor_lost", text)));
    render(host, said.iter().map(|text| Field::warning("wrap_said", text)));
    render(host, past.iter().map(|text| Field::warning("wrap_past_face", text)));
    // One curve names the whole sketch; picked curves can be any number.
    if let Some(curves) = inputs.iter_mut().find(|i| i.label == CURVES) {
        curves.multi = o.picked_only == 1;
    }
}

/// The value rows.
fn fields(o: &mut WrapOpts) -> [Field<'_>; 2] {
    [Field::choice("wrap_what", "ui.wrap_what", &mut o.picked_only, &WHAT), Field::toggle("flip", "Flip", &mut o.flip)]
}

/// `sketch.wrap_to_face`'s parameters from the window.
pub fn command(app: &SolveApp, o: &WrapOpts, inputs: &[SelInput]) -> Result<(&'static str, Value), String> {
    let (sketch, ids) = curves(app, inputs)?;
    let face = picked(inputs, FACE).first();
    let Some(Sel::Face { body, point, .. }) = face else {
        return Err(tr!("ui.wrap_pick_face").to_string());
    };
    let at = o.edited.as_ref().filter(|e| e.face.1.as_ref() == face).map_or([point.x, point.y, point.z], |e| e.face.0);
    let mut p = json!({"source": sketch, "face": at, "body": body});
    if o.picked_only == 1 {
        p["curves"] = json!(ids);
    }
    let shown = picked(inputs, ANCHOR).first();
    match (&o.edited, shown) {
        (_, None) => {}
        (Some(e), _) if e.anchor.1.as_ref() == shown => p["anchor"] = e.anchor.0.clone(),
        (_, Some(Sel::Vertex { body, point })) => p["anchor"] = json!({"vertex": [point.x, point.y, point.z], "body": body}),
        (_, Some(Sel::Edge { body, point, .. })) => p["anchor"] = json!({"edge": [point.x, point.y, point.z], "body": body}),
        (_, Some(Sel::ExternalSketchPoint { sketch, id })) => p["anchor"] = json!({"sketch": sketch, "point": id}),
        _ => return Err(tr!("ui.wrap_anchor_tip").to_string()),
    }
    if o.flip {
        p["flip"] = json!(true);
    }
    if let Some(e) = &o.edited {
        p["from"] = json!(e.from);
        p["angle"] = json!(e.angle);
        p["link"] = json!(e.link);
    }
    Ok((COMMAND, p))
}

/// The window's values and picks for the wrap `link` whose stored source is `source`. `None` when
/// `source` is not a wrap.
pub fn for_link(app: &SolveApp, link: &str, source: &LinkSource) -> Option<(WrapOpts, Vec<SelInput>)> {
    let LinkSource::WrappedOnFace { sketch, curves, at, place, .. } = source else { return None };
    let shown = app.session.wrap_shown(link)?;
    // Stored in the frame of the sketch being edited; picks and what the command is sent are where
    // the model is shown.
    let owner = app.session.active_sketch.and_then(|id| app.session.doc.feature(id)).map(|f| f.component);
    let frame = owner.map(|c| crate::dialogs::feature_frame(&app.session, c));
    let shown_at = |p: Vec3| frame.as_ref().map_or(p, |m| solidcraft_engine::doc::apply_point(m, p));
    let point = |p: Vec3| {
        let p = shown_at(p);
        [p.x, p.y, p.z]
    };
    // A point of a spline face can lie further from its drawn facets than a pick may: it is told by its index.
    let face = shown.face.map(|(body, p, index)| {
        let point = shown_at(p);
        crate::dialogs::face_sel_on(&app.session, Some(&body), point).unwrap_or(Sel::Face { body, index, point })
    });
    let anchor = shown.anchor.and_then(|now| match now {
        LinkSource::Vertex { body, at } => Some(Sel::Vertex { body, point: shown_at(at) }),
        LinkSource::Edge { body, at } => crate::dialogs::edge_sel_on(&app.session, Some(&body), shown_at(at)),
        LinkSource::SketchPoint { sketch, point } => Some(Sel::ExternalSketchPoint { sketch, id: point }),
        _ => None,
    });
    let stored = match place.anchor.as_deref() {
        Some(LinkSource::Vertex { body, at }) => json!({"vertex": point(*at), "body": body}),
        Some(LinkSource::Edge { body, at }) => json!({"edge": point(*at), "body": body}),
        Some(LinkSource::SketchPoint { sketch, point }) => json!({"sketch": sketch, "point": point}),
        _ => Value::Null,
    };
    // The whole sketch is shown by the first of its curves that is wrapped.
    let first = || app.session.doc.sketch(*sketch).ok()?.curves.iter().find(|c| !c.construction).map(|c| c.id.clone());
    let wrapped = if curves.is_empty() { first().into_iter().collect() } else { curves.clone() };
    let picks = [
        wrapped.into_iter().map(|id| Sel::ExternalSketchCurve { sketch: *sketch, id }).collect(),
        face.clone().into_iter().collect(),
        anchor.clone().into_iter().collect::<Vec<_>>(),
    ];
    let o = WrapOpts {
        picked_only: usize::from(!curves.is_empty()),
        flip: place.flip,
        edited: Some(Edited {
            link: link.to_string(),
            from: [place.from.x, place.from.y],
            angle: place.angle,
            face: (point(*at), face),
            anchor: (stored, anchor),
            anchor_lost: shown.anchor_lost,
        }),
    };
    let mut ins = inputs();
    for (input, items) in ins.iter_mut().zip(picks) {
        input.multi |= input.label == CURVES && o.picked_only == 1;
        input.items = items;
    }
    Some((o, ins))
}

/// The wrap's link the selection is, when it is one 3D curve of the sketch being edited that a wrap
/// made.
pub(crate) fn selected(app: &SolveApp) -> Option<String> {
    let [Sel::SketchCurve { id, sketch: None }] = app.session.selection.as_slice() else { return None };
    let sid = app.session.active_sketch?;
    let sk = app.session.doc.sketch(sid).ok()?;
    let link = sk.wires.get(sk.wire_index(id)?)?.link.clone()?;
    matches!(sk.link(&link)?.source, LinkSource::WrappedOnFace { .. }).then_some(link)
}

/// Reopen the window on the wrap `link` of the sketch being edited, with its stored values; OK
/// changes that link. False when there is no such wrap.
pub fn edit(app: &mut SolveApp, link: &str) -> bool {
    let Some(sid) = app.session.active_sketch else { return false };
    // The sketch as stored: one that fails because a pick is gone is still edited here.
    let Some(source) = app.session.doc.sketch(sid).ok().and_then(|sk| sk.link(link)).map(|l| l.source.clone()) else { return false };
    let Some((o, ins)) = for_link(app, link, &source) else { return false };
    app.tool = None;
    app.dialog = Some(Dialog::new(Kind::Surface(Surf::Wrap(o)), ins));
    true
}

/// Whether a reply of the command says that the curves run past the edge of the face.
pub(crate) fn past_face(reply: &Value) -> bool {
    reply.get("past_face").and_then(Value::as_bool) == Some(true)
}

/// What the status line says of the curves after OK: the lines the window showed with the preview.
pub(crate) fn status(reply: &Value) -> Option<String> {
    let notes = said(reply).map(|text| crate::i18n::tr_diagnostic(&text));
    let past = past_face(reply).then(|| tr!("ui.wrap_past_face").to_string());
    let lines: Vec<String> = notes.into_iter().chain(past).collect();
    (!lines.is_empty()).then(|| lines.join(" "))
}

/// The notes in a reply of the command, as it words them. `None` when it has none.
pub(crate) fn said(reply: &Value) -> Option<String> {
    let notes: Vec<&str> = reply.get("notes")?.as_array()?.iter().filter_map(Value::as_str).collect();
    (!notes.is_empty()).then(|| notes.join(" "))
}

/// The window's definition: each parameter of the command by the row that gives it, or why it has
/// none.
pub(crate) fn registration() -> Result<Registration, String> {
    let id = |id: &str| NodeId::new(id).map_err(|e| format!("{id}: {e}"));
    let boundary = id("wrap_to_face")?;
    let row = |name: &str| boundary.child(name).map_err(|e| format!("{name}: {e}"));
    let mode = |key: &str, picked_only: usize| {
        let mut o = WrapOpts { picked_only, ..WrapOpts::default() };
        let mut outcomes = [PickOutcome::default(), PickOutcome::default(), PickOutcome::default()];
        let picks = [CURVES, FACE, ANCHOR].map(|label| GeometryPick {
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
        });
        let names = ["pick_0", "pick_1", "pick_2"];
        let mut all: Vec<Field<'_>> = names
            .into_iter()
            .zip(picks.iter().zip(&mut outcomes))
            .map(|(name, (pick, out))| Field::accessory(name, Accessory::GeometryPick(pick, out)))
            .collect();
        all.extend(fields(&mut o));
        let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
        let group = |pick: &str, role: &str, parameters: &'static [&'static str]| {
            Ok::<_, String>(Input { parameter: None, route: Route::PickGroup { field: row(pick)?, role: id(role)?, parameters } })
        };
        let from = "the wrapped sketch's origin for a new wrap; an edited one keeps the point it has stored";
        let angle = "no row in the window: 0 for a new wrap, an edited one keeps its stored turn and the window says so; the command sets it";
        let mut given = vec![
            group("pick_0", "wrapped", if picked_only == 1 { &["source", "curves[]"][..] } else { &["source"][..] })?,
            group("pick_1", "face", &["face[]", "face.x", "face.y", "face.z", "body"])?,
            group("pick_2", "anchor", ANCHOR_PARAMETERS)?,
            Input { parameter: None, route: Route::Panel(row("wrap_what")?) },
            Input { parameter: Some("flip"), route: Route::Panel(row("flip")?) },
            system("from[]", from),
            system("from.x", from),
            system("from.y", from),
            system("angle", angle),
            system("link", "the wrap the window was opened on, when one is edited"),
        ];
        if picked_only == 0 {
            given.push(system("curves[]", "left out: the whole sketch is wrapped, also what is drawn later"));
        }
        Mode::bind(id(key)?, &boundary, &all, &given, None)
    };
    let modes = vec![mode("whole_sketch", 0)?, mode("picked_curves", 1)?];
    Ok(Registration::Interactive { command: COMMAND, boundary, modes, inventory: None })
}

#[cfg(test)]
#[path = "dialogs_wrap_tests.rs"]
mod tests;
