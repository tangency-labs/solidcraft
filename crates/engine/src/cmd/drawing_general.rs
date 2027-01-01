//! Which tolerance holds for a dimension of a drawing (#36553): the one it shows, else the general one of
//! the component it measures, by the rule [`super::annotation_general`] has for the model's dimensions.
//! A sheet writes the general tolerance once, in its title block
//! ([`crate::title_block_text`]), and never beside a dimension.

use cad_geom::axis_geom::length_direction;
use solidcraft_doc::annotations::AnnotationId;
use solidcraft_doc::annotations::general::{Applies, Covers, Measured};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::dimension::{Dimension, DimensionKind, EdgePick, LabelKind, ModelDimension, Reference, ReferencePart, Resolved};
use solidcraft_doc::drawing::measure::LinearDirection;
use solidcraft_doc::model_ref::{ModelFace, ModelPoint};
use solidcraft_kernel::api::record::{Plane, Vec2, Vec3};

use super::annotation_check::face_opposite_ways;
use super::annotation_general::{Allowed, Facts, effective, role};
use super::annotation_rules::flat_faces_square_to;
use crate::Session;
use crate::schema::annotation_general::EffectiveTolerance;

/// The way a dimension in a view through `basis` runs between two `points` of the design.
pub(super) fn runs_along(direction: &LinearDirection, basis: &Plane, points: &[Vec3]) -> Option<Vec3> {
    let along = match *direction {
        LinearDirection::Horizontal => Some(Vec2::new(1.0, 0.0)),
        LinearDirection::Vertical => Some(Vec2::new(0.0, 1.0)),
        LinearDirection::Along(along) => Some(along),
        LinearDirection::Aligned => None,
    };
    length_direction(basis, along, points.first_chunk().copied())
}

/// Which tolerance holds for `dimension` of `d`, which reads as `r` on the model of `s`, the design its
/// view draws from. None while the component it measures has no general tolerance, for a chain or a set of
/// them, which have one each, and for one on a flat pattern, which isn't the part the tolerance is for.
pub(super) fn on_sheet(s: &Session, d: &Drawing, dimension: &Dimension, r: &Resolved) -> Option<EffectiveTolerance> {
    if matches!(dimension.kind, DimensionKind::Chain { .. } | DimensionKind::Baseline { .. } | DimensionKind::Ordinate { .. })
        || dimension.kind.flat_body().is_some()
    {
        return None;
    }
    let component = component(s, d, dimension);
    let general = s.doc.annotations.general_of(component)?;
    let (covers, on) = drawn_as(s, d, dimension, r);
    let angle = dimension.kind.is_angle();
    let nominal = r.measured.map(|m| m.value);
    let measured = Measured { nominal, covers, role: role(r.shows.role), toleranced: r.shows.tolerance.is_some() };
    let applies = general.dimension(&measured);
    let own = match (&dimension.tolerance_from, &r.followed) {
        (Some(ModelDimension::Sketch { sketch, constraint }), Some(theirs)) if *theirs == r.shows => {
            AnnotationId::Dimension { plane: *sketch, constraint: constraint.clone() }.to_string()
        }
        _ => solidcraft_doc::ids::encode(dimension.id),
    };
    let radius = match dimension.kind {
        DimensionKind::Radial { diameter, .. } => !diameter,
        DimensionKind::Sphere { .. } => r.label == Some(LabelKind::SphericalRadius),
        DimensionKind::Torus { .. } => true,
        _ => false,
    };
    let mut out = effective(applies, Some(general), &measured, angle, radius, (&own, r.shows.tolerance.as_ref()));
    if matches!(applies, Applies::Own | Applies::General(_)) {
        let by = if let Applies::General(by) = applies { Some(by) } else { None };
        let allowed = Allowed::of(r.shows.tolerance.as_ref(), by, nominal, radius);
        out.conflicts = Facts::of(s, component).others_on(&on, &own, allowed.as_ref());
    }
    // What a person reads off the paper can be in another range than the model's own number.
    if let (Applies::General(by), Some(value), false) = (applies, nominal, angle) {
        let printed = dimension.shown_mm(d, s.doc.drawing_units(d), value);
        if general.dimension(&Measured { nominal: Some(printed), ..measured }) != Applies::General(by) {
            out.conflicts.push(format!("the sheet shows it rounded, and that number is in another range of general/{} than the model's", general.id));
        }
    }
    Some(out)
}

/// What `dimension` of `d` is taken from on the model: what it names there, and what the centre marks, centre lines
/// and pitch circles are on that it measures.
fn taken_from<'a>(d: &'a Drawing, dimension: &'a Dimension) -> Vec<Reference<'a>> {
    let mut from = dimension.kind.references();
    for id in dimension.kind.centre_annotations() {
        from.extend(d.centre_mark(id).map(|mark| Reference::Edge(&mark.edge)));
        from.extend(d.centre_line(id).into_iter().flat_map(|line| line.runs.references()));
        from.extend(d.centre_circle(id).into_iter().flat_map(|circle| &circle.holes).map(Reference::Edge));
    }
    from
}

/// The component `dimension` measures. For one between two parts that is what its sheet documents.
fn component(s: &Session, d: &Drawing, dimension: &Dimension) -> u64 {
    let state = s.model.state();
    let mut of = taken_from(d, dimension).into_iter().filter_map(|r| state.body(r.body()).map(|b| s.doc.model_body_component(b)));
    let first = of.next();
    let sheet = || {
        let on = d.view(dimension.view)?.sheet;
        d.sheets.iter().find(|sheet| sheet.id == on)?.documents.map(|documents| documents.component)
    };
    first.filter(|first| of.all(|other| other == *first)).or_else(sheet).unwrap_or(0)
}

/// What `dimension` counts as, and what of the model it measures, to know another of the same feature.
fn drawn_as(s: &Session, d: &Drawing, dimension: &Dimension, r: &Resolved) -> (Option<Covers>, Vec<ReferencePart>) {
    let radius = |diameter: bool| r.measured.map(|m| if diameter { m.value / 2.0 } else { m.value }).unwrap_or_default();
    let round = |on: Reference<'_>, diameter: bool| s.doc.round_part(&s.model, on, radius(diameter)).into_iter().collect();
    match &dimension.kind {
        kind if kind.is_angle() => (Some(Covers::Angles), Vec::new()),
        DimensionKind::Radial { edge, diameter, .. } => (Some(Covers::Sizes), round(Reference::Edge(edge), *diameter)),
        DimensionKind::Cylinder { face } => (Some(Covers::Sizes), round(Reference::Face(face), true)),
        DimensionKind::Sphere { .. } | DimensionKind::Torus { .. } => (Some(Covers::Sizes), Vec::new()),
        DimensionKind::Pitch { .. } | DimensionKind::Centres { .. } | DimensionKind::Silhouettes { .. } => (Some(Covers::Distances), Vec::new()),
        DimensionKind::Linear { a, b, .. } if [a, b].iter().any(|end| end.is_centre() || matches!(end, ModelPoint::Centre(_))) => {
            (Some(Covers::Distances), Vec::new())
        }
        DimensionKind::Faces { a, b, .. } => between(s, std::slice::from_ref(a), std::slice::from_ref(b)),
        DimensionKind::Linear { a, b, direction, .. } => ends(s, d, dimension, r, direction, [a.references(), b.references()]),
        DimensionKind::Length { edge, direction, .. } => {
            ends(s, d, dimension, r, direction, [vec![Reference::Edge(edge)], vec![Reference::Edge(edge)]])
        }
        _ => (None, Vec::new()),
    }
}

/// A length from the faces `one` to the faces `other`.
fn between(s: &Session, one: &[ModelFace], other: &[ModelFace]) -> (Option<Covers>, Vec<ReferencePart>) {
    let covers = face_opposite_ways(s, one, other).map(|opposite| if opposite { Covers::Sizes } else { Covers::Distances });
    let part = |faces: &[ModelFace]| match faces {
        [face] => s.doc.reference_shape(&s.model, Reference::Face(face)).map(|(part, _)| part),
        _ => None,
    };
    let mut on = part(one).zip(part(other)).map(|(a, b)| vec![a, b]).unwrap_or_default();
    on.sort_unstable();
    (covers, on)
}

/// A length along `direction` between two points, each on what its `references` name: by the flat faces
/// square to it there.
fn ends(
    s: &Session,
    d: &Drawing,
    dimension: &Dimension,
    r: &Resolved,
    direction: &LinearDirection,
    references: [Vec<Reference<'_>>; 2],
) -> (Option<Covers>, Vec<ReferencePart>) {
    let faces = || {
        let along = runs_along(direction, &d.resolve_view(dimension.view).ok()?.basis, &r.points)?;
        let state = s.model.state();
        let at = |point: Vec3, references: &[Reference<'_>]| -> Option<Vec<ModelFace>> {
            let on = references.first()?;
            let own = solidcraft_doc::mat_inverse(&s.doc.body_frame_at(state.body(on.body())?, on.path()).ok()?)?;
            let (point, way) = (solidcraft_doc::apply_point(&own, point), solidcraft_doc::apply_vector(&own, along));
            let face = |index| s.doc.face_reference(&s.model, &EdgePick::Index { body: on.body().to_owned(), index }, on.path()).ok();
            Some(flat_faces_square_to(s, on.body(), point, way).into_iter().filter_map(face).collect())
        };
        let [first, second] = &references;
        Some((at(*r.points.first()?, first)?, at(*r.points.get(1)?, second)?))
    };
    faces().map_or((None, Vec::new()), |(one, other)| between(s, &one, &other))
}
