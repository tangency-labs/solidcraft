//! Convert to Sheet Metal: solid bodies, and faces picked off bent ones, with bend edges (with
//! holes and round edges in their faces); a recess kept as an engraving only where its faces are
//! picked to engrave. Recognize Sheet Metal (#6748: Convert takes every face as a panel, however
//! thin the body; Recognize alone reads a thin solid as one sheet): shelled trays, bent sections
//! and plates, plates read from STEP files whose walls come in pieces, plates with recesses, and
//! sheet metal parts read back from STEP.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, SQRT_2};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_io::DxfShape;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
}

fn bbox(s: &mut Session) -> ([f64; 3], [f64; 3]) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0]["bbox"];
    let v = |k: &str| [0, 1, 2].map(|i| b[k][i].as_f64().unwrap_or(f64::NAN));
    (v("min"), v("max"))
}

fn flat(s: &mut Session) -> Value {
    run(s, "sheet.flat_pattern", json!({}))
}

fn flat_size(s: &mut Session) -> (f64, f64) {
    let f = flat(s);
    let v = |i: usize| f["flat_size_mm"][i].as_f64().unwrap_or(f64::NAN);
    (v(0), v(1))
}

/// Either way round (the flat frame's x runs along the fixed face's longest edge).
fn same_size(got: (f64, f64), want: (f64, f64), tol: f64) -> bool {
    ((got.0 - want.0).abs() < tol && (got.1 - want.1).abs() < tol) || ((got.0 - want.1).abs() < tol && (got.1 - want.0).abs() < tol)
}

/// The bend table's rows as (angle in whole degrees, direction, length).
fn bend_rows(s: &mut Session) -> Vec<(i64, String, f64)> {
    let rows = flat(s)["bends"].as_array().cloned().unwrap_or_default();
    let row = |b: &Value| {
        (
            b["angle_deg"].as_f64().unwrap_or(0.0).round() as i64,
            b["direction"].as_str().unwrap_or("").to_string(),
            b["length"].as_f64().unwrap_or(0.0),
        )
    };
    rows.iter().map(row).collect()
}

fn rule(s: &mut Session, name: &str, t: f64, k: f64, r: f64, gap: f64) {
    let mm = |v: f64| format!("{v} mm");
    run(
        s,
        "sheet.manage_rules",
        json!({"name": name, "thickness": mm(t), "k_factor": format!("{k}"), "bend_radius": mm(r), "gap": mm(gap), "active": true}),
    );
}

/// Bend deduction: twice the outside setback less the allowance.
fn deduction(theta: f64, r: f64, t: f64, k: f64) -> f64 {
    2.0 * (r + t) * (theta / 2.0).det_tan() - theta * (r + k * t)
}

const BOTTOM_EDGES: [[f64; 3]; 4] = [[50.0, 0.0, 0.0], [100.0, 30.0, 0.0], [50.0, 60.0, 0.0], [0.0, 30.0, 0.0]];

/// A 100 x 60 x 30 box shelled to `t` with its top open.
fn tray(s: &mut Session, t: f64) {
    run(s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Tray"}));
    run(s, "solid.shell", json!({"faces": [[50, 30, 30]], "thickness": t}));
}

/// The folded tray's volume: base, four 90° bends and four walls cut back at the corners.
fn tray_volume(l: f64, w: f64, h: f64, t: f64, r: f64, gap: f64) -> f64 {
    let s = r + t;
    let cut = t + gap / SQRT_2;
    let base = (l - 2.0 * s) * (w - 2.0 * s);
    let bends = FRAC_PI_2 * (r + t / 2.0) * 2.0 * ((l - 2.0 * s) + (w - 2.0 * s));
    let walls = (h - s) * 2.0 * ((l - 2.0 * cut) + (w - 2.0 * cut));
    t * (base + bends + walls)
}

/// A strip `t` thick along the polyline `outer` (its material to the left of the way the line
/// runs, its ends cut square), extruded `len` along z as the body `Section`. Returns a point on
/// the edge at each corner of the polyline.
fn section(s: &mut Session, outer: &[(f64, f64)], t: f64, len: f64) -> Vec<[f64; 3]> {
    let n = outer.len();
    let dir = |i: usize| {
        let (a, b) = (outer[i], outer[i + 1]);
        let l = (b.0 - a.0).det_hypot(b.1 - a.1);
        ((b.0 - a.0) / l, (b.1 - a.1) / l)
    };
    let shift = |p: (f64, f64), d: (f64, f64)| (p.0 - d.1 * t, p.1 + d.0 * t);
    let mut inner = vec![shift(outer[0], dir(0))];
    for (i, &corner) in outer.iter().enumerate().take(n - 1).skip(1) {
        let (d0, d1) = (dir(i - 1), dir(i));
        let (p0, p1) = (shift(corner, d0), shift(corner, d1));
        let along = ((p1.0 - p0.0) * d1.1 - (p1.1 - p0.1) * d1.0) / (d0.0 * d1.1 - d0.1 * d1.0);
        inner.push((p0.0 + d0.0 * along, p0.1 + d0.1 * along));
    }
    inner.push(shift(outer[n - 1], dir(n - 2)));
    let pts: Vec<[f64; 2]> = outer.iter().chain(inner.iter().rev()).map(|p| [p.0, p.1]).collect();
    run(s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
    run(s, "sketch.line", json!({"points": pts, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Section", "distance": len, "body_name": "Section"}));
    outer[1..n - 1].iter().map(|p| [p.0, p.1, len / 2.0]).collect()
}

/// A base 200 wide with walls 40 long at 72° and returns 15 long at 108° more, 300 long.
fn trapezoid_section(s: &mut Session, t: f64) -> Vec<[f64; 3]> {
    let (c, sn) = (72f64.to_radians().det_cos(), 72f64.to_radians().det_sin());
    let (x, y) = (100.0 + 40.0 * c, 40.0 * sn);
    section(s, &[(-x + 15.0, y), (-x, y), (-100.0, 0.0), (100.0, 0.0), (x, y), (x - 15.0, y)], t, 300.0)
}

#[test]
fn rotated_component_bend_picks_follow_connected_panels() {
    let mut sizes = Vec::new();
    for rotated in [false, true] {
        let mut s = Session::default();
        let component = run(&mut s, "component.create", json!({"name": "Bent part", "grounded": false}));
        rule(&mut s, "Test", 2.0, 0.5, 1.0, 0.5);
        let corners = bent_section(&mut s, &[(0.0, 0.0), (60.0, 0.0), (60.0, 40.0), (90.0, 40.0)], 2.0, 1.0, 100.0);
        // The remote bend is picked on its tangent edge, where it meets the web.
        let bends = [corners[0].0, [60.0, 39.0, 50.0]];
        if rotated {
            run(&mut s, "occurrence.move", json!({"occurrence": component["occurrence"], "axis": [1, 0, 0], "angle": "90 deg"}));
        }
        run(&mut s, "component.activate", json!({"component": 0}));
        let world = |p: [f64; 3]| if rotated { [p[0], -p[2], p[1]] } else { p };
        let bends: Vec<_> = bends.into_iter().map(world).collect();
        run(&mut s, "sheet.convert", json!({"body": "Section", "face": world([30.0, 0.0, 50.0]), "bends": bends}));
        let f = flat(&mut s);
        assert!(f["rolls"] == 0 && f["bends"].as_array().map(Vec::len) == Some(2), "{f}");
        sizes.push(flat_size(&mut s));
    }
    assert!(same_size(sizes[0], sizes[1], 1e-6), "{sizes:?}");
}

#[test]
fn rotated_component_disconnected_bend_reports_world_point() {
    let mut s = Session::default();
    let component = run(&mut s, "component.create", json!({"name": "Bent part", "grounded": false}));
    rule(&mut s, "Test", 2.0, 0.5, 1.0, 0.5);
    section(&mut s, &[(0.0, 0.0), (60.0, 0.0), (60.0, 40.0), (90.0, 40.0)], 2.0, 100.0);
    run(&mut s, "occurrence.move", json!({"occurrence": component["occurrence"], "axis": [1, 0, 0], "angle": "90 deg"}));
    run(&mut s, "component.activate", json!({"component": 0}));
    let e = s.execute("sheet.convert", &json!({"body": "Section", "face": [30, -50, 0], "bends": [[60, -50, 40]]})).unwrap_err().to_string();
    assert!(e.contains("the bend at (60.000, -50.000, 40.000) is not between two faces of the sheet"), "{e}");
}

/// A shelled tray is sheet metal already: Recognize reads it as one sheet (#6748; Convert would
/// make each of its faces a panel), the same by-hand numbers as before.
#[test]
fn a_shelled_tray_keeps_its_walls_and_unfolds_by_the_k_factor() {
    let (t, k, r, gap) = (2.0, 0.44, 2.0, 0.5);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, gap);
    tray(&mut s, t);
    let out = run(&mut s, "sheet.recognize", json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES}));
    assert!(out["warning"].is_null(), "{out}");
    assert!((flat(&mut s)["thickness"].as_f64().unwrap_or(0.0) - t).abs() < 1e-9);
    // Four 90° bends, each as long as the base is between its setbacks (R + T at either end), and
    // down. A bend is up where it turns toward the reader of the flat pattern (the bend table's
    // `direction`, the DXF's BEND_UP and BEND_DOWN), and the flat is read from the sheet's surface
    // (`SurfaceSheet::shown`), here the face picked: the tray's outside bottom at z = 0, the
    // sheet's thickness behind it in the body. The walls rise from it (+z), toward that material
    // and away from the reader: down. Picked on the floor inside, at z = 2 (the next test), they
    // turn away from its material, toward the reader: up. On main, Convert's flat frame had z into
    // the material from the face picked, so the flat was read from the inside and these walls read
    // up: that drawing is this one's mirror image, and each label turns over with it, so both fold
    // to the same tray. A sheet made with features reads as on main: its surface is the base's
    // face away from its sketch, the side its flanges rise to, and they read up.
    let mut rows = bend_rows(&mut s);
    rows.sort_by(|a, b| a.2.total_cmp(&b.2));
    let want = [52.0, 52.0, 92.0, 92.0];
    assert!(rows.len() == 4 && rows.iter().zip(want).all(|(row, l)| row.0 == 90 && row.1 == "down" && (row.2 - l).abs() < 1e-6), "{rows:?}");
    let allowance = flat(&mut s)["bends"][0]["allowance"].as_f64().unwrap_or(0.0);
    assert!((allowance - FRAC_PI_2 * (r + k * t)).abs() < 1e-9, "{allowance}");
    // The envelope stays: the sharp edges became bends inside it.
    let (lo, hi) = bbox(&mut s);
    assert!(
        lo.iter().all(|v| v.abs() < 1e-6) && (hi[0] - 100.0).abs() < 1e-6 && (hi[1] - 60.0).abs() < 1e-6 && (hi[2] - 30.0).abs() < 1e-6,
        "{lo:?} {hi:?}"
    );
    // Flat: the outside lengths less two bend deductions each way.
    let bd = deduction(FRAC_PI_2, r, t, k);
    let want = (100.0 + 60.0 - 2.0 * bd, 60.0 + 60.0 - 2.0 * bd);
    assert!(same_size(flat_size(&mut s), want, 1e-6), "{:?} vs {want:?}", flat_size(&mut s));
    let v = volume(&mut s);
    let expect = tray_volume(100.0, 60.0, 30.0, t, r, gap);
    assert!((v - expect).abs() < 2e-3 * expect, "{v} vs {expect}");
    // Unfold: flat, one sheet thick, the same outline; refold gives the tray back.
    run(&mut s, "sheet.unfold", json!({}));
    let (lo, hi) = bbox(&mut s);
    assert!((hi[2] - lo[2] - t).abs() < 1e-6, "{lo:?} {hi:?}");
    assert!(same_size((hi[0] - lo[0], hi[1] - lo[1]), want, 1e-6), "{lo:?} {hi:?}");
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - v).abs() < 1e-6 * v);
    // It exports like a sheet made from flanges: an outline and four bend lines, down as above.
    let dxf = run(&mut s, "sheet.export_dxf", json!({}));
    assert_eq!(dxf["bends"], 4);
    let lines: Vec<&str> = dxf["dxf"].as_str().unwrap_or_default().lines().collect();
    assert_eq!(lines.windows(2).filter(|w| w[0].trim() == "8" && w[1].trim() == "BEND_DOWN").count(), 4, "four bend lines");
    assert_eq!(run(&mut s, "sheet.export_bend_table", json!({"format": "json"}))["bends"], 4);
}

/// Recognize reads a shell's two sides (#6748): a bend picked on the inside is the same bend, and
/// the inside as the sheet's surface gives the same blank. (Convert has no other side to read:
/// it takes faces as they are.)
#[test]
fn bends_picked_inside_and_a_fixed_face_inside_give_the_same_sheet() {
    let (t, k, r, gap) = (2.0, 0.44, 2.0, 0.5);
    let inner = [[50.0, 2.0, 2.0], [98.0, 30.0, 2.0], [50.0, 58.0, 2.0], [2.0, 30.0, 2.0]];
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, gap);
    tray(&mut s, t);
    run(&mut s, "sheet.recognize", json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES}));
    let (v, f) = (volume(&mut s), flat_size(&mut s));
    // The inner edges (2 mm in and up) are the same bends.
    let mut a = Session::default();
    rule(&mut a, "Test", t, k, r, gap);
    tray(&mut a, t);
    run(&mut a, "sheet.recognize", json!({"body": "Tray", "face": [50, 30, 0], "bends": inner}));
    assert!((volume(&mut a) - v).abs() < 1e-6 * v && same_size(flat_size(&mut a), f, 1e-9));
    // From the floor inside, the sheet's other face is the fixed one: the bends turn away from its
    // material, toward the reader of the flat, so up (see the test above), and the flat is the
    // inside lengths less the inside setbacks, L' + 2H' - 4R + 2BA, which is the same blank.
    let mut b = Session::default();
    rule(&mut b, "Test", t, k, r, gap);
    tray(&mut b, t);
    run(&mut b, "sheet.recognize", json!({"body": "Tray", "face": [50, 30, 2], "bends": BOTTOM_EDGES}));
    assert!(bend_rows(&mut b).iter().all(|row| row.0 == 90 && row.1 == "up"), "{:?}", bend_rows(&mut b));
    let ba = FRAC_PI_2 * (r + k * t);
    let inside = (96.0 + 2.0 * 28.0 - 4.0 * r + 2.0 * ba, 56.0 + 2.0 * 28.0 - 4.0 * r + 2.0 * ba);
    assert!(same_size(flat_size(&mut b), inside, 1e-6) && same_size(inside, f, 1e-6), "{:?} {inside:?} {f:?}", flat_size(&mut b));
    assert!((volume(&mut b) - v).abs() < 1e-6 * v, "{} vs {v}", volume(&mut b));
    let (lo, hi) = bbox(&mut b);
    assert!(lo.iter().all(|x| x.abs() < 1e-6) && (hi[0] - 100.0).abs() < 1e-6 && (hi[2] - 30.0).abs() < 1e-6, "{lo:?} {hi:?}");
}

#[test]
fn a_solid_block_takes_its_rules_thickness_inward() {
    let (k, r, gap) = (0.44, 2.0, 0.5);
    for (name, t) in [(None, 2.0), (Some("Thick"), 3.0)] {
        // The active rule, or the one the conversion names.
        let mut s = Session::default();
        rule(&mut s, "Thick", 3.0, k, r, gap);
        rule(&mut s, "Test", 2.0, k, r, gap);
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"}));
        let mut p = json!({"body": "Block", "face": [50, 30, 0], "bends": BOTTOM_EDGES});
        if let Some(n) = name {
            p["rule"] = json!(n);
        }
        run(&mut s, "sheet.convert", p);
        assert!((flat(&mut s)["thickness"].as_f64().unwrap_or(0.0) - t).abs() < 1e-9);
        // The block's faces are the sheet's outside; its top is left out.
        let (lo, hi) = bbox(&mut s);
        assert!(
            lo.iter().all(|v| v.abs() < 1e-6) && (hi[0] - 100.0).abs() < 1e-6 && (hi[1] - 60.0).abs() < 1e-6 && (hi[2] - 30.0).abs() < 1e-6,
            "{lo:?} {hi:?}"
        );
        let bd = deduction(FRAC_PI_2, r, t, k);
        assert!(same_size(flat_size(&mut s), (160.0 - 2.0 * bd, 120.0 - 2.0 * bd), 1e-6), "{:?}", flat_size(&mut s));
        let expect = tray_volume(100.0, 60.0, 30.0, t, r, gap);
        assert!((volume(&mut s) - expect).abs() < 2e-3 * expect, "{} vs {expect}", volume(&mut s));
    }
}

/// Keep Original Body: the block stays a 100 x 60 x 30 solid (180000 mm³) and each conversion of
/// it is a new sheet body beside it, the tray the block converts to in place. One template makes
/// two sheets under two rules, one from a picked face and one from every face but the skipped top;
/// the design reopens with all three bodies.
#[test]
fn a_kept_body_is_the_template_for_several_sheets() {
    const K: f64 = 0.44;
    const R: f64 = 2.0;
    const GAP: f64 = 0.5;
    fn check(s: &mut Session) {
        let volumes: Vec<(String, f64)> =
            s.model.state().bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).map_or(f64::NAN, |m| m.volume))).collect();
        // Each sheet takes the place of the body it was made from, and the kept body comes after it.
        let names: Vec<&str> = volumes.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Block (2)", "Block (3)", "Block"]);
        assert!((volumes[2].1 - 180_000.0).abs() < 1e-6 * 180_000.0, "the template is untouched: {}", volumes[2].1);
        for (i, name, t) in [(0, "Block (2)", 2.0), (1, "Block (3)", 3.0)] {
            let expect = tray_volume(100.0, 60.0, 30.0, t, R, GAP);
            assert!((volumes[i].1 - expect).abs() < 2e-3 * expect, "{name}: {} vs {expect}", volumes[i].1);
            let f = run(s, "sheet.flat_pattern", json!({"body": name}));
            assert!((f["thickness"].as_f64().unwrap_or(0.0) - t).abs() < 1e-9, "{name}: {f}");
            let size = (f["flat_size_mm"][0].as_f64().unwrap_or(f64::NAN), f["flat_size_mm"][1].as_f64().unwrap_or(f64::NAN));
            let bd = deduction(FRAC_PI_2, R, t, K);
            assert!(same_size(size, (160.0 - 2.0 * bd, 120.0 - 2.0 * bd), 1e-6), "{name}: {size:?}");
        }
        assert!(s.execute("sheet.flat_pattern", &json!({"body": "Block"})).is_err(), "the template is no sheet");
    }
    let mut s = Session::default();
    rule(&mut s, "Thick", 3.0, K, R, GAP);
    rule(&mut s, "Test", 2.0, K, R, GAP);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"}));
    assert!(s.execute("sheet.convert", &json!({"body": "Block", "face": [50, 30, 0], "keep_body": "yes"})).is_err());
    run(&mut s, "sheet.convert", json!({"body": "Block", "face": [50, 30, 0], "bends": BOTTOM_EDGES, "keep_body": true}));
    let top = [[50.0, 30.0, 30.0]];
    run(&mut s, "sheet.convert", json!({"body": "Block", "skip": top, "bends": BOTTOM_EDGES, "rule": "Thick", "keep_body": true}));
    assert!(s.model.results.iter().all(|x| x.error.is_none()), "{:?}", s.model.results.iter().map(|x| (&x.name, &x.error)).collect::<Vec<_>>());
    check(&mut s);
    let saved = s.doc.to_json();
    let compact = serde_json::from_str::<Value>(&saved).unwrap_or_default().to_string();
    assert_eq!(compact.matches("\"keep_body\":true").count(), 2, "{saved}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
    check(&mut reopened);
}

/// Keep Original Body turned off and on after the sheet is made never moves the sheet: the sheet
/// is a body the conversion makes, its name and its faces' names the same whether the body it was
/// made from is kept or not. A return flange on the sheet's front wall (picked by its edge's name)
/// stays on the sheet through every change; only the 100 x 60 x 30 block (180000 mm³) comes and
/// goes beside it, under the name it was given first.
#[test]
fn turning_keep_original_body_off_and_on_never_moves_the_sheet() {
    fn bodies(s: &Session) -> Vec<(String, f64)> {
        let state = s.model.state();
        state.bodies.iter().map(|b| (b.name.clone(), solidcraft_kernel::measure(&b.body).map_or(f64::NAN, |m| m.volume))).collect()
    }
    for made_kept in [false, true] {
        let mut s = Session::default();
        rule(&mut s, "Test", 2.0, 0.44, 2.0, 0.5);
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"}));
        let made = run(&mut s, "sheet.convert", json!({"body": "Block", "face": [50, 30, 0], "bends": BOTTOM_EDGES, "keep_body": made_kept}));
        let (sheet, tool) = if made_kept { ("Block (2)", "Block") } else { ("Block", "Block (2)") };
        let tray = bodies(&s).iter().find(|(n, _)| n == sheet).map_or(f64::NAN, |b| b.1);
        run(&mut s, "sheet.flange", json!({"body": sheet, "edges": [[50, 0, 30]], "height": 10, "angle": 90}));
        let flanged = bodies(&s).iter().find(|(n, _)| n == sheet).map_or(f64::NAN, |b| b.1);
        assert!(flanged > tray + 500.0, "made kept {made_kept}: {tray} {flanged}");
        for keep in [!made_kept, made_kept, !made_kept, made_kept] {
            run(&mut s, "timeline.edit", json!({"feature": made["feature"], "set": {"keep_body": keep}}));
            let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (&r.name, e))).collect();
            assert!(errors.is_empty(), "made kept {made_kept}, kept {keep}: {errors:?}");
            let now = bodies(&s);
            let want: Vec<&str> = if keep { vec![sheet, tool] } else { vec![sheet] };
            assert_eq!(now.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), want, "made kept {made_kept}, kept {keep}");
            assert!(
                (now[0].1 - flanged).abs() < 1e-6 * flanged,
                "made kept {made_kept}, kept {keep}: the sheet with its flange: {} vs {flanged}",
                now[0].1
            );
            if keep {
                assert!((now[1].1 - 180_000.0).abs() < 1e-6 * 180_000.0, "made kept {made_kept}: the block: {}", now[1].1);
            }
            let f = run(&mut s, "sheet.flat_pattern", json!({"body": sheet}));
            assert_eq!(f["bends"].as_array().map(Vec::len), Some(5), "made kept {made_kept}, kept {keep}: {f}");
        }
    }
}

#[test]
fn a_trapezoid_section_unfolds_through_72_and_108_degree_bends() {
    let (t, k, r) = (2.0, 0.5, 1.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    let bends = trapezoid_section(&mut s, t);
    run(&mut s, "sheet.convert", json!({"body": "Section", "face": [0, 0, 150], "bends": bends}));
    let rows = bend_rows(&mut s);
    assert!(rows.len() == 4 && rows.iter().all(|row| row.1 == "down" && (row.2 - 300.0).abs() < 1e-9), "{rows:?}");
    assert_eq!((rows.iter().filter(|row| row.0 == 72).count(), rows.iter().filter(|row| row.0 == 108).count()), (2, 2), "{rows:?}");
    let (a72, a108) = (72f64.to_radians(), 108f64.to_radians());
    let across = 200.0 + 2.0 * 40.0 + 2.0 * 15.0 - 2.0 * deduction(a72, r, t, k) - 2.0 * deduction(a108, r, t, k);
    assert!(same_size(flat_size(&mut s), (across, 300.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    // The section keeps its outside faces: the returns' tops stay 40 sin 72° up and the length
    // stays; the widest point is on the round of the 108° bend (outer radius R + T), whose
    // centre lies (R + T) / sin 36° from the sharp corner along the corner's bisector.
    let (lo, hi) = bbox(&mut s);
    let (c72, s72) = (a72.det_cos(), a72.det_sin());
    let rho = r + t;
    let bisector_x = (-c72 - 1.0) / (-c72 - 1.0).det_hypot(-s72);
    let wide = 2.0 * (100.0 + 40.0 * c72 + bisector_x * rho / 36f64.to_radians().det_sin() + rho);
    // (The box is measured on the tessellation: the round comes out a chord's sag inside.)
    assert!((hi[0] - lo[0] - wide).abs() < 2e-3 && (hi[1] - 40.0 * s72).abs() < 1e-6 && (hi[2] - lo[2] - 300.0).abs() < 1e-6, "{lo:?} {hi:?} {wide}");
    run(&mut s, "sheet.unfold", json!({}));
    let (lo, hi) = bbox(&mut s);
    let flat_box = [(hi[0] - lo[0], hi[1] - lo[1]), (hi[0] - lo[0], hi[2] - lo[2])];
    assert!(flat_box.iter().any(|b| same_size(*b, (across, 300.0), 1e-6)), "{lo:?} {hi:?}");
}

#[test]
fn a_z_section_bends_up_at_one_edge_and_down_at_the_other() {
    let (t, k, r) = (2.0, 0.5, 1.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    // Flange 60, web 40, flange 30 on one surface: its first corner is the outside of its bend,
    // its second the inside.
    let bends = section(&mut s, &[(0.0, 0.0), (60.0, 0.0), (60.0, 40.0), (90.0, 40.0)], t, 100.0);
    run(&mut s, "sheet.convert", json!({"body": "Section", "face": [30, 0, 50], "bends": bends}));
    let mut directions: Vec<String> = bend_rows(&mut s).into_iter().map(|row| row.1).collect();
    // Sorted, one bend each way reads ["down", "up"] (as on main), whichever bend turns which way.
    directions.sort();
    assert_eq!(directions, ["down", "up"]);
    // Outside setbacks R + T at the first bend, inside setbacks R at the second, and a 90°
    // allowance for each: 60 + 40 + 30 - 2 (R + T) - 2 R + π (R + K T) = 128.2832.
    let across = 130.0 - 2.0 * (r + t) - 2.0 * r + PI * (r + k * t);
    assert!((across - 128.283185).abs() < 1e-6);
    assert!(same_size(flat_size(&mut s), (across, 100.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    let (lo, hi) = bbox(&mut s);
    assert!(
        lo.iter().all(|v| v.abs() < 1e-6) && (hi[0] - 90.0).abs() < 1e-6 && (hi[1] - 42.0).abs() < 1e-6 && (hi[2] - 100.0).abs() < 1e-6,
        "{lo:?} {hi:?}"
    );
    // Three flat strips and two quarter rounds on the neutral radius R + T/2.
    let expect = t * 100.0 * ((60.0 - (r + t)) + (40.0 - (r + t) - r) + (30.0 - r) + PI * (r + t / 2.0));
    assert!((volume(&mut s) - expect).abs() < 2e-3 * expect, "{} vs {expect}", volume(&mut s));
}

#[test]
fn a_tapered_tray_converts_with_72_degree_walls_and_slanted_corners() {
    let (t, k, r, gap) = (2.0, 0.5, 1.0, 0.5);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, gap);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Floor"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [200, 120]}));
    run(&mut s, "sketch.finish", json!({}));
    // Walls leaning out 18°: 72° bends from the floor.
    run(&mut s, "solid.extrude", json!({"sketch": "Floor", "distance": 40, "taper": "18 deg", "body_name": "Tray"}));
    let (lo, hi) = bbox(&mut s);
    assert!(hi[0] - lo[0] > 200.0 + 1.0, "the taper widens the top: {lo:?} {hi:?}");
    run(&mut s, "solid.shell", json!({"faces": [[100, 60, 40]], "thickness": t}));
    run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [100, 60, 0], "bends": [[100, 0, 0], [200, 60, 0], [100, 120, 0], [0, 60, 0]]}));
    let rows = bend_rows(&mut s);
    assert!(rows.len() == 4 && rows.iter().all(|row| row.0 == 72 && row.1 == "down"), "{rows:?}");
    let slant = 40.0 / 72f64.to_radians().det_sin();
    let bd = deduction(72f64.to_radians(), r, t, k);
    assert!(same_size(flat_size(&mut s), (200.0 + 2.0 * slant - 2.0 * bd, 120.0 + 2.0 * slant - 2.0 * bd), 1e-6), "{:?}", flat_size(&mut s));
    // The outside stays; the rim is cut square to the sheet, as a blank is, so the inside edge
    // of a wall leaning out 18° stands T sin 18° above the solid's level rim.
    let (lo2, hi2) = bbox(&mut s);
    assert!((0..2).all(|i| (lo2[i] - lo[i]).abs() < 1e-6 && (hi2[i] - hi[i]).abs() < 1e-6) && lo2[2].abs() < 1e-6, "{lo2:?} {hi2:?}");
    assert!((hi2[2] - 40.0 - t * 18f64.to_radians().det_sin()).abs() < 1e-6, "{hi2:?}");
    let v = volume(&mut s);
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - v).abs() < 1e-6 * v);
}

#[test]
fn the_sheet_follows_the_solid_through_parameter_changes_undo_and_reopening() {
    let (t, k, r) = (2.0, 0.44, 2.0);
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "L", "expression": "100 mm"}));
    run(&mut s, "parameters.add", json!({"name": "T", "expression": "2 mm"}));
    // The stock is the parameter the shell is made with.
    run(
        &mut s,
        "sheet.manage_rules",
        json!({"name": "Test", "thickness": "T", "k_factor": format!("{k}"), "bend_radius": "2 mm", "gap": "0.5 mm", "active": true}),
    );
    run(&mut s, "solid.box", json!({"length": "L", "width": 60, "height": 30, "body_name": "Tray"}));
    run(&mut s, "solid.shell", json!({"faces": [[50, 30, 30]], "thickness": "T"}));
    run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES}));
    let bd = |t: f64| deduction(FRAC_PI_2, r, t, k);
    assert!(same_size(flat_size(&mut s), (160.0 - 2.0 * bd(t), 120.0 - 2.0 * bd(t)), 1e-6));
    // Longer: the right-hand bend edge moved from x = 100 to x = 140 and is found by its name.
    run(&mut s, "parameters.change", json!({"name": "L", "expression": "140 mm"}));
    assert!(s.model.results.iter().all(|x| x.error.is_none()), "{:?}", s.model.results.iter().map(|x| (&x.name, &x.error)).collect::<Vec<_>>());
    assert!(same_size(flat_size(&mut s), (200.0 - 2.0 * bd(t), 120.0 - 2.0 * bd(t)), 1e-6), "{:?}", flat_size(&mut s));
    let (_, hi) = bbox(&mut s);
    assert!((hi[0] - 140.0).abs() < 1e-6, "{hi:?}");
    // Thicker stock: the rule's thickness, the shell's parameter, is the sheet's.
    run(&mut s, "parameters.change", json!({"name": "T", "expression": "3 mm"}));
    assert!(s.model.results.iter().all(|x| x.error.is_none()));
    assert!((flat(&mut s)["thickness"].as_f64().unwrap_or(0.0) - 3.0).abs() < 1e-9);
    let thick = (200.0 - 2.0 * bd(3.0), 120.0 - 2.0 * bd(3.0));
    assert!(same_size(flat_size(&mut s), thick, 1e-6), "{:?}", flat_size(&mut s));
    run(&mut s, "edit.undo", json!({}));
    assert!(same_size(flat_size(&mut s), (200.0 - 2.0 * bd(t), 120.0 - 2.0 * bd(t)), 1e-6));
    run(&mut s, "edit.redo", json!({}));
    assert!(same_size(flat_size(&mut s), thick, 1e-6));
    // The design file keeps the bend edges, and reopens to the same sheet.
    let saved = s.doc.to_json();
    assert!(saved.contains("\"bends\""), "{saved}");
    let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
    assert!(same_size(flat_size(&mut reopened), thick, 1e-6));
    // Bend edges came with format 17: a build from before them asks for an update.
    let version = serde_json::from_str::<Value>(&saved).unwrap()["format"].as_str().and_then(solidcraft_doc::format::version_of);
    assert!(version >= Some(17), "{version:?}");
}

/// A plate conversion saves without `bends`, as it always did. A design from before bend edges
/// (format 16) with one converted a plate of even thickness as one sheet from the face it picked:
/// it opens as Recognize of that plate from that face (format pending sheet-surface-convert), the
/// sheet Recognize makes of it: 100 x 60 flat and 100 x 60 x 2 = 12000 mm³ under a 2 mm rule.
#[test]
fn designs_from_before_bend_edges_open_as_recognize_of_the_plate() {
    let plate = |s: &mut Session| {
        rule(s, "Test", 2.0, 0.44, 2.0, 0.5);
        run(s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Plate"}));
    };
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [50, 30, 2]}));
    let mut older: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
    assert!(!older.to_string().contains("\"bends\""), "{older}");
    older["format"] = json!("solidcraft/16");
    let doc = solidcraft_doc::Document::from_json(&older.to_string()).unwrap();
    // An older design keeps the numbering of the pieces it was saved with (#3902), and the order
    // of the pieces it splits bodies into (#21552).
    let mut same = solidcraft_doc::Document::clone(&s.doc);
    // Its features with saved face names resolve a bare name by the piece its point lies on
    // (format pending plain-face-names).
    same.features.iter_mut().for_each(|f| {
        (f.kernel_piece_order, f.least_face_piece_order) = (true, true);
        f.plain_face_names = !f.face_names.is_empty();
    });
    // Its rules' hem gaps were inner radii: doubled, they are the same hems (format pending
    // sheet-hem-gap).
    same.sheet.rules.iter_mut().for_each(|r| r.hem_gap = format!("2 * ({})", r.hem_gap));
    // Its plate conversion is Recognize of the same body from the same face, under the same rule.
    for f in &mut same.features {
        if let solidcraft_doc::FeatureKind::SheetConvert { body, face, rule, .. } = &f.kind {
            let kind = solidcraft_doc::FeatureKind::SheetRecognize {
                body: body.clone(),
                face: Some(*face),
                skip: Vec::new(),
                bends: Vec::new(),
                rule: rule.clone(),
                keep_radii: false,
            };
            f.kind = kind;
        }
    }
    assert_eq!(doc, same);
    let mut reopened = Session::new(doc);
    assert!(reopened.model.results.iter().all(|x| x.error.is_none()));
    assert!(same_size(flat_size(&mut reopened), (100.0, 60.0), 1e-9), "{:?}", flat_size(&mut reopened));
    assert!((volume(&mut reopened) - 100.0 * 60.0 * 2.0).abs() < 1e-6);
    let mut recognized = Session::default();
    plate(&mut recognized);
    run(&mut recognized, "sheet.recognize", json!({"body": "Plate", "face": [50, 30, 2]}));
    assert_eq!(flat(&mut reopened), flat(&mut recognized));
}

#[test]
fn bend_edges_changed_in_an_edit_are_the_ones_bent() {
    let (t, k, r) = (2.0, 0.44, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    tray(&mut s, t);
    let made = run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES}));
    // Only the two long walls: a channel as long as the tray, 60 + 2 x 30 less two deductions
    // across. (By the names of the first two edges it would be the front and the right wall.)
    run(&mut s, "timeline.edit", json!({"feature": made["feature"], "set": {"bends": [BOTTOM_EDGES[0], BOTTOM_EDGES[2]]}}));
    let rows = bend_rows(&mut s);
    assert!(rows.len() == 2 && rows.iter().all(|row| row.0 == 90 && row.1 == "down" && (row.2 - 100.0).abs() < 1e-6), "{rows:?}");
    let across = 120.0 - 2.0 * deduction(FRAC_PI_2, r, t, k);
    assert!(same_size(flat_size(&mut s), (100.0, across), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    // Its end walls are no faces of the sheet any more: the channel is open at both ends.
    let expect = t * 100.0 * ((60.0 - 2.0 * (r + t)) + 2.0 * (30.0 - (r + t)) + PI * (r + t / 2.0));
    assert!((volume(&mut s) - expect).abs() < 2e-3 * expect, "{} vs {expect}", volume(&mut s));
}

/// A channel 40 wide with walls 30 high (outside sizes), 2 thick and 100 long, its two corners
/// drawn as chamfers, as a model without bend radii draws a bend: 4 along each outer face and 2
/// along each inner one, the chords of an R 2 bend's outside (R + T) and inside (R).
fn chamfered_channel(s: &mut Session) {
    let pts = [[0, 30], [0, 4], [4, 0], [36, 0], [40, 4], [40, 30], [38, 30], [38, 4], [36, 2], [4, 2], [2, 4], [2, 30]];
    run(s, "sketch.create", json!({"plane": "XY", "name": "Channel"}));
    run(s, "sketch.line", json!({"points": pts, "closed": true}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Channel", "distance": 100, "body_name": "Channel"}));
}

/// A chamfer is a face of its own (#6748): a bend picked in its middle is refused, and its edges
/// are the ones to pick.
#[test]
fn a_bend_picked_on_a_chamfer_is_refused() {
    let mut s = Session::default();
    rule(&mut s, "Test", 2.0, 0.5, 3.0, 0.5);
    chamfered_channel(&mut s);
    let e = s.execute("sheet.convert", &json!({"body": "Channel", "face": [20, 0, 50], "bends": [[2, 2, 50], [38, 2, 50]]})).unwrap_err().to_string();
    assert!(e.contains("the bend at (2.000, 2.000, 50.000) is on a face, not an edge"), "{e}");
    assert!(s.model.state().surface_sheets.is_empty());
}

/// Chamfer bends beside holes: [`chamfered_channel`] with a 6 mm hole in its web 20 from the
/// left sharp corner and one 18 up its right leg, the chamfers' outer edges picked as bends (a
/// chamfer is a face of its own: see [`a_bend_picked_on_a_chamfer_is_refused`]). The holes land
/// from the virtual sharps, the edges picked, where each bend's two faces meet.
#[test]
fn holes_beside_chamfer_bends_land_from_the_virtual_sharps() {
    let (t, k, r) = (2.0, 0.5, 3.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    chamfered_channel(&mut s);
    run(&mut s, "solid.hole", json!({"position": [20, 0, 30], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [40, 18, 70], "diameter": 6, "depth": 3}));
    run(&mut s, "sheet.convert", json!({"body": "Channel", "face": [20, 0, 80], "bends": [[0, 4, 50], [4, 0, 50], [36, 0, 50], [40, 4, 50]]}));
    // Four 45° bends the channel's length, turning toward the material behind the face picked,
    // away from the reader of the flat: down (see the shelled tray's test).
    let rows = bend_rows(&mut s);
    assert!(rows.len() == 4 && rows.iter().all(|row| row.0 == 45 && row.1 == "down" && (row.2 - 100.0).abs() < 1e-6), "{rows:?}");
    // T 2, R 3, K 0.5: a 45° bend is set back s0 = (R + T)·tan 22.5° = 5 (√2 − 1) = 2.0711 from
    // its sharp on the outside, BA = (π/4)(R + K T) = π, BD = 2 s0 − BA = 10 (√2 − 1) − π =
    // 1.000543. The flat is the outside lengths, the walls 26 (30 less the chamfer's 4), the
    // chamfers 4√2 and the web 32, less four BD: 84 + 8√2 − 4 BD = 124 − 32√2 + 4π = 91.311537.
    // (On main the chamfers' middles were picked, each one 90° bend at the sharp of the wall and
    // the web, the chamfer no face of the sheet: 100 − 2 (10 − 2π) = 92.566371. Convert refuses
    // that pick now, so the sheet here is another one, its numbers its own.)
    let bd = deduction(PI / 4.0, r, t, k);
    assert!((bd - (10.0 * (SQRT_2 - 1.0) - PI)).abs() < 1e-12);
    let across = 84.0 + 8.0 * SQRT_2 - 4.0 * bd;
    assert!((across - 91.311537).abs() < 1e-6);
    assert!(same_size(flat_size(&mut s), (across, 100.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    // From the web's hole: 16 to the right chamfer's sharp, 4√2 across the chamfer and 14 up the
    // leg to its hole, less two BD, 50 − 16√2 + 2π = 33.655768 (main: 20 and 18 less one 90° BD,
    // 34.283185); 40 along.
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 2 && circles.iter().all(|(radius, _)| (radius - 3.0).abs() < 1e-9), "{circles:?}");
    let d = [circles[1].1[0] - circles[0].1[0], circles[1].1[1] - circles[0].1[1]];
    let apart = 30.0 + 4.0 * SQRT_2 - 2.0 * bd;
    assert!((apart - 33.655768).abs() < 1e-6);
    assert!(same_size((d[0].abs(), d[1].abs()), (apart, 40.0), 1e-6), "{d:?}");
    // Five flat strips between the setbacks and four 45° bends on the neutral radius R + T/2, less
    // the holes.
    let s0 = (r + t) * (PI / 8.0).det_tan();
    let strips = 2.0 * (26.0 - s0) + 2.0 * (4.0 * SQRT_2 - 2.0 * s0) + (32.0 - 2.0 * s0);
    let expect = t * 100.0 * (strips + 4.0 * (PI / 4.0) * (r + t / 2.0)) - 2.0 * t * 9.0 * PI;
    assert!((volume(&mut s) - expect).abs() < 2e-3 * expect, "{} vs {expect}", volume(&mut s));
}

/// A strip `t` thick along the polyline `outer` (its material to the left of the way the line
/// runs, as [`section`]), extruded `len` along z as the body `Section`, its corners bent as a
/// sheet metal model draws them: an arc of radius `ri` on the inside of each bend and one of
/// `ri + t` on the outside, about one axis. Returns, per corner, a point in the middle of its
/// outer arc and one in the middle of its inner arc.
fn bent_section(s: &mut Session, outer: &[(f64, f64)], t: f64, ri: f64, len: f64) -> Vec<([f64; 3], [f64; 3])> {
    let n = outer.len();
    let dir = |i: usize| {
        let (a, b) = (outer[i], outer[i + 1]);
        let l = (b.0 - a.0).det_hypot(b.1 - a.1);
        ((b.0 - a.0) / l, (b.1 - a.1) / l)
    };
    let left = |d: (f64, f64)| (-d.1, d.0);
    let at = |p: (f64, f64), d: (f64, f64), k: f64| (p.0 + d.0 * k, p.1 + d.1 * k);
    // Per corner: where its arc starts and ends on the line's surface and on the other face, the
    // middles of those two arcs, and the middles of its outer and its inner arc.
    let mut corners = Vec::new();
    for (i, &c) in outer.iter().enumerate().take(n - 1).skip(1) {
        let (d0, d1) = (dir(i - 1), dir(i));
        let (cross, dot) = (d0.0 * d1.1 - d0.1 * d1.0, d0.0 * d1.0 + d0.1 * d1.1);
        let theta = cross.abs().det_atan2(dot);
        // Turning toward the material, this surface is the bend's outside.
        let (rp, ro) = if cross > 0.0 { (ri + t, ri) } else { (ri, ri + t) };
        let a = at(c, d0, -rp * (theta / 2.0).det_tan());
        let b = at(c, d1, rp * (theta / 2.0).det_tan());
        let centre = at(a, left(d0), if cross > 0.0 { rp } else { -rp });
        let (ai, bi) = (at(a, left(d0), t), at(b, left(d1), t));
        let l = (c.0 - centre.0).det_hypot(c.1 - centre.1);
        let mid = |r: f64| (centre.0 + (c.0 - centre.0) / l * r, centre.1 + (c.1 - centre.1) / l * r);
        corners.push((a, b, ai, bi, mid(rp), mid(ro), (mid(ri + t), mid(ri))));
    }
    let xy = |p: (f64, f64)| [p.0, p.1];
    run(s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
    let mut from = outer[0];
    for &(a, b, _, _, m, ..) in &corners {
        run(s, "sketch.line", json!({"points": [xy(from), xy(a)]}));
        run(s, "sketch.arc.three_point", json!({"start": xy(a), "end": xy(b), "through": xy(m)}));
        from = b;
    }
    let (last, first) = (at(outer[n - 1], left(dir(n - 2)), t), at(outer[0], left(dir(0)), t));
    run(s, "sketch.line", json!({"points": [xy(from), xy(outer[n - 1]), xy(last)]}));
    from = last;
    for &(_, _, ai, bi, _, m, _) in corners.iter().rev() {
        run(s, "sketch.line", json!({"points": [xy(from), xy(bi)]}));
        run(s, "sketch.arc.three_point", json!({"start": xy(bi), "end": xy(ai), "through": xy(m)}));
        from = ai;
    }
    run(s, "sketch.line", json!({"points": [xy(from), xy(first), xy(outer[0])]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Section", "distance": len, "body_name": "Section"}));
    let z = len / 2.0;
    corners.iter().map(|&(.., (m, mi))| ([m.0, m.1, z], [mi.0, mi.1, z])).collect()
}

/// A bend modelled with another radius than the rule's takes the rule's (#6748): the tooling makes
/// the part. The corner, an inside radius of one thickness, is a bend of the rule's radius at the
/// legs' virtual sharp, picked on either cylinder, from either side of the sheet. An L: a base 60
/// and a leg 40 to the sharp corner outside, 2 thick and 100 long, its corner modelled R 2 inside
/// and R 4 outside, under a rule that bends R 3. Recognized (#6748): read from either side, as
/// Recognize alone reads a bent part's two sides.
#[test]
fn a_bend_modelled_with_another_radius_takes_the_rules() {
    let (t, k, r) = (2.0, 0.5, 3.0);
    // The outside lengths less a deduction at the rule's radius; from the inside, the inside
    // lengths less 2 R - π/2 (R + K T), the same blank.
    let across = 60.0 + 40.0 - deduction(FRAC_PI_2, r, t, k);
    assert!((58.0 + 38.0 - 2.0 * r + FRAC_PI_2 * (r + k * t) - across).abs() < 1e-9);
    for (face, inner_pick) in [([30.0, 0.0, 50.0], false), ([30.0, 0.0, 50.0], true), ([30.0, 2.0, 50.0], false), ([30.0, 2.0, 50.0], true)] {
        let mut s = Session::default();
        rule(&mut s, "Test", t, k, r, 0.5);
        let (outer, inner) = bent_section(&mut s, &[(0.0, 40.0), (0.0, 0.0), (60.0, 0.0)], t, 2.0, 100.0)[0];
        let bend = if inner_pick { inner } else { outer };
        run(&mut s, "sheet.recognize", json!({"body": "Section", "face": face, "bends": [bend]}));
        let f = flat(&mut s);
        let radii: Vec<f64> = f["bends"].as_array().into_iter().flatten().filter_map(|b| b["radius"].as_f64()).collect();
        assert!(f["rolls"] == 0 && radii.len() == 1 && (radii[0] - r).abs() < 1e-9, "{face:?} {bend:?}: {f}");
        assert!(same_size(flat_size(&mut s), (across, 100.0), 1e-6), "{face:?} {bend:?}: {:?} vs {across}", flat_size(&mut s));
        // K one half: the folded metal is the flat's.
        let metal = across * 100.0 * t;
        assert!((volume(&mut s) - metal).abs() < 1e-6 * metal, "{face:?} {bend:?}: {} vs {metal}", volume(&mut s));
    }
}

/// Convert takes a modelled bend picked on either of its cylinders (#6748): a pick on the one
/// across the thickness from the face picked (the outside, the face picked inside, or the other
/// way round) is a pick of the bend on the face's side, whose faces are the sheet's. Otherwise
/// that cylinder and the faces it runs into would be panels too, the rule's thickness behind each
/// meeting the face's. `main`'s Convert took it so (its
/// `a_bend_modelled_with_its_radius_is_one_bend_of_the_rules_radius`). The L of
/// `a_bend_modelled_with_another_radius_takes_the_rules` under its rule: Convert takes the rule's
/// thickness behind the face, which is the L's own, so the sheet is the one Recognize reads, the
/// same blank and metal from either face with either pick.
#[test]
fn a_bend_picked_on_the_cylinder_across_from_the_face_converts_as_the_face_sides() {
    let (t, k, r) = (2.0, 0.5, 3.0);
    let across = 60.0 + 40.0 - deduction(FRAC_PI_2, r, t, k);
    for (face, inner_pick) in [([30.0, 0.0, 50.0], false), ([30.0, 0.0, 50.0], true), ([30.0, 2.0, 50.0], false), ([30.0, 2.0, 50.0], true)] {
        let mut s = Session::default();
        rule(&mut s, "Test", t, k, r, 0.5);
        let (outer, inner) = bent_section(&mut s, &[(0.0, 40.0), (0.0, 0.0), (60.0, 0.0)], t, 2.0, 100.0)[0];
        let bend = if inner_pick { inner } else { outer };
        run(&mut s, "sheet.convert", json!({"body": "Section", "face": face, "bends": [bend]}));
        let f = flat(&mut s);
        let radii: Vec<f64> = f["bends"].as_array().into_iter().flatten().filter_map(|b| b["radius"].as_f64()).collect();
        assert!(f["rolls"] == 0 && radii.len() == 1 && (radii[0] - r).abs() < 1e-9, "{face:?} {bend:?}: {f}");
        assert!(same_size(flat_size(&mut s), (across, 100.0), 1e-6), "{face:?} {bend:?}: {:?} vs {across}", flat_size(&mut s));
        let metal = across * 100.0 * t;
        assert!((volume(&mut s) - metal).abs() < 1e-6 * metal, "{face:?} {bend:?}: {} vs {metal}", volume(&mut s));
    }
}

/// The L section of #9644: outside 60 x 40, 2 thick, 100 long, its bend drawn as arcs through
/// `outer` and `inner` on the diagonal, inside R 2 about (4, 4). The exact points are 4 - 4/√2 and
/// 4 - 2/√2.
fn drawn_l(s: &mut Session, outer: f64, inner: f64) {
    rule(s, "Test", 2.0, 0.44, 2.0, 0.5);
    run(s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
    run(s, "sketch.line", json!({"points": [[0, 40], [0, 4]]}));
    run(s, "sketch.arc.three_point", json!({"start": [0, 4], "end": [4, 0], "through": [outer, outer]}));
    run(s, "sketch.line", json!({"points": [[4, 0], [60, 0], [60, 2], [4, 2]]}));
    run(s, "sketch.arc.three_point", json!({"start": [4, 2], "end": [2, 4], "through": [inner, inner]}));
    run(s, "sketch.line", json!({"points": [[2, 4], [2, 40], [0, 40]]}));
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Section", "distance": 100, "body_name": "Section"}));
}

/// #9644: a bend drawn with rounded coordinates meets its walls a hair off smoothly (here about
/// 0.0013°), and converts like the exact one. The wall it runs into was left out of the sheet
/// without a word. Picked on either cylinder, from either side, with the wall picked too or not,
/// and recognized: the solid is the rule's L, (56·2 + 36·2 + (π/4)(4² − 2²)) x 100 = 19342.477796,
/// and its flat 56 + 36 + (π/2)(2 + 0.44·2) by 100.
#[test]
fn a_bend_drawn_with_rounded_coordinates_keeps_both_its_walls() {
    let solid = (56.0 * 2.0 + 36.0 * 2.0 + FRAC_PI_4 * 12.0) * 100.0;
    let across = 56.0 + 36.0 + FRAC_PI_2 * 2.88;
    let (outer, inner) = (1.1716, 2.5858);
    let mut ways = vec![("sheet.recognize", json!({"body": "Section", "rule": "Test"}))];
    for pick in [[outer, outer, 50.0], [inner, inner, 50.0]] {
        ways.push(("sheet.convert", json!({"body": "Section", "face": [30, 0, 50], "bends": [pick]})));
        ways.push(("sheet.convert", json!({"body": "Section", "face": [30, 2, 50], "bends": [pick]})));
        ways.push(("sheet.convert", json!({"body": "Section", "face": [30, 0, 50], "faces": [[0, 30, 50]], "bends": [pick]})));
    }
    for (command, params) in ways {
        let mut s = Session::default();
        drawn_l(&mut s, outer, inner);
        run(&mut s, command, params.clone());
        assert!((volume(&mut s) - solid).abs() < 1e-3, "{command} {params}: {} vs {solid}", volume(&mut s));
        assert!(same_size(flat_size(&mut s), (across, 100.0), 1e-4), "{command} {params}: {:?} vs {across}", flat_size(&mut s));
        assert_eq!(bend_rows(&mut s).len(), 1, "{command} {params}");
    }
}

/// #9644, its script: the same L with a slot cut through the bend, 20 long, from 200° to 220°
/// round the axis, keeps both its walls and the slot: the L less a 20° wedge of the bend between
/// r 2 and 4, 20·(π/18)·(4² − 2²) = 41.887902 mm³. The slot is one cut-out of the flat.
#[test]
fn a_slot_in_a_bend_drawn_with_rounded_coordinates_converts_with_both_walls() {
    let solid = (56.0 * 2.0 + 36.0 * 2.0 + FRAC_PI_4 * 12.0) * 100.0 - 20.0 * PI / 18.0 * 12.0;
    let mut s = Session::default();
    drawn_l(&mut s, 1.1716, 2.5858);
    run(&mut s, "sketch.create", json!({"plane": {"origin": [4, 4, 0], "x_dir": [-0.866, -0.5, 0], "y_dir": [0, 0, 1]}, "name": "Slot"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [1, 40], "p1": [5, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    let axis = json!({"origin": [4, 4, 0], "dir": [0, 0, 1]});
    run(&mut s, "solid.revolve", json!({"sketch": "Slot", "axis": axis, "angle": "20 deg", "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "sheet.convert", json!({"body": "Section", "face": [30, 0, 50], "bends": [[1.1716, 1.1716, 50]]}));
    assert!((volume(&mut s) - solid).abs() < 1e-3, "{} vs {solid}", volume(&mut s));
    assert_eq!(flat(&mut s)["cutout_shapes"].as_array().map_or(0, Vec::len), 1);
}

/// #9644's second case: the same slot cut in the flat, wholly inside the bend's zone (5/9 to 7/9
/// of the way across it from the base), folds back to the same wedge out of the bend.
#[test]
fn a_slot_cut_inside_an_unfolded_bend_zone_folds_to_its_angle() {
    let solid = (56.0 * 2.0 + 36.0 * 2.0 + FRAC_PI_4 * 12.0) * 100.0 - 20.0 * PI / 18.0 * 12.0;
    let zone = FRAC_PI_2 * 2.88;
    let mut s = Session::default();
    drawn_l(&mut s, 4.0 - 4.0 / SQRT_2, 4.0 - 2.0 / SQRT_2);
    run(&mut s, "sheet.convert", json!({"body": "Section", "face": [30, 0, 50], "bends": [[1.1716, 1.1716, 50]]}));
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Cut"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [4.0 - zone * 7.0 / 9.0, 40], "p1": [4.0 - zone * 5.0 / 9.0, 60]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 10, "direction": "symmetric", "operation": "cut"}));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - solid).abs() < 1e-3, "{} vs {solid}", volume(&mut s));
    // On the mid radius, 3 from the axis: material up to 200° and from 220°.
    let at = |deg: f64| [4.0 + 3.0 * deg.to_radians().det_cos(), 4.0 + 3.0 * deg.to_radians().det_sin(), 50.0];
    let r = run(&mut s, "inspect.classify_points", json!({"body": "Section", "points": [at(199.0), at(201.0), at(219.0), at(221.0)]}));
    let classes: Vec<&str> = r["results"].as_array().into_iter().flatten().filter_map(|c| c["class"].as_str()).collect();
    assert_eq!(classes, ["inside", "outside", "outside", "inside"]);
}

/// #9644: a bend whose round misses its walls by more than a hair (0.01 mm off on the diagonal,
/// about half a degree) is refused, and says where and by how much; the wall is not left out.
#[test]
fn a_bend_that_only_nearly_runs_into_its_wall_is_refused() {
    let mut s = Session::default();
    drawn_l(&mut s, 1.18157, 2.5858);
    let before = volume(&mut s);
    let e = s.execute("sheet.convert", &json!({"body": "Section", "face": [30, 0, 50], "bends": [[1.18157, 1.18157, 50]]})).unwrap_err().to_string();
    assert!(e.contains("the bend's round meets the face beside it at") && e.contains("not smoothly"), "{e}");
    assert_eq!(volume(&mut s), before);
}

/// Whether a cylinder modelled between two planes is a bend or a roll is its inside radius in the
/// rule's thicknesses (Convert reads no thickness of the body's): short of 10^0.7 (about 5), where
/// DIN 6935's correction of the neutral fiber reaches 1, a bend, bent with the rule's radius; from
/// there a roll, which keeps the model's radius and has its lines in the flat. A bend is developed
/// with the rule's K-factor, a roll at K 0.5 (DIN 6935's mid-thickness). T 2: the line is at
/// 2 · 10^0.7 = 10.0237, so an inside radius of 10
/// is a bend and one of 10.05 a roll.
#[test]
fn a_modelled_corner_is_a_bend_short_of_about_five_thicknesses_and_a_roll_from_there() {
    let t = 2.0;
    for (inside, bend) in [(10.0, true), (10.05, false)] {
        let mut s = Session::default();
        rule(&mut s, "Test", t, 0.5, 2.0, 0.5);
        let (outer, _) = bent_section(&mut s, &[(0.0, 60.0), (0.0, 0.0), (80.0, 0.0)], t, inside, 50.0)[0];
        let solid = volume(&mut s);
        run(&mut s, "sheet.convert", json!({"body": "Section", "face": [40.0, 0.0, 25.0], "bends": [outer]}));
        let f = flat(&mut s);
        let (bends, rolls, lines) =
            (f["bends"].as_array().map_or(0, Vec::len), f["rolls"].as_u64().unwrap_or(0), f["roll_lines"].as_array().map_or(0, Vec::len));
        assert_eq!((bends, rolls, lines), if bend { (1, 0, 0) } else { (0, 1, 3) }, "{inside}: {f}");
        if bend {
            // The rule's radius, as the tooling bends it.
            assert_eq!(f["bends"][0]["radius"].as_f64(), Some(2.0), "{f}");
        } else {
            // A roll keeps the model's.
            assert!((volume(&mut s) - solid).abs() < 1e-6 * solid, "{inside}: {} vs {solid}", volume(&mut s));
        }
    }
}

#[test]
fn a_channel_with_its_bends_modelled_folds_back_into_itself_under_its_own_radius() {
    // A channel 40 wide with walls 30 high to the sharp corners outside, 2 thick and 100 long,
    // bent R 2 inside, R 4 outside. Under a rule of that radius the sheet is the model.
    let (t, k, r) = (2.0, 0.44, 2.0);
    let channel = |s: &mut Session| {
        rule(s, "Test", t, k, r, 0.5);
        bent_section(s, &[(0.0, 30.0), (0.0, 0.0), (40.0, 0.0), (40.0, 30.0)], t, r, 100.0)
    };
    let mut s = Session::default();
    let corners = channel(&mut s);
    let solid = volume(&mut s);
    // Two flat walls, the base and two quarter rounds on the neutral radius R + T/2.
    let expect = t * 100.0 * (2.0 * (30.0 - (r + t)) + (40.0 - 2.0 * (r + t)) + PI * (r + t / 2.0));
    assert!((solid - expect).abs() < 2e-3 * expect, "{solid} vs {expect}");
    // One bend picked on its outer cylinder, the other on its inner one: Recognize reads the
    // channel's two sides (#6748).
    run(&mut s, "sheet.recognize", json!({"body": "Section", "face": [20, 0, 50], "bends": [corners[0].0, corners[1].1]}));
    let f = flat(&mut s);
    assert!(f["rolls"] == 0 && f["bends"].as_array().map(Vec::len) == Some(2), "{f}");
    // 30 + 40 + 30 less two deductions, 2 (R + T) - π/2 (R + K T) each.
    let across = 100.0 - 2.0 * deduction(FRAC_PI_2, r, t, k);
    assert!(same_size(flat_size(&mut s), (across, 100.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    // The same solid as before: its volume and its box.
    assert!((volume(&mut s) - solid).abs() < 1e-3 * solid, "{} vs {solid}", volume(&mut s));
    let (lo, hi) = bbox(&mut s);
    assert!(
        lo.iter().all(|v| v.abs() < 1e-6) && (hi[0] - 40.0).abs() < 1e-6 && (hi[1] - 30.0).abs() < 1e-6 && (hi[2] - 100.0).abs() < 1e-6,
        "{lo:?} {hi:?}"
    );
    // Unfold and refold keep it.
    run(&mut s, "sheet.unfold", json!({}));
    let (lo, hi) = bbox(&mut s);
    let flat_box = [(hi[0] - lo[0], hi[1] - lo[1]), (hi[0] - lo[0], hi[2] - lo[2]), (hi[1] - lo[1], hi[2] - lo[2])];
    assert!(flat_box.iter().any(|b| same_size(*b, (across, 100.0), 1e-6)), "{lo:?} {hi:?}");
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - solid).abs() < 1e-3 * solid);
}

/// A recognized shell is the rule's, as the tooling makes it (#6748): an L shell 2 thick, its bend
/// modelled R 2 inside, recognized under the default rule (2.5 thick, bends R `Thickness`) is a
/// sheet 2.5 thick bent R 2.5 from its picked side; an edge flange added to it bends R 2.5.
#[test]
fn a_converted_shell_takes_the_rules_thickness_and_radius() {
    let mut s = Session::default();
    let (outer, _) = bent_section(&mut s, &[(0.0, 40.0), (0.0, 0.0), (60.0, 0.0)], 2.0, 2.0, 100.0)[0];
    run(&mut s, "sheet.recognize", json!({"body": "Section", "face": [30, 0, 50], "bends": [outer]}));
    let f = flat(&mut s);
    let radii = |f: &Value| f["bends"].as_array().into_iter().flatten().filter_map(|b| b["radius"].as_f64()).collect::<Vec<f64>>();
    assert!(f["thickness"].as_f64() == Some(2.5) && f["rolls"] == 0 && radii(&f).iter().all(|r| (r - 2.5).abs() < 1e-9), "{f}");
    run(&mut s, "sheet.flange", json!({"edges": [[0, 40, 50]], "height": 10}));
    let f = flat(&mut s);
    assert!(radii(&f).len() == 2 && radii(&f).iter().all(|r| (r - 2.5).abs() < 1e-9), "{f}");
}

/// A block's filleted edge is a bend of the rule's radius (#6748): its bottom edge rounded R 5, the
/// rule's thickness taken inward, an L with a 100 base and a 30 wall outside rounded R 3 inside
/// (one and a half thicknesses, short of a roll's), bent R 2 at its virtual sharp.
#[test]
fn a_filleted_edge_of_a_solid_block_is_a_bend_of_the_rules_radius() {
    let (t, k, r) = (2.0, 0.44, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 30, "body_name": "Block"}));
    run(&mut s, "solid.fillet", json!({"edges": [[100, 30, 0]], "radius": 5}));
    let h = 5.0 * (1.0 - 0.5f64.sqrt());
    run(&mut s, "sheet.convert", json!({"body": "Block", "face": [50, 30, 0], "bends": [[100.0 - h, 30.0, h]]}));
    let f = flat(&mut s);
    assert!(f["rolls"] == 0 && f["bends"][0]["radius"].as_f64().is_some_and(|x| (x - r).abs() < 1e-9), "{f}");
    // The outside lengths to the sharp corner less a deduction at the rule's radius.
    let across = 100.0 + 30.0 - deduction(FRAC_PI_2, r, t, k);
    assert!(same_size(flat_size(&mut s), (across, 60.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
}

#[test]
fn edge_flanges_and_cuts_work_on_a_converted_sheet() {
    let mut s = Session::default();
    rule(&mut s, "Test", 2.0, 0.44, 2.0, 0.5);
    tray(&mut s, 2.0);
    run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES}));
    let v0 = volume(&mut s);
    // A return flange on the front wall's top edge.
    run(&mut s, "sheet.flange", json!({"edges": [[50, 0, 30]], "height": 10, "angle": 90}));
    let v1 = volume(&mut s);
    assert!(v1 > v0 + 500.0, "{v0} {v1}");
    assert_eq!(bend_rows(&mut s).len(), 5);
    // A hole cut in the flat stays in the base when the tray is folded again.
    run(&mut s, "sheet.unfold", json!({}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Hole"}));
    run(&mut s, "sketch.circle.center", json!({"center": [50, 30], "radius": 5}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Hole", "distance": 10, "operation": "cut", "direction": "symmetric"}));
    run(&mut s, "sheet.refold", json!({}));
    assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), Some(1));
    let hole = PI * 25.0 * 2.0;
    assert!((volume(&mut s) - (v1 - hole)).abs() < 2e-3 * v1, "{} vs {}", volume(&mut s), v1 - hole);
}

#[test]
fn conversions_that_cannot_work_say_why() {
    let mut s = Session::default();
    rule(&mut s, "Wide", 2.0, 0.44, 40.0, 0.5);
    rule(&mut s, "Test", 2.0, 0.44, 2.0, 0.5);
    tray(&mut s, 2.0);
    let err = |s: &mut Session, p: Value| s.execute("sheet.convert", &p).err().map(|e| e.to_string()).unwrap_or_default();
    // A bend that doesn't reach the picked face through other bends.
    let e = err(&mut s, json!({"body": "Tray", "face": [50, 30, 0], "bends": [[0, 0, 15]]}));
    assert!(e.contains("is not between two faces of the sheet"), "{e}");
    // No edge there, and no face there.
    let e = err(&mut s, json!({"body": "Tray", "face": [50, 30, 0], "bends": [[50, 30, 0]]}));
    assert!(e.contains("is on a face, not an edge"), "{e}");
    let e = err(&mut s, json!({"body": "Tray", "face": [50, 30, 0], "bends": [[50, 30, -20]]}));
    assert!(e.contains("no edge"), "{e}");
    let e = err(&mut s, json!({"body": "Tray", "face": [50, 30, -20], "bends": BOTTOM_EDGES}));
    assert!(e.contains("no face"), "{e}");
    // A loop of bends.
    let mut bends: Vec<[f64; 3]> = BOTTOM_EDGES.to_vec();
    bends.push([0.0, 0.0, 15.0]);
    let e = err(&mut s, json!({"body": "Tray", "face": [50, 30, 0], "bends": bends}));
    assert!(e.contains("ring"), "{e}");
    // Walls shorter than their bends' setbacks (a 40 mm bend radius on 30 mm walls).
    let e = err(&mut s, json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES, "rule": "Wide"}));
    assert!(e.contains("is cut away by the rips at its ends"), "{e}");
    // The sheet's values are the rule's; an empty list of bends is not a plate.
    let e = err(&mut s, json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES, "thickness": 3}));
    assert!(e.contains("the sheet metal rule sets it"), "{e}");
    let e = err(&mut s, json!({"body": "Tray", "face": [50, 30, 0], "bends": []}));
    assert!(e.contains("1…1000"), "{e}");
    // Curved faces.
    let mut c = Session::default();
    run(&mut c, "solid.cylinder", json!({"radius": 10, "height": 30, "body_name": "Rod"}));
    let e = err(&mut c, json!({"body": "Rod", "face": [0, 0, 30], "bends": [[10, 0, 30]]}));
    assert!(e.contains("a bend on the edge of a roll"), "{e}");
    // Nothing changed.
    assert!(s.model.state().surface_sheets.is_empty() && c.model.state().surface_sheets.is_empty());
}

/// One side face of a plate written to STEP: flat from `a` to `b`, or a piece of a round wall
/// about `c` from `a` to `b` (counter-clockwise seen from +z when `ccw`).
#[derive(Clone, Copy)]
enum Wall {
    Flat([f64; 2], [f64; 2]),
    Round([f64; 2], [f64; 2], [f64; 2], bool),
}

impl Wall {
    fn ends(&self) -> ([f64; 2], [f64; 2]) {
        match *self {
            Wall::Flat(a, b) | Wall::Round(a, b, _, _) => (a, b),
        }
    }
}

/// A round hole of radius `r` about `c` (clockwise seen from +z), its wall in `pieces` cylinder
/// faces, the first seam at `seam` degrees.
fn hole(c: [f64; 2], r: f64, pieces: usize, seam: f64) -> Vec<Wall> {
    let at = |i: usize| {
        let a = (seam - 360.0 * i as f64 / pieces as f64).to_radians();
        [c[0] + r * a.det_cos(), c[1] + r * a.det_sin()]
    };
    (0..pieces).map(|i| Wall::Round(at(i), at(i + 1), c, false)).collect()
}

/// A rectangle (counter-clockwise), its bottom side split in two faces when `split`.
fn rectangle(w: f64, h: f64, split: bool) -> Vec<Wall> {
    let mut walls = if split {
        vec![Wall::Flat([0.0, 0.0], [w / 2.0, 0.0]), Wall::Flat([w / 2.0, 0.0], [w, 0.0])]
    } else {
        vec![Wall::Flat([0.0, 0.0], [w, 0.0])]
    };
    walls.extend([Wall::Flat([w, 0.0], [w, h]), Wall::Flat([w, h], [0.0, h]), Wall::Flat([0.0, h], [0.0, 0.0])]);
    walls
}

/// The entities of a STEP file, numbered as they are added; vertices and vertical edges once.
#[derive(Default)]
struct Step {
    lines: Vec<String>,
    vertices: Vec<([i64; 3], usize)>,
    verticals: Vec<([i64; 2], usize)>,
}

impl Step {
    fn add(&mut self, entity: String) -> usize {
        self.lines.push(format!("#{}={entity};", self.lines.len() + 1));
        self.lines.len()
    }

    fn point(&mut self, p: [f64; 3]) -> usize {
        self.add(format!("CARTESIAN_POINT('',({:.12},{:.12},{:.12}))", p[0], p[1], p[2]))
    }

    fn frame(&mut self, o: [f64; 3], z: [f64; 3], x: [f64; 3]) -> usize {
        let o = self.point(o);
        let z = self.add(format!("DIRECTION('',({:.12},{:.12},{:.12}))", z[0], z[1], z[2]));
        let x = self.add(format!("DIRECTION('',({:.12},{:.12},{:.12}))", x[0], x[1], x[2]));
        self.add(format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    }

    fn vertex(&mut self, p: [f64; 2], z: f64) -> usize {
        let key = [p[0], p[1], z].map(|v| (v * 1e9).round() as i64);
        if let Some((_, v)) = self.vertices.iter().find(|(k, _)| *k == key) {
            return *v;
        }
        let point = self.point([p[0], p[1], z]);
        let v = self.add(format!("VERTEX_POINT('',#{point})"));
        self.vertices.push((key, v));
        v
    }

    fn line(&mut self, a: [f64; 3], b: [f64; 3], va: usize, vb: usize) -> usize {
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let p = self.point(a);
        let dir = self.add(format!("DIRECTION('',({:.12},{:.12},{:.12}))", d[0] / l, d[1] / l, d[2] / l));
        let v = self.add(format!("VECTOR('',#{dir},{l:.12})"));
        let line = self.add(format!("LINE('',#{p},#{v})"));
        self.add(format!("EDGE_CURVE('',#{va},#{vb},#{line},.T.)"))
    }

    /// The wall's edge at height `z`.
    fn edge(&mut self, wall: Wall, z: f64) -> usize {
        let (a, b) = wall.ends();
        let (va, vb) = (self.vertex(a, z), self.vertex(b, z));
        match wall {
            Wall::Flat(..) => self.line([a[0], a[1], z], [b[0], b[1], z], va, vb),
            Wall::Round(_, _, c, ccw) => {
                let frame = self.frame([c[0], c[1], z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
                let r = (a[0] - c[0]).det_hypot(a[1] - c[1]);
                let circle = self.add(format!("CIRCLE('',#{frame},{r:.12})"));
                self.add(format!("EDGE_CURVE('',#{va},#{vb},#{circle},{})", if ccw { ".T." } else { ".F." }))
            }
        }
    }

    fn vertical(&mut self, p: [f64; 2], t: f64) -> usize {
        let key = p.map(|v| (v * 1e9).round() as i64);
        if let Some((_, e)) = self.verticals.iter().find(|(k, _)| *k == key) {
            return *e;
        }
        let (v0, v1) = (self.vertex(p, 0.0), self.vertex(p, t));
        let e = self.line([p[0], p[1], 0.0], [p[0], p[1], t], v0, v1);
        self.verticals.push((key, e));
        e
    }

    fn edge_loop(&mut self, edges: &[(usize, bool)]) -> usize {
        let oriented: Vec<String> = edges
            .iter()
            .map(|(e, forward)| format!("#{}", self.add(format!("ORIENTED_EDGE('',*,*,#{e},{})", if *forward { ".T." } else { ".F." }))))
            .collect();
        self.add(format!("EDGE_LOOP('',({}))", oriented.join(",")))
    }
}

/// STEP text of a plate `t` thick standing on z = 0, its outline `loops` (the outer one
/// counter-clockwise, holes clockwise, seen from +z) with one side face per wall: a plane, or a
/// cylinder piece. Hand-written, the way exporters that split closed faces write them.
fn plate_step(loops: &[Vec<Wall>], t: f64) -> String {
    let mut s = Step::default();
    let bottom: Vec<Vec<usize>> = loops.iter().map(|l| l.iter().map(|w| s.edge(*w, 0.0)).collect()).collect();
    let top: Vec<Vec<usize>> = loops.iter().map(|l| l.iter().map(|w| s.edge(*w, t)).collect()).collect();
    let mut faces = Vec::new();
    for (i, walls) in loops.iter().enumerate() {
        for (j, wall) in walls.iter().enumerate() {
            let (a, b) = wall.ends();
            let (va, vb) = (s.vertical(a, t), s.vertical(b, t));
            let lp = s.edge_loop(&[(bottom[i][j], true), (vb, true), (top[i][j], false), (va, false)]);
            let bound = s.add(format!("FACE_OUTER_BOUND('',#{lp},.T.)"));
            let (surface, sense) = match *wall {
                Wall::Flat(a, b) => {
                    let l = (b[0] - a[0]).det_hypot(b[1] - a[1]);
                    let (dx, dy) = ((b[0] - a[0]) / l, (b[1] - a[1]) / l);
                    let frame = s.frame([a[0], a[1], 0.0], [dy, -dx, 0.0], [dx, dy, 0.0]);
                    (s.add(format!("PLANE('',#{frame})")), true)
                }
                Wall::Round(a, _, c, ccw) => {
                    let frame = s.frame([c[0], c[1], 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
                    let r = (a[0] - c[0]).det_hypot(a[1] - c[1]);
                    (s.add(format!("CYLINDRICAL_SURFACE('',#{frame},{r:.12})")), ccw)
                }
            };
            faces.push(s.add(format!("ADVANCED_FACE('',(#{bound}),#{surface},{})", if sense { ".T." } else { ".F." })));
        }
    }
    for (z, edges, up) in [(t, &top, true), (0.0, &bottom, false)] {
        let mut bounds = Vec::new();
        for (i, es) in edges.iter().enumerate() {
            let walk: Vec<(usize, bool)> = if up { es.iter().map(|e| (*e, true)).collect() } else { es.iter().rev().map(|e| (*e, false)).collect() };
            let lp = s.edge_loop(&walk);
            bounds.push(format!("#{}", s.add(format!("{}('',#{lp},.T.)", if i == 0 { "FACE_OUTER_BOUND" } else { "FACE_BOUND" }))));
        }
        let frame = s.frame([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let plane = s.add(format!("PLANE('',#{frame})"));
        faces.push(s.add(format!("ADVANCED_FACE('',({}),#{plane},{})", bounds.join(","), if up { ".T." } else { ".F." })));
    }
    let faces: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
    let shell = s.add(format!("CLOSED_SHELL('',({}))", faces.join(",")));
    let brep = s.add(format!("MANIFOLD_SOLID_BREP('Plate',#{shell})"));
    s.add(format!("SHAPE_REPRESENTATION('',(#{brep}),$)"));
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('plate','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN {{ 1 0 10303 214 1 1 1 1 }}'));\nENDSEC;\nDATA;\n{}\nENDSEC;\nEND-ISO-10303-21;\n",
        s.lines.join("\n")
    )
}

/// The plate inserted from a STEP file and recognized as sheet metal (an import, #6748), its
/// surface the side of its top face at `pick`.
fn convert_step_plate(tag: &str, loops: &[Vec<Wall>], t: f64, pick: [f64; 2]) -> Session {
    let path = std::env::temp_dir().join(format!("solidcraft-split-walls-{tag}-{}.step", std::process::id()));
    std::fs::write(&path, plate_step(loops, t)).unwrap();
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    rule(&mut s, "Plate", t, 0.44, t, 0.5);
    run(&mut s, "sheet.recognize", json!({"body": "Plate", "face": [pick[0], pick[1], t]}));
    s
}

/// The flat pattern's cut-outs that are whole circles, as (radius, centre).
fn flat_circles(s: &mut Session) -> Vec<(f64, [f64; 2])> {
    let shapes = flat(s)["cutout_shapes"].as_array().cloned().unwrap_or_default();
    let c = |v: &Value| [v["center"][0].as_f64().unwrap_or(f64::NAN), v["center"][1].as_f64().unwrap_or(f64::NAN)];
    shapes.iter().filter_map(|x| x.get("circle")).map(|x| (x["radius"].as_f64().unwrap_or(f64::NAN), c(x))).collect()
}

/// How many entities of each kind the flat pattern's DXF has.
fn dxf_entities(s: &mut Session) -> (usize, usize, usize) {
    let result = run(s, "sheet.export_dxf", json!({}));
    let file = solidcraft_io::read_dxf_file(result["dxf"].as_str().unwrap()).unwrap();
    let mut counts = (0, 0, 0);
    for entity in file.entities() {
        match entity.geometry() {
            DxfShape::Line(..) => counts.0 += 1,
            DxfShape::Arc { .. } => counts.1 += 1,
            DxfShape::Circle { .. } => counts.2 += 1,
            _ => {}
        }
    }
    counts
}

/// A plate whose round holes' walls are two half-cylinders each (as many exporters write a hole)
/// converts with the holes as circles. It was refused as "not a plate of even thickness": its
/// holes came out as polygons, whose area missed the holes' by more than the plate check allows.
#[test]
fn a_plate_whose_hole_walls_are_half_cylinders_converts_with_round_holes() {
    let (w, t, r) = (30.0, 2.0, 2.0);
    let centres = [[6.0, 6.0], [24.0, 6.0], [24.0, 24.0], [6.0, 24.0]];
    let mut loops = vec![rectangle(w, w, false)];
    loops.extend(centres.iter().map(|c| hole(*c, r, 2, 90.0)));
    let mut s = convert_step_plate("halves", &loops, t, [15.0, 15.0]);
    let want = (w * w - 4.0 * PI * r * r) * t;
    assert!((volume(&mut s) - want).abs() < 1e-4 * want, "{} vs {want}", volume(&mut s));
    let circles = flat_circles(&mut s);
    assert_eq!(circles.len(), 4, "{circles:?}");
    assert!(circles.iter().all(|(radius, _)| (radius - r).abs() < 1e-9), "{circles:?}");
    // The holes keep their places: 18 apart along the sides, 18·√2 across.
    let d = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).det_hypot(a[1] - b[1]);
    let mut gaps: Vec<f64> = (0..4).flat_map(|i| (i + 1..4).map(move |j| (i, j))).map(|(i, j)| d(circles[i].1, circles[j].1)).collect();
    gaps.sort_by(f64::total_cmp);
    assert!(gaps[..4].iter().all(|g| (g - 18.0).abs() < 1e-9) && gaps[4..].iter().all(|g| (g - 18.0 * SQRT_2).abs() < 1e-9), "{gaps:?}");
    // The DXF: the outline's four lines and one circle per hole.
    assert_eq!(dxf_entities(&mut s), (4, 0, 4));
}

/// Holes of any radius whose walls come in two, three or four pieces, seams anywhere: each is one
/// circle.
#[test]
fn hole_walls_in_any_number_of_pieces_each_make_one_circle() {
    let (t, holes) = (2.0, [([20.0, 30.0], 5.0, 2, 0.0), ([50.0, 30.0], 3.0, 3, 37.0), ([80.0, 30.0], 8.0, 4, 10.0)]);
    let mut loops = vec![rectangle(100.0, 60.0, false)];
    loops.extend(holes.iter().map(|(c, r, pieces, seam)| hole(*c, *r, *pieces, *seam)));
    let mut s = convert_step_plate("pieces", &loops, t, [35.0, 10.0]);
    let want = (6000.0 - PI * (25.0 + 9.0 + 64.0)) * t;
    assert!((volume(&mut s) - want).abs() < 1e-4 * want, "{} vs {want}", volume(&mut s));
    let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 3 && radii.iter().zip([3.0, 5.0, 8.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{radii:?}");
    assert_eq!(dxf_entities(&mut s), (4, 0, 3));
}

/// Other walls such files split: rounded corners in two pieces each, a slot whose round ends are
/// in two pieces each, a straight side in two faces. The flat keeps each edge of the body as it
/// is (#6748): an edge of the flat is an edge of the folded sheet, so the two stay in step.
#[test]
fn rounded_corners_slot_ends_and_split_sides_keep_each_edge_of_the_body() {
    let (t, rc, rs, rh) = (2.0, 6.0, 4.0, 5.0);
    let quarter = |c: [f64; 2], from: f64, pieces: usize| -> Vec<Wall> {
        let at = |i: usize| {
            let a = (from + 90.0 * i as f64 / pieces as f64).to_radians();
            [c[0] + rc * a.det_cos(), c[1] + rc * a.det_sin()]
        };
        (0..pieces).map(|i| Wall::Round(at(i), at(i + 1), c, true)).collect()
    };
    // 100 x 60, corners rounded by 6, the bottom side in two faces.
    let mut outer = vec![Wall::Flat([rc, 0.0], [50.0, 0.0]), Wall::Flat([50.0, 0.0], [100.0 - rc, 0.0])];
    outer.extend(quarter([100.0 - rc, rc], -90.0, 2));
    outer.push(Wall::Flat([100.0, rc], [100.0, 60.0 - rc]));
    outer.extend(quarter([100.0 - rc, 60.0 - rc], 0.0, 2));
    outer.push(Wall::Flat([100.0 - rc, 60.0], [rc, 60.0]));
    outer.extend(quarter([rc, 60.0 - rc], 90.0, 2));
    outer.push(Wall::Flat([0.0, 60.0 - rc], [0.0, rc]));
    outer.extend(quarter([rc, rc], 180.0, 2));
    // A slot 30 between its end centres, 8 wide, each end in two pieces (clockwise).
    let (a, b) = ([45.0, 30.0], [75.0, 30.0]);
    let slot = vec![
        Wall::Flat([a[0], a[1] + rs], [b[0], b[1] + rs]),
        Wall::Round([b[0], b[1] + rs], [b[0] + rs, b[1]], b, false),
        Wall::Round([b[0] + rs, b[1]], [b[0], b[1] - rs], b, false),
        Wall::Flat([b[0], b[1] - rs], [a[0], a[1] - rs]),
        Wall::Round([a[0], a[1] - rs], [a[0] - rs, a[1]], a, false),
        Wall::Round([a[0] - rs, a[1]], [a[0], a[1] + rs], a, false),
    ];
    let loops = vec![outer, slot, hole([20.0, 30.0], rh, 2, 90.0)];
    let mut s = convert_step_plate("sides", &loops, t, [20.0, 50.0]);
    let area = 6000.0 - (4.0 - PI) * rc * rc - (30.0 * 2.0 * rs + PI * rs * rs) - PI * rh * rh;
    assert!((volume(&mut s) - area * t).abs() < 1e-4 * area * t, "{} vs {}", volume(&mut s), area * t);
    // The outline: five lines (the bottom side in two) and eight eighth-turn arcs; the slot: two
    // lines and four quarter arcs; the hole, a whole circle, the DXF's one CIRCLE.
    assert_eq!(dxf_entities(&mut s), (7, 12, 1));
    let shapes = flat(&mut s)["cutout_shapes"].as_array().cloned().unwrap_or_default();
    let slot = shapes.iter().map(|x| x["segments"].as_array().cloned().unwrap_or_default()).find(|x| x.len() > 2).unwrap_or_default();
    let sweeps: Vec<f64> = slot.iter().filter_map(|x| x["arc"]["sweep_deg"].as_f64()).map(f64::abs).collect();
    assert!(slot.len() == 6 && sweeps.len() == 4 && sweeps.iter().all(|x| (x - 90.0).abs() < 1e-6), "{slot:?}");
}

/// Holes drilled here come out as circles too (their walls are half-cylinders as well), and a
/// plate with many small ones is recognized: nine 4 mm holes in a 30 x 30 x 2 plate were refused
/// too.
#[test]
fn a_plate_with_holes_drilled_here_converts_with_round_holes() {
    let (w, t, r) = (30.0, 2.0, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Plate", t, 0.44, t, 0.5);
    run(&mut s, "solid.box", json!({"length": w, "width": w, "height": t, "body_name": "Plate"}));
    for x in [6.0, 15.0, 24.0] {
        for y in [6.0, 15.0, 24.0] {
            run(&mut s, "solid.hole", json!({"position": [x, y, t], "diameter": 2.0 * r}));
        }
    }
    run(&mut s, "sheet.recognize", json!({"body": "Plate", "face": [10.5, 10.5, t]}));
    let want = (w * w - 9.0 * PI * r * r) * t;
    assert!((volume(&mut s) - want).abs() < 1e-4 * want, "{} vs {want}", volume(&mut s));
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 9 && circles.iter().all(|(radius, _)| (radius - r).abs() < 1e-9), "{circles:?}");
    assert_eq!(dxf_entities(&mut s), (4, 0, 9));
}

/// A box `l` x `w` x `t` with round holes (centre, diameter) drilled through it, recognized as a
/// plate (#6748), its surface the side of its top face.
fn convert_box(l: f64, w: f64, t: f64, holes: &[([f64; 2], f64)]) -> Session {
    let mut s = Session::default();
    // Stock of the plate's thickness: Recognize makes the rule's sheet.
    rule(&mut s, "Plate", t, 0.44, t, 0.5);
    run(&mut s, "solid.box", json!({"length": l, "width": w, "height": t, "body_name": "Plate"}));
    for (c, d) in holes {
        run(&mut s, "solid.hole", json!({"position": [c[0], c[1], t], "diameter": d}));
    }
    run(&mut s, "sheet.recognize", json!({"body": "Plate", "face": [l * 0.4, w * 0.25, t]}));
    s
}

/// A recognized plate stays where the plate was, whichever of its faces is picked: the sheet
/// takes the plate's two faces, not the space one thickness beyond the face picked (a 100 x 60 x 2
/// plate on XY used to come out at z −2…0 picked on top, and 2…4 picked underneath).
#[test]
fn a_converted_plate_stays_where_the_plate_was() {
    for pick in [[40.0, 15.0, 2.0], [40.0, 15.0, 0.0]] {
        let mut s = Session::default();
        rule(&mut s, "Plate", 2.0, 0.44, 2.0, 0.5);
        run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Plate"}));
        let before = bbox(&mut s);
        run(&mut s, "sheet.recognize", json!({"body": "Plate", "face": pick}));
        assert!(!s.model.state().surface_sheets.is_empty(), "{pick:?}");
        let after = bbox(&mut s);
        let moved = before.0.iter().chain(&before.1).zip(after.0.iter().chain(&after.1)).any(|(a, b)| (a - b).abs() > 1e-9);
        assert!(!moved, "{pick:?}: {before:?} became {after:?}");
        assert!((volume(&mut s) - 12_000.0).abs() < 1e-6, "{pick:?}: {}", volume(&mut s));
    }
}

/// A long thin strip converts. 1200 x 100 x 1 was refused with "no outline on that face": the
/// outline's tolerance was a thousandth of the body's size (1.2), more than the thickness, so the
/// far side's triangles counted as the picked face's and no boundary was left.
#[test]
fn a_long_thin_strip_converts() {
    let mut s = convert_box(1200.0, 100.0, 1.0, &[]);
    assert!((volume(&mut s) - 120_000.0).abs() < 1e-6 * 120_000.0, "{}", volume(&mut s));
    assert!(same_size(flat_size(&mut s), (1200.0, 100.0), 1e-6), "{:?}", flat_size(&mut s));
    let t = flat(&mut s)["flat_size_mm"][2].as_f64().unwrap_or(f64::NAN);
    assert!((t - 1.0).abs() < 1e-9, "{t}");
    assert_eq!(dxf_entities(&mut s), (4, 0, 0));
}

/// Plates further past that, a thousandth of their size two to six times their thickness: a
/// full sheet, a foil, a long bar.
#[test]
fn plates_thousands_of_times_longer_than_thick_convert() {
    for (l, w, t) in [(3000.0, 1500.0, 0.5), (400.0, 100.0, 0.2), (6000.0, 20.0, 1.0)] {
        let mut s = convert_box(l, w, t, &[]);
        let want = l * w * t;
        assert!((volume(&mut s) - want).abs() < 1e-6 * want, "{l} x {w} x {t}: {} vs {want}", volume(&mut s));
        assert!(same_size(flat_size(&mut s), (l, w), 1e-6), "{l} x {w} x {t}: {:?}", flat_size(&mut s));
        assert_eq!(dxf_entities(&mut s), (4, 0, 0), "{l} x {w} x {t}");
    }
}

/// The strip with round holes down to its thickness across keeps every one as a circle. At 1200
/// long it was refused; just under the old limit, 990 long, it converted without the 1 mm hole:
/// the outline's chords could sag 0.99, more than that hole's radius, and it fell out.
#[test]
fn a_long_thin_strip_keeps_its_small_round_holes() {
    let d = [10.0, 4.0, 2.0, 1.0];
    for l in [990.0, 1200.0] {
        let holes: Vec<([f64; 2], f64)> = d.iter().enumerate().map(|(i, d)| ([l * (i as f64 + 1.0) / 5.0, 50.0], *d)).collect();
        let mut s = convert_box(l, 100.0, 1.0, &holes);
        let want = l * 100.0 - PI / 4.0 * d.iter().map(|d| d * d).sum::<f64>();
        assert!((volume(&mut s) - want).abs() < 1e-5 * want, "{l}: {} vs {want}", volume(&mut s));
        let mut radii: Vec<f64> = flat_circles(&mut s).iter().map(|c| c.0).collect();
        radii.sort_by(f64::total_cmp);
        assert!(radii.len() == 4 && radii.iter().zip([0.5, 1.0, 2.0, 5.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{l}: {radii:?}");
        assert_eq!(dxf_entities(&mut s), (4, 0, 4), "{l}");
    }
}

/// A 60 x 40 x 1 plate on XY.
fn plate(s: &mut Session) {
    rule(s, "Plate", 1.0, 0.44, 1.0, 0.5);
    run(s, "solid.box", json!({"length": 60, "width": 40, "height": 1, "body_name": "Plate"}));
}

/// The plate with what `draw` sketches on its top cut `depth` deep into it (the profiles at
/// `profiles`, all when none).
fn engraved_plate(s: &mut Session, depth: f64, draw: impl Fn(&mut Session), profiles: &[[f64; 2]]) {
    plate(s);
    run(s, "sketch.create", json!({"plane": "XY", "offset": 1, "name": "Label"}));
    draw(s);
    run(s, "sketch.finish", json!({}));
    let mut cut = json!({"sketch": "Label", "distance": depth, "direction": "negative", "operation": "cut"});
    if !profiles.is_empty() {
        cut["profiles"] = profiles.iter().map(|p| json!({"point": p})).collect();
    }
    run(s, "solid.extrude", cut);
}

fn label_rectangle(s: &mut Session) {
    run(s, "sketch.rectangle.two_point", json!({"p0": [10, 10], "p1": [30, 20]}));
}

fn contains(s: &Session, p: [f64; 3]) -> bool {
    s.model
        .state()
        .bodies
        .first()
        .is_some_and(|b| b.body.classify_point(cad_values::Vec3::new(p[0], p[1], p[2])).unwrap() == solidcraft_kernel::PointClass::Inside)
}

/// Count actual LINE geometry on an owned layer after the shared layered read.
fn lines_on(dxf: &str, layer: &str) -> usize {
    let file = solidcraft_io::read_dxf_file(dxf).unwrap();
    file.entities()
        .iter()
        .filter(|entity| matches!(entity.geometry(), DxfShape::Line(..)) && file.layer(entity.layer()).unwrap().name() == layer)
        .count()
}

/// A plate with an engraving is recognized: the engraving is a pocket of the sheet, so the sheet
/// keeps the plate's shape, and its outline is the flat pattern's pocket, on the DXF's pocket
/// layer. Picked on the engraved face, the pocket ends at the sheet's z = T (the face picked, the
/// sheet's surface and its top); picked on the other face, it starts from z = 0. (Convert keeps
/// it only where its faces are picked to engrave: see
/// `an_engraving_is_converted_only_where_its_faces_are_picked`.)
#[test]
fn a_plate_with_an_engraving_converts_with_the_engraving_as_a_pocket() {
    for (pick, layer) in [([45.0, 30.0, 1.0], "POCKET_TOP_Z0.900000_TO_1.000000_MM"), ([45.0, 30.0, 0.0], "POCKET_BOTTOM_Z0.000000_TO_0.100000_MM")] {
        let mut s = Session::default();
        engraved_plate(&mut s, 0.1, label_rectangle, &[]);
        run(&mut s, "sheet.recognize", json!({"body": "Plate", "face": pick}));
        assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{pick:?}: {:?}", s.model.results);
        // By hand: 60·40·1 less the engraving's 20·10·0.1; the faces' 2·60·40 + 2·(60 + 40)·1 and
        // the engraving's walls, 2·(20 + 10)·0.1.
        let m = run(&mut s, "inspect.measure", json!({}));
        assert!((m["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN) - 2380.0).abs() < 1e-6, "{pick:?}: {m}");
        assert!((m["total"]["area_mm2"].as_f64().unwrap_or(f64::NAN) - 5006.0).abs() < 1e-6, "{pick:?}: {m}");
        // It stays in the face it was cut into, and the plate where it was (z 0…1).
        let (lo, hi) = bbox(&mut s);
        assert!(lo[2].abs() < 1e-9 && (hi[2] - 1.0).abs() < 1e-9, "{pick:?}: {lo:?} {hi:?}");
        assert!(!contains(&s, [20.0, 15.0, hi[2] - 0.05]) && contains(&s, [20.0, 15.0, hi[2] - 0.15]), "{pick:?}");
        assert!(contains(&s, [45.0, 30.0, hi[2] - 0.05]), "{pick:?}");
        // The flat pattern: the whole plate, no cut-out, and the engraving as a pocket 0.1 deep.
        let f = flat(&mut s);
        assert!(same_size(flat_size(&mut s), (60.0, 40.0), 1e-9), "{f}");
        assert_eq!(f["cutouts"], json!([]), "{f}");
        let pockets = f["pockets"].as_array().cloned().unwrap_or_default();
        assert_eq!(pockets.len(), 1, "{f}");
        assert!((pockets[0]["depth_mm"].as_f64().unwrap_or(f64::NAN) - 0.1).abs() < 1e-9, "{f}");
        let corners: Vec<(f64, f64)> =
            pockets[0]["outline"].as_array().unwrap().iter().map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap())).collect();
        let span = |k: fn(&(f64, f64)) -> f64| corners.iter().map(k).fold(f64::MIN, f64::max) - corners.iter().map(k).fold(f64::MAX, f64::min);
        assert!(same_size((span(|p| p.0), span(|p| p.1)), (20.0, 10.0), 1e-9), "{f}");
        // The DXF: the plate's outline and the engraving's, four lines each, on their layers.
        let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap().to_string();
        assert_eq!((lines_on(&dxf, "OUTLINE"), lines_on(&dxf, layer)), (4, 4), "{pick:?}: {dxf}");
        // Nothing is stored for it: reopened, the design builds the same sheet.
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        assert!((volume(&mut reopened) - 2380.0).abs() < 1e-6);
        assert_eq!(flat(&mut reopened), f);
    }
}

/// A plate large enough that its tessellation tolerance (1/1000 of its size, 0.72 mm here) is
/// more than its engraving's depth keeps the engraving too.
#[test]
fn a_large_plate_keeps_an_engraving_shallower_than_its_tessellation_tolerance() {
    let mut s = Session::default();
    rule(&mut s, "Plate", 1.0, 0.44, 1.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 600, "width": 400, "height": 1, "body_name": "Plate"}));
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 1, "name": "Label"}));
    label_rectangle(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Label", "distance": 0.1, "direction": "negative", "operation": "cut"}));
    for pick in [[450.0, 300.0, 0.0], [450.0, 300.0, 1.0]] {
        let mut s = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        run(&mut s, "sheet.recognize", json!({"body": "Plate", "face": pick}));
        // 600·400·1 less the engraving's 20·10·0.1.
        assert!((volume(&mut s) - 239_980.0).abs() < 1e-3, "{pick:?}: {}", volume(&mut s));
        assert_eq!(flat(&mut s)["pockets"].as_array().map(Vec::len), Some(1), "{pick:?}");
    }
}

/// An engraved ring (an "O": a 5 mm circle round a 3 mm island) is one pocket with a hole; the
/// island stays at full thickness.
#[test]
fn an_engraved_ring_converts_as_a_pocket_round_its_island() {
    let mut s = Session::default();
    engraved_plate(
        &mut s,
        0.1,
        |s| {
            run(s, "sketch.circle.center", json!({"center": [20, 20], "radius": 5}));
            run(s, "sketch.circle.center", json!({"center": [20, 20], "radius": 3}));
        },
        &[[24.0, 20.0]],
    );
    // The extrude took the ring between the circles, not the island.
    assert!((volume(&mut s) - (2400.0 - 0.1 * PI * (25.0 - 9.0))).abs() < 1e-3, "{}", volume(&mut s));
    run(&mut s, "sheet.recognize", json!({"body": "Plate", "face": [45, 30, 1]}));
    // The ring's circles are followed within 0.01 mm (1/100 of the thickness): its area within
    // 2/3 of that times the circumferences.
    let want = 2400.0 - 0.1 * PI * (25.0 - 9.0);
    assert!((volume(&mut s) - want).abs() < 0.1 * 0.01 * 2.0 / 3.0 * 2.0 * PI * 8.0, "{} vs {want}", volume(&mut s));
    let (_, hi) = bbox(&mut s);
    assert!(!contains(&s, [24.0, 20.0, hi[2] - 0.05]) && contains(&s, [20.0, 20.0, hi[2] - 0.05]));
    let f = flat(&mut s);
    assert_eq!(f["pockets"].as_array().map(Vec::len), Some(1), "{f}");
    assert_eq!(f["pockets"][0]["cutouts"].as_array().map(Vec::len), Some(1), "{f}");
}

/// Convert keeps a recess as an engraving only where its faces are picked to engrave (#6748): a
/// shallow cut may be a pocket the design means. The plate 60 x 40 x 1 with a label 20 x 10 cut
/// 0.1 deep into its top, converted from its top face under a rule 1 thick:
/// - its floor and four walls picked to engrave: the label is a pocket of the top's panel, from
///   the sheet's surface to the floor, 1 − 0.9 = 0.1 deep (the floor's depth behind the top, with
///   no face behind the top read): 60·40·1 − 20·10·0.1 = 2380 mm³, the flat 60 x 40 with no
///   cut-out;
/// - nothing picked: the label's opening is a hole of the top's panel, and its faces no panels
///   (only the top is picked): 60·40·1 − 20·10·1 = 2200 mm³, one cut-out and no pocket;
/// - under a rule 0.05 thick, the label (0.1 deep) is deeper than the sheet: refused.
#[test]
fn an_engraving_is_converted_only_where_its_faces_are_picked() {
    let floor_and_walls = json!([[20, 15, 0.9], [10, 15, 0.95], [30, 15, 0.95], [20, 10, 0.95], [20, 20, 0.95]]);
    let mut s = Session::default();
    engraved_plate(&mut s, 0.1, label_rectangle, &[]);
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [45, 30, 1], "engrave": floor_and_walls}));
    assert!(s.model.results.iter().all(|r| r.error.is_none() && r.warning.is_none()), "{:?}", s.model.results);
    assert!((volume(&mut s) - 2380.0).abs() < 1e-6, "{}", volume(&mut s));
    let f = flat(&mut s);
    assert!(same_size(flat_size(&mut s), (60.0, 40.0), 1e-9), "{f}");
    assert_eq!(f["cutouts"], json!([]), "{f}");
    let pockets = f["pockets"].as_array().cloned().unwrap_or_default();
    assert!(pockets.len() == 1 && (pockets[0]["depth_mm"].as_f64().unwrap_or(f64::NAN) - 0.1).abs() < 1e-9, "{f}");
    // It stays in the face it was cut into.
    assert!(!contains(&s, [20.0, 15.0, 0.95]) && contains(&s, [20.0, 15.0, 0.85]) && contains(&s, [45.0, 30.0, 0.95]));
    // Not picked: a hole of the panel, no pocket.
    let mut s = Session::default();
    engraved_plate(&mut s, 0.1, label_rectangle, &[]);
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [45, 30, 1]}));
    assert!((volume(&mut s) - 2200.0).abs() < 1e-6, "{}", volume(&mut s));
    let f = flat(&mut s);
    assert!(f["pockets"].as_array().is_none_or(Vec::is_empty) && f["cutouts"].as_array().map(Vec::len) == Some(1), "{f}");
    // Deeper than the sheet is thick.
    let mut s = Session::default();
    engraved_plate(&mut s, 0.1, label_rectangle, &[]);
    rule(&mut s, "Foil", 0.05, 0.44, 0.05, 0.05);
    let e = s
        .execute("sheet.convert", &json!({"body": "Plate", "face": [45, 30, 1], "engrave": floor_and_walls}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("0.100 mm deep") && e.contains("short of the sheet's thickness"), "{e}");
    assert!(s.model.state().surface_sheets.is_empty());
}

/// A plate's recesses are the sheet's at any depth short of its thickness, from either face
/// (#6748), as Recognize reads them: one 0.6 deep in a plate 1 thick is a pocket 0.6 deep; one in
/// each face, a pocket from each side of the flat; one that leaves only a rim, a pocket inside the
/// rim. A plate raised in places (a boss) is no plate of even thickness, and the design stays as it
/// was.
#[test]
fn a_plates_recesses_are_the_sheets_at_any_depth_from_either_face() {
    let convert = |s: &mut Session, face: [f64; 3]| run(s, "sheet.recognize", json!({"body": "Plate", "face": face}));
    let depths = |s: &mut Session| {
        let mut d: Vec<(f64, f64)> = flat(s)["pockets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| (p["z0_mm"].as_f64().unwrap_or(f64::NAN), p["z1_mm"].as_f64().unwrap_or(f64::NAN)))
            .collect();
        d.sort_by(|a, b| a.0.total_cmp(&b.0));
        d
    };
    let mut s = Session::default();
    engraved_plate(&mut s, 0.6, label_rectangle, &[]);
    convert(&mut s, [45.0, 30.0, 1.0]);
    let d = depths(&mut s);
    // Picked on the engraved face (the sheet's surface, z T), the pocket runs from T − 0.6 = 0.4
    // to T = 1.
    assert!(d.len() == 1 && (d[0].0 - 0.4).abs() < 1e-9 && d[0].1 == 1.0, "{d:?}");
    let mut s = Session::default();
    engraved_plate(&mut s, 0.1, label_rectangle, &[]);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Under"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, 20], "p1": [50, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Under", "distance": 0.1, "operation": "cut"}));
    convert(&mut s, [45.0, 10.0, 1.0]);
    let d = depths(&mut s);
    assert!(d.len() == 2 && d[0].0 == 0.0 && (d[0].1 - 0.1).abs() < 1e-9 && (d[1].0 - 0.9).abs() < 1e-9 && (d[1].1 - 1.0).abs() < 1e-9, "{d:?}");
    // A recess 0.3 mm deep leaving a 2 mm rim, picked on the rim.
    let mut s = Session::default();
    engraved_plate(
        &mut s,
        0.3,
        |s| {
            run(s, "sketch.rectangle.two_point", json!({"p0": [2, 2], "p1": [58, 38]}));
        },
        &[],
    );
    convert(&mut s, [1.0, 1.0, 1.0]);
    let p = flat(&mut s)["pockets"].clone();
    assert_eq!(p.as_array().map(Vec::len), Some(1), "{p}");
    let (lo, hi) = pocket_box(&p[0]);
    assert!(same_size((hi[0] - lo[0], hi[1] - lo[1]), (56.0, 36.0), 1e-9), "{p}");
    // A 0.3 mm boss on the plate.
    let mut s = Session::default();
    plate(&mut s);
    run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 1, "name": "Boss"}));
    label_rectangle(&mut s);
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Boss", "distance": 0.3, "operation": "join"}));
    let e = s.execute("sheet.recognize", &json!({"body": "Plate", "face": [45, 30, 1]})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("not a plate of even thickness"), "{e}");
    assert!(s.model.state().surface_sheets.is_empty());
}

/// Convert takes only the faces picked (#6748): one face of a bent part, with no bends, is a flat
/// sheet of that face alone, at the rule's thickness (the part's here).
#[test]
fn one_face_of_a_bent_part_thickens_alone() {
    let mut s = Session::default();
    rule(&mut s, "Test", 2.0, 0.44, 2.0, 0.5);
    section(&mut s, &[(0.0, 30.0), (0.0, 0.0), (50.0, 0.0)], 2.0, 40.0);
    run(&mut s, "sheet.convert", json!({"body": "Section", "face": [25, 0, 20]}));
    let f = flat(&mut s);
    assert!(f["thickness"] == 2.0 && f["bends"].as_array().is_some_and(Vec::is_empty), "{f}");
    assert!(same_size(flat_size(&mut s), (50.0, 40.0), 1e-6), "{:?}", flat_size(&mut s));
    assert!((volume(&mut s) - 2.0 * 50.0 * 40.0).abs() < 1e-6 * 4000.0, "{}", volume(&mut s));
}

/// The flat pattern's cut-outs that are no whole circle (slots), each by the middle of its arcs'
/// centres.
fn flat_slots(s: &mut Session) -> Vec<[f64; 2]> {
    let shapes = flat(s)["cutout_shapes"].as_array().cloned().unwrap_or_default();
    let centre = |segs: &Vec<Value>| {
        let c: Vec<[f64; 2]> = segs.iter().filter_map(|g| Some([g["arc"]["center"][0].as_f64()?, g["arc"]["center"][1].as_f64()?])).collect();
        let n = c.len().max(1) as f64;
        [c.iter().map(|p| p[0]).sum::<f64>() / n, c.iter().map(|p| p[1]).sum::<f64>() / n]
    };
    shapes.iter().filter_map(|x| x["segments"].as_array()).map(centre).collect()
}

/// A U channel 40 long (along z) and `t` thick: a web 100 wide on y = 0 and two legs 30 high,
/// outside lengths to the sharp corners. Returns a point on each outside corner (the bends).
fn channel(s: &mut Session, t: f64) -> Vec<[f64; 3]> {
    section(s, &[(0.0, 30.0), (0.0, 0.0), (100.0, 0.0), (100.0, 30.0)], t, 40.0)
}

/// The channel folded with two 90° bends, less `cut` mm² of its faces: the web and the legs
/// between their setbacks R + T, and two quarter rounds on the neutral radius R + T/2.
fn channel_volume(t: f64, r: f64, cut: f64) -> f64 {
    t * (40.0 * ((100.0 - 2.0 * (r + t)) + 2.0 * (30.0 - (r + t)) + PI * (r + t / 2.0)) - cut)
}

/// Holes and a slot in the faces of a channel converted by its bend edges are cut-outs of the
/// flat pattern, where the bend allowance puts them: in the fixed face (the web) and in the bent
/// ones (the legs). With bend edges, such faces were refused ("faces with curved edges").
#[test]
fn holes_and_a_slot_in_a_channels_faces_land_where_the_bends_put_them() {
    let (t, k, r) = (2.0, 0.4, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    let bends = channel(&mut s, t);
    // Two 6 mm holes in the web, 30 from either outside corner; one in the right leg and a slot
    // 6 wide and 20 long in the left one, each centred 18 up the leg's outside.
    run(&mut s, "solid.hole", json!({"position": [30, 0, 20], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [70, 0, 20], "diameter": 6}));
    run(&mut s, "solid.hole", json!({"position": [100, 18, 20], "diameter": 6, "depth": 3}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Slot"}));
    run(&mut s, "sketch.slot.overall", json!({"p0": [18, 10], "p1": [18, 30], "width": 6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Slot", "distance": 3, "operation": "cut"}));
    run(&mut s, "sheet.convert", json!({"body": "Section", "face": [50, 0, 5], "bends": bends}));
    let rows = bend_rows(&mut s);
    assert!(rows.len() == 2 && rows.iter().all(|row| row.0 == 90 && row.1 == "down" && (row.2 - 40.0).abs() < 1e-9), "{rows:?}");
    // T 2, R 2, K 0.4: BA = π/2 (R + K T) = 1.4 π, BD = 2 (R + T) - BA = 8 - 1.4 π = 3.6018; the
    // flat is the outside lengths less a BD per bend.
    let bd = deduction(FRAC_PI_2, r, t, k);
    assert!((bd - (8.0 - 1.4 * PI)).abs() < 1e-12);
    let across = 160.0 - 2.0 * bd;
    assert!(same_size(flat_size(&mut s), (across, 40.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    // On one line across the flat: the right leg's hole, the web's two, 40 apart, and the slot.
    // From a leg's to the web's nearer one: 18 + 30 along the outside to the sharp, less the BD.
    let (circles, slots) = (flat_circles(&mut s), flat_slots(&mut s));
    assert!(circles.len() == 3 && circles.iter().all(|(radius, _)| (radius - 3.0).abs() < 1e-9) && slots.len() == 1, "{circles:?} {slots:?}");
    let mut centres: Vec<[f64; 2]> = circles.iter().map(|c| c.1).chain(slots).collect();
    centres.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let gaps: Vec<f64> = centres.windows(2).map(|w| w[1][0] - w[0][0]).collect();
    assert!(centres.iter().all(|c| (c[1] - centres[0][1]).abs() < 1e-6), "{centres:?}");
    assert!(gaps.len() == 3 && gaps.iter().zip([48.0 - bd, 40.0, 48.0 - bd]).all(|(g, want)| (g - want).abs() < 1e-6), "{gaps:?}");
    // Folded, flat and folded again, less three holes of radius 3 and the slot (14 x 6 and its
    // round ends).
    let cut = 3.0 * PI * 9.0 + 14.0 * 6.0 + PI * 9.0;
    let v = volume(&mut s);
    let want = channel_volume(t, r, cut);
    assert!((v - want).abs() < 1e-4 * want, "{v} vs {want}");
    run(&mut s, "sheet.unfold", json!({}));
    let want = t * (across * 40.0 - cut);
    assert!((volume(&mut s) - want).abs() < 1e-4 * want, "{} vs {want}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - v).abs() < 1e-6 * v);
    // The DXF: a CIRCLE per hole, and the slot's round ends as ARCs.
    let (_, arcs, holes) = dxf_entities(&mut s);
    assert_eq!((arcs, holes), (2, 3));
}

/// Round edges of a bent face stay arcs: the legs' free corners rounded by 5, and a notch of
/// radius 4 in one leg's free edge. They were refused too.
#[test]
fn rounded_corners_and_a_notch_on_a_leg_stay_arcs_in_the_flat() {
    let (t, k, r) = (2.0, 0.4, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    let bends = channel(&mut s, t);
    run(&mut s, "solid.fillet", json!({"edges": [[1, 30, 0], [1, 30, 40], [99, 30, 0], [99, 30, 40]], "radius": 5}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "name": "Notch"}));
    run(&mut s, "sketch.circle.center", json!({"center": [30, 20], "radius": 4}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Notch", "distance": 3, "operation": "cut"}));
    run(&mut s, "sheet.convert", json!({"body": "Section", "face": [50, 0, 5], "bends": bends}));
    let across = 160.0 - 2.0 * deduction(FRAC_PI_2, r, t, k);
    assert!(same_size(flat_size(&mut s), (across, 40.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    // Each corner takes (1 - π/4) 5², the notch half a disc of radius 4.
    let cut = 4.0 * (1.0 - PI / 4.0) * 25.0 + PI * 16.0 / 2.0;
    let v = volume(&mut s);
    let want = channel_volume(t, r, cut);
    assert!((v - want).abs() < 1e-4 * want, "{v} vs {want}");
    run(&mut s, "sheet.unfold", json!({}));
    let want = t * (across * 40.0 - cut);
    assert!((volume(&mut s) - want).abs() < 1e-4 * want, "{} vs {want}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - v).abs() < 1e-6 * v);
    // The DXF: a quarter ARC at each corner and a half one at the notch, no cut-outs.
    let (_, arcs, holes) = dxf_entities(&mut s);
    assert_eq!((arcs, holes), (5, 0));
}

/// A hole that reaches into the band a bend takes from its panel has no one place in the flat,
/// and is refused by its place (the web's flat panel starts R + T = 4 from the sharp; the hole
/// reaches from 2 to 8). A pocket 1.5 deep in the 2 thick web is the sheet's, as Recognize reads
/// the channel (#6748).
#[test]
fn a_hole_reaching_into_a_bend_is_refused_and_a_deep_pocket_kept() {
    let convert = |cut: &[(&str, Value)]| {
        let mut s = Session::default();
        rule(&mut s, "Test", 2.0, 0.4, 2.0, 0.5);
        let bends = channel(&mut s, 2.0);
        for (id, p) in cut {
            run(&mut s, id, p.clone());
        }
        let e = s.execute("sheet.recognize", &json!({"body": "Section", "face": [50, 0, 5], "bends": bends})).err();
        assert!(s.model.state().surface_sheets.is_empty());
        e.map(|e| e.to_string()).unwrap_or_default()
    };
    let e = convert(&[("solid.hole", json!({"position": [5, 0, 20], "diameter": 6}))]);
    assert!(e.contains("the hole at (5.000, 0.000, 20.000) reaches into a bend"), "{e}");
    // A pocket 1.5 deep in the 2 thick web is a pocket of the sheet (#6748).
    let mut s = Session::default();
    rule(&mut s, "Test", 2.0, 0.4, 2.0, 0.5);
    let bends = channel(&mut s, 2.0);
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "Pocket"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [40, -15], "p1": [60, -25]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "Pocket", "distance": 1.5, "operation": "cut"}));
    run(&mut s, "sheet.recognize", json!({"body": "Section", "face": [50, 0, 5], "bends": bends}));
    let p = flat(&mut s)["pockets"].clone();
    assert!(p.as_array().map(Vec::len) == Some(1) && (p[0]["depth_mm"].as_f64().unwrap_or(0.0) - 1.5).abs() < 1e-9, "{p}");
}

/// The bounding box (low corner, high corner) of a flat pattern pocket's outline.
fn pocket_box(p: &Value) -> ([f64; 2], [f64; 2]) {
    let pts: Vec<[f64; 2]> = p["outline"].as_array().into_iter().flatten().filter_map(|q| Some([q[0].as_f64()?, q[1].as_f64()?])).collect();
    let lo = [pts.iter().map(|q| q[0]).fold(f64::MAX, f64::min), pts.iter().map(|q| q[1]).fold(f64::MAX, f64::min)];
    let hi = [pts.iter().map(|q| q[0]).fold(f64::MIN, f64::max), pts.iter().map(|q| q[1]).fold(f64::MIN, f64::max)];
    (lo, hi)
}

/// A bent part as another system models it, its bends with their radius, with what its faces
/// carry: a channel 80 wide with legs 30 high (outside, to the sharp corners), 2 thick, 60 long,
/// bent R 2 inside and R 4 outside, with a 6 mm hole 18 up its right leg, a label 20 x 10
/// engraved 0.5 deep into the outside of its web and one 10 x 20 into the inside of its left leg.
/// Recognized from the outside of the web by its outer cylinders under a rule of the model's
/// radius, the sheet is the model again, its corners bends of their own radius (#6748): the hole
/// is a cut-out where the bends' allowances put it, and each label is a pocket in its own face of
/// the sheet.
#[test]
fn a_channel_with_its_bends_modelled_keeps_its_hole_and_engravings_on_either_face() {
    let (t, k, r) = (2.0, 0.4, 2.0);
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    let corners = bent_section(&mut s, &[(0.0, 30.0), (0.0, 0.0), (80.0, 0.0), (80.0, 30.0)], t, r, 60.0);
    run(&mut s, "solid.hole", json!({"position": [80, 18, 20], "diameter": 6, "depth": 3}));
    // The web's label from its outside (y = 0) in, the leg's from its inside (x = 2) out.
    run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "WebLabel"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [30, -35], "p1": [50, -45]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "WebLabel", "distance": 0.5, "operation": "cut"}));
    run(&mut s, "sketch.create", json!({"plane": "YZ", "offset": 2, "name": "LegLabel"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [12, 10], "p1": [22, 30]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"sketch": "LegLabel", "distance": 0.5, "direction": "negative", "operation": "cut"}));
    // Two flat legs, the web and two quarter rounds on the neutral radius R + T/2, less the hole
    // and the labels.
    let cut = 9.0 * PI * t + 2.0 * 200.0 * 0.5;
    let solid = volume(&mut s);
    let model = t * 60.0 * (2.0 * (30.0 - (r + t)) + (80.0 - 2.0 * (r + t)) + PI * (r + t / 2.0)) - cut;
    assert!((solid - model).abs() < 2e-3 * model, "{solid} vs {model}");
    run(&mut s, "sheet.recognize", json!({"body": "Section", "face": [65, 0, 10], "bends": [corners[0].0, corners[1].0]}));
    let f = flat(&mut s);
    assert!(bend_rows(&mut s).len() == 2 && f["rolls"].as_u64() == Some(0), "{f}");
    // 30 + 80 + 30 less two deductions; the sheet is the solid again.
    let bd = deduction(FRAC_PI_2, r, t, k);
    let across = 140.0 - 2.0 * bd;
    assert!(same_size(flat_size(&mut s), (across, 60.0), 1e-6), "{:?} vs {across}", flat_size(&mut s));
    let v = volume(&mut s);
    assert!((v - solid).abs() < 1e-3 * solid, "{v} vs {solid}");
    // The labels stay in their faces: the web's in its outside, the leg's in its inside.
    assert!(!contains(&s, [40.0, 0.25, 40.0]) && contains(&s, [40.0, 0.75, 40.0]));
    assert!(!contains(&s, [1.75, 17.0, 20.0]) && contains(&s, [1.25, 17.0, 20.0]));
    // The flat: the hole, and a pocket per label, 0.5 deep from the web's face on the sheet's
    // surface (z T, its top) and from the other one (z 0). Along the outside from the web label's middle (40 in, 40 along) to the
    // hole's: 40 to the sharp and 18 up the leg, less a deduction, and 20 back along; to the leg
    // label's middle, 40 and 17 the other way.
    let circles = flat_circles(&mut s);
    assert!(circles.len() == 1 && (circles[0].0 - 3.0).abs() < 1e-9, "{circles:?}");
    let f = flat(&mut s);
    let pockets = f["pockets"].as_array().cloned().unwrap_or_default();
    assert_eq!(pockets.len(), 2, "{f}");
    let from = |p: &Value, z0: f64, z1: f64| {
        (p["z0_mm"].as_f64().unwrap_or(f64::NAN) - z0).abs() < 1e-9 && (p["z1_mm"].as_f64().unwrap_or(f64::NAN) - z1).abs() < 1e-9
    };
    let web = pockets.iter().find(|p| from(p, 1.5, 2.0)).expect("the web's label, to z T");
    let leg = pockets.iter().find(|p| from(p, 0.0, 0.5)).expect("the leg's label, from z 0");
    let middle = |p: &Value| {
        let (lo, hi) = pocket_box(p);
        ([(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0], (hi[0] - lo[0], hi[1] - lo[1]))
    };
    let ((w, w_size), (l, l_size), h) = (middle(web), middle(leg), circles[0].1);
    assert!(same_size(w_size, (20.0, 10.0), 1e-6) && same_size(l_size, (10.0, 20.0), 1e-6), "{w_size:?} {l_size:?}");
    let (to_hole, to_leg) = ([h[0] - w[0], h[1] - w[1]], [l[0] - w[0], l[1] - w[1]]);
    assert!(same_size((to_hole[0].abs(), to_hole[1].abs()), (58.0 - bd, 20.0), 1e-6), "{to_hole:?}");
    assert!(same_size((to_leg[0].abs(), to_leg[1].abs()), (57.0 - bd, 20.0), 1e-6), "{to_leg:?}");
    assert!(to_hole[0] * to_leg[0] + to_hole[1] * to_leg[1] < 0.0, "{to_hole:?} {to_leg:?}");
    // The DXF: the hole a CIRCLE, each label on the pocket layer of its depth.
    assert_eq!(dxf_entities(&mut s).2, 1);
    let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
    assert_eq!((lines_on(&dxf, "POCKET_BOTTOM_Z0.000000_TO_0.500000_MM"), lines_on(&dxf, "POCKET_TOP_Z1.500000_TO_2.000000_MM")), (4, 4));
    // Unfolded and folded again it keeps them.
    run(&mut s, "sheet.unfold", json!({}));
    let want = t * across * 60.0 - cut;
    assert!((volume(&mut s) - want).abs() < 1e-4 * want, "{} vs {want}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - v).abs() < 1e-6 * v);
}

/// The rule of [`rule`] with its corner relief: `shape` 8 mm across.
fn relief_rule(s: &mut Session, shape: &str) {
    rule(s, "Test", 2.0, 0.44, 2.0, 0.5);
    run(s, "sheet.manage_rules", json!({"name": "Test", "corner_relief_shape": shape, "corner_relief": "8 mm"}));
}

/// The flat outline's corners, from the low corner of their box.
fn outline_corners(s: &mut Session) -> Vec<[f64; 2]> {
    let f = flat(s);
    let loops = f["outline"].as_array().cloned().unwrap_or_default();
    let pts: Vec<[f64; 2]> =
        loops.iter().flat_map(|l| l.as_array().cloned().unwrap_or_default()).filter_map(|q| Some([q[0].as_f64()?, q[1].as_f64()?])).collect();
    let lo = [pts.iter().map(|q| q[0]).fold(f64::MAX, f64::min), pts.iter().map(|q| q[1]).fold(f64::MAX, f64::min)];
    pts.iter().map(|q| [q[0] - lo[0], q[1] - lo[1]]).collect()
}

/// Whether the flat outline has a corner at each of `want` (from the low corner of its box), the
/// flat as it lies or turned in its box: half round, or seen from its other face. (The flat frame
/// runs along a longest edge of the fixed face, which may be either of two, and from a shell's
/// inner surface it is seen from the other side.)
fn outline_has(s: &mut Session, want: &[[f64; 2]]) -> bool {
    let pts = outline_corners(s);
    let hi = [pts.iter().map(|q| q[0]).fold(0.0, f64::max), pts.iter().map(|q| q[1]).fold(0.0, f64::max)];
    let turned = |q: [f64; 2], (fx, fy): (bool, bool)| [if fx { hi[0] - q[0] } else { q[0] }, if fy { hi[1] - q[1] } else { q[1] }];
    [(false, false), (true, true), (true, false), (false, true)].iter().any(|&turn| {
        want.iter().all(|w| {
            pts.iter().any(|q| {
                let p = turned(*q, turn);
                (p[0] - w[0]).abs() < 1e-6 && (p[1] - w[1]).abs() < 1e-6
            })
        })
    })
}

/// The corners of a converted tray are a flanged tray's: closed with the rule's gap and given the
/// rule's corner relief, in the folded part and the flat pattern. The shelled tray of [`tray`] and
/// the same tray made from a base and four 30 mm edge flanges, T 2, R 2, K 0.44, gap 0.5, a relief
/// 8 mm across: the bends meet at the base's corners, s0 = R + T = 4 in from the sharps, and are
/// BA = π/2 (R + K T) = 1.44 π wide in the flat. A notch leaves them there (92 and 52 long). A round
/// or a square relief is centered where the two zones' center lines cross, c = s0 − BA/2 in from
/// the sharps, and its side (or its round) crosses each bend's center line r = 4 past that: each
/// end is cut c + r − s0 = 4 − BA/2 short of the corner of the bends, so the bends are
/// 92 − 8 + BA and 52 − 8 + BA long; what it takes of the base, the two zones and the two walls
/// there is `super::tests::corner_relief_takes_with`. A tear runs each bend on to its corner and
/// cuts its end from there to where its wall's closed end starts, g/√2 + T from the sharp, tight
/// against the walls' mitre: at each turn φ its metal keeps (g/2)·φ/θ off the mitre, its inside
/// radius R·sin φ back from the tangent line, so the end lies R·sin φ − √2·(g/2)·φ/θ past the
/// notch, φ·(R + K T) across the zone. The bend's center line is R − g/√2 longer, and each bend end
/// gives back (R + K T)(R (1 − cos θ) − √2 (g/2) θ/2) of flat, θ = π/2 (as `tear_gives`). The
/// conversion used to bend every corner as a notch, whatever the rule said; and the flat-first
/// relief this test used to read sat at the base's corner, s0 in, taking 4 off each bend.
#[test]
fn a_converted_trays_corners_are_closed_and_relieved_as_a_flanged_trays_are() {
    let (t, r, k, gap) = (2.0, 2.0, 0.44, 0.5);
    let ba = FRAC_PI_2 * (r + k * t);
    let grow = r - gap / SQRT_2;
    // What a tear gives back at a corner: two bend ends, θ = π/2.
    let torn = 2.0 * (r + k * t) * (r - SQRT_2 * (gap / 2.0) * FRAC_PI_2 / 2.0);
    let takes = |round: bool| super::tests::corner_relief_takes_with((t, r, k, gap), 90.0, round, 8.0);
    // (bend lengths, flat area taken off the notch's at each corner)
    let cases = [
        ("notch", (92.0, 52.0), 0.0),
        ("round", (84.0 + ba, 44.0 + ba), takes(true)),
        ("rectangular", (84.0 + ba, 44.0 + ba), takes(false)),
        ("tear", (92.0 + grow, 52.0 + grow), -torn),
    ];
    let cut = t + gap / SQRT_2;
    let walls = 26.0 * 2.0 * ((100.0 - 2.0 * cut) + (60.0 - 2.0 * cut));
    let flat_notch = t * (92.0 * 52.0 + ba * 2.0 * (92.0 + 52.0) + walls);
    for (shape, (long, short), taken) in cases {
        let mut s = Session::default();
        relief_rule(&mut s, shape);
        tray(&mut s, t);
        let out = run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [50, 30, 0], "bends": BOTTOM_EDGES}));
        assert!(out["warning"].is_null(), "{shape}: {out}");
        let mut lengths: Vec<f64> = bend_rows(&mut s).iter().map(|row| row.2).collect();
        lengths.sort_by(f64::total_cmp);
        let want = [short, short, long, long];
        assert!(lengths.len() == 4 && lengths.iter().zip(want).all(|(l, w)| (l - w).abs() < 1e-6), "{shape}: {lengths:?}");
        // The same tray made from flanges.
        let mut f = Session::default();
        relief_rule(&mut f, shape);
        run(&mut f, "sketch.create", json!({"plane": "XY", "name": "Base"}));
        run(&mut f, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [100, 60]}));
        run(&mut f, "sketch.finish", json!({}));
        run(&mut f, "sheet.flange", json!({"sketch": "Base"}));
        run(&mut f, "sheet.flange", json!({"edges": [[50, 0, 2], [100, 30, 2], [50, 60, 2], [0, 30, 2]], "height": 30}));
        let mut flanged: Vec<f64> = bend_rows(&mut f).iter().map(|row| row.2).collect();
        flanged.sort_by(f64::total_cmp);
        assert!(lengths.iter().zip(&flanged).all(|(a, b)| (a - b).abs() < 1e-9), "{shape}: {lengths:?} vs {flanged:?}");
        // The flat patterns are congruent, corner for corner.
        let corners = outline_corners(&mut f);
        assert!(
            outline_corners(&mut s).len() == corners.len() && outline_has(&mut s, &corners),
            "{shape}: {:?} vs {corners:?}",
            outline_corners(&mut s)
        );
        let (v, vf) = (volume(&mut s), volume(&mut f));
        assert!((v - vf).abs() < 1e-6 * vf, "{shape}: {v} vs {vf}");
        run(&mut s, "sheet.unfold", json!({}));
        run(&mut f, "sheet.unfold", json!({}));
        let (flat_v, flat_f) = (volume(&mut s), volume(&mut f));
        assert!((flat_v - flat_f).abs() < 1e-6 * flat_f, "{shape}: {flat_v} vs {flat_f}");
        // The flat takes the relief off the notch's (whose walls end g/√2 + T from the sharps).
        let want = flat_notch - 4.0 * t * taken;
        assert!((flat_v - want).abs() < 0.1, "{shape}: flat {flat_v} vs {want}");
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - v).abs() < 1e-6 * v, "{shape}");
        // A round relief is a circle of radius 4 about each point where two zones' center lines
        // cross, c = 4 − BA/2 in from the sharps: 100 − 2c = 92 + BA and 60 − 2c = 52 + BA apart.
        // It keeps an arc in each piece of the flat it cuts, as the folded sheet keeps an edge in
        // each, so each circle is counted once.
        if shape == "round" {
            let dxf = run(&mut s, "sheet.export_dxf", json!({}))["dxf"].as_str().unwrap_or_default().to_string();
            let mut arcs: Vec<(cad_values::Vec2, f64)> = Vec::new();
            for g in solidcraft_io::read_dxf(&dxf).unwrap_or_default() {
                if let solidcraft_io::Geom2::Arc { c, a, .. } = g {
                    let rr = a.dist(c);
                    if !arcs.iter().any(|(o, q)| o.dist(c) < 1e-6 && (q - rr).abs() < 1e-6) {
                        arcs.push((c, rr));
                    }
                }
            }
            assert_eq!(arcs.len(), 4, "{arcs:?}");
            let lo =
                cad_values::Vec2::new(arcs.iter().map(|(c, _)| c.x).fold(f64::MAX, f64::min), arcs.iter().map(|(c, _)| c.y).fold(f64::MAX, f64::min));
            for (x, y) in [(0.0, 0.0), (92.0 + ba, 0.0), (92.0 + ba, 52.0 + ba), (0.0, 52.0 + ba)] {
                let at = lo + cad_values::Vec2::new(x, y);
                assert!(arcs.iter().any(|(c, r)| c.dist(at) < 1e-6 && (r - 4.0).abs() < 1e-6), "({x}, {y}): {arcs:?}");
            }
        }
    }
}

/// A plate 80 x 50, `plate` thick, with a wall 2 thick and 30 high standing on its edge y = 0
/// from `x0` to `x1`, joined (with a 2 mm plate, a shell).
fn bracket(s: &mut Session, x0: f64, x1: f64, plate: f64) {
    run(s, "solid.box", json!({"length": 80, "width": 50, "height": plate, "body_name": "Bracket"}));
    run(s, "solid.box", json!({"length": x1 - x0, "width": 2, "height": 30, "corner": [x0, 0, 0], "operation": "join", "targets": ["Bracket"]}));
}

/// A wall standing on part of an edge (an L-bracket whose flange covers part of the plate's edge,
/// a tab): the plate's edge face and the wall's outside are one face, the plate's edge running on
/// past the wall a strip T high. Its bend ends where the wall does, and the rule's bend relief
/// (2 wide, from 1 past the bend line through the plate's edge) is cut into the plate beside each
/// end of the bend that has more plate beside it, as for an edge flange. The strip, lower than the
/// bend's setback R + T = 4, was used up by it and the conversion refused. Picked from the inside,
/// the plate's edge strips (one face with the wall's outside) are rims, and the wall's inside is
/// the sheet's: a bracket is sheet metal already, which Recognize reads (#6748). T 2, R 2, K 0.44:
/// BA = 1.44 π, BD = 8 − BA.
#[test]
fn a_bend_ends_where_its_wall_ends_with_the_rules_bend_relief_beside_it() {
    let (t, r, k) = (2.0, 2.0, 0.44);
    let ba = FRAC_PI_2 * (r + k * t);
    let bd = deduction(FRAC_PI_2, r, t, k);
    // Folded and flat: the plate less the bend's setback under the wall and the reliefs (2 x 5
    // each), the wall past the bend (30 − 4 high), and the bend on its neutral radius or as its
    // allowance.
    let parts = |wall: f64, reliefs: f64| {
        let flat = 80.0 * 50.0 - 4.0 * wall - 10.0 * reliefs + 26.0 * wall;
        (t * flat + FRAC_PI_2 * t * (r + t / 2.0) * wall, t * (flat + ba * wall))
    };
    // From the flat's low corner (the wall's far edge, 26 + BA − 4 past the plate's edge).
    let edge = 26.0 + ba - 4.0;
    // The wall in the middle, picked from the outside or the inside: the same sheet, the reliefs
    // x 18 … 20 and 60 … 62, through the plate's edge to 1 past the bend line.
    for (face, bend, way) in [([40.0, 25.0, 0.0], [40.0, 0.0, 0.0], "down"), ([40.0, 25.0, 2.0], [40.0, 2.0, 2.0], "up")] {
        let mut s = Session::default();
        rule(&mut s, "Test", t, k, r, 0.5);
        bracket(&mut s, 20.0, 60.0, 2.0);
        let out = run(&mut s, "sheet.recognize", json!({"body": "Bracket", "face": face, "bends": [bend]}));
        assert!(out["warning"].is_null(), "{way}: {out}");
        let rows = bend_rows(&mut s);
        assert!(rows.len() == 1 && rows[0].0 == 90 && rows[0].1 == way && (rows[0].2 - 40.0).abs() < 1e-6, "{way}: {rows:?}");
        assert!(same_size(flat_size(&mut s), (80.0, 80.0 - bd), 1e-6), "{way}: {:?}", flat_size(&mut s));
        let reliefs = [[18.0, edge], [18.0, edge + 5.0], [20.0, edge + 5.0], [60.0, edge + 5.0], [62.0, edge + 5.0], [62.0, edge]];
        assert!(outline_has(&mut s, &reliefs), "{way}: {:?}", outline_corners(&mut s));
        let (folded, flat) = parts(40.0, 2.0);
        let v = volume(&mut s);
        assert!((v - folded).abs() < 1e-4 * folded, "{way}: {v} vs {folded}");
        run(&mut s, "sheet.unfold", json!({}));
        assert!((volume(&mut s) - flat).abs() < 1e-6 * flat, "{way}: {} vs {flat}", volume(&mut s));
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - v).abs() < 1e-6 * v, "{way}");
    }
    // A wall at the plate's end: its bend runs from the plate's corner, one relief at its end.
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    bracket(&mut s, 0.0, 40.0, 2.0);
    run(&mut s, "sheet.recognize", json!({"body": "Bracket", "face": [40, 25, 0], "bends": [[20, 0, 0]]}));
    let rows = bend_rows(&mut s);
    assert!(rows.len() == 1 && (rows[0].2 - 40.0).abs() < 1e-6, "{rows:?}");
    assert!(outline_has(&mut s, &[[0.0, 0.0], [40.0, 0.0], [40.0, edge + 5.0], [42.0, edge + 5.0], [42.0, edge]]), "{:?}", outline_corners(&mut s));
    let (folded, _) = parts(40.0, 1.0);
    assert!((volume(&mut s) - folded).abs() < 1e-4 * folded, "{} vs {folded}", volume(&mut s));
    // A 5 mm plate with the 2 mm wall: Recognize reads the plate's own thickness (#6748), and a
    // wall 2 thick is no panel of a sheet 5 thick: refused, saying so.
    let mut s = Session::default();
    rule(&mut s, "Test", t, k, r, 0.5);
    bracket(&mut s, 20.0, 60.0, 5.0);
    let e = s
        .execute("sheet.recognize", &json!({"body": "Bracket", "face": [40, 25, 0], "bends": [[40, 0, 0]]}))
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.contains("joins a wall 2.000 mm thick to a sheet 5.000 mm thick"), "{e}");
}

/// Both together: a plate 100 x 60 x 2 with a wall along its whole edge y = 0 and one on its edge
/// x = 100 from y = 0 to 30 only, a round corner relief 8 across. The walls meet at the corner,
/// closed with the gap (each ends g/√2 + T from the other's outside) and relieved there; the
/// shorter one's bend ends at y = 30 with a bend relief beside it. In the flat from the plate's
/// corner: the plate from y = 4 and up to x = 96 beside the short wall, 100 past it; the bend
/// relief x 95 … 100, y 30 … 32. The corner's relief belongs to the corner (#6748): centered
/// where the two bends' center lines cross, BA / 2 out from the plate's corner (96, 4) both ways,
/// it takes 4 − BA / 2 off each bend's end there, and from every piece of the flat it reaches: a
/// sliver of the plate, the bends' ends and the walls' ends.
#[test]
fn a_wall_on_part_of_an_edge_meets_a_wall_at_a_relieved_corner_and_is_relieved_at_its_end() {
    let (t, r, k, gap) = (2.0, 2.0, 0.44, 0.5);
    let ba = FRAC_PI_2 * (r + k * t);
    let mut s = Session::default();
    relief_rule(&mut s, "round");
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Part"}));
    run(&mut s, "solid.box", json!({"length": 100, "width": 2, "height": 30, "operation": "join", "targets": ["Part"]}));
    run(&mut s, "solid.box", json!({"length": 2, "width": 30, "height": 30, "corner": [98, 0, 0], "operation": "join", "targets": ["Part"]}));
    let out = run(&mut s, "sheet.convert", json!({"body": "Part", "face": [50, 30, 0], "bends": [[50, 0, 0], [100, 15, 0]]}));
    assert!(out["warning"].is_null(), "{out}");
    // The bends run from the plate's end, and from the short wall's end, to the corner where their
    // tangent lines cross (x 96, y 4), less what the relief takes there.
    let (h, size) = (ba / 2.0, 4.0);
    let mut lengths: Vec<f64> = bend_rows(&mut s).iter().map(|row| row.2).collect();
    lengths.sort_by(f64::total_cmp);
    let want = [26.0 - (size - h), 96.0 - (size - h)];
    assert!(lengths.len() == 2 && lengths.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "{lengths:?} vs {want:?}");
    // What the relief takes, about its center: of the plate, the corner beyond both tangent
    // lines; of each bend, its zone up to the corner; of each wall, its end, cut back from the
    // other wall's outside, past its tangent line. The two bends and the two walls alike.
    let cut = t + gap / SQRT_2;
    let far = 1e3;
    let plate = disc_in_box(size, (-far, -h), (h, far));
    let zone = disc_in_box(size, (-far, -h), (-h, h));
    let wall = disc_in_box(size, (-far, size - h - cut), (-far, -h));
    // The plate less the setbacks, the relief and the bend relief; the walls 26 high, each from
    // the corner's closed end to its own end; the bends' zones 96 and 26 long to the corner.
    let base = 100.0 * 56.0 - 4.0 * 26.0 - plate - 10.0;
    let walls = 26.0 * ((100.0 - cut) + (30.0 - cut)) - 2.0 * wall;
    let zones = ba * 122.0 - 2.0 * zone;
    // Folded, a bend's metal is its flat zone's on its neutral arc, (R + T / 2) / (R + K T) as much.
    let folded = t * (base + walls) + t * zones * (r + t / 2.0) / (r + k * t);
    let v = volume(&mut s);
    assert!((v - folded).abs() < 1e-6 * folded, "{v} vs {folded}");
    // From the flat's low corner (the long wall's far edge, 26 + BA − 4 past y = 0): the bend
    // relief's corners.
    let edge = 26.0 + ba - 4.0;
    assert!(outline_has(&mut s, &[[95.0, edge + 30.0], [95.0, edge + 32.0], [100.0, edge + 32.0]]), "{:?}", outline_corners(&mut s));
    run(&mut s, "sheet.unfold", json!({}));
    let flat = t * (base + walls + zones);
    assert!((volume(&mut s) - flat).abs() < 1e-6 * flat, "{} vs {flat}", volume(&mut s));
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - v).abs() < 1e-6 * v);
}

/// The area of the disc of radius `r` about the origin within the box `[u0, u1] x [v0, v1]`.
fn disc_in_box(r: f64, (u0, u1): (f64, f64), (v0, v1): (f64, f64)) -> f64 {
    let (v0, v1) = (v0.max(-r), v1.min(r));
    if v0 >= v1 {
        return 0.0;
    }
    // At height `v` the disc spans |u| <= s(v) = √(r² − v²); `whole` integrates s.
    let half = |v: f64| (r * r - v * v).max(0.0).sqrt();
    let whole = |v: f64| 0.5 * (v * half(v) + r * r * (v / r).clamp(-1.0, 1.0).det_asin());
    // Between the heights where s reaches either side of the box, each side is the disc's or the
    // box's throughout.
    let mut at = vec![v0, v1];
    for u in [u0, u1] {
        if u.abs() < r {
            let w = half(u);
            at.extend([-w, w]);
        }
    }
    at.retain(|v| *v >= v0 && *v <= v1);
    at.sort_by(f64::total_cmp);
    at.dedup();
    at.windows(2)
        .map(|w| {
            let (a, b) = (w[0], w[1]);
            let s = half(0.5 * (a + b));
            if u1.min(s) <= u0.max(-s) {
                return 0.0;
            }
            let right = if u1 < s { u1 * (b - a) } else { whole(b) - whole(a) };
            let left = if u0 > -s { u0 * (b - a) } else { whole(a) - whole(b) };
            right - left
        })
        .sum()
}

#[path = "sheet_surface_bead_tests.rs"]
mod beads;
#[path = "sheet_surface_cut_tests.rs"]
mod cuts;
#[path = "sheet_recognize_tests.rs"]
mod recognize;
#[path = "sheet_surface_convert_tests.rs"]
mod surfaces;

/// A tray of this build's own sheet metal: a 120 x 90 base, T 1, R 1, K 0.5, gap 0.6, its four
/// walls 30 high under the rule's corner relief `shape`, made in one edge flange feature or in
/// two (long walls, then short), written to a STEP and inserted into a new design as a plain
/// solid. Its bends are picked at mid-length on their outer cylinders, (R + T) out from their
/// axes 45° round from the base. Returns the new design (with the rule), the picks and the
/// design the tray was made in.
fn tray_round_trip(shape: &str, two: bool) -> (Session, Vec<[f64; 3]>, Session) {
    slotted_tray_round_trip(shape, two, &[])
}

/// [`tray_round_trip`] with `slots` (x0, y0, x1, y1) cut through the unfolded tray before it is
/// folded again and written out.
fn slotted_tray_round_trip(shape: &str, two: bool, slots: &[[f64; 4]]) -> (Session, Vec<[f64; 3]>, Session) {
    let (t, r) = (1.0, 1.0);
    let rule = json!({"name": "T", "thickness": "1 mm", "k_factor": "0.5", "bend_radius": "1 mm", "gap": "0.6 mm", "corner_relief_shape": shape, "corner_relief": "3 mm", "active": true});
    let mut a = Session::default();
    run(&mut a, "sheet.manage_rules", rule.clone());
    run(&mut a, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut a, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [120, 90]}));
    run(&mut a, "sketch.finish", json!({}));
    run(&mut a, "sheet.flange", json!({"type": "base", "sketch": "Base", "rule": "T"}));
    let (long, short) = (json!([[60, 0, 1], [60, 90, 1]]), json!([[120, 45, 1], [0, 45, 1]]));
    if two {
        run(&mut a, "sheet.flange", json!({"edges": long, "height": 30}));
        run(&mut a, "sheet.flange", json!({"edges": short, "height": 30}));
    } else {
        let mut all = long.as_array().cloned().unwrap_or_default();
        all.extend(short.as_array().cloned().unwrap_or_default());
        run(&mut a, "sheet.flange", json!({"edges": all, "height": 30}));
    }
    if !slots.is_empty() {
        run(&mut a, "sheet.unfold", json!({}));
        for (i, [x0, y0, x1, y1]) in slots.iter().enumerate() {
            let name = format!("Slot{i}");
            run(&mut a, "sketch.create", json!({"plane": "XY", "name": name}));
            run(&mut a, "sketch.rectangle.two_point", json!({"p0": [x0, y0], "p1": [x1, y1]}));
            run(&mut a, "sketch.finish", json!({}));
            run(&mut a, "solid.extrude", json!({"sketch": name, "through_all": true, "operation": "cut", "direction": "symmetric"}));
        }
        run(&mut a, "sheet.refold", json!({}));
    }
    let path = std::env::temp_dir().join(format!("solidcraft-tray-round-trip-{shape}-{two}-{}-{}.step", slots.len(), std::process::id()));
    run(&mut a, "file.export", json!({"path": path.to_string_lossy()}));
    let mut s = Session::default();
    run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    run(&mut s, "sheet.manage_rules", rule);
    // Each bend's axis lies R + T in from the base's edge and R + T above its bottom face.
    let (o, d) = (r + t, (r + t) * std::f64::consts::FRAC_1_SQRT_2);
    let picks = vec![[60.0, o - d, o - d], [60.0, 90.0 - o + d, o - d], [120.0 - o + d, 45.0, o - d], [o - d, 45.0, o - d]];
    (s, picks, a)
}

/// The flat's outline area and its bends' lengths, longest first.
fn flat_area_and_bends(s: &mut Session) -> (f64, Vec<f64>) {
    let f = flat(s);
    let ring = |l: &Value| {
        let p: Vec<(f64, f64)> =
            l.as_array().into_iter().flatten().map(|q| (q[0].as_f64().unwrap_or(f64::NAN), q[1].as_f64().unwrap_or(f64::NAN))).collect();
        (0..p.len()).map(|i| p[i].0 * p[(i + 1) % p.len()].1 - p[(i + 1) % p.len()].0 * p[i].1).sum::<f64>().abs() / 2.0
    };
    let area = f["outline"].as_array().into_iter().flatten().map(ring).sum();
    let mut bends: Vec<f64> = f["bends"].as_array().into_iter().flatten().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect();
    bends.sort_by(|x, y| y.total_cmp(x));
    (area, bends)
}

/// A tray made with this build's sheet metal, read back from STEP, is recognized as the same tray
/// (an import is Recognize's, #6748): the walls that run on past their bends' ends (a notch, a
/// tear) step down to the bend there, and a round relief's arc stays; also with the short walls
/// made in a second feature, which closes its corners as one feature does.
#[test]
fn trays_of_its_own_sheet_metal_convert_back() {
    // A round relief's edge on a bend is a circle of the flat folded round the bend: its angle
    // round the bend runs as the circle's sine does along it, which no spline holds exactly. The
    // kernel folds it as degree-7 pieces within FOLD_TOL times the edge's size of the fold
    // (FOLD_TOL = 1e-7, solidcore's eval/folded.rs, as close as a folded edge's own chain keeps to
    // the fold), and the converted tray reads its reliefs back from those pieces. So the round
    // trip keeps a round relief to that tolerance, not to a rounding: each of its arcs on a bend
    // may lie up to off = 1e-7 x 120 mm from the circle (120 mm, the tray's largest coordinate,
    // bounds every edge's size). The relief, r = 1.5, is centred where the zones' centre lines
    // cross, BA/2 = (π/4)(R + K T) = 0.375π short of each bend's notched end, so its arc on each
    // bend is 2 r acos(BA/2 / r) = 2.002371 long, and there are eight (two bends at each of four
    // corners): 16.018973 in all. The flat's area may move by off times that (0.000192 mm²), the
    // solid by T times that (0.000192 mm³), and each bend's length by off at each of its two ends,
    // 2 off = 0.000024 (its centre line meets each arc square to it, through the arc's centre).
    // The outline `sheet.flat_pattern` lists is chords 1e-3 off its curves, which the two trays
    // draw differently (an arc, and the curve read back from the body), so a round relief's flat
    // is measured exactly instead: unfolded, the sheet is its flat drawn T deep, and its volume
    // over T is the flat's area.
    // Why not 1e-9 of the volume, as on main and for the notch and the tear here: main's round
    // relief was a sector of the base and a cut straight across each bend 1.5 from the corner, and
    // a line across a bend folds to a circle, which a spline holds exactly, so its round trip was
    // exact. Here the relief is the circle of the flat, cut from every piece it reaches (the
    // develop crate's `Corner`), the bends' zones too, so its edge on each bend is the folded
    // circle above and comes back only to the fold's tolerance. The bound, 0.000192 mm³, is under
    // 1e-8 of the tray's volume, more than 21000 mm³ (at T 1, the base inside its setbacks R + T,
    // 116 x 86, and the walls past theirs, 28 high on bends 116 and 86 long, alone hold 21288).
    // T 1, the relief 3 across, BA = (π/2)(R + K T) with R 1, K 0.5.
    let (t, r, ba) = (1.0, 1.5, FRAC_PI_2 * 1.5);
    let (off, arcs) = (1e-7 * 120.0, 8.0 * 2.0 * r * (ba / 2.0 / r).det_acos());
    let (round_volume, round_area, round_bend) = (off * arcs * t, off * arcs, 2.0 * off);
    for shape in ["notch", "tear", "round"] {
        for two in [false, true] {
            let what = format!("{shape}, {}", if two { "two features" } else { "one feature" });
            let (mut s, picks, mut source) = tray_round_trip(shape, two);
            let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
            let out = s.execute("sheet.recognize", &json!({"body": body, "face": [60, 45, 0], "bends": picks, "rule": "T"}));
            assert!(out.is_ok(), "{what}: {}", out.err().map(|e| e.to_string()).unwrap_or_default());
            // The same tray: its solid, and its flat with the same bends (a round relief to the
            // fold's tolerance, above).
            let round = shape == "round";
            let (v, size, (area, bends)) = (volume(&mut source), flat_size(&mut source), flat_area_and_bends(&mut source));
            let (dv, db) = if round { (round_volume, round_bend) } else { (1e-9 * v, 1e-6) };
            assert!((volume(&mut s) - v).abs() < dv, "{what}: {} vs {v}", volume(&mut s));
            assert!(same_size(flat_size(&mut s), size, 1e-6), "{what}: {:?} vs {size:?}", flat_size(&mut s));
            let (got_area, got_bends) = flat_area_and_bends(&mut s);
            assert!(round || (got_area - area).abs() < 1e-9 * area, "{what}: {got_area} vs {area}");
            assert!(
                got_bends.len() == bends.len() && got_bends.iter().zip(&bends).all(|(x, y)| (x - y).abs() < db),
                "{what}: {got_bends:?} vs {bends:?}"
            );
            // A round relief's flat, exactly (last: it unfolds both trays).
            if round {
                run(&mut s, "sheet.unfold", json!({}));
                run(&mut source, "sheet.unfold", json!({}));
                let (got, want) = (volume(&mut s) / t, volume(&mut source) / t);
                assert!((got - want).abs() < round_area, "{what}: flat {got} vs {want}");
            }
        }
    }
}

/// A bend that slots cross is one bend, however many of its pieces are picked: the pieces of
/// its cylinder between the slots are all bent, and the slots come back as cut-outs across it.
/// The tray is read back from STEP, so Recognize reads it (#6748).
#[test]
fn a_bend_split_by_slots_across_it_converts_as_one_bend() {
    // Two slots across the long bend at y = 0, one across the short bend at x = 120, from the
    // base into the walls of the unfolded tray.
    let slots = [[30.0, -6.0, 40.0, 8.0], [70.0, -6.0, 80.0, 8.0], [112.0, 55.0, 126.0, 65.0]];
    for shape in ["notch", "tear"] {
        for every in [false, true] {
            let what = format!("{shape}, {}", if every { "every piece picked" } else { "one piece picked" });
            let (mut s, mut picks, mut source) = slotted_tray_round_trip(shape, false, &slots);
            if every {
                let (o, d) = (2.0, 2.0 * std::f64::consts::FRAC_1_SQRT_2);
                picks.extend([[15.0, o - d, o - d], [100.0, o - d, o - d], [120.0 - o + d, 20.0, o - d], [120.0 - o + d, 75.0, o - d]]);
            }
            let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
            let out = s.execute("sheet.recognize", &json!({"body": body, "face": [60, 45, 0], "bends": picks, "rule": "T"}));
            assert!(out.is_ok(), "{what}: {}", out.err().map(|e| e.to_string()).unwrap_or_default());
            let (v, size, (area, bends)) = (volume(&mut source), flat_size(&mut source), flat_area_and_bends(&mut source));
            let cutouts = flat(&mut source)["cutouts"].as_array().map(Vec::len);
            assert_eq!(cutouts, Some(3), "{what}");
            assert!((volume(&mut s) - v).abs() < 1e-6 * v, "{what}: {} vs {v}", volume(&mut s));
            assert!(same_size(flat_size(&mut s), size, 1e-6), "{what}: {:?} vs {size:?}", flat_size(&mut s));
            let (got_area, got_bends) = flat_area_and_bends(&mut s);
            assert!((got_area - area).abs() < 1e-6 * area, "{what}: {got_area} vs {area}");
            assert!(
                got_bends.len() == bends.len() && got_bends.iter().zip(&bends).all(|(x, y)| (x - y).abs() < 1e-6),
                "{what}: {got_bends:?} vs {bends:?}"
            );
            assert_eq!(flat(&mut s)["cutouts"].as_array().map(Vec::len), cutouts, "{what}");
        }
    }
}

#[test]
fn converted_plate_side_accepts_an_exact_face_sketch_attachment() {
    // Keep the reported picks as inputs; face indices are not geometry oracles.
    for (convert, pick) in [
        (false, json!({"face": [100, 0, 1.75], "body": "Body1", "index": 3})),
        (true, json!({"face": [100, 50, 3], "body": "Body1", "index": 1})),
        (true, json!({"face": [100, 0, 1.75], "body": "Body1", "index": 4})),
    ] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 200, "width": 100, "height": 3, "body_name": "Body1"}));
        if convert {
            // The default sheet rule is part of the reproduction.
            run(&mut s, "sheet.convert", json!({"body": "Body1", "face": [100, 50, 3]}));
        }
        let made = run(&mut s, "sketch.create", json!({"plane": pick}));
        assert_eq!(made["attachment"], json!("exact_face"), "{made}");
    }
}

/// A positive side moves when its source dimension changes; y=0 alone cannot detect a fixed plane.
fn converted_plate_side_fixture(axis: usize) -> (Session, u64, u64, f64) {
    let (field, initial, point) = if axis == 0 { ("length", 200.0, [200.0, 50.0, 1.75]) } else { ("width", 100.0, [100.0, 100.0, 1.75]) };
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name":"Span","expression":format!("{initial} mm")}));
    let mut stock = json!({"length":200,"width":100,"height":3,"body_name":"Body1"});
    stock[field] = json!("Span");
    run(&mut s, "solid.box", stock);
    run(&mut s, "sheet.convert", json!({"body":"Body1","face":[100,50,3]}));
    let attached = run(&mut s, "sketch.create", json!({"name":"Attached","plane":{"face":point},"project_edges":false}));
    assert_eq!(attached["attachment"], json!("exact_face"), "{attached}");
    let attached = attached["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[1,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    let fixed =
        run(&mut s, "sketch.create", json!({"name":"Fixed","plane":{"face":point,"fixed":true},"project_edges":false}))["sketch"].as_u64().unwrap();
    run(&mut s, "sketch.line", json!({"points":[[0,0],[1,0]]}));
    run(&mut s, "sketch.finish", json!({}));
    (s, attached, fixed, initial)
}

fn converted_plate_attachment_ref(s: &Session, sketch: u64) -> &solidcraft_doc::PlaneRef {
    let solidcraft_doc::FeatureKind::Sketch { plane, .. } = &s.doc.feature(sketch).unwrap().kind else { panic!("not a sketch") };
    plane
}

fn check_converted_plate_side(s: &Session, attached: u64, fixed: u64, axis: usize, expected: f64, initial: f64) {
    use solidcraft_doc::FaceAttachmentStatus;
    let on_axis = |p: cad_values::Vec3| if axis == 0 { p.x } else { p.y };
    let plane = s.model.state().sketch(attached).unwrap().plane;
    assert!((on_axis(plane.origin) - expected).abs() < 1e-6, "attached: {plane:?}; expected axis {axis} at {expected}");
    assert!(on_axis(plane.normal()) > 1.0 - 1e-9, "{plane:?}");
    let control = s.model.state().sketch(fixed).unwrap().plane;
    assert!((on_axis(control.origin) - initial).abs() < 1e-6, "fixed control: {control:?}");
    assert!(matches!(s.placed_document().sketch_face_attachment(attached, &s.model), FaceAttachmentStatus::Healthy { .. }));
    assert!(matches!(s.placed_document().sketch_face_attachment(fixed, &s.model), FaceAttachmentStatus::Fixed { .. }));
    assert!(matches!(converted_plate_attachment_ref(s, attached), solidcraft_doc::PlaneRef::Face { anchor: Some(_), .. }));
    assert!(matches!(converted_plate_attachment_ref(s, fixed), solidcraft_doc::PlaneRef::Custom { .. }));
    assert!(
        s.model.results.iter().all(|result| result.error.is_none()),
        "{:?}",
        s.model.results.iter().map(|r| (&r.name, &r.error)).collect::<Vec<_>>()
    );
}

#[test]
fn converted_plate_side_attachment_follows_source_dimensions_and_undo() {
    for axis in [0, 1] {
        let (mut s, attached, fixed, initial) = converted_plate_side_fixture(axis);
        let reference = converted_plate_attachment_ref(&s, attached).clone();
        let changed = initial + if axis == 0 { 40.0 } else { 20.0 };
        check_converted_plate_side(&s, attached, fixed, axis, initial, initial);
        run(&mut s, "parameters.change", json!({"name":"Span","expression":format!("{changed} mm")}));
        check_converted_plate_side(&s, attached, fixed, axis, changed, initial);
        assert_eq!(converted_plate_attachment_ref(&s, attached), &reference);
        run(&mut s, "edit.undo", json!({}));
        check_converted_plate_side(&s, attached, fixed, axis, initial, initial);
        run(&mut s, "edit.redo", json!({}));
        check_converted_plate_side(&s, attached, fixed, axis, changed, initial);
        assert_eq!(converted_plate_attachment_ref(&s, attached), &reference);
    }
}

#[test]
fn converted_plate_side_attachment_reopens_and_follows_another_source_edit() {
    for axis in [0, 1] {
        let (s, attached, fixed, initial) = converted_plate_side_fixture(axis);
        let reference = converted_plate_attachment_ref(&s, attached).clone();
        let step = if axis == 0 { 40.0 } else { 20.0 };
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        check_converted_plate_side(&reopened, attached, fixed, axis, initial, initial);
        assert_eq!(converted_plate_attachment_ref(&reopened, attached), &reference);
        run(&mut reopened, "parameters.change", json!({"name":"Span","expression":format!("{} mm",initial + step)}));
        check_converted_plate_side(&reopened, attached, fixed, axis, initial + step, initial);
        let mut reopened_again = Session::new(solidcraft_doc::Document::from_json(&reopened.doc.to_json()).unwrap());
        check_converted_plate_side(&reopened_again, attached, fixed, axis, initial + step, initial);
        run(&mut reopened_again, "parameters.change", json!({"name":"Span","expression":format!("{} mm",initial + 2.0 * step)}));
        check_converted_plate_side(&reopened_again, attached, fixed, axis, initial + 2.0 * step, initial);
        assert_eq!(converted_plate_attachment_ref(&reopened_again, attached), &reference);
    }
}

/// SavedModel adoption, unlike cold evaluation, must deserialize the retained sheet origins.
#[test]
fn converted_plate_side_attachment_survives_saved_model_adoption_and_source_edit() {
    for axis in [0, 1] {
        let (s, attached, fixed, initial) = converted_plate_side_fixture(axis);
        let reference = converted_plate_attachment_ref(&s, attached).clone();
        let fixed_reference = converted_plate_attachment_ref(&s, fixed).clone();
        let mut saved = s.model.saved(&s.doc).expect("the evaluated sheet model saves");
        assert!(
            saved.records["surface_sheets"]
                .as_array()
                .unwrap()
                .iter()
                .any(|sheet| sheet.get("converted_boundaries").and_then(Value::as_object).is_some_and(|origins| !origins.is_empty())),
            "the saved model must contain the new sheet boundary metadata"
        );
        saved.records = serde_json::from_slice(&serde_json::to_vec(&saved.records).unwrap()).unwrap();
        let reloaded_doc = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let adopted = solidcraft_doc::Model::adopt(&reloaded_doc, &saved).expect("the cache must be adopted without reevaluation fallback");
        assert!(adopted.state().surface_sheets.iter().any(|sheet| !sheet.converted_boundaries.is_empty()));
        let mut reopened = Session::opened(reloaded_doc, Some(&saved));
        check_converted_plate_side(&reopened, attached, fixed, axis, initial, initial);
        assert_eq!(converted_plate_attachment_ref(&reopened, attached), &reference);
        assert_eq!(converted_plate_attachment_ref(&reopened, fixed), &fixed_reference);
        let changed = initial + if axis == 0 { 40.0 } else { 20.0 };
        run(&mut reopened, "parameters.change", json!({"name":"Span","expression":format!("{changed} mm")}));
        check_converted_plate_side(&reopened, attached, fixed, axis, changed, initial);
        assert_eq!(converted_plate_attachment_ref(&reopened, attached), &reference);
        assert_eq!(converted_plate_attachment_ref(&reopened, fixed), &fixed_reference);
    }
}

/// A 200 x 150 plate 0.8 thick (GI_0.8T: R 0.5, K 0.44, gap 0.5, torn corners) with a 100 x 80
/// opening, and walls 0.8 thick and 20 high standing on its top face along the opening's edges
/// `walls` names (S, N, W, E), each its own box, so the corners between them stay open; or,
/// `closed`, one ring of walls round the opening, #11903's B_SOLID. Returns the bends to give
/// Convert: each wall's foot on the top face.
fn collar_solid(s: &mut Session, walls: &[&str], closed: bool) -> Vec<[f64; 3]> {
    let rule = json!({"name": "GI_0.8T", "thickness": "0.8", "bend_radius": "0.5", "k_factor": "0.44", "gap": "0.5", "corner_relief_shape": "tear", "active": true});
    run(s, "sheet.manage_rules", rule);
    run(s, "solid.box", json!({"corner": [-100, -75, 0], "length": 200, "width": 150, "height": 0.8, "body_name": "Collar"}));
    if closed {
        run(s, "solid.box", json!({"corner": [-50.8, -40.8, 0.8], "length": 101.6, "width": 81.6, "height": 20, "operation": "join"}));
    }
    run(s, "solid.box", json!({"corner": [-50, -40, -1], "length": 100, "width": 80, "height": 30, "operation": "cut"}));
    let mut bends = Vec::new();
    for w in walls {
        let (corner, length, width, bend) = match *w {
            "S" => ([-50.0, -40.8, 0.8], 100.0, 0.8, [0.0, -40.8, 0.8]),
            "N" => ([-50.0, 40.0, 0.8], 100.0, 0.8, [0.0, 40.8, 0.8]),
            "W" => ([-50.8, -40.0, 0.8], 0.8, 80.0, [-50.8, 0.0, 0.8]),
            _ => ([50.0, -40.0, 0.8], 0.8, 80.0, [50.8, 0.0, 0.8]),
        };
        if !closed {
            run(s, "solid.box", json!({"corner": corner, "length": length, "width": width, "height": 20, "operation": "join"}));
        }
        bends.push(bend);
    }
    bends
}

/// #11903's Convert route: walls standing on the edges of an opening convert as flanges laid flat
/// in it, a wall on one edge or on two opposite ones, the sheet in one piece. Two walls at a
/// corner of the opening, one ending further short of it than the sheet's thickness, would run
/// into each other in the opening's corner when laid flat: Convert refuses them, as Unfold of
/// such a sheet did, saying so, and makes no sheet. Walls standing apart there by the sheet's
/// thickness, and a closed ring of walls, convert with their corners cut on the diagonal (see
/// `walls_standing_apart_round_an_opening_convert_with_their_corners_cut_on_the_diagonal` and
/// `a_ring_of_walls_round_an_opening_converts_with_its_corners_cut_on_the_diagonal`).
#[test]
fn walls_round_an_opening_convert_as_flanges_laid_in_it_and_two_meeting_at_its_corner_are_refused() {
    for walls in [&["S"][..], &["S", "N"][..]] {
        let mut s = Session::default();
        let bends = collar_solid(&mut s, walls, false);
        run(&mut s, "sheet.convert", json!({"body": "Collar", "face": [-80, 0, 0.8], "bends": bends}));
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{walls:?}: {m}");
        assert_eq!(flat(&mut s)["bends"].as_array().map_or(0, Vec::len), walls.len(), "{walls:?}");
        run(&mut s, "sheet.unfold", json!({}));
    }
    // The wall on the west edge, and one on the south edge that ends 2 short of the opening's
    // corner: 2.8 short of where its line crosses the west wall's.
    let mut s = Session::default();
    let mut bends = collar_solid(&mut s, &["W"], false);
    run(&mut s, "solid.box", json!({"corner": [-48, -40.8, 0.8], "length": 98, "width": 0.8, "height": 20, "operation": "join"}));
    bends.push([0.0, -40.8, 0.8]);
    let e = s.execute("sheet.convert", &json!({"body": "Collar", "face": [-80, 0, 0.8], "bends": bends})).unwrap_err().to_string();
    assert!(e.contains("two flanges at a corner of a hole run into each other when laid flat"), "{e}");
    assert!(s.model.state().surface_sheets.is_empty(), "no sheet");
}

/// #11903's open corners: walls 0.8 thick and 20 high standing on the edges of the 100 x 80
/// opening, each its own box as long as its edge, so two at a corner stand apart there by the
/// sheet's thickness, each ending on the other's inner face (GI_0.8T: R 0.5, K 0.44, gap 0.5).
/// Their lines on the plate, its top face along their outer feet, stop 0.8 short of where they
/// cross, and the plate's 0.8 x 0.8 square between their ends lies past both. Laid flat in the
/// opening the walls would both take its corner: the corner is cut as a closed ring's is (see
/// `a_ring_of_walls_round_an_opening_converts_with_its_corners_cut_on_the_diagonal`), at the
/// point where the lines cross, the square going with the slit. The slit's side crosses each line
/// a = 0.5 / √2 + δ = 0.773942 from that point (δ = ((R + T)^⅔ − R^⅔)^1.5 = 0.420389, how far the
/// outside of a bend gets past the side it ends on; laid flat, BA − 2 R = 0.338318),
/// c = 0.8 − a = 0.026058 before the wall's end: each wall runs on to it, its bend c longer, and
/// is cut at 45° from there, carried on across its bend. A wall's end gives up (20 − c)² / 2 and
/// takes on c² / 2 at its foot: 200 − 20 c. A corner gives up T (2 (200 − 20 c) + T²) =
/// 319.678 mm³, as the note says, and the sheet is one shell. With walls apart at all four
/// corners it is the ring's sheet: its bends as long, and as much metal. Laid flat, each bend's
/// zone is BA long where folded it is (π/2)(R + T/2) at mid-thickness: the flat is (π/2) T² (½ −
/// K) of the bends' length less, and it folds back as it was. Before, Convert refused walls apart
/// at a corner ("run into each other when laid flat").
#[test]
fn walls_standing_apart_round_an_opening_convert_with_their_corners_cut_on_the_diagonal() {
    let c = 0.8 - (0.5 / 2f64.sqrt() + (1.3_f64.det_powf(2.0 / 3.0) - 0.5_f64.det_powf(2.0 / 3.0)).det_powf(1.5));
    // The walls, the corners where two stand apart, what the note says they give up, and the
    // bends' lengths: each c longer at each corner it reaches.
    let cases: [(&[&str], usize, &str, Vec<f64>); 2] = [
        (&["S", "W"], 1, "319.678 mm³ less", vec![80.0 + c, 100.0 + c]),
        (&["S", "N", "W", "E"], 4, "1278.713 mm³ less", vec![80.0 + 2.0 * c, 80.0 + 2.0 * c, 100.0 + 2.0 * c, 100.0 + 2.0 * c]),
    ];
    let mut four = f64::NAN;
    for (walls, corners, given, want) in cases {
        let mut s = Session::default();
        let bends = collar_solid(&mut s, walls, false);
        let r = run(&mut s, "sheet.convert", json!({"body": "Collar", "face": [-80, 0, 0.8], "bends": bends}));
        let note = r["warning"].as_str().unwrap_or_default();
        let counted = if corners == 1 { "1 corner where walls round an opening meet".to_string() } else { format!("{corners} corners where walls") };
        assert!(note.contains(&counted) && note.contains(given), "{walls:?}: {r}");
        let m = run(&mut s, "inspect.measure", json!({}));
        assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{walls:?}: {m}");
        let folded = volume(&mut s);
        four = folded;
        let f = flat(&mut s);
        let num = |b: &Value, k: &str| b[k].as_f64().unwrap_or(f64::NAN);
        let made = f["bends"].as_array().cloned().unwrap_or_default();
        assert!(made.iter().all(|b| (num(b, "angle_deg") - 90.0).abs() < 1e-6 && (num(b, "radius") - 0.5).abs() < 1e-9), "{walls:?}: {made:?}");
        let mut lengths: Vec<f64> = made.iter().map(|b| num(b, "length")).collect();
        lengths.sort_by(f64::total_cmp);
        assert!(lengths.len() == want.len() && lengths.iter().zip(&want).all(|(l, w)| (l - w).abs() < 1e-6), "{walls:?}: {lengths:?} vs {want:?}");
        run(&mut s, "sheet.unfold", json!({}));
        let laid = volume(&mut s);
        let less = std::f64::consts::FRAC_PI_2 * 0.8 * 0.8 * (0.5 - 0.44) * want.iter().sum::<f64>();
        assert!((folded - laid - less).abs() < 1e-6, "{walls:?}: folded {folded}, flat {laid}, want {less} less");
        run(&mut s, "sheet.refold", json!({}));
        assert!((volume(&mut s) - folded).abs() < 1e-6, "{walls:?}: {} vs {folded}", volume(&mut s));
    }
    // Apart at all four corners, the ring's sheet.
    let mut s = Session::default();
    let bends = collar_solid(&mut s, &["S", "N", "W", "E"], true);
    run(&mut s, "sheet.convert", json!({"body": "Collar", "face": [-80, 0, 0.8], "bends": bends}));
    let ring = volume(&mut s);
    assert!((four - ring).abs() < 1e-6, "walls apart {four}, ring {ring}");
}

/// Walls standing apart at a corner of the plate's outline, not of an opening, are no opening's
/// corner: a 200 x 150 plate 0.8 thick (GI_0.8T) with walls 0.8 thick and 20 high on its south
/// and west edges, their outer faces on the edges, each ending `gap` short of the other's inner
/// face. Their lines on the plate's top face stop `gap` short of where they cross, and the plate's
/// square between their ends lies past both, as round an opening's corner; but the plate runs on
/// past the square, and the walls lie flat outward, away from each other. They convert as they
/// did before walls standing apart round an opening did: as walls standing further apart than the
/// sheet's thickness, which no corner of an opening reaches, with nothing cut at the corner.
/// Walls apart by 0.5 or 0.8 were refused for a while ("the slit that parts two walls at a corner
/// of an opening would cut the sheet apart").
#[test]
fn walls_standing_apart_at_a_corner_of_the_plates_outline_convert_as_walls_further_apart_do() {
    let tray = |gap: f64| {
        let mut s = Session::default();
        let rule = json!({"name": "GI_0.8T", "thickness": "0.8", "bend_radius": "0.5", "k_factor": "0.44", "gap": "0.5", "corner_relief_shape": "tear", "active": true});
        run(&mut s, "sheet.manage_rules", rule);
        run(&mut s, "solid.box", json!({"corner": [-100, -75, 0], "length": 200, "width": 150, "height": 0.8, "body_name": "Tray"}));
        run(&mut s, "solid.box", json!({"corner": [-99.2 + gap, -75, 0.8], "length": 199.2 - gap, "width": 0.8, "height": 20, "operation": "join"}));
        run(&mut s, "solid.box", json!({"corner": [-100, -74.2 + gap, 0.8], "length": 0.8, "width": 149.2 - gap, "height": 20, "operation": "join"}));
        let r = run(&mut s, "sheet.convert", json!({"body": "Tray", "face": [0, 0, 0.8], "bends": [[0, -74.2, 0.8], [-99.2, 0, 0.8]]}));
        let m = run(&mut s, "inspect.measure", json!({}));
        let f = flat(&mut s);
        let mut lengths: Vec<f64> =
            f["bends"].as_array().cloned().unwrap_or_default().iter().map(|b| b["length"].as_f64().unwrap_or(f64::NAN)).collect();
        lengths.sort_by(f64::total_cmp);
        (r["warning"].clone(), m["bodies"][0]["kernel"]["shells"].clone(), volume(&mut s), lengths)
    };
    let (warning, shells, folded, lengths) = tray(2.0);
    assert!(warning.is_null() && shells == 1 && lengths.len() == 2, "{warning} {shells} {lengths:?}");
    for gap in [0.5, 0.8] {
        let (w, sh, v, l) = tray(gap);
        assert!(w.is_null() && sh == 1, "{gap}: {w} {sh}");
        assert!(
            (v - folded).abs() < 1e-6 && l.len() == lengths.len() && l.iter().zip(&lengths).all(|(a, b)| (a - b).abs() < 1e-6),
            "{gap}: {v} {l:?} vs {folded} {lengths:?}"
        );
    }
}

/// #11903's B_SOLID: a ring of walls 0.8 thick and 20 high round the 100 x 80 opening, closed
/// where they meet, read from the plate's top face (GI_0.8T: R 0.5, K 0.44, gap 0.5). Laid flat in
/// the opening, the walls would both take the square at each corner: each corner is cut on its
/// diagonal. The plate is slit along it, the rule's gap wide and 2 δ cos 45° wider, δ =
/// ((R + T)^⅔ − R^⅔)^1.5 = 0.420389 how far the outside of a bend gets past the side it ends on
/// (laid flat, BA − 2 R = 0.338318); each bend ends where the slit's side crosses it, a =
/// 0.5 / √2 + δ = 0.773942 from the corner, so the bends are 101.6 − 2 a = 100.052116 and
/// 81.6 − 2 a = 80.052116 long; and each wall's end is cut at 45° from there, carried on across its bend, giving
/// up 8 T (20 a + 20² / 2) = 1379.065 mm³, as the note says. One shell. Laid flat, each bend's zone
/// is BA long where folded it is (π/2)(R + T/2) at mid-thickness: the flat is (π/2) T² (½ − K) of
/// the bends' length less, 21.727263 mm³; it folds back as it was. Before, Convert refused the ring
/// (its corners "would have to be cut on the diagonal"), and earlier still built it in 8 shells.
#[test]
fn a_ring_of_walls_round_an_opening_converts_with_its_corners_cut_on_the_diagonal() {
    let mut s = Session::default();
    let bends = collar_solid(&mut s, &["S", "N", "W", "E"], true);
    let r = run(&mut s, "sheet.convert", json!({"body": "Collar", "face": [-80, 0, 0.8], "bends": bends}));
    let note = r["warning"].as_str().unwrap_or_default();
    assert!(note.contains("4 corners where walls round an opening meet") && note.contains("1379.065 mm³ less"), "{r}");
    let m = run(&mut s, "inspect.measure", json!({}));
    assert_eq!(m["bodies"][0]["kernel"]["shells"], 1, "{m}");
    let folded = volume(&mut s);
    let f = flat(&mut s);
    let num = |b: &Value, k: &str| b[k].as_f64().unwrap_or(f64::NAN);
    let made = f["bends"].as_array().cloned().unwrap_or_default();
    assert!(made.iter().all(|b| (num(b, "angle_deg") - 90.0).abs() < 1e-6 && (num(b, "radius") - 0.5).abs() < 1e-9), "{made:?}");
    let mut lengths: Vec<f64> = made.iter().map(|b| num(b, "length")).collect();
    lengths.sort_by(f64::total_cmp);
    let want = [80.052116194620, 80.052116194620, 100.052116194620, 100.052116194620];
    assert!(lengths.len() == 4 && lengths.iter().zip(want).all(|(l, w)| (l - w).abs() < 1e-6), "{lengths:?}");
    run(&mut s, "sheet.unfold", json!({}));
    let laid = volume(&mut s);
    assert!((folded - laid - 21.727262721).abs() < 1e-6, "folded {folded}, flat {laid}");
    run(&mut s, "sheet.refold", json!({}));
    assert!((volume(&mut s) - folded).abs() < 1e-6, "{} vs {folded}", volume(&mut s));
}

/// Sheet metal on a plate with a modelled thread through it (#24786): Recognize, Convert and
/// Measure read the thread as a plain hole at its crest, so the part converts and its flat has a
/// round hole; walls that are no thread through a plate are read as they are.
mod threads {
    use std::f64::consts::PI;

    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn rule(s: &mut Session, t: f64) {
        let mm = |v: f64| format!("{v} mm");
        run(
            s,
            "sheet.manage_rules",
            json!({"name": "Plate", "thickness": mm(t), "k_factor": "0.44", "bend_radius": mm(t), "gap": "0.5 mm", "active": true}),
        );
    }

    fn volume(s: &mut Session) -> f64 {
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
    }

    fn flat_circles(s: &mut Session) -> Vec<f64> {
        let shapes = run(s, "sheet.flat_pattern", json!({}))["cutout_shapes"].as_array().cloned().unwrap_or_default();
        shapes.iter().filter_map(|x| x.get("circle")).map(|x| x["radius"].as_f64().unwrap_or(f64::NAN)).collect()
    }

    const T: f64 = 3.0;

    /// A 60 x 25 x 3 plate with a 3.3 mm hole through it at (30, 12.5), threaded M4, modelled.
    fn threaded_plate(s: &mut Session) {
        threaded_plate_of(s, json!(60));
    }

    fn threaded_plate_of(s: &mut Session, length: Value) {
        run(s, "solid.box", json!({"length": length, "width": 25, "height": T, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(s, "solid.hole", json!({"position": [30, 12.5, T], "diameter": 3.3}));
        run(s, "solid.thread", json!({"face": [31.65, 12.5, 1.5], "designation": "M4", "modeled": true}));
    }

    /// One round hole at the thread's crest, a little under the M4's 4 mm, and the plate's metal less
    /// that hole.
    fn one_plain_hole(s: &mut Session, area: f64) {
        let circles = flat_circles(s);
        assert!(circles.len() == 1 && (1.55..1.7).contains(&circles[0]), "{circles:?}");
        let want = (area - PI * circles[0] * circles[0]) * T;
        assert!((volume(s) - want).abs() < 1e-4 * want, "{} vs {want}", volume(s));
    }

    #[test]
    fn a_plate_with_a_modelled_thread_through_it_is_recognized_with_a_plain_hole() {
        let mut s = Session::default();
        rule(&mut s, T);
        threaded_plate(&mut s);
        let measured = run(&mut s, "sheet.measure_body", json!({"body": "Plate"}));
        assert!((measured["thickness_mm"].as_f64().unwrap_or(f64::NAN) - T).abs() < 1e-9, "{measured}");
        run(&mut s, "sheet.recognize", json!({"body": "Plate"}));
        one_plain_hole(&mut s, 60.0 * 25.0);
    }

    #[test]
    fn a_plate_with_a_modelled_thread_through_it_converts_with_a_plain_hole() {
        let mut s = Session::default();
        rule(&mut s, T);
        threaded_plate(&mut s);
        run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [10, 10, T]}));
        one_plain_hole(&mut s, 60.0 * 25.0);
    }

    #[test]
    fn a_threaded_plate_read_back_from_step_is_recognized_with_a_plain_hole() {
        let path = std::env::temp_dir().join(format!("solidcraft-sheet-thread-{}.step", std::process::id()));
        let mut made = Session::default();
        threaded_plate(&mut made);
        run(&mut made, "file.export", json!({"path": path.to_string_lossy()}));
        let mut s = Session::default();
        run(&mut s, "file.insert_step", json!({"path": path.to_string_lossy()}));
        let _ = std::fs::remove_file(&path);
        rule(&mut s, T);
        let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
        run(&mut s, "sheet.recognize", json!({"body": body, "face": [10, 10, T]}));
        one_plain_hole(&mut s, 60.0 * 25.0);
    }

    /// An L 3 thick and 25 long, its base 60 and its leg 40 to the sharp corner outside, with the
    /// threaded hole through the base: the bend is bent and the hole is plain.
    #[test]
    fn a_bent_plate_with_a_modelled_thread_through_it_is_recognized_with_a_plain_hole() {
        let mut s = Session::default();
        rule(&mut s, T);
        let pts = [[0.0, 40.0], [0.0, 0.0], [60.0, 0.0], [60.0, T], [T, T], [T, 40.0]];
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Section"}));
        run(&mut s, "sketch.line", json!({"points": pts, "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Section", "distance": 25, "body_name": "Section"}));
        run(&mut s, "solid.hole", json!({"position": [30, T, 12.5], "diameter": 3.3}));
        run(&mut s, "solid.thread", json!({"face": [31.65, 1.5, 12.5], "designation": "M4", "modeled": true}));
        run(&mut s, "sheet.recognize", json!({"body": "Section", "face": [45, 0, 12.5], "bends": [[0, 0, 12.5]]}));
        let f = run(&mut s, "sheet.flat_pattern", json!({}));
        assert_eq!(f["bends"].as_array().map(Vec::len), Some(1), "{f}");
        let circles = flat_circles(&mut s);
        assert!(circles.len() == 1 && (1.55..1.7).contains(&circles[0]), "{circles:?}");
    }

    /// The faces of the first body that are planes, by name, each with its point rounded to 0.1 mm.
    fn plane_names(s: &mut Session) -> Vec<(String, [i64; 3])> {
        let body = s.model.state().bodies.first().map(|b| b.name.clone()).unwrap_or_default();
        let faces = run(s, "model.faces", json!({"body": body}))["faces"].as_array().cloned().unwrap_or_default();
        let mut named: Vec<(String, [i64; 3])> = faces
            .iter()
            .filter(|f| f["surface_type"] == "plane")
            .map(|f| {
                let c = |i: usize| (f["centroid"][i].as_f64().unwrap_or(f64::NAN) * 10.0).round() as i64;
                // The feature that made the sheet is numbered after the thread's, where there is one.
                let name = f["name"].as_str().unwrap_or("");
                let name = match name.split_once(':') {
                    Some((tag, rest)) if tag != "F1" => format!("Sheet:{rest}"),
                    _ => name.to_string(),
                };
                (name, [c(0), c(1), c(2)])
            })
            .collect();
        named.sort();
        named
    }

    /// The sheet's faces are named from the design body's faces they were, as a plain-hole plate's
    /// are: the plain body read in the threaded plate's place is not the design body.
    #[test]
    fn a_threaded_plates_sheet_names_its_faces_from_the_plates_faces() {
        let mut threaded = Session::default();
        rule(&mut threaded, T);
        threaded_plate(&mut threaded);
        run(&mut threaded, "sheet.recognize", json!({"body": "Plate"}));
        let mut plain = Session::default();
        rule(&mut plain, T);
        run(&mut plain, "solid.box", json!({"length": 60, "width": 25, "height": T, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut plain, "solid.hole", json!({"position": [30, 12.5, T], "diameter": 3.3}));
        run(&mut plain, "sheet.recognize", json!({"body": "Plate"}));
        let (a, b) = (plane_names(&mut threaded), plane_names(&mut plain));
        assert!(a.len() == 6 && a == b, "{a:?} vs {b:?}");
    }

    /// A flange on the converted plate's end edge, picked by its name, follows the plate when it is
    /// made longer, as on a plain-hole plate. A modelled M4 thread sets its hole to the basic minor
    /// diameter before cutting the groove (ISO 68-1: D1 = D - 2 * (5/8) H, H = (sqrt 3 / 2) P), so
    /// the sheet reads the threaded plate's hole at D1 = 3.2422 mm, not the 3.3 mm drill: the plain
    /// plate it is held to is drilled at D1.
    #[test]
    fn a_flange_on_a_threaded_plates_sheet_follows_a_parameter_change() {
        let d1 = 4.0 - 1.25 * 3f64.sqrt() / 2.0 * 0.7;
        let flow = |threaded: bool| {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "L", "expression": "60 mm"}));
            rule(&mut s, T);
            run(&mut s, "solid.box", json!({"length": "L", "width": 25, "height": T, "corner": [0, 0, 0], "body_name": "Plate"}));
            run(&mut s, "solid.hole", json!({"position": [30, 12.5, T], "diameter": if threaded { 3.3 } else { d1 }}));
            if threaded {
                run(&mut s, "solid.thread", json!({"face": [31.65, 12.5, 1.5], "designation": "M4", "modeled": true}));
            }
            run(&mut s, "sheet.recognize", json!({"body": "Plate"}));
            run(&mut s, "sheet.flange", json!({"edges": [[60, 12.5, T]], "height": 10, "angle": 90}));
            let flanged = volume(&mut s);
            run(&mut s, "parameters.change", json!({"name": "L", "expression": "70 mm"}));
            let errors: Vec<_> = s.model.results.iter().filter(|x| x.error.is_some()).map(|x| (x.name.clone(), x.error.clone())).collect();
            assert!(errors.is_empty(), "{threaded}: {errors:?}");
            (flanged, volume(&mut s), plane_names(&mut s).len())
        };
        let (threaded, plain) = (flow(true), flow(false));
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6 * b;
        assert!(near(threaded.0, plain.0) && near(threaded.1, plain.1) && threaded.2 == plain.2, "{threaded:?} vs {plain:?}");
        assert!(threaded.1 > threaded.0 + 500.0, "{threaded:?}");
    }

    /// Bodies whose free-form faces are no thread through a plate are read as they are.
    #[test]
    fn only_a_thread_through_a_plate_is_made_plain() {
        let plain_of = |s: &Session, name: &str| {
            let body = s.model.state().bodies.iter().find(|b| b.name == name).map(|b| b.body.clone()).unwrap();
            solidcraft_doc::plain_threaded_holes(&body).is_some()
        };
        let mut s = Session::default();
        threaded_plate(&mut s);
        assert!(plain_of(&s, "Plate"));

        // A cut-out whose wall is a spline and an arc about one centre.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 25, "height": T, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [30, 8.5], "end": [30, 16.5], "through": [34, 12.5]}));
        run(&mut s, "sketch.spline.fit_point", json!({"points": [[30, 16.5], [27, 15.5], [26, 12.5], [27.5, 9.5], [30, 8.5]]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 10, "operation": "cut", "direction": "symmetric"}));
        assert!(!plain_of(&s, "Plate"), "spline and arc cut-out");

        // A flat-bottomed blind hole, threaded.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 25, "height": 6, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"base": [30, 12.5, 2], "radius": 1.65, "height": 5, "operation": "cut", "targets": ["Plate"]}));
        run(&mut s, "solid.thread", json!({"face": [31.65, 12.5, 4], "designation": "M4", "modeled": true}));
        assert!(!plain_of(&s, "Plate"), "blind hole");

        // A tube threaded outside.
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 5, "height": T, "operation": "new", "body_name": "Tube"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": 3, "height": 5, "operation": "cut", "targets": ["Tube"]}));
        run(&mut s, "solid.thread", json!({"face": [5, 0, 1.5], "designation": "M10", "modeled": true}));
        assert!(!plain_of(&s, "Tube"), "threaded tube");

        // A pin threaded outside, standing on a plate.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 25, "height": T, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.cylinder", json!({"base": [30, 12.5, T], "radius": 4, "height": 10, "operation": "join", "targets": ["Plate"]}));
        run(&mut s, "solid.thread", json!({"face": [34, 12.5, 8], "designation": "M8", "modeled": true}));
        assert!(!plain_of(&s, "Plate"), "threaded pin");

        // A spline outline with a short arc about a centre inside it (a rounded corner): its wall
        // winds round that centre, but is square to the plate.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 25, "height": T, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Cut"}));
        run(&mut s, "sketch.arc.three_point", json!({"start": [32.819, 11.474], "end": [32.819, 13.526], "through": [33, 12.5]}));
        run(
            &mut s,
            "sketch.spline.fit_point",
            json!({"points": [[32.819, 13.526], [31, 15], [28, 15.5], [26.5, 12.5], [28, 9.5], [31, 10], [32.819, 11.474]]}),
        );
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 10, "operation": "cut", "direction": "symmetric"}));
        assert!(!plain_of(&s, "Plate"), "spline cut-out with a short arc");
        // The same with its top edge deburred: the chamfer along the spline leans, its wall does not.
        run(&mut s, "solid.chamfer", json!({"edges": [[26.5, 12.5, T], [33, 12.5, T]], "distance": 0.3, "body": "Plate"}));
        assert!(!plain_of(&s, "Plate"), "deburred spline cut-out with a short arc");

        // A tapped hole with its mouth chamfered: the chamfer is no part of the thread, and a plain
        // hole would drop it, so the hole is left as it is.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 25, "height": T, "corner": [0, 0, 0], "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [30, 12.5, T], "diameter": 3.3}));
        run(&mut s, "solid.chamfer", json!({"edges": [[31.65, 12.5, T]], "distance": 0.5, "body": "Plate"}));
        run(&mut s, "solid.thread", json!({"face": [31.65, 12.5, 1.5], "designation": "M4", "modeled": true}));
        assert!(!plain_of(&s, "Plate"), "chamfered tapped hole");

        // A thin tube threaded outside.
        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, 0], "radius": 5, "height": T, "operation": "new", "body_name": "Tube"}));
        run(&mut s, "solid.cylinder", json!({"base": [0, 0, -1], "radius": 4, "height": 5, "operation": "cut", "targets": ["Tube"]}));
        run(&mut s, "solid.thread", json!({"face": [5, 0, 1.5], "designation": "M10", "modeled": true}));
        assert!(!plain_of(&s, "Tube"), "thin threaded tube");
    }
}

/// A converted sheet's panels are keyed by the model's names for the faces they were, never by
/// the faces' places in the body (#7990): Convert's panel from the top of the box `F1` is
/// `F3/F1:+z` with the hole `F2` drilled through the box before it, and still `F3/F1:+z` with the
/// hole suppressed, which gives the box other faces.
#[test]
fn a_converted_sheets_panel_keeps_its_key_when_the_body_before_changes_its_faces() {
    let mut s = Session::default();
    rule(&mut s, "T", 2.0, 0.44, 2.0, 0.5);
    run(&mut s, "solid.box", json!({"length": 100, "width": 60, "height": 2, "body_name": "Plate"}));
    run(&mut s, "solid.hole", json!({"position": [50, 30, 2], "diameter": 4, "name": "Drill"}));
    run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [20, 20, 2], "name": "Convert"}));
    let keys = |s: &Session| -> Vec<String> {
        s.model.state().surface_sheets.iter().flat_map(|sk| sk.sheet.panels.iter().map(|p| p.name.clone())).collect()
    };
    assert_eq!(keys(&s), ["F3/F1:+z"]);
    run(&mut s, "timeline.suppress", json!({"feature": "Drill", "suppressed": true}));
    assert_eq!(keys(&s), ["F3/F1:+z"]);
}

/// `sheet-converted-rips-0.69.1.sc`, saved by 0.69.1: a box 60 x 40 x 20 converted from its bottom
/// face with a bend along each of its four edges, and a flange on the front wall's top edge.
/// 0.69.1 kept the edge of the box that each corner's rip parts in a list beside the joints.
/// Opened, as saved and with its results at this build's numbers (where only the salt rebuilds
/// it), each of the four rips keeps its own edge of the box, the one between the two faces its
/// panels are of, the body stays 8965.003 mm³, and nothing is said.
#[test]
fn a_converted_tray_saved_by_0_69_1_keeps_each_edge_on_the_rip_that_parts_it() {
    use solidcraft_feature_sheet_metal::JointKind;
    use std::collections::BTreeSet;
    // The box's faces by their places in it, as the design makes it.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 20}));
    let faces: Vec<String> = s.model.state().bodies.iter().flat_map(|b| solidcraft_doc::naming::face_names(b).to_vec()).collect();
    assert_eq!(faces.len(), 6, "{faces:?}");
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-converted-rips-0.69.1.sc");
    let dir = tempfile::tempdir().unwrap();
    for file in [path.clone(), crate::tests::retagged(&path, dir.path())] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently") && !said.contains("attach"), "{file:?}: {said:?}");
        // Each rip's edge of the box, with that edge's two faces and the faces its two panels are of.
        let mut own = BTreeSet::new();
        let mut rips = 0;
        for sk in &s.model.state().surface_sheets {
            for j in &sk.sheet.joints {
                let JointKind::Rip(rip) = &j.kind else { continue };
                rips += 1;
                let Some(source) = rip.source else { panic!("{file:?}: a rip has no edge of the box") };
                own.insert(source.edge);
                let faces: BTreeSet<String> = source.faces.iter().filter_map(|&f| faces.get(f).map(|n| format!("F2/{n}"))).collect();
                let panels: BTreeSet<String> =
                    [j.a.panel, j.b.panel].iter().filter_map(|&p| sk.sheet.panels.get(p).map(|p| p.name.clone())).collect();
                assert_eq!((faces.len(), &faces), (2, &panels), "{file:?}: the box's edge {}", source.edge);
            }
        }
        assert_eq!((rips, own.len()), (4, 4), "{file:?}: {own:?}");
        assert!((volume(&mut s) - 8965.003).abs() < 0.01, "{file:?}: {}", volume(&mut s));
    }
}

/// `sheet-converted-keys-0.66.0.sc`, saved by 0.66.0: the box `F1` converted by `F2` from its top
/// face, the flange `F3` on its front edge, and a hole cut from a sketch on the sheet's top face.
/// 0.66.0 keyed the converted panel by the face's place in the box (`F2/face0`). Opened, as saved
/// and with its results at this build's numbers (where only the salt rebuilds it), the sheet
/// rebuilds with the key the face's name gives (`F2/F1:+z`), and the flange's panel is keyed on
/// it. The model names the sheet's faces, and not from its keys, so the sketch stays on its face,
/// the hole where it was and the body the same, 15285.929 mm³, and nothing is said.
#[test]
fn a_converted_sheet_saved_by_0_66_0_rebuilds_with_its_panels_keyed_by_face_name() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/sheet-converted-keys-0.66.0.sc");
    let dir = tempfile::tempdir().unwrap();
    for file in [path.clone(), crate::tests::retagged(&path, dir.path())] {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": file.to_string_lossy()}));
        let said = s.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently") && !said.contains("attach"), "{file:?}: {said:?}");
        let keys: Vec<String> = s.model.state().surface_sheets.iter().flat_map(|sk| sk.sheet.panels.iter().map(|p| p.name.clone())).collect();
        assert_eq!(keys.first().map(String::as_str), Some("F2/F1:+z"), "{file:?}: {keys:?}");
        assert!(keys.len() == 2 && keys.iter().skip(1).all(|k| k.starts_with("F3/F2/F1:+z/")), "{file:?}: {keys:?}");
        assert!((volume(&mut s) - 15285.929).abs() < 0.01, "{file:?}: {}", volume(&mut s));
    }
}

/// #12378: a hole through a sheet kept as its panels is measured on the sheet before it goes into
/// a panel's outline: 4 mm wide, 3 mm from the sheet's end, it leaves 1 mm.
#[test]
fn a_hole_near_a_sheets_end_says_what_wall_it_leaves() {
    let mut s = Session::default();
    rule(&mut s, "Test", 2.0, 0.5, 3.0, 0.5);
    chamfered_channel(&mut s);
    run(&mut s, "sheet.convert", json!({"body": "Channel", "face": [20, 0, 80], "bends": [[0, 4, 50], [4, 0, 50], [36, 0, 50], [40, 4, 50]]}));
    assert!(!s.model.state().surface_sheets.is_empty());
    for (z, thin) in [(97.0, true), (50.0, false)] {
        let made = run(&mut s, "solid.hole", json!({"position": [20, 0, z], "diameter": 4, "min_wall": 2}));
        let id = made["feature"].as_u64().unwrap();
        let said = s.model.result(id).unwrap().warning.clone().unwrap_or_default();
        assert_eq!(said.contains("the wall beside the hole is 1 mm, and 2 mm was asked for"), thin, "z {z}: {said:?}");
    }
}

/// #42603: a solid plate that comes out thinner or thicker than it was says so.
#[test]
fn converting_a_plate_of_another_thickness_than_the_rule_says_so() {
    for (height, told) in [(3.0, true), (2.5, false)] {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": height, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
        let out = run(&mut s, "sheet.convert", json!({"body": "Plate", "face": [30, 20, height]}));
        assert_eq!(out.to_string().contains("the body is 3.000 mm thick: the sheet is the rule's 2.500 mm"), told, "{height}: {out}");
        assert_eq!(out.to_string().contains("mm thick"), told, "{height}: {out}");
    }
}

/// #42684: builds up to 0.51.2 named the rims of a converted sheet's walls by where each lies to its
/// bend (`F3:far:<wall>`, `F3:end0:<wall>`); later builds name each by the edge of the body it was.
/// `converted-sheet-rims-0.51.2.json` has the designs 0.51.2 saved of one tray (100 mm long) with a
/// flange, a hem, a fillet, a sketch or a projection on such a rim, or on what was made there, also
/// where a wall has a slanted rim or a notch, and the volume 0.51.2 gives each, as saved and made 20
/// mm longer. Each opens as it was: nothing fails, every projected point is where it was saved and
/// the volumes are the same, and so once more after this build has saved it.
/// Beside a notch, other faces tell the pieces of the longer part's rim apart than as it was saved.
#[test]
fn designs_saved_by_0_51_2_find_the_rims_of_their_converted_sheets() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("../tests/fixtures/converted-sheet-rims-0.51.2.json")).unwrap();
    assert_eq!(cases.len(), 29);
    let failed = |s: &Session| s.model.results.iter().filter_map(|r| r.error.clone()).collect::<Vec<_>>();
    let mut wrong = Vec::new();
    for case in &cases {
        let name = case["case"].as_str().unwrap();
        let mut json = case["design"].to_string();
        for opened in ["as 0.51.2 saved it", "saved again"] {
            let mut s = Session::new(solidcraft_doc::Document::from_json(&json).unwrap());
            if !failed(&s).is_empty() {
                wrong.push(format!("{name}, {opened}: {:?}", failed(&s)));
                continue;
            }
            let (got, want) = (volume(&mut s), case["volume"].as_f64().unwrap());
            if (got - want).abs() > 1e-3 {
                wrong.push(format!("{name}, {opened}: {got} mm3, not {want}"));
            }
            let state = s.model.state();
            for saved in case["design"]["features"].as_array().unwrap().iter().filter(|f| f["type"] == "sketch") {
                let sketch = serde_json::to_value(&state.sketch(saved["id"].as_u64().unwrap()).unwrap().sketch).unwrap();
                let points = |sketch: &Value| -> Vec<(String, [f64; 2])> {
                    let list = sketch["points"].as_array().cloned().unwrap_or_default();
                    list.iter().map(|p| (p["id"].to_string(), [0, 1].map(|k| p["pos"][k].as_f64().unwrap()))).collect()
                };
                let (was, now) = (points(&saved["sketch"]), points(&sketch));
                let same = was.len() == now.len()
                    && was.iter().zip(&now).all(|((a, p), (b, q))| a == b && (p[0] - q[0]).abs() < 1e-6 && (p[1] - q[1]).abs() < 1e-6);
                if !same || sketch["links"].as_array().is_some_and(|l| l.iter().any(|l| l["lost"] == true)) {
                    wrong.push(format!("{name}, {opened}: {was:?} is now {now:?}, {}", sketch["links"]));
                }
            }
            json = s.doc.to_json();
            let Some(want) = case["longer"].as_f64() else { continue };
            run(&mut s, "timeline.edit", json!({"feature": 1, "set": {"length": "120"}}));
            let got = volume(&mut s);
            let lost = s.model.state().sketches.iter().any(|k| k.sketch.links.iter().any(|l| l.lost));
            if lost || !failed(&s).is_empty() || (got - want).abs() > 1e-3 {
                wrong.push(format!("{name}, {opened}, 20 mm longer: {got} mm3, not {want}: {:?}", failed(&s)));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// #42684: a hem 0.51.2 saved on the left piece of a notched rim of a 120 mm tray, by the name it
/// gave that piece there (`F3:far:F1:-y`). Where an edit leaves that name on one piece and the point
/// it was picked at on the other, nothing says which is meant: the hem asks for its edge again, and
/// does not move to the other piece.
#[test]
fn a_hem_beside_a_notch_asks_when_its_name_and_its_point_are_on_different_pieces() {
    let cases: Vec<Value> = serde_json::from_str(include_str!("../tests/fixtures/converted-sheet-rims-0.51.2.json")).unwrap();
    let case = cases.iter().find(|c| c["case"] == "hem beside a notch").unwrap();
    let (piece, plain) = ("F1:-y|F3:far:F1:-y#[F3:end0:F1:-y]", "F1:-y|F3:far:F1:-y");
    let saved = case["design"].to_string();
    assert!(saved.contains(piece));
    let mut design: Value = serde_json::from_str(&saved.replace(piece, plain)).unwrap();
    design["features"][0]["length"] = json!("120");
    // The errors and volume with the tray and the notch starting at these x, the tray so long.
    let at = |tray: f64, notch: f64, length: &str| {
        let mut design = design.clone();
        design["features"][0]["corner"][0] = json!(tray);
        design["features"][0]["length"] = json!(length);
        design["features"][3]["corner"][0] = json!(notch);
        let moved = |face: &mut Value| face[0] = json!(face[0].as_f64().unwrap() + tray);
        design["features"][1]["faces"].as_array_mut().unwrap().iter_mut().for_each(moved);
        moved(&mut design["features"][2]["face"]);
        let open = |design: &Value| Session::new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap());
        let mut s = open(&design);
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        // The rim's face, by its name and a point on the left piece as it was saved, before the hem.
        assert_eq!(design["features"].as_array_mut().unwrap().pop().unwrap()["type"], "sheet_hem");
        let saved_at = cad_values::Vec3::new(20.0, 0.5, 30.0);
        let rim = solidcraft_doc::naming::locate_face(&open(&design).model.state(), "F3:far:F1:-y", saved_at);
        (errors, volume(&mut s), rim.map(|hit| hit.point.x))
    };
    let (errors, got, rim) = at(0.0, 40.0, "120");
    assert!(errors.is_empty() && (got - case["longer"].as_f64().unwrap()).abs() < 1e-3, "{got} mm3, {errors:?}");
    assert!(rim.is_some_and(|x| (x - 20.0).abs() < 1e-6), "{rim:?}");
    // The notch past the bend's middle, so that the name is the right piece's; and all of it moved by
    // 40 mm, so that the point is on the right piece.
    for (tray, notch, length) in [(0.0, 40.0, "70"), (-40.0, 0.0, "120")] {
        let (errors, _, rim) = at(tray, notch, length);
        assert!(errors.len() == 1 && errors[0].contains("F3:far:F1:-y"), "{tray}, {length}: {errors:?}");
        assert!(rim.is_none(), "{tray}, {length}: {rim:?}");
    }
}
