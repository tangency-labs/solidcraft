//! Steps on thickened lofts that 0.69.0 builds: a round on a rim, and Offset Surface on one face
//! of a loft that was split along its sides, in designs saved by 0.69.0 (#36577). And a thicken of
//! stitched sheets that 0.70.0 built short of a wall (#37023).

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
#[test]
fn an_offset_of_a_split_thickened_lofts_face_saved_by_0_69_0_rebuilds() {
    let change = ("lift", "1 mm", 12078.467029799018);
    rebuilds("thickened-loft-offset-surface-0.69.0.sc", "Body3", "area_mm2", 1, 11944.781999369694, change);
}

/// Three 40 × 20 sheets on one edge, 120° apart, stitched and thickened by 1 half each way. 0.70.0
/// saved two walls of the three, 2 · 40·1·20 = 1600. The three walls are 2400 less what each pair
/// shares at the edge, an area of (1/2)²/√3 over the height 20: 2400 − 5√3. Opened, the body is
/// shown as saved, the rebuild says it came out differently and keeps it, and Undo shows all
/// three walls.
#[test]
fn a_thicken_of_three_sheets_saved_by_0_70_0_opens_as_saved_and_undo_shows_every_wall() {
    let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
    let mut opened = open("thicken-three-sheets-0.70.0.sc");
    let saved = volume(&mut opened);
    assert!(rel(saved, 1600.0) < 1e-9, "{saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Undo"), "{said}");
    let kept = volume(&mut opened);
    assert!(rel(kept, 1600.0) < 1e-9, "{kept}");
    run(&mut opened, "edit.undo", json!({}));
    let now = volume(&mut opened);
    assert!(rel(now, 2400.0 - 5.0 * 3f64.sqrt()) < 1e-9, "{now}");
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
