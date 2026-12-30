//! What a design's tolerances say twice or for nothing (#36558): two frames of which one decides, a
//! dimension with a tolerance of its own where a position already holds the place, and a datum no frame
//! names. `annotation.check` and `drawing.check` list it as `advisories`, apart from their findings:
//! nothing here is wrong, no standard refuses it, and a person may well mean it.
//!
//! Each is told by the exact face or edge and never by a number: a rule is silent where the model
//! doesn't say that two annotations are of one feature, or that two zones lie one way.

use std::collections::BTreeMap;

use solidcraft_doc::annotations::FlatnessFilter;
use solidcraft_doc::drawing::dimension::{ReferencePart, ReferenceShape, Status};
use solidcraft_geom::gdt::{Characteristic, DatumReference, Zone, ZoneShape};

use super::annotation::{plane_now, reference_status, standard_of};
use super::annotation_rules::{Datum, Element, Shape, datums_of, element, ends_of, named};
use crate::Session;
use crate::schema::annotation::{AdvisoryKind, AdvisoryResult, CheckedRecord};

/// A frame that is found and that its standard can write, with what it is on: one of its component's,
/// or of its drawing's.
pub(super) struct Requirement<'a> {
    pub frame: u64,
    /// The plane or the view it is read on.
    pub host: u64,
    pub characteristic: Characteristic,
    pub zone: &'a Zone,
    pub references: &'a [DatumReference],
    pub filters: &'a [FlatnessFilter],
    pub on: Element,
    /// The datum features it names.
    pub datums: Vec<Datum>,
    /// Its id and its text, for a message.
    pub name: String,
}

/// Which way a frame's zone lies.
#[derive(PartialEq)]
enum Way {
    /// As the feature itself has it, wherever the frame is read.
    OfFeature,
    /// Along the lines its plane or view shows.
    OfHost,
    /// As its leader or a dimension beside it says, which isn't read here.
    Untold,
}

impl Requirement<'_> {
    fn way(&self) -> Way {
        use Characteristic::*;
        match (self.characteristic, self.zone.shape, self.on.shape) {
            (_, ZoneShape::Diameter | ZoneShape::SphericalDiameter, _)
            | (Flatness | Roundness | Cylindricity | SurfaceProfile | CircularRunout | TotalRunout, ..)
            | (Straightness, _, Shape::Model(ReferenceShape::CylinderFace(_) | ReferenceShape::ConeFace(_))) => Way::OfFeature,
            (Straightness | LineProfile, _, Shape::Model(_)) => Way::OfHost,
            // Between two planes along the face, or on both sides of the middle plane.
            (Straightness | LineProfile, ..) => Way::Untold,
            (_, _, Shape::Model(ReferenceShape::FlatFace(_)) | Shape::Width(_)) => Way::OfFeature,
            _ => Way::Untold,
        }
    }

    /// Whether `other` asks the same as this one, whatever its value: the same type of the same feature,
    /// from the same datums in one order, with the same additions, and with zones that lie one way.
    fn asks_as(&self, other: &Requirement) -> bool {
        let way = self.way();
        self.characteristic == other.characteristic
            && self.zone.shape == other.zone.shape
            && self.zone.material == other.zone.material
            && self.zone.projected_height_mm == other.zone.projected_height_mm
            && self.references == other.references
            && self.filters.len() == other.filters.len()
            && self.filters.iter().all(|filter| other.filters.contains(filter))
            && self.on.is(&other.on)
            && way != Way::Untold
            && (way != Way::OfHost || self.host == other.host)
    }
}

/// Each of `frames` that has no effect beside another one, by its id, and why: of those that ask the same
/// ([`Requirement::asks_as`]) the smallest zone decides, and of equal ones the first in `frames`.
pub(super) fn repeated(frames: &[Requirement]) -> BTreeMap<u64, String> {
    let decides = |at: usize, frame: &Requirement| {
        let others = frames.iter().enumerate().filter(|(other, peer)| *other != at && frame.asks_as(peer));
        let before = others.filter(|(other, peer)| (peer.zone.value_mm, *other) < (frame.zone.value_mm, at));
        before.min_by(|(a, one), (b, two)| one.zone.value_mm.total_cmp(&two.zone.value_mm).then(a.cmp(b))).map(|(_, peer)| peer)
    };
    let why = |frame: &Requirement, by: &Requirement| {
        if by.zone.value_mm < frame.zone.value_mm {
            format!("{} asks the same of this feature with a smaller zone, so this frame has no effect", by.name)
        } else {
            format!("{} already asks the same of this feature", by.name)
        }
    };
    frames.iter().enumerate().filter_map(|(at, frame)| Some((frame.frame, why(frame, decides(at, frame)?)))).collect()
}

/// What one end of a distance is measured to.
#[derive(Debug, Default)]
pub(super) struct DimensionEnd {
    /// The wall or round edge it is the centre of.
    pub centre: Option<ReferencePart>,
    /// The flat faces there that are square to the distance.
    pub faces: Vec<ReferencePart>,
}

/// Why a distance between `ends` needs no tolerance of its own: one of `frames` holds the hole or boss at
/// one end in position from the datum at the other.
pub(super) fn located(frames: &[Requirement], ends: &[DimensionEnd; 2]) -> Option<String> {
    let [a, b] = ends;
    let datum_at = |frame: &Requirement, centre: &DimensionEnd, from: &DimensionEnd| {
        let of_frame = centre.centre.as_ref().is_some_and(|part| frame.on.parts() == std::slice::from_ref(part));
        let at = |datum: &&Datum| match datum.element.parts() {
            [part] => from.centre.as_ref() == Some(part) || from.faces.contains(part),
            _ => false,
        };
        frame.datums.iter().find(at).filter(|_| of_frame).map(|datum| datum.letters.clone())
    };
    frames.iter().filter(|frame| frame.characteristic == Characteristic::Position).find_map(|frame| {
        let letters = datum_at(frame, a, b).or_else(|| datum_at(frame, b, a))?;
        Some(format!(
            "{} already says how far this centre may lie from its exact place, measured from datum {letters}: a tolerance on the distance says it a second time",
            frame.name
        ))
    })
}

/// What the annotations of `component` (none: of each) say twice or for nothing, in plane order, and on
/// each plane its dimensions, its datum features, then its frames.
pub(super) fn of_model(s: &Session, component: Option<u64>) -> Vec<AdvisoryResult> {
    let annotations = &s.doc.annotations;
    let planes = || annotations.planes.iter().filter(|p| component.is_none_or(|c| c == p.component));
    // Each component's frames, on whichever of its planes they are.
    let mut frames: BTreeMap<u64, Vec<Requirement>> = BTreeMap::new();
    let mut known = BTreeMap::new();
    for plane in planes().filter(|p| !p.frames.is_empty()) {
        if s.doc.annotation_plane_status(&s.model, plane) != Status::Ok {
            continue;
        }
        let (now, standard) = (plane_now(s, plane), standard_of(s, plane.component));
        let known = known.entry(plane.component).or_insert_with(|| datums_of(s, plane.component));
        for frame in &plane.frames {
            let Ok(text) = frame.frame(standard).text() else { continue };
            if reference_status(s, plane, || &now, &frame.controls) != Status::Ok {
                continue;
            }
            frames.entry(plane.component).or_default().push(Requirement {
                frame: frame.id,
                host: plane.id,
                characteristic: frame.characteristic,
                zone: &frame.zone,
                references: &frame.datums,
                filters: &frame.filters,
                on: element(s, plane, &now, &frame.controls),
                datums: named(known, frame.datums.iter().map(|d| d.identifier.as_str())),
                name: format!("frame {} ({text})", frame.id),
            });
        }
    }
    let repeated: BTreeMap<u64, BTreeMap<u64, String>> = frames.iter().map(|(component, frames)| (*component, repeated(frames))).collect();
    let mut out = Vec::new();
    for plane in planes() {
        let mut add = |kind: AdvisoryKind, record: &str, id: serde_json::Value, why: String, fix: &str| {
            let object = CheckedRecord { kind: record.into(), id };
            out.push(AdvisoryResult { kind, object, plane: plane.id, component: plane.component, why, fix: fix.into() });
        };
        let toleranced = || plane.sketch.constraints.iter().filter(|c| c.tolerance.is_some());
        if let Some(frames) = frames.get(&plane.component).filter(|_| toleranced().next().is_some()) {
            let now = plane_now(s, plane);
            for dimension in toleranced() {
                if let Some(why) = ends_of(s, plane, &now, &dimension.id).and_then(|ends| located(frames, &ends)) {
                    let fix = "make it exact with sketch.dimension_tolerance {sketch: the plane, dimension, tolerance: null, role: exact}, or delete the position with annotation.frame.delete";
                    add(AdvisoryKind::TolerancedLocation, "dimension", dimension.id.clone().into(), why, fix);
                }
            }
        }
        for datum in plane.datums.iter().filter(|d| annotations.frames_naming(plane.component, &d.letters).is_empty()) {
            let why = format!("no frame of component {} names datum {}", plane.component, datum.letters);
            let fix = "name it in a frame with annotation.frame.edit {frame, set: {datums}}, or delete it with annotation.datum.delete";
            add(AdvisoryKind::UnusedDatum, "datum", datum.id.into(), why, fix);
        }
        for frame in &plane.frames {
            if let Some(why) = repeated.get(&plane.component).and_then(|of| of.get(&frame.id)) {
                let fix = "delete one of the two with annotation.frame.delete, or change what this one asks with annotation.frame.edit";
                add(AdvisoryKind::RepeatedControl, "frame", frame.id.into(), why.clone(), fix);
            }
        }
    }
    out
}
