//! Opening a design whose saved model another build computed (another version, or the same
//! version on another operating system): the open evaluates the design again, and here the
//! rebuild is compared with the model the file kept, body by body. A body that came out
//! differently is kept as it was saved, the model the user saw when saving: a Remove feature takes
//! the rebuilt body away and a base feature brings the saved B-rep back, as Remove History does,
//! in one undo step, so Undo shows the rebuilt body. The open says which body differed and how.
//! A design whose rebuild matches is left exactly as it opened.
//!
//! The comparison is on the exact geometry, within the bodies' own tolerances: topology counts
//! and every vertex's place, then points along every edge and every face's surface. An edge or a
//! face held another way is the same, so those count only when the volume or the area changed
//! too. Rounding that differs between builds and operating systems stays far inside it.

use solidcraft_doc::{BodyName, Document, FeatureKind, ModelBody, ModelState, SavedModel};
use solidcraft_geom::Vec3Geom as _;

use super::remove_history::{FrozenPayload, freeze, moved};
use crate::{Session, Snapshot};

/// The undo step's label: Undo gives the rebuilt bodies back.
const LABEL: &str = "Keep Saved Model";
/// Above this many faces a body's faces are matched by their place in the body only.
const MAX_FACE_SCAN: usize = 4000;
/// The least distance two vertices may be apart and still be one (mm), whatever their tolerances.
const BASE_TOL: f64 = 1e-6;

/// How the rebuilt body `rebuilt` differs from `saved`, in plain words; `None` when it is the
/// same shape within tolerance.
pub(crate) fn difference(saved: &ModelBody, rebuilt: Option<&ModelBody>) -> Option<String> {
    let Some(rebuilt) = rebuilt else { return Some("it is no longer built".into()) };
    let (a, b) = (&saved.body, &rebuilt.body);
    if a.is_mesh() || b.is_mesh() {
        return mesh_difference(saved, rebuilt);
    }
    let counts = |x: &solidcraft_kernel::Body| (x.face_count(), x.edge_count(), x.vertex_count(), x.shell_count());
    let (ca, cb) = (counts(a), counts(b));
    if ca != cb {
        let mut parts = Vec::new();
        for (what, x, y) in [("faces", ca.0, cb.0), ("edges", ca.1, cb.1), ("vertices", ca.2, cb.2), ("shells", ca.3, cb.3)] {
            if x != y {
                parts.push(format!("{x} {what} saved, {y} rebuilt"));
            }
        }
        return Some(with_volume(parts.join(", "), saved, rebuilt));
    }
    if let Some(moved) = moved_vertex(a, b) {
        return Some(with_volume(moved, saved, rebuilt));
    }
    // An edge or a face held another way (a plane by another of its points, a circle from
    // another start) is the same; one that really changed shape between the same corners (a
    // straight edge become an arc, a face bulging another way) changes the volume or the area.
    if let Some(what) = moved_edge(a, b).or_else(|| changed_face(a, b))
        && !same_measure(a, b)
    {
        return Some(with_volume(what, saved, rebuilt));
    }
    None
}

/// The same volume and area, to a ten-millionth of their size (what integrating the same
/// faces again gives).
fn same_measure(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    let (Ok(x), Ok(y)) = (solidcraft_kernel::measure(a), solidcraft_kernel::measure(b)) else { return false };
    let close = |p: f64, q: f64| (p - q).abs() <= 1e-7 * p.abs().max(q.abs()).max(1.0);
    close(x.volume, y.volume) && close(x.area, y.area)
}

/// An edge of `a` with points (at a quarter, half and three quarters of it) on no edge of `b`
/// within tolerance, said in plain words: a straight edge that became an arc between the same
/// corners.
fn moved_edge(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> Option<String> {
    let tol = body_tolerance(a).max(body_tolerance(b));
    let theirs: Vec<_> = (0..b.edge_count()).map(|j| b.edge_exact(j)).collect();
    let on = |j: usize, p: [f64; 3]| {
        theirs
            .get(j)
            .and_then(Option::as_ref)
            .is_some_and(|e| matches!(solidcraft_kernel::curves::closest_point(e.parameters(), p, tol), Ok(Some(c)) if c.distance <= tol + BASE_TOL))
    };
    for i in 0..a.edge_count() {
        let Some(curve) = a.edge_curve(i) else { continue };
        let same_place = b.edge_curve(i);
        let [t0, t1] = curve.interval();
        for f in [0.25, 0.5, 0.75] {
            let Some(q) = curve.point(t0 + f * (t1 - t0)).filter(|p| p.is_finite()) else { continue };
            // The edge in the same place, held the same way, has the same point there.
            let there = same_place.as_ref().and_then(|c| {
                let [u0, u1] = c.interval();
                c.point(u0 + f * (u1 - u0))
            });
            if there.is_some_and(|r| r.dist(q) <= tol + BASE_TOL) {
                continue;
            }
            let p = [q.x, q.y, q.z];
            if on(i, p) {
                continue;
            }
            if theirs.len() > MAX_FACE_SCAN || !(0..theirs.len()).any(|j| on(j, p)) {
                return Some(format!("its edge through ({:.3}, {:.3}, {:.3}) moved or changed shape", p[0], p[1], p[2]));
            }
        }
    }
    None
}

/// The largest of `body`'s vertex tolerances, and never under [`BASE_TOL`].
fn body_tolerance(body: &solidcraft_kernel::Body) -> f64 {
    (0..body.vertex_count()).filter_map(|i| body.vertex_tolerance(i)).filter(|t| t.is_finite()).fold(BASE_TOL, f64::max)
}

/// `what` and, when the volumes differ, both of them.
fn with_volume(what: String, saved: &ModelBody, rebuilt: &ModelBody) -> String {
    let volume = |b: &ModelBody| solidcraft_kernel::measure(&b.body).ok().map(|m| m.volume);
    match (volume(saved), volume(rebuilt)) {
        (Some(x), Some(y)) if (x - y).abs() > 1e-6 * x.abs().max(y.abs()).max(1.0) => format!("{what}; volume {x:.3} mm³ saved, {y:.3} mm³ rebuilt"),
        _ => what,
    }
}

fn mesh_difference(saved: &ModelBody, rebuilt: &ModelBody) -> Option<String> {
    let (Ok(a), Ok(b)) = (solidcraft_kernel::measure(&saved.body), solidcraft_kernel::measure(&rebuilt.body)) else {
        return Some("it could not be measured".into());
    };
    let scale = a.bbox.min.dist(a.bbox.max).max(1.0);
    let tol = BASE_TOL.max(1e-9 * scale);
    let same = (a.faces, a.edges, a.vertices) == (b.faces, b.edges, b.vertices)
        && (a.volume - b.volume).abs() <= 1e-9 * a.volume.abs().max(b.volume.abs()).max(1.0)
        && a.bbox.min.dist(b.bbox.min) <= tol
        && a.bbox.max.dist(b.bbox.max) <= tol;
    (!same).then(|| format!("{} triangles saved, {} rebuilt; volume {:.3} mm³ saved, {:.3} mm³ rebuilt", a.faces, b.faces, a.volume, b.volume))
}

/// A vertex of either body with none of the other's within their tolerances, said in plain words.
fn moved_vertex(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> Option<String> {
    let points = |x: &solidcraft_kernel::Body| -> Option<Vec<([f64; 3], f64)>> {
        (0..x.vertex_count())
            .map(|i| {
                let p = x.vertex_point(i)?;
                let tol = x.vertex_tolerance(i).filter(|t| t.is_finite() && *t >= 0.0).unwrap_or(0.0);
                Some(([p.x, p.y, p.z], tol))
            })
            .collect()
    };
    let (Some(pa), Some(pb)) = (points(a), points(b)) else { return Some("its vertices could not be read".into()) };
    let unmatched = |from: &[([f64; 3], f64)], to: &[([f64; 3], f64)]| -> Option<[f64; 3]> {
        // Sorted along x, so each vertex looks only at those within reach of it along x.
        let mut sorted: Vec<&([f64; 3], f64)> = to.iter().collect();
        sorted.sort_by(|p, q| p.0[0].total_cmp(&q.0[0]));
        let reach = to.iter().map(|p| p.1).fold(BASE_TOL, f64::max);
        from.iter().find_map(|(p, tp)| {
            let start = sorted.partition_point(|q| q.0[0] < p[0] - reach - tp - BASE_TOL);
            let found = sorted.iter().skip(start).take_while(|q| q.0[0] <= p[0] + reach + tp + BASE_TOL).any(|(q, tq)| {
                let d = ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt();
                d <= BASE_TOL.max(*tp).max(*tq) + BASE_TOL
            });
            (!found).then_some(*p)
        })
    };
    let at = |p: [f64; 3]| format!("({:.3}, {:.3}, {:.3})", p[0], p[1], p[2]);
    if let Some(p) = unmatched(&pa, &pb) {
        return Some(format!("its corner at {} moved or is gone", at(p)));
    }
    unmatched(&pb, &pa).map(|p| format!("it has a new corner at {}", at(p)))
}

/// A face of `a` whose surface no face of `b` has, within tolerance, said in plain words.
fn changed_face(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> Option<String> {
    let n = a.face_count();
    let tol = body_tolerance(a);
    let theirs: Vec<_> = (0..b.face_count()).map(|j| b.face_exact(j)).collect();
    for i in 0..n {
        let Some(mine) = a.face_exact(i) else { continue };
        let same_place = theirs.get(i).and_then(Option::as_ref).is_some_and(|f| solidcraft_kernel::same_exact_surface(&mine, f, tol));
        if same_place {
            continue;
        }
        let anywhere = n <= MAX_FACE_SCAN && theirs.iter().flatten().any(|f| solidcraft_kernel::same_exact_surface(&mine, f, tol));
        if !anywhere {
            return Some(format!("its face {} has another shape", i + 1));
        }
    }
    None
}

/// The bodies a design's saved model has, each with how the rebuild in `rebuilt` differs from it:
/// those that differ only, in the saved model's order.
fn differing<'a>(saved: &'a ModelState, rebuilt: &ModelState) -> Vec<(&'a ModelBody, Option<String>, bool)> {
    saved
        .bodies
        .iter()
        .filter_map(|body| {
            let now = rebuilt.body(&body.name);
            difference(body, now).map(|why| (body, Some(why), now.is_some()))
        })
        .collect()
}

/// Keep the saved model `saved` of the design `s` just opened and rebuilt, where a body of the
/// rebuild differs from it (see the module notes). Returns what the open says about it: nothing
/// when every body matches.
pub(crate) fn keep_saved_model(s: &mut Session, saved: &SavedModel) -> Vec<String> {
    let Ok(saved_state) = saved.final_state() else { return Vec::new() };
    let rebuilt = s.model.state();
    let changes = differing(&saved_state, &rebuilt);
    if changes.is_empty() {
        return Vec::new();
    }
    let before = Snapshot::of(s, LABEL);
    let mut doc: Document = (*s.doc).clone();
    let mut kept: Vec<Kept> = Vec::new();
    let mut warnings = Vec::new();
    let not_kept = |name: &str, why: &str, how: &str| {
        format!(
            "{name} came out differently when this version of SolidCraft rebuilt the design ({why}), and its saved shape could not be kept ({how}): it is shown as rebuilt"
        )
    };
    for (body, why, still_built) in &changes {
        let why = why.clone().unwrap_or_default();
        match keep_body(s, &mut doc, body, *still_built) {
            Ok(k) => kept.push(Kept { why, ..k }),
            Err(e) => warnings.push(not_kept(&body.name, &why, &e.to_string())),
        }
    }
    if kept.is_empty() {
        return warnings;
    }
    s.set_doc(doc);
    s.refresh();
    // Each kept body must now be its saved shape. One that is not keeps its rebuild: its features
    // go again, and the rest are checked once more.
    loop {
        let now = s.model.state();
        let bad: Vec<usize> = kept
            .iter()
            .enumerate()
            .filter(|(_, k)| saved_state.body(&k.body).is_none_or(|body| difference(body, now.body(&k.body)).is_some()))
            .map(|(i, _)| i)
            .collect();
        if bad.is_empty() {
            break;
        }
        let mut doc: Document = (*s.doc).clone();
        for i in bad.iter().rev() {
            let k = kept.remove(*i);
            warnings.push(not_kept(&k.body, &k.why, "it did not come back the same"));
            doc.features.retain(|f| !k.features.contains(&f.id));
            if let Some(marker) = doc.marker.as_mut() {
                *marker = marker.saturating_sub(k.features.len());
            }
        }
        if kept.is_empty() {
            // Nothing is kept: the design is as it opened, nothing to undo.
            s.set_doc((*before.doc).clone());
            s.refresh();
            return warnings;
        }
        s.set_doc(doc);
        s.refresh();
    }
    s.undo.push(before);
    for k in kept {
        warnings.push(format!(
            "{} came out differently when this version of SolidCraft rebuilt the design ({}). The body as it was saved is kept, as the base feature {}; Undo shows the rebuilt one instead",
            k.body, k.why, k.base
        ));
    }
    warnings
}

/// A body kept as it was saved: its name, how its rebuild differed, the base feature's name and
/// the features added for it.
#[derive(Default)]
struct Kept {
    body: String,
    why: String,
    base: String,
    features: Vec<u64>,
}

/// Put the saved `body` in `doc` where the history marker is: a Remove feature for the rebuilt
/// one (when `still_built`) and a base feature with its B-rep, with what names its faces (an
/// appearance, a print face, a joint) moved to the base feature's faces. All or nothing: on an
/// error `doc` is as it was.
fn keep_body(s: &Session, doc: &mut Document, body: &ModelBody, still_built: bool) -> crate::Result<Kept> {
    let frozen = freeze(s, body)?;
    let (step, records) = match &frozen.payload {
        FrozenPayload::Records(r) => (std::sync::Arc::from(""), Some(r.clone())),
        FrozenPayload::Step(st) => (st.clone(), None),
    };
    let taken = |doc: &Document, n: &str| doc.features.iter().any(|f| f.name == n);
    let free = |doc: &Document, n: String| if taken(doc, &n) { solidcraft_doc::copy_name(&n, |c| taken(doc, c)) } else { n };
    let mut next = doc.clone();
    let mut added = Vec::new();
    if still_built {
        let name = free(&next, format!("Remove {}", body.name));
        added.push(next.add_feature(FeatureKind::Remove { bodies: vec![BodyName(body.name.clone())] }, Some(&name))?);
    }
    let base_name = free(&next, format!("{} Saved Model", body.name));
    let base = next.add_feature(
        FeatureKind::Import { file: body.name.clone(), step, components: Vec::new(), skip: Vec::new(), records, body_index: None },
        Some(&base_name),
    )?;
    added.push(base);
    // Added at the end: they go where the history marker is, in the order they were added.
    let mut at = next.marker.unwrap_or(next.features.len()).min(next.features.len());
    let placed: Vec<_> = added.iter().filter_map(|id| next.feature(*id).cloned()).collect();
    next.features.retain(|f| !added.contains(&f.id));
    for mut f in placed {
        f.component = frozen.component;
        if f.id == base {
            f.body_names = vec![body.name.clone()];
        }
        next.features.insert(at.min(next.features.len()), f);
        at += 1;
    }
    if let Some(marker) = next.marker.as_mut() {
        *marker = at;
    }
    // The saved body's face names, each to the base feature's face it became (a name two faces
    // share is left alone).
    let mut map: std::collections::BTreeMap<String, Option<String>> = std::collections::BTreeMap::new();
    for (k, old) in frozen.names.iter().enumerate() {
        if old.is_empty() {
            continue;
        }
        let new = frozen.faces.get(k).copied().flatten().map(|i| format!("F{base}:face:{i}"));
        map.entry(old.clone()).and_modify(|previous| *previous = None).or_insert(new);
    }
    let map: std::collections::BTreeMap<String, Option<String>> = map.into_iter().filter(|(_, new)| new.is_some()).collect();
    let none = std::collections::BTreeMap::new();
    let none_bodies = std::collections::BTreeMap::new();
    let rename = |text: &str| -> Option<String> {
        if map.is_empty() || !text.contains(':') || text.len() > 64 * 1024 {
            return None;
        }
        let baseline = solidcraft_doc::remap_topology(text, &none, &none_bodies);
        let mapped = solidcraft_doc::remap_topology_faces(text, &none, &none_bodies, &map).ok()?;
        (mapped != baseline).then_some(mapped)
    };
    for joint in &mut next.assembly.joints {
        moved(joint, &rename)?;
    }
    for face in next.appearances.faces.iter_mut().filter(|face| face.body == body.name) {
        if let Some(new) = face.name.as_deref().and_then(rename) {
            face.name = Some(new);
        }
    }
    for target in next.print_faces.values_mut().filter(|target| target.body == body.name) {
        if let Some(new) = rename(&target.name) {
            target.name = new;
            target.origin_feature = base;
            target.certificate = None;
        }
    }
    *doc = next;
    Ok(Kept { body: body.name.clone(), why: String::new(), base: base_name, features: added })
}
