//! `annotation.zone` (#36626): the tolerance zone a feature control frame on the model asks for, as
//! data a person, a script or a picture reads. Described so far: flatness, parallelism,
//! perpendicularity and angularity of a flat face against flat datum faces, a zone between two
//! parallel planes. Anything else answers with a status and why, never with a guessed zone.
//!
//! The face and the datums are the body's exact planes ([`solidcraft_doc::Document::flat_face`]),
//! found again by name each time, and only by the name's exact history: a face that geometry alone
//! finds may be another one. Nothing is saved or changed.
//!
//! Parallelism and perpendicularity are for 0° and 90° to the first datum. A later datum at that
//! angle doesn't make up for a first one that isn't. The zone is at exactly that angle, however
//! little the model's own face is off it.
//!
//! What the datums hold follows from their directions alone. Orientation tolerances never hold a
//! zone's position. A flat datum lets the part turn about its normal, so on its own it holds the
//! direction of a zone parallel to it, and of any other zone only the angle. A second datum that
//! isn't parallel to the first holds that turn too.

use cad_geom::affine::{PARALLEL_ANGLE, directions_parallel};
use cad_geom::least_width::square_to;
use cad_geom::vector::dot;
use serde_json::Value;
use solidcraft_doc::annotations::{GroupOf, ModelControls, ModelFrame};
use solidcraft_doc::drawing::dimension::{FlatFace, Status};
use solidcraft_doc::model_ref::ModelFace;
use solidcraft_doc::{Document, Model};
use solidcraft_geom::gdt::{Characteristic, DatumReference};
use solidcraft_kernel::midsurface::{OutwardPlane, planes_angle};

use super::CommandSpec;
use super::drawing_dimension::status_words;
use crate::params::bad;
use crate::schema::annotation_zone::{CoveredFace, MiddlePlane, ZoneDescription, ZoneFreedom, ZoneParams, ZoneResult, ZoneShapeWord};
use crate::schema::component::OccurrencePath;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const ZONE: &str = "annotation.zone";
const CONTRACT: TypedContract<ZoneParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(ZONE, "Inspect Tolerance Zone", crate::checked!("annotation.zone", zone))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<ZoneResult>)
    .params("frame: id; occurrence?: [occurrence ids from the top down] a placement of the frame's component (default: where the frame's face stands) → the tolerance zone the frame asks for, read off the exact model: {frame, status, why?, datums, shape: between_two_planes, width_mm (the whole width, half on each side of the middle), middle: {point, normal} in the design's frame, angle_deg? (angularity: the model's angle between the face and the first datum), covers: {body, face, path?}, held, free}. held and free say what the datums fix: direction (which way the zone faces), angle (only its angle to the datum), turn (about the datum's normal), position (along the zone's normal). For flatness, parallelism, perpendicularity and angularity of a flat face against flat datum faces. Otherwise there is no zone, and status and why say the reason: lost|ambiguous|suppressed|failed|unmeasurable (the face or a datum isn't found as one face, or not by its name's exact history, so it may be another face), invalid (the frame can't have a zone as it is, such as perpendicularity whose first datum isn't at 90°, or a datum on another component's face, which annotation.check lists as other_component), not_yet (not described yet). Read-only.")];

/// Two directions within this angle, in degrees, are at the same angle: the kernel's own measure of
/// parallel edges.
const SAME_ANGLE: f64 = PARALLEL_ANGLE.to_degrees();

/// Why a frame has no zone to describe, with the word its reply gives.
pub(super) struct NoZone {
    pub(super) status: &'static str,
    pub(super) why: String,
}

impl NoZone {
    fn invalid(why: impl Into<String>) -> NoZone {
        NoZone { status: "invalid", why: why.into() }
    }

    fn not_yet(why: impl Into<String>) -> NoZone {
        NoZone { status: "not_yet", why: why.into() }
    }

    /// `what` isn't found: the word and reason `annotation.frame.inspect` gives a reference.
    fn not_found(what: &str, status: Status) -> NoZone {
        let several = if let Status::Ambiguous(found) = &status { found.len() } else { 0 };
        let (status, why, _) = status_words(status);
        let why = why.unwrap_or_else(|| match status {
            "ambiguous" => format!("its name finds {several} faces, and none is chosen"),
            _ => "a feature it depends on is suppressed or rolled back".into(),
        });
        NoZone { status, why: format!("{what}: {why}") }
    }
}

/// Where a frame's face and datums are looked up.
pub(super) struct Place<'a> {
    /// The design, with the moves of its parts that aren't captured yet.
    doc: &'a Document,
    pub(super) model: &'a Model,
    /// The frame's component.
    component: u64,
    /// Where that component stands, for its own faces: the placement asked for, else the one the
    /// frame's face was picked in. A datum may have been picked in another placement of the part.
    /// `None` when the frame's face is of another component.
    path: Option<&'a [u64]>,
    /// Whether that placement was asked for.
    asked: bool,
}

/// A flat datum a frame names.
pub(super) struct FlatDatum<'a> {
    letters: &'a str,
    pub(super) face: FlatFace,
}

/// What a frame's zone is made from, found on the model.
pub(super) struct ZoneParts<'a> {
    /// The face the frame is on, by name.
    named: &'a ModelFace,
    /// That face where it stands.
    pub(super) own: FlatFace,
    /// The way the zone faces where the model puts it: a unit normal on the side of the face's own.
    pub(super) normal: [f64; 3],
    /// The datums, primary first.
    pub(super) datums: Vec<FlatDatum<'a>>,
    /// The angle between the face and its first datum, 0 to 90 degrees; `None` without a datum.
    angle: Option<f64>,
    pub(super) held: Vec<ZoneFreedom>,
    pub(super) free: Vec<ZoneFreedom>,
}

fn zone(s: &mut Session, p: &Value) -> Result<Value> {
    let request: ZoneParams = crate::schema::read(ZONE, p)?;
    let id = request.frame;
    let doc = s.design_document();
    let (frame, place) = Place::of_frame(ZONE, &doc, &s.model, id, request.occurrence.as_ref())?;
    let (status, why, zone) = match place.describe(frame) {
        Ok(zone) => ("ok", None, Some(zone)),
        Err(none) => (none.status, Some(none.why), None),
    };
    serde_json::to_value(ZoneResult { frame: id, status: status.into(), why, datums: letters(frame), zone }).map_err(EngineError::from)
}

/// The datums `frame` names, by letters, primary first.
pub(super) fn letters(frame: &ModelFrame) -> Vec<String> {
    frame.datums.iter().map(|d| d.identifier.clone()).collect()
}

impl<'a> Place<'a> {
    /// The frame `id`, and where its face and datums are looked up: at `occurrence`, a placement of
    /// its component, when that is given. `cmd` refuses a frame or a placement that isn't there.
    pub(super) fn of_frame(
        cmd: &str,
        doc: &'a Document,
        model: &'a Model,
        id: u64,
        occurrence: Option<&'a OccurrencePath>,
    ) -> Result<(&'a ModelFrame, Place<'a>)> {
        let (plane, frame) = doc.annotations.frame(id).ok_or_else(|| bad(cmd, format!("no feature control frame {id}")))?;
        let asked = occurrence.map(|path| path.0.as_slice());
        if let Some(path) = asked {
            match doc.path_placement(path) {
                Some((component, _)) if component == plane.component => {}
                Some((component, _)) => {
                    return Err(bad(
                        cmd,
                        format!("that occurrence places component {component}, and the frame belongs to component {}", plane.component),
                    ));
                }
                None => return Err(bad(cmd, "that occurrence path is not in the design")),
            }
        }
        let picked = match &frame.controls {
            ModelControls::Face { face, .. } if doc.body_component(&face.body, face.origin_feature) == plane.component => Some(face.path.as_slice()),
            _ => None,
        };
        Ok((frame, Place { doc, model, component: plane.component, path: asked.or(picked), asked: asked.is_some() }))
    }

    /// The zone `frame` asks for here.
    fn describe(&self, frame: &ModelFrame) -> std::result::Result<ZoneDescription, NoZone> {
        let ZoneParts { named, own, normal, angle, held, free, .. } = self.parts(frame)?;
        Ok(ZoneDescription {
            shape: ZoneShapeWord::BetweenTwoPlanes,
            width_mm: frame.zone.value_mm,
            middle: MiddlePlane { point: own.middle.into(), normal },
            angle_deg: angle.filter(|_| frame.characteristic == Characteristic::Angularity),
            covers: CoveredFace { body: named.body.clone(), face: named.name.clone(), path: self.path.unwrap_or(&named.path).to_vec() },
            held,
            free,
        })
    }

    /// The face and the datums of `frame` here, and what the datums hold of its zone.
    pub(super) fn parts<'f>(&self, frame: &'f ModelFrame) -> std::result::Result<ZoneParts<'f>, NoZone> {
        use Characteristic::*;
        let standard = self.doc.annotations.standard_in_use(self.component, &self.doc.units);
        frame.frame(standard).validate().map_err(|e| NoZone::invalid(e.0))?;
        if !matches!(frame.characteristic, Flatness | Parallelism | Perpendicularity | Angularity) {
            return Err(NoZone::not_yet(
                "a zone of this type isn't described yet, only flatness, parallelism, perpendicularity and angularity of a flat face are",
            ));
        }
        let face = match &frame.controls {
            ModelControls::Face { face, .. } => face,
            ModelControls::Edge { .. } => return Err(NoZone::not_yet("the frame is on an edge, which belongs to two faces: put it on the face")),
            ModelControls::Group { of: GroupOf::Axis, .. } => {
                return Err(NoZone::not_yet("the frame is on the axis of a hole or boss, and the zone of an axis isn't described yet"));
            }
            ModelControls::Group { of: GroupOf::Surface, .. } => {
                return Err(NoZone::not_yet("the frame is on several faces together, and only a single flat face's zone is described yet"));
            }
            ModelControls::Dimension { .. } => {
                return Err(NoZone::not_yet("the frame is on a size dimension, and the zone of an axis or a middle plane isn't described yet"));
            }
        };
        let own = self.flat(face, "the frame's face")?.ok_or_else(|| match frame.characteristic {
            Flatness => NoZone::invalid(format!("flatness is for a flat face, and face `{}` isn't flat", face.name)),
            _ => NoZone::not_yet(format!("face `{}` isn't flat, and only a flat face's zone is described yet", face.name)),
        })?;
        let datums = frame.datums.iter().map(|d| self.flat_datum(d, &own)).collect::<std::result::Result<Vec<_>, _>>()?;
        let angles = datums.iter().map(|d| angle_to(&own, d)).collect::<std::result::Result<Vec<_>, _>>()?;
        let needed = match frame.characteristic {
            Parallelism => Some((0.0, "parallelism is for 0° to the first datum")),
            Perpendicularity => Some((90.0, "perpendicularity is for 90° to the first datum")),
            _ => None,
        };
        // The first datum decides: a later one only holds what the first leaves free.
        if let Some((nominal, needs)) = needed
            && let (Some(first), Some(angle)) = (datums.first(), angles.first())
            && (angle - nominal).abs() > SAME_ANGLE
        {
            return Err(NoZone::invalid(format!("{needs}, and {} is at {}°", first.letters, (angle * 100.0).round() / 100.0)));
        }
        let normal = zone_normal(frame.characteristic, &own, datums.first())
            .ok_or_else(|| NoZone { status: "unmeasurable", why: "the way the zone faces can't be told".into() })?;
        let (held, free) = freedoms(&own, &datums);
        Ok(ZoneParts { named: face, own, normal, datums, angle: angles.first().copied(), held, free })
    }

    /// The flat face `face` names here; `None` when it isn't flat. `what` is what the reason calls it.
    /// A face of another component's body, saved without a placement of it, gives no zone:
    /// `annotation.check` lists it as `other_component`.
    fn flat(&self, face: &ModelFace, what: &str) -> std::result::Result<Option<FlatFace>, NoZone> {
        let owner = self.doc.body_component(&face.body, face.origin_feature);
        let path = match self.path {
            Some(path) if owner == self.component => path,
            _ if self.asked && !face.path.is_empty() => {
                return Err(NoZone::not_yet(format!(
                    "{what}: body `{}` belongs to component {owner}, and where that stands for a placement of component {} isn't worked out yet",
                    face.body, self.component
                )));
            }
            _ => &face.path,
        };
        let placed = ModelFace { path: path.to_vec(), ..face.clone() };
        let found = self.doc.flat_face(self.model, &placed).map_err(|status| NoZone::not_found(what, status))?;
        // Only once the body is found: one that is gone is lost, whatever component it was of.
        if owner != self.component && face.path.is_empty() {
            return Err(NoZone::invalid(format!(
                "{what}: body `{}` belongs to component {owner}, and the frame to component {}",
                face.body, self.component
            )));
        }
        if found.as_ref().is_some_and(|found| !found.exact) {
            let why = format!("{what}: face `{}` isn't found by exact history, and the one face like it may be another: pick it again", face.name);
            return Err(NoZone { status: "unmeasurable", why });
        }
        Ok(found)
    }

    /// The flat face that the datum `named` is, for a zone along `own`. A datum of another shape, or
    /// one with a material modifier, gives a reason: what it holds isn't worked out yet.
    fn flat_datum<'f>(&self, named: &'f DatumReference, own: &FlatFace) -> std::result::Result<FlatDatum<'f>, NoZone> {
        let letters = named.identifier.as_str();
        let unknown = |why: &str| NoZone::not_yet(format!("datum {letters} {why}: what it holds isn't worked out yet"));
        let mut found = self.doc.annotations.datums_of(self.component).filter(|d| d.letters == letters);
        let feature = match (found.next(), found.next()) {
            (Some(feature), None) => feature,
            (None, _) => return Err(NoZone { status: "lost", why: format!("no datum feature of the component is lettered {letters}") }),
            _ => return Err(NoZone { status: "ambiguous", why: format!("two datum features of the component are lettered {letters}") }),
        };
        if named.material.is_some() {
            return Err(unknown("has a material modifier, which lets the part shift on it"));
        }
        let ModelControls::Face { face, .. } = &feature.controls else { return Err(unknown("isn't on a face")) };
        let face = self.flat(face, &format!("datum {letters}"))?.ok_or_else(|| unknown("isn't a flat face"))?;
        if face.is(own) {
            return Err(NoZone::invalid(format!("it is datum {letters} itself, and a feature can't be its own datum")));
        }
        Ok(FlatDatum { letters, face })
    }
}

/// The angle a drawing shows between two flat faces, 0 to 90 degrees: the kernel's, between their
/// planes.
fn angle_to(own: &FlatFace, datum: &FlatDatum) -> std::result::Result<f64, NoZone> {
    let plane = |face: &FlatFace| OutwardPlane { point: face.middle.into(), outward: face.normal.into() };
    planes_angle(&plane(own), &plane(&datum.face))
        .ok()
        .map(|between| between.angle.to_degrees())
        .filter(|angle| angle.is_finite())
        .ok_or_else(|| NoZone { status: "unmeasurable", why: format!("the angle to datum {} can't be told", datum.letters) })
}

/// The way a zone of this type faces for the face `own`, on the side of its outward normal. The 0° of
/// a parallelism and the 90° of a perpendicularity to the first datum are exact. Any other angle is
/// the model's.
fn zone_normal(characteristic: Characteristic, own: &FlatFace, first: Option<&FlatDatum>) -> Option<[f64; 3]> {
    let own = own.normal.into();
    let datum = first.map_or(own, |d| d.face.normal.into());
    let normal = match characteristic {
        Characteristic::Parallelism if dot(own, datum) < 0.0 => datum.map(|c| -c),
        Characteristic::Parallelism => datum,
        Characteristic::Perpendicularity => square_to(own, datum)?,
        _ => own,
    };
    // `+ 0.0` turns a negative zero into a plain one.
    Some(normal.map(|c| c + 0.0))
}

/// What `datums` hold of a zone along `own`, and what they leave free (the module's list).
fn freedoms(own: &FlatFace, datums: &[FlatDatum]) -> (Vec<ZoneFreedom>, Vec<ZoneFreedom>) {
    use ZoneFreedom::*;
    let parallel = |a: &FlatFace, b: &FlatFace| directions_parallel(a.normal.into(), b.normal.into(), PARALLEL_ANGLE);
    let Some(first) = datums.first() else { return (Vec::new(), vec![Direction, Position]) };
    let fixed = datums.iter().any(|d| parallel(own, &d.face) || !parallel(&first.face, &d.face));
    if fixed { (vec![Direction], vec![Position]) } else { (vec![Angle], vec![Turn, Position]) }
}
