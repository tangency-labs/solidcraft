//! An imported body rebuilt as ordinary features (#37828, #37754): `inspect.propose_timeline` reads
//! a turned part's axis, half-section and dimensions, or a straight part's direction, profile and
//! dimensions (`timeline_rebuild/straight.rs`), or a blank and the features that shape it
//! (`timeline_rebuild/steps.rs`, #37827), from its faces, `inspect.check_timeline` compares
//! what they rebuild with the body and tries edits on it, and `import.rebuild_timeline` makes the
//! new features.
//!
//! An exact body is read from its own surfaces, a mesh from the surfaces Convert Mesh's Reconstruct
//! fits to it, which its triangles must then support all the way round. What to make of the faces
//! is [`cad_geom::turned`]'s, [`cad_geom::prism`]'s and [`cad_geom::peel`]'s. The new design is made by commands, in a
//! session of its own, and given out only when it matches: the design the body is in is changed
//! only with `here`, which then makes the same features in a component of their own.

mod play;
mod record;
mod steps;
mod straight;

use std::collections::BTreeMap;

use cad_geom::blank::cone_to;
use cad_geom::prism::{self, Part, Side};
use cad_geom::shell::Shell;
use cad_geom::turned::{self, Axis, Edge, Face, HalfSection, Only, Shape, Size, Suggested, Tolerance, Triangles, Why};
use cad_values::{Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::{Document, ModelBody};
use solidcraft_kernel::query::Query;
use solidcraft_kernel::{Body, FaceSurface};

use self::play::Steps;
use self::straight::Straight;
use super::CommandSpec;
use super::compare::caller_cancelled;
use crate::params::bad;
use crate::schema::timeline_rebuild::{
    AxisCandidate, CheckTimelineParams, CheckedTimeline, ComparedBody, DimensionKind, FaceDiffers, MeshCut, MeshLand, MeshSupport, MovedFaces,
    ProposeTimelineParams, ProposedDimension, ProposedTimeline, RebuildTimelineParams, RebuiltTimeline, SectionPlane, StepKind, TimelineAxis,
    TimelineKind, TimelineMatch, TimelinePlan, TimelineSource, TimelineTrial, TriedDimension, TriedEdit, UnresolvedFace, UnresolvedWhy,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session};

const PROPOSE: &str = "inspect.propose_timeline";
const CHECK: &str = "inspect.check_timeline";
const REBUILD: &str = "import.rebuild_timeline";

const PROPOSE_CONTRACT: TypedContract<ProposeTimelineParams> = TypedContract::new();
const CHECK_CONTRACT: TypedContract<CheckTimelineParams> = TypedContract::new();
const REBUILD_CONTRACT: TypedContract<RebuildTimelineParams> = TypedContract::new();

/// The most faces a body may have: a turned part has a few dozen.
const MAX_FACES: usize = 2_000;
/// The planes a mesh is cut by.
const CUTS: usize = 24;
/// How far inside a round the middle of a facet lies at the widest angle that is enough
/// ([`turned::Support::enough`]), as a share of the radius: 1 − cos 15°.
const FACET_SAG: f64 = 0.035;
/// The most edits tried in one call: each evaluates the design.
const MAX_TRIALS: usize = 32;

macro_rules! source_params {
    () => {
        "body?: name (default: the selected body, or the design's only one); kinds?: [\"turned\", \"straight\", \"features\"] (default: the first of \
         them that explains the body); faces?: [[x, y, z]…] points on coaxial faces that say which axis is meant, or on a straight part's end faces or holes; axis?: X | Y | Z \
         | a construction axis's name | {origin, dir} | {edge: [x, y, z]} | {face: [x, y, z]}, used instead of the axis or direction suggested; \
         tolerance?: mm, 0.0001 to 1 (default 0.01, for a mesh 0.05); values?: {dimension id: mm}; keep?: [dimension ids] to leave exactly as \
         measured; drive?: [dimension ids] of a straight part that drive before the others, such as height_straight in place of height; choices?: \
         {stock?: \"outline\" | \"box\", leave?: [faces], ends?: [{face, end: \"through_all\" | \"distance\"}], directions?: [{face, out: [x, y, z]}], \
         first?: [faces], repeats?: \"separate\" | \"pattern\"} where features can be read more than one way, each step by the number of one of its \
         faces; partial?: bool, true: what cannot be read stays as a base feature; onto?: name of a body with features that is an earlier state of \
         this one: they are kept, and only the rest is made"
    };
}

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.propose_timeline", "Propose Timeline", crate::checked!("inspect.propose_timeline", propose))
        .icon("revolve")
        .noundo()
        .read_only()
        .contract(&PROPOSE_CONTRACT)
        .output(output_schema_for::<ProposedTimeline>)
        .params(source_params!()),
    CommandSpec::new("inspect.check_timeline", "Check Timeline", crate::checked!("inspect.check_timeline", check))
        .icon("revolve")
        .noundo()
        .read_only()
        .contract(&CHECK_CONTRACT)
        .output(output_schema_for::<CheckedTimeline>)
        .params(concat!(source_params!(), "; plan?: the `plan` of a proposal, as it is or changed, to play instead; digest?: of the body the proposal was made from (`record.digest`): refused where it has changed since; trials?: [{set: {dimension id: mm}, keep?: [dimension ids]}] edits to try on the result")),
    CommandSpec::new("import.rebuild_timeline", "Rebuild as Timeline", crate::checked!("import.rebuild_timeline", rebuild))
        .icon("revolve")
        .contract(&REBUILD_CONTRACT)
        .output(output_schema_for::<RebuiltTimeline>)
        .params(
            "path?: where to save the new design (required without a window; with one, left out, it opens in a tab of its own); overwrite?: bool; \
             here?: bool, true: a new component of this design instead, in one undo step; body?, kinds?, faces?, axis?, tolerance?, values?, keep?, \
             drive?, choices?, partial?, onto?: as for inspect.propose_timeline; plan?, digest?: as for inspect.check_timeline",
        ),
];

fn cancelled(cmd: &str) -> Result<()> {
    if caller_cancelled() { Err(EngineError::Cancelled(cmd.into())) } else { Ok(()) }
}

/// The body to rebuild, read into faces.
struct Source {
    body: ModelBody,
    /// Its surfaces: its own, or those fitted to a mesh.
    surfaces: Body,
    faces: Vec<Face>,
    /// The faces with their edges.
    shell: Shell,
    /// A mesh body's own triangles.
    mesh: Option<Triangles>,
    tol: Tolerance,
}

/// What a body was read as.
enum Shaped {
    Turned(HalfSection),
    Straight(Box<Straight>),
    Steps(Box<Steps>),
}

/// A proposal, with what it was made from.
struct Plan {
    source: Source,
    shaped: Option<Shaped>,
    reply: ProposedTimeline,
}

/// The features rebuilt in a design of their own that match the body, for a window to show, try
/// edits on and open.
pub struct Made {
    session: Session,
    body: String,
    /// The body, and the rebuilt one.
    source: Shaped,
    again: Shaped,
    /// What the body was read from.
    from: Source,
    dimensions: Vec<ProposedDimension>,
    /// The rebuilt body's faces by name: an edit may number them anew.
    faces: std::sync::Arc<Vec<String>>,
    /// How far apart the two may be.
    near: f64,
}

/// The names the features and parameters get.
#[derive(Default)]
struct Names {
    sketch: String,
    parameters: BTreeMap<String, String>,
    /// Those of a plan's sketches, features and body.
    others: BTreeMap<String, String>,
}

impl Names {
    fn of(&self, id: &str) -> String {
        self.parameters.get(id).cloned().unwrap_or_else(|| id.to_owned())
    }
}

fn unknown(id: &str, cmd: &str) -> EngineError {
    bad(cmd, format!("no dimension `{id}` (inspect.propose_timeline lists them)"))
}

/// What a proposal is asked for.
struct Request {
    params: ProposeTimelineParams,
    plan: Option<TimelinePlan>,
    digest: Option<String>,
}

fn propose(s: &mut Session, p: &Value) -> Result<Value> {
    let params = crate::schema::check::read(PROPOSE, p)?;
    let plan = plan(s, Request { params, plan: None, digest: None }, PROPOSE)?;
    serde_json::to_value(plan.reply).map_err(|e| bad(PROPOSE, e.to_string()))
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let given: CheckTimelineParams = crate::schema::check::read(CHECK, p)?;
    let CheckTimelineParams { body, kinds, faces, axis, tolerance, values, keep, drive, choices, partial, onto, plan: given, digest, trials } = given;
    let trials = trials.unwrap_or_default();
    if trials.len() > MAX_TRIALS {
        return Err(bad(CHECK, format!("`trials` lists {}, more than {MAX_TRIALS}", trials.len())));
    }
    let params = ProposeTimelineParams { body, kinds, faces, axis, tolerance, values, keep, drive, choices, partial, onto };
    let plan = plan(s, Request { params, plan: given, digest }, CHECK)?;
    let (made, mut checked) = checked(s, plan, CHECK)?;
    if let Some(made) = made {
        checked.trials = trials.iter().map(|t| made.tried(t)).collect::<Result<_>>()?;
    }
    serde_json::to_value(checked).map_err(|e| bad(CHECK, e.to_string()))
}

fn rebuild(s: &mut Session, p: &Value) -> Result<Value> {
    let (path, overwrite) = (p.get("path").and_then(Value::as_str), p.get("overwrite").and_then(Value::as_bool));
    let path = path.filter(|p| !p.trim().is_empty());
    if p.get("here").and_then(Value::as_bool) == Some(true) {
        if path.is_some() {
            return Err(bad(REBUILD, "`path` is for a new design: leave it out with `here`"));
        }
        let reply = rebuilt_here(s, p)?;
        return serde_json::to_value(reply).map_err(|e| bad(REBUILD, e.to_string()));
    }
    let Some(path) = path else {
        return Err(bad(REBUILD, "give `path`, a file for the new design, or `here`: only the desktop window can open it in a tab instead"));
    };
    // Said before the work: saving a design as a file of another replaces it unasked.
    solidcraft_io::vfs::check_new(path).map_err(|e| bad(REBUILD, e.to_string()))?;
    if overwrite != Some(true) && solidcraft_io::vfs::exists(path) {
        return Err(bad(REBUILD, format!("{path} already exists; pass overwrite: true to replace it")));
    }
    let (mut made, mut reply) = rebuilt(s, p)?;
    cancelled(REBUILD)?;
    save(&mut made, path, overwrite == Some(true))?;
    reply.path = Some(path.to_owned());
    serde_json::to_value(reply).map_err(|e| bad(REBUILD, e.to_string()))
}

/// The new design to `path`: over a file there only with `overwrite`, one put there during the
/// rebuild included.
fn save(made: &mut Session, path: &str, overwrite: bool) -> Result<()> {
    if overwrite {
        made.execute("file.save_as", &json!({"path": path, "overwrite": true})).map(|_| ())
    } else {
        super::file::save_new(made, path, REBUILD)
    }
}

/// The new design `import.rebuild_timeline` makes with `p`, unsaved, for a window to open in a tab.
///
/// # Errors
/// A body or parameter the command refuses, and a result that does not match the body.
pub fn rebuilt(s: &mut Session, p: &Value) -> Result<(Session, RebuiltTimeline)> {
    let (made, check) = matching(s, p)?;
    let parameters = driving(&check.proposal).map(|d| d.id.clone()).collect();
    Ok((made.session, RebuiltTimeline { path: None, body: made.body, component: None, parameters, check }))
}

fn driving(proposal: &ProposedTimeline) -> impl Iterator<Item = &ProposedDimension> {
    proposal.dimensions.iter().filter(|d| d.drives)
}

fn matching(s: &Session, p: &Value) -> Result<(Made, CheckedTimeline)> {
    let (made, check) = prepared(s, p)?;
    let Some(made) = made else {
        let why = check.why.as_deref().unwrap_or("the result does not match the body");
        return Err(bad(REBUILD, format!("`{}` was not rebuilt: {why}", check.proposal.body)));
    };
    Ok((made, check))
}

/// The features in a new component of the design, once they have matched the body in one of their
/// own. The command's one undo step takes them all away again.
fn rebuilt_here(s: &mut Session, p: &Value) -> Result<RebuiltTimeline> {
    if s.active_sketch.is_some() {
        return Err(bad(REBUILD, "finish the sketch first"));
    }
    let (made, mut check) = matching(s, p)?;
    cancelled(REBUILD)?;
    let title = format!("{} rebuilt", check.proposal.body);
    let (component, (names, body)) = in_new_component(s, &title, |s| {
        let names = names_in(s, &check.proposal);
        let body = build(s, &made.source, &made.from, &check.proposal, &names, &mut None)?;
        Ok((names, body))
    })?;
    let state = s.world_state()?;
    let new = state.body(&body).ok_or_else(|| bad(REBUILD, "the rebuilt component has no body"))?;
    let faces = faces_of(&new.body, REBUILD).map_err(|why| bad(REBUILD, why))?;
    let same = made.source.again(&new.body, &faces).is_some_and(|again| made.source.unlike(&again, &check.proposal, made.near).is_empty());
    if !same {
        return Err(bad(REBUILD, format!("`{}` was not rebuilt: it came out otherwise in this design", check.proposal.body)));
    }
    check.trials.clear();
    let parameters = driving(&check.proposal).map(|d| names.of(&d.id)).collect();
    Ok(RebuiltTimeline { path: None, body, component, parameters, check })
}

/// `make` in a new grounded component called `title`, with the component that was active active
/// again after it, whether or not it could be made; the new component's id with what was made.
fn in_new_component<T>(s: &mut Session, title: &str, make: impl FnOnce(&mut Session) -> Result<T>) -> Result<(Option<u64>, T)> {
    let active = (s.active_component, s.active_occurrence_path.clone());
    let made = s
        .execute("component.create", &json!({"name": title, "parent": 0, "activate": true, "grounded": true}))
        .and_then(|component| Ok((component["component"].as_u64(), make(s)?)));
    (s.active_component, s.active_occurrence_path) = active;
    made
}

/// What comes of `import.rebuild_timeline` with `p`: the comparison, and, where it matches, what was
/// made. For a window that shows the first before it takes the second.
///
/// # Errors
/// A body or parameter the command refuses.
pub fn prepared(s: &Session, p: &Value) -> Result<(Option<Made>, CheckedTimeline)> {
    let given: RebuildTimelineParams = crate::schema::check::read(REBUILD, p)?;
    let RebuildTimelineParams {
        path: _,
        overwrite: _,
        here,
        body,
        kinds,
        faces,
        axis,
        tolerance,
        values,
        keep,
        drive,
        choices,
        partial,
        onto,
        plan: given,
        digest,
    } = given;
    if here == Some(true) && onto.is_some() {
        return Err(bad(REBUILD, "`onto` keeps features of this design: they are kept in a new one only, so leave out `here`"));
    }
    let params = ProposeTimelineParams { body, kinds, faces, axis, tolerance, values, keep, drive, choices, partial, onto };
    let plan = plan(s, Request { params, plan: given, digest }, REBUILD)?;
    let (made, check) = checked(s, plan, REBUILD)?;
    Ok((made.filter(|_| check.status == TimelineMatch::Matches), check))
}

/// The body asked for, else the selected one, else the only one.
fn target(s: &Session, given: Option<String>, cmd: &str) -> Result<ModelBody> {
    let state = s.world_state()?;
    let selected = || -> Result<Vec<String>> {
        Ok(s.selected_items()?.into_iter().filter_map(|x| if let Sel::Body { name } = x { Some(name) } else { None }).collect())
    };
    let name = match given.filter(|b| !b.trim().is_empty()) {
        Some(name) => name,
        None => match (selected()?.as_slice(), state.bodies.as_slice()) {
            ([name], _) => name.clone(),
            ([], [only]) => only.name.clone(),
            _ => return Err(bad(cmd, "give `body` (or select one body)")),
        },
    };
    state.body(&name).cloned().ok_or_else(|| bad(cmd, format!("no body `{name}`")))
}

/// A mesh body's own triangles, for solidcore to read.
fn triangles_of(body: &ModelBody) -> Option<Triangles> {
    super::mesh::own_triangles(body).map(|mesh| Triangles { corners: mesh.positions.clone(), sides: mesh.triangles.clone() })
}

fn read(s: &Session, given: Option<String>, tolerance: Option<f64>, cmd: &str) -> Result<Source> {
    if tolerance.is_some_and(|t| !(1e-4..=1.0).contains(&t)) {
        return Err(bad(cmd, "`tolerance` must be 0.0001 to 1 mm"));
    }
    let body = target(s, given, cmd)?;
    let mesh = triangles_of(&body);
    let refused = |why: String| bad(cmd, format!("`{}`: {why}", body.name));
    let (surfaces, faces, tol) = match &mesh {
        // A fitted axis and area are as near as the fit.
        Some(mesh) => {
            let length = tolerance.unwrap_or(0.05);
            let (corners, sides) = mesh.parts();
            let fitted = solidcraft_doc::reconstruct_mesh(corners, sides, length);
            cancelled(cmd)?;
            let fitted = fitted.map_err(|e| refused(format!("no surfaces could be fitted to the mesh: {e}")))?;
            let faces = faces_of(&fitted, cmd).map_err(refused)?;
            (fitted, faces, Tolerance { length, angle: 1e-3, area: 1e-2 })
        }
        None if body.is_closed() => {
            let tol = Tolerance { length: tolerance.unwrap_or(0.01), angle: 1e-6, area: 1e-5 };
            (body.body.clone(), faces_of(&body.body, cmd).map_err(refused)?, tol)
        }
        None => return Err(refused("only a solid or a mesh can be rebuilt".into())),
    };
    cancelled(cmd)?;
    let shell = Shell { loops: loops_of(&surfaces, faces.len()), faces: faces.clone() };
    Ok(Source { body, surfaces, faces, shell, mesh, tol })
}

fn loops_of(body: &Body, count: usize) -> Vec<Vec<Vec<cad_geom::prism::Step>>> {
    let query = Query::of(body);
    (0..count).map(|f| straight::loops_in(&query, f)).collect()
}

/// The faces of `body` with their edges.
fn shell_of(body: &Body, cmd: &str) -> std::result::Result<Shell, String> {
    let faces = faces_of(body, cmd)?;
    Ok(Shell { loops: loops_of(body, faces.len()), faces })
}

/// Points along an edge, near enough for a round's.
fn edge_points(query: &Query<'_>, e: usize) -> Vec<Vec3> {
    query.edge_points(e, 0.01).unwrap_or_default().into_iter().map(|(_, p)| p).collect()
}

/// Each face of `body` as [`turned`] and [`cad_geom::prism`] take it.
fn faces_of(body: &Body, cmd: &str) -> std::result::Result<Vec<Face>, String> {
    let query = Query::of(body);
    let count = query.face_count();
    if count > MAX_FACES {
        return Err(format!("it has {count} faces, more than {MAX_FACES}"));
    }
    let mut faces = Vec::with_capacity(count);
    for f in 0..count {
        if cancelled(cmd).is_err() {
            return Ok(Vec::new());
        }
        let mut rim = Vec::new();
        for l in query.face_loops(f).unwrap_or_default() {
            if let solidcraft_kernel::api::topology::TopoLoop::Edges(edges) = l {
                for (e, _) in edges {
                    rim.extend(edge_points(&query, e as usize));
                }
            }
        }
        // One held as a spline too: the ball where three rounds meet, as a file has it, or the piece
        // taking a feature off ran a cylinder on by.
        let own = solidcraft_kernel::face_surface(body, f);
        let shape = match own.or_else(|| solidcraft_kernel::spline_face_surface(body, f)) {
            Some(FaceSurface::Plane { normal, point }) if own.is_some() => Shape::Plane { point, normal: normal.into() },
            Some(FaceSurface::Cylinder { origin, axis, radius }) => rim
                .first()
                .and_then(|at| body.face_normal_at(f, *at).ok().flatten().map(|n| Shape::cylinder(origin, axis.into(), radius, *at, n)))
                .unwrap_or(Shape::Other),
            Some(other) => curved(body, f, other, &rim).unwrap_or(Shape::Other),
            None => Shape::Other,
        };
        // A face that cannot be measured covers nothing, so it is never taken for a whole ring.
        let area = body.face_area(f).ok().flatten().unwrap_or(0.0);
        faces.push(Face { shape, area, rim });
    }
    Ok(faces)
}

/// A cone, sphere, torus or flat spline, with the side its material is on. One with no edge says
/// nothing: it is a body of its own.
fn curved(body: &Body, f: usize, surface: FaceSurface, rim: &[Vec3]) -> Option<Shape> {
    let shape = match surface {
        FaceSurface::Cone { apex, axis, half_angle } => cone_to(apex, axis.into(), half_angle, rim),
        FaceSurface::Sphere { center, radius } => Shape::Sphere { centre: center, radius, outward: true },
        FaceSurface::Torus { center, axis, major, minor } => Shape::Torus { centre: center, axis: axis.into(), major, minor, outward: true },
        FaceSurface::Plane { normal, point } => Shape::Plane { point, normal: normal.into() },
        FaceSurface::Cylinder { .. } => return None,
    };
    // At an apex or on an axis there is no direction out.
    let at = rim.iter().find(|p| shape.normal_at(**p).is_some())?;
    Some(shape.facing(*at, body.face_normal_at(f, *at).ok().flatten()?))
}

fn axis_given(s: &Session, axis: &TimelineAxis, cmd: &str) -> Result<Axis> {
    let (origin, dir) = match axis {
        TimelineAxis::Line(l) => (l.origin.0, l.dir.0),
        // An origin axis, or a construction axis by its name or, as the window names it, its id.
        TimelineAxis::Name(name) => super::measure_sel::axis_named(s, name, name.parse().ok())
            .or_else(|| super::measure_sel::axis_named(s, name, None))
            .ok_or_else(|| bad(cmd, format!("`axis`: no axis `{name}`")))?,
        other => {
            let v = match other {
                TimelineAxis::Edge(e) => json!({"edge": [e.edge.0.x, e.edge.0.y, e.edge.0.z]}),
                TimelineAxis::Face(f) => json!({"face": [f.face.0.x, f.face.0.y, f.face.0.z]}),
                TimelineAxis::Line(_) | TimelineAxis::Name(_) => Value::Null,
            };
            let state = s.world_state()?;
            let g = super::construct::geo_in(s, Some(&v), cmd, "axis", &state)?;
            solidcraft_doc::construct::measured_axis(&s.doc, &state, &g).map_err(|e| bad(cmd, format!("`axis`: {e}")))?
        }
    };
    Axis::new(origin, dir).ok_or_else(|| bad(cmd, "`axis` has no direction"))
}

fn xyz(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn flat(p: Vec2) -> [f64; 2] {
    [p.x, p.y]
}

fn candidate(of: &[Face], s: &Suggested) -> AxisCandidate {
    let mut faces = [s.cylinders.as_slice(), s.planes.as_slice()].concat();
    faces.sort_unstable();
    AxisCandidate { origin: xyz(s.axis.origin), dir: xyz(s.axis.direction), share: s.share, ends: turned::stretch(of, s).map(|e| e.map(xyz)), faces }
}

fn plan(s: &Session, request: Request, cmd: &str) -> Result<Plan> {
    let Request { params: p, plan: given, digest } = request;
    let kinds = p.kinds.unwrap_or_else(|| vec![TimelineKind::Turned, TimelineKind::Straight, TimelineKind::Features]);
    if kinds.is_empty() {
        return Err(bad(cmd, "`kinds` names nothing to look for: give [\"turned\"], [\"straight\"] or [\"features\"]"));
    }
    let explicit = p.axis.as_ref().map(|a| axis_given(s, a, cmd)).transpose()?;
    let named = p.body.or_else(|| given.as_ref().map(|g| g.source.body.clone()));
    let source = read(s, named, p.tolerance, cmd)?;
    let picked: Vec<Vec3> = p.faces.unwrap_or_default().into_iter().map(|p| p.0).collect();
    let drive = p.drive.unwrap_or_default();
    let choices = p.choices.unwrap_or_default();
    let partial = p.partial.unwrap_or(false);
    let record = record::record(s, &source.body, &source.shell, source.mesh.as_ref(), source.tol.length);
    if let Some(known) = digest.as_ref().or(given.as_ref().map(|g| &g.source.digest))
        && *known != record.digest
    {
        return Err(bad(cmd, format!("`{}` has changed since the proposal was made: make it again (inspect.propose_timeline)", source.body.name)));
    }
    let blank = |kind| ProposedTimeline {
        body: source.body.name.clone(),
        kind,
        source: if source.mesh.is_some() { TimelineSource::Mesh } else { TimelineSource::Exact },
        ready: false,
        why: None,
        tolerance: source.tol.length,
        axes: Vec::new(),
        axis: None,
        plane: None,
        section: Vec::new(),
        profile: Vec::new(),
        dimensions: Vec::new(),
        unresolved: Vec::new(),
        mesh: None,
        record: record.clone(),
        plan: None,
        stocks: Vec::new(),
    };
    // The kind that explains the body, else the one that explains more of it.
    let mut best: Option<(Option<Shaped>, ProposedTimeline, f64)> = None;
    if let Some(given) = given {
        let mut reply = blank(TimelineKind::Features);
        let steps = play::given(s, &source, p.onto.as_deref(), given, &mut reply, cmd)?;
        best = Some((Some(Shaped::Steps(Box::new(steps))), reply, 1.0));
    }
    // What only features have says that they are meant.
    let only = p.onto.is_some() || partial || choices != Default::default();
    let look = |kind| kinds.contains(&kind) && (kind == TimelineKind::Features || !only);
    let ready = |best: &Option<(Option<Shaped>, ProposedTimeline, f64)>| {
        best.as_ref().is_some_and(|(shaped, reply, _)| reply.ready || (shaped.is_some() && reply.plan.is_some()))
    };
    if look(TimelineKind::Turned) && best.is_none() {
        let mut reply = blank(TimelineKind::Turned);
        let section = read_turned(&source, explicit, &picked, &mut reply);
        let share = reply.axis.as_ref().map_or(0.0, |a| a.share);
        best = Some((section.map(Shaped::Turned), reply, share));
    }
    if look(TimelineKind::Straight) && !ready(&best) {
        cancelled(cmd)?;
        let mut reply = blank(TimelineKind::Straight);
        let (straight, share) = straight::read(&source, explicit.map(|a| a.direction), &picked, &drive, &mut reply, cmd)?;
        if reply.ready || best.as_ref().is_none_or(|(_, _, turned)| share > *turned) {
            best = Some((straight.map(|s| Shaped::Straight(Box::new(s))), reply, share));
        }
    }
    // Faces picked decide the way the blank runs, or that nothing is read from them.
    let toward = explicit.or_else(|| toward(&source, &picked));
    let astray = toward.is_none() && !picked.is_empty();
    // A bevel is drawn as a side of a profile by two places, where a Chamfer has a size of its own.
    let bevel =
        best.as_ref().is_some_and(|(_, r, _)| r.kind == TimelineKind::Straight && r.dimensions.iter().any(|d| d.kind == DimensionKind::PointX));
    if look(TimelineKind::Features) && (bevel || !ready(&best)) && !(astray && best.is_some()) {
        cancelled(cmd)?;
        let mut reply = blank(TimelineKind::Features);
        if astray {
            reply.why = Some("the faces picked are neither about one axis nor at the ends of one direction".into());
            best = Some((None, reply, 0.0));
        } else {
            let asked = play::Asked { axis: toward, drive: &drive, choices, partial, onto: p.onto.as_deref() };
            let (steps, share) = play::read(s, &source, asked, &mut reply, cmd)?;
            let chamfer = || steps.as_ref().is_some_and(|s| s.plan.steps.iter().any(|s| s.kind == StepKind::Chamfer));
            let better =
                if ready(&best) { reply.ready && chamfer() } else { reply.ready || best.as_ref().is_none_or(|(_, _, other)| share > *other) };
            if only || better {
                best = Some((steps.map(|s| Shaped::Steps(Box::new(s))), reply, share));
            }
        }
    }
    let Some((mut shaped, mut reply, _)) = best else {
        return Err(bad(cmd, "`choices`, `partial` and `onto` are for a body read as features: `kinds` leaves that out"));
    };
    if shaped.is_some() {
        if reply.kind == TimelineKind::Turned && !drive.is_empty() {
            return Err(bad(cmd, "`drive`: every dimension of a turned part drives"));
        }
        set_values(&mut reply.dimensions, p.values.unwrap_or_default(), &p.keep.unwrap_or_default(), cmd)?;
        if let Some(Shaped::Steps(steps)) = &mut shaped {
            steps.set(&reply.dimensions);
            reply.plan = Some(steps.plan.clone());
        }
    }
    Ok(Plan { source, shaped, reply })
}

/// The axis that the points `picked` on the source's faces are about, or the direction they are at
/// the ends of or round.
fn toward(source: &Source, picked: &[Vec3]) -> Option<Axis> {
    if picked.is_empty() {
        return None;
    }
    let Source { faces, tol, mesh, .. } = source;
    let sag = if mesh.is_some() { FACET_SAG } else { 0.0 };
    let about = turned::suggest_axes(faces, tol).into_iter().find(|a| turned::holds_points(faces, a, picked, tol.length, sag));
    about.map(|a| a.axis).or_else(|| {
        let run = prism::suggest_runs(faces, tol).into_iter().find(|r| prism::holds_points(faces, r, picked, tol.length, sag));
        run.map(|r| r.axis)
    })
}

/// The part read as one turned about an axis into `reply`.
fn read_turned(source: &Source, explicit: Option<Axis>, picked: &[Vec3], reply: &mut ProposedTimeline) -> Option<HalfSection> {
    let Source { faces, tol, mesh, .. } = source;
    let suggested = turned::suggest_axes(faces, tol);
    let sag = if mesh.is_some() { FACET_SAG } else { 0.0 };
    let axis = match explicit {
        Some(axis) => Some(turned::evidence(faces, axis, tol)),
        None => suggested.iter().find(|a| turned::holds_points(faces, a, picked, tol.length, sag)).cloned(),
    };
    reply.axes = suggested.iter().map(|a| candidate(faces, a)).collect();
    reply.axis = axis.as_ref().map(|a| candidate(faces, a));
    let Some(axis) = axis else {
        reply.why = Some(if suggested.is_empty() {
            match mesh {
                Some(_) => "no cylinder could be fitted to its triangles: it is not turned, or has too few sides".into(),
                None => "it has no cylindrical face to suggest an axis".into(),
            }
        } else {
            "the faces picked are not all about one axis".into()
        });
        return None;
    };
    let section = match turned::half_section(faces, axis.axis, tol) {
        Ok(section) => section,
        Err(open) => {
            reply.unresolved = unresolved(faces, &open.unresolved);
            let why = match open.why {
                turned::Refused::NoLand => "no cylinder of the body is about this axis",
                turned::Refused::Open => "its cylinders and shoulders do not close to a section",
                turned::Refused::Several => "its cylinders and shoulders bound more than one section",
            };
            let left = match reply.unresolved.len() {
                0 => String::new(),
                n => format!(", and {n} of its {} faces are not explained by one", faces.len()),
            };
            reply.why = Some(format!("{why}{left}"));
            return None;
        }
    };
    reply.unresolved = unresolved(faces, &section.unresolved);
    reply.section = section.drawn().into_iter().map(flat).collect();
    reply.plane = section.plane().map(|f| SectionPlane { origin: xyz(f.origin), x_dir: xyz(f.x), y_dir: xyz(f.y) });
    reply.dimensions = dimensions(&section, tol.length);
    reply.mesh = mesh.as_ref().map(|m| mesh_support(&section, m, tol.length, &reply.dimensions));
    let thin = reply.mesh.as_ref().is_some_and(|m| !m.enough);
    reply.why = if !reply.unresolved.is_empty() {
        Some(format!("{} of its {} faces are not explained by the section", reply.unresolved.len(), faces.len()))
    } else if thin {
        Some("the mesh has too few sides, or leaves part of the round out, to say it is round".into())
    } else {
        None
    };
    reply.ready = reply.why.is_none();
    Some(section)
}

/// A blank's axis, plane and section into `reply`.
fn section_shown(section: &HalfSection, reply: &mut ProposedTimeline) {
    let drawn = section.drawn();
    let far = drawn.iter().map(|p| p.y).fold(0.0, f64::max);
    if let Some(f) = section.plane() {
        reply.axis = Some(play::along(f.origin, f.y, 1.0, [f.origin, f.origin + f.y * far]));
        reply.plane = Some(SectionPlane { origin: xyz(f.origin), x_dir: xyz(f.x), y_dir: xyz(f.y) });
    }
    reply.section = drawn.into_iter().map(flat).collect();
}

fn unresolved(faces: &[Face], found: &[(usize, Why)]) -> Vec<UnresolvedFace> {
    let one = |&(face, why): &(usize, Why)| {
        let (why, covered) = match why {
            Why::OffAxis => (UnresolvedWhy::OffAxis, None),
            Why::Oblique => (UnresolvedWhy::Oblique, None),
            Why::Kind => (UnresolvedWhy::OtherSurface, None),
            Why::Partial(covered) => (UnresolvedWhy::Interrupted, Some(covered)),
        };
        UnresolvedFace { face, why, covered, at: faces.get(face).and_then(|f| f.rim.first()).map(|p| xyz(*p)) }
    };
    found.iter().map(one).collect()
}

/// The section's dimensions, named: outer diameters, bores and shoulders, each from the first end
/// face on.
fn dimensions(section: &HalfSection, tol: f64) -> Vec<ProposedDimension> {
    let drawn = section.drawn();
    let edge = |of: Edge| -> [[f64; 2]; 2] {
        let at = section.edges.iter().position(|e| *e == of).unwrap_or(0);
        [at, at + 1].map(|k| drawn.iter().cycle().nth(k).map_or([0.0; 2], |p| [p.x, p.y]))
    };
    let mut out: Vec<ProposedDimension> = section
        .dimensions(tol)
        .into_iter()
        .map(|d| {
            let (kind, faces) = match (d.size, d.edge) {
                (Size::Diameter, Edge::Land(k)) => section.lands.get(k).map_or((DimensionKind::Diameter, Vec::new()), |l| {
                    (if l.outward { DimensionKind::Diameter } else { DimensionKind::Bore }, l.faces.clone())
                }),
                (size, Edge::Shoulder(k)) => (
                    if size == Size::Length { DimensionKind::Length } else { DimensionKind::Position },
                    section.shoulders.get(k).map(|s| s.faces.clone()).unwrap_or_default(),
                ),
                _ => (DimensionKind::Position, Vec::new()),
            };
            ProposedDimension {
                id: String::new(),
                kind,
                measured: d.measured,
                value: Some(turned::nominal(d.measured, tol)),
                drives: true,
                instead: None,
                kept: false,
                faces,
                edge: Some(edge(d.edge)),
                line: None,
                step: None,
            }
        })
        .collect();
    let along = |d: &ProposedDimension| d.edge.map_or(0.0, |[a, b]| a[1].min(b[1]));
    out.sort_by(|a, b| (a.kind as u8).cmp(&(b.kind as u8)).then(along(a).total_cmp(&along(b))));
    let mut last = None;
    let mut n = 0;
    for d in &mut out {
        n = if last == Some(d.kind) { n + 1 } else { 1 };
        last = Some(d.kind);
        d.id = match d.kind {
            DimensionKind::Diameter => format!("diameter_{n}"),
            DimensionKind::Bore => format!("bore_{n}"),
            DimensionKind::Position => format!("shoulder_{n}"),
            DimensionKind::Length if n > 1 => format!("total_length_{n}"),
            // The only other kind a section has.
            _ => "total_length".into(),
        };
    }
    out
}

/// The dimension `id`, which must be one that drives.
fn driven<'a>(dimensions: &'a mut [ProposedDimension], id: &str, cmd: &str) -> Result<&'a mut ProposedDimension> {
    let d = dimensions.iter_mut().find(|d| d.id == *id).ok_or_else(|| unknown(id, cmd))?;
    if d.drives { Ok(d) } else { Err(bad(cmd, format!("`{id}` follows from the other dimensions: name it in `drive` to set it"))) }
}

fn mm(id: &str, value: f64, cmd: &str) -> Result<f64> {
    if value > 0.0 && value < 1e6 { Ok(value) } else { Err(bad(cmd, format!("`{id}` must be more than 0 and less than 1000000 mm"))) }
}

fn set_values(dimensions: &mut [ProposedDimension], values: BTreeMap<String, f64>, keep: &[String], cmd: &str) -> Result<()> {
    for id in keep {
        let d = driven(dimensions, id, cmd)?;
        d.kept = true;
        d.value = Some(d.measured);
    }
    for (id, value) in values {
        let d = driven(dimensions, &id, cmd)?;
        if d.kept {
            return Err(bad(cmd, format!("`{id}` is in both `keep` and `values`")));
        }
        d.value = Some(mm(&id, value, cmd)?);
    }
    Ok(())
}

fn mesh_support(section: &HalfSection, mesh: &Triangles, tol: f64, dimensions: &[ProposedDimension]) -> MeshSupport {
    let support = turned::support(section, &mesh.corners, tol);
    let named = |land: usize| {
        let faces = section.lands.get(land).map(|l| &l.faces);
        dimensions.iter().find(|d| Some(&d.faces) == faces).map(|d| d.id.clone()).unwrap_or_default()
    };
    let lands = support
        .iter()
        .map(|s| MeshLand { dimension: named(s.land), directions: s.directions, largest_gap_deg: s.gap.to_degrees(), rms_mm: s.rms, max_mm: s.most })
        .collect();
    let cuts = turned::angular_cuts(section, mesh, CUTS)
        .into_iter()
        .map(|c| MeshCut { angle_deg: Some(c.angle.to_degrees()), at_mm: None, max_off_mm: c.off.is_finite().then_some(c.off), covered: c.covered })
        .collect();
    MeshSupport { triangle_count: mesh.count(), lands, cuts, enough: support.iter().all(turned::Support::enough) }
}

/// Built exactly, so read as near.
const EXACT: Tolerance = Tolerance { length: 1e-6, angle: 1e-6, area: 1e-5 };

impl Shaped {
    /// The same part after a change, read in the same place; `None` where it is another.
    fn again(&self, body: &Body, faces: &[Face]) -> Option<Shaped> {
        match self {
            Shaped::Turned(s) => turned::half_section(faces, s.axis, &EXACT).ok().map(Shaped::Turned),
            Shaped::Straight(s) => s.again(body, faces, EXACT).map(|s| Shaped::Straight(Box::new(s))),
            Shaped::Steps(s) => Some(Shaped::Steps(Box::new(s.again(body, faces)))),
        }
    }

    /// The faces of this one and of `again` without a counterpart within `near`.
    fn unlike(&self, again: &Shaped, proposal: &ProposedTimeline, near: f64) -> Vec<FaceDiffers> {
        let differ = |first: bool, faces: Vec<usize>| FaceDiffers {
            of: if first { ComparedBody::Source } else { ComparedBody::Rebuilt },
            dimension: if first { holder(&proposal.dimensions, &faces) } else { None },
            step: None,
            faces,
        };
        match (self, again) {
            (Shaped::Turned(a), Shaped::Turned(b)) => {
                let each = |(side, edge)| {
                    let first = side == Only::First;
                    differ(first, faces_on(if first { a } else { b }, edge))
                };
                a.unmatched(b, near).into_iter().map(each).collect()
            }
            (Shaped::Straight(a), Shaped::Straight(b)) => {
                let [first, second] = a.profile.unmatched(&b.profile, near);
                let own = first.into_iter().map(|p| differ(true, a.profile.faces(p)));
                own.chain(second.into_iter().map(|p| differ(false, b.profile.faces(p)))).collect()
            }
            (Shaped::Steps(a), Shaped::Steps(b)) => {
                let [first, second] = a.shell.unlike(&b.shell, &Tolerance { length: near, ..a.tol });
                let own =
                    a.by_step(first).into_iter().map(|(step, dimension, faces)| FaceDiffers { of: ComparedBody::Source, faces, dimension, step });
                own.chain((!second.is_empty()).then(|| differ(false, second))).collect()
            }
            _ => vec![differ(true, Vec::new())],
        }
    }

    /// How far inside its rounds a mesh's facets lie between their corners.
    fn sag(&self, mesh: &Triangles, tol: f64) -> f64 {
        match self {
            Shaped::Turned(section) => {
                let of = |s: &turned::Support| section.lands.get(s.land).map_or(0.0, |l| s.sag(l.radius));
                turned::support(section, &mesh.corners, tol).iter().map(of).fold(0.0, f64::max)
            }
            Shaped::Straight(s) => s.sag(mesh),
            Shaped::Steps(s) => s.sag(mesh),
        }
    }
}

fn faces_on(of: &HalfSection, e: Edge) -> Vec<usize> {
    match e {
        Edge::Land(k) => of.lands.get(k).map(|l| l.faces.clone()),
        Edge::Shoulder(k) => of.shoulders.get(k).map(|s| s.faces.clone()),
        Edge::Axis => None,
    }
    .unwrap_or_default()
}

/// The dimension that holds these faces, one that drives before one that follows.
fn holder(dimensions: &[ProposedDimension], faces: &[usize]) -> Option<String> {
    let holds = |drives: bool| dimensions.iter().find(|d| d.drives == drives && !faces.is_empty() && d.faces == faces);
    holds(true).or_else(|| holds(false)).map(|d| d.id.clone())
}

impl Made {
    /// The new design.
    #[must_use]
    pub fn into_session(self) -> Session {
        self.session
    }

    /// The edges of what each step made, by its id, for a part read as steps.
    #[must_use]
    pub fn regions(&self) -> BTreeMap<String, Vec<Vec<Vec3>>> {
        match (&self.source, &self.again) {
            (Shaped::Steps(own), Shaped::Steps(now)) => own.regions(now),
            _ => BTreeMap::new(),
        }
    }

    /// What every dimension comes to in `after`, by `id`.
    fn measured_in(&self, after: &Shaped) -> Option<Vec<(String, f64)>> {
        match (&self.source, &self.again, after) {
            (Shaped::Straight(names), Shaped::Straight(now), Shaped::Straight(after)) => now.measured_in(names, after),
            (Shaped::Steps(names), Shaped::Steps(now), Shaped::Steps(after)) => Some(names.measured_in(now, after, None, &self.dimensions)),
            (_, _, Shaped::Turned(after)) => {
                let found = dimensions(after, EXACT.length);
                let same = found.len() == self.dimensions.len() && found.iter().zip(&self.dimensions).all(|(a, b)| a.id == b.id);
                same.then(|| found.into_iter().map(|d| (d.id, d.measured)).collect())
            }
            _ => None,
        }
    }

    /// What comes of an edit of the rebuilt features, tried on a copy.
    ///
    /// # Errors
    /// A dimension there is none of or that follows from others, and a value that is no length.
    pub fn tried(&self, trial: &TimelineTrial) -> Result<TriedEdit> {
        let mut own = self.dimensions.clone();
        let mut changes = serde_json::Map::new();
        for (id, value) in &trial.set {
            driven(&mut own, id, CHECK)?;
            changes.insert(id.clone(), json!(format!("{} mm", mm(id, *value, CHECK)?)));
        }
        let keep = trial.keep.as_deref().unwrap_or_default();
        let whole = matches!(self.source, Shaped::Steps(_));
        if let Some(id) = keep.iter().find(|id| !own.iter().any(|d| d.id == **id) && !(whole && *id == play::ENVELOPE)) {
            return Err(unknown(id, CHECK));
        }
        let mut out = TriedEdit { set: trial.set.clone(), ..TriedEdit::default() };
        let failed = |out: TriedEdit, why: String| Ok(TriedEdit { why: Some(why), ..out });
        let mut copy = self.session.scratch();
        if !changes.is_empty()
            && let Err(e) = copy.execute("parameters.change", &json!({"changes": changes}))
        {
            if matches!(e, EngineError::Cancelled(_)) {
                return Err(e);
            }
            return failed(out, format!("the edit cannot be made: {e}"));
        }
        cancelled(CHECK)?;
        if let (Shaped::Steps(own), Shaped::Steps(now)) = (&self.source, &self.again) {
            return own.tried(now, self, &copy, trial, out);
        }
        let state = copy.world_state()?;
        let read = |b: &ModelBody| {
            let after = self.again.again(&b.body, &faces_of(&b.body, CHECK).ok()?)?;
            let names = solidcraft_doc::naming::face_names(b);
            match after {
                Shaped::Straight(s) => s.renumbered(&|f| names.get(f).and_then(|n| self.faces.iter().position(|o| o == n))),
                other => Some(other),
            }
        };
        let after = state.body(&self.body).and_then(read);
        cancelled(CHECK)?;
        let Some(after) = after else { return failed(out, "the edit leaves no such part".into()) };
        let Some(values) = self.measured_in(&after) else { return failed(out, "the edit leaves other faces than there are".into()) };
        for (id, now) in values {
            let own = self.dimensions.iter().find(|d| d.id == id);
            let before = own.map_or(now, |d| d.value.unwrap_or(d.measured));
            // A whole size holds the side that was outermost. Where the edit brings out another, or
            // a round one bulges past the axis, the part is not the size its dimension says.
            let says = trial.set.get(&id).copied().unwrap_or(before);
            if own.is_some_and(|d| d.drives) && (now - says).abs() > EXACT.length {
                return failed(out, format!("the edit cannot be made: with `{id}` at {says} mm the part would measure {now:.6} mm there"));
            }
            if keep.contains(&id) && (now - before).abs() > EXACT.length {
                out.broken.push(id.clone());
            }
            out.dimensions.push(TriedDimension { id, before, after: now });
        }
        let moved = |faces: Vec<usize>, line: Vec<Vec2>| {
            let dimension = holder(&self.dimensions, &faces);
            MovedFaces { faces, dimension, step: None, line: line.into_iter().map(flat).collect() }
        };
        match (&self.source, &after) {
            (Shaped::Turned(now), Shaped::Turned(after)) => {
                let drawn = now.drawn();
                let line = |e: Edge| {
                    let at = now.edges.iter().position(|x| *x == e).unwrap_or(0);
                    [at, at + 1].iter().filter_map(|k| drawn.iter().cycle().nth(*k).copied()).collect()
                };
                out.moved = now.moved(after, self.near).into_iter().map(|e| moved(faces_on(now, e), line(e))).collect();
                out.profile = vec![after.drawn().into_iter().map(flat).collect()];
            }
            (Shaped::Straight(now), Shaped::Straight(after)) => {
                let (now, after) = (&now.profile, &after.profile);
                let line = |p: Part| match p {
                    Part::Side(at) => now.side(at).map(Side::drawn).unwrap_or_default(),
                    Part::End(_) => Vec::new(),
                };
                out.moved = now.moved(after, self.near).into_iter().map(|p| moved(now.faces(p), line(p))).collect();
                out.profile = after.drawn().into_iter().map(|l| l.into_iter().map(flat).collect()).collect();
                out.ends = Some(after.reach);
            }
            _ => {}
        }
        Ok(out)
    }
}

/// What was made, and what came of comparing it with the body; nothing made where there was
/// nothing to compare.
fn checked(s: &Session, plan: Plan, cmd: &str) -> Result<(Option<Made>, CheckedTimeline)> {
    let Plan { source, shaped, reply: proposal } = plan;
    let mut out = CheckedTimeline {
        status: TimelineMatch::NotChecked,
        why: proposal.why.clone(),
        faces_checked: 0,
        differs: Vec::new(),
        max_mm: None,
        max_at: None,
        sampled_points: None,
        allowed_mm: None,
        source_volume_mm3: None,
        rebuilt_volume_mm3: None,
        failed_step: None,
        trials: Vec::new(),
        proposal,
    };
    let Some(shaped) = shaped.filter(|_| out.proposal.ready) else { return Ok((None, out)) };
    let mut session = match &shaped {
        Shaped::Steps(steps) if steps.onto.is_some() => steps.kept(s, &source.body, cmd)?,
        _ => {
            let mut doc = Document::new(&format!("{} rebuilt", out.proposal.body));
            doc.units.clone_from(&s.doc.units);
            Session::new(doc)
        }
    };
    session.user_named = true;
    let names = names_in(&session, &out.proposal);
    let mut failed = None;
    let name = match build(&mut session, &shaped, &source, &out.proposal, &names, &mut failed) {
        Ok(name) => name,
        Err(EngineError::Cancelled(_)) => return Err(EngineError::Cancelled(cmd.into())),
        Err(e) => {
            let what = if failed.is_some() { "a step could not be made" } else { "its section could not be rebuilt" };
            out.why = Some(format!("{what}: {e}"));
            out.failed_step = failed;
            return Ok((None, out));
        }
    };
    cancelled(cmd)?;
    let state = session.world_state()?;
    let body = state.body(&name).ok_or_else(|| bad(cmd, "the rebuilt design has no body"))?;
    let faces = faces_of(&body.body, cmd).map_err(|why| bad(cmd, why))?;
    cancelled(cmd)?;
    // The rebuilt one is exact, but set beside surfaces that may be fitted.
    let near = source.tol.length + EXACT.length;
    let Some(again) = shaped.again(&body.body, &faces) else {
        out.why = Some("the rebuilt body has no section to compare".into());
        return Ok((None, out));
    };
    out.faces_checked = source.faces.len();
    out.differs = shaped.unlike(&again, &out.proposal, near);
    let sag = source.mesh.as_ref().map_or(0.0, |m| shaped.sag(m, source.tol.length));
    let allowed = near + sag;
    let found = super::compare::agree(cmd, &source.body, body, allowed)?;
    let most = found.max;
    out.max_mm = Some(most);
    out.max_at = Some(xyz(found.at));
    out.sampled_points = Some(found.points);
    out.allowed_mm = Some(allowed);
    out.source_volume_mm3 = solidcraft_kernel::measure(&source.body.body).ok().map(|m| m.volume);
    out.rebuilt_volume_mm3 = solidcraft_kernel::measure(&body.body).ok().map(|m| m.volume);
    out.status = if found.same && out.differs.is_empty() { TimelineMatch::Matches } else { TimelineMatch::Differs };
    if out.status == TimelineMatch::Differs {
        let held: std::collections::BTreeSet<&str> = out.differs.iter().filter_map(|d| d.dimension.as_deref()).collect();
        let held = if held.is_empty() { String::new() } else { format!(" ({})", held.into_iter().collect::<Vec<_>>().join(", ")) };
        out.why = Some(if most > allowed {
            format!("the result is up to {most:.3} mm from the body, more than {allowed:.3} mm{held}")
        } else {
            format!("the result lies within {allowed:.3} mm of the body, but not all of its faces are the body's{held}")
        });
    }
    let faces = solidcraft_doc::naming::face_names(body);
    let mut made = Made { session, body: name, source: shaped, again, from: source, dimensions: Vec::new(), faces, near };
    // What follows is known now.
    for (id, value) in made.measured_in(&made.again).unwrap_or_default() {
        if let Some(d) = out.proposal.dimensions.iter_mut().find(|d| d.id == id && !d.drives) {
            d.value = Some(value);
        }
    }
    made.dimensions.clone_from(&out.proposal.dimensions);
    Ok((Some(made), out))
}

/// Names for the features and parameters that `s` has none of yet.
fn names_in(s: &Session, proposal: &ProposedTimeline) -> Names {
    let free = |name: &str, taken: &dyn Fn(&str) -> bool| {
        let next = (2..).map(|n| format!("{name}_{n}"));
        std::iter::once(name.to_owned()).chain(next).find(|n| !taken(n)).unwrap_or_else(|| name.to_owned())
    };
    let sketch = if proposal.kind == TimelineKind::Turned { "Section" } else { "Profile" };
    // Neither a name of the design's nor one that another dimension here goes by.
    let taken = |own: &str, n: &str| s.doc.name_taken(n) || proposal.dimensions.iter().any(|d| d.id == n && d.id != own);
    let ids = proposal.dimensions.iter().map(|d| (d.id.clone(), free(&d.id, &|n| taken(&d.id, n))));
    let feature = |name: &str| free(name, &|n| s.doc.features.iter().any(|f| f.name == n));
    let bodies = s.model.state();
    let body = |name: &str| free(name, &|n| bodies.body(n).is_some());
    let others = proposal.plan.as_ref().map(|p| play::names(p, &feature, &body)).unwrap_or_default();
    Names { sketch: feature(sketch), parameters: ids.collect(), others }
}

/// The sketch and the feature in `made`, dimensioned by a parameter each; the new body's name.
fn build(
    made: &mut Session,
    shaped: &Shaped,
    source: &Source,
    proposal: &ProposedTimeline,
    names: &Names,
    failed: &mut Option<String>,
) -> Result<String> {
    for d in driving(proposal) {
        let kept = if d.kept { ", kept" } else { "" };
        let comment = format!("Measured {} mm on {}{kept}", d.measured, proposal.body);
        let value = format!("{} mm", d.value.unwrap_or(d.measured));
        made.execute("parameters.add", &json!({"name": names.of(&d.id), "expression": value, "comment": comment}))?;
    }
    if let Shaped::Steps(steps) = shaped {
        return steps.build(made, source, proposal, names, failed);
    }
    let plane = proposal.plane.as_ref().ok_or_else(|| bad(REBUILD, "the section has no plane"))?;
    let on = json!({"origin": plane.origin, "x_dir": plane.x_dir, "y_dir": plane.y_dir});
    made.execute("sketch.create", &json!({"name": names.sketch, "plane": on}))?;
    match shaped {
        Shaped::Turned(section) => build_turned(made, section, proposal, names),
        Shaped::Straight(straight) => straight.build(made, names),
        // Its own way, above.
        Shaped::Steps(_) => Err(bad(REBUILD, "a plan has no section")),
    }
}

fn build_turned(made: &mut Session, section: &HalfSection, proposal: &ProposedTimeline, names: &Names) -> Result<String> {
    let mut last = Value::Null;
    for (command, params) in turned_commands(section, &proposal.dimensions, names, None) {
        last = made.execute(&command, &params)?;
    }
    made_body(&last)
}

/// The commands that draw a section in its sketch and turn it, into `body` or the next free name.
fn turned_commands(section: &HalfSection, dimensions: &[ProposedDimension], names: &Names, body: Option<&str>) -> Vec<(String, Value)> {
    let mut out: Vec<(String, Value)> = Vec::new();
    let mut run = |command: &str, params: Value| out.push((command.to_owned(), params));
    let points: Vec<[f64; 2]> = section.drawn().into_iter().map(flat).collect();
    let lines: Vec<String> = (0..section.edges.len()).map(|k| format!("e{k}")).collect();
    run("sketch.line", json!({"points": points, "closed": true, "infer": false, "ids": lines}));
    for (line, edge) in lines.iter().zip(&section.edges) {
        let faces = match edge {
            Edge::Axis => {
                run("sketch.constraint.collinear", json!({"a": line, "b": "y"}));
                continue;
            }
            Edge::Land(k) => section.lands.get(*k).map(|l| &l.faces),
            Edge::Shoulder(k) => section.shoulders.get(*k).map(|s| &s.faces),
        };
        let land = matches!(edge, Edge::Land(_));
        let (way, from) = if land { ("sketch.constraint.vertical", "y") } else { ("sketch.constraint.horizontal", "x") };
        match dimensions.iter().find(|d| Some(&d.faces) == faces) {
            Some(d) => {
                run(way, json!({"line": line}));
                let name = names.of(&d.id);
                let value = if land { format!("{name} / 2") } else { name };
                run("sketch.dimension", json!({"entities": [from, line], "value": value}));
            }
            // The first end face lies on the sketch's x axis.
            None => run("sketch.constraint.collinear", json!({"a": line, "b": "x"})),
        }
    }
    run("sketch.finish", json!({}));
    let mut revolve = json!({"sketch": names.sketch, "axis": "y", "angle": "360 deg", "operation": "new"});
    if let Some(body) = body {
        revolve["body_name"] = json!(body);
    }
    run("solid.revolve", revolve);
    out
}

/// The one body a feature made.
fn made_body(reply: &Value) -> Result<String> {
    match reply["created_bodies"].as_array().map(Vec::as_slice) {
        Some([Value::String(name)]) => Ok(name.clone()),
        _ => Err(bad(REBUILD, "the feature did not make one body")),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cmd/timeline_rebuild_tests.rs"]
mod tests;
