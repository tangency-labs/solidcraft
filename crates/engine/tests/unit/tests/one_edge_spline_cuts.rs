//! Steps on a cut along a sketch spline, which leaves one edge (#37612) where it left one for each
//! piece of the spline (#38786).
use super::*;

/// The three designs of the issue: two chamfers of 0.4 round a plate cut along a closed spline, and
/// a sheet extended by 1.5 at an open one.
fn designs() -> Vec<Vec<Value>> {
    serde_json::from_str(include_str!("../../../src/tests/fixtures/one-edge-spline-cuts.json")).expect("the designs")
}

/// `check` on the bodies as a design that certifies its geometry builds them, and as one that does
/// not, the default in the app.
fn both_ways(check: impl Fn()) {
    check();
    solidcraft_kernel::rigor::following_designs(&check);
}

/// The body `name` after the commands, as `inspect.measure` gives it.
fn made(commands: &[Value], name: &str) -> Value {
    let mut s = crate::session();
    for c in commands {
        run(&mut s, c["command"].as_str().expect("a command"), c["params"].clone());
    }
    let bodies = run(&mut s, "inspect.measure", json!({}));
    bodies["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == name).expect("the body").clone()
}

/// The plate has the cut's area times its thickness. The chamfer takes, at each depth `z` under 0.4,
/// the strip between the cut and its parallel curve `0.4 - z` inside the plate. Both worked out from
/// the periodic spline through the sketch's points: 1370.5527 less 7.2951, and 7428.2494 less 7.9125.
#[test]
fn a_chamfer_round_a_one_edge_spline_cut_is_built() {
    both_ways(|| {
        for (commands, volume) in designs().iter().zip([1363.2576, 7420.3368]) {
            let plate = made(commands, "P");
            let got = plate["volume_mm3"].as_f64().expect("a volume");
            assert!((got - volume).abs() < 1e-3, "{got}, not {volume}");
        }
    });
}

/// A chamfer of 0.6 along an open cut whose knots are at its dips. A ray from inside the plate, along
/// the cut, dips out and in again beside such a knot, and the chamfer must not take the plate for cut
/// in two there. The volume is worked out as above, from the natural spline through the points.
#[test]
fn a_chamfer_along_a_cut_that_dips_beside_a_knot_is_built() {
    let commands: Vec<Value> = serde_json::from_str(include_str!("../../../src/tests/fixtures/one-edge-spline-cut-dip.json")).expect("the design");
    both_ways(|| {
        let plate = made(&commands, "P");
        let got = plate["volume_mm3"].as_f64().expect("a volume");
        assert!((got - 8670.9453).abs() < 1e-3, "{got}");
    });
}

/// The cut moves 1.5 out along its normals and, where it then ends short of the sheet's side, runs
/// on straight to it. The area under that line, from the natural spline through the sketch's
/// points, is 1541.1067.
#[test]
fn a_sheet_is_extended_at_a_one_edge_spline_cut() {
    both_ways(|| {
        let sheet = made(designs().last().expect("the sheet"), "B");
        let got = sheet["area_mm2"].as_f64().expect("an area");
        assert!((got - 1541.1067).abs() < 1e-3, "{got}");
        assert_eq!(sheet["faces"], 1);
    });
}

/// Two of the issue's designs saved by 0.70.0, whose spline cuts left one edge for each piece of the
/// spline: the chamfered plate and the extended sheet, on
/// which only the picked piece moved out. They open and are built again as they were
/// saved, with nothing to say.
#[test]
fn designs_with_spline_cuts_saved_by_0_70_0_open_unchanged() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures");
    for (file, name, what, saved) in [
        ("one-edge-spline-cut-chamfer-0.70.0.sc", "P", "volume_mm3", 7420.3368),
        ("one-edge-spline-cut-extend-0.70.0.sc", "B", "area_mm2", 1459.4751),
    ] {
        both_ways(|| {
            let mut s = crate::session();
            s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
            run(&mut s, "doc.open", json!({"path": fixtures.join(file)}));
            let read = |s: &mut Session| {
                let bodies = run(s, "inspect.measure", json!({}));
                let body = bodies["bodies"].as_array().into_iter().flatten().find(|b| b["name"] == name).expect("the body").clone();
                (body[what].as_f64().expect("a size"), body["faces"].clone())
            };
            let opened = read(&mut s);
            assert!((opened.0 - saved).abs() < 1e-3, "{file}: {opened:?}");
            let said = s.settle_recheck(true).join(" ");
            assert!(!said.contains("came out differently"), "{file}: {said}");
            let again = read(&mut s);
            // The two bodies' edges were fitted by different versions: 2e-8 of the size apart is the same body.
            assert!((again.0 - opened.0).abs() < 2e-8 * opened.0 && again.1 == opened.1, "{file}: {again:?}, saved {opened:?}");
        });
    }
}

/// A plate cut along a closed spline and chamfered by 0.933, saved by 0.73.0, whose cuts leave one
/// edge and whose chamfer there is 0.013 mm³ too large. It opens as it was saved and says that the
/// plate came out differently; Undo shows the plate as it is built now, and Redo the saved one.
///
/// Worked out as above, from the periodic spline through the sketch's points: the cut's area
/// 592.731021 times 3.07, less L c²/2 - π c³/3 for its length L = 90.757610 and c = 0.933, the strips
/// L d - π d² between the cut and its parallel curves added up over d from 0 to c.
#[test]
fn a_chamfer_round_a_spline_cut_saved_by_0_73_0_stays_as_saved_until_undo() {
    const SAVED: f64 = 1_781.046_381;
    const EXACT: f64 = 1_781.032_981;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/one-edge-spline-cut-chamfer-0.73.0.sc");
    both_ways(|| {
        let mut s = crate::session();
        s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut s, "doc.open", json!({"path": path}));
        let holds = |s: &mut Session, volume: f64, when: &str| {
            let bodies = run(s, "inspect.measure", json!({}));
            let plates: Vec<&Value> = bodies["bodies"].as_array().into_iter().flatten().filter(|b| b["name"] == "P").collect();
            assert_eq!(plates.len(), 1, "{when}: {bodies}");
            let got = plates[0]["volume_mm3"].as_f64().expect("a volume");
            assert!((got - volume).abs() < 1e-4, "{when}: {got}, not {volume}");
        };
        holds(&mut s, SAVED, "opened");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("P came out differently") && said.contains("The body as it was saved is kept"), "{said}");
        holds(&mut s, SAVED, "rebuilt");
        run(&mut s, "edit.undo", json!({}));
        holds(&mut s, EXACT, "undone");
        run(&mut s, "edit.redo", json!({}));
        holds(&mut s, SAVED, "redone");
    });
}
