//! Model annotations (RFC 0025) as AP242 semantic PMI for a flat STEP export: which datum and
//! which frame becomes which record. The kernel's STEP writer writes the entities
//! (`solidcraft_kernel::step_export_bodies_with_pmi`).
//!
//! - A datum on a face, or on a Ø or R dimension's cylinder, cone or sphere, becomes a datum
//!   feature and its datum.
//! - A frame becomes the geometric tolerance of its characteristic on the same faces, with its
//!   datums as a datum system, Ⓜ and Ⓛ as modifiers, and a Ø or SØ zone as its zone form.
//! - Not written yet, each listed with why: anything on an edge, a frame on a dimension that is
//!   not a Ø or R of a model circle, a projected zone, annotations on parts placed in an assembly,
//!   frames naming a datum that is not written, and frames the standard's grammar refuses.
//!   Dimensions themselves come with the next slice.

use solidcraft_doc::ModelBody;
use solidcraft_doc::annotations::{AnnotationPlane, Annotations, ModelControls, annotated_face};
use solidcraft_doc::model_ref::ModelFace;
use solidcraft_geom::gdt::{Characteristic, MaterialModifier, ZoneShape};
use solidcraft_kernel::{FaceSurface, PmiDatum, PmiDatumRef, PmiFace, PmiMaterial, PmiTolerance, PmiToleranceKind, PmiZone, StepPmi};
use solidcraft_sketch::{ConstraintKind, LinkSource};

/// How far a Ø or R dimension's saved model point may lie off its face and still find it, mm.
const ON_FACE: f64 = 1e-4;

/// What a STEP export with PMI wrote, and what it could not.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct PmiReport {
    /// Datums written.
    pub datums: usize,
    /// Geometric tolerances written.
    pub tolerances: usize,
    /// One line for each datum or frame not written, with why.
    pub not_written: Vec<String>,
}

fn material(m: Option<MaterialModifier>) -> Option<PmiMaterial> {
    m.map(|m| match m {
        MaterialModifier::Maximum => PmiMaterial::Maximum,
        MaterialModifier::Least => PmiMaterial::Least,
    })
}

/// The tolerance entity for `c`. ISO's ◎ on a derived axis (a frame on a size dimension) is
/// coaxiality; on anything else, concentricity.
fn kind(c: Characteristic, on_size: bool) -> PmiToleranceKind {
    match c {
        Characteristic::Straightness => PmiToleranceKind::Straightness,
        Characteristic::Flatness => PmiToleranceKind::Flatness,
        Characteristic::Roundness => PmiToleranceKind::Roundness,
        Characteristic::Cylindricity => PmiToleranceKind::Cylindricity,
        Characteristic::LineProfile => PmiToleranceKind::LineProfile,
        Characteristic::SurfaceProfile => PmiToleranceKind::SurfaceProfile,
        Characteristic::Parallelism => PmiToleranceKind::Parallelism,
        Characteristic::Perpendicularity => PmiToleranceKind::Perpendicularity,
        Characteristic::Angularity => PmiToleranceKind::Angularity,
        Characteristic::Position => PmiToleranceKind::Position,
        Characteristic::Concentricity if on_size => PmiToleranceKind::Coaxiality,
        Characteristic::Concentricity => PmiToleranceKind::Concentricity,
        Characteristic::Symmetry => PmiToleranceKind::Symmetry,
        Characteristic::CircularRunout => PmiToleranceKind::CircularRunout,
        Characteristic::TotalRunout => PmiToleranceKind::TotalRunout,
    }
}

/// The export's body and face that `face` names.
fn face_of(bodies: &[&ModelBody], face: &ModelFace) -> Result<PmiFace, String> {
    if !face.path.is_empty() {
        return Err("it is on a part placed in an assembly; a flat export writes PMI for the design's own bodies".into());
    }
    let (index, b) = bodies
        .iter()
        .enumerate()
        .find(|(_, b)| b.name == face.body && b.feature == face.origin_feature)
        .ok_or_else(|| format!("body `{}` is not in the export", face.body))?;
    let found = annotated_face(b, &face.name).ok_or_else(|| format!("face `{}` is not found as one face", face.name))?;
    Ok(PmiFace { body: index, face: found })
}

/// The faces of the feature of size a Ø or R dimension on `plane` measures: the faces of the
/// linked body that are not planes, found by the persistent names the projected circle keeps (an
/// edge's name is its faces' names), else through the model point it was projected from.
fn size_faces(bodies: &[&ModelBody], plane: &AnnotationPlane, constraint: &str) -> Result<Vec<PmiFace>, String> {
    let sketch = &plane.sketch;
    let c = sketch.constraints.iter().find(|c| c.id == constraint).ok_or_else(|| format!("its dimension `{constraint}` is gone"))?;
    let (ConstraintKind::Diameter { c: curve, .. } | ConstraintKind::Radius { c: curve, .. }) = c.kind else {
        return Err("its dimension is not a Ø or R; other sizes are not written yet".into());
    };
    let link = sketch.curves.get(curve).and_then(|x| x.link.as_deref()).and_then(|id| sketch.links.iter().find(|l| l.id == id));
    let Some(link) = link else { return Err("its dimension's circle is not projected from the model".into()) };
    let (LinkSource::Edge { body, at } | LinkSource::Face { body, at }) = &link.source else {
        return Err("its dimension's circle is not projected from a model edge or face".into());
    };
    let (index, b) = bodies.iter().enumerate().find(|(_, b)| b.name == *body).ok_or_else(|| format!("body `{body}` is not in the export"))?;
    let name = match &link.source {
        LinkSource::Face { .. } => link.face_name.clone(),
        _ => link.edge_name.clone().or_else(|| link.curve_edges.first().cloned()),
    };
    // An edge's name is its faces' names, sorted and joined by `|`, `~n` numbering its pieces.
    let named: Vec<usize> = name
        .iter()
        .flat_map(|n| n.split('~').next().unwrap_or_default().split('|').map(str::to_owned).collect::<Vec<_>>())
        .filter_map(|n| annotated_face(b, &n))
        .collect();
    let candidates: Vec<usize> = if named.is_empty() {
        (0..b.body.face_count()).filter(|f| b.body.point_lies_on_face(*f, *at, ON_FACE).ok().flatten().is_some()).collect()
    } else {
        named
    };
    let mut faces: Vec<PmiFace> = candidates
        .iter()
        .filter(|f| !matches!(solidcraft_kernel::face_surface(&b.body, **f), Some(FaceSurface::Plane { .. })))
        .map(|face| PmiFace { body: index, face: *face })
        .collect();
    faces.sort();
    faces.dedup();
    if faces.is_empty() {
        let on = name.map_or_else(|| "at its saved point".to_owned(), |n| format!("on edge `{n}`"));
        return Err(format!("no curved face of `{body}` is found {on} where its dimension measures"));
    }
    Ok(faces)
}

fn faces(bodies: &[&ModelBody], plane: &AnnotationPlane, controls: &ModelControls) -> Result<Vec<PmiFace>, String> {
    match controls {
        ModelControls::Face { face, .. } => face_of(bodies, face).map(|f| vec![f]),
        ModelControls::Edge { .. } => Err("it is on an edge; PMI on edges is not written yet".into()),
        ModelControls::Dimension { constraint } => size_faces(bodies, plane, constraint),
    }
}

/// The PMI for `annotations` on the export's `bodies` (in export order), and the report of what
/// it leaves out.
pub(crate) fn step_pmi(annotations: &Annotations, units: &str, bodies: &[&ModelBody]) -> (StepPmi, PmiReport) {
    let mut pmi = StepPmi::default();
    let mut report = PmiReport::default();
    for plane in &annotations.planes {
        for d in &plane.datums {
            if pmi.datums.iter().any(|w| w.label == d.letters) {
                report.not_written.push(format!("datum {} on {}: another datum {} is written already", d.letters, plane.name, d.letters));
                continue;
            }
            match faces(bodies, plane, &d.controls) {
                Ok(faces) => pmi.datums.push(PmiDatum { label: d.letters.clone(), faces }),
                Err(why) => report.not_written.push(format!("datum {} on {}: {why}", d.letters, plane.name)),
            }
        }
    }
    for plane in &annotations.planes {
        let standard = annotations.standard_in_use(plane.component, units);
        for f in &plane.frames {
            let what = format!("{} frame {} on {}", f.characteristic.text(), f.id, plane.name);
            let written = (|| {
                f.frame(standard).validate().map_err(|e| e.to_string())?;
                if f.zone.projected_height_mm.is_some() {
                    return Err("a projected zone is not written yet".to_owned());
                }
                if let Some(missing) = f.datums.iter().find(|r| !pmi.datums.iter().any(|d| d.label == r.identifier)) {
                    return Err(format!("it names datum {}, which is not written", missing.identifier));
                }
                let faces = faces(bodies, plane, &f.controls)?;
                let on_size = matches!(f.controls, ModelControls::Dimension { .. });
                Ok(PmiTolerance {
                    kind: kind(f.characteristic, on_size),
                    name: f.id.to_string(),
                    value_mm: f.zone.value_mm,
                    zone: match f.zone.shape {
                        ZoneShape::Width => PmiZone::Width,
                        ZoneShape::Diameter => PmiZone::Diameter,
                        ZoneShape::SphericalDiameter => PmiZone::SphericalDiameter,
                    },
                    material: material(f.zone.material),
                    datums: f.datums.iter().map(|r| PmiDatumRef { label: r.identifier.clone(), material: material(r.material) }).collect(),
                    faces,
                })
            })();
            match written {
                Ok(t) => pmi.tolerances.push(t),
                Err(why) => report.not_written.push(format!("{what}: {why}")),
            }
        }
    }
    report.datums = pmi.datums.len();
    report.tolerances = pmi.tolerances.len();
    (pmi, report)
}
