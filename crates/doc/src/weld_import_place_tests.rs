use serde_json::{Value, json};

use super::*;
use crate::weld::WeldRecord;
use crate::{Model, ModelState};

/// Three 1 mm sheets, 100 by 60, stacked from z = 0: features 1 (bottom), 2 and 3 (top, its outer
/// face at z = 3), a block (4) standing on the top sheet around x = 80, and a sheet (5) far off.
fn stack() -> Model {
    model(vec![
        boxed(1, [0.0, 0.0, 0.0], [100.0, 60.0, 1.0]),
        boxed(2, [0.0, 0.0, 1.0], [100.0, 60.0, 1.0]),
        boxed(3, [0.0, 0.0, 2.0], [100.0, 60.0, 1.0]),
        boxed(4, [75.0, 25.0, 3.0], [10.0, 10.0, 5.0]),
        boxed(5, [300.0, 0.0, 0.0], [100.0, 60.0, 1.0]),
    ])
}

fn boxed(id: u64, corner: [f64; 3], size: [f64; 3]) -> Value {
    json!({"id": id, "name": format!("Box{id}"), "type": "box", "corner": corner,
        "length": size[0].to_string(), "width": size[1].to_string(), "height": size[2].to_string()})
}

fn model(features: Vec<Value>) -> Model {
    let doc = crate::Document { features: serde_json::from_value(Value::Array(features)).unwrap(), ..crate::Document::default() };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    model
}

fn name(st: &ModelState, feature: u64) -> String {
    st.bodies.iter().find(|b| b.feature == feature).unwrap().name.clone()
}

fn row(n: usize, id: Option<&str>, point: [f64; 3]) -> PointRow {
    PointRow { row: n, external_id: id.map(str::to_string), point, diameter: 5.0, top_sheet: None, sheets: Vec::new() }
}

fn placed(rows: &[PointRow], st: &ModelState, welds: &[WeldRecord], options: &Options) -> Placement {
    let parts: Vec<&ModelBody> = st.bodies.iter().collect();
    place(rows, &parts, welds, options).unwrap()
}

fn failed(rows: &[PointRow], st: &ModelState, welds: &[WeldRecord]) -> Vec<String> {
    let out = placed(rows, st, welds, &Options::default());
    out.failed.iter().map(ToString::to_string).collect()
}

fn record(number: u32, settings: &WeldSettings) -> WeldRecord {
    WeldRecord {
        id: u64::from(number) + 100,
        number,
        label: None,
        settings: settings.clone(),
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
        review: None,
        tests: Vec::new(),
    }
}

#[test]
fn a_point_becomes_one_spot_through_every_sheet_under_it() {
    let model = stack();
    let st = model.state();
    let (bottom, middle, top) = (name(&st, 1), name(&st, 2), name(&st, 3));
    let options = Options { system: Some("BIW".into()), ..Options::default() };
    let out = placed(&[row(2, Some("SP001"), [25.0, 40.0, 3.0])], &st, &[], &options);
    assert!(out.failed.is_empty(), "{:?}", out.failed);
    let s = &out.placed[0].settings;
    assert_eq!((out.placed[0].row, out.placed[0].external_id.as_deref()), (2, Some("SP001")));
    assert_eq!((s.weld_type.as_str(), s.process.as_deref()), ("spot", Some("21")));
    assert_eq!(s.size.iter().map(|(k, v)| (k.as_str(), *v)).collect::<Vec<_>>(), [("d", 5.0)], "the file's diameter and nothing else");
    let point = &s.picks["point"];
    assert_eq!((point.len(), point[0].body.as_deref(), point[1].point), (2, Some(top.as_str()), Some([25.0, 40.0, 3.0])), "the point is not moved");
    assert_eq!(point[1].source, Some(PickSource { id: "SP001".into(), system: Some("BIW".into()) }));
    assert!(point[0].name.is_some(), "built once, so its face is named");
    // every sheet under the spot is written out, nearest first: the builder never reduces the stack
    let area: Vec<_> = s.picks["area"].iter().map(|p| p.body.clone().unwrap()).collect();
    assert_eq!(area, [middle.clone(), bottom.clone()]);
    s.validate().unwrap();
    // the same stack, named by the file in another order
    let mut named = row(2, None, [25.0, 40.0, 3.0]);
    (named.top_sheet, named.sheets) = (Some(top), vec![bottom.clone(), middle.clone()]);
    let out = placed(&[named.clone()], &st, &[], &Options::default());
    assert!(out.failed.is_empty(), "{:?}", out.failed);
    let area: Vec<_> = out.placed[0].settings.picks["area"].iter().map(|p| p.body.clone().unwrap()).collect();
    assert_eq!(area, [middle.clone(), bottom], "nearest first");
    assert_eq!(out.placed[0].settings.picks["point"][1].source, None);
    // two of the three sheets, as the file says: the third is not added
    named.sheets = vec![middle.clone()];
    let out = placed(&[named], &st, &[], &Options::default());
    let area: Vec<_> = out.placed[0].settings.picks["area"].iter().map(|p| p.body.clone().unwrap()).collect();
    assert_eq!(area, [middle]);
}

/// w933: a sheet 12 thick on one 12 thick, the lower one named by the file or not: both rows are placed, and the second
/// is told to be the first one's spot. One named 13 below the upper sheet, farther than that is thick, is not under it.
#[test]
fn a_sheet_under_one_thicker_than_the_reach_is_under_the_spot_w933() {
    let size = |thick: f64| [100.0, 60.0, thick];
    let model = model(vec![boxed(1, [0.0, 0.0, 0.0], size(12.0)), boxed(2, [0.0, 0.0, 12.0], size(12.0)), boxed(3, [0.0, 0.0, -2.0], size(1.0))]);
    let st = model.state();
    let (lower, upper, far) = (name(&st, 1), name(&st, 2), name(&st, 3));
    let at = [25.0, 40.0, 24.0];
    let named = |sheet: &str| {
        let mut r = row(2, None, at);
        (r.top_sheet, r.sheets) = (Some(upper.clone()), vec![sheet.to_owned()]);
        r
    };
    let out = placed(&[named(&lower)], &st, &[], &Options::default());
    assert!(out.failed.is_empty(), "{:?}", out.failed);
    let mut clicked = out.placed[0].settings.clone();
    clicked.picks.remove("area");
    clicked.picks.get_mut("point").unwrap().truncate(1);
    let again = failed(&[named(&lower)], &st, &[record(9, &clicked)]);
    assert_eq!(again, ["row 2: weld W9 already has a spot at this place, on the same sheets"]);
    assert!(failed(&[named(&far)], &st, &[])[0].contains("within 24 mm below the point"));
}

#[test]
fn a_point_or_a_sheet_that_does_not_fit_is_the_rows_error() {
    let model = stack();
    let st = model.state();
    let (bottom, top, block, far) = (name(&st, 1), name(&st, 3), name(&st, 4), name(&st, 5));
    let at = [25.0, 40.0, 3.0];
    let with = |top_sheet: Option<&str>, sheets: &[&str], point: [f64; 3]| {
        let mut r = row(7, None, point);
        (r.top_sheet, r.sheets) = (top_sheet.map(str::to_string), sheets.iter().map(|s| (*s).to_string()).collect());
        failed(&[r], &st, &[])
    };
    assert!(with(None, &[], [25.0, 40.0, 9.0])[0].starts_with("row 7: the point is on no body"), "in the air");
    assert!(with(None, &[], [0.0, 40.0, 3.0])[0].contains("lies on 2 faces"), "on an edge");
    assert!(with(Some(&top), &[], [25.0, 40.0, 2.5])[0].starts_with(&format!("row 7, `top_sheet`: the point is not on `{top}`")), "inside the sheet");
    assert_eq!(with(Some("Nobody"), &[], at), ["row 7, `top_sheet`: no body is named `Nobody`"]);
    assert_eq!(with(Some(&top), &["Nobody"], at), ["row 7, `sheets`: no body is named `Nobody`"]);
    assert!(with(Some(&top), &[&far], at)[0].starts_with(&format!("row 7, `sheets`: the spot's line does not meet `{far}`")), "never left out");
    assert!(with(Some(&top), &[&top], at)[0].contains("is the top sheet"));
    assert!(with(Some(&top), &[&bottom, &bottom], at)[0].contains("is named twice"));
    // the top sheet's inner face, z = 2: the stack lies out of that face, and the row was a mark on the one sheet
    let middle = name(&st, 2);
    let inner = with(Some(&top), &[], [25.0, 40.0, 2.0]);
    assert!(inner[0].starts_with(&format!("row 7: the point is on the face of `{top}` toward `{middle}`")), "{inner:?}");
    // under the block the point is on two bodies: the file has to say which is the top sheet
    let both = with(None, &[], [80.0, 30.0, 3.0]);
    assert!(both[0].starts_with("row 7, `top_sheet`: the point is on 2 bodies") && both[0].contains(&block), "{both:?}");
    // weld playground: a spot on a sheet with none under it is its mark on that sheet, not refused
    let lone = with(Some(&far), &[], [350.0, 30.0, 1.0]);
    assert!(lone.is_empty(), "{lone:?}");
}

#[test]
fn a_point_between_the_sheets_goes_out_to_the_top_sheets_outer_face() {
    let model = stack();
    let st = model.state();
    let (bottom, middle, top) = (name(&st, 1), name(&st, 2), name(&st, 3));
    let between = Options { coordinates: Coordinates::Interface, ..Options::default() };
    let at = |z: f64, top_sheet: Option<&str>| {
        let mut r = row(2, None, [25.0, 40.0, z]);
        r.top_sheet = top_sheet.map(str::to_string);
        placed(&[r], &st, &[], &between)
    };
    // the top sheet is z = 2 to 3: from its inner face it is 1 mm to the outer one. From between the
    // two sheets under it, z = 1, it is 2 mm, along the lowest sheet's normal.
    for (z, by) in [(2.0, 1.0), (1.0, 2.0)] {
        let out = at(z, Some(&top));
        assert!(out.failed.is_empty(), "{:?}", out.failed);
        let moved = out.placed[0].moved.unwrap();
        assert!((moved - by).abs() < 1e-9, "{moved} from z = {z}");
        let picks = &out.placed[0].settings.picks;
        let point = picks["point"][1].point.unwrap();
        assert!(point.iter().zip([25.0, 40.0, 3.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{point:?}");
        let area: Vec<_> = picks["area"].iter().map(|p| p.body.clone().unwrap()).collect();
        assert_eq!(area, [middle.clone(), bottom.clone()], "the whole stack, as from a point on the outer face");
    }
    let why = |out: Placement| out.failed[0].to_string();
    assert!(why(at(2.0, None)).starts_with("row 2, `top_sheet`: a point between two sheets does not say"));
    assert!(why(at(2.5, Some(&top))).contains("the point is not between"), "inside the sheet, on no face");
    assert!(why(at(3.0, Some(&top))).contains("no sheet is under"), "on the outer face: a file of the other kind");
    assert_eq!(placed(&[row(2, None, [25.0, 40.0, 3.0])], &st, &[], &Options::default()).placed[0].moved, None);
}

/// H37: a top sheet 12 thick, z 12 to 24, on one 12 thick. A point between them, z 12, goes 12 out to z 24. From a sheet
/// 13 under the top one, farther than that is thick, it does not.
#[test]
fn a_point_under_a_top_sheet_thicker_than_the_reach_goes_out_through_it_h37() {
    let size = |thick: f64| [100.0, 60.0, thick];
    let model = model(vec![boxed(1, [0.0, 0.0, 0.0], size(12.0)), boxed(2, [0.0, 0.0, 12.0], size(12.0)), boxed(3, [0.0, 0.0, -2.0], size(1.0))]);
    let st = model.state();
    let (lower, upper) = (name(&st, 1), name(&st, 2));
    let between = Options { coordinates: Coordinates::Interface, ..Options::default() };
    let at = |z: f64, sheets: &[&String]| {
        let mut r = row(2, None, [25.0, 40.0, z]);
        (r.top_sheet, r.sheets) = (Some(upper.clone()), sheets.iter().map(|s| (*s).clone()).collect());
        placed(&[r], &st, &[], &between)
    };
    for sheets in [&[][..], &[&lower][..]] {
        let out = at(12.0, sheets);
        assert!(out.failed.is_empty(), "{:?}", out.failed);
        assert!((out.placed[0].moved.unwrap() - 12.0).abs() < 1e-9, "{:?}", out.placed[0].moved);
        let point = out.placed[0].settings.picks["point"][1].point.unwrap();
        assert!((point[2] - 24.0).abs() < 1e-9, "{point:?}");
    }
    assert!(at(-1.0, &[]).failed[0].to_string().contains("the point is not between"));
}

#[test]
fn a_spot_or_an_id_that_is_there_already_is_refused() {
    let model = stack();
    let st = model.state();
    let at = [25.0, 40.0, 3.0];
    // in the file: the same id, and the same place within the distance
    let rows =
        [row(2, Some("A"), at), row(3, Some("A"), [45.0, 40.0, 3.0]), row(4, Some("B"), [25.03, 40.0, 3.0]), row(5, Some("C"), [25.2, 40.0, 3.0])];
    let out = placed(&rows, &st, &[], &Options::default());
    assert_eq!(out.placed.iter().map(|p| p.row).collect::<Vec<_>>(), [2, 5], "0.2 mm apart is another spot");
    let found: Vec<String> = out.failed.iter().map(ToString::to_string).collect();
    assert_eq!(found[0], "row 3, `external_id`: the id is also row 2's: an id is in a file once");
    assert_eq!(found[1], "row 4: row 2 has a spot at this place, on the same sheets");
    let wider = Options { duplicate_distance: 0.5, ..Options::default() };
    assert_eq!(placed(&rows, &st, &[], &wider).placed.iter().map(|p| p.row).collect::<Vec<_>>(), [2]);
    // in the design: a weld at the place, and a weld with the id wherever it is
    let welds = [record(4, &out.placed[0].settings)];
    assert_eq!(failed(&[row(2, None, [25.0, 40.02, 3.0])], &st, &welds), ["row 2: weld W4 already has a spot at this place, on the same sheets"]);
    assert_eq!(
        failed(&[row(2, Some("A"), [60.0, 20.0, 3.0])], &st, &welds),
        ["row 2, `external_id`: the id `A` is already on a point of weld W4"],
        "the id is checked even when the coordinates changed"
    );
    let other_system = Options { system: Some("Line 2".into()), ..Options::default() };
    assert!(placed(&[row(2, Some("A"), [60.0, 20.0, 3.0])], &st, &welds, &other_system).failed.is_empty(), "another system's `A`");
    assert!(failed(&[row(2, Some("Z"), [60.0, 20.0, 3.0])], &st, &welds).is_empty());
    // a spot saved by a click alone, with no sheets named, is found the way the builder finds it
    let mut clicked = out.placed[0].settings.clone();
    clicked.picks.remove("area");
    clicked.picks.get_mut("point").unwrap().truncate(1);
    assert_eq!(failed(&[row(2, None, at)], &st, &[record(9, &clicked)]), ["row 2: weld W9 already has a spot at this place, on the same sheets"]);
}

#[test]
fn a_spot_the_design_has_is_skipped_or_updated_when_asked_for() {
    let model = stack();
    let st = model.state();
    // W4 (`A`, with a WPS of its own) and W5 (`B`), 20 mm apart
    let (at_a, at_b, free) = ([25.0, 40.0, 3.0], [45.0, 40.0, 3.0], [65.0, 40.0, 3.0]);
    let first = placed(&[row(2, Some("A"), at_a), row(3, Some("B"), at_b)], &st, &[], &Options::default());
    let mut welds = vec![record(4, &first.placed[0].settings), record(5, &first.placed[1].settings)];
    welds[0].settings.wps = Some("WPS-7".into());
    let told = |out: &Placement| out.failed.iter().map(ToString::to_string).collect::<Vec<_>>();
    // skip: by the id wherever the file has it now, and by the place (0.02 mm off); the new one is placed
    let skip = Options { duplicates: Duplicates::Skip, ..Options::default() };
    let out = placed(&[row(2, Some("A"), [60.0, 20.0, 3.0]), row(3, None, [45.02, 40.0, 3.0]), row(4, Some("C"), free)], &st, &welds, &skip);
    assert!(out.failed.is_empty(), "{:?}", out.failed);
    assert_eq!(out.skipped.iter().map(|s| (s.row, s.weld)).collect::<Vec<_>>(), [(2, 0), (3, 1)]);
    assert_eq!(out.placed.iter().map(|p| (p.row, p.updates)).collect::<Vec<_>>(), [(4, None)]);
    // `B` is in the design and not in the file: told, as `A` is not; a file without ids tells nothing
    assert_eq!(out.missing, [Missing { external_id: "B".into(), weld: 1 }]);
    assert!(placed(&[row(2, None, free)], &st, &welds, &skip).missing.is_empty());
    // update: the two spots change places, and `A` its diameter; what the file does not hold stays
    let update = Options { duplicates: Duplicates::Update, ..Options::default() };
    let mut a = row(2, Some("A"), at_b);
    a.diameter = 4.0;
    let out = placed(&[a.clone(), row(3, Some("B"), at_a), row(4, Some("C"), free)], &st, &welds, &update);
    assert!(out.failed.is_empty(), "{:?}", out.failed);
    assert_eq!(out.placed.iter().map(|p| p.updates).collect::<Vec<_>>(), [Some(0), Some(1), None]);
    let s = &out.placed[0].settings;
    assert_eq!((s.size["d"], s.wps.as_deref(), s.picks["point"][1].point), (4.0, Some("WPS-7"), Some(at_b)));
    assert_eq!(s.sources().map(|source| source.id.as_str()).collect::<Vec<_>>(), ["A"]);
    // `B`'s row fails, so `B` stays where `A` would go: `A` is not put on top of it
    let out = placed(&[a, row(3, Some("B"), [25.0, 40.0, 9.0])], &st, &welds, &update);
    assert!(out.placed.is_empty());
    assert_eq!(told(&out)[0], "row 2: weld W5 already has a spot at this place, on the same sheets");
    assert!(told(&out)[1].starts_with("row 3: the point is on no body"), "{:?}", out.failed);
    // a place alone, with another id, is not the weld's: still an error
    let out = placed(&[row(2, Some("Z"), at_a)], &st, &welds, &update);
    assert_eq!(told(&out), ["row 2: weld W4 already has a spot at this place, on the same sheets"]);
    // two spots in one weld share its diameter: neither can be updated alone
    let mut second = welds[0].settings.picks["point"][1].clone();
    (second.point, second.source) = (Some(free), None);
    welds[0].settings.picks.get_mut("point").unwrap().push(second);
    let out = placed(&[row(2, Some("A"), [60.0, 20.0, 3.0])], &st, &welds, &update);
    assert!(out.placed.is_empty() && told(&out)[0].contains("weld W4 has 2 spots"), "{:?}", out.failed);
}

#[test]
fn a_file_past_the_designs_welds_is_refused_before_anything_is_built() {
    let parts: Vec<&ModelBody> = Vec::new();
    let rows: Vec<PointRow> = (0..=MAX_WELDS).map(|i| row(i + 2, None, [0.0; 3])).collect();
    let whole = place(&rows, &parts, &[], &Options::default()).unwrap_err();
    assert_eq!((whole.row, whole.reason.contains("at most")), (0, true), "{whole}");
    for bad in [-1.0, f64::NAN, f64::INFINITY, 1e9] {
        assert!(place(&rows[..1], &parts, &[], &Options { duplicate_distance: bad, ..Options::default() }).is_err(), "{bad}");
    }
    assert!(place(&rows[..1], &parts, &[], &Options { system: Some("a\nb".into()), ..Options::default() }).is_err());
}
