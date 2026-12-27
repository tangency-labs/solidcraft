//! A body or component whose geometry came in from an import with flaws: the warning mark at
//! the end of its Browser row and what its tooltip says (`solidcraft_doc::import_defects`). A body
//! whose flaws leave nothing to do has the tooltip alone.
use std::collections::{BTreeMap, BTreeSet};

use solidcraft_engine::doc::import_defects;
use solidcraft_engine::doc::kernel::ImportIssue;
use solidcraft_engine::doc::{Document, Model, ModelBody};

use crate::ui_kit::StatusTip;

/// What a body's row says about the flaws its import or partial repair noted in the part, and
/// the faces its display leaves out (scx PF2907: a display plan can come back with faces it
/// could not mesh, drawn as holes). `None` when neither has anything to say. Without a
/// [`StatusTip::warning`] when the body is drawn whole and none of the flaws leaves anything to do
/// ([`import_defects::needs_attention`]): the row then has no mark, and its tooltip lists them.
/// `shown`: how the view's published scene shows the body ([`crate::viewport::shown_as`]).
pub(crate) fn body_tip(model: &Model, body: &ModelBody, shown: crate::viewport::Shown) -> Option<StatusTip> {
    let issues = import_defects::body_issues(model, body);
    let holes = body.display_holes();
    if issues.is_empty() && holes.is_empty() && shown == crate::viewport::Shown::Current {
        return None;
    }
    let flawed = !issues.is_empty() && (issues.iter().any(|i| import_defects::needs_attention(i)) || crate::refused_part::needs_repair(model, body));
    let mut tip = tip(&body.name, body_warning(flawed, shown), &issues);
    if !flawed && !issues.is_empty() {
        tip.tail = format!("{}\n{}", tr!("browser.defect_noted"), tip.tail);
        if holes.is_empty() && shown == crate::viewport::Shown::Current {
            tip.warning = None;
        }
    }
    with_holes(&mut tip, &holes);
    Some(tip)
}

/// The sentence a body's row warns with: the import's flaws, how the view shows it, or both
/// (t2 1218u: an imported part with flaws that is not drawn now says both); else the faces its
/// display leaves out. PF5448: drawing never makes the proved display, so a body the view
/// shows with no display of its own now is drawn as it was, or not at all; its row says which.
fn body_warning(flawed: bool, shown: crate::viewport::Shown) -> String {
    use crate::viewport::Shown;
    let display = match shown {
        Shown::Current => None,
        Shown::LastPicture => Some(tr!("browser.last_picture")),
        Shown::Missing => Some(tr!("browser.not_drawn")),
    };
    match (flawed, display) {
        (true, Some(display)) => format!("{}\n{display}", tr!("browser.defect_body")),
        (true, None) => tr!("browser.defect_body").to_string(),
        (false, Some(display)) => display.to_string(),
        (false, None) => tr!("browser.display_holes").to_string(),
    }
}

/// `tip` with a line for each face the body's display leaves out, after the import's notes,
/// each as the kernel words it (as the import's notes are).
fn with_holes(tip: &mut StatusTip, holes: &[String]) {
    for hole in holes {
        tip.tail.push('\n');
        tip.tail.push_str(hole);
    }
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

    /// A body whose display plan left a face out says so on its row, naming the face, as an
    /// import's flaw does (scx PF2907). The plan is scx's, returned with its last face refused.
    /// Test change (port, behaviour decision 98, APP-1): the row names the refused face by its
    /// number counted from 1, `last + 1` (main: its index, `last`).
    #[test]
    fn a_body_drawn_with_a_face_left_out_says_so_on_its_row() {
        use solidcraft_engine::doc::{FeatureKind, Operation, point_expr};
        let mut doc = Document::new("Block");
        let corner = point_expr(solidcraft_values::Vec3::ZERO);
        let kind = FeatureKind::Box {
            corner,
            length: "2".into(),
            width: "3".into(),
            height: "4".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        doc.add_feature(kind, None).expect("a box feature is added");
        let mut model = Model::default();
        model.evaluate(&doc);
        let body = model.state().bodies[0].clone();
        assert!(body_tip(&model, &body, crate::viewport::Shown::Current).is_none(), "a whole body says nothing");
        let tolerance = solidcraft_engine::doc::kernel::display_tolerance(body.body.size());
        let drawn = solidcraft_engine::doc::kernel::with_last_display_face_refused_for_test(|| body.body.mesh(&tolerance));
        let last = body.body.face_count() - 1;
        assert!(drawn.is_ok_and(|m| !m.tri_face.contains(&(last as u32))), "the refused face is not drawn");
        let tip = body_tip(&model, &body, crate::viewport::Shown::Current).expect("a body drawn with a hole says so");
        assert_eq!(tip.head, body.name);
        assert_eq!(tip.warning.as_deref(), Some(&*tr!("browser.display_holes")));
        assert!(tip.tail.contains(&format!("face {}: no triangles (", last + 1)), "{}", tip.tail);
    }

    /// t2 1218u: a part whose import found flaws and that the view draws from its last picture,
    /// or not at all, says both; each alone says only its own.
    #[test]
    fn a_flawed_import_not_drawn_now_says_both() {
        use crate::viewport::Shown;
        let flaw = tr!("browser.defect_body").to_string();
        for (shown, display) in [(Shown::LastPicture, tr!("browser.last_picture")), (Shown::Missing, tr!("browser.not_drawn"))] {
            assert_eq!(body_warning(true, shown), format!("{flaw}\n{display}"));
            assert_eq!(body_warning(false, shown), display.to_string());
        }
        assert_eq!(body_warning(true, Shown::Current), flaw);
        assert_eq!(body_warning(false, Shown::Current), tr!("browser.display_holes").to_string());
    }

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
        let tip = |name: &str| {
            body_tip(&h.app.session.model, st.body(name).expect(name), crate::viewport::Shown::Current).expect("the import noted something")
        };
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
