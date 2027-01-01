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
    let record = WeldRecord {
        id: 1,
        number: 1,
        label: None,
        settings: s,
        symbol: None,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
        review: None,
        tests: Vec::new(),
    };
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

/// B39-5: a weld on another placement of a sheet is hidden with the sheet unfolded, by the name the
/// placement was made from; a weld on other parts is not.
#[test]
fn a_weld_on_another_placement_of_a_flat_sheet_is_hidden() {
    let state = evaluated(tee(-4.0, 60.0)).state();
    let weld = fillet(&state, -4.0);
    let sheet = part(&state, 1).name.clone();
    let flat = std::collections::BTreeMap::from([("Tray".to_owned(), "Unfold1".to_owned())]);
    assert_eq!(super::hidden_in_flat(&weld, &flat, &state), None);

    let mut world = (*state).clone();
    for body in world.bodies.iter_mut().filter(|b| b.name == sheet) {
        body.source_name = Some("Tray".to_owned());
    }
    let why = super::hidden_in_flat(&weld, &flat, &world);
    assert!(why.as_ref().is_some_and(|w| w.contains(&sheet) && w.contains("unfolded flat by `Unfold1`")), "{why:?}");
}

/// W873, H18: a surfacing layer inside a contour is hidden with its sheet unfolded flat, never laid on the flat. Not
/// unfolded, it is only lost here: its sketch is not in this model.
#[test]
fn a_layer_inside_a_contour_is_hidden_with_its_sheet_unfolded_w873d() {
    let state = evaluated(tee(-4.0, 60.0)).state();
    let plate = part(&state, 1);
    let at = [-15.0, 0.0, 8.0];
    let settings = WeldSettings {
        weld_type: "surfacing".into(),
        size: [("t".to_owned(), 3.0)].into_iter().collect(),
        picks: [("area".to_owned(), vec![face(plate, face_at(&plate.body, UP, at), at)])].into_iter().collect(),
        path: Some(crate::weld::WeldPath { sketch: 7, curves: Vec::new(), contours: vec![vec!["c1".into()]] }),
        ..WeldSettings::default()
    };
    let record: WeldRecord = serde_json::from_value(json!({"id": 1, "number": 1, "settings": settings, "symbol": null})).unwrap();
    for flat in [true, false] {
        let mut features = tee(-4.0, 60.0);
        if flat {
            features.push(json!({"id": 9, "name": "Unfold1", "type": "sheet_unfold", "body": plate.name}));
        }
        let features = serde_json::from_value(Value::Array(features)).unwrap();
        let mut doc = crate::Document { features, welds: vec![record.clone()], ..crate::Document::default() };
        let followed = follow_document(&mut doc, &state);
        let hidden = matches!(&followed[0].status, WeldStatus::Suppressed(why) if why.contains("unfolded flat by `Unfold1`"));
        assert_eq!((hidden, followed[0].built.is_some()), (flat, false), "{:?}", followed[0].status);
    }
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

/// W32: a fillet along y left of the web, from the origin's XZ plane (y 0) to the near face of a rib (feature 3)
/// 2 mm left at it. The rib's face at y 10: the bead lies in y 0 to 8. The rib moved to 15: y 0 to 13, its
/// face found by name. The rib gone: built all the same, as last measured, and told. A construction plane that
/// is not there is a limit that is gone too.
#[test]
fn a_fillet_follows_what_it_runs_from_and_to_w32() {
    use crate::weld_build::WeldNotice;
    use crate::weld_limits::{LimitAt, WeldLimit, WeldLimits};
    let with_rib = |y: f64| tee(-4.0, 60.0).into_iter().chain([boxed(3, [-12.0, y, 8.0], [8.0, 4.0, 20.0])]).collect::<Vec<_>>();
    let before = evaluated(with_rib(10.0)).state();
    let (rib, at) = (part(&before, 3), [-8.0, 10.0, 20.0]);
    let picked = Box::new(face(rib, face_at(&rib.body, [0.0, 1.0, 0.0], at), at));
    let limits = WeldLimits {
        from: Some(WeldLimit { at: LimitAt::Origin("XZ".into()), offset: 0.0, now: None }),
        to: Some(WeldLimit { at: LimitAt::Face(picked), offset: 2.0, now: None }),
        ..WeldLimits::default()
    };
    let mut weld = WeldSettings { limits: Some(limits), ..fillet(&before, -4.0) };
    super::take_limits(&mut weld, None, &before).unwrap();
    let lies = |weld: &WeldSettings, state: &ModelState, to: f64| {
        let followed = follow_weld(&super::with_planes(weld, state), &parts(state));
        assert_eq!(followed.status, WeldStatus::Built);
        let built = followed.built.unwrap();
        let bounds: Vec<_> = built.bodies.iter().map(|b| b.exact_bounds().unwrap()).collect();
        let low = bounds.iter().map(|b| b.min.y).fold(f64::INFINITY, f64::min);
        let high = bounds.iter().map(|b| b.max.y).fold(f64::NEG_INFINITY, f64::max);
        assert!(low.abs() < 1e-3 && (high - to).abs() < 1e-3, "{low} to {high}, not 0 to {to}");
        let lost = built.notices.iter().any(|n| matches!(n, WeldNotice::LimitLost { .. }));
        (saved(followed.settings), lost)
    };
    let (weld, lost) = lies(&weld, &before, 8.0);
    assert!(!lost && weld.extent.is_some_and(|[_, length]| (length - 8.0).abs() < 1e-6), "{:?}", weld.extent);
    let after = evaluated(with_rib(15.0)).state();
    let (weld, lost) = lies(&weld, &after, 13.0);
    assert!(!lost);
    let gone = evaluated(tee(-4.0, 60.0)).state();
    let (mut weld, lost) = lies(&weld, &gone, 13.0);
    assert!(lost && weld.limits.is_some(), "the limit stays saved, to come back with its part");

    assert!(super::same_planes(&weld, &before, &after));
    if let Some(limits) = &mut weld.limits {
        limits.to = Some(WeldLimit { at: LimitAt::Plane(99), offset: 0.0, now: None });
    }
    assert!(lies(&weld, &gone, 13.0).1);
    assert!(super::take_limits(&mut weld, None, &gone).is_err());

    // 30 typed from y 0, the middle of the 40 long path: cut off at its end, 20 on, and still 30 as saved
    let from = Some(WeldLimit { at: LimitAt::Origin("XZ".into()), offset: 0.0, now: None });
    let weld = WeldSettings { limits: Some(WeldLimits { from, ..WeldLimits::default() }), extent: Some([0.0, 30.0]), ..weld };
    let followed = follow_weld(&super::with_planes(&weld, &gone), &parts(&gone));
    let laid = crate::weld_build::measured(&followed.built.unwrap().notices).unwrap();
    assert!(laid.iter().all(|v| (v - 20.0).abs() < 1e-6), "{laid:?}");
    assert_eq!(followed.settings.extent.map(|[_, length]| length), Some(30.0));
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
fn a_fillet_goes_on_beside_a_slot_that_splits_its_face() {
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
    // the piece past the slot is in no corner with the web's left face: one bead, 40 x 5 x 5 / 2
    let (kept, bead) = built(&named, &after);
    assert!((total(&bead) - 500.0).abs() < 1e-3, "{}", total(&bead));
    assert_eq!(kept.picks["line"].len(), 2);
}

/// The volume of `bodies` together.
fn total(bodies: &[solidcraft_kernel::Body]) -> f64 {
    bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum()
}

/// The tee of [`tee`] with feature 3, a box from `corner`, `size` long, cut out of its part of feature `of`.
fn tee_cut(of: u64, corner: [f64; 3], size: [f64; 3]) -> std::sync::Arc<ModelState> {
    let mut features = tee(-4.0, 60.0);
    let mut cut = boxed(3, corner, size);
    cut["operation"] = json!("cut");
    cut["participants"] = json!([part(&evaluated(features.clone()).state(), of).name]);
    features.push(cut);
    evaluated(features).state()
}

/// [`fillet`] picked by the web's foot edge, at its middle.
fn foot_fillet(st: &ModelState) -> WeldSettings {
    let web = part(st, 2);
    let foot = |p: &cad_values::Vec3| (p.x + 4.0).abs() < 1e-9 && (p.z - 8.0).abs() < 1e-9;
    let index = web.body.edge_faces_and_points().iter().position(|(_, pts)| !pts.is_empty() && pts.iter().all(foot)).unwrap();
    let mut s = fillet(st, -4.0);
    s.picks.insert("line".to_owned(), vec![WeldPick { edge: Some([-4.0, 0.0, 8.0]), face: None, ..face(web, index, [0.0; 3]) }]);
    saved(s)
}

/// B28-1, B28-5, B28-6: the 40 mm fillet of the tee (500 mm3) after a cut 10 wide in the middle of its joint
/// is two lengths of 15 (2 x 15 x 12.5 = 375), whichever part is cut and however it was picked, and the
/// one length again when the cut is gone.
#[test]
fn a_fillet_goes_on_past_a_cut_through_its_joint() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let rathole = tee_cut(2, [-5.0, -5.0, 7.0], [10.0, 10.0, 9.0]);
    let web_in_two = tee_cut(2, [-5.0, -5.0, 7.0], [10.0, 10.0, 40.0]);
    let groove = tee_cut(1, [-31.0, -5.0, 4.0], [62.0, 10.0, 6.0]);
    assert_eq!((rathole.bodies.len(), web_in_two.bodies.len(), groove.bodies.len()), (2, 3, 2));
    let (edge, faces) = (built(&foot_fillet(&before), &before).0, built(&fillet(&before, -4.0), &before).0);
    for (what, picked, cut) in [
        ("rathole, edge", &edge, &rathole),
        ("rathole, faces", &faces, &rathole),
        ("web in two, edge", &edge, &web_in_two),
        ("web in two, faces", &faces, &web_in_two),
        ("groove, faces", &faces, &groove),
    ] {
        let picked = saved(picked.clone());
        let (cut_up, beads) = built(&picked, cut);
        assert!((total(&beads) - 375.0).abs() < 1e-3, "{what}: {}", total(&beads));
        // saved and followed again: the same picks, no more of them each time
        assert_eq!(built(&saved(cut_up.clone()), cut).0, cut_up, "{what}");
        // the cut taken out of the design again
        let (_, whole) = built(&saved(cut_up), &before);
        assert!((total(&whole) - 500.0).abs() < 1e-3, "{what}: {} once whole", total(&whole));
    }
}

/// W785: the same rathole with the web's side clicked alone, both lengths (375); and clicked at y 12 after the cut, that one
/// length (15 x 12.5 = 187.5), however often it is followed.
#[test]
fn a_fillet_on_a_web_s_side_keeps_the_lengths_it_was_clicked_for_w785() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let rathole = tee_cut(2, [-5.0, -5.0, 7.0], [10.0, 10.0, 9.0]);
    let mut alone = fillet(&before, -4.0);
    alone.picks.get_mut("line").unwrap().truncate(1);
    let (named, whole) = built(&alone, &before);
    assert!((total(&whole) - 500.0).abs() < 1e-3, "{}", total(&whole));
    let (now, beads) = built(&saved(named.clone()), &rathole);
    assert!((total(&beads) - 375.0).abs() < 1e-3, "{}", total(&beads));
    let (edited, gone) = super::picks_to_edit(&named, &parts(&rathole));
    assert!(gone.is_empty() && edited.picks == now.picks, "{edited:?} {gone:?}");

    let mut late = fillet(&rathole, -4.0);
    late.picks.get_mut("line").unwrap()[0].face = Some([-4.0, 12.0, 20.0]);
    for _ in 0..3 {
        let (now, beads) = built(&late, &rathole);
        assert!((total(&beads) - 187.5).abs() < 1e-3, "clicked after the cut: {}", total(&beads));
        late = saved(now);
    }
}

/// W34: a weld over the whole contact area of the tee, its web picked by its top. The top cut in two by a slot,
/// or cut off with the 2 mm under it, leaves the web's foot as it was: the same weld, 132.544 mm3 (8 x 40 x 0.4 = 128,
/// and the line round it, by hand at the engine's test). Without the web it is lost.
#[test]
fn a_contact_surface_weld_outlives_the_face_it_was_clicked_on() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let on = |of: u64, p: [f64; 3]| face(part(&before, of), face_at(&part(&before, of).body, UP, p), p);
    let s = WeldSettings {
        weld_type: "interface".into(),
        size: Default::default(),
        picks: [("area".to_owned(), vec![on(2, [0.0, 10.0, 40.0]), on(1, [-15.0, 0.0, 8.0])])].into_iter().collect(),
        ..WeldSettings::default()
    };
    let (named, whole) = built(&saved(s), &before);
    assert!((total(&whole) - 132.544).abs() < 1e-3, "{}", total(&whole));
    let slot = tee_cut(2, [-5.0, -2.0, 36.0], [10.0, 4.0, 6.0]);
    let topped = tee_cut(2, [-5.0, -21.0, 38.0], [10.0, 42.0, 4.0]);
    for (what, cut) in [("slot", &slot), ("topped", &topped)] {
        let (now, beads) = built(&saved(named.clone()), cut);
        assert!((total(&beads) - 132.544).abs() < 1e-3, "{what}: {}", total(&beads));
        // saved, followed again and opened to be edited: the same picks, none of them gone
        assert_eq!(built(&saved(now.clone()), cut).0, now, "{what}");
        assert!(super::picks_to_edit(&now, &parts(cut)).1.is_empty(), "{what}: {now:?}");
    }
    let alone = evaluated(tee(-4.0, 60.0).into_iter().take(1).collect()).state();
    assert!(matches!(follow_weld(&named, &parts(&alone)).status, WeldStatus::Lost(_)));
}

/// W34: an arch on a plate, its feet 20 x 20: the weld lies under both, 2 x 163.232 mm3 (one post's, by hand in
/// `weld_interface_tests.rs`). The arch is then cut in two between its legs, the left one keeping its name. Clicked on
/// the front both legs share the weld goes on under both (W643), on the outer side of the right one under that one alone.
/// Clicked on the left leg's outer side it goes on there, and tells that the right foot has no weld now, which went untold;
/// one made after the cut tells nothing.
#[test]
fn a_contact_surface_weld_never_goes_on_under_another_foot_w623() {
    let mut features = vec![boxed(1, [-60.0, -30.0, 0.0], [120.0, 60.0, 8.0]), boxed(2, [-30.0, -10.0, 8.0], [60.0, 20.0, 50.0])];
    let arch = part(&evaluated(features.clone()).state(), 2).name.clone();
    let mut gap = boxed(3, [-10.0, -11.0, 7.0], [20.0, 22.0, 41.0]);
    (gap["operation"], gap["participants"]) = (json!("cut"), json!([arch]));
    features.push(gap);
    let before = evaluated(features.clone()).state();
    let middle = json!({"type": "origin", "name": "YZ"});
    features.push(json!({"id": 4, "name": "Split", "type": "split", "body": arch, "plane": middle, "keep_name_at": [-20.0, 0.0, 20.0]}));
    let split = evaluated(features).state();
    let off = part(&split, 4).name.clone();
    let on = |of: u64, n: [f64; 3], p: [f64; 3]| face(part(&before, of), face_at(&part(&before, of).body, n, p), p);
    for side in [-1.0, 1.0] {
        for (n, p) in [([1.0, 0.0, 0.0], [30.0 * side, 0.0, 20.0]), ([0.0, 1.0, 0.0], [20.0 * side, -10.0, 20.0])] {
            let s = WeldSettings {
                weld_type: "interface".into(),
                size: Default::default(),
                picks: [("area".to_owned(), vec![on(2, n, p), on(1, UP, [0.0, 20.0, 8.0])])].into_iter().collect(),
                ..WeldSettings::default()
            };
            let (named, whole) = built(&saved(s), &before);
            assert!((total(&whole) - 326.464).abs() < 1e-3, "{p:?}: {}", total(&whole));
            let both = n[1] != 0.0;
            let told = |s: &WeldSettings| {
                let f = follow_weld(s, &parts(&split));
                let built = f.built.unwrap_or_else(|| panic!("{p:?}: {:?}", f.status));
                let want = if both { 326.464 } else { 163.232 };
                assert!((total(&built.bodies) - want).abs() < 1e-3, "{p:?}: {}", total(&built.bodies));
                let on_its_side = |b: &solidcraft_kernel::Body| b.exact_bounds().is_ok_and(|r| (r.min.x + r.max.x) * side > 0.0);
                assert!(both || built.bodies.iter().all(on_its_side), "{p:?}: under the foot clicked");
                let said = built.notices.iter().filter_map(|n| n.text()).filter(|text| text.contains("Cut off this weld's part")).collect::<Vec<_>>();
                (saved(f.settings), said)
            };
            if side < 0.0 && !both {
                // (told at every rebuild, not once)
                let (again, said) = told(&saved(named.clone()));
                assert!(matches!(&said[..], [one] if one.contains(&format!("`{off}`"))), "{p:?}: {said:?}");
                assert_eq!(told(&again).1.len(), 1, "{p:?}");
                let late = WeldSettings { cut_off: None, ..named };
                let (late, said) = told(&late);
                assert!(said.is_empty() && late.cut_off == Some(1), "{p:?}: made after the cut: {said:?}, {:?}", late.cut_off);
                assert!(told(&late).1.is_empty(), "{p:?}");
            } else {
                let (again, said) = told(&saved(named));
                assert!(said.is_empty() && told(&again).1.is_empty(), "{p:?}: {said:?}");
            }
        }
    }
}

/// `features` with feature 3, a Split Face of the face of part `of` at `at` by the origin plane `plane`.
fn with_split(mut features: Vec<Value>, of: u64, at: [f64; 3], plane: &str) -> std::sync::Arc<ModelState> {
    let body = part(&evaluated(features.clone()).state(), of).name.clone();
    features.push(json!({"id": 3, "name": "Split", "type": "split_face", "faces": [at], "body": body, "plane": {"type": "origin", "name": plane}}));
    evaluated(features).state()
}

/// Hunt 28 (his answer): a butt weld between two plates 1 apart, 8 deep and 120 long (960 mm3) goes on over the
/// whole of a plate's end that a later Split Face puts in two pieces, and is the one weld again without it.
#[test]
fn a_weld_goes_on_over_a_split_face_w535() {
    let plates = || vec![boxed(1, [-40.0, -8.0, -60.0], [39.5, 8.0, 120.0]), boxed(2, [0.5, -8.0, -60.0], [39.5, 8.0, 120.0])];
    let before = evaluated(plates()).state();
    let on = |of: u64, n: [f64; 3], p: [f64; 3]| face(part(&before, of), face_at(&part(&before, of).body, n, p), p);
    let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let s = WeldSettings {
        weld_type: "butt".into(),
        size: [("h".to_owned(), 1.0)].into_iter().collect(),
        picks: [
            ("groove".to_owned(), vec![on(1, x, [-0.5, -4.0, 20.0]), on(2, x, [0.5, -4.0, 0.0])]),
            ("area".to_owned(), vec![on(1, y, [-20.0, 0.0, 0.0]), on(2, y, [20.0, 0.0, 0.0])]),
        ]
        .into_iter()
        .collect(),
        face: "flat".into(),
        ..WeldSettings::default()
    };
    let (named, whole) = built(&saved(s), &before);
    assert!((total(&whole) - 960.0).abs() < 1e-3, "{}", total(&whole));

    let split = with_split(plates(), 1, [-0.5, -4.0, 20.0], "XY");
    let (pieces, beads) = built(&saved(named.clone()), &split);
    assert!((total(&beads) - 960.0).abs() < 1e-3, "{}", total(&beads));
    // the plate clicked at z 20, then its other piece, below 0
    let z: Vec<f64> = pieces.picks["groove"].iter().map(|p| p.face.unwrap()[2]).collect();
    assert!(z.len() == 3 && z[0] == 20.0 && z[1] < 0.0 && z[2] == 0.0, "{z:?}");
    // saved and followed again: the same picks; opened to be edited too, none of them gone
    assert_eq!(built(&saved(pieces.clone()), &split).0, pieces);
    let (edited, gone) = super::picks_to_edit(&named, &parts(&split));
    assert!(gone.is_empty() && edited.picks == pieces.picks, "{edited:?} {gone:?}");
    // the split taken out of the design again
    let (again, beads) = built(&saved(pieces), &before);
    assert!(again.picks["groove"].len() == 2 && (total(&beads) - 960.0).abs() < 1e-3, "{again:?}");
}

/// W643: a part cut in two by a later Split Body. The butt weld above, picked on either side of the cut at z 0, goes on
/// over both halves of its plate, 960 mm3, and is the one weld again without the cut; so are the tee's fillet of 500 mm3,
/// its web or its plate cut at y 0, and a spot beside the cut. Picked on one half after the cut the weld stays on it,
/// 1 x 8 x 60 = 480 mm3, however often it is followed.
#[test]
fn a_weld_goes_on_over_a_split_body_w643() {
    let halved = |mut features: Vec<Value>, of: u64, plane: &str| {
        let body = part(&evaluated(features.clone()).state(), of).name.clone();
        features.push(json!({"id": 3, "name": "Split", "type": "split", "body": body, "plane": {"type": "origin", "name": plane}}));
        let state = evaluated(features).state();
        assert_eq!(state.bodies.len(), 3);
        state
    };
    let plates = || vec![boxed(1, [-40.0, -8.0, -60.0], [39.5, 8.0, 120.0]), boxed(2, [0.5, -8.0, -60.0], [39.5, 8.0, 120.0])];
    let on = |b: &ModelBody, n: [f64; 3], p: [f64; 3]| face(b, face_at(&b.body, n, p), p);
    let butt = |left: &ModelBody, right: &ModelBody, z: f64| {
        let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let groove = vec![on(left, x, [-0.5, -4.0, z]), on(right, x, [0.5, -4.0, z])];
        let area = vec![on(left, y, [-20.0, 0.0, z]), on(right, y, [20.0, 0.0, z])];
        saved(WeldSettings {
            weld_type: "butt".into(),
            size: [("h".to_owned(), 1.0)].into_iter().collect(),
            picks: [("groove".to_owned(), groove), ("area".to_owned(), area)].into_iter().collect(),
            face: "flat".into(),
            ..WeldSettings::default()
        })
    };
    let (before, cut) = (evaluated(plates()).state(), halved(plates(), 1, "XY"));
    for z in [20.0, -20.0] {
        let (named, _) = built(&butt(part(&before, 1), part(&before, 2), z), &before);
        let (now, beads) = built(&saved(named), &cut);
        assert!(beads.len() == 1 && (total(&beads) - 960.0).abs() < 1e-3, "{z}: {}", total(&beads));
        let (_, again) = built(&saved(now), &before);
        assert!((total(&again) - 960.0).abs() < 1e-3, "{z}: {} without the cut", total(&again));
    }
    for (of, half) in [(1, part(&cut, 1)), (3, part(&cut, 3))] {
        let z = if half.body.exact_bounds().unwrap().min.z < -1.0 { -30.0 } else { 30.0 };
        let mut s = butt(half, part(&cut, 2), z);
        for _ in 0..3 {
            let (now, beads) = built(&s, &cut);
            assert!((total(&beads) - 480.0).abs() < 1e-3, "picked on the half of {of}: {}", total(&beads));
            s = saved(now);
        }
    }

    let tees = || tee(-4.0, 60.0);
    let before = evaluated(tees()).state();
    for (how, s) in [("faces", fillet(&before, -4.0)), ("edge", foot_fillet(&before))] {
        let (named, _) = built(&s, &before);
        for of in [1, 2] {
            let (_, beads) = built(&saved(named.clone()), &halved(tees(), of, "XZ"));
            assert!((total(&beads) - 500.0).abs() < 1e-3, "{how}, the part of {of} cut: {}", total(&beads));
        }
    }
    let before = evaluated(slid(0.0)).state();
    for y in [-1.0, 1.0] {
        let (named, spot) = built(&on_top(&before, "spot", &[("d", 5.0)], "point", &[[15.0, y, 2.5]]), &before);
        let (_, there) = built(&saved(named), &halved(slid(0.0), 2, "XZ"));
        assert!((total(&there) - total(&spot)).abs() < 1e-6 * total(&spot), "{y}: {} {}", total(&there), total(&spot));
    }
}

/// An edge cut in two with the face beside it is picked on both halves; a spot keeps its place on a sheet that
/// slides 10 mm with its top split under it, by its own edges (one of them in two pieces), not by the split line.
#[test]
fn an_edge_and_a_spot_follow_a_split_face_w535() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let plate = part(&before, 1);
    let at = [30.0, 5.0, 8.0];
    let mut pick = face(plate, plate.body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0, at);
    (pick.edge, pick.face) = (Some(at), None);
    let s = WeldSettings { weld_type: "butt".into(), picks: [("groove".to_owned(), vec![pick])].into_iter().collect(), ..WeldSettings::default() };
    let named = follow_picks(&s, &parts(&before)).unwrap();
    let split = with_split(tee(-4.0, 60.0), 1, [-15.0, 5.0, 8.0], "XZ");
    let halves = follow_picks(&named, &parts(&split)).unwrap();
    let ends: Vec<[f64; 3]> = halves.picks["groove"].iter().map(|p| p.edge.unwrap()).collect();
    assert!(ends.len() == 2 && ends[0] == at && ends[1][1] < 0.0 && (ends[1][0] - 30.0).abs() < 1e-9, "{ends:?}");

    let before = evaluated(slid(0.0)).state();
    let (named, spot) = built(&on_top(&before, "spot", &[("d", 5.0)], "point", &[[15.0, -1.0, 2.5]]), &before);
    let split = with_split(slid(10.0), 2, [25.0, -5.0, 2.5], "XZ");
    let (moved, there) = built(&saved(named.clone()), &split);
    let place = &moved.picks["point"][0];
    assert!(moved.picks["point"].len() == 1 && near(place.face.unwrap(), [25.0, -1.0, 2.5]), "{place:?}");
    assert_eq!(place.from_edges, named.picks["point"][0].from_edges);
    assert!((total(&there) - total(&spot)).abs() < 1e-6 * total(&spot), "{} {}", total(&there), total(&spot));
}

/// A web 10 thick and 40 long on a plate cut in two beside it by a later Split Body, which puts it on either half, and a
/// web cut in two itself, clicked on either side of that cut: its foot edge has its 5 mm fillet, 40 x 12.5 = 500 mm3, and
/// no click is told as cut off. It was lost with the plate cut, as Split Body names no body as a piece of the first.
#[test]
fn a_split_body_beside_a_weld_does_not_lose_it_nor_cut_its_click_off_w660() {
    for (x, y) in [(-50.0, 5.0), (50.0, 5.0), (50.0, -5.0)] {
        let boxes = || vec![boxed(1, [-100.0, -20.0, 0.0], [200.0, 40.0, 8.0]), boxed(2, [x - 5.0, -20.0, 8.0], [10.0, 40.0, 32.0])];
        let before = evaluated(boxes()).state();
        let (web, at) = (part(&before, 2), [x - 5.0, y, 8.0]);
        let edge = web.body.nearest_edge(at.into(), 1e-6).unwrap().unwrap().0;
        let s = saved(WeldSettings {
            weld_type: "fillet".into(),
            size: [("z".to_owned(), 5.0)].into_iter().collect(),
            picks: [("line".to_owned(), vec![WeldPick { edge: Some(at), face: None, ..face(web, edge, at) }])].into_iter().collect(),
            face: "flat".into(),
            ..WeldSettings::default()
        });
        let (named, beads) = built(&s, &before);
        assert!((total(&beads) - 500.0).abs() < 1e-3, "{x}: {}", total(&beads));
        for (of, plane) in [(1, "YZ"), (2, "XZ")] {
            let mut features = boxes();
            let body = part(&before, of).name.clone();
            features.push(json!({"id": 3, "name": "Split", "type": "split", "body": body, "plane": {"type": "origin", "name": plane}}));
            let cut = evaluated(features).state();
            assert_eq!(cut.bodies.len(), 3);
            let now = follow_weld(&saved(named.clone()), &parts(&cut));
            assert_eq!(now.status, WeldStatus::Built, "{x}, {y}, the part of {of} cut");
            let now = now.built.unwrap();
            assert!((total(&now.bodies) - 500.0).abs() < 1e-3, "{x}, {y}, the part of {of} cut: {}", total(&now.bodies));
            let told = now.notices.iter().any(|n| matches!(n, crate::weld_build::WeldNotice::ClickCutOff { .. }));
            assert!(!told, "{x}, {y}, the part of {of} cut: {:?}", now.notices);
        }
    }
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

/// Edit Weld's picks (B38-U1): the plate's right edge, saved at x = 30, is found at x = 50 with the
/// plate 80 long, and at x = 30.1 with it 60.1 long, where the lookup by name keeps the old point
/// (0.1 mm off, more than the 0.05 mm weld.create takes). A pick not on its edge and without a name
/// is gone, and left as saved.
#[test]
fn a_weld_is_edited_from_its_picks_as_they_are_now() {
    let before = evaluated(tee(-4.0, 60.0)).state();
    let plate = part(&before, 1);
    let at = [30.0, 5.0, 8.0];
    let (index, _) = plate.body.nearest_edge(at.into(), 1e-6).unwrap().unwrap();
    let mut pick = face(plate, index, at);
    (pick.edge, pick.face) = (Some(at), None);
    let s = WeldSettings { weld_type: "butt".into(), picks: [("groove".to_owned(), vec![pick])].into_iter().collect(), ..WeldSettings::default() };
    let named = follow_picks(&s, &parts(&before)).unwrap();
    for (long, x) in [(60.0, 30.0), (80.0, 50.0), (60.1, 30.1)] {
        let after = evaluated(tee(-4.0, long)).state();
        let (now, gone) = super::picks_to_edit(&named, &parts(&after));
        let p = now.picks["groove"][0].edge.unwrap();
        assert!(gone.is_empty() && (p[0] - x).abs() < 1e-6 && (p[2] - 8.0).abs() < 1e-6, "{long}: {p:?} {gone:?}");
    }
    // a rathole through the web's foot: a pick on each piece of the edge
    let foot = follow_picks(&foot_fillet(&before), &parts(&before)).unwrap();
    let cut = tee_cut(2, [-5.0, -5.0, 7.0], [10.0, 10.0, 9.0]);
    let (now, gone) = super::picks_to_edit(&foot, &parts(&cut));
    let sides: Vec<bool> = now.picks["line"].iter().map(|p| p.edge.unwrap()[1] > 0.0).collect();
    assert!(gone.is_empty() && sides.len() == 2 && sides[0] != sides[1], "{now:?} {gone:?}");
    let mut off = s.clone();
    off.picks.get_mut("groove").unwrap()[0].edge = Some([30.0, 5.0, 4.0]);
    let (now, gone) = super::picks_to_edit(&off, &parts(&before));
    assert_eq!((&now, &gone), (&off, &off.picks["groove"]));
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
            review: None,
            tests: Vec::new(),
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

/// W99: a part a weld finds by contact names the left out feature that makes it (the web's box) or
/// shapes it (a slot cut in the plate, which stays); a part no left out feature made names none.
#[test]
fn a_contact_part_names_the_left_out_feature_that_makes_or_shapes_it() {
    let mut features = tee(-4.0, 60.0);
    // a slot right across the plate's top, clear of the web
    let mut slot = boxed(3, [15.0, -21.0, 4.0], [4.0, 42.0, 6.0]);
    slot["operation"] = json!("cut");
    slot["participants"] = json!([part(&evaluated(tee(-4.0, 60.0)).state(), 1).name]);
    features.push(slot);
    let whole = evaluated(features.clone()).state();
    for (off, by, contact, other) in [(1, "Box2", 2, 1), (2, "Box3", 1, 2)] {
        let mut features = features.clone();
        features[off]["suppressed"] = json!(true);
        let (doc, now) = design(features, None, Vec::new());
        let why = super::left_out_contact(&doc, &now, [part(&whole, contact)]);
        assert!(why.as_ref().is_some_and(|w| w.contains(by) && w.contains("suppressed")), "{why:?}");
        assert_eq!(super::left_out_contact(&doc, &now, [part(&whole, other)]), None);
    }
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
        // (a face the plate has would be found on the plate, as one that `Gone` was joined into)
        line[0].name = Some("F9:+z".into());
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
    assert!(spot.from_edges.as_ref().is_some_and(|from| from.edges.is_empty() && from.at.is_some()), "{spot:?}");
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
fn a_butt_weld_round_two_tubes_whose_face_is_too_high_is_drawn_as_high_as_fits() {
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
    // a convex face 5 high over a 2 mm groove rises past half a circle: drawn 1 high and told
    // (AlexanderMech, 21 Dec). By hand: the ring 2 pi (48^2 - 40^2) = 4423.36 and the half circle of
    // radius 1 turned at 48 + 4 / (3 pi), 477.93
    let f = follow_weld(&butt(5.0), &parts(&st));
    assert_eq!(f.status, WeldStatus::Built);
    let weld = f.built.unwrap();
    let volume: f64 = weld.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum();
    assert!((volume - 4901.29).abs() < 0.5, "{volume}");
    let told: Vec<String> = weld.notices.iter().filter_map(crate::weld_build::WeldNotice::text).collect();
    assert!(told.iter().any(|t| t.contains("5.00 mm high does not fit") && t.contains("1.00 mm high")), "{told:?}");
}
