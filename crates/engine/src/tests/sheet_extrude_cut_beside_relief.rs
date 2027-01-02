//! Extrude cuts beside a bend's relief. One square through a flat panel is read straight from its
//! sketch into the panel's outline, not off the body it cuts (`surface_prism_cut`), so it needs the
//! rule of `sheet_cut_into_relief.rs` as well. All volumes are worked out by hand.

use super::*;
use cad_geom::det::DetMath;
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

/// What an obround relief `width` wide and `depth` deep takes of the plate below, and what it leaves
/// of the bend's band beside its half round, on each side (one sliver), both in mm². The relief
/// lies from x = 6 (or 2) to x = 14 and the band from y = 0 to the bend's line at y = 4.
///
/// 8 wide and 2 deep: the half round, of radius 4, has its middle at (10, 2) and ends at y = 6.
/// Below y = 2 the relief is 8 wide, and of the 8 x 4 above, the half round leaves 16 (1 - π/4)
/// in each corner. Of the band's 4 x 2 on each side above y = 2, it takes what lies under the
/// circle from y = 2 to 4, √12 + 8 asin(1/2) = 2 √3 + 4 π/3, and leaves 8 - 2 √3 - 4 π/3 = 0.3471:
/// 0.6942 mm³ of the plate, as #43315 has it.
///
/// 12 wide and 1 deep: the circle, of radius 6, has its middle at (8, -1), outside the plate, and
/// ends at y = 5. The relief is its segment above y = 0, 5 high: 36 acos(1/6) - √35 = 44.6044.
/// Above the band it has the cap from y = 4 on, 1 high: 36 acos(5/6) - 5 √11 = 4.5016. So each side
/// of the band's 12 x 4 keeps (48 - 44.6044 + 4.5016) / 2 = 3.9486: 7.8971 mm³ of the plate.
fn relief_by_hand(width: f64, depth: f64) -> (f64, f64) {
    if (width, depth) == (8.0, 2.0) {
        (48.0 - 32.0 * (1.0 - PI / 4.0), 8.0 - 2.0 * 3.0_f64.sqrt() - 4.0 * PI / 3.0)
    } else {
        assert_eq!((width, depth), (12.0, 1.0), "worked out by hand for these two only");
        let (segment, cap) = (36.0 * (1.0_f64 / 6.0).det_acos() - 35.0_f64.sqrt(), 36.0 * (5.0_f64 / 6.0).det_acos() - 5.0 * 11.0_f64.sqrt());
        (segment, (48.0 - segment + cap) / 2.0)
    }
}

/// A plate 60 x 40 x 2 with a flange 15 high on y = 0, 14 in from both ends, and obround reliefs
/// `width` wide and `depth` deep. The bend takes the plate's 32 x 4 under it, so the plate ends at
/// the bend's line, y = 4, between the reliefs. `lean`: the flange is drawn as a profile, whose end
/// at x = 14 leans out over the relief, by that much at its top; the other end is square.
/// Returns the part and what it weighs.
///
/// A flange that leans: its side is the line x = 14 - z lean/15. Its flat part, from z = 4 to 15,
/// is 32 + z lean/15 long: 2 (32 x 11 + (225 - 16)/2 lean/15) = 2 (352 + 209 lean/30) mm³. Its
/// bend tapers evenly from 32 at the plate to 32 + 4 lean/15 at the flange, 32 + 2 lean/15 on
/// average, each millimetre π/4 (4² - 2²) = π/4 x 12.
fn low_plate(width: f64, depth: f64, lean: Option<f64>) -> (Session, f64) {
    let mut s = Session::default();
    let rule = json!({
        "name": "Q", "active": true, "thickness": 2, "k_factor": 0.44, "bend_radius": 2, "gap": 0.5,
        "relief_width": width, "relief_depth": depth,
    });
    run(&mut s, "sheet.manage_rules", rule);
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Base"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [60, 40]}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
    let bare = 2.0 * (60.0 * 40.0 - 32.0 * 4.0 - 2.0 * relief_by_hand(width, depth).0);
    let Some(lean) = lean else {
        let flange = json!({"edges": [[30, 0, 2]], "height": 15, "start_setback": 14, "end_setback": 14, "bend_relief_shape": "obround"});
        run(&mut s, "sheet.flange", flange);
        return (s, bare + 32.0 * FLANGE_MM);
    };
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "Profile"}));
    run(&mut s, "sketch.line", json!({"points": [[14, 0], [46, 0], [46, 15], [14.0 - lean, 15]], "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "sheet.flange", json!({"edges": [[30, 0, 2]], "height": 15, "profile": "Profile", "bend_relief_shape": "obround"}));
    let flange = (32.0 + 2.0 * lean / 15.0) * (FLANGE_MM - 22.0) + 2.0 * (352.0 + 209.0 * lean / 30.0);
    (s, bare + flange)
}

/// The box from (-5, -5, -5) to (`x`, `y`, 20), cut from the part: with a box, which is read off the
/// cut body, or with an Extrude of its rectangle, which is read from the sketch. What the cut said
/// where it was refused.
fn corner_cut(s: &mut Session, x: f64, y: f64, by_box: bool) -> std::result::Result<(), String> {
    let cut = if by_box {
        s.execute("solid.box", &json!({"corner": [-5, -5, -5], "length": x + 5.0, "width": y + 5.0, "height": 25, "operation": "cut"}))
    } else {
        let name = format!("Cut to {y}");
        run(s, "sketch.create", json!({"plane": "XY", "offset": -5, "name": name}));
        run(s, "sketch.line", json!({"points": [[-5, -5], [x, -5], [x, y], [-5, y]], "closed": true}));
        run(s, "sketch.finish", json!({}));
        s.execute("solid.extrude", &json!({"sketch": name, "distance": 25, "operation": "cut"}))
    };
    cut.map(|_| ()).map_err(|e| format!("refused: {e}"))
}

/// What is wrong with the part's volume, if it is not `want`.
fn off(s: &mut Session, want: f64, what: &str) -> Option<String> {
    let got = volume(s);
    ((got - want).abs() >= 1e-3).then(|| format!("{what}: {got}, not {want}"))
}

/// The cuts `steps` in turn, each a box to (x, y) and what the part weighs after it: every one that
/// is refused or leaves another weight, up to the first that is refused.
fn cuts_off(s: &mut Session, by_box: bool, steps: &[(f64, f64, f64)], what: &str) -> Vec<String> {
    let mut wrong = Vec::new();
    for &(x, y, want) in steps {
        let what = format!("{what}, cut to ({x}, {y})");
        match corner_cut(s, x, y, by_box) {
            Ok(()) => wrong.extend(off(s, want, &what)),
            Err(e) => {
                wrong.push(format!("{what}: {e}"));
                break;
            }
        }
    }
    wrong
}

/// What the box to (`x`, `y`) takes of the plate with reliefs 8 wide and 2 deep, `y` at least 6:
/// all of the ear up to the relief at x = 6; up to the relief's middle at x = 10, also what the
/// plate has there beside the relief's half.
fn corner_took(x: f64, y: f64) -> f64 {
    2.0 * if x == 6.0 { 6.0 * y } else { 10.0 * y - relief_by_hand(8.0, 2.0).0 / 2.0 }
}

/// #46825: the flange's end leans out over the relief, by 1 and by 3 at its top, which stays clear
/// of a box that ends at x = 6 or 10 (the side is no nearer than x = 11). The cut takes what the box
/// holds of the plate and nothing else: the slivers beside the relief's half round stay, as beside a
/// flange whose end is square (drawn as a profile too, leaning by nothing). They went with the cut,
/// two of them at x = 6 and the one beside the bend at x = 10. Nor does anything of the relief come
/// back under the leaning bend (#43134): in the flat the bend's end runs from (14, 4) out to
/// x = 14 - 4 lean/15 where the flange starts, over the relief.
#[test]
fn a_cut_beside_a_wide_relief_keeps_its_slivers_where_the_flange_leans_out() {
    let mut wrong = Vec::new();
    for lean in [0.0, 1.0, 3.0] {
        for (x, by_box) in [(6.0, true), (6.0, false), (10.0, true), (10.0, false)] {
            let what = format!("leaning {lean}, by a box: {by_box}");
            let (mut s, folded) = low_plate(8.0, 2.0, Some(lean));
            wrong.extend(off(&mut s, folded, &format!("{what}, before the cut")));
            wrong.extend(cuts_off(&mut s, by_box, &[(x, 9.0, folded - corner_took(x, 9.0))], &what));
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// #46825: a first box that ends on the bend's line, y = 4, then one that goes on to y = 9. The
/// second takes all that the first took, so the part is the one the second gives alone: the slivers
/// beside the relief's half round stay, folded and flat, beside a straight flange and one that
/// leans. After the first cut the plate's edge runs along the bend's line past the relief, and the
/// slivers stand; the second took them, both at x = 6 and the one beside the bend at x = 10.
#[test]
fn a_second_cut_beside_a_wide_relief_keeps_the_slivers_the_first_left() {
    // What the first box takes up to the relief's middle: 10 x 4, less the relief's half below
    // y = 4, which is the band's 4 x 4 there less one sliver.
    let first_middle = 2.0 * (10.0 * 4.0 - (16.0 - relief_by_hand(8.0, 2.0).1));
    let mut wrong = Vec::new();
    for lean in [None, Some(1.0), Some(3.0)] {
        for (x, first, by_box) in [(6.0, 48.0, true), (6.0, 48.0, false), (10.0, first_middle, true), (10.0, first_middle, false)] {
            let what = format!("leaning {lean:?}, by a box: {by_box}");
            let (mut s, folded) = low_plate(8.0, 2.0, lean);
            let both = folded - corner_took(x, 9.0);
            let said = cuts_off(&mut s, by_box, &[(x, 4.0, folded - first), (x, 9.0, both)], &what);
            if said.is_empty() && lean.is_none() {
                run(&mut s, "sheet.unfold", json!({}));
                let flat = both - 32.0 * FLANGE_MM + 32.0 * FLAT_FLANGE_MM;
                wrong.extend(off(&mut s, flat, &format!("{what}, cut to x = {x} twice, unfolded")));
            }
            wrong.extend(said);
        }
    }
    // First cuts that stop short of the bend's line or go past it were right, and stay so.
    for y in [3.0, 5.0] {
        let (mut s, folded) = low_plate(8.0, 2.0, None);
        let steps = [(6.0, y, folded - 2.0 * 6.0 * y), (6.0, 9.0, folded - corner_took(6.0, 9.0))];
        wrong.extend(cuts_off(&mut s, true, &steps, "a straight flange"));
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// #46825: reliefs 12 wide and 1 deep, from x = 2 to 14. Their round is a segment of a circle whose
/// middle lies outside the plate, so what it leaves of the band is much more: 7.8971 mm³ on each
/// side. Cut up to the relief at x = 2, first to the bend's line and then to y = 9, both stay
/// (15.7942 mm³ went with the second cut); cut to the relief's middle at x = 8, the one beside the
/// bend does.
#[test]
fn a_second_cut_beside_a_relief_wider_than_deep_keeps_what_the_round_leaves() {
    let (relief, sliver) = relief_by_hand(12.0, 1.0);
    // The box to the middle takes 8 wide up to `y`, less the ear-side half of the relief: below
    // y = 4 that is the band's 6 x 4 less one sliver.
    let middle = |y: f64| 2.0 * (8.0 * y - if y > 4.5 { relief / 2.0 } else { 24.0 - sliver });
    let mut wrong = Vec::new();
    for (x, first, both) in [(2.0, 2.0 * 2.0 * 4.0, 2.0 * 2.0 * 9.0), (8.0, middle(4.0), middle(9.0))] {
        let (mut s, folded) = low_plate(12.0, 1.0, None);
        wrong.extend(off(&mut s, folded, "before the cuts"));
        wrong.extend(cuts_off(&mut s, true, &[(x, 4.0, folded - first), (x, 9.0, folded - both)], "12 wide and 1 deep"));
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

/// `two-cuts-beside-a-wide-bend-relief-0.80.0.sc` is the plate with reliefs 8 wide and 2 deep and a
/// straight flange, cut to x = 6 up to the bend's line and then up to y = 9, saved by the 0.80.0
/// release without the two slivers. It opens as saved and says so; built again, both slivers stay.
#[test]
fn two_cuts_beside_a_wide_relief_saved_by_0_80_0_open_as_saved() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/two-cuts-beside-a-wide-bend-relief-0.80.0.sc");
    let (relief, sliver) = relief_by_hand(8.0, 2.0);
    let rebuilt = 2.0 * (60.0 * 40.0 - 32.0 * 4.0 - 2.0 * relief) + 32.0 * FLANGE_MM - corner_took(6.0, 9.0);
    let saved = rebuilt - 2.0 * 2.0 * sliver;
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    near(&mut s, saved, "opened as saved");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said:?}");
    near(&mut s, saved, "kept as saved");
    run(&mut s, "timeline.use_rebuilt", json!({}));
    near(&mut s, rebuilt, "rebuilt");
}
