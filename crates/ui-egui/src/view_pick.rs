//! `view.pick` (control: `ui.pick`): screenshot pixels or world rays → the exact geometry
//! under each one (#6304).
//!
//! An agent that has just looked at a screenshot sends back the pixels it saw and gets the
//! body, face index, world point, surface normal and depth under each — the inputs
//! `solid.fillet`, `inspect.measure` and `construct.point` take. The command is read-only:
//! it never changes the selection, the camera or the document, and it answers from the same
//! per-body pick index the mouse uses, so a pick here matches what a click on the same
//! pixel would pick.
//!
//! Frames: `window` pixels are physical pixels of a window screenshot (divided by
//! `pixels_per_point`, offset by the viewport rect); `model` pixels are pixels of a
//! `ui.render` of the same size, so an agent can render, look, and pick without a window.

use solidcraft_engine::geom::prelude::*;
use std::collections::HashMap;

use egui::{Pos2, Rect, pos2, vec2};
use serde_json::{Value, json};

use cad_geom::cover::Cover;
use cad_values::{Plane, Vec3};
use solidcraft_engine::SectionPlane;
use solidcraft_engine::doc::{apply_point, is_identity};
use solidcraft_engine::geom::Mesh;

use crate::SolveApp;

/// At most this many pixels + rays per call: a batch of picks is one request, but it still
/// runs on the window thread.
const MAX_PICKS: usize = 1024;

/// The default model-render size, as the MCP `screenshot` tool renders by default.
const DEFAULT_MODEL_W: f64 = 960.0;
const DEFAULT_MODEL_H: f64 = 600.0;

/// How far past the section plane a face point may lie and still count as kept (the renderer
/// clips at `n·p <= n·o`; this is the same hairline `clip_segment` allows).
pub(crate) const SECTION_EPS: f64 = 1e-6;

/// Crossings one body may contribute before the section-cap walk stops counting and asks the body.
const MAX_CROSSINGS: usize = 64;

/// One input: the raw request (echoed back), its screen pixel when it came from one, and
/// the world ray it maps to.
struct Input<'a> {
    raw: &'a Value,
    pixel: Option<Pos2>,
    o: Vec3,
    d: Vec3,
}

/// The nearest triangle of one body along one ray, refined onto its face.
struct Cand {
    body: String,
    face: usize,
    point: Vec3,
    normal: Vec3,
    t: f64,
    ghosted: bool,
}

/// A body's outermost placement: (occurrence path, occurrence name).
struct Placed {
    path: Vec<u64>,
    name: String,
}

/// `view.pick` / `ui.pick`: `pixels` (screenshot pixels) and/or `rays` (world-space
/// `{origin, dir}`) → one entry per input, in order; `null` where nothing is hit.
pub fn pick_command(app: &mut SolveApp, p: &Value) -> Result<Value, String> {
    let f = |k: &str| p.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
    let frame = match p.get("frame").and_then(Value::as_str) {
        Some("window") => true,
        Some("model") => false,
        None => app.viewport.rect.is_some(),
        Some(other) => return Err(format!(r#"view.pick: frame must be "window" or "model", not {other:?}"#)),
    };
    let edges_on = p.get("edges").and_then(Value::as_bool).unwrap_or(true);
    let edge_px = f("edge_px").filter(|x| *x > 0.0).unwrap_or(6.0) as f32;
    let point_px = match p.get("point_px") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_f64()
                .filter(|x| x.is_finite() && *x >= 0.0 && *x <= 1024.0)
                .ok_or("view.pick: `point_px` must be a number from 0 to 1024".to_string())? as f32,
        ),
    };
    let clouds_on = solidcraft_engine::point_cloud_pick::clouds_requested(p)?;
    let cloud_radius = match p.get("cloud_radius") {
        None | Some(Value::Null) => solidcraft_engine::point_cloud_pick::DEFAULT_CLOUD_RADIUS_MM,
        Some(v) => {
            v.as_f64().filter(|x| x.is_finite() && (0.0..=solidcraft_engine::point_cloud_pick::MAX_CLOUD_RADIUS_MM).contains(x)).ok_or_else(|| {
                format!("view.pick: `cloud_radius` must be a number from 0 to {}", solidcraft_engine::point_cloud_pick::MAX_CLOUD_RADIUS_MM)
            })?
        }
    };
    let all = p.get("all").and_then(Value::as_bool).unwrap_or(false);
    let include_ghosted = p.get("include_ghosted").and_then(Value::as_bool).unwrap_or(false);
    // `bodies` (#24499): only these of the shown bodies, as the headless picker takes them (a name
    // or a list of names; one that is no body is refused with the same words). Absent or `null`:
    // every shown body; an empty list names none, so the pixels and rays meet no body.
    let only: Option<Vec<String>> = if p.get("bodies").is_none_or(Value::is_null) {
        None
    } else {
        let names = solidcraft_engine::params::string_list("view.pick", p, "bodies").map_err(|e| e.to_string())?;
        let world = app.session.world_state().map_err(|e| e.to_string())?;
        if let Some(n) = names.iter().find(|n| world.body(n).is_none()) {
            let refused = solidcraft_engine::cmd::no_body(n, world.bodies.iter().map(|b| b.name.as_str()));
            return Err(solidcraft_engine::params::bad("view.pick", refused).to_string());
        }
        Some(names)
    };

    // The projection the pixels live in: the window's, or a model render's own w×h.
    let (proj, ppp) = if frame {
        let rect = app.viewport.rect.ok_or(r#"view.pick: frame "window" needs a drawn window; headless callers use frame "model""#)?;
        (crate::viewport::projection(app, rect), app.viewport.pixels_per_point())
    } else {
        let w = f("width").unwrap_or(DEFAULT_MODEL_W).clamp(16.0, 8192.0);
        let h = f("height").unwrap_or(DEFAULT_MODEL_H).clamp(16.0, 8192.0);
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(w as f32, h as f32));
        let cam = app.cam;
        (crate::viewport::Proj { cam, vp: cam.view_proj(w / h, crate::viewport::scene_radius(app)), rect, bounds: None }, 1.0)
    };

    let mut inputs: Vec<Input> = Vec::new();
    if let Some(px) = p.get("pixels") {
        for q in px.as_array().ok_or("view.pick: `pixels` must be an array of [x, y]".to_string())? {
            let mut xy = [0.0f64; 2];
            for (i, v) in xy.iter_mut().enumerate() {
                *v = q.get(i).and_then(Value::as_f64).filter(|x| x.is_finite()).ok_or("view.pick: a pixel must be [x, y] numbers")?;
            }
            let (x, y) = (xy[0], xy[1]);
            // Window screenshots are whole-window, in physical pixels; `Proj` speaks
            // absolute window points, so only the HiDPI scale comes off.
            let pos = if frame { pos2((x / ppp as f64) as f32, (y / ppp as f64) as f32) } else { pos2(x as f32, y as f32) };
            let (o, d) = proj.ray(pos);
            inputs.push(Input { raw: q, pixel: Some(pos), o, d });
        }
    }
    if let Some(rs) = p.get("rays") {
        for r in rs.as_array().ok_or("view.pick: `rays` must be an array of {origin, dir}".to_string())? {
            let triple = |key: &str| -> Result<Vec3, String> {
                let v = r.get(key).ok_or_else(|| format!("view.pick: a ray needs `{key}` [x, y, z]"))?;
                let mut xyz = [0.0f64; 3];
                for (i, x) in xyz.iter_mut().enumerate() {
                    *x = v.get(i).and_then(Value::as_f64).filter(|x| x.is_finite()).ok_or(format!("view.pick: `{key}` must be [x, y, z] numbers"))?;
                }
                Ok(Vec3::new(xyz[0], xyz[1], xyz[2]))
            };
            let d = triple("dir")?.normalized().ok_or("view.pick: a ray needs a non-zero `dir`")?;
            inputs.push(Input { raw: r, pixel: None, o: triple("origin")?, d });
        }
    }
    if inputs.is_empty() {
        return Err("view.pick: give `pixels` and/or `rays`".to_string());
    }
    if inputs.len() > MAX_PICKS {
        return Err(format!("view.pick: at most {MAX_PICKS} pixels+rays per call"));
    }

    // What the viewport shows now, and what a pick may not answer for.
    let st = crate::open_meshing::shown_world(app);
    let sketch_plane = solidcraft_engine::point_cloud_pick::requested_sketch_plane(&st, p)?;
    let bounds = crate::viewport::body_bounds(app, &st);
    let active_bodies = crate::viewport::active_body_names(app);
    // A body `bodies` leaves out is passed over as one a preview stands in for: no face, cut cap,
    // edge or vertex of it answers or hides anything.
    let mut skipped: Vec<String> = app.preview.effective_replaced().to_vec();
    if let Some(only) = &only {
        skipped.extend(st.bodies.iter().filter(|b| !only.contains(&b.name)).map(|b| b.name.clone()));
    }
    let replaced: &[String] = &skipped;
    let section = crate::viewport::section_planes(app);
    let scopes = crate::viewport::section_scopes(app);
    let wireframe = crate::viewport::uniform_wireframe(app);
    let slack = crate::viewport::scene_pick_slack(app);
    let occ = occurrence_map(app);
    let comps = component_names(app);

    let mut hits: Vec<Value> = Vec::with_capacity(inputs.len());
    for input in &inputs {
        let mut cands = face_candidates(app, &st, &bounds, input, &active_bodies, replaced, include_ghosted, None).unwrap_or_default();
        // A disabled placement's faces come after every enabled face, as the mouse picker
        // takes them: they neither hide nor are picked while an enabled face lies along the ray.
        sort_enabled_first(app, &mut cands);
        // A section hides the material on the side any plane's normal points at: faces there do
        // not stop a pick, and the cut cap answers where the cut crosses material.
        let mut kept: Vec<&Cand> = cands.iter().filter(|c| body_keeps(&scopes, &section, &c.body, c.point)).collect();
        if all {
            // Each body can have a different section entry. An earlier face or cap does not
            // occlude later hits when the caller asks for the whole stack.
            let mut rows = Vec::new();
            walk_body_cuts(app, &st, &bounds, input.o, input.d, &section, include_ghosted, replaced, &active_bodies, true, |cap| {
                rows.push((cap.t, cap_json(input, &cap)));
            });
            rows.extend(kept.iter().map(|c| (c.t, hit_json(input, c, &occ, &comps, None, None))));
            if clouds_on {
                let clouds = cloud_candidates(app, &proj, input, None, point_px, cloud_radius, &section, true);
                rows.extend(clouds.into_iter().map(|(h, px)| (h.depth, cloud_json(input, &h, px, sketch_plane.as_ref()))));
            }
            rows.sort_by(|a, b| a.0.total_cmp(&b.0));
            hits.push(Value::Array(rows.into_iter().map(|(_, v)| v).collect()));
            continue;
        }
        let cap = section_cap(app, &st, &bounds, input, &section, kept.first().map(|c| c.t), include_ghosted, replaced, &active_bodies);
        // Only an enabled face hides edges and vertices: a disabled placement is see-through.
        let off = app.session.disabled_bodies();
        let cover = match (kept.iter().find(|c| !off.contains(&c.body)), &cap) {
            (Some(c), _) => {
                let (body, face) = (st.body(&c.body), c.face);
                Some(Cover::new(input.o, input.d, c.t, move || crate::viewport::cover_plane(body?, face)))
            }
            (None, Some(cap)) => {
                let plane = cap.plane;
                Some(Cover::new(input.o, input.d, cap.t, move || Plane::from_normal(plane.origin, plane.normal)))
            }
            (None, None) => None,
        };
        let (edge, vertex) = match (edges_on, input.pixel) {
            (true, Some(pos)) => near_edges(
                app,
                &st,
                &bounds,
                &proj,
                input,
                pos,
                cover.as_ref(),
                edge_px,
                &active_bodies,
                replaced,
                include_ghosted,
                wireframe,
                slack,
                &section,
            ),
            _ => (None, None),
        };
        // An edge or vertex of a disabled placement under the pixel is picked, as the mouse
        // picker takes it: the hit answers on that placement's face, which carries it.
        let on_disabled = edge.as_ref().map(|e| &e.body).or(vertex.as_ref().map(|v| &v.body)).filter(|b| off.contains(*b));
        if let Some(body) = on_disabled
            && kept.first().is_some_and(|c| &c.body != body)
            && let Some(i) = kept.iter().position(|c| &c.body == body)
        {
            let c = kept.remove(i);
            kept.insert(0, c);
        }
        // Its edge or vertex with no face of it along the ray (right on its outline): answered
        // on its own, as a pixel off every face is.
        // A wire body has no face to carry its edge or vertex. A shaded face
        // behind it still answers through the open space between lines.
        let on_wire = edge.as_ref().filter(|e| e.wire).map(|e| &e.body).or_else(|| vertex.as_ref().filter(|v| v.wire).map(|v| &v.body));
        let edge_only = on_wire.or_else(|| on_disabled.filter(|body| kept.first().is_some_and(|c| &c.body != *body))).cloned();
        // Whatever is nearest in front hides the cloud: the first kept face or the section's cap.
        let cover_t = match (kept.first().map(|c| c.t), cap.as_ref().map(|c| c.t)) {
            (Some(f), Some(c)) => Some(f.min(c)),
            (f, c) => f.or(c),
        };
        let cloud_max = if wireframe { None } else { cover_t.map(|t| t + slack) };
        let cloud_hits = if clouds_on { cloud_candidates(app, &proj, input, cloud_max, point_px, cloud_radius, &section, false) } else { Vec::new() };
        hits.push(match edge_only {
            Some(body) => {
                json!({
                    "pixel": input.raw, "body": body, "face": null,
                    "edge": edge.as_ref().filter(|e| e.body == body).map(edge_json),
                    "vertex": vertex.as_ref().filter(|v| v.body == body).map(vertex_json),
                })
            }
            None => {
                let surface = match (cap, kept.first()) {
                    (Some(cap), Some(c)) if c.t < cap.t => Some((c.t, hit_json(input, c, &occ, &comps, edge.as_ref(), vertex.as_ref()))),
                    (Some(cap), _) => Some((cap.t, cap_json(input, &cap))),
                    (None, Some(c)) => Some((c.t, hit_json(input, c, &occ, &comps, edge.as_ref(), vertex.as_ref()))),
                    (None, None) => None,
                };
                match (cloud_hits.into_iter().next(), surface) {
                    (Some((ch, px)), Some((st_t, _))) if wireframe || ch.depth <= st_t + slack => cloud_json(input, &ch, px, sketch_plane.as_ref()),
                    (Some((ch, px)), None) => cloud_json(input, &ch, px, sketch_plane.as_ref()),
                    (_, Some((_, v))) => v,
                    (None, None) => match (&edge, &vertex) {
                        (None, None) => Value::Null,
                        _ => json!({
                            "pixel": input.raw, "body": null, "face": null,
                            "edge": edge.as_ref().map(edge_json), "vertex": vertex.as_ref().map(vertex_json),
                        }),
                    },
                }
            }
        });
    }
    Ok(json!({
        "frame": if frame { "window" } else { "model" },
        "camera": {
            "projection": if proj.cam.fov > 0.0 { "perspective" } else { "orthographic" },
            "eye": v3(proj.cam.eye()),
            "target": v3(proj.cam.target),
        },
        "hits": hits,
    }))
}

/// The face visibly under the brush, or no answer yet while its pick index builds.
pub(crate) fn brush_face(
    app: &SolveApp,
    world: &std::sync::Arc<solidcraft_engine::doc::ModelState>,
    proj: &crate::viewport::Proj,
    pos: Pos2,
    section: &[SectionPlane],
    ctx: &egui::Context,
) -> Option<Option<crate::viewport::Hit>> {
    let (o, d) = proj.ray(pos);
    let input = Input { raw: &Value::Null, pixel: Some(pos), o, d };
    let bounds = crate::viewport::body_bounds(app, world);
    let active = crate::viewport::active_body_names(app);
    let replaced = app.preview.effective_replaced();
    let scopes = crate::viewport::section_scopes(app);
    let hit = face_candidates(app, world, &bounds, &input, &active, replaced, false, Some(ctx))?
        .into_iter()
        .filter(|hit| body_keeps(&scopes, section, &hit.body, o + d * hit.t))
        .min_by(|a, b| a.t.total_cmp(&b.t));
    Some(hit.map(|hit| crate::viewport::Hit::Face { body: hit.body, index: hit.face, point: o + d * hit.t }))
}

/// The nearest face of every pickable body along the ray, nearest first. Bodies the
/// viewport hides, ghosts (unless asked for) or stands in for with a preview are skipped,
/// exactly as the mouse picker skips them.
fn face_candidates(
    app: &SolveApp,
    st: &solidcraft_engine::doc::ModelState,
    bounds: &[(String, solidcraft_engine::geom::Aabb3)],
    input: &Input,
    active_bodies: &Option<crate::viewport::ActiveBodyNames>,
    replaced: &[String],
    include_ghosted: bool,
    feedback: Option<&egui::Context>,
) -> Option<Vec<Cand>> {
    let mut out = Vec::new();
    let wireframe = crate::viewport::uniform_wireframe(app);
    for (i, b) in st.bodies.iter().enumerate() {
        if !crate::viewport::body_shown(app, &b.name) || replaced.contains(&b.name) {
            continue;
        }
        let ghosted = crate::viewport::body_out_of_scope(app, b, active_bodies);
        // Ghost Frame Members lets clicks through a member's faces, as the mouse picker does, and so
        // does an Isolate's wireframe: only its edges are drawn.
        if (ghosted && !include_ghosted)
            || crate::viewport::frame_ghosted(app, b)
            || crate::viewport::wire_faces_absent(app, b, wireframe)
            || crate::viewport::bead_passes_click(app, b)
        {
            continue;
        }
        if let Some((_, bb)) = bounds.get(i) {
            let pad = bb.diagonal() * 1e-6 + 1e-9;
            if crate::viewport::ray_box(input.o, input.d, bb, pad).is_none() {
                continue;
            }
        }
        // A placed part is picked in its own frame, as the mouse picker does: the ray moves
        // there (a rigid move keeps distances along it), so no moved copy of the mesh is made.
        let (m, place) = b.mesh_in_place();
        let Some((lo, ld)) = crate::viewport::local_ray(&place, input.o, input.d) else { continue };
        let index = app.viewport.pick_index.of(&m);
        if crate::viewport::postpone_triangle_scan(feedback, m.triangle_count(), index.is_some()) {
            return None;
        }
        let Some((t, ti)) = crate::pick_index::raycast(index.as_deref(), &m, lo, ld) else { continue };
        let Some((point, normal)) = refine(&m, ti, t, lo, ld, &place) else { continue };
        out.push(Cand { body: b.name.clone(), face: m.tri_face.get(ti).copied().unwrap_or(0) as usize, point, normal, t, ghosted });
    }
    Some(out)
}

/// Face candidates nearest first, those of disabled placements after every enabled one.
fn sort_enabled_first(app: &SolveApp, cands: &mut [Cand]) {
    let off = app.session.disabled_bodies();
    cands.sort_by(|a, b| off.contains(&a.body).cmp(&off.contains(&b.body)).then(a.t.total_cmp(&b.t)));
}

/// The hit point and outward surface normal in world space. A flat face (constant mesh
/// normals) is solved exactly against its plane, so a box picks to the last digit; a curved
/// face keeps the mesh hit (within the display tolerance) and takes its normal interpolated
/// from the mesh's per-vertex surface normals.
fn refine(m: &Mesh, ti: usize, t: f64, lo: Vec3, ld: Vec3, place: &solidcraft_engine::doc::Mat) -> Option<(Vec3, Vec3)> {
    let [a, b, c] = *m.triangles.get(ti)?;
    let (p0, p1, p2) = (m.positions.get(a as usize)?, m.positions.get(b as usize)?, m.positions.get(c as usize)?);
    let lp = lo + ld * t;
    let mesh_normal = || (*p1 - *p0).cross(*p2 - *p0).normalized().or_else(|| (ld * -1.0).normalized());
    let (point_local, n_local) = match (m.normals.get(a as usize), m.normals.get(b as usize), m.normals.get(c as usize)) {
        (Some(na), Some(nb), Some(nc)) if nb.dist(*na) < 1e-6 && nc.dist(*na) < 1e-6 && nc.dist(*nb) < 1e-6 => {
            // Flat: the exact ray-plane intersection, on the face's own plane.
            let n = na.normalized()?;
            let den = n.dot(ld);
            let tp = if den.abs() < 1e-12 { t } else { (n.dot(*p0 - lo) / den).max(0.0) };
            (lo + ld * tp, n)
        }
        (Some(na), Some(nb), Some(nc)) => {
            let (w0, w1, w2) = barycentric(lp, *p0, *p1, *p2);
            let n = (Vec3::new(na.x * w0 + nb.x * w1 + nc.x * w2, na.y * w0 + nb.y * w1 + nc.y * w2, na.z * w0 + nb.z * w1 + nc.z * w2))
                .normalized()
                .or_else(mesh_normal)?;
            (lp, n)
        }
        _ => (lp, mesh_normal()?),
    };
    let point = apply_point(place, point_local);
    let normal = apply_dir(place, point_local, n_local);
    Some((point, normal))
}

/// A placement is rigid, so a direction rides along it as a point difference.
fn apply_dir(place: &solidcraft_engine::doc::Mat, at: Vec3, n: Vec3) -> Vec3 {
    if is_identity(place) {
        return n;
    }
    (apply_point(place, at + n) - apply_point(place, at)).normalized().unwrap_or(n)
}

/// Affine weights of `p` in triangle `a b c`.
fn barycentric(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (f64, f64, f64) {
    let (e0, e1, e2) = (b - a, c - a, p - a);
    let (d00, d01, d11) = (e0.dot(e0), e0.dot(e1), e1.dot(e1));
    let (d20, d21) = (e2.dot(e0), e2.dot(e1));
    let den = d00 * d11 - d01 * d01;
    if !(den.is_finite() && den.abs() > 1e-24) {
        return (1.0, 0.0, 0.0);
    }
    let v = (d11 * d20 - d01 * d21) / den;
    let w = (d00 * d21 - d01 * d20) / den;
    (1.0 - v - w, v, w)
}

/// Whether the section keeps `p`: every plane keeps it (the section hides what lies on the
/// positive side of any of them), within [`SECTION_EPS`].
pub(crate) fn section_keeps(planes: &[SectionPlane], p: Vec3) -> bool {
    planes.iter().all(|c| c.keeps(p, SECTION_EPS))
}

/// Only planes that cut the picked body can hide its faces, edges or vertices.
pub(crate) fn body_keeps(scopes: &solidcraft_engine::SectionScopes, planes: &[SectionPlane], body: &str, p: Vec3) -> bool {
    planes.iter().all(|c| scopes.get(&c.id).is_some_and(|scope| !scope.cuts(body)) || c.keeps(p, SECTION_EPS))
}

/// Where the ray `o + d·t` comes into what the section keeps (inside every plane) ahead of `o`:
/// `t` and the index of the plane it comes in through, where its cut face is.
pub(crate) fn section_entry(planes: &[SectionPlane], o: Vec3, d: Vec3) -> Option<(f64, usize)> {
    let (mut lo, mut hi, mut through) = (f64::NEG_INFINITY, f64::INFINITY, None);
    for (i, c) in planes.iter().enumerate() {
        // n·(o + d·t) <= n·origin: t·dn <= s.
        let (dn, s) = (c.normal.dot(d), c.normal.dot(c.origin - o));
        if dn.abs() < 1e-12 {
            if s < 0.0 {
                return None;
            }
        } else if dn > 0.0 {
            hi = hi.min(s / dn);
        } else if s / dn > lo {
            (lo, through) = (s / dn, Some(i));
        }
    }
    let i = through?;
    (lo > 0.0 && lo < hi).then_some((lo, i))
}

/// The part of the segment from `a` to `b` the section keeps.
pub(crate) fn section_kept_part(planes: &[SectionPlane], a: Vec3, b: Vec3) -> Option<(Vec3, Vec3)> {
    let end = |p: Vec3, q: Vec3| {
        if section_keeps(planes, p) { Some(p) } else { section_entry(planes, p, q - p).filter(|(t, _)| *t < 1.0).map(|(t, _)| p + (q - p) * t) }
    };
    Some((end(a, b)?, end(b, a)?))
}

/// A cut cap under a pick: where, in which body, and the plane it is a cut face of.
pub(crate) struct CapHit {
    pub t: f64,
    pub body: String,
    pub plane: SectionPlane,
}

impl CapHit {
    /// The cap's point on the ray of `input`, which it was found along.
    fn point(&self, input: &Input) -> Vec3 {
        input.o + input.d * self.t
    }
}

/// Whether the section's cut crosses material at the ray (where a cut cap answers): where the
/// ray comes into what the section keeps lies inside a body, told by an odd number of mesh crossings
/// before it. The walk re-raycasts each body past every crossing it finds, bounded per body.
#[allow(clippy::too_many_arguments)]
fn section_cap(
    app: &SolveApp,
    st: &solidcraft_engine::doc::ModelState,
    bounds: &[(String, solidcraft_engine::geom::Aabb3)],
    input: &Input,
    planes: &[SectionPlane],
    first_kept: Option<f64>,
    include_ghosted: bool,
    replaced: &[String],
    active_bodies: &Option<crate::viewport::ActiveBodyNames>,
) -> Option<CapHit> {
    body_cut_at(app, st, bounds, input.o, input.d, planes, include_ghosted, replaced, active_bodies)
        .filter(|cap| cap.t < first_kept.unwrap_or(f64::INFINITY))
}

/// The section plane whose cut face lies under the viewport point `pos` (window points), nearer
/// than any face the section keeps.
pub(crate) fn section_plane_at(app: &SolveApp, pos: Pos2) -> Option<SectionPlane> {
    let proj = crate::viewport::projection(app, app.viewport.rect?);
    cap_at(app, &proj, pos, false).map(|(cap, _)| cap.plane)
}

/// The point of a section's cut face under the viewport point `pos` (window points): where the
/// pointer's ray crosses the section plane inside a body, nearer than any face the section keeps.
/// The mouse picker answers no hit there (the cut face is no face of the body), so what turns the
/// view around the point under the pointer asks here. As for the picker, a body outside the active
/// component (drawn faded) has a cut face too, and the Render workspace's gray canvas has none.
pub(crate) fn section_cap_point(app: &SolveApp, proj: &crate::viewport::Proj, pos: Pos2) -> Option<Vec3> {
    if crate::viewport::off_render_image(app, proj, pos) {
        return None;
    }
    cap_at(app, proj, pos, true).map(|(_, point)| point)
}

/// The cut cap under the viewport point `pos` and its point there, nearer than any face the
/// section keeps. `include_ghosted` counts the bodies outside the active component too.
fn cap_at(app: &SolveApp, proj: &crate::viewport::Proj, pos: Pos2, include_ghosted: bool) -> Option<(CapHit, Vec3)> {
    let section = crate::viewport::section_planes(app);
    let scopes = crate::viewport::section_scopes(app);
    if section.is_empty() {
        return None;
    }
    let (o, d) = proj.ray(pos);
    let raw = Value::Null;
    let input = Input { raw: &raw, pixel: Some(pos), o, d };
    let st = crate::open_meshing::shown_world(app);
    let bounds = crate::viewport::body_bounds(app, &st);
    let active_bodies = crate::viewport::active_body_names(app);
    let replaced = app.preview.effective_replaced();
    let mut cands = face_candidates(app, &st, &bounds, &input, &active_bodies, replaced, include_ghosted, None)?;
    sort_enabled_first(app, &mut cands);
    let first_kept = cands.iter().find(|c| body_keeps(&scopes, &section, &c.body, c.point)).map(|c| c.t);
    let cap = section_cap(app, &st, &bounds, &input, &section, first_kept, include_ghosted, replaced, &active_bodies)?;
    let point = cap.point(&input);
    Some((cap, point))
}

/// The nearest cut face along the ray. A body encloses its own section entry when it has an
/// odd number of mesh crossings before it, from outside the body on: an eye in the part the section
/// takes away has some of them behind it. The walk re-raycasts each body past every crossing
/// it finds, bounded per body; past that bound the body itself says whether the place is in its
/// material. The viewport's picker asks the same, so a cut cap hides what lies behind it there
/// too.
#[allow(clippy::too_many_arguments)]
pub(crate) fn body_cut_at(
    app: &SolveApp,
    st: &solidcraft_engine::doc::ModelState,
    bounds: &[(String, solidcraft_engine::geom::Aabb3)],
    o: Vec3,
    d: Vec3,
    planes: &[SectionPlane],
    include_ghosted: bool,
    replaced: &[String],
    active_bodies: &Option<crate::viewport::ActiveBodyNames>,
) -> Option<CapHit> {
    let mut best = None;
    walk_body_cuts(app, st, bounds, o, d, planes, include_ghosted, replaced, active_bodies, false, |cap| best = Some(cap));
    best
}

/// Visit each body's cap for an all-hit pick. For a nearest pick, visit only successively
/// closer caps and stop at the first one when all bodies share the same cut.
#[allow(clippy::too_many_arguments)]
fn walk_body_cuts(
    app: &SolveApp,
    st: &solidcraft_engine::doc::ModelState,
    bounds: &[(String, solidcraft_engine::geom::Aabb3)],
    o: Vec3,
    d: Vec3,
    planes: &[SectionPlane],
    include_ghosted: bool,
    replaced: &[String],
    active_bodies: &Option<crate::viewport::ActiveBodyNames>,
    all: bool,
    mut visit: impl FnMut(CapHit),
) {
    if planes.is_empty() {
        return;
    }
    let scopes = crate::viewport::section_scopes(app);
    let common = section_entry(planes, o, d);
    if scopes.is_empty() && common.is_none() {
        return;
    }
    let mut nearest = f64::INFINITY;
    let walk_eps = 1e-6 * (1.0 + crate::viewport::scene_radius(app));
    let wireframe = crate::viewport::uniform_wireframe(app);
    for (i, b) in st.bodies.iter().enumerate() {
        if !crate::viewport::body_shown(app, &b.name) || replaced.contains(&b.name) {
            continue;
        }
        if !include_ghosted && crate::viewport::body_out_of_scope(app, b, active_bodies) {
            continue;
        }
        // Ghost Frame Members lets picks through a member, its cut too, as `face_candidates` does;
        // an Isolate's wireframe has no faces to cut.
        if crate::viewport::frame_ghosted(app, b)
            || crate::viewport::wire_faces_absent(app, b, wireframe)
            || crate::viewport::bead_passes_click(app, b)
        {
            continue;
        }
        // A sheet or an open shell has no inside to cut: a ray crossing it once is not within
        // material, so it must not raise a cap that hides what lies behind (#17177).
        if !b.is_closed() {
            continue;
        }
        let cuts = solidcraft_engine::section_for_body(&scopes, planes, &b.name);
        let entry = if scopes.is_empty() { common } else { section_entry(&cuts, o, d) };
        let Some((t_cap, k)) = entry else { continue };
        if !all && nearest <= t_cap {
            continue;
        }
        let mut outside = 0.0f64;
        if let Some((_, bb)) = bounds.get(i) {
            let pad = bb.diagonal() * 1e-6 + 1e-9;
            match crate::viewport::ray_box_span(o, d, bb, pad) {
                Some((t0, t1)) if t0 <= t_cap && t_cap <= t1 => outside = t0.min(0.0),
                // The cut is not in this body's box: it may lie wholly behind the eye.
                _ => continue,
            }
        }
        let (m, place) = b.mesh_in_place();
        let index = app.viewport.pick_index.of(&m);
        let (mut t, mut crossings) = (outside, 0usize);
        while let Some((lo, ld)) = crate::viewport::local_ray(&place, o + d * t, d) {
            let Some((dt, _)) = crate::pick_index::raycast(index.as_deref(), &m, lo, ld) else { break };
            let tt = t + dt;
            if tt >= t_cap - SECTION_EPS {
                break;
            }
            crossings += 1;
            t = tt + walk_eps;
            if crossings > MAX_CROSSINGS {
                break;
            }
        }
        // A body with more walls in front than the walk counts is asked itself, on its exact faces
        // (a mesh body on its triangles).
        let inside = if crossings > MAX_CROSSINGS {
            b.body.classify_point(o + d * t_cap).is_ok_and(|at| at == solidcraft_kernel::PointClass::Inside)
        } else {
            crossings % 2 == 1
        };
        if inside && let Some(&plane) = cuts.get(k) {
            visit(CapHit { t: t_cap, body: b.name.clone(), plane });
            nearest = t_cap;
            if !all && scopes.is_empty() {
                break;
            }
        }
    }
}

/// The edge and vertex nearest the pixel, within `edge_px`, hidden geometry excluded the way
/// the mouse picker excludes it. Rays without a pixel get neither (they have no screen reach).
#[allow(clippy::too_many_arguments)]
fn near_edges(
    app: &SolveApp,
    st: &solidcraft_engine::doc::ModelState,
    bounds: &[(String, solidcraft_engine::geom::Aabb3)],
    proj: &crate::viewport::Proj,
    input: &Input,
    pos: Pos2,
    cover: Option<&Cover>,
    edge_px: f32,
    active_bodies: &Option<crate::viewport::ActiveBodyNames>,
    replaced: &[String],
    include_ghosted: bool,
    wireframe: bool,
    slack: f64,
    section: &[SectionPlane],
) -> (Option<EdgeHit>, Option<VertexHit>) {
    let reach = crate::pick_index::reach(proj, pos, edge_px.max(6.0));
    // Nothing the section hides is drawn, so the mouse picker skips edges and vertices there; a
    // pick must not answer with what the user cannot see (#10704, the same `kept` test
    // `viewport::pick` applies).
    let scopes = crate::viewport::section_scopes(app);
    // `slack` is the body's own: what counts as lying on the face in front depends on how
    // coarsely that body is meshed, never on where the camera stands.
    let mut best_e: Option<EdgeHit> = None;
    let mut best_v: Option<VertexHit> = None;
    for (i, b) in st.bodies.iter().enumerate() {
        if !crate::viewport::body_shown(app, &b.name) || replaced.contains(&b.name) {
            continue;
        }
        if (!include_ghosted && crate::viewport::body_out_of_scope(app, b, active_bodies)) || crate::viewport::bead_passes_click(app, b) {
            continue;
        }
        // A frame member Ghost Frame Members draws see-through: its vertices, not its edges.
        let frame_ghosted = crate::viewport::frame_ghosted(app, b);
        let visible = |p: Vec3, slack: f64| body_keeps(&scopes, section, &b.name, p) && (wireframe || cover.is_none_or(|c| !c.hides(p, slack)));
        let mut body_slack = slack;
        if let Some((_, bb)) = bounds.get(i) {
            if crate::viewport::screen_box(proj, bb, edge_px).is_some_and(|r| !r.contains(pos)) {
                continue;
            }
            body_slack = crate::viewport::pick_slack(bb.diagonal());
        }
        let (m, place) = b.mesh_in_place();
        let Some((lo, ld)) = crate::viewport::local_ray(&place, input.o, input.d) else { continue };
        let moved = !is_identity(&place);
        let at = |p: Vec3| if moved { apply_point(&place, p) } else { p };
        let near = crate::pick_index::segments_near(app.viewport.pick_index.of(&m).as_deref(), &m, lo, ld, reach);
        // The body's running-on table, asked for once per pick: a table the body does not keep
        // (a held body's face sense unknown) is not worked out again for each end (#30729 review).
        let running_on = std::cell::OnceCell::new();
        let mut last_edge = None;
        for (ei, si) in near {
            let Some(e) = m.edges.get(ei) else { continue };
            let pickable = m.edge_pickable(ei);
            if !pickable && !crate::viewport::seam_ends_are_vertices(&m, ei) {
                continue;
            }
            if last_edge != Some(ei) {
                last_edge = Some(ei);
                // Whether an end is a vertex at all reads the body's exact faces: asked only for
                // an end within reach (as hover does).
                for (end, p) in [e.first(), e.last()].into_iter().enumerate() {
                    let Some(v) = p.map(|p| at(*p)) else { continue };
                    if let Some(sp) = proj.to_screen(v) {
                        let dd = sp.distance(pos);
                        if dd <= edge_px + 1.0
                            && visible(v, body_slack)
                            && best_v.as_ref().is_none_or(|x| dd < x.dist_px)
                            && !running_on.get_or_init(|| b.running_on()).at(ei, end)
                        {
                            best_v = Some(VertexHit {
                                body: b.name.clone(),
                                wire: crate::viewport::wire_faces_absent(app, b, wireframe),
                                dist_px: dd,
                                point: v,
                            });
                        }
                    }
                }
            }
            if frame_ghosted || !pickable {
                continue;
            }
            let (Some(p0), Some(p1)) = (e.get(si).map(|p| at(*p)), e.get(si + 1).map(|p| at(*p))) else { continue };
            let (Some(a), Some(c)) = (proj.to_screen(p0), proj.to_screen(p1)) else { continue };
            let dd = crate::viewport::seg_dist(pos, a, c);
            if dd <= edge_px
                && visible(crate::viewport::ray_segment_closest(input.o, input.d, p0, p1), body_slack)
                && best_e.as_ref().is_none_or(|x| dd < x.dist_px)
            {
                let k = seg_param(pos, a, c);
                best_e = Some(EdgeHit {
                    body: b.name.clone(),
                    wire: crate::viewport::wire_faces_absent(app, b, wireframe),
                    index: ei,
                    dist_px: dd,
                    point: p0 + (p1 - p0) * f64::from(k),
                });
            }
        }
    }
    (best_e, best_v)
}

struct EdgeHit {
    /// The body the edge belongs to: a hit reports it only on that body.
    body: String,
    wire: bool,
    index: usize,
    dist_px: f32,
    point: Vec3,
}

struct VertexHit {
    body: String,
    wire: bool,
    dist_px: f32,
    point: Vec3,
}

/// Where on the screen segment `a`–`b` the pixel `p` lies closest, as a 0..1 parameter.
pub(crate) fn seg_param(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_sq();
    if l2 < 1e-9 { 0.0 } else { ((p - a).dot(ab) / l2).clamp(0.0, 1.0) }
}

/// Body world name → outermost placement, walked breadth-first so a shallower placement
/// wins; bounded like the engine's own occurrence expansion.
fn occurrence_map(app: &SolveApp) -> HashMap<String, Placed> {
    let mut out: HashMap<String, Placed> = HashMap::new();
    let mut queue: std::collections::VecDeque<Vec<u64>> = std::collections::VecDeque::from([vec![]]);
    let mut budget = 10_000usize;
    while let Some(path) = queue.pop_front() {
        if budget == 0 {
            break;
        }
        let Ok(children) = app.session.occurrence_children(&path) else { continue };
        for placement in children {
            budget -= 1;
            for b in &placement.bodies {
                out.entry(b.world.clone()).or_insert_with(|| Placed { path: placement.path.clone(), name: placement.name.clone() });
            }
            queue.push_back(placement.path.clone());
        }
    }
    out
}

/// Body name → the component that owns it, by name (the root component names nothing).
fn component_names(app: &SolveApp) -> HashMap<String, String> {
    let doc = &app.session.doc;
    let names: HashMap<u64, String> = doc.components.iter().map(|c| (c.id, c.name.clone())).collect();
    doc.body_components.iter().filter_map(|(body, id)| names.get(id).map(|n| (body.clone(), n.clone()))).collect()
}

fn v3(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn hit_json(
    input: &Input,
    c: &Cand,
    occ: &HashMap<String, Placed>,
    comps: &HashMap<String, String>,
    edge: Option<&EdgeHit>,
    vertex: Option<&VertexHit>,
) -> Value {
    // An edge or vertex is reported only on the body it belongs to.
    let edge = edge.filter(|e| e.body == c.body);
    let vertex = vertex.filter(|v| v.body == c.body);
    let mut j = json!({
        "pixel": input.raw,
        "body": c.body,
        "face": c.face,
        "point": v3(c.point),
        "normal": v3(c.normal),
        "depth": c.t,
    });
    if let Some(p) = occ.get(&c.body) {
        j["occurrence"] = json!(p.path);
        j["occurrence_name"] = json!(p.name);
    }
    if let Some(name) = comps.get(&c.body) {
        j["component"] = json!(name);
    }
    if c.ghosted {
        j["ghosted"] = json!(true);
    }
    if let Some(e) = edge {
        j["edge"] = edge_json(e);
    }
    if let Some(v) = vertex {
        j["vertex"] = vertex_json(v);
    }
    j
}

fn cap_json(input: &Input, cap: &CapHit) -> Value {
    let point = cap.point(input);
    json!({
        "pixel": input.raw, "body": cap.body, "face": null, "section_cap": true, "section_plane": cap.plane.id,
        "point": v3(point), "normal": v3(cap.plane.normal), "depth": cap.t,
    })
}

fn edge_json(e: &EdgeHit) -> Value {
    json!({ "index": e.index, "point": v3(e.point), "distance_px": e.dist_px })
}

fn vertex_json(v: &VertexHit) -> Value {
    json!({ "point": v3(v.point), "distance_px": v.dist_px })
}

fn cloud_json(
    input: &Input,
    h: &solidcraft_engine::point_cloud_pick::CloudPickHit,
    dist_px: Option<f32>,
    sketch_plane: Option<&cad_values::Plane>,
) -> Value {
    let mut j = json!({
        "pixel": input.raw,
        "body": null,
        "face": null,
        "cloud": h.cloud,
        "cloud_name": h.cloud_name,
        "point_index": h.index,
        "point": v3(h.point),
        "depth": h.depth,
    });
    if let Some(px) = dist_px {
        j["distance_px"] = json!(px);
    } else {
        j["distance_mm"] = json!(h.ray_dist);
    }
    solidcraft_engine::point_cloud_pick::add_sketch_projection(&mut j, h.point, sketch_plane);
    j
}

/// Pick visible point-cloud points along `input`, nearest first. For a pixel, uses screen-space
/// distance within `point_px` (or each cloud's dot radius + 2 px, minimum 6 px); for a world ray,
/// uses perpendicular distance within `cloud_radius` mm.
#[allow(clippy::too_many_arguments)]
fn cloud_candidates(
    app: &SolveApp,
    proj: &crate::viewport::Proj,
    input: &Input,
    max_depth: Option<f64>,
    point_px: Option<f32>,
    cloud_radius: f64,
    section: &[SectionPlane],
    all: bool,
) -> Vec<(solidcraft_engine::point_cloud_pick::CloudPickHit, Option<f32>)> {
    if input.pixel.is_some() && point_px.is_some_and(|p| p <= 0.0) {
        return Vec::new();
    }
    if input.pixel.is_none() && cloud_radius <= 0.0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    // Every cloud is searched to the same depth: the nearest across clouds is chosen after.
    for raw_cloud in solidcraft_engine::view::shown_point_clouds(&app.session) {
        if raw_cloud.is_empty() {
            continue;
        }
        let playing = |k: usize| app.tree.cloud_panel.as_ref().and_then(|p| p.playing(raw_cloud.id, k));
        let cloud = crate::point_clouds::as_drawn(raw_cloud, playing);
        let index = app.viewport.cloud_pick_index.of(raw_cloud.points.values());
        let hit = match input.pixel {
            Some(pos) => {
                let px = point_px.unwrap_or_else(|| ((cloud.point_size as f32) * 0.5 + 2.0).max(6.0));
                let (a, b) = crate::pick_index::reach(proj, pos, px);
                solidcraft_engine::point_cloud_pick::pick_cloud_screen(&cloud, index.as_deref(), input.o, input.d, a, b, max_depth, section, |w| {
                    proj.to_screen(w).map(|sp| sp.distance(pos)).filter(|d| *d <= px)
                })
                .map(|(h, dpx)| (h, Some(dpx)))
            }
            None => {
                solidcraft_engine::point_cloud_pick::pick_cloud_ray(&cloud, index.as_deref(), input.o, input.d, cloud_radius, 0.0, max_depth, section)
                    .map(|h| (h, None))
            }
        };
        if let Some(h) = hit {
            out.push(h);
        }
    }
    out.sort_by(|a, b| a.0.depth.total_cmp(&b.0.depth));
    if !all {
        out.truncate(1);
    }
    out
}

#[cfg(test)]
#[path = "view_pick_tests.rs"]
mod tests;
