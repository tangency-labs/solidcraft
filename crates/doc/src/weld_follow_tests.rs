//! Welds following their parts by the names of their picks (T80): separate parts made by features,
//! changed, and evaluated again; the weld saved and read back between.

use serde_json::{Value, json};

use super::{WeldStatus, follow_picks, follow_weld};
use crate::weld::{WeldPick, WeldRecord, WeldSettings};
use crate::weld_motion_tests::{UP, face_at};
use crate::{Model, ModelBody, ModelState};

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
    WeldPick { point: None, edge: None, face: Some(p), body: Some(part.name.clone()), index: Some(index), name: None }
}

/// `s` saved as a weld and read back.
fn saved(s: WeldSettings) -> WeldSettings {
    let record = WeldRecord { id: 1, number: 1, label: None, settings: s, symbol: None };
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

#[test]
fn a_spot_that_no_longer_fits_names_the_size_that_fits() {
    // two 40 mm sheets, the upper one `upper` long from x = -20; a 5 mm spot at x = 15
    let sheets = |upper: f64| evaluated(vec![boxed(1, [-20.0, -20.0, 0.0], [40.0, 40.0, 1.5]), boxed(2, [-20.0, -20.0, 1.5], [upper, 40.0, 1.0])]);
    let spot = |st: &ModelState| {
        let (lower, top) = (part(st, 1), part(st, 2));
        let (p, under) = ([15.0, 0.0, 2.5], [0.0, 0.0, 0.0]);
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

    // the upper sheet cut back to end 1.5 mm past the spot: its names are found, a 3 mm spot fits
    let after = sheets(36.5).state();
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
