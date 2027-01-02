//! `annotation.query` (#36555): what is required of a hole, a face or a whole design, each
//! requirement once, with an id that stays ([`AnnotationId`]) and its values as numbers. It reads what
//! the design saves and changes nothing. What is wrong with one is [`super::annotation_check`]'s to
//! say, and how a reference stands [`super::annotation::reference_status`]'s.
//!
//! Asked about a hole's wall or its rim it answers for both ([`solidcraft_doc::Document::feature_parts`]):
//! the size on the rim, the tolerances on that size and on the wall, and every datum those use. A
//! requirement whose face or edge is gone stays in the list and says why.
//!
//! A datum system, a material modifier and a standard are lists and words here, not a fixed number
//! of them or a yes or no, so a further standard's need no other reply.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::annotations::{AnnotationId, AnnotationPlane, ModelControls, ModelDatum, ModelFrame, features_named};
use solidcraft_doc::drawing::dimension::{Reference, ReferencePart, Status};
use solidcraft_doc::model_ref::{ModelEdge, ModelFace};
use solidcraft_doc::persistent_name::{EdgeName, FaceName, same_edge};
use solidcraft_geom::gdt;
use solidcraft_sketch::fit::fit_deviations;
use solidcraft_sketch::{Constraint, ConstraintKind, DimensionTolerance};

use super::CommandSpec;
use super::annotation::{PlaneNow, body_maker, dimension_text, has_component, plane_now, reference_status, references};
use super::annotation_check::{kind_of, on_plane, plane_finding};
use super::annotation_rules::{datums_on, faces_between};
use crate::params::bad;
use crate::schema::annotation::{CheckFinding, CheckKind, KindParam, ReferenceResult};
use crate::schema::annotation_query::{
    DatumUse, DimensionResult, Measures, OnParam, QueryParams, QueryResult, RequirementFinding, RequirementResult, StandardFrom, StandardInUse,
    StatusWord, TargetResult, ToleranceResult, Unit,
};
use crate::schema::drawing_gdt::standard_word;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const QUERY: &str = "annotation.query";
const CONTRACT: TypedContract<QueryParams> = TypedContract::new();
const DEFAULT_LIMIT: u64 = 200;
const MAX_LIMIT: u64 = 1000;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(QUERY, "Query Annotations", crate::checked!("annotation.query", query))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<QueryResult>)
    .params("on?: {face: a face} | {edge: an edge} | {name: a persistent name, body?, path?}; feature?: id or name of the step that made it; component?: id; plane?: id; kind?: frame|datum|dimension; status?: ok|lost|ambiguous|suppressed|failed|unmeasurable; needs_attention?; members?; limit? (1 to 1000, default 200); offset? → {items: [{id, kind, component, plane, text, standard: {name, from: chosen|units}, status, findings?, …}], total, offset, truncated}: what is required of the model, each requirement once. A wall or a rim of a hole asks about the whole hole: its size, its tolerances and each datum they use, once each (through says which tolerances use it). id (frame/7, datum/5, dimension/4/k1) stays the same when steps move, names change or the design is opened again. A tolerance has characteristic, tolerance_mm, zone, modifiers, filters and datums in order, each with its id; a dimension measures, nominal, upper, lower, unit (mm|deg), fit and role; one on a dimension has of. findings are annotation.check's. One whose face is gone or suppressed stays, and says why; name finds it by the name it was saved with. targets, the faces, edges and corners it is on, has only those not found unless members: true. Dimensions of ordinary sketches are not among the items: annotation.list has them. Read-only.")];

/// An annotation plane with its dimensions as the model has them now.
pub(super) struct Host<'a> {
    pub plane: &'a AnnotationPlane,
    pub now: PlaneNow,
}

#[derive(Clone, Copy)]
pub(super) enum Record<'a> {
    Dimension(&'a Constraint),
    Datum(&'a ModelDatum),
    Frame(&'a ModelFrame),
}

pub(super) struct Row<'a> {
    pub host: &'a Host<'a>,
    pub record: Record<'a>,
    /// The frames that brought a datum in that isn't itself on what was asked about.
    pub through: Vec<u64>,
}

impl Host<'_> {
    /// What is on the plane, in `annotation.list`'s order.
    pub fn records(&self) -> impl Iterator<Item = Record<'_>> {
        self.dimensions().map(Record::Dimension).chain(self.controlled())
    }

    /// The plane's datum features and frames: what is on something, a dimension too.
    fn controlled(&self) -> impl Iterator<Item = Record<'_>> {
        self.plane.datums.iter().map(Record::Datum).chain(self.plane.frames.iter().map(Record::Frame))
    }

    /// The dimensions the plane was saved with, also one on an edge that is gone from a projected face.
    fn dimensions(&self) -> impl Iterator<Item = &Constraint> {
        let saved = self.plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension());
        saved.filter_map(move |c| self.now.dimension(self.plane, &c.id).map(|(_, c)| c))
    }

    fn dimension_id(&self, constraint: &str) -> String {
        AnnotationId::Dimension { plane: self.plane.id, constraint: constraint.to_owned() }.to_string()
    }
}

impl Record<'_> {
    pub fn kind(&self) -> KindParam {
        match self {
            Record::Dimension(_) => KindParam::Dimension,
            Record::Datum(_) => KindParam::Datum,
            Record::Frame(_) => KindParam::Frame,
        }
    }

    /// What a datum feature or a frame is on.
    fn controls(&self) -> Option<&ModelControls> {
        match self {
            Record::Dimension(_) => None,
            Record::Datum(d) => Some(&d.controls),
            Record::Frame(f) => Some(&f.controls),
        }
    }

    /// The dimension this is, or is on.
    pub fn constraint(&self) -> Option<&str> {
        match (self, self.controls()) {
            (Record::Dimension(c), _) => Some(&c.id),
            (_, Some(ModelControls::Dimension { constraint })) => Some(constraint),
            _ => None,
        }
    }

    /// Whether finding `f` is about it.
    fn is(&self, f: &CheckFinding) -> bool {
        match self {
            Record::Dimension(c) => f.object.kind == "dimension" && f.object.id == *c.id,
            Record::Datum(d) => f.object.kind == "datum" && f.object.id == d.id,
            Record::Frame(r) => f.object.kind == "frame" && f.object.id == r.id,
        }
    }
}

impl Row<'_> {
    pub fn id(&self) -> String {
        match self.record {
            Record::Dimension(c) => self.host.dimension_id(&c.id),
            Record::Datum(d) => AnnotationId::Datum(d.id).to_string(),
            Record::Frame(f) => AnnotationId::Frame(f.id).to_string(),
        }
    }

    /// The features that made what it is on. A distance taken from two corners is on the flat faces
    /// it runs between, not on every feature that has a face at a corner; while the faces at one end
    /// can't be told, as when a corner is gone, it is on each of them. An end that has no name, as on the
    /// outline of a whole body, is the step's that made the body.
    fn makers(&self, s: &Session) -> BTreeSet<u64> {
        let (plane, now) = (self.host.plane, &self.host.now);
        let between = self.record.constraint().and_then(|c| faces_between(s, plane, now, c)).unwrap_or_default();
        let told = between.iter().all(|faces| !faces.is_empty());
        let mut makers: BTreeSet<u64> = between.iter().flatten().map(|face| made_by(s, &face.name).unwrap_or(face.origin_feature)).collect();
        for (target, _) in self.targets(s) {
            if target.kind != "vertex" {
                makers.extend(self.maker(s, &target));
            } else if !told {
                makers.extend(self.maker(s, &target));
                makers.extend(features_named(&target.name));
            }
        }
        let bodies = self.record.constraint().map(|c| now.measured_bodies(plane, c)).unwrap_or_default();
        makers.extend(bodies.into_iter().filter_map(|body| body_maker(s, body)));
        makers
    }

    /// The feature that made `target`, one of [`Row::targets`]: the one its name says. A name that
    /// says none, as past the naming depth, where a face is only a place on its body
    /// (`Cleat:face:0`), leaves the feature that made the body: the one the reference was saved
    /// with, or for a dimension, whose links save none, the body's.
    fn maker(&self, s: &Session, target: &ReferenceResult) -> Option<u64> {
        made_by(s, &target.name).or_else(|| self.record.controls().and_then(saved_maker)).or_else(|| body_maker(s, &target.body))
    }

    /// The faces, edges and corners it is on, each with how it stands: what it measures, for one on
    /// a dimension.
    fn targets(&self, s: &Session) -> Vec<(ReferenceResult, Status)> {
        match (self.record.constraint(), self.record.controls()) {
            (Some(constraint), _) => self.host.now.measured(constraint),
            (None, Some(controls)) => {
                let status = reference_status(s, self.host.plane, || &self.host.now, controls);
                references(controls).into_iter().map(|r| (r, status.clone())).collect()
            }
            (None, None) => Vec::new(),
        }
    }
}

/// The face or edge a query is about.
struct Asked {
    /// What the model has for it now: all of a hole, for a hole.
    parts: Vec<ReferencePart>,
    /// The name it has, or had when it was saved.
    name: String,
    body: Option<String>,
    /// The feature that made that body, when the model has the face or edge.
    maker: Option<u64>,
    path: Vec<u64>,
}

impl Asked {
    /// What `on` names. A point is looked for on the parts where they are shown, also after a move
    /// that isn't captured; from there on the name found there decides.
    fn read(s: &Session, on: OnParam) -> Result<Asked> {
        let refused = |e: solidcraft_doc::DocError| bad(QUERY, e.to_string());
        match on {
            OnParam { face: Some(face), edge: None, name: None, body: None, path } if path.is_empty() => {
                let face = s.placed_document().face_reference(&s.model, &face.pick, &face.path).map_err(refused)?;
                let parts = s.doc.feature_parts(&s.model, Reference::Face(&face));
                Ok(Asked { parts, name: face.name, body: Some(face.body), maker: Some(face.origin_feature), path: face.path })
            }
            OnParam { edge: Some(edge), face: None, name: None, body: None, path } if path.is_empty() => {
                let edge = s.placed_document().edge_reference(&s.model, &edge.pick, &edge.path).map_err(refused)?;
                let parts = s.doc.feature_parts(&s.model, Reference::Edge(&edge));
                Ok(Asked { parts, name: edge.name, body: Some(edge.body), maker: Some(edge.origin_feature), path: edge.path })
            }
            OnParam { name: Some(name), face: None, edge: None, body, path } => Asked::named(s, name, body, path),
            _ => Err(bad(QUERY, "`on` takes one of `face`, `edge` and `name`, and `body` and `path` only with `name`")),
        }
    }

    fn named(s: &Session, name: String, body: Option<String>, path: Vec<u64>) -> Result<Asked> {
        let state = s.model.state();
        let mut found: Vec<(&str, u64, Vec<ReferencePart>)> = Vec::new();
        for b in state.bodies.iter().filter(|b| body.as_ref().is_none_or(|wanted| *wanted == b.name)) {
            let face = ModelFace { body: b.name.clone(), origin_feature: b.feature, name: name.clone(), path: path.clone() };
            let edge = ModelEdge { body: b.name.clone(), origin_feature: b.feature, name: name.clone(), path: path.clone() };
            let faces = s.doc.feature_parts(&s.model, Reference::Face(&face));
            let parts = if faces.is_empty() { s.doc.feature_parts(&s.model, Reference::Edge(&edge)) } else { faces };
            if !parts.is_empty() {
                found.push((b.name.as_str(), b.feature, parts));
            }
        }
        if let [(first, ..), (second, ..), ..] = found.as_slice() {
            return Err(bad(QUERY, format!("`{name}` is on body `{first}` and on `{second}`: say which with `body`")));
        }
        let (maker, parts) = found.pop().map_or((None, Vec::new()), |(_, maker, parts)| (Some(maker), parts));
        Ok(Asked { parts, name, body, maker, path })
    }

    /// Whether `reference`, saved in component `saved_in` on a body that feature `maker` made (`None`
    /// for a dimension's, whose links save none), is what is asked about: found there now, or saved
    /// under its name when the model has nothing for one of the two any more.
    fn is(&self, s: &Session, saved_in: u64, reference: &ReferenceResult, maker: Option<u64>) -> bool {
        let (gone, found) = (self.parts.is_empty(), parts(s, reference, maker));
        if !gone && !found.is_empty() {
            return found.iter().any(|part| self.has(s, saved_in, part, &reference.path));
        }
        // What the model no longer has may be asked for without saying which placement it was on, and
        // every one is meant then. With a placement only what was saved for that one is.
        let here = match (self.path.is_empty(), reference.path.is_empty()) {
            (true, saved_without) => saved_without || gone,
            (false, true) => s.doc.is_saved_at(body_component(s, &reference.body), saved_in, &self.path),
            (false, false) => reference.path == self.path,
        };
        // A name that says no step is only a place on its body, and another body made under the same
        // name has others there.
        let same_body = || made_by(s, &reference.name).is_some() || maker.zip(self.maker).is_none_or(|(saved, now)| saved == now);
        here && same_edge(&reference.name, &self.name) && self.body.as_ref().is_none_or(|b| *b == reference.body) && same_body()
    }

    /// Whether `part`, saved in component `saved_in` for the placement `path`, is asked about: there
    /// only, or without a placement where that component has it ([`solidcraft_doc::Document::is_part_at`]).
    fn has(&self, s: &Session, saved_in: u64, part: &ReferencePart, path: &[u64]) -> bool {
        self.parts.iter().any(|asked| if path.is_empty() { s.doc.is_part_at(&s.model, part, saved_in, asked) } else { part == asked })
    }

    /// Whether a dimension measures it: by one of the faces and edges it is taken from, or as the
    /// distance between two flat faces, also while the other one is gone.
    fn is_measured(&self, s: &Session, host: &Host<'_>, c: &Constraint) -> bool {
        let saved_in = host.plane.component;
        host.now.measured(&c.id).iter().any(|(reference, _)| self.is(s, saved_in, reference, None))
            || (!self.parts.is_empty()
                && faces_between(s, host.plane, &host.now, &c.id).iter().flatten().flatten().any(|face| {
                    let found = s.doc.reference_shape(&s.model, Reference::Face(face));
                    found.is_some_and(|(part, _)| self.has(s, saved_in, &part, &face.path))
                }))
    }
}

/// The feature that made the body `controls` is on, as it was saved with it. `None` on a dimension.
fn saved_maker(controls: &ModelControls) -> Option<u64> {
    match controls {
        ModelControls::Face { face, .. } => Some(face.origin_feature),
        ModelControls::Edge { edge, .. } => Some(edge.origin_feature),
        ModelControls::Dimension { .. } => None,
    }
}

/// The face or edge of the model `reference` finds now, or the pieces a later step cut it into: what
/// is saved on it is lost then, and is still asked about with each piece. None for a corner, which is
/// no part of a face or an edge, and where the name says no step and the body isn't the one that
/// feature `maker` made.
fn parts(s: &Session, reference: &ReferenceResult, maker: Option<u64>) -> Vec<ReferencePart> {
    let Some(now) = s.model.state().body(&reference.body).map(|b| b.feature) else { return Vec::new() };
    let origin_feature = maker.filter(|_| made_by(s, &reference.name).is_none()).unwrap_or(now);
    let (body, name, path) = (reference.body.clone(), reference.name.clone(), reference.path.clone());
    match reference.kind.as_str() {
        "face" => s.doc.reference_parts(&s.model, Reference::Face(&ModelFace { body, origin_feature, name, path })),
        "edge" => s.doc.reference_parts(&s.model, Reference::Edge(&ModelEdge { body, origin_feature, name, path })),
        _ => Vec::new(),
    }
}

/// The feature that made the face or edge called `name`, when the name says. An edge between two
/// features' faces came with the later one: a hole's rim is the hole's, not the plate's.
pub(super) fn made_by(s: &Session, name: &str) -> Option<u64> {
    let read = EdgeName::parse(name).ok()?;
    // A deleted feature is no longer in the timeline: the edge went with it.
    let at = |id: &u64| s.doc.features.iter().position(|f| f.id == *id).unwrap_or(usize::MAX);
    read.faces.iter().filter_map(FaceName::feature).map(|f| f.0).max_by_key(at)
}

/// The component that body `name` is in, or was in while the model had it. `None` when the feature that
/// made it is gone too.
pub(super) fn body_component(s: &Session, name: &str) -> Option<u64> {
    let now = s.model.state().body(name).map(|b| s.doc.model_body_component(b));
    now.or_else(|| body_maker(s, name).map(|feature| s.doc.body_component(name, feature)))
}

fn query(s: &mut Session, p: &Value) -> Result<Value> {
    let request: QueryParams = crate::schema::read(QUERY, p)?;
    let s: &Session = s;
    let limit = request.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(bad(QUERY, format!("`limit` is 1 to {MAX_LIMIT}")));
    }
    if let Some(component) = request.component.filter(|c| !has_component(&s.doc, *c)) {
        return Err(bad(QUERY, format!("no component {component}")));
    }
    if let Some(plane) = request.plane.filter(|id| s.doc.annotations.plane(*id).is_none()) {
        return Err(bad(QUERY, format!("no annotation plane {plane}")));
    }
    // Reading a plane finds its projections again. A tolerance brings in the datums it names from any
    // plane, but only where a face or a step is asked about.
    let every_plane = request.on.is_some() || request.feature.is_some();
    let hosts: Vec<Host<'_>> = (s.doc.annotations.planes.iter())
        .filter(|plane| request.component.is_none_or(|c| c == plane.component))
        .filter(|plane| every_plane || request.plane.is_none_or(|id| id == plane.id))
        .map(|plane| Host { plane, now: plane_now(s, plane) })
        .collect();
    let mut rows: Vec<Row<'_>> = hosts.iter().flat_map(|host| host.records().map(move |record| Row { host, record, through: Vec::new() })).collect();
    if let Some(on) = request.on {
        let asked = Asked::read(s, on)?;
        // The dimensions that measure it, so what is on one of them is asked once.
        let measured: BTreeSet<(u64, &str)> = hosts
            .iter()
            .flat_map(|h| h.dimensions().map(move |c| (h, c)))
            .filter(|(h, c)| asked.is_measured(s, h, c))
            .map(|(h, c)| (h.plane.id, c.id.as_str()))
            .collect();
        rows = with_their_datums(rows, |row| match (row.record.constraint(), row.record.controls()) {
            (Some(constraint), _) => measured.contains(&(row.host.plane.id, constraint)),
            (None, controls) => controls.is_some_and(|c| references(c).iter().any(|r| asked.is(s, row.host.plane.component, r, saved_maker(c)))),
        });
        if rows.is_empty() && asked.parts.is_empty() {
            let (at, there) = if asked.path.is_empty() { ("of the model", "") } else { ("at that `path`", " there") };
            return Err(bad(QUERY, format!("no face or edge {at} is called `{}`, and no annotation is saved on one{there}", asked.name)));
        }
    }
    if let Some(feature) = &request.feature {
        // One that was deleted still has what was saved on it, by its id.
        let known = super::edit::feature_id(s, Some(&feature.0), QUERY);
        let id = known.as_ref().ok().copied().or(feature.0.as_u64());
        rows = with_their_datums(rows, |row| id.is_some_and(|id| row.makers(s).contains(&id)));
        if rows.is_empty() {
            known?;
        }
    }
    rows.retain(|row| request.plane.is_none_or(|id| id == row.host.plane.id) && request.kind.is_none_or(|kind| kind == row.record.kind()));
    let mut wrong = Findings::new(s);
    if request.status.is_some() || request.needs_attention.is_some() {
        for row in std::mem::take(&mut rows) {
            let (status, findings) = wrong.of(&row)?;
            if request.status.is_none_or(|wanted| wanted == status) && request.needs_attention.is_none_or(|wanted| wanted != findings.is_empty()) {
                rows.push(row);
            }
        }
    }
    let total = rows.len();
    let offset = request.offset.map_or(0, |o| usize::try_from(o).unwrap_or(usize::MAX)).min(total);
    let page = usize::try_from(limit).unwrap_or(usize::MAX);
    let items: Vec<RequirementResult> =
        rows.into_iter().skip(offset).take(page).map(|row| requirement(s, row, &mut wrong, request.members)).collect::<Result<_>>()?;
    let truncated = offset + items.len() < total;
    serde_json::to_value(QueryResult { items, total, offset, truncated }).map_err(EngineError::from)
}

/// The `rows` that are `asked` about, and the datums that the tolerances among them name, each once
/// and in its place in the list.
fn with_their_datums<'a>(rows: Vec<Row<'a>>, asked: impl Fn(&Row<'a>) -> bool) -> Vec<Row<'a>> {
    let rows: Vec<(Row<'a>, bool)> = rows
        .into_iter()
        .map(|row| {
            let on = asked(&row);
            (row, on)
        })
        .collect();
    let mut uses: BTreeMap<(u64, &str), Vec<u64>> = BTreeMap::new();
    for (row, _) in rows.iter().filter(|(_, on)| *on) {
        if let Record::Frame(frame) = row.record {
            for datum in &frame.datums {
                uses.entry((row.host.plane.component, datum.identifier.as_str())).or_default().push(frame.id);
            }
        }
    }
    rows.into_iter()
        .filter_map(|(mut row, on)| {
            if on {
                row.through.clear();
                return Some(row);
            }
            let Record::Datum(datum) = row.record else { return None };
            row.through = uses.get(&(row.host.plane.component, datum.letters.as_str()))?.clone();
            Some(row)
        })
        .collect()
}

/// What is wrong on each plane, as `annotation.check` finds it, worked out when first asked for.
pub(super) struct Findings<'a> {
    s: &'a Session,
    gdt: Vec<solidcraft_doc::drawing::gdt::Attention>,
    datums: BTreeMap<u64, Vec<super::annotation_rules::Datum>>,
    planes: BTreeMap<u64, (Option<CheckFinding>, Vec<CheckFinding>)>,
}

impl<'a> Findings<'a> {
    pub fn new(s: &'a Session) -> Self {
        Findings { s, gdt: s.doc.annotations.findings(&s.doc.units), datums: BTreeMap::new(), planes: BTreeMap::new() }
    }

    /// The findings with `edited`, a changed copy of a plane of the design, in that plane's place: a datum
    /// on it is where `edited` has it, for every tolerance that names it.
    pub fn with(s: &'a Session, edited: &AnnotationPlane) -> Self {
        let planes = s.doc.annotations.planes.iter().map(|plane| if plane.id == edited.id { edited } else { plane });
        let datums = BTreeMap::from([(edited.component, datums_on(s, edited.component, planes))]);
        Findings { datums, ..Findings::new(s) }
    }

    /// How `row` stands and what is wrong with it, its plane's finding first. On a plane that isn't
    /// found only how the row itself stands is told, as the plane's place now says nothing. That a
    /// plane measures its part as it stood before it was turned is told of its dimensions, and of
    /// what is on them.
    pub fn of(&mut self, row: &Row<'_>) -> Result<(StatusWord, Vec<RequirementFinding>)> {
        let plane = row.host.plane;
        let (hosted, on) = match self.planes.entry(plane.id) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => {
                let hosted = plane_finding(self.s, plane);
                let mut on = on_plane(self.s, plane, &row.host.now, &self.gdt, &mut self.datums, None)?.0;
                if hosted.is_some() {
                    on.retain(|f| standing(f.kind).is_some());
                }
                new.insert((hosted, on))
            }
        };
        let turned = on.iter().filter(|f| f.kind == CheckKind::TurnedPart && row.record.constraint().is_some());
        let own: Vec<&CheckFinding> = on.iter().filter(|f| row.record.is(f)).collect();
        let status = own.iter().copied().chain(hosted.as_ref()).find_map(|f| standing(f.kind)).unwrap_or(StatusWord::Ok);
        let told = |f: &CheckFinding, on_plane: bool| RequirementFinding { kind: f.kind, why: f.why.clone(), fix: f.fix.clone(), on_plane };
        let findings = hosted.iter().chain(turned).map(|f| told(f, true)).chain(own.into_iter().map(|f| told(f, false))).collect();
        Ok((status, findings))
    }
}

/// How a reference with a finding of this kind stands, when the finding is about that.
pub(super) fn standing(kind: CheckKind) -> Option<StatusWord> {
    match kind {
        CheckKind::Lost => Some(StatusWord::Lost),
        CheckKind::Ambiguous => Some(StatusWord::Ambiguous),
        CheckKind::Suppressed => Some(StatusWord::Suppressed),
        CheckKind::Failed => Some(StatusWord::Failed),
        CheckKind::Unmeasurable => Some(StatusWord::Unmeasurable),
        _ => None,
    }
}

fn requirement(s: &Session, row: Row<'_>, wrong: &mut Findings<'_>, members: bool) -> Result<RequirementResult> {
    let annotations = &s.doc.annotations;
    let plane = row.host.plane;
    let standard = annotations.standard_in_use(plane.component, &s.doc.units);
    let (status, findings) = wrong.of(&row)?;
    let frames = |ids: &[u64]| -> Vec<String> { ids.iter().map(|id| AnnotationId::Frame(*id).to_string()).collect() };
    let targets = row
        .targets(s)
        .into_iter()
        .map(|(reference, status)| {
            let gone = kind_of(status, "its reference");
            let status = gone.as_ref().and_then(|(kind, _)| standing(*kind)).unwrap_or(StatusWord::Ok);
            TargetResult { made_by: row.maker(s, &reference), reference, status, why: gone.map(|(_, why)| why) }
        })
        .filter(|target| members || target.status != StatusWord::Ok)
        .collect();
    let text;
    let (mut tolerance, mut dimension, mut letters, mut used_by) = (None, None, None, Vec::new());
    match row.record {
        Record::Dimension(c) => {
            let read = read_now(s, row.host, c);
            text = read.0;
            dimension = Some(read.1);
            used_by = (row.host.controlled())
                .filter(|other| other.constraint() == Some(&c.id))
                .map(|record| Row { host: row.host, record, through: Vec::new() }.id())
                .collect();
        }
        Record::Datum(d) => {
            text = Some(d.letters.clone());
            letters = Some(d.letters.clone());
            used_by = frames(&annotations.frames_naming(plane.component, &d.letters));
        }
        Record::Frame(f) => {
            text = frame_text(s, &f.frame(standard));
            tolerance = Some(ToleranceResult {
                characteristic: f.characteristic,
                tolerance_mm: f.zone.value_mm,
                zone: f.zone.shape,
                modifiers: f.zone.material.into_iter().collect(),
                projected_height_mm: f.zone.projected_height_mm,
                filters: f.filters.clone(),
                datums: (f.datums.iter())
                    .map(|d| DatumUse {
                        letters: d.identifier.clone(),
                        id: annotations.datum_lettered(plane.component, &d.identifier).map(|d| AnnotationId::Datum(d.id).to_string()),
                        modifiers: d.material.into_iter().collect(),
                    })
                    .collect(),
            });
        }
    }
    Ok(RequirementResult {
        id: row.id(),
        kind: row.record.kind(),
        component: plane.component,
        plane: plane.id,
        hidden: plane.hidden,
        text,
        standard: StandardInUse {
            name: standard_word(standard).into(),
            from: if annotations.standards.contains_key(&plane.component) { StandardFrom::Chosen } else { StandardFrom::Units },
        },
        tolerance,
        dimension,
        letters,
        of: row.record.controls().and(row.record.constraint()).map(|c| row.host.dimension_id(c)),
        used_by,
        through: frames(&row.through),
        status,
        findings,
        targets,
    })
}

/// Frame `frame` as the window writes it, in the design's length unit.
pub(super) fn frame_text(s: &Session, frame: &gdt::Frame) -> Option<String> {
    crate::drawing_scene::gdt::frame_cells(frame, &s.doc.units).ok().map(|cells| cells.join(" | "))
}

/// Dimension `c` of `host` as it reads now, in words and in numbers.
pub(super) fn read_now(s: &Session, host: &Host<'_>, c: &Constraint) -> (Option<String>, DimensionResult) {
    let value = host.now.known_reading(host.plane, &c.id);
    let text = value.map(|v| dimension_text(c, v, solidcraft_doc::display_units::unit_scale(&s.doc.units).0));
    let mut content = measured(c, value);
    if value.is_none() && host.now.is_lost(&c.id) {
        content.notes.push("it runs between two places and one of them isn't found, so what it measured isn't known".to_owned());
    }
    (text, content)
}

/// Dimension `c`, which reads `value` (mm, or radians for an angle), with its limits.
pub(super) fn measured(c: &Constraint, value: Option<f64>) -> DimensionResult {
    let angle = c.kind.is_angle();
    // What the solver leaves behind the ninth place isn't the design's.
    let shown = |v: f64| (if angle { v.to_degrees() } else { v } * 1e9).round() / 1e9;
    let mut notes = Vec::new();
    let (mut upper, mut lower, mut fit) = (None, None, None);
    match &c.tolerance {
        Some(DimensionTolerance::PlusMinus { plus, minus }) => {
            upper = value.map(|v| shown(v + plus));
            lower = value.map(|v| shown(v - minus));
        }
        Some(DimensionTolerance::Limits { upper: most, lower: least }) => (upper, lower) = (Some(shown(*most)), Some(shown(*least))),
        Some(DimensionTolerance::Fit { fit: code }) => {
            fit = Some(code.clone());
            // A fit is for a diameter or a width, not for a radius.
            let size = value.map(shown).filter(|_| !matches!(c.kind, ConstraintKind::Radius { .. }));
            match size.and_then(|v| Some((v, fit_deviations(code, v)?))) {
                Some((v, [least, most])) => (upper, lower) = (Some(shown(v + most)), Some(shown(v + least))),
                None if value.is_none() => {}
                None => notes.push(format!("the limits of {code} here are not worked out yet: read them from the fit's table")),
            }
        }
        None => {}
    }
    if let Some(count) = c.count.filter(|n| *n > 1) {
        notes.push(format!("it is for {count} like features, and the design saves only the one it measures"));
    }
    DimensionResult {
        measures: match c.kind {
            ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => Measures::Diameter,
            ConstraintKind::Radius { .. } => Measures::Radius,
            ConstraintKind::ArcLength { .. } => Measures::ArcLength,
            ConstraintKind::PatternSpacing { .. } => Measures::Spacing,
            _ if angle => Measures::Angle,
            _ => Measures::Distance,
        },
        nominal: value.map(shown),
        upper,
        lower,
        unit: if angle { Unit::Deg } else { Unit::Mm },
        fit,
        role: c.role,
        quantity: c.count,
        notes,
    }
}
