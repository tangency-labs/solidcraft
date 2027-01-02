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
    let transforms = if has_structure { shown_transforms(doc) } else { Ok(HashMap::new()) };
    let assembly = has_structure && needs.products && transforms.is_ok();
    let physics = needs.products && options.physics && CadmpegOptions::physics_fits(doc, bodies);
    let shown = if assembly {
        Ok(Vec::new())
    } else {
        crate::selected(world, bodies).map_err(|e| e.to_string()).and_then(|sel| {
            solidcraft_kernel::map_on_threads(&sel, crate::EXPORT_THREADS, |&b| ShownBody {
                body: export_body(doc, b, Some(&b.body), None, quality, needs),
                hidden: options.hidden.bodies.contains(&b.name),
            })
            .into_iter()
            .map(|item| item.ok_or_else(|| "CADIR export worker failed".to_string()))
            .collect()
        })
    };
    let structure = has_structure.then(|| structure(doc, model, options, quality, needs, assembly, physics, transforms));
    ExportModel {
        name: doc.name.clone(),
        whole,
        shown,
        structure,
        physics: physics.then(|| super::cadir_physics::physics(doc, model, options.base_frame.as_deref())),
        surfaces: options.surfaces.clone(),
        decals: options.decals.clone(),
        optics: options.optics.clone(),
    }
}

/// The transform in its parent of each occurrence of a design that has poses, as the design shows
/// it: a flexible occurrence of a linked subassembly has its own for the parts inside it. Empty
/// when no occurrence has a pose, so each is where its own transform has it. The file places a
/// component's contents once for all its placements, so the error, why they cannot be written so,
/// is an occurrence that is not placed rigidly or that two copies show in different places.
pub(super) fn shown_transforms(doc: &Document) -> Result<HashMap<u64, solidcraft_doc::Mat>, String> {
    let not_rigid = |name: &str| format!("{name}: its placement is not a rigid one");
    if let Some(o) = doc.occurrences.iter().find(|o| !solidcraft_doc::is_placement(&o.transform)) {
        return Err(not_rigid(&o.name));
    }
    let mut shown: HashMap<u64, solidcraft_doc::Mat> = HashMap::new();
    if doc.assembly.poses.is_empty() {
        return Ok(shown);
    }
    let by_id: HashMap<u64, &solidcraft_doc::Occurrence> = doc.occurrences.iter().map(|o| (o.id, o)).collect();
    for (_, path, _) in doc.placements() {
        let Some(o) = path.last().and_then(|id| by_id.get(id)) else { continue };
        let local = doc.posed_local(&path, o);
        if !solidcraft_doc::is_placement(&local) {
            return Err(not_rigid(&o.name));
        }
        let first = shown.entry(o.id).or_insert(local);
        if first.iter().flatten().zip(local.iter().flatten()).any(|(a, b)| (a - b).abs() > 1e-9) {
            return Err(format!("{}: copies of the subassembly it is in show it in different places", o.name));
        }
    }
    Ok(shown)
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
    transforms: Result<HashMap<u64, solidcraft_doc::Mat>, String>,
) -> Structure {
    let (transforms, unplaced) = match transforms {
        Ok(shown) => (shown, None),
        Err(why) => (HashMap::new(), Some(why)),
    };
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
        let tasks: Vec<(&ModelBody, u64)> = model.bodies.iter().zip(owners).collect();
        let ctx = PartExportCtx { doc, model, world_names: &world_names, shown: &shown, hidden, quality, needs, physics };
        solidcraft_kernel::map_on_threads(&tasks, crate::EXPORT_THREADS, |&(b, component)| ctx.build_part(b, component))
            .into_iter()
            .zip(&tasks)
            .map(|(part, &(b, component))| part.unwrap_or_else(|| ctx.failed_part(b, component)))
            .collect()
    } else {
        Vec::new()
    };
    Structure {
        components: doc.components.iter().map(|c| Component { id: c.id, name: c.name.clone() }).collect(),
        placements: doc
            .occurrences
            .iter()
            // A copy at rest past its pattern's count is no placement the walk left out.
            .filter(|o| !doc.configs.resting_copies.contains(&o.id))
            .map(|o| ExportPlacement {
                id: o.id,
                component: o.component,
                parent: o.parent,
                name: crate::step_occurrence_name(doc, o, !options.omit_instance_suffix),
                transform: transforms.get(&o.id).copied().unwrap_or(o.transform),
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

/// Shared read-only inputs for building assembly [`Part`]s across worker threads.
struct PartExportCtx<'a> {
    doc: &'a Document,
    model: &'a ModelState,
    world_names: &'a solidcraft_doc::WorldNames<'a>,
    shown: &'a HashMap<u64, Vec<Vec<u64>>>,
    hidden: &'a super::Hidden,
    quality: MeshQuality,
    needs: ExportNeeds,
    physics: bool,
}

impl PartExportCtx<'_> {
    /// Resolve `b`'s hidden-placement count and component-frame offset.
    fn context(&self, b: &ModelBody, component: u64) -> (usize, Option<solidcraft_doc::Mat>) {
        let paths = self.shown.get(&component).map(Vec::as_slice).unwrap_or_default();
        let hidden_in = paths.iter().filter(|p| self.hidden.bodies.contains(&self.world_names.name(&b.name, component, p))).count();
        let offset = self.doc.model_body_offset(b).copied();
        (hidden_in, offset)
    }

    /// Frame `b` into its component's frame, build its export body, and measure its mass when asked.
    fn build_part(&self, b: &ModelBody, component: u64) -> Part {
        let (hidden_in, offset) = self.context(b, component);
        let framed = framed_geometry(b, offset.as_ref());
        // A body that cannot be taken into its frame is not written: its geometry is not asked for.
        let (body, frame_error) = match &framed {
            Ok(framed) => (export_body(self.doc, b, Some(framed.as_ref().unwrap_or(&b.body)), offset, self.quality, self.needs), None),
            Err(e) => (export_body(self.doc, b, None, offset, self.quality, self.needs), Some(e.to_string())),
        };
        // A body left out of the mass (`body.mass`) is drawn but not weighed, with no warning.
        let mass = (self.physics && self.doc.adds_mass(&b.name)).then(|| {
            crate::urdf::measured_body_mass(self.doc, self.model, b)
                .map(|m| m.map(|(mass, centre, inertia)| BodyMass { mass, centre, inertia }))
                .map_err(|e| e.to_string())
        });
        Part {
            body,
            frame_error,
            component,
            hidden_in,
            mass,
            collision: self.doc.collision_shape(&b.name),
            contact: self.doc.body_contact(&b.name),
            closed: b.is_closed(),
        }
    }

    /// Fallback [`Part`] when a worker thread panics while building `b`.
    fn failed_part(&self, b: &ModelBody, component: u64) -> Part {
        let (hidden_in, offset) = self.context(b, component);
        Part {
            body: export_body(self.doc, b, None, offset, self.quality, self.needs),
            frame_error: Some("CADIR export worker failed".to_string()),
            component,
            hidden_in,
            mass: self.physics.then(|| Err("CADIR export worker failed".to_string())),
            collision: self.doc.collision_shape(&b.name),
            contact: self.doc.body_contact(&b.name),
            closed: false,
        }
    }
}

/// Take `b` into its component's frame when `offset` is non-identity; `Ok(None)` when already there.
fn framed_geometry(b: &ModelBody, offset: Option<&solidcraft_doc::Mat>) -> solidcraft_kernel::Result<Option<solidcraft_kernel::Body>> {
    match offset {
        Some(offset) if !solidcraft_doc::is_identity(offset) => solidcraft_kernel::transform_matrix(&b.body, *offset).map(Some),
        _ => Ok(None),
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
        let tasks: Vec<(usize, &ModelBody)> =
            wanted.iter().copied().filter_map(|k| model_state.bodies.get(k).filter(|_| k < structure.parts.len()).map(|b| (k, b))).collect();
        let meshes = solidcraft_kernel::map_on_threads(&tasks, crate::EXPORT_THREADS, |&(_, b)| {
            let framed = framed_geometry(b, doc.model_body_offset(b)).ok().flatten();
            mesh_of(framed.as_ref().unwrap_or(&b.body), quality)
        });
        for ((k, _), mesh) in tasks.into_iter().zip(meshes) {
            if let Some(part) = structure.parts.get_mut(k) {
                part.body.mesh = Some(mesh.unwrap_or_else(|| Err("CADIR mesh worker failed".to_string())));
            }
        }
    } else if let (Ok(sel), Ok(shown)) = (crate::selected(world, bodies), model.shown.as_mut()) {
        let tasks: Vec<(usize, &ModelBody)> =
            wanted.iter().copied().filter_map(|k| sel.get(k).copied().filter(|_| k < shown.len()).map(|b| (k, b))).collect();
        let meshes = solidcraft_kernel::map_on_threads(&tasks, crate::EXPORT_THREADS, |&(_, b)| mesh_of(&b.body, quality));
        for ((k, _), mesh) in tasks.into_iter().zip(meshes) {
            if let Some(s) = shown.get_mut(k) {
                s.body.mesh = Some(mesh.unwrap_or_else(|| Err("CADIR mesh worker failed".to_string())));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use cad_values::Vec3;
    use solidcraft_cadmpeg::{ExportNeeds, Meshes};
    use solidcraft_doc::appearance::Look;
    use solidcraft_doc::{Document, FeatureKind, Model, Operation, point_expr};

    use super::*;

    fn add_box(doc: &mut Document, at: Vec3, component: u64) {
        let id = doc
            .add_feature(
                FeatureKind::Box {
                    corner: point_expr(at),
                    length: "10".into(),
                    width: "20".into(),
                    height: "30".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        doc.feature_mut(id).unwrap().component = component;
    }

    fn assembly_fixture() -> (Document, Model, u64, u64, u64, solidcraft_doc::Mat) {
        let mut doc = Document::new("MultiPart");
        let frame = doc.add_component(Some("Frame"), 0).unwrap();
        let arm = doc.add_component(Some("Arm"), frame).unwrap();
        let cap = doc.add_component(Some("Cap"), frame).unwrap();
        add_box(&mut doc, Vec3::ZERO, frame);
        add_box(&mut doc, Vec3::new(5.0, 0.0, 0.0), arm);
        add_box(&mut doc, Vec3::ZERO, cap);
        doc.occurrences.iter_mut().find(|o| o.component == arm).unwrap().transform =
            solidcraft_doc::rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
        doc.add_occurrence(arm, frame, solidcraft_doc::rigid(Vec3::new(0.0, 50.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0)).unwrap();
        let mut model = Model::new();
        model.evaluate(&doc);
        let cap_name = model.state().bodies[2].name.clone();
        let cap_offset = solidcraft_doc::rigid(Vec3::new(200.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0);
        doc.body_offsets.insert(cap_name, cap_offset);
        (doc, model, frame, arm, cap, cap_offset)
    }

    #[test]
    fn shown_bodies_parallel_export_preserves_order_looks_records_meshes_and_errors() {
        let mut doc = Document::new("MultiBody");
        for i in 0..5 {
            add_box(&mut doc, Vec3::new((i as f64) * 20.0, 0.0, 0.0), 0);
        }
        let mut model = Model::new();
        model.evaluate(&doc);
        let st = model.state();
        let names: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
        for (i, name) in names.iter().enumerate() {
            doc.appearances.bodies.insert(name.clone(), Look::custom([10 * (i as u8 + 1), 20, 30], 1.0));
        }
        let world = solidcraft_doc::world_state(&doc, &st).unwrap();
        let options = CadmpegOptions {
            hidden: super::super::Hidden { bodies: [names[1].clone(), names[3].clone()].into(), placements: Vec::new() },
            ..Default::default()
        };
        let exported = export_model(&doc, &st, &world, &[], &options, MeshQuality::Standard, ExportNeeds { products: true, meshes: Meshes::Every });
        assert!(exported.whole);
        assert!(exported.structure.is_none());
        assert!(exported.physics.is_none());
        let shown = exported.shown.as_ref().unwrap();
        assert_eq!(shown.len(), 5);
        for (i, item) in shown.iter().enumerate() {
            assert_eq!(item.body.name, names[i]);
            assert_eq!(item.hidden, i == 1 || i == 3);
            assert!(item.body.record.is_ok(), "body {i} record failed: {:?}", item.body.record);
            let mesh = item.body.mesh.as_ref().unwrap().as_ref().unwrap();
            assert!(!mesh.triangles.is_empty());
            let min_x = mesh.positions.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
            assert!((min_x - (i as f64) * 20.0).abs() < 1e-6, "body {i} min_x={min_x}");
            assert_eq!(item.body.look, Some(Look::custom([10 * (i as u8 + 1), 20, 30], 1.0)));
        }

        let subset = [names[3].clone(), names[0].clone()];
        let subset_export =
            export_model(&doc, &st, &world, &subset, &options, MeshQuality::Standard, ExportNeeds { products: false, meshes: Meshes::OnRequest });
        assert!(!subset_export.whole);
        assert!(subset_export.structure.is_none());
        let subset_shown = subset_export.shown.unwrap();
        assert_eq!(subset_shown.iter().map(|s| s.body.name.as_str()).collect::<Vec<_>>(), vec![names[0].as_str(), names[3].as_str()]);
        assert_eq!(subset_shown.iter().map(|s| s.hidden).collect::<Vec<_>>(), vec![false, true]);
        assert!(subset_shown.iter().all(|s| s.body.mesh.is_none()));

        let missing = export_model(
            &doc,
            &st,
            &world,
            &["NoSuchBody".to_string()],
            &options,
            MeshQuality::Standard,
            ExportNeeds { products: true, meshes: Meshes::Every },
        );
        assert!(missing.shown.is_err());
    }

    #[test]
    fn structure_parallel_export_preserves_order_offsets_hidden_and_physics() {
        let (doc, model, frame, arm, cap, cap_offset) = assembly_fixture();
        let st = model.state();
        let world = solidcraft_doc::world_state(&doc, &st).unwrap();
        let names = solidcraft_doc::WorldNames::new(&doc, &st);
        let arm_paths: Vec<Vec<u64>> = doc.placements().into_iter().filter(|(c, _, _)| *c == arm).map(|(_, p, _)| p).collect();
        assert_eq!(arm_paths.len(), 2);
        let hidden_arm = names.name(&st.bodies[1].name, arm, &arm_paths[0]);
        let options = CadmpegOptions {
            hidden: super::super::Hidden { bodies: [hidden_arm].into(), placements: Vec::new() },
            physics: true,
            ..Default::default()
        };
        let exported = export_model(&doc, &st, &world, &[], &options, MeshQuality::Standard, ExportNeeds { products: true, meshes: Meshes::Every });
        assert!(exported.whole);
        assert!(exported.shown.as_ref().unwrap().is_empty());
        assert!(exported.physics.is_some());
        let structure = exported.structure.as_ref().unwrap();
        assert!(structure.unplaced.is_none());
        assert_eq!(structure.parts.len(), 3);
        assert_eq!(
            structure.parts.iter().map(|p| (p.body.name.as_str(), p.component, p.hidden_in)).collect::<Vec<_>>(),
            vec![(st.bodies[0].name.as_str(), frame, 0), (st.bodies[1].name.as_str(), arm, 1), (st.bodies[2].name.as_str(), cap, 0)]
        );
        for part in &structure.parts {
            assert!(part.frame_error.is_none(), "{:?}", part.frame_error);
            assert!(part.body.record.is_ok(), "{:?}", part.body.record);
            let mesh = part.body.mesh.as_ref().unwrap().as_ref().unwrap();
            assert!(!mesh.triangles.is_empty());
            let Some(Ok(Some(mass))) = &part.mass else { panic!("missing mass: {:?}", part.mass) };
            assert!(mass.mass > 0.0 && mass.mass.is_finite());
        }
        assert_eq!(structure.parts[2].body.offset, Some(cap_offset));
        let cap_mesh = structure.parts[2].body.mesh.as_ref().unwrap().as_ref().unwrap();
        let cap_min_x = cap_mesh.positions.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        assert!((cap_min_x - 200.0).abs() < 1e-6, "cap_min_x={cap_min_x}");
    }

    #[test]
    fn structure_parallel_export_isolates_frame_error_per_part() {
        let (mut doc, model, _, _, _, _) = assembly_fixture();
        let st = model.state();
        let world = solidcraft_doc::world_state(&doc, &st).unwrap();
        let mut bad_offset = solidcraft_doc::IDENTITY;
        bad_offset[0][3] = f64::NAN;
        doc.body_offsets.insert(st.bodies[1].name.clone(), bad_offset);
        let exported = export_model(
            &doc,
            &st,
            &world,
            &[],
            &CadmpegOptions::default(),
            MeshQuality::Standard,
            ExportNeeds { products: true, meshes: Meshes::Every },
        );
        let parts = &exported.structure.unwrap().parts;
        assert_eq!(parts.len(), 3);
        assert!(parts[0].frame_error.is_none() && parts[0].body.record.is_ok() && parts[0].body.mesh.is_some());
        assert!(parts[1].frame_error.is_some() && parts[1].body.record.is_err() && parts[1].body.mesh.is_none());
        assert!(parts[2].frame_error.is_none() && parts[2].body.record.is_ok() && parts[2].body.mesh.is_some());
    }

    #[test]
    fn add_meshes_populates_requested_indices_for_parts_and_shown() {
        let (doc, model, _, _, _, _) = assembly_fixture();
        let st = model.state();
        let world = solidcraft_doc::world_state(&doc, &st).unwrap();
        let mut model_parts = export_model(
            &doc,
            &st,
            &world,
            &[],
            &CadmpegOptions::default(),
            MeshQuality::Standard,
            ExportNeeds { products: true, meshes: Meshes::OnRequest },
        );
        add_meshes(&doc, &st, &world, &[], MeshQuality::Standard, &mut model_parts, &[0, 2, 99]);
        let parts = &model_parts.structure.as_ref().unwrap().parts;
        assert!(matches!(parts[0].body.mesh, Some(Ok(ref m)) if !m.triangles.is_empty()));
        assert!(parts[1].body.mesh.is_none());
        assert!(matches!(parts[2].body.mesh, Some(Ok(ref m)) if !m.triangles.is_empty()));

        let mut model_shown = export_model(
            &doc,
            &st,
            &world,
            &[],
            &CadmpegOptions::default(),
            MeshQuality::Standard,
            ExportNeeds { products: false, meshes: Meshes::OnRequest },
        );
        add_meshes(&doc, &st, &world, &[], MeshQuality::Standard, &mut model_shown, &[1, 2, 99]);
        let shown = model_shown.shown.as_ref().unwrap();
        assert!(shown[0].body.mesh.is_none());
        assert!(matches!(shown[1].body.mesh, Some(Ok(ref m)) if !m.triangles.is_empty()));
        assert!(matches!(shown[2].body.mesh, Some(Ok(ref m)) if !m.triangles.is_empty()));
    }
}
