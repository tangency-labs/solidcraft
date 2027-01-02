//! What is wrong with the geometry an import brought in, by the body or component it concerns.
//!
//! A STEP import notes what it could not read or had to repair, part by part (the file's solid
//! item: [`kernel::ImportIssue::item`]). A body keeps the item it was read from on its faces
//! ([`kernel::FaceSource::Imported`], with the import feature as producer), so each note finds
//! the body made of that part, and every placement shows the same body. A part that was not
//! imported has no body: its note goes to the component that holds it, or the nearest one above
//! it that the import made (a component whose only part failed is not made), at every place the
//! file puts it.
//!
//! The import feature's own warning says the same of the parts as they were read. Once a later
//! Repair Part has made a part sound, [`RepairedImports`] leaves that part's note out of it.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::{Document, Feature, FeatureKind, FeatureResult, Model, ModelBody, kernel};
use kernel::{FaceSource, ImportIssue, IssueKind};

/// The import notes about the parts a body was made from (none for a body that no import made).
pub fn body_import_issues<'a>(model: &'a Model, body: &ModelBody) -> Vec<&'a ImportIssue> {
    kernel_body_import_issues(model, &body.body)
}

/// The import notes about the parts a kernel body (or lump) was made from, based strictly on
/// its own faces' [`FaceSource::Imported`] entries.
pub fn kernel_body_import_issues<'a>(model: &'a Model, body: &kernel::Body) -> Vec<&'a ImportIssue> {
    let mut out = Vec::new();
    for (producer, item) in imported_items(body) {
        let Some(report) = model.result(producer).and_then(|r| r.import_report.as_deref()) else { continue };
        out.extend(report.issues.iter().filter(|i| i.item == Some(item) && body_kind(i.kind)));
    }
    out
}

/// All geometry defect notes for `body`: import notes from its imported faces, plus any
/// unresolved `NeedsRepair` defect kept on `body` after a partial `Repair` feature.
pub fn body_issues<'a>(model: &'a Model, body: &'a ModelBody) -> Vec<&'a ImportIssue> {
    let mut out = body_import_issues(model, body);
    if let Some(issue) = body.repair_issue.as_deref() {
        out.retain(|i| i.kind != IssueKind::NeedsRepair);
        out.push(issue);
    }
    out
}

/// The import notes about parts that were not imported, by the component that holds them (the
/// nearest one the import made).
pub fn component_import_issues<'a>(doc: &Document, model: &'a Model) -> BTreeMap<u64, Vec<&'a ImportIssue>> {
    let mut out: BTreeMap<u64, Vec<&ImportIssue>> = BTreeMap::new();
    for result in &model.results {
        let Some(report) = result.import_report.as_deref() else { continue };
        let Some(feature) = doc.feature(result.id) else { continue };
        let mut lost = report.issues.iter().filter(|i| lost_kind(i.kind)).peekable();
        if lost.peek().is_none() {
            continue;
        }
        let single_root = report.single_root || one_root_built(doc, feature, &result.state.bodies);
        for issue in lost {
            for at in holders(doc, feature.component, issue, single_root) {
                out.entry(at).or_default().push(issue);
            }
        }
    }
    out
}

/// Did the import `feature` build one root product of its file's several, as its own component? The
/// others then built nothing: templates of parts placed elsewhere, or parts that all failed. One
/// left because the design deleted the others has a component below the import's own. The bodies it
/// built, of `bodies`, say which it is, for a part below the root can have its name: each sits as
/// many components below the import's own as its product is deep in the file, and one fewer when the
/// root is the import's own component. Most of them decide, as the design can move some.
fn one_root_built(doc: &Document, feature: &Feature, bodies: &[ModelBody]) -> bool {
    let FeatureKind::Import { components, skip, .. } = &feature.kind else { return false };
    let mut built = components.iter().filter(|root| root.builds_any(skip));
    let (Some(root), None) = (built.next(), built.next()) else { return false };
    let mut depths = BTreeMap::new();
    product_depths(root, 1, &mut depths);
    let parents: BTreeMap<u64, u64> = doc.components.iter().map(|c| (c.id, c.parent)).collect();
    let made: Vec<&ModelBody> = bodies.iter().filter(|b| b.feature == feature.id).collect();
    let (mut as_top, mut below_top) = (0usize, 0usize);
    for (slot, body) in feature.body_name_slots(made.len()).iter().zip(&made) {
        let component = doc.model_body_component_with(body, |_| Some(feature.component));
        match depths.get(slot).zip(levels_below(&parents, feature.component, component)) {
            Some((depth, levels)) if levels < *depth => as_top += 1,
            Some(_) => below_top += 1,
            None => {}
        }
    }
    as_top >= below_top
}

/// How deep each body's product is in the file, by body index; `node` is `depth` deep (a root 1).
fn product_depths(node: &kernel::StepNode, depth: usize, out: &mut BTreeMap<usize, usize>) {
    out.extend(node.bodies.iter().map(|b| (*b, depth)));
    for child in &node.children {
        product_depths(child, depth + 1, out);
    }
}

/// How many components below `top` is `component` (`None`: it is not in `top`)? `parents` holds
/// each component's parent.
fn levels_below(parents: &BTreeMap<u64, u64>, top: u64, component: u64) -> Option<usize> {
    let mut at = component;
    for levels in 0..=parents.len() {
        if at == top {
            return Some(levels);
        }
        at = *parents.get(&at)?;
    }
    None
}

/// A note about a part that came in as a body (what was read is there, with this flaw).
pub fn body_kind(kind: IssueKind) -> bool {
    !lost_kind(kind) && !matches!(kind, IssueKind::File | IssueKind::UnitAssumed | IssueKind::PositionUnitAssumed)
}

/// What the note of a body that stayed as it was says: its file, read again, gave nothing usable.
pub(crate) const KEPT_SHAPE: &str = "keeps the shape it had";

/// What the STEP reader's note of loops it could not join says: features on the body are refused,
/// which its note says before the kernel's check has run, and also when that check is cancelled.
const LEFT_AS_WRITTEN: &str = "are left as written";

/// Whether a note leaves something to do: every kind but [`IssueKind::Repaired`], and of those a
/// body that keeps an older shape than its file gives and loops no feature can use.
pub fn needs_attention(issue: &ImportIssue) -> bool {
    issue.kind != IssueKind::Repaired || [KEPT_SHAPE, LEFT_AS_WRITTEN].iter().any(|said| issue.detail.contains(said))
}

/// A note about a part that is not in the design.
pub fn lost_kind(kind: IssueKind) -> bool {
    matches!(kind, IssueKind::NotImported | IssueKind::Refused)
}

/// A part of an import: the import feature and the part's STEP item.
type Part = (u64, u64);

/// The parts of imports that later Repair Part features made sound, and what the imports'
/// results said before those parts' notes were left out.
///
/// It is worked out from the design's features and their states after each evaluation, never
/// saved: a repair undone, suppressed or rolled back brings the import's warning back. Caches,
/// saved models and other models take each import's result as it was read ([`Self::as_read`]).
#[derive(Clone, Debug, Default)]
pub(crate) struct RepairedImports {
    /// The parts repaired, and whether every body made of the part is now closed.
    parts: BTreeMap<Part, bool>,
    /// The warning and report of each import whose result leaves notes out, as they were read.
    read: BTreeMap<u64, (Option<String>, Option<Arc<kernel::ImportReport>>)>,
}

impl RepairedImports {
    /// `r` with the import's warning and report as they were read.
    pub(crate) fn as_read<'a>(&self, r: &'a FeatureResult) -> Cow<'a, FeatureResult> {
        match self.read.get(&r.id) {
            Some((warning, report)) => {
                let mut r = r.clone();
                (r.warning, r.import_report) = (warning.clone(), report.clone());
                Cow::Owned(r)
            }
            None => Cow::Borrowed(r),
        }
    }

    /// Put the imports' warnings and reports in `results` back as they were read.
    pub(crate) fn restore(&mut self, results: &mut [FeatureResult]) {
        let mut read = std::mem::take(&mut self.read);
        if read.is_empty() {
            return;
        }
        for r in results {
            if let Some((warning, report)) = read.remove(&r.id) {
                (r.warning, r.import_report) = (warning, report);
            }
        }
    }

    /// Find the parts `doc`'s Repair Part features made sound in `results`, its evaluation.
    ///
    /// A part counts when every body the import made of it that is still there was repaired and
    /// has no defect left, and no other body has faces as they were read from it (a repair's
    /// result has none), so a part placed as several bodies keeps its note until each of them is
    /// repaired. None is found while a state is missing or stale: the imports then say what they
    /// read.
    pub(crate) fn find(&mut self, doc: &Document, results: &[FeatureResult]) {
        self.parts.clear();
        if results.iter().any(|r| r.is_unkept() || r.stale) {
            return;
        }
        // Each repaired body's last outcome, by the part it was read from: whether it is sound
        // and whether it is closed.
        let mut bodies: BTreeMap<(Part, &str), (bool, bool)> = BTreeMap::new();
        let mut before = None;
        for (f, r) in doc.features.iter().zip(results).filter(|(_, r)| !r.skipped) {
            let Some(source_state) = before.replace(&r.state) else { continue };
            let FeatureKind::Repair { body: name, .. } = &f.kind else { continue };
            let name: &str = name;
            let (Some(source), Some(repaired)) = (source_state.body(name), r.state.body(name)) else { continue };
            if r.error.is_some() {
                continue;
            }
            let mut parts = imported_items(&source.body);
            // A body repaired before has no face as read left: it is still those parts'.
            parts.extend(bodies.keys().filter(|(part, n)| *n == name && part.0 == source.feature).map(|(part, _)| *part));
            let outcome = (repaired.repair_issue.is_none(), !repaired.is_surface());
            bodies.extend(parts.into_iter().map(|part| ((part, name), outcome)));
        }
        let Some(last) = before.filter(|_| !bodies.is_empty()) else { return };
        let mut failing = BTreeSet::new();
        // A body the import made that no repair took still says what was read, also once other
        // features have changed every face it had.
        let imports: BTreeSet<u64> = bodies.keys().map(|((import, _), _)| *import).collect();
        for import in results.iter().filter(|r| imports.contains(&r.id)) {
            for body in import.state.bodies.iter().filter(|b| b.feature == import.id && last.body(&b.name).is_some()) {
                failing.extend(imported_items(&body.body).into_iter().filter(|part| !bodies.contains_key(&(*part, body.name.as_str()))));
            }
        }
        for ((part, _), (sound, closed)) in bodies {
            if !sound {
                failing.insert(part);
            }
            let all = self.parts.entry(part).or_insert(true);
            *all = *all && closed;
        }
        for body in &last.bodies {
            failing.extend(imported_items(&body.body));
        }
        self.parts.retain(|part, _| !failing.contains(part));
    }

    /// Leave the notes about the parts found out of the imports' warnings and reports.
    pub(crate) fn apply(&mut self, results: &mut [FeatureResult]) {
        if self.parts.is_empty() {
            return;
        }
        for r in results {
            let Some(report) = r.import_report.as_ref() else { continue };
            let id = r.id;
            let settled = |i: &ImportIssue| {
                let closed = i.item.and_then(|item| self.parts.get(&(id, item)));
                closed.is_some_and(|closed| mended_by_repair(i.kind, *closed))
            };
            if !report.issues.iter().any(settled) {
                continue;
            }
            let issues: Vec<ImportIssue> = report.issues.iter().filter(|i| !settled(i)).cloned().collect();
            let left = kernel::ImportReport { issues, ..(**report).clone() };
            let warning = crate::eval::import_warning(&left.issues.iter().map(|i| i.detail.as_str()).collect::<Vec<_>>());
            // A check still running is kept: it is settled into the import as read.
            let left = (!left.issues.is_empty() || !left.checks.is_empty()).then(|| Arc::new(left));
            let was = (std::mem::replace(&mut r.warning, warning), std::mem::replace(&mut r.import_report, left));
            self.read.entry(id).or_insert(was);
        }
    }
}

/// Whether a repair that left a part sound (and, with `closed`, a solid) ends what a note of
/// `kind` says: that the part must be repaired, or came in open. What the file lost (a face left
/// out, a part not imported) stays true of the import.
fn mended_by_repair(kind: IssueKind, closed: bool) -> bool {
    match kind {
        IssueKind::NeedsRepair => true,
        IssueKind::ImportedAsSurfaces | IssueKind::OpenBody => closed,
        _ => false,
    }
}

/// The (import feature, STEP item) pairs a body's faces were read from.
pub(crate) fn imported_items(body: &kernel::Body) -> BTreeSet<Part> {
    body.face_sources()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|s| match s {
            FaceSource::Imported { item, producer: Some(producer), .. } => Some((*producer, *item)),
            _ => None,
        })
        .collect()
}

/// The components holding `issue`'s part, one per place the file puts it (several places can
/// share one): `top`, the import's own component, when the issue names none.
fn holders(doc: &Document, top: u64, issue: &ImportIssue, single_root: bool) -> BTreeSet<u64> {
    let mut out: BTreeSet<u64> = issue.paths.iter().map(|path| holder(doc, top, path, single_root)).collect();
    if out.is_empty() {
        out.insert(top);
    }
    out
}

/// The component the import made for the product at `path` (root first) under `top`, the
/// import's own component, or the nearest one above it that was made. With `single_root` the
/// file's one root product is `top` itself, so the path's first name is passed over; otherwise
/// each root product is a component below `top`.
fn holder(doc: &Document, top: u64, path: &[String], single_root: bool) -> u64 {
    let below = if single_root { path.get(1..).unwrap_or_default() } else { path };
    let mut at = top;
    for name in below {
        let name = name.trim();
        match doc.components.iter().find(|c| c.parent == at && c.id != at && c.name == name) {
            Some(child) => at = child.id,
            None => break,
        }
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_part_that_was_not_imported_marks_the_nearest_component_made_for_it() {
        let mut doc = Document::default();
        let top = doc.add_component(Some("Printer"), 0).unwrap();
        let frame = doc.add_component(Some("Frame"), top).unwrap();
        // One root product is the import's own component; the parts below it are its children.
        assert_eq!(holder(&doc, top, &path(&["Printer", "Frame"]), true), frame);
        // Several root products are each a component below it.
        assert_eq!(holder(&doc, top, &path(&["Frame"]), false), frame);
        // A product the import made no component for (its only part failed): the one above.
        assert_eq!(holder(&doc, top, &path(&["Printer", "Frame", "Bracket"]), true), frame);
        assert_eq!(holder(&doc, top, &path(&["Printer", "Fan"]), true), top);
        assert_eq!(holder(&doc, top, &[], true), top);
        assert_eq!(holder(&doc, top, &[], false), top);
    }

    /// A root product whose child has its name: the root is passed over by the report's flag,
    /// not by whether a child's name matches.
    #[test]
    fn a_root_named_as_its_child_is_passed_over() {
        let mut doc = Document::default();
        let top = doc.add_component(Some("Imported"), 0).unwrap();
        let housing = doc.add_component(Some("Housing"), top).unwrap();
        let bracket = doc.add_component(Some("Bracket"), housing).unwrap();
        assert_eq!(holder(&doc, top, &path(&["Housing", "Housing", "Bracket"]), true), bracket);
        assert_eq!(holder(&doc, top, &path(&["Housing", "Bracket"]), false), bracket);
    }

    /// A part placed under two assemblies, whose only product failed: both assemblies are marked.
    #[test]
    fn a_part_not_imported_marks_every_component_it_is_placed_in() {
        let mut doc = Document::default();
        let top = doc.add_component(Some("Imported"), 0).unwrap();
        let left = doc.add_component(Some("Left"), top).unwrap();
        let right = doc.add_component(Some("Right"), top).unwrap();
        let issue = ImportIssue {
            kind: IssueKind::NotImported,
            item: Some(7),
            part: "Pin".into(),
            paths: vec![path(&["Root", "Left", "Pin"]), path(&["Root", "Right", "Pin"])],
            faces: 0,
            times: 2,
            detail: "solid 'Pin': not imported".into(),
        };
        assert_eq!(holders(&doc, top, &issue, true), BTreeSet::from([left, right]));
        let file = ImportIssue { kind: IssueKind::File, item: None, paths: Vec::new(), ..issue };
        assert_eq!(holders(&doc, top, &file, true), BTreeSet::from([top]));
    }

    #[test]
    fn body_issues_reports_unresolved_repair_defect_and_clears_when_resolved() {
        let model = Model::default();
        use kernel::api::Vec3;
        let solid = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let mut body = ModelBody::new("Part".into(), solid, 1);
        assert!(body_issues(&model, &body).is_empty());

        body.repair_issue = Some(std::sync::Arc::new(ImportIssue {
            kind: IssueKind::NeedsRepair,
            item: None,
            part: "Part".into(),
            paths: Vec::new(),
            faces: 0,
            times: 1,
            detail: "solid 'Part': needs repair before it can be modelled: SMLib's check fails it: 2 failed tests".into(),
        }));
        let issues = body_issues(&model, &body);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, IssueKind::NeedsRepair);

        body.repair_issue = None;
        assert!(body_issues(&model, &body).is_empty());
    }

    #[test]
    fn kernel_body_import_issues_attributes_each_lump_separately() {
        use kernel::api::Vec3;
        use std::sync::Arc;

        let healthy = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let defective = kernel::box_solid(Vec3::new(30.0, 0.0, 0.0), Vec3::new(40.0, 10.0, 10.0)).unwrap();
        let inputs = [
            kernel::NativeRecordBody { name: "Healthy".into(), body: &healthy, issues: Vec::new() },
            kernel::NativeRecordBody {
                name: "Defective".into(),
                body: &defective,
                issues: vec![ImportIssue {
                    kind: IssueKind::FaceLeftOut,
                    item: Some(2),
                    part: "Defective".into(),
                    paths: Vec::new(),
                    faces: 1,
                    times: 1,
                    detail: "solid 'Defective': left out 1 face".into(),
                }],
            },
        ];
        let (records, _) = kernel::records_from_bodies("Subasm", &inputs).unwrap();

        let mut doc = Document::new("lump-attribution");
        let kind = crate::FeatureKind::Import {
            file: "subasm.sc".into(),
            step: Arc::from(""),
            components: Vec::new(),
            skip: Vec::new(),
            records: Some(records),
            body_index: None,
        };
        doc.add_feature(kind, Some("ImportSubasm")).unwrap();
        let mut model = Model::default();
        model.evaluate(&doc);
        assert_eq!(model.state().bodies.len(), 2);
        let b0 = &model.state().bodies[0].body;
        let b1 = &model.state().bodies[1].body;

        // Disconnected Join combines both bodies into one multi-lump body whose lumps carry
        // distinct FaceSource::Imported items.
        let joined = kernel::boolean(b0, b1, kernel::BoolOp::Union).unwrap().unwrap();
        let lumps = joined.lumps().unwrap();
        assert_eq!(lumps.len(), 2);

        let mut per_lump: Vec<Vec<&ImportIssue>> = lumps.iter().map(|l| kernel_body_import_issues(&model, l)).collect();
        per_lump.sort_by_key(|v| v.len());
        assert!(per_lump[0].is_empty());
        assert_eq!(per_lump[1].len(), 1);
        assert_eq!(per_lump[1][0].item, Some(2));
    }

    /// A note filed as a repair still asks for attention where it says something is left to do.
    #[test]
    fn a_note_of_a_repair_needs_attention_only_where_something_is_left_to_do() {
        let note = |kind, detail: &str| ImportIssue {
            kind,
            item: Some(1),
            part: String::new(),
            paths: Vec::new(),
            faces: 0,
            times: 1,
            detail: detail.into(),
        };
        assert!(!needs_attention(&note(IssueKind::Repaired, "solid 'T': 1 seam edges added to faces that wind around their surface")));
        // The STEP reader's words, which its own test holds too.
        assert!(needs_attention(&note(IssueKind::Repaired, "solid 'T': face #9: its loops touch at (10, 5, 0) mm and are left as written: ")));
        assert!(needs_attention(&note(IssueKind::Repaired, "`T` keeps the shape it had: read again, the file gave nothing")));
        assert!(needs_attention(&note(IssueKind::NeedsRepair, "")));
    }
}
