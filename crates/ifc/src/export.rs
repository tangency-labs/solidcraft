//! Building model → IFC STEP file.
//!
//! Writes the spatial structure (project/site/building/storeys), classified
//! elements with their geometry (extrusions, advanced B-reps, or meshes
//! written as the flat polygons their triangles tile), property sets, base
//! quantities, materials and georeferencing, for IFC2X3, IFC4 and IFC4X3.
//! Geometry lengths are millimetres; areas, volumes and masses are written in
//! m², m³ and kg to match the unit assignment.

mod faces;

use crate::faceted_exchange::geometry::relative;
use solidcraft_kernel::services::faceted_exchange::{Closure, components};

use crate::{Element, ElementClass, Georeference, GlobalId, IfcModel, Look, PValue};

use crate::geometry::{Extrusion, Mesh};
use crate::schema::IfcVersion;
use crate::step::{StepEntity, StepValue, StepWriter, e, i, list, r, rf, s, typed};

/// A STEP B-rep's entities, limited to the geometry reachable from its solid or shell roots.
#[derive(Debug, Clone)]
pub struct NativeBrep {
    entities: std::collections::BTreeMap<u64, StepEntity>,
    roots: Vec<u64>,
}

/// The STEP entities an IFC4 advanced B-rep can carry, with their attribute counts (the STEP
/// name included). An advanced face lies on an elementary, swept or B-spline surface and its
/// edges on lines, conics, polylines or B-splines (`IfcAdvancedFace` rules); IFC has no cone.
pub(crate) const ADVANCED_BREP_ENTITIES: &[(&str, usize)] = &[
    ("CARTESIAN_POINT", 2),
    ("DIRECTION", 2),
    ("VECTOR", 3),
    ("AXIS2_PLACEMENT_3D", 4),
    ("LINE", 3),
    ("CIRCLE", 3),
    ("ELLIPSE", 4),
    ("POLYLINE", 2),
    ("B_SPLINE_CURVE_WITH_KNOTS", 9),
    ("RATIONAL_B_SPLINE_CURVE_WITH_KNOTS", 10),
    ("PLANE", 2),
    ("CYLINDRICAL_SURFACE", 3),
    ("SPHERICAL_SURFACE", 3),
    ("TOROIDAL_SURFACE", 4),
    ("B_SPLINE_SURFACE_WITH_KNOTS", 13),
    ("RATIONAL_B_SPLINE_SURFACE_WITH_KNOTS", 14),
    ("VERTEX_POINT", 2),
    ("EDGE_CURVE", 5),
    ("ORIENTED_EDGE", 5),
    ("EDGE_LOOP", 2),
    ("VERTEX_LOOP", 2),
    ("FACE_BOUND", 3),
    ("FACE_OUTER_BOUND", 3),
    ("ADVANCED_FACE", 4),
    ("CLOSED_SHELL", 2),
    ("OPEN_SHELL", 2),
    ("MANIFOLD_SOLID_BREP", 2),
    ("BREP_WITH_VOIDS", 3),
    ("SHELL_BASED_SURFACE_MODEL", 2),
];

/// Deepest native-geometry attribute, reference chain or redirect accepted for export.
pub const MAX_GEOMETRY_DEPTH: usize = 128;

impl NativeBrep {
    /// Keep a STEP geometry graph for writing as IFC advanced B-rep entities: what its solid or
    /// shell roots reach, each edge on its 3D curve alone (an IFC advanced face takes no
    /// pcurves) and each void as its closed shell. Geometry IFC has no advanced B-rep entity
    /// for (a cone, a surface of revolution, a face used reversed) is refused, for the caller
    /// to write as a mesh.
    pub fn from_entities(entities: Vec<StepEntity>) -> Result<Self, String> {
        let mut by_id = std::collections::BTreeMap::new();
        for entity in entities {
            let id = entity.id;
            if by_id.insert(id, entity).is_some() {
                return Err(format!("STEP geometry has duplicate entity #{id}"));
            }
        }

        let roots: Vec<u64> = by_id
            .values()
            .filter(|entity| matches!(entity.name.as_str(), "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS" | "SHELL_BASED_SURFACE_MODEL"))
            .map(|entity| entity.id)
            .collect();
        if roots.is_empty() {
            return Err("STEP geometry has no solid or shell root".into());
        }

        // A surface curve stands for its 3D curve, a void's oriented shell for its shell.
        let mut through = std::collections::HashMap::new();
        for entity in by_id.values() {
            let target = match entity.name.as_str() {
                "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "BOUNDED_SURFACE_CURVE" => entity.attrs.get(1),
                "ORIENTED_CLOSED_SHELL" if matches!(entity.attrs.get(3), Some(StepValue::Enum(sense)) if sense == "T") => entity.attrs.get(2),
                _ => continue,
            };
            let Some(StepValue::Ref(target)) = target else {
                return Err(format!("STEP {} #{} names no curve or shell", entity.name, entity.id));
            };
            through.insert(entity.id, *target);
        }
        let resolve = |mut id: u64| -> Result<u64, String> {
            for _ in 0..=through.len().min(MAX_GEOMETRY_DEPTH) {
                match through.get(&id) {
                    Some(next) => id = *next,
                    None => return Ok(id),
                }
            }
            Err(format!("STEP geometry has a reference cycle or exceeds {MAX_GEOMETRY_DEPTH} redirects at #{id}"))
        };
        fn redirect(value: &mut StepValue, resolve: &dyn Fn(u64) -> Result<u64, String>, depth: usize) -> Result<(), String> {
            if depth > MAX_GEOMETRY_DEPTH {
                return Err(format!("STEP geometry exceeds {MAX_GEOMETRY_DEPTH} nested attribute levels"));
            }
            match value {
                StepValue::Ref(id) => *id = resolve(*id)?,
                StepValue::List(values) => values.iter_mut().try_for_each(|value| redirect(value, resolve, depth + 1))?,
                StepValue::Typed(_, value) => redirect(value, resolve, depth + 1)?,
                _ => {}
            }
            Ok(())
        }
        if !through.is_empty() {
            for entity in by_id.values_mut() {
                entity.attrs.iter_mut().try_for_each(|value| redirect(value, &resolve, 0))?;
            }
        }

        fn references(value: &StepValue, out: &mut Vec<u64>, depth: usize) -> Result<(), String> {
            if depth > MAX_GEOMETRY_DEPTH {
                return Err(format!("STEP geometry exceeds {MAX_GEOMETRY_DEPTH} nested attribute levels"));
            }
            match value {
                StepValue::Ref(id) => out.push(*id),
                StepValue::List(values) => values.iter().try_for_each(|value| references(value, out, depth + 1))?,
                StepValue::Typed(_, value) => references(value, out, depth + 1)?,
                _ => {}
            }
            Ok(())
        }

        fn visit(
            id: u64,
            entities: &std::collections::BTreeMap<u64, StepEntity>,
            reachable: &mut std::collections::BTreeSet<u64>,
            visiting: &mut std::collections::HashSet<u64>,
            depth: usize,
        ) -> Result<(), String> {
            if reachable.contains(&id) {
                return Ok(());
            }
            if depth > MAX_GEOMETRY_DEPTH {
                return Err(format!("STEP geometry exceeds {MAX_GEOMETRY_DEPTH} reference levels at #{id}"));
            }
            if !visiting.insert(id) {
                return Err(format!("STEP geometry has a reference cycle at #{id}"));
            }
            let entity = entities.get(&id).ok_or_else(|| format!("STEP geometry refers to missing entity #{id}"))?;
            let mut refs = Vec::new();
            entity.attrs.iter().try_for_each(|value| references(value, &mut refs, 0))?;
            for reference in refs {
                visit(reference, entities, reachable, visiting, depth + 1)?;
            }
            visiting.remove(&id);
            reachable.insert(id);
            Ok(())
        }

        let mut reachable = std::collections::BTreeSet::new();
        let mut visiting = std::collections::HashSet::new();
        for root in &roots {
            visit(*root, &by_id, &mut reachable, &mut visiting, 0)?;
        }
        by_id.retain(|id, _| reachable.contains(id));
        for entity in by_id.values() {
            match ADVANCED_BREP_ENTITIES.iter().find(|(name, _)| *name == entity.name) {
                Some((_, count)) if *count == entity.attrs.len() => {}
                Some((_, count)) => {
                    return Err(format!("STEP {} #{} has {} attributes, not {count}", entity.name, entity.id, entity.attrs.len()));
                }
                None => return Err(format!("STEP {} #{} has no IFC advanced B-rep counterpart", entity.name, entity.id)),
            }
        }
        Ok(Self { entities: by_id, roots })
    }
}

/// A native B-rep and the element-body look to use for its representation items.
#[derive(Debug, Clone)]
pub struct ExportBrep {
    pub body_index: usize,
    pub brep: NativeBrep,
}

/// Geometry handed over for one element, keyed by the element's source body.
#[derive(Debug, Clone, Default)]
pub struct ExportElement {
    pub source: String,
    /// One mesh per body of the element.
    pub meshes: Vec<Mesh>,
    /// The source body index for each mesh; omitted indices retain the legacy one-mesh-per-look mapping.
    pub mesh_body_indices: Vec<usize>,
    /// Native geometry, written as IFC advanced B-rep in IFC4 and IFC4X3.
    pub breps: Vec<ExportBrep>,
    pub extrusion: Option<Extrusion>,
}

fn xyz(value: &StepValue) -> Option<[f64; 3]> {
    let [x, y, z] = value.as_list()? else { return None };
    Some([x.as_f64()?, y.as_f64()?, z.as_f64()?])
}

impl ExportElement {
    // One origin for all the items of a product, taken from its geometry, not the
    // (possibly far away) origin of an underlying infinite plane or cylinder.
    fn origin(&self) -> [f64; 3] {
        if let Some(ex) = &self.extrusion {
            return ex.placement.origin;
        }
        self.meshes
            .iter()
            .find_map(|m| m.positions().first().copied())
            .or_else(|| {
                self.breps.iter().find_map(|b| {
                    let entities = &b.brep.entities;
                    entities.values().filter(|e| e.name == "VERTEX_POINT").find_map(|e| xyz(entities.get(&e.attr(1).as_ref_id()?)?.attr(1)))
                })
            })
            .unwrap_or([0.0; 3])
    }
}

pub struct ExportInput<'a> {
    pub model: &'a IfcModel,
    pub geometry: Vec<ExportElement>,
    pub version: IfcVersion,
    pub file_name: String,
}

/// Render the model as one IFC file.
pub fn export_ifc(input: &ExportInput) -> Result<String, String> {
    let v = input.version;
    let m = input.model;
    let mut w = StepWriter::new(v, &input.file_name);
    w.set_author(m.project.author.as_deref().unwrap_or(""), m.project.organization.as_deref().unwrap_or(""));

    // Owner history.
    let person = w.add(
        "IFCPERSON",
        &[
            StepValue::Null,
            s(m.project.author.as_deref().unwrap_or("")),
            StepValue::Null,
            StepValue::Null,
            StepValue::Null,
            StepValue::Null,
            StepValue::Null,
            StepValue::Null,
        ],
    );
    let org = w.add(
        "IFCORGANIZATION",
        &[StepValue::Null, s(m.project.organization.as_deref().unwrap_or("")), StepValue::Null, StepValue::Null, StepValue::Null],
    );
    let pao = w.add("IFCPERSONANDORGANIZATION", &[rf(person), rf(org), StepValue::Null]);
    let app = w.add("IFCAPPLICATION", &[rf(org), s(env!("CARGO_PKG_VERSION")), s("SolidCraft"), s("SolidCraft")]);
    // IFC4 only allows a change action together with a modification date;
    // IFC2X3 requires one.
    let change_action = if v == IfcVersion::Ifc2x3 { e("ADDED") } else { StepValue::Null };
    let oh = w.add("IFCOWNERHISTORY", &[rf(pao), rf(app), StepValue::Null, change_action, StepValue::Null, StepValue::Null, StepValue::Null, i(0)]);

    // Units: mm lengths, m² areas, m³ volumes, kg mass, radians.
    let u_len = w.add("IFCSIUNIT", &[StepValue::Derived, e("LENGTHUNIT"), e("MILLI"), e("METRE")]);
    let u_area = w.add("IFCSIUNIT", &[StepValue::Derived, e("AREAUNIT"), StepValue::Null, e("SQUARE_METRE")]);
    let u_vol = w.add("IFCSIUNIT", &[StepValue::Derived, e("VOLUMEUNIT"), StepValue::Null, e("CUBIC_METRE")]);
    let u_mass = w.add("IFCSIUNIT", &[StepValue::Derived, e("MASSUNIT"), e("KILO"), e("GRAM")]);
    let u_angle = w.add("IFCSIUNIT", &[StepValue::Derived, e("PLANEANGLEUNIT"), StepValue::Null, e("RADIAN")]);
    let units = w.add("IFCUNITASSIGNMENT", &[list(vec![rf(u_len), rf(u_area), rf(u_vol), rf(u_mass), rf(u_angle)])]);

    // Geometric context.
    let origin = w.add("IFCCARTESIANPOINT", &[list(vec![r(0.0), r(0.0), r(0.0)])]);
    let wcs = w.add("IFCAXIS2PLACEMENT3D", &[rf(origin), StepValue::Null, StepValue::Null]);
    let true_north = m.georef.as_ref().map(|g| {
        let (abscissa, ordinate) = g.x_axis();
        // Grid north seen from the model: the map's (0, 1) expressed in the
        // local axes X = (abscissa, ordinate), Y = (-ordinate, abscissa).
        w.add("IFCDIRECTION", &[list(vec![r(ordinate), r(abscissa)])])
    });
    let context = w.add(
        "IFCGEOMETRICREPRESENTATIONCONTEXT",
        &[StepValue::Null, s("Model"), i(3), r(faces::PRECISION), rf(wcs), true_north.map(rf).unwrap_or(StepValue::Null)],
    );
    let body_context = w.add(
        "IFCGEOMETRICREPRESENTATIONSUBCONTEXT",
        &[
            s("Body"),
            s("Model"),
            StepValue::Derived,
            StepValue::Derived,
            StepValue::Derived,
            StepValue::Derived,
            rf(context),
            StepValue::Null,
            e("MODEL_VIEW"),
            StepValue::Null,
        ],
    );

    // Project. The structure keeps the identities the model has for it, so
    // that a model exported again is the same project to whoever reads it.
    let mut ids = GuidSeq::new(m);
    let kept = |id: &Option<GlobalId>, ids: &mut GuidSeq| match id {
        Some(id) => s(id.as_str()),
        None => s(ids.next()),
    };
    let project = w.add(
        "IFCPROJECT",
        &[
            kept(&m.project.global_id, &mut ids),
            rf(oh),
            s(&m.project.name),
            opt_s(m.project.description.as_deref()),
            StepValue::Null,
            StepValue::Null,
            StepValue::Null,
            list(vec![rf(context)]),
            rf(units),
        ],
    );

    // Georeferencing on the context (IFC4+) and site attributes. Map
    // coordinates are metres; Scale carries the model's millimetres into them.
    if let Some(g) = &m.georef
        && v != IfcVersion::Ifc2x3
    {
        let u_map = w.add("IFCSIUNIT", &[StepValue::Derived, e("LENGTHUNIT"), StepValue::Null, e("METRE")]);
        let crs = w.add(
            "IFCPROJECTEDCRS",
            &[s(&format!("EPSG:{}", g.epsg)), StepValue::Null, StepValue::Null, StepValue::Null, StepValue::Null, StepValue::Null, rf(u_map)],
        );
        let (abscissa, ordinate) = g.x_axis();
        // Eight attributes in IFC4 and in IFC4X3 alike: scales per axis
        // belong to IfcMapConversionScaled.
        let attrs = vec![
            rf(context),
            rf(crs),
            r(g.eastings_m),
            r(g.northings_m),
            r(g.orthogonal_height_m),
            r(abscissa),
            r(ordinate),
            r(g.scale * MODEL_UNIT_M),
        ];
        w.add("IFCMAPCONVERSION", &attrs);
    }

    // Spatial structure.
    let site_placement = local_placement(&mut w, None, [0.0; 3]);
    let (lat, lon) = match &m.georef {
        Some(g) => (g.site_latitude_deg.map(dms_value), g.site_longitude_deg.map(dms_value)),
        None => (None, None),
    };
    let site = w.add(
        "IFCSITE",
        &[
            kept(&m.site.global_id, &mut ids),
            rf(oh),
            s(&m.site.name),
            StepValue::Null,
            StepValue::Null,
            rf(site_placement),
            StepValue::Null,
            StepValue::Null,
            e("ELEMENT"),
            lat.unwrap_or(StepValue::Null),
            lon.unwrap_or(StepValue::Null),
            m.georef.as_ref().and_then(|g| g.site_elevation_m).map(|metres| r(metres / MODEL_UNIT_M)).unwrap_or(StepValue::Null),
            StepValue::Null,
            StepValue::Null,
        ],
    );
    // Buildings: those of the model, or one where it names none.
    let default_building = [crate::Building::default()];
    let model_buildings = if m.buildings.is_empty() { &default_building[..] } else { &m.buildings[..] };
    let mut buildings: Vec<(u64, u64)> = Vec::new();
    for building in model_buildings {
        let placement = local_placement(&mut w, Some(site_placement), [0.0; 3]);
        let id = w.add(
            "IFCBUILDING",
            &[
                kept(&building.global_id, &mut ids),
                rf(oh),
                s(&building.name),
                StepValue::Null,
                StepValue::Null,
                rf(placement),
                StepValue::Null,
                StepValue::Null,
                e("ELEMENT"),
                StepValue::Null,
                StepValue::Null,
                StepValue::Null,
            ],
        );
        buildings.push((id, placement));
    }
    rel_aggregates(&mut w, &mut ids, oh, project, &[site]);
    rel_aggregates(&mut w, &mut ids, oh, site, &buildings.iter().map(|(id, _)| *id).collect::<Vec<_>>());

    // Storeys: those of the model. An element on none of them stands in
    // the first building itself.
    let storeys: Vec<(String, f64, usize, Option<GlobalId>)> =
        m.storeys.iter().map(|st| (st.name.clone(), st.elevation_mm, st.building.min(buildings.len() - 1), st.global_id.clone())).collect();
    let mut storey_ids: Vec<(String, u64)> = Vec::new();
    for (index, (building, building_placement)) in buildings.iter().enumerate() {
        let mut of_building = Vec::new();
        for (name, elevation_mm, _, global_id) in storeys.iter().filter(|(_, _, at, _)| *at == index) {
            let (z, elevation) = if v == IfcVersion::Ifc4x3 { (*elevation_mm, StepValue::Null) } else { (0.0, r(*elevation_mm)) };
            let placement = local_placement(&mut w, Some(*building_placement), [0.0, 0.0, z]);
            let id = w.add(
                "IFCBUILDINGSTOREY",
                &[
                    kept(global_id, &mut ids),
                    rf(oh),
                    s(name),
                    StepValue::Null,
                    StepValue::Null,
                    rf(placement),
                    StepValue::Null,
                    StepValue::Null,
                    e("ELEMENT"),
                    elevation,
                ],
            );
            storey_ids.push((name.clone(), id));
            of_building.push(id);
        }
        if !of_building.is_empty() {
            rel_aggregates(&mut w, &mut ids, oh, *building, &of_building);
        }
    }

    // Elements, with their openings; parts hang on their whole instead of
    // on a storey.
    let mut by_storey: Vec<(u64, Vec<u64>)> = storey_ids.iter().map(|(_, id)| (*id, Vec::new())).collect();
    by_storey.extend(buildings.iter().map(|(id, _)| (*id, Vec::new())));
    by_storey.push((site, Vec::new()));
    let mut by_material: Vec<(String, Vec<u64>)> = Vec::new();
    let mut by_layer_set: Vec<(String, Vec<u64>)> = Vec::new();
    let mut written: Vec<(&GlobalId, u64)> = Vec::new();
    let mut holes: Vec<(u64, &GlobalId)> = Vec::new();
    let mut styler = Styler::default();
    let mut geometry_of: std::collections::HashMap<&str, &ExportElement> = std::collections::HashMap::with_capacity(input.geometry.len());
    for g in &input.geometry {
        geometry_of.entry(g.source.as_str()).or_insert(g);
    }
    let parents: std::collections::HashSet<_> = m.elements.iter().filter_map(|e| e.parent.as_ref()).collect();
    for el in &m.elements {
        let geo = geometry_of.get(el.source.as_str()).copied();
        if geo.is_some()
            && parents.contains(&el.global_id)
            && let Some(selection) = el.classification.as_ref().filter(|s| s.assigned)
            && crate::catalog::export_class(v, &selection.entity).is_some_and(|c| !c.allows_parts_with_body(v))
        {
            return Err(format!("{}: {} cannot have both its own shape and decomposed parts in {}", el.name, selection.entity, v.schema_name()));
        }
        // Each body in its own look, or in its material's.
        let follows = m.material_look(el);
        let look = |body: usize| el.look_of_body(body).or(follows);
        let origin = geo.map_or([0.0; 3], ExportElement::origin);
        let placement = local_placement(&mut w, Some(site_placement), origin);
        let id = write_element(&mut w, v, oh, body_context, placement, el, geo, origin, &look, &mut styler)
            .map_err(|why| format!("cannot export {} ({}): {why}", el.name, el.global_id.as_str()))?;
        written.push((&el.global_id, id));

        for opening in &el.openings {
            let placement = local_placement(&mut w, Some(placement), [0.0; 3]);
            let mut attrs = vec![
                s(opening.global_id.as_str()),
                rf(oh),
                s(&opening.name),
                StepValue::Null,
                StepValue::Null,
                rf(placement),
                StepValue::Null,
                StepValue::Null,
            ];
            if v != IfcVersion::Ifc2x3 {
                attrs.push(e("OPENING"));
            }
            let hole = w.add("IFCOPENINGELEMENT", &attrs);
            w.add("IFCRELVOIDSELEMENT", &[s(ids.next()), rf(oh), StepValue::Null, StepValue::Null, rf(id), rf(hole)]);
            if let Some(filling) = &opening.filled_by {
                holes.push((hole, filling));
            }
        }

        if el.parent.as_ref().and_then(|whole| m.element_by_id(whole)).is_none() {
            // A storey written above; or what holds it instead, the first building when
            // nothing is said to.
            let held_by = match el.holder {
                Some(crate::model::Holder::Site) => site,
                Some(crate::model::Holder::Building(at)) => buildings.get(at).map_or(buildings[0].0, |(id, _)| *id),
                None => buildings[0].0,
            };
            let storey_id = el.storey.as_ref().and_then(|name| storey_ids.iter().find(|(n, _)| n == name)).map_or(held_by, |(_, sid)| *sid);
            if let Some((_, held)) = by_storey.iter_mut().find(|(sid, _)| *sid == storey_id) {
                held.push(id);
            }
        }

        let grouped = |groups: &mut Vec<(String, Vec<u64>)>, name: &String| match groups.iter_mut().find(|(n, _)| n == name) {
            Some((_, l)) => l.push(id),
            None => groups.push((name.clone(), vec![id])),
        };
        match (&el.layer_set, &el.material) {
            (Some(layers), _) if m.layer_set_named(layers).is_some() => grouped(&mut by_layer_set, layers),
            (_, Some(mat)) => grouped(&mut by_material, mat),
            _ => {}
        }

        write_psets(&mut w, &mut ids, v, oh, el, id);
        write_quantities(&mut w, &mut ids, v, oh, el, id);
    }

    let step_id = |global_id: &GlobalId| written.iter().find(|(id, _)| *id == global_id).map(|(_, step)| *step);
    // Parts of elements.
    let mut wholes: Vec<(u64, Vec<u64>)> = Vec::new();
    for el in &m.elements {
        let (Some(whole), Some(part)) = (el.parent.as_ref().and_then(step_id), step_id(&el.global_id)) else { continue };
        match wholes.iter_mut().find(|(id, _)| *id == whole) {
            Some((_, parts)) => parts.push(part),
            None => wholes.push((whole, vec![part])),
        }
    }
    for (whole, parts) in wholes {
        rel_aggregates(&mut w, &mut ids, oh, whole, &parts);
    }
    // What stands in the openings.
    for (hole, filling) in holes {
        if let Some(filling) = step_id(filling) {
            w.add("IFCRELFILLSELEMENT", &[s(ids.next()), rf(oh), StepValue::Null, StepValue::Null, rf(hole), rf(filling)]);
        }
    }

    for (storey_id, elems) in by_storey {
        if elems.is_empty() {
            continue;
        }
        w.add(
            "IFCRELCONTAINEDINSPATIALSTRUCTURE",
            &[s(ids.next()), rf(oh), StepValue::Null, StepValue::Null, list(elems.into_iter().map(rf).collect()), rf(storey_id)],
        );
    }

    // Materials, each written once (with its look, where it has one), and
    // the layered build-ups made of them.
    let mut material_ids: Vec<(String, u64)> = Vec::new();
    let mut material = |w: &mut StepWriter, styler: &mut Styler, name: &str| -> u64 {
        if let Some((_, id)) = material_ids.iter().find(|(n, _)| n == name) {
            return *id;
        }
        let id = if v == IfcVersion::Ifc2x3 {
            w.add("IFCMATERIAL", &[s(name)])
        } else {
            let category = m.material_named(name).and_then(|md| md.category.as_deref());
            w.add("IFCMATERIAL", &[s(name), StepValue::Null, opt_s(category)])
        };
        if let Some(look) = m.material_named(name).and_then(|md| md.look.as_ref()) {
            let styled = styler.styled(w, v, None, look);
            let shown = w.add("IFCSTYLEDREPRESENTATION", &[rf(context), s("Style"), s("Material"), list(vec![rf(styled)])]);
            w.add("IFCMATERIALDEFINITIONREPRESENTATION", &[StepValue::Null, StepValue::Null, list(vec![rf(shown)]), rf(id)]);
        }
        material_ids.push((name.to_string(), id));
        id
    };
    let associate = |w: &mut StepWriter, ids: &mut GuidSeq, elems: Vec<u64>, to: u64| {
        w.add(
            "IFCRELASSOCIATESMATERIAL",
            &[s(ids.next()), rf(oh), StepValue::Null, StepValue::Null, list(elems.into_iter().map(rf).collect()), rf(to)],
        );
    };
    for (name, elems) in by_material {
        let mat = material(&mut w, &mut styler, &name);
        associate(&mut w, &mut ids, elems, mat);
    }
    for (name, elems) in by_layer_set {
        let Some(set) = m.layer_set_named(&name) else { continue };
        let mut layers = Vec::new();
        for layer in &set.layers {
            // IFC2X3 knows no layer without thickness (a membrane): there
            // such a layer is left out.
            if v == IfcVersion::Ifc2x3 && layer.thickness_mm <= 0.0 {
                continue;
            }
            let mat = material(&mut w, &mut styler, &layer.material);
            let mut attrs = vec![rf(mat), r(layer.thickness_mm), StepValue::Null];
            if v != IfcVersion::Ifc2x3 {
                // Name, Description, Category, Priority.
                attrs.extend([StepValue::Null, StepValue::Null, StepValue::Null, StepValue::Null]);
            }
            layers.push(rf(w.add("IFCMATERIALLAYER", &attrs)));
        }
        // A set needs a layer; one left with none names its first material.
        if layers.is_empty() {
            if let Some(first) = set.layers.first() {
                let mat = material(&mut w, &mut styler, &first.material);
                associate(&mut w, &mut ids, elems, mat);
            }
            continue;
        }
        let mut attrs = vec![list(layers), s(&set.name)];
        if v != IfcVersion::Ifc2x3 {
            attrs.push(StepValue::Null);
        }
        let layer_set = w.add("IFCMATERIALLAYERSET", &attrs);
        associate(&mut w, &mut ids, elems, layer_set);
    }

    // IFC2X3 has no IfcMapConversion: the same values travel as the
    // ePSet_MapConversion and ePSet_ProjectedCRS property sets. Readers
    // disagree on whether they belong to the project or the site, so both
    // carry them.
    if v == IfcVersion::Ifc2x3
        && let Some(g) = &m.georef
    {
        let (abscissa, ordinate) = g.x_axis();
        let conversion = vec![
            single_value(&mut w, "Eastings", typed("IFCLENGTHMEASURE", r(g.eastings_m))),
            single_value(&mut w, "Northings", typed("IFCLENGTHMEASURE", r(g.northings_m))),
            single_value(&mut w, "OrthogonalHeight", typed("IFCLENGTHMEASURE", r(g.orthogonal_height_m))),
            single_value(&mut w, "XAxisAbscissa", typed("IFCREAL", r(abscissa))),
            single_value(&mut w, "XAxisOrdinate", typed("IFCREAL", r(ordinate))),
            single_value(&mut w, "Scale", typed("IFCREAL", r(g.scale * MODEL_UNIT_M))),
        ];
        let crs = vec![
            single_value(&mut w, "Name", typed("IFCLABEL", s(&format!("EPSG:{}", g.epsg)))),
            single_value(&mut w, "MapUnit", typed("IFCLABEL", s("METRE"))),
        ];
        for (name, props) in [("ePSet_MapConversion", conversion), ("ePSet_ProjectedCRS", crs)] {
            let pset = w.add("IFCPROPERTYSET", &[s(ids.next()), rf(oh), s(name), StepValue::Null, list(props.into_iter().map(rf).collect())]);
            w.add(
                "IFCRELDEFINESBYPROPERTIES",
                &[s(ids.next()), rf(oh), StepValue::Null, StepValue::Null, list(vec![rf(project), rf(site)]), rf(pset)],
            );
        }
    }

    Ok(w.finish())
}

/// The model's length unit (millimetre) in metres, the map unit.
const MODEL_UNIT_M: f64 = 0.001;

/// Sequential GUIDs for relationship/spatial entities, seeded off the project's GlobalId, so
/// repeated exports of the same design stay stable and two designs differ. A project without
/// one seeds off its name: a producer gives it one to keep designs of equal names apart.
struct GuidSeq {
    ids: crate::ids::IdGen,
    last: String,
    used: std::collections::HashSet<String>,
}

impl GuidSeq {
    fn new(m: &IfcModel) -> Self {
        let mut seed = 0xC0FFEEu64;
        let identity = m.project.global_id.as_ref().map_or(m.project.name.as_str(), GlobalId::as_str);
        for b in identity.bytes() {
            seed = seed.wrapping_mul(31).wrapping_add(b as u64);
        }
        let used = m
            .project
            .global_id
            .iter()
            .chain(&m.site.global_id)
            .chain(m.buildings.iter().filter_map(|b| b.global_id.as_ref()))
            .chain(m.storeys.iter().filter_map(|s| s.global_id.as_ref()))
            .chain(m.elements.iter().map(|e| &e.global_id))
            .chain(m.elements.iter().flat_map(|e| e.openings.iter().map(|o| &o.global_id)))
            .map(|id| id.as_str().to_string())
            .collect();
        GuidSeq { ids: crate::ids::IdGen::new(seed), last: String::new(), used }
    }

    fn next(&mut self) -> &str {
        loop {
            self.last = self.ids.next_id().as_str().to_string();
            if self.used.insert(self.last.clone()) {
                break;
            }
        }
        &self.last
    }
}

fn opt_s(v: Option<&str>) -> StepValue {
    match v {
        Some(x) => s(x),
        None => StepValue::Null,
    }
}

fn dms_value(deg: f64) -> StepValue {
    let d = Georeference::to_dms(deg);
    list(d.iter().map(|&x| i(x)).collect())
}

fn local_placement(w: &mut StepWriter, relative_to: Option<u64>, location: [f64; 3]) -> u64 {
    let origin = w.add("IFCCARTESIANPOINT", &[list(location.into_iter().map(r).collect())]);
    let axis = w.add("IFCAXIS2PLACEMENT3D", &[rf(origin), StepValue::Null, StepValue::Null]);
    w.add("IFCLOCALPLACEMENT", &[relative_to.map(rf).unwrap_or(StepValue::Null), rf(axis)])
}

fn rel_aggregates(w: &mut StepWriter, ids: &mut GuidSeq, oh: u64, parent: u64, children: &[u64]) {
    w.add(
        "IFCRELAGGREGATES",
        &[s(ids.next()), rf(oh), StepValue::Null, StepValue::Null, rf(parent), list(children.iter().map(|&c| rf(c)).collect())],
    );
}

fn single_value(w: &mut StepWriter, name: &str, value: StepValue) -> u64 {
    w.add("IFCPROPERTYSINGLEVALUE", &[s(name), StepValue::Null, value, StepValue::Null])
}

/// The entity a class is written as. IFC2X3 needs a diameter and a section
/// area for a reinforcing bar, which this model does not carry, so there a
/// bar goes out as a proxy.
fn entity_name(class: ElementClass, v: IfcVersion) -> &'static str {
    match class {
        ElementClass::Wall => "IFCWALL",
        ElementClass::Column => "IFCCOLUMN",
        ElementClass::Beam => "IFCBEAM",
        ElementClass::Member => "IFCMEMBER",
        ElementClass::Plate => "IFCPLATE",
        ElementClass::Slab => "IFCSLAB",
        ElementClass::Roof => "IFCROOF",
        ElementClass::Footing => "IFCFOOTING",
        ElementClass::Covering => "IFCCOVERING",
        ElementClass::Fastener => "IFCFASTENER",
        ElementClass::Railing => "IFCRAILING",
        ElementClass::Stair => "IFCSTAIR",
        ElementClass::Window => "IFCWINDOW",
        ElementClass::Door => "IFCDOOR",
        ElementClass::CurtainWall => "IFCCURTAINWALL",
        ElementClass::Furniture => "IFCFURNISHINGELEMENT",
        ElementClass::Reinforcement if v == IfcVersion::Ifc2x3 => "IFCBUILDINGELEMENTPROXY",
        ElementClass::Reinforcement => "IFCREINFORCINGBAR",
        ElementClass::Distribution => "IFCDISTRIBUTIONELEMENT",
        ElementClass::Assembly => "IFCELEMENTASSEMBLY",
        ElementClass::Part => "IFCBUILDINGELEMENTPART",
        ElementClass::Proxy => "IFCBUILDINGELEMENTPROXY",
    }
}

/// The attributes an entity has after the eight every element shares. They
/// differ by entity and by schema version; `typed` says the element has an
/// object type, which is what a user-defined predefined type points at.
fn tail(class: ElementClass, v: IfcVersion, typed: bool, predefined: Option<&str>) -> Vec<StepValue> {
    use ElementClass::*;
    let kind = e(predefined.unwrap_or(if typed { "USERDEFINED" } else { "NOTDEFINED" }));
    let none = StepValue::Null;
    if v == IfcVersion::Ifc2x3 {
        return match class {
            Wall | Column | Beam | Member | Plate | CurtainWall | Fastener | Part | Furniture | Distribution => vec![],
            Slab | Stair | Railing | Covering | Footing => vec![kind],
            // IFC2X3 roof shapes have no user-defined value.
            Roof => vec![e(predefined.unwrap_or(if typed { "FREEFORM" } else { "NOTDEFINED" }))],
            // CompositionType; a bar goes out as a proxy here.
            Proxy | Reinforcement => vec![none],
            // OverallHeight, OverallWidth.
            Window | Door => vec![none.clone(), none],
            // AssemblyPlace, PredefinedType.
            Assembly => vec![none, kind],
        };
    }
    match class {
        Furniture | Distribution => vec![],
        // OverallHeight, OverallWidth, PredefinedType, partitioning or
        // operation type and its user-defined name.
        Window | Door => vec![none.clone(), none.clone(), kind, none.clone(), none],
        // SteelGrade, NominalDiameter, CrossSectionArea, BarLength,
        // PredefinedType, BarSurface.
        Reinforcement => vec![none.clone(), none.clone(), none.clone(), none.clone(), kind, none],
        Assembly => vec![none, kind],
        _ => vec![kind],
    }
}

fn is_predefined(class: ElementClass, v: IfcVersion, name: &str) -> bool {
    use ElementClass::*;
    if v == IfcVersion::Ifc2x3 {
        match class {
            Slab | Roof | Footing | Covering | Railing | Stair | Assembly => {}
            _ => return false,
        }
        if matches!((class, name), (Footing, "CAISSON_FOUNDATION") | (Covering, "MOLDING" | "SKIRTINGBOARD")) {
            return false;
        }
    }
    let common = match class {
        Wall => "MOVABLE PARAPET PARTITIONING PLUMBINGWALL SHEAR SOLIDWALL STANDARD POLYGONAL ELEMENTEDWALL",
        Column => "COLUMN PILASTER",
        Beam => "BEAM JOIST HOLLOWCORE LINTEL SPANDREL T_BEAM",
        Member => "BRACE CHORD COLLAR MEMBER MULLION PLATE POST PURLIN RAFTER STRINGER STRUT STUD",
        Plate => "CURTAIN_PANEL SHEET",
        Slab => "FLOOR ROOF LANDING BASESLAB",
        Roof => {
            "FLAT_ROOF SHED_ROOF GABLE_ROOF HIP_ROOF HIPPED_GABLE_ROOF GAMBREL_ROOF MANSARD_ROOF BARREL_ROOF RAINBOW_ROOF BUTTERFLY_ROOF PAVILION_ROOF DOME_ROOF FREEFORM"
        }
        Footing => "CAISSON_FOUNDATION FOOTING_BEAM PAD_FOOTING PILE_CAP STRIP_FOOTING",
        Covering => "CEILING FLOORING CLADDING ROOFING MOLDING SKIRTINGBOARD INSULATION MEMBRANE SLEEVING WRAPPING",
        Fastener => "GLUE MORTAR WELD",
        Railing => "HANDRAIL GUARDRAIL BALUSTRADE",
        Stair => {
            "STRAIGHT_RUN_STAIR TWO_STRAIGHT_RUN_STAIR QUARTER_WINDING_STAIR QUARTER_TURN_STAIR HALF_WINDING_STAIR HALF_TURN_STAIR TWO_QUARTER_WINDING_STAIR TWO_QUARTER_TURN_STAIR THREE_QUARTER_WINDING_STAIR THREE_QUARTER_TURN_STAIR SPIRAL_STAIR DOUBLE_RETURN_STAIR CURVED_RUN_STAIR TWO_CURVED_RUN_STAIR"
        }
        Window => "WINDOW SKYLIGHT LIGHTDOME",
        Door => "DOOR GATE TRAPDOOR",
        Reinforcement => "ANCHORING EDGE LIGATURE MAIN PUNCHING RING SHEAR STUD",
        Assembly => "ACCESSORY_ASSEMBLY ARCH BEAM_GRID BRACED_FRAME GIRDER REINFORCEMENT_UNIT RIGID_FRAME SLAB_FIELD TRUSS",
        Part => "INSULATION PRECASTPANEL",
        Proxy => "COMPLEX ELEMENT PARTIAL PROVISIONFORVOID PROVISIONFORSPACE",
        CurtainWall | Furniture | Distribution => "",
    };
    let added = if v == IfcVersion::Ifc4x3 {
        match class {
            Wall => "RETAININGWALL WAVEWALL",
            Column => "PIERSTEM PIERSTEM_SEGMENT STANDCOLUMN",
            Beam => "CORNICE DIAPHRAGM EDGEBEAM GIRDER_SEGMENT HATSTONE PIERCAP",
            Member => "ARCH_SEGMENT STAY_CABLE STIFFENING_RIB STRUCTURALCABLE SUSPENDER SUSPENSION_CABLE TIEBAR",
            Plate => "BASE_PLATE COVER_PLATE FLANGE_PLATE GUSSET_PLATE SPLICE_PLATE STIFFENER_PLATE WEB_PLATE",
            Slab => "APPROACH_SLAB PAVING SIDEWALK TRACKSLAB WEARING",
            Covering => "COPING TOPPING",
            Railing => "FENCE",
            Stair => "LADDER",
            Door => "BOOM_BARRIER TURNSTILE",
            Reinforcement => "SPACEBAR",
            Assembly => {
                "ABUTMENT CROSS_BRACING DECK DILATATIONPANEL ENTRANCEWORKS GRID MAST PIER PYLON RAIL_MECHANICAL_EQUIPMENT_ASSEMBLY SHELTER SIGNALASSEMBLY SUMPBUSTER SUPPORTINGASSEMBLY SUSPENSIONASSEMBLY TRACKPANEL TRACTION_SWITCHING_ASSEMBLY TRAFFIC_CALMING_DEVICE TURNOUTPANEL"
            }
            Part => "APRON ARMOURUNIT SAFETYCAGE",
            _ => "",
        }
    } else {
        ""
    };
    common.split_ascii_whitespace().chain(added.split_ascii_whitespace()).any(|kind| kind == name)
}

/// The surface styles of a file, each look written once.
#[derive(Default)]
struct Styler {
    written: Vec<(Look, u64)>,
}

impl Styler {
    /// The surface style of a look.
    fn style(&mut self, w: &mut StepWriter, look: &Look) -> u64 {
        if let Some((_, id)) = self.written.iter().find(|(known, _)| known == look) {
            return *id;
        }
        let colour = w.add(
            "IFCCOLOURRGB",
            &[StepValue::Null, r(f64::from(look.rgb[0]) / 255.0), r(f64::from(look.rgb[1]) / 255.0), r(f64::from(look.rgb[2]) / 255.0)],
        );
        // Colour and transparency; nothing is said of how it reflects.
        let mut attrs = vec![rf(colour), r(1.0 - look.opacity)];
        attrs.extend(vec![StepValue::Null; 6]);
        attrs.push(e("NOTDEFINED"));
        let rendering = w.add("IFCSURFACESTYLERENDERING", &attrs);
        let name = if look.name.is_empty() { StepValue::Null } else { s(&look.name) };
        let id = w.add("IFCSURFACESTYLE", &[name, e("BOTH"), list(vec![rf(rendering)])]);
        self.written.push((look.clone(), id));
        id
    }

    /// Give a shape's item the look; with no item, the styled item is
    /// for a material's representation.
    fn styled(&mut self, w: &mut StepWriter, v: IfcVersion, item: Option<u64>, look: &Look) -> u64 {
        let mut style = self.style(w, look);
        // IFC2X3 hangs styles on an item through an assignment.
        if v == IfcVersion::Ifc2x3 {
            style = w.add("IFCPRESENTATIONSTYLEASSIGNMENT", &[list(vec![rf(style)])]);
        }
        w.add("IFCSTYLEDITEM", &[item.map(rf).unwrap_or(StepValue::Null), list(vec![rf(style)]), StepValue::Null])
    }
}

#[allow(clippy::too_many_arguments)]
fn write_element<'a>(
    w: &mut StepWriter,
    v: IfcVersion,
    oh: u64,
    body_context: u64,
    placement: u64,
    el: &Element,
    geo: Option<&ExportElement>,
    origin: [f64; 3],
    look: &dyn Fn(usize) -> Option<&'a Look>,
    styler: &mut Styler,
) -> Result<u64, String> {
    let shape = geo.map(|g| write_shape(w, v, body_context, g, origin, look, styler)).transpose()?.flatten();

    // Keep custom or newer-schema types in ObjectType when the target enum cannot carry them.
    let predefined = el.predefined_type.as_deref().filter(|name| is_predefined(el.class, v, name));
    let object_type = el.predefined_type.clone().or_else(|| el.profile.as_ref().map(|p| p.name.clone()));

    let mut attrs = vec![
        s(el.global_id.as_str()),
        rf(oh),
        s(&el.name),
        StepValue::Null,
        opt_s(object_type.as_deref()),
        rf(placement),
        shape.map(rf).unwrap_or(StepValue::Null),
        StepValue::Null, // Tag
    ];
    if let Some(selection) = &el.classification {
        // StandardCase and ElementedCase classes go out as their supertype (`Class::import_only`).
        let exact = crate::catalog::export_class(v, &selection.entity)
            .ok_or_else(|| format!("{} is not an occurrence class in {}", selection.entity, v.schema_name()))
            .and_then(|c| c.attributes(v, selection).map(|extra| (c, extra)));
        match exact {
            Ok((c, extra)) => {
                attrs[4] = opt_s(selection.object_type.as_deref());
                attrs.extend(extra);
                return Ok(w.add(&c.name.to_ascii_uppercase(), &attrs));
            }
            Err(reason) if selection.assigned => return Err(format!("{}: {reason}", v.schema_name())),
            // Unedited imports keep the historical export mapping when they require
            // source relationships or engineering attributes the design doesn't carry.
            Err(_) => {}
        }
    }
    attrs.extend(tail(el.class, v, object_type.is_some(), predefined));
    Ok(w.add(entity_name(el.class, v), &attrs))
}

/// The element's shape, each item of it in the look of its source body.
fn write_shape<'a>(
    w: &mut StepWriter,
    v: IfcVersion,
    body_context: u64,
    g: &ExportElement,
    origin: [f64; 3],
    look: &dyn Fn(usize) -> Option<&'a Look>,
    styler: &mut Styler,
) -> Result<Option<u64>, String> {
    let mut items: Vec<(usize, u64, &str)> = if let Some(ex) = &g.extrusion {
        vec![(0, write_extrusion(w, ex, origin), "SweptSolid")]
    } else {
        let mut items = Vec::new();
        if v != IfcVersion::Ifc2x3 {
            for native in &g.breps {
                let roots = write_native_brep(w, &native.brep, origin).ok_or("invalid native boundary representation")?;
                items.extend(roots.into_iter().map(|(item, rep_type)| (native.body_index, item, rep_type)));
            }
        } else if !g.breps.is_empty() {
            return Err(format!("{}: IFC2X3 has no advanced B-rep, so its native bodies must be given as meshes", g.source));
        }
        for (at, mesh) in g.meshes.iter().enumerate().filter(|(_, m)| !m.positions().is_empty() && !m.is_empty()) {
            let body_index = g.mesh_body_indices.get(at).copied().unwrap_or(at);
            let positions: Vec<_> = mesh.positions().iter().map(|&p| relative(p, origin)).collect();
            let parts = components(mesh.triangles());
            let closed = parts.iter().all(|part| part.closure == Closure::Closed);
            if closed && parts.len() > 1 {
                let shells = crate::mend::islands(mesh);
                let owners = crate::mend::cavity_owners(&shells).map_err(|why| why.to_string())?;
                if owners.iter().any(Option::is_some) {
                    for (i, outer) in shells.iter().enumerate().filter(|(i, _)| owners[*i].is_none()) {
                        let holes = shells.iter().zip(&owners).filter_map(|(shell, owner)| (*owner == Some(i)).then_some(shell));
                        let (item, kind) = write_material_shells(w, origin, outer, holes)?;
                        items.push((body_index, item, kind));
                    }
                    continue;
                }
            }
            if v.has_triangulated_face_set() {
                if let Some(item) = write_tessellated(w, v, &positions, mesh, closed)? {
                    items.push((body_index, item, "Tessellation"));
                }
            } else {
                for component in parts {
                    let shells = faces::component_shells(&positions, &component)?;
                    let mut points = std::collections::HashMap::new();
                    match shells.as_slice() {
                        [] => {}
                        [shell] if component.closure == Closure::Closed => {
                            items.push((body_index, write_faceted_brep(w, &mut points, shell), "Brep"))
                        }
                        _ => items.push((body_index, write_shell_based_surface_model(w, &mut points, &shells), "SurfaceModel")),
                    }
                }
            }
        }
        if items.is_empty() {
            return Ok(None);
        }
        items
    };
    for (body, item, _) in &items {
        if let Some(look) = look(*body) {
            styler.styled(w, v, Some(*item), look);
        }
    }
    // IFC2X3 has no representation type combining CSG solids and open surfaces.
    // Identity maps retain both as parts of the same Body, not alternative Bodies.
    if v == IfcVersion::Ifc2x3 && items.iter().any(|i| i.2 == "SolidModel") && items.iter().any(|i| i.2 == "SurfaceModel") {
        let zero = w.add("IFCCARTESIANPOINT", &[list(vec![r(0.0); 3])]);
        let axis = w.add("IFCAXIS2PLACEMENT3D", &[rf(zero), StepValue::Null, StepValue::Null]);
        let identity = w.add("IFCCARTESIANTRANSFORMATIONOPERATOR3D", &[StepValue::Null, StepValue::Null, rf(zero), StepValue::Null, StepValue::Null]);
        for (_, item, kind) in &mut items {
            let rep = w.add("IFCSHAPEREPRESENTATION", &[rf(body_context), s("Body"), s(kind), list(vec![rf(*item)])]);
            let map = w.add("IFCREPRESENTATIONMAP", &[rf(axis), rf(rep)]);
            *item = w.add("IFCMAPPEDITEM", &[rf(map), rf(identity)]);
            *kind = "MappedRepresentation";
        }
    }
    let Some(&(_, _, kind)) = items.first() else { return Ok(None) };
    let kind = if items.iter().all(|item| item.2 == kind) {
        kind
    } else if v == IfcVersion::Ifc2x3 && items.iter().all(|item| matches!(item.2, "SolidModel" | "Brep")) {
        "SolidModel"
    } else if v == IfcVersion::Ifc2x3 {
        "SurfaceModel" // IFC2X3 permits both faceted breps and surface models here.
    } else {
        "SurfaceOrSolidModel"
    };
    let items = list(items.into_iter().map(|(_, id, _)| rf(id)).collect());
    let body = w.add("IFCSHAPEREPRESENTATION", &[rf(body_context), s("Body"), s(kind), items]);
    Ok(Some(w.add("IFCPRODUCTDEFINITIONSHAPE", &[StepValue::Null, StepValue::Null, list(vec![rf(body)])])))
}

fn write_native_brep(w: &mut StepWriter, brep: &NativeBrep, origin: [f64; 3]) -> Option<Vec<(u64, &'static str)>> {
    let first_id = w.peek_next_id();
    let ids: std::collections::HashMap<u64, u64> = brep.entities.keys().enumerate().map(|(offset, id)| (*id, first_id + offset as u64)).collect();

    for entity in brep.entities.values() {
        let mut attrs: Vec<StepValue> = entity.attrs.iter().map(|value| remap_brep_value(value, &ids)).collect::<Option<_>>()?;
        if attrs.is_empty() {
            return None;
        }
        // STEP's representation-item name; IFC's geometry and topology carry none.
        attrs.remove(0);
        if entity.name == "CARTESIAN_POINT"
            && let Some(p) = xyz(entity.attr(1))
        {
            attrs[0] = list(relative(p, origin).into_iter().map(r).collect());
        }
        w.add(&ifc_brep_entity_name(&entity.name), &attrs);
    }

    brep.roots
        .iter()
        .map(|root| {
            let entity = brep.entities.get(root)?;
            let item = *ids.get(root)?;
            let representation = match entity.name.as_str() {
                "MANIFOLD_SOLID_BREP" | "BREP_WITH_VOIDS" => "AdvancedBrep",
                "SHELL_BASED_SURFACE_MODEL" => "SurfaceModel",
                _ => return None,
            };
            Some((item, representation))
        })
        .collect()
}

fn remap_brep_value(value: &StepValue, ids: &std::collections::HashMap<u64, u64>) -> Option<StepValue> {
    Some(match value {
        StepValue::Ref(id) => StepValue::Ref(*ids.get(id)?),
        StepValue::List(values) => StepValue::List(values.iter().map(|value| remap_brep_value(value, ids)).collect::<Option<_>>()?),
        StepValue::Typed(name, value) => StepValue::Typed(ifc_brep_type_name(name), Box::new(remap_brep_value(value, ids)?)),
        _ => value.clone(),
    })
}

fn ifc_brep_type_name(step_name: &str) -> String {
    format!("IFC{}", step_name.replace('_', ""))
}

pub(crate) fn ifc_brep_entity_name(step_name: &str) -> String {
    match step_name {
        "MANIFOLD_SOLID_BREP" => "IFCADVANCEDBREP".into(),
        "BREP_WITH_VOIDS" => "IFCADVANCEDBREPWITHVOIDS".into(),
        name => format!("IFC{}", name.replace('_', "")),
    }
}

fn write_extrusion(w: &mut StepWriter, ex: &Extrusion, origin: [f64; 3]) -> u64 {
    let mut closed_polyline = |ring: &[[f64; 2]]| {
        let mut pts = Vec::new();
        for p in ring {
            pts.push(rf(w.add("IFCCARTESIANPOINT", &[list(vec![r(p[0]), r(p[1])])])));
        }
        // Close the polyline by repeating the first point.
        if let Some(first) = pts.first().cloned() {
            pts.push(first);
        }
        w.add("IFCPOLYLINE", &[list(pts)])
    };
    let outer = closed_polyline(&ex.profile);
    let inner: Vec<StepValue> = ex.holes.iter().filter(|h| h.len() >= 3).map(|h| rf(closed_polyline(h))).collect();
    let profile = if inner.is_empty() {
        w.add("IFCARBITRARYCLOSEDPROFILEDEF", &[e("AREA"), StepValue::Null, rf(outer)])
    } else {
        w.add("IFCARBITRARYPROFILEDEFWITHVOIDS", &[e("AREA"), StepValue::Null, rf(outer), list(inner)])
    };
    let loc = w.add("IFCCARTESIANPOINT", &[list(relative(ex.placement.origin, origin).into_iter().map(r).collect())]);
    let axis = w.add("IFCDIRECTION", &[list(ex.placement.z_axis.iter().map(|&c| r(c)).collect())]);
    let refdir = w.add("IFCDIRECTION", &[list(ex.placement.x_axis.iter().map(|&c| r(c)).collect())]);
    let pos = w.add("IFCAXIS2PLACEMENT3D", &[rf(loc), rf(axis), rf(refdir)]);
    let dir = w.add("IFCDIRECTION", &[list(ex.direction.iter().map(|&c| r(c)).collect())]);
    w.add("IFCEXTRUDEDAREASOLID", &[rf(profile), rf(pos), rf(dir), r(ex.depth_mm)])
}

/// A mesh as IFC4's tessellation: the flat faces its triangles tile as a polygonal face set, or
/// a triangulated face set where none of them could be joined. Nothing for a mesh of no faces.
fn write_tessellated(w: &mut StepWriter, v: IfcVersion, positions: &[[f64; 3]], mesh: &Mesh, closed: bool) -> Result<Option<u64>, String> {
    let faces = faces::source_faces(positions, mesh.triangles())?;
    if faces.polygons.is_empty() {
        return Ok(None);
    }
    // Unknown closure lets readers heal an intentionally open surface.
    let closed = e(if closed { "T" } else { "F" });
    let coords = list(faces.points.iter().map(|p| list(p.iter().map(|&c| r(c)).collect())).collect());
    // The list of tags came with IFC4X3; IFC4 has the coordinates alone.
    let mut point_attrs = vec![coords];
    if v == IfcVersion::Ifc4x3 {
        point_attrs.push(StepValue::Null);
    }
    let point_list = w.add("IFCCARTESIANPOINTLIST3D", &point_attrs);
    let indices = |ring: &[u32]| list(ring.iter().map(|&k| i(k as i64 + 1)).collect());
    if faces.all_triangles() {
        let triangles = list(faces.polygons.iter().map(|p| indices(&p.outer)).collect());
        return Ok(Some(w.add("IFCTRIANGULATEDFACESET", &[rf(point_list), StepValue::Null, closed, triangles, StepValue::Null])));
    }
    let mut polygons = Vec::with_capacity(faces.polygons.len());
    for polygon in &faces.polygons {
        let face = if polygon.holes.is_empty() {
            w.add("IFCINDEXEDPOLYGONALFACE", &[indices(&polygon.outer)])
        } else {
            let holes = list(polygon.holes.iter().map(|hole| indices(hole)).collect());
            w.add("IFCINDEXEDPOLYGONALFACEWITHVOIDS", &[indices(&polygon.outer), holes])
        };
        polygons.push(rf(face));
    }
    Ok(Some(w.add("IFCPOLYGONALFACESET", &[rf(point_list), closed, list(polygons), StepValue::Null])))
}

/// The points one shape item has written so far, by the bits of their coordinates.
type PointIds = std::collections::HashMap<[u64; 3], u64>;

/// Write each cavity as a positive cutting solid, not another material shell.
fn write_material_shells<'a>(
    w: &mut StepWriter,
    origin: [f64; 3],
    outer: &Mesh,
    holes: impl Iterator<Item = &'a Mesh>,
) -> Result<(u64, &'static str), String> {
    let operand = |w: &mut StepWriter, shell: &Mesh, reverse: bool| -> Result<u64, String> {
        let turned;
        let shell = if reverse {
            let mut inside_out = shell.clone();
            inside_out.turn_inside_out();
            turned = inside_out;
            &turned
        } else {
            shell
        };
        let points: Vec<_> = shell.positions().iter().map(|&p| relative(p, origin)).collect();
        let faces = faces::source_faces(&points, shell.triangles())?;
        if faces.polygons.is_empty() {
            return Err("closed Boolean operand has no writable faces".into());
        }
        Ok(write_faceted_brep(w, &mut PointIds::new(), &faces))
    };
    let outer = operand(w, outer, false)?;
    let mut root = outer;
    for hole in holes {
        let tool = operand(w, hole, true)?;
        root = w.add("IFCBOOLEANRESULT", &[e("DIFFERENCE"), rf(root), rf(tool)]);
    }
    Ok(if root == outer { (outer, "Brep") } else { (w.add("IFCCSGSOLID", &[rf(root)]), "SolidModel") })
}

fn write_faceted_brep(w: &mut StepWriter, points: &mut PointIds, shell: &faces::Faces) -> u64 {
    let faces = write_faces(w, points, shell);
    let shell = w.add("IFCCLOSEDSHELL", &[list(faces)]);
    w.add("IFCFACETEDBREP", &[rf(shell)])
}

fn write_shell_based_surface_model(w: &mut StepWriter, points: &mut PointIds, shells: &[faces::Faces]) -> u64 {
    let shells: Vec<StepValue> = shells
        .iter()
        .map(|shell| {
            let faces = write_faces(w, points, shell);
            rf(w.add("IFCOPENSHELL", &[list(faces)]))
        })
        .collect();
    w.add("IFCSHELLBASEDSURFACEMODEL", &[list(shells)])
}

/// Each flat face as an IFC face: its outline the outer bound, each hole a bound of its own
/// running the other way. A point is written once for the whole shape item.
fn write_faces(w: &mut StepWriter, points: &mut PointIds, faces: &faces::Faces) -> Vec<StepValue> {
    let mut poly_loop = |w: &mut StepWriter, ring: &[u32]| {
        let corners = ring
            .iter()
            .filter_map(|k| faces.points.get(*k as usize))
            .map(|p| {
                let point = *points
                    .entry(p.map(|c| (c + 0.0).to_bits()))
                    .or_insert_with(|| w.add("IFCCARTESIANPOINT", &[list(p.iter().map(|&c| r(c)).collect())]));
                rf(point)
            })
            .collect();
        w.add("IFCPOLYLOOP", &[list(corners)])
    };
    let mut written = Vec::with_capacity(faces.polygons.len());
    for polygon in &faces.polygons {
        let outer = poly_loop(w, &polygon.outer);
        let mut bounds = vec![rf(w.add("IFCFACEOUTERBOUND", &[rf(outer), e("T")]))];
        for hole in &polygon.holes {
            let inner = poly_loop(w, hole);
            bounds.push(rf(w.add("IFCFACEBOUND", &[rf(inner), e("T")])));
        }
        written.push(rf(w.add("IFCFACE", &[list(bounds)])));
    }
    written
}

fn write_psets(w: &mut StepWriter, ids: &mut GuidSeq, v: IfcVersion, oh: u64, el: &Element, elem_id: u64) {
    // A cold-formed profile travels as its own property set so it survives any
    // viewer and round-trips without schema-specific profile entities.
    let mut psets = el.psets.clone();
    if let Some(p) = &el.profile {
        let mut ps = crate::PropertySet::new(crate::import::PROFILE_PSET);
        ps.set("Designation", PValue::Text(p.name.clone()));
        ps.set("Kind", PValue::Text(format!("{:?}", p.kind)));
        ps.set("WebDepth", PValue::LengthMm(p.web_depth_mm));
        ps.set("FlangeWidth", PValue::LengthMm(p.flange_width_mm));
        ps.set("Lip", PValue::LengthMm(p.lip_mm));
        ps.set("Thickness", PValue::LengthMm(p.thickness_mm));
        psets.push(ps);
    }

    for ps in &psets {
        if ps.properties.is_empty() {
            continue;
        }
        let mut props = Vec::new();
        for p in &ps.properties {
            let standard = el
                .classification
                .as_ref()
                .and_then(|classification| crate::pset_catalog::for_class(v, &classification.entity).find(|set| set.name == ps.name))
                .and_then(|set| set.properties.iter().find(|property| property.name == p.name));
            let fitted = match (standard, &p.value) {
                (Some(property), PValue::Text(text)) if property.kind == "enumeration" && property.choices().any(|choice| choice == text) => {
                    let values = list(vec![typed("IFCLABEL", s(text))]);
                    let enumeration = w.add(
                        "IFCPROPERTYENUMERATION",
                        &[s(property.enumeration), list(property.choices().map(|choice| typed("IFCLABEL", s(choice))).collect()), StepValue::Null],
                    );
                    let enumerated = w.add("IFCPROPERTYENUMERATEDVALUE", &[s(&p.name), StepValue::Null, values, rf(enumeration)]);
                    props.push(rf(enumerated));
                    continue;
                }
                (Some(property), value) if matches!(property.kind, "boolean" | "integer" | "real" | "text") => match value {
                    PValue::Text(text) if property.kind == "text" => Some(s(text)),
                    PValue::Bool(value) if property.kind == "boolean" => Some(StepValue::Enum(if *value { "T" } else { "F" }.into())),
                    PValue::Integer(value) if property.kind == "integer" => Some(i(*value)),
                    // A count is a NUMBER in IFC2X3 and IFC4 but an INTEGER in IFC4X3, and files
                    // write it either way (Archicad: IFCCOUNTMEASURE(17.)): a whole number is both.
                    PValue::Integer(value) if property.kind == "real" => Some(r(*value as f64)),
                    PValue::Real(value) if property.kind == "integer" && value.fract() == 0.0 && value.abs() < 9e15 => Some(i(*value as i64)),
                    PValue::Real(value) if property.kind == "real" => Some(r(*value)),
                    PValue::LengthMm(value) if property.kind == "real" => Some(r(*value)),
                    PValue::AreaMm2(value) if property.kind == "real" => Some(r(*value / 1e6)),
                    PValue::VolumeMm3(value) if property.kind == "real" => Some(r(*value / 1e9)),
                    PValue::MassG(value) if property.kind == "real" => Some(r(*value / 1e3)),
                    _ => None,
                }
                .map(|raw| typed(&property.data_type.to_ascii_uppercase(), raw)),
                _ => None,
            };
            // A value its standard type cannot hold (a file's own, or a range or list read as
            // text) is written with its own type, as it was read, rather than refusing the file.
            let value = fitted.unwrap_or_else(|| match &p.value {
                PValue::Text(t) => typed("IFCLABEL", s(t)),
                PValue::Real(x) => typed("IFCREAL", r(*x)),
                PValue::Integer(n) => typed("IFCINTEGER", i(*n)),
                PValue::Bool(b) => typed("IFCBOOLEAN", StepValue::Enum(if *b { "T" } else { "F" }.into())),
                PValue::LengthMm(x) => typed("IFCLENGTHMEASURE", r(*x)),
                PValue::AreaMm2(x) => typed("IFCAREAMEASURE", r(*x / 1e6)),
                PValue::VolumeMm3(x) => typed("IFCVOLUMEMEASURE", r(*x / 1e9)),
                PValue::MassG(x) => typed("IFCMASSMEASURE", r(*x / 1e3)),
            });
            props.push(rf(single_value(w, &p.name, value)));
        }
        let pset = w.add("IFCPROPERTYSET", &[s(ids.next()), rf(oh), s(&ps.name), StepValue::Null, list(props)]);
        w.add("IFCRELDEFINESBYPROPERTIES", &[s(ids.next()), rf(oh), StepValue::Null, StepValue::Null, list(vec![rf(elem_id)]), rf(pset)]);
    }
}

fn write_quantities(w: &mut StepWriter, ids: &mut GuidSeq, v: IfcVersion, oh: u64, el: &Element, elem_id: u64) {
    use crate::quantities::{Quantity, QuantitySet, QuantityValue};
    let summary = el.quantities.map(|q| QuantitySet {
        name: "BaseQuantities".into(),
        quantities: [
            ("Length", q.length_mm.map(QuantityValue::LengthMm)),
            ("NetArea", q.area_mm2.map(QuantityValue::AreaMm2)),
            ("NetVolume", q.volume_mm3.map(QuantityValue::VolumeMm3)),
            ("NetWeight", q.mass_g.map(QuantityValue::MassG)),
        ]
        .into_iter()
        .filter_map(|(name, value)| value.map(|value| Quantity { name: name.into(), value }))
        .collect(),
    });
    let sets = if el.quantity_sets.is_empty() { summary.as_slice() } else { &el.quantity_sets };
    for set in sets {
        let mut quants = Vec::new();
        for quantity in &set.quantities {
            let (kind, value) = match quantity.value {
                QuantityValue::LengthMm(x) => ("IFCQUANTITYLENGTH", r(x)),
                QuantityValue::AreaMm2(x) => ("IFCQUANTITYAREA", r(x / 1e6)),
                QuantityValue::VolumeMm3(x) => ("IFCQUANTITYVOLUME", r(x / 1e9)),
                QuantityValue::MassG(x) => ("IFCQUANTITYWEIGHT", r(x / 1e3)),
                QuantityValue::Count(x) if v == IfcVersion::Ifc4x3 => {
                    if x.fract() == 0.0 && x >= i64::MIN as f64 && x < i64::MAX as f64 {
                        ("IFCQUANTITYCOUNT", StepValue::Integer(x as i64))
                    } else {
                        ("IFCQUANTITYNUMBER", r(x))
                    }
                }
                QuantityValue::Count(x) => ("IFCQUANTITYCOUNT", r(x)),
            };
            let mut attrs = vec![s(&quantity.name), StepValue::Null, StepValue::Null, value];
            if v != IfcVersion::Ifc2x3 {
                attrs.push(StepValue::Null); // Formula
            }
            quants.push(rf(w.add(kind, &attrs)));
        }
        if !quants.is_empty() {
            let method = if set.name.starts_with("Qto_") { s("BaseQuantities") } else { StepValue::Null };
            let eq = w.add("IFCELEMENTQUANTITY", &[s(ids.next()), rf(oh), s(&set.name), StepValue::Null, method, list(quants)]);
            w.add("IFCRELDEFINESBYPROPERTIES", &[s(ids.next()), rf(oh), StepValue::Null, StepValue::Null, list(vec![rf(elem_id)]), rf(eq)]);
        }
    }
}
