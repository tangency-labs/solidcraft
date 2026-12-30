//! What a design's tolerances say twice or for nothing (#36558): two frames of which one decides, and
//! a datum no frame names. `annotation.check` and `drawing.check` list it as `advisories`, apart from their findings:
//! nothing here is wrong, no standard refuses it, and a person may well mean it.
//!
//! Each is told by the exact face or edge and never by a number: a rule is silent where the model
//! doesn't say that two annotations are of one feature, or that two zones lie one way.

use std::collections::BTreeMap;

use solidcraft_doc::annotations::FlatnessFilter;
use solidcraft_doc::drawing::dimension::{ReferenceShape, Status};
use solidcraft_geom::gdt::{Characteristic, DatumReference, Zone, ZoneShape};

use super::annotation::{plane_now, reference_status, standard_of};
use super::annotation_rules::{Element, Shape, element};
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

/// What the annotations of `component` (none: of each) say twice or for nothing, in plane order, and on
/// each plane its datum features, then its frames.
pub(super) fn of_model(s: &Session, component: Option<u64>) -> Vec<AdvisoryResult> {
    let annotations = &s.doc.annotations;
    let planes = || annotations.planes.iter().filter(|p| component.is_none_or(|c| c == p.component));
    // Each component's frames, on whichever of its planes they are.
    let mut frames: BTreeMap<u64, Vec<Requirement>> = BTreeMap::new();
    for plane in planes().filter(|p| !p.frames.is_empty()) {
        if s.doc.annotation_plane_status(&s.model, plane) != Status::Ok {
            continue;
        }
        let (now, standard) = (plane_now(s, plane), standard_of(s, plane.component));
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
