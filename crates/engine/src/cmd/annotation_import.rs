//! RFC 0025 S4: a STEP file's AP242 semantic PMI as model annotations, on the bodies its import
//! made (`file.insert_step` with `pmi: true`). The kernel reads the records
//! ([`solidcraft_kernel::step_read_pmi`]); this decides what each becomes:
//!
//! - a datum feature on faces or edges: a datum with its letters on one face or edge;
//! - a geometric tolerance: a feature control frame of its characteristic on one face or
//!   edge, with its zone, Ⓜ or Ⓛ and its datums in order;
//! - a size that establishes a datum: that datum on the driven dimension;
//! - a diameter or radius on one cylinder: a driven dimension on a projection of its circular rim.
//!
//! Each goes on the component of the body it is on (RFC 0025, 12.1: a part's datums mean that part),
//! on a plane square to its front view for datums and frames, normal to the axis for sizes.
//! Dimensions that cannot be represented, spherical zones and frames on a missing datum or one
//! on another component are listed with why.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_doc::annotations::{AnnotationPlane, ModelControls, ModelDatum, ModelFrame, PlaneSource, annotated_face};
use solidcraft_doc::model_ref::{ModelEdge, ModelFace};
use solidcraft_doc::naming::{edge_named, edge_names, face_names, face_spot};
use solidcraft_doc::project;
use solidcraft_doc::{Document, ModelBody, ModelState, PlaneRef};
use solidcraft_geom::PlaneGeom;
use solidcraft_geom::gdt::{Characteristic, DatumReference, MaterialModifier, Zone, ZoneShape};
use solidcraft_kernel::api::record::{Plane, Vec3};
use solidcraft_kernel::{
    EdgeCurveKind, FaceSurface, PmiDimension, PmiItem, PmiMaterial, PmiMeasured, PmiQualifier, PmiSize, PmiToleranceKind, PmiZone, StepImport,
    face_surface,
};
use solidcraft_sketch::{ConstraintKind, CurveKind, DimensionRole, DimensionTolerance, LinkKind};

use super::standard_of;
use crate::cmd::sketch_project;
use crate::schema::insert_step::PmiRead;
use crate::{EngineError, Result, Session};

/// How far apart boxes placed at the same point are stacked, mm on the plane.
const STACK: f64 = 12.0;

fn characteristic(kind: PmiToleranceKind) -> Characteristic {
    match kind {
        PmiToleranceKind::Straightness => Characteristic::Straightness,
        PmiToleranceKind::Flatness => Characteristic::Flatness,
        PmiToleranceKind::Roundness => Characteristic::Roundness,
        PmiToleranceKind::Cylindricity => Characteristic::Cylindricity,
        PmiToleranceKind::LineProfile => Characteristic::LineProfile,
        PmiToleranceKind::SurfaceProfile => Characteristic::SurfaceProfile,
        PmiToleranceKind::Parallelism => Characteristic::Parallelism,
        PmiToleranceKind::Perpendicularity => Characteristic::Perpendicularity,
        PmiToleranceKind::Angularity => Characteristic::Angularity,
        PmiToleranceKind::Position => Characteristic::Position,
        PmiToleranceKind::Coaxiality | PmiToleranceKind::Concentricity => Characteristic::Concentricity,
        PmiToleranceKind::Symmetry => Characteristic::Symmetry,
        PmiToleranceKind::CircularRunout => Characteristic::CircularRunout,
        PmiToleranceKind::TotalRunout => Characteristic::TotalRunout,
    }
}

fn material(m: Option<PmiMaterial>) -> Option<MaterialModifier> {
    m.map(|m| match m {
        PmiMaterial::Maximum => MaterialModifier::Maximum,
        PmiMaterial::Least => MaterialModifier::Least,
    })
}

/// `p`, a point of `b`'s geometry, in the design's frame, where `b`'s component stands now.
fn in_design(doc: &Document, b: &ModelBody, p: Vec3) -> Vec3 {
    doc.body_frame_at(b, &[]).map_or(p, |frame| solidcraft_doc::apply_point(&frame, p))
}

/// `items` on the bodies the import built: a repeated part is built once, so what is on its later
/// placements is on that one already. All of them when none was built.
fn built_items<'a>(items: &'a [PmiItem], bodies: &[Option<String>]) -> Vec<&'a PmiItem> {
    let built = |item: &&PmiItem| {
        let body = match item {
            PmiItem::Face(f) | PmiItem::Centre(f) => f.body,
            PmiItem::Edge(e) => e.body,
            PmiItem::Vertex(v) => v.body,
        };
        bodies.get(body).is_some_and(Option::is_some)
    };
    let on_built: Vec<&PmiItem> = items.iter().filter(built).collect();
    if on_built.is_empty() { items.iter().collect() } else { on_built }
}

/// Component `id` as a message names it.
fn component_words(s: &Session, id: u64) -> String {
    s.doc.components.iter().find(|c| c.id == id).map_or_else(|| format!("component {id}"), |c| format!("component `{}`", c.name))
}

/// What a datum or a frame is on: the component of its body, what it controls, and where its box
/// goes on that component's plane.
struct On {
    component: u64,
    controls: ModelControls,
    at: [f64; 2],
}

/// Bring the PMI of `text`, the STEP file `import` was read from, in on the bodies of feature
/// `feature`: `bodies` names the model body each of the import's bodies became, none for a later
/// placement of a repeated part. Nothing is refused: what cannot come in is listed in the reply.
pub(in crate::cmd) fn add_step_pmi(s: &mut Session, text: &str, import: &StepImport, feature: u64, bodies: &[Option<String>]) -> PmiRead {
    let mut out = PmiRead::default();
    let read = match solidcraft_kernel::step_read_pmi(text, &import.bodies) {
        Ok(read) => read,
        Err(e) => {
            out.not_read.push(e.to_string());
            return out;
        }
    };
    out.not_read = read.not_read;
    out.table_sources = read.table_sources.into_iter().map(Into::into).collect();
    let (pmi, ids) = (read.pmi, read.datum_ids);
    if pmi.is_empty() {
        return out;
    }
    let Some(on) = super::view_plane("front") else { return out };

    let state = s.model.state();
    // The component, the model reference and the leader point (on the component's plane) of a face
    // or an edge of the import.
    let controls = |item: &PmiItem| -> std::result::Result<(u64, ModelControls, [f64; 2]), String> {
        let (body, which) = match item {
            PmiItem::Face(f) => (f.body, f.face),
            PmiItem::Edge(e) => (e.body, e.edge),
            PmiItem::Vertex(_) | PmiItem::Centre(_) => return Err("it is on a vertex or a centre".into()),
        };
        let name = bodies.get(body).and_then(Option::as_ref).ok_or("its body did not come in")?;
        let b = state.bodies.iter().find(|b| b.feature == feature && &b.name == name).ok_or_else(|| format!("body `{name}` is not in the model"))?;
        let component = s.doc.body_component(&b.name, b.feature);
        // The plane is in the component's frame, and a part of an assembly is built where the
        // assembly places it.
        let on_plane = |p: Vec3| {
            let local = on.to_local(s.doc.model_body_offset(b).map_or(p, |offset| solidcraft_doc::apply_point(offset, p)));
            [local.x, local.y]
        };
        match item {
            PmiItem::Face(_) => {
                let face = face_names(b).get(which).filter(|n| !n.is_empty()).cloned().ok_or("its face has no name")?;
                let at = face_spot(b, which).ok_or("its face has no surface")?.point;
                Ok((
                    component,
                    ModelControls::Face {
                        face: ModelFace { body: name.clone(), origin_feature: feature, name: face, path: Vec::new() },
                        at: in_design(&s.doc, b, at),
                    },
                    on_plane(at),
                ))
            }
            _ => {
                let edge = edge_names(b).get(which).filter(|n| !n.is_empty()).cloned().ok_or("its edge has no name")?;
                // The box goes beside the edge's start vertex.
                let start = b.body.topology().edge_vertices(which).and_then(|[v, _]| b.body.vertex_point(v as usize));
                Ok((
                    component,
                    ModelControls::Edge {
                        edge: ModelEdge { body: name.clone(), origin_feature: feature, name: edge, path: Vec::new() },
                        along: None,
                    },
                    start.map_or([0.0, 0.0], on_plane),
                ))
            }
        }
    };
    let mut boxes: BTreeMap<u64, Vec<[f64; 2]>> = BTreeMap::new();
    // Beside its leader's end, above any box already there on its component's plane.
    let mut spot = |component: u64, near: [f64; 2]| -> [f64; 2] {
        let placed = boxes.entry(component).or_default();
        let mut at = [near[0] + STACK, near[1] + STACK];
        while placed.iter().any(|p| (p[0] - at[0]).abs() < STACK * 4.0 && (p[1] - at[1]).abs() < STACK) {
            at[1] += STACK;
        }
        placed.push(at);
        at
    };

    let mut new_datums = Vec::new();
    for (datum, id) in pmi.datums.iter().zip(&ids.datums) {
        let label = &datum.label;
        let items = built_items(&datum.items, bodies);
        let [item] = items.as_slice() else {
            out.not_read.push(format!("datum {label}: its feature came in as {} items, not one", items.len()));
            continue;
        };
        match controls(item) {
            Ok((component, controls, near)) => new_datums.push((*id, label.as_str(), On { component, controls, at: spot(component, near) })),
            Err(why) => out.not_read.push(format!("datum {label}: {why}")),
        }
    }
    let mut new_frames = Vec::new();
    for (t, named) in pmi.tolerances.iter().zip(&ids.tolerances) {
        let what = format!("tolerance `{}`", t.name);
        if t.zone == PmiZone::SphericalDiameter {
            out.not_read.push(format!("{what}: a spherical zone (S⌀) is not brought in yet"));
            continue;
        }
        let items = built_items(&t.items, bodies);
        let [item] = items.as_slice() else {
            out.not_read.push(format!("{what}: its feature came in as {} items, not one", items.len()));
            continue;
        };
        match controls(item) {
            Ok((component, controls, near)) => new_frames.push((t, named, On { component, controls, at: spot(component, near) })),
            Err(why) => out.not_read.push(format!("{what}: {why}")),
        }
    }

    let mut planes = Vec::new();
    // The file's datums that came in, each with its component.
    let mut came_in: BTreeSet<(u64, u64)> = BTreeSet::new();
    for (id, letters, on_body) in new_datums {
        let component = on_body.component;
        // A datum the file writes twice on one face or edge is one datum: tolerances may name either.
        let same = s.doc.annotations.datum_lettered(component, letters).is_some_and(|d| d.controls == on_body.controls);
        if same {
            came_in.extend(id.map(|id| (id, component)));
        }
        let added = plane_for(s, &mut planes, component, on).and_then(|plane| add_datum(s, plane, component, letters, on_body));
        match added {
            Ok(()) => {
                out.datums += 1;
                came_in.extend(id.map(|id| (id, component)));
            }
            Err(e) => out.not_read.push(format!("datum {letters}: {e}")),
        }
    }
    // A datum on a size must be resolved before frames can refer to it.
    for ((d, datum), source) in pmi.dimensions.iter().zip(&ids.dimensions).zip(&ids.dimension_sources) {
        let record = source.record;
        if source.with_datum && d.datum.is_none() {
            out.not_read.push(format!("dimension #{record}: its datum could not be read"));
            continue;
        }
        match add_size(s, &state, feature, bodies, &mut planes, d, &mut spot) {
            Ok(component) => {
                out.dimensions += 1;
                if let Some(id) = datum {
                    came_in.insert((*id, component));
                    out.datums += 1;
                }
            }
            Err(why) => {
                let unit = if matches!(d.measured, PmiMeasured::Angle { .. }) { "rad" } else { "mm" };
                let label = d.datum.as_ref().map_or_else(String::new, |l| format!(" (datum {l})"));
                out.not_read.push(format!("dimension #{record}{label}, {} {unit}: {why}", d.value));
            }
        }
    }
    for (t, named, on_body) in new_frames {
        let component = on_body.component;
        let datums: Vec<DatumReference> =
            t.datums.iter().map(|d| DatumReference { identifier: d.label.clone(), material: material(d.material) }).collect();
        // By the file's datum, not its letters: its own component may have another datum so lettered.
        // A `DATUM` the file ties to nothing has only its letters to go by; one whose feature did not
        // come in is missing, whatever else has its letters.
        let here = |label: &str, id: u64| {
            if ids.established.contains(&id) {
                came_in.contains(&(id, component))
            } else {
                s.doc.annotations.datum_lettered(component, label).is_some()
            }
        };
        if let Some((missing, id)) = t.datums.iter().zip(named).find(|(d, id)| !here(&d.label, **id)) {
            let why = match came_in.iter().find(|(datum, _)| datum == id) {
                Some((_, other)) => format!(
                    "its datum {} is on {} and it is on {}: a tolerance names datums of its own component",
                    missing.label,
                    component_words(s, *other),
                    component_words(s, component)
                ),
                None => format!("its datum {} did not come in", missing.label),
            };
            out.not_read.push(format!("tolerance `{}`: {why}", t.name));
            continue;
        }
        let zone = Zone {
            value_mm: t.value_mm,
            shape: if t.zone == PmiZone::Diameter { ZoneShape::Diameter } else { ZoneShape::Width },
            material: material(t.material),
            projected_height_mm: None,
        };
        let standard = standard_of(s, component);
        let added = plane_for(s, &mut planes, component, on)
            .and_then(|plane| add_frame(s, plane, standard, (on_body.controls, on_body.at, characteristic(t.kind), zone, datums)));
        match added {
            Ok(()) => out.tolerances += 1,
            Err(e) => out.not_read.push(format!("tolerance `{}`: {e}", t.name)),
        }
    }
    // A plane whose only item was refused goes again.
    let made: BTreeSet<u64> = planes.into_iter().map(|(_, _, id)| id).collect();
    let empty = |p: &AnnotationPlane| made.contains(&p.id) && p.datums.is_empty() && p.frames.is_empty() && p.sketch.constraints.is_empty();
    if s.doc.annotations.planes.iter().any(empty) {
        s.doc_mut().annotations.planes.retain(|p| !empty(p));
    }
    let kept: Vec<u64> = made.iter().copied().filter(|id| s.doc.annotations.plane(*id).is_some()).collect();
    out.plane = kept.first().copied();
    if kept.len() > 1 {
        out.planes = kept;
    }
    out
}

/// Put the leader ends of the annotations on the faces of feature `feature` where those faces
/// stand now: `file.insert_step` moves the import it has just read by its `translate` or `matrix`.
pub(in crate::cmd) fn settle_step_pmi(s: &mut Session, feature: u64) {
    let state = s.model.state();
    let mut annotations = s.doc.annotations.clone();
    let mut moved = false;
    for plane in &mut annotations.planes {
        let all = plane.datums.iter_mut().map(|d| &mut d.controls).chain(plane.frames.iter_mut().map(|f| &mut f.controls));
        for controls in all {
            let ModelControls::Face { face, at } = controls else { continue };
            let Some(b) = state.bodies.iter().find(|b| b.feature == feature && face.origin_feature == feature && b.name == face.body) else {
                continue;
            };
            if let Some(spot) = annotated_face(b, &face.name).and_then(|f| face_spot(b, f)) {
                *at = in_design(&s.doc, b, spot.point);
                moved = true;
            }
        }
    }
    if moved && annotations.validate().is_ok() {
        s.doc_mut().annotations = annotations;
    }
}

/// A size may use either end of the same cylinder. Only use a closed circle shared
/// with a plane: a second curved neighbour would be another target on re-export.
fn rim(b: &ModelBody, face: usize) -> Option<usize> {
    let topology = b.body.topology();
    topology.face_edge_loops(face)?.into_iter().flatten().find_map(|(edge, _)| {
        let edge = edge as usize;
        let [first, second] = topology.edge_face_pair(edge)?;
        let other = if first as usize == face {
            second
        } else if second as usize == face {
            first
        } else {
            return None;
        };
        let [start, end] = topology.edge_vertices(edge)?;
        (start == end
            && matches!(b.body.edge_curve_kind(edge), EdgeCurveKind::Circle { .. })
            && matches!(face_surface(&b.body, other as usize), Some(FaceSurface::Plane { .. })))
        .then_some(edge)
    })
}

/// The reader has converted both nominal and deviations to mm. Do not repair an
/// inverted interval or drop part of a tolerance to make it fit the sketch.
fn size_tolerance(d: &PmiDimension) -> std::result::Result<Option<DimensionTolerance>, String> {
    let tolerance = match (&d.fit, d.deviations) {
        (None, None) => return Ok(None),
        (None, Some([upper, lower])) => DimensionTolerance::PlusMinus { plus: upper, minus: -lower },
        (Some(fit), None) => DimensionTolerance::Fit { fit: format!("{}{}", fit.deviation, fit.grade) },
        (Some(_), Some(_)) => return Err("it has both a fit and deviations".into()),
    };
    Ok(Some(tolerance))
}

/// Follow the file's one face through this import. Project as sketch.dimension does,
/// but check the persistent name against the exact rim before keeping the projection.
fn add_size(
    s: &mut Session,
    state: &ModelState,
    feature: u64,
    bodies: &[Option<String>],
    planes: &mut Vec<(u64, Plane, u64)>,
    d: &PmiDimension,
    spot: &mut impl FnMut(u64, [f64; 2]) -> [f64; 2],
) -> std::result::Result<u64, String> {
    let PmiMeasured::Size { size, items } = &d.measured else {
        return Err(match d.measured {
            PmiMeasured::PatternSize { .. } => "a size on a pattern is not brought in yet",
            PmiMeasured::Angle { .. } => "an angular location is not brought in yet",
            _ => "a distance is not brought in yet",
        }
        .into());
    };
    let [PmiItem::Face(f)] = items.as_slice() else {
        return Err(format!("its size is not on one face ({} items)", items.len()));
    };
    let role = match d.qualifier {
        None => DimensionRole::Normal,
        Some(PmiQualifier::Theoretical) => DimensionRole::Exact,
        Some(PmiQualifier::Auxiliary) => DimensionRole::Auxiliary,
    };
    let tolerance = size_tolerance(d)?;
    solidcraft_sketch::tolerance::check_annotation(role, tolerance.as_ref(), None, false)?;
    let name = bodies.get(f.body).and_then(Option::as_ref).ok_or("its body did not come in")?;
    let b = state.body(name).filter(|b| b.feature == feature).ok_or("its imported body is missing")?;
    let Some(FaceSurface::Cylinder { axis, radius, .. }) = face_surface(&b.body, f.face) else {
        return Err("its face is not a cylinder".into());
    };
    // Only roundoff in reading the two lengths is allowed, never the specified tolerance.
    const ROUNDING_MM: f64 = 1e-7;
    let (kind, factor) = match size {
        PmiSize::Diameter => ("diameter", 2.0),
        PmiSize::Radius => ("radius", 1.0),
    };
    let agrees = |r: f64| d.value.is_finite() && d.value > 0.0 && (factor * r - d.value).abs() <= ROUNDING_MM;
    if !agrees(radius) {
        return Err(format!("its nominal {kind} disagrees with the cylinder ({} mm)", factor * radius));
    }
    let faces = face_names(b);
    if faces.get(f.face).and_then(|face| annotated_face(b, face)) != Some(f.face) {
        return Err("its cylinder has no unique face name".into());
    }
    let edge = rim(b, f.face).ok_or("its cylinder has no whole circular rim beside a plane")?;
    let offset = s.doc.model_body_offset(b);
    let normal = offset.map_or(axis.vec(), |m| solidcraft_doc::apply_vector(m, axis.vec()));
    let on = Plane::from_normal(Vec3::ZERO, normal).ok_or("its cylinder has no axis")?;
    let component = s.doc.model_body_component(b);
    let id = plane_for(s, planes, component, on).map_err(|e| e.to_string())?;
    let annotation = s.doc.annotations.plane(id).ok_or("the plane is gone")?;
    if annotation.sketch.links.len() >= sketch_project::MAX_PROJECTED_ENTITIES {
        return Err("too many projections on its annotation plane".into());
    }
    let framed = sketch_project::state_for_sketch(s, &s.doc, id, state, &[name]).map_err(|e| e.to_string())?;
    let plane = s.doc.annotation_sketch_plane(&BTreeMap::new(), &framed, annotation).map_err(|e| e.to_string())?;
    let projected = project::project_edge_by_index(&framed, &plane, name, edge).map_err(|e| e.to_string())?;
    let saved = project::resolved_edge_name(&framed, &projected).ok_or("its rim has no persistent name")?;
    if saved.is_empty() || edge_named(b, &saved) != Some(edge) {
        return Err("the projected edge does not identify its rim uniquely".into());
    }
    let mut sketch = annotation.sketch.clone();
    let link = sketch.add_link(LinkKind::Project, projected.source, &projected.geom).map_err(|e| e.to_string())?;
    let stored = sketch.links.iter_mut().find(|l| l.id == link).ok_or("the projection is gone")?;
    stored.read_planes = project::unturned_planes(&s.doc, Some(id));
    stored.numbered_piece = project::names_numbered_piece(&saved);
    stored.edge_name = Some(saved);
    let curves = sketch.link_curves(&link);
    let [c] = curves.as_slice() else { return Err("its rim did not project to one curve".into()) };
    let Some(CurveKind::Circle { c: centre, r }) = sketch.curves.get(*c).map(|curve| &curve.kind) else {
        return Err("its rim did not project to a circle".into());
    };
    if !agrees(*r) {
        return Err(format!("its projected {kind} disagrees with its nominal value"));
    }
    let centre = sketch.point(*centre).ok_or("its centre is missing")?;
    let kind = match size {
        PmiSize::Diameter => ConstraintKind::Diameter { c: *c, value: d.value },
        PmiSize::Radius => ConstraintKind::Radius { c: *c, value: d.value },
    };
    let dimension = sketch.add_constraint(kind, None).map_err(|e| e.to_string())?;
    let constraint = sketch.constraints.iter_mut().find(|k| k.id == dimension).ok_or("the size is gone")?;
    constraint.driven = true;
    constraint.tolerance = tolerance;
    constraint.role = role;
    // Keep the link, size and any associated datum together or none of them.
    let mut probe = s.doc.annotations.clone();
    probe.plane_mut(id).ok_or("the plane is gone")?.sketch = sketch;
    if let Some(label) = &d.datum {
        if probe.datum_lettered(component, label).is_some() {
            return Err(format!("{} has a datum {label} already", component_words(s, component)));
        }
        let datum = ModelDatum {
            id: s.doc.next_item_id().map_err(|e| e.to_string())?,
            controls: ModelControls::Dimension { constraint: dimension },
            at: spot(component, [centre.x, centre.y]),
            letters: label.clone(),
        };
        probe.plane_mut(id).ok_or("the plane is gone")?.datums.push(datum);
    }
    probe.validate().map_err(|e| e.to_string())?;
    if d.datum.is_some() {
        s.doc_mut().allocate_id().map_err(|e| e.to_string())?;
    }
    s.doc_mut().annotations = probe;
    Ok(component)
}

/// Reuse this import's plane for the same component and reading direction.
fn plane_for(s: &mut Session, planes: &mut Vec<(u64, Plane, u64)>, component: u64, on: Plane) -> Result<u64> {
    if let Some((_, _, id)) = planes.iter().find(|(owner, p, _)| *owner == component && (p.normal() == on.normal() || p.normal() == -on.normal())) {
        return Ok(*id);
    }
    let id = s.doc.next_item_id()?;
    let mut probe = s.doc.annotations.clone();
    probe.planes.push(AnnotationPlane {
        id,
        component,
        name: "STEP PMI".into(),
        on: PlaneSource::Plane { plane: PlaneRef::Custom { plane: on } },
        sketch: solidcraft_sketch::Sketch::new(),
        frames: Vec::new(),
        datums: Vec::new(),
        hidden: false,
    });
    probe.validate().map_err(|e| EngineError::Other(e.to_string()))?;
    s.doc_mut().allocate_id()?;
    s.doc_mut().annotations = probe;
    planes.push((component, on, id));
    Ok(id)
}

fn add_datum(s: &mut Session, plane: u64, component: u64, letters: &str, on: On) -> Result<()> {
    if s.doc.annotations.datum_lettered(component, letters).is_some() {
        return Err(EngineError::Other(format!("{} has a datum {letters} already", component_words(s, component))));
    }
    let On { controls, at, .. } = on;
    let id = s.doc.next_item_id()?;
    let mut probe = s.doc.annotations.clone();
    probe.plane_mut(plane).ok_or_else(|| EngineError::Other("the plane is gone".into()))?.datums.push(ModelDatum {
        id,
        controls,
        at,
        letters: letters.to_owned(),
    });
    probe.validate().map_err(|e| EngineError::Other(e.to_string()))?;
    s.doc_mut().allocate_id()?;
    s.doc_mut().annotations = probe;
    Ok(())
}

type FrameParts = (ModelControls, [f64; 2], Characteristic, Zone, Vec<DatumReference>);

fn add_frame(
    s: &mut Session,
    plane: u64,
    standard: solidcraft_geom::gdt::Standard,
    (controls, at, characteristic, zone, datums): FrameParts,
) -> Result<()> {
    let id = s.doc.next_item_id()?;
    let frame = ModelFrame { id, controls, at, characteristic, zone, datums, filters: Vec::new(), checks: Vec::new() };
    frame.frame(standard).validate().map_err(|e| EngineError::Other(e.0.to_string()))?;
    let mut probe = s.doc.annotations.clone();
    probe.plane_mut(plane).ok_or_else(|| EngineError::Other("the plane is gone".into()))?.frames.push(frame);
    probe.validate().map_err(|e| EngineError::Other(e.to_string()))?;
    s.doc_mut().allocate_id()?;
    s.doc_mut().annotations = probe;
    Ok(())
}
