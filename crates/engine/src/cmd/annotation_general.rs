//! The general tolerance of a component (#36553): `annotation.general.set`, `.clear` and `.inspect`, and
//! which tolerance holds for a dimension or a face, for them and for `annotation.list`,
//! `annotation.query`, `annotation.check` and a drawing.
//!
//! What a dimension takes is [`solidcraft_doc::annotations::general`]'s to say. Here the model tells it
//! what the dimension is: a size, a distance or an angle ([`super::annotation_check::counts_as`]), its
//! length now, and which others are of the same feature. What a face takes is told here: the general
//! surface profile, unless the face is left out or has a surface profile of its own.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use serde_json::Value;
use solidcraft_doc::annotations::general::{Applies, Covers, GeneralSurface, Measured, NotCovered, Unknown, in_order};
use solidcraft_doc::annotations::{AnnotationId, AnnotationPlane, Annotations, GeneralSpecification, ModelControls};
use solidcraft_doc::display_units::DecimalMarker;
use solidcraft_doc::drawing::dimension::{EdgePick, Reference, ReferencePart};
use solidcraft_doc::model_ref::ModelFace;
use solidcraft_doc::sketch_pmi::{End, On, SketchPmi};
use solidcraft_doc::tolerance::{GeneralTolerance, RangeRow, Role};
use solidcraft_geom::gdt::{Characteristic, DatumReference, Zone, ZoneShape};
use solidcraft_kernel::query::Query;
use solidcraft_sketch::{Constraint, ConstraintKind, DimensionRole, DimensionTolerance as Own};

use super::CommandSpec;
use super::annotation::{PlaneNow, datums, dimension_text, has_component, json, plane_now, standard_of};
use super::annotation_check::{counts_as, face_opposite_ways, kind_of, plane_finding};
use super::annotation_coverage::{blocked, checked};
use super::annotation_query::tolerance_result;
use super::annotation_rules::element;
use crate::params::bad;
use crate::schema::annotation::{CheckFinding, CheckKind, CheckedRecord, Outcome, ReferenceResult, UncheckedResult};
use crate::schema::annotation_general::{
    CoveredCount, DimensionTolerance, EffectiveTolerance, ExceptParam, FacesResult, GeneralChange, GeneralClearParams, GeneralInspectParams,
    GeneralRequirement, GeneralResult, GeneralSetParams, GeneralSummary, MovedResult, RangeParam, Reason, Source, SurfaceParam, TableParam,
};
use crate::schema::annotation_query::{ToleranceResult, Unit};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session};

const SET: &str = "annotation.general.set";
const CLEAR: &str = "annotation.general.clear";
const INSPECT: &str = "annotation.general.inspect";

const SET_CONTRACT: TypedContract<GeneralSetParams> = TypedContract::new();
const CLEAR_CONTRACT: TypedContract<GeneralClearParams> = TypedContract::new();
const INSPECT_CONTRACT: TypedContract<GeneralInspectParams> = TypedContract::new();

/// The largest table file read, in bytes: 64 ranges take less than a kilobyte.
const MAX_FILE_BYTES: usize = 64 * 1024;
/// The most faces, and the most dimensions a change moves, that a reply names.
const LISTED_FACES: usize = 20;
const LISTED_DIMENSIONS: usize = 100;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(SET, "Set General Tolerance", crate::checked!("annotation.general.set", set))
        .icon("drawing_gdt").contract(&SET_CONTRACT).output(output_schema_for::<GeneralChange>)
        .params("component?: id (default 0, the root); standard?: iso2768_1_1989|iso2768_2026|iso22081_2021|null; sizes?: {unit? (default: the design's), ranges: [{up_to?, deviation}] going up, ends and deviations in unit, angle_deg?} | null, or path?: a CSV with the header up_to_mm,deviation_mm (any length unit), a row for each range and a row angle_deg,<value>; applies_to?: [sizes|distances|angles] (a new one: sizes, and angles when it has a value for them); surface?: {tolerance_mm, datums?: [{letters, material?}], except?: [faces]} | null, a surface profile for every face without one of its own; text?: one line | null, which gives no values; dry_run? → {component, id, changed, text, covered: {general, own, needs_none, none, unchecked}, gains?, loses?: {count, first: the dimensions that take one from it now, or no more}, faces?, notes?, attention?}. The component's general tolerance: what a dimension or a face without a tolerance of its own takes. What is given changes, null takes it away, what is left out stays. A tolerance of its own always goes first, and an exact or auxiliary dimension takes none. A size is of one feature (a diameter, the width between two opposite faces), a distance any other length. ISO 2768:2026 and ISO 22081:2021 don't apply to distances: with one of them distances can't be chosen, and naming one takes them out. No table of a standard is built in. Values are worked out when read and never saved. One undo step if changed."),
    CommandSpec::new(CLEAR, "Clear General Tolerance", crate::checked!("annotation.general.clear", clear))
        .icon("delete").contract(&CLEAR_CONTRACT).output(output_schema_for::<GeneralChange>)
        .params("component?: id (default 0); dry_run? → removed, and loses: the dimensions that took theirs from it. One undo step."),
    CommandSpec::new(INSPECT, "Inspect General Tolerance", crate::checked!("annotation.general.inspect", inspect))
        .icon("inspect").noundo().read_only().contract(&INSPECT_CONTRACT).output(output_schema_for::<GeneralResult>)
        .params("component?: id (default 0) → {component, id?, record?, text?, dimensions: [{id, text, effective: {from: own|general|exact|auxiliary|none|unchecked, id?, reason, counts_as?, deviation?, upper?, lower?, unit, why, conflicts?, unchecked?}}], covered, faces?: {count, first}, attention?, unchecked?}: the component's general tolerance and which tolerance holds for each of its dimensions, on annotation planes and those of ordinary sketches that have a tolerance or are exact. id is left out where the component has none. Read-only."),
];

/// One dimension of a component as the general tolerance reads it, whatever the general one is.
struct Fact {
    /// [`AnnotationId::Dimension`], a sketch's dimension with the sketch in place of the plane.
    id: String,
    /// The annotation plane, and whether what it lies on is found; or else the sketch.
    plane: Option<(u64, bool)>,
    sketch: Option<u64>,
    constraint: String,
    text: Option<String>,
    measured: Measured,
    angle: bool,
    radius: bool,
    own: Option<Own>,
    /// What it measures on the model, to know two dimensions of one feature; empty where that isn't told.
    on: Vec<ReferencePart>,
}

/// What a tolerance lets a dimension's feature be, so that two dimensions of one feature can be held against
/// each other: from and to, of the diameter where a radius is measured. A fit is its code, and where what is
/// measured isn't found the tolerance stands as it is saved.
#[derive(Clone, Debug)]
pub(super) enum Allowed {
    Between([f64; 2]),
    Said(Own),
}

impl Allowed {
    /// What `own` allows of a dimension that reads `nominal`, or else `by` both ways, the general tolerance's.
    pub(super) fn of(own: Option<&Own>, by: Option<f64>, nominal: Option<f64>, radius: bool) -> Option<Allowed> {
        let whole = if radius { 2.0 } else { 1.0 };
        let around = |nominal: f64, [minus, plus]: [f64; 2]| Allowed::Between([nominal.abs() - minus, nominal.abs() + plus].map(|v| v * whole));
        match (own, nominal) {
            (Some(Own::Limits { upper, lower }), _) => Some(Allowed::Between([lower * whole, upper * whole])),
            (Some(Own::PlusMinus { plus, minus }), Some(nominal)) => Some(around(nominal, [*minus, *plus])),
            (Some(own), _) => Some(Allowed::Said(own.clone())),
            (None, nominal) => Some(around(nominal?, [by?; 2])),
        }
    }

    fn is(&self, other: &Allowed) -> bool {
        match (self, other) {
            (Allowed::Between(a), Allowed::Between(b)) => a.iter().zip(b).all(|(a, b)| (a - b).abs() <= solidcraft_geom::EPS),
            (Allowed::Said(a), Allowed::Said(b)) => a == b,
            _ => false,
        }
    }
}

/// The dimensions of one component: those on its annotation planes, then those of ordinary sketches that
/// are part of the design's PMI.
pub(super) struct Facts(Vec<Fact>);

/// What a dimension is drawn on: an annotation plane, with whether what that lies on is found, or an
/// ordinary sketch.
enum On3d {
    Plane { id: u64, found: bool },
    Sketch(u64),
}

pub(super) fn role(role: DimensionRole) -> Role {
    match role {
        DimensionRole::Normal => Role::Normal,
        DimensionRole::Auxiliary => Role::Auxiliary,
        DimensionRole::Exact => Role::Exact,
    }
}

impl Fact {
    fn new(s: &Session, on: On3d, c: &Constraint, nominal: Option<f64>, covers: Option<Covers>, parts: Vec<ReferencePart>) -> Fact {
        let scale = solidcraft_doc::display_units::unit_scale(&s.doc.units).0;
        let (of, plane, sketch) = match on {
            On3d::Plane { id, found } => (id, Some((id, found)), None),
            On3d::Sketch(id) => (id, None, Some(id)),
        };
        Fact {
            id: AnnotationId::Dimension { plane: of, constraint: c.id.clone() }.to_string(),
            plane,
            sketch,
            constraint: c.id.clone(),
            text: nominal.map(|value| dimension_text(c, value, scale)),
            measured: Measured { nominal, covers, role: role(c.role), toleranced: c.tolerance.is_some() },
            angle: c.kind.is_angle(),
            radius: matches!(c.kind, ConstraintKind::Radius { .. }),
            own: c.tolerance.clone(),
            on: parts,
        }
    }

    fn of_sketch(s: &Session, d: &SketchPmi) -> Fact {
        let c = &d.dimension;
        let covers = match &d.on {
            _ if c.kind.is_angle() => Some(Covers::Angles),
            Ok(on) => sketch_counts_as(s, on),
            Err(_) => None,
        };
        let one = |faces: &[ModelFace]| match faces {
            [face] => s.doc.reference_shape(&s.model, Reference::Face(face)).map(|(part, _)| part),
            _ => None,
        };
        let on = match &d.on {
            Ok(On::Round(faces)) => {
                let radius = match c.kind {
                    ConstraintKind::Radius { value, .. } => Some(value),
                    _ => c.kind.value().map(|v| v / 2.0),
                };
                let wall = faces.first().zip(radius).and_then(|(face, r)| s.doc.round_part(&s.model, Reference::Face(face), r.abs()));
                wall.into_iter().collect()
            }
            Ok(On::Between(End::Flat(from), End::Flat(to))) => {
                let mut parts: Vec<ReferencePart> = one(from).zip(one(to)).map(|(a, b)| vec![a, b]).unwrap_or_default();
                parts.sort_unstable();
                parts
            }
            _ => Vec::new(),
        };
        Fact::new(s, On3d::Sketch(d.sketch), c, c.kind.value().filter(|_| d.on.is_ok()), covers, on)
    }

    /// Which tolerance holds for it with `general`, its component's.
    fn effective(&self, component: u64, general: Option<&GeneralSpecification>) -> EffectiveTolerance {
        let applies = match general {
            Some(general) => general.dimension(&self.measured),
            None => Annotations::default().dimension_tolerance(component, &self.measured),
        };
        effective(applies, general, &self.measured, self.angle, self.radius, (&self.id, self.own.as_ref()))
    }

    /// What the tolerance that holds for it with `general` allows.
    fn allowed(&self, general: Option<&GeneralSpecification>) -> Option<Allowed> {
        let by = match general.map(|general| general.dimension(&self.measured)) {
            Some(Applies::General(by)) => Some(by),
            _ => None,
        };
        Allowed::of(self.own.as_ref(), by, self.measured.nominal, self.radius)
    }
}

/// What an ordinary sketch's dimension on `on` counts as.
pub(crate) fn sketch_counts_as(s: &Session, on: &On) -> Option<Covers> {
    match on {
        On::Round(_) => Some(Covers::Sizes),
        On::Angle(..) => Some(Covers::Angles),
        On::Between(End::Flat(from), End::Flat(to)) => {
            face_opposite_ways(s, from, to).map(|opposite| if opposite { Covers::Sizes } else { Covers::Distances })
        }
        On::Between(..) => Some(Covers::Distances),
    }
}

/// `applies`, what holds for `measured` with `general`, as a reply says it. `own` is the dimension's id and
/// its own tolerance.
pub(crate) fn effective(
    applies: Applies,
    general: Option<&GeneralSpecification>,
    measured: &Measured,
    angle: bool,
    radius: bool,
    (id, own): (&str, Option<&Own>),
) -> EffectiveTolerance {
    // What the solver leaves behind the ninth place isn't the design's.
    let shown = |v: f64| (if angle { v.to_degrees() } else { v } * 1e9).round() / 1e9;
    let named = general.map(|g| AnnotationId::General(g.id).to_string());
    let of = named.clone().unwrap_or_default();
    let (mut from, mut upper, mut lower, mut deviation) = (Source::None, None, None, None);
    let (reason, why) = match applies {
        Applies::Own => {
            from = Source::Own;
            match own {
                Some(Own::PlusMinus { plus, minus }) => {
                    (upper, lower) = (measured.nominal.map(|n| shown(n + plus)), measured.nominal.map(|n| shown(n - minus)));
                }
                Some(Own::Limits { upper: most, lower: least }) => (upper, lower) = (Some(shown(*most)), Some(shown(*least))),
                Some(Own::Fit { .. }) | None => {}
            }
            (Reason::Own, "it has a tolerance of its own".to_owned())
        }
        Applies::Exact => {
            from = Source::Exact;
            (Reason::Exact, "it is theoretically exact and takes no tolerance".to_owned())
        }
        Applies::Auxiliary => {
            from = Source::Auxiliary;
            (Reason::Auxiliary, "it is auxiliary and takes no tolerance".to_owned())
        }
        Applies::General(by) => {
            from = Source::General;
            deviation = Some(shown(by));
            (upper, lower) = (measured.nominal.map(|n| shown(n.abs() + by)), measured.nominal.map(|n| shown(n.abs() - by)));
            if angle {
                (Reason::Angle, format!("{of} gives it to angles"))
            } else {
                (Reason::Range, format!("{of} gives it to the range {}", range_of(general, measured.nominal)))
            }
        }
        Applies::Nothing(why) => match why {
            NotCovered::NoGeneral => (Reason::NoGeneral, "its component has no general tolerance".to_owned()),
            NotCovered::NoTable => (Reason::NoTable, format!("{of} has no table for dimensions")),
            NotCovered::NotChosen(covers) => {
                let outside = general.and_then(|g| g.standard).filter(|edition| !edition.allows(covers));
                let and = outside.map(|edition| format!(": {} does not cover them", edition.name())).unwrap_or_default();
                (Reason::NotChosen, format!("{of} does not apply to {}{and}", word(covers)))
            }
            NotCovered::NoRange(length) => (Reason::NoRange, format!("no range of {of} takes in {} mm", shown(length))),
            NotCovered::OutsideStandard(length, edition) => {
                let (least, most) = edition.lengths_mm().unwrap_or_default();
                (Reason::OutsideStandard, format!("{} is for sizes from {least} mm to {most} mm, not for {} mm", edition.name(), shown(length)))
            }
        },
        Applies::Unchecked(why) => {
            from = Source::Unchecked;
            match why {
                Unknown::NotMeasured => (Reason::NotMeasured, "what it measures isn't found, so its length isn't known".to_owned()),
                Unknown::SizeOrDistance => {
                    (Reason::SizeOrDistance, format!("{of} is for sizes or for distances, and the model doesn't tell which of them this is"))
                }
            }
        }
    };
    let mut unchecked = Vec::new();
    if let (Applies::General(_), Some(edition)) = (applies, general.and_then(|g| g.standard)) {
        if radius {
            unchecked.push(format!("whether {} has other values for a radius, or none, is not checked", edition.name()));
        }
        if angle && edition.only_sizes() {
            unchecked.push(format!("{} is for angular sizes, as a cone's or a wedge's: whether this angle is one is not checked", edition.name()));
        }
    }
    let id = match from {
        Source::Own => Some(id.to_owned()),
        _ => named,
    };
    let unit = if angle { Unit::Deg } else { Unit::Mm };
    EffectiveTolerance { from, id, reason, counts_as: measured.covers, deviation, upper, lower, unit, why, conflicts: Vec::new(), unchecked }
}

/// The range of `general`'s table that a length of `nominal` mm is in, in the table's unit.
fn range_of(general: Option<&GeneralSpecification>, nominal: Option<f64>) -> String {
    let (Some(GeneralTolerance::ByRange { unit, ranges, .. }), Some(nominal)) = (general.and_then(|g| g.sizes.as_ref()), nominal) else {
        return String::new();
    };
    let scale = solidcraft_doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale);
    let size = nominal.abs() / scale;
    let within = |row: &&RangeRow| row.up_to.is_none_or(|up| size * scale <= up * scale + solidcraft_geom::EPS);
    let row = ranges.iter().find(within).and_then(|row| row.up_to);
    match (row, ranges.iter().filter_map(|row| row.up_to).next_back()) {
        (Some(up), _) => format!("up to {up} {unit}"),
        (None, Some(over)) => format!("over {over} {unit}"),
        (None, None) => "of every length".to_owned(),
    }
}

fn word(covers: Covers) -> &'static str {
    match covers {
        Covers::Sizes => "sizes",
        Covers::Distances => "distances",
        Covers::Angles => "angles",
    }
}

impl Facts {
    pub(super) fn of(s: &Session, component: u64) -> Facts {
        #[cfg(test)]
        tests::READ.with_borrow_mut(|read| read.push(component));
        let mut facts = Vec::new();
        for plane in s.doc.annotations.planes.iter().filter(|p| p.component == component) {
            let mut dimensions = plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).peekable();
            if dimensions.peek().is_none() {
                continue;
            }
            let now = plane_now(s, plane);
            let found = plane_finding(s, plane).is_none();
            facts.extend(dimensions.filter_map(|saved| on_plane(s, plane, &now, found, &saved.id)));
        }
        facts.extend(s.doc.sketch_pmi(&s.model).iter().filter(|d| d.component == component).map(|d| Fact::of_sketch(s, d)));
        Facts(facts)
    }

    /// Which tolerance holds for dimension `constraint` of `plane`, an annotation plane or a sketch.
    pub(super) fn holds(&self, s: &Session, component: u64, plane: u64, constraint: &str) -> Option<EffectiveTolerance> {
        let id = AnnotationId::Dimension { plane, constraint: constraint.to_owned() }.to_string();
        let fact = self.0.iter().find(|fact| fact.id == id)?;
        Some(self.with_conflicts(fact, component, s.doc.annotations.general_of(component)))
    }

    /// `fact`'s tolerance, and each other dimension of the same feature that has another.
    fn with_conflicts(&self, fact: &Fact, component: u64, general: Option<&GeneralSpecification>) -> EffectiveTolerance {
        let mut effective = fact.effective(component, general);
        if matches!(effective.from, Source::Own | Source::General) {
            effective.conflicts = self.others_on(&fact.on, &fact.id, fact.allowed(general).as_ref());
        }
        effective
    }

    /// Each dimension but `id` that measures the feature `on` and has a tolerance of its own that allows
    /// something else than `allowed`, in words. None where what is measured isn't told.
    pub(super) fn others_on(&self, on: &[ReferencePart], id: &str, allowed: Option<&Allowed>) -> Vec<String> {
        if on.is_empty() {
            return Vec::new();
        }
        let agrees = |other: &Fact| matches!((allowed, other.allowed(None)), (Some(this), Some(that)) if this.is(&that));
        let others = self.0.iter().filter(|other| other.id != id && other.on == on && other.own.is_some() && !agrees(other));
        others.map(|other| format!("{} is of the same feature and has another tolerance of its own", other.id)).collect()
    }

    fn all(&self, component: u64, general: Option<&GeneralSpecification>) -> Vec<DimensionTolerance> {
        let one = |fact: &Fact| DimensionTolerance {
            id: fact.id.clone(),
            text: fact.text.clone(),
            effective: self.with_conflicts(fact, component, general),
        };
        self.0.iter().map(one).collect()
    }
}

/// Dimension `constraint` of `plane`, which stands as `now`. `is_found`: what the plane lies on is.
fn on_plane(s: &Session, plane: &AnnotationPlane, now: &PlaneNow, is_found: bool, constraint: &str) -> Option<Fact> {
    let (_, c) = now.dimension(plane, constraint)?;
    let found = is_found && !now.is_lost(constraint);
    let nominal = now.reading(plane, constraint).filter(|_| found);
    let covers = if found { counts_as(s, plane, now, constraint) } else { None };
    let on = element(s, plane, now, &ModelControls::Dimension { constraint: constraint.to_owned() }).measured().to_vec();
    Some(Fact::new(s, On3d::Plane { id: plane.id, found: is_found }, c, nominal, covers, on))
}

fn count(dimensions: &[DimensionTolerance]) -> CoveredCount {
    let mut out = CoveredCount::default();
    for d in dimensions {
        *match d.effective.from {
            Source::General => &mut out.general,
            Source::Own => &mut out.own,
            Source::Exact | Source::Auxiliary | Source::LeftOut => &mut out.needs_none,
            Source::None => &mut out.none,
            Source::Unchecked => &mut out.unchecked,
        } += 1;
    }
    out
}

/// The faces of one component, each by its body's index in the model and its own in the body, and what of
/// the component's own is on each.
pub(super) struct Faces {
    component: u64,
    all: Vec<(usize, usize)>,
    left_out: BTreeSet<(usize, usize)>,
    /// The frames on each face.
    own: BTreeMap<(usize, usize), Vec<OwnFrame>>,
    /// The letters of the datum features on each face.
    datums: BTreeMap<(usize, usize), Vec<String>>,
    /// The surface profiles that another component's planes have on one placement of a face.
    placed: BTreeMap<(usize, usize), Vec<u64>>,
}

struct OwnFrame {
    id: u64,
    profile: bool,
    /// On an edge of the face, so it can be for the face on the edge's other side.
    on_edge: bool,
    zone: Zone,
    datums: Vec<DatumReference>,
}

impl Faces {
    /// Those of `component`, with `surface` for what is left out. A mesh body has facets and no faces that a
    /// tolerance is for.
    pub(super) fn of(s: &Session, component: u64, surface: Option<&GeneralSurface>) -> Faces {
        let state = s.model.state();
        let bodies = s.doc.model_body_components(&state);
        let mut all = Vec::new();
        for (index, (body, of)) in state.bodies.iter().zip(bodies).enumerate() {
            if of == component && !body.body.is_mesh() {
                all.extend((0..body.body.face_count()).map(|face| (index, face)));
            }
        }
        let faces = |face: &ModelFace| -> Vec<(usize, usize)> {
            s.doc.reference_parts(&s.model, Reference::Face(face)).iter().filter_map(ReferencePart::face).collect()
        };
        let left_out = surface.into_iter().flat_map(|surface| &surface.except).flat_map(faces).collect();
        let (mut own, mut datums): (BTreeMap<_, Vec<OwnFrame>>, BTreeMap<_, Vec<String>>) = (BTreeMap::new(), BTreeMap::new());
        for frame in s.doc.annotations.frames_of(component) {
            let of = |on_edge: bool| OwnFrame {
                id: frame.id,
                profile: frame.characteristic == Characteristic::SurfaceProfile,
                on_edge,
                zone: frame.zone.clone(),
                datums: frame.datums.clone(),
            };
            match &frame.controls {
                ModelControls::Face { face, .. } => faces(face).into_iter().for_each(|face| own.entry(face).or_default().push(of(false))),
                ModelControls::Edge { edge, .. } if frame.characteristic == Characteristic::SurfaceProfile => {
                    for (body, edge) in s.doc.reference_parts(&s.model, Reference::Edge(edge)).iter().filter_map(ReferencePart::edge) {
                        let beside: BTreeSet<usize> =
                            state.bodies.get(body).map(|b| Query::of(&b.body).edge_faces(edge).into_iter().collect()).unwrap_or_default();
                        beside.into_iter().for_each(|face| own.entry((body, face)).or_default().push(of(true)));
                    }
                }
                ModelControls::Edge { .. } | ModelControls::Dimension { .. } => {}
            }
        }
        for datum in s.doc.annotations.datums_of(component) {
            if let ModelControls::Face { face, .. } = &datum.controls {
                faces(face).into_iter().for_each(|face| datums.entry(face).or_default().push(datum.letters.clone()));
            }
        }
        let mut placed: BTreeMap<_, Vec<u64>> = BTreeMap::new();
        let others = s.doc.annotations.planes.iter().filter(|plane| plane.component != component).flat_map(|plane| &plane.frames);
        for frame in others.filter(|frame| frame.characteristic == Characteristic::SurfaceProfile) {
            if let ModelControls::Face { face, .. } = &frame.controls
                && !face.path.is_empty()
            {
                faces(face).into_iter().filter(|face| all.contains(face)).for_each(|face| placed.entry(face).or_default().push(frame.id));
            }
        }
        Faces { component, all, left_out, own, datums, placed }
    }

    /// Whether the general surface profile holds for `face`: it isn't left out and has none of its own.
    fn takes(&self, face: &(usize, usize)) -> bool {
        !self.left_out.contains(face) && self.own.get(face).is_none_or(|own| own.iter().all(|frame| !frame.profile))
    }

    pub(super) fn all(&self) -> impl Iterator<Item = &(usize, usize)> {
        self.all.iter()
    }

    /// Those the general surface profile holds for.
    pub(super) fn taking(&self) -> impl Iterator<Item = &(usize, usize)> {
        self.all.iter().filter(|face| self.takes(face))
    }

    pub(super) fn result(&self, s: &Session) -> FacesResult {
        FacesResult { count: self.taking().count(), first: self.taking().take(LISTED_FACES).filter_map(|face| named(s, *face)).collect() }
    }
}

/// Face `index` of body `body` of the model, by its persistent name.
fn named(s: &Session, (body, index): (usize, usize)) -> Option<ReferenceResult> {
    let body = s.model.state().bodies.get(body)?.name.clone();
    let face = s.doc.face_reference(&s.model, &EdgePick::Index { body, index }, &[]).ok()?;
    Some(ReferenceResult { kind: "face".into(), body: face.body, name: face.name, path: face.path })
}

/// The surface profile of `general`, as a reply gives a tolerance.
fn profile(s: &Session, general: &GeneralSpecification) -> Option<ToleranceResult> {
    let surface = general.surface.as_ref()?;
    Some(tolerance_result(&s.doc.annotations, general.component, Characteristic::SurfaceProfile, &surface.zone, &surface.datums))
}

fn whys(problems: Vec<Problem>) -> Vec<String> {
    problems.into_iter().map(|problem| problem.why).collect()
}

/// What `general` requires of its component, its surface profile of `count` faces.
pub(super) fn component_requirement(s: &Session, general: &GeneralSpecification, count: usize) -> GeneralRequirement {
    let id = AnnotationId::General(general.id).to_string();
    let (from, reason, why) = match &general.surface {
        Some(_) => (Source::General, Reason::Surface, format!("{id} gives it to every face without a surface profile of its own")),
        None => (Source::None, Reason::NoSurface, format!("{id} has no surface profile")),
    };
    GeneralRequirement {
        id: Some(id),
        component: general.component,
        on: None,
        from,
        reason,
        why,
        tolerance: profile(s, general),
        replaced_by: Vec::new(),
        beside: Vec::new(),
        on_one_placement: Vec::new(),
        faces: general.surface.as_ref().map(|_| count),
        conflicts: Vec::new(),
        attention: whys(attention(s, Some(general))),
        unchecked: Vec::new(),
    }
}

/// Which surface profile holds for `face`, one of `faces`: its own, or the one its component's general
/// tolerance gives.
pub(super) fn face_requirement(s: &Session, faces: &Faces, face: (usize, usize)) -> GeneralRequirement {
    let general = s.doc.annotations.general_of(faces.component);
    let id = general.map(|g| AnnotationId::General(g.id).to_string());
    let of = id.clone().unwrap_or_default();
    let own = faces.own.get(&face).map(Vec::as_slice).unwrap_or_default();
    let frame = |frame: &OwnFrame| AnnotationId::Frame(frame.id).to_string();
    let profiles: Vec<&OwnFrame> = own.iter().filter(|f| f.profile && !f.on_edge).collect();
    let at_edge: Vec<&OwnFrame> = own.iter().filter(|f| f.profile && f.on_edge).collect();
    let surface = general.and_then(|g| g.surface.as_ref());
    let (from, reason, why) = if !profiles.is_empty() {
        (Source::Own, Reason::Own, "it has a surface profile of its own".to_owned())
    } else if !at_edge.is_empty() {
        let ids = at_edge.iter().map(|f| frame(f)).collect::<Vec<_>>().join(", ");
        (Source::Unchecked, Reason::OnEdge, format!("{ids} is on an edge of this face, and nothing says which of the edge's two faces it is for"))
    } else if general.is_none() {
        (Source::None, Reason::NoGeneral, "its component has no general tolerance".to_owned())
    } else if surface.is_none() {
        (Source::None, Reason::NoSurface, format!("{of} has no surface profile"))
    } else if faces.left_out.contains(&face) {
        (Source::LeftOut, Reason::LeftOut, format!("{of} leaves it out"))
    } else {
        (Source::General, Reason::Surface, format!("{of} gives it to every face without a surface profile of its own"))
    };
    // Each against the first of those to its datums, in their order.
    let first_of = |this: &OwnFrame| profiles.iter().copied().find(|first| first.datums == this.datums).filter(|first| first.zone != this.zone);
    let pairs = profiles.iter().copied().filter_map(|this| Some((first_of(this)?, this)));
    let conflicts = pairs
        .map(|(first, this)| {
            format!("{} and {} are both surface profiles of this face to the same datums, with other values", frame(first), frame(this))
        })
        .collect();
    let holds = from == Source::General;
    let on_one_placement: Vec<String> = faces.placed.get(&face).into_iter().flatten().map(|frame| AnnotationId::Frame(*frame).to_string()).collect();
    let why = if holds && !on_one_placement.is_empty() {
        format!(
            "{why}; {} holds for one placement of the part, beside this: a surface profile on a plane of component {} goes in its place",
            on_one_placement.join(", "),
            faces.component
        )
    } else {
        why
    };
    let mut unchecked = Vec::new();
    if holds && let Some(surface) = surface {
        let named: Vec<&str> = surface.datums.iter().map(|datum| datum.identifier.as_str()).collect();
        for datum in faces.datums.get(&face).into_iter().flatten().filter(|letters| named.contains(&letters.as_str())) {
            unchecked.push(format!("the face is datum feature {datum}, which {of} names itself: whether it still holds for the face is not checked"));
        }
    }
    GeneralRequirement {
        id: match from {
            Source::Own => profiles.first().map(|f| frame(f)),
            _ => id,
        },
        component: faces.component,
        on: named(s, face),
        from,
        reason,
        why,
        tolerance: general.filter(|_| holds).and_then(|general| profile(s, general)),
        replaced_by: if general.is_some() { profiles.iter().map(|f| frame(f)).collect() } else { Vec::new() },
        beside: own.iter().filter(|f| !f.profile).map(frame).collect(),
        on_one_placement,
        faces: None,
        conflicts,
        attention: if holds { whys(attention(s, general)) } else { Vec::new() },
        unchecked,
    }
}

/// One thing wrong with a general tolerance itself.
struct Problem {
    kind: CheckKind,
    why: String,
    fix: &'static str,
}

/// What is wrong with `general` itself: a datum it names is missing, its component's standard refuses its
/// surface profile, or a face it leaves out isn't found.
fn attention(s: &Session, general: Option<&GeneralSpecification>) -> Vec<Problem> {
    let Some(general) = general else { return Vec::new() };
    let mut out = Vec::new();
    for letters in general.missing_datums(&s.doc.annotations) {
        out.push(Problem {
            kind: CheckKind::MissingDatum,
            why: format!("no datum feature of component {} is lettered {letters}", general.component),
            fix: "add a datum feature with these letters with annotation.datum.add, or name others with annotation.general.set {surface}",
        });
    }
    if let Some(Err(why)) = general.frame(standard_of(s, general.component)).map(|frame| frame.validate()) {
        out.push(Problem {
            kind: CheckKind::InvalidFrame,
            why: why.0.into(),
            fix: "change the surface profile with annotation.general.set, or the component's standard with annotation.standard",
        });
    }
    for face in general.surface.iter().flat_map(|surface| &surface.except) {
        if let Some((kind, why)) = kind_of(s.doc.left_out_face_status(&s.model, face), "this face") {
            out.push(Problem {
                kind,
                why: format!("a face it leaves out: {why}"),
                fix: "give the faces to leave out again with annotation.general.set {surface}, or undo the change that took the face",
            });
        }
    }
    out
}

/// What `annotation.check` says of the general tolerances, and of the dimensions of components that have
/// one: one no tolerance holds for, one that contradicts another, and one that can't be told. A component
/// without a general tolerance is not asked about, so a design without any reads as before.
pub(super) fn findings(
    s: &Session,
    component: Option<u64>,
    mut report: Option<&mut super::annotation_coverage::Recorder>,
) -> Result<(Vec<CheckFinding>, Vec<UncheckedResult>)> {
    let (mut findings, mut unchecked) = (Vec::new(), Vec::new());
    for general in s.doc.annotations.general.iter().filter(|g| component.is_none_or(|c| c == g.component)) {
        let component = general.component;
        let problems = attention(s, Some(general));
        if let Some(report) = &mut report {
            for (kind, rule) in
                [(Some(CheckKind::MissingDatum), "missing_datum"), (Some(CheckKind::InvalidFrame), "invalid_frame"), (None, "reference")]
            {
                let is = |p: &&Problem| kind.map_or(!matches!(p.kind, CheckKind::MissingDatum | CheckKind::InvalidFrame), |kind| p.kind == kind);
                report.general(s, component, general.id, rule, problems.iter().find(is).map(|p| p.kind), general.surface.is_some())?;
            }
        }
        if !problems.is_empty() {
            let faces = Faces::of(s, component, general.surface.as_ref());
            findings.extend(problems.into_iter().map(|Problem { kind, why, fix }| CheckFinding {
                kind,
                object: CheckedRecord { kind: "general".into(), id: general.id.into() },
                plane: None,
                sketch: None,
                component,
                why,
                fix: fix.into(),
                affects: Some(faces.result(s)),
            }));
        }
        let facts = Facts::of(s, component);
        for fact in &facts.0 {
            let on = (fact.plane.map(|(plane, _)| plane), fact.sketch);
            if fact.plane.is_some_and(|(_, found)| !found) {
                // What is on a plane that isn't found reads as its plane does.
                if let Some(report) = &mut report {
                    report.holds(s, component, on, &fact.constraint, [blocked(), blocked()])?;
                }
                continue;
            }
            let effective = facts.with_conflicts(fact, component, Some(general));
            let object = || CheckedRecord { kind: "dimension".into(), id: fact.constraint.clone().into() };
            // With no table there is nothing to say of any dimension.
            let missing = effective.from == Source::None && effective.reason != Reason::NoTable;
            let mut found = |kind: CheckKind, why: String, fix: &str| {
                findings.push(CheckFinding { kind, object: object(), plane: on.0, sketch: on.1, component, why, fix: fix.into(), affects: None });
            };
            if missing {
                found(
                    CheckKind::NoTolerance,
                    format!("no tolerance holds for it: {}", effective.why),
                    "give it a tolerance with sketch.dimension_tolerance on its plane, or mark it exact or auxiliary there, or change the general tolerance with annotation.general.set",
                );
            }
            for why in &effective.conflicts {
                found(
                    CheckKind::ToleranceConflict,
                    why.clone(),
                    "give both the same tolerance with sketch.dimension_tolerance, or delete one of them",
                );
            }
            if let (Reason::SizeOrDistance, Some(plane)) = (effective.reason, on.0) {
                unchecked.push(UncheckedResult { rule: CheckKind::NoTolerance, object: object(), plane, component, why: effective.why.clone() });
            }
            if let Some(report) = &mut report {
                let conflict = checked((!effective.conflicts.is_empty()).then_some(CheckKind::ToleranceConflict))?;
                let none = match effective.from {
                    Source::Unchecked => Outcome::Unchecked(effective.why),
                    _ if effective.reason == Reason::NoTable => Outcome::NotApplicable,
                    _ => checked(missing.then_some(CheckKind::NoTolerance))?,
                };
                report.holds(s, component, on, &fact.constraint, [none, conflict])?;
            }
        }
    }
    Ok((findings, unchecked))
}

/// `general` in one line, for a reply.
pub(super) fn line(s: &Session, general: &GeneralSpecification) -> String {
    lines(general, standard_of(s, general.component), "en", DecimalMarker::Point, &s.doc.units).join("; ")
}

/// `value` with every place it was given with: twelve digits from its first, without what a unit's scale leaves
/// behind them, and never 0 for a value that isn't.
pub fn general_number(value: f64) -> String {
    let near: f64 = format!("{value:.11e}").parse().unwrap_or(value);
    if near == 0.0 { "0".to_owned() } else { near.to_string() }
}

/// `general` as a drawing in `language` writes it: the standard and the text, the table with its angle, and the surface
/// profile, each on a line of its own where it has one. Numbers are in the table's unit, with `marker` for
/// their decimals, and the text is as typed. The profile's is in millimetres, which it says where `units`, those of
/// the lengths round it, are others.
pub(crate) fn lines(
    general: &GeneralSpecification,
    standard: solidcraft_geom::gdt::Standard,
    language: &str,
    marker: DecimalMarker,
    units: &str,
) -> Vec<String> {
    let word = |id: &str| crate::paper_words::word(language, id).to_owned();
    let number = |v: f64| marker.written(&general_number(v)).into_owned();
    let mut out = Vec::new();
    let named: Vec<&str> =
        general.standard.map(|edition| edition.name()).into_iter().chain((!general.text.is_empty()).then_some(general.text.as_str())).collect();
    if !named.is_empty() {
        out.push(named.join(", "));
    }
    if let Some(GeneralTolerance::ByRange { unit, ranges, angle }) = &general.sizes {
        let scale = solidcraft_doc::expr::unit_info(unit).map_or(1.0, |(_, scale)| scale);
        let kinds: Vec<String> = [(Covers::Sizes, "drawing.paper.general.sizes"), (Covers::Distances, "drawing.paper.general.distances")]
            .into_iter()
            .filter(|(covers, _)| general.covers(*covers))
            .map(|(_, id)| word(id))
            .collect();
        let mut table = Vec::new();
        if !kinds.is_empty() {
            let mut line = format!("{}: ", kinds.join(", "));
            let mut below = None;
            for (i, row) in ranges.iter().enumerate() {
                let end = match (row.up_to, below) {
                    (Some(up), _) => format!("≤ {} ", number(up)),
                    (None, Some(over)) => format!("> {} ", number(over)),
                    (None, None) => String::new(),
                };
                below = row.up_to;
                let _ = write!(line, "{}{end}±{}", if i == 0 { "" } else { "; " }, number(row.deviation / scale));
            }
            table.push(format!("{line} {unit}"));
        }
        if let Some(angle) = angle.filter(|_| general.covers(Covers::Angles)) {
            table.push(format!("{}: ±{}°", word("drawing.paper.general.angles"), number(angle.to_degrees())));
        }
        if !table.is_empty() {
            out.push(table.join("; "));
        }
    }
    if let (Some(surface), Some(frame)) = (&general.surface, general.frame(standard)) {
        // After its characteristic come the value and the datums.
        let mut cells: Vec<String> = frame.compartments().map(|cells| cells.into_iter().skip(1).collect()).unwrap_or_default();
        if cells.is_empty() {
            cells.push(general_number(surface.zone.value_mm));
        }
        if let Some(value) = cells.first_mut().filter(|_| units != "mm") {
            value.push_str(" mm");
        }
        let mut line = format!("{}: {}", word("drawing.paper.general.surface"), marker.written_in(&cells.join(" | ")));
        if !surface.except.is_empty() {
            let _ = write!(line, " ({}: {})", word("drawing.paper.general.left_out"), surface.except.len());
        }
        out.push(line);
    }
    out
}

/// Each general tolerance of the design, or component `component`'s, for a list.
pub(super) fn summaries(s: &Session, component: Option<u64>) -> Vec<GeneralSummary> {
    let of = |g: &&GeneralSpecification| component.is_none_or(|c| c == g.component);
    let one = |g: &GeneralSpecification| GeneralSummary { id: AnnotationId::General(g.id).to_string(), component: g.component, text: line(s, g) };
    s.doc.annotations.general.iter().filter(of).map(one).collect()
}

/// The table `given` in the form the design saves: ends in its unit, deviations in mm, the angle in
/// radians.
fn table(s: &Session, given: &TableParam) -> Result<GeneralTolerance> {
    let unit = given.unit.clone().unwrap_or_else(|| s.doc.units.clone());
    let Some((solidcraft_doc::expr::Kind::Length, scale)) = solidcraft_doc::expr::unit_info(&unit) else {
        return Err(bad(SET, format!("`{unit}` is no length unit")));
    };
    // Off the last places that the unit's scale leaves, so 0.005 in reads 0.005 in again.
    let mm = |deviation: f64| (deviation * scale * 1e12).round() / 1e12;
    let ranges = given.ranges.iter().map(|row| RangeRow { up_to: row.up_to, deviation: mm(row.deviation) }).collect();
    Ok(GeneralTolerance::ByRange { unit, ranges, angle: given.angle_deg.map(f64::to_radians) })
}

/// The table in the CSV file at `path` (`annotation.general.set`'s parameters say its form).
pub fn read_general_table(path: &str) -> Result<TableParam> {
    let text = solidcraft_io::vfs::read_to_string(path, MAX_FILE_BYTES).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
    table_of_csv(&text).map_err(|why| bad(SET, format!("{path}: {why}")))
}

fn table_of_csv(text: &str) -> std::result::Result<TableParam, String> {
    let text = solidcraft_doc::csv::line_feeds(text.trim_start_matches('\u{feff}'));
    let mut lines = text.lines().enumerate().filter(|(_, line)| !line.trim().is_empty());
    let (_, header) = lines.next().ok_or("the file is empty")?;
    let separator = solidcraft_doc::csv::separator(header);
    let cell = |cell: &str| cell.trim().trim_matches('"').trim().to_owned();
    let unit = match header.split(separator).map(cell).collect::<Vec<_>>().as_slice() {
        [end, deviation] => match (end.strip_prefix("up_to_"), deviation.strip_prefix("deviation_")) {
            (Some(unit), Some(same)) if unit == same => Some(unit.to_owned()),
            _ => None,
        },
        _ => None,
    }
    .ok_or("its first row is up_to_mm,deviation_mm, with one length unit in both")?;
    let mut table = TableParam { unit: Some(unit), ranges: Vec::new(), angle_deg: None };
    for (at, line) in lines {
        let row = at + 1;
        // Where `;` separates, a comma is the decimal mark.
        let number = |text: &str| -> std::result::Result<f64, String> {
            let text = if separator == ';' { text.replace(',', ".") } else { text.to_owned() };
            text.parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| format!("row {row}: `{text}` is no number"))
        };
        let cells: Vec<String> = line.split(separator).map(cell).collect();
        let [end, value] = cells.as_slice() else { return Err(format!("row {row}: it has {} cells and takes 2", cells.len())) };
        if end == "angle_deg" {
            if table.angle_deg.replace(number(value)?).is_some() {
                return Err(format!("row {row}: a second value for angles"));
            }
            continue;
        }
        let up_to = if end.is_empty() { None } else { Some(number(end)?) };
        table.ranges.push(RangeParam { up_to, deviation: number(value)? });
    }
    Ok(table)
}

/// The surface profile `given` for `component`, its datums and the faces it leaves out read as a frame's
/// are: each must be there now, but for a face named as `before` has it on its list.
fn surface(s: &Session, component: u64, given: &SurfaceParam, before: Option<&GeneralSpecification>) -> Result<GeneralSurface> {
    let listed = || before.and_then(|general| general.surface.as_ref()).into_iter().flat_map(|surface| &surface.except);
    let mut except: Vec<ModelFace> = Vec::new();
    for face in &given.except {
        let face = match face {
            ExceptParam::Listed { body, name } => {
                let known = listed().find(|face| face.body == *body && face.name == *name).cloned();
                known.ok_or_else(|| bad(SET, format!("no face `{name}` of body `{body}` is on the list of those left out: pick it on the model")))?
            }
            ExceptParam::Picked(face) => {
                let mut face = s.doc.face_reference(&s.model, &face.pick, &face.path).map_err(|e| bad(SET, e.to_string()))?;
                let owner = s.doc.body_component(&face.body, face.origin_feature);
                if owner != component {
                    return Err(bad(SET, format!("face `{}` is on a body of component {owner}, not of component {component}", face.name)));
                }
                // It is for the component wherever that is placed.
                face.path.clear();
                face
            }
        };
        if !except.contains(&face) {
            except.push(face);
        }
    }
    let zone = Zone { value_mm: given.tolerance_mm, shape: ZoneShape::Width, material: None, projected_height_mm: None };
    Ok(GeneralSurface { zone, datums: datums(s, component, &given.datums, SET)?, except })
}

/// What `before` is after `request`, with what else had to change for it.
fn changed(s: &Session, request: &GeneralSetParams, before: Option<&GeneralSpecification>) -> Result<(GeneralSpecification, Vec<String>)> {
    let component = request.component;
    let mut notes = Vec::new();
    let mut next = match before {
        Some(before) => before.clone(),
        None => GeneralSpecification {
            id: s.doc.next_item_id()?,
            component,
            standard: None,
            sizes: None,
            applies_to: Vec::new(),
            surface: None,
            text: String::new(),
        },
    };
    if let Some(standard) = request.standard {
        next.standard = standard;
    }
    let angles_before = next.sizes.as_ref().is_some_and(|table| table.of_angle().is_some());
    match (&request.sizes, &request.path) {
        (Some(_), Some(_)) => return Err(bad(SET, "give `sizes` or `path`, one of them")),
        (Some(None), None) => next.sizes = None,
        (Some(Some(given)), None) => next.sizes = Some(table(s, given)?),
        (None, Some(path)) => next.sizes = Some(table(s, &read_general_table(path)?)?),
        (None, None) => {}
    }
    let angles = next.sizes.as_ref().is_some_and(|table| table.of_angle().is_some());
    match (&request.applies_to, &next.sizes) {
        (Some(given), _) => next.applies_to = in_order(given.iter().map(|covers| covers.0)),
        (None, None) => next.applies_to.clear(),
        (None, Some(_)) => {
            if next.applies_to.is_empty() {
                next.applies_to.push(Covers::Sizes);
            }
            if angles && !angles_before {
                next.applies_to.push(Covers::Angles);
            } else if !angles && next.covers(Covers::Angles) {
                next.applies_to.retain(|covers| *covers != Covers::Angles);
                notes.push("it does not apply to angles any more: the table has no value for them".to_owned());
            }
            next.applies_to = in_order(next.applies_to);
            if let Some(edition) = next.standard.filter(|_| request.standard.is_some())
                && next.applies_to.iter().any(|covers| !edition.allows(*covers))
            {
                next.applies_to.retain(|covers| edition.allows(*covers));
                notes.push(format!("it does not apply to distances any more: {} does not cover them", edition.name()));
            }
        }
    }
    if let Some(given) = &request.surface {
        next.surface = given.as_ref().map(|given| surface(s, component, given, before)).transpose()?;
    }
    if let Some(text) = &request.text {
        next.text = text.as_deref().unwrap_or_default().trim().to_owned();
    }
    if next.sizes.is_none() && next.surface.is_none() && next.text.is_empty() {
        return Err(bad(SET, "nothing is left of it: give `sizes`, `surface` or `text`, or remove it with annotation.general.clear"));
    }
    next.validate().map_err(|e| bad(SET, e.to_string()))?;
    if let Some(Err(why)) = next.frame(standard_of(s, component)).map(|frame| frame.validate()) {
        return Err(bad(SET, why.0));
    }
    Ok((next, notes))
}

/// The fields of the record that differ.
fn differ(before: Option<&GeneralSpecification>, next: &GeneralSpecification) -> Vec<String> {
    let table = |g: &GeneralSpecification| g.sizes.clone();
    let fields = [
        ("standard", before.and_then(|b| b.standard) != next.standard),
        ("sizes", before.and_then(table) != next.sizes),
        ("applies_to", before.map_or(&[][..], |b| &b.applies_to) != next.applies_to),
        ("surface", before.and_then(|b| b.surface.as_ref()) != next.surface.as_ref()),
        ("text", before.map_or("", |b| &b.text) != next.text),
    ];
    fields.into_iter().filter(|(_, differs)| *differs).map(|(name, _)| name.to_owned()).collect()
}

/// The dimensions that take a tolerance from the general one in `with` and none in `without`.
fn moved(with: &[DimensionTolerance], without: Vec<DimensionTolerance>) -> Option<MovedResult> {
    let taking: BTreeSet<&str> = with.iter().filter(|d| d.effective.from == Source::General).map(|d| d.id.as_str()).collect();
    let mut first: Vec<DimensionTolerance> =
        without.into_iter().filter(|d| taking.contains(d.id.as_str()) && !matches!(d.effective.from, Source::General | Source::Own)).collect();
    let count = first.len();
    first.truncate(LISTED_DIMENSIONS);
    (count > 0).then_some(MovedResult { count, first })
}

fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let request: GeneralSetParams = crate::schema::read(SET, p)?;
    let component = request.component;
    if !has_component(&s.doc, component) {
        return Err(bad(SET, format!("no component {component}")));
    }
    let before = s.doc.annotations.general_of(component).cloned();
    let (next, notes) = changed(s, &request, before.as_ref())?;
    let changed = differ(before.as_ref(), &next);
    let facts = Facts::of(s, component);
    let (was, is) = (facts.all(component, before.as_ref()), facts.all(component, Some(&next)));
    let reply = GeneralChange {
        component,
        id: Some(AnnotationId::General(next.id).to_string()),
        changed: changed.clone(),
        text: Some(line(s, &next)),
        covered: count(&is),
        gains: moved(&is, was).map(|gained| MovedResult { first: facts.again(gained.first, component, &next), ..gained }),
        loses: moved(&facts.all(component, before.as_ref()), is),
        faces: next.surface.as_ref().map(|surface| Faces::of(s, component, Some(surface)).taking().count()),
        notes,
        attention: whys(attention(s, Some(&next))),
        dry_run: request.dry_run,
    };
    if !request.dry_run && !changed.is_empty() {
        let mut annotations = s.doc.annotations.clone();
        annotations.general.retain(|general| general.component != component);
        annotations.general.push(next);
        annotations.validate().map_err(|e| bad(SET, e.to_string()))?;
        if before.is_none() {
            s.doc_mut().allocate_id()?;
        }
        s.doc_mut().annotations = annotations;
    }
    json(reply)
}

impl Facts {
    /// `dimensions` as they are with `general`.
    fn again(&self, dimensions: Vec<DimensionTolerance>, component: u64, general: &GeneralSpecification) -> Vec<DimensionTolerance> {
        let now = |mut d: DimensionTolerance| {
            if let Some(fact) = self.0.iter().find(|fact| fact.id == d.id) {
                d.effective = self.with_conflicts(fact, component, Some(general));
            }
            d
        };
        dimensions.into_iter().map(now).collect()
    }
}

fn clear(s: &mut Session, p: &Value) -> Result<Value> {
    let request: GeneralClearParams = crate::schema::read(CLEAR, p)?;
    let component = request.component;
    let Some(before) = s.doc.annotations.general_of(component).cloned() else {
        return Err(bad(CLEAR, format!("component {component} has no general tolerance")));
    };
    let facts = Facts::of(s, component);
    let is = facts.all(component, None);
    let reply = GeneralChange {
        component,
        id: Some(AnnotationId::General(before.id).to_string()),
        changed: vec!["removed".into()],
        text: None,
        covered: count(&is),
        gains: None,
        loses: moved(&facts.all(component, Some(&before)), is),
        faces: None,
        notes: Vec::new(),
        attention: Vec::new(),
        dry_run: request.dry_run,
    };
    if !request.dry_run {
        s.doc_mut().annotations.general.retain(|general| general.component != component);
    }
    json(reply)
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let component = crate::schema::read::<GeneralInspectParams>(INSPECT, p)?.component;
    if !has_component(&s.doc, component) {
        return Err(bad(INSPECT, format!("no component {component}")));
    }
    let s: &Session = s;
    let general = s.doc.annotations.general_of(component);
    let dimensions = Facts::of(s, component).all(component, general);
    let mut unchecked = Vec::new();
    if let Some(general) = general {
        if !general.text.is_empty() {
            unchecked.push(format!("\"{}\" is a text: no values are read from it", general.text));
        }
        if let (Some(edition), Some(_)) = (general.standard, &general.sizes) {
            unchecked.push(format!("the values were typed or loaded: whether they are those of {} is not checked", edition.name()));
        }
    }
    json(GeneralResult {
        component,
        id: general.map(|g| AnnotationId::General(g.id).to_string()),
        record: general.map(json).transpose()?,
        text: general.map(|g| line(s, g)),
        covered: count(&dimensions),
        dimensions,
        faces: general.and_then(|g| g.surface.as_ref()).map(|surface| Faces::of(s, component, Some(surface)).result(s)),
        attention: whys(attention(s, general)),
        unchecked,
    })
}

/// Which tolerance holds for dimension `constraint` of annotation plane `plane`, for the window: what
/// `annotation.general.inspect` says of it.
pub fn general_tolerance_of_dimension(s: &Session, plane: u64, constraint: &str) -> Option<DimensionTolerance> {
    let component = s.doc.annotations.plane(plane)?.component;
    let id = format!("dimension/{plane}/{constraint}");
    Facts::of(s, component).all(component, s.doc.annotations.general_of(component)).into_iter().find(|d| d.id == id)
}

/// Which surface profile holds for face `index` of `body`, a body of the design as shown, for the window: what
/// `annotation.query` says of it.
pub fn general_tolerance_of_face(s: &Session, body: &str, index: usize) -> Option<GeneralRequirement> {
    let (body, _) = body_in_model(s, body)?;
    let state = s.model.state();
    let at = state.bodies.iter().position(|b| b.name == body)?;
    let component = s.doc.model_body_component(state.bodies.get(at)?);
    let general = s.doc.annotations.general_of(component);
    Some(face_requirement(s, &Faces::of(s, component, general.and_then(|g| g.surface.as_ref())), (at, index)))
}

/// The model's body that the design shows as `shown`, and the placement it is shown through.
fn body_in_model(s: &Session, shown: &str) -> Option<(String, Vec<u64>)> {
    if s.doc.occurrences.is_empty() {
        return Some((shown.to_owned(), Vec::new()));
    }
    s.placed_body_names().into_iter().find(|(_, name)| name == shown).map(|(of, _)| of)
}

/// Face `index` of `shown`, a body of the design as shown, as `annotation.general.set` takes one.
pub fn general_face(s: &Session, shown: &str, index: usize) -> Option<Value> {
    let (body, path) = body_in_model(s, shown)?;
    Some(serde_json::json!({"body": body, "index": index, "path": path}))
}

/// A face that a general tolerance leaves out, by the names it is saved with.
#[derive(Clone, Debug, PartialEq)]
pub struct LeftOut {
    pub body: String,
    pub name: String,
    /// What shows it on the first placement of its component: a pick, or one for each piece that later features
    /// cut it in. Empty while the model doesn't have it.
    pub picks: Vec<Sel>,
}

/// The faces that the general tolerance of `component` leaves out.
pub fn general_left_out(s: &Session, component: u64) -> Vec<LeftOut> {
    let Some(surface) = s.doc.annotations.general_of(component).and_then(|general| general.surface.as_ref()) else { return Vec::new() };
    let state = s.model.state();
    let shown = s.world_state().ok();
    let pick = |part: &ReferencePart| {
        let (body, index) = part.face()?;
        let name = state.bodies.get(body)?.name.clone();
        // Where the pick's mark goes: the command takes the face by its index.
        let faces = shown.as_ref()?.body(&name)?.body.faces(0.01).ok()?;
        Some(Sel::Face { body: name, index, point: faces.iter().find(|f| f.index == index)?.centroid })
    };
    let picks = |face: &ModelFace| s.doc.reference_parts(&s.model, Reference::Face(face)).iter().filter_map(pick).collect();
    surface.except.iter().map(|face| LeftOut { body: face.body.clone(), name: face.name.clone(), picks: picks(face) }).collect()
}

#[cfg(test)]
#[path = "annotation_general_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
