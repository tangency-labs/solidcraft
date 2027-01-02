use solidcraft_derive::json;
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_geom::paper::line::LineGroup;

use super::*;
use crate::cmd::drawing_view::tests::three_views;
use crate::drawing_scene::tests::in_the_model;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn refused(s: &mut Session, id: &str, p: Value) -> String {
    s.execute(id, &p).err().map(|e| e.to_string()).unwrap_or_else(|| panic!("{id} accepted {p}"))
}

/// A box's drawing, open, with its one A3 sheet.
fn drawing_session() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut s, "drawing.create", json!({}));
    s
}

fn sheets(s: &Session) -> Vec<Arc<Sheet>> {
    s.drawing("test").unwrap().sheets.clone()
}

fn names(s: &Session) -> Vec<String> {
    sheets(s).iter().map(|sheet| sheet.name.clone()).collect()
}

/// A new sheet follows the last, or the one named, with its paper, border and resolution and a
/// name of its own; each add is one undo step.
#[test]
fn a_new_sheet_takes_the_paper_of_the_sheet_it_follows() {
    let mut s = drawing_session();
    let steps = s.undo.len();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "dpi": 600, "size": {"standard": "a2"}}));
    let added = run(&mut s, "drawing.sheet.add", json!({}));
    let all = sheets(&s);
    assert_eq!(added["sheet"], json!(ids::encode(all[1].id)));
    assert_eq!((all[1].name.as_str(), all[1].dpi, all[1].sheet), ("Sheet 2", 600.0, all[0].sheet));
    assert_eq!(all[1].border, all[0].border);
    run(&mut s, "drawing.sheet.add", json!({"after": "Sheet 1", "name": "Details", "orientation": "portrait"}));
    assert_eq!(names(&s), ["Sheet 1", "Details", "Sheet 2"]);
    assert_eq!(sheets(&s)[1].sheet.orientation, Orientation::Portrait);
    assert_eq!(s.undo.len(), steps + 3);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(names(&s), ["Sheet 1", "Sheet 2"]);
    // After a sheet by id; an unknown one is refused.
    let first = ids::encode(sheets(&s)[0].id);
    run(&mut s, "drawing.sheet.add", json!({"after": first, "name": "Second"}));
    assert_eq!(names(&s), ["Sheet 1", "Second", "Sheet 2"]);
    assert!(refused(&mut s, "drawing.sheet.add", json!({"after": "Nowhere"})).contains("no sheet `Nowhere`"));
    // A new sheet documents nothing and leaves nothing out unless told, whatever the one it follows does.
    let source = ids::encode(s.drawing("test").unwrap().sources[0].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "documents": {"source": source}, "excluded": {"count": true}}));
    run(&mut s, "drawing.sheet.add", json!({"after": "Sheet 2"}));
    let added = sheets(&s).last().cloned().unwrap();
    assert_eq!((added.documents, added.excluded.count, added.excluded.print), (None, false, false));
    let told = json!({"documents": {"source": source, "component": 0}, "excluded": {"print": true}});
    let id = run(&mut s, "drawing.sheet.add", told)["sheet"].clone();
    let added = sheets(&s).into_iter().find(|sheet| json!(ids::encode(sheet.id)) == id).unwrap();
    assert!(added.documents.is_some() && added.excluded.print && !added.excluded.count);
}

#[test]
fn sheet_border_margins_keep_other_sides_and_the_saved_filing_width() {
    let mut s = drawing_session();
    // A company border can have a different line and grid from the ISO template.
    s.edit_drawing("test", |drawing| {
        let border = Arc::make_mut(&mut drawing.sheets[0]).border.as_mut().unwrap();
        border.drawing_border_line_mm = 0.35;
        border.grid = solidcraft_geom::drawing_sheet::GridRule::Equal { columns: 6, rows: 4 };
        Ok(())
    })
    .unwrap();
    run(&mut s, "drawing.sheet.add", json!({}));
    let before = sheets(&s);
    let steps = s.undo.len();
    let edit = json!({"sheet":"Sheet 1", "margins":{"left_mm":31.0,"bottom_mm":24.0}, "filing_margin":true});
    assert!(crate::schema::issues("drawing.sheet.set", &edit).is_empty());
    run(&mut s, "drawing.sheet.set", edit.clone());
    let after = sheets(&s);
    assert_eq!(after[1], before[1]);
    let mut expected = before[0].border.unwrap();
    expected.margins.left_mm = 31.0;
    expected.margins.bottom_mm = 24.0;
    expected.filing_margin = true;
    assert_eq!(after[0].border, Some(expected));
    // The ISO filing width is 20 mm. Switching it off must restore the separately saved 31 mm.
    assert_eq!(after[0].drawing_space().unwrap().min.x, 20.0);
    run(&mut s, "drawing.sheet.set", edit);
    assert_eq!(s.undo.len(), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sheets(&s), before);
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(sheets(&s), after);
    let inspected = run(&mut s, "drawing.inspect", json!({}));
    assert_eq!(inspected["sheets"][0]["margins"]["left_mm"], 31.0);
    assert_eq!(inspected["sheets"][0]["filing_margin"], true);
    let saved = Drawing::from_json(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
    assert_eq!(saved.sheets, after);
    run(&mut s, "drawing.sheet.set", json!({"sheet":"Sheet 1","filing_margin":false}));
    assert_eq!(sheets(&s)[0].drawing_space().unwrap().min.x, 31.0);
}

#[test]
fn sheet_border_margins_refuse_invalid_or_borderless_edits_atomically() {
    let mut s = drawing_session();
    let before = sheets(&s);
    let steps = s.undo.len();
    for (margins, reason) in [
        (json!({"left_mm":-1}), "left_mm"),
        (json!({"bottom_mm":"ten"}), "bottom_mm"),
        (json!({"top_mm":null}), "top_mm"),
        (json!({"top_mm":5001}), "top_mm"),
        (json!({"left":12}), "left"),
        (json!({"left_mm":210,"right_mm":210}), "drawing space"),
    ] {
        let why = refused(&mut s, "drawing.sheet.set", json!({"sheet":"Sheet 1","name":"Changed","margins":margins}));
        assert!(why.contains(reason), "{why}");
        assert_eq!(sheets(&s), before);
    }
    assert!(refused(&mut s, "drawing.sheet.set", json!({"sheet":"Sheet 1","filing_margin":1})).contains("filing_margin"));
    assert_eq!(s.undo.len(), steps);
    s.edit_drawing("test", |drawing| {
        let sheet = Arc::make_mut(&mut drawing.sheets[0]);
        sheet.set_title_block(None);
        sheet.border = None;
        Ok(())
    })
    .unwrap();
    assert!(refused(&mut s, "drawing.sheet.set", json!({"sheet":"Sheet 1","margins":{"left_mm":12}})).contains("no drawing border"));
    assert!(sheets(&s)[0].border.is_none());
}

#[test]
fn sheet_border_margins_report_views_outside_without_moving_them() {
    let (mut s, [_, _, top]) = three_views();
    let views = s.drawing("test").unwrap().views.clone();
    // The upper view is centred at y = 250 mm. An 80 mm top margin on A3 leaves y <= 217 mm.
    let answer = run(&mut s, "drawing.sheet.set", json!({"sheet":"Sheet 1","margins":{"top_mm":80}}));
    let name = ids::encode(top);
    assert!(answer["outside"].as_array().unwrap().iter().any(|entry| entry["view"] == name), "{answer}");
    assert_eq!(s.drawing("test").unwrap().views, views);
}

/// A sheet sets a line group of its own for its views, or `null` follows the drawing's again, each
/// one undo step; anything but a name of ISO 128's series is refused.
#[test]
fn a_sheet_sets_its_own_line_group_or_follows_the_drawing() {
    let mut s = drawing_session();
    let steps = s.undo.len();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "line_group": "1"}));
    assert_eq!((sheets(&s)[0].line_group, s.undo.len()), (Some(LineGroup::Mm1), steps + 1));
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["sheets"][0]["line_group"], "1");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "line_group": null}));
    assert_eq!((sheets(&s)[0].line_group, s.undo.len()), (None, steps + 2));
    for bad in [json!("0.6"), json!(1), json!("Mm1"), json!([])] {
        let why = refused(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "line_group": bad}));
        assert!(why.ends_with("`line_group` must be one of 0.25, 0.35, 0.5, 0.7, 1, 1.4 or 2"), "{bad}: {why}");
    }
}

/// A sheet sets a scale for its views, or `null` takes it away, each one undo step; the title block
/// shows it, a view with its own scale keeps that, and one that followed the sheet keeps its size.
#[test]
fn a_sheet_sets_the_scale_its_views_follow() {
    let (mut s, [front, ..]) = three_views();
    let steps = s.undo.len();
    let drawn = |s: &Session| s.drawing("test").unwrap().resolve_view(front).unwrap().scale.value.to_string();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "scale": "1:5"}));
    assert_eq!(s.undo.len(), steps + 1);
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["sheets"][0]["scale"], "1:5");
    assert_eq!((cells(&mut s)["scale"].0.as_str(), drawn(&s).as_str()), ("1:5", "1:2"), "the front view has its own");
    run(&mut s, "drawing.view.edit", json!({"view": ids::encode(front), "set": {"scale": null}}));
    assert_eq!(drawn(&s), "1:5");
    // At 20:1 the 100 mm block is far past the paper: the views it leaves outside are listed.
    let large = run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "scale": "20:1"}));
    assert!(large["outside"].as_array().is_some_and(|views| !views.is_empty()), "{large}");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "scale": "1:10"}));
    assert_eq!(drawn(&s), "1:10");
    let steps = s.undo.len();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "scale": null}));
    assert_eq!((sheets(&s)[0].scale, s.undo.len()), (None, steps + 1));
    assert_eq!((drawn(&s).as_str(), cells(&mut s)["scale"].0.as_str()), ("1:10", "1:10"), "nothing was resized");
    run(&mut s, "edit.undo", json!({}));
    assert!(s.drawing("test").unwrap().view(front).unwrap().settings.scale.is_none(), "one undo brings both back");
    assert_eq!(sheets(&s)[0].scale, Some("1:10".parse().unwrap()));
    for bad in [json!("big"), json!(0), json!([]), json!("0:1"), json!("")] {
        let why = refused(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "scale": bad}));
        assert!(why.contains("`drawing.sheet.set`: `scale`: "), "{bad}: {why}");
    }
}

/// A new sheet takes the scale of the sheet it follows, unless told another or none.
#[test]
fn a_new_sheet_takes_the_scale_of_the_sheet_it_follows() {
    let mut s = drawing_session();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "scale": "1:5"}));
    run(&mut s, "drawing.sheet.add", json!({}));
    run(&mut s, "drawing.sheet.add", json!({"scale": "2:1"}));
    run(&mut s, "drawing.sheet.add", json!({"scale": null}));
    let scales: Vec<Option<String>> = sheets(&s).iter().map(|sheet| sheet.scale.map(|scale| scale.to_string())).collect();
    assert_eq!(scales, [Some("1:5".into()), Some("1:5".into()), Some("2:1".into()), None]);
}

/// A new sheet takes the line group of the sheet it follows, unless told another or none.
#[test]
fn a_new_sheet_takes_the_line_group_of_the_sheet_it_follows() {
    let mut s = drawing_session();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "line_group": "0.35"}));
    run(&mut s, "drawing.sheet.add", json!({}));
    run(&mut s, "drawing.sheet.add", json!({"line_group": "2"}));
    run(&mut s, "drawing.sheet.add", json!({"line_group": null}));
    let groups: Vec<Option<LineGroup>> = sheets(&s).iter().map(|sheet| sheet.line_group).collect();
    assert_eq!(groups, [Some(LineGroup::Mm0_35), Some(LineGroup::Mm0_35), Some(LineGroup::Mm2), None]);
}

/// A sheet sets how its dimension lines and leaders end, or `null` ends them with a filled arrow
/// again, each one undo step; a new sheet takes the style of the sheet it follows, unless told
/// another; anything but an end style's name is refused.
#[test]
fn a_sheet_sets_how_its_dimension_lines_end() {
    let mut s = drawing_session();
    let steps = s.undo.len();
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["sheets"][0]["terminator"], Value::Null, "a filled arrow");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "terminator": "oblique"}));
    assert_eq!((sheets(&s)[0].terminator, s.undo.len()), (Some(EndStyle::Oblique), steps + 1));
    assert_eq!(run(&mut s, "drawing.inspect", json!({}))["sheets"][0]["terminator"], "oblique");
    run(&mut s, "drawing.sheet.add", json!({}));
    run(&mut s, "drawing.sheet.add", json!({"terminator": "open_circle"}));
    let styles: Vec<Option<EndStyle>> = sheets(&s).iter().map(|sheet| sheet.terminator).collect();
    assert_eq!(styles, [Some(EndStyle::Oblique), Some(EndStyle::Oblique), Some(EndStyle::OpenCircle)]);
    let steps = s.undo.len();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "terminator": null}));
    assert_eq!((sheets(&s)[0].terminator, s.undo.len()), (None, steps + 1));
    for bad in [json!("filled"), json!("Dot"), json!(1), json!([])] {
        let why = refused(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "terminator": bad}));
        assert!(
            why.ends_with("`terminator` must be one of filled_arrow, closed_arrow, open_arrow, oblique, dot, open_circle or none"),
            "{bad}: {why}"
        );
    }
}

/// A sheet's id comes from the session's id source: two sessions seeded alike and run alike give
/// the same ids (where a crash replay starts), another seed others, and a failed add draws none.
#[test]
fn sheet_ids_come_from_the_sessions_seed() {
    let made = |seed: u64, fail: bool| {
        let mut s = Session::default();
        s.seed_ids(seed);
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
        run(&mut s, "drawing.create", json!({}));
        if fail {
            refused(&mut s, "drawing.sheet.add", json!({"after": "Nowhere"}));
        }
        run(&mut s, "drawing.sheet.add", json!({}));
        let record = s.drawing("test").unwrap().clone();
        record.sheets.iter().map(|sheet| sheet.id).chain(record.sources.iter().map(|source| source.id)).collect::<Vec<_>>()
    };
    assert_eq!(made(7, false), made(7, false));
    assert_eq!(made(7, true), made(7, false), "the failed add drew none");
    assert_ne!(made(7, false), made(8, false));
}

/// 1000 sheets at most: the 1000th is added, the 1001st refused with nothing changed.
#[test]
fn a_drawing_has_at_most_1000_sheets() {
    let mut s = drawing_session();
    for _ in 1..solidcraft_doc::drawing::MAX_SHEETS {
        run(&mut s, "drawing.sheet.add", json!({}));
    }
    assert_eq!(sheets(&s).len(), 1000);
    let before = s.drawing("test").unwrap().clone();
    assert!(refused(&mut s, "drawing.sheet.add", json!({})).contains("1 to 1000 sheets"));
    assert!(Arc::ptr_eq(s.drawing("test").unwrap(), &before));
}

/// A sheet's settings change one at a time, the rest kept; what the sheet's rules refuse is
/// refused with the drawing unchanged.
#[test]
fn a_sheets_settings_change_and_keep_its_rules() {
    let mut s = drawing_session();
    let source = ids::encode(s.drawing("test").unwrap().sources[0].id);
    let id = ids::encode(sheets(&s)[0].id);
    run(
        &mut s,
        "drawing.sheet.set",
        json!({"sheet": id, "name": "Assembly", "documents": {"source": source, "component": 0}, "excluded": {"print": true}}),
    );
    let sheet = sheets(&s)[0].clone();
    assert_eq!(sheet.name, "Assembly");
    assert_eq!(sheet.documents.map(|d| d.component), Some(0));
    assert_eq!((sheet.excluded.count, sheet.excluded.print), (false, true));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Assembly", "excluded": {"count": true}, "documents": null}));
    let sheet = sheets(&s)[0].clone();
    assert_eq!((sheet.excluded.count, sheet.excluded.print, sheet.documents), (true, true, None), "the other flag kept");
    let before = s.drawing("test").unwrap().clone();
    for (p, says) in [
        (json!({"sheet": "Assembly", "dpi": 24}), "dpi"),
        (json!({"sheet": "Assembly", "size": {"standard": "b7"}}), "`size`"),
        (json!({"sheet": "Assembly", "size": {"custom": {"sides_mm": [0, 100]}}}), "a custom side is finite, above 0 and at most 5000 mm"),
        (json!({"sheet": "Assembly", "size": {"custom": {"sides_mm": [15, 15]}}}), "the margins leave no drawing space"),
        (json!({"sheet": "Assembly", "dpi": 2400.001}), "dpi"),
        (json!({"sheet": "Assembly", "excluded": true}), "`excluded` is {count?"),
        (json!({"sheet": "Assembly", "excluded": {"cuont": true}}), "`excluded` is {count?"),
        (json!({"sheet": "Assembly", "orientation": "upright"}), "landscape or portrait"),
        (json!({"sheet": "Assembly", "name": ""}), "name"),
        (json!({"sheet": "Assembly", "documents": {"source": "0000000000001"}}), "documents source"),
        (json!({"sheet": "Assembly", "excluded": {"count": "yes"}}), "true or false"),
        (json!({"sheet": "Nowhere"}), "no sheet `Nowhere`"),
        (json!({}), "`sheet`"),
    ] {
        let e = refused(&mut s, "drawing.sheet.set", p.clone());
        assert!(e.contains(says), "{p}: {e}");
        assert!(Arc::ptr_eq(s.drawing("test").unwrap(), &before), "{p}");
    }
    // The resolution's bounds are in; the same settings again are no step; a name two sheets
    // share is allowed, and then the sheet is named by id.
    let steps = s.undo.len();
    for dpi in [25.0, 2400.0] {
        run(&mut s, "drawing.sheet.set", json!({"sheet": "Assembly", "dpi": dpi}));
        assert_eq!(sheets(&s)[0].dpi, dpi);
    }
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Assembly", "dpi": 2400}));
    assert_eq!(s.undo.len(), steps + 2, "no change, no step");
    run(&mut s, "drawing.sheet.add", json!({}));
    let second = ids::encode(sheets(&s)[1].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": second, "name": "Assembly"}));
    assert!(refused(&mut s, "drawing.sheet.set", json!({"sheet": "Assembly", "dpi": 300})).contains("give its id"));
}

/// Sheets reorder by every id once, a name shared by two is refused in favour of the id, and the
/// last sheet can't be deleted.
#[test]
fn sheets_reorder_and_delete_but_one_always_stays() {
    let mut s = drawing_session();
    run(&mut s, "drawing.sheet.add", json!({}));
    run(&mut s, "drawing.sheet.add", json!({"name": "Sheet 1"}));
    let ids: Vec<String> = sheets(&s).iter().map(|sheet| ids::encode(sheet.id)).collect();
    assert!(refused(&mut s, "drawing.sheet.delete", json!({"sheet": "Sheet 1"})).contains("give its id"));
    let steps = s.undo.len();
    run(&mut s, "drawing.sheet.reorder", json!({"sheets": [ids[0], ids[1], ids[2]]}));
    assert_eq!(s.undo.len(), steps, "the same order is no step");
    run(&mut s, "drawing.sheet.reorder", json!({"sheets": [ids[2], ids[0], ids[1]]}));
    assert_eq!(sheets(&s).iter().map(|sheet| ids::encode(sheet.id)).collect::<Vec<_>>(), [ids[2].clone(), ids[0].clone(), ids[1].clone()]);
    for order in [json!([ids[0], ids[1]]), json!([ids[0], ids[0], ids[1]]), json!([ids[0], ids[1], ids[2], "0000000000001"]), json!("all")] {
        let e = refused(&mut s, "drawing.sheet.reorder", json!({"sheets": order}));
        assert!(e.contains("every sheet's id once"), "{order}: {e}");
    }
    run(&mut s, "drawing.sheet.delete", json!({"sheet": ids[0]}));
    // An undone delete puts the sheet back where it was.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(sheets(&s).iter().map(|sheet| ids::encode(sheet.id)).collect::<Vec<_>>(), [ids[2].clone(), ids[0].clone(), ids[1].clone()]);
    run(&mut s, "drawing.sheet.delete", json!({"sheet": ids[0]}));
    run(&mut s, "drawing.sheet.delete", json!({"sheet": ids[1]}));
    assert!(refused(&mut s, "drawing.sheet.delete", json!({"sheet": ids[2]})).contains("at least one sheet"));
    assert_eq!(sheets(&s).len(), 1);
}

/// A sheet with views on it is refused, naming them, unless `contents` is `delete`: then it goes
/// with them in one undo step, which an undo brings back whole. Nothing on another sheet goes with
/// it, so a view there projected from one of its views is refused by name.
#[test]
fn a_sheet_with_views_on_it_goes_only_with_them() {
    let (mut s, views) = three_views();
    let [_, _, top] = views;
    let first = ids::encode(sheets(&s)[0].id);
    let second = run(&mut s, "drawing.sheet.add", json!({}))["sheet"].clone();
    let e = refused(&mut s, "drawing.sheet.delete", json!({"sheet": first}));
    assert!(e.contains("has 3 views (") && views.iter().all(|v| e.contains(&ids::encode(*v))) && e.contains(r#""contents": "delete""#), "{e}");
    for contents in [json!("keep"), json!(true), json!(null)] {
        let e = refused(&mut s, "drawing.sheet.delete", json!({"sheet": first, "contents": contents}));
        assert!(e.contains("`contents` is delete"), "{contents}: {e}");
    }
    // The top view, placed apart, on the second sheet: its parent is on the first.
    run(&mut s, "drawing.view.move_to_sheet", json!({"view": ids::encode(top), "sheet": second}));
    let e = refused(&mut s, "drawing.sheet.delete", json!({"sheet": first, "contents": "delete"}));
    assert!(e.contains(&ids::encode(top)) && e.contains("projected"), "{e}");
    run(&mut s, "edit.undo", json!({}));
    let steps = s.undo.len();
    run(&mut s, "drawing.sheet.delete", json!({"sheet": first, "contents": "delete"}));
    assert_eq!(s.undo.len(), steps + 1);
    let d = s.drawing("test").unwrap();
    assert_eq!((d.sheets.len(), d.views.len()), (1, 0));
    run(&mut s, "edit.undo", json!({}));
    let mut every = views.to_vec();
    every.sort_unstable();
    let d = s.drawing("test").unwrap();
    assert_eq!(ids::encode(d.sheets[0].id), first, "back in its place");
    assert_eq!(d.views.iter().map(|v| v.id).collect::<Vec<_>>(), every, "with its views");
    // An empty sheet goes without being asked twice.
    run(&mut s, "drawing.sheet.delete", json!({"sheet": second}));
}

/// A 180 x 54 mm block of two cells, as a command takes it: the title, and the projection symbol.
fn block() -> Value {
    json!({
        "size_mm": [180.0, 54.0], "outline_line_mm": 0.7, "cell_line_mm": 0.35,
        "cells": [
            {"name": "title", "rect_mm": [-180.0, 0.0, -30.0, 54.0], "label": {"text": "Title", "cap_mm": 2.5},
             "kind": {"text": {"content": [{"field": {"source": "component", "key": "name"}}], "cap_mm": 5.0}}},
            {"name": "projection", "rect_mm": [-30.0, 0.0, 0.0, 54.0], "label": {"text": "Projection", "cap_mm": 2.5}, "kind": "projection_symbol"},
        ],
    })
}

/// A sheet's title block by command: given, listed by `drawing.inspect`, taken by a new sheet from
/// the one it follows, taken away with `null`, and the built-in one put back by name. A block or a
/// paper the sheet can't hold is refused, with the drawing unchanged and no undo step.
#[test]
fn a_sheets_title_block_by_command() {
    let mut s = drawing_session();
    let steps = s.undo.len();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block()}));
    let given: TitleBlock = serde_json::from_value(block()).unwrap();
    assert_eq!(sheets(&s)[0].title_block.as_ref(), Some(&given));
    let inspected = run(&mut s, "drawing.inspect", json!({}));
    assert_eq!(inspected["sheets"][0]["title_block"], serde_json::to_value(&given).unwrap());
    run(&mut s, "drawing.sheet.add", json!({}));
    assert_eq!(sheets(&s)[1].title_block.as_ref(), Some(&given), "a new sheet takes it");
    assert_eq!(s.undo.len(), steps + 2);
    // A5 portrait's drawing border is 128 mm wide; the block is 180.
    let unchanged = |s: &mut Session, p: Value, why: &str| {
        let (before, steps) = (s.drawing("test").unwrap().clone(), s.undo.len());
        let refusal = refused(s, "drawing.sheet.set", p);
        assert!(refusal.contains(why), "{refusal}");
        assert_eq!((s.drawing("test").unwrap(), s.undo.len()), (&before, steps));
    };
    let fits = "a title block fits inside the drawing border";
    unchanged(&mut s, json!({"sheet": "Sheet 1", "size": {"standard": "a5"}, "orientation": "portrait"}), fits);
    let mut wide = block();
    wide["size_mm"] = json!([400.5, 54.0]);
    unchanged(&mut s, json!({"sheet": "Sheet 1", "title_block": wide}), fits);
    let mut unknown = block();
    unknown["colour"] = json!("red");
    unchanged(&mut s, json!({"sheet": "Sheet 1", "title_block": unknown}), "unknown field `colour`");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block": null}));
    assert_eq!((sheets(&s)[0].title_block.is_some(), sheets(&s)[1].title_block.is_some()), (true, false));
    // The built-in block comes back by name.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block": "built-in"}));
    assert_eq!(sheets(&s)[1].title_block, Some(solidcraft_geom::title_block::default_block()));
    // So do the ISO 7200 one (#22084) and the older, compact one (#20126).
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block": "iso-7200"}));
    assert_eq!(sheets(&s)[1].title_block, Some(solidcraft_geom::title_block::iso_7200_block()));
    unchanged(&mut s, json!({"sheet": "Sheet 2", "title_block": "iso-7201"}), "title_block");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block": "compact"}));
    assert_eq!(sheets(&s)[1].title_block, Some(solidcraft_geom::title_block::compact_block()));
    // And GOST 2.104's Form 2a and Form 1 (#20015), for a new sheet too; a name there is none of is refused.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block": "gost-form-2a"}));
    assert_eq!(sheets(&s)[1].title_block, Some(solidcraft_doc::drawing::gost::form_2a()));
    run(&mut s, "drawing.sheet.add", json!({"title_block": "gost-form-1"}));
    assert_eq!(sheets(&s)[2].title_block, Some(solidcraft_doc::drawing::gost::form_1(false)));
    // An assembly's Form 1 leaves the material out.
    let second_name = sheets(&s)[2].name.clone();
    run(&mut s, "drawing.sheet.set", json!({"sheet": second_name, "title_block": "gost-form-1-assembly"}));
    assert_eq!(sheets(&s)[2].title_block, Some(solidcraft_doc::drawing::gost::form_1(true)));
    run(&mut s, "drawing.sheet.set", json!({"sheet": second_name, "title_block": "gost-form-2"}));
    assert_eq!(sheets(&s)[2].title_block, Some(solidcraft_doc::drawing::gost::form_2()));
    unchanged(&mut s, json!({"sheet": "Sheet 1", "title_block": "gost-form-3"}), "`title_block`");
}

/// A sheet's border switches between the ISO 5457 and GOST 2.104 profiles by name; a new sheet can
/// take either, or inherit its neighbour's, and another name is refused without changing the sheet.
#[test]
fn a_sheets_border_by_command() {
    use solidcraft_doc::drawing::gost;
    use solidcraft_geom::drawing_sheet::DrawingBorderProfile;

    let mut s = drawing_session();
    assert_eq!(sheets(&s)[0].border, Some(DrawingBorderProfile::iso()));
    let steps = s.undo.len();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "border": "gost"}));
    assert_eq!(sheets(&s)[0].border, Some(gost::border()));
    assert_eq!(s.undo.len(), steps + 1);
    // Not given keeps the sheet's own; margins still edit the chosen profile.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "margins": {"top_mm": 7.0}}));
    let mut edited = gost::border();
    edited.margins.top_mm = 7.0;
    assert_eq!(sheets(&s)[0].border, Some(edited));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "border": "iso"}));
    assert_eq!(sheets(&s)[0].border, Some(DrawingBorderProfile::iso()));
    // A new sheet inherits the border, or takes the named standard outright.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "border": "gost"}));
    run(&mut s, "drawing.sheet.add", json!({}));
    assert_eq!(sheets(&s)[1].border, Some(gost::border()), "inherits the previous sheet's border");
    run(&mut s, "drawing.sheet.add", json!({"border": "iso", "title_block": "built-in"}));
    assert_eq!(sheets(&s)[2].border, Some(DrawingBorderProfile::iso()), "the named border");
    assert_eq!(sheets(&s)[2].title_block, Some(solidcraft_geom::title_block::default_block()));
    // Another name changes neither the sheet nor the undo stack.
    let (before, undo) = (s.drawing("test").unwrap().clone(), s.undo.len());
    let refusal = refused(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "border": "ansi"}));
    assert!(refusal.contains("`border` is \"iso\" or \"gost\""), "{refusal}");
    assert_eq!((s.drawing("test").unwrap(), s.undo.len()), (&before, undo));
}

/// A GOST drawing's later sheets take Form 2a and the typed entries both forms share; editing a
/// shared field on one sheet sends it to the other GOST sheets, while the sheet number stays each
/// sheet's own.
#[test]
fn gost_later_sheets_take_form_2a_and_share_typed_fields() {
    use solidcraft_doc::drawing::gost;

    let mut s = drawing_session();
    run(&mut s, "document.metadata.set", json!({"key": "author", "value": "Петров"}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "border": "gost", "title_block": "gost-form-1"}));
    run(
        &mut s,
        "drawing.sheet.set",
        json!({"sheet": "Sheet 1", "title_block_overrides": {
            "identification_number": "БС-01.01",
            "title": "Деталь",
            "material": "Сталь 20",
            "legal_owner": "ООО Рога",
            "change_1_number": "1",
            "frame_first_used": "24-117",
            "frame_original_inventory_number": "Инв-77",
            "sheet": "9"
        }}),
    );
    let read = run(&mut s, "drawing.inspect", json!({}));
    let cells = read["sheets"][0]["title_block_cells"].as_array().unwrap();
    let developed = cells.iter().find(|cell| cell["name"] == "developed_name").unwrap();
    assert_eq!(developed["text"], "Петров", "the model's author fills Разраб. before a revision names a designer");
    let frame = read["sheets"][0]["frame_cells"].as_array().unwrap();
    let frame_text = |name: &str| frame.iter().find(|field| field["name"] == name).unwrap()["text"].clone();
    assert_eq!(frame_text("identification_number"), "БС-01.01", "the duplicate designation repeats the title block's");
    assert_eq!(frame_text("frame_first_used"), "24-117");
    assert_eq!(frame_text("frame_original_inventory_number"), "Инв-77");
    assert_eq!(frame_text("frame_reference_number"), "", "the other left fields start empty");
    assert_eq!(frame.len(), 8);
    let automatic = frame.iter().find(|field| field["name"] == "identification_number").unwrap()["value"].clone();
    assert!(automatic.is_string(), "the typed designation hides the automatic drawing number");
    run(&mut s, "drawing.sheet.add", json!({}));
    let all = sheets(&s);
    assert_eq!(all[1].border, Some(gost::border()));
    assert_eq!(all[1].title_block, Some(gost::form_2a()), "the later sheet defaults to Form 2a");
    assert_eq!(all[1].title_block_overrides.get("identification_number"), Some(&PaperText::typed("БС-01.01")));
    assert_eq!(all[1].title_block_overrides.get("change_1_number"), Some(&PaperText::typed("1")));
    assert_eq!(all[1].title_block_overrides.get("title"), None, "Form 2a has no name field");
    assert_eq!(all[1].title_block_overrides.get("sheet"), None, "each sheet numbers itself");
    assert_eq!(all[1].title_block_overrides.get("frame_first_used"), Some(&PaperText::typed("24-117")));
    assert_eq!(all[1].title_block_overrides.get("frame_original_inventory_number"), Some(&PaperText::typed("Инв-77")));

    run(
        &mut s,
        "drawing.sheet.set",
        json!({"sheet": "Sheet 2", "title_block_overrides": {
            "identification_number": "БС-01.02", "change_1_number": "2", "sheet": "7",
            "frame_duplicate_inventory_number": "Дубль-2"
        }}),
    );
    let all = sheets(&s);
    assert_eq!(all[0].title_block_overrides.get("identification_number"), Some(&PaperText::typed("БС-01.02")));
    assert_eq!(all[0].title_block_overrides.get("change_1_number"), Some(&PaperText::typed("2")));
    assert_eq!(all[0].title_block_overrides.get("sheet"), Some(&PaperText::typed("9")), "the first sheet's own number is kept");
    assert_eq!(all[1].title_block_overrides.get("sheet"), Some(&PaperText::typed("7")));
    assert_eq!(all[0].title_block_overrides.get("frame_duplicate_inventory_number"), Some(&PaperText::typed("Дубль-2")));
    let read = run(&mut s, "drawing.inspect", json!({}));
    let duplicate =
        read["sheets"][0]["frame_cells"].as_array().unwrap().iter().find(|field| field["name"] == "identification_number").unwrap().clone();
    assert_eq!((duplicate["text"].as_str(), duplicate["value"].clone()), (Some("БС-01.02"), automatic));

    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block_overrides": {"identification_number": null, "sheet": null}}));
    let all = sheets(&s);
    assert_eq!(all[0].title_block_overrides.get("identification_number"), None, "a cleared shared field clears on the other sheet");
    assert_eq!(all[0].title_block_overrides.get("sheet"), Some(&PaperText::typed("9")));
    assert_eq!(all[1].title_block_overrides.get("sheet"), None);

    // Component fields such as the name travel only between sheets documenting the same part.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block": "gost-form-1"}));
    assert_eq!(
        sheets(&s)[1].title_block_overrides.get("title"),
        Some(&PaperText::typed("Деталь")),
        "a form that shows the name receives the first sheet's typed name"
    );
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"title": "Новое имя"}}));
    assert_eq!(sheets(&s)[1].title_block_overrides.get("title"), Some(&PaperText::typed("Новое имя")));

    // An ISO sheet beside them is not given the GOST block's typed fields.
    run(&mut s, "drawing.sheet.add", json!({"border": "iso", "title_block": "built-in"}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"title": "Ещё имя"}}));
    assert_eq!(sheets(&s)[2].title_block_overrides.get("title"), None);
}

/// Typed GOST fields are shared only where they mean the same thing: sheet-only fields such as
/// scale and sheet count stay with their sheet, and component-specific fields travel only between
/// sheets documenting the same component, whether copied by add, synchronized by an edit or
/// filled when a sheet changes to a fuller form.
#[test]
fn gost_shared_overrides_respect_sheet_and_component_scope() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    let part_a = run(&mut s, "component.create", json!({"name": "Part A"}))["component"].as_u64().unwrap();
    let part_b = run(&mut s, "component.create", json!({"name": "Part B"}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "drawing.create", json!({"template": "gost-a3-part"}));
    let source = ids::encode(s.drawing("test").unwrap().sources[0].id);
    let docs_a = json!({"source": source, "component": part_a});
    let docs_b = json!({"source": source, "component": part_b});
    run(
        &mut s,
        "drawing.sheet.set",
        json!({"sheet": "Sheet 1", "documents": docs_a.clone(), "scale": "1:1", "title_block_overrides": {
            "scale": "1:1 typed", "sheet_count": "9 sheets", "title": "Part A title",
            "material": "Material A", "mass": "1 kg", "identification_number": "DRAW-1",
            "frame_first_used": "INV-1"
        }}),
    );

    // A new sheet on another component gets none of its typed entries, drawing-wide or frame ones.
    run(&mut s, "drawing.sheet.add", json!({"title_block": "gost-form-1", "documents": docs_b.clone(), "scale": "1:2"}));
    let all = sheets(&s);
    assert_eq!(all[1].documents, Some(SheetComponent { source: ids::decode(&source).unwrap(), component: part_b }));
    for local in ["scale", "sheet_count", "title", "material", "mass", "identification_number", "frame_first_used"] {
        assert_eq!(all[1].title_block_overrides.get(local), None, "{local} stays off the other component's sheet");
    }

    // The same component gets its part fields and the shared entries, but still not sheet-only ones.
    run(&mut s, "drawing.sheet.add", json!({"title_block": "gost-form-1", "documents": docs_a.clone(), "scale": "1:1"}));
    let all = sheets(&s);
    for shared in ["title", "material", "mass", "identification_number", "frame_first_used"] {
        assert!(all[2].title_block_overrides.contains_key(shared), "same component receives {shared}");
    }
    for local in ["scale", "sheet_count"] {
        assert_eq!(all[2].title_block_overrides.get(local), None, "{local} stays off the same component's other sheet");
    }

    // Sheet 2 types its own component's part fields; editing them on Sheet 1 does not replace them.
    run(
        &mut s,
        "drawing.sheet.set",
        json!({"sheet": "Sheet 2", "title_block_overrides": {"title": "Part B title", "material": "Material B", "scale": "1:2 typed"}}),
    );
    run(
        &mut s,
        "drawing.sheet.set",
        json!({"sheet": "Sheet 1", "title_block_overrides": {
            "title": "Part A revised", "material": "Material A revised", "mass": "2 kg",
            "scale": "1:1 revised", "identification_number": "DRAW-2", "frame_first_used": "INV-2"
        }}),
    );
    let all = sheets(&s);
    assert_eq!(all[2].title_block_overrides.get("title"), Some(&PaperText::typed("Part A revised")));
    assert_eq!(all[2].title_block_overrides.get("material"), Some(&PaperText::typed("Material A revised")));
    assert_eq!(all[2].title_block_overrides.get("mass"), Some(&PaperText::typed("2 kg")));
    assert_eq!(all[2].title_block_overrides.get("scale"), None);
    assert_eq!(all[2].title_block_overrides.get("sheet_count"), None);
    assert_eq!(all[1].title_block_overrides.get("title"), Some(&PaperText::typed("Part B title")));
    assert_eq!(all[1].title_block_overrides.get("material"), Some(&PaperText::typed("Material B")));
    assert_eq!(all[1].title_block_overrides.get("scale"), Some(&PaperText::typed("1:2 typed")));
    assert_eq!(all[1].title_block_overrides.get("identification_number"), None, "Part B keeps its own designation");
    assert_eq!(all[1].title_block_overrides.get("frame_first_used"), None);
    assert_eq!(all[0].title_block_overrides.get("title"), Some(&PaperText::typed("Part A revised")));
    assert_eq!(all[0].title_block_overrides.get("scale"), Some(&PaperText::typed("1:1 revised")));

    // Clearing Sheet 1's part fields clears them on its same-component peer, never on Part B's sheet.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"title": null, "material": null, "mass": null}}));
    let all = sheets(&s);
    for cleared in ["title", "material", "mass"] {
        assert_eq!(all[2].title_block_overrides.get(cleared), None, "{cleared} cleared on same component");
    }
    assert_eq!(all[1].title_block_overrides.get("title"), Some(&PaperText::typed("Part B title")));
    assert_eq!(all[1].title_block_overrides.get("material"), Some(&PaperText::typed("Material B")));

    // Changing a Part B sheet to the fuller form fills from Part B's sheet, not from Part A's.
    run(&mut s, "drawing.sheet.add", json!({"title_block": "gost-form-2a", "documents": docs_b.clone()}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 4", "title_block": "gost-form-1"}));
    let all = sheets(&s);
    assert_eq!(all[3].title_block_overrides.get("title"), Some(&PaperText::typed("Part B title")));
    assert_eq!(all[3].title_block_overrides.get("material"), Some(&PaperText::typed("Material B")));
    assert_eq!(all[3].title_block_overrides.get("mass"), None, "nothing borrowed from Part A");
    assert_eq!(all[3].title_block_overrides.get("scale"), None, "and no other sheet's typed scale");

    // A Form 2 sheet has no material cell: clearing material on it does nothing and must not
    // clear the Form 1 sheet's stored override.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"material": "Material A kept"}}));
    run(&mut s, "drawing.sheet.add", json!({"title_block": "gost-form-2", "documents": docs_a.clone()}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 5", "title_block_overrides": {"material": null}}));
    let all = sheets(&s);
    assert_eq!(all[0].title_block_overrides.get("material"), Some(&PaperText::typed("Material A kept")));
}

/// Two Form 1 sheets documenting different parts keep their own designations, whichever is typed
/// last; typed entries do not cross sheets of different components.
#[test]
fn gost_sheets_of_different_parts_keep_their_designations() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    let part_a = run(&mut s, "component.create", json!({"name": "Part A"}))["component"].as_u64().unwrap();
    let part_b = run(&mut s, "component.create", json!({"name": "Part B"}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "drawing.create", json!({"template": "gost-a3-part"}));
    let source = ids::encode(s.drawing("test").unwrap().sources[0].id);
    let docs_a = json!({"source": source, "component": part_a});
    let docs_b = json!({"source": source, "component": part_b});
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": docs_a, "title_block": "gost-form-1"}));
    run(&mut s, "drawing.sheet.add", json!({"title_block": "gost-form-1", "documents": docs_b}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"identification_number": "DRAW-A"}}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block_overrides": {"identification_number": "DRAW-B"}}));
    let ids = |s: &Session| -> Vec<Option<PaperText>> {
        sheets(s).iter().map(|sheet| sheet.title_block_overrides.get("identification_number").cloned()).collect()
    };
    assert_eq!(ids(&s), [Some(PaperText::typed("DRAW-A")), Some(PaperText::typed("DRAW-B"))]);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"identification_number": "DRAW-A2"}}));
    assert_eq!(ids(&s), [Some(PaperText::typed("DRAW-A2")), Some(PaperText::typed("DRAW-B"))]);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block_overrides": {"identification_number": "DRAW-B2"}}));
    assert_eq!(ids(&s), [Some(PaperText::typed("DRAW-A2")), Some(PaperText::typed("DRAW-B2"))]);
}

/// Two sheets of one part with different texts in a cell keep both when one is edited or cleared;
/// when both hold the same text, an edit follows to the other sheet.
#[test]
fn gost_sheets_of_one_part_keep_different_dates_until_they_agree() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut s, "drawing.create", json!({"template": "gost-a3-part"}));
    let source = ids::encode(s.drawing("test").unwrap().sources[0].id);
    let docs = json!({"source": source, "component": 0});
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": docs, "title_block": "gost-form-1"}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"developed_date": "2026-01-01"}}));
    run(
        &mut s,
        "drawing.sheet.add",
        json!({"title_block": "gost-form-1", "documents": docs, "title_block_overrides": {"developed_date": "2026-02-02"}}),
    );
    let date = |s: &Session, at: usize| sheets(s)[at].title_block_overrides.get("developed_date").cloned();
    assert_eq!((date(&s, 0), date(&s, 1)), (Some(PaperText::typed("2026-01-01")), Some(PaperText::typed("2026-02-02"))));

    // Editing Sheet 1 does not replace Sheet 2's different date; clearing Sheet 2 keeps Sheet 1's.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"developed_date": "2026-03-03"}}));
    assert_eq!((date(&s, 0), date(&s, 1)), (Some(PaperText::typed("2026-03-03")), Some(PaperText::typed("2026-02-02"))));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block_overrides": {"developed_date": null}}));
    assert_eq!((date(&s, 0), date(&s, 1)), (Some(PaperText::typed("2026-03-03")), None));

    // Once both hold the same date, editing one follows on the other.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block_overrides": {"developed_date": "2026-03-03"}}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"developed_date": "2026-04-04"}}));
    assert_eq!((date(&s, 0), date(&s, 1)), (Some(PaperText::typed("2026-04-04")), Some(PaperText::typed("2026-04-04"))));
}

/// `sync_sheets` chooses how far typed entries travel: true reaches every other GOST sheet that
/// shows the cell (even another document or a different existing text), false keeps the entry on
/// the edited sheet, and cells absent from the later Form 2a sheet stay where they are shown.
#[test]
fn title_block_override_sync_sheets_choice() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    let part_a = run(&mut s, "component.create", json!({"name": "Part A"}))["component"].as_u64().unwrap();
    let part_b = run(&mut s, "component.create", json!({"name": "Part B"}))["component"].as_u64().unwrap();
    run(&mut s, "component.activate", json!({"component": 0}));
    run(&mut s, "drawing.create", json!({"template": "gost-a3-part"}));
    let source = ids::encode(s.drawing("test").unwrap().sources[0].id);
    let docs_a = json!({"source": source, "component": part_a});
    let docs_b = json!({"source": source, "component": part_b});
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": docs_a, "title_block": "gost-form-1"}));
    run(&mut s, "drawing.sheet.add", json!({"title_block": "gost-form-1", "documents": docs_b}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"identification_number": "A"}, "sync_sheets": true}));
    let ids = |s: &Session| -> Vec<Option<PaperText>> {
        sheets(s).iter().map(|sheet| sheet.title_block_overrides.get("identification_number").cloned()).collect()
    };
    assert_eq!(ids(&s), [Some(PaperText::typed("A")), Some(PaperText::typed("A"))], "all sheets takes another component too");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 2", "title_block_overrides": {"identification_number": "B"}, "sync_sheets": false}));
    assert_eq!(ids(&s), [Some(PaperText::typed("A")), Some(PaperText::typed("B"))], "this sheet alone leaves the other one");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"identification_number": "C"}, "sync_sheets": true}));
    assert_eq!(ids(&s), [Some(PaperText::typed("C")), Some(PaperText::typed("C"))], "all sheets replaces different text");
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
    run(&mut s, "drawing.create", json!({"template": "gost-a3-part"}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "border": "gost", "title_block": "gost-form-2"}));
    run(&mut s, "drawing.sheet.add", json!({}));
    run(
        &mut s,
        "drawing.sheet.set",
        json!({"sheet": "Sheet 1", "title_block_overrides": {"identification_number": "DOC", "title": "Note", "developed_date": "2026-01-01"}, "sync_sheets": true}),
    );
    let all = sheets(&s);
    assert_eq!(all[1].title_block_overrides.get("identification_number"), Some(&PaperText::typed("DOC")), "Form 2a shows the designation");
    assert_eq!(all[1].title_block_overrides.get("title"), None, "Form 2a has no title cell");
    assert_eq!(all[1].title_block_overrides.get("developed_date"), None, "Form 2a has no developer date");
}

/// Frame overrides follow the final block and border, not the settings halfway through an edit:
/// narrowing GOST's columns drops only the frame value and reports it; a custom block's own text
/// cell with a frame field's name keeps its override through unrelated sheet edits.
#[test]
fn frame_overrides_follow_the_final_margins_and_a_real_text_cell_survives() {
    let mut s = drawing_session();
    run(
        &mut s,
        "drawing.sheet.set",
        json!({"sheet": "Sheet 1", "border": "gost", "title_block": "gost-form-1", "title_block_overrides": {
            "frame_first_used": "24-117", "title": "Plate"
        }}),
    );
    let narrowed = run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "margins": {"left_mm": 10.0}}));
    assert_eq!(narrowed["lost"], json!(["frame_first_used"]));
    assert!(!sheets(&s)[0].gost_frame());
    let all = sheets(&s);
    assert_eq!(all[0].title_block_overrides.get("frame_first_used"), None);
    assert_eq!(all[0].title_block_overrides.get("title"), Some(&PaperText::typed("Plate")));
    assert!(!all[0].title_block_overrides.is_empty());

    let mut s = drawing_session();
    let mut block = solidcraft_geom::title_block::default_block();
    let cell = block.cells.iter_mut().find(|cell| cell.name == "scale").unwrap();
    cell.name = "frame_first_used".into();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block, "title_block_overrides": {"frame_first_used": "24-117"}}));
    let changed = run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "dpi": 600}));
    assert!(changed.get("lost").is_none(), "{changed}");
    assert_eq!(sheets(&s)[0].title_block_overrides.get("frame_first_used"), Some(&PaperText::typed("24-117")));
}

/// A view a new block covers is listed with the ones the drawing space leaves out, and nothing
/// moves; a block clear of every view lists none.
#[test]
fn a_new_block_lists_the_views_it_covers() {
    let (mut s, [_, right, top]) = three_views();
    let views = s.drawing("test").unwrap().views.clone();
    let tall = |height: f64| {
        let mut b = block();
        b["size_mm"] = json!([180.0, height]);
        for cell in b["cells"].as_array_mut().unwrap() {
            cell["rect_mm"][3] = json!(height);
        }
        b
    };
    // An empty list is left out of the reply.
    let listed = |r: &Value| r["outside"].as_array().into_iter().flatten().map(|v| v["view"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let clear = run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": tall(30.0)}));
    assert_eq!(listed(&clear), Vec::<String>::new(), "{clear}");
    let covered = run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": tall(250.0)}));
    assert!(listed(&covered).contains(&ids::encode(right)) && listed(&covered).contains(&ids::encode(top)), "{covered}");
    assert_eq!(s.drawing("test").unwrap().views, views, "nothing moves");
    let unchanged = run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "dpi": 600}));
    assert_eq!(listed(&unchanged), Vec::<String>::new(), "only a change of paper or block lists them");
}

/// The cells `drawing.inspect` lists for the first sheet, by name: their text, and the value an
/// override hides.
fn cells(s: &mut Session) -> BTreeMap<String, (String, Option<String>)> {
    let inspected = run(s, "drawing.inspect", json!({}));
    let text = |v: &Value| v.as_str().map(str::to_string);
    let cells = inspected["sheets"][0]["title_block_cells"].as_array().unwrap().clone();
    cells.iter().map(|c| (text(&c["name"]).unwrap(), (text(&c["text"]).unwrap(), text(&c["value"])))).collect()
}

/// The ISO 7200 block has its cells (#20121). The scale follows the sheet's base view, the language
/// the drawing's and the revision the newest revision row; the document type is the kind of drawing,
/// and the status and the department start empty. Each takes typed text like any cell, and typing the
/// value it has back follows it again.
#[test]
fn the_title_block_has_the_iso_7200_cells() {
    let (mut s, _) = three_views();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "iso-7200"}));
    let shown = cells(&mut s);
    let own = |name: &str| shown.get(name).unwrap_or_else(|| panic!("no cell {name}")).clone();
    assert_eq!(own("scale"), ("1:2".into(), None));
    assert_eq!(own("language"), ("EN".into(), None));
    assert_eq!(own("document_type").0, crate::paper_words::english(solidcraft_doc::drawing::template::PART_TYPE).unwrap());
    assert_eq!(["document_status", "department", "revision"].map(|name| own(name).0), [""; 3]);
    run(&mut s, "drawing.revision.add", json!({"set": {"revision": "B"}}));
    assert_eq!(cells(&mut s)["revision"].0, "B");
    for (cell, text) in [
        ("scale", "NTS"),
        ("document_type", "Fabrication drawing"),
        ("document_status", "Released"),
        ("language", "DE"),
        ("revision", "C"),
        ("department", "Sheet metal"),
    ] {
        run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {cell: text}}));
        assert_eq!(cells(&mut s)[cell].0, text, "{cell}");
    }
    assert_eq!(cells(&mut s)["scale"], ("NTS".to_string(), Some("1:2".to_string())), "the value it hides follows the views");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": null}));
    assert_eq!(cells(&mut s)["scale"], ("1:2".to_string(), None));
    // Hostile text: long, empty and multi-script text is typed, never a panic.
    for text in ["x".repeat(4000), String::new(), "\u{202e}Ünïcode 図面 \u{1f600}".to_string()] {
        let reply = s.execute("drawing.sheet.set", &json!({"sheet": "Sheet 1", "title_block_overrides": {"department": text}}));
        assert!(reply.is_ok() || reply.is_err());
        run(&mut s, "drawing.inspect", json!({}));
    }
}

/// A new drawing's sheet documents the design, so its title block shows the Design Properties at
/// once: the design's material, and in the ISO 7200 block its part number as the drawing's number.
#[test]
fn a_new_drawings_title_block_shows_the_design_properties() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 10, "body_name": "Plate"}));
    run(&mut s, "document.metadata.set", json!({"values": {"part_number": "1766-02-0011", "material": "AS/NZS 3678 Gr 250"}}));
    run(&mut s, "drawing.create", json!({}));
    assert_eq!(cells(&mut s)["material"].0, "AS/NZS 3678 Gr 250");
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": "iso-7200"}));
    let shown = cells(&mut s);
    assert_eq!(shown["identification_number"].0, "1766-02-0011", "{shown:?}");
    assert_eq!(shown["material"].0, "AS/NZS 3678 Gr 250", "{shown:?}");
}

/// The ISO 7200 block's cells read the model: the sheet's component, a steel block 100 x 50 x 10
/// (50,000 mm³ at 7.85 g/cm³: 392.5 g), holding a steel gauge of 10 mm (7.85 g) that counts until
/// it is a reference. A property taken away shows nothing. An override shows its text and the value
/// it hides, which follows the model; a new block keeps only the overrides of its text cells, and
/// one naming a cell that shows no text, or a field its source doesn't have, is refused.
#[test]
fn a_title_blocks_cells_read_the_model() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name": "Block"}))["component"].clone();
    run(&mut s, "solid.box", json!({"length": 100, "width": 50, "height": 10, "body_name": "Block"}));
    run(&mut s, "component.create", json!({"name": "Gauge", "parent": "Block"}));
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 80, 0], "body_name": "Gauge"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    for body in ["Block", "Gauge"] {
        run(&mut s, "material.assign", json!({"bodies": [body], "material": "Steel"}));
    }
    let properties = json!({"component": "Block", "part_number": "BLK-1", "properties": {"finish": "Zinc plated"}});
    run(&mut s, "component.metadata.set", properties);
    run(&mut s, "drawing.create", json!({}));
    let source = ids::encode(s.drawing("test").unwrap().sources[0].id);
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "documents": {"source": source, "component": component}, "title_block": "iso-7200"}));
    let shown = |s: &mut Session, names: &[&str]| {
        let cells = cells(s);
        names.iter().map(|name| cells[*name].0.clone()).collect::<Vec<_>>()
    };
    let read = ["title", "identification_number", "material", "finish", "mass", "sheet", "general_tolerances", "legal_owner"];
    // The design places components, so its general tolerances are the assembly's note; with no number
    // of its own, the drawing is numbered by the component's part number.
    let note = crate::paper_words::english(solidcraft_doc::drawing::template::ASSEMBLY_NOTE).unwrap();
    let expected = ["Block", "BLK-1", "Steel", "Zinc plated", "0.40 kg", "1/1", note, ""];
    assert_eq!(shown(&mut s, &read), expected);
    in_the_model(&mut s, "component.metadata.set", json!({"component": "Gauge", "bom_type": "reference"}));
    in_the_model(&mut s, "component.metadata.set", json!({"component": "Block", "properties": {"finish": null}}));
    assert_eq!(shown(&mut s, &["mass", "finish"]), ["0.39 kg", ""]);
    // An override, and the value under it moving on.
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"material": "See note 3"}}));
    assert_eq!(cells(&mut s)["material"], ("See note 3".to_string(), Some("Steel".to_string())));
    in_the_model(&mut s, "material.assign", json!({"bodies": ["Block"], "material": "Aluminum"}));
    assert_eq!(cells(&mut s)["material"], ("See note 3".to_string(), Some("Aluminum".to_string())));
    let steps = s.undo.len();
    for (overrides, why) in [
        (json!({"projection": "x"}), "no text cell `projection` to override"),
        (json!({"material": 3}), "`title_block_overrides.material` is text or null"),
        (json!({"material": {"message": "drawing.paper.no_such_word"}}), "SolidCraft has no built-in message `drawing.paper.no_such_word`"),
        (json!({"material": {"text": "Steel"}}), "`title_block_overrides.material` is text or null"),
        (json!("See note 3"), "`title_block_overrides` is {cell: text or null} or null"),
    ] {
        let refusal = refused(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": overrides}));
        assert!(refusal.contains(why), "{refusal}");
    }
    let mut weight = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    weight["cells"][10]["kind"]["text"]["content"] = json!([{"field": {"source": "component", "key": "weight"}}]);
    let refusal = refused(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": weight}));
    assert!(refusal.contains("cell `mass`: the component has no field `weight`"), "{refusal}");
    assert_eq!(s.undo.len(), steps, "nothing refused changed the drawing");
    // A new block keeps the overrides of the text cells it still has; a cell set to null drops its
    // own, and null drops them all.
    let overrides = |s: &Session| sheets(s)[0].title_block_overrides.clone();
    let title = json!({"sheet": "Sheet 1", "title_block_overrides": {"title": "Bracket, left"}});
    run(&mut s, "drawing.sheet.set", title.clone());
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block()}));
    assert_eq!(overrides(&s), BTreeMap::from([("title".to_string(), solidcraft_geom::cell::PaperText::typed("Bracket, left"))]));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"title": null}}));
    assert!(overrides(&s).is_empty());
    run(&mut s, "drawing.sheet.set", title.clone());
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": null}));
    assert!(overrides(&s).is_empty());
    // A new block without that text cell drops its typed text, and the reply names the cell.
    run(&mut s, "drawing.sheet.set", title);
    let mut renamed = serde_json::to_value(solidcraft_geom::title_block::default_block()).unwrap();
    for cell in renamed["cells"].as_array_mut().unwrap().iter_mut().filter(|cell| cell["name"] == "title") {
        cell["name"] = json!("heading");
    }
    let reply = run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": renamed}));
    assert_eq!(reply["lost"], json!(["title"]));
    assert!(overrides(&s).is_empty());
    let reply = run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block": block()}));
    assert!(reply.get("lost").is_none(), "nothing typed, nothing lost: {reply}");
}

/// What `drawing.inspect` gives as a sheet's overrides `drawing.sheet.set` takes back (#22084): a built-in
/// template's note stays the message that follows the drawing's language, and a typed text stays typed.
#[test]
fn overrides_can_be_set_as_they_are_inspected() {
    let mut s = drawing_session();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": {"material": "See note 3"}}));
    let read = run(&mut s, "drawing.inspect", json!({}))["sheets"][0]["title_block_overrides"].clone();
    assert_eq!(read["general_tolerances"], json!({"message": "drawing.paper.template.part_note"}), "{read}");
    let before = s.drawing("test").unwrap().sheets[0].title_block_overrides.clone();
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": null}));
    run(&mut s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "title_block_overrides": read}));
    assert_eq!(s.drawing("test").unwrap().sheets[0].title_block_overrides, before);
}

/// A drawing takes ISO or ASME from its first sheet's paper until it has a dimension: from then a
/// change of paper, or of which sheet is first, leaves how its dimensions are written alone, both
/// ways between A3 and ANSI C (#33961). The standard kept is part of the same undo step, is saved
/// with the drawing, and `drawing.gdt.standard` still changes it.
#[test]
fn a_change_of_paper_keeps_how_existing_dimensions_are_written() {
    let size = |s: &mut Session, size: &str| run(s, "drawing.sheet.set", json!({"sheet": "Sheet 1", "size": {"standard": size}}));
    let profile = |s: &mut Session| run(s, "drawing.inspect", json!({}))["profile"]["id"].as_str().unwrap().to_string();
    // The box is 40 long: ISO writes 40.00, ASME drops a millimetre value's trailing zeros.
    for (first, other, id, text) in [("a3", "ansi_c", "iso_decimal_point", "40.00"), ("ansi_c", "a3", "asme_y14_5", "40")] {
        let mut s = drawing_session();
        let view = run(&mut s, "drawing.view.base", json!({"sheet": "Sheet 1", "view": "front", "scale": "1:1", "position_mm": [150, 150]}));
        size(&mut s, first);
        assert_eq!((profile(&mut s).as_str(), s.drawing("test").unwrap().gdt_standard), (id, None), "no dimension yet: the paper's");
        let kind = json!({"linear": {"a": [0, 0, 0], "b": [40, 0, 0], "direction": "horizontal"}});
        let added = run(&mut s, "drawing.dimension.add", json!({"view": view["view"], "kind": kind}));
        let reads = |s: &mut Session| run(s, "drawing.dimension.inspect", json!({"dimension": added["dimension"]}))["text"].clone();
        assert_eq!(reads(&mut s), text);
        run(&mut s, "drawing.sheet.add", json!({"size": {"standard": other}}));
        let order: Vec<String> = sheets(&s).iter().rev().map(|sheet| ids::encode(sheet.id)).collect();

        for change in ["paper", "order"] {
            let (before, steps) = (s.drawing("test").unwrap().to_json().unwrap(), s.undo.len());
            if change == "paper" {
                size(&mut s, other);
            } else {
                run(&mut s, "drawing.sheet.reorder", json!({"sheets": order}));
            }
            assert_eq!((reads(&mut s), profile(&mut s).as_str()), (json!(text), id), "{first} to {other}: {change}");
            assert_eq!(s.undo.len(), steps + 1, "one undo step");
            let opened = Drawing::from_json(&s.drawing("test").unwrap().to_json().unwrap()).unwrap();
            assert_eq!(opened.drafting_profile().id, id, "saved with it");
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.drawing("test").unwrap().to_json().unwrap(), before, "undo puts all of it back");
        }
        size(&mut s, other);
        size(&mut s, first);
        assert_eq!(reads(&mut s), text, "and back again");
        run(&mut s, "drawing.gdt.standard", json!({"standard": if first == "a3" { "asme" } else { "iso" }}));
        assert_ne!(reads(&mut s), text, "a standard chosen still rewrites it");
    }
}
