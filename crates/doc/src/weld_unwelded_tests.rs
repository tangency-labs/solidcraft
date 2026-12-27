//! `weld.unwelded` on a base and a wall: what a design with no welds, one weld, tacks only, a
//! lost weld and an excluded pair report.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_feature_weld::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind, PartFace};
use solidcraft_kernel::RunArc;

use super::{Followed, WeldRecord, WeldSettings, WeldUnwelded, beads_cover, unwelded};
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
    WeldRecord { id: 1, number: 1, label: None, settings, symbol: None, symbol_place: None, suppressed: false, symbol_deleted: false }
}

#[test]
fn a_tee_with_no_welds_lists_its_joints_and_two_groups() {
    let model = tee();
    let st = model.state();
    let report = unwelded(&parts(&st), &[], DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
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
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    assert!(report.unwelded.is_empty(), "{:?}", report.unwelded);
    assert_eq!(groups_sorted(&report), vec![names(&st).to_vec()]);
}

#[test]
fn a_pair_held_only_by_tacks_is_listed_and_marked() {
    let model = tee();
    let st = model.state();
    let welds = [record(on_joint(&st, "tack", &[("l", 10.0), ("n", 3.0)], Some("count")))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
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
    let report = unwelded(&parts(&st), &[], DEFAULT_REACH_MM, &excluded, None, &[], false).unwrap();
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
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), Some(&selected), &[], false).unwrap();
    assert!(report.unwelded.is_empty(), "{:?}", report.unwelded);
    assert_eq!(report.groups, vec![vec![part(&st, 1).name.clone()]]);
    assert!(report.unchecked.is_empty(), "{:?}", report.unchecked);
}

#[test]
fn a_pair_whose_weld_does_not_build_is_listed_with_its_weld() {
    let model = tee();
    let st = model.state();
    let welds = [record(off_joint(&st))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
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
    // one continuous weld on one side is enough: the fillet on the wall's left face runs the
    // joint's whole length, so it seals the far corner too, which shares the base's top face,
    // and the flush lines at the wall's front and back, which join the two closed corners
    let welds = [record(on_joint(&st, "fillet", &[("z", 5.0)], None))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    assert!(report.unsealed.is_empty(), "{:?}", report.unsealed);
    // a pair with no weld that joins it is in `unwelded`, never in `unsealed`
    let welds = [record(off_joint(&st))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    assert_eq!(report.unwelded.len(), 1, "{:?}", report.unwelded);
    assert!(report.unsealed.is_empty(), "{:?}", report.unsealed);
}

/// A base plate, a wall standing on it and a gusset standing on the run of the wall's left
/// corner: the run is cut in two, each piece a joint of its own with the same two faces.
fn gusseted_tee() -> Model {
    evaluated(vec![
        boxed(1, [-40.0, -20.0, 0.0], [80.0, 40.0, 8.0]),
        boxed(2, [-8.0, -20.0, 8.0], [16.0, 40.0, 24.0]),
        boxed(3, [-12.0, 8.0, 8.0], [4.0, 6.0, 16.0]),
    ])
}

#[test]
fn a_weld_on_part_of_a_joint_does_not_seal_the_rest_of_it() {
    let model = gusseted_tee();
    let st = model.state();
    // the two pieces of the wall's left corner run, as the finder cuts them
    let bodies: Vec<&solidcraft_kernel::Body> = parts(&st).iter().map(|p| &p.body).collect();
    let found = solidcraft_feature_weld::weld_joints::find_joints_among(&bodies, DEFAULT_REACH_MM).unwrap();
    let mut left: Vec<&solidcraft_feature_weld::weld_joints::PickedJoint> =
        found.iter().filter(|p| p.stretch.is_some() && p.joint.path.iter().all(|q| (q[0] + 8.0).abs() < 1e-9 && (q[2] - 8.0).abs() < 1e-9)).collect();
    assert_eq!(left.len(), 2, "{:?}", found);
    let index_of_low = left.iter().position(|p| p.joint.path.iter().any(|q| (q[1] + 20.0).abs() < 1e-9)).unwrap();
    let low = left.remove(index_of_low);
    // a fillet on the front piece of the run, and on it only
    let mut settings = on_joint(&st, "fillet", &[("z", 5.0)], None);
    settings.stretch = low.stretch;
    let welds = [record(settings)];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    // the piece the fillet runs along is sealed; the piece past the gusset and the wall's far
    // corner, which the fillet does not run the whole length of, are not
    assert!(report.unsealed.iter().filter(|s| along_x(s, -8.0)).all(|s| !s.ends.iter().any(|p| (p[1] + 20.0).abs() < 1e-9)), "{:?}", report.unsealed);
    let on_left = report.unsealed.iter().filter(|s| along_x(s, -8.0)).count();
    assert_eq!(on_left, 1, "{:?}", report.unsealed);
    assert!((report.unsealed.iter().find(|s| along_x(s, -8.0)).unwrap().length_mm - 6.0).abs() < 1e-6, "{:?}", report.unsealed);
    assert!(report.unsealed.iter().any(|s| along_x(s, 8.0) && (s.length_mm - 40.0).abs() < 1e-6), "{:?}", report.unsealed);
}

/// Whether an unsealed stretch runs exactly from `a` to `b`, in either order.
fn has_line(report: &super::WeldUnwelded, a: [f64; 3], b: [f64; 3]) -> bool {
    let same = |p: &[f64; 3], q: &[f64; 3]| p.iter().zip(q.iter()).all(|(x, y)| (x - y).abs() < 1e-6);
    report.unsealed.iter().any(|s| {
        let [s0, s1] = &s.ends;
        (same(s0, &a) && same(s1, &b)) || (same(s0, &b) && same(s1, &a))
    })
}

#[test]
fn a_tube_with_one_side_welded_leaves_its_other_sides_unsealed() {
    // a square tube 60 x 60 x 5 standing on a plate, its front side welded to the plate: the
    // weld runs the front line's whole length, but the tube is hollow across, so the other
    // three sides have nothing between them and the weld and stay open
    let bore = json!({"id": 3, "name": "Bore", "type": "box", "corner": [-25.0, -25.0, 10.0], "length": "50", "width": "50", "height": "50", "operation": "cut"});
    let model = evaluated(vec![
        boxed(1, [-100.0, -100.0, 0.0], [200.0, 200.0, 10.0]),
        json!({"id": 2, "name": "Tube1", "type": "box", "corner": [-30.0, -30.0, 10.0], "length": "60", "width": "60", "height": "50", "operation": "new_body", "body_names": ["Tube1"]}),
        bore,
    ]);
    let st = model.state();
    let (plate, tube) = (part(&st, 1), part(&st, 2));
    let settings = WeldSettings {
        weld_type: "fillet".into(),
        size: [("z".to_owned(), 5.0)].into_iter().collect(),
        picks: [(
            "line".to_owned(),
            vec![
                face(tube, face_at(&tube.body, [0.0, -1.0, 0.0], [0.0, -30.0, 30.0]), [0.0, -30.0, 30.0]),
                face(plate, face_at(&plate.body, UP, [0.0, -25.0, 10.0]), [0.0, -25.0, 10.0]),
            ],
        )]
        .into_iter()
        .collect(),
        ..WeldSettings::default()
    };
    let welds = [record(settings)];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    // the front line the weld runs along is closed, the other three sides of the tube are not
    assert!(!has_line(&report, [-30.0, -30.0, 10.0], [30.0, -30.0, 10.0]), "{:?}", report.unsealed);
    assert!(has_line(&report, [-30.0, 30.0, 10.0], [30.0, 30.0, 10.0]), "{:?}", report.unsealed);
    assert!(has_line(&report, [-30.0, -30.0, 10.0], [-30.0, 30.0, 10.0]), "{:?}", report.unsealed);
    assert!(has_line(&report, [30.0, -30.0, 10.0], [30.0, 30.0, 10.0]), "{:?}", report.unsealed);
}

#[test]
fn a_bracket_with_one_foot_welded_leaves_the_other_foot_unsealed() {
    // a bracket of one body, two feet 8 wide standing 80 apart on a plate under a web over them:
    // the one foot welded along its outer side closes that foot whole, the other foot has no
    // part between it and the weld and stays open
    let notch = json!({"id": 3, "name": "Notch", "type": "box", "corner": [-36.0, -20.0, 10.0], "length": "72", "width": "40", "height": "10", "operation": "cut"});
    let model = evaluated(vec![boxed(1, [-100.0, -100.0, 0.0], [200.0, 200.0, 10.0]), boxed(2, [-44.0, -20.0, 10.0], [88.0, 40.0, 20.0]), notch]);
    let st = model.state();
    let (plate, foot) = (part(&st, 1), part(&st, 2));
    let settings = WeldSettings {
        weld_type: "fillet".into(),
        size: [("z".to_owned(), 5.0)].into_iter().collect(),
        picks: [(
            "line".to_owned(),
            vec![
                face(foot, face_at(&foot.body, [-1.0, 0.0, 0.0], [-44.0, 0.0, 15.0]), [-44.0, 0.0, 15.0]),
                face(plate, face_at(&plate.body, UP, [-40.0, 0.0, 10.0]), [-40.0, 0.0, 10.0]),
            ],
        )]
        .into_iter()
        .collect(),
        ..WeldSettings::default()
    };
    let welds = [record(settings)];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    // the welded foot's two side lines are closed; the other foot's are not
    assert!(!has_line(&report, [-44.0, -20.0, 10.0], [-44.0, 20.0, 10.0]), "{:?}", report.unsealed);
    assert!(!has_line(&report, [-36.0, -20.0, 10.0], [-36.0, 20.0, 10.0]), "{:?}", report.unsealed);
    assert!(has_line(&report, [44.0, -20.0, 10.0], [44.0, 20.0, 10.0]), "{:?}", report.unsealed);
    assert!(has_line(&report, [36.0, -20.0, 10.0], [36.0, 20.0, 10.0]), "{:?}", report.unsealed);
}

#[test]
fn a_weld_seals_its_line_when_another_part_comes_first() {
    // a loose box made before the plate and the wall: the welded pair is the second and third
    // parts, and the wall's face in the joint names the pair's second part, not the first
    let model = evaluated(vec![
        boxed(4, [60.0, -20.0, 0.0], [40.0, 40.0, 10.0]),
        boxed(1, [-40.0, -20.0, 0.0], [80.0, 40.0, 8.0]),
        boxed(2, [-8.0, -20.0, 8.0], [16.0, 40.0, 32.0]),
    ]);
    let st = model.state();
    let welds = [record(on_joint(&st, "fillet", &[("z", 5.0)], None))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    // the line the fillet runs along, the far corner and the wall's front and back are closed;
    // the loose box touches nothing, so no joint of its own is read to list
    assert!(report.unsealed.is_empty(), "{:?}", report.unsealed);
}

#[test]
fn a_butt_weld_picked_by_its_end_faces_seals_the_flush_lines() {
    // two 60 x 60 x 8 plates side by side, a square-groove butt over the whole length picked by
    // its two end faces: the four flush lines of the joint are edges of the end faces and seal
    let model = evaluated(vec![boxed(1, [-60.0, -30.0, 0.0], [60.0, 60.0, 8.0]), boxed(2, [0.0, -30.0, 0.0], [60.0, 60.0, 8.0])]);
    let st = model.state();
    let (left, right) = (part(&st, 1), part(&st, 2));
    let settings = WeldSettings {
        weld_type: "butt".into(),
        groove: "square".into(),
        face: "flat".into(),
        root_gap: Some(3.0),
        size: [("h".to_owned(), 1.0)].into_iter().collect(),
        picks: [(
            "groove".to_owned(),
            vec![
                face(left, face_at(&left.body, [1.0, 0.0, 0.0], [0.0, 0.0, 4.0]), [0.0, 0.0, 4.0]),
                face(right, face_at(&right.body, [-1.0, 0.0, 0.0], [0.0, 0.0, 4.0]), [0.0, 0.0, 4.0]),
            ],
        )]
        .into_iter()
        .collect(),
        ..WeldSettings::default()
    };
    let welds = [record(settings)];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    // the weld builds and joins the pair, and every line of the joint seals with it
    assert!(report.unwelded.is_empty(), "{:?}", report.unwelded);
    assert!(report.unsealed.is_empty(), "{:?}", report.unsealed);
}

#[test]
fn a_part_the_finder_reads_no_joints_on_is_unchecked() {
    // a tube standing on a plate: its faces are curved, the finder reads no joint between them
    let tube =
        json!({"id": 3, "name": "Tube1", "type": "cylinder", "base": [0.0, 0.0, 8.0], "axis": [0.0, 0.0, 1.0], "radius": "10", "height": "20"});
    let model = evaluated(vec![boxed(1, [-40.0, -20.0, 0.0], [80.0, 40.0, 8.0]), tube]);
    let st = model.state();
    let report = unwelded(&parts(&st), &[], DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    assert!(report.unchecked.iter().any(|u| u.name == part(&st, 3).name && u.reason.contains("curved faces")), "{:?}", report.unchecked);
}

#[test]
fn a_suppressed_weld_does_not_join_its_pair() {
    let model = tee();
    let st = model.state();
    let mut weld = record(on_joint(&st, "fillet", &[("z", 5.0)], None));
    weld.suppressed = true;
    let report = unwelded(&parts(&st), &[weld], DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    assert_eq!(report.unwelded.len(), 1, "{:?}", report.unwelded);
    assert_eq!(report.unwelded[0].welds[0].status, "suppressed", "{:?}", report.unwelded);
    assert_eq!(groups_sorted(&report), vec![vec![part(&st, 1).name.clone()], vec![part(&st, 2).name.clone()]]);
}

#[test]
fn a_weld_the_document_suppresses_does_not_join_its_pair() {
    let model = tee();
    let st = model.state();
    let welds = [record(on_joint(&st, "fillet", &[("z", 5.0)], None))];
    let suppressed = [crate::weld_follow::DocumentWeld {
        id: 1,
        status: crate::weld_follow::WeldStatus::Suppressed("its sketch is left out".into()),
        built: None,
        saved: false,
    }];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &suppressed, false).unwrap();
    assert_eq!(report.unwelded.len(), 1, "{:?}", report.unwelded);
    assert_eq!(report.unwelded[0].welds[0].status, "suppressed", "{:?}", report.unwelded);
}

/// A resistance spot of d = 5 picked at `at` on the top face of feature `feature`, naming no
/// sheet below.
fn spot_on_top(st: &ModelState, feature: u64, at: [f64; 3]) -> WeldSettings {
    let top = part(st, feature);
    WeldSettings {
        weld_type: "spot".into(),
        size: [("d".to_string(), 5.0)].into_iter().collect(),
        picks: [("point".to_owned(), vec![face(top, face_at(&top.body, UP, at), at)])].into_iter().collect(),
        ..WeldSettings::default()
    }
}

#[test]
fn a_spot_ties_only_the_sheets_its_beads_touch() {
    // sheet B on the table of the design and sheet A on it, with a separate sheet C a few mm
    // further down: the builder takes the stack's first two, so C is joined by nothing
    let model = evaluated(vec![
        boxed(1, [-20.0, -20.0, 0.0], [40.0, 40.0, 1.5]),
        boxed(2, [-20.0, -20.0, 1.5], [40.0, 40.0, 1.0]),
        boxed(3, [-20.0, -20.0, -4.0], [40.0, 40.0, 1.0]),
    ]);
    let st = model.state();
    let welds = [record(spot_on_top(&st, 2, [0.0, 0.0, 2.5]))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    let [b, a, c] = names3(&st);
    assert_eq!(groups_sorted(&report), vec![vec![b.clone(), a.clone()], vec![c.clone()]], "{:?}", report.groups);
    assert!(report.unwelded.iter().all(|p| p.parts != [a.clone(), b.clone()]), "{:?}", report.unwelded);
}

#[test]
fn a_spot_on_a_stack_that_builds_ties_every_sheet() {
    let model = evaluated(vec![
        boxed(1, [-20.0, -20.0, 0.0], [40.0, 40.0, 1.0]),
        boxed(2, [-20.0, -20.0, 1.0], [40.0, 40.0, 1.0]),
        boxed(3, [-20.0, -20.0, 2.0], [40.0, 40.0, 1.0]),
    ]);
    let st = model.state();
    let welds = [record(spot_on_top(&st, 3, [0.0, 0.0, 3.0]))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    let mut all: Vec<String> = parts(&st).iter().map(|p| p.name.clone()).collect();
    all.sort();
    assert_eq!(groups_sorted(&report), vec![all], "{:?}", report.groups);
}

#[test]
fn a_spot_with_no_sheet_under_it_joins_nothing() {
    // sheet 2 lies on sheet 1 up to x = 20 and hangs over from there to x = 40; the spot is on the
    // overhang, where it is drawn as its mark alone
    let model = evaluated(vec![boxed(1, [-20.0, -20.0, 0.0], [40.0, 40.0, 1.5]), boxed(2, [0.0, -20.0, 1.5], [40.0, 40.0, 1.0])]);
    let st = model.state();
    let settings = spot_on_top(&st, 2, [30.0, 0.0, 2.5]);
    let built = crate::weld_follow::follow_weld(&settings, &parts(&st)).built.unwrap();
    assert!(built.notices.contains(&crate::weld_build::WeldNotice::SpotJoinsNothing { count: 1 }), "{:?}", built.notices);
    assert_eq!(built.joins, []);
    let report = unwelded(&parts(&st), &[record(settings)], DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    assert_eq!(listed(&st, &report), [[1, 2]], "{:?}", report.unwelded);
}

/// The three parts' names, features 1, 2 and 3.
fn names3(st: &ModelState) -> [String; 3] {
    [part(st, 1).name.clone(), part(st, 2).name.clone(), part(st, 3).name.clone()]
}

/// An edge pick: the edge of `part` through `p`, not named.
fn edge(part: &ModelBody, p: [f64; 3]) -> solidcraft_feature_weld::weld::WeldPick {
    let index = part.body.nearest_edge(p.into(), 1e-6).unwrap().unwrap_or_else(|| panic!("no edge through {p:?}")).0;
    solidcraft_feature_weld::weld::WeldPick { edge: Some(p), face: None, ..face(part, index, p) }
}

/// A z5 fillet along the edges picked.
fn fillet_on(line: Vec<solidcraft_feature_weld::weld::WeldPick>) -> WeldSettings {
    WeldSettings {
        weld_type: "fillet".into(),
        size: [("z".to_owned(), 5.0)].into_iter().collect(),
        picks: [("line".to_owned(), line)].into_iter().collect(),
        ..WeldSettings::default()
    }
}

/// The pairs listed as unwelded, by the features that made them, each pair in order.
fn listed(st: &ModelState, report: &WeldUnwelded) -> Vec<[u64; 2]> {
    let feature = |name: &String| st.body(name).unwrap().feature;
    let mut pairs: Vec<[u64; 2]> = report
        .unwelded
        .iter()
        .map(|p| {
            let mut pair = [feature(&p.parts[0]), feature(&p.parts[1])];
            pair.sort_unstable();
            pair
        })
        .collect();
    pairs.sort_unstable();
    pairs
}

#[test]
fn a_fillet_picked_by_one_edge_joins_and_seals_its_joint() {
    // the wall's foot edge names the wall alone; the plate under it is the builder's to find
    let model = tee();
    let st = model.state();
    let welds = [record(fillet_on(vec![edge(part(&st, 2), [-8.0, 0.0, 8.0])]))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    assert_eq!(report.unwelded, Vec::new());
    assert_eq!(report.groups.len(), 1, "{:?}", report.groups);
    assert!(report.unsealed.is_empty(), "{:?}", report.unsealed);
}

/// A box cut away, feature `id`.
fn cut_box(id: u64, corner: [f64; 3], size: [f64; 3]) -> Value {
    let mut made = boxed(id, corner, size);
    made["operation"] = json!("cut");
    made
}

#[test]
fn a_fillet_picked_on_one_foot_of_a_notched_wall_seals_both() {
    // a wall 120 long with a notch 40 long in the middle of its foot: the fillet picked by the edge
    // of the first foot runs on past the notch, so a bead lies along each foot (80 mm in all)
    let model = evaluated(vec![
        boxed(1, [-40.0, -80.0, 0.0], [80.0, 160.0, 8.0]),
        boxed(2, [-8.0, -60.0, 8.0], [16.0, 120.0, 32.0]),
        cut_box(3, [-8.0, -20.0, 8.0], [16.0, 40.0, 10.0]),
    ]);
    let st = model.state();
    let settings = fillet_on(vec![edge(part(&st, 2), [-8.0, -40.0, 8.0])]);
    let built = crate::weld_follow::follow_weld(&settings, &parts(&st)).built.unwrap();
    let both = |n: &crate::weld_build::WeldNotice| {
        use solidcraft_feature_weld::weld_fillet::FilletNotice::StopsAtGap;
        matches!(n, crate::weld_build::WeldNotice::Fillet(StopsAtGap { stretches: 2, length, .. }) if (length - 80.0).abs() < 1e-9)
    };
    assert!(built.notices.iter().any(both), "{:?}", built.notices);
    let sealed = |settings: WeldSettings| unwelded(&parts(&st), &[record(settings)], DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    assert_eq!(sealed(settings.clone()).unsealed, Vec::new());
    // welded From/To on the first foot alone, the other foot stays open on both sides
    let first = sealed(WeldSettings { extent: Some([0.0, 40.0]), ..settings });
    for x in [-8.0, 8.0] {
        let open = |a: f64, b: f64| has_line(&first, [x, a, 8.0], [x, b, 8.0]);
        assert!(open(-60.0, -20.0) != open(20.0, 60.0), "{x}: {:?}", first.unsealed);
    }
}

#[test]
fn a_weld_from_to_seals_its_line_only_with_the_rest_of_it() {
    // the first 10 mm of the 40 mm joint: both sides of the wall stay open; a second weld on the
    // other 30 mm closes them
    let model = tee();
    let st = model.state();
    let mut first = on_joint(&st, "fillet", &[("z", 5.0)], None);
    first.extent = Some([0.0, 10.0]);
    let mut rest = first.clone();
    rest.extent = Some([10.0, 30.0]);
    let first = record(first);
    let rest = WeldRecord { id: 2, number: 2, ..record(rest) };
    let sealed = |welds: &[WeldRecord]| unwelded(&parts(&st), welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    for weld in [&first, &rest] {
        let report = sealed(std::slice::from_ref(weld));
        assert_eq!(report.unwelded, Vec::new());
        for x in [-8.0, 8.0] {
            assert!(has_line(&report, [x, -20.0, 8.0], [x, 20.0, 8.0]), "{x}: {:?}", report.unsealed);
        }
    }
    let report = sealed(&[first, rest]);
    assert_eq!(report.unsealed, Vec::new());
}

/// A tee 3 m long: the wall 16 thick on the middle of the base.
fn long_tee() -> Model {
    evaluated(vec![boxed(1, [-40.0, -1600.0, 0.0], [80.0, 3200.0, 8.0]), boxed(2, [-8.0, -1500.0, 8.0], [16.0, 3000.0, 32.0])])
}

#[test]
fn a_short_gap_between_two_welds_on_a_long_line_leaves_it_unsealed() {
    // 10 mm between the welds, on a line looked at every 30 mm: 1500 and 1530 are both welded
    let model = long_tee();
    let st = model.state();
    let weld = |id: u64, extent: [f64; 2]| {
        let settings = WeldSettings { extent: Some(extent), ..on_joint(&st, "fillet", &[("z", 5.0)], None) };
        WeldRecord { id, number: id as u32, ..record(settings) }
    };
    let sealed = |second: [f64; 2]| {
        let welds = [weld(1, [0.0, 1500.0]), weld(2, second)];
        unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap()
    };
    let apart = sealed([1510.0, 1490.0]);
    for x in [-8.0, 8.0] {
        assert!(has_line(&apart, [x, -1500.0, 8.0], [x, 1500.0, 8.0]), "{x}: {:?}", apart.unsealed);
    }
    assert_eq!(sealed([1500.0, 1500.0]).unsealed, Vec::new());
}

/// A built weld whose beads are `beads`.
fn laid(beads: Vec<solidcraft_kernel::Body>) -> Followed {
    Followed {
        number: 1,
        status: "built",
        why: None,
        joins: Vec::new(),
        beads,
        named: BTreeSet::new(),
        tack: false,
        settings: WeldSettings::default(),
    }
}

#[test]
fn a_bead_round_a_closed_foot_that_stops_short_of_its_start_leaves_that_line_open() {
    // round the wall's foot, 2 (3000 + 16) = 6032 long, from y = 15 on one long side: 6022 of it is
    // one bead that ends 10 mm short, at y = 25, between two of the places looked at 30 mm apart.
    // The other long side is welded whole, and so closes this one across the wall: its own line is
    // asked here
    let model = long_tee();
    let st = model.state();
    let wall = part(&st, 2);
    let foot = [[-8.0, 0.0, 8.0], [0.0, 1500.0, 8.0], [8.0, 0.0, 8.0], [0.0, -1500.0, 8.0]];
    let whole = fillet_on(foot.map(|p| edge(wall, p)).to_vec());
    let mut short = WeldSettings { extent: Some([0.0, 6022.0]), ..whole.clone() };
    let at = [-8.0, 15.0, 8.0];
    short.picks.insert("start".into(), vec![face(wall, face_at(&wall.body, [-1.0, 0.0, 0.0], at), at)]);
    let bead = |settings: &WeldSettings| {
        let bodies = crate::weld_follow::follow_weld(settings, &parts(&st)).built.unwrap().bodies;
        assert_eq!(bodies.len(), 1);
        laid(bodies)
    };
    let (whole, short) = (bead(&whole), bead(&short));
    let inside = |y: f64| short.beads[0].contains([-8.0, y, 8.0].into());
    assert!(inside(14.9) && !inside(15.1) && !inside(24.9) && inside(25.1));
    let line = |x: f64| FoundJoint {
        kind: JointKind::InsideCorner,
        faces: [PartFace { part: 0, face: 0 }, PartFace { part: 1, face: 0 }],
        edge: (1, 0),
        path: [[x, -1500.0, 8.0], [x, 1500.0, 8.0]],
        arc: None,
        gap: [0.0; 2],
        air: [x.signum() * std::f64::consts::FRAC_1_SQRT_2, 0.0, std::f64::consts::FRAC_1_SQRT_2],
    };
    assert!(beads_cover(&[&whole], &line(-8.0)) && beads_cover(&[&whole], &line(8.0)));
    assert!(!beads_cover(&[&short], &line(-8.0)));
    assert!(beads_cover(&[&short], &line(8.0)));
}

#[test]
fn a_short_gap_between_two_beads_round_a_bend_leaves_it_open() {
    // a quarter turn of radius 3000 (4712 long, looked at every 47) and two beads along it, the
    // first up to 0.7 rad (2100 along), the second from there or 10 mm further on
    use solidcraft_geom::PlaneGeom as _;
    use std::f64::consts::FRAC_PI_2;
    let axis = [0.0, 0.0, 1.0];
    let joint = FoundJoint {
        kind: JointKind::Flush,
        faces: [PartFace { part: 0, face: 0 }, PartFace { part: 1, face: 0 }],
        edge: (0, 0),
        path: [[3000.0, 0.0, 0.0], [0.0, 3000.0, 0.0]],
        arc: Some(RunArc { centre: [0.0; 3], axis, radius: 3000.0, sweep: FRAC_PI_2 }),
        gap: [0.0; 2],
        air: axis,
    };
    let disc = |r: f64| solidcraft_kernel::cylinder([0.0, 0.0, -5.0].into(), axis.into(), r, 10.0).unwrap();
    let ring = solidcraft_kernel::boolean(&disc(3005.0), &disc(2995.0), solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
    // the ring's part past the angle `t`, or before it, within half a turn
    let cut = |body: &solidcraft_kernel::Body, t: f64, past: bool| {
        let plane = cad_values::Plane::from_normal([0.0; 3].into(), [-cad_geom::det::sin(t), cad_geom::det::cos(t), 0.0]).unwrap();
        solidcraft_kernel::half_space(body, &plane, past).unwrap().0.unwrap()
    };
    let quarter = cut(&cut(&ring, 0.0, true), FRAC_PI_2, false);
    let covered = |from: f64| {
        let weld = laid(vec![cut(&quarter, 0.7, false), cut(&quarter, from, true)]);
        beads_cover(&[&weld], &joint)
    };
    assert!(covered(0.7));
    assert!(!covered(0.7 + 10.0 / 3000.0));
}

#[test]
fn a_pick_left_out_leaves_its_line_unsealed() {
    // a bracket on two feet at the plate's front: a fillet along the outside of the first foot,
    // and a pick on the second foot's front edge, flush with the plate, where no fillet lies
    let model = evaluated(vec![
        boxed(1, [-100.0, -20.0, 0.0], [200.0, 120.0, 10.0]),
        boxed(2, [-44.0, -20.0, 10.0], [88.0, 40.0, 20.0]),
        cut_box(3, [-36.0, -20.0, 10.0], [72.0, 40.0, 10.0]),
    ]);
    let st = model.state();
    let bracket = part(&st, 2);
    let settings = fillet_on(vec![edge(bracket, [-44.0, 0.0, 10.0]), edge(bracket, [40.0, -20.0, 10.0])]);
    let built = crate::weld_follow::follow_weld(&settings, &parts(&st)).built.unwrap();
    assert!(built.notices.contains(&crate::weld_build::WeldNotice::PicksSkipped { count: 1 }), "{:?}", built.notices);
    let report = unwelded(&parts(&st), &[record(settings)], DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
    assert!(!has_line(&report, [-44.0, -20.0, 10.0], [-44.0, 20.0, 10.0]), "{:?}", report.unsealed);
    assert!(has_line(&report, [36.0, -20.0, 10.0], [44.0, -20.0, 10.0]), "{:?}", report.unsealed);
}

#[test]
fn a_fillet_with_tapered_ends_seals_its_line() {
    let model = tee();
    let st = model.state();
    for ends in ["tapered", "rounded"] {
        let settings = WeldSettings { ends: ends.into(), ..on_joint(&st, "fillet", &[("z", 5.0)], None) };
        let report = unwelded(&parts(&st), &[record(settings)], DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], true).unwrap();
        assert_eq!(report.unsealed, Vec::new(), "{ends}");
    }
}

#[test]
fn two_walls_welded_to_a_plate_by_one_weld_are_not_welded_to_each_other() {
    // walls 2 and 3 stand on plate 1 and meet in a corner; one fillet runs along both their feet
    // on the outside, and the upright seam between them is forgotten
    let model = evaluated(vec![
        boxed(1, [-60.0, -60.0, 0.0], [120.0, 120.0, 8.0]),
        boxed(2, [-30.0, -30.0, 8.0], [60.0, 6.0, 40.0]),
        boxed(3, [-30.0, -24.0, 8.0], [6.0, 54.0, 40.0]),
    ]);
    let st = model.state();
    let line = vec![edge(part(&st, 2), [0.0, -30.0, 8.0]), edge(part(&st, 3), [-24.0, 10.0, 8.0])];
    let welds = [record(fillet_on(line))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    assert_eq!(listed(&st, &report), [[2, 3]], "{:?}", report.unwelded);
    assert_eq!(report.groups.len(), 1, "{:?}", report.groups);
}

#[test]
fn a_part_the_bead_only_runs_up_to_is_not_joined() {
    // a gusset (3) across the left corner of the tee: the fillet along the wall's foot stops at it
    // on both sides and joins it to nothing
    let model = gusseted_tee();
    let st = model.state();
    let welds = [record(fillet_on(vec![edge(part(&st, 2), [-8.0, -10.0, 8.0])]))];
    let report = unwelded(&parts(&st), &welds, DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    assert_eq!(listed(&st, &report), [[1, 3], [2, 3]], "{:?}", report.unwelded);
}

#[test]
fn a_pick_that_makes_no_bead_joins_nothing() {
    // the wall's foot, and the top edge of a loose block (3) that stands on the plate: the fillet
    // builds along the foot and leaves the other pick out
    let model = evaluated(vec![
        boxed(1, [-40.0, -20.0, 0.0], [120.0, 40.0, 8.0]),
        boxed(2, [-8.0, -20.0, 8.0], [16.0, 40.0, 32.0]),
        boxed(3, [50.0, -10.0, 8.0], [20.0, 20.0, 20.0]),
    ]);
    let st = model.state();
    let line = vec![edge(part(&st, 2), [-8.0, 0.0, 8.0]), edge(part(&st, 3), [50.0, 0.0, 28.0])];
    let settings = fillet_on(line);
    let now = crate::weld_follow::follow_weld(&settings, &parts(&st));
    assert_eq!(now.status, crate::weld_follow::WeldStatus::Built);
    let report = unwelded(&parts(&st), &[record(settings)], DEFAULT_REACH_MM, &BTreeSet::new(), None, &[], false).unwrap();
    assert_eq!(listed(&st, &report), [[1, 3]], "{:?}", report.unwelded);
}
