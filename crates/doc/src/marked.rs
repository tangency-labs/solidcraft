//! Finding what a record marked on a body: a review markup (`markup.*`) and a kept measurement
//! (`measurement.*`, [`crate::measured_at`]) name a face, an edge or a body by its body, the
//! feature that made it, its lasting name and the point picked, and find it in the model as it is
//! now with exact geometry.

use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use crate::{Document, FeatureKind, ModelBody, ModelState, persistent_name};

/// Largest coordinate a marked point may have (mm).
pub const MAX_COORD: f64 = 1e9;

pub fn point(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn vec(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// How far a picked point may lie from a body's exact face and still be on it.
pub fn reach(b: &ModelBody) -> f64 {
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
pub fn converted(doc: &Document, b: &ModelBody, maker: u64) -> bool {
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
pub fn faces_named(b: &ModelBody, name: &str) -> Vec<usize> {
    crate::naming::face_names(b).iter().enumerate().filter(|(_, n)| !n.is_empty() && persistent_name::same_face(n, name)).map(|(i, _)| i).collect()
}

/// The name of each B-rep edge of `b`: its faces' lasting names, sorted, joined by `|` (as
/// `model.edges` lists them, without the number that tells repeated ones apart).
pub fn edge_face_names(b: &ModelBody) -> Vec<String> {
    let faces = crate::naming::face_names(b);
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
pub fn same_edge_faces(a: &str, b: &str) -> bool {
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

/// A point on face `face` of `b`: the one nearest the middle of the body.
pub fn point_on(b: &ModelBody, face: usize) -> Option<Vec3> {
    let middle = b.body.exact_bounds().ok()?.center();
    nearest_on_face(b, face, middle).map(|(q, _)| q)
}

/// The face of a body nearest `p` within a pick's reach, exactly: body, face, the point on it.
pub fn face_at<'a>(st: &'a ModelState, body: Option<&'a ModelBody>, p: Vec3) -> Option<(&'a ModelBody, usize, Vec3)> {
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

/// The name of the placed component at `path`, when each step sits in the component before it.
pub fn occurrence_name(doc: &Document, path: &[u64]) -> Option<String> {
    let mut parent = 0;
    let mut name = None;
    for id in path {
        let o = doc.occurrences.iter().find(|o| o.id == *id && o.parent == parent)?;
        parent = o.component;
        name = Some(o.name.clone());
    }
    name
}

/// What is said of the component called `name` once no placement is at the path marked.
pub fn component_removed(name: &str) -> String {
    format!("the component `{name}` was removed from the assembly")
}

/// Where what was marked stands now.
#[derive(Debug, Clone, PartialEq)]
pub enum Found {
    /// There, at `at` (the point it was marked at, or none).
    Anchored { at: Option<[f64; 3]> },
    /// There, but no longer where it was marked: now at `at`, `moved_by` mm from `was`.
    Moved { at: [f64; 3], was: [f64; 3], moved_by: f64 },
    /// Not in the model now, but still in the design: the history marker or the active
    /// configuration leaves it out.
    Hidden { why: String, was: Option<[f64; 3]> },
    /// Gone from the design, or never given.
    Gone { why: String, was: Option<[f64; 3]> },
    /// Could not be checked.
    Unchecked { why: String },
}

/// How [`stand_on`] looks for what was marked and how a reason speaks of it: a markup is on a face, a
/// kept measurement measures it (`measurement.list`, which finds its faces and edges here too).
pub struct Words {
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

/// Why a face, edge or body that is not in the model is hidden rather than gone: the features
/// that make it are all still in the design, and the history marker, a suppression or another
/// configuration leaves one of them out. `None`: it is gone.
pub fn hidden_why(doc: &Document, features: &[u64], config: Option<&str>, what: &str, words: &Words) -> Option<String> {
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

/// A face, an edge or a body as a record names it: the body and the feature that made it (0: not
/// known), its lasting name, the point marked and the configuration that was active then.
#[derive(Clone, Copy, Debug)]
pub enum Marked<'a> {
    Face { body: &'a str, maker: u64, face: &'a str, at: [f64; 3], config: Option<&'a str> },
    Edge { body: &'a str, maker: u64, edge: &'a str, at: [f64; 3], config: Option<&'a str> },
    Body { body: &'a str, maker: u64, at: Option<[f64; 3]>, config: Option<&'a str> },
}

/// Where `marked` stands in the model `st` now, in `words`, and for a face, edge or body that is
/// there, its body and its index on it (the one nearest the point marked, of several with the
/// name). `on` says where the point marked lies on each body now.
pub fn stand_on<'a>(
    doc: &Document,
    st: &'a ModelState,
    marked: Marked<'_>,
    words: &Words,
    on: &dyn Fn(&ModelBody, Vec3) -> Vec3,
) -> (Found, Option<(&'a ModelBody, Option<usize>)>) {
    let hidden_or_gone = |features: &[u64], config: Option<&str>, what: &str, was: Option<[f64; 3]>| {
        let found = match hidden_why(doc, features, config, what, words) {
            Some(why) => Found::Hidden { why, was },
            None => Found::Gone { why: format!("{what} {}", words.gone), was },
        };
        (found, None)
    };
    match marked {
        Marked::Face { body, maker, face, at, config } => {
            let Some((b, faces)) = find_face(doc, st, body, maker, face, &|b| on(b, vec(at)), words.renamed) else {
                let mut features = face_features(face);
                features.push(maker);
                let what = match find_body(doc, st, body, maker, words.renamed) {
                    Some(b) => format!("the face of `{}`{}", b.name, words.on_it),
                    None => format!("the body `{body}` this face was on"),
                };
                return hidden_or_gone(&features, config, &what, Some(at));
            };
            let p = on(b, vec(at));
            let mut near: Vec<(f64, Vec3, usize)> = faces.iter().filter_map(|f| nearest_on_face(b, *f, p).map(|(q, d)| (d, q, *f))).collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            match near.first() {
                Some((d, ..)) if !words.renamed && !told_apart(*d, near.get(1).map(|n| n.0)) => (one_of_several(b, "face"), None),
                Some((d, _, f)) if *d <= reach(b) => (Found::Anchored { at: Some(point(p)) }, Some((b, Some(*f)))),
                Some((d, q, f)) => (Found::Moved { at: point(*q), was: point(p), moved_by: *d }, Some((b, Some(*f)))),
                None => (Found::Unchecked { why: format!("the face of `{}` could not be measured", b.name) }, None),
            }
        }
        Marked::Edge { body, maker, edge, at, config } => {
            let Some((b, edges)) = find_edge(doc, st, body, maker, edge, &|b| on(b, vec(at)), words.renamed) else {
                let mut features: Vec<u64> = edge_stem(edge).split('|').flat_map(face_features).collect();
                features.push(maker);
                let what = match find_body(doc, st, body, maker, words.renamed) {
                    Some(b) => format!("the edge of `{}`{}", b.name, words.on_it),
                    None => format!("the body `{body}` this edge was on"),
                };
                return hidden_or_gone(&features, config, &what, Some(at));
            };
            let p = on(b, vec(at));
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
        Marked::Body { body, maker, at, config } => match find_body(doc, st, body, maker, words.renamed) {
            Some(b) => (Found::Anchored { at }, Some((b, None))),
            None => hidden_or_gone(&[maker], config, &format!("the body `{body}`"), at),
        },
    }
}

/// Whether the nearest of several faces or edges of one name, `d` from the point marked, is surely
/// the one marked: the `next` is at least twice as far, and does not meet it at the point.
pub fn told_apart(d: f64, next: Option<f64>) -> bool {
    next.is_none_or(|next| next > 1e-6 && 2.0 * d <= next)
}

/// `b` has several of `what` with the name marked, and which of them was can't be told.
fn one_of_several(b: &ModelBody, what: &str) -> Found {
    Found::Gone { why: format!("`{}` has more than one {what} of that name now, and which one was measured can't be told", b.name), was: None }
}
