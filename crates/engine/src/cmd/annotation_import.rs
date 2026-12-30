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
//! The dimensioning standard the file names is kept with them as text, for the reader to see beside
//! the component's own, which an import never changes.
//!
//! They go on one new annotation plane square to the front view, each box beside the point its
//! leader ends at. Not brought in yet, each listed with why: dimensions (they are plane dimensions
//! on projected model edges), spherical zones, and frames on a datum that did not come in.

use solidcraft_doc::annotations::{MAX_SOURCE_STANDARD_CHARS, MAX_SOURCE_STANDARDS, ModelControls, ModelDatum, ModelFrame};
use solidcraft_doc::model_ref::{ModelEdge, ModelFace};
use solidcraft_doc::naming::{edge_names, face_names, face_spot};
use solidcraft_geom::PlaneGeom;
use solidcraft_geom::gdt::{Characteristic, DatumReference, MaterialModifier, Zone, ZoneShape};
use solidcraft_kernel::{PmiItem, PmiMaterial, PmiMeasured, PmiToleranceKind, PmiZone, StepImport};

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

/// Bring the PMI of `text`, the STEP file `import` was read from, in on the bodies of feature
/// `feature`: `bodies` names the model body each of the import's bodies became. Nothing is
/// refused: what cannot come in is listed in the reply.
pub(in crate::cmd) fn add_step_pmi(s: &mut Session, text: &str, import: &StepImport, feature: u64, bodies: &[String]) -> PmiRead {
    let mut out = PmiRead::default();
    let read = match solidcraft_kernel::step_read_pmi(text, &import.bodies) {
        Ok(read) => read,
        Err(e) => {
            out.not_read.push(e.to_string());
            return out;
        }
    };
    out.not_read = read.not_read;
    // As the design keeps them (`AnnotationPlane::source_standards`).
    out.standards = read.standards.iter().take(MAX_SOURCE_STANDARDS).map(|name| name.chars().take(MAX_SOURCE_STANDARD_CHARS).collect()).collect();
    let pmi = read.pmi;
    for d in &pmi.dimensions {
        let what = match &d.measured {
            PmiMeasured::Size { .. } | PmiMeasured::PatternSize { .. } => "a size",
            PmiMeasured::Distance { .. } => "a distance",
            PmiMeasured::Angle { .. } => "an angle",
        };
        out.not_read.push(format!("{what} of {:.6}: dimensions are not brought in yet", d.value));
    }
    // Sizes that establish a datum carry their datum.
    let sized_datums: Vec<(String, Vec<PmiItem>)> = pmi
        .dimensions
        .iter()
        .filter_map(|d| match (&d.datum, &d.measured) {
            (Some(label), PmiMeasured::Size { items, .. }) => Some((label.clone(), items.clone())),
            _ => None,
        })
        .collect();
    let datums: Vec<(String, Vec<PmiItem>)> = pmi.datums.iter().map(|d| (d.label.clone(), d.items.clone())).chain(sized_datums).collect();
    if datums.is_empty() && pmi.tolerances.is_empty() {
        return out;
    }
    let Some(on) = super::view_plane("front") else { return out };
    let plane_id = match s.doc_mut().allocate_id() {
        Ok(id) => id,
        Err(e) => {
            out.not_read.push(format!("no annotation plane could be made: {e}"));
            return out;
        }
    };
    let plane = solidcraft_doc::annotations::AnnotationPlane {
        id: plane_id,
        component: 0,
        name: "STEP PMI".into(),
        on: solidcraft_doc::annotations::PlaneSource::Plane { plane: solidcraft_doc::PlaneRef::Custom { plane: on } },
        sketch: solidcraft_sketch::Sketch::new(),
        frames: Vec::new(),
        datums: Vec::new(),
        hidden: false,
        source_standards: Some(out.standards.clone()),
    };
    s.doc_mut().annotations.planes.push(plane);
    out.plane = Some(plane_id);

    let state = s.model.state();
    // The model reference and leader point of a face or an edge of the import.
    let controls = |item: &PmiItem| -> std::result::Result<(ModelControls, [f64; 2]), String> {
        let (body, which) = match item {
            PmiItem::Face(f) => (f.body, f.face),
            PmiItem::Edge(e) => (e.body, e.edge),
            PmiItem::Vertex(_) | PmiItem::Centre(_) => return Err("it is on a vertex or a centre".into()),
        };
        let name = bodies.get(body).ok_or("its body did not come in")?;
        let b = state.bodies.iter().find(|b| b.feature == feature && &b.name == name).ok_or_else(|| format!("body `{name}` is not in the model"))?;
        match item {
            PmiItem::Face(_) => {
                let face = face_names(b).get(which).filter(|n| !n.is_empty()).cloned().ok_or("its face has no name")?;
                let at = face_spot(b, which).ok_or("its face has no surface")?.point;
                let local = on.to_local(at);
                Ok((
                    ModelControls::Face { face: ModelFace { body: name.clone(), origin_feature: feature, name: face, path: Vec::new() }, at },
                    [local.x, local.y],
                ))
            }
            _ => {
                let edge = edge_names(b).get(which).filter(|n| !n.is_empty()).cloned().ok_or("its edge has no name")?;
                // The box goes beside the edge's start vertex.
                let start = b.body.topology().edge_vertices(which).and_then(|[v, _]| b.body.vertex_point(v as usize));
                let local = start.map(|p| on.to_local(p)).map_or([0.0, 0.0], |p| [p.x, p.y]);
                Ok((
                    ModelControls::Edge {
                        edge: ModelEdge { body: name.clone(), origin_feature: feature, name: edge, path: Vec::new() },
                        along: None,
                    },
                    local,
                ))
            }
        }
    };
    let mut placed: Vec<[f64; 2]> = Vec::new();
    // Beside its leader's end, above any box already there.
    let mut spot = |near: [f64; 2]| -> [f64; 2] {
        let mut at = [near[0] + STACK, near[1] + STACK];
        while placed.iter().any(|p| (p[0] - at[0]).abs() < STACK * 4.0 && (p[1] - at[1]).abs() < STACK) {
            at[1] += STACK;
        }
        placed.push(at);
        at
    };

    let mut new_datums = Vec::new();
    for (label, items) in &datums {
        let Some(first) = items.first() else { continue };
        if items.len() > 1 {
            out.not_read
                .push(format!("datum {label}: it is on its first face or edge; {} more of its faces or edges were not brought in", items.len() - 1));
        }
        match controls(first) {
            Ok((c, near)) => new_datums.push((label.clone(), c, spot(near))),
            Err(why) => out.not_read.push(format!("datum {label}: {why}")),
        }
    }
    let mut new_frames = Vec::new();
    for t in &pmi.tolerances {
        let what = format!("tolerance `{}`", t.name);
        if t.zone == PmiZone::SphericalDiameter {
            out.not_read.push(format!("{what}: a spherical zone (S⌀) is not brought in yet"));
            continue;
        }
        let Some(first) = t.items.first() else { continue };
        if t.items.len() > 1 {
            out.not_read
                .push(format!("{what}: it is on its first face or edge; {} more of its faces or edges were not brought in", t.items.len() - 1));
        }
        match controls(first) {
            Ok((c, near)) => new_frames.push((t, c, spot(near))),
            Err(why) => out.not_read.push(format!("{what}: {why}")),
        }
    }

    for (letters, controls, at) in new_datums {
        match add_datum(s, plane_id, letters.clone(), controls, at) {
            Ok(()) => out.datums += 1,
            Err(e) => out.not_read.push(format!("datum {letters}: {e}")),
        }
    }
    let standard = standard_of(s, 0);
    for (t, controls, at) in new_frames {
        let datums: Vec<DatumReference> =
            t.datums.iter().map(|d| DatumReference { identifier: d.label.clone(), material: material(d.material) }).collect();
        if let Some(missing) = datums.iter().find(|d| s.doc.annotations.datum_lettered(0, &d.identifier).is_none()) {
            out.not_read.push(format!("tolerance `{}`: its datum {} did not come in", t.name, missing.identifier));
            continue;
        }
        let zone = Zone {
            value_mm: t.value_mm,
            shape: if t.zone == PmiZone::Diameter { ZoneShape::Diameter } else { ZoneShape::Width },
            material: material(t.material),
            projected_height_mm: None,
        };
        let added = add_frame(s, plane_id, standard, (controls, at, characteristic(t.kind), zone, datums));
        match added {
            Ok(()) => out.tolerances += 1,
            Err(e) => out.not_read.push(format!("tolerance `{}`: {e}", t.name)),
        }
    }
    out
}

fn add_datum(s: &mut Session, plane: u64, letters: String, controls: ModelControls, at: [f64; 2]) -> Result<()> {
    if s.doc.annotations.datum_lettered(0, &letters).is_some() {
        return Err(EngineError::Other(format!("datum {letters} is already in the design")));
    }
    let id = s.doc.next_item_id()?;
    let mut probe = s.doc.annotations.clone();
    probe.plane_mut(plane).ok_or_else(|| EngineError::Other("the plane is gone".into()))?.datums.push(ModelDatum { id, controls, at, letters });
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
    let frame = ModelFrame { id, controls, at, characteristic, zone, datums };
    frame.frame(standard).validate().map_err(|e| EngineError::Other(e.0.to_string()))?;
    let mut probe = s.doc.annotations.clone();
    probe.plane_mut(plane).ok_or_else(|| EngineError::Other("the plane is gone".into()))?.frames.push(frame);
    probe.validate().map_err(|e| EngineError::Other(e.to_string()))?;
    s.doc_mut().allocate_id()?;
    s.doc_mut().annotations = probe;
    Ok(())
}
