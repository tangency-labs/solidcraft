//! Reconcile the first report with a caller's independent catalog (#42876).
//! The expected set never comes from the checker, its findings or an earlier run.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use solidcraft_doc::annotations::AnnotationPlane;
use solidcraft_doc::drawing::dimension::Status;
use solidcraft_geom::gdt::Standard;

use super::CommandSpec;
use super::annotation::{json, plane_now, reference_status, standard_of};
use crate::params::bad;
use crate::schema::annotation_audit::{Applicability, Assessment, AuditParams, AuditResult, Check, Edition, Key, Obligation, Outcome, Row, Target};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const AUDIT: &str = "annotation.check.audit";
const CONTRACT: TypedContract<AuditParams> = TypedContract::new();
const MAX_ROWS: usize = 4096;
const MAX_DEPENDENCIES: usize = 32;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(AUDIT, "Find Missing Annotation Checks", crate::checked!("annotation.check.audit", audit))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<AuditResult>)
    .params("catalog: {scope, obligations}, report: {scope, checks}. Both scopes name the same document, plane, edition and catalog_version. Match by rule and dimension, frame or datum ID on that model plane. Returns one row per obligation, counts and unmapped checks. A waiver never counts as a check. Read-only. No standards certification is implied.")];

fn audit(s: &mut Session, params: &Value) -> Result<Value> {
    let AuditParams { catalog, report } = crate::schema::read(AUDIT, params)?;
    let scope = catalog.scope;
    if scope != report.scope || blank(&scope.document) || blank(&scope.catalog_version) {
        return Err(bad(AUDIT, "both scopes must specify the same document, plane, edition and catalog version"));
    }
    if catalog.obligations.is_empty() || catalog.obligations.len() > MAX_ROWS || report.checks.len() > MAX_ROWS {
        return Err(bad(AUDIT, "supply 1 to 4096 obligations and at most 4096 checks"));
    }
    let plane = s.doc.annotations.plane(scope.plane).ok_or_else(|| bad(AUDIT, "unknown annotation plane"))?;
    let component = plane.component;
    let edition = match standard_of(s, component) {
        Standard::Iso1101_2017Iso5459_2024 => Edition::Iso,
        Standard::AsmeY14_5_2018 => Edition::Asme,
    };
    if scope.edition != edition {
        return Err(bad(AUDIT, "the catalog edition differs from the component's effective annotation standard"));
    }

    let mut checks = BTreeMap::new();
    for check in report.checks {
        if invalid_key(&check.key) || blank(&check.implementation) || blank(&check.evidence) {
            return Err(bad(AUDIT, "each check needs a rule, target, implementation version and evidence"));
        }
        if checks.insert(check.key.clone(), check).is_some() {
            return Err(bad(AUDIT, "duplicate check for one rule and target"));
        }
    }
    let mut obligations = BTreeMap::new();
    let mut targets = BTreeSet::new();
    for obligation in catalog.obligations {
        validate(&obligation)?;
        targets.insert(obligation.key.target.clone());
        targets.extend(obligation.dependencies.iter().cloned());
        if obligations.insert(obligation.key.clone(), obligation).is_some() {
            return Err(bad(AUDIT, "duplicate or contradictory obligation for one rule and target"));
        }
    }

    let unavailable = unavailable_targets(s, plane, targets);
    let mut result = AuditResult {
        scope,
        component,
        explicit_standard: s.doc.annotations.standards.contains_key(&component),
        declared: obligations.len(),
        applicable: 0,
        evaluated: 0,
        violations: 0,
        missing_checks: 0,
        rows: Vec::new(),
        unmapped: Vec::new(),
    };
    for (key, obligation) in obligations {
        let check = checks.remove(&key);
        let missing: Vec<_> =
            std::iter::once(&key.target).chain(&obligation.dependencies).filter(|target| unavailable.contains(*target)).cloned().collect();
        let assessment = assess(&obligation, check.as_ref(), !missing.is_empty())?;
        if matches!(obligation.applicability, Applicability::Applicable) {
            result.applicable += 1;
        }
        if matches!(assessment, Assessment::Passed | Assessment::Finding) {
            result.evaluated += 1;
        }
        if matches!(assessment, Assessment::Finding) {
            result.violations += 1;
        }
        if matches!(assessment, Assessment::MissingCheck) {
            result.missing_checks += 1;
        }
        let review_matches =
            obligation.review.as_ref().zip(check.as_ref()).is_some_and(|(review, check)| review.implementation == check.implementation);
        result.rows.push(Row { obligation, check, assessment, review_matches, unavailable: missing });
    }
    result.unmapped = checks.into_values().collect();
    json(result)
}

fn blank(s: &str) -> bool {
    s.trim().is_empty()
}

fn invalid_key(key: &Key) -> bool {
    blank(&key.rule) || matches!(&key.target, Target::Dimension(id) if blank(id))
}

fn validate(obligation: &Obligation) -> Result<()> {
    if invalid_key(&obligation.key) || blank(&obligation.basis) {
        return Err(bad(AUDIT, "each obligation needs a rule, target and basis"));
    }
    if matches!(&obligation.applicability, Applicability::NotApplicable(why) | Applicability::Uncertain(why) if blank(why)) {
        return Err(bad(AUDIT, "explain uncertain applicability or exclusion"));
    }
    if obligation.waiver.as_ref().is_some_and(|w| blank(&w.accepted_by) || blank(&w.reason)) {
        return Err(bad(AUDIT, "a waiver must name who accepted it and why"));
    }
    if let Some(review) = &obligation.review
        && (blank(&review.implementation)
            || blank(&review.positive_test)
            || blank(&review.negative_test)
            || review.positive_test == review.negative_test)
    {
        return Err(bad(AUDIT, "name the reviewed version and distinct positive and negative tests"));
    }
    let mut seen = BTreeSet::from([&obligation.key.target]);
    if obligation.dependencies.len() > MAX_DEPENDENCIES
        || obligation.dependencies.iter().any(|d| !seen.insert(d) || matches!(d, Target::Dimension(id) if blank(id)))
    {
        return Err(bad(AUDIT, "use at most 32 distinct dependencies, excluding the target itself"));
    }
    Ok(())
}

fn assess(obligation: &Obligation, check: Option<&Check>, unavailable: bool) -> Result<Assessment> {
    match obligation.applicability {
        Applicability::Uncertain(_) => return Ok(Assessment::UnknownApplicability),
        Applicability::NotApplicable(_) if check.is_some() => return Err(bad(AUDIT, "a reported check contradicts an explicit exclusion")),
        Applicability::NotApplicable(_) => return Ok(Assessment::NotApplicable),
        Applicability::Applicable => {}
    }
    Ok(match check.map(|c| &c.outcome) {
        None => Assessment::MissingCheck,
        Some(_) if unavailable => Assessment::MissingGeometry,
        Some(Outcome::MissingGeometry) => Assessment::MissingGeometry,
        Some(Outcome::Uncertain) => Assessment::Inconclusive,
        Some(Outcome::Passed) => Assessment::Passed,
        Some(Outcome::Finding) => Assessment::Finding,
    })
}

/// Resolve each requested model reference once. A missing record, a lost pick or an
/// unavailable plane prevents a reported pass from counting as a current evaluation.
fn unavailable_targets(s: &Session, plane: &AnnotationPlane, mut targets: BTreeSet<Target>) -> BTreeSet<Target> {
    let found = |status| matches!(status, Status::Ok | Status::Overridden);
    if !found(s.doc.annotation_plane_status(&s.model, plane)) {
        return targets;
    }
    let now = plane_now(s, plane);
    for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
        let target = Target::Dimension(c.id.clone());
        if targets.contains(&target) && !now.is_lost(&c.id) {
            targets.remove(&target);
        }
    }
    let frames = plane.frames.iter().map(|f| (Target::Frame(f.id), &f.controls));
    let datums = plane.datums.iter().map(|d| (Target::Datum(d.id), &d.controls));
    for (target, controls) in frames.chain(datums) {
        if targets.contains(&target) && found(reference_status(s, plane, || &now, controls)) {
            targets.remove(&target);
        }
    }
    targets
}
