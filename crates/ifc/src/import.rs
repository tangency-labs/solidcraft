//! IFC STEP file → building model plus the shapes of its elements.
//!
//! Reads the subset the exporter writes and the common shapes other tools
//! produce: extruded area solids (arbitrary, rectangle,
//! circle, C and U profiles), triangulated face sets and faceted breps,
//! directly or through one level of mapped items. Everything else is
//! reported in `issues` and the element still imports without geometry.

use crate::{
    Building, ColdFormedProfile, Element, ElementClass, Georeference, GlobalId, IfcModel, Layer, LayerSet, Look, Material, Opening, PValue,
    ProfileKind, PropertySet, Storey,
};

use crate::faceted_exchange::decode_geometry::{self as geometry, CurvePlane, Frame, HalfSpacePlane, RightPrism};
use crate::faceted_exchange::geometry::Bounds;
use crate::geometry::{Extrusion, Mesh, Placement, repair_outer_bound, triangulate_face};
use crate::schema::IfcVersion;
use crate::step::{StepEntity, StepFile, StepValue, parse_watched};
use crate::watch::{Unwatched, Watch, check};
use crate::{advanced, shapes};

#[derive(Debug, Clone)]
pub enum ImportedGeometry {
    Extrusion(Extrusion),
    Mesh(Mesh),
    /// Fragments created by cutting one source solid, not independent representation items.
    CutPieces(Vec<ImportedGeometry>),
    /// One solid boundary including its oriented cavity shells, never fused with sibling items.
    WithVoids(Mesh),
    /// Explicitly open source geometry; mesh repair must not invent closing faces.
    Surface(Mesh),
}

impl ImportedGeometry {
    pub(crate) fn owns_voids(&self) -> bool {
        match self {
            Self::WithVoids(_) => true,
            Self::CutPieces(parts) => parts.iter().any(Self::owns_voids),
            _ => false,
        }
    }

    pub fn to_mesh(&self) -> Result<Mesh, crate::geometry::Refusal> {
        match self {
            Self::Extrusion(extrusion) => extrusion.to_mesh(),
            Self::Mesh(mesh) | Self::WithVoids(mesh) | Self::Surface(mesh) => Ok(mesh.clone()),
            Self::CutPieces(parts) => {
                let meshes = parts.iter().map(Self::to_mesh).collect::<Result<Vec<_>, _>>()?;
                Ok(crate::mend::join_cut_parts(&meshes))
            }
        }
    }

    fn bounds(&self) -> Option<Bounds> {
        match self {
            Self::Extrusion(extrusion) => extrusion.as_profile().bounds(),
            Self::Mesh(mesh) | Self::WithVoids(mesh) | Self::Surface(mesh) => mesh.bounds(),
            Self::CutPieces(parts) => parts.iter().filter_map(Self::bounds).reduce(geometry::union_bounds),
        }
    }

    fn into_parts(self) -> Vec<Self> {
        match self {
            Self::CutPieces(parts) => parts.into_iter().flat_map(Self::into_parts).collect(),
            part => vec![part],
        }
    }

    pub(crate) fn from_cut_parts(parts: Vec<Self>) -> Option<Self> {
        let mut parts: Vec<_> = parts.into_iter().flat_map(Self::into_parts).collect();
        match parts.len() {
            0 => None,
            1 => parts.pop(),
            _ => Some(Self::CutPieces(parts)),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImportedElement {
    /// Matches `Element::source` in the model: the name the CAD side should
    /// use for the component/body created for this element.
    pub source: String,
    /// The element's body, one entry per representation item (a framed
    /// wall's studs are many items of one element). Empty without geometry.
    pub geometry: Vec<ImportedGeometry>,
    /// The look the file gives each entry of `geometry` (its surface
    /// style: a colour, and how clear it is), one for each; `None` where
    /// it gives none, and the element's material says how it looks.
    pub looks: Vec<Option<Look>>,
    /// Some part of the body could not be read, so `geometry` is not the
    /// whole element.
    pub incomplete: bool,
    /// Openings cut into the element (doors and windows in a wall), as the
    /// solids to take away.
    pub openings: Vec<Extrusion>,
    /// Openings that are no prisms (a slanted or arched one), as the closed
    /// meshes to take away. An element given any is shown as a mesh.
    pub cutters: Vec<Mesh>,
}

#[derive(Debug, Clone, Default)]
pub struct ImportedModel {
    pub version: Option<IfcVersion>,
    pub model: IfcModel,
    pub elements: Vec<ImportedElement>,
    pub issues: Vec<String>,
}

pub fn import_ifc(text: &str) -> Result<ImportedModel, String> {
    import_ifc_watched(text, &Unwatched)
}

struct ImportWatch<'a> {
    inner: &'a dyn Watch,
    stopped: std::sync::atomic::AtomicBool,
}

impl Watch for ImportWatch<'_> {
    fn cancelled(&self) -> bool {
        use std::sync::atomic::Ordering;
        if self.stopped.load(Ordering::Relaxed) {
            return true;
        }
        if self.inner.cancelled() {
            self.stopped.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    fn progress(&self, stage: &'static str, done: usize, total: usize) {
        self.inner.progress(stage, done, total);
    }
}

/// [`import_ifc`], told to its `watch` as it goes and stopped when the watch asks
/// ([`crate::CANCELLED`] is the error then).
pub fn import_ifc_watched(text: &str, watch: &dyn Watch) -> Result<ImportedModel, String> {
    let observed = ImportWatch { inner: watch, stopped: false.into() };
    let watch: &dyn Watch = &observed;
    let file = parse_watched(text, watch)?;
    let mut out = ImportedModel { version: IfcVersion::from_schema_name(&file.schema), ..Default::default() };
    if out.version.is_none() {
        out.issues.push(format!("unknown schema '{}', reading anyway", file.schema));
    }

    let units = UnitScales::from_file(&file, watch);

    // Project and spatial structure, each with the identity the file gives it.
    let gid = |entity: &StepEntity| entity.attr(0).as_str().and_then(GlobalId::parse);
    let listed = |rel: &StepEntity, at: usize| -> Vec<u64> { rel.attr(at).as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_ref_id()).collect() };
    if let Some(p) = file.of_type("IFCPROJECT").next() {
        out.model.project.global_id = gid(p);
        if let Some(n) = p.attr(2).as_str() {
            out.model.project.name = n.to_string();
        }
        if let Some(d) = p.attr(3).as_str() {
            out.model.project.description = Some(d.to_string());
        }
    }
    let site = file.of_type("IFCSITE").next().cloned();
    if let Some(site) = &site {
        out.model.site.global_id = gid(site);
        if let Some(n) = site.attr(2).as_str() {
            out.model.site.name = n.to_string();
        }
    }
    let mut building_of: Vec<(u64, usize)> = Vec::new();
    for b in file.of_type("IFCBUILDING") {
        building_of.push((b.id, out.model.buildings.len()));
        out.model.buildings.push(Building { global_id: gid(b), name: b.attr(2).as_str().unwrap_or("Building").to_string() });
    }
    // What each thing is a part of: storeys of buildings, parts of elements.
    let mut whole_of: std::collections::HashMap<u64, u64> = std::collections::HashMap::new();
    for rel in file.of_type("IFCRELAGGREGATES") {
        if let Some(whole) = rel.attr(4).as_ref_id() {
            whole_of.extend(listed(rel, 5).into_iter().map(|part| (part, whole)));
        }
    }
    let mut storey_of: Vec<(u64, String)> = Vec::new();
    let mut storey_names = UniqueNames::default();
    for st in file.of_type("IFCBUILDINGSTOREY") {
        // Elements name their storey, so two storeys cannot share a name.
        let name = storey_names.take(st.attr(2).as_str().unwrap_or("Storey"));
        let parent = whole_of.get(&st.id).and_then(|whole| building_of.iter().find(|(id, _)| id == whole));
        let building = parent.map_or(0, |(_, index)| *index);
        let elevation_mm = match storey_elevation(&file, &units, st, parent.and_then(|(id, _)| file.get(*id))) {
            Ok(z) => z,
            Err(why) => {
                out.issues.push(format!("#{}: storey elevation unavailable: {why}", st.id));
                0.0
            }
        };
        out.model.storeys.push(Storey { global_id: gid(st), name: name.clone(), elevation_mm, building });
        storey_of.push((st.id, name));
    }

    // Containment: element id → where it stands. What a file puts in a room is on the
    // room's storey; what it puts on no storey is held by the site or by a building.
    enum Stands {
        On(String),
        In(crate::model::Holder),
    }
    let stands_at = |mut place: u64| {
        for _ in 0..16 {
            if let Some((_, name)) = storey_of.iter().find(|(id, _)| *id == place) {
                return Some(Stands::On(name.clone()));
            }
            if let Some((_, index)) = building_of.iter().find(|(id, _)| *id == place) {
                return Some(Stands::In(crate::model::Holder::Building(*index)));
            }
            if site.as_ref().is_some_and(|site| site.id == place) {
                return Some(Stands::In(crate::model::Holder::Site));
            }
            place = *whole_of.get(&place)?;
        }
        None
    };
    // Where each element stands, what each element's openings are and what fills each opening:
    // the first the file says, by id.
    let mut containment: std::collections::HashMap<u64, Stands> = std::collections::HashMap::new();
    for rel in file.of_type("IFCRELCONTAINEDINSPATIALSTRUCTURE") {
        for v in rel.attr(4).as_list().unwrap_or(&[]) {
            if let (Some(id), Some(stands)) = (v.as_ref_id(), rel.attr(5).as_ref_id().and_then(stands_at)) {
                containment.entry(id).or_insert(stands);
            }
        }
    }

    // Property sets, quantities and materials by element id.
    let rels = Relations::collect(&file, &units, &mut out.issues);
    // How things look: the styles of shapes and of materials.
    let styles = Styles::collect(&file);
    for (name, look) in &styles.of_material {
        if out.model.material_named(name).is_none() {
            out.model.materials.push(Material { look: Some(look.clone()), ..Material::named(name.clone()) });
        }
    }

    // Georeferencing.
    out.model.georef = read_georef(&file, &units, site.as_ref());

    // Elements: everything the file places in a storey or lists as a part of
    // another element, and anything of a class known by name.
    let mut placed: std::collections::HashSet<u64> = std::collections::HashSet::new();
    for rel in file.of_type("IFCRELCONTAINEDINSPATIALSTRUCTURE") {
        placed.extend(rel.attr(4).as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_ref_id()));
    }
    for rel in file.of_type("IFCRELAGGREGATES") {
        placed.extend(rel.attr(5).as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_ref_id()));
    }
    // Openings by the element they cut, and what stands in each.
    let mut voids: std::collections::HashMap<u64, Vec<u64>> = std::collections::HashMap::new();
    for rel in file.of_type("IFCRELVOIDSELEMENT") {
        if let (Some(element), Some(opening)) = (rel.attr(4).as_ref_id(), rel.attr(5).as_ref_id()) {
            voids.entry(element).or_default().push(opening);
        }
    }
    let mut fills: std::collections::HashMap<u64, u64> = std::collections::HashMap::new();
    for rel in file.of_type("IFCRELFILLSELEMENT") {
        if let (Some(opening), Some(filling)) = (rel.attr(4).as_ref_id(), rel.attr(5).as_ref_id()) {
            fills.entry(opening).or_insert(filling);
        }
    }
    // An element's identity: the file's, or one made of its number.
    let element_id = |entity: &StepEntity| gid(entity).unwrap_or_else(|| GlobalId::from_u128(entity.id as u128));

    let mut used_names = UniqueNames::default();
    // Layer sets by their definition in the file: the model names each build-up once, a
    // different one of the same label with a suffix, as storeys are.
    let mut layer_set_names: std::collections::HashMap<u64, String> = std::collections::HashMap::new();
    let mut layer_sets_by_label: std::collections::HashMap<String, Vec<usize>> = std::collections::HashMap::new();
    let mut layer_set_labels = UniqueNames::default();
    // Elements whose shape the file's own cuts take away completely, by name and number.
    let mut vanished: Vec<(String, u64)> = Vec::new();
    // Elements with an opening that could not be read, so it is not cut.
    let mut uncut: Vec<(String, u64)> = Vec::new();
    let total = file.entities.len();
    for (done, entity) in file.entities.values().enumerate() {
        check(watch, "importing", done, total)?;
        let exact = out.version.and_then(|v| crate::catalog::lookup(v, &entity.name).map(|c| (c, v)));
        let Some(class) = exact.map(|(c, _)| c.family()).or_else(|| class_of(&entity.name, placed.contains(&entity.id))) else { continue };
        let global_id = element_id(entity);
        let raw_name = entity.attr(2).as_str().unwrap_or("").trim().to_string();
        let base = if raw_name.is_empty() { format!("{}-{}", capitalized(class.as_snake()), entity.id) } else { raw_name };
        let source = used_names.take(&base);

        let mut el = Element::new(global_id, source.clone(), class);
        el.name = base;
        el.classification = exact.map(|(c, v)| c.read(v, entity, units.length_to_mm, units.area_to_mm2));
        el.predefined_type = if let Some(exact) = &el.classification {
            match exact.subtype.as_deref() {
                None | Some("USERDEFINED" | "NOTDEFINED") => exact.object_type.clone(),
                _ => exact.subtype.clone(),
            }
        } else {
            predefined_type(entity, out.version)
        };
        // Part of another element (a stud of a framed wall): it is where
        // its whole is, unless the file places it itself.
        let whole = whole_of.get(&entity.id).and_then(|id| file.get(*id));
        el.parent = whole.filter(|w| class_of(&w.name, true).is_some()).map(element_id);
        let mut at = entity.id;
        for _ in 0..16 {
            if let Some(stands) = containment.get(&at) {
                match stands {
                    Stands::On(name) => el.storey = Some(name.clone()),
                    Stands::In(holder) => el.holder = Some(*holder),
                }
                break;
            }
            match whole_of.get(&at) {
                Some(up) => at = *up,
                None => break,
            }
        }

        let mut profile_hint = None;
        let mut body = read_geometry(&file, &units, &styles, entity, &mut profile_hint, &mut out.issues);
        if body.vanished {
            vanished.push((el.name.clone(), entity.id));
        }
        el.profile = profile_hint;

        if let Some(sets) = rels.psets.get(&entity.id) {
            // A set's name is its identity: two sets of one name (some
            // exporters write them) are one set here.
            for set in sets {
                let kept = el.pset_mut(&set.name);
                for property in &set.properties {
                    if kept.get(&property.name).is_none() {
                        kept.set(property.name.clone(), property.value.clone());
                    }
                }
            }
        }
        // The exporter writes the profile as a property set of its own: read it back.
        if el.profile.is_none()
            && let Some(p) = el.psets.iter().find(|p| p.name == PROFILE_PSET)
        {
            el.profile = profile_from_pset(p);
        }
        el.psets.retain(|p| p.name != PROFILE_PSET);
        // A class that stands for many IFC types keeps the original one.
        if matches!(class, ElementClass::Distribution | ElementClass::Proxy)
            && !matches!(entity.name.as_str(), "IFCBUILDINGELEMENTPROXY" | "IFCDISTRIBUTIONELEMENT")
            && !el.psets.iter().any(|p| p.name == IMPORT_PSET)
        {
            el.pset_mut(IMPORT_PSET).set("IfcEntity", PValue::Text(entity.name.clone()));
        }
        if let Some(q) = rels.quantities.get(&entity.id) {
            el.quantity_sets = q.clone();
            el.quantities = Some(quantity_summary(q));
        }
        let known = |model: &mut IfcModel, name: &str| {
            if !name.is_empty() && model.material_named(name).is_none() {
                model.materials.push(Material::named(name));
            }
        };
        if let Some((set, layers)) = rels.layer_sets.get(&entity.id) {
            for layer in &layers.layers {
                known(&mut out.model, &layer.material);
            }
            let name = match layer_set_names.get(set) {
                Some(name) => name.clone(),
                None => {
                    let read = layer_sets_by_label.entry(layers.name.clone()).or_default();
                    let name = match read.iter().map(|at| &out.model.layer_sets[*at]).find(|known| known.layers == layers.layers) {
                        Some(known) => known.name.clone(),
                        None => {
                            let name = layer_set_labels.take(&layers.name);
                            read.push(out.model.layer_sets.len());
                            out.model.layer_sets.push(LayerSet { name: name.clone(), layers: layers.layers.clone() });
                            name
                        }
                    };
                    layer_set_names.insert(*set, name.clone());
                    name
                }
            };
            el.layer_set = Some(name);
        } else if let Some(mat) = rels.materials.get(&entity.id) {
            el.material = Some(mat.clone());
            known(&mut out.model, mat);
        }

        // Openings are objects of their own, kept with the element they
        // cut. Their shapes come as extrusions, or as closed meshes when
        // they are no prisms; one that cannot be read leaves the element
        // whole and says so. A part is cut by the openings of its whole
        // too: a wall written as its layers has its window on the wall,
        // and the window goes through every layer.
        let mut wholes = vec![entity.id];
        let mut last = entity.id;
        while let Some(whole) = whole_of.get(&last).filter(|whole| wholes.len() < 16 && !wholes.contains(whole)) {
            wholes.push(*whole);
            last = *whole;
        }
        let mut openings = Vec::new();
        let mut cutters = Vec::new();
        let mut unread = false;
        let cuts = wholes.iter().flat_map(|owner| voids.get(owner).into_iter().flatten().map(move |opening| (*owner, *opening)));
        for (owner, opening) in cuts {
            let Some(opening) = file.get(opening) else { continue };
            if owner == entity.id {
                el.openings.push(Opening {
                    global_id: element_id(opening),
                    name: opening.attr(2).as_str().unwrap_or("").to_string(),
                    filled_by: fills.get(&opening.id).and_then(|filling| file.get(*filling)).map(element_id),
                });
            }
            // An opening without a shape of its own is already in the
            // element's shape, or is only recorded; so is one that has
            // only an outline to show where it is.
            let solid = file.deref(opening.attr(6)).is_some_and(|shape| {
                shape.name != "IFCPRODUCTDEFINITIONSHAPE"
                    || shape
                        .attr(2)
                        .as_list()
                        .unwrap_or(&[])
                        .iter()
                        .filter_map(|rep| file.deref(rep))
                        .any(|rep| rep.name == "IFCSHAPEREPRESENTATION" && is_body(rep))
            });
            if !solid {
                continue;
            }
            let mut unused = None;
            let cut = read_geometry(&file, &units, &styles, opening, &mut unused, &mut out.issues);
            // An opening given as faces is cut as the prism those make; if they make none, as
            // they are.
            unread |= cut.incomplete || cut.solids.is_empty();
            for solid in cut.solids.into_iter().flat_map(ImportedGeometry::into_parts) {
                match solid {
                    ImportedGeometry::Extrusion(extrusion) => openings.push(extrusion),
                    ImportedGeometry::Surface(_) => unread = true,
                    ImportedGeometry::WithVoids(mesh) => cutters.push(mesh),
                    solid => match solid.to_mesh().ok().and_then(|mesh| match extrusion_of(&mesh) {
                        Some(extrusion) => Some(ImportedGeometry::Extrusion(extrusion)),
                        None => mesh_cutter(mesh).map(ImportedGeometry::Mesh),
                    }) {
                        Some(ImportedGeometry::Extrusion(extrusion)) => openings.push(extrusion),
                        Some(ImportedGeometry::Mesh(mesh)) => cutters.push(mesh),
                        _ => unread = true,
                    },
                }
            }
        }
        if unread {
            uncut.push((el.name.clone(), entity.id));
        }
        // A look that is the material's own is the material's to give:
        // the element follows its material, here and when that changes.
        if let Some(follows) = out.model.material_look(&el) {
            for look in &mut body.looks {
                if look.as_ref().is_some_and(|own| own.same_as(follows)) {
                    *look = None;
                }
            }
        }

        out.model.elements.push(el);
        out.elements.push(ImportedElement { source, geometry: body.solids, looks: body.looks, incomplete: body.incomplete, openings, cutters });
    }

    // What the file or the import leaves out of many elements is said once, naming the first few.
    if !vanished.is_empty() {
        // The file says there is nothing to show, which is no fault of the import.
        out.issues.push(format!("{} a shape the file cuts away completely, so it is not shown: {}", who_have(vanished.len()), named(&vanished)));
    }
    if !uncut.is_empty() {
        out.issues.push(format!("{} an opening that could not be read, so it is not cut: {}", who_have(uncut.len()), named(&uncut)));
    }

    // Say what was left out, so that nothing vanishes without a trace.
    let mut left_out: Vec<(&str, usize)> = Vec::new();
    for rel in file.of_type("IFCRELCONTAINEDINSPATIALSTRUCTURE") {
        for item in rel.attr(4).as_list().unwrap_or(&[]) {
            let Some(entity) = file.deref(item) else { continue };
            if class_of(&entity.name, true).is_some() || is_spatial(&entity.name) {
                continue;
            }
            match left_out.iter_mut().find(|(name, _)| *name == entity.name) {
                Some((_, count)) => *count += 1,
                None => left_out.push((&entity.name, 1)),
            }
        }
    }
    left_out.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    for (name, count) in left_out {
        out.issues.push(format!("{count} {name} not imported: not a building element"));
    }

    crate::watch::stopped(watch)?;
    Ok(out)
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn predefined_type(entity: &StepEntity, version: Option<IfcVersion>) -> Option<String> {
    let name = entity.name.strip_suffix("STANDARDCASE").or_else(|| entity.name.strip_suffix("ELEMENTEDCASE")).unwrap_or(&entity.name);
    let modern = version != Some(IfcVersion::Ifc2x3);
    let at = match name {
        "IFCSLAB" | "IFCROOF" | "IFCFOOTING" | "IFCCOVERING" | "IFCRAILING" | "IFCSTAIR" => Some(8),
        "IFCELEMENTASSEMBLY" => Some(9),
        "IFCREINFORCINGBAR" => Some(12),
        "IFCTENDON" => Some(9),
        "IFCDOOR" | "IFCWINDOW" if modern => Some(10),
        "IFCSTAIRFLIGHT" if modern => Some(12),
        "IFCMECHANICALFASTENER" if modern => Some(10),
        "IFCREINFORCINGMESH" if modern => Some(17),
        "IFCTENDONANCHOR" if modern => Some(9),
        "IFCWALL"
        | "IFCCOLUMN"
        | "IFCBEAM"
        | "IFCMEMBER"
        | "IFCPLATE"
        | "IFCCURTAINWALL"
        | "IFCBUILDINGELEMENTPART"
        | "IFCBUILDINGELEMENTPROXY"
        | "IFCFASTENER"
        | "IFCFURNITURE"
        | "IFCSYSTEMFURNITUREELEMENT"
            if modern =>
        {
            Some(8)
        }
        "IFCACTUATOR"
        | "IFCALARM"
        | "IFCCONTROLLER"
        | "IFCFLOWINSTRUMENT"
        | "IFCPROTECTIVEDEVICETRIPPINGUNIT"
        | "IFCSENSOR"
        | "IFCUNITARYCONTROLELEMENT"
            if modern =>
        {
            Some(9)
        }
        _ if modern && SERVICES.iter().any(|word| name.contains(word)) => Some(8),
        _ => None,
    };
    let object = || entity.attr(4).as_str().filter(|value| !value.is_empty()).map(str::to_string);
    match at.and_then(|at| entity.attr(at).as_enum()) {
        Some("USERDEFINED") | Some("NOTDEFINED") | None => object(),
        Some(value) => Some(value.to_string()),
    }
}

/// `1 element has`, `7 elements have`.
fn who_have(count: usize) -> String {
    match count {
        1 => "1 element has".to_string(),
        n => format!("{n} elements have"),
    }
}

/// Elements by name and number, the first few and how many more there are: what a warning about
/// many elements says instead of saying it of each.
fn named(elements: &[(String, u64)]) -> String {
    const NAMED: usize = 5;
    const LONGEST_NAME: usize = 60;
    let first: Vec<String> = elements
        .iter()
        .take(NAMED)
        .map(|(name, id)| {
            let shortened = if name.chars().count() > LONGEST_NAME {
                format!("{}…", name.chars().take(LONGEST_NAME).collect::<String>())
            } else {
                name.clone()
            };
            format!("{shortened} (#{id})")
        })
        .collect();
    match elements.len().saturating_sub(NAMED) {
        0 => first.join(", "),
        more => format!("{} and {more} more", first.join(", ")),
    }
}

/// An opening that is no prism, as the mesh to take away: one that bounds a solid however its
/// faces are turned, and that [`crate::csg::subtract`] takes on.
fn mesh_cutter(mesh: Mesh) -> Option<Mesh> {
    (mesh.triangles().len() <= crate::csg::MOST_TRIANGLES && crate::csg::is_solid(&mesh)).then_some(mesh)
}

/// The names given so far, each base with the suffix to try next: the thousandth element of one
/// name is named at once, not after trying every suffix taken before it.
#[derive(Default)]
struct UniqueNames {
    used: std::collections::HashSet<String>,
    next: std::collections::HashMap<String, usize>,
}

impl UniqueNames {
    /// `base`, or `base-2`, `base-3`, ... when it is taken.
    fn take(&mut self, base: &str) -> String {
        if self.used.insert(base.to_string()) {
            return base.to_string();
        }
        let n = self.next.entry(base.to_string()).or_insert(2);
        loop {
            let candidate = format!("{base}-{n}");
            *n += 1;
            if self.used.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

/// Property set that keeps the IFC type of an element whose class stands
/// for many types (building services, proxies).
pub const IMPORT_PSET: &str = "IFC_Import";

/// Property set a cold-formed profile's dimensions are written as, so that
/// they survive any viewer and read back without profile entities that
/// differ between schema versions.
pub const PROFILE_PSET: &str = "ColdFormedProfile";

fn is_spatial(entity: &str) -> bool {
    matches!(entity, "IFCPROJECT" | "IFCSITE" | "IFCBUILDING" | "IFCBUILDINGSTOREY" | "IFCSPACE" | "IFCZONE")
}

/// The class an entity imports as. Types known by name always import; any
/// other entity only when the file places it (`placed`), as building
/// services if its name says so and as a proxy otherwise.
pub(crate) fn class_of(entity: &str, placed: bool) -> Option<ElementClass> {
    let name = entity.strip_suffix("STANDARDCASE").or_else(|| entity.strip_suffix("ELEMENTEDCASE")).unwrap_or(entity);
    Some(match name {
        "IFCWALL" => ElementClass::Wall,
        "IFCCOLUMN" => ElementClass::Column,
        "IFCBEAM" => ElementClass::Beam,
        "IFCMEMBER" => ElementClass::Member,
        "IFCPLATE" => ElementClass::Plate,
        "IFCSLAB" => ElementClass::Slab,
        "IFCROOF" => ElementClass::Roof,
        "IFCFOOTING" => ElementClass::Footing,
        "IFCCOVERING" => ElementClass::Covering,
        "IFCFASTENER" | "IFCMECHANICALFASTENER" => ElementClass::Fastener,
        "IFCRAILING" => ElementClass::Railing,
        "IFCSTAIR" | "IFCSTAIRFLIGHT" => ElementClass::Stair,
        "IFCWINDOW" => ElementClass::Window,
        "IFCDOOR" => ElementClass::Door,
        "IFCCURTAINWALL" => ElementClass::CurtainWall,
        "IFCFURNISHINGELEMENT" | "IFCFURNITURE" | "IFCSYSTEMFURNITUREELEMENT" => ElementClass::Furniture,
        "IFCREINFORCINGBAR" | "IFCREINFORCINGMESH" | "IFCTENDON" | "IFCTENDONANCHOR" => ElementClass::Reinforcement,
        "IFCELEMENTASSEMBLY" => ElementClass::Assembly,
        "IFCBUILDINGELEMENTPART" => ElementClass::Part,
        "IFCBUILDINGELEMENTPROXY" => ElementClass::Proxy,
        _ if !placed || is_spatial(name) => return None,
        // Not elements, though a file may place them.
        "IFCOPENINGELEMENT" | "IFCVIRTUALELEMENT" | "IFCGRID" | "IFCANNOTATION" => return None,
        _ if SERVICES.iter().any(|word| name.contains(word)) => ElementClass::Distribution,
        _ => ElementClass::Proxy,
    })
}

/// Words that mark an IFC type as building services, across schema versions
/// (IfcFlowSegment in IFC2X3 is IfcDuctSegment or IfcPipeSegment in IFC4).
const SERVICES: &[&str] = &[
    "FLOW",
    "DISTRIBUTION",
    "ENERGYCONVERSION",
    "DUCT",
    "PIPE",
    "CABLE",
    "TERMINAL",
    "FIXTURE",
    "DEVICE",
    "VALVE",
    "PUMP",
    "FAN",
    "BOILER",
    "CHILLER",
    "COIL",
    "TANK",
    "SENSOR",
    "ACTUATOR",
    "ALARM",
    "CONTROLLER",
    "FILTER",
    "DAMPER",
    "OUTLET",
    "LAMP",
    "APPLIANCE",
    "TRANSFORMER",
    "SWITCH",
    "JUNCTIONBOX",
    "INTERCEPTOR",
    "EXCHANGER",
    "HUMIDIFIER",
    "BURNER",
    "COMPRESSOR",
    "CONDENSER",
    "EVAPORAT",
    "MOTOR",
    "GENERATOR",
    "HEATER",
];

fn profile_from_pset(p: &PropertySet) -> Option<ColdFormedProfile> {
    let text = |k: &str| match p.get(k) {
        Some(PValue::Text(t)) => Some(t.clone()),
        _ => None,
    };
    let len = |k: &str| match p.get(k) {
        Some(PValue::LengthMm(v)) | Some(PValue::Real(v)) => Some(*v),
        _ => None,
    };
    Some(ColdFormedProfile {
        name: text("Designation")?,
        kind: match text("Kind").as_deref() {
            Some("C") => ProfileKind::C,
            Some("U") => ProfileKind::U,
            Some("Z") => ProfileKind::Z,
            Some("Sigma") => ProfileKind::Sigma,
            Some("Hat") => ProfileKind::Hat,
            Some("L") => ProfileKind::L,
            _ => ProfileKind::Custom,
        },
        web_depth_mm: len("WebDepth").unwrap_or(0.0),
        flange_width_mm: len("FlangeWidth").unwrap_or(0.0),
        lip_mm: len("Lip").unwrap_or(0.0),
        thickness_mm: len("Thickness").unwrap_or(0.0),
    })
}

// ---------------------------------------------------------------------------
// Units
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct UnitScales<'a> {
    length_to_mm: f64,
    area_to_mm2: f64,
    volume_to_mm3: f64,
    mass_to_g: f64,
    angle_to_rad: f64,
    watch: &'a dyn Watch,
}

impl<'a> UnitScales<'a> {
    fn shapes(&self) -> shapes::Scales<'_> {
        shapes::Scales { length: self.length_to_mm, angle: self.angle_to_rad, watch: self.watch }
    }

    fn from_file(file: &StepFile, watch: &'a dyn Watch) -> UnitScales<'a> {
        let mut s = UnitScales {
            length_to_mm: 1000.0, // SI default: metres
            area_to_mm2: 1e6,
            volume_to_mm3: 1e9,
            mass_to_g: 1.0, // grams
            angle_to_rad: 1.0,
            watch,
        };
        // Only the project's unit assignment sets the model's units; a file
        // may hold others too, such as the map unit of a projected CRS.
        let project = file.of_type("IFCPROJECT").next();
        let assignment = match project {
            Some(project) => file.deref(project.attr(8)).filter(|a| a.name == "IFCUNITASSIGNMENT"),
            // Bare snippets without a project retain their historical unit-assignment support.
            None => file.of_type("IFCUNITASSIGNMENT").next(),
        };
        let project_units: Vec<&StepEntity> = match assignment {
            Some(assigned) => assigned.attr(0).as_list().unwrap_or(&[]).iter().filter_map(|v| file.deref(v)).collect(),
            None if project.is_none() => file.of_type("IFCSIUNIT").collect(),
            None => Vec::new(),
        };
        for u in project_units {
            // The unit's size in the plain SI unit of its kind.
            let Some(size) = unit_size_si(file, u) else { continue };
            match u.attr(1).as_enum() {
                Some("LENGTHUNIT") => s.length_to_mm = size * 1000.0,
                Some("AREAUNIT") => s.area_to_mm2 = size * 1e6,
                Some("VOLUMEUNIT") => s.volume_to_mm3 = size * 1e9,
                Some("MASSUNIT") => s.mass_to_g = size,
                Some("PLANEANGLEUNIT") => s.angle_to_rad = size,
                _ => {}
            }
        }
        s
    }

    fn overriding(&self, file: &StepFile, value: &StepValue) -> Option<Self> {
        if matches!(value, StepValue::Null) {
            return Some(self.clone());
        }
        let unit = file.deref(value)?;
        let size = unit_size_si(file, unit)?;
        let mut scales = self.clone();
        match unit.attr(1).as_enum()? {
            "LENGTHUNIT" => scales.length_to_mm = size * 1000.0,
            "AREAUNIT" => scales.area_to_mm2 = size * 1e6,
            "VOLUMEUNIT" => scales.volume_to_mm3 = size * 1e9,
            "MASSUNIT" => scales.mass_to_g = size,
            "PLANEANGLEUNIT" => scales.angle_to_rad = size,
            _ => return None,
        }
        Some(scales)
    }
}

/// The size of an SI or conversion-based unit in its plain SI unit.
fn unit_size_si(file: &StepFile, unit: &StepEntity) -> Option<f64> {
    let size = match unit.name.as_str() {
        "IFCSIUNIT" => si_size(unit),
        "IFCCONVERSIONBASEDUNIT" => {
            let factor = file.deref(unit.attr(3))?;
            let value = factor.attr(0).as_f64().filter(|value| value.is_finite() && *value > 0.0)?;
            let base = file.deref(factor.attr(1)).filter(|base| base.name == "IFCSIUNIT")?;
            value * si_size(base)
        }
        _ => return None,
    };
    (size.is_finite() && size > 0.0).then_some(size)
}

/// An SI unit's size in its unprefixed unit (metre, square metre, cubic
/// metre, gram). A prefix applies per dimension: a square millimetre is
/// 1e-6 square metres.
fn si_size(unit: &StepEntity) -> f64 {
    let prefix = prefix_factor(unit.attr(2).as_enum());
    match unit.attr(3).as_enum() {
        Some("SQUARE_METRE") => prefix * prefix,
        Some("CUBIC_METRE") => prefix * prefix * prefix,
        _ => prefix,
    }
}

fn prefix_factor(prefix: Option<&str>) -> f64 {
    match prefix {
        Some("EXA") => 1e18,
        Some("PETA") => 1e15,
        Some("TERA") => 1e12,
        Some("GIGA") => 1e9,
        Some("MEGA") => 1e6,
        Some("KILO") => 1e3,
        Some("HECTO") => 1e2,
        Some("DECA") => 1e1,
        Some("DECI") => 1e-1,
        Some("CENTI") => 1e-2,
        Some("MILLI") => 1e-3,
        Some("MICRO") => 1e-6,
        Some("NANO") => 1e-9,
        _ => 1.0,
    }
}

// ---------------------------------------------------------------------------
// Relationships: psets, quantities, materials
// ---------------------------------------------------------------------------

/// What the file relates to each element, by element id. Where it relates
/// more than one quantity set, material or build-up, the first counts.
struct Relations {
    psets: std::collections::HashMap<u64, Vec<PropertySet>>,
    quantities: std::collections::HashMap<u64, Vec<crate::quantities::QuantitySet>>,
    materials: std::collections::HashMap<u64, String>,
    /// Layered build-ups by element id, with the id of the layer set that defines each.
    layer_sets: std::collections::HashMap<u64, (u64, LayerSet)>,
}

impl Relations {
    fn collect(file: &StepFile, units: &UnitScales, issues: &mut Vec<String>) -> Relations {
        let mut rels = Relations {
            psets: std::collections::HashMap::new(),
            quantities: std::collections::HashMap::new(),
            materials: std::collections::HashMap::new(),
            layer_sets: std::collections::HashMap::new(),
        };

        for rel in file.of_type("IFCRELDEFINESBYPROPERTIES") {
            let related: Vec<u64> = rel.attr(4).as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_ref_id()).collect();
            // IFC4 may relate several definitions at once, as a set of them.
            let defined = match rel.attr(5) {
                StepValue::Typed(_, set) => set.as_list().unwrap_or(&[]),
                StepValue::List(set) => set.as_slice(),
                one => std::slice::from_ref(one),
            };
            for at in defined {
                let Some(def) = file.deref(at) else {
                    if let Some(missing) = at.as_ref_id() {
                        issues.push(format!("#{}: property definition #{missing} not found; left out", rel.id));
                    }
                    continue;
                };
                match def.name.as_str() {
                    "IFCPROPERTYSET" => {
                        let ps = read_pset(file, units, def, issues);
                        for id in &related {
                            rels.psets.entry(*id).or_default().push(ps.clone());
                        }
                    }
                    "IFCELEMENTQUANTITY" => {
                        let q = read_quantities(file, units, def, issues);
                        for id in &related {
                            rels.quantities.entry(*id).or_default().push(q.clone());
                        }
                    }
                    _ => {}
                }
            }
        }

        for rel in file.of_type("IFCRELASSOCIATESMATERIAL") {
            let Some(mat) = file.deref(rel.attr(5)) else { continue };
            let related = || rel.attr(4).as_list().unwrap_or(&[]).iter().filter_map(|v| v.as_ref_id());
            // A layered build-up is kept as such; anything else by the name
            // of its (first) material.
            if let Some(layers) = layer_set(file, units, mat) {
                for id in related() {
                    rels.layer_sets.entry(id).or_insert_with(|| layers.clone());
                }
                continue;
            }
            let Some(name) = material_name(file, mat) else { continue };
            for id in related() {
                rels.materials.entry(id).or_insert_with(|| name.clone());
            }
        }

        rels
    }
}

/// A layered build-up, from a layer set or the usage of one, with the id of the set.
fn layer_set(file: &StepFile, units: &UnitScales, mat: &StepEntity) -> Option<(u64, LayerSet)> {
    let set = match mat.name.as_str() {
        "IFCMATERIALLAYERSETUSAGE" => file.deref(mat.attr(0))?,
        "IFCMATERIALLAYERSET" => mat,
        _ => return None,
    };
    let mut layers = Vec::new();
    for layer in set.attr(0).as_list()? {
        let layer = file.deref(layer)?;
        layers.push(Layer {
            material: file.deref(layer.attr(0)).and_then(|m| m.attr(0).as_str()).unwrap_or("").to_string(),
            thickness_mm: Some(layer.attr(1).as_f64().unwrap_or(0.0) * units.length_to_mm).filter(|x| x.is_finite()).unwrap_or(0.0),
        });
    }
    let name = match set.attr(1).as_str().filter(|n| !n.is_empty()) {
        Some(name) => name.to_string(),
        // Unnamed, it is known by what it is made of.
        None => layers.iter().map(|l| format!("{} {}", l.material, l.thickness_mm)).collect::<Vec<_>>().join(" + "),
    };
    Some((set.id, LayerSet { name, layers }))
}

/// The name of the material `mat` is, or of the first it is made of. A file reaches a material in
/// two or three steps (a layer set's usage, the set, its first layer); one that takes more is a
/// file that leads back where it started, and gives none.
fn material_name(file: &StepFile, mat: &StepEntity) -> Option<String> {
    let mut mat = mat;
    for _ in 0..8 {
        mat = match mat.name.as_str() {
            "IFCMATERIAL" => return mat.attr(0).as_str().map(str::to_string),
            "IFCMATERIALLAYERSETUSAGE" | "IFCMATERIALPROFILESETUSAGE" => file.deref(mat.attr(0))?,
            "IFCMATERIALLAYERSET" => file.deref(file.deref(mat.attr(0).as_list()?.first()?)?.attr(0))?,
            "IFCMATERIALPROFILESET" => file.deref(file.deref(mat.attr(2).as_list()?.first()?)?.attr(2))?,
            "IFCMATERIALLIST" => file.deref(mat.attr(0).as_list()?.first()?)?,
            // What an element is made of part by part (a window: frame, glass):
            // the first part's material is the element's.
            "IFCMATERIALCONSTITUENTSET" => file.deref(mat.attr(2).as_list()?.first()?)?,
            "IFCMATERIALCONSTITUENT" => file.deref(mat.attr(2))?,
            _ => return None,
        };
    }
    None
}

fn read_pset(file: &StepFile, units: &UnitScales, def: &StepEntity, issues: &mut Vec<String>) -> PropertySet {
    let mut ps = PropertySet::new(def.attr(2).as_str().unwrap_or("Pset"));
    for v in def.attr(4).as_list().unwrap_or(&[]) {
        let Some(p) = file.deref(v) else { continue };
        let Some(name) = p.attr(0).as_str() else { continue };
        let unit = match p.name.as_str() {
            "IFCPROPERTYSINGLEVALUE" | "IFCPROPERTYLISTVALUE" => p.attr(3),
            "IFCPROPERTYBOUNDEDVALUE" => p.attr(4),
            "IFCPROPERTYENUMERATEDVALUE" => file.deref(p.attr(3)).map_or(&StepValue::Null, |enumeration| enumeration.attr(2)),
            _ => &StepValue::Null,
        };
        let Some(own_units) = units.overriding(file, unit) else {
            issues.push(format!("#{}: unsupported or invalid explicit property unit; property {name} left out", p.id));
            continue;
        };
        let one = |v: &StepValue| property_value(v, &own_units);
        // Several values of one property are kept as a text listing them.
        let several = |values: &StepValue| -> Option<PValue> {
            let mut read: Vec<PValue> = values.as_list()?.iter().filter_map(one).collect();
            match read.len() {
                0 => None,
                1 => read.pop(),
                _ => Some(PValue::Text(read.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))),
            }
        };
        let value = match p.name.as_str() {
            "IFCPROPERTYSINGLEVALUE" => one(p.attr(2)),
            "IFCPROPERTYENUMERATEDVALUE" | "IFCPROPERTYLISTVALUE" => several(p.attr(2)),
            "IFCPROPERTYBOUNDEDVALUE" => match (one(p.attr(3)), one(p.attr(2))) {
                (Some(low), Some(high)) => Some(PValue::Text(format!("{low} – {high}"))),
                (low, high) => low.or(high),
            },
            other => {
                // Said once for each kind, however many there are.
                let issue = format!("properties of kind {other} are not read");
                if !issues.contains(&issue) {
                    issues.push(issue);
                }
                continue;
            }
        };
        if let Some(value) = value {
            ps.set(name, value);
        }
    }
    ps
}

fn property_value(value: &StepValue, units: &UnitScales) -> Option<PValue> {
    match value {
        StepValue::Typed(t, inner) => typed_to_pvalue(t, inner, units),
        StepValue::Str(st) => Some(PValue::Text(st.clone())),
        StepValue::Real(x) => Some(PValue::Real(*x)),
        StepValue::Integer(n) => Some(PValue::Integer(*n)),
        StepValue::Enum(en) if en == "T" => Some(PValue::Bool(true)),
        StepValue::Enum(en) if en == "F" => Some(PValue::Bool(false)),
        _ => None,
    }
    .filter(finite_value)
}

/// A number too large to be a number once scaled to millimetres is no value: the design could
/// not save it as one.
fn finite_value(value: &PValue) -> bool {
    match value {
        PValue::Real(x) | PValue::LengthMm(x) | PValue::AreaMm2(x) | PValue::VolumeMm3(x) | PValue::MassG(x) => x.is_finite(),
        PValue::Text(_) | PValue::Bool(_) | PValue::Integer(_) => true,
    }
}

fn typed_to_pvalue(t: &str, inner: &StepValue, units: &UnitScales) -> Option<PValue> {
    match t {
        "IFCBOOLEAN" | "IFCLOGICAL" => match inner {
            StepValue::Enum(e) if e == "T" => Some(PValue::Bool(true)),
            StepValue::Enum(e) if e == "F" => Some(PValue::Bool(false)),
            _ => None,
        },
        "IFCINTEGER" | "IFCCOUNTMEASURE" => inner.as_f64().map(|x| PValue::Integer(x as i64)),
        "IFCLABEL" | "IFCTEXT" | "IFCIDENTIFIER" => inner.as_str().map(|s| PValue::Text(s.to_string())),
        "IFCLENGTHMEASURE" | "IFCPOSITIVELENGTHMEASURE" => inner.as_f64().map(|x| PValue::LengthMm(x * units.length_to_mm)),
        "IFCAREAMEASURE" => inner.as_f64().map(|x| PValue::AreaMm2(x * units.area_to_mm2)),
        "IFCVOLUMEMEASURE" => inner.as_f64().map(|x| PValue::VolumeMm3(x * units.volume_to_mm3)),
        "IFCMASSMEASURE" => inner.as_f64().map(|x| PValue::MassG(x * units.mass_to_g)),
        _ => inner.as_f64().map(PValue::Real).or_else(|| inner.as_str().map(|s| PValue::Text(s.to_string()))),
    }
}

fn read_quantities(file: &StepFile, units: &UnitScales, def: &StepEntity, issues: &mut Vec<String>) -> crate::quantities::QuantitySet {
    use crate::quantities::QuantityValue;
    let mut q = crate::quantities::QuantitySet { name: def.attr(2).as_str().unwrap_or("BaseQuantities").to_string(), quantities: Vec::new() };
    for v in def.attr(5).as_list().unwrap_or(&[]) {
        let Some(e) = file.deref(v) else { continue };
        let Some(own_units) = units.overriding(file, e.attr(2)) else {
            issues.push(format!("#{}: unsupported or invalid explicit quantity unit; quantity left out", e.id));
            continue;
        };
        let Some(number) = e.attr(3).as_f64() else {
            issues.push(format!("#{}: quantity value is not a number", e.id));
            continue;
        };
        let value = match e.name.as_str() {
            "IFCQUANTITYLENGTH" => QuantityValue::LengthMm(number * own_units.length_to_mm),
            "IFCQUANTITYAREA" => QuantityValue::AreaMm2(number * own_units.area_to_mm2),
            "IFCQUANTITYVOLUME" => QuantityValue::VolumeMm3(number * own_units.volume_to_mm3),
            "IFCQUANTITYWEIGHT" => QuantityValue::MassG(number * own_units.mass_to_g),
            "IFCQUANTITYCOUNT" | "IFCQUANTITYNUMBER" => QuantityValue::Count(number),
            _ => {
                issues.push(format!("#{}: quantity kind {} is not supported", e.id, e.name));
                continue;
            }
        };
        if value.as_number().is_finite() {
            q.quantities.push(crate::quantities::Quantity { name: e.attr(0).as_str().unwrap_or("").to_string(), value });
        } else {
            issues.push(format!("#{}: quantity value overflows its canonical unit", e.id));
        }
    }
    q
}

fn quantity_summary(sets: &[crate::quantities::QuantitySet]) -> crate::ElementQuantities {
    use crate::quantities::QuantityValue;
    let mut out = crate::ElementQuantities::default();
    for quantity in sets.iter().flat_map(|set| &set.quantities) {
        match (&*quantity.name, &quantity.value) {
            ("Length", QuantityValue::LengthMm(value)) => out.length_mm = Some(*value),
            ("NetArea" | "Area", QuantityValue::AreaMm2(value)) => out.area_mm2 = Some(*value),
            ("NetVolume" | "Volume", QuantityValue::VolumeMm3(value)) => out.volume_mm3 = Some(*value),
            ("NetWeight" | "Weight", QuantityValue::MassG(value)) => out.mass_g = Some(*value),
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Georeferencing
// ---------------------------------------------------------------------------

fn read_georef(file: &StepFile, units: &UnitScales, site: Option<&StepEntity>) -> Option<Georeference> {
    let project_unit_m = units.length_to_mm / 1000.0;
    let mut g: Option<Georeference> = None;

    if let Some(mc) = file.of_type("IFCMAPCONVERSION").next() {
        let crs = file.deref(mc.attr(1));
        // Map coordinates use the CRS's map unit, or the project's without one.
        let map_unit_m = crs
            .and_then(|c| file.deref(c.attr(6)))
            .filter(|u| u.attr(1).as_enum() == Some("LENGTHUNIT"))
            .and_then(|u| unit_size_si(file, u))
            .unwrap_or(project_unit_m);
        g = Some(georef_from(
            crs.and_then(|c| c.attr(0).as_str()).unwrap_or(""),
            [mc.attr(2).as_f64(), mc.attr(3).as_f64(), mc.attr(4).as_f64()],
            [mc.attr(5).as_f64(), mc.attr(6).as_f64()],
            mc.attr(7).as_f64(),
            map_unit_m,
            project_unit_m,
        ));
    } else if let Some(conversion) = raw_pset(file, "ePSet_MapConversion") {
        // IFC2X3: the same values as property sets on the project or site.
        let crs = raw_pset(file, "ePSet_ProjectedCRS").unwrap_or_default();
        let text = |k: &str| crs.iter().find(|(n, _)| *n == k).and_then(|(_, v)| v.as_str());
        let num = |k: &str| conversion.iter().find(|(n, _)| *n == k).and_then(|(_, v)| v.as_f64());
        let map_unit_m = match text("MapUnit").map(str::to_ascii_uppercase).as_deref() {
            Some("METRE") | Some("METER") | Some("M") => 1.0,
            Some("MILLIMETRE") | Some("MILLIMETER") | Some("MM") => 0.001,
            _ => project_unit_m,
        };
        g = Some(georef_from(
            text("Name").unwrap_or(""),
            [num("Eastings"), num("Northings"), num("OrthogonalHeight")],
            [num("XAxisAbscissa"), num("XAxisOrdinate")],
            num("Scale"),
            map_unit_m,
            project_unit_m,
        ));
    }

    // Site latitude/longitude/elevation enrich whatever we found.
    if let Some(site) = site {
        let lat = dms_to_deg(site.attr(9));
        let lon = dms_to_deg(site.attr(10));
        let elev = site.attr(11).as_f64().map(|x| x * project_unit_m);
        if lat.is_some() || lon.is_some() || elev.is_some() {
            let g = g.get_or_insert(Georeference {
                epsg: 0,
                eastings_m: 0.0,
                northings_m: 0.0,
                orthogonal_height_m: 0.0,
                rotation_deg: 0.0,
                scale: 1.0,
                site_latitude_deg: None,
                site_longitude_deg: None,
                site_elevation_m: None,
            });
            g.site_latitude_deg = lat;
            g.site_longitude_deg = lon;
            g.site_elevation_m = elev;
        }
    }
    g
}

/// Build a georeference from a map conversion's raw values. Eastings,
/// northings and height are in map units; `Scale` carries project lengths
/// into map units, so the unit ratio is taken back out of it.
fn georef_from(
    crs_name: &str,
    position: [Option<f64>; 3],
    x_axis: [Option<f64>; 2],
    scale: Option<f64>,
    map_unit_m: f64,
    project_unit_m: f64,
) -> Georeference {
    let abscissa = x_axis[0].unwrap_or(1.0);
    let ordinate = x_axis[1].unwrap_or(0.0);
    // (A design saves only numbers, so one that overflowed in the unit change falls back.)
    let finite = |x: f64, or: f64| if x.is_finite() { x } else { or };
    Georeference {
        epsg: crs_name.to_ascii_uppercase().strip_prefix("EPSG:").and_then(|n| n.trim().parse().ok()).unwrap_or(0),
        eastings_m: finite(position[0].unwrap_or(0.0) * map_unit_m, 0.0),
        northings_m: finite(position[1].unwrap_or(0.0) * map_unit_m, 0.0),
        orthogonal_height_m: finite(position[2].unwrap_or(0.0) * map_unit_m, 0.0),
        rotation_deg: finite(geometry::heading([abscissa, ordinate]).to_degrees(), 0.0),
        scale: finite(scale.unwrap_or(1.0) * map_unit_m / project_unit_m, 1.0),
        site_latitude_deg: None,
        site_longitude_deg: None,
        site_elevation_m: None,
    }
}

/// A property set's single values by name, as written (no unit conversion).
fn raw_pset<'a>(file: &'a StepFile, name: &str) -> Option<Vec<(&'a str, &'a StepValue)>> {
    let def = file.of_type("IFCPROPERTYSET").find(|d| d.attr(2).as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))?;
    Some(
        def.attr(4)
            .as_list()
            .unwrap_or(&[])
            .iter()
            .filter_map(|v| {
                let p = file.deref(v)?;
                Some((p.attr(0).as_str()?, p.attr(2)))
            })
            .collect(),
    )
}

fn dms_to_deg(v: &StepValue) -> Option<f64> {
    let parts = v.as_list()?;
    if parts.is_empty() {
        return None;
    }
    let get = |i: usize| parts.get(i).and_then(|p| p.as_f64()).unwrap_or(0.0);
    let deg = get(0);
    let sign = if deg < 0.0 || parts.iter().any(|p| p.as_f64().unwrap_or(0.0) < 0.0) { -1.0 } else { 1.0 };
    Some(sign * (get(0).abs() + get(1).abs() / 60.0 + get(2).abs() / 3600.0 + get(3).abs() / 3600.0e6))
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// What reading one element's body gathers: the solids that could be read,
/// and whether any part of the body could not.
#[derive(Default)]
struct Body {
    solids: Vec<ImportedGeometry>,
    /// The look of each of the solids, one for each.
    looks: Vec<Option<Look>>,
    incomplete: bool,
    /// A boolean result takes all of a solid away: the file's own cuts leave nothing of it.
    vanished: bool,
}

/// The looks a file gives: to the items shapes are made of, and to
/// materials.
#[derive(Default)]
struct Styles {
    of_item: std::collections::HashMap<u64, Look>,
    /// By the material's name, in the file's order.
    of_material: Vec<(String, Look)>,
}

impl Styles {
    fn collect(file: &StepFile) -> Styles {
        let mut styles = Styles::default();
        for styled in file.of_type("IFCSTYLEDITEM") {
            let Some(item) = styled.attr(0).as_ref_id() else { continue };
            if let Some(look) = look_of(file, styled) {
                styles.of_item.insert(item, look);
            }
        }
        for said in file.of_type("IFCMATERIALDEFINITIONREPRESENTATION") {
            let Some(name) = file.deref(said.attr(3)).and_then(|material| material.attr(0).as_str()) else { continue };
            let look = said
                .attr(2)
                .as_list()
                .unwrap_or(&[])
                .iter()
                .filter_map(|representation| file.deref(representation))
                .flat_map(|representation| representation.attr(3).as_list().unwrap_or(&[]))
                .filter_map(|item| file.deref(item))
                .find_map(|styled| look_of(file, styled));
            if let Some(look) = look.filter(|_| !styles.of_material.iter().any(|(known, _)| known == name)) {
                styles.of_material.push((name.to_string(), look));
            }
        }
        styles
    }

    /// The look of an item: the one handed down to it (a shape placed
    /// many times takes the look of each placing), or else its own.
    fn look(&self, item: &StepEntity, handed_down: Option<&Look>) -> Option<Look> {
        handed_down.or(self.of_item.get(&item.id)).cloned()
    }
}

/// The look a styled item gives: the colour of the first of its surface
/// styles that has one, and how clear it is. Styles hang on the item
/// directly, or through a style assignment (IFC2X3).
fn look_of(file: &StepFile, styled: &StepEntity) -> Option<Look> {
    let entities = |list: &StepValue| -> Vec<&StepEntity> { list.as_list().unwrap_or(&[]).iter().filter_map(|v| file.deref(v)).collect() };
    for style in entities(styled.attr(1)) {
        let surfaces = match style.name.as_str() {
            "IFCPRESENTATIONSTYLEASSIGNMENT" => entities(style.attr(0)),
            _ => vec![style],
        };
        for surface in surfaces.into_iter().filter(|s| s.name == "IFCSURFACESTYLE") {
            for shading in entities(surface.attr(2)) {
                if !matches!(shading.name.as_str(), "IFCSURFACESTYLERENDERING" | "IFCSURFACESTYLESHADING") {
                    continue;
                }
                let Some(colour) = file.deref(shading.attr(0)) else { continue };
                let (Some(red), Some(green), Some(blue)) = (colour.attr(1).as_f64(), colour.attr(2).as_f64(), colour.attr(3).as_f64()) else {
                    continue;
                };
                let transparency = shading.attr(1).as_f64().unwrap_or(0.0);
                return Some(Look::from_parts(surface.attr(0).as_str().unwrap_or(""), [red, green, blue], 1.0 - transparency));
            }
        }
    }
    None
}

fn read_geometry(
    file: &StepFile,
    units: &UnitScales,
    styles: &Styles,
    element: &StepEntity,
    profile_hint: &mut Option<ColdFormedProfile>,
    issues: &mut Vec<String>,
) -> Body {
    let mut out = Body::default();
    let placement = match resolve_placement(file, units, element.attr(5)) {
        Ok(placement) => placement,
        Err(reason) => {
            issues.push(format!("#{}: {reason}; geometry left out", element.id));
            out.incomplete = true;
            return out;
        }
    };
    let frame = Frame::rigid(placement);
    let mut budget = MOST_ITEMS;
    let Some(shape) = file.deref(element.attr(6)) else { return out };
    if shape.name != "IFCPRODUCTDEFINITIONSHAPE" {
        issues.push(format!("#{}: unsupported shape {}", element.id, shape.name));
        out.incomplete = true;
        return out;
    }
    for rep_ref in shape.attr(2).as_list().unwrap_or(&[]) {
        let Some(rep) = file.deref(rep_ref) else { continue };
        if rep.name != "IFCSHAPEREPRESENTATION" {
            continue;
        }
        if !is_body(rep) {
            continue;
        }
        for item_ref in rep.attr(3).as_list().unwrap_or(&[]) {
            let Some(item) = file.deref(item_ref) else {
                missing_item(element.id, item_ref, issues, &mut out);
                continue;
            };
            read_items(file, units, styles, item, &frame, None, element.id, profile_hint, issues, (0, &mut budget), &mut out);
        }
    }
    out
}

/// A body item the file names but does not hold: the body is read without it, and said to be
/// incomplete.
fn missing_item(element_id: u64, item: &StepValue, issues: &mut Vec<String>, out: &mut Body) {
    match item.as_ref_id() {
        Some(id) => issues.push(format!("#{element_id}: body item #{id} not found; geometry incomplete")),
        None => issues.push(format!("#{element_id}: body item is no reference; geometry incomplete")),
    }
    out.incomplete = true;
}

/// The most representation items one element's shape is read from, mapped and boolean items
/// counted each time they are reached: a file that maps a representation into itself over and
/// over would otherwise ask for more solids than memory holds.
const MOST_ITEMS: usize = 10_000;

/// Whether a shape representation is the element's solid. An element also
/// carries its axis, footprint or bounding box, directly or as a mapped
/// shape; those are not part of the body to rebuild.
fn is_body(representation: &StepEntity) -> bool {
    let identifier = representation.attr(1).as_str().unwrap_or("");
    identifier.is_empty() || identifier.eq_ignore_ascii_case("Body") || identifier.eq_ignore_ascii_case("Facetation")
}

/// Read one representation item into `out`, following mapped items (shared
/// geometry placed by a transformation) and boolean results down to solids.
/// Whatever cannot be read marks the body incomplete. `handed_down` is the
/// look of what the item is a part of, where that has one.
#[allow(clippy::too_many_arguments)]
fn read_items(
    file: &StepFile,
    units: &UnitScales,
    styles: &Styles,
    item: &StepEntity,
    frame: &Frame,
    handed_down: Option<&Look>,
    element_id: u64,
    profile_hint: &mut Option<ColdFormedProfile>,
    issues: &mut Vec<String>,
    (depth, budget): (u32, &mut usize),
    out: &mut Body,
) {
    if depth > 4 || *budget == 0 || units.watch.cancelled() {
        issues.push(format!("#{element_id}: representation expansion limit reached or import cancelled"));
        out.incomplete = true;
        return;
    }
    *budget -= 1;
    let look = styles.look(item, handed_down);
    match item.name.as_str() {
        "IFCCSGSOLID" => {
            if let Some(root) = file.deref(item.attr(0)) {
                read_items(file, units, styles, root, frame, look.as_ref(), element_id, profile_hint, issues, (depth + 1, budget), out);
            } else {
                issues.push(format!("#{element_id}: CSG solid #{} has no root expression", item.id));
                out.incomplete = true;
            }
        }
        "IFCMAPPEDITEM" => {
            let Some(base) = frame.as_placement() else {
                issues.push(format!("#{element_id}: mapped item inside a scaled or mirrored one is not supported"));
                out.incomplete = true;
                return;
            };
            let Some((map, mapped_rep)) = file.deref(item.attr(0)).and_then(|map| Some((map, file.deref(map.attr(1))?))) else {
                out.incomplete = true;
                return;
            };
            if !is_body(mapped_rep) {
                return;
            }
            let map_origin = file.deref(map.attr(0)).map(|p| axis2placement3d(file, units, p)).unwrap_or_default();
            let map = match item.attr(1) {
                StepValue::Null => None,
                value => {
                    let Some(map) = file.deref(value).and_then(|t| transformation_operator(file, units, t)) else {
                        issues.push(format!("#{element_id}: unsupported mapped-item transformation; geometry left out"));
                        out.incomplete = true;
                        return;
                    };
                    Some(map)
                }
            };
            let mapped = Frame::mapped(base, map, map_origin);
            for item_ref in mapped_rep.attr(3).as_list().unwrap_or(&[]) {
                let Some(inner) = file.deref(item_ref) else {
                    missing_item(element_id, item_ref, issues, out);
                    continue;
                };
                read_items(file, units, styles, inner, &mapped, look.as_ref(), element_id, profile_hint, issues, (depth + 1, &mut *budget), out);
            }
        }
        "IFCBOOLEANCLIPPINGRESULT" | "IFCBOOLEANRESULT" => {
            // A chain of results: a solid with one thing after another
            // taken away from it, however many (a layer of a wall written
            // as the whole wall less each of its other layers). What is
            // taken away is read as a box where it is one, as a mesh
            // otherwise; a half space as a box or a prism as large as the
            // solid; a union is left out and said.
            let mut link = item;
            let mut reduced = false;
            let mut links = 0;
            let (mut boxes, mut bodies): (Vec<Extrusion>, Vec<Mesh>) = (Vec::new(), Vec::new());
            let mut halves: Vec<HalfSpace> = Vec::new();
            let first = loop {
                if units.watch.cancelled() {
                    out.incomplete = true;
                    return;
                }
                links += 1;
                let cutter = file.deref(link.attr(2)).filter(|_| link.attr(0).as_enum() == Some("DIFFERENCE"));
                match cutter {
                    Some(second) if HalfSpace::is_one(second) => match HalfSpace::read(file, units, second, frame) {
                        Some(half) => halves.push(half),
                        None => reduced = true,
                    },
                    cutter => match cutter.and_then(|second| read_cutter(file, units, second, frame, element_id, issues)) {
                        Some(ImportedGeometry::Extrusion(taken)) => boxes.push(taken),
                        Some(ImportedGeometry::Mesh(taken) | ImportedGeometry::WithVoids(taken)) => bodies.push(taken),
                        Some(ImportedGeometry::CutPieces(_) | ImportedGeometry::Surface(_)) | None => reduced = true,
                    },
                }
                match file.deref(link.attr(1)) {
                    // (A file whose results go round in a circle ends here.)
                    Some(next) if links < 10_000 && matches!(next.name.as_str(), "IFCBOOLEANCLIPPINGRESULT" | "IFCBOOLEANRESULT") => link = next,
                    other => break other.filter(|_| links < 10_000),
                }
            };
            let Some(first) = first else {
                out.incomplete = true;
                return;
            };
            let mut base = Body::default();
            read_items(file, units, styles, first, frame, look.as_ref(), element_id, profile_hint, issues, (depth + 1, &mut *budget), &mut base);
            // A half space has no end: what it takes away is as large as the solid is.
            let around = base.solids.iter().filter_map(ImportedGeometry::bounds).reduce(geometry::union_bounds);
            for half in &halves {
                match around.map(|(low, high)| half.within(low, high)) {
                    Some(Ok(Some(ImportedGeometry::Extrusion(taken)))) => boxes.push(taken),
                    Some(Ok(Some(ImportedGeometry::Mesh(taken) | ImportedGeometry::WithVoids(taken)))) => bodies.push(taken),
                    Some(Ok(None)) | None => {}
                    Some(Ok(Some(ImportedGeometry::CutPieces(_) | ImportedGeometry::Surface(_)))) | Some(Err(())) => reduced = true,
                }
            }
            if reduced {
                issues.push(format!("#{element_id}: boolean result reduced to its first operand"));
            }
            out.incomplete |= base.incomplete || reduced;
            out.vanished |= base.vanished;
            // Cut only this BooleanResult's first operand, never sibling representation items.
            match boxes.iter().map(Extrusion::to_mesh).collect::<Result<Vec<_>, _>>() {
                Ok(meshes) => bodies.extend(meshes),
                Err(why) => {
                    issues.push(format!("#{element_id}: boolean cutter not meshed: {why}; first operand retained"));
                    out.incomplete = true;
                    out.solids.extend(base.solids);
                    out.looks.extend(base.looks);
                    return;
                }
            }
            let had = !base.solids.is_empty();
            let before = out.solids.len();
            for (solid, look) in base.solids.into_iter().zip(base.looks) {
                let grouped = matches!(solid, ImportedGeometry::CutPieces(_));
                let group_start = out.solids.len();
                for solid in solid.into_parts() {
                    let look = look.clone();
                    let mut cut_pieces = None;
                    if bodies.len() == boxes.len()
                        && let ImportedGeometry::Extrusion(extrusion) = &solid
                        && let Ok(pieces) = crate::pierce::try_pierce_watched(extrusion, &boxes, units.watch)
                    {
                        let bounds = extrusion.as_profile().bounds();
                        if pieces.len() < 2 || !boxes.iter().any(|tool| crate::csg::may_enclose(bounds, tool.as_profile().bounds())) {
                            let pieces = ImportedGeometry::from_cut_parts(pieces.into_iter().map(ImportedGeometry::Extrusion).collect());
                            out.looks.extend(pieces.as_ref().map(|_| look));
                            out.solids.extend(pieces);
                            continue;
                        }
                        cut_pieces = Some(pieces);
                    }
                    if units.watch.cancelled() {
                        out.incomplete = true;
                        return;
                    }
                    let mut hollow = matches!(solid, ImportedGeometry::WithVoids(_));
                    let mut left = match solid {
                        ImportedGeometry::Surface(_) => {
                            issues.push(format!("#{element_id}: an open surface cannot be a solid Boolean operand"));
                            out.incomplete = true;
                            continue;
                        }
                        solid => match solid.to_mesh() {
                            Ok(mesh) => mesh,
                            Err(why) => {
                                issues.push(format!("#{element_id}: boolean operand not meshed: {why}"));
                                out.incomplete = true;
                                continue;
                            }
                        },
                    };
                    let mut refused = false;
                    for taken in &bodies {
                        if units.watch.cancelled() {
                            out.incomplete = true;
                            return;
                        }
                        match crate::csg::subtract(&left, taken) {
                            Ok(rest) => {
                                let may_enclose = crate::csg::may_enclose(left.bounds(), taken.bounds());
                                left = rest;
                                if hollow || may_enclose {
                                    match crate::csg::hollow_boundary(&left) {
                                        Ok(Some(boundary)) => {
                                            left = boundary;
                                            hollow = true;
                                        }
                                        Ok(None) => hollow = false,
                                        Err(why) => {
                                            hollow = false;
                                            issues.push(format!("#{element_id}: cannot classify cavity shells: {why}"));
                                        }
                                    }
                                }
                            }
                            Err(why) if cut_pieces.is_some() => {
                                refused = true;
                                issues.push(format!("#{element_id}: cavity boundary refused: {why}; retaining cut pieces"));
                                break;
                            }
                            Err(why) => {
                                issues.push(format!("#{element_id}: subtraction refused: {why}; this cut was not applied"));
                                out.incomplete = true;
                            }
                        }
                    }
                    // Nothing left of it: it is no part of the element.
                    if (!hollow || refused)
                        && let Some(pieces) = cut_pieces
                    {
                        let pieces = ImportedGeometry::from_cut_parts(pieces.into_iter().map(ImportedGeometry::Extrusion).collect());
                        out.looks.extend(pieces.as_ref().map(|_| look));
                        out.solids.extend(pieces);
                    } else if !left.is_empty() {
                        out.solids.push(if hollow { ImportedGeometry::WithVoids(left) } else { ImportedGeometry::Mesh(left) });
                        out.looks.push(look);
                    }
                }
                if grouped {
                    let pieces = ImportedGeometry::from_cut_parts(out.solids.drain(group_start..).collect());
                    out.looks.truncate(group_start);
                    out.looks.extend(pieces.as_ref().map(|_| look));
                    out.solids.extend(pieces);
                }
            }
            out.vanished |= had && out.solids.len() == before && !out.incomplete;
        }
        _ => match read_item(file, units, item, frame, element_id, profile_hint, issues) {
            Some(solid) => {
                out.solids.push(solid);
                out.looks.push(look);
            }
            None => {
                issues.push(format!("#{element_id}: invalid or unsupported geometry item #{} ({}) left out", item.id, item.name));
                out.incomplete = true;
            }
        },
    }
}

/// Read one solid: an extrusion, or a tessellated or faceted body.
fn read_item(
    file: &StepFile,
    units: &UnitScales,
    item: &StepEntity,
    frame: &Frame,
    element_id: u64,
    profile_hint: &mut Option<ColdFormedProfile>,
    issues: &mut Vec<String>,
) -> Option<ImportedGeometry> {
    match item.name.as_str() {
        "IFCEXTRUDEDAREASOLID" | "IFCBLOCK" => {
            let (profile, holes, analytic_rings, position, direction, depth_mm) = if item.name == "IFCBLOCK" {
                let length = |n| item.attr(n).as_f64().map(|value| value * units.length_to_mm).filter(|v| v.is_finite() && *v > 0.0);
                let (x, y, z) = (length(1)?, length(2)?, length(3)?);
                let axis = file.deref(item.attr(0)).filter(|p| p.name == "IFCAXIS2PLACEMENT3D")?;
                let coords = file.deref(axis.attr(0)).filter(|p| p.name == "IFCCARTESIANPOINT")?.attr(0).as_list()?;
                if coords.len() != 3 || !coords.iter().all(|c| c.as_f64().is_some_and(|x| (x * units.length_to_mm).is_finite())) {
                    return None;
                }
                // A block starts at its placement origin, unlike a centred IfcRectangleProfileDef.
                (vec![[0., 0.], [x, 0.], [x, y], [0., y]], vec![], vec![], axis2placement3d(file, units, axis), [0., 0., 1.], z)
            } else {
                let profile_entity = file.deref(item.attr(0))?;
                let (profile, holes) = read_profile(file, units, profile_entity, profile_hint, issues)?;
                let position = file.deref(item.attr(1)).map(|p| axis2placement3d(file, units, p)).unwrap_or_default();
                let direction = file.deref(item.attr(2)).and_then(dir3).unwrap_or([0.0, 0.0, 1.0]);
                (profile, holes, analytic_profile_rings(file, profile_entity), position, direction, item.attr(3).as_f64()? * units.length_to_mm)
            };
            let Some(image) = frame.sweep(&position, direction, depth_mm) else {
                issues.push(format!("#{element_id}: sheared extrusion is not supported"));
                return None;
            };
            Some(ImportedGeometry::Extrusion(Extrusion {
                profile: image.ring(profile),
                holes: holes.into_iter().map(|ring| image.ring(ring)).collect(),
                analytic_rings,
                depth_mm: image.depth,
                direction: image.direction,
                placement: image.placement,
            }))
        }
        "IFCTRIANGULATEDFACESET" => {
            let point_list = file.deref(item.attr(0))?;
            let mut positions = Vec::new();
            for p in point_list.attr(0).as_list().unwrap_or(&[]) {
                let c = p.as_list()?;
                let pt =
                    [c.first()?.as_f64()? * units.length_to_mm, c.get(1)?.as_f64()? * units.length_to_mm, c.get(2)?.as_f64()? * units.length_to_mm];
                positions.push(frame.point(pt));
            }
            let remap = match item.attr(4) {
                StepValue::Null => None,
                value => Some(value.as_list()?),
            };
            let corner = |v: &StepValue| {
                let index = |value: &StepValue| {
                    value.as_f64().filter(|x| x.is_finite() && x.fract() == 0.0 && *x >= 1.0 && *x <= u32::MAX as f64).map(|x| x as u32 - 1)
                };
                let mut at = index(v)?;
                if let Some(map) = remap {
                    at = index(map.get(at as usize)?)?;
                }
                ((at as usize) < positions.len()).then_some(at)
            };
            let mut triangles = Vec::new();
            for t in item.attr(3).as_list().unwrap_or(&[]) {
                let idx = t.as_list()?;
                if idx.len() != 3 {
                    return None;
                }
                triangles.push([corner(idx.first()?)?, corner(idx.get(1)?)?, corner(idx.get(2)?)?]);
            }
            let mesh = Mesh::new(positions, triangles);
            Some(if item.attr(2).as_enum() == Some("F") { ImportedGeometry::Surface(mesh) } else { ImportedGeometry::Mesh(mesh) })
        }
        "IFCSWEPTDISKSOLID" => {
            if !matches!(item.attr(3), StepValue::Null) || !matches!(item.attr(4), StepValue::Null) {
                issues.push(format!("#{element_id}: SweptDiskSolid StartParam/EndParam trimming is not supported; geometry left out"));
                return None;
            }
            // A round bar along a line in space: reinforcement, pipes.
            let Some(path) = file.deref(item.attr(0)).and_then(|curve| shapes::path_points(file, &units.shapes(), curve)) else {
                issues.push(format!("#{element_id}: swept-disk directrix is unsupported, invalid, cancelled or exceeds the curve expansion limit"));
                return None;
            };
            let radius = item.attr(1).as_f64()? * units.length_to_mm;
            if !radius.is_finite() || radius <= 0.0 {
                issues.push(format!("#{element_id}: swept-disk radius must be finite and positive"));
                return None;
            }
            let mesh = match item.attr(2) {
                StepValue::Null => crate::faceted_exchange::tube::tube(&path, radius, crate::geometry::CIRCLE_SIDES as u32),
                value => {
                    let Some(inner) = value.as_f64().map(|r| r * units.length_to_mm).filter(|r| r.is_finite() && *r > 0. && *r < radius) else {
                        issues.push(format!("#{element_id}: swept-disk inner radius must be positive and smaller than the outer radius"));
                        return None;
                    };
                    crate::faceted_exchange::tube::hollow_tube(&path, radius, inner, crate::geometry::CIRCLE_SIDES as u32)
                }
            };
            let mut mesh = mesh
                .inspect_err(|why| {
                    issues.push(format!("#{element_id}: swept-disk geometry not meshed: {why}"));
                })
                .ok()?;
            mesh.map_positions(|p| frame.point(p));
            (!mesh.is_empty()).then_some(ImportedGeometry::Mesh(mesh))
        }
        _ => {
            // Shapes made of flat faces: breps, surface models, face sets.
            let mut approximate = false;
            let faces = shapes::faces(file, &units.shapes(), item, &mut approximate);
            // Curved advanced faces as the exact shape they are, which their edges alone are not.
            if (approximate || faces.is_none())
                && let Some(advanced::Exact { mut mesh, open }) = advanced::read(file, &units.shapes(), item)
            {
                mesh.map_positions(|p| frame.point(p));
                return Some(if open {
                    ImportedGeometry::Surface(mesh)
                } else if item.name == "IFCADVANCEDBREPWITHVOIDS" {
                    ImportedGeometry::WithVoids(mesh)
                } else {
                    ImportedGeometry::Mesh(mesh)
                });
            }
            let Some(faces) = faces else {
                issues.push(format!("#{element_id}: unsupported representation item {}", item.name));
                return None;
            };
            if approximate {
                issues.push(format!("#{element_id}: curved faces approximated from their edges"));
            }
            // Each shell of the item is welded on its own: a surface model is often
            // several solids' skins that lie on each other, and corners shared across
            // them would make one tangle of surfaces of what are closed shells.
            let mut mesh = Mesh::default();
            let mut shell = Mesh::default();
            let mut of = faces.first().map_or(0, |face| face.shell);
            let open = faces.iter().any(|face| face.open);
            let weld_shell = |shell: &mut Mesh, issues: &mut Vec<String>| {
                shell.weld().inspect_err(|why| issues.push(format!("#{element_id}: cannot weld source faces: {why}"))).ok()
            };
            for face in faces {
                if face.shell != of {
                    weld_shell(&mut shell, issues)?;
                    mesh.append(&shell);
                    shell = Mesh::default();
                    of = face.shell;
                }
                let place = |ring: &[[f64; 3]]| ring.iter().map(|p| frame.point(*p)).collect::<Vec<_>>();
                let mut outer = place(&face.outer);
                let mut holes: Vec<Vec<[f64; 3]>> = face.holes.iter().map(|h| place(h)).collect();
                match repair_outer_bound(&mut outer, &mut holes, 1e-4) {
                    Ok(true) => issues.push(format!("#{element_id}: mislabeled face outer bound corrected from its enclosing ring")),
                    Ok(false) => {}
                    Err(why) => {
                        issues.push(format!("#{element_id}: invalid or ambiguous face bounds: {why}; geometry left out"));
                        return None;
                    }
                }
                let (points, triangles) = triangulate_face(&outer, &holes);
                shell.push_face(&points, &triangles);
            }
            weld_shell(&mut shell, issues)?;
            mesh.append(&shell);
            (!mesh.is_empty()).then_some(if open {
                ImportedGeometry::Surface(mesh)
            } else if matches!(item.name.as_str(), "IFCFACETEDBREPWITHVOIDS" | "IFCADVANCEDBREPWITHVOIDS") {
                ImportedGeometry::WithVoids(mesh)
            } else {
                ImportedGeometry::Mesh(mesh)
            })
        }
    }
}

/// What a boolean result takes away from its first operand: an extrusion
/// as it is, a faceted body that is a box or another prism as that
/// extrusion (both can be cut out as an opening is), any other body as its
/// mesh. (A half space is read by [`HalfSpace`].)
fn read_cutter(
    file: &StepFile,
    units: &UnitScales,
    item: &StepEntity,
    frame: &Frame,
    element_id: u64,
    issues: &mut Vec<String>,
) -> Option<ImportedGeometry> {
    if HalfSpace::is_one(item) {
        return None;
    }
    // A cutter's profile is not the element's, but its geometry diagnostics still are.
    let mut hint = None;
    Some(match read_item(file, units, item, frame, element_id, &mut hint, issues)? {
        ImportedGeometry::Surface(_) => return None,
        boundary @ ImportedGeometry::WithVoids(_) => boundary,
        ImportedGeometry::Extrusion(extrusion) if extrusion.is_straight().is_some() => ImportedGeometry::Extrusion(extrusion),
        ImportedGeometry::Extrusion(extrusion) => ImportedGeometry::Mesh(extrusion.to_mesh().ok()?),
        pieces @ ImportedGeometry::CutPieces(_) => ImportedGeometry::Mesh(pieces.to_mesh().ok()?),
        ImportedGeometry::Mesh(mut mesh) => match extrusion_of(&mesh) {
            Some(found) => ImportedGeometry::Extrusion(found),
            None => {
                // A shell written inside out would take away all but itself.
                if mesh.is_closed() && mesh.volume_mm3() < 0.0 {
                    mesh.turn_inside_out();
                }
                ImportedGeometry::Mesh(mesh)
            }
        },
    })
}

/// All that lies on one side of a plane, taken away from a solid: how a wall
/// is cut to a roof's slope. A polygonal one is that only within a prism.
struct HalfSpace {
    plane: HalfSpacePlane,
    /// Where the polygon that bounds it lies, and the polygon.
    prism: Option<(Placement, Vec<[f64; 2]>)>,
}

impl HalfSpace {
    /// How far past the solid what is taken away reaches (mm), so that no
    /// face of it lies on a face of the solid.
    const PAST: f64 = 10.0;

    fn is_one(item: &StepEntity) -> bool {
        matches!(item.name.as_str(), "IFCHALFSPACESOLID" | "IFCPOLYGONALBOUNDEDHALFSPACE" | "IFCBOXEDHALFSPACE")
    }

    fn read(file: &StepFile, units: &UnitScales, item: &StepEntity, frame: &Frame) -> Option<HalfSpace> {
        let plane = file.deref(item.attr(0)).filter(|surface| surface.name == "IFCPLANE")?;
        let frame = frame.as_placement()?;
        let at = Placement::compose(&frame, &axis2placement3d(file, units, file.deref(plane.attr(0))?));
        // The flag says the plane's normal points away from the half space.
        let reversed = match item.attr(1).as_enum()? {
            "T" => true,
            "F" => false,
            _ => return None,
        };
        let prism = match item.name.as_str() {
            "IFCPOLYGONALBOUNDEDHALFSPACE" => {
                let place = Placement::compose(&frame, &axis2placement3d(file, units, file.deref(item.attr(2))?));
                let ring = shapes::curve_points(file, &units.shapes(), file.deref(item.attr(3))?).filter(|ring| ring.len() >= 3)?;
                Some((place, ring))
            }
            "IFCHALFSPACESOLID" => None,
            // A boxed half space's enclosure cannot be ignored: that would over-cut the base.
            _ => return None,
        };
        Some(HalfSpace { plane: HalfSpacePlane::from_plane(&at, reversed), prism })
    }

    fn within(&self, low: [f64; 3], high: [f64; 3]) -> Result<Option<ImportedGeometry>, ()> {
        let Some((place, ring)) = &self.prism else {
            return Ok(self.plane.slab((low, high), false, Self::PAST).map(extrusion).map(ImportedGeometry::Extrusion));
        };
        let Some((prism, needs_clip)) = self.plane.bounded_prism(place, ring, (low, high), Self::PAST) else { return Ok(None) };
        let prism = extrusion(prism);
        if !needs_clip {
            return Ok(Some(ImportedGeometry::Extrusion(prism)));
        }
        let mesh = prism.to_mesh().map_err(|_| ())?;
        let Some(bounds) = mesh.bounds() else { return Ok(None) };
        let left = match self.plane.slab(bounds, true, Self::PAST) {
            Some(other) => extrusion(other).to_mesh().and_then(|tool| crate::csg::subtract(&mesh, &tool)).map_err(|_| ())?,
            None => mesh,
        };
        Ok((!left.is_empty()).then_some(ImportedGeometry::Mesh(left)))
    }
}

fn extrusion(prism: RightPrism) -> Extrusion {
    Extrusion {
        profile: prism.section,
        holes: Vec::new(),
        analytic_rings: Vec::new(),
        direction: [0.0, 0.0, 1.0],
        depth_mm: prism.depth,
        placement: prism.placement,
    }
}

fn extrusion_of(mesh: &Mesh) -> Option<Extrusion> {
    // Eight corners of a box are one only where its faces close it, however they are turned:
    // a box with a face missing is no solid to take away.
    if let Some(prism) = geometry::box_from_corners(mesh.positions()) {
        return crate::csg::is_solid(mesh).then(|| extrusion(prism));
    }
    if mesh.is_empty() || mesh.triangles().len() > geometry::MAX_PRISM_FACES {
        return None;
    }
    let mut mesh = mesh.clone();
    mesh.weld().ok()?;
    if !mesh.is_closed() {
        return None;
    }
    geometry::prism_from_faces(mesh.positions(), mesh.triangles(), mesh.volume_mm3().abs()).map(extrusion)
}

/// A profile's outline and holes in the extrusion's own plane, millimetres.
fn read_profile(
    file: &StepFile,
    units: &UnitScales,
    p: &StepEntity,
    profile_hint: &mut Option<ColdFormedProfile>,
    issues: &mut Vec<String>,
) -> Option<(Vec<[f64; 2]>, Vec<Vec<[f64; 2]>>)> {
    let outline = profile_outline(file, units, p, profile_hint, issues)?;
    let k = units.length_to_mm;
    let holes: Vec<Vec<[f64; 2]>> = match p.name.as_str() {
        "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
            let mut holes = Vec::new();
            for inner in p.attr(3).as_list().unwrap_or(&[]) {
                let Some(ring) = file.deref(inner).and_then(|curve| shapes::curve_points(file, &units.shapes(), curve)) else {
                    issues.push(format!("#{}: unsupported curve of a void in a profile", p.id));
                    return None;
                };
                holes.push(ring);
            }
            holes
        }
        // The wall thickness leaves the same shape, smaller, as the hole.
        "IFCCIRCLEHOLLOWPROFILEDEF" => {
            let (r, t) = (p.attr(3).as_f64()? * k, p.attr(4).as_f64()? * k);
            vec![geometry::inner_circle_ring(&outline, r, t)]
        }
        "IFCRECTANGLEHOLLOWPROFILEDEF" => {
            let (x, y) = (p.attr(3).as_f64()? * k, p.attr(4).as_f64()? * k);
            let t = p.attr(5).as_f64()? * k;
            vec![geometry::rectangle_ring(x, y, t)]
        }
        _ => Vec::new(),
    };
    // A parameterised profile (rectangle, circle, C, U…) is drawn about its
    // own Position, which need not be the origin: Revit puts a wall's
    // rectangle half a length along the wall.
    if p.name.starts_with("IFCARBITRARY") {
        return Some((outline, holes));
    }
    let Some(position) = file.deref(p.attr(2)) else { return Some((outline, holes)) };
    let coordinate = |v: &StepValue, i: usize| v.as_list().and_then(|c| c.get(i)).and_then(|c| c.as_f64());
    let location = file.deref(position.attr(0)).map(|point| point.attr(0));
    let origin = [
        location.and_then(|c| coordinate(c, 0)).unwrap_or(0.0) * units.length_to_mm,
        location.and_then(|c| coordinate(c, 1)).unwrap_or(0.0) * units.length_to_mm,
    ];
    let direction = file.deref(position.attr(1)).map(|d| d.attr(0));
    let (dx, dy) = (direction.and_then(|c| coordinate(c, 0)).unwrap_or(1.0), direction.and_then(|c| coordinate(c, 1)).unwrap_or(0.0));
    let plane = CurvePlane::planar(origin, [dx, dy]);
    let place = |ring: geometry::Ring| ring.into_iter().map(|p| plane.point(p)).collect();
    Some((place(outline), holes.into_iter().map(place).collect()))
}

fn analytic_profile_rings(file: &StepFile, profile: &StepEntity) -> Vec<bool> {
    let circle = |value: &StepValue| {
        file.deref(value).is_some_and(|curve| {
            curve.name == "IFCCIRCLE" || (curve.name == "IFCTRIMMEDCURVE" && file.deref(curve.attr(0)).is_some_and(|basis| basis.name == "IFCCIRCLE"))
        })
    };
    match profile.name.as_str() {
        "IFCCIRCLEPROFILEDEF" => vec![true],
        "IFCCIRCLEHOLLOWPROFILEDEF" => vec![true, true],
        "IFCARBITRARYCLOSEDPROFILEDEF" => vec![circle(profile.attr(2))],
        "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
            std::iter::once(circle(profile.attr(2))).chain(profile.attr(3).as_list().unwrap_or(&[]).iter().map(circle)).collect()
        }
        _ => Vec::new(),
    }
}

/// The outline of a profile about its own origin.
fn profile_outline(
    file: &StepFile,
    units: &UnitScales,
    p: &StepEntity,
    profile_hint: &mut Option<ColdFormedProfile>,
    issues: &mut Vec<String>,
) -> Option<Vec<[f64; 2]>> {
    let k = units.length_to_mm;
    match p.name.as_str() {
        "IFCARBITRARYCLOSEDPROFILEDEF" | "IFCARBITRARYPROFILEDEFWITHVOIDS" => {
            let curve = file.deref(p.attr(2))?;
            let points = shapes::curve_points(file, &units.shapes(), curve);
            if points.is_none() {
                issues.push(format!("#{}: unsupported or invalid profile curve {}, or curve expansion limit exceeded", curve.id, curve.name));
            }
            points
        }
        "IFCRECTANGLEPROFILEDEF" | "IFCRECTANGLEHOLLOWPROFILEDEF" => {
            Some(geometry::rectangle_ring(p.attr(3).as_f64()? * k, p.attr(4).as_f64()? * k, 0.0))
        }
        "IFCCIRCLEPROFILEDEF" | "IFCCIRCLEHOLLOWPROFILEDEF" => {
            let r = p.attr(3).as_f64()? * k;
            Some(geometry::circle_ring(r, shapes::CIRCLE_SIDES))
        }
        "IFCISHAPEPROFILEDEF" => {
            // OverallWidth, OverallDepth, WebThickness, FlangeThickness;
            // fillets are left square.
            Some(geometry::i_profile(p.attr(3).as_f64()? * k, p.attr(4).as_f64()? * k, p.attr(5).as_f64()? * k, p.attr(6).as_f64()? * k))
        }
        "IFCCSHAPEPROFILEDEF" => {
            // Depth, Width, WallThickness, Girth (lip), all centred on (0,0).
            let depth = p.attr(3).as_f64()? * k;
            let width = p.attr(4).as_f64()? * k;
            let t = p.attr(5).as_f64()? * k;
            let girth = p.attr(6).as_f64().unwrap_or(0.0) * k;
            if ![depth, width, t, girth].iter().all(|x| x.is_finite()) {
                return None;
            }
            *profile_hint = Some(ColdFormedProfile {
                name: format!("C{}/{}", depth, t),
                kind: ProfileKind::C,
                web_depth_mm: depth,
                flange_width_mm: width,
                lip_mm: girth,
                thickness_mm: t,
            });
            Some(geometry::c_profile(depth, width, t, girth))
        }
        "IFCUSHAPEPROFILEDEF" => {
            let depth = p.attr(3).as_f64()? * k;
            let width = p.attr(4).as_f64()? * k;
            let t_web = p.attr(5).as_f64()? * k;
            let t_flange = p.attr(6).as_f64().unwrap_or(t_web / k) * k;
            if ![depth, width, t_web, t_flange].iter().all(|x| x.is_finite()) {
                return None;
            }
            *profile_hint = Some(ColdFormedProfile {
                name: format!("U{}/{}", depth, t_web),
                kind: ProfileKind::U,
                web_depth_mm: depth,
                flange_width_mm: width,
                lip_mm: 0.0,
                thickness_mm: t_web,
            });
            Some(geometry::u_profile(depth, width, t_web, t_flange))
        }
        other => {
            issues.push(format!("#{}: unsupported profile {other}", p.id));
            None
        }
    }
}

/// Deepest chain of placements followed: far more than a building has (site, building, storey,
/// element, part), and an end for a file whose placements go round in a circle.
const MAX_PLACEMENTS: usize = 64;

fn storey_elevation(file: &StepFile, units: &UnitScales, storey: &StepEntity, building: Option<&StepEntity>) -> Result<f64, String> {
    let z = if let Some(value) = storey.attr(9).as_f64() {
        value * units.length_to_mm
    } else if matches!(storey.attr(5), StepValue::Null) {
        0.0
    } else {
        let floor = resolve_placement(file, units, storey.attr(5))?;
        let base = building.map(|b| resolve_placement(file, units, b.attr(5))).transpose()?.unwrap_or_default();
        crate::faceted_exchange::geometry::relative(floor.origin, base.origin).iter().zip(base.z_axis).map(|(d, z)| d * z).sum()
    };
    z.is_finite().then_some(z).ok_or_else(|| "non-finite height".into())
}

/// Resolve a (possibly chained) IfcLocalPlacement into one world placement.
fn resolve_placement(file: &StepFile, units: &UnitScales, v: &StepValue) -> Result<Placement, String> {
    // From the element's own outwards, then composed from the outermost in.
    let mut chain = Vec::new();
    let mut next = match v {
        StepValue::Null => None,
        StepValue::Ref(_) => Some(file.deref(v).ok_or("object placement refers to a missing entity")?),
        _ => return Err("object placement is not a reference".into()),
    };
    let mut seen = std::collections::HashSet::new();
    while let Some(lp) = next {
        if lp.name != "IFCLOCALPLACEMENT" {
            return Err(format!("object placement {} is not supported", lp.name));
        }
        if !seen.insert(lp.id) {
            return Err("object placement contains a cycle".into());
        }
        if chain.len() >= MAX_PLACEMENTS {
            return Err(format!("object placement exceeds {MAX_PLACEMENTS} levels"));
        }
        let relative = file.deref(lp.attr(1)).ok_or("local placement has no relative placement")?;
        if relative.name != "IFCAXIS2PLACEMENT3D" {
            return Err(format!("local placement {} is not supported", relative.name));
        }
        chain.push(axis2placement3d(file, units, relative));
        next = match lp.attr(0) {
            StepValue::Null => None,
            StepValue::Ref(_) => Some(file.deref(lp.attr(0)).ok_or("parent placement refers to a missing entity")?),
            _ => return Err("parent placement is not a reference".into()),
        };
    }
    Ok(chain.iter().rev().fold(Placement::default(), |parent, local| Placement::compose(&parent, local)))
}

fn axis2placement3d(file: &StepFile, units: &UnitScales, p: &StepEntity) -> Placement {
    geometry::rigid_placement(placement_origin(file, units, p.attr(0)), file.deref(p.attr(1)).and_then(dir3), file.deref(p.attr(2)).and_then(dir3))
}

fn placement_origin(file: &StepFile, units: &UnitScales, location: &StepValue) -> [f64; 3] {
    let mut origin = [0.0; 3];
    if let Some(coords) = file.deref(location).and_then(|point| point.attr(0).as_list()) {
        for (c, v) in origin.iter_mut().zip(coords) {
            *c = v.as_f64().unwrap_or(0.0) * units.length_to_mm;
        }
    }
    origin
}

/// A mapped item's transformation as an affine map: the images of the
/// mapped shape's three axes (each with its scale; together they may mirror)
/// and of its origin.
fn transformation_operator(file: &StepFile, units: &UnitScales, t: &StepEntity) -> Option<geometry::AxisMap> {
    let sx = t.attr(3).as_f64().unwrap_or(1.0);
    let direction = |i| file.deref(t.attr(i)).and_then(dir3);
    let (z, sy, sz) = match t.name.as_str() {
        "IFCCARTESIANTRANSFORMATIONOPERATOR3D" => (direction(4), sx, sx),
        "IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM" => (direction(4), t.attr(5).as_f64().unwrap_or(sx), t.attr(6).as_f64().unwrap_or(sx)),
        "IFCCARTESIANTRANSFORMATIONOPERATOR2D" => (None, sx, sx),
        "IFCCARTESIANTRANSFORMATIONOPERATOR2DNONUNIFORM" => (None, t.attr(4).as_f64().unwrap_or(sx), sx),
        _ => return None,
    };
    Some((geometry::mapped_axes(direction(0), direction(1), z, [sx, sy, sz]), placement_origin(file, units, t.attr(2))))
}

fn dir3(d: &StepEntity) -> Option<[f64; 3]> {
    let c = d.attr(0).as_list()?;
    Some([c.first()?.as_f64()?, c.get(1)?.as_f64()?, c.get(2).and_then(|v| v.as_f64()).unwrap_or(0.0)])
}
