//! Welds following their parts by the names of their picks (T80): separate parts made by features,
//! changed, and evaluated again; the weld saved and read back between.

use serde_json::{Value, json};
use solidcraft_geom::Vec3Geom;

use super::{WeldStatus, follow_document, follow_picks, follow_weld, size_that_fits};
use crate::weld::{WeldPick, WeldRecord, WeldSettings};
use crate::weld_build::WeldBuildRefusal;
use crate::weld_fusion::FusionRefusal;
use crate::weld_seam::SeamRefusal;
use crate::weld_spot::SpotRefusal;
use crate::weld_stake::StakeRefusal;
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

/// A plate (feature 1, from x = -30, `plate` long) and a web standing on it (feature 2, its left
/// face at x = `web`): two parts.
fn tee(web: f64, plate: f64) -> Vec<Value> {
    vec![boxed(1, [-30.0, -20.0, 0.0], [plate, 40.0, 8.0]), boxed(2, [web, -20.0, 8.0], [8.0, 40.0, 32.0])]
}

/// A face pick: face `index` of `part`, picked at `p`, not named.
fn face(part: &ModelBody, index: usize, p: [f64; 3]) -> WeldPick {
    WeldPick { point: None, edge: None, face: Some(p), body: Some(part.name.clone()), index: Some(index), name: None, from_edges: None, source: None }
}

/// `s` saved as a weld and read back.
fn saved(s: WeldSettings) -> WeldSettings {
    let record =
        WeldRecord { id: 1, number: 1, label: None, settings: s, symbol: None, symbol_place: None, suppressed: false, symbol_deleted: false };
    serde_json::from_value::<WeldRecord>(serde_json::to_value(&record).unwrap()).unwrap().settings
}

/// A 5 mm fillet left of the web of `st`'s tee, its web pick at height 20 on the web's left face
/// at x = `web`, its plate pick at x = -15.
fn fillet(st: &ModelState, web: f64) -> WeldSettings {
    let (plate, upright) = (part(st, 1), part(st, 2));
    let (w, b) = ([web, 0.0, 20.0], [-15.0, 0.0, 8.0]);
    let line = vec![face(upright, face_at(&upright.body, [1.0, 0.0, 0.0], w), w), face(plate, face_at(&plate.body, UP, b), b)];
    saved(WeldSettings {
        weld_type: "fillet".into(),
        size: [("z".to_owned(), 5.0)].into_iter().collect(),
        picks: [("line".to_owned(), line)].into_iter().collect(),
        face: "flat".into(),
        ..WeldSettings::default()
    })
}

/// The weld followed onto `st`, built: its settings and bodies.
fn built(s: &WeldSettings, st: &ModelState) -> (WeldSettings, Vec<solidcraft_kernel::Body>) {
    let f = follow_weld(s, &parts(st));
    assert_eq!(f.status, WeldStatus::Built);
    (f.settings, f.built.map(|b| b.bodies).unwrap_or_default())
}

#[test]
fn a_fillet_follows_its_named_faces_when_its_parts_change() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let (named, _) = built(&fillet(&before, -4.0), &before);
    // the picks are named after the features that made their faces, and the names are saved
    let names: Vec<String> = named.picks["line"].iter().map(|p| p.name.clone().unwrap()).collect();
    assert!(names[0].starts_with("F2:") && names[1].starts_with("F1:"), "{names:?}");
    let named = saved(named);
    assert_eq!(named.picks["line"].iter().map(|p| p.name.clone().unwrap()).collect::<Vec<_>>(), names);

    // the web moves 10 mm along the plate, which grows 20 mm: the weld follows its web
    let after = evaluated(tee(6.0, 80.0)).state();
    let (moved, followed) = built(&named, &after);
    let (_, fresh) = built(&fillet(&after, 6.0), &after);
    assert_eq!(followed.len(), fresh.len());
    for (f, n) in followed.iter().zip(&fresh) {
        let (vf, vn) = (f.volume_at(1e-9).unwrap(), n.volume_at(1e-9).unwrap());
        assert!((vf - vn).abs() <= 1e-6 * vn, "volume {vf} followed, {vn} picked again");
        let (a, b) = (f.exact_bounds().unwrap(), n.exact_bounds().unwrap());
        for (p, q) in [(a.min, b.min), (a.max, b.max)] {
            assert!((p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6 && (p.z - q.z).abs() < 1e-6, "{a:?} followed, {b:?} picked again");
        }
    }
    // the web pick moved onto its face; the plate pick, still on its face, stayed
    let web = moved.picks["line"][0].face.unwrap();
    assert!((web[0] - 6.0).abs() < 1e-6, "{web:?}");
    assert_eq!(moved.picks["line"][1].face, Some([-15.0, 0.0, 8.0]));
}

/// T345: the start an intermittent fillet chooses on its first follow is saved named, like its
/// other picks: moved with the web straight after, it is found by its name and the weld builds,
/// not lost at the start's old place.
#[test]
fn an_intermittent_fillet_s_new_start_is_named_and_follows_the_parts() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let mut s = fillet(&before, -4.0);
    s.spans = Some(crate::weld::WeldSpans { count: 2, length_mm: 10.0, pitch_mm: 25.0 });
    let (named, _) = built(&saved(s), &before);
    let start = named.picks.get("start").unwrap_or_else(|| panic!("no start saved: {:?}", named.picks));
    assert!(!start.is_empty() && start.iter().all(|p| p.name.as_deref().is_some_and(|n| !n.is_empty())), "{start:?}");

    // the web moves 10 mm along the plate straight after: the start follows it by its name
    let after = evaluated(tee(6.0, 80.0)).state();
    let f = follow_weld(&saved(named), &parts(&after));
    assert_eq!(f.status, WeldStatus::Built);
}

#[test]
fn a_weld_whose_face_or_part_is_gone_is_lost() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let (named, _) = built(&fillet(&before, -4.0), &before);
    let named = saved(named);

    // the plate's top cut away 2 mm deep: the face the weld was picked on is gone
    let mut features = tee(-4.0, 60.0);
    let mut cut = boxed(3, [-31.0, -21.0, 6.0], [62.0, 42.0, 4.0]);
    cut["operation"] = json!("cut");
    cut["participants"] = json!([part(&before, 1).name]);
    features.push(cut);
    let cut = evaluated(features).state();
    let f = follow_weld(&named, &parts(&cut));
    assert!(matches!(&f.status, WeldStatus::Lost(why) if why.contains("is gone")), "{:?}", f.status);
    // nothing built; the weld keeps what it saved, to be picked again
    assert!(f.built.is_none());
    assert_eq!(f.settings, named);

    // the web taken out of the design: the part is gone
    let alone = evaluated(tee(-4.0, 60.0).into_iter().take(1).collect()).state();
    let f = follow_weld(&named, &parts(&alone));
    assert!(matches!(&f.status, WeldStatus::Lost(why) if why.contains(&part(&before, 2).name)), "{:?}", f.status);
}

/// `features` and a move feature 3 that moves the parts named `bodies` by `translate`, turned
/// `angle`° about `axis` through the origin when an angle is given.
fn with_move(mut features: Vec<Value>, bodies: &[&str], translate: [&str; 3], turn: Option<([f64; 3], &str)>) -> Vec<Value> {
    let mut m = json!({"id": 3, "name": "Move", "type": "move", "bodies": bodies, "translate": translate});
    if let Some((axis, angle)) = turn {
        m["rotate_axis"] = json!(axis);
        m["angle"] = json!(angle);
    }
    features.push(m);
    features
}

/// T216 by names (T80): the tee moved and turned by a move feature later in the timeline. The
/// weld picked before it is found again by its picks' names, not moved by hand: it builds where
/// the parts are now, as many bodies of the same volume, inside the moved tee and away from
/// where it was.
#[test]
fn a_fillet_follows_its_parts_moved_and_turned_by_a_feature() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let (named, here) = built(&fillet(&before, -4.0), &before);
    let named = saved(named);
    let names = [part(&before, 1).name.clone(), part(&before, 2).name.clone()];
    let bodies = [names[0].as_str(), names[1].as_str()];
    let moved = evaluated(with_move(tee(-4.0, 60.0), &bodies, ["10", "-20", "5"], Some(([0.0, 0.6, 0.8], "37")))).state();
    let f = follow_weld(&named, &parts(&moved));
    assert_eq!(f.status, WeldStatus::Built);
    let there = f.built.map(|b| b.bodies).unwrap_or_default();
    assert_eq!(there.len(), here.len());
    // the moved tee's box, which holds the bead (it lies in the tee's corner)
    let tee_box = parts(&moved).iter().map(|p| p.body.exact_bounds().unwrap()).reduce(|a, b| a.union(&b)).unwrap();
    for (t, h) in there.iter().zip(&here) {
        let (vt, vh) = (t.volume_at(1e-9).unwrap(), h.volume_at(1e-9).unwrap());
        assert!((vt - vh).abs() <= 1e-6 * vh, "volume {vt} followed, {vh} before the move");
        let (a, b) = (t.exact_bounds().unwrap(), h.exact_bounds().unwrap());
        let room = tee_box.inflated(1e-6);
        assert!(room.contains(a.min) && room.contains(a.max), "bead {a:?} outside the moved tee {tee_box:?}");
        assert!((a.center() - b.center()).len() > 1.0, "bead {a:?} left where it was {b:?}");
    }
}

/// T216: a move later in the timeline that lifts the web 10 mm off the plate drives the welded
/// parts apart: its picks are all found by their names, but the weld is not built (no bead left
/// in the old place, none across the gap) and says why.
#[test]
fn a_fillet_whose_web_is_moved_off_its_plate_is_not_built() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let (named, _) = built(&fillet(&before, -4.0), &before);
    let named = saved(named);
    let web = part(&before, 2).name.clone();
    let apart = evaluated(with_move(tee(-4.0, 60.0), &[web.as_str()], ["0", "0", "10"], None)).state();
    // the move keeps the web's face names: found, not lost
    assert!(follow_picks(&named, &parts(&apart)).is_ok());
    let f = follow_weld(&named, &parts(&apart));
    assert!(matches!(f.status, WeldStatus::Failed(_) | WeldStatus::NoLongerFits { .. }), "{:?}", f.status);
    assert!(f.built.is_none());
}

#[test]
fn a_weld_whose_face_is_split_offers_the_pieces() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let (named, _) = built(&fillet(&before, -4.0), &before);
    let named = saved(named);

    // a slot cut right across the plate's top, beside the web: the top is two pieces now
    let mut features = tee(-4.0, 60.0);
    let mut slot = boxed(3, [15.0, -21.0, 4.0], [4.0, 42.0, 6.0]);
    slot["operation"] = json!("cut");
    slot["participants"] = json!([part(&before, 1).name]);
    features.push(slot);
    let after = evaluated(features).state();
    let f = follow_weld(&named, &parts(&after));
    match &f.status {
        WeldStatus::Ambiguous { part: p, faces, .. } => {
            assert_eq!(p, &part(&before, 1).name);
            assert_eq!(faces.len(), 2, "{faces:?}");
        }
        other => panic!("{other:?}"),
    }
    // nothing built, nothing taken: the weld keeps what it saved
    assert!(f.built.is_none());
    assert_eq!(f.settings, named);
}

#[test]
fn a_spot_that_no_longer_fits_names_the_size_that_fits() {
    // two 40 mm sheets, the upper one `wide` wide from y = -20; a 5 mm spot 5 mm in from its right
    // edge and 19 mm in from its front edge, the two edges it is kept by
    let sheets = |wide: f64| evaluated(vec![boxed(1, [-20.0, -20.0, 0.0], [40.0, 40.0, 1.5]), boxed(2, [-20.0, -20.0, 1.5], [40.0, wide, 1.0])]);
    let spot = |st: &ModelState| {
        let (lower, top) = (part(st, 1), part(st, 2));
        let (p, under) = ([15.0, -1.0, 2.5], [0.0, 0.0, 0.0]);
        saved(WeldSettings {
            weld_type: "spot".into(),
            size: [("d".to_owned(), 5.0)].into_iter().collect(),
            picks: [
                ("point".to_owned(), vec![face(top, face_at(&top.body, UP, p), p)]),
                ("area".to_owned(), vec![face(lower, face_at(&lower.body, UP, under), under)]),
            ]
            .into_iter()
            .collect(),
            ..WeldSettings::default()
        })
    };
    let before = sheets(40.0).state();
    let (named, _) = built(&spot(&before), &before);

    // the upper sheet narrowed to end 1.5 mm past the spot at its back: its edges keep it where it
    // was, its names are found, a 3 mm spot fits
    let after = sheets(20.5).state();
    let f = follow_weld(&saved(named), &parts(&after));
    match f.status {
        WeldStatus::NoLongerFits { size, fits, .. } => assert!(size == "d" && (fits - 3.0).abs() < 1e-6, "{size} {fits}"),
        other => panic!("{other:?}"),
    }
    assert!(f.built.is_none());
}

#[test]
fn an_edge_pick_follows_its_named_edge() {
    // the plate's edge between its right face and its top
    let edge_at = |b: &ModelBody, x: f64| {
        b.body
            .edge_faces_and_points()
            .iter()
            .position(|(_, pts)| !pts.is_empty() && pts.iter().all(|p| (p.x - x).abs() < 1e-9 && (p.z - 8.0).abs() < 1e-9))
            .unwrap_or_else(|| panic!("no edge along x = {x}, z = 8"))
    };
    let before = evaluated(tee(-4.0, 60.0)).state();
    let plate = part(&before, 1);
    let pick = WeldPick {
        point: None,
        edge: Some([30.0, 5.0, 8.0]),
        face: None,
        body: Some(plate.name.clone()),
        index: Some(edge_at(plate, 30.0)),
        name: None,
        from_edges: None,
        source: None,
    };
    let s = WeldSettings { weld_type: "butt".into(), picks: [("groove".to_owned(), vec![pick])].into_iter().collect(), ..WeldSettings::default() };
    let named = follow_picks(&s, &parts(&before)).unwrap();
    assert!(named.picks["groove"][0].name.as_deref().is_some_and(|n| n.contains('|')), "{named:?}");

    // the plate grows 20 mm: its right edge, found by name, lies at x = 50
    let after = evaluated(tee(-4.0, 80.0)).state();
    let moved = follow_picks(&named, &parts(&after)).unwrap();
    let p = &moved.picks["groove"][0];
    let at = p.edge.unwrap();
    assert!((at[0] - 50.0).abs() < 1e-6 && (at[2] - 8.0).abs() < 1e-6, "{at:?}");
    assert_eq!(p.index, Some(edge_at(part(&after, 1), 50.0)));
}

/// Two `size` mm square sheets, the lower 1.5 thick from `z`, the upper `upper` thick on it.
fn stack(size: f64, z: f64, upper: f64) -> Vec<Value> {
    let h = size / 2.0;
    vec![boxed(1, [-h, -h, z], [size, size, 1.5]), boxed(2, [-h, -h, z + 1.5], [size, size, upper])]
}

/// A weld of `weld_type` and `sizes` picked at `points` on the upper sheet's top (`kind`), the
/// lower sheet named by a pick of its underside at its middle; not named, as before names.
fn on_top(st: &ModelState, weld_type: &str, sizes: &[(&str, f64)], kind: &str, points: &[[f64; 3]]) -> WeldSettings {
    let (lower, top) = (part(st, 1), part(st, 2));
    let z = lower.body.exact_bounds().unwrap().min.z;
    let under = face_at(&lower.body, UP, [0.0, 0.0, z]);
    let on = face_at(&top.body, UP, points[0]);
    let picks = points.iter().map(|&p| face(top, on, p)).collect();
    saved(WeldSettings {
        weld_type: weld_type.into(),
        size: sizes.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect(),
        picks: [(kind.to_owned(), picks), ("area".to_owned(), vec![face(lower, under, [0.0, 0.0, z])])].into_iter().collect(),
        ..WeldSettings::default()
    })
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

#[test]
fn a_pick_saved_without_a_name_whose_face_is_not_there_is_lost() {
    // a design from before names: its plate pick's face index is past the plate's faces
    let st = evaluated(tee(-4.0, 60.0)).state();
    let mut s = fillet(&st, -4.0);
    if let Some(p) = s.picks.get_mut("line").and_then(|l| l.get_mut(1)) {
        p.index = Some(999);
    }
    let f = follow_weld(&s, &parts(&st));
    assert!(matches!(&f.status, WeldStatus::Lost(why) if why.contains("999")), "{:?}", f.status);
    assert!(f.built.is_none());
}

#[test]
fn a_pick_saved_without_a_name_whose_index_names_another_edge_or_face_is_lost() {
    // a design from before names whose part was numbered again: the saved index is still on the
    // part but names another edge or face than the one under the saved point (cyppe, #27177)
    let st = evaluated(tee(-4.0, 60.0)).state();
    let plate = part(&st, 1);
    let right = plate
        .body
        .edge_faces_and_points()
        .iter()
        .position(|(_, pts)| !pts.is_empty() && pts.iter().all(|p| (p.x - 30.0).abs() < 1e-9 && (p.z - 8.0).abs() < 1e-9))
        .unwrap();
    // picked on the plate's left top edge, saved with the right top edge's index
    let edge = WeldPick {
        point: None,
        edge: Some([-30.0, 5.0, 8.0]),
        face: None,
        body: Some(plate.name.clone()),
        index: Some(right),
        name: None,
        from_edges: None,
        source: None,
    };
    let s = WeldSettings { weld_type: "butt".into(), picks: [("groove".to_owned(), vec![edge])].into_iter().collect(), ..WeldSettings::default() };
    let f = follow_weld(&s, &parts(&st));
    assert!(matches!(&f.status, WeldStatus::Lost(why) if why.contains("edge") && why.contains("not where it was picked")), "{:?}", f.status);
    assert!(f.built.is_none());
    assert_eq!(f.settings, s);

    // a fillet whose plate pick on the top is saved with the plate's underside's index
    let mut s = fillet(&st, -4.0);
    let under = face_at(&plate.body, [0.0, 0.0, -1.0], [-15.0, 0.0, 0.0]);
    if let Some(p) = s.picks.get_mut("line").and_then(|l| l.get_mut(1)) {
        p.index = Some(under);
    }
    let f = follow_weld(&s, &parts(&st));
    assert!(matches!(&f.status, WeldStatus::Lost(why) if why.contains("face") && why.contains("not where it was picked")), "{:?}", f.status);
    assert!(f.built.is_none());
    assert_eq!(f.settings, s);
}

#[test]
fn a_pick_saved_without_a_name_is_named_and_follows_its_face() {
    // a spot saved before names on a 1 mm top sheet, named where it is; the sheet is made 2 mm thick
    let before = evaluated(stack(40.0, 0.0, 1.0)).state();
    let s = follow_picks(&on_top(&before, "spot", &[("d", 5.0)], "point", &[[2.0, 3.0, 2.5]]), &parts(&before)).unwrap();
    let after = evaluated(stack(40.0, 0.0, 2.0)).state();
    let (moved, _) = built(&saved(s), &after);
    let spot = &moved.picks["point"][0];
    assert!(spot.name.is_some());
    // onto the top where it is now, not left 1 mm under it
    assert!(near(spot.face.unwrap(), [2.0, 3.0, 3.5]), "{spot:?}");
    // the lower sheet's underside did not move: its pick keeps its point
    assert_eq!(moved.picks["area"][0].face, Some([0.0, 0.0, 0.0]));
}

#[test]
fn a_point_off_its_face_by_more_than_the_builder_takes_is_moved_onto_it() {
    // metre sheets: finding a face by name allows over 1 mm there, the spot builder 0.05 mm
    let before = evaluated(stack(1000.0, 0.0, 1.0)).state();
    let (named, _) = built(&on_top(&before, "spot", &[("d", 5.0)], "point", &[[2.0, 3.0, 2.5]]), &before);
    // the top sheet 0.1 mm thicker: the spot's point lies 0.1 mm under its face
    let after = evaluated(stack(1000.0, 0.0, 1.1)).state();
    let (moved, bodies) = built(&saved(named), &after);
    assert!(!bodies.is_empty());
    assert!(near(moved.picks["point"][0].face.unwrap(), [2.0, 3.0, 2.6]), "{:?}", moved.picks["point"][0]);
}

#[test]
fn a_seam_path_keeps_its_corners_when_its_sheets_move() {
    // a seam's corners on the top sheet; both sheets lifted 10 mm
    let corners = [[-10.0, 0.0, 2.5], [0.0, 0.0, 2.5], [5.0, 5.0, 2.5]];
    let before = evaluated(stack(40.0, 0.0, 1.0)).state();
    let (named, _) = built(&on_top(&before, "seam", &[("w", 5.0)], "line", &corners), &before);
    let after = evaluated(stack(40.0, 10.0, 1.0)).state();
    let (moved, bodies) = built(&saved(named), &after);
    assert!(!bodies.is_empty());
    // each corner straight above where it was, not all on one point of the face
    for (p, c) in moved.picks["line"].iter().zip(corners) {
        assert!(near(p.face.unwrap(), [c[0], c[1], c[2] + 10.0]), "{p:?}");
    }
}

#[test]
fn a_seam_refused_at_a_joint_names_the_width_that_fits() {
    // a seam's joint is a spot as wide as the seam: its fitting diameter is the width that fits
    let at_joint = || SeamRefusal::AtJoint { joint: 1, why: SpotRefusal::PastFaceEdge { sheet: 0, face: 3, diameter: 5.0, fits: 2.0 } };
    for refusal in [
        WeldBuildRefusal::Seam(at_joint()),
        WeldBuildRefusal::Fusion(FusionRefusal::Path(at_joint())),
        WeldBuildRefusal::Stake(StakeRefusal::Path(at_joint())),
        WeldBuildRefusal::Stake(StakeRefusal::Fusion(FusionRefusal::Path(at_joint()))),
    ] {
        assert_eq!(size_that_fits(&refusal), Some(("w", 2.0)), "{refusal:?}");
    }
    // a joint's refusal that names no size
    let none = SeamRefusal::AtJoint { joint: 1, why: SpotRefusal::FaceNotSingleValued { sheet: 0, face: 3, diameter: 5.0, fits: None } };
    assert_eq!(size_that_fits(&WeldBuildRefusal::Seam(none)), None);
}

#[test]
fn a_face_or_layer_refused_names_the_height_or_thickness_that_fits() {
    use crate::weld_fillet_apart::FilletRefusal as ApartRefusal;
    use crate::weld_groove::GrooveRefusal;
    use crate::weld_groove_bent::BentRefusal;
    use crate::weld_groove_revolved::RevolvedRefusal;
    use crate::weld_surfacing::SurfacingRefusal;
    use solidcraft_kernel::{FillFailure, FillSide};

    // a groove's or a fillet's convex face too high to build: the height that builds is `h`'s
    let high = FillFailure::ConvexFaceTooHigh { side: FillSide::Face, height: 9.0 };
    let groove = |fit| GrooveRefusal::Fill { why: high, fit };
    for refusal in [
        WeldBuildRefusal::Groove(groove(Some(4.0))),
        WeldBuildRefusal::Bent(BentRefusal::Groove(groove(Some(4.0)))),
        WeldBuildRefusal::Revolved(RevolvedRefusal::Groove(groove(Some(4.0)))),
        WeldBuildRefusal::FilletApart(ApartRefusal::Fill { why: high, fit: Some(4.0) }),
    ] {
        assert_eq!(size_that_fits(&refusal), Some(("h", 4.0)), "{refusal:?}");
    }
    // a fill refused with no size that builds
    assert_eq!(size_that_fits(&WeldBuildRefusal::Groove(groove(None))), None);
    // surfacing laid as one layer: the thickness of all the layers is the weld's `t`
    assert_eq!(size_that_fits(&WeldBuildRefusal::Surfacing(SurfacingRefusal::TooThick { fits: 2.5 })), Some(("t", 2.5)));
    // a fillet's leg or throat running off its face (FG11): that size's own key
    assert_eq!(size_that_fits(&WeldBuildRefusal::TooLarge { key: "z", asked: 15.0, fits: 7.8 }), Some(("z", 7.8)));
}

/// A design of `features`, rolled back at `marker`, with a weld of each of `welds` (ids 1, 2, …),
/// read as saved, and its model at the end of its timeline.
fn design(features: Vec<Value>, marker: Option<usize>, welds: Vec<WeldSettings>) -> (crate::Document, std::sync::Arc<ModelState>) {
    let welds = welds
        .into_iter()
        .zip(1u32..)
        .map(|(settings, n)| WeldRecord {
            id: u64::from(n),
            number: n,
            label: None,
            settings,
            symbol: None,
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
        })
        .collect();
    let doc = crate::Document { features: serde_json::from_value(Value::Array(features)).unwrap(), marker, welds, ..crate::Document::default() };
    let doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let state = model.state();
    (doc, state)
}

#[test]
fn a_weld_on_a_suppressed_or_rolled_back_part_is_suppressed_and_comes_back_with_it() {
    let st = evaluated(tee(-4.0, 60.0)).state();
    let (named, _) = built(&fillet(&st, -4.0), &st);
    let named = saved(named);
    let web = |suppressed: bool| {
        let mut features = tee(-4.0, 60.0);
        features[1]["suppressed"] = json!(suppressed);
        features
    };
    // the web's feature suppressed, then rolled back: the weld is suppressed, not lost
    for (features, marker, why) in [(web(true), None, "suppressed"), (web(false), Some(1), "rolled back")] {
        let (mut doc, st) = design(features, marker, vec![named.clone()]);
        let followed = follow_document(&mut doc, &st);
        let status = &followed[0].status;
        assert!(matches!(status, WeldStatus::Suppressed(by) if by.contains("Box2") && by.contains(why)), "{status:?}");
        // nothing built, nothing saved: the weld keeps what it had
        assert!(followed[0].built.is_none() && !followed[0].saved);
        assert_eq!(doc.welds[0].settings, named);
    }
    // the web back: the weld builds again
    let (mut doc, st) = design(web(false), None, vec![named]);
    let followed = follow_document(&mut doc, &st);
    assert_eq!(followed[0].status, WeldStatus::Built);
    assert!(followed[0].built.is_some());
}

#[test]
fn a_weld_lost_on_a_gone_part_before_its_suppressed_one_is_lost() {
    let st = evaluated(tee(-4.0, 60.0)).state();
    let (named, _) = built(&fillet(&st, -4.0), &st);
    // the plate pick first, on a part no feature makes; the web's feature suppressed
    let mut s = named;
    if let Some(line) = s.picks.get_mut("line") {
        line.swap(0, 1);
        line[0].body = Some("Gone".into());
    }
    let s = saved(s);
    let mut features = tee(-4.0, 60.0);
    features[1]["suppressed"] = json!(true);
    let (mut doc, st) = design(features, None, vec![s.clone()]);
    let followed = follow_document(&mut doc, &st);
    // the pick that failed is the gone part's: lost, not suppressed by the web's feature
    assert!(matches!(&followed[0].status, WeldStatus::Lost(why) if why.contains("Gone")), "{:?}", followed[0].status);
    assert!(followed[0].built.is_none() && !followed[0].saved);
    assert_eq!(doc.welds[0].settings, s);
}

#[test]
fn a_spot_on_a_curved_face_keeps_no_edges() {
    // a quarter of a 20 mm cylinder: its side is curved, with two straight edges whose inward
    // directions cross, at (20, 0) and (0, 20)
    let cylinder = json!({"id": 1, "name": "Cylinder1", "type": "cylinder", "base": [0, 0, 0], "axis": [0, 0, 1], "radius": "20", "height": "10"});
    let whole = evaluated(vec![cylinder.clone()]).state();
    let name = part(&whole, 1).name.clone();
    let mut features = vec![cylinder];
    for (id, corner, size) in [(2, [-21.0, -21.0, -1.0], [21.0, 42.0, 12.0]), (3, [-1.0, -21.0, -1.0], [22.0, 21.0, 12.0])] {
        let mut cut = boxed(id, corner, size);
        cut["operation"] = json!("cut");
        cut["participants"] = json!([name]);
        features.push(cut);
    }
    let st = evaluated(features).state();
    let quarter = part(&st, 1);
    let r = 20.0 * std::f64::consts::FRAC_1_SQRT_2;
    let p = [r, r, 5.0];
    let side = (0..quarter.body.face_count())
        .find(|&f| quarter.body.planar_face(f).is_none() && quarter.body.point_lies_on_face(f, p.into(), 1e-6).ok().flatten().is_some())
        .unwrap();
    let s = WeldSettings {
        weld_type: "spot".into(),
        size: [("d".to_owned(), 5.0)].into_iter().collect(),
        picks: [("point".to_owned(), vec![face(quarter, side, p)])].into_iter().collect(),
        ..WeldSettings::default()
    };
    // the spot is named and stays where it is, but is not kept by the side's straight edges
    let followed = follow_picks(&s, &parts(&st)).unwrap();
    let spot = &followed.picks["point"][0];
    assert!(spot.name.is_some() && near(spot.face.unwrap(), p), "{spot:?}");
    assert_eq!(spot.from_edges, None);
}

#[test]
fn every_weld_of_a_design_is_followed_and_its_picks_saved_back() {
    // the tee and, 200 mm beside it, two sheets (features 3 and 4) with a 5 mm spot 5 mm in from
    // the upper sheet's end and 19 mm in from its front
    let sheets = |wide: f64| [boxed(3, [180.0, -20.0, 0.0], [40.0, 40.0, 1.5]), boxed(4, [180.0, -20.0, 1.5], [40.0, wide, 1.0])];
    let features = |web: f64, plate: f64, wide: f64| tee(web, plate).into_iter().chain(sheets(wide)).collect::<Vec<_>>();
    let before = evaluated(features(-4.0, 60.0, 40.0)).state();
    let (lower, top) = (part(&before, 3), part(&before, 4));
    let (p, under) = ([215.0, -1.0, 2.5], [200.0, 0.0, 0.0]);
    let spot = WeldSettings {
        weld_type: "spot".into(),
        size: [("d".to_owned(), 5.0)].into_iter().collect(),
        picks: [
            ("point".to_owned(), vec![face(top, face_at(&top.body, UP, p), p)]),
            ("area".to_owned(), vec![face(lower, face_at(&lower.body, UP, under), under)]),
        ]
        .into_iter()
        .collect(),
        ..WeldSettings::default()
    };
    let (fillet_named, _) = built(&fillet(&before, -4.0), &before);
    let (spot_named, _) = built(&spot, &before);
    // a weld saved before names whose plate pick's face index is past the plate's faces
    let mut gone = fillet(&before, -4.0);
    if let Some(p) = gone.picks.get_mut("line").and_then(|l| l.get_mut(1)) {
        p.index = Some(999);
    }
    let gone = saved(gone);

    // the web moved 10 mm on a plate grown 20 mm; the upper sheet narrowed to end 1.5 mm past the spot
    let (mut doc, after) = design(features(6.0, 80.0, 20.5), None, vec![saved(fillet_named), saved(spot_named), gone.clone()]);
    let followed = follow_document(&mut doc, &after);
    assert_eq!(followed.iter().map(|w| w.id).collect::<Vec<_>>(), [1, 2, 3]);
    // the fillet follows its web, and saves where its web pick is now
    assert_eq!(followed[0].status, WeldStatus::Built);
    assert!(followed[0].saved && followed[0].built.is_some());
    let web = doc.welds[0].settings.picks["line"][0].face.unwrap();
    assert!((web[0] - 6.0).abs() < 1e-6, "{web:?}");
    // the spot no longer fits; a 3 mm one does
    let status = &followed[1].status;
    assert!(matches!(status, WeldStatus::NoLongerFits { size, fits, .. } if *size == "d" && (*fits - 3.0).abs() < 1e-6), "{status:?}");
    assert!(followed[1].built.is_none());
    // the weld whose face is gone is lost, and keeps what it saved
    assert!(matches!(&followed[2].status, WeldStatus::Lost(_)), "{:?}", followed[2].status);
    assert!(followed[2].built.is_none() && !followed[2].saved);
    assert_eq!(doc.welds[2].settings, gone);
}

/// Two 40 mm sheets as [`stack`]`(40.0, 0.0, 1.0)` makes them, slid `x` along x.
fn slid(x: f64) -> Vec<Value> {
    vec![boxed(1, [x - 20.0, -20.0, 0.0], [40.0, 40.0, 1.5]), boxed(2, [x - 20.0, -20.0, 1.5], [40.0, 40.0, 1.0])]
}

#[test]
fn a_spot_kept_by_its_edges_slides_with_its_sheets() {
    // a spot 5 mm in from the upper sheet's right edge and 19 mm in from its front edge
    let before = evaluated(slid(0.0)).state();
    let (named, _) = built(&on_top(&before, "spot", &[("d", 5.0)], "point", &[[15.0, -1.0, 2.5]]), &before);
    let from = named.picks["point"][0].from_edges.clone().unwrap();
    assert!((from.inward[0] - 5.0).abs() < 1e-9 && (from.inward[1] - 19.0).abs() < 1e-9, "{from:?}");

    // both sheets slide 10 mm along x: the spot goes with them, still where it was on its face
    let after = evaluated(slid(10.0)).state();
    let (moved, bodies) = built(&saved(named), &after);
    assert!(!bodies.is_empty());
    let spot = &moved.picks["point"][0];
    assert!(near(spot.face.unwrap(), [25.0, -1.0, 2.5]), "{spot:?}");
    // kept by the same edges at the same distances
    assert_eq!(spot.from_edges, Some(from));
}

#[test]
fn a_seam_path_keeps_its_corners_when_its_sheets_slide() {
    let corners = [[-10.0, 0.0, 2.5], [0.0, 0.0, 2.5], [5.0, 5.0, 2.5]];
    let before = evaluated(slid(0.0)).state();
    let (named, _) = built(&on_top(&before, "seam", &[("w", 5.0)], "line", &corners), &before);
    assert!(named.picks["line"].iter().all(|p| p.from_edges.is_some()), "{named:?}");
    // both sheets slide 10 mm along x: every corner goes with them, the path keeps its shape
    let after = evaluated(slid(10.0)).state();
    let (moved, bodies) = built(&saved(named), &after);
    assert!(!bodies.is_empty());
    for (p, c) in moved.picks["line"].iter().zip(corners) {
        assert!(near(p.face.unwrap(), [c[0] + 10.0, c[1], c[2]]), "{p:?}");
    }
}

#[test]
fn a_spot_whose_edge_is_cut_away_stays_on_its_face_and_takes_the_next_edge() {
    let before = evaluated(slid(0.0)).state();
    let (named, _) = built(&on_top(&before, "spot", &[("d", 5.0)], "point", &[[15.0, -1.0, 2.5]]), &before);
    let from = named.picks["point"][0].from_edges.clone().unwrap();

    // the upper sheet's end cut off from x = 18: the edge the spot was kept 5 mm in from is gone
    let mut features = slid(0.0);
    let mut cut = boxed(3, [18.0, -21.0, 1.0], [5.0, 42.0, 3.0]);
    cut["operation"] = json!("cut");
    cut["participants"] = json!([part(&before, 2).name]);
    features.push(cut);
    let after = evaluated(features).state();
    let (moved, bodies) = built(&saved(named), &after);
    assert!(!bodies.is_empty());
    let spot = &moved.picks["point"][0];
    // it stays where it was, on its face, and is kept by the cut's new end from now on, 3 mm in
    assert!(near(spot.face.unwrap(), [15.0, -1.0, 2.5]), "{spot:?}");
    let now = spot.from_edges.clone().unwrap();
    assert_ne!(now.edges, from.edges);
    assert!(now.edges.iter().any(|n| n.contains("F3")) && (now.inward[0] - 3.0).abs() < 1e-9, "{now:?}");
}

#[test]
fn a_butt_weld_round_two_tubes_whose_face_is_too_high_names_the_height_that_fits() {
    // two tubes (40 to 48 round the x axis) end to end, 2 mm apart: the groove is turned about
    // their axis (CodeRabbit on #27394: its fill's refusal reached follow_weld)
    let tube = |id: u64, from: f64| {
        let outer = json!({"id": id, "name": format!("Tube{id}"), "type": "cylinder", "base": [from, 0, 0], "axis": [1, 0, 0], "radius": "48", "height": "29"});
        let mut bore = json!({"id": id + 10, "name": format!("Bore{id}"), "type": "cylinder", "base": [from - 1.0, 0, 0], "axis": [1, 0, 0], "radius": "40", "height": "31"});
        bore["operation"] = json!("cut");
        (outer, bore)
    };
    let ((left, mut left_bore), (right, mut right_bore)) = (tube(1, -30.0), tube(2, 1.0));
    let names = evaluated(vec![left.clone(), right.clone()]).state();
    left_bore["participants"] = json!([part(&names, 1).name]);
    right_bore["participants"] = json!([part(&names, 2).name]);
    let st = evaluated(vec![left, right, left_bore, right_bore]).state();
    let (l, r) = (part(&st, 1), part(&st, 2));
    let (lw, rw) = ([-1.0, 44.0, 0.0], [1.0, 44.0, 0.0]);
    let lo = l.body.face_hits_by_ray([-15.0, 0.0, 100.0], [0.0, 0.0, -1.0]).unwrap()[0];
    let ro = r.body.face_hits_by_ray([15.0, 0.0, 100.0], [0.0, 0.0, -1.0]).unwrap()[0];
    let butt = |h: f64| {
        saved(WeldSettings {
            weld_type: "butt".into(),
            size: [("h".to_owned(), h)].into_iter().collect(),
            picks: [
                ("groove".to_owned(), vec![face(l, face_at(&l.body, [1.0, 0.0, 0.0], lw), lw), face(r, face_at(&r.body, [1.0, 0.0, 0.0], rw), rw)]),
                ("area".to_owned(), vec![face(l, lo.face, lo.point), face(r, ro.face, ro.point)]),
            ]
            .into_iter()
            .collect(),
            face: "convex".into(),
            ..WeldSettings::default()
        })
    };
    // a convex face 5 high over a 2 mm groove rises past half a circle: the height that fits
    let f = follow_weld(&butt(5.0), &parts(&st));
    let WeldStatus::NoLongerFits { size: "h", fits, .. } = f.status else {
        panic!("{:?}", f.status);
    };
    assert!(fits > 0.0 && fits < 5.0, "{fits}");
    // and that height builds
    let (_, bodies) = built(&butt(fits), &st);
    assert!(!bodies.is_empty());
}

#[test]
fn a_built_weld_s_beads_are_shown_apart_from_the_bodies() {
    // #15131: the tee's fillet weld builds its bead after every feature, in the bead colour, named
    // after the weld, for the Welds folder only: the model's state keeps the two parts. A weld
    // that no longer builds keeps its last good shape, one that never built has no bead, and
    // an unchanged weld is not built again
    let features = tee(0.0, 60.0);
    let mut doc = crate::Document { features: serde_json::from_value(Value::Array(features)).unwrap(), ..crate::Document::default() };
    doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let st = model.state();
    assert_eq!(st.bodies.len(), 2);
    assert!(model.weld_beads().is_empty());
    let weld = fillet(&st, 0.0);
    doc.welds = vec![WeldRecord {
        id: 3,
        number: 1,
        label: None,
        settings: weld.clone(),
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
    }];
    model.lay_weld_beads(&doc);
    // the state is the timeline's own: the bead is not a body of the model
    assert!(std::sync::Arc::ptr_eq(&model.state(), &st));
    let beads = model.weld_beads();
    assert_eq!(beads.len(), 1);
    let bead = &beads[0];
    assert_eq!((bead.name.as_str(), bead.feature), ("W1 bead", 3));
    assert_eq!(bead.body.color(), Some(crate::weld_beads::BEAD_COLOR));
    // the viewport draws the parts and then the bead, from one state kept until the beads are
    // laid again
    let drawn = model.drawn_state();
    let names = |st: &ModelState| st.bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&drawn), [names(&st), vec!["W1 bead".to_owned()]].concat());
    assert!(std::sync::Arc::ptr_eq(&drawn, &model.drawn_state()));
    // the bead is the weld's own body: the builder's, as weld.status builds it
    let (_, built) = built(&weld, &st);
    let volume = |b: &solidcraft_kernel::Body| b.volume_at(1e-6).unwrap();
    assert!((volume(&bead.body) - volume(&built[0])).abs() < 1e-6 * volume(&built[0]));
    // laid again on the same model and welds: the same beads, nothing built
    model.lay_weld_beads(&doc);
    assert!(std::sync::Arc::ptr_eq(&beads, &model.weld_beads()));
    // evaluated again with the timeline unchanged: the weld's parts are the same, its bead kept
    model.evaluate(&doc);
    assert_eq!(model.state().bodies.len(), 2);
    assert_eq!(model.weld_beads()[0].body.solid_id(), bead.body.solid_id());
    // a label names the bead
    doc.welds[0].label = Some("Rail".into());
    model.lay_weld_beads(&doc);
    assert_eq!(model.weld_beads()[0].name, "Rail bead");
    // a weld that does not build (its part gone; one too large for its joint is now built at the
    // thinner part's thickness and told, AWS D1.1:2025 4.5.2.9) keeps its last good shape (#24180
    // W67), marked as such for the view to draw in the error colour; laid again, the same
    let good = model.weld_beads()[0].body.clone();
    let gone = |w: &mut WeldRecord| {
        for pick in w.settings.picks.values_mut().flatten() {
            pick.body = Some("Gone".into());
        }
    };
    gone(&mut doc.welds[0]);
    for _ in 0..2 {
        model.lay_weld_beads(&doc);
        let kept = model.weld_beads();
        assert_eq!((kept.len(), kept[0].name.as_str(), kept[0].feature), (1, "Rail bead", 3));
        assert_eq!(kept[0].body.solid_id(), good.solid_id(), "the last good shape");
        assert!(model.weld_shows_last_good(kept[0].feature));
    }
    // its part back: built again, in the bead colour
    doc.welds[0].settings = weld.clone();
    model.lay_weld_beads(&doc);
    assert_eq!(model.weld_beads()[0].body.color(), Some(crate::weld_beads::BEAD_COLOR));
    assert!(!model.weld_shows_last_good(3));
    // a weld that never built in this session has no last good shape: no bead
    let mut never = doc.welds[0].clone();
    (never.id, never.number) = (4, 2);
    gone(&mut never);
    doc.welds = vec![never];
    model.lay_weld_beads(&doc);
    assert!(model.weld_beads().is_empty());
    assert!(!model.weld_shows_last_good(4));
    // no welds: no beads, and the viewport draws the state itself
    doc.welds.clear();
    model.lay_weld_beads(&doc);
    assert!(model.weld_beads().is_empty());
    assert!(std::sync::Arc::ptr_eq(&model.drawn_state(), &model.state()));
}

#[test]
fn a_hole_notice_names_the_part_by_its_name_after_a_rename() {
    // #24180 W19 item 2: a hole through the plate under the fillet's toe (x from -4 to -2, the toe
    // at -5); renamed, the plate keeps its geometry and the model follows the rename without
    // evaluating, and the weld's notice names the plate by its new name, not the old
    let hole = json!({"id": 3, "name": "Hole", "type": "box", "corner": [-4.0, -5.0, -1.0],
        "length": "2", "width": "10", "height": "10", "operation": "cut"});
    let features = vec![boxed(1, [-30.0, -20.0, 0.0], [60.0, 40.0, 8.0]), hole, boxed(2, [0.0, -20.0, 8.0], [8.0, 40.0, 32.0])];
    let mut doc = crate::Document { features: serde_json::from_value(Value::Array(features)).unwrap(), ..crate::Document::default() };
    doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let st = model.state();
    let old = part(&st, 1).name.clone();
    doc.welds = vec![WeldRecord {
        id: 7,
        number: 1,
        label: None,
        settings: fillet(&st, 0.0),
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
    }];
    model.lay_weld_beads(&doc);
    let part_named = |model: &Model| -> Option<String> {
        let notices = model.weld_notices(7)?;
        let told = notices.iter().filter_map(crate::weld_build::WeldNotice::told).find(|t| t.code == "hole_under_toe")?;
        told.words.iter().find(|(n, _)| *n == "part").map(|(_, w)| w.clone())
    };
    assert_eq!(part_named(&model), Some(old.clone()));
    let mut renamed = doc.clone();
    renamed.feature_mut(1).unwrap().body_names = vec!["Plate".into()];
    for pick in renamed.welds[0].settings.picks.values_mut().flatten() {
        if pick.body.as_deref() == Some(old.as_str()) {
            pick.body = Some("Plate".into());
        }
    }
    assert!(model.rename_body(&renamed, &old, "Plate"), "followed without evaluating");
    assert_eq!(part_named(&model), Some("Plate".to_owned()));
}

#[test]
fn a_built_weld_s_notices_are_kept_with_its_beads() {
    // #24180 W19: a slot through the plate under the web's foot (y from -5 to 5) splits the
    // fillet's joint; the evaluation keeps the weld's notices with its beads, so the panel reads
    // them without building the weld again, and words the gap notice
    let slot = json!({"id": 3, "name": "Slot", "type": "box", "corner": [-4.0, -5.0, -1.0],
        "length": "16", "width": "10", "height": "10", "operation": "cut"});
    let features = vec![boxed(1, [-30.0, -20.0, 0.0], [60.0, 40.0, 8.0]), slot, boxed(2, [0.0, -20.0, 8.0], [8.0, 40.0, 32.0])];
    let mut doc = crate::Document { features: serde_json::from_value(Value::Array(features)).unwrap(), ..crate::Document::default() };
    doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
    let st = model.state();
    doc.welds = vec![WeldRecord {
        id: 7,
        number: 1,
        label: None,
        settings: fillet(&st, 0.0),
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
    }];
    assert_eq!(model.weld_notices(7), None, "not laid yet");
    model.lay_weld_beads(&doc);
    let notices = model.weld_notices(7).expect("laid");
    let told: Vec<_> = notices.iter().filter_map(crate::weld_build::WeldNotice::told).collect();
    let [gap] = told.as_slice() else { panic!("{notices:?}") };
    assert_eq!(gap.code, "stops_at_gap");
    let value = |name: &str| gap.values.iter().find(|(n, _)| *n == name).map(|&(_, v)| v);
    assert_eq!(value("stretches"), Some(2.0));
    assert!(value("length").is_some_and(|l| (l - 30.0).abs() < 1e-3), "{gap:?}");
    // a weld that does not build keeps no notices
    doc.welds[0].settings.size.insert("z".into(), 500.0);
    model.lay_weld_beads(&doc);
    assert_eq!(model.weld_notices(7), None);
}

#[test]
fn a_weld_s_notices_are_those_of_the_beads_laid_on_the_model_s_state() {
    // #28970 review: the gap notice of the slotted tee of
    // `a_built_weld_s_notices_are_kept_with_its_beads` is told while its beads are laid on the
    // model's state, still after a rename (which lays them again on the renamed state), and not
    // once the state is replaced without laying them: the beads then belong to a state gone
    let slot = json!({"id": 3, "name": "Slot", "type": "box", "corner": [-4.0, -5.0, -1.0],
        "length": "16", "width": "10", "height": "10", "operation": "cut"});
    let features = vec![boxed(1, [-30.0, -20.0, 0.0], [60.0, 40.0, 8.0]), slot, boxed(2, [0.0, -20.0, 8.0], [8.0, 40.0, 32.0])];
    let mut doc = crate::Document { features: serde_json::from_value(Value::Array(features)).unwrap(), ..crate::Document::default() };
    doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let st = model.state();
    let old = part(&st, 1).name.clone();
    doc.welds = vec![WeldRecord {
        id: 7,
        number: 1,
        label: None,
        settings: fillet(&st, 0.0),
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
    }];
    model.lay_weld_beads(&doc);
    let gap_told = |model: &Model| {
        model.weld_notices(7).is_some_and(|n| n.iter().filter_map(crate::weld_build::WeldNotice::told).any(|t| t.code == "stops_at_gap"))
    };
    assert!(gap_told(&model));
    let mut renamed = doc.clone();
    renamed.feature_mut(1).unwrap().body_names = vec!["Plate".into()];
    for pick in renamed.welds[0].settings.picks.values_mut().flatten() {
        if pick.body.as_deref() == Some(old.as_str()) {
            pick.body = Some("Plate".into());
        }
    }
    assert!(model.rename_body(&renamed, &old, "Plate"), "followed without evaluating");
    assert!(gap_told(&model), "after the rename");
    // the final state replaced with no beads laid on it: `state()` leaves the beads out, and the
    // notices go with them
    let last = model.results.last_mut().unwrap();
    last.state = std::sync::Arc::new((*last.state).clone());
    assert!(std::sync::Arc::ptr_eq(&model.state(), &model.results.last().unwrap().state), "no beads on it");
    assert_eq!(model.weld_notices(7), None, "beads laid on a state gone");
}

#[test]
fn a_weld_s_notices_follow_a_feature_rename_that_replaces_the_state() {
    // CodeRabbit on #29090: renaming a construction plane replaces the states that label it
    // (`Model::rename_feature`); the slotted tee's gap notice is still told after it, its beads
    // laid again on the renamed state, as after a body rename
    let slot = json!({"id": 3, "name": "Slot", "type": "box", "corner": [-4.0, -5.0, -1.0],
        "length": "16", "width": "10", "height": "10", "operation": "cut"});
    let datum = json!({"id": 4, "name": "Datum", "type": "construction_plane",
        "plane": {"type": "offset", "base": {"type": "origin", "name": "XY"}, "distance": "4"}});
    let features = vec![boxed(1, [-30.0, -20.0, 0.0], [60.0, 40.0, 8.0]), slot, boxed(2, [0.0, -20.0, 8.0], [8.0, 40.0, 32.0]), datum];
    let mut doc = crate::Document { features: serde_json::from_value(Value::Array(features)).unwrap(), ..crate::Document::default() };
    doc = crate::format::read(&doc.to_json()).unwrap();
    let mut model = Model::new();
    model.evaluate(&doc);
    let st = model.state();
    doc.welds = vec![WeldRecord {
        id: 7,
        number: 1,
        label: None,
        settings: fillet(&st, 0.0),
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
    }];
    model.lay_weld_beads(&doc);
    let gap_told = |model: &Model| {
        model.weld_notices(7).is_some_and(|n| n.iter().filter_map(crate::weld_build::WeldNotice::told).any(|t| t.code == "stops_at_gap"))
    };
    assert!(gap_told(&model));
    let before = model.state();
    let mut renamed = doc.clone();
    renamed.feature_mut(4).unwrap().name = "Datum A".into();
    assert!(model.rename_feature(&renamed, 4), "followed without evaluating");
    assert!(!std::sync::Arc::ptr_eq(&before, &model.state()), "the rename replaced the state");
    assert!(gap_told(&model), "after the rename");
}

/// CodeRabbit on #29090: a spot picked on its lower sheet alone finds the tilted upper sheet
/// itself, and tells its tilt by that sheet's name. Renamed, the sheet is no part the weld picks,
/// so its beads are kept; its notices name the sheet by its new name, not the old.
#[test]
fn a_spot_s_fit_up_notice_names_a_sheet_it_found_by_its_new_name() {
    use crate::weld_build::WeldNotice;
    use cad_values::Vec3;
    use std::sync::Arc;
    let sheet = |z: f64, t: f64| solidcraft_kernel::box_solid(Vec3::new(-20.0, -20.0, z), Vec3::new(20.0, 20.0, z + t)).unwrap();
    let lower = sheet(0.0, 1.5);
    let tilted = solidcraft_kernel::transform_matrix(
        &sheet(1.5, 1.0),
        solidcraft_kernel::affine::rotation([0.0, 0.0, 1.5], [0.0, 1.0, 0.0], 5f64.to_radians()).unwrap(),
    )
    .unwrap();
    let under = face_at(&lower, [0.0, 0.0, -1.0], [0.0; 3]);
    let pick = WeldPick {
        point: None,
        edge: None,
        face: Some([0.0; 3]),
        body: Some("lower".into()),
        index: Some(under),
        name: None,
        from_edges: None,
        source: None,
    };
    let s = saved(WeldSettings {
        weld_type: "spot".into(),
        size: [("d".into(), 5.0)].into_iter().collect(),
        picks: [("point".into(), vec![pick])].into_iter().collect(),
        spot_look: "marks_pin".into(),
        ..WeldSettings::default()
    });
    let doc = crate::Document {
        welds: vec![WeldRecord {
            id: 7,
            number: 1,
            label: None,
            settings: s,
            symbol: None,
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
        }],
        ..crate::Document::default()
    };
    let state = |upper: &str| {
        let mut st = ModelState::default();
        st.bodies = vec![ModelBody::new("lower".into(), lower.clone(), 1), ModelBody::new(upper.into(), tilted.clone(), 2)];
        Arc::new(st)
    };
    let named = |beads: &crate::weld_beads::Beads, base: &Arc<ModelState>| -> Vec<String> {
        let notices = beads.notices_on(base, 7).unwrap_or_default();
        notices.iter().filter_map(|n| if let WeldNotice::FitUp { part, .. } = n { Some(part.clone()) } else { None }).collect()
    };
    let mut beads = crate::weld_beads::Beads::default();
    let first = state("upper");
    beads.lay(&doc, &first);
    assert_eq!(named(&beads, &first), ["upper", "upper"]);
    let renamed = state("top");
    beads.lay(&doc, &renamed);
    assert_eq!(named(&beads, &renamed), ["top", "top"]);
}
