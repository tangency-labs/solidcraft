//! Extrude cuts beside a bend's relief. One square through a flat panel is read straight from its
//! sketch into the panel's outline, not off the body it cuts (`surface_prism_cut`), so it needs the
//! rule of `sheet_cut_into_relief.rs` as well. All volumes are worked out by hand.

use super::*;
use solidcraft_derive::json;
use std::f64::consts::PI;

/// A millimetre of the flanges, 15 and 8 high, with their bends: 2 thick, bent to a radius of 2.
const FLANGE_MM: f64 = PI / 4.0 * 12.0 + 22.0;
const LOW_FLANGE_MM: f64 = PI / 4.0 * 12.0 + 8.0;
/// A millimetre of the first flange laid flat, with a K-factor of 0.44.
const FLAT_FLANGE_MM: f64 = 2.0 * (PI / 2.0 * 2.88 + 11.0);

fn volume(s: &mut Session) -> f64 {
    run(s, "inspect.measure", json!({}))["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum()
}

fn near(s: &mut Session, want: f64, what: &str) {
    let got = volume(s);
    assert!((got - want).abs() < 1e-3, "{what}: {got}, not {want}");
}

/// A plate 60 x 40 x 2 with a flange 15 high on y = 40, set back 6 at both ends. Its bend starts at
/// y = 36, and its reliefs, 2 wide and 1 deep, lie from y = 35 on at x = 4 to 6 and 54 to 56.
fn plate(shape: &str) -> Session {
    let mut s = Session::default();
    let rule = json!({"name": "Q", "active": true, "thickness": 2, "k_factor": 0.44, "bend_radius": 2, "gap": 0.5});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let flange = json!({"edges": [[30, 40, 2]], "height": 15, "start_setback": 6, "end_setback": 6, "bend_relief_shape": shape});
    run(&mut s, "sheet.flange", flange);
    s
}

/// One Extrude cut square through the plate, along each `[x0, x1, y0, y1]`.
fn cut(s: &mut Session, boxes: &[[f64; 4]]) {
    run(s, "sketch.create", json!({"plane": "XY", "offset": -5, "name": "Cut"}));
    for [x0, x1, y0, y1] in boxes {
        run(s, "sketch.line", json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]], "closed": true}));
    }
    run(s, "sketch.finish", json!({}));
    run(s, "solid.extrude", json!({"sketch": "Cut", "distance": 30, "operation": "cut"}));
}

/// A flange 8 high on x = 0. Its bend takes 4 of the plate, and each of its reliefs 2 x 5.
fn side_flange(s: &mut Session, setback: f64) {
    let flange = json!({"edges": [[0, 20, 2]], "height": 8, "start_setback": setback, "end_setback": setback, "bend_relief_shape": "rectangular"});
    run(s, "sheet.flange", flange);
}

/// What the plate weighs, folded and flat, and what the half round leaves in one corner of a
/// relief. The plate has 36 of its 40 inside the bend's line, and 6 x 4 beside each end of the bend.
fn by_hand(shape: &str) -> (f64, f64, f64) {
    let corner = if shape == "obround" { 1.0 - PI / 4.0 } else { 0.0 };
    let bare = 2.0 * (60.0 * 36.0 + 2.0 * 24.0 - 2.0 * (10.0 - 2.0 * corner));
    (bare + 48.0 * FLANGE_MM, bare + 48.0 * FLAT_FLANGE_MM, corner)
}

/// The plate's corner off up to the relief, drawn whole or in two halves, and up to the relief's
/// middle: nothing of the relief fills in, folded, unfolded, and folded again. A flange made on
/// the side beside the cut afterwards runs along what is left of that side.
#[test]
fn an_extrude_cut_that_takes_the_metal_beside_a_relief_leaves_it_open() {
    for shape in ["rectangular", "obround"] {
        let (folded, flat, corner) = by_hand(shape);
        let ear = 2.0 * 4.0 * 7.0;
        // Up to the middle, less the relief's half that was open already.
        let middle = 2.0 * (5.0 * 7.0 - (5.0 - corner));
        let cuts = [
            ("up to the relief", vec![[-5.0, 4.0, 33.0, 45.0]], ear),
            ("in two halves", vec![[-5.0, 4.0, 33.0, 37.0], [-5.0, 4.0, 37.0, 45.0]], ear),
            ("in two halves, the outer one first", vec![[-5.0, 4.0, 37.0, 45.0], [-5.0, 4.0, 33.0, 37.0]], ear),
            ("to the relief's middle", vec![[-5.0, 5.0, 33.0, 45.0]], middle),
        ];
        for (name, boxes, took) in cuts {
            let what = format!("{shape}, {name}");
            let mut s = plate(shape);
            near(&mut s, folded, &format!("{shape}, before the cut"));
            cut(&mut s, &boxes);
            near(&mut s, folded - took, &what);
            side_flange(&mut s, 3.0);
            let added = 27.0 * (LOW_FLANGE_MM - 8.0) - 2.0 * 20.0;
            near(&mut s, folded - took + added, &format!("{what}, then a flange beside it"));

            let mut s = plate(shape);
            run(&mut s, "sheet.unfold", json!({}));
            cut(&mut s, &boxes);
            near(&mut s, flat - took, &format!("{what}, unfolded"));
            run(&mut s, "sheet.refold", json!({}));
            near(&mut s, folded - took, &format!("{what}, unfolded and folded again"));
        }
    }
}

/// A triangle elsewhere in the plate, 10 wide and 8 high, cut out by the same Extrude: its slanted
/// edges have no say about the relief, whichever of the two is drawn first.
#[test]
fn a_slanted_hole_elsewhere_leaves_the_relief_open_in_either_order() {
    let corner = json!([[-5, 33], [4, 33], [4, 45], [-5, 45]]);
    let triangle = json!([[25, 10], [35, 10], [30, 18]]);
    for shape in ["rectangular", "obround"] {
        let want = by_hand(shape).0 - 2.0 * (4.0 * 7.0 + 40.0);
        for (what, profiles) in [("the corner first", [&corner, &triangle]), ("the triangle first", [&triangle, &corner])] {
            let mut s = plate(shape);
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": -5, "name": "Cut"}));
            for points in profiles {
                run(&mut s, "sketch.line", json!({"points": points, "closed": true}));
            }
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "Cut", "distance": 30, "operation": "cut"}));
            near(&mut s, want, &format!("{shape}, {what}"));
        }
    }
}

/// A cut that only opens into the relief from below, x = 5 to 9 up to y = 35.5, leaves the plate
/// running on past the relief, and the relief as it was: a flange made afterwards on the side beside
/// it, which moves the plate's outline there, gives the part it gives when it is made first.
#[test]
fn an_extrude_cut_that_opens_into_a_relief_leaves_it_as_it_is() {
    let opening = [[5.0, 9.0, 31.0, 35.5]];
    for shape in ["rectangular", "obround"] {
        // What of the relief's half lay open already, up to y = 35.5.
        let open = if shape == "obround" { (PI / 3.0 - 3.0_f64.sqrt() / 4.0) / 2.0 } else { 0.5 };
        let cut_off = by_hand(shape).0 - 2.0 * (4.0 * 4.5 - open);
        let with_flange = cut_off + 16.0 * (LOW_FLANGE_MM - 8.0) - 2.0 * 20.0;
        let mut s = plate(shape);
        cut(&mut s, &opening);
        near(&mut s, cut_off, shape);
        side_flange(&mut s, 12.0);
        near(&mut s, with_flange, &format!("{shape}, the flange after the cut"));
        let mut s = plate(shape);
        side_flange(&mut s, 12.0);
        cut(&mut s, &opening);
        near(&mut s, with_flange, &format!("{shape}, the flange before the cut"));
    }
}

/// `extrude-cut-beside-a-bend-relief-0.76.0.sc` is the plate with rectangular reliefs and its corner
/// cut off up to the relief, saved by the 0.76.0 release with the relief beside the bend filled up
/// to its line (2 x 1, 2 thick). It opens as saved and says so; built again, the relief is open.
#[test]
fn an_extrude_cut_beside_a_relief_saved_by_0_76_0_opens_as_saved() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/extrude-cut-beside-a-bend-relief-0.76.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let open = by_hand("rectangular").0 - 56.0;
    near(&mut s, open + 4.0, "opened as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    near(&mut s, open + 4.0, "kept as saved");
    run(&mut s, "timeline.use_rebuilt", json!({}));
    near(&mut s, open, "rebuilt");
}

/// The plate with reliefs 8 wide and 2 deep beside a flange set back by `setback` at both ends.
fn wide_plate(shape: &str, setback: f64) -> Session {
    let mut s = Session::default();
    let rule =
        json!({"name": "Q", "active": true, "thickness": 2, "k_factor": 0.44, "bend_radius": 2, "gap": 0.5, "relief_width": 8, "relief_depth": 2});
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let flange = json!({"edges": [[30, 40, 2]], "height": 15, "start_setback": setback, "end_setback": setback, "bend_relief_shape": shape});
    run(&mut s, "sheet.flange", flange);
    s
}

/// The same cut with a box, for the reading off the cut body.
fn box_cut(s: &mut Session, [x0, x1, y0, y1]: [f64; 4]) {
    run(s, "solid.box", json!({"corner": [x0, y0, -5], "length": x1 - x0, "width": y1 - y0, "height": 25, "operation": "cut"}));
}

/// Set back 10, the reliefs lie at x = 2 to 10 and 50 to 58 from y = 34 on. An obround one's half
/// round ends at y = 38, past the bend's line at y = 36, so a sliver of the plate stands on each side
/// of it in the bend's band. The ear beside it cut off, both stay; cut to the relief's middle, the
/// one beside the bend does. A square relief has no slivers.
#[test]
fn a_cut_beside_a_wide_obround_relief_keeps_the_slivers_beside_its_half_round() {
    for shape in ["obround", "rectangular"] {
        // What the half round leaves in one corner of the relief, all of it below y = 38.
        let corner = if shape == "obround" { 16.0 * (1.0 - PI / 4.0) } else { 0.0 };
        let bare = 2.0 * (60.0 * 36.0 + 2.0 * 10.0 * 4.0 - 2.0 * (8.0 * 6.0 - 2.0 * corner));
        let (folded, flat) = (bare + 40.0 * FLANGE_MM, bare + 40.0 * FLAT_FLANGE_MM);
        let ear = 2.0 * 2.0 * 8.0;
        let middle = 2.0 * (6.0 * 8.0 - (4.0 * 6.0 - corner));
        for (x, took) in [(2.0, ear), (6.0, middle)] {
            let off = [-5.0, x, 32.0, 45.0];
            for by_box in [true, false] {
                let what = format!("{shape}, cut to x = {x}, by a box: {by_box}");
                let cut = |s: &mut Session| if by_box { box_cut(s, off) } else { cut(s, &[off]) };
                let mut s = wide_plate(shape, 10.0);
                near(&mut s, folded, &format!("{shape}, before the cut"));
                cut(&mut s);
                near(&mut s, folded - took, &what);
                run(&mut s, "sheet.unfold", json!({}));
                near(&mut s, flat - took, &format!("{what}, then unfolded"));

                let mut s = wide_plate(shape, 10.0);
                run(&mut s, "sheet.unfold", json!({}));
                cut(&mut s);
                near(&mut s, flat - took, &format!("{what}, in the flat"));
                run(&mut s, "sheet.refold", json!({}));
                near(&mut s, folded - took, &format!("{what}, in the flat and folded again"));
            }
        }
        // The ear first, then on to the middle: the sliver beside the bend still stays.
        let mut s = wide_plate(shape, 10.0);
        box_cut(&mut s, [-5.0, 2.0, 32.0, 45.0]);
        box_cut(&mut s, [-5.0, 6.0, 32.0, 45.0]);
        near(&mut s, folded - middle, &format!("{shape}, cut twice"));
    }
}

/// Set back 5, the plate runs on past the bend by less than the relief's width: it is cut back to
/// the bend's line at y = 36 there, with no relief. A cut beside the bend leaves it so, also one that
/// takes a part of the outline that the bend had trimmed already, where there is no metal.
#[test]
fn a_cut_beside_a_bend_with_no_room_for_its_relief_brings_nothing_back() {
    let folded = 2.0 * 60.0 * 36.0 + 50.0 * FLANGE_MM;
    for (off, took) in [([-5.0, 2.0, 32.0, 45.0], 2.0 * 2.0 * 4.0), ([-5.0, 3.0, 36.5, 45.0], 0.0)] {
        let mut s = wide_plate("obround", 5.0);
        near(&mut s, folded, "before the cut");
        cut(&mut s, &[off]);
        near(&mut s, folded - took, &format!("cut {off:?}"));
    }
    let mut s = wide_plate("obround", 5.0);
    box_cut(&mut s, [-5.0, 2.0, 32.0, 45.0]);
    near(&mut s, folded - 16.0, "cut with a box");
}

/// `cut-beside-a-wide-bend-relief-0.77.0.sc` is the plate with wide obround reliefs and its corner
/// cut off up to the relief at x = 2, saved by the 0.77.0 release with the relief beside the bend
/// filled up. It opens as saved and says so; built again, the relief is open and both slivers stay.
#[test]
fn a_cut_beside_a_wide_relief_saved_by_0_77_0_opens_as_saved() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/cut-beside-a-wide-bend-relief-0.77.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    near(&mut s, 5558.725636, "opened as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    near(&mut s, 5558.725636, "kept as saved");
    run(&mut s, "timeline.use_rebuilt", json!({}));
    near(&mut s, 5540.460199, "rebuilt");
}
