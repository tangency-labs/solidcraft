//! Opening a design whose saved model another build computed (another version, or the same
//! version on another operating system): the open evaluates the design again, and here the
//! rebuild is compared with the model the file kept, body by body. A body that came out
//! differently is kept as it was saved, the model the user saw when saving: a Remove feature takes
//! the rebuilt body away and a base feature brings the saved B-rep back, as Remove History does,
//! in one undo step, so Undo shows the rebuilt body. The open says which body differed and how.
//! A design whose rebuild matches is left exactly as it opened.
//!
//! The comparison is on the exact geometry, within each vertex's own tolerance: topology counts,
//! every vertex's place and every face's surface. Rounding that differs between builds and
//! operating systems stays far inside it.

use solidcraft_doc::{BodyName, Document, FeatureKind, ModelBody, ModelState, SavedModel};
use solidcraft_geom::Vec3Geom as _;

use super::remove_history::{FrozenPayload, freeze};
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
    if let Some(face) = changed_face(a, b) {
        return Some(with_volume(face, saved, rebuilt));
    }
    None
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
    let tol = (0..a.vertex_count()).filter_map(|i| a.vertex_tolerance(i)).filter(|t| t.is_finite()).fold(BASE_TOL, f64::max);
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
    let taken = |doc: &Document, n: &str| doc.features.iter().any(|f| f.name == n);
    let free = |doc: &Document, n: String| if taken(doc, &n) { solidcraft_doc::copy_name(&n, |c| taken(doc, c)) } else { n };
    let mut at = doc.marker.unwrap_or(doc.features.len()).min(doc.features.len());
    let mut kept: Vec<(String, String, String)> = Vec::new();
    let mut warnings = Vec::new();
    for (body, why, still_built) in &changes {
        let why = why.clone().unwrap_or_default();
        let frozen = match freeze(s, body) {
            Ok(frozen) => frozen,
            Err(e) => {
                warnings.push(format!(
                    "{} came out differently when this version of SolidCraft rebuilt the design ({why}), and its saved shape could not be kept: {e}",
                    body.name
                ));
                continue;
            }
        };
        let (step, records) = match &frozen.payload {
            FrozenPayload::Records(r) => (std::sync::Arc::from(""), Some(r.clone())),
            FrozenPayload::Step(st) => (st.clone(), None),
        };
        let component = frozen.component;
        let mut added = Vec::new();
        if *still_built {
            let name = free(&doc, format!("Remove {}", body.name));
            if let Ok(id) = doc.add_feature(FeatureKind::Remove { bodies: vec![BodyName(body.name.clone())] }, Some(&name)) {
                added.push(id);
            }
        }
        let base_name = free(&doc, format!("{} Saved Model", body.name));
        let Ok(base) = doc.add_feature(
            FeatureKind::Import { file: body.name.clone(), step, components: Vec::new(), skip: Vec::new(), records, body_index: None },
            Some(&base_name),
        ) else {
            continue;
        };
        added.push(base);
        // Added at the end: they go where the history marker is, in the order they were added.
        let moved: Vec<_> = added.iter().filter_map(|id| doc.feature(*id).cloned()).collect();
        doc.features.retain(|f| !added.contains(&f.id));
        for mut f in moved {
            f.component = component;
            if f.id == base {
                f.body_names = vec![body.name.clone()];
            }
            doc.features.insert(at.min(doc.features.len()), f);
            at += 1;
        }
        if let Some(marker) = doc.marker.as_mut() {
            *marker = at;
        }
        kept.push((body.name.clone(), why, base_name));
    }
    if kept.is_empty() {
        return warnings;
    }
    s.set_doc(doc);
    s.refresh();
    // Each kept body must now be its saved shape; what is not is said, and when none is the
    // rebuild stays as it was.
    let now = s.model.state();
    let (good, bad): (Vec<_>, Vec<_>) =
        kept.into_iter().partition(|(name, _, _)| saved_state.body(name).is_some_and(|body| difference(body, now.body(name)).is_none()));
    for (name, why, _) in &bad {
        warnings.push(format!(
            "{name} came out differently when this version of SolidCraft rebuilt the design ({why}), and its saved shape could not be brought back"
        ));
    }
    if good.is_empty() {
        let doc = before.doc.clone();
        s.set_doc((*doc).clone());
        s.refresh();
        return warnings;
    }
    s.undo.push(before);
    for (name, why, feature) in good {
        warnings.push(format!(
            "{name} came out differently when this version of SolidCraft rebuilt the design ({why}). The body as it was saved is kept, as the base feature {feature}; Undo shows the rebuilt one instead"
        ));
    }
    warnings
}
