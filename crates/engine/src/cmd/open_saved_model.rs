//! Opening a design whose saved model another build computed (another version, or the same
//! version on another operating system): the open evaluates the design again, and here the
//! rebuild is compared with the model the file kept, body by body. A body that came out
//! differently is kept as it was saved, the model the user saw when saving: a Remove feature takes
//! the rebuilt body away and a base feature brings the saved B-rep back, as Remove History does,
//! in one undo step, so Undo shows the rebuilt body. The open says which body differed and how.
//! A design whose rebuild matches is left exactly as it opened.
//!
//! The comparison is on the exact geometry, within the bodies' own tolerances: topology counts,
//! every vertex's place, the volume and the area (cheap early signs of a change), then every
//! edge and face. One held the same way in the same place is the same; any other is sampled
//! (points along the edge, points inside the face) and each point must lie on the other body's
//! edges or faces by the kernel's exact closest-point solve, both ways round, so a face or edge
//! held another way (a plane by another of its points) still matches while a moved hole, a
//! mirrored feature or a body turned in place does not. Rounding that differs between builds and
//! operating systems stays far inside it.

use solidcraft_doc::{BodyName, Document, FeatureKind, ModelBody, ModelState, SavedModel};
use solidcraft_geom::Vec3Geom as _;

use super::remove_history::{FrozenPayload, freeze, moved};
use crate::{Session, Snapshot};

/// The undo step's label: Undo gives the rebuilt bodies back.
const LABEL: &str = "Keep Saved Model";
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
    // A changed volume or area says so at once.
    if !same_measure(a, b) {
        return Some(with_volume("its volume or area changed".into(), saved, rebuilt));
    }
    // Then every edge and face: one held the same way in the same place is the same; any other
    // must lie on the other body's edges or faces, both ways round, within tolerance.
    let tol = body_tolerance(a).max(body_tolerance(b));
    if let Some(what) = moved_edge(a, b, tol).or_else(|| changed_face(a, b, tol)) {
        return Some(with_volume(what, saved, rebuilt));
    }
    None
}

/// The same volume and area, to a ten-millionth of their size (what integrating the same
/// faces again gives). A body that cannot be measured cannot tell: the same.
fn same_measure(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> bool {
    let (Ok(x), Ok(y)) = (solidcraft_kernel::measure(a), solidcraft_kernel::measure(b)) else { return true };
    let close = |p: f64, q: f64| (p - q).abs() <= 1e-7 * p.abs().max(q.abs()).max(1.0);
    close(x.volume, y.volume) && close(x.area, y.area)
}

/// Points of edge `edge` of `body`, exactly: at a quarter, half and three quarters of it.
fn edge_points(body: &solidcraft_kernel::Body, edge: usize) -> Vec<[f64; 3]> {
    let Some(curve) = body.edge_curve(edge) else { return Vec::new() };
    let [t0, t1] = curve.interval();
    [0.25, 0.5, 0.75].into_iter().filter_map(|f| curve.point(t0 + f * (t1 - t0))).filter(|p| p.is_finite()).map(|p| [p.x, p.y, p.z]).collect()
}

/// Whether `p` lies within `tol` of `body`'s `faces` (as trimmed) or `edges` (over their
/// intervals), by the kernel's exact closest-point solve. A solve that finds nothing or fails
/// cannot tell, and is taken as lying on it: only a measured distance says a shape changed.
fn lies_on(body: &solidcraft_kernel::Body, faces: &[usize], edges: &[usize], p: [f64; 3], tol: f64) -> bool {
    match body.closest_to_point(faces, edges, p) {
        Ok(Some(c)) => !(c.distance > tol + BASE_TOL),
        _ => true,
    }
}

/// An edge of either body held otherwise than the other's in its place, with a point off all the
/// other's edges, said in plain words: a straight edge that became an arc between the same
/// corners, a hole edge moved along its face.
fn moved_edge(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, tol: f64) -> Option<String> {
    let same_place = |i: usize| {
        let (pa, pb) = (edge_points(a, i), edge_points(b, i));
        !pa.is_empty() && pa.len() == pb.len() && pa.iter().zip(&pb).all(|(p, q)| dist(*p, *q) <= tol + BASE_TOL)
    };
    let (all_a, all_b): (Vec<usize>, Vec<usize>) = ((0..a.edge_count()).collect(), (0..b.edge_count()).collect());
    for i in 0..a.edge_count() {
        if same_place(i) {
            continue;
        }
        for (from, to, edges) in [(a, b, &all_b), (b, a, &all_a)] {
            if let Some(p) = edge_points(from, i).into_iter().find(|p| !lies_on(to, &[], edges, *p, tol)) {
                return Some(format!("its edge through ({:.3}, {:.3}, {:.3}) moved or changed shape", p[0], p[1], p[2]));
            }
        }
    }
    None
}

/// Points inside face `face` of `body`, exactly: points between the middles of its edges, put on
/// its surface and kept when they lie on the face itself; the middles of its edges when none does.
fn face_points(body: &solidcraft_kernel::Body, face: usize, edges_of: &[Vec<usize>], tol: f64) -> Vec<[f64; 3]> {
    let middles: Vec<[f64; 3]> = edges_of.get(face).into_iter().flatten().filter_map(|e| edge_points(body, *e).get(1).copied()).collect();
    if middles.is_empty() {
        return Vec::new();
    }
    let n = middles.len();
    let mean = |ps: &[[f64; 3]]| {
        let k = ps.len().max(1) as f64;
        let s = ps.iter().fold([0.0; 3], |s, p| [s[0] + p[0], s[1] + p[1], s[2] + p[2]]);
        [s[0] / k, s[1] / k, s[2] / k]
    };
    let mut guesses = vec![mean(&middles)];
    for k in 0..n.min(3) {
        if let (Some(p), Some(q)) = (middles.get(k), middles.get((k + n / 2) % n)) {
            guesses.push(mean(&[*p, *q]));
        }
    }
    let query = solidcraft_kernel::query::Query::of(body);
    let inside: Vec<[f64; 3]> = solidcraft_kernel::query::FaceSurface::of(query.record(), face)
        .ok()
        .map(|surface| {
            let [[u0, u1], [v0, v1]] = surface.domain();
            let centre = [0.5 * (u0 + u1), 0.5 * (v0 + v1)];
            guesses
                .iter()
                .filter_map(|g| surface.closest_point(*g, centre).ok())
                .filter_map(|on| {
                    body.point_lies_on_face(face, solidcraft_kernel::api::record::Vec3::new(on.point[0], on.point[1], on.point[2]), tol)
                        .ok()
                        .flatten()
                })
                .map(|p| [p.x, p.y, p.z])
                .collect()
        })
        .unwrap_or_default();
    if inside.is_empty() { middles } else { inside }
}

/// For each face of `body`, its edges.
fn face_edges(body: &solidcraft_kernel::Body) -> Vec<Vec<usize>> {
    let query = solidcraft_kernel::query::Query::of(body);
    let mut out = vec![Vec::new(); body.face_count()];
    for e in 0..body.edge_count() {
        for f in query.edge_faces(e) {
            if let Some(list) = out.get_mut(f)
                && !list.contains(&e)
            {
                list.push(e);
            }
        }
    }
    out
}

fn dist(p: [f64; 3], q: [f64; 3]) -> f64 {
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2)).sqrt()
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

/// A face of either body held otherwise than the other's in its place, with a point inside it
/// off all the other's faces, said in plain words: a face moved or bulging another way.
fn changed_face(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body, tol: f64) -> Option<String> {
    let surface_tol = body_tolerance(a);
    let mut edges: Option<(Vec<Vec<usize>>, Vec<Vec<usize>>)> = None;
    let (all_a, all_b): (Vec<usize>, Vec<usize>) = ((0..a.face_count()).collect(), (0..b.face_count()).collect());
    for i in 0..a.face_count() {
        let same_place = a.face_exact(i).zip(b.face_exact(i)).is_some_and(|(x, y)| solidcraft_kernel::same_exact_surface(&x, &y, surface_tol));
        if same_place {
            continue;
        }
        let (edges_a, edges_b) = edges.get_or_insert_with(|| (face_edges(a), face_edges(b)));
        for (from, from_edges, to, faces) in [(a, &*edges_a, b, &all_b), (b, &*edges_b, a, &all_a)] {
            if let Some(p) = face_points(from, i, from_edges, tol).into_iter().find(|p| !lies_on(to, faces, &[], *p, tol)) {
                return Some(format!("its face through ({:.3}, {:.3}, {:.3}) moved or changed shape", p[0], p[1], p[2]));
            }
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
