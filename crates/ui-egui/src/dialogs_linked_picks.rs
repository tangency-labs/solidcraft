//! The edges or faces of a window's first row from a named selection (#40203): the row that chooses
//! one, as a click on it in the Browser does while the first row is empty, what that row shows
//! meanwhile, and Unlink, which leaves them as normal picks.

use serde_json::{Map, Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::doc::LinkablePicks;

use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;
use crate::tool_form::Field;

/// What the window's first row can take from a named selection: a fillet of three faces or between
/// two takes faces of its own.
fn takes(d: &Dialog) -> Option<LinkablePicks> {
    match &d.kind {
        Kind::Fillet { .. } => {
            let on_faces = d.extra.contains_key("between_faces") || d.extra.get("type").and_then(Value::as_str) == Some("full_round");
            (!on_faces).then_some(LinkablePicks::Edges)
        }
        Kind::Dogbone(_) | Kind::Surface(Surf::Extend { .. } | Surf::Patch { .. }) => Some(LinkablePicks::Edges),
        Kind::Shell { .. }
        | Kind::Draft { .. }
        | Kind::OffsetFaces { .. }
        | Kind::DeleteFaces { .. }
        | Kind::ReplaceFace
        | Kind::Surface(Surf::Offset { .. } | Surf::SplitFace { .. }) => Some(LinkablePicks::Faces),
        _ => None,
    }
}

/// The named selections the window's first row can take.
fn choices<'s>(s: &'s Session, d: &Dialog) -> Vec<&'s str> {
    match takes(d) {
        Some(LinkablePicks::Edges) => s.named_edge_selections().map(|x| x.name.as_str()).collect(),
        Some(LinkablePicks::Faces) => s.named_face_selections().map(|x| x.name.as_str()).collect(),
        None => Vec::new(),
    }
}

/// The first row's text while its picks are a named selection's: its name and how many it has.
pub(crate) fn shown(d: &Dialog, s: &Session) -> Option<String> {
    let name = d.linked_picks.as_deref()?;
    let count = s.doc.named_selections.iter().find(|x| x.name == name).map_or(0, |x| x.items.len());
    let many = count.to_string();
    let text = match (takes(d)?, count) {
        (LinkablePicks::Edges, 1) => tr!("ui.edges_linked_one", name = name),
        (LinkablePicks::Edges, _) => tr!("ui.edges_linked_count", name = name, count = &many),
        (LinkablePicks::Faces, 1) => tr!("ui.faces_linked_one", name = name),
        (LinkablePicks::Faces, _) => tr!("ui.faces_linked_count", name = name, count = &many),
    };
    Some(text.to_string())
}

/// Why the first row takes no pick while a named selection fills it.
pub(crate) fn refusal(d: &Dialog) -> &'static str {
    solidcraft_ui_text::tr(refusal_key(d))
}

fn refusal_key(d: &Dialog) -> &'static str {
    if takes(d) == Some(LinkablePicks::Faces) { "ui.faces_linked" } else { "ui.edges_linked" }
}

/// Whether `why` is what [`refuses_pick`] says: it stays while a value field has the keyboard.
pub(crate) fn refused(why: &str) -> bool {
    matches!(why, "ui.edges_linked" | "ui.faces_linked")
}

/// A pick in the view while the picks are a named selection's changes nothing, and says why.
pub(crate) fn refuses_pick(d: &mut Dialog) -> bool {
    let refused = d.active == 0 && d.linked_picks.is_some() && takes(d).is_some();
    if refused {
        d.pick_refused = Some(refusal_key(d));
    }
    refused
}

/// Take the named selection clicked in the Browser, when the window's first row can and has no
/// picks yet: a click replaces none ([`row`] does, where it is asked to).
pub(crate) fn clicked(s: &Session, d: &mut Dialog, name: &str) {
    let empty = d.linked_picks.is_none() && d.inputs.first().is_some_and(|input| input.items.is_empty()) && d.missing_edges.is_empty();
    if empty && choices(s, d).contains(&name) {
        d.link_picks(s, name);
    }
}

/// Named selection `old` was updated or renamed, and is `name` now: a window that takes its picks
/// from it shows those it has now, under that name.
pub(crate) fn changed(s: &Session, d: &mut Dialog, old: &str, name: &str) {
    if d.linked_picks.as_deref() == Some(old) {
        d.link_picks(s, name);
    }
}

/// Leave the picks as normal ones: those the selection has now, or the last ones shown where the
/// design has it no more.
pub(crate) fn unlink(s: &Session, d: &mut Dialog) {
    let Some(name) = d.linked_picks.take() else { return };
    if s.doc.named_selections.iter().any(|x| x.name == name) {
        d.link_picks(s, &name);
        d.linked_picks = None;
    }
    d.pick_refused = None;
}

/// Why OK can't run a window whose selection has nothing in the model here: what the command would
/// say of an item made later in the timeline, or that all are gone. A fillet or chamfer can run: it
/// changes nothing until an edge is back.
pub(crate) fn nothing_there(s: &Session, d: &Dialog) -> Option<String> {
    let name = d.linked_picks.as_deref()?;
    if matches!(d.kind, Kind::Fillet { .. }) || d.inputs.first().is_none_or(|input| !input.items.is_empty()) {
        return None;
    }
    let what = takes(d)?;
    Some(s.named_selection_refusal(name, what, d.editing.map(|(id, _)| id)).unwrap_or_else(|| match what {
        LinkablePicks::Edges => tr!("ui.edges_linked_gone", name = name).to_string(),
        LinkablePicks::Faces => tr!("ui.faces_linked_gone", name = name).to_string(),
    }))
}

/// Choose the named selection the picks come from, shown while the design has one the window can
/// take, and Unlink while one is chosen.
pub(crate) fn row(s: &Session, d: &mut Dialog, host: &mut impl ToolBody) {
    let Some(what) = takes(d) else {
        d.linked_picks = None;
        return;
    };
    // An undo can take the selection away, or its name.
    if d.linked_picks.as_ref().is_some_and(|name| !s.doc.named_selections.iter().any(|x| x.name == *name)) {
        unlink(s, d);
    }
    let names = choices(s, d);
    if names.is_empty() && d.linked_picks.is_none() {
        return;
    }
    let (label, tip, picked) = match what {
        LinkablePicks::Edges => (tr!("ui.edges_from"), tr!("ui.edges_from_tip"), tr!("ui.edges_picked")),
        LinkablePicks::Faces => (tr!("ui.faces_from"), tr!("ui.faces_from_tip"), tr!("ui.faces_picked")),
    };
    let options: Vec<&str> = std::iter::once(picked).chain(names.iter().copied()).collect();
    let now = d.linked_picks.as_deref().and_then(|name| names.iter().position(|x| *x == name)).map_or(0, |i| i + 1);
    let (mut chosen, mut ends) = (now, false);
    let mut fields = vec![Field::choice("pick_selection", label, &mut chosen, &options).target("dialog:pick_selection").with_help(tip)];
    if d.linked_picks.is_some() {
        fields.push(
            Field::action("unlink_picks", tr!("ui.picks_unlink"), true, &mut ends)
                .target("dialog:unlink_picks")
                .with_help(tr!("ui.picks_unlink_tip")),
        );
    }
    render(host, fields);
    if ends || (chosen != now && chosen == 0) {
        unlink(s, d);
    } else if chosen != now
        && let Some(name) = names.get(chosen.saturating_sub(1))
    {
        d.link_picks(s, name);
    }
}

/// Send the named selection in place of a fillet's or chamfer's edges; false when they are picks.
pub(crate) fn send(d: &Dialog, params: &mut Value) -> bool {
    let Some(name) = d.linked_picks.as_deref().filter(|_| takes(d).is_some()) else { return false };
    let Some(params) = params.as_object_mut() else { return false };
    link(params, "edges", name);
    true
}

/// Send the named selection in place of the picks it has, in any other window.
pub(crate) fn send_with(d: &Dialog, commands: &mut [(String, Value)]) {
    let (Some(name), Some(what)) = (d.linked_picks.as_deref(), takes(d)) else { return };
    if matches!(d.kind, Kind::Fillet { .. }) {
        return;
    }
    for params in commands.iter_mut().filter_map(|(_, params)| params.as_object_mut()) {
        link(params, if what == LinkablePicks::Faces { "faces" } else { "edges" }, name);
    }
}

/// Put the selection in `field`, without what goes with picks made one by one: it has its body.
fn link(params: &mut Map<String, Value>, field: &str, name: &str) {
    for key in ["body", "faces", "face_bodies", "edges", "edge_radii"] {
        params.remove(key);
    }
    params.insert(field.into(), json!({"selection": name}));
}
