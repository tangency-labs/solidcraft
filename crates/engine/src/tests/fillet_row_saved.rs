use super::*;

/// The design `name` of the fixtures, opened. The open must find nothing that came out differently.
fn opened(name: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(name);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    let reply = run(&mut s, "doc.open", json!({"path": path}));
    assert!(reply["warnings"].is_null(), "{reply}");
    assert_eq!(s.settle_recheck(true), Vec::<String>::new());
    s
}

fn plate(s: &mut Session) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!((m["body_count"].as_u64(), m["bodies"][0]["name"].as_str()), (Some(1), Some("Plate")), "{m}");
    m["bodies"][0]["volume_mm3"].as_f64().unwrap()
}

/// The 100 x 60 x 5 plate as drawn with one corner of radius `r`.
fn drawn(r: f64) -> f64 {
    5.0 * (6000.0 - r * r * (1.0 - std::f64::consts::PI / 4.0))
}

/// Two designs saved by SolidCraft 0.72.1 (`solidcraft-cli run --save`), both an undimensioned
/// 100 x 60 x 5 plate with one corner of radius R: 10 mm in the row Default, 6 mm in the row Small
/// (#33363). 0.72.1 tilted the plate's free lines whenever it changed to another row.
///
/// `fillet-row-shown` was saved with Small shown. A row's solve is written into the design when it is
/// switched to, so the file has the tilted lines themselves: the plate opens as it was saved, a
/// rebuild gives the same plate, and there is no difference to report.
#[test]
fn a_fillet_row_0_72_1_saved_with_tilted_lines_opens_and_rebuilds_as_saved() {
    let saved = 28_735.185_186_859;
    let mut s = opened("fillet-row-shown-0.72.1.sc");
    let shown = plate(&mut s);
    assert!((shown - saved).abs() < 1e-3, "opened: {shown}");
    run(&mut s, "timeline.compute_all", json!({}));
    let rebuilt = plate(&mut s);
    assert!((rebuilt - saved).abs() < 1e-3, "rebuilt: {rebuilt}");
}

/// `fillet-row-not-shown` was saved with Default shown, Small never built. It opens as it was saved,
/// and Small, which 0.72.1 would have tilted, is the plate drawn at 6 mm when it is switched to.
#[test]
fn a_fillet_row_0_72_1_never_showed_has_straight_lines_when_it_is_switched_to() {
    let mut s = opened("fillet-row-not-shown-0.72.1.sc");
    let shown = plate(&mut s);
    assert!((shown - drawn(10.0)).abs() < 1e-3, "opened: {shown}");
    for (row, r) in [("Small", 6.0), ("Default", 10.0)] {
        run(&mut s, "config.activate", json!({"row": row}));
        let built = plate(&mut s);
        assert!((built - drawn(r)).abs() < 1e-3, "{row}: {built}, drawn {}", drawn(r));
    }
}
