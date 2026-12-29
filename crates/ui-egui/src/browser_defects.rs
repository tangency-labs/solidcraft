//! A body or component whose geometry came in from an import with flaws: the warning mark at
//! the end of its Browser row and what its tooltip says (`solidcraft_doc::import_defects`). A body
//! whose flaws leave nothing to do has the tooltip alone.
use std::collections::{BTreeMap, BTreeSet};

use solidcraft_engine::doc::import_defects;
use solidcraft_engine::doc::kernel::ImportIssue;
use solidcraft_engine::doc::{Document, Model, ModelBody};

use crate::ui_kit::StatusTip;

/// What a body's row says about the flaws its import or partial repair noted in the part.
/// `None` when none remain. Without a [`StatusTip::warning`] when none leaves anything to do
/// ([`import_defects::needs_attention`]): the row then has no mark, and its tooltip lists them.
pub(crate) fn body_tip(model: &Model, body: &ModelBody) -> Option<StatusTip> {
    let issues = import_defects::body_issues(model, body);
    if issues.is_empty() {
        return None;
    }
    if issues.iter().any(|i| import_defects::needs_attention(i)) || crate::refused_part::needs_repair(model, body) {
        return Some(tip(&body.name, tr!("browser.defect_body").to_string(), &issues));
    }
    let noted = tip(&body.name, String::new(), &issues);
    Some(StatusTip { warning: None, tail: format!("{}\n{}", tr!("browser.defect_noted"), noted.tail), ..noted })
}

/// [`body_tip`], with what the new geometry kernel would change about the body
/// ([`crate::kernel_notice::body_warning`]) after it.
pub(crate) fn body_row_tip(app: &crate::SolveApp, body: &ModelBody) -> Option<StatusTip> {
    let tip = body_tip(&app.session.model, body);
    let Some(why) = crate::kernel_notice::body_warning(app, body) else { return tip };
    let tip = tip.unwrap_or_else(|| StatusTip { head: body.name.clone(), error: None, warning: None, tail: String::new() });
    let warning = tip.warning.map_or(why.clone(), |own| format!("{own}\n{why}"));
    Some(StatusTip { warning: Some(warning), ..tip })
}

/// What each component's row says about the parts of it its import could not bring in, by
/// component id.
pub(crate) fn component_tips(doc: &Document, model: &Model) -> BTreeMap<u64, StatusTip> {
    import_defects::component_import_issues(doc, model)
        .into_iter()
        .filter_map(|(id, issues)| {
            let name = &doc.components.iter().find(|c| c.id == id)?.name;
            let parts = issues.iter().map(|i| i.item).collect::<BTreeSet<_>>().len();
            let key = if parts == 1 { "browser.defect_lost_one" } else { "browser.defect_lost_other" };
            let warning = solidcraft_ui_text::format(key, &[("count", &parts.to_string())]);
            Some((id, tip(name, warning, &issues)))
        })
        .collect()
}

/// The row's name, the sentence, then each note as the import words it.
fn tip(head: &str, warning: String, issues: &[&ImportIssue]) -> StatusTip {
    let mut tail = tr!("import_report.details").to_string();
    for issue in issues {
        tail.push('\n');
        tail.push_str(&issue.detail);
    }
    StatusTip { head: head.to_string(), error: None, warning: Some(warning), tail }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_engine::doc::kernel::IssueKind;

    /// #37669: a part whose flaws the import repaired had the mark and the sentence of one that
    /// still needs repair.
    #[test]
    fn a_body_the_import_repaired_has_no_warning_mark_and_its_tooltip_says_what_was_done() {
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-repaired-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        // A seam edge added to the round wall, and edges 0.002 mm off their faces, which the
        // kernel's check fails.
        for (name, text) in [
            ("repaired", include_str!("../../../tests/step-regressions/cylinder_spline_rims.step")),
            ("flawed", include_str!("../../../tests/step-regressions/block_edge_off_its_face.step")),
        ] {
            let path = dir.join(format!("{name}.step"));
            std::fs::write(&path, text).unwrap();
            let id = h.app.run("file.insert_step", serde_json::json!({"path": path.to_string_lossy()})).unwrap()["feature"].as_u64().unwrap();
            h.app.session.model.result(id).and_then(|r| r.import_report.clone()).expect("import report").settled().expect("check finishes");
            h.app.session.model.settle_import_checks();
        }
        h.frames(2);
        let _ = std::fs::remove_dir_all(&dir);

        let st = h.app.session.model.state();
        let tip = |name: &str| body_tip(&h.app.session.model, st.body(name).expect(name)).expect("the import noted something");
        let (repaired, flawed) = (tip("cylinder_spline_rims"), tip("Bloco"));
        assert_eq!(repaired.warning, None);
        assert!(repaired.tail.starts_with("The import noted only small flaws in this part."), "{}", repaired.tail);
        assert!(repaired.tail.contains("1 seam edges added"), "{}", repaired.tail);
        assert_eq!(flawed.warning.as_deref(), Some("The import found problems with this part's geometry."));

        h.app.preferences.browser_components_open = true;
        h.frames(2);
        let marks: Vec<String> = crate::scenario::handles("status:warning:").into_iter().map(|(name, _)| name).collect();
        assert!(marks.iter().any(|m| m.contains("Bloco")), "{marks:?}");
        assert!(!marks.iter().any(|m| m.contains("cylinder_spline_rims")), "{marks:?}");
    }

    #[test]
    fn a_tip_names_the_row_then_says_what_the_import_found() {
        let issue = ImportIssue {
            kind: IssueKind::OpenBody,
            item: Some(7),
            part: "Bracket".into(),
            paths: Vec::new(),
            faces: 0,
            times: 1,
            detail: "solid 'Bracket': imported as an open body (the shell is not closed)".into(),
        };
        let tip = tip("Bracket", "flawed".into(), &[&issue]);
        assert_eq!(tip.head, "Bracket");
        assert_eq!(tip.warning.as_deref(), Some("flawed"));
        assert!(tip.tail.ends_with("\nsolid 'Bracket': imported as an open body (the shell is not closed)"), "{}", tip.tail);
    }
}
