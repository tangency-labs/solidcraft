//! `annotation.compare` (#36628, its first step): the datum features, dimensions and feature
//! control frames of the open design beside those of a saved version of it, as data. Each
//! requirement is found again by its id, then, as a proposal, by its type, letters and the
//! persistent names of its faces, and says what became of it: unchanged, tighter, looser, on other
//! faces, shown elsewhere, or not known. What isn't certain stays open and is never read as equal.
//!
//! The saved design is opened in a session of its own, as a linked design is, and dropped: neither
//! design is changed and nothing is written. Values are compared in the model's own units (mm and
//! radians), so another display unit changes nothing. Tighter and looser are said only of limits
//! that can be compared: the same size, the same kind of tolerance, on the same faces.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use serde_json::{Value, json};
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls, ModelDatum, ModelFrame};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::persistent_name::{self, EdgeName};
use solidcraft_geom::gdt::{DatumReference, MaterialModifier};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Plane;
use solidcraft_sketch::{Constraint, DimensionTolerance, Link, LinkSource};

use super::CommandSpec;
use super::annotation::{dimension_links, dimension_text, has_component, plane_now};
use super::drawing_dimension::status_words;
use crate::params::bad;
use crate::schema::annotation::{
    CompareCause, CompareChange, CompareCount, CompareParams, CompareResult, CompareRow, ComparedKind, ComparedPart, ComparedRecord,
    DEFAULT_COMPARED_ROWS, MAX_COMPARED_ROWS, MatchedBy, ReferenceResult,
};
use crate::schema::drawing_gdt::standard_word;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

#[path = "annotation_compare_scope.rs"]
mod scope;
use scope::{Scope, Scopes};

const COMPARE: &str = "annotation.compare";
const CONTRACT: TypedContract<CompareParams> = TypedContract::new();

/// The most requirements of one version compared in one call.
const MAX_REQUIREMENTS: usize = 20_000;
/// The most candidates a row lists.
const MAX_CANDIDATES: usize = 20;
/// The most features a warning names.
const MAX_NAMED: usize = 10;
/// The longest opening and comparing the saved design may take.
const TIME_LIMIT: Duration = Duration::from_secs(600);
/// Below this two typed numbers are one (mm or radians): what a unit's conversion rounds.
const SAME_TYPED: f64 = 1e-9;
/// Below this two measured lengths are one, in mm: a nanometre.
const SAME_LENGTH: f64 = 1e-6;
/// Below this two measured angles are one, in radians.
const SAME_ANGLE: f64 = 1e-9;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(COMPARE, "Compare Annotations", crate::checked!("annotation.compare", compare))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CompareResult>)
    .params(
        "path?: a saved design (default: this design's own file, so what changed since the last save); component?: id (default: every component); limit?: 1 to 1000 (default 200); offset? → {path, warnings?, counts: [{change, count}], total, offset, next_offset, rows: [{kind: standard|datum|dimension|frame, component, change, matched_by?, before?, after?, causes?, why?, candidates?}]}: every datum feature, dimension and feature control frame of the saved design (before) and the open one (after). change is unresolved (not known: no certain counterpart, or what it is on isn't found; never read as equal), moved_to_other_faces, changed (not comparable, such as another datum order, modifier, size or area), tighter, looser, added, removed, presentation_only (its place, its leader, how its limits are written) or unchanged; rows come in that order. causes lists every reason on its own, [{what, change, before?, after?, delta?, unit?, lost_mm2?, added_mm2?, why}], so a tighter tolerance and a moved leader are two. matched_by says how the two versions were paired: id is certain; letters_and_faces, letters, faces and type_and_faces are proposals to confirm. Values are in mm and degrees whatever units the designs use; tighter and looser compare the limits of the same size on the same faces. A flat face says which area it lost and gained; a curved one its areas. Fit codes such as H7 are compared as text, their limits aren't known here. Where a component is placed isn't compared. The saved design is opened on its own and rebuilt if needed, never changed; a design keeps no older versions inside, so give the file of one. Read-only.",
    )];

fn compare(s: &mut Session, p: &Value) -> Result<Value> {
    let request: CompareParams = crate::schema::read(COMPARE, p)?;
    let limit = request.limit.unwrap_or(DEFAULT_COMPARED_ROWS);
    if !(1..=MAX_COMPARED_ROWS).contains(&limit) {
        return Err(bad(COMPARE, format!("`limit` is 1 to {MAX_COMPARED_ROWS}")));
    }
    let offset = request.offset.unwrap_or(0);
    let path = match &request.path {
        Some(path) if super::file::usable_path(path) => path.clone(),
        Some(_) => return Err(bad(COMPARE, "`path` must be a saved design's path, not blank and under 4096 bytes")),
        None => s
            .design_path()
            .map(str::to_owned)
            .ok_or_else(|| bad(COMPARE, "this design has no file yet: give `path`, a saved design to compare it with"))?,
    };
    let own = s.design_path().map(str::to_owned);
    let bytes = solidcraft_io::vfs::read_design_path(&path, own.as_deref(), solidcraft_io::limits::max_design_bytes())
        .map_err(|e| solidcraft_io::limits::explain(solidcraft_io::limits::Kind::Design, e))
        .map_err(|e| bad(COMPARE, format!("`{path}` can't be read: {e}")))?;
    let (compared, late) = super::within_time(TIME_LIMIT, || -> Result<CompareResult> {
        let (old, mut warnings) = open(&path, &bytes, s.validation())?;
        if super::caller_cancelled() {
            return Err(EngineError::Cancelled(COMPARE.into()));
        }
        if let Some(component) = request.component
            && !has_component(&s.doc, component)
            && !has_component(&old.doc, component)
        {
            return Err(bad(COMPARE, format!("neither design has a component {component}")));
        }
        warnings.extend(not_rebuilt(s, "this design"));
        let found = compared(&old, s, request.component, &mut warnings)?;
        let total = found.drafts.len();
        let counts = CompareChange::ALL
            .iter()
            .map(|&change| CompareCount { change, count: found.drafts.iter().filter(|d| d.change == change).count() })
            .filter(|c| c.count > 0)
            .collect();
        let rows = found.page(offset, limit);
        let next = offset.saturating_add(rows.len());
        let next_offset = (!rows.is_empty() && next < total).then_some(next);
        Ok(CompareResult { path: path.clone(), warnings, counts, total, offset, next_offset, rows })
    });
    if late {
        return Err(EngineError::Other(format!(
            "comparing with `{path}` took longer than {} minutes and was stopped: open it and save it once, so that it needn't be rebuilt",
            TIME_LIMIT.as_secs() / 60
        )));
    }
    serde_json::to_value(compared?).map_err(EngineError::from)
}

/// The saved design in `bytes`, opened in a session of its own, with what to know about it.
fn open(path: &str, bytes: &[u8], validation: solidcraft_kernel::Validation) -> Result<(Session, Vec<String>)> {
    let read = if solidcraft_io::is_design_container(bytes) {
        solidcraft_io::read_design_with_model(bytes)
    } else {
        solidcraft_io::read_design(bytes).map(|doc| (doc, None))
    };
    let (doc, saved) = read.map_err(|e| bad(COMPARE, format!("`{path}` isn't a design this build can read: {e}")))?;
    let mut warnings: Vec<String> = doc.newer_file.iter().flat_map(|file| file.warnings()).collect();
    let session = Session::opened_at_validating_with_repairs_no_provenance(doc, saved.as_ref(), Some(path), validation).0;
    warnings.extend(not_rebuilt(&session, "the saved design"));
    Ok((session, warnings))
}

/// The features of `s` that failed, in a sentence: what is on them reads unresolved.
fn not_rebuilt(s: &Session, whose: &str) -> Option<String> {
    let failed: Vec<&str> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.as_str()).collect();
    let more = failed.len().saturating_sub(MAX_NAMED);
    let named = failed.get(..failed.len().min(MAX_NAMED)).unwrap_or_default().join(", ");
    let rest = if more > 0 { format!(" and {more} more") } else { String::new() };
    (!failed.is_empty()).then(|| format!("features of {whose} that don't rebuild: {named}{rest}"))
}

/// One face, edge or corner a requirement is on.
#[derive(Clone, Debug)]
struct Ref {
    kind: &'static str,
    /// Its body, as its own version calls it.
    body: String,
    /// Its body as the open design calls it: a body renamed since then keeps its requirements.
    now: String,
    /// The feature that made its body, when the record keeps it.
    origin: Option<u64>,
    /// Its persistent name, as it is written now; empty when it has none.
    name: String,
    path: Vec<u64>,
    /// For what a plane's link projects: the link's source.
    source: Option<LinkSource>,
}

impl Ref {
    fn of(controls: &ModelControls, renamed: &Renamed) -> Option<Ref> {
        let (kind, body, origin, name, path) = match controls {
            ModelControls::Face { face: f, .. } => ("face", &f.body, f.origin_feature, persistent_name::written_now(&f.name).into_owned(), &f.path),
            ModelControls::Edge { edge: e, .. } => ("edge", &e.body, e.origin_feature, edge_name(&e.name), &e.path),
            ModelControls::Dimension { .. } => return None,
        };
        Some(Ref { kind, body: body.clone(), now: renamed.now(body), origin: Some(origin), name, path: path.clone(), source: None })
    }

    /// What a plane's link projects.
    fn of_link(link: &Link, renamed: &Renamed) -> Ref {
        let text = |n: &Option<String>| n.clone().unwrap_or_default();
        let (kind, body, name) = match &link.source {
            LinkSource::Face { body, .. } => ("face", body.clone(), persistent_name::written_now(&text(&link.face_name)).into_owned()),
            LinkSource::Edge { body, .. } => {
                let name = link.edge_name.as_ref().or_else(|| link.curve_edges.first());
                ("edge", body.clone(), name.map(|n| edge_name(n)).unwrap_or_default())
            }
            LinkSource::Vertex { body, .. } => ("vertex", body.clone(), text(&link.vertex_name)),
            LinkSource::Body { body } => ("body", body.clone(), "body".into()),
            LinkSource::Origin => ("origin", String::new(), "origin".into()),
            LinkSource::ConstructionPoint { feature } => ("point", String::new(), format!("F{feature}")),
            LinkSource::ConstructionAxis { feature } => ("axis", String::new(), format!("F{feature}")),
            LinkSource::ConstructionPlane { feature } => ("plane", String::new(), format!("F{feature}")),
            LinkSource::Axis { name } | LinkSource::SketchAxis { name } => ("axis", String::new(), name.clone()),
            LinkSource::Plane { name } => ("plane", String::new(), name.clone()),
            LinkSource::SketchCurve { sketch, curve } => ("curve", String::new(), format!("F{sketch}:{curve}")),
            LinkSource::SketchPoint { sketch, point } => ("point", String::new(), format!("F{sketch}:{point}")),
            _ => ("other", String::new(), String::new()),
        };
        Ref { kind, now: renamed.now(&body), body, origin: None, name, path: Vec::new(), source: Some(link.source.clone()) }
    }

    fn body_of(&self) -> scope::BodyOf<'_> {
        (&self.body, self.origin)
    }

    /// Whether the two are one thing; `None` when a name is missing and it can't be told.
    fn same(&self, other: &Ref) -> Option<bool> {
        if self.kind != other.kind {
            return Some(false);
        }
        if self.name.is_empty() || other.name.is_empty() {
            return (self.source.is_some() && self.source == other.source).then_some(true);
        }
        let one_origin = self.origin.zip(other.origin).is_none_or(|(a, b)| a == b);
        Some(self.name == other.name && self.now == other.now && self.path == other.path && one_origin)
    }

    fn result(&self) -> ReferenceResult {
        ReferenceResult { kind: self.kind.into(), body: self.body.clone(), name: self.name.clone(), path: self.path.clone() }
    }
}

/// An edge's name as it is written now.
fn edge_name(name: &str) -> String {
    if !persistent_name::in_old_form(name) {
        return name.to_owned();
    }
    EdgeName::parse(name).map_or_else(|_| name.to_owned(), |e| e.to_string())
}

/// The bodies of the saved design that have another name in the open one: made by the same
/// feature, the only one of it without a counterpart by name.
#[derive(Default)]
struct Renamed(BTreeMap<String, String>);

impl Renamed {
    fn between(old: &Session, new: &Session) -> Renamed {
        let (a, b) = (old.model.state(), new.model.state());
        let gone = |from: &solidcraft_doc::ModelState, to: &solidcraft_doc::ModelState| {
            let names: HashSet<&str> = to.bodies.iter().map(|b| b.name.as_str()).collect();
            let mut by_feature: BTreeMap<u64, Vec<String>> = BTreeMap::new();
            for body in from.bodies.iter().filter(|b| !names.contains(b.name.as_str())) {
                by_feature.entry(body.feature).or_default().push(body.name.clone());
            }
            by_feature
        };
        let now = gone(&b, &a);
        Renamed(
            gone(&a, &b)
                .into_iter()
                .filter_map(|(feature, before)| match (before.as_slice(), now.get(&feature).map(Vec::as_slice)) {
                    ([from], Some([to])) => Some((from.clone(), to.clone())),
                    _ => None,
                })
                .collect(),
        )
    }

    fn now(&self, body: &str) -> String {
        self.0.get(body).map_or(body, String::as_str).to_owned()
    }
}

/// What one version asks for.
enum Content<'a> {
    Datum(&'a ModelDatum),
    Frame(&'a ModelFrame),
    /// With what it measures now, in mm or radians.
    Dimension(Box<Constraint>, Option<f64>),
}

/// A requirement's id among its kind: a dimension's is its plane's and its constraint's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Key<'a> {
    Record(u64),
    Dimension(u64, &'a str),
}

/// One requirement of one version.
struct Item<'a> {
    kind: ComparedKind,
    plane: &'a AnnotationPlane,
    key: Key<'a>,
    refs: Vec<Ref>,
    /// For a frame or datum on a size: what that dimension measures.
    size: Option<String>,
    /// Its status on its own model, and why when it isn't ok.
    status: (&'static str, Option<String>),
    content: Content<'a>,
    text: Option<String>,
}

/// What two requirements are paired by when their ids don't: the letters or the type, and the faces.
type Trait = (ComparedKind, u64, String, Vec<(&'static str, String, String, Vec<u64>)>);

impl Item<'_> {
    fn component(&self) -> u64 {
        self.plane.component
    }

    fn controls(&self) -> Option<&ModelControls> {
        match &self.content {
            Content::Datum(d) => Some(&d.controls),
            Content::Frame(f) => Some(&f.controls),
            Content::Dimension(..) => None,
        }
    }

    /// Where it is shown, in mm on its plane.
    fn at(&self) -> Option<[f64; 2]> {
        match &self.content {
            Content::Datum(d) => Some(d.at),
            Content::Frame(f) => Some(f.at),
            Content::Dimension(c, _) => c.text.map(Into::into),
        }
    }

    fn record(&self) -> ComparedRecord {
        ComparedRecord {
            id: match self.key {
                Key::Record(id) => id.into(),
                Key::Dimension(_, id) => id.into(),
            },
            plane: Some(self.plane.id),
            text: self.text.clone(),
            references: self.refs.iter().map(Ref::result).collect(),
            status: self.status.0.into(),
        }
    }

    /// The type a frame or a dimension has; a datum feature has none.
    fn type_name(&self) -> Option<String> {
        match &self.content {
            Content::Datum(_) => None,
            Content::Frame(f) => Some(word(f.characteristic)),
            Content::Dimension(c, _) => Some(measures(c)),
        }
    }

    fn letters(&self) -> Option<&str> {
        match &self.content {
            Content::Datum(d) => Some(&d.letters),
            _ => None,
        }
    }

    /// Its faces and edges, in an order of their own; none when one of them has no name.
    fn faces(&self) -> Option<Vec<(&'static str, String, String, Vec<u64>)>> {
        let named = |r: &Ref| (!r.name.is_empty()).then(|| (r.kind, r.name.clone(), r.now.clone(), r.path.clone()));
        let mut faces: Vec<_> = self.refs.iter().map(named).collect::<Option<_>>()?;
        faces.sort();
        (!faces.is_empty()).then_some(faces)
    }

    /// What it is paired by at `level`, when it has that.
    fn trait_at(&self, level: MatchedBy) -> Option<Trait> {
        let of = |text: String, faces| Some((self.kind, self.component(), text, faces));
        match level {
            MatchedBy::Id => None,
            MatchedBy::LettersAndFaces => of(self.letters()?.to_owned(), self.faces()?),
            MatchedBy::Letters => of(self.letters()?.to_owned(), Vec::new()),
            MatchedBy::Faces => self.letters().and_then(|_| of(String::new(), self.faces()?)),
            MatchedBy::TypeAndFaces => of(self.type_name()?, self.faces()?),
        }
    }

    /// Whether the two are on at least one same face or edge.
    fn shares_a_face(&self, other: &Item) -> bool {
        self.refs.iter().any(|r| other.refs.iter().any(|o| r.same(o) == Some(true)))
    }
}

/// The word a value is saved as.
fn word(value: impl serde::Serialize) -> String {
    serde_json::to_value(value).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// What a dimension measures: its type and the choices that go with it, without its value and the
/// geometry it is on.
fn measures(c: &Constraint) -> String {
    let mut out = String::new();
    if let Ok(Value::Object(fields)) = serde_json::to_value(&c.kind) {
        out.push_str(fields.get("type").and_then(Value::as_str).unwrap_or_default());
        for field in ["inside", "far", "flip", "second", "reverse", "axis", "circles"] {
            match fields.get(field) {
                None | Some(Value::Null | Value::Bool(false)) => {}
                Some(Value::String(v)) => out.push_str(&format!(" {v}")),
                Some(_) => out.push_str(&format!(" {field}")),
            }
        }
    }
    out
}

/// A status as a record says it, and why when it isn't ok; `what` is what it is the status of.
fn words(status: Status, what: &str) -> (&'static str, Option<String>) {
    let (word, why, found) = status_words(status);
    let why = why.or_else(|| match word {
        "ok" => None,
        "ambiguous" => Some(format!("{what} matches {} things on the model", found.len())),
        _ => Some(format!("{what} is {word}")),
    });
    (word, why)
}

/// One version, read once.
struct Version<'a> {
    s: &'a Session,
    items: Vec<Item<'a>>,
    /// Where each annotation plane lies now, when it is found.
    planes: HashMap<u64, Option<Plane>>,
    /// The datum features of each component, by letters.
    datums: HashMap<(u64, &'a str), Vec<usize>>,
}

/// The requirements of `s`, in plane order and on each plane datums, dimensions, frames. Lengths in
/// their texts are `scale` per mm.
fn version<'a>(s: &'a Session, component: Option<u64>, scale: f64, renamed: &Renamed, whose: &str) -> Result<Version<'a>> {
    let annotations = &s.doc.annotations;
    let planes: Vec<&AnnotationPlane> = annotations.planes.iter().filter(|p| component.is_none_or(|c| c == p.component)).collect();
    let dimensions = |p: &AnnotationPlane| p.sketch.constraints.iter().filter(|c| c.kind.is_dimension()).count();
    let count: usize = planes.iter().map(|p| p.datums.len() + p.frames.len() + dimensions(p)).sum();
    if count > MAX_REQUIREMENTS {
        return Err(bad(
            COMPARE,
            format!(
                "{whose} has {count} dimensions, datum features and frames here, more than {MAX_REQUIREMENTS}: compare one `component` at a time"
            ),
        ));
    }
    let (values, state) = (s.doc.evaluation_values(), s.model.state());
    let mut found = Version { s, items: Vec::with_capacity(count), planes: HashMap::new(), datums: HashMap::new() };
    for plane in planes {
        if super::caller_cancelled() {
            return Err(EngineError::Cancelled(COMPARE.into()));
        }
        found.planes.insert(plane.id, s.doc.annotation_plane_frame(&values, &state, plane).ok());
        let standard = annotations.standard_in_use(plane.component, &s.doc.units);
        let now = (dimensions(plane) > 0).then(|| plane_now(s, plane));
        let by_id: HashMap<&str, &Constraint> =
            now.iter().flat_map(|n| &n.sketch.constraints).filter(|c| c.kind.is_dimension()).map(|c| (c.id.as_str(), c)).collect();
        let links = |id: &str| -> Vec<Ref> {
            let Some((now, c)) = now.as_ref().zip(by_id.get(id)) else { return Vec::new() };
            dimension_links(&now.sketch, c).into_iter().map(|l| Ref::of_link(l, renamed)).collect()
        };
        let is_lost = |id: &str| now.as_ref().is_some_and(|n| n.is_lost(id));
        // What is on a plane that isn't found reads as its plane does.
        let on_plane = words(s.doc.annotation_plane_status(&s.model, plane), "the plane it is on");
        let on = |controls: &ModelControls| match controls {
            ModelControls::Dimension { constraint } => (links(constraint), by_id.get(constraint.as_str()).map(|c| measures(c))),
            _ => (Ref::of(controls, renamed).into_iter().collect(), None),
        };
        let status = |controls: &ModelControls| match controls {
            _ if on_plane.0 != "ok" => on_plane.clone(),
            ModelControls::Dimension { constraint } if is_lost(constraint) => {
                ("lost", Some("what its dimension measures is gone from the model".to_owned()))
            }
            _ => words(s.doc.resolve_model_controls(&s.model, plane, controls).0, "what it is on"),
        };
        for d in &plane.datums {
            let (refs, size) = on(&d.controls);
            found.datums.entry((plane.component, d.letters.as_str())).or_default().push(found.items.len());
            found.items.push(Item {
                kind: ComparedKind::Datum,
                plane,
                key: Key::Record(d.id),
                refs,
                size,
                status: status(&d.controls),
                content: Content::Datum(d),
                text: Some(d.letters.clone()),
            });
        }
        for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
            let current = by_id.get(c.id.as_str()).copied().unwrap_or(c);
            let value = now.as_ref().and_then(|n| solidcraft_sketch::measure_dimension(&n.sketch, &current.kind));
            let status = if on_plane.0 != "ok" {
                on_plane.clone()
            } else if is_lost(&c.id) {
                ("lost", Some("what it measures is gone from the model".to_owned()))
            } else if value.is_none() {
                ("unmeasurable", Some("it can't be measured on the model".to_owned()))
            } else {
                ("ok", None)
            };
            found.items.push(Item {
                kind: ComparedKind::Dimension,
                plane,
                key: Key::Dimension(plane.id, &c.id),
                refs: links(&c.id),
                size: None,
                status,
                text: value.map(|v| dimension_text(current, v, scale)),
                content: Content::Dimension(Box::new(current.clone()), value),
            });
        }
        for f in &plane.frames {
            let (refs, size) = on(&f.controls);
            found.items.push(Item {
                kind: ComparedKind::Frame,
                plane,
                key: Key::Record(f.id),
                refs,
                size,
                status: status(&f.controls),
                content: Content::Frame(f),
                text: f.frame(standard).text().ok(),
            });
        }
    }
    Ok(found)
}

/// Which requirements of the two versions are one, by their places in [`Version::items`].
#[derive(Default)]
struct Pairs {
    matched: Vec<(usize, usize, MatchedBy)>,
    /// One id, on two things that have nothing in common.
    contradicted: Vec<(usize, usize)>,
    /// Several that could be each other: the saved design's and the open one's.
    ambiguous: Vec<(Vec<usize>, Vec<usize>)>,
    removed: Vec<usize>,
    added: Vec<usize>,
}

/// Pair `old` with `new`: by id where the two have something in common, then what is left by its
/// letters, type and faces, where only one of each fits.
fn pairs(old: &[Item], new: &[Item]) -> Pairs {
    let mut out = Pairs::default();
    let mut left: BTreeSet<usize> = (0..old.len()).collect();
    let mut free: BTreeSet<usize> = (0..new.len()).collect();
    let by_id: HashMap<(ComparedKind, u64, Key), usize> = new.iter().enumerate().map(|(i, n)| ((n.kind, n.component(), n.key), i)).collect();
    let mut doubted = Vec::new();
    for (i, a) in old.iter().enumerate() {
        let Some(&j) = by_id.get(&(a.kind, a.component(), a.key)) else { continue };
        let Some(b) = new.get(j) else { continue };
        if a.shares_a_face(b) || (a.letters().is_some() && a.letters() == b.letters()) {
            out.matched.push((i, j, MatchedBy::Id));
            left.remove(&i);
            free.remove(&j);
        } else {
            doubted.push((i, j));
        }
    }
    // An id on other faces: it moved there, unless what is left has a better counterpart. Two copies
    // of a design edited apart, or an undo, can give one id to two requirements.
    let count = |items: &[Item], among: &BTreeSet<usize>| {
        let mut n: HashMap<Trait, usize> = HashMap::new();
        for t in among.iter().filter_map(|i| items.get(*i)?.trait_at(MatchedBy::TypeAndFaces)) {
            *n.entry(t).or_default() += 1;
        }
        n
    };
    let (olds, news) = (count(old, &left), count(new, &free));
    for (i, j) in doubted {
        let (Some(a), Some(b)) = (old.get(i), new.get(j)) else { continue };
        let known = |item: &Item, others: &HashMap<Trait, usize>| item.trait_at(MatchedBy::TypeAndFaces).is_some_and(|t| others.contains_key(&t));
        if a.type_name().is_some() && a.type_name() == b.type_name() && !known(a, &news) && !known(b, &olds) {
            out.matched.push((i, j, MatchedBy::Id));
            left.remove(&i);
            free.remove(&j);
        } else {
            out.contradicted.push((i, j));
        }
    }
    for level in [MatchedBy::LettersAndFaces, MatchedBy::Letters, MatchedBy::Faces, MatchedBy::TypeAndFaces] {
        let mut groups: BTreeMap<Trait, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
        for i in &left {
            if let Some(t) = old.get(*i).and_then(|a| a.trait_at(level)) {
                groups.entry(t).or_default().0.push(*i);
            }
        }
        for j in &free {
            if let Some(group) = new.get(*j).and_then(|b| b.trait_at(level)).and_then(|t| groups.get_mut(&t)) {
                group.1.push(*j);
            }
        }
        for (a, b) in groups.into_values().filter(|(_, b)| !b.is_empty()) {
            for i in &a {
                left.remove(i);
            }
            for j in &b {
                free.remove(j);
            }
            match (a.as_slice(), b.as_slice()) {
                ([i], [j]) => out.matched.push((*i, *j, level)),
                _ => out.ambiguous.push((a, b)),
            }
        }
    }
    out.contradicted.retain(|(i, j)| left.contains(i) && free.contains(j));
    for (i, j) in &out.contradicted {
        left.remove(i);
        free.remove(j);
    }
    out.removed = left.into_iter().collect();
    out.added = free.into_iter().collect();
    out
}

/// A row before it is written out: its requirements by their places in [`Version::items`].
struct Draft {
    kind: ComparedKind,
    component: u64,
    change: CompareChange,
    matched_by: Option<MatchedBy>,
    old: Option<usize>,
    new: Option<usize>,
    causes: Vec<CompareCause>,
    why: Option<String>,
    /// Its group in [`Compared::groups`], when several could be it.
    group: Option<usize>,
}

/// The whole comparison, its rows in the reply's order.
struct Compared<'a> {
    old: Version<'a>,
    new: Version<'a>,
    drafts: Vec<Draft>,
    groups: Vec<(Vec<usize>, Vec<usize>)>,
}

impl Compared<'_> {
    fn page(self, offset: usize, limit: usize) -> Vec<CompareRow> {
        let Compared { old, new, drafts, groups } = self;
        let record = |v: &Version, i: &usize| v.items.get(*i).map(Item::record);
        let standard = |v: &Version, component: u64| ComparedRecord {
            id: component.into(),
            plane: None,
            text: Some(standard_word(v.s.doc.annotations.standard_in_use(component, &v.s.doc.units)).into()),
            references: Vec::new(),
            status: "ok".into(),
        };
        let row = |d: Draft| {
            let candidates = match d.group.and_then(|g| groups.get(g)) {
                Some((_, theirs)) if d.old.is_some() => theirs.iter().take(MAX_CANDIDATES).filter_map(|i| record(&new, i)).collect(),
                Some((ours, _)) => ours.iter().take(MAX_CANDIDATES).filter_map(|i| record(&old, i)).collect(),
                None => Vec::new(),
            };
            let (before, after) = match d.kind {
                ComparedKind::Standard => (Some(standard(&old, d.component)), Some(standard(&new, d.component))),
                _ => (d.old.and_then(|i| record(&old, &i)), d.new.and_then(|i| record(&new, &i))),
            };
            CompareRow {
                kind: d.kind,
                component: d.component,
                change: d.change,
                matched_by: d.matched_by,
                before,
                after,
                causes: d.causes,
                why: d.why,
                candidates,
            }
        };
        drafts.into_iter().skip(offset).take(limit).map(row).collect()
    }
}

/// Whether the two designs have a feature in common, by id, kind and name, or one of them has none.
fn related(old: &Session, new: &Session) -> bool {
    old.doc.features.is_empty()
        || new.doc.features.is_empty()
        || old
            .doc
            .features
            .iter()
            .any(|a| new.doc.feature(a.id).is_some_and(|b| a.name == b.name && std::mem::discriminant(&a.kind) == std::mem::discriminant(&b.kind)))
}

fn compared<'a>(before: &'a Session, after: &'a Session, component: Option<u64>, warnings: &mut Vec<String>) -> Result<Compared<'a>> {
    let scale = solidcraft_doc::display_units::unit_scale(&after.doc.units).0;
    let renamed = Renamed::between(before, after);
    let old = version(before, component, scale, &renamed, "the saved design")?;
    let new = version(after, component, scale, &Renamed::default(), "this design")?;
    if before.doc.units != after.doc.units {
        warnings.push(format!(
            "the saved design shows its lengths in {} and this one in {}: values are compared in mm, so that alone changes no requirement",
            before.doc.units, after.doc.units
        ));
    }
    if !renamed.0.is_empty() {
        let named: Vec<String> = renamed.0.iter().take(MAX_NAMED).map(|(from, to)| format!("`{from}` is `{to}` now")).collect();
        warnings.push(format!("bodies with another name, made by the same feature: {}", named.join(", ")));
    }
    let mut drafts = standards(before, after, component, warnings);
    let related = related(before, after);
    if !related {
        warnings.push("the two designs have no feature in common: this may not be a version of this design, so nothing is matched".into());
        for (version, saved) in [(&old, true), (&new, false)] {
            for (i, item) in version.items.iter().enumerate() {
                let (old, new) = if saved { (Some(i), None) } else { (None, Some(i)) };
                drafts.push(Draft { old, new, ..alone(item, CompareChange::Unresolved, "the two designs have no feature in common") });
            }
        }
    }
    let found = if related { pairs(&old.items, &new.items) } else { Pairs::default() };
    let mut scopes = Scopes::new(before, after);
    for (i, j, by) in found.matched {
        if super::caller_cancelled() {
            return Err(EngineError::Cancelled(COMPARE.into()));
        }
        let (Some(a), Some(b)) = (old.items.get(i), new.items.get(j)) else { continue };
        let causes = causes(&old, a, &new, b, &mut scopes);
        let change = headline(&causes);
        drafts.push(Draft {
            kind: b.kind,
            component: b.component(),
            change,
            matched_by: Some(by),
            old: Some(i),
            new: Some(j),
            causes,
            why: None,
            group: None,
        });
    }
    for (i, j) in found.contradicted {
        if let Some(b) = new.items.get(j) {
            let why = "one id, but another type on other faces: designs edited apart can give one id to two requirements";
            drafts.push(Draft { old: Some(i), new: Some(j), ..alone(b, CompareChange::Unresolved, why) });
        }
    }
    for (g, (a, b)) in found.ambiguous.iter().enumerate() {
        let why = "several of one kind on the same faces could be it";
        let member = |item: &Item| Draft { group: Some(g), ..alone(item, CompareChange::Unresolved, why) };
        drafts.extend(a.iter().filter_map(|i| Some(Draft { old: Some(*i), ..member(old.items.get(*i)?) })));
        drafts.extend(b.iter().filter_map(|j| Some(Draft { new: Some(*j), ..member(new.items.get(*j)?) })));
    }
    for i in found.removed {
        if let Some(a) = old.items.get(i) {
            drafts
                .push(Draft { old: Some(i), ..alone(a, CompareChange::Removed, "nothing in the open design has its id, or its type on its faces") });
        }
    }
    for j in found.added {
        if let Some(b) = new.items.get(j) {
            drafts.push(Draft { new: Some(j), ..alone(b, CompareChange::Added, "nothing in the saved design has its id, or its type on its faces") });
        }
    }
    // The open ones first. Within a change: as the open design lists them, then the saved one's.
    drafts.sort_by_key(|d| (d.change, d.new.is_none(), d.new, d.old));
    Ok(Compared { old, new, drafts, groups: found.ambiguous })
}

/// A row for `item` without a counterpart.
fn alone(item: &Item, change: CompareChange, why: &str) -> Draft {
    Draft {
        kind: item.kind,
        component: item.component(),
        change,
        matched_by: None,
        old: None,
        new: None,
        causes: Vec::new(),
        why: Some(why.into()),
        group: None,
    }
}

/// A row for each component one of the two versions chose a standard for. A standard that only
/// follows the units is a warning: a unit alone changes no requirement.
fn standards(before: &Session, after: &Session, component: Option<u64>, warnings: &mut Vec<String>) -> Vec<Draft> {
    let (a, b) = (&before.doc.annotations, &after.doc.annotations);
    let here = |c: &u64| component.is_none_or(|only| only == *c);
    let chosen: BTreeSet<u64> = a.standards.keys().chain(b.standards.keys()).copied().filter(here).collect();
    let in_use = |c: u64| (a.standard_in_use(c, &before.doc.units), b.standard_in_use(c, &after.doc.units));
    let used: BTreeSet<u64> = b.planes.iter().map(|p| p.component).filter(|c| here(c) && !chosen.contains(c)).collect();
    if used.into_iter().any(|c| {
        let (x, y) = in_use(c);
        x != y
    }) {
        warnings.push("no standard is chosen, so it follows the units: the saved design's frames read in the other one of ISO and ASME".into());
    }
    let row = |c: u64| {
        let (x, y) = in_use(c);
        let mut causes = Vec::new();
        if x != y {
            let why = "its dimensions and frames read by another standard now, which can mean something else with the same values";
            causes.push(cause(ComparedPart::Standard, CompareChange::Changed, why).values(standard_word(x), standard_word(y)));
        }
        Draft {
            kind: ComparedKind::Standard,
            component: c,
            change: headline(&causes),
            matched_by: Some(MatchedBy::Id),
            old: None,
            new: None,
            causes,
            why: None,
            group: None,
        }
    };
    chosen.into_iter().map(row).collect()
}

/// What a requirement with `causes` reads as. Tighter in one way and looser in another isn't either.
fn headline(causes: &[CompareCause]) -> CompareChange {
    let has = |change| causes.iter().any(|c| c.change == change);
    if has(CompareChange::Tighter) && has(CompareChange::Looser) && !has(CompareChange::Unresolved) && !has(CompareChange::MovedToOtherFaces) {
        return CompareChange::Changed;
    }
    causes.iter().map(|c| c.change).min().unwrap_or(CompareChange::Unchanged)
}

fn cause(what: ComparedPart, change: CompareChange, why: impl Into<String>) -> CompareCause {
    CompareCause { what, change, before: None, after: None, delta: None, unit: None, lost_mm2: None, added_mm2: None, why: why.into() }
}

impl CompareCause {
    fn values(self, before: impl Into<Value>, after: impl Into<Value>) -> CompareCause {
        CompareCause { before: Some(before.into()), after: Some(after.into()), ..self }
    }

    fn numbers(self, before: f64, after: f64, unit: &str) -> CompareCause {
        CompareCause { delta: Some(rounded(after - before)), unit: Some(unit.into()), ..self.values(rounded(before), rounded(after)) }
    }
}

/// A number without the last digits a conversion leaves.
fn rounded(v: f64) -> f64 {
    let r = (v * 1e9).round() / 1e9;
    if r == 0.0 { 0.0 } else { r }
}

/// Every reason `b`, of the open design, isn't what `a` was in the saved one.
fn causes(old: &Version, a: &Item, new: &Version, b: &Item, scopes: &mut Scopes) -> Vec<CompareCause> {
    use CompareChange::{Changed, MovedToOtherFaces, PresentationOnly, Unresolved};
    let mut out = Vec::new();
    for (item, whose) in [(a, "in the saved design"), (b, "in the open design")] {
        if item.status.0 != "ok" {
            let why = item.status.1.clone().unwrap_or_default();
            out.push(cause(ComparedPart::Reference, Unresolved, format!("{whose}: {why}")).values(a.status.0, b.status.0));
        }
    }
    let on = |i: &Item| match i.controls() {
        Some(ModelControls::Face { .. }) => "face",
        Some(ModelControls::Edge { .. }) => "edge",
        Some(ModelControls::Dimension { .. }) => "size",
        None => "",
    };
    if on(a) != on(b) || a.size != b.size {
        let value = |i: &Item| i.size.clone().map_or_else(|| on(i).to_owned(), |s| format!("size: {s}"));
        out.push(cause(ComparedPart::Controls, Changed, "it is on another kind of thing now").values(value(a), value(b)));
    }
    out.extend(where_it_is(a, b, scopes));
    // Limits are compared only where both are on one thing that is found.
    let one_thing = out.iter().all(|c| matches!(c.change, Changed) && c.what == ComparedPart::Scope);
    let is_datum = matches!(b.content, Content::Datum(_));
    out.extend(on_plane(old, a, new, b).map(|(turned, why)| {
        let change = if turned && !is_datum { Changed } else { PresentationOnly };
        cause(ComparedPart::Plane, change, why).values(a.plane.name.as_str(), b.plane.name.as_str())
    }));
    match (&a.content, &b.content) {
        (Content::Datum(x), Content::Datum(y)) => {
            if x.letters != y.letters {
                out.push(cause(ComparedPart::Letters, Changed, "the datum has other letters").values(x.letters.as_str(), y.letters.as_str()));
            }
        }
        (Content::Dimension(x, from), Content::Dimension(y, to)) => out.extend(dimension(x, *from, y, *to, one_thing)),
        (Content::Frame(x), Content::Frame(y)) => out.extend(frame((old, a.component(), x), (new, b.component(), y), one_thing)),
        _ => out.push(cause(ComparedPart::Controls, Unresolved, "the two aren't of one kind")),
    }
    let shown = |p: Option<[f64; 2]>| p.map_or(Value::Null, |[x, y]| json!([rounded(x), rounded(y)]));
    let moved = match (a.at(), b.at()) {
        (Some(p), Some(q)) => !near(&p, &q),
        (p, q) => p.is_some() != q.is_some(),
    };
    if moved {
        let places = CompareCause { unit: Some("mm".into()), ..cause(ComparedPart::Place, PresentationOnly, "it is shown at another place") };
        out.push(places.values(shown(a.at()), shown(b.at())));
    }
    if !out.iter().any(|c| c.change == MovedToOtherFaces) {
        out.extend(leader(a, b));
    }
    out
}

/// What changed in the faces and edges the two are on: which they are, then their shape.
fn where_it_is(a: &Item, b: &Item, scopes: &mut Scopes) -> Vec<CompareCause> {
    use CompareChange::{Changed, MovedToOtherFaces, Unresolved};
    let mut out = Vec::new();
    let list = |i: &Item| Value::from(i.refs.iter().map(|r| r.name.clone()).collect::<Vec<_>>());
    let mut pairs = Vec::new();
    let (mut unknown, mut other) = (false, a.refs.len() != b.refs.len());
    for r in &a.refs {
        let answers: Vec<(Option<bool>, &Ref)> = b.refs.iter().map(|o| (r.same(o), o)).collect();
        match answers.iter().find(|(same, _)| *same == Some(true)) {
            Some((_, o)) => pairs.push((r, *o)),
            None if answers.iter().any(|(same, _)| same.is_none()) => unknown = true,
            None => other = true,
        }
    }
    if unknown {
        out.push(cause(ComparedPart::Reference, Unresolved, "what it is on has no persistent name to compare by").values(list(a), list(b)));
    } else if other {
        // A face made another way (its feature deleted and built again) has another name in the same
        // place: that isn't a move, and only a person can say that it is the same one.
        let left = |r: &&Ref| !pairs.iter().any(|(p, _): &(&Ref, &Ref)| std::ptr::eq(*p, *r));
        let mut lies_there =
            |r: &Ref| b.refs.iter().any(|o| r.kind == o.kind && scopes.same_place(r.kind, (r.body_of(), &r.name), (o.body_of(), &o.name)));
        let (change, part, why) = if a.refs.len() == b.refs.len() && a.refs.iter().filter(left).all(&mut lies_there) {
            (Unresolved, ComparedPart::Identity, "what it is on has another name now and lies exactly where the old one was")
        } else {
            (MovedToOtherFaces, ComparedPart::Faces, "it is on other faces or edges now")
        };
        out.push(cause(part, change, why).values(list(a), list(b)));
    }
    for (r, o) in pairs {
        let found = match r.kind {
            "face" => scopes.face(r.body_of(), o.body_of(), &r.name),
            "edge" => scopes.edge(r.body_of(), o.body_of(), &r.name),
            _ => continue,
        };
        match found {
            // A status says that it isn't found; a reference the status didn't look at is said here.
            Scope::Same => {}
            Scope::NotFound if a.status.0 != "ok" || b.status.0 != "ok" => {}
            Scope::NotFound => {
                out.push(cause(ComparedPart::Reference, Unresolved, format!("{} `{}` isn't found as one {} on both models", r.kind, r.name, r.kind)))
            }
            Scope::Open(why) => out.push(cause(ComparedPart::Identity, Unresolved, why)),
            Scope::Changed(c) => {
                let areas = match (c.before, c.after) {
                    (Some(x), Some(y)) => cause(ComparedPart::Scope, Changed, c.why).numbers(x, y, "mm2"),
                    _ => cause(ComparedPart::Scope, Changed, c.why),
                };
                out.push(CompareCause { lost_mm2: c.lost.map(rounded), added_mm2: c.added.map(rounded), ..areas });
            }
        }
    }
    out
}

/// Whether the plane it is read on faces another way now, and what became of it; `None` when it
/// lies as it did, or isn't found (its status says that).
fn on_plane(old: &Version, a: &Item, new: &Version, b: &Item) -> Option<(bool, String)> {
    let at = |v: &Version, i: &Item| v.planes.get(&i.plane.id).copied().flatten();
    let (p, q) = (at(old, a)?, at(new, b)?);
    let parallel = Plane { origin: p.origin, ..q };
    if !solidcraft_kernel::planar::same_plane(&p, &parallel) {
        return Some((true, "the plane it is read on faces another way".into()));
    }
    if a.plane.id != b.plane.id {
        return Some((false, "it is on another annotation plane, facing the same way".into()));
    }
    let lies = p.origin.dist(q.origin) <= SAME_LENGTH && p.x.dist(q.x) <= SAME_LENGTH && p.y.dist(q.y) <= SAME_LENGTH;
    (!lies).then(|| (false, "the plane it is read on was moved or turned in itself".into()))
}

/// Where the leader ends, when that changed.
fn leader(a: &Item, b: &Item) -> Option<CompareCause> {
    let why = "its leader ends at another point of the same face or edge";
    let moved = cause(ComparedPart::Leader, CompareChange::PresentationOnly, why);
    match (a.controls()?, b.controls()?) {
        (ModelControls::Face { at: p, .. }, ModelControls::Face { at: q, .. }) => {
            let point = |v: &solidcraft_kernel::api::record::Vec3| json!(<[f64; 3]>::from(*v).map(rounded));
            (p.dist(*q) > SAME_LENGTH).then(|| CompareCause { unit: Some("mm".into()), ..moved.values(point(p), point(q)) })
        }
        (ModelControls::Edge { along: p, .. }, ModelControls::Edge { along: q, .. }) => {
            // Without a place of its own it ends at the edge's middle.
            let (p, q) = (p.unwrap_or(0.5), q.unwrap_or(0.5));
            ((p - q).abs() > SAME_LENGTH).then(|| moved.values(rounded(p), rounded(q)))
        }
        _ => None,
    }
}

fn near(p: &[f64; 2], q: &[f64; 2]) -> bool {
    p.iter().zip(q).all(|(a, b)| (a - b).abs() <= SAME_LENGTH)
}

/// What changed in a dimension, measured `from` in the saved design and `to` in the open one.
fn dimension(x: &Constraint, from: Option<f64>, y: &Constraint, to: Option<f64>, one_thing: bool) -> Vec<CompareCause> {
    use CompareChange::Changed;
    let mut out = Vec::new();
    let (was, is) = (measures(x), measures(y));
    let one_type = was == is;
    if !one_type {
        out.push(cause(ComparedPart::Measures, Changed, "it measures something else").values(was, is));
    }
    if x.role != y.role {
        out.push(
            cause(ComparedPart::Role, Changed, "it is another kind of dimension: normal, auxiliary or exact").values(word(x.role), word(y.role)),
        );
    }
    if x.count != y.count {
        out.push(
            cause(ComparedPart::Count, Changed, "it counts another number of features")
                .values(json!(x.count.unwrap_or(1)), json!(y.count.unwrap_or(1))),
        );
    }
    let angle = y.kind.is_angle();
    let one_kind = angle == x.kind.is_angle();
    let mut one_size = false;
    if let (Some(from), Some(to), true) = (from, to, one_kind) {
        let (eps, unit) = if angle { (SAME_ANGLE, "deg") } else { (SAME_LENGTH, "mm") };
        one_size = (from - to).abs() <= eps;
        if !one_size {
            out.push(cause(ComparedPart::Nominal, Changed, "the model has another size here").numbers(shown(from, angle), shown(to, angle), unit));
        }
    }
    let why_not = if !one_thing {
        Some("it isn't certain that both are on the same thing, so their limits aren't compared")
    } else if !one_type || x.role != y.role {
        Some("it is another kind of dimension, so its limits aren't compared")
    } else if !one_size {
        Some("the size changed too, so its limits aren't compared")
    } else {
        None
    };
    out.extend(tolerance((x.tolerance.as_ref(), from), (y.tolerance.as_ref(), to), angle, why_not));
    out
}

/// A length in mm as it is, an angle in degrees.
fn shown(v: f64, angle: bool) -> f64 {
    if angle { v.to_degrees() } else { v }
}

/// A dimension's tolerance and what it measures.
type Limited<'t> = (Option<&'t DimensionTolerance>, Option<f64>);

/// What changed in a dimension's tolerance; `why_not` when the two aren't comparable.
fn tolerance(old: Limited, new: Limited, angle: bool, why_not: Option<&str>) -> Option<CompareCause> {
    use CompareChange::{Changed, Looser, PresentationOnly, Tighter};
    use DimensionTolerance::{Fit, Limits, PlusMinus};
    let (Some(x), Some(y)) = (old.0, new.0) else {
        let why = "one of the two has no tolerance of its own: a general tolerance may apply to it";
        return (old.0.is_some() != new.0.is_some()).then(|| with_limits(cause(ComparedPart::Tolerance, Changed, why), old, new, angle));
    };
    let same = |a: f64, b: f64, eps: f64| (a - b).abs() <= eps;
    let as_typed = match (x, y) {
        (PlusMinus { plus: a, minus: b }, PlusMinus { plus: c, minus: d }) => same(*a, *c, SAME_TYPED) && same(*b, *d, SAME_TYPED),
        (Limits { upper: a, lower: b }, Limits { upper: c, lower: d }) => same(*a, *c, SAME_TYPED) && same(*b, *d, SAME_TYPED),
        (Fit { fit: a }, Fit { fit: b }) => a == b,
        _ => false,
    };
    if as_typed {
        return None;
    }
    let changed = |change, why: &str| Some(with_limits(cause(ComparedPart::Tolerance, change, why), old, new, angle));
    if let Some(why) = why_not {
        return changed(Changed, why);
    }
    let (Some((low, high)), Some((low_now, high_now))) = (deviations(x, old.1), deviations(y, new.1)) else {
        return changed(Changed, "the limits of a fit code aren't known here, so it can't be said which is tighter");
    };
    // Typed deviations are exact; limits are read off a measured size.
    let eps = match (x, y) {
        (PlusMinus { .. }, PlusMinus { .. }) => SAME_TYPED,
        _ if angle => 2.0 * SAME_ANGLE,
        _ => 2.0 * SAME_LENGTH,
    };
    if same(low, low_now, eps) && same(high, high_now, eps) {
        return Some(with_limits(cause(ComparedPart::ToleranceForm, PresentationOnly, "the same limits, written another way"), old, new, angle));
    }
    if low_now >= low - eps && high_now <= high + eps {
        return changed(Tighter, "the new limits lie inside the old ones");
    }
    if low >= low_now - eps && high <= high_now + eps {
        return changed(Looser, "the old limits lie inside the new ones");
    }
    changed(Changed, "each of the two allows sizes the other doesn't")
}

/// How far below and above the size a tolerance's limits are, in mm or radians.
fn deviations(t: &DimensionTolerance, size: Option<f64>) -> Option<(f64, f64)> {
    match t {
        DimensionTolerance::PlusMinus { plus, minus } => Some((-minus, *plus)),
        DimensionTolerance::Limits { upper, lower } => size.map(|s| (lower - s, upper - s)),
        DimensionTolerance::Fit { .. } => None,
    }
}

/// `c` with both tolerances and the difference of their widths.
fn with_limits(c: CompareCause, old: Limited, new: Limited, angle: bool) -> CompareCause {
    let band = |(t, size): Limited| t.and_then(|t| deviations(t, size));
    let value = |l: Limited| {
        let Some(t) = l.0 else { return Value::from("none") };
        let mut out = serde_json::Map::new();
        out.insert("text".into(), t.suffix(|v| shown(v, angle)).trim().into());
        if let Some((low, high)) = band(l) {
            out.insert("upper".into(), rounded(shown(high, angle)).into());
            out.insert("lower".into(), rounded(shown(low, angle)).into());
            if let Some(size) = l.1 {
                out.insert("max".into(), rounded(shown(size + high, angle)).into());
                out.insert("min".into(), rounded(shown(size + low, angle)).into());
            }
        }
        Value::Object(out)
    };
    let width = |l: Limited| band(l).map(|(low, high)| shown(high - low, angle));
    let delta = width(old).zip(width(new)).map(|(x, y)| rounded(y - x));
    let unit = if angle { "deg" } else { "mm" };
    CompareCause { delta, unit: Some(unit.into()), ..c.values(value(old), value(new)) }
}

/// What changed in a frame, each with its version and component.
fn frame(old: (&Version, u64, &ModelFrame), new: (&Version, u64, &ModelFrame), one_thing: bool) -> Vec<CompareCause> {
    use CompareChange::{Changed, Looser, Tighter};
    let mut out = Vec::new();
    let ((_, _, x), (_, _, y)) = (old, new);
    if x.characteristic != y.characteristic {
        out.push(
            cause(ComparedPart::Characteristic, Changed, "it asks for another characteristic").values(word(x.characteristic), word(y.characteristic)),
        );
    }
    if x.zone.shape != y.zone.shape {
        out.push(cause(ComparedPart::ZoneShape, Changed, "its tolerance zone has another shape").values(word(x.zone.shape), word(y.zone.shape)));
    }
    if x.zone.material != y.zone.material {
        let value = |m: Option<MaterialModifier>| m.map_or_else(|| "none".to_owned(), word);
        out.push(
            cause(ComparedPart::Material, Changed, "its tolerance has another material condition")
                .values(value(x.zone.material), value(y.zone.material)),
        );
    }
    let height = |f: &ModelFrame| f.zone.projected_height_mm;
    if height(x).is_some() != height(y).is_some() || height(x).zip(height(y)).is_some_and(|(p, q)| (p - q).abs() > SAME_TYPED) {
        let value = |h: Option<f64>| h.map_or_else(|| Value::from("none"), |h| rounded(h).into());
        let c = cause(ComparedPart::ProjectedHeight, Changed, "its tolerance zone is projected another way");
        out.push(CompareCause { unit: Some("mm".into()), ..c.values(value(height(x)), value(height(y))) });
    }
    if x.datums != y.datums {
        let letters = |f: &ModelFrame| f.datums.iter().map(|d| d.identifier.clone()).collect::<Vec<_>>();
        let sorted = |f: &ModelFrame| letters(f).into_iter().collect::<BTreeSet<_>>();
        let why = if letters(x) == letters(y) {
            "a datum has another material modifier"
        } else if sorted(x) == sorted(y) {
            "the same datums in another order"
        } else {
            "it names other datums"
        };
        let list = |f: &ModelFrame| Value::from(f.datums.iter().map(datum_text).collect::<Vec<_>>());
        out.push(cause(ComparedPart::Datums, Changed, why).values(list(x), list(y)));
    }
    out.extend(datum_features(old, new));
    let (was, is) = (x.zone.value_mm, y.zone.value_mm);
    if (was - is).abs() > SAME_TYPED {
        let standard = |(v, component, _): (&Version, u64, &ModelFrame)| v.s.doc.annotations.standard_in_use(component, &v.s.doc.units);
        let (change, why) = if !one_thing {
            (Changed, "it isn't certain that both are on the same thing, so it can't be said which is tighter")
        } else if !out.is_empty() {
            (Changed, "more than its value changed, so it can't be said which is tighter")
        } else if standard(old) != standard(new) {
            (Changed, "the two read by different standards, so it can't be said which is tighter")
        } else if is < was {
            (Tighter, "the same zone, smaller")
        } else {
            (Looser, "the same zone, larger")
        };
        out.push(cause(ComparedPart::Tolerance, change, why).numbers(was, is, "mm"));
    }
    out
}

/// A datum reference in words: `A`, or `B maximum` with its material modifier.
fn datum_text(d: &DatumReference) -> String {
    d.material.map_or_else(|| d.identifier.clone(), |m| format!("{} {}", d.identifier, word(m)))
}

/// The datum features behind the letters both frames name: whether they are the same ones.
fn datum_features(old: (&Version, u64, &ModelFrame), new: (&Version, u64, &ModelFrame)) -> Vec<CompareCause> {
    use CompareChange::{Changed, Unresolved};
    let mut out = Vec::new();
    let one = |v: &Version, component: u64, letters: &str| -> std::result::Result<Vec<Ref>, String> {
        let found = v.datums.get(&(component, letters)).map(Vec::as_slice).unwrap_or_default();
        match found {
            [i] => match v.items.get(*i) {
                Some(d) if d.status.0 == "ok" => Ok(d.refs.clone()),
                _ => Err(format!("datum {letters} isn't found on its model")),
            },
            [] => Err(format!("no datum feature {letters}")),
            many => Err(format!("{} datum features {letters}", many.len())),
        }
    };
    let ((v, c, x), (w, e, y)) = (old, new);
    let both: BTreeSet<&str> = y.datums.iter().map(|d| d.identifier.as_str()).filter(|l| x.datums.iter().any(|d| d.identifier == *l)).collect();
    for letters in both {
        let (was, is) = (one(v, c, letters), one(w, e, letters));
        let names = |refs: &[Ref]| Value::from(refs.iter().map(|r| r.name.clone()).collect::<Vec<_>>());
        match (was, is) {
            (Ok(p), Ok(q)) => {
                let same = |r: &Ref| q.iter().map(|o| r.same(o)).max_by_key(|s| *s == Some(true)).flatten();
                if p.len() != q.len() || p.iter().any(|r| same(r) == Some(false)) {
                    out.push(
                        cause(ComparedPart::DatumFeature, Changed, format!("datum {letters} is on other faces now")).values(names(&p), names(&q)),
                    );
                } else if p.iter().any(|r| same(r).is_none()) {
                    out.push(cause(
                        ComparedPart::DatumFeature,
                        Unresolved,
                        format!("what datum {letters} is on has no persistent name to compare by"),
                    ));
                }
            }
            (Err(why), _) => out.push(cause(ComparedPart::DatumFeature, Unresolved, format!("in the saved design: {why}"))),
            (_, Err(why)) => out.push(cause(ComparedPart::DatumFeature, Unresolved, format!("in the open design: {why}"))),
        }
    }
    out
}
