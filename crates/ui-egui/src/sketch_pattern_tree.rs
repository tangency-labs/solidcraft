//! Sketch patterns are children of their sketch, rather than separate timeline features.

use serde_json::json;
use solidcraft_engine::{Sel, sketch::SketchPatternKind};

use crate::{
    SolveApp,
    browser::{Row, Spec, node_row},
    ui_kit::browser::Rows,
};

pub(crate) fn has_patterns(app: &SolveApp, sketch: u64) -> bool {
    app.session.doc.sketch(sketch).is_ok_and(|sk| !sk.patterns.is_empty())
}

/// A pattern's name as its row shows it: "Rectangular Pattern 3".
fn label(kind: &SketchPatternKind, id: &str) -> String {
    let name = match kind {
        SketchPatternKind::Rectangular { .. } => "Rectangular Pattern",
        SketchPatternKind::Circular { .. } => "Circular Pattern",
    };
    format!("{} {}", solidcraft_ui_text::tr_label(name), id.strip_prefix("pat").unwrap_or(id))
}

/// The row name of a pattern of the active sketch, or its id once the pattern is gone.
pub(crate) fn active_label(s: &solidcraft_engine::Session, id: &str) -> String {
    let sketch = s.active_sketch.and_then(|sketch| s.doc.sketch(sketch).ok());
    sketch.and_then(|sk| sk.patterns.iter().find(|p| p.id == id).map(|p| label(&p.kind, id))).unwrap_or_else(|| id.to_string())
}

/// One pattern row of a sketch, as the Browser and the vertical feature history list it.
struct Pattern {
    id: String,
    label: String,
    icon: &'static str,
    selected: bool,
    /// What a click on it selects while its sketch is edited: the copies, not the sources.
    copies: Vec<Sel>,
}

/// The sketch's patterns, from the stored document, so rolled-back sketches retain their
/// children without showing preview-only copies.
fn patterns(app: &SolveApp, sketch: u64) -> Vec<Pattern> {
    let sk = app.session.doc.sketch(sketch).ok();
    let patterns: Vec<_> = sk.map(|sk| sk.patterns.clone()).unwrap_or_default();
    let active = app.session.active_sketch == Some(sketch);
    patterns
        .into_iter()
        .map(|pattern| {
            let icon = match pattern.kind {
                SketchPatternKind::Rectangular { .. } => "sketch_rect_pattern",
                SketchPatternKind::Circular { .. } => "sketch_circ_pattern",
            };
            let label = label(&pattern.kind, &pattern.id);
            // A pattern carried by a closed group is selected with its whole group so Delete
            // cannot tear part of the closed group apart; otherwise selecting the row picks only
            // copies (not sources).
            let mut copies: Vec<_> = if let Some(group) = sk.and_then(|sk| sk.group_carrying_pattern(&pattern.id)) {
                group.curves.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }).collect()
            } else {
                let sources: std::collections::BTreeSet<_> = pattern.entities.iter().collect();
                pattern
                    .instances
                    .iter()
                    .flat_map(|instance| &instance.curves)
                    .map(|id| Sel::SketchCurve { id: id.clone(), sketch: None })
                    .chain(
                        pattern
                            .instances
                            .iter()
                            .flat_map(|instance| &instance.points)
                            .filter(|(source, _)| sources.contains(source))
                            .map(|(_, id)| Sel::SketchPoint { id: id.clone() }),
                    )
                    .collect()
            };
            // A pattern with no copies (a count of 1) has nothing to select, so its row selects the
            // pattern itself, which Delete then removes (#12081).
            if copies.is_empty() {
                copies.push(Sel::SketchPattern { id: pattern.id.clone() });
            }
            let selected = active && copies.iter().all(|copy| app.session.selection.contains(copy));
            Pattern { id: pattern.id.clone(), label, icon, selected, copies }
        })
        .collect()
}

/// A pattern row clicked or double-clicked: a double-click opens the sketch (its placement's
/// component active) and the pattern's editor (or Edit Group Contents when held inside a closed
/// group); a click gives its profiles to an open dialog that takes them, else selects the copies
/// while the sketch is edited, else the sketch.
fn act(app: &mut SolveApp, sketch: u64, occurrence: Option<(u64, &[u64])>, pattern: Pattern, double: bool, clicked: bool) {
    if double {
        if let Some((component, path)) = occurrence {
            let _ = app.run("component.activate", json!({"component":component,"occurrence":path.last(),"path":path}));
        }
        app.edit_sketch(sketch);
        if app.session.active_sketch == Some(sketch) {
            let holding = app.session.doc.sketch(sketch).ok().and_then(|sk| sk.group_carrying_pattern(&pattern.id).map(|b| b.id.clone()));
            if let Some(group) = holding {
                crate::sketch_group_tree::edit_contents(app, &group);
            } else {
                crate::sketch_modify_ui::edit_pattern(app, &pattern.id);
            }
        }
    } else if clicked {
        if crate::browser::pick_pattern_into_dialog(app, sketch, &pattern.id) {
            return;
        }
        let items = if app.session.active_sketch == Some(sketch) { pattern.copies } else { vec![Sel::Feature { id: sketch }] };
        crate::browser::let_go_of_picks(app);
        let _ = app.run("select.set", json!({"items":items}));
    }
}

/// The patterns under their sketch in the Browser. `dim`: the sketch is hidden (or a placement
/// above it), so its patterns fade with it.
pub(crate) fn browser_rows(app: &mut SolveApp, rows: &mut Rows<'_>, sketch: u64, depth: usize, occurrence: Option<(u64, &[u64])>, dim: bool) {
    let patterns = patterns(app, sketch);
    let key = |pattern: &Pattern| format!("pattern:{sketch}:{}:{}", crate::sketch_group_tree::placement_key(occurrence), pattern.id);
    let range: Vec<(String, Vec<Sel>)> = patterns.iter().map(|p| (key(p), p.copies.clone())).collect();
    for pattern in patterns {
        let key = key(&pattern);
        let response = node_row(
            rows,
            Spec { key: &key, item: true, class: crate::browser::class::SKETCH_PATTERN, ..Default::default() },
            Row { depth, icon: pattern.icon, label: &pattern.label, name: true, selected: pattern.selected, dim, ..Default::default() },
        );
        if let Some(rect) = response.rect {
            crate::scenario::publish_handle(&format!("browser:sketch-pattern:{sketch}:{}", pattern.id), rect.center());
        }
        let ranged = response.clicked && !response.double && crate::sketch_group_tree::select_range(app, sketch, response.how.as_ref(), &range);
        act(app, sketch, occurrence, pattern, response.double, response.clicked && !ranged);
    }
}

/// The patterns under their sketch in the vertical feature history.
pub(crate) fn rows(app: &mut SolveApp, ui: &mut egui::Ui, sketch: u64, depth: usize, scope: &str, occurrence: Option<(u64, &[u64])>, dim: bool) {
    for pattern in patterns(app, sketch) {
        let response = crate::ui_kit::tree_row(
            ui,
            ui.scope_id().with(("sketch_pattern", sketch, &pattern.id)),
            &Row { depth, icon: pattern.icon, label: &pattern.label, name: true, selected: pattern.selected, dim, ..Default::default() },
        );
        if let Some(rect) = response.rect {
            crate::scenario::publish_handle(&format!("{scope}:sketch-pattern:{sketch}:{}", pattern.id), rect.center());
        }
        act(app, sketch, occurrence, pattern, response.double, response.clicked);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dialogs::Kind, scenario::Harness, sketch_modify_ui::Mod};

    fn harness(left_history: bool) -> (Harness, u64, String, String) {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.ui.show_browser = true;
        h.app.run("view.history_layout", json!({"dock":if left_history { "left" } else { "bottom" }})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY","name":"Patterned Sketch"})).unwrap();
        let sketch = h.app.session.active_sketch.unwrap();
        h.app.run("sketch.line", json!({"points":[[10,5],[15,5]],"ids":["source"]})).unwrap();
        let rectangular = h
            .app
            .run("sketch.pattern.rectangular", json!({"entities":["source"],"count":4,"spacing":20,"alignment":"center","reversed":true}))
            .unwrap();
        let circular = h.app.run("sketch.pattern.circular", json!({"entities":["source"],"center":"origin","count":3})).unwrap();
        h.app.finish_sketch();
        h.frames(6);
        (h, sketch, rectangular["pattern"].as_str().unwrap().into(), circular["pattern"].as_str().unwrap().into())
    }

    #[test]
    fn browser_patterns_fold_with_the_sketch_and_double_click_opens_the_saved_editor() {
        let (mut h, sketch, rectangular, circular) = harness(false);
        let handle = format!("browser:sketch-pattern:{sketch}:{rectangular}");
        let child = crate::scenario::handle_at(&handle).unwrap();
        let parent = crate::scenario::handle_at("row:Patterned Sketch").unwrap();
        assert!(child.y > parent.y, "patterns belong below their sketch");
        assert!(crate::scenario::handle_at(&format!("browser:sketch-pattern:{sketch}:{circular}")).is_some());
        h.step(&json!({"click":{"handle":"fold:Patterned Sketch"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at(&handle).is_none());
        h.step(&json!({"click":{"handle":"fold:Patterned Sketch"}})).unwrap();
        // Let the fold clicks leave egui's triple-click interval before double-clicking a child.
        h.frames(40);
        h.step(&json!({"click":{"handle":handle},"double":true})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.active_sketch, Some(sketch), "selection={:?}, status={:?}", h.app.session.selection, h.app.status);
        let dialog = h.app.dialog.as_ref().unwrap();
        assert_eq!(dialog.extra["pattern"], rectangular);
        assert!(matches!(&dialog.kind, Kind::SketchModify(Mod::PatternRect { count, reversed: true, .. }) if count == "4"));
    }

    /// #18704: with Extrude open, a click on a pattern's row picks the profiles of its source and
    /// copies, without the outline round them, beside those already picked.
    #[test]
    fn a_pattern_row_gives_its_profiles_to_extrude() {
        for left_history in [false, true] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.ui.show_browser = true;
            h.app.run("view.history_layout", json!({"dock":if left_history { "left" } else { "bottom" }})).unwrap();
            h.app.run("sketch.create", json!({"plane":"XY","name":"Patterned Sketch"})).unwrap();
            let sketch = h.app.session.active_sketch.unwrap();
            h.app.run("sketch.rectangle.two_point", json!({"p0":[-10,-10],"p1":[110,40]})).unwrap();
            h.app.run("sketch.circle.center", json!({"center":[0,0],"radius":4})).unwrap();
            let source = h.app.session.doc.sketch(sketch).unwrap().curves.last().unwrap().id.clone();
            let pattern = h.app.run("sketch.pattern.rectangular", json!({"entities":[source],"count":4,"spacing":20})).unwrap();
            h.app.run("sketch.circle.center", json!({"center":[0,25],"radius":4})).unwrap();
            h.app.finish_sketch();
            h.frames(6);
            let picked = |h: &Harness| -> Vec<Sel> { h.app.dialog.as_ref().unwrap().inputs[0].items.clone() };
            let round = |h: &Harness, picks: &[Sel]| {
                let state = h.app.session.model.state();
                let ss = state.sketch(sketch).unwrap();
                picks.iter().all(|x| matches!(x, Sel::Profile { index, .. } if ss.profiles[*index].outer_curves.len() == 1))
            };
            h.app.start("solid.extrude");
            h.frames(6);
            assert!(picked(&h).is_empty(), "several profiles: none is picked for the user");
            let scope = if left_history { "timeline" } else { "browser" };
            let handle = format!("{scope}:sketch-pattern:{sketch}:{}", pattern["pattern"].as_str().unwrap());
            h.step(&json!({"click":{"handle":handle}})).unwrap();
            h.frames(3);
            let four = picked(&h);
            assert_eq!(four.len(), 4, "{four:?}");
            assert!(round(&h, &four), "the circles, not the outline: {four:?}");
            // Another click on the row, much later, takes nothing away and adds nothing twice.
            h.frames(40);
            h.step(&json!({"click":{"handle":handle}})).unwrap();
            h.frames(3);
            assert_eq!(picked(&h), four);
        }
    }

    #[test]
    fn left_history_lists_both_pattern_kinds_and_tracks_deletion_and_undo() {
        let (mut h, sketch, rectangular, circular) = harness(true);
        let handle = format!("timeline:sketch-pattern:{sketch}:{circular}");
        assert!(crate::scenario::handle_at(&format!("timeline:sketch-pattern:{sketch}:{rectangular}")).is_some());
        assert!(crate::scenario::handle_at(&handle).is_some());
        h.step(&json!({"click":{"handle":"timeline-sketch-fold:Patterned Sketch"}})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at(&handle).is_none());
        h.step(&json!({"click":{"handle":"timeline-sketch-fold:Patterned Sketch"}})).unwrap();
        h.frames(40);
        h.step(&json!({"click":{"handle":handle},"double":true})).unwrap();
        h.frames(3);
        assert!(matches!(h.app.dialog.as_ref().unwrap().kind, Kind::SketchModify(Mod::PatternCirc { .. })));
        assert_eq!(h.app.dialog.as_ref().unwrap().extra["pattern"], circular);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.app.run("sketch.delete", json!({"entities":["source"]})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at(&handle).is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(3);
        assert!(crate::scenario::handle_at(&handle).is_some());
    }

    /// #39672: deleting one copy says that the pattern was released, with Undo beside it.
    #[test]
    fn deleting_a_copy_says_that_the_pattern_was_released() {
        let (mut h, sketch, rectangular, _) = harness(false);
        h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
        let pattern = h.app.session.doc.sketch(sketch).unwrap().patterns.iter().find(|p| p.id == rectangular).unwrap().clone();
        let copy = pattern.instances.iter().flat_map(|i| &i.curves).find(|c| *c != "source").unwrap().clone();
        crate::delete::request(&mut h.app, json!({"items":[{"type":"sketch_curve","id":copy}]}));
        h.settle();
        let (said, _, error) = h.app.status.clone().expect("a status message");
        assert!(said.contains("pattern was released") && !error && h.app.status_undo, "{said}");
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.sketch(sketch).unwrap().patterns.contains(&pattern), "Undo brings the pattern back");

        // A check of what a delete would do changes nothing, so it says nothing of the kind.
        let items = json!([{"type":"sketch_curve","id":copy}, {"type":"axis","name":"X"}]);
        let steps = h.app.session.undo.len();
        let dry = h.app.run("selection.delete", json!({"items":items,"dry_run":true})).unwrap();
        assert!(dry.get("released_patterns").is_none(), "{dry}");
        assert_eq!(h.app.session.undo.len(), steps);
        let said = h.app.status.as_ref().is_some_and(|(said, ..)| said.contains("released"));
        assert!(!h.app.status_undo && !said, "{:?}", h.app.status);

        // With something that can't be deleted, both are said, and Undo stays on offer.
        crate::delete::request(&mut h.app, json!({"items":items}));
        h.settle();
        let (said, _, error) = h.app.status.clone().expect("a status message");
        assert!(said.contains("pattern was released") && said.contains("deleted; ") && !error && h.app.status_undo, "{said}");
    }

    /// Trim and a Trim drag of one copy, and Break of a copied circle, say that the pattern was
    /// released, with Undo beside it.
    #[test]
    fn cutting_a_copy_says_that_the_pattern_was_released() {
        for command in ["sketch.trim", "sketch.trim.path", "sketch.break"] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
            let sketch = h.app.session.active_sketch.unwrap();
            if command == "sketch.break" {
                h.app.run("sketch.circle.center", json!({"center":[0,4],"radius":4})).unwrap();
            } else {
                h.app.run("sketch.line", json!({"points":[[0,0],[0,10]]})).unwrap();
            }
            let source = h.app.session.doc.sketch(sketch).unwrap().curves[0].id.clone();
            h.app.run("sketch.pattern.rectangular", json!({"entities":[source],"count":3,"spacing":20})).unwrap();
            h.app.run("sketch.line", json!({"points":[[15,5],[25,5]],"ids":["across"]})).unwrap();
            let pattern = h.app.session.doc.sketch(sketch).unwrap().patterns[0].clone();
            let copy = pattern.instances.iter().find(|i| i.index == [1, 0]).unwrap().curves[0].clone();
            let params = match command {
                "sketch.trim.path" => json!({"points":[[18,8],[22,8]]}),
                _ => json!({"curve":copy,"at":[20,8]}),
            };
            if command == "sketch.trim.path" {
                let mut dry = params.clone();
                dry["dry_run"] = json!(true);
                h.app.run(command, dry).unwrap();
                assert!(!h.app.status_undo, "a dry run releases nothing: {:?}", h.app.status);
            }
            h.app.run(command, params).unwrap();
            let (said, _, error) = h.app.status.clone().expect("a status message");
            assert!(said.contains("pattern was released") && !error && h.app.status_undo, "{command}: {said}");
            h.app.run("edit.undo", json!({})).unwrap();
            assert!(h.app.session.doc.sketch(sketch).unwrap().patterns.contains(&pattern), "{command}: Undo brings the pattern back");

            // With a drawing open, Undo goes through the drawing's steps: said without the button.
            if command == "sketch.trim" {
                h.app.run("sketch.finish", json!({})).unwrap();
                h.app.run("drawing.create", json!({})).unwrap();
                h.app.run(command, json!({"sketch":sketch,"curve":copy,"at":[20,8]})).unwrap();
                let (said, ..) = h.app.status.clone().expect("a status message");
                assert!(said.contains("pattern was released") && !h.app.status_undo, "{said}");
            }
        }
    }

    /// #39672: a pattern with fewer copies says how many constraints and dimensions went with them.
    #[test]
    fn fewer_copies_say_what_went_with_them() {
        let (mut h, sketch, rectangular, _) = harness(false);
        h.app.run("sketch.edit", json!({"sketch":sketch})).unwrap();
        let pattern = h.app.session.doc.sketch(sketch).unwrap().patterns.iter().find(|p| p.id == rectangular).unwrap().clone();
        let copy = pattern.instances.iter().max_by_key(|i| i.index).unwrap().curves[0].clone();
        h.app.run("sketch.line", json!({"points":[[0,30],[5,40]],"ids":["tied"]})).unwrap();
        h.app.run("sketch.constraint.parallel", json!({"a":"tied","b":copy})).unwrap();
        h.app.run("sketch.pattern.rectangular", json!({"pattern":rectangular,"count":2})).unwrap();
        let (said, _, error) = h.app.status.clone().expect("a status message");
        assert!(said.contains("Copies of the sketch pattern were removed") && said.ends_with('1') && !error && h.app.status_undo, "{said}");
    }

    #[test]
    fn deleting_a_pattern_row_preserves_sources_and_other_patterns() {
        for left_history in [false, true] {
            for circular in [false, true] {
                for entities in [json!(["source"]), json!(["marker"]), json!(["source", "marker"])] {
                    let mut h = Harness::new();
                    h.app.home.open = false;
                    h.app.ui.show_browser = true;
                    h.app.run("view.history_layout", json!({"dock":if left_history { "left" } else { "bottom" }})).unwrap();
                    h.app.run("sketch.create", json!({"plane":"XY","name":"Patterned Sketch"})).unwrap();
                    let sketch = h.app.session.active_sketch.unwrap();
                    h.app.run("sketch.line", json!({"points":[[10,5],[15,5]],"ids":["source"]})).unwrap();
                    h.app.run("sketch.point", json!({"point":[10,10],"id":"marker"})).unwrap();
                    h.app.run("sketch.constraint.fix", json!({"entities":["source","marker"]})).unwrap();
                    let sibling = h.app.run("sketch.pattern.rectangular", json!({"entities":entities,"count":2,"spacing":50})).unwrap();
                    let command = if circular { "sketch.pattern.circular" } else { "sketch.pattern.rectangular" };
                    let params = if circular {
                        json!({"entities":entities,"count":3,"center":"origin"})
                    } else {
                        json!({"entities":entities,"count":3,"spacing":20})
                    };
                    let target = h.app.run(command, params).unwrap();
                    let sk = h.app.session.doc.sketch(sketch).unwrap();
                    let pattern = sk.patterns.iter().find(|p| p.id == target["pattern"]).unwrap().clone();
                    let before = serde_json::to_value(sk).unwrap();
                    h.frames(6);
                    let scope = if left_history { "timeline" } else { "browser" };
                    h.step(&json!({"click":{"handle":format!("{scope}:sketch-pattern:{sketch}:{}", pattern.id)}})).unwrap();
                    h.step(&json!({"key":"Delete"})).unwrap();
                    h.frames(3);

                    let sk = h.app.session.doc.sketch(sketch).unwrap();
                    assert!(sk.curve_index("source").is_some(), "source curve lost: {scope}, {command}, {entities}");
                    assert!(sk.point_index("marker").is_some(), "source point lost: {scope}, {command}, {entities}");
                    assert_eq!(sk.patterns.len(), 1, "only the selected pattern should go");
                    assert_eq!(sk.patterns[0].id, sibling["pattern"]);
                    for instance in &pattern.instances {
                        assert!(instance.curves.iter().all(|id| sk.curve_index(id).is_none()));
                        assert!(instance.points.iter().all(|(_, id)| sk.point_index(id).is_none()));
                        assert!(instance.constraints.iter().all(|id| sk.constraints.iter().all(|c| &c.id != id)));
                    }
                    let report = h.app.run("sketch.inspect", json!({})).unwrap();
                    assert_eq!(report["dof"], 0, "fixed sources and the surviving pattern stay constrained");
                    let after = serde_json::to_value(h.app.session.doc.sketch(sketch).unwrap()).unwrap();
                    h.app.run("edit.undo", json!({})).unwrap();
                    assert_eq!(serde_json::to_value(h.app.session.doc.sketch(sketch).unwrap()).unwrap(), before);
                    h.app.run("edit.redo", json!({})).unwrap();
                    assert_eq!(serde_json::to_value(h.app.session.doc.sketch(sketch).unwrap()).unwrap(), after);
                }
            }
        }
    }

    /// #12081: a rectangular pattern with a count of 1 has no copies. Its row still selects the
    /// pattern, and Delete removes the pattern while the source line stays.
    #[test]
    fn a_pattern_row_without_copies_selects_and_deletes_the_pattern() {
        for left_history in [false, true] {
            let mut h = Harness::new();
            h.app.home.open = false;
            h.app.ui.show_browser = true;
            h.app.run("view.history_layout", json!({"dock": if left_history { "left" } else { "bottom" }})).unwrap();
            h.app.run("sketch.create", json!({"plane":"XY","name":"Patterned Sketch"})).unwrap();
            let sketch = h.app.session.active_sketch.unwrap();
            h.app.run("sketch.line", json!({"points":[[10,5],[15,5]],"ids":["source"]})).unwrap();
            let single = h.app.run("sketch.pattern.rectangular", json!({"entities":["source"],"count":1,"spacing":20})).unwrap();
            let single = single["pattern"].as_str().unwrap().to_string();
            let sibling = h.app.run("sketch.pattern.rectangular", json!({"entities":["source"],"count":2,"spacing":20})).unwrap();
            let sk = h.app.session.doc.sketch(sketch).unwrap();
            assert!(sk.patterns.iter().find(|p| p.id == single).unwrap().instances.is_empty(), "a count of 1 makes no copies");
            let before = serde_json::to_value(sk).unwrap();
            h.frames(6);

            let scope = if left_history { "timeline" } else { "browser" };
            h.step(&json!({"click":{"handle":format!("{scope}:sketch-pattern:{sketch}:{single}")}})).unwrap();
            h.frames(2);
            assert!(!h.app.session.selection.is_empty(), "{scope}: clicking the row selects the pattern");
            h.step(&json!({"key":"Delete"})).unwrap();
            h.frames(3);

            let sk = h.app.session.doc.sketch(sketch).unwrap();
            assert!(sk.curve_index("source").is_some(), "{scope}: the source line stays");
            assert_eq!(sk.patterns.len(), 1, "{scope}: only the selected pattern goes");
            assert_eq!(sk.patterns[0].id, sibling["pattern"]);
            assert!(crate::scenario::handle_at(&format!("{scope}:sketch-pattern:{sketch}:{single}")).is_none());
            h.app.run("edit.undo", json!({})).unwrap();
            assert_eq!(serde_json::to_value(h.app.session.doc.sketch(sketch).unwrap()).unwrap(), before, "{scope}: undo restores the pattern");
        }
    }

    /// Where a text starts, drawn inside `within`.
    fn text_left(h: &Harness, text: &str, within: egui::Rect) -> f32 {
        let mut at = None;
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |s| {
                if let egui::Shape::Text(t) = s
                    && t.galley.text() == text
                    && within.contains(t.pos + t.galley.rect.center().to_vec2())
                {
                    at = Some(t.pos.x + t.galley.rect.left());
                }
            });
        }
        at.unwrap_or_else(|| panic!("{text} in {within:?}"))
    }

    /// #8718: in the vertical History a sketch's pattern rows step in from the sketch's name as far
    /// as they do in the browser, with the eye at the rows' end.
    #[test]
    fn left_history_patterns_step_in_from_their_sketch_like_the_browser() {
        let (mut h, sketch, rectangular, _) = harness(true);
        let label = format!("{} {}", solidcraft_ui_text::tr_label("Rectangular Pattern"), rectangular.strip_prefix("pat").unwrap_or(&rectangular));
        h.frame();
        let browser = crate::scenario::rect_of("browser:card").unwrap();
        let in_browser = text_left(&h, &label, browser) - text_left(&h, "Patterned Sketch", browser);
        let sketch_row = crate::scenario::rect_of("history:feature:Patterned Sketch").unwrap();
        let pattern_y = crate::scenario::handle_at(&format!("timeline:sketch-pattern:{sketch}:{rectangular}")).unwrap().y;
        let pattern_row = egui::Rect::from_x_y_ranges(sketch_row.x_range(), pattern_y - 8.0..=pattern_y + 8.0);
        let in_history = text_left(&h, &label, pattern_row) - text_left(&h, "Patterned Sketch", sketch_row);
        assert!((in_history - in_browser).abs() <= 2.0, "History steps in {in_history}, the browser {in_browser}");
    }
}
