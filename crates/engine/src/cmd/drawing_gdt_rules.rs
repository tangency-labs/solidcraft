//! What a drawing's frames and datum features are on, for the rules the model's own frames are judged
//! by ([`super::annotation_rules`], #36558): a face picked in a view and in the model gets one answer.
//!
//! A pick is read on the design as its view draws it ([`ViewSessions`]): its configuration, its
//! position and its parts apart. A drawing picks no face that it shows edge-on, only the line that face
//! is seen as, so a line stands for the one face beside it that the view looks along
//! ([`Subject::Face`]). Where two could be it, which one isn't guessed ([`Unclear`]): that is said apart
//! from a tolerance that doesn't fit.

use std::collections::BTreeMap;

use cad_geom::affine::{PARALLEL_ANGLE, directions_parallel, line_plane_angle_deg, lines_angle_deg};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::centre_line::LineEnds;
use solidcraft_doc::drawing::dimension::{
    CentreEnd, Dimension, DimensionKind, ModelEdge, ModelFace, ModelPoint, Reference, ReferencePart, ReferenceShape, Resolved, Status,
};
use solidcraft_doc::drawing::gdt::{Choices, Controls, FeatureFrame, axis_takes, choices};
use solidcraft_doc::ids;
use solidcraft_geom::PlaneGeom;
use solidcraft_geom::gdt::{Characteristic, Feature, Standard, ZoneShape};
use solidcraft_kernel::api::Vec3;

use super::annotation::{plane_now, standard_of};
use super::annotation_advice::{DimensionEnd, Requirement, located, repeated};
use super::annotation_rules::{self as rules, Asked, Datum, Element, RULES, SAME_ANGLE, Shape, Verdict, judge};
use crate::Session;
use crate::drawing_view::ViewSessions;
use crate::schema::annotation::{AdvisoryKind, CheckKind};
use crate::schema::drawing_check::CheckedKind;
use crate::schema::drawing_gdt::{ModelFrameResult, UnclearResult, standard_word};

/// What `controls` of a drawing are of, told on their own view and found again by name on any other.
#[derive(Clone)]
enum Subject {
    Face(ModelFace),
    /// An edge whose faces the model doesn't give.
    Edge(ModelEdge),
    /// The axis of a whole round hole or boss, by the rim or wall it was picked by.
    Axis(Controls),
    /// A size dimension, by its id, and what it measures.
    Size(u64, Box<DimensionKind>),
    /// A face that has no name of its own.
    Unnamed(ReferenceShape),
    Unclear(Unclear),
    Unknown,
}

/// A line that more than one face of the part could be: why, and what each of them is.
#[derive(Clone)]
struct Unclear {
    why: String,
    shapes: Vec<ReferenceShape>,
}

/// Whether a view that looks along `look` sees a face of `shape` edge-on, as a line: `None` where the
/// model doesn't say what the face is.
fn seen_edge_on(shape: ReferenceShape, look: Vec3) -> Option<bool> {
    let within = |angle: Option<f64>| Some(angle? <= SAME_ANGLE);
    match shape {
        ReferenceShape::FlatFace(normal) => within(line_plane_angle_deg(look.into(), normal.into())),
        ReferenceShape::CylinderFace(axis) => within(lines_angle_deg(look.into(), axis.into())),
        ReferenceShape::ConeFace(_) | ReferenceShape::SphereFace | ReferenceShape::TorusFace(_) => Some(false),
        _ => None,
    }
}

/// What `edge` stands for in a view that looks along `look`: the one face beside it that the view can
/// be seeing as that line. With none seen edge-on each of them stays possible, as in an isometric view.
fn of_edge(on: &Session, edge: &ModelEdge, look: Option<Vec3>) -> Subject {
    let mut faces = on.doc.edge_faces(&on.model, edge);
    if faces.len() > 1
        && let Some(look) = look
        && faces.iter().any(|(_, shape)| seen_edge_on(*shape, look) != Some(false))
    {
        faces.retain(|(_, shape)| seen_edge_on(*shape, look) != Some(false));
    }
    match faces.as_slice() {
        [] => Subject::Edge(edge.clone()),
        [(Some(face), _)] => Subject::Face(face.clone()),
        [(None, shape)] => Subject::Unnamed(*shape),
        _ => {
            let shapes: Vec<ReferenceShape> = faces.iter().map(|(_, shape)| *shape).collect();
            let noun = |shape: &ReferenceShape| Element::unplaced(Shape::Model(*shape)).noun();
            let (first, others) = shapes.split_first().map_or(("a face", Vec::new()), |(first, others)| {
                (noun(first), others.iter().map(|other| if noun(other) == noun(first) { "another" } else { noun(other) }).collect())
            });
            let why = format!(
                "{first} meets {} in this line, and the view doesn't say which of them it stands for: pick it in a view that looks along that face",
                others.join(" and ")
            );
            Subject::Unclear(Unclear { why, shapes })
        }
    }
}

/// What `controls` of view `view` of `d` are of, read on `on`, the session the view draws from.
fn subject(on: &Session, d: &Drawing, view: u64, controls: &Controls) -> Subject {
    match controls {
        Controls::Edge { edge, .. } => of_edge(on, edge, d.resolve_view(view).ok().map(|view| view.basis.normal())),
        Controls::Face { face, .. } => Subject::Face(face.clone()),
        Controls::Axis(_) => Subject::Axis(controls.clone()),
        Controls::Dimension(id) => d.dimension(*id).map_or(Subject::Unknown, |dimension| Subject::Size(*id, Box::new(dimension.kind.clone()))),
    }
}

/// The exact face, axis or size `subject` is on `on`'s model.
fn element(on: &Session, subject: &Subject) -> Element {
    match subject {
        Subject::Face(face) => Element::of(on, Reference::Face(face)),
        Subject::Edge(edge) => Element::of(on, Reference::Edge(edge)),
        Subject::Axis(controls) => match controls.reference().map(|reference| round(on, reference)) {
            Some((shape, measured)) if !measured.is_empty() => Element::of_size("axis".into(), shape, measured),
            // Which wall it is of isn't told: it is no element another one can be compared with.
            Some((shape, _)) => Element::unplaced(shape),
            None => Element::UNKNOWN,
        },
        Subject::Size(id, kind) => {
            let (shape, measured) = size(on, kind);
            Element::of_size(ids::encode(*id), shape, measured)
        }
        Subject::Unnamed(shape) => Element::unplaced(Shape::Model(*shape)),
        Subject::Unclear(_) | Subject::Unknown => Element::UNKNOWN,
    }
}

/// The round feature `reference` is a wall or a rim of, and which wall or edge has its size.
fn round(on: &Session, reference: Reference<'_>) -> (Shape, Vec<ReferencePart>) {
    let axis = on.doc.exact_axis(&on.model, reference).map(|(_, axis)| axis);
    (Shape::Diameter(axis), on.doc.round_part_of(&on.model, reference).into_iter().collect())
}

/// What a size dimension of `kind` measures: a round feature, or the distance between two flat faces.
/// Unknown for any other, whose ends name corners and edges and no feature.
fn size(on: &Session, kind: &DimensionKind) -> (Shape, Vec<ReferencePart>) {
    match kind {
        DimensionKind::Radial { edge, .. } => round(on, Reference::Edge(edge)),
        DimensionKind::Cylinder { face } => round(on, Reference::Face(face)),
        DimensionKind::Sphere { .. } => (Shape::Diameter(None), Vec::new()),
        DimensionKind::Faces { a, b, .. } => {
            let [a, b] = [a, b].map(|face| on.doc.reference_shape(&on.model, Reference::Face(face)));
            match (a, b) {
                (Some((a, ReferenceShape::FlatFace(normal))), Some((b, ReferenceShape::FlatFace(_)))) => {
                    let mut faces = vec![a, b];
                    faces.sort_unstable();
                    (Shape::Width(normal), faces)
                }
                _ => (Shape::Unknown, Vec::new()),
            }
        }
        _ => (Shape::Unknown, Vec::new()),
    }
}

/// What each datum feature of `d` is, by its letters and told on its own view. Letters two of them
/// share name neither, as on the model.
fn datums_of(sessions: &mut ViewSessions<'_>, d: &Drawing) -> Vec<(String, Subject)> {
    let mut out: Vec<(String, Subject)> = Vec::new();
    for datum in &d.datum_features {
        match out.iter_mut().find(|(letters, _)| *letters == datum.letters) {
            Some((_, twice)) => *twice = Subject::Unknown,
            None => out.push((datum.letters.clone(), subject(sessions.of_view(d, datum.view), d, datum.view, &datum.controls))),
        }
    }
    out
}

fn known(on: &Session, datums: &[(String, Subject)]) -> Vec<Datum> {
    datums.iter().map(|(letters, subject)| Datum { letters: letters.clone(), element: element(on, subject) }).collect()
}

/// The model's own frames, each with what it is on and its component's standard, which it keeps on any
/// drawing.
fn model_frames(on: &Session) -> Vec<(Characteristic, Standard, ModelFrameResult, Element)> {
    let mut out = Vec::new();
    for plane in on.doc.annotations.planes.iter().filter(|plane| !plane.frames.is_empty()) {
        let (now, standard) = (plane_now(on, plane), standard_of(on, plane.component));
        out.extend(plane.frames.iter().map(|frame| {
            let result = ModelFrameResult {
                frame: frame.id,
                plane: plane.id,
                component: plane.component,
                characteristic: super::drawing_gdt::characteristic_word(frame.characteristic),
                standard: standard_word(standard).into(),
                text: frame.frame(standard).text().ok(),
                other_standard: false,
            };
            (frame.characteristic, standard, result, rules::element(on, plane, &now, &frame.controls))
        }));
    }
    out
}

/// A pick on a view, judged by the model's rules.
pub(super) struct Pick {
    /// What the grammar takes it for, unless a characteristic takes its axis.
    feature: Feature,
    surface: Element,
    /// The axis of the whole round hole or boss it is a rim or the wall of.
    axis: Option<Element>,
    unclear: Option<Unclear>,
    datums: Vec<Datum>,
    /// Whether `datums` are the ones the frame names, or each one it could.
    named: bool,
    model: Vec<ModelFrameResult>,
}

/// `controls` of view `view` of `d`, for a frame that names `letters` (none: any datum of the drawing).
/// Refused with why when the view's configuration or position can't be drawn.
pub(super) fn pick(s: &Session, d: &Drawing, view: u64, controls: &Controls, letters: &[String]) -> Result<Pick, String> {
    let resolved = d.resolve_view(view).map_err(|why| why.to_string())?;
    let mut sessions = ViewSessions::new(s);
    let datums = datums_of(&mut sessions, d);
    let on = sessions.of(&resolved).map_err(|why| why.to_string())?;
    let controls = controls.surface();
    let subject = subject(on, d, view, &controls);
    let surface = element(on, &subject);
    let whole = controls.reference().is_some_and(|reference| on.doc.whole_round(&on.model, reference).is_ok());
    let axis = whole.then(|| element(on, &Subject::Axis(controls.clone())));
    let sheet = d.gdt_standard_in_use();
    let same = |element: &Element| surface.on_same_feature(element) || axis.as_ref().is_some_and(|axis| axis.on_same_feature(element));
    let model = model_frames(on).into_iter().filter(|(.., element)| same(element));
    let model = model.map(|(_, standard, frame, _)| ModelFrameResult { other_standard: standard != sheet, ..frame }).collect();
    let known = known(on, &datums);
    let named = !letters.is_empty();
    let datums = if named { rules::named(&known, letters.iter().map(String::as_str)) } else { known };
    let unclear = if let Subject::Unclear(unclear) = subject { Some(unclear) } else { None };
    Ok(Pick { feature: d.controlled_feature(&controls), surface, axis, unclear, datums, named, model })
}

impl Pick {
    /// What a frame of `characteristic` is on, as adding one there reads it.
    fn on(&self, characteristic: Characteristic) -> (Feature, &Element) {
        match &self.axis {
            Some(axis) if axis_takes(characteristic) => (Feature::DerivedFeatureOfSize, axis),
            _ => (self.feature, &self.surface),
        }
    }

    pub(super) fn element(&self, characteristic: Characteristic) -> &Element {
        self.on(characteristic).1
    }

    /// What the grammar of `standard` allows on the pick, each type asked of what it would control.
    pub(super) fn grammar(&self, standard: Standard, characteristic: Characteristic) -> Choices {
        let own = self.on(characteristic).0;
        let mut found = choices(standard, own, characteristic);
        for (c, why) in &mut found.characteristics {
            let feature = self.on(*c).0;
            if feature != own {
                *why = choices(standard, feature, *c).characteristics.into_iter().find(|(of, _)| of == c).and_then(|(_, why)| why);
            }
        }
        found
    }

    /// What the rules say of a frame of `characteristic` with a zone of `zone`.
    pub(super) fn fits(&self, standard: Standard, characteristic: Characteristic, zone: ZoneShape) -> Verdict {
        let on = self.element(characteristic);
        let nameable = if self.named { Vec::new() } else { rules::nameable(&self.datums, on) };
        let datums = if self.named { &self.datums } else { &nameable };
        judged(standard, &Asked { characteristic, zone, on, datums, named: self.named }, self.unclear.as_ref())
    }

    pub(super) fn unclear(&self) -> Option<UnclearResult> {
        let unclear = self.unclear.as_ref()?;
        Some(UnclearResult {
            why: unclear.why.clone(),
            shapes: unclear.shapes.iter().map(|shape| Element::unplaced(Shape::Model(*shape)).word()).collect(),
        })
    }

    pub(super) fn into_model_frames(self) -> Vec<ModelFrameResult> {
        self.model
    }
}

/// What the rules say of `asked`. Where the line picked could be more than one face, that is why none
/// of them can tell.
fn judged(standard: Standard, asked: &Asked, unclear: Option<&Unclear>) -> Verdict {
    let mut verdict = judge(RULES, standard, asked);
    if let Some(unclear) = unclear
        && *asked.on == Element::UNKNOWN
    {
        verdict.unchecked.iter_mut().for_each(|(_, why)| why.clone_from(&unclear.why));
    }
    verdict
}

/// What the rules say of a saved frame, and why its standard isn't the model's.
pub(super) struct FrameVerdict {
    pub frame: u64,
    pub view: u64,
    pub verdict: Verdict,
    pub other_standard: Vec<String>,
}

/// What the rules say of each of `frames` of `d`, one view's after the other: of those that are found
/// and that the drawing's standard can write, as `annotation.check` asks it of the model's. Nothing
/// here refuses or changes a saved frame.
pub(super) fn verdicts<'d>(s: &Session, d: &'d Drawing, frames: impl Iterator<Item = &'d FeatureFrame>) -> Vec<FrameVerdict> {
    let mut by_view: BTreeMap<u64, Vec<&FeatureFrame>> = BTreeMap::new();
    for frame in frames.filter(|frame| d.check_frame(frame).is_ok()) {
        by_view.entry(frame.view).or_default().push(frame);
    }
    if by_view.is_empty() {
        return Vec::new();
    }
    let standard = d.gdt_standard_in_use();
    let mut sessions = ViewSessions::new(s);
    let datums = datums_of(&mut sessions, d);
    let mut out = Vec::new();
    for (view, frames) in by_view {
        let Ok(resolved) = d.resolve_view(view) else { continue };
        let Ok(on) = sessions.of(&resolved) else { continue };
        let (known, model) = (known(on, &datums), model_frames(on));
        for frame in frames {
            if !matches!(on.doc.resolve_controls(&on.model, d, &frame.controls).0, Status::Ok) {
                continue;
            }
            let subject = subject(on, d, view, &frame.controls);
            let element = element(on, &subject);
            let asked = Asked {
                characteristic: frame.characteristic,
                zone: frame.zone.shape,
                on: &element,
                datums: &rules::named(&known, frame.datums.iter().map(|datum| datum.identifier.as_str())),
                named: true,
            };
            let verdict = judged(standard, &asked, if let Subject::Unclear(unclear) = &subject { Some(unclear) } else { None });
            let others = model.iter().filter(|(c, theirs, _, of)| *c == frame.characteristic && *theirs != standard && of.on_same_feature(&element));
            let other_standard = others.map(|(_, _, on_model, _)| other_standard(standard, on_model)).collect();
            out.push(FrameVerdict { frame: frame.id, view, verdict, other_standard });
        }
    }
    out
}

/// How a drawing in `standard` and the model's `frame` on the same feature differ.
fn other_standard(standard: Standard, frame: &ModelFrameResult) -> String {
    let text = frame.text.as_ref().map(|text| format!(" ({text})")).unwrap_or_default();
    format!(
        "the drawing writes it in {}, and the model's frame {}{text} on the same feature is in {}: neither is read as the other",
        standard_word(standard),
        frame.frame,
        frame.standard
    )
}

/// One end of a distance, told on its own view.
#[derive(Clone)]
enum DrawnEnd {
    /// The centre of a round edge.
    Centre(ModelEdge),
    /// The flat faces there that are square to the distance.
    Faces(Vec<ModelFace>),
}

/// What `point` is of, for a distance that runs along `way` in the design.
fn end_at(on: &Session, point: &ModelPoint, way: Vec3) -> Option<DrawnEnd> {
    let ModelPoint::Body(point) = point else { return None };
    let mut edges = point.edges.iter().map(|name| ModelEdge {
        body: point.body.clone(),
        origin_feature: point.origin_feature,
        name: name.clone(),
        path: point.path.clone(),
    });
    if point.centre {
        return edges.next().map(DrawnEnd::Centre);
    }
    let square = |(face, shape): (Option<ModelFace>, ReferenceShape)| match shape {
        ReferenceShape::FlatFace(normal) if directions_parallel(normal.into(), way.into(), PARALLEL_ANGLE) => face,
        _ => None,
    };
    let mut faces: Vec<ModelFace> = Vec::new();
    for face in edges.flat_map(|edge| on.doc.edge_faces(&on.model, &edge)).filter_map(square) {
        if !faces.contains(&face) {
            faces.push(face);
        }
    }
    Some(DrawnEnd::Faces(faces))
}

/// What the two ends of dimension `dimension` of `d`, as `read` on `on`, are measured to: `None` for
/// another than a distance, and where an end is on nothing of the model.
fn drawn_ends(on: &Session, d: &Drawing, dimension: &Dimension, read: &Resolved) -> Option<[DrawnEnd; 2]> {
    use solidcraft_doc::drawing::measure::line_of;
    let (a, b, direction) = match &dimension.kind {
        DimensionKind::Linear { a, b, direction, .. } => (CentreEnd::Point(a.clone()), CentreEnd::Point(b.clone()), *direction),
        DimensionKind::Centres { a, b, direction, .. } => (a.clone(), b.clone(), *direction),
        _ => return None,
    };
    let [first, .., last] = *read.points.as_slice() else { return None };
    let basis = d.resolve_view(dimension.view).ok()?.basis;
    let way = basis.dir_to_world(line_of(&basis, first, last, direction).ok()?);
    let end = |end: &CentreEnd| match end {
        CentreEnd::Point(point) => end_at(on, point, way),
        CentreEnd::Mark(id) => d.centre_marks.iter().find(|mark| mark.id == *id).map(|mark| DrawnEnd::Centre(mark.edge.clone())),
        CentreEnd::LineEnd { line, end } => match &d.centre_lines.iter().find(|of| of.id == *line)?.runs {
            LineEnds::Points { a, b } => end_at(on, if *end == 0 { a } else { b }, way),
            LineEnds::Between { .. } => None,
        },
        CentreEnd::Edge(edge) => match of_edge(on, edge, Some(basis.normal())) {
            Subject::Face(face) => Some(DrawnEnd::Faces(vec![face])),
            _ => None,
        },
        CentreEnd::Line(_) | CentreEnd::Circle(_) => None,
    };
    Some([end(&a)?, end(&b)?])
}

/// The faces and edges `end` is on `on`'s model.
fn found_end(on: &Session, end: &DrawnEnd) -> DimensionEnd {
    match end {
        DrawnEnd::Centre(edge) => DimensionEnd { centre: on.doc.round_part_of(&on.model, Reference::Edge(edge)), faces: Vec::new() },
        DrawnEnd::Faces(faces) => {
            let part = |face| on.doc.reference_shape(&on.model, Reference::Face(face)).map(|(part, _)| part);
            DimensionEnd { centre: None, faces: faces.iter().filter_map(part).collect() }
        }
    }
}

/// Something a drawing says twice or for nothing ([`super::annotation_advice`]).
pub(super) struct Advice {
    pub kind: AdvisoryKind,
    pub object: (CheckedKind, u64),
    pub view: u64,
    pub why: String,
}

/// What the frames, datum features and dimensions of `d` say twice or for nothing, by the rules of
/// [`super::annotation_advice`]: of the dimensions and frames that `read`, asked with their kind, id and
/// view, says the check reads. Views of one configuration are compared with each other, whichever sheet
/// they are on, and never with those of another, where a face can have other tolerances.
pub(super) fn advice(s: &Session, d: &Drawing, read: impl Fn(CheckedKind, u64, u64) -> bool) -> Vec<Advice> {
    let mut out = Vec::new();
    for datum in d.datum_features.iter().filter(|datum| d.frames_naming(&datum.letters).is_empty()) {
        let why = format!("no frame on the drawing names datum {}", datum.letters);
        out.push(Advice { kind: AdvisoryKind::UnusedDatum, object: (CheckedKind::DatumFeature, datum.id), view: datum.view, why });
    }
    let mut sessions = ViewSessions::new(s);
    // By configuration, each told on its own view.
    let mut frames: BTreeMap<Option<u64>, Vec<(&FeatureFrame, Subject)>> = BTreeMap::new();
    for frame in d.feature_frames.iter().filter(|frame| d.check_frame(frame).is_ok()) {
        let Ok(view) = d.resolve_view(frame.view) else { continue };
        let configuration = sessions.choice(&view).configuration();
        let Ok(on) = sessions.of(&view) else { continue };
        if matches!(on.doc.resolve_controls(&on.model, d, &frame.controls).0, Status::Ok) {
            frames.entry(configuration).or_default().push((frame, subject(on, d, frame.view, &frame.controls)));
        }
    }
    if frames.is_empty() {
        return out;
    }
    let toleranced = |dimension: &&Dimension| {
        matches!(dimension.kind, DimensionKind::Linear { .. } | DimensionKind::Centres { .. })
            && (dimension.tolerance.is_some() || dimension.tolerance_from.is_some())
            && read(CheckedKind::Dimension, dimension.id, dimension.view)
    };
    let mut dimensions: BTreeMap<Option<u64>, Vec<(&Dimension, [DrawnEnd; 2])>> = BTreeMap::new();
    for dimension in d.dimensions.iter().map(|dimension| &**dimension).filter(toleranced) {
        let Ok(view) = d.resolve_view(dimension.view) else { continue };
        let configuration = sessions.choice(&view).configuration();
        let Ok(on) = sessions.of(&view) else { continue };
        let Some(shown) = on.doc.resolve_dimensions(&on.model, d, &[dimension.id]).ok().and_then(|all| all.into_iter().next()) else { continue };
        if shown.shows.tolerance.is_some()
            && let Some(ends) = drawn_ends(on, d, dimension, &shown)
        {
            dimensions.entry(configuration).or_default().push((dimension, ends));
        }
    }
    let standard = d.gdt_standard_in_use();
    let datums = datums_of(&mut sessions, d);
    for (configuration, frames) in frames {
        let Some((first, _)) = frames.first() else { continue };
        let on = sessions.of_view(d, first.view);
        let known = known(on, &datums);
        let name = |frame: &FeatureFrame| match frame.frame(standard).text() {
            Ok(text) => format!("frame {} ({text})", ids::encode(frame.id)),
            Err(_) => format!("frame {}", ids::encode(frame.id)),
        };
        let asked: Vec<Requirement> = frames
            .iter()
            .map(|(frame, subject)| Requirement {
                frame: frame.id,
                host: frame.view,
                characteristic: frame.characteristic,
                zone: &frame.zone,
                references: &frame.datums,
                filters: &[],
                on: element(on, subject),
                datums: rules::named(&known, frame.datums.iter().map(|datum| datum.identifier.as_str())),
                name: name(frame),
            })
            .collect();
        for (dimension, ends) in dimensions.remove(&configuration).unwrap_or_default() {
            if let Some(why) = located(&asked, &ends.map(|end| found_end(on, &end))) {
                let object = (CheckedKind::Dimension, dimension.id);
                out.push(Advice { kind: AdvisoryKind::TolerancedLocation, object, view: dimension.view, why });
            }
        }
        let mut repeated = repeated(&asked);
        for (frame, _) in &frames {
            if let Some(why) = repeated.remove(&frame.id).filter(|_| read(CheckedKind::FeatureFrame, frame.id, frame.view)) {
                out.push(Advice { kind: AdvisoryKind::RepeatedControl, object: (CheckedKind::FeatureFrame, frame.id), view: frame.view, why });
            }
        }
    }
    out
}

/// The finding `drawing.check` lists for rule `kind`, by the name `annotation.check` gives it.
pub(super) fn finding_kind(kind: CheckKind) -> Option<crate::schema::drawing_check::FindingKind> {
    use crate::schema::drawing_check::FindingKind as F;
    Some(match kind {
        CheckKind::ShapeMismatch => F::ShapeMismatch,
        CheckKind::SelfDatum => F::SelfDatum,
        CheckKind::AngleMismatch => F::AngleMismatch,
        CheckKind::NoDatumAxis => F::NoDatumAxis,
        CheckKind::ZoneShape => F::ZoneShape,
        _ => return None,
    })
}
