//! Review markup commands: mark a face, an edge, a body, a feature, a component, a point or a
//! view of a design with a note, reply to it, attach pictures, and close it as done or not done,
//! with a reason ([review markups](../../../../docs/review-markups.md)).
//!
//! The markups are a set of their own beside the design (`solidcraft_io::markups`): every write
//! is one step on the set as it stands on the disk, under its lock. Only a markup's pictures are
//! the design's: `markup.image` puts each picture's bytes in the design as an entry of its own
//! (`Document::markup_images`, saved as a part of the container the way a canvas's image is), one
//! undo step, and the set names the entry. They need no window and open no dialog.
//!
//! A markup on a face keeps the face's lasting name (the name `model.faces` lists) and the point
//! that was marked. `markup.list` finds each face again by that name with exact geometry, never
//! the display mesh: the B-rep's own faces, `Body::nearest_face` and `Body::point_lies_on_face`.
//! So a rebuild that moves the face keeps the markup on it (`moved`), a face the history marker
//! or the active configuration leaves out is `hidden`, not gone, and only a face no feature makes
//! any more is `gone`.

use serde_json::{Value, json};

use solidcraft_doc::marked::{
    self, Found, Marked, Words, edge_face_names, face_at, faces_named, occurrence_name, point, point_on, reach, same_edge_faces,
};
use solidcraft_doc::{ModelBody, ModelState};
use solidcraft_io::markups::{self as set, Anchor, Image, Markup, Message, Outcome, Set, Status, View};

use super::CommandSpec;
use crate::params::{bad, str_, vec3};
use crate::schema::markups::{
    MarkupAddParams, MarkupChanged, MarkupCloseParams, MarkupDeleteParams, MarkupDeleted, MarkupEditParams, MarkupImageParams, MarkupList,
    MarkupListParams, MarkupMade, MarkupReopenParams, MarkupReplyParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const LIST: TypedContract<MarkupListParams> = TypedContract::new();
const ADD: TypedContract<MarkupAddParams> = TypedContract::new();
const EDIT: TypedContract<MarkupEditParams> = TypedContract::new();
const REPLY: TypedContract<MarkupReplyParams> = TypedContract::new();
const IMAGE: TypedContract<MarkupImageParams> = TypedContract::new();
const CLOSE: TypedContract<MarkupCloseParams> = TypedContract::new();
const REOPEN: TypedContract<MarkupReopenParams> = TypedContract::new();
const DELETE: TypedContract<MarkupDeleteParams> = TypedContract::new();

/// Who wrote something when a call does not say: an agent or a script.
pub const AGENT: &str = "agent";

/// The keys that say what a markup is on.
const ANCHOR_KEYS: &[&str] = &["face", "edge", "body", "at", "feature", "occurrence"];

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("markup.list", "List Markups", crate::checked!("markup.list", markup_list))
        .icon("list")
        .contract(&LIST)
        .output(output_schema_for::<MarkupList>)
        .noundo()
        .read_only()
        .params("set?: path (default: beside the design); status?: open|resolved|rejected → set, counts, markups: [{id, guid, status, note, thread, anchor, found: {state: anchored|moved|gone|hidden|unchecked, at?, was?, moved_by?, why?}, view?, images, by, made, changed, outcome?}]"),
    CommandSpec::new("markup.add", "Add Markup", crate::checked!("markup.add", markup_add))
        .icon("text")
        .contract(&ADD)
        .output(output_schema_for::<MarkupMade>)
        .noundo()
        .params("text; face?: name (+ body?); edge?: name (+ body?); body?; at?: [x,y,z] (a point on a face, or in space); feature?; occurrence?: [ids]; view?: {target, yaw, pitch, distance, fov}; by?; set? → markup, guid, anchor, found"),
    CommandSpec::new("markup.edit", "Edit Markup", crate::checked!("markup.edit", markup_edit))
        .icon("edit")
        .contract(&EDIT)
        .output(output_schema_for::<MarkupChanged>)
        .noundo()
        .params("markup: id or guid; text? (the note, its maker only); face?/edge?/body?/at?/feature?/occurrence? (pin it again); view?; by?; set? → markup, status"),
    CommandSpec::new("markup.reply", "Reply to Markup", crate::checked!("markup.reply", markup_reply))
        .icon("text")
        .contract(&REPLY)
        .output(output_schema_for::<MarkupChanged>)
        .noundo()
        .doc_only()
        .params("markup: id or guid; text (at most 280 characters from anyone but its maker); by?; set? → markup, status"),
    CommandSpec::new("markup.image", "Markup Picture", crate::checked!("markup.image", markup_image))
        .icon("render_image")
        .contract(&IMAGE)
        .output(output_schema_for::<MarkupChanged>)
        .doc_only()
        .params("markup: id or guid; file?: a PNG or JPEG path (+ name?) | remove?: a picture's entry; by?; set? → markup, status, image?"),
    CommandSpec::new("markup.resolve", "Resolve Markup", crate::checked!("markup.resolve", markup_resolve))
        .icon("finish")
        .contract(&CLOSE)
        .output(output_schema_for::<MarkupChanged>)
        .noundo()
        .doc_only()
        .params("markup: id or guid; reason: what was done; by?; set? → markup, status"),
    CommandSpec::new("markup.reject", "Reject Markup", crate::checked!("markup.reject", markup_reject))
        .icon("close")
        .contract(&CLOSE)
        .output(output_schema_for::<MarkupChanged>)
        .noundo()
        .doc_only()
        .params("markup: id or guid; reason: why it was not done; by?; set? → markup, status"),
    CommandSpec::new("markup.reopen", "Reopen Markup", crate::checked!("markup.reopen", markup_reopen))
        .icon("undo")
        .contract(&REOPEN)
        .output(output_schema_for::<MarkupChanged>)
        .noundo()
        .doc_only()
        .params("markup: id or guid; reason?; by?; set? → markup, status"),
    CommandSpec::new("markup.delete", "Delete Markup", crate::checked!("markup.delete", markup_delete))
        .icon("delete")
        .contract(&DELETE)
        .output(output_schema_for::<MarkupDeleted>)
        .doc_only()
        .params("markup: id or guid; set? → deleted: id (its pictures leave the design too)"),
];

/// The set a call works on: `set`, or the one beside the design's file.
fn set_path(s: &Session, p: &Value, cmd: &str) -> Result<String> {
    if let Some(v) = p.get("set").filter(|v| !v.is_null()) {
        let path = v.as_str().filter(|t| !t.trim().is_empty()).ok_or_else(|| bad(cmd, "`set` must be a path"))?;
        set::folder(path).map_err(|e| bad(cmd, e))?;
        if path.chars().count() > set::MAX_NAME || path.contains('\0') {
            return Err(bad(cmd, "`set` is too long a path"));
        }
        return Ok(path.to_string());
    }
    match s.path.as_deref() {
        Some(design) if !design.is_empty() => Ok(set::beside(design)),
        _ => Err(bad(cmd, "the design has no file yet: save it first, or give `set`")),
    }
}

/// Who a call writes as: `by`, or [`AGENT`].
fn who(p: &Value, cmd: &str) -> Result<String> {
    match p.get("by").filter(|v| !v.is_null()) {
        None => Ok(AGENT.to_string()),
        Some(v) => {
            let by = v.as_str().ok_or_else(|| bad(cmd, "`by` must be a name"))?;
            set::check_person(by).map_err(|e| bad(cmd, format!("`by`: {e}")))?;
            Ok(by.to_string())
        }
    }
}

/// Unix seconds now.
fn now() -> u64 {
    web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A new guid: 32 hexadecimal digits from the clock, a counter and this process's random keys.
fn new_guid() -> String {
    use std::hash::{BuildHasher, RandomState};
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let nanos = web_time::SystemTime::now().duration_since(web_time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let a = RandomState::new().hash_one((nanos, n, 1u8));
    let b = RandomState::new().hash_one((n, nanos, 2u8));
    format!("{a:016x}{b:016x}")
}

/// The markup `markup` names in `set`: its number, or its guid.
fn which(s: &Set, p: &Value) -> std::result::Result<u64, String> {
    match p.get("markup") {
        Some(Value::Number(n)) => {
            let id = n.as_u64().ok_or("`markup` must be a markup's number or guid")?;
            s.get(id).map(|m| m.id).ok_or_else(|| format!("no markup {id}"))
        }
        Some(Value::String(g)) if set::is_guid(g) => s.by_guid(g).ok_or_else(|| "no markup has that guid".to_string()),
        Some(Value::String(t)) if t.parse::<u64>().is_ok() => {
            let id = t.parse::<u64>().unwrap_or(0);
            s.get(id).map(|m| m.id).ok_or_else(|| format!("no markup {id}"))
        }
        _ => Err("`markup` must be a markup's number or guid".into()),
    }
}

/// The anchor a call names (`None`: it names none).
fn capture(s: &Session, p: &Value, cmd: &str) -> Result<Option<Anchor>> {
    if !ANCHOR_KEYS.iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        return Ok(None);
    }
    let at = match p.get("at").filter(|v| !v.is_null()) {
        Some(v) => Some(
            vec3(v)
                .filter(|v| v.is_finite() && [v.x, v.y, v.z].iter().all(|c| c.abs() <= set::MAX_COORD))
                .ok_or_else(|| bad(cmd, "`at` must be a point [x, y, z] of finite numbers"))?,
        ),
        None => None,
    };
    let text = |k: &str| -> Result<Option<String>> {
        match p.get(k).filter(|v| !v.is_null()) {
            None => Ok(None),
            Some(v) => {
                let t = v.as_str().filter(|t| !t.trim().is_empty() && t.chars().count() <= set::MAX_NAME && !t.chars().any(char::is_control));
                t.map(|t| Some(t.to_string())).ok_or_else(|| bad(cmd, format!("`{k}` must be a name")))
            }
        }
    };
    let (face, edge, body) = (text("face")?, text("edge")?, text("body")?);
    let config = s.doc.configs.active.clone();
    let st = s.world_state()?;
    let body_ref = match &body {
        Some(n) => Some(st.body(n).filter(|b| !b.body.is_mesh()).ok_or_else(|| bad(cmd, format!("no solid body `{n}`")))?),
        None => None,
    };
    if let Some(face) = face {
        let candidates: Vec<(&ModelBody, Vec<usize>)> = match body_ref {
            Some(b) => vec![(b, faces_named(b, &face))],
            None => st.bodies.iter().filter(|b| !b.body.is_mesh()).map(|b| (b, faces_named(b, &face))).collect(),
        };
        let found: Vec<(&ModelBody, Vec<usize>)> = candidates.into_iter().filter(|(_, f)| !f.is_empty()).collect();
        let (b, faces) = match found.as_slice() {
            [] => return Err(bad(cmd, format!("no face is named `{face}` (`model.faces` lists the names)"))),
            [one] => one.clone(),
            _ => return Err(bad(cmd, format!("`{face}` names faces of several bodies: give `body`"))),
        };
        let on = match at {
            Some(a) => faces
                .iter()
                .find_map(|f| b.body.point_lies_on_face(*f, a, reach(b)).ok().flatten())
                .ok_or_else(|| bad(cmd, format!("`at` does not lie on face `{face}` of `{}`", b.name)))?,
            None => faces.iter().find_map(|f| point_on(b, *f)).ok_or_else(|| bad(cmd, format!("face `{face}` has no point to mark")))?,
        };
        return Ok(Some(Anchor::Face { body: b.name.clone(), maker: b.feature, face, at: point(on), config }));
    }
    if let Some(edge) = edge {
        let bodies: Vec<&ModelBody> = match body_ref {
            Some(b) => vec![b],
            None => st.bodies.iter().filter(|b| !b.body.is_mesh()).collect(),
        };
        let mut found: Vec<(&ModelBody, usize)> = Vec::new();
        for b in bodies {
            for (i, n) in edge_face_names(b).iter().enumerate() {
                if !n.is_empty() && same_edge_faces(n, &edge) {
                    found.push((b, i));
                }
            }
        }
        let mut names: Vec<&str> = found.iter().map(|(b, _)| b.name.as_str()).collect();
        names.dedup();
        if names.len() > 1 {
            return Err(bad(cmd, format!("`{edge}` names edges of several bodies: give `body`")));
        }
        // Of several edges between the same faces, the one the point lies on.
        let pick = match at {
            Some(a) => {
                found.iter().copied().find(|(b, i)| solidcraft_kernel::edge_distance(&b.body, *i, a).ok().flatten().is_some_and(|d| d <= reach(b)))
            }
            None if found.len() == 1 => found.first().copied(),
            None => return Err(bad(cmd, format!("`{edge}` names {} edges: give `at`, a point on the one you mean", found.len()))),
        };
        let Some((b, index)) = pick else {
            return Err(bad(
                cmd,
                format!("no edge is named `{edge}`{} (`model.edges` lists the names)", if at.is_some() { " through `at`" } else { "" }),
            ));
        };
        // No point given: the edge's own point nearest the body's middle, so the markup is found
        // where it was made.
        let at = match at {
            Some(a) => a,
            None => {
                let middle = b.body.exact_bounds().map(|bb| bb.center()).map_err(|e| bad(cmd, e.to_string()))?;
                solidcraft_kernel::edge_closest_point(&b.body, index, middle)
                    .map_err(|e| bad(cmd, e.to_string()))?
                    .ok_or_else(|| bad(cmd, format!("`{edge}` could not be measured: give `at`, a point on it")))?
            }
        };
        return Ok(Some(Anchor::Edge { body: b.name.clone(), maker: b.feature, edge, at: point(at), config }));
    }
    if let Some(feature) = p.get("feature").filter(|v| !v.is_null()) {
        let f = match feature {
            Value::Number(n) => n.as_u64().and_then(|id| s.doc.features.iter().find(|f| f.id == id)),
            // By the rule every name lookup follows (#11258, #28953): a name several features
            // share is refused with their ids, never read as the first of them.
            Value::String(t) => s.doc.find_one_feature_in(t, Some(s.active_component), |_| true).map_err(|ids| {
                let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                bad(cmd, format!("several features are called `{t}` (ids {ids}): give the feature's id"))
            })?,
            _ => None,
        }
        .ok_or_else(|| bad(cmd, "`feature` must name a feature of the timeline, by id or name"))?;
        return Ok(Some(Anchor::Feature { feature: f.id, name: f.name.clone(), at: at.map(point) }));
    }
    if let Some(occ) = p.get("occurrence").filter(|v| !v.is_null()) {
        let path: Vec<u64> = occ
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= set::MAX_PATH)
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<u64>>>())
            .ok_or_else(|| bad(cmd, format!("`occurrence` must be a path of 1 to {} occurrence ids", set::MAX_PATH)))?;
        let name = occurrence_name(&s.doc, &path).ok_or_else(|| bad(cmd, "`occurrence` names no placed component"))?;
        return Ok(Some(Anchor::Occurrence { path, name, at: at.map(point) }));
    }
    if let Some(b) = body_ref {
        // A point on the body marks the face it lies on; a body alone, the body.
        if let Some(a) = at {
            let (b, f, q) = face_at(&st, Some(b), a).ok_or_else(|| bad(cmd, format!("`at` does not lie on `{}`", b.name)))?;
            if let Some(face) = b.picked_face_name(f, q) {
                return Ok(Some(Anchor::Face { body: b.name.clone(), maker: b.feature, face, at: point(q), config }));
            }
            return Ok(Some(Anchor::Body { body: b.name.clone(), maker: b.feature, at: Some(point(q)), config }));
        }
        return Ok(Some(Anchor::Body { body: b.name.clone(), maker: b.feature, at: None, config }));
    }
    // A point alone: the face it lies on, or the point in space.
    if let Some(a) = at {
        if let Some((b, f, q)) = face_at(&st, None, a)
            && let Some(face) = b.picked_face_name(f, q)
        {
            return Ok(Some(Anchor::Face { body: b.name.clone(), maker: b.feature, face, at: point(q), config }));
        }
        return Ok(Some(Anchor::Point { at: point(a) }));
    }
    Ok(None)
}

/// The anchor of the one thing selected, as `markup.add` takes it when it is given no anchor and no view.
fn from_selection(s: &Session) -> Option<Anchor> {
    let [one] = s.selection.as_slice() else { return None };
    let st = s.world_state().ok()?;
    let config = s.doc.configs.active.clone();
    match one {
        crate::Sel::Face { body, index, point: at } => {
            let b = st.body(body).filter(|b| !b.body.is_mesh())?;
            let face = b.picked_face_name(*index, *at)?;
            let q = b.body.point_lies_on_face(*index, *at, reach(b)).ok().flatten().unwrap_or(*at);
            Some(Anchor::Face { body: b.name.clone(), maker: b.feature, face, at: point(q), config })
        }
        crate::Sel::Edge { body, index, point: at } => {
            let b = st.body(body).filter(|b| !b.body.is_mesh())?;
            let edge = edge_face_names(b).get(*index).filter(|n| !n.is_empty())?.clone();
            Some(Anchor::Edge { body: b.name.clone(), maker: b.feature, edge, at: point(*at), config })
        }
        crate::Sel::Body { name } => {
            let b = st.body(name)?;
            Some(Anchor::Body { body: b.name.clone(), maker: b.feature, at: None, config })
        }
        crate::Sel::Feature { id } => {
            s.doc.features.iter().find(|f| f.id == *id).map(|f| Anchor::Feature { feature: f.id, name: f.name.clone(), at: None })
        }
        crate::Sel::Occurrence { path } => occurrence_name(&s.doc, path).map(|name| Anchor::Occurrence { path: path.clone(), name, at: None }),
        _ => None,
    }
}

/// The camera a call gives (`None`: none).
fn view_of(p: &Value, cmd: &str) -> Result<Option<View>> {
    match p.get("view").filter(|v| !v.is_null()) {
        None => Ok(None),
        Some(v) => {
            let view: View = serde_json::from_value(v.clone()).map_err(|_| bad(cmd, "`view` is {target: [x, y, z], yaw, pitch, distance, fov?}"))?;
            set::check_view(&view).map_err(|e| bad(cmd, format!("`view`: {e}")))?;
            Ok(Some(view))
        }
    }
}

/// Where an anchor stands now, as `markup.list` gives it.
pub(crate) fn found_value(found: &Found) -> Value {
    let mut v = json!({});
    match found {
        Found::Anchored { at } => {
            v["state"] = json!("anchored");
            if let Some(a) = at {
                v["at"] = json!(a);
            }
        }
        Found::Moved { at, was, moved_by } => {
            v["state"] = json!("moved");
            v["at"] = json!(at);
            v["was"] = json!(was);
            v["moved_by"] = json!(moved_by);
        }
        Found::Hidden { why, was } | Found::Gone { why, was } => {
            v["state"] = json!(if matches!(found, Found::Hidden { .. }) { "hidden" } else { "gone" });
            v["why"] = json!(why);
            if let Some(w) = was {
                v["was"] = json!(w);
            }
        }
        Found::Unchecked { why } => {
            v["state"] = json!("unchecked");
            v["why"] = json!(why);
        }
    }
    v
}

pub(super) const MARKUP: Words = Words { renamed: true, on_it: " it was on", done: "marked", gone: "was deleted or replaced" };

/// Where `anchor` stands in the session's model now.
pub(crate) fn found(s: &Session, st: &ModelState, anchor: &Anchor) -> Found {
    let doc = &*s.doc;
    let marked = match anchor {
        Anchor::Face { body, maker, face, at, config } => Marked::Face { body, maker: *maker, face, at: *at, config: config.as_deref() },
        Anchor::Edge { body, maker, edge, at, config } => Marked::Edge { body, maker: *maker, edge, at: *at, config: config.as_deref() },
        Anchor::Body { body, maker, at, config } => Marked::Body { body, maker: *maker, at: *at, config: config.as_deref() },
        Anchor::Feature { feature, name, at } => {
            return match doc.features.iter().find(|f| f.id == *feature) {
                Some(_) => Found::Anchored { at: *at },
                None => {
                    let name = doc.deleted_feature_names.get(feature).unwrap_or(name);
                    Found::Gone { why: format!("the feature `{name}` was deleted"), was: *at }
                }
            };
        }
        Anchor::Occurrence { path, name, at } => {
            return match occurrence_name(doc, path) {
                Some(_) => Found::Anchored { at: *at },
                None => Found::Gone { why: marked::component_removed(name), was: *at },
            };
        }
        Anchor::Point { at } => return Found::Anchored { at: Some(*at) },
        Anchor::View {} => return Found::Anchored { at: None },
        Anchor::Unanchored { why, .. } => return Found::Gone { why: why.clone(), was: None },
    };
    marked::stand_on(doc, st, marked, &MARKUP, &|_, at| at).0
}

/// `anchor` under the name its feature or component has now (a deleted feature: its last one),
/// not the one it had when it was marked.
fn named_now(s: &Session, anchor: &Anchor) -> Anchor {
    let mut now = anchor.clone();
    match &mut now {
        Anchor::Feature { feature, name, .. } => {
            let live = s.doc.feature(*feature).map(|f| &f.name);
            if let Some(last) = live.or_else(|| s.doc.deleted_feature_names.get(feature)) {
                name.clone_from(last);
            }
        }
        Anchor::Occurrence { path, name, .. } => {
            if let Some(current) = occurrence_name(&s.doc, path) {
                *name = current;
            }
        }
        _ => {}
    }
    now
}

/// One markup as `markup.list` gives it.
fn row(s: &Session, st: &ModelState, m: &Markup) -> Value {
    let thread: Vec<Value> = m.thread.iter().map(|t| json!({"by": t.by, "at": t.at, "text": t.text, "reviewer": t.by == m.by})).collect();
    let images: Vec<Value> = m
        .images
        .iter()
        .map(|i| json!({"file": i.file, "name": i.name, "by": i.by, "at": i.at, "bytes": i.bytes, "in_design": s.doc.markup_images.contains_key(&i.file)}))
        .collect();
    let mut v = json!({
        "id": m.id,
        "guid": m.guid,
        "status": m.status.word(),
        "note": m.note(),
        "thread": thread,
        "anchor": serde_json::to_value(named_now(s, &m.anchor)).unwrap_or(Value::Null),
        "found": found_value(&found(s, st, &m.anchor)),
        "images": images,
        "by": m.by,
        "made": m.made,
        "changed": m.changed,
    });
    if let Some(view) = &m.view {
        v["view"] = serde_json::to_value(view).unwrap_or(Value::Null);
    }
    if let Some(o) = &m.outcome {
        v["outcome"] = json!({"by": o.by, "reason": o.reason, "at": o.at});
    }
    v
}

fn markup_list(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "markup.list";
    let path = set_path(s, p, CMD)?;
    let status = match str_(p, "status") {
        Some(w) => Some(Status::from_word(w).ok_or_else(|| bad(CMD, "`status` is open, resolved or rejected"))?),
        None => None,
    };
    let the_set = set::read(&path).map_err(|e| bad(CMD, e))?;
    let st = s.world_state()?;
    let count = |w: Status| the_set.markups.iter().filter(|m| m.status == w).count();
    let counts = json!({"open": count(Status::Open), "resolved": count(Status::Resolved), "rejected": count(Status::Rejected)});
    let markups: Vec<Value> = the_set.markups.iter().filter(|m| status.is_none_or(|w| m.status == w)).map(|m| row(s, &st, m)).collect();
    Ok(json!({ "set": path, "format": the_set.format, "counts": counts, "markups": markups }))
}

fn markup_add(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "markup.add";
    let path = set_path(s, p, CMD)?;
    let by = who(p, CMD)?;
    let text = str_(p, "text").ok_or_else(|| bad(CMD, "`text` is required: the note"))?.to_string();
    set::check_text(&text, set::MAX_NOTE).map_err(|e| bad(CMD, e))?;
    let view = view_of(p, CMD)?;
    // A view given with nothing else named is the markup's place: Mark this on empty space means
    // the view, whatever happens to be selected.
    let anchor = match capture(s, p, CMD)? {
        Some(a) => a,
        None if view.is_some() => Anchor::View {},
        None => match from_selection(s) {
            Some(a) => a,
            None => {
                return Err(bad(
                    CMD,
                    "say what the markup is on: `face`, `edge`, `body`, `at`, `feature`, `occurrence` or `view` (or select one thing)",
                ));
            }
        },
    };
    let guid = new_guid();
    let at = now();
    let made = Markup {
        id: 0,
        guid: guid.clone(),
        status: Status::Open,
        thread: vec![Message { by: by.clone(), at, text }],
        anchor: anchor.clone(),
        view,
        images: Vec::new(),
        by,
        made: at,
        changed: at,
        outcome: None,
    };
    let id = set::update(&path, move |the_set| {
        if the_set.markups.len() >= set::MAX_MARKUPS {
            return Err(format!("a set holds at most {} markups", set::MAX_MARKUPS));
        }
        let id = the_set.next_id;
        the_set.next_id = id.checked_add(1).ok_or("the set has no numbers left")?;
        the_set.markups.push(Markup { id, ..made });
        Ok(id)
    })
    .map_err(|e| bad(CMD, e))?;
    let st = s.world_state()?;
    Ok(json!({
        "markup": id,
        "guid": guid,
        "set": path,
        "anchor": serde_json::to_value(&anchor).unwrap_or(Value::Null),
        "found": found_value(&found(s, &st, &anchor)),
    }))
}

/// One change to markup `markup`, under the set's lock: `step` gets it and the time.
fn change(s: &Session, p: &Value, cmd: &str, step: impl FnOnce(&mut Markup, u64) -> std::result::Result<Value, String>) -> Result<Value> {
    let path = set_path(s, p, cmd)?;
    let at = now();
    let (id, status, extra) = set::update(&path, |the_set| {
        let id = which(the_set, p)?;
        let m = the_set.get_mut(id).ok_or_else(|| format!("no markup {id}"))?;
        let extra = step(m, at)?;
        m.changed = at;
        Ok((id, m.status, extra))
    })
    .map_err(|e| bad(cmd, e))?;
    let mut v = json!({ "markup": id, "status": status.word() });
    if let Value::Object(more) = extra {
        for (k, x) in more {
            v[k] = x;
        }
    }
    Ok(v)
}

/// Add a message to a markup's thread, under the limit for who wrote it.
fn say(m: &mut Markup, by: &str, text: &str, at: u64) -> std::result::Result<(), String> {
    set::check_text(text, m.limit_for(by))?;
    if m.thread.len() >= set::MAX_MESSAGES {
        return Err(format!("a thread holds at most {} messages", set::MAX_MESSAGES));
    }
    m.thread.push(Message { by: by.to_string(), at, text: text.to_string() });
    Ok(())
}

fn markup_edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "markup.edit";
    let by = who(p, CMD)?;
    let text = str_(p, "text").map(str::to_string);
    if let Some(t) = &text {
        set::check_text(t, set::MAX_NOTE).map_err(|e| bad(CMD, e))?;
    }
    let anchor = capture(s, p, CMD)?;
    let view = view_of(p, CMD)?;
    if text.is_none() && anchor.is_none() && view.is_none() {
        return Err(bad(CMD, "give the note's new `text`, what it is on now, or its `view`"));
    }
    change(s, p, CMD, |m, _| {
        if let Some(t) = text {
            if by != m.by {
                return Err(format!("only the markup's maker ({}) changes its note: reply instead", m.by));
            }
            if let Some(first) = m.thread.first_mut() {
                first.text = t;
            }
        }
        if let Some(a) = anchor {
            m.anchor = a;
        }
        if let Some(v) = view {
            m.view = Some(v);
        }
        Ok(Value::Null)
    })
}

fn markup_reply(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "markup.reply";
    let by = who(p, CMD)?;
    let text = str_(p, "text").ok_or_else(|| bad(CMD, "`text` is required: the reply"))?.to_string();
    change(s, p, CMD, |m, at| {
        say(m, &by, &text, at)?;
        Ok(Value::Null)
    })
}

fn close(s: &mut Session, p: &Value, cmd: &str, to: Status) -> Result<Value> {
    let by = who(p, cmd)?;
    let reason = str_(p, "reason").ok_or_else(|| bad(cmd, "`reason` is required: what was done, or why not"))?.to_string();
    change(s, p, cmd, |m, at| {
        if m.status != Status::Open {
            return Err(format!("markup {} is {} already: reopen it first", m.id, m.status.word()));
        }
        say(m, &by, &reason, at)?;
        m.status = to;
        m.outcome = Some(Outcome { by: by.clone(), reason: reason.clone(), at });
        Ok(Value::Null)
    })
}

fn markup_resolve(s: &mut Session, p: &Value) -> Result<Value> {
    close(s, p, "markup.resolve", Status::Resolved)
}

fn markup_reject(s: &mut Session, p: &Value) -> Result<Value> {
    close(s, p, "markup.reject", Status::Rejected)
}

fn markup_reopen(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "markup.reopen";
    let by = who(p, CMD)?;
    let reason = str_(p, "reason").map(str::to_string);
    change(s, p, CMD, |m, at| {
        if m.status == Status::Open {
            return Err(format!("markup {} is open already", m.id));
        }
        if let Some(r) = &reason {
            say(m, &by, r, at)?;
        }
        m.status = Status::Open;
        m.outcome = None;
        Ok(Value::Null)
    })
}

fn markup_image(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "markup.image";
    set_path(s, p, CMD)?;
    let by = who(p, CMD)?;
    let given = ["file", "remove"].iter().filter(|k| p.get(**k).is_some_and(|v| !v.is_null())).count();
    if given != 1 {
        return Err(bad(CMD, "give one of `file` (a PNG or JPEG) or `remove` (a picture's entry)"));
    }
    if let Some(file) = str_(p, "remove") {
        let f = file.to_string();
        let out = change(s, p, CMD, move |m, _| {
            let i = m.images.iter().position(|i| i.file == f).ok_or_else(|| format!("markup {} has no picture `{f}`", m.id))?;
            m.images.remove(i);
            Ok(json!({ "removed": f }))
        })?;
        // Out of the design once the set no longer names it.
        if s.doc.markup_images.contains_key(file) {
            s.doc_mut().markup_images.remove(file);
        }
        return Ok(out);
    }
    let file = str_(p, "file").filter(|f| !f.trim().is_empty()).ok_or_else(|| bad(CMD, "`file` must be a path"))?;
    let bytes = solidcraft_io::vfs::read(file, set::MAX_IMAGE + 1).map_err(|e| bad(CMD, format!("{file}: {e}")))?;
    if bytes.len() > set::MAX_IMAGE {
        return Err(bad(CMD, format!("a picture is at most {} bytes", set::MAX_IMAGE)));
    }
    let kind = set::image_kind(&bytes).ok_or_else(|| bad(CMD, "a picture must be a PNG or a JPEG"))?;
    let came = std::path::Path::new(file).file_name().map_or_else(|| "picture".to_string(), |n| n.to_string_lossy().to_string());
    let name = match str_(p, "name") {
        Some(n) if !n.trim().is_empty() && n.chars().count() <= 200 && !n.chars().any(char::is_control) => n.to_string(),
        Some(_) => return Err(bad(CMD, "`name` is 1 to 200 characters, with no control characters")),
        None => came.chars().filter(|c| !c.is_control()).take(200).collect(),
    };
    let images = &s.doc.markup_images;
    if images.len() >= solidcraft_doc::markup_image::MAX_FILES {
        return Err(bad(CMD, format!("a design holds at most {} review pictures", solidcraft_doc::markup_image::MAX_FILES)));
    }
    let total: u64 = images.values().map(|b| b.len() as u64).sum();
    if total.saturating_add(bytes.len() as u64) > solidcraft_doc::markup_image::MAX_TOTAL_BYTES {
        return Err(bad(CMD, format!("a design's review pictures take at most {} bytes together", solidcraft_doc::markup_image::MAX_TOTAL_BYTES)));
    }
    let entry = format!("{}.{kind}", new_guid());
    let image = Image { file: entry.clone(), name, by, at: now(), bytes: bytes.len() as u64 };
    // The set names it first: a set that refuses leaves the design as it was.
    let added = change(s, p, CMD, move |m, _| {
        if m.images.len() >= set::MAX_IMAGES {
            return Err(format!("a markup holds at most {} pictures", set::MAX_IMAGES));
        }
        let f = image.file.clone();
        m.images.push(image);
        Ok(json!({ "image": f }))
    })?;
    s.doc_mut().markup_images.insert(entry, bytes.into());
    Ok(added)
}

fn markup_delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "markup.delete";
    let path = set_path(s, p, CMD)?;
    let (id, files) = set::update(&path, |the_set| {
        let id = which(the_set, p)?;
        let i = the_set.markups.iter().position(|m| m.id == id).ok_or_else(|| format!("no markup {id}"))?;
        let m = the_set.markups.remove(i);
        Ok((id, m.images.into_iter().map(|i| i.file).collect::<Vec<_>>()))
    })
    .map_err(|e| bad(CMD, e))?;
    for f in files {
        if s.doc.markup_images.contains_key(&f) {
            s.doc_mut().markup_images.remove(&f);
        }
    }
    Ok(json!({ "deleted": id }))
}

#[cfg(test)]
#[path = "markups_tests.rs"]
mod tests;
