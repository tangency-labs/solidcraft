//! A design written as an FBX file (`file.export`): its bodies' meshes with their looks and, in a
//! custom FBX, the rest of what the view shows.
//!
//! Opening and inserting such a file is `doc.open`'s and `file.insert_mesh`'s, as for any mesh.

use std::path::Path;

use serde_json::Value;
use solidcraft_doc::export_curves::sketch_at_copy;
use solidcraft_doc::{ModelState, SolvedSketch};
use solidcraft_geom::PlaneGeom as _;
use solidcraft_io::Format;
use solidcraft_io::scene_files::{self as scenes, DrawnSketch, FbxOptions, FbxTarget, Picture, Scene, Shown};

use super::file::{self, write_export_file};
use crate::params::{bad, string_list};
use crate::schema::file::{ExportResult, FbxPresetParam, ModelThreads};
use crate::view::{sketch_shown, sketch_shown_at};
use crate::{EngineError, Result, Session};

/// The design's bodies as an FBX file: the placed components as objects, the bodies' meshes with
/// their looks as materials.
pub(super) fn export(s: &Session, cmd: &str, path: &str, bodies: &[String], p: &Value) -> Result<Value> {
    let format = Format::FBX;
    let (preset, custom) = crate::schema::file::fbx_options(p.get("fbx_preset"), p.get("fbx_custom"), format).map_err(|e| bad(cmd, e))?;
    let target = match preset {
        None => FbxTarget::Any,
        Some(FbxPresetParam::Blender) => FbxTarget::Blender,
        Some(FbxPresetParam::Unity) => FbxTarget::Unity,
    };
    let quality = file::mesh_quality(p, cmd)?;
    let mut warnings = Vec::new();
    // A custom FBX holds all the design shows; chosen bodies are written without what is beside them.
    let whole = string_list(cmd, p, "bodies")?.is_empty();
    let shown = if custom { Some(shown(s, whole, bodies, &mut warnings)?) } else { None };
    let scene = design_scene(s, cmd, path, bodies, quality.quality, file::hierarchy(p, cmd, format)?, shown.as_ref())?;
    warnings.extend(scene.notes.iter().cloned());
    let bound = super::render::bound_bodies(s, cmd)?;
    for (body, (setup, what)) in bound.iter().filter(|(b, _)| bodies.is_empty() || bodies.contains(b)) {
        warnings.push(format!("{body}: render setup `{setup}` gives it {what}, which FBX export does not write yet: written with its look"));
    }
    let (bytes, notes) = scenes::write_fbx(&scene, &FbxOptions { target, custom })?;
    warnings.extend(notes);
    write_export_file(path, &bytes)?;
    let reply = ExportResult { path: path.to_string(), bytes: bytes.len(), format: format!("{format:?}"), warnings, ..ExportResult::default() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// What the design shows beside the meshes of `bodies` (none: all of them): which are hidden and, for
/// the `whole` design, the curves of the sketches and the pictures the view shows. `warnings` gets
/// what of this no FBX file can hold.
fn shown(s: &Session, whole: bool, bodies: &[String], warnings: &mut Vec<String>) -> Result<Shown> {
    let world = s.world_state()?;
    let hidden = world.bodies.iter().filter(|b| !s.body_visible(&b.name)).map(|b| b.name.clone()).collect();
    let mut shown = Shown { hidden, ..Default::default() };
    if whole {
        shown.sketches = drawn_sketches(s, &world)?;
        shown.pictures = pictures(s, warnings);
        if !s.doc.point_clouds.is_empty() {
            warnings.push(format!("point clouds left out ({}): FBX holds surfaces, not points", s.doc.point_clouds.len()));
        }
        if !s.doc.assembly.joints.is_empty() {
            warnings.push(format!("joints left out ({}): FBX holds where the parts are, not how they move", s.doc.assembly.joints.len()));
        }
    }
    // The threads on the bodies that are written.
    let written = |feature: u64| world.threads.iter().any(|t| t.feature == feature && bodies.contains(&t.body));
    let threads = file::cosmetic_threads(s, &ModelThreads::All)?;
    let names: Vec<&str> = threads.iter().filter(|(id, _)| bodies.is_empty() || written(*id)).map(|(_, name)| name.as_str()).collect();
    if !names.is_empty() {
        warnings.push(format!("cosmetic threads are written as smooth faces ({}): model_threads: all models them in the file", names.join(", ")));
    }
    Ok(shown)
}

/// The curves of the sketches the view shows, at each placement they are shown at.
fn drawn_sketches(s: &Session, world: &ModelState) -> Result<Vec<DrawnSketch>> {
    let draw = |ss: &SolvedSketch| {
        let sketch = &ss.sketch;
        let helps = sketch
            .curves
            .iter()
            .zip(sketch.cut_sources())
            .map(|(c, source)| source || c.construction || c.centerline || c.infinite || c.spline_guide_owner().is_some());
        let planar = helps
            .enumerate()
            .filter(|(_, helps)| !helps)
            .map(|(at, _)| sketch.polyline(at).into_iter().map(|p| ss.plane.to_world(p)).collect::<Vec<_>>());
        let curves = planar.chain(sketch.wires.iter().map(|w| w.pts.clone())).filter(|points| points.len() > 1);
        DrawnSketch { name: ss.name.clone(), curves: curves.map(|points| points.iter().map(|p| [p.x, p.y, p.z]).collect()).collect() }
    };
    let mut out = Vec::new();
    for ss in &world.sketches {
        if sketch_shown(s, ss.feature) {
            out.push(draw(ss));
        }
        for copy in world.sketch_copies.get(&ss.feature).into_iter().flat_map(|copies| copies.iter()) {
            if sketch_shown_at(s, ss.feature, &copy.path) {
                out.push(draw(&sketch_at_copy(ss, &copy.delta)?));
            }
        }
    }
    out.retain(|sketch| !sketch.curves.is_empty());
    Ok(out)
}

/// The canvases and decals the view shows, at each placement of their components.
fn pictures(s: &Session, warnings: &mut Vec<String>) -> Vec<Picture> {
    let doc = file::shown_document(s);
    let placements = doc.placements();
    file::shown_decals(&doc, &s.model.state(), warnings)
        .into_iter()
        .map(|decal| {
            let placed = placements.iter().filter(|(component, path, _)| *component == decal.component && s.occurrence_visible(path));
            Picture {
                name: decal.name,
                corners: decal.local.map(|p| [p.x, p.y, p.z]),
                places: placed.map(|(.., at)| *at).collect(),
                image: decal.image,
            }
        })
        .collect()
}

/// The design's bodies as a scene named after the file, with the rest it shows when `shown` has it.
fn design_scene(
    s: &Session,
    cmd: &str,
    path: &str,
    bodies: &[String],
    quality: solidcraft_io::MeshQuality,
    hierarchy: bool,
    shown: Option<&Shown>,
) -> Result<Scene> {
    let glass = super::render::glass_bodies(s, cmd, bodies)?;
    let options = solidcraft_io::GlbOptions { glass, ..solidcraft_io::GlbOptions::new(quality, hierarchy) };
    let world = s.world_state()?;
    Ok(scenes::from_design(&file::shown_document(s), &s.model.state(), &world, bodies, &stem(path), &options, shown)?)
}

fn stem(path: &str) -> String {
    let name = Path::new(path.trim_end_matches(['/', '\\'])).file_stem().map(|n| n.to_string_lossy().trim().to_string());
    name.filter(|n| !n.is_empty()).unwrap_or_else(|| "Scene".into())
}

#[cfg(test)]
#[path = "scene_files_tests.rs"]
mod tests;
