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
    // under the block the point is on two bodies: the file has to say which is the top sheet
    let both = with(None, &[], [80.0, 30.0, 3.0]);
    assert!(both[0].starts_with("row 7, `top_sheet`: the point is on 2 bodies") && both[0].contains(&block), "{both:?}");
    // weld playground: a spot on a sheet with none under it is its mark on that sheet, not refused
    let lone = with(Some(&far), &[], [350.0, 30.0, 1.0]);
    assert!(lone.is_empty(), "{lone:?}");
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
fn a_file_past_the_designs_welds_is_refused_before_anything_is_built() {
    let parts: Vec<&ModelBody> = Vec::new();
    let rows: Vec<PointRow> = (0..=MAX_WELDS).map(|i| row(i + 2, None, [0.0; 3])).collect();
    let whole = place(&rows, &parts, &[], &Options::default()).unwrap_err();
    assert_eq!((whole.row, whole.reason.contains("at most")), (0, true), "{whole}");
    for bad in [-1.0, f64::NAN, f64::INFINITY, 1e9] {
        assert!(place(&rows[..1], &parts, &[], &Options { duplicate_distance: bad, system: None }).is_err(), "{bad}");
    }
    assert!(place(&rows[..1], &parts, &[], &Options { system: Some("a\nb".into()), ..Options::default() }).is_err());
}
