//! Check Body (`inspect.check_body`, #39289): whether bodies are sound. The kernel answers every
//! question on the exact body: its own check ([`solidcraft_kernel::validity`]), the faces that
//! cross ([`solidcraft_kernel::crossing`]), how often each edge is used
//! ([`solidcraft_kernel::Body::topology`]), each edge's exact length
//! ([`solidcraft_doc::ModelBody::exact_edge_measure`]), how wide a narrow face is
//! ([`solidcraft_kernel::narrow_faces`]) and how far an edge lies from its faces
//! ([`solidcraft_kernel::loose_edges`]). This is the command layer: which bodies, the limits, what
//! is an error and what a note, and what was not checked. It repairs nothing and changes nothing.
//!
//! Mesh bodies are checked for open and crowded triangle edges only. A partial check and one that
//! was cancelled are listed with the reason, `complete` is false, and without an error there is no
//! verdict. How far an edge lies from its faces is sampled along it, and the reply says so.

use serde_json::Value;
use solidcraft_doc::{Model, ModelBody};
use solidcraft_kernel::{IssueKind, Measured, SmlibCheck};

use super::CommandSpec;
use super::compare::caller_cancelled;
use crate::params::bad;
use crate::schema::check_body::{
    CANCELLED, CheckBodyParams, CheckBodyResult, CheckedBody, DEFAULT_TINY_MM, DEFAULT_TOLERANCE_MM, Finding, FindingKind, MAX_FINDINGS,
    MAX_LIMIT_MM, MESH_BODY, MESH_EDGES_ONLY, MeshEdge, MeshEdges, NotChecked, Severity, Verdict,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.check_body";
const CONTRACT: TypedContract<CheckBodyParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Check Body", crate::checked!("inspect.check_body", check_body))
    .at("SOLID", "INSPECT")
    .icon("check_body")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<CheckBodyResult>)
    .params(
        "bodies?: [names] (default: every body of the design, hidden ones too); tiny_mm?: an edge shorter than this is a short_edge \
         and a face narrower than this a narrow_face, default 0.05; tolerance_mm?: an edge further than this from one of its faces is a loose_edge, default 0.01 \
         → verdict: sound (nothing found) | usable (notes only) | errors | null (no error found, but not everything was checked), \
         complete (every check ran on every body), bodies: [{body, closed (every edge has faces on both sides), errors, notes, findings: [{kind: invalid (the kernel's \
         check refuses the body) | crossing (an edge runs through the inside of a face; the first one found) | open_edge (a face on one side only: an error on a body \
         that should be closed, a note on a surface body) | crowded_edge (used more than twice) | short_edge | narrow_face (the largest circle found that fits on the face is \
         smaller) | loose_edge (sampled along the edge), severity: error | note, edge?, mesh_edge? (vertices, triangle_count, endpoints in world mm), face?, length_mm? (exact; of a narrow face its area over its width), width_mm? (of \
         a narrow face), gap_mm? (of a loose edge, to the exact face), at?: [x,y,z], why}] (errors first, at most 200), findings_total? (when the list is cut), mesh_edges? (full open and crowded counts)}], \
         sampled: [kinds looked for at samples only], not_checked?: [{body, why}] (a partial or unavailable check). Mesh bodies: original triangle edge use only. No repair or other changes",
    )];

fn check_body(s: &mut Session, p: &Value) -> Result<Value> {
    let params: CheckBodyParams = crate::schema::read(CMD, p)?;
    let limits = Limits {
        tiny: limit("tiny_mm", params.tiny_mm, DEFAULT_TINY_MM)?,
        tolerance: limit("tolerance_mm", params.tolerance_mm, DEFAULT_TOLERANCE_MM)?,
    };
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
        if caller_cancelled() {
            skipped(CANCELLED.into());
        } else if b.body.is_mesh() {
            match checked_mesh(b) {
                Ok(found) => {
                    bodies.push(found);
                    skipped(MESH_EDGES_ONLY.into());
                }
                Err(why) => skipped(why.into()),
            }
        } else if let Err(why) = b.body.require_brep("checking the body") {
            // Another kernel holds it and cannot give it: there is nothing here to measure.
            skipped(why.to_string());
        } else {
            bodies.push(checked(&s.model, b, limits, &mut skipped));
        }
    }
    let complete = not_checked.is_empty();
    let out = CheckBodyResult {
        verdict: verdict(&bodies, complete),
        complete,
        sampled: if bodies.iter().any(|b| b.mesh_edges.is_none()) { vec![FindingKind::LooseEdge] } else { Vec::new() },
        bodies,
        not_checked,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(out).map_err(|e| EngineError::Other(format!("{CMD}: {e}")))
}

/// The limits a body is checked with, in mm.
#[derive(Clone, Copy)]
struct Limits {
    /// An edge shorter than this, or a face narrower than this, is a finding.
    tiny: f64,
    /// An edge further than this from one of its faces is a finding.
    tolerance: f64,
}

/// The parameter `name`, `default` when it is left out: a length above 0 and at most
/// [`MAX_LIMIT_MM`].
fn limit(name: &str, given: Option<f64>, default: f64) -> Result<f64> {
    let limit = given.unwrap_or(default);
    if limit.is_finite() && limit > 0.0 && limit <= MAX_LIMIT_MM {
        Ok(limit)
    } else {
        Err(bad(CMD, format!("`{name}` must be a length above 0 and at most {MAX_LIMIT_MM} mm")))
    }
}

/// A finding with a reason alone; its place and measures are filled in where there are any.
fn finding(kind: FindingKind, severity: Severity, why: String) -> Finding {
    Finding { kind, severity, edge: None, mesh_edge: None, face: None, length_mm: None, width_mm: None, gap_mm: None, at: None, why }
}

/// One check of a body: what it found, and the reason for each part that could not be done.
type Check = fn(&ModelBody, Limits, &mut Vec<Finding>, &mut Vec<String>);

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

/// Every check of one exact body, the quick ones first. A cancel keeps what they found, and the
/// faces and edges found until then. `skipped` takes the reason for each check that was not done.
fn checked(model: &Model, b: &ModelBody, limits: Limits, skipped: &mut impl FnMut(String)) -> CheckedBody {
    let mut findings = Vec::new();
    let closed = edges(model, b, limits.tiny, &mut findings, skipped);
    // The first two answer for each face or edge on its own. Another stopped part way may have
    // answered wrong.
    let rest: [(Check, bool); 5] = [(narrow, true), (loose, true), (refused, false), (unproved, false), (crossing, false)];
    for (check, one_by_one) in rest {
        if caller_cancelled() {
            break;
        }
        let (mut found, mut reasons) = (Vec::new(), Vec::new());
        check(b, limits, &mut found, &mut reasons);
        let whole = !caller_cancelled();
        if whole || one_by_one {
            findings.append(&mut found);
        }
        // What could not be done after a cancel, could not because of it.
        if whole {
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
    CheckedBody { body, closed, mesh_edges: None, errors, notes: total - errors, findings, findings_total: (total > MAX_FINDINGS).then_some(total) }
}

/// Count uses on the placed, shared-vertex mesh before any repair. A mesh may be
/// an intentional sheet. Both kinds are notes and this partial check has no
/// sound verdict. A cancelled count cannot distinguish an open edge from one
/// whose other triangle was not reached, so publish no partial mesh counts.
fn checked_mesh(b: &ModelBody) -> std::result::Result<CheckedBody, &'static str> {
    let (points, triangles) = b.body.triangle_mesh().ok_or(MESH_BODY)?;
    let mut counts = MeshEdges::default();
    let (mut open, mut crowded) = (Vec::new(), Vec::new());
    let done = cad_geom::mesh_facet::unpaired_sides(points, triangles, caller_cancelled, |side| {
        let (count, sample) = if side.uses == 1 { (&mut counts.open, &mut open) } else { (&mut counts.crowded, &mut crowded) };
        *count += 1;
        if sample.len() < MAX_FINDINGS {
            sample.push(side);
        }
    });
    if caller_cancelled() {
        return Err(CANCELLED);
    }
    if !done {
        return Err(MESH_BODY);
    }
    // Leave room for both kinds even if the first 200 edges all have one use.
    let open_rows = open.len().min(MAX_FINDINGS - crowded.len().min(MAX_FINDINGS / 2));
    let total = counts.open + counts.crowded;
    let mut findings = Vec::new();
    for side in open.into_iter().take(open_rows).chain(crowded).take(MAX_FINDINGS) {
        let [Some(a), Some(b)] = side.vertices.map(|i| points.get(i as usize).copied()) else { return Err(MESH_BODY) };
        let (kind, why) = if side.uses == 1 {
            (FindingKind::OpenEdge, "only one triangle uses this edge".into())
        } else {
            (FindingKind::CrowdedEdge, format!("{} triangles use this edge", side.uses))
        };
        findings.push(Finding {
            mesh_edge: Some(MeshEdge { vertices: side.vertices, triangle_count: side.uses, endpoints: [a.into(), b.into()] }),
            length_mm: Some(side.length),
            at: Some(side.middle.into()),
            ..finding(kind, Severity::Note, why)
        });
    }
    if caller_cancelled() {
        return Err(CANCELLED);
    }
    Ok(CheckedBody {
        body: b.name.clone(),
        closed: b.body.is_closed_mesh(),
        mesh_edges: Some(counts),
        errors: 0,
        notes: total,
        findings,
        findings_total: (total > MAX_FINDINGS).then_some(total),
    })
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
        let mut found = |kind, severity, why| findings.push(Finding { edge: Some(edge), length_mm, at, ..finding(kind, severity, why) });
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

/// The faces narrower than the limit for tiny.
fn narrow(b: &ModelBody, limits: Limits, findings: &mut Vec<Finding>, reasons: &mut Vec<String>) {
    let faces = b.body.topology().face_count();
    for f in measured(solidcraft_kernel::narrow_faces(&b.body, limits.tiny), "the width", "faces", faces, reasons) {
        let why = format!("narrower than {} mm", limits.tiny);
        findings.push(Finding {
            face: Some(f.face),
            width_mm: Some(f.width),
            length_mm: f.length,
            at: Some(f.at),
            ..finding(FindingKind::NarrowFace, Severity::Note, why)
        });
    }
}

/// The edges further from one of their faces than the tolerance.
fn loose(b: &ModelBody, limits: Limits, findings: &mut Vec<Finding>, reasons: &mut Vec<String>) {
    let edges = b.body.topology().edge_count();
    let found = solidcraft_kernel::loose_edges(&b.body, limits.tolerance);
    for e in measured(found, "how far from their faces", "edges", edges, reasons) {
        let why = format!("further than {} mm from the face, sampled along the edge", limits.tolerance);
        findings.push(Finding {
            edge: Some(e.edge),
            face: Some(e.face),
            gap_mm: Some(e.gap),
            at: Some(e.at),
            ..finding(FindingKind::LooseEdge, Severity::Note, why)
        });
    }
}

/// What measuring `what` of every one of a body's `total` `parts` found; `reasons` takes why it
/// could not be done, for all of them or for some.
fn measured<T>(answer: std::result::Result<Measured<T>, String>, what: &str, parts: &str, total: usize, reasons: &mut Vec<String>) -> Vec<T> {
    match answer {
        Ok(answer) => {
            if let Some((index, why)) = answer.failed.first() {
                let failed = answer.failed.len();
                reasons.push(format!("{what} could not be measured for {failed} of its {total} {parts}, the first of them {index}: {why}"));
            }
            if answer.stopped {
                reasons.push(CANCELLED.into());
            }
            answer.found
        }
        Err(why) => {
            reasons.push(format!("{what} could not be measured for its {parts}: {why}"));
            Vec::new()
        }
    }
}

/// What the kernel's own check refuses.
fn refused(b: &ModelBody, _: Limits, findings: &mut Vec<Finding>, reasons: &mut Vec<String>) {
    let mut found = |why| findings.push(finding(FindingKind::Invalid, Severity::Error, why));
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
fn unproved(b: &ModelBody, _: Limits, _: &mut Vec<Finding>, reasons: &mut Vec<String>) {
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
fn crossing(b: &ModelBody, _: Limits, findings: &mut Vec<Finding>, reasons: &mut Vec<String>) {
    match solidcraft_kernel::crossing(&b.body) {
        Ok(None) => {}
        Ok(Some(c)) => {
            let why = "two of its faces cross here: the edge runs through the inside of the face".into();
            findings.push(Finding { edge: c.edge, face: c.face, at: Some(c.at), ..finding(FindingKind::Crossing, Severity::Error, why) });
        }
        Err(why) => reasons.push(format!("whether two of its faces cross could not be checked: {why}")),
    }
}
