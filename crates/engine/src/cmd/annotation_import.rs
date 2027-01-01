//! RFC 0025 S4: a STEP file's AP242 semantic PMI as model annotations, on the bodies its import
//! made (`file.insert_step` with `pmi: true`). The kernel reads the records
//! ([`solidcraft_kernel::step_read_pmi`]); this decides what each becomes:
//!
//! - a datum feature on faces or edges: a datum with its letters, on its first face or edge (the
//!   others are listed);
//! - a geometric tolerance: a feature control frame of its characteristic on its first face or
//!   edge (the others are listed), with its zone, Ⓜ or Ⓛ and its datums in order;
//! - a size that establishes a datum: that datum, on the size's face.
//!
//! Each goes on the component of the body it is on (RFC 0025, 12.1: a part's datums mean that part),
//! on one new annotation plane of that component square to its front view, its box beside the point
//! its leader ends at. Not brought in yet, each listed with why: dimensions (they are plane
//! dimensions on projected model edges), spherical zones, and frames on a datum that did not come
//! in or is on another component.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_doc::annotations::{AnnotationPlane, ModelControls, ModelDatum, ModelFrame, PlaneSource, annotated_face};
use solidcraft_doc::model_ref::{ModelEdge, ModelFace};
use solidcraft_doc::naming::{edge_names, face_names, face_spot};
use solidcraft_doc::{Document, ModelBody, PlaneRef};
use solidcraft_geom::PlaneGeom;
use solidcraft_geom::gdt::{Characteristic, CommonDatum, DatumReference, MaterialModifier, Zone, ZoneShape};
use solidcraft_kernel::api::record::{Plane, Vec3};
use solidcraft_kernel::{PmiDatumRef, PmiItem, PmiMaterial, PmiMeasured, PmiToleranceKind, PmiZone, StepImport};

use super::standard_of;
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

/// A tolerance's datum compartment as a frame names it.
fn datum_reference(d: &PmiDatumRef) -> DatumReference {
    let common = d.common.iter().map(|(label, m)| CommonDatum { identifier: label.clone(), material: material(*m) }).collect();
    DatumReference { identifier: d.label.clone(), material: material(d.material), common }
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
    for d in &pmi.dimensions {
        let what = match &d.measured {
            PmiMeasured::Size { .. } | PmiMeasured::PatternSize { .. } => "a size",
            PmiMeasured::Distance { .. } => "a distance",
            PmiMeasured::Angle { .. } => "an angle",
        };
        out.not_read.push(format!("{what} of {:.6}: dimensions are not brought in yet", d.value));
    }
    // Sizes that establish a datum carry their datum.
    let sized_datums = pmi.dimensions.iter().zip(&ids.dimensions).filter_map(|(d, id)| match (&d.datum, &d.measured) {
        (Some(label), PmiMeasured::Size { items, .. }) => Some((*id, label.as_str(), items.as_slice())),
        _ => None,
    });
    // Each with the file's `DATUM` it establishes: two parts may each have a datum A.
    let datums: Vec<(Option<u64>, &str, &[PmiItem])> =
        pmi.datums.iter().zip(&ids.datums).map(|(d, id)| (*id, d.label.as_str(), d.items.as_slice())).chain(sized_datums).collect();
    if datums.is_empty() && pmi.tolerances.is_empty() {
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
    for (id, label, items) in &datums {
        let items = built_items(items, bodies);
        let Some(first) = items.first() else { continue };
        if items.len() > 1 {
            out.not_read
                .push(format!("datum {label}: it is on its first face or edge; {} more of its faces or edges were not brought in", items.len() - 1));
        }
        match controls(first) {
            Ok((component, controls, near)) => new_datums.push((*id, *label, On { component, controls, at: spot(component, near) })),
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
        let Some(first) = items.first() else { continue };
        if items.len() > 1 {
            out.not_read.push(format!("{what}: it is on its first face or edge; {} more of its faces or edges were not brought in", items.len() - 1));
        }
        match controls(first) {
            Ok((component, controls, near)) => new_frames.push((t, named, On { component, controls, at: spot(component, near) })),
            Err(why) => out.not_read.push(format!("{what}: {why}")),
        }
    }

    // The plane made on each component that has something to go on it.
    let mut planes: BTreeMap<u64, u64> = BTreeMap::new();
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
    for (t, named, on_body) in new_frames {
        let component = on_body.component;
        let datums: Vec<DatumReference> = t.datums.iter().map(datum_reference).collect();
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
        let labels = t.datums.iter().flat_map(|d| d.members().map(|(label, _)| label));
        if let Some((missing, id)) = labels.zip(named).find(|(label, id)| !here(label, **id)) {
            let why = match came_in.iter().find(|(datum, _)| datum == id) {
                Some((_, other)) => format!(
                    "its datum {missing} is on {} and it is on {}: a tolerance names datums of its own component",
                    component_words(s, *other),
                    component_words(s, component)
                ),
                None => format!("its datum {missing} did not come in"),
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
    // A plane whose only datum or frame was refused goes again.
    let made: BTreeSet<u64> = planes.into_values().collect();
    let empty = |p: &AnnotationPlane| made.contains(&p.id) && p.datums.is_empty() && p.frames.is_empty();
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

/// The plane of `planes` (component → plane) for `component`, made, `on` in the component's frame,
/// the first time it is asked for.
fn plane_for(s: &mut Session, planes: &mut BTreeMap<u64, u64>, component: u64, on: Plane) -> Result<u64> {
    if let Some(plane) = planes.get(&component) {
        return Ok(*plane);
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
    planes.insert(component, id);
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
