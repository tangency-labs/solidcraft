//! `view.pick` with `rays` in any session, headless too (#16240): where each world ray first
//! meets the design's shown bodies, decided on their exact faces, edges and vertices
//! (`Body::fire_ray`), never on a display mesh. The running app answers `view.pick` itself
//! (its pixels need its camera and pick index) and never reaches this command.
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use cad_values::Vec3;
use serde_json::{Value, json};

use super::CommandSpec;
use crate::params::{bad, string_list};
use crate::schema::view_pick::{ViewPickParams, ViewPickResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const PICK_CONTRACT: TypedContract<ViewPickParams> = TypedContract::new();

/// At most this many rays a call, as the app allows pixels and rays together.
const MAX_RAYS: usize = 1024;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("view.pick", "Pick by Ray", crate::checked!("view.pick", pick))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&PICK_CONTRACT)
    .output(output_schema_for::<ViewPickResult>)
    .params(
        "rays: [{origin: [x,y,z], dir: [x,y,z]}] (at most 1024); all?: bool (every body and point cloud each ray meets, nearest first); \
         bodies?: [names] (only these of the shown bodies; default every shown body; a name that is no body is refused; [] meets no body; the running app takes it too); \
         clouds?: bool (pick visible point-cloud points too; default: only when cloud_radius or point_px is given), \
         cloud_radius?: mm (default 1.0, 0 disables point-cloud picks on rays), \
         sketch?: id (each point-cloud hit also gets sketch_point [x, y], where it projects straight onto that sketch's plane, and off_plane mm) → frame: \"rays\", \
         hits: one per ray, null where it meets nothing, else for a body {pixel (the ray, echoed as the app echoes it), body, face, point, normal, depth} with edge or vertex (record index) where \
         the ray passes through one and occurrence, occurrence_name, component for a placed part's body, or for a section's cut face {pixel, body, face: null, section_cap: true, section_plane: the plane's id, point, normal: the plane's, depth} (under a Section Analysis a ray passes over what the section cuts away, as the viewport draws it), or for a point cloud {pixel, body: null, face: null, cloud, cloud_name, point_index, point, depth, distance_mm}; warnings?: [string] (bodies skipped when ray casting fails on them; without all, a body behind a ray's nearest hit is not tried, so its failure does not warn); decided on exact geometry, the same \
         answer headless as with the app. pixels, frame, width, height, edges, edge_px, point_px, include_ghosted: answered only by the running app",
    )];

fn pick(s: &mut Session, p: &Value) -> Result<Value> {
    const ID: &str = "view.pick";
    if p.get("pixels").is_some() {
        return Err(bad(ID, "`pixels` need the running SolidCraft app (its camera and window); give world `rays` [{origin, dir}] here"));
    }
    let rays = p.get("rays").and_then(Value::as_array).ok_or_else(|| bad(ID, "give `rays`: [{origin: [x, y, z], dir: [x, y, z]}]"))?;
    if rays.is_empty() || rays.len() > MAX_RAYS {
        return Err(bad(ID, format!("give 1 to {MAX_RAYS} rays")));
    }
    let all = p.get("all").and_then(Value::as_bool).unwrap_or(false);
    let clouds_on = crate::point_cloud_pick::clouds_requested(p).map_err(|e| bad(ID, e))?;
    let cloud_radius = match p.get("cloud_radius") {
        None | Some(Value::Null) => crate::point_cloud_pick::DEFAULT_CLOUD_RADIUS_MM,
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && (0.0..=crate::point_cloud_pick::MAX_CLOUD_RADIUS_MM).contains(x))
            .ok_or_else(|| bad(ID, format!("`cloud_radius` must be a number from 0 to {}", crate::point_cloud_pick::MAX_CLOUD_RADIUS_MM)))?,
    };
    let mut inputs = Vec::with_capacity(rays.len());
    for r in rays {
        let triple = |key: &str| -> Result<Vec3> {
            let v = r.get(key).and_then(Value::as_array).ok_or_else(|| bad(ID, format!("a ray needs `{key}` [x, y, z]")))?;
            let xyz: Vec<f64> = v.iter().filter_map(Value::as_f64).filter(|x| x.is_finite()).collect();
            match xyz.as_slice() {
                [x, y, z] if v.len() == 3 => Ok(Vec3::new(*x, *y, *z)),
                _ => Err(bad(ID, format!("`{key}` must be [x, y, z] finite numbers"))),
            }
        };
        let (o, d) = (triple("origin")?, triple("dir")?);
        if d.x == 0.0 && d.y == 0.0 && d.z == 0.0 {
            return Err(bad(ID, "a ray needs a non-zero `dir`"));
        }
        inputs.push((r, o, d));
    }

    let st = s.world_state()?;
    let sketch_plane = crate::point_cloud_pick::requested_sketch_plane(&st, p).map_err(|e| bad(ID, e))?;
    // `bodies`: only these of the shown bodies, as `inspect.clearance` names them (a name or a
    // list of names; one that is no body is refused). Absent or `null`: every shown body; an
    // empty list names none, so the rays meet no body.
    let only: Option<BTreeSet<String>> = if p.get("bodies").is_none_or(Value::is_null) {
        None
    } else {
        let names = string_list(ID, p, "bodies")?;
        if let Some(n) = names.iter().find(|n| st.body(n).is_none()) {
            return Err(bad(ID, super::no_body(n, st.bodies.iter().map(|b| b.name.as_str()))));
        }
        Some(names.into_iter().collect())
    };
    let occ = occurrence_map(s);
    let comps = component_names(s);
    let names: BTreeMap<u64, &str> = s.doc.components.iter().map(|c| (c.id, c.name.as_str())).collect();
    let shown: Vec<_> = st
        .bodies
        .iter()
        .filter(|b| only.as_ref().is_none_or(|o| o.contains(&b.name)))
        .filter(|b| s.body_visible(&b.name) && s.display_opacity(&b.name) > 0.0)
        .collect();
    let clouds: Vec<_> = if clouds_on && cloud_radius > 0.0 { crate::view::shown_point_clouds(s).collect() } else { Vec::new() };
    let cloud_indexes: Vec<Option<solidcraft_geom::PointCloudIndex>> =
        clouds.iter().map(|c| (inputs.len() > 1 && c.len() > 512).then(|| solidcraft_geom::PointCloudIndex::new(c.points.values()))).collect();
    // Every ray against every shown body at once, in the kernel (#24499): bodies a ray cannot meet
    // left out by their exact boxes, a body's rays fired together, bodies side by side. When only
    // the nearest body counts (no `all`, and no section deciding what each body shows), the
    // bodies behind a ray's nearest hit are not fired at: the nearest hit, and the first body at
    // its depth, stay those of every body. A disabled placement's faces neither hide nor are
    // picked while an enabled face lies along the ray, as the app's picker takes them, so with
    // one shown every body is fired at.
    let off = s.disabled_bodies();
    let cuts = s.section_cuts();
    // Only the cut faces show: nothing else of a body answers or covers.
    let faces_only = s.section_show == crate::SectionShow::Face && !cuts.is_empty();
    let nearest = !all && cuts.is_empty() && !shown.iter().any(|b| off.contains(&b.name));
    let bodies: Vec<&solidcraft_kernel::Body> = shown.iter().map(|b| &b.body).collect();
    let fired = solidcraft_kernel::fire_rays_at(&bodies, &inputs.iter().map(|&(_, o, d)| (o, d)).collect::<Vec<_>>(), nearest);
    let mut warned: BTreeSet<&str> = BTreeSet::new();
    let mut warnings: Vec<String> = Vec::new();
    let mut hits = Vec::with_capacity(inputs.len());
    for ((raw, o, d), answers) in inputs.into_iter().zip(fired) {
        let mut found: Vec<Value> = Vec::new();
        let mut depths: Vec<f64> = Vec::new();
        // What hides a cloud point: the nearest thing a body shows. A crossing the section cuts
        // away shows nothing, so it hides nothing. A disabled placement's body hides one only
        // where no enabled body is met.
        let mut cover: Option<f64> = None;
        let mut cover_disabled: Option<f64> = None;
        // The bodies the ray meets (or that failed), in the shown bodies' order.
        for answer in answers {
            let Some(b) = shown.get(answer.body) else { continue };
            let h = match answer.hit {
                Ok(h) => h,
                Err(e) => {
                    if warned.insert(b.name.as_str()) {
                        warnings.push(format!("body {}: {e}", b.name));
                    }
                    continue;
                }
            };
            let first = Shown::Face { face: h.face, edge: h.edge, vertex: h.vertex, point: h.point, normal: h.normal, depth: h.depth };
            // Under a Section Analysis the ray shows what the section keeps, as the viewport draws
            // it: a face it cuts away is passed over, and where the cut crosses the body its cut
            // face answers, as the app's pick answers it.
            let shown_hit = if cuts.is_empty() {
                first
            } else {
                match kept_material_from(&b.body, b.is_closed(), o, d, first, &cuts) {
                    Ok(Some(Shown::Face { .. })) if faces_only => continue,
                    Ok(Some(k)) => k,
                    Ok(None) => continue,
                    Err(e) => {
                        if warned.insert(b.name.as_str()) {
                            warnings.push(format!("body {}: {e}", b.name));
                        }
                        continue;
                    }
                }
            };
            let depth = shown_hit.depth();
            let j = match shown_hit {
                Shown::Cap { point: p, depth, plane } => {
                    json!({
                        "pixel": raw,
                        "body": b.name,
                        "face": null,
                        "section_cap": true,
                        "section_plane": plane.id,
                        "point": [p.x, p.y, p.z],
                        "normal": [plane.normal.x, plane.normal.y, plane.normal.z],
                        "depth": depth,
                    })
                }
                Shown::Face { face, edge, vertex, point, normal, depth } => {
                    let mut j = json!({
                        "pixel": raw,
                        "body": b.name,
                        "face": face,
                        "point": [point.x, point.y, point.z],
                        "normal": [normal.x, normal.y, normal.z],
                        "depth": depth,
                    });
                    if let Some(e) = edge {
                        j["edge"] = json!({"index": e});
                    }
                    if let Some(v) = vertex {
                        j["vertex"] = json!({"index": v});
                    }
                    // A placed body's component is the one its placement places (every
                    // placement's world name differs); a body that is not placed is named by the
                    // component that owns it.
                    let mut component = comps.get(&b.name).map(String::as_str);
                    if let Some((path, name, id)) = occ.get(&b.name) {
                        j["occurrence"] = json!(path);
                        j["occurrence_name"] = json!(name);
                        component = names.get(id).copied().or(component);
                    }
                    if let Some(name) = component {
                        j["component"] = json!(name);
                    }
                    j
                }
            };
            let c = if off.contains(&b.name) { &mut cover_disabled } else { &mut cover };
            *c = Some(c.map_or(depth, |c: f64| c.min(depth)));
            let at = depths.partition_point(|x| *x <= depth);
            depths.insert(at, depth);
            found.insert(at, j);
        }
        let cover = cover.or(cover_disabled);
        let max_depth = if all { None } else { cover };
        // The nearest cloud point no kept body stands in front of.
        let mut front_cloud: Option<(f64, Value)> = None;
        for (c, index) in clouds.iter().zip(&cloud_indexes) {
            let Some(h) = crate::point_cloud_pick::pick_cloud_ray(c, index.as_ref(), o, d, cloud_radius, 0.0, max_depth, &cuts) else {
                continue;
            };
            let mut j = json!({
                "pixel": raw,
                "body": null,
                "face": null,
                "cloud": h.cloud,
                "cloud_name": h.cloud_name,
                "point_index": h.index,
                "point": [h.point.x, h.point.y, h.point.z],
                "depth": h.depth,
                "distance_mm": h.ray_dist,
            });
            crate::point_cloud_pick::add_sketch_projection(&mut j, h.point, sketch_plane.as_ref());
            if !all {
                // A body at the same depth keeps the pick, as before clouds could be picked.
                if cover.is_none_or(|c| h.depth < c) && front_cloud.as_ref().is_none_or(|(t, _)| h.depth < *t) {
                    front_cloud = Some((h.depth, j));
                }
                continue;
            }
            let at = depths.partition_point(|x| *x <= h.depth);
            depths.insert(at, h.depth);
            found.insert(at, j);
        }
        hits.push(match (all, front_cloud) {
            (true, _) => Value::Array(found),
            // In front of every kept body: a body the section cuts away there shows nothing.
            (false, Some((_, cloud))) => cloud,
            // The nearest enabled body; a disabled placement's only where no enabled body is met.
            (false, None) => {
                let enabled = found.iter().position(|j| j["body"].as_str().is_none_or(|b| !off.contains(b))).unwrap_or(0);
                found.into_iter().nth(enabled).unwrap_or(Value::Null)
            }
        });
    }
    let mut out = json!({"frame": "rays", "hits": hits});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// How far past a crossing the next ray starts, so it does not meet the same face again.
const CROSSING_STEP: f64 = 1e-6;

/// What a ray shows of one body under a Section Analysis.
#[derive(Clone, Copy)]
enum Shown {
    /// A face the section keeps: the ray's crossing of it.
    Face { face: usize, edge: Option<usize>, vertex: Option<usize>, point: Vec3, normal: Vec3, depth: f64 },
    /// The cut face of `plane`, where the ray comes into what the section keeps inside the body.
    Cap { point: Vec3, depth: f64, plane: crate::SectionPlane },
}

impl Shown {
    fn depth(&self) -> f64 {
        match *self {
            Shown::Face { depth, .. } | Shown::Cap { depth, .. } => depth,
        }
    }
}

/// What the body first shows along the ray `(o, d)` under a Section Analysis (its cuts,
/// `section`): the first surface crossing the section keeps, or a section plane crossed inside
/// the material (its cut face, only a closed body has one), whichever is nearer. `None` where the
/// section removes every bit of the body the ray passes through. `first` is the ray's first
/// crossing of the body, its depth a distance.
fn kept_material_from(
    body: &solidcraft_kernel::Body,
    closed: bool,
    o: Vec3,
    d: Vec3,
    first: Shown,
    section: &[crate::SectionPlane],
) -> std::result::Result<Option<Shown>, String> {
    use solidcraft_geom::prelude::*;
    let Some(d) = d.normalized() else { return Ok(Some(first)) };
    // Clip the forward ray `t >= 0` against every section half-space `n · (p - origin) <= 0` to
    // obtain the retained interval `[t_lo, t_hi]`, and the plane it comes in through. Jumping
    // straight to `t_lo` avoids stepping through arbitrarily many cut-away crossings on
    // comb-shaped bodies.
    let mut t_lo = 0.0f64;
    let mut t_hi = f64::INFINITY;
    let mut through = None;
    for plane in section {
        let along = plane.normal.dot(d);
        let rhs = plane.normal.dot(plane.origin - o);
        if along.abs() < 1e-12 {
            if rhs < -1e-6 {
                return Ok(None);
            }
        } else if along > 0.0 {
            t_hi = t_hi.min(rhs / along);
        } else if rhs / along > t_lo {
            (t_lo, through) = (rhs / along, Some(*plane));
        }
    }
    if !t_lo.is_finite() || t_lo > t_hi + 1e-6 {
        return Ok(None);
    }

    let keeps = |p: Vec3| crate::point_cloud_pick::section_keeps(section, p);
    // If the ray enters the kept interval through a section plane (`t_lo > 0`) inside the body,
    // that cut face is the nearest kept material — including when the ray starts inside the
    // removed half of the body (`t_lo < first`). Two opposed planes at one place keep nothing
    // between them, so there is no cut face there (`t_lo < t_hi`), as the app has it.
    if let Some(plane) = through.filter(|_| closed && t_lo > 0.0 && t_lo < t_hi) {
        let p = o + d * t_lo;
        let aabb = body.outline_bounds();
        let pad = 1e-3;
        let in_box = !aabb.is_empty()
            && p.x >= aabb.min.x - pad
            && p.x <= aabb.max.x + pad
            && p.y >= aabb.min.y - pad
            && p.y <= aabb.max.y + pad
            && p.z >= aabb.min.z - pad
            && p.z <= aabb.max.z + pad;
        if in_box && keeps(p) && matches!(body.classify_point(p), Ok(solidcraft_kernel::PointClass::Inside)) {
            return Ok(Some(Shown::Cap { point: p, depth: t_lo, plane }));
        }
    }

    // Otherwise find the first kept surface crossing in `[t_lo, t_hi]`.
    let first_t = first.depth();
    if keeps(o + d * first_t) {
        return Ok(Some(first));
    }
    if first_t > t_hi + 1e-6 {
        return Ok(None);
    }
    let mut start = (t_lo - 1e-7).max(first_t + CROSSING_STEP);
    for _ in 0..2 {
        let Some(h) = body.fire_ray(o + d * start, d).map_err(|e| e.to_string())? else {
            return Ok(None);
        };
        let hit_t = start + h.depth;
        if keeps(o + d * hit_t) {
            return Ok(Some(Shown::Face { face: h.face, edge: h.edge, vertex: h.vertex, point: h.point, normal: h.normal, depth: hit_t }));
        }
        if hit_t > t_hi + 1e-6 {
            return Ok(None);
        }
        start = hit_t.max(t_lo) + CROSSING_STEP;
    }
    Ok(None)
}

/// Body world name → its outermost placement (path, name) and the component it places,
/// shallower placements first, bounded as the app's pick bounds it.
fn occurrence_map(s: &Session) -> BTreeMap<String, (Vec<u64>, String, u64)> {
    let mut out = BTreeMap::new();
    let mut queue: VecDeque<Vec<u64>> = VecDeque::from([vec![]]);
    let mut budget = 10_000usize;
    while let Some(path) = queue.pop_front() {
        let Ok(children) = s.occurrence_children(&path) else { continue };
        for placement in children {
            if budget == 0 {
                return out;
            }
            budget -= 1;
            for b in &placement.bodies {
                out.entry(b.world.clone()).or_insert_with(|| (placement.path.clone(), placement.name.clone(), placement.component));
            }
            queue.push_back(placement.path.clone());
        }
    }
    out
}

/// Body name → the name of the component that owns it (the root component names nothing).
fn component_names(s: &Session) -> BTreeMap<String, String> {
    let names: BTreeMap<u64, &str> = s.doc.components.iter().map(|c| (c.id, c.name.as_str())).collect();
    s.doc.body_components.iter().filter_map(|(body, id)| names.get(id).map(|n| (body.clone(), (*n).to_string()))).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::{Value, json};
    use solidcraft_doc::ids::ObjectId;

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn xyz(v: &Value) -> [f64; 3] {
        let f = |i: usize| v.get(i).and_then(Value::as_f64).unwrap_or(f64::NAN);
        [f(0), f(1), f(2)]
    }

    /// The bar of #16240: radius 20 along X. A ray straight down at x = 0, y = 10 meets it at
    /// z = √(20² − 10²) on the exact cylinder, its normal (0, 10, √300)/20; the depth is from
    /// z = 50. A ray beside the bar meets nothing, and `all` lists every body a ray crosses,
    /// nearest first.
    #[test]
    fn a_ray_meets_the_exact_surface_headless() {
        let mut s = Session::default();
        let bar = json!({"radius": 20, "height": 60, "base": [-30, 0, 0], "axis": "X", "name": "Bar", "body_name": "Bar"});
        run(&mut s, "solid.cylinder", bar);
        let r = run(&mut s, "view.pick", json!({"rays": [{"origin": [0, 10, 50], "dir": [0, 0, -1]}, {"origin": [0, 30, 50], "dir": [0, 0, -1]}]}));
        assert_eq!(r["frame"], "rays");
        let hit = &r["hits"][0];
        let z = 300f64.sqrt();
        let [px, py, pz] = xyz(&hit["point"]);
        assert!(px.abs() < 1e-9 && (py - 10.0).abs() < 1e-9 && (pz - z).abs() < 1e-9, "{hit}");
        let [nx, ny, nz] = xyz(&hit["normal"]);
        assert!(nx.abs() < 1e-9 && (ny - 0.5).abs() < 1e-9 && (nz - z / 20.0).abs() < 1e-9, "{hit}");
        assert!((hit["depth"].as_f64().unwrap_or(f64::NAN) - (50.0 - z)).abs() < 1e-9, "{hit}");
        assert_eq!(hit["body"], "Bar");
        assert!(hit["face"].is_u64(), "{hit}");
        assert_eq!(r["hits"][1], Value::Null);

        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, 5, -60], "name": "Below"}));
        let r = run(&mut s, "view.pick", json!({"rays": [{"origin": [0, 10, 50], "dir": [0, 0, -2]}], "all": true}));
        let list = r["hits"][0].as_array().cloned().unwrap_or_default();
        let depths: Vec<f64> = list.iter().filter_map(|h| h["depth"].as_f64()).collect();
        assert_eq!(list.len(), 2, "{r}");
        assert!((depths[0] - (50.0 - z)).abs() < 1e-9 && (depths[1] - 100.0).abs() < 1e-9, "{r}");
    }

    /// Every placement of a part names the part's component, also the copies whose bodies carry
    /// their placement in their world name.
    #[test]
    fn every_placement_of_a_part_names_its_component() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Plate"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [0, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.copy", json!({"component": "Plate", "translate": [50, 0, 0]}));
        let rays: Vec<Value> = [5, 55].iter().map(|x| json!({"origin": [x, 5, 20], "dir": [0, 0, -1]})).collect();
        let r = run(&mut s, "view.pick", json!({ "rays": rays }));
        let hits = r["hits"].as_array().cloned().unwrap_or_default();
        assert_eq!(hits.len(), 2, "{r}");
        assert_ne!(hits[0]["body"], hits[1]["body"], "two placements, two world bodies: {r}");
        assert_ne!(hits[0]["occurrence"], hits[1]["occurrence"], "{r}");
        for h in &hits {
            assert_eq!(h["component"], "Plate", "{h}");
        }
    }

    /// Pixels need the running app's view, and a ray must be finite with a direction.
    #[test]
    fn pixels_and_bad_rays_are_refused_by_name() {
        let mut s = Session::default();
        let refused = |s: &mut Session, p: Value| s.execute("view.pick", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(refused(&mut s, json!({"pixels": [[1, 1]]})).contains("running SolidCraft app"));
        assert!(refused(&mut s, json!({})).contains("rays"));
        assert!(refused(&mut s, json!({"rays": [{"origin": [0, 0, 0], "dir": [0, 0, 0]}]})).contains("non-zero"));
        assert!(refused(&mut s, json!({"rays": [{"origin": [0, 0], "dir": [0, 0, 1]}]})).contains("origin"));
        assert!(refused(&mut s, json!({"rays": []})).contains("1 to 1024"));
        assert!(refused(&mut s, json!({"rays": [{"origin": [0, 0, 0], "dir": [0, 0, 1]}], "cloud_radius": -1})).contains("cloud_radius"));
        assert!(refused(&mut s, json!({"rays": [{"origin": [0, 0, 0], "dir": [0, 0, 1]}], "clouds": "yes"})).contains("clouds"));
    }

    /// Headless `view.pick` picks visible point-cloud points in world space (origin + transform),
    /// respects front-cluster depth ranking, filters, visibility, section clipping, body
    /// occlusion, `cloud_radius`, and `all` (#8933).
    #[test]
    fn a_ray_picks_visible_point_cloud_points_and_respects_filters_sections_and_occlusion() {
        use cad_values::Vec3;
        use solidcraft_doc::point_cloud::{ColorBy, Colors, Column, Complex, Filter, Floats, Keep, On, PointCloud, Points};
        let mut s = Session::default();
        // Cloud with origin (100, 0, 0) and a +90° rotation about Z + translation (0, 10, 0):
        // local (0, 0, 20) -> origin+(0,0,20) = (100, 0, 20) -> world (0, 110, 20).
        // local (0, 0, 5)  -> origin+(0,0,5)  = (100, 0, 5)  -> world (0, 110, 5) (back wall).
        // local (0, 0.2, 20) -> origin+(0,0.2,20) = (100, 0.2, 20) -> world (-0.2, 110, 20).
        let rot_z90 = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 10.0, 0.0, 1.0]];
        let cloud = PointCloud {
            id: ObjectId::numbered(1),
            name: "Scan".into(),
            file: "scan.ply".into(),
            origin: Vec3::new(100.0, 0.0, 0.0),
            points: Points::new(vec![0.0, 0.0, 5.0, 0.0, 0.0, 20.0, 0.0, 0.2, 20.0].into()),
            colors: Colors::default(),
            source_points: 3,
            units: "mm".into(),
            up: Default::default(),
            transform: rot_z90,
            point_size: 2.0,
            color_by: ColorBy::File,
            color: None,
            height_range: None,
            visible: true,
            complex: Complex {
                columns: vec![Column { name: "intensity".into(), on: On::Point, integer: false, values: Floats(vec![1.0, 0.5, 0.9].into()) }],
                ..Default::default()
            },
            color_property: None,
            filters: Vec::new(),
            source: String::new(),
            max_points: None,
        };
        s.doc_mut().point_clouds.push(cloud);

        // Ray straight down through (0, 110, 50): front point (index 1 at z=20) beats back wall (index 0 at z=5)
        // and off-axis point (index 2 at x=-0.2).
        let ray = json!({"origin": [0, 110, 50], "dir": [0, 0, -1]});
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "clouds": true}));
        let hit = &r["hits"][0];
        assert_eq!(hit["cloud"], 1, "{hit}");
        assert_eq!(hit["cloud_name"], "Scan", "{hit}");
        assert_eq!(hit["point_index"], 1, "{hit}");
        let [px, py, pz] = xyz(&hit["point"]);
        assert!(px.abs() < 1e-9 && (py - 110.0).abs() < 1e-9 && (pz - 20.0).abs() < 1e-9, "{hit}");
        assert!((hit["depth"].as_f64().unwrap_or(f64::NAN) - 30.0).abs() < 1e-9, "{hit}");

        // A call that does not ask for clouds keeps its earlier answer: the ray meets nothing.
        let r = run(&mut s, "view.pick", json!({"rays": [ray]}));
        assert_eq!(r["hits"][0], Value::Null, "{r}");

        // cloud_radius: 0 disables cloud ray hits.
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "cloud_radius": 0}));
        assert_eq!(r["hits"][0], Value::Null);

        // Active filter removes index 1 (intensity 0.5 < 0.7), so index 2 (intensity 0.9, z=20) wins.
        s.doc_mut().point_clouds[0].filters.push(Filter { property: "intensity".into(), keep: Keep::Range { range: [0.7, 1.0] } });
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "clouds": true}));
        assert_eq!(r["hits"][0]["point_index"], 2, "{r}");

        // Section plane at z=15 removes z>15 (indices 1 & 2), leaving index 0 (z=5, intensity 1.0).
        run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 15], "normal": [0, 0, 1]}}));
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "clouds": true}));
        assert_eq!(r["hits"][0]["point_index"], 0, "{r}");
        run(&mut s, "inspect.section", json!({"clear": true}));

        // A solid box in front (z=25..35) occludes the cloud, while `all: true` returns both nearest first.
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [-5, 105, 25], "body_name": "Shield"}));
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "clouds": true}));
        assert_eq!(r["hits"][0]["body"], "Shield", "{r}");
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "all": true, "clouds": true}));
        let list = r["hits"][0].as_array().cloned().unwrap_or_default();
        assert_eq!(list.len(), 2, "{r}");
        assert_eq!(list[0]["body"], "Shield", "{r}");
        assert_eq!(list[1]["cloud"], 1, "{r}");

        // Without `clouds` the box answers as it always has, and `all` lists only the box.
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "all": true}));
        assert_eq!(r["hits"][0].as_array().map(Vec::len), Some(1), "{r}");

        // A section keeping z <= 22 cuts the whole box away: it no longer hides the cloud, and
        // the scan point the filter keeps at z = 20 (index 2) answers instead of the box the
        // section removed.
        run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 22], "normal": [0, 0, 1]}}));
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "clouds": true}));
        assert_eq!(r["hits"][0]["cloud"], 1, "{r}");
        assert_eq!(r["hits"][0]["point_index"], 2, "{r}");
        run(&mut s, "inspect.section", json!({"clear": true}));

        // A section at z = 30 cuts away only the shield's top half: its cut face (z = 30) and
        // the half left (z = 25..30) still stand in front of the scan point at z = 20.
        run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 30], "normal": [0, 0, 1]}}));
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "clouds": true}));
        assert_eq!(r["hits"][0]["body"], "Shield", "{r}");
        // The same with a ray that is not of unit length.
        let long = json!({"origin": [0, 110, 50], "dir": [0, 0, -7]});
        let r = run(&mut s, "view.pick", json!({"rays": [long], "clouds": true}));
        assert_eq!(r["hits"][0]["body"], "Shield", "{r}");
        // Ray starting inside the cut-away top half (z = 32) looking down into the kept half
        // (z = 25..30): the cut face at z = 30 (depth 2) is nearer than the far wall at z = 25
        // (depth 7) and still hides a scan point embedded at z = 28 (depth 4).
        {
            let mut embedded = s.doc.point_clouds[0].clone();
            embedded.id = ObjectId::numbered(2);
            embedded.name = "Embedded".into();
            embedded.origin = Vec3::ZERO;
            embedded.transform = solidcraft_doc::IDENTITY;
            embedded.points = Points::new(vec![0.0, 110.0, 28.0].into());
            embedded.filters.clear();
            embedded.complex = Complex::default();
            s.doc_mut().point_clouds.push(embedded);
            let inside_ray = json!({"origin": [0, 110, 32], "dir": [0, 0, -1]});
            let r = run(&mut s, "view.pick", json!({"rays": [inside_ray], "clouds": true}));
            assert_eq!(r["hits"][0]["body"], "Shield", "{r}");
            s.doc_mut().point_clouds.pop();
        }
        run(&mut s, "inspect.section", json!({"clear": true}));

        // Section entering through an air gap of a single body (two teeth joined on the side:
        // upper tooth z=40..45 removed, air gap z=35..40, lower tooth z=25..35 kept). The section
        // plane at z=37 lies outside material, yet the kept lower tooth still hides the scan at z=20.
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 5, "corner": [-5, 105, 40], "body_name": "UpperTooth"}));
        run(&mut s, "solid.box", json!({"length": 2, "width": 10, "height": 20, "corner": [3, 105, 25], "body_name": "Spine"}));
        run(&mut s, "solid.combine", json!({"target": "Shield", "tools": ["UpperTooth", "Spine"], "operation": "join"}));
        run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 37], "normal": [0, 0, 1]}}));
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "clouds": true}));
        assert_eq!(r["hits"][0]["body"], "Shield", "{r}");
        run(&mut s, "inspect.section", json!({"clear": true}));

        // Hidden cloud is not picked even with `all: true`.
        s.doc_mut().point_clouds[0].visible = false;
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "all": true, "clouds": true}));
        let list = r["hits"][0].as_array().cloned().unwrap_or_default();
        assert_eq!(list.len(), 1, "{r}");
        assert_eq!(list[0]["body"], "Shield", "{r}");

        // Measuring two picked cloud points computes their exact distance.
        s.doc_mut().point_clouds[0].visible = true;
        let items = json!([
            {"type": "point_cloud_point", "cloud": 1, "index": 0, "point": [0.0, 110.0, 5.0]},
            {"type": "point_cloud_point", "cloud": 1, "index": 1, "point": [0.0, 110.0, 20.0]},
        ]);
        let m = run(&mut s, "inspect.measure", json!({"items": items}));
        assert!((m["distance_mm"].as_f64().unwrap_or(f64::NAN) - 15.0).abs() < 1e-9, "{m}");
    }

    /// On a slanted front surface with a back wall behind it, the front-cluster band picks the
    /// front point closest to the ray instead of punching through to the back wall or snapping to
    /// the near edge of the pick cylinder; integer label `Values` filters are respected too.
    #[test]
    fn slanted_front_surface_beats_back_wall_and_label_value_filters_hide_points() {
        use cad_values::Vec3;
        use solidcraft_doc::point_cloud::{ColorBy, Colors, Column, Complex, Filter, Floats, Keep, Names, On, PointCloud, Points};
        let mut s = Session::default();
        // Slanted front surface z = 20 + x (45° slope):
        //   idx 0: (0.8, 0, 20.8)  — nearer to eye (depth 29.2), off-axis by 0.8 mm
        //   idx 1: (0.0, 0, 20.0)  — on ray axis (depth 30.0), inside front band (29.2 + 2*1.0 = 31.2)
        // Back wall directly on ray axis:
        //   idx 2: (0.0, 0, 10.0)  — on ray axis (depth 40.0), outside front band
        let cloud = PointCloud {
            id: ObjectId::numbered(2),
            name: "Slant".into(),
            file: "slant.ply".into(),
            origin: Vec3::ZERO,
            points: Points::new(vec![0.8, 0.0, 20.8, 0.0, 0.0, 20.0, 0.0, 0.0, 10.0].into()),
            colors: Colors::default(),
            source_points: 3,
            units: "mm".into(),
            up: Default::default(),
            transform: solidcraft_doc::IDENTITY,
            point_size: 2.0,
            color_by: ColorBy::File,
            color: None,
            height_range: None,
            visible: true,
            complex: Complex {
                columns: vec![Column { name: "part".into(), on: On::Point, integer: true, values: Floats(vec![1.0, 1.0, 2.0].into()) }],
                names: vec![Names { property: "part".into(), values: vec![(1, "front".into()), (2, "back".into())] }],
                ..Default::default()
            },
            color_property: None,
            filters: Vec::new(),
            source: String::new(),
            max_points: None,
        };
        s.doc_mut().point_clouds.push(cloud);

        // Ray down along (0, 0, 50) -> (0, 0, -1) with cloud_radius = 1.0 mm:
        // Front on-axis point (idx 1) beats both the nearer off-axis front point (idx 0)
        // and the back wall (idx 2).
        let ray = json!({"origin": [0, 0, 50], "dir": [0, 0, -1]});
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "cloud_radius": 1.0}));
        assert_eq!(r["hits"][0]["point_index"], 1, "{r}");

        // Label `Values` filter keeping only part == 2 hides the front surface, exposing idx 2.
        s.doc_mut().point_clouds[0].filters.push(Filter { property: "part".into(), keep: Keep::Values { values: vec![2] } });
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "cloud_radius": 1.0}));
        assert_eq!(r["hits"][0]["point_index"], 2, "{r}");
    }

    /// Build a body at `[0..10, 0..10, 15..25]` whose portable B-rep record is structurally valid
    /// but refused by `solidcore-ops`, so `Body::fire_ray` surfaces that conversion refusal.
    pub(crate) fn body_without_solidcore_form() -> solidcraft_kernel::Body {
        use cad_values::Vec3;

        let base = solidcraft_kernel::box_solid(Vec3::new(0.0, 0.0, 15.0), Vec3::new(10.0, 10.0, 25.0)).unwrap();
        let bytes = solidcraft_kernel::encode_native_body(&base).unwrap();
        let mut saved = solidcraft_kernel::api::record::native::decode(&bytes).unwrap();
        // Edge tolerances up to 1000 mm pass portable record validation, while solidcore-ops
        // caps edge tolerance at 1.0 mm, leaving this body without a solidcore form. Built from the
        // record itself: reading a stored body back lowers such a tolerance to 1.0 mm.
        saved.solid.edges[0].tolerance = 2.0;
        let body = solidcraft_kernel::Body::from_record(saved.solid).unwrap();
        let err = body.fire_ray(Vec3::new(5.0, 5.0, 45.0), Vec3::new(0.0, 0.0, -1.0)).unwrap_err().to_string();
        assert!(err.contains("edge tolerance over the kernel's limit"), "expected solidcore conversion refusal, got: {err}");
        body
    }

    /// One visible body whose `Body::fire_ray` fails must not abort `view.pick`: rays hitting
    /// healthy bodies still succeed with a deduplicated warning per skipped body, and rays that
    /// miss all bodies return `null`.
    #[test]
    fn unpickable_body_is_skipped_with_deduplicated_warning_and_miss_returns_null() {
        use std::sync::Arc;

        use crate::schema::view_pick::ViewPickResult;

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "GoodBox"}));

        // Place an unpickable body directly in front of GoodBox so rays aimed at GoodBox pass
        // through its bounding box and exercise `fire_ray` failure handling.
        let broken = body_without_solidcore_form();
        let last = s.model.results.last_mut().expect("box feature result");
        let mut next = (*last.state).clone();
        next.bodies.push(solidcraft_doc::ModelBody::new("BrokenBox".into(), broken, last.id));
        last.state = Arc::new(next);

        // A single ray through BrokenBox into GoodBox hits GoodBox and warns once about BrokenBox.
        let r = run(&mut s, "view.pick", json!({"rays": [{"origin": [5, 5, 50], "dir": [0, 0, -1]}]}));
        assert_eq!(r["frame"], "rays");
        assert_eq!(r["hits"][0]["body"], "GoodBox", "{r}");
        let [px, py, pz] = xyz(&r["hits"][0]["point"]);
        assert!((px - 5.0).abs() < 1e-9 && (py - 5.0).abs() < 1e-9 && (pz - 10.0).abs() < 1e-9, "{r}");
        let parsed: ViewPickResult = serde_json::from_value(r.clone()).expect("result matches schema");
        assert_eq!(parsed.warnings.len(), 1, "{r}");
        assert!(parsed.warnings[0].contains("BrokenBox"), "{r}");
        assert!(parsed.warnings[0].contains("edge tolerance over the kernel's limit"), "{r}");

        // Multiple rays passing through BrokenBox do not duplicate its warning, and a ray
        // missing every body returns `null`.
        let r = run(
            &mut s,
            "view.pick",
            json!({
                "rays": [
                    {"origin": [3, 3, 50], "dir": [0, 0, -1]},
                    {"origin": [5, 5, 50], "dir": [0, 0, -1]},
                    {"origin": [7, 7, 50], "dir": [0, 0, -1]},
                    {"origin": [1e5, 1e5, 1e5], "dir": [0, 0, -1]},
                ]
            }),
        );
        let parsed: ViewPickResult = serde_json::from_value(r.clone()).expect("result matches schema");
        assert_eq!(parsed.hits.len(), 4, "{r}");
        for (i, hit) in parsed.hits.iter().take(3).enumerate() {
            assert_eq!(hit["body"], "GoodBox", "ray {i}: {r}");
        }
        assert_eq!(parsed.hits[3], Value::Null, "{r}");
        assert_eq!(parsed.warnings.len(), 1, "warning must be deduplicated per body: {r}");
        assert!(parsed.warnings[0].contains("BrokenBox"), "{r}");

        // `all: true` also returns the healthy body's hit without aborting.
        let r = run(&mut s, "view.pick", json!({"rays": [{"origin": [5, 5, 50], "dir": [0, 0, -1]}], "all": true}));
        let list = r["hits"][0].as_array().cloned().unwrap_or_default();
        assert_eq!(list.len(), 1, "{r}");
        assert_eq!(list[0]["body"], "GoodBox", "{r}");
        let parsed: ViewPickResult = serde_json::from_value(r.clone()).expect("result matches schema");
        assert_eq!(parsed.warnings.len(), 1, "{r}");

        // A call with only a ray that misses all bodies returns `null`, never an error.
        let r = run(&mut s, "view.pick", json!({"rays": [{"origin": [1e5, 1e5, 1e5], "dir": [0, 0, -1]}]}));
        assert_eq!(r["hits"][0], Value::Null, "{r}");
        let _: ViewPickResult = serde_json::from_value(r).expect("result matches schema");
    }

    /// Healthy calls omit `warnings` completely, and ray culling preserves hits from inside a
    /// box while rejecting boxes behind or beside the ray.
    #[test]
    fn healthy_pick_omits_warnings_and_preserves_ray_hits() {
        use crate::schema::view_pick::ViewPickResult;

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Box"}));
        let r = run(
            &mut s,
            "view.pick",
            json!({
                "rays": [
                    {"origin": [5, 5, 50], "dir": [0, 0, -1]},
                    {"origin": [5, 5, 50], "dir": [0, 0, 1]},
                    {"origin": [5, 5, 5], "dir": [1, 0, 0]},
                ]
            }),
        );
        assert!(r.get("warnings").is_none(), "healthy calls must omit `warnings`: {r}");
        assert_eq!(r["hits"][0]["body"], "Box", "{r}");
        assert_eq!(r["hits"][1], Value::Null, "box behind ray must miss: {r}");
        assert_eq!(r["hits"][2]["body"], "Box", "ray starting inside box must still hit exit face: {r}");
        let parsed: ViewPickResult = serde_json::from_value(r).expect("result matches schema");
        assert!(parsed.warnings.is_empty());
    }

    /// Three 10 mm boxes stacked up z (Low z 0..10, Mid 20..30, High 40..50), one beside them
    /// (Side, x 30..40), and Tall (z 5..30, overlapping Low and Mid) whose top is Mid's: each its
    /// own body.
    fn stacked(s: &mut Session) {
        for (name, corner, height) in
            [("Low", [0, 0, 0], 10), ("Mid", [0, 0, 20], 10), ("High", [0, 0, 40], 10), ("Side", [30, 0, 0], 10), ("Tall", [0, 0, 5], 25)]
        {
            run(s, "solid.box", json!({"length": 10, "width": 10, "height": height, "corner": corner, "operation": "new", "body_name": name}));
        }
    }

    /// The rays of the tests below: down and up through the stack and beside it, and across it.
    fn grid() -> Vec<Value> {
        let mut rays = Vec::new();
        for x in [2.5, 7.5, 35.0, 50.0] {
            for y in [2.5, 7.5] {
                rays.push(json!({"origin": [x, y, 100], "dir": [0, 0, -2]}));
                rays.push(json!({"origin": [x, y, -100], "dir": [0, 0, 1]}));
            }
        }
        rays.push(json!({"origin": [-50, 5, 3], "dir": [1, 0, 0]}));
        rays.push(json!({"origin": [-50, 5, 22], "dir": [1, 0, 0]}));
        rays
    }

    /// #24499: `bodies` picks among the named bodies only, a name or a list of names, `null` as
    /// left out; `[]` meets no body; a name that is no body, or an entry that is no name, is
    /// refused.
    #[test]
    fn bodies_picks_only_the_named_bodies_and_refuses_an_unknown_one() {
        let mut s = Session::default();
        stacked(&mut s);
        let ray = json!({"origin": [5, 5, 100], "dir": [0, 0, -1]});
        let hit = |s: &mut Session, bodies: Value| {
            let r = run(s, "view.pick", json!({"rays": [ray], "bodies": bodies}));
            (r["hits"][0]["body"].clone(), r["hits"][0]["depth"].as_f64().unwrap_or(f64::NAN))
        };
        let (body, depth) = hit(&mut s, Value::Null);
        assert!(body == "High" && (depth - 50.0).abs() < 1e-9, "{body} {depth}");
        let (body, depth) = hit(&mut s, json!(["Low", "Mid"]));
        assert!(body == "Mid" && (depth - 70.0).abs() < 1e-9, "{body} {depth}");
        let (body, depth) = hit(&mut s, json!("Low"));
        assert!(body == "Low" && (depth - 90.0).abs() < 1e-9, "{body} {depth}");
        let r = run(&mut s, "view.pick", json!({"rays": [ray], "bodies": ["Low", "Mid"], "all": true}));
        let list: Vec<&Value> = r["hits"][0].as_array().map(|l| l.iter().map(|h| &h["body"]).collect()).unwrap_or_default();
        assert_eq!(list, [&json!("Mid"), &json!("Low")], "{r}");
        assert_eq!(run(&mut s, "view.pick", json!({"rays": [ray], "bodies": []}))["hits"][0], Value::Null);
        assert_eq!(run(&mut s, "view.pick", json!({"rays": [ray], "bodies": [], "all": true}))["hits"][0], json!([]));
        assert_eq!(run(&mut s, "view.pick", json!({"rays": [ray], "bodies": ["Side"]}))["hits"][0], Value::Null);
        let refused = |s: &mut Session, bodies: Value| {
            s.execute("view.pick", &json!({"rays": [ray], "bodies": bodies})).err().map(|e| e.to_string()).unwrap_or_default()
        };
        assert!(refused(&mut s, json!(["Low", "Nope"])).contains("no body `Nope`"));
        assert!(refused(&mut s, json!(["Low", 1])).contains("`bodies` must list names"));
        assert!(refused(&mut s, json!(5)).contains("`bodies` must be a list of names"));
    }

    /// #24499: the rays of one call are fired together and side by side; each answer is the one
    /// the ray gets alone, in order, with and without `all`, and the same call answers the same
    /// again.
    #[test]
    fn rays_together_answer_as_each_ray_alone() {
        let mut s = Session::default();
        stacked(&mut s);
        let rays = grid();
        for all in [false, true] {
            let together = run(&mut s, "view.pick", json!({"rays": rays, "all": all}));
            assert!(together.get("warnings").is_none(), "{together}");
            assert_eq!(together["hits"].as_array().map(Vec::len), Some(rays.len()), "{together}");
            for (i, ray) in rays.iter().enumerate() {
                let alone = run(&mut s, "view.pick", json!({"rays": [ray], "all": all}));
                assert_eq!(together["hits"][i], alone["hits"][0], "all: {all}, ray {i} {ray}");
            }
            assert_eq!(run(&mut s, "view.pick", json!({"rays": rays, "all": all})), together, "all: {all}");
        }
        // Some rays meet bodies and some meet none.
        let r = run(&mut s, "view.pick", json!({"rays": rays}));
        let hits = r["hits"].as_array().cloned().unwrap_or_default();
        assert!(hits.iter().any(Value::is_null) && hits.iter().any(|h| h["body"].is_string()), "{r}");
    }

    /// #24499: the nearest hit is the first of every body's hits, each body's hit is the one it
    /// gives picked alone (`bodies`), and at a tie (Mid's and Tall's tops) the first body shown
    /// answers, as when every body was fired at.
    #[test]
    fn the_nearest_hit_is_the_first_of_every_bodys_hits() {
        let mut s = Session::default();
        stacked(&mut s);
        let names: Vec<String> = s.world_state().map(|w| w.bodies.iter().map(|b| b.name.clone()).collect()).unwrap_or_default();
        assert_eq!(names.len(), 5, "{names:?}");
        for ray in grid() {
            let every = run(&mut s, "view.pick", json!({"rays": [ray], "all": true}))["hits"][0].clone();
            let nearest = run(&mut s, "view.pick", json!({"rays": [ray]}))["hits"][0].clone();
            let mut brute: Vec<Value> = names
                .iter()
                .map(|n| run(&mut s, "view.pick", json!({"rays": [ray], "bodies": [n]}))["hits"][0].clone())
                .filter(|h| !h.is_null())
                .collect();
            // Stable: bodies at one depth stay in the order shown, as `all` lists them.
            brute.sort_by(|a, b| a["depth"].as_f64().unwrap_or(f64::NAN).total_cmp(&b["depth"].as_f64().unwrap_or(f64::NAN)));
            assert_eq!(every, Value::Array(brute.clone()), "{ray}");
            assert_eq!(nearest, brute.first().cloned().unwrap_or(Value::Null), "{ray}");
        }
        // Straight down from between High and Mid: Mid's and Tall's tops at one depth, then Low's.
        let r = run(&mut s, "view.pick", json!({"rays": [{"origin": [2.5, 2.5, 35], "dir": [0, 0, -1]}], "all": true}));
        let bodies: Vec<&Value> = r["hits"][0].as_array().map(|l| l.iter().map(|h| &h["body"]).collect()).unwrap_or_default();
        assert_eq!(bodies.len(), 3, "{r}");
        assert!((r["hits"][0][0]["depth"].as_f64().unwrap_or(f64::NAN) - 5.0).abs() < 1e-9, "{r}");
    }

    /// A disabled placement is see-through to a pick, as the app's picker takes it (#23999): a
    /// ray answers the enabled body behind it, `all` still lists both nearest first, and where
    /// nothing enabled is behind the disabled part is picked as before.
    #[test]
    fn a_ray_passes_through_a_disabled_placement_to_the_enabled_body_behind() {
        let mut s = Session::default();
        // Cover: a 20 × 10 × 2 plate placed at z 20..22; Base: a 10 mm cube under its left half.
        run(&mut s, "component.create", json!({"name": "Cover"}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 2, "corner": [0, 0, 20]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Base"}));
        let over_base = json!({"origin": [5, 5, 100], "dir": [0, 0, -1]});
        let beside = json!({"origin": [15, 5, 100], "dir": [0, 0, -1]});
        let r = run(&mut s, "view.pick", json!({"rays": [over_base.clone()]}));
        let cover = r["hits"][0]["body"].clone();
        let path = r["hits"][0]["occurrence"].clone();
        assert!(cover.is_string() && cover != "Base" && path.is_array(), "{r}");
        run(&mut s, "occurrence.enable", json!({"paths": [path.clone()], "enabled": false}));

        let r = run(&mut s, "view.pick", json!({"rays": [over_base.clone(), beside]}));
        assert_eq!(r["hits"][0]["body"], "Base", "{r}");
        assert!((r["hits"][0]["depth"].as_f64().unwrap_or(f64::NAN) - 90.0).abs() < 1e-9, "{r}");
        assert_eq!(r["hits"][1]["body"], cover, "nothing enabled behind: {r}");
        assert!((r["hits"][1]["depth"].as_f64().unwrap_or(f64::NAN) - 78.0).abs() < 1e-9, "{r}");
        let r = run(&mut s, "view.pick", json!({"rays": [over_base.clone()], "all": true}));
        let bodies: Vec<&Value> = r["hits"][0].as_array().map(|l| l.iter().map(|h| &h["body"]).collect()).unwrap_or_default();
        assert_eq!(bodies, [&cover, &json!("Base")], "{r}");

        run(&mut s, "occurrence.enable", json!({"paths": [path], "enabled": true}));
        assert_eq!(run(&mut s, "view.pick", json!({"rays": [over_base]}))["hits"][0]["body"], cover);
    }

    /// #24499: nothing of a pick is kept past an edit: a body made taller is met higher up.
    #[test]
    fn a_pick_after_an_edit_meets_the_edited_body() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "name": "Block", "body_name": "Block"}));
        let ray = json!({"origin": [5, 5, 100], "dir": [0, 0, -1]});
        let depth = |s: &mut Session| {
            let r = run(s, "view.pick", json!({"rays": [ray, ray], "bodies": ["Block"]}));
            assert_eq!(r["hits"][0], r["hits"][1], "{r}");
            r["hits"][0]["depth"].as_f64().unwrap_or(f64::NAN)
        };
        assert!((depth(&mut s) - 90.0).abs() < 1e-9);
        run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"height": 30}}));
        assert!((depth(&mut s) - 70.0).abs() < 1e-9);
        run(&mut s, "timeline.edit", json!({"feature": "Block", "set": {"height": 5}}));
        assert!((depth(&mut s) - 95.0).abs() < 1e-9);
    }

    /// A Section Analysis hides what it cuts away, and a pick answers what the viewport shows, as
    /// the app's pick does: a ray straight down onto a 10 mm cube cut at z = 5 meets the cut face
    /// there (depth 45 from z = 50), not the top face at z = 10 that the section removed, and
    /// `all` lists the cut face alone. A plate whose top (z = 2) the section keeps answers with
    /// that face. Flipped, the section keeps the cube's top half: its top face answers again, and
    /// a ray up from below meets the cut face at z = 5.
    #[test]
    fn a_section_hides_what_it_cuts_away_from_a_pick() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Cube"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 2, "corner": [20, 0, 0], "operation": "new", "body_name": "Plate"}));
        run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}}));
        let down = |x: f64| json!({"origin": [x, 5, 50], "dir": [0, 0, -1]});
        let depth = |h: &Value| h["depth"].as_f64().unwrap_or(f64::NAN);
        let r = run(&mut s, "view.pick", json!({"rays": [down(5.0), down(25.0)]}));
        let cap = &r["hits"][0];
        assert_eq!(
            (&cap["body"], &cap["face"], &cap["section_cap"], &cap["section_plane"]),
            (&json!("Cube"), &Value::Null, &json!(true), &json!(1)),
            "{r}"
        );
        assert_eq!(xyz(&cap["point"]), [5.0, 5.0, 5.0], "{r}");
        assert_eq!(xyz(&cap["normal"]), [0.0, 0.0, 1.0], "{r}");
        assert!((depth(cap) - 45.0).abs() < 1e-9, "{r}");
        let plate = &r["hits"][1];
        assert_eq!(plate["body"], "Plate", "{r}");
        assert!(plate["face"].is_u64() && (xyz(&plate["point"])[2] - 2.0).abs() < 1e-9 && (depth(plate) - 48.0).abs() < 1e-9, "{r}");
        let r = run(&mut s, "view.pick", json!({"rays": [down(5.0)], "all": true}));
        let list = r["hits"][0].as_array().cloned().unwrap_or_default();
        assert_eq!(list.len(), 1, "{r}");
        assert_eq!(list[0]["section_cap"], true, "{r}");
        // Flipped: the top half is kept.
        run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}, "flip": true}));
        let r = run(&mut s, "view.pick", json!({"rays": [down(5.0), {"origin": [5, 5, -50], "dir": [0, 0, 1]}]}));
        let top = &r["hits"][0];
        assert!(top["face"].is_u64() && top.get("section_cap").is_none() && (xyz(&top["point"])[2] - 10.0).abs() < 1e-9, "{r}");
        let under = &r["hits"][1];
        assert_eq!((&under["body"], &under["section_cap"]), (&json!("Cube"), &json!(true)), "{r}");
        assert!((depth(under) - 55.0).abs() < 1e-9 && (xyz(&under["point"])[2] - 5.0).abs() < 1e-9, "{r}");
        assert_eq!(xyz(&under["normal"]), [0.0, 0.0, -1.0], "{r}");
        // With the opposed plane added at the same height, the section keeps nothing of either
        // body: no cut face, no face.
        run(&mut s, "inspect.section", json!({"plane": {"origin": [0, 0, 5], "normal": [0, 0, 1]}, "add": true}));
        let r = run(&mut s, "view.pick", json!({"rays": [down(5.0), down(25.0)]}));
        assert_eq!(r["hits"], json!([null, null]), "{r}");
    }

    /// The Show choice decides what a ray meets (#40154): cut faces alone answer only where the
    /// cut crosses a body, and outlines leave the model to be picked as if there were no section.
    #[test]
    fn the_show_choice_picks_what_it_shows() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 36, "height": 30, "body_name": "Block"}));
        run(&mut s, "solid.cylinder", json!({"radius": 8, "height": 30, "base": [30, 18, 0], "operation": "cut"}));
        // From the front, along Y: through the block's left half, and through its hole.
        let rays = json!({"rays": [{"origin": [10, -50, 15], "dir": [0, 1, 0]}, {"origin": [30, -50, 15], "dir": [0, 1, 0]}]});
        let whole = run(&mut s, "view.pick", rays.clone());
        run(&mut s, "inspect.section", json!({"plane": "XZ", "at": 18, "flip": true}));
        let open = run(&mut s, "view.pick", rays.clone());
        assert_eq!(open["hits"][0]["section_cap"], true, "{open}");
        assert!((xyz(&open["hits"][1]["point"])[1] - 26.0).abs() < 1e-6, "the hole's far wall: {open}");
        run(&mut s, "inspect.section", json!({"show_as": "face"}));
        let faces = run(&mut s, "view.pick", rays.clone());
        assert_eq!(faces["hits"][0], open["hits"][0], "the cut face");
        assert!(faces["hits"][1]["body"].is_null(), "nothing in the hole: {faces}");
        run(&mut s, "inspect.section", json!({"show_as": "outline"}));
        assert_eq!(run(&mut s, "view.pick", rays)["hits"], whole["hits"]);
    }
}
