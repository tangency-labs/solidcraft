//! How a loft's sections are spaced (#33625): a loft saved by 0.69.0 through arcs, ellipses or
//! conics keeps the spacing it was made with, so it rebuilds as it was and follows edits, and a new
//! loft (`measured_spacing`) has the same shape wherever it lies. How its ends above g0 leave circles
//! (`measured_ends`, #38055) is kept and marked the same way.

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

/// Whether the loft's ends above g0 leave circles at speeds measured on them (#38055).
fn round_ends(s: &Session, loft: &str) -> bool {
    match s.doc.find_feature(loft).unwrap().kind {
        FeatureKind::Loft { measured_ends, .. } | FeatureKind::SurfaceLoft { measured_ends, .. } => measured_ends,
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
        assert!(!round_ends(&s, &format!("{body} loft")), "{body}");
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

/// An old loft keeps its spacing whatever a redefine changes: its ends, its sections or its rails.
/// The volumes (and the sheet's area) are what 0.69.0 makes of the same edits of this design; with
/// the new spacing they differ by up to 6.6%. A section added and taken out again leaves the loft
/// as it was.
#[test]
fn a_loft_saved_by_0_69_0_keeps_its_spacing_through_every_edit() {
    let (mut s, _) = opened();
    let (circles, tangent) = (SAVED[0].1, SAVED[1].1);
    let edits: [(&str, &str, &[&str], Value, f64); 9] = [
        ("Circles", "solid.loft", &["Round0", "Round1", "Round2"], json!({}), circles),
        ("Circles", "solid.loft", &["Round0", "Round1", "Round2"], json!({"continuity": ["g1", "g2"]}), tangent),
        ("Circles", "solid.loft", &["Round0", "Round1", "Round2", "High0"], json!({"continuity": ["g0", "g0"]}), 503504935.3945171),
        ("Circles", "solid.loft", &["Round0", "Round2"], json!({}), f64::NAN),
        ("Circles", "solid.loft", &["Round0", "Round1", "Round2"], json!({}), circles),
        ("Conics", "solid.loft", &["Conic0", "Conic1", "Arc2"], json!({}), 66326.65657961267),
        ("Circles sheet", "surface.loft", &["Round0", "Round1", "Round2", "High0"], json!({}), 3520154.4999438142),
        ("One rail", "solid.loft", &["Plain0", "Plain1", "Plain2"], json!({}), 206413.06375828607),
        ("Two rails", "solid.loft", &["Plain0", "Plain1", "Plain2"], json!({"rails": [{"sketch": "Left", "curves": ["s1"]}]}), 196757.06547354313),
    ];
    for (body, command, sections, extra, want) in edits {
        let loft = format!("{body} loft");
        let sections: Vec<Value> = sections.iter().map(|name| json!({"sketch": name})).collect();
        let mut params = json!({"sections": sections, "body_name": body, "name": loft});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let reply = run(&mut s, "timeline.redefine", json!({"feature": loft, "command": command, "params": params}));
        assert!(!measured(&s, &loft) && !round_ends(&s, &loft) && reply.get("note").is_none(), "{reply}");
        // Two sections alone have no spacing: that step is only passed through.
        if want.is_finite() {
            close(size(&mut s, body), want, &format!("{body} through {} sections", sections.len()));
        }
    }

    // timeline.edit keeps it too, and a loft made again from the same sections is a new one.
    run(&mut s, "timeline.edit", json!({"feature": "Circles loft", "set": {"continuity": ["g1", "g2"]}}));
    assert!(!measured(&s, "Circles loft"));
    close(size(&mut s, "Circles"), tangent, "edited");
    let sections: Vec<Value> = (0..3).map(|i| json!({"sketch": format!("Round{i}")})).collect();
    run(&mut s, "solid.loft", json!({"sections": sections, "body_name": "Fresh", "name": "Fresh loft"}));
    assert!(measured(&s, "Fresh loft"));
    let fresh = size(&mut s, "Fresh");
    assert!((fresh - circles).abs() > 1e-4 * circles, "not 0.69.0's: {fresh}, {circles}");
}

/// The edit dialog's arrows at an old loft's ends, asked for with the parameters of its redefine,
/// are those of the loft as it stays spaced, not of a new one.
#[test]
fn the_handles_of_an_old_loft_being_edited_are_its_own() {
    let (s, _) = opened();
    let params = json!({"sections": [{"sketch": "Round0"}, {"sketch": "Round1"}, {"sketch": "Round2"}]});
    let ends = |h: solidcraft_doc::LoftHandles| serde_json::to_value(h).unwrap()["ends"].clone();
    let stored = ends(s.loft_handles_of("Circles loft").unwrap());
    let edited = ends(s.loft_handles_editing(Some("Circles loft"), "solid.loft", &params, None).unwrap());
    assert_eq!(edited, stored);
    assert_ne!(ends(s.loft_handles("solid.loft", &params).unwrap()), stored, "a new loft's leave elsewhere");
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

/// A surface loft with a connector through arcs drawn in 3D sketches (#34055) is spaced as the loft
/// without one: a new one has the same shape moved by (300, -200, 1000), and one that was saved
/// with the old spacing keeps that, whose shape depends on where the loft lies (the middle arc is
/// a half circle, the others quarters, so their control points weigh differently).
#[test]
fn a_connector_between_3d_sketch_arcs_keeps_the_loft_s_spacing() {
    fn unmarked(v: &mut Value) -> usize {
        match v {
            Value::Object(o) => usize::from(o.remove("measured_spacing").is_some()) + o.values_mut().map(unmarked).sum::<usize>(),
            Value::Array(a) => a.iter_mut().map(unmarked).sum(),
            _ => 0,
        }
    }
    let mut s = crate::session();
    for (n, [x, y, z]) in [("Near", [0.0, 0.0, 0.0]), ("Far", [300.0, -200.0, 1000.0])] {
        let (mut sections, mut points) = (vec![], vec![]);
        for (i, (dx, dz, r, end)) in
            [(0.0, 0.0, 20.0, (0.0, 1.0)), (10.0, 40.0, 30.0, (-1.0, 0.0)), (-5.0, 100.0, 12.0, (0.0, 1.0))].into_iter().enumerate()
        {
            let at = |a: f64, b: f64| json!([x + dx + a * r, y + b * r, z + dz]);
            let name = format!("{n}{i}");
            run(&mut s, "sketch.create3d", json!({"name": name}));
            let arc =
                run(&mut s, "sketch.arc3d", json!({"start": at(1.0, 0.0), "through": at(0.6, 0.8), "end": at(end.0, end.1)}))["curves"][0].clone();
            run(&mut s, "sketch.finish", json!({}));
            sections.push(json!({"sketch": name, "curves": [arc]}));
            points.push(json!({"curve": arc, "at": 0.5}));
        }
        run(&mut s, "surface.loft", json!({"sections": sections, "connectors": [points], "body_name": n, "name": format!("{n} loft")}));
        assert!(measured(&s, &format!("{n} loft")));
    }
    let (near, far) = (size(&mut s, "Near"), size(&mut s, "Far"));
    assert!((near - far).abs() < 1e-9 * near, "{near} near, {far} far");
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert_eq!(unmarked(&mut saved), 2);
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let (near, far) = (size(&mut old, "Near"), size(&mut old, "Far"));
    assert!((near - far).abs() > 1e-5 * near, "{near} near, {far} far");
}

/// Circles of radius 2 (z = 0) and 4.5 (z = 3) about one axis, lofted with ends above g0 (#38055):
/// a new loft is round. Every point leaves at the speed c = √(2.5² + 3²) = √15.25, and with S(t)
/// the Hermite interpolant from 0 to 1 with no slope at an end above g0, the wall is
/// r = 2 + 2.5 S, z = c (t − S) + 3 S turned about the axis. Its volume is
///
/// π ∫ r² dz = π ((3 − c) ∫ r² dS + c ∫ r² dt), ∫ r² dS = (4.5³ − 2³) / 7.5 = 133/12:
///
/// - g1 at both ends, S = 3t² − 2t³ and ∫ r² dt = 4 + 5 + 6.25 · 13/35: π (133/4 + 5c/21) =
///   107.378982 mm³;
/// - g1 at the first alone, S = t² and ∫ r² dt = 4 + 10/3 + 6.25/5: π (133/4 − 5c/2);
/// - g1 at the last alone, S = 2t − t² and ∫ r² dt = 4 + 20/3 + 6.25 · 8/15: π (133/4 + 35c/12);
/// - g2 at both, S the cubic spline with its knots at 1/3 and 2/3 and ∫ S = 1/2,
///   ∫ S² = 1021/2520: π (133/4 + 905c/2016).
///
/// The sheet with g1 at both ends has the area 2π ∫ r √(r'² + z'²) dt = 83.113701 mm², by
/// Simpson's rule on 20000 steps.
///
/// A loft saved without `measured_ends`, as 0.69.0 and 0.70.0 save it, keeps the shape they gave
/// it, 107.528526 mm³ with a crease at each quarter, saved and opened again and through an edit
/// of its ends and back; one made again from the same sections is round.
#[test]
fn a_new_loft_between_coaxial_circles_is_round_and_a_saved_one_stays_as_it_was() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    for (name, z, r) in [("Low", 0, 2.0), ("High", 3, 4.5)] {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": name}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let params = |body: &str, ends: [&str; 2]| json!({"sections": [{"sketch": "Low"}, {"sketch": "High"}], "continuity": ends, "body_name": body, "name": format!("{body} loft")});
    // (the bodies lie in one place, so none joins another)
    let solid = |body: &str, ends: [&str; 2]| {
        let mut p = params(body, ends);
        p["operation"] = json!("new");
        p
    };
    let near = |got: f64, want: f64, what: &str| assert!((got - want).abs() < 1e-6 * want, "{what}: {got} for {want}");
    let c = 15.25_f64.sqrt();
    for (body, ends, share) in [
        ("Both", ["g1", "g1"], 5.0 / 21.0),
        ("First", ["g1", "g0"], -2.5),
        ("Last", ["g0", "g1"], 35.0 / 12.0),
        ("Bent", ["g2", "g2"], 905.0 / 2016.0),
    ] {
        run(&mut s, "solid.loft", solid(body, ends));
        assert!(round_ends(&s, &format!("{body} loft")), "{body}");
        near(size(&mut s, body), PI * (33.25 + c * share), body);
    }
    run(&mut s, "surface.loft", params("Sheet", ["g1", "g1"]));
    assert!(round_ends(&s, "Sheet loft"));
    let sheet = size(&mut s, "Sheet");
    assert!((sheet - 83.113_701).abs() < 1e-3, "the sheet: {sheet}");

    // As the releases saved it: the field taken out.
    let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    let unmarked = saved["features"].as_array_mut().unwrap().iter_mut().filter_map(Value::as_object_mut).filter_map(|f| f.remove("measured_ends"));
    assert_eq!(unmarked.count(), 5);
    let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
    let was = |s: &mut Session, what: &str| {
        assert!(!round_ends(s, "Both loft"), "{what}");
        let got = size(s, "Both");
        assert!((got - 107.528_526).abs() < 1e-4, "{what}: {got}");
    };
    was(&mut old, "opened");
    // (its creased wall has about 0.28 mm² more, by quadrature)
    let sheet = size(&mut old, "Sheet");
    assert!(sheet - 83.113_701 > 0.1, "the sheet keeps its shape too: {sheet}");
    let mut again = Session::new(solidcraft_doc::Document::from_json(&old.doc.to_json()).unwrap());
    was(&mut again, "saved again");
    for ends in [["g2", "g1"], ["g1", "g1"]] {
        run(&mut again, "timeline.redefine", json!({"feature": "Both loft", "command": "solid.loft", "params": solid("Both", ends)}));
    }
    was(&mut again, "edited and back");
    run(&mut again, "solid.loft", solid("Anew", ["g1", "g1"]));
    near(size(&mut again, "Anew"), PI * (33.25 + c * 5.0 / 21.0), "made again");
}
