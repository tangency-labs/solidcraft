use super::*;

/// T-spline Surfaces as 0.69.0 and 0.70.0 saved them. A plain sheet's tolerance is a millionth of its
/// corner to corner size, at least 1e-5 mm: 5.8e-4 mm for a sheet of 500 x 300. Later steps reach
/// across gaps within it, so a sheet these releases saved must keep it.
const RELEASES: [&str; 2] = ["0.69.0", "0.70.0"];

fn design(name: &str, release: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/{name}-{release}.sc"))
}

/// The T-spline Surface steps in the file at `path`, as its text holds them.
fn saved_sheets(path: &std::path::Path) -> Vec<Value> {
    let mut container = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let text = std::io::read_to_string(container.by_name("document.json").unwrap()).unwrap();
    let document: Value = serde_json::from_str(&text).unwrap();
    document["features"].as_array().unwrap().iter().filter(|f| f["type"] == "surface_tspline").cloned().collect()
}

/// Every step of the design built.
fn no_step_lost(s: &Session, when: &str) {
    let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| (r.id, e))).collect();
    assert!(errors.is_empty(), "{when}: {errors:?}");
}

/// Opens `name` as each release saved it and holds it to `check`: as opened, after the rebuild
/// beside the window (which must find nothing different), after Compute All, and after a save and
/// a second opening. Its T-spline steps are saved again with the same keys and values.
fn opens_saves_and_rebuilds(name: &str, sheets: usize, check: impl Fn(&mut Session, &str)) {
    let dir = tempfile::tempdir().unwrap();
    for release in RELEASES {
        let path = design(name, release);
        let saved = saved_sheets(&path);
        assert_eq!(saved.len(), sheets, "{release}");
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        assert_eq!(s.model.recomputed, 0, "{release}: shown as saved at once");
        no_step_lost(&s, &format!("{release}, as saved"));
        check(&mut s, &format!("{release}, as saved"));

        let again = dir.path().join(format!("{name}-{release}.sc"));
        run(&mut s, "file.save", json!({"path": again}));
        assert_eq!(saved_sheets(&again), saved, "{release}: the sheets are saved as they were");

        let said = s.settle_recheck(true).join(" ");
        no_step_lost(&s, &format!("{release}, rebuilt: {said}"));
        assert!(!said.contains("came out differently"), "{release}: {said}");
        check(&mut s, &format!("{release}, rebuilt"));
        run(&mut s, "timeline.compute_all", json!({}));
        no_step_lost(&s, &format!("{release}, computed again"));
        check(&mut s, &format!("{release}, computed again"));

        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": again}));
        s.settle_recheck(true);
        no_step_lost(&s, &format!("{release}, saved again and reopened"));
        check(&mut s, &format!("{release}, saved again and reopened"));
    }
}

/// `tspline-sheets-<release>.sc`, saved by `solidcraft-cli run --save`: 4 x 4 grids with the middle
/// control point pulled up, from 8 x 6 mm to 500 x 500 mm.
/// - `Small`: a plain sheet of 8 x 6, under the size where the tolerance changed.
/// - `Split`: 40 x 30, one square split in four.
/// - `Thick`: 60 x 40, thickened by 2 (`Plate`).
/// - `Cut`: 80 x 50, trimmed by a plane.
/// - `Left` and `Right`: 500 x 300 each, side by side, stitched, then thickened by 3 (`Panel`).
/// - `Wide`: 500 x 500, trimmed by a plane, then thickened by 3 (`Slab`).
///
/// The areas and volumes are the ones both releases saved. A sheet keeps its own to rounding. A
/// thickened one is offset to its sheet's tolerance, at most a millionth of the grid's diagonal, so a
/// rebuild may move its volume by the sheet's area times that; its top has a closed form. The middle basis
/// function of a clamped cubic grid of 4 spans is 2/3 at the middle, so a point pulled up `h` lifts
/// the sheet 4/9 `h` there, where it is level, and the top is the thickness above that.
#[test]
fn tspline_sheets_saved_by_0_69_0_and_0_70_0_open_save_and_rebuild_as_saved() {
    // body, area; volume, top and the grid's diagonal of a thickened one (a sheet has no volume);
    // faces, edges
    let want = [
        ("Small", 48.328951620749436, None, 1, 4),
        ("Split", 1197.5717890679773, None, 1, 4),
        ("Thick", 2412.348465433816, None, 1, 4),
        ("Plate", 5225.01067606531, Some((4825.010902832839, 200.0 + 6.0 * 4.0 / 9.0 + 2.0, 72.1)), 6, 12),
        ("Cut", 2518.1833701817263, None, 1, 4),
        ("Left", 301150.715271401, None, 2, 7),
        ("Panel", 610105.9206739836, Some((903459.4071614781, 400.0 + 40.0 * 4.0 / 9.0 + 3.0, 583.0)), 8, 18),
        ("Wide", 175457.07294616615, None, 1, 4),
        ("Slab", 356093.03204315854, Some((526488.1102986924, 600.0 + 40.0 * 4.0 / 9.0 + 3.0, 707.1)), 6, 12),
    ];
    opens_saves_and_rebuilds("tspline-sheets", 7, |s, when| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), want.len(), "{when}: {m}");
        for (name, area, thick, faces, edges) in want {
            let b = bodies.iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{when}: no {name}: {m}"));
            assert!(rel(b["area_mm2"].as_f64().unwrap(), area) < 1e-7, "{when}: {b}");
            let near = match thick {
                Some((volume, top, diagonal)) => {
                    let off = |got: &Value, want: f64| got.as_f64().map_or(f64::INFINITY, |got| (got - want).abs());
                    off(&b["volume_mm3"], volume) < area / 2.0 * diagonal * 1e-6 && off(&b["bbox"]["max"][2], top) < diagonal * 1e-6
                }
                None => b["volume_mm3"].is_null(),
            };
            assert!(near, "{when}: {b}");
            let kernel = &b["kernel"];
            assert_eq!(
                (kernel["faces"].as_u64(), kernel["edges"].as_u64(), kernel["shells"].as_u64()),
                (Some(faces), Some(edges), Some(1)),
                "{when}: {b}"
            );
        }
    });
}

/// `tspline-lid-over-gap-<release>.sc`: the walls of a 500 x 300 x 100 box, a flat T-spline floor and
/// a T-spline lid 0.0003 above the walls, its middle control point pulled up 40. Within the sheets'
/// tolerance (5.8e-4), so both releases sewed the lid on (`Close`) and cut a 40 x 40 pocket 50
/// deep into the solid (`Pocket`). The later cut needs the solid, so the lid must still close it.
///
/// By hand: 500 x 300 x 100.0003, less 40 x 40 x 50, plus the bump. On a clamped cubic grid of 4
/// spans the middle basis function has the integral (4 spans) / 4 each way, so the bump holds
/// 40 (500 / 4) (300 / 4) = 375000.
#[test]
fn a_tspline_lid_0_69_0_and_0_70_0_sewed_over_a_small_gap_still_closes_the_solid() {
    let volume = 500.0 * 300.0 * 100.0003 - 40.0 * 40.0 * 50.0 + 40.0 * (500.0 / 4.0) * (300.0 / 4.0);
    opens_saves_and_rebuilds("tspline-lid-over-gap", 2, |s, when| {
        let m = run(s, "inspect.measure", json!({}));
        assert_eq!(m["body_count"], 1, "{when}: {m}");
        let b = &m["bodies"][0];
        // The 45 mm3 in the gap may be counted or not, by where the sewn edge is taken to lie.
        assert!(b["volume_mm3"].as_f64().is_some_and(|got| (got - volume).abs() < 60.0), "{when}: {b}, by hand {volume}");
        assert_eq!((b["kernel"]["faces"].as_u64(), b["kernel"]["shells"].as_u64()), (Some(11), Some(1)), "{when}: {b}");
    });
}

/// `tspline-sheet-short-of-its-neighbour-<release>.sc`: two later steps that hold only while a
/// sheet reaches a neighbour less than its tolerance (5.8e-4) away.
/// - `Skin`: 500 x 300, its middle control point pulled up 40, trimmed (`Trim1`) by the upright
///   sheet `Knife`, 299.9999 long and so 0.00005 short of it at each end, then thickened by 3
///   (`Thicken1`, body `Shell`).
/// - `Pad`: 500 x 300, flat, 0.0001 above the 500 x 300 x 100 box `Block` and thickened by 5 onto it
///   (`Join1`): one body, 500 x 300 x (100 + 5) by hand, with 15 mm3 more where the gap closes.
#[test]
fn later_steps_0_69_0_and_0_70_0_built_across_a_small_gap_beside_a_tspline_sheet_still_build() {
    opens_saves_and_rebuilds("tspline-sheet-short-of-its-neighbour", 3, |s, when| {
        let m = run(s, "inspect.measure", json!({}));
        let body = |name: &str| {
            let b = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{when}: no {name}: {m}"));
            let count = |what: &str| b["kernel"][what].as_u64().unwrap();
            (b["volume_mm3"].as_f64().unwrap_or(0.0), count("faces"), count("shells"))
        };
        let (volume, faces, shells) = body("Shell");
        // As both releases saved it; its offset face may move by the sheet's tolerance.
        assert!(
            (volume - 316680.0316886676).abs() < 105535.87 * 583.0 * 1e-6 && (faces, shells) == (6, 1),
            "{when}: {volume}, {faces} faces, {shells} shells"
        );
        let (volume, _, shells) = body("Block");
        assert!(
            (volume - 500.0 * 300.0 * 105.0).abs() < 16.0 && shells == 1,
            "{when}: {volume}, {shells} shells: the pad is one body with the block"
        );
    });
}

/// `tspline-attached-curvature-0.72.0.sc`, saved by `solidcraft-cli run --save`: `Plate`, its edge a
/// line of 40 and then an arc of radius 25 that turns 30 degrees towards the sheet, and `Sheet`, flat,
/// attached to both at Curvature. The sheet is thickened by 1 (`Wall`) and its far edge rounded by 0.25
/// (`Round`).
///
/// By hand: the sheet is 40 deep and `x = 40 + 25 sin 30°` wide, and the arc adds
/// `25² (sin a - a / 2 - sin 2a / 4)`. The round takes `(1 - π / 4) 0.25²` off along `x`. 0.72.0's sheet
/// fell short of its outline, so its wall was 24 mm³ less. That is shown when the design is opened, and
/// kept after the rebuild beside the window, which says that the wall came out differently
/// (`make-tspline-attach-joint-speed.txt`). Undo takes the rebuilt wall, which is the one by hand and still
/// rounded, and Compute All gives the same.
#[test]
fn an_attached_sheet_saved_by_0_72_0_is_shown_as_saved_and_rebuilt_to_its_outline() {
    let a = std::f64::consts::FRAC_PI_6;
    let x = 40.0 + 25.0 * a.det_sin();
    let area = 40.0 * x + 625.0 * (a.det_sin() - a / 2.0 - (2.0 * a).det_sin() / 4.0);
    let by_hand = area - (1.0 - std::f64::consts::FRAC_PI_4) * 0.0625 * x;
    let saved = 2088.411975501763;
    let holds = |s: &mut Session, want: f64, when: &str| {
        no_step_lost(s, when);
        let m = run(s, "inspect.measure", json!({}));
        let wall = m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == "Wall").unwrap_or_else(|| panic!("{when}: {m}"));
        assert!(rel(wall["volume_mm3"].as_f64().unwrap(), want) < 1e-7, "{when}: {wall}, want {want}");
    };
    let path = design("tspline-attached-curvature", "0.72.0");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, saved, "as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("Wall came out differently"), "{said}");
    holds(&mut s, saved, "kept as saved");
    run(&mut s, "edit.undo", json!({}));
    holds(&mut s, by_hand, "after Undo");
    run(&mut s, "timeline.compute_all", json!({}));
    holds(&mut s, by_hand, "after Compute All");
}
