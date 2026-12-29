//! A profile picked as edges of a body (#14313): a sketch on the flat face the edges bound, with
//! the edges projected into it as linked curves, so the profile follows them through rebuilds.
//! The same way a face picked as a profile becomes a sketch on it (`face::sketch_of_face`).

use cad_values::{Plane, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::{BodyName, ModelBody, PathEntry, Position};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Seg2;

use super::features::{curve_foot, edge_foot, edge_reach};
use crate::params::{bad, str_, vec3};
use crate::{Result, Session};

/// Most edges one profile takes: each is a curve of the sketch, and a sweep takes 1000 curves.
const MAX_EDGES: usize = 1000;

/// The edges picked as a profile, as points in the world, and the body they are on when `p`
/// names it. `None` when the profile is not edges.
pub(super) fn picked(p: &Value, cmd: &str) -> Result<Option<(Vec<Vec3>, Option<String>)>> {
    let Some(given) = p.get("profile_edges").filter(|v| !v.is_null()) else {
        if p.get("profile_body").is_some_and(|v| !v.is_null()) {
            return Err(bad(cmd, "`profile_body` needs `profile_edges`: points on its edges"));
        }
        return Ok(None);
    };
    if ["sketch", "curves", "profiles"].iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        return Err(bad(cmd, "the profile is either the curves of a sketch or a body's edges, not both"));
    }
    let points: Option<Vec<Vec3>> = given.as_array().map(Vec::as_slice).unwrap_or_default().iter().map(vec3).collect();
    match points {
        Some(points) if (1..=MAX_EDGES).contains(&points.len()) && points.iter().all(|q| q.is_finite()) => {
            Ok(Some((points, str_(p, "profile_body").map(str::to_string))))
        }
        _ => Err(bad(cmd, format!("`profile_edges` must list 1 to {MAX_EDGES} points [x, y, z] on a body's edges"))),
    }
}

/// The edge of `b` at `at`, within Fillet's reach.
fn edge_at(b: &ModelBody, at: Vec3) -> Option<usize> {
    let (edge, off) = (0..b.body.edge_count()).filter_map(|e| edge_foot(&b.body, e, at).map(|(d, _)| (e, d))).min_by(|x, y| x.1.total_cmp(&y.1))?;
    (off <= edge_reach(b.body.size())).then_some(edge)
}

/// The place of the path nearest `q` on its exact curves, and the way the path runs there, in the
/// world.
fn path_at(st: &solidcraft_doc::ModelState, path: &SweepPath, q: Vec3) -> Option<(Vec3, Vec3)> {
    let (own_sketch, entries, body, edges) = path;
    let nearest = |places: &mut dyn Iterator<Item = (Vec3, Vec3)>| places.min_by(|a, b| a.0.dist(q).total_cmp(&b.0.dist(q)));
    if let Some(b) = body.as_ref().and_then(|name| st.body(name)) {
        return nearest(&mut edges.iter().filter_map(|at| {
            let curve = b.body.edge_curve(edge_at(b, at.0)?)?;
            let (_, foot, t) = curve_foot(&curve, q)?;
            Some((foot, curve.tangent(t)?))
        }));
    }
    nearest(&mut entries.iter().flat_map(|entry| {
        let (sketch, id) = match entry {
            PathEntry::OfPathSketch(id) => (*own_sketch, id),
            PathEntry::OfSketch { sketch, curve } => (sketch.0, curve),
        };
        let Some(shown) = st.sketch(sketch) else { return Vec::new() };
        let Some(curve) = shown.sketch.curves.iter().position(|c| c.id == *id) else { return Vec::new() };
        let on_plane = shown.plane.to_local(q);
        let segs = shown.sketch.segs(curve);
        let place = |seg: &Seg2| {
            let t = seg.closest_param(on_plane);
            (shown.plane.to_world(seg.point_at(t)), shown.plane.dir_to_world(seg.derivative(t)))
        };
        segs.iter().map(place).collect()
    }))
}

/// The way the path runs where it meets the edge `edge` of `b`, picked at `at`: from the pick, the
/// nearest place on the path, the nearest on the edge to that, and again until they stay.
fn way_at_edge(st: &solidcraft_doc::ModelState, path: &SweepPath, b: &ModelBody, edge: usize, at: Vec3) -> Option<Vec3> {
    let (mut on_edge, mut way) = (at, None);
    for _ in 0..8 {
        let (place, runs) = path_at(st, path, on_edge)?;
        way = Some(runs);
        let (_, foot) = edge_foot(&b.body, edge, place)?;
        if foot.dist(on_edge) < 1e-9 {
            break;
        }
        on_edge = foot;
    }
    way
}

/// How squarely a path that runs `way` leaves `plane`: 1 along its normal, 0 along the plane.
fn squareness(plane: &Plane, way: Option<Vec3>) -> f64 {
    way.and_then(|way| solidcraft_kernel::direction_cosine(plane.normal().into(), way.into())).map_or(0.0, f64::abs)
}

/// The path a sweep follows, as `features::sweep_path` reads it.
pub(super) type SweepPath = (u64, Vec<PathEntry>, Option<BodyName>, Vec<Position>);

/// A sketch on the flat face the picked `edges` bound, holding them as linked curves: its id and
/// the curves' ids. A straight edge between two flat faces takes the one the path leaves more
/// squarely, as a profile can't run along its own plane.
pub(super) fn sketch_of_edges(s: &mut Session, edges: &[Vec3], body: Option<&str>, path: &SweepPath, cmd: &str) -> Result<(u64, Vec<String>)> {
    let first = edges.first().copied().ok_or_else(|| bad(cmd, "`profile_edges` is empty"))?;
    let shown = s.world_state()?;
    let body = match body {
        Some(name) => name.to_string(),
        None => super::sketch_project::edge_owner(&shown, first)
            .map_err(|_| bad(cmd, "the first point of `profile_edges` lies on edges of more than one body: name the one with `profile_body`"))?,
    };
    let on = shown.body(&body).ok_or_else(|| {
        let what = if body.is_empty() { "no body has an edge at the first point of `profile_edges`".into() } else { format!("no body `{body}`") };
        bad(cmd, what)
    })?;
    if on.body.is_mesh() {
        return Err(bad(cmd, format!("`{body}` is a mesh, which has no edges to sweep: convert it to a solid first")));
    }
    // The faces every picked edge bounds, among the flat ones.
    let mut common: Option<Vec<usize>> = None;
    // Each edge once, by its first pick: two picks on one would link it into the sketch twice.
    let mut picked: Vec<(usize, Vec3)> = Vec::with_capacity(edges.len());
    for at in edges {
        let edge = edge_at(on, *at).ok_or_else(|| bad(cmd, format!("no edge of `{body}` at [{}, {}, {}]", at.x, at.y, at.z)))?;
        if picked.iter().any(|(have, _)| *have == edge) {
            continue;
        }
        picked.push((edge, *at));
        let beside = on.body.topology().edge_faces(edge);
        common = Some(match common {
            None => beside,
            Some(faces) => faces.into_iter().filter(|f| beside.contains(f)).collect(),
        });
    }
    let way = picked.first().and_then(|(edge, at)| way_at_edge(&shown, path, on, *edge, *at));
    let flat = common.unwrap_or_default().into_iter().filter_map(|f| on.body.planar_face(f).map(|plane| (f, squareness(&plane, way))));
    // The first of equals: the order is the body's own.
    let (face, _) = flat.reduce(|best, next| if next.1 > best.1 { next } else { best }).ok_or_else(|| {
        bad(
            cmd,
            "the picked edges must all lie round one flat face: Surface Sweep takes a flat profile. For another edge, project it into a sketch and sweep the projected curve",
        )
    })?;
    let inside = on.body.point_inside_face(face).map_err(|e| bad(cmd, e.to_string()))?;
    drop(shown);
    let create = crate::find_command("sketch.create").ok_or_else(|| bad(cmd, "sketch.create"))?;
    let made = (create.run)(s, &json!({"plane": {"face": [inside.x, inside.y, inside.z], "body": body, "index": face}, "project_edges": false}))?;
    let sketch = made.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "could not start a sketch on the edges' face"))?;
    s.refresh();
    let mut curves: Vec<String> = Vec::with_capacity(picked.len());
    for (_, at) in picked {
        let link = json!({"sketch": sketch, "edge": {"edge": [at.x, at.y, at.z], "body": body}});
        let linked = super::sketch_project::project_operands(s, &link, cmd, &["edge"])?;
        let curve = linked.get("edge").and_then(Value::as_str).ok_or_else(|| bad(cmd, "an edge could not be projected"))?;
        if !curves.iter().any(|c| c == curve) {
            curves.push(curve.to_string());
        }
    }
    s.active_sketch = None;
    s.sketching_view = None;
    s.refresh();
    Ok((sketch, curves))
}
