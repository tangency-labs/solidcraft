//! The holes an imported STEP file describes (`ImportHoles` of kernel-api, kept in the import's
//! report), found again on the bodies the design has now: the `file_holes` of an import's reply and
//! of `inspect.holes`. The sizes are the file's own words; what the design did to the body since
//! is only said, never worked into them.

use std::collections::HashMap;

use solidcraft_doc::ModelBody;
use solidcraft_kernel::api::import::BodyHoles;
use solidcraft_kernel::api::record::step::holes::{HoleBottom, HoleCone, HoleFindingKind, HoleSize, HoleStep, HoleTaper, HoleTolerance, StatedHole};
use solidcraft_kernel::{FaceSource, FaceSurface, affine};

use crate::Session;
use crate::schema::holes::{BodyFileHoles, FileHole, FileHoles, StatedBottom, StatedCone, StatedFinding, StatedStep, StatedTaper, StatedTolerance};

/// Most holes one reply lists.
const MAX_HOLES: usize = 200_000;
/// A stated axis and a cylinder's are the same when they are this near (mm) and as good as
/// parallel.
const ON_AXIS_MM: f64 = 1e-3;
const PARALLEL: f64 = 1.0 - 1e-7;

/// An import whose file describes holes.
struct Import<'a> {
    /// The entry of each body, by the name the design gives it.
    by_name: HashMap<&'a str, &'a BodyHoles>,
    /// The entries of each solid of the file: one for each place the file has it at.
    by_item: HashMap<u64, Vec<&'a BodyHoles>>,
}

/// The holes imported files describe on `bodies`, each body called what `name` calls it; `None`
/// when there is nothing to say of any. `feature`: one import only, else all of the design's.
/// `whole`: `bodies` are all there are, so what the files say beyond them is said too.
pub(super) fn file_holes<'a>(
    s: &Session,
    bodies: impl Iterator<Item = &'a ModelBody>,
    name: fn(&ModelBody) -> &str,
    feature: Option<u64>,
    whole: bool,
) -> Option<FileHoles> {
    let mut imports: HashMap<u64, Import> = HashMap::new();
    let mut out = FileHoles::default();
    for f in s.doc.features.iter().filter(|f| feature.is_none_or(|id| f.id == id)) {
        let Some(result) = s.model.result(f.id) else { continue };
        let Some(holes) = result.import_report.as_ref().map(|r| &r.holes).filter(|h| !h.is_empty()) else { continue };
        // The names its bodies have, by their index in the file.
        let made: Vec<&str> = result.state.bodies.iter().filter(|b| b.feature == f.id).map(|b| b.name.as_str()).collect();
        let names: HashMap<usize, &str> = f.body_name_slots(made.len()).into_iter().zip(made).collect();
        let mut import = Import { by_name: HashMap::new(), by_item: HashMap::new() };
        for entry in &holes.bodies {
            import.by_item.entry(entry.item).or_default().push(entry);
            if let Some(name) = names.get(&entry.index) {
                import.by_name.insert(name, entry);
            }
        }
        imports.insert(f.id, import);
        if whole {
            out.not_read.extend(holes.not_read.iter().cloned());
        }
    }
    if imports.is_empty() {
        return None;
    }
    let mut listed = 0;
    for body in bodies {
        let holes = body_holes(body, &imports);
        if holes.is_empty() {
            continue;
        }
        listed += holes.len();
        if listed > MAX_HOLES {
            out.not_read.push(format!("the holes of `{}` and the bodies after it: there are over {MAX_HOLES}", name(body)));
            break;
        }
        out.bodies.push(BodyFileHoles { body: name(body).to_string(), source: "file".into(), holes });
    }
    out.says_something().then_some(out)
}

/// The holes files describe on `body`: those of its own entry, and those of any other solid some
/// of its faces come from (a body joined to it, or the one it was split off).
fn body_holes(body: &ModelBody, imports: &HashMap<u64, Import>) -> Vec<FileHole> {
    // The faces it has of each imported solid: the import, the solid, the file's face.
    let mut faces: HashMap<(u64, u64), HashMap<u64, Vec<usize>>> = HashMap::new();
    for (i, source) in body.body.face_sources().unwrap_or_default().iter().enumerate() {
        if let Some(FaceSource::Imported { item, face, producer: Some(import), .. }) = source
            && imports.contains_key(import)
        {
            faces.entry((*import, *item)).or_default().entry(*face).or_default().push(i);
        }
    }
    let mut solids: Vec<(u64, u64)> = faces.keys().copied().collect();
    solids.sort_unstable();
    let mut out = Vec::new();
    // Its own entry, whether or not a face of it is left.
    let own = imports.get(&body.feature).and_then(|i| i.by_name.get(body.definition_name())).map(|entry| (body.feature, *entry));
    if let Some((import, entry)) = own {
        let found = faces.get(&(import, entry.item));
        out.extend(entry.holes.iter().map(|hole| on_body(body, hole, found)));
    }
    for (import, item) in solids {
        if own.is_some_and(|(id, entry)| (id, entry.item) == (import, item)) {
            continue;
        }
        let (Some(import), Some(found)) = (imports.get(&import), faces.get(&(import, item))) else { continue };
        let split_from = body.split_from.as_deref().and_then(|name| import.by_name.get(name)).filter(|entry| entry.item == item);
        let Some(entry) = split_from.or_else(|| import.by_item.get(&item)?.first()) else { continue };
        let here = entry.holes.iter().filter(|hole| hole.faces.iter().any(|f| found.contains_key(f)));
        out.extend(here.map(|hole| on_body(body, hole, Some(found))));
    }
    out
}

/// `hole` on `body`, which has `found` of its solid's faces.
fn on_body(body: &ModelBody, hole: &StatedHole, found: Option<&HashMap<u64, Vec<usize>>>) -> FileHole {
    let mut faces: Vec<usize> = hole.faces.iter().filter_map(|f| found?.get(f)).flatten().copied().collect();
    faces.sort_unstable();
    let mut findings: Vec<StatedFinding> = hole.findings.iter().map(|f| finding(f.kind, f.detail.clone())).collect();
    let said = |kind| hole.findings.iter().any(|f| f.kind == kind);
    if faces.is_empty() && !hole.faces.is_empty() {
        findings.push(finding(
            HoleFindingKind::FaceGone,
            "none of the faces the file gives it is on the body: an edit cut the hole away or made its faces anew".into(),
        ));
    }
    let walls: Vec<([f64; 3], [f64; 3], f64)> = faces
        .iter()
        .filter_map(|face| match solidcraft_kernel::face_surface(&body.body, *face)? {
            FaceSurface::Cylinder { origin, axis, radius } => {
                let axis = axis.vec();
                Some(([origin.x, origin.y, origin.z], [axis.x, axis.y, axis.z], 2.0 * radius))
            }
            _ => None,
        })
        .collect();
    // What the file has wrong itself, the reader has said.
    if !said(HoleFindingKind::DiameterDiffers) && !said(HoleFindingKind::ScaledPart) && hole.diameters().next().is_some() {
        let changed = walls.iter().find(|(_, _, d)| !hole.diameters().any(|s| s.allows(*d)));
        if let Some((_, _, d)) = changed {
            let detail = format!("its cylinder on the body is {} mm wide, which the file states nowhere", round(*d));
            findings.push(finding(HoleFindingKind::DiameterDiffers, detail));
        }
    }
    let frame = body.support_frame();
    let mut place = hole.placement.and_then(|p| {
        let end = affine::translated_point(p.point, p.axis);
        let (point, end) = (affine::apply_point(&frame, p.point), affine::apply_point(&frame, end));
        let along = [end[0] - point[0], end[1] - point[1], end[2] - point[2]];
        Some((point, affine::directed_unit(along)?))
    });
    if let Some((point, axis)) = place {
        let on_axis = |(at, dir, _): &([f64; 3], [f64; 3], f64)| {
            affine::distance_along([0.0; 3], *dir, axis).abs() >= PARALLEL && solidcraft_kernel::distance_to_line(*at, *dir, point) <= ON_AXIS_MM
        };
        if !walls.is_empty() && !walls.iter().any(on_axis) {
            let [x, y, z] = point.map(round);
            let detail = format!("none of its cylinders on the body is on the axis the file states, through ({x}, {y}, {z})");
            findings.push(finding(HoleFindingKind::PositionDiffers, detail));
            place = None;
        }
    }
    let (diameter, diameter_tolerance) = length(hole.diameter.as_ref());
    let (depth, depth_tolerance) = length(hole.depth.as_ref());
    FileHole {
        id: hole.id,
        name: hole.name.clone(),
        kind: word(&hole.kind),
        record: hole.record.clone(),
        center: place.map(|(point, _)| point.map(round)),
        axis: place.map(|(_, axis)| axis.map(round)),
        diameter,
        diameter_tolerance,
        depth,
        depth_tolerance,
        through: hole.through,
        bottom: hole.bottom.as_ref().map(bottom),
        steps: hole.steps.iter().map(step).collect(),
        cone: hole.cone.as_ref().map(cone),
        taper: hole.taper.as_ref().map(taper),
        faces,
        findings,
    }
}

fn step(s: &HoleStep) -> StatedStep {
    let (diameter, diameter_tolerance) = length(s.diameter.as_ref());
    let (depth, depth_tolerance) = length(s.depth.as_ref());
    let (spotface_radius, spotface_radius_tolerance) = length(s.spotface_radius.as_ref());
    StatedStep { diameter, diameter_tolerance, depth, depth_tolerance, spotface_radius, spotface_radius_tolerance }
}

fn cone(c: &HoleCone) -> StatedCone {
    let (diameter, diameter_tolerance) = length(c.diameter.as_ref());
    let (angle_deg, angle_tolerance) = stated(c.angle.as_ref(), degrees);
    let (depth, depth_tolerance) = length(c.depth.as_ref());
    StatedCone { diameter, diameter_tolerance, angle_deg, angle_tolerance, depth, depth_tolerance, taper: c.taper.as_ref().map(taper) }
}

fn taper(t: &HoleTaper) -> StatedTaper {
    StatedTaper { angle_deg: t.angle.map(degrees), final_diameter: t.final_diameter.map(round) }
}

fn bottom(b: &HoleBottom) -> StatedBottom {
    StatedBottom {
        kind: word(&b.kind),
        radius: b.radius.map(round),
        final_diameter: b.final_diameter.map(round),
        taper_angle_deg: b.taper_angle.map(degrees),
        tip_angle_deg: b.tip_angle.map(degrees),
        tip_radius: b.tip_radius.map(round),
    }
}

fn length(size: Option<&HoleSize>) -> (Option<f64>, Option<StatedTolerance>) {
    stated(size, round)
}

/// A size and its tolerance, each value as `shown` gives it.
fn stated(size: Option<&HoleSize>, shown: fn(f64) -> f64) -> (Option<f64>, Option<StatedTolerance>) {
    let tolerance = size.and_then(|s| s.tolerance.as_ref()).map(|t| match t {
        HoleTolerance::Deviations { lower, upper } => {
            StatedTolerance { lower: Some(shown(*lower)), upper: Some(shown(*upper)), fit: None, fit_source: None }
        }
        HoleTolerance::Fit { form, grade, source, .. } => StatedTolerance {
            lower: None,
            upper: None,
            fit: Some(format!("{form}{grade}")),
            fit_source: Some(source.clone()).filter(|s| !s.trim().is_empty()),
        },
    });
    (size.map(|s| shown(s.value)), tolerance)
}

fn finding(kind: HoleFindingKind, detail: String) -> StatedFinding {
    StatedFinding { kind: word(&kind), detail }
}

/// The word a kind is saved as.
fn word(kind: &impl serde::Serialize) -> String {
    serde_json::to_value(kind).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

fn round(x: f64) -> f64 {
    super::holes::round(x)
}

fn degrees(radians: f64) -> f64 {
    round(radians.to_degrees())
}
