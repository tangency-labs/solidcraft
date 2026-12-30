//! An imported body rebuilt as ordinary features (#37828): `inspect.propose_timeline` reads a
//! turned part's axis, half-section and dimensions from its faces, `inspect.check_timeline`
//! compares what they rebuild with the body, and `import.rebuild_timeline` makes the new design.
//!
//! An exact body is read from its own surfaces, a mesh from the surfaces Convert Mesh's Reconstruct
//! fits to it, which its triangles must then support all the way round. What to make of the faces
//! is [`cad_geom::turned`]'s. The new design is made by commands, in a session of its own, and
//! given out only when it matches: the design the body is in is never changed.

use cad_geom::turned::{self, Axis, Edge, Face, HalfSection, Only, Shape, Size, Suggested, Tolerance, Triangles, Why};
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::{Document, ModelBody};
use solidcraft_kernel::{Body, FaceSurface};

use super::CommandSpec;
use super::compare::caller_cancelled;
use crate::params::bad;
use crate::schema::timeline_rebuild::{
    AxisCandidate, CheckedTimeline, ComparedBody, DimensionKind, FaceDiffers, MeshCut, MeshLand, MeshSupport, ProposeTimelineParams,
    ProposedDimension, ProposedTimeline, RebuildTimelineParams, RebuiltTimeline, SectionPlane, TimelineAxis, TimelineKind, TimelineMatch,
    TimelineSource, UnresolvedFace, UnresolvedWhy,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Sel, Session};

const PROPOSE: &str = "inspect.propose_timeline";
const CHECK: &str = "inspect.check_timeline";
const REBUILD: &str = "import.rebuild_timeline";

const PROPOSE_CONTRACT: TypedContract<ProposeTimelineParams> = TypedContract::new();
const CHECK_CONTRACT: TypedContract<ProposeTimelineParams> = TypedContract::new();
const REBUILD_CONTRACT: TypedContract<RebuildTimelineParams> = TypedContract::new();

/// The most faces a body may have: a turned part has a few dozen.
const MAX_FACES: usize = 2_000;
/// The half-planes a mesh is cut by.
const CUTS: usize = 24;
/// How far inside a round the middle of a facet lies at the widest angle that is enough
/// ([`turned::Support::enough`]), as a share of the radius: 1 − cos 15°.
const FACET_SAG: f64 = 0.035;

const SOURCE_PARAMS: &str = "body?: name (default: the selected body, or the design's only one); kinds?: [\"turned\"]; faces?: [[x, y, z]…] points on coaxial \
     faces that say which axis is meant; axis?: X | Y | Z | a construction axis's name | {origin, dir} | {edge: [x, y, z]} | {face: [x, y, z]}, used \
     instead of the one suggested; tolerance?: mm, 0.0001 to 1 (default 0.01, for a mesh 0.05); values?: {dimension id: mm}; keep?: [dimension ids] to \
     leave exactly as measured";

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("inspect.propose_timeline", "Propose Timeline", crate::checked!("inspect.propose_timeline", propose))
        .icon("revolve")
        .noundo()
        .read_only()
        .contract(&PROPOSE_CONTRACT)
        .output(output_schema_for::<ProposedTimeline>)
        .params(SOURCE_PARAMS),
    CommandSpec::new("inspect.check_timeline", "Check Timeline", crate::checked!("inspect.check_timeline", check))
        .icon("revolve")
        .noundo()
        .read_only()
        .contract(&CHECK_CONTRACT)
        .output(output_schema_for::<CheckedTimeline>)
        .params(SOURCE_PARAMS),
    CommandSpec::new("import.rebuild_timeline", "Rebuild as Timeline", crate::checked!("import.rebuild_timeline", rebuild))
        .icon("revolve")
        .noundo()
        .contract(&REBUILD_CONTRACT)
        .output(output_schema_for::<RebuiltTimeline>)
        .params(
            "path?: where to save the new design (required without a window; with one, left out, it opens in a tab of its own); overwrite?: bool; \
             body?, kinds?, faces?, axis?, tolerance?, values?, keep?: as for inspect.propose_timeline",
        ),
];

fn cancelled(cmd: &str) -> Result<()> {
    if caller_cancelled() { Err(EngineError::Cancelled(cmd.into())) } else { Ok(()) }
}

/// The body to rebuild, read into faces.
struct Source {
    body: ModelBody,
    faces: Vec<Face>,
    /// A mesh body's own triangles.
    mesh: Option<Triangles>,
    tol: Tolerance,
}

/// A proposal, with what it was made from.
struct Plan {
    source: Source,
    section: Option<HalfSection>,
    reply: ProposedTimeline,
}

fn propose(s: &mut Session, p: &Value) -> Result<Value> {
    let plan = plan(s, crate::schema::check::read(PROPOSE, p)?, PROPOSE)?;
    serde_json::to_value(plan.reply).map_err(|e| bad(PROPOSE, e.to_string()))
}

fn check(s: &mut Session, p: &Value) -> Result<Value> {
    let plan = plan(s, crate::schema::check::read(CHECK, p)?, CHECK)?;
    let (_, checked) = checked(s, plan, CHECK)?;
    serde_json::to_value(checked).map_err(|e| bad(CHECK, e.to_string()))
}

fn rebuild(s: &mut Session, p: &Value) -> Result<Value> {
    let (path, overwrite) = (p.get("path").and_then(Value::as_str), p.get("overwrite").and_then(Value::as_bool));
    let Some(path) = path.filter(|p| !p.trim().is_empty()) else {
        return Err(bad(REBUILD, "give `path`, a file for the new design: only the desktop window can open it in a tab instead"));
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
    let (made, check) = prepared(s, p)?;
    let why = check.why.clone().unwrap_or_else(|| "the result does not match the body".into());
    made.map(|(made, body)| {
        let parameters = check.proposal.dimensions.iter().map(|d| d.id.clone()).collect();
        (made, RebuiltTimeline { path: None, body, parameters, check: check.clone() })
    })
    .ok_or_else(|| bad(REBUILD, format!("`{}` was not rebuilt: {why}", check.proposal.body)))
}

/// What comes of `import.rebuild_timeline` with `p`: the comparison, and, where it matches, the new
/// design with its body's name. For a window that shows the first before it takes the second.
///
/// # Errors
/// A body or parameter the command refuses.
pub fn prepared(s: &Session, p: &Value) -> Result<(Option<(Session, String)>, CheckedTimeline)> {
    let given: RebuildTimelineParams = crate::schema::check::read(REBUILD, p)?;
    let RebuildTimelineParams { path: _, overwrite: _, body, kinds, faces, axis, tolerance, values, keep } = given;
    let plan = plan(s, ProposeTimelineParams { body, kinds, faces, axis, tolerance, values, keep }, REBUILD)?;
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
    let (faces, tol) = match &mesh {
        // A fitted axis and area are as near as the fit.
        Some(mesh) => {
            let length = tolerance.unwrap_or(0.05);
            let (corners, sides) = mesh.parts();
            let fitted = solidcraft_doc::reconstruct_mesh(corners, sides, length);
            cancelled(cmd)?;
            let fitted = fitted.map_err(|e| refused(format!("no surfaces could be fitted to the mesh: {e}")))?;
            (faces_of(&fitted, cmd).map_err(refused)?, Tolerance { length, angle: 1e-3, area: 1e-2 })
        }
        None if body.is_closed() => {
            let tol = Tolerance { length: tolerance.unwrap_or(0.01), angle: 1e-6, area: 1e-5 };
            (faces_of(&body.body, cmd).map_err(refused)?, tol)
        }
        None => return Err(refused("only a solid or a mesh can be rebuilt".into())),
    };
    cancelled(cmd)?;
    Ok(Source { body, faces, mesh, tol })
}

/// Each face of `body` as [`turned`] takes it.
fn faces_of(body: &Body, cmd: &str) -> std::result::Result<Vec<Face>, String> {
    let query = solidcraft_kernel::query::Query::of(body);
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
                    rim.extend(query.edge_points(e as usize, 0.01).unwrap_or_default().into_iter().map(|(_, p)| p));
                }
            }
        }
        let shape = match solidcraft_kernel::face_surface(body, f) {
            Some(FaceSurface::Plane { normal, point }) => Shape::Plane { point, normal: normal.into() },
            Some(FaceSurface::Cylinder { origin, axis, radius }) => rim
                .first()
                .and_then(|at| body.face_normal_at(f, *at).ok().flatten().map(|n| Shape::cylinder(origin, axis.into(), radius, *at, n)))
                .unwrap_or(Shape::Other),
            _ => Shape::Other,
        };
        // A face that cannot be measured covers nothing, so it is never taken for a whole ring.
        let area = body.face_area(f).ok().flatten().unwrap_or(0.0);
        faces.push(Face { shape, area, rim });
    }
    Ok(faces)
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

fn candidate(of: &[Face], s: &Suggested) -> AxisCandidate {
    let mut faces = [s.cylinders.as_slice(), s.planes.as_slice()].concat();
    faces.sort_unstable();
    AxisCandidate { origin: xyz(s.axis.origin), dir: xyz(s.axis.direction), share: s.share, ends: turned::stretch(of, s).map(|e| e.map(xyz)), faces }
}

fn plan(s: &Session, p: ProposeTimelineParams, cmd: &str) -> Result<Plan> {
    if p.kinds.as_ref().is_some_and(Vec::is_empty) {
        return Err(bad(cmd, "`kinds` names nothing to look for: give [\"turned\"]"));
    }
    let explicit = p.axis.as_ref().map(|a| axis_given(s, a, cmd)).transpose()?;
    let source = read(s, p.body, p.tolerance, cmd)?;
    let Source { faces, tol, mesh, body } = &source;
    let suggested = turned::suggest_axes(faces, tol);
    let picked: Vec<Vec3> = p.faces.unwrap_or_default().into_iter().map(|p| p.0).collect();
    let sag = if mesh.is_some() { FACET_SAG } else { 0.0 };
    let axis = match explicit {
        Some(axis) => Some(turned::evidence(faces, axis, tol)),
        None => suggested.iter().find(|a| turned::holds_points(faces, a, &picked, tol.length, sag)).cloned(),
    };
    let mut reply = ProposedTimeline {
        body: body.name.clone(),
        kind: TimelineKind::Turned,
        source: if mesh.is_some() { TimelineSource::Mesh } else { TimelineSource::Exact },
        ready: false,
        why: None,
        tolerance: tol.length,
        axes: suggested.iter().map(|a| candidate(faces, a)).collect(),
        axis: axis.as_ref().map(|a| candidate(faces, a)),
        plane: None,
        section: Vec::new(),
        dimensions: Vec::new(),
        unresolved: Vec::new(),
        mesh: None,
    };
    let Some(axis) = axis else {
        reply.why = Some(if suggested.is_empty() {
            match mesh {
                Some(_) => "no cylinder could be fitted to its triangles: it is not turned, or has too few sides".into(),
                None => "it has no cylindrical face to suggest an axis".into(),
            }
        } else {
            "the faces picked are not all about one axis".into()
        });
        return Ok(Plan { source, section: None, reply });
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
            return Ok(Plan { source, section: None, reply });
        }
    };
    reply.unresolved = unresolved(faces, &section.unresolved);
    reply.section = section.drawn().iter().map(|p| [p.x, p.y]).collect();
    reply.plane = section.plane().map(|f| SectionPlane { origin: xyz(f.origin), x_dir: xyz(f.x), y_dir: xyz(f.y) });
    reply.dimensions = dimensions(&section, tol.length);
    set_values(&mut reply.dimensions, p.values.unwrap_or_default(), &p.keep.unwrap_or_default(), cmd)?;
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
    Ok(Plan { source, section: Some(section), reply })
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
            let value = turned::nominal(d.measured, tol);
            ProposedDimension { id: String::new(), kind, measured: d.measured, value, kept: false, faces, edge: edge(d.edge) }
        })
        .collect();
    let along = |d: &ProposedDimension| d.edge[0][1].min(d.edge[1][1]);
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
            DimensionKind::Length if n == 1 => "total_length".into(),
            DimensionKind::Length => format!("total_length_{n}"),
        };
    }
    out
}

fn set_values(dimensions: &mut [ProposedDimension], values: std::collections::BTreeMap<String, f64>, keep: &[String], cmd: &str) -> Result<()> {
    let unknown = |id: &str| bad(cmd, format!("no dimension `{id}` (inspect.propose_timeline lists them)"));
    for id in keep {
        let d = dimensions.iter_mut().find(|d| d.id == *id).ok_or_else(|| unknown(id))?;
        d.kept = true;
        d.value = d.measured;
    }
    for (id, value) in values {
        let d = dimensions.iter_mut().find(|d| d.id == id).ok_or_else(|| unknown(&id))?;
        if d.kept {
            return Err(bad(cmd, format!("`{id}` is in both `keep` and `values`")));
        }
        if !(value > 0.0 && value < 1e6) {
            return Err(bad(cmd, format!("`values`: `{id}` must be more than 0 and less than 1000000 mm")));
        }
        d.value = value;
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
        .map(|c| MeshCut { angle_deg: c.angle.to_degrees(), max_off_mm: c.off.is_finite().then_some(c.off), covered: c.covered })
        .collect();
    MeshSupport { triangle_count: mesh.count(), lands, cuts, enough: support.iter().all(turned::Support::enough) }
}

/// The new design with its body's name, and what came of comparing the two; no design where there
/// was nothing to compare.
fn checked(s: &Session, plan: Plan, cmd: &str) -> Result<(Option<(Session, String)>, CheckedTimeline)> {
    let Plan { source, section, reply: proposal } = plan;
    let mut out = CheckedTimeline {
        status: TimelineMatch::NotChecked,
        why: proposal.why.clone(),
        faces_checked: 0,
        differs: Vec::new(),
        max_mm: None,
        allowed_mm: None,
        source_volume_mm3: None,
        rebuilt_volume_mm3: None,
        proposal,
    };
    let Some(section) = section.filter(|_| out.proposal.ready) else { return Ok((None, out)) };
    let (made, name) = match build(s, &section, &out.proposal) {
        Ok(made) => made,
        Err(EngineError::Cancelled(_)) => return Err(EngineError::Cancelled(cmd.into())),
        Err(e) => {
            out.why = Some(format!("its section could not be rebuilt: {e}"));
            return Ok((None, out));
        }
    };
    cancelled(cmd)?;
    let state = made.world_state()?;
    let body = state.body(&name).ok_or_else(|| bad(cmd, "the rebuilt design has no body"))?;
    let faces = faces_of(&body.body, cmd).map_err(|why| bad(cmd, why))?;
    cancelled(cmd)?;
    // Built exactly, but set beside surfaces that may be fitted.
    let tol = Tolerance { length: 1e-6, angle: 1e-6, area: 1e-5 };
    let near = source.tol.length + tol.length;
    match turned::half_section(&faces, section.axis, &tol) {
        Ok(again) => {
            out.faces_checked = source.faces.len();
            let held = |of: &HalfSection, e: Edge| match e {
                Edge::Land(k) => of.lands.get(k).map(|l| l.faces.clone()),
                Edge::Shoulder(k) => of.shoulders.get(k).map(|s| s.faces.clone()),
                Edge::Axis => None,
            };
            for (side, edge) in section.unmatched(&again, near) {
                let (of, from) = if side == Only::First { (ComparedBody::Source, &section) } else { (ComparedBody::Rebuilt, &again) };
                let faces = held(from, edge).unwrap_or_default();
                let dimension = (side == Only::First).then(|| out.proposal.dimensions.iter().find(|d| d.faces == faces).map(|d| d.id.clone()));
                out.differs.push(FaceDiffers { of, faces, dimension: dimension.flatten() });
            }
        }
        Err(_) => {
            out.why = Some("the rebuilt body has no section to compare".into());
            return Ok((Some((made, name)), out));
        }
    }
    // A mesh's facets lie inside the round between their corners.
    let sag = source.mesh.as_ref().map_or(0.0, |m| {
        let of = |s: &turned::Support| section.lands.get(s.land).map_or(0.0, |l| s.sag(l.radius));
        turned::support(&section, &m.corners, source.tol.length).iter().map(of).fold(0.0, f64::max)
    });
    let allowed = near + sag;
    let (same, most) = super::compare::agree(cmd, &source.body, body, allowed)?;
    out.max_mm = Some(most);
    out.allowed_mm = Some(allowed);
    out.source_volume_mm3 = solidcraft_kernel::measure(&source.body.body).ok().map(|m| m.volume);
    out.rebuilt_volume_mm3 = solidcraft_kernel::measure(&body.body).ok().map(|m| m.volume);
    out.status = if same && out.differs.is_empty() { TimelineMatch::Matches } else { TimelineMatch::Differs };
    if out.status == TimelineMatch::Differs {
        let held: std::collections::BTreeSet<&str> = out.differs.iter().filter_map(|d| d.dimension.as_deref()).collect();
        let held = if held.is_empty() { String::new() } else { format!(" ({})", held.into_iter().collect::<Vec<_>>().join(", ")) };
        out.why = Some(format!("the result is up to {most:.3} mm from the body, more than {allowed:.3} mm{held}"));
    }
    Ok((Some((made, name)), out))
}

/// A new design with the section drawn, dimensioned by a parameter each, and turned.
fn build(s: &Session, section: &HalfSection, proposal: &ProposedTimeline) -> Result<(Session, String)> {
    let mut doc = Document::new(&format!("{} rebuilt", proposal.body));
    doc.units.clone_from(&s.doc.units);
    let mut made = Session::new(doc);
    made.user_named = true;
    for d in &proposal.dimensions {
        let kept = if d.kept { ", kept" } else { "" };
        let comment = format!("Measured {} mm on {}{kept}", d.measured, proposal.body);
        made.execute("parameters.add", &json!({"name": d.id, "expression": format!("{} mm", d.value), "comment": comment}))?;
    }
    let plane = proposal.plane.as_ref().ok_or_else(|| bad(REBUILD, "the section has no plane"))?;
    let on = json!({"origin": plane.origin, "x_dir": plane.x_dir, "y_dir": plane.y_dir});
    made.execute("sketch.create", &json!({"name": "Section", "plane": on}))?;
    let drawn = made.execute("sketch.line", &json!({"points": proposal.section, "closed": true, "infer": false}))?;
    let lines: Vec<&str> = drawn["curves"].as_array().map(|c| c.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    if lines.len() != section.edges.len() {
        return Err(bad(REBUILD, "the section could not be drawn"));
    }
    for (line, edge) in lines.iter().zip(&section.edges) {
        let faces = match edge {
            Edge::Axis => {
                made.execute("sketch.constraint.collinear", &json!({"a": line, "b": "y"}))?;
                continue;
            }
            Edge::Land(k) => section.lands.get(*k).map(|l| &l.faces),
            Edge::Shoulder(k) => section.shoulders.get(*k).map(|s| &s.faces),
        };
        let land = matches!(edge, Edge::Land(_));
        let (way, from) = if land { ("sketch.constraint.vertical", "y") } else { ("sketch.constraint.horizontal", "x") };
        match proposal.dimensions.iter().find(|d| Some(&d.faces) == faces) {
            Some(d) => {
                made.execute(way, &json!({"line": line}))?;
                let value = if land { format!("{} / 2", d.id) } else { d.id.clone() };
                made.execute("sketch.dimension", &json!({"entities": [from, line], "value": value}))?;
            }
            // The first end face lies on the sketch's x axis.
            None => {
                made.execute("sketch.constraint.collinear", &json!({"a": line, "b": "x"}))?;
            }
        }
    }
    made.execute("sketch.finish", &json!({}))?;
    made.execute("solid.revolve", &json!({"sketch": "Section", "axis": "y", "angle": "360 deg", "operation": "new"}))?;
    let state = made.world_state()?;
    let name = state.bodies.first().map(|b| b.name.clone()).ok_or_else(|| bad(REBUILD, "the Revolve made no body"))?;
    Ok((made, name))
}

#[cfg(test)]
#[path = "../../tests/unit/cmd/timeline_rebuild_tests.rs"]
mod tests;
