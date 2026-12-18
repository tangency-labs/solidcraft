//! Build an editable SolidCraft document from a SprutCAM OSD stream.
use serde_json::{Value, json};
use solidcraft_doc::Document;
use solidcraft_osd::{
    Mesh,
    attributes::{self, Attributes},
    bores, bosses, interface, planar, repair, revolution, rim, sheets, solid, turned,
};

// Large single drawings have a separate, bounded mesh path. Assemblies still
// use the reconstruction budget per drawing and the original combined limit.
pub const MAX_BYTES: usize = solidcraft_osd::MAX_MESH_BYTES;
pub(super) const MAX_ASSEMBLY_BYTES: usize = 4 * solidcraft_osd::MAX_BYTES;

/// Read the selected representation and report any recovery or retained open geometry.
pub fn read(bytes: &[u8], file: &str, solid: bool) -> Result<(Document, Value), String> {
    solidcraft_kernel::guard("OSD import", || Ok(read_document(bytes, file, solid))).map_err(|error| error.to_string())?
}

fn read_document(bytes: &[u8], file: &str, solid: bool) -> Result<(Document, Value), String> {
    if bytes.len() > MAX_BYTES {
        return Err("OSD exceeds the 80 MiB import limit".into());
    }
    if let Some(parts) = drawing_parts(bytes) {
        if bytes.len() > MAX_ASSEMBLY_BYTES {
            return Err("OSD assembly exceeds the 64 MiB import limit".into());
        }
        if parts.is_empty() {
            return Err(format!("OSD exceeds the limit of {} bodies", solidcraft_kernel::IMPORT_MAX_BODIES));
        }
        return read_parts(bytes, file, solid, &parts);
    }
    if bytes.len() > solidcraft_osd::MAX_BYTES {
        return large_mesh_document(bytes, file, solid);
    }
    let (design, report) = design(bytes, file, solid)?;
    let doc = Document::from_json(&design.to_string()).map_err(|e| e.to_string())?;
    Ok((doc, report))
}

// Keep the large arrays out of the JSON feature builder. In particular, a
// million triangles can carry nine million floating-point normal components.
fn large_mesh_document(bytes: &[u8], file: &str, solid: bool) -> Result<(Document, Value), String> {
    let name = std::path::Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or("OSD");
    let groups = solidcraft_osd::decode_large_mesh(bytes, name)?;
    let mut meshes = Vec::with_capacity(groups.len());
    let mut count = 0;
    for mut group in groups {
        let (faces, triangles) = group.take_triangle_indices()?;
        count += faces;
        meshes.push(solidcraft_doc::MeshData {
            name: group.name,
            positions: group.positions.into_iter().map(f64::from).collect(),
            triangles,
            corner_normals: group.corner_normals.into_iter().map(f64::from).collect(),
            fan_diagonals: Default::default(),
            color: group.color.map(|rgb| rgb.map(|c| c as f32)),
        });
    }
    let mut doc = Document::new(name);
    let component = doc.add_component(Some(name), 0).map_err(|e| e.to_string())?;
    let names = meshes.iter().map(|mesh| mesh.name.clone()).collect();
    let kind = solidcraft_doc::FeatureKind::MeshImport { file: file.into(), meshes };
    let id = doc.add_feature_in(kind, Some(name), component).map_err(|e| e.to_string())?;
    doc.feature_mut(id).ok_or("Missing OSD mesh feature")?.body_names = names;
    let mut items = Vec::new();
    if solid {
        items.push(json!({
            "severity": "degraded", "subject": name, "code": "large_drawing_mesh",
            "title": "Retained the source mesh",
            "message": "This drawing exceeds the 16 MiB solid reconstruction limit. Its triangles were imported as a mesh."
        }));
    }
    Ok((doc, json!({"summary": format!("Imported {count} triangles"), "items": items})))
}

#[cfg(test)]
#[test]
fn large_osd_mesh_keeps_colours_and_normals_and_reports_a_solid_fallback() {
    // Exercise the direct document builder without a multi-megabyte fixture.
    let mut bytes = vec![0_u8; 170];
    let signature = b"+SprutCAM: OpenGL stream file (version 2.00)";
    bytes[..signature.len()].copy_from_slice(signature);
    bytes[101..106].copy_from_slice(&[2, 0, 0, 0, 6]);
    bytes.push(7);
    for i in 0..16 {
        bytes.extend(if i % 5 == 0 { 1_f64 } else { 0_f64 }.to_le_bytes());
    }
    bytes.extend([5, 1, 0, 4, 0, 0, 0]);
    for (op, xyz) in [(4, [1_f32, 0., 0.]), (2, [0., 0., 1.]), (3, [0., 0., 0.]), (3, [2., 0., 0.]), (3, [0., 2., 0.])] {
        bytes.push(op);
        bytes.extend(xyz.into_iter().flat_map(f32::to_le_bytes));
    }
    bytes.extend([1, 5, 0]);
    let (doc, report) = large_mesh_document(&bytes, "plate.osd", true).unwrap();
    assert_eq!(report["items"][0]["code"], "large_drawing_mesh");
    let solidcraft_doc::FeatureKind::MeshImport { meshes, .. } = &doc.features[0].kind else {
        panic!("Expected an imported mesh");
    };
    assert_eq!(meshes.len(), 1);
    assert_eq!(meshes[0].color, Some([1., 0., 0.]));
    assert_eq!(&*meshes[0].triangles, &[0, 1, 2]);
    assert_eq!(&*meshes[0].corner_normals, &[0., 0., 1., 0., 0., 1., 0., 0., 1.]);
    let (_, explicit) = large_mesh_document(&bytes, "plate.osd", false).unwrap();
    assert_eq!(explicit["items"], json!([]));
}

// A new fill pass after a completed outline starts a separate drawing. Inspect
// record boundaries only; marker bytes can also occur inside a coordinate.
fn drawing_parts(bytes: &[u8]) -> Option<Vec<std::ops::Range<usize>>> {
    if bytes.len() > MAX_BYTES || bytes.get(299..301)? != [5, 1] {
        return None;
    }
    let mut at = 299;
    let mut starts = Vec::new();
    let mut pass = None;
    while let Some(&opcode) = bytes.get(at) {
        let len = match opcode {
            0 => 5,
            1 => 1,
            2..=4 => 13,
            8 => 49,
            9 => 73,
            10 => 105,
            5 => {
                let next = *bytes.get(at + 1)?;
                match (pass, next) {
                    (None | Some(0), 1) if starts.len() < solidcraft_kernel::IMPORT_MAX_BODIES => starts.push(at),
                    (Some(0), 1) => return Some(Vec::new()),
                    (Some(1), 0) => (),
                    _ => return None,
                }
                pass = Some(next);
                2
            }
            _ => return None,
        };
        at += len;
    }
    if at != bytes.len() || pass != Some(0) || starts.len() < 2 {
        return None;
    }
    starts.push(at);
    Some(starts.windows(2).map(|w| w[0]..w[1]).collect())
}

fn read_parts(bytes: &[u8], file: &str, solid: bool, parts: &[std::ops::Range<usize>]) -> Result<(Document, Value), String> {
    let prefix = bytes.get(..299).ok_or("Incomplete OSD header")?;
    let stem = std::path::Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or("OSD");
    let mut result: Option<Document> = None;
    let mut items = Vec::new();
    let mut param = 0;
    for (i, range) in parts.iter().enumerate() {
        if range.len() > solidcraft_osd::MAX_BYTES - prefix.len() {
            return Err(format!("OSD drawing {} exceeds the 16 MiB limit", i + 1));
        }
        let mut block = prefix.to_vec();
        block.extend_from_slice(bytes.get(range.clone()).ok_or("Invalid OSD body range")?);
        let label = format!("{stem} {}.osd", i + 1);
        let (design, report) = design_part(&block, &label, solid, true)?;
        let mut part = Document::from_json(&design.to_string()).map_err(|e| e.to_string())?;
        if let Some(v) = report["items"].as_array() {
            items.extend(v.iter().cloned());
        }
        let doc = result.get_or_insert_with(|| {
            let mut first = part.clone();
            first.name = stem.to_owned();
            if let Some(component) = first.components.first_mut() {
                component.name = stem.to_owned();
            }
            if let Some(occurrence) = first.occurrences.first_mut() {
                occurrence.name = format!("{stem}:1");
            }
            first.next_id = 3;
            first.features.clear();
            first.appearances = Default::default();
            first
        });
        let ids = part
            .features
            .iter()
            .map(|f| {
                let id = doc.next_id;
                doc.next_id += 1;
                (f.id, id)
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let names = part.features.iter().map(|f| (f.name.clone(), format!("{} · {}", i + 1, f.name))).collect();
        for mut feature in part.features {
            feature.kind.remap_refs(&ids, &names);
            feature.id = *ids.get(&feature.id).ok_or("Missing OSD feature id")?;
            feature.name = format!("{} · {}", i + 1, feature.name);
            for name in &mut feature.param_names {
                param += 1;
                *name = format!("d{param}");
            }
            doc.features.push(feature);
        }
        doc.appearances.bodies.append(&mut part.appearances.bodies);
        doc.appearances.faces.append(&mut part.appearances.faces);
    }
    Ok((result.ok_or("Empty OSD assembly")?, json!({"summary":format!("Imported {} independent OSD drawings", parts.len()),"items":items})))
}

fn planar_step(faces: &sheets::DrawnPolygons) -> Option<String> {
    let reads_closed = |step: &str| {
        solidcraft_kernel::step_import_shared(step)
            .is_ok_and(|read| matches!(read.bodies.as_slice(), [body] if body.closed && !body.body.is_surface()))
    };
    // Small departures from the face plane need the normal import tolerance.
    // Try finer sewing only if the kernel actually opened the verified shell.
    let standard = sheets::to_step(faces, false);
    if !faces.closed || reads_closed(&standard) {
        return Some(standard);
    }
    let fine = sheets::to_step(faces, true);
    reads_closed(&fine).then_some(fine)
}

fn design(bytes: &[u8], file: &str, solid: bool) -> Result<(Value, Value), String> {
    design_part(bytes, file, solid, false)
}

fn design_part(bytes: &[u8], file: &str, solid: bool, grouped: bool) -> Result<(Value, Value), String> {
    let (mesh, circles, arcs, attrs) = solidcraft_osd::decode(bytes)?;
    let name = std::path::Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or("Mesh");
    let mut looks = serde_json::Map::new();
    let mut face_looks = Vec::new();
    let report = display_report(name, &attrs);
    if !solid {
        return surface_document(mesh, attrs, name, file, report, None);
    }
    // Sewing hundreds of individual plane records through STEP can take minutes
    // even for a small faceted solid. Use the normal solid converter when both
    // the recorded boundaries and the triangle shell close independently.
    const MAX_STEP_PLANES: usize = 512;
    let polygons = sheets::drawn_polygons(&mesh, &attrs);
    let large = mesh.indices.len() > 150000;
    let dense = !large && attrs.draw_ends.len() > MAX_STEP_PLANES && polygons.as_ref().is_some_and(|faces| faces.closed);
    // Two adjacent planes may split a shared boundary at different vertices.
    // Prefer their closed fill over a sheet only if no relief had to be added.
    let split_edges = !large && polygons.as_ref().is_some_and(|faces| !faces.closed);
    // Keep source vertices where possible. Snapping the entire drawing to
    // the preparation grid can merge distinct loops on narrow planar faces.
    let repaired = if dense { repair::closed_drawing(&mesh).map(|part| vec![part]) } else { None };
    let prepared = if (dense && repaired.is_none()) || split_edges { solid::prepare(&mesh).ok().filter(|(_, relief)| *relief == 0) } else { None };
    let use_fill = prepared.is_some() || repaired.is_some();
    if !use_fill
        && let Some(faces) = polygons
        && let Some(step) = planar_step(&faces)
    {
        let closed = faces.closed;
        let mut document = json!({"format":"solidcraft/76","name":name,"units":"mm","params":[],
            "components":[{"id":1,"identification_color_index":0,"name":name,"parent":0}],
            "occurrences":[{"id":2,"component":1,"parent":0,"name":format!("{name}:1"),"grounded":true,
                "transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]}],
            "features":[{"id":3,"component":1,"name":name,"body_names":[name],"type":"import","inserted":true,
                "file":"OSD planar boundaries.step","step":step}],"next_id":4,"next_component_color_index":1});
        attributes::assign(&mut looks, &mut face_looks, name, &attributes::paint(&mesh));
        document["appearances"] = json!({"bodies":looks,"faces":face_looks});
        return Ok((
            document,
            json!({"summary":if closed {"Closed solid from verified planar boundaries"} else {"Surface from verified planar boundaries"},"items":[report]}),
        ));
    }
    let mut repaired_shells = repaired.is_some();
    let mut assembly = if large { solid::assembly(&mesh) } else { repaired };
    // Mesh bodies export a fill and an ordinary outline without analytic hints.
    // Test each drawing independently, but don't invent relief or convert an
    // open drawing into a set of unrelated sheets.
    let plain = grouped && attrs.polygon_edges.is_empty() && attrs.edges.is_empty() && arcs.is_empty() && attrs.planar_triangles == 0;
    let prepared = if plain && assembly.is_none() {
        let Ok(result @ (_, 0)) = solid::prepare(&mesh) else {
            let reason = if large {
                "The drawing exceeds the solid converter limit of 50,000 triangles."
            } else {
                "The drawing has no verified closed triangle shell."
            };
            let warning = repair::surface_report(&mesh, name, reason);
            let (document, mut loss) = surface_document(mesh, attrs, name, file, report, None)?;
            loss["items"].as_array_mut().ok_or("Invalid OSD loss report")?.push(warning);
            return Ok((document, loss));
        };
        Some(result)
    } else {
        prepared
    };
    if large && assembly.is_none() {
        return surface_document(mesh, attrs, name, file, report, Some("The model exceeds the solid converter limit of 50,000 triangles."));
    }
    let display = attributes::paint(&mesh);
    let mut rotational = None;
    let mut arc_repair = false;
    let mut resampled_ring = false;
    let mut narrow_repair = false;
    let mut interface_repair = false;
    let (mut mesh, repaired) = if assembly.is_some() {
        (Mesh::default(), 0)
    } else {
        match prepared.map_or_else(|| solid::prepare(&mesh), Ok) {
            Ok(result) => {
                if repair::ambiguous_cavity(&result.0) {
                    return surface_document(
                        mesh,
                        attrs,
                        name,
                        file,
                        report,
                        Some("The enclosing solid for an inner shell could not be determined."),
                    );
                }
                result
            }
            Err(_reason) => {
                assembly = solid::assembly(&mesh).or_else(|| {
                    repaired_shells = true;
                    repair::shells(&mesh)
                });
                if assembly.is_none() {
                    rotational = revolution::profile(&mesh).map(|(axis, profile)| turned::revolution_features(axis, profile, name));
                }
                if assembly.is_none() && rotational.is_none() {
                    assembly = repair::circular_seams(&mesh, &arcs);
                    arc_repair = assembly.is_some();
                    if assembly.is_none() {
                        assembly = repair::narrow_seams(&mesh);
                        narrow_repair = assembly.is_some();
                    }
                    if assembly.is_none() {
                        assembly = interface::recover(&mesh);
                        interface_repair = assembly.is_some();
                    }
                    if assembly.is_none() {
                        assembly = repair::ring_seams(&mesh, &arcs);
                        resampled_ring = assembly.is_some();
                    }
                }
                if assembly.is_none() && rotational.is_none() {
                    return surface_document(
                        mesh,
                        attrs,
                        name,
                        file,
                        report,
                        Some("The source triangles could not be verified as a closed, consistently oriented shell."),
                    );
                }
                (Mesh::default(), 0)
            }
        }
    };
    let pure_revolution = rotational.is_some();
    let turned = if pure_revolution {
        rotational
    } else if assembly.is_none() {
        turned::recognize(&mesh, &arcs, name)
    } else {
        None
    };
    let faceted = turned.is_none() && assembly.is_none();
    let holes = if faceted { bores::reconstruct(&mut mesh, &circles) } else { Vec::new() };
    let bosses = if faceted { bosses::reconstruct(&mut mesh, &circles) } else { Vec::new() };
    let rims = if faceted { rim::reconstruct(&mut mesh, &circles) } else { Vec::new() };
    let count = mesh.indices.len() / 3;
    let points: Vec<f64> = if faceted && (repaired > 0 || !holes.is_empty() || !rims.is_empty() || !bosses.is_empty()) {
        planar::positions(&mesh, &holes)
    } else {
        mesh.points.iter().flatten().copied().map(f64::from).collect()
    };
    let mut document = json!({
        "format":"solidcraft/76","name":name,"units":"mm","params":[],
        "components":[{"id":1,"identification_color_index":0,"name":name,"parent":0}],
        "occurrences":[{"id":2,"component":1,"parent":0,"name":format!("{name}:1"),"grounded":true,
            "transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]}],
        "features":[{"id":3,"name":name,"component":1,"inserted":true,"suppressed":false,"body_names":[name],
            "type":"mesh_import","file":file,"meshes":[{"name":name,"positions":points,"triangles":mesh.indices}]}],
        "next_id":4,"next_component_color_index":1
    });
    if faceted {
        document["features"].as_array_mut().ok_or_else(|| "Invalid feature list".to_owned())?.push(json!({
            "id":4,"name":"Convert to solid","suppressed":false,"body_names":[name],"param_names":["d1"],"component":1,
            "type":"mesh_convert","body":name,"tolerance":"0.05 mm"
        }));
        for (i, b) in bosses.iter().enumerate() {
            let k = i;
            document["features"].as_array_mut().ok_or_else(|| "Invalid feature list".to_owned())?.push(json!({
                "id":5+k,"component":1,"name":format!("Round boss {}",i+1),"suppressed":false,"type":"cylinder",
                "param_names":[format!("d{}",2+k*2),format!("d{}",3+k*2)],"participants":[name],"operation":"join",
                "base":b.base,"axis":[0,0,b.sign],"radius":b.radius.to_string(),"height":b.height.to_string()
            }));
        }
        for (i, h) in holes.iter().enumerate() {
            let k = i + bosses.len();
            document["features"].as_array_mut().ok_or_else(||"Invalid feature list".to_owned())?.push(json!({
                  "id":5+k,"component":1,"name":format!("Bore {}",i+1),"suppressed":false,"type":"hole",
                  "param_names":[format!("d{}",2+k*2),format!("d{}",3+k*2)],"participants":[name],"position":h.center,"direction":h.direction,"depth":h.depth.to_string(),
                  "diameter":h.diameter.to_string(),"hole":{"type":"simple"}
                }));
        }
        let start_id = 5 + holes.len() + bosses.len();
        for (i, rim) in rims.iter().enumerate() {
            document["features"].as_array_mut().ok_or_else(|| "Invalid feature list".to_owned())?.extend(rim::features(rim, start_id + 2 * i, name));
        }
        document["next_id"] = json!(start_id + 2 * rims.len());
    }
    let analytical = turned.is_some();
    if let Some(features) = turned {
        document["next_id"] = json!(3 + features.len());
        document["features"] = json!(features);
    }
    let assembly_count = assembly.as_ref().map(Vec::len);
    if let Some(parts) = assembly {
        let mut features = Vec::new();
        for (i, part) in parts.iter().enumerate() {
            let id = 3 + 2 * i;
            let label = format!("{name} {}", i + 1);
            attributes::assign(&mut looks, &mut face_looks, &label, &part.paint);
            let part = &part.mesh;
            if resampled_ring && let Some(step) = sheets::faceted_solid(part) {
                features.push(json!({"id":id,"name":label,"body_names":[label],"type":"import","component":1,"inserted":true,"file":"OSD solid.step","step":step}));
                continue;
            }
            let positions: Vec<_> = part.points.iter().flatten().copied().collect();
            features.push(json!({"id":id,"name":label,"component":1,"inserted":true,"suppressed":false,"body_names":[label],"type":"mesh_import","file":file,"meshes":[{"name":label,"positions":positions,"triangles":part.indices}]}));
            features.push(json!({"id":id+1,"name":format!("Convert {}",i+1),"suppressed":false,"body_names":[label],"param_names":[format!("d{}",i+1)],"component":1,"type":"mesh_convert","body":label,"tolerance":if repaired_shells {"0.001 mm"}else{"0.05 mm"}}));
        }
        document["next_id"] = json!(3 + 2 * parts.len());
        document["features"] = json!(features);
    }
    if assembly_count.is_none() {
        attributes::assign(&mut looks, &mut face_looks, name, &display);
    }
    if !looks.is_empty() || !face_looks.is_empty() {
        document["appearances"] = json!({"bodies":looks,"faces":face_looks});
    }
    let mut items = vec![report];
    if use_fill {
        let reason = if dense { "This closed drawing has many planar faces." } else { "Only the triangle shell closes along shared edges." };
        items.push(json!({
            "severity":"degraded","subject":name,"code":"faceted_solid",
            "title":"Reconstructed a faceted solid",
            "message":format!("{reason} The solid was rebuilt from the triangulation at OSD mesh precision.")
        }));
    }
    if arc_repair || resampled_ring {
        items.push(json!({"subject":name,"severity":"info","code":"matched_arc_seams","title":"Stitched circular edges","message":"Shared edges were matched using points and circles from the OSD file."}));
    } else if narrow_repair {
        items.push(json!({"subject":name,"severity":"info","code":"matched_narrow_seams","title":"Closed narrow gaps","message":"The shell was closed by matching source edges within 0.005 mm."}));
    } else if interface_repair {
        items.push(json!({"subject":name,"severity":"info","code":"resolved_planar_interfaces","title":"Matched planar faces","message":"Planar regions were retriangulated. Volume was verified on both sides of each pair of opposing faces before removal."}));
    } else if repaired_shells && !pure_revolution {
        items.push(json!({"severity":"degraded","subject":name,"title":"Repaired surface seams","message":"Reconciled nearby vertices and T-junctions, oriented connected shells without filling boundary loops.","code":"repaired_seams"}));
    }
    if repaired > 0 {
        items.push(json!({"severity":"degraded","subject":name,"title":"Reconstructed relief",
                "message":format!("{repaired} relief islands were extruded from their top outlines. The floor was retriangulated."),
                "code":"rebuilt_relief"}));
    }
    let summary = if let Some(n) = assembly_count {
        format!("Converted {n} closed shells to separate solids")
    } else if pure_revolution {
        "Revolved verified meridian profile".to_owned()
    } else if analytical {
        "Turned solid with radial slots".to_owned()
    } else {
        format!("Solid conversion from {count} triangles, {} analytic bores and {} round bosses", holes.len(), bosses.len())
    };
    Ok((document, json!({"summary":summary,"items":items})))
}
fn display_report(name: &str, attrs: &Attributes) -> serde_json::Value {
    json!({"severity":"info","subject":name,"title":"Display attributes",
            "message":format!("{} verified outline segments, {} triangles on verified source planes, {} shading normals supplied from planes. Pass markers (fill / outline / other): {:?}. Mesh groups have a single colour; vertex colour gradients are unsupported.",attrs.edges.intersection(&attrs.outline).count(),attrs.planar_triangles,attrs.filled_normals,attrs.passes),"code":"surface_only"})
}

fn surface_document(
    mut mesh: Mesh,
    mut attrs: Attributes,
    name: &str,
    file: &str,
    report: serde_json::Value,
    reason: Option<&str>,
) -> Result<(Value, Value), String> {
    mesh.release_vertex_index();
    attrs.edges = Default::default();
    attrs.outline = Default::default();
    let mut items = vec![report];
    let (mut components, mut repaired) = if reason.is_some() { repair::independent_solids(&mesh) } else { Default::default() };
    let surface = components.iter().filter(|&&id| id == 0).count();
    if let Some(reason) = reason.filter(|_| surface > 0) {
        items.push(repair::surface_report(&mesh, name, reason));
    }
    let sheets = if reason.is_some() && components.iter().all(|&id| id == 0) { sheets::extract(&mesh, &mut components) } else { Vec::new() };
    let native_faces: usize = sheets.iter().map(|s| s.faces).sum();
    let remaining = components.iter().filter(|&&id| id == 0).count();
    let count = mesh.indices.len() / 3;
    let mut groups = attributes::mesh_groups(&mesh, &attrs, name, &components);
    for group in &mut groups {
        if let Some(part) = repaired.remove(&group.component) {
            group.replace_geometry(part);
        }
    }
    drop(mesh);
    drop(attrs);
    let names = groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>();
    let converted: Vec<_> = groups.iter().filter(|g| g.component > 0).map(|g| g.name.clone()).collect();
    let mut header = json!({"format":"solidcraft/76","name":name,"units":"mm","params":[],
                "components":[{"id":1,"identification_color_index":0,"name":name,"parent":0}],
                "occurrences":[{"id":2,"component":1,"parent":0,"name":format!("{name}:1"),"grounded":true,
                "transform":[[1,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]}],"next_id":4+converted.len()+sheets.len(),"next_component_color_index":1});
    let mut surface_features = Vec::new();
    let mut colors = serde_json::Map::new();
    for (i, sheet) in sheets.into_iter().enumerate() {
        let label = format!("{name} · CAD {}", i + 1);
        if let Some(rgb) = sheet.color {
            colors.insert(label.clone(), json!({"name":format!("OSD #{:02X}{:02X}{:02X}",rgb[0],rgb[1],rgb[2]),"color":rgb}));
        }
        surface_features.push(json!({"id":4+converted.len()+i,"name":label,"body_names":[label],"type":"import","component":1,"inserted":true,"file":"OSD surfaces.step","step":sheet.geometry}));
    }
    if !colors.is_empty() {
        header["appearances"] = json!({"bodies":colors,"faces":[]});
    }
    let mut features = Vec::new();
    if !groups.is_empty() {
        features.push(json!({"id":3,"name":name,"component":1,"inserted":true,"suppressed":false,"body_names":names,"type":"mesh_import","file":file,"meshes":groups}));
    }
    for (i, label) in converted.iter().enumerate() {
        features.push(json!({"id":4+i,"name":format!("Convert {}",i+1),"suppressed":false,"body_names":[label],"param_names":[format!("d{}",i+1)],"component":1,"type":"mesh_convert","body":label,"tolerance":"0.001 mm"}));
    }
    features.extend(surface_features);
    header["features"] = Value::Array(features);

    let summary = if native_faces > 0 {
        items.push(json!({"subject":name,"severity":"info","code":"editable_cad_surfaces","title":"Editable CAD surfaces","message":format!("Reconstructed {native_faces} planar faces from {} source triangles. The remaining mesh contains {remaining} triangles.",surface-remaining)}));
        format!("Reconstructed {native_faces} CAD faces and retained {remaining} mesh triangles")
    } else if !converted.is_empty() {
        format!("Reconstructed {} closed solids and retained {surface} source triangles", converted.len())
    } else if reason.is_some() {
        format!("Retained the source surface with {count} triangles")
    } else {
        format!("Imported {count} triangles")
    };
    Ok((header, json!({"summary":summary,"items":items})))
}
