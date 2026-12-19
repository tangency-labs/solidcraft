//! `weld.unwelded` on a base and a wall: what a design with no welds, one weld, tacks only, a
//! lost weld and an excluded pair report.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_feature_weld::weld_joints::DEFAULT_REACH_MM;

use super::{WeldRecord, WeldSettings, WeldUnwelded, unwelded};
use crate::{Model, ModelBody, ModelState};

const UP: [f64; 3] = [0.0, 0.0, 1.0];

/// The record face of `b` that is a plane square to `n` through `p`.
fn face_at(b: &solidcraft_kernel::Body, n: [f64; 3], p: [f64; 3]) -> usize {
    (0..b.face_count())
        .find(|&f| b.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
        .unwrap_or_else(|| panic!("no face square to {n:?} through {p:?}"))
}

/// The design of `features`, evaluated.
fn evaluated(features: Vec<Value>) -> Model {
    let doc = crate::Document { features: serde_json::from_value(Value::Array(features)).unwrap(), ..crate::Document::default() };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    model
}

/// A box feature `id` from `corner`, `size` long in x, y and z.
fn boxed(id: u64, corner: [f64; 3], size: [f64; 3]) -> Value {
    json!({"id": id, "name": format!("Box{id}"), "type": "box", "corner": corner,
        "length": size[0].to_string(), "width": size[1].to_string(), "height": size[2].to_string()})
}

/// The part feature `feature` made.
fn part(st: &ModelState, feature: u64) -> &ModelBody {
    st.bodies.iter().find(|b| b.feature == feature).unwrap_or_else(|| panic!("no part of feature {feature}"))
}

fn parts(st: &ModelState) -> Vec<&ModelBody> {
    st.bodies.iter().collect()
}

/// The base and the wall's names, in that order.
fn names(st: &ModelState) -> [String; 2] {
    [part(st, 1).name.clone(), part(st, 2).name.clone()]
}

fn groups_sorted(report: &WeldUnwelded) -> Vec<Vec<String>> {
    let mut groups = report.groups.clone();
    for group in &mut groups {
        group.sort();
    }
    groups.sort();
    groups
}

/// A base plate (feature 1) and a wall standing on it (feature 2): a joint the fillet runs along
/// between them.
fn tee() -> Model {
    evaluated(vec![boxed(1, [-40.0, -20.0, 0.0], [80.0, 40.0, 8.0]), boxed(2, [-8.0, -20.0, 8.0], [16.0, 40.0, 32.0])])
}

/// A face pick: face `index` of `part`, picked at `p`, not named.
fn face(part: &ModelBody, index: usize, p: [f64; 3]) -> solidcraft_feature_weld::weld::WeldPick {
    solidcraft_feature_weld::weld::WeldPick {
        point: None,
        edge: None,
        face: Some(p),
        body: Some(part.name.clone()),
        index: Some(index),
        name: None,
        from_edges: None,
        source: None,
    }
}

/// The settings of `weld_type` on the tee's joint: the wall's left face and the base's top face,
/// picked on their faces at the joint.
fn on_joint(st: &ModelState, weld_type: &str, size: &[(&str, f64)], tack_mode: Option<&str>) -> WeldSettings {
    let (base, wall) = (part(st, 1), part(st, 2));
    let line = vec![
        face(wall, face_at(&wall.body, [-1.0, 0.0, 0.0], [-8.0, 0.0, 20.0]), [-8.0, 0.0, 20.0]),
        face(base, face_at(&base.body, UP, [-15.0, 0.0, 8.0]), [-15.0, 0.0, 8.0]),
    ];
    WeldSettings {
        weld_type: weld_type.into(),
        size: size.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        tack_mode: tack_mode.unwrap_or_default().into(),
        picks: [("line".to_owned(), line)].into_iter().collect(),
        ..WeldSettings::default()
    }
}

/// The settings of a fillet picked where no joint runs: the wall's top face and the base's top
/// face.
fn off_joint(st: &ModelState) -> WeldSettings {
    let (base, wall) = (part(st, 1), part(st, 2));
    let mut settings = on_joint(st, "fillet", &[("z", 5.0)], None);
    settings.picks.get_mut("line").unwrap()[0] = face(wall, face_at(&wall.body, UP, [0.0, 0.0, 40.0]), [0.0, 0.0, 40.0]);
    let _ = base;
    settings
}

/// Whether a stretch lies along the inside corner at x: -8 is the covered corner, 8 the far one,
/// which shares the base's top face with it.
fn along_x(s: &super::UnsealedStretch, x: f64) -> bool {
    s.ends.iter().all(|p| (p[0] - x).abs() < 1e-9)
}

fn record(settings: WeldSettings) -> WeldRecord {
    WeldRecord { id: 1, number: 1, label: None, settings, symbol: None, symbol_place: None }
}

#[test]
fn a_tee_with_no_welds_lists_its_joints_and_two_groups() {
    let model = tee();
    let st = model.state();
    let report = unwelded(&parts(&st), &[], DEFAULT_REACH_MM, &BTreeSet::new(), None, false).unwrap();
    assert_eq!(report.unwelded.len(), 1, "{:?}", report.unwelded);
    let pair = &report.unwelded[0];
    assert_eq!(pair.parts, names(&st));
    assert!(!pair.joints.is_empty(), "{:?}", pair.joints);
    assert!(pair.joints.iter().any(|j| j.kind == "inside_corner"), "{:?}", pair.joints);
    assert!(pair.joints.iter().all(|j| j.length_mm > 15.0), "{:?}", pair.joints);
    assert!(!pair.tacks_only);
    assert!(pair.welds.is_empty());
    assert_eq!(report.groups.len(), 2, "{:?}", report.groups);
    assert!(report.groups.iter().all(|g| g.len() == 1), "{:?}", report.groups);
    assert!(report.unchecked.is_empty(), "{:?}", report.unchecked);
}

#[test]
fn a_built_fillet_joins_the_pair_into_one_group() {
    let model = tee();
    let st = model.state();
    let welds = [record(on_joint(&st, "fillet", &[("z", 5.0)], None))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, false).unwrap();
    assert!(report.unwelded.is_empty(), "{:?}", report.unwelded);
    assert_eq!(groups_sorted(&report), vec![names(&st).to_vec()]);
}

#[test]
fn a_pair_held_only_by_tacks_is_listed_and_marked() {
    let model = tee();
    let st = model.state();
    let welds = [record(on_joint(&st, "tack", &[("l", 10.0), ("n", 3.0)], Some("count")))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, false).unwrap();
    assert_eq!(report.unwelded.len(), 1, "{:?}", report.unwelded);
    assert!(report.unwelded[0].tacks_only, "{:?}", report.unwelded[0]);
    // but the tacks still hold the parts together as one group
    assert_eq!(groups_sorted(&report), vec![names(&st).to_vec()]);
}

#[test]
fn an_excluded_pair_is_not_listed_in_either_order() {
    let model = tee();
    let st = model.state();
    let [a, b] = names(&st);
    // stored the other way round
    let excluded: BTreeSet<[String; 2]> = [[b, a]].into_iter().collect();
    let report = unwelded(&parts(&st), &[], DEFAULT_REACH_MM, &excluded, None, false).unwrap();
    assert!(report.unwelded.is_empty(), "{:?}", report.unwelded);
}

#[test]
fn a_selection_reports_only_the_named_parts_but_follows_every_weld() {
    let model = tee();
    let st = model.state();
    let welds = [record(on_joint(&st, "fillet", &[("z", 5.0)], None))];
    let selected: BTreeSet<String> = [part(&st, 1).name.clone()].into_iter().collect();
    // the fillet builds on the wall too, so the base is in one group with it; the wall itself is
    // not reported
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), Some(&selected), false).unwrap();
    assert!(report.unwelded.is_empty(), "{:?}", report.unwelded);
    assert_eq!(report.groups, vec![vec![part(&st, 1).name.clone()]]);
    assert!(report.unchecked.is_empty(), "{:?}", report.unchecked);
}

#[test]
fn a_pair_whose_weld_does_not_build_is_listed_with_its_weld() {
    let model = tee();
    let st = model.state();
    let welds = [record(off_joint(&st))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, false).unwrap();
    assert_eq!(report.unwelded.len(), 1, "{:?}", report.unwelded);
    let pair = &report.unwelded[0];
    assert_eq!(pair.welds.len(), 1, "{:?}", pair.welds);
    assert_eq!(pair.welds[0].number, 1);
    assert!(matches!(pair.welds[0].status, "failed" | "no_longer_fits" | "lost" | "ambiguous"), "{:?}", pair.welds[0]);
    assert!(!pair.tacks_only);
}

#[test]
fn sealed_reports_the_joint_lines_no_continuous_weld_covers() {
    let model = tee();
    let st = model.state();
    // a fillet on the joint covers that joint line; the joint lines it does not run along stay
    // unsealed
    // a fillet on the joint covers that joint line; the joint line on the wall's far side, which
    // shares the base's top face with it, stays unsealed
    let welds = [record(on_joint(&st, "fillet", &[("z", 5.0)], None))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, true).unwrap();
    assert!(!report.unsealed.iter().any(|s| along_x(s, -8.0)), "{:?}", report.unsealed);
    assert!(report.unsealed.iter().any(|s| along_x(s, 8.0)), "{:?}", report.unsealed);
    assert!(report.unsealed.iter().all(|s| s.parts == names(&st)));
    // a pair with no weld that joins it is in `unwelded`, never in `unsealed`
    let welds = [record(off_joint(&st))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, true).unwrap();
    assert_eq!(report.unwelded.len(), 1, "{:?}", report.unwelded);
    assert!(report.unsealed.is_empty(), "{:?}", report.unsealed);
}
