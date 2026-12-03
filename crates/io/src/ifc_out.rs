//! IFC export: the design's bodies as the elements of its building model.
//!
//! A design opened from an IFC file keeps the file's model ([`solidcraft_doc::ifc`]), whose
//! elements name the bodies that show them. Writing it back gives each element the shape its
//! bodies have now, as they are placed, in the looks the design shows them in, with everything
//! else the model says: the project, site, buildings and storeys, classes, GlobalIds, materials,
//! layers, property sets and quantities. A body no element shows is written as a building element
//! proxy under its own name, so a design that never was an IFC file exports too; an element
//! whose bodies are gone is written without a shape.
//!
//! IFC4 and IFC4X3 carry native CAD bodies as advanced B-reps; mesh bodies and IFC2X3 use meshes,
//! written as the flat faces their triangles tile.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use solidcraft_doc::{Document, ModelBody, ModelState};
use solidcraft_ifc::{Element, ElementClass, ExportBrep, ExportElement, ExportInput, IfcModel, IfcVersion, Look, NativeBrep, ids::IdGen};

use crate::{IoError, MeshQuality, Result, display_mesh_at, weld, weld_eps};

/// The design as an IFC file of schema `version`, with warnings for unexpected mesh fallbacks.
/// `state` holds definitions and `world` their placements. New proxy identities are stored in
/// `doc`; callers writing a file must commit that copy only after the write succeeds.
pub fn export_ifc(
    doc: &mut Document,
    state: &ModelState,
    world: &ModelState,
    version: IfcVersion,
    file_name: &str,
    quality: MeshQuality,
) -> Result<(Vec<u8>, Vec<String>)> {
    export_with_brep(doc, state, world, version, file_name, quality, native_brep)
}

fn export_with_brep(
    doc: &mut Document,
    state: &ModelState,
    world: &ModelState,
    version: IfcVersion,
    file_name: &str,
    quality: MeshQuality,
    extract: fn(&ModelBody) -> std::result::Result<NativeBrep, String>,
) -> Result<(Vec<u8>, Vec<String>)> {
    let _span = solidcraft_profile::span("io", "export_ifc");
    let bodies: Vec<&ModelBody> = world.bodies.iter().collect();
    if bodies.is_empty() && doc.ifc.is_empty() {
        return Err(IoError::Empty);
    }
    struct BodyGeometry {
        meshes: Vec<solidcraft_ifc::Mesh>,
        brep: Option<NativeBrep>,
        warning: Option<String>,
    }

    let cavity_bodies: HashSet<&str> =
        doc.ifc.model().into_iter().flat_map(|model| &model.elements).flat_map(|e| e.cavity_bodies.iter().map(String::as_str)).collect();
    let geometry_by_body: Vec<BodyGeometry> = solidcraft_kernel::map_on_threads(&bodies, crate::EXPORT_THREADS, |b| {
        if let Some((positions, triangles)) = b.body.triangle_mesh() {
            let whole = solidcraft_ifc::Mesh::new(positions.iter().map(|p| [p.x, p.y, p.z]).collect(), triangles.to_vec());
            let meshes = if cavity_bodies.contains(b.definition_name()) { vec![whole] } else { solidcraft_ifc::mend::islands(&whole) };
            return Ok(BodyGeometry { meshes, brep: None, warning: None });
        }
        let mut warning = None;
        if version != IfcVersion::Ifc2x3 {
            // A body with topology IFC cannot represent goes as a mesh.
            match extract(b) {
                Ok(brep) => return Ok(BodyGeometry { meshes: Vec::new(), brep: Some(brep), warning: None }),
                Err(error) => {
                    warning =
                        Some(format!("IFC export: body {} is written as a mesh because its native B-rep could not be exported: {error}", b.name))
                }
            }
        }
        let solidcraft_geom::Mesh { positions, triangles, .. } = display_mesh_at(&b.body, quality)?;
        let (positions, triangles) = weld(&positions, &triangles, weld_eps(&b.body));
        Ok(BodyGeometry {
            meshes: vec![solidcraft_ifc::Mesh::new(positions.iter().map(|p| [p.x, p.y, p.z]).collect(), triangles)],
            brep: None,
            warning,
        })
    })
    .into_iter()
    .zip(&bodies)
    .map(|(geometry, b)| geometry.unwrap_or_else(|| Err(IoError::Invalid(format!("body {}: meshing it failed", b.name)))))
    .collect::<Result<_>>()?;

    let warnings = geometry_by_body.iter().filter_map(|geometry| geometry.warning.clone()).collect();
    let mut model = doc.ifc.model().cloned().unwrap_or_else(|| {
        let mut model = IfcModel::default();
        model.project.name.clone_from(&doc.name);
        model
    });
    let mut ids = IdGen::new(solidcraft_doc::ids::IdSource::from_entropy().next(&BTreeSet::new())?);
    // Identities this export gives for the first time: the design keeps them only once the file
    // is made, so an export refused part way leaves it as it was.
    let mut allocated: Vec<(String, solidcraft_ifc::GlobalId)> = Vec::new();
    // A design that never was an IFC file keeps the project identity its first export gave
    // it: the site, building and relationships are numbered from it, so they stay the same
    // from one export to the next and differ from another design's of the same name.
    if model.project.global_id.is_none() {
        let id = match doc.ifc_proxy_ids.get(solidcraft_doc::ifc::PROJECT_KEY) {
            Some(id) => id.clone(),
            None => {
                let id = ids.next_id();
                allocated.push((solidcraft_doc::ifc::PROJECT_KEY.to_string(), id.clone()));
                id
            }
        };
        model.project.global_id = Some(id);
    }
    // The bodies by the names the model knows them under; a component placed more than once
    // shows its body in each place, and the element takes them in turn.
    let mut by_name: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (at, body) in bodies.iter().enumerate().rev() {
        by_name.entry(body.definition_name()).or_default().push(at);
    }
    let mut written: HashSet<usize> = HashSet::new();
    let mut geometry: Vec<ExportElement> = Vec::with_capacity(model.elements.len());
    let mut shown: Vec<(usize, Vec<Option<Look>>)> = Vec::new();
    for (place, element) in model.elements.iter().enumerate() {
        let follows = model.material_look(element);
        let mut out = ExportElement { source: element.source.clone(), ..Default::default() };
        let mut looks = Vec::new();
        for (k, name) in element.geometry_refs().into_iter().enumerate() {
            let Some(at) = by_name.get_mut(name).and_then(Vec::pop) else { continue };
            let (Some(body), Some(body_geometry)) = (bodies.get(at), geometry_by_body.get(at)) else { continue };
            written.insert(at);
            let look = look_now(doc, body, element.look_of_body(k), follows);
            if let Some(brep) = &body_geometry.brep {
                let body_index = looks.len();
                looks.push(look.clone());
                out.breps.push(ExportBrep { body_index, brep: brep.clone() });
            }
            for mesh in &body_geometry.meshes {
                let body_index = looks.len();
                looks.push(look.clone());
                out.mesh_body_indices.push(body_index);
                out.meshes.push(mesh.clone());
            }
        }
        if !out.meshes.is_empty() || !out.breps.is_empty() {
            geometry.push(out);
            shown.push((place, looks));
        }
    }
    for (place, looks) in shown {
        if let Some(element) = model.elements.get_mut(place) {
            element.looks = if looks.iter().all(Option::is_none) { Vec::new() } else { looks };
        }
    }
    // Bodies no element shows: proxies under their own names, with ids that stay the same from
    // one export to the next.
    let frames: BTreeMap<String, Vec<u64>> = doc.body_frames_with_source(state).into_iter().map(|(name, _, _, path, _)| (name, path)).collect();
    let mut written_ids: HashSet<_> = model
        .project
        .global_id
        .iter()
        .chain(model.site.global_id.iter())
        .chain(model.buildings.iter().filter_map(|b| b.global_id.as_ref()))
        .chain(model.storeys.iter().filter_map(|s| s.global_id.as_ref()))
        .chain(model.elements.iter().map(|e| &e.global_id))
        .chain(model.elements.iter().flat_map(|e| e.openings.iter().map(|o| &o.global_id)))
        .cloned()
        .collect();
    let mut used_ids = written_ids.clone();
    used_ids.extend(doc.ifc_proxy_ids.values().cloned());
    let mut taken: HashSet<String> = model.elements.iter().map(|e| e.source.clone()).collect();
    for (at, body) in bodies.iter().enumerate() {
        let Some(body_geometry) = geometry_by_body.get(at).filter(|_| !written.contains(&at)) else { continue };
        let mut source = body.name.clone();
        let mut n = 1;
        while !taken.insert(source.clone()) {
            n += 1;
            source = format!("{} ({n})", body.name);
        }
        let path = frames.get(&body.name).ok_or_else(|| IoError::Invalid(format!("body {} has no persistent placement", body.name)))?;
        let key = solidcraft_doc::ifc::proxy_key(doc, body, path)?;
        let id = match doc.ifc_proxy_ids.get(&key) {
            Some(id) => id.clone(),
            None => {
                let id = (0..used_ids.len().saturating_add(1))
                    .map(|_| ids.next_id())
                    .find(|id| used_ids.insert(id.clone()))
                    .ok_or_else(|| IoError::Invalid("no free IFC proxy identity".into()))?;
                allocated.push((key, id.clone()));
                id
            }
        };
        if !written_ids.insert(id.clone()) {
            return Err(IoError::Invalid(format!("body {} has a duplicate IFC proxy identity", body.name)));
        }
        let mut element = Element::new(id, source.clone(), ElementClass::Proxy);
        let look = look_now(doc, body, None, None);
        element.looks = look
            .as_ref()
            .map(|look| vec![Some(look.clone()); body_geometry.meshes.len() + usize::from(body_geometry.brep.is_some())])
            .unwrap_or_default();
        model.elements.push(element);
        let mut out = ExportElement { source, ..Default::default() };
        if let Some(brep) = &body_geometry.brep {
            out.breps.push(ExportBrep { body_index: 0, brep: brep.clone() });
        }
        out.meshes.clone_from(&body_geometry.meshes);
        out.mesh_body_indices = (0..out.meshes.len()).collect();
        geometry.push(out);
    }
    let text =
        solidcraft_ifc::export_ifc(&ExportInput { model: &model, geometry, version, file_name: file_name.to_string() }).map_err(IoError::Invalid)?;
    doc.ifc_proxy_ids.extend(allocated);
    Ok((text.into_bytes(), warnings))
}

/// The body as an IFC advanced B-rep, through the kernel's STEP writer.
fn native_brep(body: &ModelBody) -> std::result::Result<NativeBrep, String> {
    use solidcraft_kernel::api::exchange::Surface;
    let text = solidcraft_kernel::step_brep_with_forms(body.body.record(), &body.name, |surface| {
        matches!(surface, Surface::Cone { .. } | Surface::PlacedRevolution { .. })
    })
    .map_err(|error| error.to_string())?;
    native_brep_from_step(&text)
}

fn native_brep_from_step(text: &str) -> std::result::Result<NativeBrep, String> {
    use solidcraft_ifc::step::StepEntity;
    use solidcraft_kernel::services::p21::{self, Entity, Param};
    use std::collections::{BTreeMap, BTreeSet, HashSet};

    fn value(param: &Param) -> std::result::Result<solidcraft_ifc::step::StepValue, String> {
        use solidcraft_ifc::step::StepValue;
        Ok(match param {
            Param::Int(value) => StepValue::Integer(*value),
            Param::Real(value) => StepValue::Real(*value),
            Param::Str(value) => StepValue::Str(value.clone()),
            Param::Enum(value) => StepValue::Enum(value.clone()),
            Param::Ref(id) => StepValue::Ref(*id),
            Param::List(values) => StepValue::List(values.iter().map(value).collect::<std::result::Result<_, _>>()?),
            Param::Typed(name, values) => {
                let inner = match values.as_slice() {
                    [one] => value(one)?,
                    many => StepValue::List(many.iter().map(value).collect::<std::result::Result<_, _>>()?),
                };
                StepValue::Typed(name.clone(), Box::new(inner))
            }
            Param::Null => StepValue::Null,
            Param::Derived => StepValue::Derived,
            Param::Binary(_) => return Err("binary value in a native B-rep is unsupported".into()),
        })
    }

    fn complex_entity(id: u64, entity: &Entity) -> std::result::Result<StepEntity, String> {
        let record = |name: &str| entity.record(name);
        let representation_name = || {
            record("REPRESENTATION_ITEM")
                .and_then(|params| params.first())
                .and_then(Param::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("complex STEP entity #{id} has no representation-item name"))
        };
        let flatten = |name: &str, records: &[&str]| -> std::result::Result<StepEntity, String> {
            let mut attrs = vec![solidcraft_ifc::step::StepValue::Str(representation_name()?)];
            for record_name in records {
                let params = record(record_name).ok_or_else(|| format!("complex STEP entity #{id} lacks {record_name}"))?;
                attrs.extend(params.iter().map(value).collect::<std::result::Result<Vec<_>, _>>()?);
            }
            Ok(StepEntity { id, name: name.into(), attrs })
        };

        if entity.has("RATIONAL_B_SPLINE_CURVE") {
            return flatten("RATIONAL_B_SPLINE_CURVE_WITH_KNOTS", &["B_SPLINE_CURVE", "B_SPLINE_CURVE_WITH_KNOTS", "RATIONAL_B_SPLINE_CURVE"]);
        }
        if entity.has("RATIONAL_B_SPLINE_SURFACE") {
            return flatten(
                "RATIONAL_B_SPLINE_SURFACE_WITH_KNOTS",
                &["B_SPLINE_SURFACE", "B_SPLINE_SURFACE_WITH_KNOTS", "RATIONAL_B_SPLINE_SURFACE"],
            );
        }
        Err(format!("complex STEP entity #{id} cannot be represented in IFC"))
    }

    fn references(param: &Param, out: &mut Vec<u64>) {
        match param {
            Param::Ref(id) => out.push(*id),
            Param::List(values) | Param::Typed(_, values) => values.iter().for_each(|value| references(value, out)),
            _ => {}
        }
    }

    fn visit(
        id: u64,
        entities: &BTreeMap<u64, Entity>,
        reachable: &mut BTreeSet<u64>,
        visiting: &mut HashSet<u64>,
        depth: usize,
    ) -> std::result::Result<(), String> {
        if reachable.contains(&id) {
            return Ok(());
        }
        if depth > solidcraft_ifc::export::MAX_GEOMETRY_DEPTH {
            return Err(format!("STEP geometry exceeds {} reference levels at #{id}", solidcraft_ifc::export::MAX_GEOMETRY_DEPTH));
        }
        if !visiting.insert(id) {
            return Err(format!("STEP geometry has a reference cycle at #{id}"));
        }
        let entity = entities.get(&id).ok_or_else(|| format!("STEP geometry refers to missing entity #{id}"))?;
        let mut refs = Vec::new();
        if !entity.is_complex() && matches!(entity.name(), "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE") {
            // Only its 3D curve goes to IFC; its pcurves stay behind.
            entity.params().get(1).into_iter().for_each(|param| references(param, &mut refs));
        } else {
            entity.records.iter().flat_map(|record| &record.params).for_each(|param| references(param, &mut refs));
        }
        for reference in refs {
            visit(reference, entities, reachable, visiting, depth + 1)?;
        }
        visiting.remove(&id);
        reachable.insert(id);
        Ok(())
    }

    let exchange = p21::parse(text).map_err(|error| format!("STEP B-rep parse failed: {error}"))?;
    let roots: Vec<u64> = exchange
        .entities
        .iter()
        .filter(|(_, entity)| matches!(entity.name(), "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS" | "SHELL_BASED_SURFACE_MODEL"))
        .map(|(id, _)| *id)
        .collect();
    if roots.is_empty() {
        return Err("STEP export has no solid or shell geometry".into());
    }

    let mut reachable = BTreeSet::new();
    let mut visiting = HashSet::new();
    for root in &roots {
        visit(*root, &exchange.entities, &mut reachable, &mut visiting, 0)?;
    }
    let entities = reachable
        .into_iter()
        .map(|id| {
            let entity = exchange.entities.get(&id).ok_or_else(|| format!("STEP geometry refers to missing entity #{id}"))?;
            let converted = if entity.is_complex() {
                complex_entity(id, entity)?
            } else {
                StepEntity { id, name: entity.name().into(), attrs: entity.params().iter().map(value).collect::<std::result::Result<_, _>>()? }
            };
            Ok(converted)
        })
        .collect::<std::result::Result<Vec<_>, String>>()?;
    NativeBrep::from_entities(entities)
}

/// The look a body is written in: the one the design shows it in now. `None` leaves it to its
/// element's material, when that (`follows`) already looks the same; a look the file gave it
/// (`stored`) keeps its name while the body still looks so.
fn look_now(doc: &Document, body: &ModelBody, stored: Option<&Look>, follows: Option<&Look>) -> Option<Look> {
    let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let now = match doc.model_body_look(body) {
        Some(look) => Look { name: look.name, rgb: look.color, opacity: (look.opacity.clamp(0.0, 1.0) * 100.0).round() / 100.0 },
        None => Look { name: String::new(), rgb: doc.body_color(body)?.map(to8), opacity: 1.0 },
    };
    match (stored, follows) {
        (Some(stored), _) if stored.same_as(&now) => Some(stored.clone()),
        (None, Some(follows)) if follows.same_as(&now) => None,
        _ => Some(now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_ifc::step::{StepFile, StepValue};
    use solidcraft_ifc::{Element, ElementClass, ExportInput, GlobalId};
    use solidcraft_kernel::api::Vec3;

    #[test]
    fn native_step_graph_is_bounded_before_converting_its_entities() {
        let mut lines = vec!["#1=MANIFOLD_SOLID_BREP('',#2);".to_string()];
        for id in 2..140 {
            lines.push(format!("#{id}=OPEN_SHELL('',(#{}));", id + 1));
        }
        lines.push("#140=OPEN_SHELL('',());".into());
        let text = solidcraft_ifc::step::file_text("AUTOMOTIVE_DESIGN", "nested.step", &lines);
        let error = native_brep_from_step(&text).unwrap_err();
        assert!(error.contains("reference levels"), "{error}");
    }

    fn step_of(name: &str, body: &solidcraft_kernel::Body) -> String {
        solidcraft_kernel::step_export_bodies(
            &[solidcraft_kernel::ExportBody { name: name.into(), body, color: None }],
            &solidcraft_kernel::StepHeader::default(),
        )
        .unwrap()
    }

    fn document_for(state: &mut ModelState) -> Document {
        let mut doc = Document::default();
        for body in &mut state.bodies {
            body.feature = doc.add_feature(solidcraft_doc::FeatureKind::MeshImport { file: String::new(), meshes: vec![] }, None).unwrap();
            doc.feature_mut(body.feature).unwrap().body_names = vec![body.name.clone()];
        }
        doc
    }

    #[test]
    fn nested_mesh_items_are_not_voids_unless_the_source_body_owns_them() {
        let points = [[0., 0., 0.], [10., 0., 0.], [0., 10., 0.], [0., 0., 10.], [1., 1., 1.], [2., 1., 1.], [1., 2., 1.], [1., 1., 2.]];
        let faces = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
        let triangles: Vec<_> = faces.into_iter().chain(faces.map(|[a, b, c]| [a + 4, c + 4, b + 4])).collect();
        let body = solidcraft_kernel::Body::from_packed_mesh(&points, &triangles, &[]).unwrap();
        let mut state = ModelState::default();
        state.bodies.push(ModelBody::new("Assembly".into(), body, 1));
        let mut doc = document_for(&mut state);
        for owns_void in [false, true] {
            let mut element = Element::new(GlobalId::from_u128(1), "Assembly", ElementClass::Proxy);
            if owns_void {
                element.cavity_bodies.push("Assembly".into());
            }
            doc.ifc = solidcraft_doc::ifc::IfcData::new(IfcModel { elements: vec![element], ..Default::default() });
            let (bytes, warnings) = export_ifc(&mut doc, &state, &state, IfcVersion::Ifc4, "nested.ifc", MeshQuality::Standard).unwrap();
            assert!(warnings.is_empty());
            let file = solidcraft_ifc::step::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
            assert_eq!(file.of_type("IFCCSGSOLID").count(), usize::from(owns_void));
            assert_eq!(file.of_type("IFCTRIANGULATEDFACESET").count(), if owns_void { 0 } else { 2 });
        }
    }

    #[test]
    fn an_unexpected_native_brep_fallback_is_reported_but_ifc2x3_tessellation_is_not() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let mut state = ModelState::default();
        state.bodies.push(ModelBody::new("Block".into(), body, 1));
        let mut doc = document_for(&mut state);
        let failure = |_: &ModelBody| Err("unsupported test topology".into());
        for version in [IfcVersion::Ifc4, IfcVersion::Ifc4x3, IfcVersion::Ifc2x3] {
            let (bytes, warnings) = export_with_brep(&mut doc, &state, &state, version, "fallback.ifc", MeshQuality::Standard, failure).unwrap();
            assert!(!bytes.is_empty());
            let file = solidcraft_ifc::step::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
            assert_body_subcontext(&file);
            if version == IfcVersion::Ifc2x3 {
                assert!(warnings.is_empty(), "{warnings:?}");
            } else {
                assert_eq!(warnings.len(), 1);
                assert!(warnings[0].contains("Block") && warnings[0].contains("unsupported test topology"), "{warnings:?}");
            }
        }
    }

    #[test]
    fn a_proxy_without_a_persistent_body_slot_is_refused_instead_of_using_its_name() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let mut state = ModelState::default();
        state.bodies.push(ModelBody::new("Block".into(), body, 1));
        let mut doc = document_for(&mut state);
        doc.features[0].body_names.clear();
        let error = export_ifc(&mut doc, &state, &state, IfcVersion::Ifc4, "missing.ifc", MeshQuality::Standard).unwrap_err();
        assert!(error.to_string().contains("no saved body slot"), "{error}");
        assert!(doc.ifc_proxy_ids.is_empty());
    }

    /// `body` as the advanced B-rep of an IFC4 member, checked against IFC4's B-rep rules.
    fn ifc4_brep(name: &str, body: &solidcraft_kernel::Body) -> StepFile {
        let brep = native_brep_from_step(&step_of(name, body)).unwrap();
        let mut model = IfcModel::default();
        model.elements.push(Element::new(GlobalId::from_u128(1), name, ElementClass::Member));
        let text = solidcraft_ifc::export_ifc(&ExportInput {
            model: &model,
            geometry: vec![ExportElement { source: name.into(), breps: vec![ExportBrep { body_index: 0, brep }], ..Default::default() }],
            version: IfcVersion::Ifc4,
            file_name: format!("{name}.ifc"),
        })
        .expect("valid IFC fixture");
        let file = solidcraft_ifc::step::parse(&text).unwrap();
        assert_advanced_brep_rules(&file);
        file
    }

    /// IFC4's `IfcAdvancedBrep.HasAdvancedFaces` and `IfcAdvancedFace.ApplicableSurface` and
    /// `ApplicableEdgeCurves`, voids that are closed shells, and no pcurve or 2D context beside
    /// the file's model context and Body subcontext.
    fn assert_advanced_brep_rules(file: &StepFile) {
        let named = |value: &StepValue| file.deref(value).map(|entity| entity.name.clone()).unwrap_or_default();
        for edge in file.of_type("IFCEDGECURVE") {
            let curve = named(edge.attr(2));
            assert!(
                matches!(
                    curve.as_str(),
                    "IFCLINE" | "IFCCIRCLE" | "IFCELLIPSE" | "IFCPOLYLINE" | "IFCBSPLINECURVEWITHKNOTS" | "IFCRATIONALBSPLINECURVEWITHKNOTS"
                ),
                "edge #{} on {curve}",
                edge.id
            );
        }
        for face in file.of_type("IFCADVANCEDFACE") {
            let surface = named(face.attr(1));
            assert!(
                matches!(
                    surface.as_str(),
                    "IFCPLANE"
                        | "IFCCYLINDRICALSURFACE"
                        | "IFCSPHERICALSURFACE"
                        | "IFCTOROIDALSURFACE"
                        | "IFCBSPLINESURFACEWITHKNOTS"
                        | "IFCRATIONALBSPLINESURFACEWITHKNOTS"
                ),
                "face #{} on {surface}",
                face.id
            );
        }
        let mut shells: Vec<&StepValue> = file.of_type("IFCADVANCEDBREP").map(|brep| brep.attr(0)).collect();
        for brep in file.of_type("IFCADVANCEDBREPWITHVOIDS") {
            shells.push(brep.attr(0));
            shells.extend(brep.attr(1).as_list().unwrap_or_default());
        }
        for shell in shells {
            assert_eq!(named(shell), "IFCCLOSEDSHELL");
            let faces = file.deref(shell).and_then(|shell| shell.attr(0).as_list()).unwrap_or_default();
            assert!(!faces.is_empty());
            assert!(faces.iter().all(|face| named(face) == "IFCADVANCEDFACE"));
        }
        for kind in ["IFCPCURVE", "IFCSURFACECURVE", "IFCSEAMCURVE", "IFCDEFINITIONALREPRESENTATION", "IFCORIENTEDCLOSEDSHELL"] {
            assert_eq!(file.of_type(kind).count(), 0, "{kind}");
        }
        assert_body_subcontext(file);
    }

    fn assert_body_subcontext(file: &StepFile) {
        let contexts: Vec<_> = file.of_type("IFCGEOMETRICREPRESENTATIONCONTEXT").collect();
        let subcontexts: Vec<_> = file.of_type("IFCGEOMETRICREPRESENTATIONSUBCONTEXT").collect();
        assert_eq!(contexts.len(), 1);
        assert_eq!(subcontexts.len(), 1);

        let body = subcontexts[0];
        assert_eq!(body.attr(0).as_str(), Some("Body"));
        assert_eq!(body.attr(1).as_str(), Some("Model"));
        assert_eq!(body.attr(6).as_ref_id(), Some(contexts[0].id));
        assert_eq!(body.attr(8).as_enum(), Some("MODEL_VIEW"));
        assert!(
            file.of_type("IFCSHAPEREPRESENTATION").all(|representation| representation.attr(0).as_ref_id() == Some(body.id)),
            "shape representations must use the Body subcontext"
        );
    }

    #[test]
    fn kernel_solid_exports_as_ifc_advanced_brep_not_triangles() {
        let body = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        // The kernel's STEP edges carry pcurves, which IFC's advanced faces do without.
        assert!(step_of("Block", &body).contains("PCURVE("));
        let file = ifc4_brep("Block", &body);
        assert_eq!(file.of_type("IFCADVANCEDBREP").count(), 1);
        assert_eq!(file.of_type("IFCADVANCEDFACE").count(), 6);
        assert_eq!(file.of_type("IFCPLANE").count(), 6);
        assert_eq!(file.of_type("IFCEDGECURVE").count(), 12);
        assert_eq!(file.of_type("IFCTRIANGULATEDFACESET").count(), 0);
        assert!(file.of_type("IFCADVANCEDBREP").all(|brep| brep.attrs.len() == 1));
        assert!(file.of_type("IFCCARTESIANPOINT").all(|point| point.attrs.len() == 1));
    }

    #[test]
    fn kernel_cylinder_exports_as_ifc_cylindrical_surface_not_triangles() {
        let body = solidcraft_kernel::cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 5.0, 20.0).unwrap();
        let file = ifc4_brep("Cylinder", &body);
        assert_eq!(file.of_type("IFCADVANCEDBREP").count(), 1);
        assert_eq!(file.of_type("IFCCYLINDRICALSURFACE").count(), 1);
        assert!(file.of_type("IFCCIRCLE").count() >= 2);
        assert_eq!(file.of_type("IFCTRIANGULATEDFACESET").count(), 0);
    }

    #[test]
    fn a_void_is_written_as_the_closed_shell_it_is() {
        let outer = solidcraft_kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let inner = solidcraft_kernel::box_solid(Vec3::new(3.0, 3.0, 3.0), Vec3::new(7.0, 7.0, 7.0)).unwrap();
        let hollow = solidcraft_kernel::boolean(&outer, &inner, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        assert!(step_of("Hollow", &hollow).contains("ORIENTED_CLOSED_SHELL("));
        let file = ifc4_brep("Hollow", &hollow);
        assert_eq!(file.of_type("IFCADVANCEDBREPWITHVOIDS").count(), 1);
        assert_eq!(file.of_type("IFCCLOSEDSHELL").count(), 2);
        assert_eq!(file.of_type("IFCADVANCEDFACE").count(), 12);
    }

    #[test]
    fn cone_and_curved_revolution_keep_their_exact_faces() {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2};
        let triangle = Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(0.0, 10.0)]), holes: vec![] };
        let cone =
            solidcraft_kernel::revolve(&Plane::XY, &[triangle], Vec2::new(0.0, 0.0), Vec2::new(0.0, 1.0), std::f64::consts::TAU).unwrap().remove(0);
        let step = step_of("Cone", &cone);
        assert!(step.contains("CONICAL_SURFACE(") || step.contains("SURFACE_OF_REVOLUTION("), "{step}");
        // An annular profile with a bowed outer edge, not another elementary quadric.
        let (a, b, c, d) = (Vec2::new(2.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 10.0), Vec2::new(2.0, 10.0));
        let ring = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a, b },
                    Seg2::Cubic { p0: b, p1: Vec2::new(8.0, 3.0), p2: Vec2::new(7.0, 7.0), p3: c },
                    Seg2::Line { a: c, b: d },
                    Seg2::Line { a: d, b: a },
                ],
            },
            holes: vec![],
        };
        let plane = Plane { origin: Vec3::new(2000.0, -3100.0, 4500.0), ..Plane::XY };
        let curved = solidcraft_kernel::revolve(&plane, &[ring], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().remove(0);
        let mut world = ModelState::default();
        world.bodies = vec![ModelBody::new("Cone".into(), cone, 1), ModelBody::new("Revolution".into(), curved, 2)];
        let mut doc = document_for(&mut world);
        for version in [IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
            let (bytes, warnings) = export_ifc(&mut doc, &world, &world, version, "revolved.ifc", MeshQuality::Standard).unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            let file = solidcraft_ifc::step::parse(std::str::from_utf8(&bytes).unwrap()).unwrap();
            assert_advanced_brep_rules(&file);
            assert_eq!(file.of_type("IFCADVANCEDBREP").count(), 2);
            assert!(file.of_type("IFCRATIONALBSPLINESURFACEWITHKNOTS").count() >= 2);
            assert_eq!(file.of_type("IFCPOLYGONALFACESET").count() + file.of_type("IFCTRIANGULATEDFACESET").count(), 0);
            for v in file.of_type("IFCVERTEXPOINT") {
                let xyz = file.deref(v.attr(0)).unwrap().attr(0).as_list().unwrap();
                assert!(xyz.iter().all(|c| c.as_f64().unwrap().abs() < 20.0), "{xyz:?}");
            }
            if let Some(dir) = std::env::var_os("IFC_VALIDATION_DIR") {
                std::fs::write(std::path::Path::new(&dir).join(format!("revolved-{version:?}.ifc")), bytes).unwrap();
            }
        }
    }

    #[test]
    fn curved_bodies_come_back_whole_and_where_they_were_from_their_own_export() {
        use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2};
        // A column, whose rims are edges that are whole circles, away from the origin.
        let column = solidcraft_kernel::cylinder(Vec3::new(-400.0, 250.0, 1200.0), Vec3::new(0.0, 0.0, 1.0), 150.0, 3000.0).unwrap();
        let (a, b, c, d) = (Vec2::new(2.0, 0.0), Vec2::new(5.0, 0.0), Vec2::new(5.0, 10.0), Vec2::new(2.0, 10.0));
        let ring = Region2 {
            outer: Loop2 {
                segs: vec![
                    Seg2::Line { a, b },
                    Seg2::Cubic { p0: b, p1: Vec2::new(8.0, 3.0), p2: Vec2::new(7.0, 7.0), p3: c },
                    Seg2::Line { a: c, b: d },
                    Seg2::Line { a: d, b: a },
                ],
            },
            holes: vec![],
        };
        let plane = Plane { origin: Vec3::new(2000.0, -3100.0, 4500.0), ..Plane::XY };
        let curved = solidcraft_kernel::revolve(&plane, &[ring], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap().remove(0);
        // A block with a round cavity: a void on a curved surface.
        let block = solidcraft_kernel::box_solid(Vec3::new(5000.0, 0.0, 0.0), Vec3::new(5100.0, 100.0, 100.0)).unwrap();
        let ball = solidcraft_kernel::sphere(Vec3::new(5050.0, 50.0, 50.0), 30.0).unwrap();
        let hollow = solidcraft_kernel::boolean(&block, &ball, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
        let expected: Vec<_> = [("Column", &column), ("Revolution", &curved), ("Hollow", &hollow)]
            .map(|(name, body)| (name, body.volume_at(0.0).unwrap(), body.exact_bounds().unwrap()))
            .into();
        let mut world = ModelState::default();
        world.bodies = vec![
            ModelBody::new("Column".into(), column, 1),
            ModelBody::new("Revolution".into(), curved, 2),
            ModelBody::new("Hollow".into(), hollow, 3),
        ];
        let mut doc = document_for(&mut world);
        for version in [IfcVersion::Ifc4, IfcVersion::Ifc4x3] {
            let (bytes, warnings) = export_ifc(&mut doc, &world, &world, version, "round-trip.ifc", MeshQuality::Standard).unwrap();
            assert!(warnings.is_empty(), "{warnings:?}");
            let text = std::str::from_utf8(&bytes).unwrap();
            for entity in ["IFCCYLINDRICALSURFACE(", "IFCRATIONALBSPLINESURFACEWITHKNOTS(", "IFCADVANCEDBREPWITHVOIDS(", "IFCSPHERICALSURFACE("] {
                assert!(text.contains(entity), "{version:?}: no {entity}");
            }
            assert!(!text.contains("FACESET("), "{version:?}: a body was written as a mesh");
            let built = solidcraft_ifc::build(text).unwrap();
            assert!(built.issues.is_empty(), "{version:?}: {:?}", built.issues);
            assert_eq!(built.bodies.len(), expected.len());
            for (name, volume, bounds) in &expected {
                let body = built.bodies.iter().find(|body| body.name.starts_with(name)).unwrap_or_else(|| panic!("{name} is missing"));
                let solidcraft_ifc::Shape::Mesh(mesh) = &body.shape else { panic!("{name} is not a mesh") };
                assert!(mesh.is_closed(), "{version:?}: {name} is open");
                assert!((mesh.volume_mm3() - volume).abs() < 0.01 * volume, "{version:?}: {name} {} mm³, not {volume}", mesh.volume_mm3());
                let (min, max) = mesh.bounds().unwrap();
                let span = bounds.max - bounds.min;
                let tolerance = 0.01 * span.x.max(span.y).max(span.z);
                let want = [bounds.min.x, bounds.min.y, bounds.min.z, bounds.max.x, bounds.max.y, bounds.max.z];
                for (got, want) in min.into_iter().chain(max).zip(want) {
                    assert!((got - want).abs() < tolerance, "{version:?}: {name} spans {min:?}..{max:?}, not {bounds:?}");
                }
            }
        }
    }
}
