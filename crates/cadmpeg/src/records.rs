//! A decoded model's bodies as an import kept as B-rep records: each body read through
//! `solidcore-cadir`, placed in the file's product structure ([`crate::assembly`]), with the file's colours
//! and hidden layers, and each body that could not be read named with the reason.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::decode::DecodeReport;
use cadmpeg_ir::tessellation::Meshed;

use crate::validation::Origin;
use crate::{ExchangeError, Refused, assembly, decode};

/// What [`records_of`] returns: the records, the decoder's warnings and the bodies refused.
pub(crate) type Read = (solidcraft_kernel::ImportRecords, Vec<String>, Vec<Refused>);

/// A model cadmpeg's codec `codec` decoded from `bytes` (the contents of file `name`), read into
/// records written by the program `system` names, with what cadmpeg could not bring over: the
/// shapes FreeCAD does not show hidden, the model validated, its bodies traced
/// ([`traced_records_with`], with `colours`, `shown` and `externals`), and the figures the file states for its parts
/// checked against them ([`crate::validation::check`]). `limit` is the size limit the decode caps
/// were scaled with.
#[allow(clippy::too_many_arguments)]
pub(crate) fn records_of(
    name: &str,
    codec: &str,
    mut ir: CadIr,
    report: &DecodeReport,
    bytes: &[u8],
    limit: u64,
    system: &dyn Fn(&CadIr) -> String,
    colours: bool,
    shown: bool,
    externals: Option<&crate::creo::Externals>,
) -> Result<Read, ExchangeError> {
    decode::name_freecad_bodies(&mut ir);
    decode::hide_unshown(&mut ir);
    decode::fold_freecad_bodies(&mut ir);
    crate::freecad_storeys::hide_storey_copies(&mut ir);
    // A Creo assembly holds no geometry of its own: its parts are in the files it places.
    let placed_files = externals.is_some() && crate::creo::places_files(&ir);
    if !report.geometry_transferred() && !placed_files {
        return Err(ExchangeError::NothingToImport(format!("{name}: no geometry could be read from this {codec} file")));
    }
    let mut warnings: Vec<String> = report
        .losses
        .iter()
        .map(|l| (l.code.to_string(), l))
        .filter(|(code, _)| externals.is_none() || code != crate::creo::NOT_OPENED)
        .map(|(code, l)| format!("{code}: {}", l.message))
        .collect();
    decode::validated(name, codec, &mut ir, bytes, limit, &mut warnings).map_err(ExchangeError::Unreadable)?;

    let product = crate::creo::stem(name).unwrap_or_else(|| name.to_string());
    let system = system(&ir);
    let (mut records, origins, mut refused) = traced_records_with(&ir, &product, &system, colours, shown, externals);
    if records.bodies.is_empty() {
        let why = records.warnings.first().map(|w| format!(" ({w})")).unwrap_or_default();
        return Err(ExchangeError::NothingToImport(format!("{name}: this {codec} file has no solids that can be imported{why}")));
    }
    if shown {
        records = meshes_for_refused(&ir, records, &origins, &mut refused);
    }
    records = with_faces_joined(&ir, records, &origins);
    // The file's own figures for its parts, checked against the bodies (built once: the
    // design's evaluation finds them in the recent imports). A part that differs is a warning
    // about the file kept with its records, so the import's report (the History tooltip, the
    // status line, Copy Warning Message) has it, as SolidCraft's reader reports the file.
    if !ir.model.declared_measures.is_empty()
        && let Ok(imp) = solidcraft_kernel::records_import_shared(&records)
    {
        let notes = crate::validation::check(&ir, &records, &origins, &imp);
        if !notes.is_empty() {
            records = solidcraft_kernel::records_noted(records, &imp, notes).map_err(|e| ExchangeError::Unreadable(e.to_string()))?.0;
        }
    }
    Ok((records, warnings, refused))
}

/// `records` with each FreeCAD object that is a group of faces as one body of them, joined where
/// they meet, as its STEP form is read, and what there is to say of it. `origins` says which
/// neutral-model body each record is. A copy is its first placement's record, so it follows it.
fn with_faces_joined(ir: &CadIr, mut records: solidcraft_kernel::ImportRecords, origins: &[Origin]) -> solidcraft_kernel::ImportRecords {
    let grouped = decode::grouped_faces(ir);
    if grouped.is_empty() {
        return records;
    }
    let mut notes = Vec::new();
    for (k, (record, origin)) in records.bodies.iter_mut().zip(origins).enumerate() {
        let Some(accuracy) = grouped.get(&origin.body).filter(|_| record.sheet && record.copy_of.is_none()) else { continue };
        for (kind, detail) in solidcraft_kernel::record_faces_joined(record, accuracy.unwrap_or(0.0)) {
            notes.push(solidcraft_kernel::record_note(u64::try_from(k + 1).ok(), "", kind, 0, &detail));
        }
    }
    records.warnings.extend(notes);
    records.invalidate_digest();
    records
}

/// [`traced_records_with`], with no Creo assembly's files to read.
#[cfg(test)]
pub(crate) fn traced_records(
    ir: &CadIr,
    product: &str,
    system: &str,
    colours: bool,
    shown: bool,
) -> (solidcraft_kernel::ImportRecords, Vec<Origin>, Vec<Refused>) {
    traced_records_with(ir, product, system, colours, shown, None)
}

/// `ir`'s bodies as an import kept as records, written by `system`: each body region assembled
/// into a record by [`solidcore_cadir::read_bodies`], its pcurves without a closed form made as a STEP import's
/// are ([`solidcraft_kernel::import_trims`]). Nothing passes through STEP text. CADIR's bodies
/// come with their own names, visibility and rigid placements, which the records keep. Where the
/// file has a product structure (occurrences), the tree is that structure and each body is placed
/// once for each use of its part ([`assembly`]); otherwise the bodies are one product called
/// `product`. With `colours`, each body takes the colours the file gives it and its faces
/// ([`Looks::paint_of`]). What could not be read (and what was repaired on the way) is in the
/// warnings, each naming its body; with `shown`, a body whose B-rep cannot be read comes in as the
/// mesh the file shows it with, where it has one. Also returns where each record body came from
/// ([`Origin`]), for checking the file's own figures ([`crate::validation::check`]), and the bodies
/// whose B-rep was not read, with the reason. A Creo assembly's parts, files of their own, are
/// read through `externals` and placed as it places them ([`crate::creo`]).
pub(crate) fn traced_records_with(
    ir: &CadIr,
    product: &str,
    system: &str,
    colours: bool,
    shown: bool,
    externals: Option<&crate::creo::Externals>,
) -> (solidcraft_kernel::ImportRecords, Vec<Origin>, Vec<Refused>) {
    use solidcraft_kernel::{ImportRecords, RecordBody, StepNode};
    let _span = solidcraft_profile::span("import", "cadir.records");
    let read = crate::cadir::read_bodies(ir, Some(solidcraft_kernel::import_trims()));
    let by_id: std::collections::HashMap<&str, &cadmpeg_ir::topology::Body> = ir.geometry.bodies.iter().map(|b| (b.id.as_str(), b)).collect();
    let label = |id: &str| by_id.get(id).and_then(|b| b.name.clone()).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| id.to_string());
    let mut warnings = Vec::new();
    let mut unplaced = Vec::with_capacity(read.read.len());
    let looks = colours.then(|| Looks::of(ir));
    let layers = HiddenLayers::of(ir);
    // With `shown`, a B-rep that cannot be read comes in as the mesh the file shows it with (an
    // OpenUSD `BrepArray`'s fallback mesh, a tessellation of its body), rather than not at all,
    // and rather than as an open surface of the faces that read: the mesh is all of the body.
    let has_triangles = |id: &str| ir.model.tessellations.iter().any(|t| t.of.body().is_some_and(|b| b.as_str() == id) && !t.triangles().is_empty());
    let mut opened: Vec<(String, String)> = Vec::new();
    let mut refused = Vec::new();
    for r in read.read {
        if shown
            && has_triangles(&r.body)
            && let Some(why) = r.opened
        {
            opened.push((r.body, why));
            continue;
        }
        let body = by_id.get(r.body.as_str());
        let (color, paint) = looks.as_ref().map_or((None, None), |l| l.paint_of(ir, &r.body, &r.solid.face_origin));
        warnings.extend(r.solid.notes.iter().map(|n| format!("{}: {n}", label(&r.body))));
        let record = RecordBody {
            name: body.and_then(|b| b.name.as_deref()).map(str::trim).unwrap_or_default().to_string(),
            path: vec![product.to_string()],
            instance: None,
            // Only where asked: a Rhino object's colour is often its layer's default (black),
            // which is not how Rhino shades it.
            color,
            paint,
            hidden: body.is_some_and(|b| b.visible == Some(false)) || layers.bodies.contains(r.body.as_str()),
            placement: r.placement,
            brep: Some(r.solid.brep),
            face_origin: r.solid.face_origin,
            sheet: r.solid.sheet,
            copy_of: None,
            mesh: None,
            unchecked_faces: Vec::new(),
            own_form: None,
        };
        unplaced.push(assembly::Unplaced { body: r.body, record });
    }
    let mut fallen: std::collections::HashSet<&str> =
        if shown { read.failures.iter().map(|f| f.body.as_str()).filter(|id| has_triangles(id)).collect() } else { Default::default() };
    fallen.extend(opened.iter().map(|(id, _)| id.as_str()));
    warnings.extend(
        opened.iter().map(|(id, why)| format!("{}: its B-rep was not imported ({why}): it came in as the mesh the file shows it with", label(id))),
    );
    refused.extend(opened.iter().map(|(id, why)| Refused { body: label(id), reason: why.clone(), as_mesh: true }));
    warnings.extend(read.failures.iter().map(|f| {
        if fallen.contains(f.body.as_str()) {
            format!("{}: its B-rep was not imported ({}): it came in as the mesh the file shows it with", label(&f.body), f.message)
        } else {
            format!("{}: not imported: {}", label(&f.body), f.message)
        }
    }));
    refused.extend(read.failures.iter().map(|f| Refused {
        body: label(&f.body),
        reason: f.message.clone(),
        as_mesh: fallen.contains(f.body.as_str()),
    }));
    // Parts the file gives as triangles alone (AP242 tessellated parts): a mesh body each, placed
    // as any other part. A tessellation of a body that has a B-rep is how the file shows that
    // body, not a part of its own: it is read only in place of a B-rep that could not be.
    let bodied: std::collections::HashSet<&str> = ir.geometry.regions.iter().map(|r| r.body.as_str()).collect();
    for t in &ir.model.tessellations {
        // A mesh that is itself a part's geometry (cadmpeg reads a part given as triangles alone
        // so) is a part of its own, placed wherever its part is ([`assembly::placed`]); a mesh
        // whose role the reader did not establish is one too, where the file defines it.
        let (id, body, own_name) = match &t.of {
            Meshed::Body { body: id, .. } => match by_id.get(id.as_str()) {
                Some(body) if !bodied.contains(id.as_str()) || fallen.contains(id.as_str()) => (id.as_str(), Some(*body), None),
                _ => continue,
            },
            Meshed::Definition { name, .. } => (t.id.as_str(), None, name.as_ref().map(|n| n.as_str().to_string())),
            Meshed::Unresolved => (t.id.as_str(), None, None),
            Meshed::Display { .. } | Meshed::Presentation { .. } => continue,
        };
        let name = body.and_then(|b| b.name.clone()).or(own_name).unwrap_or_default().trim().to_string();
        let shown_hidden = matches!(&t.of, Meshed::Definition { visible: Some(false), .. });
        let placement = match body.and_then(|b| b.transform) {
            None => None,
            Some(m) if m.is_proper_rigid() => Some(assembly::column_major(&m)),
            Some(_) => {
                warnings.push(format!("{}: not imported: not supported yet: a placement that mirrors or scales", label(id)));
                continue;
            }
        };
        let (mut color, mut paint) = looks.as_ref().map_or((None, None), |l| l.paint_of(ir, id, &[]));
        // A mesh the file colours itself (an OpenUSD mesh's displayColor), with no material bound:
        // that colour, where colours are taken.
        if let (Some(_), None, Meshed::Definition { color: Some(c), .. }) = (&looks, color, &t.of) {
            color = Some([c.r() as f32, c.g() as f32, c.b() as f32]);
            paint = Some(solidcraft_kernel::Paint { opacity: c.a() as f32, faces: Vec::new(), name: None, layer: None });
        }
        // Its product on a hidden layer hides it, as it hides the product's bodies.
        let owner_hidden = matches!(&t.of, Meshed::Definition { definition, .. } if layers.definitions.contains(definition.as_str()));
        let record = RecordBody {
            name,
            path: vec![product.to_string()],
            instance: None,
            color,
            paint,
            // On a hidden layer: its body, or the tessellation itself (a layer names it by its id).
            hidden: body.is_some_and(|b| b.visible == Some(false))
                || shown_hidden
                || owner_hidden
                || layers.bodies.contains(id)
                || layers.bodies.contains(t.id.as_str()),
            placement,
            brep: None,
            face_origin: Vec::new(),
            sheet: false,
            copy_of: None,
            mesh: Some(solidcraft_kernel::RecordMesh {
                positions: t.vertices().iter().map(|p| p.coordinates().map(|c| c.get())).collect(),
                triangles: t.triangles(),
            }),
            unchecked_faces: Vec::new(),
            own_form: None,
        };
        unplaced.push(assembly::Unplaced { body: id.to_string(), record });
    }
    let (bodies, tree, origins) = if ir.model.occurrences.is_empty() {
        let identity = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let origins = unplaced.iter().map(|u| Origin { body: u.body.clone(), world: identity }).collect();
        let bodies: Vec<RecordBody> = unplaced.into_iter().map(|u| u.record).collect();
        let tree = vec![StepNode {
            name: product.to_string(),
            occurrence: None,
            transform: identity,
            metadata: Default::default(),
            bodies: (0..bodies.len()).collect(),
            items: Vec::new(),
            left_out: Vec::new(),
            children: Vec::new(),
        }];
        (bodies, tree, origins)
    } else {
        assembly::placed(ir, product, unplaced, &layers, externals, &mut warnings)
    };
    (ImportRecords::new(bodies, tree, warnings, system.to_string()), origins, refused)
}

/// `records` with each B-rep the kernel cannot build replaced by the mesh the file shows it with,
/// where it has one: an OpenUSD `BrepArray`'s fallback mesh, which cadmpeg makes a tessellation of
/// the B-rep's body. The body then comes in as a mesh body, with a warning saying why, rather
/// than not at all, as the mesh import would have brought it. A B-rep that builds keeps its
/// record and its mesh is not read. `origins` says which neutral-model body each record is; each
/// body replaced is added to `refused`.
pub(crate) fn meshes_for_refused(
    ir: &CadIr,
    mut records: solidcraft_kernel::ImportRecords,
    origins: &[Origin],
    refused_bodies: &mut Vec<Refused>,
) -> solidcraft_kernel::ImportRecords {
    let Ok(imp) = solidcraft_kernel::records_import_shared(&records) else { return records };
    let refused: std::collections::BTreeMap<usize, String> = imp
        .report
        .issues
        .iter()
        .filter(|i| i.kind == solidcraft_kernel::IssueKind::NotImported)
        .filter_map(|i| Some((usize::try_from(i.item?).ok()?, i.detail.clone())))
        .collect();
    let mut changed = false;
    for (k, why) in refused {
        let (Some(r), Some(origin)) = (records.bodies.get_mut(k), origins.get(k)) else { continue };
        if r.copy_of.is_some() || r.brep.is_none() {
            continue;
        }
        let Some(t) = ir.model.tessellations.iter().find(|t| t.of.body().is_some_and(|b| b.as_str() == origin.body)) else { continue };
        let triangles = t.triangles();
        if triangles.is_empty() {
            continue;
        }
        r.mesh =
            Some(solidcraft_kernel::RecordMesh { positions: t.vertices().iter().map(|p| p.coordinates().map(|c| c.get())).collect(), triangles });
        r.brep = None;
        r.face_origin = Vec::new();
        r.sheet = false;
        r.paint = r.paint.take().map(|p| solidcraft_kernel::Paint { faces: Vec::new(), ..p });
        records.warnings.push(format!("{why}; it came in as the mesh the file shows it with"));
        let body = ir.geometry.bodies.iter().find(|b| b.id.as_str() == origin.body).and_then(|b| b.name.clone()).filter(|n| !n.trim().is_empty());
        refused_bodies.push(Refused { body: body.unwrap_or_else(|| origin.body.clone()), reason: why, as_mesh: true });
        changed = true;
    }
    if changed {
        records.invalidate_digest();
    }
    records
}

/// What the file's hidden presentation layers hide (CADIR ids): bodies (with the bodies of the
/// products on them, and the parts given as triangles on them), and the occurrences and products
/// whose placements, with all they hold, start hidden.
#[derive(Default)]
pub(crate) struct HiddenLayers {
    pub bodies: std::collections::HashSet<String>,
    pub occurrences: std::collections::HashSet<String>,
    pub definitions: std::collections::HashSet<String>,
}

impl HiddenLayers {
    pub(crate) fn of(ir: &CadIr) -> Self {
        use cadmpeg_ir::presentation::PresentationItem;
        let mut out = HiddenLayers::default();
        for layer in ir.model.presentation_layers.iter().filter(|l| l.visible == Some(false)) {
            // A layer's item in one placed instance is not taken: it hides that placement alone.
            for item in layer.items.iter().filter(|i| i.path.is_none()).map(|i| &i.entity) {
                match item {
                    PresentationItem::Body { body } => {
                        out.bodies.insert(body.as_str().to_string());
                    }
                    PresentationItem::Tessellation { tessellation } => {
                        out.bodies.insert(tessellation.as_str().to_string());
                    }
                    PresentationItem::Occurrence { occurrence } => {
                        out.occurrences.insert(occurrence.as_str().to_string());
                    }
                    PresentationItem::Product { product } => {
                        out.definitions.insert(product.as_str().to_string());
                        if let Some(d) = ir.model.product_definitions.iter().find(|d| d.id == *product) {
                            out.bodies.extend(d.bodies.iter().map(|b| b.as_str().to_string()));
                        }
                    }
                    _ => {}
                }
            }
        }
        out
    }
}

/// A file's appearances by what they colour: whole bodies and single faces (CADIR ids).
struct Looks<'a> {
    bodies: std::collections::HashMap<&'a str, &'a cadmpeg_ir::appearance::Appearance>,
    faces: std::collections::HashMap<&'a str, &'a cadmpeg_ir::appearance::Appearance>,
}

impl<'a> Looks<'a> {
    fn of(ir: &'a CadIr) -> Self {
        use cadmpeg_ir::appearance::AppearanceTarget;
        let by_id: std::collections::HashMap<&str, &cadmpeg_ir::appearance::Appearance> =
            ir.model.appearances.iter().map(|a| (a.id.as_str(), a)).collect();
        let (mut bodies, mut faces) = (std::collections::HashMap::new(), std::collections::HashMap::new());
        // A look bound to a body's triangles (an OpenUSD mesh's material) is the body's, unless
        // the body has one of its own; triangles of no body are a part of their own, by their id.
        let shown: std::collections::HashMap<&str, &str> =
            ir.model.tessellations.iter().map(|t| (t.id.as_str(), t.of.body().map_or(t.id.as_str(), |b| b.as_str()))).collect();
        let mut by_triangles = Vec::new();
        // A binding to one placed instance is not taken: its look is that placement's alone.
        for b in ir.model.appearance_bindings.iter().filter(|b| b.target.path.is_none()) {
            let Some(look) = by_id.get(b.appearance.as_str()).copied().filter(|a| a.base_color.is_some()) else { continue };
            match &b.target.entity {
                AppearanceTarget::Body(id) => {
                    bodies.insert(id.as_str(), look);
                }
                AppearanceTarget::Tessellation(id) => {
                    if let Some(body) = shown.get(id.as_str()) {
                        by_triangles.push((*body, look));
                    }
                }
                AppearanceTarget::Face(id) => {
                    faces.insert(id.as_str(), look);
                }
                _ => {}
            }
        }
        for (body, look) in by_triangles {
            bodies.entry(body).or_insert(look);
        }
        Looks { bodies, faces }
    }

    /// Body `body`'s colour and paint (its opacity, the colour's name, and each face of
    /// `face_origin`, indices into the model's faces, with a colour of its own), as a STEP import
    /// paints a solid: `None` for both where the file colours neither the body nor its faces.
    fn paint_of(&self, ir: &CadIr, body: &str, face_origin: &[u64]) -> (Option<[f32; 3]>, Option<solidcraft_kernel::Paint>) {
        let rgb = |a: &cadmpeg_ir::appearance::Appearance| a.base_color.map(|c| [c.r() as f32, c.g() as f32, c.b() as f32]);
        let opacity = |a: &cadmpeg_ir::appearance::Appearance| a.base_color.map_or(1.0, |c| c.a() as f32);
        let named = |a: &cadmpeg_ir::appearance::Appearance| {
            a.name.clone().filter(|n| !n.trim().is_empty()).map(|n| n.chars().take(solidcraft_kernel::COLOUR_NAME_MAX).collect())
        };
        let own = self.bodies.get(body).copied();
        let faces: Vec<solidcraft_kernel::FacePaint> = face_origin
            .iter()
            .filter_map(|&f| {
                let face = ir.geometry.faces.get(usize::try_from(f).ok()?)?;
                let look = self.faces.get(face.id.as_str()).copied()?;
                Some(solidcraft_kernel::FacePaint { face: usize::try_from(f).ok()?, color: rgb(look)?, opacity: opacity(look), name: named(look) })
            })
            .collect();
        if own.is_none() && faces.is_empty() {
            return (None, None);
        }
        let color = own.and_then(rgb);
        (color, Some(solidcraft_kernel::Paint { opacity: own.map_or(1.0, opacity), faces, name: own.and_then(named), layer: None }))
    }
}
