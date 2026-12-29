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

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::time::Duration;

use cad_geom::loop_flatten::within;
use serde_json::{Value, json};
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls, ModelDatum, ModelFrame};
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_doc::persistent_name::{self, EdgeName};
use solidcraft_geom::gdt::{DatumReference, MaterialModifier};
use solidcraft_kernel::api::record::{Plane, Vec3};
use solidcraft_sketch::{Constraint, ConstraintKind, DimensionTolerance, LinearAxis, Link, LinkGeom, LinkPlacement, LinkSource, Sketch, TwoCircles};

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
use scope::{Place, Scope, Scopes};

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
        "path?: a saved design (default: this design's own file, so what changed since the last save); component?: id (default: every component); limit?: 1 to 1000 (default 200); offset? → {path, warnings?, counts: [{change, count}], total, offset, next_offset, rows: [{kind: standard|datum|dimension|frame, component, change, matched_by?, before?, after?, causes?, why?, candidates?}]}: every datum feature, dimension and feature control frame of the saved design (before) and the open one (after). change is unresolved (not known: no certain counterpart, or what it is on isn't found; never read as equal), moved_to_other_faces, changed (not comparable, such as another datum order, modifier, size or area), tighter, looser, added, removed, presentation_only (its place, its leader, how its limits are written) or unchanged; rows come in that order. causes lists every reason on its own, [{what, change, before?, after?, delta?, unit?, lost_mm2?, added_mm2?, why}], so a tighter tolerance and a moved leader are two. matched_by says how the two versions were paired: id is certain; letters_and_faces, letters, faces and type_and_faces are proposals to confirm. Values are in mm and degrees whatever units the designs use; tighter and looser compare the limits of the same size on the same faces: a frame on a size or face that changed, or that names a datum that moved, reads changed. A flat face says which area it lost and gained; a curved one its areas. Fit codes such as H7 are compared as text, their limits aren't known here. Where a component is placed isn't compared, but another placement of the same part is another face. The saved design is opened on its own and rebuilt if needed, never changed; a design keeps no older versions inside, so give the file of one. Read-only.",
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

/// The bodies the planes' links read: each one's component and the first placement of that.
type PlacedFirst<'a> = HashMap<&'a str, (u64, Vec<u64>)>;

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
    /// The placement of its part it is on, from the root.
    path: Vec<u64>,
    /// For what a plane's link projects: the placement of the plane's own part it was read from.
    from: Vec<u64>,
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
        Some(Ref { kind, body: body.clone(), now: renamed.now(body), origin: Some(origin), name, path: path.clone(), from: Vec::new(), source: None })
    }

    /// What a link of a plane of component `reader` projects. One that records no placement reads the
    /// plane's own part, or another part where it is placed first.
    fn of_link(link: &Link, renamed: &Renamed, reader: u64, placed_first: &PlacedFirst) -> Ref {
        let text = |n: &Option<String>| n.clone().unwrap_or_default();
        let (kind, body, name) = match &link.source {
            LinkSource::Face { body, .. } => ("face", body.clone(), persistent_name::written_now(&text(&link.face_name)).into_owned()),
            LinkSource::Edge { body, .. } => {
                let name = link.edge_name.as_ref().or_else(|| link.curve_edges.first());
                ("edge", body.clone(), name.map(|n| edge_name(n)).unwrap_or_default())
            }
            LinkSource::Vertex { body, .. } => ("vertex", body.clone(), edge_name(&text(&link.vertex_name))),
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
        let first = || placed_first.get(body.as_str()).filter(|(part, _)| *part != reader).map(|(_, path)| path.clone());
        let placed = link.placement.clone().unwrap_or_else(|| LinkPlacement { source: first().unwrap_or_default(), ..Default::default() });
        Ref { kind, now: renamed.now(&body), body, origin: None, name, path: placed.source, from: placed.author, source: Some(link.source.clone()) }
    }

    /// Whether the kind is one whose shape and place are compared on the model, or one that is
    /// always the same: an origin and its axes and planes.
    fn is_followed(&self) -> bool {
        matches!(self.kind, "face" | "edge" | "vertex")
            || matches!(self.source, Some(LinkSource::Origin | LinkSource::Axis { .. } | LinkSource::SketchAxis { .. } | LinkSource::Plane { .. }))
    }

    fn body_of(&self) -> scope::BodyOf<'_> {
        (&self.body, self.origin)
    }

    /// Whether the two are one thing; `None` when a name is missing and it can't be told.
    fn same(&self, other: &Ref) -> Option<bool> {
        if self.kind != other.kind {
            return Some(false);
        }
        let one_placement = self.path == other.path && self.from == other.from;
        if self.name.is_empty() || other.name.is_empty() {
            return (self.source.is_some() && self.source == other.source && one_placement).then_some(true);
        }
        let one_origin = self.origin.zip(other.origin).is_none_or(|(a, b)| a == b);
        Some(self.name == other.name && self.now == other.now && one_placement && one_origin)
    }

    /// Whether `other`, of the open design, lies exactly where this one, of the saved design, lay.
    fn place(&self, other: &Ref, scopes: &mut Scopes) -> Place {
        let unknown = |why: &str| Place::Unknown(why.to_owned());
        if self.kind != other.kind {
            return Place::Other;
        }
        if self.path != other.path {
            return if self.path.is_empty() || other.path.is_empty() {
                unknown("one of the two doesn't say which placement of its part it is on")
            } else if scopes.is_placed(&self.path) {
                Place::Other
            } else {
                unknown("the placement of its part it was on isn't in the open design any more")
            };
        }
        if self.from != other.from {
            return unknown("it was read from another placement of its plane's own part");
        }
        scopes.same_place(self.kind, (self.body_of(), &self.name), (other.body_of(), &other.name))
    }

    fn result(&self) -> ReferenceResult {
        ReferenceResult { kind: self.kind.into(), body: self.body.clone(), name: self.name.clone(), path: self.path.clone() }
    }
}

/// An edge's or corner's name as it is written now.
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

/// The size dimension a frame or a datum is on.
struct Size {
    /// What it measures ([`measures`]).
    measures: String,
    /// What it measures now, in mm or radians.
    value: Option<f64>,
    angle: bool,
    tolerance: Option<DimensionTolerance>,
}

/// A curve or point of its plane's sketch that a dimension measures.
struct Part {
    id: String,
    /// How it lies on the plane.
    reads: LinkGeom,
    /// It is all that its link projects. Else the dimension measures one side of a face, or one
    /// end of an edge, and what the link projects doesn't say which.
    whole: bool,
    /// Of two circles the one it measures to the far edge of, and to the near edge of the other.
    far: bool,
    /// What the link of that one projects.
    on: Option<Ref>,
}

/// The circle that a dimension between two measures to the far edge of, and to the near edge of the
/// other. They are saved in the order they were picked, which changes nothing: this does.
fn far_circle(kind: &ConstraintKind) -> Option<usize> {
    match kind {
        ConstraintKind::CircleCircleDistance { a, circles: TwoCircles::FarA, .. } => Some(*a),
        ConstraintKind::CircleCircleDistance { b, circles: TwoCircles::FarB, .. } => Some(*b),
        _ => None,
    }
}

/// What dimension `c` of `sketch` measures, `curves` being how many each link projects and `on` what
/// a link projects.
fn parts(sketch: &Sketch, c: &Constraint, curves: &HashMap<&str, usize>, on: impl Fn(&Link) -> Ref) -> Vec<Part> {
    let projected = |link: &Option<String>| link.as_deref().map(|l| curves.get(l).copied().unwrap_or_default());
    let far = far_circle(&c.kind);
    let (points, lines) = c.kind.indices();
    let lines = lines.into_iter().filter_map(|i| {
        let curve = sketch.curves.get(i)?;
        let (whole, far) = (projected(&curve.link) == Some(1), far == Some(i));
        let link = sketch.links.iter().find(|l| far && Some(&l.id) == curve.link.as_ref());
        Some(Part { id: curve.id.clone(), reads: sketch.curve_link_geom(i)?, whole, far, on: link.map(&on) })
    });
    let points = points.into_iter().filter_map(|i| {
        let point = sketch.points.get(i)?;
        let whole = projected(&point.link) == Some(0);
        Some(Part { id: point.id.clone(), reads: LinkGeom::Point(point.pos), whole, far: false, on: None })
    });
    lines.chain(points).collect()
}

/// How many curves of `sketch` each link projects.
fn projected_curves(sketch: &Sketch) -> HashMap<&str, usize> {
    let mut out = HashMap::new();
    for link in sketch.curves.iter().filter_map(|c| c.link.as_deref()) {
        *out.entry(link).or_default() += 1;
    }
    out
}

/// Two lists held against each other ([`paired`]).
struct Paired<'r, T> {
    pairs: Vec<(&'r T, &'r T)>,
    /// What only the saved design has.
    gone: Vec<&'r T>,
    /// What only the open design has.
    come: Vec<&'r T>,
}

/// Each of `a` with one of `b` that is the `same`, none of them twice, and what is left of both.
fn paired<'r, T>(a: &'r [T], b: &'r [T], same: impl Fn(&T, &T) -> bool) -> Paired<'r, T> {
    let mut out = Paired { pairs: Vec::new(), gone: Vec::new(), come: b.iter().collect() };
    for x in a {
        match out.come.iter().position(|y| same(x, y)) {
            Some(i) => out.pairs.push((x, out.come.remove(i))),
            None => out.gone.push(x),
        }
    }
    out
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
    /// What it, or the size it is on, measures of them.
    parts: Vec<Part>,
    /// The direction in the model it measures them along, when that is its plane's x or y ([`along`]).
    along: Option<Vec3>,
    /// For a frame or datum on a size.
    size: Option<Size>,
    /// For a dimension: where its text is on its plane. It is saved from the first thing that was
    /// picked towards the second ([`Item::at`]).
    text_at: Option<[f64; 2]>,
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

    /// The circle it measures to the far edge of, and to the near edge of another one.
    fn far_circle(&self) -> Option<&Part> {
        self.parts.iter().find(|p| p.far)
    }

    /// The face or edge that circle is on, in words; none without one.
    fn far_face(&self) -> String {
        self.far_circle().and_then(|p| p.on.as_ref()).map(|r| format!("{} {} {:?}", r.now, r.name, r.path)).unwrap_or_default()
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
                // Which of the two it is, [`Part::far`] says.
                Some(Value::String(_)) if field == "circles" && far_circle(&c.kind).is_some() => out.push_str(" far"),
                Some(Value::String(v)) => out.push_str(&format!(" {v}")),
                Some(_) => out.push_str(&format!(" {field}")),
            }
        }
    }
    out
}

/// Where the text of dimension `c` is on the plane of `sketch`.
fn text_at(sketch: &Sketch, c: &Constraint) -> Option<[f64; 2]> {
    let stored = c.text?;
    let frame = solidcraft_sketch::dim_frame_at(sketch, &c.kind, Some(stored))?;
    Some(solidcraft_sketch::decode_text(&frame, stored).into())
}

/// The direction in the model that a dimension on `plane` measures along, when it is the plane's x or y
/// and not what the geometry it is on gives: the plane turned in itself, it measures something else.
fn along(kind: &ConstraintKind, plane: &Plane) -> Option<Vec3> {
    let axis = match kind {
        ConstraintKind::DistanceX { .. } => LinearAxis::Horizontal,
        ConstraintKind::DistanceY { .. } => LinearAxis::Vertical,
        ConstraintKind::PointCircleDistance { axis, .. } | ConstraintKind::CircleCircleDistance { axis, .. } => *axis,
        _ => LinearAxis::Aligned,
    };
    match axis {
        LinearAxis::Aligned => None,
        LinearAxis::Horizontal => Some(plane.x),
        LinearAxis::Vertical => Some(plane.y),
    }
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

impl<'a> Version<'a> {
    /// The one datum feature `letters` of `component`, when it is found on the model, else why not.
    fn datum(&self, component: u64, letters: &str) -> std::result::Result<&Item<'a>, String> {
        let found = self.datums.get(&(component, letters)).map(Vec::as_slice).unwrap_or_default();
        match found {
            [i] => self.items.get(*i).filter(|d| d.status.0 == "ok").ok_or_else(|| format!("datum {letters} isn't found on its model")),
            [] => Err(format!("no datum feature {letters}")),
            many => Err(format!("{} datum features {letters}", many.len())),
        }
    }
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
    let read: HashSet<&str> = planes.iter().flat_map(|p| &p.sketch.links).flat_map(|l| l.source.bodies()).collect();
    let part = |body: &str| state.body(body).map(|b| s.doc.model_body_component(b));
    let placed_first: PlacedFirst = read.into_iter().filter_map(|b| part(b).map(|c| (b, (c, s.doc.first_placed_path(c))))).collect();
    let mut found = Version { s, items: Vec::with_capacity(count), planes: HashMap::new(), datums: HashMap::new() };
    for plane in planes {
        if super::caller_cancelled() {
            return Err(EngineError::Cancelled(COMPARE.into()));
        }
        let frame = s.doc.annotation_plane_frame(&values, &state, plane).ok();
        found.planes.insert(plane.id, frame);
        let standard = annotations.standard_in_use(plane.component, &s.doc.units);
        let now = (dimensions(plane) > 0).then(|| plane_now(s, plane));
        let by_id: HashMap<&str, &Constraint> =
            now.iter().flat_map(|n| &n.sketch.constraints).filter(|c| c.kind.is_dimension()).map(|c| (c.id.as_str(), c)).collect();
        // A dimension on what the model no longer has may be gone from the plane as it is now, whose
        // points and curves are others then: it is read as it was saved, and is lost.
        let read = |id: &str| -> Option<(&Sketch, &Constraint)> {
            let now = now.as_ref()?;
            by_id.get(id).map(|c| (&now.sketch, *c)).or_else(|| now.dimension(plane, id))
        };
        let curves = now.as_ref().map(|n| projected_curves(&n.sketch)).unwrap_or_default();
        let saved_curves = LazyCell::new(|| projected_curves(&plane.sketch));
        let measured = |id: &str| -> (Vec<Ref>, Vec<Part>, Option<Vec3>) {
            let Some((sketch, c)) = read(id) else { return Default::default() };
            let on = |l: &Link| Ref::of_link(l, renamed, plane.component, &placed_first);
            let refs = dimension_links(sketch, c).into_iter().map(on).collect();
            let as_saved = std::ptr::eq(sketch, &plane.sketch);
            (refs, parts(sketch, c, if as_saved { &saved_curves } else { &curves }, on), frame.and_then(|f| along(&c.kind, &f)))
        };
        let value = |sketch: &Sketch, c: &Constraint| solidcraft_sketch::measure_dimension(sketch, &c.kind);
        let is_lost = |id: &str| now.as_ref().is_some_and(|n| n.is_lost(id));
        // What is on a plane that isn't found reads as its plane does.
        let on_plane = words(s.doc.annotation_plane_status(&s.model, plane), "the plane it is on");
        let on = |controls: &ModelControls| match controls {
            ModelControls::Dimension { constraint } => {
                let size = read(constraint).map(|(sketch, c)| Size {
                    measures: measures(c),
                    value: value(sketch, c),
                    angle: c.kind.is_angle(),
                    tolerance: c.tolerance.clone(),
                });
                (measured(constraint), size)
            }
            _ => ((Ref::of(controls, renamed).into_iter().collect(), Vec::new(), None), None),
        };
        let status = |controls: &ModelControls| match controls {
            _ if on_plane.0 != "ok" => on_plane.clone(),
            ModelControls::Dimension { constraint } if is_lost(constraint) => {
                ("lost", Some("what its dimension measures is gone from the model".to_owned()))
            }
            _ => words(s.doc.resolve_model_controls(&s.model, plane, controls).0, "what it is on"),
        };
        for d in &plane.datums {
            let ((refs, parts, along), size) = on(&d.controls);
            found.datums.entry((plane.component, d.letters.as_str())).or_default().push(found.items.len());
            found.items.push(Item {
                kind: ComparedKind::Datum,
                plane,
                key: Key::Record(d.id),
                refs,
                parts,
                along,
                size,
                text_at: None,
                status: status(&d.controls),
                content: Content::Datum(d),
                text: Some(d.letters.clone()),
            });
        }
        for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
            let (sketch, current) = read(&c.id).unwrap_or((&plane.sketch, c));
            let value = value(sketch, current);
            let status = if on_plane.0 != "ok" {
                on_plane.clone()
            } else if is_lost(&c.id) {
                ("lost", Some("what it measures is gone from the model".to_owned()))
            } else if value.is_none() {
                ("unmeasurable", Some("it can't be measured on the model".to_owned()))
            } else {
                ("ok", None)
            };
            let (refs, parts, along) = measured(&c.id);
            found.items.push(Item {
                kind: ComparedKind::Dimension,
                plane,
                key: Key::Dimension(plane.id, &c.id),
                refs,
                parts,
                along,
                size: None,
                text_at: text_at(sketch, current),
                status,
                text: value.map(|v| dimension_text(current, v, scale)),
                content: Content::Dimension(Box::new(current.clone()), value),
            });
        }
        for f in &plane.frames {
            let ((refs, parts, along), size) = on(&f.controls);
            found.items.push(Item {
                kind: ComparedKind::Frame,
                plane,
                key: Key::Record(f.id),
                refs,
                parts,
                along,
                size,
                text_at: None,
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
    let traits = |items: &[Item], among: &BTreeSet<usize>| -> HashSet<Trait> {
        among.iter().filter_map(|i| items.get(*i)?.trait_at(MatchedBy::TypeAndFaces)).collect()
    };
    let (olds, news) = (traits(old, &left), traits(new, &free));
    for (i, j) in doubted {
        let (Some(a), Some(b)) = (old.get(i), new.get(j)) else { continue };
        let known = |item: &Item, others: &HashSet<Trait>| item.trait_at(MatchedBy::TypeAndFaces).is_some_and(|t| others.contains(&t));
        if a.type_name().is_some() && a.type_name() == b.type_name() && !known(a, &news) && !known(b, &olds) {
            out.matched.push((i, j, MatchedBy::Id));
            left.remove(&i);
            free.remove(&j);
        } else {
            out.contradicted.push((i, j));
        }
    }
    // Two circles have two dimensions to the far edge of one of them: of one type, on the same faces.
    // Each goes with its own first.
    let levels = [
        (MatchedBy::LettersAndFaces, false),
        (MatchedBy::Letters, false),
        (MatchedBy::Faces, false),
        (MatchedBy::TypeAndFaces, true),
        (MatchedBy::TypeAndFaces, false),
    ];
    for (level, with_far) in levels {
        let of = |item: &Item| Some((item.trait_at(level)?, if with_far { item.far_face() } else { String::new() }));
        let mut groups: BTreeMap<(Trait, String), (Vec<usize>, Vec<usize>)> = BTreeMap::new();
        for i in &left {
            if let Some(t) = old.get(*i).and_then(of) {
                groups.entry(t).or_default().0.push(*i);
            }
        }
        for j in &free {
            if let Some(group) = new.get(*j).and_then(of).and_then(|t| groups.get_mut(&t)) {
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
    let plane = on_plane(old, a, new, b);
    out.extend(what_it_is_on(a, b, plane.is_none(), scopes));
    let is_datum = matches!(b.content, Content::Datum(_));
    let turned = plane.as_ref().is_some_and(|(turned, _)| *turned) && !is_datum;
    // Limits are compared only where both are on one thing that is found, read the same way.
    let one_thing = !turned && out.iter().all(|c| matches!(c.change, Changed) && c.what == ComparedPart::Scope);
    let as_it_was = !turned && out.is_empty();
    out.extend(plane.map(|(_, why)| {
        let change = if turned { Changed } else { PresentationOnly };
        cause(ComparedPart::Plane, change, why).values(a.plane.name.as_str(), b.plane.name.as_str())
    }));
    match (&a.content, &b.content) {
        (Content::Datum(x), Content::Datum(y)) => {
            if x.letters != y.letters {
                out.push(cause(ComparedPart::Letters, Changed, "the datum has other letters").values(x.letters.as_str(), y.letters.as_str()));
            }
        }
        (Content::Dimension(x, from), Content::Dimension(y, to)) => out.extend(dimension(x, *from, y, *to, one_thing)),
        (Content::Frame(x), Content::Frame(y)) => out.extend(frame((old, a, x), (new, b, y), as_it_was, scopes)),
        _ => out.push(cause(ComparedPart::Controls, Unresolved, "the two aren't of one kind")),
    }
    let shown = |p: Option<[f64; 2]>| p.map_or(Value::Null, |[x, y]| json!([rounded(x), rounded(y)]));
    let one_place = |p: Option<[f64; 2]>, q: Option<[f64; 2]>| match (p, q) {
        (Some([x, y]), Some([u, v])) => within(Vec3::new(x, y, 0.0), Vec3::new(u, v, 0.0), SAME_LENGTH),
        (p, q) => p.is_none() && q.is_none(),
    };
    // On two things picked in another order a dimension's text is saved another way, and shown where it was.
    let moved = !one_place(a.at(), b.at()) && (a.text_at.is_none() || !one_place(a.text_at, b.text_at));
    if moved {
        let places = CompareCause { unit: Some("mm".into()), ..cause(ComparedPart::Place, PresentationOnly, "it is shown at another place") };
        out.push(places.values(shown(a.at()), shown(b.at())));
    }
    if !out.iter().any(|c| c.change == MovedToOtherFaces) {
        out.extend(leader(a, b));
    }
    out
}

/// Every reason what `b` is on, in the open design, isn't what `a` was on in the saved one: the kind
/// of thing, the faces and edges, and the size. `still`: the plane they are read on lies as it did.
fn what_it_is_on(a: &Item, b: &Item, still: bool, scopes: &mut Scopes) -> Vec<CompareCause> {
    use CompareChange::{Changed, MovedToOtherFaces, Unresolved};
    let mut out = Vec::new();
    let kind = |i: &Item| match i.controls() {
        Some(ModelControls::Face { .. }) => "face".to_owned(),
        Some(ModelControls::Edge { .. }) => "edge".to_owned(),
        Some(ModelControls::Dimension { .. }) => format!("size: {}", i.size.as_ref().map_or("not found", |s| s.measures.as_str())),
        None => String::new(),
    };
    let one_kind = kind(a) == kind(b);
    if !one_kind {
        out.push(cause(ComparedPart::Controls, Changed, "it is on another kind of thing now").values(kind(a), kind(b)));
    }
    out.extend(where_it_is(a, b, scopes));
    // Which side or end is asked only of two of one type on the same faces and edges.
    let one_type = a.kind != ComparedKind::Dimension || a.type_name() == b.type_name();
    if one_kind && one_type && !out.iter().any(|c| matches!(c.change, Unresolved | MovedToOtherFaces)) {
        out.extend(which_part(a, b, still && out.is_empty()));
    }
    if let (Some(v), Some(w), true) = (a.along, b.along, one_kind && one_type) {
        // Either way along one line is one direction: the distance between two points has no sign.
        if !within(v, w, SAME_LENGTH) && !within(v, -w, SAME_LENGTH) {
            let shown = |v: Vec3| json!(<[f64; 3]>::from(v).map(rounded));
            let why = "it measures along another direction of the model, as the plane it is read on lies another way";
            out.push(cause(ComparedPart::Measures, Changed, why).values(shown(v), shown(w)));
        }
    }
    if let (Some(x), Some(y), true) = (&a.size, &b.size, one_kind) {
        match (x.value, y.value) {
            (Some(from), Some(to)) => out.extend(nominal(from, to, y.angle)),
            _ if a.status.0 != "ok" || b.status.0 != "ok" => {}
            _ => out.push(cause(ComparedPart::Nominal, Unresolved, "the size it is on can't be measured on both models")),
        }
    }
    out
}

/// What changed in the faces and edges the two are on: which they are, then their shape.
fn where_it_is(a: &Item, b: &Item, scopes: &mut Scopes) -> Vec<CompareCause> {
    use CompareChange::{Changed, MovedToOtherFaces, Unresolved};
    let mut out = Vec::new();
    let list = |i: &Item| Value::from(i.refs.iter().map(|r| r.name.clone()).collect::<Vec<_>>());
    let Paired { pairs, mut gone, mut come } = paired(&a.refs, &b.refs, |r, o| r.same(o) == Some(true));
    if gone.iter().any(|r| come.iter().any(|o| r.same(o).is_none())) {
        out.push(cause(ComparedPart::Reference, Unresolved, "what it is on has no persistent name to compare by").values(list(a), list(b)));
    } else if !gone.is_empty() || !come.is_empty() {
        // A face made another way (its feature deleted and built again) has another name in the same
        // place: that isn't a move, and only a person can say that it is the same one. Nor is it a
        // move where the place can't be told.
        let (mut elsewhere, mut doubt) = (gone.len() != come.len(), None);
        if elsewhere {
            gone.clear();
        }
        for r in gone {
            let mut unknown = None;
            let there = come.iter().position(|o| match r.place(o, scopes) {
                Place::Same => true,
                Place::Other => false,
                Place::Unknown(why) => {
                    unknown.get_or_insert(why);
                    false
                }
            });
            if let Some(i) = there {
                come.remove(i);
            } else if unknown.is_some() {
                doubt = doubt.or(unknown);
            } else {
                elsewhere = true;
            }
        }
        let (change, part, why) = match doubt {
            _ if elsewhere => (MovedToOtherFaces, ComparedPart::Faces, "it is on other faces or edges now".to_owned()),
            Some(why) => (Unresolved, ComparedPart::Identity, format!("it isn't known whether this is what it was on: {why}")),
            None => (Unresolved, ComparedPart::Identity, "what it is on has another name now and lies exactly where the old one was".to_owned()),
        };
        out.push(cause(part, change, why).values(list(a), list(b)));
    }
    for (r, o) in pairs {
        let found = match r.kind {
            "face" => scopes.face(r.body_of(), o.body_of(), &r.name),
            "edge" => scopes.edge(r.body_of(), o.body_of(), &r.name),
            "vertex" => scopes.corner(r.body_of(), o.body_of(), &r.name),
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

/// Whether the two measure to the far edge of another one of the same two circles, wherever those are
/// now: on another edge, or another curve that the plane keeps of one face.
fn other_far_circle(a: &Item, b: &Item) -> bool {
    let Some((p, q)) = a.far_circle().zip(b.far_circle()) else { return false };
    let another = p.on.as_ref().zip(q.on.as_ref()).is_some_and(|(r, o)| r.same(o) != Some(true));
    another || (!(p.whole && q.whole) && one_set_of_curves(a, b) && p.id != q.id)
}

/// Whether the two are on the same curves and points of one plane.
fn one_set_of_curves(a: &Item, b: &Item) -> bool {
    let ids = |i: &Item| i.parts.iter().map(|p| p.id.clone()).collect::<BTreeSet<_>>();
    a.plane.id == b.plane.id && ids(a) == ids(b)
}

/// Whether the two measure the same part of what they are on: a face has several sides, an edge two
/// ends and a circle two edges. `one_place`: all of it, and the plane it is read on, is where it was.
fn which_part(a: &Item, b: &Item, one_place: bool) -> Option<CompareCause> {
    if other_far_circle(a, b) {
        return Some(cause(ComparedPart::Measures, CompareChange::Changed, "it measures to the far edge of the other circle now"));
    }
    let read = paired(&a.parts, &b.parts, |p, q| p.reads == q.reads && p.far == q.far);
    if read.gone.is_empty() && read.come.is_empty() {
        return None;
    }
    if a.refs.iter().any(|r| !r.is_followed()) {
        let why = "what it is on isn't a face, an edge or a corner, and it lies another way on its plane now: what became of it isn't known";
        return Some(cause(ComparedPart::Identity, CompareChange::Unresolved, why));
    }
    if a.parts.iter().chain(&b.parts).all(|p| p.whole) || one_set_of_curves(a, b) {
        return None;
    }
    Some(if one_place {
        cause(ComparedPart::Measures, CompareChange::Changed, "it measures another side, corner or end of the same faces and edges now")
    } else {
        let why = "it isn't certain that it measures the same side, corner or end of what it is on: that or its plane changed too";
        cause(ComparedPart::Measures, CompareChange::Unresolved, why)
    })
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
    let lies = [(p.origin, q.origin), (p.x, q.x), (p.y, q.y)].into_iter().all(|(v, w)| within(v, w, SAME_LENGTH));
    (!lies).then(|| (false, "the plane it is read on was moved or turned in itself".into()))
}

/// Where the leader ends, when that changed.
fn leader(a: &Item, b: &Item) -> Option<CompareCause> {
    let why = "its leader ends at another point of the same face or edge";
    let moved = cause(ComparedPart::Leader, CompareChange::PresentationOnly, why);
    match (a.controls()?, b.controls()?) {
        (ModelControls::Face { at: p, .. }, ModelControls::Face { at: q, .. }) => {
            let point = |v: &Vec3| json!(<[f64; 3]>::from(*v).map(rounded));
            (!within(*p, *q, SAME_LENGTH)).then(|| CompareCause { unit: Some("mm".into()), ..moved.values(point(p), point(q)) })
        }
        (ModelControls::Edge { along: p, .. }, ModelControls::Edge { along: q, .. }) => {
            // Without a place of its own it ends at the edge's middle.
            let (p, q) = (p.unwrap_or(0.5), q.unwrap_or(0.5));
            ((p - q).abs() > SAME_LENGTH).then(|| moved.values(rounded(p), rounded(q)))
        }
        _ => None,
    }
}

/// The cause when a size measured `from` (mm or radians) in the saved design and `to` in the open one.
fn nominal(from: f64, to: f64, angle: bool) -> Option<CompareCause> {
    let (eps, unit) = if angle { (SAME_ANGLE, "deg") } else { (SAME_LENGTH, "mm") };
    let changed = cause(ComparedPart::Nominal, CompareChange::Changed, "the model has another size here");
    ((from - to).abs() > eps).then(|| changed.numbers(shown(from, angle), shown(to, angle), unit))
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
        let size = nominal(from, to, angle);
        one_size = size.is_none();
        out.extend(size);
    }
    let why_not = if !one_thing {
        Some("it isn't certain that both measure the same thing, so their limits aren't compared")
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

/// What changed in the limits of the size `a` and `b` are on, for a frame that reads them: with a
/// material condition the room it gives grows with the size, from one of its limits on. Written another
/// way they are the same. `why_not` when the two aren't comparable.
fn size_limits(a: &Item, b: &Item, why_not: Option<&str>) -> Option<CompareCause> {
    let (x, y) = a.size.as_ref().zip(b.size.as_ref())?;
    tolerance((x.tolerance.as_ref(), x.value), (y.tolerance.as_ref(), y.value), y.angle, why_not)
        .filter(|c| c.change != CompareChange::PresentationOnly)
}

/// A frame, with its version and its row.
type Framed<'v> = (&'v Version<'v>, &'v Item<'v>, &'v ModelFrame);

/// What changed in a frame. `as_it_was`: what it is on, and the plane it is read on, are as they were.
fn frame(old: Framed, new: Framed, as_it_was: bool, scopes: &mut Scopes) -> Vec<CompareCause> {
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
    out.extend(datum_features(old, new, scopes));
    let standard = |(v, item, _): Framed| v.s.doc.annotations.standard_in_use(item.component(), &v.s.doc.units);
    // A datum with a material condition lets the zone move by what its size leaves of its limits.
    let unsized_datum = || {
        let (version, item, _) = new;
        y.datums.iter().any(|d| d.material.is_some() && version.datum(item.component(), &d.identifier).is_ok_and(|d| d.size.is_none()))
    };
    let why_not = if !as_it_was {
        Some("what it is on changed too, or isn't certain, so it can't be said which is tighter")
    } else if !out.is_empty() {
        Some("more than its value changed, so it can't be said which is tighter")
    } else if standard(old) != standard(new) {
        Some("the two read by different standards, so it can't be said which is tighter")
    } else if unsized_datum() {
        Some("it names a datum with a material condition that isn't on a size, whose limits aren't known, so it can't be said which is tighter")
    } else {
        None
    };
    // With a material condition its zone and the limits of its size decide together which parts pass.
    // Limits inside the old ones give no size more room, on a hole or a shaft, at maximum or least
    // material: they and a smaller zone are tighter. One way for the limits and the other for the zone
    // can give more room at one size and less at another.
    let limits = if x.zone.material.is_some() && x.zone.material == y.zone.material { size_limits(old.1, new.1, why_not) } else { None };
    let (was, is) = (x.zone.value_mm, y.zone.value_mm);
    let value = ((was - is).abs() > SAME_TYPED).then(|| {
        let alone = if is < was { (Tighter, "the same zone, smaller") } else { (Looser, "the same zone, larger") };
        let (change, why) = match (why_not, &limits) {
            (Some(why), _) => (Changed, why),
            (None, Some(limits)) if limits.change != alone.0 => {
                (Changed, "the limits of the size it is on changed too and not the same way, so it can't be said which is tighter")
            }
            _ => alone,
        };
        cause(ComparedPart::Tolerance, change, why).numbers(was, is, "mm")
    });
    out.extend(limits.map(|c| {
        let why = format!("the limits of the size it is on, which its material condition reads: {}", c.why);
        CompareCause { what: ComparedPart::Material, why, ..c }
    }));
    out.extend(value);
    out
}

/// A datum reference in words: `A`, or `B maximum` with its material modifier.
fn datum_text(d: &DatumReference) -> String {
    d.material.map_or_else(|| d.identifier.clone(), |m| format!("{} {}", d.identifier, word(m)))
}

/// The datum features behind the letters the frames name: whether they are the same ones, where they
/// were. One that only one of the two names has nothing to be held against, but is open too when it
/// isn't found: what the frame asks for isn't known then. A flat one that only covers another area
/// gives the same plane; its own row says so. With a material condition the limits of the size a datum
/// is on count too.
fn datum_features(old: Framed, new: Framed, scopes: &mut Scopes) -> Vec<CompareCause> {
    use CompareChange::{Changed, MovedToOtherFaces, Unresolved};
    let mut out = Vec::new();
    let ((v, a, x), (w, b, y)) = (old, new);
    let modified = |f: &ModelFrame, letters: &str| f.datums.iter().any(|d| d.identifier == letters && d.material.is_some());
    let named: BTreeSet<&str> = x.datums.iter().chain(&y.datums).map(|d| d.identifier.as_str()).collect();
    for letters in named {
        let open = |why: String| cause(ComparedPart::DatumFeature, Unresolved, why);
        let names = |f: &ModelFrame| f.datums.iter().any(|d| d.identifier == letters);
        let was = names(x).then(|| v.datum(a.component(), letters)).transpose();
        let is = names(y).then(|| w.datum(b.component(), letters)).transpose();
        match (was, is) {
            (Ok(Some(p)), Ok(Some(q))) => {
                let (still, before) = (on_plane(v, p, w, q).is_none(), out.len());
                let gravest = what_it_is_on(p, q, still, scopes).into_iter().filter(|c| c.lost_mm2.is_none()).min_by_key(|c| c.change);
                out.extend(gravest.map(|c| {
                    let (change, why) = match c.change {
                        Unresolved => (Unresolved, format!("datum {letters}: {}", c.why)),
                        MovedToOtherFaces => (Changed, format!("datum {letters} is on other faces now")),
                        _ => (Changed, format!("datum {letters}: {}", c.why)),
                    };
                    CompareCause { what: ComparedPart::DatumFeature, change, why, ..c }
                }));
                if out.len() == before && modified(x, letters) && modified(y, letters) {
                    let why = format!("datum {letters}: the limits of its size changed, which its material condition reads");
                    out.extend(size_limits(p, q, Some(&why)).map(|c| CompareCause { what: ComparedPart::DatumFeature, ..c }));
                }
            }
            (Err(why), _) => out.push(open(format!("in the saved design: {why}"))),
            (_, Err(why)) => out.push(open(format!("in the open design: {why}"))),
            // That it names other datums is said of the frame.
            _ => {}
        }
    }
    out
}
