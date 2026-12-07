//! A design as the model `crates/cadmpeg` writes ([`solidcraft_cadmpeg::ExportModel`]): what needs
//! the design, its evaluated model and io's own meshing and mass measurement is resolved here into
//! plain values; the boundary crate builds cadmpeg's neutral model from them.
//!
//! Chosen bodies where the design shows them ([`ExportModel::shown`]) and, for the whole design
//! with placements, its components, placements and each body in its component's frame
//! ([`ExportModel::structure`]). Each body carries its look, colour, opacity and face looks; what
//! the view hides is a flag on the body or, in a component placed more than once, the number of its
//! shown placements that hide it. The joints and the bodies' masses are resolved when physics is
//! asked for and fits ([`CadmpegOptions::physics_fits`]).

use std::collections::{HashMap, HashSet};

use solidcraft_cadmpeg::{BodyMass, Component, ExportBody, ExportModel, ExportNeeds, ExportPlacement, Meshes, Part, ShownBody, Structure};
use solidcraft_doc::{Document, ModelBody, ModelState};

use super::CadmpegOptions;
use crate::MeshQuality;

/// The bodies of `world` (the design's model placed in the world) chosen by `bodies` (all when
/// empty), and, for the whole design with placements, `model` (the model before placing, which
/// holds each component's bodies), as an [`ExportModel`] with what `options` asks for. Only what
/// the writer reads (`needs`) is made: the structure's bodies when it holds components and every
/// placement is rigid, else the chosen bodies where the design shows them; meshes at `quality`.
pub(super) fn export_model(
    doc: &Document,
    model: &ModelState,
    world: &ModelState,
    bodies: &[String],
    options: &CadmpegOptions,
    quality: MeshQuality,
    needs: ExportNeeds,
) -> ExportModel {
    let whole = bodies.is_empty();
    let has_structure = whole && !doc.occurrences.is_empty();
    let unplaced = doc.occurrences.iter().find(|o| !solidcraft_doc::is_placement(&o.transform)).map(|o| o.name.clone());
    let assembly = has_structure && needs.products && unplaced.is_none();
    let physics = needs.products && options.physics && CadmpegOptions::physics_fits(doc, bodies);
    let shown = if assembly {
        Ok(Vec::new())
    } else {
        crate::selected(world, bodies).map_err(|e| e.to_string()).map(|sel| {
            sel.into_iter()
                .map(|b| ShownBody {
                    body: export_body(doc, b, Some(&b.body), None, quality, needs),
                    hidden: options.hidden.bodies.contains(&b.name),
                })
                .collect()
        })
    };
    let structure = has_structure.then(|| structure(doc, model, options, quality, needs, assembly, physics, unplaced));
    ExportModel {
        name: doc.name.clone(),
        whole,
        shown,
        structure,
        physics: physics.then(|| super::cadir_physics::physics(doc, model)),
        surfaces: options.surfaces.clone(),
        decals: options.decals.clone(),
        optics: options.optics.clone(),
    }
}

/// `b` as an export body: its look, and `geometry` (`b`'s own, or taken into its component's
/// frame) as a record and a mesh. `offset` is the matrix that takes `b` into its component's frame.
fn export_body(
    doc: &Document,
    b: &ModelBody,
    geometry: Option<&solidcraft_kernel::Body>,
    offset: Option<solidcraft_doc::Mat>,
    quality: MeshQuality,
    needs: ExportNeeds,
) -> ExportBody {
    ExportBody {
        name: b.name.clone(),
        definition: b.definition_name().to_string(),
        is_mesh: geometry.is_some_and(solidcraft_kernel::Body::is_mesh),
        record: geometry
            .ok_or_else(|| "it has no geometry".to_string())
            .and_then(|g| solidcraft_kernel::shared_brep_record(g).map_err(|e| e.to_string())),
        mesh: geometry.filter(|g| needs.meshes == Meshes::Every || g.is_mesh()).map(|g| mesh_of(g, quality)),
        offset,
        source_transform: *b.source_transform,
        look: doc.model_body_look(b),
        colour: doc.body_color(b),
        opacity: doc.model_body_opacity(b),
        face_looks: doc.face_colors(b),
    }
}

/// The design's components, its placements and, when the writer reads them, each model body in
/// its component's frame (taken there by its offset, as the world placement takes it).
#[allow(clippy::too_many_arguments)]
fn structure(
    doc: &Document,
    model: &ModelState,
    options: &CadmpegOptions,
    quality: MeshQuality,
    needs: ExportNeeds,
    assembly: bool,
    physics: bool,
    unplaced: Option<String>,
) -> Structure {
    let hidden = &options.hidden;
    // The paths of each component's shown placements: a hidden placement hides what it places, so
    // a body's own state counts in the others only.
    let mut shown: HashMap<u64, Vec<Vec<u64>>> = HashMap::new();
    for (component, path, _) in doc.placements() {
        if !hidden.placements.iter().any(|h| !h.is_empty() && path.starts_with(h)) {
            shown.entry(component).or_default().push(path);
        }
    }
    let parts: Vec<Part> = if assembly {
        let world_names = solidcraft_doc::WorldNames::new(doc, model);
        let owners = doc.model_body_components(model);
        model
            .bodies
            .iter()
            .zip(owners)
            .map(|(b, component)| {
                let paths = shown.get(&component).map(Vec::as_slice).unwrap_or_default();
                let hidden_in = paths.iter().filter(|p| hidden.bodies.contains(&world_names.name(&b.name, component, p))).count();
                let offset = doc.model_body_offset(b).copied();
                let framed = match &offset {
                    Some(offset) if !solidcraft_doc::is_identity(offset) => solidcraft_kernel::transform_matrix(&b.body, *offset).map(Some),
                    _ => Ok(None),
                };
                // A body that cannot be taken into its frame is not written: its geometry is not asked for.
                let (body, frame_error) = match &framed {
                    Ok(framed) => (export_body(doc, b, Some(framed.as_ref().unwrap_or(&b.body)), offset, quality, needs), None),
                    Err(e) => (export_body(doc, b, None, offset, quality, needs), Some(e.to_string())),
                };
                let mass = physics.then(|| {
                    crate::urdf::measured_body_mass(doc, model, b)
                        .map(|m| m.map(|(mass, centre, inertia)| BodyMass { mass, centre, inertia }))
                        .map_err(|e| e.to_string())
                });
                Part { body, frame_error, component, hidden_in, mass }
            })
            .collect()
    } else {
        Vec::new()
    };
    Structure {
        components: doc.components.iter().map(|c| Component { id: c.id, name: c.name.clone() }).collect(),
        placements: doc
            .occurrences
            .iter()
            .map(|o| ExportPlacement {
                id: o.id,
                component: o.component,
                parent: o.parent,
                name: o.name.clone(),
                transform: o.transform,
                grounded: o.grounded,
            })
            .collect(),
        parts,
        walked: doc.placements().into_iter().map(|(_, path, _)| path).collect::<HashSet<_>>(),
        complete: doc.placements_complete(),
        shown,
        hidden_placements: hidden.placements.iter().cloned().collect(),
        unplaced,
    }
}

/// `geometry`'s display mesh at `quality`.
fn mesh_of(geometry: &solidcraft_kernel::Body, quality: MeshQuality) -> Result<solidcraft_geom::Mesh, String> {
    crate::display_mesh_at(geometry, quality).map_err(|e| e.to_string())
}

/// The meshes of the bodies `wanted` (their places in the list the model fills: its structure's
/// parts when it has them, else its shown bodies), which [`export_model`] left out, given to `model`.
pub(super) fn add_meshes(
    doc: &Document,
    model_state: &ModelState,
    world: &ModelState,
    bodies: &[String],
    quality: MeshQuality,
    model: &mut ExportModel,
    wanted: &[usize],
) {
    let parts = model.structure.as_ref().is_some_and(|s| !s.parts.is_empty());
    if parts {
        let Some(structure) = model.structure.as_mut() else { return };
        for &k in wanted {
            let (Some(b), Some(part)) = (model_state.bodies.get(k), structure.parts.get_mut(k)) else { continue };
            let framed = match doc.model_body_offset(b) {
                Some(offset) if !solidcraft_doc::is_identity(offset) => solidcraft_kernel::transform_matrix(&b.body, *offset).ok(),
                _ => None,
            };
            part.body.mesh = Some(mesh_of(framed.as_ref().unwrap_or(&b.body), quality));
        }
    } else if let (Ok(sel), Ok(shown)) = (crate::selected(world, bodies), model.shown.as_mut()) {
        for &k in wanted {
            if let (Some(b), Some(s)) = (sel.get(k), shown.get_mut(k)) {
                s.body.mesh = Some(mesh_of(&b.body, quality));
            }
        }
    }
}
