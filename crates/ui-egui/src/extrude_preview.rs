//! Straight extrusion feedback from existing display triangles, without a scratch design.
use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

use cad_values::{Seg2, Vec3};
use serde_json::Value;
use solidcraft_engine::{Sel, doc::Document, geom::Aabb3};

use crate::{
    SolveApp,
    gpu::GpuScene,
    preview::{Built, Colors},
};

#[derive(Default)]
pub(crate) struct StraightPreview {
    cached: Option<Cached>,
}

struct Cached {
    document: Arc<Document>,
    revision: u64,
    inputs: Vec<Sel>,
    surfaces: Vec<Surface>,
    bounds: Aabb3,
}
struct Surface {
    normal: Vec3,
    triangles: Vec<[Vec3; 3]>,
    edges: Vec<[Vec3; 2]>,
    /// Per edge: whether its start is a corner of the outline, where the walls meet at an edge
    /// of their own (a line is drawn up it), and the wall's normal at its start and end.
    sides: Vec<(bool, [Vec3; 2])>,
}

impl StraightPreview {
    pub(crate) fn clear(&mut self) {
        self.cached = None;
    }
    pub(crate) fn compute(&mut self, app: &SolveApp, commands: &[(String, Value)], colors: Colors) -> Option<Result<Built, String>> {
        let [(id, params)] = commands else { return None };
        let params = match id.as_str() {
            "solid.extrude" => params,
            "timeline.redefine" if params.get("command").and_then(Value::as_str) == Some("solid.extrude") => params.get("params")?,
            _ => return None,
        };
        // A newly opened STEP is now a component. Its single identity placement
        // has the same authoring coordinates; other placements keep Engine preview.
        if app.session.active_component != 0 || app.session.active_occurrence_path.is_some() {
            let path = app.session.active_occurrence_path.as_ref()?;
            let placed = app.session.occurrence_placement(path).ok()?;
            if path.len() != 1
                || placed.component != app.session.active_component
                || placed.world != solidcraft_engine::doc::IDENTITY
                || app.session.doc.occurrences.iter().filter(|o| o.component == placed.component).count() != 1
            {
                return None;
            }
        }
        if app.session.doc.units != "mm"
            || ["distance2", "start_offset", "from", "to", "to_offset", "to2", "to_offset2", "through_all2", "thin", "to_next"]
                .iter()
                .any(|key| params.get(*key).is_some())
            || params.get("through_all").and_then(Value::as_bool) == Some(true)
        {
            return None;
        }
        let direction = params.get("direction").and_then(Value::as_str).unwrap_or("positive");
        if !matches!(direction, "positive" | "negative") {
            return None;
        }
        if let Some(taper) = params.get("taper") {
            let expression = taper.as_str().map(str::to_owned).unwrap_or_else(|| taper.to_string());
            if app.session.doc.eval(&expression, solidcraft_engine::doc::expr::Kind::Angle).ok()?.abs() > 1e-12 {
                return None;
            }
        }
        let distance = params.get("distance")?;
        let expression = distance.as_str().map(str::to_owned).unwrap_or_else(|| distance.to_string());
        let mut distance = app.session.doc.eval(&expression, solidcraft_engine::doc::expr::Kind::Length).ok()?;
        if direction == "negative" {
            distance = -distance;
        }
        if !distance.is_finite() || distance.abs() > 1e6 {
            return None;
        }
        // New Component builds the same material as New Body.
        let operation = params.get("operation").and_then(Value::as_str).unwrap_or("new");
        let operation = if solidcraft_engine::doc::Operation::names_new_component(operation) { "new" } else { operation };
        if !matches!(operation, "new" | "join" | "cut" | "intersect") {
            return None;
        }
        let inputs = &app.dialog.as_ref()?.inputs.first()?.items;
        if inputs.is_empty() || inputs.len() > 1024 {
            return None;
        }
        // Zero makes no extrusion. Say so now rather than building the scratch design only
        // for the kernel to refuse it: that wait was a visible lag (#3254).
        if distance.abs() < 1e-9 {
            return Some(Err(solidcraft_engine::kernel::KernelError::Invalid("extrude distance is zero".into()).to_string()));
        }
        if self
            .cached
            .as_ref()
            .is_none_or(|cache| cache.revision != app.session.revision || !Arc::ptr_eq(&cache.document, &app.session.doc) || cache.inputs != *inputs)
        {
            self.cached = prepare(app, inputs);
        }
        let cache = self.cached.as_ref()?;
        let mut scene = GpuScene::default();
        let mut bounds = cache.bounds;
        let (color, cut_edge) = if operation == "cut" {
            (colors.removed, [colors.removed[0], colors.removed[1], colors.removed[2], 255])
        } else if operation == "intersect" {
            ([colors.added[0], colors.added[1], colors.added[2], colors.removed[3]], colors.edge)
        } else {
            (colors.added, colors.edge)
        };
        let color = scene.color(color);
        let cut_edge = scene.color(cut_edge);
        let triangle = |scene: &mut GpuScene, points: [Vec3; 3], normal: Vec3| {
            // Removed material the preference leaves fully transparent: only the cut's outline.
            if operation == "cut" && !colors.cut_tint {
                return;
            }
            for point in points {
                if matches!(operation, "cut" | "intersect") {
                    scene.xray_tri(point.to_f32(), normal.to_f32(), color);
                } else {
                    scene.tri(point.to_f32(), normal.to_f32(), color);
                }
            }
        };
        for surface in &cache.surfaces {
            let shift = surface.normal * distance;
            let (low, high) = if distance > 0. { (Vec3::ZERO, shift) } else { (shift, Vec3::ZERO) };
            for &[a, b, c] in &surface.triangles {
                triangle(&mut scene, [a + low, c + low, b + low], -surface.normal);
                triangle(&mut scene, [a + high, b + high, c + high], surface.normal);
                for point in [a + low, b + low, c + low, a + high, b + high, c + high] {
                    bounds.add(point);
                }
            }
            let edge_color = if operation == "cut" { cut_edge } else { scene.color(colors.edge) };
            for (&[a, b], &(corner, [na, nb])) in surface.edges.iter().zip(&surface.sides) {
                for (points, normals) in [([a + low, b + low, b + high], [na, nb, nb]), ([a + low, b + high, a + high], [na, nb, na])] {
                    for (point, normal) in points.into_iter().zip(normals) {
                        if matches!(operation, "cut" | "intersect") {
                            scene.xray_tri(point.to_f32(), normal.to_f32(), color);
                        } else {
                            scene.tri(point.to_f32(), normal.to_f32(), color);
                        }
                    }
                }
                let up = corner.then_some((a + low, a + high));
                for (a, b) in [(a + low, b + low), (a + high, b + high)].into_iter().chain(up) {
                    scene.line(a.to_f32(), b.to_f32(), edge_color, 1.3, operation != "join");
                }
            }
        }
        Some(Ok(Built {
            interaction: None,
            scene,
            sketches: Vec::new(),
            applied: None,
            stopped: None,
            mirror_meets: None,
            points: Vec::new(),
            placed: None,
            centrelines: Vec::new(),
            routes: None,
            evaluated: None,
            report: None,
            tapered: Vec::new(),
            grown: None,
            flange_corners: Vec::new(),
            flange_faces: Vec::new(),
            plates: Vec::new(),
            members: Vec::new(),
            replaced: Vec::new(),
            outlines: Vec::new(),
            error: crate::preview::extrusion_target_error(&app.session, commands, &app.session.model.state()),
            warning: None,
            bounds,
            layer: None,
            joints: Vec::new(),
            plugin_view: None,
        }))
    }
}

fn prepare(app: &SolveApp, inputs: &[Sel]) -> Option<Cached> {
    let state = crate::open_meshing::session_world(&app.session);
    let mut surfaces = Vec::new();
    let mut budget = 65_536usize;
    if inputs.iter().all(|input| matches!(input, Sel::Profile { .. })) {
        let Sel::Profile { sketch: owner, .. } = inputs.first()? else { return None };
        if inputs.iter().any(|input| !matches!(input,Sel::Profile {sketch,..} if sketch==owner)) {
            return None;
        }
        for input in inputs {
            let Sel::Profile { sketch, index } = input else { return None };
            let sketch = state.sketch(*sketch)?;
            let region = &sketch.profiles.get(*index)?.region;
            let loops = std::iter::once(&region.outer).chain(&region.holes);
            if loops.clone().flat_map(|loop_| &loop_.segs).any(|segment| !matches!(segment, Seg2::Line { .. })) {
                return None;
            }
            let triangles = crate::sketch_display::fill_triangles(region, &mut budget)
                .into_iter()
                .map(|triangle| triangle.map(|point| sketch.plane.to_world(point)))
                .collect::<Vec<_>>();
            if triangles.is_empty() {
                return None;
            }
            let edges: Vec<[Vec3; 2]> = std::iter::once((&region.outer, true))
                .chain(region.holes.iter().map(|hole| (hole, false)))
                .flat_map(|(loop_, outer)| {
                    let reverse = (loop_.signed_area() > 0.) != outer;
                    loop_.segs.iter().map(move |segment| {
                        let pair = [sketch.plane.to_world(segment.start()), sketch.plane.to_world(segment.end())];
                        if reverse { [pair[1], pair[0]] } else { pair }
                    })
                })
                .collect();
            // Profiles of lines only: every end is a corner.
            let sides = walls(&edges, sketch.plane.normal(), &|_| true)?;
            surfaces.push(Surface { normal: sketch.plane.normal(), triangles, edges, sides });
        }
    } else if inputs.iter().all(|input| matches!(input, Sel::Face { .. })) {
        let mut vertices: HashMap<usize, (Vec<Vec3>, f64)> = HashMap::new();
        // One pass over each selected body's triangles, rather than one full scan per pick.
        for body in &state.bodies {
            let mut selected = HashMap::new();
            for input in inputs {
                if let Sel::Face { body: name, index, point } = input
                    && name == &body.name
                {
                    let face = u32::try_from(*index).ok()?;
                    if selected.contains_key(&face) {
                        return None;
                    }
                    let normal = body.body.planar_face(*index)?.normal();
                    selected.insert(face, (surfaces.len(), *point));
                    surfaces.push(Surface { normal, triangles: Vec::new(), edges: Vec::new(), sides: Vec::new() });
                }
            }
            if selected.is_empty() {
                continue;
            }
            let mesh = body.mesh();
            for (triangle, face) in mesh.triangles.iter().zip(&mesh.tri_face) {
                if let Some((index, _)) = selected.get(face) {
                    budget = budget.checked_sub(1)?;
                    let mut points = mesh.tri(triangle)?;
                    let surface = surfaces.get_mut(*index)?;
                    if (points[1] - points[0]).cross(points[2] - points[0]).dot(surface.normal) < 0. {
                        points.swap(1, 2);
                    }
                    surface.triangles.push(points);
                }
            }
            // The ends of the face's own edges: an outline turns at a corner only there, never
            // between the points a curved edge is drawn with.
            for (face, (index, _)) in &selected {
                let ends: Vec<Vec3> = mesh
                    .edges
                    .iter()
                    .zip(&mesh.edge_faces)
                    .filter(|(_, faces)| faces.contains(face))
                    .flat_map(|(points, _)| [points.first().copied(), points.last().copied()])
                    .flatten()
                    .collect();
                vertices.insert(*index, (ends, (mesh.bounds().diagonal() * 1e-9).max(1e-9)));
            }
            // The command resolves picks by their point. A stale display face index
            // must fall back rather than previewing a different face.
            let tolerance = (mesh.bounds().diagonal() * 1e-8).max(1e-8);
            for (index, point) in selected.values() {
                if !surfaces.get(*index)?.triangles.iter().any(|triangle| crate::dialogs::point_tri_dist(*point, *triangle) < tolerance) {
                    return None;
                }
            }
        }
        if surfaces.len() != inputs.len() {
            return None;
        }
        for surface in &mut surfaces {
            let key = |point: Vec3| [point.x, point.y, point.z].map(|coordinate| if coordinate == 0. { 0 } else { coordinate.to_bits() });
            let mut edges = HashMap::new();
            for &[a, b, c] in &surface.triangles {
                for (a, b) in [(a, b), (b, c), (c, a)] {
                    let (ka, kb) = (key(a), key(b));
                    let entry = edges.entry(if ka < kb { (ka, kb) } else { (kb, ka) });
                    match entry {
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            entry.insert(Some([a, b]));
                        }
                        std::collections::hash_map::Entry::Occupied(mut entry) => {
                            entry.get().as_ref()?;
                            entry.insert(None);
                        }
                    }
                }
            }
            surface.edges = edges.into_values().flatten().collect();
            if surface.triangles.is_empty() || surface.edges.is_empty() {
                return None;
            }
        }
        for (index, surface) in surfaces.iter_mut().enumerate() {
            let (ends, tolerance) = vertices.remove(&index).unwrap_or_default();
            // A face whose edges the mesh doesn't list: every point may be a corner, as before.
            let vertex = |p: Vec3| ends.is_empty() || ends.iter().any(|e| e.dist(p) <= tolerance);
            surface.sides = walls(&surface.edges, surface.normal, &vertex)?;
        }
    } else {
        return None;
    }
    let bounds = crate::preview::state_bounds(&state);
    Some(Cached { document: app.session.doc.clone(), revision: app.session.revision, inputs: inputs.to_vec(), surfaces, bounds })
}

/// The walls an outline sweeps: per edge (in `edges`' order), whether its start is a corner
/// and the wall's normal at its start and end. A point turns the outline at a corner only
/// where `vertex` says an edge of the face ends there, and only by more than the points of the
/// curves on either side turn it (a circle drawn in two halves meets itself smoothly). Between
/// two smooth pieces the wall's normal is their mean, so a round wall shades round. `None`
/// when an edge has no length.
fn walls(edges: &[[Vec3; 2]], normal: Vec3, vertex: &dyn Fn(Vec3) -> bool) -> Option<Vec<(bool, [Vec3; 2])>> {
    let key = |point: Vec3| [point.x, point.y, point.z].map(|coordinate| if coordinate == 0. { 0 } else { coordinate.to_bits() });
    let starts: HashMap<_, usize> = edges.iter().enumerate().map(|(i, e)| (key(e[0]), i)).collect();
    let next = |i: usize| edges.get(i).and_then(|e| starts.get(&key(e[1])).copied());
    let mut prev = vec![None; edges.len()];
    for i in 0..edges.len() {
        if let Some(j) = next(i)
            && let Some(slot) = prev.get_mut(j)
        {
            *slot = Some(i);
        }
    }
    let dirs: Vec<Vec3> = edges.iter().map(|e| (e[1] - e[0]).normalized()).collect::<Option<_>>()?;
    let outward: Vec<Vec3> = dirs.iter().map(|d| d.cross(normal).normalized()).collect::<Option<_>>()?;
    // The turn at the start of edge `i`.
    let turn = |i: usize| -> Option<f64> {
        let p = prev.get(i).copied().flatten()?;
        Some(dirs.get(p)?.dot(*dirs.get(i)?).clamp(-1.0, 1.0).det_acos())
    };
    let corner: Vec<bool> = (0..edges.len())
        .map(|i| {
            let (Some(a), Some(t)) = (edges.get(i).map(|e| e[0]), turn(i)) else { return true };
            if !vertex(a) {
                return false;
            }
            // How far the curves on either side turn between their own points.
            let before = prev.get(i).copied().flatten().filter(|p| edges.get(*p).is_some_and(|e| !vertex(e[0]))).and_then(turn).unwrap_or(0.0);
            let after = next(i).filter(|n| edges.get(*n).is_some_and(|e| !vertex(e[0]))).and_then(turn).unwrap_or(0.0);
            t > 1.25 * before.max(after) + 1e-2
        })
        .collect();
    let mean = |a: Vec3, b: Option<&Vec3>| b.and_then(|b| (a + *b).normalized()).unwrap_or(a);
    let smooth = |i: usize| corner.get(i).is_some_and(|c| !c);
    (0..edges.len())
        .map(|i| {
            let own = *outward.get(i)?;
            let at_start = match prev.get(i).copied().flatten() {
                Some(p) if smooth(i) => mean(own, outward.get(p)),
                _ => own,
            };
            let at_end = match next(i) {
                Some(n) if smooth(n) => mean(own, outward.get(n)),
                _ => own,
            };
            Some((!smooth(i), [at_start, at_end]))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dialogs::Kind, scenario::Harness};
    use serde_json::json;

    fn mesh_volume(scene: &GpuScene) -> f64 {
        scene
            .tris
            .as_chunks::<{ crate::gpu::TRI_SIZE * 3 }>()
            .0
            .iter()
            .map(|triangle| {
                let points: Vec<_> = triangle
                    .as_chunks::<{ crate::gpu::TRI_SIZE }>()
                    .0
                    .iter()
                    .map(|vertex| {
                        let numbers: Vec<_> =
                            vertex.get(..12).unwrap().as_chunks::<4>().0.iter().map(|bytes| f32::from_le_bytes(*bytes) as f64).collect();
                        Vec3::new(numbers[0], numbers[1], numbers[2])
                    })
                    .collect();
                points[0].dot(points[1].cross(points[2])) / 6.
            })
            .sum()
    }
    #[test]
    fn face_mesh_feedback_reuses_cap_and_handles_both_distance_signs() {
        let mut harness = Harness::new();
        harness.app.run("solid.box", json!({"length":4,"width":3,"height":5,"body_name":"Stock"})).unwrap();
        let state = harness.app.session.world_state().unwrap();
        let face = state
            .body("Stock")
            .unwrap()
            .body
            .faces(0.001)
            .unwrap()
            .into_iter()
            .find(|face| face.plane_normal.is_some_and(|normal| normal.z > 0.99))
            .unwrap();
        harness.app.session.selection = vec![Sel::Face { body: "Stock".into(), index: face.index, point: face.centroid }];
        harness.app.start("solid.extrude");
        let original = harness.app.session.doc.clone();
        let undo = harness.app.session.undo.len();
        let mut preview = StraightPreview::default();
        let colors = Colors::from_tokens(&solidcraft_theme::Tokens::get());
        let mut pointer = None;
        for distance in [2.0_f64, -2., 3.] {
            if let Kind::Extrude { distance: value, operation, auto_op, .. } = &mut harness.app.dialog.as_mut().unwrap().kind {
                *value = distance.to_string();
                *operation = 0;
                *auto_op = false;
            }
            let commands = crate::dialogs::apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
            let scene = preview.compute(&harness.app, &commands, colors).unwrap().unwrap();
            assert!((mesh_volume(&scene.scene) - 12. * distance.abs()).abs() < 1e-5);
            let current = preview.cached.as_ref().unwrap().surfaces[0].triangles.as_ptr();
            if let Some(pointer) = pointer {
                assert_eq!(pointer, current);
            } else {
                pointer = Some(current);
            }
        }
        assert!(Arc::ptr_eq(&original, &harness.app.session.doc));
        assert_eq!(harness.app.session.undo.len(), undo);
        harness.app.run("solid.box", json!({"length":1,"width":1,"height":1,"corner":[30,0,0]})).unwrap();
        let commands = crate::dialogs::apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
        preview.compute(&harness.app, &commands, colors).unwrap().unwrap();
        assert!(Arc::ptr_eq(&preview.cached.as_ref().unwrap().document, &harness.app.session.doc));
        assert!(!Arc::ptr_eq(&original, &preview.cached.as_ref().unwrap().document));
        if let Sel::Face { point, .. } = &mut harness.app.dialog.as_mut().unwrap().inputs[0].items[0] {
            *point = Vec3::new(100., 100., 100.);
        }
        let commands = crate::dialogs::apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
        assert!(preview.compute(&harness.app, &commands, colors).is_none());
        let mut commands = crate::dialogs::apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
        commands[0].1["through_all"] = json!(true);
        assert!(preview.compute(&harness.app, &commands, colors).is_none());
        commands[0].1 = json!({"distance":2,"taper":"3deg"});
        assert!(preview.compute(&harness.app, &commands, colors).is_none());
    }
    /// Lines the feedback draws straight up the walls (along +z), under or over the model.
    fn upright_lines(scene: &GpuScene) -> usize {
        [&scene.lines, &scene.overlay]
            .into_iter()
            .flat_map(|lines| lines.as_chunks::<{ crate::gpu::LINE_SIZE }>().0)
            .filter(|line| {
                let v: Vec<f32> = line.as_chunks::<4>().0.iter().take(6).map(|bytes| f32::from_le_bytes(*bytes)).collect();
                (v[0] - v[3]).abs() < 1e-4 && (v[1] - v[4]).abs() < 1e-4 && (v[2] - v[5]).abs() > 1e-3
            })
            .count()
    }

    /// A face with round edges is swept into round walls: no line up the wall at each point the
    /// circle is drawn with, and normals that turn with the wall (the Bolted Flange's face looked
    /// like a polygon while extruding, 2026-10-29). A box's face keeps a line up each corner.
    #[test]
    fn face_feedback_draws_lines_up_corners_only() {
        for (shape, corners) in [("solid.cylinder", 0), ("solid.box", 4)] {
            let mut harness = Harness::new();
            let params = if shape == "solid.cylinder" {
                json!({"radius": 20, "height": 5, "body_name": "Stock"})
            } else {
                json!({"length": 4, "width": 3, "height": 5, "body_name": "Stock"})
            };
            harness.app.run(shape, params).unwrap();
            let state = harness.app.session.world_state().unwrap();
            let face = state
                .body("Stock")
                .unwrap()
                .body
                .faces(0.001)
                .unwrap()
                .into_iter()
                .find(|face| face.plane_normal.is_some_and(|normal| normal.z > 0.99))
                .unwrap();
            harness.app.session.selection = vec![Sel::Face { body: "Stock".into(), index: face.index, point: face.centroid }];
            harness.app.start("solid.extrude");
            if let Kind::Extrude { distance, operation, auto_op, .. } = &mut harness.app.dialog.as_mut().unwrap().kind {
                *distance = "2".into();
                *operation = 0;
                *auto_op = false;
            }
            let commands = crate::dialogs::apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
            let mut preview = StraightPreview::default();
            let built = preview.compute(&harness.app, &commands, Colors::from_tokens(&solidcraft_theme::Tokens::get())).unwrap().unwrap();
            assert_eq!(upright_lines(&built.scene), corners, "{shape}");
            if shape == "solid.cylinder" {
                // Each wall vertex's normal points away from the axis.
                let surface = &preview.cached.as_ref().unwrap().surfaces[0];
                for (edge, (_, normals)) in surface.edges.iter().zip(&surface.sides) {
                    for (point, normal) in edge.iter().zip(normals) {
                        let radial = Vec3::new(point.x, point.y, 0.0).normalized().unwrap();
                        assert!(normal.dot(radial) > 0.999, "{point:?}: {normal:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn side_face_preview_and_value_arrow_follow_the_selected_normal() {
        let mut harness = Harness::new();
        harness.app.run("solid.box", json!({"length":4,"width":3,"height":5,"body_name":"Stock"})).unwrap();
        harness.app.run("solid.move", json!({"bodies":["Stock"],"axis":[0,1,0],"angle":"30 deg"})).unwrap();
        let state = harness.app.session.world_state().unwrap();
        let base_bounds = state.body("Stock").unwrap().mesh().bounds();
        let face = state
            .body("Stock")
            .unwrap()
            .body
            .faces(0.001)
            .unwrap()
            .into_iter()
            .find(|face| face.plane_normal.is_some_and(|normal| normal.x > 0.8 && normal.z.abs() > 0.2))
            .unwrap();
        let normal = face.plane_normal.unwrap();
        harness.app.session.selection = vec![Sel::Face { body: "Stock".into(), index: face.index, point: face.centroid }];
        harness.app.start("solid.extrude");
        let dialog = harness.app.dialog.as_mut().unwrap();
        if let Kind::Extrude { distance, operation, auto_op, .. } = &mut dialog.kind {
            *distance = "2 mm".into();
            *operation = 0;
            *auto_op = false;
        }
        let (_, arrow) = crate::canvas::anchor(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
        assert!((arrow.unwrap() - normal).len() < 1e-8);
        let commands = crate::dialogs::apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
        let scene =
            StraightPreview::default().compute(&harness.app, &commands, Colors::from_tokens(&solidcraft_theme::Tokens::get())).unwrap().unwrap();
        let bounds = scene.bounds;
        assert!((bounds.max.x - (base_bounds.max.x + normal.x * 2.0)).abs() < 1e-5, "{bounds:?}");
    }
    #[test]
    fn identity_component_feedback_skips_moved_and_repeated_placements() {
        let mut h = Harness::new();
        let made = h.app.run("component.create", json!({"name":"Imported part","grounded":false})).unwrap();
        h.app.run("solid.box", json!({"length":4,"width":3,"height":5,"body_name":"Stock"})).unwrap();
        let world = h.app.session.world_state().unwrap();
        let face =
            world.body("Stock").unwrap().body.faces(0.001).unwrap().into_iter().find(|face| face.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap();
        h.app.session.selection = vec![Sel::Face { body: "Stock".into(), index: face.index, point: face.centroid }];
        h.app.start("solid.extrude");
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let colors = Colors::from_tokens(&solidcraft_theme::Tokens::get());
        let mut preview = StraightPreview::default();
        assert!(preview.compute(&h.app, &commands, colors).unwrap().is_ok());
        h.app.run("occurrence.move", json!({"occurrence":made["occurrence"],"translate":[20,0,0]})).unwrap();
        assert!(preview.compute(&h.app, &commands, colors).is_none());
        h.app.run("occurrence.move", json!({"occurrence":made["occurrence"],"translate":[-20,0,0]})).unwrap();
        h.app.run("occurrence.copy", json!({"component":made["component"],"translate":[30,0,0]})).unwrap();
        assert!(preview.compute(&h.app, &commands, colors).is_none());
    }

    /// Made on the window's thread at each pick, the feedback reads the box around the whole
    /// design and makes no mesh of a placed part for it: a moved copy of the part's every
    /// triangle, one for each placement.
    #[test]
    fn a_pick_makes_no_mesh_of_the_placed_parts() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":4,"width":3,"height":5,"body_name":"Stock"})).unwrap();
        let pin = h.app.run("component.create", json!({"name":"Pin","grounded":false})).unwrap()["component"].clone();
        h.app.run("solid.box", json!({"length":4,"width":4,"height":4,"corner":[20,0,0],"body_name":"Pin"})).unwrap();
        h.app.run("component.activate", json!({"component":"root"})).unwrap();
        for i in 1..4 {
            h.app.run("occurrence.copy", json!({"component":pin,"translate":[0, 30 * i, 0]})).unwrap();
        }
        let world = h.app.session.world_state().unwrap();
        let face =
            world.body("Stock").unwrap().body.faces(0.001).unwrap().into_iter().find(|face| face.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap();
        h.app.session.selection = vec![Sel::Face { body: "Stock".into(), index: face.index, point: face.centroid }];
        h.app.start("solid.extrude");
        if let Kind::Extrude { distance, operation, auto_op, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *distance = "2".into();
            *operation = 0;
            *auto_op = false;
        }
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let placed: Vec<_> = world.bodies.iter().filter(|b| b.placed_definition().is_some() && b.cached_mesh().is_none()).collect();
        assert!(!placed.is_empty(), "the copies are drawn from the pin's own triangles");
        let colors = Colors::from_tokens(&solidcraft_theme::Tokens::get());
        let bounds = StraightPreview::default().compute(&h.app, &commands, colors).unwrap().unwrap().bounds;
        assert!(bounds.min.dist(Vec3::ZERO) < 1e-6 && bounds.max.dist(Vec3::new(24.0, 94.0, 7.0)) < 1e-6, "{bounds:?}");
        assert!(placed.iter().all(|b| b.cached_mesh().is_none()), "no moved copy is made");
    }

    /// #3254: a zero distance is refused at once, with the error the extrusion itself gives,
    /// instead of after a full scratch preview.
    #[test]
    fn zero_distance_is_refused_without_a_scratch_preview() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"length":4,"width":3,"height":5,"body_name":"Stock"})).unwrap();
        let world = h.app.session.world_state().unwrap();
        let face =
            world.body("Stock").unwrap().body.faces(0.001).unwrap().into_iter().find(|face| face.plane_normal.is_some_and(|n| n.z > 0.99)).unwrap();
        h.app.session.selection = vec![Sel::Face { body: "Stock".into(), index: face.index, point: face.centroid }];
        h.app.start("solid.extrude");
        if let Kind::Extrude { distance, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
            *distance = "0 mm".into();
        }
        let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        let colors = Colors::from_tokens(&solidcraft_theme::Tokens::get());
        let Some(Err(error)) = StraightPreview::default().compute(&h.app, &commands, colors) else { panic!("no immediate error") };
        let engine = h.app.session.preview(&commands).unwrap_err().to_string();
        assert_eq!(error, engine, "the same error as the extrusion's own");
    }

    /// A Custom start of 0 (`extrude_start`): the dialog opens at `0 mm` with nothing drawn and OK
    /// waiting, without a red refusal; a distance typed into it previews and OKs, and 0 again is
    /// quiet. The default (10) and a Custom 10 still open with the preview.
    #[test]
    fn extrude_opens_at_zero_quietly_and_a_typed_distance_previews() {
        for (custom, shown, previews) in
            [(None, "10 mm", true), (Some("0 mm"), "0 mm", false), (Some("0"), "0 mm", false), (Some("10 mm"), "10 mm", true)]
        {
            let mut h = Harness::new();
            if let Some(text) = custom {
                h.app.preferences.extrude_start = crate::prefs::ExtrudeStart::Custom;
                h.app.preferences.extrude_custom_distance = text.into();
            }
            h.app.run("solid.box", json!({"length":4,"width":3,"height":5,"body_name":"Stock"})).unwrap();
            let world = h.app.session.world_state().unwrap();
            let face = world
                .body("Stock")
                .unwrap()
                .body
                .faces(0.001)
                .unwrap()
                .into_iter()
                .find(|face| face.plane_normal.is_some_and(|n| n.z > 0.99))
                .unwrap();
            h.app.session.selection = vec![Sel::Face { body: "Stock".into(), index: face.index, point: face.centroid }];
            let before = h.app.session.doc.clone();
            h.app.start("solid.extrude");
            h.frames(3);
            let Kind::Extrude { distance, .. } = &h.app.dialog.as_ref().unwrap().kind else { panic!("not an Extrude dialog") };
            assert_eq!(distance, shown, "{custom:?}");
            assert!(Arc::ptr_eq(&h.app.session.doc, &before), "{custom:?}: opening Extrude changes nothing");
            assert!(crate::scenario::handle_at("dialog:create_issue").is_none(), "{custom:?}: no red refusal");
            assert_eq!(h.app.viewport.corner_ok, previews, "{custom:?}: OK only with a distance");
            if previews {
                continue;
            }
            let colors = Colors::from_tokens(&solidcraft_theme::Tokens::get());
            for (typed, previews) in [("5 mm", true), ("0 mm", false)] {
                if let Kind::Extrude { distance, .. } = &mut h.app.dialog.as_mut().unwrap().kind {
                    *distance = typed.into();
                }
                h.frames(3);
                let commands = crate::dialogs::apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
                let result = StraightPreview::default().compute(&h.app, &commands, colors);
                assert_eq!(result.is_some_and(|r| r.is_ok()), previews, "{typed}");
                assert_eq!(h.app.viewport.corner_ok, previews, "{typed}");
                assert!(crate::scenario::handle_at("dialog:create_issue").is_none(), "{typed}: no red refusal");
            }
        }
    }

    #[test]
    fn profile_feedback_keeps_holes_and_skips_unsupported_curves() {
        let mut harness = Harness::new();
        harness.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        for (a, b) in [([0., 0.], [10., 10.]), ([3., 3.], [7., 7.])] {
            harness.app.run("sketch.rectangle.two_point", json!({"p0":a,"p1":b})).unwrap();
        }
        harness.app.run("sketch.finish", json!({})).unwrap();
        let sketch = harness.app.session.model.state().sketches[0].clone();
        let index = sketch.profiles.iter().position(|profile| !profile.region.holes.is_empty()).unwrap();
        harness.app.session.selection = vec![Sel::Profile { sketch: sketch.feature, index }];
        harness.app.start("solid.extrude");
        if let Kind::Extrude { distance, operation, auto_op, .. } = &mut harness.app.dialog.as_mut().unwrap().kind {
            *distance = "2".into();
            *operation = 0;
            *auto_op = false;
        }
        let commands = crate::dialogs::apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
        let scene =
            StraightPreview::default().compute(&harness.app, &commands, Colors::from_tokens(&solidcraft_theme::Tokens::get())).unwrap().unwrap();
        assert!((mesh_volume(&scene.scene) - 168.).abs() < 1e-5);
        harness.app.dialog = None;
        harness.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        harness.app.run("sketch.circle.center", json!({"center":[20,0],"diameter":4})).unwrap();
        harness.app.run("sketch.finish", json!({})).unwrap();
        let feature = harness.app.session.model.state().sketches.last().unwrap().feature;
        harness.app.session.selection = vec![Sel::Profile { sketch: feature, index: 0 }];
        harness.app.start("solid.extrude");
        let commands = crate::dialogs::apply_commands(&harness.app, harness.app.dialog.as_ref().unwrap()).unwrap();
        assert!(StraightPreview::default().compute(&harness.app, &commands, Colors::from_tokens(&solidcraft_theme::Tokens::get())).is_none());
    }
}
