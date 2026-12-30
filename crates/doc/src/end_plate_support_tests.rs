use super::*;
use crate::FeatureKind;
use crate::end_cap::Direction;
use crate::end_plate::tests::{add_member, bounds, connector, e, end_at, rect, tube, volume};
use crate::end_plate::{End, Hole, Plate, end_frame, nums};
use serde_json::json;
use std::sync::Arc;

/// A post `B` (a 40 square tube) along X from 0 to 500, its plates' x along world Y and y along
/// world Z, and a bar of each `[x0, y0, y1]`, 20 thick from x0 and 200 high about the post.
fn post_on(bars: &[[f64; 3]]) -> (Document, Vec<u64>) {
    let mut doc = Document::new("support");
    let bars = bars.iter().map(|&[x, y0, y1]| {
        let bar = json!({"type": "box", "corner": [x, y0, -100], "length": "20", "width": (y1 - y0).to_string(), "height": "200"});
        doc.add_feature(serde_json::from_value(bar).unwrap(), None).unwrap()
    });
    let bars = bars.collect();
    add_member(&mut doc, [[0.0, 0.0], [500.0, 0.0]], tube(), "B", json!({}));
    (doc, bars)
}

fn evaluated(doc: &Document) -> Arc<ModelState> {
    let mut model = crate::Model::new();
    model.evaluate(doc);
    model.state()
}

/// A 120 square plate, 10 thick, about the profile.
fn plate() -> Plate {
    rect(-60.0, 60.0, -60.0, 60.0, 10.0)
}

fn hole(x: f64, y: f64) -> Hole {
    Hole { x: e(&x.to_string()), y: e(&y.to_string()), vertical: false }
}

/// The post's end at `x`, number `n`, its plates turned `turn`.
fn end(doc: &Document, st: &ModelState, x: f64, n: u32, turn: f64) -> End {
    End { turn, ..end_at(doc, st, "B", Vec3::X, x, n) }
}

/// What the inward type of `plate` on `ends` finds unsupported.
fn found(doc: &Document, ends: &[(f64, f64)], plate: Plate) -> Unsupported {
    let st = evaluated(doc);
    let ends: Vec<End> = ends.iter().zip(1..).map(|(&(x, turn), n)| end(doc, &st, x, n, turn)).collect();
    found_on(doc, &st, &ends, plate)
}

fn found_on(doc: &Document, st: &ModelState, ends: &[End], plate: Plate) -> Unsupported {
    let vals = doc.evaluation_values();
    let frames: Vec<(u32, EndFrame)> = ends.iter().map(|e| (e.number, end_frame(doc, &vals, 0, st, e).unwrap())).collect();
    let ep = nums(&vals, &plate, &e("16"), &e("0")).unwrap();
    // A connector still to be added: no body is its own.
    let f = Feature { id: 9999, ..doc.features.last().unwrap().clone() };
    unsupported(doc, st, &f, &frames, &ep, None, &[], Direction::Inward).unwrap()
}

fn total(r: &[Region2]) -> f64 {
    r.iter().map(|r| r.area()).sum()
}

fn near(got: f64, want: f64) -> bool {
    (got - want).abs() < 1e-3 * want.max(1.0)
}

/// The plate past the bar at 10 is unsupported, but for what the post covers, out to 20.
const PAST_10: f64 = 50.0 * 120.0 - 10.0 * 40.0;

#[test]
fn a_plate_half_over_a_bar_is_unsupported_past_it_but_not_under_the_post() {
    let (doc, _) = post_on(&[[500.0, -60.0, 10.0]]);
    let u = found(&doc, &[(500.0, 0.0)], plate());
    assert!(u.supported && u.why_not.is_none() && u.partial.is_empty(), "{u:?}");
    assert!(near(total(&u.removed), PAST_10), "{}", total(&u.removed));
}

#[test]
fn two_bars_side_by_side_both_support_the_plate() {
    let (doc, _) = post_on(&[[500.0, -60.0, -10.0], [500.0, 10.0, 60.0]]);
    let u = found(&doc, &[(500.0, 0.0)], plate());
    assert_eq!(u.removed.len(), 2, "the gap above the post and the one below it");
    assert!(near(total(&u.removed), 2.0 * 20.0 * 40.0) && u.why_not.is_none(), "{u:?}");
}

#[test]
fn a_plate_flush_with_a_rounded_tubes_side_is_supported_all_over() {
    let (mut doc, _) = post_on(&[]);
    let rounded = json!({"kind": "rect_tube", "width": "100", "height": "100", "wall": "5", "outer_radius": "10"});
    add_member(&mut doc, [[550.0, -200.0], [550.0, 200.0]], rounded, "C", json!({}));
    let u = found(&doc, &[(500.0, 0.0)], rect(-60.0, 60.0, -50.0, 50.0, 10.0));
    assert!(u.supported && u.removed.is_empty(), "{u:?}");
    // 10 past the tube each side is not.
    let u = found(&doc, &[(500.0, 0.0)], plate());
    assert!(near(total(&u.removed), 2.0 * 10.0 * 120.0), "{}", total(&u.removed));
}

#[test]
fn a_bar_a_millimetre_away_is_no_support_and_strips_under_a_millimetre_dont_count() {
    let (doc, _) = post_on(&[[501.0, -60.0, 10.0]]);
    let u = found(&doc, &[(500.0, 0.0)], plate());
    assert!(!u.supported && u.removed.is_empty() && u.why_not.is_some(), "{u:?}");
    let (doc, _) = post_on(&[[500.0, -60.0, 59.2]]);
    let u = found(&doc, &[(500.0, 0.0)], plate());
    assert!(u.supported && u.removed.is_empty(), "{u:?}");
}

/// Two posts end to end: each plate lies against the other's, not against the bare post's end.
#[test]
fn plates_of_the_type_back_to_back_support_each_other() {
    let (mut doc, _) = post_on(&[]);
    add_member(&mut doc, [[500.0, 0.0], [900.0, 0.0]], tube(), "C", json!({}));
    let st = evaluated(&doc);
    let ends = [end(&doc, &st, 500.0, 1, 0.0), end_at(&doc, &st, "C", Vec3::X, 500.0, 2)];
    let u = found_on(&doc, &st, &ends, plate());
    assert!(u.supported && u.removed.is_empty() && u.partial.is_empty(), "{u:?}");
}

/// The bare end of a post drawn end to end is the other half of a splice, plated later by a
/// connector of its own: it is no support, so it doesn't cut the plate down to its outline.
#[test]
fn a_bare_member_end_against_the_plate_is_no_support() {
    let (mut doc, _) = post_on(&[]);
    add_member(&mut doc, [[500.0, 0.0], [900.0, 0.0]], tube(), "C", json!({}));
    let u = found(&doc, &[(500.0, 0.0)], plate());
    assert!(!u.supported && u.removed.is_empty(), "{u:?}");
}

/// A bolt hole in the bar (another connector's, say) leaves the plate over it whole.
#[test]
fn a_hole_in_what_lies_underneath_is_not_cut_out_of_the_plate() {
    let (mut doc, _) = post_on(&[[500.0, -60.0, 10.0]]);
    let drill = json!({"type": "cylinder", "base": [490, -40, -40], "axis": [1, 0, 0], "radius": "7", "height": "40", "operation": "cut"});
    doc.add_feature(serde_json::from_value(drill).unwrap(), None).unwrap();
    let st = evaluated(&doc);
    let bar = st.bodies.iter().find(|b| b.name != "B").unwrap();
    assert!(volume_of(&st, &bar.name) < 70.0 * 20.0 * 200.0 - 3000.0, "the bar is drilled");
    let u = found(&doc, &[(500.0, 0.0)], plate());
    assert!(near(total(&u.removed), PAST_10), "{}", total(&u.removed));
}

#[test]
fn only_what_no_end_supports_is_removed_and_the_rest_names_its_ends() {
    let (doc, _) = post_on(&[[-20.0, -60.0, 30.0], [500.0, -60.0, 10.0]]);
    let u = found(&doc, &[(0.0, 0.0), (500.0, 0.0)], plate());
    assert!(near(total(&u.removed), 30.0 * 120.0), "{}", total(&u.removed));
    let [(rest, ends)] = &u.partial[..] else { panic!("{u:?}") };
    assert!(near(total(rest), 20.0 * 120.0 - 10.0 * 40.0) && *ends == [2], "{u:?}");
    // Turned half round, the first end's plate has its bar under the other side.
    let u = found(&doc, &[(0.0, 180.0), (500.0, 0.0)], plate());
    assert!(u.removed.is_empty() && u.partial.len() == 2, "{u:?}");
    for (ends, want) in [(vec![1], 30.0 * 120.0), (vec![2], PAST_10)] {
        let (rest, _) = u.partial.iter().find(|(_, e)| *e == ends).unwrap();
        assert!(near(total(rest), want), "{ends:?}: {}", total(rest));
    }
    // An end with nothing underneath has no say.
    let (doc, _) = post_on(&[[500.0, -60.0, 10.0]]);
    let u = found(&doc, &[(0.0, 0.0), (500.0, 0.0)], plate());
    assert!(near(total(&u.removed), PAST_10) && u.partial.is_empty(), "{u:?}");
}

/// An end with nothing underneath has no say in what is supported, but its own member stays
/// covered: turned 45°, its 40 square section reaches 20√2 across the plate, less what its 6 mm
/// corner radius takes off.
#[test]
fn the_plate_is_never_cut_under_the_member_of_an_end_with_nothing_underneath() {
    let (doc, _) = post_on(&[[500.0, -60.0, 10.0]]);
    let u = found(&doc, &[(0.0, 45.0), (500.0, 0.0)], plate());
    let root = std::f64::consts::SQRT_2;
    let s = 20.0 * root - 6.0 * (root - 1.0);
    let want = 50.0 * 120.0 - (s - 10.0) * 2.0 * s;
    // The outline is a polyline, a little inside the corner's arc.
    assert!((total(&u.removed) - want).abs() < 5.0, "{} {want}", total(&u.removed));
}

#[test]
fn a_cut_that_would_split_the_plate_is_refused_with_its_reason() {
    let (doc, _) = post_on(&[[500.0, -60.0, -40.0], [500.0, 40.0, 60.0]]);
    let u = found(&doc, &[(500.0, 0.0)], plate());
    assert!(u.supported && !u.removed.is_empty() && u.why_not.as_ref().is_some_and(|w| w.contains("split")), "{u:?}");
}

/// Adds an inward connector on the post's ends at `xs`, its unsupported areas removed when `trim`.
fn add(doc: &mut Document, xs: &[f64], plate: Plate, holes: Vec<Hole>, trim: bool) -> u64 {
    let st = evaluated(doc);
    let ends = xs.iter().zip(1..).map(|(&x, n)| end(doc, &st, x, n, 0.0)).collect();
    let mut kind = connector(doc, &st, ends, plate, holes, None, Direction::Inward);
    set_trim(&mut kind, trim);
    doc.add_feature(kind, None).unwrap()
}

fn set_trim(kind: &mut FeatureKind, on: bool) {
    let FeatureKind::FrameEndPlate { trim_unsupported, .. } = kind else { panic!() };
    *trim_unsupported = on;
}

fn volume_of(st: &ModelState, name: &str) -> f64 {
    volume(&st.body(name).unwrap().body)
}

const FULL: f64 = 120.0 * 120.0 * 10.0;

#[test]
fn a_trimmed_plate_follows_the_bar_and_comes_back_whole() {
    let (mut doc, bars) = post_on(&[[-20.0, -60.0, 10.0], [500.0, -60.0, 10.0]]);
    let fid = add(&mut doc, &[0.0, 500.0], plate(), vec![], true);
    let mut model = crate::Model::new();
    let mut run = |doc: &Document| {
        model.evaluate(doc);
        let r = model.result(fid).unwrap();
        assert!(r.error.is_none(), "{:?}", r.error);
        (model.state(), r.warning.clone())
    };
    let (st, warning) = run(&doc);
    assert_eq!(warning, None);
    for name in ["EP-1.1", "EP-1.2"] {
        let (v, b) = (volume_of(&st, name), bounds(&st, name));
        assert!(near(v, FULL - PAST_10 * 10.0), "{name}: {v}");
        // Cut on the same side at either end, back to the post.
        assert!((b.max.y - 20.0).abs() < 1e-6 && (b.min.y + 60.0).abs() < 1e-6, "{name}: {b:?}");
    }
    // Both bars reach 20 further: so do the plates.
    for id in bars {
        let mut kind = serde_json::to_value(&doc.feature(id).unwrap().kind).unwrap();
        kind["width"] = json!("90");
        doc.feature_mut(id).unwrap().kind = serde_json::from_value(kind).unwrap();
    }
    let (st, _) = run(&doc);
    assert!(near(volume_of(&st, "EP-1.2"), FULL - 30.0 * 120.0 * 10.0), "{}", volume_of(&st, "EP-1.2"));
    set_trim(&mut doc.feature_mut(fid).unwrap().kind, false);
    let (st, _) = run(&doc);
    assert!(near(volume_of(&st, "EP-1.2"), FULL));
}

#[test]
fn a_trimmed_plate_keeps_its_holes_and_names_those_the_cut_reaches() {
    let (mut doc, _) = post_on(&[[500.0, -60.0, 10.0]]);
    let limited = Plate { edge_limit: Some(e("8")), ..plate() };
    // In the cut, across its edge, 6 from it, and well clear.
    let holes = vec![hole(45.0, 45.0), hole(10.0, -45.0), hole(-5.0, 45.0), hole(-40.0, -40.0)];
    let fid = add(&mut doc, &[500.0], limited, holes, true);
    let (warning, st) = crate::end_plate::tests::run(&doc, fid);
    let warning = warning.unwrap();
    for (n, said) in [(1, true), (2, true), (3, true), (4, false)] {
        assert_eq!(warning.contains(&format!("hole {n} ")), said, "{warning}");
    }
    // Holes 3 and 4 whole; of hole 2 the half on the plate; nothing of hole 1.
    let want = (120.0 * 120.0 - PAST_10 - 2.5 * std::f64::consts::PI * 9.0 * 9.0) * 10.0;
    assert!(near(volume_of(&st, "EP-1.1"), want), "{} {want}", volume_of(&st, "EP-1.1"));
}

#[test]
fn a_plate_that_cant_be_trimmed_is_built_whole_and_says_why() {
    for bars in [&[[500.0, -60.0, -40.0], [500.0, 40.0, 60.0]][..], &[]] {
        let (mut doc, _) = post_on(bars);
        let fid = add(&mut doc, &[500.0], plate(), vec![], true);
        let (warning, st) = crate::end_plate::tests::run(&doc, fid);
        assert!(warning.as_ref().is_some_and(|w| w.contains("unsupported areas were not removed")), "{warning:?}");
        assert!(near(volume_of(&st, "EP-1.1"), FULL));
    }
}

#[test]
fn trimmed_plates_take_their_chamfers_and_the_face_plate_the_same_cut() {
    let (mut doc, _) = post_on(&[[500.0, -60.0, 10.0]]);
    let mut p = plate();
    p.chamfer.top = e("2");
    p.chamfer.hole_top = e("1");
    let fid = add(&mut doc, &[500.0], p, vec![hole(-40.0, 0.0)], true);
    let face = crate::end_plate::FacePlate { plate: plate(), slot: e("0") };
    let FeatureKind::FrameEndPlate { face: f, .. } = &mut doc.feature_mut(fid).unwrap().kind else { panic!() };
    *f = Some(face);
    let (warning, st) = crate::end_plate::tests::run(&doc, fid);
    assert_eq!(warning, None);
    let flat = 120.0 * 120.0 - PAST_10 - std::f64::consts::PI * 81.0;
    assert!(near(volume_of(&st, "EP-1.1 FP"), flat * 10.0), "{}", volume_of(&st, "EP-1.1 FP"));
    let end_plate = volume_of(&st, "EP-1.1");
    assert!(end_plate < flat * 10.0 - 500.0 && end_plate > flat * 10.0 - 1500.0, "{end_plate}");
}

/// The face plate's own limit and holes are asked about too.
#[test]
fn a_hole_the_cut_reaches_only_on_the_face_plate_is_named() {
    let (mut doc, _) = post_on(&[[500.0, -60.0, 10.0]]);
    let fid = add(&mut doc, &[500.0], plate(), vec![hole(-5.0, 45.0)], true);
    let face = crate::end_plate::FacePlate { plate: Plate { edge_limit: Some(e("8")), ..plate() }, slot: e("0") };
    let FeatureKind::FrameEndPlate { face: f, .. } = &mut doc.feature_mut(fid).unwrap().kind else { panic!() };
    *f = Some(face);
    let warning = crate::end_plate::tests::run(&doc, fid).0.unwrap();
    assert!(warning.contains("EP-1: Face plate: hole 1 is nearer") && !warning.contains("EP-1: hole 1"), "{warning}");
}

/// A cut plate that can't be built is reported as not cut, with the reason, and no hole as in it.
#[test]
fn a_cut_plate_that_cant_be_built_is_reported_as_not_cut() {
    let (mut doc, _) = post_on(&[[500.0, -60.0, 10.0]]);
    let fid = add(&mut doc, &[500.0], plate(), vec![hole(45.0, 45.0)], true);
    let vals = doc.evaluation_values();
    let mut model = crate::Model::new();
    model.evaluate(&doc);
    let (before, f) = (model.state_before(fid), doc.feature(fid).unwrap());
    let ep = nums(&vals, &plate(), &e("16"), &e("0")).unwrap();
    let at = [HoleAt { x: 45.0, y: 45.0, vertical: false }];
    let good = crate::end_plate::trimmed(&doc, &vals, f, &before, &ep, None, &at);
    assert!(good.unsupported.why_not.is_none() && good.lines[0].contains("hole 1"), "{:?}", good.lines);
    // Edge chamfers thicker than the plate: the solid refuses them, the outline doesn't look.
    let bad = crate::end_plate::trimmed(&doc, &vals, f, &before, &PlateNums { ch: [20.0; 5], ..ep }, None, &at);
    assert!(bad.unsupported.why_not.is_some() && bad.lines.len() == 1 && bad.lines[0].contains("were not removed"), "{:?}", bad.lines);
}

#[test]
fn the_flag_is_saved_only_when_on() {
    let (mut doc, _) = post_on(&[]);
    let fid = add(&mut doc, &[500.0], plate(), vec![], false);
    let saved = |doc: &Document| serde_json::to_value(&doc.feature(fid).unwrap().kind).unwrap();
    assert!(saved(&doc).get("trim_unsupported").is_none());
    set_trim(&mut doc.feature_mut(fid).unwrap().kind, true);
    assert_eq!(saved(&doc)["trim_unsupported"], json!(true));
    let back: FeatureKind = serde_json::from_value(saved(&doc)).unwrap();
    assert_eq!(serde_json::to_value(&back).unwrap(), saved(&doc));
}
