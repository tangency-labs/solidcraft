//! A thickened patch over a slot with a curved top, saved by 0.69.0 (the right wall) and by 0.70.0
//! (a wall of 6.03 mm³ whose round ends ran the wrong way round their circles) (#38395).

use super::*;

/// The patch's area A = 91.8724 mm², and its wall 0.1 mm thick. By Steiner's formula the walls to
/// the two sides of a sheet are `A t ± t² ∫H`, whose mean is `A t` = 9.18724 mm³ (the next term,
/// `t³/3 ∫K`, is nothing on a sheet bent one way). The patch bends with a cylinder of radius
/// 20.5 mm, so |H| is about 1/41 at most and either wall lies within 0.1/41, 0.25 %, of the mean.
const MEAN: f64 = 9.18724;
/// The wall to this side, as 0.69.0 made it: 0.14 % over the mean.
const RIGHT: f64 = 9.199836;
/// The wall 0.70.0 made of it.
const WRONG: f64 = 6.034560;

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    opened
}

fn wall(s: &mut Session) -> f64 {
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let m = run(s, "inspect.measure", json!({}));
    let wall = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Wall").unwrap();
    assert_eq!(wall["faces"], 6, "{m}");
    wall["volume_mm3"].as_f64().unwrap()
}

#[track_caller]
fn is(got: f64, want: f64) {
    assert!(rel(got, want) < 1e-6, "{got} against {want}");
}

/// The design 0.69.0 saved opens as it was, with nothing said.
#[test]
fn a_thickened_slot_cover_saved_by_0_69_0_rebuilds() {
    assert!(rel(RIGHT, MEAN) < 0.1 / 41.0);
    let mut s = open("thickened-slot-cover-0.69.0.sc");
    is(wall(&mut s), RIGHT);
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "{said:?}");
    is(wall(&mut s), RIGHT);
}

/// The design 0.70.0 saved keeps its wall when it is opened and says that it comes out differently
/// now; rebuilt, it has the right wall.
#[test]
fn a_thickened_slot_cover_saved_by_0_70_0_says_it_differs_and_rebuilds_right() {
    let mut s = open("thickened-slot-cover-0.70.0.sc");
    is(wall(&mut s), WRONG);
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    is(wall(&mut s), WRONG);
    run(&mut s, "edit.undo", json!({}));
    is(wall(&mut s), RIGHT);
}
