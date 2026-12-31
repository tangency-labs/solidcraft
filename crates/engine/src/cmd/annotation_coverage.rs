//! Optional evidence from annotation.check (#42237). The rules run once on the component.
//! Each active occurrence inherits that judgement. The comparator needs only the two reports.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use sha2::{Digest, Sha256};
use solidcraft_doc::annotations::{AnnotationPlane, ModelControls, PlaneSource};
use solidcraft_geom::gdt::Standard;

use super::annotation::{json, standard_of};
use super::annotation_check::{Checks, LiesAsSaved};
use super::annotation_rules::{Answer, RULES};
use crate::params::bad;
use crate::schema::annotation::{
    CheckKind, CompareChecks, CoverageChange, CoverageDiff, CoverageKey, CoverageReport, CoverageRow, CoverageStandard, Outcome,
};
use crate::{Result, Session};

pub(super) const COMPARE: &str = "annotation.check.compare";
const CHECK: &str = "annotation.check";
const FORMAT: u32 = 1;
const UNSAVED: &str = "unsaved:";
const MAX_ROWS: usize = 100_000;

fn digest(bytes: impl AsRef<[u8]>) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn target(kind: &str, reference: impl serde::Serialize) -> Result<String> {
    Ok(format!("{kind}:{}", digest(serde_json::to_vec(&reference)?)))
}

fn name(kind: CheckKind) -> Result<String> {
    json(kind)?.as_str().map(str::to_owned).ok_or_else(|| bad(CHECK, "expected a rule name"))
}

pub(super) fn checked(kind: Option<CheckKind>) -> Result<Outcome> {
    kind.map_or(Ok(Outcome::Evaluated), |k| name(k).map(Outcome::Finding))
}

#[derive(Default)]
pub(super) struct Recorder {
    paths: BTreeMap<u64, Vec<Vec<u64>>>,
    rows: Vec<CoverageRow>,
    geometry: Vec<(CheckKind, Outcome)>,
}

impl Recorder {
    /// Called by the judge before Fits and no application become silent in its ordinary reply.
    pub(super) fn observe(&mut self, rule: CheckKind, answer: Option<&Answer>) {
        let outcome = match answer {
            Some(Answer::Fits) => Outcome::Evaluated,
            Some(Answer::Mismatch(why)) => Outcome::Finding(why.clone()),
            Some(Answer::Unchecked(why)) => Outcome::Unchecked(why.clone()),
            None => Outcome::NotApplicable,
        };
        self.geometry.push((rule, outcome));
    }

    fn emit(&mut self, s: &Session, key: CoverageKey, outcome: Outcome) -> Result<()> {
        self.emit_revision(s, key, outcome, 1)
    }

    fn emit_revision(&mut self, s: &Session, key: CoverageKey, outcome: Outcome, revision: u32) -> Result<()> {
        let paths = match self.paths.entry(key.component) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                e.insert(s.doc.component_placement_paths(key.component).ok_or_else(|| bad(CHECK, "cannot enumerate all annotation placements"))?)
            }
        };
        if paths.len() > MAX_ROWS.saturating_sub(self.rows.len()) {
            return Err(bad(CHECK, "too many coverage rows, check one component at a time"));
        }
        // An assembly-level frame can point directly at one child occurrence.
        // Its own plane is at the root, but the pick identifies the child.
        for path in paths {
            let mut placed = key.clone();
            if !path.is_empty() {
                placed.occurrence.clone_from(path);
            }
            self.rows.push(CoverageRow { key: placed, revision, outcome: outcome.clone() });
        }
        Ok(())
    }

    fn plane_key(plane: &AnnotationPlane, rule: String) -> Result<CoverageKey> {
        Ok(CoverageKey {
            component: plane.component,
            occurrence: match &plane.on {
                PlaneSource::Face { face, .. } => face.path.clone(),
                PlaneSource::Plane { .. } => vec![],
            },
            plane: Some(plane.id),
            sketch: None,
            kind: "plane".into(),
            id: plane.id.to_string(),
            target: target("plane", &plane.on)?,
            rule,
        })
    }

    /// Whether the dimensions on `plane` measure as if its part had not been turned, by where the plane
    /// lies. Only a plane on a face, saved without where its part stood, can be asked. A part turned
    /// about the face's normal reads as one that was never turned: both lie alike.
    pub(super) fn turned_part(&mut self, s: &Session, plane: &AnnotationPlane, has_dimensions: bool, lies: Option<LiesAsSaved>) -> Result<()> {
        let applies = has_dimensions && matches!(plane.on, PlaneSource::Face { .. }) && plane.sketch.plane_placement.is_none();
        let outcome = match lies {
            _ if !applies => Outcome::NotApplicable,
            Some(LiesAsSaved { in_part: true, .. }) => Outcome::Evaluated,
            Some(LiesAsSaved { in_design: true, .. }) => checked(Some(CheckKind::TurnedPart))?,
            Some(_) => Outcome::Unchecked("the saved plane no longer lies as the face does, so how the part stood can't be told".into()),
            None => Outcome::Unchecked("how the part stands now could not be worked out".into()),
        };
        self.emit(s, Self::plane_key(plane, name(CheckKind::TurnedPart)?)?, outcome)
    }

    pub(super) fn plane(&mut self, s: &Session, plane: &AnnotationPlane, status: Option<CheckKind>) -> Result<()> {
        self.emit(s, Self::plane_key(plane, "reference".into())?, checked(status)?)?;
        if status.is_some() {
            self.emit(s, Self::plane_key(plane, name(CheckKind::TurnedPart)?)?, blocked())?;
            for c in plane.sketch.constraints.iter().filter(|c| c.kind.is_dimension()) {
                self.dimension(s, plane.component, Some(plane.id), None, &c.id, blocked())?;
            }
            for d in &plane.datums {
                self.controls(s, plane, "datum", d.id, &d.controls, None)?;
            }
            for f in &plane.frames {
                self.controls(s, plane, "frame", f.id, &f.controls, None)?;
            }
        }
        Ok(())
    }

    pub(super) fn dimension(
        &mut self,
        s: &Session,
        component: u64,
        plane: Option<u64>,
        sketch: Option<u64>,
        id: &str,
        outcome: Outcome,
    ) -> Result<()> {
        let key = CoverageKey {
            component,
            occurrence: vec![],
            plane,
            sketch,
            kind: "dimension".into(),
            id: id.into(),
            target: target("constraint", (plane, sketch, id))?,
            rule: "reference".into(),
        };
        self.emit(s, key, outcome)
    }

    /// One rule about the general tolerance `id` of `component`. The ones about its surface profile don't
    /// apply without one.
    pub(super) fn general(&mut self, s: &Session, component: u64, id: u64, rule: &str, finding: Option<CheckKind>, applies: bool) -> Result<()> {
        let key = CoverageKey {
            component,
            occurrence: vec![],
            plane: None,
            sketch: None,
            kind: "general".into(),
            id: id.to_string(),
            target: target("general", id)?,
            rule: rule.into(),
        };
        self.emit(s, key, if applies { checked(finding)? } else { Outcome::NotApplicable })
    }

    /// Whether a tolerance holds for dimension `id` of a component with a general tolerance, and whether
    /// another dimension of the same feature has another.
    pub(super) fn holds(
        &mut self,
        s: &Session,
        component: u64,
        (plane, sketch): (Option<u64>, Option<u64>),
        id: &str,
        [none, conflict]: [Outcome; 2],
    ) -> Result<()> {
        for (rule, outcome) in [(CheckKind::NoTolerance, none), (CheckKind::ToleranceConflict, conflict)] {
            let key = CoverageKey {
                component,
                occurrence: vec![],
                plane,
                sketch,
                kind: "dimension".into(),
                id: id.into(),
                target: target("constraint", (plane, sketch, id))?,
                rule: name(rule)?,
            };
            self.emit(s, key, outcome)?;
        }
        Ok(())
    }

    pub(super) fn bend(&mut self, s: &Session, note: &solidcraft_doc::bend_notes::BendNote, status: Option<CheckKind>) -> Result<()> {
        let key = CoverageKey {
            component: note.component,
            occurrence: note.face.path.clone(),
            plane: note.plane,
            sketch: None,
            kind: "bend_note".into(),
            id: note.id.to_string(),
            target: target("face", &note.face)?,
            rule: "reference".into(),
        };
        self.emit(s, key, checked(status)?)
    }

    /// None means the check stopped at the plane. An empty list means the checks ran without findings.
    pub(super) fn controls(
        &mut self,
        s: &Session,
        plane: &AnnotationPlane,
        kind: &str,
        id: u64,
        controls: &ModelControls,
        findings: Option<&Checks>,
    ) -> Result<()> {
        use CheckKind::*;
        let (target, picked) = match controls {
            ModelControls::Face { face, .. } => (target("face", face)?, face.path.as_slice()),
            ModelControls::Edge { edge, .. } => (target("edge", edge)?, edge.path.as_slice()),
            ModelControls::Dimension { constraint } => (target("constraint", (Some(plane.id), None::<u64>, constraint))?, &[][..]),
        };
        let mut key = CoverageKey {
            component: plane.component,
            occurrence: picked.to_vec(),
            plane: Some(plane.id),
            sketch: None,
            kind: kind.into(),
            id: id.to_string(),
            target,
            rule: "reference".into(),
        };
        let issues = findings.map(|checks| checks.issues.as_slice()).unwrap_or_default();
        let status = issues.iter().map(|f| f.0).find(|k| matches!(k, Lost | Ambiguous | Suppressed | Failed | Unmeasurable));
        self.emit(s, key.clone(), if findings.is_none() { blocked() } else { checked(status)? })?;
        let local = match controls {
            ModelControls::Face { face, .. } => face.path.is_empty(),
            ModelControls::Edge { edge, .. } => edge.path.is_empty(),
            ModelControls::Dimension { .. } => false,
        };
        let mut simple = |rule: CheckKind, applies: bool| -> Result<()> {
            key.rule = name(rule)?;
            let result = if findings.is_none() {
                blocked()
            } else if !applies {
                Outcome::NotApplicable
            } else if rule == NotASize && !findings.is_some_and(|checks| checks.size_known) {
                Outcome::Unchecked("the model does not establish whether the dimension measures a size".into())
            } else {
                checked(issues.iter().find(|f| f.0 == rule).map(|f| f.0))?
            };
            self.emit(s, key.clone(), result)
        };
        simple(OtherComponent, local)?;
        simple(NotASize, matches!(controls, ModelControls::Dimension { .. }))?;
        if kind == "datum" {
            return simple(DuplicateDatum, true);
        }
        simple(InvalidFrame, true)?;
        simple(MissingDatum, findings.is_some_and(|checks| checks.names_datum))?;
        let observed = std::mem::take(&mut self.geometry);
        for rule in RULES {
            key.rule = name(rule.kind)?;
            let result = observed.iter().find(|r| r.0 == rule.kind).map_or_else(
                || if findings.is_none() { blocked() } else { Outcome::Unchecked("the frame or its target could not be used".into()) },
                |r| r.1.clone(),
            );
            self.emit_revision(s, key.clone(), result, rule.revision)?;
        }
        Ok(())
    }

    pub(super) fn finish(mut self, s: &Session, component: Option<u64>) -> Result<CoverageReport> {
        let mut components = self.paths.into_keys().collect::<BTreeSet<_>>();
        components.insert(component.unwrap_or(0));
        if component.is_none() {
            components.extend(s.doc.components.iter().map(|c| c.id));
        }
        let standards = components
            .into_iter()
            .map(|component| {
                let standard = standard_of(s, component);
                let edition = match standard {
                    Standard::Iso1101_2017Iso5459_2024 => "ISO 1101:2017 + ISO 5459:2024",
                    Standard::AsmeY14_5_2018 => "ASME Y14.5-2018",
                };
                CoverageStandard { component, standard: crate::schema::drawing_gdt::standard_word(standard).into(), edition: edition.into() }
            })
            .collect();
        self.rows.sort_by(|a, b| a.key.cmp(&b.key));
        if self.rows.windows(2).any(|pair| pair[0].key == pair[1].key) {
            return Err(bad(CHECK, "ambiguous coverage key in this design"));
        }
        Ok(CoverageReport {
            format: FORMAT,
            design_sha256: design_fingerprint(s)?,
            scope: component.map_or_else(|| "all".into(), |id| format!("component:{id}")),
            checker_version: env!("CARGO_PKG_VERSION").into(),
            standards,
            rows: self.rows,
        })
    }
}

fn design_fingerprint(s: &Session) -> Result<String> {
    // Opening upgrades the document. Only the original file bytes are stable across releases.
    if s.path.is_some()
        && s.pending_moves.is_empty()
        && !s.is_dirty()
        && let Some(hash) = s.disk.and_then(|stamp| stamp.sha256())
    {
        return Ok(format!("{:x}", sha2::digest::Output::<Sha256>::from(hash)));
    }
    let mut design = Sha256::new();
    design.update(s.doc.to_json_checked()?);
    // The size rules also see placements that have not been captured in the document.
    if !s.pending_moves.is_empty() {
        design.update(b"\0");
        design.update(serde_json::to_vec(&s.pending_moves)?);
    }
    Ok(format!("{UNSAVED}{:x}", design.finalize()))
}

pub(super) fn blocked() -> Outcome {
    Outcome::Unchecked("the annotation plane could not be resolved".into())
}

pub(super) fn compare(_: &mut Session, params: &Value) -> Result<Value> {
    let CompareChecks { mut before, mut after } = crate::schema::read(COMPARE, params)?;
    let mut diff = CoverageDiff::default();
    for report in [&mut before, &mut after] {
        if report.format == FORMAT {
            let hash = report.design_sha256.strip_prefix(UNSAVED).unwrap_or(&report.design_sha256);
            if hash.len() != 64 || !hash.bytes().all(|c| c.is_ascii_hexdigit()) || report.checker_version.trim().is_empty() {
                return Err(bad(COMPARE, "invalid coverage fingerprint or checker version"));
            }
        }
        report.standards.sort_by_key(|s| s.component);
    }
    if before.format != FORMAT || after.format != FORMAT {
        diff.incompatible.push("unsupported coverage report format".into());
    }
    if before.scope != after.scope {
        diff.incompatible.push("different component scopes".into());
    }
    if before.standards != after.standards {
        diff.incompatible.push("different component standards or editions".into());
    }
    let old_unsaved = before.design_sha256.starts_with(UNSAVED);
    let new_unsaved = after.design_sha256.starts_with(UNSAVED);
    if old_unsaved != new_unsaved || (old_unsaved && before.checker_version != after.checker_version) {
        diff.incompatible.push("unsaved design fingerprint. Capture or revert pending moves, save first and run both checks on the same file".into());
    } else if before.design_sha256 != after.design_sha256 {
        diff.incompatible.push("different design fingerprints".into());
    }
    if !diff.incompatible.is_empty() {
        return json(diff);
    }
    let old = index(before)?;
    let mut new = index(after)?;
    for (key, previous) in old {
        let current = new.remove(&key);
        let group = match (evaluated(&previous), current.as_ref()) {
            (true, Some(now)) if evaluated(now) && now != &previous => &mut diff.changed_findings,
            (true, now) if !now.is_some_and(evaluated) => &mut diff.lost_coverage,
            (false, Some(now)) if evaluated(now) => &mut diff.newly_evaluated,
            (false, None) => &mut diff.unknown,
            _ => continue,
        };
        group.push(CoverageChange { key, before: Some(previous), after: current });
    }
    // A check missing from the older report has no known baseline.
    diff.unknown.extend(new.into_iter().map(|(key, outcome)| CoverageChange { key, before: None, after: Some(outcome) }));
    json(diff)
}

fn evaluated(outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Evaluated | Outcome::Finding(_))
}

fn index(report: CoverageReport) -> Result<BTreeMap<CoverageKey, Outcome>> {
    if report.rows.len() > MAX_ROWS
        || report.standards.is_empty()
        || report.standards.windows(2).any(|p| p[0].component == p[1].component)
        || report.standards.iter().any(|s| s.standard.trim().is_empty() || s.edition.trim().is_empty())
    {
        return Err(bad(COMPARE, "invalid coverage header or report size"));
    }
    let scope = match report.scope.as_str() {
        "all" => None,
        word => Some(word.strip_prefix("component:").and_then(|id| id.parse::<u64>().ok()).ok_or_else(|| bad(COMPARE, "invalid scope"))?),
    };
    if scope.is_some_and(|id| report.standards.len() != 1 || report.standards.first().is_none_or(|s| s.component != id)) {
        return Err(bad(COMPARE, "standard does not match component scope"));
    }
    let mut rows = BTreeMap::new();
    for row in report.rows {
        let key = row.key;
        if row.revision == 0
            || key.rule.trim().is_empty()
            || key.id.trim().is_empty()
            || key.target.trim().is_empty()
            || key.kind.trim().is_empty()
            || scope.is_some_and(|id| key.component != id)
            || report.standards.binary_search_by_key(&key.component, |s| s.component).is_err()
            || matches!(&row.outcome, Outcome::Unchecked(why) | Outcome::Finding(why) if why.trim().is_empty())
        {
            return Err(bad(COMPARE, "invalid coverage row, rule revision or reason"));
        }
        if rows.insert(key, row.outcome).is_some() {
            return Err(bad(COMPARE, "duplicate coverage row for the same requirement, occurrence and rule"));
        }
    }
    Ok(rows)
}
