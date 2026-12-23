//! What is wrong with the geometry an import brought in, by the body or component it concerns.
//!
//! A STEP import notes what it could not read or had to repair, part by part (the file's solid
//! item: [`kernel::ImportIssue::item`]). A body keeps the item it was read from on its faces
//! ([`kernel::FaceSource::Imported`], with the import feature as producer), so each note finds
//! the body made of that part, and every placement shows the same body. A part that was not
//! imported has no body: its note goes to the component that holds it, or the nearest one above
//! it that the import made (a component whose only part failed is not made), at every place the
//! file puts it.

use std::collections::{BTreeMap, BTreeSet};

use crate::{Document, Model, ModelBody, kernel};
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
        for issue in report.issues.iter().filter(|i| lost_kind(i.kind)) {
            for at in holders(doc, feature.component, issue, report.single_root) {
                out.entry(at).or_default().push(issue);
            }
        }
    }
    out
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

/// The (import feature, STEP item) pairs a body's faces were read from.
pub(crate) fn imported_items(body: &kernel::Body) -> BTreeSet<(u64, u64)> {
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
}

#[cfg(test)]
mod attention_tests {
    use super::*;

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
