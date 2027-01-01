//! Which tolerances fit what they are put on (#36558): five rules read off the exact model, the
//! same for `annotation.choices {plane, controls}`, which says why a type doesn't fit the pick, and
//! `annotation.check`, which lists a frame that doesn't. A rule has one name, its [`CheckKind`], in
//! both replies.
//!
//! They come after the grammar ([`solidcraft_geom::gdt`]). A frame they object to is still one its
//! standard can write, so adding or editing it is never refused.
//!
//! A rule objects only to what the model proves. Where that can't be told (a face held as a spline
//! surface, a datum that isn't found, a standard the rule isn't listed for), its answer is
//! "unchecked", never a mismatch.

use std::borrow::Cow;
use std::fmt::Write as _;

use cad_geom::affine::{PARALLEL_ANGLE, directions_parallel, distance_along, line_plane_angle_deg, lines_angle_deg, on_body_tolerance};
use cad_geom::axis_geom::direction_in_plane;
use cad_geom::loop_lines::{foot, parallel};
use cad_geom::vector::direction_between;
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls};
use solidcraft_doc::drawing::dimension::{EdgePick, EdgePoints, ModelEdge, ModelFace, Reference, ReferencePart, ReferenceShape};
use solidcraft_doc::{Document, Mat};
use solidcraft_geom::gdt::{Characteristic, Standard, ZoneShape};
use solidcraft_geom::{PlaneGeom, Vec2Geom};
use solidcraft_kernel::api::record::{Plane, Vec2, Vec3};
use solidcraft_sketch::{ConstraintKind, CurveKind, DimFrame, Link, LinkKind, LinkSource, Sketch};

use super::annotation::{PlaneNow, curve_reference, is_section, link_path, plane_now};
use super::annotation_check::{from_a_centre, not_a_size, other_component};
use crate::Session;
use crate::schema::annotation::{CheckKind, ShapeWord};

/// One rule: its name, the standards it is known to hold in, and what it answers (`None` when it
/// has nothing to say about a tolerance of that type).
#[derive(Clone, Copy)]
pub(crate) struct Rule {
    pub kind: CheckKind,
    /// Bump when this rule changes what it judges or how it decides.
    pub revision: u32,
    pub standards: &'static [Standard],
    answer: fn(&Asked) -> Option<Answer>,
}

const ISO_AND_ASME: &[Standard] = &[Standard::Iso1101_2017Iso5459_2024, Standard::AsmeY14_5_2018];

/// The rules, in the order their findings are listed. Each follows from the shapes alone and quotes
/// no clause of a standard. A standard a rule doesn't list gets "unchecked" where the rule would
/// have answered, so a new one starts with no findings and is added here rule by rule.
pub(crate) const RULES: &[Rule] = &[
    Rule { kind: CheckKind::ShapeMismatch, revision: 1, standards: ISO_AND_ASME, answer: form_fits_shape },
    Rule { kind: CheckKind::SelfDatum, revision: 1, standards: ISO_AND_ASME, answer: datum_is_another },
    Rule { kind: CheckKind::AngleMismatch, revision: 1, standards: ISO_AND_ASME, answer: datum_is_at_the_angle },
    Rule { kind: CheckKind::NoDatumAxis, revision: 1, standards: ISO_AND_ASME, answer: datum_has_an_axis },
    Rule { kind: CheckKind::ZoneShape, revision: 1, standards: ISO_AND_ASME, answer: round_zone_has_an_axis },
];

/// Two directions within this angle, in degrees, are at the same angle: the kernel's own measure of
/// parallel edges.
const SAME_ANGLE: f64 = PARALLEL_ANGLE.to_degrees();
/// The most datums a reason names.
const MAX_NAMED: usize = 3;

pub(super) enum Answer {
    Fits,
    Mismatch(String),
    Unchecked(String),
}

/// What a frame or a datum feature is on, as the exact model has it now.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Element {
    pub shape: Shape,
    place: Option<Place>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Shape {
    /// A face or an edge.
    Model(ReferenceShape),
    /// A diameter or radius, with the axis it is round about when the model gives one: a sphere's
    /// outline has none.
    Diameter(Option<Vec3>),
    /// The distance between two flat faces, with the way it runs.
    Width(Vec3),
    Unknown,
}

/// Which face, edge or dimension an element is, to tell a datum from the feature itself.
#[derive(Clone, Debug, PartialEq)]
enum Place {
    Model(ReferencePart),
    Dimension {
        plane: u64,
        constraint: String,
        /// What it measures on the model ([`measured`]), empty where that isn't told.
        measured: Vec<ReferencePart>,
    },
}

/// A datum feature a frame names, or could name.
#[derive(Clone, Debug)]
pub(crate) struct Datum {
    pub letters: String,
    pub element: Element,
}

/// A tolerance to judge: its type and zone, what it is on and its datums.
pub(crate) struct Asked<'a> {
    pub characteristic: Characteristic,
    pub zone: ZoneShape,
    pub on: &'a Element,
    pub datums: &'a [Datum],
    /// Whether `datums` are the ones a frame names, in its order, or each one it could still name.
    pub named: bool,
}

/// What the rules say about a tolerance: each that objects, with its reason, and each that couldn't
/// tell, with why.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Verdict {
    pub mismatches: Vec<(CheckKind, String)>,
    pub unchecked: Vec<(CheckKind, String)>,
}

impl Verdict {
    /// What rule `kind` alone says.
    pub(super) fn only(mut self, kind: CheckKind) -> Verdict {
        self.mismatches.retain(|(k, _)| *k == kind);
        self.unchecked.retain(|(k, _)| *k == kind);
        self
    }
}

/// What `rules` say about `asked` in `standard`.
pub(crate) fn judge(rules: &[Rule], standard: Standard, asked: &Asked) -> Verdict {
    judge_recording(rules, standard, asked, |_, _| {})
}

/// Observe even a successful check and a rule with no application, without judging twice.
pub(super) fn judge_recording(rules: &[Rule], standard: Standard, asked: &Asked, mut record: impl FnMut(CheckKind, Option<&Answer>)) -> Verdict {
    let mut verdict = Verdict::default();
    for rule in rules {
        let answer = match (rule.answer)(asked) {
            Some(_) if !rule.standards.contains(&standard) => {
                Some(Answer::Unchecked(format!("the rule for {} isn't checked for this standard yet", about(rule.kind))))
            }
            answer => answer,
        };
        record(rule.kind, answer.as_ref());
        match answer {
            None => {}
            Some(Answer::Fits) => {}
            Some(Answer::Mismatch(why)) => verdict.mismatches.push((rule.kind, why)),
            Some(Answer::Unchecked(why)) => verdict.unchecked.push((rule.kind, why)),
        }
    }
    verdict
}

/// What rule `kind` is about, for a message.
fn about(kind: CheckKind) -> &'static str {
    match kind {
        CheckKind::ShapeMismatch => "the shape a type needs",
        CheckKind::SelfDatum => "a feature as its own datum",
        CheckKind::AngleMismatch => "the angle to a datum",
        CheckKind::NoDatumAxis => "a runout's datum axis",
        CheckKind::ZoneShape => "a diameter zone",
        _ => "this",
    }
}

/// What fixes rule `kind`'s finding on a frame.
pub(super) fn fix(kind: CheckKind) -> String {
    let edit = |set: &str| format!("annotation.frame.edit {{frame, set: {{{set}}}}}");
    match kind {
        CheckKind::SelfDatum => format!("name another datum, or none, with {}", edit("datums")),
        CheckKind::AngleMismatch => {
            format!(
                "name a datum at that angle first with {}, or change the type with {}: parallelism is for 0°, perpendicularity for 90°, angularity for any angle",
                edit("datums"),
                edit("characteristic")
            )
        }
        CheckKind::NoDatumAxis => format!("name a datum feature with an axis (a cylinder, a cone or a diameter) with {}", edit("datums")),
        CheckKind::ZoneShape => {
            format!("take the ⌀ off the zone with {}, or put the frame on a diameter with {}", edit("diameter"), edit("controls"))
        }
        _ => format!(
            "change the type with {}, or pick what it is for with {}; annotation.choices {{plane, controls}} says what fits",
            edit("characteristic"),
            edit("controls")
        ),
    }
}

impl Element {
    const UNKNOWN: Element = Element { shape: Shape::Unknown, place: None };

    /// The same face, edge or dimension as `other`, another dimension of the same wall, round edge or
    /// pair of flat faces, on this plane or another, or the wall or round edge the other one is a
    /// dimension of. One of the two faces of a width isn't the width.
    fn is(&self, other: &Element) -> bool {
        match (&self.place, &other.place) {
            (Some(Place::Dimension { measured: a, .. }), Some(Place::Dimension { measured: b, .. })) if !a.is_empty() && a == b => true,
            (Some(Place::Model(part)), Some(Place::Dimension { measured, .. }))
            | (Some(Place::Dimension { measured, .. }), Some(Place::Model(part))) => {
                matches!(measured.as_slice(), [one] if one == part)
            }
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    /// The one direction it has: a flat element's normal (`true`), a straight or round one's axis
    /// (`false`).
    fn direction(&self) -> Option<(Vec3, bool)> {
        match self.shape {
            Shape::Model(ReferenceShape::FlatFace(normal)) | Shape::Width(normal) => Some((normal, true)),
            Shape::Model(ReferenceShape::CylinderFace(axis) | ReferenceShape::StraightEdge(axis)) | Shape::Diameter(Some(axis)) => {
                Some((axis, false))
            }
            _ => None,
        }
    }

    /// Its direction as a datum: a cone's is its axis too, and so are a torus's and a round edge's.
    fn datum_direction(&self) -> Option<(Vec3, bool)> {
        match self.shape {
            Shape::Model(ReferenceShape::ConeFace(axis) | ReferenceShape::TorusFace(axis) | ReferenceShape::RoundEdge(axis)) => Some((axis, false)),
            _ => self.direction(),
        }
    }

    /// Whether it sets a direction as a datum, told or not. A sphere gives a point alone.
    fn gives_direction(&self) -> bool {
        !matches!(self.shape, Shape::Model(ReferenceShape::SphereFace))
    }

    /// Whether it gives a datum axis, when that can be told.
    fn has_axis(&self) -> Option<bool> {
        use ReferenceShape as R;
        match self.shape {
            Shape::Model(R::CylinderFace(_) | R::ConeFace(_) | R::TorusFace(_) | R::RoundEdge(_)) | Shape::Diameter(Some(_)) => Some(true),
            Shape::Model(R::FlatFace(_)) | Shape::Width(_) => Some(false),
            Shape::Model(R::SphereFace | R::FreeformFace | R::StraightEdge(_) | R::Unknown) | Shape::Diameter(None) | Shape::Unknown => None,
        }
    }

    pub(super) fn word(&self) -> ShapeWord {
        use ReferenceShape as R;
        match self.shape {
            Shape::Model(R::FlatFace(_)) => ShapeWord::FlatFace,
            Shape::Model(R::CylinderFace(_)) => ShapeWord::CylinderFace,
            Shape::Model(R::ConeFace(_)) => ShapeWord::ConeFace,
            Shape::Model(R::SphereFace) => ShapeWord::SphereFace,
            Shape::Model(R::TorusFace(_)) => ShapeWord::TorusFace,
            Shape::Model(R::FreeformFace) => ShapeWord::FreeformFace,
            Shape::Model(R::StraightEdge(_)) => ShapeWord::StraightEdge,
            Shape::Model(R::RoundEdge(_)) => ShapeWord::RoundEdge,
            Shape::Diameter(_) => ShapeWord::Diameter,
            Shape::Width(_) => ShapeWord::Width,
            Shape::Model(R::Unknown) | Shape::Unknown => ShapeWord::Unknown,
        }
    }

    /// It, in a sentence.
    fn noun(&self) -> &'static str {
        match self.word() {
            ShapeWord::FlatFace => "a flat face",
            ShapeWord::CylinderFace => "a cylinder's face",
            ShapeWord::ConeFace => "a cone's face",
            ShapeWord::SphereFace => "a sphere's face",
            ShapeWord::TorusFace => "a torus's face",
            ShapeWord::FreeformFace => "a free-form face",
            ShapeWord::StraightEdge => "a straight edge",
            ShapeWord::RoundEdge => "a round edge",
            ShapeWord::Diameter => "a diameter",
            ShapeWord::Width => "the distance between two flat faces",
            ShapeWord::Unknown => "a shape the model doesn't name",
        }
    }
}

/// `shape`, a face's or an edge's, in a sentence.
pub(super) fn shape_noun(shape: ReferenceShape) -> &'static str {
    Element { shape: Shape::Model(shape), place: None }.noun()
}

fn is_form(characteristic: Characteristic) -> bool {
    use Characteristic::*;
    matches!(characteristic, Straightness | Flatness | Roundness | Cylindricity)
}

/// The shape advice from `annotation.choices` for a face the editor has already resolved.
/// A new frame may not have an annotation plane yet. An unchecked shape is not a mismatch.
pub fn annotation_shape_mismatch(standard: Standard, characteristic: Characteristic, shape: ReferenceShape) -> bool {
    let on = Element { shape: Shape::Model(shape), place: None };
    let asked = Asked { characteristic, zone: ZoneShape::Width, on: &on, datums: &[], named: false };
    judge(RULES, standard, &asked).mismatches.iter().any(|(kind, _)| *kind == CheckKind::ShapeMismatch)
}

/// `shape_mismatch`: a form tolerance needs the shape it is the form of.
fn form_fits_shape(asked: &Asked) -> Option<Answer> {
    use Characteristic::*;
    use ShapeWord as W;
    let needs = match asked.characteristic {
        Straightness => "straightness is for a straight line or an axis",
        Flatness => "flatness is for a flat face or a middle plane",
        Roundness => "roundness is for a round face or edge",
        Cylindricity => "cylindricity is for a cylinder's face",
        _ => return None,
    };
    let on = asked.on.word();
    Some(match (asked.characteristic, on) {
        (_, W::Unknown) => Answer::Unchecked("the model doesn't say what shape this is".into()),
        (Straightness, W::FlatFace | W::CylinderFace | W::ConeFace | W::StraightEdge | W::Diameter | W::Width)
        | (Flatness, W::FlatFace | W::Width)
        | (Roundness, W::CylinderFace | W::ConeFace | W::SphereFace | W::TorusFace | W::RoundEdge)
        | (Cylindricity, W::CylinderFace) => Answer::Fits,
        // On a size the grammar refuses these: they control a surface.
        (Roundness | Cylindricity, W::Diameter | W::Width) => return None,
        // A spline surface can be an exact cylinder or cone; only that it isn't flat is known.
        (Straightness | Roundness | Cylindricity, W::FreeformFace) => {
            Answer::Unchecked("the model holds this face as a free-form surface, which doesn't say whether it is straight or round".into())
        }
        // A hole's rim can stand for its wall.
        (Straightness | Cylindricity, W::RoundEdge) => {
            Answer::Unchecked("a round edge can stand for the face it ends: pick the face to check it".into())
        }
        (Flatness, W::StraightEdge | W::RoundEdge) | (Cylindricity, W::StraightEdge) => {
            Answer::Mismatch(format!("{needs}, and an edge belongs to two faces: pick the face"))
        }
        _ => Answer::Mismatch(format!("{needs}, and this is {}", asked.on.noun())),
    })
}

/// `self_datum`: a feature is never its own datum.
fn datum_is_another(asked: &Asked) -> Option<Answer> {
    if is_form(asked.characteristic) || asked.datums.is_empty() {
        return None;
    }
    if let Some(own) = asked.datums.iter().find(|d| d.element.is(asked.on)) {
        return Some(Answer::Mismatch(format!("it is datum {} itself, and a feature can't be its own datum", own.letters)));
    }
    // A datum that isn't found could be the feature itself.
    let unknown = asked.datums.iter().find(|d| d.element.place.is_none() || asked.on.place.is_none());
    Some(unknown.map_or(Answer::Fits, |d| Answer::Unchecked(format!("whether it is datum {} itself can't be told", d.letters))))
}

/// The datums of `asked` that aren't the feature itself.
fn others<'a>(asked: &'a Asked) -> impl Iterator<Item = &'a Datum> {
    asked.datums.iter().filter(|d| !d.element.is(asked.on))
}

/// `angle_mismatch`: parallelism and perpendicularity need a datum at 0° or 90°. Of the datums a
/// frame names, the first that gives a direction decides: the ones after it only hold what it leaves
/// free. Of those it could still name one at the angle is enough, since each can come first.
fn datum_is_at_the_angle(asked: &Asked) -> Option<Answer> {
    let (nominal, needs) = match asked.characteristic {
        Characteristic::Parallelism => (0.0, "parallelism is for 0°"),
        Characteristic::Perpendicularity => (90.0, "perpendicularity is for 90°"),
        _ => return None,
    };
    let mut deciding: Vec<&Datum> = others(asked).collect();
    let mut to = "a datum";
    if asked.named && deciding.len() > 1 {
        let first = deciding.iter().position(|d| d.element.gives_direction()).unwrap_or(0);
        deciding = deciding.into_iter().skip(first).take(1).collect();
        to = "the first datum with a direction";
    }
    let mut found = Vec::new();
    let mut untold = None;
    for datum in deciding {
        match nominal_angle(asked.on, &datum.element) {
            Some(angle) if (angle - nominal).abs() <= SAME_ANGLE => return Some(Answer::Fits),
            Some(angle) => found.push(format!("{} is at {}°", datum.letters, (angle * 100.0).round() / 100.0)),
            None => untold = untold.or(Some(&datum.letters)),
        }
    }
    if let Some(letters) = untold {
        return Some(Answer::Unchecked(format!("the angle to datum {letters} can't be told")));
    }
    (!found.is_empty()).then(|| Answer::Mismatch(format!("{needs} to {to}, and {}", listed(&found))))
}

/// The angle a drawing shows between `on` and a datum, 0° to 90°. Two flat elements, or two axes,
/// are at the angle of their directions; a flat one and an axis are at the rest of a right angle.
fn nominal_angle(on: &Element, datum: &Element) -> Option<f64> {
    let ((a, a_flat), (b, b_flat)) = (on.direction()?, datum.datum_direction()?);
    if a_flat == b_flat { lines_angle_deg(a.into(), b.into()) } else { line_plane_angle_deg(a.into(), b.into()) }
}

/// `no_datum_axis`: a runout is measured as the part turns about a datum axis.
fn datum_has_an_axis(asked: &Asked) -> Option<Answer> {
    if !matches!(asked.characteristic, Characteristic::CircularRunout | Characteristic::TotalRunout) {
        return None;
    }
    let needs = "a runout turns the part about a datum axis";
    let datums: Vec<&Datum> = others(asked).collect();
    if datums.iter().any(|d| d.element.has_axis() == Some(true)) {
        return Some(Answer::Fits);
    }
    if let Some(d) = datums.iter().find(|d| d.element.has_axis().is_none()) {
        return Some(Answer::Unchecked(format!("whether datum {} gives an axis can't be told", d.letters)));
    }
    let found: Vec<String> = datums.iter().map(|d| format!("{} is {}", d.letters, d.element.noun())).collect();
    match (found.is_empty(), asked.datums.is_empty()) {
        (true, true) => Some(Answer::Mismatch(format!("{needs}, and no datum feature gives one yet"))),
        // Only the feature itself is named: `self_datum` says so.
        (true, false) => None,
        _ => Some(Answer::Mismatch(format!("{needs}, and {}", listed(&found)))),
    }
}

/// `zone_shape`: a round zone lies about an axis.
fn round_zone_has_an_axis(asked: &Asked) -> Option<Answer> {
    if asked.zone != ZoneShape::Diameter {
        return None;
    }
    match asked.on.shape {
        Shape::Diameter(_) => Some(Answer::Fits),
        Shape::Width(_) => {
            Some(Answer::Mismatch("a diameter zone lies about an axis, and the distance between two flat faces has a middle plane".into()))
        }
        Shape::Unknown => Some(Answer::Unchecked("whether this dimension measures a round feature can't be told".into())),
        // A face or an edge: the grammar refuses a diameter zone there.
        Shape::Model(_) => None,
    }
}

/// `items` in a sentence, the first [`MAX_NAMED`] of them.
fn listed(items: &[String]) -> String {
    let mut out = items.iter().take(MAX_NAMED).cloned().collect::<Vec<_>>().join(", ");
    if let Some(more) = items.len().checked_sub(MAX_NAMED).filter(|n| *n > 0) {
        let _ = write!(out, " (and {more} more)");
    }
    out
}

/// What `controls` on `plane` names, as the exact model has it now; `now` is the plane's dimensions
/// as the model has them.
pub(crate) fn element(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, controls: &ModelControls) -> Element {
    let found = |reference| {
        let (part, shape) = s.doc.reference_shape(&s.model, reference)?;
        Some(Element { shape: Shape::Model(shape), place: Some(Place::Model(part)) })
    };
    match controls {
        ModelControls::Face { face, .. } => found(Reference::Face(face)).unwrap_or(Element::UNKNOWN),
        ModelControls::Edge { edge, .. } => found(Reference::Edge(edge)).unwrap_or(Element::UNKNOWN),
        ModelControls::Dimension { constraint } => {
            let shape = size(s, plane, now, constraint);
            let measured = shape.and_then(|_| measured(s, plane, now, constraint)).unwrap_or_default();
            let place = Place::Dimension { plane: plane.id, constraint: constraint.clone(), measured };
            Element { shape: shape.unwrap_or(Shape::Unknown), place: Some(place) }
        }
    }
}

/// Every datum feature of `component`. Letters two of them share name neither: the second and
/// later ones are left out, and the first reads as unknown. One on a face or edge of another
/// component, which `annotation.check` lists, is known for what it is and gives no direction or
/// axis, so no tolerance fits or fails by it.
pub(crate) fn datums_of(s: &Session, component: u64) -> Vec<Datum> {
    datums_on(s, component, s.doc.annotations.planes.iter())
}

/// [`datums_of`] with `planes` for the annotation planes of the design.
pub(super) fn datums_on<'a>(s: &Session, component: u64, planes: impl Iterator<Item = &'a AnnotationPlane>) -> Vec<Datum> {
    let mut out: Vec<Datum> = Vec::new();
    for plane in planes.filter(|p| p.component == component && !p.datums.is_empty()) {
        let now = plane_now(s, plane);
        for datum in &plane.datums {
            match out.iter_mut().find(|d| d.letters == datum.letters) {
                Some(twice) => twice.element = Element::UNKNOWN,
                None => {
                    let mut element = element(s, plane, &now, &datum.controls);
                    if other_component(s, plane, &datum.controls).is_some() {
                        element.shape = Shape::Unknown;
                    }
                    out.push(Datum { letters: datum.letters.clone(), element });
                }
            }
        }
    }
    out
}

/// The datums `letters` names out of `known`, unknown where there is none.
pub(crate) fn named<'a>(known: &[Datum], letters: impl Iterator<Item = &'a str>) -> Vec<Datum> {
    letters.map(|l| known.iter().find(|d| d.letters == l).cloned().unwrap_or(Datum { letters: l.to_owned(), element: Element::UNKNOWN })).collect()
}

/// The datums of `known` that `on` could name: all but itself.
pub(crate) fn nameable(known: &[Datum], on: &Element) -> Vec<Datum> {
    known.iter().filter(|d| !d.element.is(on)).cloned().collect()
}

/// What plane dimension `constraint` measures: a round feature, or the distance between two flat
/// faces, with its direction in the design's frame, as [`solidcraft_doc::Document::reference_shape`]
/// gives a face's. `None` where the model doesn't say, or it is no size at all ([`not_a_size`]).
fn size(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, constraint: &str) -> Option<Shape> {
    if now.is_lost(constraint) || not_a_size(s, plane, now, constraint).is_some() {
        return None;
    }
    let sketch = &now.sketch;
    let kind = &sketch.constraints.iter().find(|c| c.id == constraint)?.kind;
    let (shown, frame) = shown_on(s, plane)?;
    match *kind {
        ConstraintKind::Radius { c, .. } | ConstraintKind::Diameter { c, .. } => {
            Some(Shape::Diameter(round_axis(s, &shown, plane, sketch, &frame, c)))
        }
        ConstraintKind::LinearDiameter { p, l, .. } => {
            Some(Shape::Diameter(about_centre_line(s, &shown, plane, sketch, &frame, p, l).map(|(_, axis)| axis)))
        }
        _ => {
            let (along, [(first, _), _]) = width(s, &shown, plane, sketch, kind, &frame)?;
            // Through the part, not straight from the plane: the faces and axes it is judged against are
            // where the design has the part, and it can be shown turned from there.
            Some(Shape::Width(solidcraft_doc::apply_vector(&first.placed, solidcraft_doc::apply_vector(&first.own, along))))
        }
    }
}

/// What the size `constraint` of `plane` measures on the model, the same from every plane: the wall or
/// the round edge that has the diameter ([`solidcraft_doc::Document::round_part`]), or the two flat faces
/// of a width in one order. They are found by the names of what was picked, and the number has to be the
/// one the model has there. `None` where that isn't one wall, one edge or one face at each end.
fn measured(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, constraint: &str) -> Option<Vec<ReferencePart>> {
    let sketch = &now.sketch;
    let kind = &sketch.constraints.iter().find(|c| c.id == constraint)?.kind;
    let (shown, frame) = shown_on(s, plane)?;
    let (round, radius) = match *kind {
        ConstraintKind::Radius { c, value } => (round_curve(s, sketch, c)?, value),
        ConstraintKind::Diameter { c, value } => (round_curve(s, sketch, c)?, value / 2.0),
        ConstraintKind::LinearDiameter { p, l, value } => (about_centre_line(s, &shown, plane, sketch, &frame, p, l)?.0, value / 2.0),
        _ => return faces_apart(s, width(s, &shown, plane, sketch, kind, &frame)?, kind.value()?.abs()),
    };
    s.doc.round_part(&s.model, round.reference(), radius.abs()).map(|part| vec![part])
}

/// The flat faces at the two ends of a width, as [`width`] gives them, in one order whichever end comes
/// first. `None` where an end is on more than one, or they aren't `apart` from each other.
fn faces_apart(s: &Session, (along, ends): (Vec3, [(End<'_>, Vec<usize>); 2]), apart: f64) -> Option<Vec<ReferencePart>> {
    let state = s.model.state();
    let [one, other] = ends.map(|(end, faces)| {
        let [index] = *faces.as_slice() else { return None };
        let face = s.doc.face_reference(&s.model, &EdgePick::Index { body: end.body.to_owned(), index }, link_path(end.link)).ok()?;
        let (part, _) = s.doc.reference_shape(&s.model, Reference::Face(&face))?;
        let at = solidcraft_doc::apply_point(&solidcraft_doc::mat_inverse(&end.own)?, end.at);
        Some((part, at, on_body_tolerance(state.body(end.body)?.body.size())))
    });
    let ((one, from, reach), (other, to, other_reach)) = (one?, other?);
    let mut faces = vec![one, other];
    faces.sort_unstable();
    let found = distance_along(from.into(), along.into(), to.into()).abs();
    ((found - apart).abs() <= reach.max(other_reach)).then_some(faces)
}

/// The design with each part where it is shown, also after a move that isn't captured yet, and
/// the plane of `plane`'s sketch, in its part's frame: what the sketch is found again on
/// ([`super::sketch_project::refresh_detail`]).
pub(super) fn shown_on<'a>(s: &'a Session, plane: &AnnotationPlane) -> Option<(Cow<'a, Document>, Plane)> {
    let shown = super::sketch_project::placed_candidate(s, &s.doc);
    let frame = shown.annotation_sketch_plane(&shown.evaluation_values(), &s.model.state(), plane).ok()?;
    Some((shown, frame))
}

/// The axis, in the design's frame, of the round edge of the model that curve `c` of `plane`'s sketch
/// shows, or of the wall it is a section of. `None` where the model gives none: a sphere's outline is a
/// circle and no edge.
fn round_axis(s: &Session, shown: &Document, plane: &AnnotationPlane, sketch: &Sketch, frame: &Plane, c: usize) -> Option<Vec3> {
    let curve = sketch.curves.get(c)?;
    let link = sketch.link(curve.link.as_deref()?)?;
    let body = round_body(link)?;
    // The outline of a flat face is its edges, and a cylinder's or a cone's has only straight sides
    // besides: what is round there is an edge, though the link can have no name for it.
    let an_edge = || match model_face(s, link, body) {
        None => matches!(link.source, LinkSource::Edge { .. }),
        Some(face) => matches!(
            s.doc.reference_shape(&s.model, Reference::Face(&face)),
            Some((_, ReferenceShape::FlatFace(_) | ReferenceShape::CylinderFace(_) | ReferenceShape::ConeFace(_)))
        ),
    };
    // A model circle projects as a circle only where the plane is square to its axis. A frozen link
    // isn't found again, and its circle stays when the edge or its placement goes: the model has to
    // have the axis itself then, looked up below.
    let circle = matches!(curve.kind, CurveKind::Circle { .. } | CurveKind::Arc { .. });
    if circle && !link.frozen && an_edge() {
        // Through the part, as the way a width runs in [`size`].
        let own = solidcraft_doc::mat_inverse(&into_plane(s, shown, plane, link, body)?)?;
        return Some(solidcraft_doc::apply_vector(&placed(s, link, body)?, solidcraft_doc::apply_vector(&own, frame.normal())));
    }
    let of_edge = model_edge(s, sketch, link, body, c).and_then(|edge| s.doc.exact_axis(&s.model, Reference::Edge(&edge)));
    if let Some((_, axis)) = of_edge {
        return Some(axis);
    }
    // Without a name for the edge, what is round in the outline of a cylinder or a cone is about its
    // axis, and so is a circle that a section cuts it in. A torus is also cut in circles beside its axis.
    match s.doc.reference_shape(&s.model, Reference::Face(&curve_face(s, sketch, link, body, c)?))? {
        (_, ReferenceShape::CylinderFace(axis) | ReferenceShape::ConeFace(axis)) if circle => Some(axis),
        _ => None,
    }
}

/// A face or an edge of the model that a diameter is on, by its name there.
enum Round {
    Face(ModelFace),
    Edge(ModelEdge),
}

impl Round {
    fn reference(&self) -> Reference<'_> {
        match self {
            Round::Face(face) => Reference::Face(face),
            Round::Edge(edge) => Reference::Edge(edge),
        }
    }
}

/// The body whose faces and edges `link` has names for: one of them, or a section through it.
fn round_body(link: &Link) -> Option<&str> {
    match &link.source {
        LinkSource::Edge { body, .. } | LinkSource::Face { body, .. } => Some(body),
        LinkSource::Body { body } if is_section(link) => Some(body),
        _ => None,
    }
}

/// The edge of the model that curve `c` of `sketch` shows, or the face it is in the outline of where the
/// link has no name for the edge, or the one it lies on in a section.
fn round_curve(s: &Session, sketch: &Sketch, c: usize) -> Option<Round> {
    let link = sketch.link(sketch.curves.get(c)?.link.as_deref()?)?;
    let body = round_body(link)?;
    model_edge(s, sketch, link, body, c).map(Round::Edge).or_else(|| curve_face(s, sketch, link, body, c).map(Round::Face))
}

/// The round face or edge that point `p` of `plane`'s sketch is projected from, with its axis in the
/// design's frame, where line `l` there shows that axis: what a diameter from `p` about `l` is on and
/// round about. An axis that leans out of the plane is shown by its shadow there, and one square to the
/// plane by no line. `None` where the line lies elsewhere, or nothing round is at the point.
fn about_centre_line(
    s: &Session,
    shown: &Document,
    plane: &AnnotationPlane,
    sketch: &Sketch,
    frame: &Plane,
    p: usize,
    l: usize,
) -> Option<(Round, Vec3)> {
    let (a, b) = super::sketch::line_pts(sketch, l)?;
    let link = sketch.link(sketch.points.get(p)?.link.as_deref()?)?;
    let body = round_body(link)?;
    let own = solidcraft_doc::mat_inverse(&placed(s, link, body)?)?;
    let seen = into_plane(s, shown, plane, link, body)?;
    let reach = on_body_tolerance(s.model.state().body(body)?.body.size());
    let along = direction_between(frame.to_world(a).into(), frame.to_world(b).into())?;
    let drawn = |at: Vec3, axis: Vec3| {
        let at = frame.to_local(solidcraft_doc::apply_point(&seen, solidcraft_doc::apply_point(&own, at)));
        let axis = solidcraft_doc::apply_vector(&seen, solidcraft_doc::apply_vector(&own, axis));
        let shadow = direction_in_plane(frame, axis).map(|way| frame.dir_to_world(way));
        shadow.is_some_and(|way| directions_parallel(way.into(), along, PARALLEL_ANGLE))
            && foot(at, [a, b]).is_some_and(|foot| foot.dist(at) <= reach)
    };
    // Where a section's cylinder ends at a cone about the same axis, the diameter is the cylinder's: the
    // line that runs along the axis comes first.
    let beside = |curve: &usize| super::sketch::line_pts(sketch, *curve).is_some_and(|(from, to)| parallel([from, to], [a, b]));
    let (walls, others): (Vec<usize>, Vec<usize>) = ending_at(sketch, link, p).partition(beside);
    let of_face = model_face(s, link, body).map(Round::Face);
    of_face.into_iter().chain(walls.into_iter().chain(others).filter_map(|curve| round_curve(s, sketch, curve))).find_map(|round| {
        let (at, axis) = s.doc.exact_axis(&s.model, round.reference())?;
        drawn(at, axis).then_some((round, axis))
    })
}

/// One end of a distance: a point of a body in the body's own place, where the kernel reads it.
pub(super) struct End<'a> {
    link: &'a Link,
    pub body: &'a str,
    /// The way there from the frame the plane's sketch is projected in, its component's.
    pub own: Mat,
    /// The way from there into the design's frame, where the directions of faces and edges are read.
    placed: Mat,
    pub at: Vec3,
    /// No edge there is found by its name, though it is on one: `at` is where that was picked.
    by_pick: bool,
}

/// A distance on a plane as the exact model has it, its directions in the frame the plane's sketch is
/// projected in, its component's.
pub(super) struct Span<'a> {
    /// The way it runs.
    pub along: Vec3,
    /// Square to that: through the plane, and in it.
    pub through: Vec3,
    pub beside: Vec3,
    /// It runs from one end of an edge of the model, or of a projected face's outline, to its other end.
    pub one_edge: bool,
    pub ends: [End<'a>; 2],
}

/// What one end of a distance is measured to, in the plane's sketch.
#[derive(Clone, Copy)]
enum Taken {
    Point(usize),
    Line(usize),
}

/// The way the distance `kind` runs, in the frame [`Span`] gives it in, and each of its two ends with
/// the flat faces square to that way there. `None` when an end is on no such face.
fn width<'a>(
    s: &Session,
    shown: &Document,
    plane: &AnnotationPlane,
    sketch: &'a Sketch,
    kind: &ConstraintKind,
    frame: &Plane,
) -> Option<(Vec3, [(End<'a>, Vec<usize>); 2])> {
    let Span { along, ends, .. } = span(s, shown, plane, sketch, kind, frame)?;
    let ends = ends.map(|end| {
        let faces = flat_faces_at(s, &end, along);
        (end, faces)
    });
    ends.iter().all(|(_, faces)| !faces.is_empty()).then_some((along, ends))
}

/// The flat faces that plane dimension `constraint` measures between, those at each of its two ends,
/// also when they face the same way and their distance is a step and no size ([`not_a_size`]). `None`
/// for a dimension that doesn't run from one flat face square to it to another. A lost one has the
/// faces at the end that is still found, and none at one that isn't.
pub(super) fn faces_between(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, constraint: &str) -> Option<[Vec<ModelFace>; 2]> {
    let (sketch, c) = now.dimension(plane, constraint)?;
    let taken = ends_taken(sketch, &c.kind)?;
    // A circle's centre is on no face, though the circle was picked on one.
    if from_a_centre(sketch, &c.kind) || taken.iter().any(|taken| picked(sketch, *taken).is_none()) {
        return None;
    }
    // A lost one runs as it did when its plane was saved: one of its ends may have moved since.
    let lost = now.is_lost(constraint);
    let ran = if lost { &plane.sketch } else { sketch };
    let dir = way(ran, &ran.constraints.iter().find(|saved| saved.id == c.id)?.kind)?;
    // What went from an outline that is found again without it can only be told by its name.
    let gone = now.sketch.constraints.iter().all(|found| found.id != c.id);
    let (shown, frame) = shown_on(s, plane)?;
    let along = frame.dir_to_world(dir);
    let ends = taken.map(|taken| {
        let end = end(s, &shown, plane, sketch, &frame, dir, taken).filter(|end| now.finds(end.link) && !(gone && end.by_pick))?;
        let face = |index| s.doc.face_reference(&s.model, &EdgePick::Index { body: end.body.to_owned(), index }, link_path(end.link)).ok();
        Some(flat_faces_at(s, &end, along).into_iter().filter_map(face).collect::<Vec<_>>())
    });
    if ends.iter().any(|faces| faces.as_ref().map_or(!lost, Vec::is_empty)) {
        return None;
    }
    Some(ends.map(Option::unwrap_or_default))
}

/// The way from the own place of `body` into the design's frame, on the placement `link` reads.
fn placed(s: &Session, link: &Link, body: &str) -> Option<Mat> {
    let state = s.model.state();
    s.doc.body_frame_at(state.body(body)?, link_path(link)).ok()
}

/// The way from the own place of `body`, which `link` reads, into the frame that `plane`'s sketch is
/// projected in, its component's. A link with a placement of its own keeps the one it was read at;
/// any other reads the part where it is in `shown`, from the placement the component is active at, as
/// [`super::sketch_project::refresh_detail`] does.
fn into_plane(s: &Session, shown: &Document, plane: &AnnotationPlane, link: &Link, body: &str) -> Option<Mat> {
    let state = s.model.state();
    let body = state.body(body)?;
    let Some(placement) = &link.placement else {
        let frame = super::sketch_project::owner_frame(s, shown, plane.component);
        let inverse = solidcraft_doc::mat_inverse(&frame)?;
        return Some(solidcraft_doc::body_frame_in(shown, plane.component, &frame, &inverse, &[], body));
    };
    // A frozen link still has the placement it was read at when that is gone: nothing is there then.
    let at = s.doc.body_frame_at(body, &placement.source).ok()?;
    if let Some(seen) = placement.seen {
        return Some(seen);
    }
    let author = s.doc.placement_frame(&placement.author).ok()?;
    Some(solidcraft_doc::mat_mul(&solidcraft_doc::mat_inverse(&author)?, &at))
}

/// The distance `kind` measures on `plane`, whose sketch as the model has it now is `sketch`, with the
/// design and the plane's frame as [`shown_on`] gives them. `None` for another dimension, or one with
/// an end that isn't told on a model face, edge or corner.
pub(super) fn span<'a>(
    s: &Session,
    shown: &Document,
    plane: &AnnotationPlane,
    sketch: &'a Sketch,
    kind: &ConstraintKind,
    frame: &Plane,
) -> Option<Span<'a>> {
    let taken = ends_taken(sketch, kind)?;
    let dir = way(sketch, kind)?;
    // A line drawn between two corners, a section or another sketch's curve is no edge of the model.
    let projected = |link: &str| {
        sketch.link(link).is_some_and(|l| l.kind != LinkKind::Intersect && matches!(l.source, LinkSource::Edge { .. } | LinkSource::Face { .. }))
    };
    let one_edge = match taken {
        [Taken::Point(p), Taken::Point(q)] => sketch.curves.iter().any(|curve| {
            curve.kind.ends().is_some_and(|(a, b)| (a, b) == (p, q) || (a, b) == (q, p)) && curve.link.as_deref().is_some_and(projected)
        }),
        _ => false,
    };
    let [a, b] = taken.map(|taken| end(s, shown, plane, sketch, frame, dir, taken));
    Some(Span { along: frame.dir_to_world(dir), through: frame.normal(), beside: frame.dir_to_world(dir.perp()), one_edge, ends: [a?, b?] })
}

/// What the two ends of the distance `kind` of `sketch` are measured to. `None` for another dimension.
fn ends_taken(sketch: &Sketch, kind: &ConstraintKind) -> Option<[Taken; 2]> {
    match *kind {
        ConstraintKind::Distance { p, q, .. } | ConstraintKind::DistanceX { p, q, .. } | ConstraintKind::DistanceY { p, q, .. } => {
            Some([Taken::Point(p), Taken::Point(q)])
        }
        ConstraintKind::PointLineDistance { p, l, .. } => Some([Taken::Point(p), Taken::Line(l)]),
        ConstraintKind::Length { l, .. } => {
            let (a, b) = sketch.curves.get(l)?.kind.ends()?;
            Some([Taken::Point(a), Taken::Point(b)])
        }
        _ => None,
    }
}

/// The curves of `link`, a section, that lie at the ends of the distance `kind` of `sketch`. A line of a section
/// lies on one face and ends on others, so at its end the distance is to the line square to it, where
/// there is one, and not along the one it runs beside. `None` for a dimension that is no such distance.
pub(super) fn section_ends(sketch: &Sketch, link: &Link, kind: &ConstraintKind) -> Option<Vec<usize>> {
    let (taken, dir) = (ends_taken(sketch, kind)?, way(sketch, kind)?);
    let own = sketch.link_curves(&link.id);
    let uses = |curve: &usize, p: usize| sketch.curves.get(*curve).is_some_and(|c| c.kind.uses(p));
    let mut ends = Vec::new();
    for taken in taken {
        match taken {
            Taken::Line(l) => ends.push(l),
            Taken::Point(p) => {
                let (across, others): (Vec<usize>, Vec<usize>) =
                    own.iter().copied().filter(|curve| uses(curve, p)).partition(|curve| is_square(sketch, *curve, dir));
                ends.extend(if across.is_empty() { others } else { across });
            }
        }
    }
    Some(own.into_iter().filter(|curve| ends.contains(curve)).collect())
}

/// Whether curve `curve` of `sketch` is a line square to `dir`.
pub(super) fn is_square(sketch: &Sketch, curve: usize, dir: Vec2) -> bool {
    super::sketch::line_pts(sketch, curve).is_some_and(|(a, b)| parallel([a, b], [Vec2::default(), dir.perp()]))
}

/// The way the distance `kind` runs in `sketch`.
pub(super) fn way(sketch: &Sketch, kind: &ConstraintKind) -> Option<Vec2> {
    let DimFrame::Linear { dir, .. } = solidcraft_sketch::dim_frame(sketch, kind)? else { return None };
    Some(dir)
}

/// The link that `taken` is projected by, the body it reads and where it was picked there. `None` for
/// what isn't a face, an edge or a corner of the model, such as a line drawn on the plane.
fn picked(sketch: &Sketch, taken: Taken) -> Option<(&Link, &str, Vec3)> {
    let link = match taken {
        Taken::Point(p) => sketch.points.get(p)?.link.as_deref()?,
        Taken::Line(l) => sketch.curves.get(l)?.link.as_deref()?,
    };
    let link = sketch.links.iter().find(|l| l.id == link)?;
    let (LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at }) = &link.source else { return None };
    Some((link, body.as_str(), *at))
}

/// The point of the model that `taken`, one end of a distance along `dir` on `plane`, stands for, by
/// the edges its link projects there. Where an edge was picked says nothing of that: a pick on an
/// upright edge is halfway up it, and one on a face lies inside its outline.
///
/// - Every point of an edge that projects square to the distance is as far along it, so its middle
///   stands for the end: away from the corner, where other faces meet.
/// - Of any other edge it is the end that projects onto the measured point.
/// - A corner, an edge seen end on, and a square edge that isn't found by name, are where they were
///   picked.
fn end<'a>(s: &Session, shown: &Document, plane: &AnnotationPlane, sketch: &'a Sketch, frame: &Plane, dir: Vec2, taken: Taken) -> Option<End<'a>> {
    let (link, body, at) = picked(sketch, taken)?;
    let seen = into_plane(s, shown, plane, link, body)?;
    let own = solidcraft_doc::mat_inverse(&seen)?;
    let square = |curve: &usize| is_square(sketch, *curve, dir);
    let (across, others): (Vec<usize>, Vec<usize>) = match taken {
        Taken::Line(l) => (vec![l], Vec::new()),
        Taken::Point(p) => ending_at(sketch, link, p).partition(square),
    };
    let mut by_pick = false;
    let at = match taken {
        Taken::Point(p) if across.is_empty() && !others.is_empty() => {
            let measured = sketch.point(p)?;
            let reach = on_body_tolerance(s.model.state().body(body)?.body.size());
            let here = |corner: &Vec3| frame.to_local(solidcraft_doc::apply_point(&seen, *corner)).dist(measured) <= reach;
            others.iter().filter_map(|curve| edge_points(s, sketch, link, body, *curve)?.ends).flatten().find(here)?
        }
        _ => across.iter().find_map(|curve| edge_points(s, sketch, link, body, *curve)?.middle).unwrap_or_else(|| {
            by_pick = !across.is_empty();
            match link.placement {
                // A pick on one of several placements keeps its point in the body's own place, any other
                // in the frame of the plane's component.
                Some(_) => at,
                None => solidcraft_doc::apply_point(&own, at),
            }
        }),
    };
    Some(End { link, body, own, placed: placed(s, link, body)?, at, by_pick })
}

/// The curves of `link` in `sketch` with an end at point `p`.
fn ending_at(sketch: &Sketch, link: &Link, p: usize) -> impl Iterator<Item = usize> {
    let ends_here = move |curve: &usize| sketch.curves.get(*curve).and_then(|c| c.kind.ends()).is_some_and(|(a, b)| a == p || b == p);
    sketch.link_curves(&link.id).into_iter().filter(ends_here)
}

/// The face of `body` that `link` projects, by the name the link has for it.
fn model_face(s: &Session, link: &Link, body: &str) -> Option<ModelFace> {
    let (LinkSource::Face { .. }, Some(name)) = (&link.source, &link.face_name) else { return None };
    let origin_feature = s.model.state().body(body)?.feature;
    Some(ModelFace { body: body.to_owned(), origin_feature, name: name.clone(), path: link_path(link).to_vec() })
}

/// The face of `body` that curve `curve` of `link` comes from, by the name the link has for it: the one
/// the link projects, or the one the curve lies on in the section of a whole body.
fn curve_face(s: &Session, sketch: &Sketch, link: &Link, body: &str, curve: usize) -> Option<ModelFace> {
    if !is_section(link) {
        return model_face(s, link, body);
    }
    let on = curve_reference(sketch, link, curve)?;
    let origin_feature = s.model.state().body(body)?.feature;
    Some(ModelFace { body: on.body, origin_feature, name: on.name, path: on.path })
}

/// The exact points of the edge of `body` that curve `curve` of `link` was projected from. `None`
/// when the link has no name for it, or the name finds no one edge.
fn edge_points(s: &Session, sketch: &Sketch, link: &Link, body: &str, curve: usize) -> Option<EdgePoints> {
    s.doc.exact_edge_points(&s.model, &model_edge(s, sketch, link, body, curve)?)
}

/// The edge of `body` that curve `curve` of `link` was projected from, by the name the link has for
/// it: the point it was picked at may be a corner by now, or lie elsewhere on a part that was moved.
fn model_edge(s: &Session, sketch: &Sketch, link: &Link, body: &str, curve: usize) -> Option<ModelEdge> {
    // An intersection's curves are named by the faces they lie on.
    if link.kind == LinkKind::Intersect {
        return None;
    }
    let name = match (&link.source, &link.edge_name) {
        (LinkSource::Edge { .. }, Some(name)) => name,
        _ => link.curve_edges.get(sketch.link_curves(&link.id).iter().position(|c| *c == curve)?)?,
    };
    if name.is_empty() {
        return None;
    }
    let origin_feature = s.model.state().body(body)?.feature;
    Some(ModelEdge { body: body.to_owned(), origin_feature, name: name.clone(), path: link_path(link).to_vec() })
}

/// The flat faces at `end` that are square to `along`, a direction of the frame [`End::own`] starts
/// from.
fn flat_faces_at(s: &Session, end: &End<'_>, along: Vec3) -> Vec<usize> {
    let state = s.model.state();
    let Some(b) = state.body(end.body) else { return Vec::new() };
    let way = solidcraft_doc::apply_vector(&end.own, along);
    let square = |f: &usize| b.body.planar_face(*f).is_some_and(|plane| directions_parallel(plane.normal().into(), way.into(), PARALLEL_ANGLE));
    let faces = solidcraft_kernel::query::Query::of(&b.body).faces_at(end.at, on_body_tolerance(b.body.size()));
    faces.into_iter().map(|(_, face)| face).filter(square).collect()
}
