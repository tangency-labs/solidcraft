//! Twin Readiness (`inspect.twin_readiness`, #24250): whether an assembly holds what a simulator
//! or a digital twin needs of it, per assembly level and overall. A read-only report that
//! reuses what the design already knows:
//!
//! - mass: `assembly.mass_properties` (each body's material, whether it is closed, what it
//!   weighs) and a component's physical override;
//! - motion: the unsuppressed joints and rigid groups (`doc.joints_with_rigid_groups`, which the
//!   mass groups use), each joint's limits (`joint.limits`) and dynamics (`joint.dynamics`), and
//!   the motion links (`joint.motion_link` and the gear, rack, screw and cam commands);
//! - links: the digest a link kept of its file against the file's now (what `component.links`
//!   calls `changed`), read through the same folder-scope helpers as every linked file, and the
//!   linked design's own joints.
//!
//! An assembly level is a component with parts placed in it, or the design itself. Occurrences
//! and joints are judged at the level they sit in; a body at the level of the occurrence that
//! places it. The work is bounded: caps on occurrences and on distinct linked files read, and a
//! cap that is reached is listed in `caps`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_doc::joints::{Joint, JointKind, MAX_JOINTS};
use solidcraft_doc::{DEFAULT_MATERIAL, DesignLink, Document, MAX_PLACEMENT_DEPTH, Occurrence};

use super::CommandSpec;
use super::component_link::{content_fingerprint, importer_file_refusal, left_out};
use super::design_link::{LinkProblem, LinkState, link_presence, link_target, read_linked_file, resolve, same_file};
use super::mass_properties::impossible_inertia;
use crate::params::bad;
use crate::schema::twin_readiness::{
    CapKind, CapReached, Category, IssueCounts, IssueKind, IssueLocation, LevelReport, LinkSummary, MAX_LEVEL_DEPTH, MassSummary, MotionSummary,
    SCHEMA_VERSION, Severity, TwinIssue, TwinReadiness, TwinReadinessParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.twin_readiness";
const CONTRACT: TypedContract<TwinReadinessParams> = TypedContract::new();

/// Most occurrences one report analyses. A design with more has its mass analysis (which
/// measures every body) left out, and the first of them by id looked at; `caps` says so.
pub const MAX_OCCURRENCES: usize = 5_000;
/// Most distinct linked files one report reads (each is read once, however many components link it).
pub const MAX_CHILD_FILES: usize = 16;
/// Most levels listed.
pub const MAX_LEVELS: usize = 500;
/// Most issues listed (`counts` has them all).
pub const MAX_ISSUES: usize = 500;
/// Most motion link hints made.
pub const MAX_MOTION_LINK_HINTS: usize = 50;
/// Most names an issue lists in its text.
const MAX_NAMES: usize = 5;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Twin Readiness", crate::checked!("inspect.twin_readiness", run))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<TwinReadiness>)
    .params(
        "component?: id or name of the assembly level to start from (default: the design itself); levels?: 1…64, how many levels to report \
         counting the starting one (default: all) → schema_version (1), ready (no error or warning left, and no cap left parts unjudged; hints do not count), component, \
         levels: [{component, name, path, depth, ready, mass {reliable_bodies, doubtful_bodies}, motion {occurrences, \
         unconstrained_occurrences, moving_joints, joints_missing_limits, joints_missing_dynamics, motion_link_hints}, links {linked_components, \
         stale, diverged, hidden_child_joints, unchecked}, issues}], issues: [{priority, category: mass|motion|links, kind, severity: \
         error|warning|hint, what, where: {level, level_name, component?, occurrence?, joint?, body?, file?}}] (sorted by category, then \
         severity, then the shallower level), counts {errors, warnings, hints}, caps: [{kind, limit, found, detail}] (limits reached: \
         occurrences 5000, linked files read 16, joints 10000, levels 500, issues 500, motion link hints 50 (up to 10000 joint pairs checked); the first three leave parts unjudged \
         and add a warning), notes. Mass: a body is doubtful with the \
         Default material or when it adds 0 kg (open or not measured), unless its component has a physical override (not a linked \
         subassembly's own, whose parts are weighed on their own); a component whose saved inertia no body can have is a warning. Motion: an occurrence \
         at the top of an assembly with no joint and not grounded, a group joined to nothing grounded, and a part held only by relation \
         joints or assembly constraints; a moving joint value without limits, or without effort and velocity (joint.dynamics); a hint \
         where a revolute and a slider joint on one base move two parts no other joint chain connects and neither has a motion link (a pinion \
         and a rack; a crank-slider needs none); a joint made as an assembly constraint, or one a flexible occurrence of a linked \
         subassembly carries from its design (given its limits there), is a hint at most. Links: a \
         linked file that changed since this design read it (or has no bodies yet), a component whose bodies (or those of the components a \
         linked subassembly keeps) have another material than the file's, a linked design that defines joints this design does not show \
         (those its flexible occurrences carry excepted), a file that can't be reached; the files are read within \
         the design's folder scope. Read-only; pending moves are not looked at",
    )];

/// What the handler makes of one reply: the report, or why the call was refused.
fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let params: TwinReadinessParams = crate::schema::read(CMD, p)?;
    let report = twin_readiness(s, &params)?;
    serde_json::to_value(report).map_err(|e| EngineError::Other(e.to_string()))
}

/// One issue before the list is sorted.
struct Found {
    category: Category,
    kind: IssueKind,
    severity: Severity,
    what: String,
    location: IssueLocation,
    /// How deep its level is below the design, to put shallower levels first.
    depth: usize,
}

/// What one level adds up to.
#[derive(Default)]
struct LevelAcc {
    mass: MassSummary,
    motion: MotionSummary,
    links: LinkSummary,
}

/// The design as the report reads it: components, placements and what is covered.
struct Ctx<'a> {
    doc: &'a Document,
    names: HashMap<u64, &'a str>,
    parents: HashMap<u64, u64>,
    by_id: HashMap<u64, &'a Occurrence>,
    /// The level the report starts from (0: the design).
    start: u64,
    /// How many levels it covers, the starting one included.
    levels: usize,
}

impl Ctx<'_> {
    /// The components from the top of the design down to `level`, the design itself left out.
    fn chain(&self, level: u64) -> Vec<u64> {
        let mut chain = Vec::new();
        let mut c = level;
        for _ in 0..=MAX_PLACEMENT_DEPTH {
            if c == 0 {
                break;
            }
            chain.push(c);
            match self.parents.get(&c) {
                Some(&parent) => c = parent,
                None => break,
            }
        }
        chain.reverse();
        chain
    }

    /// Whether the report covers `level`: it is the starting level or one of the `levels - 1`
    /// below it.
    fn covered(&self, level: u64) -> bool {
        let chain = self.chain(level);
        if self.start == 0 {
            return chain.len() < self.levels;
        }
        chain.iter().position(|c| *c == self.start).is_some_and(|pos| chain.len().saturating_sub(1).saturating_sub(pos) < self.levels)
    }

    fn name_of(&self, level: u64) -> String {
        if level == 0 { self.doc.name.clone() } else { self.names.get(&level).map(|n| (*n).to_string()).unwrap_or_default() }
    }

    fn path_of(&self, level: u64) -> String {
        self.chain(level).iter().filter_map(|c| self.names.get(c)).copied().collect::<Vec<_>>().join("/")
    }

    /// The level an occurrence sits at: the component it is placed in (0 for the design, and for
    /// an occurrence that is not there).
    fn level_of(&self, occurrence: u64) -> u64 {
        self.by_id.get(&occurrence).map_or(0, |o| o.parent)
    }

    fn found(&self, category: Category, kind: IssueKind, severity: Severity, level: u64, what: String) -> Found {
        Found {
            category,
            kind,
            severity,
            what,
            depth: self.chain(level).len(),
            location: IssueLocation {
                level,
                level_name: self.name_of(level),
                component: None,
                occurrence: None,
                joint: None,
                body: None,
                file: None,
            },
        }
    }
}

/// Union-find over occurrence indices; the lower index roots a group, so the design (index 0)
/// roots the group of everything held.
struct Dsu(Vec<usize>);

impl Dsu {
    fn find(&mut self, mut i: usize) -> usize {
        // Bounded: each step goes to a lower or equal index.
        for _ in 0..self.0.len() {
            let parent = self.0.get(i).copied().unwrap_or(i);
            if parent == i {
                return i;
            }
            let grand = self.0.get(parent).copied().unwrap_or(parent);
            if let Some(slot) = self.0.get_mut(i) {
                *slot = grand;
            }
            i = grand;
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb
            && let Some(slot) = self.0.get_mut(ra.max(rb))
        {
            *slot = ra.min(rb);
        }
    }
}

/// Whether a joint holds the parts it joins, or moves them on purpose: a rigid joint, a joint
/// that turns or slides, a planar joint made as a joint. A relation (parallel, on a plane…) or
/// a planar joint made as a mate ties only some directions and leaves the rest free.
fn holds(j: &Joint) -> bool {
    match j.kind {
        JointKind::Rigid | JointKind::Revolute | JointKind::Slider | JointKind::Cylindrical | JointKind::PinSlot | JointKind::Ball => true,
        JointKind::Planar => j.constraint.is_none(),
        JointKind::Parallel
        | JointKind::Perpendicular
        | JointKind::Angle
        | JointKind::PointOnPlane
        | JointKind::PointOnLine
        | JointKind::LineOnPlane => false,
    }
}

/// Whether a joint is one a simulator moves: it holds, and is not rigid.
fn moves(j: &Joint) -> bool {
    holds(j) && j.kind != JointKind::Rigid
}

/// The first few names, then how many more.
fn some_names(names: &[String]) -> String {
    let shown: Vec<String> = names.iter().take(MAX_NAMES).map(|n| format!("`{n}`")).collect();
    let more = names.len().saturating_sub(MAX_NAMES);
    if more > 0 { format!("{} and {more} more", shown.join(", ")) } else { shown.join(", ") }
}

/// A linked file read once: its digests, and the design in it when it is one.
struct Child {
    /// The whole file's digest, which older links keep.
    digest: String,
    /// A design's content fingerprint, which links made now keep (`None` for an importer's file).
    content: Option<String>,
    design: Option<Document>,
}

impl Child {
    /// Whether `kept`, the digest a link saved, still names this file as it is.
    fn matches(&self, kept: &str) -> bool {
        kept == self.digest || self.content.as_deref() == Some(kept)
    }
}

/// The caps a report works within (the tests give smaller ones).
#[derive(Clone, Copy)]
struct Limits {
    occurrences: usize,
    child_files: usize,
    levels: usize,
    issues: usize,
    hints: usize,
}

const LIMITS: Limits =
    Limits { occurrences: MAX_OCCURRENCES, child_files: MAX_CHILD_FILES, levels: MAX_LEVELS, issues: MAX_ISSUES, hints: MAX_MOTION_LINK_HINTS };

/// The report for the design `s` holds, as `inspect.twin_readiness` returns it.
pub fn twin_readiness(s: &Session, params: &TwinReadinessParams) -> Result<TwinReadiness> {
    report(s, params, LIMITS)
}

fn report(s: &Session, params: &TwinReadinessParams, limits: Limits) -> Result<TwinReadiness> {
    let active = s.doc.active_assembly();
    let doc: &Document = &active;
    let start = match &params.component {
        None => 0,
        Some(key) => {
            doc.resolve_component(&key.0).map_err(|e| bad(CMD, e.to_string()))?.ok_or_else(|| bad(CMD, format!("no component `{}`", key.0)))?
        }
    };
    let levels = match params.levels {
        None => usize::try_from(MAX_LEVEL_DEPTH).unwrap_or(64),
        Some(n) if (1..=MAX_LEVEL_DEPTH).contains(&n) => usize::try_from(n).unwrap_or(64),
        Some(_) => return Err(bad(CMD, "`levels` must be a whole number from 1 to 64")),
    };
    let mut by_id: HashMap<u64, &Occurrence> = HashMap::with_capacity(doc.occurrences.len());
    let mut first_by_comp: HashMap<u64, &Occurrence> = HashMap::new();
    for o in &doc.occurrences {
        by_id.entry(o.id).or_insert(o);
        first_by_comp.entry(o.component).or_insert(o);
    }
    let ctx = Ctx {
        doc,
        names: doc.components.iter().map(|c| (c.id, c.name.as_str())).collect(),
        parents: doc.components.iter().map(|c| (c.id, c.parent)).collect(),
        by_id,
        start,
        levels,
    };

    let mut caps: Vec<CapReached> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut founds: Vec<Found> = Vec::new();
    let mut accs: HashMap<u64, LevelAcc> = HashMap::new();

    // The occurrences in scope, the first by id when there are too many.
    let total = doc.occurrences.len();
    let over = total > limits.occurrences;
    let mut scoped: Vec<&Occurrence> = doc.occurrences.iter().filter(|o| ctx.covered(o.parent)).collect();
    scoped.sort_by_key(|o| o.id);
    scoped.dedup_by_key(|o| o.id);
    if over {
        scoped.truncate(limits.occurrences);
        caps.push(CapReached {
            kind: CapKind::Occurrences,
            limit: limits.occurrences,
            found: total,
            detail: format!(
                "the design places {total} occurrences: the first {} in scope, by id, were looked at, and mass reliability, which measures every body, was not analysed",
                scoped.len()
            ),
        });
        founds.push(ctx.found(
            Category::Mass,
            IssueKind::AnalysisFailed,
            Severity::Warning,
            start,
            format!(
                "the design places {total} occurrences, more than the {} analysed: mass reliability and the rest were not fully judged",
                limits.occurrences
            ),
        ));
    }
    let scoped_ids: HashSet<u64> = scoped.iter().map(|o| o.id).collect();
    for o in &scoped {
        accs.entry(o.parent).or_default().motion.occurrences += 1;
    }

    // Mass reliability, from the mass analysis.
    if over {
        notes.push("mass reliability was not judged: the design has more occurrences than the report analyses".to_string());
    } else {
        match s.mass_properties() {
            Err(e) => founds.push(ctx.found(
                Category::Mass,
                IssueKind::AnalysisFailed,
                Severity::Error,
                start,
                format!("the mass analysis (assembly.mass_properties) failed, so mass reliability was not judged: {e}"),
            )),
            Ok(masses) => {
                // A linked subassembly's own component keeps no replacing mass: its parts are
                // weighed on their own (`Document::mass_values_of`).
                let overrides: HashSet<u64> = doc
                    .components
                    .iter()
                    .filter(|c| c.physical_override.as_ref().is_some_and(|p| p.is_sane()) && !doc.keeps_linked_components(c.id))
                    .map(|c| c.id)
                    .collect();
                let mut placed: HashMap<u64, usize> = HashMap::new();
                for o in &scoped {
                    *placed.entry(o.component).or_default() += 1;
                }
                // A component's body counts once however often it is placed: by component and place in it.
                let mut seen: HashSet<(u64, usize)> = HashSet::new();
                for om in &masses.occurrences {
                    let (level, in_scope) =
                        if om.occurrence == 0 { (0, ctx.covered(0)) } else { (ctx.level_of(om.occurrence), scoped_ids.contains(&om.occurrence)) };
                    if !in_scope {
                        continue;
                    }
                    for (k, b) in om.bodies.iter().enumerate() {
                        if !seen.insert((om.component, k)) {
                            continue;
                        }
                        let default_material = b.material.eq_ignore_ascii_case(DEFAULT_MATERIAL);
                        let weightless = !b.closed || !b.mass_kg.is_some_and(|m| m > 0.0);
                        let acc = accs.entry(level).or_default();
                        if overrides.contains(&om.component) || !(default_material || weightless) {
                            acc.mass.reliable_bodies += 1;
                            continue;
                        }
                        acc.mass.doubtful_bodies += 1;
                        let mut reasons: Vec<&str> = Vec::new();
                        if weightless {
                            reasons.push(if b.closed {
                                "it weighs 0 kg"
                            } else {
                                "it is not a closed solid or could not be measured, so it adds 0 kg"
                            });
                        }
                        if default_material {
                            reasons.push("it has the Default material, whose density is a guess");
                        }
                        let times = placed.get(&om.component).copied().unwrap_or(1);
                        let repeated = if times > 1 { format!(" (its component is placed {times} times)") } else { String::new() };
                        let mut f = ctx.found(
                            Category::Mass,
                            IssueKind::DoubtfulMass,
                            if weightless { Severity::Error } else { Severity::Warning },
                            level,
                            format!("body `{}` of `{}`: {}{repeated}", b.name, om.name, reasons.join("; ")),
                        );
                        f.location.component = Some(om.component);
                        f.location.occurrence = Some(om.occurrence);
                        f.location.body = Some(b.name.clone());
                        founds.push(f);
                    }
                }
            }
        }
    }

    // A saved inertia no body can have: the mass counts, a simulator may refuse the inertia.
    for c in doc.impossible_inertias() {
        let Some(placement) = scoped.iter().find(|o| o.component == c.id) else { continue };
        let mut f = ctx.found(Category::Mass, IssueKind::ImpossibleInertia, Severity::Warning, placement.parent, impossible_inertia(&c.name));
        f.location.component = Some(c.id);
        f.location.occurrence = Some(placement.id);
        founds.push(f);
    }

    // Which occurrences are held: the groups joints and grounding make, as the mass groups do.
    let all = doc.joints_with_rigid_groups();
    let live_total = all.iter().filter(|j| !j.suppressed).count();
    let live: Vec<&Joint> = all.iter().filter(|j| !j.suppressed).take(MAX_JOINTS).collect();
    let explicit_total = doc.assembly.joints.iter().filter(|j| !j.suppressed).count();
    if live_total > MAX_JOINTS || explicit_total > MAX_JOINTS {
        let found = live_total.max(explicit_total);
        caps.push(CapReached {
            kind: CapKind::Joints,
            limit: MAX_JOINTS,
            found,
            detail: format!(
                "{} joints were not read, so the occurrences they hold and the limits they lack may be misjudged",
                found.saturating_sub(MAX_JOINTS)
            ),
        });
        let mut f = ctx.found(
            Category::Motion,
            IssueKind::AnalysisFailed,
            Severity::Warning,
            start,
            format!("the design has more than {MAX_JOINTS} joints and only the first were read: motion readiness was not fully judged"),
        );
        f.location.component = Some(start);
        founds.push(f);
    }
    let mut ids: Vec<u64> = std::iter::once(0).chain(doc.occurrences.iter().map(|o| o.id)).collect();
    ids.sort_unstable();
    ids.dedup();
    let index: HashMap<u64, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let mut dsu = Dsu((0..ids.len()).collect());
    // The same groups through the joints that hold alone: a part the first puts with the ground
    // and this one does not reaches it only through a relation, which leaves it free in some
    // directions, whatever rigid joints tie it to other parts on the way.
    let mut firm = Dsu((0..ids.len()).collect());
    for o in doc.occurrences.iter().filter(|o| o.grounded) {
        if let Some(&i) = index.get(&o.id) {
            dsu.join(0, i);
            firm.join(0, i);
        }
    }
    let mut touching: HashMap<u64, Vec<&Joint>> = HashMap::new();
    for j in live.iter().copied() {
        // Only the occurrences a joint names, as the mass groups take them: a part nested in a
        // later copy is placed by its parent's joint, not by one on the copy.
        let mut ends: Vec<u64> = vec![j.a.occurrence, j.b.occurrence];
        ends.sort_unstable();
        ends.dedup();
        for id in ends {
            touching.entry(id).or_default().push(j);
        }
        if let (Some(&a), Some(&b)) = (index.get(&j.a.occurrence), index.get(&j.b.occurrence)) {
            dsu.join(a, b);
            if holds(j) {
                firm.join(a, b);
            }
        }
    }
    // A nested occurrence no joint places goes where its parent puts it.
    for o in doc.occurrences.iter().filter(|o| o.parent != 0 && !touching.contains_key(&o.id)) {
        if let (Some(&child), Some(&parent)) = (index.get(&o.id), first_by_comp.get(&o.parent).and_then(|p| index.get(&p.id))) {
            dsu.join(child, parent);
            firm.join(child, parent);
        }
    }

    let mut floating: BTreeMap<usize, Vec<&Occurrence>> = BTreeMap::new();
    // Each occurrence's group through the joints that hold alone (0: the ground's).
    let firm_root: Vec<usize> = (0..ids.len()).map(|k| firm.find(k)).collect();
    // Groups rooted at an occurrence already reported as held by nothing are not reported twice.
    let mut reported: HashSet<usize> = HashSet::new();
    let mut relation_names_by_group: HashMap<usize, Vec<String>> = HashMap::new();
    for j in live.iter().copied().filter(|j| !holds(j)) {
        let ga = index.get(&j.a.occurrence).and_then(|&k| firm_root.get(k)).copied();
        let gb = index.get(&j.b.occurrence).and_then(|&k| firm_root.get(k)).copied();
        if let Some(g) = ga.filter(|&g| g != 0) {
            relation_names_by_group.entry(g).or_default().push(j.name.clone());
        }
        if let Some(g) = gb.filter(|&g| g != 0 && Some(g) != ga) {
            relation_names_by_group.entry(g).or_default().push(j.name.clone());
        }
    }
    for o in scoped.iter().copied().filter(|o| !o.grounded) {
        let Some(&i) = index.get(&o.id) else { continue };
        let held = touching.get(&o.id);
        if dsu.find(i) == 0 {
            let group = firm_root.get(i).copied().unwrap_or(0);
            // Unjointed nested occurrences share their parent's constraint group without an own warning.
            if group != 0 && !(o.parent != 0 && held.is_none()) {
                // The relations that tie its group to the rest: its own, or those of a part it is
                // rigidly joined to.
                let names = relation_names_by_group.get(&group).map(Vec::as_slice).unwrap_or(&[]);
                let mut f = ctx.found(
                    Category::Motion,
                    IssueKind::UnderconstrainedOccurrence,
                    Severity::Warning,
                    o.parent,
                    format!(
                        "`{}` is held only by relation joints or assembly constraints ({}), which leave it free to move in some directions",
                        o.name,
                        some_names(names)
                    ),
                );
                f.location.occurrence = Some(o.id);
                f.location.component = Some(o.component);
                founds.push(f);
                accs.entry(o.parent).or_default().motion.unconstrained_occurrences += 1;
            }
        } else if held.is_none() && o.parent == 0 {
            reported.insert(dsu.find(i));
            let mut f = ctx.found(
                Category::Motion,
                IssueKind::UnconstrainedOccurrence,
                Severity::Error,
                o.parent,
                format!("`{}` has no joint and is not grounded: nothing holds it", o.name),
            );
            f.location.occurrence = Some(o.id);
            f.location.component = Some(o.component);
            founds.push(f);
            accs.entry(o.parent).or_default().motion.unconstrained_occurrences += 1;
        } else {
            floating.entry(dsu.find(i)).or_default().push(o);
        }
    }
    for (root, members) in &floating {
        let Some(first) = members.first() else { continue };
        if reported.contains(root) {
            continue;
        }
        let names: Vec<String> = members.iter().map(|o| o.name.clone()).collect();
        let what = if let [only] = members.as_slice() {
            format!("`{}` is joined to nothing grounded, so it moves with no part holding it", only.name)
        } else {
            format!("{} parts are joined to each other but through no joint to anything grounded: {}", members.len(), some_names(&names))
        };
        let mut f = ctx.found(Category::Motion, IssueKind::FloatingGroup, Severity::Error, first.parent, what);
        f.location.occurrence = Some(first.id);
        f.location.component = Some(first.component);
        founds.push(f);
        for o in members {
            accs.entry(o.parent).or_default().motion.unconstrained_occurrences += 1;
        }
    }

    // The joints flexible occurrences of linked subassemblies carry from their linked designs
    // (#5526), with the linked component they come from: they are changed in that design only.
    let carried: HashMap<u64, u64> = doc
        .links
        .iter()
        .filter_map(|(&top, link)| link.tree.as_ref().map(|tree| (top, tree)))
        .flat_map(|(top, tree)| tree.flexible.values().flat_map(move |joints| joints.values().map(move |&joint| (joint, top))))
        .collect();

    // Joint completeness: limits and dynamics of every value a joint moves.
    for j in doc.assembly.joints.iter().filter(|j| !j.suppressed && moves(j)).take(MAX_JOINTS) {
        let level = ctx.level_of(if j.a.occurrence != 0 { j.a.occurrence } else { j.b.occurrence });
        if !ctx.covered(level) {
            continue;
        }
        accs.entry(level).or_default().motion.moving_joints += 1;
        let mut no_limit: Vec<&str> = Vec::new();
        let mut no_dynamics: Vec<&str> = Vec::new();
        // A joint made as an assembly constraint is a mate more than a drive: a hint at most. So
        // is a joint a linked design gives a flexible occurrence: what it lacks is given there.
        let from = carried.get(&j.id).map(|top| ctx.name_of(*top));
        let made = j.constraint.is_some() || from.is_some();
        let there = from
            .as_ref()
            .map(|top| format!(". It is the linked subassembly `{top}`'s own joint: give it them in that design, then component.update_links"))
            .unwrap_or_default();
        let mut limit_severity = Severity::Hint;
        for (i, dof) in j.kind.dofs().iter().enumerate() {
            if j.limits.get(i).copied().flatten().is_none() {
                no_limit.push(*dof);
                if !j.kind.is_angle(i) && !made {
                    limit_severity = Severity::Warning;
                }
            }
            let dynamics = j.dynamics.get(i).copied().flatten().map(|d| d.sane());
            if !dynamics.is_some_and(|d| d.effort.is_some() && d.velocity.is_some()) {
                no_dynamics.push(*dof);
            }
        }
        if !no_limit.is_empty() {
            accs.entry(level).or_default().motion.joints_missing_limits += 1;
            let mut f = ctx.found(
                Category::Motion,
                IssueKind::MissingLimits,
                limit_severity,
                level,
                format!("joint `{}` has no limits for: {}. A joint meant to turn without end can stay as it is{there}", j.name, no_limit.join(", ")),
            );
            f.location.joint = Some(j.id);
            founds.push(f);
        }
        if !no_dynamics.is_empty() {
            accs.entry(level).or_default().motion.joints_missing_dynamics += 1;
            let mut f = ctx.found(
                Category::Motion,
                IssueKind::MissingDynamics,
                if made { Severity::Hint } else { Severity::Warning },
                level,
                format!("joint `{}` has no effort and velocity limits (joint.dynamics) for: {}{there}", j.name, no_dynamics.join(", ")),
            );
            f.location.joint = Some(j.id);
            founds.push(f);
        }
    }

    // Likely missing motion links, as a hint: a revolute and a slider joint on the same base (the
    // `a` side) that move two different parts no other chain of joints connects, neither joint
    // in any motion link: a pinion and a rack, a nut and a lead screw. Conservative on purpose:
    // one part with both joints (a crank-slider block) or two parts joined to each other need none.
    let linked: HashSet<u64> = doc.assembly.links.iter().flat_map(|l| [l.a, l.b]).collect();
    let mut by_base: BTreeMap<u64, (Vec<&Joint>, Vec<&Joint>)> = BTreeMap::new();
    for j in doc.assembly.joints.iter().filter(|j| !j.suppressed && matches!(j.kind, JointKind::Revolute | JointKind::Slider)).take(MAX_JOINTS) {
        if linked.contains(&j.id) || j.b.occurrence == 0 || j.b.occurrence == j.a.occurrence {
            continue;
        }
        let slot = by_base.entry(j.a.occurrence).or_default();
        if j.kind == JointKind::Revolute {
            slot.0.push(j);
        } else {
            slot.1.push(j);
        }
    }
    let mut neighbours: HashMap<u64, Vec<u64>> = HashMap::new();
    if !by_base.is_empty() {
        for j in live.iter().copied() {
            neighbours.entry(j.a.occurrence).or_default().push(j.b.occurrence);
            neighbours.entry(j.b.occurrence).or_default().push(j.a.occurrence);
        }
    }
    // Whether `from` reaches `to` through joints without passing `base` (bounded: when the walk
    // grows too large the parts are taken as connected, which makes no hint).
    let connected = |base: u64, from: u64, to: u64| -> bool {
        let mut seen: HashSet<u64> = HashSet::from([base, from]);
        let mut queue = vec![from];
        while let Some(at) = queue.pop() {
            if at == to || seen.len() > 4096 {
                return true;
            }
            for next in neighbours.get(&at).into_iter().flatten().copied() {
                if seen.insert(next) {
                    queue.push(next);
                }
            }
        }
        false
    };
    const MAX_MOTION_LINK_PAIRS: usize = 10_000;
    let mut hinted: BTreeSet<(u64, u64)> = BTreeSet::new();
    let mut hint_total = 0usize;
    let mut pairs_checked = 0usize;
    let mut pairs_capped = false;
    'pairs: for (base, (turns, slides)) in &by_base {
        for turn in turns {
            let turned = turn.b.occurrence;
            let level = ctx.level_of(turned);
            if !ctx.covered(level) {
                continue;
            }
            for slide in slides {
                let slid = slide.b.occurrence;
                if turned == slid {
                    continue;
                }
                if pairs_checked >= MAX_MOTION_LINK_PAIRS {
                    pairs_capped = true;
                    break 'pairs;
                }
                pairs_checked += 1;
                if connected(*base, turned, slid) || !hinted.insert((turn.id, slide.id)) {
                    continue;
                }
                hint_total += 1;
                if hint_total > limits.hints {
                    break 'pairs;
                }
                accs.entry(level).or_default().motion.motion_link_hints += 1;
                let mut f = ctx.found(
                    Category::Motion,
                    IssueKind::MissingMotionLink,
                    Severity::Hint,
                    level,
                    format!(
                        "revolute joint `{}` and slider joint `{}` move `{}` and `{}` from the same base and no motion link joins them. If one drives \
                         the other (a screw, a rack and pinion, a cam), link them with joint.screw, joint.rack_pinion, joint.cam or joint.motion_link; \
                         a hint only, since two independent axes need none",
                        turn.name,
                        slide.name,
                        ctx.by_id.get(&turned).map_or("", |o| o.name.as_str()),
                        ctx.by_id.get(&slid).map_or("", |o| o.name.as_str())
                    ),
                );
                f.location.joint = Some(turn.id);
                f.location.occurrence = Some(turned);
                founds.push(f);
            }
        }
    }
    if hint_total > limits.hints || pairs_capped {
        let detail = if pairs_capped {
            format!("stopped after checking {MAX_MOTION_LINK_PAIRS} joint pairs (at least {} hints)", hint_total)
        } else {
            format!("at least {} more hints were not made", hint_total.saturating_sub(limits.hints))
        };
        caps.push(CapReached { kind: CapKind::MotionLinkHints, limit: limits.hints, found: hint_total, detail });
    }

    // Link health: stale files, copies that differ, and the joints a linked design keeps to itself.
    if !doc.links.is_empty() {
        let own = s.path.as_deref();
        let state = s.model.state();
        let owners = doc.model_body_components(&state);
        // The bodies of each component, indexed once.
        let mut bodies_by_owner: HashMap<u64, Vec<&str>> = HashMap::new();
        for (body, owner) in state.bodies.iter().zip(owners.iter()) {
            bodies_by_owner.entry(*owner).or_default().push(body.name.as_str());
        }
        // Keyed by the file and how it is read (an importer's or a design's), as component.links
        // keys its digests.
        let mut cache: HashMap<(PathBuf, bool), std::result::Result<Child, LinkProblem>> = HashMap::new();
        let mut not_read: BTreeSet<String> = BTreeSet::new();
        let mut importer_refused = 0usize;
        for (&comp, link) in &doc.links {
            if link.path.is_empty() {
                continue;
            }
            let Some(placement) = doc.occurrence_of(comp) else { continue };
            let level = placement.parent;
            if !ctx.covered(level) {
                continue;
            }
            let name = ctx.names.get(&comp).copied().unwrap_or_default().to_string();
            accs.entry(level).or_default().links.linked_components += 1;
            let mut file = resolve(own, &link.path);
            // A KiCad link is judged by its board, as component.links judges it: a link that names
            // the project (`.kicad_pro`) is one to the board beside it. A path refused from its text
            // is not looked for; one the folders do not allow is refused below by its own name.
            if link.importer.as_ref().is_some_and(solidcraft_doc::LinkImporter::is_kicad)
                && solidcraft_io::vfs::design_path_refusal(&file.to_string_lossy(), own).is_none()
                && importer_file_refusal(s, &file).is_none()
                && let Ok(board) = solidcraft_io::kicad_board_path(&file)
            {
                file = board;
            }
            let shown = file.to_string_lossy().into_owned();
            let unreadable = |why: &LinkProblem| {
                let mut f = ctx.found(
                    Category::Links,
                    IssueKind::LinkUnreadable,
                    Severity::Warning,
                    level,
                    format!("the file linked as `{name}` can't be read ({}): {}", why.state.word(), why.reason),
                );
                f.location.component = Some(comp);
                f.location.file = Some(shown.clone());
                f
            };
            // A file an importer plugin reads is judged as component.links judges it: not touched
            // at all while it is outside the folders allowed, else its bytes against the digest.
            // The path's text is judged first, so a network path is never resolved here; it is then
            // refused from its text by `link_presence` below, as for every other link.
            let any = link.importer.is_some();
            if any
                && solidcraft_io::vfs::design_path_refusal(&shown, own).is_none()
                && let Some(reason) = importer_file_refusal(s, &file)
            {
                importer_refused += 1;
                accs.entry(level).or_default().links.unchecked += 1;
                founds.push(unreadable(&LinkProblem { state: LinkState::NotAllowed, reason }));
                continue;
            }
            if let Some(why) = link_presence(&file, own) {
                accs.entry(level).or_default().links.unchecked += 1;
                founds.push(unreadable(&why));
                continue;
            }
            if own.is_some_and(|o| same_file(Path::new(o), &file)) {
                continue;
            }
            let key = (link_target(&file), any);
            if !cache.contains_key(&key) {
                if cache.len() >= limits.child_files {
                    not_read.insert(shown.clone());
                    accs.entry(level).or_default().links.unchecked += 1;
                    continue;
                }
                let read = read_linked_file(&file, own, any).map(|bytes| Child {
                    digest: DesignLink::file_digest(&bytes),
                    content: if any { None } else { content_fingerprint(&bytes) },
                    design: if !any && solidcraft_io::is_design_path(&shown) { solidcraft_io::read_design(&bytes).ok() } else { None },
                });
                cache.insert(key.clone(), read);
            }
            let child = match cache.get(&key) {
                Some(Ok(child)) => child,
                Some(Err(why)) => {
                    accs.entry(level).or_default().links.unchecked += 1;
                    founds.push(unreadable(why));
                    continue;
                }
                None => continue,
            };
            if left_out(doc, comp, link) || link.file_sha256.as_deref().is_some_and(|kept| !child.matches(kept)) {
                accs.entry(level).or_default().links.stale += 1;
                let mut f = ctx.found(
                    Category::Links,
                    IssueKind::StaleLink,
                    Severity::Warning,
                    level,
                    format!(
                        "the file linked as `{name}` is not what this design last read, or this design holds none of its bodies yet: \
                         component.update_links reads it again"
                    ),
                );
                f.location.component = Some(comp);
                f.location.file = Some(shown.clone());
                founds.push(f);
            }
            let Some(design) = &child.design else { continue };
            // A flexible occurrence of a linked subassembly carries the linked design's joints
            // (#5526): only those none of its occurrences carries are hidden here.
            let tree = link.tree.as_ref();
            let flexible = tree.is_some_and(|tree| !tree.flexible.is_empty());
            let carried_here: HashSet<u64> =
                tree.into_iter().flat_map(|tree| tree.flexible.values().flat_map(|joints| joints.keys().copied())).collect();
            let defined: Vec<&Joint> = design.assembly.joints.iter().filter(|j| !j.suppressed && !carried_here.contains(&j.id)).collect();
            if !defined.is_empty() {
                accs.entry(level).or_default().links.hidden_child_joints += 1;
                let moving = defined.iter().filter(|j| moves(j)).count();
                let what = if flexible {
                    format!(
                        "the design linked as `{name}` defines {} joints ({moving} of them moving) that its flexible occurrences do not carry: \
                         they are not solved, limited or exported here",
                        defined.len()
                    )
                } else {
                    let how = if tree.is_some() { " (component.link_mode with flexible: true carries them)" } else { "" };
                    format!(
                        "the design linked as `{name}` defines {} joints ({moving} of them moving) that this design does not show: they are \
                         not solved, limited or exported here{how}",
                        defined.len()
                    )
                };
                let mut f = ctx.found(Category::Links, IssueKind::HiddenChildJoints, Severity::Warning, level, what);
                f.location.component = Some(comp);
                f.location.file = Some(shown.clone());
                founds.push(f);
            }
            let mut differing: Vec<String> = Vec::new();
            // A linked subassembly's bodies belong to the components it keeps for the design's (#5526).
            let kept = link.tree.as_ref().into_iter().flat_map(|tree| tree.components.values().copied());
            let owners_here: BTreeSet<u64> = std::iter::once(comp).chain(kept).collect();
            for body in owners_here.iter().filter_map(|owner| bodies_by_owner.get(owner)).flatten().copied() {
                let in_file = design.materials.contains_key(body)
                    || design.features.iter().any(|f| !f.suppressed && f.body_names.iter().chain(&f.kept_names).any(|n| n == body));
                if in_file && doc.body_material(body) != design.body_material(body) && !differing.iter().any(|d| d == body) {
                    differing.push(body.to_string());
                }
            }
            if !differing.is_empty() {
                accs.entry(level).or_default().links.diverged += 1;
                let mut f = ctx.found(
                    Category::Links,
                    IssueKind::DivergedLink,
                    Severity::Warning,
                    level,
                    format!("the bodies {} of `{name}` have another material than in the file it is linked to", some_names(&differing)),
                );
                f.location.component = Some(comp);
                f.location.file = Some(shown.clone());
                founds.push(f);
            }
        }
        if !not_read.is_empty() {
            caps.push(CapReached {
                kind: CapKind::ChildFiles,
                limit: limits.child_files,
                found: cache.len().saturating_add(not_read.len()),
                detail: format!("{} linked files were not read: {}", not_read.len(), some_names(&not_read.iter().cloned().collect::<Vec<_>>())),
            });
            founds.push(ctx.found(
                Category::Links,
                IssueKind::AnalysisFailed,
                Severity::Warning,
                start,
                format!(
                    "{} linked files were not read (more than {} distinct files): their links were not judged",
                    not_read.len(),
                    limits.child_files
                ),
            ));
        }
        if importer_refused > 0 {
            notes.push(format!(
                "{importer_refused} linked component(s) are read by an importer from a folder that is not allowed (Preferences, General): their files were not touched and are counted as unchecked"
            ));
        }
    }

    // The list: by category, severity and depth (a stable sort keeps what was found first first).
    founds.sort_by_key(|f| (f.category, f.severity, f.depth));
    let mut counts = IssueCounts::default();
    for f in &founds {
        match f.severity {
            Severity::Error => counts.errors += 1,
            Severity::Warning => counts.warnings += 1,
            Severity::Hint => counts.hints += 1,
        }
    }
    let mut per_level: HashMap<u64, (usize, bool)> = HashMap::new();
    for f in &founds {
        let slot = per_level.entry(f.location.level).or_insert((0, true));
        slot.0 += 1;
        if f.severity != Severity::Hint {
            slot.1 = false;
        }
    }

    let mut present: BTreeSet<u64> = scoped.iter().map(|o| o.parent).collect();
    present.insert(start);
    present.extend(per_level.keys().copied());
    present.extend(accs.keys().copied());
    let mut rows: Vec<(usize, u64)> = present.iter().map(|&level| (ctx.chain(level).len(), level)).collect();
    rows.sort_unstable();
    if rows.len() > limits.levels {
        caps.push(CapReached {
            kind: CapKind::Levels,
            limit: limits.levels,
            found: rows.len(),
            detail: format!("{} deeper or later levels are not listed; their issues are", rows.len().saturating_sub(limits.levels)),
        });
        rows.truncate(limits.levels);
    }
    let levels_out: Vec<LevelReport> = rows
        .iter()
        .map(|&(depth, level)| {
            let acc = accs.get(&level);
            let (issues, ready) = per_level.get(&level).copied().unwrap_or((0, true));
            LevelReport {
                component: level,
                name: ctx.name_of(level),
                path: ctx.path_of(level),
                depth,
                ready,
                mass: acc.map(|a| a.mass).unwrap_or_default(),
                motion: acc.map(|a| a.motion).unwrap_or_default(),
                links: acc.map(|a| a.links).unwrap_or_default(),
                issues,
            }
        })
        .collect();

    let found_issues = founds.len();
    if found_issues > limits.issues {
        caps.push(CapReached {
            kind: CapKind::Issues,
            limit: limits.issues,
            found: found_issues,
            detail: format!("{} issues of the lowest priority are not listed; `counts` has them", found_issues.saturating_sub(limits.issues)),
        });
        founds.truncate(limits.issues);
    }
    let issues: Vec<TwinIssue> = founds
        .into_iter()
        .enumerate()
        .map(|(i, f)| TwinIssue {
            priority: i.saturating_add(1),
            category: f.category,
            kind: f.kind,
            severity: f.severity,
            what: f.what,
            location: f.location,
        })
        .collect();

    Ok(TwinReadiness {
        schema_version: SCHEMA_VERSION,
        // A cap that left parts unjudged also lists a warning; the caps are checked here as well.
        ready: counts.errors == 0
            && counts.warnings == 0
            && !caps.iter().any(|c| matches!(c.kind, CapKind::Occurrences | CapKind::ChildFiles | CapKind::Joints)),
        component: start,
        levels: levels_out,
        issues,
        counts,
        caps,
        notes,
        param_warnings: Vec::new(),
    })
}

#[cfg(test)]
#[path = "twin_readiness_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
