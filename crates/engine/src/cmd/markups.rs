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

use solidcraft_doc::{Document, FeatureKind, ModelBody, ModelState, persistent_name};
use solidcraft_geom::prelude::*;
use solidcraft_io::markups::{self as set, Anchor, Geometry, Image, Markup, Message, Outcome, Reattachment, Set, Status, View};
use solidcraft_kernel::api::record::Vec3;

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
        .params("set?: path (default: beside the design); status?: open|resolved|rejected; include_samples?: include freeform edge outlines (default false) → set, counts, markups: [{id, guid, status, note, thread, anchor, target_revision, history?, targets?: [{anchor, found, item?}], found: {state: anchored|moved|gone|hidden|uncertain|unchecked, at?, was?, moved_by?, why?}, view?, images, by, made, changed, outcome?}]"),
    CommandSpec::new("markup.add", "Add Markup", crate::checked!("markup.add", markup_add))
        .icon("text")
        .contract(&ADD)
        .output(output_schema_for::<MarkupMade>)
        .noundo()
        .params("text; targets?: face/edge/vertex items as in select.set (first places the pin); face?: name (+ body?); edge?: name (+ body?); body?; at?: [x,y,z] (a point on a face, or in space); feature?; occurrence?: [ids]; view?: {target, yaw, pitch, distance, fov}; by?; set? → markup, guid, anchor, found"),
    CommandSpec::new("markup.edit", "Edit Markup", crate::checked!("markup.edit", markup_edit))
        .icon("edit")
        .contract(&EDIT)
        .output(output_schema_for::<MarkupChanged>)
        .noundo()
        .params("markup: id or guid; text? (the note, its maker only); targets? as in markup.add; if_target_revision?: from markup.list; reason?: why the targets changed; face?/edge?/body?/at?/feature?/occurrence? (pin it again); view?; by?; set? → markup, status"),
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

impl Session {
    /// A hosted set has a logical name only. It never goes through a filesystem.
    pub fn review_set(&self) -> Option<String> {
        if self.hosted_review.is_some() {
            return Some("review.markups.json".into());
        }
        self.path.as_deref().and_then(set::for_design)
    }
}

fn update<T>(s: &mut Session, path: &str, step: impl FnOnce(&mut Set) -> std::result::Result<T, String>) -> std::result::Result<T, String> {
    match &mut s.hosted_review {
        Some(hosted) => hosted.update(step),
        None => set::update(path, step),
    }
}

fn set_path(s: &Session, p: &Value, cmd: &str) -> Result<String> {
    if let Some(v) = p.get("set").filter(|v| !v.is_null()) {
        let path = v.as_str().filter(|t| !t.trim().is_empty()).ok_or_else(|| bad(cmd, "`set` must be a path"))?;
        if s.hosted_review.is_some() && s.review_set().as_deref() != Some(path) {
            return Err(bad(cmd, "this review is managed by the host"));
        }
        set::folder(path).map_err(|e| bad(cmd, e))?;
        if path.chars().count() > set::MAX_NAME || path.contains('\0') {
            return Err(bad(cmd, "`set` is too long a path"));
        }
        #[cfg(target_arch = "wasm32")]
        if path.starts_with("/disk/") {
            return Err(bad(cmd, "a review needs its own file in browser storage"));
        }
        return Ok(path.to_string());
    }
    s.review_set().ok_or_else(|| bad(cmd, "the design has no file yet: save it first, or give `set`"))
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

pub(super) fn point(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn vec(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// How far a picked point may lie from a body's exact face and still be on it.
pub(super) fn reach(b: &ModelBody) -> f64 {
    (b.body.size() * 2e-3).max(1e-3)
}

/// The body called `name` that the feature `maker` made (a later body can be given a gone one's
/// name), else, where a rename since can be unknown (`renamed`, [`Words::renamed`]), the one of that
/// name that Convert to Sheet Metal has remade or the one body `maker` made. A record that follows
/// its body says itself which sheet it is now.
fn find_body<'a>(doc: &Document, st: &'a ModelState, name: &str, maker: u64, renamed: bool) -> Option<&'a ModelBody> {
    let named = st.body(name).filter(|b| maker == 0 || b.feature == maker || (renamed && converted(doc, b, maker)));
    if named.is_some() || !renamed {
        return named;
    }
    let mut made = st.bodies.iter().filter(|b| b.feature == maker && maker != 0);
    match (made.next(), made.next()) {
        (Some(b), None) => Some(b),
        _ => None,
    }
}

/// Whether `b` is the sheet converted from the body of its own name, with `maker` still in the design.
pub(super) fn converted(doc: &Document, b: &ModelBody, maker: u64) -> bool {
    doc.feature(maker).is_some()
        && doc.feature(b.feature).is_some_and(
            |f| matches!(&f.kind, FeatureKind::SheetConvert { body, .. } | FeatureKind::SheetSurfaceConvert { body, .. } if *body == b.name),
        )
}

/// The body a markup is on now, as `markup.list` finds it; `face` or `edge` is the saved name of
/// what was marked on it and `at` the point marked. The window selects through this too.
pub fn marked_body<'a>(
    doc: &Document,
    st: &'a ModelState,
    body: &str,
    maker: u64,
    face: Option<&str>,
    edge: Option<&str>,
    at: Option<[f64; 3]>,
) -> Option<&'a ModelBody> {
    let at = at.map(vec);
    match (face, edge, at) {
        (Some(face), _, Some(at)) => find_face(doc, st, body, maker, face, &|_| at, true).map(|(b, _)| b),
        (_, Some(edge), Some(at)) => find_edge(doc, st, body, maker, edge, &|_| at, true).map(|(b, _)| b),
        _ => find_body(doc, st, body, maker, true),
    }
}

/// The body with the face named `face` marked at `at` of each body, and its faces of that name.
fn find_face<'a>(
    doc: &Document,
    st: &'a ModelState,
    body: &str,
    maker: u64,
    face: &str,
    at: &dyn Fn(&ModelBody) -> Vec3,
    renamed: bool,
) -> Option<(&'a ModelBody, Vec<usize>)> {
    find_marked(doc, st, (body, maker, renamed), |b| faces_named(b, face), |b, f| nearest_on_face(b, f, at(b)).map(|(_, d)| d))
}

/// The body with the edge named `edge` marked at `at` of each body, and its edges of that name.
fn find_edge<'a>(
    doc: &Document,
    st: &'a ModelState,
    body: &str,
    maker: u64,
    edge: &str,
    at: &dyn Fn(&ModelBody) -> Vec3,
    renamed: bool,
) -> Option<(&'a ModelBody, Vec<usize>)> {
    let of =
        |b: &ModelBody| edge_face_names(b).iter().enumerate().filter(|(_, n)| !n.is_empty() && same_edge_faces(n, edge)).map(|(i, _)| i).collect();
    find_marked(doc, st, (body, maker, renamed), of, |b, i| solidcraft_kernel::edge_distance(&b.body, i, at(b)).ok().flatten())
}

/// The body a marked face or edge is on now, and which of its faces or edges carry the saved name
/// (`of`; `off` is how far one lies from the point marked). The body called `name` comes first,
/// unless the point is no longer on it and is on another body of `maker` (the bodies of one feature
/// share face names, and renames can swap theirs). Without it, a body that has it where it was
/// marked, `maker`'s first (renamed, or joined into another), else `maker`'s one body (renamed and
/// moved). A record that follows its body's renames (`renamed` is false) keeps to the body called
/// `name` while that has it, and never takes `maker`'s one body for it. Each body's reach goes by
/// its size, so it is tested before distances are compared.
fn find_marked<'a>(
    doc: &Document,
    st: &'a ModelState,
    (name, maker, renamed): (&str, u64, bool),
    of: impl Fn(&ModelBody) -> Vec<usize>,
    off: impl Fn(&ModelBody, usize) -> Option<f64>,
) -> Option<(&'a ModelBody, Vec<usize>)> {
    let away = |b: &ModelBody, found: &[usize]| found.iter().filter_map(|i| off(b, *i)).min_by(f64::total_cmp);
    let named = find_body(doc, st, name, maker, renamed).filter(|b| !b.body.is_mesh()).map(|b| (b, of(b))).filter(|(_, found)| !found.is_empty());
    let by_name = named.as_ref().is_some_and(|(b, _)| b.name == name);
    if let Some((b, found)) = &named
        && by_name
        && (!renamed || away(b, found).is_some_and(|d| d <= reach(b)))
    {
        return named;
    }
    // One copy of a pattern is never another, even where a closer spacing puts it in its place.
    let copies = !renamed && doc.feature(maker).is_some_and(|f| matches!(f.kind, FeatureKind::Pattern { .. }));
    let mut sibling: Option<(f64, &ModelBody, Vec<usize>)> = None;
    let mut other: Option<(f64, &ModelBody, Vec<usize>)> = None;
    for b in st.bodies.iter().filter(|b| !b.body.is_mesh() && !(copies && b.feature == maker)) {
        let found = of(b);
        let Some(d) = away(b, &found).filter(|d| *d <= reach(b)) else { continue };
        let best = if maker != 0 && b.feature == maker { &mut sibling } else { &mut other };
        if best.as_ref().is_none_or(|(bd, ..)| d < *bd) {
            *best = Some((d, b, found));
        }
    }
    let held = |c: Option<(f64, &'a ModelBody, Vec<usize>)>| c.map(|(_, b, found)| (b, found));
    match held(sibling) {
        Some(there) => Some(there),
        None if by_name => named,
        None => held(other).or(named),
    }
}

/// The faces of `b` with the lasting name `name`, by B-rep face index.
pub(super) fn faces_named(b: &ModelBody, name: &str) -> Vec<usize> {
    solidcraft_doc::naming::face_names(b)
        .iter()
        .enumerate()
        .filter(|(_, n)| !n.is_empty() && persistent_name::same_face(n, name))
        .map(|(i, _)| i)
        .collect()
}

/// The name of each B-rep edge of `b`: its faces' lasting names, sorted, joined by `|` (as
/// `model.edges` lists them, without the number that tells repeated ones apart).
pub(super) fn edge_face_names(b: &ModelBody) -> Vec<String> {
    let faces = solidcraft_doc::naming::face_names(b);
    let topology = b.body.topology();
    (0..topology.edge_count())
        .map(|e| {
            let mut n: Vec<&str> = topology.edge_faces(e).iter().filter_map(|&f| faces.get(f).map(String::as_str)).collect();
            n.sort_unstable();
            n.dedup();
            n.join("|")
        })
        .collect()
}

/// An edge name without the number that tells repeated edges between the same faces apart.
fn edge_stem(name: &str) -> &str {
    name.rsplit_once('~').filter(|(_, k)| !k.is_empty() && k.bytes().all(|c| c.is_ascii_digit())).map_or(name, |(stem, _)| stem)
}

/// Whether two edge names are the same pair of faces, in either text form.
pub(super) fn same_edge_faces(a: &str, b: &str) -> bool {
    let (a, b) = (edge_stem(a), edge_stem(b));
    if a == b {
        return true;
    }
    let mut x: Vec<&str> = a.split('|').collect();
    let mut y: Vec<&str> = b.split('|').collect();
    x.sort_unstable();
    y.sort_unstable();
    x.len() == y.len() && x.iter().zip(&y).all(|(p, q)| persistent_name::same_face(p, q))
}

/// The point of face `face` nearest `p`, exactly, and how far `p` is from it.
fn nearest_on_face(b: &ModelBody, face: usize, p: Vec3) -> Option<(Vec3, f64)> {
    let far = b.body.size().max(1.0) * 10.0 + p.dist(Vec3::ZERO);
    let q = b.body.point_lies_on_face(face, p, far).ok()??;
    Some((q, q.dist(p)))
}

/// A point on edge `edge` of `b` near `p`, exactly: `p` taken onto the edge's two faces in turn
/// until it lies on both (an edge is where they meet).
fn near_edge(b: &ModelBody, edge: usize, p: Vec3) -> Option<Vec3> {
    let faces: Vec<usize> = b.body.topology().edge_uses(edge)?.map(|u| u.face as usize).collect();
    let (first, second) = (*faces.first()?, *faces.get(1).or(faces.first())?);
    let mut q = p;
    for _ in 0..8 {
        q = nearest_on_face(b, first, q)?.0;
        q = nearest_on_face(b, second, q)?.0;
        if solidcraft_kernel::edge_distance(&b.body, edge, q).ok().flatten().is_some_and(|d| d <= reach(b)) {
            return Some(q);
        }
    }
    Some(q)
}

fn imported(s: &Session, maker: u64) -> bool {
    s.doc.feature(maker).is_some_and(|f| matches!(f.kind, FeatureKind::Import { .. }))
}

/// A cylinder's surface origin may slide along its axis on re-export. Use the trimmed
/// face's centre and area instead. Also distinguish the inside of a bore from a boss.
fn face_geometry(b: &ModelBody, index: usize, at: Vec3) -> Option<Geometry> {
    use solidcraft_kernel::FaceSurface;
    match solidcraft_kernel::face_surface(&b.body, index)? {
        FaceSurface::Cylinder { origin, axis, radius } => {
            let (area, center) = b.body.face_centroid(index).ok()??;
            let normal = b.body.face_normal_at(index, at).ok()??;
            let inward = cad_geom::cylinder::inward_normal(point(at), point(origin), point(axis.vec()), point(normal));
            Some(Geometry::Cylinder { center: point(center), axis: point(axis.vec()), radius, area, inward })
        }
        FaceSurface::Plane { normal, .. } => Some(Geometry::Plane { normal: point(normal.vec()) }),
        FaceSurface::Cone { apex, axis, half_angle } => Some(Geometry::Cone { apex: point(apex), axis: point(axis.vec()), angle: half_angle }),
        _ => None,
    }
}

fn edge_geometry(b: &ModelBody, index: usize) -> Option<Geometry> {
    if let Some(line) = b.body.edge_line(index) {
        return Some(Geometry::Line { start: point(line.start), end: point(line.end) });
    }
    let c = solidcraft_kernel::edge_circle(&b.body, index)?;
    let (center, axis) = (point(c.center), point(c.axis.vec()));
    if (c.angle - std::f64::consts::TAU).abs() < 1e-6 {
        Some(Geometry::Circle { center, axis, radius: c.radius, full: true })
    } else if c.angle > 0. && c.angle < std::f64::consts::TAU {
        Some(Geometry::Arc { center, axis, start: point(c.start), sweep: c.angle })
    } else {
        None
    }
}

/// A display trace taken before an edit can remove the curve. Keep the kernel's
/// adaptive spacing, including both ends. Never use these rounded points to resolve a pick.
fn edge_samples(b: &ModelBody, index: usize) -> Option<Vec<[f64; 3]>> {
    let curve = b.body.edge_curve(index)?;
    let [a, z] = curve.interval();
    // Probe the whole interval, including both lobes of S curves whose midpoint
    // lies on the chord. Bound the work independently of the size of the model.
    const STEPS: usize = 4 * set::MAX_EDGE_SAMPLES;
    let points = (0..=STEPS)
        .map(|i| {
            let t = if i == STEPS { z } else { a + (z - a) * (i as f64 / STEPS as f64) };
            curve.point(t).filter(|p| p.is_finite())
        })
        .collect::<Option<Vec<_>>>()?;
    let mut tolerance = 0.005;
    for _ in 0..12 {
        let outline = solidcraft_kernel::points::simplify_polyline(&points, tolerance, 0.);
        if outline.len() <= set::MAX_EDGE_SAMPLES {
            let mut samples: Vec<_> = outline.into_iter().map(|p| point(p).map(|x| (x * 1000.).round() / 1000.)).collect();
            samples.dedup();
            return (samples.len() >= 2).then_some(samples);
        }
        tolerance *= 2.;
    }
    None
}

/// A viewport pick may lie slightly off the curve. Store the point on this exact
/// edge so the tighter tolerance on a later STEP import does not reject it.
fn edge_pick(b: &ModelBody, index: usize, at: Vec3) -> Option<Vec3> {
    let q = solidcraft_kernel::edge_closest_point(&b.body, index, at).ok()??;
    (q.dist(at) <= reach(b)).then_some(q)
}

fn edge_anchor(b: &ModelBody, index: usize, edge: String, at: Vec3, config: Option<String>) -> Anchor {
    let geometry = edge_geometry(b, index);
    let samples = if geometry.is_none() { edge_samples(b, index).unwrap_or_default() } else { Vec::new() };
    Anchor::Edge { body: b.name.clone(), maker: b.feature, edge, at: point(at), config, geometry, samples }
}

fn face_anchor(s: &Session, b: &ModelBody, index: usize, face: String, at: Vec3) -> Anchor {
    let geometry = if imported(s, b.feature) { face_geometry(b, index, at) } else { None };
    Anchor::Face { body: b.name.clone(), maker: b.feature, face, at: point(at), config: s.doc.configs.active.clone(), geometry }
}

/// A point on face `face` of `b`: the one nearest the middle of the body.
pub(super) fn point_on(b: &ModelBody, face: usize) -> Option<Vec3> {
    let middle = b.body.exact_bounds().ok()?.center();
    nearest_on_face(b, face, middle).map(|(q, _)| q)
}

/// The face of a body nearest `p` within a pick's reach, exactly: body, face, the point on it.
pub(super) fn face_at<'a>(st: &'a ModelState, body: Option<&'a ModelBody>, p: Vec3) -> Option<(&'a ModelBody, usize, Vec3)> {
    let bodies: Vec<&ModelBody> = match body {
        Some(b) => vec![b],
        None => st.bodies.iter().filter(|b| !b.body.is_mesh()).collect(),
    };
    let mut best: Option<(f64, &ModelBody, usize)> = None;
    for b in bodies {
        let r = reach(b);
        if body.is_none() && !b.body.exact_bounds().is_ok_and(|bb| bb.inflated(r).contains(p)) {
            continue;
        }
        if let Some((d, f)) = b.body.nearest_face(p)
            && d <= r
            && best.is_none_or(|(bd, ..)| d < bd)
        {
            best = Some((d, b, f));
        }
    }
    let (_, b, f) = best?;
    let q = b.body.point_lies_on_face(f, p, reach(b)).ok().flatten().unwrap_or(p);
    Some((b, f, q))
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
        let (index, on) = match at {
            Some(a) => faces
                .iter()
                .find_map(|f| b.body.point_lies_on_face(*f, a, reach(b)).ok().flatten().map(|q| (*f, q)))
                .ok_or_else(|| bad(cmd, format!("`at` does not lie on face `{face}` of `{}`", b.name)))?,
            None => {
                faces.iter().find_map(|f| point_on(b, *f).map(|q| (*f, q))).ok_or_else(|| bad(cmd, format!("face `{face}` has no point to mark")))?
            }
        };
        return Ok(Some(face_anchor(s, b, index, face, on)));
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
            Some(a) => one(found.iter().filter_map(|&(b, i)| Some((b, i, Some(edge_pick(b, i, a)?))))),
            None if found.len() == 1 => found.first().map(|&(b, i)| (b, i, None)),
            None => return Err(bad(cmd, format!("`{edge}` names {} edges: give `at`, a point on the one you mean", found.len()))),
        };
        let Some((b, index, at)) = pick else {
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
        return Ok(Some(edge_anchor(b, index, edge, at, config)));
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
        let name = occurrence_name(s, &path).ok_or_else(|| bad(cmd, "`occurrence` names no placed component"))?;
        return Ok(Some(Anchor::Occurrence { path, name, at: at.map(point) }));
    }
    if let Some(b) = body_ref {
        // A point on the body marks the face it lies on; a body alone, the body.
        if let Some(a) = at {
            let (b, f, q) = face_at(&st, Some(b), a).ok_or_else(|| bad(cmd, format!("`at` does not lie on `{}`", b.name)))?;
            if let Some(face) = b.picked_face_name(f, q) {
                return Ok(Some(face_anchor(s, b, f, face, q)));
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
            return Ok(Some(face_anchor(s, b, f, face, q)));
        }
        return Ok(Some(Anchor::Point { at: point(a) }));
    }
    Ok(None)
}

/// Capture the whole set or refuse it. An invalid pick must not silently shrink a review.
fn targets(s: &Session, p: &Value, cmd: &str, use_selection: bool) -> Result<Option<(Anchor, Vec<Anchor>)>> {
    let picks;
    let targets = p.get("targets").filter(|v| !v.is_null());
    let items = if let Some(raw) = targets {
        if ANCHOR_KEYS.iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
            return Err(bad(cmd, "give targets or one anchor, not both"));
        }
        let values = raw.as_array().ok_or_else(|| bad(cmd, "targets must be a list of picks"))?;
        if !(1..=set::MAX_TARGETS).contains(&values.len()) {
            return Err(bad(cmd, format!("give 1 to {} targets", set::MAX_TARGETS)));
        }
        picks = values.iter().map(|v| super::edit::selection_item(s, v.clone())).collect::<Result<Vec<_>>>()?;
        picks.as_slice()
    } else if let Some(anchor) = capture(s, p, cmd)? {
        return Ok(Some((anchor, Vec::new())));
    } else if use_selection && !s.selection.is_empty() {
        s.selection.as_slice()
    } else {
        return Ok(None);
    };
    if items.len() > set::MAX_TARGETS {
        return Err(bad(cmd, format!("select at most {} targets", set::MAX_TARGETS)));
    }
    let st = s.world_state()?;
    let mut anchors = Vec::with_capacity(items.len());
    for (i, sel) in items.iter().enumerate() {
        if (items.len() > 1 || targets.is_some()) && !matches!(sel, crate::Sel::Face { .. } | crate::Sel::Edge { .. } | crate::Sel::Vertex { .. }) {
            return Err(bad(cmd, "select only faces, edges and vertices"));
        }
        let anchor = from_pick(s, &st, sel).ok_or_else(|| bad(cmd, format!("cannot mark target {}", i + 1)))?;
        // Several points within the click tolerance can name the same vertex.
        if items[..i].iter().any(|other| crate::selection_context::same_item(sel, other))
            || (matches!(anchor, Anchor::Vertex { .. }) && anchors.contains(&anchor))
        {
            return Err(bad(cmd, "each target must be distinct"));
        }
        anchors.push(anchor);
    }
    Ok(Some((anchors.remove(0), anchors)))
}

fn from_pick(s: &Session, st: &ModelState, one: &crate::Sel) -> Option<Anchor> {
    let config = s.doc.configs.active.clone();
    match one {
        crate::Sel::Face { body, index, point: at } => {
            let b = st.body(body).filter(|b| !b.body.is_mesh())?;
            let face = b.picked_face_name(*index, *at)?;
            let q = b.body.point_lies_on_face(*index, *at, reach(b)).ok()??;
            Some(face_anchor(s, b, *index, face, q))
        }
        crate::Sel::Edge { body, index, point: at } => {
            let b = st.body(body).filter(|b| !b.body.is_mesh())?;
            let edge = edge_face_names(b).get(*index).filter(|n| !n.is_empty())?.clone();
            let q = edge_pick(b, *index, *at)?;
            Some(edge_anchor(b, *index, edge, q, config))
        }
        crate::Sel::Vertex { body, point: at } => {
            let b = st.body(body)?;
            let index = solidcraft_doc::naming::vertex_index_at(b, *at)?;
            let vertex = solidcraft_doc::naming::vertex_names(b).get(index).filter(|n| !n.is_empty())?.clone();
            Some(Anchor::Vertex { body: b.name.clone(), maker: b.feature, vertex, at: point(b.body.vertex_point(index)?), config })
        }
        crate::Sel::Body { name } => {
            let b = st.body(name)?;
            Some(Anchor::Body { body: b.name.clone(), maker: b.feature, at: None, config })
        }
        crate::Sel::Feature { id } => {
            s.doc.features.iter().find(|f| f.id == *id).map(|f| Anchor::Feature { feature: f.id, name: f.name.clone(), at: None })
        }
        crate::Sel::Occurrence { path } => occurrence_name(s, path).map(|name| Anchor::Occurrence { path: path.clone(), name, at: None }),
        _ => None,
    }
}

/// The name of the placed component at `path`, when each step sits in the component before it.
fn occurrence_name(s: &Session, path: &[u64]) -> Option<String> {
    let mut parent = 0;
    let mut name = None;
    for id in path {
        let o = s.doc.occurrences.iter().find(|o| o.id == *id && o.parent == parent)?;
        parent = o.component;
        name = Some(o.name.clone());
    }
    name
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

/// Where an anchor stands now.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Found {
    /// There, at `at` (the point it was marked at, or none).
    Anchored { at: Option<[f64; 3]> },
    /// There, but no longer where it was marked: now at `at`, `moved_by` mm from `was`.
    Moved { at: [f64; 3], was: [f64; 3], moved_by: f64 },
    /// Not in the model now, but still in the design: the history marker or the active
    /// configuration leaves it out.
    Hidden { why: String, was: Option<[f64; 3]> },
    /// Gone from the design, or never given.
    Gone { why: String, was: Option<[f64; 3]> },
    /// The original pick cannot be identified uniquely. Never offer a selection.
    Uncertain { why: String, was: [f64; 3] },
    /// Could not be checked.
    Unchecked { why: String },
}

impl Found {
    fn word(&self) -> &'static str {
        match self {
            Found::Anchored { .. } => "anchored",
            Found::Moved { .. } => "moved",
            Found::Hidden { .. } => "hidden",
            Found::Gone { .. } => "gone",
            Found::Uncertain { .. } => "uncertain",
            Found::Unchecked { .. } => "unchecked",
        }
    }

    pub(crate) fn to_value(&self) -> Value {
        let mut v = json!({ "state": self.word() });
        match self {
            Found::Anchored { at } => {
                if let Some(a) = at {
                    v["at"] = json!(a);
                }
            }
            Found::Moved { at, was, moved_by } => {
                v["at"] = json!(at);
                v["was"] = json!(was);
                v["moved_by"] = json!(moved_by);
            }
            Found::Hidden { why, was } | Found::Gone { why, was } => {
                v["why"] = json!(why);
                if let Some(w) = was {
                    v["was"] = json!(w);
                }
            }
            Found::Uncertain { why, was } => {
                v["why"] = json!(why);
                v["was"] = json!(was);
            }
            Found::Unchecked { why } => v["why"] = json!(why),
        }
        v
    }
}

/// How [`stand`] looks for what was marked and how a reason speaks of it: a markup is on a face, a
/// kept measurement measures it (`measurement.list`, which finds its faces and edges here too).
pub(super) struct Words {
    /// Whether the record may still call its body by a name it had: a set of markups lies beside
    /// the design, where a rename does not reach it. A kept measurement is in the design and
    /// follows every rename, so a body of another name is another body.
    pub renamed: bool,
    /// After "the face of `Pin`", for the face a record names.
    pub on_it: &'static str,
    /// What was done to it, before the configuration it was done in.
    pub done: &'static str,
    /// What became of something no feature makes any more.
    pub gone: &'static str,
}

pub(super) const MARKUP: Words = Words { renamed: true, on_it: " it was on", done: "marked", gone: "was deleted or replaced" };

/// Why a face, edge or body that is not in the model is hidden rather than gone: the features
/// that make it are all still in the design, and the history marker, a suppression or another
/// configuration leaves one of them out. `None`: it is gone.
pub(super) fn hidden_why(s: &Session, features: &[u64], config: Option<&str>, what: &str, words: &Words) -> Option<String> {
    let doc = &s.doc;
    let mut out = None;
    for id in features.iter().filter(|id| **id != 0) {
        let i = doc.feature_index(*id)?;
        let f = doc.features.get(i)?;
        if out.is_none() {
            if doc.marker.is_some_and(|m| i >= m) {
                out = Some(format!("{what} is past the history marker (made by `{}`)", f.name));
            } else if f.suppressed {
                out = Some(format!("{what} is made by `{}`, which is suppressed", f.name));
            }
        }
    }
    if out.is_none() && config != doc.configs.active.as_deref() {
        let marked = config.map_or_else(|| "with no configuration".to_string(), |c| format!("in configuration `{c}`"));
        let now = doc.configs.active.as_deref().map_or_else(|| "none is active now".to_string(), |c| format!("`{c}` is active now"));
        out = Some(format!("{what} was {} {marked}; {now}", words.done));
    }
    out
}

/// The features a face name says made the face.
fn face_features(name: &str) -> Vec<u64> {
    persistent_name::FaceName::parse(name).map(|f| f.features().into_iter().map(|id| id.0).collect()).unwrap_or_default()
}

/// An edge or vertex is named by its incident faces, including faces made
/// by features applied after the body was imported.
fn target_features(name: &str, maker: u64) -> Vec<u64> {
    edge_stem(name).split('|').flat_map(face_features).chain(std::iter::once(maker)).collect()
}

/// Where `anchor` stands in the session's model now.
pub(crate) fn found(s: &Session, st: &ModelState, anchor: &Anchor) -> Found {
    stand(s, st, anchor, &MARKUP).0
}

/// Where `anchor` stands in the model `st` now, in `words`, and for a face, edge or body that is
/// there, its body and its index on it (the one nearest the point marked, of several with the name).
pub(super) fn stand<'a>(s: &Session, st: &'a ModelState, anchor: &Anchor, words: &Words) -> (Found, Option<(&'a ModelBody, Option<usize>)>) {
    stand_on(s, st, anchor, words, &|_, at| at)
}

/// [`stand`], with where the point marked lies on each body now (`on`).
pub(super) fn stand_on<'a>(
    s: &Session,
    st: &'a ModelState,
    anchor: &Anchor,
    words: &Words,
    on: &dyn Fn(&ModelBody, Vec3) -> Vec3,
) -> (Found, Option<(&'a ModelBody, Option<usize>)>) {
    let hidden_or_gone = |features: &[u64], config: &Option<String>, what: &str, was: Option<[f64; 3]>| {
        let found = match hidden_why(s, features, config.as_deref(), what, words) {
            Some(why) => Found::Hidden { why, was },
            None => Found::Gone { why: format!("{what} {}", words.gone), was },
        };
        (found, None)
    };
    match anchor {
        Anchor::Face { body, maker, face, at, config, .. } => {
            let Some((b, faces)) = find_face(&s.doc, st, body, *maker, face, &|b| on(b, vec(*at)), words.renamed) else {
                let mut features = face_features(face);
                features.push(*maker);
                let what = match find_body(&s.doc, st, body, *maker, words.renamed) {
                    Some(b) => format!("the face of `{}`{}", b.name, words.on_it),
                    None => format!("the body `{body}` this face was on"),
                };
                return hidden_or_gone(&features, config, &what, Some(*at));
            };
            let p = on(b, vec(*at));
            let mut near: Vec<(f64, Vec3, usize)> = faces.iter().filter_map(|f| nearest_on_face(b, *f, p).map(|(q, d)| (d, q, *f))).collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            match near.first() {
                Some((d, ..)) if !words.renamed && !told_apart(*d, near.get(1).map(|n| n.0)) => (one_of_several(b, "face"), None),
                Some((d, _, f)) if *d <= reach(b) => (Found::Anchored { at: Some(point(p)) }, Some((b, Some(*f)))),
                Some((d, q, f)) => (Found::Moved { at: point(*q), was: point(p), moved_by: *d }, Some((b, Some(*f)))),
                None => (Found::Unchecked { why: format!("the face of `{}` could not be measured", b.name) }, None),
            }
        }
        Anchor::Edge { body, maker, edge, at, config, .. } => {
            let Some((b, edges)) = find_edge(&s.doc, st, body, *maker, edge, &|b| on(b, vec(*at)), words.renamed) else {
                let features = target_features(edge, *maker);
                let what = match find_body(&s.doc, st, body, *maker, words.renamed) {
                    Some(b) => format!("the edge of `{}`{}", b.name, words.on_it),
                    None => format!("the body `{body}` this edge was on"),
                };
                return hidden_or_gone(&features, config, &what, Some(*at));
            };
            let p = on(b, vec(*at));
            let mut near: Vec<(f64, usize)> =
                edges.iter().filter_map(|i| solidcraft_kernel::edge_distance(&b.body, *i, p).ok().flatten().map(|d| (d, *i))).collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            let unchecked = || (Found::Unchecked { why: format!("the edge of `{}` could not be measured", b.name) }, None);
            match near.first() {
                Some((d, _)) if !words.renamed && !told_apart(*d, near.get(1).map(|n| n.0)) => (one_of_several(b, "edge"), None),
                Some((d, i)) if *d <= reach(b) => (Found::Anchored { at: Some(point(p)) }, Some((b, Some(*i)))),
                Some((_, i)) => match near_edge(b, *i, p) {
                    Some(q) => (Found::Moved { at: point(q), was: point(p), moved_by: q.dist(p) }, Some((b, Some(*i)))),
                    None => unchecked(),
                },
                None => unchecked(),
            }
        }
        Anchor::Body { body, maker, at, config } => match find_body(&s.doc, st, body, *maker, words.renamed) {
            Some(b) => (Found::Anchored { at: *at }, Some((b, None))),
            None => hidden_or_gone(&[*maker], config, &format!("the body `{body}`"), *at),
        },
        Anchor::Feature { feature, name, at } => match s.doc.features.iter().find(|f| f.id == *feature) {
            Some(_) => (Found::Anchored { at: *at }, None),
            None => {
                let name = s.doc.deleted_feature_names.get(feature).unwrap_or(name);
                (Found::Gone { why: format!("the feature `{name}` was deleted"), was: *at }, None)
            }
        },
        Anchor::Occurrence { path, name, at } => match occurrence_name(s, path) {
            Some(_) => (Found::Anchored { at: *at }, None),
            None => (Found::Gone { why: format!("the component `{name}` was removed from the assembly"), was: *at }, None),
        },
        Anchor::Vertex { body, maker, vertex, at, config } => {
            let hit =
                find_body(&s.doc, st, body, *maker, words.renamed).and_then(|b| solidcraft_doc::naming::locate_vertex(b, vertex, vec(*at)).ok());
            let found = match hit {
                Some(h) if h.on_point => Found::Anchored { at: Some(point(h.point)) },
                Some(h) if h.verified => Found::Moved { at: point(h.point), was: *at, moved_by: h.point.dist(vec(*at)) },
                Some(_) => uncertain(*at),
                None => {
                    let features = target_features(vertex, *maker);
                    match hidden_why(s, &features, config.as_deref(), "the vertex", words) {
                        Some(why) => Found::Hidden { why, was: Some(*at) },
                        None => Found::Gone { why: format!("the vertex on {body} was removed"), was: Some(*at) },
                    }
                }
            };
            (found, None)
        }
        Anchor::Point { at } => (Found::Anchored { at: Some(*at) }, None),
        Anchor::View {} => (Found::Anchored { at: None }, None),
        Anchor::Unanchored { why, .. } => (Found::Gone { why: why.clone(), was: None }, None),
    }
}

/// Whether the nearest of several faces or edges of one name, `d` from the point marked, is surely
/// the one marked: the `next` is at least twice as far, and does not meet it at the point.
pub(super) fn told_apart(d: f64, next: Option<f64>) -> bool {
    next.is_none_or(|next| next > 1e-6 && 2.0 * d <= next)
}

/// `b` has several of `what` with the name marked, and which of them was can't be told.
fn one_of_several(b: &ModelBody, what: &str) -> Found {
    Found::Gone { why: format!("`{}` has more than one {what} of that name now, and which one was measured can't be told", b.name), was: None }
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
            if let Some(current) = occurrence_name(s, path) {
                *name = current;
            }
        }
        _ => {}
    }
    now
}

/// Use the same named topology and point as the status check. Never replay old indices.
fn replay(s: &Session, st: &ModelState, a: &Anchor, location: &Found) -> Option<crate::Sel> {
    let p = match location {
        Found::Anchored { at: Some(at) } | Found::Moved { at, .. } => vec(*at),
        _ => return None,
    };
    match a {
        Anchor::Face { body, maker, face, at, .. } => {
            let (b, indices) = find_face(&s.doc, st, body, *maker, face, &|_| vec(*at), MARKUP.renamed)?;
            let mut matches = indices.into_iter().filter(|i| b.body.point_lies_on_face(*i, p, reach(b)).ok().flatten().is_some());
            let index = matches.next()?;
            matches.next().is_none().then(|| crate::Sel::Face { body: b.name.clone(), index, point: p })
        }
        Anchor::Edge { body, maker, edge, at, .. } => {
            let (b, indices) = find_edge(&s.doc, st, body, *maker, edge, &|_| vec(*at), MARKUP.renamed)?;
            let mut matches =
                indices.into_iter().filter(|i| solidcraft_kernel::edge_distance(&b.body, *i, p).ok().flatten().is_some_and(|d| d <= reach(b)));
            let index = matches.next()?;
            matches.next().is_none().then(|| crate::Sel::Edge { body: b.name.clone(), index, point: p })
        }
        Anchor::Vertex { body, maker, .. } => {
            let b = find_body(&s.doc, st, body, *maker, MARKUP.renamed)?;
            Some(crate::Sel::Vertex { body: b.name.clone(), point: p })
        }
        _ => None,
    }
}

/// Unlike pick tolerance this must not grow to several mm on a large imported assembly.
const MATCH_MM: f64 = 1e-5;
fn uncertain(was: [f64; 3]) -> Found {
    Found::Uncertain { why: "No unique geometric match for the saved pick. Check the original location before reattaching.".into(), was }
}

fn one<T>(mut matches: impl Iterator<Item = T>) -> Option<T> {
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

/// Imported names such as F3:face:14 are ordinals. Only a unique exact match on this
/// body can restore a pick. Even if the name still exists, do not prefer it in a tie.
fn imported_pick(b: &ModelBody, a: &Anchor, p: Vec3) -> Option<crate::Sel> {
    use solidcraft_kernel::FaceSurface;
    let aligned = |v: Vec3, axis: [f64; 3], unsigned| cad_geom::vector::directions_aligned(point(v), axis, 1. - 1e-9, unsigned);
    match a {
        Anchor::Face { geometry, face, .. } => {
            let names = geometry.is_none().then(|| solidcraft_doc::naming::face_names(b));
            one((0..b.body.face_count()).filter_map(|index| {
                let q = match geometry {
                    Some(Geometry::Cylinder { center, axis, radius, area, inward }) => {
                        let FaceSurface::Cylinder { origin, axis: dir, radius: r } = solidcraft_kernel::face_surface(&b.body, index)? else {
                            return None;
                        };
                        // Same axis, axial span, trimmed centroid and wall side. Only the
                        // radius may change. Large jumps need an explicit reattachment.
                        let resized = (r - radius).abs() > MATCH_MM;
                        if !aligned(dir.vec(), *axis, true)
                            || (resized && cad_geom::vec_geom::line_point_distance(origin, dir.vec(), vec(*center)) > MATCH_MM)
                            || (r - radius).abs() > radius * 0.25 + MATCH_MM
                        {
                            return None;
                        }
                        let (size, c) = b.body.face_centroid(index).ok()??;
                        if c.dist(vec(*center)) > MATCH_MM || (size / r - area / radius).abs() > MATCH_MM {
                            return None;
                        }
                        let (q, d) = nearest_on_face(b, index, p)?;
                        let normal = b.body.face_normal_at(index, q).ok()??;
                        if (d - (r - radius).abs()).abs() > MATCH_MM
                            || cad_geom::cylinder::inward_normal(point(q), point(origin), point(dir.vec()), point(normal)) != *inward
                        {
                            return None;
                        }
                        q
                    }
                    Some(Geometry::Plane { normal }) => {
                        let FaceSurface::Plane { normal: n, .. } = solidcraft_kernel::face_surface(&b.body, index)? else { return None };
                        if !aligned(n.vec(), *normal, false) {
                            return None;
                        }
                        b.body.point_lies_on_face(index, p, MATCH_MM).ok()??
                    }
                    Some(Geometry::Cone { apex, axis, angle }) => {
                        let FaceSurface::Cone { apex: q, axis: n, half_angle } = solidcraft_kernel::face_surface(&b.body, index)? else {
                            return None;
                        };
                        if q.dist(vec(*apex)) > MATCH_MM || !aligned(n.vec(), *axis, false) || (half_angle - angle).abs() > 1e-9 {
                            return None;
                        }
                        b.body.point_lies_on_face(index, p, MATCH_MM).ok()??
                    }
                    None if persistent_name::same_face(names.as_ref()?.get(index)?, face) => b.body.point_lies_on_face(index, p, MATCH_MM).ok()??,
                    _ => return None,
                };
                Some(crate::Sel::Face { body: b.name.clone(), index, point: q })
            }))
        }
        Anchor::Edge { geometry, edge, .. } => {
            let names = geometry.is_none().then(|| edge_face_names(b));
            one((0..b.body.edge_count()).filter_map(|index| {
                match geometry {
                    Some(Geometry::Circle { center, axis, radius, full }) => {
                        let c = solidcraft_kernel::edge_circle(&b.body, index)?;
                        if c.center.dist(vec(*center)) > MATCH_MM
                            || (c.radius - radius).abs() > MATCH_MM
                            || !aligned(c.axis.vec(), *axis, true)
                            || *full != ((c.angle - std::f64::consts::TAU).abs() < 1e-6)
                        {
                            return None;
                        }
                    }
                    Some(Geometry::Arc { center, axis, start, sweep }) => {
                        let c = solidcraft_kernel::edge_circle(&b.body, index)?;
                        // Re-exporting an arc can reverse both the axis and the ends.
                        let first = if aligned(c.axis.vec(), *axis, false) { c.start } else { c.end };
                        if c.center.dist(vec(*center)) > MATCH_MM
                            || !aligned(c.axis.vec(), *axis, true)
                            || first.dist(vec(*start)) > MATCH_MM
                            || (c.angle - sweep).abs() * c.radius > MATCH_MM
                        {
                            return None;
                        }
                    }
                    Some(Geometry::Line { start, end }) => {
                        let line = b.body.edge_line(index)?;
                        let (u, v) = (vec(*start), vec(*end));
                        if !(line.start.dist(u) <= MATCH_MM && line.end.dist(v) <= MATCH_MM
                            || line.start.dist(v) <= MATCH_MM && line.end.dist(u) <= MATCH_MM)
                        {
                            return None;
                        }
                    }
                    None if same_edge_faces(names.as_ref()?.get(index)?, edge) => {}
                    _ => return None,
                }
                let q = solidcraft_kernel::edge_closest_point(&b.body, index, p).ok()??;
                (q.dist(p) <= MATCH_MM).then(|| crate::Sel::Edge { body: b.name.clone(), index, point: q })
            }))
        }
        Anchor::Vertex { .. } => {
            let q = one((0..b.body.topology().vertex_count()).filter_map(|i| b.body.vertex_point(i)).filter(|v| v.dist(p) <= MATCH_MM))?;
            Some(crate::Sel::Vertex { body: b.name.clone(), point: q })
        }
        _ => None,
    }
}

/// Status and selection are one decision. In particular, a successful geometric match
/// must not be followed by an independent lookup using the stale ordinal.
fn resolve_target(s: &Session, st: &ModelState, a: &Anchor) -> (Found, Option<crate::Sel>) {
    let (body, maker, at, config, name) = match a {
        Anchor::Face { body, maker, at, config, face: name, .. }
        | Anchor::Edge { body, maker, at, config, edge: name, .. }
        | Anchor::Vertex { body, maker, at, config, vertex: name } => (body, *maker, *at, config, name),
        _ => return (found(s, st, a), None),
    };
    if imported(s, maker) {
        if let Some(why) = hidden_why(s, &target_features(name, maker), config.as_deref(), "the imported target", &MARKUP) {
            return (Found::Hidden { why, was: Some(at) }, None);
        }
        let item = find_body(&s.doc, st, body, maker, MARKUP.renamed).and_then(|b| imported_pick(b, a, vec(at)));
        let p = match &item {
            Some(crate::Sel::Face { point, .. } | crate::Sel::Edge { point, .. } | crate::Sel::Vertex { point, .. }) => *point,
            _ => return (uncertain(at), None),
        };
        let d = p.dist(vec(at));
        let location = if d <= MATCH_MM { Found::Anchored { at: Some(point(p)) } } else { Found::Moved { at: point(p), was: at, moved_by: d } };
        return (location, item);
    }
    let location = found(s, st, a);
    let item = replay(s, st, a, &location);
    if item.is_none() && matches!(location, Found::Anchored { .. } | Found::Moved { .. }) {
        return (uncertain(at), None);
    }
    (location, item)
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
        "target_revision": m.history.len(),
        "anchor": serde_json::to_value(named_now(s, &m.anchor)).unwrap_or(Value::Null),
        "images": images,
        "by": m.by,
        "made": m.made,
        "changed": m.changed,
    });
    if matches!(m.anchor, Anchor::Face { .. } | Anchor::Edge { .. } | Anchor::Vertex { .. }) {
        let resolved: Vec<_> = m.anchors().map(|a| resolve_target(s, st, a)).collect();
        let mut targets = Vec::with_capacity(resolved.len());
        for (i, (a, (location, item))) in m.anchors().zip(&resolved).enumerate() {
            let duplicate = item.as_ref().is_some_and(|pick| {
                resolved
                    .iter()
                    .enumerate()
                    .any(|(j, (_, other))| i != j && other.as_ref().is_some_and(|x| crate::selection_context::same_item(x, pick)))
            });
            let status = if duplicate { uncertain(a.at().unwrap_or_default()).to_value() } else { location.to_value() };
            if i == 0 {
                v["found"] = status.clone();
            }
            let mut target = json!({"anchor":a,"found":status});
            if let Some(pick) = item
                && !duplicate
            {
                target["item"] = json!(pick);
            }
            targets.push(target);
        }
        v["targets"] = Value::Array(targets);
    } else {
        v["found"] = found(s, st, &m.anchor).to_value();
    }
    if !m.history.is_empty() {
        v["history"] = json!(m.history);
    }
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
    let mut the_set = match &s.hosted_review {
        Some(hosted) => set::parse(hosted.text()),
        None => set::read(&path),
    }
    .map_err(|e| bad(CMD, e))?;
    // Omit potentially large display data before building the response. This is
    // the read-only copy, so listing the set never drops samples from disk.
    if !p.get("include_samples").and_then(Value::as_bool).unwrap_or(false) {
        for m in &mut the_set.markups {
            for a in std::iter::once(&mut m.anchor).chain(&mut m.additional).chain(m.history.iter_mut().flat_map(|h| &mut h.previous)) {
                if let Anchor::Edge { samples, .. } = a {
                    samples.clear();
                }
            }
        }
    }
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
    let (mut anchor, additional) = match targets(s, p, CMD, view.is_none())? {
        Some(group) => group,
        None if view.is_some() => (Anchor::View {}, Vec::new()),
        None => return Err(bad(CMD, "say what the markup is on, give targets or select geometry")),
    };
    let guid = new_guid();
    let at = now();
    let made = Markup {
        id: 0,
        guid: guid.clone(),
        status: Status::Open,
        thread: vec![Message { by: by.clone(), at, text }],
        anchor: anchor.clone(),
        additional,
        history: Vec::new(),
        view,
        images: Vec::new(),
        by,
        made: at,
        changed: at,
        outcome: None,
    };
    let id = update(s, &path, move |the_set| {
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
    if let Anchor::Edge { samples, .. } = &mut anchor {
        samples.clear();
    }
    Ok(json!({
        "markup": id,
        "guid": guid,
        "set": path,
        "anchor": serde_json::to_value(&anchor).unwrap_or(Value::Null),
        "found": resolve_target(s, &st, &anchor).0.to_value(),
    }))
}

/// One change to markup `markup`, under the set's lock: `step` gets it and the time.
fn change(s: &mut Session, p: &Value, cmd: &str, step: impl FnOnce(&mut Markup, u64) -> std::result::Result<Value, String>) -> Result<Value> {
    let path = set_path(s, p, cmd)?;
    let at = now();
    let (id, status, extra) = update(s, &path, |the_set| {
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

/// Projecting a saved pick back onto the same surface can perturb the last digits.
/// Ignore that drift only when every other part of the anchor still agrees.
fn same_pick(saved: &Anchor, picked: &Anchor) -> bool {
    if saved == picked {
        return true;
    }
    let mut candidate = picked.clone();
    if let Some(was) = saved.at()
        && let Anchor::Face { at, .. } | Anchor::Edge { at, .. } | Anchor::Vertex { at, .. } = &mut candidate
        && vec(was).dist(vec(*at)) <= MATCH_MM
    {
        *at = was;
    }
    *saved == candidate
}

fn markup_edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "markup.edit";
    let by = who(p, CMD)?;
    let text = str_(p, "text").map(str::to_string);
    if let Some(t) = &text {
        set::check_text(t, set::MAX_NOTE).map_err(|e| bad(CMD, e))?;
    }
    let anchor = targets(s, p, CMD, false)?;
    let view = view_of(p, CMD)?;
    if text.is_none() && anchor.is_none() && view.is_none() {
        return Err(bad(CMD, "give the note's new `text`, what it is on now, or its `view`"));
    }
    let reason =
        p.get("reason").filter(|v| !v.is_null()).map(|v| v.as_str().map(str::to_owned).ok_or_else(|| bad(CMD, "reason must be text"))).transpose()?;
    let expected = p
        .get("if_target_revision")
        .filter(|v| !v.is_null())
        .map(|v| v.as_u64().ok_or_else(|| bad(CMD, "if_target_revision must be a nonnegative integer")))
        .transpose()?;
    if anchor.is_none() && (reason.is_some() || expected.is_some()) {
        return Err(bad(CMD, "reason and if_target_revision require replacement targets"));
    }
    if let Some(why) = &reason {
        set::check_text(why, set::MAX_REPLY).map_err(|e| bad(CMD, e))?;
    }
    change(s, p, CMD, |m, at| {
        if expected.is_some_and(|rev| rev != m.history.len() as u64) {
            return Err("the targets changed. Read markup.list again before reattaching".into());
        }
        if let Some(t) = text {
            if by != m.by {
                return Err(format!("only the markup's maker ({}) changes its note: reply instead", m.by));
            }
            if let Some(first) = m.thread.first_mut() {
                first.text = t;
            }
        }
        if let Some((a, additional)) = anchor
            && (m.additional.len() != additional.len()
                || !m.anchors().zip(std::iter::once(&a).chain(&additional)).all(|(old, new)| same_pick(old, new)))
        {
            let previous = m.anchors().cloned().collect();
            m.history.push(Reattachment { by, at, previous, reason });
            m.anchor = a;
            m.additional = additional;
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
    if s.hosted_review.is_some() {
        return Err(bad(CMD, "pictures require saving the design file"));
    }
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
    let hosted = s.hosted_review.is_some();
    let (id, files) = update(s, &path, |the_set| {
        let id = which(the_set, p)?;
        let i = the_set.markups.iter().position(|m| m.id == id).ok_or_else(|| format!("no markup {id}"))?;
        if hosted && !the_set.markups[i].images.is_empty() {
            return Err("deleting a markup with pictures requires saving the design file".into());
        }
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
