//! Cuts beside the bend relief of a flange that folds back over its plate, or whose sides lean
//! outwards: a box, read off the body it cuts, and an Extrude cut, read straight from its sketch
//! where it meets the plate alone. All volumes are worked out by hand but one, which says so.

use super::*;
use cad_geom::det::DetMath;
use solidcraft_derive::json;
use std::f64::consts::PI;

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum()
}

/// A plate 60 x 40 x 2.
fn plate() -> Session {
    let mut s = Session::default();
    let rule = json!({"name": "Q", "active": true, "thickness": 2, "k_factor": 0.44, "bend_radius": 2, "gap": 0.5});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    s
}

/// The plate with a flange 15 high on y = 40, bent by `angle` and set back 6 at both ends. Its
/// reliefs are 2 wide and 1 deep, at x = 4 to 6 and 54 to 56.
fn folded_back(shape: &str, angle: f64) -> Session {
    let mut s = plate();
    let flange = json!({"edges": [[30, 40, 2]], "height": 15, "angle": angle, "start_setback": 6, "end_setback": 6, "bend_relief_shape": shape});
    run(&mut s, "sheet.flange", flange);
    s
}

/// How long the relief of [`folded_back`] is: 1 inside the bend's line, the bend laid flat, and as
/// far past it as the flange reaches, and its own width.
fn relief_length(angle: f64) -> f64 {
    let turn = angle.to_radians();
    1.0 + 2.88 * turn + (15.0 - 4.0 * (turn / 2.0).det_tan()) + 2.0
}

/// Cuts `[x0, x1]` by `[y0, y1]` by `[z0, z1]`, as a box or as an Extrude cut.
fn cut(s: &mut Session, [[x0, x1], [y0, y1], [z0, z1]]: [[f64; 2]; 3], extruded: bool) {
    if extruded {
        run(s, "sketch.create", json!({"plane": "XY", "offset": z0, "name": "Cut"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [x0, y0], "p1": [x1, y1]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "Cut", "distance": z1 - z0, "operation": "cut"}));
    } else {
        run(s, "solid.box", json!({"corner": [x0, y0, z0], "length": x1 - x0, "width": y1 - y0, "height": z1 - z0, "operation": "cut"}));
    }
}

/// The plate's side off through the middle of the relief, x = 5. A flange this short folds back to
/// less than the plate's edge, and its relief ends there too, so what is left of the plate past the
/// relief, 1 wide, is a piece of its own. The relief stays open as beside any flange.
#[test]
fn a_cut_through_a_relief_that_ends_short_of_the_plates_edge_leaves_it_open() {
    for shape in ["rectangular", "obround"] {
        for angle in [145.0, 150.0] {
            for extruded in [false, true] {
                let mut s = folded_back(shape, angle);
                let whole = volume(&mut s);
                cut(&mut s, [[-5.0, 5.0], [-5.0, 45.0], [-5.0, 5.0]], extruded);
                // A quarter of the obround's end, of radius 1, lies in the half of the relief it cuts.
                let corner = if shape == "obround" { 1.0 - PI / 4.0 } else { 0.0 };
                let want = 2.0 * (5.0 * 40.0 - (relief_length(angle) - corner));
                let took = whole - volume(&mut s);
                assert!((took - want).abs() < 1e-3, "{shape}, {angle} degrees, extruded {extruded}: took {took}, not {want}");
            }
        }
    }
}

/// The plate with a flange on y = 0 drawn from x = 8 to 52, 15 high and `a` wider at the top towards
/// x = 0, and `b` towards x = 60. Its bend starts at y = 4, its relief lies at x = 6 to 8 there.
fn leaning(a: f64, b: f64) -> Session {
    let mut s = plate();
    let front = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": front, "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[8, 0], [52, 0], [52.0 + b, 15], [8.0 - a, 15]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"edges": [[30, 0, 2]], "height": 1, "profile": "Profile", "bend_relief_shape": "rectangular"}));
    s
}

/// The plate's corner off beside the relief, exactly along the bend's line: with the flange's tip
/// where it leans out over the corner, and without. The bend leans out over the relief as well.
#[test]
fn a_cut_along_the_line_of_a_bend_that_leans_over_its_relief_leaves_the_relief_open() {
    for (a, b) in [(4.0, 0.0), (4.0, 4.0), (7.0, 7.0)] {
        for (top, extruded) in [(20.0, false), (20.0, true), (3.0, false), (3.0, true)] {
            let mut s = leaning(a, b);
            let whole = volume(&mut s);
            cut(&mut s, [[-5.0, 6.0], [-5.0, 4.0], [-5.0, top]], extruded);
            // The flange's side passes x = 6 at a height of 30 / a.
            let tip = if top > 15.0 { 2.0 * (a - 2.0) * (15.0 - 30.0 / a) / 2.0 } else { 0.0 };
            let want = 2.0 * 6.0 * 4.0 + tip;
            let took = whole - volume(&mut s);
            assert!((took - want).abs() < 1e-3, "leaning {a} and {b}, up to z = {top}, extruded {extruded}: took {took}, not {want}");
        }
    }
}

/// `cut-through-a-folded-flanges-relief-0.76.0.sc` is the plate with a flange bent by 150 degrees
/// and rectangular reliefs, its side cut off by a box, saved by the 0.76.0 release with the rest of
/// the relief partly filled (4.590 of metal). It opens as saved and says so; built again, the relief
/// is open.
#[test]
fn a_cut_through_a_folded_flanges_relief_saved_by_0_76_0_opens_as_saved() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/cut-through-a-folded-flanges-relief-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let open = volume(&mut folded_back("rectangular", 150.0)) - 2.0 * (5.0 * 40.0 - relief_length(150.0));
    let near = |s: &mut Session, want: f64, what: &str| {
        let got = volume(s);
        assert!((got - want).abs() < 1e-3, "{what}: {got}, not {want}");
    };
    near(&mut s, open + 4.5901, "opened as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    run(&mut s, "timeline.use_rebuilt", json!({}));
    near(&mut s, open, "rebuilt");
}

/// A plate 613 x 397 x 2 with a flange 28.2 high on y = 397, folded back by 160 degrees and set
/// back 10 at both ends, its rectangular reliefs 4 wide and 1 deep at x = 6 to 10 and 603 to 607.
/// The bend's line lies 4 tan 80° = 22.685 inside the plate's edge, at y = 374.315. The relief
/// starts 1 inside it and is 1 + 2.88 x 160° (8.042) + (28.2 - 22.685) + 4 = 18.557 long, as
/// [`relief_length`] has it for a relief 2 wide: it ends 5.128 short of the plate's edge.
fn folded_back_wide() -> Session {
    let mut s = Session::default();
    let rule =
        json!({"name": "Q", "active": true, "thickness": 2, "k_factor": 0.44, "bend_radius": 2, "gap": 0.5, "relief_width": 4, "relief_depth": 1.0});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [613.0, 397.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "E"}));
    let flange = json!({"edges": [[306.5, 397.0, 2]], "height": 28.2, "angle": "160 deg", "start_setback": 10.0, "end_setback": 10.0, "bend_relief_shape": "rectangular"});
    run(&mut s, "sheet.flange", flange);
    s
}

/// The plate's side off through the middle of the relief, x = 8, and then up to the flange's end,
/// x = 10 (#43134). The first cut parts the plate at the relief: what is left of it past the
/// relief's end, 2 x 5.128, is a loose piece (20.5 mm³). The second takes that piece whole, with
/// no wall left on it, so it must go with the rest: after both, and after the second alone, all of
/// the plate up to x = 10 is gone, which is 10 x 397 less the relief, 4 x 18.557, through 2.
#[test]
fn a_second_cut_up_to_a_folded_flanges_end_takes_the_piece_the_first_parted() {
    let turn = 160.0_f64.to_radians();
    let relief = 1.0 + 2.88 * turn + (28.2 - 4.0 * (turn / 2.0).det_tan()) + 4.0;
    let side = |s: &mut Session, to: f64| {
        let cut = json!({"corner": [-5, -5, -5], "length": to + 5.0, "width": 407.0, "height": 8.0, "operation": "cut", "targets": ["E"]});
        run(s, "solid.box", cut);
    };
    for first in [Some(8.0), None] {
        let mut s = folded_back_wide();
        let whole = volume(&mut s);
        if let Some(to) = first {
            side(&mut s, to);
            // Half the relief's width lies in the cut.
            let want = 2.0 * (to * 397.0 - 2.0 * relief);
            let took = whole - volume(&mut s);
            assert!((took - want).abs() < 1e-3, "the first cut took {took}, not {want}");
        }
        side(&mut s, 10.0);
        let want = 2.0 * (10.0 * 397.0 - 4.0 * relief);
        let took = whole - volume(&mut s);
        assert!((took - want).abs() < 1e-3, "after a first cut to {first:?}: took {took}, not {want}");
    }
}

/// A plate 571 x 320 x 2 with a flange on y = 0 drawn from x = 10.8 to 560.2, 19.4 high and 4 wider
/// at the top on each side, its obround reliefs 2 wide and 2 deep: the bend leans out over them.
fn leaning_wide() -> Session {
    let mut s = Session::default();
    let rule =
        json!({"name": "Q", "active": true, "thickness": 2, "k_factor": 0.44, "bend_radius": 2, "gap": 0.5, "relief_width": 2, "relief_depth": 2});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [571.0, 320.0]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "E"}));
    let front = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": front, "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[10.8, 0], [560.2, 0], [564.2, 19.4], [6.800000000000001, 19.4]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"edges": [[285.5, 0, 2]], "height": 1, "profile": "Profile", "bend_relief_shape": "obround"}));
    s
}

/// The plate's corner off up to the flange's end, x = 10.8, and the bend's line, y = 4, but only up
/// to z = 3, lower than the bend stands (#43134): the cut takes the plate past the relief, and of
/// the bend where it leans out over the relief only what lies below z = 3. The sheet can't hold
/// the rest of the bend there yet, so the cut is refused and the sheet stays as it was. It came
/// out as 383181.2482 without a message, 0.3456 lighter than the body the kernel cuts, 383181.5938
/// (measured, not worked out by hand: the bend's end is no plane). Once the sheet holds it, it
/// weighs that, less at most what a shadow squared through the bend takes more (0.056 in 0.78.0).
#[test]
fn a_cut_up_to_a_leaning_flanges_end_lower_than_its_bend_is_right_or_refused() {
    const CUT: f64 = 383_181.593_8;
    let mut s = leaning_wide();
    let whole = volume(&mut s);
    let cut = json!({"corner": [-5, -5, -5], "length": 15.8, "width": 9, "height": 8.0, "operation": "cut", "targets": ["E"]});
    match s.execute("solid.box", &cut) {
        Ok(_) => {
            let got = volume(&mut s);
            assert!(got < CUT + 1e-3 && got > CUT - 0.1, "the cut left {got}, not {CUT}");
        }
        Err(e) => {
            let e = e.to_string();
            assert!(e.contains("takes part of a bend where it leans out over its relief: not supported yet"), "{e}");
            let kept = volume(&mut s);
            assert!((kept - whole).abs() < 1e-6, "the refused cut changed the sheet: {kept}, not {whole}");
        }
    }
}

/// A plate 138.6 x 65.8 x 1 with a flange on y = 0 drawn from x = 8.7 to 129.9, 4.3 high and 3.5
/// wider at the top towards x = 0, its rectangular reliefs 2 wide and 0.5 deep. The bend's radius
/// is 1, so its line lies at y = 2 and the flange starts at z = 2, where its side has leant out by
/// 3.5 x 2 / 4.3 = 1.628: the bend leans out over its relief at x = 6.7 to 8.7, evenly round its
/// quarter turn.
///
/// It weighs 9439.6257: the plate, 138.6 x 65.8, less the strip the bend takes, 121.2 x 2, and the
/// two reliefs, 2 x 2.5 each (8867.48); the bend, whose section from radius 1 to 2 weighs 1.5 per
/// radian, 121.2 long over π/2 and its leaning end 1.628 long at the flange, so 1.628 / 2 on
/// average (287.4886); and the flange from z = 2 to 4.3, 121.2 wide and on average (1.628 + 3.5) / 2
/// more (284.6571).
fn leaning_low() -> Session {
    leaning_low_with("rectangular")
}

/// [`leaning_low`] with bend reliefs of the `shape`. An obround one leaves 1 - π/4 in each of its
/// two corners, so the part weighs 4 (1 - π/4) more.
fn leaning_low_with(shape: &str) -> Session {
    let mut s = Session::default();
    let rule =
        json!({"name": "Q", "active": true, "thickness": 1, "k_factor": 0.44, "bend_radius": 1, "gap": 0.5, "relief_width": 2, "relief_depth": 0.5});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [138.6, 65.8]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base", "body_name": "E"}));
    let front = json!({"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    run(&mut s, "sketch.create", json!({"plane": front, "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[8.7, 0], [129.9, 0], [129.9, 4.3], [5.2, 4.3]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"edges": [[69.3, 0, 1]], "height": 1, "profile": "Profile", "bend_relief_shape": shape}));
    s
}

/// The plate's corner off up to the middle of the relief, x = 7.7, past the relief's end, y = 3.5,
/// and through the full height of the flange (#43134): the cut takes part of the bend where it
/// leans out over the relief, and the sheet holds it. It takes 28.3324:
///
/// - of the plate 7.7 x 3.5 less the half of the relief in it, 1 x 2.5: 24.45;
/// - of the bend what lies past x = 7.7. With a = 1.628, the bend's end lies a s past x = 8.7 at the
///   share s of its quarter turn, so past x = 7.7 from s = 1 / a on, by a s - 1: the integral of
///   that up to s = 1 is (a - 1)² / 2a = 0.1211, times 1.5 per radian over π/2: 0.2853;
/// - of the flange what lies past x = 7.7 from z = 2 to 4.3, its side at x = 8.7 - 3.5 z / 4.3:
///   3.5 / 4.3 x (4.3² - 2²) / 2 - 2.3 = 3.5971.
///
/// That leaves 9411.2933, which is also what the review of #43134 measured (9411.293), on main too.
#[test]
fn a_cut_through_the_full_height_of_a_leaning_bend_within_its_relief_is_kept() {
    let a = 3.5 * 2.0 / 4.3;
    let whole = (138.6 * 65.8 - 121.2 * 2.0 - 2.0 * 2.0 * 2.5) + 1.5 * (121.2 * PI / 2.0 + a * PI / 4.0) + 2.3 * (121.2 + (a + 3.5) / 2.0);
    let took = (7.7 * 3.5 - 2.5) + 1.5 * PI / 2.0 * (a - 1.0) * (a - 1.0) / (2.0 * a) + (3.5 / 4.3 * (4.3 * 4.3 - 4.0) / 2.0 - 2.3);
    let mut s = leaning_low();
    let built = volume(&mut s);
    assert!((built - whole).abs() < 1e-3, "the sheet weighs {built}, not {whole}");
    let cut = json!({"corner": [-5, -5, -5], "length": 12.7, "width": 8.5, "height": 14.3, "operation": "cut", "targets": ["E"]});
    run(&mut s, "solid.box", cut);
    let left = volume(&mut s);
    assert!((left - (whole - took)).abs() < 1e-3, "the cut left {left}, not {} (9411.2933)", whole - took);
}

/// The neighbours of that cut (#46825): the corner of [`leaning_low`] off through the full height of
/// the flange up to x, before the relief (6.5), at its start (6.7), in it (7.2, 7.7, 8.5), at the
/// bend's end (8.7) and past it (9.2), and up to y = 3.5, past the relief's end, or y = 2, the
/// bend's line. The relief is square, so it leaves no slivers beside it: of the relief the plate's
/// outline has only what lies under the leaning bend, which is the bend's. A cut that takes the
/// relief's metal leaves the plate nothing there to keep, and the sheet weighs what the cut body
/// does. With d = 8.7 - x and a = 1.628 the cut takes:
///
/// - of the plate x by y, less what the relief has of it, 6.7 to x (at most 2) by y (at most 2.5),
///   and less the strip under the bend past 8.7, 2 wide;
/// - of the bend what lies past x: its end lies a s past 8.7 at the share s of its quarter turn, so
///   the integral of a s - d where that is more than nothing, times 1.5 per radian over π/2:
///   (a - d)² / 2a while d is more than nothing (nothing from d = a on), a / 2 - d past the end;
/// - of the flange what lies past x from z = 2 to 4.3, its side at 8.7 - 3.5 z / 4.3: the integral
///   of 3.5 z / 4.3 - d from z = 2, or from where that starts, d x 4.3 / 3.5, if that is higher.
///
/// Up to the bend's line inside the relief (x = 7.7 and 8.5, y = 2) the plate's edge runs along the
/// line past the bend's end, and the flat lies over itself under the leaning bend: that cut is
/// right or refused with a message, as before.
///
/// With obround reliefs the slivers beside the half round, of radius 1 about y = 1.5, are
/// 0.5 - (√0.75 / 4 + asin(0.5) / 2) = 0.0217 mm² each. The cut up to the relief's start took both
/// and was refused for the 0.0434 mm³; they stay, and it weighs what the cut body does.
#[test]
fn cuts_through_the_full_height_of_a_leaning_flange_beside_and_within_its_relief() {
    let a = 3.5 * 2.0 / 4.3;
    let whole = (138.6 * 65.8 - 121.2 * 2.0 - 2.0 * 2.0 * 2.5) + 1.5 * (121.2 * PI / 2.0 + a * PI / 4.0) + 2.3 * (121.2 + (a + 3.5) / 2.0);
    let took = |x: f64, y: f64| {
        let d = 8.7 - x;
        let plate = x * y - (x - 6.7).clamp(0.0, 2.0) * y.min(2.5) - (-d).max(0.0) * 2.0;
        let turned = if d > 0.0 { (a - d).max(0.0) * (a - d).max(0.0) / (2.0 * a) } else { a / 2.0 - d };
        let from = (d * 4.3 / 3.5).max(2.0);
        let flange = 3.5 / 4.3 * (4.3 * 4.3 - from * from) / 2.0 - d * (4.3 - from);
        plate + 1.5 * PI / 2.0 * turned + flange
    };
    let mut wrong = Vec::new();
    let mut tried = |shape: &str, whole: f64, x: f64, y: f64, may_be_refused: bool| {
        let what = format!("{shape}, cut to ({x}, {y})");
        let mut s = leaning_low_with(shape);
        let built = volume(&mut s);
        if (built - whole).abs() >= 1e-3 {
            wrong.push(format!("{what}: the sheet weighs {built}, not {whole}"));
        }
        let cut = json!({"corner": [-5, -5, -5], "length": x + 5.0, "width": y + 5.0, "height": 14.3, "operation": "cut", "targets": ["E"]});
        match s.execute("solid.box", &cut) {
            Ok(_) => {
                let left = volume(&mut s);
                if (left - (whole - took(x, y))).abs() >= 1e-3 {
                    wrong.push(format!("{what}: the cut left {left}, not {}", whole - took(x, y)));
                }
            }
            Err(e) => {
                let said = e.to_string();
                if !(may_be_refused && said.contains("lies over itself")) {
                    wrong.push(format!("{what}: refused: {said}"));
                } else if (volume(&mut s) - whole).abs() >= 1e-3 {
                    wrong.push(format!("{what}: refused, and the sheet is not as it was"));
                }
            }
        }
    };
    for x in [6.5, 6.7, 7.2, 7.7, 8.5, 8.7, 9.2] {
        tried("rectangular", whole, x, 3.5, false);
        tried("rectangular", whole, x, 2.0, x == 7.7 || x == 8.5);
    }
    tried("obround", whole + 4.0 * (1.0 - PI / 4.0), 6.7, 3.5, false);
    tried("obround", whole + 4.0 * (1.0 - PI / 4.0), 6.7, 2.0, false);
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// The corner of [`leaning_wide`] off in two cuts, both up to the bend's line, y = 4, and to z = 3,
/// lower than the bend stands: first up to where the relief starts, x = 8.8, then up to the
/// flange's end, x = 10.8 (#43134). The first takes the plate past the relief, 8.8 x 4 through 2
/// (70.4), and the relief's slot goes from the plate's outline with it. The second takes nothing
/// more of the plate, only what lies below z = 3 of the bend where it leans out over the relief,
/// and finds no slot there to be asked about: it came out 0.35 lighter than the cut body without a
/// message. It must weigh what the cut body does, or be refused and leave the sheet as the first
/// cut left it.
///
/// What the second takes, 2.3911: the bend turns about the line y = 4, z = 4, from radius 2 to 4,
/// and its end leans out evenly round its quarter turn, by 4 x 4 / 19.4 = 0.8247 where the flange
/// starts: at the angle θ from the plate it lies 0.8247 θ / (π/2) past x = 10.8. Below z = 3 lies
/// what is farther than 1 / cos θ from that line: all of the section up to θ = 60°, which weighs
/// (4² - 2²) / 2 = 6 per radian, then (4² - 1 / cos² θ) / 2, down to nothing at cos θ = 1/4. With
/// the integral of θ / cos² θ, θ tan θ + ln cos θ, that is 0.8247 / (π/2) times
/// 3 (π/3)² + 4 (θ₁² - (π/3)²) - (θ₁ tan θ₁ + ln ¼ - (π/3) tan(π/3) - ln ½) / 2, θ₁ = acos ¼.
///
/// After both the sheet weighs 383181.5938, as the body the kernel cuts does (measured in
/// [`a_cut_up_to_a_leaning_flanges_end_lower_than_its_bend_is_right_or_refused`]): 383254.3849
/// whole (the plate, 571 x 320 x 2, less the strip under the bend, 549.4 x 4 x 2, and the two
/// reliefs, 2 x 5 and half a circle of radius 1 each, through 2; the bend, 6 per radian over
/// 549.4 π/2 and 0.8247 π/4 at each end; the flange from z = 4 to 19.4, on average
/// 549.4 + 0.8247 + 4 wide, through 2), less 70.4 and 2.3911. Kept, it may be off by what the weighing of such a
/// cut allows, 2e-7 of that (0.077).
#[test]
fn a_second_cut_up_to_a_leaning_flanges_end_after_one_through_its_relief_is_right_or_refused() {
    let lean = 4.0 * 4.0 / 19.4;
    let (t0, t1) = (PI / 3.0, 0.25_f64.det_acos());
    let under = |t: f64, cos: f64| t * t.det_tan() + cos.det_ln();
    let tip = lean / (PI / 2.0) * (3.0 * t0 * t0 + 4.0 * (t1 * t1 - t0 * t0) - (under(t1, 0.25) - under(t0, 0.5)) / 2.0);
    let corner = |s: &mut Session, to: f64| {
        let cut = json!({"corner": [-5, -5, -5], "length": to + 5.0, "width": 9, "height": 8.0, "operation": "cut", "targets": ["E"]});
        s.execute("solid.box", &cut)
    };
    let mut s = leaning_wide();
    let whole = volume(&mut s);
    let mut wrong = Vec::new();
    if (whole - 383_254.384_9).abs() > 1e-3 {
        wrong.push(format!("the sheet weighs {whole}, not 383254.3849"));
    }
    if let Err(e) = corner(&mut s, 8.8) {
        wrong.push(format!("the first cut is refused: {e}"));
    }
    let first = volume(&mut s);
    if (whole - first - 70.4).abs() > 1e-3 {
        wrong.push(format!("the first cut took {}, not 70.4", whole - first));
    }
    match corner(&mut s, 10.8) {
        Ok(_) => {
            let took = first - volume(&mut s);
            if (took - tip).abs() > 0.077 {
                wrong.push(format!("the second cut took {took}, not {tip} (2.3911), without a message"));
            }
        }
        Err(e) => {
            let e = e.to_string();
            if !e.contains("takes part of a bend where it leans out over its relief: not supported yet") {
                wrong.push(format!("the second cut is refused with another message: {e}"));
            }
            let kept = volume(&mut s);
            if (kept - first).abs() > 1e-6 {
                wrong.push(format!("the refused second cut changed the sheet: {kept}, not {first}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("; "));
}
