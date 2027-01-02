//! A bounded renderer for library pictures. Work on definitions in their placement
//! frames: an assembly thumbnail does not need thousands of transformed B-reps.
use super::*;
use cad_geom::simplify::preview::{Facets, reduced};
use solidcraft_doc::{WorldNames, apply_point, apply_vector};
use std::collections::HashMap;

const SHOWN_BODIES: usize = 96;
const PLACED_LIMIT: usize = 32_768;
const INPUT_LIMIT: usize = 8_000_000;
const DRAW_TRIANGLES: usize = 96_000;

/// Draw an oversized design on the library worker.
pub fn library_picture(s: &Session, fits: impl FnOnce(&Scene, &Camera) -> bool) -> Option<Picture> {
    if !s.pending_moves.is_empty() || !s.drag_moves().is_empty() {
        return None;
    }
    let state = s.model.state();
    let owners = s.doc.model_body_components(&state);
    let mut definitions = HashMap::<u64, Vec<usize>>::new();
    for (body, owner) in owners.into_iter().enumerate() {
        definitions.entry(owner).or_default().push(body);
    }
    let names = WorldNames::new(&s.doc, &state);
    let mut candidates = Vec::new();
    let mut visited = 0;
    for (component, path, placement) in s.doc.placements() {
        if !s.occurrence_visible(&path) {
            continue;
        }
        for &key in definitions.get(&component).into_iter().flatten() {
            let body = state.bodies.get(key)?;
            visited += 1;
            if visited > PLACED_LIMIT {
                return None;
            }
            let name = names.name(&body.name, component, &path);
            let shown = s.display_opacity(&name) as f32;
            if !s.body_visible(&name) || shown <= 0.0 {
                continue;
            }
            let bounds = body.outline_bounds();
            if !bounds.is_empty() && bounds.diagonal().is_finite() {
                candidates.push((bounds.diagonal(), key, s.doc.placed_body_frame(body, &placement), bounds, shown));
            }
        }
    }
    // Keep the largest visible pieces, in stable order for equally sized instances.
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    if candidates.len() > SHOWN_BODIES {
        // A pattern can have hundreds of equally large copies. Spread the remaining
        // places across that run so the thumbnail includes both ends of the pattern.
        let cutoff = candidates[SHOWN_BODIES - 1].0;
        let first = candidates.partition_point(|c| c.0 > cutoff);
        let end = candidates.partition_point(|c| c.0 >= cutoff);
        let slots = SHOWN_BODIES - first;
        for slot in 0..slots {
            let sample = first + slot * (end - first - 1) / (slots - 1).max(1);
            candidates[first + slot] = candidates[sample];
        }
        candidates.truncate(SHOWN_BODIES);
    }
    let count = candidates.len();
    // Reserve each placement its own share. A detailed first part must not starve
    // later copies. Reduce a definition once, before placing any of its copies.
    let allowance = DRAW_TRIANGLES / count.max(1);
    let mut prepared = HashMap::<usize, Option<Mesh>>::new();
    let mut input = 0usize;
    let mut meshes = Vec::new();
    for (_, key, frame, bounds, shown) in candidates {
        let body = state.bodies.get(key)?;
        let cached = prepared.entry(key).or_insert_with(|| {
            let held;
            let coarse;
            let facets = if let Some((points, triangles)) = body.body.triangle_mesh() {
                Facets::new(points, triangles)
            } else if let Some(mesh) = body.cached_mesh() {
                held = mesh;
                Facets::from_mesh(&held)
            } else {
                let mut budget = 262_144.min(INPUT_LIMIT - input);
                let mesh = solidcraft_kernel::native_preview_mesh(&body.body, 1, &mut budget).ok()?;
                coarse = mesh;
                Facets::from_mesh(&coarse)
            };
            let next = input.checked_add(facets.input_size()).filter(|n| *n <= INPUT_LIMIT)?;
            input = next;
            reduced(facets, bounds.min, bounds.diagonal(), allowance)
        });
        let Some(mut mesh) = cached.clone() else { continue };
        for point in &mut mesh.positions {
            *point = apply_point(&frame, *point);
        }
        for normal in &mut mesh.normals {
            *normal = apply_vector(&frame, *normal);
        }
        if mesh.triangle_count() > 0 {
            let color = s.doc.body_color(body).map_or(crate::view::colors::BODY, |rgb| {
                let [r, g, b] = rgb.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
                Rgb(r, g, b)
            });
            let mut item = SceneMesh::solid(Arc::new(mesh), color);
            item.closed = body.is_closed();
            item.opacity = s.doc.model_body_opacity(body) as f32;
            item.shown = shown;
            meshes.push(item);
        }
    }
    render_meshes(meshes, fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cold_solid_yields_preview_triangles_without_building_its_full_edit_mesh() {
        let mut session = Session::default();
        session.execute("solid.box", &serde_json::json!({"length": 10, "width": 20, "height": 30})).unwrap();
        let state = session.model.state();
        let body = &state.bodies[0];
        assert!(body.cached_mesh().is_none());
        let mut triangles = 0;
        library_picture(&session, |scene, _| {
            triangles = scene.meshes.iter().map(|item| item.mesh.triangle_count()).sum::<usize>();
            false
        });
        assert!((1..=DRAW_TRIANGLES).contains(&triangles));
        assert!(body.cached_mesh().is_none());
    }

    /// A design of many plain bodies keeps every one of them: only the reduced picture leaves some out.
    #[test]
    fn many_plain_bodies_are_not_reduced() {
        let mut session = Session::default();
        for k in 0..120 {
            let size = serde_json::json!({"corner": [10 * k, 0, 0], "length": 5, "width": 5, "height": 5, "body_name": format!("B{k}")});
            session.execute("solid.box", &size).unwrap();
        }
        let picture = super::super::library_picture(&session, 120, |_, _| panic!("expected a full picture")).unwrap();
        let full = super::super::render(&session).unwrap();
        assert!(picture.rgba == full.rgba && picture.shadow == full.shadow);
    }

    #[test]
    fn hidden_bodies_in_an_already_placed_design_do_not_count_toward_the_visible_limit() {
        let mut session = Session::default();
        session.execute("solid.box", &serde_json::json!({"length":5,"width":5,"height":5,"body_name":"Box"})).unwrap();
        let pattern = serde_json::json!({"bodies":["Box"],"dir1":[1,0,0],"count1":41,"spacing1":10,"dir2":[0,1,0],"count2":25,"spacing2":10});
        session.execute("solid.pattern.rectangular", &pattern).unwrap();
        session.execute("browser.visibility", &serde_json::json!({"items":["Box"],"visible":false})).unwrap();
        let placed = session.cached_world_state().unwrap().bodies.len();
        assert_eq!(placed, 1025);
        let picture = super::super::library_picture(&session, placed, |_, _| panic!("only 1024 visible bodies")).unwrap();
        let full = super::super::render(&session).unwrap();
        assert!(picture.rgba == full.rgba && picture.shadow == full.shadow);
    }
}
