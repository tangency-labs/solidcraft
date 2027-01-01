//! Plans of `cmd/timeline_rebuild.rs` (#37827), its own (`steps.rs`) and those given: made ready,
//! played in a design of their own, compared with the body face by face, and tried with other
//! values.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::shell::{Gauge, Place, Region, Shell};
use cad_geom::turned::{Axis, Face, Tolerance, Triangles};
use cad_values::{Plane, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::{FeatureKind, ModelBody};
use solidcraft_kernel::Body;

use super::steps::{self, Blank, MAX_STEPS};
use super::{EXACT, FACET_SAG, Made, Names, Source, cancelled, loops_of, shell_of, within, xyz};
use crate::params::bad;
use crate::schema::timeline_rebuild::{
    AxisCandidate, MeshLand, MeshSupport, MovedFaces, PlanDimension, PlanMeasure, PlanOrigin, PlanPlace, PlanSource, PlanStep, PlanUnresolved,
    ProposedDimension, ProposedTimeline, StepStatus, TimelineChoices, TimelinePlan, TimelineTrial, TriedDimension, TriedEdit, TriedEnvelope,
    UnresolvedFace, UnresolvedWhy, ValueStatus,
};
use crate::{EngineError, Result, Session};

/// What a trial's `keep` calls the box about the body.
pub(super) const ENVELOPE: &str = "envelope";
/// The most commands a plan may hold.
const MAX_COMMANDS: usize = 20_000;
/// The timeline folder the new features go in.
const FOLDER: &str = "Inferred reconstruction";

/// A plan, and the body it is for.
pub(super) struct Steps {
    /// The faces: the body's, or after [`Steps::again`] another's.
    pub shell: Shell,
    pub plan: TimelinePlan,
    pub tol: Tolerance,
    /// The body whose features are kept.
    pub onto: Option<String>,
    /// What the base feature is, where that is known.
    rest: Option<Body>,
}

/// What to read a body as features by.
pub(super) struct Asked<'a> {
    pub axis: Option<Axis>,
    pub drive: &'a [String],
    pub choices: TimelineChoices,
    pub partial: bool,
    pub onto: Option<&'a str>,
}

fn onto_shell(s: &Session, onto: Option<&str>, cmd: &str) -> Result<Option<Shell>> {
    let Some(name) = onto else { return Ok(None) };
    let state = s.world_state()?;
    let body = state.body(name).ok_or_else(|| bad(cmd, format!("`onto`: no body `{name}`")))?;
    if !body.is_closed() {
        return Err(bad(cmd, format!("`onto`: `{name}` is no solid")));
    }
    shell_of(&body.body, cmd).map(Some).map_err(|why| bad(cmd, format!("`onto`: {why}")))
}

/// The body read as features into `reply`, and the share of its area they account for.
pub(super) fn read(s: &Session, source: &Source, asked: Asked<'_>, reply: &mut ProposedTimeline, cmd: &str) -> Result<(Option<Steps>, f64)> {
    let Source { body, surfaces, shell, mesh, tol, .. } = source;
    let count = shell.faces.len();
    if let Some(f) = named(&asked.choices).find(|f| *f >= count) {
        return Err(bad(cmd, format!("`choices`: there is no face {f}, the body has {count}")));
    }
    let own = solidcraft_doc::map_plane(&body.source_transform, &Plane::XY).unwrap_or(Plane::XY);
    let onto = onto_shell(s, asked.onto, cmd)?;
    let by = steps::Asked { axis: asked.axis, drive: asked.drive, choices: &asked.choices, onto: onto.as_ref(), own: &own, name: &body.name };
    let peeled = steps::peel(surfaces, shell, *tol, &by, cmd)?;
    cancelled(cmd)?;
    let result = asked.onto.unwrap_or(&body.name).to_owned();
    let written = steps::written(shell, &peeled, &by, &result, *tol);
    reply.stocks.clone_from(&peeled.stocks);
    match &peeled.blank {
        Blank::Straight(straight) => straight.shown(reply),
        Blank::Turned(section) => super::section_shown(section, reply),
        Blank::Kept | Blank::Base => {}
    }
    reply.dimensions = written.dimensions;
    for d in reply.dimensions.iter_mut().filter(|d| d.value.is_some()) {
        d.value = Some(steps::rounded(d.kind, d.measured, tol));
    }
    reply.unresolved = peeled.left.iter().flat_map(|u| u.faces.iter()).map(|&f| unread(shell, f)).collect();
    let plan = TimelinePlan {
        version: 1,
        origin: PlanOrigin::Inferred,
        source: PlanSource { body: body.name.clone(), digest: reply.record.digest.clone() },
        result,
        dimensions: reply.dimensions.iter().filter(|d| d.drives).map(|d| planned(d, written.measures.get(&d.id))).collect(),
        steps: written.steps,
        unresolved: peeled.left.clone(),
        choices: asked.choices,
    };
    let base = matches!(peeled.blank, Blank::Base);
    let features = plan.steps.iter().filter(|s| s.status == StepStatus::Inferred).count();
    let steps = Steps { shell: shell.clone(), plan, tol: *tol, onto: asked.onto.map(str::to_owned), rest: Some(peeled.rest) };
    reply.mesh = mesh.as_ref().map(|m| steps.support(m, reply));
    let left = reply.unresolved.len();
    reply.why = if features == 0 {
        Some(match asked.onto {
            Some(name) if !base => format!("it is `{name}` already: there is nothing to add"),
            _ => "no blank, cut, hole, fillet, chamfer, draft, shell or rib was found in it".into(),
        })
    } else if let (true, Some(name)) = (base, asked.onto) {
        Some(format!("taking features off it does not lead to `{name}`: {left} of its {count} faces are left"))
    } else if base && !asked.partial {
        Some(format!("{left} of its {count} faces are not explained by features: `partial` keeps them as a base feature"))
    } else if reply.mesh.as_ref().is_some_and(|m| !m.enough) {
        Some("the mesh has too few sides on a round to say it is round, or none on a face fitted to it".into())
    } else {
        None
    };
    reply.ready = reply.why.is_none();
    let area = |of: &mut dyn Iterator<Item = &Face>| of.map(|f| f.area).sum::<f64>();
    let kept: BTreeSet<usize> = steps.plan.steps.iter().filter(|s| s.status == StepStatus::Base).flat_map(|s| s.faces.iter().copied()).collect();
    let (rest, all) = (area(&mut kept.iter().filter_map(|&f| shell.faces.get(f))), area(&mut shell.faces.iter()));
    Ok((Some(steps), if all > 0.0 { 1.0 - rest / all } else { 0.0 }))
}

/// The faces that `choices` names steps by.
fn named(choices: &TimelineChoices) -> impl Iterator<Item = usize> + '_ {
    let neutral = choices.neutral.iter().flatten().flat_map(|n| [n.face, n.at]);
    let ends = choices.ends.iter().flatten().map(|e| e.face);
    let ways = choices.directions.iter().flatten().map(|d| d.face);
    choices.leave.iter().chain(&choices.first).flatten().copied().chain(ends).chain(ways).chain(neutral)
}

fn unread(shell: &Shell, face: usize) -> UnresolvedFace {
    UnresolvedFace { face, why: UnresolvedWhy::Unread, covered: None, at: shell.faces.get(face).and_then(|f| f.rim.first()).map(|p| xyz(*p)) }
}

fn planned(d: &ProposedDimension, measure: Option<&PlanMeasure>) -> PlanDimension {
    let value = d.value.unwrap_or(d.measured);
    PlanDimension {
        id: d.id.clone(),
        kind: d.kind,
        measured_mm: d.measured,
        value_mm: value,
        status: ValueStatus::Nominal,
        measure: measure.cloned(),
    }
}

/// A plan given, for this body: what in it cannot be is refused, whatever else is wrong with it
/// shows when it is played.
pub(super) fn given(s: &Session, source: &Source, onto: Option<&str>, plan: TimelinePlan, reply: &mut ProposedTimeline, cmd: &str) -> Result<Steps> {
    let no = |why: String| bad(cmd, format!("`plan`: {why}"));
    if plan.version != 1 {
        return Err(no(format!("version {} is not known, only 1 is", plan.version)));
    }
    if plan.source.body != source.body.name {
        return Err(no(format!("it is for `{}`, not `{}`", plan.source.body, source.body.name)));
    }
    if plan.result.trim().is_empty() {
        return Err(no("`result` names no body".into()));
    }
    let commands: usize = plan.steps.iter().map(|s| s.commands.len()).sum();
    if plan.steps.is_empty() || plan.steps.len() > MAX_STEPS || commands > MAX_COMMANDS {
        return Err(no(format!("it has {} steps with {commands} commands: 1 to {MAX_STEPS} with up to {MAX_COMMANDS} are taken", plan.steps.len())));
    }
    let count = source.shell.faces.len();
    let mut ids = BTreeSet::new();
    for (k, step) in plan.steps.iter().enumerate() {
        if !ids.insert(step.id.as_str()) {
            return Err(no(format!("two steps are called `{}`", step.id)));
        }
        if let Some(f) = step.faces.iter().find(|f| **f >= count) {
            return Err(no(format!("`{}` names face {f}, the body has {count}", step.id)));
        }
        if step.status != StepStatus::Inferred && (k > 0 || !step.commands.is_empty()) {
            return Err(no(format!("`{}` is what the other steps go on: it comes first and has no commands", step.id)));
        }
        if (step.status == StepStatus::Read) != (onto.is_some() && k == 0) {
            return Err(no(format!("`{}`: features are kept from the design with `onto`, and only then", step.id)));
        }
        for c in &step.commands {
            allowed(&c.command, &c.params).map_err(|why| no(format!("`{}`: {why}", step.id)))?;
        }
    }
    let mut ids = BTreeSet::new();
    for d in &plan.dimensions {
        if !ids.insert(d.id.as_str()) || !d.measured_mm.is_finite() {
            return Err(no(format!("the dimension `{}` is there twice, or measures nothing", d.id)));
        }
        within(&d.id, d.kind, d.value_mm, cmd)?;
    }
    let of = |f: &usize| *f < count;
    reply.dimensions = plan
        .dimensions
        .iter()
        .map(|d| ProposedDimension {
            id: d.id.clone(),
            kind: d.kind,
            measured: d.measured_mm,
            value: Some(d.value_mm),
            drives: true,
            instead: None,
            kept: false,
            faces: d.measure.as_ref().map(|m| gauge(m).faces().into_iter().filter(of).collect()).unwrap_or_default(),
            edge: None,
            line: None,
            step: plan.steps.iter().find(|s| s.dimensions.contains(&d.id)).map(|s| s.id.clone()),
        })
        .collect();
    reply.unresolved = plan.unresolved.iter().flat_map(|u| u.faces.iter()).copied().filter(of).map(|f| unread(&source.shell, f)).collect();
    reply.ready = true;
    // Refused here rather than after everything else was made.
    onto_shell(s, onto, cmd)?;
    Ok(Steps { shell: source.shell.clone(), plan, tol: source.tol, onto: onto.map(str::to_owned), rest: None })
}

/// Whether a plan may hold a command: one that models, and neither reads nor writes a file.
fn allowed(command: &str, params: &Value) -> std::result::Result<(), String> {
    const AREAS: [&str; 3] = ["sketch.", "solid.", "construct."];
    const OUTSIDE: [&str; 5] = ["insert_", "export_", "paste", "options", "cancel"];
    const FILES: [&str; 4] = ["path", "file", "url", "data"];
    let spec = super::super::find_command(command).ok_or_else(|| format!("there is no command `{command}`"))?;
    // It ends a sketch, which is no step of its own to undo.
    if command == "sketch.finish" {
        return Ok(());
    }
    let models = AREAS.iter().any(|a| command.strip_prefix(a).is_some_and(|rest| !OUTSIDE.iter().any(|o| rest.starts_with(o))));
    if !models || !spec.undoable {
        return Err(format!("`{command}` is no command that models"));
    }
    let Some(params) = params.as_object() else { return Err(format!("`{command}` has no parameters")) };
    match FILES.iter().find(|f| params.contains_key(**f)) {
        Some(f) => Err(format!("`{command}` with `{f}` reaches outside the design")),
        None => Ok(()),
    }
}

/// `text` with every word that is a name in `new` changed to its new one.
fn renamed(text: &str, new: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let put = |word: &mut String, out: &mut String| {
        out.push_str(new.get(word.as_str()).unwrap_or(word));
        word.clear();
    };
    for c in text.chars() {
        if c.is_alphanumeric() || c == '_' {
            word.push(c);
        } else {
            put(&mut word, &mut out);
            out.push(c);
        }
    }
    put(&mut word, &mut out);
    out
}

impl Names {
    fn other(&self, name: &str) -> String {
        self.others.get(name).cloned().unwrap_or_else(|| name.to_owned())
    }

    /// Parameters of a command with the names used here.
    fn put(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => json!(self.others.get(s).cloned().unwrap_or_else(|| renamed(s, &self.parameters))),
            Value::Array(a) => a.iter().map(|v| self.put(v)).collect(),
            Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), self.put(v))).collect::<serde_json::Map<_, _>>().into(),
            other => other.clone(),
        }
    }
}

/// The names of a plan's sketches, features and bodies, each with the one that is free.
pub(super) fn names(plan: &TimelinePlan, feature: &dyn Fn(&str) -> String, body: &dyn Fn(&str) -> String) -> BTreeMap<String, String> {
    let given = |key: &'static str| plan.steps.iter().flat_map(|s| &s.commands).filter_map(move |c| c.params.get(key).and_then(Value::as_str));
    let mut out: BTreeMap<String, String> = given("name").map(|n| (n.to_owned(), feature(n))).collect();
    out.extend(given("body_name").map(|n| (n.to_owned(), body(n))));
    // One that is kept has its name already.
    if plan.steps.first().is_none_or(|s| s.status != StepStatus::Read) {
        out.insert(plan.result.clone(), body(&plan.result));
    }
    out.retain(|name, new| name != new);
    out
}

pub(super) fn gauge(m: &PlanMeasure) -> Gauge {
    let place = |p: PlanPlace| match p {
        PlanPlace::Face(face) => Place::Face { face, out: 0.0 },
        PlanPlace::Past(face) => Place::Face { face, out: 1.0 },
        PlanPlace::Before(face) => Place::Face { face, out: -1.0 },
        PlanPlace::Midway(faces) => Place::Midway(faces),
        PlanPlace::At(at) => Place::Fixed(at),
    };
    match *m {
        PlanMeasure::Diameter(f) => Gauge::Diameter(f),
        PlanMeasure::Radius(f) => Gauge::Radius(f),
        PlanMeasure::Between { from, to, along } => Gauge::Between { from: place(from), to: place(to), along: along.into() },
        PlanMeasure::Setback { bevel, on, other } => Gauge::Setback { bevel, on, other },
        PlanMeasure::Lean { face, on } => Gauge::Lean { face, on },
        PlanMeasure::Upright { ref of, ref at } => Gauge::Upright { of: Box::new(gauge(of)), at: at.clone() },
    }
}

impl Steps {
    /// The plan with the values of `dimensions`.
    pub(super) fn set(&mut self, dimensions: &[ProposedDimension]) {
        for own in &mut self.plan.dimensions {
            let Some(d) = dimensions.iter().find(|d| d.id == own.id) else { continue };
            let value = d.value.unwrap_or(d.measured);
            let same = |v: f64| (value - v).abs() <= 1e-9;
            own.value_mm = value;
            own.status = match () {
                () if d.kept || same(d.measured) => ValueStatus::Measured,
                () if same(steps::rounded(d.kind, d.measured, &self.tol)) => ValueStatus::Nominal,
                () => ValueStatus::User,
            };
        }
    }

    /// The same plan with the faces of what it made.
    pub(super) fn again(&self, body: &Body, faces: &[Face]) -> Steps {
        let shell = Shell { loops: loops_of(body, faces.len()), faces: faces.to_vec() };
        Steps { shell, plan: self.plan.clone(), tol: EXACT, onto: self.onto.clone(), rest: None }
    }

    /// `faces` of the body step by step, each with a dimension that holds one of them.
    pub(super) fn by_step(&self, faces: Vec<usize>) -> Vec<(Option<String>, Option<String>, Vec<usize>)> {
        let mut out: Vec<(Option<String>, Option<String>, Vec<usize>)> = Vec::new();
        for f in faces {
            let step = self.plan.steps.iter().rev().find(|s| s.faces.contains(&f));
            let id = step.map(|s| s.id.clone());
            match out.iter_mut().find(|(s, ..)| *s == id) {
                Some((.., own)) => own.push(f),
                None => out.push((id, step.and_then(|s| self.holder(&s.dimensions, f)), vec![f])),
            }
        }
        out
    }

    /// Of `dimensions` the one that measures `f`, else the first.
    fn holder(&self, dimensions: &[String], f: usize) -> Option<String> {
        let measures = |id: &&String| {
            let d = self.plan.dimensions.iter().find(|d| d.id == **id);
            d.and_then(|d| d.measure.as_ref()).is_some_and(|m| gauge(m).faces().contains(&f))
        };
        dimensions.iter().find(measures).or(dimensions.first()).cloned()
    }

    /// How far inside its rounds a mesh's facets lie.
    pub(super) fn sag(&self, mesh: &Triangles) -> f64 {
        self.shell.regions(mesh, self.tol.length).iter().map(|r| r.sag).fold(0.0, f64::max)
    }

    /// How well a mesh shows each round.
    fn support(&self, mesh: &Triangles, reply: &ProposedTimeline) -> MeshSupport {
        let regions = self.shell.regions(mesh, self.tol.length);
        let mut enough = regions.iter().map(Region::count).sum::<usize>() == mesh.count();
        let mut lands = Vec::new();
        for (f, r) in regions.iter().enumerate() {
            enough &= r.count() > 0;
            let Some(radius) = self.shell.measure(&Gauge::Radius(f), &self.tol) else { continue };
            enough &= r.sag <= FACET_SAG * radius + self.tol.length;
            let dimension = reply.dimensions.iter().find(|d| d.faces.contains(&f)).map(|d| d.id.clone()).unwrap_or_default();
            lands.push(MeshLand { dimension, directions: r.count(), largest_gap_deg: r.widest(radius).to_degrees(), rms_mm: r.rms, max_mm: r.most });
        }
        MeshSupport { triangle_count: mesh.count(), lands, cuts: Vec::new(), enough }
    }

    /// What every dimension comes to on `after`, whose faces `names` gives by those of `now`.
    pub(super) fn measured_in(
        &self,
        now: &Steps,
        after: &Steps,
        names: Option<&dyn Fn(usize) -> Option<usize>>,
        dimensions: &[ProposedDimension],
    ) -> Vec<(String, f64)> {
        let to = |f: usize| {
            let own = now.shell.holder(&self.shell, f, &self.near())?;
            names.map_or(Some(own), |n| n(own))
        };
        let one = |d: &ProposedDimension| {
            let m = self.plan.dimensions.iter().find(|p| p.id == d.id)?.measure.as_ref()?;
            Some((d.id.clone(), after.shell.measure(&gauge(m).renumbered(&to)?, &after.tol)?))
        };
        dimensions.iter().filter_map(one).collect()
    }

    /// The edges of each step's faces on `now`, what was made of them.
    pub(super) fn regions(&self, now: &Steps) -> BTreeMap<String, Vec<Vec<Vec3>>> {
        let near = self.near();
        let there = |f: &usize| now.shell.holder(&self.shell, *f, &near);
        let edges = |faces: &[usize]| {
            let own: BTreeSet<usize> = faces.iter().filter_map(there).collect();
            let steps = own.iter().filter_map(|&f| now.shell.loops.get(f)).flatten().flatten();
            steps.map(|s| s.points.clone()).collect()
        };
        self.plan.steps.iter().map(|s| (s.id.clone(), edges(&s.faces))).collect()
    }

    fn near(&self) -> Tolerance {
        Tolerance { length: self.tol.length + EXACT.length, ..self.tol }
    }

    /// What comes of an edit made on `copy`.
    pub(super) fn tried(&self, now: &Steps, made: &Made, copy: &Session, trial: &TimelineTrial, mut out: TriedEdit) -> Result<TriedEdit> {
        let cmd = super::CHECK;
        let fails = |f: u64| copy.model.result(f).is_some_and(|r| r.error.is_some());
        out.failed = copy.doc.features.iter().filter(|f| fails(f.id)).map(|f| f.name.clone()).collect();
        let state = copy.world_state()?;
        let after = state.body(&made.body).and_then(|b| Some((b, shell_of(&b.body, cmd).ok()?)));
        cancelled(cmd)?;
        let Some((body, shell)) = after else { return Ok(TriedEdit { why: Some("the edit leaves no such part".into()), ..out }) };
        let found: BTreeMap<String, usize> = solidcraft_doc::naming::face_names(body).iter().enumerate().map(|(i, n)| (n.clone(), i)).collect();
        // An edit can part a face: then its first piece stands for it.
        let names = |f: usize| {
            let name = made.faces.get(f)?;
            let piece = format!("{name}#");
            found.get(name).or_else(|| found.range(piece.clone()..).next().filter(|(n, _)| n.starts_with(&piece)).map(|(_, f)| f)).copied()
        };
        let after = Steps { shell, plan: self.plan.clone(), tol: EXACT, onto: None, rest: None };
        let keep = trial.keep.as_deref().unwrap_or_default();
        let values: BTreeMap<String, f64> = self.measured_in(now, &after, Some(&names), &made.dimensions).into_iter().collect();
        for d in made.dimensions.iter().filter(|d| d.drives) {
            let before = d.value.unwrap_or(d.measured);
            let measure = values.get(&d.id).copied();
            let gauged = self.plan.dimensions.iter().any(|p| p.id == d.id && p.measure.is_some());
            if keep.contains(&d.id) && measure.map_or(gauged, |v| (v - before).abs() > EXACT.length) {
                out.broken.push(d.id.clone());
            }
            let says = trial.set.get(&d.id).filter(|says| measure.is_some_and(|v| (v - **says).abs() > EXACT.length));
            if let (Some(says), Some(now)) = (says, measure) {
                let (id, (unit, _)) = (&d.id, super::unit(d.kind));
                let why = format!("the edit cannot be made: with `{id}` at {says} {unit} the part would measure {now:.6} {unit} there");
                return Ok(TriedEdit { set: out.set, why: Some(why), ..TriedEdit::default() });
            }
            if let Some(after) = measure {
                out.dimensions.push(TriedDimension { id: d.id.clone(), before, after });
            }
        }
        let near = self.near();
        let (mut moved, mut gone) = (Vec::new(), Vec::new());
        for f in 0..self.shell.faces.len() {
            match now.shell.holder(&self.shell, f, &near).and_then(names) {
                None => gone.push(f),
                Some(g) if !after.shell.shape(g).same_as(&self.shell.shape(f), &near) => moved.push(f),
                Some(_) => {}
            }
        }
        let listed = |faces| self.by_step(faces).into_iter().map(|(step, dimension, faces)| MovedFaces { faces, dimension, step, line: Vec::new() });
        (out.moved, out.gone) = (listed(moved).collect(), listed(gone).collect());
        let corners = |s: &Shell| s.bounds().map(|b| b.map(xyz));
        if let (Some(before), Some(after)) = (corners(&now.shell), corners(&after.shell)) {
            let apart = before.iter().flatten().zip(after.iter().flatten()).any(|(a, b)| (a - b).abs() > 10.0 * EXACT.length);
            if apart && keep.iter().any(|k| k == ENVELOPE) {
                out.broken.push(ENVELOPE.into());
            }
            out.envelope = Some(TriedEnvelope { before, after });
        }
        let volume = |s: &Session| s.world_state().ok().and_then(|w| solidcraft_kernel::measure(&w.body(&made.body)?.body).ok()).map(|m| m.volume);
        out.volume_mm3 = volume(&made.session).zip(volume(copy)).map(|(a, b)| [a, b]);
        Ok(out)
    }

    /// The design as it is without the body, for its steps to go on with.
    pub(super) fn kept(&self, s: &Session, source: &ModelBody, cmd: &str) -> Result<Session> {
        let onto = self.onto.as_deref().unwrap_or_default();
        let mut copy = s.scratch();
        let feature = copy.doc.feature(source.feature).map(|f| f.name.clone()).ok_or_else(|| bad(cmd, "the body has no feature"))?;
        copy.execute("timeline.delete", &json!({"feature": feature}))?;
        let state = copy.world_state()?;
        if state.body(onto).is_none() {
            return Err(bad(cmd, format!("`onto`: `{onto}` is made from `{}`: there is nothing to keep", source.name)));
        }
        Ok(copy)
    }

    /// Plays it in `made`; the body's name. Where a step cannot be made `failed` names it.
    pub(super) fn build(
        &self,
        made: &mut Session,
        source: &Source,
        proposal: &ProposedTimeline,
        names: &Names,
        failed: &mut Option<String>,
    ) -> Result<String> {
        let cmd = super::REBUILD;
        let body = names.other(&self.plan.result);
        let old: BTreeSet<u64> = made.doc.features.iter().map(|f| f.id).collect();
        let bodies = made.model.state().bodies.len();
        for step in &self.plan.steps {
            cancelled(cmd)?;
            let mut one = || -> Result<()> {
                if step.status == StepStatus::Base {
                    let others: Vec<&PlanStep> = self.plan.steps.iter().filter(|s| s.id != step.id).collect();
                    let rest = match &self.rest {
                        Some(rest) => rest.clone(),
                        None => steps::without(&source.surfaces, &self.shell, &others, self.tol, cmd)?,
                    };
                    return base_feature(made, &rest, &body, &source.body, cmd);
                }
                for c in &step.commands {
                    made.execute(&c.command, &names.put(&c.params))?;
                }
                Ok(())
            };
            if let Err(e) = one() {
                if matches!(e, EngineError::Cancelled(_)) {
                    return Err(e);
                }
                *failed = Some(step.id.clone());
                return Err(bad(cmd, format!("`{}`: {e}", step.label)));
            }
        }
        if made.active_sketch.is_some() {
            return Err(bad(cmd, "the steps leave a sketch open"));
        }
        let state = made.model.state();
        let own = usize::from(self.onto.is_none());
        if state.body(&body).is_none() || state.bodies.len() != bodies + own {
            return Err(bad(cmd, format!("the steps do not make one body `{body}`")));
        }
        drop(state);
        let new: Vec<u64> = made.doc.features.iter().map(|f| f.id).filter(|id| !old.contains(id)).collect();
        made.execute("timeline.group", &json!({"name": FOLDER, "features": new}))?;
        made.execute("design_notes.add", &json!({"text": self.note(proposal), "features": new}))?;
        Ok(body)
    }

    /// What the new design says about where it is from: that nobody takes it for the part's own
    /// history.
    fn note(&self, proposal: &ProposedTimeline) -> String {
        let r = &proposal.record;
        let mut out = format!("Worked out from the shape of `{}` in {}", proposal.body, r.design);
        let mut say = |s: String| out.push_str(&s);
        if let Some(file) = &r.file {
            say(format!(", imported from {file}"));
        }
        if !r.occurrence.is_empty() {
            say(format!(", placed in {}", r.occurrence.join(" / ")));
        }
        say(format!(". It is not how the part was made. Units {}, faces {} ({}).", r.units, self.shell.faces.len(), r.digest));
        let chosen = serde_json::to_string(&self.plan.choices).unwrap_or_default();
        if self.plan.choices != TimelineChoices::default() {
            say(format!("\nChosen otherwise than proposed: {chosen}."));
        }
        for s in self.plan.steps.iter().filter(|s| s.status != StepStatus::Inferred) {
            let what = if s.status == StepStatus::Base { "kept as they are, without features" } else { "kept with the features they had" };
            say(format!("\n{}: {} faces {what}.", s.label, s.faces.len()));
        }
        for PlanUnresolved { faces, reason } in &self.plan.unresolved {
            let some: Vec<String> = faces.iter().take(40).map(ToString::to_string).collect();
            let more = if faces.len() > some.len() { " and more" } else { "" };
            say(format!("\nNot read: faces {}{more}: {reason}.", some.join(", ")));
        }
        out.chars().take(4_000).collect()
    }
}

/// `rest` as a feature without history, named `name`.
fn base_feature(made: &mut Session, rest: &Body, name: &str, source: &ModelBody, cmd: &str) -> Result<()> {
    let list = [solidcraft_kernel::ExportBody { name: name.to_owned(), body: rest, color: source.body.color() }];
    let header = solidcraft_kernel::StepHeader { organization: "SolidCraft".into(), ..Default::default() };
    let step = solidcraft_kernel::step_export_bodies(&list, &header)?;
    let read = solidcraft_kernel::step_import_shared(&step)?;
    let in_file: Vec<String> = read.bodies.iter().map(|b| b.name.clone()).collect();
    let kind = FeatureKind::Import {
        file: format!("{} (base)", source.name),
        step: step.into(),
        components: Vec::new(),
        skip: Vec::new(),
        records: None,
        body_index: None,
    };
    let component = made.active_component;
    let id = made.doc_mut().add_feature(kind, None)?;
    if let Some(f) = made.doc_mut().feature_mut(id) {
        f.name = "Base feature".into();
        f.component = component;
        f.body_names = in_file;
    }
    made.refresh();
    if let Some(error) = made.model.result(id).and_then(|r| r.error.as_ref()) {
        return Err(bad(cmd, format!("the base feature could not be made: {error}")));
    }
    Ok(())
}

/// A blank's direction as the reply names it.
pub(super) fn along(origin: Vec3, dir: Vec3, share: f64, ends: [Vec3; 2]) -> AxisCandidate {
    AxisCandidate { origin: xyz(origin), dir: xyz(dir), share, ends: Some(ends.map(xyz)), faces: Vec::new() }
}
