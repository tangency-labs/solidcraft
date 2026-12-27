//! Check Body (`inspect.check_body`, #39289): whether bodies are sound. The kernel answers every
//! question on the exact body: its own check ([`solidcraft_kernel::validity`]), the faces that
//! cross ([`solidcraft_kernel::crossing`]), how often each edge is used
//! ([`solidcraft_kernel::Body::topology`]) and each edge's exact length
//! ([`solidcraft_doc::ModelBody::exact_edge_measure`]). This is the command layer: which bodies, the
//! limit for a short edge, what is an error and what a note, and what was not checked. It repairs
//! nothing and changes nothing.
//!
//! What was not checked is never called sound: a mesh body, a check that could not run and one that
//! was cancelled are listed with the reason, `complete` is false, and without an error there is no
//! verdict.

use serde_json::Value;
use solidcraft_doc::{Model, ModelBody};
use solidcraft_kernel::{IssueKind, SmlibCheck};

use super::CommandSpec;
use super::compare::caller_cancelled;
use crate::params::bad;
use crate::schema::check_body::{
    CheckBodyParams, CheckBodyResult, CheckedBody, DEFAULT_TINY_MM, Finding, FindingKind, MAX_FINDINGS, MAX_TINY_MM, NotChecked, Severity, Verdict,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.check_body";
const CONTRACT: TypedContract<CheckBodyParams> = TypedContract::new();
/// Why a check was not done, when the work was cancelled.
const CANCELLED: &str = "the check was cancelled";

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Check Body", crate::checked!("inspect.check_body", check_body))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CheckBodyResult>)
    .params(
        "bodies?: [names] (default: every body of the design, hidden ones too); tiny_mm?: an edge shorter than this is a short_edge, default 0.05 \
         → verdict: sound (nothing found) | usable (notes only) | errors | null (no error found, but not everything was checked), \
         complete (every check ran on every body), bodies: [{body, closed (every edge has faces on both sides), errors, notes, findings: [{kind: invalid (the kernel's \
         check refuses the body) | crossing (an edge runs through the inside of a face; the first one found) | open_edge (a face on one side only: an error on a body \
         that should be closed, a note on a surface body) | crowded_edge (used more than twice) | short_edge, severity: error | note, edge?, face?, length_mm? (exact), \
         at?: [x,y,z], why}] (errors first, at most 200), findings_total? (when the list is cut)}], not_checked?: [{body, why}] (a mesh body, or a check that could \
         not run). Exact geometry only (reads only: nothing is repaired or changed)",
    )];

fn check_body(s: &mut Session, p: &Value) -> Result<Value> {
    let params: CheckBodyParams = crate::schema::read(CMD, p)?;
    let tiny = params.tiny_mm.unwrap_or(DEFAULT_TINY_MM);
    if !(tiny.is_finite() && tiny > 0.0 && tiny <= MAX_TINY_MM) {
        return Err(bad(CMD, format!("`tiny_mm` must be a length above 0 and at most {MAX_TINY_MM} mm")));
    }
    let world = s.world_state()?;
    let mut picked: Vec<&ModelBody> = Vec::new();
    for name in params.bodies.map(|l| l.0).unwrap_or_default() {
        let body = world.body(&name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
        if !picked.iter().any(|b| b.name == body.name) {
            picked.push(body);
        }
    }
    if picked.is_empty() {
        picked.extend(&world.bodies);
    }
    if picked.is_empty() {
        return Err(bad(CMD, "there are no bodies to check"));
    }

    let mut bodies = Vec::new();
    let mut not_checked = Vec::new();
    for b in picked {
        let mut skipped = |why: String| not_checked.push(NotChecked { body: b.name.clone(), why });
        if b.body.is_mesh() {
            skipped("a mesh body: only exact bodies are checked".into());
        } else if caller_cancelled() {
            skipped(CANCELLED.into());
        } else {
            bodies.push(checked(&s.model, b, tiny, &mut skipped));
        }
    }
    let complete = not_checked.is_empty();
    let out = CheckBodyResult { verdict: verdict(&bodies, complete), complete, bodies, not_checked, param_warnings: Vec::new() };
    solidcraft_doc::json_layout::to_value(out).map_err(|e| EngineError::Other(format!("{CMD}: {e}")))
}

/// The answer over `bodies`; `None` when there is no error but something was not checked.
fn verdict(bodies: &[CheckedBody], complete: bool) -> Option<Verdict> {
    if bodies.iter().any(|b| b.errors > 0) {
        Some(Verdict::Errors)
    } else if !complete {
        None
    } else if bodies.iter().any(|b| b.notes > 0) {
        Some(Verdict::Usable)
    } else {
        Some(Verdict::Sound)
    }
}

/// Every check of one exact body, the quick ones first, so that a cancel keeps what they found.
/// `skipped` takes the reason for each check that was not done.
fn checked(model: &Model, b: &ModelBody, tiny: f64, skipped: &mut impl FnMut(String)) -> CheckedBody {
    let mut findings = Vec::new();
    let closed = edges(model, b, tiny, &mut findings, skipped);
    let slow = [refused, unproved, crossing];
    for check in slow {
        if caller_cancelled() {
            break;
        }
        // Kept apart: a check stopped part way may have answered wrong.
        let (mut found, mut reasons) = (Vec::new(), Vec::new());
        check(b, &mut found, &mut reasons);
        if !caller_cancelled() {
            findings.append(&mut found);
            reasons.into_iter().for_each(&mut *skipped);
        }
    }
    if caller_cancelled() {
        skipped(CANCELLED.into());
    }
    listed(b.name.clone(), closed, findings)
}

/// The reply for one body: its findings counted, errors first, and cut at [`MAX_FINDINGS`].
fn listed(body: String, closed: bool, mut findings: Vec<Finding>) -> CheckedBody {
    let total = findings.len();
    let errors = findings.iter().filter(|f| f.severity == Severity::Error).count();
    findings.sort_by_key(|f| f.severity);
    findings.truncate(MAX_FINDINGS);
    CheckedBody { body, closed, errors, notes: total - errors, findings, findings_total: (total > MAX_FINDINGS).then_some(total) }
}

/// The edges used once (open), more than twice (crowded), and those shorter than `tiny`. Whether
/// no edge is open.
fn edges(model: &Model, b: &ModelBody, tiny: f64, findings: &mut Vec<Finding>, skipped: &mut impl FnMut(String)) -> bool {
    let topology = b.body.topology();
    let open = if should_be_closed(model, b) { Severity::Error } else { Severity::Note };
    let uses = |edge| topology.edge_uses(edge).map_or(0, |u| u.len());
    let closed = (0..topology.edge_count()).all(|edge| uses(edge) != 1);
    let mut unmeasured = 0_usize;
    for edge in 0..topology.edge_count() {
        if caller_cancelled() {
            return closed;
        }
        let measure = b.exact_edge_measure(edge);
        let (length_mm, at) = (measure.map(|m| m.1), measure.map(|m| [m.0.x, m.0.y, m.0.z]));
        let mut found = |kind, severity, why| findings.push(Finding { kind, severity, edge: Some(edge), face: None, length_mm, at, why });
        match uses(edge) {
            1 => found(FindingKind::OpenEdge, open, "it has a face on one side only".into()),
            0 | 2 => {}
            n => found(FindingKind::CrowdedEdge, Severity::Note, format!("faces use it {n} times: an edge between two faces is used twice")),
        }
        match length_mm {
            Some(length) if length < tiny => found(FindingKind::ShortEdge, Severity::Note, format!("shorter than {tiny} mm")),
            Some(_) => {}
            None => unmeasured += 1,
        }
    }
    if unmeasured > 0 {
        skipped(format!("the exact length of {unmeasured} of its {} edges could not be measured", topology.edge_count()));
    }
    closed
}

/// Whether `b` is meant to be a solid, so that an open edge is an error: it encloses material, or
/// its import took it from a solid or a closed shell that does not close.
fn should_be_closed(model: &Model, b: &ModelBody) -> bool {
    let from_solid = |kind| matches!(kind, IssueKind::OpenBody | IssueKind::ImportedAsSurfaces);
    b.body.topology().material_region_count() > 0 || solidcraft_doc::import_defects::body_issues(model, b).iter().any(|i| from_solid(i.kind))
}

/// What the kernel's own check refuses.
fn refused(b: &ModelBody, findings: &mut Vec<Finding>, reasons: &mut Vec<String>) {
    let mut found = |why| {
        findings.push(Finding { kind: FindingKind::Invalid, severity: Severity::Error, edge: None, face: None, length_mm: None, at: None, why })
    };
    let checked = solidcraft_kernel::validity(&b.body);
    if let Err(why) = checked.record {
        found(why);
    }
    match checked.smlib {
        Some(SmlibCheck::Valid) => {}
        Some(SmlibCheck::Invalid(why)) => found(why),
        Some(SmlibCheck::NotSupported(why)) => reasons.push(format!("the kernel's own check could not run: {why}")),
        None => reasons.push("the kernel's own check could not run".into()),
    }
}

/// The faces built with Certify Geometry off that cannot be proved now ([`solidcraft_kernel::Body::prove`]
/// answers at once for a body without any).
fn unproved(b: &ModelBody, _: &mut Vec<Finding>, reasons: &mut Vec<String>) {
    use solidcraft_kernel::rigor::Certainty;
    match b.body.prove(None) {
        Ok(proof) => match proof.count(Certainty::Unchecked) {
            0 => {}
            n => reasons.push(format!("{n} of its faces built with Certify Geometry off could not be proved within their bounds")),
        },
        Err(why) => reasons.push(format!("its faces built with Certify Geometry off could not be proved: {why}")),
    }
}

/// The first edge that runs through the inside of a face, as `diagnostics.validation` with `prove`
/// finds it.
fn crossing(b: &ModelBody, findings: &mut Vec<Finding>, reasons: &mut Vec<String>) {
    match solidcraft_kernel::crossing(&b.body) {
        Ok(None) => {}
        Ok(Some(c)) => findings.push(Finding {
            kind: FindingKind::Crossing,
            severity: Severity::Error,
            edge: c.edge,
            face: c.face,
            length_mm: None,
            at: Some(c.at),
            why: "two of its faces cross here: the edge runs through the inside of the face".into(),
        }),
        Err(why) => reasons.push(format!("whether two of its faces cross could not be checked: {why}")),
    }
}
