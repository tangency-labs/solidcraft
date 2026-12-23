//! Steps on thickened lofts that 0.69.0 builds: a round on a rim, and Offset Surface on one face
//! of a loft that was split along its sides, in designs saved by 0.69.0 (#36577).

use super::*;

/// The last body, by name: its volume (a solid's) or its area (a sheet's), and its faces. Edges
/// fitted on a spline face lie within 1e-5 to 5e-5 mm of it, by the build that fitted them, so
/// an area of 12000 mm² with 450 mm of edges may differ by 0.02 mm², 2e-6 of it.
#[track_caller]
fn last_body(s: &mut Session, name: &str, size: &str, want: f64, faces: u64) {
    let m = run(s, "inspect.measure", json!({}));
    let body = m["bodies"].as_array().unwrap().last().unwrap();
    assert_eq!((body["name"].as_str(), body["faces"].as_u64()), (Some(name), Some(faces)), "{m}");
    let got = body[size].as_f64().unwrap();
    assert!(rel(got, want) < 2e-6, "{name}: {got} against {want}");
}

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    opened
}

/// Opened, the design is rebuilt as 0.69.0 made it with nothing said; its parameter changed, the
/// step builds again to what 0.69.0 makes of that value.
#[track_caller]
fn rebuilds(file: &str, name: &str, size: &str, faces: u64, saved: f64, change: (&str, &str, f64)) {
    let mut s = open(file);
    last_body(&mut s, name, size, saved, faces);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    last_body(&mut s, name, size, saved, faces);
    let (parameter, value, want) = change;
    run(&mut s, "parameters.change", json!({"name": parameter, "expression": value}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    last_body(&mut s, name, size, want, faces);
}

/// A 0.4 mm round on a long rim of a 3.2 mm thick loft: its rail ends on the edge of the loft's
/// end wall. The volumes are 0.69.0's; from 0.4 to 0.5 mm the round takes `(1 - pi/4) r²` more off
/// each mm of a rim about 123 mm long, 2.38 mm³.
#[test]
fn a_round_on_a_thickened_lofts_rim_saved_by_0_69_0_rebuilds() {
    let change = ("rim", "0.5 mm", 49786.719274029);
    rebuilds("thickened-loft-rim-round-0.69.0.sc", "Body2", "volume_mm3", 7, 49789.10063642904, change);
}

/// One outer face of a tube, split along its sides and thickened 3.2 mm, copied out 0.7 mm: the
/// face's trim along its surface's side passes the surface's corner 2e-9 outside it. The areas are
/// 0.69.0's.
///
/// 0.69.0 started the loft's closed sections 0, 0.017 and 0.010 of the way along their splines. Each
/// now starts where its spline does (#33254), so the design says its bodies came out differently,
/// and Undo shows what 0.69.0 makes of it with a connector through the splines' starts. With one
/// through its own starts, the steps build again to what it saved.
#[test]
fn an_offset_of_a_split_thickened_lofts_face_saved_by_0_69_0_rebuilds() {
    let mut s = open("thickened-loft-offset-surface-0.69.0.sc");
    let area = |s: &mut Session, want: f64| last_body(s, "Body3", "area_mm2", want, 1);
    area(&mut s, 11944.781999369694);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Body3 came out differently"), "{said}");
    area(&mut s, 11944.781999369694);
    run(&mut s, "edit.undo", json!({}));
    let its_own = json!([[{"curve": "s1", "at": 0.0}, {"curve": "s1", "at": 0.0169978550225195}, {"curve": "s1", "at": 0.010044515667283347}]]);
    for (connectors, saved, lifted) in [(json!([]), 12208.036454218109, 12346.897905593427), (its_own, 11944.781999369694, 12078.467029799018)] {
        let params = json!({"sections": [{"sketch": "Sketch1"}, {"sketch": "Sketch2"}, {"sketch": "Sketch3"}], "connectors": connectors, "name": "SurfaceLoft1", "body_name": "Body1"});
        run(&mut s, "timeline.redefine", json!({"feature": "SurfaceLoft1", "command": "surface.loft", "params": params}));
        for (lift, want) in [("0.7 mm", saved), ("1 mm", lifted)] {
            run(&mut s, "parameters.change", json!({"name": "lift", "expression": lift}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
            area(&mut s, want);
        }
    }
}
