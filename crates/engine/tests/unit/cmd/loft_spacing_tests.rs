//! How a loft's sections are spaced (#33625): a loft saved by 0.69.0 through arcs, ellipses or
//! conics keeps the spacing it was made with, so it rebuilds as it was and follows edits, and a new
//! loft (`measured_spacing`) has the same shape wherever it lies.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use solidcraft_doc::FeatureKind;

use crate::Session;

fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// `lofts-through-curved-sections-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: fifteen
/// lofts, each through three sections of its own kind. Its circles `Round0`, `Round1` and `Round2`
/// lie off each other's axes, and the middle one's radius is the parameter `mid`, 30 mm. For each
/// loft: its body, its volume (mm3; a sheet's area, mm2) as 0.69.0 measured it, and what 0.69.0 made
/// of the same design with `mid` at 33 mm. The walls between the sections have no closed form, so
/// that release's own answers are what its designs must keep. The other spacing moves these by up to
/// 4.4% (`Conics`), all but the last three by more than a millionth.
const SAVED: [(&str, f64, f64); 15] = [
    ("Circles", 206394.97884728725, 243272.26463487797),
    ("Circles tangent", 158281.74783142027, 180177.55089240902),
    ("Circles angled", 208233.74892100235, 245604.84851712632),
    ("Circles sheet", 16724.067153359636, 18387.32576473211),
    ("Circles sheet tangent", 15239.720765163593, 16587.417562506394),
    ("Circles high", 206039.16531815796, 206039.16531815796),
    ("Ellipses", 146593.73078434326, 146593.73078434326),
    ("Arcs", 74697.41237460035, 74697.41237460035),
    ("Arcs sheet", 12046.69379952811, 12046.69379952811),
    ("Conics", 62341.523865980824, 62341.523865980824),
    ("Conics tangent", 54009.39406868949, 54009.39406868949),
    ("Rings", 176588.91933205526, 176588.91933205526),
    ("One rail", 196757.06547354316, 196757.06547354316),
    ("Two rails", 196757.06547354313, 196757.06547354313),
    ("Centerline", 205931.28272932893, 205931.28272932893),
];

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/lofts-through-curved-sections-0.69.0.sc")
}

/// The fixture opened, and what the check of its saved bodies said.
fn opened() -> (Session, String) {
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": fixture()}));
    let said = s.settle_recheck(true).join(" ");
    (s, said)
}

/// A solid's volume, or a sheet's area.
fn size(s: &mut Session, body: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({"bodies": [body]}))["bodies"][0].clone();
    m["volume_mm3"].as_f64().filter(|v| *v > 0.0).or_else(|| m["area_mm2"].as_f64()).unwrap()
}

fn measured(s: &Session, loft: &str) -> bool {
    match s.doc.find_feature(loft).unwrap().kind {
        FeatureKind::Loft { measured_spacing, .. } | FeatureKind::SurfaceLoft { measured_spacing, .. } => measured_spacing,
        _ => panic!("{loft} is a loft"),
    }
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-9 * want, "{what}: {got}, 0.69.0 made {want}");
}

/// Every one of them rebuilds to what 0.69.0 made, with nothing said of it and nothing kept as a
/// fixed saved body: a change to `mid` moves the lofts through it to what 0.69.0 makes of that
/// change, and so does the design saved and opened again.
#[test]
fn lofts_saved_by_0_69_0_rebuild_as_they_were_and_follow_edits() {
    let (mut s, said) = opened();
    assert!(!said.contains("differently"), "{said}");
    let features = s.doc.features.len();
    for (body, saved, _) in SAVED {
        assert!(!measured(&s, &format!("{body} loft")), "{body}");
        close(size(&mut s, body), saved, body);
    }
    run(&mut s, "parameters.change", json!({"name": "mid", "expression": "33 mm"}));
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut again] {
        assert_eq!(s.doc.features.len(), features, "no saved body was kept in its place");
        for (body, _, changed) in SAVED {
            assert!(!measured(s, &format!("{body} loft")), "{body}");
            close(size(s, body), changed, body);
        }
    }
}

/// A design inserted into another and a copy of it keep the spacing too.
#[test]
fn a_loft_saved_by_0_69_0_keeps_its_shape_inserted_and_copied() {
    let mut s = crate::session();
    let part = run(&mut s, "component.insert_design", json!({"path": fixture(), "name": "Part"}))["component"].clone();
    run(&mut s, "component.paste_new", json!({"component": part, "translate": [500, 0, 0]}));
    let state = s.world_state().unwrap();
    let mut volumes: Vec<f64> = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).filter(|v| *v > 1.0).collect();
    volumes.sort_by(f64::total_cmp);
    let mut wanted: Vec<f64> = SAVED.iter().filter(|(body, ..)| !body.contains("sheet")).flat_map(|(_, saved, _)| [*saved; 2]).collect();
    wanted.sort_by(f64::total_cmp);
    assert_eq!(volumes.len(), wanted.len(), "{volumes:?}");
    for (got, want) in volumes.into_iter().zip(wanted) {
        close(got, want, "a copy");
    }
}

/// An edit of the loft itself that leaves its sections as they were keeps the spacing, whatever
/// else it changes; other sections make it anew, as a new loft is, and the edit says so.
#[test]
fn a_loft_saved_by_0_69_0_is_spaced_anew_only_with_other_sections() {
    let (mut s, _) = opened();
    let sections = |order: [usize; 3]| json!(order.map(|i| json!({"sketch": format!("Round{i}")})));
    let redefine = |s: &mut Session, sections: Value, extra: Value| {
        let mut params = json!({"sections": sections, "body_name": "Circles", "name": "Circles loft"});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(s, "timeline.redefine", json!({"feature": "Circles loft", "command": "solid.loft", "params": params}))
    };
    let (_, plain, _) = SAVED[0];
    let (_, tangent, _) = SAVED[1];
    let same = redefine(&mut s, sections([0, 1, 2]), json!({}));
    assert!(!measured(&s, "Circles loft") && same.get("note").is_none(), "{same}");
    close(size(&mut s, "Circles"), plain, "the same loft again");
    // Its ends changed to those of `Circles tangent`: the loft 0.69.0 makes with them.
    let ends = redefine(&mut s, sections([0, 1, 2]), json!({"continuity": ["g1", "g2"]}));
    assert!(!measured(&s, "Circles loft") && ends.get("note").is_none(), "{ends}");
    close(size(&mut s, "Circles"), tangent, "with other ends");

    let free = json!({"continuity": ["g0", "g0"]});
    let moved = redefine(&mut s, json!([{"sketch": "Round0"}, {"sketch": "Round1"}, {"sketch": "Round2"}, {"sketch": "High0"}]), free.clone());
    assert!(measured(&s, "Circles loft"), "other sections make it anew");
    assert!(moved["note"].as_str().is_some_and(|n| n.contains("older version")), "{moved}");
    let back = redefine(&mut s, sections([0, 1, 2]), free);
    assert!(measured(&s, "Circles loft") && back.get("note").is_none(), "and it stays so: {back}");
    run(&mut s, "solid.loft", json!({"sections": sections([0, 1, 2]), "body_name": "Fresh", "name": "Fresh loft"}));
    let (anew, fresh) = (size(&mut s, "Circles"), size(&mut s, "Fresh"));
    assert!((anew - fresh).abs() < 1e-9 * fresh, "as a new loft: {anew}, {fresh}");
    assert!((fresh - plain).abs() > 1e-4 * plain, "which is not 0.69.0's: {fresh}, {plain}");
}

/// A new loft is marked, saved so, and has one shape wherever it lies: circles of radius 20, 30 and
/// 12 at z = 0, 40 and 100, and the same moved by (300, -200, 1000).
#[test]
fn a_new_loft_has_the_same_shape_wherever_it_lies() {
    let mut s = crate::session();
    for (n, [x, y, z]) in [("Near", [0.0, 0.0, 0.0]), ("Far", [300.0, -200.0, 1000.0])] {
        for (i, (dx, dz, r)) in [(0.0, 0.0, 20.0), (10.0, 40.0, 30.0), (-5.0, 100.0, 12.0)].into_iter().enumerate() {
            let plane = json!({"origin": [x + dx, y, z + dz], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
            run(&mut s, "sketch.create", json!({"name": format!("{n}{i}"), "plane": plane}));
            run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
            run(&mut s, "sketch.finish", json!({}));
        }
        let sections: Vec<Value> = (0..3).map(|i| json!({"sketch": format!("{n}{i}")})).collect();
        run(&mut s, "solid.loft", json!({"sections": sections, "body_name": n, "name": format!("{n} loft")}));
        run(&mut s, "surface.loft", json!({"sections": sections, "body_name": format!("{n} sheet"), "name": format!("{n} sheet loft")}));
    }
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut again] {
        for kind in ["", " sheet"] {
            assert!(measured(s, &format!("Near{kind} loft")), "saved with its mark");
            let (near, far) = (size(s, &format!("Near{kind}")), size(s, &format!("Far{kind}")));
            assert!((near - far).abs() < 1e-9 * near, "{near} near, {far} far");
        }
    }
}

/// `loft-rounded-and-copied-0.69.0.sc`, from the same release, is `Circles` with a round of 3 mm on
/// its foot's rim, a mirror of it and a pattern's copy of its loft, and a configuration `Wide` with
/// `mid` at 33 mm. All three rebuild to 0.69.0's volumes, and `Wide` to those it makes of that row.
#[test]
fn a_loft_saved_by_0_69_0_keeps_its_shape_rounded_mirrored_patterned_and_configured() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/loft-rounded-and-copied-0.69.0.sc");
    let mut s = crate::session();
    run(&mut s, "doc.open", json!({"path": path}));
    let said = s.settle_recheck(true).join(" ");
    assert!(!said.contains("differently"), "{said}");
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut again] {
        for (body, volume) in [("Circles", 206289.141063367), ("Circles (2)", SAVED[0].1), ("Copy 1", SAVED[0].1)] {
            close(size(s, body), volume, body);
        }
        run(s, "config.activate", json!({"row": "Wide"}));
        for (body, volume) in [("Circles", 243192.8747731876), ("Circles (2)", SAVED[0].2), ("Copy 1", SAVED[0].2)] {
            close(size(s, body), volume, body);
        }
    }
}
