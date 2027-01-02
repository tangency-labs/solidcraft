//! How a loft's sections are spaced (#33625): a loft saved by 0.69.0 through arcs, ellipses or
//! conics keeps the spacing it was made with, so it rebuilds as it was and follows edits, and a new
//! loft (`measured_spacing`) has the same shape wherever it lies. How its ends above g0 leave circles
//! (`measured_ends`, #38055) is kept and marked the same way.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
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
        assert!(!round_ends(&s, &format!("{body} loft")), "{body}");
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
    let corner = |[x, r]: [f64; 2]| (x + r).det_hypot(r).max((x - r).det_hypot(r));
    let mut slopes = [[0.0; 2]; 4];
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
            let round: f64 = (0..256).map(|n| (dx * (std::f64::consts::TAU * f64::from(n) / 256.0).det_cos() + dr).det_hypot(1.0)).sum();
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

/// A section's height and its points: three are an arc through them, two a line.
type Section = (f64, &'static [[f64; 2]]);

/// Lofts `body` through `sections`: as a solid, each arc closed by its chord, or as a sheet.
fn through_arcs(s: &mut Session, body: &str, sections: &[Section], solid: bool) {
    let mut picked = vec![];
    for (i, (z, points)) in sections.iter().enumerate() {
        let name = format!("{body} {i}");
        run(s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        match points {
            [start, through, end] => {
                run(s, "sketch.arc.three_point", json!({"start": start, "through": through, "end": end, "id": "wall"}));
                if solid {
                    run(s, "sketch.line", json!({"points": [end, start]}));
                }
            }
            line => drop(run(s, "sketch.line", json!({"points": line, "ids": ["wall"]}))),
        }
        run(s, "sketch.finish", json!({}));
        picked.push(if solid { json!({"sketch": name}) } else { json!({"sketch": name, "curves": ["wall"]}) });
    }
    let command = if solid { "solid.loft" } else { "surface.loft" };
    run(s, command, json!({"sections": picked, "body_name": body, "name": format!("{body} loft")}));
}

/// Two solids whose walls the new spacing was said to leave gaping at an edge, by 0.026 mm and
/// 0.0012 mm: the distance to the shallow wall beside the edge was taken to the wrong stretch of
/// it. The edge is on the wall, so a new loft has the new spacing here as everywhere, and one
/// saved by 0.69.0 stays what that release made (the last number, its own volume in mm3).
///
/// The new volumes (mm3) are worked out apart from the kernel. A wall is the polynomial through
/// the sections' homogeneous curves, of degree 3 for four sections and 2 for three; the parameter
/// of a section is the mean, over the points on the curves at their Greville abscissae and half
/// way between, of the share of the chord length up to it: 0.235113738 and 0.519332730 for
/// `Gaping`, 0.580685706 for `Sharp`. The volume is then `∬ z (x_u y_v - x_v y_u) du dv` over the
/// walls and the last section's area times its height, by Gauss's rule. With the parameters by the
/// homogeneous control points instead (0.248596861 and 0.530514895; 0.571755444) the same sum
/// gives what 0.69.0 made, to 1e-12 of it.
///
/// Cut at 69 heights the walls of `Gaping` never cross. Those of `Sharp` meet at a shallow angle,
/// and over a short stretch beside the edges cross by up to 0.009 mm, by 0.003 mm with the old
/// spacing.
#[test]
fn a_loft_whose_walls_only_seemed_to_gape_has_the_new_spacing() {
    let lofts: [(&str, &[Section], f64, f64); 2] = [
        (
            "Gaping",
            &[
                (0.0, &[[23.95, -37.81], [32.28, -8.06], [23.95, 21.69]]),
                (0.32, &[[28.89, -11.91], [34.7, -4.67], [28.89, 2.57]]),
                (0.99, &[[17.14, -2.69], [19.54, 5.3], [17.14, 13.29]]),
                (2.61, &[[37.88, -21.44], [54.15, -3.28], [37.88, 14.88]]),
            ],
            290.784609137388,
            290.15148666096314,
        ),
        (
            "Sharp",
            &[
                (0.0, &[[482.4, -6.7], [512.0, -0.9], [482.4, 5.0]]),
                (10.0, &[[514.8, -5.6], [515.3, -1.6], [514.8, 2.4]]),
                (20.0, &[[495.8, -3.7], [510.7, -0.5], [495.8, 2.7]]),
            ],
            2016.324291617132,
            2057.489316998236,
        ),
    ];
    let mut s = crate::session();
    for (body, sections, ..) in &lofts {
        through_arcs(&mut s, body, sections, true);
    }
    let mut old = serde_json::from_str::<Value>(&s.doc.to_json()).unwrap();
    old_spacing(&mut old);
    let mut old = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    for (body, _, new, before) in lofts {
        for (s, want, spaced_anew) in [(&mut s, new, true), (&mut old, before, false)] {
            assert_eq!(measured(s, &format!("{body} loft")), spaced_anew, "{body}");
            let got = size(s, body);
            assert!((got - want).abs() < 1e-9 * want, "{body}, new spacing {spaced_anew}: {got} against {want}");
            let check = solidcraft_kernel::validity(&s.world_state().unwrap().body(body).unwrap().body);
            assert!(check.ok(), "{body}: {check:?}");
        }
    }
}

/// Lofts 0.69.0 builds, whose sections spaced by points on them give no valid body: `Kinked` has a
/// kink, `Inside out` has no volume (which no check said), and the skin of `Sheet` gets a weight
/// that is not positive. Each is then made with the spacing of before #33625, so it is what 0.69.0
/// made: its volume (mm3; the sheet's area, mm2) is that release's own, as the walls have no
/// closed form. `Kinked` and `Inside out` go through circles.
#[test]
fn a_loft_the_new_spacing_cannot_make_is_made_with_the_old_one() {
    let lofts: [(&str, &[Section], f64); 1] = [(
        "Sheet",
        &[
            (0.0, &[[499.0, -7.0], [499.0, 5.0]]),
            (10.0, &[[501.0, 0.0], [501.0, 2.0]]),
            (15.0, &[[497.0, -10.0], [497.0, 17.0]]),
            (16.0, &[[488.0, -6.0], [518.0, -1.0], [488.0, 4.0]]),
            (20.0, &[[444.0, -84.0], [599.0, -1.0], [444.0, 81.0]]),
        ],
        59092.05252133777,
    )];
    let mut s = crate::session();
    for (body, sections, _) in &lofts {
        through_arcs(&mut s, body, sections, false);
    }
    type Circle = (f64, [f64; 2], f64);
    let rounds: [(&str, [Circle; 4], f64); 2] = [
        ("Kinked", [(0.0, [0.0, 0.0], 18.0), (12.5, [0.0, 0.0], 7.4), (22.4, [0.0, 0.0], 4.3), (23.5, [0.0, 0.0], 12.7)], 7346.008483689958),
        (
            "Inside out",
            [(0.0, [-3.07, 1.73], 34.61), (1.47, [-3.61, -6.35], 13.88), (11.22, [3.49, 5.44], 1.36), (35.17, [1.92, -5.57], 44.84)],
            36743.49052508235,
        ),
    ];
    for (body, sections, _) in &rounds {
        let mut picked = vec![];
        for (i, (z, center, radius)) in sections.iter().enumerate() {
            let name = format!("{body} {i}");
            run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
            run(&mut s, "sketch.circle.center", json!({"center": center, "radius": radius}));
            run(&mut s, "sketch.finish", json!({}));
            picked.push(json!({"sketch": name}));
        }
        run(&mut s, "solid.loft", json!({"sections": picked, "body_name": body, "name": format!("{body} loft")}));
    }
    let made: Vec<(&str, f64)> =
        lofts.iter().map(|(body, _, made)| (*body, *made)).chain(rounds.iter().map(|(body, _, made)| (*body, *made))).collect();
    let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    for s in [&mut s, &mut again] {
        for &(body, made) in &made {
            assert!(measured(s, &format!("{body} loft")), "{body} is a new loft");
            close(size(s, body), made, body);
            let check = solidcraft_kernel::validity(&s.world_state().unwrap().body(body).unwrap().body);
            assert!(check.ok(), "{body}: {check:?}");
        }
    }

    // One that an older version saved can be edited: the edit first makes it as a new loft.
    let mut old = serde_json::from_str::<Value>(&s.doc.to_json()).unwrap();
    old_spacing(&mut old);
    let mut old = Session::new(solidcraft_doc::Document::from_json(&old.to_string()).unwrap());
    let params = json!({"sections": (0..4).map(|i| json!({"sketch": format!("Kinked {i}")})).collect::<Vec<_>>(), "body_name": "Kinked"});
    assert!(!measured(&old, "Kinked loft"));
    run(&mut old, "timeline.redefine", json!({"feature": "Kinked loft", "command": "solid.loft", "params": params}));
    assert!(!measured(&old, "Kinked loft"));
    close(size(&mut old, "Kinked"), 7346.008483689958, "Kinked, edited");
}

/// Checks `body`, a loft whose wall is made again (#38194): it passes the kernel's check, and its
/// volume lies between two that its sections alone give. The two sizes of every slice of such a wall
/// lie between those of the section below and the section above, so each piece holds no less than its
/// height times the area (`area`) of the smaller sizes and no more than that of the larger.
/// `sections` are each a height and the two sizes.
#[track_caller]
fn made_between(s: &mut Session, body: &str, sections: &[(f64, [f64; 2])], area: impl Fn([f64; 2]) -> f64) {
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body(body).unwrap().body);
    assert!(check.ok(), "{body}: {check:?}");
    let piece = |pick: fn(f64, f64) -> f64| -> f64 {
        sections.windows(2).map(|p| (p[1].0 - p[0].0) * area([0, 1].map(|i| pick(p[0].1[i], p[1].1[i])))).sum()
    };
    let (least, most, got) = (piece(f64::min), piece(f64::max), size(s, body));
    assert!(least < got && got < most, "{body}: {got}, not between {least} and {most}");
}

/// The old spacing is taken only for a solid that has its sections. Through these circles and
/// ellipses (radii and heights in mm) neither gives one: the new one's has no volume, and what
/// 0.69.0 made measured 5615 mm3 and had the middle of no inner section inside it. The wall is
/// made again instead (#38194).
#[test]
fn a_solid_that_misses_its_sections_is_not_taken_instead() {
    let mut s = crate::session();
    let mut picked = vec![];
    let rounds = [(0.0, 5.8238812922744305, None), (9.04573768537426, 22.81042753129842, Some(11.193383637604589))].into_iter().chain([
        (20.640178521514237, 16.123903320988983, Some(7.468688451204455)),
        (24.689454516540565, 49.91066677196755, None),
        (26.618747174817408, 9.75027445186738, None),
    ]);
    let mut sizes = vec![];
    for (i, (z, major, minor)) in rounds.enumerate() {
        sizes.push((z, [major, minor.unwrap_or(major)]));
        let name = format!("Round{i}");
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        match minor {
            None => run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": major})),
            Some(minor) => run(&mut s, "sketch.ellipse", json!({"center": [0, 0], "major": [major, 0], "minor_radius": minor})),
        };
        run(&mut s, "sketch.finish", json!({}));
        picked.push(json!({"sketch": name}));
    }
    run(&mut s, "solid.loft", json!({"sections": picked, "body_name": "Pinched"}));
    made_between(&mut s, "Pinched", &sizes, |[a, b]| std::f64::consts::PI * a * b);
}

/// Nor is a solid taken whose walls pass through each other: between these three arcs closed by
/// their chords (heights in mm) 0.69.0 made one of 660.78 mm3 whose halves, cut at its middle
/// height, did not add up to it. The new spacing's walls cross too, so the wall is made again
/// (#46555). Leaning at the sketches, it turns inside out between about 2.3 and 7 mm, where the
/// chord's two ends change places, and is not taken either. Upright at every sketch it is right: a
/// slice's chord and its rise both lie between those of the arcs below and above, so the chord keeps
/// its direction and the arc its side of it. The halves of that body, cut at eight heights, add up to
/// it. Its 964.2092 mm3 is worked out apart from the kernel, over 400 slices whose control points and
/// weights are cubics between the sections'.
#[test]
fn a_solid_that_passes_through_itself_is_not_taken_instead() {
    let mut s = crate::session();
    let mut picked = vec![];
    let arcs = [
        (0.0, [[3.69, -0.57], [3.96, 1.7], [3.69, 3.97]]),
        (10.63, [[15.2, -7.37], [16.24, -3.6], [15.2, 0.17]]),
        (14.25, [[2.88, -45.92], [17.13, 2.1], [2.88, 50.12]]),
    ];
    for (i, (z, [start, through, end])) in arcs.into_iter().enumerate() {
        let name = format!("Arc{i}");
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.arc.three_point", json!({"start": start, "through": through, "end": end}));
        run(&mut s, "sketch.line", json!({"points": [end, start]}));
        run(&mut s, "sketch.finish", json!({}));
        picked.push(json!({"sketch": name}));
    }
    run(&mut s, "solid.loft", json!({"sections": picked, "body_name": "Crossed"}));
    // Each arc's half chord and its rise over the chord, and the segment of a circle they bound.
    let sizes = arcs.map(|(z, [start, through, end])| (z, [(end[1] - start[1]) / 2.0, through[0] - start[0]]));
    let segment = |[half, rise]: [f64; 2]| {
        let (radius, turn) = ((half * half + rise * rise) / (2.0 * rise), 4.0 * (rise / half).det_atan());
        radius * radius * (turn - turn.det_sin()) / 2.0
    };
    made_between(&mut s, "Crossed", &sizes, segment);
    let volume = size(&mut s, "Crossed");
    assert!((volume - 964.2092).abs() < 1e-3, "{volume}");
}

/// And where every wall passes through itself, none is taken: between these two triangles connectors
/// hold each corner (x, y) to (-3x, -y/3), and the second stays as it is up to the third sketch. However
/// the wall is spaced, each corner is the same share `t` of the way at a slice, so the slice is the
/// first triangle scaled by 1 - 4t in x and 1 - 4t/3 in y: between t = 1/4 and 3/4 only one of them is
/// below 0, and it is inside out. Without the connectors the corners pair another way, and it builds.
#[test]
fn a_loft_through_three_sketches_whose_every_wall_passes_through_itself_is_refused() {
    let mut s = crate::session();
    let (mut picked, mut corners) = (vec![], vec![vec![]; 3]);
    for (i, (z, x, y)) in [(0, 10, 9), (20, -30, -3), (40, -30, -3)].into_iter().enumerate() {
        let name = format!("Triangle{i}");
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        for (corner, [from, to]) in corners.iter_mut().zip([[[0, 0], [x, 0]], [[x, 0], [0, y]], [[0, y], [0, 0]]]) {
            let side = run(&mut s, "sketch.line", json!({"points": [from, to]}))["curves"][0].clone();
            corner.push(json!({"curve": side, "at": 0}));
        }
        run(&mut s, "sketch.finish", json!({}));
        picked.push(json!({"sketch": name}));
    }
    let held = s.execute("solid.loft", &json!({"sections": picked, "connectors": corners, "body_name": "Inverted"}));
    assert!(held.as_ref().is_err_and(|e| e.to_string().contains("loft walls cross")), "{held:?}");
}

/// Nor where the wall that passes through the others is nearly flat: through these five circles on
/// one axis (height and radius in mm), 0.69.0 made a wall whose profile crosses itself at radius 5.730,
/// height 16.344. It climbs by only about 0.025 mm in 1 mm there, so a level cut runs almost along
/// it. The kernel's check refuses the new spacing's, so the wall is made again (#38194).
#[test]
fn a_solid_that_passes_through_itself_in_a_nearly_flat_wall_is_not_taken_instead() {
    let mut s = crate::session();
    let mut picked = vec![];
    let rounds = [
        (0.0, 16.679454973799757),
        (0.8103700541571519, 20.10225646666727),
        (13.601828178352466, 12.850492807803498),
        (16.43892965753542, 4.9479790303660645),
        (16.988303056577603, 27.920669402267638),
    ];
    for (i, (z, radius)) in rounds.into_iter().enumerate() {
        let name = format!("Round{i}");
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        picked.push(json!({"sketch": name}));
    }
    run(&mut s, "solid.loft", json!({"sections": picked, "body_name": "Flat"}));
    made_between(&mut s, "Flat", &rounds.map(|(z, r)| (z, [r, r])), |[a, b]| std::f64::consts::PI * a * b);
}

/// However little they do: between these slots (height, middle, half the length of the straight
/// sides and the radius of the ends, mm), 0.69.0 made walls that turn back by 0.026 mm between the
/// second and the third, 1 mm apart, and an edge runs through a wall there. The kernel's check
/// refuses the new spacing's, so the wall is made again (#38194).
#[test]
fn a_solid_whose_walls_turn_back_a_little_is_not_taken_instead() {
    let mut s = crate::session();
    let mut picked = vec![];
    let slots = [
        (1000.0, [-0.1, -24.3], 12.6, 25.3),
        (1020.0, [-1.2, -1.7], 4.1, 2.6),
        (1021.0, [-40.0, 2.6], 4.6, 2.5),
        (1031.0, [1.8, 0.2], 5.0, 7.5),
        (1041.0, [-7.4, 0.1], 8.1, 5.0),
    ];
    for (i, (z, [x, y], half, radius)) in slots.into_iter().enumerate() {
        let name = format!("Slot{i}");
        let (left, right, below, above) = (x - half, x + half, y - radius, y + radius);
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [300, -200, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.line", json!({"points": [[left, below], [right, below]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [right, below], "through": [right + radius, y], "end": [right, above]}));
        run(&mut s, "sketch.line", json!({"points": [[right, above], [left, above]]}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [left, above], "through": [left - radius, y], "end": [left, below]}));
        run(&mut s, "sketch.finish", json!({}));
        picked.push(json!({"sketch": name}));
    }
    run(&mut s, "solid.loft", json!({"sections": picked, "body_name": "Folded"}));
    let slot = |[half, radius]: [f64; 2]| 4.0 * half * radius + std::f64::consts::PI * radius * radius;
    made_between(&mut s, "Folded", &slots.map(|(z, _, half, radius)| (z, [half, radius])), slot);
}

/// Nor for this funnel through circles of radius 58, 3 and 23 mm at 0, 5 and 33 mm. 0.70.0 to 0.80.0
/// made the new spacing's wall, 16204.82 mm3, which runs 0.30 mm below the first sketch; 0.69.0 made
/// 14889.29. The wall is made again instead (#46555), and its volume is worked out here: every slice
/// is a circle whose middle and radius are cubics between two sections, as is its height.
#[test]
fn a_funnel_that_runs_below_its_first_sketch_is_not_taken_instead() {
    let mut s = crate::session();
    let mut picked = vec![];
    let rounds = [(0.0, [3.0, 0.0, 58.0]), (5.0, [3.0, 2.0, 3.0]), (33.0, [2.0, -1.0, 23.0])];
    for (i, (z, [x, y, radius])) in rounds.into_iter().enumerate() {
        let name = format!("Round{i}");
        run(&mut s, "sketch.create", json!({"name": name, "plane": {"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        run(&mut s, "sketch.circle.center", json!({"center": [x, y], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
        picked.push(json!({"sketch": name}));
    }
    run(&mut s, "solid.loft", json!({"sections": picked, "body_name": "Funnel"}));

    // What the middle and the radius change by for 1 mm of height in each piece, and the most a
    // corner of the circle's square moves sideways by then.
    let steps: Vec<[f64; 3]> = rounds.windows(2).map(|p| [0, 1, 2].map(|i| (p[1].1[i] - p[0].1[i]) / (p[1].0 - p[0].0))).collect();
    let corner = |[x, y, r]: [f64; 3]| {
        [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
            .into_iter()
            .map(|(a, b): (f64, f64)| (x + a * r).det_hypot(y + b * r))
            .fold(0.0, f64::max)
    };
    let (g, h) = (corner(steps[0]), corner(steps[1]));
    // At the middle circle the wall leans by both, each weighed by how far the other moves, and its
    // derivative is 2.4 times as long as an even rise's, the longest there is: the root of the larger
    // move, 3.98, and 3 times the smaller over the lean are both more.
    let lean = [0, 1, 2].map(|i| (steps[0][i] * h + steps[1][i] * g) / (g + h));
    assert!(g.max(h).sqrt() > 2.4 && 3.0 * g.min(h) / corner(lean) > 2.4);
    // At either end it bends one way.
    let end = |step: [f64; 3]| [0, 1, 2].map(|i| 1.5 * step[i] - 0.5 * lean[i]);
    let slopes = [(end(steps[0])[2], 1.0), (lean[2] * 2.4, 2.4), (end(steps[1])[2], 1.0)];
    let mut want = 0.0;
    for (ends, slopes) in rounds.windows(2).zip(slopes.windows(2)) {
        let ((z0, [_, _, r0]), (z1, [_, _, r1])) = (ends[0], ends[1]);
        let ((out0, up0), (out1, up1)) = (slopes[0], slopes[1]);
        let high = z1 - z0;
        let slab = |t: f64| {
            let u = 1.0 - t;
            let radius = r0 * u * u * (1.0 + 2.0 * t) + r1 * t * t * (3.0 - 2.0 * t) + high * t * u * (out0 * u - out1 * t);
            let rise = high * (6.0 * t * u + up0 * u * (1.0 - 3.0 * t) - up1 * t * (2.0 - 3.0 * t));
            std::f64::consts::PI * radius * radius * rise
        };
        want += (0..1000).map(|i| f64::from(i) / 1000.0).map(|t| (slab(t) + 4.0 * slab(t + 0.0005) + slab(t + 0.001)) / 6000.0).sum::<f64>();
    }
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body("Funnel").unwrap().body);
    assert!(check.ok(), "{check:?}");
    let volume = size(&mut s, "Funnel");
    assert!((volume - want).abs() < 1e-6 * want, "{volume}, not {want}");
}

/// Makes every loft of a saved design one of before `measured_spacing`.
fn old_spacing(design: &mut Value) {
    match design {
        Value::Object(fields) => {
            fields.remove("measured_spacing");
            fields.values_mut().for_each(old_spacing);
        }
        Value::Array(items) => items.iter_mut().for_each(old_spacing),
        _ => {}
    }
}

/// #38677: three circles about one leaning axis (radius 7.751, 2.734 and 3.18, the last two 1.273
/// apart) with a g3 end. The end sets the speed 13.755 over the last tenth of the way, and the one
/// quartic wall that meets it runs its radius through 0 at t = 0.012 to -73 mm and back through 0
/// at t = 0.82: the wall passes through its own axis twice, and no solid has it. The loft says so,
/// where it was built and the cylinder cut along its axis was refused later. Between two circles of
/// radius 7 and 2, 12 apart on the same axis, the wall is r = 2 + 5 (1 - t)⁴ and the solid holds
/// 1060 π/9 mm³; a hole of radius 1 along the axis takes 12 π from it.
#[test]
fn a_loft_whose_wall_passes_through_its_axis_says_so_and_a_sound_one_is_drilled() {
    use std::f64::consts::PI;
    let mut s = crate::session();
    let axis = [0.113_093_474_968_040_45, 0.960_536_520_351_449_2, -0.254_124_888_570_134_8];
    let at = |z: f64| axis.map(|a| a * z);
    let circle = |s: &mut Session, name: &str, origin: [f64; 3], x: [f64; 3], y: [f64; 3], r: f64| {
        run(s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": x, "y_dir": y}, "name": name}));
        run(s, "sketch.circle.center", json!({"center": [0, 0], "radius": r}));
        run(s, "sketch.finish", json!({}));
    };
    let (x, y) = (
        [-0.978_194_963_494_023_9, 0.152_479_667_158_808_3, 0.141_012_639_497_545_06],
        [0.174_196_668_494_488_64, 0.232_636_076_682_592_9, 0.956_836_441_880_822_3],
    );
    circle(&mut s, "S0", [0.0; 3], x, y, 7.751);
    circle(
        &mut s,
        "S1",
        [1.283_203_804_377_374_1, 10.898_631_574_515_683, -2.883_402_635_672_177_4],
        [-0.027_420_105_984_509_252, -0.252_651_128_658_190_7, -0.967_168_829_613_289_9],
        [-0.993_205_922_106_514_6, 0.116_348_615_199_634_27, -0.002_235_180_904_523_820_2],
        2.734,
    );
    circle(
        &mut s,
        "S2",
        [1.427_183_107_359_186_5, 12.121_490_618_575_114, -3.206_929_031_310_816_3],
        [-0.711_493_654_679_054, 0.256_818_334_528_031_93, 0.654_080_363_871_054_7],
        [0.693_532_007_387_616_3, 0.106_836_024_455_134_56, 0.712_460_117_204_833_7],
        3.18,
    );
    let through = json!({"sections": [{"sketch": "S0"}, {"sketch": "S1"}, {"sketch": "S2"}], "continuity": ["g0", "g3"], "body_name": "L"});
    let refused = s.execute("solid.loft", &through).expect_err("the wall passes through its axis").to_string();
    assert!(refused.contains("through one point"), "{refused}");

    circle(&mut s, "Wide", at(0.0), x, y, 7.0);
    circle(&mut s, "Narrow", at(12.0), x, y, 2.0);
    run(&mut s, "solid.loft", json!({"sections": [{"sketch": "Wide"}, {"sketch": "Narrow"}], "continuity": ["g0", "g3"], "body_name": "Sound"}));
    let whole = 1060.0 * PI / 9.0;
    let got = size(&mut s, "Sound");
    assert!((got - whole).abs() < 1e-6 * whole, "{got} for {whole}");
    run(&mut s, "solid.cylinder", json!({"base": at(-1.0), "axis": axis, "radius": 1.0, "height": 14.0, "operation": "cut"}));
    let (got, left) = (size(&mut s, "Sound"), whole - 12.0 * PI);
    assert!((got - left).abs() < 1e-6 * left, "{got} for {left}");
}

/// Two squares of side 20, the second turned 0.6 about the line through (0, 0, 2) along y: the
/// planes meet at x = -2.9, inside both, so on the walls at y = -10 and y = 10 the sections' edges
/// cross. With and without smooth ends the loft is refused and says that its walls fold (#38677).
#[test]
fn a_loft_whose_walls_fold_says_so_with_smooth_ends_too() {
    let mut s = crate::session();
    let (sin, cos) = (0.6_f64.det_sin(), 0.6_f64.det_cos());
    for (name, origin, x) in [("Flat", [0.0; 3], [1.0, 0.0, 0.0]), ("Leaning", [0.0, 0.0, 2.0], [cos, 0.0, sin])] {
        run(&mut s, "sketch.create", json!({"plane": {"origin": origin, "x_dir": x, "y_dir": [0, 1, 0]}, "name": name}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-10, -10], "p1": [10, 10]}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let mut refused = |ends: Value| {
        let loft = json!({"sections": [{"sketch": "Flat"}, {"sketch": "Leaning"}], "continuity": ends, "body_name": "L"});
        s.execute("solid.loft", &loft).expect_err("the walls fold").to_string()
    };
    for ends in [["g0", "g0"], ["g1", "g0"], ["g0", "g1"], ["g1", "g1"], ["g2", "g2"]] {
        let said = refused(json!(ends));
        assert!(said.contains("the loft's walls fold") && !said.contains("loft: loft"), "{ends:?}: {said}");
    }
}

/// A loft with a g1 end is made with the old spacing, too, where the new one's wall passes through
/// itself and the old one's doesn't (#46680): it isn't made again between its sections, which
/// would give 17133.5 mm³. The circles lie on one axis, so the old spacing's wall is one cubic turned round
/// it, in the radius and in the height. Both are fixed by the circles, by the radius standing still at
/// the g1 end, and by two numbers read from the wall: where along the cubic the middle circle
/// comes, and how fast the height starts. The volume is ∫ π r² dz along it, by Simpson's rule.
#[test]
fn a_loft_with_a_smooth_end_is_made_with_the_old_spacing_where_only_that_one_is_sound() {
    let mut s = crate::session();
    let circles = [(0.0, 30.0), (10.0, 5.0), (30.0, 10.0)];
    for (i, (z, radius)) in circles.iter().enumerate() {
        run(&mut s, "sketch.create", json!({"plane": "XY", "offset": z, "name": format!("C{i}")}));
        run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": radius}));
        run(&mut s, "sketch.finish", json!({}));
    }
    let sections: Vec<Value> = (0..3).map(|i| json!({"sketch": format!("C{i}")})).collect();
    run(&mut s, "solid.loft", json!({"sections": sections, "continuity": ["g1", "g0"], "body_name": "Loft"}));
    let check = solidcraft_kernel::validity(&s.world_state().unwrap().body("Loft").unwrap().body);
    assert!(check.ok(), "{check:?}");

    let (middle, start) = (0.596_414_482_06, 45.146_160_674_5);
    let [low, mid, high] = circles;
    // A cubic's four control values: its ends, its derivative at the start, its value at `middle`.
    let cubic = |a: f64, slope: f64, m: f64, b: f64| {
        let (t, u) = (middle, 1.0 - middle);
        let second = a + slope / 3.0;
        [a, second, (m - a * u * u * u - 3.0 * second * t * u * u - b * t * t * t) / (3.0 * t * t * u), b]
    };
    let (r, z) = (cubic(low.1, 0.0, mid.1, high.1), cubic(low.0, start, mid.0, high.0));
    let slice = |t: f64| {
        let u = 1.0 - t;
        let radius = r[0] * u * u * u + 3.0 * r[1] * t * u * u + 3.0 * r[2] * t * t * u + r[3] * t * t * t;
        let rise = 3.0 * ((z[1] - z[0]) * u * u + 2.0 * (z[2] - z[1]) * t * u + (z[3] - z[2]) * t * t);
        assert!(radius > 1.0 && rise > 7.0, "the old spacing's wall is sound: {radius}, {rise}");
        std::f64::consts::PI * radius * radius * rise
    };
    let steps = 1000;
    let at = |i: f64| slice(i / f64::from(steps));
    let volume: f64 = (0..steps).map(f64::from).map(|i| (at(i) + 4.0 * at(i + 0.5) + at(i + 1.0)) / f64::from(6 * steps)).sum();
    close(size(&mut s, "Loft"), volume, "the old spacing's");
}
