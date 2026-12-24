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
/// 4.4% (`Conics`), all but the last three by more than a millionth. `Circles angled` is the one that
/// no longer rebuilds to these ([`ANGLED`]).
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

/// The loft with an end angle on its circles. 0.69.0 turned the control points between the circles'
/// quarters with a normal of the wrong length. That is put right, so the loft rebuilds to another
/// shape.
const ANGLED: &str = "Circles angled";
/// `Circles angled` as rebuilt now (mm3), with `mid` at 30 mm and at 33 mm. Its circles lie off each
/// other's axes, so these have no closed form: they are this version's own answers.
const ANGLED_REBUILT: [f64; 2] = [208082.335, 245343.318];

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/lofts-through-curved-sections-0.69.0.sc")
}

/// The fixture opened, and what the check of its saved bodies said.
fn opened() -> (Session, String) {
    let mut s = crate::session();
    // With no window the open rebuilds first, and says in its reply what came out differently.
    let said = run(&mut s, "doc.open", json!({"path": fixture()}))["warnings"].to_string();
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

/// All but `Circles angled` rebuild to what 0.69.0 made, with nothing said of them and none kept as
/// a fixed saved body: a change to `mid` moves the lofts through it to what 0.69.0 makes of that
/// change, and so does the design saved and opened again. `Circles angled` came out differently: it
/// is kept as saved, whatever `mid` is, until `timeline.use_rebuilt` shows the rebuilt one, which
/// follows `mid`.
#[test]
fn lofts_saved_by_0_69_0_rebuild_as_they_were_and_follow_edits() {
    let (mut s, said) = opened();
    assert!(said.contains(&format!("{ANGLED} came out differently")), "{said}");
    assert_eq!(said.matches("came out differently").count(), 1, "no other body is named: {said}");
    let features = s.doc.features.len();
    for (body, saved, _) in SAVED {
        assert!(!measured(&s, &format!("{body} loft")), "{body}");
        close(size(&mut s, body), saved, body);
    }
    let reply = run(&mut s, "parameters.change", json!({"name": "mid", "expression": "33 mm"}));
    assert!(reply["warnings"].to_string().contains(&format!("{ANGLED} is kept as it was saved")), "{reply}");
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut again] {
        assert_eq!(s.doc.features.len(), features, "no other saved body was kept in its place");
        let kept: Vec<String> = s.kept_as_saved().into_iter().map(|k| k.body).collect();
        assert_eq!(kept, [ANGLED]);
        for (body, saved, changed) in SAVED {
            assert!(!measured(s, &format!("{body} loft")), "{body}");
            close(size(s, body), if body == ANGLED { saved } else { changed }, body);
        }

        let reply = run(s, "timeline.use_rebuilt", json!({"bodies": [ANGLED]}));
        assert_eq!(reply["bodies"], json!([ANGLED]), "{reply}");
        assert!(reply.get("failing").is_none() && s.kept_as_saved().is_empty(), "{reply}");
        let [at_30, at_33] = ANGLED_REBUILT;
        let got = size(s, ANGLED);
        assert!((got - at_33).abs() < 0.01, "rebuilt with the edit: {got}, not {at_33}");
        run(s, "parameters.change", json!({"name": "mid", "expression": "30 mm"}));
        let got = size(s, ANGLED);
        assert!((got - at_30).abs() < 0.01, "follows the next edit: {got}, not {at_30}");
        for (body, saved, _) in SAVED.into_iter().filter(|(body, ..)| *body != ANGLED) {
            close(size(s, body), saved, body);
        }
    }
}

/// A design inserted into another and a copy of it keep the spacing too. An insert keeps no saved
/// body, so both copies of `Circles angled` have its new shape. Its circles lie off each other's
/// axes and there is no closed form to compare with: this checks only that the two copies agree with
/// each other and with the body rebuilt in the design itself.
#[test]
fn a_loft_saved_by_0_69_0_keeps_its_shape_inserted_and_copied() {
    let (mut own, _) = opened();
    run(&mut own, "timeline.use_rebuilt", json!({"bodies": [ANGLED]}));
    let rebuilt = size(&mut own, ANGLED);
    let mut s = crate::session();
    let part = run(&mut s, "component.insert_design", json!({"path": fixture(), "name": "Part"}))["component"].clone();
    run(&mut s, "component.paste_new", json!({"component": part, "translate": [500, 0, 0]}));
    let state = s.world_state().unwrap();
    let mut volumes: Vec<f64> = state.bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).unwrap().volume).filter(|v| *v > 1.0).collect();
    volumes.sort_by(f64::total_cmp);
    let mut wanted: Vec<f64> = SAVED
        .iter()
        .filter(|(body, ..)| !body.contains("sheet"))
        .flat_map(|(body, saved, _)| [if *body == ANGLED { rebuilt } else { *saved }; 2])
        .collect();
    wanted.sort_by(f64::total_cmp);
    assert_eq!(volumes.len(), wanted.len(), "{volumes:?}");
    for (got, want) in volumes.into_iter().zip(wanted) {
        assert!((got - want).abs() < 1e-9 * want, "a copy: {got}, not {want}");
    }
}

/// The volume (mm3) and the wall's area (mm2) of the loft through `Round0`, `Round1`, `Round2` and
/// `High0`, 900 mm above the others, whose wall 0.69.0 ran through itself (#38194): it gave 503504935
/// mm3 and 3520154 mm2, where straight walls between the circles hold 906706 mm3. The wall made
/// in its place meets every height in a circle. Between two sections the circle's centre and radius
/// are cubics in a parameter that rises evenly with the height. Their slopes at an inner section are
/// the mean of the straight steps' on either side, each weighted by how far the other side's step
/// moves the farthest corner of the circle's square; at an end, one and a half times the step's less
/// half the next section's. (None of these steps is steep enough for the longer slopes that round a
/// narrow rim.) Simpson's rule up the wall, equal steps round it.
fn between_far_circles() -> (f64, f64) {
    // Each circle's centre along x, radius and height.
    let circles = [[0.0, 20.0, 0.0], [10.0, 30.0, 40.0], [-5.0, 12.0, 100.0], [0.0, 20.0, 1000.0_f64]];
    let gaps: Vec<f64> = circles.windows(2).map(|c| c[1][2] - c[0][2]).collect();
    let steps: Vec<[f64; 2]> = circles.windows(2).zip(&gaps).map(|(c, gap)| [0, 1].map(|k| (c[1][k] - c[0][k]) / gap)).collect();
    let corner = |[x, r]: [f64; 2]| (x + r).hypot(r).max((x - r).hypot(r));
    let mut slopes = vec![[0.0; 2]; 4];
    for i in [1, 2] {
        let (before, after) = (corner(steps[i - 1]), corner(steps[i]));
        assert!(before.max(after) < 1.0, "no longer slopes");
        slopes[i] = [0, 1].map(|k| (steps[i - 1][k] * after + steps[i][k] * before) / (before + after));
    }
    slopes[0] = [0, 1].map(|k| 1.5 * steps[0][k] - 0.5 * slopes[1][k]);
    slopes[3] = [0, 1].map(|k| 1.5 * steps[2][k] - 0.5 * slopes[2][k]);
    let (mut volume, mut area) = (0.0, 0.0);
    for i in 0..3 {
        for j in 0..=2000_u32 {
            let t = f64::from(j) / 2000.0;
            let weight = gaps[i] / 6000.0 * if j == 0 || j == 2000 { 1.0 } else { 2.0 + 2.0 * f64::from(j % 2) };
            let u = 1.0 - t;
            // The centre and the radius, and how they change with the height.
            let [(_, dx), (r, dr)] = [0, 1].map(|k| {
                let (p, q, a, b) = (circles[i][k], circles[i + 1][k], slopes[i][k], slopes[i + 1][k]);
                (
                    p * (1.0 + 2.0 * t) * u * u + q * t * t * (3.0 - 2.0 * t) + gaps[i] * t * u * (a * u - b * t),
                    (q - p) * 6.0 * t * u / gaps[i] + a * u * (1.0 - 3.0 * t) - b * t * (2.0 - 3.0 * t),
                )
            });
            let round: f64 = (0..256).map(|n| (dx * (std::f64::consts::TAU * f64::from(n) / 256.0).cos() + dr).hypot(1.0)).sum();
            volume += weight * std::f64::consts::PI * r * r;
            area += weight * r * round * std::f64::consts::TAU / 256.0;
        }
    }
    (volume, area)
}

/// An old loft keeps its spacing whatever a redefine changes: its ends, its sections or its rails.
/// The volumes (and the sheet's area) are what 0.69.0 makes of the same edits of this design; with
/// the new spacing they differ by up to 6.6%. The two through `High0` are not: 0.69.0's walls there
/// ran through themselves ([`between_far_circles`]). A section added and taken out again leaves the
/// loft as it was.
#[test]
fn a_loft_saved_by_0_69_0_keeps_its_spacing_through_every_edit() {
    let (mut s, _) = opened();
    let (circles, tangent) = (SAVED[0].1, SAVED[1].1);
    let (far, far_sheet) = between_far_circles();
    let edits: [(&str, &str, &[&str], Value, f64); 9] = [
        ("Circles", "solid.loft", &["Round0", "Round1", "Round2"], json!({}), circles),
        ("Circles", "solid.loft", &["Round0", "Round1", "Round2"], json!({"continuity": ["g1", "g2"]}), tangent),
        ("Circles", "solid.loft", &["Round0", "Round1", "Round2", "High0"], json!({"continuity": ["g0", "g0"]}), far),
        ("Circles", "solid.loft", &["Round0", "Round2"], json!({}), f64::NAN),
        ("Circles", "solid.loft", &["Round0", "Round1", "Round2"], json!({}), circles),
        ("Conics", "solid.loft", &["Conic0", "Conic1", "Arc2"], json!({}), 66326.65657961267),
        ("Circles sheet", "surface.loft", &["Round0", "Round1", "Round2", "High0"], json!({}), far_sheet),
        ("One rail", "solid.loft", &["Plain0", "Plain1", "Plain2"], json!({}), 206413.06375828607),
        ("Two rails", "solid.loft", &["Plain0", "Plain1", "Plain2"], json!({"rails": [{"sketch": "Left", "curves": ["s1"]}]}), 196757.06547354313),
    ];
    for (body, command, sections, extra, want) in edits {
        let loft = format!("{body} loft");
        let sections: Vec<Value> = sections.iter().map(|name| json!({"sketch": name})).collect();
        let mut params = json!({"sections": sections, "body_name": body, "name": loft});
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let reply = run(&mut s, "timeline.redefine", json!({"feature": loft, "command": command, "params": params}));
        assert!(!measured(&s, &loft) && reply.get("note").is_none(), "{reply}");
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
